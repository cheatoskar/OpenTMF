//! Portals (client experiment `portal`): quads with the picture another camera sees behind them. Nothing here exists
//! until the first [`SceneRenderer::set_portals`] with a quad.
//!
//! The picture covers only the part of the screen the portal takes: the projection is cut down to it, so a small portal
//! costs few pixels and few meshes. It is read by pixel position. It is drawn without shader packs and post-processing,
//! which the main image applies to it like to everything else, and without portals of its own.

use crate::dev::Dev;
use super::{Camera, DynamicObject, GAME_HDR_FORMAT, SceneRenderer};
use glam::{Mat4, Vec2, Vec3, Vec4};

/// [`SceneRenderer::select_view`] indices from here on belong to portals; a split screen has up to four of its own.
const FIRST_VIEW: usize = 4;
/// Pictures of one view.
pub const PORTAL_SLOTS: usize = 8;
/// Slots that keep shadow maps of their own between frames (50 MB each at the high setting, made on first use). The rest
/// is for plain pictures and shares one state.
pub const PORTAL_LIT_SLOTS: usize = 3;
/// Sizes a picture can have, in sixteenths of the screen: a portal coming closer needs a new one only now and then.
const STEPS: [u32; 8] = [1, 2, 3, 4, 6, 8, 12, 16];
/// Depth and multisample targets kept for pictures, and the frames an unused one lives.
const KEPT: usize = 6;
const KEPT_FRAMES: u64 = 240;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PortalLook {
    /// Where a portal would go.
    Ring,
    /// Without its partner.
    Closed,
    /// The picture of this number, from [`SceneRenderer::render_portal_view`].
    View(usize),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum PortalRim {
    #[default]
    Plain,
    /// The pair's other end: its flames run the other way.
    Double,
    /// Nothing can go there.
    Dashed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PortalQuad {
    pub center: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    pub half: Vec2,
    /// In the target's colour space.
    pub color: [f32; 3],
    pub rim: PortalRim,
    /// Marks on the rim, evenly spaced from the top.
    pub marks: u8,
    pub look: PortalLook,
}

/// Camera on the far side of a portal.
#[derive(Clone, Copy, Debug)]
pub struct PortalCamera {
    pub camera: Camera,
    /// Only what lies in front of this world plane (`dot(xyz, p) + w > 0`) is drawn: the wall the partner hangs on
    /// stands between it and the camera.
    pub plane: Vec4,
    /// Screen pixels per pixel of the picture each way: 1, 2 or 4.
    pub shrink: u32,
    /// Without shadow maps and sun flare, for a portal that is small on the screen. Needed from slot
    /// [`PORTAL_LIT_SLOTS`] on.
    pub plain: bool,
}

pub(super) struct Portals {
    quads: Vec<PortalQuad>,
    buf: wgpu::Buffer,
    tex_layout: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    /// Portal and glow by target format, samples and tag attachment.
    pipes: Vec<((wgpu::TextureFormat, u32, bool), [wgpu::RenderPipeline; 2])>,
    current: usize,
    empty: wgpu::BindGroup,
    /// By view and slot.
    pictures: Vec<Option<Picture>>,
    targets: Vec<Targets>,
    frame: u64,
}

struct Targets {
    size: (u32, u32),
    samples: u32,
    sampled_depth: bool,
    depth: wgpu::TextureView,
    msaa: Option<wgpu::TextureView>,
    used: u64,
}

struct Picture {
    size: (u32, u32),
    /// Screen pixel of its first texel.
    origin: (u32, u32),
    shrink: u32,
    view: wgpu::TextureView,
    bind: wgpu::BindGroup,
}

/// The 64 of a track or of 32 players, and the one being aimed.
const MAX_QUADS: usize = 65;
const STRIDE: usize = 80;
const ATTRS: [wgpu::VertexAttribute; 5] =
    wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4];

fn shader_source(tag: bool) -> String {
    let scene = include_str!("../shader.wgsl");
    let globals = &scene[..scene.find("struct Material").expect("globals come first in shader.wgsl")];
    let own = include_str!("portal.wgsl");
    format!("{globals}\n{}", if tag { own.replace("//TAG", "") } else { own.to_owned() })
}

fn picture(device: &Dev, layout: &wgpu::BindGroupLayout, format: wgpu::TextureFormat, size: (u32, u32)) -> Picture {
    let view = device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("tmf-render-portal"),
            size: wgpu::Extent3d { width: size.0.max(1), height: size.1.max(1), depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
        .create_view(&wgpu::TextureViewDescriptor::default());
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("tmf-render-portal"),
        layout,
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) }],
    });
    Picture { size, origin: (0, 0), shrink: 1, view, bind }
}

