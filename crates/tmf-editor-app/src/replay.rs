//! Replay editor mode: view a replay with its MediaTracker clip, edit the clip (tracks, blocks, camera keys) and
//! save a valid `.Replay.Gbx` into our own data folder. The replay's embedded map is shown by the normal scene
//! code; the car comes from the re-simulated ghost, the camera from the clip (`tmf-media`).
//!
//! Clip time is race time: at clip time `t` the car is where the ghost is at `t` seconds.

use std::path::{Path, PathBuf};

use egui::{Color32, Pos2, Rect, RichText, Sense, Vec2};
use glam::{Quat, Vec3};
use tmf_gbx::mediatracker::{Block, Clip};
use tmf_media::edit::{self, BlockKind};
use tmf_media::{Camera as MediaCamera, CameraState, Context, Frame, Pose};
use tmf_render::Camera;
use tmf_replay::GhostTrack;
use winit::keyboard::KeyCode;

const LABEL_W: f32 = 118.0;
const ROW_H: f32 = 24.0;
const RULER_H: f32 = 20.0;
const EDGE: f32 = 6.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DragMode {
    Move,
    Start,
    End,
}

pub(crate) struct Drag {
    track: usize,
    block: usize,
    mode: DragMode,
    grab_x: f32,
    orig: Block,
}

pub struct ReplayMode {
    pub source: PathBuf,
    pub(crate) bytes: Vec<u8>,
    pub clip: Clip,
    pub(crate) saved: Clip,
    pub(crate) undo: Vec<Clip>,
    pub(crate) redo: Vec<Clip>,
    pub ghost: Option<GhostTrack>,
    #[cfg(feature = "fv")]
    pub(crate) loader: Option<tmf_replay::GhostLoader>,
    pub load_note: String,
    pub t: f32,
    pub playing: bool,
    pub speed: f32,
    /// Look through the clip's camera (else the free editor camera).
    pub preview_camera: bool,
    pub follow_car: bool,
    pub selected: Option<(usize, usize)>,
    pub track_sel: usize,
    pub status: String,
    pub px_per_s: f32,
    pub scroll_s: f32,
    pub(crate) drag: Option<Drag>,
    /// Camera currently shown (set by the app each frame), the source of recorded keys.
    pub shown_camera: Option<CameraState>,
    pub new_kind: usize,
    pub saved_path: Option<PathBuf>,
    pub want_quit: bool,
    pub ghost_framed: bool,
    /// The timeline zoom follows the window until the user zooms.
    pub(crate) auto_fit: bool,
    /// A message of the original (msgid) the MediaTracker shows in `FrameMessage` (the game's message dialog).
    pub notice: Option<&'static str>,
    /// A popup, question or message of the MediaTracker is open: it takes the keys (Escape closes it).
    pub modal: bool,
    /// Escape pressed while `modal`: closes the open popup, question or message.
    pub escape: bool,
    /// "Preview" (`ButPreview`): the clip plays over the whole window without the interface until Escape
    /// (reference copy, MediaTracker shots 26 and 27).
    pub fullscreen: bool,
}

/// Writes the replay's embedded map to our work folder and returns its path (the scene code opens it).
pub fn extract_map(replay: &Path, work_dir: &Path) -> Result<PathBuf, String> {
    let bytes = std::fs::read(replay).map_err(|e| format!("{}: {e}", crate::state::log_path(replay)))?;
    let file = tmf_replay::ReplayFile::parse(&bytes).map_err(|e| format!("{}: {e}", crate::state::log_path(replay)))?;
    if file.embedded_map.is_empty() {
        return Err("the replay carries no map".into());
    }
    std::fs::create_dir_all(work_dir).map_err(|e| e.to_string())?;
    let path = work_dir.join("Replay-Map.Challenge.Gbx");
    std::fs::write(&path, &file.embedded_map).map_err(|e| format!("{}: {e}", crate::state::log_path(&path)))?;
    Ok(path)
}

pub fn empty_clip() -> Clip {
    Clip { name: "Replay clip".into(), tracks: Vec::new(), local_player_clip_ent_index: -1 }
}

impl ReplayMode {
    pub fn open(replay: &Path, packs: Option<&Path>) -> Result<ReplayMode, String> {
        let bytes = std::fs::read(replay).map_err(|e| format!("{}: {e}", crate::state::log_path(replay)))?;
        let (clip, note) = match tmf_replay::clip::read_clip(&bytes).map_err(|e| e.to_string())? {
            Some(c) => (c, String::new()),
            None => (empty_clip(), "this replay has no clip yet".to_string()),
        };
        #[cfg(not(feature = "fv"))]
        let _ = packs;
        #[cfg(feature = "fv")]
        let loader = packs.map(|p| tmf_replay::GhostLoader::spawn(p.to_path_buf(), replay.to_path_buf()));
        Ok(ReplayMode {
            source: replay.to_path_buf(),
            bytes,
            saved: clip.clone(),
            clip,
            undo: Vec::new(),
            redo: Vec::new(),
            ghost: None,
            #[cfg(feature = "fv")]
            loader,
            load_note: "re-simulating the replay...".into(),
            t: 0.0,
            playing: false,
            speed: 1.0,
            preview_camera: true,
            follow_car: true,
            selected: None,
            track_sel: 0,
            status: note,
            px_per_s: 40.0,
            scroll_s: 0.0,
            drag: None,
            shown_camera: None,
            new_kind: 0,
            saved_path: None,
            want_quit: false,
            ghost_framed: false,
            auto_fit: true,
            notice: None,
            modal: false,
            escape: false,
            fullscreen: false,
        })
    }

    pub fn dirty(&self) -> bool {
        self.clip != self.saved
    }

    pub fn ghost_duration(&self) -> f32 {
        self.ghost.as_ref().map_or(0.0, |g| g.duration_ms() as f32 / 1000.0)
    }

