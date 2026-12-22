//! Export settings. Defaults follow TMVS (quality 80, "balanced" preset, shutter 360 forward).

use std::path::PathBuf;

use crate::error::{Result, VideoError};

/// Frame rate as a fraction (30000/1001 stays exact).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rational {
    pub num: u32,
    pub den: u32,
}

impl Rational {
    pub const fn new(num: u32, den: u32) -> Self {
        Self { num, den }
    }

    /// Integers stay integers, everything else becomes thousandths (as TMVS does: 29.97 -> 29970/1000).
    pub fn from_f64(fps: f64) -> Self {
        if (fps - fps.round()).abs() < 1e-4 {
            Self::new(fps.round().max(1.0) as u32, 1)
        } else {
            Self::new((fps * 1000.0).round().max(1.0) as u32, 1000)
        }
    }

    pub fn as_f64(self) -> f64 {
        f64::from(self.num) / f64::from(self.den)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    H264,
    Hevc,
    Av1,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Container {
    /// One MP4 file with AAC audio (needs an external ffmpeg).
    Mp4,
    /// A folder of PNG files plus `audio.wav`; always available.
    PngSequence,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BitDepth {
    Eight,
    /// HEVC/AV1 only (H.264 falls back to 8 bit); PNG sequences become 16 bit.
    Ten,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RateControl {
    /// 0..=100, calibrated as in TMVS (80 is about VMAF 96).
    Quality(u8),
    /// Average bits per second.
    Bitrate(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Fast,
    Balanced,
    Best,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncoderChoice {
    /// Software first (x264/x265/SVT-AV1), hardware only if no software encoder exists.
    Auto,
    /// First hardware encoder that passes a test encode, else software (the default: NVENC and the
    /// others keep up with the GPU export, x264 at 1440p does not).
    PreferHardware,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShutterPhase {
    /// Shutter opens at the frame time and runs forward (the game and TMVS).
    Forward,
    /// Frame time is the middle of the open shutter.
    Centered,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionBlur {
    /// Time sub-steps per frame at a full 360 degree shutter.
    pub subframes: u32,
    /// 360 covers the whole frame time; 180 is the film look. Sub-frames past the shutter are not rendered.
    pub shutter_angle_deg: f32,
    pub phase: ShutterPhase,
}

impl Default for MotionBlur {
    fn default() -> Self {
        Self { subframes: 16, shutter_angle_deg: 360.0, phase: ShutterPhase::Forward }
    }
}

#[derive(Clone, Debug)]
pub struct ExportSettings {
    pub width: u32,
    pub height: u32,
    pub fps: Rational,
    /// Clip start on the replay/clip timeline; frame i is sampled at `start_s + i / fps`.
    pub start_s: f64,
    pub duration_s: f64,
    /// Supersampling grid n x n (1..=11, the game's limit).
    pub supersample: u32,
    pub motion_blur: Option<MotionBlur>,
    /// Average 8-bit display-encoded sub-frames in linear light (the game averages the encoded values).
    pub average_in_linear: bool,
    /// Triangular dither when quantising to 8 bit YUV.
    pub dither: bool,
    pub container: Container,
    pub codec: Codec,
    pub bit_depth: BitDepth,
    pub rate_control: RateControl,
    pub preset: Preset,
    pub encoder_choice: EncoderChoice,
    /// Explicit ffmpeg encoder name (`libx264`, `h264_nvenc`, ...); overrides codec and choice.
    pub encoder_name: Option<String>,
    pub ffmpeg_path: Option<PathBuf>,
    /// Extra output arguments inserted before the output file.
    pub ffmpeg_extra: Vec<String>,
    pub audio_bitrate_kbps: u32,
    /// MP4: the file; PNG sequence: the folder.
    pub output: PathBuf,
    /// Frames in flight between renderer and encoder thread.
    pub queue_depth: usize,
    /// TMVS `VideoAspect`: 0 as shot, 1 2:1, 2 2.39:1. Rows cropped off evenly at the top and bottom of the finished frame.
    pub aspect: u8,
    /// No encoder for `codec` works: HEVC, then H.264 instead of failing (TMVS `videoencoder.cpp:722`).
    pub codec_fallback: bool,
    /// Let a source that can (the renderer) average and convert on the GPU ([`crate::FrameSource::begin_converted`]).
    pub source_converts: bool,
}

impl Default for ExportSettings {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            fps: Rational::new(60, 1),
            start_s: 0.0,
            duration_s: 10.0,
            supersample: 1,
            motion_blur: None,
            average_in_linear: false,
            dither: true,
            container: Container::Mp4,
            codec: Codec::H264,
            bit_depth: BitDepth::Eight,
            rate_control: RateControl::Quality(80),
            preset: Preset::Balanced,
            encoder_choice: EncoderChoice::PreferHardware,
            encoder_name: None,
            ffmpeg_path: None,
            ffmpeg_extra: Vec::new(),
            audio_bitrate_kbps: 256,
            output: PathBuf::from("export.mp4"),
            queue_depth: 3,
            aspect: 0,
            codec_fallback: false,
            source_converts: true,
        }
    }
}

/// The picture's height for `VideoAspect` (TMVS videofile.cpp:182 `croppedHeight`): a multiple of 8, never taller than the
/// frame.
pub fn cropped_height(width: u32, height: u32, aspect: u8) -> u32 {
    if aspect == 0 {
        return height;
    }
    let ratio = if aspect == 1 { 2.0 } else { 2.39 };
    let h = (f64::from(width) / ratio / 8.0 + 0.5) as u32 * 8;
    if h >= 16 && h < height { h } else { height }
}

impl ExportSettings {
    /// Rows of the written video.
    pub fn output_height(&self) -> u32 {
        cropped_height(self.width, self.height, self.aspect)
    }

    /// Number of video frames: the last frame starts before the end of the range.
    pub fn frame_count(&self) -> u64 {
        let n = self.duration_s * self.fps.as_f64();
        (n - 1e-6).ceil().max(0.0) as u64
    }

    /// Sub-frames rendered per video frame (shutter-trimmed).
    pub fn sub_frames_per_frame(&self) -> u32 {
        match &self.motion_blur {
            None => self.supersample * self.supersample,
            Some(mb) => {
                let k = mb.subframes.max(1);
                let open = (f64::from(mb.shutter_angle_deg) / 360.0).clamp(0.0, 1.0);
                ((f64::from(k) * open).round() as u32).clamp(1, k)
            }
        }
    }

    /// Audio length in sample frames that matches the video exactly.
    pub fn audio_frames(&self, sample_rate: u32) -> u64 {
        let secs = self.frame_count() as f64 * f64::from(self.fps.den) / f64::from(self.fps.num);
        (secs * f64::from(sample_rate)).round() as u64
    }

    pub fn validate(&self) -> Result<()> {
        let bad = |s: &str| Err(VideoError::Settings(s.into()));
        if self.width < 16 || self.height < 16 || !self.width.is_multiple_of(2) || !self.height.is_multiple_of(2) {
            return bad("width and height must be even and at least 16");
        }
        if self.width > 16384 || self.height > 16384 {
            return bad("size above 16384");
        }
        if self.fps.num == 0 || self.fps.den == 0 || self.fps.as_f64() > 1000.0 {
            return bad("fps out of range");
        }
        if self.duration_s <= 0.0 || self.duration_s.is_nan() || !self.start_s.is_finite() || self.start_s < 0.0 {
            return bad("range must have a positive duration and a start >= 0");
        }
        if self.frame_count() > 10_000_000 {
            return bad("too many frames");
        }
        if !(1..=11).contains(&self.supersample) {
            return bad("supersample must be 1..=11");
        }
        if let Some(mb) = &self.motion_blur {
            if mb.subframes == 0 || mb.subframes > 1024 {
                return bad("motion blur sub-frames must be 1..=1024");
            }
            if !(0.0 < mb.shutter_angle_deg && mb.shutter_angle_deg <= 360.0) {
                return bad("shutter angle must be in (0, 360]");
            }
        }
        if let RateControl::Quality(q) = self.rate_control
            && q > 100 {
                return bad("quality must be 0..=100");
            }
        if self.queue_depth == 0 {
            return bad("queue depth must be at least 1");
        }
        Ok(())
    }

    /// Rounds the size up to a multiple (the game uses 8 or 16).
    pub fn round_size_up(&mut self, multiple: u32) {
        let m = multiple.max(1);
        self.width = self.width.div_ceil(m) * m;
        self.height = self.height.div_ceil(m) * m;
    }

    /// `<video dir>/<name>.mp4` (or a folder for PNG sequences); the name is sanitised.
    pub fn default_output_path(name: &str, container: Container) -> PathBuf {
        let dir = tmf_paths::video_dir().unwrap_or_else(|| PathBuf::from("."));
        let clean: String = name
            .chars()
            .map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | ' ' | '.') { c } else { '_' })
            .collect();
        let clean = if clean.trim().is_empty() { "export".to_string() } else { clean.trim().to_string() };
        match container {
            Container::Mp4 => dir.join(format!("{clean}.mp4")),
            Container::PngSequence => dir.join(clean),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_count_and_rational() {
        let s = ExportSettings { duration_s: 2.0, fps: Rational::new(30, 1), ..Default::default() };
        assert_eq!(s.frame_count(), 60);
        assert_eq!(Rational::from_f64(29.97), Rational::new(29970, 1000));
        assert_eq!(Rational::from_f64(60.0), Rational::new(60, 1));
        let s = ExportSettings { duration_s: 0.51, fps: Rational::new(10, 1), ..Default::default() };
        assert_eq!(s.frame_count(), 6);
    }

    #[test]
    fn aspect_crops_to_multiples_of_eight() {
        assert_eq!(cropped_height(1920, 1080, 0), 1080);
        assert_eq!(cropped_height(1920, 1080, 1), 960);
        assert_eq!(cropped_height(1920, 1080, 2), 800);
        assert_eq!(cropped_height(2560, 1440, 2), 1072);
        // Already as wide, or too small to crop.
        assert_eq!(cropped_height(2560, 1072, 2), 1072);
        assert_eq!(cropped_height(1280, 400, 1), 400);
        assert_eq!(cropped_height(24, 24, 2), 24);
    }

    #[test]
    fn sub_frame_counts() {
        let mut s = ExportSettings { supersample: 3, ..Default::default() };
        assert_eq!(s.sub_frames_per_frame(), 9);
        s.motion_blur = Some(MotionBlur { subframes: 16, shutter_angle_deg: 180.0, phase: ShutterPhase::Forward });
        assert_eq!(s.sub_frames_per_frame(), 8);
    }

    #[test]
    fn validation() {
        assert!(ExportSettings::default().validate().is_ok());
        assert!(ExportSettings { width: 1921, ..Default::default() }.validate().is_err());
        assert!(ExportSettings { supersample: 12, ..Default::default() }.validate().is_err());
        assert!(ExportSettings { duration_s: 0.0, ..Default::default() }.validate().is_err());
        let mut s = ExportSettings { width: 1001, height: 563, ..Default::default() };
        s.round_size_up(8);
        assert_eq!((s.width, s.height), (1008, 568));
    }

    #[test]
    fn audio_length_matches_frames() {
        let s = ExportSettings { duration_s: 1.0, fps: Rational::new(30000, 1001), ..Default::default() };
        let frames = s.frame_count();
        assert_eq!(frames, 30);
        assert_eq!(s.audio_frames(48000), (30.0 * 1001.0 / 30000.0 * 48000.0_f64).round() as u64);
    }
}
