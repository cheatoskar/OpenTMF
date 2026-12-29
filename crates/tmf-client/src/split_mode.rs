//! Game modes of a split-screen match: settings, the shared match clock, scoring and the end of the match. No I/O and no
//! rendering; `main.rs` feeds one [`Obs`] per player and frame. Values, rules and tie-breaks are the original's
//!: defaults of the server settings (analysis of the original executable), the modes' help texts
//! in the game's catalogue ("In Time Attack mode, ...").

use std::time::{Duration, Instant};

use tmf_menu::screens::race_clock;
use tmf_mp::cup::PointRule;
use tmf_mp::flow::GridOrder;
use tmf_mp::game::Play;

use crate::match_rules::{self, MatchMode, MatchSettings, PlayerScore, TrackInfo};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Everyone drives for the best time until the clock runs out.
    #[default]
    TimeAttack,
    /// Series of races started together; places give points up to a limit.
    Rounds,
    /// One run over the set number of laps, on multi-lap tracks only.
    Laps,
    /// Several races on different tracks, places give points (`split_cup`). An addition, not a mode of the original's menu.
    Cup,
    /// One run each, ranked by time once everyone has finished: only for `--split` runs, not a mode of the original.
    Race,
}

impl Mode {
    /// The modes of the setup page.
    #[cfg(feature = "mods")]
    const MENU: &[Mode] = &[Mode::TimeAttack, Mode::Rounds, Mode::Laps, Mode::Cup];
    #[cfg(not(feature = "mods"))]
    const MENU: &[Mode] = &[Mode::TimeAttack, Mode::Rounds, Mode::Laps];

    /// Msgid in the game's catalogue.
    pub fn title(self) -> &'static str {
        match self {
            Mode::TimeAttack => "Time Attack",
            Mode::Rounds => "Rounds",
            Mode::Laps => "Laps",
            Mode::Cup => "Cup",
            Mode::Race => "Race",
        }
    }

    fn word(self) -> &'static str {
        match self {
            Mode::TimeAttack => "timeattack",
            Mode::Rounds => "rounds",
            Mode::Laps => "laps",
            Mode::Cup => "cup",
            Mode::Race => "race",
        }
    }

    fn rules(self) -> Option<MatchMode> {
        match self {
            Mode::TimeAttack => Some(MatchMode::TimeAttack),
            // A race of a cup is one round.
            Mode::Rounds | Mode::Cup => Some(MatchMode::Rounds),
            Mode::Laps => Some(MatchMode::Laps),
            Mode::Race => None,
        }
    }

    /// What decides which add-ons go with it. A time attack whose modes need a common start becomes one race for all of
    /// them (`modes::prepare`), and the others do not mind.
    pub fn play(self) -> Play {
        match self {
            Mode::TimeAttack | Mode::Race => Play::Race,
            Mode::Rounds => Play::Rounds,
            Mode::Laps => Play::Laps,
            Mode::Cup => Play::Cup,
        }
    }

    /// One run per race: who gives up is out of it.
    fn single_run(self) -> bool {
        matches!(self, Mode::Rounds | Mode::Laps | Mode::Cup)
    }

    pub fn from_word(s: &str) -> Option<Mode> {
        Mode::MENU.iter().copied().find(|m| m.word() == s)
    }

    pub fn next(self) -> Mode {
        let i = Mode::MENU.iter().position(|m| *m == self).unwrap_or(Mode::MENU.len() - 1);
        Mode::MENU[(i + 1) % Mode::MENU.len()]
    }
}

/// The mode and its settings, each mode with its own values as in the server settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub mode: Mode,
    pub rules: MatchSettings,
    /// Races of a cup.
    pub races: u32,
    /// Who starts where in it.
    pub order: GridOrder,
    pub points: PointRule,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings { mode: Mode::default(), rules: MatchSettings::default(), races: 4, order: GridOrder::default(), points: PointRule::default() }
    }
}

/// Longest limit the entry takes: 99:59.
const MAX_LIMIT_MS: u32 = 100 * 60_000 - 1000;
/// Most laps the entry takes (own bound; the original's is not known).
const MAX_LAPS: u32 = 99;
/// Highest points limit the entry takes (own bound).
const MAX_POINTS: u32 = 999;
const MAX_RACES: u32 = tmf_mp::admin::MAX_RACES as u32;

impl Settings {
    pub fn race() -> Settings {
        Settings { mode: Mode::Race, ..Default::default() }
    }

