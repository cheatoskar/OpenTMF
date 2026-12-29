//! The replay editor in the game's own MediaTracker interface (`UIMediaTracker.Frame.Gbx`): the frame is drawn by
//! `tmf-menu` ([`crate::orig`]), the buttons are its controls, the inspector shows the frame that belongs to the
//! selected block. What the game's script paints into the frame (timeline, lists, key values) is drawn here.

use egui::{Color32, Pos2, Rect, Sense, Vec2};
use glam::Vec3;
use tmf_gbx::mediatracker::{Block, Interpolation, SoundChunk};
use tmf_media::edit::{self, BlockKind};
use tmf_menu::archive::Value;
use tmf_menu::scene;

use crate::chooser;
use crate::filedlg::{self, FileDialog};
use crate::film::Order;
use crate::orig::{self, Map, OrigUi, Panel};
use crate::{mt_timeline, mt_triangles};
use crate::replay::{Leave, NOT_SAVED, ReplayMode, paint_overlays};
use crate::video::{Outcome, VideoDialog};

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
pub(crate) const VALUE_INK: [f32; 4] = [235.0 / 255.0, 182.0 / 255.0, 33.0 / 255.0, 1.0];
/// The same for values chosen from a list (references 02 and 16: target, anchor, interpolation, near or far).
pub(crate) const CHOICE_INK: [f32; 4] = [24.0 / 255.0, 106.0 / 255.0, 234.0 / 255.0, 1.0];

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
const KEY_FIELDS: [(&str, f32); 65] = [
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
    ("EntryPosXImage", 1.0),
    ("EntryPosYImage", 1.0),
    ("EntryDepthImage", 1.0),
    ("EntryRotImage", 57.29578),
    ("EntryScaleXImage", 1.0),
    ("EntryScaleYImage", 1.0),
    ("SliderOpacityImage", 1.0),
    ("SliderBlendZ", 1.0),
    ("SliderInverseRGB", 1.0),
    ("SliderHue", 1.0),
    ("SliderSaturation", 1.0),
    ("SliderBrightness", 1.0),
    ("SliderContrast", 1.0),
    ("SliderModulateR", 1.0),
    ("SliderModulateG", 1.0),
    ("SliderModulateB", 1.0),
];

fn buttons(it: &tmf_menu::model::Item, out: &mut std::collections::HashSet<String>) {
    if tmf_menu::classes::is_kind_of(it.class, tmf_menu::classes::CCONTROL_BUTTON) {
        out.extend(it.id.clone());
    }
    it.children.iter().for_each(|c| buttons(c, out));
}

/// Values at the two ends of a slider (parameter table of `CGameCtnMediaTracker`, analysis of the original executable on).
fn slider_range(id: &str) -> (f32, f32) {
    match id {
        "SliderSaturation" => (-1.0, 1.0),
        "SliderBrightness" => (-0.5, 0.5),
        "SliderContrast" => (-0.6, 0.6),
        "SliderModulateR" | "SliderModulateG" | "SliderModulateB" => (0.2, 1.0),
        _ => (0.0, 1.0),
    }
}

/// Fields of the block itself, open without a chosen key; the rest belongs to the key (`FrameKey`), read-only without one.
const BLOCK_FIELDS: [&str; 7] =
    ["EntryTrackName", "EntryBlockStart", "EntryBlockEnd", "EntryTrackText", "EntryTrackImage", "EntryCameraGameCur", "EntryStartOffset"];

/// Text size of the track list in row heights, fitted to reference 01.
const LIST_TEXT: f32 = 0.9;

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

/// The value of key `ki` of `b` behind control `id`; `far`: the colour block shows its background settings.
fn slot<'a>(b: &'a mut Block, ki: usize, id: &str, far: bool) -> Option<&'a mut f32> {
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
                "SliderFxIntensity" => return Some(&mut k.intensity),
                "EntryZ" => return Some(if far { &mut k.far_distance } else { &mut k.distance }),
                "SliderBlendZ" => return far.then_some(&mut k.blend_z),
                _ => {}
            }
            let c = if far { &mut k.far } else { &mut k.near };
            match id {
                "SliderInverseRGB" => Some(&mut c.inverse),
                "SliderHue" => Some(&mut c.hue),
                "SliderSaturation" => Some(&mut c.saturation),
                "SliderBrightness" => Some(&mut c.brightness),
                "SliderContrast" => Some(&mut c.contrast),
                "SliderModulateR" => Some(&mut c.rgb[0]),
                "SliderModulateG" => Some(&mut c.rgb[1]),
                "SliderModulateB" => Some(&mut c.rgb[2]),
                _ => None,
            }
        }
        Block::Sound(s) => {
            let keys = s.chunks.iter_mut().rev().find_map(|c| match c {
                SoundChunk::V0 { keys, .. } | SoundChunk::File { keys, .. } => Some(keys),
                _ => None,
            })?;
            (id == "SliderVolume").then(|| keys.get_mut(ki).map(|k| &mut k.volume)).flatten()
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

/// What an open yes/no question is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ask {
    Remove(Removal),
    /// Writing over an existing file ([`MtScreen::replace`]).
    Replace,
    /// Leaving with a film that is not saved ([`Leave::Asked`]).
    Leave,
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
    track_was_chosen: bool,
    ask: Option<Removal>,
    confirm: Option<(Ask, Panel, Map)>,
    /// A track was chosen (the original starts without one: no track info, no block buttons; reference 01).
    track_chosen: bool,
    /// The cameras' `FrameAdvanced` is shown.
    advanced: bool,
    /// An open `FrameMessage` (`ReplayMode::notice`).
    message: Option<(Panel, Map)>,
    tri: mt_triangles::View,
    /// The colour block shows its background settings (`EnumZMode`).
    far: bool,
    /// Cursors of the colour chooser of a text or fade block.
    colour: (Option<(usize, usize)>, chooser::Hsv),
    /// The pointer is over the 3D view.
    over_view: bool,
    named: bool,
    files: Option<FileDialog>,
    /// A dialog to open, and a file that exists and may be replaced on "Yes".
    want_files: Option<filedlg::Kind>,
    replace: Option<(filedlg::Kind, std::path::PathBuf)>,
    want_video: bool,
    video: VideoDialog,
    /// `FrameWaitMessage` while a video is made.
    wait: Option<Panel>,
}

