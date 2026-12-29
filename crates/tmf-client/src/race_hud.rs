//! Values of the original race HUD (`tmf_menu::screens::race_hud`) from the race state: the
//! egui HUD model plus what only the original shows (distance, checkpoint time, previous run).

use std::path::Path;
use std::time::{Duration, Instant};

use tmf_menu::screens::{CheckpointHud, PositionCard, RaceHudValues, ResultValues, race_clock, race_delta};
use tmf_rules::{ChallengeRules, GameMode, Medal, Score};
use tmf_scene::CarNotice;
use tmf_ui::{FinishInfo, RaceHud, RacePhase};

/// Time from the finish to the result dialog: the default finish clip (`camera::FINISH_CLIP_DURATION`) plays first.
pub const RESULT_DELAY: Duration = Duration::from_millis(3000);

/// How long a checkpoint time stays up while the race runs (analysis of the original executable).
const CHECKPOINT_SHOW: Duration = Duration::from_secs(2);

/// Per-race state of the HUD feed; a new one per track.
#[derive(Default)]
pub struct HudFeed {
    distance_m: f64,
    last_ms: Option<i32>,
    /// Splits and lap last seen.
    splits: u32,
    lap: u32,
    cp: Option<(Instant, CheckpointHud)>,
    split_seq: u32,
    /// Finish time of the newest finished run and its run id.
    finish: Option<(u64, u32)>,
    previous: Option<u32>,
    /// Fastest finish of this session; the box under the track name stays empty before the first finish
    /// (references 232735, 426: no box at the start although the player has a record).
    session_best: Option<u32>,
    /// The last announcement about the car and since when it is up.
    notice: Option<(CarNotice, Instant)>,
    /// Countdown quad shown and since when.
    countdown: Option<(u8, Instant)>,
    /// Start not yet released (intro clip or loading): no digit, so "3" starts fresh with the count
    /// (the original's countdown only runs after the intro clip).
    pub waiting: bool,
    /// One player offline: the finish shows its time like a checkpoint, and it stays up until the next attempt.
    pub solo: bool,
}

/// Tracker values the egui model does not carry.
pub struct Tracker {
    /// Checkpoints, lap lines and finish passed, the time of the newest, and its lap time from the second lap on.
    pub splits: u32,
    pub split_ms: u32,
    pub split_lap_ms: Option<u32>,
    pub lap: u32,
    pub run_id: u64,
    /// The ranking cards at the top left, already ordered (see [`ranking_cards`]).
    pub cards: Vec<PositionCard>,
}

fn score_text(mode: GameMode, v: u32) -> String {
    match mode {
        GameMode::Race | GameMode::Puzzle => race_clock(v),
        _ => v.to_string(),
    }
}

/// An opponent ghost of the race as the ranking shows it.
pub struct GhostCard {
    pub name: String,
    pub time_ms: u32,
    /// The medal the ghost stands for (1 bronze .. 4 author).
    pub medal: Option<u8>,
}

