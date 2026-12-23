//! The player's own 3D tracks: one folder per track with `track.glb` and `track.track3d`, and the one file they are
//! shared as, a zip of these two. Shared files are untrusted: only the two known names are read, each up to a limit
//! that counts what really comes out, and both must be readable as a track before anything is written.

use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use crate::credit::Credit;
use crate::model::Model;
use crate::settings::{self, Draft, Settings, value_text};
use crate::{MAX_FILE_BYTES, author, glb, read_limited};

/// Of the shared file.
pub const EXTENSION: &str = "otm3d";
const MODEL: &str = "track.glb";
const SETTINGS: &str = "track.track3d";
/// Of [`write`] after a crash.
const LEFTOVER: &str = "track.new";
/// Of a model that is shared or comes from a shared file; larger ones only as an own import.
const MAX_SHARED_BYTES: u64 = 256 << 20;
const MAX_ENTRIES: usize = 16;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub dir: PathBuf,
    pub name: String,
    pub credit: Option<String>,
    /// Has start and finish.
    pub finished: bool,
}

impl Entry {
    /// For [`crate::Track::load`].
    pub fn file(&self) -> PathBuf {
        self.dir.join(MODEL)
    }
}

/// Tracks below `root` by name; folders without readable settings are left out.
pub fn list(root: &Path) -> Vec<Entry> {
    let dirs = std::fs::read_dir(root).into_iter().flatten().flatten().map(|e| e.path()).filter(|d| d.join(MODEL).is_file());
    let mut all: Vec<Entry> = dirs
        .filter_map(|dir| {
            let d = load_draft(&dir).ok()?;
            Some(Entry { name: d.settings.name, credit: d.settings.credit, finished: d.start.is_some() && d.finish.is_some(), dir })
        })
        .collect();
    all.sort_by_key(|e| (e.name.to_lowercase(), e.dir.clone()));
    all
}

pub fn load_draft(dir: &Path) -> Result<Draft, String> {
    let bytes = read_limited(&dir.join(SETTINGS), settings::MAX_FILE_BYTES)?;
    Settings::parse_draft(std::str::from_utf8(&bytes).map_err(|_| "the settings are not UTF-8")?)
}

pub fn load_model(dir: &Path) -> Result<Model, String> {
    glb::parse(&read_limited(&dir.join(MODEL), MAX_FILE_BYTES)?)
}

pub fn save(dir: &Path, draft: &Draft) -> Result<(), String> {
    let text = draft.to_string();
    // Never replace a good file by one the game cannot read.
    Settings::parse_draft(&text)?;
    write(&dir.join(SETTINGS), text.as_bytes())
}

/// A model file before it becomes a track.
pub struct Import {
    bytes: Vec<u8>,
    pub model: Model,
    pub name: String,
    pub credit: Credit,
}

impl Import {
    pub fn read(file: &Path) -> Result<Import, String> {
        let bytes = read_limited(file, MAX_FILE_BYTES)?;
        let model = glb::parse(&bytes)?;
        let credit = Credit::of(&bytes);
        let stem = file.file_stem().map(|s| s.to_string_lossy().replace(['_', '-'], " ")).unwrap_or_default();
        let name = if credit.title.is_empty() { value_text(&stem, 60) } else { value_text(&credit.title, 60) };
        Ok(Import { bytes, model, name, credit })
    }

    /// Makes the track's folder below `root` and returns it.
    pub fn store(&self, root: &Path) -> Result<PathBuf, String> {
        let draft = author::first_settings(&self.model, &self.name, self.credit.line());
        create(root, &self.name, &self.bytes, &draft)
    }
}

fn create(root: &Path, name: &str, model: &[u8], draft: &Draft) -> Result<PathBuf, String> {
    let dir = free_folder(root, name)?;
    let done = write(&dir.join(MODEL), model).and_then(|()| save(&dir, draft));
    if done.is_err() {
        // Only the two files written here and the folder made here.
        [MODEL, SETTINGS].iter().for_each(|f| drop(std::fs::remove_file(dir.join(f))));
        let _ = std::fs::remove_dir(&dir);
    }
    done.map(|()| dir)
}

