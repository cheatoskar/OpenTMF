//! Fire and water, co-op and items (`tmf_modes`) in the split-screen race, switched on as `experiment` says; they can run
//! together. Own design, not in the original; a draft.
//!
//! [`ModeSim`] wraps the simulation of each player and runs on its thread: before every tick it reports the car to the
//! common rules and applies what they answer. [`Modes`] is the render thread's side: buttons in, shapes and one HUD
//! card out.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use glam::{Mat4, Quat, Vec3};
use tmf_audio::kart::KartSound;
use tmf_collide::{Block, Blocks};
use tmf_menu::screens::{ItemDanger, ItemHud, PositionCard, RaceHudValues};
use tmf_modes::fields::{CELL, Fields, Tile, TrackBlock};
use tmf_modes::firewater::Element;
use tmf_modes::drive::Drive;
use tmf_modes::items::{self, BoxSpot, Flight, Item, ItemSet, Walls};
use tmf_modes::lockstep::Lockstep;
use tmf_modes::objects::{Course, Object, Spot};
use tmf_modes::options::Options;
use tmf_modes::portals::Gate;
use tmf_modes::{Effect, Event, Game, PlayerTick, View, rows};
use tmf_render::{DynamicMaterial, DynamicMeshId, DynamicObject, MaterialClass, SceneRenderer};
use tmf_scene::{
    BodyTilt, CameraPose, CarModel, CarMotion, CarState, Input, InputAction, Mesh, Mode, RaceCamera, RaceTrigger, RenderLayer, RenderScene, RenderSceneExtras,
    SimResult, SimSnapshot, Simulation, Vertex, WheelSlip, WheelState,
};
use winit::keyboard::KeyCode;

use crate::input::{KeyMap, Pad};
use crate::split::{Device, MAX_PLAYERS, Setup};
use crate::portal::{Rigid, Triangles, World};
use crate::portal_sim::{Shared, moved_pose};
use crate::sim_thread::RACE_CAMERAS;
use crate::item_fx::Puffs;
use crate::{course, experiment, item_box, item_hud, mesh_gen, split_mode};

/// The modes of the current race that have rules of their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kind {
    fire_water: bool,
    coop: bool,
    items: bool,
}

pub fn kind() -> Option<Kind> {
    let k = Kind { fire_water: experiment::on("firewater"), coop: experiment::on("coop"), items: experiment::on("items") };
    (k.fire_water || k.coop || k.items).then_some(k)
}

/// Who drives at this computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Players {
    /// Split screen: all modes.
    Several,
    /// Only items: the other modes need somebody else.
    One,
    /// Replays, hot seat: none.
    Other,
}

/// The gates of the track for a race of `players`, all open; none without co-op.
pub fn gates(players: usize) -> Arc<Blocks> {
    let list = kind().filter(|k| k.coop && players > 1).map(|_| tmf_modes::coop::gate_boxes(&course::current().objects)).unwrap_or_default();
    Arc::new(Blocks::new(list.into_iter().map(|g| Block { center: g.center, forward: g.forward, half: g.half }).collect(), players))
}

/// The track for what flies over it. Built on its own thread; whoever needs it earlier waits for that.
pub(crate) struct Faces {
    triangles: Mutex<Option<Triangles>>,
    world: OnceLock<World>,
    portals: OnceLock<Shared>,
}

impl Faces {
    pub(crate) fn of(scene: &RenderScene) -> Arc<Faces> {
        let faces = Arc::new(Faces { triangles: Mutex::new(Some(Triangles::of(scene))), world: OnceLock::new(), portals: OnceLock::new() });
        let build = faces.clone();
        std::thread::spawn(move || {
            build.world();
        });
        faces
    }

    fn world(&self) -> &World {
        self.world.get_or_init(|| {
            let t = self.triangles.lock().unwrap_or_else(|e| e.into_inner()).take();
            World::build(t.unwrap_or_else(|| Triangles::of(&RenderScene::default())))
        })
    }
}

impl std::fmt::Debug for Faces {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Faces")
    }
}

impl Walls for Faces {
    fn face(&self, from: [f32; 3], to: [f32; 3]) -> Option<(f32, [f32; 3])> {
        let (a, way) = (Vec3::from_array(from), Vec3::from_array(to) - Vec3::from_array(from));
        let l = way.length();
        let (t, n) = self.world().ray(a, way.try_normalize()?, l)?;
        Some((t / l, n.to_array()))
    }

    fn grass(&self, from: [f32; 3], to: [f32; 3]) -> bool {
        let (a, way) = (Vec3::from_array(from), Vec3::from_array(to) - Vec3::from_array(from));
        way.try_normalize().is_some_and(|d| self.world().is_grass(a, d, way.length()))
    }

    fn portals(&self) -> Vec<[Gate; 2]> {
        let Some(all) = self.portals.get() else { return Vec::new() };
        let all = all.lock().unwrap_or_else(|e| e.into_inner());
        all.pairs().map(|p| p.map(|g| Gate { center: g.center, normal: g.normal, up: g.up })).collect()
    }
}

/// Modes a player can tick that make one race of a time attack, see [`prepare`].
pub const COMMON_START: [&str; 2] = ["items", "coop"];

/// A mode needs a common start: a time attack, where everyone starts again when they like, becomes a single race.
pub fn prepare(setup: &mut Option<Setup>) {
    if let Some(s) = setup.as_mut().filter(|_| kind().is_some()) {
        s.stagger_ms = 0;
        if s.mode.mode == split_mode::Mode::TimeAttack {
            s.mode.mode = split_mode::Mode::Race;
        }
    }
}

/// Longest wait for another player's simulation; the threads normally run within a millisecond of each other.
const MAX_WAIT: Duration = Duration::from_millis(100);
/// A player whose gamepad is gone for this long has left the race.
const AWAY: Duration = Duration::from_secs(10);
/// How long a message stays on the HUD card, and the names of the modes a track switched on.
const NOTE: Duration = Duration::from_secs(2);
const MODES_NOTE: Duration = Duration::from_secs(8);

/// Where the rules of a race are decided: here for split screen ([`Hub`]), on the server in a network race
/// (`net_sim::Online`).
pub trait Rules: Send + Sync {
    /// Item button of player `k`.
    fn press(&self, k: usize);
    fn presses(&self, k: usize) -> u32;
    /// Reports the state before a tick and takes the effects on it.
    fn exchange(&self, k: usize, state: PlayerTick, out: &mut Vec<Effect>);
    fn restart(&self, k: usize);
    /// The simulation of player `k` is gone.
    fn close(&self, k: usize);
    fn set_left(&self, k: usize, left: bool);
    /// The picture and what happened since the last call.
    fn look(&self) -> (View, Vec<Event>);
    /// The picture alone, for a recording; `None` where races are not recorded.
    fn picture(&self) -> Option<View> {
        None
    }
    /// How far between their two places the shots of [`Rules::look`] are; `alpha`: that of the own simulation.
    fn shot_alpha(&self, alpha: f32) -> f32 {
        alpha
    }
}

struct Hub {
    rules: Mutex<Lockstep>,
    changed: Condvar,
    /// Item button presses so far.
    presses: [AtomicU32; MAX_PLAYERS],
}

impl Hub {
    fn new(game: Game) -> Arc<Hub> {
        Arc::new(Hub { rules: Mutex::new(Lockstep::new(game)), changed: Condvar::new(), presses: Default::default() })
    }

    fn lock(&self) -> MutexGuard<'_, Lockstep> {
        self.rules.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Rules for Hub {
    fn press(&self, k: usize) {
        if let Some(p) = self.presses.get(k) {
            p.fetch_add(1, Ordering::AcqRel);
        }
    }

    fn presses(&self, k: usize) -> u32 {
        self.presses.get(k).map_or(0, |p| p.load(Ordering::Acquire))
    }

    fn restart(&self, k: usize) {
        self.lock().restart(k);
        self.changed.notify_all();
    }

    fn close(&self, k: usize) {
        self.lock().close(k);
        self.changed.notify_all();
    }

    fn set_left(&self, k: usize, left: bool) {
        self.lock().set_left(k, left);
    }

    fn look(&self) -> (View, Vec<Event>) {
        let mut l = self.lock();
        (l.view(), l.take_events())
    }

    fn picture(&self) -> Option<View> {
        Some(self.lock().view())
    }

    /// Waits for the others.
    fn exchange(&self, k: usize, state: PlayerTick, out: &mut Vec<Effect>) {
        let mut l = self.lock();
        l.report(k, state);
        self.changed.notify_all();
        let mut until = Instant::now() + MAX_WAIT;
        while !l.ready(k) {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                l.drop_missing(k);
                self.changed.notify_all();
                until = Instant::now() + MAX_WAIT;
            } else {
                l = self.changed.wait_timeout(l, left).unwrap_or_else(|e| e.into_inner()).0;
            }
        }
        l.take_effects(k, out);
    }
}

/// The picture of a recorded race: nothing is decided any more.
#[derive(Default)]
pub struct Shown(Mutex<View>);

impl Shown {
    pub fn set(&self, v: Option<&View>) {
        let mut now = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match v {
            Some(v) if *now != *v => now.clone_from(v),
            Some(_) => {}
            None => *now = View::default(),
        }
    }
}

impl Rules for Shown {
    fn press(&self, _: usize) {}
    fn presses(&self, _: usize) -> u32 {
        0
    }
    fn exchange(&self, _: usize, _: PlayerTick, _: &mut Vec<Effect>) {}
    fn restart(&self, _: usize) {}
    fn close(&self, _: usize) {}
    fn set_left(&self, _: usize, _: bool) {}
    fn look(&self) -> (View, Vec<Event>) {
        (self.0.lock().unwrap_or_else(|e| e.into_inner()).clone(), Vec::new())
    }
}

/// The render side of a recorded race of `players` on `track` (a track or a replay of it).
pub fn watch(players: usize, track: Option<&Path>, scene: &RenderScene) -> Option<(Modes, Arc<Shown>)> {
    let kind = kind()?;
    let course = course::current();
    let (environment, blocks) = track.map(track_blocks).and_then(|r| r.inspect_err(|e| eprintln!("Game mode: blocks of the track unreadable: {e}")).ok()).unwrap_or_default();
    let marks = if kind.fire_water { paint(&mut Fields::from_blocks(&environment, &blocks), scene) } else { Vec::new() };
    let options = crate::experiment::options();
    let without = kind.items && !options.items.on_track(course.items_allowed()).is_empty() && course.objects.item_boxes().next().is_none();
    let boxes = if without { shown_boxes(&options, &environment, &blocks) } else { Vec::new() };
    let shown = Arc::new(Shown::default());
    let faces = kind.items.then(|| Faces::of(scene));
    Some((Modes { faces, marks, boxes, ..Modes::new(kind, shown.clone(), 0, players, course, false) }, shown))
}

/// A player's simulation under the rules of a mode.
struct ModeSim {
    inner: Box<dyn Simulation>,
    hub: Arc<dyn Rules>,
    gates: Arc<Blocks>,
    player: usize,
    /// Of this computer, for the gates.
    seat: usize,
    car: CarState,
    respawns: u32,
    finish_ms: Option<u32>,
    /// Checkpoints and laps of the last snapshot, and both counted together.
    seen: (u32, u32),
    progress: u32,
    presses: u32,
    /// Where the run began: the respawn place before the first checkpoint.
    start: CarMotion,
    effects: Vec<Effect>,
    drive: Drive,
    /// Gas and brake as the player holds them; while the car spins out they do not reach it.
    pressed: [bool; 2],
    locked: bool,
    held: Option<Held>,
    refused: bool,
}

const PEDALS: [InputAction; 2] = [InputAction::Accelerate, InputAction::Brake];

/// The race cameras where a spin-out began, as poses for a car at the origin that does not turn. They stay so until it is
/// over and then go back to their own: these follow the way the car points.
struct Held {
    cams: [(RaceCamera, Option<CameraPose>); 3],
    /// Ticks since the driver has the car back.
    age: u32,
}

/// Ticks over which the cameras go back.
const CAMERA_BACK: u32 = 40;

