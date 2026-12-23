//! Reconstruction of the TMNF/TMUF atlas allocation, so that we know the atlas rectangle of every block.
//!
//! Observed behaviour of the original:
//! - Every corpus (placed block/decoration part with a lightmap shader) is reported as a block:
//!   cell count in U (u8 from the `CPlugSolid` chunk 0x09005012), world AABB of the root tree
//!   (`GmBoxAligned` from tree bbox and corpus transform).
//! - The allocation sorts the blocks with a radix sort (Terdiman, float, temporal
//!   coherence) successively by halfExt.x, .y, .z, center.x, .y, .z - so the final order is
//!   center.z, then center.y, center.x, halfExt.z, .y, .x.
//! - Reset: grid cols x rows from the total cell count (root),
//!   cell boundaries rounded to multiples of 4 pixels (2 mip levels).
//! - Block placement: blocks row by row from row 0; the outside block (stadium shell) takes the
//!   first `outside_cols x outside_rows` cells, all other rows below `outside_rows`
//!   start at column `outside_cols`. If a block no longer fits in the row, the rest is
//!   remembered as a free gap and later filled by shorter blocks (smallest fitting gap).
//! - UV mapping: atlas_uv = uv_lm * scale + offset with a 1 pixel border per cell.

/// Constants of the original, assumed fixed at run time.
pub const PAD_PX: u32 = 1;
pub const MIP_LEVELS: u32 = 2; // cell boundaries at 1 << 2 = 4 px
pub const FIXED_GRID: u32 = 64; // only without root mode
pub const REUSE_GAPS: bool = true;
pub const SQRT_GRID: bool = true;

/// A lightmap receiver as the original registers it for a block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightmapBlock {
    /// Centre of the world AABB (sort key).
    pub center: [f32; 3],
    /// Half edge lengths of the world AABB (sort key).
    pub half_extents: [f32; 3],
    /// Cells in U direction (`PreLightGenTileCountU`, usually 1). The lightmap UV of the block
    /// then runs in U from 0 to `tile_count_u`.
    pub tile_count_u: u32,
    /// Outside block (stadium shell): gets the fixed rectangle at the bottom left.
    pub outside: bool,
}

/// Mapping block lightmap UV -> atlas UV: `atlas = uv * scale + offset`.
///
/// Atlas UV in TM convention: v = 0 is row 0 of the grid. In `LightMap0.dds` row 0 is at the
/// **bottom**; [`crate::Atlas`] therefore flips on load so that `atlas` can be used directly as a
/// texture coordinate (v = 0 at the top).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UvTransform {
    pub scale: [f32; 2],
    pub offset: [f32; 2],
}

impl UvTransform {
    pub const IDENTITY: UvTransform = UvTransform {
        scale: [1.0, 1.0],
        offset: [0.0, 0.0],
    };

    pub fn apply(&self, uv: [f32; 2]) -> [f32; 2] {
        [
            uv[0] * self.scale[0] + self.offset[0],
            uv[1] * self.scale[1] + self.offset[1],
        ]
    }
}

/// Result of the allocation.
#[derive(Debug, Clone)]
pub struct Mapping {
    /// Per input block (same order as the input) the rectangle; `None` if the
    /// block needs no cells or the atlas was full.
    pub blocks: Vec<Option<UvTransform>>,
    /// Cell position (column, row) per block.
    pub cells: Vec<Option<(u32, u32)>>,
    pub cols: u32,
    pub rows: u32,
    /// Allocated cells without the outside block (comparable to `CacheMap::used`).
    pub used: u32,
}

