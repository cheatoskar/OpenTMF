//! Car skin of the player: a skin zip (`Diffuse.dds`) replaces the diffuse texture of the car's
//! `*CarSkin` material, `Details.dds` (if present) that of `*CarDetails`, and with the profile option "custom car
//! models" a `MainBody*.Solid.Gbx` replaces the car's visual parts ([`tmf_skin::body`]). Files are only read (user
//! folder first, then `GameData`).
//!
//! Which skin: a replay's ghost names it (chunk 0x03092017); an empty reference (C15 testdata)
//! falls back to the nation skin of the ghost's avatar flag (`Skins\Avatars\Flags\GER.dds` ->
//! `Skins\Vehicles\StadiumCar\GER.zip`), which is what the profile of the same player had chosen.
//! Live: the skin of the most recently saved profile. Without a match the pack's default skin stays.

use crate::profiles::profile_skin;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tmf_render::{TextureError, TextureImage, TextureSource};
use tmf_scene::{CarModel, Mode};

/// Skin folder below `Skins\Vehicles` per environment (TMO names: Speed = Desert, Alpine = Snow).
pub fn vehicle_folder(environment: &str) -> Option<&'static str> {
    Some(match environment.to_ascii_lowercase().as_str() {
        "stadium" => "StadiumCar",
        "speed" | "desert" => "American",
        "rally" => "Rally",
        "alpine" | "snow" => "SnowCar",
        "island" => "SportCar",
        "coast" => "CoastCar",
        "bay" => "BayCar",
        _ => return None,
    })
}

/// `dir\rel` with `\` separators of game paths, case-insensitive per component.
fn resolve(rel: &str, roots: &[PathBuf]) -> Option<PathBuf> {
    roots.iter().find_map(|root| {
        let p = rel.split(['\\', '/']).filter(|c| !c.is_empty()).fold(root.clone(), |d, c| tmf_paths::child_ci(&d, c));
        p.is_file().then_some(p)
    })
}

fn stem(path: &str) -> &str {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    name.split('.').next().unwrap_or(name)
}

