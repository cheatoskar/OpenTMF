//! Fire and water, co-op and items (`tmf_modes`) in the split-screen race, switched on as `experiment` says; they can run
//! together. Own design, not in the original; a draft.
//!
//! [`ModeSim`] wraps the simulation of each player and runs on its thread: before every tick it reports the car to the
//! common rules and applies what they answer. [`Modes`] is the render thread's side: buttons in, shapes and one HUD
//! card out.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use glam::{Mat4, Quat, Vec3};
use tmf_collide::{Block, Blocks};
use tmf_menu::screens::{PositionCard, RaceHudValues};
use tmf_modes::fields::{CELL, Fields, Tile, TrackBlock};
use tmf_modes::firewater::Element;
use tmf_modes::drive::Drive;
use tmf_modes::items::{self, BoxSpot, Flight, Item, Walls};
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
use crate::{course, experiment, item_box, mesh_gen, split_mode};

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
    let without = kind.items && !course.items_allowed().and(options.items.item_set()).is_empty() && course.objects.item_boxes().next().is_none();
    let boxes = if without { shown_boxes(&options, &environment, &blocks) } else { Vec::new() };
    let shown = Arc::new(Shown::default());
    Some((Modes { marks, boxes, ..Modes::new(kind, shown.clone(), 0, players, course, false) }, shown))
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
    /// Glass and mark of the item boxes.
    item_box: [DynamicMeshId; 2],
    marks: Vec<(usize, DynamicMeshId, [f32; 4])>,
}

const FIRE: [f32; 4] = [1.0, 0.35, 0.05, 1.0];
const WATER: [f32; 4] = [0.1, 0.45, 1.0, 1.0];
const CLAMP: [f32; 4] = [1.0, 0.1, 0.6, 1.0];
const OIL: [f32; 4] = [0.08, 0.05, 0.12, 1.0];
const TRACER: [f32; 4] = [0.6, 1.0, 0.2, 1.0];
const DART: [f32; 4] = [1.0, 0.75, 0.1, 1.0];
const COMET: [f32; 4] = [0.75, 0.35, 1.0, 1.0];
/// The alpha makes the renderer blend it like a ghost car.
const SURGE: [f32; 4] = [0.9, 1.0, 0.35, 1.0];
const SHIELD: [f32; 4] = [0.5, 0.85, 1.0, 0.25];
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
    let mut game = Game::new(players, if automated { 1 } else { clock }).with_options(&options);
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
        let placed: Vec<_> = course.objects.item_boxes().map(BoxSpot::from).collect();
        let f = Faces::of(scene);
        faces = Some(f.clone());
        if placed.is_empty() && !course.items_allowed().and(options.items.item_set()).is_empty() {
            across = rows_of(triggers, &options, &f);
            boxes = shown_boxes(&options, &environment, &blocks);
        }
        println!("Items: {} boxes on the track, {} across its checkpoints", placed.len(), across.len());
        let all = if placed.is_empty() { across.clone() } else { placed };
        game = game.with_boxes(all, Some(f)).allow_items(course.items_allowed());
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

