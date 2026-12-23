//! Cached atlas + the scene's corpus data -> lightmap UV per mesh and atlas rect per instance,
//! independent of the renderer (tmf-render and tmf-client convert the result to their types).
//!
//! Corpora, tile counts and the instance -> corpus map come from the shim
//! ([`RenderSceneExtras::corpora`]). Which texture coordinate set carries the lightmap UV is decided
//! by the shader (PreLightGen sampler), which the scene does not carry; it is picked per mesh from
//! all sets: the UVs must lie in the corpus' `[0, tiles] x [0, 1]`, and the set whose triangles land
//! on the most baked texels wins. Coverage only ranks the sets: night atlases are mostly black, so an
//! absolute threshold would drop correctly mapped instances. Only a forced mapping (grid mismatch,
//! diagnostics) still drops instances below [`MIN_COVERAGE`].

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rayon::prelude::*;
use tmf_scene::{RenderScene, RenderSceneExtras};

use crate::{CorpusTable, Lightmap, Texture};

/// Forced mappings only: instances whose lightmap texels are lit less than this are treated as
/// wrongly mapped.
pub const MIN_COVERAGE: f32 = 0.6;
const MAX_SAMPLED_TRIANGLES: usize = 256;
/// Instances per mesh used to choose its lightmap UV set.
const SET_PROBE_INSTANCES: usize = 4;
const UV_EPS: f32 = 0.01;
/// "Lit" thresholds for ranking UV sets: clearly lit first, any light as tie-break (night).
const LIT_CLEAR: u8 = 10;
const LIT_ANY: u8 = 0;

#[derive(Clone, Debug, PartialEq)]
pub enum Fallback {
    /// TM computes the atlas on first load; maps never loaded in TM have none.
    NoCache(String),
    /// The scene source does not say which instance belongs to which corpus.
    NoCorpusData,
    /// Every solid of the map has `PreLightGenTileCountU` 0: the original allocates no atlas (all
    /// environments except Stadium), so there is nothing to show.
    NoLightmapInOriginal,
    /// Computed grid differs from the cache: corpus list incomplete or tile counts wrong.
    GridMismatch { computed: (u32, u32, u32), cache: (u32, u32, u32) },
}

impl std::fmt::Display for Fallback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fallback::NoCache(e) => write!(f, "no precomputed lightmap in the cache ({e})"),
            Fallback::NoCorpusData => write!(f, "render scene without corpus mapping"),
            Fallback::NoLightmapInOriginal => {
                write!(f, "all solids have PreLightGenTileCountU = 0: the original allocates no lightmap atlas here")
            }
            Fallback::GridMismatch { computed, cache } => write!(
                f,
                "atlas allocation does not match the cache: computed {}x{} with {} cells, cache {}x{} with {}",
                computed.0, computed.1, computed.2, cache.0, cache.1, cache.2
            ),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub source: Option<PathBuf>,
    pub decoration: String,
    pub map_time: Duration,
    /// Atlas grid as computed (cols, rows, used cells).
    pub grid: (u32, u32, u32),
    pub instances_with_rect: usize,
    /// Instances that keep their rect (have a lightmap UV set; forced mappings: enough coverage).
    pub instances_mapped: usize,
    /// Meshes per chosen lightmap UV set (index = TEXCOORDn), and meshes in a corpus without a fitting set.
    pub meshes_per_set: Vec<usize>,
    pub meshes_without_set: usize,
    /// Corpus list does not reproduce the cache grid.
    pub grid_mismatch: Option<Fallback>,
    /// Grid mismatch without `allow_mismatch`: only the stadium shell got its (exact) rect.
    pub only_outside: bool,
}

/// Atlas and per-instance rects, ready for the renderer.
#[derive(Clone, Debug)]
pub struct Baked {
    /// As loaded: flipped, so v = 0 is the top row.
    pub atlas: Texture,
    /// `[scale_u, scale_v, offset_u, offset_v]` per scene instance; zero = unbaked lighting.
    pub instance_rects: Vec<[f32; 4]>,
    /// `AmbDirOccAsRedGreen` (Day/Sunrise): R = ambient, G = sun occlusion; else RGB light (Sunset/Night).
    pub amb_dir_occ: bool,
}