fn motion_of(sim: &dyn Simulation, car: &CarState) -> CarMotion {
    sim.motion().unwrap_or(CarMotion { position: car.position, rotation: car.rotation, velocity: car.linear_velocity, angular_velocity: car.angular_velocity })
}

impl ModeSim {
    fn new(inner: Box<dyn Simulation>, hub: Arc<dyn Rules>, gates: Arc<Blocks>, player: usize, seat: usize) -> ModeSim {
        // A simulation without a state fails again when its thread starts, and is reported there.
        let car = inner.snapshot().map(|s| s.car).unwrap_or_default();
        let start = motion_of(&*inner, &car);
        let presses = hub.presses(player);
        ModeSim { inner, hub, gates, player, seat, car, respawns: 0, finish_ms: None, seen: (0, 0), progress: 0, presses, start, effects: Vec::new(), drive: Drive::default(), pressed: [false; 2], locked: false, held: None, refused: false }
    }

    fn state(&mut self) -> PlayerTick {
        let presses = self.hub.presses(self.player);
        let button = std::mem::replace(&mut self.presses, presses) != presses;
        let surface = self.inner.wheel_ground();
        let ground = std::array::from_fn(|i| {
            let id = surface.map_or(0, |s| s[i].0);
            (self.car.wheel_contact[i] && id != u16::MAX).then_some(id)
        });
        PlayerTick { motion: motion_of(&*self.inner, &self.car), ground, progress: self.progress, respawns: self.respawns, finish_ms: self.finish_ms, button }
    }

    fn move_car(&mut self, m: &CarMotion) {
        if let Err(e) = self.inner.set_motion(m)
            && !std::mem::replace(&mut self.refused, true)
        {
            eprintln!("Game mode: the car of player {} cannot be moved: {e}", self.player + 1);
        }
    }

    /// Takes the pedals from the driver when the car spins out, and gives them back.
    fn hands(&mut self) -> SimResult<()> {
        let locked = self.drive.spinning();
        if locked == self.locked {
            return Ok(());
        }
        self.locked = locked;
        if locked {
            let home = Rigid { rot: Quat::IDENTITY, from: Vec3::from_array(self.car.position), to: Vec3::ZERO };
            self.held = Some(Held { cams: RACE_CAMERAS.map(|c| (c, self.race_camera(c).map(|p| moved_pose(&p, &home)))), age: 0 });
        }
        for (action, _) in PEDALS.into_iter().zip(self.pressed).filter(|(_, p)| *p) {
            self.inner.push_input(Input::Switch { action, pressed: !locked })?;
        }
        Ok(())
    }

    fn apply_effects(&mut self, steady: bool) -> SimResult<()> {
        let effects = std::mem::take(&mut self.effects);
        for e in &effects {
            self.drive.start(*e);
            if let Effect::Blocks(b) = e {
                // On this simulation's thread, right before its tick.
                self.gates.set(self.seat, *b);
            }
        }
        if effects.contains(&Effect::Respawn) {
            if self.progress == 0 {
                let start = self.start;
                self.move_car(&start);
            } else {
                for pressed in [true, false] {
                    self.inner.push_input(Input::Switch { action: InputAction::Respawn, pressed })?;
                }
            }
        } else if let Some(m) = self.drive.step(&motion_of(&*self.inner, &self.car), steady) {
            self.move_car(&m);
        }
        self.hands()?;
        self.effects = effects;
        self.effects.clear();
        Ok(())
    }

    fn observe(&mut self, s: &SimSnapshot) {
        let now = (s.checkpoints_collected, s.laps_completed);
        self.progress += now.0.saturating_sub(self.seen.0) + now.1.saturating_sub(self.seen.1);
        self.seen = now;
        self.car = s.car;
        if std::mem::replace(&mut self.respawns, s.respawn_count) != s.respawn_count {
            self.drive.stop();
            self.held = None;
        }
        if let Some(h) = self.held.as_mut().filter(|_| !self.locked) {
            h.age += 1;
            if h.age >= CAMERA_BACK {
                self.held = None;
            }
        }
        self.finish_ms = s.race_completed.then(|| s.finish_time_ms.unwrap_or(s.race_time_ms as u32));
    }
}

impl Drop for ModeSim {
    fn drop(&mut self) {
        self.hub.close(self.player);
    }
}

impl Simulation for ModeSim {
    fn step(&mut self, ticks: u32) -> SimResult<SimSnapshot> {
        let mut last = None;
        for _ in 0..ticks {
            let state = self.state();
            self.hub.exchange(self.player, state, &mut self.effects);
            self.apply_effects(state.steady())?;
            let s = self.inner.step(1)?;
            self.observe(&s);
            last = Some(s);
        }
        last.map_or_else(|| self.inner.snapshot(), Ok)
    }

    fn restart(&mut self) -> SimResult<SimSnapshot> {
        self.drive.stop();
        self.hands()?;
        self.held = None;
        let s = self.inner.restart()?;
        (self.seen, self.progress) = ((0, 0), 0);
        self.observe(&s);
        self.presses = self.hub.presses(self.player);
        self.effects.clear();
        self.gates.set(self.seat, 0);
        self.hub.restart(self.player);
        Ok(s)
    }

    fn render_scene(&self) -> SimResult<RenderScene> {
        self.inner.render_scene()
    }
    fn mode(&self) -> Mode {
        self.inner.mode()
    }
    fn snapshot(&self) -> SimResult<SimSnapshot> {
        self.inner.snapshot()
    }
    fn push_input(&mut self, input: Input) -> SimResult<()> {
        if let Input::Switch { action, pressed } = input
            && let Some(i) = PEDALS.iter().position(|p| *p == action)
        {
            self.pressed[i] = pressed;
            if self.locked {
                return Ok(());
            }
        }
        self.inner.push_input(input)
    }
    fn car_model(&self) -> SimResult<Option<CarModel>> {
        self.inner.car_model()
    }
    fn wheel_states(&self) -> Option<[WheelState; 4]> {
        self.inner.wheel_states()
    }
    fn wheel_ground(&self) -> Option<[(u16, bool); 4]> {
        self.inner.wheel_ground()
    }
    fn wheel_slip(&self) -> Option<[WheelSlip; 4]> {
        self.inner.wheel_slip()
    }
    fn body_tilt(&self) -> Option<BodyTilt> {
        self.inner.body_tilt()
    }
    fn turbo_type(&self) -> Option<u8> {
        self.inner.turbo_type()
    }
    fn race_camera(&self, which: RaceCamera) -> Option<CameraPose> {
        let own = self.inner.race_camera(which);
        let Some(h) = &self.held else { return own };
        let Some(kept) = h.cams.iter().find(|(w, _)| *w == which).and_then(|(_, p)| *p) else { return own };
        let kept = moved_pose(&kept, &Rigid { rot: Quat::IDENTITY, from: Vec3::ZERO, to: Vec3::from_array(self.car.position) });
        match own {
            Some(own) if h.age > 0 => {
                let t = h.age as f32 / CAMERA_BACK as f32;
                Some(crate::interp::lerp_camera(&kept, &own, t * t * (3.0 - 2.0 * t)))
            }
            _ => Some(kept),
        }
    }
    fn render_scene_extras(&self) -> SimResult<Option<RenderSceneExtras>> {
        self.inner.render_scene_extras()
    }
    fn instance_block_names(&self) -> SimResult<Option<Vec<String>>> {
        self.inner.instance_block_names()
    }
    fn motion(&self) -> Option<CarMotion> {
        self.inner.motion()
    }
    /// A portal, which lies around this simulation: what is kept of a spin-out goes along.
    fn set_motion(&mut self, motion: &CarMotion) -> SimResult<()> {
        let before = motion_of(&*self.inner, &self.car);
        self.inner.set_motion(motion)?;
        self.drive.moved(before.rotation, motion.rotation);
        if let Some(h) = &mut self.held {
            let rot = (Quat::from_array(motion.rotation) * Quat::from_array(before.rotation).inverse()).normalize();
            for p in h.cams.iter_mut().filter_map(|(_, p)| p.as_mut()) {
                *p = moved_pose(p, &Rigid { rot, from: Vec3::ZERO, to: Vec3::ZERO });
            }
        }
        (self.car.position, self.car.rotation) = (motion.position, motion.rotation);
        Ok(())
    }
    fn car_body(&self) -> Option<tmf_scene::CarBody> {
        self.inner.car_body()
    }
}

/// The painted marks of one field.
#[derive(Default)]
struct Marks {
    fire: Mesh,
    water: Mesh,
}

/// Ids of the shapes in the renderer; they end with every (re)load of the track.
struct Shapes {
    cube: DynamicMeshId,
    round: DynamicMeshId,
    ring: DynamicMeshId,
    /// What rolls and lies there, in the order of [`Item::ALL`].
    things: [Option<DynamicMeshId>; Item::ALL.len()],
    /// Glass and core of the item boxes.
    item_box: [DynamicMeshId; 2],
    marks: Vec<(usize, DynamicMeshId, [f32; 4])>,
    /// The parts of the cars for the gold of a star: what covers the paint, and what glows over it.
    gold: [HashMap<DynamicMeshId, DynamicMeshId>; 2],
}

const FIRE: [f32; 4] = [1.0, 0.35, 0.05, 1.0];
const WATER: [f32; 4] = [0.1, 0.45, 1.0, 1.0];
const ROPE: [f32; 4] = [1.0, 0.6, 0.15, 1.0];
/// The alpha makes the renderer blend it like a ghost car.
const SHIELD: [f32; 3] = [0.4, 0.8, 1.0];
/// Height of a rolling hubcap above the road.
const SKIM: f32 = 0.06;
/// Farthest road from what rolls or lies on it.
const ROAD_NEAR: f32 = 1.1;

fn shot_color(i: Item) -> [f32; 3] {
    match i {
        Item::Tracer => tmf_kart::models::RED,
        Item::Comet => tmf_kart::models::BLUE,
        Item::Recoil => tmf_kart::models::AMBER,
        _ => tmf_kart::models::GREEN,
    }
}

/// How long the pictures run through the field after a box, one of them, and how long a sentence stays.
const ROLL: Duration = Duration::from_millis(700);
const ROLL_STEP: Duration = Duration::from_millis(70);
const HINT: Duration = Duration::from_secs(5);
/// From here on something that comes at a car is shown (m).
const DANGER_REACH: f32 = 120.0;

/// Items this program has explained, per seat of this computer.
static EXPLAINED: Mutex<[ItemSet; MAX_PLAYERS]> = Mutex::new([ItemSet::NONE; MAX_PLAYERS]);

/// A sound to play, for [`crate::sound::Sound::kart`].
#[derive(Clone, Copy, Debug)]
pub struct Noise {
    /// Whom it warns; `None`: it is for all.
    pub seat: Option<usize>,
    pub sound: KartSound,
    pub gain: f32,
    pub pan: f32,
    pub pitch: f32,
}

/// Time between two beeps: shorter the nearer it is.
fn beat(near: f32) -> f32 {
    0.45 - 0.33 * near
}

/// The item in a hand, since when, and whether its sentence is due.
#[derive(Clone, Copy)]
struct Hand {
    item: Item,
    since: Instant,
    new: bool,
}

/// A hubcap that seeks a car: where it was last, and how near it has been. Round a bend or in a loop it does not point at the
/// car for a while and still comes.
#[derive(Clone, Copy, Debug)]
struct Stalk {
    item: Item,
    at: Vec3,
    nearest: f32,
}

