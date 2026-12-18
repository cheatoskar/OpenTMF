//! Menu background: the rotating planet of `Menu\Scene3d\BackgroundNationsForever.Scene3d.Gbx`
//! drawn behind all menus, with its full-screen underlay. Own pipelines and shader
//! (`menu_bg.wgsl`: planet and underlay tinted by time-of-day look-up tables); independent of the track renderer.
//!
//! Sources: scene camera, mobil and light from the `CScene3d` reader (`tmf_gbx::archive::scene`);
//! meshes and materials from `MenuForever\Media\Solid\Planete.Solid.Gbx`; rotation from
//! `Menu\Func\FuncTree\FuncTreeRotate\Planet.FuncTree.Gbx` (period 60 s, axis, 0..2 pi).

use glam::{Mat3, Mat4, Vec3, Vec4};
use wgpu::util::DeviceExt;

use crate::texture::{TexFormat, TextureImage, build_mips_rgba8, decode_bc};

/// Which original material a part uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanetMaterial {
    /// `PlanetSoilOut`: normal map, no refraction.
    SoilOut,
    /// `PlanetSoilEdge`: vertex normals, no refraction.
    SoilEdge,
    /// `PlanetSea`: normal from the centre, refraction of the video.
    Sea,
}

pub struct PlanetPart {
    pub material: PlanetMaterial,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    /// Centre of the visual's bounding box (`GbxBBoxMin/MaxInVisual`).
    pub center: [f32; 3],
    /// Location of the part's tree inside the solid (applied before the rotation).
    pub local: Mat4,
}

/// Textures of one material family (soil or sea), decoded to RGBA8.
#[derive(Default)]
pub struct PlanetTextures {
    pub normal: Option<TextureImage>,
    pub fresnel: Option<TextureImage>,
    pub reflect_y: Option<TextureImage>,
    pub spec_exp4: Option<TextureImage>,
    pub refract_fog: Option<TextureImage>,
}

pub struct MenuBackgroundData {
    pub parts: Vec<PlanetPart>,
    pub soil: PlanetTextures,
    pub sea: PlanetTextures,
    /// `BackGround.dds` (underlay stage "Copy"; also stands in for the sea's video `BgPlanete.bik` until its
    /// first frame is decoded, and for good without ffmpeg).
    pub background: Option<TextureImage>,
    /// `BgPlanete.bik`, the video the sea refracts (Bink file bytes).
    pub video: Option<Vec<u8>>,
    /// `BackgroundLocalDayTime.tga`, 512x1.
    pub daytime: Option<TextureImage>,
    /// Camera location (column vectors, +Z forward, +Y up).
    pub camera: Mat4,
    /// tan of the vertical half angle, near, far (chunk 0x0a003014).
    pub tan_y: f32,
    pub near: f32,
    pub far: f32,
    /// Mobil location times the solid's root tree location.
    pub planet: Mat4,
    pub spin_axis: Vec3,
    pub spin_period_s: f32,
    /// Direction the directional light travels, and its colour.
    pub light_dir: Vec3,
    pub light_rgb: Vec3,
}

