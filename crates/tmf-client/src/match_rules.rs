//! Local match rules of the network modes (Rounds, Time Attack, Laps), ported from the original executable.
//! Addresses are those of the Nations exe; the same code sits in the United exe. Evidence:
//!. Pure logic, all times in ms, `None` = no time (not finished).

use std::cmp::Ordering;

/// analysis of the original executable.
pub const ROUND_POINTS: [u32; 6] = [10, 6, 4, 3, 2, 1];
/// Result display between the end of a round and the next one; none with a single player.
pub const ROUND_RESULT_PAUSE_MS: u32 = 5000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchMode {
    TimeAttack,
    Rounds,
    Laps,
}

/// Defaults from the settings constructor (analysis of the original executable in the United exe).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MatchSettings {
    /// 0 = no limit, as for all limits here.
    pub rounds_points_limit: u32,
    /// 0 = laps of the track.
    pub rounds_forced_laps: u32,
    pub rounds_use_new_rules: bool,
    pub rounds_points_limit_new_rules: u32,
    pub time_attack_limit_ms: u32,
    pub laps_nb_laps: u32,
    pub laps_time_limit_ms: u32,
    /// 0 = fixed, 1 = adapted to the track, otherwise ms.
    pub finish_timeout: u32,
    pub chat_time_ms: u32,
}

impl Default for MatchSettings {
    fn default() -> Self {
        MatchSettings {
            rounds_points_limit: 50,
            rounds_forced_laps: 0,
            rounds_use_new_rules: false,
            rounds_points_limit_new_rules: 5,
            time_attack_limit_ms: 300_000,
            laps_nb_laps: 5,
            laps_time_limit_ms: 0,
            finish_timeout: 1,
            chat_time_ms: 10_000,
        }
    }
}

/// What the rules need from the track (`CGameCtnChallenge`: IsLapRace, NbLaps; its parameters: AuthorTime).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrackInfo {
    pub is_lap_race: bool,
    pub nb_laps: u32,
    pub author_time_ms: u32,
}

/// `CTrackManiaRaceScore`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayerScore {
    pub player: u8,
    /// Total points of the match.
    pub score: u32,
    pub last_race_score: u32,
    pub last_race_time: Option<u32>,
    /// Best time of the match; in Laps the time at the last checkpoint.
    pub best_time: Option<u32>,
    pub laps_nb_checkpoints: u32,
}

impl PlayerScore {
    pub fn new(player: u8) -> Self {
        PlayerScore {
            player,
            score: 0,
            last_race_score: 0,
            last_race_time: None,
            best_time: None,
            laps_nb_checkpoints: 0,
        }
    }

    /// analysis of the original executable, at the start of a round.
    pub fn start_round(&mut self) {
        self.last_race_score = 0;
        self.last_race_time = None;
    }

    /// analysis of the original executable for Rounds and Time Attack. `None`: did not finish.
    pub fn insert_time(&mut self, time: Option<u32>) {
        self.last_race_time = time;
        if let Some(t) = time {
            self.best_time = Some(self.best_time.map_or(t, |b| b.min(t)));
        }
    }

    /// Laps: every checkpoint passed counts (analysis of the original executable).
    pub fn insert_laps_checkpoint(&mut self, nb_checkpoints: u32, time: u32) {
        self.laps_nb_checkpoints = nb_checkpoints;
        self.best_time = Some(time);
    }
}

/// analysis of the original executable: a missing time is last.
fn compare_times(a: Option<u32>, b: Option<u32>) -> Ordering {
    a.unwrap_or(u32::MAX).cmp(&b.unwrap_or(u32::MAX))
}

/// Tie break of every ranking in analysis of the original executable: best time, then player number.
fn tie_break(a: &PlayerScore, b: &PlayerScore) -> Ordering {
    compare_times(a.best_time, b.best_time).then(a.player.cmp(&b.player))
}

/// Order of the round just driven.
pub fn sort_by_last_race(scores: &mut [PlayerScore]) {
    scores.sort_by(|a, b| {
        compare_times(a.last_race_time, b.last_race_time).then_with(|| tie_break(a, b))
    });
}

/// Order of the match table.
pub fn sort_standings(mode: MatchMode, scores: &mut [PlayerScore]) {
    scores.sort_by(|a, b| {
        match mode {
            MatchMode::Rounds => b.score.cmp(&a.score),
            MatchMode::Laps => b.laps_nb_checkpoints.cmp(&a.laps_nb_checkpoints),
            MatchMode::TimeAttack => Ordering::Equal,
        }
        .then_with(|| tie_break(a, b))
    });
}

