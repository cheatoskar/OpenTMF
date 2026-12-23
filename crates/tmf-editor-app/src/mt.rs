//! The replay editor in the game's own MediaTracker interface (`UIMediaTracker.Frame.Gbx`): the frame is drawn by
//! `tmf-menu` ([`crate::orig`]), the buttons are its controls, the inspector shows the frame that belongs to the
//! selected block. What the game's script paints into the frame (timeline, lists, key values) is drawn here.

use egui::{Color32, Pos2, Rect, Sense, Vec2};
use tmf_gbx::mediatracker::Block;
use tmf_media::edit::{self, BlockKind};
use tmf_menu::archive::Value;
use tmf_menu::scene;

use crate::orig::{self, Map, OrigUi, Panel};
use crate::{mt_timeline, mt_triangles};
use crate::replay::{ReplayMode, paint_overlays};

/// Inspector frames of the MediaTracker frame; only the one of the selected block is shown.
const INSPECTORS: [&str; 19] = [
    "FrameBlockCameraGame",
    "FrameBlockFxColors",
    "FrameBlockSound",
    "FrameBlockText",
    "FrameBlockGhost",
    "FrameBlockTransitionFade",
    "FrameBlockCameraCustom",
    "FrameBlockUiSimpleEvtsDisplay",
    "FrameBlockTime",
    "FrameBlockFxBlurDepth",
    "FrameBlockCameraPath",
    "FrameBlockImage",
    "FrameBlockCameraFxShake",
    "FrameBlockMusicEffect",
    "FrameBlock3dStereo",
    "FrameBlockEditorTriangles",
    "FrameBlockFxBloom",
    "FrameClipGroupInfo",
    "FrameClipInfo",
];

/// Text colour of the values (entries) as the original draws them: brightest glyph pixels of the values on
/// reference 11 (235, 182, 33). Our style sheet draws `TextValueSmall` otherwise.
const VALUE_INK: [f32; 4] = [235.0 / 255.0, 182.0 / 255.0, 33.0 / 255.0, 1.0];

/// Hidden while a replay is edited: the clip group parts and the trigger
/// condition without a clip group (0xb0), the cut block and smooth speed while frame editing, and
/// the sound's pan (reference 22: no pan either).
const HIDDEN_IN_REPLAY: [&str; 9] = [
    "FrameClipList",
    "FrameClipGroupInfo",
    "LabelClipTriggerCond",
    "EntryClipTriggerCondValue",
    "EnumClipTriggerCond",
    "ButtonCutBlock",
    "ButtonSmoothSpeed",
    "LabelPan",
    "SliderPan",
];

const TRIANGLE_MODES: [(&str, mt_triangles::Mode); 3] = [
    ("ButtonMoveVertexs", mt_triangles::Mode::Move),
    ("ButtonCreateTriangles", mt_triangles::Mode::Create),
    ("ButtonDeleteVertexs", mt_triangles::Mode::Delete),
];
const TRIANGLE_POS: [&str; 3] = ["EntryPosX", "EntryPosY", "EntryPosZ"];

/// Numbers as the inspector shows them, without trailing zeros (references 11, 14, 17: "1", "1.5", "0.05").
fn fmt_num(v: f32) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// Times as the original shows them: `0:03.69` (block start and end, cursor; references 02, 11).
fn fmt_clock(t: f32) -> String {
    tmf_menu::screens::race_clock((t.max(0.0) * 1000.0).round() as u32)
}

/// Entries and sliders the editor fills from a block key: (control id, display scale).
const KEY_FIELDS: [(&str, f32); 49] = [
    ("EntryPosXCamCustom", 1.0),
    ("EntryPosYCamCustom", 1.0),
    ("EntryPosZCamCustom", 1.0),
    ("EntryPitchCamCustom", 57.29578),
    ("EntryYawCamCustom", 57.29578),
    ("EntryRollCamCustom", 57.29578),
    ("EntryFovCamCustom", 1.0),
    ("EntryTargetPosXCamCustom", 1.0),
    ("EntryTargetPosYCamCustom", 1.0),
    ("EntryTargetPosZCamCustom", 1.0),
    ("EntryRightTangentXCamCustom", 1.0),
    ("EntryRightTangentYCamCustom", 1.0),
    ("EntryRightTangentZCamCustom", 1.0),
    ("EntryLeftTangentXCamCustom", 1.0),
    ("EntryLeftTangentYCamCustom", 1.0),
    ("EntryLeftTangentZCamCustom", 1.0),
    ("EntryPosXCamPath", 1.0),
    ("EntryPosYCamPath", 1.0),
    ("EntryPosZCamPath", 1.0),
    ("EntryPitchCamPath", 57.29578),
    ("EntryYawCamPath", 57.29578),
    ("EntryRollCamPath", 57.29578),
    ("EntryFovCamPath", 1.0),
    ("EntryTargetPosXCamPath", 1.0),
    ("EntryTargetPosYCamPath", 1.0),
    ("EntryTargetPosZCamPath", 1.0),
    ("EntryWeightCamPath", 1.0),
    ("EntryPosX", 1.0),
    ("EntryPosY", 1.0),
    ("EntryRot", 57.29578),
    ("EntryScaleX", 1.0),
    ("EntryScaleY", 1.0),
    ("EntryDepth", 1.0),
    ("SliderOpacity", 1.0),
    ("SliderOpacityTransFade", 1.0),
    ("EntrySpeedCamFxShake", 1.0),
    ("EntryIntensityCamFxShake", 1.0),
    ("EntryTimeValue", 1.0),
    ("EntryTimeTangent", 1.0),
    ("SliderFxIntensity", 1.0),
    ("SliderSensitivity", 1.0),
    ("EntryLensSize", 1.0),
    ("EntryFocusZ", 1.0),
    ("EntrySeparation", 1.0),
    ("EntryScreenDist", 1.0),
    ("SliderMusicVolume", 1.0),
    ("SliderSoundVolume", 1.0),
    ("SliderVolume", 1.0),
    ("EntryZ", 1.0),
];

