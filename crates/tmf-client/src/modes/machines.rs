//! Gates that slide, roll or turn, and lifts (`tmf_modes::machines`): beside the simulation, where they stop and carry the
//! car, and on the screen. Own shapes, made here.
//!
//! Every simulation keeps its machines itself and notes where they were after each tick ([`Trail`]); the picture shows them
//! between the same two ticks as the car, so that a car on a lift does not tremble.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use glam::{Mat4, Quat, Vec2, Vec3};
use tmf_audio::kart::KartSound;
use tmf_collide::{Block, Blocks};
use tmf_modes::machines::{BEAM, BLADES, Door, Glide, Jumps, LIFT_THICK, LIP, Lift, PANELS, POST, Part, RIM, RING, SHUTTER, Shop};
use tmf_modes::objects::{Call, Course, GateKind, Object};
use tmf_modes::run::Run;
use tmf_modes::{CarView, Effect, View};
use tmf_render::{DynamicMaterial, DynamicMeshId, DynamicObject, MaterialClass, SceneRenderer};
use tmf_scene::{CarMotion, CarState, LiftBox, Mesh, Simulation, Vertex};

use super::car::Beside;
use super::coop::{Signs, at_gate, channel_tint};
use super::fitted::{Fitted, alike};
use super::face::{Face, Moment, Noise, Out};
use super::gate_look::{self, BAR, Sheet};
use super::registry::ModeEntry;
use super::start::{Place, Start};

pub static MODE: ModeEntry = ModeEntry {
    begin: Some(begin),
    gates_work: |course, _| !course.gates_need_help(),
    walls: super::devices::walls,
    merge: Some(merge),
    alone: Some("|Modes|Moving parts"),
    ..ModeEntry::named("machines")
};

fn begin(s: &mut Start) -> Box<dyn Face> {
    let (course, gates) = (s.course, s.gates_work);
    if s.place == Place::Here {
        println!("Machines: {} gates, {} lifts", s.gates.list().len(), tmf_modes::machines::lifts(&course.objects).len());
    }
    s.rules(|g| g.with_machines(&course.objects, gates && !course.gates_need_help()));
    let mut machines = Machines::new(course, true, gates);
    let trail = machines.trail(s.beside.len());
    for (seat, all) in s.beside.iter_mut().enumerate() {
        all.extend(Works::new(course, true, gates, &trail, seat).map(|w| Box::new(w) as Box<dyn Beside>));
    }
    let signs = (!s.runs("coop")).then(|| Signs::on(s));
    super::devices::around(s, Box::new(Moving { machines, signs }))
}

fn merge(v: &mut View, new: &View) {
    (v.on, v.lifts) = (new.on, new.lifts);
    if v.plates.is_empty() {
        v.plates.clone_from(&new.plates);
    }
    if v.cars.len() < new.cars.len() {
        v.cars.resize(new.cars.len(), CarView::default());
    }
    // The gates are the business of co-op or of this mode; the other has none.
    for (a, b) in v.cars.iter_mut().zip(&new.cars) {
        (a.closed, a.at_gate) = (a.closed | b.closed, a.at_gate | b.at_gate);
    }
}

/// The mode on the screen and in the ear. `signs`: `None` where co-op shows them.
pub(super) struct Moving {
    pub(super) machines: Machines,
    pub(super) signs: Option<Signs>,
}

impl Face for Moving {
    fn load(&mut self, scene: &mut SceneRenderer) {
        self.machines.load(scene);
        self.signs.iter_mut().for_each(|s| s.load(scene));
    }

    fn ticks(&mut self, seat: usize, ticks: [u64; 2], alpha: f32) {
        self.machines.set_ticks(seat, ticks, alpha);
    }

    fn replay(&mut self, course: &Course, run: &Run, player: usize, slot: u32) {
        self.machines.replay(course, run, player, slot);
    }

    fn hides(&self, seat: usize, from: Vec3, to: Vec3) -> bool {
        self.machines.hide(seat, from, to)
    }

    #[cfg(feature = "fv")]
    fn show(&mut self, open: f32) {
        let m = &mut self.machines;
        let pose: Pose = m.doors.iter().map(|_| 1.0 - open).chain(m.lifts.iter().map(|_| open)).collect();
        m.show(&pose);
    }

    fn draw(&mut self, m: &Moment, views: &mut [Vec<DynamicObject>], out: &mut Out) {
        self.signs.iter().for_each(|s| s.draw(m, views));
        if !self.machines.is_empty() {
            self.machines.draw(m.view, m.first, m.alpha, m.cars, views, |n| out.noise(n));
        }
    }

    fn status(&self, car: &CarView) -> Option<(&'static str, String)> {
        at_gate(car)
    }
}

/// Parts of a gate farther from the car than this stop nobody in the next tick.
const NEAR: f32 = 80.0;
/// Ticks a simulation can be ahead of the picture.
const KEPT: usize = 64;

/// 0 to 1 for every gate (shut; bars are 0), then for every lift (far end).
type Pose = Vec<f32>;

fn pose(s: &Shop) -> Pose {
    let doors = s.doors.iter().map(|d| d.as_ref().map_or(0.0, |(_, g)| SHUTTER.share(g)));
    doors.chain(s.lifts.iter().map(|(l, g)| l.rail.share(g))).collect()
}

/// Where the machines of each seat of this computer were after its last ticks.
#[derive(Debug, Default)]
pub struct Trail(Vec<Mutex<VecDeque<(u64, Pose)>>>, Vec<AtomicU32>);

impl Trail {
    fn new(seats: usize) -> Arc<Trail> {
        Arc::new(Trail((0..seats).map(|_| Mutex::default()).collect(), (0..seats).map(|_| AtomicU32::new(0)).collect()))
    }

    /// How often the car was thrown by a jump plate.
    fn throws(&self, seat: usize) -> u32 {
        self.1.get(seat).map_or(0, |n| n.load(Ordering::Relaxed))
    }

    fn of(&self, seat: usize) -> Option<MutexGuard<'_, VecDeque<(u64, Pose)>>> {
        self.0.get(seat).map(|t| t.lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn note(&self, seat: usize, tick: u64, pose: Pose) {
        let Some(mut t) = self.of(seat) else { return };
        if t.len() >= KEPT {
            t.pop_front();
        }
        t.push_back((tick, pose));
    }

    /// Between the ticks `from` and `to`; what is not known (any more) is taken from the nearest one.
    fn between(&self, seat: usize, [from, to]: [u64; 2], alpha: f32) -> Option<Pose> {
        let t = self.of(seat)?;
        let at = |tick: u64| t.iter().min_by_key(|(n, _)| n.abs_diff(tick)).map(|(_, p)| p);
        Some(at(from)?.iter().zip(at(to)?).map(|(a, b)| a + (b - a) * alpha).collect())
    }
}

/// The machines around one simulation, on its thread.
pub struct Works {
    shop: Shop,
    jumps: Jumps,
    trail: Arc<Trail>,
    seat: usize,
    parts: Vec<Part>,
    refused: bool,
}

/// Gates by their bits that are bars: these alone are solid as a whole.
fn bars(shop: &Shop) -> u64 {
    shop.doors.iter().take(64).enumerate().filter(|(_, d)| d.is_none()).fold(0, |b, (i, _)| b | 1 << i)
}

impl Works {
    /// `None` without anything that moves. `gates`: whether gates work at all in this race.
    pub fn new(course: &Course, lifts: bool, gates: bool, trail: &Arc<Trail>, seat: usize) -> Option<Works> {
        let mut shop = Shop::new(&course.objects, gates);
        if !lifts {
            shop.lifts.clear();
        }
        let jumps = if lifts { Jumps::new(&course.objects) } else { Jumps::default() };
        (!shop.is_empty() || !jumps.is_empty()).then(|| Works { shop, jumps, trail: trail.clone(), seat, parts: Vec::new(), refused: false })
    }

}

impl Beside for Works {
    fn start(&mut self, e: &Effect) {
        self.shop.start(e);
    }

