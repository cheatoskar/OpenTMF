//! Campaigns anybody can make: a folder with its tracks and a `campaign.toml` that says their order, their difficulty and
//! how they are played (docs/release/public/docs/CAMPAIGNS.md). They lie below [`tmf_paths::own_campaigns_dir`] or in the
//! folder `campaigns` of an extension.
//!
//! The text may come from anywhere: nothing here panics on it, and only track files inside the campaign's folder are ever
//! returned.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use tmf_modes::objects::MODES;
use tmf_modes::options::RaceModes;

use crate::cups::{Broken, check_file, clean_name, is_below};

pub const FILE: &str = "campaign.toml";
const MAX_FILE_BYTES: u64 = 64 << 10;
pub const MAX_TRACKS: usize = 200;
const MAX_CAMPAIGNS: usize = 200;
const MAX_LANGUAGES: usize = 32;
/// Seats of a split screen.
const MAX_PLAYERS: usize = 4;

/// The groups of the game's campaigns, in their order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Difficulty {
    #[default]
    #[serde(alias = "beginner")]
    White,
    #[serde(alias = "easy")]
    Green,
    #[serde(alias = "medium")]
    Blue,
    #[serde(alias = "hard")]
    Red,
    #[serde(alias = "extreme")]
    Black,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Entry {
    /// Relative to the campaign's folder, with `/`.
    file: String,
    #[serde(default)]
    difficulty: Difficulty,
    /// Instead of the campaign's.
    play: Option<RaceModes>,
}

#[derive(Clone, Debug, Deserialize)]
struct Sheet {
    name: String,
    /// By the two letters of the language.
    #[serde(default)]
    names: BTreeMap<String, String>,
    /// More than one: its tracks are played in split screen, by at least so many.
    #[serde(default = "alone")]
    players: usize,
    #[serde(default)]
    play: RaceModes,
    #[serde(default, rename = "track")]
    tracks: Vec<Entry>,
}

fn alone() -> usize {
    1
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub file: PathBuf,
    pub difficulty: Difficulty,
    pub play: RaceModes,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Campaign {
    /// Safe as a folder: the times driven in the campaign are kept under it.
    pub id: String,
    pub name: String,
    names: BTreeMap<String, String>,
    pub dir: PathBuf,
    /// Fewest players of its tracks; more than one play in split screen.
    pub players: usize,
    /// By difficulty, otherwise in the order of the file: the way from one track to the next.
    pub tracks: Vec<Track>,
    /// Tracks of the file that are not there.
    pub missing: Vec<String>,
}

fn check_play(play: &RaceModes) -> Result<(), String> {
    match play.modes.iter().find(|m| !MODES.contains(&m.as_str())) {
        Some(m) => Err(format!("the mode \"{}\" is unknown", m.escape_debug().take(40).collect::<String>())),
        None => Ok(()),
    }
}

impl Sheet {
    fn parse(text: &str) -> Result<Sheet, String> {
        let mut s: Sheet = toml::from_str(text).map_err(|e| e.message().to_string())?;
        s.name = clean_name(&s.name);
        if s.name.is_empty() {
            return Err("the campaign has no name".into());
        }
        if s.names.len() > MAX_LANGUAGES {
            return Err(format!("names in {} languages, at most {MAX_LANGUAGES} are possible", s.names.len()));
        }
        s.names.values_mut().for_each(|n| *n = clean_name(n));
        s.names.retain(|_, n| !n.is_empty());
        if !(1..=MAX_TRACKS).contains(&s.tracks.len()) {
            return Err(format!("{} tracks, 1 to {MAX_TRACKS} are possible", s.tracks.len()));
        }
        if !(1..=MAX_PLAYERS).contains(&s.players) {
            return Err(format!("{} players, 1 to {MAX_PLAYERS} are possible", s.players));
        }
        s.tracks.iter().try_for_each(|t| check_file(&t.file))?;
        std::iter::once(&s.play).chain(s.tracks.iter().filter_map(|t| t.play.as_ref())).try_for_each(check_play)?;
        Ok(s)
    }
}

fn read(file: &Path) -> Result<String, String> {
    let mut bytes = Vec::new();
    let f = std::fs::File::open(file).map_err(|e| e.to_string())?;
    f.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(format!("{FILE} is larger than {} KB", MAX_FILE_BYTES >> 10));
    }
    String::from_utf8(bytes).map_err(|_| format!("{FILE} is not UTF-8"))
}