/// Inspector frame of a block.
fn frame_of(b: &Block) -> &'static str {
    match b {
        Block::CameraCustom { .. } => "FrameBlockCameraCustom",
        Block::CameraPath { .. } => "FrameBlockCameraPath",
        Block::CameraGame { .. } => "FrameBlockCameraGame",
        Block::Fade { .. } => "FrameBlockTransitionFade",
        Block::Text { .. } => "FrameBlockText",
        Block::Image { .. } => "FrameBlockImage",
        Block::Triangles2D(_) | Block::Triangles3D(_) => "FrameBlockEditorTriangles",
        Block::Shake { .. } => "FrameBlockCameraFxShake",
        Block::MusicEffect { .. } => "FrameBlockMusicEffect",
        Block::FxColors { .. } => "FrameBlockFxColors",
        Block::Time { .. } => "FrameBlockTime",
        Block::Ghost { .. } => "FrameBlockGhost",
        Block::Sound(_) => "FrameBlockSound",
        Block::FxBloom { .. } => "FrameBlockFxBloom",
        Block::FxBlurDepth { .. } => "FrameBlockFxBlurDepth",
        Block::Stereo3d { .. } => "FrameBlock3dStereo",
        Block::Trails { .. } | Block::FxBlurMotion { .. } | Block::CameraOrbital { .. } => "",
    }
}

/// Index of the key the inspector shows: the last one at or before `t`.
fn key_index(b: &Block, t: f32) -> usize {
    let times = tmf_media::overview::key_times(b);
    times.iter().rposition(|k| *k <= t + 1e-3).unwrap_or(0)
}

/// The value of key `ki` of `b` behind control `id`.
fn slot<'a>(b: &'a mut Block, ki: usize, id: &str) -> Option<&'a mut f32> {
    let base = id.strip_suffix("CamCustom").or_else(|| id.strip_suffix("CamPath")).unwrap_or(id);
    let base = base.strip_suffix("Image").unwrap_or(base);
    match b {
        Block::CameraCustom { keys } | Block::CameraPath { keys } => {
            let k = keys.get_mut(ki)?;
            Some(match base {
                "EntryPosX" => &mut k.position[0],
                "EntryPosY" => &mut k.position[1],
                "EntryPosZ" => &mut k.position[2],
                "EntryPitch" => &mut k.pitch_yaw_roll[0],
                "EntryYaw" => &mut k.pitch_yaw_roll[1],
                "EntryRoll" => &mut k.pitch_yaw_roll[2],
                "EntryFov" => &mut k.fov,
                "EntryTargetPosX" => &mut k.target_position[0],
                "EntryTargetPosY" => &mut k.target_position[1],
                "EntryTargetPosZ" => &mut k.target_position[2],
                "EntryRightTangentX" => &mut k.right_tangent[0],
                "EntryRightTangentY" => &mut k.right_tangent[1],
                "EntryRightTangentZ" => &mut k.right_tangent[2],
                "EntryLeftTangentX" => &mut k.left_tangent[0],
                "EntryLeftTangentY" => &mut k.left_tangent[1],
                "EntryLeftTangentZ" => &mut k.left_tangent[2],
                "EntryWeight" => &mut k.weight,
                _ => return None,
            })
        }
        Block::Text { effect, .. } | Block::Image { effect, .. } => {
            let k = effect.keys.get_mut(ki)?;
            Some(match base {
                "EntryPosX" => &mut k.position[0],
                "EntryPosY" => &mut k.position[1],
                "EntryRot" => &mut k.rotation,
                "EntryScaleX" => &mut k.scale[0],
                "EntryScaleY" => &mut k.scale[1],
                "EntryDepth" => &mut k.depth,
                "SliderOpacity" => &mut k.opacity,
                _ => return None,
            })
        }
        Block::Fade { keys, .. } => (id == "SliderOpacityTransFade").then(|| keys.get_mut(ki).map(|k| &mut k.opacity)).flatten(),
        Block::Shake { keys } => {
            let k = keys.get_mut(ki)?;
            match id {
                "EntrySpeedCamFxShake" => Some(&mut k.speed),
                "EntryIntensityCamFxShake" => Some(&mut k.intensity),
                _ => None,
            }
        }
        Block::Time { keys } => {
            let k = keys.get_mut(ki)?;
            match id {
                "EntryTimeValue" => Some(&mut k.value),
                "EntryTimeTangent" => Some(&mut k.tangent),
                _ => None,
            }
        }
        Block::FxBloom { keys } => {
            let k = keys.get_mut(ki)?;
            match id {
                "SliderFxIntensity" => Some(&mut k.intensity),
                "SliderSensitivity" => Some(&mut k.sensitivity),
                _ => None,
            }
        }
        Block::FxColors { keys } => {
            let k = keys.get_mut(ki)?;
            match id {
                "SliderFxIntensity" => Some(&mut k.intensity),
                // The near frame's distance ("Maximum active distance"); the far frame is not shown.
                "EntryZ" => Some(&mut k.distance),
                _ => None,
            }
        }
        Block::FxBlurDepth { keys } => {
            let k = keys.get_mut(ki)?;
            match id {
                "EntryLensSize" => Some(&mut k.lens_size),
                "EntryFocusZ" => Some(&mut k.focus_z),
                _ => None,
            }
        }
        Block::Stereo3d { keys } => {
            let k = keys.get_mut(ki)?;
            match id {
                "EntrySeparation" => Some(&mut k.up_to_max),
                "EntryScreenDist" => Some(&mut k.screen_distance),
                _ => None,
            }
        }
        Block::MusicEffect { keys } => {
            let k = keys.get_mut(ki)?;
            match id {
                "SliderMusicVolume" => Some(&mut k.music_volume),
                "SliderSoundVolume" => Some(&mut k.sound_volume),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Text the inspector edits: track name, block text, game camera name.
fn text_slot<'a>(rm: &'a mut ReplayMode, id: &str) -> Option<&'a mut String> {
    if id == "EntryTrackName" {
        let ti = rm.track_sel;
        return rm.clip.tracks.get_mut(ti).map(|t| &mut t.name);
    }
    let (ti, bi) = rm.selected?;
    match (rm.clip.tracks.get_mut(ti)?.blocks.get_mut(bi)?, id) {
        (Block::Text { text, .. }, "EntryTrackText") => Some(text),
        // The file field of the image block (`FrameBlockImage`, an entry); the path is relative to the user or game
        // folder (`tmf_media::files`).
        (Block::Image { image, .. }, "EntryTrackImage") => Some(&mut image.path),
        (Block::CameraGame { camera, .. }, "EntryCameraGameCur") => Some(camera),
        _ => None,
    }
}

/// Screen state of the MediaTracker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Popup {
    AddTrack,
    InsertBlock,
}

