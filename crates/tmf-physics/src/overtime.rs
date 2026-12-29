//! The stunts points as the game shows them: FV's score without what the time limit takes.
//!
//! `CTrackManiaRace` in the original executable: `InputRace` keeps the score of the first tick past the limit;
//! from there `UpdateAsync` shows that score minus a point per full 100 ms, and `OnFinishLine`
//! settles it with the race time. A respawn past the limit therefore costs nothing more.

/// The game's own default, for a track that does not say.
pub(crate) const DEFAULT_LIMIT_MS: u32 = 60_000;

#[derive(Clone, Debug)]
pub(crate) struct Overtime {
    limit_ms: u32,
    at_limit: Option<u32>,
    finished: Option<u32>,
    time_ms: u64,
}

impl Overtime {
    pub(crate) fn new(limit_ms: u32) -> Overtime {
        Overtime { limit_ms, at_limit: None, finished: None, time_ms: 0 }
    }

    pub(crate) fn reset(&mut self) {
        *self = Overtime::new(self.limit_ms);
    }

    /// Once per tick, with its race time and FV's score; `finish_ms` once the race is completed.
    pub(crate) fn tick(&mut self, time_ms: u64, raw: u32, finish_ms: Option<u32>) {
        if time_ms < self.time_ms {
            self.reset();
        }
        self.time_ms = time_ms;
        if self.finished.is_some() {
            return;
        }
        if time_ms > u64::from(self.limit_ms) && self.at_limit.is_none() {
            self.at_limit = Some(raw);
        }
        self.finished = finish_ms.map(|f| self.score(u64::from(f), raw));
    }

    pub(crate) fn score(&self, time_ms: u64, raw: u32) -> u32 {
        if let Some(f) = self.finished {
            return f;
        }
        let over = time_ms.saturating_sub(u64::from(self.limit_ms)) / 100;
        self.at_limit.unwrap_or(raw).saturating_sub(u32::try_from(over).unwrap_or(u32::MAX))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// StuntB5: limit 50 s, finish 54.12 s, FV 528 points, ghost 487.
    #[test]
    fn a_point_per_full_100_ms_past_the_limit() {
        let mut o = Overtime::new(50_000);
        o.tick(49_990, 500, None);
        assert_eq!(o.score(49_990, 500), 500);
        o.tick(50_010, 528, None);
        assert_eq!((o.score(50_090, 528), o.score(50_990, 528)), (528, 519));
        o.tick(54_120, 528, Some(54_120));
        assert_eq!(o.score(54_120, 528), 487);
        o.tick(60_000, 540, Some(54_120));
        assert_eq!(o.score(60_000, 540), 487, "nothing changes behind the finish");
        o.reset();
        assert_eq!(o.score(0, 0), 0);
    }

    #[test]
    fn a_respawn_past_the_limit_costs_nothing_and_no_score_is_negative() {
        let mut o = Overtime::new(20_000);
        o.tick(20_010, 60, None);
        o.tick(21_000, 10, None);
        assert_eq!(o.score(21_000, 10), 50);
        assert_eq!(o.score(60_000, 10), 0);
    }

    #[test]
    fn a_run_in_time_keeps_its_points() {
        let mut o = Overtime::new(20_000);
        o.tick(17_160, 235, Some(17_160));
        o.tick(25_000, 235, Some(17_160));
        assert_eq!(o.score(25_000, 235), 235);
    }
}
