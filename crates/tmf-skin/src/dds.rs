//! DDS container: reading (DXT1/3/5 and 32-bit uncompressed, all mip levels) and writing (DXT1/DXT5 with a full
//! mip chain, as in the game's skin files).

use crate::{Error, Result, Rgba8, bc};

const HEADER: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compression {
    Dxt1,
    Dxt5,
}

/// A decoded DDS: every mip level as RGBA8, level 0 first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dds {
    pub mips: Vec<Rgba8>,
    pub fourcc: [u8; 4],
}

impl Dds {
    pub fn base(&self) -> &Rgba8 {
        &self.mips[0]
    }
}

fn u32_at(b: &[u8], at: usize) -> Result<u32> {
    b.get(at..at + 4).map(|w| u32::from_le_bytes(w.try_into().unwrap())).ok_or_else(|| Error::Format("DDS truncated".into()))
}

pub fn read(bytes: &[u8]) -> Result<Dds> {
    if bytes.len() < HEADER || &bytes[..4] != b"DDS " {
        return Err(Error::Format("not a DDS file".into()));
    }
    let (height, width) = (u32_at(bytes, 12)?, u32_at(bytes, 16)?);
    let levels = u32_at(bytes, 28)?.max(1);
    let (pf_flags, fourcc) = (u32_at(bytes, 80)?, [bytes[84], bytes[85], bytes[86], bytes[87]]);
    if width == 0 || height == 0 || width > 16384 || height > 16384 {
        return Err(Error::Format(format!("DDS size {width}x{height}")));
    }
    let mut at = HEADER;
    let mut mips = Vec::new();
    for l in 0..levels.min(bc::mip_count(width, height)) {
        let (w, h) = ((width >> l).max(1), (height >> l).max(1));
        let (size, level) = if pf_flags & 4 != 0 {
            let (bc3, bytes_per_block) = match &fourcc {
                b"DXT1" => (false, 8),
                b"DXT5" => (true, 16),
                other => return Err(Error::Format(format!("DDS format {}", String::from_utf8_lossy(other)))),
            };
            let size = (w as usize).div_ceil(4) * (h as usize).div_ceil(4) * bytes_per_block;
            let data = bytes.get(at..at + size).ok_or_else(|| Error::Format("DDS truncated".into()))?;
            (size, bc::decode(data, w, h, bc3).ok_or_else(|| Error::Format("DDS block data".into()))?)
        } else {
            // 32-bit uncompressed with masks (A8R8G8B8 / A8B8G8R8).
            let (bits, rm, bm) = (u32_at(bytes, 88)?, u32_at(bytes, 92)?, u32_at(bytes, 100)?);
            if bits != 32 {
                return Err(Error::Format(format!("DDS {bits}-bit format")));
            }
            let size = (w * h * 4) as usize;
            let data = bytes.get(at..at + size).ok_or_else(|| Error::Format("DDS truncated".into()))?;
            let swap = rm == 0x00FF_0000 && bm == 0x0000_00FF;
            let mut out = data.to_vec();
            if swap {
                out.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
            }
            (size, Rgba8 { width: w, height: h, data: out })
        };
        at += size;
        mips.push(level);
    }
    Ok(Dds { mips, fourcc })
}

/// DDS with a full mip chain. DXT1 drops the alpha channel.
pub fn write(img: &Rgba8, compression: Compression) -> Vec<u8> {
    let bc3 = compression == Compression::Dxt5;
    let levels = bc::mip_count(img.width, img.height);
    let mut level = img.clone();
    let mut payload = Vec::new();
    let mut base_size = 0;
    for l in 0..levels {
        let data = bc::encode(&level, bc3);
        if l == 0 {
            base_size = data.len();
        }
        payload.extend_from_slice(&data);
        if l + 1 < levels {
            level = bc::half(&level);
        }
    }
    let mut out = Vec::with_capacity(HEADER + payload.len());
    out.extend_from_slice(b"DDS ");
    let put = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
    put(&mut out, 124);
    put(&mut out, 0x000A_1007);
    put(&mut out, img.height);
    put(&mut out, img.width);
    put(&mut out, base_size as u32);
    put(&mut out, 0);
    put(&mut out, levels);
    out.extend_from_slice(&[0; 44]);
    put(&mut out, 32);
    put(&mut out, 4);
    out.extend_from_slice(if bc3 { b"DXT5" } else { b"DXT1" });
    out.extend_from_slice(&[0; 20]);
    put(&mut out, 0x0040_1008);
    out.extend_from_slice(&[0; 16]);
    debug_assert_eq!(out.len(), HEADER);
    out.extend_from_slice(&payload);
    out
}