/// `GmIso4` as stored: rotation row by row (column vectors), then the translation.
pub fn iso4(m: &[f32; 12]) -> Mat4 {
    Mat4::from_cols(
        Vec4::new(m[0], m[3], m[6], 0.0),
        Vec4::new(m[1], m[4], m[7], 0.0),
        Vec4::new(m[2], m[5], m[8], 0.0),
        Vec4::new(m[9], m[10], m[11], 1.0),
    )
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct PartUniform {
    visual_to_clip: [[f32; 4]; 4],
    visual_to_world: [[f32; 4]; 4],
    world_to_camera: [[f32; 4]; 4],
    eye_in_visual: [f32; 4],
    center_in_visual: [f32; 4],
    light_dir: [f32; 4],
    light_rgb: [f32; 4],
    mode: [f32; 4],
    consts: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex {
    pos: [f32; 3],
    normal: [f32; 3],
}

struct GpuPart {
    /// Sea parts: the textures with the video in place of the background picture.
    tex_video: Option<wgpu::BindGroup>,
    material: PlanetMaterial,
    vb: wgpu::Buffer,
    ib: wgpu::Buffer,
    count: u32,
    center: Vec3,
    local: Mat4,
    ubuf: wgpu::Buffer,
    ubind: wgpu::BindGroup,
    tex: wgpu::BindGroup,
}

pub struct MenuBackground {
    planet: wgpu::RenderPipeline,
    under: wgpu::RenderPipeline,
    parts: Vec<GpuPart>,
    under_ubuf: wgpu::Buffer,
    under_ubind: wgpu::BindGroup,
    under_tex: wgpu::BindGroup,
    background_aspect: f32,
    data_camera: Mat4,
    tan_y: f32,
    near: f32,
    far: f32,
    planet_loc: Mat4,
    spin_axis: Vec3,
    spin_period_s: f32,
    light_dir: Vec3,
    light_rgb: Vec3,
    srgb: bool,
    surface_srgb: bool,
    depth: Option<(wgpu::TextureView, (u32, u32))>,
    post: Post,
    video: Option<MenuVideo>,
}

/// The sea's video, streamed (1745 frames of 720x480, too large to keep decoded) by `tmf_bink` on its own thread.
struct MenuVideo {
    rx: std::sync::mpsc::Receiver<tmf_bink::Video>,
    playback: Option<tmf_bink::Playback>,
    tex: wgpu::Texture,
    size: (u32, u32),
    shown: bool,
    /// Playback clock; stands still while the menu is not drawn (a race) so the decoder never has to catch up.
    clock: f64,
    last: Option<std::time::Instant>,
}

impl MenuVideo {
    fn start(device: &wgpu::Device, data: &[u8]) -> Option<MenuVideo> {
        let header = tmf_bink::check(data).map_err(|e| eprintln!("Menu video: {e}")).ok()?;
        let (tx, rx) = std::sync::mpsc::channel();
        let data: std::sync::Arc<[u8]> = data.into();
        std::thread::Builder::new()
            .name("tmf-render-menu-bink".into())
            .spawn(move || {
                let Some(ff) = tmf_bink::Ffmpeg::shared() else { return };
                match tmf_bink::Video::open(data, ff) {
                    Ok(v) => {
                        let _ = tx.send(v);
                    }
                    Err(e) => eprintln!("Menu video: {e}; the still picture stays"),
                }
            })
            .ok()?;
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("menu_bg video"),
            size: wgpu::Extent3d { width: header.width, height: header.height, depth_or_array_layers: 1 },
            // Seen magnified through the sea only; no mips, so a frame is one upload.
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        Some(MenuVideo { rx, playback: None, tex, size: (header.width, header.height), shown: false, clock: 0.0, last: None })
    }

    fn update(&mut self, queue: &wgpu::Queue) {
        if self.playback.is_none() {
            self.playback = self.rx.try_recv().ok().map(tmf_bink::Playback::new);
        }
        let Some(pb) = self.playback.as_mut() else { return };
        let now = std::time::Instant::now();
        self.clock += self.last.map_or(0.0, |l| now.duration_since(l).as_secs_f64().min(0.1));
        self.last = Some(now);
        let Some(frame) = pb.update(self.clock) else { return };
        let (w, h) = self.size;
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &self.tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            frame,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        self.shown = true;
    }
}

/// Offscreen frame, blur and copy onto the surface (`menu_bg_post.wgsl`).
struct Post {
    layout: wgpu::BindGroupLayout,
    copy: wgpu::RenderPipeline,
    blur: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    /// copy (z: decode), blur h, blur v
    params: [wgpu::Buffer; 3],
    frame: Option<Frame>,
}

struct Frame {
    size: (u32, u32),
    color: wgpu::TextureView,
    blur_b: wgpu::TextureView,
    blur_a: wgpu::TextureView,
    /// copy (color), blur h (color -> a), blur v (a -> b)
    binds: [wgpu::BindGroup; 3],
}

/// `BackgroundRenderBlur.Texture.Gbx`: 512 x 512 (as the race backdrop, postfx.rs).
const BLUR_SIZE: u32 = 512;
const FRAME_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

fn upload(device: &wgpu::Device, queue: &wgpu::Queue, img: Option<&TextureImage>, label: &str) -> wgpu::TextureView {
    let (w, h, mips) = match img.and_then(rgba_mips) {
        Some(v) => v,
        None => (1, 1, vec![vec![255u8; 4]]),
    };
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: mips.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    for (level, data) in mips.iter().enumerate() {
        let (lw, lh) = ((w >> level).max(1), (h >> level).max(1));
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &tex, mip_level: level as u32, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            data,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(lw * 4), rows_per_image: Some(lh) },
            wgpu::Extent3d { width: lw, height: lh, depth_or_array_layers: 1 },
        );
    }
    tex.create_view(&wgpu::TextureViewDescriptor::default())
}

fn rgba_mips(img: &TextureImage) -> Option<(u32, u32, Vec<Vec<u8>>)> {
    let base = img.mips.first()?;
    let rgba = match img.format {
        TexFormat::Rgba8 => base.clone(),
        f => decode_bc(f, base, img.width, img.height)?,
    };
    Some((img.width, img.height, build_mips_rgba8(rgba, img.width, img.height)))
}

