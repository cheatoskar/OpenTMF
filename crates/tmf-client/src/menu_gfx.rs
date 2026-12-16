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

// BackgroundLayerBlur (Bgs1): `mask` is the blurred scene (BackBlur) read at the screen position.
// The original copies it into the window shape with an alpha test (rgb = BackBlur * colour, a =
// control alpha), then blends the control over it. A pixel that passes the test becomes opaque
// (draft: the reference is not in the data; 0.5 lets the window cells pass, centre alpha 129/255,
// and keeps the soft inner glow of focus cells such as BgsChallengeMedals cell 6 and the Bgs1 button halos
// from turning into opaque rectangles over the card picture).
@fragment
fn fs_blur(i: VsOut) -> @location(0) vec4<f32> {
    let t = textureSample(tex, samp, i.uv) * i.color;
    if t.a >= 0.5 {
        let back = textureSample(mask, samp, i.pos.xy / screen.xy).rgb * i.color.rgb;
        return vec4<f32>(t.rgb * t.a + back * (1.0 - t.a), 1.0);
    }
    return t;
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
        self.queue.write_buffer(&self.screen, 0, bytemuck::cast_slice(&[w as f32, h as f32, 0.0, 0.0]));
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
            pass.set_scissor_rect(x, y, bw, bh);
            let blur = b.blend == Blend::Blur && self.backdrop.is_some();
            pass.set_pipeline(&self.pipelines[match b.blend {
                Blend::Add => 1,
                Blend::Blur if blur => 2,
                _ => 0,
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
