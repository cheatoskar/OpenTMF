//! Which blocks take a skin and which pictures they offer, derived from the game's own tracks: a block that
//! carries a non-null skin in a track of `GameData\Tracks` is skinnable, and the folder of the picture it uses
//! (`Skins\<environment or Any>\<category>`) is the folder it offers. A survey of the 495 tracks of the game and
//! 6860 tracks in total found exactly one folder per block name in all but a few blocks.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use tmf_editor::challenge::{BlockSkin, Challenge};

/// Path separator of the paths tracks store.
const SEP: char = '\u{5c}';

pub struct SkinRules {
    folders: HashMap<String, String>,
    roots: Vec<PathBuf>,
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.to_string_lossy().to_ascii_lowercase().ends_with(".challenge.gbx") {
            out.push(p);
        }
    }
}

impl SkinRules {
    /// Reads the tracks below `<install>/GameData/Tracks` (about a second). `roots`: where the pictures lie
    /// ([`crate::trackfiles::roots`]).
    pub fn scan(game_dir: &Path, roots: Vec<PathBuf>) -> SkinRules {
        let mut files = Vec::new();
        let data = game_dir.join("GameData");
        walk(&data.join("Tracks"), &mut files);
        let mut counts: HashMap<String, HashMap<String, usize>> = HashMap::new();
        for f in files {
            let Ok(bytes) = std::fs::read(&f) else { continue };
            let Ok(c) = tmf_editor::challenge::challenge_bytes(&bytes).and_then(|b| Challenge::parse(&b)) else { continue };
            for b in &c.blocks {
                let Some(p) = b.skin.as_ref().filter(|s| s.class_id != 0).and_then(|s| s.pack_desc.as_ref()) else { continue };
                if let Some((folder, _)) = p.path.rsplit_once(SEP) {
                    *counts.entry(b.name.clone()).or_default().entry(folder.to_string()).or_default() += 1;
                }
            }
        }
        let folders = counts.into_iter().filter_map(|(n, c)| Some((n, c.into_iter().max_by_key(|(f, k)| (*k, std::cmp::Reverse(f.clone())))?.0))).collect();
        SkinRules { folders, roots }
    }

    pub fn skinnable(&self, block: &str) -> bool {
        self.folders.contains_key(block)
    }

    pub fn len(&self) -> usize {
        self.folders.len()
    }

    pub fn is_empty(&self) -> bool {
        self.folders.is_empty()
    }

    /// Reference to the picture `path` with the address other players load it from.
    pub fn file_ref(&self, path: &str) -> tmf_editor::ids::FileRef {
        crate::trackfiles::file_ref(path, &self.roots)
    }

    /// Pictures a block offers: files of its folder in the game, the player's folder and our downloads, as the paths a track
    /// stores.
    pub fn choices(&self, block: &str) -> Vec<String> {
        let Some(folder) = self.folders.get(block) else { return Vec::new() };
        let mut out: Vec<String> = self
            .roots
            .iter()
            .filter_map(|r| std::fs::read_dir(tmf_paths::resolve_ci(r, folder)?).ok())
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| {
                let l = n.to_ascii_lowercase();
                l.ends_with(".zip") || l.ends_with(".bik") || l.ends_with(".png") || l.ends_with(".jpg")
            })
            .map(|n| format!("{folder}{SEP}{n}"))
            .collect();
        out.sort();
        out.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        out
    }
}

/// A new skin node for a block: the picture `file`, no parent picture.
pub fn new_skin(author: tmf_replay::gbx::Id, file: tmf_editor::ids::FileRef, ordinal: usize) -> BlockSkin {
    use tmf_editor::ids::FileRef;
    BlockSkin {
        author,
        author_plain: false,
        text: String::new(),
        pack_desc: Some(file),
        parent_pack_desc: Some(FileRef { version: 2, checksum: None, path: String::new(), locator: None }),
        chunk: 0x0305_9002,
        class_id: 0x0305_9000,
        shared: None,
        ordinal,
    }
}
