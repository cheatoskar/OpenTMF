//! What the start page lists: the latest replays, the tracks the player drove last and the latest tracks.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use tmf_library::{Library, MapEntry, MapQuery, MapSort, MapType, ReplayEntry, ReplayQuery, ReplaySort, Thumbnail, TrackRef};

use crate::fonts::Extra;
use crate::strings::play as S;
use crate::thumbs::Source;

/// Rows of each list.
const MAX: usize = 30;
/// A replay whose track is nowhere on the disk is unpacked for the name; larger ones are not worth the wait.
const MAX_REPLAY: u64 = 16 << 20;

pub struct RecentReplay {
    pub map: String,
    pub player: String,
    pub time_ms: Option<u32>,
    pub path: PathBuf,
    pub picture: Option<Source>,
}

pub struct RecentMap {
    pub name: String,
    pub env: String,
    pub author: String,
    pub author_ms: Option<u32>,
    pub path: PathBuf,
    pub picture: Option<Source>,
}

/// A track of an own run that is still on the disk.
#[derive(Clone, Debug, PartialEq)]
pub struct Driven {
    pub name: String,
    pub path: PathBuf,
    pub picture: Option<Source>,
    /// The fastest own run that is still there; `None`: only runs with game modes, or points and respawns.
    pub best_ms: Option<u32>,
    /// 0 none, 1 bronze to 4 author.
    pub medal: u8,
}

#[derive(Default)]
pub struct Recent {
    pub replays: Vec<RecentReplay>,
    pub driven: Vec<Driven>,
    pub maps: Vec<RecentMap>,
    /// Fonts for names the built-in ones cannot write.
    pub fonts: Extra,
}

/// What the lists need of a track, from the player's index or the installed campaigns.
struct Known {
    name: String,
    path: PathBuf,
    thumbnail: Option<Thumbnail>,
    timed: bool,
    /// Bronze, silver, gold, author.
    limits: [Option<u32>; 4],
}

impl Known {
    fn of_map(m: &MapEntry) -> Known {
        let limits = [m.bronze_ms, m.silver_ms, m.gold_ms, m.author_ms];
        Known { name: m.name_clean.clone(), path: m.file.path().to_path_buf(), thumbnail: m.thumbnail, timed: is_timed(m.map_type), limits }
    }

    fn of_campaign(t: &TrackRef) -> Known {
        let limits = [t.bronze_ms, t.silver_ms, t.gold_ms, t.author_ms];
        Known { name: t.name_clean.clone(), path: PathBuf::from(&t.path), thumbnail: t.thumbnail, timed: is_timed(t.map_type), limits }
    }

    fn picture(&self) -> Option<Source> {
        self.thumbnail.map(|t| Source::Track { path: self.path.clone(), offset: t.offset, len: t.len })
    }

    fn medal(&self, ms: u32) -> u8 {
        self.limits.iter().rposition(|l| l.is_some_and(|l| ms <= l)).map_or(0, |i| i as u8 + 1)
    }
}

/// Platform counts respawns and Stunts points, their limits are no times.
fn is_timed(t: MapType) -> bool {
    !matches!(t, MapType::Platform | MapType::Stunts)
}

struct Tracks<'a> {
    lib: &'a Library,
    campaigns: HashMap<String, Known>,
}

impl Tracks<'_> {
    fn find(&self, uid: &str) -> Option<Known> {
        // The index may still name a file that is gone.
        let own = self.lib.maps_by_uid(uid).into_iter().find(|m| m.file.path().is_file()).map(Known::of_map);
        own.or_else(|| {
            let k = self.campaigns.get(uid)?;
            Some(Known { name: k.name.clone(), path: k.path.clone(), limits: k.limits, ..*k })
        })
    }
}

/// The rule of the game's own lists (`tmf-client/src/catalog.rs`): what the game saved by itself, and everything in
/// our replay folder.
fn is_own(r: &ReplayEntry, own_root: Option<&Path>) -> bool {
    r.autosave || own_root.is_some_and(|d| r.file.path().starts_with(d))
}

/// Newest first, every track once.
fn driven(lib: &Library, own_root: Option<&Path>, find: impl Fn(&str) -> Option<Known>) -> Vec<Driven> {
    let newest_first = ReplayQuery { sort: ReplaySort::Date, descending: true, ..Default::default() };
    let mut order: Vec<&str> = Vec::new();
    let mut best: HashMap<&str, Option<u32>> = HashMap::new();
    for r in lib.query_replays(&newest_first).into_iter().filter(|r| is_own(r, own_root)) {
        let b = best.entry(&r.map_uid).or_insert_with(|| {
            order.push(&r.map_uid);
            None
        });
        *b = b.iter().copied().chain(r.time_ms).min();
    }
    let tracks = order.into_iter().filter_map(|uid| {
        let k = find(uid)?;
        let best_ms = best[uid].filter(|_| k.timed);
        Some(Driven { medal: best_ms.map_or(0, |ms| k.medal(ms)), best_ms, picture: k.picture(), name: k.name, path: k.path })
    });
    tracks.take(MAX).collect()
}

