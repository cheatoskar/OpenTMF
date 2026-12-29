//! The values of the game's video dialog, and the name of the file.

use std::path::{Path, PathBuf};

use crate::prefs::VideoPrefs;
use crate::settings::{Container, ExportSettings, MotionBlur, Rational};

/// Fields of `FrameDialogShootVideo` (`CGameCtnMediaVideoParams`). Defaults of the original: 512 x 384,
/// 24 fps, Video HQ on, sample size 1, motion blur off. The audio stream check starts **off** in the original
/// (reference image `referenz/video/02-video-als-avi-dialog-aus-mediatracker.png`, on in `07-avi-dialog-audio-an.png`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoParams {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub audio: bool,
    pub hq: bool,
    /// `VideoHqSampleSize`: the sample grid is n x n (1..=11, the game's limit).
    pub samples: u32,
    pub motion_blur: bool,
}

impl Default for VideoParams {
    fn default() -> Self {
        VideoParams { width: 512, height: 384, fps: 24, audio: false, hq: true, samples: 1, motion_blur: false }
    }
}

impl VideoParams {
    /// Entry limits (**draft**: the original only rounds width and height up to a multiple of 8).
    const MAX_SIDE: u32 = 7680;
    const MAX_FPS: u32 = 240;
    /// The antialias list ends at 25x (n = 5); it wraps to 1x (reference images 09-antialias-folge-1..4).
    const MAX_SAMPLES: u32 = 5;

    /// `field`: `EntryResX`, `EntryResY` or `EntryFps`.
    pub fn set_entry(&mut self, field: &str, value: u32) {
        let side = |v: u32| (v.saturating_add(7) & !7).clamp(8, Self::MAX_SIDE);
        match field {
            "EntryResX" => self.width = side(value),
            "EntryResY" => self.height = side(value),
            _ => self.fps = value.clamp(1, Self::MAX_FPS),
        }
    }

    pub fn entry(&self, field: &str) -> u32 {
        match field {
            "EntryResX" => self.width,
            "EntryResY" => self.height,
            _ => self.fps,
        }
    }

    pub fn next_samples(&mut self) {
        self.samples = self.samples % Self::MAX_SAMPLES + 1;
    }

    /// Side of the sample grid.
    pub fn grid(&self) -> u32 {
        if self.hq { self.samples } else { 1 }
    }

    /// The motion blur check only exists with Video HQ and a sample size above 2 (`VideoHqSetVisible`); its n x n
    /// time steps replace the sub-pixel samples, in the order of the game.
    pub fn blends_sub_frames(&self) -> bool {
        self.hq && self.motion_blur && self.samples > 2
    }

    /// The export these values and the rows added to the dialog (`prefs`) stand for. `output` without an extension: a
    /// folder of pictures.
    pub fn settings(&self, prefs: &VideoPrefs, output: PathBuf, start_s: f64, duration_s: f64) -> ExportSettings {
        let grid = self.grid();
        let mut s = ExportSettings {
            width: self.width,
            height: self.height,
            fps: Rational::new(self.fps, 1),
            start_s,
            duration_s,
            supersample: grid,
            motion_blur: self.blends_sub_frames().then(|| MotionBlur { subframes: grid * grid, ..Default::default() }),
            average_in_linear: prefs.hdr_blend,
            container: if output.extension().is_some_and(|e| e == "mp4") { Container::Mp4 } else { Container::PngSequence },
            output,
            ..Default::default()
        };
        prefs.apply_to(&mut s);
        s
    }
}

/// A name in `dir` that is still free: `<name><ext>`, `<name> (2)<ext>` and so on. Characters of `name` a file cannot
/// have become `_`.
pub fn free_output(dir: &Path, name: &str, ext: &str) -> PathBuf {
    let name: String = name.chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | ' ') { c } else { '_' }).collect();
    let mut out = dir.join(format!("{name}{ext}"));
    for n in 2.. {
        if !out.exists() {
            break;
        }
        out = dir.join(format!("{name} ({n}){ext}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_entries_round_to_eight() {
        let mut p = VideoParams::default();
        assert_eq!((p.width, p.height, p.fps), (512, 384, 24));
        p.set_entry("EntryResX", 321);
        p.set_entry("EntryResY", 0);
        p.set_entry("EntryFps", 0);
        assert_eq!((p.width, p.height, p.fps), (328, 8, 1));
        p.set_entry("EntryResX", 99_999);
        p.set_entry("EntryFps", 1000);
        assert_eq!((p.width, p.fps), (7680, 240));
    }

    #[test]
    fn motion_blur_takes_the_place_of_the_samples() {
        let prefs = VideoPrefs::default();
        let of = |p: &VideoParams| {
            let s = p.settings(&prefs, "a.mp4".into(), 1.0, 2.0);
            (s.supersample, s.motion_blur.map(|m| m.subframes), s.sub_frames_per_frame())
        };
        let mut p = VideoParams { samples: 3, ..Default::default() };
        assert_eq!(of(&p), (3, None, 9));
        p.motion_blur = true;
        assert_eq!((of(&p).1, of(&p).2), (Some(9), 9));
        p.samples = 2;
        assert_eq!(of(&p), (2, None, 4));
        p.hq = false;
        assert_eq!(of(&p), (1, None, 1));
        assert_eq!(p.settings(&prefs, "folder".into(), 0.0, 1.0).container, Container::PngSequence);
    }

    #[test]
    fn names_are_free_and_fit_a_file() {
        let dir = std::env::temp_dir().join(format!("tmf-video-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(free_output(&dir, "a:b", ".mp4"), dir.join("a_b.mp4"));
        std::fs::write(dir.join("a_b.mp4"), "").unwrap();
        std::fs::create_dir_all(dir.join("a_b (2).mp4")).unwrap();
        assert_eq!(free_output(&dir, "a:b", ".mp4"), dir.join("a_b (3).mp4"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