impl MenuBackground {
    /// `surface`: format [`Self::draw`] copies the frame into. The planet itself is drawn into an
    /// `Rgba8Unorm` frame holding the original's gamma-encoded values.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, surface: wgpu::TextureFormat, data: &MenuBackgroundData) -> MenuBackground {
        let target = FRAME_FORMAT;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("menu_bg"),
            source: wgpu::ShaderSource::Wgsl(include_str!("menu_bg.wgsl").into()),
        });
        let ubuf_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("menu_bg part"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            }],
        });
        let tex_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let samp_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let planet_tex_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("menu_bg planet tex"),
            entries: &[tex_entry(0), tex_entry(1), tex_entry(2), tex_entry(3), tex_entry(4), tex_entry(5), samp_entry(6), samp_entry(7)],
        });
        let under_tex_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("menu_bg under tex"),
            entries: &[tex_entry(0), tex_entry(1), samp_entry(2)],
        });
        let sampler = |u, v| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                address_mode_u: u,
                address_mode_v: v,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                ..Default::default()
            })
        };
        let wrap = sampler(wgpu::AddressMode::Repeat, wgpu::AddressMode::Repeat);
        let lut = sampler(wgpu::AddressMode::Repeat, wgpu::AddressMode::ClampToEdge);
        let clamp = sampler(wgpu::AddressMode::ClampToEdge, wgpu::AddressMode::ClampToEdge);

        let layout = |tex: &wgpu::BindGroupLayout| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("menu_bg"),
                bind_group_layouts: &[Some(&ubuf_layout), Some(tex)],
                immediate_size: 0,
            })
        };
        let depth_state = |write| wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(write),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        };
        let color = [Some(wgpu::ColorTargetState { format: target, blend: None, write_mask: wgpu::ColorWrites::ALL })];
        let planet = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("menu_bg planet"),
            layout: Some(&layout(&planet_tex_layout)),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_planet"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_planet"),
                compilation_options: Default::default(),
                targets: &color,
            }),
            primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
            depth_stencil: Some(depth_state(true)),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let under = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("menu_bg underlay"),
            layout: Some(&layout(&under_tex_layout)),
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs_under"), compilation_options: Default::default(), buffers: &[] },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_under"),
                compilation_options: Default::default(),
                targets: &color,
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(depth_state(false)),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let views = |t: &PlanetTextures, label: &str| {
            [
                upload(device, queue, t.normal.as_ref(), label),
                upload(device, queue, t.fresnel.as_ref(), label),
                upload(device, queue, t.reflect_y.as_ref(), label),
                upload(device, queue, t.spec_exp4.as_ref(), label),
                upload(device, queue, t.refract_fog.as_ref(), label),
            ]
        };
        let soil = views(&data.soil, "menu_bg soil");
        let sea = views(&data.sea, "menu_bg sea");
        let background = upload(device, queue, data.background.as_ref(), "menu_bg background");
        let daytime = upload(device, queue, data.daytime.as_ref(), "menu_bg daytime");
        let video = data.video.as_deref().and_then(|d| MenuVideo::start(device, d));
        let video_view = video.as_ref().map(|v| v.tex.create_view(&wgpu::TextureViewDescriptor::default()));
        let new_ubuf = || {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("menu_bg part"),
                size: std::mem::size_of::<PartUniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let ubind = |buf: &wgpu::Buffer| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("menu_bg part"),
                layout: &ubuf_layout,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: buf.as_entire_binding() }],
            })
        };
        let parts = data
            .parts
            .iter()
            .filter(|p| !p.indices.is_empty())
            .map(|p| {
                let verts: Vec<Vertex> = p.positions.iter().zip(&p.normals).map(|(&pos, &normal)| Vertex { pos, normal }).collect();
                let t = if p.material == PlanetMaterial::Sea { &sea } else { &soil };
                let bind = |behind: &wgpu::TextureView| {
                    device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("menu_bg planet tex"),
                        layout: &planet_tex_layout,
                        entries: &[
                            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&t[0]) },
                            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&t[1]) },
                            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&t[2]) },
                            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&t[3]) },
                            wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&t[4]) },
                            wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(behind) },
                            wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::Sampler(&wrap) },
                            wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::Sampler(&lut) },
                        ],
                    })
                };
                let tex = bind(&background);
                let tex_video = video_view.as_ref().filter(|_| p.material == PlanetMaterial::Sea).map(bind);
                let ubuf = new_ubuf();
                GpuPart {
                    tex_video,
                    material: p.material,
                    vb: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("menu_bg vb"),
                        contents: bytemuck::cast_slice(&verts),
                        usage: wgpu::BufferUsages::VERTEX,
                    }),
                    ib: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("menu_bg ib"),
                        contents: bytemuck::cast_slice(&p.indices),
                        usage: wgpu::BufferUsages::INDEX,
                    }),
                    count: p.indices.len() as u32,
                    center: Vec3::from_array(p.center),
                    local: p.local,
                    ubind: ubind(&ubuf),
                    ubuf,
                    tex,
                }
            })
            .collect();
        let under_ubuf = new_ubuf();
        let under_tex = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("menu_bg under tex"),
            layout: &under_tex_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&background) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&daytime) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&clamp) },
            ],
        });
        let background_aspect = data.background.as_ref().map_or(0.5, |b| b.height as f32 / b.width.max(1) as f32);
        MenuBackground {
            planet,
            under,
            parts,
            under_ubind: ubind(&under_ubuf),
            under_ubuf,
            under_tex,
            background_aspect,
            data_camera: data.camera,
            tan_y: data.tan_y,
            near: data.near,
            far: data.far,
            planet_loc: data.planet,
            spin_axis: data.spin_axis.normalize_or(Vec3::Y),
            spin_period_s: data.spin_period_s,
            light_dir: data.light_dir.normalize_or(Vec3::NEG_Y),
            light_rgb: data.light_rgb,
            srgb: target != target.remove_srgb_suffix(),
            surface_srgb: surface != surface.remove_srgb_suffix(),
            depth: None,
            post: Post::new(device, surface),
            video,
        }
    }

    /// Draws the planet into the offscreen frame, makes the blurred copy and copies the frame onto
    /// `surface` (cleared). `time_s`: seconds since the menu started, `daytime` see [`Self::render`].
    pub fn draw(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, enc: &mut wgpu::CommandEncoder, surface: &wgpu::TextureView, size: (u32, u32), time_s: f64, daytime: f32) {
        let size = (size.0.max(1), size.1.max(1));
        if self.post.frame.as_ref().is_none_or(|f| f.size != size) {
            self.post.frame = Some(self.post.frame(device, size));
        }
        let color = self.post.frame.as_ref().expect("frame").color.clone();
        self.render(device, queue, enc, &color, size, time_s, daytime);
        self.post.run(queue, enc, surface, size, self.surface_srgb);
    }

    /// The blurred frame (512 x 512, screen-aligned, gamma-encoded) for the menu windows.
    pub fn blur_view(&self) -> Option<&wgpu::TextureView> {
        self.post.frame.as_ref().map(|f| &f.blur_b)
    }

    /// Projection of the scene camera: +Z forward, +Y up, screen right is -X (right-handed);
    /// vertical angle from the file, horizontal from the target's aspect.
    fn view_proj(&self, aspect: f32) -> (Mat4, Mat4) {
        let view = self.data_camera.inverse();
        let (n, f) = (self.near, self.far);
        let (sx, sy) = (1.0 / (self.tan_y * aspect), 1.0 / self.tan_y);
        let proj = Mat4::from_cols(
            Vec4::new(-sx, 0.0, 0.0, 0.0),
            Vec4::new(0.0, sy, 0.0, 0.0),
            Vec4::new(0.0, 0.0, f / (f - n), 1.0),
            Vec4::new(0.0, 0.0, -f * n / (f - n), 0.0),
        );
        (proj, view)
    }

    /// Draws underlay and planet into `view` (cleared). `time_s`: seconds since the menu started,
    /// `daytime`: local time of day in [0, 1) (`GbxLocalDayTime`).
    pub fn render(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, size: (u32, u32), time_s: f64, daytime: f32) {
        if self.depth.as_ref().is_none_or(|d| d.1 != size) {
            let t = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("menu_bg depth"),
                size: wgpu::Extent3d { width: size.0.max(1), height: size.1.max(1), depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            self.depth = Some((t.create_view(&wgpu::TextureViewDescriptor::default()), size));
        }
        // The vertical angle is the file's, the horizontal one follows the window: a native 2552 x 1367
        // shot of the original shows the globe round, not stretched from 4:3.
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        let (proj, view_m) = self.view_proj(aspect);
        let angle = if self.spin_period_s > 0.0 {
            ((time_s / self.spin_period_s as f64).fract() as f32) * std::f32::consts::TAU
        } else {
            0.0
        };
        let spin = Mat4::from_mat3(Mat3::from_axis_angle(self.spin_axis, angle));
        if let Some(v) = self.video.as_mut() {
            v.update(queue);
        }
        let srgb = if self.srgb { 1.0 } else { 0.0 };
        let eye_world = self.data_camera.w_axis.truncate();
        let world_to_camera = Mat4::from_mat3(Mat3::from_mat4(view_m));
        for p in &self.parts {
            let to_world = self.planet_loc * spin * p.local;
            let eye_v = to_world.inverse().transform_point3(eye_world);
            let mode_y = match p.material {
                PlanetMaterial::SoilOut => 0.0,
                PlanetMaterial::Sea => 1.0,
                PlanetMaterial::SoilEdge => 2.0,
            };
            let refract = if p.material == PlanetMaterial::Sea { 1.0 } else { 0.0 };
            let consts = match p.material {
                // PlanetSeaPC3: RefractIndice 1, VideoDist 0.45.
                PlanetMaterial::Sea => [32.0, 1.0, 1.0, 0.45],
                // PlanetSoilOutPC3: BumpScale 1, BumpTcScale 32.
                _ => [32.0, 1.0, 1.0, 1.0],
            };
            let u = PartUniform {
                visual_to_clip: (proj * view_m * to_world).to_cols_array_2d(),
                visual_to_world: to_world.to_cols_array_2d(),
                world_to_camera: world_to_camera.to_cols_array_2d(),
                eye_in_visual: eye_v.extend(1.0).to_array(),
                center_in_visual: p.center.extend(1.0).to_array(),
                light_dir: self.light_dir.extend(0.0).to_array(),
                light_rgb: self.light_rgb.extend(1.0).to_array(),
                mode: [daytime, mode_y, refract, srgb],
                consts,
            };
            queue.write_buffer(&p.ubuf, 0, bytemuck::bytes_of(&u));
        }
        let under = PartUniform {
            visual_to_clip: Mat4::IDENTITY.to_cols_array_2d(),
            visual_to_world: Mat4::IDENTITY.to_cols_array_2d(),
            world_to_camera: Mat4::IDENTITY.to_cols_array_2d(),
            eye_in_visual: [0.0; 4],
            center_in_visual: [0.0; 4],
            light_dir: [0.0; 4],
            light_rgb: [0.0; 4],
            mode: [daytime, 0.0, 0.0, srgb],
            // The picture keeps its proportions until its width is used up (wider windows stretch it, never repeat).
            consts: [(self.background_aspect * aspect).min(1.0), UNDERLAY_SCALE, 0.0, 0.0],
        };
        queue.write_buffer(&self.under_ubuf, 0, bytemuck::bytes_of(&under));

        let depth = &self.depth.as_ref().expect("depth").0;
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("menu_bg"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.planet);
        let video_on = self.video.as_ref().is_some_and(|v| v.shown);
        for p in &self.parts {
            pass.set_bind_group(0, &p.ubind, &[]);
            pass.set_bind_group(1, p.tex_video.as_ref().filter(|_| video_on).unwrap_or(&p.tex), &[]);
            pass.set_vertex_buffer(0, p.vb.slice(..));
            pass.set_index_buffer(p.ib.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..p.count, 0, 0..1);
        }
        pass.set_pipeline(&self.under);
        pass.set_bind_group(0, &self.under_ubind, &[]);
        pass.set_bind_group(1, &self.under_tex, &[]);
        pass.draw(0..3, 0..1);
    }
}