/// Points for a finisher, `place` counted from 0 (analysis of the original executable). Beyond the table the
/// last entry repeats, so with the old rules every finisher gets at least one point.
pub fn points_for_place(new_rules: bool, place: usize) -> u32 {
    if new_rules {
        u32::from(place == 0)
    } else {
        ROUND_POINTS[place.min(ROUND_POINTS.len() - 1)]
    }
}

/// Points of the current round, without adding them; the original refreshes this at every finish.
/// Leaves `scores` in round order.
pub fn compute_last_race_scores(settings: &MatchSettings, scores: &mut [PlayerScore]) {
    sort_by_last_race(scores);
    for (place, s) in scores.iter_mut().enumerate() {
        s.last_race_score = match s.last_race_time {
            Some(_) => points_for_place(settings.rounds_use_new_rules, place),
            None => 0,
        };
    }
}

/// End of a round (analysis of the original executable): adds the points once and leaves `scores` in match order.
pub fn end_round(settings: &MatchSettings, scores: &mut [PlayerScore]) {
    compute_last_race_scores(settings, scores);
    for s in scores.iter_mut() {
        s.score += s.last_race_score;
    }
    sort_standings(MatchMode::Rounds, scores);
}

/// analysis of the original executable, asked after each round. A tie at the limit does not prolong the match.
pub fn rounds_match_over(settings: &MatchSettings, scores: &[PlayerScore]) -> bool {
    let limit = if settings.rounds_use_new_rules {
        settings.rounds_points_limit_new_rules
    } else {
        settings.rounds_points_limit
    };
    limit != 0 && scores.iter().any(|s| s.score >= limit)
}

/// analysis of the original executable, 0analysis of the original executable, on the sorted table: only two players can tie; with any other
/// number it is a draw when the leader has no result.
pub fn is_draw(mode: MatchMode, standings: &[PlayerScore]) -> bool {
    match standings {
        [] => true,
        [a, b] => match mode {
            MatchMode::Rounds => a.score == b.score,
            MatchMode::TimeAttack => a.best_time == b.best_time,
            MatchMode::Laps => {
                a.best_time == b.best_time && a.laps_nb_checkpoints == b.laps_nb_checkpoints
            }
        },
        [first, ..] => match mode {
            MatchMode::Rounds => first.score == 0,
            MatchMode::TimeAttack => first.best_time.is_none(),
            MatchMode::Laps => first.best_time.is_none() && first.laps_nb_checkpoints == 0,
        },
    }
}

/// analysis of the original executable. 0 = endless (Laps with `laps_nb_laps` 0).
pub fn race_laps(mode: MatchMode, settings: &MatchSettings, track: &TrackInfo) -> u32 {
    if !track.is_lap_race {
        return 1;
    }
    match mode {
        MatchMode::TimeAttack => 1,
        MatchMode::Laps => settings.laps_nb_laps,
        MatchMode::Rounds if settings.rounds_forced_laps != 0 && track.nb_laps != 0 => {
            settings.rounds_forced_laps
        }
        MatchMode::Rounds => track.nb_laps,
    }
}

/// analysis of the original executable: time left after the first finish. 0 in Time Attack.
pub fn finish_timeout_ms(mode: MatchMode, settings: &MatchSettings, track: &TrackInfo) -> u32 {
    let laps = match mode {
        MatchMode::TimeAttack => return 0,
        MatchMode::Rounds => settings.rounds_forced_laps,
        MatchMode::Laps => settings.laps_nb_laps,
    };
    match settings.finish_timeout {
        0 if mode == MatchMode::Laps => 30_000,
        0 => 15_000,
        1 => {
            // The original divides by NbLaps unchecked in Laps; a track with 0 laps keeps the author time here.
            let whole_race = if track.nb_laps == 0 || (mode == MatchMode::Rounds && laps == 0) {
                track.author_time_ms
            } else {
                (track.author_time_ms / track.nb_laps).wrapping_mul(laps)
            };
            whole_race / 6 + 5000
        }
        ms => ms,
    }
}

