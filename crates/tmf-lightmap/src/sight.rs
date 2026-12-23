//! What can stand between the open ground and the large lamps, known before any shadow ray is traced.
//!
//! Most texels of a Stadium atlas are flat field grass, and their shadow rays to the stadium lamps cross the whole map.
//! Every occluder is projected from each ray target onto a grid of ground cells; a cell no shadow falls on needs no
//! rays to that target. For the other cells, coarser ones keep the smallest part of the BVH that holds every triangle
//! touching the hull around cell and target, and rays start there. Both leave the answer of every ray as it is.

use rayon::prelude::*;

use crate::bake::BakeLight;
use crate::bvh::{Bvh, add, cross, scale};

/// Most ray targets with an entry per cell.
const TARGETS: usize = 96;
/// Entry of a coarse cell and target with nothing in between; every other entry is the BVH node to start at.
pub(crate) const CLEAR: u32 = u32::MAX;
/// Lamps that reach less far cost few rays.
const MIN_REACH: f32 = 200.0;
/// Most fine cells per axis (the cells grow beyond that).
const MAX_CELLS: usize = 1024;
/// Coarse cells per side of a block; blocks are halved until a part is clear or one cell is left.
const BLOCK: usize = 8;
/// Lamps lower above the ground than this, and occluders closer to a target, are not projected (their shadows run out
/// of all bounds): such a target gets no clear cells, such an occluder is tested against each coarse cell.
const LOW: f32 = 20.0;
const NEAR: f32 = 2.0;
/// Half height of the layer of ray origins a cell covers, and what the boxes are wider on every side.
pub(crate) const LAYER: f32 = 0.004;
const MARGIN: f32 = 0.01;

/// Points a lamp's shadow rays go to, in the order of the shader's 3x3 probes; one without a source.
fn targets(l: &BakeLight) -> Vec<[f32; 3]> {
    if l.is_ball() || l.source_size <= 0.01 {
        return vec![l.pos];
    }
    let (t, _) = crate::bake::onb(l.dir);
    let b = cross(l.dir, t);
    let at = |q: usize, v| scale(v, (q as f32 - 1.0) * l.source_size);
    (0..9).map(|q| add(l.pos, add(at(q % 3, t), at(q / 3, b)))).collect()
}

pub(crate) struct SightGrid {
    /// x and z of the first cell, height of the ray origins.
    pub lo: [f32; 2],
    pub y: f32,
    pub cell: f32,
    pub dims: [usize; 2],
    pub targets: usize,
    /// Per fine cell, row by row in z, `targets` bits in whole words: nothing in between.
    pub masks: Vec<u32>,
    /// Fine cells per side of a coarse one.
    pub coarse: usize,
    /// Per coarse cell one entry per target.
    pub entries: Vec<u32>,
    /// First target per light.
    pub slot: Vec<Option<u8>>,
}

