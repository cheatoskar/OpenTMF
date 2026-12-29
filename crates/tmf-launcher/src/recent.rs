//! What the start page lists: the latest replays and the tracks the player drove last.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use tmf_library::bests::{Bests, Limits, is_own_replay};
use tmf_library::{Library, MapEntry, ReplayEntry, ReplayQuery, ReplaySort, Thumbnail, TrackRef};
use tmf_rules::Score;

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

/// A track of an own run that is still on the disk.
#[derive(Clone, Debug, PartialEq)]
pub struct Driven {
    pub name: String,
    pub path: PathBuf,
    pub picture: Option<Source>,
    /// `None`: only runs with game modes, or points and respawns.
    pub best_ms: Option<u32>,
    /// 0 none, 1 bronze to 4 author.
    pub medal: u8,
}

#[derive(Default)]
pub struct Recent {
    pub replays: Vec<RecentReplay>,
    pub driven: Vec<Driven>,
    /// Fonts for names the built-in ones cannot write.
    pub fonts: Extra,
}

/// What the lists need of a track, from the player's index or the installed campaigns.
struct Known {
    name: String,
    path: PathBuf,
    thumbnail: Option<Thumbnail>,
    limits: Limits,
}

impl Known {
    fn of_map(m: &MapEntry) -> Known {
        Known { name: m.name_clean.clone(), path: m.file.path().to_path_buf(), thumbnail: m.thumbnail, limits: m.into() }
    }

    fn of_campaign(t: &TrackRef) -> Known {
        Known { name: t.name_clean.clone(), path: PathBuf::from(&t.path), thumbnail: t.thumbnail, limits: t.into() }
    }

    fn picture(&self) -> Option<Source> {
        self.thumbnail.map(|t| Source::Track { path: self.path.clone(), offset: t.offset, len: t.len })
    }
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
            Some(Known { name: k.name.clone(), path: k.path.clone(), ..*k })
        })
    }
}

/// Newest first, every track once.
fn driven(lib: &Library, own_root: Option<&Path>, bests: &Bests, find: impl Fn(&str) -> Option<Known>) -> Vec<Driven> {
    let newest_first = ReplayQuery { sort: ReplaySort::Date, descending: true, ..Default::default() };
    let mut seen: HashSet<&str> = HashSet::new();
    let own = lib.query_replays(&newest_first).into_iter().filter(|r| r.environment.can_be_raced() && is_own_replay(r.autosave, r.file.path(), own_root));
    let tracks = own.filter(|r| seen.insert(&r.map_uid)).filter_map(|r| {
        let k = find(&r.map_uid)?;
        let best_ms = match bests.score(&r.map_uid, &k.limits) {
            Some(Score::Time { time_ms }) => Some(time_ms),
            _ => None,
        };
        Some(Driven { medal: bests.medal(&r.map_uid, &k.limits) as u8, best_ms, picture: k.picture(), name: k.name, path: k.path })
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

    let q = ReplayQuery { sort: ReplaySort::Date, descending: true, ..Default::default() };
    let replays = lib.query_replays(&q).into_iter().filter(|e| e.environment.can_be_raced() && !tmf_library::is_try(e.file.path())).take(MAX).map(|e| {
        let track = tracks.find(&e.map_uid);
        RecentReplay {
            picture: track.as_ref().and_then(Known::picture),
            map: track.map(|k| k.name).or_else(|| name_in_file(e)).unwrap_or_else(|| S::MAP_UNINDEXED().to_string()),
            player: e.player_clean.clone(),
            time_ms: e.time_ms,
            path: e.file.path().to_path_buf(),
        }
    });
    let driven = driven(&lib, tmf_paths::own_replays_dir().as_deref(), &crate::library::bests(&lib), |uid| tracks.find(uid));
    Recent { replays: replays.collect(), driven, fonts: Extra::default() }.readable()
}

impl Recent {
    /// Brings the fonts its names need; characters no font has are left out instead of shown as boxes.
    fn readable(mut self) -> Recent {
        let mut names: Vec<&mut String> = Vec::new();
        for r in &mut self.replays {
            names.extend([&mut r.map, &mut r.player]);
        }
        names.extend(self.driven.iter_mut().map(|d| &mut d.name));
        self.fonts = Extra::for_names(&mut names);
        self
    }

    /// Pictures of the pages only: names and pictures of these tracks for the made-up ones.
    pub fn dress(&mut self, with: &[(String, Source)]) {
        for (d, (name, picture)) in self.driven.iter_mut().zip(with) {
            (d.name, d.picture) = (name.clone(), Some(picture.clone()));
        }
        for (r, (name, picture)) in self.replays.iter_mut().zip(with.iter().skip(3).step_by(2)) {
            (r.map, r.picture) = (name.clone(), Some(picture.clone()));
        }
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
        Recent { replays: replays.collect(), driven: driven.collect(), fonts: Extra::default() }.readable()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_library::OpenOptions;
    use tmf_rules::GameMode;

    fn known(name: &str, mode: tmf_rules::GameMode) -> Known {
        let medals = tmf_rules::MedalTargets::from_header(mode, [Some(400), Some(300), Some(200)], Some(100), None);
        Known { name: name.into(), path: name.into(), thumbnail: None, limits: Limits { medals, own_blocks: false } }
    }

    /// Header of a replay: the info chunk with track, time and player.
    fn replay_file(uid: &str, environment: &str, time: u32) -> Vec<u8> {
        let string = |s: &str| [&(s.len() as u32).to_le_bytes()[..], s.as_bytes()].concat();
        let mut chunk = [6u32.to_le_bytes(), 3u32.to_le_bytes(), 0x4000_0000u32.to_le_bytes()].concat();
        chunk.extend(string(uid));
        for s in [environment, "Author"] {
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
            std::fs::write(&p, replay_file(uid, if uid == "HIGH" { "Highlands" } else { "Stadium" }, time)).unwrap();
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
        at("own/high.Replay.Gbx", "HIGH", 50, 80);
        let lib = Library::open_with(&[t.0.clone()], &t.0.join("index.bin"), &OpenOptions::default());
        assert_eq!(lib.replays().len(), 9, "{:?}", lib.failures());
        let bests = Bests { replays: tmf_library::bests::own_times(lib.replays(), Some(&own)), ..Default::default() };
        let list = driven(&lib, Some(&own), &bests, |uid| {
            let mode = if uid == "JUMP" { GameMode::Platform } else { GameMode::Race };
            (uid != "GONE").then(|| known(uid, mode))
        });
        let short: Vec<_> = list.iter().map(|d| (d.name.as_str(), d.best_ms, d.medal)).collect();
        assert_eq!(short, [("C", Some(350), 1), ("A", Some(150), 3), ("B", Some(90), 4), ("JUMP", None, 0)]);
    }

    #[test]
    fn junk_has_no_name_inside() {
        assert_eq!(name_inside(b"GBX\x06\x00"), None);
        assert_eq!(name_inside(&replay_file("A", "Stadium", 1)), None);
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
