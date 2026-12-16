//! Minimal wgpu 31 painter for egui meshes (replaces `egui-wgpu`, which is still tied to wgpu 30).
//!
//! One mesh = one `draw_indexed` with scissor; all meshes of a frame share one vertex and
//! one index buffer (grown on demand, never recreated per frame).

use std::collections::HashMap;

use egui::epaint::{ClippedPrimitive, ImageData, ImageDelta, Primitive, Vertex};
use egui::{TextureId, TexturesDelta};

const INITIAL_VERTS: u64 = 16 * 1024;
const INITIAL_INDICES: u64 = 48 * 1024;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Locals {
    screen_size: [f32; 2],
    pad: [f32; 2],
}

struct GpuTexture {
    texture: wgpu::Texture,
    bind: wgpu::BindGroup,
}

struct Draw {
    scissor: [u32; 4],
    texture: TextureId,
    first_index: u32,
    index_count: u32,
    base_vertex: i32,
}

pub struct Painter {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    locals: wgpu::Buffer,
    locals_bind: wgpu::BindGroup,
    tex_layout: wgpu::BindGroupLayout,
    samplers: [wgpu::Sampler; 2], // [linear, nearest]
    textures: HashMap<TextureId, GpuTexture>,
    vbuf: wgpu::Buffer,
    vcap: u64,
    ibuf: wgpu::Buffer,
    icap: u64,
    draws: Vec<Draw>,
    /// Size in points, for the uniform.
    screen_points: [f32; 2],
    target_px: [u32; 2],
}

