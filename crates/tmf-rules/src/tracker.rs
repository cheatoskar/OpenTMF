//! Follows the snapshots of one attempt and derives checkpoints, laps, respawns and the result.

use tmf_scene::SimSnapshot;

use crate::challenge::{ChallengeRules, GameMode};
use crate::result::{RunResult, Split};

#[derive(Clone, Debug, PartialEq)]
pub enum RaceEvent {
    /// A new attempt began (tick 0 or time went backwards).
    Restarted,
    Checkpoint(Split),
    /// `lap` is 1-based; also sent for the last lap together with [`RaceEvent::Finished`].
    LapCompleted { lap: u32, lap_time_ms: u32, race_time_ms: u32 },
    Respawned { count: u32 },
    Finished(RunResult),
}

/// What a HUD shows during the attempt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RaceHud {
    pub race_time_ms: u32,
    /// 1-based lap being driven (equals `laps_total` after the finish).
    pub lap: u32,
    pub laps_total: u32,
    /// Show "lap x/y" only on multi-lap tracks.
    pub show_laps: bool,
    pub current_lap_time_ms: u32,
    /// Checkpoints taken in the current lap, and how many a lap has (without the lap/finish line).
    pub checkpoints_in_lap: u32,
    pub checkpoints_per_lap: u32,
    pub respawns: u32,
    /// Platform shows the respawn counter prominently.
    pub show_respawns: bool,
    pub stunts_score: Option<u32>,
    /// Stunts: time limit minus race time; negative once exceeded.
    pub stunts_time_left_ms: Option<i64>,
    pub finished: bool,
    /// Checkpoints, lap lines and finish passed so far, and the exact time of the newest: the reader may see the
    /// attempt some ticks later.
    pub splits: u32,
    pub split_ms: u32,
    /// Time of the newest split since the last lap line, from the second lap on.
    pub split_lap_ms: Option<u32>,
}

impl RaceHud {
    /// Respawn before any checkpoint (lap lines included) restarts the attempt like Give up: `SmallRespawn`
    /// (analysis of the original executable) calls `RespawnPlayer` only when the player's checkpoint flag (+0x2e8, set by
    /// analysis of the original executable, cleared by `ResetPlayer`) is set, otherwise the restart request 3 of
    /// `LocalPlayerReset`; the respawn counter does not count it. Official online play is the exception.
    pub fn respawn_restarts(&self) -> bool {
        !self.finished && self.lap <= 1 && self.checkpoints_in_lap == 0
    }
}

#[derive(Clone, Debug)]
pub struct RaceTracker {
    rules: ChallengeRules,
    last_tick: Option<u64>,
    last_time_ms: u32,
    /// `checkpoints_collected` already turned into splits.
    collected: u32,
    laps: u32,
    lap_start_ms: u32,
    /// Splits in the current lap.
    in_lap: u32,
    respawns: u32,
    stunts_score: Option<u32>,
    checkpoints_total: u32,
    splits: Vec<Split>,
    lap_times: Vec<u32>,
    result: Option<RunResult>,
}

impl RaceTracker {
    pub fn new(rules: ChallengeRules) -> RaceTracker {
        RaceTracker {
            rules,
            last_tick: None,
            last_time_ms: 0,
            collected: 0,
            laps: 0,
            lap_start_ms: 0,
            in_lap: 0,
            respawns: 0,
            stunts_score: None,
            checkpoints_total: 0,
            splits: Vec::new(),
            lap_times: Vec::new(),
            result: None,
        }
    }

    pub fn rules(&self) -> &ChallengeRules {
        &self.rules
    }