    pub fn duration(&self) -> f32 {
        self.clip.duration().max(self.ghost_duration()).max(1.0)
    }

    /// Takes the ghost when its re-simulation finished.
    pub fn poll(&mut self) {
        #[cfg(feature = "fv")]
        if let Some(l) = self.loader.as_mut() {
            if let Some(r) = l.try_take() {
                self.loader = None;
                match r {
                    Ok(g) => {
                        self.load_note = format!("ghost: {} ticks, {} ms", g.ticks.len(), g.duration_ms());
                        self.ghost = Some(g);
                    }
                    Err(e) => self.load_note = format!("ghost failed: {e}"),
                }
            } else {
                self.load_note = format!("re-simulating the replay... {:.0} %", l.progress() * 100.0);
            }
        }
    }

    pub fn loading(&self) -> bool {
        #[cfg(feature = "fv")]
        return self.loader.is_some();
        #[cfg(not(feature = "fv"))]
        false
    }

    pub fn tick(&mut self, dt: f32) {
        self.poll();
        if self.playing {
            let end = self.duration();
            self.t += dt * self.speed;
            if self.t >= end {
                self.t = end;
                self.playing = false;
            }
        }
    }

    pub fn pose(&self) -> Option<tmf_replay::GhostPose> {
        self.ghost.as_ref()?.pose_at(f64::from(self.t) * 1000.0)
    }

    fn context(&self) -> Context {
        Context { player: self.pose().map(|p| Pose { position: p.position, rotation: p.rotation }), follow_targets: false }
    }