/// The ranking at the top left of the original HUD.
///
/// Race and Puzzle show one grey card per chosen opponent and the player's record (blue card), merged by score
/// (references 232735 silver opponent, 426 author opponent, 0612b/003 record only, no opponent).
///
/// Platform and Stunts have no ghosts to race; without an opponent they list the medal targets still ahead of the
/// player's record (0612b/000): from the medal above the record (bronze without one) up to gold, the author medal
/// only once the player owns gold. The original loops from `medal + 1` to gold when the track's
/// `CGameCtnChallengeInfo` (there for every campaign track) holds less than gold or the mode is
/// Platform, else to the author medal; reference `abgleich/paare/47`, `48` (Stunts
/// without a record: Gold, Silver, Bronze). A Race reference with a medal row does not exist, so Race lists none.
pub fn ranking_cards(rules: &ChallengeRules, best: (Option<Score>, Medal), player: &str, ghosts: &[GhostCard]) -> Vec<PositionCard> {
    let mode = rules.mode;
    // (card, value to sort by: smaller ranks higher)
    let mut ranked: Vec<(PositionCard, i64)> = Vec::new();
    if ghosts.is_empty() && matches!(mode, GameMode::Platform | GameMode::Stunts) {
        let rec = best.1 as u8;
        let max = if mode == GameMode::Platform || rec < 3 { 3 } else { 4 };
        let start = (if rec >= 1 { (rec + 1).min(4) } else { 1 }).min(max);
        let names = ["Bronze Medal", "Silver Medal", "Gold Medal", "Author Medal"];
        let medals = [Medal::Bronze, Medal::Silver, Medal::Gold, Medal::Author];
        for m in start..=max {
            let Some(t) = rules.medals.target(medals[usize::from(m) - 1]) else { continue };
            let card = PositionCard { name: names[usize::from(m) - 1].into(), score: score_text(mode, t), active: false, medal: Some(m), icon: None };
            ranked.push((card, rank_value(mode, i64::from(t))));
        }
    }
    for g in ghosts {
        let card = PositionCard { name: g.name.clone(), score: race_clock(g.time_ms), active: false, medal: g.medal, icon: None };
        ranked.push((card, i64::from(g.time_ms)));
    }
    if let Some(s) = best.0 {
        let (text, v) = match s {
            Score::Time { time_ms } => (race_clock(time_ms), i64::from(time_ms)),
            Score::Platform { respawns, .. } => (respawns.to_string(), i64::from(respawns)),
            Score::Stunts { points, .. } => (points.to_string(), i64::from(points)),
        };
        ranked.push((PositionCard { name: player.into(), score: text, active: true, medal: None, icon: None }, rank_value(mode, v)));
    }
    // Stable: on equal scores the targets stay above the player.
    ranked.sort_by_key(|(_, v)| *v);
    // `GridPositions` holds six cards; the original never has more. The player's own always stays in view.
    if let Some(own) = ranked.iter().position(|(c, _)| c.active).filter(|i| *i >= POSITION_ROWS) {
        ranked.swap(own, POSITION_ROWS - 1);
    }
    ranked.truncate(POSITION_ROWS);
    ranked.into_iter().map(|(c, _)| c).collect()
}

const POSITION_ROWS: usize = 6;

/// Stunts rank by points, high first; times and respawn counts low first.
fn rank_value(mode: GameMode, v: i64) -> i64 {
    if mode == GameMode::Stunts { -v } else { v }
}

/// How long an announcement stays up (analysis of the original executable).
const NOTICE_SHOW: Duration = Duration::from_millis(3000);

impl HudFeed {
    /// The announcement on screen. As in the original only another one than the last starts anew: the same turbo twice
    /// in a row is announced once.
    pub fn notice(&mut self, notice: Option<CarNotice>, now: Instant, tr: impl Fn(&str) -> String) -> Option<String> {
        if let Some(n) = notice
            && self.notice.is_none_or(|(last, _)| last != n)
        {
            self.notice = Some((n, now));
        }
        let (n, _) = self.notice.filter(|(_, at)| now.duration_since(*at) < NOTICE_SHOW)?;
        Some(match n {
            CarNotice::Roulette { percent } => tr("Turbo %1 !").replace("%1", &format!("{percent}%")),
            CarNotice::FreeWheeling => tr("Free wheeling !"),
        })
    }