/// Removals the original asks about first (`FrameAskYesNo`, msgids of `CGameCtnMediaTracker`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Removal {
    Block,
    Track,
    Clip,
    AllKeys,
}

impl Removal {
    fn question(self) -> &'static str {
        match self {
            Removal::Block => "Really remove block ?",
            Removal::Track => "Really remove track ?",
            Removal::Clip => "Really remove clip ?",
            Removal::AllKeys => "Really destroy all keys ?",
        }
    }
}

pub struct MtScreen {
    panel: Panel,
    edit: Option<orig::EditBox>,
    menu: Option<(Popup, Vec<BlockKind>)>,
    menu_panel: Option<Panel>,
    menu_pick: Option<usize>,
    /// Entries and sliders that exist in the current inspector, with their frame.
    live: Vec<(String, String)>,
    tl: mt_timeline::View,
    ask: Option<Removal>,
    confirm: Option<(Removal, Panel, Map)>,
    /// A track was chosen (the original starts without one: no track info, no block buttons; reference 01).
    track_chosen: bool,
    /// The cameras' `FrameAdvanced` is shown.
    advanced: bool,
    /// An open `FrameMessage` (`ReplayMode::notice`).
    message: Option<(Panel, Map)>,
    tri: mt_triangles::View,
}

impl MtScreen {
    pub fn load(orig: &mut OrigUi) -> Result<MtScreen, String> {
        let root = orig.media_tracker.clone().ok_or("MediaTracker frame missing")?;
        let mut rt = scene::Runtime::default();
        orig::icon_defaults(&mut orig.set, &root, &mut rt);
        let mut panel = Panel::new(root, rt);
        // The game's script fills the lists; they are drawn here.
        for id in ["ListButtonPrev", "ListButtonNext"] {
            panel.runtime.hidden.insert(id.into());
        }
        Ok(MtScreen { panel, edit: None, menu: None, menu_panel: None, menu_pick: None, live: Vec::new(), tl: mt_timeline::View::default(), ask: None, confirm: None, track_chosen: false, advanced: false, message: None, tri: mt_triangles::View::default() })
    }

    fn rect_in(&self, map: &Map, frame: &str, id: &str) -> Option<Rect> {
        let it = self.panel.root.find(frame)?.find(id)?;
        let (c, half) = scene::geometry(it)?;
        Some(map.menu_rect([c[0] - half[0], c[1] - half[1], c[0] + half[0], c[1] + half[1]]))
    }

    /// The key the inspector shows: the selected key of the block, else the last key at or before the cursor.
    fn shown_key(&self, sel: (usize, usize), b: &Block, t: f32) -> usize {
        match self.tl.key {
            Some((ti, bi, k)) if (ti, bi) == sel => k,
            _ => key_index(b, t),
        }
    }

    /// The key of the chosen 2D triangle block that its editor changes; the original needs a chosen key.
    fn triangle_key(&self, rm: &ReplayMode) -> Option<mt_triangles::At> {
        let at = self.tl.key.filter(|(t, b, _)| Some((*t, *b)) == rm.selected)?;
        matches!(rm.clip.tracks.get(at.0)?.blocks.get(at.1)?, Block::Triangles2D(_)).then_some(at)
    }

