//! Screenshots: only images from our own renderer (see `Renderer::capture`).
//!
//! The screenshot key (F10, as in the game) writes `ScreenShotNN.bmp` like the game does: an uncompressed
//! 32-bit BMP with a 54-byte header, rows bottom-up, BGRA (checked against the game's own files). The folder is
//! our own data folder, never the game's. `--screenshot <file>` keeps writing PNG for tooling. Files are encoded and
//! written on their own thread so the key does not stall the frame.

use crate::platform;
use crate::gfx::Screenshot;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

/// Fallback folder (relative to the working directory) when no data folder can be determined.
pub fn default_dir() -> PathBuf {
    Path::new("story").join("shots")
}

/// Folder of the screenshot key: `<data>/screenshots`.
pub fn key_dir() -> PathBuf {
    tmf_paths::data_dir().map_or_else(default_dir, |d| d.join("screenshots"))
}

/// The game numbers its files `ScreenShot01.bmp`, `ScreenShot02.bmp`, ...
pub fn bmp_name(n: u32) -> String {
    format!("ScreenShot{n:02}.bmp")
}

/// First free `ScreenShotNN.bmp` in `dir`.
pub fn next_bmp_path(dir: &Path) -> PathBuf {
    (1..).map(|n| dir.join(bmp_name(n))).find(|p| !p.exists()).unwrap_or_else(|| dir.join(bmp_name(1)))
}

pub fn key_path() -> PathBuf {
    next_bmp_path(&key_dir())
}

pub fn timestamped_name(t: [u32; 6]) -> String {
    format!("shot-{:04}{:02}{:02}-{:02}{:02}{:02}.png", t[0], t[1], t[2], t[3], t[4], t[5])
}

/// BMP as the game writes it: BITMAPINFOHEADER, 32 bpp BI_RGB, positive height (bottom-up), 2834 px/m.
pub fn encode_bmp(shot: &Screenshot) -> Vec<u8> {
    let (w, h) = (shot.width as usize, shot.height as usize);
    let pixels = w * h * 4;
    let mut out = Vec::with_capacity(54 + pixels);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&((54 + pixels + 2) as u32).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&shot.width.to_le_bytes());
    out.extend_from_slice(&shot.height.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    // The game leaves compression and image size at 0.
    out.extend_from_slice(&[0; 8]);
    out.extend_from_slice(&2834u32.to_le_bytes());
    out.extend_from_slice(&2834u32.to_le_bytes());
    out.extend_from_slice(&[0; 8]);
    debug_assert_eq!(h * w * 4, pixels);
    for row in shot.rgba.chunks_exact(w * 4).rev() {
        for px in row.as_chunks::<4>().0 {
            out.extend_from_slice(&[px[2], px[1], px[0], 255]);
        }
    }
    // The game's files end with two zero bytes (rows of 4-byte pixels, file padded to 4 + 2).
    out.extend_from_slice(&[0, 0]);
    out
}

pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let stem = name.strip_suffix(".png").unwrap_or(name);
    (2..)
        .map(|n| dir.join(format!("{stem}-{n}.png")))
        .find(|p| !p.exists())
        .unwrap_or(first)
}

pub fn auto_path() -> PathBuf {
    unique_path(&default_dir(), &timestamped_name(platform::timestamp()))
}

/// Writes BMP for a `.bmp` path, JPEG for `.jpg`, PNG otherwise.
pub fn save(path: &Path, shot: &Screenshot) -> Result<(), String> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("folder {}: {e}", dir.display()))?;
    }
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("bmp")) {
        return std::fs::write(path, encode_bmp(shot)).map_err(|e| format!("BMP {}: {e}", path.display()));
    }
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg")) {
        // Story pictures: JPEG, at most 1280 px wide.
        let rgba = image::RgbaImage::from_raw(shot.width, shot.height, shot.rgba.clone()).ok_or("JPEG: image size does not match")?;
        let mut rgb = image::DynamicImage::ImageRgba8(rgba).to_rgb8();
        if rgb.width() > 1280 {
            rgb = image::imageops::resize(&rgb, 1280, rgb.height() * 1280 / rgb.width(), image::imageops::FilterType::Lanczos3);
        }
        return rgb.save_with_format(path, image::ImageFormat::Jpeg).map_err(|e| format!("JPEG {}: {e}", path.display()));
    }
    image::save_buffer(path, &shot.rgba, shot.width, shot.height, image::ExtendedColorType::Rgba8)
        .map_err(|e| format!("PNG {}: {e}", path.display()))
}