/// What comes at the car at `at` with the turn `q`: the nearest, its side and how near it is.
fn danger(shots: &[(Item, [f32; 3], [f32; 3])], at: Vec3, q: Quat, stalk: &mut Option<Stalk>) -> Option<(Item, f32, f32)> {
    let shots = shots.iter().map(|(i, before, now)| (*i, Vec3::from_array(*before), Vec3::from_array(*now)));
    let coming = shots.clone().filter_map(|(i, before, now)| {
        let (to, way) = (at - now, (now - before).try_normalize()?);
        let far = to.length();
        // One's own shot moves away.
        (far < DANGER_REACH && far > 0.1 && way.dot(to / far) > 0.75).then_some((i, now, far))
    });
    let mut found = coming.min_by(|a, b| a.2.total_cmp(&b.2));
    if let (None, Some(s)) = (found, *stalk) {
        // The way of 100 ms, between two pictures of a server. One that has turned away for good went for somebody else.
        let same = shots.filter(|(i, _, now)| *i == s.item && now.distance(s.at) < 14.0).min_by(|a, b| a.2.distance(s.at).total_cmp(&b.2.distance(s.at)));
        found = same.map(|(i, _, now)| (i, now, now.distance(at))).filter(|(.., far)| *far > 0.1 && *far < DANGER_REACH && *far < s.nearest + 30.0);
    }
    *stalk = found.filter(|f| matches!(f.0, Item::Tracer | Item::Comet)).map(|(item, now, far)| Stalk { item, at: now, nearest: stalk.map_or(far, |s| s.nearest.min(far)) });
    let (i, now, far) = found?;
    // The car looks along +Z, its right is -X.
    let from = (q.inverse() * (now - at)).normalize_or_zero();
    Some((i, (-from.x * 1.6).clamp(-1.0, 1.0), 1.0 - far / DANGER_REACH))
}

/// How long a blast is seen.
const BLAST: Duration = Duration::from_millis(1500);
/// And the blow that strikes a car.
const KNOCK: Duration = Duration::from_millis(900);

/// Places on the body of a car that shine with a star: nose, sides, cockpit, wheels, tail. Car axes, metres.
const POLISHED: [Vec3; 9] = [
    Vec3::new(0.0, 0.5, 2.1), Vec3::new(0.95, 0.75, 1.75), Vec3::new(-0.95, 0.75, 1.75), Vec3::new(0.6, 0.65, 0.3), Vec3::new(-0.6, 0.65, 0.3),
    Vec3::new(0.0, 1.0, -0.1), Vec3::new(1.0, 0.75, -1.2), Vec3::new(-1.0, 0.75, -1.2), Vec3::new(0.0, 0.9, -1.8),
];
/// Middles of the wheels on the road.
const WHEELS: [Vec3; 4] = [Vec3::new(0.86, 0.0, 1.78), Vec3::new(-0.86, 0.0, 1.78), Vec3::new(-0.88, 0.0, -1.2), Vec3::new(0.88, 0.0, -1.2)];

const POST: [f32; 4] = [0.25, 0.25, 0.28, 1.0];
/// A plate, its gate and its join share the colour of their channel.
const CHANNELS: [[f32; 3]; 6] = [[1.0, 0.8, 0.1], [0.2, 0.8, 1.0], [1.0, 0.4, 0.7], [0.5, 1.0, 0.3], [0.7, 0.5, 1.0], [1.0, 0.55, 0.2]];

fn channel_tint(channel: u8, bright: bool) -> [f32; 4] {
    let [r, g, b] = CHANNELS[usize::from(channel) % CHANNELS.len()].map(|v| if bright { v } else { 0.35 * v });
    [r, g, b, 1.0]
}

/// The render thread's side of a running mode.
pub struct Modes {
    kind: Kind,
    hub: Arc<dyn Rules>,
    /// The player of the first view.
    first: usize,
    course: Arc<Course>,
    faces: Option<Arc<Faces>>,
    marks: Vec<Marks>,
    /// Boxes across the checkpoints of a track without boxes of its own ([`rows`]).
    rows: Vec<BoxSpot>,
    /// Where those are not known: boxes that only show the checkpoints.
    boxes: Vec<Vec3>,
    shapes: Option<Shapes>,
    view: View,
    notes: Vec<Option<(&'static str, Instant)>>,
    hands: Vec<Option<Hand>>,
    dangers: Vec<Option<(Item, f32, f32)>>,
    stalks: Vec<Option<Stalk>>,
    noises: Vec<Noise>,
    /// Where bombs went off, and when.
    blasts: Vec<(Vec3, Instant)>,
    /// Who was struck, and when.
    knocks: Vec<(usize, Instant)>,
    puffs: Puffs,
    /// Players of this computer, from `first` on.
    seats: usize,
    /// The last beep for each seat, and where its view lies: -1 left to 1 right.
    beeped: [Option<Instant>; MAX_PLAYERS],
    columns: [f32; MAX_PLAYERS],
    /// Modes the track switched on, named at the start.
    switched_on: Vec<&'static str>,
    /// Since when a player's gamepad is missing.
    away: Vec<Option<Instant>>,
    ended: Option<Instant>,
    began: Instant,
    log: bool,
}

type Sims = (Box<dyn Simulation>, Vec<Box<dyn Simulation>>, Option<Modes>);

/// Puts the simulations of a race at this computer under the rules of the active mode. Without one they come back
/// untouched.
#[allow(clippy::too_many_arguments)]
pub fn attach(first: Box<dyn Simulation>, others: Vec<Box<dyn Simulation>>, gates: &Arc<Blocks>, who: Players, track: Option<&Path>, scene: &RenderScene, triggers: &[RaceTrigger], automated: bool) -> Sims {
    let kind = kind().and_then(|k| match who {
        Players::Several => Some(k),
        Players::One => k.items.then_some(Kind { fire_water: false, coop: false, items: true }),
        Players::Other => None,
    });
    let Some(kind) = kind else { return (first, others, None) };
    let course = course::current();
    let players = (others.len() + 1).min(MAX_PLAYERS);
    let (environment, blocks) = track.map(track_blocks).and_then(|r| r.inspect_err(|e| eprintln!("Game mode: blocks of the track unreadable: {e}")).ok()).unwrap_or_default();
    let (mut marks, mut boxes, mut across, mut faces) = (Vec::new(), Vec::new(), Vec::new(), None);
    let clock = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
    let options = crate::experiment::options();
    let mut game = Game::new(players, if automated { 1 } else { clock }).with_options_on(&options, &course);
    if kind.fire_water {
        let mut fields = Fields::from_blocks(&environment, &blocks);
        marks = paint(&mut fields, scene);
        println!("Fire and water: {} fields on {} blocks", marks.len(), fields.tiles().count());
        game = game.with_fire_water(fields);
    }
    if kind.coop {
        println!("Co-op: {} gates", gates.list().len());
        game = game.with_coop(&course.objects);
    }
    if kind.items {
        item_hud::prepare();
        let placed: Vec<_> = course.objects.item_boxes().map(BoxSpot::from).collect();
        let f = Faces::of(scene);
        faces = Some(f.clone());
        if placed.is_empty() && !options.items.on_track(course.items_allowed()).is_empty() {
            across = rows_of(triggers, &options, &f);
            boxes = shown_boxes(&options, &environment, &blocks);
        }
        println!("Items: {} boxes on the track, {} across its checkpoints", placed.len(), across.len());
        let all = if placed.is_empty() { across.clone() } else { placed };
        game = game.with_boxes(all, Some(f));
    }
    let hub = Hub::new(game);
    let mut sims: Vec<Box<dyn Simulation>> = Vec::new();
    for (k, sim) in std::iter::once(first).chain(others).enumerate() {
        // Never more than the seats of the setup page; a further one would drive without the mode.
        sims.push(if k < players { Box::new(ModeSim::new(sim, hub.clone(), gates.clone(), k, k)) as Box<dyn Simulation> } else { sim });
    }
    let first = sims.remove(0);
    let modes = Modes { faces, marks, rows: across, boxes, away: vec![None; players], ..Modes::new(kind, hub, 0, players, course, automated) };
    (first, sims, Some(modes))
}

/// The same for the one car of this computer in a network race, which drives as player `me` under the rules of the server.
pub fn attach_online(sim: Box<dyn Simulation>, rules: Arc<dyn Rules>, me: usize, gates: &Arc<Blocks>, track: Option<&Path>, triggers: &[RaceTrigger], automated: bool) -> (Box<dyn Simulation>, Option<Modes>) {
    let Some(kind) = kind().filter(|_| sim.mode() == Mode::Live) else { return (sim, None) };
    let course = course::current();
    let without = kind.items && !course.items_allowed().is_empty() && course.objects.item_boxes().next().is_none();
    let blocks = track.filter(|_| without).map(track_blocks).and_then(|r| r.inspect_err(|e| eprintln!("Game mode: blocks of the track unreadable: {e}")).ok());
    let boxes = blocks.map(|(environment, blocks)| shown_boxes(&crate::experiment::options(), &environment, &blocks)).unwrap_or_default();
    // A server that does not know the track asks where a projectile meets a wall.
    let faces = if kind.items { sim.render_scene().inspect_err(|e| eprintln!("Game mode: the walls of the track are not known: {e}")).ok().map(|s| Faces::of(&s)) } else { None };
    if kind.items {
        item_hud::prepare();
    }
    let rows = faces.as_ref().filter(|_| without).map(|f| rows_of(triggers, &crate::experiment::options(), f)).unwrap_or_default();
    let sim = Box::new(ModeSim::new(sim, rules.clone(), gates.clone(), me, 0));
    (sim, Some(Modes { rows, boxes, faces, ..Modes::new(kind, rules, me, tmf_mp::MAX_PLAYERS, course, automated) }))
}

fn rows_of(triggers: &[RaceTrigger], o: &Options, faces: &Faces) -> Vec<BoxSpot> {
    rows::of_track(triggers, u32::from(o.items.checkpoints), faces)
}

fn track_blocks(track: &Path) -> Result<(String, Vec<TrackBlock>), String> {
    let raw = std::fs::read(track).map_err(|e| e.to_string())?;
    let bytes = tmf_editor::challenge::challenge_bytes(&raw).map_err(|e| e.to_string())?;
    let c = tmf_editor::Challenge::parse(&bytes).map_err(|e| e.to_string())?;
    let blocks = c.blocks.iter().filter(|b| !b.is_free()).map(|b| TrackBlock { name: b.name.clone(), cell: b.pos, dir: b.dir as u8, flags: b.flags }).collect();
    Ok((c.environment(), blocks))
}

/// None if not every checkpoint gives an item: which one is next depends on the player.
fn shown_boxes(o: &Options, environment: &str, blocks: &[TrackBlock]) -> Vec<Vec3> {
    if o.items.checkpoints > 1 { Vec::new() } else { checkpoint_boxes(environment, blocks) }
}

/// Boxes that show where an item comes from: three across a flat checkpoint, one in the middle of the others.
fn checkpoint_boxes(environment: &str, blocks: &[TrackBlock]) -> Vec<Vec3> {
    const FLAT: [&str; 4] = ["StadiumRoadMainCheckpoint", "StadiumRoadDirtCheckpoint", "StadiumPlatformCheckpoint", "StadiumGrassCheckpoint"];
    let mut out = Vec::new();
    for b in blocks.iter().filter(|b| environment == "Stadium" && b.name.contains("Checkpoint")) {
        let row: &[f32] = if FLAT.contains(&b.name.as_str()) { &[-6.0, 0.0, 6.0] } else { &[0.0] };
        let tile = Tile { field: 0, cell: b.cell, along_x: b.dir & 1 == 1, low: Element::Fire };
        out.extend(row.iter().map(|&across| Vec3::from_array(tile.point(16.0, across)) + Vec3::Y * 2.8));
    }
    out
}

/// Upward faces of the static scene over some cells.
struct Floor {
    faces: BTreeMap<[u8; 3], Vec<[Vec3; 3]>>,
}

/// Highest road surface above the floor of its cell; what is higher belongs to signs and roofs.
const ROAD_TOP: f32 = 4.0;

impl Floor {
    fn new(scene: &RenderScene, cells: impl Iterator<Item = [u8; 3]>) -> Floor {
        let mut faces: BTreeMap<[u8; 3], Vec<[Vec3; 3]>> = cells.map(|c| (c, Vec::new())).collect();
        let bounds: Vec<Option<(Vec3, Vec3)>> = scene
            .meshes
            .iter()
            .map(|m| m.vertices.iter().map(|v| Vec3::from_array(v.position)).fold(None, |b, p| Some(b.map_or((p, p), |(lo, hi): (Vec3, Vec3)| (lo.min(p), hi.max(p))))))
            .collect();
        for i in scene.instances.iter().filter(|i| i.visible && i.lod_level == 0 && i.layer == RenderLayer::World) {
            let (Some(mesh), Some(Some((lo, hi)))) = (scene.meshes.get(i.mesh as usize), bounds.get(i.mesh as usize)) else { continue };
            let world = Mat4::from_cols_array_2d(&i.transform);
            let corners = (0..8).map(|c| world.transform_point3(Vec3::select(glam::BVec3::new(c & 1 != 0, c & 2 != 0, c & 4 != 0), *hi, *lo)));
            let (lo, hi) = corners.fold((Vec3::MAX, Vec3::MIN), |(l, h), p| (l.min(p), h.max(p)));
            let mut near: Vec<_> = faces.iter_mut().filter(|(c, _)| overlaps(**c, lo, hi)).collect();
            if near.is_empty() {
                continue;
            }
            for t in mesh.indices.chunks_exact(3) {
                let corner = |k: usize| mesh.vertices.get(t[k] as usize).map(|v| world.transform_point3(Vec3::from_array(v.position)));
                let (Some(a), Some(b), Some(c)) = (corner(0), corner(1), corner(2)) else { continue };
                if (b - a).cross(c - a).normalize_or_zero().y.abs() < 0.7 {
                    continue;
                }
                let (lo, hi) = (a.min(b).min(c), a.max(b).max(c));
                for (_, list) in near.iter_mut().filter(|(cell, _)| overlaps(**cell, lo, hi)) {
                    list.push([a, b, c]);
                }
            }
        }
        Floor { faces }
    }