/// The name of the track a replay carries inside.
fn name_inside(bytes: &[u8]) -> Option<String> {
    let map = tmf_editor::challenge::challenge_bytes(bytes).ok()?;
    let name = tmf_library::strip_format_codes(&tmf_library::challenge_name(&map)?);
    (!name.trim().is_empty()).then_some(name)
}

fn name_in_file(r: &ReplayEntry) -> Option<String> {
    let path = r.file.path();
    let small = std::fs::metadata(path).is_ok_and(|m| m.len() <= MAX_REPLAY);
    name_inside(&small.then(|| std::fs::read(path).ok())??)
}

pub fn load() -> Recent {
    let Some(cache) = tmf_paths::library_cache_file() else { return Recent::default() };
    let lib = Library::load_cached(&cache);
    let dirs: Vec<PathBuf> = tmf_paths::campaigns_dir().into_iter().collect();
    let scan = tmf_library::campaigns_whole_in(&dirs, Some(&tmf_library::default_campaign_cache_path()));
    let campaigns = scan.campaigns.iter().flat_map(|c| c.tracks()).map(|t| (t.uid.clone(), Known::of_campaign(t))).collect();
    let tracks = Tracks { lib: &lib, campaigns };

    let q = ReplayQuery { sort: ReplaySort::Date, descending: true, limit: Some(MAX), ..Default::default() };
    let replays = lib.query_replays(&q).into_iter().map(|e| {
        let track = tracks.find(&e.map_uid);
        RecentReplay {
            picture: track.as_ref().and_then(Known::picture),
            map: track.map(|k| k.name).or_else(|| name_in_file(e)).unwrap_or_else(|| S::MAP_UNINDEXED().to_string()),
            player: e.player_clean.clone(),
            time_ms: e.time_ms,
            path: e.file.path().to_path_buf(),
        }
    });
    let q = MapQuery { sort: MapSort::Date, descending: true, unique_uid: true, limit: Some(MAX), ..Default::default() };
    let maps = lib.query_maps(&q).into_iter().map(|m| RecentMap {
        picture: Known::of_map(m).picture(),
        name: m.name_clean.clone(),
        env: m.environment.name().to_string(),
        author: m.author.clone(),
        author_ms: m.author_ms,
        path: m.file.path().to_path_buf(),
    });
    let driven = driven(&lib, tmf_paths::own_replays_dir().as_deref(), |uid| tracks.find(uid));
    Recent { replays: replays.collect(), driven, maps: maps.collect(), fonts: Extra::default() }.readable()
}

impl Recent {
    /// Brings the fonts its names need; characters no font has are left out instead of shown as boxes.
    fn readable(mut self) -> Recent {
        let mut names: Vec<&mut String> = Vec::new();
        for r in &mut self.replays {
            names.extend([&mut r.map, &mut r.player]);
        }
        names.extend(self.driven.iter_mut().map(|d| &mut d.name));
        for m in &mut self.maps {
            names.extend([&mut m.name, &mut m.author]);
        }
        self.fonts = Extra::for_names(&mut names);
        self
    }

