//! Decides the hits from the states of both cars.
//!
//! A pair is looked at tick by tick, a little behind the present: as soon as both players have sent states from after the
//! tick, or when it is too late to wait for them. Both cars are taken to the same tick from their own last state before
//! the push, so it makes no difference whose line is slower.
//!
//! A client's word on a contact is used for two things only: which of its states are from before the push, and whether
//! it needs an answer although nothing happened. How hard a hit is follows from the states alone.

use std::collections::{BTreeMap, VecDeque};

use super::history::{DT, History, Kick, hit, ticks};
use super::*;
use crate::math::*;
use crate::solver::{Car, Tuning, apart};

/// States this many ticks younger are awaited before a tick is decided: two of them at 30 a second, and with them the
/// clients' own words on it.
const SETTLE: u64 = 6;
/// Nobody is waited for longer.
const DEADLINE: u64 = 25;
/// A car without a state for this long is no obstacle.
const LOST: f64 = 40.0;
/// A hit a client felt is searched for this many ticks beyond its time.
const MISS: u64 = 10;
/// Both clients felt a hit that misses by up to this much: it was one (m).
const NEAR_MISS: f64 = 0.3;
/// After a hit the pair is left alone at least this long, until both clients have worked it in.
const BUSY: u64 = 40;
/// Cars within this distance of a pair may have been pushed into it (m).
const CHAIN: f64 = 15.0;
/// Farther apart nothing can happen within [`DEADLINE`] (m).
const FAR: f64 = 200.0;
/// What the clients did on their own is evened out in steps of this many ticks.
const LEAN_STEP: u64 = 20;
/// It rests on their word, so no more is evened out than they can have pushed: the decided hits and this much for the
/// time the server saw them within [`LEAN_REACH`] (m/s², m).
const LEAN_LIMIT: f64 = 20.0;
const LEAN_REACH: f64 = 0.3;
const MAX_BUDGET: f64 = 100.0;
const KEPT: usize = 6;

/// What `car` said about `other`.
#[derive(Default)]
struct Word {
    lives: [u8; 2],
    /// Starts of the hits it felt.
    hits: VecDeque<u64>,
    /// Tick and total of the leaning.
    lean: VecDeque<(u64, V)>,
}

impl Word {
    fn lean_at(&self, tick: u64) -> V {
        let i = self.lean.partition_point(|(at, _)| *at <= tick);
        match (i.checked_sub(1).map(|i| self.lean[i]), self.lean.get(i)) {
            (Some((t0, a)), Some((t1, b))) => add(a, scale(sub(*b, a), ticks(tick, t0) / ticks(*t1, t0))),
            (Some((_, a)), None) => a,
            (None, _) => [0.0; 3],
        }
    }
}

struct Hit {
    tick: u64,
    pushes: [Kick; 2],
}

#[derive(Default)]
struct Pair {
    epochs: [u32; 2],
    /// Next tick to look at.
    next: u64,
    solid: bool,
    hits: VecDeque<Hit>,
    busy: bool,
    last_touch: u64,
    /// Hits the clients felt up to here have their answer.
    answered: u64,
    lives: [u8; 2],
    /// Sum of what both got from leaning that is dealt with, and up to when.
    settled: V,
    settled_at: u64,
    budget: f64,
}

fn far(a: &State, b: &State) -> f64 {
    len(sub(wide(a.motion.position), wide(b.motion.position)))
}

/// All cars of one race on the server.
pub struct Referee {
    shape: Shape,
    tuning: Tuning,
    net: NetTuning,
    cars: BTreeMap<u8, History>,
    words: BTreeMap<(u8, u8), Word>,
    pairs: BTreeMap<(u8, u8), Pair>,
    number: u32,
}

impl Referee {
    pub fn new(shape: Shape, tuning: Tuning, net: NetTuning) -> Referee {
        Referee { shape, tuning, net, cars: BTreeMap::new(), words: BTreeMap::new(), pairs: BTreeMap::new(), number: 0 }
    }

