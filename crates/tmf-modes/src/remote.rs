//! Players on other machines. Their states come at a lower rate than the ticks, late, twice, out of order or not at all;
//! [`Remote`] makes of them what [`crate::Game::tick`] takes: everyone at the same tick. The host runs the game some
//! ticks behind its clock, so that the states of most players are there.

use std::collections::VecDeque;

use crate::math;
use crate::{PlayerTick, TICK_S};
use tmf_scene::CarMotion;

/// A car whose states stop coming drives straight on for so long; after that it is missing.
pub const LEAD_TICKS: u64 = 12;
/// States kept per player.
const KEEP: usize = 64;

#[derive(Clone, Debug, Default)]
struct Link {
    /// In the order of their ticks.
    states: VecDeque<(u64, PlayerTick)>,
    /// Tick asked for last.
    given: Option<u64>,
    /// A press that arrived after its tick had been given.
    button: bool,
}

#[derive(Clone, Debug)]
pub struct Remote {
    links: Vec<Link>,
}

fn sound(m: &CarMotion) -> bool {
    m.position.iter().chain(&m.rotation).chain(&m.velocity).chain(&m.angular_velocity).all(|v| v.is_finite() && v.abs() < 1e6)
}

impl Remote {
    pub fn new(players: usize) -> Remote {
        Remote { links: vec![Link::default(); players] }
    }

    /// The state of player `k` at `tick` of the race. `button`: pressed since the player's previous state. A state that
    /// is there already counts once, one with impossible numbers not at all.
    pub fn push(&mut self, k: usize, tick: u64, p: PlayerTick) {
        let Some(l) = self.links.get_mut(k).filter(|_| sound(&p.motion)) else { return };
        let i = l.states.partition_point(|(t, _)| *t < tick);
        if l.states.get(i).is_some_and(|(t, _)| *t == tick) {
            return;
        }
        l.button |= p.button && l.given.is_some_and(|g| tick <= g);
        l.states.insert(i, (tick, p));
        if l.states.len() > KEEP {
            l.states.pop_front();
        }
    }

    /// Player `k` starts again or is back.
    pub fn clear(&mut self, k: usize) {
        if let Some(l) = self.links.get_mut(k) {
            *l = Link::default();
        }
    }

    /// Everyone at `tick`, which only grows. `None`: not there yet, or missing for longer than [`LEAD_TICKS`].
    pub fn at(&mut self, tick: u64) -> Vec<Option<PlayerTick>> {
        self.links.iter_mut().map(|l| l.at(tick)).collect()
    }
}

impl Link {
    fn at(&mut self, tick: u64) -> Option<PlayerTick> {
        let new = |t: u64| t <= tick && self.given.is_none_or(|g| t > g);
        let button = self.states.iter().any(|(t, p)| p.button && new(*t));
        self.button |= button;
        self.given = Some(tick);
        while self.states.get(1).is_some_and(|(t, _)| *t <= tick) {
            self.states.pop_front();
        }
        let (t0, a) = self.states.front().copied().filter(|(t, _)| *t <= tick)?;
        let age = tick - t0;
        let motion = match self.states.get(1) {
            Some((t1, b)) => between(&a, b, age as f32 / (t1 - t0) as f32, (t1 - t0) as f32 * TICK_S),
            None if age <= LEAD_TICKS => {
                let way = math::scale(a.motion.velocity, age as f32 * TICK_S);
                CarMotion { position: math::add(a.motion.position, way), ..a.motion }
            }
            None => return None,
        };
        Some(PlayerTick { motion, button: std::mem::take(&mut self.button), ..a })
    }
}

