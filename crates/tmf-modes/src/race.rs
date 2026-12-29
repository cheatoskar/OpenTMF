//! Where everyone is in the race: progress, places, finish, and who has left.

use crate::math::{self, V3};
use crate::{End, PlayerTick, TICK_S};

#[derive(Clone, Debug, Default)]
pub struct Seat {
    pub now: Option<PlayerTick>,
    /// Position one tick ago; the current one after a jump (respawn, pause), so nobody is hit along the way.
    pub before: V3,
    /// The car did not drive here: first tick, respawn or a gap.
    pub jumped: bool,
    /// It is somewhere else without a respawn or a gap: through a portal.
    pub ported: bool,
    /// A checkpoint or lap line was passed in this tick.
    pub passed: bool,
    pub progress: u32,
    /// Tick at which `progress` was reached.
    pub reached: u64,
    pub respawns: u32,
    pub respawned: bool,
    pub finish: Option<u32>,
    pub left: bool,
}

impl Seat {
    /// Still driving for a result.
    pub fn racing(&self) -> bool {
        !self.left && self.finish.is_none()
    }

    pub fn position(&self) -> Option<V3> {
        self.now.map(|p| p.motion.position)
    }
}

#[derive(Clone, Debug)]
pub struct Race {
    pub tick: u64,
    pub seats: Vec<Seat>,
    /// Items are played: the button is theirs.
    pub items: bool,
}

impl Race {
    pub fn new(players: usize) -> Race {
        Race { tick: 0, seats: vec![Seat::default(); players], items: false }
    }

    pub fn observe(&mut self, players: &[Option<PlayerTick>]) {
        for (k, s) in self.seats.iter_mut().enumerate() {
            let Some(p) = players.get(k).copied().flatten() else {
                (s.now, s.passed, s.respawned, s.ported) = (None, false, false, false);
                continue;
            };
            let at = p.motion.position;
            let first = s.now.is_none();
            s.respawned = !first && p.respawns != s.respawns;
            // Three times the way of one tick plus 2 m: more than that is not driving.
            let reach = 3.0 * TICK_S * math::length(p.motion.velocity) + 2.0;
            s.jumped = match s.position() {
                Some(b) => s.respawned || math::distance(b, at) > reach,
                None => true,
            };
            s.ported = s.jumped && !first && !s.respawned;
            s.before = s.position().filter(|_| !s.jumped).unwrap_or(at);
            s.passed = p.progress > s.progress;
            if s.passed {
                (s.progress, s.reached) = (p.progress, self.tick);
            }
            s.respawns = p.respawns;
            s.finish = s.finish.or(p.finish_ms);
            s.now = Some(p);
        }
    }

    pub fn restart(&mut self, k: usize) {
        if let Some(s) = self.seats.get_mut(k) {
            *s = Seat { left: s.left, ..Seat::default() };
        }
    }

    fn ahead(&self, a: usize, b: usize) -> bool {
        let (a, b) = (&self.seats[a], &self.seats[b]);
        match (a.finish, b.finish) {
            (Some(x), Some(y)) => x < y,
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => a.progress > b.progress || a.progress == b.progress && a.reached < b.reached,
        }
    }

    /// Place of player `k` from 1; level players share it.
    pub fn place(&self, k: usize) -> usize {
        1 + (0..self.seats.len()).filter(|&j| j != k && !self.seats[j].left && self.ahead(j, k)).count()
    }

    pub fn present(&self) -> usize {
        self.seats.iter().filter(|s| !s.left).count()
    }

    /// `least`: so many have to arrive (or still be driving) for a result.
    pub fn end(&self, least: usize) -> Option<End> {
        if self.seats.iter().filter(|s| !s.left || s.finish.is_some()).count() < least {
            return Some(End::Abandoned);
        }
        self.seats.iter().all(|s| !s.racing()).then_some(End::Finished)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_scene::CarMotion;

    fn at(z: f32, progress: u32) -> Option<PlayerTick> {
        let motion = CarMotion { position: [0.0, 0.0, z], rotation: [0.0, 0.0, 0.0, 1.0], velocity: [0.0, 0.0, 50.0], ..Default::default() };
        Some(PlayerTick { motion, progress, ..Default::default() })
    }

    #[test]
    fn places_follow_checkpoints_then_the_earlier_passage() {
        let mut r = Race::new(3);
        r.observe(&[at(0.0, 0), at(0.0, 0), at(0.0, 0)]);
        assert_eq!([r.place(0), r.place(1), r.place(2)], [1, 1, 1], "level at the start");
        r.tick = 1;
        r.observe(&[at(0.5, 0), at(0.5, 1), at(0.5, 1)]);
        assert_eq!([r.place(0), r.place(1), r.place(2)], [3, 1, 1], "the same tick is the same place");
        r.tick = 2;
        r.observe(&[at(1.0, 1), at(1.0, 1), at(1.0, 2)]);
        assert_eq!([r.place(0), r.place(1), r.place(2)], [3, 2, 1]);
        r.seats[2].left = true;
        assert_eq!([r.place(0), r.place(1)], [2, 1], "who left takes no place");
    }

    #[test]
    fn a_jump_leaves_no_path() {
        let mut r = Race::new(1);
        r.observe(&[at(0.0, 0)]);
        assert!(r.seats[0].jumped);
        r.observe(&[at(0.5, 0)]);
        assert_eq!((r.seats[0].before[2], r.seats[0].jumped), (0.0, false));
        r.observe(&[at(200.0, 0)]);
        assert_eq!((r.seats[0].before[2], r.seats[0].jumped), (200.0, true));
        r.observe(&[None]);
        r.observe(&[at(200.5, 0)]);
        assert!(r.seats[0].jumped, "after a gap as well");
    }
}
