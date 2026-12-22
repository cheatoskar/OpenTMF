//! Export settings the game's video dialog does not have (from TMVS' video page): file format, quality, the
//! TMVS presets, 10 bit, shutter angle, graphics card encoder, HDR blend. Stored in `<data>/video.cfg` as
//! `key=value` lines so the dialog opens with the last choice.

use std::path::PathBuf;

use crate::settings::{BitDepth, Codec, EncoderChoice, ExportSettings, Preset, RateControl};

/// TMVS' presets "for what the file is for" (`kVideoPresets` in its `menu.cpp`). Each uses the graphics card's encoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsePreset {
    /// H.264, quality 80.
    YouTube,
    /// H.264, quality 92.
    Best,
    /// H.264, quality 92 (TMVS adds full film grain, which this renderer does not have).
    Editing,
    /// HEVC 10 bit, quality 70.
    Small,
    /// H.264 at a fixed 8 Mbit/s.
    Discord,
}

impl UsePreset {
    pub const ALL: [UsePreset; 5] = [Self::YouTube, Self::Best, Self::Editing, Self::Small, Self::Discord];

    pub fn name(self) -> &'static str {
        match self {
            Self::YouTube => "YouTube",
            Self::Best => "Best",
            Self::Editing => "Editing",
            Self::Small => "Small",
            Self::Discord => "Discord",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::YouTube => "youtube",
            Self::Best => "best",
            Self::Editing => "editing",
            Self::Small => "small",
            Self::Discord => "discord",
        }
    }

    fn apply(self, p: &mut VideoPrefs) {
        let (codec, quality, ten_bit, bitrate) = match self {
            Self::YouTube => (Codec::H264, 80, false, 0.0),
            Self::Best | Self::Editing => (Codec::H264, 92, false, 0.0),
            Self::Small => (Codec::Hevc, 70, true, 0.0),
            Self::Discord => (Codec::H264, 62, false, 8.0),
        };
        p.codec = codec;
        p.quality = quality;
        p.ten_bit = ten_bit;
        p.bitrate_mbps = bitrate;
        p.hardware = true;
        p.preset = Some(self);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VideoPrefs {
    /// `None`: values changed by hand after picking a preset.
    pub preset: Option<UsePreset>,
    pub codec: Codec,
    /// 0..=100 (TMVS calibration, 80 is about VMAF 96).
    pub quality: u8,
    /// Above 0: this average bitrate instead of the quality.
    pub bitrate_mbps: f32,
    /// HEVC and AV1 only.
    pub ten_bit: bool,
    /// Graphics card encoder (NVENC, QSV, AMF, VideoToolbox) when one works, else x264/x265/SVT-AV1.
    pub hardware: bool,
    /// Part of each frame the motion blur sub-frames cover (TMVS `VideoShutter`, 45..=360).
    pub shutter_deg: u16,
    /// Sub-frames averaged as light from a float target (TMVS "Blend samples in HDR").
    pub hdr_blend: bool,
}

impl Default for VideoPrefs {
    fn default() -> Self {
        let mut p = VideoPrefs {
            preset: None,
            codec: Codec::H264,
            quality: 80,
            bitrate_mbps: 0.0,
            ten_bit: false,
            hardware: true,
            shutter_deg: 360,
            hdr_blend: true,
        };
        UsePreset::YouTube.apply(&mut p);
        p
    }
}

/// Shutter angles the dialog steps through (TMVS: 360 = the game's blur, 180 = film).
pub const SHUTTER_STEPS: [u16; 5] = [360, 270, 180, 90, 45];

/// Slider position (0..1) to quality 0..=100; the step curve to CRF/CQ lies in `ffmpeg::crf_for` (TMVS `sliderStep`).
pub fn quality_from_slider(f: f32) -> u8 {
    (f.clamp(0.0, 1.0) * 100.0).round() as u8
}

pub fn quality_to_slider(q: u8) -> f32 {
    f32::from(q.min(100)) / 100.0
}

impl VideoPrefs {
    pub fn apply_preset(&mut self, p: UsePreset) {
        p.apply(self);
    }

    /// The next preset after the current one (cycling list; a hand-changed state starts at the first).
    pub fn next_preset(&mut self) {
        let i = self.preset.and_then(|p| UsePreset::ALL.iter().position(|&x| x == p)).map_or(0, |i| (i + 1) % UsePreset::ALL.len());
        self.apply_preset(UsePreset::ALL[i]);
    }

    pub fn next_codec(&mut self, available: &[Codec]) {
        let list: Vec<Codec> = if available.is_empty() { vec![Codec::H264, Codec::Hevc, Codec::Av1] } else { available.to_vec() };
        let i = list.iter().position(|&c| c == self.codec).map_or(0, |i| (i + 1) % list.len());
        self.codec = list[i];
        self.preset = None;
    }

    pub fn next_shutter(&mut self) {
        let i = SHUTTER_STEPS.iter().position(|&s| s == self.shutter_deg).map_or(0, |i| (i + 1) % SHUTTER_STEPS.len());
        self.shutter_deg = SHUTTER_STEPS[i];
    }

    /// Ten bit is only offered for HEVC and AV1 (graphics cards have no 10-bit H.264).
    pub fn ten_bit_possible(&self) -> bool {
        self.codec != Codec::H264
    }

    /// Writes these choices into export settings (motion blur keeps its sub-frame count).
    pub fn apply_to(&self, s: &mut ExportSettings) {
        s.codec = self.codec;
        s.rate_control = if self.bitrate_mbps > 0.0 {
            RateControl::Bitrate((f64::from(self.bitrate_mbps) * 1e6) as u32)
        } else {
            RateControl::Quality(self.quality.min(100))
        };
        s.bit_depth = if self.ten_bit && self.ten_bit_possible() { BitDepth::Ten } else { BitDepth::Eight };
        s.encoder_choice = if self.hardware { EncoderChoice::PreferHardware } else { EncoderChoice::Auto };
        if let Some(mb) = s.motion_blur.as_mut() {
            mb.shutter_angle_deg = f32::from(self.shutter_deg.clamp(1, 360));
        }
    }

    pub fn codec_key(c: Codec) -> &'static str {
        match c {
            Codec::H264 => "h264",
            Codec::Hevc => "hevc",
            Codec::Av1 => "av1",
        }
    }

    pub fn to_text(&self) -> String {
        format!(
            "preset={}\ncodec={}\nquality={}\nbitrate_mbps={}\nten_bit={}\nhardware={}\nshutter_deg={}\nhdr_blend={}\n",
            self.preset.map_or("custom", UsePreset::key),
            Self::codec_key(self.codec),
            self.quality,
            self.bitrate_mbps,
            self.ten_bit,
            self.hardware,
            self.shutter_deg,
            self.hdr_blend
        )
    }

    /// Unknown keys and bad values keep the defaults.
    pub fn from_text(text: &str) -> Self {
        let mut p = VideoPrefs::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            let flag = v == "true";
            match k {
                "preset" => p.preset = UsePreset::ALL.into_iter().find(|x| x.key() == v),
                "codec" => {
                    if let Some(c) = [Codec::H264, Codec::Hevc, Codec::Av1].into_iter().find(|&c| Self::codec_key(c) == v) {
                        p.codec = c;
                    }
                }
                "quality" => p.quality = v.parse::<u32>().map_or(p.quality, |q| q.min(100) as u8),
                "bitrate_mbps" => p.bitrate_mbps = v.parse::<f32>().ok().filter(|b| b.is_finite() && *b >= 0.0).unwrap_or(0.0),
                "ten_bit" => p.ten_bit = flag,
                "hardware" => p.hardware = flag,
                "shutter_deg" => p.shutter_deg = v.parse::<u16>().map_or(p.shutter_deg, |s| s.clamp(1, 360)),
                "hdr_blend" => p.hdr_blend = flag,
                _ => {}
            }
        }
        p
    }

    pub fn file() -> Option<PathBuf> {
        tmf_paths::data_dir().map(|d| d.join("video.cfg"))
    }

    pub fn load() -> Self {
        Self::file().and_then(|f| std::fs::read_to_string(f).ok()).map_or_else(Self::default, |t| Self::from_text(&t))
    }

    pub fn save(&self) -> std::io::Result<()> {
        let Some(f) = Self::file() else { return Ok(()) };
        if let Some(d) = f.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(f, self.to_text())
    }
}