    fn whole(&self, bits: u64) -> u64 {
        bits & bars(&self.shop)
    }

    fn step(&mut self, sim: &mut dyn Simulation, gates: &Blocks, car: &CarState) {
        let at = car.position;
        self.shop.step();
        if !self.jumps.is_empty()
            && let Some(push) = self.jumps.tick(at, car.wheel_contact.contains(&true))
            && let Some(m) = sim.motion()
        {
            let velocity = std::array::from_fn(|i| m.velocity[i] + push[i]);
            match sim.set_motion(&CarMotion { velocity, ..m }) {
                Ok(()) => _ = self.trail.1.get(self.seat).map(|n| n.fetch_add(1, Ordering::Relaxed)),
                Err(e) => eprintln!("Game mode: the jump plate cannot throw the car: {e}"),
            }
        }
        if self.shop.doors.iter().any(Option::is_some) {
            self.shop.parts(&mut self.parts);
            let near = |p: &&Part| Vec3::from_array(p.center).distance(Vec3::from_array(at)) < NEAR;
            gates.set_moving(self.seat, self.parts.iter().filter(near).map(|p| Block { center: p.center, forward: p.forward, up: p.up, half: p.half }).collect());
        }
        if !self.shop.lifts.is_empty() && !self.refused {
            let boxes: Vec<_> = self.shop.lifts.iter().map(|(l, g)| {
                let p = l.part(g);
                LiftBox { center: p.center, forward: p.forward, half: p.half, velocity: l.velocity(g) }
            }).collect();
            if !sim.set_lifts(&boxes) {
                self.refused = true;
                eprintln!("Game mode: the lifts of this track carry nobody, the physics library is too old for them");
            }
        }
    }

    fn note(&mut self, tick: u64) {
        if self.shop.told() {
            self.trail.note(self.seat, tick, pose(&self.shop));
        }
    }

    fn restart(&mut self, gates: &Blocks) {
        self.shop.restart();
        self.jumps.restart();
        gates.set_moving(self.seat, Vec::new());
        if let Some(mut t) = self.trail.of(self.seat) {
            t.clear();
        }
    }
}

/// The machines of a recorded race for the player who is followed. They follow from what the rules said.
struct Record {
    shop: Shop,
    player: usize,
    /// Slots that are computed.
    done: u32,
    last: [Pose; 2],
}

impl Record {
    fn at(&mut self, run: &Run, player: usize, slot: u32) {
        if (self.player, slot.max(self.done)) != (player, slot) {
            self.shop.restart();
            (self.player, self.done) = (player, 0);
        }
        while self.done <= slot {
            // What the rules say acts that much later on the cars.
            if let Some(v) = self.done.checked_sub(tmf_modes::lockstep::DELAY as u32).and_then(|s| run.view(s)) {
                self.shop.shut_gates(v.cars.get(player).map_or(0, |c| c.closed));
                self.shop.call_lifts(v.lifts);
                self.shop.step();
            }
            self.last.swap(0, 1);
            self.last[1] = if self.shop.told() { pose(&self.shop) } else { Pose::new() };
            self.done += 1;
        }
    }
}

/// What the picture and the ear need of one machine's last state.
#[derive(Clone, Copy, Default)]
struct Heard {
    share: f32,
    moving: bool,
}

/// Whether the line between two points goes through a box.
fn cuts(p: &Part, from: Vec3, to: Vec3) -> bool {
    let (up, forward) = (Vec3::from_array(p.up), Vec3::from_array(p.forward));
    let (o, d) = (from - Vec3::from_array(p.center), to - from);
    let (mut near, mut far) = (0f32, 1f32);
    for (axis, half) in [up.cross(forward), up, forward].into_iter().zip(p.half) {
        let (o, d) = (o.dot(axis), d.dot(axis));
        if d.abs() < 1e-6 {
            if o.abs() > half {
                return false;
            }
            continue;
        }
        let (a, b) = ((-half - o) / d, (half - o) / d);
        (near, far) = (near.max(a.min(b)), far.min(a.max(b)));
    }
    near < far
}

#[derive(Default)]
pub struct Machines {
    /// By the bits of the gates.
    doors: Vec<Option<Door>>,
    channels: Vec<u8>,
    lifts: Vec<(Lift, Option<u8>)>,
    gates: bool,
    trail: Arc<Trail>,
    /// The ticks the picture is between, for each seat, and how far.
    ticks: Vec<([u64; 2], f32)>,
    record: Option<Record>,
    meshes: Option<Meshes>,
    /// For each view.
    heard: Vec<Vec<Heard>>,
    thrown: Vec<u32>,
    jumps: bool,
}

impl Machines {
    /// `gates`: whether they work in this race.
    pub fn new(course: &Course, lifts: bool, gates: bool) -> Machines {
        let jumps = lifts && course.objects.iter().any(|o| matches!(o, Object::Jump { .. }));
        let mut m = Machines { gates, jumps, ..Machines::default() };
        for o in course.objects.iter() {
            match o {
                Object::Gate { channel, .. } if gates => {
                    m.doors.push(Door::of(o));
                    m.channels.push(*channel);
                }
                Object::Lift { call, .. } if lifts => m.lifts.extend(Lift::of(o).map(|l| (l, if let Call::Channel(c) = call { Some(*c) } else { None }))),
                _ => {}
            }
        }
        m
    }

    /// Shown like this for the first view from now on.
    #[cfg(feature = "fv")]
    pub fn show(&mut self, pose: &[f32]) {
        self.trail = Trail::new(1);
        self.trail.note(0, 0, pose.to_vec());
    }

    pub fn is_empty(&self) -> bool {
        !self.jumps && self.lifts.is_empty() && self.doors.iter().all(Option::is_none)
    }

    /// For the simulations of `seats` players.
    pub fn trail(&mut self, seats: usize) -> Arc<Trail> {
        self.trail = Trail::new(seats);
        self.trail.clone()
    }

    pub fn set_ticks(&mut self, seat: usize, ticks: [u64; 2], alpha: f32) {
        if self.is_empty() {
            return;
        }
        if self.ticks.len() <= seat {
            self.ticks.resize(seat + 1, Default::default());
        }
        self.ticks[seat] = (ticks, alpha);
    }

    pub fn replay(&mut self, course: &Course, run: &Run, player: usize, slot: u32) {
        if self.is_empty() {
            return;
        }
        let gates = self.gates;
        let new = || Record { shop: Shop::new(&course.objects, gates), player: usize::MAX, done: 0, last: Default::default() };
        self.record.get_or_insert_with(new).at(run, player, slot);
    }

    fn pose(&self, seat: usize, alpha: f32) -> Pose {
        let found = match &self.record {
            Some(r) if !r.last[0].is_empty() => Some(r.last[0].iter().zip(&r.last[1]).map(|(a, b)| a + (b - a) * alpha).collect()),
            Some(r) => Some(r.last[1].clone()),
            None => {
                let (ticks, alpha) = self.ticks.get(seat).copied().unwrap_or_default();
                self.trail.between(seat, ticks, alpha)
            }
        };
        let all = self.doors.len() + self.lifts.len();
        // Before the first tick nothing has been told: shut, and at home.
        found.filter(|p| p.len() == all).unwrap_or_else(|| (0..all).map(|i| if i < self.doors.len() { 1.0 } else { 0.0 }).collect())
    }

    /// Whether a gate or a lift is between two points.
    pub fn hide(&self, seat: usize, from: Vec3, to: Vec3) -> bool {
        if self.is_empty() {
            return false;
        }
        let pose = self.pose(seat, 0.0);
        let mut parts = Vec::new();
        for (d, shut) in self.doors.iter().zip(&pose) {
            d.iter().for_each(|d| d.parts(*shut, &mut parts));
        }
        for ((l, _), share) in self.lifts.iter().zip(&pose[self.doors.len()..]) {
            parts.push(l.part(&Glide { at: (share * l.rail.way as f32) as i32, speed: 0 }));
        }
        parts.iter().any(|p| cuts(p, from, to))
    }

