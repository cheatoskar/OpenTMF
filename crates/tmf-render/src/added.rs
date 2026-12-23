//! The light the scene's additive draws add (lamp halos, flares, glows), drawn a second time into a float target of
//! its own for the TMVS chain (TMVS `Inputs::added`, pipeline.h:21-24). Only while the chain runs with `GameHdr`.

pub(crate) const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

pub(crate) struct AddedLight {
    size: (u32, u32),
    samples: u32,
    /// The farthest sample of the main depth, the depth test of the second draw: against a single sample, light just in
    /// front of a slanted surface (the roof lamps far away) failed the test and flickered.
    depth: wgpu::TextureView,
    pub color: wgpu::TextureView,
    bgl: wgpu::BindGroupLayout,
    pipe: wgpu::RenderPipeline,
}

impl AddedLight {
    pub(crate) fn new(device: &crate::dev::Dev, size: (u32, u32), samples: u32) -> Self {
        let ty = if samples > 1 { "texture_depth_multisampled_2d" } else { "texture_depth_2d" };
        let count = samples.max(1);
        let src = format!(
            "@group(0) @binding(0) var depth: {ty};\n\
             @vertex fn vs_full(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {{\n\
                 let xy = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));\n\
                 return vec4<f32>(xy * 2.0 - 1.0, 0.0, 1.0);\n\
             }}\n\
             @fragment fn fs_depth(@builtin(position) pos: vec4<f32>) -> @builtin(frag_depth) f32 {{\n\
                 var d = 1.0;\n\
                 for (var k = 0; k < {count}; k++) {{ d = min(d, textureLoad(depth, vec2<i32>(pos.xy), k)); }}\n\
                 return d;\n\
             }}\n"
        );
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("tmf-render-added-depth"), source: wgpu::ShaderSource::Wgsl(src.into()) });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tmf-render-added-depth"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: samples > 1,
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tmf-render-added-depth"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("tmf-render-added-depth"),
            layout: Some(&layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_full"), compilation_options: Default::default(), buffers: &[] },
            fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs_depth"), compilation_options: Default::default(), targets: &[] }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: crate::DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let tex = |label, format| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width: size.0.max(1), height: size.1.max(1), depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&Default::default())
        };
        AddedLight {
            size,
            samples,
            depth: tex("tmf-render-added-depth", crate::DEPTH_FORMAT),
            color: tex("tmf-render-added", FORMAT),
            bgl,
            pipe,
        }
    }

    pub(crate) fn fits(&self, size: (u32, u32), samples: u32) -> bool {
        self.size == size && self.samples == samples
    }

    /// Copies the main depth and opens the pass that draws the added light (cleared to black).
    pub(crate) fn begin<'e>(&'e self, device: &crate::dev::Dev, encoder: &'e mut wgpu::CommandEncoder, main_depth: &wgpu::TextureView) -> wgpu::RenderPass<'e> {
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tmf-render-added-depth"),
            layout: &self.bgl,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(main_depth) }],
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("tmf-render-added-depth"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipe);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
        }
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("tmf-render-added"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.color,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Discard }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        })
    }
}