/// `dt`: seconds from `a` to `b`. A respawn or a portal in between is not driven through: the car stays until `b`.
fn between(a: &PlayerTick, b: &PlayerTick, share: f32, dt: f32) -> CarMotion {
    let (m, n) = (&a.motion, &b.motion);
    let fastest = math::length(m.velocity).max(math::length(n.velocity));
    if a.respawns != b.respawns || math::distance(m.position, n.position) > 1.5 * fastest * dt + 2.0 {
        return *m;
    }
    let mix = |x: [f32; 3], y: [f32; 3]| math::add(x, math::scale(math::sub(y, x), share));
    // The nearer of the two quaternions of the same rotation.
    let sign = if m.rotation.iter().zip(&n.rotation).map(|(x, y)| x * y).sum::<f32>() < 0.0 { -1.0 } else { 1.0 };
    let q: [f32; 4] = std::array::from_fn(|i| m.rotation[i] + (sign * n.rotation[i] - m.rotation[i]) * share);
    let l = q.iter().map(|v| v * v).sum::<f32>().sqrt();
    CarMotion {
        position: mix(m.position, n.position),
        rotation: if l > 1e-3 { q.map(|v| v / l) } else { m.rotation },
        velocity: mix(m.velocity, n.velocity),
        angular_velocity: mix(m.angular_velocity, n.angular_velocity),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::items::Item;
    use crate::{Event, Game, Outcome};

    fn car(tick: u64, v: f32) -> PlayerTick {
        let motion = CarMotion { position: [0.0, 0.5, v * tick as f32 * TICK_S], rotation: [0.0, 0.0, 0.0, 1.0], velocity: [0.0, 0.0, v], ..Default::default() };
        PlayerTick { motion, ground: [Some(16); 4], ..Default::default() }
    }

    #[test]
    fn states_come_mixed_up_twice_and_with_gaps() {
        let mut r = Remote::new(1);
        for t in [6, 0, 3, 3, 12, 9, 0] {
            r.push(0, t, car(t, 60.0));
        }
        for t in 0..=12 + LEAD_TICKS {
            let p = r.at(t)[0].unwrap();
            assert!((p.motion.position[2] - 0.6 * t as f32).abs() < 1e-3, "tick {t}: {:?}", p.motion);
        }
        assert_eq!(r.at(13 + LEAD_TICKS), [None]);
        r.push(0, 40, car(40, 60.0));
        assert!((r.at(39)[0].unwrap().motion.position[2] - 23.4).abs() < 1e-3, "the gap is bridged");
        let mut r = Remote::new(1);
        r.push(0, 40, car(40, 60.0));
        assert_eq!((r.at(39)[0].is_some(), r.at(40)[0].is_some()), (false, true));
    }

    #[test]
    fn a_press_counts_once_also_when_it_comes_late() {
        let mut r = Remote::new(1);
        let press = |t| PlayerTick { button: true, ..car(t, 60.0) };
        r.push(0, 0, car(0, 60.0));
        r.push(0, 5, press(5));
        let pressed = |r: &mut Remote, t: u64| r.at(t)[0].is_some_and(|p| p.button);
        assert_eq!((0..10).filter(|t| pressed(&mut r, *t)).collect::<Vec<_>>(), [5]);
        r.push(0, 5, press(5));
        r.push(0, 8, press(8));
        assert_eq!((10..15).filter(|t| pressed(&mut r, *t)).collect::<Vec<_>>(), [10]);
        // Between two asked ticks.
        r.push(0, 17, press(17));
        r.push(0, 18, car(18, 60.0));
        assert!(pressed(&mut r, 20));
    }

    #[test]
    fn a_respawn_is_not_driven_and_nonsense_is_dropped() {
        let mut r = Remote::new(1);
        r.push(0, 0, car(500, 60.0));
        r.push(0, 4, PlayerTick { respawns: 1, ..car(0, 0.0) });
        assert_eq!(r.at(3)[0].unwrap().motion, car(500, 60.0).motion);
        assert_eq!(r.at(4)[0].unwrap().motion.position[2], 0.0);
        r.push(0, 5, PlayerTick { motion: CarMotion { velocity: [f32::NAN; 3], ..Default::default() }, ..Default::default() });
        r.push(7, 5, car(5, 1.0));
        assert_eq!(r.at(5)[0].unwrap().motion.position[2], 0.0);
    }

    #[test]
    fn the_game_runs_on_thirty_states_a_second() {
        let mut g = Game::new(2, 1).with_items(vec![[0.0, 0.0, 40.0]], None);
        let mut r = Remote::new(2);
        let mut events = Vec::new();
        for t in 0..150u64 {
            // Player 1 sends every third tick and loses some; nobody hears of player 2 after the start.
            if t % 3 == 0 && t % 21 != 0 {
                r.push(0, t, car(t, 60.0));
            }
            if t < 5 {
                r.push(1, t, car(0, 0.0));
            }
            if let Some(due) = t.checked_sub(6) {
                let mut out = Outcome::default();
                g.tick(&r.at(due), &mut out);
                events.extend(out.events);
            }
        }
        let got: Vec<Item> = events.iter().filter_map(|e| if let Event::Got { player: 0, item } = e { Some(*item) } else { None }).collect();
        assert_eq!((got.len(), events.len()), (1, 1), "{events:?}");
    }
}