    pub fn load(&mut self, scene: &mut SceneRenderer) {
        if self.is_empty() {
            return;
        }
        let makes = plan(&self.doors, GATE_BYTES.min(scene.dynamic_room() / 3 * 2));
        let mut add = |m: &Mesh, coat: Coat| scene.add_dynamic_mesh(m, coat.material());
        let mut doors: Vec<Option<DoorMeshes>> = Vec::new();
        for (i, d) in self.doors.iter().enumerate() {
            let new = d.as_ref().filter(|d| d.fit.is_none()).map(|d| {
                let same = self.doors[..i].iter().position(|o| o.as_ref().is_some_and(|o| alike(o, d)));
                same.and_then(|k| doors[k].clone()).unwrap_or_else(|| DoorMeshes::new(d, makes[i], &mut add))
            });
            doors.push(new);
        }
        let mut fitted: Vec<Option<Fitted>> = Vec::new();
        for (i, d) in self.doors.iter().enumerate() {
            let new = d.as_ref().and_then(|d| {
                let form = d.fit?.form;
                let same = self.doors[..i].iter().position(|o| o.as_ref().is_some_and(|o| alike(o, d)));
                same.and_then(|k| fitted[k].clone()).or_else(|| Some(Fitted::new(d, form, makes[i], &mut add)))
            });
            fitted.push(new);
        }
        let lifts = self.lifts.iter().map(|(l, _)| add(&platform(l), Coat::Metal)).collect();
        let cube = add(&crate::mesh_gen::cube(), Coat::Plain);
        let lamp = add(&crate::mesh_gen::cube(), Coat::Glow);
        self.meshes = Some(Meshes { doors, fitted, lifts, cube, lamp });
    }

    /// `cars`: those of the views.
    pub fn draw(&mut self, view: &View, first: usize, alpha: f32, cars: &[&CarState], views: &mut [Vec<DynamicObject>], mut noise: impl FnMut(Noise)) {
        let Some(m) = &self.meshes else { return };
        let several = views.len() > 1;
        // All cars of a race are handed over where only one of them has a view here.
        let one_of_all = self.record.is_some() || cars.len() > views.len();
        for seat in 0..if self.jumps { views.len() } else { 0 } {
            if self.thrown.len() <= seat {
                self.thrown.resize(seat + 1, 0);
            }
            let n = self.trail.throws(seat);
            if std::mem::replace(&mut self.thrown[seat], n) < n {
                noise(Noise { seat: Some(seat), sound: KartSound::Throw, gain: 0.8, pan: 0.0, pitch: 1.0 });
            }
        }
        for (seat, out) in views.iter_mut().enumerate() {
            let pose = self.pose(seat, alpha);
            super::partlog::note(seat, || format!("machines on {} closed {} pose {pose:.3?}", view.on, view.cars.get(first + seat).map_or(0, |c| c.closed)));
            let (doors, lifts) = pose.split_at(self.doors.len());
            let closed = view.cars.get(first + seat).map_or(u64::MAX, |c| c.closed);
            for (i, (d, m)) in self.doors.iter().zip(&m.fitted).enumerate() {
                if let (Some(d), Some(m)) = (d, m) {
                    m.draw(d, doors[i], closed & 1 << i == 0, out);
                }
            }
            for (i, (d, m)) in self.doors.iter().zip(&m.doors).enumerate() {
                if let (Some(d), Some(meshes)) = (d, m) {
                    draw_door(d, meshes, doors[i], closed & 1 << i == 0, out);
                }
            }
            for (i, ((l, channel), mesh)) in self.lifts.iter().zip(&m.lifts).enumerate() {
                draw_lift(l, *channel, *mesh, m, lifts[i], view.lifts & 1 << i != 0, out);
            }
            // The own car: where it is heard from.
            let Some(car) = cars.get(if one_of_all { first } else { seat }) else { continue };
            let (ear, turn) = (Vec3::from_array(car.position), Quat::from_array(car.rotation).normalize());
            if self.heard.len() <= seat {
                self.heard.resize(seat + 1, Vec::new());
            }
            let fresh = self.heard[seat].len() != pose.len();
            self.heard[seat].resize(pose.len(), Heard::default());
            let n = self.doors.len();
            for (i, (h, share)) in self.heard[seat].iter_mut().zip(&pose).enumerate() {
                let was = std::mem::replace(h, Heard { share: *share, moving: *share != h.share });
                let at = if i < n { self.doors[i].map(|d| d.spot.ground) } else { Some(self.lifts[i - n].0.part(&Glide { at: (share * self.lifts[i - n].0.rail.way as f32) as i32, speed: 0 }).center) };
                let Some(at) = at.filter(|_| !fresh) else { continue };
                let sound = match (was.moving, h.moving, i < n) {
                    (false, true, true) => KartSound::Shutter,
                    (false, true, false) => KartSound::Lift,
                    // It has come to an end, and not to a stop between two pictures of the same tick.
                    (true, false, _) if *share <= 0.0 || *share >= 1.0 => KartSound::Clank,
                    _ => {
                        // A tick that was shown twice is no stop.
                        h.moving |= was.moving && *share > 0.0 && *share < 1.0;
                        continue;
                    }
                };
                let to = Vec3::from_array(at) - ear;
                let far = to.length();
                if far < 130.0 {
                    let side = -(turn.inverse() * to).normalize_or_zero().x;
                    noise(Noise { seat: Some(seat), sound, gain: 0.75 / (1.0 + (far / 22.0).powi(2)), pan: if several { 0.0 } else { 0.7 * side }, pitch: 1.0 });
                }
            }
        }
    }
}

struct Meshes {
    doors: Vec<Option<DoorMeshes>>,
    /// Those in openings.
    fitted: Vec<Option<Fitted>>,
    lifts: Vec<DynamicMeshId>,
    cube: DynamicMeshId,
    lamp: DynamicMeshId,
}

/// How a gate is made that needs a mesh for each step of its motion: a round one, and all in openings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Make {
    pub steps: usize,
    /// With plates and bolts.
    pub fine: bool,
}

/// Which of the `steps` shows a gate that is `shut` so far, 0 for none: only where it hardly stands out of the wall.
pub(super) fn step(shut: f32, steps: usize) -> usize {
    ((shut * steps as f32).round() as usize).clamp(usize::from(shut * STAGES as f32 >= 0.5), steps)
}

/// In memory.
fn bytes(m: &Mesh) -> usize {
    44 * m.vertices.len() + 4 * m.indices.len()
}

/// Bytes for the gates of a track, of what the renderer has for all that moves.
const GATE_BYTES: usize = 128 << 20;
/// Gates larger than this (m²) are the first to be made plain.
const LARGE: f32 = 16.0 * 8.0;
/// Fewer steps than this can be seen in a fine gate.
const FEW: usize = 20;

