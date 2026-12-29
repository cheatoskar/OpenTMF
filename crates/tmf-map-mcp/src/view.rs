//! A picture of what a car can hit, drawn on the processor. It shows shapes and surfaces, not the look of the game.

use glam::{Mat4, Vec3, Vec4};

const NEAR: f32 = 0.2;

/// Colours by `EPlugSurfaceMaterialId`, enough to tell the surfaces apart.
fn colour(surface: u32) -> Vec3 {
    match surface {
        0 | 16 => Vec3::new(0.62, 0.62, 0.64),
        2 => Vec3::new(0.36, 0.60, 0.28),
        6 => Vec3::new(0.62, 0.46, 0.30),
        13 => Vec3::new(0.20, 0.42, 0.75),
        _ => {
            let h = surface.wrapping_mul(0x9E37_79B1);
            Vec3::new((h >> 24) as f32, (h >> 16 & 255) as f32, (h >> 8 & 255) as f32) / 255.0 * 0.5 + 0.35
        }
    }
}

/// RGB, row by row from the top. `fov`: vertical, radians.
pub fn draw(triangles: impl Iterator<Item = ([[f32; 3]; 3], u32)>, eye: Vec3, target: Vec3, fov: f32, w: u32, h: u32) -> Vec<u8> {
    let ahead = (target - eye).normalize();
    let up = if ahead.y.abs() > 0.999 { Vec3::Z } else { Vec3::Y };
    let view = glam::camera::rh::view::look_at_mat4(eye, target, up);
    let scale = 1.0 / (fov / 2.0).tan();
    let (wf, hf) = (w as f32, h as f32);
    let light = Vec3::new(0.4, 0.8, 0.3).normalize();
    let sky = Vec3::new(0.66, 0.78, 0.90);
    let mut depth = vec![0.0f32; (w * h) as usize];
    let mut out: Vec<u8> = (0..w * h).flat_map(|_| (sky * 255.0).to_array().map(|v| v as u8)).collect();
    for (corners, surface) in triangles {
        let world = corners.map(Vec3::from);
        if !world.iter().all(|c| c.is_finite()) {
            continue;
        }
        let normal = (world[1] - world[0]).cross(world[2] - world[0]).normalize_or_zero();
        let shade = colour(surface) * (0.55 + 0.45 * normal.dot(light).abs());
        let seen = world.map(|c| to_view(view, c));
        // Cut off at the near plane: up to four corners remain.
        let mut poly: Vec<Vec3> = Vec::with_capacity(4);
        for i in 0..3 {
            let (a, b) = (seen[i], seen[(i + 1) % 3]);
            if -a.z >= NEAR {
                poly.push(a);
            }
            if (-a.z >= NEAR) != (-b.z >= NEAR) {
                poly.push(a.lerp(b, (-NEAR - a.z) / (b.z - a.z)));
            }
        }
        let flat: Vec<Vec3> = poly.iter().map(|p| Vec3::new((p.x * scale * hf / wf / -p.z + 1.0) * 0.5 * wf, (1.0 - p.y * scale / -p.z) * 0.5 * hf, 1.0 / -p.z)).collect();
        for i in 2..flat.len() {
            fill([flat[0], flat[i - 1], flat[i]], shade, sky, w, h, &mut depth, &mut out);
        }
    }
    out
}

fn to_view(m: Mat4, p: Vec3) -> Vec3 {
    let v: Vec4 = m * p.extend(1.0);
    v.truncate()
}

fn fill(t: [Vec3; 3], shade: Vec3, sky: Vec3, w: u32, h: u32, depth: &mut [f32], out: &mut [u8]) {
    let edge = |a: Vec3, b: Vec3, x: f32, y: f32| (b.x - a.x) * (y - a.y) - (b.y - a.y) * (x - a.x);
    let area = edge(t[0], t[1], t[2].x, t[2].y);
    if !area.is_finite() || area.abs() < 1.0e-6 {
        return;
    }
    let range = |v: [f32; 3], n: u32| {
        let (lo, hi) = (v[0].min(v[1]).min(v[2]), v[0].max(v[1]).max(v[2]));
        (lo.floor().clamp(0.0, n as f32) as u32, hi.ceil().clamp(0.0, n as f32) as u32)
    };
    let ((x0, x1), (y0, y1)) = (range(t.map(|c| c.x), w), range(t.map(|c| c.y), h));
    for y in y0..y1 {
        for x in x0..x1 {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let k = [edge(t[1], t[2], px, py) / area, edge(t[2], t[0], px, py) / area, edge(t[0], t[1], px, py) / area];
            if k.iter().any(|v| *v < 0.0) {
                continue;
            }
            // One over the distance is linear on the screen.
            let near = k[0] * t[0].z + k[1] * t[1].z + k[2] * t[2].z;
            let i = (y * w + x) as usize;
            if near > depth[i] {
                depth[i] = near;
                let c = shade.lerp(sky, (1.0 / near / 2500.0).clamp(0.0, 0.7)) * 255.0;
                out[i * 3..i * 3 + 3].copy_from_slice(&c.to_array().map(|v| v as u8));
            }
        }
    }
}