    /// Height of the road at a point of `cell`.
    fn height(&self, cell: [u8; 3], x: f32, z: f32) -> Option<f32> {
        let base = f32::from(cell[1]) * CELL[1];
        let heights = self.faces.get(&cell)?.iter().filter_map(|[a, b, c]| {
            let det = (b.z - c.z) * (a.x - c.x) + (c.x - b.x) * (a.z - c.z);
            if det.abs() < 1e-6 {
                return None;
            }
            let u = ((b.z - c.z) * (x - c.x) + (c.x - b.x) * (z - c.z)) / det;
            let v = ((c.z - a.z) * (x - c.x) + (a.x - c.x) * (z - c.z)) / det;
            let w = 1.0 - u - v;
            (u >= -1e-3 && v >= -1e-3 && w >= -1e-3).then_some(u * a.y + v * b.y + w * c.y)
        });
        heights.filter(|y| (0.0..ROAD_TOP).contains(&(y - base))).max_by(f32::total_cmp)
    }
}

fn overlaps(cell: [u8; 3], lo: Vec3, hi: Vec3) -> bool {
    let base = Vec3::new(f32::from(cell[0]) * CELL[0], f32::from(cell[1]) * CELL[1], f32::from(cell[2]) * CELL[2]);
    let top = base + Vec3::new(CELL[0], ROAD_TOP, CELL[2]);
    lo.cmple(top).all() && hi.cmpge(base).all()
}

/// Paints the fields onto the road: triangles for fire, bars for water, so that they differ without colour too. A block
/// where nothing can be painted is taken out of the rules.
fn paint(fields: &mut Fields, scene: &RenderScene) -> Vec<Marks> {
    const LIFT: f32 = 0.04;
    const LENGTH: f32 = 1.6;
    const WIDTH: f32 = 2.6;
    let floor = Floor::new(scene, fields.tiles().map(|t| t.cell));
    let mut marks: Vec<Marks> = (0..fields.len()).map(|_| Marks::default()).collect();
    fields.retain(|t| {
        let at = |along: f32, across: f32| {
            let p = t.point(along, across);
            floor.height(t.cell, p[0], p[2]).map(|y| Vec3::new(p[0], y + LIFT, p[2]))
        };
        let Some(m) = marks.get_mut(t.field) else { return false };
        let mut painted = [0; 2];
        for (row, column, side) in (0..8).flat_map(|r| (0..4).flat_map(move |c| [-1.0f32, 1.0].map(|s| (r, c, s)))) {
            let (along, across) = (1.2 + 4.0 * row as f32, side * (3.0 + 3.0 * column as f32));
            let corner = |a: f32, c: f32| at(along + a * LENGTH, across + c * WIDTH);
            let (Some(a), Some(b), Some(c), Some(d), Some(tip)) = (corner(0.0, -0.5), corner(0.0, 0.5), corner(1.0, 0.5), corner(1.0, -0.5), corner(1.0, 0.0)) else { continue };
            let heights = [a.y, b.y, c.y, d.y];
            // A kerb or wall runs through the mark.
            if heights.iter().copied().fold(f32::MIN, f32::max) - heights.iter().copied().fold(f32::MAX, f32::min) > 0.4 {
                continue;
            }
            painted[usize::from(side > 0.0)] += 1;
            match t.element(across) {
                Element::Fire => push_face(&mut m.fire, &[a, b, tip]),
                Element::Water => push_face(&mut m.water, &[a, b, c, d]),
            }
        }
        painted.iter().all(|n| *n >= 4)
    });
    marks
}

/// Adds a flat polygon that looks up.
fn push_face(m: &mut Mesh, corners: &[Vec3]) {
    let base = m.vertices.len() as u32;
    let up = (corners[1] - corners[0]).cross(corners[2] - corners[0]).y > 0.0;
    m.vertices.extend(corners.iter().map(|p| Vertex { position: p.to_array(), normal: [0.0, 1.0, 0.0], color: [1.0; 4], uv0: [0.0; 2] }));
    for i in 1..corners.len() as u32 - 1 {
        m.indices.extend(if up { [base, base + i, base + i + 1] } else { [base, base + i + 1, base + i] });
    }
}

/// Item keys of a keyboard player: next to the driving keys and without another job. Shift would be nearer to the
/// arrows, but five presses open the sticky keys of Windows.
fn item_keys(d: Device, map: &KeyMap) -> Vec<KeyCode> {
    match d {
        Device::Wasd => vec![KeyCode::KeyQ],
        // Beside the arrows, and left of the right shift key for keyboards without a number pad.
        Device::Arrows => vec![KeyCode::Numpad1, KeyCode::Slash],
        Device::Keyboard => [KeyCode::KeyQ, KeyCode::KeyX, KeyCode::Slash].into_iter().find(|k| map.actions(*k).next().is_none()).into_iter().collect(),
        Device::Pad(_) | Device::Scripted => Vec::new(),
    }
}

/// One of the players uses items with this key, whatever else it does in a race for one.
pub fn is_item_key(code: KeyCode, devices: &[Device], map: &KeyMap) -> bool {
    devices.iter().any(|d| item_keys(*d, map).contains(&code))
}

/// What is printed on the item keys or the button of `d`; `None`: the only player, who has every device.
pub fn item_label(d: Option<Device>, map: &KeyMap, pad: &Pad) -> String {
    let button = match d {
        Some(Device::Pad(id)) => pad.item_label(Some(id)),
        None => pad.item_label(None),
        _ => None,
    };
    let keys = item_keys(d.unwrap_or(Device::Keyboard), map).into_iter().map(printed);
    keys.chain(button.map(String::from)).collect::<Vec<_>>().join(" / ")
}

/// A key as the keyboard layout in use has it.
fn printed(code: KeyCode) -> String {
    let name = tmf_ui::settings::key_name(code);
    #[cfg(windows)]
    if !name.starts_with("Numpad") {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VK_TO_CHAR, MAPVK_VSC_TO_VK, MapVirtualKeyW};
        use winit::platform::scancode::PhysicalKeyExtScancode;
        if let Some(scan) = winit::keyboard::PhysicalKey::Code(code).to_scancode() {
            // SAFETY: plain values in and out. The top bit marks a dead key.
            let c = unsafe { MapVirtualKeyW(MapVirtualKeyW(scan, MAPVK_VSC_TO_VK), MAPVK_VK_TO_CHAR) } & 0xffff;
            if let Some(c) = char::from_u32(c).filter(|c| !c.is_control() && !c.is_whitespace()) {
                return c.to_uppercase().to_string();
            }
        }
    }
    tmf_ui::settings::key_label(&name)
}

impl Modes {
    fn new(kind: Kind, hub: Arc<dyn Rules>, first: usize, players: usize, course: Arc<Course>, log: bool) -> Modes {
        Modes {
            kind,
            hub,
            first,
            switched_on: course.modes().collect(),
            course,
            faces: None,
            marks: Vec::new(),
            rows: Vec::new(),
            boxes: Vec::new(),
            shapes: None,
            view: View::default(),
            notes: vec![None; players],
            hands: vec![None; players],
            dangers: vec![None; players],
            stalks: vec![None; players],
            noises: Vec::new(),
            blasts: Vec::new(),
            knocks: Vec::new(),
            puffs: Puffs::default(),
            seats: 1,
            beeped: [None; MAX_PLAYERS],
            columns: [0.0; MAX_PLAYERS],
            away: Vec::new(),
            ended: None,
            began: Instant::now(),
            log,
        }
    }

    pub fn rules(&self) -> Arc<dyn Rules> {
        self.hub.clone()
    }

    /// The only view is that of player `k`.
    pub fn follow(&mut self, k: usize) {
        self.first = k;
    }

    /// Item button of everybody at this computer.
    pub fn press_all(&self) {
        (0..self.seats).for_each(|k| self.hub.press(self.first + k));
    }

    /// Item button of the only player at this computer, who has every device.
    pub fn solo_key(&self, code: KeyCode, map: &KeyMap) {
        self.key(code, &[Device::Keyboard], map);
    }

    pub fn solo_pad(&self, pad: &mut Pad, blocked: bool) {
        if pad.take_item() && !blocked {
            self.hub.press(self.first);
        }
    }

    pub fn key(&self, code: KeyCode, devices: &[Device], map: &KeyMap) {
        for (k, d) in devices.iter().enumerate() {
            if item_keys(*d, map).contains(&code) {
                self.hub.press(self.first + k);
            }
        }
    }

    /// Item buttons of the gamepads, and who has left: a pad that stays unplugged.
    pub fn pads(&mut self, devices: &[Device], pad: &mut Pad, blocked: bool) {
        let now = Instant::now();
        for (k, away) in self.away.iter_mut().enumerate() {
            let Some(&Device::Pad(id)) = devices.get(k) else { continue };
            let pressed = pad.device(id).map(|p| p.take_item());
            let was = away.is_some_and(|t| now >= t + AWAY);
            match pressed {
                Some(true) if !blocked => {
                    self.hub.press(k);
                    *away = None;
                }
                Some(_) => *away = None,
                None => {
                    away.get_or_insert(now);
                }
            }
            let is = away.is_some_and(|t| now >= t + AWAY);
            if is != was {
                self.hub.set_left(k, is);
            }
        }
    }

