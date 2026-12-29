//! What moves on a track: gates that open bit by bit ([`Door`]) and lifts that carry cars ([`Lift`]).
//!
//! The rules only say where a machine is to go; how far it is follows from that in whole steps, one per tick ([`Rail`]).
//! So the server, every simulation and a replay have it in the same place without telling each other. What a machine looks
//! like is made of the parts that stop a car: half open is half free.

use crate::doorway::{self, Fit, Frame};
use crate::math::{self, V3};
use crate::objects::{Call, GateKind, Object, Objects, Spot};
use crate::race::Race;
use crate::signals::{ON_PLATE, Signals, crosses};
use crate::{Effect, Outcome, TICK_S, View};

/// How far something has moved, in steps of its rail.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Glide {
    pub at: i32,
    /// Steps in the last tick.
    pub speed: i32,
}

/// The way of a machine. It speeds up and slows down by one step per tick in each tick, so it never jerks and stops
/// exactly at the ends, also when it is called back on the way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rail {
    pub way: i32,
    pub top: i32,
}

impl Rail {
    pub fn step(&self, g: &mut Glide, out: bool) {
        // As if it always went to the far end.
        let (at, speed) = if out { (g.at, g.speed) } else { (self.way - g.at, -g.speed) };
        let mut speed = speed.clamp(-self.top, self.top - 1) + 1;
        // Room to stop from there, with one step less in each tick.
        while speed > 0 && at + speed * (speed + 1) / 2 > self.way {
            speed -= 1;
        }
        let at = at + speed;
        *g = if out { Glide { at, speed } } else { Glide { at: self.way - at, speed: -speed } };
        if !(0..=self.way).contains(&g.at) {
            *g = Glide { at: g.at.clamp(0, self.way), speed: 0 };
        }
    }

    /// At rest at one of the ends.
    pub fn end(&self, out: bool) -> Glide {
        Glide { at: if out { self.way } else { 0 }, speed: 0 }
    }

    /// 0 to 1.
    pub fn share(&self, g: &Glide) -> f32 {
        g.at as f32 / self.way as f32
    }
}

/// An upright or tilted box: middle, axes and half sizes across, up and along. `forward` is level.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    pub center: V3,
    pub up: V3,
    pub forward: V3,
    pub half: V3,
}

/// Of every gate that moves: shut in 1 s, and 0 is open.
pub const SHUTTER: Rail = Rail { way: 1600, top: 20 };
/// What a car is stopped by; thick enough that no speed carries it through.
const THICK: f32 = 1.0;
/// Into the ground, so that no gap is left on uneven road.
const SUNK: f32 = 1.0;
pub const POST: f32 = 0.6;
/// Over the opening.
pub const BEAM: f32 = 0.7;
/// Panels of a leaf that slide behind each other.
pub const PANELS: usize = 3;
pub const BLADES: usize = 8;
/// Outer edge of the ring of an iris and the hinges of its blades, by its opening.
pub const RING: f32 = 1.38;
pub const HINGE: f32 = 1.154_700_5;
/// Height of the middle of an iris, by its opening: a road's width of the circle lies on the ground.
const MIDDLE: f32 = 0.55;

/// A gate that moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Door {
    pub spot: Spot,
    pub width: f32,
    pub height: f32,
    pub kind: GateKind,
    pub fit: Option<Fit>,
}

impl Door {
    pub fn of(o: &Object) -> Option<Door> {
        match *o {
            Object::Gate { spot, width, height, kind, fit, .. } if kind.moves() => Some(Door { spot, width, height, kind, fit }),
            _ => None,
        }
    }

    pub fn frame(&self) -> Frame {
        Frame::of(&self.spot, self.fit)
    }

    /// Middle and radius of the opening of an iris.
    pub fn round(&self) -> (f32, f32) {
        let r = (0.5 * self.width).min(self.height / (1.0 + MIDDLE));
        (MIDDLE * r, r)
    }

    /// How far a blade of an iris has turned about its hinge; 60 degrees is open.
    pub fn turned(shut: f32) -> f64 {
        std::f64::consts::FRAC_PI_3 * f64::from(1.0 - shut)
    }