impl Portals {
    fn new(device: &Dev, bgl0: &wgpu::BindGroupLayout, format: wgpu::TextureFormat) -> Self {
        let tex_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tmf-render-portal"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tmf-render-portal"),
            bind_group_layouts: &[Some(bgl0), Some(&tex_layout)],
            immediate_size: 0,
        });
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tmf-render-portal"),
            size: (MAX_QUADS * STRIDE) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let empty = picture(device, &tex_layout, format, (1, 1)).bind;
        Portals { quads: Vec::new(), buf, tex_layout, layout, pipes: Vec::new(), current: 0, empty, pictures: Vec::new(), targets: Vec::new(), frame: 0 }
    }

    fn picture(&self, look: PortalLook) -> Option<&Picture> {
        let PortalLook::View(k) = look else { return None };
        self.pictures.get(k)?.as_ref()
    }

    /// Index of targets of this kind.
    fn targets(&mut self, device: &Dev, format: wgpu::TextureFormat, size: (u32, u32), samples: u32, sampled_depth: bool) -> usize {
        let frame = self.frame;
        self.targets.retain(|t| t.used + KEPT_FRAMES >= frame && t.samples == samples && t.sampled_depth == sampled_depth);
        let at = self.targets.iter().position(|t| t.size == size).unwrap_or_else(|| {
            if self.targets.len() >= KEPT {
                let oldest = (0..self.targets.len()).min_by_key(|i| self.targets[*i].used).unwrap_or(0);
                self.targets.swap_remove(oldest);
            }
            let (depth, msaa) = super::make_targets(device, format, size, samples, sampled_depth);
            self.targets.push(Targets { size, samples, sampled_depth, depth, msaa, used: frame });
            self.targets.len() - 1
        });
        self.targets[at].used = frame;
        at
    }

    /// Picks the pipeline for the main pass of this frame.
    pub(super) fn prepare(&mut self, device: &Dev, key: (wgpu::TextureFormat, u32, bool)) {
        if self.quads.is_empty() {
            return;
        }
        if let Some(i) = self.pipes.iter().position(|(k, _)| *k == key) {
            self.current = i;
            return;
        }
        let (format, samples, tag) = key;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tmf-render-portal"),
            source: wgpu::ShaderSource::Wgsl(shader_source(tag).into()),
        });
        let pipe = [false, true].map(|glow| {
            let mask = if glow { wgpu::ColorWrites::empty() } else { wgpu::ColorWrites::ALL };
            let blend = glow.then_some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
            let targets = [
                Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL }),
                Some(wgpu::ColorTargetState { format: crate::matmask::TAG_FORMAT, blend: None, write_mask: mask }),
            ];
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("tmf-render-portal"),
                layout: Some(&self.layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(if glow { "vs_glow" } else { "vs_portal" }),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: STRIDE as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &ATTRS,
                    })],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(if glow { "fs_glow" } else { "fs_portal" }),
                    compilation_options: Default::default(),
                    targets: &targets[..if tag { 2 } else { 1 }],
                }),
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: crate::DEPTH_FORMAT,
                    depth_write_enabled: Some(!glow),
                    depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState { constant: 16, slope_scale: 2.0, clamp: 0.0 },
                }),
                multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
                multiview_mask: None,
                cache: None,
            })
        });
        self.current = self.pipes.len();
        self.pipes.push((key, pipe));
    }

    /// The portals themselves with the opaque surfaces, their `glow` after the blended ones.
    pub(super) fn encode(&self, pass: &mut wgpu::RenderPass<'_>, bind0: &wgpu::BindGroup, glow: bool) -> u32 {
        let (Some((_, pipe)), false) = (self.pipes.get(self.current), self.quads.is_empty()) else { return 0 };
        pass.set_pipeline(&pipe[usize::from(glow)]);
        pass.set_bind_group(0, bind0, &[]);
        pass.set_vertex_buffer(0, self.buf.slice(..));
        for (i, q) in self.quads.iter().enumerate() {
            pass.set_bind_group(1, self.picture(q.look).map_or(&self.empty, |p| &p.bind), &[]);
            pass.draw(0..4, i as u32..i as u32 + 1);
        }
        self.quads.len() as u32
    }
}