impl SightGrid {
    /// `y`: height of the ray origins over the flat ground, `lo`/`hi`: its extent in x and z, `cell`: edge of a fine cell,
    /// `coarse`: fine cells per side of a coarse one.
    pub fn new(bvh: &Bvh, lights: &[BakeLight], y: f32, lo: [f32; 2], hi: [f32; 2], cell: f32, coarse: usize) -> SightGrid {
        let mut slot = vec![None; lights.len()];
        let mut big: Vec<(usize, usize, Vec<[f32; 3]>)> = Vec::new();
        let mut n_targets = 0;
        for (i, l) in lights.iter().enumerate() {
            let t = targets(l);
            if l.reach() >= MIN_REACH && n_targets + t.len() <= TARGETS {
                slot[i] = Some(n_targets as u8);
                big.push((i, n_targets, t.clone()));
                n_targets += t.len();
            }
        }
        let cell = ((hi[0] - lo[0]).max(hi[1] - lo[1]) / MAX_CELLS as f32).max(cell);
        let fine = [0, 1].map(|k| (((hi[k] - lo[k]) / cell).ceil() as usize).clamp(1, MAX_CELLS));
        let all_targets: Vec<[f32; 3]> = big.iter().flat_map(|(_, _, t)| t.iter().copied()).collect();
        let shadows: Vec<Vec<bool>> = all_targets.par_iter().map(|t| shadowed(bvh, *t, y, lo, cell, fine, coarse)).collect();
        let words = n_targets.div_ceil(32);
        let mut masks = vec![0u32; fine[0] * fine[1] * words];
        masks.par_chunks_mut(fine[0] * words.max(1)).enumerate().for_each(|(z, row)| {
            for (t, s) in shadows.iter().enumerate() {
                for (x, _) in s[z * fine[0]..(z + 1) * fine[0]].iter().enumerate().filter(|(_, blocked)| !**blocked) {
                    row[x * words + t / 32] |= 1 << (t % 32);
                }
            }
        });
        // From here on in coarse cells.
        let cell_c = cell * coarse as f32;
        let dims = fine.map(|n| n.div_ceil(coarse));
        let ground = |x: usize, z: usize, n: usize| {
            let at = |v: usize, k: usize| lo[k] + v as f32 * cell_c;
            let h = LAYER + MARGIN;
            ([at(x, 0) - MARGIN, y - h, at(z, 1) - MARGIN], [at(x + n, 0) + MARGIN, y + h, at(z + n, 1) + MARGIN])
        };
        let boxed = |t: &[[f32; 3]]| {
            let lo = [0, 1, 2].map(|k| t.iter().map(|p| p[k]).fold(f32::MAX, f32::min) - MARGIN);
            (lo, [0, 1, 2].map(|k| t.iter().map(|p| p[k]).fold(f32::MIN, f32::max) + MARGIN))
        };
        let blocks = [dims[0].div_ceil(BLOCK), dims[1].div_ceil(BLOCK)];
        let parts: Vec<Vec<u32>> = (0..blocks[0] * blocks[1])
            .into_par_iter()
            .map(|b| {
                let (bx, bz) = (b % blocks[0] * BLOCK, b / blocks[0] * BLOCK);
                let mut out = vec![0u32; BLOCK * BLOCK * n_targets];
                let mut set = |x: usize, z: usize, n: usize, target: usize, entry: u32| {
                    for c in (z..z + n).flat_map(|z| (x..x + n).map(move |x| z * BLOCK + x)) {
                        out[c * n_targets + target] = entry;
                    }
                };
                for (i, first, targets) in &big {
                    let l = &lights[*i];
                    let all = ground(bx, bz, BLOCK);
                    if distance(l.pos, all.0, all.1) > l.reach() {
                        continue;
                    }
                    let top = bvh.touching(all, boxed(targets), 0);
                    for (q, t) in targets.iter().enumerate() {
                        let Some(top) = top else {
                            set(0, 0, BLOCK, first + q, CLEAR);
                            continue;
                        };
                        let to = boxed(&[*t]);
                        let mut todo = vec![(0usize, 0usize, BLOCK, top)];
                        while let Some((x, z, n, start)) = todo.pop() {
                            if bx + x >= dims[0] || bz + z >= dims[1] {
                                continue;
                            }
                            match bvh.touching(ground(bx + x, bz + z, n), to, start) {
                                None => set(x, z, n, first + q, CLEAR),
                                Some(e) if n == 1 || bvh.is_leaf(e) => set(x, z, n, first + q, e),
                                Some(e) => {
                                    let h = n / 2;
                                    todo.extend([(x, z, h, e), (x + h, z, h, e), (x, z + h, h, e), (x + h, z + h, h, e)]);
                                }
                            }
                        }
                    }
                }
                out
            })
            .collect();
        let mut entries = vec![0u32; dims[0] * dims[1] * n_targets];
        for (b, part) in parts.iter().enumerate() {
            let (bx, bz) = (b % blocks[0] * BLOCK, b / blocks[0] * BLOCK);
            let w = BLOCK.min(dims[0] - bx) * n_targets;
            for z in 0..BLOCK.min(dims[1] - bz) {
                let o = ((bz + z) * dims[0] + bx) * n_targets;
                entries[o..o + w].copy_from_slice(&part[z * BLOCK * n_targets..z * BLOCK * n_targets + w]);
            }
        }
        SightGrid { lo, y, cell, dims: fine, targets: n_targets, masks, coarse, entries, slot }
    }
}