    /// Players who have left the race.
    pub fn gone(&self) -> impl Iterator<Item = usize> + '_ {
        let now = Instant::now();
        self.away.iter().enumerate().filter(move |(_, t)| t.is_some_and(|t| now >= t + AWAY)).map(|(k, _)| k)
    }

    /// The portals of the race, which are there after the modes.
    pub fn set_portals(&self, all: Shared) {
        if let Some(f) = &self.faces {
            let _ = f.portals.set(all);
        }
    }

    /// The boxes across the checkpoints, for a server that does not know the track; `None` if it needs none.
    pub fn reported_rows(&self) -> Option<&[BoxSpot]> {
        (self.kind.items && self.course.objects.item_boxes().next().is_none()).then_some(&self.rows)
    }

    /// After how many ticks a projectile meets a wall.
    pub fn first_wall(&self, f: &Flight) -> Option<u32> {
        items::first_wall(self.faces.as_deref()?, f)
    }

    /// The car of player `k` turns after a hit.
    pub fn spinning(&self, k: usize) -> bool {
        self.view.cars.get(k).is_some_and(|c| c.spinning)
    }

    /// Time of the team once all are in: that of the last one.
    pub fn team_ms(&self) -> Option<u32> {
        self.view.team_ms
    }

    /// When the rules ended the race.
    pub fn ended(&self) -> Option<Instant> {
        self.ended
    }

    /// Creates the shapes in the renderer, after every load of the track.
    /// The cars are there already.
    pub fn load_shapes(&mut self, scene: &mut SceneRenderer) {
        let of_class = |scene: &mut SceneRenderer, m: &Mesh, class| scene.add_dynamic_mesh(m, DynamicMaterial { class, color: [1.0; 4], texture: None });
        let item_box = [of_class(scene, &item_box::shell(), MaterialClass::AlphaBlend), of_class(scene, &item_box::core(), MaterialClass::Opaque)];
        scene.set_vertex_glass(item_box[0]);
        let mut add = |m: &Mesh| of_class(scene, m, MaterialClass::Opaque);
        let mut marks = Vec::new();
        for (field, m) in self.marks.iter().enumerate() {
            for (mesh, color) in [(&m.fire, FIRE), (&m.water, WATER)] {
                if !mesh.indices.is_empty() {
                    marks.push((field, add(mesh), color));
                }
            }
        }
        let things = if self.kind.items { Item::ALL.map(|i| tmf_kart::models::thing(i).map(|s| add(&s.mesh()))) } else { Default::default() };
        let gold = [MaterialClass::Opaque, MaterialClass::Additive].map(|c| if self.kind.items { scene.add_unpolished_cars(c) } else { HashMap::new() });
        let mut add = |m: &Mesh| of_class(scene, m, MaterialClass::Opaque);
        self.shapes = Some(Shapes { gold, things, cube: add(&mesh_gen::cube()), round: add(&tmf_render::synth::sphere_mesh(24, 48)), ring: add(&tmf_kart::models::ring().mesh()), item_box, marks });
    }

    /// Takes the state of the rules and adds the shapes to every view, see [`Modes::draw`].
    pub fn frame(&mut self, now: Instant, alpha: f32, cars: &[&CarState], views: &mut [Vec<DynamicObject>]) {
        self.seats = views.len();
        self.update(now);
        if self.kind.items {
            self.take_hands(now);
            for (k, (d, stalk)) in self.dangers.iter_mut().zip(&mut self.stalks).enumerate() {
                *d = cars.get(k).and_then(|c| danger(&self.view.shots, Vec3::from_array(c.position), Quat::from_array(c.rotation).normalize(), stalk));
            }
            self.warn(now);
        }
        let mut puffs = std::mem::take(&mut self.puffs);
        puffs.clear();
        self.draw(now, self.hub.shot_alpha(alpha), cars, views, &mut puffs);
        self.puffs = puffs;
    }

    /// Fire, smoke and sparks of the last [`Modes::frame`]; `None` without items.
    pub fn puffs(&self) -> Option<&Puffs> {
        self.kind.items.then_some(&self.puffs)
    }

    /// Where the views of the players lie across the screen, for the side their warnings come from.
    pub fn set_columns(&mut self, rects: impl Iterator<Item = [u32; 4]>, width: u32) {
        for (c, r) in self.columns.iter_mut().zip(rects) {
            *c = (2 * r[0] + r[2]) as f32 / width.max(1) as f32 - 1.0;
        }
    }

    /// Every seat of this computer has beeps of its own, in its own pitch. Alone the side is that of what comes, in split
    /// screen that of the player's view.
    fn warn(&mut self, now: Instant) {
        const TONES: [f32; MAX_PLAYERS] = [1.0, 1.26, 0.84, 1.5];
        for seat in 0..self.seats.min(MAX_PLAYERS) {
            let Some((item, side, near)) = self.dangers.get(self.first + seat).copied().flatten() else {
                self.beeped[seat] = None;
                continue;
            };
            if self.beeped[seat].is_some_and(|t| now.saturating_duration_since(t).as_secs_f32() < beat(near)) {
                continue;
            }
            self.beeped[seat] = Some(now);
            let sound = if item == Item::Comet { KartSound::WarnFirst } else { KartSound::Warn };
            let pan = if self.seats > 1 { (1.5 * self.columns[seat] + 0.2 * side).clamp(-1.0, 1.0) } else { side * 0.8 };
            self.noise(Noise { seat: Some(seat), sound, gain: 0.35 + 0.35 * near, pan, pitch: TONES[seat] * (1.0 + 0.3 * near) });
        }
    }

    /// A bomb that is no longer there has gone off where it was; over the network nothing else says so.
    fn find_blasts(&mut self, was: &View, now: Instant) {
        self.blasts.retain(|(_, t)| now.saturating_duration_since(*t) < BLAST);
        let bombs = |v: &View| v.shots.iter().filter(|s| s.0 == Item::Bomb).map(|s| Vec3::from_array(s.2)).collect::<Vec<_>>();
        let mut there = bombs(&self.view);
        for old in bombs(was) {
            // The way of 100 ms, between two pictures of a server, at 500 km/h.
            match there.iter().position(|p| p.distance(old) < 14.0) {
                Some(i) => drop(there.swap_remove(i)),
                None => {
                    self.blasts.push((old, now));
                    self.noise(Noise { seat: None, sound: KartSound::Boom, gain: 0.9, pan: 0.0, pitch: 1.0 });
                }
            }
        }
    }

    /// Whoever begins to turn was struck; a recorded race says it only so.
    fn find_knocks(&mut self, was: &View, now: Instant) {
        self.knocks.retain(|(_, t)| now.saturating_duration_since(*t) < KNOCK);
        for k in 0..self.view.cars.len() {
            let (Some(old), new) = (was.cars.get(k).copied(), self.view.cars[k]) else { continue };
            if new.spinning && !old.spinning {
                self.knock(k, now);
            }
            if new.surge && !old.surge {
                self.noise(Noise { seat: None, sound: KartSound::Star, gain: self.loud(k), pan: 0.0, pitch: 1.0 });
            }
        }
    }

    fn knock(&mut self, k: usize, now: Instant) {
        // The event and the picture of the same blow.
        if !self.knocks.iter().any(|(j, _)| *j == k) {
            self.knocks.push((k, now));
            self.noise(Noise { seat: None, sound: KartSound::Hit, gain: self.loud(k), pan: 0.0, pitch: 1.0 });
        }
    }

    /// Players of other computers are heard only faintly.
    fn loud(&self, player: usize) -> f32 {
        if (self.first..self.first + self.seats).contains(&player) { 0.8 } else { 0.2 }
    }

    /// A recorded race jumps to another place: nothing that is gone now went off.
    pub fn forget(&mut self) {
        self.view = View::default();
        self.blasts.clear();
        self.knocks.clear();
    }

    fn noise(&mut self, n: Noise) {
        // Nobody takes them without a sound device.
        if self.noises.len() < 8 {
            self.noises.push(n);
        }
    }

    /// What is to be heard since the last call.
    pub fn noises(&mut self) -> impl Iterator<Item = Noise> {
        std::mem::take(&mut self.noises).into_iter()
    }

    fn update(&mut self, now: Instant) {
        let (view, events) = self.hub.look();
        let was = std::mem::replace(&mut self.view, view);
        if events.contains(&Event::Restarted) {
            self.blasts.clear();
            self.knocks.clear();
        } else if self.kind.items {
            self.find_blasts(&was, now);
            self.find_knocks(&was, now);
        }
        for e in events {
            if self.log {
                println!("Game mode: {e:?}");
            }
            let (player, text) = match e {
                // The rope of the winch says enough.
                Event::Hit { player, item, .. } if item != Item::Winch => {
                    self.knock(player, now);
                    continue;
                }
                Event::WrongField { player, .. } => (player, "|Modes|Wrong colour: you slow down"),
                Event::Freed { player } => (player, "|Modes|Gates open for you"),
                _ => continue,
            };
            if let Some(n) = self.notes.get_mut(player) {
                *n = Some((text, now));
            }
        }
        self.ended = self.view.over.map(|_| self.ended.unwrap_or(now));
    }

    /// Remembers since when each hand holds its item.
    fn take_hands(&mut self, now: Instant) {
        for (k, (hand, car)) in self.hands.iter_mut().zip(&self.view.cars).enumerate() {
            match car.hand {
                Some(item) if hand.is_none_or(|h| h.item != item) => {
                    // Players of other computers have no seat here.
                    let mut known = EXPLAINED.lock().unwrap_or_else(|e| e.into_inner());
                    let mut new = false;
                    if let Some(s) = known.get_mut(k.wrapping_sub(self.first)) {
                        new = !s.has(item);
                        *s = s.with(item);
                    }
                    *hand = Some(Hand { item, since: now, new });
                }
                Some(_) => {}
                None => *hand = None,
            }
        }
    }

    /// The point of the track next to `p` and the way its face looks: below, else to the sides or above (loop, wall). `p` may
    /// lie a little under the face, as the middle of a car does.
    fn ground(&self, p: Vec3) -> Option<(Vec3, Vec3)> {
        const UNDER: f32 = 0.3;
        let faces = self.faces.as_ref()?;
        let near = |d: Vec3| {
            let (from, way) = (p - d * UNDER, d * (UNDER + ROAD_NEAR));
            let (share, n) = faces.face(from.to_array(), (from + way).to_array())?;
            let (at, n) = (from + way * share, Vec3::from_array(n));
            Some((at.distance(p), at, if n.dot(d) > 0.0 { -n } else { n }))
        };
        let found = near(Vec3::NEG_Y).filter(|(_, _, n)| n.y > 0.35).or_else(|| {
            let around = (0..27).filter(|k| *k != 13).map(|k| (Vec3::new((k % 3) as f32, (k / 3 % 3) as f32, (k / 9) as f32) - Vec3::ONE).normalize());
            around.filter_map(near).min_by(|a, b| a.0.total_cmp(&b.0))
        });
        let (_, at, n) = found?;
        // The foot of the perpendicular.
        let (_, foot, m) = near(-n).filter(|(.., m)| m.dot(n) > 0.8).unwrap_or((0.0, at, n));
        Some((foot, m))
    }

    /// `cars`: each player's car as shown; `alpha`: how far the frame is between the last two ticks.
    fn draw(&self, now: Instant, alpha: f32, cars: &[&CarState], views: &mut [Vec<DynamicObject>], puffs: &mut Puffs) {
        let Some(s) = &self.shapes else { return };
        let mut out = Vec::new();
        for (_, mesh, tint) in s.marks.iter().filter(|(f, ..)| !self.view.opened.contains(f)) {
            out.push(DynamicObject { mesh: *mesh, transform: Mat4::IDENTITY, tint: *tint });
        }
        let t = now.duration_since(self.began).as_secs_f32();
        let turn = Quat::from_rotation_y(t * 1.5);
        // A cube on its corner.
        let tilt = Quat::from_rotation_arc(Vec3::ONE.normalize(), Vec3::Y);
        // On a server the rules may have other boxes than this computer found, or none; then the checkpoints are shown.
        let across = self.rows.iter().copied().filter(|_| self.rows.len() == self.view.boxes.len());
        let placed = self.course.objects.item_boxes().map(BoxSpot::from).chain(across).zip(&self.view.boxes).filter(|(_, there)| **there);
        let placed = placed.map(|(b, _)| (Vec3::from_array(b.ground) + Vec3::from_array(b.up) * 1.1, Vec3::from_array(b.up)));
        let hints = self.boxes.iter().filter(|_| self.view.boxes.is_empty()).map(|p| (*p, Vec3::Y));
        for (i, (p, up)) in hints.chain(placed).enumerate() {
            // Neighbours are not in step.
            let a = 0.8 * t + 0.9 * i as f32;
            let p = p + up * (0.35 + 0.12 * (2.2 * a).sin());
            let upright = Quat::from_rotation_arc(Vec3::Y, up);
            let turns = [Quat::from_rotation_y(a) * Quat::from_rotation_z(0.35 * (0.7 * a).sin()) * tilt, Quat::from_rotation_y(-1.6 * a)];
            for (mesh, turn) in s.item_box.into_iter().zip(turns) {
                out.push(DynamicObject { mesh, transform: Mat4::from_rotation_translation(upright * turn, p), tint: [1.0; 4] });
            }
        }
        for (item, p) in &self.view.traps {
            // The car's middle is above the road.
            let at = Vec3::from_array(*p);
            let (at, up) = self.ground(at).unwrap_or((at - Vec3::Y * 0.7, Vec3::Y));
            if let Some(mesh) = s.things[*item as usize] {
                let turn = Quat::from_rotation_arc(Vec3::Y, up) * Quat::from_rotation_y(at.x + at.z);
                puffs.shadow(at, up, 0.95, 0.5);
                let size = if *item == Item::Oil { 1.1 } else { 1.3 };
                out.push(DynamicObject { mesh, transform: Mat4::from_scale_rotation_translation(Vec3::splat(size), turn, at), tint: [1.0; 4] });
            }
        }
        for (item, before, at) in &self.view.shots {
            let (before, at) = (Vec3::from_array(*before), Vec3::from_array(*at));
            let p = before.lerp(at, alpha.clamp(0.0, 1.0));
            let ahead = (at - before).normalize_or(Vec3::Z);
            let Some(mesh) = s.things[*item as usize] else { continue };
            // On the road like a disc; in the air it keeps lying the way it goes.
            let side = ahead.cross(Vec3::Y).normalize_or(Vec3::X);
            let (p, up) = self.ground(p).unwrap_or((p - Vec3::Y * 0.5, side.cross(ahead)));
            let turn = Quat::from_rotation_arc(Vec3::Y, up.normalize_or(Vec3::Y));
            if *item == Item::Bomb {
                // Rolls along, and swells while its time runs out.
                let q = Quat::from_axis_angle(side, -p.dot(ahead) / 0.7);
                let size = 0.7 + 0.05 * (30.0 * t).sin();
                let middle = p + up * size;
                let transform = Mat4::from_translation(middle) * Mat4::from_scale_rotation_translation(Vec3::splat(size), q, q * Vec3::Y * -size);
                out.push(DynamicObject { mesh, transform, tint: [1.0; 4] });
                puffs.shadow(p, up, 0.8 * size, 0.75);
                puffs.ball(middle, size);
                puffs.fuse(transform.transform_point3(tmf_kart::models::FUSE_END), t);
                continue;
            }
            let size = if *item == Item::Volley { 0.48 } else { 0.6 };
            out.push(DynamicObject { mesh, transform: Mat4::from_scale_rotation_translation(Vec3::splat(size), turn * Quat::from_rotation_y(-16.0 * t), p + up * SKIM), tint: [1.0; 4] });
            puffs.shadow(p, up, size, 0.8);
            puffs.rim(p + up * SKIM, up, size);
            let [r, g, b] = shot_color(*item);
            puffs.rolling(p, ahead, up, size, [r, g, b], t);
        }
        if self.kind.coop {
            self.draw_plates(s, &mut out);
        }
        for (car, _) in cars.iter().zip(&self.view.cars).filter(|(_, c)| c.shield) {
            let (p, q) = (Vec3::from_array(car.position), Quat::from_array(car.rotation).normalize());
            // Three thin rings around the car and only a breath of a dome, so that the car stays in sight.
            let [r, g, b] = SHIELD;
            let mut part = |mesh, scale: Vec3, up: f32, a: f32| {
                out.push(DynamicObject { mesh, transform: Mat4::from_scale_rotation_translation(scale, q, p + q * Vec3::Y * up), tint: [r, g, b, a] });
            };
            part(s.round, Vec3::new(1.8, 1.3, 2.9), 0.2, 0.07);
            for (share, up) in [(1.0, 0.2), (0.92, 0.2 + 0.39 * 1.3), (0.7, 0.2 + 0.71 * 1.3)] {
                part(s.ring, Vec3::new(1.8 * share, 1.0, 2.9 * share), up, 0.75);
            }
        }
        for (k, since) in &self.knocks {
            let Some(car) = cars.get(*k) else { continue };
            let (p, up) = (Vec3::from_array(car.position), Quat::from_array(car.rotation).normalize() * Vec3::Y);
            puffs.knock(p, up, now.saturating_duration_since(*since).as_secs_f32().min(KNOCK.as_secs_f32()), KNOCK.as_secs_f32());
        }
        for (k, (car, _)) in cars.iter().zip(&self.view.cars).enumerate().filter(|(_, (_, c))| c.spinning) {
            let (p, q) = (Vec3::from_array(car.position), Quat::from_array(car.rotation).normalize());
            for (i, w) in WHEELS.into_iter().enumerate() {
                puffs.skid(p + q * w, q * Vec3::Y, (4 * k + i) as u32, t);
            }
        }
        for (at, since) in &self.blasts {
            let age = now.saturating_duration_since(*since).as_secs_f32().min(BLAST.as_secs_f32());
            let (at, up) = self.ground(*at).unwrap_or((*at, Vec3::Y));
            puffs.blast(at, up, age, BLAST.as_secs_f32(), items::BOMB_REACH);
        }
        // Barriers side by side, and a rope of links.
        for [a, b] in &self.view.fences {
            let (a, b) = (Vec3::from_array(*a) - Vec3::Y * 0.7, Vec3::from_array(*b) - Vec3::Y * 0.7);
            let Some(mesh) = s.things[Item::Fence as usize] else { continue };
            let turn = Quat::from_rotation_arc(Vec3::X, (b - a).normalize_or(Vec3::X));
            // One is two units wide.
            let n = (a.distance(b) / 2.4).round().clamp(1.0, 20.0);
            let size = a.distance(b) / n / 2.0;
            for i in 0..n as u32 {
                out.push(DynamicObject { mesh, transform: Mat4::from_scale_rotation_translation(Vec3::splat(size), turn, a.lerp(b, (i as f32 + 0.5) / n)), tint: [1.0; 4] });
            }
        }
        for (a, b) in &self.view.tows {
            let (Some(a), Some(b)) = (cars.get(*a), cars.get(*b)) else { continue };
            let (a, b) = (Vec3::from_array(a.position) + Vec3::Y * 0.6, Vec3::from_array(b.position) + Vec3::Y * 0.6);
            let links = (a.distance(b) / 2.0).clamp(2.0, 60.0) as u32;
            for i in 1..links {
                out.push(DynamicObject { mesh: s.cube, transform: Mat4::from_scale_rotation_translation(Vec3::splat(0.22), turn * tilt, a.lerp(b, i as f32 / links as f32)), tint: ROPE });
            }
        }
        // Six stars around the car, up and down in turn.
        for (car, _) in cars.iter().zip(&self.view.cars).filter(|(_, c)| c.surge) {
            let (p, q) = (Vec3::from_array(car.position), Quat::from_array(car.rotation).normalize());
            // The sky in the bonnet and in the wing.
            for (at, wide) in [(Vec3::new(0.0, 0.62, 1.35), 0.75), (Vec3::new(0.0, 0.95, -1.85), 1.5), (Vec3::new(0.0, 0.95, -0.7), 0.7)] {
                puffs.sheen(p + q * at, q * Vec3::X, wide, 0.75 + 0.25 * (4.0 * t + at.z).sin());
            }
            puffs.glitter(p, q * Vec3::Y, q * Vec3::NEG_Z, POLISHED.into_iter().map(|at| p + q * at), t);
            let Some(star) = s.things[Item::Surge as usize] else { continue };
            for i in 0..6 {
                let a = 7.0 * t + i as f32 * std::f32::consts::FRAC_PI_3;
                let at = p + q * Vec3::new(1.9 * a.cos(), 0.7 + 0.5 * (3.0 * a).sin(), 3.0 * a.sin());
                out.push(DynamicObject { mesh: star, transform: Mat4::from_scale_rotation_translation(Vec3::splat(0.4), Quat::from_rotation_y(2.0 * a), at), tint: [1.0; 4] });
            }
        }
        for (k, v) in views.iter_mut().enumerate() {
            // The car itself shines: its parts once more, a hair larger, in gold, and light that runs from the nose to the tail.
            for (car, _) in cars.iter().zip(&self.view.cars).filter(|(_, c)| c.surge) {
                let (p, q) = (Vec3::from_array(car.position), Quat::from_array(car.rotation).normalize());
                for i in 0..v.len() {
                    let part = v[i];
                    let from = part.transform.w_axis.truncate() - p;
                    let [Some(cover), Some(glow)] = [&s.gold[0], &s.gold[1]].map(|g| g.get(&part.mesh).copied()) else { continue };
                    if part.tint != [1.0; 4] || from.length() > 2.5 {
                        continue;
                    }
                    let shine = (0.5 + 0.5 * (9.0 * t + from.dot(q * Vec3::Z)).sin()).powi(3);
                    let larger = |by: f32| Mat4::from_translation(p) * Mat4::from_scale(Vec3::splat(by)) * Mat4::from_translation(-p) * part.transform;
                    v.push(DynamicObject { mesh: cover, transform: larger(1.01), tint: [1.0, 0.74, 0.1, 0.98] });
                    v.push(DynamicObject { mesh: glow, transform: larger(1.014), tint: [0.74 + 0.26 * shine, 0.52 + 0.28 * shine, 0.06 + 0.2 * shine, 1.0] });
                }
            }
            v.extend_from_slice(&out);
            if self.kind.coop {
                self.draw_gates(s, self.view.cars.get(self.first + k).map_or(0, |c| c.closed), v);
            }
        }
    }

    /// Plates and joins: flat on the road, bright while their channel is on; a plate for several cars shows as many studs.
    fn draw_plates(&self, s: &Shapes, out: &mut Vec<DynamicObject>) {
        let mut flat = |spot: &Spot, across: f32, along: f32, size: Vec3, tint| {
            let turn = Quat::from_rotation_y(spot.heading.to_radians());
            let at = Vec3::from_array(spot.ground) + turn * Vec3::new(across, 0.0, along);
            out.push(DynamicObject { mesh: s.cube, transform: Mat4::from_scale_rotation_translation(size, turn, at), tint });
        };
        let (mut plates, mut joins) = (self.view.plates.iter(), self.view.joins.iter());
        for o in self.course.objects.iter() {
            match o {
                Object::Plate { spot, width, depth, channel, cars, .. } => {
                    let tint = channel_tint(*channel, plates.next().copied().unwrap_or_default());
                    flat(spot, 0.0, 0.0, Vec3::new(*width, 0.06, *depth), tint);
                    let step = width / f32::from(*cars + 1);
                    for i in 0..*cars {
                        flat(spot, step * f32::from(i + 1) - 0.5 * width, 0.0, Vec3::new(0.35, 0.1, 0.35 * depth), POST);
                    }
                }
                Object::Join { spot, width, depth, channel } => {
                    let tint = channel_tint(*channel, joins.next().copied().unwrap_or_default());
                    for side in [-0.5, 0.5] {
                        flat(spot, side * width, 0.0, Vec3::new(0.4, 0.08, *depth), tint);
                        flat(spot, 0.0, side * depth, Vec3::new(*width, 0.08, 0.4), tint);
                    }
                }
                _ => {}
            }
        }
    }

    /// Two posts that always stand, and between them three bars while the gate is closed for the player of this view.
    fn draw_gates(&self, s: &Shapes, closed: u64, out: &mut Vec<DynamicObject>) {
        let gates = self.course.objects.iter().filter_map(|o| if let Object::Gate { spot, width, height, channel } = o { Some((spot, *width, *height, *channel)) } else { None });
        for (i, (spot, width, height, channel)) in gates.enumerate() {
            let turn = Quat::from_rotation_y(spot.heading.to_radians());
            let mut part = |at: Vec3, size: Vec3, tint| {
                let at = Vec3::from_array(spot.ground) + turn * at;
                out.push(DynamicObject { mesh: s.cube, transform: Mat4::from_scale_rotation_translation(size, turn, at), tint });
            };
            let shut = closed & 1u64.checked_shl(i as u32).unwrap_or(0) != 0;
            for side in [-0.5, 0.5] {
                part(Vec3::new(side * width, 0.0, 0.0), Vec3::new(0.5, height + 0.3, 0.8), if shut { POST } else { channel_tint(channel, true) });
            }
            if shut {
                for bar in 0..3 {
                    let h = height / 3.0;
                    part(Vec3::new(0.0, bar as f32 * h + 0.15 * h, 0.0), Vec3::new(width, 0.7 * h, 0.5), channel_tint(channel, true));
                }
            }
        }
    }

    fn item_hud(&self, k: usize, now: Instant, tr: &impl Fn(&str) -> String, key: impl Fn() -> String) -> Option<ItemHud> {
        let danger = self.dangers.get(k).copied().flatten().map(|(i, side, near)| {
            // Faster the nearer it is.
            let beat = beat(near);
            let lit = now.duration_since(self.began).as_secs_f32() % beat < beat * 0.6;
            ItemDanger { picture: i as usize, side, near, lit }
        });
        let mut out = ItemHud { danger, ..Default::default() };
        if let Some(h) = self.hands.get(k).copied().flatten() {
            let age = now.saturating_duration_since(h.since);
            if age < ROLL {
                let all: Vec<Item> = ItemSet::USUAL.iter().collect();
                let from = h.since.saturating_duration_since(self.began).as_millis() + 3 * (age.as_millis() / ROLL_STEP.as_millis());
                (out.picture, out.size) = (Some(all[from as usize % all.len()] as usize), 0.8);
            } else {
                // Lands a little larger.
                let pop = 1.0 - ((age - ROLL).as_secs_f32() / 0.2).min(1.0);
                (out.picture, out.size) = (Some(h.item as usize), 1.0 + 0.25 * pop);
                out.key = key();
                out.name = item_hud::own_name(h.item).map_or_else(|| tr(h.item.name()), String::from);
                out.hint = (h.new && age < ROLL + HINT).then(|| tr(h.item.about()));
            }
        }
        (out.picture.is_some() || out.danger.is_some()).then_some(out)
    }

    /// Cards under the player's: what the modes have to say, and the item in hand. The context `|Modes|` keeps these words
    /// from translating a menu text of the game. `key`: [`item_label`] of the player.
    pub fn hud(&self, k: usize, v: &mut RaceHudValues, now: Instant, tr: impl Fn(&str) -> String, key: impl Fn() -> String) {
        let car = self.view.cars.get(k).copied().unwrap_or_default();
        let mut card = |name: String, score: String| v.positions.push(PositionCard { name, score, active: false, medal: None, icon: None });
        if now < self.began + MODES_NOTE
            && let Some(names) = experiment::choice_title(&self.switched_on)
        {
            card(names, String::new());
        }
        let note = self.notes.get(k).copied().flatten().filter(|(_, t)| now < *t + NOTE).map(|(n, _)| n);
        let state = if note.is_some() {
            note
        } else if let Some((here, needed)) = car.waits {
            card(tr("|Modes|Waiting for the others"), format!("{here}/{needed}"));
            None
        } else if car.at_gate {
            Some("|Modes|Gate closed")
        } else if self.kind.fire_water && self.marks.iter().all(|m| m.fire.indices.is_empty()) {
            Some("|Modes|No fields on this track")
        } else if self.kind.coop && !self.course.needs("coop") && !self.kind.fire_water {
            Some("|Modes|No gates on this track")
        } else {
            car.element.map(|e| if e == Element::Fire { "|Modes|Fire" } else { "|Modes|Water" })
        };
        if let Some(t) = state {
            card(tr(t), String::new());
        }
        v.item = self.item_hud(k, now, &tr, key);
    }
}