/// The export settings of a shader pack that drives TMVS' `Video*` keys; they replace `video.cfg` while it runs.
#[derive(Clone, Debug, PartialEq)]
pub struct PackVideo {
    pub prefs: VideoPrefs,
    /// `VideoFfmpegPreset`, for the software encoders only.
    pub effort: Option<Preset>,
    /// `VideoAspect`, see [`ExportSettings::aspect`].
    pub aspect: u8,
    /// `VideoExportBest`: the pack's effects at their highest quality.
    pub best: bool,
}

impl PackVideo {
    /// `get`: a key's value in TMVS' range (`VideoCodec` ...).
    pub fn from_keys(get: impl Fn(&str) -> f32) -> Self {
        let int = |k: &str| get(k).round() as i32;
        let hardware = int("VideoEncoder") != 1;
        PackVideo {
            prefs: VideoPrefs {
                preset: None,
                // 0 is the game's own AVI, which there is not here.
                codec: match int("VideoCodec") {
                    2 => Codec::Hevc,
                    3 => Codec::Av1,
                    _ => Codec::H264,
                },
                quality: int("VideoQuality").clamp(0, 100) as u8,
                bitrate_mbps: get("VideoBitrate"),
                ten_bit: int("Video10Bit") != 0,
                hardware,
                shutter_deg: int("VideoShutter").clamp(1, 360) as u16,
                hdr_blend: int("VideoOwnFrames") != 0,
            },
            effort: (!hardware).then(|| match int("VideoFfmpegPreset") {
                0 => Preset::Fast,
                2 => Preset::Best,
                _ => Preset::Balanced,
            }),
            aspect: int("VideoAspect").clamp(0, 2) as u8,
            best: int("VideoExportBest") != 0,
        }
    }

