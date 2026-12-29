//! GPU side of the original menus: draws a `tmf_menu` draw list into an own `Rgba8Unorm` target
//! (blending on gamma-encoded values like the original D3D9 menus and `tmf_menu::render`), then
//! copies it onto the surface each frame. The target is redrawn only when the list changes.

use std::collections::HashMap;
use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use tmf_menu::draw::{Blend, DrawList, Rgba};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Vertex {
    pos: [f32; 2],
    uv: [f32; 2],
    color: [f32; 4],
    uv2: [f32; 2],
}

// Same quad shader as tmf_menu::render, so client and menu-demo shots match.
const QUAD_SHADER: &str = r#"
struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) uv2: vec2<f32>,
};
@group(0) @binding(0) var<uniform> screen: vec4<f32>;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;
@group(1) @binding(2) var mask: texture_2d<f32>;

@vertex
fn vs_main(@location(0) pos: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) color: vec4<f32>, @location(3) uv2: vec2<f32>) -> VsOut {
    var o: VsOut;
    o.pos = vec4<f32>(pos.x / screen.x * 2.0 - 1.0, 1.0 - pos.y / screen.y * 2.0, 0.0, 1.0);
    o.uv = uv;
    o.color = color;
    o.uv2 = uv2;
    return o;
}

@fragment
fn fs_main(i: VsOut) -> @location(0) vec4<f32> {
    let c = textureSample(tex, samp, i.uv) * i.color;
    return vec4<f32>(c.rgb, c.a * textureSample(mask, samp, i.uv2).a);
}