#[cfg(all(test, feature = "fv"))]
mod rides;
#[cfg(all(test, feature = "fv"))]
mod shots;

#[cfg(test)]
mod tests {
    use super::*;

    /// A car that rolls along +Z; a checkpoint every 100 m, a finish at `finish`.
    struct Fake {
        gas: bool,
        tick: u64,
        car: CarState,
        finish: f32,
        moved: Arc<Mutex<Vec<(u64, CarMotion)>>>,
    }

    impl Fake {
        fn new(lane: f32, speed: f32, finish: f32) -> (Box<dyn Simulation>, Arc<Mutex<Vec<(u64, CarMotion)>>>) {
            let moved = Arc::new(Mutex::new(Vec::new()));
            let car = CarState { position: [lane, 10.0, 0.0], rotation: [0.0, 0.0, 0.0, 1.0], linear_velocity: [0.0, 0.0, speed], wheel_contact: [true; 4], ..Default::default() };
            (Box::new(Fake { gas: false, tick: 0, car, finish, moved: moved.clone() }), moved)
        }
    }

    impl Simulation for Fake {
        fn render_scene(&self) -> SimResult<RenderScene> {
            Ok(RenderScene::default())
        }
        fn mode(&self) -> Mode {
            Mode::Live
        }
        fn step(&mut self, ticks: u32) -> SimResult<SimSnapshot> {
            for _ in 0..ticks {
                self.tick += 1;
                self.car.linear_velocity[2] += if self.gas { 1.0 } else { 0.0 };
                self.car.position[2] += self.car.linear_velocity[2] * 0.01;
                let turn = Quat::from_scaled_axis(Vec3::from_array(self.car.angular_velocity) * 0.01);
                self.car.rotation = (turn * Quat::from_array(self.car.rotation)).normalize().to_array();
            }
            self.snapshot()
        }
        fn snapshot(&self) -> SimResult<SimSnapshot> {
            let done = self.car.position[2] >= self.finish;
            Ok(SimSnapshot {
                tick: self.tick,
                race_time_ms: self.tick * 10,
                car: self.car,
                checkpoints_collected: (self.car.position[2] / 100.0) as u32,
                race_completed: done,
                finish_time_ms: done.then_some((self.finish / self.car.linear_velocity[2] * 1000.0) as u32),
                ..Default::default()
            })
        }
        fn push_input(&mut self, i: Input) -> SimResult<()> {
            if let Input::Switch { action: InputAction::Accelerate, pressed } = i {
                self.gas = pressed;
            }
            Ok(())
        }
        /// Behind the car the way it points.
        fn race_camera(&self, _: RaceCamera) -> Option<CameraPose> {
            let q = Quat::from_array(self.car.rotation);
            let position = (Vec3::from_array(self.car.position) + q * Vec3::new(0.0, 2.0, -5.0)).to_array();
            Some(CameraPose { position, rotation: self.car.rotation, forward: (q * Vec3::Z).to_array(), up: [0.0, 1.0, 0.0], ..Default::default() })
        }
        fn restart(&mut self) -> SimResult<SimSnapshot> {
            self.tick = 0;
            self.car.position[2] = 0.0;
            self.snapshot()
        }
        fn motion(&self) -> Option<CarMotion> {
            Some(CarMotion { position: self.car.position, rotation: self.car.rotation, velocity: self.car.linear_velocity, angular_velocity: self.car.angular_velocity })
        }
        fn set_motion(&mut self, m: &CarMotion) -> SimResult<()> {
            self.car.position = m.position;
            self.car.linear_velocity = m.velocity;
            self.car.angular_velocity = m.angular_velocity;
            self.moved.lock().unwrap().push((self.tick, *m));
            Ok(())
        }
    }

