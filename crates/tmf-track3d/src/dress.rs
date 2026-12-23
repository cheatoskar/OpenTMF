//! What a model does not have to bring: checkpoints that reach across everything a car can drive on at their place, so
//! that nobody drives past one, and a finish line with a banner between two posts.

use glam::Vec3;
use tmf_scene::{Instance, Material, Mesh, RenderLayer, Vertex};

use crate::mesh::{Collision, MATERIAL_PREFIX, TEXTURE_PREFIX, Visual, WHITE};
use crate::model::{ImageData, ModelMaterial};
use crate::settings::{Gate, Place};
use crate::surface::Surface;

const STEP_M: f32 = 0.25;
const MOST_M: f32 = 150.0;
/// A hole this wide ends the way.
const HOLE_M: f32 = 2.0;
/// Ground of another kind this wide lies between two roads and not within one.
const STRIP_M: f32 = 3.0;
const GATE_HEIGHT_M: f32 = 12.0;

struct Cut {
    /// Across (to the left) and up from the place, `a` further right.
    a: [f32; 2],
    b: [f32; 2],
    floor: bool,
    surface: u8,
}

/// The collision cut by the upright plane across the heading of a place.
struct Section(Vec<Cut>);

#[derive(Clone, Copy, Debug, PartialEq)]
struct Reach {
    road: f32,
    full: f32,
    lowest: f32,
}

impl Section {
    fn at(c: &Collision, place: &Place) -> Section {
        let [left, _, forward] = place.axes().map(Vec3::from_array);
        let origin = Vec3::from_array(place.ground);
        let cuts = c.triangles.iter().zip(&c.surfaces).filter_map(|(t, surface)| {
            let p = [0, 1, 2].map(|i| c.positions.get(t[i] as usize).map_or(Vec3::ZERO, |p| Vec3::from_array(*p)) - origin);
            let d = p.map(|v| v.dot(forward));
            let mut hits = [(0, 1), (1, 2), (2, 0)]
                .into_iter()
                .filter(|&(i, j)| (d[i] < 0.0) != (d[j] < 0.0))
                .map(|(i, j)| p[i].lerp(p[j], d[i] / (d[i] - d[j])))
                .map(|v| [v.dot(left), v.y]);
            let (a, b) = (hits.next()?, hits.next()?);
            let (a, b) = if a[0] <= b[0] { (a, b) } else { (b, a) };
            let floor = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero().y.abs() > 0.5;
            Some(Cut { a, b, floor, surface: *surface })
        });
        Section(cuts.collect())
    }

    /// Height and surface at `u` near the height `y`.
    fn floor(&self, u: f32, y: f32) -> Option<(f32, u8)> {
        let over = self.0.iter().filter(|c| c.floor && (c.a[0]..=c.b[0]).contains(&u));
        let heights = over.map(|c| {
            let k = if c.b[0] > c.a[0] { (u - c.a[0]) / (c.b[0] - c.a[0]) } else { 0.0 };
            (c.a[1] + k * (c.b[1] - c.a[1]), c.surface)
        });
        heights.filter(|(h, _)| (y - 1.5..y + 0.7).contains(h)).max_by(|a, b| a.0.total_cmp(&b.0))
    }

    fn wall(&self, from: f32, to: f32, y: f32) -> bool {
        let (lo, hi) = (from.min(to), from.max(to));
        self.0.iter().any(|c| {
            let (low, high) = (c.a[1].min(c.b[1]), c.a[1].max(c.b[1]));
            !c.floor && c.a[0] <= hi && c.b[0] >= lo && high > y + 0.4 && low < y + 1.5
        })
    }

    /// How far road and drivable ground go to one side (`side`: 1 left, -1 right); `None`: no ground at the place.
    fn reach(&self, side: f32) -> Option<Reach> {
        let (mut y, road) = self.floor(0.0, 0.3)?;
        let mut r = Reach { road: 0.0, full: 0.0, lowest: y };
        let (mut edge, mut hole) = (None, 0.0);
        for i in 1..=(MOST_M / STEP_M) as u32 {
            let u = i as f32 * STEP_M;
            if self.wall(side * (u - STEP_M), side * u, y) {
                r.full = u;
                break;
            }
            let Some((h, surface)) = self.floor(side * u, y) else {
                hole += STEP_M;
                if hole >= HOLE_M {
                    break;
                }
                continue;
            };
            (y, hole, r.full) = (h, 0.0, u);
            r.lowest = r.lowest.min(h);
            match edge {
                None if surface != road => edge = Some(u - STEP_M),
                Some(e) if surface == road && u - e > STRIP_M => {
                    // Half of the strip belongs to the road beyond it.
                    r.full = 0.5 * (e + u);
                    break;
                }
                Some(_) if surface == road => edge = None,
                _ => {}
            }
        }
        r.road = edge.unwrap_or(r.full);
        Some(r)
    }
}

