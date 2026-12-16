//! Bring image files from the paks (DDS, TGA, JPG, PNG) into a GPU-suitable format.
//!
//! BCn data (DXT1/3/5) stays raw, so it can go straight to the GPU as `Bc1/2/3RgbaUnorm`.
//! All other formats are converted to RGBA8.

use ddsfile::{Caps2, Dds, PixelFormatFlags};

use crate::{Error, Result};

/// Pixel format of an [`Image`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Format {
    /// DXT1 (4 bpp, 8 Byte je 4×4-Block).
    Bc1,
    /// DXT2/DXT3 (16 Byte je Block).
    Bc2,
    /// DXT4/DXT5 (16 Byte je Block).
    Bc3,
    /// ATI1 / BC4 (8 Byte je Block).
    Bc4,
    /// ATI2 / BC5 (16 Byte je Block).
    Bc5,
    /// 8 bits per channel, order R, G, B, A.
    Rgba8,
}

impl Format {
    /// Bytes per 4x4 block for BCn, `None` for uncompressed formats.
    pub fn block_bytes(self) -> Option<usize> {
        match self {
            Format::Bc1 | Format::Bc4 => Some(8),
            Format::Bc2 | Format::Bc3 | Format::Bc5 => Some(16),
            Format::Rgba8 => None,
        }
    }

    /// Byte size of a mip level.
    pub fn level_size(self, width: u32, height: u32) -> usize {
        let (w, h) = (width.max(1) as usize, height.max(1) as usize);
        match self.block_bytes() {
            Some(b) => w.div_ceil(4) * h.div_ceil(4) * b,
            None => w * h * 4,
        }
    }
}

/// A decoded image.
#[derive(Debug, Clone)]
pub struct Image {
    pub format: Format,
    pub width: u32,
    pub height: u32,
    /// Mip levels. For cube maps face by face: `mips[face * mip_levels + level]`,
    /// face order +X, -X, +Y, -Y, +Z, -Z (as in DDS and wgpu).
    pub mips: Vec<Vec<u8>>,
    pub cube: bool,
    /// Origin, e.g. `DDS DXT1` or `TGA`.
    pub source: String,
}

impl Image {
    /// Mip levels per face.
    pub fn mip_levels(&self) -> usize {
        if self.cube {
            self.mips.len() / 6
        } else {
            self.mips.len()
        }
    }

    /// Number of faces/layers (1 or 6).
    pub fn layers(&self) -> u32 {
        if self.cube { 6 } else { 1 }
    }
}

/// Detects the file format from the first bytes.
pub fn sniff(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"DDS ") {
        "DDS"
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        "JPG"
    } else if bytes.starts_with(b"\x89PNG") {
        "PNG"
    } else if bytes.starts_with(b"BM") {
        "BMP"
    } else if bytes.starts_with(b"GBX") {
        "GBX"
    } else if bytes.starts_with(b"BIK") {
        "BIK"
    } else if bytes.len() >= 18 && matches!(bytes[2], 1 | 2 | 3 | 9 | 10 | 11) && bytes[1] <= 1 {
        "TGA"
    } else {
        "?"
    }
}

/// Decodes an image file (DDS raw, otherwise to RGBA8).
pub fn decode_image(bytes: &[u8]) -> Result<Image> {
    match sniff(bytes) {
        "DDS" => decode_dds(bytes),
        "BIK" => Err(Error::Unsupported("Bink video as texture".into())),
        kind => {
            let fmt = match kind {
                "JPG" => image::ImageFormat::Jpeg,
                "PNG" => image::ImageFormat::Png,
                "BMP" => image::ImageFormat::Bmp,
                "TGA" => image::ImageFormat::Tga,
                _ => {
                    return Err(Error::Image(format!(
                        "unknown image format {:02x?}",
                        &bytes[..bytes.len().min(4)]
                    )));
                }
            };
            let img = image::load_from_memory_with_format(bytes, fmt)
                .map_err(|e| Error::Image(format!("{kind}: {e}")))?
                .to_rgba8();
            let (width, height) = img.dimensions();
            Ok(Image {
                format: Format::Rgba8,
                width,
                height,
                mips: vec![img.into_raw()],
                cube: false,
                source: kind.to_string(),
            })
        }
    }
}

fn fourcc_str(v: u32) -> String {
    let b = v.to_le_bytes();
    if b.iter().all(|c| c.is_ascii_graphic()) {
        String::from_utf8_lossy(&b).into_owned()
    } else {
        format!("0x{v:x}")
    }
}