    /// Runtime values of this frame of the screen: visible inspector, key values, tooltip, pressed toggles, and the
    /// controls the original hides or disables.
    fn sync(&mut self, rm: &mut ReplayMode, tr: &tmf_menu::scene::Catalog) {
        if rm.selected.is_some() {
            self.track_chosen = true;
        }
        if rm.selected.is_none() || self.tl.key.is_some_and(|(t, b, _)| Some((t, b)) != rm.selected) {
            self.tl.key = None;
        }
        self.tri.follow(rm.selected);
        let tri_key = self.triangle_key(rm);
        let shown = rm.selected.and_then(|(ti, bi)| rm.clip.tracks.get(ti)?.blocks.get(bi).map(|b| self.shown_key((ti, bi), b, rm.t)));
        let rt = &mut self.panel.runtime;
        rt.hidden.retain(|h| h.starts_with("List"));
        rt.texts.clear();
        rt.sliders.clear();
        rt.selected.clear();
        rt.disabled.clear();
        rt.colors.clear();
        rt.literal.clear();
        for id in HIDDEN_IN_REPLAY {
            rt.hidden.insert(id.into());
        }
        let mut active = vec!["FrameClipInfo"];
        self.live.clear();
        let mut keep_playing = false;
        let tracks = rm.clip.tracks.len();
        let track = if self.track_chosen && rm.track_sel < tracks { Some(rm.track_sel) } else { None };
        if let Some(t) = track.and_then(|i| rm.clip.tracks.get(i)) {
            active.push("FrameTrackInfo");
            keep_playing = t.keep_playing;
            rt.texts.insert("/EntryTrackName".into(), t.name.clone());
            rt.literal.insert("/EntryTrackName".into());
        }
        let mut keys = 0;
        if let Some((ti, bi)) = rm.selected
            && let Some(b) = rm.clip.tracks.get_mut(ti).and_then(|t| t.blocks.get_mut(bi))
        {
            active.push("FrameBlockInfo");
            let (a, z) = b.range();
            rt.texts.insert("/EntryBlockStart".into(), fmt_clock(a));
            rt.texts.insert("/EntryBlockEnd".into(), fmt_clock(z));
            keys = tmf_media::overview::key_count(b);
            let frame = frame_of(b);
            if !frame.is_empty() {
                active.push(frame);
                let ki = shown.unwrap_or(0);
                for (id, scale) in KEY_FIELDS {
                    if let Some(v) = slot(b, ki, id) {
                        if id.starts_with("Slider") {
                            rt.sliders.insert(format!("/{id}"), v.clamp(0.0, 1.0));
                        } else {
                            let shown = *v * scale;
                            let shown = if scale > 1.0 { (shown + 180.0).rem_euclid(360.0) - 180.0 } else { shown };
                            rt.texts.insert(format!("/{id}"), fmt_num(shown));
                        }
                        self.live.push((frame.to_string(), id.to_string()));
                    }
                }
            }
            match b {
                Block::Text { text, .. } => {
                    rt.texts.insert("/EntryTrackText".into(), text.clone());
                    rt.literal.insert("/EntryTrackText".into());
                    self.live.push((frame.into(), "EntryTrackText".into()));
                }
                Block::CameraGame { camera, .. } => {
                    rt.texts.insert("/EntryCameraGameCur".into(), camera.clone());
                    rt.literal.insert("/EntryCameraGameCur".into());
                    self.live.push((frame.into(), "EntryCameraGameCur".into()));
                }
                Block::CameraCustom { keys } | Block::CameraPath { keys } => {
                    let sfx = if frame == "FrameBlockCameraPath" { "CamPath" } else { "CamCustom" };
                    if let Some(k) = keys.get(shown.unwrap_or(0)) {
                        // Reference 02: "Lokaler Spieler" (|CameraTargetVehicle|LocalPlayer), "-1-Ohne" (anchor, None),
                        // "Feste Tangente" (|CameraInterp|FixedTangent). Draft: target -1 is shown as none, 0 as
                        // the local player.
                        let target = match k.target {
                            i32::MIN..=-1 => tr.tr("|CameraTargetVehicle|None").to_string(),
                            0 => tr.tr("|CameraTargetVehicle|LocalPlayer").to_string(),
                            n => n.to_string(),
                        };
                        let anchor = if k.anchor < 0 { format!("{}-{}", k.anchor, tr.tr("None")) } else { k.anchor.to_string() };
                        let interp = match k.interpolation {
                            tmf_gbx::mediatracker::Interpolation::None => "|CameraInterp|None",
                            tmf_gbx::mediatracker::Interpolation::Hermite => "|CameraInterp|Hermite",
                            tmf_gbx::mediatracker::Interpolation::Linear => "|CameraInterp|Linear",
                            _ => "|CameraInterp|FixedTangent",
                        };
                        for (id, v) in [(format!("EntryTarget{sfx}"), target), (format!("EntryAnchor{sfx}"), anchor)] {
                            rt.literal.insert(format!("/{id}"));
                            rt.texts.insert(format!("/{id}"), v);
                        }
                        rt.texts.insert(format!("/EnumInterpolation{sfx}"), interp.into());
                        if k.anchor_vis {
                            rt.selected.insert(format!("ButtonAnchorVisible{sfx}"));
                        }
                    }
                }
                Block::Image { image, .. } => {
                    rt.texts.insert("/EntryTrackImage".into(), image.path.clone());
                    rt.literal.insert("/EntryTrackImage".into());
                    self.live.push((frame.into(), "EntryTrackImage".into()));
                }
                Block::Sound(s) => {
                    rt.texts.insert("/EntryTrackSound".into(), s.path().to_string());
                    rt.literal.insert("/EntryTrackSound".into());
                    rt.texts.insert("/EntryPlayCount".into(), s.play_count().to_string());
                    if s.looping() {
                        rt.selected.insert("ButtonLooping".into());
                    }
                }
                Block::Triangles2D(t) => {
                    self.tri.trim(t.vertices_per_key);
                    // `EditModeSet`: the button of the current mode is dead, without a key all three are.
                    for (id, mode) in TRIANGLE_MODES {
                        if tri_key.is_none() || self.tri.mode == mode {
                            rt.disabled.insert(id.into());
                        }
                    }
                    if tri_key.is_none() || self.tri.selected.is_empty() {
                        rt.hidden.extend(["FrameColor".to_string(), "FramePos".to_string()]);
                    } else if let Some(c) = self.tri.selected.first().and_then(|&i| t.colors.get(i)) {
                        rt.sliders.insert("/SliderOpacity".into(), c[3].clamp(0.0, 1.0));
                    }
                    if self.advanced
                        && let Some(p) = self.tri.position(t, shown.unwrap_or(0))
                    {
                        for (id, v) in TRIANGLE_POS.into_iter().zip(*p) {
                            rt.texts.insert(format!("/{id}"), fmt_num(v));
                            self.live.push((frame.into(), id.into()));
                        }
                    }
                }
                Block::Triangles3D(_) => {
                    rt.hidden.extend(["FrameColor".to_string(), "FramePos".to_string()]);
                    rt.disabled.extend(TRIANGLE_MODES.map(|(id, _)| id.to_string()));
                }
                Block::FxColors { .. } => {
                    // Only the near settings are shown (reference 16: "Nah").
                    rt.hidden.insert("FrameBlockFxColorsFarZ".into());
                    rt.texts.insert("/EnumZMode".into(), "Near".into());
                }
                Block::FxBlurDepth { keys } => {
                    // The focus distance is hidden unless forced (ref. 14).
                    if keys.get(shown.unwrap_or(0)).is_some_and(|k| k.force_focus) {
                        rt.selected.insert("ButtonForceZ".into());
                    } else {
                        rt.hidden.extend(["LabelFocusZ".to_string(), "EntryFocusZ".to_string()]);
                    }
                }
                _ => {}
            }
        }
        if !self.advanced {
            rt.hidden.insert("FrameAdvanced".into());
        }
        for f in INSPECTORS.iter().chain(["FrameBlockInfo", "FrameTrackInfo"].iter()) {
            if !active.contains(f) {
                rt.hidden.insert((*f).into());
            }
        }
        if active.contains(&"FrameTrackInfo") {
            self.live.push(("FrameTrackInfo".into(), "EntryTrackName".into()));
        }
        for id in ["EntryBlockStart", "EntryBlockEnd"] {
            if active.contains(&"FrameBlockInfo") {
                self.live.push(("FrameBlockInfo".into(), id.into()));
            }
        }
        // References 01, 03, 02/11: block buttons with a chosen track, key buttons with a chosen block; insert key
        // only without a chosen key, remove key only with one; remove all keys is dim on
        // every reference (blocks of two keys).
        if track.is_none() {
            rt.hidden.insert("FrameBlockOps".into());
        }
        if rm.selected.is_none() {
            rt.hidden.insert("FrameKeyOps".into());
        }
        if self.tl.key.is_some() {
            rt.disabled.insert("ButtonInsertKey".into());
        } else {
            rt.disabled.insert("ButtonRemoveKey".into());
        }
        if keys <= 2 {
            rt.disabled.insert("ButtonRemoveAllKeys".into());
        }
        // The original writes "Time :" untranslated into `LabelReplayTime`; the cursor as on the references.
        rt.texts.insert("/LabelReplayTime".into(), "Time :".into());
        rt.literal.insert("/LabelReplayTime".into());
        rt.texts.insert("/EntryReplayTime".into(), fmt_clock(rm.t));
        self.live.push((String::new(), "EntryReplayTime".into()));
        let values: Vec<String> = self.live.iter().filter(|(_, id)| id.starts_with("Entry")).map(|(_, id)| format!("/{id}")).collect();
        for k in values {
            rt.colors.insert(k, VALUE_INK);
        }
        if keep_playing {
            rt.selected.insert("ButtonKeepPlaying".into());
        }
        // Reference 01 (clip camera) shows "switch to free camera" and not the clip camera button.
        rt.hidden.insert(if rm.preview_camera { "ButtonCamClip" } else { "ButtonCamFree" }.into());
        if rm.playing {
            rt.selected.insert(if rm.speed < 0.99 { "ButtonSlowForward" } else { "ButtonNormalForward" }.into());
        }
        // Tooltip: the text of the button under the mouse, else nothing.
        let hover = self.panel.state.hover.and_then(|i| self.panel.state.targets.get(i)).map(|t| t.id.clone());
        let tip = hover.and_then(|id| {
            let it = self.panel.root.find(&id)?;
            tmf_menu::classes::is_kind_of(it.class, tmf_menu::classes::CCONTROL_BUTTON).then_some(())?;
            it.field("text_id").and_then(Value::as_str).map(str::to_string)
        });
        self.panel.runtime.texts.insert("/ToolTip".into(), tip.unwrap_or_default());
    }

