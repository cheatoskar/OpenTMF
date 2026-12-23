//! The own car against the others as this computer knows them.

use std::collections::{BTreeMap, VecDeque};

use super::history::{DT, History, Kick, hit, ticks};
use super::*;
use crate::math::*;
use crate::solver::{Car, Tuning, apart, solve};

/// Others without a state for this many ticks are no obstacle.
const LOST: f64 = 30.0;
/// The guess of a hit is complete after this many ticks; what follows is leaning.
const HIT_TICKS: f64 = 5.0;
/// Until then the other car is assumed to be pushed as well, even if its states do not show it yet.
const ASSUMED: f64 = 40.0;
/// A contact is reported for this long after its last touch or its decision.
const REPORTED: f64 = 30.0;
const MAX_CONTACTS: usize = 4;
/// No decision pushes harder (m/s).
const MAX_PUSH: f64 = 300.0;

struct Contact {
    start: u64,
    last: u64,
    hit: bool,
    judged: bool,
    /// The push of the hit: first the guess, then the decision.
    mine: Kick,
    /// Guessed push of the other car, its speed before, and whether its states show the push (or never will).
    theirs: V,
    before: V,
    shown: bool,
}

#[derive(Default)]
struct Remote {
    known: History,
    epoch: u32,
    life: u8,
    solid: bool,
    contacts: VecDeque<Contact>,
    /// See [`Touch::lean`], and when a decision last changed it.
    lean: V,
    changed: u64,
}

impl Remote {
    /// One of the two cars was put somewhere else.
    fn part(&mut self) {
        self.solid = false;
        for c in &mut self.contacts {
            c.shown = true;
        }
    }

    /// The other car at the start of `tick`, as far as it is an obstacle.
    fn car<'a>(&mut self, tick: u64, shape: &'a Shape) -> Option<Car<'a>> {
        let k = self.known.newest()?;
        if k.epoch != self.epoch {
            self.epoch = k.epoch;
            self.part();
        }
        if k.state.life != self.life {
            self.life = k.state.life;
            self.lean = [0.0; 3];
        }
        if !k.state.racing || ticks(tick, k.state.tick).abs() > LOST {
            return None;
        }
        let open = self.contacts.back().is_some_and(|c| ticks(tick, c.last) <= PARTED as f64);
        let i = self.known.until(k.state.tick)?;
        let mut motion = self.known.motion(i, tick, shape.center_of_mass(), !open);
        // More than the last one: a light touch may follow a hit the other car's states do not show yet.
        for c in self.contacts.iter_mut().filter(|c| c.hit && !c.shown) {
            let push = len(c.theirs);
            let along = dot(sub(k.velocity, c.before), c.theirs);
            if (k.state.tick > c.start && along >= 0.5 * push * push) || ticks(tick, c.start) > ASSUMED {
                c.shown = true;
            } else {
                let way = scale(c.theirs, ticks(tick, k.state.tick.max(c.start)).max(0.0) * DT);
                motion.position = narrow(add(wide(motion.position), way));
                motion.velocity = narrow(add(wide(motion.velocity), c.theirs));
            }
        }
        Some(Car { shape, motion, grounded: k.state.grounded })
    }
}

/// The own car of one client.
pub struct Bumper {
    car: u8,
    shape: Shape,
    tuning: Tuning,
    net: NetTuning,
    life: Option<u8>,
    others: BTreeMap<u8, Remote>,
    /// Correction still to be worked in, and in how many ticks.
    pending: Kick,
    left: u32,
    seen: VecDeque<u32>,
}

impl Bumper {
    pub fn new(car: u8, shape: Shape, tuning: Tuning, net: NetTuning) -> Bumper {
        Bumper { car, shape, tuning, net, life: None, others: BTreeMap::new(), pending: Kick::default(), left: 0, seen: VecDeque::new() }
    }

    /// Another player's state, received at the own tick `now`.
    pub fn state(&mut self, now: u64, s: State) {
        if s.car != self.car {
            self.others.entry(s.car).or_default().known.insert(now, s);
        }
    }

    /// A player has left.
    pub fn remove(&mut self, car: u8) {
        self.others.remove(&car);
    }

    pub fn judgement(&mut self, now: u64, j: &Judgement) {
        let Some(me) = j.cars.iter().position(|c| *c == self.car) else { return };
        let push = j.pushes[me];
        let sound = push.velocity.iter().chain(&push.spin).all(|x| x.is_finite());
        if !sound || self.seen.contains(&j.number) || self.life != Some(j.lives[me]) || j.tick + 200 < now {
            return;
        }
        self.seen.push_back(j.number);
        if self.seen.len() > 64 {
            self.seen.pop_front();
        }
        let push = Kick::from(push).at_most(MAX_PUSH);
        if j.lean {
            self.correct(push);
            return;
        }
        let r = self.others.entry(j.cars[1 - me]).or_default();
        let same = r.contacts.iter_mut().filter(|c| c.start.abs_diff(j.tick) <= SAME_CONTACT).min_by_key(|c| (c.judged, c.start.abs_diff(j.tick)));
        let wrong = match same {
            Some(c) if c.judged => return,
            Some(c) => {
                let wrong = push.plus(c.mine.times(-1.0));
                (c.judged, c.mine) = (true, push);
                if push.v == [0.0; 3] {
                    c.shown = true;
                }
                wrong
            }
            None => {
                let decided = Contact { start: j.tick, last: now, hit: false, judged: true, mine: push, theirs: [0.0; 3], before: [0.0; 3], shown: true };
                keep(&mut r.contacts, decided);
                push
            }
        };
        r.lean = add(r.lean, wrong.v);
        r.changed = now;
        self.correct(wrong);
    }

