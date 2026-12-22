//! Automatic updates of installed packages at launcher start (docs/PLUGIN-API.md 11.3), as the TM Horizon launcher
//! does for its mods (`apps/launcher/src/data/autoUpdates.ts`, `ui/ModUpdates.tsx`): once per start, a switch "Auto-update
//! mods" that is on by default, only mods that are switched on, never while the game runs. The install itself is the
//! manual "Update" path (`install::install_offer`).

use std::path::Path;

use serde_json::Value;
use tmf_update::Version;

use super::index::Offer;
use super::package::{self, Package};

/// `install.json` `updates`: `"self"` (our launcher updates) or `"tm-horizon"` (the TM Horizon launcher does).
pub fn updates_value(install_json: &Path) -> Option<String> {
    let bytes = package::read_capped(install_json, 1 << 20).ok()?;
    match serde_json::from_slice::<Value>(&bytes).ok()? {
        Value::Object(m) => m.get("updates").and_then(Value::as_str).map(str::to_string),
        _ => None,
    }
}

/// Why no automatic update runs at this start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Skip {
    /// Screenshot and automated runs.
    Offline,
    SwitchedOff,
    /// `install.json` names another updater, or there is none (build folders).
    NotOurs(Option<String>),
    GameRunning,
    NoSource,
    NothingOn,
}

/// Inputs of the decision whether to look for updates at all.
pub struct Gate<'a> {
    pub offline: bool,
    pub switch_on: bool,
    pub updates: Option<&'a str>,
    pub game_running: bool,
    pub sources: usize,
    pub enabled_packages: usize,
}

/// `Ok`: read the index sources once. Nothing is fetched otherwise, so a start without anything to update sends no
/// request.
pub fn gate(g: &Gate) -> Result<(), Skip> {
    if g.offline {
        return Err(Skip::Offline);
    }
    if !g.switch_on {
        return Err(Skip::SwitchedOff);
    }
    if g.updates != Some("self") {
        return Err(Skip::NotOurs(g.updates.map(str::to_string)));
    }
    if g.game_running {
        return Err(Skip::GameRunning);
    }
    if g.sources == 0 {
        return Err(Skip::NoSource);
    }
    if g.enabled_packages == 0 {
        return Err(Skip::NothingOn);
    }
    Ok(())
}

/// Index entries to install now: per installed package that is switched on and readable, the offer with its id if it
/// is newer and fits this OpenTMF (`min_host`). The index reader already dropped other platforms and ABIs.
pub fn due(packages: &[Package], offers: &[Offer], enabled: impl Fn(&Package) -> bool, host: &Version) -> Vec<Offer> {
    packages
        .iter()
        .filter(|p| enabled(p))
        .filter_map(|p| {
            let m = p.manifest.as_ref().ok()?;
            let have = Version::parse(&m.version)?;
            offers.iter().find(|o| o.id == m.id && o.version > have && o.needs_host(host).is_none()).cloned()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::install::tests::{Temp, manifest_json};

    fn gate_ok() -> Gate<'static> {
        Gate { offline: false, switch_on: true, updates: Some("self"), game_running: false, sources: 1, enabled_packages: 1 }
    }

    #[test]
    fn only_our_own_updater_with_the_game_closed() {
        assert_eq!(gate(&gate_ok()), Ok(()));
        assert_eq!(gate(&Gate { updates: Some("tm-horizon"), ..gate_ok() }), Err(Skip::NotOurs(Some("tm-horizon".into()))));
        assert_eq!(gate(&Gate { updates: None, ..gate_ok() }), Err(Skip::NotOurs(None)), "build folders have no install.json");
        assert_eq!(gate(&Gate { game_running: true, ..gate_ok() }), Err(Skip::GameRunning));
        assert_eq!(gate(&Gate { switch_on: false, ..gate_ok() }), Err(Skip::SwitchedOff));
        assert_eq!(gate(&Gate { offline: true, ..gate_ok() }), Err(Skip::Offline));
        assert_eq!(gate(&Gate { sources: 0, ..gate_ok() }), Err(Skip::NoSource));
        assert_eq!(gate(&Gate { enabled_packages: 0, ..gate_ok() }), Err(Skip::NothingOn), "no request without a package to update");
    }

    #[test]
    fn install_json_updates_field() {
        let t = Temp::new("autojson");
        let f = t.0.join("install.json");
        assert_eq!(updates_value(&f), None);
        std::fs::write(&f, r#"{"format":1,"updates":"tm-horizon"}"#).unwrap();
        assert_eq!(updates_value(&f).as_deref(), Some("tm-horizon"));
        std::fs::write(&f, r#"{"format":1,"updates":"self"}"#).unwrap();
        assert_eq!(updates_value(&f).as_deref(), Some("self"));
        std::fs::write(&f, "not json").unwrap();
        assert_eq!(updates_value(&f), None);
    }

    fn offer(id: &str, v: &str, min_host: Option<&str>) -> Offer {
        Offer {
            id: id.into(),
            name: id.into(),
            author: String::new(),
            kind: "script".into(),
            description: String::new(),
            version_text: v.into(),
            version: Version::parse(v).unwrap(),
            platform: "any".into(),
            url: String::new(),
            sha256: "0".repeat(64),
            changelog: String::new(),
            min_host: min_host.and_then(Version::parse),
            icon_link: String::new(),
            source: String::new(),
        }
    }

    #[test]
    fn newer_fitting_versions_of_packages_that_are_on() {
        let t = Temp::new("autodue");
        for (id, v) in [("newer", "1.0.0"), ("same", "1.0.0"), ("older", "2.0.0"), ("off", "1.0.0"), ("future", "1.0.0")] {
            let d = t.0.join(id);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("plugin.json"), manifest_json(id, v)).unwrap();
        }
        std::fs::create_dir_all(t.0.join("broken")).unwrap();
        std::fs::write(t.0.join("broken/plugin.json"), "{").unwrap();
        let packages = package::scan(&t.0);
        let offers = [
            offer("newer", "1.1.0", None),
            offer("same", "1.0.0", None),
            offer("older", "1.9.0", None),
            offer("off", "9.0.0", None),
            offer("future", "1.1.0", Some("99.0.0")),
            offer("broken", "1.0.0", None),
            offer("absent", "1.0.0", None),
        ];
        let host = Version::parse("0.4.0").unwrap();
        let ids: Vec<String> = due(&packages, &offers, |p| p.folder != "off", &host).into_iter().map(|o| o.id).collect();
        assert_eq!(ids, ["newer"]);
    }
}
