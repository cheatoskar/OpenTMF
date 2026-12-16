//! The yellow vehicle icons of the garage list. `CGameControlCardCtnVehicle` loads the
//! bitmap behind `CGameCtnCollectorVehicle` (chunk 0x0301C010, node 7 of each `*.TMVehicle.Gbx`:
//! `Media\Texture\BannerProfile<Env>.Texture.gbx`); the images are loose files in `GameData`, not in the packs.
//! The collector icons (`Icon*.tga`, header chunk 0x0301A004) are other pictures (white or grey backgrounds).

use std::path::Path;

use tmf_menu::draw::Rgba;

/// Banner files in `Menu` order (`menu::VEHICLES`: American, Rally, SnowCar, SportCar, CoastCar, BayCar, StadiumCar).
const FILES: [&str; 7] = [
    "BannerProfileAmerican.dds",
    "BannerProfileRally.dds",
    "BannerProfileSnow.dds",
    "BannerProfileIsland.dds",
    "BannerProfileCoast.dds",
    "BannerProfileBay.dds",
    "BannerProfileStadium.dds",
];

/// `game_data` is the game's `GameData` folder.
pub fn icon(game_data: &Path, vehicle: usize) -> Option<Rgba> {
    let file = ["Vehicles", "Media", "Texture", "Image", FILES.get(vehicle)?]
        .iter()
        .fold(game_data.to_path_buf(), |p, c| tmf_paths::child_ci(&p, c));
    tmf_menu::texture::decode_rgba(&std::fs::read(file).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore]
    fn reads_all_icons_from_the_game() {
        let packs = tmf_paths::find_packs(None).expect("Packs");
        let game_data = tmf_paths::child_ci(packs.parent().expect("install"), "GameData");
        for v in 0..FILES.len() {
            let i = icon(&game_data, v).unwrap_or_else(|| panic!("vehicle {v}"));
            assert!(i.width >= 32 && i.pixels.iter().any(|b| *b != 0));
        }
    }
}
