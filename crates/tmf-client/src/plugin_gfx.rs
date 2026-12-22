//! Draws the plugin host's Dear ImGui frame (docs/PLUGIN-API.md 5.2) on top of everything else: `ImDrawVert` (20 bytes),
//! `u16` indices, straight alpha. ImGui's colours and textures are sRGB-encoded and blend as they are, like Horizon's
//! and TMVS' (D3D9 without D3DRS_SRGBWRITEENABLE). The target is therefore a view without the sRGB conversion:
//! `Gfx::raw_view` of the window or [`crate::plugin_view::PluginView`]'s own.
//! Created only when the plugin host is active.

use std::collections::HashMap;

const SHADER: &str = r#"
struct Locals { size: vec2<f32>, pad: vec2<f32> };
@group(0) @binding(0) var<uniform> locals: Locals;
@group(1) @binding(0) var t: texture_2d<f32>;
@group(1) @binding(1) var s: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
};

@vertex
fn vs_main(@location(0) p: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) c: vec4<f32>) -> VsOut {
    var o: VsOut;
    o.pos = vec4<f32>(2.0 * p.x / locals.size.x - 1.0, 1.0 - 2.0 * p.y / locals.size.y, 0.0, 1.0);
    o.uv = uv;
    o.color = c;
    return o;
}

@fragment
fn fs_main(i: VsOut) -> @location(0) vec4<f32> {
    return i.color * textureSample(t, s, i.uv);
}
"#;

struct Draw {
    scissor: [u32; 4],
    texture: u64,
    first_index: u32,
    count: u32,
    base_vertex: i32,
}

pub struct ImGuiPainter {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    locals: wgpu::Buffer,
    locals_bind: wgpu::BindGroup,
    tex_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    textures: HashMap<u64, wgpu::BindGroup>,
    vbuf: wgpu::Buffer,
    ibuf: wgpu::Buffer,
    draws: Vec<Draw>,
    vtx: Vec<u8>,
    idx: Vec<u16>,
}

fn buffer(device: &wgpu::Device, label: &str, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage: usage | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false })
}

