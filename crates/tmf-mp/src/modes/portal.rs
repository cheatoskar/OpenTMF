//! Portals the players place (`tmf_modes::portals`). One message in both directions: a [`Change`]. The server fills in
//! whose it is and answers either everybody or, when it refuses, only the one who asked. Who starts anew loses the own
//! ones and gets none before the start signal: the server sees both by the run counter of the states and by the word of
//! the start.

use super::{Out, ServerMode, Setup};
use crate::state::Stamped;
use crate::walls::Solid;
use crate::wire::{Wire, WireError};
use crate::MAX_PLAYERS;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tmf_modes::cubes::Placed;
use tmf_modes::portals::{self, Answer, Board, Change};

/// Between two computers' clocks (ms).
const EARLY_MS: u64 = 100;

pub fn start(s: &Setup) -> Box<dyn ServerMode> {
    // Checked when the track was read; one that is damaged after all has no fixed ones.
    let board = Board::new(portals::parse(s.course.portals()).unwrap_or_default()).with_options(&s.options.portal);
    let p = Portals { board: Arc::new(Mutex::new(board)), cars: [None; MAX_PLAYERS], runs: [Start::default(); MAX_PLAYERS], start_ms: s.start_ms, gone: Vec::new(), walls: s.walls.clone() };
    p.open();
    Box::new(p)
}

/// What is known of a player's current run. States and the word of the start take different ways and may come in any order.
#[derive(Clone, Copy, Default)]
struct Start {
    /// Low byte of the run counter.
    run: Option<u8>,
    /// When the clock of the last started run began.
    began_ms: u64,
    /// The start signal, until it is there.
    go_ms: Option<u64>,
}

struct Portals {
    /// Cubes go through them as well.
    board: Placed,
    /// Where the cars are, by their last states.
    cars: [Option<[f32; 3]>; MAX_PLAYERS],
    runs: [Start; MAX_PLAYERS],
    /// Nobody starts before the race does.
    start_ms: u64,
    /// Changes the others do not know yet.
    gone: Vec<Change>,
    /// Projectiles go through the same portals.
    walls: Option<Arc<Solid>>,
}

impl Portals {
    fn lock(&self) -> MutexGuard<'_, Board> {
        self.board.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn open(&self) {
        if let Some(w) = &self.walls {
            w.set_gates(self.lock().pairs().collect());
        }
    }

    fn new_run(&mut self, player: u8, run: u8) {
        let r = &mut self.runs[usize::from(player)];
        if r.run.replace(run) == Some(run) {
            return;
        }
        r.go_ms = None;
        let gone = self.lock().restart(player);
        if !gone.is_empty() {
            self.gone.extend(gone);
            self.open();
        }
    }

    fn tell(&mut self, out: &mut Out) {
        out.all.extend(self.gone.drain(..).map(|c| c.to_bytes().to_vec()));
    }
}

impl ServerMode for Portals {
    fn leave(&mut self, player: u8, gone: bool, out: &mut Out) {
        // Who only lost the connection finds the own gates again.
        if gone {
            out.all.extend(self.lock().leave(player).iter().map(|c| c.to_bytes().to_vec()));
            self.cars[usize::from(player)] = None;
            self.runs[usize::from(player)] = Start::default();
            self.open();
        }
    }

    fn state(&mut self, player: u8, s: &Stamped, _: u64) {
        let i = usize::from(player);
        self.cars[i] = Some(s.pose.position);
        // One from before the start may come after the word of it.
        if s.at_ms >= self.runs[i].began_ms {
            self.new_run(player, s.run);
        }
    }

    fn run_started(&mut self, player: u8, run: u16, start_ms: u64, out: &mut Out) {
        self.new_run(player, run as u8);
        let r = &mut self.runs[usize::from(player)];
        (r.began_ms, r.go_ms) = (start_ms, Some(start_ms.max(self.start_ms)));
        self.tell(out);
    }

    fn tick(&mut self, _: u64, out: &mut Out) {
        self.tell(out);
    }