    /// Values for this frame. `speed_mps` is the shown car speed, `name`/`author` the track's.
    pub fn values(&mut self, h: &RaceHud, t: &Tracker, speed_mps: f32, (name, author): (&str, &str), now: Instant) -> RaceHudValues {
        let time_ms = match h.phase {
            RacePhase::Finished(f) => f.time_ms,
            _ => u32::try_from(h.time_ms.max(0)).unwrap_or(0),
        };
        self.track_distance(h, speed_mps);
        self.track_checkpoint(h, t, now);
        if let RacePhase::Finished(f) = h.phase
            && self.finish.is_none_or(|(id, _)| id != t.run_id)
        {
            if let Some((_, prev)) = self.finish {
                self.previous = Some(prev);
            }
            self.finish = Some((t.run_id, f.time_ms));
            self.session_best = Some(self.session_best.map_or(f.time_ms, |b| b.min(f.time_ms)));
        }
        if let Some((id, ms)) = self.finish
            && id != t.run_id
        {
            self.previous = Some(ms);
            self.finish = None;
        }
        let countdown = match h.phase {
            RacePhase::Countdown(_) if self.waiting => None,
            RacePhase::Countdown(n) => Some(n.clamp(1, 3)),
            RacePhase::Go => Some(0),
            _ => None,
        };
        self.countdown = countdown.map(|n| match self.countdown {
            Some((m, at)) if m == n => (n, at),
            _ => (n, now),
        });
        let countdown_age = self.countdown.map_or(0.0, |(_, at)| now.duration_since(at).as_secs_f32());
        let score = match h.mode {
            GameMode::Stunts => h.stunts_score.map(|s| s.to_string()),
            _ => None,
        };
        // The big clock follows the mode's rule (references `abgleich/paare/42`, `43`, `47`, `48`): Platform shows the
        // respawn count ("0" from the start on), Stunts the time left of the limit (0:20.00 at the start, counting
        // down; the original changes its colour at 5000 ms). Past the limit it stays at 0 (draft: no
        // reference shows a run over the limit).
        let time = match (h.mode, h.stunts_time_left_ms) {
            (GameMode::Platform, _) => h.respawns.to_string(),
            (GameMode::Stunts, Some(left)) => race_clock(u32::try_from(left.max(0)).unwrap_or(u32::MAX)),
            // The race clock runs negative during the countdown (reference `abgleich/paare/11`: -0:01,68 of 2.5 s).
            _ if h.time_ms < 0 && !matches!(h.phase, RacePhase::Finished(_)) => format!("-{}", race_clock(h.time_ms.unsigned_abs())),
            _ => race_clock(time_ms),
        };
        let timed = matches!(h.mode, GameMode::Race | GameMode::Puzzle);
        let stays = self.solo && matches!(h.phase, RacePhase::Finished(_));
        RaceHudValues {
            time,
            speed: format!("{}", (speed_mps * 3.6).max(0.0).round() as i32),
            distance: Some(format!("{}", self.distance_m.round() as i64)),
            challenge_name: name.to_string(),
            author: author.to_string(),
            countdown,
            countdown_age,
            checkpoint: self.cp.as_ref().filter(|(at, _)| stays || now.duration_since(*at) < CHECKPOINT_SHOW).map(|(_, c)| c.clone()),
            laps: h.show_laps.then_some((h.lap.min(h.laps_total), h.laps_total)),
            score,
            best: self.session_best.filter(|_| timed).map(race_clock),
            previous: self.previous.filter(|_| timed).map(race_clock),
            tries: None,
            message: None,
            positions: t.cards.clone(),
            hotseat: Vec::new(),
            time_left: None,
            net: None,
            crosshair: None,
            item: None,
            football: None,
            life: None,
        }
    }

    fn track_distance(&mut self, h: &RaceHud, speed_mps: f32) {
        let ms = match h.phase {
            RacePhase::Countdown(_) => 0,
            _ => h.time_ms.max(0),
        };
        match self.last_ms {
            Some(last) if ms >= last => self.distance_m += f64::from(speed_mps) * f64::from(ms - last) / 1000.0,
            _ => self.distance_m = 0.0,
        }
        self.last_ms = Some(ms);
    }

    fn track_checkpoint(&mut self, h: &RaceHud, t: &Tracker, now: Instant) {
        let fresh = |delta| (now, CheckpointHud { time: race_clock(t.split_ms), delta, lap_time: t.split_lap_ms.map(race_clock) });
        if t.splits != self.splits {
            // On 3D tracks checkpoints only keep the cars on the way; the laps are what is timed.
            let shown = !crate::track3d::running() || t.lap > self.lap;
            let shown = shown && match h.phase {
                RacePhase::Countdown(_) => false,
                RacePhase::Finished(_) => self.solo,
                _ => true,
            };
            self.cp = (shown && t.splits > self.splits).then(|| fresh(None));
        }
        (self.splits, self.lap) = (t.splits, t.lap);
        if let Some(s) = h.split
            && s.seq != self.split_seq
        {
            self.split_seq = s.seq;
            // `DisplayCheckPointInfo` puts the plus only before a time that is behind.
            let text = if s.diff_ms == 0 { race_clock(0) } else { race_delta(i64::from(s.diff_ms)) };
            let delta = Some((text, s.diff_ms <= 0));
            match self.cp.as_mut() {
                Some((at, c)) if now.duration_since(*at) < CHECKPOINT_SHOW => c.delta = delta,
                _ if crate::track3d::running() => {}
                _ => self.cp = Some(fresh(delta)),
            }
        }
    }
}

/// The race result: this run in the mode's unit, the best known result, and the medals owned
/// (this run's or the record's, whichever is higher).
pub fn result_values(f: &FinishInfo, best: (Option<Score>, tmf_rules::Medal), (name, author): (&str, &str)) -> ResultValues {
    let new_score = match f.mode {
        GameMode::Stunts => f.stunts_score.unwrap_or(0).to_string(),
        GameMode::Platform => f.respawns.to_string(),
        _ => race_clock(f.time_ms),
    };
    let best_score = best.0.map(|s| match s {
        Score::Time { time_ms } => race_clock(time_ms),
        Score::Platform { respawns, .. } => respawns.to_string(),
        Score::Stunts { points, .. } => points.to_string(),
    });
    ResultValues {
        new_score,
        best_score,
        medals: (f.medal as u8).max(best.1 as u8),
        track: name.to_string(),
        author: author.to_string(),
        points: f.mode == GameMode::Stunts,
    }
}

