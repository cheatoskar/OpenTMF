//! Locates the game's `Packs` folder (read-only game data) via `tmf-paths`.

use std::path::{Path, PathBuf};

/// `--packs`, then `TMF_PACKS`/`TMF_GAME_DIR`/`paths.toml`, then the platform's install locations.
pub fn find(explicit: Option<&Path>) -> Option<PathBuf> {
    tmf_paths::find_packs(explicit)
}

/// Pack name of an environment as the game files use it (TMO names for Desert and Snow).
pub fn pack_name(env: tmf_ui::Environment) -> &'static str {
    use tmf_ui::Environment as E;
    match env {
        E::Stadium => "Stadium",
        E::Desert => "Speed",
        E::Snow => "Alpine",
        E::Rally => "Rally",
        E::Island => "Island",
        E::Coast => "Coast",
        E::Bay => "Bay",
    }
}

/// Pack name of the environment a track file is made for (its header names it).
pub fn track_environment(path: &Path) -> Option<&'static str> {
    let bytes = std::fs::read(path).ok()?;
    environment_pack(&tmf_mood::ident::ident_of_file(&bytes).ok()?.environment)
}

/// Pack name of an environment as a track or a setting names it.
pub fn environment_pack(env: &str) -> Option<&'static str> {
    Some(match env.to_ascii_lowercase().as_str() {
        "stadium" => "Stadium",
        "speed" | "desert" => "Speed",
        "alpine" | "snow" => "Alpine",
        "rally" => "Rally",
        "island" => "Island",
        "coast" => "Coast",
        "bay" => "Bay",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_path_wins() {
        assert_eq!(find(Some(Path::new("X:/packs"))), Some(PathBuf::from("X:/packs")));
    }

    #[test]
    fn pack_names_use_the_old_environment_names() {
        assert_eq!(pack_name(tmf_ui::Environment::Desert), "Speed");
        assert_eq!(pack_name(tmf_ui::Environment::Snow), "Alpine");
        assert_eq!(pack_name(tmf_ui::Environment::Stadium), "Stadium");
    }
}
