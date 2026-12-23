//! What is known of a car, from states that come late, twice, in any order or not at all.

use std::collections::VecDeque;

use tmf_scene::TICK_MS;

use super::*;
use crate::math::*;
use crate::solver::{Car, Tuning, solve};

pub(super) const DT: f64 = TICK_MS as f64 / 1000.0;
const MAX_STATES: usize = 48;
/// The game's own limit is 277.8 m/s.
const MAX_SPEED: f64 = 300.0;
const MAX_SPIN: f64 = 30.0;
/// States this far in the future (ticks) are a wrong clock or a lie.
const MAX_AHEAD: u64 = 20;
const MAX_AGE: u64 = 150;
/// More is a hit or a wall between two states, not driving, and will not go on like that (m/s²).
const MAX_DRIVE: f64 = 25.0;
/// An acceleration goes on for this long (s).
const DRIVE_FOR: f64 = 0.15;

/// `a - b` in ticks.
pub(super) fn ticks(a: u64, b: u64) -> f64 {
    (a as i64 - b as i64) as f64
}

/// [`Push`] to calculate with.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Kick {
    pub v: V,
    pub w: V,
}

impl Kick {
    pub fn plus(self, o: Kick) -> Kick {
        Kick { v: add(self.v, o.v), w: add(self.w, o.w) }
    }

    pub fn times(self, s: f64) -> Kick {
        Kick { v: scale(self.v, s), w: scale(self.w, s) }
    }

    /// At most `speed` (m/s), the spin in proportion.
    pub fn at_most(self, speed: f64) -> Kick {
        let l = len(self.v);
        if l > speed { self.times(speed / l) } else { self }
    }

    pub fn on(self, m: &CarMotion) -> CarMotion {
        CarMotion { velocity: narrow(add(wide(m.velocity), self.v)), angular_velocity: narrow(add(wide(m.angular_velocity), self.w)), ..*m }
    }
}

impl From<Push> for Kick {
    fn from(p: Push) -> Kick {
        Kick { v: wide(p.velocity), w: wide(p.spin) }
    }
}

impl From<Kick> for Push {
    fn from(k: Kick) -> Push {
        Push { velocity: narrow(k.v), spin: narrow(k.w) }
    }
}