    pub fn frame(&self) -> Frame<'_> {
        tmf_media::evaluate(&self.clip, self.t, &self.context())
    }

    /// The car of the ghost as a render state.
    pub fn car_state(&self) -> Option<tmf_scene::CarState> {
        let p = self.pose()?;
        Some(tmf_scene::CarState {
            position: p.position,
            rotation: p.rotation,
            linear_velocity: p.velocity,
            signed_speed: p.speed,
            rpm: p.rpm,
            gear: p.gear,
            wheel_contact: p.wheel_contact,
            ..Default::default()
        })
    }

    /// Render camera for a media camera state.
    pub fn render_camera(state: &CameraState, aspect: f32) -> Camera {
        let q = Quat::from_array(state.rotation).normalize();
        let (fwd, up) = (q * Vec3::Z, q * Vec3::Y);
        let pos = Vec3::from_array(state.position);
        Camera {
            view: glam::camera::rh::view::look_to_mat4(pos, fwd, up),
            proj: glam::camera::rh::proj::directx::perspective(state.fov.clamp(1.0, 179.0).to_radians(), aspect, 0.2, 6000.0),
            position: pos,
        }
    }

    /// Camera state of a render camera (no roll), for recording keys from the free editor camera.
    pub fn state_of(cam: &Camera, fov_deg: f32) -> CameraState {
        let inv = cam.view.inverse();
        let fwd = inv.transform_vector3(Vec3::NEG_Z).normalize_or(Vec3::Z);
        let pitch = (-fwd.y).clamp(-1.0, 1.0).asin();
        let yaw = fwd.x.atan2(fwd.z);
        CameraState { position: cam.position.to_array(), rotation: tmf_media::rotation_from_pyr([pitch, yaw, 0.0]), fov: fov_deg, anchor_visible: true }
    }

    /// Camera the clip dictates at the playhead, if previewing and the clip has one.
    pub fn clip_camera(&self, aspect: f32) -> Option<(Camera, CameraState)> {
        if !self.preview_camera {
            return None;
        }
        let frame = self.frame();
        match frame.camera? {
            MediaCamera::Free(state) => Some((Self::render_camera(&state, aspect), state)),
            MediaCamera::Game { .. } => {
                let p = self.pose()?;
                let rot = Quat::from_array(p.rotation).normalize();
                let car = Vec3::from_array(p.position);
                let eye = car - rot * Vec3::Z * 7.0 + Vec3::Y * 2.4;
                let cam = Camera {
                    view: glam::camera::rh::view::look_to_mat4(eye, (car + Vec3::Y - eye).normalize(), Vec3::Y),
                    proj: glam::camera::rh::proj::directx::perspective(75f32.to_radians(), aspect, 0.2, 6000.0),
                    position: eye,
                };
                let state = Self::state_of(&cam, 75.0);
                Some((cam, state))
            }
        }
    }

    pub(crate) fn checkpoint(&mut self) {
        self.undo.push(self.clip.clone());
        self.redo.clear();
        if self.undo.len() > 200 {
            self.undo.remove(0);
        }
    }

    pub fn undo(&mut self) {
        if let Some(c) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.clip, c));
            self.fix_selection();
        }
    }

    pub fn redo(&mut self) {
        if let Some(c) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.clip, c));
            self.fix_selection();
        }
    }

    fn fix_selection(&mut self) {
        if let Some((t, b)) = self.selected
            && self.clip.tracks.get(t).is_none_or(|tr| b >= tr.blocks.len())
        {
            self.selected = None;
        }
        self.track_sel = self.track_sel.min(self.clip.tracks.len().saturating_sub(1));
    }

    pub fn add_track(&mut self) {
        self.checkpoint();
        let n = self.clip.tracks.len() + 1;
        self.track_sel = edit::add_track(&mut self.clip, &format!("Track {n}"));
    }

    pub fn add_block(&mut self, kind: BlockKind) {
        self.checkpoint();
        if self.clip.tracks.is_empty() {
            self.track_sel = edit::add_track(&mut self.clip, "Track 1");
        }
        let tr = self.track_sel.min(self.clip.tracks.len() - 1);
        if !self.insert_block(tr, kind) {
            self.undo.pop();
        }
    }

    /// `ButAddTrack` -> `OnAddTrack`: a track named after the block kind (`name`, already translated as the game
    /// stores it) holding one block at the cursor.
    pub fn add_track_of(&mut self, kind: BlockKind, name: &str) {
        self.checkpoint();
        let tr = edit::add_track(&mut self.clip, name);
        self.track_sel = tr;
        self.insert_block(tr, kind);
    }

    /// `BlockInsert`: a new block at the cursor, refused when its start or end lies in another block. New blocks
    /// are 3 s long (reference `09-neues-element-dialog-einspaltig.png`: inserted at 0:03.69, ends 0:06.69).
    fn insert_block(&mut self, tr: usize, kind: BlockKind) -> bool {
        let mut b = edit::new_block(kind, self.t, NEW_BLOCK_LEN);
        let (a, z) = b.range();
        if !edit::can_insert(&self.clip.tracks[tr], a, z) {
            self.status = "Unable to insert block.".into();
            self.notice = Some("Unable to insert block.");
            return false;
        }
        if let (BlockKind::CameraCustom | BlockKind::CameraPath, Some(s)) = (kind, self.shown_camera) {
            edit::insert_camera_key(&mut b, a, &s);
            edit::insert_camera_key(&mut b, z, &s);
        }
        if let Some(i) = edit::add_block(&mut self.clip, tr, b) {
            self.selected = Some((tr, i));
        }
        true
    }

    pub fn delete_selected(&mut self) {
        if let Some((t, b)) = self.selected {
            self.checkpoint();
            edit::remove_block(&mut self.clip, t, b);
            self.selected = None;
        }
    }

    /// Inserts a key at the cursor in the block of track `track` that
    /// holds the cursor; nothing without such a block. Within 0.1 s of a key the original refuses with the
    /// message "There is already a key here". Camera keys take the shown camera, other keys the values of key
    /// `from` (the original copies the edit values the inspector shows). Returns the block and the new key's index.
    pub fn insert_key(&mut self, track: usize, from: usize) -> Option<(usize, usize)> {
        let t = self.t;
        let bi = self.clip.tracks.get(track)?.blocks.iter().position(|b| {
            let (a, z) = b.range();
            (a..=z).contains(&t)
        })?;
        let b = &self.clip.tracks[track].blocks[bi];
        if tmf_media::overview::key_times(b).iter().any(|k| (k - t).abs() < 0.1) {
            self.notice = Some("There is already a key here");
            return None;
        }
        let camera = matches!(b, Block::CameraCustom { .. } | Block::CameraPath { .. });
        let state = self.shown_camera;
        self.checkpoint();
        let b = &mut self.clip.tracks[track].blocks[bi];
        let ki = match (camera, state) {
            (true, Some(s)) => edit::insert_camera_key(b, t, &s),
            _ => edit::insert_key_copy(b, t, from),
        };
        if ki.is_none() {
            self.undo.pop();
        }
        Some((bi, ki?))
    }

    /// Adds the shown camera as a key at the playhead: into the selected camera block, else into a new one.
    pub fn record_camera_key(&mut self) {
        let Some(state) = self.shown_camera else {
            self.status = "no camera to record".into();
            return;
        };
        self.checkpoint();
        let t = self.t;
        if let Some((tr, bi)) = self.selected
            && let Some(b) = self.clip.tracks.get_mut(tr).and_then(|x| x.blocks.get_mut(bi))
            && matches!(b, Block::CameraCustom { .. } | Block::CameraPath { .. })
        {
            // KeyInsert refuses a key within 0.1 s of another one.
            if tmf_media::overview::key_times(b).iter().any(|k| (k - t).abs() < 0.1) {
                self.undo.pop();
                self.status = "There is already a key here".into();
                return;
            }
            edit::insert_camera_key(b, t, &state);
            self.status = format!("camera key at {t:.2} s");
            return;
        }
        if self.clip.tracks.is_empty() {
            self.track_sel = edit::add_track(&mut self.clip, "Camera");
        }
        let tr = self.track_sel.min(self.clip.tracks.len() - 1);
        let mut b = edit::new_block(BlockKind::CameraCustom, t, 2.0);
        let (a, z) = b.range();
        edit::insert_camera_key(&mut b, a, &state);
        edit::insert_camera_key(&mut b, z, &state);
        if let Some(i) = edit::add_block(&mut self.clip, tr, b) {
            self.selected = Some((tr, i));
        }
        self.status = format!("new camera block at {t:.2} s");
    }

    /// Takes the intro clip of the embedded track as the replay's clip (a starting point to edit).
    pub fn use_track_intro(&mut self) {
        match tmf_gbx::media_clips(&self.bytes).ok().and_then(|m| m.intro) {
            Some(c) => {
                self.checkpoint();
                self.clip = c;
                self.selected = None;
                self.status = "intro clip of the track copied".into();
            }
            None => self.status = "the track has no intro clip".into(),
        }
    }

    pub fn clear_clip(&mut self) {
        self.checkpoint();
        self.clip = empty_clip();
        self.selected = None;
    }

    /// Saves the replay with the edited clip below our own replays folder and checks it by reading it back.
    pub fn save(&mut self) -> Result<PathBuf, String> {
        let dir = tmf_paths::own_replays_dir().ok_or("no data folder")?.join("edited");
        self.save_in(&dir)
    }

    pub fn save_in(&mut self, dir: &Path) -> Result<PathBuf, String> {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let name = self.source.file_name().and_then(|n| n.to_str()).unwrap_or("Replay").to_string();
        let lower = name.to_ascii_lowercase();
        let stem = lower.strip_suffix(".replay.gbx").map_or(name.clone(), |s| name[..s.len()].to_string());
        let path = dir.join(format!("{stem}.Replay.Gbx"));
        let clip = (!self.clip.tracks.is_empty()).then_some(&self.clip);
        let out = tmf_replay::clip::with_clip(&self.bytes, clip).map_err(|e| e.to_string())?;
        let back = tmf_replay::clip::read_clip(&out).map_err(|e| e.to_string())?;
        if back.as_ref() != clip {
            return Err("saved file does not read back with the same clip".into());
        }
        std::fs::write(&path, &out).map_err(|e| format!("{}: {e}", crate::state::log_path(&path)))?;
        self.saved = self.clip.clone();
        self.saved_path = Some(path.clone());
        self.status = format!("saved {}", crate::state::log_path(&path));
        Ok(path)
    }

    pub fn on_key(&mut self, code: KeyCode, ctrl: bool, shift: bool) {
        // Escape leaves the preview; whether playback goes on afterwards is not known, it stops here.
        if self.fullscreen {
            if code == KeyCode::Escape {
                self.fullscreen = false;
                self.playing = false;
            }
            return;
        }
        if self.modal {
            self.escape |= code == KeyCode::Escape;
            return;
        }
        let step = if shift { 1.0 } else { 0.1 };
        match code {
            KeyCode::Space => self.playing = !self.playing,
            KeyCode::ArrowLeft => self.t = (self.t - step).max(0.0),
            KeyCode::ArrowRight => self.t = (self.t + step).min(self.duration()),
            KeyCode::Home => self.t = 0.0,
            KeyCode::End => self.t = self.duration(),
            KeyCode::Delete => self.delete_selected(),
            KeyCode::KeyZ if ctrl && shift => self.redo(),
            KeyCode::KeyZ if ctrl => self.undo(),
            KeyCode::KeyY if ctrl => self.redo(),
            KeyCode::KeyS if ctrl => {
                if let Err(e) = self.save() {
                    self.status = e;
                }
            }
            KeyCode::Escape => self.want_quit = true,
            _ => {}
        }
    }
}