/// `picture`: first screen pixel and shrink of the picture, if there is one.
fn instance(q: &PortalQuad, picture: Option<((u32, u32), u32)>) -> [f32; 20] {
    let look = match (q.look, picture) {
        (PortalLook::Ring, _) => 0.0,
        (PortalLook::View(_), Some(_)) => 2.0,
        _ => 1.0,
    };
    let ((x, y), shrink) = picture.unwrap_or(((0, 0), 1));
    let (c, r, u) = (q.center, q.right * q.half.x, q.up * q.half.y);
    let rim = q.rim as u8 as f32;
    let [red, green, blue] = q.color;
    [c.x, c.y, c.z, x as f32, r.x, r.y, r.z, y as f32, u.x, u.y, u.z, 1.0 / shrink as f32, red, green, blue, look, rim, f32::from(q.marks), 0.0, 0.0]
}

/// The part of the screen a picture covers.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Part {
    /// Of the picture.
    size: (u32, u32),
    /// First screen pixel, relative to the 3D image.
    origin: (u32, u32),
    /// Pixels of the picture the portal shows.
    scissor: [u32; 4],
}

/// Picture for `rect` (screen pixels) of a 3D image of the size `full`.
fn part(rect: [u32; 4], full: (u32, u32), shrink: u32) -> Part {
    // The shader blends four texels: two more on every side are never cut off.
    let side = |at: u32, len: u32, full: u32| {
        let wanted = len.div_ceil(shrink) + 4;
        let size = STEPS.iter().map(|k| (full * k).div_ceil(16)).find(|s| *s >= wanted).unwrap_or(full).max(1);
        let origin = at.saturating_sub(2 * shrink).min(full.saturating_sub(size * shrink));
        let lo = ((at - origin) / shrink).saturating_sub(1).min(size - 1);
        let hi = ((at + len - origin).div_ceil(shrink) + 1).clamp(lo + 1, size);
        (size, origin, lo, hi - lo)
    };
    let (w, x, sx, sw) = side(rect[0], rect[2], full.0);
    let (h, y, sy, sh) = side(rect[1], rect[3], full.1);
    Part { size: (w, h), origin: (x, y), scissor: [sx, sy, sw, sh] }
}

/// `proj` cut down to the screen pixels `p` covers.
fn cut(proj: Mat4, p: &Part, full: (u32, u32), shrink: u32) -> Mat4 {
    let axis = |origin: u32, size: u32, full: u32| {
        let (full, half) = (full as f32, (size * shrink) as f32 * 0.5);
        ((origin as f32 + half) / full * 2.0 - 1.0, full * 0.5 / half)
    };
    let (cx, kx) = axis(p.origin.0, p.size.0, full.0);
    let (cy, ky) = axis(p.origin.1, p.size.1, full.1);
    let mut m = Mat4::from_scale(Vec3::new(kx, ky, 1.0));
    // Pixels count downwards.
    m.w_axis = Vec4::new(-cx * kx, cy * ky, 0.0, 1.0);
    m * proj
}

