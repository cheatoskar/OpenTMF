//! Sky of the improved look by day, at sunrise and sunset: volumetric clouds (`crate::skyclouds`) in front of a clear sky, in the
//! main pass where the original draws its cloud sprites (`improved_sky.wgsl`).

use bytemuck::{Pod, Zeroable};
use crate::skyclouds::{smoothstep, volume, Layer, NOISE};
use glam::{Mat4, Vec3};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// After TMVS "Golden Hour" (config.cpp): coverage, height of the cloud base, long steps, sun colour, sun glow.
const COVERAGE: f32 = 0.5;
const BASE: f32 = 1600.0;
const THICKNESS: f32 = 1200.0;
const STEPS: f32 = 18.0;
const GOLDEN: Vec3 = Vec3::new(1.0, 0.74, 0.46);
const SKY_COLOR: Vec3 = Vec3::new(0.5, 0.62, 1.0);
const SUN_GLOW: f32 = 0.65;
/// How much the clouds thin out around the sun: a low sun behind a closed cloud leaves the picture without its light.
const SUN_GAP: f32 = 0.3;
/// Sunlight and sky light on the clouds: TMVS's levels (2.2, 0.8) are for its tone curve over the whole picture.
const LIGHT: f32 = 1.6;
const AMBIENT: f32 = 0.6;
/// Share of the clear sky over the mood's own gradient, by day and with a low sun.
const CLEAR: (f32, f32) = (0.35, 0.12);

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    inv_vp: [[f32; 4]; 4],
    prev_vp: [[f32; 4]; 4],
    cam: [f32; 4],
    sun: [f32; 4],
    light: [f32; 4],
    ambient: [f32; 4],
    clouds: [f32; 4],
    disc: [f32; 4],
    mix: [f32; 4],
    sky: [f32; 4],
}

pub(crate) struct Frame<'a> {
    /// Reversed-depth view projection.
    pub view_proj: Mat4,
    pub cam: Vec3,
    pub env: &'a crate::env::Environment,
    pub time: f64,
    pub strength: f32,
    /// The view is not the one of the last frame (split screen, a cut): no history.
    pub fresh: bool,
}

struct Targets {
    size: (u32, u32),
    views: [wgpu::TextureView; 2],
    /// `binds[k]` reads `views[k]`.
    binds: [wgpu::BindGroup; 2],
}

pub(crate) struct ImprovedSky {
    layout: wgpu::BindGroupLayout,
    march: wgpu::RenderPipeline,
    draw: wgpu::RenderPipeline,
    key: (wgpu::TextureFormat, u32),
    samplers: [wgpu::Sampler; 2],
    noise: wgpu::TextureView,
    params: wgpu::Buffer,
    targets: Option<Targets>,
    index: usize,
    prev: Option<Mat4>,
    frame: u32,
}

fn linear(c: [f32; 3]) -> Vec3 {
    Vec3::from_array(c.map(|v| if v <= 0.04045 { v.max(0.0) / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }))
}

fn luma(c: Vec3) -> f32 {
    c.dot(Vec3::new(0.2126, 0.7152, 0.0722))
}