    /// A player's state, received at `now`.
    pub fn state(&mut self, now: u64, s: State) {
        self.cars.entry(s.car).or_default().insert(now, s);
    }

    /// `car` of the touch must be the sender's: check that before. Pass the state sent along with it first.
    pub fn touch(&mut self, now: u64, t: Touch) {
        let life = |car: u8| self.cars.get(&car).and_then(History::newest).map(|k| k.state.life);
        let sound = t.lean.iter().all(|x| x.abs() < 1e4) && t.start <= t.at && t.at <= now + 20 && t.start + 1000 > now;
        if !sound || t.car == t.other || life(t.car) != Some(t.lives[0]) || life(t.other) != Some(t.lives[1]) {
            return;
        }
        let w = self.words.entry((t.car, t.other)).or_default();
        if w.lives != t.lives {
            *w = Word { lives: t.lives, ..Default::default() };
        }
        if t.hit && !w.hits.contains(&t.start) {
            w.hits.push_back(t.start);
            if w.hits.len() > KEPT {
                w.hits.pop_front();
            }
        }
        if w.lean.back().is_none_or(|(at, _)| *at < t.at) {
            w.lean.push_back((t.at, wide(t.lean)));
            if w.lean.len() > 32 {
                w.lean.pop_front();
            }
        }
    }

    /// A player has left.
    pub fn remove(&mut self, car: u8) {
        self.cars.remove(&car);
        self.words.retain(|(a, b), _| *a != car && *b != car);
        self.pairs.retain(|(a, b), _| *a != car && *b != car);
    }

    /// Call it every tick or two: everything that can be decided by now.
    pub fn judge(&mut self, now: u64) -> Vec<Judgement> {
        let mut out = Vec::new();
        let here: Vec<(u8, State)> = self.cars.iter().filter_map(|(c, h)| Some((*c, h.newest()?.state))).collect();
        let mut open: Vec<((u8, u8), u64)> = Vec::new();
        for (i, (b, sb)) in here.iter().enumerate() {
            for (a, sa) in &here[..i] {
                let around = here.iter().map(|(_, c)| c).filter(|c| c.racing && far(c, sa).min(far(c, sb)) < CHAIN);
                let heard = around.map(|c| c.tick).min().unwrap_or(0).saturating_sub(SETTLE);
                let end = heard.max(now.saturating_sub(DEADLINE));
                let p = self.pairs.entry((*a, *b)).or_default();
                p.next = p.next.max(end.saturating_sub(60));
                if sa.racing && sb.racing && far(sa, sb) < FAR {
                    open.push(((*a, *b), end));
                } else {
                    // `examine` makes them solid again, one tick after they are back in reach.
                    (p.next, p.solid, p.busy) = (p.next.max(end), false, false);
                }
            }
        }
        // All pairs tick by tick: a push goes on through a row of cars.
        let first = open.iter().map(|(k, _)| self.pairs[k].next).min().unwrap_or(0);
        let last = open.iter().map(|(_, end)| *end).max().unwrap_or(0);
        for tick in first..last {
            for (key, end) in &open {
                if tick < *end && self.pairs[key].next == tick {
                    self.with_pair(*key, |r, p| {
                        r.examine(p, *key, tick, &mut out);
                        p.next = tick + 1;
                    });
                }
            }
        }
        for (key, _) in &open {
            self.with_pair(*key, |r, p| r.even_out(p, *key, &mut out));
        }
        out
    }

    fn with_pair(&mut self, key: (u8, u8), f: impl FnOnce(&mut Referee, &mut Pair)) {
        if let Some(mut p) = self.pairs.remove(&key) {
            f(self, &mut p);
            self.pairs.insert(key, p);
        }
    }

    fn word(&self, car: u8, other: u8) -> Option<&Word> {
        let life = |c: u8| self.cars.get(&c).and_then(History::newest).map(|k| k.state.life);
        self.words.get(&(car, other)).filter(|w| life(car) == Some(w.lives[0]) && life(other) == Some(w.lives[1]))
    }

