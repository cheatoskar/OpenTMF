//! TMVS CasterShadows (casters.cpp; MIT): depth maps along the light of the static scene for the TMVS chain's long
//! shadows and volumetric light, one around the camera (fine) and one over the whole track (coarse).
//! Deviations: TMVS records the game's draws once they prove static and spreads drawing them over frames (CPU time);
//! here the static groups are known, so a map is drawn whole in the frame it is needed, and one near map is
//! enough (TMVS keeps a second one to fill in the background). Group bounds are spheres, not mesh boxes. Opaque and,
//! with CasterAlphaTest, alpha-tested groups cast. Built only while the chain asks for it.

use glam::{Mat4, Vec3, Vec4};

/// casters.cpp:20.
pub(crate) const MAP_SIZE: u32 = 4096;
pub(crate) const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// casters.cpp:40-46.
const NEAR_HALF: f32 = 160.0;
/// Photo mode (casters.cpp:785-792).
const NEAR_HALF_PHOTO: f32 = 2.0 * NEAR_HALF;
const NEAR_BELOW: f32 = 50.0;
const NEAR_ABOVE: f32 = 80.0;
const NEAR_MOVE: f32 = 40.0;
const NEAR_LIGHT_BEFORE: f32 = 1500.0;
const NEAR_LIGHT_AFTER: f32 = 600.0;
const FAR_MARGIN_DEPTH: f32 = 300.0;

pub(crate) const NEAR: usize = 0;
pub(crate) const FAR: usize = 1;

/// A map's region in the light's frame: across (a), up (b), along (d).
#[derive(Clone, Copy, Default)]
struct Region {
    a0: f32,
    sa: f32,
    b0: f32,
    sb: f32,
    d0: f32,
    sd: f32,
    centre: Vec3,
    active: bool,
}

pub(crate) struct Casters {
    maps: [wgpu::TextureView; 2],
    depth: wgpu::TextureView,
    pub(crate) globals: [wgpu::Buffer; 2],
    pub(crate) binds: [Option<wgpu::BindGroup>; 2],
    /// Opaque, alpha-tested.
    pub(crate) pipes: [wgpu::RenderPipeline; 2],
    u: Vec3,
    v: Vec3,
    f: Vec3,
    light_set: bool,
    regions: [Region; 2],
    complete: [bool; 2],
    /// Maps to draw this frame.
    pub(crate) redraw: [bool; 2],
    /// CasterAlphaTest: fences and grids cast patterned shadows; off they cast none.
    pub(crate) alpha: bool,
    /// The painted horizon isn't drawn, so it casts nothing (GameSkyClouds, `SceneRenderer::horizon_hidden`).
    pub(crate) no_horizon: bool,
    /// The maps are used this frame (the light is up).
    lit: bool,
    near_half: f32,
}

fn view(device: &crate::dev::Dev, label: &str, format: wgpu::TextureFormat, usage: wgpu::TextureUsages) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: MAP_SIZE, height: MAP_SIZE, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
        .create_view(&Default::default())
}

/// A world box's bounds in the light's frame (casters.cpp:630).
fn light_box(lo: Vec3, hi: Vec3, u: Vec3, v: Vec3, f: Vec3) -> [f32; 6] {
    let mut out = [1e30, -1e30, 1e30, -1e30, 1e30, -1e30];
    for corner in 0..8 {
        let p = Vec3::new(
            if corner & 1 != 0 { hi.x } else { lo.x },
            if corner & 2 != 0 { hi.y } else { lo.y },
            if corner & 4 != 0 { hi.z } else { lo.z },
        );
        for (j, axis) in [u, v, f].into_iter().enumerate() {
            let l = p.dot(axis);
            out[j * 2] = f32::min(out[j * 2], l);
            out[j * 2 + 1] = f32::max(out[j * 2 + 1], l);
        }
    }
    out
}

