//! Float accumulation of sub-frames (TMVS: "summed in float, graded once") and the conversion of
//! the average to what the encoder wants: RGB8/16 for PNG, NV12/P010 (BT.709, limited range) for ffmpeg.

use std::sync::OnceLock;

use crate::error::{Result, VideoError};
use crate::half::f16_to_f32;
use crate::settings::BitDepth;
use crate::source::{Encoding, FrameBuffer, FrameFormat, PixelFormat};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputFormat {
    Rgb8,
    Rgb16,
    /// Y plane, then interleaved CbCr at half resolution; 8 bit.
    Nv12,
    /// Like NV12 with 10 bit values in the high bits of 16 bit little-endian words.
    P010,
}

impl OutputFormat {
    pub fn frame_bytes(self, w: u32, h: u32) -> usize {
        let px = w as usize * h as usize;
        match self {
            Self::Rgb8 => px * 3,
            Self::Rgb16 => px * 6,
            Self::Nv12 => px * 3 / 2,
            Self::P010 => px * 3,
        }
    }

    /// The ffmpeg `-pix_fmt` name of a raw input in this format.
    pub fn ffmpeg_name(self) -> &'static str {
        match self {
            Self::Rgb8 => "rgb24",
            Self::Rgb16 => "rgb48le",
            Self::Nv12 => "nv12",
            Self::P010 => "p010le",
        }
    }

    pub fn for_video(depth: BitDepth) -> Self {
        match depth {
            BitDepth::Eight => Self::Nv12,
            BitDepth::Ten => Self::P010,
        }
    }
}

const LUT_STEPS: usize = 4096;
/// The game's transfer: the renderer's float target stores `value^2.2` (`write_globals`), not the sRGB curve.
pub const GAMMA: f32 = 2.2;

struct Luts {
    /// 8 bit display value to linear light.
    decode: [f32; 256],
    /// Linear 0..1 to display values, sampled at LUT_STEPS + 1 points.
    encode: Vec<f32>,
}

fn luts() -> &'static Luts {
    static L: OnceLock<Luts> = OnceLock::new();
    L.get_or_init(|| {
        let mut decode = [0.0; 256];
        for (i, d) in decode.iter_mut().enumerate() {
            *d = (i as f32 / 255.0).powf(GAMMA);
        }
        let encode = (0..=LUT_STEPS)
            .map(|i| {
                (i as f32 / LUT_STEPS as f32).powf(1.0 / GAMMA)
            })
            .collect();
        Luts { decode, encode }
    })
}

fn encode_srgb(l: f32, lut: &[f32]) -> f32 {
    let x = l.clamp(0.0, 1.0) * LUT_STEPS as f32;
    // The curve is too steep near black for linear interpolation (up to 4 P010 codes off).
    if x < 16.0 {
        return l.max(0.0).powf(1.0 / GAMMA);
    }
    let i = (x as usize).min(LUT_STEPS - 1);
    let f = x - i as f32;
    lut[i] + (lut[i + 1] - lut[i]) * f
}

