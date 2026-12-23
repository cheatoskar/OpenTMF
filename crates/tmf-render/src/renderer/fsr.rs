//! TMVS RenderScale with FSR 1 (FsrSharpness) and MSAASamples (docs/PLUGIN-API.md 8.6): the 3D image and the TMVS
//! chain at a fraction of the target's size, brought up by EASU and RCAS before the HUD (TMVS plugin.cpp:1124-1182,
//! 2876-2990, pipeline.cpp:4636). Without a pack driving the keys, or at scale 1, [`SceneRenderer::render_scene`]
//! draws straight into the target as before.

use super::{Camera, DynamicObject, GAME_HDR_FORMAT, SceneRenderer, supported_samples};

/// `Globals::scale` at the target's size.
pub(super) const FULL_SCALE: [f32; 4] = [0.0, 1.0, 0.0, 0.0];
/// TMVS takes a scale from here on as the full size (plugin.cpp:1173).
const NO_SCALE: f32 = 0.99;

pub(super) struct Fsr {
    /// The target's size ([`SceneRenderer::resize`]).
    pub full: (u32, u32),
    /// The samples of the graphics option, for when no pack sets MSAASamples.
    pub own_samples: u32,
    /// What the card makes of 2, 4 and 8 samples.
    levels: [u32; 3],
    /// plugin.cpp:6304.
    pub keep_world: bool,
    up: Option<Upscaler>,
}

impl Fsr {
    pub fn new(device: &crate::dev::Dev, adapter: Option<&wgpu::Adapter>, format: wgpu::TextureFormat, own_samples: u32) -> Self {
        // msaa.cpp:66 `samplesFor`: the frame's and the float image's format both have to do it.
        let level = |n| supported_samples(device, adapter, GAME_HDR_FORMAT, supported_samples(device, adapter, format, n));
        Fsr { full: (1, 1), own_samples, levels: [2, 4, 8].map(level), keep_world: false, up: None }
    }
}

/// msaa.cpp:66: the wanted samples or the next lower count there is.
fn level(levels: [u32; 3], wanted: u32) -> u32 {
    if wanted < 2 { 1 } else { levels[(wanted.min(8).ilog2() - 1) as usize] }
}

/// plugin.cpp:2880-2885: at least 320 x 200, as a main camera.
fn scaled(full: (u32, u32), scale: f32) -> (u32, u32) {
    let px = |v: u32, min: u32| ((v as f32 * scale + 0.5) as u32).max(min).min(v);
    (px(full.0, 320), px(full.1, 200))
}

impl SceneRenderer {
    /// plugin.cpp:1171 `renderScaleNow`: the full size in photo mode, the video export and for a camera into part of
    /// the target (the finish bars). Deviations: only a camera that is one now, not for 3 s after it; each view of a
    /// split screen has its own target and is scaled (TMVS draws the game's several cameras at the full size).
    fn render_scale(&self) -> f32 {
        let Some(t) = self.tmvs_chain() else { return 1.0 };
        let s = t.get("RenderScale");
        let full = self.fsr.full;
        let part = self.viewport.is_some_and(|v| {
            let v = v.clamped(full);
            (v.width, v.height) != full
        });
        let eight_bit = matches!(self.format.remove_srgb_suffix(), wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm);
        if s >= NO_SCALE || self.photo.is_some() || self.exporting || part || self.tmvs_capture.is_some() || !eight_bit {
            return 1.0;
        }
        s
    }

    /// The 3D image's size for the coming frame.
    pub(super) fn scene_size(&self) -> (u32, u32) {
        match self.render_scale() {
            s if s < 1.0 => scaled(self.fsr.full, s),
            _ => self.fsr.full,
        }
    }

