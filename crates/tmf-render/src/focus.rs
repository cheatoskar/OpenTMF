//! The focus distance of TMVS photo mode (shaders/tmvs.hlsl:4270 `PS_Focus`, pipeline.cpp:4116-4127; MIT): the harmonic
//! mean of nine depths around the clicked point, or around the usual spot, eased over a quarter of a second. TMVS keeps
//! it in a 1x1 target for its own blur; here the blur is the pack's, which takes the distance as its `FocusDistance`.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Instant;

/// `SKY_Z` of the depth pass; the mean counts nothing farther than 3000 m.
const FAR: f32 = 3000.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Free,
    /// The copy is recorded and goes to the queue with the frame.
    Written,
    Mapping,
}

pub(crate) struct FocusProbe {
    buf: wgpu::Buffer,
    stage: Stage,
    done: Arc<AtomicU32>,
    /// linear depth = a / (d + b) of the copied frame.
    lin: (f32, f32),
    value: Option<f32>,
    last: Instant,
}

/// The nine sample points: `PS_Focus`'s spread and spot, clamped to the picture as its sampler does.
fn points(clicked: Option<[f32; 2]>, size: (u32, u32)) -> [[u32; 2]; 9] {
    let (at, spread) = clicked.map_or(([0.5, 0.56], 0.05), |p| (p, 0.006));
    std::array::from_fn(|k| {
        let (i, j) = ((k % 3) as f32 - 1.0, (k / 3) as f32 - 1.0);
        let px = |c: f32, n: u32| ((c * n as f32).max(0.0) as u32).min(n.saturating_sub(1));
        [px(at[0] + i * spread, size.0), px(at[1] + j * spread, size.1)]
    })
}

fn harmonic_mean(depths: &[f32], (a, b): (f32, f32)) -> f32 {
    let inv: f32 = depths.iter().map(|&d| if d <= 0.0 { 1.0 / FAR } else { 1.0 / (a / (d + b)).clamp(1e-3, FAR) }).sum();
    depths.len() as f32 / inv
}

/// pipeline.cpp:4122: 1 - exp(-dt * 4) of the way; the first value at once.
fn ease(previous: Option<f32>, focus: f32, dt: f32) -> f32 {
    previous.map_or(focus, |p| p + (focus - p) * (1.0 - (-dt * 4.0).exp()))
}

impl FocusProbe {
    pub(crate) fn new(device: &wgpu::Device) -> FocusProbe {
        FocusProbe {
            buf: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("tmf-render-focus"),
                size: 36,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            stage: Stage::Free,
            done: Arc::default(),
            lin: (0.0, 0.0),
            value: None,
            last: Instant::now(),
        }
    }

    pub(crate) fn value(&self) -> Option<f32> {
        self.value
    }

    /// Records the copy of this frame's depths (R32F, reversed Z) unless one is still under way.
    pub(crate) fn copy(&mut self, encoder: &mut wgpu::CommandEncoder, depth: &wgpu::Texture, clicked: Option<[f32; 2]>, lin: (f32, f32)) {
        if self.stage != Stage::Free {
            return;
        }
        for (k, [x, y]) in points(clicked, (depth.width(), depth.height())).into_iter().enumerate() {
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo { texture: depth, mip_level: 0, origin: wgpu::Origin3d { x, y, z: 0 }, aspect: wgpu::TextureAspect::All },
                wgpu::TexelCopyBufferInfo {
                    buffer: &self.buf,
                    layout: wgpu::TexelCopyBufferLayout { offset: k as u64 * 4, bytes_per_row: None, rows_per_image: None },
                },
                wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            );
        }
        self.lin = lin;
        self.stage = Stage::Written;
    }

    /// Before the next frame is recorded: maps the submitted copy and takes a finished one, never waiting.
    pub(crate) fn collect(&mut self, device: &wgpu::Device) {
        if self.stage == Stage::Written {
            self.done.store(0, Ordering::Release);
            let done = Arc::clone(&self.done);
            self.buf.slice(..).map_async(wgpu::MapMode::Read, move |r| done.store(if r.is_ok() { 1 } else { 2 }, Ordering::Release));
            self.stage = Stage::Mapping;
        }
        if self.stage != Stage::Mapping {
            return;
        }
        let _ = device.poll(wgpu::PollType::Poll);
        match self.done.load(Ordering::Acquire) {
            0 => return,
            1 => {
                let depths: Option<Vec<f32>> = self.buf.slice(..).get_mapped_range().ok().map(|v| bytemuck::pod_collect_to_vec(&v));
                self.buf.unmap();
                if let Some(d) = depths {
                    let now = Instant::now();
                    self.value = Some(ease(self.value, harmonic_mean(&d, self.lin), now.duration_since(self.last).as_secs_f32()));
                    self.last = now;
                }
            }
            _ => {}
        }
        self.stage = Stage::Free;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nine_points_around_the_click_or_the_usual_spot() {
        let p = points(None, (1000, 500));
        assert_eq!((p[4], p[0], p[8]), ([500, 280], [450, 255], [550, 305]));
        let p = points(Some([0.0, 1.0]), (1000, 500));
        assert_eq!((p[4], p[0], p[8]), ([0, 499], [0, 497], [6, 499]));
    }

    #[test]
    fn mean_and_easing_as_in_ps_focus() {
        // Reversed infinite depth: z = 0.2 / d.
        let lin = (0.2, 0.0);
        assert!((harmonic_mean(&[0.02; 9], lin) - 10.0).abs() < 1e-3);
        assert!((harmonic_mean(&[0.0; 9], lin) - FAR).abs() < 1.0, "the sky");
        assert_eq!(ease(None, 10.0, 0.0), 10.0);
        assert!((ease(Some(0.0), 10.0, 0.25) - 6.321).abs() < 1e-3);
    }
}
