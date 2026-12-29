//! Cups: a few tracks driven one after the other, one folder each below [`tmf_paths::cups_dir`] with a `cup.toml`. The
//! launcher and the split-screen menu read and write them here. The shipped cups name tracks of the installed campaigns.
//!
//! A cup may come from somebody else: a path in it has to stay inside a known track folder or the cup's own one, and
//! nothing but a track file or the folder of a 3D track is ever returned.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::text::strip_format_codes;

const FILE: &str = "cup.toml";
/// Of [`Cup::save`] after a crash.
const LEFTOVER: &str = "cup.new";
const MAX_FILE_BYTES: u64 = 64 << 10;
/// Most races of a cup (`tmf_mp::admin::MAX_RACES`).
pub const MAX_TRACKS: usize = 32;
/// In characters.
pub const MAX_NAME: usize = 40;
const MAX_LAPS: u32 = 100;
const MAX_PATH: usize = 400;
const MAX_CUPS: usize = 500;

/// The folder a track is named from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    /// The installed campaigns.
    Game,
    /// The player's tracks: those of the game, the editor's and the downloads.
    #[default]
    Tracks,
    /// The folder of a 3D track.
    #[serde(rename = "3d")]
    Models,
    /// The cup's own folder.
    Cup,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CupTrack {
    #[serde(default)]
    pub from: Place,
    /// Relative, with `/`.
    pub file: String,
    /// Finds a track that was moved.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub uid: String,
    /// To show while the track is missing.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cup {
    pub name: String,
    /// File in the cup's folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
    /// Instead of the tracks' own laps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub laps: Option<u32>,
    #[serde(default, rename = "track")]
    pub tracks: Vec<CupTrack>,
    /// `None`: shipped, or not saved yet.
    #[serde(skip)]
    pub dir: Option<PathBuf>,
}

/// A folder whose `cup.toml` cannot be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Broken {
    pub folder: String,
    pub why: String,
}

/// Where tracks may lie.
#[derive(Clone, Debug, Default)]
pub struct Folders {
    pub game: Option<PathBuf>,
    pub tracks: Vec<PathBuf>,
    pub models: Option<PathBuf>,
}

impl Folders {
    /// `packs`: `Packs` folder of the install, `None` = the default one.
    pub fn of(packs: Option<&Path>) -> Folders {
        let found = packs.map(Path::to_path_buf).or_else(|| tmf_paths::find_packs(None));
        let mut tracks = tmf_paths::tracks_dirs_for(packs);
        tracks.extend(tmf_paths::editor_tracks_dir());
        tracks.extend(tmf_paths::downloads_dir().map(|d| d.join("Tracks")));
        Folders { game: found.and_then(|p| crate::official_campaigns_dir(&p)), tracks, models: tmf_paths::tracks3d_dir() }
    }

    /// How this cup names the track; `None`: it lies in no known folder.
    pub fn name(&self, cup: &Cup, path: &Path) -> Option<(Place, String)> {
        let below = |root: &PathBuf| {
            let rest = path.strip_prefix(root).map(Path::to_path_buf).ok();
            // Written in another way, for example with other capital letters.
            let rest = rest.or_else(|| Some(path.canonicalize().ok()?.strip_prefix(root.canonicalize().ok()?).ok()?.to_path_buf()))?;
            let parts: Option<Vec<&str>> = rest.components().map(|c| c.as_os_str().to_str()).collect();
            parts.map(|p| p.join("/")).filter(|f| !f.is_empty())
        };
        let roots = cup.dir.iter().map(|d| (Place::Cup, d));
        let roots = roots.chain(self.game.iter().map(|d| (Place::Game, d))).chain(self.models.iter().map(|d| (Place::Models, d)));
        roots.chain(self.tracks.iter().map(|d| (Place::Tracks, d))).filter_map(|(from, d)| Some((from, below(d)?))).find(|(from, f)| check_path(*from, f).is_ok())
    }

    /// The file of a track, or the folder of a 3D track. `by_uid`: a known track, for one that is not where it was.
    pub fn find(&self, cup: &Cup, t: &CupTrack, by_uid: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
        check_path(t.from, &t.file).ok()?;
        let roots: Vec<&PathBuf> = match t.from {
            Place::Game => self.game.iter().collect(),
            Place::Tracks => self.tracks.iter().collect(),
            Place::Models => self.models.iter().collect(),
            Place::Cup => cup.dir.iter().collect(),
        };
        let kind = |p: &PathBuf| if t.from == Place::Models { p.join("track.glb").is_file() } else { p.is_file() };
        let here = roots.into_iter().find_map(|r| tmf_paths::resolve_ci(r, &t.file).filter(|p| kind(p) && is_below(r, p)));
        here.or_else(|| Some(t.uid.as_str()).filter(|u| !u.is_empty()).and_then(by_uid))
    }
}