    fn activate(&mut self, id: &str, rm: &mut ReplayMode, _at: Pos2) {
        match id {
            "ButtonExit" => rm.want_quit = true,
            "ButtonSave" | "ButtonExportClip" => {
                if let Err(e) = rm.save() {
                    rm.status = e;
                }
            }
            "ButtonImportClip" => rm.use_track_intro(),
            "ButtonPreview" => {
                rm.t = 0.0;
                rm.playing = true;
                rm.speed = 1.0;
                rm.preview_camera = true;
                rm.fullscreen = true;
            }
            // Not built: ghost import, video, screenshot, player names (gaps).
            "ButtonImportGhosts" | "ButtonShootVideo" | "ButtonShootScreen" | "ButtonDisplayPlayerNames" => {}
            "ButtonFirstFrame" => rm.t = 0.0,
            "ButtonLastFrame" => rm.t = rm.duration(),
            "ButtonStop" => rm.playing = false,
            "ButtonSlowForward" => {
                // Slow forward plays at 0.1.
                rm.speed = 0.1;
                rm.playing = true;
            }
            "ButtonNormalForward" => {
                rm.speed = 1.0;
                rm.playing = true;
            }
            "ButtonShowFullTimeLine" => self.tl.show_full(rm),
            "ButtonCamFree" => rm.preview_camera = false,
            "ButtonCamClip" => rm.preview_camera = true,
            // ButResetRoll/ButResetDir act on the free camera, which has no roll here.
            "ButtonCamResetRoll" | "ButtonCamResetDir" => {}
            "ButtonAdvanced" => self.advanced ^= true,
            "ButtonMoveVertexs" | "ButtonCreateTriangles" | "ButtonDeleteVertexs" => {
                if self.triangle_key(rm).is_some()
                    && let Some((_, mode)) = TRIANGLE_MODES.into_iter().find(|(b, _)| *b == id)
                {
                    self.tri.set_mode(mode);
                }
            }
            "ButtonForceZ" => {
                if let Some((ti, bi)) = rm.selected {
                    let ki = rm.clip.tracks.get(ti).and_then(|t| t.blocks.get(bi)).map(|b| self.shown_key((ti, bi), b, rm.t));
                    rm.checkpoint();
                    if let (Some(Block::FxBlurDepth { keys }), Some(ki)) = (rm.clip.tracks.get_mut(ti).and_then(|t| t.blocks.get_mut(bi)), ki)
                        && let Some(k) = keys.get_mut(ki)
                    {
                        k.force_focus ^= true;
                    }
                }
            }
            "ButtonAddTrack" => self.menu = Some((Popup::AddTrack, edit::add_track_kinds(&rm.clip))),
            "ButtonRemoveTrack" => self.ask = Some(Removal::Track),
            "ButtonRemoveClip" => self.ask = Some(Removal::Clip),
            "ButtonInsertBlock" => self.menu = Some((Popup::InsertBlock, edit::insert_kinds(&rm.clip, rm.track_sel))),
            "ButtonRemoveBlock" => self.ask = Some(Removal::Block),
            // Cut block only reads the time and changes nothing.
            "ButtonCutBlock" => {}
            // Insert key: only without a chosen key, into the chosen track's block under the cursor; the
            // new key becomes the chosen one (SelectItem).
            "ButtonInsertKey" => {
                if self.track_chosen && self.tl.key.is_none() {
                    let tr = rm.track_sel;
                    let from = rm.selected.and_then(|(ti, bi)| rm.clip.tracks.get(ti)?.blocks.get(bi).map(|b| key_index(b, rm.t))).unwrap_or(0);
                    if let Some((bi, ki)) = rm.insert_key(tr, from) {
                        rm.selected = Some((tr, bi));
                        self.tl.key = Some((tr, bi, ki));
                    }
                }
            }
            // Remove key removes the chosen key.
            "ButtonRemoveKey" => {
                if let Some((ti, bi, ki)) = self.tl.key.take() {
                    rm.checkpoint();
                    if let Some(b) = rm.clip.tracks.get_mut(ti).and_then(|x| x.blocks.get_mut(bi)) {
                        edit::remove_key(b, ki);
                    }
                }
            }
            "ButtonRemoveAllKeys" => self.ask = Some(Removal::AllKeys),
            "ButtonKeepPlaying" => {
                let ti = rm.track_sel;
                if rm.clip.tracks.get(ti).is_some() {
                    rm.checkpoint();
                    rm.clip.tracks[ti].keep_playing ^= true;
                }
            }
            _ => {}
        }
    }

