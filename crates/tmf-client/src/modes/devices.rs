//! Cubes, towers and places with a gravity of their own (`tmf_modes::{cubes, towers, pull}`): beside the simulation, on the
//! screen and in the ear. They belong to the mode of the moving parts and join it in [`around`]. Own shapes, made here.

use std::collections::VecDeque;
use std::f32::consts::TAU;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use glam::{Mat4, Quat, Vec3};
use tmf_audio::kart::KartSound;
use tmf_collide::{Block, Blocks};
use tmf_modes::coop::GateBox;
use tmf_modes::cubes::{Mirror, Yard};
use tmf_modes::items::Walls;
use tmf_modes::objects::{Course, Object, Spot};
use tmf_modes::pull::{Pulls, direction};
use tmf_modes::run::Run;
use tmf_modes::towers::{AIMS, Aim, EYE, Hit, LIFE, OUT, RESTS, Tower, Towers, towers};
use tmf_modes::{CarView, Effect, Event, Game, Outcome, PlayerTick, View};
use tmf_render::{DynamicMaterial, DynamicMeshId, DynamicObject, MaterialClass, SceneRenderer};
use tmf_scene::{CarMotion, CarState, Mesh, Simulation, Vertex};

use super::car::Beside;
use super::face::{Board, Face, Hud, Moment, Noise, Out};
use super::items::fx::Puffs;
use super::portal::sim::Shared;
use super::start::Start;
use super::track::Faces;
use crate::mod_tape;

/// Ticks a simulation can be ahead of the picture.
const KEPT: usize = 64;
/// A cube farther from the car than this cannot stop it in the next tick.
const NEAR: f32 = 80.0;
/// Of a tower, for the cars.
const BODY: f32 = 1.5;
/// The shapes of a tower are drawn with its eye 4.2 m high.
const TALL: f32 = EYE / 4.2;

/// What stands in the way for good: the towers. With a cube on the track there is one far below, as only a track with such
/// walls asks for what moves.
pub(super) fn walls(course: &Course) -> Vec<GateBox> {
    let below = Yard::new(&course.objects).map(|_| GateBox { center: [0.0, -10_000.0, 0.0], forward: [0.0, 0.0, 1.0], half: [1.0; 3] });
    towers(&course.objects).map(|t| stands(&t)).chain(below).collect()
}

fn stands(t: &Tower) -> GateBox {
    GateBox { center: [t.spot.ground[0], t.spot.ground[1] + 0.5 * EYE, t.spot.ground[2]], forward: t.spot.forward(), half: [BODY, 0.5 * EYE + 0.5, BODY] }
}

/// `inner` with the devices of the track; the same without any.
pub(super) fn around(s: &mut Start, inner: Box<dyn Face>) -> Box<dyn Face> {
    let objects = &s.course.objects;
    if !objects.iter().any(|o| matches!(o, Object::Cube { .. } | Object::Tower { .. } | Object::Gravity { .. })) {
        return inner;
    }
    let looks = towers(objects).next().is_some();
    let faces = if looks { s.faces() } else { None };
    let trail = Arc::new(Trail::new(s.beside.len()));
    for (seat, all) in s.beside.iter_mut().enumerate() {
        all.push(beside(s.course, seat, &faces, &trail));
    }
    Box::new(Devices::new(inner, s.course, faces, trail))
}

/// What is computed beside the simulation of a seat.
fn beside(course: &Course, seat: usize, faces: &Option<Arc<Faces>>, trail: &Arc<Trail>) -> Box<dyn Beside> {
    let objects = &course.objects;
    Box::new(Near {
        cubes: Mirror::new(objects),
        towers: Towers::new(objects),
        pulls: Pulls::new(objects),
        faces: faces.clone(),
        trail: trail.clone(),
        seat,
        refused: false,
    })
}

/// For drives without a picture. Without `faces` the towers see through the walls of the track.
#[cfg(test)]
pub(super) fn beside_all(course: &Course, seats: usize, portals: Option<&Shared>, faces: Option<Arc<Faces>>) -> Vec<(Box<dyn Beside>, Cover)> {
    let trail = Arc::new(Trail::new(seats));
    portals.into_iter().for_each(|p| drop(trail.portals.set(p.clone())));
    let cover = |seat| Cover { yard: Yard::new(&course.objects), towers: towers(&course.objects).collect(), trail: trail.clone(), seat };
    (0..seats).map(|seat| (beside(course, seat, &faces, &trail), cover(seat))).collect()
}

/// What stops the shots of a seat after its last tick.
#[cfg(test)]
pub(super) struct Cover {
    yard: Option<Yard>,
    towers: Vec<Tower>,
    trail: Arc<Trail>,
    seat: usize,
}

#[cfg(test)]
impl Cover {
    /// Hits of this run so far.
    pub(super) fn hits(&self) -> u32 {
        self.trail.between(self.seat, [u64::MAX; 2], 0.0).and_then(|s| s.hit).map_or(0, |h| h.number)
    }

    pub(super) fn hides(&self, from: Vec3, to: Vec3) -> bool {
        let still = self.trail.between(self.seat, [u64::MAX; 2], 0.0);
        let home = || Still { cubes: self.yard.iter().flat_map(|y| y.home().iter().map(|s| (Vec3::from_array(y.foot(s)), y.heading(s))).collect::<Vec<_>>()).collect(), ..Default::default() };
        covered(still.unwrap_or_else(home), self.yard.as_ref(), &self.towers, from, to)
    }
}

/// Where the cubes are in the replay of a run, by their feet.
#[cfg(test)]
pub(super) fn filmed(course: &Course, run: &Run, slot: u32) -> Vec<Vec3> {
    let mut f = Film::new(course, run, 0);
    f.go(run, Yard::new(&course.objects).as_ref(), None, slot);
    f.last[1].cubes.iter().map(|c| c.0).collect()
}

/// The last hit in the replay of a run.
#[cfg(test)]
pub(super) fn filmed_hit(course: &Course, run: &Run, slot: u32) -> Option<Hit> {
    let mut f = Film::new(course, run, 0);
    f.go(run, Yard::new(&course.objects).as_ref(), None, slot);
    f.last[1].hit
}

/// Where everything was after a tick.
#[derive(Clone, Debug, Default)]
struct Still {
    /// The middle of the foot of each cube and its heading.
    cubes: Vec<(Vec3, f32)>,
    aims: Vec<Aim>,
    off: i32,
    hit: Option<Hit>,
    /// Of [`LIFE`].
    life: u32,
}

impl Still {
    fn of(yard: Option<(&Yard, &[tmf_modes::cubes::State])>, towers: &Towers) -> Still {
        let cubes = yard.map(|(y, all)| all.iter().map(|s| (Vec3::from_array(y.foot(s)), y.heading(s))).collect());
        Still { cubes: cubes.unwrap_or_default(), aims: towers.aims().to_vec(), off: (0..towers.aims().len()).fold(0, |b, i| b | i32::from(towers.is_off(i)) << i), hit: towers.hit(), life: towers.life() }
    }

    fn between(&self, to: &Still, alpha: f32) -> Still {
        // Through a portal nothing slides across the track.
        let cubes = self.cubes.iter().zip(&to.cubes).map(|(a, b)| if a.0.distance(b.0) > 3.0 { *b } else { (a.0.lerp(b.0, alpha), b.1) });
        Still { cubes: cubes.collect(), ..to.clone() }
    }
}

/// Its picture at the start of a race, where the first car has been seen by every tower for `sees` ticks, or was hit just
/// now with [`AIMS`].
pub(super) fn shown(course: &Course, faces: Option<Arc<Faces>>, sees: u32, off: bool) -> Box<dyn Face> {
    struct Nothing;
    impl Face for Nothing {}
    let mut d = Devices::new(Box::new(Nothing), course, faces, Arc::new(Trail::new(1)));
    let mut s = d.still(0, 0.0);
    s.aims.iter_mut().for_each(|a| a.sees = sees % AIMS);
    s.hit = (sees == AIMS).then_some(Hit { tower: 0, at: [0.0; 3], ago: 3, number: 1, count: 1 });
    s.off = if off { -1 } else { 0 };
    d.trail.seats[0].lock().unwrap().push_back((0, s));
    d.ticks = vec![([0, 0], 1.0)];
    Box::new(d)
}

/// Of each seat of this computer after its last ticks.
struct Trail {
    seats: Vec<Mutex<VecDeque<(u64, Still)>>>,
    /// Of the race, for the cubes; there after the modes.
    portals: OnceLock<Shared>,
    /// The number of the first driver at this computer.
    first: AtomicUsize,
}

