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

/// Skins the medal ghosts drive with. analysis of the original executable calls
/// `Ghosts_SetRandomGhostSkin` for official ghosts only, with index = crc32 of the challenge UID
/// (analysis of the original executable, zlib's) plus 0 author, 1 gold, 2 silver, 3 bronze; the skin is entry
/// `index % count` of the vehicle article's skin list. That list (analysis of the original executable, `InstallChapterSkin`
/// analysis of the original executable appends) holds the game folder's zips first, then the user folder's, each in
/// directory order; the user folder adds `CarCommon` (valid for every vehicle) next to the vehicle's own folder.
pub fn ghost_skin_list(folder: &str, user_dir: Option<&Path>, game_dir: &Path) -> Vec<PathBuf> {
    let zips = |dir: PathBuf| -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("zip")))
            .collect();
        v.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_uppercase()));
        v
    };
    let vehicles = |root: &Path| tmf_paths::child_ci(&tmf_paths::child_ci(root, "Skins"), "Vehicles");
    let mut list = zips(tmf_paths::child_ci(&vehicles(&tmf_paths::child_ci(game_dir, "GameData")), folder));
    if let Some(u) = user_dir {
        let mut folders = [folder, crate::profiles::COMMON_SKIN_FOLDER];
        folders.sort_by_key(|f| f.to_ascii_uppercase());
        for f in folders {
            list.extend(zips(tmf_paths::child_ci(&vehicles(u), f)));
        }
    }
    list
}

/// zlib's CRC-32.
fn crc32(bytes: &[u8]) -> u32 {
    let mut c = !0u32;
    for &b in bytes {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xedb8_8320 } else { c >> 1 };
        }
    }
    !c
}

/// Skin of ghost slot `slot` (0 author .. 3 bronze) on the track with `uid`.
pub fn ghost_skin<'a>(uid: &str, slot: u8, list: &'a [PathBuf]) -> Option<&'a PathBuf> {
    let n = list.len() as u32;
    (n > 0).then(|| &list[(crc32(uid.as_bytes()).wrapping_add(u32::from(slot)) % n) as usize])
}

const GHOST_TAG: &str = "|ghostskin";
/// Cars besides the first player's: the four medal ghosts, or players 2..8 of a local match.
pub const CAR_SLOTS: usize = 7;

/// `car` with its skinned materials renamed for ghost slot `slot`, so that [`GhostSkins`] answers them. The bitmap
/// list is renamed too: the renderer takes the diffuse texture from it before the material description.
pub fn ghost_model(car: &CarModel, slot: usize) -> CarModel {
    let mut m = car.clone();
    for mat in &mut m.materials {
        let s = stem(&mat.source_path).to_ascii_lowercase();
        if let Some((entry, _)) = TEXTURES.iter().find(|(_, key)| s.ends_with(key)) {
            mat.source_path = format!("{}{GHOST_TAG}{slot}", mat.source_path);
            for b in &mut mat.bitmap_paths {
                *b = format!("{b}{GHOST_TAG}{slot}|{entry}");
            }
        }
    }
    m
}

/// One ghost slot's skin zip; the textures are read on first use.
pub struct GhostSkin {
    pub zip: PathBuf,
    images: std::sync::OnceLock<Vec<(&'static str, TextureImage)>>,
}

impl GhostSkin {
    pub fn new(zip: PathBuf) -> GhostSkin {
        GhostSkin { zip, images: std::sync::OnceLock::new() }
    }
}

/// Texture source for the ghost cars of [`ghost_model`]: their skinned materials show the slot's skin, entries the
/// zip lacks keep the stock texture (`stock`, the source without the player's skin).
pub struct GhostSkins {
    inner: Arc<dyn TextureSource>,
    stock: Arc<dyn TextureSource>,
    slots: Arc<[Option<GhostSkin>; CAR_SLOTS]>,
}

impl GhostSkins {
    pub fn new(inner: Arc<dyn TextureSource>, stock: Arc<dyn TextureSource>, slots: [Option<GhostSkin>; CAR_SLOTS]) -> GhostSkins {
        GhostSkins { inner, stock, slots: Arc::new(slots) }
    }
}

fn split_ghost(path: &str) -> Option<(&str, usize, &str)> {
    let (base, rest) = path.split_once(GHOST_TAG)?;
    let (slot, entry) = rest.split_once('|').unwrap_or((rest, ""));
    Some((base, slot.parse().ok().filter(|s| *s < CAR_SLOTS)?, entry))
}

impl TextureSource for GhostSkins {
    fn load(&self, path: &str) -> Result<TextureImage, TextureError> {
        let Some((base, slot, entry)) = split_ghost(path) else { return self.inner.load(path) };
        let Some(skin) = self.slots[slot].as_ref() else { return self.stock.load(base) };
        let images = skin.images.get_or_init(|| {
            load(&skin.zip).inspect_err(|e| eprintln!("Ghost skin {}: {e}", skin.zip.display())).unwrap_or_default()
        });
        match images.iter().find(|(e, _)| *e == entry) {
            Some((_, i)) => Ok(i.clone()),
            None => self.stock.load(base),
        }
    }