/// Share of the screen that a quad seen by `viewer` takes at most.
pub fn portal_share(viewer: &Camera, q: &PortalQuad) -> f32 {
    const SIDE: u32 = 4096;
    screen_rect(viewer.proj * viewer.view, q, (SIDE, SIDE)).map_or(0.0, |[_, _, w, h]| w as f32 * h as f32 / (SIDE * SIDE) as f32)
}

/// `proj` (depth 0..1) with its near plane on the world plane `plane` (Lengyel, "Oblique View Frustum Depth Projection
/// and Clipping"); the far plane still holds all of the old frustum. `proj` itself if the plane does not cut it.
pub(super) fn oblique(proj: Mat4, view: Mat4, plane: Vec4) -> Mat4 {
    let c = view.inverse().transpose() * plane;
    let inv = proj.inverse();
    let clip = inv.transpose() * c;
    let sign = |v: f32| if v < 0.0 { -1.0 } else { 1.0 };
    let q = inv * Vec4::new(sign(clip.x), sign(clip.y), 1.0, 1.0);
    let d = c.dot(q);
    if !d.is_finite() || d <= 0.0 {
        return proj;
    }
    let mut rows = proj.transpose();
    rows.z_axis = c / d;
    rows.transpose()
}

/// Pixels `[x, y, w, h]` the quad covers at most; `None` if it is off the screen.
pub(super) fn screen_rect(view_proj: Mat4, q: &PortalQuad, size: (u32, u32)) -> Option<[u32; 4]> {
    let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
        .map(|(x, y): (f32, f32)| view_proj * (q.center + q.right * (q.half.x * x) + q.up * (q.half.y * y)).extend(1.0));
    let outside = |f: fn(&Vec4) -> f32| corners.iter().all(|c| f(c) < 0.0);
    if outside(|c| c.w + c.x) || outside(|c| c.w - c.x) || outside(|c| c.w + c.y) || outside(|c| c.w - c.y) || outside(|c| c.w) {
        return None;
    }
    let (w, h) = (size.0 as f32, size.1 as f32);
    if corners.iter().any(|c| c.w < 1e-3) {
        return Some([0, 0, size.0, size.1]);
    }
    let (mut lo, mut hi) = (Vec2::INFINITY, Vec2::NEG_INFINITY);
    for c in corners {
        let p = Vec2::new((c.x / c.w * 0.5 + 0.5) * w, (0.5 - c.y / c.w * 0.5) * h);
        (lo, hi) = (lo.min(p), hi.max(p));
    }
    // One pixel of room for the edges of multisampled fragments.
    let lo = (lo.floor() - 1.0).max(Vec2::ZERO);
    let hi = (hi.ceil() + 1.0).min(Vec2::new(w, h));
    (hi.x > lo.x && hi.y > lo.y).then(|| [lo.x as u32, lo.y as u32, (hi.x - lo.x) as u32, (hi.y - lo.y) as u32])
}

impl SceneRenderer {
    /// The portals of the coming frames (at most 65). An empty list costs nothing.
    pub fn set_portals(&mut self, quads: &[PortalQuad]) {
        if self.portals.is_none() && quads.is_empty() {
            return;
        }
        let p = self.portals.get_or_insert_with(|| Portals::new(&self.device, &self.bgl0, self.format));
        p.quads.clear();
        p.quads.extend(quads.iter().take(MAX_QUADS));
        p.frame += 1;
        let mut bytes = Vec::with_capacity(MAX_QUADS * STRIDE);
        for q in &p.quads {
            let picture = p.picture(q.look).map(|v| (v.origin, v.shrink));
            bytes.extend(instance(q, picture).iter().flat_map(|f| f.to_le_bytes()));
        }
        if !bytes.is_empty() {
            self.queue.write_buffer(&p.buf, 0, &bytes);
        }
    }

