//! Cars of a new profile. analysis of the original executable, called from `CreateNewProfile` and
//! `InitAfterProfiles`, gives every vehicle the profile does not have yet a random skin of the vehicle's list
//! (`RandNat(0, count - 1)`): with the country skins of the game, a random country.

use crate::profiles::COMMON_SKIN_FOLDER;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const ENVIRONMENTS: [&str; 7] = ["speed", "alpine", "rally", "island", "coast", "bay", "stadium"];

/// One skin per vehicle folder in the form of `Profile::skins`; a vehicle without skins gets no entry.
fn pick_skins(list: impl Fn(&str) -> Vec<PathBuf>, mut below: impl FnMut(usize) -> usize) -> BTreeMap<String, String> {
    ENVIRONMENTS
        .iter()
        .filter_map(|e| crate::skin_files::vehicle_folder(e))
        .filter_map(|folder| {
            let zips = list(folder);
            let zip = zips.get(if zips.is_empty() { 0 } else { below(zips.len()) })?;
            let name = zip.file_name()?.to_string_lossy();
            let common = zip.parent().and_then(Path::file_name).is_some_and(|d| d.eq_ignore_ascii_case(COMMON_SKIN_FOLDER));
            let entry = if common { format!("{COMMON_SKIN_FOLDER}\\{name}") } else { name.into_owned() };
            Some((folder.to_string(), entry))
        })
        .collect()
}

fn random_below(n: usize) -> usize {
    use std::hash::{BuildHasher, Hasher};
    // Every `RandomState` has keys of its own.
    (std::hash::RandomState::new().build_hasher().finish() % n.max(1) as u64) as usize
}

/// The skins a new profile starts with; `user_skins` adds those of the player's folder, as the original does.
pub fn random_skins(packs: Option<&Path>, user_skins: bool) -> BTreeMap<String, String> {
    let Some(packs) = packs else { return BTreeMap::new() };
    let game = tmf_paths::game_dir_of(packs);
    let user = if user_skins { tmf_paths::user_dirs_for(Some(packs)).into_iter().next() } else { None };
    pick_skins(|folder| crate::skin_files::ghost_skin_list(folder, user.as_deref(), &game), random_below)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_vehicle_with_skins_gets_one_of_its_list() {
        let list = |folder: &str| match folder {
            "StadiumCar" => ["GER.zip", "SWE.zip"].iter().map(|f| Path::new("game").join("StadiumCar").join(f)).collect(),
            "CoastCar" => vec![Path::new("user").join(COMMON_SKIN_FOLDER).join("Mine.zip")],
            _ => Vec::new(),
        };
        let skins = pick_skins(list, |n| n - 1);
        assert_eq!(skins.len(), 2, "vehicles without skins stay out: {skins:?}");
        assert_eq!(skins["StadiumCar"], "SWE.zip");
        assert_eq!(skins["CoastCar"], format!("{COMMON_SKIN_FOLDER}\\Mine.zip"));
    }

    #[test]
    fn random_picks_cover_the_list() {
        let mut seen = [false; 5];
        for _ in 0..500 {
            seen[random_below(5)] = true;
        }
        assert_eq!(seen, [true; 5]);
    }
}
