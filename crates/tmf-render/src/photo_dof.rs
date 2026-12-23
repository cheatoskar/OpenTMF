//! TMVS photo mode with the effects off (pipeline.cpp:3406-3466, plugin.cpp:985; MIT): only depth of field and sharpening
//! on the game's own image. TMVS's full-size way with 64 and 32 samples; the focus comes from `focus::FocusProbe`.

const RAW: wgpu::TextureUsages = wgpu::TextureUsages::RENDER_ATTACHMENT.union(wgpu::TextureUsages::TEXTURE_BINDING);
const HDR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
const STRIDE: u64 = 256;

/// What photo mode asks for while no pack runs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlainPhoto {
    /// TMVS `depthOfField`, 0 = off.
    pub dof: f32,
    /// TMVS `bokehSize`: the largest blur in pixels at 1080 lines.
    pub radius: f32,
    /// TMVS `sharpen`.
    pub sharpen: f32,
}

impl PlainPhoto {
    pub(crate) fn runs(&self) -> bool {
        self.dof > 0.0 || self.sharpen > 0.001
    }
}

struct Targets {
    size: (u32, u32),
    /// The game's image: the host chain writes `view`, the passes read `raw` (the same bytes).
    view: wgpu::TextureView,
    raw: wgpu::TextureView,
    depth_tex: wgpu::Texture,
    depth: wgpu::TextureView,
    blur: [wgpu::TextureView; 2],
    mixed: wgpu::TextureView,
}

pub(crate) struct PhotoDof {
    format: wgpu::TextureFormat,
    samples: u32,
    depth_bgl: wgpu::BindGroupLayout,
    depth_pipe: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    blur: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    out: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    params: wgpu::Buffer,
    targets: Option<Targets>,
}