pub struct Prepared {
    /// Lightmap UV per mesh and vertex (uv1, else uv0, where no corpus data decides).
    pub mesh_uv: Vec<Vec<[f32; 2]>>,
    pub baked: Result<Baked, Fallback>,
    pub report: Report,
}

/// Loads the cached atlas for a `.Replay.Gbx` or `.Challenge.Gbx` file from `search_dirs`
/// (see [`crate::default_search_dirs`]).
pub fn load_for_file(map_file: &Path, search_dirs: &[PathBuf]) -> Result<Lightmap, Fallback> {
    let t0 = Instant::now();
    let bytes = std::fs::read(map_file).map_err(|e| Fallback::NoCache(format!("{}: {e}", map_file.display())))?;
    let t_read = t0.elapsed();
    let t_load0 = Instant::now();
    let r = if map_file.to_string_lossy().to_ascii_lowercase().ends_with(".replay.gbx") {
        crate::load_for_replay(&bytes, search_dirs)
    } else {
        crate::load_for_map(&bytes, search_dirs)
    };
    if crate::load_timing_enabled() {
        println!(
            "[load-timing] lightmap::load_for_file: {:.1} ms (read_map {:.1} ms, find+load {:.1} ms, ok={})",
            t0.elapsed().as_secs_f64() * 1e3,
            t_read.as_secs_f64() * 1e3,
            t_load0.elapsed().as_secs_f64() * 1e3,
            r.is_ok(),
        );
    }
    r.map_err(|e| Fallback::NoCache(e.0))
}

/// UV sets of a mesh without cloning when the shim list is present.
fn mesh_uv_sets<'a>(scene: &RenderScene, extras: Option<&'a RenderSceneExtras>, mesh: usize) -> Cow<'a, [Vec<[f32; 2]>]> {
    if let Some(sets) = extras.and_then(|e| e.mesh_uv_sets.get(mesh)).filter(|s| !s.is_empty()) {
        return Cow::Borrowed(sets.as_slice());
    }
    let uv0 = scene.meshes[mesh].vertices.iter().map(|v| v.uv0).collect();
    let uv1 = extras.and_then(|e| e.mesh_uv1.get(mesh)).and_then(|o| o.clone()).unwrap_or_default();
    Cow::Owned(vec![uv0, uv1])
}

fn default_mesh_uv(scene: &RenderScene, extras: Option<&RenderSceneExtras>, mesh: usize) -> Vec<[f32; 2]> {
    match extras.and_then(|e| e.mesh_uv1.get(mesh)).and_then(|o| o.as_ref()) {
        Some(uv1) => uv1.clone(),
        None => scene.meshes[mesh].vertices.iter().map(|v| v.uv0).collect(),
    }
}

/// UV sets of a mesh: the shim's full list, else uv0 and uv1.
pub fn uv_sets(scene: &RenderScene, extras: Option<&RenderSceneExtras>, mesh: usize) -> Vec<Vec<[f32; 2]>> {
    mesh_uv_sets(scene, extras, mesh).into_owned()
}

/// Lightmap UVs per mesh when no corpus data decides: uv1 where present, else uv0.
pub fn default_uvs(scene: &RenderScene, extras: Option<&RenderSceneExtras>) -> Vec<Vec<[f32; 2]>> {
    (0..scene.meshes.len()).map(|i| default_mesh_uv(scene, extras, i)).collect()
}

fn table_of(scene: &RenderScene, extras: &RenderSceneExtras) -> CorpusTable {
    if extras.corpora.iter().all(|c| c.tile_count_u.unwrap_or(0) == 0) {
        // No tile counts from the shim (non-Stadium): same estimate the baker used.
        CorpusTable::from_scene_with_tiles(extras, false, &crate::bake::estimate_tiles(scene, extras))
    } else {
        CorpusTable::from_scene(extras, false)
    }
}