/// `gate` across all drivable ground at its place, never narrower than it was.
pub fn widen(gate: &Gate, c: &Collision) -> Gate {
    let s = Section::at(c, &gate.place);
    let (Some(l), Some(r)) = (s.reach(1.0), s.reach(-1.0)) else { return *gate };
    let half = 0.5 * gate.width;
    let (left, right) = (l.full.max(half), r.full.max(half));
    let [side, ..] = gate.place.axes();
    let g = gate.place.ground;
    let (shift, drop) = (0.5 * (left - right), l.lowest.min(r.lowest).min(0.0));
    Gate {
        place: Place { ground: [g[0] + side[0] * shift, g[1] + drop, g[2] + side[2] * shift], ..gate.place },
        width: left + right,
        height: gate.height.max(GATE_HEIGHT_M) - drop,
        depth: gate.depth,
    }
}

const RED: [f32; 4] = [0.84, 0.13, 0.14, 1.0];
const CREAM: [f32; 4] = [0.97, 0.96, 0.92, 1.0];
const RUBBER: [f32; 4] = [0.1, 0.1, 0.11, 1.0];
const WOOD: [f32; 4] = [0.62, 0.41, 0.2, 1.0];
const GOLD: [f32; 4] = [0.98, 0.76, 0.15, 1.0];
const ROPE: [f32; 4] = [0.75, 0.62, 0.42, 1.0];

const TYRE_R: f32 = 0.78;
const TYRE_H: f32 = 0.38;
const TYRES: u32 = 4;
const POLE_R: f32 = 0.17;
const POLE_H: f32 = 8.2;
/// Lower edge of the banner over the road at its ends; it hangs `SAG` lower in the middle.
const BANNER_LOW: f32 = 5.6;
const SAG: f32 = 0.3;

fn quad(m: &mut Mesh, p: [Vec3; 4], normal: [Vec3; 4], color: [f32; 4], uv: [[f32; 2]; 4]) {
    let base = m.vertices.len() as u32;
    let vertex = |i: usize| Vertex { position: p[i].to_array(), normal: normal[i].normalize_or(Vec3::Y).to_array(), color, uv0: [uv[i][0], 1.0 - uv[i][1]] };
    m.vertices.extend([0, 1, 2, 3].map(vertex));
    // Of the diagonals: two corners may be one point.
    let outward = (p[2] - p[0]).cross(p[3] - p[1]).dot(normal[0] + normal[2]) >= 0.0;
    m.indices.extend(if outward { [0, 1, 2, 0, 2, 3] } else { [0, 2, 1, 0, 3, 2] }.map(|i| base + i));
}

/// Turns the profile of (radius, height) around the upright axis at `at`.
fn lathe(m: &mut Mesh, at: Vec3, profile: &[[f32; 2]], color: [f32; 4]) {
    const SIDES: u32 = 20;
    let dir = |k: u32| {
        let (s, c) = (k as f32 / SIDES as f32 * std::f32::consts::TAU).sin_cos();
        Vec3::new(c, 0.0, s)
    };
    for w in profile.windows(2) {
        let slope = [w[1][1] - w[0][1], w[0][0] - w[1][0]];
        for k in 0..SIDES {
            let (d, e) = (dir(k), dir(k + 1));
            let [n, o] = [d, e].map(|d| d * slope[0] + Vec3::Y * slope[1]);
            let p = |d: Vec3, w: [f32; 2]| at + d * w[0] + Vec3::Y * w[1];
            quad(m, [p(d, w[0]), p(d, w[1]), p(e, w[1]), p(e, w[0])], [n, n, o, o], color, [[0.0; 2]; 4]);
        }
    }
}

