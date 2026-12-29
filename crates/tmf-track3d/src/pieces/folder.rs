//! The folder with the models of the player (`tmf_paths::models_dir`): read on a thread of its own and looked at
//! again and again while somebody uses it, so that a file put there appears without a restart.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, SystemTime};

use super::*;

/// Files read at most; more are left out without a word, the bar could not show them either.
const MAX_FILES: usize = 400;
/// Folders within the folder.
const MAX_DEPTH: usize = 4;
const EVERY: Duration = Duration::from_millis(700);
pub const ICON_SIDE: u32 = 96;

pub struct Found {
    /// Name of the file without ending, with its folders.
    pub name: String,
    pub path: PathBuf,
    pub model: Result<Ready, Refusal>,
}

#[derive(Clone)]
pub struct Ready {
    /// Under the name asked for; `shape` may come from the same model under another one.
    pub file: Arc<ModelFile>,
    pub shape: Arc<Shape>,
    /// [`ICON_SIDE`] square, RGBA.
    pub icon: Arc<Vec<u8>>,
}

impl Ready {
    pub fn of(file: Arc<ModelFile>) -> Result<Ready, Refusal> {
        let shape = build::shape(&file)?;
        let icon = Arc::new(icon::draw(&shape, ICON_SIDE));
        Ok(Ready { file, shape, icon })
    }
}

pub enum News {
    /// New, or changed.
    Found(Box<Found>),
    Gone(PathBuf),
}

type Stamp = (u64, Option<SystemTime>);

fn list(dir: &Path, depth: usize, out: &mut Vec<(PathBuf, Stamp)>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        // Of the entry itself: links are not followed.
        let Ok(kind) = e.file_type() else { continue };
        let path = e.path();
        if kind.is_dir() && depth > 0 {
            list(&path, depth - 1, out);
        } else if kind.is_file()
            && path.extension().is_some_and(|x| x.eq_ignore_ascii_case("glb"))
            && let Ok(m) = e.metadata()
            && out.len() < MAX_FILES
        {
            out.push((path, (m.len(), m.modified().ok())));
        }
    }
}

fn read(dir: &Path, path: &Path, len: u64) -> Found {
    let name = path.strip_prefix(dir).unwrap_or(path).with_extension("").to_string_lossy().replace('\\', "/");
    let model = if len > MAX_MODEL_BYTES as u64 {
        Err(Refusal::with(TOO_LARGE_FILE, MAX_MODEL_BYTES >> 20))
    } else {
        let short = name.rsplit('/').next().unwrap_or(&name).to_string();
        // Without the path: it may name the user.
        let bytes = std::fs::read(path).map_err(|e| Refusal::with(NOT_READABLE, e.kind()));
        bytes.and_then(|b| ModelFile::new(&short, b)).and_then(|f| Ready::of(Arc::new(f)))
    };
    Found { name, path: path.to_path_buf(), model }
}

/// Copies a file of the player into the folder. A file that is there keeps its name; the new one gets a number.
pub fn take_in(dir: &Path, file: &Path) -> Result<(), Refusal> {
    let unreadable = |e: std::io::Error| Refusal::with(NOT_READABLE, e.kind());
    if !file.extension().is_some_and(|x| x.eq_ignore_ascii_case("glb")) || !file.is_file() {
        return Err(Refusal::new(NOT_GLB));
    }
    if std::fs::metadata(file).map_err(unreadable)?.len() > MAX_MODEL_BYTES as u64 {
        return Err(Refusal::with(TOO_LARGE_FILE, MAX_MODEL_BYTES >> 20));
    }
    let bytes = std::fs::read(file).map_err(unreadable)?;
    std::fs::create_dir_all(dir).map_err(unreadable)?;
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    for n in 1.. {
        let to = dir.join(if n == 1 { format!("{stem}.glb") } else { format!("{stem} ({n}).glb") });
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&to) {
            Ok(f) => return write_or_remove(&to, f, &bytes).map_err(unreadable),
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(unreadable(e)),
            Err(_) if std::fs::read(&to).is_ok_and(|b| b == bytes) => return Ok(()),
            Err(_) => {}
        }
    }
    unreachable!()
}

