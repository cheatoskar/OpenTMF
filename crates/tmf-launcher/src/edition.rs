//! Which of the two programs the launcher starts: TrackMania Forever as it is, or the one with mods. Kept as `edition` in
//! `launcher.toml`; [`tmf_paths::edition`] follows it, so settings, profiles and records are those of the chosen program.
//!
//! For the pages: `LauncherState::edition` says which one is chosen, `LauncherState::set_edition` changes it.

use std::path::{Path, PathBuf};

use tmf_ui::settings::Settings;

pub use tmf_paths::Edition;

use crate::mods::ModsState;
use crate::strings::edition as S;
use crate::update::Prefs;

pub const BOTH: [Edition; 2] = [Edition::Original, Edition::Mods];

/// What the pages ask an edition.
pub trait Half {
    fn label(self) -> &'static str;
    fn has_mods(self) -> bool;
}

impl Half for Edition {
    fn label(self) -> &'static str {
        match self {
            Edition::Original => S::ORIGINAL(),
            Edition::Mods => S::MODS(),
        }
    }

    fn has_mods(self) -> bool {
        self == Edition::Mods
    }
}

pub fn word(e: Edition) -> &'static str {
    match e {
        Edition::Original => "original",
        Edition::Mods => "mods",
    }
}

pub fn from_word(w: &str) -> Option<Edition> {
    BOTH.into_iter().find(|e| word(*e) == w)
}

/// The program without the ending of the system.
pub fn program(e: Edition) -> &'static str {
    match e {
        Edition::Original => "tmf-client",
        Edition::Mods => "tmf-client-mods",
    }
}

/// Beside the launcher.
pub fn program_path(e: Edition) -> PathBuf {
    let name = format!("{}{}", program(e), std::env::consts::EXE_SUFFIX);
    std::env::current_exe().ok().and_then(|x| x.parent().map(|d| d.join(&name))).unwrap_or_else(|| PathBuf::from(name))
}

/// For whoever has not chosen yet: whoever played with mods up to 0.4 keeps them.
fn first(settings: Option<&Settings>, mods: &ModsState) -> Edition {
    let packages = !mods.profile.safe_mode() && mods.packages.iter().any(|p| mods.is_enabled(p));
    let switched_on = settings.is_some_and(|s| !s.addons.added.is_empty() || s.graphics.improved_look);
    if packages || switched_on { Edition::Mods } else { Edition::Original }
}

/// The choice in `launcher.toml`; made and written there at the first start.
fn chosen(prefs_file: &Path, settings: &Path, mods: &ModsState) -> Edition {
    let mut prefs = Prefs::load(prefs_file);
    if let Some(e) = prefs.edition {
        return e;
    }
    let e = first(settings.is_file().then(|| Settings::load(settings).ok()).flatten().as_ref(), mods);
    prefs.edition = Some(e);
    if let Err(e) = prefs.save(prefs_file) {
        eprintln!("{e}");
    }
    e
}

/// Before anything reads settings. Not in automated runs: they are the original's and write nothing.
pub fn begin() {
    if let Some(file) = crate::update::prefs_file() {
        activate(chosen(&file, &Settings::default_path(), &ModsState::new(false)));
    }
}

pub fn activate(e: Edition) {
    tmf_paths::set_edition(e);
    if e == Edition::Mods
        && let Err(e) = tmf_paths::take_over_data()
    {
        eprintln!("Settings and profiles not taken over: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_edition_has_its_program() {
        for e in [Edition::Original, Edition::Mods] {
            assert_eq!(from_word(word(e)), Some(e));
            let p = program_path(e);
            assert_eq!(p.file_stem().and_then(|s| s.to_str()), Some(program(e)));
            assert_eq!(p.parent(), std::env::current_exe().unwrap().parent());
        }
        assert_ne!(program(Edition::Original), program(Edition::Mods));
        assert_eq!(from_word("both"), None);
    }

    #[test]
    fn who_played_with_mods_keeps_them_and_all_others_get_the_original() {
        let dir = std::env::temp_dir().join(format!("tmf-launcher-edition-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (prefs, settings) = (dir.join("launcher.toml"), dir.join("settings.toml"));
        let none = ModsState::with_data(Some(dir.join("nothing")), false);
        let ask = || {
            let _ = std::fs::remove_file(&prefs);
            chosen(&prefs, &settings, &none)
        };
        assert_eq!(ask(), Edition::Original, "a new player");
        let mut s = Settings::default();
        s.save(&settings).unwrap();
        assert_eq!(ask(), Edition::Original, "up to 0.4 without mods");
        s.graphics.improved_look = true;
        s.save(&settings).unwrap();
        assert_eq!(ask(), Edition::Mods);
        s.graphics.improved_look = false;
        s.addons.set("kart", true);
        s.save(&settings).unwrap();
        assert_eq!(ask(), Edition::Mods);

        // Settled once, and what the player chose counts for ever.
        s.addons.set("kart", false);
        s.save(&settings).unwrap();
        assert_eq!(chosen(&prefs, &settings, &none), Edition::Mods);
        std::fs::write(&prefs, "mods_auto_update = false\nedition = \"original\"\n").unwrap();
        s.addons.set("kart", true);
        s.save(&settings).unwrap();
        assert_eq!(chosen(&prefs, &settings, &none), Edition::Original);
        assert!(std::fs::read_to_string(&prefs).unwrap().contains("mods_auto_update = false"));

        let plugin = dir.join("data").join("plugins").join("hello");
        std::fs::create_dir_all(&plugin).unwrap();
        std::fs::write(plugin.join("plugin.json"), r#"{"format":1,"id":"hello","name":"Hello","version":"1.0.0","enabled_by_default":false}"#).unwrap();
        let state = |on: bool| {
            std::fs::write(plugin.with_file_name("profile.json"), format!(r#"{{"format":1,"game":"opentmf","plugins":[{{"id":"hello","enabled":{on}}}]}}"#)).unwrap();
            first(None, &ModsState::with_data(Some(dir.join("data")), false))
        };
        assert_eq!((state(false), state(true)), (Edition::Original, Edition::Mods));
        let _ = std::fs::remove_dir_all(dir);
    }
}