    /// Two cars, each on its own thread and at its own pace; both press the item button all the time.
    fn race(pause: impl Fn(usize, u32) + Send + Copy + 'static) -> Vec<Vec<(u64, CarMotion)>> {
        let hub = Hub::new(Game::new(2, 3).with_items(Vec::new(), None));
        let (threads, logs): (Vec<_>, Vec<_>) = (0..2)
            .map(|k| {
                let (sim, moved) = Fake::new(k as f32, 50.0 + 10.0 * k as f32, 1e9);
                let (hub, mut sim) = (hub.clone(), ModeSim::new(sim, hub.clone(), Arc::default(), k, k));
                let run = move || {
                    for i in 0..1500u32 {
                        if i % 40 == 0 {
                            hub.press(k);
                        }
                        pause(k, i);
                        sim.step(1).unwrap();
                    }
                    sim
                };
                (std::thread::spawn(run), moved)
            })
            .unzip();
        // Kept until both are through: a simulation that ends counts as a player who left.
        let _sims: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
        logs.iter().map(|l| l.lock().unwrap().clone()).collect()
    }

    #[test]
    fn threads_do_not_change_the_race() {
        let calm = race(|_, _| {});
        assert!(calm.iter().any(|l| !l.is_empty()), "the items act on the cars");
        let jumpy = race(|k, i| {
            if i % (97 + 14 * k as u32) == 0 {
                std::thread::sleep(Duration::from_millis(3));
            }
        });
        assert_eq!(calm, jumpy);
    }

    #[test]
    fn a_simulation_that_ends_does_not_block_the_other() {
        let hub = Hub::new(Game::new(2, 1).with_items(Vec::new(), None));
        let mut a = ModeSim::new(Fake::new(0.0, 50.0, 20.0).0, hub.clone(), Arc::default(), 0, 0);
        let b = ModeSim::new(Fake::new(1.0, 50.0, 20.0).0, hub.clone(), Arc::default(), 1, 1);
        drop(b);
        let t = Instant::now();
        for _ in 0..100 {
            a.step(1).unwrap();
        }
        assert!(t.elapsed() < MAX_WAIT, "no tick waited");
        assert!(hub.lock().view().over.is_some(), "and the race ends without it");
        a.restart().unwrap();
        assert!(hub.lock().view().over.is_none());
    }

    #[test]
    fn a_silent_simulation_costs_one_wait() {
        let hub = Hub::new(Game::new(2, 1).with_items(Vec::new(), None));
        let mut a = ModeSim::new(Fake::new(0.0, 50.0, 1e9).0, hub.clone(), Arc::default(), 0, 0);
        let _b = ModeSim::new(Fake::new(1.0, 50.0, 1e9).0, hub, Arc::default(), 1, 1);
        let t = Instant::now();
        for _ in 0..200 {
            a.step(1).unwrap();
        }
        let waited = t.elapsed();
        assert!(waited >= MAX_WAIT && waited < 5 * MAX_WAIT, "{waited:?}");
    }

    #[test]
    fn a_spin_out_takes_the_gas_and_holds_the_cameras() {
        let hub = Hub::new(Game::new(1, 1).with_items(Vec::new(), None));
        let mut s = ModeSim::new(Fake::new(0.0, 60.0, 1e9).0, hub, Arc::default(), 0, 0);
        s.push_input(Input::Switch { action: InputAction::Accelerate, pressed: true }).unwrap();
        s.step(1).unwrap();
        s.drive.start(Effect::SpinOut { lift: true, left: true });
        let behind = |s: &ModeSim| {
            let p = Vec3::from_array(s.race_camera(RaceCamera::Close).unwrap().position) - Vec3::from_array(s.car.position);
            p.distance(Vec3::new(0.0, 2.0, -5.0))
        };
        let (mut ticks, mut turned) = (0, false);
        while { s.step(1).unwrap(); s.locked } {
            turned |= (Quat::from_array(s.car.rotation) * Vec3::Z).z < -0.9;
            assert!(behind(&s) < 1e-3, "the camera does not follow the car's turn");
            ticks += 1;
        }
        assert!(turned);
        assert_eq!(ticks, tmf_modes::drive::spin_ticks(true));
        let v = s.car.linear_velocity[2];
        assert!(v < 3.0, "it stood: {v}");
        s.step(CAMERA_BACK + 10).unwrap();
        assert!(s.car.linear_velocity[2] > v + 40.0, "gas again");
        assert!(s.held.is_none());
        s.drive.start(Effect::SpinOut { lift: true, left: true });
        s.step(5).unwrap();
        s.restart().unwrap();
        assert!(!s.locked && s.held.is_none());
    }

    #[test]
    fn the_gates_follow_the_rules_until_a_restart() {
        let course = Course::parse("opentmf-mode 1\ngate 0 9 500 0 16 4 1").unwrap();
        let hub = Hub::new(Game::new(2, 1).with_coop(&course.objects));
        let gates = Arc::new(Blocks::new(vec![Block { center: [0.0, 10.5, 500.0], forward: [0.0, 0.0, 1.0], half: [8.0, 2.5, 0.5] }], 2));
        let mut sims: Vec<_> = (0..2).map(|k| ModeSim::new(Fake::new(3.0 * k as f32, 20.0, 1e9).0, hub.clone(), gates.clone(), k, k)).collect();
        for _ in 0..10 {
            for s in &mut sims {
                s.step(1).unwrap();
            }
        }
        assert_eq!([gates.solid(0), gates.solid(1)], [1, 1]);
        sims[0].restart().unwrap();
        assert_eq!([gates.solid(0), gates.solid(1)], [0, 1], "until the rules speak again");
    }

