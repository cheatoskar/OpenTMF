//! Towers that look for cars: whoever stays in sight for a moment is pushed away or slowed down. Who is hit [`OUT`] times
//! by those that push goes back to the last checkpoint.
//!
//! Beside every simulation ([`Towers`]), as only that sees its car in every tick. The rules just say which of them are
//! switched off ([`Watched`]), on the network as a lift no track has.

use tmf_scene::CarMotion;

use crate::machines::Glide;
use crate::math::{self, V3};
use crate::objects::{LIFTS_BESIDE, Object, Objects, Spot};
use crate::race::Race;
use crate::signals::Signals;
use crate::{Effect, Outcome};

/// From the ground to where it looks from.
pub const EYE: f32 = 7.0;
/// Ticks in sight until it acts: time to get behind something or out of its reach.
pub const AIMS: u32 = 70;
/// It acts over so many ticks.
const ACTS: u32 = 12;
/// Ticks until it aims again.
pub const RESTS: u32 = 150;
/// For a car that starts or comes back.
const SPARED: u32 = 150;
/// Slower than this no tower makes a car (m/s).
const SLOWEST: f32 = 8.0;
/// Farther in one tick no car drives (m): it was put there.
const JUMPED: f32 = 10.0;
/// The hit that sends a car back.
pub const OUT: u32 = 3;
/// Ticks without a hit after which the ones before are forgotten.
const FORGETS: u32 = 1000;
/// Over the position of a car: where it is looked for.
const MIDDLE: f32 = 0.4;
const LINE: u8 = LIFTS_BESIDE as u8;

#[derive(Clone, Copy, Debug)]
pub struct Tower {
    pub spot: Spot,
    pub range: f32,
    pub angle: f32,
    /// Cosine of half the angle.
    narrow: f32,
    pub strength: f32,
    pub slows: bool,
    pub off: Option<u8>,
}

impl Tower {
    pub fn of(o: &Object) -> Option<Tower> {
        let Object::Tower { spot, range, angle, strength, slows, off } = *o else { return None };
        // Through f64, so that the last bit of `cos` on a platform does not reach the f32.
        let narrow = if angle >= 360.0 { -2.0 } else { (0.5 * f64::from(angle)).to_radians().cos() as f32 };
        Some(Tower { spot, range, angle, narrow, strength, slows, off })
    }

    pub fn eye(&self) -> V3 {
        math::add(self.spot.ground, [0.0, EYE, 0.0])
    }

    fn reaches(&self, p: V3) -> bool {
        let d = math::sub(p, self.eye());
        let f = self.spot.forward();
        let level = (d[0] * d[0] + d[2] * d[2]).sqrt();
        math::length(d) <= self.range && d[0] * f[0] + d[2] * f[2] >= self.narrow * level
    }

    /// Whether it sees a car at `position`. `clear`: nothing stands between two points.
    pub fn sees(&self, position: V3, clear: impl FnOnce(V3, V3) -> bool) -> bool {
        let p = middle(position);
        self.reaches(p) && clear(self.eye(), p)
    }
}

fn middle(position: V3) -> V3 {
    math::add(position, [0.0, MIDDLE, 0.0])
}

pub fn towers(objects: &Objects) -> impl Iterator<Item = Tower> {
    objects.iter().filter_map(Tower::of)
}

/// The rules' side.
#[derive(Clone, Debug)]
pub struct Watched {
    offs: Vec<Option<u8>>,
    off: i32,
    told: Vec<bool>,
}

impl Watched {
    /// `None`: nothing to say, nobody can switch one off.
    pub fn new(players: usize, objects: &Objects) -> Option<Watched> {
        let offs: Vec<_> = towers(objects).map(|t| t.off).collect();
        offs.iter().any(Option::is_some).then(|| Watched { offs, off: 0, told: vec![false; players] })
    }

    pub fn reset(&mut self) {
        self.off = 0;
        self.told.fill(false);
    }

    pub fn restart(&mut self, k: usize) {
        self.told[k] = false;
    }