impl Post {
    fn new(device: &wgpu::Device, surface: wgpu::TextureFormat) -> Post {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("menu_bg post"),
            source: wgpu::ShaderSource::Wgsl(include_str!("menu_bg_post.wgsl").into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("menu_bg post"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("menu_bg post"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str, format: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("menu_bg post"),
                layout: Some(&pl),
                vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs_full"), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let buf = || {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("menu_bg post"),
                size: 16,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        Post {
            copy: pipeline("fs_copy", surface),
            blur: pipeline("fs_blur", FRAME_FORMAT),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            params: [buf(), buf(), buf()],
            layout,
            frame: None,
        }
    }

    fn frame(&self, device: &wgpu::Device, size: (u32, u32)) -> Frame {
        let target = |w, h, label| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: FRAME_FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let color = target(size.0, size.1, "menu_bg frame");
        let blur_a = target(BLUR_SIZE, BLUR_SIZE, "menu_bg blur a");
        let blur_b = target(BLUR_SIZE, BLUR_SIZE, "menu_bg blur b");
        let bind = |src: &wgpu::TextureView, i: usize| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("menu_bg post"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: self.params[i].as_entire_binding() },
                ],
            })
        };
        let binds = [bind(&color, 0), bind(&color, 1), bind(&blur_a, 2)];
        Frame { size, color, blur_a, blur_b, binds }
    }

    fn run(&self, queue: &wgpu::Queue, enc: &mut wgpu::CommandEncoder, surface: &wgpu::TextureView, _size: (u32, u32), srgb: bool) {
        let Some(f) = self.frame.as_ref() else { return };
        let step = 1.0 / BLUR_SIZE as f32;
        queue.write_buffer(&self.params[0], 0, bytemuck::cast_slice(&[0.0f32, 0.0, if srgb { 1.0 } else { 0.0 }, 0.0]));
        queue.write_buffer(&self.params[1], 0, bytemuck::cast_slice(&[step, 0.0, 0.0, 0.0f32]));
        queue.write_buffer(&self.params[2], 0, bytemuck::cast_slice(&[0.0, step, 0.0, 0.0f32]));
        let passes: [(&wgpu::TextureView, &wgpu::RenderPipeline, usize); 3] =
            [(&f.blur_a, &self.blur, 1), (&f.blur_b, &self.blur, 2), (surface, &self.copy, 0)];
        for (view, pipe, bind) in passes {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("menu_bg post"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, &f.binds[bind], &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

/// Factor of the underlay combine (`BackGround` x day-time colour x this) [Q: the fixed-function
/// stage combine of `BackgroundUnderlayPC0` is not in the data; 2 (modulate2x) assumed].
const UNDERLAY_SCALE: f32 = 2.0;

/// Local time of day as a fraction (0 = midnight), from the system clock; `None` if the local
/// offset is unknown.
pub fn local_daytime() -> f32 {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let offset = local_offset_s();
    (((secs as i64 + offset).rem_euclid(86_400)) as f32) / 86_400.0
}

#[cfg(windows)]
fn local_offset_s() -> i64 {
    #[repr(C)]
    struct TimeZoneInformation {
        bias: i32,
        standard_name: [u16; 32],
        standard_date: [u16; 8],
        standard_bias: i32,
        daylight_name: [u16; 32],
        daylight_date: [u16; 8],
        daylight_bias: i32,
    }
    unsafe extern "system" {
        fn GetTimeZoneInformation(tz: *mut TimeZoneInformation) -> u32;
    }
    // SAFETY: plain out-parameter of the documented size.
    let mut tz: TimeZoneInformation = unsafe { std::mem::zeroed() };
    let r = unsafe { GetTimeZoneInformation(&mut tz) };
    let bias = match r {
        2 => tz.bias + tz.daylight_bias,
        0xffff_ffff => 0,
        _ => tz.bias + tz.standard_bias,
    };
    -(bias as i64) * 60
}

#[cfg(unix)]
fn local_offset_s() -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) as libc::time_t;
    // SAFETY: `localtime_r` writes only into the zeroed `tm` we own; both pointers are valid.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&now, &mut tm) }.is_null() {
        return 0;
    }
    i64::from(tm.tm_gmtoff)
}