    /// The time limit of the mode in ms, 0 = none; `None` for a mode without the setting.
    pub fn time_limit_ms(&self) -> Option<u32> {
        match self.mode {
            Mode::TimeAttack => Some(self.rules.time_attack_limit_ms),
            Mode::Laps => Some(self.rules.laps_time_limit_ms),
            Mode::Rounds | Mode::Cup | Mode::Race => None,
        }
    }

    /// Takes a typed limit ("5:00", "90" = minutes); 0 = no limit, as in the server settings.
    pub fn set_time_limit(&mut self, text: &str) {
        let Some(ms) = parse_limit(text) else { return };
        match self.mode {
            Mode::TimeAttack => self.rules.time_attack_limit_ms = ms,
            Mode::Laps => self.rules.laps_time_limit_ms = ms,
            Mode::Rounds | Mode::Cup | Mode::Race => {}
        }
    }

    /// The count of the mode: its label (msgid) and value.
    pub fn count(&self) -> Option<(&'static str, u32)> {
        match self.mode {
            Mode::Rounds => Some(("Points limit:", self.rules.rounds_points_limit)),
            Mode::Laps => Some(("Laps", self.rules.laps_nb_laps)),
            Mode::Cup => Some(("Races:", self.races)),
            Mode::TimeAttack | Mode::Race => None,
        }
    }

    /// Takes a typed count. 0 points = no limit; 0 laps are refused as in the original's dialog ("The number of laps
    /// required must be higher than 0!").
    pub fn set_count(&mut self, text: &str) {
        let Ok(n) = text.parse::<u32>() else { return };
        match self.mode {
            Mode::Rounds => self.rules.rounds_points_limit = n.min(MAX_POINTS),
            Mode::Laps if n > 0 => self.rules.laps_nb_laps = n.min(MAX_LAPS),
            Mode::Cup if n > 0 => self.races = n.min(MAX_RACES),
            _ => {}
        }
    }

    /// Whether the mode can be played on a track with this lap count of the header (0 = no laps).
    pub fn plays_on(&self, header_laps: u32) -> bool {
        self.mode != Mode::Laps || header_laps > 0
    }

    /// Laps to drive instead of the track's own, `None` = the track's. The setting wins over the track, and a time
    /// attack is always one lap (analysis of the original executable of the Nations exe).
    pub fn forced_laps(&self, track: &TrackInfo) -> Option<u32> {
        let laps = match_rules::race_laps(self.mode.rules()?, &self.rules, track);
        (track.is_lap_race && laps != track.nb_laps).then_some(laps)
    }

    /// Lines of the saved seats file (`split::Party`).
    pub fn to_text(self) -> String {
        format!(
            "split.mode={}\nsplit.timeattack_limit={}\nsplit.laps_timelimit={}\nsplit.laps_nblaps={}\nsplit.rounds_pointslimit={}\nsplit.cup_races={}\nsplit.cup_order={}\nsplit.cup_points={}\n",
            self.mode.word(),
            self.rules.time_attack_limit_ms,
            self.rules.laps_time_limit_ms,
            self.rules.laps_nb_laps,
            self.rules.rounds_points_limit,
            self.races,
            self.order.word(),
            self.points.word()
        )
    }

    /// Reads one line of [`Self::to_text`]; other lines are ignored.
    pub fn read_line(&mut self, line: &str) {
        let Some((key, v)) = line.split_once('=') else { return };
        let v = v.trim();
        let number = |lo: u32, hi: u32, into: &mut u32| {
            if let Some(n) = v.parse().ok().filter(|n| (lo..=hi).contains(n)) {
                *into = n;
            }
        };
        match key {
            "split.mode" => self.mode = Mode::from_word(v).unwrap_or_default(),
            "split.timeattack_limit" => number(0, MAX_LIMIT_MS, &mut self.rules.time_attack_limit_ms),
            "split.laps_timelimit" => number(0, MAX_LIMIT_MS, &mut self.rules.laps_time_limit_ms),
            "split.laps_nblaps" => number(1, MAX_LAPS, &mut self.rules.laps_nb_laps),
            "split.rounds_pointslimit" => number(0, MAX_POINTS, &mut self.rules.rounds_points_limit),
            "split.cup_races" => number(1, MAX_RACES, &mut self.races),
            "split.cup_order" => self.order = GridOrder::from_word(v).unwrap_or_default(),
            "split.cup_points" => self.points = PointRule::from_word(v).unwrap_or_default(),
            _ => {}
        }
    }
}

