//! Scene instances -> atlas rects.
//!
//! Input is one entry per TM corpus (placed solid) plus the corpus of every render instance, from the
//! shim ([`CorpusTable::from_scene`]) or, for experiments, a TSV file ([`CorpusTable::parse_tsv`]).

use crate::alloc::{LightmapBlock, Mapping};
use crate::gbx::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Corpus {
    /// World AABB of the root tree (tree bbox transformed by the corpus iso transform).
    pub center: [f32; 3],
    pub half_extents: [f32; 3],
    /// `PreLightGenTileCountU` of the model solid; 0 = no lightmap.
    pub tile_count_u: u32,
    /// Stadium shell (tree id "Warp").
    pub outside: bool,
}

impl Corpus {
    pub fn block(&self) -> LightmapBlock {
        LightmapBlock {
            center: self.center,
            half_extents: self.half_extents,
            tile_count_u: self.tile_count_u,
            outside: self.outside,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct CorpusTable {
    pub corpora: Vec<Corpus>,
    /// Indexed like `RenderScene::instances`.
    pub instance_corpus: Vec<Option<u32>>,
}

impl CorpusTable {
    pub fn blocks(&self) -> Vec<LightmapBlock> {
        self.corpora.iter().map(Corpus::block).collect()
    }

    /// Corpora that get atlas cells, in scene order: tile count > 0 and, with `require_flag`, a
    /// lightmap shader (the cell count the original reports per corpus). TM sorts only the blocks
    /// it adds, so the others are left out here rather than kept with zero cells.
    pub fn from_scene(extras: &tmf_scene::RenderSceneExtras, require_flag: bool) -> Self {
        let tiles: Vec<u32> = extras.corpora.iter().map(|c| c.tile_count_u.unwrap_or(0)).collect();
        Self::from_scene_with_tiles(extras, require_flag, &tiles)
    }

    /// [`CorpusTable::from_scene`] with the tile count per scene corpus given by the caller.
    pub fn from_scene_with_tiles(extras: &tmf_scene::RenderSceneExtras, require_flag: bool, tiles_of: &[u32]) -> Self {
        let mut index = vec![None; extras.corpora.len()];
        let mut t = CorpusTable::default();
        for (i, c) in extras.corpora.iter().enumerate() {
            let tiles = tiles_of.get(i).copied().unwrap_or(0);
            if tiles == 0 || (require_flag && !c.has_lightmap) {
                continue;
            }
            index[i] = Some(t.corpora.len() as u32);
            t.corpora.push(Corpus {
                center: c.center,
                half_extents: c.half_extents,
                tile_count_u: tiles,
                outside: c.outside && tiles == 1,
            });
        }
        t.instance_corpus =
            extras.instance_corpus.iter().map(|c| c.and_then(|c| index.get(c as usize).copied().flatten())).collect();
        t
    }

    /// Lines `C outside tiles cx cy cz hx hy hz` (corpus index = order) and `I instance corpus`;
    /// `#` starts a comment.
    pub fn parse_tsv(text: &str) -> Result<Self> {
        let mut t = CorpusTable::default();
        for (ln, line) in text.lines().enumerate() {
            let f: Vec<&str> = line.split_whitespace().collect();
            let bad = || Error(format!("corpus table line {}: {line:?}", ln + 1));
            let num = |s: &str| s.parse::<f32>().map_err(|_| bad());
            match f.first().copied() {
                None => {}
                Some(s) if s.starts_with('#') => {}
                Some("C") if f.len() == 9 => t.corpora.push(Corpus {
                    outside: f[1] == "1",
                    tile_count_u: f[2].parse().map_err(|_| bad())?,
                    center: [num(f[3])?, num(f[4])?, num(f[5])?],
                    half_extents: [num(f[6])?, num(f[7])?, num(f[8])?],
                }),
                Some("I") if f.len() == 3 => {
                    let i: usize = f[1].parse().map_err(|_| bad())?;
                    let c: u32 = f[2].parse().map_err(|_| bad())?;
                    if t.instance_corpus.len() <= i {
                        t.instance_corpus.resize(i + 1, None);
                    }
                    t.instance_corpus[i] = Some(c);
                }
                _ => return Err(bad()),
            }
        }
        if let Some(c) = t.instance_corpus.iter().flatten().find(|&&c| c as usize >= t.corpora.len()) {
            return Err(Error(format!("corpus table: instance refers to corpus {c}")));
        }
        Ok(t)
    }
}

/// The scene's own solids say the original builds no atlas for it: every corpus has a *known*
/// `PreLightGenTileCountU` of 0 (the original's per-corpus cell count is 0 for all of them).
/// Holds for every environment except Stadium (and its Platform/Stunt variants); see
///
pub fn original_has_no_lightmap(extras: &tmf_scene::RenderSceneExtras) -> bool {
    let mut used = extras.instance_corpus.iter().flatten().filter_map(|&c| extras.corpora.get(c as usize)).peekable();
    used.peek().is_some() && used.all(|c| c.tile_count_u == Some(0))
}

/// Tile count implied by the lightmap UVs of a corpus: they span `0..n` in U and `0..1` in V.
/// 0 if the UVs are no lightmap coordinates (tiling texture coordinates).
pub fn tile_count_from_uv(uvs: impl IntoIterator<Item = [f32; 2]>) -> u32 {
    const EPS: f32 = 0.01;
    let mut max_u = 0.0f32;
    let mut any = false;
    for [u, v] in uvs {
        if !(-EPS..=16.0).contains(&u) || !(-EPS..=1.0 + EPS).contains(&v) {
            return 0;
        }
        max_u = max_u.max(u);
        any = true;
    }
    if !any {
        return 0;
    }
    ((max_u - EPS).ceil() as u32).max(1)
}

/// `[scale_u, scale_v, offset_u, offset_v]` per instance, `atlas_uv = uv_lm * scale + offset`;
/// zero for instances without a rect (renderer falls back to unbaked lighting).
pub fn instance_rects(mapping: &Mapping, instance_corpus: &[Option<u32>]) -> Vec<[f32; 4]> {
    instance_corpus
        .iter()
        .map(|c| {
            c.and_then(|c| mapping.blocks.get(c as usize).copied().flatten())
                .map(|t| [t.scale[0], t.scale[1], t.offset[0], t.offset[1]])
                .unwrap_or([0.0; 4])
        })
        .collect()
}

/// Share of an instance's lightmap texels that hold baked light. TM leaves the atlas black
/// between UV islands, so a wrong rect lands mostly on black texels.
///
/// `atlas_rgba`: flipped atlas (as loaded), `triangles`: lightmap UVs, three per triangle.
pub fn coverage(atlas_rgba: &[u8], size: u32, rect: [f32; 4], triangles: &[[f32; 2]]) -> f32 {
    coverage_above(atlas_rgba, size, rect, triangles, 10)
}

/// [`coverage`] with texels counted as lit when their brightest channel exceeds `threshold`.
pub fn coverage_above(atlas_rgba: &[u8], size: u32, rect: [f32; 4], triangles: &[[f32; 2]], threshold: u8) -> f32 {
    let s = size as f32;
    coverage_with(triangles, |uv| {
        let x = ((uv[0] * rect[0] + rect[2]) * s).floor();
        let y = ((uv[1] * rect[1] + rect[3]) * s).floor();
        if x < 0.0 || y < 0.0 || x >= s || y >= s {
            return false;
        }
        let o = (y as usize * size as usize + x as usize) * 4;
        atlas_rgba[o].max(atlas_rgba[o + 1]).max(atlas_rgba[o + 2]) > threshold
    })
}

/// Same as [`coverage_above`], sampling BC1 blocks on demand without decoding the whole atlas.
pub(crate) fn coverage_above_texture(tex: &crate::Texture, rect: [f32; 4], triangles: &[[f32; 2]], threshold: u8) -> f32 {
    let size = tex.width;
    let s = size as f32;
    let m0 = tex.mips.first().map(Vec::as_slice).unwrap_or(&[]);
    coverage_with(triangles, |uv| {
        let x = ((uv[0] * rect[0] + rect[2]) * s).floor();
        let y = ((uv[1] * rect[1] + rect[3]) * s).floor();
        if x < 0.0 || y < 0.0 || x >= s || y >= s {
            return false;
        }
        let (xu, yu) = (x as u32, y as u32);
        let px = match tex.format {
            crate::Format::Rgba8 => {
                let o = (yu as usize * size as usize + xu as usize) * 4;
                if o + 3 >= m0.len() {
                    return false;
                }
                [m0[o], m0[o + 1], m0[o + 2], m0[o + 3]]
            }
            crate::Format::Bc1 => crate::dds::decode_bc1_texel(m0, tex.width, tex.height, xu, yu),
        };
        px[0].max(px[1]).max(px[2]) > threshold
    })
}

fn coverage_with(triangles: &[[f32; 2]], mut lit: impl FnMut([f32; 2]) -> bool) -> f32 {
    let (mut hits, mut total) = (0u32, 0u32);
    for t in triangles.as_chunks::<3>().0 {
        let c = [(t[0][0] + t[1][0] + t[2][0]) / 3.0, (t[0][1] + t[1][1] + t[2][1]) / 3.0];
        // centroid plus vertices pulled halfway in: edges sit on the 1 px border of a cell
        for p in [c, mid(t[0], c), mid(t[1], c), mid(t[2], c)] {
            total += 1;
            hits += u32::from(lit(p));
        }
    }
    if total == 0 { 0.0 } else { hits as f32 / total as f32 }
}

fn mid(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alloc::allocate;

    #[test]
    fn tile_count_rules() {
        assert_eq!(tile_count_from_uv([[0.1, 0.2], [0.9, 0.95]]), 1);
        assert_eq!(tile_count_from_uv([[0.0, 0.0], [1.98, 1.0]]), 2);
        assert_eq!(tile_count_from_uv([[0.0, 0.0], [32.0, 16.0]]), 0);
        assert_eq!(tile_count_from_uv([[0.0, 0.0], [1.004, 0.5]]), 1);
        assert_eq!(tile_count_from_uv(std::iter::empty()), 0);
    }

    #[test]
    fn table_roundtrip_and_rects() {
        let t = CorpusTable::parse_tsv(
            "# test\nC 1 1 512 40 512 700 60 700\nC 0 2 16 8 16 16 4 16\nC 0 1 48 8 16 16 4 16\nI 0 0\nI 2 1\nI 3 2\nI 4 1\n",
        )
        .unwrap();
        assert_eq!(t.corpora.len(), 3);
        assert_eq!(t.instance_corpus, vec![Some(0), None, Some(1), Some(2), Some(1)]);
        let m = allocate(&t.blocks(), 2048, (1, 1));
        // 1 + 2 + 1 cells -> 2x2 grid; corpus 1 (x 16) does not fit behind the shell and leaves a
        // gap that corpus 2 (x 48) fills
        assert_eq!((m.cols, m.rows, m.used), (2, 2, 3));
        assert_eq!(m.cells[1], Some((0, 1)));
        assert_eq!(m.cells[2], Some((1, 0)));
        let r = instance_rects(&m, &t.instance_corpus);
        assert_eq!(r[1], [0.0; 4]);
        assert_eq!(r[2], r[4]);
        assert!(r[2][0] > 0.0 && r[2][3] > r[0][3]);
        assert!(CorpusTable::parse_tsv("I 0 5\n").is_err());
    }

    #[test]
    fn coverage_sees_black_gutters() {
        let size = 8u32;
        let mut atlas = vec![0u8; (size * size * 4) as usize];
        // left half lit
        for y in 0..size {
            for x in 0..size / 2 {
                atlas[((y * size + x) * 4) as usize] = 200;
            }
        }
        let tri = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]];
        let left = [0.5, 1.0, 0.0, 0.0];
        let right = [0.5, 1.0, 0.5, 0.0];
        assert!(coverage(&atlas, size, left, &tri) > 0.9);
        assert!(coverage(&atlas, size, right, &tri) < 0.1);
    }

    #[test]
    fn coverage_above_texture_matches_rgba8_on_bc1() {
        let mut data = Vec::new();
        // Mix of c0 > c1 and c0 <= c1 blocks
        for i in 0..16u8 {
            if i % 2 == 0 {
                data.extend_from_slice(&[0x00, 0xF8, 0x1F, 0x00, i, 0x1B, 0xE4, 0xFF - i]);
            } else {
                data.extend_from_slice(&[0x1F, 0x00, 0x00, 0xF8, 0xFF - i, 0xE4, 0x1B, i]);
            }
        }
        let tex = crate::Texture {
            width: 16,
            height: 16,
            format: crate::Format::Bc1,
            mips: vec![data],
        };
        let rgba = tex.to_rgba8();
        let tris = [
            [0.05, 0.05], [0.95, 0.1], [0.2, 0.9],
            [0.3, 0.4], [0.8, 0.45], [0.55, 0.85],
        ];
        for r in [
            [1.0, 1.0, 0.0, 0.0],
            [0.5, 0.5, 0.25, 0.25],
            [0.25, 0.75, 0.5, 0.1],
        ] {
            for thresh in [0u8, 10, 100, 200] {
                assert_eq!(
                    coverage_above_texture(&tex, r, &tris, thresh),
                    coverage_above(&rgba, 16, r, &tris, thresh),
                );
            }
        }
    }
}