    /// Draws what `through` sees behind `quad` into the picture `slot` (below [`PORTAL_SLOTS`]) of view `of`
    /// ([`Self::select_view`]), for the frame that `viewer` renders next there. Submits on its own, since the renderer
    /// stages its buffers on the queue. `None` if the quad is not on the screen: nothing was drawn.
    pub fn render_portal_view(&mut self, of: usize, slot: usize, viewer: &Camera, quad: &PortalQuad, through: &PortalCamera, dynamic: &[DynamicObject]) -> Option<PortalLook> {
        if slot >= PORTAL_SLOTS {
            return None;
        }
        self.set_scene_size(self.scene_size());
        // The camera sees the viewport's part of the target.
        let (corner, full) = self.viewport.map(|v| v.clamped(self.size)).map_or(((0, 0), self.size), |v| ((v.x, v.y), (v.width, v.height)));
        let shrink = through.shrink.clamp(1, 4);
        let part = part(screen_rect(viewer.proj * viewer.view, quad, full)?, full, shrink);
        let sampled_depth = self.sampled_depth();
        let p = self.portals.get_or_insert_with(|| Portals::new(&self.device, &self.bgl0, self.format));
        let index = of * PORTAL_SLOTS + slot;
        if p.pictures.len() <= index {
            p.pictures.resize_with(index + 1, || None);
        }
        let pic = match &mut p.pictures[index] {
            Some(v) if v.size == part.size => v,
            other => other.insert(picture(&self.device, &p.tex_layout, self.format, part.size)),
        };
        (pic.origin, pic.shrink) = ((corner.0 + part.origin.0, corner.1 + part.origin.1), shrink);
        let target = pic.view.clone();
        let small = p.targets(&self.device, self.format, part.size, self.caps.samples, sampled_depth);
        let (depth, msaa) = (p.targets[small].depth.clone(), p.targets[small].msaa.clone());
        let camera = Camera { proj: cut(through.camera.proj, &part, full, shrink), ..through.camera };

        // Everything a frame leaves behind for the next one stays as the main image needs it.
        let packs = self.packs.take();
        let list = std::mem::take(&mut self.pack_list);
        let (game_hdr, mat_mask) = (self.game_hdr.take(), self.mat_mask.take());
        let timing = self.timing.take();
        let kept = (self.time, self.time_rendered, self.taa_jitter_index, self.skip_frame_updates, self.other_side, self.stats, self.view);
        let own = (self.size, self.viewport.take(), self.shadows_on, std::mem::replace(&mut self.depth_view, depth), std::mem::replace(&mut self.msaa_view, msaa));
        let scale = self.scale_globals();
        let plain = through.plain || slot >= PORTAL_LIT_SLOTS;
        self.size = part.size;
        self.shadows_on &= !plain;
        self.other_side = true;
        self.skip_frame_updates = true;
        self.nested = Some(Nested { plane: through.plane, rect: Some(part.scissor), scale, plain });
        let state = if plain { PORTAL_LIT_SLOTS } else { slot };
        self.select_view(FIRST_VIEW + (PORTAL_LIT_SLOTS + 1) * of + state);
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("tmf-render-portal") });
        self.render_scene(&mut enc, &target, &camera, dynamic);
        self.queue.submit(Some(enc.finish()));
        self.select_view(kept.6);
        self.nested = None;
        (self.size, self.viewport, self.shadows_on, self.depth_view, self.msaa_view) = own;
        (self.time, self.time_rendered, self.taa_jitter_index, self.skip_frame_updates, self.other_side, self.stats) =
            (kept.0, kept.1, kept.2, kept.3, kept.4, kept.5);
        self.timing = timing;
        (self.game_hdr, self.mat_mask) = (game_hdr, mat_mask);
        (self.packs, self.pack_list) = (packs, list);
        Some(PortalLook::View(index))
    }

    /// Before the main pass, which draws into `game_hdr` or the target's format.
    pub(super) fn prepare_portals(&mut self, game_hdr: bool) {
        if self.nested.is_some() {
            return;
        }
        if let Some(p) = &mut self.portals {
            let format = if game_hdr { GAME_HDR_FORMAT } else { self.format };
            p.prepare(&self.device, (format, self.caps.samples, self.mat_mask.is_some()));
        }
    }
}

