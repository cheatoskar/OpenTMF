//! The game's mouse pointer. The original registers its window class with the cursor resource of the original executable
//! (`LoadImageW(.., IMAGE_CURSOR)` with the id from the application analysis of the original executable next to `RegisterClassExW`;
//! the exe holds one cursor group, id 149, a 32x32 4-bit arrow with the hotspot at 0,0). It is the system pointer
//! of the window, so menus, race menu and editor all show it. Read from the user's install at runtime.

use std::path::Path;

const RT_CURSOR: u32 = 1;
const RT_GROUP_CURSOR: u32 = 12;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CursorImage {
    pub rgba: Vec<u8>,
    pub width: u16,
    pub height: u16,
    pub hotspot: (u16, u16),
}

/// The cursor of the original executable in the game folder of `packs`.
pub fn load_game_cursor(packs: &Path) -> Option<CursorImage> {
    let exe = tmf_paths::child_ci(&tmf_paths::game_dir_of(packs), "TmForever.exe");
    first_cursor(&std::fs::read(exe).ok()?)
}

fn u16_at(d: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(o..o + 2)?.try_into().ok()?))
}

fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?))
}

/// The resource section of a PE image: (file offset of the resource root, rva of the root, sections).
struct Resources<'a> {
    data: &'a [u8],
    root: usize,
    sections: Vec<(u32, u32, u32)>,
}

impl<'a> Resources<'a> {
    fn parse(data: &'a [u8]) -> Option<Resources<'a>> {
        let pe = u32_at(data, 0x3c)? as usize;
        if data.get(pe..pe + 4)? != b"PE\0\0" {
            return None;
        }
        let n_sections = u16_at(data, pe + 6)? as usize;
        let opt = pe + 24;
        let opt_size = u16_at(data, pe + 20)? as usize;
        let dirs = match u16_at(data, opt)? {
            0x10b => opt + 96,
            0x20b => opt + 112,
            _ => return None,
        };
        let res_rva = u32_at(data, dirs + 2 * 8)?;
        let mut sections = Vec::with_capacity(n_sections);
        for i in 0..n_sections {
            let s = opt + opt_size + i * 40;
            sections.push((u32_at(data, s + 12)?, u32_at(data, s + 8)?.max(u32_at(data, s + 16)?), u32_at(data, s + 20)?));
        }
        let mut r = Resources { data, root: 0, sections };
        r.root = r.offset(res_rva)?;
        Some(r)
    }

    fn offset(&self, rva: u32) -> Option<usize> {
        self.sections.iter().find(|(va, size, _)| rva >= *va && rva < va + size).map(|(va, _, raw)| (rva - va + raw) as usize)
    }

    /// Entries (id or name offset, target) of the directory at `dir` (offset from the root).
    fn entries(&self, dir: usize) -> Option<Vec<(u32, u32)>> {
        let at = self.root + dir;
        let n = u16_at(self.data, at + 12)? as usize + u16_at(self.data, at + 14)? as usize;
        (0..n).map(|i| Some((u32_at(self.data, at + 16 + i * 8)?, u32_at(self.data, at + 20 + i * 8)?))).collect()
    }

    /// Data of the first language of resource `ty`/`id` (`None` = the first id).
    fn get(&self, ty: u32, id: Option<u32>) -> Option<&'a [u8]> {
        let (_, types) = self.entries(0)?.into_iter().find(|(n, _)| *n == ty)?;
        let (_, names) = self.entries((types & 0x7fff_ffff) as usize)?.into_iter().find(|(n, _)| id.is_none_or(|id| *n == id))?;
        let (_, leaf) = *self.entries((names & 0x7fff_ffff) as usize)?.first()?;
        let entry = self.root + leaf as usize;
        let (rva, size) = (u32_at(self.data, entry)?, u32_at(self.data, entry + 4)? as usize);
        let o = self.offset(rva)?;
        self.data.get(o..o + size)
    }
}

/// The first cursor of the first cursor group of a PE image.
pub fn first_cursor(exe: &[u8]) -> Option<CursorImage> {
    let res = Resources::parse(exe)?;
    let group = res.get(RT_GROUP_CURSOR, None)?;
    // NEWHEADER (6 bytes), then 14-byte entries whose last u16 is the RT_CURSOR id.
    if u16_at(group, 2)? != 2 || u16_at(group, 4)? == 0 {
        return None;
    }
    let id = u16_at(group, 6 + 12)?;
    let cur = res.get(RT_CURSOR, Some(u32::from(id)))?;
    let hotspot = (u16_at(cur, 0)?, u16_at(cur, 2)?);
    decode_dib(&cur[4..], hotspot)
}