/// Deletes a track of the library: only a real folder directly below `root`, and in it only the files written here. A
/// folder with anything else in it stays, without the track.
pub fn delete(root: &Path, dir: &Path) -> Result<(), String> {
    let at = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    let kind = std::fs::symlink_metadata(dir).map_err(|e| at(dir, e))?.file_type();
    let inside = |p: &Path| p.canonicalize().map_err(|e| at(p, e));
    if kind.is_symlink() || !kind.is_dir() || inside(dir)?.parent() != Some(inside(root)?.as_path()) {
        return Err(format!("{}: not a track of the library", dir.display()));
    }
    // The model first: if it cannot go, nothing is lost.
    for name in [MODEL, SETTINGS, LEFTOVER] {
        let file = dir.join(name);
        match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(at(&file, e)),
            _ => {}
        }
    }
    let _ = std::fs::remove_dir(dir);
    Ok(())
}

/// Letters, digits and single dashes: safe as a folder on every system.
fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase).take(60) {
        match c {
            'a'..='z' | '0'..='9' => out.push(c),
            _ if !out.is_empty() && !out.ends_with('-') => out.push('-'),
            _ => {}
        }
    }
    let out = out.trim_end_matches('-');
    let device = |s: &str| ["con", "prn", "aux", "nul"].contains(&s) || (s.len() == 4 && (s.starts_with("com") || s.starts_with("lpt")));
    if out.is_empty() || device(out) { format!("track-{out}").trim_end_matches('-').into() } else { out.into() }
}

/// Makes a folder that was not there before.
fn free_folder(root: &Path, name: &str) -> Result<PathBuf, String> {
    std::fs::create_dir_all(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let base = slug(name);
    for n in 1..1000 {
        let dir = root.join(if n == 1 { base.clone() } else { format!("{base}-{n}") });
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("{}: {e}", dir.display())),
        }
    }
    Err(format!("too many tracks called {base}"))
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let new = path.with_extension("new");
    std::fs::write(&new, bytes).and_then(|()| std::fs::rename(&new, path)).map_err(|e| {
        let _ = std::fs::remove_file(&new);
        format!("{}: {e}", path.display())
    })
}

/// Name proposed for the shared file.
pub fn shared_name(name: &str) -> String {
    format!("{}.{EXTENSION}", slug(name))
}

/// Writes the track in `dir` as one file.
pub fn share(dir: &Path, to: &Path) -> Result<(), String> {
    load_draft(dir)?.complete()?;
    write(to, &pack(&read_limited(&dir.join(MODEL), MAX_SHARED_BYTES)?, &read_limited(&dir.join(SETTINGS), settings::MAX_FILE_BYTES)?)?)
}

fn pack(model: &[u8], text: &[u8]) -> Result<Vec<u8>, String> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, bytes) in [(SETTINGS, text), (MODEL, model)] {
        z.start_file(name, options).map_err(|e| e.to_string())?;
        z.write_all(bytes).map_err(|e| e.to_string())?;
    }
    Ok(z.finish().map_err(|e| e.to_string())?.into_inner())
}

/// A finished track without any container: what two computers compare and pass on.
pub struct Content {
    pub model: Vec<u8>,
    pub settings: Settings,
    /// The settings as this program writes them; the same on every computer, whatever the file looked like.
    pub text: String,
}

impl Content {
    fn new(model: Vec<u8>, settings: Settings) -> Content {
        Content { model, text: settings.to_string(), settings }
    }

