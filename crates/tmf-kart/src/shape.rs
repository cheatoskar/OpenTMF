//! Coloured triangles and the few ways the models need to make them.

use std::collections::HashMap;
use std::f32::consts::TAU;

use glam::{Mat4, Vec2, Vec3};
use tmf_scene::{Mesh, Vertex};

pub type Color = [f32; 3];

/// Edges sharper than this (cosine of the angle between the faces) stay edges.
const SMOOTH: f32 = 0.8;

#[derive(Clone, Copy, Debug)]
pub struct Tri {
    pub p: [Vec3; 3],
    pub c: [Color; 3],
}

impl Tri {
    pub fn normal(&self) -> Vec3 {
        (self.p[1] - self.p[0]).cross(self.p[2] - self.p[0]).normalize_or_zero()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Shape(pub Vec<Tri>);

impl Shape {
    /// `out`: a direction the face looks to, roughly.
    pub fn tri(&mut self, p: [Vec3; 3], c: [Color; 3], out: Vec3) {
        let n = (p[1] - p[0]).cross(p[2] - p[0]);
        if n.length_squared() < 1e-14 {
            return;
        }
        self.0.push(if n.dot(out) >= 0.0 { Tri { p, c } } else { Tri { p: [p[0], p[2], p[1]], c: [c[0], c[2], c[1]] } });
    }

    pub fn quad(&mut self, [a, b, c, d]: [Vec3; 4], color: Color, out: Vec3) {
        self.tri([a, b, c], [color; 3], out);
        self.tri([a, c, d], [color; 3], out);
    }

    /// `at` must not mirror.
    pub fn add(&mut self, other: &Shape, at: Mat4) {
        self.0.extend(other.0.iter().map(|t| Tri { p: t.p.map(|p| at.transform_point3(p)), c: t.c }));
    }

    /// A disc around +Y with a top of `top(radius 0..1, angle)` = height and colour, and a flat bottom at 0.
    pub fn relief(rings: &[f32], sides: usize, bottom: Color, top: impl Fn(f32, f32) -> (f32, Color)) -> Shape {
        let mut s = Shape::default();
        let at = |r: f32, i: usize| {
            let a = (i % sides) as f32 / sides as f32 * TAU;
            let (y, c) = top(r, a);
            (Vec3::new(r * a.cos(), y, r * a.sin()), c)
        };
        for w in rings.windows(2) {
            for i in 0..sides {
                let q = [at(w[0], i), at(w[1], i), at(w[1], i + 1), at(w[0], i + 1)];
                for t in [[0, 1, 2], [0, 2, 3]] {
                    s.tri(t.map(|k: usize| q[k].0), t.map(|k: usize| q[k].1), Vec3::Y);
                }
            }
        }
        let Some(&edge) = rings.last() else { return s };
        for i in 0..sides {
            let ((a, c), (b, _)) = (at(edge, i), at(edge, i + 1));
            let (fa, fb) = (a.with_y(0.0), b.with_y(0.0));
            s.quad([a, b, fb, fa], c, fa);
            s.tri([Vec3::ZERO, fa, fb], [bottom; 3], Vec3::NEG_Y);
        }
        s
    }

    /// An outline in the XY plane, seen from `middle` in one piece, as a slab `depth` to the front and back. The edges are
    /// cut off by `bevel`.
    pub fn slab(outline: &[Vec2], middle: Vec2, depth: f32, bevel: f32, front: Color, side: Color) -> Shape {
        let mut s = Shape::default();
        let n = outline.len();
        let inner = |i: usize| {
            let (a, b, c) = (outline[(i + n - 1) % n], outline[i], outline[(i + 1) % n]);
            let (u, v) = ((b - a).normalize_or_zero(), (c - b).normalize_or_zero());
            // Towards the inside; the outline may run either way round.
            let turn = if (a - middle).perp_dot(b - middle) >= 0.0 { 1.0 } else { -1.0 };
            b + (u.perp() + v.perp()) * turn / (1.0 + u.dot(v)).max(0.35) * bevel
        };
        let e = depth - bevel;
        for i in 0..n {
            let j = (i + 1) % n;
            let (a, b, ia, ib) = (outline[i], outline[j], inner(i), inner(j));
            for z in [1.0f32, -1.0] {
                s.tri([middle.extend(z * depth), ia.extend(z * depth), ib.extend(z * depth)], [front; 3], Vec3::Z * z);
                s.quad([ia.extend(z * depth), ib.extend(z * depth), b.extend(z * e), a.extend(z * e)], front, Vec3::Z * z);
            }
            s.quad([a.extend(e), b.extend(e), b.extend(-e), a.extend(-e)], side, ((a + b) * 0.5 - middle).extend(0.0));
        }
        s
    }

    /// A round bar along a line, with its thickness at every point.
    pub fn tube(line: &[(Vec3, f32)], sides: usize, color: impl Fn(usize) -> Color) -> Shape {
        let mut s = Shape::default();
        let along = |i: usize| (line[(i + 1).min(line.len() - 1)].0 - line[i.saturating_sub(1)].0).normalize_or(Vec3::Y);
        let mut up = along(0).any_orthonormal_vector();
        let mut rings: Vec<Vec<Vec3>> = Vec::new();
        for (i, (p, r)) in line.iter().enumerate() {
            let t = along(i);
            up = (up - t * up.dot(t)).normalize_or(t.any_orthonormal_vector());
            let side = t.cross(up);
            rings.push((0..sides).map(|k| (k as f32 / sides as f32 * TAU).sin_cos()).map(|(b, a)| *p + (up * a + side * b) * *r).collect());
        }
        for i in 1..rings.len() {
            for k in 0..sides {
                let l = (k + 1) % sides;
                let q = [rings[i - 1][k], rings[i - 1][l], rings[i][l], rings[i][k]];
                s.quad(q, color(i), (q[0] + q[1] + q[2] + q[3]) * 0.25 - (line[i - 1].0 + line[i].0) * 0.5);
            }
        }
        for (i, out) in [(0, -along(0)), (line.len() - 1, along(line.len() - 1))] {
            for k in 0..sides {
                s.tri([line[i].0, rings[i][k], rings[i][(k + 1) % sides]], [color(i); 3], out);
            }
        }
        s
    }

    pub fn ball(rings: usize, color: Color) -> Shape {
        let line: Vec<(Vec3, f32)> = (0..=rings).map(|i| (i as f32 / rings as f32 * TAU / 2.0).sin_cos()).map(|(s, c)| (Vec3::Y * -c, s.max(1e-4))).collect();
        Shape::tube(&line, rings * 2, |_| color)
    }

    /// Normals per corner: round where the faces meet at a flat angle.
    pub fn normals(&self) -> Vec<[Vec3; 3]> {
        let key = |p: Vec3| (p * 2000.0).round().as_ivec3();
        let faces: Vec<Vec3> = self.0.iter().map(Tri::normal).collect();
        let mut at: HashMap<glam::IVec3, Vec<usize>> = HashMap::new();
        for (i, t) in self.0.iter().enumerate() {
            t.p.iter().for_each(|p| at.entry(key(*p)).or_default().push(i));
        }
        let corner = |i: usize, p: Vec3| at[&key(p)].iter().map(|j| faces[*j]).filter(|n| n.dot(faces[i]) > SMOOTH).sum::<Vec3>().normalize_or(faces[i]);
        self.0.iter().enumerate().map(|(i, t)| t.p.map(|p| corner(i, p))).collect()
    }

    pub fn mesh(&self) -> Mesh {
        let mut m = Mesh::default();
        for (t, n) in self.0.iter().zip(self.normals()) {
            for k in 0..3 {
                let [r, g, b] = t.c[k];
                m.indices.push(m.vertices.len() as u32);
                m.vertices.push(Vertex { position: t.p[k].to_array(), normal: n[k].to_array(), color: [r, g, b, 1.0], uv0: [0.0; 2] });
            }
        }
        m
    }
}
