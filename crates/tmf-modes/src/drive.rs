//! What effects do to a car over time, run by whoever simulates it. The rules send an effect once; from then on it
//! needs no more messages, so it is the same in split screen and over a network.
//!
//! Only speeds are changed, never the place: gravity, ground and walls stay the engine's, so a car cannot be put into the
//! road or through a wall.

use crate::math::{self, V3};
use crate::{Effect, TICK_S};
use tmf_scene::CarMotion;

/// 500 km/h.
pub const PUSH_TOP: f32 = 500.0 / 3.6;
/// 90 km/h.
pub const SLOW_FLOOR: f32 = 90.0 / 3.6;
/// A slowdown waits this long for a car that is not steady, then it is dropped.
const WAIT_TICKS: u32 = 200;

/// The turning part of a spin-out, and all of it: with lift the car stands for the rest.
const SPIN_TICKS: u32 = 80;
const LIFT_TICKS: u32 = 120;
/// A thrown car rises for the first ticks at this speed, then floats. About 0.3 m.
const RISE_TICKS: u32 = 10;
const RISE_SPEED: f32 = 3.0;
const FLOAT_TICKS: u32 = 65;
/// Share of the speed that is left after each tick. The way to a stop is then short: 13 m from 400 km/h, 27 m on oil.
const BRAKE: f32 = 0.92;
const BRAKE_OIL: f32 = 0.96;
const BRAKE_STAND: f32 = 0.8;
/// From this speed on a thrown car turns twice.
const TWICE: f32 = 30.0;
const TURN: f32 = std::f32::consts::TAU;
const TOP_RATE: f32 = 25.0;
/// How fast a thrown car comes back to the plane of the road, per second.
const RIGHTING: f32 = 6.0;