    /// A shared file, a model with its settings next to it, or the folder of a track. The model is read in full.
    pub fn open(path: &Path) -> Result<Content, String> {
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION)) {
            return Content::unpack(&read_limited(path, MAX_SHARED_BYTES)?, MAX_SHARED_BYTES);
        }
        let model = if path.is_dir() { path.join(MODEL) } else { path.with_extension("glb") };
        let text = read_limited(&model.with_extension("track3d"), settings::MAX_FILE_BYTES)?;
        let settings = Settings::parse(std::str::from_utf8(&text).map_err(|_| "the settings are not UTF-8")?)?;
        let bytes = read_limited(&model, MAX_SHARED_BYTES)?;
        glb::parse(&bytes)?;
        Ok(Content::new(bytes, settings))
    }

    /// `most`: largest model taken, whatever its size when packed.
    pub fn unpack(bytes: &[u8], most: u64) -> Result<Content, String> {
        let (model, draft) = unpack(bytes, most)?;
        Ok(Content::new(model, draft.complete()?))
    }

    /// The one file it is shared as.
    pub fn pack(&self) -> Result<Vec<u8>, String> {
        pack(&self.model, self.text.as_bytes())
    }
}

/// Takes a shared file into the library and returns the track's folder.
pub fn receive(root: &Path, file: &Path) -> Result<PathBuf, String> {
    let (model, draft) = unpack(&read_limited(file, MAX_SHARED_BYTES)?, MAX_SHARED_BYTES)?;
    create(root, &draft.settings.name.clone(), &model, &draft)
}

