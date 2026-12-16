//! `LightMapCache.Gbx` (class `CHmsPackLightMapCache`, 0x06022000).
//!
//! Established from the `CHmsPackLightMapCache` chunk and the C15-Speed file:
//! chunk 0x06022007 = Id challenge UID, Id decoration (mood), list `SMap` (5 x u32 each),
//! bool, u32, u32, u32, f32, f32 (quality parameters), u32 SortMode, u32 AllocMode, u32 size.
//! `SMap` = (columns, rows, used cells, outside columns, outside rows); the game validates the cache
//! against the grid of its allocator.

use crate::gbx::{Gbx, Reader, Result, err};

/// Class ID of `CHmsPackLightMapCache`.
pub const CLASS_LIGHTMAP_CACHE: u32 = 0x0602_2000;

/// Grid of the atlas as used when it was computed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheMap {
    /// Cells per row (`BlockPerMap.x`).
    pub cols: u32,
    /// Rows (`BlockPerMap.y`).
    pub rows: u32,
    /// Allocated cells without the outside block (`UsedBlockCount`).
    pub used: u32,
    /// Size of the outside block (stadium shell) in cells (`OutsideBlockCount`).
    pub outside_cols: u32,
    pub outside_rows: u32,
}

/// Content of `LightMapCache.Gbx`.
#[derive(Debug, Clone, PartialEq)]
pub struct CacheInfo {
    /// UID of the map (`IdChallenge`).
    pub map_uid: String,
    /// Decoration/mood, e.g. `Sunset` (`IdDecoration`).
    pub decoration: String,
    pub maps: Vec<CacheMap>,
    /// Unnamed parameters (probably quality: LPntQ/LAmbQ/LDirQ, exponents); C15: false, 1, 25, 25, 0.8, 1.25.
    pub flag: bool,
    pub params_u32: [u32; 3],
    pub params_f32: [f32; 2],
    /// Must be 1 (otherwise "SortMode has changed").
    pub sort_mode: u32,
    /// Must be >= 2 (otherwise "AllocMode has changed").
    pub alloc_mode: u32,
    /// Edge length of the atlas in pixels (2048 at default quality).
    pub size: u32,
}

impl CacheInfo {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let g = Gbx::parse(bytes)?;
        if g.class_id != CLASS_LIGHTMAP_CACHE {
            return err(format!(
                "not a LightMapCache file (class {:08X})",
                g.class_id
            ));
        }
        let mut r = Reader::new(&g.body);
        let mut info = None;
        loop {
            if r.remaining() < 4 {
                break;
            }
            let id = r.u32()?;
            match id {
                0xFACA_DE01 => break,
                0x0602_2005..=0x0602_2007 => {
                    let map_uid = r.id()?;
                    let decoration = r.id()?;
                    let n = r.u32()?;
                    if n > 64 {
                        return err(format!("{n} lightmap pages implausible"));
                    }
                    if id == 0x0602_2005 || id == 0x0602_2006 {
                        // `ArchiveMapsOld`: format not checked.
                        return err(format!("old cache format {id:08X} not supported"));
                    }
                    let mut maps = Vec::new();
                    for _ in 0..n {
                        maps.push(CacheMap {
                            cols: r.u32()?,
                            rows: r.u32()?,
                            used: r.u32()?,
                            outside_cols: r.u32()?,
                            outside_rows: r.u32()?,
                        });
                    }
                    let flag = r.u32()? != 0;
                    let params_u32 = [r.u32()?, r.u32()?, r.u32()?];
                    let params_f32 = [r.f32()?, r.f32()?];
                    let sort_mode = r.u32()?;
                    let alloc_mode = r.u32()?;
                    let size = r.u32()?;
                    info = Some(CacheInfo {
                        map_uid,
                        decoration,
                        maps,
                        flag,
                        params_u32,
                        params_f32,
                        sort_mode,
                        alloc_mode,
                        size,
                    });
                }
                other => return err(format!("unknown cache chunk {other:08X}")),
            }
        }
        match info {
            Some(i) => Ok(i),
            None => err("LightMapCache without chunk 0x06022007"),
        }
    }

    /// First (in TMF only) atlas page.
    pub fn map(&self) -> Option<&CacheMap> {
        self.maps.first()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Body of C15-Speed (Sunset), rebuilt byte for byte, but uncompressed.
    fn c15_body() -> Vec<u8> {
        let mut b = Vec::new();
        let u = |b: &mut Vec<u8>, v: u32| b.extend_from_slice(&v.to_le_bytes());
        u(&mut b, 0x0602_2007);
        u(&mut b, 3);
        u(&mut b, 0x8000_0000);
        u(&mut b, 27);
        b.extend_from_slice(b"n4QZfCzSzwMxsY2ILHFUEEipjtg");
        u(&mut b, 0x4000_0000);
        u(&mut b, 6);
        b.extend_from_slice(b"Sunset");
        for v in [1, 49, 49, 2318, 6, 10, 0, 1, 25, 25] {
            u(&mut b, v);
        }
        u(&mut b, 0.8f32.to_bits());
        u(&mut b, 1.25f32.to_bits());
        for v in [1, 2, 2048, 0xFACA_DE01] {
            u(&mut b, v);
        }
        b
    }

    #[test]
    fn parses_c15_cache() {
        let body = c15_body();
        let mut f = b"GBX".to_vec();
        f.extend_from_slice(&6u16.to_le_bytes());
        f.extend_from_slice(b"BUUR");
        f.extend_from_slice(&CLASS_LIGHTMAP_CACHE.to_le_bytes());
        f.extend_from_slice(&0u32.to_le_bytes()); // user data
        f.extend_from_slice(&1u32.to_le_bytes()); // nodes
        f.extend_from_slice(&0u32.to_le_bytes()); // ext refs
        f.extend_from_slice(&body);
        let c = CacheInfo::parse(&f).unwrap();
        assert_eq!(c.map_uid, "n4QZfCzSzwMxsY2ILHFUEEipjtg");
        assert_eq!(c.decoration, "Sunset");
        assert_eq!(
            c.maps,
            vec![CacheMap {
                cols: 49,
                rows: 49,
                used: 2318,
                outside_cols: 6,
                outside_rows: 10
            }]
        );
        assert_eq!((c.sort_mode, c.alloc_mode, c.size), (1, 2, 2048));
    }
}