pub fn save_async(path: PathBuf, shot: Screenshot) -> JoinHandle<Result<PathBuf, String>> {
    std::thread::spawn(move || save(&path, &shot).map(|()| path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tmf-client-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn names_are_zero_padded_and_sortable() {
        assert_eq!(timestamped_name([2026, 12, 5, 7, 4, 9]), "shot-20261205-070409.png");
    }

    #[test]
    fn unique_path_counts_up() {
        let d = temp_dir("unique");
        std::fs::create_dir_all(&d).unwrap();
        let a = unique_path(&d, "x.png");
        assert_eq!(a, d.join("x.png"));
        std::fs::write(&a, b"1").unwrap();
        let b = unique_path(&d, "x.png");
        assert_eq!(b, d.join("x-2.png"));
        std::fs::write(&b, b"1").unwrap();
        assert_eq!(unique_path(&d, "x.png"), d.join("x-3.png"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn png_roundtrip_keeps_pixels_and_creates_folder() {
        let d = temp_dir("png").join("tief").join("er");
        let shot = Screenshot {
            width: 3,
            height: 2,
            rgba: (0..24u8).map(|i| if i % 4 == 3 { 255 } else { i * 10 }).collect(),
        };
        let p = d.join("t.png");
        save_async(p.clone(), Screenshot { width: 3, height: 2, rgba: shot.rgba.clone() })
            .join()
            .unwrap()
            .unwrap();
        let img = image::open(&p).unwrap().to_rgba8();
        assert_eq!((img.width(), img.height()), (3, 2));
        assert_eq!(img.as_raw(), &shot.rgba);
        let _ = std::fs::remove_dir_all(d.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn jpg_is_written_and_capped_at_1280_px() {
        let d = temp_dir("jpg");
        let shot = Screenshot { width: 2560, height: 1440, rgba: vec![200; 2560 * 1440 * 4] };
        let p = d.join("t.jpg");
        save(&p, &shot).unwrap();
        let img = image::open(&p).unwrap();
        assert_eq!((img.width(), img.height()), (1280, 720));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn bmp_layout_matches_the_games_files() {
        // Header of the game's ScreenShot01.bmp (2560x1440): 14745656 bytes, 54-byte header, 32 bpp, bottom-up.
        let big = Screenshot { width: 2560, height: 1440, rgba: vec![0; 2560 * 1440 * 4] };
        let b = encode_bmp(&big);
        assert_eq!(b.len(), 14_745_656);
        assert_eq!(&b[..14], &[0x42, 0x4d, 0x38, 0x00, 0xe1, 0x00, 0, 0, 0, 0, 0x36, 0, 0, 0]);
        assert_eq!(&b[14..30], &[0x28, 0, 0, 0, 0x00, 0x0a, 0, 0, 0xa0, 0x05, 0, 0, 1, 0, 0x20, 0]);
        assert_eq!(&b[30..38], &[0; 8]);
        assert_eq!(&b[38..46], &[0x12, 0x0b, 0, 0, 0x12, 0x0b, 0, 0]);

        // 2x2: top row red, green; bottom row blue, white. Stored bottom-up as BGRA.
        let px = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255]];
        let rgba = px.iter().flat_map(|p| [p[0], p[1], p[2], 7]).collect();
        let b = encode_bmp(&Screenshot { width: 2, height: 2, rgba });
        assert_eq!(&b[54..70], &[255, 0, 0, 255, 255, 255, 255, 255, 0, 0, 255, 255, 0, 255, 0, 255]);
    }

    #[test]
    fn bmp_path_and_numbering_follow_the_game() {
        let d = temp_dir("bmp");
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(next_bmp_path(&d), d.join("ScreenShot01.bmp"));
        std::fs::write(d.join("ScreenShot01.bmp"), b"1").unwrap();
        std::fs::write(d.join("ScreenShot02.bmp"), b"1").unwrap();
        assert_eq!(next_bmp_path(&d), d.join("ScreenShot03.bmp"));
        let shot = Screenshot { width: 1, height: 1, rgba: vec![1, 2, 3, 4] };
        save(&d.join("ScreenShot03.bmp"), &shot).unwrap();
        assert_eq!(std::fs::read(d.join("ScreenShot03.bmp")).unwrap().len(), 60);
        let _ = std::fs::remove_dir_all(&d);
    }
}