/// `from` and the folder's name as one word for a folder. Two names that would look the same get different ones.
fn id_of(from: &str, folder: &str) -> String {
    let whole = if from.is_empty() { folder.to_string() } else { format!("{from}.{folder}") };
    let small = whole.to_lowercase();
    let word: String = small.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).take(48).collect();
    let sum = small.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    format!("{word}-{:08x}", sum as u32)
}

impl Campaign {
    /// `from`: the extension it belongs to, empty for the player's own folder.
    pub fn load(from: &str, dir: &Path) -> Result<Campaign, String> {
        let sheet = Sheet::parse(&read(&dir.join(FILE))?)?;
        let (mut tracks, mut missing) = (Vec::new(), Vec::new());
        for t in sheet.tracks {
            match tmf_paths::resolve_ci(dir, &t.file).filter(|p| p.is_file() && is_below(dir, p)) {
                Some(file) => tracks.push(Track { file, difficulty: t.difficulty, play: t.play.unwrap_or_else(|| sheet.play.clone()) }),
                None => missing.push(t.file),
            }
        }
        if tracks.is_empty() {
            return Err("none of its tracks is in the folder".into());
        }
        tracks.sort_by_key(|t| t.difficulty);
        let id = id_of(from, &dir.file_name().unwrap_or_default().to_string_lossy());
        Ok(Campaign { id, name: sheet.name, names: sheet.names, dir: dir.to_path_buf(), players: sheet.players, tracks, missing })
    }

    /// In a language ("de"), else as the campaign is called.
    pub fn name_in(&self, language: &str) -> &str {
        self.names.get(language).unwrap_or(&self.name)
    }

    pub fn group(&self, difficulty: Difficulty) -> impl Iterator<Item = &Track> {
        self.tracks.iter().filter(move |t| t.difficulty == difficulty)
    }

    pub fn track(&self, file: &Path) -> Option<&Track> {
        self.tracks.iter().find(|t| t.file == file)
    }

    /// The one after `file`; `None` after the last.
    pub fn next(&self, file: &Path) -> Option<&Track> {
        self.tracks.iter().skip_while(|t| t.file != file).nth(1)
    }
}