/// A cursor DIB: BITMAPINFOHEADER, palette, XOR image, AND mask (height counts both images). Masked pixels are
/// transparent; the rare "inverted" pixels (mask set, colour not black) are drawn transparent too.
fn decode_dib(d: &[u8], hotspot: (u16, u16)) -> Option<CursorImage> {
    let hdr = u32_at(d, 0)? as usize;
    let w = u32_at(d, 4)? as usize;
    let h = (u32_at(d, 8)? as i32).unsigned_abs() as usize / 2;
    let bpp = u16_at(d, 14)? as usize;
    if w == 0 || h == 0 || w > 256 || h > 256 || !matches!(bpp, 1 | 4 | 8 | 24 | 32) {
        return None;
    }
    let colors = match u32_at(d, 32)? as usize {
        0 if bpp <= 8 => 1 << bpp,
        n if bpp <= 8 => n,
        _ => 0,
    };
    let pal = d.get(hdr..hdr + colors * 4)?;
    let xor_at = hdr + colors * 4;
    let stride = (w * bpp).div_ceil(32) * 4;
    let and_at = xor_at + stride * h;
    let astride = w.div_ceil(32) * 4;
    d.get(and_at..and_at + astride * h)?;
    let mut rgba = vec![0u8; w * h * 4];
    for y in 0..h {
        let row = h - 1 - y;
        for x in 0..w {
            let px = xor_at + row * stride;
            let (b, g, r, mut a) = match bpp {
                24 | 32 => {
                    let o = px + x * bpp / 8;
                    (d[o], d[o + 1], d[o + 2], if bpp == 32 { d[o + 3] } else { 255 })
                }
                _ => {
                    let bit = x * bpp;
                    let idx = (d[px + bit / 8] >> (8 - bpp - bit % 8)) & ((1 << bpp) - 1) as u8;
                    let c = pal.get(idx as usize * 4..idx as usize * 4 + 4)?;
                    (c[0], c[1], c[2], 255)
                }
            };
            if (d[and_at + row * astride + x / 8] >> (7 - x % 8)) & 1 == 1 {
                a = 0;
            }
            let o = (y * w + x) * 4;
            rgba[o..o + 4].copy_from_slice(&[r, g, b, a]);
        }
    }
    Some(CursorImage { rgba, width: w as u16, height: h as u16, hotspot })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 2x2 4-bit cursor: palette black/white, top-left white, bottom row masked.
    fn tiny_dib() -> Vec<u8> {
        let mut d = Vec::new();
        d.extend_from_slice(&40u32.to_le_bytes());
        d.extend_from_slice(&2u32.to_le_bytes());
        d.extend_from_slice(&4u32.to_le_bytes());
        d.extend_from_slice(&1u16.to_le_bytes());
        d.extend_from_slice(&4u16.to_le_bytes());
        d.extend_from_slice(&[0; 16]);
        d.extend_from_slice(&2u32.to_le_bytes());
        d.extend_from_slice(&[0; 4]);
        d.extend_from_slice(&[0, 0, 0, 0, 255, 255, 255, 0]);
        // XOR rows bottom-up: bottom row black, top row white then black.
        d.extend_from_slice(&[0x00, 0, 0, 0, 0x10, 0, 0, 0]);
        // AND rows bottom-up: bottom row masked, top row opaque.
        d.extend_from_slice(&[0xc0, 0, 0, 0, 0x00, 0, 0, 0]);
        d
    }

    #[test]
    fn dib_decodes_palette_and_mask() {
        let c = decode_dib(&tiny_dib(), (1, 0)).unwrap();
        assert_eq!((c.width, c.height, c.hotspot), (2, 2, (1, 0)));
        assert_eq!(&c.rgba[0..8], &[255, 255, 255, 255, 0, 0, 0, 255]);
        assert_eq!(c.rgba[11], 0);
        assert_eq!(c.rgba[15], 0);
    }

    #[test]
    #[ignore = "needs the game install"]
    fn game_cursor_is_the_32px_arrow_with_the_hotspot_at_the_tip() {
        let packs = tmf_paths::find_packs(None).expect("packs");
        let c = load_game_cursor(&packs).expect("cursor");
        assert_eq!((c.width, c.height, c.hotspot), (32, 32, (0, 0)));
        assert_eq!(c.rgba[3], 255, "the tip pixel is drawn");
    }
}
