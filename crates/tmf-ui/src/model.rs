//! Plain data between client and UI: state in (`UiState`), actions out (`UiAction`).
//! Nothing here knows egui, wgpu or winit.

use std::path::PathBuf;

use crate::settings::Settings;

pub use tmf_rules::{GameMode, MedalTargets, Score};

/// Short English label of a game mode.
pub fn mode_label(mode: GameMode) -> &'static str {
    match mode {
        GameMode::Race => "Race",
        GameMode::Platform => "Platform",
        GameMode::Stunts => "Stunts",
        GameMode::Puzzle => "Puzzle",
    }
}

/// A score threshold or difference in the mode's main unit as text.
pub fn format_target(mode: GameMode, value: u32) -> String {
    match mode {
        GameMode::Race | GameMode::Puzzle => format_time(value),
        GameMode::Platform => format!("{value} Respawns"),
        GameMode::Stunts => format!("{value} points"),
    }
}

/// Environments of TrackMania Nations/United Forever.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Environment {
    Stadium,
    Desert,
    Snow,
    Rally,
    Island,
    Coast,
    Bay,
}

impl Environment {
    pub const ALL: [Environment; 7] = [
        Environment::Stadium,
        Environment::Desert,
        Environment::Snow,
        Environment::Rally,
        Environment::Island,
        Environment::Coast,
        Environment::Bay,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Environment::Stadium => "Stadium",
            Environment::Desert => "Desert",
            Environment::Snow => "Snow",
            Environment::Rally => "Rally",
            Environment::Island => "Island",
            Environment::Coast => "Coast",
            Environment::Bay => "Bay",
        }
    }

    /// Identifying colour for chips and dots (sRGB).
    pub fn color(self) -> [u8; 3] {
        match self {
            Environment::Stadium => [90, 170, 255],
            Environment::Desert => [240, 170, 70],
            Environment::Snow => [170, 225, 245],
            Environment::Rally => [190, 140, 90],
            Environment::Island => [90, 210, 150],
            Environment::Coast => [80, 190, 210],
            Environment::Bay => [150, 150, 245],
        }
    }
}

/// Medal tiers, worst first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Medal {
    None,
    Bronze,
    Silver,
    Gold,
    Author,
}

impl Medal {
    pub fn label(self) -> &'static str {
        match self {
            Medal::None => "none",
            Medal::Bronze => "Bronze",
            Medal::Silver => "Silver",
            Medal::Gold => "Gold",
            Medal::Author => "Author",
        }
    }

    /// Medal colour (sRGB).
    pub fn color(self) -> [u8; 3] {
        match self {
            Medal::None => [95, 100, 112],
            Medal::Bronze => [205, 127, 50],
            Medal::Silver => [200, 205, 215],
            Medal::Gold => [255, 205, 50],
            Medal::Author => [60, 220, 90],
        }
    }
}

impl From<tmf_rules::Medal> for Medal {
    fn from(m: tmf_rules::Medal) -> Medal {
        match m {
            tmf_rules::Medal::None => Medal::None,
            tmf_rules::Medal::Bronze => Medal::Bronze,
            tmf_rules::Medal::Silver => Medal::Silver,
            tmf_rules::Medal::Gold => Medal::Gold,
            tmf_rules::Medal::Author => Medal::Author,
        }
    }
}

impl From<Medal> for tmf_rules::Medal {
    fn from(m: Medal) -> tmf_rules::Medal {
        match m {
            Medal::None => tmf_rules::Medal::None,
            Medal::Bronze => tmf_rules::Medal::Bronze,
            Medal::Silver => tmf_rules::Medal::Silver,
            Medal::Gold => tmf_rules::Medal::Gold,
            Medal::Author => tmf_rules::Medal::Author,
        }
    }
}

/// Slim track entry for the list (`tmf-library` supplies the header values).
#[derive(Clone, Debug)]
pub struct TrackEntry {
    /// Raw name with TM colour codes (`$f00Red$z`).
    pub name: String,
    pub environment: Environment,
    pub author: String,
    pub author_time_ms: u32,
    pub best_time_ms: Option<u32>,
    pub path: PathBuf,
    pub mode: GameMode,
    /// Laps from the header (0 = track without start/finish block).
    pub laps: u32,
    /// Medal thresholds in the unit of the mode (time, respawns or points).
    pub medals: MedalTargets,
    /// Best own result from the client's records (in the unit of the mode).
    pub best_score: Option<Score>,
}