impl PhotoDof {
    pub(crate) fn new(device: &crate::dev::Dev, format: wgpu::TextureFormat, samples: u32) -> PhotoDof {
        let texture = |binding, sample_type, multisampled| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture { sample_type, view_dimension: wgpu::TextureViewDimension::D2, multisampled },
            count: None,
        };
        let filtered = wgpu::TextureSampleType::Float { filterable: true };
        let depth_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tmf-render-photo-depth"),
            entries: &[texture(0, wgpu::TextureSampleType::Depth, samples > 1)],
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tmf-render-photo-dof"),
            entries: &[
                texture(0, filtered, false),
                texture(1, wgpu::TextureSampleType::Float { filterable: false }, false),
                texture(2, filtered, false),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(64),
                    },
                    count: None,
                },
            ],
        });
        let ty = if samples > 1 { "texture_depth_multisampled_2d" } else { "texture_depth_2d" };
        let depth_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tmf-render-photo-depth"),
            source: wgpu::ShaderSource::Wgsl(
                format!(
                    "@group(0) @binding(0) var depth: {ty};\n\
                     @vertex fn vs_full(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {{\n\
                         let xy = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));\n\
                         return vec4<f32>(xy * 2.0 - 1.0, 0.0, 1.0);\n\
                     }}\n\
                     @fragment fn fs_depth(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {{\n\
                         return vec4<f32>(textureLoad(depth, vec2<i32>(pos.xy), 0), 0.0, 0.0, 1.0);\n\
                     }}\n"
                )
                .into(),
            ),
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tmf-render-photo-dof"),
            source: wgpu::ShaderSource::Wgsl(include_str!("photo_dof.wgsl").into()),
        });
        let pipe = |module: &wgpu::ShaderModule, bgl: &wgpu::BindGroupLayout, entry: &str, format| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(entry),
                bind_group_layouts: &[Some(bgl)],
                immediate_size: 0,
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&layout),
                vertex: wgpu::VertexState { module, entry_point: Some("vs_full"), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState {
                    module,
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
        PhotoDof {
            format,
            samples,
            depth_pipe: pipe(&depth_mod, &depth_bgl, "fs_depth", DEPTH),
            blur: pipe(&module, &bgl, "fs_blur", HDR),
            composite: pipe(&module, &bgl, "fs_composite", HDR),
            out: pipe(&module, &bgl, "fs_out", format),
            depth_bgl,
            bgl,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("tmf-render-photo-dof"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            params: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("tmf-render-photo-dof"),
                size: 3 * STRIDE,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            targets: None,
        }
    }

    pub(crate) fn fits(&self, format: wgpu::TextureFormat, samples: u32) -> bool {
        (self.format, self.samples) == (format, samples)
    }

    /// Where the host chain draws the game's image.
    pub(crate) fn image(&mut self, device: &crate::dev::Dev, size: (u32, u32)) -> &wgpu::TextureView {
        if self.targets.as_ref().is_none_or(|t| t.size != size) {
            let raw = self.format.remove_srgb_suffix();
            let make = |label, format, usage, view_formats: &[wgpu::TextureFormat]| {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats,
                    texture_binding_view_dimension: None,
                })
            };
            let hdr = |label| make(label, HDR, RAW, &[]).create_view(&Default::default());
            let image = make("tmf-render-photo-image", self.format, RAW, &[raw]);
            let depth_tex = make("tmf-render-photo-depth", DEPTH, RAW | wgpu::TextureUsages::COPY_SRC, &[]);
            self.targets = Some(Targets {
                size,
                view: image.create_view(&Default::default()),
                raw: image.create_view(&wgpu::TextureViewDescriptor { format: Some(raw), ..Default::default() }),
                depth: depth_tex.create_view(&Default::default()),
                depth_tex,
                blur: [hdr("tmf-render-photo-blur"), hdr("tmf-render-photo-smooth")],
                mixed: hdr("tmf-render-photo-mixed"),
            });
        }
        &self.targets.as_ref().expect("made above").view
    }

    /// The frame's depth (R32F, reversed Z), for the focus.
    pub(crate) fn depth_texture(&self) -> Option<&wgpu::Texture> {
        self.targets.as_ref().map(|t| &t.depth_tex)
    }

    /// `lin`: linear depth = a / (d + b). `focus`: metres, `None` = not measured yet: no blur.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode(
        &mut self,
        device: &crate::dev::Dev,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        depth: &wgpu::TextureView,
        target: &wgpu::TextureView,
        v: PlainPhoto,
        focus: Option<f32>,
        lin: (f32, f32),
    ) {
        let Some(t) = &self.targets else { return };
        let (w, h) = (t.size.0 as f32, t.size.1 as f32);
        let block = |samples: f32, factor: f32| -> [f32; 16] {
            let srgb = f32::from(u8::from(self.format != self.format.remove_srgb_suffix()));
            let f = focus.unwrap_or(0.0);
            [w, h, 1.0 / w, 1.0 / h, lin.0, lin.1, f, v.dof, v.radius, v.sharpen, samples, factor, srgb, 0.0, 0.0, 0.0]
        };
        // pipeline.cpp:3430, 3435.
        for (k, b) in [block(64.0, 1.0), block(32.0, 0.3), block(0.0, 0.0)].iter().enumerate() {
            queue.write_buffer(&self.params, k as u64 * STRIDE, bytemuck::cast_slice(b));
        }
        let bind = |src: &wgpu::TextureView, second: &wgpu::TextureView, k: u64| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("tmf-render-photo-dof"),
                layout: &self.bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&t.depth) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(second) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &self.params,
                            offset: k * STRIDE,
                            size: wgpu::BufferSize::new(64),
                        }),
                    },
                ],
            })
        };
        let mut draw = |label: &str, pipe: &wgpu::RenderPipeline, group: wgpu::BindGroup, out: &wgpu::TextureView| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: out,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        };
        let from_depth = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tmf-render-photo-depth"),
            layout: &self.depth_bgl,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(depth) }],
        });
        draw("photo depth", &self.depth_pipe, from_depth, &t.depth);
        let mut current = &t.raw;
        if v.dof > 0.0 && focus.is_some() {
            draw("photo blur", &self.blur, bind(&t.raw, &t.raw, 0), &t.blur[0]);
            draw("photo smooth", &self.blur, bind(&t.blur[0], &t.raw, 1), &t.blur[1]);
            draw("photo composite", &self.composite, bind(&t.raw, &t.blur[1], 2), &t.mixed);
            current = &t.mixed;
        }
        draw("photo out", &self.out, bind(current, &t.raw, 2), target);
    }
}