/// How long a car is out of its driver's hands.
pub const fn spin_ticks(lift: bool) -> u32 {
    if lift { LIFT_TICKS } else { SPIN_TICKS }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Push {
    step: f32,
    ticks: u32,
    within: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Slow {
    step: f32,
    ticks: u32,
    wait: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SpinOut {
    lift: bool,
    /// 1 to the left, -1 to the right.
    side: f32,
    age: u32,
    /// Axis of the turn: that of the road where a thrown car was hit, that of the car itself on oil.
    up: V3,
    ahead: V3,
    /// Angle to turn by and turned so far (rad).
    goal: f32,
    turned: f32,
}

impl SpinOut {
    /// `None`: it is over.
    fn step(&mut self, m: &CarMotion) -> Option<CarMotion> {
        let (up, ahead) = (math::up(m.rotation), math::forward(m.rotation));
        if self.age == 0 {
            self.up = up;
            self.goal = if self.lift && math::length(m.velocity) > TWICE { 2.0 * TURN } else { TURN };
        } else {
            // The angle of one tick from its sine.
            let s = self.side * math::dot(math::cross(self.ahead, ahead), self.up);
            self.turned += s * (1.0 + s * s / 6.0);
        }
        if !self.lift {
            self.up = up;
        }
        self.ahead = ahead;
        self.age += 1;
        if self.age > spin_ticks(self.lift) {
            return None;
        }
        let rise = math::dot(m.velocity, self.up);
        let along = math::sub(m.velocity, math::scale(self.up, rise));
        let brake = match self.lift {
            true if self.age > SPIN_TICKS => BRAKE_STAND,
            true => BRAKE,
            false => BRAKE_OIL,
        };
        // Only ever upwards: a bump on the way is not pressed back into the road.
        let rise = match self.age {
            a if self.lift && a <= RISE_TICKS => rise.max(RISE_SPEED),
            a if self.lift && a <= FLOAT_TICKS => rise.max(0.0),
            _ => rise,
        };
        let velocity = math::add(math::scale(along, brake), math::scale(self.up, rise));
        let left = (SPIN_TICKS + 1).saturating_sub(self.age);
        let rate = if left > 0 { self.side * ((self.goal - self.turned) / (left as f32 * TICK_S)).clamp(0.0, TOP_RATE) } else { 0.0 };
        let turn = math::scale(self.up, rate);
        let angular_velocity = if self.lift && left > 0 {
            math::add(turn, math::scale(math::cross(up, self.up), RIGHTING))
        } else {
            let w = m.angular_velocity;
            math::add(turn, math::sub(w, math::scale(self.up, math::dot(w, self.up))))
        };
        Some(CarMotion { velocity, angular_velocity, ..*m })
    }
}

/// The effects acting on one car.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drive {
    pushes: Vec<Push>,
    slow: Option<Slow>,
    spin: Option<SpinOut>,
}

impl Drive {
    /// [`Effect::Respawn`] ends everything; the respawn itself, gates and lifts are the caller's.
    pub fn start(&mut self, e: Effect) {
        match e {
            Effect::Push { step, ticks, within } => self.pushes.push(Push { step, ticks, within }),
            Effect::Slow { step, ticks } => {
                self.pushes.clear();
                self.slow = Some(Slow { step, ticks, wait: WAIT_TICKS });
            }
            Effect::SpinOut { lift, left } => {
                self.stop();
                let side = if left { 1.0 } else { -1.0 };
                self.spin = Some(SpinOut { lift, side, age: 0, up: [0.0; 3], ahead: [0.0; 3], goal: 0.0, turned: 0.0 });
            }
            Effect::Respawn => self.stop(),
            Effect::Place { .. } => self.stop(),
            Effect::Blocks(_) | Effect::Lift { .. } | Effect::Fuel { .. } => {}
        }
    }

    /// Also after every respawn and restart.
    pub fn stop(&mut self) {
        *self = Drive::default();
    }

    /// The car spins or stands after it: gas and brake do nothing, and the race cameras must not turn with it.
    pub fn spinning(&self) -> bool {
        self.spin.is_some()
    }

    /// The car was put elsewhere and turned on the way (a portal).
    pub fn moved(&mut self, from: [f32; 4], to: [f32; 4]) {
        if let Some(s) = &mut self.spin {
            for v in [&mut s.up, &mut s.ahead] {
                *v = math::rotate(to, math::rotate_back(from, *v));
            }
        }
    }

    /// The motion with which the car goes into its next tick; `None`: unchanged. `steady`: [`crate::PlayerTick::steady`].
    pub fn step(&mut self, m: &CarMotion, steady: bool) -> Option<CarMotion> {
        if let Some(s) = &mut self.spin {
            let next = s.step(m);
            if next.is_none() {
                self.spin = None;
            }
            return next;
        }
        let mut now = *m;
        for p in &mut self.pushes {
            p.within = p.within.saturating_sub(1);
            if steady {
                p.ticks = p.ticks.saturating_sub(1);
                now = push(&now, p.step);
            }
        }
        self.pushes.retain(|p| p.ticks > 0 && p.within > 0);
        if let Some(s) = &mut self.slow {
            if steady {
                s.ticks = s.ticks.saturating_sub(1);
                now = slow(&now, s.step);
            } else {
                s.wait -= 1;
            }
            if s.ticks == 0 || s.wait == 0 {
                self.slow = None;
            }
        }
        (now != *m).then_some(now)
    }
}

/// Faster along the direction of travel, never beyond [`PUSH_TOP`].
fn push(m: &CarMotion, dv: f32) -> CarMotion {
    let speed = math::length(m.velocity);
    if speed >= PUSH_TOP {
        return *m;
    }
    let forward = math::forward(m.rotation);
    let dir = if speed > 2.0 && math::dot(m.velocity, forward) > 0.0 { math::scale(m.velocity, 1.0 / speed) } else { forward };
    CarMotion { velocity: math::scale(dir, (speed + dv).min(PUSH_TOP)), ..*m }
}

/// Speed times `share`, not below [`SLOW_FLOOR`]; the direction stays.
fn slow(m: &CarMotion, share: f32) -> CarMotion {
    let speed = math::length(m.velocity);
    if speed <= SLOW_FLOOR {
        return *m;
    }
    CarMotion { velocity: math::scale(m.velocity, (speed * share).max(SLOW_FLOOR) / speed), ..*m }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRAVITY: f32 = 25.0;

    /// A box over a plane through the origin with the normal `up`; it turns and falls, nothing more.
    struct Body {
        m: CarMotion,
        up: V3,
        floor: bool,
    }

    impl Body {
        fn new(speed: f32, floor: bool) -> Body {
            Body { m: CarMotion { rotation: [0.0, 0.0, 0.0, 1.0], velocity: [0.0, 0.0, speed], ..Default::default() }, up: [0.0, 1.0, 0.0], floor }
        }

        fn tick(&mut self, d: &mut Drive) {
            self.m = d.step(&self.m, true).unwrap_or(self.m);
            self.m.velocity[1] -= GRAVITY * TICK_S;
            self.m.position = math::add(self.m.position, math::scale(self.m.velocity, TICK_S));
            let h = math::dot(self.m.position, self.up);
            if self.floor && h < 0.0 {
                self.m.position = math::sub(self.m.position, math::scale(self.up, h));
                let into = math::dot(self.m.velocity, self.up).min(0.0);
                self.m.velocity = math::sub(self.m.velocity, math::scale(self.up, into));
            }
            // q' = q + 0.5 * w * q * dt
            let ([x, y, z], [a, b, c, w]) = (math::scale(self.m.angular_velocity, 0.5 * TICK_S), self.m.rotation);
            let q = [a + x * w + y * c - z * b, b + y * w + z * a - x * c, c + z * w + x * b - y * a, w - x * a - y * b - z * c];
            let l = q.iter().map(|v| v * v).sum::<f32>().sqrt();
            self.m.rotation = q.map(|v| v / l);
        }
    }

    fn out(lift: bool) -> Drive {
        let mut d = Drive::default();
        d.start(Effect::SpinOut { lift, left: true });
        d
    }

    #[test]
    fn a_hit_car_turns_in_the_air_stops_and_looks_ahead_again() {
        for speed in [0.0, 20.0, 111.0] {
            let (mut b, mut d) = (Body::new(speed, true), out(true));
            let (mut high, mut back, mut ticks) = (0.0f32, 0, 0);
            while d.spinning() {
                let was = math::forward(b.m.rotation)[2];
                b.tick(&mut d);
                back += u32::from(was >= 0.0 && math::forward(b.m.rotation)[2] < 0.0);
                high = high.max(b.m.position[1]);
                ticks += 1;
            }
            assert_eq!(ticks, LIFT_TICKS + 1);
            assert_eq!(back, if speed > TWICE { 2 } else { 1 }, "turns at {speed} m/s");
            assert!((0.2..0.6).contains(&high), "{high} m high");
            assert!(b.m.position[1].abs() < 0.01 && b.m.position[2] < 16.0, "{:?}", b.m.position);
            assert!(math::length(b.m.velocity) < 0.5, "it stands");
            assert!(math::forward(b.m.rotation)[2] > 0.98 && math::up_y(b.m.rotation) > 0.99, "{:?}", b.m.rotation);
        }
    }

    #[test]
    fn a_tumbling_car_is_set_upright() {
        let (mut b, mut d) = (Body::new(60.0, true), out(true));
        b.tick(&mut d);
        b.m.rotation = [0.0, 0.0, 0.42, 0.907_5];
        for _ in 0..SPIN_TICKS {
            b.tick(&mut d);
        }
        assert!(math::up_y(b.m.rotation) > 0.97, "{:?}", b.m.rotation);
    }

    #[test]
    fn oil_turns_once_on_the_ground_and_lets_go() {
        let (mut b, mut d) = (Body::new(111.0, true), out(false));
        let mut ticks = 0;
        while d.spinning() {
            b.tick(&mut d);
            assert_eq!(b.m.position[1], 0.0, "no lift");
            ticks += 1;
        }
        assert_eq!(ticks, SPIN_TICKS + 1);
        assert!((20.0..30.0).contains(&b.m.position[2]), "{:?}", b.m.position);
        assert!(math::forward(b.m.rotation)[2] > 0.98);
    }

    #[test]
    fn a_bump_is_not_pressed_back() {
        let (mut b, mut d) = (Body::new(60.0, false), out(true));
        for _ in 0..30 {
            b.tick(&mut d);
        }
        b.m.velocity[1] = 5.0;
        assert_eq!(d.step(&b.m, false).unwrap().velocity[1], 5.0);
    }

    #[test]
    fn a_portal_turns_the_axis_along() {
        let mut d = out(true);
        let m = CarMotion { rotation: [0.0, 0.0, 0.0, 1.0], velocity: [0.0, 0.0, 50.0], ..Default::default() };
        d.step(&m, true);
        // Out of a floor: what looked ahead looks up.
        let h = std::f32::consts::FRAC_1_SQRT_2;
        let to = [-h, 0.0, 0.0, h];
        d.moved(m.rotation, to);
        let s = d.spin.unwrap();
        assert!(math::distance(s.ahead, [0.0, 1.0, 0.0]) < 1e-5 && math::distance(s.up, [0.0, 0.0, -1.0]) < 1e-5, "{s:?}");
    }

    #[test]
    fn pushes_and_slowdowns_keep_the_line_and_the_limits() {
        let m = CarMotion { position: [1.0, 2.0, 3.0], rotation: [0.0, 0.0, 0.0, 1.0], velocity: [3.0, 0.0, 40.0], angular_velocity: [0.0, 0.2, 0.0] };
        let speed = |m: &CarMotion| math::length(m.velocity);
        let s = slow(&m, 0.9);
        assert!((speed(&s) - speed(&m) * 0.9).abs() < 1e-3);
        assert!((s.velocity[0] / s.velocity[2] - 3.0 / 40.0).abs() < 1e-5, "the direction stays");
        assert_eq!((s.position, s.rotation, s.angular_velocity), (m.position, m.rotation, m.angular_velocity));
        assert!((speed(&slow(&m, 0.1)) - SLOW_FLOOR).abs() < 1e-3);
        let crawling = CarMotion { velocity: [0.0, 0.0, 10.0], ..m };
        assert_eq!(slow(&crawling, 0.5), crawling, "a slow car is not slowed further");
        let fast = CarMotion { velocity: [0.0, 0.0, PUSH_TOP + 1.0], ..m };
        assert_eq!(push(&fast, 5.0), fast, "never slower");
        assert!((speed(&push(&CarMotion { velocity: [0.0, 0.0, PUSH_TOP - 0.1], ..m }, 5.0)) - PUSH_TOP).abs() < 1e-3);
        assert_eq!(push(&CarMotion { velocity: [0.0; 3], ..m }, 2.0).velocity, [0.0, 0.0, 2.0]);
    }

    #[test]
    fn effects_wait_for_the_ground_and_end() {
        let m = CarMotion { rotation: [0.0, 0.0, 0.0, 1.0], velocity: [0.0, 0.0, 50.0], ..Default::default() };
        let mut d = Drive::default();
        d.start(Effect::Push { step: 1.0, ticks: 5, within: 100 });
        assert!((0..50).all(|_| d.step(&m, false).is_none()));
        assert_eq!((0..50).filter(|_| d.step(&m, true).is_some()).count(), 5);
        d.start(Effect::Push { step: 1.0, ticks: 5, within: 20 });
        assert!((0..20).all(|_| d.step(&m, false).is_none()));
        assert_eq!(d.step(&m, true), None, "too late");
        d.start(Effect::Slow { step: 0.9, ticks: 5 });
        assert!((0..WAIT_TICKS).all(|_| d.step(&m, false).is_none()));
        assert_eq!(d, Drive::default());
    }
}
