//! Triangles of a scene for picking and for finding the ground, in a tree of boxes.

use glam::{Mat4, Vec3};
use tmf_scene::{RenderLayer, RenderScene};

const LEAF: usize = 8;
/// More are left out; a scene of that size does not draw either.
const MAX_TRIANGLES: usize = 6_000_000;
/// Steeper is a wall, nothing stands on it.
const LEVEL: f32 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub point: Vec3,
    /// Length 1, on the side the ray came from.
    pub normal: Vec3,
    /// What the host gave the triangle.
    pub tag: u32,
    pub way: f32,
}

impl Hit {
    pub fn is_level(&self) -> bool {
        self.normal.y > LEVEL
    }
}

struct Triangle {
    corners: [Vec3; 3],
    tag: u32,
}

impl Triangle {
    fn centre(&self) -> Vec3 {
        (self.corners[0] + self.corners[1] + self.corners[2]) / 3.0
    }
}

/// `count` triangles from `first` on; with none, `first` is the first of two child nodes.
#[derive(Clone, Copy)]
struct Node {
    lo: Vec3,
    hi: Vec3,
    first: u32,
    count: u32,
}

/// Group of triangles that cars drive through and nothing stands on.
pub const PASS: u32 = u32::MAX;

#[derive(Default)]
pub struct World {
    triangles: Vec<Triangle>,
    nodes: Vec<Node>,
    /// By tag; one without an entry is a group of its own.
    groups: Vec<u32>,
}

impl World {
    pub fn new(all: impl IntoIterator<Item = ([Vec3; 3], u32)>) -> World {
        let usable = all.into_iter().filter(|(t, _)| t.iter().all(|p| p.is_finite()));
        let mut triangles: Vec<_> = usable.take(MAX_TRIANGLES).map(|(corners, tag)| Triangle { corners, tag }).collect();
        let mut nodes = Vec::new();
        if triangles.is_empty() {
            return World::default();
        }
        let empty = Node { lo: Vec3::ZERO, hi: Vec3::ZERO, first: 0, count: 0 };
        nodes.push(empty);
        let mut open = vec![(0usize, 0usize, triangles.len())];
        while let Some((at, from, to)) = open.pop() {
            let part = &mut triangles[from..to];
            let (mut lo, mut hi) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
            let (mut near, mut far) = (lo, hi);
            for t in part.iter() {
                for p in t.corners {
                    (lo, hi) = (lo.min(p), hi.max(p));
                }
                (near, far) = (near.min(t.centre()), far.max(t.centre()));
            }
            let size = far - near;
            // `>` also ends with centres that overflowed.
            let splits = part.len() > LEAF && size.max_element() > 0.0;
            if !splits {
                nodes[at] = Node { lo, hi, first: from as u32, count: part.len() as u32 };
                continue;
            }
            let axis = if size.x >= size.y && size.x >= size.z { 0 } else { 1 + usize::from(size.z > size.y) };
            let half = part.len() / 2;
            part.select_nth_unstable_by(half, |a, b| a.centre()[axis].total_cmp(&b.centre()[axis]));
            let children = nodes.len();
            nodes.extend([empty, empty]);
            nodes[at] = Node { lo, hi, first: children as u32, count: 0 };
            open.extend([(children, from, from + half), (children + 1, from + half, to)]);
        }
        World { triangles, nodes, groups: Vec::new() }
    }

    /// Which tags belong together, as the same kind of ground or as [`PASS`].
    pub fn set_groups(&mut self, groups: Vec<u32>) {
        self.groups = groups;
    }

    pub fn group(&self, tag: u32) -> u32 {
        self.groups.get(tag as usize).copied().unwrap_or(tag)
    }

