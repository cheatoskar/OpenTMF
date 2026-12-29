//! The video dialog of the MediaTracker (`FrameDialogShootVideo`, "Shoot the video to an avi file:"): the values are kept
//! as long as the editor is open, as the original keeps those of the clip; the rows added to it are kept in `video.cfg`.

use egui::Rect;
use tmf_menu::screens::{self, VideoExtra, VideoValues};
use tmf_menu::set::MenuSet;
use tmf_video::{Codec, VideoParams, VideoPrefs};

use crate::mt::{CHOICE_INK, VALUE_INK};
use crate::orig::{Map, OrigUi, Panel, viewport};

const QUALITY: &str = "SliderVideoQuality";
/// Longest number that can be typed; the values are limited when the field is left.
const DIGITS: usize = 5;

/// Values of the rows added to the video dialog.
pub fn video_extra(p: &VideoPrefs, ffmpeg_missing: bool, pack: bool) -> VideoExtra {
    let codec = match p.codec {
        Codec::H264 => "H.264",
        Codec::Hevc => "HEVC",
        Codec::Av1 => "AV1",
    };
    let folder = tmf_paths::video_dir().map(|d| short_path(&d)).unwrap_or_default();
    VideoExtra {
        shutter: p.shutter_deg,
        preset: p.preset.map_or("Custom settings", tmf_video::UsePreset::name).to_string(),
        format: if ffmpeg_missing { "PNG + WAV (ffmpeg not found)".into() } else { format!("MP4 ({codec})") },
        quality: p.quality,
        quality_text: if p.bitrate_mbps > 0.0 { format!("{} Mbit/s", p.bitrate_mbps) } else { p.quality.to_string() },
        ten_bit: p.ten_bit,
        ten_bit_possible: p.ten_bit_possible(),
        hardware: p.hardware,
        hdr_blend: p.hdr_blend,
        folder,
        ffmpeg_missing,
        folder_only: pack,
    }
}

/// The path with the user folders written as `%LOCALAPPDATA%` / `~`, so it fits the dialog.
pub fn short_path(p: &std::path::Path) -> String {
    let s = p.display().to_string();
    for (var, name) in [("LOCALAPPDATA", "%LOCALAPPDATA%"), ("HOME", "~"), ("USERPROFILE", "%USERPROFILE%")] {
        if let Some(rest) = std::env::var(var).ok().filter(|v| !v.is_empty()).and_then(|v| s.strip_prefix(&v).map(str::to_string)) {
            return format!("{name}{rest}");
        }
    }
    s
}

/// A check or a list of the dialog was pressed. `codecs`: those ffmpeg can write, empty without it.
pub fn press(id: &str, params: &mut VideoParams, prefs: &mut VideoPrefs, codecs: &[Codec]) {
    match id {
        "ButtonShootAudio" => params.audio = !params.audio,
        "ButtonVideoHQ" => params.hq = !params.hq,
        "ButtonVideoHqMB" => params.motion_blur = !params.motion_blur,
        "EnumVideoHqAA" => params.next_samples(),
        _ => press_added(id, prefs, codecs),
    }
}

fn press_added(id: &str, p: &mut VideoPrefs, codecs: &[Codec]) {
    match id {
        "EnumVideoShutter" => p.next_shutter(),
        "EnumVideoPreset" => p.next_preset(),
        "EnumVideoFormat" => p.next_codec(codecs),
        "ButtonVideo10Bit" if p.ten_bit_possible() => {
            p.ten_bit = !p.ten_bit;
            p.preset = None;
        }
        "ButtonVideoHardware" => {
            p.hardware = !p.hardware;
            p.preset = None;
        }
        "ButtonVideoHdrBlend" => p.hdr_blend = !p.hdr_blend,
        _ => return,
    }
    keep(p);
}

/// Position `f` (0..1) of the quality slider.
pub fn set_quality(p: &mut VideoPrefs, f: f32) {
    let q = tmf_video::prefs::quality_from_slider(f);
    if q != p.quality || p.bitrate_mbps > 0.0 {
        p.quality = q;
        p.bitrate_mbps = 0.0;
        p.preset = None;
        keep(p);
    }
}

fn keep(p: &VideoPrefs) {
    if let Err(e) = p.save() {
        eprintln!("video.cfg: {e}");
    }
}