/// Description of the DDS pixel format (for the statistics).
pub fn dds_format_name(bytes: &[u8]) -> Result<String> {
    let dds = Dds::read(bytes).map_err(|e| Error::Image(format!("DDS: {e}")))?;
    let pf = &dds.header.spf;
    let cube = if dds.header.caps2.contains(Caps2::CUBEMAP) {
        " Cube"
    } else if dds.header.depth.unwrap_or(1) > 1 {
        " Volume"
    } else {
        ""
    };
    Ok(match &pf.fourcc {
        Some(f) => format!("{}{cube}", fourcc_str(f.0)),
        None => format!(
            "{}{} {}bit{cube}",
            if pf.flags.contains(PixelFormatFlags::LUMINANCE) {
                "L"
            } else {
                "RGB"
            },
            if pf.a_bit_mask.unwrap_or(0) != 0 {
                "A"
            } else {
                ""
            },
            pf.rgb_bit_count.unwrap_or(0)
        ),
    })
}

fn decode_dds(bytes: &[u8]) -> Result<Image> {
    let dds = Dds::read(bytes).map_err(|e| Error::Image(format!("DDS: {e}")))?;
    let h = &dds.header;
    let width = h.width;
    let height = h.height;
    if h.depth.unwrap_or(1) > 1 {
        return Err(Error::Image("DDS volume texture not supported".into()));
    }
    let cube = h.caps2.contains(Caps2::CUBEMAP);
    let layers = if cube { 6 } else { 1 };
    let levels = h.mip_map_count.unwrap_or(1).max(1) as usize;
    let pf = &h.spf;

    let (format, convert): (Format, Option<PixelConv>) = match pf.fourcc.as_ref().map(|f| f.0) {
        Some(f) => {
            let fmt = match &f.to_le_bytes() {
                b"DXT1" => Format::Bc1,
                b"DXT2" | b"DXT3" => Format::Bc2,
                b"DXT4" | b"DXT5" => Format::Bc3,
                b"ATI1" | b"BC4U" => Format::Bc4,
                b"ATI2" | b"BC5U" => Format::Bc5,
                _ => {
                    return Err(Error::Image(format!(
                        "DDS FourCC {} not supported",
                        fourcc_str(f)
                    )));
                }
            };
            (fmt, None)
        }
        None => (Format::Rgba8, Some(PixelConv::from_dds(pf)?)),
    };
    let src_level_size = |w: u32, hgt: u32| -> usize {
        match &convert {
            None => format.level_size(w, hgt),
            Some(c) => w.max(1) as usize * hgt.max(1) as usize * c.bytes,
        }
    };

    let data = &dds.data;
    let mut off = 0usize;
    let mut mips = Vec::with_capacity(layers * levels);
    for _layer in 0..layers {
        for level in 0..levels {
            let w = (width >> level).max(1);
            let hh = (height >> level).max(1);
            let n = src_level_size(w, hh);
            let Some(src) = data.get(off..off + n) else {
                // Some files declare more mip levels than there is data.
                if level > 0 && !cube {
                    break;
                }
                return Err(Error::Image(format!(
                    "DDS data too short (level {level}, needs {n} at {off}, has {})",
                    data.len()
                )));
            };
            off += n;
            mips.push(match &convert {
                None => src.to_vec(),
                Some(c) => c.convert(src),
            });
        }
    }
    let source = format!("DDS {}", dds_format_name(bytes).unwrap_or_default());
    Ok(Image {
        format,
        width,
        height,
        mips,
        cube,
        source,
    })
}

/// Conversion of an uncompressed DDS pixel format to RGBA8 via the bit masks.
struct PixelConv {
    bytes: usize,
    masks: [u32; 4],
    luminance: bool,
}

impl PixelConv {
    fn from_dds(pf: &ddsfile::PixelFormat) -> Result<Self> {
        let bits = pf.rgb_bit_count.unwrap_or(0);
        if !matches!(bits, 8 | 16 | 24 | 32) {
            return Err(Error::Image(format!(
                "DDS with {bits} bits/pixel not supported"
            )));
        }
        let alpha = pf.flags.contains(PixelFormatFlags::ALPHA_PIXELS)
            || pf.flags.contains(PixelFormatFlags::ALPHA);
        Ok(Self {
            bytes: bits as usize / 8,
            masks: [
                pf.r_bit_mask.unwrap_or(0),
                pf.g_bit_mask.unwrap_or(0),
                pf.b_bit_mask.unwrap_or(0),
                if alpha { pf.a_bit_mask.unwrap_or(0) } else { 0 },
            ],
            luminance: pf.flags.contains(PixelFormatFlags::LUMINANCE),
        })
    }

    fn channel(v: u32, mask: u32, default: u8) -> u8 {
        if mask == 0 {
            return default;
        }
        let shift = mask.trailing_zeros();
        let max = mask >> shift;
        let x = (v & mask) >> shift;
        ((x * 255 + max / 2) / max) as u8
    }