/// Fine cells from which some occluder can hide the target `t`: for each of them, on the safe side.
fn shadowed(bvh: &Bvh, t: [f32; 3], y: f32, lo: [f32; 2], cell: f32, dims: [usize; 2], coarse: usize) -> Vec<bool> {
    let mut out = vec![false; dims[0] * dims[1]];
    if t[1] - y < LOW {
        out.fill(true);
        return out;
    }
    let half = LAYER + MARGIN;
    let floor = f64::from(y - half);
    let ([tx, ty, tz], height) = (t.map(f64::from), f64::from(t[1] - y));
    let (lo64, cell64) = (lo.map(f64::from), f64::from(cell));
    // The shadow of a point `above` below the target's height, `far` from it on the ground, for the whole layer.
    let pad = |above: f64, far: f64| 0.02 + f64::from(MARGIN) * height / above + far * f64::from(half) / (height - f64::from(half));
    let mut near = Vec::new();
    // Whole nodes first: one whose shadow is a cell or two in size, or falls on marked cells only, is done. Dense
    // scenery (millions of triangles smaller than a cell) then costs about as much as the cells it covers.
    let mut stack = vec![0u32];
    while let Some(node) = stack.pop() {
        let Some((min, max, below)) = bvh.node(node) else { continue };
        if max[1] < y - half || min[1] > t[1] + MARGIN {
            continue;
        }
        let above = ty - f64::from(max[1]);
        if above > 0.02 && distance(t, min, max) >= NEAR {
            let (mut a, mut b, mut far) = ([f64::MAX; 2], [f64::MIN; 2], 0.0f64);
            for k in 0..8 {
                let g = height / (ty - if k & 4 == 0 { f64::from(min[1]).max(floor) } else { f64::from(max[1]) });
                let d = [
                    (f64::from(if k & 1 == 0 { min[0] } else { max[0] }) - tx) * g,
                    (f64::from(if k & 2 == 0 { min[2] } else { max[2] }) - tz) * g,
                ];
                far = far.max(d[0].hypot(d[1]));
                a = [a[0].min(tx + d[0]), a[1].min(tz + d[1])];
                b = [b[0].max(tx + d[0]), b[1].max(tz + d[1])];
            }
            let pad = pad(above, far);
            let cells = [0, 1].map(|k| {
                let at = |v: f64| ((v - lo64[k]) / cell64).floor().clamp(-1.0, dims[k] as f64) as isize;
                (at(a[k] - pad).max(0) as usize, at(b[k] + pad).min(dims[k] as isize - 1))
            });
            if cells.iter().any(|c| c.1 < c.0 as isize) {
                continue;
            }
            let [(x0, x1), (z0, z1)] = cells.map(|c| (c.0, c.1 as usize + 1));
            if (x1 - x0).max(z1 - z0) <= 2 {
                (z0..z1).for_each(|z| out[z * dims[0] + x0..z * dims[0] + x1].fill(true));
                continue;
            }
            if (x1 - x0) * (z1 - z0) <= 4096 && (z0..z1).all(|z| out[z * dims[0] + x0..z * dims[0] + x1].iter().all(|m| *m)) {
                continue;
            }
        }
        let tris = match below {
            Ok(tris) => tris,
            Err(children) => {
                stack.extend(children);
                continue;
            }
        };
        for tri in tris {
            let v = [tri.v0, add(tri.v0, tri.e1), add(tri.v0, tri.e2)];
            let (min, max) = ([0, 1, 2].map(|k| v[0][k].min(v[1][k]).min(v[2][k])), [0, 1, 2].map(|k| v[0][k].max(v[1][k]).max(v[2][k])));
            if max[1] < y - half || min[1] > t[1] + MARGIN {
                continue;
            }
            if distance(t, min, max) < NEAR {
                near.push(tri);
                continue;
            }
            // A shadow grows with the occluder's nearness to the target's height: cut into parts of similar growth. Above
            // the last one it lies outside of any map.
            let (low, high) = (f64::from(min[1]).max(floor), f64::from(max[1]));
            let mut below = height + f64::from(half);
            while below > 0.02 {
                let above = (below * 0.5).max(0.02);
                if ty - above > low && ty - below < high {
                    let mut p = [[0.0; 3]; 8];
                    let mut n = 3;
                    for k in 0..3 {
                        p[k] = v[k].map(f64::from);
                    }
                    (p, n) = clip(&p[..n], |q| q[1] - (ty - below).max(floor));
                    (p, n) = clip(&p[..n], |q| (ty - above) - q[1]);
                    if n > 0 {
                        // Where the ray through a point of the occluder meets the layer of origins.
                        let q: [[f64; 2]; 8] = std::array::from_fn(|k| {
                            let g = height / (ty - p[k][1]).max(1e-9);
                            [tx + (p[k][0] - tx) * g, tz + (p[k][2] - tz) * g]
                        });
                        let far = q[..n].iter().map(|q| (q[0] - tx).hypot(q[1] - tz)).fold(0.0, f64::max);
                        mark(&mut out, &q[..n], pad(above, far), lo64, cell64, dims);
                    }
                }
                if above <= 0.02 {
                    break;
                }
                below = above;
            }
        }
    }
    if !near.is_empty() {
        let m = MARGIN;
        let to = (t.map(|v| v - m), t.map(|v| v + m));
        for z in (0..dims[1]).step_by(coarse) {
            for x in (0..dims[0]).step_by(coarse) {
                let at = |v: usize, k: usize| lo[k] + v as f32 * cell;
                let from = ([at(x, 0) - m, y - half, at(z, 1) - m], [at(x + coarse, 0) + m, y + half, at(z + coarse, 1) + m]);
                if near.iter().any(|t| t.touches_hull(from, to)) {
                    for row in z..(z + coarse).min(dims[1]) {
                        out[row * dims[0] + x..row * dims[0] + (x + coarse).min(dims[0])].fill(true);
                    }
                }
            }
        }
    }
    out
}