/// Leaves no half file of `path`, which `out` writes.
fn write_or_remove(path: &Path, mut out: impl std::io::Write, bytes: &[u8]) -> std::io::Result<()> {
    let done = out.write_all(bytes).and_then(|()| out.flush());
    drop(out);
    done.inspect_err(|_| _ = std::fs::remove_file(path))
}

/// What is known of a folder between two looks.
#[derive(Default)]
struct Looks {
    /// As last reported.
    known: HashMap<PathBuf, Stamp>,
    /// As seen the last time: a file is read when it stands still, not while it is still being copied.
    seen: HashMap<PathBuf, Stamp>,
}

impl Looks {
    /// `first`: files are taken as they are.
    fn look(&mut self, dir: &Path, first: bool, mut tell: impl FnMut(News) -> bool) -> bool {
        let mut files = Vec::new();
        list(dir, MAX_DEPTH, &mut files);
        files.sort();
        let gone: Vec<_> = self.known.keys().filter(|k| !files.iter().any(|(p, _)| p == *k)).cloned().collect();
        for p in gone {
            self.known.remove(&p);
            if !tell(News::Gone(p)) {
                return false;
            }
        }
        for (path, stamp) in &files {
            let still = first || self.seen.get(path) == Some(stamp);
            if still && self.known.get(path) != Some(stamp) {
                self.known.insert(path.clone(), *stamp);
                if !tell(News::Found(Box::new(read(dir, path, stamp.0)))) {
                    return false;
                }
            }
        }
        self.seen = files.into_iter().collect();
        true
    }
}

/// Ends its thread when dropped.
pub struct Watch {
    rx: mpsc::Receiver<News>,
    active: Arc<AtomicBool>,
}

impl Watch {
    /// Makes the folder if it is not there.
    pub fn start(dir: PathBuf) -> Watch {
        let (tx, rx) = mpsc::channel();
        let active = Arc::new(AtomicBool::new(true));
        let on = active.clone();
        let _ = std::thread::Builder::new().name("own-models".into()).spawn(move || {
            let _ = std::fs::create_dir_all(&dir);
            let (mut looks, mut first) = (Looks::default(), true);
            loop {
                // While nobody looks, only whether anybody still listens is of interest.
                let idle = !on.load(Ordering::Relaxed) && !first;
                if idle && Arc::strong_count(&on) == 1 || !idle && !looks.look(&dir, first, |n| tx.send(n).is_ok()) {
                    return;
                }
                first = false;
                std::thread::sleep(EVERY);
                if Arc::strong_count(&on) == 1 {
                    return;
                }
            }
        });
        Watch { rx, active }
    }

    /// Whether to look for changes.
    pub fn set_active(&self, on: bool) {
        self.active.store(on, Ordering::Relaxed);
    }

    pub fn news(&self) -> impl Iterator<Item = News> {
        self.rx.try_iter()
    }

