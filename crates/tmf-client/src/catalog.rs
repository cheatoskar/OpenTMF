//! Track and replay index for the menus (tmf-library), read-only on the user's files.
//! The cached index is shown at once; a background scan replaces it when done.

use crate::mod_ghost;
use crate::records::RecordStore;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use tmf_library::bests::{Bests, Limits, is_own_replay, own_times};
use tmf_library::{Library, MapEntry, MapQuery};
use tmf_rules::{Medal, MedalTargets};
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
    // With the mods: the tracks of [`give_tracks`], and what was driven in the original, to race against.
    if let (Some(own), Some(shared)) = (tmf_paths::data_dir(), tmf_paths::shared_dir())
        && own != shared
    {
        r.extend([own.join("editor").join("Tracks"), shared.join("replays")]);
    }
    r.extend(downloads_tracks_dir());
    r
}

/// Track downloads of the TMX client (`tmf-tmx`): `<data dir>/downloads/Tracks`, laid out like the game's `Tracks`.
pub fn downloads_tracks_dir() -> Option<PathBuf> {
    tmf_paths::downloads_dir().map(|d| d.join("Tracks"))
}

/// Where `tmf-editor-app` saves.
pub fn editor_tracks_dir() -> Option<PathBuf> {
    tmf_paths::editor_tracks_dir()
}

/// The tracks that come with add-ons, for want of others: the mode, mark of the track, name of the file, content.
#[cfg(feature = "mods")]
fn given() -> [(&'static str, &'static str, &'static str, &'static [u8]); 3] {
    use tmf_modes::football::arena::Size;
    let [small, large] = Size::ALL.map(|s| (s.title(), s.file()));
    [
        ("football", "arena-small", small.0, small.1),
        ("football", "arena-large", large.0, large.1),
        ("machines", "machines", "OpenTMF Moving Parts", include_bytes!("../assets/OpenTMF-Moving-Parts.Challenge.Gbx")),
    ]
}

/// UIDs of [`given`]. Up to 0.4 they were put into the folder both programs read, and they are nothing without
/// their modes.
#[cfg(any(test, not(feature = "mods")))]
const GIVEN: [&str; 3] = ["rUoCY8a3Eooaq-oLun047PlwFpM", "jIOIl5MZmiWLB10_jhqty81OxbU", "qrZ0e2GjcXfWx-l9hkM0C8tZ0_N"];

/// The library as this program shows it.
fn shown(lib: Library) -> Library {
    #[cfg(not(feature = "mods"))]
    let lib = {
        let mut lib = lib;
        lib.leave_out(&GIVEN);
        lib
    };
    lib
}

/// Whether a try is that of another player at this computer or in the network.
fn is_a_guests(_replay: &Path) -> bool {
    #[cfg(feature = "fv")]
    return tmf_replay::tries::of_a_guest(_replay);
    #[cfg(not(feature = "fv"))]
    false
}