    fn message(&mut self, player: u8, data: &[u8], now_ms: u64, out: &mut Out) -> Wire<()> {
        self.tell(out);
        if self.runs[usize::from(player)].go_ms.take_if(|go| now_ms + EARLY_MS >= *go).is_some() {
            self.lock().go(player);
        }
        let asked = Change { owner: player, ..Change::from_bytes(data).ok_or(WireError::Range)? };
        let Some(car) = self.cars[usize::from(player)] else { return Ok(()) };
        // Without the track's geometry; the clients look themselves whether there is a wall.
        let answer = self.lock().ask(&asked, car, now_ms, |_| true);
        self.open();
        match answer {
            Answer::All(c) => out.all.push(c.to_bytes().to_vec()),
            Answer::Owner(c, _) => out.one.push((player, c.to_bytes().to_vec())),
        }
        Ok(())
    }

    fn board(&self) -> Option<Placed> {
        Some(self.board.clone())
    }

    fn news(&self) -> Vec<Vec<u8>> {
        self.lock().changes().map(|c| c.to_bytes().to_vec()).collect()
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
        let setup = |options| Setup { session: Mode::Coop, course: &course, options, start_ms: 0, seed: 1, stadium: false, walls: None, teams: None };
        let mut o = Options::default();
        o.portal.distance = 300;
        let mut m = start(&setup(o));
        for player in [2, 3] {
            m.run_started(player, 0, 0, &mut Out::default());
        }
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
            m.run_started(2, 0, 0, &mut Out::default());
            m.state(2, &Stamped { pose: CarPose { position: [0.0, 0.0, -50.0], ..Default::default() }, ..Default::default() }, 10);
            m.message(2, &ask(1), 10, &mut Out::default()).unwrap();
            assert_eq!(!m.news().is_empty(), stands);
        }
    }

    #[test]
    fn a_new_run_has_no_gates_and_gets_none_before_its_start() {
        let course = Course::default();
        let mut m = start(&Setup { session: Mode::TimeAttack, course: &course, options: Options::default(), start_ms: 1000, seed: 1, stadium: false, walls: None, teams: None });
        let state = |run, at_ms, respawns| Stamped { at_ms, run, respawns, ..Default::default() };
        let ask = |slot, tick| Change { owner: 0, slot, tick, gate: Gate::new([20.0 * f32::from(slot), 2.0, 30.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]).ok() }.to_bytes();
        // Whether it stands now, and what the others are told.
        fn shot(m: &mut Box<dyn ServerMode>, data: &[u8], now: u64) -> (bool, Vec<Change>) {
            let mut out = Out::default();
            m.message(2, data, now, &mut out).unwrap();
            let one = out.one.iter().map(|(_, c)| read(c).unwrap());
            assert!(one.clone().all(|c| c.gate.is_none()));
            (one.count() == 0, out.all.iter().map(|c| read(c).unwrap()).collect())
        }
        // The countdown of the race, also for who claims to have started.
        m.state(2, &state(7, 500, 0), 500);
        assert!(!shot(&mut m, &ask(0, 1), 600).0);
        m.run_started(2, 7, 0, &mut Out::default());
        assert!(!shot(&mut m, &ask(0, 2), 700).0);
        assert!(shot(&mut m, &ask(0, 3), 1000).0 && shot(&mut m, &ask(1, 4), 1100).0);
        // Back at a checkpoint they stay.
        m.state(2, &state(7, 1200, 1), 1200);
        assert_eq!(m.news().len(), 2);
        // A restart, seen by the states of its countdown.
        m.state(2, &state(8, 3000, 1), 3000);
        assert!(m.news().is_empty());
        let mut out = Out::default();
        m.tick(3010, &mut out);
        assert_eq!(out.all.iter().map(|c| read(c).unwrap()).map(|c| (c.owner, c.slot, c.gate)).collect::<Vec<_>>(), [(2, 0, None), (2, 1, None)]);
        assert!(!shot(&mut m, &ask(0, 5), 3100).0);
        m.run_started(2, 8, 5000, &mut Out::default());
        assert!(!shot(&mut m, &ask(0, 6), 4800).0 && shot(&mut m, &ask(0, 7), 5000).0);
        // The word of the start before any state of it, and an old state after that.
        let mut out = Out::default();
        m.run_started(2, 9, 6000, &mut out);
        assert_eq!((out.all.len(), m.news().len()), (1, 0));
        assert_eq!(shot(&mut m, &ask(1, 8), 6010).1.len(), 1);
        m.state(2, &state(8, 5990, 1), 6020);
        m.state(2, &state(9, 6030, 1), 6030);
        assert_eq!(m.news().len(), 1, "of this run");
    }
}
