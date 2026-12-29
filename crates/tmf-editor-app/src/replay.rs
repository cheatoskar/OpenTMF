//! Replay editor mode: view a replay with its MediaTracker clip, edit the clip (tracks, blocks, camera keys) and
//! save a valid `.Replay.Gbx` into our own data folder. The replay's embedded map is shown by the normal scene
//! code; the car comes from the re-simulated ghost, the camera from the clip (`tmf-media`).
//!
//! Clip time is race time: at clip time `t` the car is where the ghost is at `t` seconds.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};

use egui::{Color32, Pos2, Rect, RichText, Sense, Vec2};
use glam::{Quat, Vec3};
use tmf_gbx::mediatracker::{Block, Clip, Track};
use tmf_media::edit::{self, BlockKind};
use tmf_media::from_replay;
use tmf_media::{Camera as MediaCamera, CameraState, Context, Frame, Pose};
use tmf_render::Camera;
use tmf_replay::GhostTrack;
use tmf_replay::imported::{self, Imported};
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

/// Fields of `FrameBlockGhost`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GhostInfo {
    pub name: String,
    pub skin: String,
    pub avatar: String,
    /// Race time in seconds; `None`: not finished.
    pub time: Option<f32>,
}

/// Ghosts being read on another thread.
struct Reading {
    files: usize,
    done: Arc<AtomicUsize>,
    result: mpsc::Receiver<(Vec<Imported>, usize)>,
}

/// Text of the game.
pub(crate) const NOT_SAVED: &str = "Could not save the replay!";

/// Leaving the replay editor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Leave {
    #[default]
    Stay,
    /// The question whether to save the film is wanted or open.
    Asked,
    /// The dialog for the file is open; leaving follows once it is written.
    Saving,
    Now,
}

pub struct ReplayMode {
    ghosts: Vec<GhostInfo>,
    /// Every ghost but the replayed run by its node: the others of the replay and those of ghost blocks, whose data stays
    /// here and not in the clip, which each step of undo copies.
    pub(crate) others: HashMap<u32, Imported>,
    /// Name of a ghost's track with `%1`.
    ghost_name: String,
    tries: Vec<PathBuf>,
    reading: Option<Reading>,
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
    pub(crate) leave: Leave,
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
    /// Camera of a clip that has none while it plays or is filmed: the one shown before (analysis of the original executable gives
    /// such a clip a camera block with it).
    pub stand_in: Option<CameraState>,
    /// What the video and picture buttons want of the app.
    pub(crate) order: Option<crate::film::Order>,
    /// A video is being made: how far it is (0..=1).
    pub filming: Option<f32>,
    /// Short path of a finished video, for the message "Video captured to".
    pub captured: Option<String>,
    /// `IsDisplayCarNames`: names over the cars in the 3D view; on from the start (references 01, 02, 05, 10).
    pub show_names: bool,
    /// "Ghost" stands for every name (scripted runs, whose pictures go to others).
    pub neutral_names: bool,
    /// The render camera of [`ReplayMode::shown_camera`].
    pub eye: Option<Camera>,
    /// A dialog reads the keyboard.
    pub takes_keys: bool,
}

/// Writes the replay's embedded map to a new file in our work folder; the caller removes it.
pub fn extract_map(replay: &Path, work_dir: &Path) -> Result<PathBuf, String> {
    let bytes = std::fs::read(replay).map_err(|e| format!("{}: {e}", crate::state::log_path(replay)))?;
    let file = tmf_replay::ReplayFile::parse(&bytes).map_err(|e| format!("{}: {e}", crate::state::log_path(replay)))?;
    if file.embedded_map.is_empty() {
        return Err("the replay carries no map".into());
    }
    std::fs::create_dir_all(work_dir).map_err(|e| e.to_string())?;
    let path = crate::preview::own_file(work_dir, "Replay-Map");
    std::fs::write(&path, &file.embedded_map).map_err(|e| format!("{}: {e}", crate::state::log_path(&path)))?;
    Ok(path)
}

pub fn empty_clip() -> Clip {
    Clip { name: "Replay clip".into(), tracks: Vec::new(), local_player_clip_ent_index: -1 }
}

/// Msgids of the original's names for the tracks of a new replay clip.
const NAMES: [&str; 3] = ["|MediaTrack|Time", "|MediaTrack|Camera", "Ghost:%1"];