/// One word for a track file however it is written. The game's own ones differ ("D01-endurance" lies on the disk,
/// "D01-Endurance" in the campaign), and Windows does not mind.
pub fn path_key(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/").to_lowercase()
}

/// Also after following links.
pub(crate) fn is_below(root: &Path, path: &Path) -> bool {
    matches!((root.canonicalize(), path.canonicalize()), (Ok(r), Ok(p)) if p != r && p.starts_with(&r))
}

/// A track file below the folder it is named from.
#[cfg(feature = "campaign-folders")]
pub(crate) fn check_file(file: &str) -> Result<(), String> {
    check_path(Place::Cup, file)
}

fn check_path(from: Place, file: &str) -> Result<(), String> {
    let bad = |why: &str| Err(format!("track \"{}\": {why}", file.chars().filter(|c| !c.is_control()).take(80).collect::<String>()));
    if file.is_empty() || file.len() > MAX_PATH || file.contains(|c: char| c.is_control() || c == ':') {
        return bad("no usable path");
    }
    let parts: Vec<&str> = file.split(['/', '\\']).collect();
    if parts.iter().any(|p| p.is_empty() || p.trim_matches(['.', ' ']).is_empty()) {
        return bad("the path has to stay inside its folder");
    }
    if from == Place::Models {
        return if parts.len() == 1 { Ok(()) } else { bad("a 3D track is named by its folder") };
    }
    if !file.to_ascii_lowercase().ends_with(".challenge.gbx") {
        return bad("no track file");
    }
    Ok(())
}

/// A name as it is shown and saved: one line without format codes, at most [`MAX_NAME`] characters.
pub fn clean_name(name: &str) -> String {
    let plain: String = strip_format_codes(name).chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    plain.trim().chars().take(MAX_NAME).collect::<String>().trim_end().to_string()
}

impl Cup {
    pub fn parse(text: &str) -> Result<Cup, String> {
        let mut c: Cup = toml::from_str(text).map_err(|e| e.message().to_string())?;
        c.name = clean_name(&c.name);
        c.tracks.iter_mut().for_each(|t| t.name = clean_name(&t.name));
        c.check()?;
        Ok(c)
    }

    fn check(&self) -> Result<(), String> {
        if self.name.is_empty() {
            return Err("the cup has no name".into());
        }
        if self.tracks.len() > MAX_TRACKS {
            return Err(format!("{} tracks, at most {MAX_TRACKS} are possible", self.tracks.len()));
        }
        if self.laps.is_some_and(|l| !(1..=MAX_LAPS).contains(&l)) {
            return Err(format!("laps: 1 to {MAX_LAPS}"));
        }
        if let Some(p) = &self.picture {
            let small = p.to_ascii_lowercase();
            if p.len() > 200 || p.contains(['/', '\\', ':']) || ![".png", ".jpg", ".jpeg"].iter().any(|e| small.ends_with(e)) {
                return Err("picture: a PNG or JPEG file in the cup's folder".into());
            }
        }
        self.tracks.iter().try_for_each(|t| check_path(t.from, &t.file))
    }