/// What the solver gives both cars in the coming tick.
pub(super) fn hit(a: Car, b: Car, t: &Tuning) -> [Kick; 2] {
    let out = solve(&[a, b], &[(0, 1)], DT as f32, t);
    let gain = |car: Car, m: &CarMotion| Kick {
        v: sub(wide(m.velocity), wide(car.motion.velocity)),
        w: sub(wide(m.angular_velocity), wide(car.motion.angular_velocity)),
    };
    [gain(a, &out[0]), gain(b, &out[1])]
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Known {
    pub state: State,
    /// Like `life`, but does not wrap and also counts jumps the client said nothing of.
    pub epoch: u32,
    /// As far as the way between the states proves it.
    pub velocity: V,
    /// There is such a way: the first state after a start or a gap can claim any speed.
    pub proven: bool,
    spin: V,
}

#[derive(Debug, Default)]
pub(super) struct History {
    /// By tick.
    list: VecDeque<Known>,
    epochs: u32,
    /// Smoothed time the states were on the way.
    pub delay_ms: f64,
}

impl History {
    /// False: refused.
    pub fn insert(&mut self, now: u64, s: State) -> bool {
        let m = &s.motion;
        let sound = m.position.iter().chain(&m.rotation).chain(&m.velocity).chain(&m.angular_velocity).all(|x| x.abs() < 1e5);
        if !sound || s.tick > now + MAX_AHEAD || s.tick + MAX_AGE < now {
            return false;
        }
        let at = self.list.partition_point(|k| k.state.tick < s.tick);
        let next = self.list.get(at).copied();
        if next.is_some_and(|k| k.state.tick == s.tick) || (at == 0 && self.list.len() >= MAX_STATES) {
            return false;
        }
        let late = ticks(now, s.tick).max(0.0) * f64::from(TICK_MS);
        self.delay_ms = if self.list.is_empty() { late } else { self.delay_ms + (late - self.delay_ms) / 16.0 };

        let before = at.checked_sub(1).map(|i| self.list[i]).filter(|k| k.state.life == s.life && !jumped(k, &s));
        let epoch = match (before, next) {
            (_, Some(n)) if n.state.life == s.life => n.epoch,
            (Some(b), _) => b.epoch,
            _ => {
                self.epochs += 1;
                self.epochs
            }
        };
        let mut known = Known { state: s, epoch, velocity: wide(m.velocity), proven: false, spin: wide(m.angular_velocity) };
        if let Some(b) = before.filter(|b| ticks(s.tick, b.state.tick) <= 40.0) {
            known.proven = true;
            let dt = ticks(s.tick, b.state.tick) * DT;
            let way = scale(sub(wide(m.position), wide(b.state.motion.position)), 1.0 / dt);
            let change = len(sub(known.velocity, b.velocity));
            if change > 60.0 || len(sub(way, scale(add(known.velocity, b.velocity), 0.5))) > 10.0 + 0.5 * change {
                known.velocity = way;
            }
            if known.spin == [0.0; 3] {
                known.spin = turned(b.state.motion.rotation, m.rotation, dt);
            }
        }
        let cap = |v: V, most: f64| if len(v) > most { scale(v, most / len(v)) } else { v };
        known.velocity = cap(known.velocity, MAX_SPEED);
        known.spin = cap(known.spin, MAX_SPIN);
        self.list.insert(at, known);
        if self.list.len() > MAX_STATES {
            self.list.pop_front();
        }
        true
    }

    pub fn newest(&self) -> Option<Known> {
        self.list.back().copied()
    }

    /// Newest state not after `tick`.
    pub fn until(&self, tick: u64) -> Option<usize> {
        self.list.partition_point(|k| k.state.tick <= tick).checked_sub(1)
    }

    pub fn get(&self, i: usize) -> Known {
        self.list[i]
    }

    /// State `i` continued to the start of `tick`, with `drive` also its acceleration.
    pub fn motion(&self, i: usize, tick: u64, com: V, drive: bool) -> CarMotion {
        let k = &self.list[i];
        let a = if drive { self.drive(i) } else { [0.0; 3] };
        let dt = ticks(tick, k.state.tick) * DT;
        let short = dt.clamp(-DRIVE_FOR, DRIVE_FOR);
        let q = unit_quat(k.state.motion.rotation.map(f64::from));
        let center = add(wide(k.state.motion.position), mul(&matrix(q), com));
        let way = add(scale(k.velocity, dt), scale(a, 0.5 * short * short + short * (dt - short)));
        let angle = len(k.spin) * dt.abs();
        let half = scale(k.spin, 0.5 * dt / angle.max(1.0));
        let turn = quat_mul([half[0], half[1], half[2], 0.0], q);
        let q = unit_quat(std::array::from_fn(|c| q[c] + turn[c]));
        CarMotion {
            position: narrow(sub(add(center, way), mul(&matrix(q), com))),
            rotation: q.map(|c| c as f32),
            velocity: narrow(add(k.velocity, scale(a, short))),
            angular_velocity: narrow(k.spin),
        }
    }

    fn drive(&self, i: usize) -> V {
        let k = &self.list[i];
        let Some(b) = (0..i).rev().map(|j| &self.list[j]).find(|b| ticks(k.state.tick, b.state.tick) >= 3.0) else { return [0.0; 3] };
        let dt = ticks(k.state.tick, b.state.tick);
        let a = scale(sub(k.velocity, b.velocity), 1.0 / (dt * DT));
        if b.epoch != k.epoch || dt > 12.0 || len(a) > MAX_DRIVE { [0.0; 3] } else { a }
    }
}

/// Farther than any car drives between the two states.
fn jumped(from: &Known, to: &State) -> bool {
    let way = len(sub(wide(to.motion.position), wide(from.state.motion.position)));
    way > MAX_SPEED * ticks(to.tick, from.state.tick) * DT + 3.0
}

/// Spin that turns `a` into `b` in `dt` seconds; small angles.
fn turned(a: [f32; 4], b: [f32; 4], dt: f64) -> V {
    let (a, b) = (unit_quat(a.map(f64::from)), unit_quat(b.map(f64::from)));
    let d = quat_mul(b, [-a[0], -a[1], -a[2], a[3]]);
    let sign = if d[3] < 0.0 { -2.0 } else { 2.0 };
    scale([d[0], d[1], d[2]], sign / dt)
}
