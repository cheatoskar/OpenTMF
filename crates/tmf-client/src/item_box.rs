//! The item box: a clear cube with round edges and coloured dots, and a question mark inside. Own design.

use std::f32::consts::{PI, TAU};

use glam::{Vec2, Vec3};
use tmf_scene::{Mesh, Vertex};

/// Half the edge of the cube.
pub const HALF: f32 = 0.85;
const ROUND: f32 = 0.2;
const PINK: Vec3 = Vec3::new(1.0, 0.35, 0.95);
const VIOLET: Vec3 = Vec3::new(0.55, 0.4, 1.0);
const CYAN: Vec3 = Vec3::new(0.3, 0.9, 1.0);
const MINT: Vec3 = Vec3::new(0.3, 1.0, 0.7);

/// Pink over violet to cyan around the cube, mint at the bottom.
fn hue(p: Vec3) -> Vec3 {
    let side = ((p.x + p.z) / (2.0 * HALF) * 0.5 + 0.5).clamp(0.0, 1.0);
    let around = if side < 0.5 { PINK.lerp(VIOLET, side * 2.0) } else { VIOLET.lerp(CYAN, side * 2.0 - 1.0) };
    around.lerp(MINT, (0.5 - p.y / (2.0 * HALF)).clamp(0.0, 1.0).powi(2))
}

fn vertex(position: Vec3, normal: Vec3, color: Vec3, alpha: f32) -> Vertex {
    Vertex { position: position.to_array(), normal: normal.to_array(), color: [color.x, color.y, color.z, alpha], uv0: [0.0; 2] }
}

/// Appends a triangle that looks along `n`.
fn tri(m: &mut Mesh, [a, b, c]: [Vertex; 3], n: Vec3) {
    let p = [a, b, c].map(|v| Vec3::from_array(v.position));
    let base = m.vertices.len() as u32;
    m.vertices.extend(if (p[1] - p[0]).cross(p[2] - p[0]).dot(n) >= 0.0 { [a, b, c] } else { [a, c, b] });
    m.indices.extend([base, base + 1, base + 2]);
}

/// The glass, seen from inside first: the far faces lie behind the near ones.
pub fn shell() -> Mesh {
    let mut m = Mesh::default();
    for inside in [true, false] {
        for (n, u, v) in [Vec3::X, Vec3::Y, Vec3::Z].into_iter().flat_map(|n| [n, -n]).map(|n| (n, n.any_orthonormal_vector(), n.cross(n.any_orthonormal_vector()))) {
            glass(&mut m, n, u, v, inside);
            dots(&mut m, n, u, v, inside);
        }
    }
    m
}

fn glass(m: &mut Mesh, n: Vec3, u: Vec3, v: Vec3, inside: bool) {
    const CELLS: usize = 14;
    let flat = HALF - ROUND;
    let at = |i: usize| {
        // Most of the points on the rounded edges.
        let t = i as f32 / CELLS as f32 * 2.0 - 1.0;
        t.signum() * t.abs().powf(0.6) * HALF
    };
    let point = |i: usize, j: usize| {
        let p = n * HALF + u * at(i) + v * at(j);
        let core = p.clamp(Vec3::splat(-flat), Vec3::splat(flat));
        let normal = (p - core).normalize_or(n);
        let p = core + normal * ROUND;
        // Glass is thicker, and lighter, at the edges.
        let edge = (1.0 - normal.dot(n)).clamp(0.0, 0.3) / 0.3;
        let color = hue(p).lerp(Vec3::ONE, 0.65 * edge);
        let alpha = if inside { 0.3 + 0.2 * edge } else { 0.2 + 0.6 * edge };
        vertex(p, if inside { -normal } else { normal }, color, alpha)
    };
    let look = if inside { -n } else { n };
    for i in 0..CELLS {
        for j in 0..CELLS {
            let [a, b, c, d] = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)].map(|(i, j)| point(i, j));
            tri(m, [a, b, c], look);
            tri(m, [a, c, d], look);
        }
    }
}