#[cfg(not(any(windows, unix)))]
fn local_offset_s() -> i64 {
    0
}

#[cfg(feature = "pak")]
pub use load::load;

#[cfg(feature = "pak")]
mod load {
    use super::*;
    use tmf_gbx::archive::{Archive, NodeDump, NodeRef, Options, Value, read_archive_with, scene};
    use tmf_pak::PackSet;

    const SCENE: &str = r"Menu\Scene3d\BackgroundNationsForever.Scene3d.Gbx";
    const TEX: &str = r"MenuForever\Media\Texture\";

    fn texture(set: &PackSet, name: &str) -> Option<TextureImage> {
        let img = tmf_gbx::load_bitmap(set, &format!("{TEX}{name}")).ok()?;
        let tga = img.source.contains("TGA");
        let mut t = crate::pak::convert(img);
        if tga {
            flip_rows(&mut t);
        }
        Some(t)
    }

    /// Bink file behind a texture (`BgPlanete.Texture.gbx` -> `Image\BgPlanete.bik`, loose under `GameData`).
    fn video(set: &PackSet, name: &str) -> Option<Vec<u8>> {
        let r = tmf_gbx::BitmapLoader::new(set).resolve(&format!("{TEX}{name}")).ok()?;
        tmf_bink::is_bink_path(&r.image_plain_path).then(|| set.read_located(&r.image).ok())?
    }

