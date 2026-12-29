//! Where the players' simulations meet: each one runs on its own thread and hands in its car right before it computes a
//! tick; the last one to arrive solves the collisions for all. No simulation is ever shared, and the render thread is not
//! involved.
//!
//! The ticks are numbered on one clock ([`crate::clock`]), because the race times of the players differ (own restarts).
//! A car is waited for only if it took part in the tick before; one that is late or gone is left out after
//! [`LONGEST_WAIT`], so nobody stops for a paused or stalled player.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tmf_scene::{CarMotion, TICK_MS};

use crate::blocks::Blocks;
use crate::solver::{Block, Car, Shape, Tuning, apart, solve_with_blocks};

/// Longest a tick is held up for another player. The threads wake for the same tick, so normally it is a fraction of a
/// millisecond.
pub const LONGEST_WAIT: Duration = Duration::from_millis(4);
/// Up to here the wait only yields; a sleep takes far longer than the other thread usually needs.
const YIELD_FOR: Duration = Duration::from_micros(500);
/// Ticks kept for players who catch up.
const KEPT_TICKS: usize = 64;

#[derive(Clone, Debug)]
pub struct Entry {
    pub motion: CarMotion,
    pub grounded: bool,
    /// Blocks that stop this car, as bits of [`Blocks::list`].
    pub solid: u64,
    /// The same for blocks that move.
    pub moving: Vec<Block>,
}

struct Tick {
    entries: Vec<Option<Entry>>,
    solved: Option<Vec<Option<CarMotion>>>,
}

struct State {
    /// Last tick each car took part in; `None`: not on the track.
    last: Vec<Option<u64>>,
    /// Pairs (`a < b`) that were clear of each other since both are on the track. Others drive through each other.
    solid: Vec<Vec<bool>>,
    ticks: BTreeMap<u64, Tick>,
}

pub struct Arena {
    shapes: Vec<Shape>,
    blocks: Arc<Blocks>,
    tuning: Tuning,
    longest_wait: Duration,
    state: Mutex<State>,
}

impl Arena {
    /// One seat per shape.
    pub fn new(shapes: Vec<Shape>, blocks: Arc<Blocks>, tuning: Tuning) -> Arena {
        Arena::with_wait(shapes, blocks, tuning, LONGEST_WAIT)
    }

    pub fn with_wait(shapes: Vec<Shape>, blocks: Arc<Blocks>, tuning: Tuning, longest_wait: Duration) -> Arena {
        let n = shapes.len();
        let state = State { last: vec![None; n], solid: vec![vec![false; n]; n], ticks: BTreeMap::new() };
        Arena { shapes, blocks, tuning, longest_wait, state: Mutex::new(state) }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The car is off the track (restart, finish): nobody waits for it or hits it.
    pub fn leave(&self, seat: usize) {
        let mut s = self.lock();
        s.last[seat] = None;
        s.make_ghost(seat);
    }

    /// The car was put somewhere else (respawn): it hits nobody until it is clear of the others.
    pub fn ghost(&self, seat: usize) {
        self.lock().make_ghost(seat);
    }

    /// Hands in the car at the start of `tick` and returns the motion to drive the tick with; `None` when the
    /// tick was already solved without this car.
    pub fn meet(&self, seat: usize, tick: u64, entry: Entry) -> Option<CarMotion> {
        let arrived = Instant::now();
        let mut s = self.lock();
        s.last[seat] = Some(tick);
        let seats = self.shapes.len();
        let slot = s.ticks.entry(tick).or_insert_with(|| Tick { entries: vec![None; seats], solved: None });
        if slot.solved.is_some() {
            return None;
        }
        slot.entries[seat] = Some(entry);
        loop {
            let waited = arrived.elapsed();
            if s.ticks.get(&tick).is_none_or(|t| t.solved.is_some()) {
                break;
            }
            if s.complete(tick) || waited >= self.longest_wait {
                self.solve(&mut s, tick);
                break;
            }
            drop(s);
            if waited < YIELD_FOR {
                std::thread::yield_now();
            } else {
                std::thread::sleep(Duration::from_micros(200));
            }
            s = self.lock();
        }
        s.ticks.get(&tick)?.solved.as_ref()?[seat]
    }

    fn solve(&self, s: &mut State, tick: u64) {
        let Some(slot) = s.ticks.get(&tick) else { return };
        let entries = slot.entries.clone();
        // Whoever is missing now is not waited for in the next tick either.
        for (last, e) in s.last.iter_mut().zip(&entries) {
            if e.is_none() && last.is_some_and(|l| l < tick) {
                *last = None;
            }
        }
        let seats: Vec<usize> = (0..entries.len()).filter(|k| entries[*k].is_some()).collect();
        let cars: Vec<Car> =
            seats.iter().filter_map(|k| entries[*k].as_ref().map(|e| Car { shape: &self.shapes[*k], motion: e.motion, grounded: e.grounded })).collect();
        let mut pairs = Vec::new();
        for b in 1..cars.len() {
            for a in 0..b {
                let solid = &mut s.solid[seats[a]][seats[b]];
                *solid = *solid || apart(&cars[a], &cars[b], self.tuning.clear_distance);
                if *solid {
                    pairs.push((a, b));
                }
            }
        }
        let (mut list, mut walls) = (self.blocks.list().to_vec(), Vec::new());
        for (i, e) in seats.iter().enumerate().filter_map(|(i, k)| Some((i, entries[*k].as_ref()?))) {
            walls.extend(self.blocks.bits(e.solid).map(|b| (i, b)));
            walls.extend((list.len()..list.len() + e.moving.len()).map(|b| (i, b)));
            list.extend_from_slice(&e.moving);
        }
        let moved = solve_with_blocks(&cars, &pairs, &list, &walls, TICK_MS as f32 / 1000.0, &self.tuning);
        let mut out = vec![None; entries.len()];
        for (k, m) in seats.iter().zip(moved) {
            out[*k] = Some(m);
        }
        if let Some(slot) = s.ticks.get_mut(&tick) {
            slot.solved = Some(out);
        }
        while s.ticks.len() > KEPT_TICKS {
            s.ticks.pop_first();
        }
    }
}

impl State {
    /// Every car of the tick before has arrived (or left).
    fn complete(&self, tick: u64) -> bool {
        !self.last.iter().any(|l| l.is_some_and(|l| l + 1 == tick))
    }

    fn make_ghost(&mut self, seat: usize) {
        for a in 0..self.solid.len() {
            self.solid[a.min(seat)][a.max(seat)] = false;
        }
    }
}
