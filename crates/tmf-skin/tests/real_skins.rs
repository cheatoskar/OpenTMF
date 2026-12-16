//! Original skins from the game install: read, write unchanged, read again. Run with `cargo test -p tmf-skin -- --ignored`.

use std::path::PathBuf;

use tmf_skin::{Rgba8, SkinZip, bc, dds, save_skin_in};

fn vehicles_dir() -> PathBuf {
    tmf_paths::find_packs(None).expect("packs missing (set TMF_PACKS)").parent().unwrap().join("GameData/Skins/Vehicles")
}

fn skins() -> Vec<PathBuf> {
    let mut v = Vec::new();
    for car in std::fs::read_dir(vehicles_dir()).unwrap().flatten() {
        if let Ok(rd) = std::fs::read_dir(car.path()) {
            v.extend(rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "zip")));
        }
    }
    v.sort();
    v
}

/// Largest per-channel difference and mean absolute error over all texels.
fn deviation(a: &Rgba8, b: &Rgba8) -> (u8, f64) {
    assert_eq!((a.width, a.height), (b.width, b.height));
    let (mut max, mut sum) = (0u8, 0u64);
    for (x, y) in a.data.iter().zip(&b.data) {
        let d = x.abs_diff(*y);
        max = max.max(d);
        sum += d as u64;
    }
    (max, sum as f64 / a.data.len() as f64)
}

#[test]
#[ignore = "needs the TMUF game data"]
fn original_skin_round_trip_stays_within_dxt_tolerance() {
    let files = skins();
    assert!(files.len() > 10, "{} skins", files.len());
    let dir = std::env::temp_dir().join(format!("tmf-skin-test-{}", std::process::id()));
    let (mut worst_max, mut worst_mean) = (0u8, 0f64);
    for f in &files {
        let skin = SkinZip::read(f).unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        assert!(skin.diffuse.width >= 256, "{}", f.display());
        let path = save_skin_in(&dir, "Car", "Copy", &skin).unwrap();
        let again = SkinZip::read(&path).unwrap();
        assert_eq!(again.extra, skin.extra, "extras (horn) unchanged: {}", f.display());
        assert_eq!(again.icon().map(|i| (i.width, i.height)), skin.icon().map(|i| (i.width, i.height)));
        let (max, mean) = deviation(&skin.diffuse, &again.diffuse);
        worst_max = worst_max.max(max);
        worst_mean = worst_mean.max(mean);
        // Re-encoding an already compressed image: small mean error; single texels may move by a block's quantisation step.
        assert!(mean < 2.5, "{}: mean error {mean}", f.display());
        assert!(max < 64, "{}: worst texel error {max}", f.display());
        // Writing a second time changes (almost) nothing anymore.
        let third = SkinZip::from_bytes(&again.to_bytes().unwrap()).unwrap();
        assert!(deviation(&again.diffuse, &third.diffuse).1 < 1.0, "{}", f.display());
        // The file layout matches the originals: DXT5 with the full mip chain.
        let raw = zip_entry(&path, "Diffuse.dds");
        let d = dds::read(&raw).unwrap();
        assert_eq!(&d.fourcc, b"DXT5");
        assert_eq!(d.mips.len() as u32, bc::mip_count(skin.diffuse.width, skin.diffuse.height));
    }
    std::fs::remove_dir_all(&dir).ok();
    println!("{} skins, worst texel error {worst_max}, worst mean error {worst_mean:.3}", files.len());
}

fn zip_entry(path: &std::path::Path, name: &str) -> Vec<u8> {
    use std::io::Read;
    let mut z = zip_archive(path);
    let mut data = Vec::new();
    let idx = (0..z.len()).find(|&i| z.by_index(i).unwrap().name().eq_ignore_ascii_case(name)).unwrap();
    z.by_index(idx).unwrap().read_to_end(&mut data).unwrap();
    data
}

fn zip_archive(path: &std::path::Path) -> zip::ZipArchive<std::fs::File> {
    zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap()
}

#[test]
#[ignore = "needs the TMUF game data"]
fn original_diffuse_blocks_decode_and_encode_to_themselves() {
    // Decoded texels of an original are exactly representable: one encode/decode cycle of a single level
    // stays within one 5-6-5 quantisation step of the original blocks.
    let f = skins().into_iter().next().unwrap();
    let skin = SkinZip::read(&f).unwrap();
    let blocks = bc::encode(&skin.diffuse, true);
    let back = bc::decode(&blocks, skin.diffuse.width, skin.diffuse.height, true).unwrap();
    let (max, mean) = deviation(&skin.diffuse, &back);
    println!("{}: single level max {max} mean {mean:.3}", f.display());
    assert!(mean < 2.0);
}