    /// First hit with `other` that `car` felt after `answered`, as far as it can belong to `tick`.
    fn felt(&self, car: u8, other: u8, answered: u64, tick: u64) -> Option<u64> {
        self.word(car, other)?.hits.iter().copied().filter(|s| *s > answered && *s <= tick + SAME_CONTACT).min()
    }

    /// `car` at the start of `tick`, from its last state up to `until`, with the pushes it got since from others than
    /// `partner`. `None`: no obstacle.
    fn car_at(&self, car: u8, partner: u8, until: u64, tick: u64) -> Option<(Car<'_>, u32)> {
        let h = self.cars.get(&car)?;
        let i = h.until(until.min(tick))?;
        let k = h.get(i);
        if !k.state.racing || !k.proven || ticks(tick, k.state.tick) > LOST {
            return None;
        }
        let mut motion = h.motion(i, tick, self.shape.center_of_mass(), true);
        for ((a, b), p) in &self.pairs {
            let (side, other) = match car {
                c if c == *a => (0, *b),
                c if c == *b => (1, *a),
                _ => continue,
            };
            let Some(w) = self.word(car, other).filter(|_| other != partner) else { continue };
            for h in &p.hits {
                // Only if the client itself pushed its car then; otherwise the car really drove on as its states say.
                let Some(from) = w.hits.iter().copied().find(|s| s.abs_diff(h.tick) <= SAME_CONTACT) else { continue };
                if (k.state.tick..=tick).contains(&from) {
                    motion = h.pushes[side].on(&motion);
                    motion.position = narrow(add(wide(motion.position), scale(h.pushes[side].v, ticks(tick, from) * DT)));
                }
            }
        }
        Some((Car { shape: &self.shape, motion, grounded: k.state.grounded }, k.epoch))
    }

    fn examine(&mut self, p: &mut Pair, (a, b): (u8, u8), tick: u64, out: &mut Vec<Judgement>) {
        let felt = if p.busy { [None; 2] } else { [self.felt(a, b, p.answered, tick), self.felt(b, a, p.answered, tick)] };
        let before = felt.map(|s| s.unwrap_or(tick));
        let strength = self.net.strength(self.delay_ms(a) + self.delay_ms(b));
        let cars = self.car_at(a, b, before[0], tick).zip(self.car_at(b, a, before[1], tick));
        let Some(((ca, ea), (cb, eb))) = cars else {
            (p.solid, p.busy) = (false, false);
            return;
        };
        if p.epochs != [ea, eb] {
            (p.epochs, p.solid, p.busy, p.budget) = ([ea, eb], false, false, 0.0);
        }
        if p.solid && !apart(&ca, &cb, LEAN_REACH) {
            p.budget = (p.budget + LEAN_LIMIT * DT).min(MAX_BUDGET);
        }
        if p.busy {
            p.answered = tick;
            if !apart(&ca, &cb, 0.02) {
                p.last_touch = tick;
            }
            p.busy = p.hits.back().is_some_and(|h| tick < h.tick + BUSY) || tick < p.last_touch + PARTED;
            return;
        }
        if strength == 0.0 {
            p.solid = false;
        } else if !p.solid {
            p.solid = apart(&ca, &cb, self.tuning.clear_distance);
        }
        let any = felt.iter().flatten().copied().min();
        let enough = if any.is_some() { 0.5 * HIT } else { HIT };
        if p.solid {
            let pushes = hit(ca, cb, &self.tuning);
            if len(pushes[0].v) >= enough {
                self.decide(p, (a, b), tick, pushes.map(|k| k.times(strength)), out);
                return;
            }
        }
        let Some(start) = any.filter(|s| s + MISS <= tick) else { return };
        let near = match felt {
            [Some(_), Some(_)] if p.solid => self.near_miss((a, b), before, start),
            _ => None,
        };
        p.answered = felt.iter().flatten().copied().max().unwrap_or(start);
        self.decide(p, (a, b), start, near.unwrap_or_default().map(|k| k.times(strength)), out);
    }