    /// Pixel position helper for scripts: centre of a control in window points.
    pub fn center_of(&self, map: &Map, id: &str) -> Option<Pos2> {
        if let Some((_, panel, m)) = &self.confirm {
            return panel.rect_of(m, id).map(|r| r.center());
        }
        if let Some((panel, m)) = &self.message {
            return panel.rect_of(m, id).map(|r| r.center());
        }
        // `Block#<track>#<block>` or `Block#last`: a block on the time line.
        if id == "Block#last" {
            return self.tl.shown.last().map(|(_, p)| *p);
        }
        if let Some(rest) = id.strip_prefix("Block#") {
            let (t, b) = rest.split_once('#')?;
            let key = (t.parse().ok()?, b.parse().ok()?);
            return self.tl.shown.iter().find(|(k, _)| *k == key).map(|(_, p)| *p);
        }
        if let Some(p) = &self.menu_panel {
            return p.rect_of(map, id).map(|r| r.center());
        }
        self.panel.rect_of(map, id).map(|r| r.center())
    }

    fn remove(what: Removal, rm: &mut ReplayMode) {
        match what {
            Removal::Block => rm.delete_selected(),
            Removal::Clip => rm.clear_clip(),
            Removal::Track => {
                if rm.track_sel < rm.clip.tracks.len() {
                    rm.checkpoint();
                    let ti = rm.track_sel;
                    edit::remove_track(&mut rm.clip, ti);
                    rm.selected = None;
                    rm.track_sel = ti.saturating_sub(1);
                }
            }
            Removal::AllKeys => {
                if let Some((ti, bi)) = rm.selected {
                    rm.checkpoint();
                    if let Some(b) = rm.clip.tracks.get_mut(ti).and_then(|x| x.blocks.get_mut(bi)) {
                        while tmf_media::overview::key_count(b) > 2 && edit::remove_key(b, 1) {}
                    }
                }
            }
        }
    }