    /// For tests and scripts.
    pub fn wait(&self, longest: Duration) -> Option<News> {
        self.rx.recv_timeout(longest).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pieces::tests::block;

    fn told(looks: &mut Looks, dir: &Path, first: bool) -> Vec<String> {
        let mut out = Vec::new();
        looks.look(dir, first, |n| {
            out.push(match n {
                News::Found(f) => format!("{} {}", f.name, f.model.map_or_else(|e| e.msgid.to_string(), |r| r.shape.triangles.to_string())),
                News::Gone(p) => format!("-{}", p.file_stem().unwrap().to_string_lossy()),
            });
            true
        });
        out
    }

    #[test]
    fn a_full_disk_leaves_no_half_model() {
        struct Full(std::fs::File);
        impl std::io::Write for Full {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                if self.0.metadata()?.len() > 0 { Err(std::io::ErrorKind::StorageFull.into()) } else { self.0.write(&b[..b.len() / 2]) }
            }
            fn flush(&mut self) -> std::io::Result<()> {
                self.0.flush()
            }
        }
        let path = std::env::temp_dir().join(format!("tmf-half-model-{}.glb", std::process::id()));
        assert!(write_or_remove(&path, Full(std::fs::File::create(&path).unwrap()), b"glTF").is_err());
        assert!(!path.exists());
        write_or_remove(&path, std::fs::File::create(&path).unwrap(), b"glTF").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"glTF");
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_dropped_file_never_replaces_another() {
        let root = std::env::temp_dir().join(format!("tmf-dropped-models-{}", std::process::id()));
        let (from, dir) = (root.join("from"), root.join("Models"));
        std::fs::create_dir_all(&from).unwrap();
        let file = |name: &str, bytes: &[u8]| {
            std::fs::write(from.join(name), bytes).unwrap();
            from.join(name)
        };
        let names = || {
            let mut all: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            all.sort();
            all
        };
        take_in(&dir, &file("Ramp.GLB", b"one")).unwrap();
        take_in(&dir, &from.join("Ramp.GLB")).unwrap();
        assert_eq!(names(), ["Ramp.glb"], "the same file twice");
        take_in(&dir, &file("Ramp.GLB", b"two")).unwrap();
        assert_eq!(names(), ["Ramp (2).glb", "Ramp.glb"]);
        assert_eq!(std::fs::read(dir.join("Ramp.glb")).unwrap(), b"one");
        assert_eq!(take_in(&dir, &file("car.obj", b"x")).unwrap_err().msgid, NOT_GLB);
        let big = std::fs::File::create(from.join("big.glb")).unwrap();
        big.set_len(MAX_MODEL_BYTES as u64 + 1).unwrap();
        drop(big);
        assert_eq!(take_in(&dir, &from.join("big.glb")).unwrap_err().msgid, TOO_LARGE_FILE);
        assert_eq!(names().len(), 2);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn files_come_change_and_go_without_a_restart() {
        let dir = std::env::temp_dir().join(format!("tmf-own-models-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Ramps")).unwrap();
        let write = |name: &str, bytes: &[u8]| std::fs::write(dir.join(name), bytes).unwrap();
        write("Ramps/steep.glb", &block("road", [0.0; 3], [4.0; 3]));
        write("broken.GLB", b"no model");
        write("readme.txt", b"text");
        let mut l = Looks::default();
        assert_eq!(told(&mut l, &dir, true), ["Ramps/steep 12", "broken Not readable: %1"]);
        assert!(told(&mut l, &dir, false).is_empty());
        write("new.glb", &block("road", [0.0; 3], [5.0; 3]));
        assert!(told(&mut l, &dir, false).is_empty(), "it may still be written");
        assert_eq!(told(&mut l, &dir, false), ["new 12"]);
        write("broken.GLB", &block("road", [0.0; 3], [6.0; 3]));
        told(&mut l, &dir, false);
        assert_eq!(told(&mut l, &dir, false).len() + l.known.len(), 4, "read again, nothing twice");
        std::fs::remove_file(dir.join("new.glb")).unwrap();
        assert_eq!(told(&mut l, &dir, false), ["-new"]);
        let big = std::fs::File::create(dir.join("big.glb")).unwrap();
        big.set_len(MAX_MODEL_BYTES as u64 + 1).unwrap();
        drop(big);
        told(&mut l, &dir, false);
        assert_eq!(told(&mut l, &dir, false).len() + l.known.len(), 4);

        let w = Watch::start(dir.clone());
        let mut names: Vec<_> = (0..3).filter_map(|_| w.wait(Duration::from_secs(20))).map(|n| if let News::Found(f) = n { f.name } else { String::new() }).collect();
        names.sort();
        assert_eq!(names, ["Ramps/steep", "big", "broken"]);
        drop(w);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