/// How each gate is made so that all together stay within so many bytes. A track may bring 64 of the largest, each of
/// another size. On usual ones all are fine; then the large ones become plain, then all move in fewer steps, then the small
/// ones become plain as well.
fn plan(doors: &[Option<Door>], room: usize) -> Vec<Make> {
    let (mut makes, mut fixed) = (vec![Make { steps: STAGES, fine: true }; doors.len()], 0);
    // Of each that has a size of its own: a step of it, plain and fine.
    let mut own: Vec<(usize, [usize; 2])> = Vec::new();
    for (i, d) in doors.iter().enumerate() {
        let Some(d) = d.as_ref().filter(|d| !doors[..i].iter().flatten().any(|o| alike(o, d))) else { continue };
        let mut count = |m: &Mesh, _: Coat| {
            fixed += bytes(m);
            DynamicMeshId(0)
        };
        let none = Make { steps: 0, fine: true };
        let of = |shut: f32, fine: bool| match d.fit {
            Some(f) => super::fitted::leaf(d, f.form, shut, fine),
            None => iris(d, 1.0 - shut, fine),
        };
        match d.fit {
            Some(f) => drop(Fitted::new(d, f.form, none, &mut count)),
            None => drop(DoorMeshes::new(d, none, &mut count)),
        }
        if d.fit.is_some() || d.kind == GateKind::Iris {
            // The mean of some steps, and a little more.
            own.push((i, [false, true].map(|fine| [0.125, 0.375, 0.625, 0.875, 1.0].map(|s| bytes(&of(s, fine))).iter().sum::<usize>() / 5 * 11 / 10)));
        }
    }
    let left = room.saturating_sub(fixed);
    let cost = |makes: &[Make], fine: bool| own.iter().filter(|o| makes[o.0].fine == fine).map(|o| o.1[usize::from(fine)]).sum::<usize>();
    let area = |i: usize| doors[i].as_ref().map_or(0.0, |d| d.width * d.height);
    let thin = |makes: &mut Vec<Make>, over: f32, steps: usize| {
        while STAGES * cost(makes, false) + steps * cost(makes, true) > left {
            let Some(o) = own.iter().filter(|o| makes[o.0].fine && area(o.0) > over).max_by_key(|o| o.1[1]) else { return };
            makes[o.0].fine = false;
        }
    };
    thin(&mut makes, LARGE, STAGES);
    thin(&mut makes, 0.0, FEW);
    let (plain, fine) = (cost(&makes, false), cost(&makes, true));
    let steps = [left / plain.max(1), left.saturating_sub(STAGES * plain) / fine.max(1)].map(|n| n.clamp(2, STAGES));
    makes.iter_mut().for_each(|m| m.steps = steps[usize::from(m.fine)]);
    // Equal ones share the meshes of the first.
    (0..doors.len()).map(|i| {
        let first = doors[i].as_ref().and_then(|d| doors[..i].iter().position(|o| o.as_ref().is_some_and(|o| alike(o, d))));
        makes[first.unwrap_or(i)]
    }).collect()
}

/// The blades of a free-standing round gate. What sticks out into the ring is behind its plates.
fn iris(d: &Door, open: f32, fine: bool) -> Mesh {
    let (y, r) = d.round();
    let area: Vec<Vec2> = (0..32).map(|i| Vec2::from_angle(std::f32::consts::TAU * i as f32 / 32.0) * (1.2 * r)).collect();
    gate_look::blades(y, r, open, &area, fine)
}

#[derive(Clone)]
struct DoorMeshes {
    frame: DynamicMeshId,
    /// Slide: a panel, and the one at the edge for either side. Roll: a slat and the bar at the bottom.
    parts: Vec<DynamicMeshId>,
    /// Iris: all blades from shut to open.
    stages: Vec<DynamicMeshId>,
    /// Of the unit cube, which stands on its bottom.
    lamps: Vec<Mat4>,
    lamp: DynamicMeshId,
    glow: DynamicMeshId,
}

/// What a mesh is made of; the colours are in its vertices.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Coat {
    Metal,
    Plain,
    Glow,
}

impl Coat {
    pub(super) fn material(self) -> DynamicMaterial {
        let class = if self == Coat::Glow { MaterialClass::Additive } else { MaterialClass::Opaque };
        DynamicMaterial { class, color: [1.0; 4], texture: (self == Coat::Metal).then(|| PLATE.into()) }
    }
}

/// The scratched plates of the platform blocks, from the installed game; without it the shapes are plain.
const PLATE: &str = "Stadium\\Media\\Texture\\StadiumPlatformD.Texture.gbx";
/// Metres on a shape that the texture covers.
pub(super) const PLATE_SIZE: f32 = 6.0;

/// Times the texture (0.66 on average) these are the tones of `StadiumCircuitD` and `StadiumRoadDetailsD`: nearly black
/// steel, pale plates and an orange band.
pub(super) const STEEL: [f32; 3] = [0.27, 0.27, 0.28];
pub(super) const LIGHT: [f32; 3] = [0.92, 0.91, 0.90];
pub(super) const GREY: [f32; 3] = [0.62, 0.62, 0.62];
pub(super) const DARK: [f32; 3] = [0.12, 0.12, 0.125];
pub(super) const ORANGE: [f32; 3] = [1.0, 0.60, 0.05];
pub(super) const BLACK: [f32; 3] = [0.05, 0.05, 0.05];
pub(super) const RED: [f32; 4] = [1.0, 0.05, 0.03, 1.0];
pub(super) const GREEN: [f32; 4] = [0.05, 1.0, 0.18, 1.0];
/// Front of a gate's frame and of what moves in it, from the middle.
const FRAME: f32 = 0.55;
pub(super) const LEAF: f32 = 0.09;
const STAGES: usize = 60;
pub(super) const SLAT: f32 = 0.42;
/// Steepness of the stripes is 45 degrees; so wide is one, measured along the edge.
const STRIPE: f32 = 0.55;

/// A mesh in the axes of its gate or lift: across, up, along.
#[derive(Default)]
pub(super) struct Shape(pub(super) Mesh);

impl Shape {
    pub(super) fn face(&mut self, corners: &[Vec3], normal: Vec3, rgb: [f32; 3]) {
        if corners.len() < 3 {
            return;
        }
        let base = self.0.vertices.len() as u32;
        let color = [rgb[0], rgb[1], rgb[2], 1.0];
        let flat = |p: &Vec3| match normal.abs().max_position() {
            0 => [p.z, p.y],
            1 => [p.x, p.z],
            _ => [p.x, p.y],
        };
        self.0.vertices.extend(corners.iter().map(|p| Vertex { position: p.to_array(), normal: normal.to_array(), color, uv0: flat(p).map(|v| v / PLATE_SIZE) }));
        let turned = (corners[1] - corners[0]).cross(corners[2] - corners[0]).dot(normal) < 0.0;
        for i in 1..corners.len() as u32 - 1 {
            self.0.indices.extend(if turned { [base, base + i + 1, base + i] } else { [base, base + i, base + i + 1] });
        }
    }

    fn block(&mut self, lo: Vec3, hi: Vec3, rgb: [f32; 3]) {
        for axis in 0..3 {
            for (side, at) in [(-1.0, lo), (1.0, hi)] {
                let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                let corners = [(false, false), (true, false), (true, true), (false, true)].map(|(a, b)| {
                    let mut p = at;
                    p[u] = if a { hi[u] } else { lo[u] };
                    p[v] = if b { hi[v] } else { lo[v] };
                    p
                });
                let mut n = Vec3::ZERO;
                n[axis] = side;
                self.face(&corners, n, rgb);
            }
        }
    }

    /// Slanted orange and black stripes on the rectangle from `a` along `u` and `v`.
    fn hazard(&mut self, a: Vec3, u: Vec3, v: Vec3, normal: Vec3) {
        let (long, wide) = (u.length(), v.length());
        let at = |p: Vec2| a + u * (p.x / long) + v * (p.y / wide) + normal * 0.012;
        let area = [Vec2::ZERO, Vec2::new(long, 0.0), Vec2::new(long, wide), Vec2::new(0.0, wide)];
        for i in 0..((long + wide) / STRIPE).ceil() as i32 {
            let x = i as f32 * STRIPE;
            let stripe = [Vec2::new(x - wide, 0.0), Vec2::new(x - wide + STRIPE, 0.0), Vec2::new(x + STRIPE, wide), Vec2::new(x, wide)];
            let cut: Vec<Vec3> = clip(&stripe, &area).into_iter().map(at).collect();
            self.face(&cut, normal, if i % 2 == 0 { ORANGE } else { BLACK });
        }
    }
}