/// analysis of the original executable, 0analysis of the original executable: race time at which the race is stopped, `None` = open end.
/// `first_finish`: race time of the first player who completed the race. The race is over once the clock is
/// strictly past this value.
pub fn race_deadline_ms(
    mode: MatchMode,
    settings: &MatchSettings,
    track: &TrackInfo,
    first_finish: Option<u32>,
) -> Option<u32> {
    let timeout = finish_timeout_ms(mode, settings, track);
    let limit = |ms: u32| (ms != 0).then_some(ms);
    match mode {
        MatchMode::TimeAttack => limit(settings.time_attack_limit_ms),
        // New rules: counted from the author time, whether or not somebody has finished.
        MatchMode::Rounds if settings.rounds_use_new_rules => {
            Some(track.author_time_ms.saturating_add(timeout))
        }
        MatchMode::Rounds => first_finish.map(|t| t.saturating_add(timeout)),
        MatchMode::Laps => {
            let after_finish = first_finish.map(|t| t.saturating_add(timeout));
            match (limit(settings.laps_time_limit_ms), after_finish) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRACK: TrackInfo = TrackInfo {
        is_lap_race: false,
        nb_laps: 1,
        author_time_ms: 60_000,
    };
    const LAP_TRACK: TrackInfo = TrackInfo {
        is_lap_race: true,
        nb_laps: 3,
        author_time_ms: 90_000,
    };

    fn players(n: u8) -> Vec<PlayerScore> {
        (0..n).map(PlayerScore::new).collect()
    }

    fn drive(settings: &MatchSettings, scores: &mut [PlayerScore], times: &[Option<u32>]) {
        for s in scores.iter_mut() {
            s.start_round();
            s.insert_time(times[s.player as usize]);
        }
        end_round(settings, scores);
    }

    fn table(scores: &[PlayerScore]) -> Vec<(u8, u32)> {
        scores.iter().map(|s| (s.player, s.score)).collect()
    }

    #[test]
    fn old_rules_points_and_repeated_last_entry() {
        let mut s = players(8);
        let times: Vec<_> = (0..8).map(|i| Some(30_000 + i * 100)).collect();
        drive(&MatchSettings::default(), &mut s, &times);
        assert_eq!(
            table(&s),
            [
                (0, 10),
                (1, 6),
                (2, 4),
                (3, 3),
                (4, 2),
                (5, 1),
                (6, 1),
                (7, 1)
            ]
        );
    }

    #[test]
    fn new_rules_only_the_winner_scores() {
        let set = MatchSettings {
            rounds_use_new_rules: true,
            ..Default::default()
        };
        let mut s = players(3);
        drive(&set, &mut s, &[Some(30_000), Some(29_000), None]);
        assert_eq!(table(&s), [(1, 1), (0, 0), (2, 0)]);
    }

    #[test]
    fn players_without_a_time_get_nothing() {
        let set = MatchSettings::default();
        let mut s = players(4);
        drive(&set, &mut s, &[None, Some(31_000), None, Some(30_000)]);
        assert_eq!(table(&s), [(3, 10), (1, 6), (0, 0), (2, 0)]);
        drive(&set, &mut s, &[None; 4]);
        assert_eq!(table(&s), [(3, 10), (1, 6), (0, 0), (2, 0)]);
    }

    #[test]
    fn equal_round_times_are_split_by_best_time_then_player() {
        let set = MatchSettings::default();
        let mut s = players(3);
        s[2].best_time = Some(28_000);
        drive(&set, &mut s, &[Some(30_000); 3]);
        assert_eq!(table(&s), [(2, 10), (0, 6), (1, 4)]);
    }

    #[test]
    fn refreshing_the_round_does_not_add_points() {
        let set = MatchSettings::default();
        let mut s = players(2);
        s[0].insert_time(Some(30_000));
        compute_last_race_scores(&set, &mut s);
        s.iter_mut()
            .find(|p| p.player == 1)
            .unwrap()
            .insert_time(Some(29_000));
        compute_last_race_scores(&set, &mut s);
        assert_eq!(
            s.iter()
                .map(|p| (p.player, p.last_race_score, p.score))
                .collect::<Vec<_>>(),
            [(1, 10, 0), (0, 6, 0)]
        );
        end_round(&set, &mut s);
        assert_eq!(table(&s), [(1, 10), (0, 6)]);
    }

    #[test]
    fn match_ends_at_the_limit_even_when_tied() {
        let set = MatchSettings::default();
        let mut s = players(2);
        s[0].score = 40;
        s[1].score = 44;
        assert!(!rounds_match_over(&set, &s));
        drive(&set, &mut s, &[Some(29_000), Some(30_000)]);
        assert_eq!(table(&s), [(0, 50), (1, 50)]);
        assert!(rounds_match_over(&set, &s));
        assert!(is_draw(MatchMode::Rounds, &s));
        assert!(!rounds_match_over(
            &MatchSettings {
                rounds_points_limit: 0,
                ..set
            },
            &s
        ));
    }

    #[test]
    fn new_rules_use_their_own_limit() {
        let set = MatchSettings {
            rounds_use_new_rules: true,
            ..Default::default()
        };
        let mut s = players(2);
        s[0].score = 4;
        assert!(!rounds_match_over(&set, &s));
        s[0].score = 5;
        assert!(rounds_match_over(&set, &s));
    }

    #[test]
    fn draw_needs_exactly_two_players_or_no_result() {
        let mut s = players(3);
        assert!(is_draw(MatchMode::Rounds, &s));
        s.iter_mut().for_each(|p| p.score = 50);
        assert!(!is_draw(MatchMode::Rounds, &s));
        assert!(is_draw(MatchMode::TimeAttack, &[]));
    }

    #[test]
    fn standings_per_mode() {
        let mut s = players(3);
        s[1].insert_time(Some(30_000));
        s[2].insert_time(Some(29_000));
        sort_standings(MatchMode::TimeAttack, &mut s);
        assert_eq!(s.iter().map(|p| p.player).collect::<Vec<_>>(), [2, 1, 0]);

        let mut s = players(3);
        s[0].insert_laps_checkpoint(4, 50_000);
        s[1].insert_laps_checkpoint(5, 59_000);
        s[2].insert_laps_checkpoint(5, 58_000);
        sort_standings(MatchMode::Laps, &mut s);
        assert_eq!(s.iter().map(|p| p.player).collect::<Vec<_>>(), [2, 1, 0]);
    }

    #[test]
    fn finish_timeout_fixed_adapted_and_custom() {
        let with = |finish_timeout| MatchSettings {
            finish_timeout,
            ..Default::default()
        };
        assert_eq!(
            finish_timeout_ms(MatchMode::Rounds, &with(0), &TRACK),
            15_000
        );
        assert_eq!(
            finish_timeout_ms(MatchMode::Laps, &with(0), &LAP_TRACK),
            30_000
        );
        assert_eq!(
            finish_timeout_ms(MatchMode::Rounds, &with(1), &TRACK),
            15_000
        );
        assert_eq!(
            finish_timeout_ms(MatchMode::Rounds, &with(1), &LAP_TRACK),
            20_000
        );
        // 90 s / 3 laps * 5 laps / 6 + 5 s
        assert_eq!(
            finish_timeout_ms(MatchMode::Laps, &with(1), &LAP_TRACK),
            30_000
        );
        let forced = MatchSettings {
            rounds_forced_laps: 6,
            ..with(1)
        };
        assert_eq!(
            finish_timeout_ms(MatchMode::Rounds, &forced, &LAP_TRACK),
            35_000
        );
        assert_eq!(finish_timeout_ms(MatchMode::Rounds, &with(2), &TRACK), 2);
        assert_eq!(
            finish_timeout_ms(MatchMode::TimeAttack, &with(1), &TRACK),
            0
        );
    }

    #[test]
    fn deadlines() {
        let set = MatchSettings::default();
        assert_eq!(
            race_deadline_ms(MatchMode::TimeAttack, &set, &TRACK, Some(1)),
            Some(300_000)
        );
        assert_eq!(
            race_deadline_ms(MatchMode::Rounds, &set, &TRACK, None),
            None
        );
        assert_eq!(
            race_deadline_ms(MatchMode::Rounds, &set, &TRACK, Some(58_000)),
            Some(73_000)
        );
        let new = MatchSettings {
            rounds_use_new_rules: true,
            ..set
        };
        assert_eq!(
            race_deadline_ms(MatchMode::Rounds, &new, &TRACK, None),
            Some(75_000)
        );
        assert_eq!(
            race_deadline_ms(MatchMode::Laps, &set, &LAP_TRACK, None),
            None
        );
        let limited = MatchSettings {
            laps_time_limit_ms: 160_000,
            ..set
        };
        assert_eq!(
            race_deadline_ms(MatchMode::Laps, &limited, &LAP_TRACK, None),
            Some(160_000)
        );
        assert_eq!(
            race_deadline_ms(MatchMode::Laps, &limited, &LAP_TRACK, Some(120_000)),
            Some(150_000)
        );
        assert_eq!(
            race_deadline_ms(MatchMode::Laps, &limited, &LAP_TRACK, Some(140_000)),
            Some(160_000)
        );
    }

    #[test]
    fn laps_of_the_race() {
        let set = MatchSettings::default();
        assert_eq!(race_laps(MatchMode::Laps, &set, &LAP_TRACK), 5);
        assert_eq!(race_laps(MatchMode::Laps, &set, &TRACK), 1);
        assert_eq!(race_laps(MatchMode::TimeAttack, &set, &LAP_TRACK), 1);
        assert_eq!(race_laps(MatchMode::Rounds, &set, &LAP_TRACK), 3);
        let forced = MatchSettings {
            rounds_forced_laps: 2,
            ..set
        };
        assert_eq!(race_laps(MatchMode::Rounds, &forced, &LAP_TRACK), 2);
        assert_eq!(race_laps(MatchMode::Rounds, &forced, &TRACK), 1);
    }
}
