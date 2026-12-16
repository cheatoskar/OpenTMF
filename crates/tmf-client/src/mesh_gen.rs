//! Small procedural meshes (mock track, car sphere). All triangles follow the convention
//! "cross product (b-a)x(c-a) points outwards" (= CCW in the right-handed physics system).

use glam::Vec3;
use tmf_scene::{Mesh, Vertex};

const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];

/// Inserts a triangle so that the cross product points along the normal; vertices are swapped if
/// needed. Flat normal.
fn tri(m: &mut Mesh, a: Vec3, b: Vec3, c: Vec3, n: Vec3, color: [f32; 4]) {
    let (b, c) = if (b - a).cross(c - a).dot(n) < 0.0 { (c, b) } else { (b, c) };
    let base = m.vertices.len() as u32;
    for p in [a, b, c] {
        m.vertices.push(Vertex { position: p.to_array(), normal: n.to_array(), color, uv0: [0.0; 2] });
    }
    m.indices.extend([base, base + 1, base + 2]);
}

fn quad(m: &mut Mesh, a: Vec3, b: Vec3, c: Vec3, d: Vec3, n: Vec3, color: [f32; 4]) {
    tri(m, a, b, c, n, color);
    tri(m, a, c, d, n, color);
}

/// Unit cube with its bottom edge at y = 0 (x, z in -0.5..0.5, y in 0..1).
pub fn cube() -> Mesh {
    let mut m = Mesh::default();
    let p = |x: f32, y: f32, z: f32| Vec3::new(x - 0.5, y, z - 0.5);
    // slight brightness differences per side so that edges stay readable without light
    let shade = |s: f32| [s, s, s, 1.0];
    quad(&mut m, p(0., 1., 0.), p(1., 1., 0.), p(1., 1., 1.), p(0., 1., 1.), Vec3::Y, shade(1.0));
    quad(&mut m, p(0., 0., 0.), p(1., 0., 0.), p(1., 0., 1.), p(0., 0., 1.), -Vec3::Y, shade(0.5));
    quad(&mut m, p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.), Vec3::Z, shade(0.9));
    quad(&mut m, p(0., 0., 0.), p(1., 0., 0.), p(1., 1., 0.), p(0., 1., 0.), -Vec3::Z, shade(0.8));
    quad(&mut m, p(1., 0., 0.), p(1., 0., 1.), p(1., 1., 1.), p(1., 1., 0.), Vec3::X, shade(0.85));
    quad(&mut m, p(0., 0., 0.), p(0., 0., 1.), p(0., 1., 1.), p(0., 1., 0.), -Vec3::X, shade(0.75));
    m
}

/// Wedge/ramp: rises along +Z from y = 0 to y = 1; base x, z in -0.5..0.5.
pub fn ramp() -> Mesh {
    let mut m = Mesh::default();
    let p = |x: f32, y: f32, z: f32| Vec3::new(x - 0.5, y, z - 0.5);
    let slope_n = Vec3::new(0.0, 1.0, -1.0).normalize();
    quad(&mut m, p(0., 0., 0.), p(1., 0., 0.), p(1., 1., 1.), p(0., 1., 1.), slope_n, WHITE);
    quad(&mut m, p(0., 0., 0.), p(1., 0., 0.), p(1., 0., 1.), p(0., 0., 1.), -Vec3::Y, [0.5, 0.5, 0.5, 1.0]);
    quad(&mut m, p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.), Vec3::Z, [0.9, 0.9, 0.9, 1.0]);
    tri(&mut m, p(0., 0., 0.), p(0., 0., 1.), p(0., 1., 1.), -Vec3::X, [0.75, 0.75, 0.75, 1.0]);
    tri(&mut m, p(1., 0., 0.), p(1., 0., 1.), p(1., 1., 1.), Vec3::X, [0.85, 0.85, 0.85, 1.0]);
    m
}

/// 1 x 1 plane in the XZ plane at y = 0, normal +Y.
pub fn plane() -> Mesh {
    let mut m = Mesh::default();
    let p = |x: f32, z: f32| Vec3::new(x - 0.5, 0.0, z - 0.5);
    quad(&mut m, p(0., 0.), p(1., 0.), p(1., 1.), p(0., 1.), Vec3::Y, WHITE);
    m
}