pub(crate) const NEW_BLOCK_LEN: f32 = 3.0;

pub(crate) fn fmt_time(t: f32) -> String {
    let ms = (t.max(0.0) * 1000.0).round() as u64;
    format!("{}:{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000)
}

/// All panels of the replay mode; rectangles of the panels are pushed to `panels` (clicks there belong to the UI).
pub fn ui(ui: &mut egui::Ui, rm: &mut ReplayMode, panels: &mut Vec<Rect>) {
    paint_overlays(ui, rm, ui.max_rect());
    let frame = || egui::Frame::new().fill(Color32::from_rgba_unmultiplied(12, 18, 30, 240)).inner_margin(6.0);
    let top = egui::Panel::top("replay-top").frame(frame()).show(ui, |ui| top_bar(ui, rm));
    panels.push(top.response.rect);
    let right = egui::Panel::right("replay-inspector").frame(frame()).exact_size(270.0).show(ui, |ui| inspector(ui, rm));
    panels.push(right.response.rect);
    let h = RULER_H + ROW_H * (rm.clip.tracks.len().max(2) as f32 + 0.5) + 70.0;
    let bottom = egui::Panel::bottom("replay-timeline").frame(frame()).exact_size(h.min(330.0)).show(ui, |ui| timeline(ui, rm));
    panels.push(bottom.response.rect);
}

/// Text without Trackmania's `$` formatting codes (`$fff` colour, `$s` and friends, `$$` literal).
pub(crate) fn strip_codes(text: &str) -> String {
    let mut out = String::new();
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        if c != '$' {
            out.push(c);
            continue;
        }
        match it.peek().copied() {
            Some('$') => {
                out.push('$');
                it.next();
            }
            Some(h) if h.is_ascii_hexdigit() => {
                for _ in 0..3 {
                    it.next();
                }
            }
            Some(_) => {
                it.next();
            }
            None => {}
        }
    }
    out
}

/// Pixel rectangle of the 3D view `view` (clip-space centre and half size, [`crate::ui::Overlay::scene_view`]) in a
/// target of `w` x `h`.
pub(crate) fn view_pixels(view: [f32; 4], (w, h): (u32, u32)) -> tmf_render::Viewport {
    let [cx, cy, sx, sy] = view;
    let x0 = ((cx - sx + 1.0) * 0.5 * w as f32).round().clamp(0.0, w as f32) as u32;
    let x1 = ((cx + sx + 1.0) * 0.5 * w as f32).round().clamp(0.0, w as f32) as u32;
    let y0 = ((1.0 - cy - sy) * 0.5 * h as f32).round().clamp(0.0, h as f32) as u32;
    let y1 = ((1.0 - cy + sy) * 0.5 * h as f32).round().clamp(0.0, h as f32) as u32;
    tmf_render::Viewport { x: x0, y: y0, width: (x1.saturating_sub(x0)).max(1), height: (y1.saturating_sub(y0)).max(1) }
}

/// What the clip puts on screen at the playhead: fade and text overlays (the game's own 2D layer, simplified).
pub(crate) fn paint_overlays(ui: &egui::Ui, rm: &ReplayMode, screen: Rect) {
    let frame = rm.frame();
    let painter = ui.painter();
    let h = screen.height();
    for o in &frame.overlays {
        if let tmf_media::OverlayContent::Text { text, color } = &o.content {
            let at = screen.center() + Vec2::new(o.position[0] * h * 0.5, -o.position[1] * h * 0.5);
            let c = Color32::from_rgba_unmultiplied((color[0] * 255.0) as u8, (color[1] * 255.0) as u8, (color[2] * 255.0) as u8, (o.opacity.clamp(0.0, 1.0) * 255.0) as u8);
            let size = (h * 0.06 * o.scale[1].abs().max(0.2)).clamp(10.0, 200.0);
            painter.text(at, egui::Align2::CENTER_CENTER, strip_codes(text), egui::FontId::proportional(size), c);
        }
    }
    if let Some(f) = frame.fade {
        let c = Color32::from_rgba_unmultiplied((f.color[0] * 255.0) as u8, (f.color[1] * 255.0) as u8, (f.color[2] * 255.0) as u8, (f.alpha.clamp(0.0, 1.0) * 255.0) as u8);
        painter.rect_filled(screen, 0.0, c);
    }
}

