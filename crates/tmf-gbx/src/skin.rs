//! `CGameSkin` (e.g. `Stadium\GameSkin\DayTime.GameSkin.gbx`) and the remap folder of a mood.
//!
//! A skin lists short names with a class and a default file (`LightSun` → CPlugFileImg →
//! `Techno2\Media\Texture\Image\LightSunSunny.tga`). A decoration mood (`CGameCtnDecorationMood`
//! chunk 0x0303a001) names a remap folder; a file `<folder>\<name>.<ext>` of the right class there
//! replaces the default (Sunrise: `Stadium\Media\Moods\Sunrise\LightSun.tga`). The game redirects
//! the default file itself, so every node that references it (weathers, pack lightmap) sees the
//! replacement; [`Remap`] does the same for the loaders in this crate.

use std::collections::HashMap;

use tmf_pak::{Located, PackSet, classes::ids};

use crate::archive::{Value, open_verified};
use crate::{Error, Result};

/// One entry of a skin.
#[derive(Debug, Clone, PartialEq)]
pub struct SkinEntry {
    pub name: String,
    pub class_id: u32,
    /// Plain path of the default file (`None` for folder entries).
    pub default_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Skin {
    pub path: String,
    pub entries: Vec<SkinEntry>,
}

impl Skin {
    /// Loads a skin by its plain pack path.
    pub fn load(packs: &PackSet, path: &str) -> Result<Self> {
        let (_, a) = open_verified(packs, path)?;
        let plain = strip_pack(path);
        let root = a.root().ok_or_else(|| Error::Format(format!("{path}: no root")))?;
        let mut entries = Vec::new();
        for chunk in &root.chunks {
            let Some(list) = chunk.field("entries").and_then(Value::as_list) else {
                continue;
            };
            for e in list.iter().filter_map(Value::as_struct) {
                let get = |n: &str| crate::archive::find_field(e, n);
                let name = get("name").and_then(Value::as_str).unwrap_or_default().to_string();
                let class_id = get("class").and_then(Value::as_u32).unwrap_or(ids::CPLUG_FILE_IMG);
                let default_path = get("fid")
                    .and_then(Value::as_node)
                    .and_then(|n| n.index())
                    .and_then(|i| a.ref_path(plain, i));
                entries.push(SkinEntry {
                    name,
                    class_id,
                    default_path,
                });
            }
        }
        Ok(Self {
            path: path.to_string(),
            entries,
        })
    }

    pub fn entry(&self, name: &str, class_id: u32) -> Option<&SkinEntry> {
        self.entries
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(name) && e.class_id == class_id)
    }

    /// Replacements found in `remap_folder` (pack files first, then loose under `GameData`).
    pub fn remap(&self, packs: &PackSet, remap_folder: &str) -> Remap {
        let folder = remap_folder.trim_end_matches('\\');
        let files = folder_files(packs, folder);
        let mut map = HashMap::new();
        for e in &self.entries {
            let Some(default) = &e.default_path else {
                continue;
            };
            let hit = files.iter().find(|f| {
                f.stem.eq_ignore_ascii_case(&e.name)
                    && match f.class_id {
                        Some(c) => c == e.class_id || (e.class_id == ids::CPLUG_FILE_IMG && is_image_class(c)),
                        None => e.class_id == ids::CPLUG_FILE_IMG && is_image_name(&f.path),
                    }
            });
            if let Some(f) = hit {
                map.insert(default.to_ascii_lowercase(), (f.path.clone(), f.located.clone()));
            }
        }
        Remap { map }
    }
}

/// Default file → replacement, built by [`Skin::remap`]. Empty = no mood remap.
#[derive(Debug, Clone, Default)]
pub struct Remap {
    map: HashMap<String, (String, Located)>,
}

impl Remap {
    /// Replacement of a default file (plain path, case-insensitive).
    pub fn get(&self, default_path: &str) -> Option<(&str, &Located)> {
        self.map
            .get(&default_path.to_ascii_lowercase())
            .map(|(p, l)| (p.as_str(), l))
    }

    /// The replacement path, or `path` itself.
    pub fn apply<'a>(&'a self, path: &'a str) -> &'a str {
        self.get(path).map_or(path, |(p, _)| p)
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// `(default path in lower case, replacement path)`.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.map.iter().map(|(d, (p, _))| (d.as_str(), p.as_str()))
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

struct FolderFile {
    path: String,
    stem: String,
    class_id: Option<u32>,
    located: Located,
}

fn folder_files(packs: &PackSet, folder: &str) -> Vec<FolderFile> {
    let prefix = format!("{}\\", folder.to_ascii_lowercase());
    let mut out = Vec::new();
    for e in packs.list() {
        let lower = e.path.to_ascii_lowercase();
        let Some(name) = lower.strip_prefix(&prefix) else {
            continue;
        };
        if name.contains('\\') {
            continue;
        }
        let name = &e.path[prefix.len()..];
        out.push(FolderFile {
            path: e.path.to_string(),
            stem: name.split('.').next().unwrap_or_default().to_string(),
            class_id: Some(e.class_id),
            located: Located::Pak(e.file_ref),
        });
    }
    if let Some(dir) = packs.loose_dir(folder)
        && let Ok(rd) = std::fs::read_dir(&dir)
    {
        for d in rd.flatten() {
            let name = d.file_name().to_string_lossy().into_owned();
            if !d.path().is_file() {
                continue;
            }
            out.push(FolderFile {
                path: format!("{folder}\\{name}"),
                stem: name.split('.').next().unwrap_or_default().to_string(),
                class_id: gbx_class(&d.path()),
                located: Located::Loose(d.path()),
            });
        }
    }
    out
}

fn gbx_class(path: &std::path::Path) -> Option<u32> {
    use std::io::Read;
    let mut b = [0u8; 13];
    std::fs::File::open(path).ok()?.read_exact(&mut b).ok()?;
    (&b[..3] == b"GBX").then(|| u32::from_le_bytes([b[9], b[10], b[11], b[12]]))
}

fn is_image_class(c: u32) -> bool {
    // CPlugFileImg and its file subclasses (Tga, Dds, Jpg, Png, ...).
    matches!(c, 0x0902_5000 | 0x0902_3000 | 0x0902_4000 | 0x0904_1000 | 0x0904_2000 | 0x0905_a000)
}

fn is_image_name(path: &str) -> bool {
    let l = path.to_ascii_lowercase();
    [".tga", ".dds", ".png", ".jpg", ".bmp"].iter().any(|e| l.ends_with(e))
}

/// `Stadium:Foo\Bar` → `Foo\Bar`.
pub(crate) fn strip_pack(path: &str) -> &str {
    match path.split_once(':') {
        Some((p, rest)) if !p.contains('\\') => rest,
        _ => path,
    }
}

/// Finds a referenced file: first in the pack of the referencing file, then anywhere.
pub(crate) fn locate_near(packs: &PackSet, near: tmf_pak::FileRef, path: &str) -> Option<Located> {
    packs.packs()[near.pack]
        .find(path)
        .map(|index| {
            Located::Pak(tmf_pak::FileRef {
                pack: near.pack,
                index,
            })
        })
        .or_else(|| packs.locate(path))
}
