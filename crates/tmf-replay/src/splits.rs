//! Checkpoint split comparison against a reference run (usually the best ghost).

use tmf_scene::SimSnapshot;

use crate::ghost::{GhostTrack, SplitRecorder};

/// Same fields as `tmf_ui::model::Split`, so the client can copy it 1:1 into `RaceHud::split`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SplitDelta {
    /// 0-based checkpoint index (the finish is the last index).
    pub index: u16,
    /// Negative = faster than the reference.
    pub diff_ms: i32,
    /// Increments with every new split so the HUD can detect a fresh one.
    pub seq: u32,
}

#[derive(Clone, Debug, Default)]
pub struct SplitComparer {
    reference: Vec<u32>,
    reference_finish: Option<u32>,
    run: SplitRecorder,
    /// Splits [`Self::follow`] has seen.
    followed: usize,
    seq: u32,
    last: Option<SplitDelta>,
}

impl SplitComparer {
    pub fn new(reference: &GhostTrack) -> SplitComparer {
        Self::from_times(reference.checkpoint_ms.clone(), reference.finish_ms)
    }

    /// `checkpoints`: race time per checkpoint including the finish.
    pub fn from_times(checkpoints: Vec<u32>, finish_ms: Option<u32>) -> SplitComparer {
        SplitComparer { reference: checkpoints, reference_finish: finish_ms, ..Default::default() }
    }

    pub fn reference_times(&self) -> &[u32] {
        &self.reference
    }

    pub fn reference_finish(&self) -> Option<u32> {
        self.reference_finish
    }

    /// Call after every simulated snapshot of the running attempt (a restart is detected at tick 0).
    /// Returns a new split when a checkpoint was taken in this snapshot.
    pub fn observe(&mut self, s: &SimSnapshot) -> Option<SplitDelta> {
        if s.tick == 0 {
            self.last = None;
        }
        let index = self.run.observe(s)?;
        let time = self.run.times[index];
        self.checkpoint(index, time)
    }

    /// Split for an explicitly reported checkpoint.
    pub fn checkpoint(&mut self, index: usize, time_ms: u32) -> Option<SplitDelta> {
        let reference = *self.reference.get(index)?;
        self.seq = self.seq.wrapping_add(1);
        let delta = SplitDelta {
            index: u16::try_from(index).unwrap_or(u16::MAX),
            diff_ms: (i64::from(time_ms) - i64::from(reference)) as i32,
            seq: self.seq,
        };
        self.last = Some(delta);
        Some(delta)
    }

    /// For a reader that does not see every tick: `count` splits so far, the newest at `time_ms`.
    pub fn follow(&mut self, count: usize, time_ms: u32) -> Option<SplitDelta> {
        if count < self.followed {
            self.last = None;
        }
        let new = count > self.followed;
        self.followed = count;
        if new { self.checkpoint(count - 1, time_ms) } else { None }
    }

    /// Latest split of the current attempt.
    pub fn last(&self) -> Option<SplitDelta> {
        self.last
    }

    /// Checkpoint times of the current attempt so far.
    pub fn run_times(&self) -> &[u32] {
        &self.run.times
    }

    /// Difference of a finish time to the reference finish (negative = new record).
    pub fn finish_delta(&self, finish_ms: u32) -> Option<i32> {
        self.reference_finish.map(|r| (i64::from(finish_ms) - i64::from(r)) as i32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_scene::SimSnapshot;

    fn snap(tick: u64, cps: u32, finish: Option<u32>) -> SimSnapshot {
        SimSnapshot {
            tick,
            race_time_ms: tick * 10,
            checkpoints_collected: cps,
            checkpoints_total: 2,
            finish_time_ms: finish,
            race_completed: finish.is_some(),
            ..Default::default()
        }
    }

    #[test]
    fn splits_against_reference() {
        let mut c = SplitComparer::from_times(vec![1000, 2500], Some(2500));
        assert_eq!(c.observe(&snap(0, 0, None)), None);
        assert_eq!(c.observe(&snap(90, 0, None)), None);
        let a = c.observe(&snap(95, 1, None)).unwrap();
        assert_eq!((a.index, a.diff_ms), (0, -50));
        assert_eq!(c.observe(&snap(96, 1, None)), None);
        let b = c.observe(&snap(260, 2, Some(2600))).unwrap();
        assert_eq!((b.index, b.diff_ms), (1, 100));
        assert!(b.seq > a.seq);
        assert_eq!(c.finish_delta(2600), Some(100));
        // Restart clears the attempt.
        c.observe(&snap(0, 0, None));
        assert_eq!(c.last(), None);
        assert!(c.run_times().is_empty());
    }

    #[test]
    fn a_late_reader_gets_the_exact_time() {
        let mut c = SplitComparer::from_times(vec![1000, 2500, 4000], Some(4000));
        assert_eq!(c.follow(0, 0), None);
        assert_eq!(c.follow(1, 1000).map(|s| (s.index, s.diff_ms)), Some((0, 0)));
        assert_eq!(c.follow(1, 1000), None);
        assert_eq!(c.follow(3, 3990).map(|s| (s.index, s.diff_ms)), Some((2, -10)), "two in one frame: the newest");
        assert_eq!((c.follow(0, 0), c.last()), (None, None), "restart");
        assert_eq!(c.follow(1, 990).map(|s| (s.index, s.diff_ms)), Some((0, -10)));
    }

    #[test]
    fn lap_lines_are_splits() {
        // A08-Endurance as ForeverValidator reports it: one checkpoint per lap, three laps.
        let lap = |tick, cps, laps, finish: Option<u32>| SimSnapshot {
            laps_completed: laps,
            laps_total: 3,
            checkpoints_total: 1,
            ..snap(tick, cps, finish)
        };
        let mut c = SplitComparer::from_times(vec![17310, 26230, 38810, 46720, 58020, 65690], Some(65690));
        c.observe(&lap(0, 0, 0, None));
        assert_eq!(c.observe(&lap(1731, 1, 0, None)).map(|d| d.index), Some(0));
        assert_eq!(c.observe(&lap(2623, 1, 1, None)).map(|d| d.index), Some(1), "lap line");
        assert_eq!(c.observe(&lap(3881, 2, 1, None)).map(|d| d.index), Some(2));
        assert_eq!(c.observe(&lap(4672, 2, 2, None)).map(|d| d.index), Some(3));
        assert_eq!(c.observe(&lap(5802, 3, 2, None)).map(|d| d.index), Some(4));
        let f = c.observe(&lap(6569, 3, 3, Some(65690))).unwrap();
        assert_eq!(f.index, 5);
        assert_eq!(c.run_times(), [17310, 26230, 38810, 46720, 58020, 65690]);
    }
}
