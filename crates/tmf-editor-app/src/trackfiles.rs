//! Files a track refers to by a stored path (`Skins\...`, `ChallengeMusics\...`): where they are looked for and the reference
//! the track gets.

use std::path::{Path, PathBuf};

use tmf_editor::ids::FileRef;

/// Folder of the musics a track can carry, in the game data, the player's folder and our downloads.
const MUSICS: &str = "ChallengeMusics";

/// The game's data folder, the player's folder and our downloads.
pub fn roots(packs: Option<&Path>) -> Vec<PathBuf> {
    let game = packs.map(|p| tmf_paths::child_ci(&tmf_paths::game_dir_of(p), "GameData"));
    game.into_iter().chain(tmf_paths::user_dirs_for(packs)).chain(tmf_paths::downloads_dir()).collect()
}

/// Reference to `path` as the original writes it: no checksum, and as locator the address of the `<file>.loc` next to the
/// file (analysis of the original executable), from which other players load it.
pub fn file_ref(path: &str, roots: &[PathBuf]) -> FileRef {
    let url = tmf_media::files::locate(path, roots).and_then(|p| tmf_media::files::locator_of(&p));
    FileRef { version: 2, checksum: None, path: path.to_string(), locator: Some(url.unwrap_or_default()) }
}

/// Stored paths of every music offered in the editor, by name. The old `.mux` files are left out: nothing here plays them.
pub fn musics(stock: impl Iterator<Item = String>, roots: &[PathBuf]) -> Vec<String> {
    let files = roots.iter().filter_map(|r| std::fs::read_dir(tmf_paths::child_ci(r, MUSICS)).ok()).flatten().flatten();
    let own = files.filter(|e| e.path().is_file()).filter_map(|e| Some(format!("{MUSICS}\\{}", e.file_name().to_str()?)));
    let mut out: Vec<String> = Vec::new();
    for p in stock.chain(own) {
        let l = p.to_ascii_lowercase();
        if l.starts_with("challengemusics\\") && l.ends_with(".ogg") && !out.iter().any(|o| o.eq_ignore_ascii_case(&p)) {
            out.push(p);
        }
    }
    out.sort_by_key(|p| p.to_ascii_lowercase());
    out
}

/// Name of a stored path on a card: the file name without its extension.
pub fn title(path: &str) -> &str {
    let name = path.rsplit('\\').next().unwrap_or(path);
    name.rsplit_once('.').map_or(name, |(n, _)| n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn musics_come_from_all_folders_and_carry_their_address() {
        let base = std::env::temp_dir().join(format!("tmf-editor-musics-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (user, ours) = (base.join("user"), base.join("downloads"));
        for d in [&user, &ours] {
            std::fs::create_dir_all(d.join(MUSICS)).unwrap();
        }
        for f in ["b.ogg", "old.mux", "b.ogg.loc"] {
            std::fs::write(user.join(MUSICS).join(f), "http://example.org/b.ogg\r\n").unwrap();
        }
        std::fs::write(ours.join(MUSICS).join("B.OGG"), "x").unwrap();
        std::fs::write(ours.join(MUSICS).join("a.ogg"), "x").unwrap();
        let roots = vec![base.join("missing"), user, ours];
        let stock = ["ChallengeMusics\\Stock.ogg", "Skins\\Stadium\\Music\\Race\\x.ogg"].map(String::from);
        let list = musics(stock.into_iter(), &roots);
        assert_eq!(list, ["ChallengeMusics\\a.ogg", "ChallengeMusics\\b.ogg", "ChallengeMusics\\Stock.ogg"]);
        assert_eq!(file_ref(&list[1], &roots).locator.as_deref(), Some("http://example.org/b.ogg"));
        assert_eq!(file_ref(&list[2], &roots).locator.as_deref(), Some(""));
        assert_eq!(title(&list[2]), "Stock");
        let _ = std::fs::remove_dir_all(&base);
    }
}
