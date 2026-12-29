//! A model as a small picture for the bar of the editor, drawn without a graphics card so that the thread that reads
//! the folder can do it.

use glam::{Vec3, Vec4};

use super::Shape;
use crate::model::Alpha;

/// Samples per pixel and axis.
const FINE: u32 = 2;

struct Picture {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl Picture {
    /// v runs downwards.
    fn at(&self, u: f32, v: f32) -> Vec4 {
        let k = |x: f32, n: u32| (x.rem_euclid(1.0) * n as f32) as usize % n.max(1) as usize;
        let i = (k(v, self.height) * self.width as usize + k(u, self.width)) * 4;
        self.pixels.get(i..i + 4).map_or(Vec4::ONE, |p| Vec4::new(p[0].into(), p[1].into(), p[2].into(), p[3].into()) / 255.0)
    }
}

/// `side` x `side` pixels, RGBA, from the front left above, transparent around the model.
pub fn draw(s: &Shape, side: u32) -> Vec<u8> {
    let ray = Vec3::new(-0.55, -0.5, -1.0).normalize();
    let right = ray.cross(Vec3::Y).normalize();
    let up = right.cross(ray);
    let n = side * FINE;
    let middle = (s.lo + s.hi) * 0.5;
    let half = (s.hi - s.lo) * 0.5;
    let reach = |axis: Vec3| (axis.abs() * half).element_sum();
    let scale = n as f32 * 0.47 / reach(right).max(reach(up)).max(1e-6);
    let v = &s.visual;
    let images: Vec<Option<Picture>> = v
        .images
        .iter()
        .map(|i| i.decode_within(256.min(v.image_side)).ok().map(|(width, height, pixels)| Picture { width, height, pixels }))
        .collect();
    let mut colour = vec![Vec4::ZERO; (n * n) as usize];
    let mut depth = vec![f32::INFINITY; (n * n) as usize];
    // What is see-through goes over the rest.
    for glass in [false, true] {
        for i in &v.instances {
            let (Some(mesh), Some(m)) = (v.meshes.get(i.mesh as usize), v.model_materials.get(i.material as usize)) else { continue };
            if (m.alpha == Alpha::Blend) != glass {
                continue;
            }
            let image = m.image.and_then(|k| images.get(k)?.as_ref());
            let seen: Vec<Vec3> = mesh
                .vertices
                .iter()
                .map(|p| {
                    let d = Vec3::from_array(p.position) - middle;
                    Vec3::new(d.dot(right) * scale + n as f32 * 0.5, n as f32 * 0.5 - d.dot(up) * scale, d.dot(ray))
                })
                .collect();
            for t in mesh.indices.chunks_exact(3) {
                let [a, b, c] = [seen[t[0] as usize], seen[t[1] as usize], seen[t[2] as usize]];
                let area = (b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y);
                // The picture's y runs downwards: front faces turn the other way.
                if area >= -1e-9 || !area.is_finite() {
                    continue;
                }
                let corner = t.iter().map(|k| &mesh.vertices[*k as usize]).collect::<Vec<_>>();
                let (lo, hi) = (a.min(b).min(c), a.max(b).max(c));
                let last = n as f32 - 1.0;
                for y in lo.y.floor().clamp(0.0, last) as u32..=hi.y.ceil().clamp(0.0, last) as u32 {
                    for x in lo.x.floor().clamp(0.0, last) as u32..=hi.x.ceil().clamp(0.0, last) as u32 {
                        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                        let w0 = ((b.x - px) * (c.y - py) - (c.x - px) * (b.y - py)) / area;
                        let w1 = ((c.x - px) * (a.y - py) - (a.x - px) * (c.y - py)) / area;
                        let w2 = 1.0 - w0 - w1;
                        if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                            continue;
                        }
                        let (at, z) = ((y * n + x) as usize, a.z * w0 + b.z * w1 + c.z * w2);
                        if z >= depth[at] {
                            continue;
                        }
                        let mix = |f: &dyn Fn(usize) -> Vec4| f(0) * w0 + f(1) * w1 + f(2) * w2;
                        let mut tone = mix(&|k| Vec4::from_array(corner[k].color));
                        if let Some(p) = image {
                            let uv = mix(&|k| Vec4::new(corner[k].uv0[0], corner[k].uv0[1], 0.0, 0.0));
                            tone *= p.at(uv.x, 1.0 - uv.y);
                        }
                        if m.alpha == Alpha::Mask && tone.w < 0.5 {
                            continue;
                        }
                        let normal = mix(&|k| Vec3::from_array(corner[k].normal).extend(0.0)).truncate().normalize_or(Vec3::Y);
                        let light = 0.5 + 0.55 * normal.dot(Vec3::new(0.35, 0.85, 0.4)).max(0.0);
                        let alpha = if glass { tone.w.clamp(0.0, 1.0) } else { 1.0 };
                        let over = (tone.truncate() * light).clamp(Vec3::ZERO, Vec3::ONE).extend(1.0) * alpha;
                        colour[at] = over + colour[at] * (1.0 - alpha);
                        if !glass {
                            depth[at] = z;
                        }
                    }
                }
            }
        }
    }
    let mut out = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let sum = (0..FINE * FINE).map(|k| colour[((y * FINE + k / FINE) * n + x * FINE + k % FINE) as usize]).sum::<Vec4>() / (FINE * FINE) as f32;
            let c = if sum.w > 0.0 { sum.truncate() / sum.w } else { Vec3::ZERO };
            out.extend([c.x, c.y, c.z, sum.w].map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pieces::tests::{block_model, file};

    fn icon(paint: [f32; 4], size: [f32; 3]) -> Vec<u8> {
        let mut m = block_model("x", [0.0; 3], size);
        m.materials[0].color = paint;
        draw(&Shape::read(file("x", crate::glb_write::write(&m).unwrap())).unwrap(), 64)
    }

    #[test]
    fn a_block_fills_the_middle_and_leaves_the_corners_free() {
        let i = icon([1.0, 0.0, 0.0, 1.0], [4.0; 3]);
        let at = |x: usize, y: usize| &i[(y * 64 + x) * 4..][..4];
        assert_eq!((at(0, 0)[3], at(63, 63)[3]), (0, 0));
        assert!(at(32, 32)[3] == 255 && at(32, 32)[0] > 100 && at(32, 32)[1] == 0, "{:?}", at(32, 32));
        assert!(at(32, 12)[0] > at(40, 40)[0], "the top is lighter than the sides");
        let seen = |i: &[u8]| i.chunks_exact(4).filter(|p| p[3] > 0).count();
        assert!(seen(&i) > 1200);
        let (thin, small) = (icon([1.0; 4], [40.0, 0.1, 0.1]), icon([1.0; 4], [0.01, 0.01, 0.01]));
        assert!(seen(&thin) > 40 && seen(&small) > 1200, "any size fills the picture: {} {}", seen(&thin), seen(&small));
    }
}
