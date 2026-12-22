//! Hot seat match, ported from `CTrackManiaRace2PTurnBased` (`docs/befund-splitscreen-modi.md`, section 7; addresses of
//! the Nations exe). Every player has a stock of 1.0 (`RangeTimeLeft` on the player's card). The last player of the
//! ranking with stock left drives until they overtake somebody or their stock is empty.

use std::collections::VecDeque;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Each player's pure driving time is limited.
    #[default]
    Time,
    /// Each player's number of runs is limited.
    Tries,
}

/// Settings of `FrameHotSeatCreate`; defaults of analysis of the original executable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Setup {
    pub mode: Mode,
    pub time_limit_ms: u32,
    pub rounds: u32,
}

impl Default for Setup {
    fn default() -> Self {
        Self { mode: Mode::Time, time_limit_ms: 300_000, rounds: 5 }
    }
}

impl Setup {
    /// "5:00", as the entry shows it.
    pub fn time_limit_text(&self) -> String {
        let s = self.time_limit_ms / 1000;
        format!("{}:{:02}", s / 60, s % 60)
    }

    /// Takes a typed limit: "m:ss" or whole minutes. Zero and unreadable text keep the old value.
    pub fn set_time_limit(&mut self, text: &str) {
        let (m, s) = text.split_once(':').unwrap_or((text, "0"));
        let ms = || m.parse::<u32>().ok()?.checked_mul(60)?.checked_add(s.parse().ok().filter(|s| *s < 60)?)?.checked_mul(1000);
        if let Some(ms) = ms().filter(|ms| *ms > 0) {
            self.time_limit_ms = ms;
        }
    }

    pub fn set_rounds(&mut self, text: &str) {
        if let Some(n) = text.parse::<u32>().ok().filter(|n| *n > 0) {
            self.rounds = n;
        }
    }

    /// Line of `party-seats.txt`; the original keeps the three values in the profile.
    pub fn to_line(self) -> String {
        let mode = if self.mode == Mode::Time { "time" } else { "tries" };
        format!("hotseat.setup={mode}\t{}\t{}\n", self.time_limit_ms, self.rounds)
    }

    /// Reads [`Setup::to_line`] from the file's text; anything unreadable gives the defaults.
    pub fn from_text(text: &str) -> Setup {
        let read = || {
            let mut f = text.lines().find_map(|l| l.strip_prefix("hotseat.setup="))?.split('\t');
            let mode = if f.next()? == "tries" { Mode::Tries } else { Mode::Time };
            let time_limit_ms = f.next()?.parse().ok().filter(|n| *n > 0)?;
            let rounds = f.next()?.trim().parse().ok().filter(|n| *n > 0)?;
            Some(Setup { mode, time_limit_ms, rounds })
        };
        read().unwrap_or_default()
    }
}

/// Message boxes of the match, shown one after the other; the race stands still under them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// "It's X turn to play!" (analysis of the original executable).
    Turn(usize),
    /// "X is eliminated!", with "Time expired!" in the time mode.
    Eliminated(usize),
}

/// What follows a finished run or an elimination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// The same player goes on at once, without a message.
    Again,
    /// Another player's turn, announced by a [`Message::Turn`].
    Change,
    /// Nobody but the leader has stock left.
    Over,
}

pub struct HotSeat {
    pub players: Vec<String>,
    /// The tracks of the match.
    pub series: crate::playlists::Series,
    setup: Setup,
    stock: Vec<f32>,
    best: Vec<Option<u32>>,
    /// Replay of each player's best run, for the others' ghosts.
    runs: Vec<Option<Arc<Vec<u8>>>>,
    /// Player indices, the leader first.
    ranking: Vec<usize>,
    current: usize,
    /// Whose run is on the track: until the restart the last one's.
    driving: usize,
    messages: VecDeque<Message>,
    /// The turn's run is finished or cut off; the next one has not started yet.
    run_ended: bool,
    over: bool,
    /// Run before the last restart: the view still shows it until the restart arrives.
    stale_run: Option<u64>,
}