/// Item key of a keyboard player: next to the driving keys and without another job. Shift would be nearer to the
/// arrows, but five presses open the sticky keys of Windows.
fn item_key(d: Device, map: &KeyMap) -> Option<KeyCode> {
    match d {
        Device::Wasd => Some(KeyCode::KeyQ),
        // Left of the right shift key.
        Device::Arrows => Some(KeyCode::Slash),
        Device::Keyboard => [KeyCode::KeyQ, KeyCode::KeyX, KeyCode::Slash].into_iter().find(|k| map.actions(*k).next().is_none()),
        Device::Pad(_) | Device::Scripted => None,
    }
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
            if item_key(*d, map) == Some(code) {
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
    pub fn load_shapes(&mut self, scene: &mut SceneRenderer) {
        let of_class = |scene: &mut SceneRenderer, m: &Mesh, class| scene.add_dynamic_mesh(m, DynamicMaterial { class, color: [1.0; 4], texture: None });
        let item_box = [of_class(scene, &item_box::shell(), MaterialClass::AlphaBlend), of_class(scene, &item_box::mark(), MaterialClass::Opaque)];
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
        self.shapes = Some(Shapes { cube: add(&mesh_gen::cube()), round: add(&tmf_render::synth::sphere_mesh(8, 16)), item_box, marks });
    }

    /// Takes the state of the rules and adds the shapes to every view, see [`Modes::draw`].
    pub fn frame(&mut self, now: Instant, alpha: f32, cars: &[&CarState], views: &mut [Vec<DynamicObject>]) {
        self.update(now);
        self.draw(now, self.hub.shot_alpha(alpha), cars, views);
    }

    fn update(&mut self, now: Instant) {
        let (view, events) = self.hub.look();
        self.view = view;
        for e in events {
            if self.log {
                println!("Game mode: {e:?}");
            }
            let (player, text) = match e {
                Event::WrongField { player, .. } => (player, "|Modes|Wrong field!"),
                Event::Freed { player } => (player, "|Modes|Gates open for you"),
                _ => continue,
            };
            if let Some(n) = self.notes.get_mut(player) {
                *n = Some((text, now));
            }
        }
        self.ended = self.view.over.map(|_| self.ended.unwrap_or(now));
    }

    /// `cars`: each player's car as shown; `alpha`: how far the frame is between the last two ticks.
    fn draw(&self, now: Instant, alpha: f32, cars: &[&CarState], views: &mut [Vec<DynamicObject>]) {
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
            let at = Vec3::from_array(*p) - Vec3::Y * 0.7;
            out.push(if *item == Item::Oil {
                DynamicObject { mesh: s.round, transform: Mat4::from_scale_rotation_translation(Vec3::new(2.0, 0.08, 1.6), Quat::IDENTITY, at + Vec3::Y * 0.05), tint: OIL }
            } else {
                DynamicObject { mesh: s.cube, transform: Mat4::from_scale_rotation_translation(Vec3::new(2.4, 0.6, 2.4), Quat::IDENTITY, at), tint: CLAMP }
            });
        }
        for (item, before, at) in &self.view.shots {
            let (before, at) = (Vec3::from_array(*before), Vec3::from_array(*at));
            let p = before.lerp(at, alpha.clamp(0.0, 1.0)) + Vec3::Y * 0.6;
            let ahead = (at - before).normalize_or(Vec3::Z);
            let mut ball = |p: Vec3, size: Vec3, tint| {
                let q = Quat::from_rotation_arc(Vec3::Z, ahead);
                out.push(DynamicObject { mesh: s.round, transform: Mat4::from_scale_rotation_translation(size, q, p), tint });
            };
            match item {
                Item::Dart | Item::Recoil => ball(p - Vec3::Y * 0.6, Vec3::new(0.18, 0.18, 1.3), DART),
                Item::Volley => ball(p - Vec3::Y * 0.6, Vec3::new(0.14, 0.14, 0.8), DART),
                // A head with a tail of ever smaller balls.
                Item::Comet => (0..4).for_each(|i| ball(p - ahead * i as f32 * 0.9, Vec3::splat(0.7 - 0.15 * i as f32), COMET)),
                _ => ball(p, Vec3::splat(0.5), TRACER),
            }
        }
        if self.kind.coop {
            self.draw_plates(s, &mut out);
        }
        for (car, _) in cars.iter().zip(&self.view.cars).filter(|(_, c)| c.shield) {
            let (p, q) = (Vec3::from_array(car.position), Quat::from_array(car.rotation).normalize());
            out.push(DynamicObject { mesh: s.round, transform: Mat4::from_scale_rotation_translation(Vec3::new(1.8, 1.3, 2.9), q, p + Vec3::Y * 0.4), tint: SHIELD });
        }
        // A row of slanted stakes, and a rope of links.
        for [a, b] in &self.view.fences {
            let (a, b) = (Vec3::from_array(*a) - Vec3::Y * 0.7, Vec3::from_array(*b) - Vec3::Y * 0.7);
            let along = Quat::from_rotation_arc(Vec3::X, (b - a).normalize_or(Vec3::X));
            for i in 0..=8 {
                let lean = Quat::from_rotation_z(if i % 2 == 0 { 0.6 } else { -0.6 });
                out.push(DynamicObject { mesh: s.cube, transform: Mat4::from_scale_rotation_translation(Vec3::new(0.25, 1.1, 0.25), along * lean, a.lerp(b, i as f32 / 8.0)), tint: CLAMP });
            }
        }
        for (a, b) in &self.view.tows {
            let (Some(a), Some(b)) = (cars.get(*a), cars.get(*b)) else { continue };
            let (a, b) = (Vec3::from_array(a.position) + Vec3::Y * 0.6, Vec3::from_array(b.position) + Vec3::Y * 0.6);
            let links = (a.distance(b) / 2.0).clamp(2.0, 60.0) as u32;
            for i in 1..links {
                out.push(DynamicObject { mesh: s.cube, transform: Mat4::from_scale_rotation_translation(Vec3::splat(0.22), turn * tilt, a.lerp(b, i as f32 / links as f32)), tint: TRACER });
            }
        }
        // Six sparks around the car, up and down in turn.
        for (car, _) in cars.iter().zip(&self.view.cars).filter(|(_, c)| c.surge) {
            let (p, q) = (Vec3::from_array(car.position), Quat::from_array(car.rotation).normalize());
            for i in 0..6 {
                let a = 7.0 * t + i as f32 * std::f32::consts::FRAC_PI_3;
                let at = p + q * Vec3::new(1.9 * a.cos(), 0.7 + 0.5 * (3.0 * a).sin(), 3.0 * a.sin());
                out.push(DynamicObject { mesh: s.cube, transform: Mat4::from_scale_rotation_translation(Vec3::splat(0.35), Quat::from_rotation_y(2.0 * a) * tilt, at), tint: SURGE });
            }
        }
        for (k, v) in views.iter_mut().enumerate() {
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

    /// Cards under the player's: what the modes have to say, and the item in hand. The context `|Modes|` keeps these words
    /// from translating a menu text of the game.
    pub fn hud(&self, k: usize, v: &mut RaceHudValues, now: Instant, tr: impl Fn(&str) -> String) {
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
        if let Some(i) = car.hand {
            card(tr(tmf_editor_app::panel::item_name(i)), String::new());
        }
    }
}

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
        assert_eq!(item_key(Device::Keyboard, &map), Some(KeyCode::KeyQ));
        for d in [Device::Wasd, Device::Arrows] {
            let key = item_key(d, &map).unwrap();
            assert!(!crate::split::half_key(&[Device::Wasd, Device::Arrows], key), "{key:?} already drives");
        }
    }
}
