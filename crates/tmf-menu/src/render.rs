//! Offscreen renderer for menu draw lists: textured, tinted quads in pixel coordinates.
//!
//! Blending happens on gamma-encoded values (`Rgba8Unorm` target), as the original D3D9 menus did.

use std::path::Path;

use bytemuck::{Pod, Zeroable};

pub use crate::draw::{Blend, DrawList, Quad, Rgba};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Vertex {
    pos: [f32; 2],
    uv: [f32; 2],
    color: [f32; 4],
    uv2: [f32; 2],
}

const SHADER: &str = r#"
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
"#;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub adapter: String,
}

pub fn offscreen_gpu() -> Result<Gpu, String> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::PRIMARY,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        force_fallback_adapter: false,
        compatible_surface: None,
        apply_limit_buckets: false,
    }))
    .map_err(|e| format!("no GPU adapter: {e}"))?;
    let info = adapter.get_info();
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("tmf-menu"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::default(),
        ..Default::default()
    }))
    .map_err(|e| format!("GPU device: {e}"))?;
    Ok(Gpu { device, queue, adapter: format!("{} ({:?})", info.name, info.backend) })
}

/// Renders `list` and returns the RGBA8 pixels.
pub fn render(gpu: &Gpu, list: &DrawList) -> Result<Rgba, String> {
    let (w, h) = (list.width, list.height);
    let device = &gpu.device;
    let queue = &gpu.queue;
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("tmf-menu"),
        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
    });
    let screen_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("tmf-menu screen"),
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
        label: Some("tmf-menu texture"),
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
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
        ],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("tmf-menu"),
        bind_group_layouts: &[Some(&screen_layout), Some(&tex_layout)],
        immediate_size: 0,
    });
    let attrs = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Float32x2];
    let pipeline = |blend: Blend| {
        let color = match blend {
            Blend::Alpha | Blend::Blur => wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            Blend::Add => wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        };
        let alpha = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        };
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("tmf-menu"),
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
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: FORMAT,
                    blend: Some(wgpu::BlendState { color, alpha }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        })
    };
    let pipelines = [pipeline(Blend::Alpha), pipeline(Blend::Add)];

    let screen = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("tmf-menu screen"),
        size: 16,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&screen, 0, bytemuck::cast_slice(&[w as f32, h as f32, 0.0, 0.0]));
    let screen_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("tmf-menu screen"),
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
    let white = Rgba { width: 1, height: 1, pixels: vec![255; 4] };
    let views: Vec<wgpu::TextureView> = std::iter::once(&white)
        .chain(list.textures.iter())
        .map(|img| {
            let extent = wgpu::Extent3d { width: img.width, height: img.height, depth_or_array_layers: 1 };
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("tmf-menu texture"),
                size: extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &img.pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * img.width),
                    rows_per_image: Some(img.height),
                },
                extent,
            );
            texture.create_view(&wgpu::TextureViewDescriptor::default())
        })
        .collect();
    let slot = |t: Option<usize>| t.map(|t| t + 1).filter(|t| *t < views.len()).unwrap_or(0);
    let mut binds: std::collections::HashMap<(usize, usize), wgpu::BindGroup> = std::collections::HashMap::new();
    for q in &list.quads {
        let key = (slot(q.texture), slot(q.mask));
        binds.entry(key).or_insert_with(|| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("tmf-menu texture"),
                layout: &tex_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&views[key.0]) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&views[key.1]) },
                ],
            })
        });
    }

    let mut verts: Vec<Vertex> = Vec::with_capacity(list.quads.len() * 6);
    for q in &list.quads {
        let [x0, y0, x1, y1] = q.rect;
        let [tl, tr, br, bl] = q.corner_uvs();
        let [m0, n0, m1, n1] = q.mask_uv;
        let c = q.color;
        let s = q.skew;
        let v = |x, y, uv: [f32; 2], m, n| Vertex { pos: [x, y], uv, color: c, uv2: [m, n] };
        verts.extend_from_slice(&[
            v(x0 + s, y0, tl, m0, n0),
            v(x1 + s, y0, tr, m1, n0),
            v(x1, y1, br, m1, n1),
            v(x0 + s, y0, tl, m0, n0),
            v(x1, y1, br, m1, n1),
            v(x0, y1, bl, m0, n1),
        ]);
    }
    let vbuf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("tmf-menu vertices"),
        size: (verts.len().max(1) * std::mem::size_of::<Vertex>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&vbuf, 0, bytemuck::cast_slice(&verts));

    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("tmf-menu target"),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("tmf-menu") });
    {
        let [r, g, b, a] = list.clear.map(f64::from);
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("tmf-menu"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &screen_bind, &[]);
        pass.set_vertex_buffer(0, vbuf.slice(..));
        let full = [0.0, 0.0, w as f32, h as f32];
        let mut i = 0;
        while i < list.quads.len() {
            let q = &list.quads[i];
            let mut j = i + 1;
            while j < list.quads.len()
                && list.quads[j].texture == q.texture
                && list.quads[j].mask == q.mask
                && list.quads[j].blend == q.blend
                && list.quads[j].clip == q.clip
            {
                j += 1;
            }
            let c = q.clip.unwrap_or(full);
            let x0 = c[0].clamp(0.0, w as f32) as u32;
            let y0 = c[1].clamp(0.0, h as f32) as u32;
            let x1 = c[2].clamp(0.0, w as f32).ceil() as u32;
            let y1 = c[3].clamp(0.0, h as f32).ceil() as u32;
            if x1 > x0 && y1 > y0 && q.blend != Blend::Blur {
                pass.set_scissor_rect(x0, y0, x1 - x0, y1 - y0);
                pass.set_pipeline(&pipelines[usize::from(q.blend == Blend::Add)]);
                pass.set_bind_group(1, &binds[&(slot(q.texture), slot(q.mask))], &[]);
                pass.draw((i * 6) as u32..(j * 6) as u32, 0..1);
            }
            i = j;
        }
    }
    let padded = (w * 4).div_ceil(256) * 256;
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("tmf-menu readback"),
        size: u64::from(padded) * u64::from(h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &target,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: Some(h) },
        },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
    queue.submit(Some(enc.finish()));
    let (tx, rx) = std::sync::mpsc::channel();
    buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| format!("poll: {e}"))?;
    rx.recv().map_err(|e| e.to_string())?.map_err(|e| format!("map: {e}"))?;
    let data = buf.slice(..).get_mapped_range().map_err(|e| format!("map range: {e:?}"))?;
    let mut pixels = Vec::with_capacity((w * h * 4) as usize);
    for row in 0..h as usize {
        pixels.extend_from_slice(&data[row * padded as usize..][..(w * 4) as usize]);
    }
    drop(data);
    buf.unmap();
    Ok(Rgba { width: w, height: h, pixels })
}

pub fn save_png(img: &Rgba, path: &Path) -> Result<(), String> {
    if let Some(dir) = path.parent()
        && !dir.as_os_str().is_empty()
    {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), img.width, img.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(&img.pixels).map_err(|e| e.to_string())
}