impl Trail {
    fn new(seats: usize) -> Trail {
        Trail { seats: (0..seats).map(|_| Mutex::default()).collect(), portals: OnceLock::new(), first: AtomicUsize::new(0) }
    }

    fn of(&self, seat: usize) -> Option<MutexGuard<'_, VecDeque<(u64, Still)>>> {
        self.seats.get(seat).map(|t| t.lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn between(&self, seat: usize, [from, to]: [u64; 2], alpha: f32) -> Option<Still> {
        let t = self.of(seat)?;
        let at = |tick: u64| t.iter().min_by_key(|(n, _)| n.abs_diff(tick)).map(|(_, s)| s);
        Some(at(from)?.between(at(to)?, alpha))
    }
}

/// Beside one simulation, on its thread.
struct Near {
    cubes: Option<Mirror>,
    towers: Towers,
    pulls: Pulls,
    faces: Option<Arc<Faces>>,
    trail: Arc<Trail>,
    seat: usize,
    refused: bool,
}

/// Whether the line from `a` along `way` touches a box.
fn crosses(b: &Block, a: Vec3, way: Vec3) -> bool {
    let (z, y) = (Vec3::from_array(b.forward), Vec3::from_array(b.up));
    let from = a - Vec3::from_array(b.center);
    let mut inside = [0.0f32, 1.0];
    for (axis, half) in [y.cross(z), y, z].into_iter().zip(b.half) {
        let (p, d) = (from.dot(axis), way.dot(axis));
        if d.abs() < 1e-6 {
            if p.abs() > half {
                return false;
            }
            continue;
        }
        let ends = [(-half - p) / d, (half - p) / d];
        inside = [inside[0].max(ends[0].min(ends[1])), inside[1].min(ends[0].max(ends[1]))];
    }
    inside[0] <= inside[1]
}

/// Whether a cube or a tower is between two points.
fn covered(still: Still, yard: Option<&Yard>, towers: &[Tower], from: Vec3, to: Vec3) -> bool {
    let up = [0.0, 1.0, 0.0];
    let cubes = still.cubes.into_iter().enumerate().map(|(i, (at, heading))| {
        let half = 0.5 * yard.map_or(0.0, |y| y.size(i));
        Block { center: (at + Vec3::Y * half).to_array(), forward: (Quat::from_rotation_y(heading.to_radians()) * Vec3::Z).to_array(), up, half: [half; 3] }
    });
    let towers = towers.iter().map(stands).map(|g| Block { center: g.center, forward: g.forward, up, half: g.half });
    cubes.chain(towers).any(|b| crosses(&b, from, to - from))
}

/// Whether nothing is between two points: neither the track nor a cube.
fn clear(faces: Option<&Faces>, cubes: &[Block], from: [f32; 3], to: [f32; 3]) -> bool {
    let (a, way) = (Vec3::from_array(from), Vec3::from_array(to) - Vec3::from_array(from));
    !cubes.iter().any(|b| crosses(b, a, way)) && faces.is_none_or(|f| f.face(from, to).is_none())
}

/// As large as they look.
fn boxes(yard: &Yard, now: &[tmf_modes::cubes::State]) -> Vec<Block> {
    now.iter().enumerate().map(|(i, s)| {
        let (p, half) = (yard.part(i, s), 0.5 * yard.size(i));
        Block { center: p.center, forward: p.forward, up: p.up, half: [half; 3] }
    }).collect()
}

impl Beside for Near {
    fn start(&mut self, e: &Effect) {
        self.cubes.iter_mut().for_each(|c| c.start(e));
        self.towers.start(e);
    }

    fn step(&mut self, sim: &mut dyn Simulation, gates: &Blocks, car: &CarState) {
        let Some(m) = sim.motion() else { return };
        let mut velocity = m.velocity;
        let mut solid = Vec::new();
        if let Some(c) = &mut self.cubes {
            if let Some(p) = self.trail.portals.get() {
                c.set_portals(p, self.trail.first.load(Ordering::Relaxed) + self.seat);
            }
            velocity = c.step(&m).unwrap_or(velocity);
            let at = Vec3::from_array(m.position);
            let parts = c.now().iter().enumerate().map(|(i, s)| c.yard().part(i, s)).filter(|p| Vec3::from_array(p.center).distance(at) < NEAR);
            gates.set_cubes(self.seat, parts.map(|p| Block { center: p.center, forward: p.forward, up: p.up, half: p.half }).collect());
            solid = boxes(c.yard(), c.now());
        }
        if !self.towers.is_empty() {
            let faces = self.faces.as_deref();
            velocity = self.towers.step(&CarMotion { velocity, ..m }, |a, b| clear(faces, &solid, a, b)).unwrap_or(velocity);
        }
        if let Some(more) = self.pulls.at(m.position, car.wheel_contact.contains(&true)) {
            velocity = std::array::from_fn(|i| velocity[i] + more[i]);
        }
        if velocity != m.velocity
            && !self.refused
            && let Err(e) = sim.set_motion(&CarMotion { velocity, ..m })
        {
            self.refused = true;
            eprintln!("Game mode: cubes, towers and gravity do not reach the car: {e}");
        }
    }

    fn effect(&mut self) -> Option<Effect> {
        self.towers.is_out().then(|| {
            // At the start of a race the car is put back without a respawn.
            self.towers.respawned();
            Effect::Respawn
        })
    }

    fn respawned(&mut self) {
        self.towers.respawned();
    }

    fn note(&mut self, tick: u64) {
        let Some(mut t) = self.trail.of(self.seat) else { return };
        if t.len() >= KEPT {
            t.pop_front();
        }
        t.push_back((tick, Still::of(self.cubes.as_ref().map(|c| (c.yard(), c.now())), &self.towers)));
    }

    fn restart(&mut self, gates: &Blocks) {
        self.cubes.iter_mut().for_each(Mirror::restart);
        self.towers.restart();
        gates.set_cubes(self.seat, Vec::new());
        if let Some(mut t) = self.trail.of(self.seat) {
            t.clear();
        }
    }
}

/// The same of a recorded race: computed again from where the cars were.
struct Film {
    game: Game,
    towers: Towers,
    player: usize,
    /// Parts of the players' rows, a new one is a new run.
    parts: Vec<usize>,
    respawns: u32,
    /// As they were in the recorded race, and how many changes of them are on it.
    portals: Shared,
    stand: Option<usize>,
    /// Slots that are computed.
    done: u32,
    last: [Still; 2],
}

impl Film {
    fn new(course: &Course, run: &Run, player: usize) -> Film {
        let mut game = Game::new(run.players.len(), 1).with_machines(&course.objects, false);
        let modes = toml::from_str::<tmf_modes::options::RaceModes>(&run.modes).unwrap_or_default().cleaned();
        let board = tmf_modes::portals::Board::default().with_options(&modes.options.portal);
        let portals = Arc::new(Mutex::new(board));
        game.set_portals(&portals);
        Film { portals, stand: None, game, towers: Towers::new(&course.objects), player, parts: vec![0; run.players.len()], respawns: 0, done: 0, last: Default::default() }
    }

