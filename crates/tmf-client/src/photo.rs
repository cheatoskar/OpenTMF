//! TMVS photo mode (TM Vibrant Shaders src/photo.cpp, photoauto.h, overlay.cpp:416-544; MIT): F6 on and off, the HUD
//! gone, zoom, the free camera (the game's own, key 7). Only with a TMVS pack running: the original has no photo mode.
//! The game goes on and keeps its keys ("pause the replay while it renders", menu.cpp:2831). The panel belongs to the
//! TMVS plugin.

use crate::camera::CamMode;
use crate::gfx::{Compare, Gfx, SceneView, Screenshot};
use crate::{App, Phase};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use tmf_render::shaderpack::{tmvs_host_index, Input, Pack, State, TmvsValues, Value};
use tmf_plugins::abi::{
    OTMF_PHOTO_ACTIVE, OTMF_PHOTO_AVAILABLE, OTMF_PHOTO_BUSY, OTMF_PHOTO_FOCUS_SET, OTMF_PHOTO_SPLIT, OTMF_PHOTO_SWAP, OtmfPhotoState,
};
use tmf_plugins::photo::{Command, OtherLook};
use tmf_render::{ActivePack, PhotoView, PlainPhoto};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::{KeyCode, PhysicalKey};

/// photoauto.h `RaceKind` as this client knows it. The client has no online mode yet; `Net` keeps the gate complete.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RaceKind {
    /// No race: menu, loading, a replay watched.
    None,
    Solo,
    #[cfg_attr(not(test), allow(dead_code))]
    Net,
}

/// photoauto.h `AutoGate`: photo mode follows the free camera by itself only offline.
#[derive(Default)]
struct AutoGate {
    online: bool,
    no_map: Option<Instant>,
    no_race: Option<Instant>,
}

impl AutoGate {
    const MENU: Duration = Duration::from_millis(5000);
    const NO_RACE: Duration = Duration::from_millis(2000);

    fn update(&mut self, now: Instant, map_open: bool, race: RaceKind) -> bool {
        if map_open {
            self.no_map = None;
        } else if now - *self.no_map.get_or_insert(now) >= Self::MENU {
            self.online = false;
        }
        if race != RaceKind::None || !map_open {
            self.no_race = None;
        } else {
            self.no_race.get_or_insert(now);
        }
        match race {
            RaceKind::Net => self.online = true,
            RaceKind::Solo => self.online = false,
            RaceKind::None => {}
        }
        if self.online || !map_open {
            return false;
        }
        race == RaceKind::Solo || self.no_race.is_some_and(|t| now - t >= Self::NO_RACE)
    }
}

/// photoauto.h `wanted`: F6 wins everywhere, else the free camera with PhotoAuto where the gate allows it.
fn wanted(manual: Option<bool>, auto: bool, free_cam: bool, auto_allowed: bool) -> bool {
    manual.unwrap_or(auto && free_cam && auto_allowed)
}

/// photo.cpp:59: TAA, GI and the bounce light build up over a few frames after the projection changed.
const SETTLE_FRAMES: u32 = 12;
/// photo.cpp:596: cropped off every side of a tile (screen effects need room).
const MARGIN: f32 = 0.08;

/// A large photo in the making (photo.cpp:39-56): `n` x `n` tiles, row by row, top left first.
#[derive(Default)]
struct Tiles {
    n: u32,
    tile: u32,
    settle: u32,
    /// The screen, once the first frame after the request came.
    size: Option<(u32, u32)>,
    margin: (u32, u32),
    inner: (u32, u32),
    rgba: Vec<u8>,
}

enum Job {
    Single,
    Tiles(Tiles),
}

impl Tiles {
    fn new(n: u32) -> Tiles {
        Tiles { n: n.clamp(2, 4), ..Default::default() }
    }

    /// The screen size is known: room for the whole photo.
    fn begin(&mut self, (w, h): (u32, u32)) -> Result<(), &'static str> {
        self.margin = ((w as f32 * MARGIN) as u32, (h as f32 * MARGIN) as u32);
        self.inner = (w - 2 * self.margin.0, h - 2 * self.margin.1);
        let bytes = self.inner.0 as usize * self.inner.1 as usize * (self.n * self.n) as usize * 4;
        self.rgba.try_reserve_exact(bytes).map_err(|_| "not enough memory")?;
        self.rgba.resize(bytes, 0);
        self.size = Some((w, h));
        Ok(())
    }

    /// photo.cpp:400-410: this tile's part of the view fills the screen, its margin included.
    fn projection(&self) -> glam::Mat4 {
        let Some((w, h)) = self.size else { return glam::Mat4::IDENTITY };
        let n = self.n as f32;
        let (i, j) = ((self.tile % self.n) as f32, (self.tile / self.n) as f32);
        let (sx, sy) = (n * self.inner.0 as f32 / w as f32, n * self.inner.1 as f32 / h as f32);
        let (cx, cy) = (-1.0 + (2.0 * i + 1.0) / n, 1.0 - (2.0 * j + 1.0) / n);
        let mut m = glam::Mat4::from_scale(glam::Vec3::new(sx, sy, 1.0));
        m.w_axis = glam::Vec4::new(-sx * cx, -sy * cy, 0.0, 1.0);
        m
    }

    /// Copies the tile's inner part into the photo; `true` after the last one.
    fn put(&mut self, shot: &Screenshot) -> bool {
        let (iw, ih) = (self.inner.0 as usize, self.inner.1 as usize);
        let (i, j) = ((self.tile % self.n) as usize, (self.tile / self.n) as usize);
        let pitch = iw * self.n as usize * 4;
        for y in 0..ih {
            let src = ((y + self.margin.1 as usize) * shot.width as usize + self.margin.0 as usize) * 4;
            let dst = (j * ih + y) * pitch + i * iw * 4;
            self.rgba[dst..dst + iw * 4].copy_from_slice(&shot.rgba[src..src + iw * 4]);
        }
        self.settle = 0;
        self.tile += 1;
        self.tile == self.n * self.n
    }
}

