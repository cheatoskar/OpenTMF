//! Visibility of the sun flare and of the block light flares: the original issues an occlusion
//! query for the light's point and shows the flare while any sample passes; the result is read back frames
//! later (a ring of four queries). Here: one occlusion query per frame around a tiny quad at the sun, pinned to
//! the far plane like the flare, read back through a ring of buffers. Without the query the whole flare showed
//! wherever its quad was not covered, e.g. a large halo around a stand roof that hides the sun itself (capture 018).
//! Block light flares: the original casts a ray from the eye to the light, shortened by the flare's bias
//! (`LensFlareOccIsVisible` 00957380); here one query per flare around a tiny depth-tested quad at that point.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

const RING: usize = 3;
/// Block light flares queried per frame at most.
pub(crate) const FLARE_MAX: usize = 255;
/// Queries per ring slot: the sun, then the flares.
const STRIDE: u32 = 1 + FLARE_MAX as u32;
const SLOT_BYTES: u64 = STRIDE as u64 * 8;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Free,
    Written,
    Mapping,
}

struct Slot {
    buf: wgpu::Buffer,
    state: State,
    /// Frame number of the query in this slot; the newest result wins.
    seq: u64,
    /// 0 pending, 1 mapped, 2 failed.
    done: Arc<AtomicU8>,
    /// Flare ids of the queries after the sun's, in order.
    flares: Vec<u32>,
}

pub(crate) struct SunOcclusion {
    set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    ring: Vec<Slot>,
    /// Ring slot written by the current frame.
    current: Option<usize>,
    /// Last result: samples passed.
    visible: Option<bool>,
    /// Frame number of `visible` and of the next query.
    visible_seq: u64,
    seq: u64,
    /// Flare ids queried by the current frame (`queue_flares`).
    queued: Vec<u32>,
    /// Last result per flare id.
    flare_visible: Vec<Option<bool>>,
}