/// analysis of the original executable for a replay without a clip of today: that of game version 0.1.9 with
/// tracks for its ghosts, else a new one. The names are msgids until [`ReplayMode::name_tracks`].
fn new_clip(bytes: &[u8], file: &tmf_replay::ReplayFile) -> Option<Clip> {
    let ghosts: Vec<_> = (0..file.ghost_count())
        .filter_map(|n| {
            let g = GhostTrack::from_file_ghost(file, n).ok()?;
            let positions = g.ticks.iter().map(|t| t.position).collect();
            Some(from_replay::Ghost { name: g.player, node: n as u32 + 1, period: g.period_ms as f32 / 1000.0, positions })
        })
        .collect();
    let [time, camera, ghost] = NAMES.map(String::from);
    let names = from_replay::Names { time, camera, ghost };
    if let Ok(Some(mut old)) = tmf_replay::clip::read_old_clip(bytes) {
        from_replay::add_ghosts(&mut old, &ghosts, &names);
        return Some(old);
    }
    // The race end's group if the track has one, else the one of the race.
    let group = tmf_gbx::media_clips(bytes).ok().and_then(|m| m.end_race.or(m.in_game));
    let cell = tmf_media::cell_size(Some(&crate::environment_of_bytes(&file.embedded_map)));
    from_replay::clip(&ghosts, group.as_ref(), cell, &names)
}

fn tries_of(file: &tmf_replay::ReplayFile) -> Vec<PathBuf> {
    #[cfg(feature = "fv")]
    if let (Ok(store), Ok(map)) = (tmf_replay::ReplayStore::open_default(), file.map_info()) {
        return tmf_replay::tries::of_track(&store, &map).into_iter().map(|t| t.0).collect();
    }
    let _ = file;
    Vec::new()
}

/// Moves the data of the ghost blocks out of the clip.
fn take_data(clip: &mut Clip, others: &mut HashMap<u32, Imported>) {
    for b in clip.tracks.iter_mut().flat_map(|t| &mut t.blocks) {
        if let Block::Ghost { ghost_node, inline: true, ghost_raw, .. } = b {
            let raw = std::mem::take(ghost_raw);
            // Unread ones have no car, but are saved as they were.
            let g = Imported::from_block(raw.clone()).unwrap_or_else(|_| Imported { raw, ..Default::default() });
            others.insert(*ghost_node, g);
        }
    }
}

/// The node numbers of ghosts inside blocks are given anew on writing.
fn renumbered(mut clip: Clip) -> Clip {
    let mut inside = Vec::new();
    for b in clip.tracks.iter_mut().flat_map(|t| &mut t.blocks) {
        if let Block::Ghost { ghost_node, inline, .. } = b {
            if *inline {
                inside.push(*ghost_node);
            }
            if let Some(i) = inside.iter().rposition(|n| n == ghost_node) {
                *ghost_node = u32::MAX - 1 - i as u32;
            }
        }
    }
    clip
}

fn car_of(p: tmf_replay::GhostPose) -> tmf_scene::CarState {
    tmf_scene::CarState {
        position: p.position,
        rotation: p.rotation,
        linear_velocity: p.velocity,
        signed_speed: p.speed,
        rpm: p.rpm,
        gear: p.gear,
        wheel_contact: p.wheel_contact,
        ..Default::default()
    }
}

impl ReplayMode {
    pub fn open(replay: &Path, packs: Option<&Path>) -> Result<ReplayMode, String> {
        let bytes = std::fs::read(replay).map_err(|e| format!("{}: {e}", crate::state::log_path(replay)))?;
        let file = tmf_replay::ReplayFile::parse(&bytes).map_err(|e| format!("{}: {e}", crate::state::log_path(replay)))?;
        let own = tmf_replay::clip::read_clip(&bytes).map_err(|e| e.to_string())?;
        let (mut clip, note) = match own.or_else(|| new_clip(&bytes, &file)) {
            Some(c) => (c, String::new()),
            None => (empty_clip(), "the replay has no ghost samples".to_string()),
        };
        #[cfg(not(feature = "fv"))]
        let _ = packs;
        #[cfg(feature = "fv")]
        let loader = packs.map(|p| tmf_replay::GhostLoader::spawn(p.to_path_buf(), replay.to_path_buf()));
        let seconds = |ms: u32| ms as f32 / 1000.0;
        let ghosts = file.ghosts().map(|g| GhostInfo { name: g.nickname.clone(), skin: g.skins.first().cloned().unwrap_or_default(), avatar: g.avatar.clone(), time: g.race_time_ms.map(seconds) }).collect();
        let mut others: HashMap<u32, Imported> = (1..file.ghost_count()).filter_map(|n| Some((n as u32 + 1, Imported::in_replay(&file, n).ok()?))).collect();
        take_data(&mut clip, &mut others);
        Ok(ReplayMode {
            ghosts,
            others,
            ghost_name: NAMES[2].into(),
            tries: tries_of(&file),
            reading: None,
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
            leave: Leave::Stay,
            ghost_framed: false,
            auto_fit: true,
            notice: None,
            modal: false,
            escape: false,
            fullscreen: false,
            stand_in: None,
            order: None,
            filming: None,
            captured: None,
            show_names: true,
            neutral_names: false,
            eye: None,
            takes_keys: false,
        })
    }