/// clips/race.cpp:460-487 `captureStem`: "A03-Race 2026-11-30 19-12-05"; `None` without a map name.
fn file_stem(map: &str, t: [u32; 6]) -> Option<String> {
    let safe: String = map.chars().map(|c| if (c as u32) < 32 || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
    let mut name = safe.trim_end_matches([' ', '.']).trim_start_matches(' ');
    if name.is_empty() {
        return None;
    }
    if name.len() > 80 {
        name = &name[..(0..=80).rev().find(|&k| name.is_char_boundary(k)).unwrap_or(0)];
    }
    Some(format!("{name} {:04}-{:02}-{:02} {:02}-{:02}-{:02}", t[0], t[1], t[2], t[3], t[4], t[5]))
}

/// photo.cpp:130-151: after the map and the time (" (2)" ... when taken), else photo_000 on. `last`: a file that may
/// still be being written.
fn photo_path(dir: &Path, stem: Option<&str>, last: Option<&Path>) -> PathBuf {
    let taken = |p: &Path| p.exists() || last == Some(p);
    match stem {
        Some(s) => std::iter::once(format!("{s}.png")).chain((2..).map(|n| format!("{s} ({n}).png"))).map(|n| dir.join(n)).find(|p| !taken(p)),
        None => (0..).map(|n| dir.join(format!("photo_{n:03}.png"))).find(|p| !taken(p)),
    }
    .expect("endless")
}

/// What the frame looks like to [`Photo::begin_frame`].
#[derive(Clone, Copy)]
struct FrameIn {
    now: Instant,
    /// A TMVS pack runs and a race or replay of one player is on screen.
    allowed: bool,
    map_open: bool,
    free_cam: bool,
    race: RaceKind,
}

pub struct Photo {
    /// The running shader packs as the plugin host set them.
    packs: Vec<ActivePack>,
    /// `tmvs.*` values of the packs; `None`: no TMVS pack runs.
    values: Option<TmvsValues>,
    manual: Option<bool>,
    was_free: bool,
    gate: AutoGate,
    active: bool,
    zoom: f32,
    /// The clicked focus point in uv of the picture.
    focus: Option<[f32; 2]>,
    /// The pack's `tmvs.PhotoDof` as last seen, and the amount in use: the wheel changes it here, the plugin there.
    dof_key: f32,
    dof: f32,
    /// The adjustment the renderer's packs carry now.
    sent: Option<Adjust>,
    job: Option<Job>,
    /// Shift+F6: the game's image on one side of a line, 0..1 from the left.
    split: bool,
    split_at: f32,
    /// The other side is on the right (photo.cpp:46).
    split_swap: bool,
    /// The other side's look; `None`: the game's image (photo.cpp:47).
    split_look: Option<OtherLook>,
    /// The packs with that look, read once.
    other: Option<Vec<ActivePack>>,
    other_sent: bool,
    /// The last photo's file.
    last: Option<PathBuf>,
    status: Arc<Mutex<Status>>,
    pointer: [f32; 2],
    ctrl: bool,
    shift: bool,
}

/// photo.cpp:61-71: a message below the camera's settings, until replaced without an end.
#[derive(Debug, Default)]
struct Status {
    text: String,
    until: Option<Instant>,
}

fn set_status(status: &Mutex<Status>, text: impl Into<String>, seconds: u64) {
    let until = (seconds > 0).then(|| Instant::now() + Duration::from_secs(seconds));
    *status.lock().unwrap_or_else(PoisonError::into_inner) = Status { text: text.into(), until };
}

/// photo.cpp:573 `adjust`: the look of a photo.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Adjust {
    dof: f32,
    /// Metres; 0 while nothing is measured (the pack then measures the usual spot itself).
    focus_distance: f32,
    /// A tile of a large photo: the factor on the blur's size, which is measured in pixels.
    tiles: Option<f32>,
}

fn put(pack: &Pack, st: &mut State, name: &str, v: f32) {
    // Straight into the state: TMVS does not hold these to the sliders' ranges.
    if let Some(k) = pack.param_index(name) {
        match &mut st.values[k] {
            Value::Float(f) => *f = v,
            Value::Int(i) => *i = v as i32,
            Value::Vec4(_) => {}
        }
    }
}

impl Adjust {
    fn apply(&self, pack: &Pack, st: &mut State) {
        // Stills: the most of every effect, and no smear of a moving camera.
        put(pack, st, "Quality", 2.0);
        put(pack, st, "MotionBlur", 0.0);
        put(pack, st, "Spray", 0.0);
        put(pack, st, "DepthOfField", self.dof);
        // A pack that reads the chain's `focus` gets the clicked point there (`FrameIn::focus_point`).
        let own = pack.passes.iter().any(|p| p.inputs.contains(&Input::Focus));
        put(pack, st, "FocusDistance", if self.dof > 0.0 && !own { self.focus_distance } else { 0.0 });
        // plugin.cpp:6254: the replay-only switch does not count in photo mode.
        put(pack, st, "CinematicOnlyInReplays", 0.0);
        let Some(factor) = self.tiles else { return };
        // Effects of the whole frame would repeat in every tile.
        for name in ["Vignette", "FilmGrain", "ChromaticAberration", "LensFlare", "GodRays", "TAAJitter"] {
            put(pack, st, name, 0.0);
        }
        if let Some(Value::Float(b)) = pack.get(st, "BokehSize") {
            put(pack, st, "BokehSize", b * factor);
        }
        // `in.freeze` (pipeline.cpp:4268): the exposure stays as measured before; the pack's meter keeps its target.
        for (off, p) in st.pass_off.iter_mut().zip(&pack.passes) {
            *off |= p.name == "exposure-meter";
        }
    }
}

/// photo.cpp:271: the depth of field amount as an aperture, 1 = f/1.4, 0 = f/16.
fn f_number(dof: f32) -> f32 {
    1.4 * (16.0f32 / 1.4).powf(1.0 - dof.clamp(0.0, 1.0))
}

impl Default for Photo {
    fn default() -> Self {
        Photo {
            packs: Vec::new(),
            values: None,
            manual: None,
            was_free: false,
            gate: AutoGate::default(),
            active: false,
            zoom: 1.0,
            focus: None,
            dof_key: f32::NAN,
            dof: 0.5,
            sent: None,
            job: None,
            split: false,
            split_at: 0.5,
            split_swap: false,
            split_look: None,
            other: None,
            other_sent: false,
            last: None,
            status: Arc::default(),
            pointer: [0.0; 2],
            ctrl: false,
            shift: false,
        }
    }
}

fn adjusted(packs: &[ActivePack], adjust: Option<Adjust>) -> Vec<ActivePack> {
    let mut list = packs.to_vec();
    if let Some(a) = adjust {
        for p in list.iter_mut().filter(|p| p.pack.params.iter().any(|x| x.host.as_deref().is_some_and(|h| tmvs_host_index(h).is_some()))) {
            a.apply(&p.pack, &mut p.state);
        }
    }
    list
}

fn tmvs_values(packs: &[ActivePack]) -> Option<TmvsValues> {
    let mut all = TmvsValues::default();
    for p in packs {
        all.merge(&p.pack.host_params(&p.state).tmvs);
    }
    all.0.iter().any(Option::is_some).then_some(all)
}

impl Photo {
    pub fn active(&self) -> bool {
        self.active
    }