fn top_bar(ui: &mut egui::Ui, rm: &mut ReplayMode) {
    ui.horizontal_wrapped(|ui| {
        if ui.button("Back (Esc)").clicked() {
            rm.want_quit = true;
        }
        ui.separator();
        let name = rm.source.file_name().and_then(|n| n.to_str()).unwrap_or("replay");
        let dirty = if rm.dirty() { " *" } else { "" };
        ui.label(RichText::new(format!("{name}{dirty}")).strong());
        ui.separator();
        if ui.button(if rm.playing { "Pause" } else { "Play" }).on_hover_text("Space").clicked() {
            rm.playing = !rm.playing;
        }
        if ui.button("|<").on_hover_text("Home").clicked() {
            rm.t = 0.0;
        }
        ui.label(RichText::new(fmt_time(rm.t)).monospace().size(18.0));
        ui.label(format!("/ {}", fmt_time(rm.duration())));
        egui::ComboBox::from_id_salt("replay-speed").selected_text(format!("{}x", rm.speed)).width(60.0).show_ui(ui, |ui| {
            for s in [0.1f32, 0.25, 0.5, 1.0, 2.0] {
                ui.selectable_value(&mut rm.speed, s, format!("{s}x"));
            }
        });
        ui.separator();
        ui.checkbox(&mut rm.preview_camera, "Clip camera");
        ui.checkbox(&mut rm.follow_car, "Follow car");
        ui.separator();
        ui.add_enabled_ui(!rm.undo.is_empty(), |ui| {
            if ui.button("Undo").on_hover_text("Ctrl+Z").clicked() {
                rm.undo();
            }
        });
        ui.add_enabled_ui(!rm.redo.is_empty(), |ui| {
            if ui.button("Redo").on_hover_text("Ctrl+Y").clicked() {
                rm.redo();
            }
        });
        if ui.button("Save").on_hover_text("Ctrl+S: writes <data>/replays/edited/").clicked()
            && let Err(e) = rm.save()
        {
            rm.status = e;
        }
        ui.separator();
        ui.label(RichText::new(&rm.load_note).small().color(Color32::GRAY));
        if !rm.status.is_empty() {
            ui.label(RichText::new(&rm.status).small().color(Color32::from_rgb(230, 200, 110)));
        }
    });
}

fn timeline(ui: &mut egui::Ui, rm: &mut ReplayMode) {
    ui.horizontal(|ui| {
        if ui.button("+ Track").clicked() {
            rm.add_track();
        }
        let kinds = BlockKind::ALL;
        let cur = kinds[rm.new_kind.min(kinds.len() - 1)];
        egui::ComboBox::from_id_salt("replay-newkind").selected_text(cur.name()).width(150.0).show_ui(ui, |ui| {
            for (i, k) in kinds.iter().enumerate() {
                ui.selectable_value(&mut rm.new_kind, i, k.name());
            }
        });
        if ui.button("+ Block at playhead").on_hover_text("into the selected track").clicked() {
            rm.add_block(cur);
        }
        if ui.button("Record camera key").on_hover_text("the shown camera becomes a key at the playhead").clicked() {
            rm.record_camera_key();
        }
        ui.add_enabled_ui(rm.selected.is_some(), |ui| {
            if ui.button("Delete block").on_hover_text("Delete").clicked() {
                rm.delete_selected();
            }
        });
        ui.separator();
        if ui.button("Use track intro").on_hover_text("copy the intro clip of the embedded track as a starting point").clicked() {
            rm.use_track_intro();
        }
        if ui.button("Clear clip").clicked() {
            rm.clear_clip();
        }
        ui.separator();
        if ui.button("-").clicked() {
            rm.auto_fit = false;
            rm.px_per_s = (rm.px_per_s / 1.4).max(4.0);
        }
        if ui.button("+").clicked() {
            rm.auto_fit = false;
            rm.px_per_s = (rm.px_per_s * 1.4).min(600.0);
        }
    });
    let tracks = rm.clip.tracks.len();
    let area_h = RULER_H + ROW_H * tracks.max(2) as f32 + 4.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), area_h), Sense::hover());
    timeline_area(ui, rm, rect, Color32::from_rgb(20, 26, 40));
}