/// What of a polygon lies in a convex one; both counterclockwise.
pub(super) fn clip(polygon: &[Vec2], area: &[Vec2]) -> Vec<Vec2> {
    let mut out = polygon.to_vec();
    for i in 0..area.len() {
        let (a, b) = (area[i], area[(i + 1) % area.len()]);
        let side = |p: Vec2| (b - a).perp_dot(p - a);
        let before = std::mem::take(&mut out);
        for j in 0..before.len() {
            let (p, q) = (before[j], before[(j + 1) % before.len()]);
            let (dp, dq) = (side(p), side(q));
            if dp >= 0.0 {
                out.push(p);
            }
            if (dp >= 0.0) != (dq >= 0.0) {
                out.push(p.lerp(q, dp / (dp - dq)));
            }
        }
    }
    out
}

fn post(s: &mut Shape, x: [f32; 2], h: f32) {
    s.block(Vec3::new(x[0], -1.0, -FRAME), Vec3::new(x[1], h, FRAME), STEEL);
    front(s, Vec2::new(x[0] + 0.1, 0.45), Vec2::new(x[1] - 0.1, h - 0.1));
}

/// Two plates one over the other on both sides of a frame.
fn front(s: &mut Shape, lo: Vec2, hi: Vec2) {
    let middle = 0.5 * (lo.y + hi.y);
    let mut all = Sheet::default();
    for (y0, y1) in [(lo.y, middle - 0.06), (middle + 0.06, hi.y)] {
        all.plate(&[Vec2::new(lo.x, y0), Vec2::new(hi.x, y0), Vec2::new(hi.x, y1), Vec2::new(lo.x, y1)], FRAME, LIGHT);
        for y in [y0 + 0.25, y1 - 0.25] {
            all.bolt(Vec2::new(0.5 * (lo.x + hi.x), y), FRAME + 0.03);
        }
    }
    all.both().add_to(&mut s.0, Vec2::ZERO);
}

fn beam(s: &mut Shape, w: f32, h: [f32; 2]) {
    s.block(Vec3::new(-w, h[0], -FRAME - 0.05), Vec3::new(w, h[1], FRAME + 0.05), STEEL);
    for z in [-1.0f32, 1.0] {
        let front = z * (FRAME + 0.05);
        // The orange band between pale edges of the circuit blocks.
        for (low, high, out, rgb) in [(0.0, 0.07, 0.03, LIGHT), (0.07, 0.36, 0.02, ORANGE), (0.36, 0.42, 0.03, LIGHT)] {
            let to = front + z * out;
            s.block(Vec3::new(-w, h[0] + low, front.min(to)), Vec3::new(w, h[0] + high, front.max(to)), rgb);
        }
    }
}

impl DoorMeshes {
    fn new(d: &Door, make: Make, add: &mut impl FnMut(&Mesh, Coat) -> DynamicMeshId) -> DoorMeshes {
        let (w, h) = (0.5 * d.width, d.height);
        let (mut frame, mut parts, mut stages, mut lamps) = (Shape::default(), Vec::new(), Vec::new(), Vec::new());
        let lamp = |x: f32, y: f32, size: Vec3| [-1.0f32, 1.0].map(|z| Mat4::from_scale_rotation_translation(size, Quat::IDENTITY, Vec3::new(x, y, z * (FRAME + 0.09))));
        match d.kind {
            GateKind::Bars => {}
            GateKind::Slide => {
                let (step, pocket) = (w / PANELS as f32, w + w / PANELS as f32 + 0.5 * POST);
                // They reach behind each other, so that nobody sees through between them from the side.
                let panel = step + 0.09;
                for side in [-1.0f32, 1.0] {
                    let (a, b) = (side * w, side * pocket);
                    // Two plates with the panels between them.
                    for z in [-1.0f32, 1.0] {
                        let (n, f) = (z * 0.36, z * FRAME);
                        frame.block(Vec3::new(a.min(b), -1.0, n.min(f)), Vec3::new(a.max(b), h, n.max(f)), STEEL);
                    }
                    front(&mut frame, Vec2::new(a.min(b) + 0.2, 0.5), Vec2::new(a.max(b) - 0.2, h - 0.2));
                    lamps.extend(lamp(side * (w + 0.1), 0.5, Vec3::new(0.09, h - 0.9, 0.05)));
                }
                beam(&mut frame, pocket, [h, h + BEAM]);
                lamps.extend(lamp(0.0, h + 0.48, Vec3::new((0.5 * w).min(3.0), 0.14, 0.05)));
                let by = gate_look::growth(d.width, h);
                for edge in [false, true] {
                    parts.push(add(&gate_look::grown(gate_look::leaf(panel / by, h / by, edge).mesh(), by), Coat::Metal));
                }
            }
            GateKind::Roll => {
                for side in [-1.0f32, 1.0] {
                    let (a, b) = (side * w, side * (w + POST));
                    post(&mut frame, [a.min(b), a.max(b)], h);
                    lamps.extend(lamp(side * (w + 0.06), 0.5, Vec3::new(0.09, h - 0.6, 0.05)));
                }
                // The box the shutter rolls up in.
                beam(&mut frame, w + POST, [h, h + 1.6 * BEAM]);
                lamps.extend(lamp(0.0, h + 0.62, Vec3::new((0.5 * w).min(3.0), 0.16, 0.05)));
                parts.extend([gate_look::slat(w), gate_look::bar(w)].map(|s| add(&s.mesh(), Coat::Metal)));
            }
            GateKind::Iris => {
                let (y, r) = d.round();
                ring(&mut frame, y, r);
                for side in [-1.0f32, 1.0] {
                    // Beside the ring, as far as the gate is wide.
                    let (a, b) = (side * 1.05 * r, side * w);
                    if w > RING * r {
                        frame.block(Vec3::new(a.min(b), -1.0, -0.3), Vec3::new(a.max(b), h, 0.3), STEEL);
                        frame.block(Vec3::new(a.min(b), h - 0.35, -0.33), Vec3::new(a.max(b), h - 0.05, 0.33), ORANGE);
                    }
                }
                // All the way round: in a tunnel all of the ring can be seen.
                for i in 0..BLADES {
                    let a = std::f32::consts::TAU * (i as f32 + 0.5) / BLADES as f32;
                    let (turn, high) = (Quat::from_rotation_z(a - std::f32::consts::FRAC_PI_2), 0.05 * r);
                    let at = Vec3::Y * y + turn * Vec3::Y * (1.21 * r - 0.5 * high);
                    lamps.extend([-1.0f32, 1.0].map(|z| Mat4::from_scale_rotation_translation(Vec3::new(0.34 * r, high, 0.05), turn, at + Vec3::Z * (z * (FRAME + 0.06)))));
                }
                stages = (0..make.steps).map(|i| add(&iris(d, i as f32 / (make.steps - 1) as f32, make.fine), Coat::Metal)).collect();
            }
        }
        let [lamp, glow] = [Coat::Plain, Coat::Glow].map(|c| add(&crate::mesh_gen::cube(), c));
        DoorMeshes { frame: add(&frame.0, Coat::Metal), parts, stages, lamps, lamp, glow }
    }
}