    /// A TMVS config value (`tmvs.PhotoHideHud` ...), or TMVS's default while the pack does not have the key.
    fn value(&self, key: &str) -> f32 {
        self.values.unwrap_or_default().get(key)
    }

    /// PhotoHideHud: the HUD and every overlay leave the screen.
    pub fn hides_hud(&self) -> bool {
        self.active && self.value("PhotoHideHud") > 0.5
    }

    /// PhotoHideCar: the cars and their shadows; smoke and tyre marks stay.
    pub fn hides_cars(&self) -> bool {
        self.active && self.value("PhotoHideCar") > 0.5
    }

    fn toggle(&mut self) {
        self.manual = Some(!self.active);
    }

    /// photo.cpp:357 `beginFrame`: whether the mode changed.
    fn begin_frame(&mut self, f: FrameIn) -> bool {
        let auto_allowed = self.gate.update(f.now, f.map_open, f.race);
        if f.free_cam != self.was_free {
            self.was_free = f.free_cam;
            // Entering or leaving the free camera hands the mode back to the automatic.
            self.manual = None;
        }
        if !f.allowed {
            self.manual = None;
        }
        let on = f.allowed && wanted(self.manual, self.value("PhotoAuto") > 0.5, f.free_cam, auto_allowed);
        if on == self.active {
            return false;
        }
        self.active = on;
        println!("photo: mode {}", if on { "on" } else { "off" });
        if on {
            // photo.cpp:73 `hint`: the keys, for a few seconds.
            let factor = self.value("PhotoTiles") * 0.84;
            self.say(format!("Photo mode   F12 photo   Shift+F12 {factor:.1}x photo   middle click: focus   Ctrl+wheel: aperture   Shift+wheel: zoom   Shift+F6: compare   F6: off"), 6);
        } else {
            self.cancel("photo mode off");
            self.zoom = 1.0;
            self.focus = None;
            self.say("", 0);
        }
        true
    }

    fn say(&self, text: impl Into<String>, seconds: u64) {
        set_status(&self.status, text, seconds);
    }

    /// photo.cpp:607 `status`: the camera's settings as on a camera's display, messages below them.
    fn status(&self, now: Instant) -> String {
        let mut s = self.status.lock().unwrap_or_else(PoisonError::into_inner);
        if s.until.is_some_and(|t| now >= t) {
            *s = Status::default();
        }
        if !self.active {
            return s.text.clone();
        }
        let aperture = if self.dof > 0.0 { format!("f/{:.1}", f_number(self.dof)) } else { "Depth of field off".into() };
        let focus = if self.focus.is_some() { "point" } else { "auto" };
        let mut line = format!("{aperture}   Zoom {:.1}x   Focus {focus}", self.zoom);
        if self.split {
            line += "   Compare";
            if let Some(l) = &self.split_look {
                line += &format!(" with {}", l.name);
            }
        }
        if !s.text.is_empty() {
            line += &format!("\n{}", s.text);
        }
        line
    }

    /// What the renderer needs to know of the mode.
    fn view(&self) -> Option<PhotoView> {
        self.active.then_some(PhotoView { focus: self.focus, freeze: self.tiling().is_some(), plain: self.plain() })
    }

    /// The lens and the sharpening on the game's own image, while the effects are off or on the split's other side.
    fn plain(&self) -> PlainPhoto {
        let param = |name: &str| {
            self.packs.iter().find_map(|p| match p.pack.get(&p.state, name) {
                Some(Value::Float(v)) => Some(v),
                _ => None,
            })
        };
        // BokehSize is measured in pixels, as in `Adjust::apply`.
        let tiles = self.adjustment(None).and_then(|a| a.tiles).unwrap_or(1.0);
        PlainPhoto { dof: self.dof, radius: param("BokehSize").unwrap_or(12.0) * tiles, sharpen: param("Sharpen").unwrap_or(0.0) }
    }

    /// The tiles once their projection is on.
    fn tiling(&self) -> Option<&Tiles> {
        match &self.job {
            Some(Job::Tiles(t)) if t.size.is_some() => Some(t),
            _ => None,
        }
    }

    fn cancel(&mut self, why: &str) {
        if self.job.take().is_some() {
            println!("photo: cancelled ({why})");
            self.say(format!("Photo cancelled: {why}"), 4);
        }
    }

    /// photo.cpp:642 `toggleSplit`: comparing is a photo mode thing, it comes on too.
    fn toggle_split(&mut self) {
        self.split = !self.split;
        if self.split && !self.active {
            self.manual = Some(true);
        }
        println!("photo: compare split {}", if self.split { "on" } else { "off" });
        let other = self.split_look.as_ref().map_or("the game's image", |l| &l.name);
        self.say(if self.split { format!("Compare: {other} | your look   Ctrl+Shift+wheel: move the line") } else { "Compare off".into() }, 3);
    }

    /// photo.cpp:680-705: the line in this frame; in a tile where it falls in the whole photo, so it runs straight
    /// through the stitched picture. 2 px at 1080p, of the photo.
    fn compare(&self, (w, h): (u32, u32)) -> Option<Compare> {
        if !self.split || !self.active {
            return None;
        }
        let at = self.split_at.clamp(0.0, 1.0);
        let (x, height) = match self.tiling() {
            Some(t) if t.size == Some((w, h)) => {
                let whole = (at * (t.inner.0 * t.n) as f32).round() as i32;
                (t.margin.0 as i32 + whole - ((t.tile % t.n) * t.inner.0) as i32, t.inner.1 * t.n)
            }
            _ => ((at * w as f32).round() as i32, h),
        };
        Some(Compare { x, t: if height >= 1080 { height / 540 } else { 1 }, swap: self.split_swap })
    }

    /// photo.cpp:500 `request`.
    fn request(&mut self, hi_res: bool) {
        if !self.active || self.job.is_some() {
            return;
        }
        self.job = Some(if hi_res { Job::Tiles(Tiles::new(self.value("PhotoTiles") as u32)) } else { Job::Single });
    }