fn bands(rows: usize, pixels: usize) -> usize {
    let threads = if pixels < 200_000 {
        1
    } else {
        std::thread::available_parallelism().map_or(1, |n| n.get()).min(8)
    };
    // even number of rows per band keeps 4:2:0 pairs together
    (rows.div_ceil(threads) + 1) & !1
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Domain {
    /// Sums hold display-encoded values.
    Encoded,
    /// Sums hold linear light; the average is sRGB-encoded at the end.
    Linear,
}

pub struct Accumulator {
    width: u32,
    height: u32,
    sum: Vec<f32>,
    count: u32,
    domain: Domain,
    average_in_linear: bool,
}

impl Accumulator {
    pub fn new(width: u32, height: u32, average_in_linear: bool) -> Self {
        Self {
            width,
            height,
            sum: vec![0.0; width as usize * height as usize * 3],
            count: 0,
            domain: Domain::Encoded,
            average_in_linear,
        }
    }

    pub fn clear(&mut self) {
        self.sum.fill(0.0);
        self.count = 0;
    }

    pub fn count(&self) -> u32 {
        self.count
    }

    /// Adds one sub-frame with weight 1 (the average divides by the count).
    pub fn add(&mut self, buf: &FrameBuffer, format: FrameFormat) -> Result<()> {
        if buf.width != self.width || buf.height != self.height || !buf.is_valid() || buf.pixel != format.pixel {
            return Err(VideoError::Source(format!(
                "frame buffer {}x{} {:?} does not match the export ({}x{})",
                buf.width, buf.height, buf.pixel, self.width, self.height
            )));
        }
        let domain = match (format.encoding, format.pixel) {
            (Encoding::Linear, _) => Domain::Linear,
            (Encoding::Srgb, PixelFormat::Rgba8) if self.average_in_linear => Domain::Linear,
            _ => Domain::Encoded,
        };
        if self.count == 0 {
            self.domain = domain;
        }
        let w = self.width as usize;
        let rows = self.height as usize;
        let band = bands(rows, w * rows);
        let lut = luts();
        let to_linear = domain == Domain::Linear && format.encoding == Encoding::Srgb;
        let work = |y0: usize, chunk: &mut [f32]| {
            for (r, out) in chunk.chunks_exact_mut(w * 3).enumerate() {
                let row = buf.row(y0 + r);
                match buf.pixel {
                    PixelFormat::Rgba8 => {
                        for (o, px) in out.chunks_exact_mut(3).zip(row.chunks_exact(4)) {
                            for c in 0..3 {
                                o[c] += if to_linear { lut.decode[px[c] as usize] } else { f32::from(px[c]) * (1.0 / 255.0) };
                            }
                        }
                    }
                    PixelFormat::Rgba16F => {
                        for (o, px) in out.chunks_exact_mut(3).zip(row.chunks_exact(8)) {
                            for c in 0..3 {
                                let v = f16_to_f32(u16::from_le_bytes([px[c * 2], px[c * 2 + 1]]));
                                o[c] += if v.is_finite() { v.max(0.0) } else { 0.0 };
                            }
                        }
                    }
                }
            }
        };
        if band >= rows {
            work(0, &mut self.sum);
        } else {
            std::thread::scope(|s| {
                for (i, chunk) in self.sum.chunks_mut(band * w * 3).enumerate() {
                    let work = &work;
                    s.spawn(move || work(i * band, chunk));
                }
            });
        }
        self.count += 1;
        Ok(())
    }

    /// Averages and converts into `out` (sized `OutputFormat::frame_bytes`). `frame` varies the dither.
    pub fn resolve(&self, fmt: OutputFormat, dither: bool, frame: u64, out: &mut [u8]) -> Result<()> {
        if self.count == 0 {
            return Err(VideoError::Source("no sub-frame accumulated".into()));
        }
        let (w, h) = (self.width as usize, self.height as usize);
        if out.len() != fmt.frame_bytes(self.width, self.height) {
            return Err(VideoError::Encode("output buffer has the wrong size".into()));
        }
        let inv = 1.0 / self.count as f32;
        let lut = luts();
        let linear = self.domain == Domain::Linear;
        // Display-encoded value of a pixel after averaging.
        let px = |i: usize| -> [f32; 3] {
            let s = &self.sum[i * 3..i * 3 + 3];
            let mut v = [s[0] * inv, s[1] * inv, s[2] * inv];
            for c in &mut v {
                *c = if linear { encode_srgb(*c, &lut.encode) } else { c.clamp(0.0, 1.0) };
            }
            v
        };
        let band = bands(h, w * h);
        let salt = frame.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        match fmt {
            OutputFormat::Rgb8 | OutputFormat::Rgb16 => {
                let bpp = if fmt == OutputFormat::Rgb8 { 3 } else { 6 };
                let work = |y0: usize, chunk: &mut [u8]| {
                    for (r, row) in chunk.chunks_exact_mut(w * bpp).enumerate() {
                        for x in 0..w {
                            let v = px((y0 + r) * w + x);
                            for (c, &val) in v.iter().enumerate() {
                                if fmt == OutputFormat::Rgb8 {
                                    row[x * 3 + c] = (val * 255.0 + 0.5) as u8;
                                } else {
                                    let q = (val * 65535.0 + 0.5) as u16;
                                    row[x * 6 + c * 2..x * 6 + c * 2 + 2].copy_from_slice(&q.to_le_bytes());
                                }
                            }
                        }
                    }
                };
                run_bands(out, w * bpp, band, h, work);
            }
            OutputFormat::Nv12 | OutputFormat::P010 => {
                let ten = fmt == OutputFormat::P010;
                let (y_plane, uv_plane) = out.split_at_mut(w * h * if ten { 2 } else { 1 });
                let sample = if ten { 2 } else { 1 };
                std::thread::scope(|s| {
                    let y_rows = band * w * sample;
                    let uv_rows = band / 2 * w * sample;
                    for (i, (yc, uc)) in y_plane.chunks_mut(y_rows).zip(uv_plane.chunks_mut(uv_rows)).enumerate() {
                        let px = &px;
                        let y0 = i * band;
                        let mut job = move || yuv_band(px, w, y0, yc, uc, ten, dither, salt);
                        if band >= h {
                            job();
                        } else {
                            s.spawn(job);
                        }
                    }
                });
            }
        }
        Ok(())
    }
}

fn run_bands<F>(out: &mut [u8], row_bytes: usize, band: usize, rows: usize, work: F)
where
    F: Fn(usize, &mut [u8]) + Sync,
{
    if band >= rows {
        work(0, out);
        return;
    }
    std::thread::scope(|s| {
        for (i, chunk) in out.chunks_mut(band * row_bytes).enumerate() {
            let work = &work;
            s.spawn(move || work(i * band, chunk));
        }
    });
}

/// BT.709 limited range. `px` returns display-encoded R'G'B' in 0..1.
#[allow(clippy::too_many_arguments)]
fn yuv_band(
    px: &(impl Fn(usize) -> [f32; 3] + Sync),
    w: usize,
    y0: usize,
    y_out: &mut [u8],
    uv_out: &mut [u8],
    ten: bool,
    dither: bool,
    salt: u64,
) {
    const KR: f32 = 0.2126;
    const KB: f32 = 0.0722;
    const KG: f32 = 1.0 - KR - KB;
    let (ymax, cmax, yoff, coff, shift) = if ten { (876.0, 896.0, 64.0, 512.0, 6) } else { (219.0, 224.0, 16.0, 128.0, 0) };
    // Dither only 8 bit: 10 bit steps are already below the visible threshold.
    let noise = |idx: usize| -> f32 {
        if !dither || ten {
            return 0.0;
        }
        let mut h = (idx as u64).wrapping_mul(0xff51_afd7_ed55_8ccd) ^ salt;
        h ^= h >> 33;
        h = h.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        h ^= h >> 29;
        let a = (h & 0xffff) as f32 / 65536.0;
        let b = ((h >> 16) & 0xffff) as f32 / 65536.0;
        a - b
    };
    let quant = |v: f32, idx: usize| -> u16 {
        let q = (v + noise(idx) + 0.5).floor().clamp(0.0, if ten { 1023.0 } else { 255.0 });
        (q as u16) << shift
    };
    let put = |buf: &mut [u8], i: usize, v: u16| {
        if ten {
            buf[i * 2..i * 2 + 2].copy_from_slice(&v.to_le_bytes());
        } else {
            buf[i] = v as u8;
        }
    };
    let rows = y_out.len() / (w * if ten { 2 } else { 1 });
    for r in 0..rows {
        for x in 0..w {
            let [rr, gg, bb] = px((y0 + r) * w + x);
            let y = KR * rr + KG * gg + KB * bb;
            let v = quant(y * ymax + yoff, (y0 + r) * w + x);
            put(y_out, r * w + x, v);
        }
    }
    for r in 0..rows / 2 {
        for x in 0..w / 2 {
            let (mut sr, mut sg, mut sb) = (0.0, 0.0, 0.0);
            for (dy, dx) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                let [a, b, c] = px((y0 + r * 2 + dy) * w + x * 2 + dx);
                sr += a;
                sg += b;
                sb += c;
            }
            let (rr, gg, bb) = (sr * 0.25, sg * 0.25, sb * 0.25);
            let y = KR * rr + KG * gg + KB * bb;
            let cb = (bb - y) / (2.0 * (1.0 - KB));
            let cr = (rr - y) / (2.0 * (1.0 - KR));
            let idx = (y0 / 2 + r) * w + x * 2;
            put(uv_out, r * w + x * 2, quant(cb * cmax + coff, idx));
            put(uv_out, r * w + x * 2 + 1, quant(cr * cmax + coff, idx + 1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::half::f32_to_f16;

    const SRGB8: FrameFormat = FrameFormat { pixel: PixelFormat::Rgba8, encoding: Encoding::Srgb };
    const LIN16: FrameFormat = FrameFormat { pixel: PixelFormat::Rgba16F, encoding: Encoding::Linear };

    fn solid8(w: u32, h: u32, rgb: [u8; 3]) -> FrameBuffer {
        let mut b = FrameBuffer::new(w, h, PixelFormat::Rgba8);
        for p in b.data.chunks_exact_mut(4) {
            p.copy_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
        }
        b
    }

    fn solid16(w: u32, h: u32, rgb: [f32; 3]) -> FrameBuffer {
        let mut b = FrameBuffer::new(w, h, PixelFormat::Rgba16F);
        for p in b.data.chunks_exact_mut(8) {
            for (c, v) in rgb.iter().chain(&[1.0]).enumerate() {
                p[c * 2..c * 2 + 2].copy_from_slice(&f32_to_f16(*v).to_le_bytes());
            }
        }
        b
    }

    #[test]
    fn average_of_black_and_white_encoded() {
        let mut a = Accumulator::new(4, 4, false);
        a.add(&solid8(4, 4, [0, 0, 0]), SRGB8).unwrap();
        a.add(&solid8(4, 4, [255, 255, 255]), SRGB8).unwrap();
        let mut out = vec![0u8; 4 * 4 * 3];
        a.resolve(OutputFormat::Rgb8, false, 0, &mut out).unwrap();
        assert!(out.iter().all(|&v| v == 128));
    }

    #[test]
    fn linear_averaging_is_brighter_than_encoded() {
        let mut a = Accumulator::new(4, 4, true);
        a.add(&solid8(4, 4, [0, 0, 0]), SRGB8).unwrap();
        a.add(&solid8(4, 4, [255, 255, 255]), SRGB8).unwrap();
        let mut out = vec![0u8; 48];
        a.resolve(OutputFormat::Rgb8, false, 0, &mut out).unwrap();
        // 0.5 linear is 186 with gamma 2.2
        assert!((i32::from(out[0]) - 186).abs() <= 1, "{}", out[0]);
    }

    #[test]
    fn hdr_highlights_are_summed_before_clamping() {
        let mut a = Accumulator::new(2, 2, false);
        a.add(&solid16(2, 2, [4.0, 0.0, 0.0]), LIN16).unwrap();
        a.add(&solid16(2, 2, [0.0, 0.0, 0.0]), LIN16).unwrap();
        let mut out = vec![0u8; 12];
        a.resolve(OutputFormat::Rgb8, false, 0, &mut out).unwrap();
        // mean 2.0 clamps to white; a per-sample clamp would give 0.5 linear (186)
        assert_eq!(out[0], 255);
    }

    #[test]
    fn nv12_levels_and_layout() {
        let mut a = Accumulator::new(16, 16, false);
        a.add(&solid8(16, 16, [255, 255, 255]), SRGB8).unwrap();
        let mut out = vec![0u8; OutputFormat::Nv12.frame_bytes(16, 16)];
        a.resolve(OutputFormat::Nv12, false, 0, &mut out).unwrap();
        assert!(out[..256].iter().all(|&v| v == 235));
        assert!(out[256..].iter().all(|&v| v == 128));
        let mut b = Accumulator::new(16, 16, false);
        b.add(&solid8(16, 16, [0, 0, 0]), SRGB8).unwrap();
        b.resolve(OutputFormat::Nv12, false, 0, &mut out).unwrap();
        assert!(out[..256].iter().all(|&v| v == 16));
    }

    #[test]
    fn nv12_red_has_high_cr() {
        let mut a = Accumulator::new(16, 16, false);
        a.add(&solid8(16, 16, [255, 0, 0]), SRGB8).unwrap();
        let mut out = vec![0u8; OutputFormat::Nv12.frame_bytes(16, 16)];
        a.resolve(OutputFormat::Nv12, false, 0, &mut out).unwrap();
        // BT.709 red: Y 63, Cb 102, Cr 240
        assert_eq!(out[0], 63);
        assert_eq!(out[256], 102);
        assert_eq!(out[257], 240);
    }

    #[test]
    fn p010_white_and_black() {
        let mut a = Accumulator::new(16, 16, false);
        a.add(&solid8(16, 16, [255, 255, 255]), SRGB8).unwrap();
        let mut out = vec![0u8; OutputFormat::P010.frame_bytes(16, 16)];
        a.resolve(OutputFormat::P010, false, 0, &mut out).unwrap();
        assert_eq!(u16::from_le_bytes([out[0], out[1]]), 940 << 6);
        assert_eq!(u16::from_le_bytes([out[512], out[513]]), 512 << 6);
    }

    #[test]
    fn rgb16_full_scale_and_padded_stride() {
        let mut b = FrameBuffer::new(2, 2, PixelFormat::Rgba8);
        b.stride = 16;
        b.data = vec![255; 32];
        let mut a = Accumulator::new(2, 2, false);
        a.add(&b, SRGB8).unwrap();
        let mut out = vec![0u8; OutputFormat::Rgb16.frame_bytes(2, 2)];
        a.resolve(OutputFormat::Rgb16, false, 0, &mut out).unwrap();
        assert!(out.iter().all(|&v| v == 255));
    }

    #[test]
    fn dither_keeps_the_mean() {
        let mut a = Accumulator::new(64, 64, false);
        a.add(&solid8(64, 64, [100, 100, 100]), SRGB8).unwrap();
        a.add(&solid8(64, 64, [101, 101, 101]), SRGB8).unwrap();
        let mut out = vec![0u8; OutputFormat::Nv12.frame_bytes(64, 64)];
        a.resolve(OutputFormat::Nv12, true, 3, &mut out).unwrap();
        let mean: f64 = out[..64 * 64].iter().map(|&v| f64::from(v)).sum::<f64>() / 4096.0;
        // exact: 16 + 219 * 100.5 / 255 = 102.31; plain rounding would give 102
        assert!((mean - 102.31).abs() < 0.1, "{mean}");
    }

    #[test]
    fn large_frames_use_threads_and_match_single_thread() {
        let (w, h) = (640, 480);
        let mut a = Accumulator::new(w, h, false);
        let mut b = solid8(w, h, [10, 20, 30]);
        for (i, p) in b.data.chunks_exact_mut(4).enumerate() {
            p[0] = (i % 251) as u8;
        }
        a.add(&b, SRGB8).unwrap();
        let mut out = vec![0u8; OutputFormat::Nv12.frame_bytes(w, h)];
        a.resolve(OutputFormat::Nv12, false, 0, &mut out).unwrap();
        let mut small = Accumulator::new(w, 2, false);
        let mut s = FrameBuffer::new(w, 2, PixelFormat::Rgba8);
        s.data.copy_from_slice(&b.data[..w as usize * 8]);
        small.add(&s, SRGB8).unwrap();
        let mut so = vec![0u8; OutputFormat::Nv12.frame_bytes(w, 2)];
        small.resolve(OutputFormat::Nv12, false, 0, &mut so).unwrap();
        assert_eq!(&out[..w as usize * 2], &so[..w as usize * 2]);
    }

    #[test]
    fn mismatched_buffer_is_rejected() {
        let mut a = Accumulator::new(4, 4, false);
        assert!(a.add(&solid8(2, 2, [0; 3]), SRGB8).is_err());
        assert!(a.resolve(OutputFormat::Rgb8, false, 0, &mut [0; 48]).is_err());
    }
}