impl ImprovedSky {
    pub(crate) fn new(device: &crate::dev::Dev, queue: &wgpu::Queue, format: wgpu::TextureFormat, samples: u32) -> Self {
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty, count: None };
        let tex = |view_dimension| wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension,
            multisampled: false,
        };
        let filtering = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tmf-render-improved-sky"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                ),
                entry(1, filtering),
                entry(2, filtering),
                entry(3, tex(wgpu::TextureViewDimension::D3)),
                entry(4, tex(wgpu::TextureViewDimension::D2)),
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tmf-render-improved-sky"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tmf-render-improved-sky"),
            source: wgpu::ShaderSource::Wgsl(concat!(include_str!("improved_sky.wgsl"), include_str!("skyclouds.wgsl")).into()),
        });
        let pipe = |label, fs, target: wgpu::ColorTargetState, depth_stencil, count| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pl),
                vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs_sky"), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(target)],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil,
                multisample: wgpu::MultisampleState { count, ..Default::default() },
                multiview_mask: None,
                cache: None,
            })
        };
        let over = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::SrcAlpha,
            operation: wgpu::BlendOperation::Add,
        };
        let march = pipe(
            "tmf-render-improved-clouds",
            "fs_march",
            wgpu::ColorTargetState { format: FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL },
            None,
            1,
        );
        let draw = pipe(
            "tmf-render-improved-sky",
            "fs_sky",
            wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState { color: over, alpha: over }), write_mask: wgpu::ColorWrites::COLOR },
            Some(wgpu::DepthStencilState {
                format: crate::renderer::DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            samples,
        );
        let sampler = |mode| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("tmf-render-improved-sky"),
                address_mode_u: mode,
                address_mode_v: mode,
                address_mode_w: mode,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            })
        };
        let volume = volume();
        let noise = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("tmf-render-cloud-noise"),
            size: wgpu::Extent3d { width: NOISE, height: NOISE, depth_or_array_layers: NOISE },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        queue.write_texture(
            noise.as_image_copy(),
            volume,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(NOISE * 4), rows_per_image: Some(NOISE) },
            noise.size(),
        );
        ImprovedSky {
            march,
            draw,
            key: (format, samples),
            samplers: [sampler(wgpu::AddressMode::ClampToEdge), sampler(wgpu::AddressMode::Repeat)],
            noise: noise.create_view(&Default::default()),
            params: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("tmf-render-improved-sky"),
                size: std::mem::size_of::<Params>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            layout,
            targets: None,
            index: 0,
            prev: None,
            frame: 0,
        }
    }

    pub(crate) fn fits(&self, format: wgpu::TextureFormat, samples: u32) -> bool {
        self.key == (format, samples)
    }

    fn ensure(&mut self, device: &wgpu::Device, full: (u32, u32)) {
        let size = (full.0.div_ceil(2).max(1), full.1.div_ceil(2).max(1));
        if self.targets.as_ref().is_some_and(|t| t.size == size) {
            return;
        }
        let views = [0, 1].map(|_| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("tmf-render-improved-clouds"),
                    size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&Default::default())
        });
        let binds = [0, 1].map(|k: usize| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("tmf-render-improved-sky"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.params.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.samplers[0]) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.samplers[1]) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&self.noise) },
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&views[k]) },
                ],
            })
        });
        self.targets = Some(Targets { size, views, binds });
        self.prev = None;
    }

    /// Marches this frame's clouds; before the main pass.
    pub(crate) fn encode(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, size: (u32, u32), f: &Frame) {
        self.ensure(device, size);
        let Some(t) = &self.targets else { return };
        let prev = self.prev.filter(|_| !f.fresh);
        self.frame = self.frame.wrapping_add(1);
        let e = f.env;
        let sun = e.sun_dir.normalize_or_zero();
        let warm = 1.0 - smoothstep(0.25, 0.55, sun.y);
        let own = linear(e.sun_color);
        let hue = |c: Vec3| c / luma(c).max(0.1);
        let light = hue(own).lerp(hue(GOLDEN), warm);
        // The upper sky lights the clouds' dark sides.
        let avg = match &e.sky_gradient {
            Some(rows) => rows[..rows.len() / 2].iter().map(|r| linear([r[0], r[1], r[2]])).sum::<Vec3>() / (rows.len() / 2) as f32,
            None => linear(e.sky_zenith),
        };
        let params = Params {
            inv_vp: f.view_proj.inverse().to_cols_array_2d(),
            prev_vp: prev.unwrap_or(f.view_proj).to_cols_array_2d(),
            cam: f.cam.extend(if prev.is_some() { 0.1 } else { 1.0 }).to_array(),
            sun: sun.extend(1.0).to_array(),
            light: (light * LIGHT).extend((f.time % 100_000.0) as f32).to_array(),
            ambient: (avg * AMBIENT + SKY_COLOR * 0.1).extend((self.frame % 64) as f32).to_array(),
            clouds: [COVERAGE, BASE, THICKNESS, STEPS],
            sky: [SUN_GAP * warm, 0.0, 0.0, 0.0],
            disc: own.lerp(GOLDEN, warm).extend(SUN_GLOW).to_array(),
            mix: [
                (CLEAR.0 + (CLEAR.1 - CLEAR.0) * warm) * f.strength.min(1.0),
                f.strength.min(1.0),
                f32::from(u8::from(crate::renderer::linear_target(self.key.0))),
                warm,
            ],
        };
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&params));
        let previous = self.index;
        self.index ^= 1;
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("tmf-render-improved-clouds"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &t.views[self.index],
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.march);
        pass.set_bind_group(0, &t.binds[previous], &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        self.prev = Some(f.view_proj);
    }

    /// Over the original's sky in the main pass.
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>) -> u32 {
        let Some(t) = &self.targets else { return 0 };
        pass.set_pipeline(&self.draw);
        pass.set_bind_group(0, &t.binds[self.index], &[]);
        pass.draw(0..3, 0..1);
        1
    }

    /// Share of the sun's light that passes the clouds towards `cam`.
    pub(crate) fn sun_through(&self, cam: Vec3, sun: Vec3, time: f64) -> f32 {
        let gap = SUN_GAP * (1.0 - smoothstep(0.25, 0.55, sun.y));
        Layer { coverage: COVERAGE, base: BASE, thick: THICKNESS, gap }.sun_through(cam, sun, (time % 100_000.0) as f32)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn shader_validates() {
        let src = concat!(include_str!("improved_sky.wgsl"), include_str!("skyclouds.wgsl"));
        let module = naga::front::wgsl::parse_str(src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
    }
}
