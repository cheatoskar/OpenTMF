//! Export on the GPU: the sub-frames of a video frame are summed in an f32 buffer, the average is converted to
//! NV12/P010 by a compute shader, and only that (a quarter of an RGBA8 frame per sub-frame) is read back,
//! through a ring of staging buffers so the CPU never waits for the frame it just submitted.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use tmf_video::{ConvertSpec, OutputFormat, VideoError};

/// Staging buffers; more than the export keeps in flight (`FRAMES_IN_FLIGHT` + 1).
const RING: usize = 4;

const IDLE: u8 = 0;
const MAPPING: u8 = 1;
const MAPPED: u8 = 2;
const FAILED: u8 = 3;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    size: [u32; 2],
    decode: u32,
    first: u32,
    inv_count: f32,
    encode: u32,
    ten_bit: u32,
    dither: u32,
    frame: u32,
    _pad: [u32; 3],
}

struct Slot {
    buf: wgpu::Buffer,
    state: Arc<AtomicU8>,
    frame: u64,
    submission: Option<wgpu::SubmissionIndex>,
}

pub(super) struct GpuConvert {
    accumulate: wgpu::ComputePipeline,
    convert: wgpu::ComputePipeline,
    params: wgpu::Buffer,
    bind: wgpu::BindGroup,
    yuv: wgpu::Buffer,
    ring: Vec<Slot>,
    in_flight: VecDeque<usize>,
    next: usize,
    base: Params,
    bytes: u64,
}

/// Why the GPU path cannot take this export (the CPU path is used then), or `None`.
pub(super) fn unsupported(device: &wgpu::Device, target: wgpu::TextureFormat, spec: &ConvertSpec) -> Option<String> {
    if !matches!(spec.format, OutputFormat::Nv12 | OutputFormat::P010) {
        return Some(format!("{:?} output", spec.format));
    }
    if !matches!(target, wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba16Float) {
        return Some(format!("{target:?} target"));
    }
    if !spec.width.is_multiple_of(4) || !spec.height.is_multiple_of(2) {
        return Some(format!("width {} not a multiple of 4", spec.width));
    }
    let l = device.limits();
    let sum = u64::from(spec.width) * u64::from(spec.height) * 12;
    if sum > u64::from(l.max_storage_buffer_binding_size).min(l.max_buffer_size) {
        return Some(format!("{}x{} exceeds the storage buffer limit", spec.width, spec.height));
    }
    None
}