impl TrackEntry {
    /// Best known result: for Race/Puzzle the faster of library time (`best_time_ms`) and record, otherwise
    /// the record only (a replay time alone says nothing about respawns or points).
    pub fn best(&self) -> Option<Score> {
        let from_time = matches!(self.mode, GameMode::Race | GameMode::Puzzle)
            .then_some(self.best_time_ms)
            .flatten()
            .map(|time_ms| Score::Time { time_ms });
        match (self.best_score, from_time) {
            (Some(a), Some(b)) => Some(if b.is_better_than(&a) { b } else { a }),
            (a, b) => a.or(b),
        }
    }

    /// Medal of the best result; no header thresholds, no medal (no guessed fallback).
    pub fn medal(&self) -> Medal {
        self.best().map_or(Medal::None, |s| self.medals.medal(&s).into())
    }
}

/// A replay of a track.
#[derive(Clone, Debug)]
pub struct ReplayEntry {
    /// Player name, may contain colour codes.
    pub player: String,
    pub time_ms: u32,
    /// Pre-formatted date (the UI does not parse timestamps).
    pub date: String,
    pub path: PathBuf,
    /// `true` for own replays (highlighted).
    pub own: bool,
}

/// Screens. `Settings` can be reached from the main menu or the pause menu; the UI remembers where "Back" leads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Screen {
    MainMenu,
    TrackSelect,
    Replays,
    Settings,
    /// Racing: HUD only, the UI accepts no input except Esc/Start (pause) and F3 (FPS).
    Race,
    Pause,
    /// Track is loading (`UiState.loading`); Esc/B reports `LeaveTrack`.
    Loading,
}

/// Race phase for the HUD.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RacePhase {
    /// Number 3, 2, 1.
    Countdown(u8),
    /// "GO!" shortly after the start (the client holds the phase for about 1 s).
    Go,
    Running,
    Finished(FinishInfo),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FinishInfo {
    pub mode: GameMode,
    pub time_ms: u32,
    pub respawns: u32,
    pub stunts_score: Option<u32>,
    pub medal: Medal,
    pub new_record: bool,
    /// The medal is better than every earlier one on this track.
    pub new_medal: bool,
    /// Difference to the previous best in the mode's main unit (ms, respawns or points):
    /// negative = better for time and respawns, positive = better for points.
    pub delta: Option<i64>,
    /// Next higher medal and its threshold in the unit of the mode.
    pub next_medal: Option<(Medal, u32)>,
    /// Fastest lap of this run (multi-lap tracks only).
    pub best_lap_ms: Option<u32>,
}

impl Default for FinishInfo {
    fn default() -> Self {
        FinishInfo {
            mode: GameMode::Race,
            time_ms: 0,
            respawns: 0,
            stunts_score: None,
            medal: Medal::None,
            new_record: false,
            new_medal: false,
            delta: None,
            next_medal: None,
            best_lap_ms: None,
        }
    }
}

impl FinishInfo {
    /// Plain race finish (demo and tests).
    pub fn race(time_ms: u32, medal: Medal, new_record: bool, delta_ms: Option<i64>) -> FinishInfo {
        FinishInfo { time_ms, medal, new_record, delta: delta_ms, ..Default::default() }
    }
}

/// Last split time; `seq` counts up so the UI can recognise a new display.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Split {
    pub index: u16,
    /// Negative = faster than the best time (green), positive = slower (red).
    pub diff_ms: i32,
    pub seq: u32,
}

#[derive(Clone, Debug)]
pub struct RaceHud {
    pub phase: RacePhase,
    pub speed_kmh: f32,
    /// Race time since the end of the countdown.
    pub time_ms: i32,
    /// Checkpoints already passed.
    pub checkpoint: u16,
    pub checkpoints_total: u16,
    pub split: Option<Split>,
    pub best_time_ms: Option<u32>,
    pub mode: GameMode,
    /// Current lap (1-based) and lap count; shown only with `show_laps`.
    pub lap: u32,
    pub laps_total: u32,
    pub show_laps: bool,
    pub lap_time_ms: u32,
    pub respawns: u32,
    /// Platform: respawn counter, large next to the time.
    pub show_respawns: bool,
    pub stunts_score: Option<u32>,
    /// Stunts: time limit minus race time; negative once over the limit.
    pub stunts_time_left_ms: Option<i64>,
}