struct Typing {
    field: String,
    text: String,
    /// The first key replaces the old value.
    fresh: bool,
}

#[derive(Default)]
pub(crate) struct VideoDialog {
    params: VideoParams,
    prefs: VideoPrefs,
    /// `None`: no ffmpeg.
    codecs: Option<Vec<Codec>>,
    typing: Option<Typing>,
    panel: Option<Panel>,
    dragging: bool,
    /// A script changed a value.
    stale: bool,
}

pub(crate) enum Outcome {
    /// Nothing to do, or still open.
    None,
    Closed,
    Shoot(VideoParams, VideoPrefs),
}

impl VideoDialog {
    pub fn is_open(&self) -> bool {
        self.panel.is_some()
    }

    /// What was chosen stays for the next time.
    pub fn close(&mut self) {
        self.panel = None;
    }

    pub fn open(&mut self, set: &MenuSet) {
        self.prefs = VideoPrefs::load();
        self.codecs = tmf_video::FfmpegInfo::locate(None).ok().map(|i| i.available_codecs());
        self.typing = None;
        self.dragging = false;
        self.build(set);
    }

    fn build(&mut self, set: &MenuSet) {
        let p = &self.params;
        let values = VideoValues {
            width: p.width,
            height: p.height,
            fps: p.fps,
            audio: p.audio,
            hq: p.hq,
            samples: p.samples,
            motion_blur: p.motion_blur,
            typing: self.typing.as_ref().map(|t| (t.field.clone(), t.text.clone())),
            extra: Some(video_extra(&self.prefs, self.codecs.is_none(), false)),
        };
        let focus = self.panel.as_ref().and_then(|p| p.state.focused().map(|t| t.id.clone()));
        self.panel = screens::video_dialog_alone(set, &values).map(|s| {
            let mut p = Panel::new(s.root, s.runtime);
            // The colours and strips of reference 32.
            let entries = ["EntryResX", "EntryResY", "EntryFps", "EntryVideoQuality", "EntryVideoFolder"].map(|id| (id, VALUE_INK));
            let lists = ["EnumVideoHqAA", "EnumVideoShutter", "EnumVideoPreset", "EnumVideoFormat"].map(|id| (id, CHOICE_INK));
            for (id, ink) in entries.into_iter().chain(lists) {
                p.runtime.colors.insert(format!("/{id}"), ink);
                if !matches!(id, "EntryVideoQuality" | "EntryVideoFolder") {
                    p.runtime.editable.insert(format!("/{id}"));
                }
            }
            // Reference 32: "OK" has the focus.
            p.state.focus_id(focus.as_deref().unwrap_or("ButtonOk"));
            p
        });
    }

    pub fn center_of(&self, map: &Map, id: &str) -> Option<egui::Pos2> {
        self.panel.as_ref()?.rect_of(map, id).map(|r| r.center())
    }

    /// Scripts: an entry of the open dialog as if typed; `false`: not one of its entries.
    pub fn set_entry(&mut self, id: &str, text: &str) -> bool {
        let known = self.is_open() && matches!(id, "EntryResX" | "EntryResY" | "EntryFps");
        if let Some(v) = text.trim().parse().ok().filter(|_| known) {
            self.params.set_entry(id, v);
            (self.typing, self.stale) = (None, true);
        }
        known
    }

    fn commit(&mut self) {
        if let Some(t) = self.typing.take()
            && let Ok(v) = t.text.parse()
        {
            self.params.set_entry(&t.field, v);
        }
    }

    /// Where the pointer is on the quality slider (0 = left .. 1 = right), if it is over it or drags it.
    fn slider_at(&self, map: &Map, p: egui::Pos2) -> Option<f32> {
        let r = self.panel.as_ref()?.state.targets.iter().find(|t| t.id == QUALITY)?.rect;
        let n = map.nominal(p);
        let p = viewport().menu(n[0], n[1]);
        let inside = p[0] >= r[0] && p[0] <= r[2] && p[1] >= r[1] - 0.02 && p[1] <= r[3] + 0.02;
        let travel = tmf_menu::scene::slider_travel([(r[2] - r[0]) * 0.5, (r[3] - r[1]) * 0.5]);
        // Menu x is mirrored: the left end is the larger x.
        let left = (r[0] + r[2]) * 0.5 + travel;
        (inside || self.dragging).then(|| ((left - p[0]) / (2.0 * travel).max(1e-6)).clamp(0.0, 1.0))
    }

