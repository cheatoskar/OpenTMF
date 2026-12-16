//! Language selection as in the original: `Language=` of the install's `Nadeo.ini`, with the
//! translations in `GameData/Translations/<lang>/<lang>.mo`.

use std::path::Path;

/// Used when neither `TMF_LANG` nor the install names a language that has a translation folder
/// (e.g. on Android, where users copy only `Packs` and `GameData`).
pub const FALLBACK: &str = "en";

/// `TMF_LANG`, else the language of the install in `game_dir`, else [`FALLBACK`].
pub fn selected(game_dir: Option<&Path>) -> String {
    let forced = std::env::var("TMF_LANG").ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    forced.or_else(|| game_dir.and_then(from_install)).unwrap_or_else(|| FALLBACK.to_string())
}

/// `Language=` of `Nadeo.ini` (key matched case-insensitively), only if the install has that
/// translation folder. Returns the folder's spelling on disk.
pub fn from_install(game_dir: &Path) -> Option<String> {
    let ini = tmf_paths::resolve_ci(game_dir, "Nadeo.ini")?;
    let text = String::from_utf8_lossy(&std::fs::read(ini).ok()?).into_owned();
    let lang = ini_language(&text)?;
    let translations = tmf_paths::resolve_ci(game_dir, "GameData/Translations")?;
    std::fs::read_dir(translations)
        .ok()?
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .find(|n| n.eq_ignore_ascii_case(&lang))
}

fn ini_language(text: &str) -> Option<String> {
    text.lines()
        .filter_map(|l| l.split_once('='))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("Language"))
        .map(|(_, v)| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_language_key_case_insensitively() {
        assert_eq!(ini_language("[TmForever]\r\nVersion=2.11.26\r\nlanguage = fr\r\n").as_deref(), Some("fr"));
        assert_eq!(ini_language("Language=de").as_deref(), Some("de"));
        assert_eq!(ini_language("Language=\nOther=1"), None);
        assert_eq!(ini_language("[TmForever]\nUserSubDir=TrackMania"), None);
    }

    #[test]
    fn needs_the_translation_folder() {
        let root = std::env::temp_dir().join(format!("tmf-lang-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("GameData").join("Translations").join("de")).unwrap();
        std::fs::write(root.join("nadeo.ini"), "[TmForever]\nLanguage=DE\n").unwrap();
        assert_eq!(from_install(&root).as_deref(), Some("de"));
        std::fs::write(root.join("nadeo.ini"), "[TmForever]\nLanguage=es\n").unwrap();
        assert_eq!(from_install(&root), None);
        std::fs::remove_file(root.join("nadeo.ini")).unwrap();
        assert_eq!(from_install(&root), None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