    fn go(&mut self, run: &Run, yard: Option<&Yard>, faces: Option<&Faces>, slot: u32) {
        while self.done <= slot {
            crate::mod_play::set_portals(&self.portals, run, self.done, &mut self.stand);
            let mut cars = Vec::new();
            for (k, p) in run.players.iter().enumerate() {
                let Some((part, row)) = run.row(k, self.done) else {
                    cars.push(None);
                    continue;
                };
                if std::mem::replace(&mut self.parts[k], part) != part {
                    self.game.restart(k);
                    if k == self.player {
                        self.towers.restart();
                    }
                }
                let s = mod_tape::unpack(row, self.done, p).0.snap;
                if k == self.player && std::mem::replace(&mut self.respawns, s.respawn_count) != s.respawn_count {
                    self.towers.respawned();
                }
                let motion = CarMotion { position: s.car.position, rotation: s.car.rotation, velocity: s.car.linear_velocity, angular_velocity: s.car.angular_velocity };
                cars.push(Some(PlayerTick {
                    motion,
                    ground: s.car.wheel_contact.map(|c| c.then_some(0)),
                    progress: s.checkpoints_collected + s.laps_completed,
                    respawns: s.respawn_count,
                    ..Default::default()
                }));
            }
            let mut out = Outcome::default();
            self.game.tick(&cars, &mut out);
            out.effects.iter().filter(|(k, _)| *k == self.player).for_each(|(_, e)| self.towers.start(e));
            if let Some(c) = cars.get(self.player).copied().flatten() {
                let solid = yard.zip(self.game.cubes()).map_or(Vec::new(), |(y, all)| boxes(y, all));
                self.towers.step(&c.motion, |a, b| clear(faces, &solid, a, b));
                if self.towers.is_out() {
                    if goes_back(run, self.player, self.done) { self.towers.respawned() } else { self.towers.drove_on() }
                }
            }
            self.last.swap(0, 1);
            self.last[1] = Still::of(yard.zip(self.game.cubes()), &self.towers);
            self.done += 1;
        }
    }
}

/// Whether the car of a recorded race respawns right after `slot` or is at its start then.
fn goes_back(run: &Run, player: usize, slot: u32) -> bool {
    /// Ticks until it is there, and how far it may be from the place (m).
    const SOON: u32 = 10;
    const NEAR: f32 = 2.0;
    let Some(p) = run.players.get(player) else { return false };
    let car = |at: Option<(usize, &[u32])>| at.map(|(part, row)| (part, mod_tape::unpack(row, slot, p).0.snap));
    let (Some((part, now)), Some((later, then))) = (car(run.row(player, slot)), car(run.row(player, slot + SOON))) else { return false };
    let start = p.parts.get(part).and_then(|q| car(run.row(player, q.start)));
    let place = |s: &tmf_scene::SimSnapshot| Vec3::from_array(s.car.position);
    part == later && (then.respawn_count != now.respawn_count || start.is_some_and(|(_, s)| place(&s).distance(place(&then)) < NEAR))
}

struct Devices {
    inner: Box<dyn Face>,
    course: Course,
    yard: Option<Yard>,
    towers: Vec<Tower>,
    faces: Option<Arc<Faces>>,
    trail: Arc<Trail>,
    ticks: Vec<([u64; 2], f32)>,
    film: Option<Film>,
    meshes: Option<Meshes>,
    heard: Vec<Heard>,
    /// Where the heads of the towers look, for each view.
    heads: Vec<Vec<f32>>,
    puffs: Puffs,
}

/// What a view had last.
#[derive(Default)]
struct Heard {
    aims: Vec<Aim>,
    /// [`Hit::number`].
    hits: u32,
    /// Place of each cube, and when it moved last.
    cubes: Vec<(Vec3, f32)>,
}

impl Devices {
    fn new(inner: Box<dyn Face>, course: &Course, faces: Option<Arc<Faces>>, trail: Arc<Trail>) -> Devices {
        Devices {
            inner,
            yard: Yard::new(&course.objects),
            towers: towers(&course.objects).collect(),
            course: course.clone(),
            faces,
            trail,
            ticks: Vec::new(),
            film: None,
            meshes: None,
            heard: Vec::new(),
            heads: Vec::new(),
            puffs: Puffs::default(),
        }
    }

    fn still(&self, seat: usize, alpha: f32) -> Still {
        match &self.film {
            Some(f) => f.last[0].between(&f.last[1], alpha),
            None => {
                let (ticks, alpha) = self.ticks.get(seat).copied().unwrap_or_default();
                // Before the first tick everything is at home.
                self.trail.between(seat, ticks, alpha).unwrap_or_else(|| Still::of(self.yard.as_ref().map(|y| (y, y.home())), &Towers::new(&self.course.objects)))
            }
        }
    }

    /// Whether a cube or a tower is between two points, as seat `seat` sees it.
    fn between(&self, seat: usize, from: Vec3, to: Vec3) -> bool {
        covered(self.still(seat, 1.0), self.yard.as_ref(), &self.towers, from, to)
    }

    /// Answers with what there is to read.
    fn hear(&mut self, seat: usize, s: &Still, car: &CarState, time: f32, several: bool, out: &mut Out) -> Option<&'static str> {
        let (ear, turn) = (Vec3::from_array(car.position), Quat::from_array(car.rotation).normalize());
        if self.heard.len() <= seat {
            self.heard.resize_with(seat + 1, Heard::default);
        }
        let mut noise = |at: Vec3, sound, gain: f32, near: f32, pitch: f32| {
            let to = at - ear;
            let side = -(turn.inverse() * to).normalize_or_zero().x;
            out.noise(Noise { seat: Some(seat), sound, gain: gain / (1.0 + (to.length() / near).powi(2)), pan: if several { 0.0 } else { 0.7 * side }, pitch });
        };
        let h = &mut self.heard[seat];
        let hits = s.hit.map_or(0, |h| h.number);
        let before = std::mem::replace(&mut h.hits, hits);
        // Not in the first picture, nor after a jump in a recorded race: the hit may be long ago.
        let struck = s.hit.filter(|_| hits > before && h.aims.len() == s.aims.len());
        if let Some(hit) = struck {
            let sound = if hit.count == OUT { KartSound::Boom } else { KartSound::Hit };
            noise(Vec3::from_array(hit.at), sound, 1.0, 40.0, 1.0);
        }
        for ((t, now), was) in self.towers.iter().zip(&s.aims).zip(&h.aims) {
            let at = Vec3::from_array(t.eye());
            // Four beeps until it acts, each higher than the one before.
            let step = |a: &Aim| 4 * a.sees / AIMS;
            if now.sees > was.sees && (step(now) > step(was) || was.sees == 0) {
                noise(at, KartSound::Warn, 0.9, 70.0, 0.8 + 0.15 * step(now) as f32);
            } else if now.rests > was.rests {
                noise(at, KartSound::Throw, 1.0, 70.0, 0.7);
            }
        }
        h.aims.clone_from(&s.aims);
        let text = match struck.map(|h| h.count) {
            Some(1) => Some("|Modes|Hit 1 of 3"),
            Some(2) => Some("|Modes|Hit 2 of 3"),
            Some(OUT) => Some("|Modes|Hit 3 of 3: you are out"),
            _ => None,
        };
        let fresh = h.cubes.len() != s.cubes.len();
        h.cubes.resize(s.cubes.len(), (Vec3::ZERO, time));
        for ((at, _), (was, moved)) in s.cubes.iter().zip(&mut h.cubes) {
            let way = at.distance(std::mem::replace(was, *at));
            if fresh || way < 0.002 {
                continue;
            }
            // It begins to slide.
            if time - std::mem::replace(moved, time) > 0.4 {
                noise(*at, KartSound::Clank, 0.7, 25.0, 0.75);
            }
        }
        text
    }
}