impl HotSeat {
    pub fn new(players: Vec<String>, setup: Setup) -> HotSeat {
        let n = players.len();
        let mut h = HotSeat {
            players,
            series: Default::default(),
            setup,
            stock: Vec::new(),
            best: Vec::new(),
            runs: Vec::new(),
            ranking: Vec::with_capacity(n),
            current: 0,
            driving: 0,
            messages: VecDeque::new(),
            run_ended: false,
            over: false,
            stale_run: None,
        };
        h.reset();
        h
    }

    /// The same players from the start ("Revenge"; analysis of the original executable). The ranking starts reversed, so the
    /// first player is the last and begins.
    pub fn reset(&mut self) {
        let n = self.players.len();
        self.stock = vec![1.0; n];
        self.best = vec![None; n];
        self.runs = vec![None; n];
        self.ranking = (0..n).rev().collect();
        self.current = 0;
        self.run_ended = false;
        self.over = false;
        self.messages = VecDeque::from([Message::Turn(0)]);
    }

    /// Driving time of the current run (analysis of the original executable); call it only while the race clock runs.
    pub fn drive(&mut self, ms: f32) {
        if self.setup.mode == Mode::Time && !self.run_ended && !self.over {
            self.charge(ms / self.setup.time_limit_ms as f32, 1.0);
        }
    }

    /// One try (analysis of the original executable). Stock of at most 1.5 tries before the deduction becomes 0.
    fn charge_try(&mut self) {
        if self.setup.mode == Mode::Tries {
            self.charge(1.0 / self.setup.rounds as f32, 1.5);
        }
    }

    fn charge(&mut self, cost: f32, needed: f32) {
        let s = &mut self.stock[self.current];
        *s = if cost * needed < *s { *s - cost } else { 0.0 };
    }

    /// The player restarts the run. `false`: not possible now (the run has ended or a message is open).
    pub fn restart(&mut self) -> bool {
        if self.run_ended || self.over || !self.messages.is_empty() {
            return false;
        }
        self.charge_try();
        true
    }

    /// "Give Up" in the race menu: out of the match (analysis of the original executable).
    pub fn give_up(&mut self) {
        self.stock[self.current] = 0.0;
    }

    /// `true` once when the current player's stock has run out: the run is cut off and does not count
    /// (analysis of the original executable).
    pub fn take_elimination(&mut self) -> bool {
        if self.run_ended || self.over || !self.messages.is_empty() || self.stock[self.current] > 0.0 {
            return false;
        }
        self.run_ended = true;
        self.messages.push_back(Message::Eliminated(self.current));
        true
    }

    /// The current run reached the finish. A time moves its player up only past slower ones, so on equal times the
    /// earlier one stays ahead.
    pub fn finish(&mut self, time_ms: u32, replay: Option<Arc<Vec<u8>>>) -> Next {
        self.run_ended = true;
        let p = self.current;
        if self.stock[p] > 0.0 && self.best[p].is_none_or(|b| time_ms < b) {
            self.best[p] = Some(time_ms);
            self.runs[p] = replay;
            let mut i = self.ranking.iter().position(|q| *q == p).unwrap_or(0);
            while i > 0 && self.best[self.ranking[i - 1]].is_none_or(|b| time_ms < b) {
                self.ranking.swap(i - 1, i);
                i -= 1;
            }
        }
        self.advance()
    }

    /// analysis of the original executable: the last of the ranking with stock left; reaching the leader ends the match.
    fn advance(&mut self) -> Next {
        let rank = (1..self.ranking.len()).rev().find(|i| self.stock[self.ranking[*i]] > 0.0).unwrap_or(0);
        let next = self.ranking[rank];
        let same = next == self.current;
        self.current = next;
        if rank == 0 {
            self.over = true;
            Next::Over
        } else if same {
            self.charge_try();
            self.run_ended = false;
            Next::Again
        } else {
            self.messages.push_back(Message::Turn(next));
            Next::Change
        }
    }

    pub fn message(&self) -> Option<&Message> {
        self.messages.front()
    }

    /// OK on the open message. `Some(Next::Again)` starts the announced player's run.
    pub fn confirm(&mut self) -> Option<Next> {
        match self.messages.pop_front()? {
            Message::Turn(_) => {
                self.run_ended = false;
                Some(Next::Again)
            }
            Message::Eliminated(_) => Some(self.advance()),
        }
    }

