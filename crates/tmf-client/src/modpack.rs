//! Mod pack of a track (`Skins\Stadium\Mod\<name>.zip`, chunk `0x03043019`) as a layer over the texture source.
//!
//! Layout of the zips (checked on 88 tracks and 15 mods): `Image/<Name>.dds` replaces the
//! game's `Stadium\Media\Texture\Image\<Name>.dds` by file name, `Moods/<Mood>/<file>` the files of that mood
//! (sky, ambient and reflection images, cloud colours), root files (`Icon.dds`, `DirtMarks.dds`, `DirtSmoke.dds`).
//! Which of the root files the original applies is not verified here; only `Image/` and `Moods/` are used.
//!

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tmf_render::{TextureError, TextureImage, TextureSource};
use tmf_tmx::{Dirs, ModPack, UreqHttp};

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
    let http = tmf_tmx::http::Polite::new(UreqHttp::default());
    let roots = tmf_paths::user_dirs_for(Some(packs));
    let chosen = crate::resource_packs::Choices::current().and_then(|c| chosen_pack(&c, &dirs, &roots, &bytes, warnings));
    if let Some(pack) = chosen {
        // The track's custom music is still wanted.
        warnings.extend(tmf_tmx::prepare_music(&http, &dirs, &roots, &bytes, true).notes);
        return match pack {
            Some(p) => Arc::new(ModTextures::new(textures, Arc::new(p), None)),
            None => textures,
        };
    }
    let prepared = tmf_tmx::prepare(&http, &dirs, &roots, &bytes, true);
    warnings.extend(prepared.notes);
    match prepared.mod_pack {
        Some(pack) => {
            println!("Mod pack: {} ({} files)", prepared.mod_pack_rel.unwrap_or_default(), pack.files.len());
            Arc::new(ModTextures::new(textures, Arc::new(pack), None))
        }
        None => textures,
    }
}

/// The answer of the resource packs for a track: `None` = the map's own mod, `Some(None)` = the game's textures.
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

pub struct ModTextures {
    inner: Arc<dyn TextureSource>,
    pack: Arc<ModPack>,
    /// `Sunrise`, `Day`, `Sunset`, `Night` once the source was asked for a mood.
    mood: Option<String>,
    decoded: Mutex<HashMap<String, Option<TextureImage>>>,
}

fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

impl ModTextures {
    pub fn new(inner: Arc<dyn TextureSource>, pack: Arc<ModPack>, mood: Option<String>) -> Self {
        ModTextures { inner, pack, mood, decoded: Mutex::new(HashMap::new()) }
    }

    /// File of the pack that replaces the game file `path`: the current mood's folder first, then `Image/`.
    /// Textures are asked for as `<Name>.Texture.Gbx` while the pack holds the bitmap `<Name>.dds`; the bitmap
    /// name is taken to equal the texture name (true for the Stadium textures checked, not verified for all).
    fn replacement(&self, path: &str) -> Option<std::path::PathBuf> {
        let name = file_name(path);
        let lower = name.to_ascii_lowercase();
        let name = match lower.strip_suffix(".texture.gbx") {
            Some(_) => format!("{}.dds", &name[..name.len() - ".texture.gbx".len()]),
            None => name.to_string(),
        };
        if let Some(m) = &self.mood
            && let Some(f) = self.pack.file(&format!("Moods/{m}/{name}"))
        {
            return Some(f);
        }
        self.pack.file(&format!("Image/{name}"))
    }
}

fn decode(file: &Path) -> Option<TextureImage> {
    let bytes = std::fs::read(file).ok()?;
    let img = tmf_gbx::image::decode_image(&bytes).ok()?;
    Some(tmf_render::pak::convert(img))
}

impl TextureSource for ModTextures {
    fn load(&self, path: &str) -> Result<TextureImage, TextureError> {
        if let Some(file) = self.replacement(path) {
            let mut cache = self.decoded.lock().unwrap_or_else(|e| e.into_inner());
            let hit = cache.entry(file.to_string_lossy().to_ascii_lowercase()).or_insert_with(|| decode(&file));
            if let Some(img) = hit {
                if std::env::var_os("TMF_MODPACK_LOG").is_some() {
                    eprintln!("Mod-Pack: {path} -> {}", file.display());
                }
                return Ok(img.clone());
            }
        }
        self.inner.load(path)
    }