    /// Feed every snapshot of the attempt in order (skipping snapshots is fine; several checkpoints in
    /// one step get the same time).
    pub fn observe(&mut self, s: &SimSnapshot) -> Vec<RaceEvent> {
        let mut events = Vec::new();
        let time = u32::try_from(s.race_time_ms).unwrap_or(u32::MAX);
        let restarted = match self.last_tick {
            None => false,
            Some(t) => s.tick == 0 && t != 0 || s.tick < t,
        };
        if restarted {
            self.reset();
            events.push(RaceEvent::Restarted);
        }
        self.last_tick = Some(s.tick);
        self.last_time_ms = time;
        self.checkpoints_total = s.checkpoints_total;
        self.stunts_score = s.stunts_score.map(|p| self.stunts_points(p, time));
        if self.result.is_some() {
            return events;
        }
        if s.respawn_count > self.respawns {
            self.respawns = s.respawn_count;
            events.push(RaceEvent::Respawned { count: self.respawns });
        }

        let finish = s.race_completed.then(|| s.finish_time_ms.unwrap_or(time));
        // The finish line itself never raises `checkpoints_collected` (FV), so every rise is a checkpoint.
        while self.collected < s.checkpoints_collected {
            self.collected += 1;
            events.push(RaceEvent::Checkpoint(self.push_split(time)));
        }
        if finish.is_none() {
            // Lap lines are checkpoints in the game's records but not in `checkpoints_collected`.
            while self.laps < s.laps_completed {
                events.push(RaceEvent::Checkpoint(self.push_split(time)));
                events.push(self.complete_lap(time));
            }
        }
        if let Some(f) = finish {
            // Several lap lines can fall into the finishing step (tiny loop tracks).
            while self.laps + 1 < s.laps_completed {
                events.push(RaceEvent::Checkpoint(self.push_split(time)));
                events.push(self.complete_lap(time));
            }
            events.push(RaceEvent::Checkpoint(self.push_split(f)));
            events.push(self.complete_lap(f));
            let result = RunResult {
                mode: self.rules.mode,
                finish_time_ms: Some(f),
                respawns: self.respawns,
                stunts_score: s.stunts_score.map(|p| self.stunts_points(p, f)),
                laps: self.lap_times.clone(),
                splits: self.splits.clone(),
            };
            self.result = Some(result.clone());
            events.push(RaceEvent::Finished(result));
        }
        events
    }

    /// Stunts loses one point per full 100 ms past the time limit; FV reports the raw score. Measured on the 21
    /// United Stunts author replays: the five finishing 310–4120 ms late have exactly `(finish - limit) / 100`
    /// points less in the ghost than FV's score, the 15 in time the same (NOTIZEN.md).
    fn stunts_points(&self, raw: u32, time_ms: u32) -> u32 {
        match self.rules.time_limit_ms {
            Some(limit) if self.rules.mode == GameMode::Stunts => raw.saturating_sub(time_ms.saturating_sub(limit) / 100),
            _ => raw,
        }
    }

    fn reset(&mut self) {
        *self = RaceTracker::new(self.rules.clone());
    }

    fn push_split(&mut self, time: u32) -> Split {
        let split = Split {
            index: self.splits.len() as u32,
            lap: self.laps,
            index_in_lap: self.in_lap,
            race_time_ms: time,
            lap_time_ms: time.saturating_sub(self.lap_start_ms),
        };
        self.splits.push(split);
        self.in_lap += 1;
        split
    }

    fn complete_lap(&mut self, time: u32) -> RaceEvent {
        let lap_time_ms = time.saturating_sub(self.lap_start_ms);
        self.lap_times.push(lap_time_ms);
        self.laps += 1;
        self.lap_start_ms = time;
        self.in_lap = 0;
        RaceEvent::LapCompleted { lap: self.laps, lap_time_ms, race_time_ms: time }
    }

    pub fn splits(&self) -> &[Split] {
        &self.splits
    }

    pub fn lap_times(&self) -> &[u32] {
        &self.lap_times
    }

    pub fn result(&self) -> Option<&RunResult> {
        self.result.as_ref()
    }