    /// What the inspector says about the ghost with node index `node`.
    pub fn ghost_info(&self, node: u32) -> Option<GhostInfo> {
        let own = self.ghosts.get(node.checked_sub(1)? as usize).cloned();
        own.or_else(|| self.others.get(&node).map(|g| GhostInfo { name: g.name.clone(), skin: g.skin.clone(), avatar: g.avatar.clone(), time: g.race_time_ms.map(|ms| ms as f32 / 1000.0) }))
    }

    /// Place, name and avatar of the cars at the playhead, the replayed run first; not the car a game camera looks after
    /// (`PlayerInfosUpdate`, analysis of the original executable).
    pub(crate) fn named_cars(&self) -> Vec<(Vec3, &str, &str)> {
        let frame = self.frame();
        let followed = self.preview_camera && matches!(frame.camera, Some(MediaCamera::Game { .. }));
        let own = self.pose().zip(self.ghosts.first()).filter(|_| !followed).map(|(p, g)| (Vec3::from_array(p.position), g.name.as_str(), g.avatar.as_str()));
        let others = frame.ghosts.iter().filter_map(|g| {
            let o = self.others.get(&g.ghost_node)?;
            let p = o.path.pose_at(f64::from(g.ghost_time) * 1000.0)?;
            Some((Vec3::from_array(p.position), o.name.as_str(), o.avatar.as_str()))
        });
        own.into_iter().chain(others).collect()
    }

    /// What preview and video show: the clip from its first to its last block (analysis of the original executable), the whole run
    /// for an empty one.
    pub fn span(&self) -> (f32, f32) {
        let end = self.clip.duration();
        if end <= 0.0 {
            return (0.0, self.duration());
        }
        let start = self.clip.tracks.iter().flat_map(|t| &t.blocks).map(|b| b.range().0).fold(end, f32::min).max(0.0);
        if end > start { (start, end) } else { (0.0, end) }
    }

    /// Looks through the clip's camera; a clip without one gets the camera shown now.
    pub(crate) fn look_through_clip(&mut self) {
        let camera = |b: &Block| matches!(b, Block::CameraCustom { .. } | Block::CameraPath { .. } | Block::CameraGame { .. } | Block::CameraOrbital { .. });
        let has = self.clip.tracks.iter().flat_map(|t| &t.blocks).any(camera);
        self.stand_in = self.shown_camera.filter(|_| !has);
        self.preview_camera = true;
    }

    /// `ButPreview`.
    pub fn start_preview(&mut self) {
        self.look_through_clip();
        self.t = self.span().0;
        self.playing = true;
        self.speed = 1.0;
        self.fullscreen = true;
    }

    pub(crate) fn reading_attempts(&self) -> bool {
        self.reading.is_some()
    }

    /// Replays of the attempts on this track.
    pub fn tries(&self) -> &[PathBuf] {
        &self.tries
    }

    /// analysis of the original executable: a track for each ghost of the replay, whatever its track.
    pub fn import_ghosts(&mut self, path: &Path) -> Result<(), String> {
        let ghosts = Imported::read(path).map_err(|e| e.to_string())?;
        self.checkpoint();
        self.add_ghosts(ghosts);
        Ok(())
    }

