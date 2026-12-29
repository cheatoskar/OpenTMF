//! Order of blocks built into each other (`IMPROVED_DEPTH_ORDER`): two blocks with a face in the same plane z-fight,
//! stripes that jump with every movement of the camera. As TMVS's BlockOrder (blockorder.cpp) the block placed later
//! gets a rank above every earlier one it collides with and is drawn that much nearer; TMVS takes the blocks' grid
//! units, here the faces themselves decide, so that blocks of any place and rotation count and ordinary neighbours do not.

use std::collections::HashMap;

use glam::{Mat4, Vec3};

/// Bits 24..27 of `GpuInstance::misc[3]`.
pub(crate) const SHIFT: u32 = 24;
const MAX_RANK: u8 = 15;
/// Faces closer than this (m) count as one plane; the depth offset of a rank is of the same order.
const SAME_PLANE: f32 = 0.0015;
/// Overlap (m) of two faces in their plane that shows.
const OVERLAP: f32 = 0.05;
const CELL: f32 = 32.0;

/// One drawn part of a block: its order (later placed = higher; the parts of one block share it), mesh and place.
#[derive(Clone, Copy)]
pub(crate) struct Part {
    pub block: u32,
    pub mesh: u32,
    pub transform: Mat4,
    pub two_sided: bool,
}

/// A plane of a mesh with the bounds of its triangles.
#[derive(Clone, Copy)]
struct Face {
    n: Vec3,
    p: Vec3,
    lo: Vec3,
    hi: Vec3,
}

/// The block of every scene instance for `SceneRenderer::set_instance_blocks`. The corpora stand in the order in which
/// the game places its mobils: the stadium, the terrain's zones, then the track's blocks one after the other.
/// Instances of the backdrop also carry [`BACKDROP`].
pub fn block_order(e: &tmf_scene::RenderSceneExtras) -> Vec<u32> {
    e.instance_corpus
        .iter()
        .map(|c| c.map_or(0, |c| (c + 1) | if e.corpora.get(c as usize).is_some_and(backdrop) { BACKDROP } else { 0 }))
        .collect()
}

/// Only the [`BACKDROP`] marks of [`block_order`]: the ranks stay with the order by origin (editor, whose blocks move).
pub fn backdrop_marks(e: &tmf_scene::RenderSceneExtras) -> Vec<u32> {
    block_order(e).into_iter().map(|b| b & BACKDROP).collect()
}

/// Mark in [`block_order`]: scene objects of the decoration that are in no shadow caster group.
pub(crate) const BACKDROP: u32 = 1 << 31;