    /// Everything that stops a car while the gate is `shut` (0 open to 1).
    pub fn parts(&self, shut: f32, out: &mut Vec<Part>) {
        if let Some(fit) = self.fit {
            return doorway::leaves(self, fit, shut, 0.5 * THICK, out);
        }
        let forward = self.spot.forward();
        // Across is to the left of the one who looks along the heading.
        let across = [forward[2], 0.0, -forward[0]];
        let place = |x: f32, y: f32| math::add(self.spot.ground, [across[0] * x, y, across[2] * x]);
        let mut wall = |x: [f32; 2], y: [f32; 2]| {
            if x[1] - x[0] > 0.01 && y[1] - y[0] > 0.01 {
                let half = [0.5 * (x[1] - x[0]), 0.5 * (y[1] - y[0]), 0.5 * THICK];
                out.push(Part { center: place(0.5 * (x[0] + x[1]), 0.5 * (y[0] + y[1])), up: [0.0, 1.0, 0.0], forward, half });
            }
        };
        let (w, h) = (0.5 * self.width, self.height);
        match self.kind {
            GateKind::Bars => {}
            GateKind::Slide => {
                // The panels of a leaf end up behind each other beside the opening.
                let pocket = w + w / PANELS as f32 + 0.5 * POST;
                // Shut they overlap by a centimetre, so that no rounding leaves a gap.
                let inner = w * (1.0 - shut) - 0.01;
                wall([inner, pocket], [-SUNK, h]);
                wall([-pocket, -inner], [-SUNK, h]);
                wall([-pocket, pocket], [h, h + BEAM]);
            }
            GateKind::Roll => {
                wall([w, w + POST], [-SUNK, h]);
                wall([-w - POST, -w], [-SUNK, h]);
                wall([-w - POST, w + POST], [h, h + 1.6 * BEAM]);
                wall([-w, w], [h * (1.0 - shut) - if shut >= 1.0 { SUNK } else { 0.0 }, h]);
            }
            GateKind::Iris => {
                let (y, r) = self.round();
                // Behind the ring, up into the corners between it and the walls beside it.
                let outer = 1.43 * r;
                wall([r, w], [-SUNK, h]);
                wall([-w, -r], [-SUNK, h]);
                let turned = Door::turned(shut);
                let open = (f64::from(HINGE * r) * turned.sin()) as f32;
                for i in 0..BLADES {
                    // Out of the middle, through the edge of the blade.
                    let (s, c) = (blade_angle(i) + turned).sin_cos();
                    let (dx, dy) = (s as f32, -c as f32);
                    let at = 0.5 * (open + outer);
                    let up = [across[0] * dx, dy, across[2] * dx];
                    out.push(Part { center: place(dx * at, y + dy * at), up, forward, half: [0.45 * outer, 0.5 * (outer - open), 0.5 * THICK] });
                }
            }
        }
    }
}

/// Where the hinge of a blade sits on the ring, from across towards up.
pub fn blade_angle(i: usize) -> f64 {
    std::f64::consts::TAU * i as f64 / BLADES as f64
}

/// Top of a lift at its place over the ground, and how thick it is.
pub const LIP: f32 = 0.04;
pub const LIFT_THICK: f32 = 0.5;
/// Its rim falls off over so much width by so much (`fv_shim_lift.cpp`).
pub const RIM: [f32; 2] = [0.5, 0.08];
/// How fast a lift gets faster and slower, m/s²: gently enough that cars stay on their wheels and tyres.
const LIFT_PULL: f32 = 5.0;

/// From the middle of a car to a lift over it, and how far beside a lift a car still is under it.
const CAR_UNDER: f32 = 2.2;
const BESIDE: f32 = 1.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lift {
    pub spot: Spot,
    pub width: f32,
    pub depth: f32,
    pub call: Call,
    /// In the world.
    pub way: V3,
    pub rail: Rail,
}

