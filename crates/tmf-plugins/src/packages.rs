//! The installed packages as the client's page lists them, and the one switch for all of them: `safe_mode` in
//! `plugins/profile.json`, which the launcher shares.

use crate::{HOST, Host, PERM_SHADER, PERM_UI, Plugin, Status, host, lock};
use serde_json::Value;
use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::Ordering;

#[derive(Clone, Debug, PartialEq)]
pub struct Package {
    pub id: String,
    pub name: String,
    pub version: String,
    pub on: bool,
    /// Why it does not run although it should.
    pub note: String,
    /// Its switch takes effect at the next start.
    pub restart: bool,
    /// Comes from the TM Horizon Hub.
    pub hub: bool,
    /// Changes the picture.
    pub shader: bool,
    /// It runs and has a page of its own in the menu.
    pub page: bool,
}

pub fn installed() -> Vec<Package> {
    let Some(h) = HOST.get() else { return Vec::new() };
    let of = |p: &&'static Plugin| {
        let wanted = || wanted(h, p);
        let status = p.status();
        let restart = matches!(status, Status::NeedsRestart(_));
        let (on, note) = match status {
            Status::On => (true, String::new()),
            Status::NeedsRestart(_) => (wanted(), String::new()),
            Status::Failed(w) => (false, w),
            Status::Off if h.safe.load(Ordering::Relaxed) => (wanted(), String::new()),
            Status::Off | Status::Paused => (false, String::new()),
        };
        Package {
            id: p.m.id.clone(),
            name: p.m.name.clone(),
            version: p.m.version.clone(),
            page: p.is_running() && p.has(PERM_UI),
            on,
            note,
            restart,
            hub: h.from_hub.contains(&p.m.id),
            shader: p.perms & PERM_SHADER != 0,
        }
    };
    lock(&h.plugins).iter().map(of).collect()
}

pub(crate) fn wanted(h: &Host, p: &Plugin) -> bool {
    lock(&h.profile).enabled(&p.m.id).unwrap_or(p.m.enabled_by_default)
}

/// Which of the installed ones the Hub gave, after what the launcher notes in `sources.json` (`installed`), else after
/// the ids of the Hub's last index. Without readable files none.
pub(crate) fn from_hub(plugins_dir: &Path) -> HashSet<String> {
    let read = |file: &str| std::fs::read(plugins_dir.join(file)).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).unwrap_or_default();
    let (sources, state) = (read("sources.json"), read("hub-state.json"));
    let noted = sources.get("installed").and_then(Value::as_object);
    let listed = state.get("ids").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
    let mut hub: HashSet<String> = listed.filter(|id| noted.is_none_or(|n| !n.contains_key(*id))).map(String::from).collect();
    hub.extend(noted.into_iter().flatten().filter(|(_, v)| v.get("from").and_then(Value::as_str) == Some("hub")).map(|(id, _)| id.clone()));
    hub
}

/// The switch for all packages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct All {
    pub on: bool,
    /// Off, but only from the next start: a loaded library stays.
    pub still_running: bool,
    /// This start is without any, whatever the switch says (`--safe-mode`).
    pub forced_off: bool,
}

pub fn all() -> All {
    let Some(h) = HOST.get() else { return All::default() };
    let on = !lock(&h.profile).safe_mode();
    All { on, still_running: !on && !h.safe.load(Ordering::Relaxed), forced_off: h.cfg.safe_mode }
}

/// Applied with the next frame; every package keeps its own switch.
pub fn set_all(on: bool) {
    if let Some(h) = HOST.get() {
        *lock(&h.all_wanted) = Some(on);
    }
}

/// Main thread, between frames.
pub(crate) fn apply_all() {
    let h = host();
    let Some(on) = lock(&h.all_wanted).take() else { return };
    crate::change_profile(|p| p.set_safe_mode(!on));
    if on && !h.cfg.safe_mode && h.safe.swap(false, Ordering::Relaxed) {
        let off: Vec<_> = lock(&h.plugins).iter().copied().filter(|p| p.status() == Status::Off && wanted(h, p)).collect();
        off.into_iter().for_each(crate::load);
        crate::set_info();
    }
    h.rows_dirty.store(true, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_note_of_the_launcher_goes_before_the_hubs_list() {
        let dir = std::env::temp_dir().join(format!("otmf-from-hub-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(from_hub(&dir).is_empty());
        std::fs::write(dir.join("hub-state.json"), r#"{"ids":["a","b"]}"#).unwrap();
        let sorted = || {
            let mut v: Vec<_> = from_hub(&dir).into_iter().collect();
            v.sort();
            v
        };
        assert_eq!(sorted(), ["a", "b"]);
        std::fs::write(dir.join("sources.json"), r#"{"installed":{"b":{"from":"zip","sha256":"0"},"c":{"from":"hub"},"d":{"from":"index"}}}"#).unwrap();
        assert_eq!(sorted(), ["a", "c"]);
        std::fs::write(dir.join("sources.json"), "broken").unwrap();
        assert_eq!(sorted(), ["a", "b"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
