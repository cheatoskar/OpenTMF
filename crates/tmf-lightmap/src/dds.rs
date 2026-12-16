//! Read DDS (DXT1 and uncompressed 32-bit BGRA), decode BC1 and flip vertically.

use crate::gbx::{Result, err};

/// Pixel format of the atlas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// BC1/DXT1, 8 bytes per 4x4 block (wgpu `Bc1RgbaUnorm`).
    Bc1,
    /// 8 bits per channel, order R, G, B, A.
    Rgba8,
}

/// A texture with mip levels.
#[derive(Debug, Clone)]
pub struct Texture {
    pub width: u32,
    pub height: u32,
    pub format: Format,
    /// Mip levels, level 0 first. BC1: block rows from top to bottom.
    pub mips: Vec<Vec<u8>>,
}

fn le32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

fn bc1_level_size(w: u32, h: u32) -> usize {
    (w.div_ceil(4) * h.div_ceil(4) * 8) as usize
}

impl Texture {
    /// Reads a DDS file (DXT1 or A8R8G8B8/X8R8G8B8).
    pub fn parse_dds(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < 128 || &bytes[0..4] != b"DDS " {
            return err("not a DDS file");
        }
        let height = le32(bytes, 12);
        let width = le32(bytes, 16);
        let mip_count = le32(bytes, 28).max(1);
        let pf_flags = le32(bytes, 80);
        let fourcc = &bytes[84..88];
        let bits = le32(bytes, 88);
        let mut off = 128;
        let mut mips = Vec::new();
        let (mut w, mut h) = (width, height);
        let format = if pf_flags & 4 != 0 && fourcc == b"DXT1" {
            Format::Bc1
        } else if pf_flags & 0x40 != 0 && bits == 32 {
            Format::Rgba8
        } else {
            return err(format!(
                "DDS format not supported (Flags {pf_flags:#x}, FourCC {:?})",
                String::from_utf8_lossy(fourcc)
            ));
        };
        for _ in 0..mip_count {
            let n = match format {
                Format::Bc1 => bc1_level_size(w, h),
                Format::Rgba8 => (w * h * 4) as usize,
            };
            if off + n > bytes.len() {
                break;
            }
            let mut level = bytes[off..off + n].to_vec();
            if format == Format::Rgba8 {
                // BGRA -> RGBA (masks are not evaluated; TM writes A8R8G8B8).
                for p in level.as_chunks_mut::<4>().0 {
                    p.swap(0, 2);
                }
            }
            mips.push(level);
            off += n;
            w = (w / 2).max(1);
            h = (h / 2).max(1);
        }
        if mips.is_empty() {
            return err("DDS without image data");
        }
        Ok(Self {
            width,
            height,
            format,
            mips,
        })
    }

    /// Size of a mip level.
    pub fn level_extent(&self, level: usize) -> (u32, u32) {
        ((self.width >> level).max(1), (self.height >> level).max(1))
    }

    /// Flips all mip levels vertically (row 0 becomes the last).
    ///
    /// BC1 is flipped losslessly at block level in place: swap block rows and reverse in
    /// each block the four index bytes (one pixel row per byte). Levels with height < 4
    /// are treated like levels 4 rows high (only affects the 1- and 2-pixel levels).
    pub fn flip_vertical(&mut self) {
        for level in 0..self.mips.len() {
            let (w, h) = self.level_extent(level);
            let data = &mut self.mips[level];
            match self.format {
                Format::Bc1 => {
                    let bw = w.div_ceil(4) as usize;
                    let bh = h.div_ceil(4) as usize;
                    let row = bw * 8;
                    for by in 0..bh / 2 {
                        let (top, bot) = data.split_at_mut((bh - 1 - by) * row);
                        let top_row = &mut top[by * row..(by + 1) * row];
                        let bot_row = &mut bot[..row];
                        for bx in 0..bw {
                            let a = &mut top_row[bx * 8..bx * 8 + 8];
                            let b = &mut bot_row[bx * 8..bx * 8 + 8];
                            for k in 0..4 {
                                std::mem::swap(&mut a[k], &mut b[k]);
                            }
                            for k in 0..4 {
                                let av = a[4 + k];
                                a[4 + k] = b[7 - k];
                                b[7 - k] = av;
                            }
                        }
                    }
                    if bh % 2 == 1 {
                        let mid = &mut data[(bh / 2) * row..(bh / 2 + 1) * row];
                        for bx in 0..bw {
                            let b = &mut mid[bx * 8..bx * 8 + 8];
                            b.swap(4, 7);
                            b.swap(5, 6);
                        }
                    }
                }
                Format::Rgba8 => {
                    let row = w as usize * 4;
                    let hh = h as usize;
                    for y in 0..hh / 2 {
                        let (a, b) = data.split_at_mut((hh - 1 - y) * row);
                        a[y * row..(y + 1) * row].swap_with_slice(&mut b[..row]);
                    }
                }
            }
        }
    }

    /// Mip level 0 as RGBA8.
    pub fn to_rgba8(&self) -> Vec<u8> {
        match self.format {
            Format::Rgba8 => self.mips[0].clone(),
            Format::Bc1 => decode_bc1(&self.mips[0], self.width, self.height),
        }
    }
}

fn rgb565(c: u16) -> [u32; 3] {
    let r = (c >> 11) as u32 & 31;
    let g = (c >> 5) as u32 & 63;
    let b = c as u32 & 31;
    [
        (r << 3) | (r >> 2),
        (g << 2) | (g >> 4),
        (b << 3) | (b >> 2),
    ]
}