/// Ruler, track rows with blocks and the playhead inside `rect`; click, drag and wheel edit the clip.
pub(crate) fn timeline_area(ui: &mut egui::Ui, rm: &mut ReplayMode, rect: Rect, bg: Color32) {
    let resp = ui.interact(rect, egui::Id::unique("timeline-area"), Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, bg);
    let x0 = rect.left() + LABEL_W;
    let to_x = |t: f32, scroll: f32, pps: f32| x0 + (t - scroll) * pps;

    if resp.hovered() {
        let (wheel, ctrl) = ui.input(|i| (i.smooth_scroll_delta, i.modifiers.ctrl));
        if wheel.y != 0.0 {
            if ctrl {
                rm.auto_fit = false;
                rm.px_per_s = (rm.px_per_s * (1.0 + wheel.y * 0.003)).clamp(4.0, 600.0);
            } else {
                rm.scroll_s = (rm.scroll_s - wheel.y / rm.px_per_s).max(0.0);
            }
        }
    }
    if rm.auto_fit && rm.ghost.is_some() {
        rm.px_per_s = ((rect.right() - x0 - 24.0) / rm.duration()).clamp(4.0, 600.0);
        rm.scroll_s = 0.0;
    }
    let (scroll, pps) = (rm.scroll_s, rm.px_per_s);
    let visible_s = (rect.right() - x0) / pps;
    if rm.playing {
        let px = to_x(rm.t, scroll, pps);
        if px > rect.right() - 20.0 || px < x0 {
            rm.scroll_s = (rm.t - visible_s * 0.1).max(0.0);
        }
    }

    let step = [0.1f32, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0].into_iter().find(|s| s * pps >= 56.0).unwrap_or(60.0);
    let first = (scroll / step).floor() as i32;
    for i in first..=first + (visible_s / step) as i32 + 2 {
        let t = i as f32 * step;
        let x = to_x(t, scroll, pps);
        if x < x0 || x > rect.right() {
            continue;
        }
        painter.line_segment([Pos2::new(x, rect.top() + 12.0), Pos2::new(x, rect.top() + RULER_H)], (1.0, Color32::GRAY));
        painter.text(Pos2::new(x + 3.0, rect.top()), egui::Align2::LEFT_TOP, format!("{t:.1}"), egui::FontId::proportional(11.0), Color32::GRAY);
    }
    if let Some(g) = &rm.ghost {
        let end = to_x(g.duration_ms() as f32 / 1000.0, scroll, pps).clamp(x0, rect.right());
        painter.rect_filled(Rect::from_min_max(Pos2::new(x0, rect.top() + RULER_H - 3.0), Pos2::new(end, rect.top() + RULER_H)), 0.0, Color32::from_rgb(70, 160, 110));
    }
    let ruler = Rect::from_min_max(Pos2::new(x0, rect.top()), Pos2::new(rect.right(), rect.top() + RULER_H));
    if let Some(p) = resp.interact_pointer_pos()
        && ruler.contains(p)
        && rm.drag.is_none()
        && (resp.clicked() || resp.dragged())
    {
        rm.t = ((p.x - x0) / pps + scroll).clamp(0.0, rm.duration());
    }

    let mut start_drag: Option<Drag> = None;
    let mut select: Option<(usize, usize)> = None;
    let mut select_track: Option<usize> = None;
    for (ti, track) in rm.clip.tracks.iter().enumerate() {
        let y = rect.top() + RULER_H + ti as f32 * ROW_H;
        let row = Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(rect.width(), ROW_H));
        if ti == rm.track_sel {
            painter.rect_filled(row, 0.0, Color32::from_white_alpha(10));
        }
        let label_rect = Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(LABEL_W, ROW_H));
        painter.text(label_rect.left_center() + Vec2::new(6.0, 0.0), egui::Align2::LEFT_CENTER, &track.name, egui::FontId::proportional(13.0), Color32::from_gray(220));
        if ui.interact(label_rect, egui::Id::unique(("tracklabel", ti)), Sense::click()).clicked() {
            select_track = Some(ti);
        }
        for (bi, block) in track.blocks.iter().enumerate() {
            let (a, z) = block.range();
            let (xa, xz) = (to_x(a, scroll, pps).max(x0 - 1.0), to_x(z, scroll, pps).min(rect.right()));
            if xz < x0 || xa > rect.right() {
                continue;
            }
            let br = Rect::from_min_max(Pos2::new(xa, y + 2.0), Pos2::new(xz.max(xa + 6.0), y + ROW_H - 2.0));
            let selected = rm.selected == Some((ti, bi));
            painter.rect(
                br,
                3.0,
                crate::mt_timeline::block_color(block),
                egui::Stroke::new(if selected { 2.0 } else { 1.0 }, if selected { Color32::WHITE } else { Color32::from_black_alpha(160) }),
                egui::StrokeKind::Inside,
            );
            for kt in tmf_media::overview::key_times(block) {
                let kx = to_x(kt, scroll, pps);
                if kx >= br.left() && kx <= br.right() {
                    painter.circle_filled(Pos2::new(kx, br.center().y), 2.5, Color32::from_white_alpha(200));
                }
            }
            painter.with_clip_rect(br).text(br.left_center() + Vec2::new(5.0, 0.0), egui::Align2::LEFT_CENTER, block.kind(), egui::FontId::proportional(11.0), Color32::WHITE);
            let id = egui::Id::unique(("block", ti, bi));
            let body = ui.interact(br, id, Sense::click_and_drag());
            let left = ui.interact(Rect::from_min_size(br.min, Vec2::new(EDGE, br.height())), id.with("l"), Sense::drag());
            let right = ui.interact(Rect::from_min_max(Pos2::new(br.right() - EDGE, br.top()), br.max), id.with("r"), Sense::drag());
            if body.clicked() || body.drag_started() || left.drag_started() || right.drag_started() {
                select = Some((ti, bi));
            }
            for (resp, mode) in [(&left, DragMode::Start), (&right, DragMode::End), (&body, DragMode::Move)] {
                if resp.drag_started() {
                    start_drag = Some(Drag { track: ti, block: bi, mode, grab_x: resp.interact_pointer_pos().map_or(0.0, |p| p.x), orig: block.clone() });
                    break;
                }
            }
            if left.hovered() || right.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
        }
    }
    if let Some(ti) = select_track {
        rm.track_sel = ti;
    }
    if let Some(s) = select {
        rm.selected = Some(s);
        rm.track_sel = s.0;
    }
    if let Some(d) = start_drag {
        rm.checkpoint();
        rm.drag = Some(d);
    }
    if let Some(d) = &rm.drag {
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let down = ui.input(|i| i.pointer.primary_down());
        match (pointer, down) {
            (Some(p), true) => {
                let dt = (p.x - d.grab_x) / pps;
                let snap = |v: f32| (v * 100.0).round() / 100.0;
                let (a, z) = d.orig.range();
                let mut b = d.orig.clone();
                match d.mode {
                    DragMode::Move => edit::shift(&mut b, snap((a + dt).max(0.0)) - a),
                    DragMode::Start => edit::retime(&mut b, snap((a + dt).clamp(0.0, z - 0.05)), z),
                    DragMode::End => edit::retime(&mut b, a, snap((z + dt).max(a + 0.05))),
                }
                if let Some(slot) = rm.clip.tracks.get_mut(d.track).and_then(|t| t.blocks.get_mut(d.block)) {
                    *slot = b;
                }
            }
            _ => rm.drag = None,
        }
    }

    let px = to_x(rm.t, rm.scroll_s, rm.px_per_s);
    if px >= x0 && px <= rect.right() {
        painter.line_segment([Pos2::new(px, rect.top()), Pos2::new(px, rect.bottom())], (2.0, Color32::from_rgb(255, 80, 60)));
    }
}