impl Lift {
    pub fn of(o: &Object) -> Option<Lift> {
        let Object::Lift { spot, width, depth, way, speed, call } = *o else { return None };
        let step = LIFT_PULL * TICK_S * TICK_S;
        let rail = Rail { way: (math::length(way) / step).round().max(1.0) as i32, top: (speed / (LIFT_PULL * TICK_S)).round().max(1.0) as i32 };
        let f = spot.forward();
        let world = [f[2] * way[0] + f[0] * way[2], way[1], f[2] * way[2] - f[0] * way[0]];
        Some(Lift { spot, width, depth, call, way: world, rail })
    }

    /// The platform. The middle of its top is `LIP` over the spot at the near end.
    pub fn part(&self, g: &Glide) -> Part {
        let mut center = math::add(self.spot.ground, math::scale(self.way, self.rail.share(g)));
        center[1] += LIP - 0.5 * LIFT_THICK;
        Part { center, up: [0.0, 1.0, 0.0], forward: self.spot.forward(), half: [0.5 * self.width, 0.5 * LIFT_THICK, 0.5 * self.depth] }
    }

    /// m/s, over the last tick.
    pub fn velocity(&self, g: &Glide) -> V3 {
        math::scale(self.way, g.speed as f32 / self.rail.way as f32 / TICK_S)
    }

    /// The end it goes to instead of coming down on a car; `None`: nobody is under it.
    fn spares(&self, g: &Glide, race: &Race) -> Option<bool> {
        let down = -self.velocity(g)[1].min(0.0);
        let bottom = self.part(g).center[1] - 0.5 * LIFT_THICK;
        // The way it needs to stop, and a car.
        let room = CAR_UNDER + down * (0.5 * down / LIFT_PULL + 10.0 * TICK_S);
        let here = Spot { ground: math::add(self.spot.ground, math::scale(self.way, self.rail.share(g))), ..self.spot };
        let under = |p: V3| {
            let l = here.local(p);
            l[0].abs() < 0.5 * self.width + BESIDE && l[2].abs() < 0.5 * self.depth + BESIDE && p[1] < bottom && p[1] > bottom - room
        };
        let blocked = self.way[1].abs() > CAR_UNDER && race.seats.iter().filter_map(|s| s.position()).any(under);
        blocked.then_some(self.way[1] > 0.0)
    }

    /// Ticks from one end to the other.
    pub fn ticks(&self) -> u32 {
        let mut g = Glide::default();
        (1..).find(|_| {
            self.rail.step(&mut g, true);
            g == self.rail.end(true)
        }).unwrap_or(0)
    }
}

/// The lifts of a track in the order of their bits.
pub fn lifts(objects: &Objects) -> Vec<Lift> {
    objects.iter().filter_map(Lift::of).collect()
}

/// The rules' side of the lifts.
#[derive(Clone, Debug)]
pub struct Lifts {
    list: Vec<(Lift, Glide)>,
    /// Bits of the lifts that are called to the far end.
    called: u64,
    /// Whose simulation knows the calls.
    told: Vec<bool>,
}

impl Lifts {
    pub fn new(players: usize, objects: &Objects) -> Lifts {
        Lifts { list: lifts(objects).into_iter().map(|l| (l, Glide::default())).collect(), called: 0, told: vec![false; players] }
    }

    pub fn reset(&mut self) {
        self.list.iter_mut().for_each(|(_, g)| *g = Glide::default());
        self.called = 0;
        self.told.fill(false);
    }

    pub fn restart(&mut self, k: usize) {
        self.told[k] = false;
    }

    pub fn tick(&mut self, race: &Race, signals: &Signals, out: &mut Outcome) {
        let before = self.called;
        self.called = self.list.iter().enumerate().fold(0, |b, (i, (l, g))| {
            let far = l.spares(g, race).unwrap_or_else(|| signals.calls(l.call, race));
            b | u64::from(far) << i
        });
        for (k, told) in self.told.iter_mut().enumerate() {
            if race.seats[k].now.is_none() {
                continue;
            }
            for (i, (_, g)) in self.list.iter().enumerate() {
                let far = self.called & 1 << i != 0;
                // Who starts while the others drive learns where the lift is; everybody else has it in the same place.
                let from = (!*told).then_some(*g);
                if from.is_some() || (before ^ self.called) & 1 << i != 0 {
                    out.effects.push((k, Effect::Lift { lift: i as u8, far, from }));
                }
            }
            *told = true;
        }
        for (i, (l, g)) in self.list.iter_mut().enumerate() {
            l.rail.step(g, self.called & 1 << i != 0);
        }
    }