/// A limit as the entry shows it: "5:00".
pub fn limit_text(ms: u32) -> String {
    format!("{}:{:02}", ms / 60_000, ms / 1000 % 60)
}

pub fn parse_limit(text: &str) -> Option<u32> {
    let (m, s) = match text.split_once(':') {
        Some((m, s)) => (m.parse::<u32>().ok()?, s.parse::<u32>().ok().filter(|s| *s < 60)?),
        None => (text.parse::<u32>().ok()?, 0),
    };
    Some(m.checked_mul(60)?.checked_add(s)?.checked_mul(1000)?.min(MAX_LIMIT_MS))
}

/// Mode of `--split` runs: the plain race; test hooks `TMF_SPLIT_MODE=<mode>`, `TMF_SPLIT_LIMIT=<m:ss>` and
/// `TMF_SPLIT_COUNT=<laps or points limit>`.
pub fn automated() -> Settings {
    let mut s = Settings::race();
    if let Some(m) = std::env::var("TMF_SPLIT_MODE").ok().as_deref().and_then(Mode::from_word) {
        s.mode = m;
    }
    if let Ok(t) = std::env::var("TMF_SPLIT_LIMIT") {
        s.set_time_limit(&t);
    }
    if let Ok(n) = std::env::var("TMF_SPLIT_COUNT") {
        s.set_count(&n);
    }
    s
}

/// One player's simulation in this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Obs {
    pub run: u64,
    /// The countdown of the run is over.
    pub running: bool,
    pub time_ms: u32,
    /// Checkpoints passed in the run, lap lines and finish included.
    pub checkpoints: u32,
    pub finish_ms: Option<u32>,
}

/// What the scoreboard shows for a player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Score {
    Time(u32),
    Checkpoints(u32),
    Points(u32),
}

/// What happened in a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    /// Rounds: the points are given, the result shows for `ROUND_RESULT_PAUSE_MS`.
    RoundOver,
    /// Everyone starts the next round.
    NextRound,
    MatchOver,
}

impl Score {
    /// `tr`: the game's catalogue.
    pub fn text(self, tr: impl Fn(&str) -> String) -> String {
        match self {
            Score::Time(ms) => race_clock(ms),
            Score::Checkpoints(n) => format!("{n} {}", tr("Checkpoints")),
            Score::Points(n) => tr("%1 Points").replace("%1", &n.to_string()),
        }
    }
}

#[derive(Clone, Debug)]
struct Seat {
    /// The run of the last match: it stays in view until the simulation has restarted.
    stale: Option<u64>,
    run: Option<u64>,
    /// Match clock at the start signal of `run`; the first run of a match starts with it.
    start_ms: Option<u32>,
    first: bool,
    /// The finish of `run` is taken, seen at this moment.
    finished: Option<Instant>,
    /// Asked to start again after that finish.
    again: bool,
    /// Gave the race up (modes with a single run).
    out: bool,
    /// Match clock at the finish of the race (modes with a single run).
    done_ms: Option<u32>,
    score: PlayerScore,
}

impl Seat {
    fn new(k: usize, stale: Option<u64>) -> Seat {
        Seat {
            stale,
            run: None,
            start_ms: None,
            first: true,
            finished: None,
            again: false,
            out: false,
            done_ms: None,
            score: PlayerScore::new(k as u8),
        }
    }
}

/// The running match.
#[derive(Clone, Debug)]
pub struct State {
    pub settings: Settings,
    track: TrackInfo,
    seats: Vec<Seat>,
    elapsed: Duration,
    last: Option<Instant>,
    started: bool,
    over: bool,
    /// Rounds: what is left of the result display after a round.
    pause: Option<Duration>,
}

impl State {
    /// `track` with its own lap count, not the one driven.
    pub fn new(settings: Settings, players: usize, track: TrackInfo) -> State {
        State { settings, track, seats: (0..players).map(|k| Seat::new(k, None)).collect(), elapsed: Duration::ZERO, last: None, started: false, over: false, pause: None }
    }

    /// The same match again ("Revenge", "Restart"): all players are told to restart.
    pub fn reset(&mut self) {
        for (k, s) in self.seats.iter_mut().enumerate() {
            *s = Seat::new(k, s.run.or(s.stale));
        }
        (self.elapsed, self.started, self.over, self.pause) = (Duration::ZERO, false, false, None);
    }