/// Decodes one BC1 texel without allocating the whole image.
pub(crate) fn decode_bc1_texel(data: &[u8], width: u32, height: u32, x: u32, y: u32) -> [u8; 4] {
    if x >= width || y >= height {
        return [0; 4];
    }
    let bw = (width as usize).div_ceil(4);
    let (bx, by) = ((x as usize) / 4, (y as usize) / 4);
    let off = (by * bw + bx) * 8;
    if off + 8 > data.len() {
        return [0; 4];
    }
    let blk = &data[off..off + 8];
    let c0 = u16::from_le_bytes([blk[0], blk[1]]);
    let c1 = u16::from_le_bytes([blk[2], blk[3]]);
    let (px, py) = ((x as usize) & 3, (y as usize) & 3);
    let idx = (blk[4 + py] >> (2 * px)) & 3;
    let (a, b) = (rgb565(c0), rgb565(c1));
    match idx {
        0 => [a[0] as u8, a[1] as u8, a[2] as u8, 255],
        1 => [b[0] as u8, b[1] as u8, b[2] as u8, 255],
        2 => {
            if c0 > c1 {
                [((2 * a[0] + b[0]) / 3) as u8, ((2 * a[1] + b[1]) / 3) as u8, ((2 * a[2] + b[2]) / 3) as u8, 255]
            } else {
                [((a[0] + b[0]) / 2) as u8, ((a[1] + b[1]) / 2) as u8, ((a[2] + b[2]) / 2) as u8, 255]
            }
        }
        _ => {
            if c0 > c1 {
                [((a[0] + 2 * b[0]) / 3) as u8, ((a[1] + 2 * b[1]) / 3) as u8, ((a[2] + 2 * b[2]) / 3) as u8, 255]
            } else {
                [0, 0, 0, 0]
            }
        }
    }
}

/// Decodes BC1 (DXT1, with 1-bit alpha mode) to RGBA8.
pub fn decode_bc1(data: &[u8], width: u32, height: u32) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    let bw = w.div_ceil(4);
    let mut out = vec![0u8; w * h * 4];
    for (i, blk) in data.as_chunks::<8>().0.iter().enumerate() {
        let (bx, by) = (i % bw, i / bw);
        if by * 4 >= h {
            break;
        }
        let c0 = u16::from_le_bytes([blk[0], blk[1]]);
        let c1 = u16::from_le_bytes([blk[2], blk[3]]);
        let (a, b) = (rgb565(c0), rgb565(c1));
        let mut pal = [[0u8; 4]; 4];
        for k in 0..3 {
            pal[0][k] = a[k] as u8;
            pal[1][k] = b[k] as u8;
            if c0 > c1 {
                pal[2][k] = ((2 * a[k] + b[k]) / 3) as u8;
                pal[3][k] = ((a[k] + 2 * b[k]) / 3) as u8;
            } else {
                pal[2][k] = ((a[k] + b[k]) / 2) as u8;
                pal[3][k] = 0;
            }
        }
        pal[0][3] = 255;
        pal[1][3] = 255;
        pal[2][3] = 255;
        pal[3][3] = if c0 > c1 { 255 } else { 0 };
        for py in 0..4 {
            let bits = blk[4 + py];
            for px in 0..4 {
                let (x, y) = (bx * 4 + px, by * 4 + py);
                if x < w && y < h {
                    let idx = (bits >> (2 * px)) & 3;
                    out[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&pal[idx as usize]);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bc1_flip_matches_decoded_flip() {
        // 8x8 image from 4 blocks with different index patterns.
        let mut data = Vec::new();
        for i in 0..4u8 {
            data.extend_from_slice(&[0x00, 0xF8, 0x1F, 0x00, i, 0x1B, 0xE4, 0xFF - i]);
        }
        let mut t = Texture {
            width: 8,
            height: 8,
            format: Format::Bc1,
            mips: vec![data],
        };
        let before = t.to_rgba8();
        t.flip_vertical();
        let after = t.to_rgba8();
        for y in 0..8 {
            assert_eq!(
                &after[y * 32..y * 32 + 32],
                &before[(7 - y) * 32..(7 - y) * 32 + 32]
            );
        }
        for y in 0..8u32 {
            for x in 0..8u32 {
                let o = (y as usize * 8 + x as usize) * 4;
                assert_eq!(decode_bc1_texel(&t.mips[0], 8, 8, x, y), &after[o..o + 4]);
            }
        }
    }

    #[test]
    fn bc1_odd_block_rows_flip_in_place() {
        // 4×12 image = 1×3 blocks (odd block row count exercises the middle row).
        let data = vec![
            0x00, 0xF8, 0x1F, 0x00, 0x01, 0x02, 0x03, 0x04,
            0x1F, 0x00, 0x00, 0xF8, 0x10, 0x20, 0x30, 0x40,
            0xE0, 0x07, 0x00, 0x00, 0xAA, 0xBB, 0xCC, 0xDD,
        ];
        let mut t = Texture { width: 4, height: 12, format: Format::Bc1, mips: vec![data] };
        let before = t.to_rgba8();
        t.flip_vertical();
        let after = t.to_rgba8();
        for y in 0..12 {
            assert_eq!(&after[y * 16..y * 16 + 16], &before[(11 - y) * 16..(11 - y) * 16 + 16]);
        }
    }
}
