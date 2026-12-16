//! Tiny CPU rasteriser for preview images: perspective camera, textured triangles, alpha and
//! additive blending in painter's order (no depth buffer). Only for looking at the effects
//! without the renderer.

use std::path::Path;

use crate::math::{V3, add, cross, dot, normalize, scale, sub};
use crate::output::{Billboard, Blend, FxCamera, FxFrame, RibbonVertex};

/// RGBA8 texture.
#[derive(Debug, Clone)]
pub struct Texture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Texture {
    /// From a decoded game bitmap (RGBA8 or BC1/BC2/BC3, first mip).
    pub fn from_image(img: &tmf_gbx::Image) -> Option<Self> {
        use tmf_gbx::Format;
        let data = img.mips.first()?;
        let rgba = match img.format {
            Format::Rgba8 => data.clone(),
            Format::Bc1 | Format::Bc2 | Format::Bc3 => decode_bc(img.format, img.width, img.height, data)?,
            _ => return None,
        };
        Some(Self {
            width: img.width,
            height: img.height,
            rgba,
        })
    }

    fn sample(&self, u: f32, v: f32) -> [f32; 4] {
        let x = ((u.rem_euclid(1.0) * self.width as f32) as u32).min(self.width - 1);
        let y = ((v.rem_euclid(1.0) * self.height as f32) as u32).min(self.height - 1);
        let i = ((y * self.width + x) * 4) as usize;
        [0, 1, 2, 3].map(|k| self.rgba[i + k] as f32 / 255.0)
    }
}

fn rgb565(c: u16) -> [f32; 3] {
    [
        ((c >> 11) & 31) as f32 / 31.0,
        ((c >> 5) & 63) as f32 / 63.0,
        (c & 31) as f32 / 31.0,
    ]
}

/// BC1/BC2/BC3 → RGBA8.
pub fn decode_bc(format: tmf_gbx::Format, w: u32, h: u32, data: &[u8]) -> Option<Vec<u8>> {
    use tmf_gbx::Format;
    let block = if format == Format::Bc1 { 8 } else { 16 };
    let (bw, bh) = (w.div_ceil(4), h.div_ceil(4));
    if data.len() < (bw * bh) as usize * block {
        return None;
    }
    let mut out = vec![0u8; (w * h * 4) as usize];
    for by in 0..bh {
        for bx in 0..bw {
            let b = &data[((by * bw + bx) as usize) * block..][..block];
            let (alpha, col) = if block == 16 { (&b[..8], &b[8..]) } else { (&b[..0], b) };
            let c0 = u16::from_le_bytes([col[0], col[1]]);
            let c1 = u16::from_le_bytes([col[2], col[3]]);
            let (a, bb) = (rgb565(c0), rgb565(c1));
            let mix = |p: f32| [0, 1, 2].map(|k| a[k] + (bb[k] - a[k]) * p);
            let punch = format == Format::Bc1 && c0 <= c1;
            let pal: [[f32; 4]; 4] = if punch {
                let m = mix(0.5);
                [[a[0], a[1], a[2], 1.0], [bb[0], bb[1], bb[2], 1.0], [m[0], m[1], m[2], 1.0], [0.0; 4]]
            } else {
                let (m1, m2) = (mix(1.0 / 3.0), mix(2.0 / 3.0));
                [[a[0], a[1], a[2], 1.0], [bb[0], bb[1], bb[2], 1.0], [m1[0], m1[1], m1[2], 1.0], [m2[0], m2[1], m2[2], 1.0]]
            };
            let idx = u32::from_le_bytes([col[4], col[5], col[6], col[7]]);
            let alphas: [f32; 16] = match format {
                Format::Bc2 => {
                    let bits = u64::from_le_bytes(alpha.try_into().ok()?);
                    std::array::from_fn(|i| ((bits >> (4 * i)) & 15) as f32 / 15.0)
                }
                Format::Bc3 => {
                    let (a0, a1) = (alpha[0] as f32 / 255.0, alpha[1] as f32 / 255.0);
                    let mut bits = 0u64;
                    for (i, x) in alpha[2..8].iter().enumerate() {
                        bits |= (*x as u64) << (8 * i);
                    }
                    std::array::from_fn(|i| {
                        let c = ((bits >> (3 * i)) & 7) as usize;
                        let t = if alpha[0] > alpha[1] {
                            [a0, a1, (6.0 * a0 + a1) / 7.0, (5.0 * a0 + 2.0 * a1) / 7.0, (4.0 * a0 + 3.0 * a1) / 7.0, (3.0 * a0 + 4.0 * a1) / 7.0, (2.0 * a0 + 5.0 * a1) / 7.0, (a0 + 6.0 * a1) / 7.0]
                        } else {
                            [a0, a1, (4.0 * a0 + a1) / 5.0, (3.0 * a0 + 2.0 * a1) / 5.0, (2.0 * a0 + 3.0 * a1) / 5.0, (a0 + 4.0 * a1) / 5.0, 0.0, 1.0]
                        };
                        t[c]
                    })
                }
                _ => [1.0; 16],
            };
            for i in 0..16u32 {
                let (x, y) = (bx * 4 + i % 4, by * 4 + i / 4);
                if x >= w || y >= h {
                    continue;
                }
                let p = pal[((idx >> (2 * i)) & 3) as usize];
                let al = if format == Format::Bc1 { p[3] } else { alphas[i as usize] };
                let o = ((y * w + x) * 4) as usize;
                out[o..o + 4].copy_from_slice(&[p[0], p[1], p[2], al].map(|c| (c * 255.0).round() as u8));
            }
        }
    }
    Some(out)
}