    /// What the exported pack gets in place of its running values (TMVS plugin.cpp:6246-6297). `samples`: several per
    /// picture, `sub_frames`: moments blended into motion blur. FXAA and SMAA need nothing: the pack leaves them out itself
    /// once `frame.mode.y` or `.z` is above 1.
    pub fn tmvs_overrides(&self, samples: bool, sub_frames: bool) -> Vec<(&'static str, f32)> {
        if !self.best {
            return Vec::new();
        }
        let mut v = vec![("Quality", 2.0)];
        // The samples are the anti-aliasing; TAA would smear over the sub-frames.
        if samples || sub_frames {
            v.push(("TAA", 0.0));
        }
        // The sub-frames are the motion blur.
        if sub_frames {
            v.push(("MotionBlur", 0.0));
        }
        v
    }

    /// The `render-bench` arguments `video.cfg` has no value for.
    pub fn args(&self) -> Vec<String> {
        let mut a = vec!["--video-codec-fallback".to_string()];
        if let Some(e) = self.effort {
            let e = match e {
                Preset::Fast => "fast",
                Preset::Balanced => "balanced",
                Preset::Best => "best",
            };
            a.extend(["--video-effort".into(), e.into()]);
        }
        if self.aspect > 0 {
            a.extend(["--video-aspect".into(), self.aspect.to_string()]);
        }
        a
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_follow_tmvs() {
        let mut p = VideoPrefs::default();
        assert_eq!((p.preset, p.codec, p.quality, p.hardware), (Some(UsePreset::YouTube), Codec::H264, 80, true));
        p.apply_preset(UsePreset::Small);
        assert_eq!((p.codec, p.quality, p.ten_bit), (Codec::Hevc, 70, true));
        p.apply_preset(UsePreset::Discord);
        assert_eq!((p.codec, p.bitrate_mbps, p.ten_bit), (Codec::H264, 8.0, false));
        let mut s = ExportSettings::default();
        p.apply_to(&mut s);
        assert_eq!(s.rate_control, RateControl::Bitrate(8_000_000));
        p.next_preset();
        assert_eq!(p.preset, Some(UsePreset::YouTube));
    }

    #[test]
    fn pack_keys_become_export_settings() {
        let keys = |set: &'static [(&'static str, f32)]| {
            let defaults = [("VideoCodec", 1.0), ("VideoQuality", 80.0), ("VideoFfmpegPreset", 1.0), ("VideoOwnFrames", 1.0), ("VideoShutter", 360.0)];
            PackVideo::from_keys(move |k| set.iter().chain(&defaults).find(|(n, _)| *n == k).map_or(0.0, |(_, v)| *v))
        };
        let d = keys(&[]);
        assert_eq!(d.prefs, VideoPrefs { preset: None, ..Default::default() });
        assert_eq!((d.effort, d.aspect, d.args().join(" ").as_str()), (None, 0, "--video-codec-fallback"));
        assert_eq!(keys(&[("VideoCodec", 0.0)]).prefs.codec, Codec::H264);
        let s = keys(&[("VideoCodec", 3.0), ("VideoEncoder", 1.0), ("VideoFfmpegPreset", 2.0), ("VideoAspect", 2.0), ("Video10Bit", 1.0), ("VideoBitrate", 8.5), ("VideoOwnFrames", 0.0), ("VideoShutter", 180.0)]);
        assert_eq!((s.prefs.codec, s.prefs.hardware, s.prefs.ten_bit, s.prefs.bitrate_mbps, s.prefs.hdr_blend, s.prefs.shutter_deg), (Codec::Av1, false, true, 8.5, false, 180));
        assert_eq!(s.args().join(" "), "--video-codec-fallback --video-effort best --video-aspect 2");
        assert!(d.tmvs_overrides(true, true).is_empty(), "VideoExportBest 0");
        let b = keys(&[("VideoExportBest", 1.0)]);
        assert_eq!(b.tmvs_overrides(false, false), [("Quality", 2.0)]);
        assert_eq!(b.tmvs_overrides(true, false), [("Quality", 2.0), ("TAA", 0.0)]);
        assert_eq!(b.tmvs_overrides(true, true), [("Quality", 2.0), ("TAA", 0.0), ("MotionBlur", 0.0)]);
    }

    #[test]
    fn text_round_trip_and_bad_values() {
        let mut p = VideoPrefs::default();
        p.apply_preset(UsePreset::Small);
        p.quality = 75;
        p.preset = None;
        p.shutter_deg = 180;
        p.hdr_blend = false;
        assert_eq!(VideoPrefs::from_text(&p.to_text()), p);
        let q = VideoPrefs::from_text("quality=300\ncodec=vp9\nshutter_deg=x\nnonsense");
        assert_eq!((q.quality, q.codec, q.shutter_deg), (100, Codec::H264, 360));
    }

    #[test]
    fn h264_stays_eight_bit_and_shutter_reaches_motion_blur() {
        let mut p = VideoPrefs { ten_bit: true, shutter_deg: 180, ..Default::default() };
        let mut s = ExportSettings { motion_blur: Some(crate::MotionBlur::default()), ..Default::default() };
        p.apply_to(&mut s);
        assert_eq!(s.bit_depth, BitDepth::Eight);
        assert_eq!(s.motion_blur.unwrap().shutter_angle_deg, 180.0);
        p.codec = Codec::Hevc;
        p.apply_to(&mut s);
        assert_eq!(s.bit_depth, BitDepth::Ten);
        p.next_codec(&[Codec::H264, Codec::Hevc]);
        assert_eq!(p.codec, Codec::H264);
        assert_eq!(p.preset, None);
    }
}
