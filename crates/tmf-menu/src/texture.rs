//! Menu textures: CPlugBitmap → RGBA8 (BCn decoded on the CPU so the renderer needs no
//! compression feature).

use std::collections::HashMap;

use tmf_gbx::image::{Format, Image};
use tmf_pak::PackSet;

use crate::draw::Rgba;

fn rgb565(c: u16) -> [u8; 3] {
    let r = ((c >> 11) & 31) as u32;
    let g = ((c >> 5) & 63) as u32;
    let b = (c & 31) as u32;
    [((r * 527 + 23) >> 6) as u8, ((g * 259 + 33) >> 6) as u8, ((b * 527 + 23) >> 6) as u8]
}

fn color_block(b: &[u8], out: &mut [[u8; 4]; 16], bc1: bool) {
    let c0 = u16::from_le_bytes([b[0], b[1]]);
    let c1 = u16::from_le_bytes([b[2], b[3]]);
    let (p0, p1) = (rgb565(c0), rgb565(c1));
    let mut pal = [[0u8; 4]; 4];
    pal[0] = [p0[0], p0[1], p0[2], 255];
    pal[1] = [p1[0], p1[1], p1[2], 255];
    let mix = |a: u8, b: u8, wa: u32, wb: u32| ((a as u32 * wa + b as u32 * wb) / (wa + wb)) as u8;
    if !bc1 || c0 > c1 {
        for k in 0..3 {
            pal[2][k] = mix(p0[k], p1[k], 2, 1);
            pal[3][k] = mix(p0[k], p1[k], 1, 2);
        }
        pal[2][3] = 255;
        pal[3][3] = 255;
    } else {
        for k in 0..3 {
            pal[2][k] = mix(p0[k], p1[k], 1, 1);
        }
        pal[2][3] = 255;
        pal[3] = [0, 0, 0, 0];
    }
    let bits = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    for (i, px) in out.iter_mut().enumerate() {
        *px = pal[((bits >> (2 * i)) & 3) as usize];
    }
}

fn alpha_bc3(b: &[u8], out: &mut [[u8; 4]; 16]) {
    let (a0, a1) = (b[0] as u32, b[1] as u32);
    let mut pal = [0u8; 8];
    pal[0] = a0 as u8;
    pal[1] = a1 as u8;
    if a0 > a1 {
        for i in 1..7u32 {
            pal[i as usize + 1] = (((7 - i) * a0 + i * a1) / 7) as u8;
        }
    } else {
        for i in 1..5u32 {
            pal[i as usize + 1] = (((5 - i) * a0 + i * a1) / 5) as u8;
        }
        pal[6] = 0;
        pal[7] = 255;
    }
    let mut bits = 0u64;
    for (k, &x) in b[2..8].iter().enumerate() {
        bits |= (x as u64) << (8 * k);
    }
    for (i, px) in out.iter_mut().enumerate() {
        px[3] = pal[((bits >> (3 * i)) & 7) as usize];
    }
}

/// A loose image file (e.g. a skin's `Icon.dds`) as RGBA8.
pub fn decode_rgba(bytes: &[u8]) -> Option<Rgba> {
    to_rgba(&tmf_gbx::image::decode_image(bytes).ok()?)
}

/// Mip 0 of `img` as RGBA8; `None` for BC4/BC5 (not used by menus).
pub fn to_rgba(img: &Image) -> Option<Rgba> {
    let (w, h) = (img.width, img.height);
    let data = img.mips.first()?;
    if img.format == Format::Rgba8 {
        return Some(Rgba { width: w, height: h, pixels: data[..(w * h * 4) as usize].to_vec() });
    }
    let bs = img.format.block_bytes()?;
    if matches!(img.format, Format::Bc4 | Format::Bc5) {
        return None;
    }
    let (bw, bh) = (w.div_ceil(4) as usize, h.div_ceil(4) as usize);
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut px = [[0u8; 4]; 16];
    for by in 0..bh {
        for bx in 0..bw {
            let b = data.get((by * bw + bx) * bs..(by * bw + bx + 1) * bs)?;
            match img.format {
                Format::Bc1 => color_block(b, &mut px, true),
                Format::Bc2 => {
                    color_block(&b[8..], &mut px, false);
                    for (i, p) in px.iter_mut().enumerate() {
                        let nib = (b[i / 2] >> (4 * (i % 2))) & 15;
                        p[3] = nib * 17;
                    }
                }
                _ => {
                    color_block(&b[8..], &mut px, false);
                    alpha_bc3(&b[..8], &mut px);
                }
            }
            for (i, p) in px.iter().enumerate() {
                let (x, y) = (bx * 4 + i % 4, by * 4 + i / 4);
                if x < w as usize && y < h as usize {
                    let o = (y * w as usize + x) * 4;
                    pixels[o..o + 4].copy_from_slice(p);
                }
            }
        }
    }
    Some(Rgba { width: w, height: h, pixels })
}

/// Loads CPlugBitmap files once (by plain pack path).
pub struct Textures<'p> {
    packs: &'p PackSet,
    pub images: Vec<Rgba>,
    by_path: HashMap<String, Option<usize>>,
    pub errors: Vec<String>,
}

impl<'p> Textures<'p> {
    pub fn new(packs: &'p PackSet) -> Self {
        Self { packs, images: Vec::new(), by_path: HashMap::new(), errors: Vec::new() }
    }

    /// A plain image file (DDS/TGA) from the packs or GameData.
    pub fn get_image(&mut self, path: &str) -> Option<usize> {
        let key = format!("img:{}", path.to_ascii_lowercase());
        if let Some(v) = self.by_path.get(&key) {
            return *v;
        }
        let v = self
            .packs
            .locate(path)
            .and_then(|l| self.packs.read_located(&l).ok())
            .and_then(|b| tmf_gbx::image::decode_image(&b).ok())
            .and_then(|img| to_rgba(&img))
            .map(|rgba| {
                self.images.push(rgba);
                self.images.len() - 1
            });
        if v.is_none() {
            self.errors.push(format!("{path}: image not loaded"));
        }
        self.by_path.insert(key, v);
        v
    }

    pub fn get(&mut self, path: &str) -> Option<usize> {
        let key = path.to_ascii_lowercase();
        if let Some(v) = self.by_path.get(&key) {
            return *v;
        }
        let v = match tmf_gbx::bitmap::load_bitmap(self.packs, path) {
            Ok(img) => match to_rgba(&img) {
                Some(rgba) => {
                    self.images.push(rgba);
                    Some(self.images.len() - 1)
                }
                None => {
                    self.errors.push(format!("{path}: format {:?}", img.format));
                    None
                }
            },
            Err(e) => {
                self.errors.push(format!("{path}: {e}"));
                None
            }
        };
        self.by_path.insert(key, v);
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bc1_solid_block() {
        // c0 = pure red (0xf800), c1 = black, all indices 0.
        let block = [0x00, 0xf8, 0x00, 0x00, 0, 0, 0, 0];
        let mut px = [[0u8; 4]; 16];
        color_block(&block, &mut px, true);
        assert!(px.iter().all(|p| *p == [255, 0, 0, 255]));
    }

    #[test]
    fn bc3_alpha_endpoints() {
        let mut block = [0u8; 8];
        block[0] = 255;
        block[1] = 0;
        // index 1 for pixel 0 (alpha 0), index 0 for the rest.
        block[2] = 1;
        let mut px = [[0u8; 4]; 16];
        alpha_bc3(&block, &mut px);
        assert_eq!(px[0][3], 0);
        assert_eq!(px[1][3], 255);
    }
}