    fn describe_material(&self, source_path: &str) -> Option<tmf_render::MaterialDesc> {
        let Some((base, slot, _)) = split_ghost(source_path) else { return self.inner.describe_material(source_path) };
        let mut desc = self.stock.describe_material(base)?;
        let key = stem(base).to_ascii_lowercase();
        let entry = TEXTURES.iter().find(|(_, k)| key.ends_with(k))?.0;
        let m = tmf_scene::Material { source_path: base.to_string(), bitmap_paths: Vec::new(), surface_id: 0, water: false };
        let texture = tmf_render::material_setup(self.stock.as_ref(), &m).1?;
        for (_, p) in &mut desc.bitmaps {
            if *p == texture {
                *p = format!("{texture}{GHOST_TAG}{slot}|{entry}");
            }
        }
        Some(desc)
    }

    fn for_mood(&self, mood: &tmf_mood::MoodParams) -> Option<Arc<dyn TextureSource>> {
        let inner = self.inner.for_mood(mood)?;
        let stock = self.stock.for_mood(mood).unwrap_or_else(|| self.stock.clone());
        Some(Arc::new(GhostSkins { inner, stock, slots: self.slots.clone() }))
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

/// Skins and car models of the ghost slots: a track's four medal ghosts ([`ghost_skin_list`]) or a match's players.
pub struct GhostCars {
    pub skins: [Option<GhostSkin>; CAR_SLOTS],
    pub models: [Option<CarModel>; CAR_SLOTS],
}

/// `None` when the track has no UID or vehicle folder or no skin is installed. A skin with its own body replaces the
/// ghost's car only with the profile option "custom car models", as for the player's car.
pub fn ghost_cars(track: &Path, packs: &Path, car: &CarModel, custom_car_models: bool) -> Option<GhostCars> {
    let ident = tmf_mood::ident::ident_of_file(&std::fs::read(track).ok()?).ok()?;
    let folder = vehicle_folder(&ident.environment)?;
    let user_dirs = tmf_paths::user_dirs_for(Some(packs));
    let list = ghost_skin_list(folder, user_dirs.first().map(PathBuf::as_path), &tmf_paths::game_dir_of(packs));
    if ident.uid.is_empty() || list.is_empty() {
        return None;
    }
    let mut skins: [Option<GhostSkin>; CAR_SLOTS] = std::array::from_fn(|_| None);
    let mut models: [Option<CarModel>; CAR_SLOTS] = std::array::from_fn(|_| None);
    for slot in 0..4 {
        let Some(zip) = ghost_skin(&ident.uid, slot as u8, &list) else { continue };
        // As for the player's car, a skin with its own body is dropped as a whole without that option.
        let geom = tmf_skin::body::has_geometry(zip);
        let body = (custom_car_models && geom)
            .then(|| tmf_skin::body::read(zip).inspect_err(|e| eprintln!("Ghost skin body {}: {e}", zip.display())).ok().flatten())
            .flatten();
        let base = body.map(|b| tmf_skin::body::apply(car, &b));
        models[slot] = Some(ghost_model(base.as_ref().unwrap_or(car), slot));
        skins[slot] = (custom_car_models || !geom).then(|| GhostSkin::new(zip.clone()));
    }
    Some(GhostCars { skins, models })
}

/// Split screen: the cars of players 2..N in the ghost slots 0.. (split screen shows no ghosts). Each player drives
/// the skin of their profile's garage (`players[k]`: zip and the profile's "custom car models"), as solo with that
/// profile. A player without one, or with the skin of a player before them (`first` is player 1's), takes the next
/// of the track's ghost skins ([`ghost_skin`]) no player uses, so the cars look different. A skin with its own
/// geometry and no body (wheel-only mods) keeps the stock car under its paint. `distinct` false (hot seat): a
/// profile's skin counts even if another player has the same.
pub fn player_cars(
    track: &Path,
    packs: &Path,
    car: &CarModel,
    first: Option<&Path>,
    players: &[(Option<PathBuf>, bool)],
    distinct: bool,
) -> Option<GhostCars> {
    let ident = tmf_mood::ident::ident_of_file(&std::fs::read(track).ok()?).ok()?;
    let folder = vehicle_folder(&ident.environment)?;
    let user_dirs = tmf_paths::user_dirs_for(Some(packs));
    let list = ghost_skin_list(folder, user_dirs.first().map(PathBuf::as_path), &tmf_paths::game_dir_of(packs));
    let shown = |zip: &Path, custom: bool| custom || !tmf_skin::body::has_geometry(zip);
    let mut used: Vec<PathBuf> = first.map(Path::to_path_buf).into_iter().collect();
    let mut skins: [Option<GhostSkin>; CAR_SLOTS] = std::array::from_fn(|_| None);
    let mut models: [Option<CarModel>; CAR_SLOTS] = std::array::from_fn(|_| None);
    for (slot, (own, custom)) in players.iter().enumerate().take(CAR_SLOTS) {
        let custom = *custom;
        let free = |z: &PathBuf, used: &[PathBuf]| !used.contains(z) && shown(z, custom);
        let zip = own.clone().filter(|z| if distinct { free(z, &used) } else { shown(z, custom) }).or_else(|| {
            (0..list.len()).filter_map(|i| ghost_skin(&ident.uid, (slot + i) as u8, &list)).find(|z| free(z, &used)).cloned()
        });
        let Some(zip) = zip else {
            models[slot] = Some(ghost_model(car, slot));
            continue;
        };
        used.push(zip.clone());
        let body = (custom && tmf_skin::body::has_geometry(&zip))
            .then(|| tmf_skin::body::read(&zip).inspect_err(|e| eprintln!("Player skin body {}: {e}", zip.display())).ok().flatten())
            .flatten()
            .map(|b| tmf_skin::body::apply(car, &b))
            .filter(crate::split::has_body);
        models[slot] = Some(ghost_model(body.as_ref().unwrap_or(car), slot));
        skins[slot] = Some(GhostSkin::new(zip));
    }
    Some(GhostCars { skins, models })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real data: four split-screen players never share a skin; a missing or taken profile skin falls back to the
    /// track's ghost skins.
    #[test]
    #[ignore]
    fn split_players_drive_their_profile_skins_and_never_the_same() {
        let packs = tmf_paths::find_packs(None).expect("Packs folder");
        let game = tmf_paths::game_dir_of(&packs);
        let track = tmf_paths::resolve_ci(&game, "GameData/Tracks/Campaigns/Nations/White/A01-Race.Challenge.Gbx").expect("A01");
        let skin = |n: &str| tmf_paths::resolve_ci(&game, &format!("GameData/Skins/Vehicles/StadiumCar/{n}.zip")).expect(n);
        let car = CarModel::default();
        let first = skin("CAN");
        let players = [(Some(skin("BRA")), true), (Some(skin("BRA")), true), (None, true), (Some(skin("CAN")), true)];
        let cars = player_cars(&track, &packs, &car, Some(&first), &players, true).expect("cars");
        let zips: Vec<&PathBuf> = cars.skins.iter().take(4).map(|s| &s.as_ref().expect("a skin per player").zip).collect();
        assert_eq!(zips[0], &skin("BRA"), "a profile's own skin");
        for (i, z) in zips.iter().enumerate() {
            assert!(**z != first && !zips[..i].contains(z), "{i}: {z:?}");
        }
        assert!(cars.models.iter().take(4).all(Option::is_some));
        let cars = player_cars(&track, &packs, &car, Some(&first), &players, false).expect("cars");
        let zip = |i: usize| cars.skins[i].as_ref().unwrap().zip.clone();
        assert_eq!((zip(0), zip(1), zip(3)), (skin("BRA"), skin("BRA"), first), "hot seat: always the profile's own");
    }

    #[test]
    fn ghost_skin_index_is_zlib_crc_of_the_uid_plus_the_slot() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(crc32(b"4kQ_0mHdJtnSdsQty9ZX0W8SDb1"), 0xf692_45a3);
        let list: Vec<PathBuf> = (0..91).map(|i| PathBuf::from(format!("{i}.zip"))).collect();
        // 0xf69245a3 % 91 = 25 (author), gold one further.
        assert_eq!(ghost_skin("4kQ_0mHdJtnSdsQty9ZX0W8SDb1", 0, &list), Some(&PathBuf::from("25.zip")));
        assert_eq!(ghost_skin("4kQ_0mHdJtnSdsQty9ZX0W8SDb1", 1, &list), Some(&PathBuf::from("26.zip")));
        assert_eq!(ghost_skin("x", 0, &[]), None);
    }

    #[test]
    fn ghost_model_tags_only_the_skinned_materials() {
        let mat = |p: &str| tmf_scene::Material { source_path: p.into(), bitmap_paths: Vec::new(), surface_id: 0, water: false };
        let mut car = CarModel { materials: vec![mat(r"Vehicles\Media\Material\StadiumCarSkin"), mat(r"Vehicles\Media\Material\Glass")], ..Default::default() };
        car.materials[0].bitmap_paths.push("Skin.dds".into());
        let m = ghost_model(&car, 2);
        assert_eq!(m.materials[0].source_path, r"Vehicles\Media\Material\StadiumCarSkin|ghostskin2");
        assert_eq!(m.materials[0].bitmap_paths, ["Skin.dds|ghostskin2|Diffuse.dds"]);
        assert_eq!(m.materials[1].source_path, r"Vehicles\Media\Material\Glass");
        assert_eq!(split_ghost("a.dds|ghostskin2|Diffuse.dds"), Some(("a.dds", 2, "Diffuse.dds")));
        assert_eq!(split_ghost("a.dds"), None);
    }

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
