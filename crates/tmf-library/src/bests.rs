//! Own best times and medals. The game's lists and the launcher rate by the same rules, from the same sources: the own
//! records, the own replays and the original's score table. Foreign replays, runs with game modes and runs on own
//! blocks count nowhere.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use tmf_rules::{GameMode, Medal, MedalTargets, PersonalBest, Score};

use crate::{MapEntry, MapType, ReplayEntry, TrackRef};

pub fn game_mode(t: MapType) -> GameMode {
    match t {
        MapType::Platform => GameMode::Platform,
        MapType::Stunts => GameMode::Stunts,
        MapType::Puzzle => GameMode::Puzzle,
        MapType::Race | MapType::Other => GameMode::Race,
    }
}

/// What rating a track needs of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub medals: MedalTargets,
    pub own_blocks: bool,
}

impl From<&MapEntry> for Limits {
    fn from(m: &MapEntry) -> Limits {
        let mode = game_mode(m.map_type);
        // The index keeps zero thresholds (Platform gold) and the author score.
        Limits { medals: MedalTargets::from_header(mode, [m.bronze_ms, m.silver_ms, m.gold_ms], m.author_ms, m.author_score), own_blocks: m.own_blocks }
    }
}

impl From<&TrackRef> for Limits {
    fn from(t: &TrackRef) -> Limits {
        let mode = game_mode(t.map_type);
        Limits { medals: MedalTargets::from_header(mode, [t.bronze_ms, t.silver_ms, t.gold_ms], t.author_ms, t.author_score), own_blocks: false }
    }
}

/// Whether a replay in the index is a run of the player: what a game saved by itself, and everything in our replay folder.
pub fn is_own_replay(autosave: bool, path: &Path, own_root: Option<&Path>) -> bool {
    autosave || own_root.is_some_and(|r| path.starts_with(r))
}

/// Fastest time per track UID over the player's own runs only. Replays of other drivers (campaign downloads, TMX, the
/// player's Replays folder) never count: the original keeps personal bests and medals in the profile's scores, not in
/// replay files.
pub fn own_times(replays: &[ReplayEntry], own_root: Option<&Path>) -> HashMap<String, u32> {
    let mut best: HashMap<String, u32> = HashMap::new();
    for r in replays {
        let Some(t) = r.time_ms else { continue };
        if is_own_replay(r.autosave, r.file.path(), own_root) {
            best.entry(r.map_uid.clone()).and_modify(|b| *b = (*b).min(t)).or_insert(t);
        }
    }
    best
}

/// All by track UID.
#[derive(Clone, Debug, Default)]
pub struct Bests {
    /// [`own_times`].
    pub replays: HashMap<String, u32>,
    /// Best times of the original's score table.
    pub original: HashMap<String, u32>,
    /// [`crate::records::RecordStore::scan`].
    pub records: HashMap<String, PersonalBest>,
}

impl Bests {
    fn is_timed(l: &Limits) -> bool {
        matches!(l.medals.mode, GameMode::Race | GameMode::Puzzle)
    }

    /// Best time from replays and the original's table.
    pub fn time(&self, uid: &str, l: &Limits) -> Option<u32> {
        let own = self.replays.get(uid).copied().filter(|_| !l.own_blocks);
        let original = self.original.get(uid).copied().filter(|_| Self::is_timed(l));
        own.into_iter().chain(original).min()
    }

    /// Best result in the unit of the track's mode. A time says nothing about points or respawns.
    pub fn score(&self, uid: &str, l: &Limits) -> Option<Score> {
        let record = self.records.get(uid).and_then(PersonalBest::score).filter(|_| !l.own_blocks);
        better(record, self.time(uid, l).filter(|_| Self::is_timed(l)))
    }

    pub fn medal(&self, uid: &str, l: &Limits) -> Medal {
        self.score(uid, l).map_or(Medal::None, |s| l.medals.medal(&s))
    }
}

fn better(record: Option<Score>, time_ms: Option<u32>) -> Option<Score> {
    match (record, time_ms.map(|time_ms| Score::Time { time_ms })) {
        (Some(a), Some(b)) => Some(if b.is_better_than(&a) { b } else { a }),
        (a, b) => a.or(b),
    }
}

/// The profile the game was last played with, from its `profiles/index.txt`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActiveProfile {
    pub records: PathBuf,
    /// Name of the profile of the original game whose scores belong to it.
    pub original: Option<String>,
}

impl ActiveProfile {
    /// `data`: the app's data folder.
    pub fn read(data: &Path) -> ActiveProfile {
        let index = std::fs::read_to_string(data.join("profiles").join("index.txt")).unwrap_or_default();
        let id = index.lines().find_map(|l| l.strip_prefix("active=")).map(str::trim).filter(|i| !i.is_empty()).unwrap_or(DEFAULT_PROFILE);
        let row = index.lines().filter(|l| !l.starts_with("active=")).map(|l| l.split('\t').collect::<Vec<_>>()).find(|c| c[0] == id);
        let original = row.as_ref().and_then(|c| c.get(2).filter(|o| !o.is_empty()).or(c.get(1))).map(|o| o.trim().to_string());
        // An id that is no plain word names no folder.
        let plain = id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        let records = if id == DEFAULT_PROFILE || !plain { data.join("records") } else { data.join("profiles").join(id).join("records") };
        ActiveProfile { records, original }
    }
}

