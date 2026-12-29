//! Cubes that cars push over a level field; on a plate one counts as a car.
//!
//! The rules move them and say so only now and then ([`Cubes`]). Beside every simulation the same steps are computed with
//! its own car alone ([`Mirror`]), so that a cube gives way in the tick it is touched; what the rules say then either was
//! already so there, or counts. Places and speeds are whole steps, so both have the same bits.
//!
//! A cube goes through the portals of the track and through those the players placed ([`Placed`]): the ones that whoever
//! pushed it last may use. The rules decide that too; a simulation that has not heard of a portal yet, or no longer of one
//! that was moved, is put right by the next news.
//!
//! On the network a cube is two lifts with numbers no lift of the track has: one for each side of its field.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use tmf_scene::CarMotion;

use crate::machines::{Glide, Part};
use crate::math::{self, V3};
use crate::objects::{MAX_CUBES, MAX_LIFTS, Object, Objects, Spot};
use crate::passage;
use crate::portals::{self, Board, Gate};
use crate::race::Race;
use crate::{Effect, Outcome, TICK_S};

/// Of a metre.
const STEPS: f32 = 10_000.0;
/// Steps per tick in 1 m/s.
const PACE: f32 = STEPS * TICK_S;
/// What the ground takes away in a tick: 5 m/s².
const DRAG: f32 = 5.0 * TICK_S * PACE;
const TOP: f32 = 60.0 * PACE;
/// Of the speed at which a car runs into a cube so much goes over to it.
const GIVEN: f32 = 0.7;
/// How fast a car comes out of a cube, for each metre it is in it (1/s).
const BACK: f32 = 5.0;
/// A car from above: half its width and half its length (m).
const CAR: [f32; 2] = [0.95, 2.0];
/// Out of a portal it comes with at least this speed, so that it does not stay in the opening (m/s).
const OUT: f32 = 3.0;
/// It goes into a portal this far before the surface: fields rarely end exactly at the wall.
const BEFORE: f32 = 0.6;
/// So deep in a cube a surface may be that it stands at (m).
const FRONT: f32 = 0.2;
/// Between two fields on the network, more than the longest side.
const SPAN: i32 = 2_200_000;
/// Ticks between two news of a cube that moves, and of all.
const NEWS: u64 = 10;
const ALL_NEWS: u64 = 100;
/// Ticks a simulation remembers.
const KEPT: usize = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// Number of the field.
    pub field: u8,
    /// From the middle of the field, across its heading and along it.
    pub at: [i32; 2],
    /// Per tick.
    pub speed: [i32; 2],
}

impl State {
    fn near(&self, o: &State) -> bool {
        self.field == o.field && (0..2).all(|i| (self.at[i] - o.at[i]).abs() <= 300 && (self.speed[i] - o.speed[i]).abs() <= 60)
    }
}

/// The portals of the players, kept by somebody else.
pub type Placed = Arc<Mutex<Board>>;

/// The pairs for a cube that `driver` pushed last.
fn ways(placed: Option<&Placed>, driver: Option<usize>) -> Vec<[Gate; 2]> {
    let Some(b) = placed.map(|p| p.lock().unwrap_or_else(|e| e.into_inner())) else { return Vec::new() };
    // The yard has those of the track, and beside them there are no others.
    if !b.fixed().is_empty() {
        return Vec::new();
    }
    // Nobody has the last number: what is left are pairs for everybody.
    b.pairs_for(driver.and_then(|d| u8::try_from(d).ok()).unwrap_or(u8::MAX)).collect()
}

/// The fields of a track and what stands on them at the start.
#[derive(Clone, Debug, Default)]
pub struct Yard {
    fields: Vec<(Spot, [f32; 2])>,
    sizes: Vec<f32>,
    home: Vec<State>,
    doors: Vec<[Gate; 2]>,
}

struct Touch {
    /// On the field, from the car to the cube.
    normal: [f32; 2],
    depth: f32,
    /// m/s.
    closing: f32,
}

impl Yard {
    /// `None` without a cube.
    pub fn new(objects: &Objects) -> Option<Yard> {
        let mut y = Yard { doors: portals::parse(objects.portals()).unwrap_or_default(), ..Yard::default() };
        for o in objects.iter() {
            let Object::Cube { spot, width, depth, size, there } = *o else { continue };
            if there {
                y.sizes.push(size);
                y.home.push(State { field: y.fields.len() as u8, ..State::default() });
            }
            y.fields.push((spot, [0.5 * width, 0.5 * depth]));
        }
        (!y.home.is_empty()).then_some(y)
    }

    pub fn home(&self) -> &[State] {
        &self.home
    }

    pub fn size(&self, cube: usize) -> f32 {
        self.sizes[cube]
    }

    /// How far its middle can go to either side.
    fn room(&self, field: u8, size: f32) -> [f32; 2] {
        self.fields[usize::from(field)].1.map(|h| (h - 0.5 * size).max(0.0))
    }

    /// The middle of its foot.
    pub fn foot(&self, s: &State) -> V3 {
        self.place(s.field, s.at.map(|v| v as f32 / STEPS))
    }

    /// Degrees, as [`Spot::heading`].
    pub fn heading(&self, s: &State) -> f32 {
        self.fields[usize::from(s.field)].0.heading
    }

    fn place(&self, field: u8, at: [f32; 2]) -> V3 {
        let spot = &self.fields[usize::from(field)].0;
        math::add(spot.ground, self.world(field, at))
    }

    /// A direction on the field, in the world.
    fn world(&self, field: u8, [x, z]: [f32; 2]) -> V3 {
        let f = self.fields[usize::from(field)].0.forward();
        [f[2] * x + f[0] * z, 0.0, f[2] * z - f[0] * x]
    }

    fn on_field(&self, field: u8, v: V3) -> [f32; 2] {
        let f = self.fields[usize::from(field)].0.forward();
        [v[0] * f[2] - v[2] * f[0], v[0] * f[0] + v[2] * f[2]]
    }