/// The part of a convex polygon where `side` is not negative.
fn clip(p: &[[f64; 3]], side: impl Fn(&[f64; 3]) -> f64) -> ([[f64; 3]; 8], usize) {
    let (mut out, mut n) = ([[0.0; 3]; 8], 0);
    for k in 0..p.len() {
        let (a, b) = (p[k], p[(k + 1) % p.len()]);
        let (sa, sb) = (side(&a), side(&b));
        if sa >= 0.0 {
            out[n] = a;
            n += 1;
        }
        if (sa >= 0.0) != (sb >= 0.0) {
            let f = sa / (sa - sb);
            out[n] = [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * f);
            n += 1;
        }
    }
    (out, n)
}

/// Marks the cells within `pad` of a convex polygon.
fn mark(out: &mut [bool], p: &[[f64; 2]], pad: f64, lo: [f64; 2], cell: f64, dims: [usize; 2]) {
    let (z0, z1) = p.iter().fold((f64::MAX, f64::MIN), |(a, b), q| (a.min(q[1]), b.max(q[1])));
    let index = |v: f64, k: usize| ((v - lo[k]) / cell).floor().clamp(-1.0, dims[k] as f64) as isize;
    let rows = index(z0 - pad, 1).max(0)..=index(z1 + pad, 1).min(dims[1] as isize - 1);
    for row in rows {
        // The polygon's extent in x within the row and the pad around it.
        let (a, b) = (lo[1] + row as f64 * cell - pad, lo[1] + (row + 1) as f64 * cell + pad);
        let (mut x0, mut x1) = (f64::MAX, f64::MIN);
        for k in 0..p.len() {
            let (u, v) = (p[k], p[(k + 1) % p.len()]);
            let d = v[1] - u[1];
            let (mut f0, mut f1) = (0.0f64, 1.0f64);
            if d != 0.0 {
                let (g, h) = ((a - u[1]) / d, (b - u[1]) / d);
                (f0, f1) = (f0.max(g.min(h)), f1.min(g.max(h)));
            } else if u[1] < a || u[1] > b {
                continue;
            }
            if f0 <= f1 {
                for f in [f0, f1] {
                    let x = u[0] + (v[0] - u[0]) * f;
                    (x0, x1) = (x0.min(x), x1.max(x));
                }
            }
        }
        if x0 > x1 {
            continue;
        }
        let (c0, c1) = (index(x0 - pad, 0).max(0), index(x1 + pad, 0).min(dims[0] as isize - 1));
        if c0 <= c1 {
            let o = row as usize * dims[0];
            out[o + c0 as usize..=o + c1 as usize].fill(true);
        }
    }
}