impl Face for Devices {
    fn load(&mut self, scene: &mut SceneRenderer) {
        self.inner.load(scene);
        let mut add = |m: &Mesh, class| scene.add_dynamic_mesh(m, DynamicMaterial { class, color: [1.0; 4], texture: None });
        let cube = crate::mesh_gen::cube();
        self.meshes = Some(Meshes {
            crates: self.yard.as_ref().map_or(Vec::new(), |y| (0..y.home().len()).map(|i| add(&crate_mesh(y.size(i)), MaterialClass::Opaque)).collect()),
            body: add(&body(), MaterialClass::Opaque),
            head: add(&head(), MaterialClass::Opaque),
            glow: add(&corners(), MaterialClass::Additive),
            cube: add(&cube, MaterialClass::Opaque),
            light: add(&cube, MaterialClass::Additive),
            reaches: self.towers.iter().map(|t| add(&reach(t, self.faces.as_deref()), MaterialClass::Additive)).collect(),
            zones: self.course.objects.iter().filter_map(|o| if let Object::Gravity { zone: Some(z), .. } = o { Some(add(&edges(*z), MaterialClass::Additive)) } else { None }).collect(),
        });
    }
    fn portals(&mut self, all: &Shared) {
        self.inner.portals(all);
        let _ = self.trail.portals.set(all.clone());
    }
    fn ticks(&mut self, seat: usize, ticks: [u64; 2], alpha: f32) {
        self.inner.ticks(seat, ticks, alpha);
        if self.ticks.len() <= seat {
            self.ticks.resize(seat + 1, Default::default());
        }
        self.ticks[seat] = (ticks, alpha);
    }
    fn replay(&mut self, course: &Course, run: &Run, player: usize, slot: u32) {
        self.inner.replay(course, run, player, slot);
        let f = self.film.take().filter(|f| f.player == player && slot + 1 >= f.done);
        let mut f = f.unwrap_or_else(|| Film::new(course, run, player));
        f.go(run, self.yard.as_ref(), self.faces.as_deref(), slot.min(run.end()));
        self.film = Some(f);
    }
    fn forget(&mut self) {
        self.inner.forget();
        self.heard.clear();
    }
    fn look(&mut self, m: &Moment, events: &[Event], out: &mut Out) {
        self.trail.first.store(m.first, Ordering::Relaxed);
        self.inner.look(m, events, out);
    }
    fn event(&mut self, e: &Event, m: &Moment, out: &mut Out) {
        self.inner.event(e, m, out);
    }
    fn film(&self) -> Option<super::football::view::Film<'_>> {
        self.inner.film()
    }
    fn hides(&self, seat: usize, from: Vec3, to: Vec3) -> bool {
        self.inner.hides(seat, from, to) || self.between(seat, from, to)
    }
    #[cfg(feature = "fv")]
    fn show(&mut self, open: f32) {
        self.inner.show(open);
    }
    fn draw(&mut self, m: &Moment, views: &mut [Vec<DynamicObject>], out: &mut Out) {
        self.inner.draw(m, views, out);
        let several = views.len() > 1;
        let mut puffs = std::mem::take(&mut self.puffs);
        puffs.clear();
        let one_of_all = self.film.is_some() || m.cars.len() > views.len();
        for (seat, view) in views.iter_mut().enumerate() {
            let s = self.still(seat, m.alpha);
            let car = m.cars.get(if one_of_all { m.first } else { seat }).copied();
            super::partlog::note(seat, || {
                let cubes: Vec<_> = s.cubes.iter().map(|c| c.0.to_array()).collect();
                let aims: Vec<_> = s.aims.iter().map(|a| [a.sees, a.rests]).collect();
                format!("devices car {:.2?} speed {:.1} cubes {cubes:.3?} aims {aims:?} off {}", car.map(|c| c.position), car.map_or(0.0, |c| Vec3::from_array(c.linear_velocity).length() * 3.6), s.off)
            });
            if let Some(c) = car {
                if let Some(text) = self.hear(seat, &s, c, m.time, several, out) {
                    out.say(m.first + seat, text, m.now);
                }
                if let Some(h) = s.hit {
                    let age = (h.ago as f32 + m.alpha) * tmf_modes::TICK_S;
                    if age < KNOCK {
                        let foot = Vec3::Y * 0.4;
                        let at = if h.count == OUT { Vec3::from_array(h.at) } else { Vec3::from_array(c.position) + foot };
                        puffs.knock(at - foot, Vec3::Y, age, KNOCK);
                    }
                }
            }
            let Some(meshes) = &self.meshes else { continue };
            for (i, (o, (at, heading))) in meshes.crates.iter().zip(&s.cubes).enumerate() {
                let q = Quat::from_rotation_y(heading.to_radians());
                view.push(DynamicObject { mesh: *o, transform: Mat4::from_rotation_translation(q, *at), tint: PLAIN });
                let size = self.yard.as_ref().map_or(1.0, |y| y.size(i));
                view.push(DynamicObject { mesh: meshes.glow, transform: Mat4::from_scale_rotation_translation(Vec3::splat(size), q, *at), tint: tint(YELLOW, 0.8) });
            }
            if self.heads.len() <= seat {
                self.heads.resize(seat + 1, Vec::new());
            }
            let heads = &mut self.heads[seat];
            heads.resize(self.towers.len(), 0.0);
            for (i, (t, head)) in self.towers.iter().zip(heads).enumerate() {
                let aim = s.aims.get(i).copied().unwrap_or_default();
                draw_tower(meshes, i, t, &aim, s.off >> i & 1 != 0, car.map(|c| Vec3::from_array(c.position)), m.time, head, view);
                if let Some(h) = s.hit.filter(|h| h.tower == i) {
                    draw_shot(meshes, t, &h, car.map(|c| Vec3::from_array(c.position)), m.alpha, view);
                }
            }
            let mut zones = meshes.zones.iter();
            for o in self.course.objects.iter() {
                match o {
                    Object::Cube { spot, width, depth, .. } => draw_field(meshes, spot, [*width, *depth], view),
                    Object::Gravity { spot, zone: Some(zone), strength, tilt } => {
                        let Some(mesh) = zones.next() else { continue };
                        let transform = Mat4::from_rotation_translation(Quat::from_rotation_y(spot.heading.to_radians()), Vec3::from_array(spot.ground));
                        view.push(DynamicObject { mesh: *mesh, transform, tint: tint(zone_colour(*strength), 0.35) });
                        // The lights only where they can be seen.
                        let far = zone[0].max(zone[1]) + 200.0;
                        if car.is_none_or(|c| Vec3::from_array(c.position).distance(Vec3::from_array(spot.ground)) < far) {
                            draw_zone(meshes, spot, *zone, *strength, *tilt, m.time, view);
                        }
                    }
                    _ => {}
                }
            }
        }
        self.puffs = puffs;
    }
    fn puffs(&self) -> Option<&Puffs> {
        self.inner.puffs().filter(|p| !p.is_empty()).or(Some(&self.puffs))
    }
    fn status(&self, car: &CarView) -> Option<(&'static str, String)> {
        self.inner.status(car)
    }
    fn hud(&self, h: &Hud, v: &mut tmf_menu::screens::RaceHudValues) {
        self.inner.hud(h, v);
        // Who only watches has no speed on the display and no life either.
        if !self.towers.is_empty() && !v.speed.is_empty() {
            v.life = Some(self.still(h.player, 1.0).life as f32 / LIFE as f32);
        }
    }
    fn board(&self, v: &View, tr: &dyn Fn(&str) -> String) -> Option<Board> {
        self.inner.board(v, tr)
    }
    fn tell(&self) -> Vec<Vec<u8>> {
        self.inner.tell()
    }
    fn first_wall(&self, f: &tmf_modes::items::Flight) -> Option<u32> {
        self.inner.first_wall(f)
    }
}

struct Meshes {
    crates: Vec<DynamicMeshId>,
    body: DynamicMeshId,
    head: DynamicMeshId,
    /// A unit cube that stands on y = 0, and the same as light.
    cube: DynamicMeshId,
    light: DynamicMeshId,
    /// The light on the corners of a cube with an edge of 1 m.
    glow: DynamicMeshId,
    /// Of each tower, and of each zone.
    reaches: Vec<DynamicMeshId>,
    zones: Vec<DynamicMeshId>,
}

const PLAIN: [f32; 4] = [1.0; 4];
const STEEL: [f32; 3] = [0.34, 0.36, 0.39];
const LIGHT: [f32; 3] = [0.56, 0.58, 0.61];
const DARK: [f32; 3] = [0.10, 0.105, 0.115];
const YELLOW: [f32; 3] = [0.93, 0.62, 0.03];
const RED: [f32; 3] = [1.0, 0.08, 0.03];
const BLUE: [f32; 3] = [0.10, 0.55, 1.0];
const GREEN: [f32; 3] = [0.05, 1.0, 0.18];

#[derive(Default)]
struct Shape(Mesh);

impl Shape {
    fn grown(mut self, by: f32) -> Mesh {
        self.0.vertices.iter_mut().for_each(|v| v.position = v.position.map(|x| x * by));
        self.0
    }

    /// A flat face with its corners in order around it; `out` is on the side it is seen from.
    fn face(&mut self, corners: &[Vec3], out: Vec3, rgb: [f32; 3]) {
        let normal = (corners[1] - corners[0]).cross(corners[2] - corners[0]).normalize_or(Vec3::Y);
        let turned = normal.dot(out) < 0.0;
        let normal = if turned { -normal } else { normal };
        let base = self.0.vertices.len() as u32;
        self.0.vertices.extend(corners.iter().map(|p| Vertex { position: p.to_array(), normal: normal.to_array(), color: [rgb[0], rgb[1], rgb[2], 1.0], uv0: [0.0; 2] }));
        for i in 1..corners.len() as u32 - 1 {
            self.0.indices.extend(if turned { [base, base + i + 1, base + i] } else { [base, base + i, base + i + 1] });
        }
    }

    /// A ring of eight sides between two heights.
    fn ring(&mut self, y: [f32; 2], r: [f32; 2], rgb: [f32; 3]) {
        let at = |i: usize, k: usize| {
            let a = TAU * (i as f32 + 0.5) / 8.0;
            Vec3::new(r[k] * a.cos(), y[k], r[k] * a.sin())
        };
        for i in 0..8 {
            let all = [at(i, 0), at(i + 1, 0), at(i + 1, 1), at(i, 1)];
            // A flat ring looks up.
            let out = if y[0] == y[1] { Vec3::Y } else { ((all[0] + all[1]) * 0.5).with_y(0.0) };
            self.face(&all, out, rgb);
        }
    }

