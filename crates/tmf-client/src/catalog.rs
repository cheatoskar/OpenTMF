//! Track and replay index for the menus (tmf-library), read-only on the user's files.
//! The cached index is shown at once; a background scan replaces it when done.

use crate::records::RecordStore;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use tmf_library::{Library, MapEntry, MapQuery, MapType};
use tmf_rules::{GameMode, Medal, MedalTargets, Score};
use tmf_ui::{Environment, ReplayEntry, TrackEntry};

/// Our own replays (`tmf_replay::ReplayStore::default_root`), so autosaves show up as ghosts.
pub fn own_replays_root() -> Option<PathBuf> {
    tmf_paths::own_replays_dir()
}

/// The game's `Tracks` folders of the chosen install (`--packs` decides the Wine prefix) plus ours.
fn roots(packs: Option<&Path>) -> Vec<PathBuf> {
    let mut r = tmf_paths::tracks_dirs_for(packs);
    r.extend(own_replays_root());
    r.extend(editor_tracks_dir());
    r.extend(downloads_tracks_dir());
    r
}

/// Track downloads of the TMX client (`tmf-tmx`): `<data dir>/downloads/Tracks`, laid out like the game's `Tracks`.
pub fn downloads_tracks_dir() -> Option<PathBuf> {
    tmf_paths::data_dir().map(|d| d.join("downloads").join("Tracks"))
}

/// Where `tmf-editor-app` saves (its contract: `<data dir>/editor/Tracks`).
pub fn editor_tracks_dir() -> Option<PathBuf> {
    tmf_paths::data_dir().map(|d| d.join("editor").join("Tracks"))
}

pub fn ui_env(e: tmf_library::Environment) -> Option<Environment> {
    use tmf_library::Environment as L;
    Some(match e {
        L::Stadium => Environment::Stadium,
        L::Desert => Environment::Desert,
        L::Snow => Environment::Snow,
        L::Rally => Environment::Rally,
        L::Island => Environment::Island,
        L::Coast => Environment::Coast,
        L::Bay => Environment::Bay,
        L::Highlands | L::Unknown => return None,
    })
}

fn game_mode(t: MapType) -> GameMode {
    match t {
        MapType::Platform => GameMode::Platform,
        MapType::Stunts => GameMode::Stunts,
        MapType::Puzzle => GameMode::Puzzle,
        MapType::Race | MapType::Other => GameMode::Race,
    }
}

/// Medal targets in the unit of the mode; the index keeps zero thresholds (Platform gold) and the author score.
fn medal_targets(m: &MapEntry, mode: GameMode) -> MedalTargets {
    MedalTargets::from_header(mode, [m.bronze_ms, m.silver_ms, m.gold_ms], m.author_ms, m.author_score)
}

/// Medal targets read from a challenge file that is not in the index (campaign tracks of the game folder).
pub fn header_medals(path: &Path) -> Option<MedalTargets> {
    let md = std::fs::metadata(path).ok()?;
    let meta = tmf_library::FileMeta { path: path.to_string_lossy().into_owned(), size: md.len(), mtime_ns: 0 };
    match tmf_library::read_record(meta) {
        tmf_library::Record::Map(m) => Some(medal_targets(&m, game_mode(m.map_type))),
        _ => None,
    }
}

/// Medal of the best own result: our record, else on Race/Puzzle the fastest indexed replay (as the
/// track list's `TrackEntry::best`).
fn medal_of(m: &MapEntry, record: Option<Score>, replay_ms: Option<u32>) -> Medal {
    let mode = game_mode(m.map_type);
    let from_time = matches!(mode, GameMode::Race | GameMode::Puzzle).then_some(replay_ms).flatten().map(|time_ms| Score::Time { time_ms });
    let best = match (record, from_time) {
        (Some(a), Some(b)) => Some(if b.is_better_than(&a) { b } else { a }),
        (a, b) => a.or(b),
    };
    best.map_or(Medal::None, |s| medal_targets(m, mode).medal(&s))
}

fn date(mtime_ns: i64) -> String {
    let d = crate::platform::utc_from_unix((mtime_ns.max(0) / 1_000_000_000) as u64);
    format!("{:02}.{:02}.{:04}", d[2], d[1], d[0])
}

fn is_own(path: &Path, own_root: Option<&Path>) -> bool {
    own_root.is_some_and(|r| path.starts_with(r))
}