    fn convert(&self, src: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(src.len() / self.bytes * 4);
        for px in src.chunks_exact(self.bytes) {
            let mut v = 0u32;
            for (i, b) in px.iter().enumerate() {
                v |= u32::from(*b) << (8 * i);
            }
            let [rm, gm, bm, am] = self.masks;
            if self.luminance {
                let l = Self::channel(v, rm, 255);
                out.extend_from_slice(&[l, l, l, Self::channel(v, am, 255)]);
            } else if rm == 0 && gm == 0 && bm == 0 {
                // pure alpha (A8)
                out.extend_from_slice(&[255, 255, 255, Self::channel(v, am, 255)]);
            } else {
                out.extend_from_slice(&[
                    Self::channel(v, rm, 0),
                    Self::channel(v, gm, 0),
                    Self::channel(v, bm, 0),
                    Self::channel(v, am, 255),
                ]);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dds_header(
        fourcc: Option<&[u8; 4]>,
        w: u32,
        h: u32,
        mips: u32,
        rgb: Option<(u32, [u32; 4])>,
    ) -> Vec<u8> {
        let mut v = b"DDS ".to_vec();
        let u = |v: &mut Vec<u8>, x: u32| v.extend_from_slice(&x.to_le_bytes());
        u(&mut v, 124);
        u(
            &mut v,
            0x0002_1007 | if fourcc.is_some() { 0x8_0000 } else { 0x8 },
        );
        u(&mut v, h);
        u(&mut v, w);
        u(&mut v, 0); // pitch / linear size
        u(&mut v, 0); // depth
        u(&mut v, mips);
        for _ in 0..11 {
            u(&mut v, 0);
        }
        // pixel format
        u(&mut v, 32);
        match (fourcc, rgb) {
            (Some(f), _) => {
                u(&mut v, 0x4);
                v.extend_from_slice(f);
                for _ in 0..5 {
                    u(&mut v, 0);
                }
            }
            (None, Some((bits, m))) => {
                u(&mut v, 0x41);
                u(&mut v, 0);
                u(&mut v, bits);
                for x in m {
                    u(&mut v, x);
                }
            }
            _ => unreachable!(),
        }
        u(&mut v, 0x1000 | if mips > 1 { 0x40_0008 } else { 0 });
        for _ in 0..4 {
            u(&mut v, 0);
        }
        assert_eq!(v.len(), 128);
        v
    }

    #[test]
    fn dds_dxt1_stays_raw_with_mips() {
        let mut f = dds_header(Some(b"DXT1"), 8, 4, 3, None);
        // 8x4 -> 2 blocks, 4x2 -> 1 block, 2x1 -> 1 block
        f.extend(std::iter::repeat_n(0xab, 16 + 8 + 8));
        let img = decode_image(&f).unwrap();
        assert_eq!(img.format, Format::Bc1);
        assert_eq!((img.width, img.height), (8, 4));
        assert_eq!(
            img.mips.iter().map(Vec::len).collect::<Vec<_>>(),
            [16, 8, 8]
        );
        assert!(!img.cube);
    }

    #[test]
    fn dds_a8r8g8b8_to_rgba() {
        let mut f = dds_header(
            None,
            1,
            1,
            1,
            Some((32, [0x00ff_0000, 0x0000_ff00, 0x0000_00ff, 0xff00_0000])),
        );
        f.extend_from_slice(&[0x30, 0x20, 0x10, 0x80]); // B G R A
        let img = decode_image(&f).unwrap();
        assert_eq!(img.format, Format::Rgba8);
        assert_eq!(img.mips[0], [0x10, 0x20, 0x30, 0x80]);
    }

    #[test]
    fn dds_r5g6b5_to_rgba() {
        let mut f = dds_header(None, 1, 1, 1, Some((16, [0xf800, 0x07e0, 0x001f, 0])));
        f.extend_from_slice(&0xf800u16.to_le_bytes());
        let img = decode_image(&f).unwrap();
        assert_eq!(img.mips[0], [255, 0, 0, 255]);
    }

    #[test]
    fn tga_uncompressed() {
        // 1x1 TGA, 32 bit BGRA
        let mut f = vec![0u8, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 32, 8];
        f.extend_from_slice(&[0x30, 0x20, 0x10, 0x80]);
        let img = decode_image(&f).unwrap();
        assert_eq!(img.format, Format::Rgba8);
        assert_eq!(img.mips[0], [0x10, 0x20, 0x30, 0x80]);
    }

    #[test]
    fn level_sizes() {
        assert_eq!(Format::Bc1.level_size(1, 1), 8);
        assert_eq!(Format::Bc3.level_size(256, 128), 64 * 32 * 16);
        assert_eq!(Format::Rgba8.level_size(3, 2), 24);
    }
}