/// Terdiman radix sort for f32 with temporal coherence. `ranks` is the order of the previous call and is carried forward.
pub fn radix_sort_f32(keys: &[f32], ranks: &mut Vec<u32>) {
    let n = keys.len();
    if n == 0 {
        return;
    }
    if ranks.len() != n {
        *ranks = (0..n as u32).collect();
    }
    // Already sorted (in the previous order)? Then leave unchanged.
    let mut prev = keys[ranks[0] as usize];
    let mut sorted = true;
    for &r in ranks.iter() {
        let v = keys[r as usize];
        if v < prev {
            sorted = false;
            break;
        }
        prev = v;
    }
    if sorted {
        return;
    }
    let bits: Vec<u32> = keys.iter().map(|k| k.to_bits()).collect();
    let mut counts = [[0u32; 256]; 4];
    for &b in &bits {
        for (j, c) in counts.iter_mut().enumerate() {
            c[((b >> (8 * j)) & 0xff) as usize] += 1;
        }
    }
    let mut next = vec![0u32; n];
    for (pass, count) in counts.iter().enumerate() {
        let byte_of = |i: u32| ((bits[i as usize] >> (8 * pass)) & 0xff) as usize;
        let first = ((bits[0] >> (8 * pass)) & 0xff) as usize;
        if pass < 3 {
            if count[first] as usize == n {
                continue;
            }
            let mut offs = [0u32; 256];
            for i in 1..256 {
                offs[i] = offs[i - 1] + count[i - 1];
            }
            for &id in ranks.iter() {
                let b = byte_of(id);
                next[offs[b] as usize] = id;
                offs[b] += 1;
            }
            std::mem::swap(ranks, &mut next);
        } else {
            if count[first] as usize == n {
                if first < 128 {
                    continue;
                }
                // All negative with the same sign byte: reverse the order.
                for i in 0..n {
                    next[i] = ranks[n - 1 - i];
                }
                std::mem::swap(ranks, &mut next);
                continue;
            }
            let negatives: u32 = count[128..].iter().sum();
            let mut offs = [0u32; 256];
            offs[0] = negatives;
            for i in 1..128 {
                offs[i] = offs[i - 1] + count[i - 1];
            }
            // Negative values backwards: offs[i] = end of the bucket.
            offs[255] = 0;
            for i in 0..127 {
                offs[254 - i] = offs[255 - i] + count[255 - i];
            }
            for i in 128..256 {
                offs[i] += count[i];
            }
            for &id in ranks.iter() {
                let b = byte_of(id);
                if b < 128 {
                    next[offs[b] as usize] = id;
                    offs[b] += 1;
                } else {
                    offs[b] -= 1;
                    next[offs[b] as usize] = id;
                }
            }
            std::mem::swap(ranks, &mut next);
        }
    }
}

/// Order in which TM allocates the blocks (indices into `blocks`).
pub fn allocation_order(blocks: &[LightmapBlock]) -> Vec<u32> {
    let mut ranks = Vec::new();
    let key = |f: &dyn Fn(&LightmapBlock) -> f32| blocks.iter().map(f).collect::<Vec<f32>>();
    let passes: [&dyn Fn(&LightmapBlock) -> f32; 6] = [
        &|b| b.half_extents[0],
        &|b| b.half_extents[1],
        &|b| b.half_extents[2],
        &|b| b.center[0],
        &|b| b.center[1],
        &|b| b.center[2],
    ];
    for p in passes {
        radix_sort_f32(&key(p), &mut ranks);
    }
    if ranks.is_empty() {
        ranks = (0..blocks.len() as u32).collect();
    }
    ranks
}

/// x87 rounding (FISTP, round half to even).
fn round_even(x: f32) -> i32 {
    x.round_ties_even() as i32
}

/// Cell boundaries of one axis.
pub fn cell_edges(count: u32, size_px: u32) -> (Vec<u32>, Vec<u32>) {
    let align = 1u32 << MIP_LEVELS;
    let mut pos = Vec::with_capacity(count as usize);
    for i in 0..count {
        let p =
            round_even(((i as f32 / count as f32) * size_px as f32) / align as f32) * align as i32;
        pos.push(p as u32);
    }
    let mut sizes = Vec::with_capacity(count as usize);
    for i in 0..count as usize {
        let end = if i + 1 < count as usize {
            pos[i + 1]
        } else {
            size_px
        };
        sizes.push(end - pos[i]);
    }
    (pos, sizes)
}

/// Grid size from the total number of cells (root mode).
pub fn grid_for(total_cells: u32) -> (u32, u32) {
    if total_cells == 0 {
        return (0, 0);
    }
    if !SQRT_GRID {
        return (FIXED_GRID, FIXED_GRID);
    }
    let side = (total_cells as f32).sqrt();
    let cols = round_even(side + 0.5).max(1) as u32;
    let mut rows = cols.saturating_sub(1);
    while rows * cols < total_cells {
        rows += 1;
    }
    (cols, rows)
}

struct Gap {
    x: u32,
    y: u32,
    len: u32,
}

/// Allocates the atlas like TM. `outside` = size of the outside block in cells (from the cache,
/// `CacheMap::outside_cols/rows`; TM only sets it if exactly one outside block exists).
pub fn allocate(blocks: &[LightmapBlock], size_px: u32, outside: (u32, u32)) -> Mapping {
    allocate_in_grid(blocks, size_px, outside, None)
}