    /// TGA files store the bottom row first. The planet's look-up tables only match the
    /// references (dark continents, glowing limb) when row 0 of the file is read as v = 0, as the
    /// file stores it; the image decoder turns the picture upright.
    fn flip_rows(t: &mut TextureImage) {
        if t.format != TexFormat::Rgba8 {
            return;
        }
        let (w, h) = (t.width as usize, t.height as usize);
        if let Some(m) = t.mips.first_mut().filter(|m| m.len() == w * h * 4) {
            let rows: Vec<Vec<u8>> = m.chunks(w * 4).rev().map(<[u8]>::to_vec).collect();
            *m = rows.concat();
        }
        t.mips.truncate(1);
    }

    /// Reads scene, planet solid, rotation and textures. `None` if any essential part is missing
    /// (the menu then keeps its still background).
    pub fn load(set: &PackSet) -> Option<MenuBackgroundData> {
        let r = set.resolve(SCENE)?;
        let a = read_archive_with(set.open_stream_ref(r).ok()?, &Options::default());
        if !a.complete {
            return None;
        }
        let s = scene::scene3d(&a, SCENE);
        let cam = s.camera?;
        let planet_mobil = s.mobils.iter().find(|m| m.solid.as_deref().is_some_and(|p| p.ends_with("Planete.Solid.Gbx")))?;
        let solid_path = planet_mobil.solid.clone()?;
        let (parts, root_loc, func) = planet_parts(set, &solid_path)?;
        let (spin_axis, spin_period_s) = func.and_then(|f| spin(set, &f)).unwrap_or((Vec3::Y, 0.0));
        let dir = s.lights.iter().find(|l| l.class == 0x0400_7000);
        // The light travels along the third column of its location [Q: axis convention of GxLightDirectional].
        let light_dir = dir.map_or(Vec3::NEG_Y, |l| iso4(&l.location).z_axis.truncate());
        Some(MenuBackgroundData {
            parts,
            soil: PlanetTextures {
                normal: texture(set, "PlanetSoilN.Texture.Gbx"),
                fresnel: texture(set, "PlanetSoilFresnel.Texture.gbx"),
                reflect_y: texture(set, "PlanetSoilReflectY.Texture.gbx"),
                spec_exp4: texture(set, "PlanetSoilSpecExp4.Texture.gbx"),
                refract_fog: None,
            },
            sea: PlanetTextures {
                normal: None,
                fresnel: texture(set, "PlanetSeaFresnel.Texture.gbx"),
                reflect_y: texture(set, "PlanetSeaReflectY.Texture.gbx"),
                spec_exp4: texture(set, "PlanetSeaSpecExp4.Texture.gbx"),
                refract_fog: texture(set, "PlanetSeaRefractFog.Texture.gbx"),
            },
            background: texture(set, "BackGround.Texture.gbx"),
            video: video(set, "BgPlanete.Texture.gbx"),
            daytime: texture(set, "BackgroundLocalDayTime.Texture.gbx"),
            camera: iso4(&cam.location),
            tan_y: cam.tan_max[1],
            near: cam.near,
            far: cam.far,
            planet: iso4(&planet_mobil.location) * root_loc,
            spin_axis,
            spin_period_s,
            light_dir,
            light_rgb: dir.map_or(Vec3::ONE, |l| Vec3::from_array(l.color)),
        })
    }

