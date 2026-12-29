//! Brings players together whose simulations run on their own threads (later: on other machines).
//!
//! Each simulation reports its state before every tick. The rules compute tick `t` once everyone who is on has
//! reported it, and the effects act exactly at tick `t + DELAY` of every simulation, however the threads were scheduled.
//! The delay lets the simulations drift apart by a few ticks without waiting for each other.

use std::collections::VecDeque;

use crate::{Effect, Event, Game, Outcome, PlayerTick, View};

/// 30 ms.
pub const DELAY: u64 = 3;
/// Events kept for a reader that does not come.
const MAX_EVENTS: usize = 256;

#[derive(Clone, Debug)]
struct Link {
    /// The rules wait for this player.
    on: bool,
    /// Restarted and not driving yet.
    fresh: bool,
    /// Tick of the next report.
    next: u64,
    reports: VecDeque<PlayerTick>,
    due: VecDeque<(u64, Effect)>,
}

impl Link {
    fn new() -> Link {
        Link { on: true, fresh: true, next: 0, reports: VecDeque::new(), due: VecDeque::new() }
    }
}

#[derive(Clone, Debug)]
pub struct Lockstep {
    game: Game,
    links: Vec<Link>,
    /// The tick the rules compute next.
    tick: u64,
    events: VecDeque<Event>,
    scratch: Outcome,
}

impl Lockstep {
    pub fn new(game: Game) -> Lockstep {
        let links = vec![Link::new(); game.players()];
        Lockstep { game, links, tick: 0, events: VecDeque::new(), scratch: Outcome::default() }
    }

    /// Player `k` is about to compute a tick from this state. A player who was off joins at the current tick.
    pub fn report(&mut self, k: usize, p: PlayerTick) {
        let l = &mut self.links[k];
        if !l.on {
            (l.on, l.next) = (true, self.tick);
            l.reports.clear();
        }
        l.fresh = false;
        l.reports.push_back(p);
        l.next += 1;
        self.advance();
    }

    /// Whether the effects for the tick player `k` reported last are known.
    pub fn ready(&self, k: usize) -> bool {
        !self.links[k].on || self.tick + DELAY >= self.links[k].next
    }

    /// Effects that act before the tick player `k` reported last.
    pub fn take_effects(&mut self, k: usize, out: &mut Vec<Effect>) {
        let l = &mut self.links[k];
        while l.due.front().is_some_and(|(t, _)| *t < l.next) {
            out.extend(l.due.pop_front().map(|(_, e)| e));
        }
    }

    /// Player `k` waited too long: whoever is missing at the current tick is off until the next report.
    pub fn drop_missing(&mut self, k: usize) {
        for (j, l) in self.links.iter_mut().enumerate() {
            if j != k && l.reports.is_empty() {
                l.on = false;
            }
        }
        self.advance();
    }

    /// Player `k` starts again. When nobody is left driving, it is the start of a new match.
    pub fn restart(&mut self, k: usize) {
        self.links[k] = Link { on: false, ..Link::new() };
        self.game.restart(k);
        if (0..self.links.len()).all(|j| self.links[j].fresh || self.game.left(j)) {
            self.game.reset();
            self.events.push_back(Event::Restarted);
            self.tick = 0;
            for (j, l) in self.links.iter_mut().enumerate() {
                *l = Link { on: !self.game.left(j), ..Link::new() };
            }
        }
        self.advance();
    }

    /// Player `k` has left (`true`) or is back. The car may stand on the track all the same.
    pub fn set_left(&mut self, k: usize, left: bool) {
        self.game.set_left(k, left);
    }

    /// The simulation of player `k` is gone for good.
    pub fn close(&mut self, k: usize) {
        self.game.set_left(k, true);
        self.links[k].on = false;
        self.links[k].reports.clear();
        self.advance();
    }

    fn advance(&mut self) {
        while self.links.iter().any(|l| l.on) && self.links.iter().all(|l| !l.on || !l.reports.is_empty()) {
            let players: Vec<Option<PlayerTick>> = self.links.iter_mut().map(|l| if l.on { l.reports.pop_front() } else { None }).collect();
            let mut out = std::mem::take(&mut self.scratch);
            self.game.tick(&players, &mut out);
            for (k, e) in out.effects.drain(..) {
                self.links[k].due.push_back((self.tick + DELAY, e));
            }
            self.events.extend(out.events.drain(..));
            while self.events.len() > MAX_EVENTS {
                self.events.pop_front();
            }
            self.scratch = out;
            self.tick += 1;
        }
    }

    pub fn take_events(&mut self) -> Vec<Event> {
        self.events.drain(..).collect()
    }

    /// See [`Game::set_portals`].
    pub fn set_portals(&mut self, placed: &crate::cubes::Placed) {
        self.game.set_portals(placed);
    }

    pub fn cubes(&self) -> Option<&[crate::cubes::State]> {
        self.game.cubes()
    }