    pub fn hud(&self) -> RaceHud {
        let laps_total = self.rules.laps();
        let finished = self.result.is_some();
        let time = self.result.as_ref().and_then(|r| r.finish_time_ms).unwrap_or(self.last_time_ms);
        let lap = if finished { laps_total } else { (self.laps + 1).min(laps_total) };
        RaceHud {
            race_time_ms: time,
            lap,
            laps_total,
            show_laps: self.rules.is_multilap(),
            current_lap_time_ms: time.saturating_sub(self.lap_start_ms),
            checkpoints_in_lap: self.in_lap,
            checkpoints_per_lap: self.checkpoints_total,
            respawns: self.respawns,
            show_respawns: self.rules.mode == GameMode::Platform,
            stunts_score: if self.rules.mode == GameMode::Stunts { self.stunts_score.or(Some(0)) } else { None },
            stunts_time_left_ms: (self.rules.mode == GameMode::Stunts)
                .then_some(self.rules.time_limit_ms)
                .flatten()
                .map(|l| i64::from(l) - i64::from(time)),
            finished,
            splits: self.splits.len() as u32,
            split_ms: self.splits.last().map_or(0, |s| s.race_time_ms),
            split_lap_ms: self.splits.last().filter(|s| s.lap > 0).map(|s| s.lap_time_ms),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::medal::Medal;

    const RACE: &str = r#"<header><desc type="Race" nblaps="0"/><times bronze="74900" silver="60370" gold="53920" authortime="50340" authorscore="0"/></header>"#;

    fn snap(tick: u64, cps: u32, laps: u32, finish: Option<u32>) -> SimSnapshot {
        SimSnapshot {
            tick,
            race_time_ms: tick * 10,
            checkpoints_collected: cps,
            checkpoints_total: 6,
            laps_completed: laps,
            laps_total: 1,
            finish_time_ms: finish,
            race_completed: finish.is_some(),
            ..Default::default()
        }
    }

    /// Field changes of C15-Speed_4869 as ForeverValidator reports them (rules_check probe).
    fn c15() -> Vec<SimSnapshot> {
        let cps = [625, 1698, 1962, 2429, 3452, 4188];
        let mut v = vec![snap(0, 0, 0, None)];
        for (i, &t) in cps.iter().enumerate() {
            v.push(snap(t, i as u32, 0, None));
            v.push(snap(t, i as u32 + 1, 0, None));
        }
        v.push(snap(4868, 6, 0, None));
        v.push(snap(4869, 6, 1, Some(48690)));
        v
    }

    #[test]
    fn single_lap_race_matches_the_ghost_checkpoints() {
        let rules = ChallengeRules::from_header_xml(RACE).unwrap();
        let mut t = RaceTracker::new(rules.clone());
        let mut finished = None;
        for s in c15() {
            for e in t.observe(&s) {
                if let RaceEvent::Finished(r) = e {
                    finished = Some(r);
                }
            }
        }
        let r = finished.expect("finish");
        let times: Vec<u32> = r.splits.iter().map(|s| s.race_time_ms).collect();
        assert_eq!(times, [6250, 16980, 19620, 24290, 34520, 41880, 48690]);
        assert_eq!(r.laps, [48690]);
        assert_eq!(r.finish_time_ms, Some(48690));
        assert_eq!(r.medal(&rules), Medal::Author);
        let hud = t.hud();
        assert!(hud.finished && !hud.show_laps && !hud.show_respawns);
        assert_eq!((hud.lap, hud.laps_total, hud.stunts_score), (1, 1, None));
        assert!(t.observe(&snap(4870, 6, 1, Some(48690))).is_empty(), "nothing after the finish");
    }

    #[test]
    fn restart_and_respawn_events() {
        let mut t = RaceTracker::new(ChallengeRules::from_header_xml(RACE).unwrap());
        t.observe(&snap(0, 0, 0, None));
        t.observe(&snap(700, 1, 0, None));
        let mut s = snap(900, 1, 0, None);
        s.respawn_count = 1;
        assert_eq!(t.observe(&s), [RaceEvent::Respawned { count: 1 }]);
        assert_eq!(t.hud().respawns, 1);
        assert_eq!(t.observe(&snap(0, 0, 0, None)), [RaceEvent::Restarted]);
        assert_eq!((t.splits().len(), t.hud().respawns), (0, 0));
    }

    #[test]
    fn respawn_before_the_first_checkpoint_restarts() {
        let mut t = RaceTracker::new(ChallengeRules::from_header_xml(RACE).unwrap());
        t.observe(&snap(0, 0, 0, None));
        t.observe(&snap(300, 0, 0, None));
        assert!(t.hud().respawn_restarts());
        t.observe(&snap(700, 1, 0, None));
        assert!(!t.hud().respawn_restarts(), "a checkpoint is the respawn point");
        let mut t = RaceTracker::new(ChallengeRules::from_header_xml(LAPS3).unwrap());
        t.observe(&lap_snap(0, 0, 0, None));
        t.observe(&lap_snap(900, 0, 1, None));
        assert!(!t.hud().respawn_restarts(), "the lap line counts as a checkpoint");
        let mut t = RaceTracker::new(ChallengeRules::from_header_xml(RACE).unwrap());
        t.observe(&snap(4869, 0, 1, Some(48690)));
        assert!(!t.hud().respawn_restarts(), "no respawn after the finish");
    }

    #[test]
    fn stunts_hud_counts_down_the_time_limit() {
        let xml = r#"<header><desc type="Stunts" nblaps="0"/><times bronze="80" silver="140" gold="200" authortime="17160" authorscore="235"/></header>"#;
        let mut rules = ChallengeRules::from_header_xml(xml).unwrap();
        rules.time_limit_ms = Some(60_000);
        let mut t = RaceTracker::new(rules);
        let mut s = snap(6100, 0, 0, None);
        s.stunts_score = Some(42);
        t.observe(&s);
        let hud = t.hud();
        assert_eq!((hud.stunts_score, hud.stunts_time_left_ms), (Some(32), Some(-1000)), "1 s late: 10 points off");
    }

    /// StuntB5: limit 50 s, finish 54.12 s, FV 528 points, ghost 487.
    #[test]
    fn stunts_lose_a_point_per_100_ms_over_the_time_limit() {
        let xml = r#"<header><desc type="Stunts" nblaps="0"/><times bronze="300" silver="400" gold="450" authortime="54120" authorscore="487"/></header>"#;
        let mut rules = ChallengeRules::from_header_xml(xml).unwrap();
        rules.time_limit_ms = Some(50_000);
        let mut t = RaceTracker::new(rules.clone());
        let stunts = |tick: u64, pts: u32, finish: Option<u32>| SimSnapshot { stunts_score: Some(pts), ..snap(tick, 0, u32::from(finish.is_some()), finish) };
        t.observe(&stunts(4990, 500, None));
        assert_eq!(t.hud().stunts_score, Some(500), "no penalty in time");
        t.observe(&stunts(5099, 510, None));
        assert_eq!(t.hud().stunts_score, Some(501), "50.99 s: 9 points off");
        let mut r = None;
        for e in t.observe(&stunts(5412, 528, Some(54_120))) {
            if let RaceEvent::Finished(x) = e {
                r = Some(x);
            }
        }
        let r = r.unwrap();
        assert_eq!(r.stunts_score, Some(487));
        assert_eq!(r.medal(&rules), Medal::Author);
        let mut t = RaceTracker::new(rules);
        t.observe(&stunts(9000, 10, None));
        assert_eq!(t.hud().stunts_score, Some(0), "never below zero");
    }

    const LAPS3: &str = r#"<header><desc type="Race" nblaps="3"/><times bronze="95920" silver="77130" gold="68380" authortime="64480" authorscore="6"/></header>"#;

    fn lap_snap(tick: u64, cps: u32, laps: u32, finish: Option<u32>) -> SimSnapshot {
        SimSnapshot { checkpoints_total: 1, laps_total: 3, ..snap(tick, cps, laps, finish) }
    }

    /// A08-Endurance as ForeverValidator reports it: `checkpoints_collected` counts over all laps
    /// without the lap lines, `checkpoints_total` is per lap.
    #[test]
    fn multilap_race_has_lap_lines_and_lap_times() {
        let rules = ChallengeRules::from_header_xml(LAPS3).unwrap();
        let mut t = RaceTracker::new(rules.clone());
        let mut laps = Vec::new();
        let mut lap_ms = Vec::new();
        let mut result = None;
        for s in [
            lap_snap(0, 0, 0, None),
            lap_snap(1731, 1, 0, None),
            lap_snap(2623, 1, 1, None),
            lap_snap(3881, 2, 1, None),
            lap_snap(4672, 2, 2, None),
            lap_snap(5000, 2, 2, None),
            lap_snap(5802, 3, 2, None),
            lap_snap(6569, 3, 3, Some(65690)),
        ] {
            for e in t.observe(&s) {
                match e {
                    RaceEvent::LapCompleted { lap, lap_time_ms, .. } => laps.push((lap, lap_time_ms)),
                    RaceEvent::Finished(r) => result = Some(r),
                    _ => {}
                }
            }
            if s.tick == 5000 {
                let hud = t.hud();
                assert_eq!((hud.lap, hud.laps_total, hud.show_laps), (3, 3, true));
                assert_eq!((hud.checkpoints_in_lap, hud.checkpoints_per_lap, hud.current_lap_time_ms), (0, 1, 3280));
            }
            lap_ms.push(t.hud().split_lap_ms);
        }
        assert_eq!(laps, [(1, 26230), (2, 20490), (3, 18970)]);
        assert_eq!(lap_ms, [None, None, None, Some(12_580), Some(20_490), Some(20_490), Some(11_300), Some(18_970)]);
        let r = result.unwrap();
        let times: Vec<u32> = r.splits.iter().map(|x| x.race_time_ms).collect();
        assert_eq!(times, [17310, 26230, 38810, 46720, 58020, 65690]);
        let pos: Vec<(u32, u32)> = r.splits.iter().map(|x| (x.lap, x.index_in_lap)).collect();
        assert_eq!(pos, [(0, 0), (0, 1), (1, 0), (1, 1), (2, 0), (2, 1)]);
        assert_eq!((r.best_lap_ms(), r.medal(&rules)), (Some(18970), Medal::Gold));
    }

    #[test]
    fn several_laps_in_the_finishing_step() {
        let mut t = RaceTracker::new(ChallengeRules::from_header_xml(LAPS3).unwrap());
        t.observe(&lap_snap(0, 0, 0, None));
        let events = t.observe(&lap_snap(100, 0, 3, Some(1000)));
        let laps = events.iter().filter(|e| matches!(e, RaceEvent::LapCompleted { .. })).count();
        assert_eq!(laps, 3);
        assert_eq!(t.result().unwrap().laps.len(), 3);
    }
}