fn own_best_of(replays: &[tmf_library::ReplayEntry], own_root: Option<&Path>) -> HashMap<String, u32> {
    let mut best: HashMap<String, u32> = HashMap::new();
    for r in replays {
        let Some(t) = r.time_ms else { continue };
        if is_own_replay(r.autosave, r.file.path(), own_root) {
            best.entry(r.map_uid.clone()).and_modify(|b| *b = (*b).min(t)).or_insert(t);
        }
    }
    best
}

fn is_own_replay(autosave: bool, path: &Path, own_root: Option<&Path>) -> bool {
    autosave || is_own(path, own_root)
}

/// `A01-Race.Replay.gbx` next to `A01-Race.Challenge.Gbx`, when it belongs to the track.
fn sibling_replay(track: &Path, uid: &str) -> Option<ReplayEntry> {
    let name = track.file_name()?.to_string_lossy().into_owned();
    let stem = name.to_ascii_lowercase().strip_suffix(".challenge.gbx").map(|s| name[..s.len()].to_string())?;
    let want = format!("{stem}.replay.gbx").to_ascii_lowercase();
    let file = std::fs::read_dir(track.parent()?).ok()?.flatten().find(|e| e.file_name().to_string_lossy().to_ascii_lowercase() == want)?;
    let md = file.metadata().ok()?;
    let path = file.path();
    let meta = tmf_library::FileMeta { path: path.to_string_lossy().into_owned(), size: md.len(), mtime_ns: 0 };
    match tmf_library::read_record(meta) {
        tmf_library::Record::Replay(r) if r.map_uid == uid => {
            Some(ReplayEntry { player: r.player_raw, time_ms: r.time_ms?, date: String::new(), path, own: false })
        }
        _ => None,
    }
}

pub struct Catalog {
    lib: Library,
    pub tracks: Vec<TrackEntry>,
    pub version: u64,
    scan: Option<Receiver<Library>>,
    packs: Option<PathBuf>,
    records: RecordStore,
    /// Best times by UID from the original's score table of the active profile (read only).
    original_best: HashMap<String, u32>,
    /// Read once per [`Self::rebuild`] (a finish saves and then refreshes): the campaign medal sums ask for every
    /// track of every campaign, which opened one `.rec` file per track and walked all replays per group.
    own_best: HashMap<String, u32>,
    stored: HashMap<String, tmf_rules::PersonalBest>,
}

impl Catalog {
    pub fn start(packs: Option<PathBuf>, records: RecordStore) -> Catalog {
        let cache = tmf_library::default_cache_path();
        let mut c = Catalog {
            lib: Library::load_cached(&cache),
            tracks: Vec::new(),
            version: 0,
            scan: None,
            packs,
            records,
            original_best: HashMap::new(),
            own_best: HashMap::new(),
            stored: HashMap::new(),
        };
        c.rebuild();
        c.rescan();
        c
    }

    /// Without tracks, and without a look at the disk.
    #[cfg(test)]
    pub fn empty() -> Catalog {
        Catalog {
            lib: Library::load_cached(Path::new("")),
            tracks: Vec::new(),
            version: 0,
            scan: None,
            packs: None,
            records: RecordStore::disabled(),
            original_best: HashMap::new(),
            own_best: HashMap::new(),
            stored: HashMap::new(),
        }
    }

    /// The index the menus list tracks from.
    pub fn library(&self) -> &Library {
        &self.lib
    }

    /// Re-reads changed files in the background (e.g. after an autosave).
    pub fn rescan(&mut self) {
        let (tx, rx) = mpsc::channel();
        let packs = self.packs.clone();
        std::thread::Builder::new()
            .name("library".into())
            .spawn(move || {
                let lib = Library::open(&roots(packs.as_deref()), &tmf_library::default_cache_path());
                let _ = tx.send(lib);
            })
            .ok();
        self.scan = Some(rx);
    }