/// All campaigns below `roots` (the extension they come from and the folder), by name, and what could not be read.
pub fn list(roots: &[(String, PathBuf)]) -> (Vec<Campaign>, Vec<Broken>) {
    let (mut found, mut broken) = (Vec::new(), Vec::new());
    for (from, root) in roots {
        let dirs = std::fs::read_dir(root).into_iter().flatten().flatten().map(|e| e.path()).filter(|d| d.join(FILE).is_file());
        for dir in dirs.take(MAX_CAMPAIGNS) {
            match Campaign::load(from, &dir) {
                Ok(c) => found.push(c),
                Err(why) => broken.push(Broken { folder: dir.file_name().unwrap_or_default().to_string_lossy().into_owned(), why }),
            }
        }
    }
    found.sort_by_cached_key(|c| (c.name.to_lowercase(), c.id.clone()));
    broken.sort_by(|a, b| a.folder.cmp(&b.folder));
    (found, broken)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("tmf-campaigns-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Dir(d)
        }
        fn put(&self, rel: &str, text: &[u8]) -> PathBuf {
            let p = self.0.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, text).unwrap();
            p
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const GOOD: &str = r#"
name = "$f00Two Tricks"
names = { de = "Zwei Tricks" }

[play]
modes = ["portal"]
[play.options.portal]
distance = 90

[[track]]
file = "b.Challenge.Gbx"
difficulty = "red"

[[track]]
file = "sub/A.challenge.gbx"
difficulty = "beginner"

[[track]]
file = "gone.Challenge.Gbx"

[[track]]
file = "c.Challenge.Gbx"
difficulty = "red"
play = { modes = ["items"] }
"#;

    #[test]
    fn a_campaign_lists_its_tracks_by_difficulty() {
        let d = Dir::new("good");
        d.put("mine/campaign.toml", GOOD.as_bytes());
        for t in ["b", "sub/a", "c"] {
            d.put(&format!("mine/{t}.Challenge.Gbx"), b"x");
        }
        let (all, broken) = list(&[(String::new(), d.0.clone())]);
        assert!(broken.is_empty(), "{broken:?}");
        let c = &all[0];
        assert_eq!((c.name.as_str(), c.name_in("de"), c.name_in("fr")), ("Two Tricks", "Zwei Tricks", "Two Tricks"));
        let names: Vec<_> = c.tracks.iter().map(|t| t.file.file_name().unwrap().to_string_lossy().to_lowercase()).collect();
        assert_eq!(names, ["a.challenge.gbx", "b.challenge.gbx", "c.challenge.gbx"]);
        assert_eq!(c.missing, ["gone.Challenge.Gbx"]);
        assert_eq!(c.players, 1);
        assert_eq!((c.tracks[1].play.modes[0].as_str(), c.tracks[1].play.options.portal.distance), ("portal", 90));
        assert_eq!((c.tracks[2].play.modes[0].as_str(), c.tracks[2].play.options.portal.distance), ("items", 0));
        assert_eq!(c.group(Difficulty::Red).count(), 2);
        assert_eq!(c.next(&c.tracks[0].file), Some(&c.tracks[1]));
        assert_eq!((c.next(&c.tracks[2].file), c.next(Path::new("elsewhere"))), (None, None));
    }

    #[test]
    fn a_bad_file_is_named_and_the_others_stay() {
        let d = Dir::new("bad");
        let with = |file: &str| format!("name = \"x\"\n[[track]]\nfile = '{file}'\n");
        d.put("good/a.Challenge.Gbx", b"x");
        d.put("good/campaign.toml", with("a.Challenge.Gbx").as_bytes());
        d.put("outside.Challenge.Gbx", b"x");
        let bad: Vec<(&str, Vec<u8>)> = vec![
            ("empty", vec![]),
            ("binary", vec![0xff, 0xfe, 0, 1]),
            ("no-name", b"name = \" $o \"\n[[track]]\nfile = \"a.Challenge.Gbx\"".to_vec()),
            ("no-tracks", b"name = \"x\"".to_vec()),
            ("no-files", with("a.Challenge.Gbx").into_bytes()),
            ("huge", format!("name = \"x\"\n#{}", "x".repeat(MAX_FILE_BYTES as usize)).into_bytes()),
            ("many", format!("name = \"x\"\n{}", "[[track]]\nfile = \"a.Challenge.Gbx\"\n".repeat(MAX_TRACKS + 1)).into_bytes()),
            ("deep", format!("name = \"x\"\na = {}", "[".repeat(5000)).into_bytes()),
            ("mode", format!("{}\n[play]\nmodes = [\"later\"]", "name = \"x\"").into_bytes()),
            ("options", format!("name = \"x\"\n[play.options.portal]\ndistance = -5\n{}", "[[track]]\nfile = \"a.Challenge.Gbx\"").into_bytes()),
            ("difficulty", b"name = \"x\"\n[[track]]\nfile = \"a.Challenge.Gbx\"\ndifficulty = \"purple\"".to_vec()),
            ("nobody", format!("players = 0\n{}", with("a.Challenge.Gbx")).into_bytes()),
            ("crowd", format!("players = 5\n{}", with("a.Challenge.Gbx")).into_bytes()),
            ("up", with("../outside.Challenge.Gbx").into_bytes()),
            ("back", with(r"..\outside.Challenge.Gbx").into_bytes()),
            ("disk", with("C:/outside.Challenge.Gbx").into_bytes()),
            ("root", with("/outside.Challenge.Gbx").into_bytes()),
            ("share", with(r"\\host\share\a.Challenge.Gbx").into_bytes()),
            ("other", with("campaign.toml").into_bytes()),
        ];
        for (name, text) in &bad {
            d.put(&format!("{name}/campaign.toml"), text);
        }
        let (all, broken) = list(&[(String::new(), d.0.clone())]);
        assert_eq!(all.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["x"]);
        let mut names: Vec<&str> = bad.iter().map(|b| b.0).collect();
        names.sort_unstable();
        assert_eq!(broken.iter().map(|b| b.folder.as_str()).collect::<Vec<_>>(), names);
        assert!(broken.iter().all(|b| !b.why.is_empty()));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_folder_is_not_followed() {
        let d = Dir::new("link");
        let outside = d.put("outside.Challenge.Gbx", b"x");
        d.put("c/campaign.toml", b"name = \"x\"\n[[track]]\nfile = \"a.Challenge.Gbx\"");
        std::os::unix::fs::symlink(outside, d.0.join("c/a.Challenge.Gbx")).unwrap();
        assert!(Campaign::load("", &d.0.join("c")).is_err());
    }

    #[test]
    fn the_ids_are_folders_and_differ() {
        let ids = [id_of("", "My Campaign"), id_of("", "My-Campaign"), id_of("pack", "My Campaign"), id_of("", ".."), id_of("", "ä"), id_of("", "ö")];
        for (i, a) in ids.iter().enumerate() {
            assert!(a.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)), "{a}");
            assert!(!ids[i + 1..].contains(a), "{a}");
        }
        assert_eq!(id_of("", "Mine"), id_of("", "mine"), "one folder on Windows");
    }
}