fn encode_srgb(c: vec3<f32>) -> vec3<f32> {
    let x = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    return select(1.055 * pow(x, vec3<f32>(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3<f32>(0.0031308));
}

// First pass of BackgroundLayerBlur (`Blend::Blur`): `mask` is the blurred scene (BackBlur) read at the screen
// position, copied to where the control passes the alpha test of BackgroundLayerBlurPC2_1.Shader: greater than 0
// (its apply field 0x03000001: comparison 3 + 2 = D3DCMP_GREATER, reference 0).
@fragment
fn fs_blur(i: VsOut) -> @location(0) vec4<f32> {
    let a = textureSample(tex, samp, i.uv).a * i.color.a;
    var back = textureSample(mask, samp, i.pos.xy / screen.xy).rgb;
    if a < 0.5 / 255.0 { discard; }
    // screen.z: the blurred scene holds linear values, the menus blend gamma-encoded ones.
    if screen.z > 0.5 { back = encode_srgb(back); }
    return vec4<f32>(back * i.color.rgb, 1.0);
}
"#;

// The target holds gamma-encoded values; an sRGB surface encodes again, so decode first.
const BLIT_SHADER: &str = r#"
@group(0) @binding(0) var src: texture_2d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
}

fn decode(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

@fragment
fn fs_plain(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(textureLoad(src, vec2<i32>(p.xy), 0).rgb, 1.0);
}

@fragment
fn fs_srgb(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(decode(textureLoad(src, vec2<i32>(p.xy), 0).rgb), 1.0);
}

// Over the race: the target was cleared transparent, so it holds premultiplied colour. Additive
// quads leave colour at alpha 0 and are added as they are.
@fragment
fn fs_plain_over(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(src, vec2<i32>(p.xy), 0);
}

@fragment
fn fs_srgb_over(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let c = textureLoad(src, vec2<i32>(p.xy), 0);
    if c.a <= 0.0 {
        return vec4<f32>(decode(c.rgb), 0.0);
    }
    return vec4<f32>(decode(min(c.rgb / c.a, vec3<f32>(1.0))) * c.a, c.a);
}
"#;

const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

struct Batch {
    verts: Range<u32>,
    blend: Blend,
    bind: (usize, usize),
    scissor: [u32; 4],
}

struct Target {
    view: wgpu::TextureView,
    blit: wgpu::BindGroup,
    size: (u32, u32),
}

pub struct MenuPainter {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipelines: [wgpu::RenderPipeline; 3],
    /// Opaque page; premultiplied dialog over the race.
    blit: [wgpu::RenderPipeline; 2],
    over: bool,
    blit_layout: wgpu::BindGroupLayout,
    tex_layout: wgpu::BindGroupLayout,
    screen: wgpu::Buffer,
    screen_bind: wgpu::BindGroup,
    sampler: wgpu::Sampler,
    /// Slot 0 is white; slot i + 1 is `textures[i]` of the menu set.
    views: Vec<wgpu::TextureView>,
    binds: HashMap<(usize, usize), wgpu::BindGroup>,
    vbuf: Option<wgpu::Buffer>,
    target: Option<Target>,
    /// Batches and clear colour of the last list, kept to redraw the target while the blurred
    /// scene behind `Blend::Blur` quads changes.
    batches: Vec<Batch>,
    clear: [f32; 4],
    uses_blur: bool,
    /// BackBlur: the blurred scene (`SceneRenderer::backdrop_blur_view`), screen-aligned. `None`
    /// draws the `Bgs1` windows as plain alpha-blended textures.
    backdrop: Option<wgpu::TextureView>,
    /// The backdrop holds linear values ([`Self::set_backdrop_linear`]).
    backdrop_linear: bool,
    /// Bind groups of blur batches by texture slot (texture, sampler, BackBlur).
    blur_binds: HashMap<usize, wgpu::BindGroup>,
    /// The target must be drawn again before the next blit.
    dirty: std::cell::Cell<bool>,
    /// Drawn this frame (menu phase); otherwise `render` does nothing.
    pub visible: bool,
}

impl MenuPainter {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, surface_format: wgpu::TextureFormat) -> MenuPainter {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("menu quads"),
            source: wgpu::ShaderSource::Wgsl(QUAD_SHADER.into()),
        });
        let screen_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("menu screen"),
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
        let tex_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("menu texture"),
            entries: &[
                tex_entry(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                tex_entry(2),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("menu quads"),
            bind_group_layouts: &[Some(&screen_layout), Some(&tex_layout)],
            immediate_size: 0,
        });
        let attrs = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Float32x2];
        let pipeline = |blend: Blend| {
            let color = wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: if blend == Blend::Add { wgpu::BlendFactor::One } else { wgpu::BlendFactor::OneMinusSrcAlpha },
                operation: wgpu::BlendOperation::Add,
            };
            let alpha = wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("menu quads"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<Vertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &attrs,
                    })],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(if blend == Blend::Blur { "fs_blur" } else { "fs_main" }),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: TARGET_FORMAT,
                        blend: Some(wgpu::BlendState { color, alpha }),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, ..Default::default() },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let pipelines = [pipeline(Blend::Alpha), pipeline(Blend::Add), pipeline(Blend::Blur)];

        let blit_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("menu blit"),
            source: wgpu::ShaderSource::Wgsl(BLIT_SHADER.into()),
        });
        let blit_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("menu blit"),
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
        let blit_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("menu blit"),
            bind_group_layouts: &[Some(&blit_layout)],
            immediate_size: 0,
        });
        let srgb = surface_format != surface_format.remove_srgb_suffix();
        let premultiplied = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        };
        let blit_pipeline = |entry: &str, blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("menu blit"),
                layout: Some(&blit_pl),
                vertex: wgpu::VertexState {
                    module: &blit_shader,
                    entry_point: Some("vs_main"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &blit_shader,
                    entry_point: Some(entry),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: surface_format, blend, write_mask: wgpu::ColorWrites::ALL })],
                }),
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, ..Default::default() },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let blit = [
            blit_pipeline(if srgb { "fs_srgb" } else { "fs_plain" }, None),
            blit_pipeline(
                if srgb { "fs_srgb_over" } else { "fs_plain_over" },
                Some(wgpu::BlendState { color: premultiplied, alpha: premultiplied }),
            ),
        ];

        let screen = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("menu screen"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let screen_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("menu screen"),
            layout: &screen_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: screen.as_entire_binding() }],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let mut p = MenuPainter {
            device: device.clone(),
            queue: queue.clone(),
            pipelines,
            blit,
            over: false,
            blit_layout,
            tex_layout,
            screen,
            screen_bind,
            sampler,
            views: Vec::new(),
            binds: HashMap::new(),
            vbuf: None,
            target: None,
            batches: Vec::new(),
            clear: [0.0; 4],
            uses_blur: false,
            backdrop: None,
            backdrop_linear: false,
            blur_binds: HashMap::new(),
            dirty: std::cell::Cell::new(false),
            visible: false,
        };
        // Development aid until the renderer's blurred scene is wired: `TMF_MENU_BLUR_TEST=<png>`.
        if let Some(path) = std::env::var_os("TMF_MENU_BLUR_TEST")
            && let Ok(img) = image::open(&path)
        {
            let img = img.to_rgba8();
            let view = p.upload(&Rgba { width: img.width(), height: img.height(), pixels: img.into_raw() });
            p.set_backdrop(Some(&view));
        }
        let white = Rgba { width: 1, height: 1, pixels: vec![255; 4] };
        let v = p.upload(&white);
        p.views.push(v);
        p
    }

    fn upload(&self, img: &Rgba) -> wgpu::TextureView {
        let extent = wgpu::Extent3d { width: img.width.max(1), height: img.height.max(1), depth_or_array_layers: 1 };
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("menu texture"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        if img.pixels.len() as u64 >= u64::from(img.width) * u64::from(img.height) * 4 && img.width > 0 && img.height > 0 {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                &img.pixels,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * img.width), rows_per_image: Some(img.height) },
                extent,
            );
        }
        texture.create_view(&wgpu::TextureViewDescriptor::default())
    }

    fn ensure_target(&mut self, w: u32, h: u32) {
        if self.target.as_ref().is_some_and(|t| t.size == (w, h)) {
            return;
        }
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("menu target"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TARGET_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let blit = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("menu blit"),
            layout: &self.blit_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) }],
        });
        self.target = Some(Target { view, blit, size: (w, h) });
    }

    /// Draws `list` into the menu target. `textures` is the menu set's texture list; entries not
    /// uploaded yet are uploaded now (the list only grows).
    pub fn set_list(&mut self, list: &DrawList, textures: &[Rgba]) {
        let (w, h) = (list.width.max(1), list.height.max(1));
        for img in &textures[(self.views.len() - 1).min(textures.len())..] {
            let v = self.upload(img);
            self.views.push(v);
        }
        self.ensure_target(w, h);
        let slot = |t: Option<usize>, n: usize| t.map(|t| t + 1).filter(|t| *t < n).unwrap_or(0);
        let n = self.views.len();
        let full = [0.0, 0.0, w as f32, h as f32];
        let mut verts: Vec<Vertex> = Vec::with_capacity(list.quads.len() * 6);
        let mut batches: Vec<Batch> = Vec::new();
        self.uses_blur = list.quads.iter().any(|q| q.blend == Blend::Blur);
        for q in &list.quads {
            let key = (slot(q.texture, n), slot(q.mask, n));
            let c = q.clip.unwrap_or(full);
            let x0 = c[0].clamp(0.0, w as f32) as u32;
            let y0 = c[1].clamp(0.0, h as f32) as u32;
            let x1 = c[2].clamp(0.0, w as f32).ceil() as u32;
            let y1 = c[3].clamp(0.0, h as f32).ceil() as u32;
            let scissor = [x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0)];
            let start = verts.len() as u32;
            let [qx0, qy0, qx1, qy1] = q.rect;
            let [tl, tr, br, bl] = q.corner_uvs();
            let [m0, n0, m1, n1] = q.mask_uv;
            let (col, s) = (q.color, q.skew);
            let v = |x, y, uv: [f32; 2], m, nn| Vertex { pos: [x, y], uv, color: col, uv2: [m, nn] };
            verts.extend_from_slice(&[
                v(qx0 + s, qy0, tl, m0, n0),
                v(qx1 + s, qy0, tr, m1, n0),
                v(qx1, qy1, br, m1, n1),
                v(qx0 + s, qy0, tl, m0, n0),
                v(qx1, qy1, br, m1, n1),
                v(qx0, qy1, bl, m0, n1),
            ]);
            match batches.last_mut() {
                Some(b) if b.bind == key && b.blend == q.blend && b.scissor == scissor => b.verts.end = start + 6,
                _ => batches.push(Batch { verts: start..start + 6, blend: q.blend, bind: key, scissor }),
            }
            if !self.binds.contains_key(&key) {
                let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("menu texture"),
                    layout: &self.tex_layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&self.views[key.0]) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                        wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&self.views[key.1]) },
                    ],
                });
                self.binds.insert(key, bg);
            }
        }
        let bytes = (verts.len().max(1) * std::mem::size_of::<Vertex>()) as u64;
        if self.vbuf.as_ref().is_none_or(|b| b.size() < bytes) {
            self.vbuf = Some(self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("menu vertices"),
                size: bytes.next_power_of_two(),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        self.over = list.clear[3] < 1.0;
        self.clear = list.clear;
        self.batches = batches;
        self.refresh_blur_binds();
        let (Some(vbuf), Some(_)) = (&self.vbuf, &self.target) else { return };
        if !verts.is_empty() {
            self.queue.write_buffer(vbuf, 0, bytemuck::cast_slice(&verts));
        }
        self.queue.write_buffer(&self.screen, 0, bytemuck::cast_slice(&[w as f32, h as f32, f32::from(u8::from(self.backdrop_linear)), 0.0]));
        if self.live_blur() {
            // The blurred scene moves: `render` draws the target every frame.
            self.dirty.set(true);
            return;
        }
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("menu") });
        self.encode_target(&mut enc);
        self.queue.submit(Some(enc.finish()));
    }

    /// The blurred scene behind the windows (`None`: plain windows). Texture view of the renderer
    /// (`SceneRenderer::backdrop_blur_view`), covering the whole window, row 0 at the top.
    pub fn set_backdrop(&mut self, view: Option<&wgpu::TextureView>) {
        if self.backdrop.as_ref() == view {
            return;
        }
        self.backdrop = view.cloned();
        self.refresh_blur_binds();
        self.dirty.set(true);
    }

    /// Whether the backdrop is linear: the race's copy is (the colour space of an sRGB surface), the menu
    /// planet's is gamma-encoded.
    pub fn set_backdrop_linear(&mut self, linear: bool) {
        if self.backdrop_linear == linear {
            return;
        }
        self.backdrop_linear = linear;
        if let Some(t) = &self.target {
            let (w, h) = t.size;
            self.queue.write_buffer(&self.screen, 0, bytemuck::cast_slice(&[w as f32, h as f32, f32::from(u8::from(linear)), 0.0]));
        }
        self.dirty.set(true);
    }

    /// Blur batches read the scene: the target changes whenever the scene does.
    fn live_blur(&self) -> bool {
        self.backdrop.is_some() && self.uses_blur
    }

    fn refresh_blur_binds(&mut self) {
        self.blur_binds.clear();
        let Some(back) = &self.backdrop else { return };
        for b in self.batches.iter().filter(|b| b.blend == Blend::Blur) {
            let slot = b.bind.0;
            if self.blur_binds.contains_key(&slot) {
                continue;
            }
            let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("menu blur"),
                layout: &self.tex_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&self.views[slot]) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(back) },
                ],
            });
            self.blur_binds.insert(slot, bg);
        }
    }

    /// Draws the last list into the menu target.
    fn encode_target(&self, enc: &mut wgpu::CommandEncoder) {
        let (Some(vbuf), Some(target)) = (&self.vbuf, &self.target) else { return };
        let [r, g, b, a] = self.clear.map(f64::from);
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("menu"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &self.screen_bind, &[]);
        pass.set_vertex_buffer(0, vbuf.slice(..));
        for b in &self.batches {
            let [x, y, bw, bh] = b.scissor;
            if bw == 0 || bh == 0 {
                continue;
            }
            let blur = b.blend == Blend::Blur;
            if blur && self.backdrop.is_none() {
                continue;
            }
            pass.set_scissor_rect(x, y, bw, bh);
            pass.set_pipeline(&self.pipelines[match b.blend {
                Blend::Alpha => 0,
                Blend::Add => 1,
                Blend::Blur => 2,
            }]);
            let bind = if blur { &self.blur_binds[&b.bind.0] } else { &self.binds[&b.bind] };
            pass.set_bind_group(1, bind, &[]);
            pass.draw(b.verts.clone(), 0..1);
        }
    }

    /// Copies the menu onto `view` (same size as the last list). Called by `Gfx::encode` between
    /// the scene/clear pass and tmf-ui.
    pub fn render(&self, enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
        let Some(t) = self.target.as_ref().filter(|_| self.visible) else { return };
        if self.dirty.replace(false) || self.live_blur() {
            self.encode_target(enc);
        }
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("menu blit"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.blit[usize::from(self.over)]);
        pass.set_bind_group(0, &t.blit, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_menu::draw::Quad;

    /// Centre pixel of a `Bgs1` window (cell centre 58/57/58, alpha 129) over a backdrop of the plain colour `back`.
    fn window_over(back: Option<[u8; 4]>, format: wgpu::TextureFormat, linear: bool) -> [u8; 3] {
        let quad = Quad::new([0.0, 0.0, 64.0, 64.0], [0.0, 0.0, 1.0, 1.0], [1.0; 4], Some(0));
        let img = Rgba { width: 1, height: 1, pixels: vec![58, 57, 58, 129] };
        painted(back, format, linear, vec![Quad { blend: Blend::Blur, ..quad }, quad], &[img])
    }

    /// Middle pixel of `quads` (64x64) over a blurred scene of the colour `back`.
    fn painted(back: Option<[u8; 4]>, format: wgpu::TextureFormat, linear: bool, quads: Vec<Quad>, images: &[Rgba]) -> [u8; 3] {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let texture = |format, usage, side| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let mut painter = MenuPainter::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm);
        painter.visible = true;
        if let Some(c) = back {
            let tex = texture(format, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, 1);
            queue.write_texture(
                tex.as_image_copy(),
                &c,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4), rows_per_image: None },
                wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            );
            painter.set_backdrop(Some(&tex.create_view(&Default::default())));
        }
        painter.set_backdrop_linear(linear);
        let list = DrawList { width: 64, height: 64, clear: [0.0, 0.0, 0.0, 1.0], textures: Vec::new(), quads };
        painter.set_list(&list, images);
        let out = texture(wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC, 64);
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 256 * 64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        painter.render(&mut enc, &out.create_view(&Default::default()));
        enc.copy_texture_to_buffer(
            out.as_image_copy(),
            wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(256), rows_per_image: None } },
            wgpu::Extent3d { width: 64, height: 64, depth_or_array_layers: 1 },
        );
        queue.submit([enc.finish()]);
        buf.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let data = buf.slice(..).get_mapped_range().unwrap();
        let at = 256 * 32 + 4 * 32;
        [data[at], data[at + 1], data[at + 2]]
    }

    /// Windows blend gamma-encoded values: the planet's copy holds them, the race's copy is linear (an sRGB texture
    /// reads as linear values) and gives the same window once encoded.
    #[test]
    #[ignore = "needs a graphics adapter"]
    fn windows_look_the_same_over_a_linear_and_a_gamma_backdrop() {
        let (gamma, srgb) = (wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureFormat::Rgba8UnormSrgb);
        let near = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 1);
        let scene = [93, 106, 101, 255];
        // 58 * a + 93 * (1 - a) with a = 129 / 255, and so on.
        let want = [75, 81, 79];
        let planet = window_over(Some(scene), gamma, false);
        assert!(near(planet, want), "{planet:?}");
        let race = window_over(Some(scene), srgb, true);
        assert!(near(race, want), "{race:?}");
        // Without a backdrop (split screen) the switch changes nothing.
        assert_eq!(window_over(None, gamma, false), window_over(None, gamma, true));
    }

    /// The blue edge of a focused card over its picture: the picture shows through, not the blurred scene.
    #[test]
    #[ignore = "needs a graphics adapter"]
    fn a_soft_edge_tints_the_picture_under_it() {
        let img = |p: [u8; 4]| Rgba { width: 1, height: 1, pixels: p.to_vec() };
        let quad = |t: usize| Quad::new([0.0, 0.0, 64.0, 64.0], [0.0, 0.0, 1.0, 1.0], [1.0; 4], Some(t));
        let images = [img([20, 100, 250, 153]), img([200, 150, 50, 255])];
        let quads = vec![Quad { blend: Blend::Blur, ..quad(0) }, quad(1), quad(0)];
        let got = painted(Some([0, 0, 0, 255]), wgpu::TextureFormat::Rgba8Unorm, false, quads, &images);
        // 0.6 of the edge, 0.4 of the picture.
        assert!(got.iter().zip([92u8, 120, 170]).all(|(a, b)| a.abs_diff(b) <= 1), "{got:?}");
    }
}