    /// Made-up rows for pictures of the page.
    pub fn sample() -> Recent {
        // Not in a release: the path of the source folder has no business there.
        #[cfg(debug_assertions)]
        let picture = |i: u32| {
            let id = tmf_ui::addons::ALL[i as usize % tmf_ui::addons::ALL.len()].id;
            Some(Source::File(PathBuf::from(format!("{}/assets/addons/{id}.jpg", env!("CARGO_MANIFEST_DIR")))))
        };
        #[cfg(not(debug_assertions))]
        let picture = |_: u32| None;
        let players = ["Driver", "ƒαкє ðяινєг ツ", "Гонщик", "走る人"];
        let replays = (1..=6).map(|i| RecentReplay {
            map: format!("Sample track {i:02}"),
            player: players[i as usize % players.len()].into(),
            time_ms: Some(41_000 + i * 2_345),
            path: PathBuf::new(),
            picture: picture(i).filter(|_| i != 3),
        });
        let driven = (1..=30).map(|i| Driven {
            name: format!("Sample track {i:02}"),
            path: PathBuf::new(),
            picture: picture(i),
            best_ms: Some(40_000 + i * 2_345),
            medal: (i % 5) as u8,
        });
        let maps = (1..=6).map(|i| RecentMap {
            name: format!("Sample track {i:02}"),
            env: "Stadium".into(),
            author: "Author".into(),
            author_ms: Some(38_000 + i * 1_111),
            path: PathBuf::new(),
            picture: None,
        });
        Recent { replays: replays.collect(), driven: driven.collect(), maps: maps.collect(), fonts: Extra::default() }.readable()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_library::{Environment, FileMeta, OpenOptions};

    fn known(name: &str, timed: bool) -> Known {
        Known { name: name.into(), path: name.into(), thumbnail: None, timed, limits: [Some(400), Some(300), Some(200), Some(100)] }
    }

    fn replay(path: &str, autosave: bool) -> ReplayEntry {
        ReplayEntry {
            file: FileMeta { path: path.into(), size: 1, mtime_ns: 0 },
            map_uid: "U".into(),
            time_ms: Some(1),
            player_raw: String::new(),
            player_clean: String::new(),
            login: String::new(),
            environment: Environment::Stadium,
            map_author: String::new(),
            autosave,
            mods: None,
        }
    }

    #[test]
    fn own_runs_are_those_of_the_game_and_of_our_folder() {
        let root = Path::new("C:/data/replays");
        assert!(is_own(&replay("C:/data/replays/a.Replay.Gbx", false), Some(root)));
        assert!(is_own(&replay("C:/game/Replays/Autosaves/a.Replay.Gbx", true), Some(root)));
        assert!(!is_own(&replay("C:/game/Replays/Downloaded/a.Replay.Gbx", false), Some(root)));
        assert!(!is_own(&replay("C:/data/replays2/a.Replay.Gbx", false), Some(root)));
        assert!(!is_own(&replay("C:/data/replays/a.Replay.Gbx", false), None));
    }

    #[test]
    fn a_medal_needs_its_time() {
        let k = known("a", true);
        assert_eq!([401, 400, 250, 200, 100, 1].map(|t| k.medal(t)), [0, 1, 2, 3, 4, 4]);
        let none = Known { limits: [None; 4], ..known("b", true) };
        assert_eq!(none.medal(1), 0);
    }

    /// Header of a replay: the info chunk with track, time and player.
    fn replay_file(uid: &str, time: u32) -> Vec<u8> {
        let string = |s: &str| [&(s.len() as u32).to_le_bytes()[..], s.as_bytes()].concat();
        let mut chunk = [6u32.to_le_bytes(), 3u32.to_le_bytes(), 0x4000_0000u32.to_le_bytes()].concat();
        chunk.extend(string(uid));
        for s in ["Stadium", "Author"] {
            chunk.extend(0x4000_0000u32.to_le_bytes());
            chunk.extend(string(s));
        }
        chunk.extend(time.to_le_bytes());
        chunk.extend([string("Ann"), string("ann")].concat());
        let mut f = b"GBX\x06\x00BUCR".to_vec();
        f.extend(0x0309_3000u32.to_le_bytes());
        f.extend((8 + 4 + chunk.len() as u32).to_le_bytes());
        f.extend(1u32.to_le_bytes());
        f.extend(0x0309_3000u32.to_le_bytes());
        f.extend((chunk.len() as u32).to_le_bytes());
        f.extend(chunk);
        f.extend([1, 0, 0, 0, 0, 0, 0, 0]);
        f
    }

    #[test]
    fn last_driven_tracks_come_once_newest_first_without_foreign_runs() {
        let t = crate::mods::install::tests::Temp::new("driven");
        let own = t.0.join("own");
        let at = |p: &str, uid: &str, time: u32, day: u64| {
            let p = t.0.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, replay_file(uid, time)).unwrap();
            let when = std::time::UNIX_EPOCH + std::time::Duration::from_secs(day * 86_400);
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(when).unwrap();
        };
        at("own/a1.Replay.Gbx", "A", 150, 10);
        at("own/a2.Replay.Gbx", "A", 250, 30);
        at("own/b.Replay.Gbx", "B", 90, 20);
        at("game/Autosaves/c.Replay.Gbx", "C", 350, 40);
        at("game/Downloaded/a.Replay.Gbx", "A", 50, 50);
        at("game/Downloaded/d.Replay.Gbx", "D", 50, 60);
        at("own/gone.Replay.Gbx", "GONE", 50, 70);
        at("own/jump.Replay.Gbx", "JUMP", 50, 5);
        let lib = Library::open_with(&[t.0.clone()], &t.0.join("index.bin"), &OpenOptions::default());
        assert_eq!(lib.replays().len(), 8, "{:?}", lib.failures());
        let list = driven(&lib, Some(&own), |uid| (uid != "GONE").then(|| known(uid, uid != "JUMP")));
        let short: Vec<_> = list.iter().map(|d| (d.name.as_str(), d.best_ms, d.medal)).collect();
        assert_eq!(short, [("C", Some(350), 1), ("A", Some(150), 3), ("B", Some(90), 4), ("JUMP", None, 0)]);
    }

    #[test]
    fn junk_has_no_name_inside() {
        assert_eq!(name_inside(b"GBX\x06\x00"), None);
        assert_eq!(name_inside(&replay_file("A", 1)), None);
    }

    #[test]
    #[ignore = "reads the real library (read-only)"]
    fn real_lists_have_names_and_no_boxes() {
        let r = load();
        let unnamed = r.replays.iter().filter(|e| e.map == S::MAP_UNINDEXED()).count();
        let pictures = r.replays.iter().filter(|e| e.picture.is_some()).count();
        println!("{} replays, {unnamed} without a track name, {pictures} with a picture", r.replays.len());
        println!("{} driven, {} with a picture, {} fonts", r.driven.len(), r.driven.iter().filter(|d| d.picture.is_some()).count(), r.fonts.count());
        assert_eq!(unnamed, 0);
    }
}