    /// The box that stops a car which gets too deep into a cube, because that cannot give way. Smaller than the cube, so
    /// that one that moves with the car is not in its way.
    pub fn part(&self, cube: usize, s: &State) -> Part {
        let (size, spot) = (self.sizes[cube], self.fields[usize::from(s.field)].0);
        let side = 0.5 * size - 0.5;
        Part { center: math::add(self.foot(s), [0.0, 0.5 * size, 0.0]), up: [0.0, 1.0, 0.0], forward: spot.forward(), half: [side, 0.5 * size, side] }
    }

    fn touch(&self, cube: usize, s: &State, car: &CarMotion) -> Option<Touch> {
        let size = self.sizes[cube];
        let from = math::sub(car.position, self.foot(s));
        if !(-1.0..size).contains(&from[1]) {
            return None;
        }
        let way = self.on_field(s.field, from).map(|v| -v);
        let nose = self.on_field(s.field, math::forward(car.rotation));
        let l = (nose[0] * nose[0] + nose[1] * nose[1]).sqrt();
        // One that stands on its nose is as good as round.
        let nose = if l > 0.1 { nose.map(|v| v / l) } else { [0.0, 1.0] };
        let side = [nose[1], -nose[0]];
        let dot = |a: [f32; 2], b: [f32; 2]| a[0] * b[0] + a[1] * b[1];
        let mut least: Option<(f32, [f32; 2])> = None;
        for axis in [[1.0, 0.0], [0.0, 1.0], nose, side] {
            let apart = dot(way, axis);
            let reach = 0.5 * size * (axis[0].abs() + axis[1].abs()) + CAR[0] * dot(side, axis).abs() + CAR[1] * dot(nose, axis).abs();
            let depth = reach - apart.abs();
            // Written so that a car without a place touches nothing.
            if !(depth > 0.0) {
                return None;
            }
            if least.is_none_or(|(d, _)| depth < d) {
                least = Some((depth, if apart < 0.0 { axis.map(|v| -v) } else { axis }));
            }
        }
        let (depth, normal) = least?;
        let speed = self.on_field(s.field, car.velocity);
        let closing = dot(speed, normal) - dot(s.speed.map(|v| v as f32 / PACE), normal);
        Some(Touch { normal, depth, closing })
    }

    /// One tick. `pushed`: which car pushed which cube, and how hard. Any order of the cars gives the same. `ways`: the
    /// portals of players for a cube, asked with the car that pushes it hardest now.
    pub fn step(&self, cubes: &mut [State], cars: &[Option<CarMotion>], ways: impl Fn(usize, Option<usize>) -> Vec<[Gate; 2]>, mut pushed: impl FnMut(usize, usize, f32)) {
        for (i, s) in cubes.iter_mut().enumerate() {
            let mut all: Vec<[f32; 4]> = Vec::new();
            let mut hardest: Option<(f32, usize)> = None;
            for (k, car) in cars.iter().enumerate() {
                let Some(t) = car.as_ref().and_then(|c| self.touch(i, s, c)) else { continue };
                let gives = GIVEN * t.closing.max(0.0) * PACE;
                let push = t.closing.max(0.0) + t.depth;
                if hardest.is_none_or(|(p, _)| push > p) {
                    hardest = Some((push, k));
                }
                pushed(i, k, push);
                let out = t.depth.min(0.5) * STEPS;
                all.push([t.normal[0] * gives, t.normal[1] * gives, t.normal[0] * out, t.normal[1] * out]);
            }
            all.sort_by(|a, b| a.iter().zip(b).map(|(a, b)| a.total_cmp(b)).find(|o| o.is_ne()).unwrap_or(std::cmp::Ordering::Equal));
            let sum = all.iter().fold([0.0f32; 4], |s, t| std::array::from_fn(|i| s[i] + t[i]));
            let mut v = [s.speed[0] as f32 + sum[0], s.speed[1] as f32 + sum[1]];
            let l = (v[0] * v[0] + v[1] * v[1]).sqrt();
            let left = (l - DRAG).clamp(0.0, TOP);
            v = if left > 0.0 { v.map(|v| v * (left / l)) } else { [0.0; 2] };
            s.speed = v.map(|v| v.round() as i32);
            let to = [0, 1].map(|a| s.at[a] + s.speed[a] + sum[2 + a].round() as i32);
            if to != s.at
                && let Some(out) = self.leaves(i, s, to, &ways(i, hardest.map(|h| h.1)))
            {
                *s = out;
                continue;
            }
            let room = self.room(s.field, self.sizes[i]);
            for a in 0..2 {
                let end = (room[a] * STEPS) as i32;
                s.at[a] = to[a].clamp(-end, end);
                if s.at[a] != to[a] {
                    s.speed[a] = 0;
                }
            }
        }
        for b in 1..cubes.len() {
            for a in 0..b {
                self.part_two(cubes, a, b);
            }
        }
    }

    /// Two cubes on one field move on together and never stand in each other.
    fn part_two(&self, cubes: &mut [State], a: usize, b: usize) {
        if cubes[a].field != cubes[b].field {
            return;
        }
        let reach = (0.5 * (self.sizes[a] + self.sizes[b]) * STEPS) as i32;
        let apart = [0, 1].map(|i| cubes[b].at[i] - cubes[a].at[i]);
        let depth = apart.map(|d| reach - d.abs());
        if depth[0] <= 0 || depth[1] <= 0 {
            return;
        }
        let i = usize::from(depth[1] < depth[0]);
        let side = if apart[i] < 0 { -1 } else { 1 };
        let mean = (cubes[a].speed[i] + cubes[b].speed[i]) / 2;
        let end = |c: &State, k: usize| (self.room(c.field, self.sizes[k])[i] * STEPS) as i32;
        let (ea, eb) = (end(&cubes[a], a), end(&cubes[b], b));
        cubes[a].at[i] = (cubes[a].at[i] - side * (depth[i] / 2 + 1)).clamp(-ea, ea);
        cubes[b].at[i] = (cubes[a].at[i] + side * reach).clamp(-eb, eb);
        cubes[a].at[i] = (cubes[b].at[i] - side * reach).clamp(-ea, ea);
        (cubes[a].speed[i], cubes[b].speed[i]) = (mean, mean);
    }