    fn lid(&mut self, y: f32, r: f32, rgb: [f32; 3]) {
        let all: Vec<_> = (0..8).map(|i| TAU * (i as f32 + 0.5) / 8.0).map(|a| Vec3::new(r * a.cos(), y, r * a.sin())).collect();
        self.face(&all, Vec3::Y, rgb);
    }

    fn block(&mut self, lo: Vec3, hi: Vec3, rgb: [f32; 3]) {
        for axis in 0..3 {
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            for (side, at) in [(-1.0, lo), (1.0, hi)] {
                let corners = [(false, false), (true, false), (true, true), (false, true)].map(|(a, b)| {
                    let mut p = at;
                    (p[u], p[v]) = (if a { hi[u] } else { lo[u] }, if b { hi[v] } else { lo[v] });
                    p
                });
                let mut out = Vec3::ZERO;
                out[axis] = side;
                self.face(&corners, out, rgb);
            }
        }
    }
}

/// A steel case on y = 0: bevelled edges, a sunk panel with ribs on each side, yellow corners.
fn crate_mesh(size: f32) -> Mesh {
    let mut s = Shape::default();
    let h = 0.5 * size;
    let bevel = 0.05 * size;
    let sides = [(Vec3::X, Vec3::Y), (Vec3::NEG_X, Vec3::Y), (Vec3::Z, Vec3::Y), (Vec3::NEG_Z, Vec3::Y), (Vec3::Y, Vec3::Z), (Vec3::NEG_Y, Vec3::Z)];
    let middle = Vec3::Y * h;
    for (n, up) in sides {
        let side = up.cross(n);
        let at = |x: f32, y: f32, z: f32| middle + side * x + up * y + n * z;
        let quad = |x: [f32; 2], y: [f32; 2], z: f32| [at(x[0], y[0], z), at(x[1], y[0], z), at(x[1], y[1], z), at(x[0], y[1], z)];
        let (o, i) = (h - bevel, 0.68 * h);
        let deep = h - 0.05 * size;
        // The frame around the panel.
        for (x, y) in [([-o, o], [i, o]), ([-o, o], [-o, -i]), ([-o, -i], [-i, i]), ([i, o], [-i, i])] {
            s.face(&quad(x, y, h), n, LIGHT);
        }
        for (a, b, inner) in [((-i, -i), (i, -i), up), ((i, i), (-i, i), -up), ((-i, i), (-i, -i), side), ((i, -i), (i, i), -side)] {
            s.face(&[at(a.0, a.1, h), at(b.0, b.1, h), at(b.0, b.1, deep), at(a.0, a.1, deep)], inner, DARK);
        }
        s.face(&quad([-i, i], [-i, i], deep), n, STEEL);
        for k in [-0.5, 0.0, 0.5] {
            let (y, w) = (k * i * 1.15, 0.07 * h);
            s.face(&quad([-0.82 * i, 0.82 * i], [y - w, y + w], deep + 0.012 * size), n, DARK);
        }
        for (x, y) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let c = |a: f32, b: f32| at(x * a, y * b, h + 0.004);
            let long = 0.62 * o;
            s.face(&[c(o, o), c(long, o), c(o, long)], n, YELLOW);
        }
        // The bevels towards the next two sides: each edge once.
        for (m, along) in [(side, up), (up, side)] {
            let e = |t: f32, a: f32, b: f32| middle + along * t + n * a + m * b;
            s.face(&[e(-o, h, o), e(o, h, o), e(o, o, h), e(-o, o, h)], n + m, STEEL);
        }
    }
    for x in [-1.0f32, 1.0] {
        for y in [-1.0f32, 1.0] {
            for z in [-1.0f32, 1.0] {
                let (o, d) = (h - bevel, Vec3::new(x, y, z));
                s.face(&[middle + d * Vec3::new(h, o, o), middle + d * Vec3::new(o, h, o), middle + d * Vec3::new(o, o, h)], d, DARK);
            }
        }
    }
    s.0
}

/// Strips of light on the bevels of a cube with an edge of 1 m.
fn corners() -> Mesh {
    let mut s = Shape::default();
    let (h, t) = (0.5, 0.018);
    for axis in 0..3 {
        for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let mut p = Vec3::ZERO;
            (p[(axis + 1) % 3], p[(axis + 2) % 3]) = (a * (h - 0.02), b * (h - 0.02));
            for side in [-1.0, 1.0] {
                let (mut from, mut to) = (p, p);
                (from[axis], to[axis]) = (side * 0.22, side * 0.45);
                s.block(from.min(to) - t + Vec3::Y * h, from.max(to) + t + Vec3::Y * h, [1.0; 3]);
            }
        }
    }
    s.0
}

/// The foot and the column of a tower.
fn body() -> Mesh {
    let mut s = Shape::default();
    s.ring([-1.0, 0.25], [1.03; 2], DARK);
    s.ring([0.25, 0.25], [1.03, 0.9], YELLOW);
    s.ring([0.25, 1.1], [0.9, 0.62], STEEL);
    s.ring([1.1, 1.1], [0.62, 0.42], LIGHT);
    s.ring([1.1, 2.1], [0.42, 0.41], STEEL);
    s.ring([2.1, 2.5], [0.43; 2], YELLOW);
    s.ring([2.5, 3.45], [0.41, 0.38], STEEL);
    s.ring([3.45, 3.58], [0.38, 0.72], LIGHT);
    s.ring([3.58, 3.7], [0.72; 2], DARK);
    s.lid(3.7, 0.72, DARK);
    s.grown(TALL)
}

/// What turns, its eye at the origin and looking along +Z.
fn head() -> Mesh {
    let mut s = Shape::default();
    s.block(Vec3::new(-0.62, -0.42, -0.75), Vec3::new(0.62, 0.42, 0.55), LIGHT);
    s.block(Vec3::new(-0.72, -0.5, -0.55), Vec3::new(-0.62, 0.5, 0.3), DARK);
    s.block(Vec3::new(0.62, -0.5, -0.55), Vec3::new(0.72, 0.5, 0.3), DARK);
    // A hood around the eye.
    for (lo, hi) in [([-0.5, 0.3], [0.5, 0.38]), ([-0.5, -0.38], [0.5, -0.3]), ([-0.5, -0.3], [-0.42, 0.3]), ([0.42, -0.3], [0.5, 0.3])] {
        s.block(Vec3::new(lo[0], lo[1], 0.55), Vec3::new(hi[0], hi[1], 0.95), STEEL);
    }
    s.block(Vec3::new(-0.42, -0.3, 0.55), Vec3::new(0.42, 0.3, 0.6), DARK);
    s.block(Vec3::new(-0.3, 0.42, -0.6), Vec3::new(0.3, 0.5, 0.2), YELLOW);
    s.grown(TALL)
}

fn tint(rgb: [f32; 3], k: f32) -> [f32; 4] {
    [rgb[0] * k, rgb[1] * k, rgb[2] * k, 1.0]
}

/// A box between two points.
fn bar(mesh: DynamicMeshId, from: Vec3, to: Vec3, thick: f32, tint: [f32; 4], out: &mut Vec<DynamicObject>) {
    let way = to - from;
    let l = way.length();
    if l > 1e-3 {
        out.push(DynamicObject { mesh, transform: Mat4::from_scale_rotation_translation(Vec3::new(thick, l, thick), Quat::from_rotation_arc(Vec3::Y, way / l), from), tint });
    }
}

