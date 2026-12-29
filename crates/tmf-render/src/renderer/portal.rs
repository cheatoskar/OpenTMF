//! Portals (client experiment `portal`): quads with the picture another camera sees behind them. Nothing here exists
//! until the first [`SceneRenderer::set_portals`] with a quad.
//!
//! The picture covers only the part of the screen the portal takes: the projection is cut down to it, so a small portal
//! costs few pixels and few meshes. It is read by pixel position. It is drawn without shader packs and post-processing,
//! which the main image applies to it like to everything else. The portals in it can show pictures too, drawn before it.

use crate::dev::Dev;
use super::{Camera, DynamicObject, GAME_HDR_FORMAT, SceneRenderer};
use glam::{Mat4, Vec2, Vec3, Vec4};

/// [`SceneRenderer::select_view`] indices from here on belong to portals; a split screen has up to four of its own.
const FIRST_VIEW: usize = 4;
/// Pictures of one view.
pub const PORTAL_SLOTS: usize = 8;
/// Pictures inside of those: the slots from [`PORTAL_SLOTS`] on.
pub const PORTAL_INNER_SLOTS: usize = 4;
/// Slots that keep shadow maps of their own between frames (50 MB each at the high setting, made on first use). The rest
/// is for plain pictures and shares one state.
pub const PORTAL_LIT_SLOTS: usize = 3;
/// Sizes a picture can have, in sixteenths of the screen: a portal coming closer needs a new one only now and then.
const STEPS: [u32; 8] = [1, 2, 3, 4, 6, 8, 12, 16];
/// Depth and multisample targets kept for pictures, and the frames an unused one lives.
const KEPT: usize = PORTAL_SLOTS + PORTAL_INNER_SLOTS;
const KEPT_FRAMES: u64 = 240;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PortalLook {
    /// Where a portal would go.
    Ring,
    /// Without its partner.
    Closed,
    /// The picture of this number, from [`SceneRenderer::render_portal_view`].
    View(usize),
    /// Of a run that is only shown: a pale rim and a weak glow over what is there.
    Faint,
    /// The one a picture looks out of: it only keeps the grass out of the opening.
    Unseen,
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

/// An image that shows portals: the screen, or the picture in one of them.
#[derive(Clone, Copy, Debug)]
pub struct PortalWindow {
    pub camera: Camera,
    size: (u32, u32),
    /// Of the target, where the image begins.
    corner: (u32, u32),
    /// The part that is seen.
    rect: [u32; 4],
    /// Pixels of the whole screen in this resolution.
    screen: f32,
}

impl PortalWindow {
    fn rect(&self, q: &PortalQuad) -> Option<[u32; 4]> {
        let [x, y, w, h] = screen_rect(self.camera.proj * self.camera.view, q, self.size)?;
        let [sx, sy, sw, sh] = self.rect;
        let (lo, hi) = ((x.max(sx), y.max(sy)), ((x + w).min(sx + sw), (y + h).min(sy + sh)));
        (hi.0 > lo.0 && hi.1 > lo.1).then(|| [lo.0, lo.1, hi.0 - lo.0, hi.1 - lo.1])
    }

    /// Share of the screen that `q` takes in here at most.
    pub fn share(&self, q: &PortalQuad) -> f32 {
        self.rect(q).map_or(0.0, |[_, _, w, h]| w as f32 * h as f32 / self.screen)
    }

    /// The picture of what `through` sees behind `quad`.
    pub fn behind(&self, quad: &PortalQuad, through: &PortalCamera) -> Option<PortalWindow> {
        let shrink = through.shrink.clamp(1, 4);
        Some(self.inner(&part(self.rect(quad)?, self.size, shrink), through, shrink))
    }

    fn inner(&self, part: &Part, through: &PortalCamera, shrink: u32) -> PortalWindow {
        // Its own projection: this image may be a part of the screen already.
        let camera = Camera { proj: cut(self.camera.proj, part, self.size, shrink), ..through.camera };
        PortalWindow { camera, size: part.size, corner: (0, 0), rect: part.scissor, screen: self.screen / (shrink * shrink) as f32 }
    }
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

/// Portals in the ground that the grass knows of at a time: the nearest to the camera.
pub(super) const HOLES: usize = 8;

/// `Globals::holes` and how many there are.
pub(super) fn holes(portals: Option<&Portals>, eye: Vec3) -> ([[f32; 4]; 3 * HOLES], usize) {
    nearest_holes(portals.map_or(&[], |p| &p.quads), eye)
}

fn nearest_holes(quads: &[PortalQuad], eye: Vec3) -> ([[f32; 4]; 3 * HOLES], usize) {
    let mut out = [[0.0; 4]; 3 * HOLES];
    let mut all: Vec<&PortalQuad> = quads.iter().filter(|q| !matches!(q.look, PortalLook::Ring | PortalLook::Faint) && q.right.cross(q.up).y.abs() > 0.5).collect();
    all.sort_by(|a, b| a.center.distance_squared(eye).total_cmp(&b.center.distance_squared(eye)));
    all.truncate(HOLES);
    for (o, q) in out.chunks_exact_mut(3).zip(&all) {
        o[0] = q.center.extend(1.0 / q.half.x).to_array();
        o[1] = q.right.extend(1.0 / q.half.y).to_array();
        o[2] = q.up.extend(0.0).to_array();
    }
    (out, all.len())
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
            if q.look == PortalLook::Unseen || q.look == PortalLook::Faint && !glow {
                continue;
            }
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
        (PortalLook::Faint, _) => 3.0,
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
        self.fill_portals(quads).frame += 1;
    }

    /// For the next submission.
    fn fill_portals(&mut self, quads: &[PortalQuad]) -> &mut Portals {
        let p = self.portals.get_or_insert_with(|| Portals::new(&self.device, &self.bgl0, self.format));
        p.quads.clear();
        p.quads.extend(quads.iter().take(MAX_QUADS));
        let mut bytes = Vec::with_capacity(MAX_QUADS * STRIDE);
        for q in &p.quads {
            let picture = p.picture(q.look).map(|v| (v.origin, v.shrink));
            bytes.extend(instance(q, picture).iter().flat_map(|f| f.to_le_bytes()));
        }
        if !bytes.is_empty() {
            self.queue.write_buffer(&p.buf, 0, &bytes);
        }
        p
    }

    /// The image that `viewer` renders next.
    pub fn portal_window(&mut self, viewer: &Camera) -> PortalWindow {
        self.set_scene_size(self.scene_size());
        // The camera sees the viewport's part of the target.
        let (corner, size) = self.viewport.map(|v| v.clamped(self.size)).map_or(((0, 0), self.size), |v| ((v.x, v.y), (v.width, v.height)));
        PortalWindow { camera: *viewer, size, corner, rect: [0, 0, size.0, size.1], screen: size.0 as f32 * size.1 as f32 }
    }

    /// Draws what `through` sees behind `quad`, which `window` shows, into the picture `slot` of view `of`
    /// ([`Self::select_view`]), with `quads` as the portals in it. Pictures in those come first, and
    /// [`Self::set_portals`] last. Submits on its own, since the renderer stages its buffers on the queue. `None` if the
    /// quad is not in the window: nothing was drawn.
    #[allow(clippy::too_many_arguments)]
    pub fn render_portal_view(&mut self, of: usize, slot: usize, window: &PortalWindow, quad: &PortalQuad, through: &PortalCamera, quads: &[PortalQuad], dynamic: &[DynamicObject]) -> Option<PortalLook> {
        const SLOTS: usize = PORTAL_SLOTS + PORTAL_INNER_SLOTS;
        if slot >= SLOTS {
            return None;
        }
        let shrink = through.shrink.clamp(1, 4);
        let part = part(window.rect(quad)?, window.size, shrink);
        let (device, format, samples, sampled_depth) = (self.device.clone(), self.format, self.caps.samples, self.sampled_depth());
        let p = self.fill_portals(quads);
        let index = of * SLOTS + slot;
        if p.pictures.len() <= index {
            p.pictures.resize_with(index + 1, || None);
        }
        let pic = match &mut p.pictures[index] {
            Some(v) if v.size == part.size => v,
            other => other.insert(picture(&device, &p.tex_layout, format, part.size)),
        };
        (pic.origin, pic.shrink) = ((window.corner.0 + part.origin.0, window.corner.1 + part.origin.1), shrink);
        let target = pic.view.clone();
        let small = p.targets(&device, format, part.size, samples, sampled_depth);
        let (depth, msaa) = (p.targets[small].depth.clone(), p.targets[small].msaa.clone());
        let camera = window.inner(&part, through, shrink).camera;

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

    /// Before a main pass, which draws into `game_hdr` or the target's format.
    pub(super) fn prepare_portals(&mut self, game_hdr: bool) {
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

    #[test]
    fn grass_makes_way_for_portals_in_the_ground() {
        let quad = |x: f32, flat: bool, look| PortalQuad {
            center: Vec3::new(x, 0.0, 0.0),
            right: Vec3::X,
            up: if flat { Vec3::NEG_Z } else { Vec3::Y },
            half: Vec2::new(2.0, 4.0),
            color: [1.0; 3],
            rim: PortalRim::Plain,
            marks: 0,
            look,
        };
        let all = [quad(30.0, true, PortalLook::Closed), quad(1.0, false, PortalLook::Closed), quad(5.0, true, PortalLook::View(0)), quad(2.0, true, PortalLook::Ring)];
        let (rows, n) = nearest_holes(&all, Vec3::ZERO);
        assert_eq!((n, rows[0], rows[3][0]), (2, [5.0, 0.0, 0.0, 0.5], 30.0), "the wall and the one being aimed are none");
        assert_eq!((rows[1], rows[2]), ([1.0, 0.0, 0.0, 0.25], [0.0, 0.0, -1.0, 0.0]));
        let many: Vec<_> = (0..20).map(|k| quad(k as f32, true, PortalLook::Closed)).collect();
        assert_eq!(nearest_holes(&many, Vec3::new(19.0, 0.0, 0.0)).0[3 * (HOLES - 1)][0], 12.0);
        assert_eq!(nearest_holes(&[], Vec3::ZERO), ([[0.0; 4]; 3 * HOLES], 0));
    }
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
    fn a_picture_in_a_picture_shows_its_part_of_the_screen() {
        let full = (1600, 1000);
        let (proj, view) = camera();
        let viewer = Camera { view, proj, position: Vec3::new(3.0, 2.0, 1.0) };
        let ahead = |z: f32, side: f32| viewer.position + Vec3::new(0.2, -0.1, 1.0).normalize() * z + Vec3::X * side;
        let (first, second) = (quad(ahead(12.0, 2.0)), quad(ahead(30.0, 4.0)));
        // Portals that lead back to where they hang, so that all three images show the same place.
        let through = |shrink| PortalCamera { camera: viewer, plane: Vec4::ZERO, shrink, plain: true };
        let screen = PortalWindow { camera: viewer, size: full, corner: (0, 0), rect: [0, 0, full.0, full.1], screen: 1.6e6 };
        for (a, b) in [(1, 1), (1, 2), (2, 1), (2, 2)] {
            let outer = screen.behind(&first, &through(a)).unwrap();
            let inner = outer.behind(&second, &through(b)).unwrap();
            let (p, q) = (part(screen.rect(&first).unwrap(), full, a), part(outer.rect(&second).unwrap(), outer.size, b));
            for world in [ahead(60.0, 8.0), ahead(200.0, 20.0)] {
                let pixel = |c: &Camera, size: (u32, u32)| {
                    let v = c.proj * c.view * world.extend(1.0);
                    Vec2::new((v.x / v.w * 0.5 + 0.5) * size.0 as f32, (0.5 - v.y / v.w * 0.5) * size.1 as f32)
                };
                let origin = |p: &Part| Vec2::new(p.origin.0 as f32, p.origin.1 as f32);
                let there = (pixel(&inner.camera, inner.size) * b as f32 + origin(&q)) * a as f32 + origin(&p);
                assert!(pixel(&viewer, full).distance(there) < 0.05, "{a} {b}: {} {there}", pixel(&viewer, full));
            }
        }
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

    /// An empty scene; `None` without a GPU.
    fn renderer(size: (u32, u32)) -> Option<SceneRenderer> {
        let inst = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let Ok(adapter) = pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions::default())) else { return None };
        let Ok((device, queue)) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: crate::wanted_features(&adapter),
            required_limits: crate::wanted_limits(&adapter),
            ..Default::default()
        })) else {
            return None;
        };
        struct Nothing;
        impl crate::TextureSource for Nothing {
            fn load(&self, path: &str) -> Result<crate::TextureImage, crate::TextureError> {
                Err(crate::TextureError::NoImage(path.to_string()))
            }
            fn describe_material(&self, _: &str) -> Option<crate::MaterialDesc> {
                None
            }
        }
        let mut r = SceneRenderer::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm, crate::Settings::default(), Some(&adapter));
        r.load_scene(&tmf_scene::RenderScene::default(), std::sync::Arc::new(Nothing));
        r.resize(size.0, size.1);
        r.set_time(Some(10.0));
        Some(r)
    }

    #[test]
    fn a_picture_shows_the_portals_in_it_and_their_pictures() {
        const W: u32 = 640;
        const H: u32 = 400;
        let Some(mut r) = renderer((W, H)) else { return };
        // Three places far apart; the views lead from the first to the second and on to the third.
        let at = |x: f32| PortalQuad { look: PortalLook::Closed, ..quad(Vec3::new(x, 20.0, 60.0)) };
        let color = |c: [f32; 3], q: PortalQuad| PortalQuad { color: c, ..q };
        let (first, second, third) = (color([1.0, 0.0, 0.0], at(0.0)), color([0.0, 1.0, 0.0], at(500.0)), color([0.0, 0.0, 1.0], at(1000.0)));
        let eye = |x: f32, back: f32| Camera::look_at(Vec3::new(x + 0.4, 20.3, 60.0 - back), Vec3::new(x, 20.0, 60.0), 1.0, W as f32 / H as f32, 0.2, 30_000.0);
        // Out of an exit that hangs between the camera and the portal it sees.
        let through = |x: f32, back: f32, shrink| PortalCamera { camera: eye(x, back), plane: Vec4::new(0.0, 0.0, 1.0, -50.0), shrink, plain: true };
        let exit = |x: f32| PortalQuad { center: Vec3::new(x, 20.0, 50.05), look: PortalLook::Unseen, half: Vec2::splat(30.0), ..color([1.0, 1.0, 1.0], at(x)) };
        // Every picture has the scale of the screen: from as far away the third would hide behind the rim of the second.
        let (near, far) = (through(500.0, 14.0, 1), through(1000.0, 24.0, 2));
        let viewer = eye(0.0, 6.0);
        // How many pixels each of red, green and blue leads in.
        let count = |r: &mut SceneRenderer, look| {
            r.set_portals(&[PortalQuad { look, ..first }]);
            let rgba = r.capture(&viewer, &[]).unwrap().2;
            [0, 1, 2].map(|c| rgba.chunks_exact(4).filter(|p| (0..3).all(|o| o == c || p[c] > p[o].saturating_add(60))).count())
        };
        let closed = count(&mut r, PortalLook::Closed);
        assert!(closed[0] > 1000 && closed[1..] == [0, 0], "{closed:?}");
        let window = r.portal_window(&viewer);
        let inside = window.behind(&first, &near).unwrap();
        assert!(inside.share(&second) > 0.02 && inside.share(&second) < window.share(&first) && inside.share(&third) == 0.0);
        let inner = r.render_portal_view(0, PORTAL_SLOTS, &inside, &second, &far, &[exit(1000.0), third], &[]).unwrap();
        let mut seen = |look| {
            let look = r.render_portal_view(0, 0, &window, &first, &near, &[exit(500.0), PortalQuad { look, ..second }], &[]).unwrap();
            count(&mut r, look)
        };
        let one = seen(PortalLook::Closed);
        assert!(one[0] > 500 && one[1] > 300 && one[2] == 0, "{one:?}");
        let two = seen(inner);
        println!("one {one:?}, two {two:?}");
        assert!(two[1] > 300 && two[2] > 100, "{two:?}");
    }

    /// Over a picture of the sky alone. Needs a GPU, skips without one.
    #[test]
    fn a_faint_portal_is_a_weak_rim_and_lets_everything_through() {
        const W: u32 = 640;
        const H: u32 = 400;
        let Some(mut r) = renderer((W, H)) else { return };
        let q = PortalQuad { color: [1.0, 0.0, 0.0], look: PortalLook::Closed, ..quad(Vec3::new(431.7, 18.3, 512.05)) };
        let camera = Camera::look_at(q.center - Vec3::Z * 5.0, q.center, 1.1, W as f32 / H as f32, 0.2, 30_000.0);
        let mut shot = |quads: &[PortalQuad]| {
            r.set_portals(quads);
            r.capture(&camera, &[]).unwrap().2
        };
        let (none, faint, closed) = (shot(&[]), shot(&[PortalQuad { look: PortalLook::Faint, ..q }]), shot(&[q]));
        let changed = |v: &[u8]| v.chunks_exact(4).zip(none.chunks_exact(4)).filter(|(a, b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 3)).count();
        assert!(changed(&faint) > 1000 && changed(&faint) * 2 < changed(&closed), "{} of {}", changed(&faint), changed(&closed));
        let middle = ((H / 2 * W + W / 2) * 4) as usize;
        assert_eq!(faint[middle..middle + 4], none[middle..middle + 4], "no face");
        let red = |v: &[u8]| v.chunks_exact(4).zip(none.chunks_exact(4)).map(|(a, b)| u64::from(a[0].saturating_sub(b[0]))).sum::<u64>();
        // 0.61 measured: a closed one is dark inside, so only its rim and glow add red.
        assert!(red(&faint) * 10 < red(&closed) * 7, "{} of {}", red(&faint), red(&closed));
    }

    /// A ring that half covers a portal, and a portal's own glow, lie in one plane with it. Needs a GPU, skips without one.
    #[test]
    fn what_lies_in_one_plane_does_not_fight() {
        const W: u32 = 640;
        const H: u32 = 400;
        let Some(mut r) = renderer((W, H)) else { return };
        let portal = PortalQuad { color: [1.0, 0.0, 0.0], look: PortalLook::Closed, ..quad(Vec3::new(431.7, 18.3, 512.05)) };
        let ring = PortalQuad { center: portal.center + Vec3::X * 2.9, color: [0.0, 1.0, 0.0], look: PortalLook::Ring, ..portal };
        let (mut covered, mut holes, mut band, mut specks) = (0, 0, 0, 0);
        for k in 0..24 {
            let f = k as f32;
            let eye = portal.center + Vec3::new((f * 1.7).sin() * 4.0, (f * 0.9).cos() * 1.5, -2.5 - 0.37 * f);
            let camera = Camera::look_at(eye, portal.center + Vec3::X, 1.1, W as f32 / H as f32, 0.2, 30_000.0);
            let mut shot = |quads: &[PortalQuad]| {
                r.set_portals(quads);
                r.capture(&camera, &[]).unwrap().2
            };
            let (alone, both, own) = (shot(&[ring]), shot(&[portal, ring]), shot(&[portal]));
            let back = (camera.proj * camera.view).inverse();
            // Distance from the middle of `q` as the shader has it.
            let r_of = |q: &PortalQuad, x: u32, y: u32| {
                let ndc = Vec2::new((x as f32 + 0.5) / W as f32 * 2.0 - 1.0, 1.0 - (y as f32 + 0.5) / H as f32 * 2.0);
                let to = back.project_point3(ndc.extend(0.5)) - eye;
                let at = eye + to * ((q.center.z - eye.z) / to.z) - q.center;
                Vec2::new(at.dot(q.right) / q.half.x, at.dot(q.up) / q.half.y).length()
            };
            let px = |v: &[u8], x: u32, y: u32| [0, 1, 2].map(|c| i32::from(v[((y * W + x) * 4 + c) as usize]));
            for (y, x) in (2..H - 2).flat_map(|y| (2..W - 2).map(move |x| (y, x))) {
                let (at_portal, at_ring) = (r_of(&portal, x, y), r_of(&ring, x, y));
                if at_portal < 0.6 && (0.97..0.99).contains(&at_ring) && px(&alone, x, y)[1] > 90 {
                    covered += 1;
                    holes += u32::from(px(&both, x, y)[1] < 60);
                }
                if (0.89..0.98).contains(&at_portal) {
                    band += 1;
                    let mut near: Vec<i32> = [(-1, 0), (1, 0), (0, -1), (0, 1)].map(|(a, b): (i32, i32)| px(&own, x.wrapping_add_signed(a), y.wrapping_add_signed(b))[0]).to_vec();
                    near.sort_unstable();
                    let v = px(&own, x, y)[0];
                    specks += u32::from(v < near[0] - 24 || v > near[3] + 24);
                }
            }
        }
        println!("ring over the portal: {holes} holes in {covered} pixels; rim: {specks} specks in {band} pixels");
        assert!(covered > 1000 && band > 10_000, "{covered} {band}");
        assert!(holes == 0 && specks * 1000 < band, "{holes} of {covered}, {specks} of {band}");
    }

    #[test]
    fn the_shader_is_valid_with_and_without_the_tag() {
        for tag in [false, true] {
            let m = naga::front::wgsl::parse_str(&shader_source(tag)).unwrap_or_else(|e| panic!("tag {tag}: {}", e.message()));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&m).expect("valid");
        }
    }
}
