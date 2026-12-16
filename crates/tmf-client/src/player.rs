//! The player written into recorded replays, like the game fills it from the active profile:
//! login from the newest profile file name, skin/avatar/horn from the profile, nickname and trail
//! colour from the newest own replay. Files are only read; nothing of it is logged.

use std::path::{Path, PathBuf};
use tmf_replay::{Player, ReplayFile};

/// Own replays looked at for the nickname (newest first).
const REPLAYS_SCANNED: usize = 40;

pub fn current(packs: &Path, track: &Path) -> Player {
    let user_dirs = tmf_paths::user_dirs_for(Some(packs));
    let Some(profile) = newest_profile(&user_dirs) else { return Player::default() };
    let Some(login) = profile_login(&profile) else { return Player::default() };
    let body = std::fs::read(&profile)
        .ok()
        .and_then(|b| tmf_replay::gbx::Container::parse(&b).ok())
        .map(|c| c.body)
        .unwrap_or_default();
    let mut p = own_replay_player(&user_dirs, &login)
        .unwrap_or_else(|| Player { nickname: login.clone(), login: login.clone(), ..Player::default() });
    p.login = login;
    let folder = std::fs::read(track)
        .ok()
        .and_then(|b| tmf_mood::ident::ident_of_file(&b).ok())
        .and_then(|i| crate::skin::vehicle_folder(&i.environment));
    match folder {
        Some(f) => {
            let prefix = format!("skins\\vehicles\\{}\\", f.to_ascii_lowercase());
            if let Some(s) = profile_string(&body, &prefix, &[".zip"]) {
                p.skin = s;
            } else if !p.skin.to_ascii_lowercase().starts_with(&prefix) {
                p.skin.clear();
            }
        }
        None => p.skin.clear(),
    }
    if let Some(a) = profile_string(&body, "skins\\avatars\\", &[".dds", ".tga", ".png", ".jpg"]) {
        p.avatar = a;
    }
    if let Some(h) = profile_string(&body, "skins\\horns\\", &[".wav", ".ogg"]) {
        p.horn = h;
    }
    p
}

/// Login of the active profile (never shown or logged).
pub fn login(packs: &Path) -> Option<String> {
    newest_profile(&tmf_paths::user_dirs_for(Some(packs))).and_then(|p| profile_login(&p))
}

pub(crate) fn newest_profile(user_dirs: &[PathBuf]) -> Option<PathBuf> {
    user_dirs
        .iter()
        .filter_map(|d| std::fs::read_dir(tmf_paths::child_ci(d, "Profiles")).ok())
        .flatten()
        .flatten()
        .filter(|e| profile_login(&e.path()).is_some())
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .max_by_key(|(t, _)| *t)
        .map(|(_, p)| p)
}

/// `<login>.Profile.Gbx` -> login.
fn profile_login(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let cut = name.len().checked_sub(".profile.gbx".len())?;
    (cut > 0 && name.is_char_boundary(cut) && name[cut..].eq_ignore_ascii_case(".profile.gbx")).then(|| name[..cut].to_string())
}

/// First length-prefixed string in a profile body that starts with `prefix` and ends with one of
/// `exts` (both compared case-insensitively); returned as stored.
fn profile_string(body: &[u8], prefix: &str, exts: &[&str]) -> Option<String> {
    (0..body.len().saturating_sub(4)).find_map(|i| {
        let n = u32::from_le_bytes(body[i..i + 4].try_into().ok()?) as usize;
        let s = body.get(i + 4..i + 4 + n).filter(|_| (prefix.len()..256).contains(&n))?;
        let s = std::str::from_utf8(s).ok()?;
        let l = s.to_ascii_lowercase();
        (l.starts_with(prefix) && exts.iter().any(|e| l.ends_with(e))).then(|| s.to_string())
    })
}

/// Player of the newest replay recorded by `login` in the user folders.
fn own_replay_player(user_dirs: &[PathBuf], login: &str) -> Option<Player> {
    let mut files = Vec::new();
    for d in user_dirs {
        let root = tmf_paths::child_ci(&tmf_paths::child_ci(d, "Tracks"), "Replays");
        collect_replays(&root, 3, &mut files);
    }
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    files.iter().take(REPLAYS_SCANNED).find_map(|(_, path)| {
        let f = ReplayFile::read_path(path).ok()?;
        let info = f.info.as_ref().filter(|i| i.login.eq_ignore_ascii_case(login))?;
        Some(Player::from_replay(&f, info))
    })
}

fn collect_replays(dir: &Path, depth: u32, out: &mut Vec<(std::time::SystemTime, PathBuf)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let path = e.path();
        let Ok(meta) = e.metadata() else { continue };
        if meta.is_dir() {
            if depth > 0 {
                collect_replays(&path, depth - 1, out);
            }
        } else if path.to_string_lossy().to_ascii_lowercase().ends_with(".replay.gbx")
            && let Ok(t) = meta.modified()
        {
            out.push((t, path));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lp(s: &str) -> Vec<u8> {
        let mut v = (s.len() as u32).to_le_bytes().to_vec();
        v.extend_from_slice(s.as_bytes());
        v
    }

    #[test]
    fn profile_strings_and_login() {
        let mut body = vec![7, 0, 0];
        body.extend(lp("Skins\\Avatars\\Flags\\GER.dds"));
        body.extend([1, 2, 3, 4]);
        body.extend(lp("Skins\\Vehicles\\StadiumCar\\GER.zip"));
        body.extend(lp("Skins\\Horns\\hornC3.wav"));
        assert_eq!(profile_string(&body, "skins\\vehicles\\stadiumcar\\", &[".zip"]).as_deref(), Some("Skins\\Vehicles\\StadiumCar\\GER.zip"));
        assert_eq!(profile_string(&body, "skins\\avatars\\", &[".dds"]).as_deref(), Some("Skins\\Avatars\\Flags\\GER.dds"));
        assert_eq!(profile_string(&body, "skins\\horns\\", &[".wav"]).as_deref(), Some("Skins\\Horns\\hornC3.wav"));
        assert_eq!(profile_string(&body, "skins\\vehicles\\snowcar\\", &[".zip"]), None);
        assert_eq!(profile_login(Path::new("x/someone.Profile.Gbx")).as_deref(), Some("someone"));
        assert_eq!(profile_login(Path::new("x/.profile.gbx")), None);
        assert_eq!(profile_login(Path::new("x/someone.Replay.Gbx")), None);
    }
}