    #[test]
    fn what_comes_at_a_car_is_seen_on_its_side() {
        let see = |s: &[_]| danger(s, Vec3::ZERO, Quat::IDENTITY, &mut None);
        let (_, side, near) = see(&[(Item::Tracer, [-30.0, 0.0, -41.0], [-29.7, 0.0, -40.5])]).unwrap();
        assert!(side > 0.5 && (0.5..0.7).contains(&near), "from the right rear: {side} {near}");
        assert!(see(&[(Item::Tracer, [0.0, 0.0, 3.0], [0.0, 0.0, 4.0])]).is_none(), "moves away");
        assert!(see(&[(Item::Tracer, [0.0, 0.0, -300.0], [0.0, 0.0, -299.0])]).is_none(), "far away");
        let two = [(Item::Tracer, [0.0, 0.0, -90.0], [0.0, 0.0, -89.0]), (Item::Comet, [0.0, 0.0, -20.0], [0.0, 0.0, -19.0])];
        assert_eq!(see(&two).unwrap().0, Item::Comet, "the nearest one");
    }

    #[test]
    fn a_warning_lasts_through_a_loop() {
        // Straight at the car, once round a loop 12 m in radius, and on to the car.
        let way = |s: f32| match s {
            s if s < 60.0 => Vec3::new(0.0, 0.0, s - 110.0),
            s if s < 60.0 + 24.0 * std::f32::consts::PI => {
                let a = (s - 60.0) / 12.0;
                Vec3::new(0.0, 12.0 - 12.0 * a.cos(), -50.0 + 12.0 * a.sin())
            }
            s => Vec3::new(0.0, 0.0, -50.0 + s - 60.0 - 24.0 * std::f32::consts::PI),
        };
        for (item, held) in [(Item::Tracer, true), (Item::Dart, false)] {
            let mut stalk = None;
            let seen = (1..180).map(|i| danger(&[(item, way(i as f32 - 1.0).to_array(), way(i as f32).to_array())], Vec3::ZERO, Quat::IDENTITY, &mut stalk).is_some());
            assert_eq!(seen.filter(|s| !s).count() == 0, held, "{item:?}");
        }
        // One that goes for somebody else is let go once it is far enough past.
        let mut stalk = None;
        let past = (-60..100).map(|z| danger(&[(Item::Comet, [2.0, 0.0, z as f32 - 1.0], [2.0, 0.0, z as f32])], Vec3::ZERO, Quat::IDENTITY, &mut stalk).is_some());
        assert_eq!(past.filter(|s| *s).count(), 60 + 32);
    }

    #[cfg(feature = "fv")]
    pub(super) fn fake() -> Box<dyn Simulation> {
        Fake::new(0.0, 50.0, 1e9).0
    }

    /// Shows what it was given.
    pub(super) struct Still(pub(super) Mutex<View>);

    impl Rules for Still {
        fn press(&self, _: usize) {}
        fn presses(&self, _: usize) -> u32 {
            0
        }
        fn exchange(&self, _: usize, _: PlayerTick, _: &mut Vec<Effect>) {}
        fn restart(&self, _: usize) {}
        fn close(&self, _: usize) {}
        fn set_left(&self, _: usize, _: bool) {}
        fn look(&self) -> (View, Vec<Event>) {
            (self.0.lock().unwrap().clone(), Vec::new())
        }
    }

    const ITEMS: Kind = Kind { fire_water: false, coop: false, items: true };

    fn players(n: usize) -> (Modes, Arc<Still>) {
        let hub = Arc::new(Still(Mutex::new(View { cars: vec![Default::default(); n], ..Default::default() })));
        (Modes::new(ITEMS, hub.clone(), 0, n, Arc::default(), false), hub)
    }

    #[test]
    fn the_beeps_get_faster_and_each_player_has_their_own() {
        let (mut m, hub) = players(4);
        m.set_columns(crate::split::cells(4, crate::split::Layout::SideBySide, (1600, 900)).into_iter(), 1600);
        let cars: Vec<CarState> = (0..4).map(|k| CarState { position: [1000.0 * k as f32, 0.0, 0.0], rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() }).collect();
        let start = Instant::now();
        let mut heard: Vec<(usize, f32, Noise)> = Vec::new();
        // Something comes at the second player from 110 m, later also at the fourth, both at 40 m/s.
        for i in 0..400 {
            let t = i as f32 * 0.01;
            let mut v = hub.0.lock().unwrap();
            v.shots = [(1000.0, 110.0 - 40.0 * t, Item::Tracer), (3000.0, 150.0 - 40.0 * t, Item::Comet)].into_iter().filter(|s| s.1 > 2.0).map(|(x, z, i)| (i, [x, 0.0, -z - 0.4], [x, 0.0, -z])).collect();
            drop(v);
            m.frame(start + Duration::from_millis(10 * i), 1.0, &cars.iter().collect::<Vec<_>>(), &mut vec![Vec::new(); 4]);
            heard.extend(m.noises().map(|n| (n.seat.unwrap(), t, n)));
        }
        for (seat, end, sound) in [(1, 2.7, KartSound::Warn), (3, 3.7, KartSound::WarnFirst)] {
            let own: Vec<_> = heard.iter().filter(|h| h.0 == seat).collect();
            let gaps: Vec<f32> = own.windows(2).map(|w| w[1].1 - w[0].1).collect();
            assert!(gaps.len() > 8 && gaps.windows(2).all(|g| g[1] <= g[0] + 0.011), "ever faster: {gaps:?}");
            assert!(gaps[0] > 0.35 && *gaps.last().unwrap() < 0.16, "{gaps:?}");
            assert!((own.last().unwrap().1 - end).abs() < 0.2, "silent when it is over");
            // Both sit on the right side of the screen.
            assert!(own.iter().all(|h| h.2.sound == sound && h.2.pan > 0.5));
        }
        assert!(heard.iter().all(|h| h.0 == 1 || h.0 == 3), "the others hear nothing of their own");
        let pitch = |seat: usize| heard.iter().find(|h| h.0 == seat).unwrap().2.pitch;
        assert!((pitch(1) - pitch(3)).abs() > 0.1, "to be told apart: {} {}", pitch(1), pitch(3));
    }

    /// A recorded race has no events, only the picture.
    #[test]
    fn a_blow_and_a_blast_show_without_an_event() {
        let (mut m, hub) = players(2);
        let cars = [CarState { rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() }; 2];
        let start = Instant::now();
        let mut step = |i: u64, change: &dyn Fn(&mut View)| {
            change(&mut hub.0.lock().unwrap());
            m.frame(start + Duration::from_millis(i), 1.0, &[&cars[0], &cars[1]], &mut [Vec::new()]);
            (m.knocks.clone(), m.blasts.len(), m.noises().map(|n| n.sound).collect::<Vec<_>>())
        };
        assert_eq!(step(0, &|v| v.shots = vec![(Item::Bomb, [0.0; 3], [0.0, 0.0, 50.0])]), (vec![], 0, vec![]));
        let (knocks, blasts, sounds) = step(10, &|v| {
            v.shots.clear();
            v.cars[1].spinning = true;
        });
        assert_eq!((knocks[0].0, knocks.len(), blasts), (1, 1, 1));
        assert_eq!(sounds, [KartSound::Boom, KartSound::Hit]);
        assert_eq!(step(500, &|_| ()).2, [], "said once");
        assert_eq!(step(3000, &|v| v.cars[1].spinning = false), (vec![], 0, vec![]), "and over");
        step(3010, &|v| v.shots = vec![(Item::Bomb, [0.0; 3], [0.0, 0.0, 50.0])]);
        m.forget();
        hub.0.lock().unwrap().shots.clear();
        m.frame(start + Duration::from_millis(3020), 1.0, &[&cars[0], &cars[1]], &mut [Vec::new()]);
        assert!(m.blasts.is_empty(), "a jump in a replay is no explosion");
    }

    #[test]
    fn a_new_start_with_a_bomb_on_its_way_is_no_explosion() {
        let hub = Hub::new(Game::new(1, 1).with_items(Vec::new(), None));
        let mut m = Modes::new(ITEMS, hub.clone(), 0, 1, Arc::default(), false);
        let car = CarState { rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() };
        let start = Instant::now();
        // As if the last picture still had it.
        m.view.shots = vec![(Item::Bomb, [0.0; 3], [0.0, 0.0, 50.0])];
        hub.lock().restart(0);
        m.frame(start, 1.0, &[&car], &mut [Vec::new()]);
        assert_eq!((m.blasts.len(), m.noises().count()), (0, 0));
        // Without a new start it goes off.
        m.view.shots = vec![(Item::Bomb, [0.0; 3], [0.0, 0.0, 50.0])];
        m.frame(start, 1.0, &[&car], &mut [Vec::new()]);
        assert_eq!((m.blasts.len(), m.noises().count()), (1, 1));
    }

    #[test]
    fn faces_give_the_share_of_the_way() {
        let f = Faces::of(&RenderScene {
            meshes: vec![mesh_gen::plane()],
            instances: vec![tmf_scene::Instance {
                mesh: 0,
                material: 0,
                transform: Mat4::from_scale_rotation_translation(Vec3::new(40.0, 1.0, 40.0), Quat::IDENTITY, Vec3::Y * 9.0).to_cols_array_2d(),
                layer: RenderLayer::World,
                visible: true,
                lod_level: 0,
                lod_far_distance: 0.0,
            }],
            ..Default::default()
        });
        let (share, n) = f.face([1.0, 11.0, 2.0], [1.0, 7.0, 2.0]).unwrap();
        assert!((share - 0.5).abs() < 1e-4 && n[1] > 0.99, "{share} {n:?}");
        assert_eq!(f.face([1.0, 11.0, 2.0], [1.0, 9.5, 2.0]), None);
        assert_eq!(f.face([1.0, 11.0, 2.0], [1.0, 11.0, 2.0]), None, "no way at all");
    }

    #[test]
    fn fields_are_painted_on_the_road_only() {
        let block = |cell: [u8; 3]| TrackBlock { name: "StadiumRoadMain".into(), cell, dir: 0, flags: 3 };
        let mut fields = Fields::from_blocks("Stadium", &[block([2, 1, 2]), block([9, 1, 9])]);
        assert_eq!(fields.len(), 2);
        // A road 24 m wide in the first block, nothing in the second.
        let scene = RenderScene {
            meshes: vec![mesh_gen::plane()],
            instances: vec![tmf_scene::Instance {
                mesh: 0,
                material: 0,
                transform: Mat4::from_scale_rotation_translation(Vec3::new(24.0, 1.0, 32.0), Quat::IDENTITY, Vec3::new(80.0, 9.5, 80.0)).to_cols_array_2d(),
                layer: RenderLayer::World,
                visible: true,
                lod_level: 0,
                lod_far_distance: 0.0,
            }],
            ..Default::default()
        };
        let marks = paint(&mut fields, &scene);
        assert_eq!(fields.tiles().map(|t| t.cell).collect::<Vec<_>>(), [[2, 1, 2]], "an invisible field does not count");
        let m = &marks[fields.tiles().next().unwrap().field];
        for (mesh, corners) in [(&m.fire, 3), (&m.water, 4)] {
            assert_eq!(mesh.vertices.len(), 8 * 3 * corners, "three of four columns lie on the road");
            assert!(mesh.vertices.iter().all(|v| (v.position[1] - 9.54).abs() < 1e-3 && (v.position[0] - 80.0).abs() < 12.0));
        }
    }

    #[test]
    fn every_keyboard_player_has_a_free_item_key() {
        let map = KeyMap::new(crate::input::Layout::WithExtras);
        assert_eq!(item_keys(Device::Keyboard, &map), [KeyCode::KeyQ]);
        for d in [Device::Wasd, Device::Arrows] {
            let keys = item_keys(d, &map);
            assert!(!keys.is_empty());
            for key in keys {
                assert!(!crate::split::half_key(&[Device::Wasd, Device::Arrows], key), "{key:?} already drives");
                assert!(!printed(key).is_empty() && printed(key) != "Slash", "{key:?}");
            }
        }
        assert_eq!(printed(KeyCode::Numpad1), "Num 1");
    }
}