    /// Whether the cube on this field, seen along the way through, is no larger than the opening.
    fn fits(&self, cube: usize, field: u8, g: &Gate) -> bool {
        let axes = [self.world(field, [1.0, 0.0]), [0.0, 1.0, 0.0], self.world(field, [0.0, 1.0])];
        let reach = |along: V3| 0.5 * self.sizes[cube] * axes.iter().map(|a| math::dot(*a, along).abs()).sum::<f32>();
        reach(g.right()) <= portals::HALF[0] && reach(g.up) <= portals::HALF[1]
    }

    /// Through a portal onto the field that begins behind it, at once and as a whole: it never stands in an opening. A way
    /// out without a field is as good as a wall, and so is a portal of a player (`placed`) it does not fit through.
    fn leaves(&self, cube: usize, s: &State, to: [i32; 2], placed: &[[Gate; 2]]) -> Option<State> {
        let way = [0, 1].map(|a| (to[a] - s.at[a]) as f32 / STEPS);
        let l = (way[0] * way[0] + way[1] * way[1]).sqrt();
        if self.doors.is_empty() && placed.is_empty() || l <= 0.0 {
            return None;
        }
        let half = 0.5 * self.sizes[cube];
        // Begins in the front of the cube: a portal can open right behind one that stands at the wall.
        let along = |far: f32| math::add(math::add(self.foot(s), self.world(s.field, way.map(|w| w / l * far))), [0.0, half, 0.0]);
        let step = self.world(s.field, way);
        let pass = |pairs: &[[Gate; 2]]| passage::pass(pairs, along(half - FRONT), math::add(along(half + BEFORE), step), math::scale(step, 1.0 / TICK_S));
        let own = placed.iter().filter_map(|pair| {
            let out = pass(std::slice::from_ref(pair))?;
            let [a, b] = pair;
            let (enter, leave) = if math::distance(out.at, a.center) < math::distance(out.at, b.center) { (b, a) } else { (a, b) };
            self.fits(cube, s.field, enter).then_some((out, Some(leave)))
        });
        let (out, leave) = pass(&self.doors).map(|o| (o, None)).into_iter().chain(own).min_by(|(a, _), (b, _)| a.share.total_cmp(&b.share))?;
        let level = [out.velocity[0], 0.0, out.velocity[2]];
        let speed = math::length(out.velocity);
        let l = math::length(level);
        // Up out of a floor or down out of a ceiling it cannot slide.
        if l < 0.5 * speed || l <= 0.0 {
            return None;
        }
        let ahead = math::scale(level, 1.0 / l);
        let middle = math::add(out.at, math::scale(ahead, half + 0.2));
        let field = (0..self.fields.len()).find(|f| {
            let (p, h) = (self.fields[*f].0.local(middle), self.fields[*f].1);
            p[0].abs() < h[0] + 1.0 && p[2].abs() < h[1] + 1.0 && (-1.0..2.0 * portals::HALF[1]).contains(&p[1])
        })?;
        let p = self.fields[field].0.local(middle);
        let field = field as u8;
        if leave.is_some_and(|g| !self.fits(cube, field, g)) {
            return None;
        }
        let room = self.room(field, self.sizes[cube]);
        let v = self.on_field(field, math::scale(ahead, l.clamp(OUT, TOP / PACE) * PACE));
        Some(State { field, at: [0, 1].map(|a| (p[2 * a].clamp(-room[a], room[a]) * STEPS) as i32), speed: v.map(|v| v.round() as i32) })
    }

    /// What a car is slowed to that pushes: no faster towards a cube than the cube gets away.
    fn held(&self, before: &[State], after: &[State], car: &CarMotion) -> Option<V3> {
        let mut velocity = car.velocity;
        for (i, (b, a)) in before.iter().zip(after).enumerate() {
            let Some(t) = self.touch(i, b, car) else { continue };
            // Through a portal it is out of the way.
            let v = if a.field == b.field { a.speed.map(|v| v as f32 / PACE) } else { continue };
            let own = self.on_field(b.field, velocity);
            // One that is stuck does not let the car creep into it.
            let back = (BACK * (t.depth - 0.05)).max(0.0);
            let over = (own[0] - v[0]) * t.normal[0] + (own[1] - v[1]) * t.normal[1] + back;
            if over > 0.0 {
                velocity = math::sub(velocity, self.world(b.field, t.normal.map(|n| n * over)));
            }
        }
        (velocity != car.velocity).then_some(velocity)
    }
}

fn lines(cube: usize) -> [u8; 2] {
    let last = MAX_LIFTS - 1 - 2 * cube;
    [last as u8, last as u8 - 1]
}

fn news(cube: usize, s: &State) -> [Effect; 2] {
    let lifts = lines(cube);
    [0, 1].map(|a| Effect::Lift { lift: lifts[a], far: false, from: Some(Glide { at: s.at[a] + i32::from(s.field) * SPAN, speed: s.speed[a] }) })
}

/// Whose a cube is: whoever pushed it last. That one alone brings it back.
#[derive(Clone, Copy, Debug, Default)]
struct Owned {
    by: Option<usize>,
    /// Where it stood when its owner drove through a checkpoint.
    kept: Option<State>,
}

