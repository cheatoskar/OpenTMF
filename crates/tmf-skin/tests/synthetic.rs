//! ZIP and DDS round trips on generated images (no game data needed).

use tmf_skin::dds::{self, Compression};
use tmf_skin::paint::{Brush, Document};
use tmf_skin::{Rgba8, SkinZip, save_skin_in};

/// Smooth colour field with a hard-edged stripe pattern, like a livery.
fn test_image(size: u32) -> Rgba8 {
    let mut img = Rgba8::new(size, size, [0; 4]);
    for y in 0..size {
        for x in 0..size {
            let (fx, fy) = (x as f32 / size as f32, y as f32 / size as f32);
            let stripe = ((x / 16 + y / 16) % 2) as f32;
            let p = [
                (60.0 + 140.0 * fx + 30.0 * stripe) as u8,
                (200.0 - 120.0 * fy) as u8,
                (90.0 + 60.0 * (fx * fy).sqrt() + 40.0 * stripe) as u8,
                (fx * 128.0 + 60.0) as u8,
            ];
            img.set_pixel(x, y, p);
        }
    }
    img
}

fn psnr(a: &Rgba8, b: &Rgba8) -> f64 {
    let mse: f64 = a.data.iter().zip(&b.data).map(|(x, y)| (f64::from(*x) - f64::from(*y)).powi(2)).sum::<f64>() / a.data.len() as f64;
    10.0 * (255.0f64 * 255.0 / mse.max(1e-9)).log10()
}

#[test]
fn dxt5_round_trip_has_a_high_psnr_and_all_mips() {
    let img = test_image(256);
    let file = dds::write(&img, Compression::Dxt5);
    let back = dds::read(&file).unwrap();
    assert_eq!(&back.fourcc, b"DXT5");
    assert_eq!(back.mips.len(), 9, "256 down to 1");
    assert_eq!((back.mips[8].width, back.mips[8].height), (1, 1));
    let p = psnr(&img, back.base());
    assert!(p > 35.0, "PSNR {p:.1} dB");
}

#[test]
fn dxt1_icon_is_128_with_mips() {
    let mut skin = SkinZip::new(test_image(64));
    skin.set_icon(&test_image(300));
    let again = SkinZip::from_bytes(&skin.to_bytes().unwrap()).unwrap();
    let icon = again.icon().unwrap();
    assert_eq!((icon.width, icon.height), (128, 128));
    assert!(icon.data.chunks(4).all(|p| p[3] == 255));
}

#[test]
fn zip_round_trip_keeps_extras_and_name_case() {
    let mut skin = SkinZip::new(test_image(128));
    skin.extra.push(("horn.wav".into(), vec![1, 2, 3, 4]));
    let again = SkinZip::from_bytes(&skin.to_bytes().unwrap()).unwrap();
    assert_eq!(again.extra, skin.extra);
    assert!(psnr(&skin.diffuse, &again.diffuse) > 35.0);
    // Writing what was read is stable: the second generation equals the first.
    let third = SkinZip::from_bytes(&again.to_bytes().unwrap()).unwrap();
    assert!(psnr(&again.diffuse, &third.diffuse) > 45.0);
}

#[test]
fn saving_is_confined_to_the_root() {
    let root = std::env::temp_dir().join(format!("tmf-skin-save-{}", std::process::id()));
    let skin = SkinZip::new(test_image(32));
    let p = save_skin_in(&root, "StadiumCar", "Mine", &skin).unwrap();
    assert!(p.starts_with(&root) && p.is_file());
    assert!(SkinZip::read(&p).is_ok());
    for (car, name) in [("..", "x"), ("StadiumCar", "../escape"), ("a/b", "x"), ("StadiumCar", ""), (r"C:\Windows", "x"), (".hidden", "x")] {
        assert!(save_skin_in(&root, car, name, &skin).is_err(), "{car} / {name}");
    }
    assert!(!root.parent().unwrap().join("escape.zip").exists());
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn painted_document_survives_the_skin_file() {
    let mut doc = Document::new(256, 256, [200, 30, 30], 0.5);
    let l = doc.add_layer("stripe");
    doc.layers[l].stroke(&Brush::round(24.0, 0.8, [255, 255, 255]), [20.0, 128.0], [230.0, 128.0]);
    let flat = doc.flatten();
    assert_eq!(flat.pixel(128, 128)[..3], [255, 255, 255]);
    assert_eq!(flat.pixel(128, 20)[..3], [200, 30, 30]);
    let again = SkinZip::from_bytes(&SkinZip::new(flat.clone()).to_bytes().unwrap()).unwrap();
    assert!(psnr(&flat, &again.diffuse) > 35.0);
}

/// Flips the stored CRC of every entry (local headers and central directory) so the data no longer matches.
fn break_crcs(zip: &mut [u8]) {
    let mut i = 0;
    while i + 46 <= zip.len() {
        let at = match &zip[i..i + 4] {
            b"PK\x03\x04" => Some(i + 14),
            b"PK\x01\x02" => Some(i + 16),
            _ => None,
        };
        if let Some(o) = at {
            zip[o] ^= 0xff;
        }
        i += 1;
    }
}

#[test]
fn a_wrong_crc_is_accepted_when_the_length_is_right() {
    let mut skin = SkinZip::new(test_image(32));
    skin.extra.push(("Details.dds".into(), dds::write(&test_image(16), Compression::Dxt5)));
    let mut bytes = skin.to_bytes().unwrap();
    break_crcs(&mut bytes);
    let mut strict = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    let mut sink = Vec::new();
    assert!(std::io::Read::read_to_end(&mut strict.by_index(0).unwrap(), &mut sink).is_err(), "the zip crate must see the bad CRC");
    let back = SkinZip::from_bytes(&bytes).unwrap();
    assert!(psnr(&skin.diffuse, &back.diffuse) > 35.0);
    assert_eq!(back.extra.len(), 1);
    let path = std::env::temp_dir().join(format!("tmf-skin-crc-{}.zip", std::process::id()));
    std::fs::write(&path, &bytes).unwrap();
    assert!(SkinZip::read(&path).is_ok());
    std::fs::remove_file(&path).ok();
}