    /// Own addition: every attempt on this track; they join the clip when all are read ([`ReplayMode::poll`]).
    pub fn import_tries(&mut self) {
        if self.reading.is_some() || self.tries.is_empty() {
            return;
        }
        let (files, done) = (self.tries.clone(), Arc::new(AtomicUsize::new(0)));
        let (tx, result) = mpsc::channel();
        self.reading = Some(Reading { files: files.len(), done: done.clone(), result });
        std::thread::spawn(move || tx.send(imported::read_all(&files, &done)));
    }

    /// The first `n` attempts at once, for scripts and measurements; how many joined.
    pub fn import_tries_now(&mut self, n: usize) -> usize {
        let files = &self.tries[..n.min(self.tries.len())];
        let (ghosts, _) = imported::read_all(files, &AtomicUsize::new(0));
        self.checkpoint();
        let joined = ghosts.len();
        self.add_ghosts(ghosts);
        joined
    }

    /// analysis of the original executable (from 0 to the end of the samples), `InsertTrack`, nothing chosen.
    fn add_ghosts(&mut self, ghosts: Vec<Imported>) {
        for (node, g) in (self.free_node()..).zip(ghosts) {
            let block = Block::Ghost { start: 0.0, end: g.path.duration(), ghost_node: node, inline: true, offset: 0.0, ghost_raw: Vec::new() };
            self.clip.tracks.push(Track { name: self.ghost_name.replace("%1", &g.name), keep_playing: false, blocks: vec![block], extra: [0, 0] });
            self.others.insert(node, g);
        }
        self.selected = None;
    }

    /// Ghosts stay in `others` when their track goes (undo), so every number above them is free.
    fn free_node(&self) -> u32 {
        self.others.keys().copied().max().unwrap_or(0).max(self.ghosts.len() as u32) + 1
    }

    /// The clip as a file holds it.
    fn full_clip(&self) -> Clip {
        let mut clip = self.clip.clone();
        for b in clip.tracks.iter_mut().flat_map(|t| &mut t.blocks) {
            if let Block::Ghost { ghost_node, inline: true, ghost_raw, .. } = b
                && let Some(g) = self.others.get(ghost_node)
            {
                ghost_raw.clone_from(&g.raw);
            }
        }
        clip
    }

    /// The cars of the ghost blocks at the playhead, without the replayed run. A run that is over has none.
    pub fn other_cars(&self) -> impl Iterator<Item = tmf_scene::CarState> {
        let ghosts = if self.others.is_empty() { Vec::new() } else { self.frame().ghosts };
        ghosts.into_iter().filter_map(|g| self.others.get(&g.ghost_node)?.path.pose_at(f64::from(g.ghost_time) * 1000.0)).map(car_of)
    }

    /// Puts the names of [`new_clip`]'s tracks into the game's language.
    pub fn name_tracks(&mut self, tr: impl Fn(&str) -> String) {
        let [time, camera, ghost] = NAMES;
        self.ghost_name = tr(ghost);
        let prefix = ghost.trim_end_matches("%1");
        for t in self.clip.tracks.iter_mut().chain(&mut self.saved.tracks) {
            let is_ghost = matches!(t.blocks.first(), Some(Block::Ghost { .. }));
            if t.name == time || t.name == camera {
                t.name = tr(&t.name);
            } else if let Some(n) = t.name.strip_prefix(prefix).filter(|_| is_ghost) {
                t.name = tr(ghost).replace("%1", n);
            }
        }
    }

    pub fn dirty(&self) -> bool {
        self.clip != self.saved
    }

    /// Leaves, or asks first: `asks`, somebody can answer. Own addition: whether the original asks here is not known, its
    /// texts have the question.
    pub(crate) fn leave_or_ask(&mut self, asks: bool) {
        self.leave = if asks && self.dirty() { Leave::Asked } else { Leave::Now };
        self.end_preview();
    }

    fn end_preview(&mut self) {
        if std::mem::take(&mut self.fullscreen) {
            self.playing = false;
            self.stand_in = None;
        }
    }

    pub fn ghost_duration(&self) -> f32 {
        self.ghost.as_ref().map_or(0.0, |g| g.duration_ms() as f32 / 1000.0)
    }

    pub fn duration(&self) -> f32 {
        self.clip.duration().max(self.ghost_duration()).max(1.0)
    }