    pub fn view(&self) -> View {
        self.game.view()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::Drive;
    use crate::items::Item;
    use crate::{End, TICK_S};
    use tmf_scene::CarMotion;

    /// A car that rolls along +Z and presses the button now and then.
    #[derive(Clone)]
    struct Car {
        k: usize,
        t: u64,
        m: CarMotion,
        log: Vec<(u64, Effect)>,
        acts: Drive,
    }

    impl Car {
        fn new(k: usize) -> Car {
            let m = CarMotion { position: [k as f32, 10.0, 20.0 * k as f32], rotation: [0.0, 0.0, 0.0, 1.0], velocity: [0.0, 0.0, 60.0 + 5.0 * k as f32], angular_velocity: [0.0; 3] };
            Car { k, t: 0, m, log: Vec::new(), acts: Drive::default() }
        }

        fn state(&self) -> PlayerTick {
            PlayerTick {
                motion: self.m,
                ground: [Some(16); 4],
                progress: (self.m.position[2] / 100.0) as u32,
                button: (self.t + 13 * self.k as u64) % 60 == 0,
                ..Default::default()
            }
        }

        fn drive(&mut self, effects: &[Effect]) {
            for e in effects {
                self.log.push((self.t, *e));
                self.acts.start(*e);
            }
            self.m = self.acts.step(&self.m, true).unwrap_or(self.m);
            for i in 0..3 {
                self.m.position[i] += self.m.velocity[i] * TICK_S;
            }
            self.t += 1;
        }
    }

    /// Runs three cars; `schedule(i)` says who gets the processor at step `i`.
    fn race(ticks: u64, schedule: impl Fn(u64) -> usize) -> Vec<Vec<(u64, Effect)>> {
        let mut l = Lockstep::new(Game::new(3, 9).with_items(Vec::new(), None));
        let mut cars: Vec<Car> = (0..3).map(Car::new).collect();
        let mut waiting = [false; 3];
        let mut i = 0;
        while cars.iter().any(|c| c.t < ticks) {
            let k = schedule(i) % 3;
            i += 1;
            if cars[k].t >= ticks {
                continue;
            }
            if !waiting[k] {
                l.report(k, cars[k].state());
            }
            waiting[k] = !l.ready(k);
            if !waiting[k] {
                let mut e = Vec::new();
                l.take_effects(k, &mut e);
                cars[k].drive(&e);
            }
        }
        cars.into_iter().map(|c| c.log).collect()
    }

    #[test]
    fn thread_scheduling_changes_nothing() {
        let even = race(6000, |i| i as usize);
        assert!(even.iter().all(|c| !c.is_empty()), "everyone gets effects");
        assert_eq!(even, race(6000, |i| 2 - i as usize % 3));
        assert_eq!(even, race(6000, |i| crate::rng::mix(3, i) as usize % 3));
        // One runs ahead as far as it may.
        assert_eq!(even, race(6000, |i| if i % 8 < 6 { 0 } else { i as usize }));
    }

    #[test]
    fn a_missing_player_does_not_stop_the_others() {
        let mut l = Lockstep::new(Game::new(2, 1).with_items(Vec::new(), None));
        let car = Car::new(0);
        for _ in 0..DELAY {
            l.report(0, car.state());
            assert!(l.ready(0));
        }
        l.report(0, car.state());
        assert!(!l.ready(0), "waits for player 2");
        l.drop_missing(0);
        assert!(l.ready(0));
        for _ in 0..100 {
            l.report(0, car.state());
            assert!(l.ready(0));
        }
        let t = l.tick;
        l.report(1, Car::new(1).state());
        assert_eq!((l.links[1].on, l.links[1].next), (true, t + 1), "joins where the others are");
        l.report(0, car.state());
        assert_eq!(l.tick, t + 1);
    }

    #[test]
    fn a_match_starts_again_when_everyone_restarts() {
        let mut l = Lockstep::new(Game::new(2, 1).with_items(Vec::new(), None));
        let done = PlayerTick { finish_ms: Some(1000), ..Car::new(0).state() };
        for _ in 0..10 {
            l.report(0, done);
            l.report(1, done);
        }
        assert_eq!(l.view().over, Some(End::Finished));
        assert_eq!(l.take_events().last(), Some(&Event::Over(End::Finished)));
        l.restart(0);
        assert_eq!(l.view().over, Some(End::Finished), "player 2 is still there");
        l.restart(1);
        assert_eq!((l.view().over, l.tick), (None, 0));
        l.report(0, Car::new(0).state());
        assert_eq!(l.tick, 0, "the start waits for both");
        l.report(1, Car::new(1).state());
        assert_eq!(l.tick, 1);
    }

    #[test]
    fn a_closed_simulation_ends_as_left() {
        let mut l = Lockstep::new(Game::new(2, 1).with_items(Vec::new(), None));
        l.report(0, PlayerTick { finish_ms: Some(1000), ..Car::new(0).state() });
        l.report(1, Car::new(1).state());
        assert_eq!(l.view().over, None);
        l.close(1);
        l.report(0, PlayerTick { finish_ms: Some(1000), ..Car::new(0).state() });
        assert_eq!(l.view().over, Some(End::Finished));
        l.restart(0);
        assert_eq!(l.view().over, None);
    }

    #[test]
    fn effects_come_after_the_delay() {
        let car = Car { t: 1, ..Car::new(0) };
        let after_checkpoint = PlayerTick { progress: 1, ..car.state() };
        // The first seed that deals a boost at the first checkpoint.
        let mut l = (0..200)
            .map(|seed| {
                let mut l = Lockstep::new(Game::new(1, seed).with_items(Vec::new(), None));
                l.report(0, car.state());
                l.report(0, after_checkpoint);
                l
            })
            .find(|l| l.view().cars[0].hand == Some(Item::Boost))
            .expect("one seed in ten");
        let mut e = Vec::new();
        l.report(0, PlayerTick { button: true, ..after_checkpoint });
        l.take_effects(0, &mut e);
        for _ in 0..DELAY {
            assert!(e.is_empty());
            l.report(0, after_checkpoint);
            l.take_effects(0, &mut e);
        }
        assert_eq!(e.len(), 1);
    }
}