    fn describe_material(&self, source_path: &str) -> Option<tmf_render::MaterialDesc> {
        self.inner.describe_material(source_path)
    }

    fn for_mood(&self, mood: &tmf_mood::MoodParams) -> Option<Arc<dyn TextureSource>> {
        let inner = self.inner.for_mood(mood)?;
        Some(Arc::new(ModTextures::new(inner, self.pack.clone(), Some(format!("{:?}", mood.mood)))))
    }

    fn headlight(&self, environment: &str) -> Option<tmf_render::Headlight> {
        self.inner.headlight(environment)
    }

    fn car_lamps(&self, environment: &str) -> Vec<tmf_render::CarLamp> {
        self.inner.car_lamps(environment)
    }

    fn prelight(&self, environment: &str) -> Option<[f32; 2]> {
        self.inner.prelight(environment)
    }

    fn linked_model(&self, solid_path: &str, block_name: &str) -> Option<Arc<tmf_render::linked::LinkedModel>> {
        self.inner.linked_model(solid_path, block_name)
    }

    fn solid_lights(&self, solid_path: &str) -> Option<Arc<tmf_render::blocklight::SolidLights>> {
        self.inner.solid_lights(solid_path)
    }

    fn video(&self, path: &str) -> Option<Vec<u8>> {
        self.inner.video(path)
    }

    fn clouds(&self, environment: &str) -> Option<tmf_render::clouds::CloudData> {
        self.inner.clouds(environment)
    }

    fn tween_tracks(&self, material_path: &str) -> Vec<tmf_render::TweenTrack> {
        self.inner.tween_tracks(material_path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Inner;
    impl TextureSource for Inner {
        fn load(&self, p: &str) -> Result<TextureImage, TextureError> {
            Err(TextureError::NoImage(p.into()))
        }
        fn tween_tracks(&self, _: &str) -> Vec<tmf_render::TweenTrack> {
            vec![tmf_render::TweenTrack { period_s: 1.0, phase: 0.0, key_times: vec![0.0, 1.0], frames: vec![0, 1] }]
        }
    }

    fn pack_with(files: &[(&str, &[u8])]) -> Arc<ModPack> {
        let dir = std::env::temp_dir().join(format!("tmf-modtex-{}-{}", std::process::id(), files.len()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut names = Vec::new();
        for (n, d) in files {
            let p = dir.join(n);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, d).unwrap();
            names.push(n.to_string());
        }
        Arc::new(ModPack { dir, files: names })
    }

    #[test]
    fn wrapper_forwards_flag_tracks() {
        let m = ModTextures::new(Arc::new(Inner), pack_with(&[]), None);
        assert_eq!(m.tween_tracks("WarpFlagA").len(), 1, "a mod layer must keep the flag animation");
    }

    #[test]
    fn replacement_prefers_the_mood_folder_and_matches_names_case_insensitively() {
        let pack = pack_with(&[("Image/StadiumRoadD.dds", b"a"), ("Moods/Night/SkyColor.tga", b"b"), ("Moods/Day/SkyColor.tga", b"c")]);
        let day = ModTextures::new(Arc::new(Inner), pack.clone(), Some("Day".into()));
        let f = day.replacement("Stadium\\Media\\Moods\\Day\\skycolor.tga").unwrap();
        assert!(f.to_string_lossy().replace('\\', "/").ends_with("Moods/Day/SkyColor.tga"));
        assert!(day.replacement("Stadium\\Media\\Texture\\Image\\STADIUMROADD.DDS").is_some());
        assert!(day.replacement("Stadium\\Media\\Texture\\StadiumRoadD.Texture.Gbx").is_some(), "texture files map to their bitmap");
        assert!(day.replacement("Stadium\\Media\\Texture\\Image\\Other.dds").is_none());
        let none = ModTextures::new(Arc::new(Inner), pack, None);
        assert!(none.replacement("x\\SkyColor.tga").is_none(), "mood files only apply for a mood");
    }

    #[test]
    fn undecodable_replacement_falls_back_to_the_inner_source() {
        let pack = pack_with(&[("Image/Broken.dds", b"not a dds")]);
        let m = ModTextures::new(Arc::new(Inner), pack, None);
        assert!(matches!(m.load("a\\Broken.dds"), Err(TextureError::NoImage(_))));
    }
}