/// Like [`allocate`], but with a given grid (e.g. the one from the cache when the corpus list is
/// known to be incomplete: then at least the outside block keeps its exact rect).
pub fn allocate_in_grid(
    blocks: &[LightmapBlock],
    size_px: u32,
    outside: (u32, u32),
    grid: Option<(u32, u32)>,
) -> Mapping {
    // The outside block gets its fixed rectangle only when the corpus list has exactly one.
    let outside_blocks = blocks.iter().filter(|b| b.outside).count();
    let (oc, or) = if outside_blocks == 1 {
        outside
    } else {
        (0, 0)
    };
    let is_outside = |b: &LightmapBlock| outside_blocks == 1 && b.outside;

    let cells_of = |b: &LightmapBlock| -> u32 {
        if is_outside(b) {
            oc * or
        } else {
            b.tile_count_u
        }
    };

    let total: u32 = blocks.iter().map(cells_of).sum();
    let (cols, rows) = grid.unwrap_or_else(|| grid_for(total));

    let (col_px, col_w) = cell_edges(cols, size_px);
    let (row_px, row_h) = cell_edges(rows, size_px);

    let fsize = size_px as f32;
    // The game's atlases have 2048 px. Ours keep the border's width in UV when they are larger: with one texel of 8k
    // the filter footprint of a distant pixel on a tile's edge reached the cell next to it, a dotted line per tile.
    let pad = (PAD_PX * (size_px / 2048).max(1)) as f32;
    // UV of a block spanning `nx` columns and `ny` rows at cell (x, y).
    let uv = |x: u32, y: u32, nx: u32, ny: u32, outside: bool| -> UvTransform {
        let w: u32 = col_w[x as usize..(x + nx) as usize].iter().sum();
        let h: u32 = row_h[y as usize..(y + ny) as usize].iter().sum();
        let mut su = (w as f32 - 2.0 * pad) / fsize;
        let sv = (h as f32 - 2.0 * pad) / fsize;
        if !outside {
            su /= nx as f32;
        }
        UvTransform {
            scale: [su, sv],
            offset: [
                (col_px[x as usize] as f32 + pad) / fsize,
                (row_px[y as usize] as f32 + pad) / fsize,
            ],
        }
    };

    let mut block_uv: Vec<Option<UvTransform>> = vec![None; blocks.len()];
    let mut cells: Vec<Option<(u32, u32)>> = vec![None; blocks.len()];
    let mut gaps: Vec<Gap> = Vec::new();
    let mut used = 0u32;

    // Linear cursor; rows below `or` start at column 0, the first `or` rows after the outside rect.
    let mut cx = oc;
    let mut cy = 0u32;

    for &idx in allocation_order(blocks).iter() {
        let b = &blocks[idx as usize];

        if is_outside(b) {
            if oc == 0 || or == 0 {
                continue;
            }
            if oc <= cols && or <= rows {
                block_uv[idx as usize] = Some(uv(0, 0, oc, or, true));
                cells[idx as usize] = Some((0, 0));
            }
            continue;
        }

        let n = b.tile_count_u;
        if n == 0 || n > cols {
            continue;
        }

        // Reuse the smallest free gap that fits.
        let mut pick: Option<usize> = None;
        for (gi, g) in gaps.iter().enumerate() {
            if g.len >= n && pick.map_or(true, |p| g.len < gaps[p].len) {
                pick = Some(gi);
            }
        }
        if let Some(gi) = pick {
            let (gx, gy) = (gaps[gi].x, gaps[gi].y);
            gaps[gi].x += n;
            gaps[gi].len -= n;
            if gaps[gi].len == 0 {
                // analysis of the original executable (analysis of the original executable, called from analysis of the original executable): the last gap
                // takes the slot, which decides later ties between gaps of equal length.
                gaps.swap_remove(gi);
            }
            block_uv[idx as usize] = Some(uv(gx, gy, n, 1, false));
            cells[idx as usize] = Some((gx, gy));
            used += n;
            continue;
        }

        // Linear placement.
        if cx + n > cols {
            if REUSE_GAPS {
                add_gap(&mut gaps, cx, cy, cols - cx);
            }
            cy += 1;
            cx = if cy < or { oc } else { 0 };
            if cy >= rows {
                break; // atlas full
            }
        }
        if cy >= rows {
            break; // atlas full
        }

        let (x, y) = (cx, cy);
        block_uv[idx as usize] = Some(uv(x, y, n, 1, false));
        cells[idx as usize] = Some((x, y));
        used += n;

        let mut next = x + n;
        if cols <= next {
            cy += 1;
            next = if cy < or { oc } else { 0 };
        }
        cx = next;
    }

    Mapping {
        blocks: block_uv,
        cells,
        cols,
        rows,
        used,
    }
}