    /// photo.cpp:556 `afterRender`: takes the photo or the tile from the frame just shown; the finished picture.
    pub fn after_render(&mut self, gfx: &mut Gfx, scene: &SceneView) -> Option<Screenshot> {
        let t = match self.job.as_mut()? {
            Job::Single => {
                self.job = None;
                return gfx
                    .capture_scene(scene)
                    .inspect_err(|e| {
                        eprintln!("photo: could not read the frame: {e}");
                        self.say("Could not read the frame", 4);
                    })
                    .ok();
            }
            Job::Tiles(t) => t,
        };
        let size = gfx.size();
        let Some(first) = t.size else {
            // The tile projection starts with the next frame.
            if let Err(e) = t.begin(size) {
                self.cancel(e);
            }
            return None;
        };
        if size != first {
            self.cancel("the window changed size");
            return None;
        }
        t.settle += 1;
        if t.settle < SETTLE_FRAMES {
            return None;
        }
        let shot = match gfx.capture_scene(scene) {
            Ok(s) => s,
            Err(e) => {
                self.cancel(&format!("could not read the frame: {e}"));
                return None;
            }
        };
        let done = t.put(&shot);
        println!("photo: hi-res, tile {} of {}", t.tile, t.n * t.n);
        set_status(&self.status, format!("Hi-res photo: tile {} of {} (keep still)", t.tile, t.n * t.n), 0);
        if !done {
            return None;
        }
        let (width, height) = (t.inner.0 * t.n, t.inner.1 * t.n);
        let rgba = std::mem::take(&mut t.rgba);
        self.job = None;
        Some(Screenshot { width, height, rgba })
    }

    fn adjustment(&self, focus_distance: Option<f32>) -> Option<Adjust> {
        let tiles = self.tiling().and_then(|t| Some(t.n as f32 * t.inner.0 as f32 / t.size?.0 as f32));
        self.active.then(|| Adjust { dof: self.dof, focus_distance: focus_distance.unwrap_or(0.0), tiles })
    }

    /// The packs for the renderer when they or the photo's values changed.
    fn packs_for(&mut self, update: Option<Vec<ActivePack>>, focus_distance: Option<f32>) -> Option<Vec<ActivePack>> {
        let fresh = update.is_some();
        if let Some(list) = update {
            self.values = tmvs_values(&list);
            self.packs = list;
            self.other = None;
        }
        let key = self.value("PhotoDof");
        if key != self.dof_key {
            (self.dof_key, self.dof) = (key, key);
        }
        let adjust = self.adjustment(focus_distance);
        if !fresh && adjust == self.sent {
            return None;
        }
        self.sent = adjust;
        Some(adjusted(&self.packs, adjust))
    }

    /// plugin.cpp:976 `renderSideB`: the packs for the split's other side when they changed (`changed`: the first side's
    /// did), and whether their history starts anew. An empty list: the game's image.
    fn other_packs(&mut self, changed: bool) -> Option<(Vec<ActivePack>, bool)> {
        let Some(look) = self.split_look.as_ref().filter(|_| self.active && self.split) else {
            return std::mem::take(&mut self.other_sent).then(|| (Vec::new(), false));
        };
        if self.other_sent && !changed && self.other.is_some() {
            return None;
        }
        if self.other.is_none() {
            let mut list = self.packs.clone();
            let mut known = false;
            for p in &mut list {
                let bokeh = p.pack.get(&p.state, "BokehSize");
                known |= match &look.text {
                    Some(l) => p.pack.apply_look(&mut p.state, l).len() < l.entries.len(),
                    None => p.pack.look_path(&look.name, None).is_some_and(|path| p.pack.load_look(&mut p.state, &path).is_ok()),
                };
                // The lens is the camera's, not the look's.
                if let Some(Value::Float(b)) = bokeh {
                    put(&p.pack, &mut p.state, "BokehSize", b);
                }
                // plugin.cpp:1009: the look shows even while the effects are off, however the plugin did that.
                put(&p.pack, &mut p.state, "Enabled", 1.0);
                p.state.pass_off.fill(false);
            }
            if !known {
                println!("photo: no look {}", look.name);
                self.split_look = None;
                return std::mem::take(&mut self.other_sent).then(|| (Vec::new(), false));
            }
            self.other = Some(list);
        }
        let list = adjusted(self.other.as_ref()?, self.sent);
        let fresh = !std::mem::replace(&mut self.other_sent, true);
        Some((list, fresh))
    }

    /// Another look for the split's other side, `None` the game's image (the bar at the line in TMVS).
    fn set_split_look(&mut self, look: Option<OtherLook>) {
        self.other_sent &= look.is_none();
        self.split_look = look;
        self.other = None;
    }

    /// What a plugin's panel asked for (`photo_set`).
    fn command(&mut self, c: Command) {
        match c {
            Command::Zoom(z) => self.zoom = z,
            Command::Aperture(d) => self.dof = d,
            Command::ClearFocus => self.focus = None,
            Command::Split(on) => {
                if on != self.split {
                    self.toggle_split();
                } else if on && !self.active {
                    self.manual = Some(true);
                }
            }
            Command::SplitAt(x) => self.split_at = x,
            Command::SplitSwap(on) => self.split_swap = on,
            Command::SplitLook(l) => self.set_split_look(l),
        }
    }

    /// `photo_get_state`.
    fn plugin_state(&self, allowed: bool) -> OtmfPhotoState {
        let flag = |on: bool, f: u32| if on { f } else { 0 };
        let (tile, tiles) = self.tiling().map_or((0, 0), |t| (t.tile, t.n * t.n));
        OtmfPhotoState {
            flags: flag(allowed, OTMF_PHOTO_AVAILABLE)
                | flag(self.active, OTMF_PHOTO_ACTIVE)
                | flag(self.job.is_some(), OTMF_PHOTO_BUSY)
                | flag(self.focus.is_some(), OTMF_PHOTO_FOCUS_SET)
                | flag(self.split, OTMF_PHOTO_SPLIT)
                | flag(self.split_swap, OTMF_PHOTO_SWAP),
            zoom: self.zoom,
            aperture: self.dof,
            split_at: self.split_at,
            tile,
            tiles,
            split_look: tmf_plugins::photo::look_name(self.split_look.as_ref().map_or("", |l| &l.name)),
            ..Default::default()
        }
    }

    /// photo.cpp:108 `splitLabels`: the names left and right of the line. `look`: the first side's, while unchanged.
    fn split_labels(&self, look: impl FnOnce() -> Option<String>) -> Option<[String; 2]> {
        if !self.split || !self.active || self.value("SplitPhotoLabels") <= 0.5 {
            return None;
        }
        let mine = if self.value("Enabled") <= 0.5 { "Shaders off".into() } else { look().unwrap_or_else(|| "Your look".into()) };
        let other = self.split_look.as_ref().map_or_else(|| "Game".into(), |l| l.name.clone());
        Some(if self.split_swap { [mine, other] } else { [other, mine] })
    }

    fn look_in_effect(&self) -> Option<String> {
        self.packs.iter().find_map(|p| tmf_plugins::shader::look_in_effect(&p.pack))
    }

    /// Photo zoom (engine.cpp:3107): the picture magnified about its centre; then a tile's part of it (:3118).
    pub fn project(&self, proj: glam::Mat4) -> glam::Mat4 {
        if !self.active {
            return proj;
        }
        let proj = if self.zoom == 1.0 { proj } else { glam::Mat4::from_scale(glam::Vec3::new(self.zoom, self.zoom, 1.0)) * proj };
        self.tiling().map_or(proj, |t| t.projection() * proj)
    }