impl SunOcclusion {
    pub fn new(device: &wgpu::Device) -> Self {
        let set = device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("tmf-render-sun-occlusion"),
            ty: wgpu::QueryType::Occlusion,
            count: RING as u32 * STRIDE,
        });
        let resolve = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tmf-render-sun-occlusion-resolve"),
            size: RING as u64 * SLOT_BYTES.next_multiple_of(wgpu::QUERY_RESOLVE_BUFFER_ALIGNMENT),
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let ring = (0..RING)
            .map(|_| Slot {
                buf: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("tmf-render-sun-occlusion-read"),
                    size: SLOT_BYTES,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
                state: State::Free,
                seq: 0,
                done: Arc::new(AtomicU8::new(0)),
                flares: Vec::new(),
            })
            .collect();
        SunOcclusion {
            set,
            resolve,
            ring,
            current: None,
            visible: None,
            visible_seq: 0,
            seq: 0,
            queued: Vec::new(),
            flare_visible: Vec::new(),
        }
    }

    /// Takes finished results, maps the slots the last frame wrote and picks this frame's slot. The very first
    /// result is waited for, so that a single rendered frame (screenshots) already has it.
    pub fn collect(&mut self, device: &wgpu::Device) {
        let _ = device.poll(wgpu::PollType::Poll);
        self.take_done();
        for s in &mut self.ring {
            if s.state == State::Written {
                s.state = State::Mapping;
                s.done.store(0, Ordering::Release);
                let done = Arc::clone(&s.done);
                let bytes = (1 + s.flares.len() as u64) * 8;
                s.buf.slice(..bytes).map_async(wgpu::MapMode::Read, move |r| {
                    done.store(if r.is_ok() { 1 } else { 2 }, Ordering::Release);
                });
            }
        }
        if self.visible.is_none() && self.ring.iter().any(|s| s.state == State::Mapping) {
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            self.take_done();
        }
        self.current = self.ring.iter().position(|s| s.state == State::Free);
        self.queued.clear();
    }

    fn take_done(&mut self) {
        for s in &mut self.ring {
            if s.state != State::Mapping {
                continue;
            }
            match s.done.load(Ordering::Acquire) {
                1 => {
                    let bytes = (1 + s.flares.len() as u64) * 8;
                    let counts: Option<Vec<u64>> = s.buf.slice(..bytes).get_mapped_range().ok().map(|v| {
                        v.chunks_exact(8).map(|c| u64::from_le_bytes(c.try_into().unwrap_or([0; 8]))).collect()
                    });
                    s.buf.unmap();
                    s.state = State::Free;
                    if let Some(n) = counts.filter(|_| s.seq >= self.visible_seq) {
                        self.visible = Some(n[0] > 0);
                        self.visible_seq = s.seq;
                        for (&id, &c) in s.flares.iter().zip(&n[1..]) {
                            if let Some(v) = self.flare_visible.get_mut(id as usize) {
                                *v = Some(c > 0);
                            }
                        }
                    }
                }
                2 => s.state = State::Free,
                _ => {}
            }
        }
    }

    /// `None` until the first result: the flare shows.
    pub fn visible(&self) -> Option<bool> {
        self.visible
    }

    /// Forget the last result (scene or mood change, or a still that must not use the previous camera's):
    /// the next `collect` waits for the queries in flight.
    pub fn reset(&mut self) {
        self.visible = None;
        self.visible_seq = self.seq;
        self.flare_visible.iter_mut().for_each(|v| *v = None);
    }

    /// A new list of `count` block light flares: their results are forgotten.
    pub fn reset_flares(&mut self, count: usize) {
        self.flare_visible = vec![None; count];
    }

    /// Last result of a block light flare; `None` before its first.
    pub fn flare_visible(&self, id: u32) -> Option<bool> {
        self.flare_visible.get(id as usize).copied().flatten()
    }

    /// Flare ids this frame queries (at most `FLARE_MAX`), in the order of `flare_index`. Without a free slot none.
    pub fn queue_flares(&mut self, ids: impl IntoIterator<Item = u32>) -> &[u32] {
        self.queued.clear();
        if self.current.is_some() {
            self.queued.extend(ids.into_iter().take(FLARE_MAX));
        }
        &self.queued
    }

    /// The query set for the main pass, when this frame queries.
    pub fn query_set(&self) -> Option<&wgpu::QuerySet> {
        self.current.map(|_| &self.set)
    }

    pub fn index(&self) -> Option<u32> {
        self.current.map(|i| i as u32 * STRIDE)
    }

    /// Query index of the `k`-th queued flare.
    pub fn flare_index(&self, k: usize) -> Option<u32> {
        self.current.filter(|_| k < self.queued.len()).map(|i| i as u32 * STRIDE + 1 + k as u32)
    }

    /// After the main pass: resolve this frame's queries into its readback slot. `queried`: the sun's and the
    /// queued flares' queries were all written.
    pub fn resolve(&mut self, encoder: &mut wgpu::CommandEncoder, queried: bool) {
        let Some(i) = self.current.take() else { return };
        let flares = std::mem::take(&mut self.queued);
        if !queried {
            return;
        }
        let n = 1 + flares.len() as u32;
        let first = i as u32 * STRIDE;
        let at = i as u64 * SLOT_BYTES.next_multiple_of(wgpu::QUERY_RESOLVE_BUFFER_ALIGNMENT);
        encoder.resolve_query_set(&self.set, first..first + n, &self.resolve, at);
        encoder.copy_buffer_to_buffer(&self.resolve, at, &self.ring[i].buf, 0, Some(u64::from(n) * 8));
        self.seq += 1;
        let slot = &mut self.ring[i];
        slot.seq = self.seq;
        slot.flares = flares;
        slot.state = State::Written;
    }
}

#[cfg(test)]
mod tests {
    /// A full-screen triangle inside an occlusion query must report samples. Skips without a GPU.
    #[test]
    fn occlusion_query_counts_samples() {
        let inst = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let Ok(adapter) = pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions::default())) else { return };
        let Ok((device, queue)) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())) else { return };
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(
                "@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> { let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u)); return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0); }
                 @fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }".into(),
            ),
        });
        let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: None,
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::TextureFormat::Rgba8Unorm.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: 16, height: 16, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = tex.create_view(&Default::default());
        let mut occ = super::SunOcclusion::new(&device);
        for _ in 0..3 {
            occ.collect(&device);
            let mut enc = device.create_command_encoder(&Default::default());
            {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: occ.query_set(),
                    multiview_mask: None,
                });
                pass.set_pipeline(&pipe);
                pass.begin_occlusion_query(occ.index().unwrap());
                pass.draw(0..3, 0..1);
                pass.end_occlusion_query();
            }
            occ.resolve(&mut enc, true);
            queue.submit(Some(enc.finish()));
        }
        occ.collect(&device);
        assert_eq!(occ.visible(), Some(true));
    }
}
