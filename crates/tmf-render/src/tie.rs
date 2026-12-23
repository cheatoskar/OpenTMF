//! Order of blocks built into each other (`IMPROVED_DEPTH_ORDER`): two blocks with a face in the same plane z-fight,
//! stripes that jump with every movement of the camera. As TMVS's BlockOrder (blockorder.cpp) the block placed later
//! gets a rank above every earlier one it collides with and is drawn that much nearer; TMVS takes the blocks' grid
//! units, here the faces themselves decide, so that blocks of any place and rotation count and ordinary neighbours do not.

use std::collections::{HashMap, HashSet};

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
pub fn block_order(e: &tmf_scene::RenderSceneExtras) -> Vec<u32> {
    e.instance_corpus.iter().map(|c| c.map_or(0, |c| c + 1)).collect()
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
fn faces_overlap(a: &Face, b: &Face) -> bool {
    let over = a.hi.min(b.hi) - a.lo.max(b.lo);
    over.min_element() > -0.01 && over.to_array().iter().filter(|v| **v > OVERLAP).count() >= 2
}

/// Rank per part. `meshes[k]`: the scene mesh `Part::mesh` draws, if known.
pub(crate) fn ranks(parts: &[Part], meshes: &[tmf_scene::Mesh]) -> Vec<u8> {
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
                if x != y && faces_overlap(fa, fb) {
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