/// Perspective view onto an RGB float image.
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    px: Vec<[f32; 3]>,
    cam: FxCamera,
    focal: f32,
}

#[derive(Clone, Copy)]
struct Sv {
    x: f32,
    y: f32,
    uv: [f32; 2],
    color: [f32; 4],
}

impl Canvas {
    pub fn new(width: u32, height: u32, cam: FxCamera, fov_y_deg: f32, background: [f32; 3]) -> Self {
        let focal = height as f32 * 0.5 / (fov_y_deg.to_radians() * 0.5).tan();
        Self {
            width,
            height,
            px: vec![background; (width * height) as usize],
            cam,
            focal,
        }
    }

    fn project(&self, p: V3) -> Option<(f32, f32)> {
        let d = sub(p, self.cam.position);
        let z = dot(d, self.cam.forward);
        if z < 0.05 {
            return None;
        }
        // Screen x grows to the right of the view: with right = up × forward that is −right.
        let x = -dot(d, self.cam.right) / z * self.focal + self.width as f32 * 0.5;
        let y = -dot(d, self.cam.up) / z * self.focal + self.height as f32 * 0.5;
        Some((x, y))
    }

    fn tri(&mut self, v: [Sv; 3], tex: Option<&Texture>, blend: Blend) {
        let (x0, x1) = (v.iter().map(|s| s.x).fold(f32::MAX, f32::min), v.iter().map(|s| s.x).fold(f32::MIN, f32::max));
        let (y0, y1) = (v.iter().map(|s| s.y).fold(f32::MAX, f32::min), v.iter().map(|s| s.y).fold(f32::MIN, f32::max));
        let area = (v[1].x - v[0].x) * (v[2].y - v[0].y) - (v[2].x - v[0].x) * (v[1].y - v[0].y);
        if area.abs() < 1e-6 {
            return;
        }
        let xa = x0.floor().max(0.0) as u32;
        let xb = (x1.ceil() as i64).clamp(0, self.width as i64) as u32;
        let ya = y0.floor().max(0.0) as u32;
        let yb = (y1.ceil() as i64).clamp(0, self.height as i64) as u32;
        for y in ya..yb {
            for x in xa..xb {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let w0 = ((v[1].x - px) * (v[2].y - py) - (v[2].x - px) * (v[1].y - py)) / area;
                let w1 = ((v[2].x - px) * (v[0].y - py) - (v[0].x - px) * (v[2].y - py)) / area;
                let w2 = 1.0 - w0 - w1;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let uv = [0, 1].map(|k| v[0].uv[k] * w0 + v[1].uv[k] * w1 + v[2].uv[k] * w2);
                let c = [0, 1, 2, 3].map(|k| v[0].color[k] * w0 + v[1].color[k] * w1 + v[2].color[k] * w2);
                let t = match tex {
                    Some(t) => t.sample(uv[0], uv[1]),
                    None => {
                        // Soft disc when there is no texture.
                        let (du, dv) = (uv[0].fract() * 2.0 - 1.0, uv[1].fract() * 2.0 - 1.0);
                        [1.0, 1.0, 1.0, (1.0 - (du * du + dv * dv)).max(0.0)]
                    }
                };
                let a = (t[3] * c[3]).clamp(0.0, 1.0);
                let src = [t[0] * c[0], t[1] * c[1], t[2] * c[2]];
                let d = &mut self.px[(y * self.width + x) as usize];
                for k in 0..3 {
                    d[k] = match blend {
                        Blend::Alpha => src[k] * a + d[k] * (1.0 - a),
                        Blend::Additive => d[k] + src[k] * a,
                    };
                }
            }
        }
    }

    /// Flat quad in world space (ground grid, markers).
    pub fn quad(&mut self, corners: [V3; 4], color: [f32; 4]) {
        let s: Option<Vec<(f32, f32)>> = corners.iter().map(|c| self.project(*c)).collect();
        let Some(s) = s else { return };
        let sv = |i: usize| Sv {
            x: s[i].0,
            y: s[i].1,
            uv: [0.5, 0.5],
            color,
        };
        let tex = Texture {
            width: 1,
            height: 1,
            rgba: vec![255; 4],
        };
        self.tri([sv(0), sv(1), sv(2)], Some(&tex), Blend::Alpha);
        self.tri([sv(0), sv(2), sv(3)], Some(&tex), Blend::Alpha);
    }