    pub fn tick(&mut self, race: &Race, signals: &Signals, out: &mut Outcome) {
        let before = self.off;
        self.off = self.offs.iter().enumerate().fold(0, |b, (i, c)| b | i32::from(c.is_some_and(|c| signals.is_on(c))) << i);
        for (k, told) in self.told.iter_mut().enumerate().filter(|(k, _)| race.seats[*k].now.is_some()) {
            if !std::mem::replace(told, true) || before != self.off {
                out.effects.push((k, Effect::Lift { lift: LINE, far: false, from: Some(Glide { at: self.off, speed: 0 }) }));
            }
        }
    }
}

/// What one tower does with the car.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Aim {
    /// Ticks the car was in sight, up to [`AIMS`].
    pub sees: u32,
    /// Ticks since it acted, counting down from [`RESTS`].
    pub rests: u32,
    push: V3,
}

/// The last time the car was hit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub tower: usize,
    /// Where the car was.
    pub at: V3,
    /// Ticks since then.
    pub ago: u32,
    /// Counts the hits of a run.
    pub number: u32,
    /// Of [`OUT`]; 0 from a tower that slows.
    pub count: u32,
}

/// The towers beside one simulation.
#[derive(Clone, Debug, Default)]
pub struct Towers {
    list: Vec<Tower>,
    aims: Vec<Aim>,
    off: i32,
    before: Option<V3>,
    spared: u32,
    hit: Option<Hit>,
    /// Hits that count, and ticks since the last of them.
    count: u32,
    quiet: u32,
    out: bool,
}

