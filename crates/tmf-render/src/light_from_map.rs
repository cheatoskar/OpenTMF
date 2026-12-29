//! `LightFromMap` of the car paint (`CarSkinMultiSpecPC3`): the original renders
//! the lightmapped ground below every car from above into a tile (camera along the object's Y, cleared to white) and
//! the paint reads it per vertex. Here one value per frame: the lightmap texel of the first surface straight below the car.

use glam::{Mat4, Vec3, Vec4};

use crate::material::MaterialClass;
use crate::scene::{DrawGroup, GpuInstance, GpuVertex, MeshRange};
use crate::texture::{TexFormat, TextureImage};

/// Ray start above the car origin and search depth below it (m). The original's window comes from
/// `CPlugBitmapRenderLightFromMap`, not read [V].
const ABOVE: f32 = 1.0;
const BELOW: f32 = 4.0;

/// Day range of the red channel: `Vehicles\Media\Texture\RenderLightFromMap.Texture.Gbx` (same file in every
/// environment), `CPlugBitmapRenderLightFromMap` chunk 0x09021001 = (-0.5, 0.5); the original
/// turns them into the shader constant `GbxLightFromMap_ScaleAD_TransDA`.
const RED_MIN_MAX: (f32, f32) = (-0.5, 0.5);

/// `LightFromMap.r * ScaleAD.x + TransDA.w` of the paint shaders' day branch: 1.5 for an unshadowed texel.
pub(crate) fn day_scale(red: f32) -> f32 {
    (red - RED_MIN_MAX.0) / (RED_MIN_MAX.1 - RED_MIN_MAX.0)
}

struct Candidate {
    lo: Vec3,
    hi: Vec3,
    inv: Mat4,
    mesh: u32,
    rect: [f32; 4],
}

/// Red channel of a lightmap atlas.
pub(crate) struct RedChannel {
    px: Vec<u8>,
    w: usize,
    h: usize,
}

impl RedChannel {
    pub(crate) fn of(atlas: &TextureImage) -> Option<Self> {
        let base = atlas.mips.first()?;
        let decoded;
        let px: &[u8] = match atlas.format {
            TexFormat::Rgba8 => base,
            f => {
                decoded = crate::texture::decode_bc(f, base, atlas.width, atlas.height)?;
                &decoded
            }
        };
        let (w, h) = (atlas.width as usize, atlas.height as usize);
        (px.len() >= w * h * 4).then(|| RedChannel { px: px.iter().step_by(4).copied().collect(), w, h })
    }
}

#[derive(Default)]
pub(crate) struct LightFromMap {
    pos: Vec<[f32; 3]>,
    uv1: Vec<[f32; 2]>,
    idx: Vec<u32>,
    ranges: Vec<(u32, u32, i32)>,
    cands: Vec<Candidate>,
    red: Vec<u8>,
    w: usize,
    h: usize,
}

impl LightFromMap {
    pub(crate) fn set_geometry(&mut self, verts: &[GpuVertex], idx: &[u32], ranges: &[MeshRange]) {
        self.pos = verts.iter().map(|v| v.pos).collect();
        self.uv1 = verts.iter().map(|v| v.uv1).collect();
        self.idx = idx.to_vec();
        self.ranges = ranges.iter().map(|r| (r.first_index, r.index_count, r.base_vertex)).collect();
        self.cands.clear();
        self.red.clear();
    }

    /// Lightmapped opaque instances and the red channel of the atlas; `None` clears (no lightmap: white).
    pub(crate) fn set_lightmap(&mut self, red: Option<RedChannel>, instances: &[GpuInstance], groups: &[DrawGroup]) {
        self.cands.clear();
        self.red.clear();
        let Some(red) = red else { return };
        (self.red, self.w, self.h) = (red.px, red.w, red.h);
        for g in groups {
            if !matches!(g.class, MaterialClass::Opaque | MaterialClass::AlphaTest) || g.shading & crate::renderer::SHADING_CUT != 0 {
                continue;
            }
            if g.mesh as usize >= self.ranges.len() {
                continue;
            }
            for inst in &instances[g.first_instance as usize..(g.first_instance + g.count) as usize] {
                if inst.lm[0] <= 0.0 || inst.lm[1] <= 0.0 {
                    continue;
                }
                let r = inst.rows;
                let m = Mat4::from_cols(Vec4::from(r[0]), Vec4::from(r[1]), Vec4::from(r[2]), Vec4::W).transpose();
                let (lo, hi) = self.world_bounds(g.mesh, m);
                self.cands.push(Candidate { lo, hi, inv: m.inverse(), mesh: g.mesh, rect: inst.lm });
            }
        }
    }