/// `head`: where it looked in the last picture.
#[allow(clippy::too_many_arguments)]
fn draw_tower(m: &Meshes, i: usize, t: &Tower, aim: &Aim, off: bool, car: Option<Vec3>, time: f32, head: &mut f32, out: &mut Vec<DynamicObject>) {
    let ground = Vec3::from_array(t.spot.ground);
    let eye = Vec3::from_array(t.eye());
    out.push(DynamicObject { mesh: m.body, transform: Mat4::from_rotation_translation(Quat::from_rotation_y(t.spot.heading.to_radians()), ground), tint: PLAIN });
    let home = t.spot.heading.to_radians();
    let seen = car.filter(|_| aim.sees > 0);
    // Without a car it looks about in what it can see.
    let (wish, down) = match seen {
        Some(c) => {
            let d = c - eye;
            (d.x.atan2(d.z), (-d.y).atan2(d.x.hypot(d.z)))
        }
        None if off => (home, 0.6),
        None => (home + (0.45 * t.angle.min(300.0)).to_radians() * (0.6 * time + ground.x).sin(), 0.12),
    };
    let turn = (wish - *head + 0.5 * TAU).rem_euclid(TAU) - 0.5 * TAU;
    *head += turn * if seen.is_some() { 0.35 } else { 0.08 };
    let q = Quat::from_rotation_y(*head) * Quat::from_rotation_x(down);
    out.push(DynamicObject { mesh: m.head, transform: Mat4::from_rotation_translation(q, eye), tint: PLAIN });

    let charge = aim.sees as f32 / AIMS as f32;
    let own = if t.slows { BLUE } else { YELLOW };
    // Green: off. Its own colour: awake. Red and faster and faster: it is about to act.
    let lamp = match () {
        () if off => tint(GREEN, 0.35),
        () if aim.rests > 0 => tint(own, 0.15 + if aim.rests > RESTS - 15 { 1.0 } else { 0.0 }),
        () if aim.sees > 0 => tint(RED, 0.4 + 0.6 * f32::from((time * (4.0 + 12.0 * charge)).fract() < 0.5)),
        () => tint(own, 0.6),
    };
    let place = |x: Vec3, size: Vec3| Mat4::from_scale_rotation_translation(size * TALL, q, eye + q * x * TALL);
    out.push(DynamicObject { mesh: m.cube, transform: place(Vec3::new(0.0, -0.28, 0.62), Vec3::new(0.8, 0.56, 0.02)), tint: tint([lamp[0], lamp[1], lamp[2]], 0.6) });
    out.push(DynamicObject { mesh: m.light, transform: place(Vec3::new(0.0, -0.28, 0.63), Vec3::new(0.8, 0.56, 0.02)), tint: lamp });
    if let Some(c) = seen {
        let to = c + Vec3::Y * 0.4;
        bar(m.light, eye + (to - eye).normalize_or_zero() * 1.7, to, 0.05 + 0.10 * charge, tint(RED, 0.15 + 0.5 * charge), out);
    }
    if off {
        return;
    }
    let glow = if seen.is_some() { tint(RED, 0.6) } else { tint(own, 0.35) };
    out.push(DynamicObject { mesh: m.reaches[i], transform: Mat4::from_rotation_translation(Quat::from_rotation_y(home), ground), tint: glow });
}

/// For a moment after a hit (s).
const SHOT: f32 = 0.16;
/// Sparks and smoke of a hit (s).
const KNOCK: f32 = 0.6;

/// The line of a shot from the tower to the car, and light where it leaves.
fn draw_shot(m: &Meshes, t: &Tower, h: &Hit, car: Option<Vec3>, alpha: f32, out: &mut Vec<DynamicObject>) {
    let left = 1.0 - (h.ago as f32 + alpha) * tmf_modes::TICK_S / SHOT;
    if left <= 0.0 {
        return;
    }
    // Who is out is somewhere else already.
    let to = car.filter(|_| h.count != OUT).map_or(Vec3::from_array(h.at), |c| c + Vec3::Y * 0.4);
    let eye = Vec3::from_array(t.eye());
    let from = eye + (to - eye).normalize_or_zero() * 1.7;
    let own = if t.slows { BLUE } else { YELLOW };
    bar(m.light, from, to, 0.55 * left, tint(own, 0.9 * left), out);
    bar(m.light, from, to, 0.16, tint([1.0, 0.95, 0.85], left), out);
    out.push(DynamicObject { mesh: m.light, transform: Mat4::from_scale_rotation_translation(Vec3::splat(1.3 * left), Quat::from_rotation_y(0.8), from - Vec3::Y * 0.65 * left), tint: tint(own, left) });
}

/// The position of a car that stands, over the ground (m).
const STANDS: f32 = 0.35;
/// Height of the light around what a tower sees.
const CURTAIN: f32 = 2.4;

/// What a car at a place on the ground is to a tower.
#[derive(Clone, Copy, PartialEq)]
enum Seen {
    Yes,
    /// Out of its reach.
    Beyond,
    /// Something is in between, or no ground is there.
    No,
}

/// Where a tower sees a car, on the ground around it; in its own space, with its foot at the origin and looking along +Z.
struct Sight<'a> {
    tower: &'a Tower,
    faces: Option<&'a Faces>,
    to_world: Mat4,
}

impl Sight<'_> {
    fn of<'a>(tower: &'a Tower, faces: Option<&'a Faces>) -> Sight<'a> {
        let to_world = Mat4::from_rotation_translation(Quat::from_rotation_y(tower.spot.heading.to_radians()), Vec3::from_array(tower.spot.ground));
        Sight { tower, faces, to_world }
    }

    /// The track below `p` and whether a car on it is seen, as [`Towers::step`] decides it. Cubes move and are left out.
    fn at(&self, p: Vec3) -> (Vec3, Seen) {
        let (high, low) = (EYE - 0.5, -24.0);
        let on = match self.faces {
            None => Some(p.with_y(0.0)),
            Some(f) => {
                let ends = [high, low].map(|y| self.to_world.transform_point3(p.with_y(y)).to_array());
                f.face(ends[0], ends[1]).map(|(share, _)| p.with_y(high + (low - high) * share))
            }
        };
        let Some(on) = on else { return (p, Seen::No) };
        let mut free = true;
        let seen = self.tower.sees(self.to_world.transform_point3(on + Vec3::Y * STANDS).to_array(), |a, b| {
            free = clear(self.faces, &[], a, b);
            free
        });
        (on, if seen { Seen::Yes } else if free { Seen::Beyond } else { Seen::No })
    }
}

/// The edge of what is seen in one direction from the tower.
struct Edge {
    at: f32,
    /// Seen up to there, and not from there on.
    ends: bool,
    /// Because it is too far away.
    range: bool,
    /// Length of the line that leads here.
    run: f32,
}

/// What a tower sees: a line on the ground around it, along walls and around what they hide, and where its reach ends low
/// light over it, as a driver does not see a line from far.
fn reach(t: &Tower, faces: Option<&Faces>) -> Mesh {
    /// Steps along a direction, and between two of them at the far end (m).
    const STEP: f32 = 2.0;
    const FINE: f32 = 0.75;
    let mut s = Shape::default();
    let sight = Sight::of(t, faces);
    let full = t.angle >= 360.0;
    // A little less, or its own border is a matter of rounding.
    let half = 0.5 * t.angle.min(360.0).to_radians() * if full { 1.0 } else { 0.9995 };
    let n = ((2.0 * half * t.range / FINE).ceil() as usize).clamp(24, 1024);
    let way = |i: usize| {
        let a = half * (2.0 * i as f32 / n as f32 - 1.0);
        Vec3::new(a.sin(), 0.0, a.cos())
    };
    let steps = (t.range / STEP).ceil() as usize + 1;
    let far = |k: usize| STEP * (k + 1) as f32;
    // One of the last is always out of reach.
    let all: Vec<Vec<bool>> = (0..=n).map(|i| (0..steps).map(|k| sight.at(way(i) * far(k)).1 == Seen::Yes).collect()).collect();

    let mut line = |a: Vec3, b: Vec3, wide: Vec3, high: f32| {
        let corners = [a, b, b + wide, a + wide].map(|p| sight.at(p));
        // Not up a wall.
        let (low, top) = corners.iter().fold((f32::MAX, f32::MIN), |(l, h), c| (l.min(c.0.y), h.max(c.0.y)));
        // Between two ends that are seen lies the corner of a shadow.
        if corners.iter().any(|c| c.1 != Seen::Yes) || sight.at(0.5 * (a + b)).1 != Seen::Yes || top - low > 2.0 {
            return;
        }
        let up = Vec3::Y * 0.08;
        s.face(&corners.map(|c| c.0 + up), Vec3::Y, [1.0; 3]);
        if high > 0.0 {
            let [a, b, ..] = corners.map(|c| c.0);
            for out in [wide, -wide] {
                let from = s.0.vertices.len();
                s.face(&[a, b, b + Vec3::Y * high, a + Vec3::Y * high], out, [0.55; 3]);
                s.0.vertices[from + 2..].iter_mut().for_each(|v| v.color = [0.0, 0.0, 0.0, 1.0]);
            }
        }
    };
    // 2.1 m of line, 0.9 m of nothing.
    let drawn = |run: f32| run.rem_euclid(3.0) < 2.1;
    let mut last: Vec<Edge> = Vec::new();
    for i in 0..=n {
        let d = way(i);
        let mut now = Vec::new();
        for k in 0..steps - 1 {
            let ends = all[i][k];
            if ends == all[i][k + 1] {
                continue;
            }
            let (mut seen, mut not) = if ends { (far(k), far(k + 1)) } else { (far(k + 1), far(k)) };
            let mut why = Seen::No;
            for _ in 0..7 {
                let middle = 0.5 * (seen + not);
                match sight.at(d * middle).1 {
                    Seen::Yes => seen = middle,
                    w => (not, why) = (middle, w),
                }
            }
            now.push(Edge { at: seen, ends, range: why == Seen::Beyond, run: 0.0 });
        }
        if i > 0 {
            for e in &mut now {
                let Some(l) = last.iter().filter(|l| l.ends == e.ends).min_by(|a, b| (a.at - e.at).abs().total_cmp(&(b.at - e.at).abs())) else { continue };
                if (l.at - e.at).abs() > 2.0 * STEP {
                    continue;
                }
                let (a, b) = (way(i - 1) * l.at, d * e.at);
                e.run = l.run + a.distance(b);
                if drawn(l.run) {
                    let arc = l.range && e.range;
                    line(a, b, d * if e.ends { -1.0 } else { 1.0 } * if arc { 0.9 } else { 0.5 }, if arc { CURTAIN } else { 0.0 });
                }
            }
        }
        last = now;
    }
    // Along the directions: both sides of its view, and the shadows of walls.
    let seen = |i: isize, k: usize| if (0..=n as isize).contains(&i) { all[i as usize][k] } else { full && all[i.rem_euclid(n as isize) as usize][k] };
    for i in -1..=n as isize {
        if full && !(0..n as isize).contains(&i) {
            continue;
        }
        // Not for a pole, whose shadow is as narrow as the line.
        let differ = |k: usize| k < steps && seen(i, k) != seen(i + 1, k) && seen(i - 1, k) == seen(i, k) && seen(i + 2, k) == seen(i + 1, k);
        for k in (0..steps - 1).filter(|k| differ(*k) && differ(k + 1)) {
            let (here, turn) = if seen(i, k) { (i, -1.0) } else { (i + 1, 1.0) };
            let d = way(here as usize);
            let wide = Vec3::new(d.z, 0.0, -d.x) * (0.5 * turn);
            for j in 0..4 {
                let from = far(k) + 0.25 * STEP * j as f32;
                if drawn(from) {
                    line(d * from, d * (from + 0.25 * STEP), wide, 0.0);
                }
            }
        }
    }
    s.0
}