/// The lightmap UVs [`prepare`] will pick for an own bake of this scene, before there is one: a scene loaded with them
/// takes the finished atlas without new vertices. `outside`: [`crate::BakeParams::outside`] of that bake.
pub fn planned_uvs(scene: &RenderScene, extras: &RenderSceneExtras, outside: (u32, u32)) -> Vec<Vec<[f32; 2]>> {
    let table = table_of(scene, extras);
    let mapping = crate::allocate(&table.blocks(), crate::bake::ATLAS_SIZE, outside);
    let mut rects = crate::instance_rects(&mapping, &table.instance_corpus);
    rects.resize(scene.instances.len(), [0.0; 4]);
    pick_sets(scene, Some(extras), &table, &rects, None).1.into_iter().map(|(_, uv)| uv).collect()
}

/// Corpus table from the scene's corpus data, or `table` (diagnostics: TSV) when given.
/// Grid mismatch: only the stadium shell keeps its rect, unless `allow_mismatch` (diagnostics: all
/// rects in the cache grid, minus instances that land on unlit texels).
pub fn prepare(
    lm: Result<Lightmap, Fallback>,
    scene: &RenderScene,
    extras: Option<&RenderSceneExtras>,
    table: Option<&CorpusTable>,
    allow_mismatch: bool,
) -> Prepared {
    let fallback = |f, report| Prepared { mesh_uv: default_uvs(scene, extras), baked: Err(f), report };
    let mut report = Report::default();
    if table.is_none() && extras.is_some_and(crate::original_has_no_lightmap) {
        return fallback(Fallback::NoLightmapInOriginal, report);
    }
    let lm = match lm {
        Ok(lm) => lm,
        Err(f) => return fallback(f, report),
    };
    report.source = Some(lm.source.clone());
    report.decoration = lm.cache.decoration.clone();
    let from_scene;
    let table = match (table, extras) {
        (Some(t), _) => t,
        (None, Some(e)) if !e.corpora.is_empty() => {
            // TM's cache mode counts every corpus with a tile count (no shader check).
            from_scene = table_of(scene, e);
            &from_scene
        }
        _ => return fallback(Fallback::NoCorpusData, report),
    };
    let t0 = Instant::now();
    let blocks = table.blocks();
    let mut mapping = lm.mapping(&blocks);
    report.grid = (mapping.cols, mapping.rows, mapping.used);
    let mut forced = false;
    if !lm.mapping_matches_cache(&mapping) {
        let cache = lm.cache.map().map(|c| (c.cols, c.rows, c.used)).unwrap_or_default();
        report.grid_mismatch =
            Some(Fallback::GridMismatch { computed: (mapping.cols, mapping.rows, mapping.used), cache });
        // In the cache grid the outside block's rect is exact whatever the other corpora are.
        mapping = lm.mapping_in_cache_grid(&blocks);
        forced = allow_mismatch;
        report.only_outside = !allow_mismatch;
        if report.only_outside && !table.corpora.iter().any(|c| c.outside) {
            let f = report.grid_mismatch.take().unwrap_or(Fallback::NoCorpusData);
            return fallback(f, report);
        }
    }
    let mut rects = crate::instance_rects(&mapping, &table.instance_corpus);
    rects.resize(scene.instances.len(), [0.0; 4]);
    if report.only_outside {
        for (r, c) in rects.iter_mut().zip(&table.instance_corpus) {
            if !c.is_some_and(|c| table.corpora[c as usize].outside) {
                *r = [0.0; 4];
            }
        }
    }

    let baked = crate::bake::is_baked(&lm.cache);
    let t_uv0 = Instant::now();
    let (by_mesh, per_mesh) = pick_sets(scene, extras, table, &rects, Some((&lm.atlas, baked)));

    let mut mesh_uv = Vec::with_capacity(per_mesh.len());
    let mut chosen = vec![false; scene.meshes.len()];
    for (mi, (picked, uv)) in per_mesh.into_iter().enumerate() {
        mesh_uv.push(uv);
        if by_mesh[mi].is_empty() {
            continue;
        }
        match picked {
            Some(k) => {
                chosen[mi] = true;
                if report.meshes_per_set.len() <= k {
                    report.meshes_per_set.resize(k + 1, 0);
                }
                report.meshes_per_set[k] += 1;
            }
            None => report.meshes_without_set += 1,
        }
    }

    let mut tris_cache: Vec<Option<Vec<[f32; 2]>>> = vec![None; scene.meshes.len()];
    for (i, inst) in scene.instances.iter().enumerate() {
        let rect = &mut rects[i];
        if rect[0] <= 0.0 {
            continue;
        }
        report.instances_with_rect += 1;
        let mi = inst.mesh as usize;
        if !chosen.get(mi).copied().unwrap_or(false) {
            *rect = [0.0; 4];
            continue;
        }
        if forced {
            let tris = tris_cache[mi].get_or_insert_with(|| sample_triangles(&mesh_uv[mi], &scene.meshes[mi].indices));
            if crate::corpus::coverage_above_texture(&lm.atlas, *rect, tris, 10) < MIN_COVERAGE {
                *rect = [0.0; 4];
                continue;
            }
        }
        report.instances_mapped += 1;
    }
    report.map_time = t0.elapsed();
    if crate::load_timing_enabled() {
        println!(
            "[load-timing] lightmap::prepare: {:.1} ms (alloc+rects {:.1} ms, uv_sets {:.1} ms)",
            report.map_time.as_secs_f64() * 1e3,
            t_uv0.duration_since(t0).as_secs_f64() * 1e3,
            t_uv0.elapsed().as_secs_f64() * 1e3,
        );
    }

    let amb_dir_occ = lm.cache.flag;
    Prepared { mesh_uv, baked: Ok(Baked { atlas: lm.atlas, instance_rects: rects, amb_dir_occ }), report }
}