/// Where the questions, messages and the wait message stand: a 4:3 box over the screen.
fn box_map(screen: Rect) -> Map {
    let h = screen.height() * 0.80;
    Map::stretched(Rect::from_center_size(screen.center(), Vec2::new(h * 4.0 / 3.0, h)))
}

/// Shows an enum of the frame with the text of `msgid`.
fn choice(rt: &mut scene::Runtime, tr: &scene::Catalog, id: &str, msgid: &str) {
    let k = format!("/{id}");
    rt.texts.insert(k.clone(), tr.tr(msgid).to_string());
    rt.literal.insert(k.clone());
    rt.clickable.insert(k.clone());
    rt.editable.insert(k.clone());
    rt.colors.insert(k, CHOICE_INK);
}

/// Track name as shown: Nadeo's tracks hold msgids.
fn shown_name(tr: &scene::Catalog, name: &str) -> String {
    if name.starts_with('|') { tr.tr(name).to_string() } else { name.to_string() }
}

/// Block colour and the frame with its chooser.
fn colour_of(b: &mut Block) -> Option<(&'static str, &mut [f32; 3])> {
    match b {
        Block::Text { color, .. } => Some(("FrameBlockText", color)),
        Block::Fade { color, .. } => Some(("FrameBlockTransitionFade", color)),
        _ => None,
    }
}

/// The controls of the background settings store no box; the original sizes them at run time. They take the box of the
/// same control of the foreground settings. Draft: no reference image shows them.
fn far_boxes(root: &mut tmf_menu::model::Item) {
    let boxes: Vec<(String, Value)> = {
        let mut all = Vec::new();
        if let Some(near) = root.find("FrameBlockFxColorsNearZ") {
            near.walk(&mut all);
        }
        all.into_iter().filter_map(|it| Some((it.id.clone()?, it.field("box")?.clone()))).collect()
    };
    let Some(far) = root.find_mut("FrameBlockFxColorsFarZ") else { return };
    for it in &mut far.children {
        let like = match it.id.as_deref() {
            Some("SliderBlendZ") => "SliderHue",
            Some("LabelBlendZ") => "LabelHue",
            Some(id) => id,
            None => continue,
        };
        if let Some((_, b)) = boxes.iter().find(|(id, _)| id == like) {
            it.set_field("box", b.clone());
        }
    }
}

impl MtScreen {
    pub fn load(orig: &mut OrigUi) -> Result<MtScreen, String> {
        let root = orig.media_tracker.clone().ok_or("MediaTracker frame missing")?;
        let mut rt = scene::Runtime::default();
        orig::icon_defaults(&mut orig.set, &root, &mut rt);
        let mut panel = Panel::new(root, rt);
        far_boxes(&mut panel.root);
        Ok(MtScreen {
            panel,
            edit: None,
            menu: None,
            menu_panel: None,
            menu_pick: None,
            live: Vec::new(),
            tl: mt_timeline::View::default(),
            track_was_chosen: false,
            ask: None,
            confirm: None,
            track_chosen: false,
            advanced: false,
            message: None,
            tri: mt_triangles::View::default(),
            far: false,
            colour: Default::default(),
            over_view: false,
            named: false,
            files: None,
            want_files: None,
            replace: None,
            want_video: false,
            video: VideoDialog::default(),
            wait: None,
        })
    }

    fn rect_in(&self, map: &Map, frame: &str, id: &str) -> Option<Rect> {
        let it = self.panel.root.find(frame)?.find(id)?;
        let (c, half) = scene::geometry(it)?;
        Some(map.menu_rect([c[0] - half[0], c[1] - half[1], c[0] + half[0], c[1] + half[1]]))
    }

    /// The key of the chosen 2D triangle block that its editor changes; the original needs a chosen key.
    fn triangle_key(&self, rm: &ReplayMode) -> Option<mt_triangles::At> {
        let at = self.tl.key.filter(|(t, b, _)| Some((*t, *b)) == rm.selected)?;
        matches!(rm.clip.tracks.get(at.0)?.blocks.get(at.1)?, Block::Triangles2D(_)).then_some(at)
    }