    pub fn mode(&self) -> Mode {
        self.setup.mode
    }

    pub fn over(&self) -> bool {
        self.over
    }

    /// Seat order: name, best time, stock left (0..=1).
    pub fn cards(&self) -> impl Iterator<Item = (&str, Option<u32>, f32)> {
        self.players.iter().zip(&self.best).zip(&self.stock).map(|((n, b), s)| (n.as_str(), *b, *s))
    }

    /// Ghosts for the current player: the others with stock left (analysis of the original executable), first the ones ahead, the
    /// next better one at the front (its time is the one the finish compares with, reference `nacht-2212/hs-13`, `hs-15`).
    pub fn ghosts(&self) -> Vec<(usize, &str, &Arc<Vec<u8>>)> {
        let own = self.ranking.iter().position(|p| *p == self.current).unwrap_or(0);
        let (ahead, behind) = (self.ranking[..own].iter().rev(), self.ranking[own + 1..].iter());
        ahead.chain(behind).filter(|p| self.stock[**p] > 0.0).filter_map(|p| Some((*p, self.players[*p].as_str(), self.runs[*p].as_ref()?))).collect()
    }

    /// Names, the leader first.
    pub fn ranking(&self) -> Vec<&str> {
        self.ranking.iter().map(|p| self.players[*p].as_str()).collect()
    }

    /// A restart of run `old_run` is sent, not yet seen.
    pub fn restart_sent(&mut self, old_run: u64) {
        self.stale_run = Some(old_run);
        self.driving = self.current;
    }

    /// Index of the player whose car is on the track.
    pub fn driving(&self) -> usize {
        self.driving
    }