/// The edges of a zone with its foot at the origin.
fn edges([width, depth, height]: [f32; 3]) -> Mesh {
    let mut s = Shape::default();
    let (w, d, r) = (0.5 * width, 0.5 * depth, 0.06);
    let mut line = |a: Vec3, b: Vec3| s.block(a.min(b) - r, a.max(b) + r, [1.0; 3]);
    for x in [-w, w] {
        for z in [-d, d] {
            line(Vec3::new(x, 0.0, z), Vec3::new(x, height, z));
        }
        for y in [0.0, height] {
            line(Vec3::new(x, y, -d), Vec3::new(x, y, d));
        }
    }
    for z in [-d, d] {
        for y in [0.0, height] {
            line(Vec3::new(-w, y, z), Vec3::new(w, y, z));
        }
    }
    s.0
}

/// The border of a cube's field, flat on the ground.
fn draw_field(m: &Meshes, spot: &Spot, [width, depth]: [f32; 2], out: &mut Vec<DynamicObject>) {
    let turn = Quat::from_rotation_y(spot.heading.to_radians());
    let mut flat = |x: f32, z: f32, size: Vec3, rgb: [f32; 3]| {
        out.push(DynamicObject { mesh: m.cube, transform: Mat4::from_scale_rotation_translation(size, turn, Vec3::from_array(spot.ground) + turn * Vec3::new(x, 0.0, z)), tint: tint(rgb, 1.0) });
    };
    let (w, d) = (0.5 * width, 0.5 * depth);
    for side in [-1.0, 1.0] {
        flat(side * (w - 0.1), 0.0, Vec3::new(0.2, 0.05, depth), DARK);
        flat(0.0, side * (d - 0.1), Vec3::new(width, 0.05, 0.2), DARK);
        for other in [-1.0, 1.0] {
            flat(side * (w - 0.75), other * (d - 0.1), Vec3::new(1.5, 0.07, 0.24), YELLOW);
            flat(side * (w - 0.1), other * (d - 0.75), Vec3::new(0.24, 0.07, 1.5), YELLOW);
        }
    }
}

/// Lights that move in a zone as things fall there.
fn draw_zone(m: &Meshes, spot: &Spot, [width, depth, height]: [f32; 3], strength: f32, tilt: f32, time: f32, out: &mut Vec<DynamicObject>) {
    let turn = Quat::from_rotation_y(spot.heading.to_radians());
    let foot = Vec3::from_array(spot.ground);
    let at = |x: f32, y: f32, z: f32| foot + turn * Vec3::new((x - 0.5) * width, y * height, (z - 0.5) * depth);
    let glow = tint(zone_colour(strength), 0.35);
    let way = Vec3::from_array(direction(spot.heading, tilt));
    let local = turn.inverse() * way / Vec3::new(width, height, depth);
    let n = ((width * depth * height).cbrt() * 1.6).clamp(8.0, 32.0) as u32;
    for i in 0..n {
        // Spread evenly without chance: steps of irrational length.
        let from = [0.754_877_7, 0.569_840_3, 0.430_159_7].map(|s: f32| (s * (i + 1) as f32).fract());
        let run = time * 5.0 * strength;
        let p: [f32; 3] = std::array::from_fn(|k| (from[k] + local[k] * run).rem_euclid(1.0));
        let p = at(p[0], p[1], p[2]);
        let long = 0.25 + 0.9 * strength;
        bar(m.light, p, p + way * long, 0.07, glow, out);
    }
}