/// analysis of the original executable are the low 12 bits of the second flag word of chunk 0x06003011 (analysis of the original executable in
/// the original executable). In the decorations' Scene3d files they are 0 for the landscape and the far plane, while the invisible
/// `*ShadowCaster` solid beside them has group 1 like the placed blocks (docs/befund-optik-1.md A4). Paths as the Scene3d files name
/// them. Not here: Stadium, Coast and Island, whose flags are not read yet; their backdrops cast as before.
pub(crate) const BACKDROPS: [&str; 34] = [
    r"Alpine\Media\Solid\AlpineSquare32.Solid.Gbx",
    r"Alpine\Media\Solid\AlpineFarClip32x32.Solid.Gbx",
    r"Alpine\Media\Solid\Base\10x150.Solid.Gbx",
    r"Alpine\Media\Solid\Base\10x150FarClip.Solid.Gbx",
    r"Alpine\Media\Solid\Base\20x60.Solid.Gbx",
    r"Alpine\Media\Solid\Base\20x60FarClip.Solid.Gbx",
    r"Alpine\Media\Solid\Base\30x30.Solid.Gbx",
    r"Alpine\Media\Solid\Base\30x30FarClip.Solid.Gbx",
    r"Alpine\Media\Solid\Base\45x45.Solid.Gbx",
    r"Alpine\Media\Solid\Base\45x45FarClip.Solid.Gbx",
    r"Bay\Media\Solid\Other\BaySquare32.Solid.Gbx",
    r"Bay\Media\Solid\Other\BayFarClip.Solid.Gbx",
    r"Bay\Media\Solid\Other\BaySquare45.Solid.Gbx",
    r"Bay\Media\Solid\Other\BayFarClip45x45.Solid.Gbx",
    r"Rally\Media\Solid\RallySquare32.Solid.Gbx",
    r"Rally\Media\Solid\RallyFarClip32x32.Solid.Gbx",
    r"Rally\Media\Solid\Base\10x150.Solid.Gbx",
    r"Rally\Media\Solid\Base\10x150FarClip.Solid.Gbx",
    r"Rally\Media\Solid\Base\20x60.Solid.Gbx",
    r"Rally\Media\Solid\Base\20x60FarClip.Solid.Gbx",
    r"Rally\Media\Solid\Base\30x30.Solid.Gbx",
    r"Rally\Media\Solid\Base\30x30FarClip.Solid.Gbx",
    r"Rally\Media\Solid\Base\45x45.Solid.Gbx",
    r"Rally\Media\Solid\Base\45x45FarClip.Solid.Gbx",
    r"Speed\Media\Solid\Square32.Solid.Gbx",
    r"Speed\Media\Solid\SpeedFarClip32x32.Solid.Gbx",
    r"Speed\Media\Solid\Base\10x150.Solid.Gbx",
    r"Speed\Media\Solid\Base\10x150FarClip.Solid.Gbx",
    r"Speed\Media\Solid\Base\20x60.Solid.Gbx",
    r"Speed\Media\Solid\Base\20x60FarClip.Solid.Gbx",
    r"Speed\Media\Solid\Base\30x30.Solid.Gbx",
    r"Speed\Media\Solid\Base\30x30FarClip.Solid.Gbx",
    r"Speed\Media\Solid\Base\45x45.Solid.Gbx",
    r"Speed\Media\Solid\Base\45x45FarClip.Solid.Gbx",
];

/// The paks hold the solids under hashed names, and the corpora carry those.
fn backdrop(c: &tmf_scene::LightmapCorpus) -> bool {
    static NAMES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    let names = NAMES.get_or_init(|| {
        #[cfg(feature = "pak")]
        let packed = BACKDROPS.iter().filter_map(|p| tmf_pak::paths::hash_pack_path(p));
        #[cfg(not(feature = "pak"))]
        let packed = std::iter::empty();
        BACKDROPS.iter().map(|p| p.to_string()).chain(packed).collect()
    });
    names.iter().any(|n| n.eq_ignore_ascii_case(&c.solid_path))
}

fn normal_key(n: Vec3) -> [i16; 3] {
    // Off the usual directions (0, 1, 45 degrees, 1:2), which would otherwise sit on a border of two keys.
    n.to_array().map(|v| (v * 200.0 + 0.3137).floor() as i16)
}

fn faces(m: &tmf_scene::Mesh) -> Vec<Face> {
    let mut by_plane: HashMap<([i16; 3], i32), (Face, f32)> = HashMap::new();
    for t in m.indices.chunks_exact(3) {
        let Some([a, b, c]) = tri(m, t) else { continue };
        let cross = (b - a).cross(c - a);
        let area = cross.length() * 0.5;
        if area < 1e-4 {
            continue;
        }
        let n = cross / (2.0 * area);
        let (lo, hi) = (a.min(b).min(c), a.max(b).max(c));
        let e = by_plane.entry((normal_key(n), (n.dot(a) / SAME_PLANE).round() as i32)).or_insert((Face { n, p: a, lo, hi }, 0.0));
        e.0.lo = e.0.lo.min(lo);
        e.0.hi = e.0.hi.max(hi);
        e.1 += area;
    }
    by_plane.into_values().filter(|(_, area)| *area > 0.05).map(|(f, _)| f).collect()
}

fn tri(m: &tmf_scene::Mesh, t: &[u32]) -> Option<[Vec3; 3]> {
    let v = |k: usize| m.vertices.get(t[k] as usize).map(|v| Vec3::from_array(v.position));
    Some([v(0)?, v(1)?, v(2)?])
}

