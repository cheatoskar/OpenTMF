//! Our baked atlases on disk: same ZIP layout as TM's cache (`LightMapCache.Gbx` +
//! `LightMap0.dds`), so [`crate::find_cache_files`] / [`crate::load_zip`] read them unchanged.
//! Stored under `<tmf-paths cache>/lightmap-bake/v<BAKER_VERSION>/<uid>.<mood>.LightMap.zip`,
//! never next to the game's caches. The DDS is uncompressed A8R8G8B8 (2 mips), rows stored like
//! TM's (grid row 0 at the bottom); the loader flips it back.

use std::io::Write;
use std::path::{Path, PathBuf};

use tmf_scene::{RenderScene, RenderSceneExtras};

use crate::bake::{BAKER_VERSION, BakeParams, BakeStats, bake_scene};
use crate::cache::{CLASS_LIGHTMAP_CACHE, CacheInfo};
use crate::gbx::{Error, Result};
use crate::{Format, Lightmap, MapIdent, Texture};

/// Folder of the current baker version's atlases.
pub fn bake_dir() -> Option<PathBuf> {
    tmf_paths::cache_dir().map(|d| d.join("lightmap-bake").join(format!("v{BAKER_VERSION}")))
}

pub fn file_name(uid: &str, decoration: &str) -> String {
    file_name_sized(uid, decoration, crate::bake::ATLAS_SIZE)
}

/// Like TM's cache names, a non-standard atlas size is part of the name (`<uid>.4k.<mood>...`).
pub fn file_name_sized(uid: &str, decoration: &str, size: u32) -> String {
    let clean = |s: &str| s.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect::<String>();
    if size == crate::bake::ATLAS_SIZE {
        format!("{}.{}.LightMap.zip", clean(uid), clean(decoration))
    } else {
        format!("{}.{}k.{}.LightMap.zip", clean(uid), size / 1024, clean(decoration))
    }
}

/// Uncompressed `LightMapCache.Gbx` with chunk 0x06022007 (layout as [`CacheInfo::parse`]).
pub fn cache_gbx(c: &CacheInfo) -> Vec<u8> {
    let mut b = b"GBX".to_vec();
    let u = |b: &mut Vec<u8>, v: u32| b.extend_from_slice(&v.to_le_bytes());
    b.extend_from_slice(&6u16.to_le_bytes());
    b.extend_from_slice(b"BUUR");
    u(&mut b, CLASS_LIGHTMAP_CACHE);
    u(&mut b, 0); // user data
    u(&mut b, 1); // nodes
    u(&mut b, 0); // external refs
    u(&mut b, 0x0602_2007);
    u(&mut b, 3); // lookback version
    for s in [&c.map_uid, &c.decoration] {
        u(&mut b, 0x4000_0000);
        u(&mut b, s.len() as u32);
        b.extend_from_slice(s.as_bytes());
    }
    u(&mut b, c.maps.len() as u32);
    for m in &c.maps {
        for v in [m.cols, m.rows, m.used, m.outside_cols, m.outside_rows] {
            u(&mut b, v);
        }
    }
    u(&mut b, c.flag as u32);
    for v in c.params_u32 {
        u(&mut b, v);
    }
    for v in c.params_f32 {
        u(&mut b, v.to_bits());
    }
    for v in [c.sort_mode, c.alloc_mode, c.size, 0xFACA_DE01] {
        u(&mut b, v);
    }
    b
}

/// A8R8G8B8 DDS of an RGBA8 texture given in loaded orientation (flipped back here).
pub fn dds_rgba8(t: &Texture) -> Result<Vec<u8>> {
    if t.format != Format::Rgba8 {
        return Err(Error("dds_rgba8: RGBA8 expected".into()));
    }
    let mut t = t.clone();
    t.flip_vertical();
    let mut b = Vec::with_capacity(128 + t.mips.iter().map(Vec::len).sum::<usize>());
    let u = |b: &mut Vec<u8>, v: u32| b.extend_from_slice(&v.to_le_bytes());
    b.extend_from_slice(b"DDS ");
    u(&mut b, 124);
    u(&mut b, 0x1 | 0x2 | 0x4 | 0x1000 | 0x20000 | 0x8); // caps, height, width, pixelformat, mipcount, pitch
    u(&mut b, t.height);
    u(&mut b, t.width);
    u(&mut b, t.width * 4);
    u(&mut b, 0);
    u(&mut b, t.mips.len() as u32);
    b.extend_from_slice(&[0u8; 44]);
    u(&mut b, 32); // pixel format size
    u(&mut b, 0x41); // RGB | alpha pixels
    u(&mut b, 0);
    u(&mut b, 32);
    for m in [0x00ff_0000u32, 0x0000_ff00, 0x0000_00ff, 0xff00_0000] {
        u(&mut b, m);
    }
    u(&mut b, 0x1000 | 0x8 | 0x40_0000); // texture, complex, mipmap
    b.extend_from_slice(&[0u8; 16]);
    debug_assert_eq!(b.len(), 128);
    for m in &t.mips {
        for p in m.as_chunks::<4>().0 {
            b.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
        }
    }
    Ok(b)
}