/// [`SceneRenderer::render_portal_view`] draws.
#[derive(Clone, Copy)]
pub(super) struct Nested {
    pub plane: Vec4,
    /// The part of the image the portal shows.
    pub rect: Option<[u32; 4]>,
    /// `Globals::scale` of the main image.
    pub scale: [f32; 4],
    /// [`PortalCamera::plain`].
    pub plain: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::camera::rh::{proj::directx::perspective, view::look_to_mat4};

    fn camera() -> (Mat4, Mat4) {
        (perspective(1.2, 1.6, 0.2, 30_000.0), look_to_mat4(Vec3::new(3.0, 2.0, 1.0), Vec3::new(0.2, -0.1, 1.0).normalize(), Vec3::Y))
    }

    fn quad(center: Vec3) -> PortalQuad {
        PortalQuad { center, right: Vec3::NEG_X, up: Vec3::Y, half: Vec2::new(3.0, 2.5), color: [1.0; 3], rim: PortalRim::Plain, marks: 0, look: PortalLook::Ring }
    }

    #[test]
    fn the_near_plane_lies_on_the_portal() {
        let (proj, view) = camera();
        let plane = Vec4::new(0.0, 0.0, 1.0, -10.0);
        let o = oblique(proj, view, plane);
        let depth = |m: Mat4, p: Vec3| {
            let c = m * view * p.extend(1.0);
            (c.x / c.w, c.y / c.w, c.z / c.w)
        };
        for p in [Vec3::new(3.0, 2.0, 10.0), Vec3::new(6.0, 0.0, 10.0)] {
            assert!(depth(o, p).2.abs() < 1e-4, "on the plane");
        }
        assert!(depth(o, Vec3::new(3.0, 2.0, 9.5)).2 < 0.0, "behind it");
        let mut last = 0.0;
        for z in [10.5, 20.0, 100.0, 2000.0, 20_000.0] {
            let p = Vec3::new(3.0 + 0.2 * z, 2.0 - 0.1 * z, z);
            let (a, b) = (depth(o, p), depth(proj, p));
            assert!((a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4, "same place on the screen");
            assert!(a.2 > last && a.2 <= 1.0, "{z}: {}", a.2);
            last = a.2;
        }
        assert_eq!(oblique(proj, view, Vec4::new(0.0, 0.0, -1.0, -10.0)), proj, "a plane behind the camera");
    }

    #[test]
    fn the_rect_covers_the_quad_and_nothing_off_screen() {
        let vp = perspective(1.2, 1.6, 0.2, 30_000.0) * look_to_mat4(Vec3::ZERO, Vec3::Z, Vec3::Y);
        let size = (1600, 1000);
        let [x, y, w, h] = screen_rect(vp, &quad(Vec3::new(0.0, 0.0, 30.0)), size).unwrap();
        assert!(x > 600 && x + w < 1000 && y > 300 && y + h < 700);
        assert!((x + w / 2).abs_diff(800) <= 1 && (y + h / 2).abs_diff(500) <= 1);
        assert_eq!(screen_rect(vp, &quad(Vec3::new(0.0, 0.0, -30.0)), size), None);
        assert_eq!(screen_rect(vp, &quad(Vec3::new(100.0, 0.0, 30.0)), size), None);
        let near = PortalQuad { right: Vec3::Z, ..quad(Vec3::new(0.5, 0.0, 1.0)) };
        assert_eq!(screen_rect(vp, &near, size), Some([0, 0, 1600, 1000]), "it reaches behind the camera");
    }

    #[test]
    fn a_view_without_a_picture_is_drawn_closed() {
        let q = PortalQuad { look: PortalLook::View(0), ..quad(Vec3::ZERO) };
        assert_eq!(instance(&q, None)[15], 1.0);
        let i = instance(&PortalQuad { rim: PortalRim::Double, marks: 3, ..q }, Some(((30, 40), 2)));
        assert_eq!((i[15], i[3], i[7], i[11], i[16], i[17]), (2.0, 30.0, 40.0, 0.5, 1.0, 3.0));
        assert_eq!(instance(&quad(Vec3::ZERO), None)[15], 0.0);
        assert_eq!(std::mem::size_of_val(&i), STRIDE);
    }

    #[test]
    fn a_picture_shows_its_part_of_the_screen_pixel_by_pixel() {
        let (proj, view) = camera();
        let full = (1600, 1000);
        let pixel = |m: Mat4, size: (u32, u32), p: Vec3| {
            let c = m * view * p.extend(1.0);
            Vec2::new((c.x / c.w * 0.5 + 0.5) * size.0 as f32, (0.5 - c.y / c.w * 0.5) * size.1 as f32)
        };
        for rect in [[700, 300, 90, 60], [0, 0, 1600, 1000], [1500, 900, 100, 100], [0, 10, 5, 5], [3, 0, 1200, 7]] {
            for shrink in [1, 2, 4] {
                let p = part(rect, full, shrink);
                assert!(p.size.0 <= full.0 && p.size.1 <= full.1);
                for (k, len) in [(0, p.size.0), (1, p.size.1)] {
                    let origin = [p.origin.0, p.origin.1][k];
                    let (lo, hi) = (p.scissor[k], p.scissor[k] + p.scissor[k + 2]);
                    assert!(hi <= len && origin + lo * shrink <= rect[k] && origin + hi * shrink >= rect[k] + rect[k + 2], "{rect:?} {shrink} {p:?}");
                }
                for world in [Vec3::new(3.0, 2.0, 30.0), Vec3::new(9.0, -4.0, 25.0)] {
                    let screen = pixel(proj, full, world);
                    let there = pixel(cut(proj, &p, full, shrink), p.size, world) * shrink as f32 + Vec2::new(p.origin.0 as f32, p.origin.1 as f32);
                    assert!(screen.distance(there) < 0.02, "{screen} {there}");
                }
            }
        }
        let small = part([700, 300, 90, 60], full, 1).size;
        assert!(small.0 * small.1 < 1600 * 1000 / 50, "a small portal takes a small picture: {small:?}");
    }

    #[test]
    fn a_cut_projection_still_takes_the_portals_plane() {
        let (proj, view) = camera();
        let p = part([700, 300, 90, 60], (1600, 1000), 1);
        let cut = cut(proj, &p, (1600, 1000), 1);
        let plane = Vec4::new(0.0, 0.0, 1.0, -10.0);
        let o = oblique(cut, view, plane);
        let c = o * view * Vec4::new(3.0, 2.0, 10.0, 1.0);
        assert!((c.z / c.w).abs() < 1e-4);
        let (a, b) = (o * view * Vec4::new(4.0, 2.0, 40.0, 1.0), cut * view * Vec4::new(4.0, 2.0, 40.0, 1.0));
        assert!((a.x / a.w - b.x / b.w).abs() < 1e-3 && a.z / a.w > 0.0 && a.z / a.w < 1.0);
    }

    #[test]
    fn the_share_grows_with_the_portal() {
        let (proj, view) = camera();
        let cam = Camera { view, proj, position: Vec3::new(3.0, 2.0, 1.0) };
        let at = |z: f32| portal_share(&cam, &quad(cam.position + Vec3::new(0.2, -0.1, 1.0).normalize() * z));
        assert!(at(10.0) > at(30.0) && at(30.0) > at(200.0) && at(200.0) > 0.0 && at(200.0) < 0.002);
        assert_eq!(at(-30.0), 0.0);
    }

    #[test]
    fn the_shader_is_valid_with_and_without_the_tag() {
        for tag in [false, true] {
            let m = naga::front::wgsl::parse_str(&shader_source(tag)).unwrap_or_else(|e| panic!("tag {tag}: {}", e.message()));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&m).expect("valid");
        }
    }
}