    /// Takes the ghost when its re-simulation finished.
    pub fn poll(&mut self) {
        if let Some(r) = &self.reading {
            match r.result.try_recv() {
                Ok((ghosts, bad)) => {
                    self.reading = None;
                    self.status = format!("{} attempts loaded, {bad} not readable", ghosts.len());
                    self.notice = ghosts.is_empty().then_some("Could not import replay tracks");
                    if !ghosts.is_empty() {
                        self.checkpoint();
                        self.add_ghosts(ghosts);
                    }
                }
                Err(mpsc::TryRecvError::Empty) => self.status = format!("reading attempts {}/{}", r.done.load(Ordering::Relaxed), r.files),
                Err(mpsc::TryRecvError::Disconnected) => self.reading = None,
            }
        }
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
            let end = if self.fullscreen { self.span().1 } else { self.duration() };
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
        Context { player: self.pose().map(|p| Pose { position: p.position, rotation: p.rotation }), follow_targets: true }
    }

    pub fn frame(&self) -> Frame<'_> {
        tmf_media::evaluate(&self.clip, self.t, &self.context())
    }

    /// The car of the ghost as a render state.
    pub fn car_state(&self) -> Option<tmf_scene::CarState> {
        self.pose().map(car_of)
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
        let shaken = |cam: Camera| frame.shake.as_ref().map_or(cam, |s| cam.shaken(s.offset, s.angles));
        match frame.camera.or(self.stand_in.map(MediaCamera::Free))? {
            MediaCamera::Free(state) => Some((shaken(Self::render_camera(&state, aspect)), state)),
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
                Some((shaken(cam), state))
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
    /// message "There is already a key here". Camera keys take the shown camera, other keys the values the
    /// inspector shows at the cursor. Returns the block and the new key's index.
    pub fn insert_key(&mut self, track: usize) -> Option<(usize, usize)> {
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
            _ => edit::insert_key(b, t),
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
        let name = self.source.file_name().and_then(|n| n.to_str()).unwrap_or("Replay");
        let stem = crate::filedlg::stem(name, crate::filedlg::REPLAY).unwrap_or(name);
        let path = own_or_free(dir, stem, &[Some(&self.source), self.saved_path.as_ref()]);
        self.save_to(&path)?;
        Ok(path)
    }

    pub fn save_to(&mut self, path: &Path) -> Result<(), String> {
        let full = self.full_clip();
        let clip = (!full.tracks.is_empty()).then_some(&full);
        let out = tmf_replay::clip::with_clip(&self.bytes, clip).map_err(|e| e.to_string())?;
        let back = tmf_replay::clip::read_clip(&out).map_err(|e| e.to_string())?;
        if back.map(renumbered) != clip.cloned().map(renumbered) {
            return Err("saved file does not read back with the same clip".into());
        }
        crate::state::write_whole(path, &out).map_err(|e| format!("{}: {e}", crate::state::log_path(path)))?;
        self.saved = self.clip.clone();
        self.saved_path = Some(path.to_path_buf());
        self.status = format!("saved {}", crate::state::log_path(path));
        Ok(())
    }

    /// Writes the clip as a `.Clip.Gbx` without the ghosts. The original (analysis of the original executable) puts them in too.
    pub fn export_clip(&self, path: &Path) -> Result<(), String> {
        let mut clip = self.clip.clone();
        clip.tracks.retain(|t| !t.blocks.iter().any(|b| matches!(b, Block::Ghost { .. })));
        let bytes = tmf_gbx::write_clip_file(&clip).map_err(|e| e.to_string())?;
        crate::state::write_whole(path, &bytes).map_err(|e| format!("{}: {e}", crate::state::log_path(path)))
    }

    /// analysis of the original executable: the file's tracks join the clip.
    pub fn import_clip(&mut self, path: &Path) -> Result<(), String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", crate::state::log_path(path)))?;
        let mut clip = tmf_gbx::media_clips(&bytes).map_err(|e| e.to_string())?.root.ok_or("no clip in the file")?;
        clip.tracks.retain(|t| !t.blocks.iter().any(|b| matches!(b, Block::Ghost { inline: false, .. })));
        self.checkpoint();
        let mut node = self.free_node();
        for b in clip.tracks.iter_mut().flat_map(|t| &mut t.blocks) {
            if let Block::Ghost { ghost_node, .. } = b {
                *ghost_node = node;
                node += 1;
            }
        }
        take_data(&mut clip, &mut self.others);
        self.clip.tracks.append(&mut clip.tracks);
        self.selected = None;
        Ok(())
    }

    pub fn on_key(&mut self, code: KeyCode, ctrl: bool, shift: bool) {
        // Escape leaves the preview; whether playback goes on afterwards is not known, it stops here.
        if self.fullscreen {
            if code == KeyCode::Escape {
                self.end_preview();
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
                    self.notice = Some(NOT_SAVED);
                }
            }
            KeyCode::Escape => self.want_quit = true,
            _ => {}
        }
    }
}