    fn world_bounds(&self, mesh: u32, m: Mat4) -> (Vec3, Vec3) {
        let (first, count, base) = self.ranges[mesh as usize];
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for &i in &self.idx[first as usize..(first + count) as usize] {
            let p = m.transform_point3(Vec3::from(self.pos[(base + i as i32) as usize]));
            lo = lo.min(p);
            hi = hi.max(p);
        }
        (lo, hi)
    }

    /// Lightmap red (sky visibility) of the first lightmapped surface below `p`; 1 when there is none, like the
    /// original's white clear.
    pub(crate) fn red_below(&self, p: Vec3) -> f32 {
        if self.red.is_empty() {
            return 1.0;
        }
        let top = p.y + ABOVE;
        let mut best: Option<(f32, f32)> = None;
        for c in &self.cands {
            if p.x < c.lo.x || p.x > c.hi.x || p.z < c.lo.z || p.z > c.hi.z || c.lo.y > top || c.hi.y < p.y - BELOW {
                continue;
            }
            let o = c.inv.transform_point3(Vec3::new(p.x, top, p.z));
            let d = c.inv.transform_vector3(Vec3::NEG_Y);
            let (first, count, base) = self.ranges[c.mesh as usize];
            for t in self.idx[first as usize..(first + count) as usize].chunks_exact(3) {
                let v = |k: usize| (base + t[k] as i32) as usize;
                let (a, b, e) = (v(0), v(1), v(2));
                let Some((s, u, w)) = ray_triangle(o, d, self.pos[a].into(), self.pos[b].into(), self.pos[e].into())
                else {
                    continue;
                };
                if s > ABOVE + BELOW || best.is_some_and(|(bs, _)| s >= bs) {
                    continue;
                }
                let uv = |i: usize| glam::Vec2::from(self.uv1[i]);
                let l = uv(a) * (1.0 - u - w) + uv(b) * u + uv(e) * w;
                let au = l.x * c.rect[0] + c.rect[2];
                let av = l.y * c.rect[1] + c.rect[3];
                let x = ((au * self.w as f32) as usize).min(self.w - 1);
                let y = ((av * self.h as f32) as usize).min(self.h - 1);
                best = Some((s, f32::from(self.red[y * self.w + x]) / 255.0));
            }
        }
        best.map_or(1.0, |(_, r)| r)
    }
}

/// Möller–Trumbore, both faces; returns (distance along `d`, u, v). `d` need not be unit length (the distance is
/// then in units of |d|; instance scales are 1 in the stock blocks).
fn ray_triangle(o: Vec3, d: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<(f32, f32, f32)> {
    let e1 = b - a;
    let e2 = c - a;
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-9 {
        return None;
    }
    let inv = 1.0 / det;
    let s = o - a;
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = d.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = e2.dot(q) * inv;
    (t >= 0.0).then_some((t, u, v))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_ground_adds_a_half() {
        assert_eq!([0.0, 0.5, 1.0].map(super::day_scale), [0.5, 1.0, 1.5]);
    }

    use super::*;

    #[test]
    fn ray_hits_triangle_below() {
        let hit = ray_triangle(
            Vec3::new(0.2, 1.0, 0.2),
            Vec3::NEG_Y,
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        );
        let (t, u, v) = hit.unwrap();
        assert!((t - 1.0).abs() < 1e-6 && (u - 0.2).abs() < 1e-6 && (v - 0.2).abs() < 1e-6);
        assert!(ray_triangle(Vec3::new(2.0, 1.0, 2.0), Vec3::NEG_Y, Vec3::ZERO, Vec3::X, Vec3::Z).is_none());
    }
}
