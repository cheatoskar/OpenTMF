//! `tmf_video::FrameSource` backed by the renderer: offscreen target of the export size, sub-pixel
//! jitter in the projection, readback through a ring of staging buffers with 256-byte rows.
//!
//! The pixel format follows the renderer's target format: `Rgba8Unorm` (TM's gamma values, the
//! game look) gives `Rgba8`/`Srgb`, `Rgba16Float` (linear output, see `linear_target`) gives
//! `Rgba16F`/`Linear`.
//!
//! For MP4 the sub-frames are summed and converted on the GPU ([`gpu`]); the per-sub-frame readback below is the
//! path for PNG sequences and sizes the GPU path does not take.

use glam::{Mat4, Vec3};
use tmf_video::{ConvertSpec, Encoding, FrameBuffer, FrameFormat, FrameSource, PixelFormat, SubFrame, VideoError};

use crate::renderer::{Camera, DynamicObject, SceneRenderer};

mod gpu;

const RING: usize = 3;

/// Scene state at a timeline position: camera (without jitter) and dynamic objects.
pub type SceneAt<'a> = dyn FnMut(f64) -> (Camera, Vec<DynamicObject>) + 'a;
/// The player's car-to-world matrix at a time (`SceneRenderer::set_headlight_pose`).
pub type CarAt<'a> = dyn FnMut(f64) -> Option<Mat4> + 'a;

/// Drawn over the finished picture of a sub-frame (texts, fades).
pub type Over<'a> = dyn FnMut(&mut wgpu::CommandEncoder, &wgpu::TextureView) + 'a;

struct Target {
    tex: wgpu::Texture,
    view: wgpu::TextureView,
    ring: Vec<wgpu::Buffer>,
    padded_row: u32,
}

/// The picture of an export and its way to the encoder, without the renderer: whoever owns the renderer draws a
/// sub-frame at a time and may do other things in between.
#[derive(Default)]
pub struct VideoTarget {
    target: Option<Target>,
    next: usize,
    gpu: Option<gpu::GpuConvert>,
}

pub struct RendererSource<'a> {
    renderer: &'a mut SceneRenderer,
    scene_at: Box<SceneAt<'a>>,
    car_at: Option<Box<CarAt<'a>>>,
    target: VideoTarget,
}

impl<'a> RendererSource<'a> {
    /// The renderer keeps its scene; its size is set to the export size in `prepare`.
    pub fn new(renderer: &'a mut SceneRenderer, scene_at: Box<SceneAt<'a>>) -> Self {
        RendererSource { renderer, scene_at, car_at: None, target: VideoTarget::default() }
    }

    /// Sets the car pose for every frame (headlight, TMVS spray).
    pub fn with_car(mut self, car_at: Box<CarAt<'a>>) -> Self {
        self.car_at = Some(car_at);
        self
    }

    fn pose(&mut self, t: f64) -> (Camera, Vec<DynamicObject>) {
        let shown = (self.scene_at)(t);
        if let Some(c) = self.car_at.as_mut() {
            self.renderer.set_headlight_pose(c(t));
        }
        shown
    }
}

/// Shifts the projection by `jitter_px` (x right, y down) in a `size` viewport.
pub fn jitter_projection(proj: Mat4, jitter_px: [f32; 2], size: (u32, u32)) -> Mat4 {
    let dx = 2.0 * jitter_px[0] / size.0 as f32;
    let dy = -2.0 * jitter_px[1] / size.1 as f32;
    Mat4::from_translation(Vec3::new(dx, dy, 0.0)) * proj
}

fn pixel_of(format: wgpu::TextureFormat) -> Option<(PixelFormat, Encoding)> {
    use wgpu::TextureFormat as F;
    match format {
        F::Rgba8Unorm | F::Rgba8UnormSrgb | F::Bgra8Unorm | F::Bgra8UnormSrgb => Some((PixelFormat::Rgba8, Encoding::Srgb)),
        F::Rgba16Float => Some((PixelFormat::Rgba16F, Encoding::Linear)),
        _ => None,
    }
}

fn blue_first(format: wgpu::TextureFormat) -> bool {
    matches!(format, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb)
}