/// Appends to an adjacent gap of the same row.
fn add_gap(gaps: &mut Vec<Gap>, x: u32, y: u32, len: u32) {
    for g in gaps.iter_mut() {
        if g.y != y {
            continue;
        }
        if g.x == x + len {
            g.x -= len;
            g.len += len;
            return;
        }
        if g.x + g.len == x {
            g.len += len;
            return;
        }
    }
    gaps.push(Gap { x, y, len });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_matches_c15_cache() {
        // C15-Speed: 2318 allocated cells + outside 6x10 -> cache says 49x49.
        assert_eq!(grid_for(2318 + 60), (49, 49));
        let (pos, size) = cell_edges(49, 2048);
        assert_eq!(&pos[..6], &[0, 40, 84, 124, 168, 208]);
        assert_eq!(pos[48], 2008);
        assert_eq!(size[48], 40);
    }

    #[test]
    fn radix_sort_orders_like_stable_multikey_for_positive_keys() {
        let blocks: Vec<LightmapBlock> =
            [(3.0, 1.0), (1.0, 2.0), (3.0, 0.5), (-2.0, 7.0), (1.0, 1.0)]
                .iter()
                .map(|&(z, x)| LightmapBlock {
                    center: [x, 0.0, z],
                    half_extents: [16.0, 4.0, 16.0],
                    tile_count_u: 1,
                    outside: false,
                })
                .collect();
        let order = allocation_order(&blocks);
        assert_eq!(order, vec![3, 4, 1, 2, 0]);
    }

    /// Empty stadium (`Nadeo.Empty_Stadium.*.LightMap.zip`): shell + 32x32 floor tiles.
    /// Cache: 33x33, used 1024, outside 6x10. The order (z, then x) was checked against the real atlas:
    /// the tiles assembled give a seamless floor image (findings doc).
    #[test]
    fn empty_stadium_layout() {
        let mut blocks = vec![LightmapBlock {
            center: [512.0, 40.0, 512.0],
            half_extents: [700.0, 60.0, 700.0],
            tile_count_u: 1,
            outside: true,
        }];
        // deliberately not in sort order
        for i in 0..32 {
            for j in 0..32 {
                blocks.push(LightmapBlock {
                    center: [16.0 + 32.0 * i as f32, 8.5, 16.0 + 32.0 * j as f32],
                    half_extents: [16.0, 0.5, 16.0],
                    tile_count_u: 1,
                    outside: false,
                });
            }
        }
        let m = allocate(&blocks, 2048, (6, 10));
        assert_eq!((m.cols, m.rows, m.used), (33, 33, 1024));
        let o = m.blocks[0].unwrap();
        assert_eq!(o.offset, [1.0 / 2048.0, 1.0 / 2048.0]);
        // 33x33 grid: cell boundaries 372 px (6 columns) and 620 px (10 rows), 1 px border each
        assert_eq!(o.scale, [370.0 / 2048.0, 618.0 / 2048.0]);
        // tile x=0, z=0 -> first free cell (6, 0); x=27, z=0 -> (0..) next row
        let idx = |i: usize, j: usize| 1 + i * 32 + j;
        assert_eq!(m.cells[idx(0, 0)], Some((6, 0)));
        assert_eq!(m.cells[idx(26, 0)], Some((32, 0)));
        assert_eq!(m.cells[idx(27, 0)], Some((6, 1)));
        // Larger atlases: the same border in UV.
        for (size, k) in [(4096, 2.0), (8192, 4.0)] {
            let b = allocate(&blocks, size, (6, 10)).blocks[0].unwrap();
            assert_eq!(b.offset, [k / size as f32; 2]);
        }
        // from row 10 full width: 270 tiles in rows 0..9
        assert_eq!(m.cells[idx(14, 8)], Some((0, 10)));
    }

    #[test]
    fn outside_block_and_row_start() {
        let mut blocks = vec![LightmapBlock {
            center: [0.0; 3],
            half_extents: [500.0; 3],
            tile_count_u: 1,
            outside: true,
        }];
        for i in 0..30 {
            blocks.push(LightmapBlock {
                center: [0.0, 0.0, i as f32],
                half_extents: [16.0; 3],
                tile_count_u: 1,
                outside: false,
            });
        }
        let m = allocate(&blocks, 2048, (2, 2));
        assert_eq!(m.cells[0], Some((0, 0)));
        // Total 34 cells -> 6x6; first rows start behind the outside block.
        assert_eq!((m.cols, m.rows), (6, 6));
        assert_eq!(m.cells[1], Some((2, 0)));
        assert_eq!(m.cells[5], Some((2, 1)));
        assert_eq!(m.cells[9], Some((0, 2)));
        assert_eq!(m.used, 30);
    }
}