    fn next_round(&mut self) {
        for (k, s) in self.seats.iter_mut().enumerate() {
            let mut score = s.score.clone();
            score.start_round();
            *s = Seat { score, ..Seat::new(k, s.run.or(s.stale)) };
        }
        (self.elapsed, self.started) = (Duration::ZERO, false);
    }

    /// Match table in the original's order.
    fn standings(&self) -> Vec<PlayerScore> {
        let mut scores: Vec<PlayerScore> = self.seats.iter().map(|s| s.score.clone()).collect();
        if let Some(mode) = self.settings.mode.rules() {
            match_rules::sort_standings(mode, &mut scores);
        }
        scores
    }

    /// No winner: two level players, or a leader without a result (`IsDrawMatch`).
    pub fn draw(&self) -> bool {
        self.settings.mode.rules().is_some_and(|m| match_rules::is_draw(m, &self.standings()))
    }

    pub fn best_ms(&self, k: usize) -> Option<u32> {
        self.seats.get(k)?.score.best_time
    }

    fn clock_ms(&self) -> u32 {
        u32::try_from(self.elapsed.as_millis()).unwrap_or(u32::MAX)
    }

    /// Match clock at which the race is stopped: the time limit, or the wait for the others after the first finish.
    fn deadline_ms(&self) -> Option<u32> {
        let first = self.seats.iter().filter_map(|s| s.done_ms).min();
        match_rules::race_deadline_ms(self.settings.mode.rules()?, &self.settings.rules, &self.track, first)
    }

    /// Time left on the shared clock; `None` without an end in sight.
    pub fn time_left_ms(&self) -> Option<u32> {
        Some(self.deadline_ms()?.saturating_sub(self.clock_ms())).filter(|_| self.pause.is_none())
    }

    /// A player's give-up key: `true` = start again. In the rounds the player is out and drives again with the others
    /// at the next start (manual p. 24); a lap race "is played in one go", there out means the same (draft).
    pub fn give_up(&mut self, k: usize) -> bool {
        if !self.settings.mode.single_run() {
            return true;
        }
        if let Some(s) = self.seats.get_mut(k).filter(|s| self.started && s.done_ms.is_none()) {
            s.out = true;
        }
        false
    }

    pub fn out(&self, k: usize) -> bool {
        self.seats.get(k).is_some_and(|s| s.out)
    }

    /// Takes this frame's state; `live` = the clock runs (no pause menu). Each event is returned once.
    /// The clock starts with the first player's start signal. A run still under way at the end does not count.
    pub fn update(&mut self, obs: &[Obs], now: Instant, live: bool) -> Event {
        let dt = self.last.replace(now).map_or(Duration::ZERO, |l| now.saturating_duration_since(l));
        let Some(mode) = self.settings.mode.rules().filter(|_| !self.over) else { return Event::None };
        if let Some(left) = self.pause {
            let left = if live { left.saturating_sub(dt) } else { left };
            self.pause = Some(left).filter(|l| !l.is_zero());
            if self.pause.is_some() {
                return Event::None;
            }
            // The limit is asked after the display, a tie at it does not prolong the match (0analysis of the original executable).
            self.over = match_rules::rounds_match_over(&self.settings.rules, &self.standings());
            if self.over {
                return Event::MatchOver;
            }
            self.next_round();
            return Event::NextRound;
        }
        if live && self.started {
            self.elapsed += dt;
        }
        let clock = self.clock_ms();
        // Taken before this frame's finishes: they count up to the end known so far.
        let deadline = self.deadline_ms().unwrap_or(u32::MAX);
        for (s, o) in self.seats.iter_mut().zip(obs) {
            if s.stale == Some(o.run) {
                continue;
            }
            s.stale = None;
            if s.run != Some(o.run) {
                s.first = s.run.is_none();
                (s.run, s.start_ms, s.finished, s.again) = (Some(o.run), None, None, false);
            }
            if o.running {
                self.started = true;
                s.start_ms.get_or_insert(if s.first { 0 } else { clock.saturating_sub(o.time_ms) });
            }
            if s.out {
                continue;
            }
            let start = s.start_ms.unwrap_or(clock);
            if mode == MatchMode::Laps && o.checkpoints > s.score.laps_nb_checkpoints {
                let at = start.saturating_add(o.finish_ms.unwrap_or(o.time_ms));
                if at <= deadline {
                    s.score.insert_laps_checkpoint(o.checkpoints, at);
                }
            }
            let Some(ms) = o.finish_ms.filter(|_| s.finished.is_none()) else { continue };
            s.finished = Some(now);
            if start.saturating_add(ms) > deadline {
                continue;
            }
            match mode {
                MatchMode::Laps => s.done_ms = Some(start.saturating_add(ms)),
                MatchMode::Rounds => {
                    s.done_ms = Some(start.saturating_add(ms));
                    s.score.insert_time(Some(ms));
                }
                MatchMode::TimeAttack => s.score.insert_time(Some(ms)),
            }
        }
        let all_done = mode != MatchMode::TimeAttack && self.seats.iter().all(|s| s.out || s.done_ms.is_some());
        if !(all_done || self.deadline_ms().is_some_and(|d| clock > d)) {
            return Event::None;
        }
        if mode == MatchMode::Rounds {
            let mut scores = self.standings();
            match_rules::end_round(&self.settings.rules, &mut scores);
            for p in scores {
                let k = p.player as usize;
                self.seats[k].score = p;
            }
            if self.settings.mode == Mode::Cup {
                self.over = true;
                return Event::MatchOver;
            }
            self.pause = Some(Duration::from_millis(u64::from(match_rules::ROUND_RESULT_PAUSE_MS)));
            return Event::RoundOver;
        }
        self.over = true;
        Event::MatchOver
    }