fn world_box(m: &Mat4, lo: Vec3, hi: Vec3) -> (Vec3, Vec3) {
    let c = m.transform_point3((lo + hi) * 0.5);
    let h = (hi - lo) * 0.5;
    let r = m.x_axis.truncate().abs() * h.x + m.y_axis.truncate().abs() * h.y + m.z_axis.truncate().abs() * h.z;
    (c - r, c + r)
}

#[cfg(test)]
fn cells(lo: Vec3, hi: Vec3) -> impl Iterator<Item = (i32, i32)> {
    let c = |v: f32| (v / CELL).floor() as i32;
    let (x0, x1, z0, z1) = (c(lo.x), c(hi.x), c(lo.z), c(hi.z));
    (x0..=x1).flat_map(move |x| (z0..=z1).map(move |z| (x, z)))
}

/// The boxes share more than a touching side; a flat part inside the other counts.
fn boxes_meet(a: (Vec3, Vec3), b: (Vec3, Vec3)) -> bool {
    let over = a.1.min(b.1) - a.0.max(b.0);
    let thin = (a.1 - a.0).min(b.1 - b.0);
    (0..3).all(|k| over[k] > OVERLAP.min(0.5 * thin[k]) - SAME_PLANE)
}

/// Bounds of two faces of one plane overlap in the plane.
fn faces_overlap(a: (Vec3, Vec3), b: (Vec3, Vec3)) -> bool {
    let over = a.1.min(b.1) - a.0.max(b.0);
    over.min_element() > -0.01 && over.to_array().iter().filter(|v| **v > OVERLAP).count() >= 2
}

/// Runs `f` over `0..n` in blocks on all cores, results in order of the blocks.
fn on_all_cores<T: Send>(n: usize, f: impl Fn(std::ops::Range<usize>) -> Vec<T> + Sync) -> Vec<T> {
    let cores = std::thread::available_parallelism().map_or(2, |c| c.get()).min(8);
    if n < 64 || cores == 1 {
        return f(0..n);
    }
    // Several blocks per core: the parts of the stadium around the track are much larger than the others.
    let step = n.div_ceil(cores * 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut out: Vec<(usize, Vec<T>)> = std::thread::scope(|s| {
        let run = || {
            let mut own = Vec::new();
            loop {
                let at = next.fetch_add(step, std::sync::atomic::Ordering::Relaxed);
                if at >= n {
                    return own;
                }
                own.push((at, f(at..(at + step).min(n))));
            }
        };
        let jobs: Vec<_> = (0..cores).map(|_| s.spawn(run)).collect();
        jobs.into_iter().flat_map(|j| j.join().unwrap_or_else(|e| std::panic::resume_unwind(e))).collect()
    });
    out.sort_unstable_by_key(|o| o.0);
    out.into_iter().flat_map(|o| o.1).collect()
}

/// First and last cell along x and z.
type Cells = [i32; 4];

fn cell_range(lo: Vec3, hi: Vec3) -> Cells {
    let c = |v: f32| (v / CELL).floor() as i32;
    [c(lo.x), c(hi.x), c(lo.z), c(hi.z)]
}

fn all_of(r: Cells) -> impl Iterator<Item = (i32, i32)> {
    (r[0]..=r[1]).flat_map(move |x| (r[2]..=r[3]).map(move |z| (x, z)))
}

/// The cells two ranges share.
fn common(a: Cells, b: Cells) -> Option<Cells> {
    let r = [a[0].max(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].min(b[3])];
    (r[0] <= r[1] && r[2] <= r[3]).then_some(r)
}

/// Seas and hills around the map span 100000 cells and more: such a box or face is not laid out over its cells.
fn wide(r: Cells) -> bool {
    i64::from(r[1] - r[0] + 1) * i64::from(r[3] - r[2] + 1) > 64
}

/// The cells of a face for its plane's buckets. A face without depth along one axis can only overlap another one along
/// both others, so there its rims do not count: strips of grass as long as a cell would else fill the neighbours, too.
fn face_cells(lo: Vec3, hi: Vec3) -> Cells {
    let d = hi - lo;
    let rim = 0.4 * OVERLAP;
    let shrink = |k: usize| if d.min_element() <= OVERLAP && d[k] > OVERLAP { rim } else { 0.0 };
    let r = Vec3::new(shrink(0), 0.0, shrink(2));
    cell_range(lo + r, hi - r)
}

/// One side of a face in the world.
#[derive(Clone, Copy)]
struct Side {
    part: u32,
    n: Vec3,
    at: Vec3,
    lo: Vec3,
    hi: Vec3,
}

impl Side {
    /// The two half-shifted rows of buckets of the plane in a cell: planes closer than SAME_PLANE share at least one.
    /// From the cell's middle, so that a tiny tilt does not grow over the whole map.
    fn rows(&self, c: (i32, i32)) -> [i32; 2] {
        let d = self.n.dot(self.at - Vec3::new((c.0 as f32 + 0.5) * CELL, 0.0, (c.1 as f32 + 0.5) * CELL)) / (2.0 * SAME_PLANE);
        [2 * d.floor() as i32, 2 * (d + 0.5).floor() as i32 + 1]
    }

    /// Both lie in one plane in some cell they share.
    fn same_plane(&self, o: &Side) -> bool {
        let Some(r) = common(face_cells(self.lo, self.hi), face_cells(o.lo, o.hi)) else { return false };
        let near = self.rows((r[0], r[2]))[0].abs_diff(o.rows((r[0], r[2]))[0]) < 8;
        (near || self.n != o.n)
            && all_of(r).any(|c| {
                let (a, b) = (self.rows(c), o.rows(c));
                a[0] == b[0] || a[1] == b[1]
            })
    }
}

fn bucket(n: [i16; 3], c: (i32, i32), d: i32) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let [a, b, e] = n.map(|v| v as u16 as u64);
    for v in [a | b << 16 | e << 32, c.0 as u32 as u64 | (c.1 as u32 as u64) << 32, d as u32 as u64] {
        h = (h ^ v).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        h ^= h >> 32;
    }
    h
}