/// The rules' side.
#[derive(Clone, Debug)]
pub struct Cubes {
    yard: Yard,
    now: Vec<State>,
    owned: Vec<Owned>,
    /// Something happened that the simulations may not have.
    news: Vec<bool>,
    /// The same, and it cannot wait.
    leapt: Vec<bool>,
    /// Whose simulation knows them.
    told: Vec<bool>,
    placed: Option<Placed>,
}

impl Cubes {
    pub fn new(objects: &Objects) -> Option<Cubes> {
        let yard = Yard::new(objects)?;
        let n = yard.home.len();
        Some(Cubes { now: yard.home.clone(), yard, owned: vec![Owned::default(); n], news: vec![false; n], leapt: vec![false; n], told: Vec::new(), placed: None })
    }

    /// The seats of the race are the owners of the portals.
    pub fn set_portals(&mut self, placed: &Placed) {
        self.placed = Some(placed.clone());
    }

    pub fn reset(&mut self) {
        self.now.clone_from(&self.yard.home);
        self.owned.fill(Owned::default());
        self.news.fill(false);
        self.leapt.fill(false);
        self.told.clear();
    }

    /// Player `k` starts again: their cubes stand where they did at the start.
    pub fn restart(&mut self, k: usize) {
        self.bring_back(k, true);
        if let Some(t) = self.told.get_mut(k) {
            *t = false;
        }
    }

    fn bring_back(&mut self, k: usize, anew: bool) {
        for (i, o) in self.owned.iter_mut().enumerate().filter(|(_, o)| o.by == Some(k)) {
            let to = o.kept.filter(|_| !anew).unwrap_or(self.yard.home[i]);
            self.leapt[i] |= self.now[i] != to;
            self.now[i] = to;
            if anew {
                *o = Owned::default();
            }
        }
    }

    pub fn now(&self) -> &[State] {
        &self.now
    }

    /// Answers with the middles of their feet. `tells`: also tells the simulations.
    pub fn tick(&mut self, race: &Race, tells: bool, out: &mut Outcome) -> Vec<V3> {
        for (k, s) in race.seats.iter().enumerate() {
            if s.now.is_some() && s.respawned {
                self.bring_back(k, false);
            }
        }
        let cars: Vec<_> = race.seats.iter().map(|s| s.now.filter(|_| s.racing()).map(|p| p.motion)).collect();
        let mut hardest: Vec<Option<(f32, usize)>> = vec![None; self.now.len()];
        let before = self.now.clone();
        let (placed, owned) = (self.placed.as_ref(), &self.owned);
        let portals = |i: usize, k: Option<usize>| ways(placed, k.or(owned[i].by));
        self.yard.step(&mut self.now, &cars, portals, |i, k, push| {
            if hardest[i].is_none_or(|(p, _)| push > p) {
                hardest[i] = Some((push, k));
            }
        });
        for (i, h) in hardest.iter().enumerate() {
            if let Some((_, k)) = h {
                if self.owned[i].by != Some(*k) {
                    self.owned[i] = Owned { by: Some(*k), kept: None };
                }
                self.news[i] = true;
            }
            self.news[i] |= before[i].speed != [0; 2];
            self.leapt[i] |= before[i].field != self.now[i].field || before[i].speed != [0; 2] && self.now[i].speed == [0; 2];
        }
        for (k, _) in race.seats.iter().enumerate().filter(|(_, s)| s.now.is_some() && s.passed) {
            for (o, now) in self.owned.iter_mut().zip(&self.now).filter(|(o, _)| o.by == Some(k)) {
                o.kept = Some(State { speed: [0; 2], ..*now });
            }
        }
        if tells {
            self.tell(race, out);
        }
        self.now.iter().map(|s| self.yard.foot(s)).collect()
    }

    fn tell(&mut self, race: &Race, out: &mut Outcome) {
        self.told.resize(race.seats.len(), false);
        let due: Vec<bool> = (0..self.now.len()).map(|i| self.leapt[i] || race.tick % ALL_NEWS == 0 || self.news[i] && race.tick % NEWS == 0).collect();
        for (k, _) in race.seats.iter().enumerate().filter(|(_, s)| s.now.is_some()) {
            for (i, c) in self.now.iter().enumerate().filter(|(i, _)| due[*i] || !self.told[k]) {
                out.effects.extend(news(i, c).map(|e| (k, e)));
            }
            self.told[k] = true;
        }
        for i in (0..self.now.len()).filter(|i| due[*i]) {
            (self.news[i], self.leapt[i]) = (false, false);
        }
    }
}

/// The cubes beside one simulation.
#[derive(Clone, Debug)]
pub struct Mirror {
    yard: Yard,
    now: Vec<State>,
    /// After the last ticks, the newest at the end.
    past: VecDeque<Vec<State>>,
    /// The first half of what the rules say about a cube.
    half: [Option<Glide>; MAX_CUBES],
    /// So many ticks old was what the rules said when it was last known here.
    lag: usize,
    placed: Option<Placed>,
    /// The number of the own driver.
    me: usize,
    /// Who pushed a cube last, as far as it is known here.
    by: Vec<Option<usize>>,
}

impl Mirror {
    pub fn new(objects: &Objects) -> Option<Mirror> {
        let yard = Yard::new(objects)?;
        Some(Mirror { now: yard.home.clone(), by: vec![None; yard.home.len()], placed: None, me: 0, yard, past: VecDeque::new(), half: Default::default(), lag: crate::lockstep::DELAY as usize })
    }

    /// `me`: whose portals the own ones are.
    pub fn set_portals(&mut self, placed: &Placed, me: usize) {
        if !self.placed.as_ref().is_some_and(|p| Arc::ptr_eq(p, placed)) {
            self.placed = Some(placed.clone());
        }
        self.me = me;
    }

    pub fn yard(&self) -> &Yard {
        &self.yard
    }

    pub fn now(&self) -> &[State] {
        &self.now
    }

    pub fn restart(&mut self) {
        self.now.clone_from(&self.yard.home);
        self.past.clear();
        self.half = Default::default();
        self.by.fill(None);
    }