    pub fn view(&self, v: &mut View) {
        v.lifts = self.called;
    }
}

/// Where the machines are for one car: beside its simulation, and beside the picture of a replay.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shop {
    /// By the bits of the gates; `None`: bars, which do not move.
    pub doors: Vec<Option<(Door, Glide)>>,
    pub lifts: Vec<(Lift, Glide)>,
    shut: u64,
    far: u64,
    /// The gates were told nothing yet: the first time they are where they belong at once.
    fresh: bool,
}

impl Shop {
    /// `gates`: whether they work at all in this race.
    pub fn new(objects: &Objects, gates: bool) -> Shop {
        let doors = objects.iter().filter(|o| gates && matches!(o, Object::Gate { .. })).map(|o| Door::of(o).map(|d| (d, Glide::default()))).collect();
        Shop { doors, lifts: lifts(objects).into_iter().map(|l| (l, Glide::default())).collect(), shut: 0, far: 0, fresh: true }
    }

    pub fn is_empty(&self) -> bool {
        self.lifts.is_empty() && self.doors.iter().all(Option::is_none)
    }

    /// The rules have said where everything belongs.
    pub fn told(&self) -> bool {
        !self.fresh || self.doors.is_empty()
    }

    /// Everything as before the race.
    pub fn restart(&mut self) {
        self.doors.iter_mut().flatten().for_each(|(_, g)| *g = Glide::default());
        self.lifts.iter_mut().for_each(|(_, g)| *g = Glide::default());
        (self.shut, self.far, self.fresh) = (0, 0, true);
    }

    pub fn start(&mut self, e: &Effect) {
        match *e {
            Effect::Blocks(b) => self.shut_gates(b),
            Effect::Lift { lift, far, from } => {
                let i = usize::from(lift);
                let Some((l, g)) = self.lifts.get_mut(i) else { return };
                self.far = self.far & !(1 << i) | u64::from(far) << i;
                if let Some(from) = from {
                    // From the network: any number.
                    *g = Glide { at: from.at.clamp(0, l.rail.way), speed: from.speed.clamp(-l.rail.top, l.rail.top) };
                }
            }
            _ => {}
        }
    }

    pub fn shut_gates(&mut self, bits: u64) {
        self.shut = bits;
        if std::mem::replace(&mut self.fresh, false) {
            for (i, (_, g)) in self.doors.iter_mut().enumerate().filter_map(|(i, d)| Some((i, d.as_mut()?))) {
                *g = SHUTTER.end(bits & 1 << i != 0);
            }
        }
    }

    pub fn call_lifts(&mut self, bits: u64) {
        self.far = bits;
    }

    pub fn step(&mut self) {
        for (i, d) in self.doors.iter_mut().enumerate() {
            if let Some((_, g)) = d {
                SHUTTER.step(g, self.shut & 1 << i != 0);
            }
        }
        for (i, (l, g)) in self.lifts.iter_mut().enumerate() {
            l.rail.step(g, self.far & 1 << i != 0);
        }
    }

    /// What stops the car, besides bars.
    pub fn parts(&self, out: &mut Vec<Part>) {
        out.clear();
        self.doors.iter().flatten().for_each(|(d, g)| d.parts(SHUTTER.share(g), out));
    }
}

/// Jump plates. Each simulation throws its own car: nothing about it depends on anybody else, and through a server it
/// would come many metres too late.
#[derive(Clone, Debug, Default)]
pub struct Jumps {
    /// Place, half of the size, and what is added in the world.
    list: Vec<(Spot, [f32; 2], V3)>,
    before: Option<V3>,
    /// Ticks until the car can be thrown again.
    rest: u32,
}