    pub fn load(dir: &Path) -> Result<Cup, String> {
        let file = dir.join(FILE);
        let mut bytes = Vec::new();
        let f = std::fs::File::open(&file).map_err(|e| e.to_string())?;
        f.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Err(format!("{FILE} is larger than {} KB", MAX_FILE_BYTES >> 10));
        }
        let text = std::str::from_utf8(&bytes).map_err(|_| format!("{FILE} is not UTF-8"))?;
        Ok(Cup { dir: Some(dir.to_path_buf()), ..Cup::parse(text)? })
    }

    /// Writes the cup into its folder, or into a new one below `root`.
    pub fn save(&mut self, root: &Path) -> Result<(), String> {
        self.name = clean_name(&self.name);
        self.check()?;
        let text = toml::to_string(self).map_err(|e| e.to_string())?;
        // Never replace a good file by one that cannot be read.
        Cup::parse(&text)?;
        if text.len() as u64 > MAX_FILE_BYTES {
            return Err(format!("the cup is larger than {} KB", MAX_FILE_BYTES >> 10));
        }
        let dir = match &self.dir {
            Some(d) => own_folder(root, d)?,
            None => free_folder(root, &self.name)?,
        };
        let (new, file) = (dir.join(LEFTOVER), dir.join(FILE));
        std::fs::write(&new, text).and_then(|()| std::fs::rename(&new, &file)).map_err(|e| {
            let _ = std::fs::remove_file(&new);
            if self.dir.is_none() {
                let _ = std::fs::remove_dir(&dir);
            }
            format!("{}: {e}", file.display())
        })?;
        self.dir = Some(dir);
        Ok(())
    }

    /// Removes `cup.toml` and the folder, if nothing else lies in it: tracks and pictures in it belong to the player.
    pub fn delete(&self, root: &Path) -> Result<(), String> {
        let dir = own_folder(root, self.dir.as_ref().ok_or("this cup comes with the game")?)?;
        for name in [FILE, LEFTOVER] {
            match std::fs::remove_file(dir.join(name)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("{}: {e}", dir.join(name).display())),
                _ => {}
            }
        }
        let _ = std::fs::remove_dir(dir);
        Ok(())
    }

    pub fn picture_file(&self) -> Option<PathBuf> {
        let dir = self.dir.as_ref()?;
        Some(dir.join(self.picture.as_ref()?)).filter(|p| p.is_file() && is_below(dir, p))
    }
}

/// `dir` if it is a real folder directly below `root`.
fn own_folder(root: &Path, dir: &Path) -> Result<PathBuf, String> {
    let real = std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir());
    let inside = matches!((root.canonicalize(), dir.canonicalize()), (Ok(r), Ok(d)) if d.parent() == Some(r.as_path()));
    if real && inside { Ok(dir.to_path_buf()) } else { Err(format!("{}: no folder of a cup", dir.display())) }
}

/// Safe as a folder on every system.
fn folder_name(name: &str) -> String {
    let plain: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || " -_".contains(c) { c } else { '-' }).collect();
    let plain = plain.trim_matches([' ', '-']);
    let small = plain.to_ascii_lowercase();
    let device = ["con", "prn", "aux", "nul"].contains(&small.as_str()) || (small.len() == 4 && (small.starts_with("com") || small.starts_with("lpt")));
    if plain.is_empty() || device { format!("Cup {plain}").trim_end().to_string() } else { plain.to_string() }
}

/// Makes a folder that was not there before.
fn free_folder(root: &Path, name: &str) -> Result<PathBuf, String> {
    std::fs::create_dir_all(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let base = folder_name(name);
    for n in 1..1000 {
        let dir = root.join(if n == 1 { base.clone() } else { format!("{base} {n}") });
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("{}: {e}", dir.display())),
        }
    }
    Err(format!("too many cups called {base}"))
}

/// The player's cups by name, and what could not be read.
pub fn list(root: &Path) -> (Vec<Cup>, Vec<Broken>) {
    let dirs = std::fs::read_dir(root).into_iter().flatten().flatten().map(|e| e.path()).filter(|d| d.join(FILE).is_file());
    let (mut cups, mut broken) = (Vec::new(), Vec::new());
    for dir in dirs.take(MAX_CUPS) {
        match Cup::load(&dir) {
            Ok(c) => cups.push(c),
            Err(why) => broken.push(Broken { folder: dir.file_name().unwrap_or_default().to_string_lossy().into_owned(), why }),
        }
    }
    cups.sort_by_cached_key(|c| (c.name.to_lowercase(), c.dir.clone()));
    broken.sort_by(|a, b| a.folder.cmp(&b.folder));
    (cups, broken)
}

const A08: [&str; 2] = ["White/A08-Endurance", "KDBPTuNkrZG6jMxuRqmDBbLjfp6"];
const B08: [&str; 2] = ["Green/B08-Endurance", "u8RcNHvafbeKfHcNvgye0uq_jpb"];
const C05: [&str; 2] = ["Blue/C05-Endurance", "UR7xWwTkMeFB2kqVLVVOGDBCKFb"];
const C14: [&str; 2] = ["Blue/C14-Endurance", "uuGCAivChymPBU6TAHp6qIKSoR4"];
const D01: [&str; 2] = ["Red/D01-Endurance", "E0ZXX6DbQ1wZXMiLYW77zgjFcB9"];
const D06: [&str; 2] = ["Red/D06-Obstacle", "Twnk9iISEER4KYGY8bfPffK5BU5"];
const D14: [&str; 2] = ["Red/D14-Endurance", "vIIX52BcNOt86BJ1NrZq6_bJir5"];
const D15: [&str; 2] = ["Red/D15-Endurance", "q9ETZ0R5yClf_9wDxsPI41gO6V6"];
const E03: [&str; 2] = ["Black/E03-Endurance", "DTq2M5w_EKfxPgXLRJ29kHndMYj"];
const E05: [&str; 2] = ["Black/E05-Endurance", "eMBnCjky7WmlP9G0R9xOrNFQV7c"];