/// Puts them beside the player's own ones. Not again once the player has deleted or changed one.
#[cfg(feature = "mods")]
pub fn give_tracks(addons: &tmf_ui::addons::Addons, data: Option<&Path>) -> bool {
    let Some(dir) = data.map(|d| d.join("editor").join("Tracks")) else { return false };
    // Where 0.4 put them, which the player sees as well.
    let before = editor_tracks_dir().filter(|d| tmf_paths::edition() == tmf_paths::Edition::Mods && *d != dir);
    let mut new = false;
    for (_, mark, name, track) in given().iter().filter(|t| addons.unlocks(t.0)) {
        let given = dir.join(format!(".{mark}"));
        if !given.exists() && !before.as_ref().is_some_and(|d| d.join(format!(".{mark}")).exists()) && std::fs::create_dir_all(&dir).is_ok() {
            new |= std::fs::write(dir.join(format!("{name}.Challenge.Gbx")), track).is_ok() && std::fs::write(given, b"").is_ok();
        }
    }
    new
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

/// Medal targets read from a challenge file that is not in the index (campaign tracks of the game folder).
pub fn header_medals(path: &Path) -> Option<MedalTargets> {
    let md = std::fs::metadata(path).ok()?;
    let meta = tmf_library::FileMeta { path: path.to_string_lossy().into_owned(), size: md.len(), mtime_ns: 0 };
    match tmf_library::read_record(meta) {
        tmf_library::Record::Map(m) => Some(Limits::from(&m).medals),
        _ => None,
    }
}

fn date(mtime_ns: i64) -> String {
    let d = crate::platform::utc_from_unix((mtime_ns.max(0) / 1_000_000_000) as u64);
    format!("{:02}.{:02}.{:04}", d[2], d[1], d[0])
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
    /// Replays and records are read once per [`Self::rebuild`] (a finish saves and then refreshes): the campaign medal
    /// sums ask for every track of every campaign, which opened one `.rec` file per track and walked all replays per
    /// group. The original's score table (read only) is that of the active profile.
    bests: Bests,
}

impl Catalog {
    pub fn start(packs: Option<PathBuf>, records: RecordStore) -> Catalog {
        let cache = tmf_library::default_cache_path();
        let mut c = Catalog {
            lib: shown(Library::load_cached(&cache)),
            tracks: Vec::new(),
            version: 0,
            scan: None,
            packs,
            records,
            bests: Bests::default(),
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
            bests: Bests::default(),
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
                self.lib = shown(lib);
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
        self.bests.original = scores.map(tmf_account::scores::PlayerScores::best_times).unwrap_or_default();
        self.rebuild();
    }

    /// Re-reads the own records (after a finish) and rebuilds the list.
    pub fn refresh_records(&mut self) {
        self.rebuild();
    }

    fn rebuild(&mut self) {
        self.bests.replays = own_times(self.lib.replays(), own_replays_root().as_deref());
        self.bests.records = self.records.scan();
        let q = MapQuery { unique_uid: true, ..Default::default() };
        self.tracks = self
            .lib
            .query_maps(&q)
            .into_iter()
            .filter_map(|m| {
                let limits = Limits::from(m);
                Some(TrackEntry {
                    name: m.name_raw.clone(),
                    environment: ui_env(m.environment)?,
                    author: m.author.clone(),
                    author_time_ms: m.author_ms.unwrap_or(0),
                    best_time_ms: self.bests.time(&m.uid, &limits),
                    path: m.file.path().to_path_buf(),
                    mode: limits.medals.mode,
                    laps: m.laps,
                    medals: limits.medals,
                    best_score: self.bests.records.get(m.uid.as_str()).and_then(|pb| pb.score()),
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

    /// Of a track, or of the one a replay was driven on.
    pub fn uid_of(&self, track: &Path) -> Option<String> {
        if let Some(m) = self.map_for(track) {
            return Some(m.uid.clone());
        }
        let md = std::fs::metadata(track).ok()?;
        let meta = tmf_library::FileMeta { path: track.to_string_lossy().into_owned(), size: md.len(), mtime_ns: 0 };
        match tmf_library::read_record(meta) {
            tmf_library::Record::Map(m) => Some(m.uid),
            tmf_library::Record::Replay(r) => Some(r.map_uid),
            _ => None,
        }
    }

    /// UID of the track and time of a replay, wherever it lies; none for a run with game modes its track does not ask for.
    pub fn replay_info(&self, path: &Path) -> Option<(String, Option<u32>)> {
        let meta = tmf_library::FileMeta { path: path.to_string_lossy().into_owned(), size: 0, mtime_ns: 0 };
        match tmf_library::read_record(meta) {
            tmf_library::Record::Replay(r) => match &r.mods {
                None => Some((r.map_uid, r.time_ms)),
                Some(m) if mod_ghost::fits(m.modes.split(' '), &crate::course::asked(path)) => Some((r.map_uid, m.time_ms)),
                Some(_) => None,
            },
            _ => None,
        }
    }

    pub fn replays_for(&self, track: &Path) -> Vec<ReplayEntry> {
        let Some(uid) = self.uid_of(track) else { return Vec::new() };
        let (own_root, asked) = (own_replays_root(), crate::course::asked(track));
        let mut out: Vec<ReplayEntry> = self
            .lib
            .replays_for_map(&uid)
            .into_iter()
            .filter_map(|r| {
                Some(ReplayEntry {
                    player: r.player_raw.clone(),
                    time_ms: mod_ghost::time(r, &asked)?,
                    date: date(r.file.mtime_ns),
                    path: r.file.path().to_path_buf(),
                    own: is_own_replay(r.autosave, r.file.path(), own_root.as_deref()) && !is_a_guests(r.file.path()),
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
        let (own_root, asked) = (own_replays_root(), crate::course::asked(track));
        self.lib
            .replays_for_map(&uid)
            .into_iter()
            .filter(|r| is_own_replay(r.autosave, r.file.path(), own_root.as_deref()) && !is_a_guests(r.file.path()))
            .filter_map(|r| Some((mod_ghost::time(r, &asked)?, r)))
            .min_by_key(|(time, _)| *time)
            .map(|(_, r)| r.file.path().to_path_buf())
    }

    /// Medals of maps that need not be in the index (campaign tracks under GameData), by UID.
    pub fn medals(&self, maps: &[&MapEntry]) -> Vec<Medal> {
        maps.iter().map(|m| self.bests.medal(&m.uid, &Limits::from(*m))).collect()
    }

    /// The player's best time on each of `maps`, like [`Self::medals`] or, with a campaign, [`Self::medals_in`].
    pub fn best_times(&self, campaign: Option<&str>, maps: &[&MapEntry]) -> Vec<Option<u32>> {
        let Some(id) = campaign else {
            return maps.iter().map(|m| self.bests.time(&m.uid, &Limits::from(*m))).collect();
        };
        let store = crate::campaigns::records(&self.records, id);
        maps.iter()
            .map(|m| {
                store.load(&m.uid).score().map(|s| match s {
                    tmf_rules::Score::Time { time_ms } | tmf_rules::Score::Platform { time_ms, .. } | tmf_rules::Score::Stunts { time_ms, .. } => time_ms,
                })
            })
            .collect()
    }

    /// Medals won in a campaign ([`crate::campaigns`]): only its own times count there.
    pub fn medals_in(&self, campaign: &str, maps: &[&MapEntry]) -> Vec<Medal> {
        let store = crate::campaigns::records(&self.records, campaign);
        let rate = |m: &&MapEntry| store.load(&m.uid).score().map_or(Medal::None, |s| Limits::from(*m).medals.medal(&s));
        maps.iter().map(rate).collect()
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
    fn header_targets_keep_platform_zero_gold_and_the_stunts_author_score() {
        let xml = r#"<header type="challenge"><desc type="Platform" nblaps="0"/><times bronze="10" silver="3" gold="0" authortime="23330" authorscore="0"/></header>"#;
        let t = tmf_rules::ChallengeRules::from_header_xml(xml).unwrap().medals;
        assert_eq!((t.bronze, t.silver, t.gold), (Some(10), Some(3), Some(0)));
    }

    #[cfg(feature = "mods")]
    #[test]
    fn the_original_knows_the_tracks_of_the_addons() {
        for ((.., bytes), uid) in given().iter().zip(GIVEN) {
            assert!(bytes.windows(uid.len()).any(|w| w == uid.as_bytes()), "{uid}");
        }
    }

    #[cfg(feature = "mods")]
    #[test]
    fn the_track_of_an_addon_is_given_once() {
        let data = std::env::temp_dir().join(format!("tmf-give-{}", std::process::id()));
        let mut a = tmf_ui::addons::Addons::default();
        a.set("coop", true);
        for id in ["machines", "football"] {
            // Moving parts are always there.
            a.set("football", id == "football");
            assert!(!give_tracks(&a, None));
            assert!(give_tracks(&a, Some(&data)));
            for (_, _, name, _) in given().iter().filter(|t| t.0 == id) {
                let file = data.join(format!("editor/Tracks/{name}.Challenge.Gbx"));
                let text = tmf_editor::mode_chunk::read(&std::fs::read(&file).unwrap()).unwrap().expect("what the add-on is about");
                assert_eq!(tmf_modes::objects::Course::parse(&text).unwrap().modes().collect::<Vec<_>>(), [id]);
                std::fs::remove_file(&file).unwrap();
                assert!(!give_tracks(&a, Some(&data)) && !file.exists(), "deleted stays deleted");
            }
            let pitches = data.join("editor/Tracks/.arena-small").exists();
            assert_eq!(pitches, id == "football", "nothing without the add-on");
        }
        std::fs::remove_dir_all(&data).unwrap();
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