    /// `CFuncTreeRotate`: axis (chunk 0x0501e001) and period (`CFuncPlug` 0x0500b005).
    fn spin(set: &PackSet, path: &str) -> Option<(Vec3, f32)> {
        let r = set.resolve(path)?;
        let a = read_archive_with(set.open_stream_ref(r).ok()?, &Options::default());
        let root = a.root()?;
        let axis = root.chunk(0x0501_e001)?.field("axis").and_then(Value::as_floats)?;
        let period = root.chunk(0x0500_b005)?.field("period").and_then(Value::as_f32)?;
        Some((Vec3::new(axis[0], axis[1], axis[2]), period))
    }

    fn node(a: &Archive, r: NodeRef) -> Option<&NodeDump> {
        a.nodes.get(&r.index()?)
    }

    fn location(n: &NodeDump) -> Mat4 {
        n.chunk(0x0904_f01a)
            .and_then(|c| c.field("location"))
            .and_then(Value::as_floats)
            .and_then(|l| <&[f32; 12]>::try_from(l).ok())
            .map_or(Mat4::IDENTITY, iso4)
    }

    type Parts = (Vec<PlanetPart>, Mat4, Option<String>);

    fn planet_parts(set: &PackSet, path: &str) -> Option<Parts> {
        let r = set.resolve(path)?;
        let a = read_archive_with(set.open_stream_ref(r).ok()?, &Options { keep_skipped: true, ..Options::default() });
        let root = a.root()?;
        let tree = node(&a, root.chunk(0x0900_5011)?.field("tree")?.as_node()?)?;
        let func = match tree.chunk(0x0904_f011).and_then(|c| c.field("func")).and_then(Value::as_node) {
            Some(NodeRef::External(i)) => a.ref_path(path, i),
            _ => None,
        };
        let children = tree.chunk(0x0904_f006)?.field("children")?.as_list()?;
        let mut parts = Vec::new();
        for ch in children {
            let Some(n) = ch.as_node().and_then(|c| node(&a, c)) else { continue };
            let Some(c) = n.chunk(0x0904_f016) else { continue };
            let material = match c.field("shader").and_then(Value::as_node) {
                Some(NodeRef::External(i)) => a.ref_path(path, i).unwrap_or_default(),
                _ => continue,
            };
            let material = if material.ends_with("PlanetSoilOut.Material.gbx") {
                PlanetMaterial::SoilOut
            } else if material.ends_with("PlanetSoilEdge.Material.gbx") {
                PlanetMaterial::SoilEdge
            } else if material.ends_with("PlanetSea.Material.gbx") {
                PlanetMaterial::Sea
            } else {
                continue;
            };
            let Some(v) = c.field("visual").and_then(Value::as_node).and_then(|v| node(&a, v)) else { continue };
            if let Some(mut p) = visual(v, material) {
                p.local = location(n);
                parts.push(p);
            }
        }
        (!parts.is_empty()).then(|| (parts, location(tree), func))
    }

    fn bytes(v: &Value) -> Option<&[u8]> {
        match v {
            Value::Bytes { len, preview } if preview.len() == *len => Some(preview),
            Value::Array { count, stride, preview } if preview.len() == *count as usize * stride => Some(preview),
            _ => None,
        }
    }

    /// Signed 10:10:10 normal (`CPlugVisual` vertex flag 0x20).
    fn snorm10(w: u32) -> [f32; 3] {
        let c = |s: u32| (((w >> s) & 0x3ff) as i32) << 22 >> 22;
        [c(0) as f32 / 511.0, c(10) as f32 / 511.0, c(20) as f32 / 511.0]
    }

    fn visual(v: &NodeDump, material: PlanetMaterial) -> Option<PlanetPart> {
        let geo = v.chunk(0x0900_600e)?;
        let flags = geo.field("flags")?.as_u32()?;
        let count = geo.field("vertex_count")?.as_u32()? as usize;
        let bbox = geo.field("bounding_box")?.as_floats()?;
        let stride = tmf_gbx::archive::vertex_stride(flags) as usize;
        let raw = bytes(v.chunk(0x0902_c004)?.field("vertices")?)?;
        if raw.len() != count * stride || flags & 0x20 == 0 {
            return None;
        }
        let f = |o: usize| f32::from_le_bytes(raw[o..o + 4].try_into().unwrap());
        let positions = (0..count).map(|i| [f(i * stride), f(i * stride + 4), f(i * stride + 8)]).collect();
        let normals = (0..count)
            .map(|i| snorm10(u32::from_le_bytes(raw[i * stride + 12..i * stride + 16].try_into().unwrap())))
            .collect();
        let ib = bytes(v.chunk(0x0906_a001)?.field("indices")?)?;
        let indices: Vec<u32> = ib.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]) as u32).collect();
        if indices.iter().any(|&i| i as usize >= count) {
            return None;
        }
        // Bounding box as stored: centre, then half extents.
        Some(PlanetPart { material, positions, normals, indices, center: [bbox[0], bbox[1], bbox[2]], local: Mat4::IDENTITY })
    }
}