    /// photo.cpp:486: 10 % per wheel step, 1..8.
    fn zoom_by(&mut self, steps: f32) {
        self.zoom = (self.zoom * 1.1f32.powf(steps)).clamp(1.0, 8.0);
    }

    /// Before the event goes anywhere else: Shift and Ctrl, also from the keys themselves (posted key messages do not
    /// change winit's modifier state).
    pub fn observe(&mut self, event: &WindowEvent) {
        match event {
            WindowEvent::CursorMoved { position, .. } => self.pointer = [position.x as f32, position.y as f32],
            WindowEvent::ModifiersChanged(m) => (self.ctrl, self.shift) = (m.state().control_key(), m.state().shift_key()),
            WindowEvent::KeyboardInput { event: k, .. } => {
                let down = k.state == ElementState::Pressed;
                match k.physical_key {
                    PhysicalKey::Code(KeyCode::ControlLeft | KeyCode::ControlRight) => self.ctrl = down,
                    PhysicalKey::Code(KeyCode::ShiftLeft | KeyCode::ShiftRight) => self.shift = down,
                    _ => {}
                }
            }
            WindowEvent::Focused(false) => (self.ctrl, self.shift) = (false, false),
            _ => {}
        }
    }
}

impl App {
    /// `<data>/screenshots`, never the game's folder.
    pub(crate) fn save_photo(&mut self, mut img: Screenshot) {
        if let Some([left, right]) = self.photo.split_labels(|| self.photo.look_in_effect()) {
            crate::photo_labels::burn(&mut img.rgba, (img.width, img.height), self.photo.split_at, &left, &right);
        }
        let stem = match &self.phase {
            Phase::Race(r) if self.photo.value("MapFileNames") > 0.5 => file_stem(&r.stat_track, crate::platform::timestamp()),
            _ => None,
        };
        let path = photo_path(&crate::screenshot::key_dir(), stem.as_deref(), self.photo.last.as_deref());
        self.photo.last = Some(path.clone());
        // photo.cpp:96-105.
        self.photo.say("Saving photo...", 0);
        println!("Screenshot {}x{} -> {}", img.width, img.height, path.display());
        let status = self.photo.status.clone();
        self.shot_jobs.push(std::thread::spawn(move || {
            let (w, h) = (img.width, img.height);
            let file = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
            let r = crate::screenshot::save(&path, &img).map(|()| path);
            set_status(&status, if r.is_ok() { format!("Saved {file} ({w}x{h})") } else { format!("Could not save {file}") }, 4);
            r
        }));
    }

    /// Deviation: TMVS allows F6 in the menus as well; here a race or replay must be on screen, and no split screen.
    fn photo_allowed(&self) -> bool {
        let Phase::Race(r) = &self.phase else { return false };
        // Also over the pause menu and the result: the mode hides them with the HUD (engine.cpp:789).
        self.photo.values.is_some() && r.split.is_none() && r.settle.is_none()
    }

    /// Once per frame before the race is drawn.
    pub(crate) fn photo_frame(&mut self, now: Instant) {
        let allowed = self.photo_allowed();
        for c in tmf_plugins::photo::take_commands() {
            self.photo.command(c);
        }
        let free_cam = self.camera.mode == CamMode::Free;
        let (map_open, race) = match &self.phase {
            Phase::Race(r) if r.mode == tmf_scene::Mode::Live && !r.watching => (true, RaceKind::Solo),
            Phase::Race(_) => (true, RaceKind::None),
            _ => (false, RaceKind::None),
        };
        self.photo.begin_frame(FrameIn { now, allowed, map_open, free_cam, race });
        tmf_plugins::photo::publish(self.photo.plugin_state(allowed));
        tmf_plugins::photo::set_status(&self.photo.status(now));
        tmf_plugins::photo::set_mode(self.photo.active);
        if let Some(g) = self.gfx.as_mut() {
            g.scene.set_photo(self.photo.view());
            g.scene.set_car_lamps_hidden(self.photo.hides_cars());
            g.compare = self.photo.compare(g.size());
            if g.compare.is_some() && !g.enable_split() {
                g.compare = None;
            }
        }
    }

    /// Leaves photo mode (Esc, the pad's Start); `false` when it was off.
    pub(crate) fn photo_leave(&mut self) -> bool {
        if !self.photo.active {
            return false;
        }
        self.photo.manual = Some(false);
        true
    }

    /// overlay.cpp:416-544 `handleHotkeys` and the window procedure. `true`: the game does not see the event.
    pub(crate) fn photo_event(&mut self, event: &WindowEvent) -> bool {
        match event {
            WindowEvent::KeyboardInput { event: k, .. } if k.state == ElementState::Pressed && !k.repeat => match k.physical_key {
                PhysicalKey::Code(code) => self.photo_key(code),
                _ => false,
            },
            WindowEvent::MouseWheel { delta, .. } => {
                let steps = match delta {
                    MouseScrollDelta::LineDelta(_, y) => *y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                };
                self.photo_wheel(steps)
            }
            WindowEvent::MouseInput { state, button: MouseButton::Middle, .. } => self.photo_middle(*state == ElementState::Pressed),
            _ => false,
        }
    }

    /// keys.cpp:27-33.
    pub(crate) fn photo_key(&mut self, code: KeyCode) -> bool {
        match (code, self.photo.ctrl, self.photo.shift) {
            (KeyCode::F6, false, false) if self.photo.active || self.photo_allowed() => {
                self.photo.toggle();
                true
            }
            (KeyCode::F6, false, true) if self.photo.active || self.photo_allowed() => {
                self.photo.toggle_split();
                true
            }
            (KeyCode::F12, ..) if self.photo.active => {
                self.photo.request(self.photo.shift);
                true
            }
            (KeyCode::Escape, ..) => self.photo_leave(),
            _ => false,
        }
    }

    fn photo_wheel(&mut self, steps: f32) -> bool {
        let p = &mut self.photo;
        if !p.active || p.job.is_some() {
            return false;
        }
        if p.ctrl && p.shift && p.split {
            p.split_at = (p.split_at + steps * 0.02).clamp(0.0, 1.0);
        } else if p.ctrl {
            p.dof = (p.dof + steps * 0.05).clamp(0.0, 1.0);
            println!("photo: aperture f/{:.1}", f_number(p.dof));
            p.say(format!("Aperture f/{:.1}", f_number(p.dof)), 2);
        } else if p.shift {
            p.zoom_by(steps);
            println!("photo: zoom {:.1}x", p.zoom);
            p.say(format!("Zoom {:.1}x", p.zoom), 2);
        } else {
            return false;
        }
        true
    }