/// Lightmapped instances per mesh, and per mesh the UV set of its lightmap with its UVs. `atlas`: the texture and whether
/// it is an own bake; `None`: an own bake still to come.
#[allow(clippy::type_complexity)]
fn pick_sets(
    scene: &RenderScene,
    extras: Option<&RenderSceneExtras>,
    table: &CorpusTable,
    rects: &[[f32; 4]],
    atlas: Option<(&crate::Texture, bool)>,
) -> (Vec<Vec<usize>>, Vec<(Option<usize>, Vec<[f32; 2]>)>) {
    let span = |inst: usize| -> u32 {
        table
            .instance_corpus
            .get(inst)
            .copied()
            .flatten()
            .map(|c| &table.corpora[c as usize])
            .map_or(1, |c| if c.outside { 1 } else { c.tile_count_u.max(1) })
    };
    let mut by_mesh: Vec<Vec<usize>> = vec![Vec::new(); scene.meshes.len()];
    for (i, inst) in scene.instances.iter().enumerate() {
        if rects[i][0] > 0.0
            && let Some(v) = by_mesh.get_mut(inst.mesh as usize)
        {
            v.push(i);
        }
    }

    let is_shell = |insts: &[usize]| !insts.is_empty() && insts.iter().all(|&i| table.instance_corpus[i].is_some_and(|c| table.corpora[c as usize].outside));
    let material_of = |i: usize| &scene.materials[scene.instances[i].material as usize].source_path;
    let baked_set = |mi: usize, insts: &[usize], sets: &[Vec<[f32; 2]>]| {
        let tiles = insts.iter().map(|&i| span(i)).max().unwrap_or(1);
        crate::bake::baked_uv_set(material_of(insts[0]), sets, &scene.meshes[mi].indices, scene.meshes[mi].vertices.len(), tiles)
    };
    // An own bake holds nothing but the grass in the shell's block. The other parts of the shell take the set that lies
    // on it, which is known without the atlas.
    let islands = match atlas {
        Some((_, false)) => None,
        _ => {
            let grass: Vec<(usize, usize, Vec<[f32; 2]>)> = by_mesh
                .iter()
                .enumerate()
                .filter(|(_, insts)| is_shell(insts) && crate::bake::writes_lightmap(material_of(insts[0]), true))
                .filter_map(|(mi, insts)| {
                    let sets = mesh_uv_sets(scene, extras, mi);
                    baked_set(mi, insts, &sets).map(|k| (mi, insts[0], sets[k].clone()))
                })
                .collect();
            let grass: Vec<_> = grass.iter().map(|(mi, i, uv)| (*mi, uv.as_slice(), rects[*i])).collect();
            Some(crate::bake::shell_islands(scene, &grass))
        }
    };

    let per_mesh: Vec<(Option<usize>, Vec<[f32; 2]>)> = by_mesh
        .par_iter()
        .enumerate()
        .map(|(mi, insts)| {
            if insts.is_empty() {
                return (None, default_mesh_uv(scene, extras, mi));
            }
            let mesh = &scene.meshes[mi];
            let sets = mesh_uv_sets(scene, extras, mi);
            let tiles = insts.iter().map(|&i| span(i)).max().unwrap_or(1);
            let own = |k: Option<usize>| k.map(|k| (k, (1.0, 1.0)));
            let shown = match (&islands, atlas) {
                (Some(t), _) => is_shell(insts).then_some(t),
                (None, a) => a.map(|a| a.0),
            };
            let best = if let Some(atlas) = shown {
                // A set that squeezes the mesh into a fraction of a texel (the dirt ground plane's uv0: 0.02 % of
                // the tile) samples one texel and wins on coverage whenever that texel is lit; skip such sets as
                // long as a real parametrisation exists.
                let real = crate::bake::uv_set_metrics(&sets, &mesh.indices, mesh.vertices.len(), tiles);
                let any_real = real.iter().any(Option::is_some);
                let mut best: Option<(usize, (f32, f32))> = None;
                for (k, set) in sets.iter().enumerate() {
                    if any_real && real[k].is_none() {
                        continue;
                    }
                    if set.len() != mesh.vertices.len() || !in_lightmap_range(set, &mesh.indices, tiles) {
                        continue;
                    }
                    let tris = sample_triangles(set, &mesh.indices);
                    let score = insts.iter().take(SET_PROBE_INSTANCES).fold((0.0, 0.0), |(a, b), &i| {
                        (
                            a + crate::corpus::coverage_above_texture(atlas, rects[i], &tris, LIT_CLEAR),
                            b + crate::corpus::coverage_above_texture(atlas, rects[i], &tris, LIT_ANY),
                        )
                    });
                    if best.is_none_or(|(_, b)| score.0 > b.0 || (score.0 == b.0 && score.1 > b.1)) {
                        best = Some((k, score));
                    }
                }
                best
            } else {
                // Our own atlas is filled everywhere but in the shell's block; use the baker's rule instead of coverage.
                own(baked_set(mi, insts, &sets))
            };
            match best {
                Some((k, _)) => (Some(k), sets[k].clone()),
                None => (None, default_mesh_uv(scene, extras, mi)),
            }
        })
        .collect();
    (by_mesh, per_mesh)
}

