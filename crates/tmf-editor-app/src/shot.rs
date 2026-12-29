//! The game's screenshot files: `ScreenShotNN.bmp`, an uncompressed 32-bit BMP with a 54-byte header, rows bottom-up,
//! BGRA (checked against the game's own files). The folder is our own data folder, never the game's.

use std::path::{Path, PathBuf};

/// `<data>/screenshots`.
pub fn dir() -> Option<PathBuf> {
    tmf_paths::data_dir().map(|d| d.join("screenshots"))
}

/// First free of `ScreenShot01.bmp`, `ScreenShot02.bmp`, ... in `dir`.
pub fn next_bmp_path(dir: &Path) -> PathBuf {
    let name = |n: u32| dir.join(format!("ScreenShot{n:02}.bmp"));
    (1..).map(name).find(|p| !p.exists()).unwrap_or_else(|| name(1))
}

/// BMP as the game writes it: BITMAPINFOHEADER, 32 bpp BI_RGB, positive height (bottom-up), 2834 px/m.
pub fn encode_bmp(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    let pixels = w * h * 4;
    let mut out = Vec::with_capacity(54 + pixels);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&((54 + pixels + 2) as u32).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    // The game leaves compression and image size at 0.
    out.extend_from_slice(&[0; 8]);
    out.extend_from_slice(&2834u32.to_le_bytes());
    out.extend_from_slice(&2834u32.to_le_bytes());
    out.extend_from_slice(&[0; 8]);
    for row in rgba.chunks_exact(w * 4).rev() {
        for px in row.as_chunks::<4>().0 {
            out.extend_from_slice(&[px[2], px[1], px[0], 255]);
        }
    }
    // The game's files end with two zero bytes (rows of 4-byte pixels, file padded to 4 + 2).
    out.extend_from_slice(&[0, 0]);
    out
}