    pub fn start(&mut self, e: &Effect) {
        let Effect::Lift { lift, from: Some(g), .. } = *e else { return };
        let Some((cube, line)) = (0..self.now.len()).find_map(|c| lines(c).iter().position(|l| *l == lift).map(|n| (c, n))) else { return };
        if line == 0 {
            self.half[cube] = Some(g);
            return;
        }
        let Some(first) = self.half[cube].take() else { return };
        if let Some(s) = self.read(cube, [first, g]) {
            self.said(cube, s);
        }
    }

    /// From the network: any number.
    fn read(&self, cube: usize, both: [Glide; 2]) -> Option<State> {
        let [a, b] = both.map(|g| (g.at.saturating_add(SPAN / 2)).div_euclid(SPAN));
        let field = u8::try_from(a).ok().filter(|f| a == b && usize::from(*f) < self.yard.fields.len())?;
        let room = self.yard.room(field, self.yard.sizes[cube]).map(|r| (r * STEPS) as i32);
        let top = TOP as i32;
        Some(State {
            field,
            at: [0, 1].map(|i| (both[i].at - a * SPAN).clamp(-room[i], room[i])),
            speed: both.map(|g| g.speed.clamp(-top, top)),
        })
    }

    fn said(&mut self, cube: usize, s: State) {
        if let Some(age) = self.past.iter().rev().position(|p| p[cube].near(&s)) {
            self.lag = age;
            // At rest both have to be the same to the last step, or a plate is pressed for one and not for the other.
            if self.now[cube].speed == [0; 2] && s.speed == [0; 2] && self.now[cube].near(&s) {
                self.now[cube] = s;
            }
            return;
        }
        // Somebody else pushed it, or it was not where it seemed.
        self.by[cube] = None;
        let mut all = self.now.clone();
        all[cube] = s;
        let (placed, by) = (self.placed.as_ref(), &self.by);
        for _ in 0..self.lag {
            self.yard.step(&mut all, &[], |i, _| ways(placed, by[i]), |_, _, _| {});
        }
        self.now[cube] = all[cube];
        self.past.iter_mut().for_each(|p| p[cube] = all[cube]);
    }

