//! Resource packs (TMVS menu "Resource packs", modpack.cpp, plugin.cpp:8119): the game's environment mods on every
//! map, one choice per environment and, if wanted, per map mood, answered when a map loads.
//!
//! The choice comes from the settings of the running plugin with the `shader` permission that has any
//! `ResourcePacks.*` key: TMVS's own ini section `[ResourcePacks]` (config.cpp:2313-2335), one setting per key:
//! `ResourcePacks.ReplaceMapMod` (default 1), `ResourcePacks.<Environment>` ("" the map's own, "None", or a zip's file
//! name), `ResourcePacks.<Environment>.PerMood` (0/1) and `.Day`, `.Sunset`, `.Night`. No such plugin: maps keep
//! their own mods, as without this module.

use std::path::{Path, PathBuf};

use tmf_plugins::mods::ModFile;

pub const PREFIX: &str = "ResourcePacks.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    MapsOwn,
    /// The game's textures.
    None,
    /// File name of a zip in `Skins\<Environment>\Mod`.
    Pack(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Choice {
    all: String,
    /// Day, sunset, night.
    mood: [String; 3],
    per_mood: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choices {
    replace_map_mod: bool,
    by_environment: Vec<(String, Choice)>,
}

const MOOD_KEYS: [&str; 3] = ["Day", "Sunset", "Night"];

/// modpack.cpp:415 `moodOfDecoration`: index into [`MOOD_KEYS`].
fn mood_of_decoration(decoration: &str) -> Option<usize> {
    let d = decoration.to_ascii_lowercase();
    if d.contains("night") {
        Some(2)
    } else if d.contains("sunset") || d.contains("sunrise") {
        Some(1)
    } else if d.contains("day") {
        Some(0)
    } else {
        None
    }
}

impl Choices {
    /// The choice of the running plugins; `None` without one.
    pub fn current() -> Option<Choices> {
        Some(Choices::parse(&tmf_plugins::shader_plugin_settings(PREFIX)?))
    }

    /// `entries`: setting names without [`PREFIX`], and their values.
    pub fn parse(entries: &[(String, String)]) -> Choices {
        let on = |v: &str| v.trim().parse::<i64>().is_ok_and(|n| n != 0);
        let mut out = Choices { replace_map_mod: true, by_environment: Vec::new() };
        for (key, value) in entries {
            if key == "ReplaceMapMod" {
                out.replace_map_mod = on(value);
                continue;
            }
            let (env, what) = key.split_once('.').map_or((key.as_str(), None), |(e, w)| (e, Some(w)));
            let at = out.by_environment.iter().position(|(e, _)| same_environment(e, env)).unwrap_or_else(|| {
                out.by_environment.push((env.to_string(), Choice::default()));
                out.by_environment.len() - 1
            });
            let c = &mut out.by_environment[at].1;
            match what {
                None => c.all = value.clone(),
                Some("PerMood") => c.per_mood = on(value),
                Some(w) => {
                    if let Some(i) = MOOD_KEYS.iter().position(|m| *m == w) {
                        c.mood[i] = value.clone();
                    }
                }
            }
        }
        out
    }

    /// modpack.cpp:432 `choiceFor` and plugin.cpp:8119 `modPackAnswer`; the text says why, for the log.
    pub fn answer(&self, environment: &str, decoration: &str, map_has_mod: bool) -> (Answer, String) {
        let Some((_, c)) = self.by_environment.iter().find(|(e, _)| same_environment(e, environment)) else {
            return (Answer::MapsOwn, String::new());
        };
        let (choice, mut note) = if !c.per_mood {
            (&c.all, String::new())
        } else {
            match mood_of_decoration(decoration) {
                Some(m) => (&c.mood[m], format!("the {} choice", MOOD_KEYS[m].to_ascii_lowercase())),
                None => (&c.all, format!("map type not known (decoration \"{decoration}\"): using the All moods choice")),
            }
        };
        if choice.is_empty() {
            return (Answer::MapsOwn, note);
        }
        if map_has_mod && !self.replace_map_mod {
            if !note.is_empty() {
                note.push_str(", ");
            }
            note.push_str("kept: \"Also replace a map's own mod\" is off");
            return (Answer::MapsOwn, note);
        }
        (if choice == "None" { Answer::None } else { Answer::Pack(choice.clone()) }, note)
    }
}

fn same_environment(a: &str, b: &str) -> bool {
    folder(a).eq_ignore_ascii_case(folder(b))
}

/// Folder below `Skins` of an environment name (the game's: `Speed` for Desert, `Alpine` for Snow).
fn folder(environment: &str) -> &str {
    crate::packs::environment_pack(environment).unwrap_or(environment)
}

/// Where resource packs are looked for: the user folders of the game, then our downloads.
pub fn roots(user_dirs: &[PathBuf], dirs: &tmf_tmx::Dirs) -> Vec<PathBuf> {
    user_dirs.iter().cloned().chain([dirs.downloads_root()]).collect()
}

/// Every zip [`find`] can return below `roots` (`get_mod_packs`), in the order of TMVS's `scan` (modpack.cpp:276).
pub fn list(roots: &[PathBuf]) -> Vec<ModFile> {
    let mut out: Vec<ModFile> = Vec::new();
    for environment in ["Stadium", "Alpine", "Bay", "Coast", "Island", "Rally", "Speed"] {
        let start = out.len();
        for r in roots {
            let Some(dir) = tmf_paths::resolve_ci(r, &format!("Skins\\{environment}\\Mod")) else { continue };
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let (name, path) = (e.file_name(), e.path());
                // The ABI carries UTF-8 only.
                let (Some(file), Some(path)) = (name.to_str(), path.to_str()) else { continue };
                if is_bare_zip(file) && e.path().is_file() && !out[start..].iter().any(|m| m.file.eq_ignore_ascii_case(file)) {
                    out.push(ModFile { environment, file: file.to_string(), path: path.to_string() });
                }
            }
        }
        out[start..].sort_by_key(|m| m.file[..m.file.len() - 4].to_ascii_lowercase());
    }
    out
}

fn is_bare_zip(file: &str) -> bool {
    file.len() <= 255
        && !file.contains(['/', '\\', ':'])
        && !file.contains(char::is_control)
        && Path::new(file).extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"))
}

/// The zip `file` in `Skins\<Environment>\Mod` below one of `roots`; `file` must be a bare zip name of that folder.
pub fn find(roots: &[PathBuf], environment: &str, file: &str) -> Option<PathBuf> {
    let env = crate::packs::environment_pack(environment)?;
    if !is_bare_zip(file) {
        return None;
    }
    roots.iter().find_map(|r| tmf_paths::resolve_ci(r, &format!("Skins\\{env}\\Mod\\{file}"))).filter(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choices(v: &[(&str, &str)]) -> Choices {
        Choices::parse(&v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>())
    }

    #[test]
    fn one_choice_per_environment_and_the_switch_for_own_mods() {
        let c = choices(&[("Stadium", "DarkBlue.zip"), ("Speed", "None")]);
        assert_eq!(c.answer("Stadium", "Day", false).0, Answer::Pack("DarkBlue.zip".into()));
        assert_eq!(c.answer("Stadium", "Day", true).0, Answer::Pack("DarkBlue.zip".into()), "ReplaceMapMod is on by default");
        assert_eq!(c.answer("Desert", "Day", false).0, Answer::None);
        assert_eq!(c.answer("Bay", "Day", true).0, Answer::MapsOwn);
        let c = choices(&[("ReplaceMapMod", "0"), ("Stadium", "DarkBlue.zip"), ("Speed", "None")]);
        assert_eq!(c.answer("Stadium", "Day", false).0, Answer::Pack("DarkBlue.zip".into()));
        let (a, note) = c.answer("Stadium", "Day", true);
        assert_eq!(a, Answer::MapsOwn);
        assert!(note.contains("is off"));
        assert_eq!(c.answer("Speed", "Day", true).0, Answer::MapsOwn, "also for None");
    }

    #[test]
    fn per_mood_choices_follow_the_decoration() {
        let c = choices(&[
            ("Stadium", "all.zip"),
            ("Stadium.PerMood", "1"),
            ("Stadium.Day", "d.zip"),
            ("Stadium.Sunset", "s.zip"),
            ("Stadium.Night", ""),
        ]);
        let pick = |d: &str| c.answer("Stadium", d, false).0;
        assert_eq!(pick("Day"), Answer::Pack("d.zip".into()));
        assert_eq!(pick("Sunrise"), Answer::Pack("s.zip".into()));
        assert_eq!(pick("AlpineSunset"), Answer::Pack("s.zip".into()));
        assert_eq!(pick("Night"), Answer::MapsOwn);
        assert_eq!(pick("Unknown"), Answer::Pack("all.zip".into()));
        let off = choices(&[("Stadium", "all.zip"), ("Stadium.PerMood", "0"), ("Stadium.Day", "d.zip")]);
        assert_eq!(off.answer("Stadium", "Day", false).0, Answer::Pack("all.zip".into()));
    }

    #[test]
    fn only_bare_zip_names_below_the_mod_folder_are_found() {
        let root = std::env::temp_dir().join(format!("tmf-respacks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("Skins/Speed/Mod");
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["Skins/Speed/Mod/A.zip", "Skins/Speed/Mod/A.txt", "Skins/x.zip", "x.zip"] {
            std::fs::write(root.join(f), b"PK").unwrap();
        }
        let roots = [root.join("missing"), root.clone()];
        assert!(find(&roots, "Desert", "a.ZIP").is_some());
        for bad in ["A.txt", "..\\x.zip", "../../x.zip", "..\\..\\..\\x.zip", "C:\\x.zip", "C:x.zip", "", ".zip", "missing.zip"] {
            assert!(find(&roots, "Speed", bad).is_none(), "{bad}");
        }
        assert!(find(&roots, "..", "x.zip").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_list_is_what_find_takes() {
        let root = std::env::temp_dir().join(format!("tmf-modlist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (user, own) = (root.join("user"), root.join("own"));
        for f in ["user/Skins/Stadium/Mod/b.zip", "user/Skins/Stadium/Mod/A.ZIP", "user/Skins/Stadium/Mod/no.txt", "user/Skins/Stadium/x.zip",
            "own/Skins/Stadium/Mod/B.zip", "own/Skins/Stadium/Mod/c.zip", "own/Skins/Bay/Mod/\u{fc}.zip", "own/Skins/Vehicles/Mod/car.zip"]
        {
            std::fs::create_dir_all(root.join(f).parent().unwrap()).unwrap();
            std::fs::write(root.join(f), b"PK").unwrap();
        }
        std::fs::create_dir_all(user.join("Skins/Stadium/Mod/folder.zip")).unwrap();
        let roots = [user, root.join("missing"), own];
        let got = list(&roots);
        let names: Vec<_> = got.iter().map(|m| (m.environment, m.file.as_str())).collect();
        assert_eq!(names, [("Stadium", "A.ZIP"), ("Stadium", "b.zip"), ("Stadium", "c.zip"), ("Bay", "\u{fc}.zip")]);
        for m in &got {
            let taken = find(&roots, m.environment, &m.file).unwrap();
            assert_eq!(std::fs::canonicalize(taken).unwrap(), std::fs::canonicalize(&m.path).unwrap(), "{}", m.file);
        }
        assert!(list(&[]).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