const REST: u32 = 50;
/// Farther in one tick no car drives (m): it was put there.
const JUMPED: f32 = 10.0;

impl Jumps {
    pub fn new(objects: &Objects) -> Jumps {
        let list = objects.iter().filter_map(|o| match *o {
            Object::Jump { spot, width, depth, push } => {
                let f = spot.forward();
                Some((spot, [0.5 * width, 0.5 * depth], [f[2] * push[0] + f[0] * push[2], push[1], f[2] * push[2] - f[0] * push[0]]))
            }
            _ => None,
        });
        Jumps { list: list.collect(), ..Jumps::default() }
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn restart(&mut self) {
        (self.before, self.rest) = (None, 0);
    }

    /// Before every tick: what the car gets.
    pub fn tick(&mut self, at: V3, on_ground: bool) -> Option<V3> {
        self.rest = self.rest.saturating_sub(1);
        let before = self.before.replace(at).filter(|b| math::distance(*b, at) < JUMPED).unwrap_or(at);
        if self.rest > 0 || !on_ground {
            return None;
        }
        let on = |(spot, [w, d], _): &&(Spot, [f32; 2], V3)| crosses(spot.local(before), spot.local(at), [-w, ON_PLATE[0], -d], [*w, ON_PLATE[1], *d]);
        let push = self.list.iter().find(on)?.2;
        self.rest = REST;
        Some(push)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::Course;
    use crate::{Game, PlayerTick};
    use tmf_scene::CarMotion;

    fn objects(text: &str) -> Objects {
        Course::parse(&format!("opentmf-mode 2\n{text}")).unwrap().objects
    }

    #[test]
    fn a_machine_starts_gently_stops_at_the_end_and_turns_on_the_way() {
        let mut x = 5u64;
        for rail in [SHUTTER, Rail { way: 1, top: 1 }, Rail { way: 7, top: 300 }, Rail { way: 33_333, top: 200 }, Rail { way: 690_000, top: 400 }] {
            let (mut g, mut out) = (Glide::default(), true);
            for t in 0..60_000 {
                x = crate::rng::mix(x, t);
                out ^= x % 700 == 0;
                let before = g;
                rail.step(&mut g, out);
                assert!((g.speed - before.speed).abs() <= 1 && g.at == before.at + g.speed, "{rail:?}: {before:?} {g:?}");
                assert!((0..=rail.way).contains(&g.at) && g.speed.abs() <= rail.top);
            }
            for end in [true, false] {
                (0..200_000).take_while(|_| { rail.step(&mut g, end); g != rail.end(end) }).count();
                assert_eq!(g, rail.end(end), "{rail:?}");
            }
        }
        // Numbers nobody should send.
        for g in [Glide { at: i32::MAX / 2, speed: 9 }, Glide { at: -5, speed: -9999 }, Glide { at: 1599, speed: 20 }] {
            let mut g = Glide { at: g.at.clamp(0, SHUTTER.way), ..g };
            (0..500).for_each(|_| SHUTTER.step(&mut g, true));
            assert_eq!(g, SHUTTER.end(true));
        }
    }

    /// Whether the point is inside a part.
    fn hits(parts: &[Part], p: V3) -> bool {
        parts.iter().any(|b| {
            let d = math::sub(p, b.center);
            let axes = [math::cross(b.up, b.forward), b.up, b.forward];
            (0..3).all(|i| math::dot(d, axes[i]).abs() <= b.half[i])
        })
    }

    #[test]
    fn half_open_is_half_free() {
        let free = |kind: &str, shut: f32| {
            let o = objects(&format!("gate 100 9 200 90 16 8 1 {kind}"));
            let (mut parts, d) = (Vec::new(), Door::of(o.get(0).unwrap()).unwrap());
            d.parts(shut, &mut parts);
            // Heading 90: across the gate is -Z.
            let points = (-39..=39).flat_map(|x| (1..40).map(move |y| (0.2 * x as f32, 0.2 * y as f32)));
            let open: Vec<_> = points.filter(|(x, y)| !hits(&parts, [100.0, 9.0 + y, 200.0 - x])).collect();
            (open.len() as f32 / (79.0 * 39.0), open)
        };
        for kind in ["slide", "roll", "iris"] {
            assert_eq!(free(kind, 1.0).0, 0.0, "{kind}: shut");
            let (all, half) = (free(kind, 0.0).0, free(kind, 0.5));
            assert!(all > if kind == "iris" { 0.5 } else { 0.95 }, "{kind}: {all}");
            // Of a circle half as wide a quarter is left, of the others half.
            let share = half.0 / all;
            assert!(if kind == "iris" { (0.2..0.5).contains(&share) } else { (0.45..0.55).contains(&share) }, "{kind}: {share}");
            let middle = half.1.iter().filter(|(x, _)| x.abs() < 1.0).count();
            assert!(middle > 0, "{kind}: free in the middle");
            let mut last = 2.0;
            for i in 0..=20 {
                let now = free(kind, i as f32 / 20.0).0;
                assert!(now <= last + 0.005, "{kind}: closes all the way");
                last = now;
            }
        }
        // Room for a car on the ground when it is open.
        let (_, open) = free("iris", 0.0);
        assert!((-12..=12).all(|x| open.contains(&(0.2 * x as f32, 0.2))), "2.4 m to either side");
        assert!(free("slide", 0.5).1.iter().all(|(x, _)| x.abs() < 4.1));
        assert!(free("roll", 0.5).1.iter().all(|(_, y)| *y < 4.1));
    }

    #[test]
    fn a_lift_goes_its_way_in_the_directions_of_its_heading() {
        let l = lifts(&objects("lift 10 9 20 90 12 8 -4 8 3 5 on 1"))[0];
        let from = l.part(&Glide::default());
        let to = l.part(&l.rail.end(true));
        assert!((from.center[1] + from.half[1] - 9.0 - LIP).abs() < 1e-5, "flush with the ground");
        // Along +X is ahead, across is -Z.
        assert!(math::distance(math::sub(to.center, from.center), [3.0, 8.0, 4.0]) < 1e-4, "{to:?}");
        assert_eq!(from.half, [6.0, 0.25, 4.0]);
        // 9.43 m at 5 m/s, with one second to get there and one to stop.
        assert!((280..300).contains(&l.ticks()), "{}", l.ticks());
        let mut g = Glide::default();
        let mut fastest = 0.0f32;
        for _ in 0..l.ticks() {
            let before = l.part(&g).center;
            l.rail.step(&mut g, true);
            let moved = math::scale(math::sub(l.part(&g).center, before), 1.0 / TICK_S);
            assert!(math::distance(moved, l.velocity(&g)) < 0.01, "speed and place agree");
            fastest = fastest.max(math::length(l.velocity(&g)));
        }
        assert!((fastest - 5.0).abs() < 0.06, "{fastest}");
    }

    fn car(z: f32, v: f32) -> PlayerTick {
        let motion = CarMotion { position: [0.0, 0.5, z], rotation: [0.0, 0.0, 0.0, 1.0], velocity: [0.0, 0.0, v], ..Default::default() };
        PlayerTick { motion, ground: [Some(16); 4], ..Default::default() }
    }

    const YARD: &str = "plate 0 0 50 0 8 6 1 hold\ngate 0 0 80 0 12 5 1 slide\nswitch 0 0 60 0 12 8 2 all 3 speed 200 1000\ngate 0 0 160 0 12 5 2 roll\n\
        lift 0 0 200 0 12 12 0 8 0 6 on 1\nlift 0 0 240 0 12 12 0 8 0 6 beat 2 3\ngate 0 0 300 0 12 5 1";

    /// The rules and a simulation behind them, that far apart as [`crate::lockstep`] keeps them.
    struct Yard {
        game: Game,
        shops: Vec<Shop>,
        due: std::collections::VecDeque<Vec<(usize, Effect)>>,
    }

    impl Yard {
        fn new(cars: usize) -> Yard {
            let o = objects(YARD);
            Yard { game: Game::new(cars, 1).with_machines(&o, true), shops: vec![Shop::new(&o, true); cars], due: vec![Vec::new(); 3].into() }
        }

        fn tick(&mut self, cars: &[Option<PlayerTick>]) {
            let mut out = Outcome::default();
            self.game.tick(cars, &mut out);
            self.due.push_back(out.effects);
            for (k, e) in self.due.pop_front().unwrap() {
                self.shops[k].start(&e);
            }
            self.shops.iter_mut().for_each(Shop::step);
        }
    }

    #[test]
    fn alone_the_gates_and_lifts_work_too() {
        let mut y = Yard::new(1);
        (0..10).for_each(|_| y.tick(&[Some(car(0.0, 0.0))]));
        let shut = |y: &Yard, i: usize| y.shops[0].doors[i].map(|(_, g)| SHUTTER.share(&g));
        assert_eq!((shut(&y, 0), shut(&y, 1), shut(&y, 2)), (Some(1.0), Some(1.0), None), "shut from the start, not on their way");
        assert_eq!(y.game.view().cars[0].closed, 0b111);
        for _ in 0..60 {
            y.tick(&[Some(car(50.0, 0.0))]);
        }
        let half = shut(&y, 0).unwrap();
        assert!((0.3..0.7).contains(&half), "on its way: {half}");
        assert!(y.shops[0].lifts[0].1.at > 0, "the lift on the same channel too");
        // Fast enough over the switch opens the other one for a while.
        y.tick(&[Some(car(60.0, 60.0))]);
        (0..150).for_each(|_| y.tick(&[Some(car(120.0, 0.0))]));
        assert_eq!((shut(&y, 0), shut(&y, 1)), (Some(1.0), Some(0.0)));
        (0..500).for_each(|_| y.tick(&[Some(car(120.0, 0.0))]));
        assert_eq!(shut(&y, 1), Some(1.0));
        y.game.reset();
        assert_eq!(y.game.view().lifts, 0);
    }

    #[test]
    fn a_gate_that_closes_lets_out_who_stands_in_it() {
        let mut y = Yard::new(1);
        (0..150).for_each(|_| y.tick(&[Some(car(50.0, 0.0))]));
        // Off the plate and into the gate while it closes.
        for z in [60.0, 70.0, 74.0] {
            (0..12).for_each(|_| y.tick(&[Some(car(z, 0.0))]));
        }
        let shut = |y: &Yard| SHUTTER.share(&y.shops[0].doors[0].unwrap().1);
        assert!((0.05..0.7).contains(&shut(&y)), "{}", shut(&y));
        (0..200).for_each(|_| y.tick(&[Some(car(78.5, 0.0))]));
        assert_eq!(shut(&y), 0.0, "open again");
        (0..200).for_each(|_| y.tick(&[Some(car(90.0, 0.0))]));
        assert_eq!(shut(&y), 1.0);
        // Rolls up to it; a jump would count as put there.
        (0..36).for_each(|i| y.tick(&[Some(car(90.0 - 0.25 * i as f32, 0.0))]));
        (0..200).for_each(|_| y.tick(&[Some(car(81.0, 0.0))]));
        assert_eq!(shut(&y), 1.0, "once shut nobody gets it open by standing there");
    }

    /// A gate in an opening that opens for whoever comes, in every simulation at once, and is as new after a restart.
    #[test]
    fn a_gate_in_an_opening_opens_for_a_car_and_shuts_behind_it() {
        let o = objects("gate 0 0 100 0 8 8 0 iris in round 0 0 opens 16 60 20 all hold cars 1 16\ngate 0 0 300 0 8 8 0 bars opens 16 10 0 all latch cars 1 16");
        let mut y = Yard { game: Game::new(2, 1).with_machines(&o, true), shops: vec![Shop::new(&o, true); 2], due: vec![Vec::new(); 3].into() };
        let shut = |y: &Yard| [0, 1].map(|k: usize| SHUTTER.share(&y.shops[k].doors[0].unwrap().1));
        let mut lowest = 1.0f32;
        let (mut z, other) = (0.0f32, car(-50.0, 0.0));
        for t in 0..400 {
            y.tick(&[Some(car(z, 50.0)), Some(other)]);
            assert_eq!(shut(&y)[0].min(shut(&y)[1]), shut(&y)[0], "never more open for one than for the other");
            if t == 5 {
                assert_eq!(shut(&y), [1.0, 1.0]);
            }
            if (99.6..100.4).contains(&z) {
                lowest = shut(&y)[0];
            }
            z += 0.5;
        }
        assert_eq!((lowest, shut(&y)), (0.0, [1.0, 1.0]), "open at 180 km/h, and shut again");
        assert_eq!(y.game.view().cars[0].closed & 2, 2);
        (0..5).for_each(|_| y.tick(&[Some(car(295.0, 0.0)), Some(other)]));
        (0..5).for_each(|_| y.tick(&[Some(car(250.0, 0.0)), Some(other)]));
        assert_eq!(y.game.view().cars[0].closed & 2, 0, "stays open");
        y.game.reset();
        (0..5).for_each(|_| y.tick(&[Some(car(0.0, 0.0)), Some(other)]));
        assert_eq!(y.game.view().cars[0].closed & 2, 2, "until the race starts again");
    }

    #[test]
    fn a_jump_plate_throws_once_and_no_car_in_the_air() {
        let mut j = Jumps::new(&objects("jump 0 0 100 90 4 0.5 2 14 3"));
        let mut run = |v: f32, ground: bool| {
            j.restart();
            (0..400).filter_map(|t| j.tick([80.0 + v * 0.01 * t as f32 - 80.0, 0.4, 100.0], ground)).collect::<Vec<_>>()
        };
        // At 900 km/h the plate lies between two ticks. Along +X is ahead, across is -Z.
        for v in [1.0, 250.0] {
            let all = run(v, true);
            assert_eq!(all.len(), 1, "{v}");
            assert!(math::distance(all[0], [3.0, 14.0, -2.0]) < 1e-5, "{all:?}");
        }
        assert!(run(20.0, false).is_empty());
        let mut j = Jumps::new(&objects("jump 0 0 100 0 4 4 0 14 0"));
        assert!(j.tick([0.0, 0.4, 50.0], true).is_none() && j.tick([0.0, 0.4, 150.0], true).is_none(), "put to the other side");
    }

    #[test]
    fn a_lift_does_not_come_down_on_a_car() {
        let o = objects("lift 0 0 200 0 12 12 0 8 0 10 beat 5 5");
        let lowest = |z: f32| {
            let mut game = Game::new(1, 1).with_machines(&o, true);
            let mut shop = Shop::new(&o, true);
            let mut low = f32::MAX;
            for t in 0..1100 {
                // Drives under it while it is up.
                let mut out = Outcome::default();
                game.tick(&[Some(car(if t > 400 { z } else { 100.0 }, 0.0))], &mut out);
                out.effects.iter().for_each(|(_, e)| shop.start(e));
                shop.step();
                let (l, g) = shop.lifts[0];
                if t > 400 {
                    low = low.min(l.part(&g).center[1] - 0.5 * LIFT_THICK);
                }
            }
            low
        };
        assert!(lowest(170.0) < 0.0, "beside it all the way down");
        assert!((1.8..5.0).contains(&lowest(204.0)), "{}", lowest(204.0));
    }

    #[test]
    fn who_starts_again_finds_the_lifts_where_they_are() {
        let mut y = Yard::new(2);
        for _ in 0..330 {
            y.tick(&[Some(car(0.0, 0.0)), Some(car(50.0, 0.0))]);
        }
        assert_eq!(y.shops[0].lifts, y.shops[1].lifts);
        y.game.restart(0);
        y.shops[0].restart();
        for _ in 0..30 {
            y.tick(&[None, Some(car(50.0, 0.0))]);
        }
        for _ in 0..8 {
            y.tick(&[Some(car(0.0, 0.0)), Some(car(50.0, 0.0))]);
        }
        assert_eq!(y.shops[0].lifts, y.shops[1].lifts);
        assert_ne!(y.shops[0].lifts[1].1, Glide::default());
    }
}