    /// `Globals::scale`: the textures' lod bias (plugin.cpp:2978, AMD's advice for FSR 1) and the same as a factor for
    /// explicit gradients. Deviation: also in the water mirror's pass, which shares the globals.
    pub(super) fn scale_globals(&self) -> [f32; 4] {
        if let Some(n) = &self.nested {
            return n.scale;
        }
        if self.size == self.fsr.full {
            return FULL_SCALE;
        }
        let s = self.size.0 as f32 / self.fsr.full.0 as f32;
        [s.log2(), s, 0.0, 0.0]
    }

    /// plugin.cpp:1960 `msaaWhyNot`: MSAASamples below 2 or a render scale below 1 draw without MSAA (the pack's SMAA
    /// takes over). The video export keeps the graphics option's samples (TMVS: none, for want of video memory).
    pub(super) fn wanted_samples(&self) -> u32 {
        match self.tmvs_chain().filter(|t| t.driven("MSAASamples") && !self.exporting) {
            Some(t) if t.get("RenderScale") < NO_SCALE => 1,
            Some(t) => level(self.fsr.levels, t.get("MSAASamples") as u32),
            None => self.fsr.own_samples,
        }
    }

    pub(super) fn render_scaled(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        camera: &Camera,
        dynamic: &[DynamicObject],
    ) {
        // The compare split's other side takes the samples of the first: both are drawn every frame.
        if !self.other_side {
            let samples = self.wanted_samples();
            if samples != self.caps.samples {
                self.caps.samples = samples;
                self.rebuild_for_samples();
            }
        }
        let chain = self.tmvs_chain();
        self.fsr.keep_world = chain.is_some_and(|t| t.get("RenderScale") < NO_SCALE);
        self.set_scene_size(self.scene_size());
        let upscaled = self.size != self.fsr.full;
        if let Some(p) = &mut self.packs {
            p.set_upscaled(&self.queue, upscaled);
        }
        if !upscaled {
            if !self.fsr.keep_world {
                self.fsr.up = None;
            }
            self.render_scene(encoder, target, camera, dynamic);
            return;
        }
        let up = self.fsr.up.get_or_insert_with(|| Upscaler::new(&self.device, self.format));
        up.ensure(&self.device, (self.size, self.fsr.full));
        let Some(small) = up.targets.as_ref().map(|t| t.small.clone()) else { return };
        // Covers the whole target here.
        let viewport = self.viewport.take();
        self.render_scene(encoder, &small, camera, dynamic);
        self.viewport = viewport;
        // pipeline.cpp:4641: debug views get EASU only.
        let sharpness = chain.filter(|t| crate::tmvs::debug_view(t) == 0).map_or(0.0, |t| t.get("FsrSharpness"));
        if let Some(up) = &self.fsr.up {
            up.encode(&self.queue, encoder, target, sharpness);
        }
    }
}

/// pipeline.cpp:4639 `upscaleOutput`.
struct Upscaler {
    format: wgpu::TextureFormat,
    bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// EASU into `easu_out`, EASU into the target, RCAS into the target.
    pipes: [wgpu::RenderPipeline; 3],
    params: [wgpu::Buffer; 3],
    targets: Option<Targets>,
}

struct Targets {
    /// The small image's and the target's.
    sizes: ((u32, u32), (u32, u32)),
    /// `m_scaled`, as the scene draws into it.
    small: wgpu::TextureView,
    /// `m_fsr`: EASU's image before RCAS.
    easu_out: wgpu::TextureView,
    binds: [wgpu::BindGroup; 3],
}