impl Casters {
    pub(crate) fn new(device: &crate::dev::Dev, pipes: [wgpu::RenderPipeline; 2], globals_size: u64) -> Casters {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let globals = || {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("tmf-render-globals-caster"),
                size: globals_size,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        Casters {
            maps: [view(device, "tmvs-caster-near", FORMAT, usage), view(device, "tmvs-caster-far", FORMAT, usage)],
            depth: view(device, "tmvs-caster-depth", DEPTH, wgpu::TextureUsages::RENDER_ATTACHMENT),
            globals: [globals(), globals()],
            binds: [None, None],
            pipes,
            u: Vec3::X,
            v: Vec3::Y,
            f: Vec3::NEG_Y,
            light_set: false,
            regions: [Region::default(); 2],
            complete: [false; 2],
            redraw: [false; 2],
            alpha: true,
            no_horizon: false,
            lit: false,
            near_half: NEAR_HALF,
        }
    }

    pub(crate) fn set_no_horizon(&mut self, on: bool) {
        if self.no_horizon != on {
            self.no_horizon = on;
            self.complete = [false; 2];
        }
    }

    /// casters.cpp:1525 `setPhoto`: the near map twice as wide, drawn again on a change.
    pub(crate) fn set_photo(&mut self, on: bool) {
        let half = if on { NEAR_HALF_PHOTO } else { NEAR_HALF };
        if half != self.near_half {
            self.near_half = half;
            self.regions[NEAR].active = false;
        }
    }

    /// casters.cpp:1338-1376: the light's frame, the regions, and which maps to draw. `sun`: towards the light;
    /// `bounds`: every caster's world box.
    pub(crate) fn update(&mut self, sun: Vec3, camera: Vec3, bounds: (Vec3, Vec3), alpha: bool) {
        if self.alpha != alpha {
            // plugin.cpp:7286-7289: off drops the kept alpha-tested meshes; here both maps are drawn again either way.
            self.alpha = alpha;
            self.complete = [false; 2];
        }
        self.redraw = [false; 2];
        let f = (-sun).normalize_or_zero();
        self.lit = f.y <= -0.02;
        if !self.lit {
            return;
        }
        if !self.light_set || f.dot(self.f) < 0.999_999 {
            let mut u = Vec3::new(f.z, 0.0, -f.x);
            if u.length_squared() < 1e-6 {
                u = Vec3::X;
            }
            let u = u.normalize();
            let v = f.cross(u).normalize();
            (self.f, self.u, self.v) = (f, u, v);
            self.light_set = true;
            self.regions = [Region::default(); 2];
            self.complete = [false; 2];
        }
        // fitFar (casters.cpp:757): every caster, a fifth more room on every side.
        let mut b = light_box(bounds.0, bounds.1, self.u, self.v, self.f);
        b[4] -= FAR_MARGIN_DEPTH;
        b[5] += FAR_MARGIN_DEPTH;
        let m = &self.regions[FAR];
        if !m.active || b[0] < m.a0 || b[1] > m.a0 + m.sa || b[2] < m.b0 || b[3] > m.b0 + m.sb || b[4] < m.d0 || b[5] > m.d0 + m.sd {
            let (ga, gb, gd) = ((b[1] - b[0]) * 0.2, (b[3] - b[2]) * 0.2, (b[5] - b[4]) * 0.2);
            self.regions[FAR] = Region {
                a0: b[0] - ga,
                sa: b[1] - b[0] + 2.0 * ga,
                b0: b[2] - gb,
                sb: b[3] - b[2] + 2.0 * gb,
                d0: b[4] - gd,
                sd: b[5] - b[4] + 2.0 * gd,
                centre: Vec3::ZERO,
                active: true,
            };
            self.complete[FAR] = false;
        }
        // fitNear (casters.cpp:794), again once the camera is far enough from its centre.
        let n = &self.regions[NEAR];
        let d = camera - n.centre;
        if !n.active || d.x * d.x + d.z * d.z > NEAR_MOVE * NEAR_MOVE || d.y.abs() > NEAR_MOVE * 0.5 {
            let lo = camera - Vec3::new(self.near_half, NEAR_BELOW, self.near_half);
            let hi = camera + Vec3::new(self.near_half, NEAR_ABOVE, self.near_half);
            let b = light_box(lo, hi, self.u, self.v, self.f);
            self.regions[NEAR] = Region {
                a0: b[0],
                sa: b[1] - b[0],
                b0: b[2],
                sb: b[3] - b[2],
                d0: camera.dot(self.f) - NEAR_LIGHT_BEFORE,
                sd: NEAR_LIGHT_BEFORE + NEAR_LIGHT_AFTER,
                centre: camera,
                active: true,
            };
            self.complete[NEAR] = false;
        }
        self.redraw = [!self.complete[NEAR], !self.complete[FAR]];
    }

    pub(crate) fn clip(&self, k: usize) -> Mat4 {
        clip_of(&self.regions[k], self.u, self.v, self.f)
    }

    /// casters.cpp:814, for a bounding sphere.
    pub(crate) fn overlaps(&self, k: usize, centre: Vec3, radius: f32) -> bool {
        let m = &self.regions[k];
        let (a, b) = (centre.dot(self.u), centre.dot(self.v));
        a + radius >= m.a0 && a - radius <= m.a0 + m.sa && b + radius >= m.b0 && b - radius <= m.b0 + m.sb
    }

    /// Clears map `k` (depth 1: nothing in the way) and opens its pass.
    pub(crate) fn begin<'e>(&self, encoder: &'e mut wgpu::CommandEncoder, k: usize, ts: Option<&(wgpu::QuerySet, u32)>) -> wgpu::RenderPass<'e> {
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(if k == NEAR { "tmvs-casters-near" } else { "tmvs-casters-far" }),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.maps[k],
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::WHITE), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                stencil_ops: None,
            }),
            timestamp_writes: ts.map(|(set, i)| wgpu::RenderPassTimestampWrites {
                query_set: set,
                beginning_of_pass_write_index: Some(*i),
                end_of_pass_write_index: Some(i + 1),
            }),
            occlusion_query_set: None,
            multiview_mask: None,
        })
    }

    /// A new scene: every map is drawn again.
    pub(crate) fn reset(&mut self) {
        self.light_set = false;
        self.regions = [Region::default(); 2];
        self.complete = [false; 2];
        self.redraw = [false; 2];
    }

    pub(crate) fn drawn(&mut self, k: usize) {
        self.complete[k] = true;
        self.redraw[k] = false;
    }

    /// The finished maps for the chain (casters.cpp:996 `mapInfo`).
    pub(crate) fn maps(&self) -> crate::tmvs::CasterMaps {
        let info = |k: usize| {
            if !self.lit || !self.complete[k] {
                return None;
            }
            let m = &self.regions[k];
            let rows = rows_of(m, self.u, self.v, self.f);
            let sin_el = f32::max(-self.f.y, 0.05);
            let cos_el = f32::max(1.0 - sin_el * sin_el, 0.0).sqrt();
            let ground = (m.sb / MAP_SIZE as f32) / sin_el;
            Some(crate::tmvs::CasterMap { view: self.maps[k].clone(), rows, texel: 1.0 / MAP_SIZE as f32, bias: (0.15 + 1.5 * ground * cos_el) / m.sd })
        };
        crate::tmvs::CasterMaps { near: info(NEAR), far: info(FAR) }
    }
}

