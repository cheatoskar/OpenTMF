//! Mod pack of a track (`Skins\Stadium\Mod\<name>.zip`, chunk `0x03043019`) or the resource pack chosen instead, as a
//! layer over the texture source ([`tmf_tmx::textures`]).

use std::path::Path;
#[cfg(feature = "mods")]
use std::path::PathBuf;
use std::sync::Arc;

use tmf_render::TextureSource;
use tmf_tmx::textures::ModTextures;
#[cfg(feature = "mods")]
use tmf_tmx::ModPack;
use tmf_tmx::{Dirs, UreqHttp};

#[cfg(feature = "mods")]
use crate::resource_packs::{self, Answer, Choices};

/// Wraps `textures` with the track's mod pack, if it has one and it can be found or downloaded, or with the resource
/// pack chosen for its environment ([`crate::resource_packs`]). `TMF_MODPACK=0` switches the whole thing off
/// (including the download).
pub fn wrap(textures: Arc<dyn TextureSource>, track: &Path, packs: &Path, warnings: &mut Vec<String>) -> Arc<dyn TextureSource> {
    if std::env::var("TMF_MODPACK").is_ok_and(|v| v == "0") {
        return textures;
    }
    let Ok(bytes) = std::fs::read(track) else { return textures };
    let Some(dirs) = Dirs::system() else { return textures };
    let roots = tmf_paths::user_dirs_for(Some(packs));
    #[cfg(feature = "mods")]
    let chosen = crate::resource_packs::Choices::current().and_then(|c| chosen_pack(&c, &dirs, &roots, &bytes, warnings));
    #[cfg(feature = "mods")]
    if let Some(pack) = chosen {
        // The track's custom music is still wanted.
        warnings.extend(tmf_tmx::fetch_track_files(one_try(), &dirs, &roots, &bytes, false, FILES_WAIT));
        warnings.extend(tmf_tmx::prepare_music(&dirs, &roots, &bytes).notes);
        return match pack {
            Some(p) => Arc::new(ModTextures::new(textures, Arc::new(p), None)),
            None => textures,
        };
    }
    warnings.extend(tmf_tmx::fetch_track_files(one_try(), &dirs, &roots, &bytes, true, FILES_WAIT));
    let prepared = tmf_tmx::prepare(&dirs, &roots, &bytes);
    warnings.extend(prepared.notes);
    match prepared.mod_pack {
        Some(pack) => {
            println!("Mod pack: {} ({} files)", prepared.mod_pack_rel.unwrap_or_default(), pack.files.len());
            Arc::new(ModTextures::new(textures, Arc::new(pack), None))
        }
        None => textures,
    }
}

/// Longest time a track waits for the signs it names with an address.
const SIGNS_WAIT: std::time::Duration = std::time::Duration::from_secs(8);
/// The same for its mod pack and music, which are larger.
const FILES_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

/// While a track loads, a dead server is asked once.
fn one_try() -> tmf_tmx::http::Polite<UreqHttp> {
    let mut http = tmf_tmx::http::Polite::new(UreqHttp::default());
    http.attempts = 1;
    http
}

/// Downloads the sign pictures that are missing here and for which the track names an address. `TMF_MODPACK=0` switches
/// it off like the other downloads of a track.
pub fn fetch_signs(blocks: &[tmf_bink::skins::PlacedBlock], packs: &Path) -> Vec<String> {
    if std::env::var("TMF_MODPACK").is_ok_and(|v| v == "0") {
        return Vec::new();
    }
    let wanted = tmf_bink::map::missing_skins(blocks, packs);
    let Some(dirs) = Dirs::system().filter(|_| !wanted.is_empty()) else { return Vec::new() };
    tmf_tmx::fetch_skins(one_try(), &dirs, wanted, SIGNS_WAIT)
}

/// The answer of the resource packs for a track: `None` = the map's own mod, `Some(None)` = the game's textures.
#[cfg(feature = "mods")]
fn chosen_pack(choices: &Choices, dirs: &Dirs, roots: &[PathBuf], track: &[u8], warnings: &mut Vec<String>) -> Option<Option<ModPack>> {
    let ident = tmf_mood::ident::ident_of_file(track).ok()?;
    let map_mod = |b: &[u8]| tmf_tmx::mod_pack_ref(b).ok().flatten().is_some();
    let has_mod = map_mod(track) || tmf_mood::ident::challenge_from_replay(track).is_ok_and(|c| map_mod(&c));
    let (answer, note) = choices.answer(&ident.environment, &ident.decoration, has_mod);
    let note = if note.is_empty() { note } else { format!("; {note}") };
    let instead = if has_mod { " (instead of the map's)" } else { " (the map has none)" };
    match answer {
        Answer::MapsOwn => {
            println!("Resource pack: {}: map's own{note}", ident.environment);
            None
        }
        Answer::None => {
            println!("Resource pack: {}: none{instead}{note}", ident.environment);
            Some(None)
        }
        Answer::Pack(file) => {
            let pack = resource_packs::find(&resource_packs::roots(roots, dirs), &ident.environment, &file)
                .ok_or_else(|| "not found".to_string())
                .and_then(|zip| ModPack::from_zip_file(dirs, &zip).map_err(|e| e.to_string()));
            match pack {
                Ok(p) => {
                    println!("Resource pack: {}: {file}{instead}{note} ({} files)", ident.environment, p.files.len());
                    Some(Some(p))
                }
                Err(e) => {
                    warnings.push(format!("Resource pack {file}: {e}, map's own mod"));
                    None
                }
            }
        }
    }
}
