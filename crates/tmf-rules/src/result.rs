//! Finished runs and personal bests.

use crate::challenge::{ChallengeRules, GameMode};
use crate::medal::Medal;
use crate::score::Score;

/// One checkpoint crossing, lap lines and the finish included (the order of the game's ghost
/// checkpoint list).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Split {
    /// 0-based over the whole run.
    pub index: u32,
    /// 0-based lap the checkpoint belongs to.
    pub lap: u32,
    /// 0-based within the lap; the lap/finish line is the last one of a lap.
    pub index_in_lap: u32,
    pub race_time_ms: u32,
    /// Time since the start of this lap.
    pub lap_time_ms: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunResult {
    pub mode: GameMode,
    /// `None`: not finished.
    pub finish_time_ms: Option<u32>,
    pub respawns: u32,
    pub stunts_score: Option<u32>,
    /// Duration of every completed lap.
    pub laps: Vec<u32>,
    pub splits: Vec<Split>,
}

impl RunResult {
    pub fn score(&self) -> Option<Score> {
        let time = self.finish_time_ms?;
        Some(Score::for_mode(self.mode, time, self.respawns, self.stunts_score.unwrap_or(0)))
    }

    pub fn medal(&self, rules: &ChallengeRules) -> Medal {
        self.score().map_or(Medal::None, |s| rules.medals.medal(&s))
    }

    pub fn best_lap_ms(&self) -> Option<u32> {
        self.laps.iter().copied().min()
    }
}

/// Outcome of [`PersonalBest::submit`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Improvement {
    pub new_best: bool,
    /// Set when the medal is better than every earlier one.
    pub new_medal: Option<Medal>,
    /// Score difference to the previous best in the mode's main unit (ms, respawns or points;
    /// negative = better for time and respawns, positive = better for points).
    pub delta: Option<i64>,
}

/// Best finished run on one challenge.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PersonalBest {
    pub best: Option<RunResult>,
    pub medal: Medal,
    /// Fastest single lap over all runs (multi-lap tracks).
    pub best_lap_ms: Option<u32>,
}

impl PersonalBest {
    pub fn score(&self) -> Option<Score> {
        self.best.as_ref().and_then(RunResult::score)
    }

    pub fn submit(&mut self, run: &RunResult, rules: &ChallengeRules) -> Improvement {
        let Some(score) = run.score() else {
            return Improvement { new_best: false, new_medal: None, delta: None };
        };
        let previous = self.score();
        let delta = previous.and_then(|p| main_delta(&score, &p));
        let new_best = previous.is_none_or(|p| score.is_better_than(&p));
        if new_best {
            self.best = Some(run.clone());
        }
        if let Some(lap) = run.best_lap_ms() {
            self.best_lap_ms = Some(self.best_lap_ms.map_or(lap, |b| b.min(lap)));
        }
        let medal = rules.medals.medal(&score);
        let new_medal = (medal > self.medal).then_some(medal);
        self.medal = self.medal.max(medal);
        Improvement { new_best, new_medal, delta }
    }
}

fn main_delta(a: &Score, b: &Score) -> Option<i64> {
    match (*a, *b) {
        (Score::Time { time_ms: x }, Score::Time { time_ms: y }) => Some(i64::from(x) - i64::from(y)),
        (Score::Platform { respawns: x, .. }, Score::Platform { respawns: y, .. }) => Some(i64::from(x) - i64::from(y)),
        (Score::Stunts { points: x, .. }, Score::Stunts { points: y, .. }) => Some(i64::from(x) - i64::from(y)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLATFORM: &str = r#"<header><desc type="Platform" nblaps="0"/><times bronze="10" silver="3" gold="0" authortime="23330" authorscore="0"/></header>"#;

    fn run(time: Option<u32>, respawns: u32, laps: &[u32]) -> RunResult {
        RunResult {
            mode: GameMode::Platform,
            finish_time_ms: time,
            respawns,
            stunts_score: None,
            laps: laps.to_vec(),
            splits: Vec::new(),
        }
    }

    #[test]
    fn personal_best_keeps_the_better_run_and_best_medal() {
        let rules = ChallengeRules::from_header_xml(PLATFORM).unwrap();
        let mut pb = PersonalBest::default();
        let a = pb.submit(&run(Some(40_000), 5, &[40_000]), &rules);
        assert_eq!(a, Improvement { new_best: true, new_medal: Some(Medal::Bronze), delta: None });
        let b = pb.submit(&run(Some(20_000), 6, &[20_000]), &rules);
        assert_eq!(b, Improvement { new_best: false, new_medal: None, delta: Some(1) }, "more respawns lose");
        assert_eq!(pb.best_lap_ms, Some(20_000), "best lap counts over all runs");
        let c = pb.submit(&run(Some(30_000), 0, &[30_000]), &rules);
        assert_eq!(c, Improvement { new_best: true, new_medal: Some(Medal::Gold), delta: Some(-5) });
        assert_eq!(pb.score(), Some(Score::Platform { respawns: 0, time_ms: 30_000 }));
        let dnf = pb.submit(&run(None, 0, &[]), &rules);
        assert!(!dnf.new_best && dnf.delta.is_none());
        assert_eq!(pb.medal, Medal::Gold);
    }
}
