//! Comparable result of a finished run, per mode.

use std::cmp::Ordering;

use crate::challenge::GameMode;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Score {
    /// Race and Puzzle: lower time is better.
    Time { time_ms: u32 },
    /// Fewer respawns first, then lower time.
    Platform { respawns: u32, time_ms: u32 },
    /// More points first, then lower time.
    Stunts { points: u32, time_ms: u32 },
}

impl Score {
    pub fn for_mode(mode: GameMode, time_ms: u32, respawns: u32, stunt_points: u32) -> Score {
        match mode {
            GameMode::Race | GameMode::Puzzle => Score::Time { time_ms },
            GameMode::Platform => Score::Platform { respawns, time_ms },
            GameMode::Stunts => Score::Stunts { points: stunt_points, time_ms },
        }
    }

    pub fn time_ms(&self) -> u32 {
        match *self {
            Score::Time { time_ms } | Score::Platform { time_ms, .. } | Score::Stunts { time_ms, .. } => time_ms,
        }
    }

    /// `Less` = `self` is better. `None` when the scores belong to different modes.
    pub fn compare(&self, other: &Score) -> Option<Ordering> {
        match (*self, *other) {
            (Score::Time { time_ms: a }, Score::Time { time_ms: b }) => Some(a.cmp(&b)),
            (Score::Platform { respawns: ra, time_ms: ta }, Score::Platform { respawns: rb, time_ms: tb }) => {
                Some(ra.cmp(&rb).then(ta.cmp(&tb)))
            }
            (Score::Stunts { points: pa, time_ms: ta }, Score::Stunts { points: pb, time_ms: tb }) => {
                Some(pb.cmp(&pa).then(ta.cmp(&tb)))
            }
            _ => None,
        }
    }

    pub fn is_better_than(&self, other: &Score) -> bool {
        self.compare(other) == Some(Ordering::Less)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordering_per_mode() {
        let t = |ms| Score::Time { time_ms: ms };
        assert!(t(100).is_better_than(&t(110)));
        assert!(!t(100).is_better_than(&t(100)), "equal is not better");

        let p = |r, ms| Score::Platform { respawns: r, time_ms: ms };
        assert!(p(0, 90_000).is_better_than(&p(1, 20_000)), "respawns before time");
        assert!(p(2, 20_000).is_better_than(&p(2, 21_000)));

        let s = |pts, ms| Score::Stunts { points: pts, time_ms: ms };
        assert!(s(300, 60_000).is_better_than(&s(299, 10_000)), "points before time");
        assert!(s(300, 50_000).is_better_than(&s(300, 60_000)));

        assert_eq!(t(1).compare(&p(0, 1)), None);
        assert_eq!(Score::for_mode(GameMode::Puzzle, 5, 3, 9), t(5));
    }
}