    /// Ground lines every `step` metres in a square of `extent` around `center` (y = `center.y`).
    pub fn grid(&mut self, center: V3, extent: f32, step: f32, color: [f32; 4]) {
        let n = (extent / step) as i32;
        let w = 0.03;
        for i in -n..=n {
            let o = i as f32 * step;
            let (a, b) = (add(center, [o, 0.0, -extent]), add(center, [o, 0.0, extent]));
            self.quad([add(a, [-w, 0.0, 0.0]), add(a, [w, 0.0, 0.0]), add(b, [w, 0.0, 0.0]), add(b, [-w, 0.0, 0.0])], color);
            let (a, b) = (add(center, [-extent, 0.0, o]), add(center, [extent, 0.0, o]));
            self.quad([add(a, [0.0, 0.0, -w]), add(a, [0.0, 0.0, w]), add(b, [0.0, 0.0, w]), add(b, [0.0, 0.0, -w])], color);
        }
    }

    pub fn billboard(&mut self, b: &Billboard, tex: Option<&Texture>, blend: Blend) {
        let (sn, cs) = b.rotation.sin_cos();
        let (r, u) = if b.axis == [0.0; 3] {
            (
                add(scale(self.cam.right, cs), scale(self.cam.up, sn)),
                sub(scale(self.cam.up, cs), scale(self.cam.right, sn)),
            )
        } else {
            let u = normalize(b.axis);
            (normalize(cross(u, self.cam.forward)), u)
        };
        let (hr, hu) = (scale(r, b.size[0] * 0.5), scale(u, b.size[1] * 0.5));
        let [u0, v0, u1, v1] = b.uv_rect;
        let corner = |sx: f32, sy: f32| add(add(b.position, scale(hr, sx)), scale(hu, sy));
        let pts = [corner(-1.0, 1.0), corner(1.0, 1.0), corner(1.0, -1.0), corner(-1.0, -1.0)];
        let uvs = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
        let s: Option<Vec<(f32, f32)>> = pts.iter().map(|c| self.project(*c)).collect();
        let Some(s) = s else { return };
        let sv = |i: usize| Sv {
            x: s[i].0,
            y: s[i].1,
            uv: uvs[i],
            color: b.color,
        };
        self.tri([sv(0), sv(1), sv(2)], tex, blend);
        self.tri([sv(0), sv(2), sv(3)], tex, blend);
    }

    pub fn ribbon(&mut self, verts: &[RibbonVertex], tex: Option<&Texture>, blend: Blend) {
        for t in verts.as_chunks::<3>().0 {
            let s: Option<Vec<(f32, f32)>> = t.iter().map(|v| self.project(v.position)).collect();
            let Some(s) = s else { continue };
            let sv = |i: usize| Sv {
                x: s[i].0,
                y: s[i].1,
                uv: t[i].uv,
                color: t[i].color,
            };
            self.tri([sv(0), sv(1), sv(2)], tex, blend);
        }
    }

    /// Draws a whole frame; `texture` maps a batch's texture path to a loaded texture.
    pub fn frame<'t>(&mut self, f: &FxFrame, texture: impl Fn(Option<&str>) -> Option<&'t Texture>) {
        for r in &f.ribbons {
            self.ribbon(&r.vertices, texture(r.texture.texture.as_deref()), r.blend);
        }
        for b in &f.billboards {
            let t = texture(b.texture.texture.as_deref());
            for q in &b.billboards {
                self.billboard(q, t, b.blend);
            }
        }
    }

    /// Writes the image (values clamped to 0…1, no gamma change: the game colours are already
    /// display values).
    pub fn save_png(&self, path: &Path) -> image::ImageResult<()> {
        let mut img = image::RgbImage::new(self.width, self.height);
        for (i, p) in self.px.iter().enumerate() {
            let (x, y) = (i as u32 % self.width, i as u32 / self.width);
            img.put_pixel(x, y, image::Rgb(p.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8)));
        }
        img.save(path)
    }

    /// Draws a line plot into a rectangle of the image (curve previews); `values` 0…`max`.
    pub fn plot(&mut self, rect: [u32; 4], values: &[f32], max: f32, color: [f32; 3]) {
        let [x0, y0, w, h] = rect;
        for (i, v) in values.iter().enumerate() {
            let x = x0 + (i as u32 * (w - 1)) / (values.len() as u32 - 1).max(1);
            let y = y0 + h - 1 - ((v / max).clamp(0.0, 1.0) * (h - 1) as f32) as u32;
            for dy in 0..2 {
                if let Some(p) = self.px.get_mut(((y + dy).min(self.height - 1) * self.width + x.min(self.width - 1)) as usize) {
                    *p = color;
                }
            }
        }
    }

    /// Fills a screen rectangle.
    pub fn rect(&mut self, rect: [u32; 4], color: [f32; 3]) {
        let [x0, y0, w, h] = rect;
        for y in y0..(y0 + h).min(self.height) {
            for x in x0..(x0 + w).min(self.width) {
                self.px[(y * self.width + x) as usize] = color;
            }
        }
    }
}
