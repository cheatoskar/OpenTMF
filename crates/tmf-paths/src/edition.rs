//! The two programs made of this source, and what each of them keeps for itself.

use super::{OS, Os, shared_dir};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Edition {
    /// TrackMania Forever as it is. Keeps the folder OpenTMF always had.
    #[default]
    Original,
    /// With game modes, plugins and shader packs.
    Mods,
}

static MODS: AtomicBool = AtomicBool::new(false);

const MODS_DIR: &str = "mods";
/// Lies in the folder of the mods once everything was taken over.
const MARK: &str = "taken-over";

/// First thing in `main`: decides where [`super::data_dir`] is. The launcher switches with its setting.
pub fn set_edition(e: Edition) {
    MODS.store(e == Edition::Mods, Ordering::Release);
}

pub fn edition() -> Edition {
    if MODS.load(Ordering::Acquire) { Edition::Mods } else { Edition::Original }
}

pub fn data_dir_of(e: Edition) -> Option<PathBuf> {
    shared_dir().map(|base| below(base, e, OS))
}

/// The phone has one app, and what is driven in it stays where it is.
fn below(base: PathBuf, e: Edition, os: Os) -> PathBuf {
    if e == Edition::Mods && os != Os::Android { base.join(MODS_DIR) } else { base }
}

/// The mods' first start: settings, profiles and the records of campaigns from the folder of the original, which is only
/// read. Later calls do nothing; an interrupted one is taken up again and overwrites nothing. `true`: something was copied.
pub fn take_over_data() -> io::Result<bool> {
    let (Some(from), Some(to)) = (shared_dir(), data_dir_of(Edition::Mods)) else { return Ok(false) };
    if from == to { Ok(false) } else { take_over(&from, &to) }
}

fn take_over(from: &Path, to: &Path) -> io::Result<bool> {
    if to.join(MARK).exists() {
        return Ok(false);
    }
    std::fs::create_dir_all(to)?;
    let mut any = false;
    for name in ["settings.toml", "settings.0.5.toml", "keys-adopted", "original-options.txt", "party-seats.txt", "list-order.txt", "video.cfg", "stats.txt"] {
        any |= copy_file(&from.join(name), &to.join(name))?;
    }
    any |= copy_tree(&from.join("records").join("campaigns"), &to.join("records").join("campaigns"))?;
    let (profiles, own) = (from.join("profiles"), to.join("profiles"));
    any |= copy_file(&profiles.join("index.txt"), &own.join("index.txt"))?;
    for name in folders(&profiles)? {
        for file in ["profile.toml", "stats.txt"] {
            any |= copy_file(&profiles.join(&name).join(file), &own.join(&name).join(file))?;
        }
        let campaigns = |root: &Path| root.join(&name).join("records").join("campaigns");
        any |= copy_tree(&campaigns(&profiles), &campaigns(&own))?;
    }
    std::fs::write(to.join(MARK), b"")?;
    Ok(any)
}

/// Links are no folders here.
fn folders(dir: &Path) -> io::Result<Vec<std::ffi::OsString>> {
    match std::fs::read_dir(dir) {
        Ok(all) => Ok(all.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.file_name()).collect()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<bool> {
    let mut any = false;
    for name in folders(from)? {
        any |= copy_tree(&from.join(&name), &to.join(&name))?;
    }
    if from.is_dir() {
        for e in std::fs::read_dir(from)?.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_file())) {
            any |= copy_file(&e.path(), &to.join(e.file_name()))?;
        }
    }
    Ok(any)
}

fn copy_file(from: &Path, to: &Path) -> io::Result<bool> {
    if to.exists() || !from.is_file() {
        return Ok(false);
    }
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // Not `fs::copy`, which takes a write protection along.
    let mut name = to.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    let part = to.with_file_name(name);
    std::fs::write(&part, std::fs::read(from)?)?;
    std::fs::rename(&part, to)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_mods_of_a_computer_have_a_folder_of_their_own() {
        let base = PathBuf::from("/d");
        for os in [Os::Windows, Os::Mac, Os::Unix, Os::Android] {
            assert_eq!(below(base.clone(), Edition::Original, os), base);
        }
        assert_eq!(below(base.clone(), Edition::Mods, Os::Windows), base.join("mods"));
        assert_eq!(below(base.clone(), Edition::Mods, Os::Unix), base.join("mods"));
        assert_eq!(below(base.clone(), Edition::Mods, Os::Android), base);
    }

    fn all_files(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut v = Vec::new();
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            if e.path().is_dir() { v.extend(all_files(&e.path())) } else { v.push((e.path(), std::fs::read(e.path()).unwrap())) }
        }
        v.sort();
        v
    }

    #[test]
    fn the_first_start_copies_and_leaves_the_original_alone() {
        let root = std::env::temp_dir().join(format!("tmf-paths-edition-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (from, to) = (root.join("data"), root.join("own"));
        let put = |rel: &str, text: &str| {
            let p = from.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        put("settings.toml", "a = 1");
        put("records/track.rec", "original");
        put("records/campaigns/mine/x.rec", "campaign");
        put("profiles/index.txt", "active=default");
        put("profiles/second/profile.toml", "p");
        put("profiles/second/records/track.rec", "original");
        put("profiles/second/records/campaigns/mine/y.rec", "campaign");
        put("replays/Autosaves/run.Replay.Gbx", "run");
        put("player.key", "secret");
        put("plugins/a/plugin.json", "{}");
        let before = all_files(&from);

        assert!(take_over(&from, &to).unwrap());
        assert_eq!(all_files(&from), before);
        let have = |rel: &str| to.join(rel).exists();
        assert!(have("settings.toml") && have("profiles/index.txt") && have("profiles/second/profile.toml"));
        assert!(have("records/campaigns/mine/x.rec") && have("profiles/second/records/campaigns/mine/y.rec"));
        for not in ["records/track.rec", "profiles/second/records/track.rec", "replays", "player.key", "plugins"] {
            assert!(!have(not), "{not}");
        }

        std::fs::write(to.join("settings.toml"), "a = 2").unwrap();
        put("video.cfg", "later");
        assert!(!take_over(&from, &to).unwrap());
        assert!(!have("video.cfg"), "only once");
        std::fs::remove_file(to.join(MARK)).unwrap();
        assert!(take_over(&from, &to).unwrap(), "an interrupted copy goes on");
        assert_eq!(std::fs::read_to_string(to.join("settings.toml")).unwrap(), "a = 2");
        let _ = std::fs::remove_dir_all(&root);
    }
}
