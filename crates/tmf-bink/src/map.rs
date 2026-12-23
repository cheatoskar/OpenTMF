//! Block skins of one map resolved to files: which render instance shows which skin, and what each skin is
//! (Bink video or picture). Runs on a loader thread; only reads.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

use tmf_scene::{InstanceSkin, RenderScene};

use crate::skins::{MapSkins, PlacedBlock, SkinFile, bind_skins, cell_size, instance_centers};
use crate::{is_bink_path, resolve_skin};

/// Blocks of a challenge or replay file (the embedded map) and its environment.
pub fn map_blocks(file: &[u8]) -> Result<(String, Vec<PlacedBlock>), String> {
    let bytes = tmf_editor::challenge::challenge_bytes(file).map_err(|e| e.to_string())?;
    let c = tmf_editor::Challenge::parse(&bytes).map_err(|e| e.to_string())?;
    let blocks = c
        .blocks
        .iter()
        .filter(|b| !b.is_free())
        .map(|b| {
            let file = b.skin.as_ref().and_then(|s| s.pack_desc.as_ref()).filter(|f| !f.path.is_empty());
            PlacedBlock {
                name: b.name.clone(),
                pos: b.pos,
                skin: file.map(|f| f.path.clone()),
                url: file.and_then(|f| f.locator.clone()).unwrap_or_default(),
            }
        })
        .collect();
    Ok((c.environment(), blocks))
}

/// `(path, address)` of every skin file the blocks name with an address and that is on no known folder.
pub fn missing_skins(blocks: &[PlacedBlock], packs: &Path) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for b in blocks.iter().filter(|b| !b.url.is_empty()) {
        let Some(path) = &b.skin else { continue };
        if !out.iter().any(|(p, _)| p.eq_ignore_ascii_case(path)) && resolve_skin(packs, path).is_none() {
            out.push((path.clone(), b.url.clone()));
        }
    }
    out
}

/// `names`: [`tmf_scene::Simulation::instance_block_names`] of `scene`; `packs`: the install's `Packs` folder.
pub fn map_skins(
    environment: &str,
    blocks: &[PlacedBlock],
    names: &[String],
    scene: &RenderScene,
    packs: &Path,
) -> MapSkins {
    let mut out = MapSkins::default();
    let Some(cell) = cell_size(environment) else {
        return out;
    };
    if names.len() != scene.instances.len() || !blocks.iter().any(|b| b.skin.is_some()) {
        return out;
    }
    let bound = bind_skins(names, &instance_centers(scene), blocks, cell);
    let mut ok: HashMap<String, bool> = HashMap::new();
    for b in bound {
        let Some(path) = blocks[b.block].skin.clone() else {
            continue;
        };
        let found = *ok.entry(path.clone()).or_insert_with(|| match skin_file(packs, &path) {
            Ok(f) => {
                out.files.insert(path.clone(), f);
                true
            }
            Err(e) => {
                out.missing.push((path.clone(), e));
                false
            }
        });
        if found {
            out.instances.push(InstanceSkin {
                instance: b.instance,
                path,
            });
        }
    }
    out
}

const IMAGE_EXT: [&str; 5] = [".dds", ".tga", ".png", ".jpg", ".jpeg"];

fn has_ext(name: &str, exts: &[&str]) -> bool {
    let l = name.to_ascii_lowercase();
    exts.iter().any(|e| l.ends_with(e))
}

fn skin_file(packs: &Path, path: &str) -> Result<SkinFile, String> {
    let file = resolve_skin(packs, path).ok_or("file not found")?;
    if is_bink_path(path) {
        return Ok(SkinFile::Video(file));
    }
    if has_ext(path, &IMAGE_EXT) {
        return std::fs::read(&file).map(SkinFile::Picture).map_err(|e| e.to_string());
    }
    if !has_ext(path, &[".zip"]) {
        return Err("neither video, picture nor zip".into());
    }
    let f = std::fs::File::open(&file).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
    let images: Vec<usize> = (0..zip.len())
        .filter(|&i| zip.by_index_raw(i).is_ok_and(|e| has_ext(e.name(), &IMAGE_EXT)))
        .collect();
    // Several pictures (Bay buildings: Windows1, Trans1, ...) replace bitmaps by name; not mapped yet.
    let [only] = images[..] else {
        return Err(format!("{} pictures in the zip (only one is supported)", images.len()));
    };
    let mut e = zip.by_index(only).map_err(|e| e.to_string())?;
    let mut bytes = Vec::with_capacity(e.size() as usize);
    e.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    Ok(SkinFile::Picture(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions() {
        assert!(has_ext("Image.DDS", &IMAGE_EXT));
        assert!(has_ext(r"Skins\Any\Advertisement\Advert4.zip", &[".zip"]));
        assert!(!has_ext("MusicLoop.wav", &IMAGE_EXT));
    }

    /// Real data: `cargo test -p tmf-bink --features map -- --ignored`, needs the game and the ForeverValidator scene
    /// numbers from the C12 test in `skins`; here only the file side.
    #[test]
    #[ignore]
    fn stock_skin_files() {
        let packs = tmf_paths::find_packs(None).expect("packs");
        assert!(matches!(
            skin_file(&packs, r"Skins\Any\Advertisement\SignUp.bik"),
            Ok(SkinFile::Video(_))
        ));
        let Ok(SkinFile::Picture(b)) = skin_file(&packs, r"Skins\Any\Advertisement\Advert4.zip") else {
            panic!("Advert4.zip")
        };
        assert!(b.starts_with(b"DDS "));
        assert!(skin_file(&packs, r"Skins\Bay\Buildings\Emerald.zip").is_err());
    }
}
