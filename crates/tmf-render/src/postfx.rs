//! Stadium post effects: Bloom with the Stadium/engine defaults. Colors
//! is neutral for Stadium until its encrypted constants are known, so it is not run. The backdrop
//! blur behind in-race dialogs is a separate 512 x 512 texture (`BackgroundRenderBlur`, docs/befund-
//! menue-layout.md 6) that the menu draws into its windows at their screen position.

use bytemuck::{Pod, Zeroable};

/// `Bloom.SceneFx.Gbx` (Stadium) = engine defaults.
const HIGH_INV_EXPONENT: f32 = 0.33;
const FAKE_HDR_EXPONENT: f32 = 0.5;
const FAKE_HDR_MIN: f32 = 0.0;
const INTENSITY: f32 = 1.0;
const GLOW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// `BackgroundRenderBlur.Texture.Gbx`: `CPlugFileGen` render target 512 x 512.
pub(crate) const OVERLAY_SIZE: u32 = 512;
/// Stored in the target's colour space, so a consumer copies it like any framebuffer colour.
const OVERLAY_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Taps of the overlay blur (half width `(n - 1) / 2`). The original's bitmap flags (bits 14..21 of
/// 0x15c60403 = 24, made odd = 23) give a kernel with sigma 6.0 texels; the blur behind
/// the original's race menu measures 4.6 texels (sigma 23 px at 2553 px, 512 texels across the screen), which
/// n = 17 (sigma 4.4) matches. Draft until the flag decoding is confirmed.
const OVERLAY_BLUR_SIZE: u32 = 17;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    texel: [f32; 4],
    misc: [f32; 4],
    remap: [f32; 4],
    grade: [[f32; 4]; 3],
    // contrast exponent, grade on
    grade_on: [f32; 4],
    fade: [f32; 4],
}

/// What a MediaTracker frame changes in the composite (`crate::media::MediaFx`).
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct MediaParams {
    /// Bloom `Intensity`; `None`: the setting's bloom (on) or none (`Bloom::bloom_off`).
    pub intensity: Option<f32>,
    pub grade: Option<crate::media::Grade>,
    pub fade: Option<([f32; 3], f32)>,
}

struct Targets {
    /// Resolved scene, sampled by the high pass and the composite.
    scene: wgpu::TextureView,
    glow_a: wgpu::TextureView,
    glow_b: wgpu::TextureView,
    /// high (scene → a), blur h (a → b), blur v (b → a), composite (scene + a → target)
    binds: [wgpu::BindGroup; 4],
    /// scene (down pass)
    ov_scene: wgpu::BindGroup,
}

/// The chain's last passes for a float scene (`Bloom::set_hdr_source`): composite and overlay view into
/// `crate::renderer::GAME_HDR_FORMAT`, the binds of `Targets` with that scene.
struct HdrPost {
    composite: wgpu::RenderPipeline,
    ov_show: wgpu::RenderPipeline,
    key: Option<(wgpu::TextureView, wgpu::TextureView)>,
    binds: Option<([wgpu::BindGroup; 4], wgpu::BindGroup)>,
}

pub(crate) struct Bloom {
    layout: wgpu::BindGroupLayout,
    pipe_layout: wgpu::PipelineLayout,
    shader: wgpu::ShaderModule,
    hdr: Option<HdrPost>,
    hdr_on: bool,
    high: wgpu::RenderPipeline,
    blur_h: wgpu::RenderPipeline,
    blur_v: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    ov_down: wgpu::RenderPipeline,
    ov_show: wgpu::RenderPipeline,
    /// Profiling: draw the blur texture over the whole target (debug feature 1024).
    pub(crate) show_overlay: bool,
    ov_blur_h: wgpu::RenderPipeline,
    ov_blur_v: wgpu::RenderPipeline,
    /// The 512 x 512 blur texture (`ov_a`) and its ping-pong partner.
    ov_a: wgpu::TextureView,
    ov_b: wgpu::TextureView,
    ov_binds: [wgpu::BindGroup; 2],
    overlay_on: bool,
    sampler: wgpu::Sampler,
    params: wgpu::Buffer,
    format: wgpu::TextureFormat,
    size: (u32, u32),
    targets: Option<Targets>,
    media: MediaParams,
    /// The post chain only runs for the media effects, bloom stays off.
    bloom_off: bool,
    /// The composite passes the scene's alpha on (the improved look's light mask) instead of writing 1.
    keep_alpha: bool,
}