    /// The yes/no question of a removal, drawn over the screen like the editor's own dialogs.
    fn confirm_ui(&mut self, orig: &mut OrigUi, ui: &mut egui::Ui, rm: &mut ReplayMode, panels: &mut Vec<Rect>) {
        let screen = ui.max_rect();
        if let Some(what) = self.ask.take()
            && let Some(s) = tmf_menu::screens::ask_yes_no(&orig.set, what.question())
        {
            let h = screen.height() * 0.80;
            let map = Map::stretched(Rect::from_center_size(screen.center(), Vec2::new(h * 4.0 / 3.0, h)));
            self.confirm = Some((what, Panel::new(s.root, s.runtime), map));
        }
        let Some((what, panel, map)) = self.confirm.as_mut() else { return };
        panels.push(screen);
        let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("mt-confirm")));
        painter.rect_filled(screen, 0.0, Color32::from_black_alpha(110));
        panel.paint(orig, &painter, map);
        let (pos, down, up, esc) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed(), i.pointer.primary_released(), i.key_pressed(egui::Key::Escape)));
        let esc = esc || std::mem::take(&mut rm.escape);
        let hit = pos.and_then(|p| panel.pointer(map, p, down, up));
        let what = *what;
        match hit.as_deref() {
            Some("ButtonYes") => {
                Self::remove(what, rm);
                self.confirm = None;
            }
            Some("ButtonNo") => self.confirm = None,
            _ if esc => self.confirm = None,
            _ => {}
        }
    }

    /// `FrameMessage` with "Ok" for the messages of the original (`ReplayMode::notice`), drawn like the questions.
    fn message_ui(&mut self, orig: &mut OrigUi, ui: &mut egui::Ui, rm: &mut ReplayMode, panels: &mut Vec<Rect>) {
        let screen = ui.max_rect();
        if let Some(msg) = rm.notice.take()
            && let Some(s) = tmf_menu::screens::message(&orig.set, msg)
        {
            let h = screen.height() * 0.80;
            let map = Map::stretched(Rect::from_center_size(screen.center(), Vec2::new(h * 4.0 / 3.0, h)));
            self.message = Some((Panel::new(s.root, s.runtime), map));
        }
        let Some((panel, map)) = self.message.as_mut() else { return };
        panels.push(screen);
        let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("mt-message")));
        painter.rect_filled(screen, 0.0, Color32::from_black_alpha(110));
        panel.paint(orig, &painter, map);
        let (pos, down, up, done) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed(), i.pointer.primary_released(), i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::Enter)));
        let done = done || std::mem::take(&mut rm.escape);
        let hit = pos.and_then(|p| panel.pointer(map, p, down, up));
        if done || hit.as_deref() == Some("ButtonOk") {
            self.message = None;
        }
    }

    /// Scripts: picks entry `i` of the open block menu next frame.
    pub fn pick_block(&mut self, i: usize) {
        self.menu_pick = Some(i);
    }

    pub fn commit(&mut self, rm: &mut ReplayMode, id: &str, text: &str) {
        let num = text.trim().replace(',', ".").parse::<f32>().ok();
        if id == "EntryReplayTime" {
            if let Some(v) = parse_time(text) {
                rm.t = v.clamp(0.0, rm.duration());
            }
            return;
        }
        if text_slot(rm, id).is_some() {
            rm.checkpoint();
            if let Some(s) = text_slot(rm, id) {
                *s = text.to_string();
            }
            return;
        }
        let Some(v) = num else { return };
        let Some((ti, bi)) = rm.selected else { return };
        let t = rm.t;
        if id == "EntryBlockStart" || id == "EntryBlockEnd" {
            rm.checkpoint();
            if let Some(b) = rm.clip.tracks.get_mut(ti).and_then(|x| x.blocks.get_mut(bi)) {
                let (a, z) = b.range();
                if id == "EntryBlockStart" {
                    edit::retime(b, v.clamp(0.0, z - 0.05), z);
                } else {
                    edit::retime(b, a, v.max(a + 0.05));
                }
            }
            return;
        }
        let scale = KEY_FIELDS.iter().find(|(k, _)| *k == id).map_or(1.0, |(_, s)| *s);
        rm.checkpoint();
        let tl_key = self.tl.key;
        if let Some(k) = TRIANGLE_POS.iter().position(|p| *p == id)
            && let Some(at) = self.triangle_key(rm)
        {
            if let Some(Block::Triangles2D(t)) = rm.clip.tracks.get_mut(ti).and_then(|x| x.blocks.get_mut(bi))
                && let Some(p) = self.tri.position(t, at.2)
            {
                p[k] = v;
            }
            return;
        }
        if let Some(b) = rm.clip.tracks.get_mut(ti).and_then(|x| x.blocks.get_mut(bi)) {
            let ki = match tl_key {
                Some((kt, kb, k)) if (kt, kb) == (ti, bi) => k,
                _ => key_index(b, t),
            };
            if let Some(slot) = slot(b, ki, id) {
                *slot = v / scale;
            }
        }
    }

    /// Draws the whole screen. `view` receives the rectangle of the 3D view (points), `panels` the rectangles
    /// that swallow pointer input.
    pub fn ui(&mut self, orig: &mut OrigUi, ui: &mut egui::Ui, rm: &mut ReplayMode, view: &mut Option<Rect>, panels: &mut Vec<Rect>) {
        let screen = ui.max_rect();
        let map = Map::stretched(screen);
        self.sync(rm, &orig.set.assets.catalog);
        let vr = self.panel.rect_of(&map, "QuadDrawRect").map(|r| r.intersect(screen));
        *view = vr;
        // The scene is only to be seen inside the view; the frame's own windows are partly translucent.
        if let Some(v) = vr {
            let c = Color32::from_rgb(24, 26, 32);
            let p = ui.painter();
            p.rect_filled(Rect::from_min_max(screen.min, Pos2::new(screen.max.x, v.min.y)), 0.0, c);
            p.rect_filled(Rect::from_min_max(Pos2::new(screen.min.x, v.max.y), screen.max), 0.0, c);
            p.rect_filled(Rect::from_min_max(Pos2::new(screen.min.x, v.min.y), Pos2::new(v.min.x, v.max.y)), 0.0, c);
            p.rect_filled(Rect::from_min_max(Pos2::new(v.max.x, v.min.y), Pos2::new(screen.max.x, v.max.y)), 0.0, c);
            paint_overlays(ui, rm, v);
        }
        for id in ["BgQuad_ 1", "BgQuad"] {
            if let Some(r) = self.panel.rect_of(&map, id) {
                panels.push(r);
            }
        }
        self.panel.paint(orig, ui.painter(), &map);
        if let Some(at) = self.triangle_key(rm)
            && let Some(v) = vr
        {
            self.triangles(ui, rm, at, v, &map);
            // Clicks in the view belong to the corners, not to the free camera.
            panels.push(v);
        }

        let (pos, down, up) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed(), i.pointer.primary_released()));
        if let Some(p) = pos
            && self.edit.is_none()
            && self.menu.is_none()
            && self.confirm.is_none()
            && self.message.is_none()
            && !vr.is_some_and(|v| v.contains(p))
            && let Some(id) = self.panel.pointer(&map, p, down, up)
        {
            self.activate(&id, rm, p);
        }

        self.timeline(ui, rm, &map);
        self.lists(ui, rm, &map);
        self.fields(ui, rm, &map);
        self.block_menu(orig, ui, rm, panels);
        self.entry_editor(ui, rm);
        self.confirm_ui(orig, ui, rm, panels);
        self.message_ui(orig, ui, rm, panels);
        rm.escape = false;
        rm.modal = self.menu.is_some() || self.ask.is_some() || self.confirm.is_some() || self.message.is_some() || self.edit.is_some();
    }

    fn triangles(&mut self, ui: &mut egui::Ui, rm: &mut ReplayMode, at: mt_triangles::At, view: Rect, map: &Map) {
        if self.menu.is_some() || self.confirm.is_some() || self.message.is_some() || self.edit.is_some() || rm.playing {
            return;
        }
        self.tri.view_ui(ui, rm, at, view);
        // The chooser's two parts are centred on their position; their sizes come from chunk 0x0701e002.
        let part = |id: &str, w: f32, h: f32| {
            let p = self.panel.root.find(mt_triangles::FRAME)?.find(id)?.pos;
            Some(map.menu_rect([p[0] - w * 0.5, p[1] - h * 0.5, p[0] + w * 0.5, p[1] + h * 0.5]))
        };
        let (hue, sv) = (part("ColorChooserHue", 0.25, 0.025), part("ColorChooserSV", 0.25, 0.175));
        if let (Some(hue), Some(sv)) = (hue, sv) {
            self.tri.chooser_ui(ui, rm, at, hue, sv);
        }
        if let Some(r) = self.rect_in(map, mt_triangles::FRAME, "SliderOpacity") {
            self.tri.opacity_ui(ui, rm, at, r);
        }
    }

    fn timeline(&mut self, ui: &mut egui::Ui, rm: &mut ReplayMode, map: &Map) {
        let Some(r) = self.panel.rect_of(map, "TimeLine2") else { return };
        let r = r.intersect(ui.max_rect());
        let active = self.menu.is_none() && self.confirm.is_none() && self.ask.is_none() && self.message.is_none();
        self.tl.ui(ui, rm, r, active);
    }

    fn lists(&mut self, ui: &mut egui::Ui, rm: &mut ReplayMode, map: &Map) {
        // The clip list is hidden for a replay.
        if let Some(r) = self.rect_in(map, "FrameTrackList", "ListBgQuad") {
            let h = (r.height() / 6.0).clamp(14.0, 26.0);
            let mut pick = None;
            // Row and selection colours and the label ink are measured on the reference (01/03-*.png).
            let first = self.tl.first;
            for (i, t) in rm.clip.tracks.iter().enumerate().skip(first).take(mt_timeline::ROWS) {
                let row = Rect::from_min_size(r.min + Vec2::new(0.0, h * (i - first) as f32), Vec2::new(r.width(), h));
                let bg = if self.track_chosen && i == rm.track_sel { Color32::from_rgb(104, 60, 67) } else { Color32::from_rgb(82, 82, 82) };
                ui.painter().rect_filled(row, 0.0, bg);
                ui.painter().with_clip_rect(row).text(row.left_center() + Vec2::new(2.0, 0.0), egui::Align2::LEFT_CENTER, &t.name, egui::FontId::proportional(h * 0.6), Color32::from_rgb(201, 182, 133));
                if ui.interact(row, egui::Id::unique(("mt-track", i)), Sense::click()).clicked() {
                    pick = Some(i);
                }
            }
            if let Some(i) = pick {
                self.track_chosen = true;
                rm.track_sel = i;
            }
        }
    }

    /// Clicking an entry edits it, dragging a slider changes the value of the shown key.
    fn fields(&mut self, ui: &mut egui::Ui, rm: &mut ReplayMode, map: &Map) {
        let live = self.live.clone();
        for (frame, id) in live {
            let rect = if frame.is_empty() { self.panel.rect_of(map, &id) } else { self.rect_in(map, &frame, &id) };
            let Some(rect) = rect else { continue };
            if id.starts_with("Slider") {
                let resp = ui.interact(rect, egui::Id::unique(("mt-slider", &frame, &id)), Sense::click_and_drag());
                if resp.drag_started() || resp.clicked() {
                    rm.checkpoint();
                }
                if (resp.dragged() || resp.clicked())
                    && let Some(p) = resp.interact_pointer_pos()
                {
                    let v = ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
                    if let Some((ti, bi)) = rm.selected {
                        let t = rm.t;
                        if let Some(b) = rm.clip.tracks.get_mut(ti).and_then(|x| x.blocks.get_mut(bi)) {
                            let ki = key_index(b, t);
                            if let Some(s) = slot(b, ki, &id) {
                                *s = v;
                            }
                        }
                    }
                }
            } else {
                let resp = ui.interact(rect, egui::Id::unique(("mt-entry", &frame, &id)), Sense::click());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
                }
                if resp.clicked() {
                    let buf = self.panel.runtime.texts.get(&format!("/{id}")).cloned().unwrap_or_default();
                    self.edit = Some(orig::EditBox::new(&id, buf));
                }
            }
        }
    }

    fn entry_editor(&mut self, ui: &mut egui::Ui, rm: &mut ReplayMode) {
        let Some(mut e) = self.edit.take() else { return };
        match e.show(ui.ctx()) {
            Some(true) => {
                let (id, buf) = (e.id.clone(), e.buf.clone());
                self.commit(rm, &id, &buf);
            }
            Some(false) => {}
            None => self.edit = Some(e),
        }
    }

    /// The block type popup of "Add track" (`ButAddTrack`, "New Track : Block type") and "Insert block"
    /// (`ButInsertBlock`, "New block type"): `FrameDialogPopUp` filled as the game's popup does
    /// ([`tmf_menu::screens::popup_list`]), over the whole window like the reference images 08/09.
    fn block_menu(&mut self, orig: &mut OrigUi, ui: &mut egui::Ui, rm: &mut ReplayMode, panels: &mut Vec<Rect>) {
        let Some((kind, items)) = self.menu.clone() else {
            self.menu_panel = None;
            return;
        };
        let screen = ui.max_rect();
        let map = Map::stretched(screen);
        if self.menu_panel.is_none() {
            let title = match kind {
                Popup::AddTrack => "New Track : Block type",
                Popup::InsertBlock => "New block type",
            };
            let names: Vec<&str> = items.iter().map(|k| k.msgid()).collect();
            let Some(s) = tmf_menu::screens::popup_list(&orig.set, title, &names, (1, 1)) else {
                self.menu = None;
                return;
            };
            self.menu_panel = Some(Panel::new(s.root, s.runtime));
        }
        let Some(panel) = self.menu_panel.as_mut() else { return };
        panels.push(screen);
        let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("mt-block-menu")));
        panel.paint(orig, &painter, &map);
        let (pos, down, up, esc) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed(), i.pointer.primary_released(), i.key_pressed(egui::Key::Escape)));
        let esc = esc || std::mem::take(&mut rm.escape);
        let hit = pos.and_then(|p| panel.pointer(&map, p, down, up));
        let mut pick = self.menu_pick.take();
        if let Some(i) = hit.as_deref().and_then(|id| id.strip_prefix("GridContainer#")).and_then(|i| i.parse::<usize>().ok()) {
            pick = Some(i);
        }
        let cancel = esc || hit.as_deref() == Some("ButtonCancel");
        let tr = &orig.set.assets.catalog;
        if let Some(&k) = pick.and_then(|i| items.get(i)) {
            match kind {
                Popup::AddTrack => rm.add_track_of(k, tr.tr(k.msgid())),
                Popup::InsertBlock => rm.add_block(k),
            }
            // Reference 11: after inserting, the new block's first key is the chosen one (insert key is dim).
            self.track_chosen = true;
            self.tl.key = rm.selected.map(|(t, b)| (t, b, 0));
        }
        if pick.is_some() || cancel {
            self.menu = None;
            self.menu_panel = None;
        }
    }
}

/// `m:ss.mmm`, `ss.mmm` or plain seconds.
pub fn parse_time(s: &str) -> Option<f32> {
    let s = s.trim().replace(',', ".");
    match s.split_once(':') {
        Some((m, rest)) => Some(m.parse::<f32>().ok()? * 60.0 + rest.parse::<f32>().ok()?),
        None => s.parse().ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_parse() {
        assert_eq!(parse_time("1:02.5"), Some(62.5));
        assert_eq!(parse_time("3,25"), Some(3.25));
        assert_eq!(parse_time("x"), None);
    }

    #[test]
    fn key_fields_reach_their_blocks() {
        let mut b = edit::new_block(BlockKind::Text, 1.0, 2.0);
        assert!(slot(&mut b, 0, "EntryPosX").is_some());
        assert!(slot(&mut b, 0, "SliderOpacity").is_some());
        assert!(slot(&mut b, 0, "EntryFovCamCustom").is_none());
        let mut c = edit::new_block(BlockKind::CameraCustom, 0.0, 1.0);
        assert!(slot(&mut c, 0, "EntryFovCamCustom").is_some(), "a new camera block has two keys");
        assert!(slot(&mut c, 5, "EntryPosX").is_none());
    }
}