fn newest_profile(user_dirs: &[PathBuf]) -> Option<PathBuf> {
    user_dirs
        .iter()
        .filter_map(|d| std::fs::read_dir(tmf_paths::child_ci(d, "Profiles")).ok())
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().to_ascii_lowercase().ends_with(".profile.gbx"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .max_by_key(|(t, _)| *t)
        .map(|(_, p)| p)
}

/// Skin zip for the track and mode, and why it was chosen; `None` = default skin.
pub fn find(track: &Path, mode: Mode, user_dirs: &[PathBuf], game_dir: &Path) -> Result<Option<(PathBuf, String)>, String> {
    let bytes = std::fs::read(track).map_err(|e| format!("{}: {e}", track.display()))?;
    let env = tmf_mood::ident::ident_of_file(&bytes)?.environment;
    let Some(folder) = vehicle_folder(&env) else { return Ok(None) };
    let mut roots: Vec<PathBuf> = user_dirs.to_vec();
    roots.push(tmf_paths::child_ci(game_dir, "GameData"));
    // Skins of our painter live in `<data>/Skins/Vehicles` (`tmf_skin::own_skins_root`): the data folder is a root too.
    roots.extend(tmf_paths::data_dir());
    let is_replay = track.to_string_lossy().to_ascii_lowercase().ends_with(".replay.gbx");
    if is_replay && mode == Mode::Replay {
        let f = tmf_replay::ReplayFile::parse(&bytes).map_err(|e| e.to_string())?;
        if let Some(s) = f.ghost.skins.first() {
            return Ok(resolve(s, &roots).map(|p| (p, format!("Replay ({s})"))));
        }
        let flag = stem(&f.ghost.avatar);
        if f.ghost.avatar.to_ascii_lowercase().contains("\\flags\\") && !flag.is_empty() {
            let rel = format!("Skins\\Vehicles\\{folder}\\{flag}.zip");
            return Ok(resolve(&rel, &roots).map(|p| (p, format!("replay without skin, flag {flag}"))));
        }
        return Ok(None);
    }
    let Some(profile) = newest_profile(user_dirs) else { return Ok(None) };
    let pb = std::fs::read(&profile).map_err(|e| format!("{}: {e}", profile.display()))?;
    let body = tmf_replay::gbx::Container::parse(&pb).map_err(|e| e.to_string())?.body;
    // The profile file name is the account login; keep it out of logs.
    Ok(profile_skin(&body, folder).and_then(|s| resolve(&s, &roots).map(|p| (p, "profile".to_string()))))
}

/// Skin textures and the vehicle material whose diffuse texture each replaces (stem suffix).
const TEXTURES: [(&str, &str); 2] = [("Diffuse.dds", "carskin"), ("Details.dds", "cardetails")];

/// The skin's textures by zip entry; entries the zip lacks are left out. Entry names ignore case.
pub fn load(zip: &Path) -> Result<Vec<(&'static str, TextureImage)>, String> {
    let mut out = Vec::new();
    for (entry, _) in TEXTURES {
        if let Some(dds) = tmf_skin::body::read_entry_ci(zip, entry)? {
            let img = tmf_gbx::image::decode_image(&dds).map_err(|e| format!("{entry}: {e}"))?;
            out.push((entry, tmf_render::pak::convert(img)));
        }
    }
    if out.is_empty() {
        return Err("no Diffuse.dds".into());
    }
    Ok(out)
}

/// Texture source that answers the skinned materials' diffuse paths with the skin images.
pub struct SkinnedTextures {
    inner: Arc<dyn TextureSource>,
    images: Vec<(String, TextureImage)>,
}

impl SkinnedTextures {
    /// `None` if the car has none of the skinned materials with a diffuse texture.
    pub fn wrap(inner: Arc<dyn TextureSource>, car: &CarModel, images: Vec<(&str, TextureImage)>) -> Option<SkinnedTextures> {
        let images: Vec<(String, TextureImage)> = images
            .into_iter()
            .filter_map(|(entry, image)| {
                let key = TEXTURES.iter().find(|(e, _)| *e == entry)?.1;
                let path = car
                    .materials
                    .iter()
                    .filter(|m| stem(&m.source_path).to_ascii_lowercase().ends_with(key))
                    .find_map(|m| tmf_render::material_setup(inner.as_ref(), m).1)?;
                Some((path, image))
            })
            .collect();
        (!images.is_empty()).then_some(SkinnedTextures { inner, images })
    }
}

impl TextureSource for SkinnedTextures {
    fn load(&self, path: &str) -> Result<TextureImage, TextureError> {
        match self.images.iter().find(|(p, _)| path.eq_ignore_ascii_case(p)) {
            Some((_, i)) => Ok(i.clone()),
            None => self.inner.load(path),
        }
    }

    fn describe_material(&self, source_path: &str) -> Option<tmf_render::MaterialDesc> {
        self.inner.describe_material(source_path)
    }

    fn for_mood(&self, mood: &tmf_mood::MoodParams) -> Option<Arc<dyn TextureSource>> {
        let inner = self.inner.for_mood(mood)?;
        Some(Arc::new(SkinnedTextures { inner, images: self.images.clone() }))
    }

    fn headlight(&self, environment: &str) -> Option<tmf_render::Headlight> {
        self.inner.headlight(environment)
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

    #[test]
    fn profile_skin_finds_the_vehicle_entry() {
        let mut body = b"xx".to_vec();
        for s in [r"Skins\Vehicles\BayCar\U_Black.zip", r"Skins\Vehicles\StadiumCar\GER.zip"] {
            body.extend((s.len() as u32).to_le_bytes());
            body.extend(s.as_bytes());
            body.push(0x45);
        }
        assert_eq!(profile_skin(&body, "StadiumCar").as_deref(), Some(r"Skins\Vehicles\StadiumCar\GER.zip"));
        assert_eq!(profile_skin(&body, "SnowCar"), None);
    }

    /// Layout of the per-vehicle entries of a real profile (names replaced).
    #[test]
    fn profile_skin_follows_the_vehicle_entry_into_car_common() {
        let mut body = Vec::new();
        let entry = |b: &mut Vec<u8>, vehicle: &str, path: &str| {
            b.extend(0x4000_0000u32.to_le_bytes());
            b.extend((vehicle.len() as u32).to_le_bytes());
            b.extend(vehicle.as_bytes());
            b.extend(0x4000_0002u32.to_le_bytes());
            b.extend(0x4000_0003u32.to_le_bytes());
            b.extend((path.len() as u32).to_le_bytes());
            b.extend(path.as_bytes());
            b.extend([0x42; 16]);
            b.extend(1.0f32.to_le_bytes());
        };
        entry(&mut body, "SportCar", r"Skins\Vehicles\SportCar\U_Black.zip");
        entry(&mut body, "CoastCar", r"Skins\Vehicles\CarCommon\Some Body.zip");
        entry(&mut body, "BayCar", r"Skins\Vehicles\BayCar\U_Red.zip");
        assert_eq!(profile_skin(&body, "CoastCar").as_deref(), Some(r"Skins\Vehicles\CarCommon\Some Body.zip"));
        assert_eq!(profile_skin(&body, "SportCar").as_deref(), Some(r"Skins\Vehicles\SportCar\U_Black.zip"));
        assert_eq!(profile_skin(&body, "BayCar").as_deref(), Some(r"Skins\Vehicles\BayCar\U_Red.zip"));
        assert_eq!(profile_skin(&body, "StadiumCar"), None);
    }

    #[test]
    fn wrapper_forwards_flag_tracks() {
        struct Inner;
        impl TextureSource for Inner {
            fn load(&self, p: &str) -> Result<TextureImage, TextureError> {
                Err(TextureError::NoImage(p.into()))
            }
            fn tween_tracks(&self, _: &str) -> Vec<tmf_render::TweenTrack> {
                vec![tmf_render::TweenTrack { period_s: 1.0, phase: 0.0, key_times: vec![0.0, 1.0], frames: vec![0, 1] }]
            }
        }
        let image = TextureImage { format: tmf_render::TexFormat::Rgba8, width: 1, height: 1, mips: vec![vec![0; 4]], cube: false };
        let s = SkinnedTextures { inner: Arc::new(Inner), images: vec![("p".into(), image)] };
        assert_eq!(s.tween_tracks("WarpFlagA").len(), 1, "a skinned source must keep the flag animation");
    }

    #[test]
    fn names() {
        assert_eq!(stem(r"Skins\Avatars\Flags\GER.dds"), "GER");
        assert_eq!(stem(r"Vehicles\Media\Material\StadiumCarSkin.Material.Gbx"), "StadiumCarSkin");
        assert_eq!(vehicle_folder("Speed"), Some("American"));
    }

    #[test]
    fn load_reads_details_and_survives_a_wrong_crc() {
        let img = |n: u32| tmf_skin::Rgba8::new(n, n, [200, 30, 30, 255]);
        let mut skin = tmf_skin::SkinZip::new(img(16));
        skin.extra.push(("details.dds".into(), tmf_skin::dds::write(&img(8), tmf_skin::dds::Compression::Dxt5)));
        let mut bytes = skin.to_bytes().unwrap();
        for i in 0..bytes.len().saturating_sub(46) {
            match &bytes[i..i + 4] {
                b"PK\x03\x04" => bytes[i + 14] ^= 0xff,
                b"PK\x01\x02" => bytes[i + 16] ^= 0xff,
                _ => {}
            }
        }
        let path = std::env::temp_dir().join(format!("tmf-skin-load-{}.zip", std::process::id()));
        std::fs::write(&path, &bytes).unwrap();
        let loaded = load(&path).unwrap();
        std::fs::remove_file(&path).ok();
        assert_eq!(loaded.iter().map(|(e, _)| *e).collect::<Vec<_>>(), ["Diffuse.dds", "Details.dds"]);
    }
}