    fn correct(&mut self, by: Kick) {
        self.pending = self.pending.plus(by).at_most(self.net.max_correction);
        self.left = self.net.blend_ticks.max(1);
    }

    /// Right before the simulation computes the own `tick`: the motion to compute it with (`Simulation::set_motion` if
    /// it differs). Position and rotation are never changed.
    pub fn step(&mut self, own: &State) -> CarMotion {
        if self.life != Some(own.life) {
            self.life = Some(own.life);
            (self.pending, self.left) = (Kick::default(), 0);
            for r in self.others.values_mut() {
                r.part();
                r.contacts.clear();
                r.lean = [0.0; 3];
            }
        }
        let mut out = own.motion;
        if !own.racing {
            self.left = 0;
            self.others.values_mut().for_each(Remote::part);
            return out;
        }
        if self.left > 0 {
            let part = self.pending.times(1.0 / f64::from(self.left));
            self.pending = self.pending.plus(part.times(-1.0));
            self.left -= 1;
            out = part.on(&out);
        }
        // A correction on its way counts as done, so nothing pushes a second time for it.
        let coming = if self.left > 0 { self.pending } else { Kick::default() };
        for r in self.others.values_mut() {
            let me = Car { shape: &self.shape, motion: coming.on(&out), grounded: own.grounded };
            let strength = self.net.strength(r.known.delay_ms);
            let Some(other) = r.car(own.tick, &self.shape).filter(|_| strength > 0.0) else {
                r.solid = false;
                continue;
            };
            if !r.solid {
                r.solid = apart(&me, &other, self.tuning.clear_distance);
                continue;
            }
            if let Some(push) = touch(r, own.tick, me, other, strength, &self.tuning, &self.net) {
                out = push.on(&out);
            }
        }
        out
    }

    /// What to send along with the own state of `tick`; call it before [`Bumper::step`] for that tick.
    pub fn touches(&self, tick: u64) -> Vec<Touch> {
        let Some(life) = self.life else { return Vec::new() };
        let told = |(other, r): (&u8, &Remote)| {
            let c = r.contacts.back().filter(|c| ticks(tick, c.last.max(r.changed)) <= REPORTED)?;
            Some(Touch { car: self.car, other: *other, lives: [life, r.life], start: c.start, hit: c.hit, at: tick, lean: narrow(r.lean) })
        };
        self.others.iter().filter_map(told).collect()
    }
}

fn keep(contacts: &mut VecDeque<Contact>, c: Contact) {
    contacts.push_back(c);
    if contacts.len() > MAX_CONTACTS {
        contacts.pop_front();
    }
}

/// The own half of what the two solid cars do to each other in this tick.
fn touch(r: &mut Remote, tick: u64, me: Car, other: Car, strength: f64, t: &Tuning, net: &NetTuning) -> Option<Kick> {
    let open = r.contacts.back().is_some_and(|c| ticks(tick, c.last) <= PARTED as f64);
    let guess = !open || r.contacts.back().is_some_and(|c| !c.judged && ticks(tick, c.start) <= HIT_TICKS);
    let [mine, theirs] = if guess { hit(me, other, t) } else { Default::default() };
    let is_hit = len(mine.v) >= HIT;
    let push = if is_hit { mine.times(strength) } else { lean(r.known.delay_ms, me, other, strength, t, net)? };
    if !open {
        let c = Contact {
            start: tick,
            last: tick,
            hit: false,
            judged: false,
            mine: Kick::default(),
            theirs: [0.0; 3],
            before: wide(other.motion.velocity),
            shown: false,
        };
        keep(&mut r.contacts, c);
    }
    if let Some(c) = r.contacts.back_mut() {
        c.last = tick;
        r.lean = add(r.lean, push.v);
        if is_hit {
            c.hit = true;
            c.mine = c.mine.plus(push);
            c.theirs = add(c.theirs, scale(theirs.v, strength));
        }
    }
    Some(push)
}

/// A spring with a damper between the cars. The other car is seen late, so the spring is the softer the longer the
/// delay is: a stiff contact, or one that shifts the cars apart, would shake.
fn lean(delay_ms: f64, me: Car, other: Car, strength: f64, t: &Tuning, net: &NetTuning) -> Option<Kick> {
    let probe = Tuning { separation_rate: 1.0, max_separation: 10.0, slop: 0.0, ..*t };
    let out = solve(&[me, other], &[(0, 1)], DT as f32, &probe);
    // The solver takes back the whole overlap, half of it with each car.
    let shift = scale(sub(wide(out[0].position), wide(me.motion.position)), 2.0);
    let (depth, away) = (len(shift), unit(shift)?);
    let closing = dot(sub(wide(other.motion.velocity), wide(me.motion.velocity)), away);
    let late = delay_ms / 1000.0 + 0.02;
    let frequency = net.lean_stiffness / late;
    let force = frequency * frequency * depth + 2.0 * net.lean_damping * frequency * closing;
    let v = scale(away, force.clamp(0.0, net.lean_limit) * strength * DT);
    Some(Kick { v, w: [0.0; 3] })
}