    /// photo.cpp:421-450: click = focus there, with Shift the zoom off, with Ctrl the focus off.
    fn photo_middle(&mut self, pressed: bool) -> bool {
        let Some(size) = self.gfx.as_ref().map(|g| g.window_size()) else { return false };
        let p = &mut self.photo;
        if !p.active || p.job.is_some() {
            return false;
        }
        if !pressed {
            return true;
        }
        if p.shift {
            p.zoom = 1.0;
            p.say("Zoom off", 2);
        } else if p.ctrl {
            p.focus = None;
            p.say("Focus off", 2);
        } else {
            let uv = [p.pointer[0] / size.0.max(1) as f32, p.pointer[1] / size.1.max(1) as f32];
            if uv.iter().any(|c| !(0.0..=1.0).contains(c)) {
                return true;
            }
            p.focus = Some(uv);
            if p.dof <= 0.0 {
                p.dof = 0.5;
            }
            println!("photo: focus set");
            p.say("Focus set", 2);
        }
        true
    }

    /// Script step `photo <what>` (automated runs): the mode's own input functions with the given modifiers.
    pub(crate) fn photo_script(&mut self, what: &str) {
        let mut it = what.split_whitespace();
        let (cmd, arg) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
        let has = |m: &str| arg.split('+').any(|p| p.eq_ignore_ascii_case(m));
        let mods = (self.photo.ctrl, self.photo.shift);
        (self.photo.ctrl, self.photo.shift) = (has("ctrl"), has("shift"));
        let num = |s: Option<&str>| s.and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0);
        match cmd {
            "key" => {
                let code = match arg.rsplit('+').next() {
                    Some("F6") => KeyCode::F6,
                    Some("F12") => KeyCode::F12,
                    _ => KeyCode::Escape,
                };
                self.photo_key(code);
            }
            "wheel" => {
                self.photo_wheel(num(it.next()));
            }
            "middle" => {
                let uv = [num(it.next()), num(it.next())];
                let size = self.gfx.as_ref().map_or((1, 1), |g| g.window_size());
                self.photo.pointer = [uv[0] * size.0 as f32, uv[1] * size.1 as f32];
                self.photo_middle(true);
            }
            "camera" => self.set_cam_mode(CamMode::Free),
            "swap" => self.photo.split_swap = !self.photo.split_swap,
            "look" => self.photo.set_split_look(Some(arg).filter(|a| !a.is_empty()).map(|a| OtherLook { name: a.into(), text: None })),
            // As the replay controls' pause button.
            "pause" => {
                if let Phase::Race(r) = &mut self.phase {
                    r.paused = !r.paused;
                    r.sim.send(crate::sim_thread::Cmd::Pause(r.paused));
                }
            }
            "state" => {
                if let Phase::Race(r) = &self.phase {
                    let s = &r.view.curr.snap;
                    println!("photo: state active {} paused {} tick {} race time {} ms, focus {:?} m", self.photo.active, r.paused, s.tick, s.race_time_ms, self.gfx.as_ref().and_then(|g| g.scene.photo_focus()));
                }
            }
            _ => eprintln!("photo script: unknown step {what}"),
        }
        (self.photo.ctrl, self.photo.shift) = mods;
    }

    /// The pack list of the plugin host, kept so photo mode can lay its values over it.
    pub(crate) fn photo_packs(&mut self, update: Option<Vec<ActivePack>>) -> Option<Vec<ActivePack>> {
        let focus = self.gfx.as_ref().and_then(|g| g.scene.photo_focus());
        let list = self.photo.packs_for(update, focus);
        if let Some((other, fresh)) = self.photo.other_packs(list.is_some())
            && let Some(g) = self.gfx.as_mut()
        {
            g.scene.set_other_packs(other, fresh);
        }
        list
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(now: Instant) -> FrameIn {
        FrameIn { now, allowed: true, map_open: true, free_cam: false, race: RaceKind::Solo }
    }

    fn with(key: &str, v: f32) -> Photo {
        let mut t = TmvsValues::default();
        t.set(key, [v, 0.0, 0.0, 0.0]);
        Photo { values: Some(t), ..Default::default() }
    }

    #[test]
    fn f6_switches_on_and_off_and_only_where_allowed() {
        let t = Instant::now();
        let mut p = with("PhotoAuto", 0.0);
        assert!(!p.begin_frame(frame(t)));
        p.toggle();
        assert!(p.begin_frame(frame(t)) && p.active());
        assert!(p.hides_hud() && !p.hides_cars(), "TMVS defaults: PhotoHideHud 1, PhotoHideCar 0");
        p.zoom_by(100.0);
        assert_eq!(p.zoom, 8.0);
        p.toggle();
        assert!(p.begin_frame(frame(t)) && !p.active());
        assert_eq!(p.zoom, 1.0);
        p.toggle();
        assert!(p.begin_frame(frame(t)) && p.active());
        let free = FrameIn { free_cam: true, ..frame(t) };
        assert!(p.begin_frame(free) && !p.active(), "photo.cpp:276: the free camera hands it back to the automatic, which is off");
        p.toggle();
        assert!(p.begin_frame(free) && p.active() && !p.begin_frame(free));
        assert!(p.begin_frame(frame(t)) && !p.active(), "and so does leaving it");
        p.toggle();
        assert!(!p.begin_frame(FrameIn { allowed: false, ..frame(t) }), "split screen, no TMVS");
        assert!(!p.begin_frame(frame(t)), "the press is not kept");
        p.toggle();
        p.begin_frame(frame(t));
        assert!(p.begin_frame(FrameIn { allowed: false, ..frame(t) }) && !p.active(), "leaving the race ends it");
    }

    #[test]
    fn photo_auto_follows_the_free_camera_offline_only() {
        let t = Instant::now();
        let free = FrameIn { free_cam: true, ..frame(t) };
        let mut p = with("PhotoAuto", 1.0);
        assert!(p.begin_frame(free) && p.active());
        assert!(p.begin_frame(frame(t)) && !p.active());
        let net = FrameIn { race: RaceKind::Net, ..free };
        assert!(!p.begin_frame(net));
        p.toggle();
        assert!(p.begin_frame(net) && p.active(), "F6 works online");
        let mut p = with("PhotoAuto", 0.0);
        assert!(!p.begin_frame(free));
    }

    #[test]
    fn auto_gate_needs_two_seconds_for_a_replay_and_five_for_the_menu() {
        let t = Instant::now();
        let s = |ms| t + Duration::from_millis(ms);
        let mut g = AutoGate::default();
        assert!(!g.update(s(0), true, RaceKind::None));
        assert!(!g.update(s(1999), true, RaceKind::None));
        assert!(g.update(s(2000), true, RaceKind::None));
        assert!(!g.update(s(2100), true, RaceKind::Net));
        assert!(!g.update(s(9000), true, RaceKind::None), "between two maps of a server");
        assert!(!g.update(s(9100), false, RaceKind::None));
        assert!(!g.update(s(14100), false, RaceKind::None));
        assert!(!g.online);
    }

    /// A pack as TMVS's: the photo values of a frame.
    fn pack() -> ActivePack {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("tmf-photo-pack-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("p.wgsl"), "@group(1) @binding(0) var scene_tex: texture_2d<f32>;\n@fragment\nfn fs_main(in: VsOut) -> @location(0) vec4<f32> {\n    return textureSampleLevel(scene_tex, samp, in.uv, 0.0);\n}\n").unwrap();
        std::fs::write(
            dir.join("plugin.json"),
            r#"{"id":"t","name":"t","version":"1.0.0","kind":"shader","abi":1,"games":["opentmf"],"permissions":["shader"],
            "shader":{"slot":"after-scene","passes":[{"name":"p","shader":"p.wgsl","inputs":["scene"],"output":"scene"}],
            "params":[{"name":"MotionBlur","type":"float","default":1,"min":0,"max":2,"host":"tmvs.MotionBlur"},
            {"name":"PhotoDof","type":"float","default":0.25,"min":0,"max":1,"host":"tmvs.PhotoDof"},
            {"name":"Gain","type":"float","default":1,"min":0,"max":4},
            {"name":"DepthOfField","type":"float","default":0,"min":0,"max":1},
            {"name":"FocusDistance","type":"float","default":0,"min":0,"max":200},
            {"name":"CinematicOnlyInReplays","type":"bool","default":true}]}}"#,
        )
        .unwrap();
        let pack = Pack::load(&dir, None).unwrap();
        ActivePack { state: pack.default_state(), pack: std::sync::Arc::new(pack) }
    }

    #[test]
    fn a_photo_lays_its_values_over_the_packs_and_takes_them_back() {
        let mut p = Photo::default();
        let list = p.packs_for(Some(vec![pack()]), None).unwrap();
        let plain = list[0].state.clone();
        assert!(p.packs_for(None, None).is_none(), "off: nothing to send");
        p.active = true;
        let l = p.packs_for(None, Some(512.5)).unwrap();
        let get = |n: &str| l[0].pack.get(&l[0].state, n).unwrap();
        assert_eq!(get("MotionBlur"), Value::Float(0.0));
        assert_eq!(get("DepthOfField"), Value::Float(0.25), "tmvs.PhotoDof");
        assert_eq!(get("FocusDistance"), Value::Float(512.5), "beyond the slider");
        assert_eq!(get("CinematicOnlyInReplays"), Value::Int(0));
        assert!(p.packs_for(None, Some(512.5)).is_none());
        p.dof = 0.0;
        let l = p.packs_for(None, Some(512.5)).unwrap();
        assert_eq!(l[0].pack.get(&l[0].state, "FocusDistance"), Some(Value::Float(0.0)));
        p.active = false;
        assert_eq!(p.packs_for(None, None).unwrap()[0].state, plain);
    }

    #[test]
    fn tiles_cover_the_view_without_gaps() {
        let mut t = Tiles::new(3);
        t.begin((1000, 500)).unwrap();
        assert_eq!((t.margin, t.inner), ((80, 40), (840, 420)));
        // A direction at clip (x, y) of the whole view lands at this pixel of the photo.
        let photo = |t: &Tiles, x: f32, y: f32| {
            let c = t.projection() * glam::Vec4::new(x * 7.0, y * 7.0, 0.1, 7.0);
            let px = ((c.x / c.w + 1.0) * 500.0 - 80.0 + (t.tile % 3) as f32 * 840.0, (1.0 - c.y / c.w) * 250.0 - 40.0 + (t.tile / 3) as f32 * 420.0);
            (px.0 / (840.0 * 3.0) * 2.0 - 1.0, 1.0 - px.1 / (420.0 * 3.0) * 2.0)
        };
        for _ in 0..9 {
            for (x, y) in [(0.0, 0.0), (-1.0, 1.0), (0.3, -0.7)] {
                let p = photo(&t, x, y);
                assert!((p.0 - x).abs() < 1e-4 && (p.1 - y).abs() < 1e-4, "tile {}: {p:?} for {x}, {y}", t.tile);
            }
            t.tile += 1;
        }
    }

    #[test]
    fn tiles_are_put_together_row_by_row() {
        let mut t = Tiles::new(2);
        t.begin((25, 25)).unwrap();
        assert_eq!((t.margin, t.inner), ((2, 2), (21, 21)));
        for k in 0..4u8 {
            let mut shot = Screenshot { width: 25, height: 25, rgba: vec![99; 25 * 25 * 4] };
            for y in 2..23 {
                for x in 2..23 {
                    shot.rgba[(y * 25 + x) * 4] = k;
                }
            }
            assert_eq!(t.put(&shot), k == 3);
        }
        let at = |x: usize, y: usize| t.rgba[(y * 42 + x) * 4];
        assert_eq!([at(0, 0), at(20, 20), at(21, 0), at(0, 21), at(41, 41)], [0, 0, 1, 2, 3]);
        assert_eq!(t.rgba.len(), 42 * 42 * 4);
    }

    #[test]
    fn photos_are_named_after_the_map_and_never_overwrite() {
        let t = [2026, 11, 30, 19, 12, 5];
        assert_eq!(file_stem("A03-Race", t).as_deref(), Some("A03-Race 2026-11-30 19-12-05"));
        assert_eq!(file_stem(" a/b:c. ", t).as_deref(), Some("a_b_c 2026-11-30 19-12-05"));
        assert_eq!(file_stem(" .", t), None);
        assert_eq!(file_stem(&"ä".repeat(60), t).unwrap().len(), 80 + 20);
        let d = std::env::temp_dir().join(format!("tmf-photo-names-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(photo_path(&d, None, None), d.join("photo_000.png"));
        let first = photo_path(&d, Some("x"), None);
        assert_eq!(first, d.join("x.png"));
        assert_eq!(photo_path(&d, Some("x"), Some(&first)), d.join("x (2).png"), "still being written");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_large_photo_ends_with_the_mode() {
        let mut p = with("PhotoTiles", 4.0);
        p.request(true);
        assert!(p.job.is_none(), "only in photo mode");
        p.active = true;
        p.request(true);
        assert!(matches!(&p.job, Some(Job::Tiles(t)) if t.n == 4));
        assert!(p.view().is_some_and(|v| !v.freeze), "the first frame only tells the size");
        if let Some(Job::Tiles(t)) = &mut p.job {
            t.begin((100, 100)).unwrap();
        }
        assert!(p.view().is_some_and(|v| v.freeze));
        assert_eq!(p.adjustment(None).unwrap().tiles, Some(3.36));
        p.manual = Some(false);
        assert!(p.begin_frame(frame(Instant::now())));
        assert!(p.job.is_none());
    }

    #[test]
    fn compare_line_runs_straight_through_the_tiles() {
        let mut p = with("PhotoTiles", 2.0);
        p.toggle_split();
        assert!(p.compare((1000, 500)).is_none(), "not before the mode is on");
        assert!(p.begin_frame(frame(Instant::now())) && p.active(), "it switches the mode on");
        assert_eq!(p.compare((2560, 1440)), Some(Compare { x: 1280, t: 2, swap: false }));
        p.split_at = 0.25;
        p.request(true);
        if let Some(Job::Tiles(t)) = &mut p.job {
            t.begin((1000, 500)).unwrap();
        }
        // 1680 wide: the line at 420, in the middle of the left tiles and outside the right ones.
        assert_eq!(p.compare((1000, 500)).unwrap().x, 80 + 420);
        if let Some(Job::Tiles(t)) = &mut p.job {
            t.tile = 1;
        }
        assert_eq!(p.compare((1000, 500)).unwrap().x, 80 + 420 - 840);
    }

    #[test]
    fn the_other_side_takes_a_look_and_keeps_the_lens() {
        let mut a = pack();
        let dir = a.pack.looks.folder.clone();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("dusk.ini"), "[Look]\nGain=2.0\n").unwrap();
        a.pack.set_float(&mut a.state, "Gain", 1.0).unwrap();
        a.state.pass_off.fill(true);
        let mut p = Photo::default();
        p.packs_for(Some(vec![a.clone()]), None).unwrap();
        let named = |n: &str| Some(OtherLook { name: n.into(), text: None });
        p.set_split_look(named("dusk"));
        assert!(p.other_packs(true).is_none(), "photo mode is off");
        (p.active, p.split) = (true, true);
        p.packs_for(None, Some(20.0));
        let (l, fresh) = p.other_packs(true).unwrap();
        let get = |l: &[ActivePack], n: &str| l[0].pack.get(&l[0].state, n).unwrap();
        assert!(fresh);
        assert!(!l[0].state.pass_off.contains(&true), "the look shows with the effects switched off");
        assert_eq!((get(&l, "Gain"), get(&l, "FocusDistance")), (Value::Float(2.0), Value::Float(20.0)));
        assert!(p.other_packs(false).is_none());
        p.packs_for(None, Some(30.0));
        let (l, fresh) = p.other_packs(true).unwrap();
        assert!(!fresh && get(&l, "FocusDistance") == Value::Float(30.0));
        assert_eq!(p.split_labels(|| None).unwrap(), ["dusk".to_string(), "Your look".to_string()]);
        let text = tmf_render::shaderpack::parse_look("[Info]\nName=Mine\n[Preset]\nGain=3");
        p.command(Command::SplitLook(Some(OtherLook { name: "Mine".into(), text: Some(text) })));
        let (l, fresh) = p.other_packs(false).unwrap();
        assert!(fresh && get(&l, "Gain") == Value::Float(3.0), "a look as text");
        assert_eq!(p.plugin_state(true).split_look, tmf_plugins::photo::look_name("Mine"));
        p.set_split_look(None);
        p.split_swap = true;
        assert_eq!(p.split_labels(|| Some("dusk".into())).unwrap(), ["dusk".to_string(), "Game".to_string()]);
        assert_eq!(p.other_packs(true).unwrap().0.len(), 0, "the game's image again");
        assert!(p.other_packs(true).is_none());
        p.set_split_look(named("nothing"));
        assert!(p.other_packs(true).is_none() && p.split_look.is_none());
    }

    #[test]
    fn a_panel_switches_the_split_and_the_mode_with_it() {
        let t = Instant::now();
        let mut p = with("PhotoAuto", 0.0);
        p.split = true;
        p.command(Command::Split(true));
        assert!(p.begin_frame(frame(t)) && p.active(), "on again after the mode ended");
        p.command(Command::Zoom(3.0));
        p.command(Command::SplitSwap(true));
        p.focus = Some([0.5; 2]);
        let s = p.plugin_state(true);
        assert_eq!(s.flags, OTMF_PHOTO_AVAILABLE | OTMF_PHOTO_ACTIVE | OTMF_PHOTO_FOCUS_SET | OTMF_PHOTO_SPLIT | OTMF_PHOTO_SWAP);
        assert_eq!((s.zoom, s.tiles), (3.0, 0));
        p.command(Command::ClearFocus);
        p.command(Command::Split(false));
        assert!(p.focus.is_none() && !p.split && !p.begin_frame(frame(t)), "the mode stays");
    }

    #[test]
    fn the_line_shows_the_camera_and_messages_for_a_while() {
        let t = Instant::now();
        let mut p = with("PhotoTiles", 3.0);
        p.toggle();
        p.begin_frame(frame(t));
        let line = "f/4.7   Zoom 1.0x   Focus auto";
        let shown = p.status(t);
        assert!(shown.starts_with(&format!("{line}\nPhoto mode   F12 photo   Shift+F12 2.5x photo   ")), "{shown}");
        assert_eq!(p.status(t + Duration::from_secs(8)), line);
        p.toggle_split();
        p.split_look = Some(OtherLook { name: "dusk".into(), text: None });
        assert!(p.status(t).starts_with("f/4.7   Zoom 1.0x   Focus auto   Compare with dusk\nCompare: the game's image | your look"));
        p.job = Some(Job::Single);
        p.toggle();
        p.begin_frame(frame(t));
        assert_eq!(p.status(t), "", "photo.cpp:291-294: the end clears the message");
    }

    #[test]
    fn aperture_scale() {
        assert!((f_number(1.0) - 1.4).abs() < 1e-4 && (f_number(0.0) - 16.0).abs() < 1e-3);
    }

    #[test]
    fn zoom_scales_about_the_centre() {
        let mut p = with("PhotoAuto", 0.0);
        let proj = glam::camera::rh::proj::directx::perspective(1.0, 1.5, 0.2, 100.0);
        p.zoom = 2.0;
        assert_eq!(p.project(proj), proj, "off: untouched");
        p.active = true;
        let q = p.project(proj);
        assert_eq!((q.x_axis.x, q.y_axis.y), (2.0 * proj.x_axis.x, 2.0 * proj.y_axis.y));
        assert_eq!(q.z_axis, proj.z_axis);
    }
}