impl VideoTarget {
    pub fn format(renderer: &SceneRenderer) -> FrameFormat {
        let (pixel, encoding) = pixel_of(renderer.format()).unwrap_or((PixelFormat::Rgba8, Encoding::Srgb));
        FrameFormat { pixel, encoding }
    }

    /// Sets the renderer to the export's size and waits for its textures.
    pub fn prepare(&mut self, renderer: &mut SceneRenderer, width: u32, height: u32) -> tmf_video::Result<()> {
        let format = renderer.format();
        let (pixel, _) = pixel_of(format)
            .ok_or_else(|| VideoError::Settings(format!("renderer format {format:?} cannot be exported")))?;
        renderer.resize(width, height);
        let device = renderer.device().clone();
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("tmf-render-video"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let padded_row = (width * pixel.bytes_per_pixel() as u32).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let ring = (0..RING)
            .map(|_| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("tmf-render-video-readback"),
                    size: u64::from(padded_row) * u64::from(height),
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            })
            .collect();
        renderer.wait_for_textures(std::time::Duration::from_secs(30));
        self.target = Some(Target { tex, view, ring, padded_row });
        Ok(())
    }

    pub fn begin_converted(&mut self, renderer: &SceneRenderer, spec: &ConvertSpec) -> tmf_video::Result<bool> {
        let t = self.target.as_ref().ok_or_else(|| VideoError::Settings("prepare was not called".into()))?;
        let format = renderer.format();
        if let Some(why) = gpu::unsupported(renderer.device(), format, spec) {
            eprintln!("Video: averaging on the CPU ({why})");
            return Ok(false);
        }
        self.gpu = Some(gpu::GpuConvert::new(renderer.device(), &t.view, format, spec));
        Ok(true)
    }

    fn draw(&self, renderer: &mut SceneRenderer, sub: &SubFrame, samples: u32, shown: (Camera, Vec<DynamicObject>), over: Option<&mut Over>) -> tmf_video::Result<wgpu::CommandEncoder> {
        let t = self.target.as_ref().ok_or_else(|| VideoError::Settings("prepare was not called".into()))?;
        let (mut cam, dynamic) = shown;
        renderer.export_samples = samples;
        renderer.exporting = true;
        cam.proj = jitter_projection(cam.proj, sub.jitter_px, (t.tex.width(), t.tex.height()));
        renderer.set_time(Some(sub.time_s));
        let mut enc = renderer.device().create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("tmf-render-video") });
        renderer.render(&mut enc, &t.view, &cam, &dynamic);
        if let Some(over) = over {
            over(&mut enc, &t.view);
        }
        Ok(enc)
    }

    /// Sub-frame `sub`, number `k` of `n` of video frame `frame`, into the sum on the GPU. One submit per sub-frame: the
    /// renderer writes its uniforms through the queue. Nothing here waits for the GPU.
    #[allow(clippy::too_many_arguments)]
    pub fn submit(&mut self, renderer: &mut SceneRenderer, frame: u64, (k, n): (usize, usize), sub: &SubFrame, shown: (Camera, Vec<DynamicObject>), over: Option<&mut Over>) -> tmf_video::Result<()> {
        let mut enc = self.draw(renderer, sub, n as u32, shown, over)?;
        let g = self.gpu.as_mut().ok_or_else(|| VideoError::Settings("begin_converted was not called".into()))?;
        let queue = renderer.queue().clone();
        g.record(&queue, &mut enc, frame, k, n)?;
        let index = queue.submit(Some(enc.finish()));
        if k + 1 == n {
            g.submitted(index);
        }
        let _ = renderer.device().poll(wgpu::PollType::Poll);
        Ok(())
    }

    pub fn frames_in_flight(&self) -> usize {
        self.gpu.as_ref().map_or(0, gpu::GpuConvert::in_flight)
    }

    pub fn receive(&mut self, renderer: &SceneRenderer, out: &mut [u8]) -> tmf_video::Result<u64> {
        let g = self.gpu.as_mut().ok_or_else(|| VideoError::Settings("begin_converted was not called".into()))?;
        g.receive(renderer.device(), out)
    }

    /// Sub-frame `sub` read back. Sub-frame times are only known one call at a time, so each call waits for its own
    /// readback; the ring reuses the staging buffers.
    pub fn read(&mut self, renderer: &mut SceneRenderer, sub: &SubFrame, shown: (Camera, Vec<DynamicObject>), over: Option<&mut Over>, out: &mut FrameBuffer) -> tmf_video::Result<()> {
        let mut enc = self.draw(renderer, sub, sub.count, shown, over)?;
        let t = self.target.as_ref().ok_or_else(|| VideoError::Settings("prepare was not called".into()))?;
        let (w, h) = (t.tex.width(), t.tex.height());
        if out.width != w || out.height != h {
            return Err(VideoError::Settings(format!("frame buffer {}x{} for a {w}x{h} target", out.width, out.height)));
        }
        let buf = &t.ring[self.next % RING];
        self.next += 1;
        enc.copy_texture_to_buffer(
            t.tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(t.padded_row),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        renderer.queue().submit(Some(enc.finish()));
        let slice = buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        renderer
            .device()
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| VideoError::Source(format!("GPU: {e}")))?;
        rx.recv()
            .map_err(|e| VideoError::Source(format!("readback: {e}")))?
            .map_err(|e| VideoError::Source(format!("readback: {e:?}")))?;
        {
            let data = slice
                .get_mapped_range()
                .map_err(|e| VideoError::Source(format!("readback: {e:?}")))?;
            let row = w as usize * out.pixel.bytes_per_pixel();
            for y in 0..h as usize {
                out.data[y * out.stride..][..row].copy_from_slice(&data[y * t.padded_row as usize..][..row]);
            }
        }
        buf.unmap();
        if blue_first(renderer.format()) {
            for p in out.data.as_chunks_mut::<4>().0 {
                p.swap(0, 2);
            }
        }
        Ok(())
    }

    /// The renderer is one of a window again; its size stays the export's.
    pub fn finish(&mut self, renderer: &mut SceneRenderer) {
        renderer.export_samples = 1;
        renderer.exporting = false;
        *self = VideoTarget::default();
    }
}