#[cfg(all(test, feature = "pak"))]
mod tests {
    use super::*;

    /// Renders the menu background headless from the installed packs. Writes
    /// `<TMF_MENU_BG_SHOT>-<hour>.png` when the variable is set (outside the repo).
    #[test]
    #[ignore = "needs game data and a GPU"]
    fn renders_planet() {
        let dir = tmf_paths::find_packs(None).expect("packs");
        let set = tmf_pak::PackSet::open(dir).expect("open packs");
        let mut data = load(&set).expect("menu background data");
        assert_eq!(data.parts.len(), 3);
        // `TMF_MENU_BG_NO_VIDEO=1`: the still picture in place of `BgPlanete.bik`.
        if std::env::var_os("TMF_MENU_BG_NO_VIDEO").is_some() {
            data.video = None;
        }
        assert!((data.spin_period_s - 60.0).abs() < 1e-3);
        let inst = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let Ok(adapter) = pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions::default())) else { return };
        let Ok((device, queue)) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())) else { return };
        // `TMF_MENU_BG_SIZE=WxH` for other aspects (16:9, 21:9, 19.5:9 phones).
        let (w, h) = std::env::var("TMF_MENU_BG_SIZE")
            .ok()
            .and_then(|v| v.split_once('x').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))))
            .unwrap_or((1280u32, 720u32));
        let fmt = wgpu::TextureFormat::Rgba8Unorm;
        let mut bg = MenuBackground::new(&device, &queue, fmt, &data);
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: fmt,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = tex.create_view(&Default::default());
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (w * h * 4) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let hours: Vec<f32> = std::env::var("TMF_MENU_BG_HOURS")
            .ok()
            .map(|v| v.split(',').filter_map(|x| x.parse().ok()).collect())
            .unwrap_or_else(|| vec![19.05]);
        // The sea's video arrives from its decode thread (without ffmpeg never: the still picture stays).
        let t0 = std::time::Instant::now();
        while bg.video.as_ref().is_some_and(|v| !v.shown) && t0.elapsed().as_secs() < 10 {
            let mut enc = device.create_command_encoder(&Default::default());
            bg.draw(&device, &queue, &mut enc, &view, (w, h), 0.0, 0.8);
            queue.submit(Some(enc.finish()));
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        for hour in hours {
            let mut enc = device.create_command_encoder(&Default::default());
            bg.draw(&device, &queue, &mut enc, &view, (w, h), 0.0, hour / 24.0);
            enc.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo { texture: &tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) } },
                wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            );
            queue.submit(Some(enc.finish()));
            buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            let px = buf.slice(..).get_mapped_range().unwrap().to_vec();
            buf.unmap();
            // The planet covers the centre: not the underlay colour.
            let c = ((h / 2 * w + w / 2) * 4) as usize;
            assert!(px[c..c + 3].iter().any(|&v| v > 0));
            if let Ok(out) = std::env::var("TMF_MENU_BG_SHOT") {
                image::save_buffer(format!("{out}-{hour}.png"), &px, w, h, image::ColorType::Rgba8).unwrap();
            }
        }
        // `TMF_MENU_BG_BENCH=<frames>`: GPU+CPU time of one background frame at 2560 x 1440.
        if let Some(n) = std::env::var("TMF_MENU_BG_BENCH").ok().and_then(|v| v.parse::<u32>().ok()) {
            let size = (2560u32, 1440u32);
            let big = device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: fmt,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let big_view = big.create_view(&Default::default());
            let mut times = Vec::new();
            for i in 0..n + 10 {
                let t = std::time::Instant::now();
                let mut enc = device.create_command_encoder(&Default::default());
                bg.draw(&device, &queue, &mut enc, &big_view, size, f64::from(i) / 144.0, 0.8);
                queue.submit(Some(enc.finish()));
                device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
                if i >= 10 {
                    times.push(t.elapsed().as_secs_f64() * 1000.0);
                }
            }
            times.sort_by(f64::total_cmp);
            eprintln!("menu_bg 2560x1440: median {:.3} ms, p99 {:.3} ms ({} frames, {})", times[times.len() / 2], times[times.len() * 99 / 100], times.len(), adapter.get_info().name);
        }
    }
}

#[cfg(test)]
mod shader_tests {
    #[test]
    fn shader_validates() {
        let src = include_str!("menu_bg.wgsl");
        let module = naga::front::wgsl::parse_str(src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
    }
}