    /// Whether what the view shows for run `run_id` belongs to the current turn.
    pub fn run_counts(&mut self, run_id: u64) -> bool {
        if self.stale_run == Some(run_id) {
            return false;
        }
        self.stale_run = None;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(n: usize, setup: Setup) -> HotSeat {
        let mut h = HotSeat::new((0..n).map(|i| format!("P{i}")).collect(), setup);
        assert_eq!(h.message(), Some(&Message::Turn(0)));
        assert_eq!(h.confirm(), Some(Next::Again));
        h
    }

    fn tries(rounds: u32) -> Setup {
        Setup { mode: Mode::Tries, rounds, ..Setup::default() }
    }

    fn stock(h: &HotSeat, p: usize) -> f32 {
        h.cards().nth(p).unwrap().2
    }

    #[test]
    fn defaults_are_the_originals() {
        let s = Setup::default();
        assert_eq!((s.mode, s.time_limit_text().as_str(), s.rounds), (Mode::Time, "5:00", 5));
    }

    #[test]
    fn first_round_goes_by_seat_for_two_to_eight_players() {
        for n in 2..=8 {
            let mut h = game(n, Setup::default());
            for p in 0..n {
                assert_eq!(h.current, p, "{n} players");
                // Everybody is faster than the one before, so everybody takes the lead at once.
                assert_eq!(h.finish(60_000 - p as u32, None), Next::Change);
                h.confirm();
            }
            // The slowest, the first player, is last now.
            assert_eq!(h.current, 0, "{n} players");
            assert_eq!(h.ranking()[0], format!("P{}", n - 1));
        }
    }

    #[test]
    fn last_player_drives_until_overtaking() {
        let mut h = game(3, Setup::default());
        for t in [50_000, 51_000, 52_000] {
            h.finish(t, None);
            h.confirm();
        }
        assert_eq!((h.current, h.ranking()), (2, vec!["P0", "P1", "P2"]));
        // Better, but still last; an equal time does not overtake either.
        assert_eq!(h.finish(51_500, None), Next::Again);
        assert_eq!(h.finish(51_000, None), Next::Again);
        assert_eq!((h.current, h.message()), (2, None));
        // Past both at once.
        assert_eq!(h.finish(49_000, None), Next::Change);
        assert_eq!((h.current, h.ranking()), (1, vec!["P2", "P0", "P1"]));
        assert_eq!(h.message(), Some(&Message::Turn(1)));
    }

    #[test]
    fn time_mode_counts_only_the_own_driving_time() {
        let mut h = game(2, Setup { time_limit_ms: 100_000, ..Setup::default() });
        h.drive(25_000.0);
        assert!(h.restart());
        assert_eq!((stock(&h, 0), stock(&h, 1)), (0.75, 1.0));
        h.finish(50_000, None);
        // Nothing runs between the finish and the next start.
        h.drive(10_000.0);
        assert_eq!((stock(&h, 0), stock(&h, 1)), (0.75, 1.0));
        h.confirm();
        h.drive(50_000.0);
        assert_eq!((stock(&h, 0), stock(&h, 1)), (0.75, 0.5));
    }

    #[test]
    fn empty_stock_cuts_the_run_off() {
        let mut h = game(3, Setup { time_limit_ms: 10_000, ..Setup::default() });
        h.drive(9_999.0);
        assert!(!h.take_elimination());
        h.drive(16.0);
        assert!(h.take_elimination() && !h.take_elimination());
        assert!(!h.restart());
        assert_eq!(h.message(), Some(&Message::Eliminated(0)));
        // The player without stock is skipped although last.
        assert_eq!(h.confirm(), Some(Next::Change));
        assert_eq!((h.current, h.message()), (1, Some(&Message::Turn(1))));
        assert_eq!(h.cards().next().unwrap().1, None);
    }

    #[test]
    fn a_finish_with_empty_stock_does_not_count() {
        let mut h = game(2, Setup { time_limit_ms: 10_000, ..Setup::default() });
        h.drive(10_000.0);
        h.finish(10_000, None);
        assert_eq!(h.cards().next().unwrap().1, None);
        assert_eq!(h.ranking(), ["P1", "P0"]);
    }

    #[test]
    fn restarts_cost_a_try() {
        for rounds in [1, 2, 3, 5, 10, 20] {
            let mut h = game(2, tries(rounds));
            h.drive(1e9);
            assert_eq!(stock(&h, 0), 1.0, "driving is free in this mode");
            for k in 1..rounds {
                assert!(h.restart());
                assert!(!h.take_elimination(), "{k} of {rounds}");
            }
            assert!(h.restart());
            assert!(h.take_elimination(), "{rounds} tries");
        }
    }

    #[test]
    fn two_tries_leave_half_a_bar_after_the_first_restart() {
        // References `nacht-2212/vs-06`, `vs-07`.
        let mut h = game(2, tries(2));
        assert!(h.restart() && !h.take_elimination());
        assert_eq!(stock(&h, 0), 0.5);
        assert!(h.restart() && h.take_elimination());
        assert_eq!(stock(&h, 0), 0.0);
    }

    #[test]
    fn overtaking_costs_no_try_but_going_on_does() {
        let mut h = game(2, tries(4));
        assert_eq!(h.finish(50_000, None), Next::Change);
        assert_eq!(stock(&h, 0), 1.0);
        h.confirm();
        assert_eq!(h.finish(51_000, None), Next::Again);
        assert_eq!((stock(&h, 0), stock(&h, 1)), (1.0, 0.75));
        assert_eq!(h.finish(49_000, None), Next::Change);
        assert_eq!((h.current, stock(&h, 1)), (0, 0.75));
    }

    #[test]
    fn last_try_used_up_by_a_finish_eliminates() {
        let mut h = game(3, tries(1));
        h.finish(50_000, None);
        h.confirm();
        h.finish(49_000, None);
        h.confirm();
        h.finish(48_000, None);
        h.confirm();
        assert_eq!(h.current, 0);
        assert_eq!(h.finish(50_500, None), Next::Again);
        assert!(h.take_elimination());
        assert_eq!((h.confirm(), h.current), (Some(Next::Change), 1));
    }

    #[test]
    fn match_ends_when_only_the_leader_has_stock() {
        for n in 2..=8 {
            let mut h = game(n, tries(3));
            h.finish(50_000, None);
            for left in (1..n).rev() {
                assert_eq!(h.confirm(), Some(Next::Again), "{n} players");
                assert_ne!(h.current, 0);
                h.give_up();
                assert!(h.take_elimination());
                let next = h.confirm();
                assert_eq!(next, Some(if left == 1 { Next::Over } else { Next::Change }));
            }
            assert!(h.over() && h.message().is_none());
            assert!(!h.restart() && !h.take_elimination());
            assert_eq!(h.ranking()[0], "P0");
            assert_eq!(stock(&h, 0), 1.0, "the leader keeps the rest");
        }
    }

    #[test]
    fn overtaking_an_eliminated_leader_wins_at_once() {
        let mut h = game(2, tries(5));
        h.finish(50_000, None);
        h.confirm();
        h.finish(49_000, None);
        h.confirm();
        h.give_up();
        assert!(h.take_elimination());
        assert_eq!(h.confirm(), Some(Next::Over));

        let mut h = game(2, tries(5));
        h.finish(50_000, None);
        h.stock[0] = 0.0;
        h.confirm();
        assert_eq!(h.finish(51_000, None), Next::Again);
        assert_eq!(h.finish(49_000, None), Next::Over);
        assert_eq!(h.ranking(), ["P1", "P0"]);
    }

    #[test]
    fn ghosts_are_the_others_with_stock_next_better_first() {
        let run = |n: u8| Some(Arc::new(vec![n]));
        let mut h = game(4, tries(5));
        for (p, t) in [(0, 40_000), (1, 60_000), (2, 50_000)] {
            assert_eq!(h.current, p);
            h.finish(t, run(p as u8));
            h.confirm();
        }
        // Nobody has a time worse than the fourth player's missing one.
        let names = |h: &HotSeat| h.ghosts().iter().map(|(_, n, r)| (n.to_string(), r[0])).collect::<Vec<_>>();
        assert_eq!(names(&h), [("P1".into(), 1), ("P2".into(), 2), ("P0".into(), 0)]);
        h.stock[2] = 0.0;
        assert_eq!(names(&h), [("P1".into(), 1), ("P0".into(), 0)]);
        // A slower run does not replace the ghost.
        h.finish(55_000, run(3));
        h.confirm();
        assert_eq!((h.current, h.finish(61_000, run(9))), (1, Next::Again));
        assert_eq!(h.runs[1], run(1));
        assert_eq!(names(&h), [("P3".into(), 3), ("P0".into(), 0)]);
    }

    #[test]
    fn revenge_starts_over() {
        let mut h = game(2, tries(5));
        h.finish(50_000, None);
        h.confirm();
        h.give_up();
        h.take_elimination();
        assert_eq!(h.confirm(), Some(Next::Over));
        h.reset();
        assert_eq!((h.message(), h.over()), (Some(&Message::Turn(0)), false));
        assert!(h.cards().all(|(_, best, stock)| best.is_none() && stock == 1.0));
    }

    #[test]
    fn finish_of_the_previous_run_is_ignored_until_the_restart_arrives() {
        let mut h = game(2, Setup::default());
        assert!(h.run_counts(7));
        h.restart_sent(7);
        assert!(!h.run_counts(7));
        assert!(h.run_counts(8));
    }

    #[test]
    fn setup_texts() {
        let mut s = Setup::default();
        s.set_time_limit("7:30");
        assert_eq!((s.time_limit_ms, s.time_limit_text().as_str()), (450_000, "7:30"));
        s.set_time_limit("2");
        assert_eq!(s.time_limit_ms, 120_000);
        for bad in ["", "0", "0:00", "1:60", "99999", ":", "x"] {
            s.set_time_limit(bad);
        }
        for bad in ["", "0", "x"] {
            s.set_rounds(bad);
        }
        s.set_rounds("12");
        s.mode = Mode::Tries;
        assert_eq!((s.time_limit_ms, s.rounds), (120_000, 12));
        assert_eq!(Setup::from_text(&format!("hotseat=Ann\n{}split.layout=side\n", s.to_line())), s);
        assert_eq!(Setup::from_text("hotseat.setup=tries\t0\t5\n"), Setup::default());
        assert_eq!(Setup::from_text("hotseat=Ann\n"), Setup::default());
    }
}