    /// `true` when a background scan has finished and `tracks` changed.
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.scan else { return false };
        match rx.try_recv() {
            Ok(lib) => {
                self.lib = lib;
                self.scan = None;
                self.rebuild();
                true
            }
            Err(TryRecvError::Empty) => false,
            Err(TryRecvError::Disconnected) => {
                self.scan = None;
                false
            }
        }
    }

    pub fn scanning(&self) -> bool {
        self.scan.is_some()
    }

    /// Another profile's records (profile switch).
    pub fn set_records(&mut self, records: RecordStore) {
        self.records = records;
        self.rebuild();
    }

    /// The original's score table of the active profile: its best times give medals like the original's solo grid
    /// (Race and Puzzle; the original keeps personal bests in `Scores\<profile>.Scores.Gbx`, not in replays).
    pub fn set_original_scores(&mut self, scores: Option<&tmf_account::scores::PlayerScores>) {
        self.original_best = scores
            .map(|s| s.scores.iter().filter_map(|c| Some((c.uid.clone(), c.best_time_ms?))).collect())
            .unwrap_or_default();
        self.rebuild();
    }

    /// Re-reads the own records (after a finish) and rebuilds the list.
    pub fn refresh_records(&mut self) {
        self.rebuild();
    }

    /// Fastest time per track UID over the player's own runs only (autosaves and our replay folder). Replays of
    /// other drivers (campaign downloads, TMX, the player's Replays folder) never count: the original keeps
    /// personal bests and medals in the profile's scores, not in replay files.
    fn own_best_times(&self) -> HashMap<String, u32> {
        own_best_of(self.lib.replays(), own_replays_root().as_deref())
    }

    /// [`Self::own_best_times`] of a map with the original's best time joined in for the time modes.
    fn best_of(&self, m: &MapEntry) -> Option<u32> {
        let own = self.own_best.get(m.uid.as_str()).copied();
        let original = matches!(game_mode(m.map_type), GameMode::Race | GameMode::Puzzle).then(|| self.original_best.get(&m.uid).copied()).flatten();
        match (own, original) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn rebuild(&mut self) {
        self.own_best = self.own_best_times();
        self.stored = self.records.scan();
        let q = MapQuery { unique_uid: true, ..Default::default() };
        self.tracks = self
            .lib
            .query_maps(&q)
            .into_iter()
            .filter_map(|m| {
                let mode = game_mode(m.map_type);
                Some(TrackEntry {
                    name: m.name_raw.clone(),
                    environment: ui_env(m.environment)?,
                    author: m.author.clone(),
                    author_time_ms: m.author_ms.unwrap_or(0),
                    best_time_ms: self.best_of(m),
                    path: m.file.path().to_path_buf(),
                    mode,
                    laps: m.laps,
                    medals: medal_targets(m, mode),
                    best_score: self.stored.get(m.uid.as_str()).and_then(|pb| pb.score()),
                })
            })
            .collect();
        self.version += 1;
    }

    fn map_for(&self, track: &Path) -> Option<&MapEntry> {
        self.lib.maps().iter().find(|m| m.file.path() == track)
    }

    pub fn track_name(&self, path: &Path) -> Option<String> {
        if let Some(m) = self.map_for(path) {
            return Some(m.name_raw.clone());
        }
        let r = self.lib.replays().iter().find(|r| r.file.path() == path)?;
        self.lib.maps_by_uid(&r.map_uid).first().map(|m| m.name_raw.clone())
    }

    pub fn environment(&self, path: &Path) -> Option<Environment> {
        if let Some(m) = self.map_for(path) {
            return ui_env(m.environment);
        }
        ui_env(self.lib.replays().iter().find(|r| r.file.path() == path)?.environment)
    }

    /// Folder of the game's own campaigns, which the library index does not cover.
    pub fn campaigns_dir(&self) -> Option<PathBuf> {
        tmf_library::official_campaigns_dir(self.packs.as_deref()?)
    }

    /// UID of a track file; campaign tracks under `GameData` are not in the library index, their header is read.
    pub fn track_by_uid(&self, uid: &str) -> Option<PathBuf> {
        self.lib.maps_by_uid(uid).first().map(|m| PathBuf::from(&m.file.path))
    }

    fn uid_of(&self, track: &Path) -> Option<String> {
        if let Some(m) = self.map_for(track) {
            return Some(m.uid.clone());
        }
        let md = std::fs::metadata(track).ok()?;
        let meta = tmf_library::FileMeta { path: track.to_string_lossy().into_owned(), size: md.len(), mtime_ns: 0 };
        match tmf_library::read_record(meta) {
            tmf_library::Record::Map(m) => Some(m.uid),
            _ => None,
        }
    }

    pub fn replays_for(&self, track: &Path) -> Vec<ReplayEntry> {
        let Some(uid) = self.uid_of(track) else { return Vec::new() };
        let own_root = own_replays_root();
        let mut out: Vec<ReplayEntry> = self
            .lib
            .replays_for_map(&uid)
            .into_iter()
            .filter_map(|r| {
                Some(ReplayEntry {
                    player: r.player_raw.clone(),
                    time_ms: r.time_ms?,
                    date: date(r.file.mtime_ns),
                    path: r.file.path().to_path_buf(),
                    own: r.autosave || is_own(r.file.path(), own_root.as_deref()),
                })
            })
            .collect();
        // The campaigns ship their author ghost next to the track; the index does not cover that folder.
        if let Some(r) = sibling_replay(track, &uid)
            && !out.iter().any(|o| o.path == r.path)
        {
            out.push(r);
        }
        out
    }

    /// The player's own fastest run of a track (the autosave), which drives along as the best-run ghost.
    pub fn own_best_for(&self, track: &Path) -> Option<PathBuf> {
        let uid = self.uid_of(track)?;
        let own_root = own_replays_root();
        self.lib
            .replays_for_map(&uid)
            .into_iter()
            .filter(|r| r.time_ms.is_some() && is_own_replay(r.autosave, r.file.path(), own_root.as_deref()))
            .min_by_key(|r| r.time_ms)
            .map(|r| r.file.path().to_path_buf())
    }

    /// Medals of maps that need not be in the index (campaign tracks under GameData), by UID.
    pub fn medals(&self, maps: &[&MapEntry]) -> Vec<Medal> {
        maps.iter()
            .map(|m| medal_of(m, self.stored.get(m.uid.as_str()).and_then(|pb| pb.score()), self.best_of(m)))
            .collect()
    }

    /// Medal limits and author time of the track a race runs on.
    pub fn track_entry(&self, path: &Path) -> Option<&TrackEntry> {
        self.tracks.iter().find(|t| t.path == path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_german_and_environments_map() {
        assert_eq!(date(1_733_400_000 * 1_000_000_000), "05.12.2024");
        assert_eq!(ui_env(tmf_library::Environment::Desert), Some(Environment::Desert));
        assert_eq!(ui_env(tmf_library::Environment::Highlands), None);
    }

    #[test]
    fn campaign_medals_from_records_and_replays() {
        let m = MapEntry {
            file: tmf_library::FileMeta { path: "A01.Challenge.Gbx".into(), size: 0, mtime_ns: 0 },
            uid: "U".into(),
            name_raw: "A01".into(),
            name_clean: "A01".into(),
            environment: tmf_library::Environment::Stadium,
            author: String::new(),
            map_type: MapType::Race,
            laps: 0,
            bronze_ms: Some(30_000),
            silver_ms: Some(25_000),
            gold_ms: Some(20_000),
            author_ms: Some(18_000),
            author_score: None,
            thumbnail: None,
        };
        assert_eq!(medal_of(&m, None, None), Medal::None);
        assert_eq!(medal_of(&m, Some(Score::Time { time_ms: 24_000 }), None), Medal::Silver);
        assert_eq!(medal_of(&m, Some(Score::Time { time_ms: 24_000 }), Some(19_000)), Medal::Gold);
        assert_eq!(medal_of(&m, None, Some(17_500)), Medal::Author);
        let p = MapEntry { map_type: MapType::Platform, bronze_ms: Some(10), silver_ms: Some(3), gold_ms: Some(0), ..m };
        assert_eq!(medal_of(&p, None, Some(1)), Medal::None, "a replay time says nothing about respawns");
        assert_eq!(medal_of(&p, Some(Score::Platform { respawns: 0, time_ms: 9_000 }), None), Medal::Gold);
    }

    #[test]
    fn foreign_replays_give_no_best_time_or_medal() {
        let rep = |path: &str, uid: &str, ms: u32, autosave: bool| tmf_library::ReplayEntry {
            file: tmf_library::FileMeta { path: path.into(), size: 0, mtime_ns: 0 },
            map_uid: uid.into(),
            time_ms: Some(ms),
            player_raw: String::new(),
            player_clean: String::new(),
            login: String::new(),
            environment: tmf_library::Environment::Stadium,
            map_author: String::new(),
            autosave,
            mods: None,
        };
        let own = Path::new("C:/x/tmnf-rust/replays");
        let replays = vec![
            rep("C:/Docs/TrackMania/Tracks/Replays/Campaign/other-driver.Replay.Gbx", "U", 17_000, false),
            rep("C:/x/tmnf-rust/replays/Autosaves/mine.Replay.Gbx", "U", 24_000, false),
            rep("C:/Docs/TrackMania/Tracks/Replays/Autosaves/old.Replay.Gbx", "V", 30_000, true),
            rep("C:/Docs/TrackMania/Tracks/Replays/Campaign/only-foreign.Replay.Gbx", "W", 1_000, false),
        ];
        let best = own_best_of(&replays, Some(own));
        assert_eq!(best.get("U"), Some(&24_000), "the faster foreign replay must not win");
        assert_eq!(best.get("V"), Some(&30_000));
        assert_eq!(best.get("W"), None);
        let m = MapEntry {
            file: tmf_library::FileMeta { path: "A01.Challenge.Gbx".into(), size: 0, mtime_ns: 0 },
            uid: "W".into(),
            name_raw: "A01".into(),
            name_clean: "A01".into(),
            environment: tmf_library::Environment::Stadium,
            author: String::new(),
            map_type: MapType::Race,
            laps: 0,
            bronze_ms: Some(30_000),
            silver_ms: Some(25_000),
            gold_ms: Some(20_000),
            author_ms: Some(18_000),
            author_score: None,
            thumbnail: None,
        };
        assert_eq!(medal_of(&m, None, best.get("W").copied()), Medal::None);
    }

    #[test]
    fn modes_map_from_the_library_types() {
        assert_eq!(game_mode(MapType::Platform), GameMode::Platform);
        assert_eq!(game_mode(MapType::Stunts), GameMode::Stunts);
        assert_eq!(game_mode(MapType::Other), GameMode::Race);
    }

    #[test]
    fn header_targets_keep_platform_zero_gold_and_the_stunts_author_score() {
        let xml = r#"<header type="challenge"><desc type="Platform" nblaps="0"/><times bronze="10" silver="3" gold="0" authortime="23330" authorscore="0"/></header>"#;
        let t = tmf_rules::ChallengeRules::from_header_xml(xml).unwrap().medals;
        assert_eq!((t.bronze, t.silver, t.gold), (Some(10), Some(3), Some(0)));
    }

    #[test]
    fn own_runs_are_recognised_by_folder() {
        let root = PathBuf::from(r"C:\x\tmnf-rust\replays");
        assert!(is_own(&root.join("Autosaves").join("a.Replay.Gbx"), Some(&root)));
        assert!(!is_own(Path::new(r"C:\Docs\TrackMania\a.Replay.Gbx"), Some(&root)));
        assert!(!is_own(&root, None));
    }

    #[test]
    #[ignore = "reads the real library under Documents\\TrackMania (read-only)"]
    fn real_library_lists_tracks() {
        let mut c = Catalog::start(None, RecordStore::disabled());
        let t0 = std::time::Instant::now();
        while c.scanning() && t0.elapsed().as_secs() < 120 {
            c.poll();
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(!c.tracks.is_empty());
        let c15 = c.tracks.iter().find(|t| t.name.contains("C15-Speed")).expect("C15 in the library");
        println!("{} tracks, C15: {:?}, ghost {:?}", c.tracks.len(), c15.path, c.own_best_for(&c15.path));
    }

    #[test]
    #[ignore = "reads the installed campaign C12-Obstacle (read-only)"]
    fn campaign_c12_offers_its_author_ghost_with_four_medals() {
        let packs = tmf_paths::find_packs(None).expect("packs");
        let track = tmf_paths::game_dir_of(&packs).join("GameData/Tracks/Campaigns/Nations/Blue/C12-Obstacle.Challenge.Gbx");
        let meta = tmf_library::FileMeta { path: track.to_string_lossy().into_owned(), size: 0, mtime_ns: 0 };
        let tmf_library::Record::Map(m) = tmf_library::read_record(meta) else { panic!("no map record") };
        let r = sibling_replay(&track, &m.uid).expect("author replay next to the track");
        println!("{} {} {:?}", r.player, r.time_ms, r.path);
        let o = crate::opponents::Opponents::collect(vec![r]);
        assert!(o.author.is_some());
        let want = if cfg!(feature = "fv") { [true; 4] } else { [true, false, false, false] };
        assert_eq!(o.medals, want);
    }
}