pub fn write_zip(path: &Path, cache: &CacheInfo, atlas: &Texture) -> Result<()> {
    let e = |e: &dyn std::fmt::Display| Error(format!("{}: {e}", path.display()));
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|x| e(&x))?;
    }
    let tmp = path.with_extension("zip.tmp");
    {
        let f = std::fs::File::create(&tmp).map_err(|x| e(&x))?;
        let mut z = zip::ZipWriter::new(std::io::BufWriter::new(f));
        let opt = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .compression_level(Some(1));
        z.start_file("LightMapCache.Gbx", opt).map_err(|x| e(&x))?;
        z.write_all(&cache_gbx(cache)).map_err(|x| e(&x))?;
        z.start_file("LightMap0.dds", opt).map_err(|x| e(&x))?;
        z.write_all(&dds_rgba8(atlas)?).map_err(|x| e(&x))?;
        z.finish().map_err(|x| e(&x))?;
    }
    std::fs::rename(&tmp, path).map_err(|x| e(&x))
}

/// Map identity (UID, environment, mood) of a `.Challenge.Gbx` or `.Replay.Gbx`.
pub fn ident_for_file(map_file: &Path) -> Result<MapIdent> {
    let bytes = std::fs::read(map_file).map_err(|e| Error(format!("{}: {e}", map_file.display())))?;
    if map_file.to_string_lossy().to_ascii_lowercase().ends_with(".replay.gbx") {
        crate::map_ident(&crate::challenge_from_replay(&bytes)?)
    } else {
        crate::map_ident(&bytes)
    }
}

/// Our baked atlas for a map, if one exists for the current baker version.
pub fn load_baked(ident: &MapIdent, dir: &Path) -> Option<Lightmap> {
    load_baked_min(ident, dir, 0)
}

/// [`load_baked`], only an atlas of at least `min_size` pixels (a higher quality was asked for).
pub fn load_baked_min(ident: &MapIdent, dir: &Path, min_size: u32) -> Option<Lightmap> {
    let f = crate::find_cache_files(&[dir.to_path_buf()], &ident.uid, &ident.decoration)
        .into_iter()
        .find(|f| f.info.size >= min_size)?;
    crate::load_zip(ident.clone(), &f.path, f.info).ok()
}

/// Baked lightmap of a map: from `dir` if baked before, else baked now and stored there
/// (`dir = None`: [`bake_dir`]). The result feeds [`crate::prepare::prepare`] like a game cache.
pub fn bake_for_map(
    scene: &RenderScene,
    extras: &RenderSceneExtras,
    ident: &MapIdent,
    params: &BakeParams,
    dir: Option<&Path>,
) -> Result<(Lightmap, Option<BakeStats>)> {
    if crate::original_has_no_lightmap(extras) {
        return Err(Error(crate::prepare::Fallback::NoLightmapInOriginal.to_string()));
    }
    let dir = dir.map(Path::to_path_buf).or_else(bake_dir);
    if let Some(lm) = dir.as_deref().and_then(|d| load_baked_min(ident, d, params.size)) {
        return Ok((lm, None));
    }
    let out = bake_scene(scene, extras, &ident.uid, &ident.decoration, params).map_err(Error)?;
    if out.stats.texels == 0 {
        return Err(Error(format!("{}: no lightmap receivers in the scene", ident.name)));
    }
    // Compressing and writing 16+ MB takes longer than the bake on a fast GPU; the caller has the
    // atlas in memory already, so the file is written in the background.
    let source = match &dir {
        Some(d) => {
            let p = d.join(file_name_sized(&ident.uid, &ident.decoration, out.cache.size));
            let (path, cache, atlas) = (p.clone(), out.cache.clone(), out.atlas.clone());
            std::thread::Builder::new()
                .name("lightmap-write".into())
                .spawn(move || {
                    if let Err(e) = write_zip(&path, &cache, &atlas) {
                        eprintln!("Lightmap bake: {}", e.0);
                    }
                })
                .map_err(|e| Error(e.to_string()))?;
            p
        }
        None => PathBuf::new(),
    };
    Ok((Lightmap { ident: ident.clone(), cache: out.cache, atlas: out.atlas, source }, Some(out.stats)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::CacheMap;

    #[test]
    fn zip_roundtrip_through_the_cache_loader() {
        let cache = CacheInfo {
            map_uid: "AbC123".into(),
            decoration: "Day".into(),
            maps: vec![CacheMap { cols: 3, rows: 2, used: 5, outside_cols: 0, outside_rows: 0 }],
            flag: true,
            params_u32: [crate::bake::BAKED_MARKER, BAKER_VERSION, 16],
            params_f32: [1.0, 300.0],
            sort_mode: 1,
            alloc_mode: 2,
            size: 8,
        };
        let mut px = vec![0u8; 8 * 8 * 4];
        px[0] = 200; // row 0 (= atlas v 0) red at x 0
        px[(7 * 8 + 1) * 4 + 1] = 100;
        let atlas = Texture { width: 8, height: 8, format: Format::Rgba8, mips: vec![px.clone(), vec![7u8; 4 * 4 * 4]] };
        let dir = std::env::temp_dir().join(format!("tmf-lightmap-bake-test-{}", std::process::id()));
        let path = dir.join(file_name("AbC123", "Day"));
        write_zip(&path, &cache, &atlas).unwrap();
        let ident = MapIdent {
            uid: "AbC123".into(),
            environment: "Stadium".into(),
            author: String::new(),
            name: "t".into(),
            decoration: "day".into(),
        };
        let lm = load_baked(&ident, &dir).expect("found");
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(lm.cache, cache);
        assert_eq!(lm.atlas.format, Format::Rgba8);
        assert_eq!(lm.atlas.mips.len(), 2);
        assert_eq!(lm.atlas.mips[0], px);
    }
}