/// Blue where things weigh less than usual, orange where they weigh more.
fn zone_colour(strength: f32) -> [f32; 3] {
    if strength <= 1.0 { [0.25 + 0.3 * strength, 0.55, 1.0] } else { [1.0, 0.5, 0.15] }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tower_does_not_look_through_a_cube() {
        let b = [Block { center: [0.0, 1.5, 10.0], forward: [0.0, 0.0, 1.0], up: [0.0, 1.0, 0.0], half: [1.5; 3] }];
        assert!(!clear(None, &b, [0.0, 4.2, 0.0], [0.0, 0.9, 13.0]));
        assert!(clear(None, &b, [0.0, 4.2, 0.0], [5.0, 0.9, 13.0]));
        assert!(clear(None, &[], [0.0; 3], [0.0; 3]));
        // Before and behind it, and a thin one far away.
        assert!(clear(None, &b, [0.0, 1.0, 0.0], [0.0, 1.0, 8.4]) && clear(None, &b, [0.0, 1.0, 12.0], [0.0, 1.0, 30.0]));
        let turned = [Block { center: [0.0, 1.0, 300.0], forward: [0.8, 0.0, 0.6], up: [0.0, 1.0, 0.0], half: [0.2; 3] }];
        assert!(!clear(None, &turned, [0.0, 1.0, 0.0], [0.0, 1.0, 900.0]) && clear(None, &turned, [0.5, 1.0, 0.0], [0.5, 1.0, 900.0]));
    }

    struct Nothing;
    impl Face for Nothing {}

    /// Level ground with boxes on it: middle of the foot and size.
    fn hall(boxes: &[(Vec3, Vec3)]) -> Arc<Faces> {
        let boxes = boxes.iter().copied().chain([(Vec3::NEG_Y, Vec3::new(400.0, 1.0, 400.0))]);
        let instances = boxes.map(|(at, size)| tmf_scene::Instance {
            mesh: 0,
            material: 0,
            transform: Mat4::from_scale_rotation_translation(size, Quat::IDENTITY, at).to_cols_array_2d(),
            layer: tmf_scene::RenderLayer::World,
            visible: true,
            lod_level: 0,
            lod_far_distance: 0.0,
        });
        let scene = tmf_scene::RenderScene { meshes: vec![crate::mesh_gen::cube()], materials: vec![Default::default()], instances: instances.collect(), ..Default::default() };
        Faces::of(&scene)
    }

    #[test]
    fn the_line_of_a_tower_is_only_where_it_sees() {
        // A high wall hides all behind it, a low one only a part.
        let faces = hall(&[(Vec3::new(0.0, 0.0, 30.0), Vec3::new(20.0, 8.0, 4.0)), (Vec3::new(30.0, 0.0, 0.0), Vec3::new(2.0, 3.0, 24.0))]);
        for angle in [100, 360] {
            let c = Course::parse(&format!("opentmf-mode 2\ntower 0 0 0 45 60 {angle} 14 push")).unwrap();
            let t = towers(&c.objects).next().unwrap();
            let place = Sight::of(&t, None).to_world;
            let m = reach(&t, Some(&faces));
            let mut shown = Vec::new();
            for f in m.indices.chunks_exact(3) {
                let p = [0, 1, 2].map(|i| place.transform_point3(m.vertices[f[i] as usize].position.into()));
                let middle = (p[0] + p[1] + p[2]) / 3.0;
                for p in p.into_iter().filter(|p| p.y < 0.1).map(|p| p.lerp(middle, 0.02).with_y(0.0)) {
                    assert!(t.sees((p + Vec3::Y * STANDS).to_array(), |a, b| clear(Some(&faces), &[], a, b)), "{angle}: a line at {p}, where no car is seen");
                    shown.push(p);
                }
            }
            let some = |lo: [f32; 2], hi: [f32; 2]| shown.iter().any(|p| p.x > lo[0] && p.z > lo[1] && p.x < hi[0] && p.z < hi[1]);
            assert!(some([-9.0, 27.0], [9.0, 28.0]), "{angle}: along the wall");
            assert!(!some([-9.0, 32.0], [9.0, 70.0]), "{angle}: behind it");
            assert!(some([50.0, -9.0], [61.0, 9.0]) && !some([31.5, -9.0], [40.0, 9.0]), "{angle}: over the low one");
            assert_eq!(shown.iter().any(|p| p.x < -40.0), angle == 360);
        }
    }

    #[test]
    fn a_hit_is_heard_seen_and_read_once() {
        let c = Course::parse("opentmf-mode 2\ntower 0 0 30 0 40 360 9 push").unwrap();
        let mut d = Devices::new(Box::new(Nothing), &c, None, Arc::new(Trail::new(1)));
        d.ticks = vec![([0, 0], 1.0)];
        let (view, car) = (View::default(), CarState::default());
        let mut look = |hit: Option<Hit>| {
            let mut s = Still::of(None, &Towers::new(&c.objects));
            s.hit = hit;
            *d.trail.seats[0].lock().unwrap() = [(0, s)].into();
            let now = std::time::Instant::now();
            let m = Moment { now, time: 0.0, view: &view, was: &view, alpha: 0.0, flight: 0.0, cars: &[&car], first: 0, seats: 1, columns: &[0.0; crate::split::MAX_PLAYERS] };
            let mut out = Out { noises: Vec::new(), notes: vec![None] };
            d.draw(&m, &mut [Vec::new()], &mut out);
            (out.noises.len(), out.notes[0].map(|n| n.0), d.puffs().is_some_and(|p| !p.is_empty()))
        };
        let hit = |number, count, ago| Some(Hit { tower: 0, at: [0.0; 3], ago, number, count });
        assert_eq!(look(None), (0, None, false));
        assert_eq!(look(hit(1, 1, 1)), (1, Some("|Modes|Hit 1 of 3"), true));
        assert_eq!(look(hit(1, 1, 3)), (0, None, true));
        assert_eq!(look(hit(1, 1, 200)), (0, None, false));
        assert_eq!(look(hit(2, 0, 1)), (1, None, true), "in an old recording");
        assert_eq!(look(hit(3, 3, 1)).1, Some("|Modes|Hit 3 of 3: you are out"));
        assert_eq!(look(None), (0, None, false), "a new run");
        assert_eq!(look(hit(1, 1, 1)).0, 1);
    }

    #[test]
    fn cubes_and_towers_are_in_the_way_of_a_shot() {
        let c = Course::parse("opentmf-mode 2\ntower 0 0 30 0 40 90 9 push\ncube 0 0 0 0 9 9 3").unwrap();
        let d = Devices::new(Box::new(Nothing), &c, None, Arc::new(Trail::new(0)));
        let hit = |x: f32, y: f32, z: [f32; 2]| d.hides(0, Vec3::new(x, y, z[0]), Vec3::new(x, y, z[1]));
        assert!(hit(0.0, 1.0, [-20.0, 20.0]) && hit(0.0, 3.5, [10.0, 200.0]));
        assert!(!hit(0.0, 3.5, [-20.0, 20.0]) && !hit(2.0, 1.0, [-20.0, 200.0]) && !hit(0.0, 1.0, [4.0, 20.0]));
    }

    /// A cube before a wall that takes portals. Just over it the wall is free, and the portal comes down behind the cube.
    #[test]
    fn a_shot_over_a_cube_puts_a_portal_behind_it() {
        use crate::modes::portal;
        let c = Course::parse("opentmf-mode 2\ncube 0 0 46 0 10 8 2.7").unwrap();
        let d = Devices::new(Box::new(Nothing), &c, None, Arc::new(Trail::new(0)));
        let (world, eye) = (portal::tests::world(), Vec3::new(0.0, 1.2, 30.0));
        let shot = |height: f32| portal::shot(&world, &[], eye, Vec3::new(0.0, height, 50.0) - eye, 0.0, 100.0).map(|s| (s.portal, s.parts[0][1])).unwrap();
        let (over, hit) = shot(3.5);
        assert!((hit.y - 3.5).abs() < 1e-3 && (over.center.y - portal::HALF.y).abs() < 1e-3, "{hit} {}", over.center);
        assert!(!d.hides(0, eye, hit), "the way of the shot is free");
        assert!(d.hides(0, eye, over.center), "the middle of the portal is behind the cube");
        assert!(d.hides(0, eye, shot(2.0).1), "a shot at the cube");
    }

    /// The default of a forgotten one would silence the mode inside without an error.
    #[test]
    fn everything_a_face_can_do_reaches_the_one_inside() {
        let name = |l: &str| l.strip_prefix("    fn ").and_then(|l| l.split('(').next()).map(str::to_owned);
        let block = |text: &'static str, head: &str| text.lines().skip_while(|l| !l.starts_with(head)).take_while(|l| *l != "}").collect::<Vec<_>>();
        let all: Vec<_> = block(include_str!("face.rs"), "pub trait Face").into_iter().filter_map(name).collect();
        assert!(all.len() >= 14, "{all:?}");
        let here = block(include_str!("devices.rs"), "impl Face for Devices");
        for f in all {
            let body: Vec<_> = here.iter().skip_while(|l| name(l).as_ref() != Some(&f)).take_while(|l| **l != "    }").collect();
            assert!(body.iter().any(|l| l.contains(&format!("self.inner.{f}("))), "Devices does not pass `{f}` on to the face inside");
        }
    }

    #[test]
    fn faces_look_outwards_and_nothing_sticks_out() {
        let zone = edges([6.0, 8.0, 4.0]);
        assert!(zone.vertices.iter().all(|v| v.position[0].abs() < 3.1 && v.position[2].abs() < 4.1 && (-0.1..4.1).contains(&v.position[1])));
        for (m, middle) in [(crate_mesh(3.0), Vec3::Y * 1.5), (body(), Vec3::ZERO), (head(), Vec3::ZERO), (zone, Vec3::ZERO)] {
            for t in m.indices.chunks_exact(3) {
                let [a, b, c] = [0, 1, 2].map(|i| m.vertices[t[i] as usize]);
                let p = [a, b, c].map(|v| Vec3::from_array(v.position));
                let n = (p[1] - p[0]).cross(p[2] - p[0]);
                assert!(n.dot(Vec3::from_array(a.normal)) > 0.0);
                assert!(p.iter().all(|p| (*p - middle).abs().max_element() < 7.1));
            }
        }
        let m = crate_mesh(3.0);
        assert!(m.vertices.iter().all(|v| v.position[0].abs() <= 1.51 && (-0.01..=3.01).contains(&v.position[1])));
    }

    #[test]
    fn tracks_without_them_stay_as_they_are() {
        let c = Course::parse("opentmf-mode 2
lift 0 0 0 0 8 8 0 5 0 4 on 1
gravity 0 0 0 0 all 0.5 0").unwrap();
        assert!(walls(&c).is_empty(), "the solver of the collisions stays away");
        let c = Course::parse("opentmf-mode 2
tower 0 0 0 0 40 90 9 push
cube 0 0 0 0 9 9 3").unwrap();
        assert_eq!(walls(&c).len(), 2);
    }
}
