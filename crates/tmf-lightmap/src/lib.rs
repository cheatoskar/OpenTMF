//! Precomputed lightmaps of TrackMania Nations/United Forever.
//!
//! Procedure for a map:
//! 1. [`load_for_map`]: find the cache ZIP via UID + mood, load `LightMap0.dds` (BC1, 2048², 2 mips)
//!    and `LightMapCache.Gbx` (grid of the atlas). The atlas is flipped vertically on the way,
//!    so that atlas UV (TM convention, row 0 = v 0) fits directly as a texture coordinate.
//! 2. [`alloc::allocate`]: from the list of lightmap blocks (one entry per corpus, data from the
//!    shim) compute the rectangle per block as TM does.
//!    Cross-check: `cols/rows/used` must match [`cache::CacheMap`].
//! 3. [`prepare::prepare`]: corpus data of the scene -> lightmap UV per mesh and atlas rectangle per
//!    instance, independent of the renderer.
//! 4. In the shader: `lm = textureSample(atlas, uv_lm * scale + offset).rgb` (formulas:
//!).
//!
//! Maps without a cache: [`bakefile::bake_for_map`] bakes an own atlas in the same layout
//! (stored under the tmf-paths cache, found as well by [`default_search_dirs`]).

pub mod alloc;
pub mod bake;
pub mod bakefile;
pub mod order;
mod material_encoding;
mod bvh;
pub mod cache;
pub mod corpus;
pub mod dds;
#[cfg(feature = "gpu")]
pub mod gpu;
#[cfg(feature = "gpu")]
mod gpu_atlas;
pub mod gbx;
pub mod locate;
pub mod prepare;
#[cfg(feature = "gpu")]
mod sight;
mod uv_set_table;
mod free;

use std::path::{Path, PathBuf};

pub use alloc::{LightmapBlock, Mapping, UvTransform, allocate, allocate_in_grid};
pub use cache::{CacheInfo, CacheMap};
pub use corpus::{Corpus, CorpusTable, coverage, coverage_above, instance_rects, original_has_no_lightmap, tile_count_from_uv};
pub use bake::{BakeLight, BakeOutput, BakeParams, Encoding, bake_scene};
pub use bakefile::bake_for_map;
pub use dds::{Format, Texture};
pub use free::FreeLight;
pub use gbx::{Error, Result};
pub use locate::{
    MapIdent, challenge_from_replay, default_search_dirs, find_cache_files, game_cache_dirs, map_ident,
};

/// Loaded lightmap atlas of a map.
#[derive(Debug, Clone)]
pub struct Lightmap {
    pub ident: MapIdent,
    pub cache: CacheInfo,
    /// BC1, already flipped: row 0 = atlas v 0 (so v = 0 at the top as in wgpu).
    pub atlas: Texture,
    pub source: PathBuf,
}

impl Lightmap {
    /// Atlas edge length in pixels.
    pub fn size(&self) -> u32 {
        self.atlas.width
    }

    /// Atlas rectangle per block as TM allocates it; checked against the grid from the cache.
    pub fn mapping(&self, blocks: &[LightmapBlock]) -> Mapping {
        let outside = self
            .cache
            .map()
            .map(|m| (m.outside_cols, m.outside_rows))
            .unwrap_or((0, 0));
        allocate(blocks, self.cache.size, outside)
    }

    /// Allocation in the cache's grid instead of the one implied by the block list.
    pub fn mapping_in_cache_grid(&self, blocks: &[LightmapBlock]) -> Mapping {
        let m = self.cache.map();
        let outside = m.map(|m| (m.outside_cols, m.outside_rows)).unwrap_or((0, 0));
        allocate_in_grid(blocks, self.cache.size, outside, m.map(|m| (m.cols, m.rows)))
    }

    /// `true` if the computed allocation matches the cache (same grid, same cell count).
    pub fn mapping_matches_cache(&self, m: &Mapping) -> bool {
        self.cache
            .map()
            .is_some_and(|c| c.cols == m.cols && c.rows == m.rows && c.used == m.used)
    }
}

/// Loads the lightmap of a map (`.Challenge.Gbx` bytes) from the search locations.
/// Several hits (different qualities): the largest atlas wins.
pub fn load_for_map(challenge_gbx: &[u8], search_dirs: &[PathBuf]) -> Result<Lightmap> {
    let ident = map_ident(challenge_gbx)?;
    load_for_ident(&ident, search_dirs)
}

/// Like [`load_for_map`], but for a `.Replay.Gbx` (takes the embedded map).
pub fn load_for_replay(replay_gbx: &[u8], search_dirs: &[PathBuf]) -> Result<Lightmap> {
    load_for_map(&challenge_from_replay(replay_gbx)?, search_dirs)
}

pub fn load_for_ident(ident: &MapIdent, search_dirs: &[PathBuf]) -> Result<Lightmap> {
    let files = find_cache_files(search_dirs, &ident.uid, &ident.decoration);
    let Some(f) = files.into_iter().next() else {
        return Err(Error(format!(
            "no lightmap for {} ({}, {}) in {:?}",
            ident.name, ident.uid, ident.decoration, search_dirs
        )));
    };
    load_zip(ident.clone(), &f.path, f.info)
}

pub(crate) fn load_timing_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("TMF_LOAD_TIMING").is_some_and(|v| !v.is_empty() && v != "0"))
}

/// Loads atlas and cache header from a particular ZIP.
pub fn load_zip(ident: MapIdent, path: &Path, cache: CacheInfo) -> Result<Lightmap> {
    let t0 = std::time::Instant::now();
    let dds = locate::read_zip_entry(path, "LightMap0.dds")?;
    let t_read = t0.elapsed();
    let t_parse0 = std::time::Instant::now();
    let mut atlas = Texture::parse_dds(&dds)?;
    let t_parse = t_parse0.elapsed();
    let t_flip0 = std::time::Instant::now();
    atlas.flip_vertical();
    let t_flip = t_flip0.elapsed();
    if load_timing_enabled() {
        println!(
            "[load-timing] lightmap::load_zip: {:.1} ms (read_dds {:.1} ms, parse_dds {:.1} ms, flip {:.1} ms)",
            t0.elapsed().as_secs_f64() * 1e3,
            t_read.as_secs_f64() * 1e3,
            t_parse.as_secs_f64() * 1e3,
            t_flip.as_secs_f64() * 1e3,
        );
    }
    Ok(Lightmap {
        ident,
        cache,
        atlas,
        source: path.to_path_buf(),
    })
}