/// A flat ring around the round opening, thick enough for the blades in it.
fn ring(s: &mut Shape, y: f32, r: f32) {
    const N: usize = 64;
    let at = |i: usize, radius: f32, z: f32| {
        let a = std::f32::consts::TAU * i as f32 / N as f32;
        Vec3::new(radius * a.cos(), y + radius * a.sin(), z)
    };
    for i in 0..N {
        let j = i + 1;
        let out = (at(i, 1.0, 0.0) + at(j, 1.0, 0.0) - Vec3::Y * (2.0 * y)).normalize();
        for z in [-1.0f32, 1.0] {
            let n = Vec3::Z * z;
            // A joint and two bolts between the lamps.
            for (a, b, front, rgb) in [(1.0, 1.015, FRAME, LIGHT), (1.015, 1.07, FRAME, ORANGE), (1.07, 1.085, FRAME, LIGHT), (1.085, 1.32, FRAME, STEEL), (1.32, RING, FRAME - 0.12, GREY)] {
                let front = z * front;
                s.face(&[at(i, a * r, front), at(j, a * r, front), at(j, b * r, front), at(i, b * r, front)], n, rgb);
            }
            if i % (N / BLADES) == 0 {
                let turn = Quat::from_rotation_z(std::f32::consts::TAU * i as f32 / N as f32);
                let place = |x: f32, y0: f32| Vec3::new(0.0, y, z * (FRAME + 0.012)) + turn * Vec3::new(x * r, y0 * r, 0.0);
                s.face(&[place(1.085, -0.006), place(1.32, -0.006), place(1.32, 0.006), place(1.085, 0.006)], n, BLACK);
                for side in [-0.055f32, 0.055] {
                    let bolt = |size: f32, lift: f32| -> Vec<Vec3> {
                        (0..10).map(|k| place(1.2, side) + Vec3::Z * (z * lift) + (Vec2::from_angle(std::f32::consts::TAU * k as f32 / 10.0) * (size * r)).extend(0.0)).collect()
                    };
                    s.face(&bolt(0.026, 0.0), n, LIGHT);
                    s.face(&bolt(0.014, 0.004), n, BLACK);
                }
            }
            // The step at the outer edge.
            let (f, b) = (z * FRAME, z * (FRAME - 0.12));
            s.face(&[at(i, 1.32 * r, b), at(j, 1.32 * r, b), at(j, 1.32 * r, f), at(i, 1.32 * r, f)], out, LIGHT);
        }
        // Inside with a slot for the blades, and outside.
        for (a, b) in [(-FRAME, -0.33), (0.33, FRAME)] {
            s.face(&[at(i, r, a), at(j, r, a), at(j, r, b), at(i, r, b)], -out, LIGHT);
        }
        let edge = FRAME - 0.12;
        s.face(&[at(i, RING * r, -edge), at(j, RING * r, -edge), at(j, RING * r, edge), at(i, RING * r, edge)], out, STEEL);
    }
}

fn draw_door(d: &Door, m: &DoorMeshes, shut: f32, green: bool, out: &mut Vec<DynamicObject>) {
    let place = Mat4::from_rotation_translation(Quat::from_rotation_y(d.spot.heading.to_radians()), Vec3::from_array(d.spot.ground));
    let mut put = |mesh, at: Mat4, tint| out.push(DynamicObject { mesh, transform: place * at, tint });
    const PLAIN: [f32; 4] = [1.0; 4];
    put(m.frame, Mat4::IDENTITY, PLAIN);
    let (w, h, open) = (0.5 * d.width, d.height, 1.0 - shut);
    match d.kind {
        GateKind::Bars => {}
        GateKind::Slide => {
            let panel = w / PANELS as f32;
            for side in [0.0, std::f32::consts::PI] {
                for k in 0..PANELS {
                    let x = (k as f32 * panel).max(open * w);
                    // The other side is the same leaf turned about.
                    let z = 0.21 * (k as f32 - 1.0);
                    let turn = Mat4::from_rotation_y(side);
                    put(m.parts[usize::from(k == 0)], turn * Mat4::from_translation(Vec3::new(x + 0.004, 0.0, if side == 0.0 { z } else { -z })), PLAIN);
                }
            }
        }
        GateKind::Roll => {
            let bottom = open * h;
            if bottom < h - 0.3 {
                put(m.parts[1], Mat4::from_translation(Vec3::Y * bottom), PLAIN);
            }
            let mut y = bottom + BAR;
            while y < h {
                let high = (h - y).min(SLAT);
                put(m.parts[0], Mat4::from_scale_rotation_translation(Vec3::new(1.0, high / SLAT, 1.0), Quat::IDENTITY, Vec3::Y * y), PLAIN);
                y += SLAT;
            }
        }
        GateKind::Iris => {
            let last = m.stages.len() - 1;
            put(m.stages[((open * last as f32).round() as usize).min(last)], Mat4::IDENTITY, PLAIN);
        }
    }
    let tint = if green { GREEN } else { RED };
    for at in &m.lamps {
        put(m.lamp, *at, tint);
        put(m.glow, *at * Mat4::from_translation(Vec3::Y * -0.005) * Mat4::from_scale(Vec3::new(1.01, 1.01, 1.1)), tint.map(|v| 0.45 * v));
    }
}

fn platform(l: &Lift) -> Mesh {
    let mut s = Shape::default();
    let (w, d) = (0.5 * l.width, 0.5 * l.depth);
    let [rim, drop] = RIM;
    let (iw, id) = (w - rim, d - rim);
    let corners = |w: f32, d: f32, y: f32| [Vec3::new(-w, y, -d), Vec3::new(w, y, -d), Vec3::new(w, y, d), Vec3::new(-w, y, d)];
    let (top, edge, bottom) = (corners(iw, id, 0.0), corners(w, d, -drop), corners(w, d, -LIFT_THICK));
    s.face(&top, Vec3::Y, GREY);
    s.face(&bottom, Vec3::NEG_Y, DARK);
    let sides = [Vec3::NEG_Z, Vec3::X, Vec3::Z, Vec3::NEG_X];
    for (i, n) in sides.into_iter().enumerate() {
        let j = (i + 1) % 4;
        s.face(&[top[i], top[j], edge[j], edge[i]], (n * drop + Vec3::Y * rim).normalize(), ORANGE);
        s.face(&[edge[i], edge[j], bottom[j], bottom[i]], n, STEEL);
        let long = edge[j] - edge[i];
        s.hazard(edge[i] - Vec3::Y * 0.02, long, Vec3::NEG_Y * 0.3, n);
        // A border of stripes on the top as well.
        let inward = -n;
        let along = (top[j] - top[i]).normalize();
        s.hazard(top[i] + along * 0.45, top[j] - top[i] - along * 0.9, inward * 0.45, Vec3::Y);
    }
    // Ribs across the way for grip.
    let n = ((2.0 * id - 1.6) / 0.8).max(0.0) as usize;
    for i in 0..n {
        let z = -id + 0.9 + 0.8 * i as f32;
        s.face(&[Vec3::new(-iw + 0.8, 0.006, z), Vec3::new(iw - 0.8, 0.006, z), Vec3::new(iw - 0.8, 0.006, z + 0.12), Vec3::new(-iw + 0.8, 0.006, z + 0.12)], Vec3::Y, LIGHT);
    }
    s.0
}

fn draw_lift(l: &Lift, channel: Option<u8>, mesh: DynamicMeshId, m: &Meshes, share: f32, called: bool, out: &mut Vec<DynamicObject>) {
    let turn = Quat::from_rotation_y(l.spot.heading.to_radians());
    let (home, way) = (Vec3::from_array(l.spot.ground), Vec3::from_array(l.way));
    let top = home + way * share + Vec3::Y * LIP;
    out.push(DynamicObject { mesh, transform: Mat4::from_rotation_translation(turn, top), tint: [1.0; 4] });
    let (w, d) = (0.5 * l.width, 0.5 * l.depth);
    let mut bar = |mesh, size: Vec3, turn: Quat, at: Vec3, tint| out.push(DynamicObject { mesh, transform: Mat4::from_scale_rotation_translation(size, turn, at), tint });
    let steel = [0.62, 0.64, 0.68, 1.0];
    let lowest = home.y + way.y.min(0.0);
    let under = top.y - LIFT_THICK;
    if way.y.abs() > 0.6 * way.length() {
        // Pistons in two steps, from the lower end of the way.
        let high = under - lowest;
        for (x, z) in [(-0.7, -0.7), (0.7, -0.7), (-0.7, 0.7), (0.7, 0.7)] {
            let foot = turn * Vec3::new(x * w, 0.0, z * d);
            let at = Vec3::new(top.x + foot.x, lowest, top.z + foot.z);
            if high > 0.02 {
                bar(m.cube, Vec3::new(0.34, high, 0.34), turn, at, steel);
                bar(m.cube, Vec3::new(0.6, 0.55 * high, 0.6), turn, at, [0.30, 0.32, 0.35, 1.0]);
            }
        }
    } else {
        // Rails under the way.
        let length = way.length();
        let along = Quat::from_rotation_arc(Vec3::Z, way / length);
        for side in [-0.55, 0.55] {
            let across = along * Vec3::X;
            let reach = 0.5 * (l.width * across.dot(turn * Vec3::X).abs() + l.depth * across.dot(turn * Vec3::Z).abs());
            let middle = home + way * 0.5 + across * (side * reach) - Vec3::Y * (LIFT_THICK - LIP + 0.3);
            bar(m.cube, Vec3::new(0.35, 0.3, length + 2.0 * d.min(w)), along, middle, [0.30, 0.32, 0.35, 1.0]);
        }
    }
    let lit = match channel {
        Some(c) => channel_tint(c, called),
        None if called => GREEN,
        None => RED,
    };
    for (x, z) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let at = top + turn * Vec3::new(x * (w - 0.62), 0.0, z * (d - 0.62));
        bar(m.cube, Vec3::new(0.34, 0.03, 0.34), turn, at, lit);
        bar(m.lamp, Vec3::new(0.34, 0.035, 0.34), turn, at, [0.35 * lit[0], 0.35 * lit[1], 0.35 * lit[2], 1.0]);
    }
}