fn dots(m: &mut Mesh, n: Vec3, u: Vec3, v: Vec3, inside: bool) {
    const SIDES: usize = 14;
    const R: f32 = 0.115;
    let look = if inside { -n } else { n };
    for (row, column) in (0..4).flat_map(|r| (0..4).map(move |c| (r, c))) {
        let shift = if row % 2 == 0 { -0.08 } else { 0.08 };
        let c = Vec2::new((column as f32 - 1.5) * 0.34 + shift, (row as f32 - 1.5) * 0.34);
        let middle = n * (HALF + if inside { -0.006 } else { 0.006 }) + u * c.x + v * c.y;
        let color = hue(middle * 0.6).lerp(Vec3::ONE, if (row + column) % 2 == 0 { 0.45 } else { 0.1 });
        let rim = |k: usize| {
            let (s, c) = (k as f32 / SIDES as f32 * TAU).sin_cos();
            vertex(middle + (u * c + v * s) * R, look, color, 0.42)
        };
        for k in 0..SIDES {
            tri(m, [vertex(middle, look, color, 0.42), rim(k), rim(k + 1)], look);
        }
    }
}

/// The mark: white on a wider blue one, upright, readable from both sides.
pub fn mark() -> Mesh {
    let mut m = Mesh::default();
    let mut line: Vec<Vec2> = (0..=16)
        .map(|i| (200.0 - i as f32 * 250.0 / 16.0f32).to_radians())
        .map(|a| Vec2::new(0.24 * a.cos(), 0.2 + 0.24 * a.sin()))
        .collect();
    line.push(Vec2::new(0.0, -0.1));
    line.push(Vec2::new(0.0, -0.16));
    let dot = [Vec2::new(0.0, -0.42), Vec2::new(0.0, -0.421)];
    for (r, depth, color) in [(0.155, 0.09, Vec3::new(0.1, 0.35, 1.0)), (0.085, 0.13, Vec3::ONE)] {
        stroke(&mut m, &line, r, depth, color);
        stroke(&mut m, &dot, r, depth, color);
    }
    m
}

/// Every piece of the line as a slab with round ends, `depth` to the front and back.
fn stroke(m: &mut Mesh, line: &[Vec2], r: f32, depth: f32, color: Vec3) {
    const CAP: usize = 8;
    for w in line.windows(2) {
        let along = (w[1] - w[0]).normalize_or(Vec2::NEG_Y);
        let start = along.y.atan2(along.x) + 0.5 * PI;
        let outline: Vec<Vec2> = [(w[0], start), (w[1], start + PI)]
            .into_iter()
            .flat_map(|(c, from)| (0..=CAP).map(move |i| c + Vec2::from_angle(from + PI * i as f32 / CAP as f32) * r))
            .collect();
        let middle = (w[0] + w[1]) * 0.5;
        for k in 0..outline.len() {
            let (a, b) = (outline[k], outline[(k + 1) % outline.len()]);
            for z in [depth, -depth] {
                let n = Vec3::Z * z.signum();
                tri(m, [middle, a, b].map(|p| vertex(p.extend(z), n, color, 1.0)), n);
            }
            let n = ((a + b) * 0.5 - middle).normalize_or(Vec2::X).extend(0.0);
            let side = color * 0.8;
            tri(m, [a.extend(depth), a.extend(-depth), b.extend(-depth)].map(|p| vertex(p, n, side, 1.0)), n);
            tri(m, [a.extend(depth), b.extend(-depth), b.extend(depth)].map(|p| vertex(p, n, side, 1.0)), n);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_face_turns_the_way_its_normals_point() {
        for (m, reach) in [(shell(), HALF + 0.01), (mark(), HALF - ROUND)] {
            assert!(m.indices.len() < 30_000, "drawn for every box of a track");
            for t in m.indices.as_chunks::<3>().0 {
                let v = t.map(|i| m.vertices[i as usize]);
                let p = v.map(|v| Vec3::from_array(v.position));
                let n = (p[1] - p[0]).cross(p[2] - p[0]);
                assert!(p.iter().all(|p| p.is_finite() && p.abs().max_element() <= reach), "{p:?}");
                assert!(n.length() < 1e-7 || n.dot(v.iter().map(|v| Vec3::from_array(v.normal)).sum()) > 0.0, "{p:?}");
            }
        }
    }
}
