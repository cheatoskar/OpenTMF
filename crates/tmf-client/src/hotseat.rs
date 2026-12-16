//! Hot seat: the players drive one track in turns; the best time of each counts.

pub struct HotSeat {
    pub players: Vec<String>,
    /// Runs per player; turns go round the players `tries` times.
    pub tries: u32,
    best: Vec<Option<u32>>,
    turn: usize,
    recorded: bool,
    /// Run of the previous turn: the view still shows its finish until the restart arrives.
    stale_run: Option<u64>,
}

impl HotSeat {
    pub fn new(players: Vec<String>, tries: u32) -> HotSeat {
        let n = players.len();
        HotSeat { players, tries: tries.max(1), best: vec![None; n], turn: 0, recorded: false, stale_run: None }
    }

    pub fn current(&self) -> &str {
        &self.players[self.turn % self.players.len()]
    }

    /// Whether this turn's result is in (a finish or a give-up).
    pub fn recorded(&self) -> bool {
        self.recorded
    }

    /// The current player's run: a time, or `None` for giving up. Once per turn.
    pub fn record(&mut self, time_ms: Option<u32>) {
        if self.recorded {
            return;
        }
        self.recorded = true;
        let i = self.turn % self.players.len();
        if let Some(t) = time_ms {
            self.best[i] = Some(self.best[i].map_or(t, |b| b.min(t)));
        }
    }

    /// All turns are driven.
    pub fn over(&self) -> bool {
        self.recorded && self.turn + 1 >= self.players.len() * self.tries as usize
    }

    /// Next player's turn; `false` once the match is over.
    pub fn next(&mut self) -> bool {
        if self.over() {
            return false;
        }
        self.turn += 1;
        self.recorded = false;
        true
    }

    /// The same players again from the first turn ("Revenge").
    pub fn reset(&mut self) {
        self.best.iter_mut().for_each(|b| *b = None);
        self.turn = 0;
        self.recorded = false;
    }

    /// A new turn starts on a restart of run `old_run` (sent, not yet seen).
    pub fn turn_started(&mut self, old_run: u64) {
        self.stale_run = Some(old_run);
    }

    /// Whether a finish shown for run `run_id` belongs to the current turn.
    pub fn run_counts(&mut self, run_id: u64) -> bool {
        if self.stale_run == Some(run_id) {
            return false;
        }
        self.stale_run = None;
        true
    }

    /// Players by best time; without a time last, in seat order.
    pub fn ranking(&self) -> Vec<(String, Option<u32>)> {
        let mut r: Vec<(String, Option<u32>)> = self.players.iter().cloned().zip(self.best.iter().copied()).collect();
        r.sort_by_key(|(_, t)| t.unwrap_or(u32::MAX));
        r
    }

    /// The player who has the next turn, if any.
    pub fn up_next(&self) -> Option<&str> {
        (!self.over()).then(|| self.players[(self.turn + 1) % self.players.len()].as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_go_round_and_rank_by_best_time() {
        let mut h = HotSeat::new(vec!["A".into(), "B".into()], 2);
        assert_eq!(h.current(), "A");
        h.record(Some(50_000));
        h.record(Some(1));
        assert_eq!(h.up_next(), Some("B"));
        assert!(h.next());
        h.record(None);
        assert!(h.next());
        assert_eq!(h.current(), "A");
        h.record(Some(49_000));
        assert!(h.next());
        h.record(Some(48_000));
        assert!(h.over() && !h.next() && h.up_next().is_none());
        assert_eq!(h.ranking(), [("B".to_string(), Some(48_000)), ("A".to_string(), Some(49_000))]);
        h.reset();
        assert_eq!((h.current(), h.ranking()[0].1), ("A", None));
    }

    #[test]
    fn finish_of_the_previous_run_is_ignored_until_the_restart_arrives() {
        let mut h = HotSeat::new(vec!["A".into(), "B".into()], 1);
        assert!(h.run_counts(7));
        h.record(Some(50_000));
        assert!(h.next());
        h.turn_started(7);
        // The view still shows run 7 finished: not B's time.
        assert!(!h.run_counts(7));
        assert!(!h.recorded());
        assert!(h.run_counts(8));
        h.record(Some(51_000));
        assert_eq!(h.ranking(), [("A".to_string(), Some(50_000)), ("B".to_string(), Some(51_000))]);
    }
}