impl Bloom {
    pub(crate) fn new(device: &crate::dev::Dev, format: wgpu::TextureFormat) -> Self {
        let tex = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tmf-render-postfx"),
            entries: &[
                tex(0),
                tex(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tmf-render-postfx"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tmf-render-postfx"),
            source: wgpu::ShaderSource::Wgsl(include_str!("postfx.wgsl").into()),
        });
        let pipe = |label, fs, format| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pl),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_full"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("tmf-render-postfx"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tmf-render-postfx"),
            size: std::mem::size_of::<Params>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mk_ov = |label| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width: OVERLAY_SIZE, height: OVERLAY_SIZE, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: OVERLAY_FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let (ov_a, ov_b) = (mk_ov("tmf-render-backdrop-blur"), mk_ov("tmf-render-backdrop-blur-tmp"));
        let ov_bind = |src: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("tmf-render-backdrop-blur"),
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(src) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&sampler) },
                    wgpu::BindGroupEntry { binding: 3, resource: params.as_entire_binding() },
                ],
            })
        };
        let ov_binds = [ov_bind(&ov_a), ov_bind(&ov_b)];
        Bloom {
            hdr: None,
            hdr_on: false,
            high: pipe("tmf-render-bloom-high", "fs_high", GLOW_FORMAT),
            blur_h: pipe("tmf-render-bloom-blur-h", "fs_blur_h", GLOW_FORMAT),
            blur_v: pipe("tmf-render-bloom-blur-v", "fs_blur_v", GLOW_FORMAT),
            composite: pipe("tmf-render-bloom-composite", "fs_composite", format),
            ov_down: pipe("tmf-render-backdrop-down", "fs_ov_down", OVERLAY_FORMAT),
            ov_show: pipe("tmf-render-backdrop-show", "fs_ov_show", format),
            show_overlay: false,
            ov_blur_h: pipe("tmf-render-backdrop-blur-h", "fs_ov_blur_h", OVERLAY_FORMAT),
            ov_blur_v: pipe("tmf-render-backdrop-blur-v", "fs_ov_blur_v", OVERLAY_FORMAT),
            ov_a,
            ov_b,
            ov_binds,
            overlay_on: false,
            layout,
            sampler,
            params,
            format,
            size: (0, 0),
            targets: None,
            media: MediaParams::default(),
            bloom_off: false,
            keep_alpha: false,
            pipe_layout: pl,
            shader,
        }
    }

    /// The view the main pass renders (or resolves) into while bloom is on.
    pub(crate) fn scene_view(
        &mut self,
        device: &crate::dev::Dev,
        queue: &wgpu::Queue,
        size: (u32, u32),
    ) -> &wgpu::TextureView {
        if self.targets.is_none() || self.size != size {
            self.size = size;
            self.targets = Some(self.make_targets(device, queue));
        }
        &self.targets.as_ref().expect("just made").scene
    }

    /// Reads the scene from `src` (float, `GAME_HDR_FORMAT`) and writes the composite in that format; `None`: the own
    /// scene target as before. Call after `scene_view`.
    pub(crate) fn set_hdr_source(&mut self, device: &crate::dev::Dev, src: Option<&wgpu::TextureView>) {
        self.hdr_on = src.is_some();
        let (Some(src), Some(t)) = (src, self.targets.as_ref()) else { return };
        let h = self.hdr.get_or_insert_with(|| {
            let pipe = |label, fs| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(label),
                    layout: Some(&self.pipe_layout),
                    vertex: wgpu::VertexState {
                        module: &self.shader,
                        entry_point: Some("vs_full"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &self.shader,
                        entry_point: Some(fs),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: crate::renderer::GAME_HDR_FORMAT,
                            blend: None,
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: None,
                    multisample: wgpu::MultisampleState::default(),
                    multiview_mask: None,
                    cache: None,
                })
            };
            HdrPost {
                composite: pipe("tmf-render-bloom-composite-hdr", "fs_composite"),
                ov_show: pipe("tmf-render-backdrop-show-hdr", "fs_ov_show"),
                key: None,
                binds: None,
            }
        });
        let key = (src.clone(), t.glow_a.clone());
        if h.key.as_ref() != Some(&key) {
            let bind = |src: &wgpu::TextureView, glow: &wgpu::TextureView| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("tmf-render-postfx-hdr"),
                    layout: &self.layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(glow) },
                        wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                        wgpu::BindGroupEntry { binding: 3, resource: self.params.as_entire_binding() },
                    ],
                })
            };
            let binds = [bind(src, &t.glow_b), bind(&t.glow_a, &t.glow_a), bind(&t.glow_b, &t.glow_b), bind(src, &t.glow_a)];
            h.binds = Some((binds, bind(src, src)));
            h.key = Some(key);
        }
    }

    fn make_targets(&self, device: &crate::dev::Dev, queue: &wgpu::Queue) -> Targets {
        let (w, h) = self.size;
        let (gw, gh) = (w.div_ceil(4).max(1), h.div_ceil(4).max(1));
        let mk = |label, w, h, format| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let scene = mk("tmf-render-postfx-scene", w, h, self.format);
        let glow_a = mk("tmf-render-bloom-glow-a", gw, gh, GLOW_FORMAT);
        let glow_b = mk("tmf-render-bloom-glow-b", gw, gh, GLOW_FORMAT);
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&self.current_params()));
        let bind = |src: &wgpu::TextureView, glow: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("tmf-render-postfx"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(glow) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    wgpu::BindGroupEntry { binding: 3, resource: self.params.as_entire_binding() },
                ],
            })
        };
        let binds = [
            bind(&scene, &glow_b),
            bind(&glow_a, &glow_a),
            bind(&glow_b, &glow_b),
            bind(&scene, &glow_a),
        ];
        let ov_scene = bind(&scene, &scene);
        Targets { scene, glow_a, glow_b, binds, ov_scene }
    }

    fn current_params(&self) -> Params {
        let (w, h) = self.size;
        let (gw, gh) = (w.div_ceil(4).max(1), h.div_ceil(4).max(1));
        let srgb = crate::renderer::linear_target(self.format);
        let i = if self.bloom_off { 0.0 } else { self.media.intensity.unwrap_or(INTENSITY).clamp(0.0, 1.0) };
        let m = (i * FAKE_HDR_MIN).clamp(0.0, 1.0);
        let grade = self.media.grade.unwrap_or(crate::media::Grade::IDENTITY);
        let (fade_rgb, fade_a) = self.media.fade.unwrap_or(([0.0; 3], 0.0));
        Params {
            texel: [1.0 / w.max(1) as f32, 1.0 / h.max(1) as f32, 1.0 / gw as f32, 1.0 / gh as f32],
            misc: [
                f32::from(u8::from(srgb)),
                1.0 / (HIGH_INV_EXPONENT.abs() + 0.001),
                FAKE_HDR_EXPONENT,
                0.0,
            ],
            remap: [i - m, m, f32::from(u8::from(self.keep_alpha)), f32::from((OVERLAY_BLUR_SIZE - 1) as u16) * 0.5],
            grade: grade.rows,
            grade_on: [grade.power, f32::from(u8::from(self.media.grade.is_some())), 0.0, 0.0],
            fade: [fade_rgb[0], fade_rgb[1], fade_rgb[2], fade_a],
        }
    }

    fn upload(&self, queue: &wgpu::Queue) {
        if self.targets.is_some() {
            queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&self.current_params()));
        }
    }

    pub(crate) fn set_backdrop(&mut self, on: bool) {
        self.overlay_on = on;
    }

    /// The blurred scene (512 x 512) while the backdrop blur is on; valid after the next frame.
    pub(crate) fn overlay_view(&self) -> Option<&wgpu::TextureView> {
        self.overlay_on.then_some(&self.ov_a)
    }

    /// The backdrop texture filled by [`Self::encode_views`].
    pub(crate) fn views_backdrop(&self) -> &wgpu::TextureView {
        &self.ov_a
    }

    /// The backdrop blur of a frame made of several finished views, each `(view, [x, y, w, h])` in fractions of the frame.
    pub(crate) fn encode_views(
        &self,
        device: &crate::dev::Dev,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        views: &[(&wgpu::TextureView, [f32; 4])],
    ) {
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&self.current_params()));
        let binds: Vec<wgpu::BindGroup> = views
            .iter()
            .map(|(src, _)| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("tmf-render-backdrop-views"),
                    layout: &self.layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(src) },
                        wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                        wgpu::BindGroupEntry { binding: 3, resource: self.params.as_entire_binding() },
                    ],
                })
            })
            .collect();
        let mut run = |pipe: &wgpu::RenderPipeline, target: &wgpu::TextureView, draws: &[(&wgpu::BindGroup, [f32; 4])]| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("tmf-render-backdrop-views"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipe);
            let n = OVERLAY_SIZE as f32;
            for (bind, [x, y, w, h]) in draws {
                pass.set_viewport(x * n, y * n, w * n, h * n, 0.0, 1.0);
                pass.set_bind_group(0, *bind, &[]);
                pass.draw(0..3, 0..1);
            }
        };
        let cells: Vec<_> = binds.iter().zip(views).map(|(b, (_, r))| (b, *r)).collect();
        const FULL: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
        run(&self.ov_down, &self.ov_a, &cells);
        run(&self.ov_blur_h, &self.ov_b, &[(&self.ov_binds[0], FULL)]);
        run(&self.ov_blur_v, &self.ov_a, &[(&self.ov_binds[1], FULL)]);
    }

    /// MediaTracker effects of the frame; `bloom_off`: the chain runs without bloom (setting off);
    /// `keep_alpha`: the composite passes the scene's alpha on.
    pub(crate) fn set_media(&mut self, queue: &wgpu::Queue, media: MediaParams, bloom_off: bool, keep_alpha: bool) {
        if (&media, bloom_off, keep_alpha) == (&self.media, self.bloom_off, self.keep_alpha) {
            return;
        }
        self.media = media;
        self.bloom_off = bloom_off;
        self.keep_alpha = keep_alpha;
        self.upload(queue);
    }

    pub(crate) fn backdrop_on(&self) -> bool {
        self.overlay_on
    }

    /// With the backdrop blur on: the blur texture from the finished scene. Then high pass, blur and
    /// composite into `target` (without bloom only the composite, which then copies the scene).
    /// `end_write` times the end of the last pass.
    pub(crate) fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        end_write: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        let Some(t) = &self.targets else { return };
        let (composite, ov_show, binds, ov_scene) = match self.hdr.as_ref().filter(|_| self.hdr_on) {
            Some(HdrPost { composite, ov_show, binds: Some((b, ov)), .. }) => (composite, ov_show, b, ov),
            _ => (&self.composite, &self.ov_show, &t.binds, &t.ov_scene),
        };
        let mut run = |pipe: &wgpu::RenderPipeline,
                   view: &wgpu::TextureView,
                   bind: &wgpu::BindGroup,
                   writes: Option<wgpu::RenderPassTimestampWrites<'_>>| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("tmf-render-postfx"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: writes,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, bind, &[]);
            pass.draw(0..3, 0..1);
        };
        if self.overlay_on {
            run(&self.ov_down, &self.ov_a, ov_scene, None);
            run(&self.ov_blur_h, &self.ov_b, &self.ov_binds[0], None);
            run(&self.ov_blur_v, &self.ov_a, &self.ov_binds[1], None);
        }
        if self.overlay_on && self.show_overlay {
            run(ov_show, target, &self.ov_binds[0], end_write);
            return;
        }
        if self.bloom_off {
            run(composite, target, &binds[3], end_write);
            return;
        }
        let mut end_write = end_write;
        let steps: [(&wgpu::RenderPipeline, &wgpu::TextureView); 4] = [
            (&self.high, &t.glow_a),
            (&self.blur_h, &t.glow_b),
            (&self.blur_v, &t.glow_a),
            (composite, target),
        ];
        for (k, (pipe, view)) in steps.into_iter().enumerate() {
            run(pipe, view, &binds[k], if k == 3 { end_write.take() } else { None });
        }
    }
}
