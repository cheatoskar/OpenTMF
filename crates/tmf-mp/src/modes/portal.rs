//! Portals the players place (`tmf_modes::portals`). One message in both directions: a [`Change`]. The server fills in
//! whose it is and answers either everybody or, when it refuses, only the one who asked.

use super::{Out, ServerMode, Setup};
use crate::state::Stamped;
use crate::walls::Solid;
use crate::wire::{Wire, WireError};
use crate::MAX_PLAYERS;
use std::sync::Arc;
use tmf_modes::portals::{self, Answer, Board, Change};

pub fn start(s: &Setup) -> Box<dyn ServerMode> {
    // Checked when the track was read; one that is damaged after all has no fixed ones.
    let board = Board::new(portals::parse(s.course.portals()).unwrap_or_default()).with_options(&s.options.portal);
    let p = Portals { board, cars: [None; MAX_PLAYERS], walls: s.walls.clone() };
    p.open();
    Box::new(p)
}

struct Portals {
    board: Board,
    /// Where the cars are, by their last states.
    cars: [Option<[f32; 3]>; MAX_PLAYERS],
    /// Projectiles go through the same portals.
    walls: Option<Arc<Solid>>,
}

impl Portals {
    fn open(&self) {
        if let Some(w) = &self.walls {
            w.set_gates(self.board.pairs().collect());
        }
    }
}

impl ServerMode for Portals {
    fn leave(&mut self, player: u8, gone: bool, out: &mut Out) {
        // Who only lost the connection finds the own gates again.
        if gone {
            out.all.extend(self.board.leave(player).iter().map(|c| c.to_bytes().to_vec()));
            self.cars[usize::from(player)] = None;
            self.open();
        }
    }

    fn state(&mut self, player: u8, s: &Stamped, _: u64) {
        self.cars[usize::from(player)] = Some(s.pose.position);
    }

    fn message(&mut self, player: u8, data: &[u8], now_ms: u64, out: &mut Out) -> Wire<()> {
        let asked = Change { owner: player, ..Change::from_bytes(data).ok_or(WireError::Range)? };
        let Some(car) = self.cars[usize::from(player)] else { return Ok(()) };
        // Without the track's geometry; the clients look themselves whether there is a wall.
        let answer = self.board.ask(&asked, car, now_ms, |_| true);
        self.open();
        match answer {
            Answer::All(c) => out.all.push(c.to_bytes().to_vec()),
            Answer::Owner(c, _) => out.one.push((player, c.to_bytes().to_vec())),
        }
        Ok(())
    }

    fn news(&self) -> Vec<Vec<u8>> {
        self.board.changes().map(|c| c.to_bytes().to_vec()).collect()
    }
}

/// A client's request, or what the server said.
pub fn read(data: &[u8]) -> Wire<Change> {
    Change::from_bytes(data).ok_or(WireError::Range)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flow::Mode;
    use crate::state::CarPose;
    use tmf_modes::objects::Course;
    use tmf_modes::options::Options;
    use tmf_modes::portals::Gate;

    #[test]
    fn a_gate_reaches_everybody_and_a_late_one_and_goes_with_its_owner() {
        let course = Course::default();
        let setup = |options| Setup { session: Mode::Coop, course: &course, options, start_ms: 0, seed: 1, walls: None };
        let mut o = Options::default();
        o.portal.distance = 300;
        let mut m = start(&setup(o));
        let gate = Gate::new([0.0, 2.0, 50.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]).unwrap();
        // Claims to be somebody else.
        let ask = |tick| Change { owner: 9, slot: 0, tick, gate: Some(gate) }.to_bytes();
        let mut out = Out::default();
        m.message(2, &ask(1), 10, &mut out).unwrap();
        assert_eq!(out, Out::default(), "nobody knows yet where the car is");
        m.state(2, &Stamped { pose: CarPose::default(), ..Default::default() }, 10);
        m.message(2, &ask(2), 10, &mut out).unwrap();
        let said = read(&out.all[0]).unwrap();
        assert_eq!((said.owner, said.gate), (2, Some(gate)));
        assert_eq!(m.news(), out.all);
        out = Out::default();
        m.state(3, &Stamped { pose: CarPose { position: [0.0, 0.0, 5000.0], ..Default::default() }, ..Default::default() }, 10);
        m.message(3, &ask(1), 10, &mut out).unwrap();
        assert!(out.all.is_empty() && out.one.len() == 1 && read(&out.one[0].1).unwrap().gate.is_none(), "too far away");
        out = Out::default();
        m.leave(2, false, &mut out);
        assert!(out.all.is_empty());
        m.leave(2, true, &mut out);
        assert_eq!(read(&out.all[0]).unwrap().gate, None);
        assert!(m.news().is_empty());
        // 100 m away: the options of the game count here too.
        for (reach, stands) in [(300, true), (20, false)] {
            let mut o = Options::default();
            o.portal.distance = reach;
            let mut m = start(&setup(o));
            m.state(2, &Stamped { pose: CarPose { position: [0.0, 0.0, -50.0], ..Default::default() }, ..Default::default() }, 10);
            m.message(2, &ask(1), 10, &mut Out::default()).unwrap();
            assert_eq!(!m.news().is_empty(), stands);
        }
    }
}
