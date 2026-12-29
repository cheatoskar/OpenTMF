//! The installed packages as the client's page lists them, and the one switch for all of them: `safe_mode` in
//! `plugins/profile.json`, which the launcher shares.

use crate::{HOST, Host, PERM_SHADER, PERM_UI, Plugin, Status, host, loader, lock, log_line};
use serde_json::Value;
use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime};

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
    /// A newer version that is used from the next start; empty without one.
    pub waiting: String,
    /// Has not run since the start: switching it on asks with its [`rights`] first, as the launcher does.
    pub ask: bool,
}

/// What a package may do: `permissions` and `network.hosts` of its `plugin.json`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rights {
    pub permissions: Vec<String>,
    pub hosts: Vec<String>,
    /// Program code, for which the rights are a promise only.
    pub native: bool,
}

pub fn rights(id: &str) -> Option<Rights> {
    let p = lock(&HOST.get()?.plugins).iter().copied().find(|p| p.m.id == id)?;
    Some(Rights { permissions: p.m.permissions.clone(), hosts: p.m.net_hosts.clone(), native: p.m.kind == "native" })
}

/// A package the player switched on in the menu around the client's page, where nothing can be asked.
pub fn take_ask() -> Option<String> {
    lock(&HOST.get()?.ask).take()
}

/// Packages that came since the last call.
pub fn take_new() -> Vec<String> {
    HOST.get().map(|h| std::mem::take(&mut *lock(&h.new))).unwrap_or_default()
}

/// Changes when something in the folder is added, replaced or removed.
pub(crate) fn stamp(dir: &Path) -> Option<SystemTime> {
    std::fs::metadata(dir).ok()?.modified().ok()
}

/// Takes over what the launcher changed while the game runs. A package that was not loaded yet follows its folder and
/// goes on when it was switched on in the launcher, which had shown the rights. A loaded one stays as it is until the next
/// start. Installs are renamed into place when they are complete and checked. Main thread, between frames; reads the
/// packages only after a change, and looks for one once a second or `now`.
pub fn look(now: bool) {
    let Some(h) = HOST.get() else { return };
    {
        let mut looked = lock(&h.looked);
        if !now && looked.0.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
            return;
        }
        let stamp = stamp(&h.plugins_dir);
        if std::mem::replace(&mut *looked, (Some(Instant::now()), stamp)).1 == stamp {
            return;
        }
    }
    lock(&h.profile).refresh(&h.plugins_dir.join("profile.json"));
    *lock(&h.from_hub) = from_hub(&h.plugins_dir);
    let mut waiting = tmf_update::packages::waiting(&h.plugins_dir);
    let found: Vec<loader::Manifest> = loader::scan(&h.plugins_dir).into_iter().flatten().collect();
    lock(&h.plugins).retain(|p| p.was_loaded() || found.contains(&p.m));
    let have: Vec<_> = lock(&h.plugins).clone();
    for m in found {
        match have.iter().find(|p| p.m.id == m.id) {
            Some(p) if p.m.version != m.version => _ = waiting.entry(m.id).or_insert(m.version),
            Some(_) => {}
            None => {
                log_line(crate::abi::LOG_INFO, &m.id, &format!("found while running: {} {}", m.name, m.version));
                lock(&h.new).push(m.id.clone());
                crate::add(m);
            }
        }
    }
    *lock(&h.waiting) = waiting;
    let mut plugins = lock(&h.plugins);
    plugins.sort_by(|a, b| a.m.id.cmp(&b.m.id));
    let chosen = |p: &&'static Plugin| p.status() == Status::Off && !p.was_loaded() && lock(&h.profile).enabled(&p.m.id) == Some(true);
    let on: Vec<_> = plugins.iter().copied().filter(chosen).collect();
    drop(plugins);
    if !h.safe.load(Ordering::Relaxed) {
        on.into_iter().for_each(crate::load);
    }
    h.rows_dirty.store(true, Ordering::Release);
}

/// Whether the folder has a package at all, for a game that started without any.
pub fn any_in(data_dir: &Path) -> bool {
    !loader::scan(&data_dir.join("plugins")).is_empty()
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
            hub: lock(&h.from_hub).contains(&p.m.id),
            shader: p.perms & PERM_SHADER != 0,
            waiting: lock(&h.waiting).get(&p.m.id).cloned().unwrap_or_default(),
            ask: !p.was_loaded(),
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

/// At least one package is switched on, also if it failed to load.
pub fn any_wanted() -> bool {
    HOST.get().is_some_and(|h| all().on && lock(&h.plugins).iter().any(|p| wanted(h, p)))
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