impl Towers {
    pub fn new(objects: &Objects) -> Towers {
        let list: Vec<_> = towers(objects).collect();
        Towers { aims: vec![Aim::default(); list.len()], list, spared: SPARED, ..Towers::default() }
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn aims(&self) -> &[Aim] {
        &self.aims
    }

    pub fn hit(&self) -> Option<Hit> {
        self.hit
    }

    /// Whether the car has to go back to its last checkpoint; says so once.
    pub fn take_out(&mut self) -> bool {
        std::mem::take(&mut self.out)
    }

    /// The car is somewhere else: nobody aims at it, and its hits are forgotten.
    pub fn respawned(&mut self) {
        self.spared = SPARED;
        self.aims.fill(Aim::default());
        self.count = 0;
    }

    pub fn is_off(&self, i: usize) -> bool {
        self.off >> i & 1 != 0
    }

    pub fn restart(&mut self) {
        *self = Towers { list: std::mem::take(&mut self.list), aims: vec![Aim::default(); self.aims.len()], spared: SPARED, ..Towers::default() };
    }

    pub fn start(&mut self, e: &Effect) {
        if let Effect::Lift { lift: LINE, from: Some(g), .. } = e {
            self.off = g.at;
        }
    }

    /// Right before a tick; answers with the velocity of a car that is hit. `clear`: nothing stands between two points.
    pub fn step(&mut self, car: &CarMotion, mut clear: impl FnMut(V3, V3) -> bool) -> Option<V3> {
        let p = middle(car.position);
        if self.before.replace(p).is_none_or(|b| !(math::distance(b, p) < JUMPED)) {
            // Through a portal the hits stay.
            self.spared = SPARED;
            self.aims.fill(Aim::default());
        }
        self.spared = self.spared.saturating_sub(1);
        self.hit.iter_mut().for_each(|h| h.ago += 1);
        self.quiet += 1;
        if self.quiet >= FORGETS {
            self.count = 0;
        }
        let mut v = car.velocity;
        for (i, (t, a)) in self.list.iter().zip(&mut self.aims).enumerate() {
            if a.rests > 0 {
                a.rests -= 1;
                if a.rests >= RESTS - ACTS {
                    v = math::add(v, a.push);
                    if t.slows {
                        let l = math::length(v);
                        let step = (t.strength / ACTS as f32).min(l - SLOWEST);
                        if step > 0.0 {
                            v = math::scale(v, (l - step) / l);
                        }
                    }
                }
                continue;
            }
            let sees = self.off >> i & 1 == 0 && self.spared == 0 && t.sees(car.position, &mut clear);
            // Out of sight it forgets twice as fast.
            a.sees = if sees { a.sees + 1 } else { a.sees.saturating_sub(2) };
            if a.sees >= AIMS {
                let away = math::sub(p, t.eye());
                let l = (away[0] * away[0] + away[2] * away[2]).sqrt().max(0.1);
                let push = if t.slows { [0.0; 3] } else { math::scale([away[0] / l, 0.0, away[2] / l], t.strength / ACTS as f32) };
                *a = Aim { sees: 0, rests: RESTS, push };
                if !t.slows {
                    self.count = (self.count + 1).min(OUT);
                    self.quiet = 0;
                }
                let number = self.hit.map_or(0, |h| h.number) + 1;
                self.hit = Some(Hit { tower: i, at: p, ago: 0, number, count: if t.slows { 0 } else { self.count } });
            }
        }
        if self.count >= OUT {
            self.respawned();
            self.out = true;
        }
        (v != car.velocity).then_some(v)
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

    /// Drives on for so many ticks; how much the velocity changed altogether.
    fn drive(t: &mut Towers, c: &mut CarMotion, ticks: u32, clear: impl Fn(V3, V3) -> bool) -> V3 {
        let first = c.velocity;
        for _ in 0..ticks {
            c.velocity = t.step(c, &clear).unwrap_or(c.velocity);
            c.position = math::add(c.position, math::scale(c.velocity, crate::TICK_S));
        }
        math::sub(c.velocity, first)
    }

    #[test]
    fn it_warns_then_pushes_away_and_rests() {
        let c = course("tower 0 0 0 90 40 90 12 push");
        let mut t = Towers::new(&c.objects);
        let mut m = car(20.0, 0.0, 0.0);
        assert_eq!(drive(&mut t, &mut m, SPARED + AIMS - 2, |_, _| true), [0.0; 3], "at the start it is spared, then warned");
        assert!(t.aims()[0].sees >= AIMS - 1);
        let d = drive(&mut t, &mut m, 1 + ACTS, |_, _| true);
        assert!((d[0] - 12.0).abs() < 1e-3 && d[1] == 0.0 && d[2] == 0.0, "{d:?}");
        m.velocity = [0.0; 3];
        assert_eq!(drive(&mut t, &mut m, RESTS - ACTS + AIMS - 1, |_, _| true), [0.0; 3]);
        assert_ne!(drive(&mut t, &mut m, 3, |_, _| true), [0.0; 3]);
    }

    /// Hits as they are counted while a car stands there; it is put back every time.
    fn counts(t: &mut Towers, ticks: u32) -> Vec<u32> {
        let (mut seen, mut number) = (Vec::new(), t.hit().map_or(0, |h| h.number));
        for _ in 0..ticks {
            t.step(&car(20.0, 0.0, 0.0), |_, _| true);
            if let Some(h) = t.hit().filter(|h| h.number > number) {
                number = h.number;
                seen.push(h.count);
            }
        }
        seen
    }

    #[test]
    fn the_third_hit_sends_back() {
        // Together two towers are as bad as one.
        for (course, needs) in [(course("tower 0 0 0 90 40 90 12 push"), 3), (course("tower 0 0 0 90 40 90 12 push\ntower 0 0 0 90 40 90 12 push"), 2)] {
            let mut t = Towers::new(&course.objects);
            let until = SPARED + needs * (AIMS + RESTS) - RESTS;
            assert!(counts(&mut t, until - 2).len() < 3 && !t.take_out());
            counts(&mut t, 2);
            assert!(t.take_out() && !t.take_out(), "once");
            assert_eq!(t.hit().unwrap().count, OUT);
            assert!(counts(&mut t, SPARED + AIMS - 4).is_empty(), "spared again");
            assert!(counts(&mut t, 4)[0] < OUT, "from the beginning");
        }
    }

    #[test]
    fn hits_are_forgotten_and_slowing_does_not_count() {
        let c = course("tower 0 0 0 90 40 90 12 push");
        let (until, away) = (SPARED + AIMS + 1, car(-20.0, 0.0, 0.0));
        let rest = |t: &mut Towers, ticks: u32| (0..ticks).for_each(|_| drop(t.step(&CarMotion { position: [20.0, 0.5, 100.0], ..away }, |_, _| true)));
        for (ticks, next) in [(FORGETS - SPARED - 120, 2), (FORGETS, 1)] {
            let mut t = Towers::new(&c.objects);
            assert_eq!(counts(&mut t, until), [1]);
            rest(&mut t, ticks);
            assert_eq!(counts(&mut t, until), [next], "after {ticks} ticks");
        }
        let mut t = Towers::new(&c.objects);
        counts(&mut t, until);
        t.respawned();
        assert_eq!(counts(&mut t, until), [1], "after a respawn");
        counts(&mut t, RESTS + AIMS);
        t.restart();
        assert!(t.hit().is_none());
        assert_eq!(counts(&mut t, until), [1], "after a restart");
        let mut t = Towers::new(&course("tower 0 0 0 90 40 90 12 slow").objects);
        assert_eq!(counts(&mut t, SPARED + 5 * (AIMS + RESTS)), [0; 5]);
        assert!(!t.take_out());
    }

    #[test]
    fn behind_it_out_of_reach_and_behind_a_wall_nobody_is_hit() {
        let c = course("tower 0 0 0 90 40 90 12 push");
        for (at, clear) in [(car(-20.0, 0.0, 0.0), true), (car(5.0, 20.0, 0.0), true), (car(41.0, 0.0, 0.0), true), (car(20.0, 0.0, 0.0), false)] {
            let (mut t, mut m) = (Towers::new(&c.objects), at);
            assert_eq!(drive(&mut t, &mut m, 1000, |_, _| clear), [0.0; 3], "{at:?}");
        }
        // Quickly past it.
        let (mut t, mut m) = (Towers::new(&c.objects), car(10.0, -200.0, 60.0));
        assert_eq!(drive(&mut t, &mut m, 1000, |_, _| true), [0.0; 3]);
        // All round.
        let (mut t, mut m) = (Towers::new(&course("tower 0 0 0 90 40 360 12 push").objects), car(-20.0, 0.0, 0.0));
        assert_ne!(drive(&mut t, &mut m, 1000, |_, _| true), [0.0; 3]);
    }

    #[test]
    fn it_slows_but_never_stops() {
        let c = course("tower 0 0 0 0 120 360 15 slow");
        for (from, to) in [(30.0, 15.0), (18.0, SLOWEST), (5.0, 5.0)] {
            let (mut t, mut m) = (Towers::new(&c.objects), car(5.0, -60.0, from));
            drive(&mut t, &mut m, SPARED + AIMS + ACTS + 1, |_, _| true);
            assert!((m.velocity[2] - to).abs() < 1e-3, "{from}: {}", m.velocity[2]);
        }
    }

    #[test]
    fn a_channel_switches_it_off() {
        let c = course("tower 0 0 0 0 40 360 12 push\ntower 0 0 0 0 40 360 12 push off 3\nplate 0 0 0 0 8 8 3 hold");
        let mut game = Game::new(1, 1).with_machines(&c.objects, true);
        let mut t = Towers::new(&c.objects);
        let mut on = |z: f32, t: &mut Towers| {
            let mut out = crate::Outcome::default();
            game.tick(&[Some(PlayerTick { motion: car(0.0, z, 0.0), ground: [Some(16); 4], ..Default::default() })], &mut out);
            out.effects.iter().for_each(|(_, e)| t.start(e));
            [t.is_off(0), t.is_off(1)]
        };
        assert_eq!(on(20.0, &mut t), [false, false]);
        assert_eq!(on(0.0, &mut t), [false, true]);
        assert_eq!(on(20.0, &mut t), [false, false]);
        assert!(Watched::new(1, &course("tower 0 0 0 0 40 360 12 push").objects).is_none());
    }

    #[test]
    fn a_car_that_comes_back_is_spared() {
        let c = course("tower 0 0 0 0 40 360 12 push");
        let (mut t, mut m) = (Towers::new(&c.objects), car(5.0, 0.0, 0.0));
        drive(&mut t, &mut m, SPARED + AIMS - 2, |_, _| true);
        m.position = [5.0, 0.5, 20.0];
        assert_eq!(drive(&mut t, &mut m, SPARED + AIMS - 2, |_, _| true), [0.0; 3]);
        t.step(&car(f32::NAN, f32::INFINITY, f32::NAN), |_, _| true);
    }
}