impl GpuConvert {
    pub(super) fn new(device: &wgpu::Device, view: &wgpu::TextureView, target: wgpu::TextureFormat, spec: &ConvertSpec) -> Self {
        let float = target == wgpu::TextureFormat::Rgba16Float;
        let decode = !float && spec.average_in_linear;
        let ten = spec.format == OutputFormat::P010;
        let base = Params {
            size: [spec.width, spec.height],
            decode: u32::from(decode),
            first: 1,
            inv_count: 1.0,
            encode: u32::from(decode || float),
            ten_bit: u32::from(ten),
            dither: u32::from(spec.dither),
            frame: 0,
            _pad: [0; 3],
        };
        let bytes = spec.format.frame_bytes(spec.width, spec.height) as u64;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tmf-video-convert"),
            source: wgpu::ShaderSource::Wgsl(include_str!("convert.wgsl").into()),
        });
        let storage = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: false }, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tmf-video-convert"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                storage(2),
                storage(3),
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tmf-video-convert"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pl),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tmf-video-params"),
            size: std::mem::size_of::<Params>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let acc = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tmf-video-sum"),
            size: u64::from(spec.width) * u64::from(spec.height) * 12,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let yuv = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tmf-video-yuv"),
            size: bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tmf-video-convert"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(view) },
                wgpu::BindGroupEntry { binding: 2, resource: acc.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: yuv.as_entire_binding() },
            ],
        });
        let ring = (0..RING)
            .map(|_| Slot {
                buf: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("tmf-video-readback"),
                    size: bytes,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
                state: Arc::new(AtomicU8::new(IDLE)),
                frame: 0,
                submission: None,
            })
            .collect();
        GpuConvert {
            accumulate: pipeline("accumulate"),
            convert: pipeline("convert"),
            params,
            bind,
            yuv,
            ring,
            in_flight: VecDeque::new(),
            next: 0,
            base,
            bytes,
        }
    }

    /// Records sub-frame `k` of `count` of video frame `frame` (the target holds it). The last one also converts
    /// and copies into a staging buffer; then the caller submits and calls [`GpuConvert::submitted`].
    pub(super) fn record(&mut self, queue: &wgpu::Queue, enc: &mut wgpu::CommandEncoder, frame: u64, k: usize, count: usize) -> tmf_video::Result<()> {
        let last = k + 1 == count;
        let p = Params { first: u32::from(k == 0), inv_count: 1.0 / count.max(1) as f32, frame: frame as u32, ..self.base };
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&p));
        let [w, h] = self.base.size;
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("tmf-video-accumulate"), timestamp_writes: None });
            pass.set_bind_group(0, &self.bind, &[]);
            pass.set_pipeline(&self.accumulate);
            pass.dispatch_workgroups(w.div_ceil(8), h.div_ceil(8), 1);
            if last {
                pass.set_pipeline(&self.convert);
                pass.dispatch_workgroups((w / 4).div_ceil(8), (h / 2).div_ceil(8), 1);
            }
        }
        if last {
            let slot = &mut self.ring[self.next];
            if slot.state.load(Ordering::Acquire) != IDLE {
                return Err(VideoError::Source("video readback ring overrun".into()));
            }
            slot.frame = frame;
            enc.copy_buffer_to_buffer(&self.yuv, 0, &slot.buf, 0, self.bytes);
        }
        Ok(())
    }

    /// After the submit that contains the last sub-frame of a video frame: starts its readback.
    pub(super) fn submitted(&mut self, index: Option<wgpu::SubmissionIndex>) {
        let i = self.next;
        self.next = (self.next + 1) % RING;
        let slot = &mut self.ring[i];
        slot.submission = index;
        slot.state.store(MAPPING, Ordering::Release);
        let state = Arc::clone(&slot.state);
        slot.buf.slice(..).map_async(wgpu::MapMode::Read, move |r| state.store(if r.is_ok() { MAPPED } else { FAILED }, Ordering::Release));
        self.in_flight.push_back(i);
    }

    pub(super) fn in_flight(&self) -> usize {
        self.in_flight.len()
    }

    /// Waits for the oldest frame in flight and copies it into `out`.
    pub(super) fn receive(&mut self, device: &wgpu::Device, out: &mut [u8]) -> tmf_video::Result<u64> {
        let i = self.in_flight.pop_front().ok_or_else(|| VideoError::Source("no video frame in flight".into()))?;
        let slot = &mut self.ring[i];
        while slot.state.load(Ordering::Acquire) == MAPPING {
            device
                .poll(wgpu::PollType::Wait { submission_index: slot.submission.clone(), timeout: None })
                .map_err(|e| VideoError::Source(format!("GPU: {e}")))?;
        }
        if slot.state.load(Ordering::Acquire) != MAPPED {
            return Err(VideoError::Source("video readback failed".into()));
        }
        {
            let data = slot.buf.slice(..).get_mapped_range().map_err(|e| VideoError::Source(format!("readback: {e:?}")))?;
            if out.len() != data.len() {
                return Err(VideoError::Encode(format!("output buffer {} bytes for a {} byte frame", out.len(), data.len())));
            }
            out.copy_from_slice(&data);
        }
        slot.buf.unmap();
        slot.state.store(IDLE, Ordering::Release);
        Ok(slot.frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_video::{Accumulator, Encoding, FrameBuffer, FrameFormat, PixelFormat};

    #[test]
    fn shader_validates() {
        let src = include_str!("convert.wgsl");
        let module = naga::front::wgsl::parse_str(src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
    }

    fn pattern(w: u32, h: u32, seed: u32) -> Vec<u8> {
        (0..w * h * 4).map(|i| if i % 4 == 3 { 255 } else { ((i.wrapping_mul(2_654_435_761).wrapping_add(seed * 97)) >> 7) as u8 }).collect()
    }

    /// The GPU path gives the CPU accumulator's NV12/P010 (no dither) to within one code value.
    #[test]
    fn matches_the_cpu_accumulator() {
        let inst = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let Ok(adapter) = pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions::default())) else { return };
        let Ok((device, queue)) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())) else { return };
        let (w, h) = (24u32, 10u32);
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = tex.create_view(&Default::default());
        let frames = [pattern(w, h, 1), pattern(w, h, 2), pattern(w, h, 3)];
        for (format, linear) in [(OutputFormat::Nv12, false), (OutputFormat::Nv12, true), (OutputFormat::P010, true)] {
            let spec = ConvertSpec { width: w, height: h, format, dither: false, average_in_linear: linear };
            assert!(unsupported(&device, wgpu::TextureFormat::Rgba8Unorm, &spec).is_none());
            let mut g = GpuConvert::new(&device, &view, wgpu::TextureFormat::Rgba8Unorm, &spec);
            let mut acc = Accumulator::new(w, h, linear);
            for (k, px) in frames.iter().enumerate() {
                queue.write_texture(
                    tex.as_image_copy(),
                    px,
                    wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
                    wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                );
                let mut enc = device.create_command_encoder(&Default::default());
                g.record(&queue, &mut enc, 7, k, frames.len()).unwrap();
                let index = queue.submit(Some(enc.finish()));
                if k + 1 == frames.len() {
                    g.submitted(index);
                }
                let mut fb = FrameBuffer::new(w, h, PixelFormat::Rgba8);
                fb.data.copy_from_slice(px);
                acc.add(&fb, FrameFormat { pixel: PixelFormat::Rgba8, encoding: Encoding::Srgb }).unwrap();
            }
            let mut gpu = vec![0u8; format.frame_bytes(w, h)];
            assert_eq!(g.receive(&device, &mut gpu).unwrap(), 7);
            let mut cpu = vec![0u8; gpu.len()];
            acc.resolve(format, false, 7, &mut cpu).unwrap();
            let worst = if format == OutputFormat::P010 {
                gpu.chunks_exact(2).zip(cpu.chunks_exact(2)).map(|(a, b)| (i32::from(u16::from_le_bytes([a[0], a[1]]) >> 6) - i32::from(u16::from_le_bytes([b[0], b[1]]) >> 6)).abs()).max()
            } else {
                gpu.iter().zip(&cpu).map(|(a, b)| (i32::from(*a) - i32::from(*b)).abs()).max()
            };
            assert!(worst.unwrap_or(0) <= 1, "{format:?} linear {linear}: largest difference {worst:?}");
        }
    }
}