fn inspector(ui: &mut egui::Ui, rm: &mut ReplayMode) {
    ui.heading("Clip");
    ui.horizontal(|ui| {
        ui.label("Name");
        ui.text_edit_singleline(&mut rm.clip.name);
    });
    let mut lines = Vec::new();
    {
        let frame = rm.frame();
        match &frame.camera {
            Some(MediaCamera::Free(c)) => lines.push(format!("camera: free, fov {:.0}", c.fov)),
            Some(MediaCamera::Game { name }) => lines.push(format!("camera: game \"{name}\"")),
            None => lines.push("camera: none".into()),
        }
        if let Some(f) = frame.fade {
            lines.push(format!("fade {:.0} %", f.alpha * 100.0));
        }
        if !frame.overlays.is_empty() {
            lines.push(format!("{} overlays", frame.overlays.len()));
        }
        for (i, o) in frame.overlays.iter().enumerate().take(3) {
            if let tmf_media::OverlayContent::Text { text, .. } = &o.content {
                lines.push(format!("  text {i}: {}", text.chars().take(28).collect::<String>()));
            }
        }
        if frame.bloom.is_some() || frame.blur_depth.is_some() || frame.colors.is_some() || frame.motion_blur || frame.shake.is_some() {
            lines.push("effects active".into());
        }
    }
    for l in lines {
        ui.label(RichText::new(l).small().color(Color32::GRAY));
    }
    ui.separator();
    let Some((ti, bi)) = rm.selected else {
        ui.label("Click a block on the timeline.");
        return;
    };
    let Some(track) = rm.clip.tracks.get_mut(ti) else { return };
    ui.horizontal(|ui| {
        ui.label("Track");
        ui.text_edit_singleline(&mut track.name);
    });
    ui.checkbox(&mut track.keep_playing, "keep last state");
    if ui.button("Delete track").clicked() {
        rm.selected = None;
        rm.checkpoint();
        edit::remove_track(&mut rm.clip, ti);
        return;
    }
    let Some(block) = rm.clip.tracks.get_mut(ti).and_then(|t| t.blocks.get_mut(bi)) else { return };
    ui.separator();
    ui.label(RichText::new(block.kind()).strong());
    let (a0, z0) = block.range();
    let (mut a, mut z) = (a0, z0);
    ui.horizontal(|ui| {
        ui.label("start");
        ui.add(egui::DragValue::new(&mut a).speed(0.01).range(0.0..=3600.0).suffix(" s"));
        ui.label("end");
        ui.add(egui::DragValue::new(&mut z).speed(0.01).range(0.0..=3600.0).suffix(" s"));
    });
    let retimed = (a - a0).abs() > 1e-6 || (z - z0).abs() > 1e-6;
    if retimed {
        let before = rm.clip.clone();
        if let Some(b) = rm.clip.tracks.get_mut(ti).and_then(|t| t.blocks.get_mut(bi)) {
            edit::retime(b, a, z.max(a + 0.05));
        }
        // One undo step per run of drags on the same block.
        if rm.undo.last() != Some(&before) {
            rm.undo.push(before);
            rm.redo.clear();
        }
    }
    let mut jump = None;
    let mut remove_key = None;
    let Some(block) = rm.clip.tracks.get_mut(ti).and_then(|t| t.blocks.get_mut(bi)) else { return };
    match block {
        Block::Text { text, color, .. } => {
            ui.label("text");
            ui.text_edit_multiline(text);
            ui.horizontal(|ui| {
                ui.label("color");
                ui.color_edit_button_rgb(color);
            });
        }
        Block::Fade { color, .. } => {
            ui.horizontal(|ui| {
                ui.label("color");
                ui.color_edit_button_rgb(color);
            });
        }
        Block::CameraGame { camera, .. } => {
            ui.horizontal(|ui| {
                ui.label("camera");
                ui.text_edit_singleline(camera);
            });
        }
        Block::CameraCustom { keys } | Block::CameraPath { keys } => {
            ui.label("keys");
            egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                for (i, k) in keys.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        if ui.small_button(format!("{:.2}", k.time)).on_hover_text("go to this key").clicked() {
                            jump = Some(k.time);
                        }
                        ui.add(egui::DragValue::new(&mut k.fov).speed(0.2).range(1.0..=179.0).suffix(" deg"));
                        if ui.small_button("x").on_hover_text("delete key").clicked() {
                            remove_key = Some(i);
                        }
                    });
                    ui.horizontal(|ui| {
                        for v in &mut k.position {
                            ui.add(egui::DragValue::new(v).speed(0.1));
                        }
                    });
                }
            });
        }
        other => {
            let d = tmf_media::overview::detail(other);
            if !d.is_empty() {
                ui.label(d);
            }
            ui.label(format!("{} keys", tmf_media::overview::key_count(other)));
        }
    }
    if let Some(i) = remove_key
        && let Some(b) = rm.clip.tracks.get_mut(ti).and_then(|t| t.blocks.get_mut(bi))
    {
        edit::remove_key(b, i);
    }
    if let Some(t) = jump {
        rm.t = t;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_rectangle_in_pixels() {
        // 1000 x 500 target, view: right half, top 60 % (clip centre (0.5, 0.4), half sizes 0.5 / 0.6).
        let v = view_pixels([0.5, 0.4, 0.5, 0.6], (1000, 500));
        assert_eq!(v, tmf_render::Viewport { x: 500, y: 0, width: 500, height: 300 });
    }

    #[test]
    fn tm_codes_are_stripped() {
        assert_eq!(strip_codes("$s$o$f00Red$z and $$ dollar"), "Red and $ dollar");
        assert_eq!(strip_codes("plain"), "plain");
        assert_eq!(strip_codes("end$"), "end");
    }

    #[test]
    fn cameras_round_trip_through_the_render_camera() {
        let state = CameraState { position: [10.0, 20.0, 30.0], rotation: tmf_media::rotation_from_pyr([0.3, 1.2, 0.0]), fov: 60.0, anchor_visible: true };
        let cam = ReplayMode::render_camera(&state, 16.0 / 9.0);
        let back = ReplayMode::state_of(&cam, 60.0);
        let (a, b) = (tmf_media::forward(state.rotation), tmf_media::forward(back.rotation));
        assert!((0..3).all(|i| (a[i] - b[i]).abs() < 1e-4), "{a:?} vs {b:?}");
        assert_eq!(back.position, state.position);
    }
    fn c15() -> Option<PathBuf> {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/C15-Speed_4869.Replay.Gbx");
        p.is_file().then_some(p)
    }

    /// Editing operations and the saved file, without the GPU. Needs `testdata/C15-Speed_4869.Replay.Gbx`.
    #[test]
    #[ignore = "needs the test replay"]
    fn edits_save_and_read_back() {
        let replay = c15().expect("test replay missing");
        let mut rm = ReplayMode::open(&replay, None).unwrap();
        assert!(rm.clip.tracks.is_empty() && !rm.dirty());
        rm.t = 5.0;
        rm.shown_camera = Some(CameraState { position: [1.0, 2.0, 3.0], rotation: tmf_media::rotation_from_pyr([0.1, 0.5, 0.0]), fov: 70.0, anchor_visible: true });
        assert_eq!(rm.insert_key(0, 0), None, "no track, no key");
        rm.add_track_of(BlockKind::CameraCustom, "Camera");
        assert_eq!(rm.clip.tracks.len(), 1);
        rm.t = 6.5;
        assert_eq!(rm.insert_key(0, 0), Some((0, 1)));
        assert_eq!(tmf_media::overview::key_count(&rm.clip.tracks[0].blocks[0]), 3, "start, end and the new key");
        rm.t = 6.55;
        assert_eq!(rm.insert_key(0, 0), None, "KeyInsert keeps 0.1 s to the next key");
        assert_eq!(rm.notice, Some("There is already a key here"));
        rm.t = 9.0;
        assert_eq!(rm.insert_key(0, 0), None, "no block under the cursor");
        rm.t = 8.0;
        rm.add_track_of(BlockKind::Text, "Text");
        assert_eq!(rm.clip.tracks[1].blocks[0].range(), (8.0, 11.0));
        rm.t = 10.0;
        rm.add_block(BlockKind::Fade);
        assert_eq!(rm.clip.tracks[1].blocks.len(), 1, "BlockInsert refuses a start inside a block");
        rm.t = 12.0;
        rm.add_block(BlockKind::Fade);
        assert_eq!(rm.clip.tracks[1].blocks.len(), 2);
        rm.undo();
        assert_eq!(rm.clip.tracks[1].blocks.len(), 1);
        rm.redo();
        assert_eq!(rm.clip.tracks[1].blocks.len(), 2);
        rm.selected = Some((1, 0));
        rm.delete_selected();
        assert_eq!(rm.clip.tracks[1].blocks.len(), 1);
        assert!(rm.dirty());
        let dir = std::env::temp_dir().join(format!("tmf-replay-editor-{}", std::process::id()));
        let path = rm.save_in(&dir).unwrap();
        assert!(!rm.dirty());
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(tmf_replay::clip::read_clip(&bytes).unwrap().as_ref(), Some(&rm.clip));
        assert_eq!(tmf_replay::ReplayFile::parse(&bytes).unwrap().ghost.race_time_ms, tmf_replay::ReplayFile::read_path(&replay).unwrap().ghost.race_time_ms);
        // The map the scene code opens is a valid challenge.
        let map = extract_map(&replay, &dir).unwrap();
        assert!(tmf_editor::challenge::challenge_bytes(&std::fs::read(map).unwrap()).is_ok());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Writes an edited C15 replay into `TMF_MT_SAVE_DIR` for `replay-check` (which must still report 48690 ms).
    #[test]
    #[ignore = "needs the test replay and TMF_MT_SAVE_DIR"]
    fn saved_replay_for_replay_check() {
        let (Some(replay), Ok(dir)) = (c15(), std::env::var("TMF_MT_SAVE_DIR")) else { panic!("test replay or TMF_MT_SAVE_DIR missing") };
        let mut rm = ReplayMode::open(&replay, None).unwrap();
        rm.t = 2.0;
        rm.add_track_of(BlockKind::CameraGame, "Camera");
        rm.add_track_of(BlockKind::Text, "Text");
        rm.t = 6.0;
        rm.add_track_of(BlockKind::Fade, "Fade");
        let path = rm.save_in(Path::new(&dir)).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(tmf_replay::clip::read_clip(&bytes).unwrap().as_ref(), Some(&rm.clip));
        println!("saved {}", path.display());
    }
}