/// World -> the map's clip space (casters.cpp:944-954): x across, y up, z along the light.
fn clip_of(m: &Region, u: Vec3, v: Vec3, f: Vec3) -> Mat4 {
    let (u, v, f) = (u * (2.0 / m.sa), v * (2.0 / m.sb), f / m.sd);
    Mat4::from_cols(
        Vec4::new(u.x, v.x, f.x, 0.0),
        Vec4::new(u.y, v.y, f.y, 0.0),
        Vec4::new(u.z, v.z, f.z, 0.0),
        Vec4::new(-2.0 * m.a0 / m.sa - 1.0, -2.0 * m.b0 / m.sb - 1.0, -m.d0 / m.sd, 1.0),
    )
}

/// World -> map u, v and depth (casters.cpp:996-1006). D3D9 rasterized texel i at x = i and TMVS adds half a texel
/// here; wgpu's pixel centres lie at i + 0.5, so the projection alone gives the texel centre.
fn rows_of(m: &Region, u: Vec3, v: Vec3, f: Vec3) -> [[f32; 4]; 3] {
    let (u, v, f) = (u / m.sa, -v / m.sb, f / m.sd);
    [[u.x, u.y, u.z, -m.a0 / m.sa], [v.x, v.y, v.z, 1.0 + m.b0 / m.sb], [f.x, f.y, f.z, -m.d0 / m.sd]]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_and_rows_agree() {
        let c = Region { a0: -100.0, sa: 400.0, b0: 20.0, sb: 300.0, d0: -900.0, sd: 2100.0, centre: Vec3::ZERO, active: true };
        let f = Vec3::new(0.3, -0.8, 0.5).normalize();
        let u = Vec3::new(f.z, 0.0, -f.x).normalize();
        let v = f.cross(u).normalize();
        let p = Vec3::new(37.0, 12.0, -55.0).extend(1.0);
        let clip = clip_of(&c, u, v, f) * p;
        let r = rows_of(&c, u, v, f).map(Vec4::from_array);
        // texture v runs down, clip y up; depth 0 at d0
        assert!((p.dot(r[0]) - (clip.x * 0.5 + 0.5)).abs() < 1e-5);
        assert!((p.dot(r[1]) - (0.5 - clip.y * 0.5)).abs() < 1e-5);
        assert!((p.dot(r[2]) - clip.z).abs() < 1e-6);
    }
}