impl Default for RaceHud {
    fn default() -> Self {
        RaceHud {
            phase: RacePhase::Running,
            speed_kmh: 0.0,
            time_ms: 0,
            checkpoint: 0,
            checkpoints_total: 0,
            split: None,
            best_time_ms: None,
            mode: GameMode::Race,
            lap: 1,
            laps_total: 1,
            show_laps: false,
            lap_time_ms: 0,
            respawns: 0,
            show_respawns: false,
            stunts_score: None,
            stunts_time_left_ms: None,
        }
    }
}

/// What the graphics settings may offer (the client knows the hardware, not the UI).
#[derive(Clone, Debug)]
pub struct VideoCaps {
    pub resolutions: Vec<[u32; 2]>,
    /// Highest supported MSAA level (1, 2, 4 or 8).
    pub max_msaa: u8,
    pub max_anisotropy: u8,
}

impl Default for VideoCaps {
    fn default() -> Self {
        VideoCaps {
            resolutions: vec![[1280, 720], [1600, 900], [1920, 1080], [2560, 1440], [3840, 2160]],
            max_msaa: 8,
            max_anisotropy: 16,
        }
    }
}

/// Everything the UI needs from the client per frame. The client owns this state, the UI only reads it.
/// Expensive lists carry a version number: a change makes the UI rebuild its index.
#[derive(Clone, Debug)]
pub struct UiState {
    /// Screen requested by the client. When this value changes the UI adopts it; internal
    /// navigation (main menu -> track selection -> ...) is done by the UI alone.
    pub screen: Screen,
    pub tracks: Vec<TrackEntry>,
    /// Increment on every change to `tracks`.
    pub tracks_version: u64,
    /// Replays of the track `replays_track` (answer to `UiAction::RequestReplays`).
    pub replays: Vec<ReplayEntry>,
    pub replays_track: Option<PathBuf>,
    pub settings: Settings,
    pub video: VideoCaps,
    /// Names of the output devices for the sound tab; the client reads them once when it opens.
    pub audio_devices: Vec<String>,
    pub race: RaceHud,
    /// The client draws the original race HUD: the egui race screen only takes keys and shows
    /// the FPS line and the finish panel.
    pub original_hud: bool,
    /// Interface switched off (numpad *): the own fallback HUD draws nothing either. Draft: the original's effect is not established.
    pub hud_hidden: bool,
    /// Name of the running track (pause menu), raw name with colour codes.
    pub current_track_name: String,
    pub fps: f32,
    pub frame_ms: f32,
    pub gamepad_connected: bool,
    /// Inhalt des Lade-Bildschirms.
    pub loading: Option<LoadingInfo>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoadingInfo {
    /// Raw name with colour codes.
    pub track_name: String,
    /// Short description of what is being loaded.
    pub detail: String,
    /// Set when loading failed.
    pub error: Option<String>,
}

impl Default for UiState {
    fn default() -> Self {
        UiState {
            screen: Screen::MainMenu,
            tracks: Vec::new(),
            tracks_version: 0,
            replays: Vec::new(),
            replays_track: None,
            settings: Settings::default(),
            video: VideoCaps::default(),
            audio_devices: Vec::new(),
            race: RaceHud::default(),
            original_hud: false,
            hud_hidden: false,
            current_track_name: String::new(),
            fps: 0.0,
            frame_ms: 0.0,
            gamepad_connected: false,
            loading: None,
        }
    }
}

/// Request from the UI to the client.
#[derive(Clone, Debug, PartialEq)]
pub enum UiAction {
    /// Load the track and start the race (afterwards `state.screen = Race`).
    PlayTrack { path: PathBuf },
    /// Play a replay.
    WatchReplay { path: PathBuf },
    /// Load the replays of a track and store them in `state.replays` / `replays_track`.
    RequestReplays { track: PathBuf },
    /// Settings changed (on every step, also while dragging a slider);
    /// the client takes them into `state.settings` and applies only what changed.
    ApplySettings(Box<Settings>),
    /// Settings left or binding finished: save to disk now.
    SaveSettings,
    /// Esc/Start while racing: the client pauses and sets `state.screen = Pause`.
    OpenPause,
    /// Pause: resume the race (`state.screen = Race`).
    Resume,
    /// Restart the track (pause or finish screen); afterwards `state.screen = Race`.
    Restart,
    /// Leave the track; the client ends the race and sets `state.screen = TrackSelect` (or `MainMenu`).
    LeaveTrack,
    /// Quit the program.
    Quit,
}

/// `83456` -> `1:23.456`, `23456` -> `23.456`.
pub fn format_time(ms: u32) -> String {
    let m = ms / 60_000;
    let s = (ms / 1000) % 60;
    let r = ms % 1000;
    if m > 0 { format!("{m}:{s:02}.{r:03}") } else { format!("{s}.{r:03}") }
}

/// Like `format_time`, but always with minutes for the running race time: `0:23.456`.
pub fn format_race_time(ms: i32) -> String {
    let neg = ms < 0;
    let a = ms.unsigned_abs();
    let m = a / 60_000;
    let s = (a / 1000) % 60;
    let r = a % 1000;
    format!("{}{m}:{s:02}.{r:03}", if neg { "-" } else { "" })
}

/// Vorzeichenbehaftete Differenz: `-0.123` / `+1.456` / `+1:02.000`.
pub fn format_delta(ms: i32) -> String {
    let sign = if ms < 0 { '-' } else { '+' };
    let a = ms.unsigned_abs();
    if a >= 60_000 { format!("{sign}{}", format_time(a)) } else { format!("{sign}{}.{:03}", a / 1000, a % 1000) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_formats() {
        assert_eq!(format_time(23_456), "23.456");
        assert_eq!(format_time(83_456), "1:23.456");
        assert_eq!(format_race_time(5), "0:00.005");
        assert_eq!(format_race_time(83_456), "1:23.456");
        assert_eq!(format_delta(-123), "-0.123");
        assert_eq!(format_delta(1456), "+1.456");
        assert_eq!(format_delta(62_000), "+1:02.000");
    }

    fn entry(mode: GameMode, medals: MedalTargets) -> TrackEntry {
        TrackEntry {
            name: "t".into(),
            environment: Environment::Stadium,
            author: "a".into(),
            author_time_ms: 30_500,
            best_time_ms: None,
            path: PathBuf::new(),
            mode,
            laps: 0,
            medals,
            best_score: None,
        }
    }

    #[test]
    fn race_medals_come_from_the_header_targets() {
        let m = MedalTargets::from_header(GameMode::Race, [Some(40_000), Some(35_000), Some(31_000)], Some(30_500), None);
        let mut t = entry(GameMode::Race, m);
        assert_eq!(t.medal(), Medal::None);
        for (ms, medal) in
            [(30_000, Medal::Author), (30_900, Medal::Gold), (34_000, Medal::Silver), (39_000, Medal::Bronze), (50_000, Medal::None)]
        {
            t.best_time_ms = Some(ms);
            assert_eq!(t.medal(), medal, "{ms}");
        }
        t.best_time_ms = Some(30_000);
        t.best_score = Some(Score::Time { time_ms: 30_900 });
        assert_eq!(t.best(), Some(Score::Time { time_ms: 30_000 }), "faster library time wins");
    }

    #[test]
    fn no_header_times_no_medal_and_no_guess() {
        let m = MedalTargets::from_header(GameMode::Race, [None; 3], None, None);
        let mut t = entry(GameMode::Race, m);
        t.best_time_ms = Some(1);
        assert_eq!(t.medal(), Medal::None);
    }

    #[test]
    fn platform_and_stunts_are_never_rated_by_time() {
        let p = MedalTargets::from_header(GameMode::Platform, [Some(10), Some(3), Some(0)], Some(23_330), Some(0));
        let mut t = entry(GameMode::Platform, p);
        t.best_time_ms = Some(1_000);
        assert_eq!(t.medal(), Medal::None, "a replay time says nothing about respawns");
        t.best_score = Some(Score::Platform { respawns: 2, time_ms: 90_000 });
        assert_eq!(t.medal(), Medal::Silver);
        let s = MedalTargets::from_header(GameMode::Stunts, [Some(80), Some(140), Some(200)], Some(17_160), Some(235));
        let mut t = entry(GameMode::Stunts, s);
        t.best_time_ms = Some(1_000);
        assert_eq!(t.medal(), Medal::None);
        t.best_score = Some(Score::Stunts { points: 150, time_ms: 60_000 });
        assert_eq!(t.medal(), Medal::Silver);
    }

    #[test]
    fn targets_are_shown_in_the_unit_of_the_mode() {
        assert_eq!(format_target(GameMode::Race, 29_000), "29.000");
        assert_eq!(format_target(GameMode::Platform, 3), "3 Respawns");
        assert_eq!(format_target(GameMode::Stunts, 140), "140 points");
        assert_eq!(Medal::from(tmf_rules::Medal::Gold), Medal::Gold);
    }
}