    /// What a player sees and touches of a track; the tag is the number of the material.
    pub fn of_scene(scene: &RenderScene) -> World {
        let shown = scene.instances.iter().filter(|i| i.visible && i.lod_level == 0 && i.layer == RenderLayer::World);
        World::new(shown.filter_map(|i| Some((i, scene.meshes.get(i.mesh as usize)?))).flat_map(|(i, mesh)| {
            let to_world = Mat4::from_cols_array_2d(&i.transform);
            let corner = move |k: u32| mesh.vertices.get(k as usize).map(|v| to_world.transform_point3(Vec3::from_array(v.position)));
            mesh.indices.chunks_exact(3).filter_map(move |t| Some(([corner(t[0])?, corner(t[1])?, corner(t[2])?], i.material)))
        }))
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Lowest and highest corner; `None` without triangles.
    pub fn bounds(&self) -> Option<(Vec3, Vec3)> {
        self.nodes.first().map(|n| (n.lo, n.hi))
    }

    /// The first triangle from either side at most `reach` metres away, without what is [`PASS`].
    pub fn ray(&self, from: Vec3, direction: Vec3, reach: f32) -> Option<Hit> {
        self.cast(from, direction, reach, false)
    }

    /// The first triangle of any group.
    pub fn pick(&self, from: Vec3, direction: Vec3, reach: f32) -> Option<Hit> {
        self.cast(from, direction, reach, true)
    }

    fn cast(&self, from: Vec3, direction: Vec3, reach: f32, all: bool) -> Option<Hit> {
        let d = direction.try_normalize()?;
        if self.nodes.is_empty() || !from.is_finite() {
            return None;
        }
        // Never zero, so that no NaN comes out of 0 * infinity.
        let inverse = Vec3::from_array(d.to_array().map(|v| 1.0 / if v.abs() < 1e-12 { 1e-12 } else { v }));
        let enters = |n: &Node, best: f32| {
            let (a, b) = ((n.lo - from) * inverse, (n.hi - from) * inverse);
            let (enter, leave) = (a.min(b).max_element().max(0.0), a.max(b).min_element());
            // A little wider: flat boxes would lose rays to rounding.
            (enter <= leave * 1.000_01 + 1e-4 && enter <= best).then_some(enter)
        };
        let mut best = reach;
        let mut found = None;
        let mut open = vec![0u32];
        while let Some(i) = open.pop() {
            let n = &self.nodes[i as usize];
            if enters(n, best).is_none() {
                continue;
            }
            if n.count == 0 {
                let [a, b] = [n.first, n.first + 1];
                let way = |i: u32| enters(&self.nodes[i as usize], best).unwrap_or(f32::INFINITY);
                open.extend(if way(a) <= way(b) { [b, a] } else { [a, b] });
                continue;
            }
            let leaf = &self.triangles[n.first as usize..(n.first + n.count) as usize];
            for t in leaf.iter().filter(|t| all || self.group(t.tag) != PASS) {
                if let Some((way, normal)) = meets(from, d, t.corners).filter(|(way, _)| *way <= best) {
                    best = way;
                    found = Some(Hit { point: from + d * way, normal, tag: t.tag, way });
                }
            }
        }
        found
    }

    /// Every triangle that may reach into the box, without what is [`PASS`].
    pub fn within(&self, lo: Vec3, hi: Vec3, mut each: impl FnMut([Vec3; 3])) {
        let mut open = if self.nodes.is_empty() { Vec::new() } else { vec![0u32] };
        while let Some(i) = open.pop() {
            let n = &self.nodes[i as usize];
            if !(n.lo.cmple(hi).all() && n.hi.cmpge(lo).all()) {
                continue;
            }
            if n.count == 0 {
                open.extend([n.first, n.first + 1]);
                continue;
            }
            let leaf = &self.triangles[n.first as usize..(n.first + n.count) as usize];
            leaf.iter().filter(|t| self.group(t.tag) != PASS).for_each(|t| each(t.corners));
        }
    }

    /// The first surface below a point `up` metres over `p`, down to `down` metres under it; `None` if that is a wall.
    pub fn ground(&self, p: Vec3, up: f32, down: f32) -> Option<Hit> {
        self.ray(p + Vec3::Y * up, Vec3::NEG_Y, up + down).filter(Hit::is_level)
    }
}

fn meets(from: Vec3, d: Vec3, [a, b, c]: [Vec3; 3]) -> Option<(f32, Vec3)> {
    let (e1, e2) = (b - a, c - a);
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-9 {
        return None;
    }
    let s = from - a;
    let u = s.dot(p) / det;
    let q = s.cross(e1);
    let v = d.dot(q) / det;
    let way = e2.dot(q) / det;
    // The edges belong to both neighbours, so a ray never slips between them.
    let inside = u >= -1e-5 && v >= -1e-5 && u + v <= 1.0 + 1e-5 && way >= 0.0;
    let normal = e1.cross(e2).try_normalize()?;
    inside.then_some((way, if normal.dot(d) > 0.0 { -normal } else { normal }))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Level square from `lo` to `hi` (x, z) at height `y`, cut into 1 m squares.
    pub fn floor(lo: [i32; 2], hi: [i32; 2], y: f32, tag: u32) -> Vec<([Vec3; 3], u32)> {
        let p = |x: i32, z: i32| Vec3::new(x as f32, y, z as f32);
        let cells = (lo[0]..hi[0]).flat_map(|x| (lo[1]..hi[1]).map(move |z| (x, z)));
        cells.flat_map(|(x, z)| [([p(x, z), p(x, z + 1), p(x + 1, z + 1)], tag), ([p(x, z), p(x + 1, z + 1), p(x + 1, z)], tag)]).collect()
    }

    /// Upright rectangle over the line from `a` to `b` (x, z).
    pub fn wall(a: [f32; 2], b: [f32; 2], height: f32, tag: u32) -> Vec<([Vec3; 3], u32)> {
        let p = |q: [f32; 2], y: f32| Vec3::new(q[0], y, q[1]);
        vec![([p(a, 0.0), p(b, 0.0), p(b, height)], tag), ([p(a, 0.0), p(b, height), p(a, height)], tag)]
    }

    #[test]
    fn the_nearest_triangle_wins_from_both_sides() {
        let mut all = floor([-20, -20], [20, 20], 0.0, 1);
        all.extend(floor([-5, -5], [5, 5], 4.0, 2));
        all.extend(wall([8.0, -5.0], [8.0, 5.0], 3.0, 3));
        let w = World::new(all);
        let down = |x: f32, z: f32| w.ray(Vec3::new(x, 50.0, z), Vec3::NEG_Y, 100.0).unwrap();
        assert_eq!((down(0.3, 0.4).tag, down(6.5, 0.4).tag), (2, 1));
        assert_eq!(down(0.0, 0.0).point.y, 4.0, "on an edge");
        let below = w.ray(Vec3::new(0.3, 1.0, 0.4), Vec3::Y, 10.0).unwrap();
        assert_eq!((below.tag, below.normal), (2, Vec3::NEG_Y), "the normal points to the viewer");
        assert_eq!(w.ray(Vec3::new(0.0, 1.0, 0.5), Vec3::X, 100.0).unwrap().tag, 3);
        assert!(w.ray(Vec3::new(0.0, 1.0, 0.5), Vec3::X, 7.0).is_none(), "out of reach");
        assert!(w.ground(Vec3::new(0.0, 0.0, 0.5), 2.0, 1.0).is_some_and(|h| h.tag == 1), "under the roof");
        assert_eq!(w.bounds().unwrap(), (Vec3::new(-20.0, 0.0, -20.0), Vec3::new(20.0, 4.0, 20.0)));
    }

    #[test]
    fn the_tree_finds_what_a_plain_search_finds() {
        let mut seed = 7u32;
        let mut next = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1 << 24) as f32
        };
        let mut point = |size: f32| Vec3::new(next(), next(), next()) * size;
        let all: Vec<_> = (0..600u32)
            .map(|i| {
                let at = point(100.0);
                ([at, at + point(12.0), at - point(12.0)], i)
            })
            .collect();
        let w = World::new(all.clone());
        for _ in 0..400 {
            let from = point(100.0);
            let d = point(2.0) - Vec3::ONE;
            let plain = all.iter().filter_map(|(t, _)| meets(from, d.normalize(), *t)).map(|m| m.0).min_by(f32::total_cmp);
            assert_eq!(w.ray(from, d, 1e6).map(|h| h.way), plain);
        }
    }

    #[test]
    fn trees_are_seen_but_not_stood_on() {
        let mut all = floor([-5, -5], [5, 5], 0.0, 0);
        all.extend(floor([-5, -5], [5, 5], 3.0, 1));
        let mut w = World::new(all);
        w.set_groups(vec![7, PASS]);
        let top = Vec3::new(0.3, 9.0, 0.4);
        assert_eq!(w.pick(top, Vec3::NEG_Y, 50.0).unwrap().tag, 1);
        assert_eq!(w.ray(top, Vec3::NEG_Y, 50.0).unwrap().tag, 0);
        assert_eq!((w.group(0), w.group(5)), (7, 5));
    }

    #[test]
    fn odd_input_does_no_harm() {
        assert!(World::new([]).ray(Vec3::ZERO, Vec3::X, 1.0).is_none());
        let one = [Vec3::ZERO, Vec3::X, Vec3::Z];
        let mut all = vec![(one, 0); 500];
        all.push(([Vec3::NAN, Vec3::X, Vec3::Z], 1));
        let w = World::new(all);
        assert!(w.ray(Vec3::new(0.2, 1.0, 0.2), Vec3::NEG_Y, 5.0).is_some());
        assert!(w.ray(Vec3::NAN, Vec3::NEG_Y, 5.0).is_none() && w.ray(Vec3::ZERO, Vec3::ZERO, 5.0).is_none());
    }
}
