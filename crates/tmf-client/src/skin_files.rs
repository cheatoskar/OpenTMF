//! Skin folders and lists of the game, without the physics build.

use std::path::{Path, PathBuf};

/// Cars besides the first player's: the four medal ghosts, or players 2..8 of a local match.
pub const CAR_SLOTS: usize = 7;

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