fn beam(m: &mut Mesh, a: Vec3, b: Vec3, r: f32, color: [f32; 4]) {
    let along = (b - a).normalize_or(Vec3::X);
    let (u, v) = along.any_orthonormal_pair();
    let around = [u, v, -u, -v];
    for k in 0..4 {
        let (d, e) = (around[k], around[(k + 1) % 4]);
        quad(m, [a + d * r, b + d * r, b + e * r, a + e * r], [d, d, e, e], color, [[0.0; 2]; 4]);
    }
}

/// Adds line, posts and banner to the picture, and the posts to the collision.
pub fn finish(gate: &Gate, c: &mut Collision, v: &mut Visual) {
    let place = gate.place;
    let [left, _, forward] = place.axes().map(Vec3::from_array);
    let here = Section::at(c, &place);
    let (Some(l), Some(r)) = (here.reach(1.0), here.reach(-1.0)) else { return };
    let most = (0.5 * gate.width).max(6.0);
    let [l_road, r_road] = [l.road, r.road].map(|w| w.clamp(3.0, most));
    let origin = Vec3::from_array(place.ground);
    let mut plain = Mesh::default();

    let rows = [-1.5f32, -1.2, -0.4, 0.4, 1.2, 1.5];
    let sections = rows.map(|f| Section::at(c, &Place { ground: (origin + forward * f).to_array(), ..place }));
    let columns = ((l_road + r_road) / 0.8).round().max(4.0) as usize;
    let point = |row: usize, column: usize| {
        let u = -r_road + (l_road + r_road) * column as f32 / columns as f32;
        sections[row].floor(u, 0.3).map(|(y, _)| origin + forward * rows[row] + left * u + Vec3::Y * (y + 0.035))
    };
    for row in 0..rows.len() - 1 {
        for column in 0..columns {
            let corners = [(row, column), (row + 1, column), (row + 1, column + 1), (row, column + 1)].map(|(r, c)| point(r, c));
            let [Some(p), Some(q), Some(s), Some(t)] = corners else { continue };
            let border = row == 0 || row == rows.len() - 2;
            let color = if border || (row + column).is_multiple_of(2) { CREAM } else { RED };
            quad(&mut plain, [p, q, s, t], [Vec3::Y; 4], color, [[0.0; 2]; 4]);
        }
    }

    let tyre: Vec<[f32; 2]> = [[0.45, 0.0], [0.7, 0.02], [TYRE_R, 0.1], [TYRE_R, 0.28], [0.7, 0.36], [0.45, TYRE_H]].into();
    let mut tops = [Vec3::ZERO; 2];
    for (k, (side, road)) in [(1.0, l_road), (-1.0, r_road)].into_iter().enumerate() {
        // The edge is found to a step.
        let u = side * (road + TYRE_R + 2.0 * STEP_M);
        let foot = origin + left * u + Vec3::Y * here.floor(u, 0.3).map_or(0.0, |f| f.0);
        for i in 0..TYRES {
            let color = if i % 2 == 1 { CREAM } else { RUBBER };
            lathe(&mut plain, foot + Vec3::Y * (i as f32 * TYRE_H), &tyre, color);
        }
        lathe(&mut plain, foot, &[[POLE_R, 0.0], [0.8 * POLE_R, POLE_H], [0.0, POLE_H]], WOOD);
        let ball: Vec<[f32; 2]> = (0..=8).map(|i| (i as f32 / 8.0 * std::f32::consts::PI).sin_cos()).map(|(s, c)| [0.3 * s, POLE_H + 0.2 - 0.3 * c]).collect();
        lathe(&mut plain, foot, &ball, GOLD);
        post(c, foot);
        tops[k] = foot;
    }

    let ends = [tops[0] - left * 0.55, tops[1] + left * 0.55];
    let width = ends[0].distance(ends[1]);
    let height = (width / 8.0).clamp(1.5, 2.3);
    let mut cloth = Mesh::default();
    let hang = |k: f32, up: f32| {
        let sag = SAG * (1.0 - (2.0 * k - 1.0).powi(2));
        ends[0].lerp(ends[1], k) + Vec3::Y * (BANNER_LOW + up - sag)
    };
    const PIECES: u32 = 24;
    for i in 0..PIECES {
        let (a, b) = (i as f32 / PIECES as f32, (i + 1) as f32 / PIECES as f32);
        let p = [hang(a, height), hang(a, 0.0), hang(b, 0.0), hang(b, height)];
        // Read from left to right by who comes to the line, and by who looks back.
        quad(&mut cloth, p.map(|p| p - forward * 0.02), [-forward; 4], [1.0; 4], [[a, 0.0], [a, 1.0], [b, 1.0], [b, 0.0]]);
        quad(&mut cloth, p.map(|p| p + forward * 0.02), [forward; 4], [1.0; 4], [[1.0 - a, 0.0], [1.0 - a, 1.0], [1.0 - b, 1.0], [1.0 - b, 0.0]]);
    }
    for (k, foot) in [(0.0, tops[0]), (1.0, tops[1])] {
        for up in [0.0, height] {
            beam(&mut plain, hang(k, up), foot + Vec3::Y * (BANNER_LOW + up + 0.12), 0.03, ROPE);
        }
    }

    add(v, "finish", plain, WHITE.into());
    let image = v.images.len();
    v.images.push(ImageData::Encoded(std::sync::Arc::from(&include_bytes!("../assets/banner.png")[..])));
    add(v, "banner", cloth, format!("{TEXTURE_PREFIX}{image}"));
}