    /// The hit at `tick` with the cars moved together.
    fn near_miss(&self, (a, b): (u8, u8), before: [u64; 2], tick: u64) -> Option<[Kick; 2]> {
        let (ca, _) = self.car_at(a, b, before[0], tick)?;
        let (mut cb, _) = self.car_at(b, a, before[1], tick)?;
        let (pa, pb) = (wide(ca.motion.position), wide(cb.motion.position));
        let to_a = unit(sub(pa, pb))?;
        (1..=6).find_map(|k| {
            cb.motion.position = narrow(add(pb, scale(to_a, NEAR_MISS * f64::from(k) / 6.0)));
            Some(hit(ca, cb, &self.tuning)).filter(|h| len(h[0].v) >= 0.5 * HIT)
        })
    }

    fn decide(&mut self, p: &mut Pair, (a, b): (u8, u8), tick: u64, pushes: [Kick; 2], out: &mut Vec<Judgement>) {
        if len(pushes[0].v) > 0.0 {
            (p.busy, p.last_touch) = (true, tick);
            p.budget = (p.budget + len(pushes[0].v)).min(MAX_BUDGET);
            p.hits.push_back(Hit { tick, pushes });
            if p.hits.len() > KEPT {
                p.hits.pop_front();
            }
        }
        self.tell((a, b), tick, pushes, false, out);
    }

    fn tell(&mut self, (a, b): (u8, u8), tick: u64, pushes: [Kick; 2], lean: bool, out: &mut Vec<Judgement>) {
        let life = |c: u8| self.cars.get(&c).and_then(History::newest).map_or(0, |k| k.state.life);
        let lives = [life(a), life(b)];
        self.number += 1;
        out.push(Judgement { number: self.number, tick, cars: [a, b], lives, pushes: pushes.map(Push::from), lean });
    }

    fn delay_ms(&self, car: u8) -> f64 {
        self.cars.get(&car).map_or(0.0, |h| h.delay_ms)
    }

    /// Pushing against a car that is seen late costs speed the other one never gets. What is missing in the sum of both
    /// goes back to both in equal parts, so it cannot excite them against each other.
    fn even_out(&mut self, p: &mut Pair, (a, b): (u8, u8), out: &mut Vec<Judgement>) {
        let words = [self.word(a, b), self.word(b, a)];
        let Some(lives) = words[0].map(|w| w.lives).or(words[1].map(|w| [w.lives[1], w.lives[0]])) else { return };
        // A player who says nothing of leaning although states arrive did not lean.
        let heard = |car: u8, w: Option<&Word>| {
            let state = self.cars.get(&car).and_then(History::newest).map_or(0, |k| k.state.tick.saturating_sub(10));
            w.and_then(|w| w.lean.back()).map_or(state, |(at, _)| state.max(*at))
        };
        let at = heard(a, words[0]).min(heard(b, words[1]));
        if p.lives != lives {
            (p.lives, p.settled, p.settled_at) = (lives, [0.0; 3], at);
        }
        // Around a hit the two reports differ until both clients felt it and worked the decision in.
        let hits = words.iter().flatten().filter_map(|w| w.hits.back()).chain(p.hits.back().map(|h| &h.tick));
        if at < (p.settled_at + LEAN_STEP).max(hits.max().map_or(0, |h| h + BUSY)) {
            return;
        }
        let sum = words.iter().flatten().fold([0.0; 3], |s, w| add(s, w.lean_at(at)));
        let missing = sub(sum, p.settled);
        if len(missing) < 0.05 {
            return;
        }
        let back = Kick { v: scale(missing, -0.5), w: [0.0; 3] }.at_most(p.budget);
        (p.settled, p.settled_at, p.budget) = (sub(p.settled, scale(back.v, 2.0)), at, p.budget - len(back.v));
        if len(back.v) > 0.0 {
            self.tell((a, b), at, [back; 2], true, out);
        }
    }
}