    fn keys(&mut self, ui: &egui::Ui) -> bool {
        let Some(t) = self.typing.as_mut() else { return false };
        let before = t.text.clone();
        ui.input(|i| {
            for e in &i.events {
                match e {
                    egui::Event::Text(s) => {
                        for c in s.chars().filter(char::is_ascii_digit) {
                            if std::mem::take(&mut t.fresh) {
                                t.text.clear();
                            }
                            if t.text.len() < DIGITS {
                                t.text.push(c);
                            }
                        }
                    }
                    egui::Event::Key { key: egui::Key::Backspace, pressed: true, .. } => {
                        t.fresh = false;
                        t.text.pop();
                    }
                    _ => {}
                }
            }
        });
        t.text != before
    }

    /// Draws the open dialog over the whole window (reference 32) and handles its input. `escape`: pressed outside egui.
    pub fn ui(&mut self, orig: &mut OrigUi, ui: &egui::Ui, escape: bool, panels: &mut Vec<Rect>) -> Outcome {
        let screen = ui.max_rect();
        let map = Map::stretched(screen);
        let Some(panel) = self.panel.as_mut() else { return Outcome::None };
        panels.push(screen);
        let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("mt-video")));
        panel.paint(orig, &painter, &map);
        let (pos, down, up, enter, esc) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed(), i.pointer.primary_released(), i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
        let hit = pos.and_then(|p| panel.pointer(&map, p, down, up));
        let mut changed = self.keys(ui) | std::mem::take(&mut self.stale);
        if let Some(f) = pos.filter(|_| down || self.dragging).and_then(|p| self.slider_at(&map, p)) {
            self.dragging = !up;
            set_quality(&mut self.prefs, f);
            changed = true;
        }
        self.dragging &= !up;
        if esc || escape {
            if self.typing.take().is_none() {
                self.panel = None;
                return Outcome::Closed;
            }
            changed = true;
        }
        let id = match hit {
            Some(id) => id,
            // The keys of a field: Enter leaves it, without one it is "OK".
            None if enter && self.typing.is_some() => {
                self.commit();
                changed = true;
                String::new()
            }
            None if enter => "ButtonOk".into(),
            None => String::new(),
        };
        match id.as_str() {
            "" => {}
            "ButtonCancel" => {
                self.typing = None;
                self.panel = None;
                return Outcome::Closed;
            }
            "ButtonOk" => {
                self.commit();
                self.panel = None;
                return Outcome::Shoot(self.params, self.prefs.clone());
            }
            "EntryResX" | "EntryResY" | "EntryFps" => {
                self.commit();
                self.typing = Some(Typing { text: self.params.entry(&id).to_string(), field: id, fresh: true });
                changed = true;
            }
            _ => {
                self.commit();
                press(&id, &mut self.params, &mut self.prefs, self.codecs.as_deref().unwrap_or_default());
                changed = true;
            }
        }
        if changed {
            self.build(&orig.set);
        }
        Outcome::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_and_lists_change_their_value() {
        let (mut p, mut prefs) = (VideoParams::default(), VideoPrefs::default());
        for id in ["ButtonShootAudio", "ButtonVideoHQ", "ButtonVideoHqMB", "EnumVideoHqAA", "QuadBg"] {
            press(id, &mut p, &mut prefs, &[]);
        }
        assert_eq!(p, VideoParams { audio: true, hq: false, motion_blur: true, samples: 2, ..Default::default() });
        assert_eq!(prefs, VideoPrefs::default());
    }

    #[test]
    fn the_added_rows_follow_the_prefs() {
        let mut p = VideoPrefs::default();
        let x = video_extra(&p, false, false);
        assert_eq!((x.preset.as_str(), x.format.as_str(), x.quality_text.as_str()), ("YouTube", "MP4 (H.264)", "80"));
        assert!(!x.ten_bit_possible && x.hardware && x.hdr_blend && !x.ffmpeg_missing);
        p.apply_preset(tmf_video::UsePreset::Discord);
        assert_eq!(video_extra(&p, false, false).quality_text, "8 Mbit/s");
        assert!(!x.folder_only && video_extra(&p, false, true).folder_only);
        let none = video_extra(&p, true, false);
        assert!(none.ffmpeg_missing && none.format.starts_with("PNG + WAV"));
    }
}
