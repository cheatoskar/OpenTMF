//! Folders in `<data>/plugins` around one installed package (docs/PLUGIN-API.md 11.3), for the launcher, which puts them
//! there, and the game, which reads them. Names with a dot are skipped by both when they list packages.

use std::collections::BTreeMap;
use std::fs::{File, TryLockError};
use std::io;
use std::path::Path;

/// The version before the installed one.
pub fn previous_name(id: &str) -> String {
    format!(".previous-{id}")
}

/// A checked new version that waits because a running game may have the installed one loaded.
pub fn waiting_name(id: &str) -> String {
    format!("{WAITING}{id}")
}

const WAITING: &str = ".update-";

/// A path that may be a link: links are removed as links, never followed.
pub fn remove_path(p: &Path) -> io::Result<()> {
    match std::fs::symlink_metadata(p) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(m) if m.file_type().is_symlink() => std::fs::remove_dir(p).or_else(|_| std::fs::remove_file(p)),
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(p),
        Ok(_) => std::fs::remove_file(p),
    }
}

/// Makes the folder `from` the package `id` and keeps the installed one as the previous. After an error everything is as
/// it was.
pub fn swap_in(plugins: &Path, id: &str, from: &Path) -> io::Result<()> {
    let (dest, prev) = (plugins.join(id), plugins.join(previous_name(id)));
    remove_path(&prev)?;
    let had = std::fs::symlink_metadata(&dest).is_ok();
    if had {
        std::fs::rename(&dest, &prev)?;
    }
    std::fs::rename(from, &dest).inspect_err(|_| {
        if had {
            let _ = std::fs::rename(&prev, &dest);
        }
    })
}

/// Versions that wait, by package id.
pub fn waiting(plugins: &Path) -> BTreeMap<String, String> {
    let Ok(dir) = std::fs::read_dir(plugins) else { return BTreeMap::new() };
    dir.flatten()
        .filter_map(|e| {
            let id = e.file_name().to_str()?.strip_prefix(WAITING)?.to_string();
            let v: serde_json::Value = serde_json::from_slice(&std::fs::read(e.path().join("plugin.json")).ok()?).ok()?;
            (v["id"].as_str() == Some(id.as_str())).then_some(())?;
            Some((id, v["version"].as_str()?.to_string()))
        })
        .collect()
}

fn users(plugins: &Path) -> io::Result<File> {
    File::options().create(true).truncate(false).write(true).open(plugins.join(".in-use"))
}

/// Held by a running game, so that nobody swaps packages under it: Windows would let the folder of a loaded library move.
pub fn hold(plugins: &Path) -> Option<File> {
    let f = users(plugins).ok()?;
    f.try_lock_shared().ok()?;
    Some(f)
}

/// Installs what waits, before a game reads the packages or once none runs ([`hold`]). What cannot be swapped keeps waiting.
pub fn install_waiting(plugins: &Path) -> Vec<(String, io::Result<()>)> {
    let ids = waiting(plugins);
    if ids.is_empty() {
        return Vec::new();
    }
    let alone = users(plugins);
    if alone.as_ref().is_ok_and(|f| matches!(f.try_lock(), Err(TryLockError::WouldBlock))) {
        return Vec::new();
    }
    ids.into_keys().map(|id| (id.clone(), swap_in(plugins, &id, &plugins.join(waiting_name(&id))))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_waiting_version_is_swapped_in_and_the_old_one_kept() {
        let dir = std::env::temp_dir().join(format!("otmf-waiting-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let put = |folder: &str, id: &str, version: &str| {
            std::fs::create_dir_all(dir.join(folder)).unwrap();
            std::fs::write(dir.join(folder).join("plugin.json"), format!(r#"{{"id":"{id}","version":"{version}"}}"#)).unwrap();
        };
        let version = |folder: &str| std::fs::read_to_string(dir.join(folder).join("plugin.json")).map(|t| t.split('"').nth(7).unwrap_or("").to_string()).unwrap_or_default();
        put("a", "a", "1.0.0");
        put(".previous-a", "a", "0.9.0");
        put(".update-a", "a", "1.1.0");
        put(".update-b", "other", "2.0.0");
        assert_eq!(waiting(&dir).into_iter().collect::<Vec<_>>(), [("a".to_string(), "1.1.0".to_string())], "a folder for another id is none");
        let game = [hold(&dir).unwrap(), hold(&dir).unwrap()];
        assert!(install_waiting(&dir).is_empty() && version("a") == "1.0.0", "a game runs");
        drop(game);
        assert!(install_waiting(&dir).iter().all(|(id, r)| id == "a" && r.is_ok()));
        assert_eq!((version("a"), version(".previous-a"), waiting(&dir).len()), ("1.1.0".into(), "1.0.0".into(), 0));
        // The swap was cut off between its two steps.
        std::fs::rename(dir.join("a"), dir.join(".previous-a2")).unwrap();
        put(".update-a", "a", "1.2.0");
        assert!(install_waiting(&dir)[0].1.is_ok());
        assert_eq!(version("a"), "1.2.0");
        assert!(swap_in(&dir, "a", &dir.join("missing")).is_err());
        assert_eq!(version("a"), "1.2.0", "as before after an error");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