impl FrameSource for RendererSource<'_> {
    fn format(&self) -> FrameFormat {
        VideoTarget::format(self.renderer)
    }

    fn prepare(&mut self, width: u32, height: u32) -> tmf_video::Result<()> {
        self.target.prepare(self.renderer, width, height)
    }

    fn begin_converted(&mut self, spec: &ConvertSpec) -> tmf_video::Result<bool> {
        self.target.begin_converted(self.renderer, spec)
    }

    fn submit_frame(&mut self, frame: u64, subs: &[SubFrame]) -> tmf_video::Result<()> {
        for (k, sub) in subs.iter().enumerate() {
            let shown = self.pose(sub.time_s);
            self.target.submit(self.renderer, frame, (k, subs.len()), sub, shown, None)?;
        }
        Ok(())
    }

    fn frames_in_flight(&self) -> usize {
        self.target.frames_in_flight()
    }

    fn receive_frame(&mut self, out: &mut [u8]) -> tmf_video::Result<u64> {
        self.target.receive(self.renderer, out)
    }

    fn render(&mut self, sub: &SubFrame, out: &mut FrameBuffer) -> tmf_video::Result<()> {
        let shown = self.pose(sub.time_s);
        self.target.read(self.renderer, sub, shown, None, out)
    }

    fn finish(&mut self) {
        self.target.finish(self.renderer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jitter_shifts_ndc_by_pixels() {
        let proj = glam::camera::rh::proj::directx::perspective(1.0, 16.0 / 9.0, 0.3, 100.0);
        let p = glam::Vec4::new(0.3, -0.2, -10.0, 1.0);
        let a = proj * p;
        let b = jitter_projection(proj, [0.5, 0.25], (1280, 720)) * p;
        let (na, nb) = (a.truncate() / a.w, b.truncate() / b.w);
        assert!((nb.x - na.x - 2.0 * 0.5 / 1280.0).abs() < 1e-6);
        assert!((nb.y - na.y + 2.0 * 0.25 / 720.0).abs() < 1e-6);
        assert!((nb.z - na.z).abs() < 1e-7);
    }
}