/// Name, laps, tracks. These ten are all tracks with several laps in the Nations campaign, the only one that both Nations
/// Forever and United Forever bring along.
const SHIPPED: [(&str, Option<u32>, [[&str; 2]; 4]); 4] = [
    ("Starter Cup", None, [A08, B08, C05, C14]),
    ("Expert Cup", None, [D06, D01, D14, E03]),
    // The four that are set at night.
    ("Night Cup", None, [A08, D06, C05, D14]),
    // With their own 10 and 60 laps the last two would take up to an hour.
    ("Five Lap Cup", Some(5), [B08, D01, D15, E05]),
];

/// The cups every player has; their names are msgids.
pub fn shipped() -> Vec<Cup> {
    let track = |[file, uid]: [&str; 2]| CupTrack {
        from: Place::Game,
        file: format!("Nations/{file}.Challenge.Gbx"),
        uid: uid.into(),
        name: file.rsplit('/').next().unwrap_or(file).into(),
    };
    SHIPPED.into_iter().map(|(name, laps, tracks)| Cup { name: name.into(), laps, tracks: tracks.map(track).to_vec(), ..Default::default() }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_track_is_found_under_both_spellings() {
        let d = Dir::new("spelling");
        let file = d.put("game/Red/D01-endurance.Challenge.Gbx");
        let folders = Folders { game: Some(d.0.join("game")), ..Default::default() };
        for name in ["Red/D01-endurance.Challenge.Gbx", "Red/D01-Endurance.Challenge.Gbx", "RED\\d01-ENDURANCE.challenge.gbx"] {
            let t = CupTrack { from: Place::Game, file: name.into(), uid: String::new(), name: String::new() };
            let found = folders.find(&Cup::default(), &t, |_| None).unwrap_or_else(|| panic!("{name}"));
            assert!(found.is_file() && path_key(&found) == path_key(&file), "{name}");
        }
    }

    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("tmf-cups-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Dir(d)
        }
        fn put(&self, rel: &str) -> PathBuf {
            let p = self.0.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, "x").unwrap();
            p
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn track(from: Place, file: &str) -> CupTrack {
        CupTrack { from, file: file.into(), ..Default::default() }
    }

    #[test]
    fn a_cup_goes_to_its_file_and_back() {
        let d = Dir::new("round");
        let root = d.0.join("cups");
        let tracks = vec![CupTrack { uid: "U1".into(), name: "One".into(), ..track(Place::Tracks, "My/One.Challenge.Gbx") }, track(Place::Models, "ring"), track(Place::Game, "Nations/A.Challenge.Gbx")];
        let mut c = Cup { name: " $f00My\nCup ".into(), laps: Some(3), picture: Some("cover.JPG".into()), tracks, dir: None };
        c.save(&root).unwrap();
        assert_eq!((c.name.as_str(), c.dir.clone().unwrap()), ("My Cup", root.join("My Cup")));
        let mut other = Cup { name: "My Cup".into(), ..Default::default() };
        other.save(&root).unwrap();
        assert_eq!(other.dir.clone().unwrap(), root.join("My Cup 2"), "never over another cup");
        assert_eq!(list(&root), (vec![c.clone(), other], vec![]));
        // Another name and order, the same folder.
        c.name = "A new name".into();
        c.tracks.swap(0, 2);
        c.save(&root).unwrap();
        assert_eq!((list(&root).0[0].clone(), list(&root).0.len()), (c, 2));
    }

    #[test]
    fn bad_files_are_refused_with_a_reason() {
        let one = |file: &str| format!("name = \"x\"\n[[track]]\nfrom = \"tracks\"\nfile = '{file}'\n");
        assert!(Cup::parse(&one("a/b.Challenge.Gbx")).is_ok() && Cup::parse(&one(r"a\b.challenge.gbx")).is_ok());
        for bad in [
            r"..\b.Challenge.Gbx", "a/../../b.Challenge.Gbx", "/b.Challenge.Gbx", r"\\host\share\b.Challenge.Gbx", "C:/b.Challenge.Gbx", "a/.. /b.Challenge.Gbx",
            "b.Replay.Gbx", "b.txt", "b.Challenge.Gbx:x", "", "a//b.Challenge.Gbx",
        ] {
            assert!(Cup::parse(&one(bad)).is_err(), "{bad}");
        }
        let many = format!("name = \"x\"\n{}", "[[track]]\nfile = \"a.Challenge.Gbx\"\n".repeat(MAX_TRACKS + 1));
        let bad = [
            "", "name = ", "name = \"\"", "name = \" $o \"", "name = \"x\"\nlaps = 0", "name = \"x\"\nlaps = 101", "name = \"x\"\nlaps = -1", "name = \"x\"\npicture = \"../a.png\"",
            "name = \"x\"\npicture = \"a.exe\"", "name = \"x\"\n[[track]]\nfrom = \"disk\"\nfile = \"a.Challenge.Gbx\"", "name = \"x\"\n[[track]]\nfrom = \"3d\"\nfile = \"a/b\"", &many,
        ];
        for bad in bad {
            assert!(!Cup::parse(bad).unwrap_err().is_empty(), "{bad}");
        }
        assert_eq!(Cup::parse(&format!("name = \"{}\"", "ä".repeat(300))).unwrap().name.chars().count(), MAX_NAME);
    }

    #[test]
    fn a_broken_cup_is_named_and_the_others_stay() {
        let d = Dir::new("broken");
        for (name, text) in [("good", "name = \"Good\"".to_string()), ("bad", "name = 5".into()), ("huge", format!("name = \"x\"\n#{}", "x".repeat(MAX_FILE_BYTES as usize)))] {
            std::fs::create_dir_all(d.0.join(name)).unwrap();
            std::fs::write(d.0.join(name).join(FILE), text).unwrap();
        }
        std::fs::write(d.0.join("good").join("notes.txt"), "x").unwrap();
        std::fs::create_dir_all(d.0.join("empty")).unwrap();
        let (cups, broken) = list(&d.0);
        assert_eq!(cups.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Good"]);
        assert_eq!(broken.iter().map(|b| b.folder.as_str()).collect::<Vec<_>>(), ["bad", "huge"]);
        assert!(broken[1].why.contains("larger"));
        assert_eq!(list(&d.0.join("none")), (vec![], vec![]));
    }

    #[test]
    fn tracks_are_found_only_in_their_folders() {
        let d = Dir::new("find");
        let own = d.put("docs/Challenges/One.Challenge.Gbx");
        let game = d.put("game/Nations/A.Challenge.Gbx");
        let inside = d.put("cups/c/Mine.Challenge.Gbx");
        d.put("docs/Challenges/One.Replay.Gbx");
        d.put("models/ring/track.glb");
        d.put("models/half/notes.txt");
        let outside = d.put("outside/X.Challenge.Gbx");
        let f = Folders { game: Some(d.0.join("game")), tracks: vec![d.0.join("none"), d.0.join("docs")], models: Some(d.0.join("models")) };
        let cup = Cup { dir: Some(d.0.join("cups/c")), ..Default::default() };
        let find = |from, file: &str| f.find(&cup, &track(from, file), |_| None);
        let same = |a: Option<PathBuf>, b: &Path| a.and_then(|a| a.canonicalize().ok()) == b.canonicalize().ok();
        assert!(same(find(Place::Tracks, "challenges/one.challenge.gbx"), &own));
        assert!(same(find(Place::Game, r"Nations\A.Challenge.Gbx"), &game) && same(find(Place::Cup, "Mine.Challenge.Gbx"), &inside));
        assert!(same(find(Place::Models, "ring"), &d.0.join("models/ring")) && find(Place::Models, "half").is_none());
        for (from, file) in [(Place::Tracks, "../outside/X.Challenge.Gbx"), (Place::Tracks, "Challenges/One.Replay.Gbx"), (Place::Game, "One.Challenge.Gbx"), (Place::Tracks, "Challenges")] {
            assert!(find(from, file).is_none(), "{file}");
        }
        assert!(f.find(&Cup::default(), &track(Place::Cup, "Mine.Challenge.Gbx"), |_| None).is_none(), "a shipped cup has no folder");
        // Moved: the index knows where to.
        let moved = CupTrack { uid: "U".into(), ..track(Place::Tracks, "gone.Challenge.Gbx") };
        assert_eq!(f.find(&cup, &moved, |u| (u == "U").then(|| own.clone())), Some(own.clone()));
        assert_eq!(f.find(&cup, &track(Place::Tracks, "gone.Challenge.Gbx"), |_| Some(own.clone())), None, "no uid, nothing to look for");

        assert_eq!(f.name(&cup, &own), Some((Place::Tracks, "Challenges/One.Challenge.Gbx".into())));
        assert_eq!(f.name(&cup, &d.0.join("game/../docs/Challenges/One.Challenge.Gbx")), Some((Place::Tracks, "Challenges/One.Challenge.Gbx".into())));
        assert_eq!(f.name(&cup, &game), Some((Place::Game, "Nations/A.Challenge.Gbx".into())));
        assert_eq!(f.name(&cup, &inside), Some((Place::Cup, "Mine.Challenge.Gbx".into())));
        assert_eq!(f.name(&cup, &d.0.join("models/ring")), Some((Place::Models, "ring".into())));
        assert_eq!((f.name(&cup, &outside), f.name(&cup, &d.0.join("docs"))), (None, None));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_leads_nowhere_else() {
        let d = Dir::new("link");
        d.put("outside/X.Challenge.Gbx");
        std::fs::create_dir_all(d.0.join("docs")).unwrap();
        std::os::unix::fs::symlink(d.0.join("outside"), d.0.join("docs/in")).unwrap();
        let f = Folders { tracks: vec![d.0.join("docs")], ..Default::default() };
        assert!(f.find(&Cup::default(), &track(Place::Tracks, "in/X.Challenge.Gbx"), |_| None).is_none());
    }

    #[test]
    fn only_cups_are_deleted_and_nothing_else_in_their_folder() {
        let d = Dir::new("delete");
        let root = d.0.join("cups");
        let mut c = Cup { name: "Gone".into(), ..Default::default() };
        c.save(&root).unwrap();
        c.delete(&root).unwrap();
        assert!(!root.join("Gone").exists());
        c.dir = None;
        c.save(&root).unwrap();
        let mine = d.put("cups/Gone/Mine.Challenge.Gbx");
        c.delete(&root).unwrap();
        assert!(mine.is_file() && !root.join("Gone").join(FILE).exists() && list(&root).0.is_empty());

        d.put("elsewhere/cup.toml");
        d.put("cups/a/deeper/cup.toml");
        for wrong in [d.0.join("elsewhere"), root.join("../elsewhere"), root.clone(), root.join("a/deeper"), root.join("none")] {
            let mut c = Cup { name: "x".into(), dir: Some(wrong.clone()), ..Default::default() };
            assert!(c.delete(&root).is_err() && c.save(&root).is_err(), "{}", wrong.display());
        }
        assert!(d.0.join("elsewhere").join(FILE).is_file() && shipped()[0].delete(&root).is_err());
    }

    #[test]
    fn names_become_safe_folders() {
        for (name, want) in [("My Cup", "My Cup"), ("../../x", "x"), ("C:\\a", "C--a"), ("con", "Cup con"), ("ÄÖ", "Cup"), ("a.b. ", "a-b")] {
            assert_eq!(folder_name(name), want, "{name}");
        }
    }

    #[test]
    fn shipped_cups_have_four_different_tracks() {
        for c in shipped() {
            c.check().unwrap();
            let mut uids: Vec<_> = c.tracks.iter().map(|t| t.uid.clone()).collect();
            uids.sort();
            uids.dedup();
            assert_eq!(uids.len(), 4, "{}", c.name);
        }
    }

    /// `TMF_CAMPAIGNS_DIR` names another install.
    #[test]
    #[ignore = "needs the installed game"]
    fn shipped_cups_are_installed_and_have_laps() {
        let f = Folders { game: tmf_paths::campaigns_dir(), ..Default::default() };
        for c in shipped() {
            for t in &c.tracks {
                let path = f.find(&c, t, |_| None).unwrap_or_else(|| panic!("{} is missing", t.file));
                let meta = FileMeta { path: path.to_string_lossy().into_owned(), size: 0, mtime_ns: 0 };
                let Record::Map(m) = crate::read_record(meta) else { panic!("{}", t.file) };
                assert_eq!((&m.uid, &m.name_clean), (&t.uid, &t.name));
                assert!(m.laps > 1 && m.map_type == crate::MapType::Race && m.thumbnail.is_some(), "{}", t.file);
            }
        }
    }

    use crate::{FileMeta, Record};
}