/// `<stem>.Replay.Gbx`; beside a file of that name that is none of `own` the first free `<stem> (2).Replay.Gbx`.
fn own_or_free(dir: &Path, stem: &str, own: &[Option<&PathBuf>]) -> PathBuf {
    let named = |n: usize| dir.join(if n == 1 { format!("{stem}{}", crate::filedlg::REPLAY) } else { format!("{stem} ({n}){}", crate::filedlg::REPLAY) });
    (1..).map(named).find(|p| own.contains(&Some(p)) || !p.exists()).unwrap_or_else(|| named(1))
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
        assert!(!rm.clip.tracks.is_empty() && !rm.dirty());
        rm.clear_clip();
        rm.t = 5.0;
        rm.shown_camera = Some(CameraState { position: [1.0, 2.0, 3.0], rotation: tmf_media::rotation_from_pyr([0.1, 0.5, 0.0]), fov: 70.0, anchor_visible: true });
        assert_eq!(rm.insert_key(0), None, "no track, no key");
        rm.add_track_of(BlockKind::CameraCustom, "Camera");
        assert_eq!(rm.clip.tracks.len(), 1);
        rm.t = 6.5;
        assert_eq!(rm.insert_key(0), Some((0, 1)));
        assert_eq!(tmf_media::overview::key_count(&rm.clip.tracks[0].blocks[0]), 3, "start, end and the new key");
        rm.t = 6.55;
        assert_eq!(rm.insert_key(0), None, "KeyInsert keeps 0.1 s to the next key");
        assert_eq!(rm.notice, Some("There is already a key here"));
        rm.t = 9.0;
        assert_eq!(rm.insert_key(0), None, "no block under the cursor");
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
        // Saving over a file leaves the old one whole until the new one is.
        let (link, clip) = (dir.join("link"), dir.join("c.Clip.Gbx"));
        std::fs::hard_link(&path, &link).unwrap();
        rm.clear_clip();
        rm.save_to(&path).unwrap();
        assert!(std::fs::read(&link).unwrap() == bytes && std::fs::read(&path).unwrap() != bytes);
        std::fs::write(&clip, b"old").unwrap();
        std::fs::remove_file(&link).unwrap();
        std::fs::hard_link(&clip, &link).unwrap();
        rm.export_clip(&clip).unwrap();
        assert!(std::fs::read(&link).unwrap() == b"old" && std::fs::read(&clip).unwrap() != b"old");
        // The map the scene code opens is a valid challenge.
        let map = extract_map(&replay, &dir).unwrap();
        assert_ne!(map, extract_map(&replay, &dir).unwrap(), "two editors at once");
        assert!(tmf_editor::challenge::challenge_bytes(&std::fs::read(map).unwrap()).is_ok());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn another_film_of_the_same_name_keeps_its_file() {
        let dir = std::env::temp_dir().join(format!("tmf-replay-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let [first, second] = ["A.Replay.Gbx", "A (2).Replay.Gbx"].map(|n| dir.join(n));
        assert_eq!(own_or_free(&dir, "A", &[None, None]), first);
        std::fs::write(&first, b"film").unwrap();
        assert_eq!(own_or_free(&dir, "A", &[None, None]), second);
        assert_eq!(own_or_free(&dir, "A", &[Some(&first), None]), first, "opened from there");
        std::fs::write(&second, b"film").unwrap();
        assert_eq!(own_or_free(&dir, "A", &[None, Some(&second)]), second, "saved a second time");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The clip the original shows for this track (reference images 01, 28 and 29): time, camera, the cameras of the
    /// track's zones one after the other, the ghost.
    #[test]
    #[ignore = "needs the test replay"]
    fn a_replay_without_a_clip_gets_the_original_tracks() {
        let mut rm = ReplayMode::open(&c15().expect("test replay missing"), None).unwrap();
        rm.name_tracks(|s| if s == "|MediaTrack|Time" { "Zeit".into() } else { s.into() });
        let t = &rm.clip.tracks;
        for t in t {
            println!("{} {:?}", t.name, t.blocks.iter().map(Block::range).collect::<Vec<_>>());
        }
        assert_eq!(t.len(), 16);
        assert_eq!(t[0].name, "Zeit");
        assert!(matches!(t[1].blocks[..], [Block::CameraGame { .. }]) && matches!(t[15].blocks[..], [Block::Ghost { ghost_node: 1, .. }]));
        let end = t[0].blocks[0].range().1;
        // analysis of the original executable: all recorded positions, which go on after the finish at 48.69 s.
        assert!((end - 49.4).abs() < 0.05, "{end}");
        let cams: Vec<_> = t[2..15].iter().map(|t| t.blocks[0].range()).collect();
        assert!(cams.windows(2).all(|w| w[0].1 <= w[1].0 + 0.01), "{cams:?}");
        assert!(!rm.dirty());
    }

    /// Every replay of game version 0.1.9 in the campaigns (`TMr.6`): track, clip, cars, the exported clip, the saved replay.
    #[test]
    #[ignore = "needs the campaign replays"]
    fn replays_of_older_game_versions_open_like_others() {
        fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
            for p in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
                if p.is_dir() {
                    walk(&p, out);
                } else if p.to_string_lossy().to_ascii_lowercase().ends_with(".replay.gbx") {
                    out.push(p);
                }
            }
        }
        let mut all = Vec::new();
        let packs = tmf_paths::find_packs(None).expect("packs");
        walk(&tmf_paths::game_dir_of(&packs).join("GameData/Tracks"), &mut all);
        let dir = std::env::temp_dir().join(format!("tmf-replay-old-{}", std::process::id()));
        let (mut old, mut zones, mut own_clips, mut refused, mut wrong) = (0, 0, 0, Vec::new(), Vec::new());
        for f in &all {
            let file = tmf_replay::ReplayFile::read_path(f).unwrap();
            if file.body_chunk_ids.last() != Some(&0x0309_3004) {
                continue;
            }
            old += 1;
            let mut check = || -> Result<(), String> {
                let map = std::fs::read(extract_map(f, &dir)?).map_err(|e| e.to_string())?;
                let raw = tmf_editor::challenge::challenge_bytes(&map).map_err(|e| format!("track: {e}"))?;
                let track = tmf_editor::Challenge::parse(&raw).map_err(|e| format!("track: {e}"))?;
                tmf_editor::map::Map::from_challenge(track).to_bytes().map_err(|e| format!("track written: {e}"))?;
                tmf_gbx::media_clips(&std::fs::read(f).unwrap()).map_err(|e| format!("zones: {e}"))?;
                let mut rm = ReplayMode::open(f, None)?;
                let own = tmf_replay::clip::read_old_clip(&rm.bytes).map_err(|e| e.to_string())?;
                let (time, camera) = if own.is_some() { (1, 0) } else { (0, 1) };
                own_clips += usize::from(own.is_some());
                let tracks = &rm.clip.tracks;
                let ghosts = tracks.iter().filter(|t| matches!(t.blocks[..], [Block::Ghost { .. }])).count();
                zones += usize::from(tracks.len() > 2 + ghosts);
                if ghosts != file.ghost_count() || !matches!(tracks[time].blocks[..], [Block::Time { .. }]) || !matches!(tracks[camera].blocks[..], [Block::CameraGame { .. }]) {
                    return Err(format!("{} tracks for {} ghosts", tracks.len(), file.ghost_count()));
                }
                rm.ghost = Some(GhostTrack::from_file_ghost(&file, 0).map_err(|e| e.to_string())?);
                rm.t = 2.0;
                if rm.other_cars().count() != ghosts - 1 || rm.car_state().is_none() || rm.clip_camera(1.5).is_none() {
                    return Err("cars or camera missing".into());
                }
                rm.add_track_of(BlockKind::Text, "Text");
                let clip = dir.join("Old.Clip.Gbx");
                rm.export_clip(&clip)?;
                rm.import_clip(&clip)?;
                let path = dir.join("Old.Replay.Gbx");
                let _ = std::fs::remove_file(&path);
                if rm.save_to(&path).is_err() {
                    refused.push(f.file_name().unwrap().to_owned());
                    return if path.exists() || !rm.dirty() { Err("a file in spite of the refusal".into()) } else { Ok(()) };
                }
                let back = ReplayMode::open(&path, None)?;
                if back.clip != rm.clip || back.others.len() != rm.others.len() {
                    return Err("another clip in the saved file".into());
                }
                Ok(())
            };
            if let Err(e) = check() {
                wrong.push(format!("{}: {e}", f.display()));
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        println!("{old} old replays of {}, {zones} with clips of the track's zones, not saved: {refused:?}", all.len());
        assert!(wrong.is_empty(), "{} wrong: {wrong:#?}", wrong.len());
        assert!(old > 100 && refused.len() <= 1);
        // The clips of their tracks lie in chunks of that time, too.
        assert!(zones > 20, "{zones}");
        assert_eq!(own_clips, 1, "Bench.Replay.Gbx");
    }

    #[test]
    fn a_file_that_is_no_replay_does_not_open() {
        let path = std::env::temp_dir().join(format!("tmf-no-replay-{}.Replay.Gbx", std::process::id()));
        for bytes in [&b""[..], b"GBX", &[0x5A; 4096]] {
            std::fs::write(&path, bytes).unwrap();
            assert!(ReplayMode::open(&path, None).is_err());
        }
        std::fs::remove_file(&path).unwrap();
    }

    /// A ghost of another replay and a hundred attempts: tracks, cars, the file and its way back.
    #[test]
    #[ignore = "needs the test replay"]
    fn imported_ghosts_drive_and_come_back_from_the_file() {
        let replay = c15().expect("test replay missing");
        let dir = std::env::temp_dir().join(format!("tmf-ghost-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut rm = ReplayMode::open(&replay, None).unwrap();
        rm.name_tracks(|s| s.replace("Ghost:", "Geist:"));
        let before = rm.clip.tracks.len();
        assert!(rm.import_ghosts(&dir.join("none.Replay.Gbx")).is_err() && !rm.dirty());
        rm.import_ghosts(&replay).unwrap();
        assert_eq!(rm.clip.tracks.len(), before + 1);
        let [Block::Ghost { start: 0.0, end, inline: true, .. }] = rm.clip.tracks[before].blocks[..] else { panic!("no ghost block") };
        let own = rm.clip.tracks[before - 1].blocks[0].range().1;
        assert!((end - own).abs() < 1e-3, "{end} {own}");
        assert!(rm.clip.tracks[before].name.starts_with("Geist:"));
        rm.t = 20.0;
        let car = rm.other_cars().next().expect("a car");
        assert_eq!(rm.other_cars().count(), 1);
        let recorded = GhostTrack::from_recorded_samples(&replay).unwrap().pose_at(20_000.0).unwrap();
        assert!((Vec3::from(car.position) - Vec3::from(recorded.position)).length() < 1e-3);
        assert!(Quat::from_array(car.rotation).dot(Quat::from_array(recorded.rotation)).abs() > 0.9999);
        rm.t = end + 0.5;
        assert_eq!(rm.other_cars().count(), 0, "over");
        rm.undo();
        assert_eq!(rm.clip.tracks.len(), before);
        rm.redo();

        rm.tries = vec![replay.clone(); 100];
        rm.tries.push(dir.join("none.Replay.Gbx"));
        rm.import_tries();
        while rm.reading.is_some() {
            rm.poll();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(rm.clip.tracks.len(), before + 101, "{}", rm.status);
        rm.t = 20.0;
        assert_eq!(rm.other_cars().count(), 101);

        let path = rm.save_in(&dir).unwrap();
        let mut back = ReplayMode::open(&path, None).unwrap();
        assert_eq!(back.clip.tracks.len(), before + 101);
        assert_eq!(renumbered(back.clip.clone()), renumbered(rm.clip.clone()));
        back.t = 20.0;
        let there = back.other_cars().next().unwrap();
        assert_eq!(there.position, car.position);
        // The replayed run and with it the time are untouched.
        let file = tmf_replay::ReplayFile::read_path(&path).unwrap();
        assert_eq!((file.ghost_count(), file.ghost.race_time_ms), (1, Some(48_690)));
        let again = back.save_in(&dir.join("again")).unwrap();
        assert_eq!(std::fs::read(&again).unwrap(), std::fs::read(&path).unwrap(), "saving again changes nothing");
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