/// The area of a switch that looks at cars, as corners and arrows on the ground.
pub fn draw_switch(cube: DynamicMeshId, o: &Object, on: bool, out: &mut Vec<DynamicObject>) {
    let Object::Switch { spot, width, depth, channel, rule } = o else { return };
    if !rule.uses_area() {
        return;
    }
    let tint = channel_tint(*channel, on);
    let turn = Quat::from_rotation_y(spot.heading.to_radians());
    let ground = Vec3::from_array(spot.ground);
    let mut flat = |x: f32, z: f32, size: [f32; 2]| {
        out.push(DynamicObject { mesh: cube, transform: Mat4::from_scale_rotation_translation(Vec3::new(size[0], 0.05, size[1]), turn, ground + turn * Vec3::new(x, 0.0, z)), tint });
    };
    let (w, d) = (0.5 * width, 0.5 * depth);
    let long = (0.3 * w.min(d)).clamp(0.4, 2.0);
    for (x, z) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        flat(x * (w - 0.5 * long), z * d, [long, 0.22]);
        flat(x * w, z * (d - 0.5 * long), [0.22, long]);
    }
    let n = (width / 4.0).round().clamp(1.0, 12.0);
    for i in 0..n as u32 {
        flat((i as f32 + 0.5) * width / n - w, 0.0, [0.3, (0.35 * depth).min(2.0)]);
    }
}

/// A jump plate: arrows that point where it throws, or along the heading if that is straight up.
pub fn draw_jump(cube: DynamicMeshId, o: &Object, out: &mut Vec<DynamicObject>) {
    let Object::Jump { spot, width, depth, push } = o else { return };
    let turn = Quat::from_rotation_y(spot.heading.to_radians());
    let ground = Vec3::from_array(spot.ground);
    let mut flat = |at: Vec3, own: Quat, size: Vec3, tint| {
        out.push(DynamicObject { mesh: cube, transform: Mat4::from_scale_rotation_translation(size, turn * own, ground + turn * at), tint });
    };
    let (w, d) = (0.5 * width, 0.5 * depth);
    flat(Vec3::ZERO, Quat::IDENTITY, Vec3::new(*width, 0.05, *depth), [0.05, 0.055, 0.065, 1.0]);
    for side in [-1.0, 1.0] {
        flat(Vec3::new(side * (w - 0.12), 0.0, 0.0), Quat::IDENTITY, Vec3::new(0.24, 0.08, *depth), [ORANGE[0], ORANGE[1], ORANGE[2], 1.0]);
        flat(Vec3::new(0.0, 0.0, side * (d - 0.12)), Quat::IDENTITY, Vec3::new(*width, 0.08, 0.24), [ORANGE[0], ORANGE[1], ORANGE[2], 1.0]);
    }
    let level = Vec2::new(push[0], push[2]);
    let aim = if level.length() > 0.5 { Quat::from_rotation_y(level.x.atan2(level.y)) } else { Quat::IDENTITY };
    let size = 0.55 * w.min(d);
    for i in -1..=1 {
        for side in [-1.0f32, 1.0] {
            let bar = Quat::from_rotation_y(side * std::f32::consts::FRAC_PI_4);
            let at = aim * Vec3::new(-side * 0.35 * size, 0.0, 0.55 * size * i as f32);
            flat(at, aim * bar, Vec3::new(0.22 * size, 0.09, size), [0.15, 0.85, 1.0, 1.0]);
        }
    }
}