fn unpack(bytes: &[u8], most: u64) -> Result<(Vec<u8>, Draft), String> {
    let mut z = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| "this is not a shared 3D track")?;
    if z.len() > MAX_ENTRIES {
        return Err(format!("{} files inside, at most {MAX_ENTRIES} are expected", z.len()));
    }
    let mut take = |name: &str, most: u64| {
        let f = z.by_name(name).map_err(|e| format!("{name}: {e}"))?;
        let mut out = Vec::new();
        // The size the file claims may be wrong: what comes out counts.
        f.take(most + 1).read_to_end(&mut out).map_err(|e| format!("{name}: {e}"))?;
        if out.len() as u64 > most { Err(format!("{name} is larger than {} MB", most >> 20)) } else { Ok(out) }
    };
    let text = take(SETTINGS, settings::MAX_FILE_BYTES)?;
    let settings = Settings::parse(std::str::from_utf8(&text).map_err(|_| "the settings are not UTF-8")?)?;
    let model = take(MODEL, most)?;
    glb::parse(&model)?;
    Ok((model, settings.into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{circuit, glb_write};

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tmf-tracks3d-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn names_become_safe_folders() {
        for (name, want) in
            [("South Garda!", "south-garda"), ("../../x", "x"), ("C:\\a", "c-a"), ("CON", "track-con"), ("com1", "track-com1"), ("Ä*?", "track"), ("", "track")]
        {
            assert_eq!(slug(name), want, "{name}");
        }
    }

    #[test]
    fn import_save_share_and_receive() {
        let root = folder("round");
        let (model, settings) = circuit::build();
        let file = root.join("my_ring.glb");
        std::fs::write(&file, glb_write::write(&model).unwrap()).unwrap();
        let tracks = root.join("tracks");
        let import = Import::read(&file).unwrap();
        assert_eq!(import.name, "my ring");
        let dir = import.store(&tracks).unwrap();
        assert_ne!(import.store(&tracks).unwrap(), dir, "a second import gets its own folder");
        assert!(!list(&tracks)[0].finished && share(&dir, &root.join("x.otm3d")).is_err());

        save(&dir, &settings.clone().into()).unwrap();
        let shared = root.join(shared_name(&settings.name));
        share(&dir, &shared).unwrap();
        let other = root.join("other");
        let got = receive(&other, &shared).unwrap();
        assert_eq!(load_draft(&got).unwrap().complete().unwrap(), settings);
        assert!(crate::Track::load(&list(&other)[0].file(), None).is_ok() && list(&other)[0].finished);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_tracks_of_the_library_are_deleted() {
        let root = folder("delete");
        let (tracks, outside) = (root.join("tracks"), root.join("outside"));
        let put = |d: &Path| {
            std::fs::create_dir_all(d).unwrap();
            [MODEL, SETTINGS, LEFTOVER].iter().for_each(|f| std::fs::write(d.join(f), "x").unwrap());
        };
        let all = [tracks.join("a"), tracks.join("b"), tracks.join("b/deeper"), outside.clone()];
        all.iter().for_each(|d| put(d));
        assert_eq!(Path::new(MODEL).with_extension("new"), Path::new(LEFTOVER));
        for wrong in [outside.clone(), tracks.join("../outside"), tracks.clone(), tracks.join("b/deeper"), tracks.join("none"), tracks.join("a").join(MODEL)] {
            assert!(delete(&tracks, &wrong).is_err(), "{}", wrong.display());
        }
        assert!(all.iter().all(|d| d.join(MODEL).is_file()));
        delete(&tracks, &tracks.join("a")).unwrap();
        assert!(!tracks.join("a").exists());
        delete(&tracks, &tracks.join("b")).unwrap();
        assert!(!tracks.join("b").join(MODEL).exists() && tracks.join("b/deeper").join(MODEL).is_file(), "what else lies there stays");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn content_is_the_same_in_every_container() {
        let root = folder("content");
        let (model, settings) = circuit::build();
        let dir = create(&root, "ring", &glb_write::write(&model).unwrap(), &settings.clone().into()).unwrap();
        // Comments and order of the lines are nobody's business.
        let text = dir.join(SETTINGS);
        std::fs::write(&text, format!("# mine\n{}", std::fs::read_to_string(&text).unwrap())).unwrap();
        let a = Content::open(&dir).unwrap();
        let file = root.join("ring.otm3d");
        std::fs::write(&file, a.pack().unwrap()).unwrap();
        for b in [Content::open(&file).unwrap(), Content::open(&dir.join(MODEL)).unwrap()] {
            assert_eq!((b.model == a.model, b.text.as_str()), (true, a.text.as_str()));
        }
        assert!(Content::unpack(&a.pack().unwrap(), 10).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn bad_shared_files_leave_nothing_behind() {
        let root = folder("bad");
        let (model, settings) = circuit::build();
        let (model, text) = (glb_write::write(&model).unwrap(), settings.to_string());
        let zip_of = |files: &[(&str, &[u8])]| {
            let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
            for (n, b) in files {
                z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
                z.write_all(b).unwrap();
            }
            z.finish().unwrap().into_inner()
        };
        assert!(unpack(&zip_of(&[(MODEL, &model), (SETTINGS, text.as_bytes()), ("../../evil.exe", b"x")]), u64::MAX >> 1).is_ok(), "other files are not even read");
        let zeros = vec![0u8; settings::MAX_FILE_BYTES as usize + 1];
        for bad in [
            b"no zip".to_vec(),
            zip_of(&[(SETTINGS, text.as_bytes())]),
            zip_of(&[(MODEL, &model)]),
            zip_of(&[(MODEL, b"glTF"), (SETTINGS, text.as_bytes())]),
            zip_of(&[(MODEL, &model), (SETTINGS, b"laps = 3")]),
            zip_of(&[(MODEL, &model), (SETTINGS, &zeros)]),
            zip_of(&(0..=MAX_ENTRIES).map(|_| ("x", &b""[..])).enumerate().map(|(i, (_, b))| (["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p", "q"][i], b)).collect::<Vec<_>>()),
        ] {
            let file = root.join("bad.otm3d");
            std::fs::write(&file, bad).unwrap();
            assert!(receive(&root.join("tracks"), &file).is_err());
        }
        assert!(!root.join("tracks").exists());
        assert!(unpack(&zip_of(&[(MODEL, &model), (SETTINGS, text.as_bytes())]), 100).unwrap_err().contains("larger"));
        std::fs::remove_dir_all(root).unwrap();
    }
}