fn make_vbuf(device: &wgpu::Device, verts: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("tmf-ui vertices"),
        size: verts * std::mem::size_of::<Vertex>() as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn make_ibuf(device: &wgpu::Device, indices: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("tmf-ui indices"),
        size: indices * 4,
        usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl Painter {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Painter {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tmf-ui shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("ui.wgsl").into()),
        });
        let locals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tmf-ui locals"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let tex_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tmf-ui texture"),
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
            label: Some("tmf-ui layout"),
            bind_group_layouts: &[Some(&locals_layout), Some(&tex_layout)],
            immediate_size: 0,
        });
        let attrs = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Unorm8x4];
        let fs = if format != format.remove_srgb_suffix() { "fs_srgb_target" } else { "fs_gamma_target" };
        let blend = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::OneMinusDstAlpha,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("tmf-ui pipeline"),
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
                entry_point: Some(fs),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(blend),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, ..Default::default() },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let locals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tmf-ui locals"),
            size: std::mem::size_of::<Locals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let locals_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tmf-ui locals"),
            layout: &locals_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: locals.as_entire_binding() }],
        });
        let sampler = |f: wgpu::FilterMode| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                mag_filter: f,
                min_filter: f,
                ..Default::default()
            })
        };
        Painter {
            device: device.clone(),
            queue: queue.clone(),
            pipeline,
            locals,
            locals_bind,
            tex_layout,
            samplers: [sampler(wgpu::FilterMode::Linear), sampler(wgpu::FilterMode::Nearest)],
            textures: HashMap::new(),
            vbuf: make_vbuf(device, INITIAL_VERTS),
            vcap: INITIAL_VERTS,
            ibuf: make_ibuf(device, INITIAL_INDICES),
            icap: INITIAL_INDICES,
            draws: Vec::new(),
            screen_points: [1.0, 1.0],
            target_px: [1, 1],
        }
    }

    pub fn apply_textures(&mut self, delta: &TexturesDelta) {
        for (id, deltas) in &delta.set {
            for d in deltas {
                self.set_texture(*id, d);
            }
        }
        for id in &delta.free {
            self.textures.remove(id);
        }
    }

    fn set_texture(&mut self, id: TextureId, d: &ImageDelta) {
        let ImageData::Color(img) = &d.image;
        let (w, h) = (img.width() as u32, img.height() as u32);
        let extent = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
        let origin = match d.pos {
            Some(p) if self.textures.contains_key(&id) => wgpu::Origin3d { x: p[0] as u32, y: p[1] as u32, z: 0 },
            _ => {
                let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("tmf-ui texture"),
                    size: extent,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                });
                let nearest = d.options.magnification == egui::TextureFilter::Nearest;
                let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
                let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("tmf-ui texture"),
                    layout: &self.tex_layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&self.samplers[usize::from(nearest)]),
                        },
                    ],
                });
                self.textures.insert(id, GpuTexture { texture, bind });
                wgpu::Origin3d::ZERO
            }
        };
        let tex = &self.textures[&id];
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex.texture,
                mip_level: 0,
                origin,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(img.pixels()),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * w), rows_per_image: Some(h) },
            extent,
        );
    }

    /// Uploads all meshes and remembers the draw calls. Then `render`.
    pub fn prepare(&mut self, jobs: &[ClippedPrimitive], target_px: [u32; 2], pixels_per_point: f32) {
        self.target_px = target_px;
        self.screen_points = [target_px[0] as f32 / pixels_per_point, target_px[1] as f32 / pixels_per_point];
        self.queue.write_buffer(
            &self.locals,
            0,
            bytemuck::bytes_of(&Locals { screen_size: self.screen_points, pad: [0.0; 2] }),
        );
        self.draws.clear();

        let (mut nv, mut ni) = (0u64, 0u64);
        for j in jobs {
            if let Primitive::Mesh(m) = &j.primitive {
                nv += m.vertices.len() as u64;
                ni += m.indices.len() as u64;
            }
        }
        if nv > self.vcap {
            self.vcap = nv.next_power_of_two();
            self.vbuf = make_vbuf(&self.device, self.vcap);
        }
        if ni > self.icap {
            self.icap = ni.next_power_of_two();
            self.ibuf = make_ibuf(&self.device, self.icap);
        }

        let (mut vo, mut io) = (0u64, 0u64);
        for j in jobs {
            let Primitive::Mesh(m) = &j.primitive else { continue };
            if m.indices.is_empty() {
                continue;
            }
            let scissor = scissor(&j.clip_rect, pixels_per_point, target_px);
            if scissor[2] == 0 || scissor[3] == 0 {
                continue;
            }
            self.queue.write_buffer(
                &self.vbuf,
                vo * std::mem::size_of::<Vertex>() as u64,
                bytemuck::cast_slice(&m.vertices),
            );
            self.queue.write_buffer(&self.ibuf, io * 4, bytemuck::cast_slice(&m.indices));
            self.draws.push(Draw {
                scissor,
                texture: m.texture_id,
                first_index: io as u32,
                index_count: m.indices.len() as u32,
                base_vertex: vo as i32,
            });
            vo += m.vertices.len() as u64;
            io += m.indices.len() as u64;
        }
    }

    pub fn render(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.draws.is_empty() {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.locals_bind, &[]);
        pass.set_vertex_buffer(0, self.vbuf.slice(..));
        pass.set_index_buffer(self.ibuf.slice(..), wgpu::IndexFormat::Uint32);
        for d in &self.draws {
            let Some(t) = self.textures.get(&d.texture) else { continue };
            pass.set_scissor_rect(d.scissor[0], d.scissor[1], d.scissor[2], d.scissor[3]);
            pass.set_bind_group(1, &t.bind, &[]);
            pass.draw_indexed(d.first_index..d.first_index + d.index_count, d.base_vertex, 0..1);
        }
    }

    pub fn draw_count(&self) -> usize {
        self.draws.len()
    }
}

fn scissor(clip: &egui::Rect, ppp: f32, target: [u32; 2]) -> [u32; 4] {
    let min_x = ((clip.min.x * ppp).round().max(0.0) as u32).min(target[0]);
    let min_y = ((clip.min.y * ppp).round().max(0.0) as u32).min(target[1]);
    let max_x = ((clip.max.x * ppp).round().max(0.0) as u32).clamp(min_x, target[0]);
    let max_y = ((clip.max.y * ppp).round().max(0.0) as u32).clamp(min_y, target[1]);
    [min_x, min_y, max_x - min_x, max_y - min_y]
}
