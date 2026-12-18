//! What the renderer provides: one sub-frame rendered at a given time and sub-pixel offset.

use crate::accum::OutputFormat;
use crate::error::Result;
use crate::timing::SubFrame;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    /// 8 bit per channel, RGBA byte order.
    Rgba8,
    /// 16 bit float per channel (little endian), RGBA.
    Rgba16F,
}

impl PixelFormat {
    pub fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Rgba8 => 4,
            Self::Rgba16F => 8,
        }
    }
}

/// How channel values relate to light.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    /// Display-referred sRGB-encoded values in 0..1 (what the game outputs). Averaged as they are
    /// unless `ExportSettings::average_in_linear` is set.
    Srgb,
    /// Scene-linear light (values above 1 allowed). Averaged linearly, clamped and sRGB-encoded once.
    Linear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameFormat {
    pub pixel: PixelFormat,
    pub encoding: Encoding,
}

/// CPU copy of a rendered sub-frame, top row first. `stride` is in bytes (GPU readbacks pad rows).
#[derive(Clone, Debug)]
pub struct FrameBuffer {
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub pixel: PixelFormat,
    pub data: Vec<u8>,
}

impl FrameBuffer {
    pub fn new(width: u32, height: u32, pixel: PixelFormat) -> Self {
        let stride = width as usize * pixel.bytes_per_pixel();
        Self { width, height, stride, pixel, data: vec![0; stride * height as usize] }
    }

    pub fn row(&self, y: usize) -> &[u8] {
        &self.data[y * self.stride..y * self.stride + self.width as usize * self.pixel.bytes_per_pixel()]
    }

    pub fn is_valid(&self) -> bool {
        self.stride >= self.width as usize * self.pixel.bytes_per_pixel()
            && self.data.len() >= self.stride * self.height as usize
    }
}

/// Implemented by the renderer (offscreen target + readback) and by test scenes.
///
/// `render` is called `settings.sub_frames_per_frame()` times per video frame, always in
/// ascending time order, from the thread that drives the export. The implementation may keep a
/// readback ring and return an earlier result as long as it fills `out` completely before returning.
pub trait FrameSource {
    fn format(&self) -> FrameFormat;

    /// Called once before the first frame with the output size.
    fn prepare(&mut self, _width: u32, _height: u32) -> Result<()> {
        Ok(())
    }

    /// Renders the scene at `sub.time_s` into `out` (already sized `width x height` with the
    /// source's pixel format). Every pixel samples the scene at its centre plus `sub.jitter_px`
    /// (x right, y down, in pixels); a rasteriser adds `2 * jitter / size` to the NDC x and
    /// `-2 * jitter / size` to the NDC y of the projection.
    fn render(&mut self, sub: &SubFrame, out: &mut FrameBuffer) -> Result<()>;

    /// Optional path where the source averages and converts itself (on the GPU): `Ok(true)` makes the
    /// export call [`FrameSource::submit_frame`] and [`FrameSource::receive_frame`] instead of `render`.
    /// Called after `prepare`.
    fn begin_converted(&mut self, _spec: &ConvertSpec) -> Result<bool> {
        Ok(false)
    }

    /// Renders all sub-frames of video frame `frame` (ascending time), averages them and queues the
    /// conversion. Must not wait for the result.
    fn submit_frame(&mut self, _frame: u64, _subs: &[SubFrame]) -> Result<()> {
        Err(crate::VideoError::Source("this source has no converted path".into()))
    }

    /// Frames submitted and not yet received.
    fn frames_in_flight(&self) -> usize {
        0
    }

    /// Waits for the oldest submitted frame and writes it into `out` (`spec.format.frame_bytes`); returns its number.
    fn receive_frame(&mut self, _out: &mut [u8]) -> Result<u64> {
        Err(crate::VideoError::Source("this source has no converted path".into()))
    }

    /// Called after the last frame (or on cancel) to release GPU resources.
    fn finish(&mut self) {}
}

/// What a converting source delivers: the average of each frame's sub-frames in `format`, with the same
/// meaning as [`crate::Accumulator`] (`average_in_linear` for 8-bit display values, dither for 8-bit YUV).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConvertSpec {
    pub width: u32,
    pub height: u32,
    pub format: OutputFormat,
    pub dither: bool,
    pub average_in_linear: bool,
}