/// UV sphere with radius 1 (smooth normals).
#[cfg(test)]
pub fn sphere(stacks: u32, slices: u32) -> Mesh {
    let mut m = Mesh::default();
    for i in 0..=stacks {
        let v = i as f32 / stacks as f32;
        let phi = v * std::f32::consts::PI;
        for j in 0..=slices {
            let u = j as f32 / slices as f32;
            let theta = u * std::f32::consts::TAU;
            let n = Vec3::new(phi.sin() * theta.cos(), phi.cos(), phi.sin() * theta.sin());
            m.vertices.push(Vertex {
                position: n.to_array(),
                normal: n.to_array(),
                color: WHITE,
                uv0: [u, v],
            });
        }
    }
    let row = slices + 1;
    for i in 0..stacks {
        for j in 0..slices {
            let a = i * row + j;
            let b = a + row;
            // Choose the order so that the cross product points outwards (see test)
            m.indices.extend([a, a + 1, b, a + 1, b + 1, b]);
        }
    }
    fix_winding(&mut m);
    m
}

/// Flips triangles whose cross product points against the averaged vertex normal.
#[cfg(test)]
pub fn fix_winding(m: &mut Mesh) {
    let verts = &m.vertices;
    for t in m.indices.as_chunks_mut::<3>().0 {
        let v = |i: u32| Vec3::from_array(verts[i as usize].position);
        let nrm = |i: u32| Vec3::from_array(verts[i as usize].normal);
        let cross = (v(t[1]) - v(t[0])).cross(v(t[2]) - v(t[0]));
        let n = nrm(t[0]) + nrm(t[1]) + nrm(t[2]);
        if cross.dot(n) < 0.0 {
            t.swap(1, 2);
        }
    }
}

/// Background ring of mountain ranges around the origin (radius ~1, height up to ~0.12), open at the bottom;
/// moves with the camera and is drawn without depth.
pub fn mountain_ring(segments: u32) -> Mesh {
    let mut m = Mesh::default();
    let h = |i: u32| {
        let a = i as f32 / segments as f32 * std::f32::consts::TAU;
        0.05 + 0.04 * (a * 5.0).sin().abs() + 0.03 * (a * 13.0 + 1.0).sin().abs()
    };
    for i in 0..segments {
        let a0 = i as f32 / segments as f32 * std::f32::consts::TAU;
        let a1 = (i + 1) as f32 / segments as f32 * std::f32::consts::TAU;
        let (h0, h1) = (h(i), h(i + 1));
        let p = |a: f32, y: f32| Vec3::new(a.cos(), y, a.sin());
        let col_top = [0.75, 0.8, 0.9, 1.0];
        let col_bot = [0.35, 0.45, 0.35, 1.0];
        let n = -Vec3::new(((a0 + a1) * 0.5).cos(), 0.0, ((a0 + a1) * 0.5).sin());
        let mk = |m: &mut Mesh, pa: Vec3, ca: [f32; 4], pb: Vec3, cb: [f32; 4], pc: Vec3, cc: [f32; 4]| {
            let nn = n;
            let (pb, cb, pc, cc) = if (pb - pa).cross(pc - pa).dot(nn) < 0.0 { (pc, cc, pb, cb) } else { (pb, cb, pc, cc) };
            let base = m.vertices.len() as u32;
            for (pp, cc) in [(pa, ca), (pb, cb), (pc, cc)] {
                m.vertices.push(Vertex { position: pp.to_array(), normal: nn.to_array(), color: cc, uv0: [0.0; 2] });
            }
            m.indices.extend([base, base + 1, base + 2]);
        };
        mk(&mut m, p(a0, -0.02), col_bot, p(a1, -0.02), col_bot, p(a1, h1), col_top);
        mk(&mut m, p(a0, -0.02), col_bot, p(a1, h1), col_top, p(a0, h0), col_top);
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outward_ok(m: &Mesh, centroid: Vec3) -> bool {
        m.indices.as_chunks::<3>().0.iter().all(|t| {
            let v = |i: u32| Vec3::from_array(m.vertices[i as usize].position);
            let cross = (v(t[1]) - v(t[0])).cross(v(t[2]) - v(t[0]));
            if cross.length_squared() < 1e-12 {
                return true; // Pol-Dreieck
            }
            let mid = (v(t[0]) + v(t[1]) + v(t[2])) / 3.0;
            cross.dot(mid - centroid) > 0.0
        })
    }

    #[test]
    fn closed_meshes_wind_outward() {
        assert!(outward_ok(&cube(), Vec3::new(0.0, 0.5, 0.0)));
        assert!(outward_ok(&sphere(12, 16), Vec3::ZERO));
        assert!(outward_ok(&ramp(), Vec3::new(0.0, 0.3, 0.0)));
    }

    #[test]
    fn indices_in_range() {
        for m in [cube(), ramp(), plane(), sphere(8, 8), mountain_ring(32)] {
            assert!(m.indices.iter().all(|&i| (i as usize) < m.vertices.len()));
            assert_eq!(m.indices.len() % 3, 0);
        }
    }
}