impl ImGuiPainter {
    /// `format`: the window's; the painter draws into views of it without the sRGB suffix.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> ImGuiPainter {
        let format = format.remove_srgb_suffix();
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("plugin imgui"), source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
        let locals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("plugin imgui locals"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            }],
        });
        let tex_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("plugin imgui texture"),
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
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("plugin imgui"),
            bind_group_layouts: &[Some(&locals_layout), Some(&tex_layout)],
            immediate_size: 0,
        });
        let attrs = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Unorm8x4];
        let blend = wgpu::BlendState {
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add },
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("plugin imgui"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(wgpu::VertexBufferLayout { array_stride: 20, step_mode: wgpu::VertexStepMode::Vertex, attributes: &attrs })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend: Some(blend), write_mask: wgpu::ColorWrites::ALL })],
            }),
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, ..Default::default() },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let locals = buffer(device, "plugin imgui locals", 16, wgpu::BufferUsages::UNIFORM);
        let locals_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("plugin imgui locals"),
            layout: &locals_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: locals.as_entire_binding() }],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        ImGuiPainter {
            device: device.clone(),
            queue: queue.clone(),
            pipeline,
            locals,
            locals_bind,
            tex_layout,
            sampler,
            textures: HashMap::new(),
            vbuf: buffer(device, "plugin imgui vertices", 64 * 1024, wgpu::BufferUsages::VERTEX),
            ibuf: buffer(device, "plugin imgui indices", 32 * 1024, wgpu::BufferUsages::INDEX),
            draws: Vec::new(),
            vtx: Vec::new(),
            idx: Vec::new(),
        }
    }

    fn set_texture(&mut self, id: u64, w: u32, h: u32, rgba: &[u8]) {
        let extent = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("plugin imgui texture"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            rgba,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * w), rows_per_image: Some(h) },
            extent,
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.set_view(id, &view);
    }

    /// A texture the client renders itself (values sRGB-encoded, like the uploaded ones).
    pub fn set_view(&mut self, id: u64, view: &wgpu::TextureView) {
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("plugin imgui texture"),
            layout: &self.tex_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        self.textures.insert(id, bind);
    }

    /// The drawn frame shows the blurred copy ([`tmf_plugins::gfx::MENU_BLUR_TEXTURE`]).
    pub fn wants_blur(&self) -> bool {
        self.draws.iter().any(|d| d.texture == tmf_plugins::gfx::MENU_BLUR_TEXTURE)
    }

    /// Takes the host's texture changes and the last frame's draw lists. `drawn = false` clears the draws.
    pub fn prepare(&mut self, drawn: bool, target: (u32, u32)) {
        for op in tmf_plugins::take_texture_ops() {
            match op {
                tmf_plugins::TextureOp::Upload { id, width, height, rgba } => self.set_texture(id, width, height, &rgba),
                tmf_plugins::TextureOp::Release(id) => {
                    self.textures.remove(&id);
                }
            }
        }
        self.draws.clear();
        if !drawn {
            return;
        }
        self.vtx.clear();
        self.idx.clear();
        let (tw, th) = (target.0.max(1), target.1.max(1));
        let (vtx, idx, draws) = (&mut self.vtx, &mut self.idx, &mut self.draws);
        tmf_plugins::for_each_draw_list(|v, i, cmds| {
            let vbase = (vtx.len() / 20) as i32;
            let ibase = idx.len() as u32;
            vtx.extend_from_slice(v);
            idx.extend_from_slice(i);
            for c in cmds.iter().filter(|c| c.elem_count > 0) {
                let x0 = c.clip[0].max(0.0).min(tw as f32) as u32;
                let y0 = c.clip[1].max(0.0).min(th as f32) as u32;
                let x1 = (c.clip[2].max(0.0).min(tw as f32) as u32).max(x0);
                let y1 = (c.clip[3].max(0.0).min(th as f32) as u32).max(y0);
                if x1 == x0 || y1 == y0 {
                    continue;
                }
                draws.push(Draw {
                    scissor: [x0, y0, x1 - x0, y1 - y0],
                    texture: c.texture,
                    first_index: ibase + c.idx_offset,
                    count: c.elem_count,
                    base_vertex: vbase + c.vtx_offset as i32,
                });
            }
        });
        if self.draws.is_empty() {
            return;
        }
        self.upload((tw, th));
    }

    /// Something to draw in this frame.
    pub fn draws(&self) -> bool {
        !self.draws.is_empty()
    }

    fn upload(&mut self, (tw, th): (u32, u32)) {
        if self.idx.len() % 2 == 1 {
            self.idx.push(0);
        }
        let vbytes = self.vtx.len() as u64;
        let ibytes = (self.idx.len() * 2) as u64;
        if vbytes > self.vbuf.size() {
            self.vbuf = buffer(&self.device, "plugin imgui vertices", vbytes.next_power_of_two(), wgpu::BufferUsages::VERTEX);
        }
        if ibytes > self.ibuf.size() {
            self.ibuf = buffer(&self.device, "plugin imgui indices", ibytes.next_power_of_two(), wgpu::BufferUsages::INDEX);
        }
        self.queue.write_buffer(&self.vbuf, 0, &self.vtx);
        self.queue.write_buffer(&self.ibuf, 0, bytemuck::cast_slice(&self.idx));
        let locals: [f32; 4] = [tw as f32, th as f32, 0.0, 0.0];
        self.queue.write_buffer(&self.locals, 0, bytemuck::cast_slice(&locals));
    }

    /// `view` without sRGB conversion, see [`Self::new`].
    pub fn render(&self, enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
        if self.draws.is_empty() {
            return;
        }
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("plugin imgui"),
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
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.locals_bind, &[]);
        pass.set_vertex_buffer(0, self.vbuf.slice(..));
        pass.set_index_buffer(self.ibuf.slice(..), wgpu::IndexFormat::Uint16);
        for d in &self.draws {
            let Some(t) = self.textures.get(&d.texture) else { continue };
            pass.set_scissor_rect(d.scissor[0], d.scissor[1], d.scissor[2], d.scissor[3]);
            pass.set_bind_group(1, t, &[]);
            pass.draw_indexed(d.first_index..d.first_index + d.count, d.base_vertex, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin_view::PluginView;

    const W: u32 = 256;
    const ALPHAS: [u8; 7] = [0, 1, 102, 158, 247, 254, 255]; // 158 = the menu tint's 62 %, 247 = 97 %

    /// One row of quads over a ground with every byte value: plain colours in all alphas, then an opaque picture.
    fn paint(p: &mut ImGuiPainter) {
        let mut quad = |y: f32, tex: u64, uv: [f32; 2], c: [u8; 4]| {
            let base = (p.vtx.len() / 20) as i32;
            for (x, dy) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0f32)] {
                for f in [x * W as f32, y + dy, uv[0] * x, uv[1] * dy] {
                    p.vtx.extend_from_slice(&f.to_le_bytes());
                }
                p.vtx.extend_from_slice(&c);
            }
            let first_index = p.idx.len() as u32;
            p.idx.extend([0, 1, 2, 0, 2, 3]);
            p.draws.push(Draw { scissor: [0, 0, W, ALPHAS.len() as u32 + 1], texture: tex, first_index, count: 6, base_vertex: base });
        };
        for (i, a) in ALPHAS.into_iter().enumerate() {
            quad(i as f32, 1, [0.0, 0.0], [6, 120, 230, a]);
        }
        quad(ALPHAS.len() as f32, 2, [1.0, 1.0], [255; 4]);
        p.upload((W, ALPHAS.len() as u32 + 1));
    }

    /// D3D9's SRCALPHA / INVSRCALPHA on UNORM values without sRGB writes, as Horizon and TMVS draw.
    #[test]
    #[ignore = "needs a GPU"]
    fn blends_encoded_values_like_horizon() {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let size = wgpu::Extent3d { width: W, height: ALPHAS.len() as u32 + 1, depth_or_array_layers: 1 };
        let ground: Vec<u8> = (0..size.height).flat_map(|_| 0..W).flat_map(|x| [x as u8, 255 - x as u8, (x * 7 % 256) as u8, 255]).collect();
        let picture: Vec<u8> = (0..W).flat_map(|x| [(x * 3 % 256) as u8, x as u8, (x * 31 % 256) as u8, 255]).collect();
        use wgpu::TextureFormat::{Bgra8Unorm, Bgra8UnormSrgb, Rgba8Unorm, Rgba8UnormSrgb};
        for (format, through_own_target) in [Rgba8UnormSrgb, Bgra8UnormSrgb, Rgba8Unorm, Bgra8Unorm].into_iter().flat_map(|f| [(f, false), (f, true)]) {
            let bgra = matches!(format, Bgra8Unorm | Bgra8UnormSrgb);
            let plain = format.remove_srgb_suffix();
            let window = device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
                view_formats: if through_own_target { &[] } else { std::slice::from_ref(&plain) },
                texture_binding_view_dimension: None,
            });
            let mut pv = PluginView::new(&device, &queue, format);
            let target = if through_own_target { pv.begin((size.width, size.height)).0 } else { window.clone() };
            let mut bytes = ground.clone();
            if bgra {
                bytes.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
            }
            let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(W * 4), rows_per_image: None };
            queue.write_texture(target.as_image_copy(), &bytes, layout, size);
            let mut painter = ImGuiPainter::new(&device, &queue, format);
            painter.set_texture(1, 1, 1, &[255; 4]);
            painter.set_texture(2, W, 1, &picture);
            paint(&mut painter);
            let mut enc = device.create_command_encoder(&Default::default());
            if through_own_target {
                painter.render(&mut enc, pv.paint().unwrap());
                pv.to_window(&mut enc, &window.create_view(&Default::default()));
            } else {
                painter.render(&mut enc, &window.create_view(&wgpu::TextureViewDescriptor { format: Some(plain), ..Default::default() }));
            }
            let got = tmf_render::read_back(&device, &queue, enc, &window, format).unwrap();
            let row = (W * 4) as usize;
            for (y, a) in ALPHAS.into_iter().enumerate() {
                for (i, (g, d)) in got[y * row..][..row].iter().zip(&ground).enumerate().filter(|(i, _)| i % 4 != 3) {
                    let s = f32::from([6u8, 120, 230][i % 4]);
                    let k = f32::from(a) / 255.0;
                    let want = s * k + f32::from(*d) * (1.0 - k);
                    let allowed = if a == 0 || a == 255 { 0.0 } else { 1.0 };
                    assert!((f32::from(*g) - want).abs() <= allowed, "{format:?} own {through_own_target} alpha {a} byte {i}: {g}, Horizon {want}");
                }
            }
            assert!(got[ALPHAS.len() * row..][..row] == picture[..], "{format:?} own {through_own_target}: pictures stay byte for byte");
        }
    }
}