fn add(v: &mut Visual, name: &str, mesh: Mesh, texture: String) {
    let material = v.materials.len();
    v.materials.push(Material { source_path: format!("{MATERIAL_PREFIX}{material}"), bitmap_paths: vec![texture], ..Default::default() });
    v.model_materials.push(ModelMaterial::named(name));
    v.instances.push(Instance {
        mesh: v.meshes.len() as u32,
        material: material as u32,
        transform: glam::Mat4::IDENTITY.to_cols_array_2d(),
        layer: RenderLayer::World,
        visible: true,
        lod_level: 0,
        lod_far_distance: 0.0,
    });
    v.meshes.push(mesh);
}

/// Tyres and pole as two prisms, in a chunk of their own.
fn post(c: &mut Collision, foot: Vec3) {
    const SIDES: u32 = 10;
    for (r, from, to) in [(TYRE_R, -0.5, TYRES as f32 * TYRE_H), (POLE_R, 0.0, POLE_H)] {
        let base = c.positions.len() as u32;
        for k in 0..SIDES {
            let (s, co) = (k as f32 / SIDES as f32 * std::f32::consts::TAU).sin_cos();
            c.positions.extend([from, to].map(|y| (foot + Vec3::new(r * co, y, r * s)).to_array()));
        }
        c.positions.push((foot + Vec3::Y * to).to_array());
        let top = base + 2 * SIDES;
        for k in 0..SIDES {
            let (a, b) = (base + 2 * k, base + 2 * ((k + 1) % SIDES));
            c.triangles.extend([[a, a + 1, b + 1], [a, b + 1, b], [a + 1, top, b + 1]]);
        }
    }
    c.surfaces.resize(c.triangles.len(), Surface::CONCRETE.0);
    c.chunk_ends.push(c.triangles.len() as u32);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Strips along +Z from z = -20 to 20: (right end, left end, height, surface); heading 0, so left is +X.
    fn ground(strips: &[(f32, f32, f32, u8)], walls: &[f32]) -> Collision {
        let mut c = Collision::default();
        let mut add = |p: [[f32; 3]; 4], surface: u8| {
            let n = c.positions.len() as u32;
            c.positions.extend(p);
            c.triangles.extend([[n, n + 1, n + 2], [n, n + 2, n + 3]]);
            c.surfaces.extend([surface; 2]);
        };
        for &(a, b, y, s) in strips {
            add([[a, y, -20.0], [a, y, 20.0], [b, y, 20.0], [b, y, -20.0]], s);
        }
        for &x in walls {
            add([[x, -1.0, -20.0], [x, -1.0, 20.0], [x, 1.0, 20.0], [x, 1.0, -20.0]], 0);
        }
        c.chunk_ends = vec![c.triangles.len() as u32];
        c
    }

    fn gate(width: f32) -> Gate {
        Gate { place: Place { ground: [0.0; 3], heading_deg: 0.0 }, width, height: 5.0, depth: 1.0 }
    }

    const ROAD: u8 = 16;
    const GRASS: u8 = 2;

    #[test]
    fn a_gate_reaches_over_the_grass_to_the_walls() {
        let c = ground(&[(-5.0, 5.0, 0.0, ROAD), (5.0, 30.0, -0.2, GRASS), (-12.0, -5.0, 0.0, GRASS)], &[20.0]);
        let s = Section::at(&c, &gate(8.0).place);
        let (l, r) = (s.reach(1.0).unwrap(), s.reach(-1.0).unwrap());
        assert!((l.road - 5.0).abs() < 0.3 && (l.full - 20.0).abs() < 0.3, "{l:?}");
        assert!((r.road - 5.0).abs() < 0.3 && (r.full - 12.0).abs() < 0.3, "{r:?}");
        let g = widen(&gate(8.0), &c);
        assert!((g.width - 32.0).abs() < 0.6 && (g.place.ground[0] - 4.0).abs() < 0.3 && g.place.ground[1] < 0.0, "{g:?}");
        assert!(g.crossing([19.0, 0.0, -2.0], [19.0, 0.0, 2.0]).is_some());
        assert!(g.crossing([-14.0, 0.0, -2.0], [-14.0, 0.0, 2.0]).is_none());
    }

    #[test]
    fn a_gate_leaves_the_road_next_to_it_alone() {
        let c = ground(&[(-5.0, 5.0, 0.0, ROAD), (5.0, 15.0, 0.0, GRASS), (15.0, 25.0, 0.0, ROAD)], &[]);
        let l = Section::at(&c, &gate(8.0).place).reach(1.0).unwrap();
        assert!((l.road - 5.0).abs() < 0.3 && (l.full - 10.0).abs() < 0.3, "{l:?}");
        assert_eq!(widen(&gate(60.0), &c).width, 60.0, "never narrower than set");
    }

    #[test]
    fn a_painted_strip_within_the_road_is_no_edge() {
        let c = ground(&[(-5.0, 3.0, 0.0, ROAD), (3.0, 4.0, 0.0, GRASS), (4.0, 9.0, 0.0, ROAD)], &[]);
        assert!((Section::at(&c, &gate(8.0).place).reach(1.0).unwrap().road - 9.0).abs() < 0.3);
    }

    #[test]
    fn without_ground_nothing_changes() {
        let mut c = ground(&[(-5.0, 5.0, -50.0, ROAD)], &[]);
        assert_eq!(widen(&gate(8.0), &c), gate(8.0));
        let mut v = Visual::default();
        finish(&gate(8.0), &mut c, &mut v);
        assert!(v.meshes.is_empty() && c.chunk_ends.len() == 1);
    }

    #[test]
    fn the_finish_stands_beside_the_road_and_carries_its_banner() {
        let mut c = ground(&[(-5.0, 5.0, 0.0, ROAD), (5.0, 30.0, 0.0, GRASS), (-30.0, -5.0, 0.0, GRASS)], &[]);
        let before = c.triangles.len();
        let mut v = Visual::default();
        finish(&gate(30.0), &mut c, &mut v);
        assert_eq!((v.meshes.len(), v.materials.len(), v.model_materials.len(), v.images.len()), (2, 2, 2, 1));
        assert!(v.texture(&v.materials[1].bitmap_paths[0]).unwrap().is_ok(), "the banner decodes");
        assert_eq!(c.chunk_ends.last().copied(), Some(c.triangles.len() as u32));
        assert_eq!(c.surfaces.len(), c.triangles.len());
        for t in &c.triangles[before..] {
            let p = t.map(|i| Vec3::from_array(c.positions[i as usize]));
            let (middle, normal) = ((p[0] + p[1] + p[2]) / 3.0, (p[1] - p[0]).cross(p[2] - p[0]));
            assert!(middle.x.abs() > 5.2, "nothing on the road");
            let foot = Vec3::new(middle.x.signum() * 6.03, 0.0, 0.0);
            assert!(normal.y > 1e-4 || normal.dot((middle - foot).with_y(0.0)) > 0.0, "faces outward");
        }
        let lowest = v.meshes[1].vertices.iter().map(|v| v.position[1]).fold(f32::MAX, f32::min);
        assert!(lowest > 5.0, "cars fit under it");
        for m in &v.meshes {
            for t in m.indices.as_chunks::<3>().0 {
                let p = t.map(|i| Vec3::from_array(m.vertices[i as usize].position));
                let n = (p[1] - p[0]).cross(p[2] - p[0]);
                assert!(n.length() < 1e-6 || n.dot(Vec3::from_array(m.vertices[t[0] as usize].normal)) > 0.0);
            }
        }
    }
}