/// Its records lie in the data folder itself.
const DEFAULT_PROFILE: &str = "default";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Environment, FileMeta, ModRun};
    use tmf_rules::RunResult;

    fn limits(mode: GameMode, [b, s, g, a]: [u32; 4]) -> Limits {
        Limits { medals: MedalTargets::from_header(mode, [Some(b), Some(s), Some(g)], Some(a), Some(0)), own_blocks: false }
    }

    fn record(mode: GameMode, time: u32, respawns: u32) -> PersonalBest {
        let best = RunResult { mode, finish_time_ms: Some(time), respawns, stunts_score: None, laps: Vec::new(), splits: Vec::new() };
        PersonalBest { best: Some(best), ..Default::default() }
    }

    #[test]
    fn the_best_of_all_sources_counts() {
        let l = limits(GameMode::Race, [30_000, 25_000, 20_000, 18_000]);
        let mut b = Bests::default();
        assert_eq!((b.score("U", &l), b.medal("U", &l)), (None, Medal::None));
        b.records.insert("U".into(), record(GameMode::Race, 24_000, 0));
        assert_eq!(b.medal("U", &l), Medal::Silver);
        b.replays.insert("U".into(), 19_000);
        assert_eq!(b.medal("U", &l), Medal::Gold);
        b.original.insert("U".into(), 17_500);
        assert_eq!((b.score("U", &l), b.medal("U", &l)), (Some(Score::Time { time_ms: 17_500 }), Medal::Author));
    }

    #[test]
    fn a_time_says_nothing_about_respawns_and_own_blocks_count_nowhere() {
        let p = limits(GameMode::Platform, [10, 3, 0, 9_000]);
        let mut b = Bests { replays: HashMap::from([("U".into(), 1)]), original: HashMap::from([("U".into(), 1)]), ..Default::default() };
        assert_eq!(b.score("U", &p), None);
        b.records.insert("U".into(), record(GameMode::Platform, 9_500, 0));
        assert_eq!(b.medal("U", &p), Medal::Gold);
        let own = Limits { own_blocks: true, ..limits(GameMode::Race, [4, 3, 2, 1]) };
        let b = Bests { replays: HashMap::from([("U".into(), 1)]), records: HashMap::from([("U".into(), record(GameMode::Race, 1, 0))]), ..Default::default() };
        assert_eq!((b.score("U", &own), b.medal("U", &own)), (None, Medal::None));
    }

    #[test]
    fn foreign_runs_and_runs_with_modes_give_no_best_time() {
        let rep = |path: &str, uid: &str, ms: Option<u32>, autosave: bool| ReplayEntry {
            file: FileMeta { path: path.into(), size: 0, mtime_ns: 0 },
            map_uid: uid.into(),
            time_ms: ms,
            player_raw: String::new(),
            player_clean: String::new(),
            login: String::new(),
            environment: Environment::Stadium,
            map_author: String::new(),
            autosave,
            mods: ms.is_none().then(|| ModRun { modes: "portals".into(), time_ms: Some(5) }),
        };
        let replays = [
            rep("C:/Docs/Replays/other.Replay.Gbx", "U", Some(17_000), false),
            rep("C:/x/replays/mine.Replay.Gbx", "U", Some(24_000), false),
            rep("C:/x/replays/portals.Replay.Gbx", "U", None, false),
            rep("C:/x/replays/portals-only.Replay.Gbx", "P", None, false),
            rep("C:/Docs/Replays/Autosaves/old.Replay.Gbx", "V", Some(30_000), true),
            rep("C:/Docs/Replays/foreign.Replay.Gbx", "W", Some(1_000), false),
        ];
        let best = own_times(&replays, Some(Path::new("C:/x/replays")));
        assert_eq!(best, HashMap::from([("U".into(), 24_000), ("V".into(), 30_000)]));
        assert!(!is_own_replay(false, Path::new("C:/x/replays2/a.Replay.Gbx"), Some(Path::new("C:/x/replays"))));
    }

    #[test]
    fn the_active_profile_names_its_folder() {
        let data = std::env::temp_dir().join(format!("tmf-active-{}", std::process::id()));
        assert_eq!(ActiveProfile::read(&data), ActiveProfile { records: data.join("records"), original: None });
        std::fs::create_dir_all(data.join("profiles")).unwrap();
        let read = |t: &str| {
            std::fs::write(data.join("profiles").join("index.txt"), t).unwrap();
            ActiveProfile::read(&data)
        };
        let two = "default\tFirst\nann\tAnn\tann_old\t$f00Ann\n";
        assert_eq!(read(&format!("active=default\n{two}")), ActiveProfile { records: data.join("records"), original: Some("First".into()) });
        assert_eq!(read(&format!("active=ann\n{two}")), ActiveProfile { records: data.join("profiles/ann/records"), original: Some("ann_old".into()) });
        assert_eq!(read("active=../evil\n").records, data.join("records"));
        std::fs::remove_dir_all(&data).unwrap();
    }
}