    /// Right before a tick; answers with the velocity of a car that pushes.
    pub fn step(&mut self, car: &CarMotion) -> Option<V3> {
        let before = self.now.clone();
        let (placed, me) = (self.placed.as_ref(), self.me);
        let mut by = self.by.clone();
        self.yard.step(&mut self.now, &[Some(*car)], |i, k| ways(placed, k.map(|_| me).or(self.by[i])), |i, _, _| by[i] = Some(me));
        self.by = by;
        if self.past.len() >= KEPT {
            self.past.pop_front();
        }
        self.past.push_back(self.now.clone());
        self.yard.held(&before, &self.now, car)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::Course;
    use crate::{Game, PlayerTick};

    fn course(text: &str) -> Course {
        Course::parse(&format!("opentmf-mode 2\n{text}")).unwrap()
    }

    fn car(x: f32, z: f32, v: f32) -> CarMotion {
        CarMotion { position: [x, 0.5, z], rotation: [0.0, 0.0, 0.0, 1.0], velocity: [0.0, 0.0, v], ..Default::default() }
    }

    /// The rules and one simulation for each car, `DELAY` ticks behind as in a race. The cars roll with the gas of a real one.
    struct Race2 {
        game: Game,
        mirrors: Vec<Mirror>,
        cars: Vec<CarMotion>,
        due: VecDeque<Vec<(usize, Effect)>>,
        ticks: Vec<PlayerTick>,
        gas: f32,
    }

    impl Race2 {
        fn new(c: &Course, cars: &[CarMotion], delay: usize) -> Race2 {
            Race2 {
                game: Game::new(cars.len(), 1).with_machines(&c.objects, true),
                mirrors: vec![Mirror::new(&c.objects).unwrap(); cars.len()],
                cars: cars.to_vec(),
                due: vec![Vec::new(); delay].into(),
                ticks: vec![PlayerTick::default(); cars.len()],
                gas: 14.0,
            }
        }

        fn tick(&mut self) {
            for (t, c) in self.ticks.iter_mut().zip(&self.cars) {
                (t.motion, t.ground) = (*c, [Some(16); 4]);
            }
            let mut out = Outcome::default();
            self.game.tick(&self.ticks.iter().copied().map(Some).collect::<Vec<_>>(), &mut out);
            self.due.push_back(out.effects);
            for (k, e) in self.due.pop_front().unwrap() {
                self.mirrors[k].start(&e);
            }
            for (m, c) in self.mirrors.iter_mut().zip(&mut self.cars) {
                if let Some(v) = m.step(c) {
                    c.velocity = v;
                }
                if c.velocity[2] > 0.0 {
                    c.velocity[2] += self.gas * TICK_S;
                }
                c.position = math::add(c.position, math::scale(c.velocity, TICK_S));
            }
        }

        fn rules(&self) -> Vec<State> {
            self.game.cubes().unwrap().to_vec()
        }
    }

    const PLAIN: &str = "cube 0 0 40 0 20 60 3";

    #[test]
    fn a_car_pushes_a_cube_and_is_slowed_by_it() {
        for delay in [0, 3, 25] {
            let mut r = Race2::new(&course(PLAIN), &[car(0.0, 0.0, 30.0)], delay);
            // What is left of its speed after the hardest tick.
            let mut kept = 1.0f32;
            for _ in 0..150 {
                let before = r.cars[0].velocity[2];
                r.tick();
                kept = kept.min(r.cars[0].velocity[2] / before);
            }
            let (m, c) = (&r.mirrors[0], r.cars[0]);
            let foot = m.yard.foot(&m.now[0]);
            assert!((0.5..0.85).contains(&kept), "{kept}: it loses speed and does not stop");
            assert!(foot[2] > 45.0 && foot[0].abs() < 0.01, "{foot:?}");
            assert!(foot[2] - c.position[2] > 1.5 + CAR[1] - 0.6, "the car is not in it: {foot:?} {:?}", c.position);
            (0..400).for_each(|_| r.tick());
            // At the end of its field it stops the car.
            assert!((m_foot(&r) - 68.5).abs() < 0.01 && r.cars[0].velocity[2] < 1.0, "{} {:?}", m_foot(&r), r.cars[0]);
            assert_eq!(r.rules(), r.mirrors[0].now, "delay {delay}");
        }
    }

    fn m_foot(r: &Race2) -> f32 {
        r.mirrors[0].yard.foot(&r.mirrors[0].now[0])[2]
    }

    #[test]
    fn alone_the_simulation_knows_it_before_the_rules_say_so() {
        let mut r = Race2::new(&course(PLAIN), &[car(0.4, 0.0, 25.0)], 3);
        let mut rules = VecDeque::new();
        for t in 0..400 {
            r.tick();
            rules.push_back(r.rules());
            assert_eq!(rules.back(), Some(&r.mirrors[0].now), "tick {t}");
        }
    }

    #[test]
    fn what_another_car_does_arrives() {
        let mut r = Race2::new(&course(PLAIN), &[car(0.0, 20.0, 20.0), car(100.0, 0.0, 0.0)], 3);
        (0..60).for_each(|_| r.tick());
        // It lets go.
        r.gas = -60.0;
        for _ in 0..800 {
            r.tick();
            r.cars[0].velocity[2] = r.cars[0].velocity[2].max(0.0);
            let far = math::distance(r.mirrors[1].yard.foot(&r.mirrors[1].now[0]), r.mirrors[1].yard.foot(&r.rules()[0]));
            assert!(far < 1.5, "{far}");
        }
        assert_ne!(r.rules()[0], State::default());
        assert_eq!(r.rules(), r.mirrors[1].now);
        assert_eq!(r.rules(), r.mirrors[0].now);
    }

    #[test]
    fn a_cube_holds_a_plate() {
        let mut r = Race2::new(&course(&format!("{PLAIN}\nplate 0 0 60 0 8 8 5 hold")), &[car(0.0, 25.0, 20.0)], 3);
        assert_eq!(r.game.view().on, 0);
        let mut pressed = 0;
        for _ in 0..300 {
            r.tick();
            pressed += u32::from(r.game.view().on & 1 << 5 != 0 && r.cars[0].position[2] < 55.0);
        }
        assert!(pressed > 10, "by the cube, before the car is there");
    }

    #[test]
    fn respawn_and_restart_bring_back_what_they_should() {
        let c = course("cube 0 0 40 0 20 60 3\ncube 60 0 40 0 20 60 3");
        let mut r = Race2::new(&c, &[car(0.0, 34.0, 15.0), car(60.0, 34.0, 15.0)], 3);
        (0..60).for_each(|_| r.tick());
        r.cars.iter_mut().for_each(|c| c.position[2] = -50.0);
        (0..500).for_each(|_| r.tick());
        let moved = r.rules();
        assert!(moved.iter().all(|s| s.at[1] > 10_000 && s.speed == [0; 2]), "{moved:?}");
        // The first one drives through a checkpoint, then both go back to theirs.
        r.ticks[0].progress = 1;
        r.tick();
        r.ticks.iter_mut().for_each(|t| t.respawns = 1);
        (0..10).for_each(|_| r.tick());
        assert_eq!(r.rules(), [moved[0], c_home(1)], "one as at the checkpoint, the other as at the start");
        assert_eq!(r.mirrors[1].now, r.rules());
        // One starts again: the cube of the other stays.
        r.game.restart(0);
        (0..10).for_each(|_| r.tick());
        assert_eq!(r.rules(), [c_home(0), c_home(1)]);
        assert_eq!(r.mirrors[1].now, r.rules());
    }

    fn c_home(field: u8) -> State {
        State { field, ..State::default() }
    }

    #[test]
    fn through_a_portal_onto_another_field() {
        // In a wall across +Z at the end of the field, out of one that looks along +X.
        let text = "cube 0 0 40 0 20 20 3\ncube 210 0 0 0 20 12 3 empty\nportal 1 0 3 50 0 0 -1 0 1 0\nportal 1 200 3 0 1 0 0 0 1 0";
        let mut r = Race2::new(&course(text), &[car(0.0, 30.0, 25.0)], 3);
        let mut there = None;
        for t in 0..300 {
            r.tick();
            if there.is_none() && r.rules()[0].field == 1 {
                there = Some(t);
                r.cars[0].velocity = [0.0; 3];
                let foot = r.mirrors[0].yard.foot(&r.rules()[0]);
                assert!((201.0..203.5).contains(&foot[0]) && foot[2].abs() < 0.1, "{foot:?}");
                assert!(r.rules()[0].speed[0] > 0);
            }
        }
        assert!(there.is_some());
        assert_eq!(r.rules(), r.mirrors[0].now);
        // Without a field behind it the portal is a wall.
        let mut r = Race2::new(&course(&text.replace("cube 210", "cube 510")), &[car(0.0, 30.0, 25.0)], 3);
        (0..300).for_each(|_| r.tick());
        assert_eq!(r.rules()[0].field, 0);
    }

    const TWO: &str = "cube 0 0 40 0 20 20 3\ncube 210 0 0 0 20 12 3 empty\ncube 210 0 100 0 20 12 3 empty";

    fn gate(center: V3, normal: V3) -> Gate {
        Gate::new(center, normal, [0.0, 1.0, 0.0]).unwrap()
    }

    /// Owner, slot, gate; the tick is the newest.
    fn place(b: &Placed, owner: u8, slot: u8, gate: Gate) {
        let mut b = b.lock().unwrap();
        let tick = b.changes().map(|c| c.tick).max().unwrap_or(0) + 1;
        b.apply(&portals::Change { owner, slot, tick, gate: Some(gate) }, None);
    }

    /// The race with portals of players: out of the first wall, and one that looks along +X at the field at `z`.
    fn placed(text: &str, cars: &[CarMotion], own_only: bool) -> (Race2, Placed) {
        let b: Placed = Arc::new(Mutex::new(Board::default().with_options(&crate::options::PortalOptions { own_only, ..Default::default() })));
        let mut r = Race2::new(&course(text), cars, 3);
        r.game.set_portals(&b);
        r.mirrors.iter_mut().enumerate().for_each(|(k, m)| m.set_portals(&b, k));
        (r, b)
    }

    const IN: V3 = [0.0, 3.0, 50.0];

    fn far(z: f32) -> Gate {
        gate([200.0, 3.0, z], [1.0, 0.0, 0.0])
    }

    /// The car stops where the cube goes through.
    fn until_through(r: &mut Race2, ticks: u32) -> bool {
        for _ in 0..ticks {
            r.tick();
            if r.rules()[0].field != 0 {
                r.cars.iter_mut().for_each(|c| c.velocity = [0.0; 3]);
                return true;
            }
        }
        false
    }

    #[test]
    fn through_a_portal_of_a_player_onto_an_empty_field() {
        let (mut r, b) = placed(TWO, &[car(0.0, 30.0, 25.0)], false);
        place(&b, 0, 0, gate(IN, [0.0, 0.0, -1.0]));
        assert!(!until_through(&mut r, 100), "one alone leads nowhere");
        let (mut r, b) = placed(TWO, &[car(0.0, 30.0, 25.0)], false);
        place(&b, 0, 0, gate(IN, [0.0, 0.0, -1.0]));
        place(&b, 0, 1, far(0.0));
        assert!(until_through(&mut r, 300));
        let foot = r.mirrors[0].yard.foot(&r.rules()[0]);
        assert!((201.0..203.5).contains(&foot[0]) && foot[2].abs() < 0.1 && r.rules()[0].speed[0] > 0, "{foot:?}");
        assert_eq!(r.rules(), r.mirrors[0].now, "the simulation knew it");
        (0..300).for_each(|_| r.tick());
        assert_eq!(r.rules(), r.mirrors[0].now);
        // The same as through portals of the track.
        let fixed = format!("{TWO}\nportal 1 0 3 50 0 0 -1 0 1 0\nportal 1 200 3 0 1 0 0 0 1 0");
        let mut f = Race2::new(&course(&fixed), &[car(0.0, 30.0, 25.0)], 3);
        assert!(until_through(&mut f, 300));
        (0..300).for_each(|_| f.tick());
        assert_eq!(f.rules(), r.rules());
    }

    #[test]
    fn a_cube_takes_the_portals_of_who_pushed_it_last() {
        for own_only in [false, true] {
            // The second car has the portals, the first one pushes.
            let (mut r, b) = placed(TWO, &[car(0.0, 30.0, 25.0), car(500.0, 0.0, 0.0)], own_only);
            place(&b, 1, 0, gate(IN, [0.0, 0.0, -1.0]));
            place(&b, 1, 1, far(0.0));
            assert_eq!(until_through(&mut r, 300), !own_only);
            (0..200).for_each(|_| r.tick());
            assert!(r.mirrors.iter().all(|m| m.now == r.rules()), "both see the same, own_only {own_only}");
            let (mut r, b) = placed(TWO, &[car(500.0, 0.0, 0.0), car(0.0, 30.0, 25.0)], own_only);
            place(&b, 1, 0, gate(IN, [0.0, 0.0, -1.0]));
            place(&b, 1, 1, far(0.0));
            assert!(until_through(&mut r, 300), "their own, own_only {own_only}");
            (0..200).for_each(|_| r.tick());
            assert!(r.mirrors.iter().all(|m| m.now == r.rules()), "own_only {own_only}");
        }
    }

    /// It was pushed to the wall before there was a portal: a car can still push it through, and one that comes out there
    /// pushes it away.
    #[test]
    fn a_portal_opens_behind_a_cube_at_the_wall() {
        let (mut r, b) = placed(TWO, &[car(0.0, 30.0, 25.0)], false);
        assert!(!until_through(&mut r, 300));
        r.cars[0].velocity = [0.0; 3];
        r.cars[0].position[2] = 30.0;
        (0..300).for_each(|_| r.tick());
        let foot = r.mirrors[0].yard.foot(&r.rules()[0]);
        assert!((foot[2] - 48.5).abs() < 0.01, "{foot:?}");
        place(&b, 0, 0, gate(IN, [0.0, 0.0, -1.0]));
        place(&b, 0, 1, far(0.0));
        (0..100).for_each(|_| r.tick());
        assert_eq!(r.rules()[0].field, 0, "nobody pushes");
        r.cars[0].velocity[2] = 10.0;
        assert!(until_through(&mut r, 300), "{:?}", r.rules());
        (0..300).for_each(|_| r.tick());
        assert_eq!(r.rules(), r.mirrors[0].now);

        // Out of the wall, nose first.
        let (mut r, b) = placed(TWO, &[car(0.0, 30.0, 25.0)], false);
        until_through(&mut r, 300);
        place(&b, 0, 0, gate(IN, [0.0, 0.0, -1.0]));
        place(&b, 0, 1, far(0.0));
        r.cars[0] = CarMotion { position: [0.0, 0.5, 50.0], rotation: [0.0, 1.0, 0.0, 0.0], velocity: [0.0, 0.0, -15.0], ..Default::default() };
        for _ in 0..300 {
            r.tick();
            r.cars[0].velocity[2] = r.cars[0].velocity[2].min(-3.0);
        }
        let foot = r.mirrors[0].yard.foot(&r.rules()[0]);
        assert!(r.rules()[0].field == 0 && foot[2] < 45.0 && r.cars[0].position[2] < 45.0, "{foot:?}, car {:?}", r.cars[0].position);
    }

    /// A cube is on one side or the other, so a portal that goes away takes nothing with it. In every tick around the way
    /// through, for the rules and for the simulation, which is some ticks ahead of them.
    #[test]
    fn a_portal_is_moved_while_the_cube_goes_through() {
        let start = |to: V3| {
            let (r, b) = placed(TWO, &[car(0.0, 30.0, 25.0)], false);
            place(&b, 0, 0, gate(to, [0.0, 0.0, -1.0]));
            place(&b, 0, 1, far(0.0));
            (r, b)
        };
        let (mut r, _b) = start(IN);
        let mut through = 0;
        while r.rules()[0].field == 0 {
            r.tick();
            through += 1;
        }
        // The way out moves to the other field, then the way in moves aside.
        for (slot, to) in [(1, far(100.0)), (0, gate([30.0, 3.0, 50.0], [0.0, 0.0, -1.0]))] {
            let mut seen = [false; 3];
            for at in through - 6..through + 6 {
                let (mut r, b) = start(IN);
                (0..at).for_each(|_| r.tick());
                place(&b, 0, slot, to);
                for _ in 0..40 {
                    r.tick();
                    let foot = r.mirrors[0].yard.foot(&r.rules()[0]);
                    let on = r.rules()[0].field;
                    assert!(on > 0 || foot[2] <= 48.51, "in the wall: {foot:?}");
                    assert!(on == 0 || foot[0] >= 201.5, "in the wall: {foot:?}");
                }
                r.cars[0].velocity = [0.0; 3];
                r.cars[0].position[2] = -50.0;
                (0..900).for_each(|_| r.tick());
                seen[usize::from(r.rules()[0].field)] = true;
                assert_eq!(r.rules(), r.mirrors[0].now, "slot {slot}, tick {at} of {through}");
            }
            assert!(seen[1], "it was through already");
            assert!(seen[if slot == 1 { 2 } else { 0 }], "it was not through yet: {seen:?}");
        }
    }

    #[test]
    fn a_cube_does_not_go_through_a_portal_it_does_not_fit() {
        // Cube, heading of its field and of the wall across it, up on the wall.
        let go = |size: f32, lean: f32, up: V3| {
            let text = format!("cube 0 0 40 0 20 20 {size}\ncube 210 0 0 0 20 12 3 empty");
            let (mut r, b) = placed(&text, &[car(0.0, 30.0, 25.0)], false);
            let (s, c) = lean.to_radians().sin_cos();
            place(&b, 0, 0, Gate::new(IN, [s, 0.0, -c], up).unwrap());
            place(&b, 0, 1, far(0.0));
            let through = until_through(&mut r, 300);
            (0..300).for_each(|_| r.tick());
            assert_eq!(r.rules(), r.mirrors[0].now);
            through
        };
        let upright = [0.0, 1.0, 0.0];
        assert!(go(4.0, 0.0, upright) && go(3.0, 20.0, upright));
        assert!(!go(4.0, 20.0, upright), "across the opening it is wider than that");
        // An opening that lies on its side is 6 m wide and 4.4 m high.
        assert!(go(4.0, 0.0, [1.0, 0.0, 0.0]));
        assert!(!go(4.0, 0.0, [1.0, 1.0, 0.0]), "nor through a slanting one");
    }

    #[test]
    fn cubes_on_one_field_do_not_get_into_each_other() {
        let y = Yard::new(&course("cube 0 0 0 0 40 40 3\ncube 100 0 0 0 40 40 4").objects).unwrap();
        let mut c = [State { field: 0, at: [0, 0], speed: [3000, 0] }, State { field: 0, at: [60_000, 5_000], speed: [0, 0] }];
        for _ in 0..500 {
            y.step(&mut c, &[], |_, _| Vec::new(), |_, _, _| {});
            let far = [0, 1].map(|i| (c[0].at[i] - c[1].at[i]).abs());
            assert!(far[0] >= 34_990 || far[1] >= 34_990, "{c:?}");
        }
        assert!(c[1].at[0] > 60_000, "it was pushed");
    }

    #[test]
    fn the_seat_does_not_matter_and_wild_numbers_do_no_harm() {
        let y = Yard::new(&course(PLAIN).objects).unwrap();
        let cars = [car(0.0, 37.0, 20.0), car(1.0, 37.2, 24.0), CarMotion { rotation: [0.0, 0.7071, 0.0, 0.7071], ..car(-3.0, 40.0, 5.0) }].map(Some);
        let run = |order: [usize; 3]| {
            let mut c = y.home.clone();
            (0..20).for_each(|_| y.step(&mut c, &order.map(|k| cars[k]), |_, _| Vec::new(), |_, _, _| {}));
            c
        };
        assert_eq!(run([0, 1, 2]), run([2, 0, 1]));
        assert_ne!(run([0, 1, 2]), y.home);

        let mut m = Mirror::new(&course(PLAIN).objects).unwrap();
        for v in [i32::MIN, -10_000_000, -1, 0, 7, SPAN, 10_000_000, i32::MAX] {
            for w in [v, 0, 5] {
                for (lift, at) in [(31, v), (30, w), (24, v), (0, v)] {
                    m.start(&Effect::Lift { lift, far: true, from: Some(Glide { at, speed: v }) });
                }
                m.step(&car(f32::NAN, 0.0, f32::INFINITY));
                m.step(&car(0.0, 40.0, 1e30));
                let foot = m.yard.foot(&m.now[0]);
                assert!(foot.iter().all(|f| f.is_finite()) && foot[0].abs() <= 8.5 && (foot[2] - 40.0).abs() <= 28.5, "{foot:?}");
            }
        }
    }
}
