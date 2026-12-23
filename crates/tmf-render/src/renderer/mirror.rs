//! Mip chain of the water's mirror image. The game's `SeaRenderReflection` is a render target with an automatic mip
//! chain, read with `tex2Dbias` (`SeaTransPC3.PHlsl`): where the ripples scatter the reflected ray from pixel to pixel,
//! the read falls on a softer level.

pub(super) struct MirrorMips {
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    format: wgpu::TextureFormat,
}

const HALVE: &str = "
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
struct V { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> }
@vertex fn vs(@builtin(vertex_index) i: u32) -> V {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return V(vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0), uv);
}
@fragment fn fs(v: V) -> @location(0) vec4<f32> { return textureSampleLevel(src, samp, v.uv, 0.0); }
";

/// Each level is a render pass of its own, dear on tiled phone GPUs; the last ones are read only by the farthest pixels.
const MOST: u32 = if cfg!(any(target_os = "android", target_os = "ios")) { 5 } else { u32::MAX };

pub(super) fn levels((w, h): (u32, u32)) -> u32 {
    (32 - w.max(h).max(1).leading_zeros()).min(MOST)
}

/// Level of a mirror image of this size whose texels are as large as those of the game's square one.
pub(super) fn game_level((w, h): (u32, u32), side: u32) -> f32 {
    (0.5 * (w as f32 * h as f32 / (side * side) as f32).log2()).max(0.0)
}

/// One view per level, the finest first.
pub(super) fn level_views(t: &wgpu::Texture) -> Vec<wgpu::TextureView> {
    let one = |l| t.create_view(&wgpu::TextureViewDescriptor { base_mip_level: l, mip_level_count: Some(1), ..Default::default() });
    (0..t.mip_level_count()).map(one).collect()
}

impl MirrorMips {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> MirrorMips {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tmf-render-mirror-mips"),
            source: wgpu::ShaderSource::Wgsl(HALVE.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("tmf-render-mirror-mips"),
            layout: None,
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("tmf-render-mirror-mips"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        MirrorMips { pipeline, sampler, format }
    }

    pub fn fits(&self, format: wgpu::TextureFormat) -> bool {
        self.format == format
    }

    /// The bind groups that read each level but the last.
    pub fn binds(&self, device: &wgpu::Device, levels: &[wgpu::TextureView]) -> Vec<wgpu::BindGroup> {
        let layout = self.pipeline.get_bind_group_layout(0);
        let one = |v| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("tmf-render-mirror-mips"),
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(v) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                ],
            })
        };
        levels.split_last().map_or(Vec::new(), |(_, finer)| finer.iter().map(one).collect())
    }

    pub fn encode(&self, enc: &mut wgpu::CommandEncoder, levels: &[wgpu::TextureView], binds: &[wgpu::BindGroup]) {
        for (to, from) in levels.iter().skip(1).zip(binds) {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("tmf-render-mirror-mips"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: to,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, from, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}