    /// Runtime values of this frame of the screen: visible inspector, key values, tooltip, pressed toggles, and the
    /// controls the original hides or disables.
    fn sync(&mut self, rm: &mut ReplayMode, tr: &tmf_menu::scene::Catalog) {
        if !std::mem::replace(&mut self.named, true) {
            rm.name_tracks(|id| tr.tr(id).to_string());
        }
        if rm.selected.is_some() {
            self.track_chosen = true;
        }
        if rm.selected.is_none() || self.tl.key.is_some_and(|(t, b, _)| Some((t, b)) != rm.selected) {
            self.tl.key = None;
        }
        self.tri.follow(rm.selected);
        let tri_key = self.triangle_key(rm);
        // analysis of the original executable: the chosen key, else the values in force at the cursor.
        let t = rm.t;
        let ghost_node = |rm: &ReplayMode, sel: (usize, usize)| match rm.clip.tracks.get(sel.0)?.blocks.get(sel.1)? {
            Block::Ghost { ghost_node, .. } => Some(*ghost_node),
            _ => None,
        };
        let ghost = rm.selected.and_then(|s| ghost_node(rm, s)).and_then(|n| rm.ghost_info(n));
        let rt = &mut self.panel.runtime;
        rt.hidden.clear();
        rt.texts.clear();
        rt.sliders.clear();
        rt.selected.clear();
        rt.disabled.clear();
        rt.colors.clear();
        rt.literal.clear();
        rt.clickable.clear();
        rt.coded.clear();
        rt.editable.clear();
        for id in HIDDEN_IN_REPLAY {
            rt.hidden.insert(id.into());
        }
        let mut active = vec!["FrameClipInfo"];
        self.live.clear();
        let mut keep_playing = false;
        // Pager of the track list (reference 01, 28 and 29).
        let pages = rm.clip.tracks.len().div_ceil(mt_timeline::ROWS).max(1);
        let page = (self.tl.first / mt_timeline::ROWS).min(pages - 1);
        self.tl.first = page * mt_timeline::ROWS;
        rt.texts.insert("/ListLabelPage".into(), format!("{}/{pages}", page + 1));
        rt.literal.insert("/ListLabelPage".into());
        for (id, dead) in [("ListButtonPrev", page == 0), ("ListButtonNext", page + 1 >= pages)] {
            if dead {
                rt.disabled.insert(id.into());
            }
        }
        let tracks = rm.clip.tracks.len();
        let track = if self.track_chosen && rm.track_sel < tracks { Some(rm.track_sel) } else { None };
        if let Some(t) = track.and_then(|i| rm.clip.tracks.get(i)) {
            active.push("FrameTrackInfo");
            keep_playing = t.keep_playing;
            rt.texts.insert("/EntryTrackName".into(), shown_name(tr, &t.name));
            rt.literal.insert("/EntryTrackName".into());
        }
        let (mut keys, mut keyed) = (0, true);
        if let Some((ti, bi)) = rm.selected
            && let Some(b) = rm.clip.tracks.get_mut(ti).and_then(|t| t.blocks.get_mut(bi))
        {
            active.push("FrameBlockInfo");
            let (a, z) = b.range();
            rt.texts.insert("/EntryBlockStart".into(), fmt_clock(a));
            rt.texts.insert("/EntryBlockEnd".into(), fmt_clock(z));
            keys = tmf_media::overview::key_count(b);
            keyed = !matches!(b, Block::CameraGame { .. } | Block::Trails { .. } | Block::FxBlurMotion { .. } | Block::Ghost { .. });
            let frame = frame_of(b);
            let (mut now, ki) = match self.tl.key {
                Some((_, _, k)) => (b.clone(), k),
                None => (edit::at(b, t.clamp(a, z.max(a))).unwrap_or_else(|| b.clone()), 0),
            };
            let b = &mut now;
            if !frame.is_empty() {
                active.push(frame);
                for (id, scale) in KEY_FIELDS {
                    if let Some(v) = slot(b, ki, id, self.far) {
                        let frame = match (&frame, id) {
                            (&"FrameBlockFxColors", "SliderFxIntensity") => frame,
                            (&"FrameBlockFxColors", _) if self.far => "FrameBlockFxColorsFarZ",
                            (&"FrameBlockFxColors", _) => "FrameBlockFxColorsNearZ",
                            _ => frame,
                        };
                        if id.starts_with("Slider") {
                            let (lo, hi) = slider_range(id);
                            rt.sliders.insert(format!("/{id}"), ((*v - lo) / (hi - lo)).clamp(0.0, 1.0));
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
                    if let Some(k) = keys.get(ki) {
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
                            rt.colors.insert(format!("/{id}"), CHOICE_INK);
                            rt.texts.insert(format!("/{id}"), v);
                        }
                        choice(rt, tr, &format!("EnumInterpolation{sfx}"), interp);
                        if k.anchor_vis {
                            rt.selected.insert(format!("ButtonAnchorVisible{sfx}"));
                        }
                        if k.anchor_rot {
                            rt.selected.insert(format!("ButtonUseAnchorOrientation{sfx}"));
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
                    // The place of a sound is not read from files yet; a new one stands at 0 (reference 22).
                    rt.texts.extend(TRIANGLE_POS.map(|id| (format!("/{id}"), "0".to_string())));
                    for id in TRIANGLE_POS.into_iter().chain(["EntryPlayCount"]) {
                        rt.colors.insert(format!("/{id}"), VALUE_INK);
                        rt.editable.insert(format!("/{id}"));
                    }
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
                        && let Some(p) = self.tri.position(t, ki)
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
                    let (hide, mode) = if self.far { ("FrameBlockFxColorsNearZ", "|FxColors|Far") } else { ("FrameBlockFxColorsFarZ", "|FxColors|Near") };
                    rt.hidden.insert(hide.into());
                    choice(rt, tr, "EnumZMode", mode);
                }
                Block::Ghost { offset, .. } => {
                    rt.texts.insert("/EntryStartOffset".into(), fmt_num(*offset));
                    self.live.push((frame.into(), "EntryStartOffset".into()));
                    if let Some(g) = &ghost {
                        rt.texts.insert("/EntryGhostName".into(), g.name.clone());
                        rt.coded.insert("/EntryGhostName".into());
                        rt.texts.insert("/EntryGhostSkin".into(), g.skin.clone());
                        rt.texts.insert("/EntryGhostRaceTime".into(), g.time.map_or_else(String::new, fmt_clock));
                        for id in ["EntryGhostName", "EntryGhostSkin", "EntryGhostRaceTime"] {
                            rt.literal.insert(format!("/{id}"));
                            rt.colors.insert(format!("/{id}"), VALUE_INK);
                        }
                    }
                }
                Block::FxBlurDepth { keys } => {
                    // The focus distance is hidden unless forced (ref. 14).
                    if keys.get(ki).is_some_and(|k| k.force_focus) {
                        rt.selected.insert("ButtonForceZ".into());
                    } else {
                        rt.hidden.extend(["LabelFocusZ".to_string(), "EntryFocusZ".to_string()]);
                    }
                }
                _ => {}
            }
            // analysis of the original executable: without a chosen key the block's frame is read only (reference 02).
            if self.tl.key.is_none()
                && let Some(f) = self.panel.root.find(frame)
            {
                buttons(f, &mut rt.disabled);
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
        // References 01, 03, 02/11: block buttons with a chosen track, key buttons with a chosen block that has keys (not
        // on 13, trails); insert key
        // only without a chosen key, remove key only with one; remove all keys is dim on
        // every reference (blocks of two keys).
        if track.is_none() {
            rt.hidden.insert("FrameBlockOps".into());
        }
        if rm.selected.is_none() || !keyed {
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
            rt.editable.insert(k.clone());
            rt.colors.insert(k, VALUE_INK);
        }
        // The clip's own button only shows whether a track keeps playing (analysis of the original executable).
        if keep_playing {
            rt.selected.insert("FrameTrackInfo>ButtonKeepPlaying".into());
        }
        if rm.clip.tracks.iter().any(|t| t.keep_playing) {
            rt.selected.insert("FrameClipInfo>ButtonKeepPlaying".into());
        }
        // From the first chosen track on the clip's light is the disabled one, also with none chosen (references 01, 08, 28).
        self.track_was_chosen |= self.track_chosen;
        if self.track_was_chosen {
            rt.disabled.insert("FrameClipInfo>ButtonKeepPlaying".into());
        }
        // analysis of the original executable: dead without a clip.
        if rm.clip.tracks.is_empty() {
            rt.disabled.extend(["ButtonShootVideo", "ButtonShootScreen", "ButtonDisplayPlayerNames"].map(String::from));
        }
        if rm.show_names {
            rt.selected.insert("ButtonDisplayPlayerNames".into());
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
        let rt = &mut self.panel.runtime;
        rt.texts.insert("/ToolTip".into(), tip.unwrap_or_default());
        if tri_key.is_some() && self.over_view {
            rt.texts.insert("/ToolTip".into(), tr.tr(self.tri.tip()).to_string());
            rt.literal.insert("/ToolTip".into());
            rt.coded.insert("/ToolTip".into());
        }
    }

    fn activate(&mut self, id: &str, rm: &mut ReplayMode, map: Map, at: Pos2) {
        match id {
            "ButtonExit" => rm.want_quit = true,
            "ButtonSave" => self.want_files = Some(filedlg::Kind::SaveReplay),
            "ButtonExportClip" => self.want_files = Some(filedlg::Kind::ExportClip),
            "ButtonImportClip" => self.want_files = Some(filedlg::Kind::ImportClip),
            "ListButtonPrev" => self.tl.first = self.tl.first.saturating_sub(mt_timeline::ROWS),
            // `sync` keeps it on the last page.
            "ListButtonNext" => self.tl.first += mt_timeline::ROWS,
            "EnumZMode" => self.far ^= true,
            id if id.starts_with("EnumInterpolation") || id.starts_with("ButtonAnchorVisible") || id.starts_with("ButtonUseAnchorOrientation") => {
                let Some((ti, bi, ki)) = self.tl.key.filter(|(t, b, _)| Some((*t, *b)) == rm.selected) else { return };
                rm.checkpoint();
                if let Some(Block::CameraCustom { keys } | Block::CameraPath { keys }) = rm.clip.tracks.get_mut(ti).and_then(|t| t.blocks.get_mut(bi))
                    && let Some(k) = keys.get_mut(ki)
                {
                    if id.starts_with("EnumInterpolation") {
                        k.interpolation = match k.interpolation {
                            Interpolation::None => Interpolation::Hermite,
                            Interpolation::Hermite => Interpolation::Linear,
                            Interpolation::Linear => Interpolation::FixedTangent,
                            _ => Interpolation::None,
                        };
                    } else if id.starts_with("ButtonAnchorVisible") {
                        k.anchor_vis ^= true;
                    } else {
                        k.anchor_rot ^= true;
                    }
                }
            }
            "ButtonPreview" => rm.start_preview(),
            "ButtonImportGhosts" => self.want_files = Some(filedlg::Kind::ImportGhosts),
            "ButtonShootVideo" => self.want_video = true,
            "ButtonShootScreen" => rm.order = Some(Order::Picture),
            "ButtonDisplayPlayerNames" => rm.show_names ^= true,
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
                if let Some((ti, bi, ki)) = self.tl.key {
                    rm.checkpoint();
                    if let Some(Block::FxBlurDepth { keys }) = rm.clip.tracks.get_mut(ti).and_then(|t| t.blocks.get_mut(bi))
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
                    if let Some((bi, ki)) = rm.insert_key(tr) {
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
                let own = self.rect_in(&map, "FrameTrackInfo", id).is_some_and(|r| r.contains(at));
                if own && self.track_chosen && rm.clip.tracks.get(ti).is_some() {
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
        if let Some(panel) = &self.wait {
            return panel.rect_of(&box_map(map.menu_rect([-1.0, -0.75, 1.0, 0.75])), id).map(|r| r.center());
        }
        if self.video.is_open() {
            return self.video.center_of(map, id);
        }
        if let Some(d) = &self.files {
            return d.center_of(id);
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
        let leaves = rm.leave == Leave::Asked && !matches!(self.confirm, Some((Ask::Leave, ..)));
        if leaves {
            // It comes before whatever is open.
            (self.menu, self.menu_panel, self.edit, self.ask, self.replace, self.confirm) = (None, None, None, None, None, None);
            self.video.close();
            match tmf_menu::screens::ask_yes_no(&orig.set, "Do you want to save your modifications ?") {
                Some(s) => self.confirm = Some((Ask::Leave, Panel::new(s.root, s.runtime), box_map(screen))),
                None => rm.leave = Leave::Now,
            }
        }
        let question = match (self.ask.take(), &self.replace) {
            (Some(what), _) => Some((Ask::Remove(what), what.question().to_string())),
            (None, Some((_, path))) if self.confirm.is_none() => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                Some((Ask::Replace, orig.set.assets.catalog.tr("The file '$<%1$>'\nalready exists. Overwrite it ?").replace("$<%1$>", &name)))
            }
            _ => None,
        };
        if let Some((what, text)) = question
            && let Some(s) = tmf_menu::screens::ask_yes_no(&orig.set, &text)
        {
            self.confirm = Some((what, Panel::new(s.root, s.runtime), box_map(screen)));
        }
        let Some((what, panel, map)) = self.confirm.as_mut() else { return };
        panels.push(screen);
        let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("mt-confirm")));
        painter.rect_filled(screen, 0.0, Color32::from_black_alpha(110));
        panel.paint(orig, &painter, map);
        let (pos, down, up, esc) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed(), i.pointer.primary_released(), i.key_pressed(egui::Key::Escape)));
        // The key that asked for it is no answer.
        let esc = (esc | std::mem::take(&mut rm.escape)) && !leaves;
        let hit = pos.and_then(|p| panel.pointer(map, p, down, up));
        let what = *what;
        match hit.as_deref() {
            Some("ButtonYes") => {
                self.confirm = None;
                match what {
                    Ask::Remove(r) => Self::remove(r, rm),
                    Ask::Replace => {
                        if let Some((kind, path)) = self.replace.take() {
                            Self::take_file(kind, &path, rm);
                            self.files = None;
                        }
                    }
                    Ask::Leave => {
                        rm.leave = Leave::Saving;
                        self.want_files = Some(filedlg::Kind::SaveReplay);
                    }
                }
            }
            Some("ButtonNo") => {
                (self.confirm, self.replace) = (None, None);
                if what == Ask::Leave {
                    rm.leave = Leave::Now;
                }
            }
            _ if esc => {
                (self.confirm, self.replace) = (None, None);
                if what == Ask::Leave {
                    rm.leave = Leave::Stay;
                }
            }
            _ => {}
        }
    }

    /// `FrameMessage` with "Ok" for the messages of the original (`ReplayMode::notice`), drawn like the questions.
    fn message_ui(&mut self, orig: &mut OrigUi, ui: &mut egui::Ui, rm: &mut ReplayMode, panels: &mut Vec<Rect>) {
        let screen = ui.max_rect();
        let text = match rm.captured.take() {
            Some(file) => Some(tmf_menu::screens::tr_args(&orig.set, "Video captured to\n'%1'", &[&file])),
            None => rm.notice.take().map(String::from),
        };
        if let Some(text) = text
            && let Some(s) = tmf_menu::screens::message(&orig.set, &text)
        {
            self.message = Some((Panel::new(s.root, s.runtime), box_map(screen)));
        }
        // A question comes first.
        let Some((panel, map)) = self.message.as_mut().filter(|_| self.confirm.is_none()) else { return };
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

    fn video_ui(&mut self, orig: &mut OrigUi, ui: &egui::Ui, rm: &mut ReplayMode, panels: &mut Vec<Rect>) {
        if std::mem::take(&mut self.want_video) {
            self.video.open(&orig.set);
        }
        if !self.video.is_open() {
            return;
        }
        if let Outcome::Shoot(params, prefs) = self.video.ui(orig, ui, std::mem::take(&mut rm.escape), panels) {
            rm.order = Some(Order::Video(params, prefs));
        }
    }

    /// While a video is made: the wait message with the progress, as over the replay menu.
    pub fn wait_ui(&mut self, orig: &mut OrigUi, ui: &egui::Ui, rm: &mut ReplayMode, panels: &mut Vec<Rect>) {
        let screen = ui.max_rect();
        panels.push(screen);
        if self.wait.is_none() {
            let s = tmf_menu::screens::wait_message(None, &orig.set, "Shoot the video to an avi file:", Some(0.0), true);
            self.wait = s.map(|s| Panel::new(s.root, s.runtime));
        }
        let Some(panel) = self.wait.as_mut() else { return };
        panel.runtime.sliders.insert("/Progress".into(), rm.filming.unwrap_or(0.0).clamp(0.0, 1.0));
        let map = box_map(screen);
        panel.paint(orig, ui.painter(), &map);
        let (pos, down, up) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed(), i.pointer.primary_released()));
        if pos.and_then(|p| panel.pointer(&map, p, down, up)).as_deref() == Some("ButtonAbort") {
            rm.order = Some(Order::Abort);
        }
    }

    /// Names over the cars, laid out for the 3D view (references 01, 02, 05, 10).
    fn tags(orig: &mut OrigUi, ui: &egui::Ui, rm: &ReplayMode, view: Rect) {
        let Some(eye) = rm.eye.as_ref().filter(|_| rm.show_names) else { return };
        let ppp = ui.ctx().pixels_per_point();
        let (w, h) = ((view.width() * ppp).round().max(1.0), (view.height() * ppp).round().max(1.0));
        let mut tags = Vec::new();
        for (pos, name, avatar) in rm.named_cars() {
            let Some((anchor, alpha, up)) = crate::tags::place(pos + Vec3::Y, &eye.proj, &eye.view, eye.position, (w, h)) else { continue };
            let text = if rm.neutral_names { "Ghost".into() } else { crate::replay::strip_codes(name) };
            tags.push(scene::NameTag { anchor, alpha, up, text, icon: orig.avatar(avatar) });
        }
        let quads = scene::draw_name_tags(&orig.set.assets, &tags, w as u32, h as u32);
        let list = tmf_menu::draw::DrawList { quads, ..Default::default() };
        let map = Map { origin: view.min, sx: view.width() / w, sy: view.height() / h };
        orig.paint(&ui.painter().with_clip_rect(view), &list, &map);
    }

    /// Scripts: picks entry `i` of the open block menu next frame.
    pub fn pick_block(&mut self, i: usize) {
        self.menu_pick = Some(i);
    }

    pub fn commit(&mut self, rm: &mut ReplayMode, id: &str, text: &str) {
        if self.video.set_entry(id, text) {
            return;
        }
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
        let Some((ti, bi)) = rm.selected else { return };
        let t = rm.t;
        if id == "EntryBlockStart" || id == "EntryBlockEnd" {
            let Some(v) = parse_time(text) else { return };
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
        let Some(v) = num else { return };
        if id == "EntryStartOffset" {
            rm.checkpoint();
            if let Some(Block::Ghost { offset, .. }) = rm.clip.tracks.get_mut(ti).and_then(|x| x.blocks.get_mut(bi)) {
                *offset = v;
            }
            return;
        }
        // The parameter's range (analysis of the original executable).
        let v = if id.starts_with("EntryFov") { v.clamp(1.0, 175.0) } else { v };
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
            if let Some(slot) = slot(b, ki, id, self.far) {
                *slot = v / scale;
            }
        }
    }

    /// Draws the whole screen. `view` receives the rectangle of the 3D view (points), `panels` the rectangles
    /// that swallow pointer input.
    pub fn ui(&mut self, orig: &mut OrigUi, ui: &mut egui::Ui, rm: &mut ReplayMode, view: &mut Option<Rect>, panels: &mut Vec<Rect>) {
        self.wait = None;
        let screen = ui.max_rect();
        let map = Map::stretched(screen);
        self.sync(rm, &orig.set.assets.catalog);
        let vr = self.panel.rect_of(&map, "QuadDrawRect").map(|r| r.intersect(screen));
        *view = vr;
        // The scene is only to be seen inside the view; the frame's own windows are partly translucent.
        if let Some(v) = vr {
            // Black: with it the windows' ground comes out as on the references (25, 24, 25).
            let c = Color32::BLACK;
            let p = ui.painter();
            p.rect_filled(Rect::from_min_max(screen.min, Pos2::new(screen.max.x, v.min.y)), 0.0, c);
            p.rect_filled(Rect::from_min_max(Pos2::new(screen.min.x, v.max.y), screen.max), 0.0, c);
            p.rect_filled(Rect::from_min_max(Pos2::new(screen.min.x, v.min.y), Pos2::new(v.min.x, v.max.y)), 0.0, c);
            p.rect_filled(Rect::from_min_max(Pos2::new(v.max.x, v.min.y), Pos2::new(screen.max.x, v.max.y)), 0.0, c);
            Self::tags(orig, ui, rm, v);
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
        self.block_colour(ui, rm, &map);

        let (pos, down, up) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed(), i.pointer.primary_released()));
        if let Some(p) = pos
            && self.edit.is_none()
            && self.menu.is_none()
            && self.confirm.is_none()
            && self.message.is_none()
            && self.files.is_none()
            && !self.video.is_open()
            && !vr.is_some_and(|v| v.contains(p))
            && let Some(id) = self.panel.pointer(&map, p, down, up)
        {
            self.activate(&id, rm, map, p);
        }

        self.over_view = pos.is_some_and(|p| vr.is_some_and(|v| v.contains(p))) && !self.covered();
        self.timeline(ui, rm, &map);
        self.lists(orig, ui, rm, &map);
        self.fields(ui, rm, &map);
        self.block_menu(orig, ui, rm, panels);
        self.entry_editor(ui, rm);
        self.file_ui(orig, ui, rm, panels);
        self.video_ui(orig, ui, rm, panels);
        self.confirm_ui(orig, ui, rm, panels);
        self.message_ui(orig, ui, rm, panels);
        // The dialog was closed without a file, or the file could not be written.
        if rm.leave == Leave::Saving && self.files.is_none() && self.want_files.is_none() {
            rm.leave = Leave::Stay;
        }
        rm.escape = false;
        rm.modal = self.covered() || self.edit.is_some();
        rm.takes_keys = self.video.is_open();
    }

    /// A popup, question, message or file dialog is open.
    fn covered(&self) -> bool {
        self.menu.is_some() || self.ask.is_some() || self.confirm.is_some() || self.message.is_some() || self.files.is_some() || self.want_files.is_some() || self.want_video || self.video.is_open()
    }

    /// Colour of the chosen text or fade block (analysis of the original executable): one for the whole block, so it needs no
    /// chosen key.
    fn block_colour(&mut self, ui: &mut egui::Ui, rm: &mut ReplayMode, map: &Map) {
        let Some(sel) = rm.selected else { return };
        let Some((frame, c)) = rm.clip.tracks.get_mut(sel.0).and_then(|t| t.blocks.get_mut(sel.1)).and_then(colour_of) else { return };
        let Some(parts) = chooser::parts(&self.panel, map, frame) else { return };
        let c = chooser::to_bytes(&c[..]);
        let mut at = if self.colour.0 == Some(sel) { chooser::follow(self.colour.1, c) } else { crate::painter::to_hsv(c) };
        let done = chooser::ui(ui, parts, &mut at, "mt-block-colour", !self.covered() && self.edit.is_none());
        self.colour = (Some(sel), at);
        if done.begins {
            rm.checkpoint();
        }
        if done.changed
            && let Some((_, c)) = rm.clip.tracks.get_mut(sel.0).and_then(|t| t.blocks.get_mut(sel.1)).and_then(colour_of)
        {
            *c = chooser::to_floats(crate::painter::hsv(at.0, at.1, at.2));
        }
    }

    fn file_ui(&mut self, orig: &mut OrigUi, ui: &mut egui::Ui, rm: &mut ReplayMode, panels: &mut Vec<Rect>) {
        if let Some(kind) = self.want_files.take() {
            let place = match kind {
                filedlg::Kind::SaveReplay | filedlg::Kind::ImportGhosts => tmf_paths::own_replays_dir().map(|d| (d, "Replays\\")),
                _ => crate::state::tracks_dir().map(|d| (d, "")),
            };
            let Some((root, label)) = place else { return };
            std::fs::create_dir_all(&root).ok();
            // The original proposes the replay's own file (reference 25); one from elsewhere goes into our folder.
            let from = rm.source.parent().filter(|p| kind == filedlg::Kind::SaveReplay && p.starts_with(&root));
            let dir = from.map_or(root.clone(), std::path::Path::to_path_buf);
            let name = match kind {
                filedlg::Kind::SaveReplay => {
                    let n = rm.source.file_name().unwrap_or_default().to_string_lossy();
                    filedlg::stem(&n, filedlg::REPLAY).unwrap_or(&n).to_string()
                }
                filedlg::Kind::ExportClip => orig.set.assets.catalog.tr("Clip").to_string(),
                filedlg::Kind::ImportClip | filedlg::Kind::ImportGhosts => String::new(),
            };
            self.files = FileDialog::open(orig, ui.max_rect(), kind, (root, label), dir, &name);
            let tries = if kind == filedlg::Kind::ImportGhosts { rm.tries().len() } else { 0 };
            if tries > 0 {
                let row = format!("{} ({tries})", orig.set.assets.catalog.tr("All attempts"));
                self.files = self.files.take().map(|d| d.with_all(orig, row));
            }
        }
        let asking = self.confirm.is_some() || self.message.is_some();
        let Some(d) = self.files.as_mut() else { return };
        panels.push(ui.max_rect());
        let escape = !asking && (ui.input(|i| i.key_pressed(egui::Key::Escape)) || std::mem::take(&mut rm.escape));
        if asking {
            d.draw(orig, ui);
            return;
        }
        match d.ui(orig, ui, escape) {
            filedlg::Outcome::Open => {}
            filedlg::Outcome::Cancel => self.files = None,
            filedlg::Outcome::All => {
                rm.import_tries();
                self.files = None;
            }
            filedlg::Outcome::Take(path) if !d.kind.opens() && path.exists() => self.replace = Some((d.kind, path)),
            filedlg::Outcome::Take(path) => {
                Self::take_file(d.kind, &path, rm);
                self.files = None;
            }
        }
    }

    fn take_file(kind: filedlg::Kind, path: &std::path::Path, rm: &mut ReplayMode) {
        let done = match kind {
            filedlg::Kind::SaveReplay => rm.save_to(path).map_err(|e| (e, Some(NOT_SAVED))),
            filedlg::Kind::ExportClip => rm.export_clip(path).map_err(|e| (e, Some("Could not export clip"))),
            filedlg::Kind::ImportClip => rm.import_clip(path).map_err(|e| (e, Some("Could not import clip"))),
            filedlg::Kind::ImportGhosts => rm.import_ghosts(path).map_err(|e| (e, Some("Could not import replay tracks"))),
        };
        if let Err((e, notice)) = done {
            eprintln!("{e}");
            rm.status = e;
            rm.notice = notice;
        } else if kind == filedlg::Kind::SaveReplay && rm.leave == Leave::Saving {
            rm.leave = Leave::Now;
        }
    }

    /// Scripts: the file name in the open dialog.
    pub fn name_file(&mut self, orig: &OrigUi, name: &str) -> bool {
        self.files.as_mut().map(|d| d.set_name(orig, name)).is_some()
    }

    fn triangles(&mut self, ui: &mut egui::Ui, rm: &mut ReplayMode, at: mt_triangles::At, view: Rect, map: &Map) {
        if self.covered() || self.edit.is_some() || rm.playing {
            return;
        }
        self.tri.view_ui(ui, rm, at, view);
        if let Some(parts) = chooser::parts(&self.panel, map, mt_triangles::FRAME) {
            self.tri.chooser_ui(ui, rm, at, parts);
        }
        if let Some(r) = self.rect_in(map, mt_triangles::FRAME, "SliderOpacity") {
            self.tri.opacity_ui(ui, rm, at, r);
        }
    }

    fn timeline(&mut self, ui: &mut egui::Ui, rm: &mut ReplayMode, map: &Map) {
        let Some(r) = self.panel.rect_of(map, "TimeLine2") else { return };
        let r = r.intersect(ui.max_rect());
        let active = !self.covered();
        self.tl.ui(ui, rm, r, active);
    }

    fn lists(&mut self, orig: &mut OrigUi, ui: &mut egui::Ui, rm: &mut ReplayMode, map: &Map) {
        // The clip list is hidden for a replay.
        if let Some(r) = self.rect_in(map, "FrameTrackList", "ListBgQuad") {
            let h = (r.height() / 6.0).clamp(14.0, 26.0);
            let mut pick = None;
            // Row and selection colours and the label ink are measured on the reference (01/03-*.png).
            let first = self.tl.first;
            let covered = self.covered();
            for (i, t) in rm.clip.tracks.iter().enumerate().skip(first).take(mt_timeline::ROWS) {
                let row = Rect::from_min_size(r.min + Vec2::new(0.0, h * (i - first) as f32), Vec2::new(r.width(), h));
                let bg = if self.track_chosen && i == rm.track_sel { Color32::from_rgb(104, 60, 67) } else { Color32::from_rgb(82, 82, 82) };
                ui.painter().rect_filled(row, 0.0, bg);
                // Long names are squeezed into the row (reference 01).
                let name = crate::replay::strip_codes(&shown_name(&orig.set.assets.catalog, &t.name));
                let (at, size, ink) = (row.left_center() + Vec2::new(2.0, 0.0), h * LIST_TEXT, Color32::from_rgb(201, 182, 133));
                let unseen = ui.painter().with_clip_rect(Rect::NOTHING);
                // The list's text is stretched with the menu space, unlike the labels (reference 30: "Kamera-Wackeln").
                let natural = map.sx / map.sy;
                let wide = orig.text(&unseen, &name, at, size, natural, ink, false);
                match wide {
                    Some(w) => {
                        orig.text(ui.painter(), &name, at, size, natural * ((r.width() - 4.0) / w.max(1.0)).min(1.0), ink, false);
                    }
                    None => {
                        ui.painter().with_clip_rect(row).text(at, egui::Align2::LEFT_CENTER, &name, egui::FontId::proportional(h * 0.6), ink);
                    }
                }
                if ui.interact(row, egui::Id::unique(("mt-track", i)), Sense::click()).clicked() && !covered {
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
        let key = self.tl.key.filter(|(t, b, _)| Some((*t, *b)) == rm.selected);
        for (frame, id) in live {
            if key.is_none() && !frame.is_empty() && !BLOCK_FIELDS.contains(&id.as_str()) {
                continue;
            }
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
                    let (lo, hi) = slider_range(&id);
                    let v = lo + (hi - lo) * ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
                    if let Some((ti, bi, ki)) = key
                        && let Some(b) = rm.clip.tracks.get_mut(ti).and_then(|x| x.blocks.get_mut(bi))
                        && let Some(s) = slot(b, ki, &id, self.far)
                    {
                        *s = v;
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
            let mut p = Panel::new(s.root, s.runtime);
            // Reference 08: the first entry has the focus.
            p.state.focus_id("GridContainer#0");
            self.menu_panel = Some(p);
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

    /// Leaving with a film that is not saved asks; only a written file or "No" leads out.
    #[test]
    #[ignore = "needs the game's files and the test replay"]
    fn leaving_with_an_unsaved_film_asks() {
        let packs = tmf_paths::find_packs(None).expect("packs");
        let mut orig = OrigUi::load(&packs, "en").unwrap();
        let mut m = MtScreen::load(&mut orig).unwrap();
        let replay = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/C15-Speed_4869.Replay.Gbx");
        let mut rm = ReplayMode::open(&replay, None).unwrap();
        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 960.0));
        let mut frame = |m: &mut MtScreen, rm: &mut ReplayMode, events: Vec<egui::Event>| {
            let raw = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
            let mut full = ctx.run_ui(raw, |ui| m.ui(&mut orig, ui, rm, &mut None, &mut Vec::new()));
            full.textures_delta.clear();
        };
        let escape = |pressed| egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        let click = |m: &MtScreen, id: &str| {
            let pos = m.center_of(&Map::stretched(screen), id).unwrap();
            let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            [vec![egui::Event::PointerMoved(pos), button(true)], vec![button(false)]]
        };
        let asks = |m: &MtScreen| matches!(m.confirm, Some((Ask::Leave, ..)));

        rm.leave_or_ask(true);
        assert_eq!(rm.leave, Leave::Now, "nothing to lose");
        rm.clear_clip();
        rm.leave_or_ask(false);
        assert_eq!(rm.leave, Leave::Now, "nobody can answer");

        // The key that asked does not answer, the next one does.
        rm.start_preview();
        rm.leave_or_ask(true);
        assert!(!rm.fullscreen, "the question is seen");
        frame(&mut m, &mut rm, vec![escape(true)]);
        assert!(asks(&m) && rm.modal && rm.leave == Leave::Asked);
        frame(&mut m, &mut rm, vec![escape(false)]);
        frame(&mut m, &mut rm, vec![escape(true)]);
        assert!(!asks(&m) && rm.leave == Leave::Stay);
        frame(&mut m, &mut rm, vec![escape(false)]);

        let dir = std::env::temp_dir().join(format!("tmf-replay-leave-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (file, left) in [(dir.join("missing/A.Replay.Gbx"), Leave::Stay), (dir.join("A.Replay.Gbx"), Leave::Now)] {
            rm.leave_or_ask(true);
            frame(&mut m, &mut rm, Vec::new());
            for events in click(&m, "ButtonYes") {
                frame(&mut m, &mut rm, events);
            }
            assert!(!asks(&m) && rm.leave == Leave::Saving);
            assert_eq!(m.want_files.take(), Some(filedlg::Kind::SaveReplay));
            MtScreen::take_file(filedlg::Kind::SaveReplay, &file, &mut rm);
            frame(&mut m, &mut rm, Vec::new());
            assert_eq!((rm.leave, rm.dirty(), m.message.take().is_some()), (left, left == Leave::Stay, left == Leave::Stay));
        }

        rm.undo();
        rm.leave_or_ask(true);
        frame(&mut m, &mut rm, Vec::new());
        for events in click(&m, "ButtonNo") {
            frame(&mut m, &mut rm, events);
        }
        assert!(rm.leave == Leave::Now && rm.dirty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn times_parse() {
        assert_eq!(parse_time("1:02.5"), Some(62.5));
        assert_eq!(parse_time("3,25"), Some(3.25));
        assert_eq!(parse_time("x"), None);
    }

    #[test]
    fn key_fields_reach_their_blocks() {
        let mut b = edit::new_block(BlockKind::Text, 1.0, 2.0);
        assert!(slot(&mut b, 0, "EntryPosX", false).is_some());
        assert!(slot(&mut b, 0, "SliderOpacity", false).is_some());
        assert!(slot(&mut b, 0, "EntryFovCamCustom", false).is_none());
        let mut c = edit::new_block(BlockKind::CameraCustom, 0.0, 1.0);
        assert!(slot(&mut c, 0, "EntryFovCamCustom", false).is_some(), "a new camera block has two keys");
        assert!(slot(&mut c, 5, "EntryPosX", false).is_none());
        // Reference 16: a new colour block has saturation, brightness and contrast in the middle, the rest at an end.
        let mut f = edit::new_block(BlockKind::Colors, 0.0, 1.0);
        for (id, at) in [("SliderInverseRGB", 0.0), ("SliderHue", 0.0), ("SliderSaturation", 0.5), ("SliderBrightness", 0.5), ("SliderContrast", 0.5), ("SliderModulateG", 1.0)] {
            let (lo, hi) = slider_range(id);
            let v = *slot(&mut f, 0, id, false).unwrap();
            assert_eq!((v - lo) / (hi - lo), at, "{id}");
        }
        *slot(&mut f, 0, "SliderHue", true).unwrap() = 0.3;
        assert_eq!(slot(&mut f, 0, "SliderHue", false).copied(), Some(0.0), "foreground and background are separate");
    }
}