impl Upscaler {
    fn new(device: &crate::dev::Dev, format: wgpu::TextureFormat) -> Self {
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty, count: None };
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tmf-render-fsr"),
            entries: &[
                entry(0, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }),
                entry(1, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
                entry(
                    2,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tmf-render-fsr"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tmf-render-fsr"),
            source: wgpu::ShaderSource::Wgsl(source().into()),
        });
        let pipe = |entry, format| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&layout),
                vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_full"), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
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
        Upscaler {
            format,
            pipes: [pipe("PS_FsrEasu", format.remove_srgb_suffix()), pipe("PS_FsrEasu", format), pipe("PS_FsrRcas", format)],
            // Point: the filter is EASU's own (tmvs.hlsl:5466).
            sampler: device.create_sampler(&wgpu::SamplerDescriptor { label: Some("tmf-render-fsr"), ..Default::default() }),
            params: std::array::from_fn(|_| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("tmf-render-fsr"),
                    size: 32,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            }),
            bgl,
            targets: None,
        }
    }

    fn ensure(&mut self, device: &crate::dev::Dev, sizes: ((u32, u32), (u32, u32))) {
        if self.targets.as_ref().is_some_and(|t| t.sizes == sizes) {
            return;
        }
        crate::activity::target();
        let raw = self.format.remove_srgb_suffix();
        let texture = |label, size: (u32, u32), format, view_formats: &[wgpu::TextureFormat]| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats,
                texture_binding_view_dimension: None,
            })
        };
        let view_formats = [raw];
        let small = texture("tmf-render-scaled", sizes.0, self.format, if raw == self.format { &[] } else { &view_formats });
        let small_raw = small.create_view(&wgpu::TextureViewDescriptor { format: Some(raw), ..Default::default() });
        let easu_out = texture("tmf-render-fsr-easu", sizes.1, raw, &[]).create_view(&Default::default());
        let binds = std::array::from_fn(|k| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("tmf-render-fsr"),
                layout: &self.bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.params[k].as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(if k == 2 { &easu_out } else { &small_raw }) },
                ],
            })
        });
        self.targets = Some(Targets { sizes, small: small.create_view(&Default::default()), easu_out, binds });
    }

    fn encode(&self, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, sharpness: f32) {
        let Some(t) = &self.targets else { return };
        let ((w, h), (ow, oh)) = t.sizes;
        let (w, h, ow, oh) = (w as f32, h as f32, ow as f32, oh as f32);
        let linear = f32::from(u8::from(self.format != self.format.remove_srgb_suffix()));
        let mut draw = |k: usize, out: &wgpu::TextureView, pass0: [f32; 4], linear: f32| {
            queue.write_buffer(&self.params[k], 0, bytemuck::cast_slice(&[pass0, [linear, 0.0, 0.0, 0.0]]));
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(if k == 2 { "tmf-render-fsr-rcas" } else { "tmf-render-fsr-easu" }),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: out,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipes[k]);
            pass.set_bind_group(0, &t.binds[k], &[]);
            pass.draw(0..3, 0..1);
        };
        let easu = [w, h, 1.0 / w, 1.0 / h];
        if sharpness > 0.001 {
            draw(0, &t.easu_out, easu, 0.0);
            draw(2, target, [1.0 / ow, 1.0 / oh, sharpness, 0.0], linear);
        } else {
            draw(1, target, easu, linear);
        }
    }
}

fn source() -> String {
    [include_str!("../tmvs/easu.wgsl"), include_str!("fsr.wgsl")].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaled_sizes_round_as_tmvs_and_stay_a_main_camera() {
        assert_eq!(scaled((2560, 1440), 0.77), (1971, 1109));
        assert_eq!(scaled((2560, 1440), 0.5), (1280, 720));
        assert_eq!(scaled((500, 300), 0.5), (320, 200));
        assert_eq!(scaled((300, 150), 0.5), (300, 150));
    }

    #[test]
    fn upscale_shader_is_valid() {
        let src = source();
        let module = naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
    }

    #[test]
    fn msaa_takes_the_wanted_samples_or_the_next_lower() {
        let all = [2, 4, 8];
        assert_eq!([0, 1, 2, 3, 4, 7, 8].map(|n| level(all, n)), [1, 1, 2, 2, 4, 4, 8]);
        assert_eq!([2, 4, 8].map(|n| level([1, 4, 4], n)), [1, 4, 4]);
    }
}