/// 64 gates, each of another size: `w`, `h` and by how much less each is, free-standing for `None`.
#[cfg(test)]
pub(super) fn crowd(kinds: &[&str], forms: &[Option<&str>], w: f32, h: f32, by: f32) -> String {
    (0..64).map(|i| {
        let tail = forms[i % forms.len()].map_or(String::new(), |f| format!(" in {f} 0 0"));
        let (kind, less) = (kinds[i / forms.len() % kinds.len()], by * i as f32);
        format!("gate {} 9.4 {} 0 {} {} 1 {kind}{tail}\n", 60 * (i % 8), 60 * (i / 8), w - less, h - less)
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn course(text: &str) -> Course {
        Course::parse(&format!("opentmf-mode 2\n{text}")).unwrap()
    }

    /// A shut gate stands in the way of a shot, an open one does not; nor does one beside it or behind the wall.
    #[test]
    fn gates_and_lifts_hide_what_is_behind_them() {
        let c = course("gate 0 0 50 0 16 8 1 slide\ngate 100 0 50 90 16 8 1 roll\nlift 200 0 50 0 12 12 0 10 0 5 on 1");
        let mut m = Machines::new(&c, true, true);
        let sees = |m: &Machines, from: [f32; 3], to: [f32; 3]| !m.hide(0, from.into(), to.into());
        for (shut, open) in [([1.0, 1.0, 0.0], false), ([0.0, 0.0, 1.0], true), ([0.5, 0.5, 0.5], true)] {
            m.trail = Trail::new(1);
            m.trail.note(0, 0, shut.to_vec());
            assert_eq!(sees(&m, [0.0, 1.5, 0.0], [0.0, 3.0, 100.0]), open, "slide {shut:?}");
            assert_eq!(sees(&m, [60.0, 1.0, 50.0], [140.0, 1.5, 50.0]), open, "roll {shut:?}");
            assert!(sees(&m, [0.0, 1.5, 0.0], [0.0, 3.0, 49.0]) && sees(&m, [0.0, 1.5, 0.0], [0.0, 30.0, 100.0]));
            assert!(sees(&m, [20.0, 1.5, 0.0], [20.0, 3.0, 100.0]), "beside it");
        }
        assert!(sees(&m, [200.0, 1.5, 0.0], [200.0, 1.5, 100.0]), "under the lift");
        assert!(!sees(&m, [200.0, 1.5, 50.0], [200.0, 20.0, 51.0]), "up through it");
    }

    /// What the gates take in the end.
    fn weigh(text: &str, room: usize) -> (Vec<Make>, usize) {
        let m = Machines::new(&course(text), true, true);
        let (makes, mut sum) = (plan(&m.doors, room), 0);
        for (i, d) in m.doors.iter().enumerate() {
            let Some(d) = d.as_ref().filter(|d| !m.doors[..i].iter().flatten().any(|o| alike(o, d))) else { continue };
            let mut add = |m: &Mesh, _: Coat| {
                sum += bytes(m);
                DynamicMeshId(0)
            };
            match d.fit {
                Some(f) => drop(Fitted::new(d, f.form, makes[i], &mut add)),
                None => drop(DoorMeshes::new(d, makes[i], &mut add)),
            }
        }
        (makes, sum)
    }

    const FORMS: [Option<&str>; 4] = [None, Some("square"), Some("arch"), Some("round")];

    /// The worst a track can bring stays within the room, and no gate loses more than its plates.
    fn all_fit(name: &str, text: &str) {
        let (makes, sum) = weigh(text, GATE_BYTES);
        let least = makes.iter().map(|m| m.steps).min().unwrap();
        println!("{name}: {} MB, {} fine, at least {least} steps", sum >> 20, makes.iter().filter(|m| m.fine).count());
        assert!(sum <= GATE_BYTES && least >= FEW, "{name}: {sum} bytes, {least} steps");
    }

    // Several, so that they run at the same time.
    #[test]
    fn any_sliding_gates_fit_into_the_memory() {
        FORMS.iter().for_each(|f| all_fit(&format!("slide {f:?}"), &crowd(&["slide"], &[*f], 48.0, 48.0, 0.05)));
    }

    #[test]
    fn any_rolling_gates_fit_into_the_memory() {
        FORMS.iter().for_each(|f| all_fit(&format!("roll {f:?}"), &crowd(&["roll"], &[*f], 48.0, 48.0, 0.05)));
    }

    #[test]
    fn any_round_gates_fit_into_the_memory() {
        FORMS.iter().for_each(|f| all_fit(&format!("iris {f:?}"), &crowd(&["iris"], &[*f], 48.0, 48.0, 0.05)));
    }

    #[test]
    fn any_small_and_high_gates_fit_into_the_memory() {
        all_fit("small", &crowd(&["slide", "roll", "iris"], &FORMS[1..], 16.0, 8.0, 0.02));
        all_fit("high", &crowd(&["roll"], &FORMS[1..2], 3.6, 48.0, 0.009));
    }

    #[test]
    fn any_gates_fit_into_the_memory() {
        let all = crowd(&["slide", "roll", "iris"], &FORMS, 48.0, 48.0, 0.05);
        all_fit("all", &all);
        // Next to no room: plain, and still there. The first of four is free-standing, with a few meshes that only move.
        let (makes, _) = weigh(&all, 0);
        assert!(makes.iter().enumerate().all(|(i, m)| m.steps == 2 && (i % 4 == 0 || !m.fine)), "{makes:?}");
    }

    /// Eight different gates of 16 x 8 m, and any number of equal ones, are as fine as one alone.
    #[test]
    fn usual_gates_are_as_fine_as_ever() {
        let text = |n: usize, by: f32| crowd(&["roll", "slide", "iris"], &[Some("square"), None], 16.0, 8.0, by).lines().take(n).fold(String::new(), |t, l| t + l + "\n");
        for (n, by) in [(64, 0.0), (8, 0.05)] {
            let makes = plan(&Machines::new(&course(&text(n, by)), true, true).doors, GATE_BYTES);
            assert!(makes.iter().all(|m| *m == Make { steps: STAGES, fine: true }), "{n}: {makes:?}");
        }
    }

    #[test]
    fn what_stops_a_car_is_never_unseen() {
        for steps in [2, 7, 20, STAGES] {
            assert!((step(0.0, steps), step(1.0, steps)) == (0, steps) && step(0.01, steps) == 1);
        }
        assert!((0..=100).all(|i| step(i as f32 / 100.0, STAGES) == (i as f32 / 100.0 * STAGES as f32).round() as usize), "as before with all steps");
    }

    fn inside(m: &Mesh, x: f32, y: f32) -> bool {
        m.indices.chunks_exact(3).any(|t| {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from_array(m.vertices[t[i] as usize].position).truncate());
            let p = Vec2::new(x, y);
            let s = [(b - a).perp_dot(p - a), (c - b).perp_dot(p - b), (a - c).perp_dot(p - c)];
            (s.iter().all(|v| *v >= -1e-5) || s.iter().all(|v| *v <= 1e-5)) && (b - a).perp_dot(c - a).abs() > 1e-6
        })
    }

    /// The blades one sees are where the blades that stop a car are.
    #[test]
    fn the_iris_looks_as_it_stops() {
        let c = course("gate 0 0 0 0 16 8 1 iris");
        let d = Door::of(c.objects.get(0).unwrap()).unwrap();
        let (middle, r) = d.round();
        for shut in [1.0, 0.7, 0.4, 0.1, 0.0] {
            let area = [Vec2::new(-r, -r), Vec2::new(r, -r), Vec2::new(r, r), Vec2::new(-r, r)];
            let mesh = gate_look::blades(middle, r, 1.0 - shut, &area, true);
            let mut parts = Vec::new();
            d.parts(shut, &mut parts);
            let hit = |x: f32, y: f32| parts.iter().any(|b| {
                let (d, up) = (Vec3::new(x, y, 0.0) - Vec3::from_array(b.center), Vec3::from_array(b.up));
                d.dot(up).abs() <= b.half[1] && d.dot(up.cross(Vec3::Z)).abs() <= b.half[0]
            });
            let mut wrong = 0;
            for (x, y) in (-30..=30).flat_map(|x| (-30..=30).map(move |y| (x as f32 / 30.0 * r, y as f32 / 30.0 * r))) {
                if x.hypot(y) < 0.98 * r {
                    wrong += u32::from(inside(&mesh, x, middle + y) != hit(x, middle + y));
                }
            }
            assert!(wrong < 40, "shut {shut}: {wrong} of 2900 points differ");
        }
    }

    #[test]
    fn a_picture_lies_between_the_ticks_of_its_car() {
        let t = Trail::new(1);
        (0..100).for_each(|n| t.note(0, n, vec![n as f32]));
        assert_eq!(t.between(0, [97, 98], 0.25), Some(vec![97.25]));
        assert_eq!(t.between(0, [98, 200], 1.0), Some(vec![99.0]), "the newest there is");
        assert_eq!((t.between(0, [0, 0], 0.0), t.between(1, [0, 0], 0.0)), (Some(vec![36.0]), None));
        assert_eq!(Trail::new(1).between(0, [0, 1], 0.5), None);
    }

    /// A replay has nothing but what the rules said, and shows the machines where they were.
    #[test]
    fn a_replay_finds_the_machines_where_they_were() {
        use tmf_modes::{Game, Outcome, PlayerTick};
        let c = course("gate 0 0 50 0 12 6 1 slide\nswitch 0 0 0 0 10 10 1 all hold beat 1.5 1\nlift 0 0 90 0 12 12 0 8 0 6 beat 2 1.7\ngate 0 0 70 0 12 6 1");
        let mut game = Game::new(1, 1).with_machines(&c.objects, true);
        let mut shop = Shop::new(&c.objects, true);
        let mut due: VecDeque<Outcome> = vec![Outcome::default(); tmf_modes::lockstep::DELAY as usize].into();
        let mut run = Run::default();
        let mut real = Vec::new();
        for slot in 0..1500 {
            let mut out = Outcome::default();
            game.tick(&[Some(PlayerTick::default())], &mut out);
            due.push_back(out);
            due.pop_front().unwrap().effects.iter().for_each(|(_, e)| shop.start(e));
            shop.step();
            real.push(pose(&shop));
            let v = game.view();
            if run.views.last().is_none_or(|(_, last)| *last != v) {
                run.views.push((slot, v));
            }
        }
        assert!(run.views.len() < 40, "only what changes is written");
        let mut m = Machines::new(&c, true, true);
        for slot in [3, 4, 5, 700, 701, 1499, 300, 301] {
            m.replay(&c, &run, 0, slot);
            assert_eq!(m.record.as_ref().unwrap().last[1], real[slot as usize], "slot {slot}");
        }
        m.replay(&c, &run, 0, 302);
        assert_eq!(m.pose(0, 0.0), real[301]);
        assert!(real.iter().any(|p| (0.2..0.8).contains(&p[0])) && real.iter().any(|p| (0.2..0.8).contains(&p[2])));
    }
}