/// Author login from the track's header for the HUD; empty for the player's own tracks, whose
/// author is the account login.
pub fn track_author(track: &Path, own_login: Option<&str>) -> String {
    let Ok(md) = std::fs::metadata(track) else { return String::new() };
    let meta = tmf_library::FileMeta { path: track.to_string_lossy().into_owned(), size: md.len(), mtime_ns: 0 };
    let author = match tmf_library::read_record(meta) {
        tmf_library::Record::Map(m) => m.author,
        _ => String::new(),
    };
    if own_login.is_some_and(|l| l.eq_ignore_ascii_case(&author)) { String::new() } else { author }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hud(phase: RacePhase, ms: i32) -> RaceHud {
        RaceHud { phase, time_ms: ms, ..Default::default() }
    }

    fn tracker(split_ms: u32, splits: u32, run_id: u64) -> Tracker {
        Tracker { splits, split_ms, split_lap_ms: None, lap: 1, run_id, cards: Vec::new() }
    }

    #[test]
    fn checkpoint_time_goes_after_two_seconds_and_stays_after_the_finish() {
        let ms = Duration::from_millis;
        let split = |diff_ms, seq| Some(tmf_ui::Split { index: 0, diff_ms, seq });
        let run = |solo: bool| {
            let mut f = HudFeed { solo, ..Default::default() };
            let t0 = Instant::now();
            f.values(&hud(RacePhase::Running, 0), &tracker(0, 0, 0), 0.0, ("", ""), t0);
            let h = RaceHud { split: split(0, 1), ..hud(RacePhase::Running, 10_000) };
            let v = f.values(&h, &tracker(10_000, 1, 0), 0.0, ("", ""), t0);
            assert_eq!(v.checkpoint.unwrap().delta, Some(("0:00.00".to_string(), true)), "level: no plus");
            assert!(f.values(&h, &tracker(10_000, 1, 0), 0.0, ("", ""), t0 + ms(1_999)).checkpoint.is_some());
            assert!(f.values(&h, &tracker(10_000, 1, 0), 0.0, ("", ""), t0 + ms(2_000)).checkpoint.is_none());
            let done = RaceHud { split: split(0, 1), ..hud(RacePhase::Finished(FinishInfo::race(20_000, tmf_ui::Medal::None, false, None)), 20_000) };
            let at = t0 + ms(10_000);
            let first = f.values(&done, &tracker(20_000, 2, 0), 0.0, ("", ""), at).checkpoint;
            let later = f.values(&done, &tracker(20_000, 2, 0), 0.0, ("", ""), at + ms(60_000)).checkpoint;
            assert!(f.values(&hud(RacePhase::Countdown(3), 0), &tracker(0, 0, 1), 0.0, ("", ""), at + ms(61_000)).checkpoint.is_none());
            (first.map(|c| c.time), later.map(|c| c.time))
        };
        let time = || Some("0:20.00".to_string());
        assert_eq!(run(true), (time(), time()));
        // Split screen and online: as before, no time at the finish.
        assert_eq!(run(false), (None, None));
    }

    #[test]
    fn a_car_state_is_announced_for_three_seconds_and_once() {
        let mut f = HudFeed::default();
        let t0 = Instant::now();
        let mut at = |n, ms| f.notice(n, t0 + Duration::from_millis(ms), |t| t.trim_end_matches(" !").to_string());
        let turbo = |percent| Some(CarNotice::Roulette { percent });
        assert_eq!(at(None, 0), None);
        assert_eq!(at(turbo(150), 0).as_deref(), Some("Turbo 150%"));
        assert_eq!(at(None, 2_999).as_deref(), Some("Turbo 150%"));
        assert_eq!(at(None, 3_000), None);
        assert_eq!(at(turbo(150), 9_000), None, "the same text does not come back");
        assert_eq!(at(turbo(200), 9_000).as_deref(), Some("Turbo 200%"));
        assert_eq!(at(Some(CarNotice::FreeWheeling), 9_100).as_deref(), Some("Free wheeling"));
        assert_eq!(at(turbo(150), 9_200).as_deref(), Some("Turbo 150%"));
    }

    #[test]
    fn lap_time_from_the_second_lap_on() {
        let mut f = HudFeed::default();
        let t0 = Instant::now();
        f.values(&hud(RacePhase::Running, 0), &tracker(0, 0, 0), 0.0, ("", ""), t0);
        let v = f.values(&hud(RacePhase::Running, 30_000), &tracker(30_000, 3, 0), 0.0, ("", ""), t0);
        assert_eq!(v.checkpoint.unwrap().lap_time, None);
        let second = Tracker { split_lap_ms: Some(12_340), lap: 2, ..tracker(42_340, 4, 0) };
        let v = f.values(&hud(RacePhase::Running, 42_340), &second, 0.0, ("", ""), t0);
        assert_eq!(v.checkpoint.unwrap().lap_time.as_deref(), Some("0:12.34"));
    }

    #[test]
    fn three_starts_fresh_after_the_intro() {
        let mut f = HudFeed { waiting: true, ..Default::default() };
        let t0 = Instant::now();
        let tr = tracker(0, 0, 0);
        let v = f.values(&hud(RacePhase::Countdown(3), 0), &tr, 0.0, ("", ""), t0);
        assert_eq!(v.countdown, None);
        f.waiting = false;
        let v = f.values(&hud(RacePhase::Countdown(3), 0), &tr, 0.0, ("", ""), t0 + Duration::from_secs(9));
        assert_eq!((v.countdown, v.countdown_age), (Some(3), 0.0));
    }

    #[test]
    fn clock_distance_checkpoint_and_previous_run() {
        let mut f = HudFeed::default();
        let t0 = Instant::now();
        let tr = |ms, splits, run| tracker(ms, splits, run);
        let v = f.values(&hud(RacePhase::Countdown(2), 0), &tr(0, 0, 0), 0.0, ("C15-Speed", "Nadeo"), t0);
        assert_eq!((v.time.as_str(), v.countdown, v.distance.as_deref()), ("0:00.00", Some(2), Some("0")));
        let v = f.values(&hud(RacePhase::Countdown(3), -1_680), &tr(0, 0, 0), 0.0, ("", ""), t0);
        assert_eq!(v.time, "-0:01.68");
        f.values(&hud(RacePhase::Running, 0), &tr(0, 0, 0), 50.0, ("", ""), t0);
        let v = f.values(&hud(RacePhase::Running, 16_180), &tr(16_180, 1, 0), 50.0, ("", ""), t0);
        assert_eq!(v.time, "0:16.18");
        assert_eq!(v.distance.as_deref(), Some("809"));
        assert_eq!(v.speed, "180");
        assert_eq!(v.checkpoint.as_ref().map(|c| c.time.as_str()), Some("0:16.18"));
        let v = f.values(&hud(RacePhase::Running, 20_000), &tr(20_000, 1, 0), 50.0, ("", ""), t0 + CHECKPOINT_SHOW);
        assert!(v.checkpoint.is_none());
        let fin = tmf_ui::FinishInfo::race(48_690, tmf_ui::Medal::None, false, None);
        let v = f.values(&hud(RacePhase::Finished(fin), 48_690), &tr(48_690, 2, 0), 0.0, ("", ""), t0);
        assert_eq!((v.time.as_str(), v.previous), ("0:48.69", None));
        let v = f.values(&hud(RacePhase::Countdown(3), 0), &tr(0, 0, 1), 0.0, ("", ""), t0);
        assert_eq!(v.previous.as_deref(), Some("0:48.69"));
        assert_eq!(v.distance.as_deref(), Some("0"));
    }

    #[test]
    fn result_keeps_the_higher_medal() {
        let f = FinishInfo::race(48_690, tmf_ui::Medal::Silver, false, None);
        let v = result_values(&f, (Some(Score::Time { time_ms: 47_000 }), tmf_rules::Medal::Gold), ("C15-Speed", "Nadeo"));
        assert_eq!((v.new_score.as_str(), v.best_score.as_deref(), v.medals), ("0:48.69", Some("0:47.00"), 3));
        let v = result_values(&f, (None, tmf_rules::Medal::None), ("", ""));
        assert_eq!((v.best_score, v.medals), (None, 2));
    }

    fn rules(mode: GameMode) -> ChallengeRules {
        let medals = tmf_rules::MedalTargets { mode, bronze: Some(75_000), silver: Some(60_370), gold: Some(53_920), author: Some(50_340), author_time_ms: Some(50_340) };
        ChallengeRules { mode, header_laps: 0, medals, time_limit_ms: None }
    }

    fn names(c: &[PositionCard]) -> Vec<&str> {
        c.iter().map(|c| c.name.as_str()).collect()
    }

    #[test]
    fn medal_row_only_for_modes_without_ghosts() {
        let r = rules(GameMode::Race);
        assert!(ranking_cards(&r, (None, Medal::None), "P", &[]).is_empty(), "Race lists no medal row");
        let rec = Some(Score::Time { time_ms: 29_470 });
        assert_eq!(names(&ranking_cards(&r, (rec, Medal::Gold), "P", &[])), ["P"], "reference 0612b/003");
        let mut s = rules(GameMode::Stunts);
        s.medals = tmf_rules::MedalTargets { mode: GameMode::Stunts, bronze: Some(1_000), silver: Some(2_000), gold: Some(3_000), author: Some(4_000), author_time_ms: None };
        let c = ranking_cards(&s, (None, Medal::None), "P", &[]);
        assert_eq!(names(&c), ["Gold Medal", "Silver Medal", "Bronze Medal"], "reference abgleich/paare/47");
        let c = ranking_cards(&s, (Some(Score::Stunts { points: 3_100, time_ms: 20_000 }), Medal::Gold), "P", &[]);
        assert_eq!(names(&c), ["Author Medal", "P"], "with gold only the author medal is left");
    }

    #[test]
    fn platform_clock_counts_respawns_and_stunts_counts_down() {
        let mut f = HudFeed::default();
        let t0 = Instant::now();
        let tr = tracker(0, 0, 0);
        let h = RaceHud { mode: GameMode::Platform, time_ms: 12_280, respawns: 0, show_respawns: true, ..Default::default() };
        let v = f.values(&h, &tr, 0.0, ("", ""), t0);
        assert_eq!((v.time.as_str(), v.score), ("0", None), "reference abgleich/paare/43");
        let h = RaceHud { mode: GameMode::Platform, respawns: 2, ..h };
        assert_eq!(f.values(&h, &tr, 0.0, ("", ""), t0).time, "2");
        let s = |phase, left| RaceHud { phase, mode: GameMode::Stunts, stunts_score: Some(0), stunts_time_left_ms: Some(left), ..Default::default() };
        assert_eq!(f.values(&s(RacePhase::Countdown(3), 20_000), &tr, 0.0, ("", ""), t0).time, "0:20.00", "reference abgleich/paare/47");
        assert_eq!(f.values(&s(RacePhase::Running, 16_740), &tr, 0.0, ("", ""), t0).time, "0:16.74", "reference abgleich/paare/48");
        assert_eq!(f.values(&s(RacePhase::Running, -1_500), &tr, 0.0, ("", ""), t0).time, "0:00.00");
    }

    #[test]
    fn platform_lists_no_author_medal() {
        let r = rules(GameMode::Platform);
        let c = ranking_cards(&r, (None, Medal::None), "P", &[]);
        assert_eq!(names(&c), ["Gold Medal", "Silver Medal", "Bronze Medal"]);
    }

    #[test]
    fn a_chosen_opponent_replaces_the_medal_row() {
        let r = rules(GameMode::Race);
        let ghost = GhostCard { name: "Silver Medal".into(), time_ms: 60_370, medal: Some(2) };
        let rec = Some(Score::Time { time_ms: 48_690 });
        let c = ranking_cards(&r, (rec, Medal::Gold), "P", &[ghost]);
        assert_eq!(names(&c), ["P", "Silver Medal"], "reference 232735: the faster player card on top");
        assert!(c[0].active && c[1].medal == Some(2));
        let many: Vec<GhostCard> = (1..=8).map(|i| GhostCard { name: format!("G{i}"), time_ms: 20_000 + i * 100, medal: None }).collect();
        let c = ranking_cards(&r, (Some(Score::Time { time_ms: 60_000 }), Medal::None), "P", &many);
        assert_eq!(names(&c), ["G1", "G2", "G3", "G4", "G5", "P"], "the own card is not cut off");
        let c = ranking_cards(&r, (Some(Score::Time { time_ms: 20_250 }), Medal::None), "P", &many);
        assert_eq!(names(&c), ["G1", "G2", "P", "G3", "G4", "G5"]);
    }

    #[test]
    fn deltas_have_a_sign() {
        assert_eq!(race_delta(-120), "-0:00.12");
        assert_eq!(race_delta(1_050), "+0:01.05");
    }
}