    /// Every player's time in the race that is over; `None` = did not finish it.
    pub fn race_times(&self) -> Vec<(u8, Option<u32>)> {
        self.seats.iter().enumerate().map(|(k, s)| (k as u8, s.done_ms)).collect()
    }

    /// Players whose finish is `delay` old: in a time attack they start again by themselves. Each finish is named once.
    pub fn restarts(&mut self, now: Instant, delay: Duration) -> Vec<usize> {
        if self.over || self.settings.mode != Mode::TimeAttack {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (k, s) in self.seats.iter_mut().enumerate() {
            if !s.again && s.finished.is_some_and(|t| now >= t + delay) {
                s.again = true;
                out.push(k);
            }
        }
        out
    }

    /// The standings: seat and score (`None` = nothing achieved), the winner first, in the original's order
    /// (`match_rules::sort_standings`).
    pub fn ranking(&self) -> Vec<(usize, Option<Score>)> {
        let score = |p: &PlayerScore| match self.settings.mode {
            Mode::Laps if self.seats[p.player as usize].done_ms.is_none() => {
                Some(Score::Checkpoints(p.laps_nb_checkpoints)).filter(|_| p.laps_nb_checkpoints > 0)
            }
            Mode::Rounds | Mode::Cup => Some(Score::Points(p.score)),
            _ => p.best_time.map(Score::Time),
        };
        self.standings().iter().map(|p| (p.player as usize, score(p))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three laps with an author time of 90 s.
    const TRACK: TrackInfo = TrackInfo { is_lap_race: true, nb_laps: 3, author_time_ms: 90_000 };

    struct Table {
        s: State,
        t: Instant,
        obs: Vec<Obs>,
    }

    impl Table {
        fn new(settings: Settings, players: usize) -> Table {
            let obs = vec![Obs { running: true, ..Default::default() }; players];
            let mut t = Table { s: State::new(settings, players, TRACK), t: Instant::now(), obs };
            assert!(!t.step(0), "the clock starts at 0");
            t
        }

        fn step(&mut self, ms: u64) -> bool {
            self.update(ms) == Event::MatchOver
        }

        fn update(&mut self, ms: u64) -> Event {
            self.t += Duration::from_millis(ms);
            for o in self.obs.iter_mut().filter(|o| o.finish_ms.is_none()) {
                o.time_ms += ms as u32;
            }
            self.s.update(&self.obs, self.t, true)
        }

        fn finish(&mut self, k: usize, ms: u32) {
            self.obs[k].finish_ms = Some(ms);
        }

        fn new_run(&mut self, k: usize) {
            self.obs[k].run += 1;
            (self.obs[k].finish_ms, self.obs[k].time_ms, self.obs[k].checkpoints) = (None, 0, 0);
        }

        fn order(&self) -> Vec<usize> {
            self.s.ranking().into_iter().map(|(k, _)| k).collect()
        }
    }

    fn time_attack(limit: u32) -> Settings {
        Settings { mode: Mode::TimeAttack, rules: MatchSettings { time_attack_limit_ms: limit, ..Default::default() }, ..Default::default() }
    }

    #[test]
    fn a_time_attack_ranks_the_best_run_of_each_player() {
        let mut t = Table::new(time_attack(300_000), 4);
        t.finish(0, 50_000);
        t.finish(1, 48_000);
        t.step(50_000);
        t.new_run(0);
        t.new_run(1);
        t.step(10_000);
        t.finish(0, 47_000);
        t.finish(1, 49_000);
        t.step(50_000);
        assert_eq!((t.s.best_ms(0), t.s.best_ms(1), t.s.best_ms(2)), (Some(47_000), Some(48_000), None));
        assert!(t.step(190_001), "300 s are over");
        let r = t.s.ranking();
        assert_eq!(r[0], (0, Some(Score::Time(47_000))));
        assert_eq!(r[2..], [(2, None), (3, None)], "players without a time last, in seat order");
    }

    #[test]
    fn on_equal_times_the_lower_player_number_wins() {
        let mut t = Table::new(time_attack(300_000), 3);
        t.finish(2, 48_000);
        t.step(48_000);
        assert_eq!(t.order(), [2, 0, 1]);
        t.finish(1, 48_000);
        t.step(3_000);
        assert_eq!(t.order(), [1, 2, 0], "also when it was set later");
    }

    #[test]
    fn a_run_under_way_when_the_time_is_up_does_not_count() {
        let mut t = Table::new(time_attack(60_000), 2);
        t.finish(0, 40_000);
        t.step(40_000);
        assert_eq!(t.s.time_left_ms(), Some(20_000));
        t.new_run(0);
        assert!(!t.step(20_000), "strictly past the limit");
        assert!(t.step(1));
        assert_eq!(t.s.time_left_ms(), Some(0));
        t.finish(0, 21_000);
        t.finish(1, 60_500);
        assert!(!t.step(500), "the end is reported once");
        assert_eq!((t.s.best_ms(0), t.s.best_ms(1)), (Some(40_000), None));
        assert!(t.s.restarts(t.t + Duration::from_secs(9), Duration::from_secs(3)).is_empty());
    }

    #[test]
    fn the_clock_waits_for_the_start_and_for_the_pause_menu() {
        let mut s = State::new(time_attack(10_000), 2, TRACK);
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let mut obs = [Obs::default(); 2];
        s.update(&obs, at(0), true);
        s.update(&obs, at(2_500), true);
        assert_eq!(s.time_left_ms(), Some(10_000), "countdown");
        obs[0].running = true;
        s.update(&obs, at(2_600), true);
        s.update(&obs, at(5_600), true);
        assert_eq!(s.time_left_ms(), Some(7_000));
        s.update(&obs, at(60_000), false);
        assert_eq!(s.time_left_ms(), Some(7_000), "paused");
        assert_eq!(s.update(&obs, at(67_001), true), Event::MatchOver);
    }

    #[test]
    #[cfg(feature = "mods")]
    fn a_race_of_a_cup_ends_once_and_tells_the_times() {
        let mut t = Table::new(Settings { mode: Mode::Cup, ..Default::default() }, 3);
        t.finish(1, 40_000);
        assert!(!t.step(40_000));
        t.finish(0, 41_000);
        assert!(!t.step(1_000), "the third still drives");
        assert!(!t.s.give_up(2));
        assert!(t.step(10), "no pause and no second round");
        assert_eq!(t.s.race_times(), [(0, Some(41_000)), (1, Some(40_000)), (2, None)]);
        let mut s = Settings { mode: Mode::Cup, ..Default::default() };
        s.set_count("0");
        assert_eq!(s.count(), Some(("Races:", 4)));
        s.set_count("6");
        (s.order, s.points) = (GridOrder::Standings, PointRule::Game);
        let mut back = Settings::default();
        s.to_text().lines().for_each(|l| back.read_line(l));
        assert_eq!(back, s);
    }

    #[test]
    fn a_finish_starts_that_player_again_once() {
        let mut t = Table::new(time_attack(300_000), 2);
        t.finish(1, 30_000);
        t.step(30_000);
        let d = Duration::from_secs(3);
        assert!(t.s.restarts(t.t + Duration::from_secs(2), d).is_empty());
        assert_eq!(t.s.restarts(t.t + d, d), [1]);
        assert!(t.s.restarts(t.t + d, d).is_empty());
        t.new_run(1);
        t.step(3_000);
        t.finish(1, 29_000);
        t.step(29_000);
        assert_eq!(t.s.restarts(t.t + d, d), [1]);
    }

    #[test]
    fn a_revenge_forgets_the_old_runs() {
        let mut t = Table::new(time_attack(60_000), 2);
        t.finish(0, 40_000);
        assert!(t.step(60_001));
        t.s.reset();
        assert!(!t.step(100), "the old finish is still in view");
        assert_eq!((t.s.best_ms(0), t.s.time_left_ms()), (None, Some(60_000)));
        t.new_run(0);
        t.new_run(1);
        t.step(100);
        t.step(1_000);
        assert_eq!((t.s.best_ms(0), t.s.time_left_ms()), (None, Some(59_000)));
    }

    #[test]
    fn limits_are_typed_as_minutes_and_seconds() {
        let mut s = Settings::default();
        assert_eq!(limit_text(s.rules.time_attack_limit_ms), "5:00");
        s.set_time_limit("7:30");
        assert_eq!(s.rules.time_attack_limit_ms, 450_000);
        for bad in ["", "x", "1:75"] {
            s.set_time_limit(bad);
            assert_eq!(s.rules.time_attack_limit_ms, 450_000, "{bad:?} keeps the old limit");
        }
        s.set_time_limit("10");
        assert_eq!(limit_text(s.rules.time_attack_limit_ms), "10:00");
        s.set_time_limit("4000000000");
        assert_eq!(limit_text(s.rules.time_attack_limit_ms), "10:00", "too large");
        s.set_time_limit("0");
        assert_eq!((s.time_limit_ms(), State::new(s, 2, TRACK).time_left_ms()), (Some(0), None), "0 = no end");
        let mut back = Settings::default();
        s.mode = Mode::Rounds;
        s.to_text().lines().for_each(|l| back.read_line(l));
        assert_eq!(back, s);
    }

    fn laps(limit: u32) -> Settings {
        Settings { mode: Mode::Laps, rules: MatchSettings { laps_time_limit_ms: limit, ..Default::default() }, ..Default::default() }
    }

    #[test]
    fn the_first_to_finish_the_laps_wins_and_the_others_get_a_wait() {
        let mut t = Table::new(laps(0), 3);
        assert_eq!(t.s.time_left_ms(), None, "no time limit by default");
        t.obs[0].checkpoints = 12;
        t.step(100_000);
        t.obs[1].checkpoints = 20;
        t.finish(1, 150_000);
        assert!(!t.step(50_000));
        // 90 s for 3 laps make 150 s for 5: a sixth of it and 5 s.
        assert_eq!(t.s.time_left_ms(), Some(30_000));
        t.obs[2].checkpoints = 15;
        t.step(10_000);
        t.obs[0].checkpoints = 15;
        t.step(10_000);
        assert!(t.step(10_001), "the wait is over");
        assert_eq!(
            t.s.ranking(),
            [(1, Some(Score::Time(150_000))), (2, Some(Score::Checkpoints(15))), (0, Some(Score::Checkpoints(15)))],
            "equal checkpoints: who passed the last one first"
        );
    }

    #[test]
    fn a_lap_race_ends_when_the_last_player_finishes_or_is_out() {
        let mut t = Table::new(laps(0), 2);
        t.obs[0].checkpoints = 3;
        t.step(20_000);
        assert!(!t.s.give_up(0), "no second run");
        assert!(t.s.out(0));
        t.obs[1].checkpoints = 20;
        t.finish(1, 90_000);
        assert!(t.step(70_000));
        assert_eq!(t.s.ranking(), [(1, Some(Score::Time(90_000))), (0, Some(Score::Checkpoints(3)))]);
        assert!(!t.s.give_up(1) && !t.s.out(1), "a finisher stays one");
    }

    #[test]
    fn the_time_limit_of_a_lap_race_counts_the_checkpoints() {
        let mut t = Table::new(laps(60_000), 3);
        t.obs[2].checkpoints = 7;
        t.step(30_000);
        t.obs[0].checkpoints = 6;
        t.step(29_000);
        // Passed after the end within the same frame.
        t.obs[0].checkpoints = 8;
        assert!(t.step(2_000));
        assert_eq!(t.s.ranking(), [(2, Some(Score::Checkpoints(7))), (0, Some(Score::Checkpoints(6))), (1, None)]);
    }

    #[test]
    fn the_lap_setting_wins_over_the_track() {
        let mut s = laps(0);
        assert_eq!(s.forced_laps(&TRACK), Some(5));
        assert_eq!(s.forced_laps(&TrackInfo { nb_laps: 5, ..TRACK }), None, "nothing to change");
        assert_eq!(time_attack(1).forced_laps(&TRACK), Some(1), "a time attack is one lap");
        assert_eq!(Settings::race().forced_laps(&TRACK), None);
        let point_to_point = TrackInfo { is_lap_race: false, nb_laps: 0, ..TRACK };
        assert_eq!((s.forced_laps(&point_to_point), s.plays_on(0), s.plays_on(1)), (None, false, true));
        s.set_count("0");
        assert_eq!(s.count(), Some(("Laps", 5)));
        s.set_count("12");
        assert_eq!(s.count(), Some(("Laps", 12)));
    }

    fn rounds(limit: u32) -> Settings {
        Settings { mode: Mode::Rounds, rules: MatchSettings { rounds_points_limit: limit, ..Default::default() }, ..Default::default() }
    }

    fn points(t: &Table) -> Vec<(usize, u32)> {
        let score = |s: Option<Score>| if let Some(Score::Points(n)) = s { n } else { panic!("{s:?}") };
        t.s.ranking().into_iter().map(|(k, s)| (k, score(s))).collect()
    }

    /// Lets the result display pass and starts the next round.
    fn next(t: &mut Table) {
        assert_eq!(t.update(4_999), Event::None);
        assert_eq!(t.update(1), Event::NextRound);
        assert_eq!(t.update(10), Event::None, "the old runs are still in view");
        (0..t.obs.len()).for_each(|k| t.new_run(k));
        assert_eq!(t.update(10), Event::None);
    }

    #[test]
    fn rounds_give_points_by_place_until_the_limit() {
        let mut t = Table::new(rounds(16), 3);
        assert_eq!(t.s.time_left_ms(), None, "no end before the first finish");
        t.finish(1, 60_000);
        assert_eq!(t.update(60_000), Event::None);
        // Author time 90 s: a sixth of it and 5 s for the others.
        assert_eq!(t.s.time_left_ms(), Some(20_000));
        t.finish(2, 70_000);
        t.update(10_000);
        assert_eq!(t.update(10_001), Event::RoundOver);
        assert_eq!((points(&t), t.s.time_left_ms()), (vec![(1, 10), (2, 6), (0, 0)], None));
        next(&mut t);
        assert!(!t.s.give_up(0), "no second run in a round");
        t.finish(2, 50_000);
        t.finish(1, 51_000);
        assert_eq!(t.update(51_000), Event::RoundOver, "everyone is in or out");
        assert_eq!(t.update(4_999), Event::None);
        assert_eq!(t.update(1), Event::MatchOver, "both reached the limit, no extra round");
        assert_eq!(points(&t), [(2, 16), (1, 16), (0, 0)], "level on points: the better best time");
        assert!(!t.s.draw(), "only two players can draw");
        assert_eq!(t.update(9_000), Event::None);
    }

    #[test]
    fn who_gave_up_drives_again_in_the_next_round() {
        let mut t = Table::new(rounds(50), 2);
        t.update(1_000);
        t.s.give_up(0);
        t.finish(1, 40_000);
        assert_eq!(t.update(39_000), Event::RoundOver);
        next(&mut t);
        assert!(!t.s.out(0));
        t.finish(0, 39_000);
        t.finish(1, 39_500);
        assert_eq!(t.update(39_500), Event::RoundOver);
        assert_eq!(points(&t), [(1, 16), (0, 10)]);
    }

    #[test]
    fn a_round_nobody_finishes_gives_nothing() {
        let mut t = Table::new(rounds(50), 2);
        t.update(1_000);
        t.s.give_up(0);
        t.s.give_up(1);
        assert_eq!(t.update(10), Event::RoundOver);
        assert_eq!(points(&t), [(0, 0), (1, 0)]);
        assert!(t.s.draw());
        next(&mut t);
    }

    #[test]
    #[cfg(feature = "mods")]
    fn the_plain_race_is_not_offered() {
        let mut m = Mode::Race;
        let seen: Vec<Mode> = (0..5).map(|_| { m = m.next(); m }).collect();
        assert_eq!(seen, [Mode::TimeAttack, Mode::Rounds, Mode::Laps, Mode::Cup, Mode::TimeAttack]);
        assert_eq!(Mode::from_word("race"), None);
    }
}