fn distance(p: [f32; 3], lo: [f32; 3], hi: [f32; 3]) -> f32 {
    (0..3).map(|k| (lo[k] - p[k]).max(p[k] - hi[k]).max(0.0).powi(2)).sum::<f32>().sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bvh::{Tri, dot, sub};

    fn lamp(pos: [f32; 3], source_size: f32) -> BakeLight {
        let d = crate::bvh::normalize(sub([0.0; 3], pos));
        BakeLight { pos, dir: d, color: [1.0; 3], radius: 700.0, cos_inner: 0.9, cos_outer: 0.5, source_size }
    }

    /// Starting at a cell's entry gives every ray the answer it has from the root, and most need no ray at all.
    #[test]
    fn entries_keep_the_answer_of_every_ray() {
        let mut tris = vec![Tri::new([-100.0, 0.0, -100.0], [100.0, 0.0, 100.0], [100.0, 0.0, -100.0]), Tri::new([-100.0, 0.0, -100.0], [-100.0, 0.0, 100.0], [100.0, 0.0, 100.0])];
        let mut seed = 7u32;
        let mut rnd = |a: f32, b: f32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            a + (b - a) * (seed >> 8) as f32 / (1u32 << 24) as f32
        };
        for _ in 0..60 {
            let c = [rnd(-60.0, 60.0), rnd(0.0, 20.0), rnd(-60.0, 60.0)];
            let mut p = || add(c, [rnd(-6.0, 6.0), rnd(0.0, 6.0), rnd(-6.0, 6.0)]);
            tris.push(Tri::new(p(), p(), p()));
        }
        // Close to a target, and across a target's height.
        tris.push(Tri::new([199.0, 99.0, 40.2], [199.5, 99.2, 39.0], [199.2, 100.5, 40.0]));
        tris.push(Tri::new([150.0, 60.0, 30.0], [150.0, 60.0, 50.0], [150.0, 140.0, 40.0]));
        let bvh = Bvh::build(tris);
        let lights = [lamp([200.0, 100.0, 40.0], 0.0), lamp([-150.0, 220.0, -90.0], 50.0), BakeLight { radius: 20.0, ..lamp([0.0, 10.0, 0.0], 0.0) }];
        let g = SightGrid::new(&bvh, &lights, 0.03, [-100.0; 2], [100.0; 2], 2.0, 4);
        assert_eq!((g.slot.clone(), g.targets), (vec![Some(0), Some(1), None], 10));
        let words = g.targets.div_ceil(32);
        let (mut clear, mut deep, mut blocked) = (0, 0, 0);
        for c in 0..g.dims[0] * g.dims[1] {
            for (l, s) in lights.iter().zip(&g.slot) {
                let Some(s) = s else { continue };
                let ps = targets(l);
                // The probes are positions of the source the lamp term averages over.
                assert!(ps.iter().all(|p| l.positions().iter().any(|q| dot(sub(*p, *q), sub(*p, *q)) < 1e-4)));
                for _ in 0..4 {
                    let o = [
                        g.lo[0] + ((c % g.dims[0]) as f32 + rnd(0.0, 1.0)) * g.cell,
                        g.y + rnd(-LAYER, LAYER),
                        g.lo[1] + ((c / g.dims[0]) as f32 + rnd(0.0, 1.0)) * g.cell,
                    ];
                    let q = (rnd(0.0, 0.999) * ps.len() as f32) as usize;
                    let to = sub(ps[q], o);
                    let d = dot(to, to).sqrt();
                    let dir = scale(to, 1.0 / d);
                    let hit = bvh.occluded(o, dir, d - 0.05);
                    let t = *s as usize + q;
                    let free = g.masks[c * words + t / 32] >> (t % 32) & 1 != 0;
                    let coarse = c / g.dims[0] / g.coarse * g.dims[0].div_ceil(g.coarse) + c % g.dims[0] / g.coarse;
                    let e = if free { CLEAR } else { g.entries[coarse * g.targets + t] };
                    let from_entry = e != CLEAR && bvh.occluded_below(e, o, dir, d - 0.05, 0);
                    assert_eq!(hit, from_entry, "cell {c} entry {e}");
                    clear += usize::from(e == CLEAR);
                    deep += usize::from(e != CLEAR && e != 0);
                    blocked += usize::from(hit);
                }
            }
        }
        // Most of the free rays (eight rays per cell in all) are known to be free.
        let free = 8 * g.dims[0] * g.dims[1] - blocked;
        assert!(clear * 5 > free * 4 && deep > 500 && blocked > 500, "{clear} of {free} free, {deep} deep, {blocked} blocked");
    }
}
