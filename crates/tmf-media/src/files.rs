//! Files a clip names (`FileRef` of image and sound blocks, e.g. `MediaTracker\Images\0_1.png`).
//!
//! The path is relative to one of the game's folders: the user folder (`Documents\TrackMania`, which holds
//! `MediaTracker\Images` and `MediaTracker\Sounds`, the files the original offers in the block's file field and
//! where it stores what it downloaded from a locator URL next to a `<file>.loc` holding that URL), then the
//! install folder and its `GameData` (the game's own clips: `GameData\MediaTracker\...`). The original fetches a
//! missing file from the locator URL; we only read what is on disk.

use std::path::{Path, PathBuf};

/// Folders a clip path is relative to, in search order.
pub fn roots(user_dirs: &[PathBuf], game_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut out = user_dirs.to_vec();
    if let Some(g) = game_dir {
        out.push(g.to_path_buf());
        out.push(tmf_paths::child_ci(g, "GameData"));
    }
    out
}

/// The file `path` (as stored in the clip, either separator, any case) below the first root that has it.
pub fn locate(path: &str, roots: &[PathBuf]) -> Option<PathBuf> {
    let rel = path.trim();
    if rel.is_empty() {
        return None;
    }
    roots.iter().find_map(|r| tmf_paths::resolve_ci(r, rel).filter(|p| p.is_file()))
}

/// The locator URL the original stored next to a downloaded file (`<file>.loc`), if any.
pub fn locator_of(file: &Path) -> Option<String> {
    let mut loc = file.as_os_str().to_owned();
    loc.push(".loc");
    let s = std::fs::read_to_string(PathBuf::from(loc)).ok()?;
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_files_case_insensitively_in_root_order() {
        let base = std::env::temp_dir().join(format!("tmf-media-files-{}", std::process::id()));
        let user = base.join("user");
        let game = base.join("game");
        std::fs::create_dir_all(user.join("MediaTracker").join("Images")).unwrap();
        std::fs::create_dir_all(game.join("GameData").join("MediaTracker").join("Images")).unwrap();
        std::fs::write(user.join("MediaTracker").join("Images").join("a.png"), b"u").unwrap();
        std::fs::write(user.join("MediaTracker").join("Images").join("a.png.loc"), b"http://x/a.png\r\n").unwrap();
        std::fs::write(game.join("GameData").join("MediaTracker").join("Images").join("a.png"), b"g").unwrap();
        std::fs::write(game.join("GameData").join("MediaTracker").join("Images").join("b.tga"), b"g").unwrap();
        let r = roots(std::slice::from_ref(&user), Some(&game));
        let a = locate("mediatracker\\IMAGES\\A.png", &r).expect("a");
        assert!(a.starts_with(&user));
        assert_eq!(locator_of(&a).as_deref(), Some("http://x/a.png"));
        let b = locate("MediaTracker/Images/b.tga", &r).expect("b");
        assert!(b.starts_with(&game));
        assert_eq!(locator_of(&b), None);
        assert_eq!(locate("MediaTracker\\Images", &r), None, "folders are not files");
        assert_eq!(locate("..\\x.png", &r), None);
        assert_eq!(locate("", &r), None);
        let _ = std::fs::remove_dir_all(&base);
    }
}