/// Rank per part. `meshes[k]`: the scene mesh `Part::mesh` draws, if known.
pub(crate) fn ranks(parts: &[Part], meshes: &[tmf_scene::Mesh]) -> Vec<u8> {
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    let mut used: Vec<u32> = parts.iter().map(|p| p.mesh).collect();
    used.sort_unstable();
    used.dedup();
    let place = |mesh: u32| used.binary_search(&mesh).unwrap_or(0);
    let local = on_all_cores(used.len(), |r| {
        r.map(|k| meshes.get(used[k] as usize).map_or((Vec3::ZERO, Vec3::ZERO), |m| crate::scene::mesh_aabb(&m.vertices))).collect()
    });
    let bounds: Vec<(Vec3, Vec3)> = parts
        .iter()
        .map(|p| {
            let (lo, hi) = local[place(p.mesh)];
            world_box(&p.transform, lo, hi)
        })
        .collect();
    // Parts that stand in another block's box at all.
    let ranges: Vec<Cells> = bounds.iter().map(|b| cell_range(b.0, b.1)).collect();
    let mut candidate = vec![false; parts.len()];
    let mut meet = |a: usize, b: usize| {
        if parts[a].block != parts[b].block && !(candidate[a] && candidate[b]) && boxes_meet(bounds[a], bounds[b]) {
            candidate[a] = true;
            candidate[b] = true;
        }
    };
    let mut grid: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
    for (k, r) in ranges.iter().enumerate() {
        if wide(*r) {
            (0..parts.len()).filter(|&o| (o < k || !wide(ranges[o])) && common(*r, ranges[o]).is_some()).for_each(|o| meet(k, o));
        } else {
            for c in all_of(*r) {
                grid.entry(c).or_default().push(k as u32);
            }
        }
    }
    for list in grid.values() {
        for (i, &a) in list.iter().enumerate() {
            for &b in &list[i + 1..] {
                meet(a as usize, b as usize);
            }
        }
    }
    let candidates: Vec<u32> = (0..parts.len() as u32).filter(|k| candidate[*k as usize]).collect();
    let mut wanted = vec![false; used.len()];
    for k in &candidates {
        wanted[place(parts[*k as usize].mesh)] = true;
    }
    let mesh_faces: Vec<Vec<Face>> = on_all_cores(used.len(), |r| {
        r.map(|k| if wanted[k] { meshes.get(used[k] as usize).map(faces).unwrap_or_default() } else { Vec::new() }).collect()
    });
    let sides = |k: u32| {
        let p = &parts[k as usize];
        mesh_faces[place(p.mesh)].iter().flat_map(move |f| {
            let (lo, hi) = world_box(&p.transform, f.lo, f.hi);
            let n = p.transform.transform_vector3(f.n).normalize_or_zero();
            let at = p.transform.transform_point3(f.p);
            [n, -n].into_iter().take(if p.two_sided { 2 } else { 1 }).map(move |n| Side { part: k, n, at, lo, hi })
        })
    };
    // (later block, earlier block) of two faces in one plane
    let pair = |a: &Side, b: &Side| {
        let (x, y) = (parts[a.part as usize].block, parts[b.part as usize].block);
        (x != y && faces_overlap((a.lo, a.hi), (b.lo, b.hi))).then(|| (x.max(y), x.min(y)))
    };
    // The wide faces, compared one by one with everything that looks the same way.
    let mut wide_sides: HashMap<[i16; 3], Vec<Side>> = HashMap::new();
    for s in candidates.iter().filter(|k| wide(ranges[**k as usize])).flat_map(|&k| sides(k)) {
        if wide(face_cells(s.lo, s.hi)) {
            wide_sides.entry(normal_key(s.n)).or_default().push(s);
        }
    }
    // Most buckets hold one block alone (each strip of grass has a plane of its own): find the others first.
    const SLOTS: usize = 1 << 22;
    const SEVERAL: u32 = u32::MAX;
    let slots: Vec<AtomicU32> = std::iter::repeat_with(|| AtomicU32::new(0)).take(SLOTS).collect();
    let slot = |key: u64| &slots[key as usize % SLOTS];
    let each = |r: std::ops::Range<usize>, out: &mut dyn FnMut(u64, &Side)| {
        for s in candidates[r].iter().flat_map(|&k| sides(k)) {
            let (key, r) = (normal_key(s.n), face_cells(s.lo, s.hi));
            if !wide(r) {
                for c in all_of(r) {
                    s.rows(c).into_iter().for_each(|d| out(bucket(key, c, d), &s));
                }
            }
        }
    };
    let mut over: Vec<(u32, u32)> = on_all_cores(candidates.len(), |r| {
        each(r.clone(), &mut |key, s| {
            let own = parts[s.part as usize].block.wrapping_add(1).clamp(1, SEVERAL - 1);
            if let Err(was) = slot(key).compare_exchange(0, own, Relaxed, Relaxed)
                && was != own
            {
                slot(key).store(SEVERAL, Relaxed);
            }
        });
        let mut v = Vec::new();
        if !wide_sides.is_empty() {
            for s in candidates[r].iter().flat_map(|&k| sides(k)) {
                for w in wide_sides.get(&normal_key(s.n)).into_iter().flatten().filter(|w| w.part != s.part) {
                    v.extend(pair(&s, w).filter(|_| s.same_plane(w)));
                }
            }
            v.sort_unstable();
            v.dedup();
        }
        v
    });
    // The rest, split by key so that every core sorts and compares its own share.
    const SHARES: usize = 64;
    let found: Vec<Vec<Vec<(u64, Side)>>> = on_all_cores(candidates.len(), |r| {
        let mut v = vec![Vec::new(); SHARES];
        each(r, &mut |key, s| {
            if slot(key).load(Relaxed) == SEVERAL {
                v[(key >> 58) as usize].push((key, *s));
            }
        });
        vec![v]
    });
    over.extend(on_all_cores(SHARES, |shares| {
        let mut v = Vec::new();
        for share in shares {
            let mut all: Vec<&(u64, Side)> = found.iter().flat_map(|f| &f[share]).collect();
            all.sort_unstable_by_key(|e| e.0);
            for list in all.chunk_by(|a, b| a.0 == b.0) {
                for (i, a) in list.iter().enumerate() {
                    v.extend(list[i + 1..].iter().filter_map(|b| pair(&a.1, &b.1)));
                }
            }
        }
        v.sort_unstable();
        v.dedup();
        v
    }));
    over.sort_unstable();
    over.dedup();
    let mut rank: HashMap<u32, u8> = HashMap::new();
    for list in over.chunk_by(|a, b| a.0 == b.0) {
        let below = list.iter().map(|(_, a)| rank.get(a).copied().unwrap_or(0)).max().unwrap_or(0);
        rank.insert(list[0].0, (below + 1).min(MAX_RANK));
    }
    parts.iter().map(|p| rank.get(&p.block).copied().unwrap_or(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn landscape_and_far_plane_are_backdrop() {
        let c = |path: &str| tmf_scene::LightmapCorpus { solid_path: path.into(), ..Default::default() };
        let e = tmf_scene::RenderSceneExtras {
            instance_corpus: vec![Some(0), Some(1), Some(2), Some(3), Some(4), None],
            corpora: vec![
                c(r"Speed\Media\Solid\Base\45x45.Solid.Gbx"),
                c(r"Speed\Media\Solid\Base\45x45FarClip.Solid.Gbx"),
                c(r"Speed\Media\Solid\Base\45x45ShadowCaster.Solid.Gbx"),
                c(r"Speed\Media\Solid\Bridge\Base.Solid.Gbx"),
                c(r"Stadium\Media\Solid\Zone\Square32.Solid.Gbx"),
            ],
            ..Default::default()
        };
        assert_eq!(block_order(&e), [1 | BACKDROP, 2 | BACKDROP, 3, 4, 5, 0]);
    }

    /// Real tracks name the solids as the paks do: these are the landscape and the shadow caster of DesertA2.
    #[cfg(feature = "pak")]
    #[test]
    fn packed_names_are_backdrop_too() {
        let c = |path: &str| backdrop(&tmf_scene::LightmapCorpus { solid_path: path.into(), ..Default::default() });
        assert!(c(r"Speed\Media\Solid\414B17B2234A94879EF29F552CCB9E5DBC"));
        assert!(!c(r"Speed\Media\Solid\02E8828A955C568CBA6D73DD18BB4990DB"));
    }

    /// The plain way with a list per bucket (until 24.12.2026), which `ranks` has to match.
    fn plain_ranks(parts: &[Part], meshes: &[tmf_scene::Mesh]) -> Vec<u8> {
        let bounds: Vec<(Vec3, Vec3)> = {
            let mut local: HashMap<u32, (Vec3, Vec3)> = HashMap::new();
            parts
                .iter()
                .map(|p| {
                    let (lo, hi) = *local
                        .entry(p.mesh)
                        .or_insert_with(|| meshes.get(p.mesh as usize).map_or((Vec3::ZERO, Vec3::ZERO), |m| crate::scene::mesh_aabb(&m.vertices)));
                    world_box(&p.transform, lo, hi)
                })
                .collect()
        };
        // Parts that stand in another block's box at all.
        let mut grid: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
        for (k, (lo, hi)) in bounds.iter().enumerate() {
            for c in cells(*lo, *hi) {
                grid.entry(c).or_default().push(k as u32);
            }
        }
        let mut candidate = vec![false; parts.len()];
        for list in grid.values() {
            for (i, &a) in list.iter().enumerate() {
                let a = a as usize;
                for &b in &list[i + 1..] {
                    let b = b as usize;
                    if parts[a].block != parts[b].block && !(candidate[a] && candidate[b]) && boxes_meet(bounds[a], bounds[b]) {
                        candidate[a] = true;
                        candidate[b] = true;
                    }
                }
            }
        }
        let mut mesh_faces: HashMap<u32, Vec<Face>> = HashMap::new();
        type Key = ([i16; 3], (i32, i32), i32);
        let mut planes: HashMap<Key, Vec<(u32, Face)>> = HashMap::new();
        for (k, p) in parts.iter().enumerate().filter(|(k, _)| candidate[*k]) {
            let local = mesh_faces.entry(p.mesh).or_insert_with(|| meshes.get(p.mesh as usize).map(faces).unwrap_or_default());
            for f in local.iter() {
                let (lo, hi) = world_box(&p.transform, f.lo, f.hi);
                let n = p.transform.transform_vector3(f.n).normalize_or_zero();
                let w = Face { n, p: p.transform.transform_point3(f.p), lo, hi };
                for n in [n, -n].into_iter().take(if p.two_sided { 2 } else { 1 }) {
                    for c in cells(lo, hi) {
                        // From the cell's middle, so that a tiny tilt does not grow over the whole map.
                        let d = n.dot(w.p - Vec3::new((c.0 as f32 + 0.5) * CELL, 0.0, (c.1 as f32 + 0.5) * CELL)) / (2.0 * SAME_PLANE);
                        // Two half-shifted rows of buckets: planes closer than SAME_PLANE share at least one.
                        for key in [2 * d.floor() as i32, 2 * (d + 0.5).floor() as i32 + 1] {
                            planes.entry((normal_key(n), c, key)).or_default().push((k as u32, w));
                        }
                    }
                }
            }
        }
        let mut later: HashMap<u32, HashSet<u32>> = HashMap::new();
        for list in planes.values() {
            for (i, (a, fa)) in list.iter().enumerate() {
                for (b, fb) in &list[i + 1..] {
                    let (x, y) = (parts[*a as usize].block, parts[*b as usize].block);
                    if x != y && faces_overlap((fa.lo, fa.hi), (fb.lo, fb.hi)) {
                        later.entry(x.max(y)).or_default().insert(x.min(y));
                    }
                }
            }
        }
        let mut order: Vec<u32> = later.keys().copied().collect();
        order.sort_unstable();
        let mut rank: HashMap<u32, u8> = HashMap::new();
        for b in order {
            let below = later[&b].iter().map(|a| rank.get(a).copied().unwrap_or(0)).max().unwrap_or(0);
            rank.insert(b, (below + 1).min(MAX_RANK));
        }
        parts.iter().map(|p| rank.get(&p.block).copied().unwrap_or(0)).collect()
    }

    fn slab(w: f32, h: f32, d: f32) -> tmf_scene::Mesh {
        let p = |x: f32, y: f32, z: f32| tmf_scene::Vertex { position: [x * w, y * h, z * d], normal: [0.0, 1.0, 0.0], color: [1.0; 4], uv0: [0.0; 2] };
        tmf_scene::Mesh {
            vertices: vec![
                p(0.0, 0.0, 0.0), p(1.0, 0.0, 0.0), p(1.0, 0.0, 1.0), p(0.0, 0.0, 1.0),
                p(0.0, 1.0, 0.0), p(1.0, 1.0, 0.0), p(1.0, 1.0, 1.0), p(0.0, 1.0, 1.0),
            ],
            indices: vec![
                4, 6, 5, 4, 7, 6, 0, 1, 2, 0, 2, 3, 0, 4, 5, 0, 5, 1, 1, 5, 6, 1, 6, 2, 2, 6, 7, 2, 7, 3, 3, 7, 4, 3, 4, 0,
            ],
        }
    }

    fn part(block: u32, mesh: u32, t: Mat4) -> Part {
        Part { block, mesh, transform: t, two_sided: false }
    }

    #[test]
    fn later_block_wins_whatever_its_place_and_rotation() {
        let meshes = [slab(32.0, 8.0, 32.0), slab(64.0, 8.0, 32.0)];
        let turned = Mat4::from_translation(Vec3::new(1032.0, 40.0, 1000.0)) * Mat4::from_rotation_y(-std::f32::consts::FRAC_PI_2);
        let parts = [
            part(7, 0, Mat4::from_translation(Vec3::new(1000.0, 40.0, 1000.0))),
            // reaches from its own cell into the first block's
            part(3, 1, Mat4::from_translation(Vec3::new(968.0, 40.0, 1000.0))),
            part(9, 0, turned),
            // the same block's second part takes its rank
            part(9, 0, Mat4::from_translation(Vec3::new(2000.0, 0.0, 0.0))),
        ];
        assert_eq!(ranks(&parts, &meshes), [1, 0, 2, 2]);
    }

    #[test]
    fn neighbours_and_stacks_keep_their_depth() {
        let meshes = [slab(32.0, 8.0, 32.0)];
        let at = |x: f32, y: f32, z: f32| Mat4::from_translation(Vec3::new(x, y, z));
        let parts = [part(0, 0, at(0.0, 0.0, 0.0)), part(1, 0, at(32.0, 0.0, 0.0)), part(2, 0, at(0.0, 8.0, 0.0)), part(3, 0, at(0.3, 16.4, 0.3)), part(4, 0, at(0.0, 16.0, 0.0))];
        assert_eq!(ranks(&parts, &meshes), [0; 5]);
    }

    /// Seas and hills far wider than the track among small blocks, some in the plane of the sea.
    #[test]
    fn wide_faces_rank_as_in_the_plain_way() {
        let meshes = [slab(4000.0, 2.0, 3000.0), slab(32.0, 2.0, 32.0), slab(600.0, 2.0, 40.0)];
        let mut parts = vec![
            part(1, 0, Mat4::from_translation(Vec3::new(-1500.0, 0.0, -1000.0))),
            part(2, 0, Mat4::from_translation(Vec3::new(-1400.0, 0.0, -900.0))),
            part(3, 0, Mat4::from_translation(Vec3::new(-1400.0, 9.0, -900.0))),
            part(4, 2, Mat4::from_translation(Vec3::new(50.0, 0.0, 70.0)) * Mat4::from_rotation_y(0.4)),
        ];
        for k in 0..40u32 {
            let (x, z) = ((k % 8) as f32 * 40.0, (k / 8) as f32 * 33.0);
            let y = [0.0, 3.0, 9.0, 0.001][k as usize % 4];
            let mut p = part(5 + k, 1, Mat4::from_translation(Vec3::new(x, y, z)) * Mat4::from_rotation_y(k as f32 * 0.7));
            p.two_sided = k % 3 == 0;
            parts.push(p);
        }
        let r = ranks(&parts, &meshes);
        assert_eq!(r, plain_ranks(&parts, &meshes));
        assert!(r[1] == 1 && r[2] == 0 && r.iter().max() > Some(&5), "{r:?}");
    }

    /// `TMF_TIE_TRACKS`: tracks separated by `;`, default two of the campaign.
    #[cfg(feature = "fv")]
    #[test]
    #[ignore = "needs the game packs and the ForeverValidator DLL"]
    fn campaign_tracks_keep_their_ranks() {
        use tmf_scene::Simulation;
        let packs = tmf_paths::find_packs(None).expect("packs");
        let c = packs.parent().unwrap().join("GameData/Tracks/Campaigns");
        let tracks = std::env::var("TMF_TIE_TRACKS").map_or_else(
            |_| vec![c.join("Nations/White/A01-Race.Challenge.Gbx"), c.join("United/Race/Rally/White/RallyA1.Challenge.Gbx")],
            |v| v.split(';').map(Into::into).collect(),
        );
        for t in tracks {
            let sim = tmf_physics::ForeverSimulation::open(&packs, &t, tmf_scene::Mode::Live).unwrap();
            let s = sim.render_scene().unwrap();
            let blocks = block_order(&sim.render_scene_extras().unwrap().unwrap()).into_iter().map(|b| b & !BACKDROP);
            // Every third mesh stands for the cut-out and blended ones.
            let parts: Vec<Part> = s
                .instances
                .iter()
                .zip(blocks)
                .filter(|(i, _)| i.visible && i.lod_level == 0 && i.layer == tmf_scene::RenderLayer::World)
                .map(|(i, block)| Part { block, mesh: i.mesh, transform: Mat4::from_cols_array_2d(&i.transform), two_sided: i.material % 3 == 0 })
                .collect();
            let t0 = std::time::Instant::now();
            let new = ranks(&parts, &s.meshes);
            let t1 = std::time::Instant::now();
            let old = plain_ranks(&parts, &s.meshes);
            println!(
                "{}: {} parts, {} ranked, {:.0} ms, before {:.0} ms",
                t.display(),
                parts.len(),
                old.iter().filter(|r| **r > 0).count(),
                (t1 - t0).as_secs_f64() * 1e3,
                t1.elapsed().as_secs_f64() * 1e3
            );
            assert_eq!(new.iter().zip(&old).filter(|(a, b)| a != b).count(), 0, "{}", t.display());
        }
    }
}