/// Lightmap UVs of a corpus with `tiles` cells span `[0, tiles] x [0, 1]`; tiling texture
/// coordinates leave that range.
pub(crate) fn in_lightmap_range(uv: &[[f32; 2]], indices: &[u32], tiles: u32) -> bool {
    let max_u = tiles as f32 + UV_EPS;
    indices.iter().all(|&i| {
        uv.get(i as usize)
            .is_some_and(|&[u, v]| (-UV_EPS..=max_u).contains(&u) && (-UV_EPS..=1.0 + UV_EPS).contains(&v))
    })
}

pub fn sample_triangles(uv: &[[f32; 2]], indices: &[u32]) -> Vec<[f32; 2]> {
    let n = indices.len() / 3;
    let step = n.div_ceil(MAX_SAMPLED_TRIANGLES).max(1);
    (0..n)
        .step_by(step)
        .flat_map(|t| (0..3).map(move |k| indices[3 * t + k]))
        .map(|i| uv.get(i as usize).copied().unwrap_or([-1.0; 2]))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::{CacheInfo, CacheMap};
    use crate::locate::MapIdent;
    use crate::{Format, LightmapBlock};
    use tmf_scene::{Instance, LightmapCorpus, Mesh, RenderLayer, RenderScene, Vertex};

    const SIZE: u32 = 64;

    /// One corpus with one tile (cell 0 of a 2x1 grid); `lit(u)` gives the texel value at cell-relative u.
    fn lightmap(lit: impl Fn(f32) -> u8, flag: bool) -> Lightmap {
        let blocks = [LightmapBlock { center: [0.0; 3], half_extents: [1.0; 3], tile_count_u: 1, outside: false }];
        let m = crate::allocate(&blocks, SIZE, (0, 0));
        assert_eq!((m.cols, m.rows, m.cells[0]), (2, 1, Some((0, 0))));
        let cell = SIZE / m.cols;
        let mut px = vec![0u8; (SIZE * SIZE * 4) as usize];
        for y in 0..SIZE {
            for x in 0..cell {
                let o = ((y * SIZE + x) * 4) as usize;
                px[o] = lit((x as f32 + 0.5) / cell as f32);
                px[o + 3] = 255;
            }
        }
        Lightmap {
            ident: MapIdent {
                uid: "u".into(),
                environment: "Stadium".into(),
                author: String::new(),
                name: "t".into(),
                decoration: "Night".into(),
            },
            cache: CacheInfo {
                map_uid: "u".into(),
                decoration: "Night".into(),
                maps: vec![CacheMap { cols: m.cols, rows: m.rows, used: m.used, outside_cols: 0, outside_rows: 0 }],
                flag,
                params_u32: [0; 3],
                params_f32: [0.0; 2],
                sort_mode: 1,
                alloc_mode: 2,
                size: SIZE,
            },
            atlas: Texture { width: SIZE, height: SIZE, format: Format::Rgba8, mips: vec![px] },
            source: PathBuf::from("x.LightMap.zip"),
        }
    }

    /// One quad; uv0 tiles (outside the lightmap range), set 1 covers the left half, set 2 the right half.
    fn scene() -> (RenderScene, RenderSceneExtras) {
        let quad = |u0: f32, u1: f32| vec![[u0, 0.0], [u1, 0.0], [u1, 1.0], [u0, 1.0]];
        let mesh = Mesh {
            vertices: quad(0.0, 8.0).into_iter().map(|uv0| Vertex { uv0, ..Vertex::default() }).collect(),
            indices: vec![0, 1, 2, 0, 2, 3],
        };
        let instance = Instance {
            mesh: 0,
            material: 0,
            transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
            layer: RenderLayer::World,
            visible: true,
            lod_level: 0,
            lod_far_distance: 0.0,
        };
        let scene = RenderScene {
            meshes: vec![mesh],
            instances: vec![instance; 2],
            ..RenderScene::default()
        };
        let extras = RenderSceneExtras {
            instance_corpus: vec![Some(0), None],
            corpora: vec![LightmapCorpus {
                half_extents: [1.0; 3],
                tile_count_u: Some(1),
                ..LightmapCorpus::default()
            }],
            mesh_uv_sets: vec![vec![quad(0.0, 8.0), quad(0.0, 0.5), quad(0.5, 1.0)]],
            ..RenderSceneExtras::default()
        };
        (scene, extras)
    }

    #[test]
    fn dark_night_atlas_keeps_its_rects_and_picks_the_lit_set() {
        let (scene, extras) = scene();
        // right half faintly lit (night: below the "clearly lit" threshold), left half black
        let lm = lightmap(|u| if u >= 0.5 { 3 } else { 0 }, false);
        let p = prepare(Ok(lm), &scene, Some(&extras), None, false);
        let baked = p.baked.expect("baked");
        assert!(!baked.amb_dir_occ);
        assert!(baked.instance_rects[0][0] > 0.0, "dark but correctly mapped instance keeps its rect");
        assert_eq!(baked.instance_rects[1], [0.0; 4], "instance without corpus");
        assert_eq!(p.report.meshes_per_set, vec![0, 0, 1]);
        assert_eq!(p.mesh_uv[0][1], [1.0, 0.0]);
        assert_eq!((p.report.instances_with_rect, p.report.instances_mapped), (1, 1));
        assert!(p.report.grid_mismatch.is_none());
    }

    #[test]
    fn degenerate_set_on_a_lit_texel_does_not_win() {
        let (scene, mut extras) = scene();
        let quad = |u0: f32, u1: f32, v0: f32, v1: f32| vec![[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
        // set 1: the whole quad squeezed into one lit texel (right half); set 2: the full tile, half of it dark
        extras.mesh_uv_sets = vec![vec![quad(0.0, 8.0, 0.0, 1.0), quad(0.9, 0.91, 0.5, 0.51), quad(0.0, 1.0, 0.0, 1.0)]];
        let lm = lightmap(|u| if u >= 0.5 { 200 } else { 0 }, false);
        let p = prepare(Ok(lm), &scene, Some(&extras), None, false);
        assert_eq!(p.report.meshes_per_set, vec![0, 0, 1]);
    }

    #[test]
    fn missing_corpus_data_and_cache_fall_back_to_uv0() {
        let (scene, mut extras) = scene();
        let p = prepare(Err(Fallback::NoCache("x".into())), &scene, Some(&extras), None, false);
        assert!(matches!(p.baked, Err(Fallback::NoCache(_))));
        extras.corpora.clear();
        let p = prepare(Ok(lightmap(|_| 200, true)), &scene, Some(&extras), None, false);
        assert_eq!(p.baked.unwrap_err(), Fallback::NoCorpusData);
        assert_eq!(p.mesh_uv[0][1], [8.0, 0.0]);
    }

    #[test]
    fn known_zero_tile_counts_mean_no_lightmap_in_the_original() {
        let (scene, mut extras) = scene();
        extras.corpora.push(LightmapCorpus::default()); // unreferenced corpora do not count
        extras.corpora[0].tile_count_u = Some(0);
        let p = prepare(Ok(lightmap(|_| 200, true)), &scene, Some(&extras), None, false);
        assert_eq!(p.baked.unwrap_err(), Fallback::NoLightmapInOriginal);
        // unknown counts (None) still allow the estimate
        extras.corpora[0].tile_count_u = None;
        let p = prepare(Ok(lightmap(|_| 200, true)), &scene, Some(&extras), None, false);
        assert!(!matches!(p.baked, Err(Fallback::NoLightmapInOriginal)));
        let out = crate::bake::bake_scene(&scene, &RenderSceneExtras { corpora: vec![LightmapCorpus { tile_count_u: Some(0), ..Default::default() }], ..extras.clone() }, "u", "Day", &crate::BakeParams::new("Bay", "Day", [0.0, 1.0, 0.0]));
        assert!(out.is_err_and(|e| e.contains("PreLightGenTileCountU")));
    }

    #[test]
    fn grid_mismatch_without_shell_falls_back() {
        let (scene, mut extras) = scene();
        extras.corpora[0].tile_count_u = Some(3);
        let p = prepare(Ok(lightmap(|_| 200, true)), &scene, Some(&extras), None, false);
        assert!(matches!(p.baked, Err(Fallback::GridMismatch { .. })));
        let forced = prepare(Ok(lightmap(|_| 200, true)), &scene, Some(&extras), None, true);
        assert!(forced.baked.is_ok() && forced.report.grid_mismatch.is_some() && !forced.report.only_outside);
    }
}
