//! TMVS host chain (docs/PLUGIN-API.md 8.6): TM Vibrant Shaders' world passes (haze, sky, lighting, weather, water)
//! ported from its source (`shaders/tmvs.hlsl`, `src/pipeline.cpp`; MIT). Runs only while an
//! active shader pack drives a `tmvs.<Key>` host param, inside the pack's hdr chain before its own passes; without
//! one nothing here is built or run and the frame is the renderer's own.

pub(crate) mod capture;
mod headlights;
mod height;
pub(crate) mod night;
pub(crate) mod noise;
mod rain;
pub(crate) mod trail;
mod water;
pub(crate) mod regs;

use std::collections::HashMap;
use glam::{Mat4, Vec3};
use tmf_shaderpack::TmvsValues;

pub(crate) use height::{CasterMap, CasterMaps};
pub(crate) use regs::{CarPose, FrameIn};

pub(crate) const F16: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
pub(crate) const R32: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
/// s0..s15, s7 (3D), lin_z, raw_z.
const SLOTS: usize = 19;
pub(crate) const S_NOISE: usize = 16;
pub(crate) const S_LIN_Z: usize = 17;
pub(crate) const S_RAW_Z: usize = 18;

const SOURCES: [&str; 11] = [
    include_str!("common.wgsl"),
    include_str!("prep.wgsl"),
    include_str!("easu.wgsl"),
    include_str!("sky.wgsl"),
    include_str!("../skyclouds.wgsl"),
    include_str!("clouds.wgsl"),
    include_str!("surface.wgsl"),
    include_str!("shade.wgsl"),
    include_str!("light.wgsl"),
    include_str!("screen.wgsl"),
    include_str!("trail.wgsl"),
];

/// Full source of the chain's module.
/// The weather after the packs runs (pipeline.cpp:4456 and 4383: the particles or drops on the lens).
/// The weather after the packs runs (rain, snow, lens drops, or the car splashing: `splashing`).
pub(crate) fn weather_on(s: &TmvsValues, splashing: bool) -> bool {
    rain::wanted(s, splashing) || lens_weather(s)
}

/// pipeline.cpp:3591-3592, 4383: drops or flakes on the lens.
fn lens_weather(s: &TmvsValues) -> bool {
    s.get("LensDrops") > 0.5 && (s.get("Rain") > 0.0 || s.get("Snow") > 0.0)
}

/// TMVS DebugView (settings.h:6-16; 8: the materials) the chain can show; 0 for none and for 6, the pack's bloom.
pub(crate) fn debug_view(s: &TmvsValues) -> u32 {
    match s.get("DebugView") as u32 {
        6 => 0,
        v => v,
    }
}

pub(crate) fn source() -> String {
    let mut s = SOURCES.join("\n");
    for n in 0..16 {
        s = s.replace(&format!("tex(s{n}, "), &format!("texs(s{n}, {n}u, "));
    }
    s.replace("tex(s7e, ", "texs(s7e, 7u, ")
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Blend {
    Replace,
    Add,
}

fn tex_entry(binding: u32, filterable: bool, dim: wgpu::TextureViewDimension) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::VERTEX,
        ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable }, view_dimension: dim, multisampled: false },
        count: None,
    }
}

fn uniform_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::VERTEX,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    }
}

pub(crate) fn make_view(device: &crate::dev::Dev, label: &str, size: (u32, u32), format: wgpu::TextureFormat) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: size.0.max(1), height: size.1.max(1), depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            // Tests read them back.
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | if cfg!(test) { wgpu::TextureUsages::COPY_SRC } else { wgpu::TextureUsages::empty() },
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
        .create_view(&Default::default())
}

/// One pass of a frame: entry point, outputs, pass constants and the textures in its sampler slots.
pub(crate) struct Pass<'a> {
    pub entry: &'static str,
    /// Name in the GPU timings (`entry` when `None`).
    pub label: Option<&'static str>,
    pub out: Vec<&'a wgpu::TextureView>,
    pub formats: Vec<wgpu::TextureFormat>,
    pub pass0: [f32; 4],
    pub pass1: [f32; 4],
    pub slots: Vec<(usize, &'a wgpu::TextureView)>,
    /// Bit per slot bound with linear filtering; the rest are point, as TMVS's bind(..., false).
    pub linear: u32,
    pub blend: Blend,
}

impl<'a> Pass<'a> {
    pub(crate) fn new(entry: &'static str, out: &'a wgpu::TextureView, format: wgpu::TextureFormat) -> Self {
        Pass { entry, label: None, out: vec![out], formats: vec![format], pass0: [0.0; 4], pass1: [0.0; 4], slots: Vec::new(), linear: 0, blend: Blend::Replace }
    }
    pub(crate) fn label(mut self, l: &'static str) -> Self {
        self.label = Some(l);
        self
    }
    /// Point filtered (TMVS bind(..., false)).
    pub(crate) fn s(mut self, slot: usize, v: &'a wgpu::TextureView) -> Self {
        self.slots.push((slot, v));
        self
    }
    /// Linear filtered (TMVS bind(..., true)).
    pub(crate) fn l(mut self, slot: usize, v: &'a wgpu::TextureView) -> Self {
        self.linear |= 1 << slot;
        self.s(slot, v)
    }
    pub(crate) fn p0(mut self, v: [f32; 4]) -> Self {
        self.pass0 = v;
        self
    }
    pub(crate) fn p1(mut self, v: [f32; 4]) -> Self {
        self.pass1 = v;
        self
    }
    pub(crate) fn mrt(mut self, out: &[&'a wgpu::TextureView], format: wgpu::TextureFormat) -> Self {
        self.out = out.to_vec();
        self.formats = vec![format; out.len()];
        self
    }
}

/// The realistic clouds (`clouds.wgsl`) of one split screen view.
struct CloudView {
    size: (u32, u32),
    /// Half resolution, this frame's and the last one's.
    images: [wgpu::TextureView; 2],
    /// The pixels marched this frame and the distance of their clouds.
    march: [wgpu::TextureView; 2],
    index: usize,
    frame: u32,
    last: Option<CloudCamera>,
    /// Of the frame being drawn: no history, and how far the wind's time went since the last one.
    fresh: bool,
    wind: f32,
}

/// The camera of a view's last picture, with its movement since the one before.
#[derive(Clone, Copy)]
struct CloudCamera {
    view: Mat4,
    proj: Mat4,
    cam: Vec3,
    fwd: Vec3,
    step: Vec3,
    turn: Vec3,
    time: f32,
    dt: f32,
    wind: f32,
    race: (u32, u64, u32),
}

impl CloudCamera {
    fn new(inp: &FrameIn, wind: f32, last: Option<&CloudCamera>) -> CloudCamera {
        let fwd = -inp.view.row(2).truncate();
        let (step, turn, dt) = last.map_or((Vec3::ZERO, Vec3::ZERO, 0.0), |l| (inp.cam - l.cam, fwd - l.fwd, inp.time - l.time));
        CloudCamera { view: inp.view, proj: inp.proj, cam: inp.cam, fwd, step, turn, time: inp.time, dt, wind, race: (inp.trail.map, inp.trail.run, inp.trail.respawns) }
    }

    /// Another camera, a restart or a respawn: `self` does not go on from `last` as `last` moved.
    fn cut(&self, last: &CloudCamera) -> bool {
        if self.race != last.race || !(0.0..0.5).contains(&self.dt) {
            return true;
        }
        let k = if self.dt > 0.0 && last.dt > 0.0 { (self.dt / last.dt).min(4.0) } else { 1.0 };
        (self.step - last.step * k).length() > 1.0 || (self.turn - last.turn * k).length() > 0.05
    }
}

impl CloudView {
    fn new(device: &crate::dev::Dev, size: (u32, u32)) -> CloudView {
        let half = (size.0.div_ceil(2), size.1.div_ceil(2));
        let quarter = (half.0.div_ceil(2), half.1.div_ceil(2));
        CloudView {
            size,
            images: [0, 1].map(|_| make_view(device, "tmvs-clouds", half, F16)),
            march: ["tmvs-cloud-march", "tmvs-cloud-hit"].map(|l| make_view(device, l, quarter, F16)),
            index: 0,
            frame: 0,
            last: None,
            fresh: true,
            wind: 0.0,
        }
    }

    /// The last picture, before `run`.
    fn image(&self) -> &wgpu::TextureView {
        &self.images[self.index]
    }

    /// Before the registers go to the GPU: c68..c71.
    fn begin(&mut self, inp: &FrameIn, wind: f32, c: &mut regs::Regs) {
        let now = CloudCamera::new(inp, wind, self.last.as_ref());
        self.fresh = self.last.is_none_or(|l| now.cut(&l));
        let last = self.last.filter(|_| !self.fresh).unwrap_or(now);
        self.wind = wind - last.wind;
        let v = regs::tmvs_view(&last.view, &last.proj);
        for (k, a) in [v.right, v.up, v.fwd].into_iter().enumerate() {
            c[68 + k] = [a.x, a.y, a.z, -a.dot(last.cam)];
        }
        c[71] = v.proj;
        self.last = Some(now);
    }

    /// Marches a quarter of the pixels a frame (all of them cost 1.4 ms at 1440p on an RTX 2080 Ti); every pixel in the
    /// first picture of a camera and with `full`. `spare`: an image of half the size for the distances then.
    #[allow(clippy::too_many_arguments)]
    fn run(&mut self, g: &mut Gpu, device: &crate::dev::Dev, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, sky_avg: &wgpu::TextureView, noise: &wgpu::TextureView, spare: &wgpu::TextureView, full: bool) {
        let previous = &self.images[self.index];
        self.index ^= 1;
        let out = &self.images[self.index];
        let (w, h) = (self.size.0.div_ceil(2) as f32, self.size.1.div_ceil(2) as f32);
        let march = |share, frame: u32, p1| Pass::new("PS_CloudsReal", out, F16).s(4, sky_avg).l(5, previous).s(S_NOISE, noise).p0([share, (frame % 64) as f32, 1.0 / w, 1.0 / h]).p1(p1);
        let [x, y] = [[0.0, 0.0], [1.0, 1.0], [1.0, 0.0], [0.0, 1.0]][(self.frame % 4) as usize];
        let [color, hit] = &self.march;
        let keep = Pass::new("PS_CloudsKeep", out, F16).l(0, color).s(1, hit).l(5, previous).p0([0.25, 0.0, 0.0, 0.0]).p1([x, y, 0.0, self.wind]);
        if self.fresh || full {
            // The next frame needs it: no pipeline in the middle of a race, and the rehearsal (warm.rs) only has first pictures.
            g.pipe(device, keep.entry, &keep.formats, keep.blend, keep.linear);
            let share = if self.fresh { 1.0 } else { 0.1 };
            g.run(device, queue, encoder, march(share, self.frame, [0.0, 0.0, 1.0, self.wind]).mrt(&[out, spare], F16));
        } else {
            g.run(device, queue, encoder, march(1.0, self.frame / 4, [x, y, 2.0, 0.0]).mrt(&[color, hit], F16));
            g.run(device, queue, encoder, keep);
        }
        self.frame = self.frame.wrapping_add(1);
    }
}

/// The GPU side shared by every pass: layouts, the module, pipelines, the register buffer.
pub(crate) struct Gpu {
    bgl0: wgpu::BindGroupLayout,
    bgl1: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    module: wgpu::ShaderModule,
    /// Rain, puddles, snow or its cover this frame (`WEATHER` of the lighting passes).
    weather: bool,
    pipes: HashMap<(&'static str, Vec<wgpu::TextureFormat>, Blend, u32, bool), wgpu::RenderPipeline>,
    regs_buf: wgpu::Buffer,
    /// The pass constants of a frame, `PASS_STRIDE` apart, written once per frame (`flush`).
    pass_buf: wgpu::Buffer,
    pass_data: Vec<u8>,
    /// Group 0 per pass index (the same buffer slice every frame).
    b0: Vec<wgpu::BindGroup>,
    /// Group 1 by its views: the targets stay from frame to frame, so a frame's groups repeat (ping-pong: two sets).
    b1: HashMap<[wgpu::TextureView; SLOTS], wgpu::BindGroup>,
    smp: wgpu::Sampler,
    smp_wrap: wgpu::Sampler,
    smp_pt: wgpu::Sampler,
    pub(crate) black: wgpu::TextureView,
    pub(crate) white: wgpu::TextureView,
    black3d: wgpu::TextureView,
    black_r32: wgpu::TextureView,
    /// Passes run this frame (index of the next pass buffer).
    k: usize,
    prof: Option<Profiler>,
}

impl Gpu {
    fn new(device: &crate::dev::Dev, queue: &wgpu::Queue) -> Gpu {
        use wgpu::TextureViewDimension as Dim;
        let sampler_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let bgl0 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tmf-render-tmvs-0"),
            entries: &[uniform_entry(0), uniform_entry(1), sampler_entry(2), sampler_entry(3), sampler_entry(4)],
        });
        let mut e1: Vec<_> = (0..16).map(|k| tex_entry(k, true, Dim::D2)).collect();
        e1.push(tex_entry(16, true, Dim::D3));
        e1.push(tex_entry(17, false, Dim::D2));
        e1.push(tex_entry(18, false, Dim::D2));
        let bgl1 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("tmf-render-tmvs-1"), entries: &e1 });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tmf-render-tmvs"),
            bind_group_layouts: &[Some(&bgl0), Some(&bgl1)],
            immediate_size: 0,
        });
        let desc = wgpu::ShaderModuleDescriptor { label: Some("tmf-render-tmvs"), source: wgpu::ShaderSource::Wgsl(source().into()) };
        // SAFETY: only wgpu's loop counters are left out (bounds checks stay). Every loop runs an integer counter to
        // a bound the host sets: a constant, a pass constant or a register from a fixed table (`Quality` clamped to
        // 0..2, regs.rs); pack values never reach a loop count. The counters keep the driver from unrolling: without
        // them the chain costs about a fifth less (2560x1440).
        let module = unsafe {
            device.create_shader_module_trusted(desc, wgpu::ShaderRuntimeChecks { force_loop_bounding: false, ..wgpu::ShaderRuntimeChecks::checked() })
        };
        let sampler = |label, mode| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some(label),
                address_mode_u: mode,
                address_mode_v: mode,
                address_mode_w: mode,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                ..Default::default()
            })
        };
        let small = |label: &str, dim: wgpu::TextureDimension, format: wgpu::TextureFormat, bytes: &[u8]| {
            let t = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: dim,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &t, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                bytes,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bytes.len() as u32), rows_per_image: Some(1) },
                t.size(),
            );
            t.create_view(&Default::default())
        };
        Gpu {
            regs_buf: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("tmf-render-tmvs-regs"),
                size: (regs::REGS * 16) as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            pass_buf: pass_buffer(device, PASS_CAP),
            pass_data: Vec::new(),
            b0: Vec::new(),
            b1: HashMap::new(),
            smp: sampler("tmf-render-tmvs-clamp", wgpu::AddressMode::ClampToEdge),
            smp_wrap: sampler("tmf-render-tmvs-wrap", wgpu::AddressMode::Repeat),
            smp_pt: device.create_sampler(&wgpu::SamplerDescriptor { label: Some("tmf-render-tmvs-point"), ..Default::default() }),
            black: small("tmf-render-tmvs-black", wgpu::TextureDimension::D2, F16, &[0, 0, 0, 0, 0, 0, 0x00, 0x3c]),
            white: small("tmf-render-tmvs-white", wgpu::TextureDimension::D2, F16, &[0x00, 0x3c, 0x00, 0x3c, 0x00, 0x3c, 0x00, 0x3c]),
            black3d: small("tmf-render-tmvs-black3d", wgpu::TextureDimension::D3, wgpu::TextureFormat::Rgba8Unorm, &[0, 0, 0, 255]),
            black_r32: small("tmf-render-tmvs-black-r32", wgpu::TextureDimension::D2, R32, &[0, 0, 0, 0]),
            bgl0,
            bgl1,
            layout,
            module,
            weather: true,
            pipes: HashMap::new(),
            k: 0,
            prof: None,
        }
    }

    fn pipe(&mut self, device: &crate::dev::Dev, entry: &'static str, formats: &[wgpu::TextureFormat], blend: Blend, linear: u32) -> wgpu::RenderPipeline {
        let weather = self.weather || !entry.starts_with("PS_Light");
        let key = (entry, formats.to_vec(), blend, linear, weather);
        if let Some(p) = self.pipes.get(&key) {
            return p.clone();
        }
        let b = match blend {
            Blend::Replace => None,
            Blend::Add => Some(wgpu::BlendState {
                color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
                alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
            }),
        };
        let constants = [("LINEAR", f64::from(linear)), ("WEATHER", f64::from(u8::from(weather)))];
        let options = || wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() };
        let m = &self.module;
        let targets: Vec<_> = formats.iter().map(|f| Some(wgpu::ColorTargetState { format: *f, blend: b, write_mask: wgpu::ColorWrites::ALL })).collect();
        let p = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(entry),
            layout: Some(&self.layout),
            vertex: wgpu::VertexState { module: m, entry_point: Some("vs_full"), compilation_options: options(), buffers: &[] },
            fragment: Some(wgpu::FragmentState { module: m, entry_point: Some(entry), compilation_options: options(), targets: &targets }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        self.pipes.insert(key, p.clone());
        p
    }

    pub(crate) fn run(&mut self, device: &crate::dev::Dev, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, p: Pass) {
        let pipe = self.pipe(device, p.entry, &p.formats, p.blend, p.linear);
        let (b0, b1) = self.bind_groups(device, queue, &p);
        let attachments: Vec<_> = p
            .out
            .iter()
            .map(|v| {
                Some(wgpu::RenderPassColorAttachment {
                    view: v,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: if p.blend == Blend::Replace { wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT) } else { wgpu::LoadOp::Load },
                        store: wgpu::StoreOp::Store,
                    },
                })
            })
            .collect();
        let writes = self.prof.as_mut().and_then(|t| t.pass(p.label.unwrap_or(p.entry)));
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(p.entry),
            color_attachments: &attachments,
            depth_stencil_attachment: None,
            timestamp_writes: writes,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&pipe);
        pass.set_bind_group(0, &b0, &[]);
        pass.set_bind_group(1, &b1, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Groups 0 and 1 of a pass: registers, its pass constants, samplers and slots. Both are kept: building them
    /// anew for every pass of every frame cost more CPU time than the chain's GPU time at 1080p.
    fn bind_groups(&mut self, device: &crate::dev::Dev, queue: &wgpu::Queue, p: &Pass) -> (wgpu::BindGroup, wgpu::BindGroup) {
        let k = self.k;
        self.k += 1;
        let cap = (self.pass_buf.size() / PASS_STRIDE) as usize;
        if k >= cap {
            // More passes than room: flush what this frame wrote and grow (the next frames reuse the bigger buffer).
            self.flush(queue);
            let old = std::mem::replace(&mut self.pass_buf, pass_buffer(device, cap * 2));
            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("tmf-render-tmvs-pass-grow") });
            enc.copy_buffer_to_buffer(&old, 0, &self.pass_buf, 0, Some(old.size()));
            queue.submit(Some(enc.finish()));
            self.b0.clear();
        }
        let mut pc = [0u32; 8];
        pc[..4].copy_from_slice(&p.pass0.map(f32::to_bits));
        pc[4..8].copy_from_slice(&p.pass1.map(f32::to_bits));
        let at = k * PASS_STRIDE as usize;
        if self.pass_data.len() < at + PASS_STRIDE as usize {
            self.pass_data.resize(at + PASS_STRIDE as usize, 0);
        }
        self.pass_data[at..at + 32].copy_from_slice(bytemuck::cast_slice(&pc));
        while self.b0.len() <= k {
            let i = self.b0.len() as u64;
            self.b0.push(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("tmf-render-tmvs-0"),
                layout: &self.bgl0,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.regs_buf.as_entire_binding() },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &self.pass_buf,
                            offset: i * PASS_STRIDE,
                            size: wgpu::BufferSize::new(32),
                        }),
                    },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.smp) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.smp_wrap) },
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(&self.smp_pt) },
                ],
            }));
        }
        let mut views: [wgpu::TextureView; SLOTS] = std::array::from_fn(|_| self.black.clone());
        views[S_NOISE] = self.black3d.clone();
        views[S_LIN_Z] = self.black_r32.clone();
        views[S_RAW_Z] = self.black_r32.clone();
        for (s, v) in &p.slots {
            views[*s] = (*v).clone();
        }
        if let Some(b1) = self.b1.get(&views) {
            return (self.b0[k].clone(), b1.clone());
        }
        // Groups of targets that are gone (a resize, a chain feature switched off) go with the rest.
        if self.b1.len() >= B1_CAP {
            self.b1.clear();
        }
        let entries: Vec<_> =
            views.iter().enumerate().map(|(k, v)| wgpu::BindGroupEntry { binding: k as u32, resource: wgpu::BindingResource::TextureView(v) }).collect();
        let b1 = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("tmf-render-tmvs-1"), layout: &self.bgl1, entries: &entries });
        self.b1.insert(views, b1.clone());
        (self.b0[k].clone(), b1)
    }

    /// Writes the frame's pass constants (one write for every pass so far).
    fn flush(&mut self, queue: &wgpu::Queue) {
        let n = self.k * PASS_STRIDE as usize;
        if n > 0 {
            queue.write_buffer(&self.pass_buf, 0, &self.pass_data[..n]);
        }
    }

    /// Drops the kept groups of views that may be gone (targets made anew).
    fn forget_views(&mut self) {
        self.b1.clear();
    }
}

/// Pass constants per pass: 32 bytes at the uniform offset alignment wgpu guarantees.
const PASS_STRIDE: u64 = 256;
const PASS_CAP: usize = 128;
/// Kept group-1 sets before they are dropped and made again.
const B1_CAP: usize = 512;

fn pass_buffer(device: &crate::dev::Dev, passes: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("tmf-render-tmvs-pass"),
        size: passes as u64 * PASS_STRIDE,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    })
}

/// GPU time of one TMVS pass in ms, averaged over `frames`.
#[derive(Clone, Debug)]
pub struct PassTime {
    pub label: String,
    /// Mean.
    pub ms: f64,
    /// 10th percentile: close to the pass's own cost while other GPU work shares the device.
    pub p10_ms: f64,
    pub frames: u32,
}

const PROF_PASSES: u32 = 96;
const PROF_RING: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Rb {
    Free,
    Written,
    Mapping,
}

/// Timestamps around every pass of the chain (`TIMESTAMP_QUERY`), read back a few frames late.
struct Profiler {
    set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    ring: Vec<(wgpu::Buffer, Rb, Vec<String>, std::sync::Arc<std::sync::atomic::AtomicU8>)>,
    period_ns: f64,
    current: Option<usize>,
    /// A frame's timestamps are open (`begin` .. `end`).
    open: bool,
    labels: Vec<String>,
    /// Per label: every frame's time in ms; "chain" is the chain's first begin to its last end, "pack" the sum of
    /// the pack's passes (labels `pack:<pass>`); `host:<pass>` are the renderer's passes for the chain.
    sums: Vec<(String, Vec<f64>)>,
}

impl Profiler {
    fn new(device: &crate::dev::Dev, queue: &wgpu::Queue) -> Option<Profiler> {
        if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return None;
        }
        let bytes = u64::from(PROF_PASSES * 2) * 8;
        let buf = |label, usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: bytes, usage, mapped_at_creation: false });
        Some(Profiler {
            set: device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("tmvs-timestamps"), ty: wgpu::QueryType::Timestamp, count: PROF_PASSES * 2 }),
            resolve: buf("tmvs-timestamps-resolve", wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            ring: (0..PROF_RING)
                .map(|_| {
                    (buf("tmvs-timestamps-read", wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST), Rb::Free, Vec::new(), Default::default())
                })
                .collect(),
            period_ns: f64::from(queue.get_timestamp_period()),
            current: None,
            open: false,
            labels: Vec::new(),
            sums: Vec::new(),
        })
    }

    fn add(&mut self, label: &str, ms: f64) {
        match self.sums.iter_mut().find(|s| s.0 == label) {
            Some(s) => s.1.push(ms),
            None => self.sums.push((label.to_string(), vec![ms])),
        }
    }

    fn begin(&mut self, device: &crate::dev::Dev) {
        use std::sync::atomic::Ordering;
        let _ = device.poll(wgpu::PollType::Poll);
        for i in 0..self.ring.len() {
            if self.ring[i].1 != Rb::Mapping {
                continue;
            }
            match self.ring[i].3.load(Ordering::Acquire) {
                1 => {
                    let t: Vec<u64> = match self.ring[i].0.slice(..).get_mapped_range() {
                        Ok(v) => bytemuck::cast_slice::<u8, u64>(&v).to_vec(),
                        Err(_) => Vec::new(),
                    };
                    self.ring[i].0.unmap();
                    self.ring[i].1 = Rb::Free;
                    let labels = std::mem::take(&mut self.ring[i].2);
                    let n = labels.len();
                    if n > 0 && t.len() >= 2 * n && t[2 * n - 1] > t[0] {
                        let period = self.period_ns;
                        let ms = |a: usize, b: usize| t[b].saturating_sub(t[a]) as f64 * period * 1e-6;
                        let mut pack = None;
                        for (k, l) in labels.iter().enumerate() {
                            let v = ms(2 * k, 2 * k + 1);
                            self.add(l, v);
                            if l.starts_with("pack:") {
                                *pack.get_or_insert(0.0) += v;
                            }
                        }
                        let own: Vec<usize> = (0..n).filter(|&k| !labels[k].starts_with("pack:") && !labels[k].starts_with("host:")).collect();
                        if let (Some(&a), Some(&b)) = (own.first(), own.last()) {
                            self.add("chain", ms(2 * a, 2 * b + 1));
                        }
                        if let Some(v) = pack {
                            self.add("pack", v);
                        }
                    }
                }
                2 => self.ring[i].1 = Rb::Free,
                _ => {}
            }
        }
        for r in &mut self.ring {
            if r.1 == Rb::Written {
                r.1 = Rb::Mapping;
                r.3.store(0, Ordering::Release);
                let done = std::sync::Arc::clone(&r.3);
                r.0.slice(..).map_async(wgpu::MapMode::Read, move |res| done.store(if res.is_ok() { 1 } else { 2 }, Ordering::Release));
            }
        }
        self.current = self.ring.iter().position(|r| r.1 == Rb::Free);
        self.labels.clear();
        self.open = true;
    }

    fn pass(&mut self, label: &str) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        self.current?;
        let k = self.labels.len() as u32;
        if k >= PROF_PASSES {
            return None;
        }
        self.labels.push(label.to_string());
        Some(wgpu::RenderPassTimestampWrites { query_set: &self.set, beginning_of_pass_write_index: Some(2 * k), end_of_pass_write_index: Some(2 * k + 1) })
    }

    fn end(&mut self, encoder: &mut wgpu::CommandEncoder) {
        self.open = false;
        let Some(i) = self.current.take() else { return };
        let n = self.labels.len() as u32 * 2;
        if n == 0 {
            return;
        }
        encoder.resolve_query_set(&self.set, 0..n, &self.resolve, 0);
        encoder.copy_buffer_to_buffer(&self.resolve, 0, &self.ring[i].0, 0, Some(u64::from(n) * 8));
        self.ring[i].1 = Rb::Written;
        self.ring[i].2 = std::mem::take(&mut self.labels);
    }

    fn take(&mut self) -> Vec<PassTime> {
        std::mem::take(&mut self.sums)
            .into_iter()
            .map(|(label, mut v)| {
                v.sort_by(f64::total_cmp);
                let n = v.len().max(1);
                PassTime { label, ms: v.iter().sum::<f64>() / n as f64, p10_ms: v.get(v.len() / 10).copied().unwrap_or(0.0), frames: v.len() as u32 }
            })
            .collect()
    }
}

struct Targets {
    size: (u32, u32),
    lin_z: wgpu::TextureView,
    nd: wgpu::TextureView,
    nd_half: wgpu::TextureView,
    game: wgpu::TextureView,
    sky: wgpu::TextureView,
    /// PS_SkyBlocks, PS_SkyTiles (host): 1/4 size.
    sky_blocks: wgpu::TextureView,
    sky_tiles: wgpu::TextureView,
    sky_env: wgpu::TextureView,
    /// `m_rays[0]`: the aurora at half resolution (pipeline.cpp:287).
    aurora: wgpu::TextureView,
    sky_avg: [wgpu::TextureView; 2],
    /// `m_cloudHistory` (pipeline.cpp:3712), half resolution.
    clouds: [wgpu::TextureView; 2],
    /// `m_reflect`, `m_reflectSoft` (pipeline.cpp:303-304), half resolution.
    reflect: [wgpu::TextureView; 2],
    lit: [wgpu::TextureView; 4],
    /// `m_occlusion`, `m_occlusionTmp` (half, pipeline.cpp:274-275).
    occlusion: [wgpu::TextureView; 2],
    /// `m_gi`, `m_giHistory` (quarter, pipeline.cpp:281-283).
    gi: [wgpu::TextureView; 2],
    gi_hist: [wgpu::TextureView; 2],
    /// `in.added` in the game image's values (PS_GameImageAdded).
    added: wgpu::TextureView,
    /// `m_spillSource` (full), `m_spill`, `m_spillHistory` (quarter, pipeline.cpp:305-307).
    spill_src: wgpu::TextureView,
    spill: [wgpu::TextureView; 2],
    spill_hist: [wgpu::TextureView; 2],
    /// `m_rays[1]`: the volumetric light's march, half resolution (pipeline.cpp:288).
    rays: wgpu::TextureView,
    /// The light shafts' mask and blur (`m_rays[0]`, `m_rays[1]` in the post part), half resolution.
    shafts: [wgpu::TextureView; 2],
    /// `m_shelter` (1x1, pipeline.cpp:278): how much roof is over the camera, eased.
    shelter: [wgpu::TextureView; 2],
}

pub(crate) struct Chain {
    /// pipeline.cpp:474: a new size keeps the 1x1 sky average and shelter.
    pub(crate) keep_world: bool,
    gpu: Gpu,
    targets: Option<Targets>,
    state: regs::RegState,
    sky_index: usize,
    sky_valid: bool,
    noise: Option<wgpu::TextureView>,
    cloud_index: usize,
    cloud_valid: bool,
    /// The realistic clouds, per split screen view.
    cloud_views: Vec<Option<CloudView>>,
    spill_index: usize,
    spill_valid: bool,
    neon: Option<((u32, u32), [wgpu::TextureView; 3])>,
    lamps: Option<Lamps>,
    neon_index: usize,
    neon_valid: bool,
    gi_index: usize,
    gi_valid: bool,
    height: height::Height,
    last_time: Option<f32>,
    /// The frame's step (`postDt`) and whether the height map is valid (`heightMap && m_heightValid`), for the
    /// weather after the packs.
    dt: f32,
    height_valid: bool,
    shelter_index: usize,
    shelter_valid: bool,
    rain: Option<rain::Rain>,
    /// `m_taa[2]` (F16, z in alpha), `m_taaIndex`, `m_taaValid`, `m_prevJitter` (pipeline.cpp:4347, 4416-4438).
    taa: Option<((u32, u32), [wgpu::TextureView; 2])>,
    taa_index: usize,
    taa_valid: bool,
    prev_jitter: [f32; 2],
    /// TAA ran in the last encoded frame (TMVS `g_lastFrameShaded` for the jitter, plugin.cpp:6506).
    taa_ran: bool,
    /// `m_focus` (pipeline.cpp:309): the packs' `focus` input and the frame's new value.
    focus: Option<[wgpu::TextureView; 2]>,
    focus_valid: bool,
    /// `m_hdr2` (pipeline.cpp:4109), made with the first motion blur.
    hdr2: Option<((u32, u32), wgpu::TextureView)>,
    /// `m_waterAtlas` (pipeline.cpp:2638), made with the first splash.
    water_atlas: Option<wgpu::TextureView>,
    probe: water::Probe,
    headlights: headlights::Headlights,
    trail: trail::Trail,
    /// The trail's coverage (TMVS: `m_hdr`'s alpha above 1), made while the trail and TAA run; whether the frame drew it.
    trail_mask: Option<((u32, u32), wgpu::TextureView)>,
    trail_masked: bool,
    water_read: Option<WaterRead>,
}

/// `m_waterLevel[2]` (2x1 A32B32G32R32F) and `m_waterRead` (pipeline.cpp:4519-4534): PS_WaterLevel's result read back
/// a few frames later.
struct WaterRead {
    targets: [(wgpu::Texture, wgpu::TextureView); 2],
    index: usize,
    buf: wgpu::Buffer,
    /// Frame the copy was queued in; the map is asked for two frames later (the copy was submitted by then).
    queued: Option<u32>,
    mapped: Option<std::sync::Arc<std::sync::atomic::AtomicU8>>,
}

impl Chain {
    /// pipeline.cpp:4457: the car may splash (WaterSplash, a water height and the car known).
    pub(crate) fn splashing(&self, s: &TmvsValues, inp: &FrameIn) -> bool {
        s.get("WaterSplash") > 0.0
            && (inp.water[2] > 0.5 || (inp.water[2] >= 0.0 && self.state.sea.is_some()))
            && (inp.car.is_some() || inp.splash_test > 0)
    }

    /// pipeline.cpp:4485-4535 (`measureSeaLevel`): read a finished probe, then every 15th frame (4th with the car's
    /// tyres within 4 m of the water) sum the water material on screen and around the car.
    fn measure_sea_level(&mut self, device: &crate::dev::Dev, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, inp: &FrameIn, nd: &wgpu::TextureView, mat: &wgpu::TextureView) {
        use std::sync::atomic::{AtomicU8, Ordering};
        let frame = self.state.frame;
        let r = self.water_read.get_or_insert_with(|| {
            let make = |label| {
                let tex = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width: 2, height: 1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba32Float,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                });
                let view = tex.create_view(&Default::default());
                (tex, view)
            };
            WaterRead {
                targets: [make("tmvs-water-level-0"), make("tmvs-water-level-1")],
                index: 0,
                buf: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("tmvs-water-read"),
                    size: 256,
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                }),
                queued: None,
                mapped: None,
            }
        });
        if let Some(flag) = &r.mapped {
            match flag.load(Ordering::Acquire) {
                1 => {
                    let both: Option<[f32; 8]> = match r.buf.slice(..32).get_mapped_range() {
                        Ok(data) => bytemuck::cast_slice::<u8, f32>(&data).try_into().ok(),
                        Err(_) => None,
                    };
                    r.buf.unmap();
                    r.mapped = None;
                    if let Some(both) = both {
                        self.probe.take(both);
                    }
                    self.state.sea = self.probe.sea;
                }
                2 => r.mapped = None,
                _ => {}
            }
        } else if let Some(q) = r.queued
            && frame.wrapping_sub(q) >= 2
        {
            let flag = std::sync::Arc::new(AtomicU8::new(0));
            let f = flag.clone();
            r.buf.slice(..32).map_async(wgpu::MapMode::Read, move |res| f.store(if res.is_ok() { 1 } else { 2 }, Ordering::Release));
            r.queued = None;
            r.mapped = Some(flag);
        }
        let r = self.water_read.as_mut().expect("made above");
        let bottom = inp.car.map(|c| c.position.y + c.up.y * c.wheels[3]);
        let level = bottom.and_then(|b| water::level_of(inp, self.state.sea, b));
        let car_probe = matches!((bottom, level), (Some(b), Some(l)) if (b - l).abs() < 4.0);
        if r.queued.is_none() && r.mapped.is_none() && frame % if car_probe { 4 } else { 15 } == 0 {
            r.index ^= 1;
            let (tex, view) = &r.targets[r.index];
            let car = inp.car.map_or(glam::Vec3::ZERO, |c| c.position);
            self.probe.probe_time = inp.time;
            let p = Pass::new("PS_WaterLevel", view, wgpu::TextureFormat::Rgba32Float)
                .s(0, nd)
                .s(1, mat)
                .p1([car.x, level.unwrap_or(0.0), car.z, if car_probe { 1.0 } else { 0.0 }]);
            self.gpu.run(device, queue, encoder, p);
            encoder.copy_texture_to_buffer(
                tex.as_image_copy(),
                wgpu::TexelCopyBufferInfo { buffer: &r.buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(256), rows_per_image: Some(1) } },
                wgpu::Extent3d { width: 2, height: 1, depth_or_array_layers: 1 },
            );
            r.queued = Some(frame);
        }
    }

    pub(crate) fn taa_ran(&self) -> bool {
        self.taa_ran
    }

    /// PS_TAA on the display image (pipeline.cpp:4414-4438), between the pack's after-scene passes: `src` and `dst`
    /// are its targets' raw views (display values, as TMVS's ldr targets hold them).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode_taa(
        &mut self,
        device: &crate::dev::Dev,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        s: &TmvsValues,
        inp: &FrameIn,
        materials: Option<&wgpu::TextureView>,
        src: &wgpu::TextureView,
        dst: &wgpu::TextureView,
        format: wgpu::TextureFormat,
    ) {
        let Some(t) = self.targets.take() else { return };
        if self.taa.as_ref().is_none_or(|(size, _)| *size != inp.size) {
            self.gpu.forget_views();
            let make = |n| make_view(device, n, inp.size, F16);
            self.taa = Some((inp.size, [make("tmvs-taa-0"), make("tmvs-taa-1")]));
            self.taa_valid = false;
        }
        let (_, taa) = self.taa.as_ref().expect("made above");
        let previous = self.taa_index;
        self.taa_index ^= 1;
        let raw = s.get("TAARawSamples") > 0.5;
        let g = &mut self.gpu;
        let black = g.black.clone();
        let entry = if self.taa_valid { "PS_TAA" } else { "PS_TAAReset" };
        let p = Pass::new(entry, &taa[self.taa_index], F16);
        let p = if inp.jitter != [0.0; 2] && !raw { p.l(0, src) } else { p.s(0, src) };
        // s3 alpha above 1 marks the neon trail (1 elsewhere: no effect).
        let trail = self.trail_mask.as_ref().filter(|_| self.trail_masked).map_or(&black, |(_, v)| v);
        // s4, u_Pass1.x/w: no game overlay in the scene image (our HUD is drawn after the packs).
        let p = p
            .l(1, &taa[previous])
            .s(2, &t.nd)
            .s(3, trail)
            .s(13, materials.unwrap_or(&black))
            .p0([inp.jitter[0], inp.jitter[1], self.prev_jitter[0], self.prev_jitter[1]])
            .p1([0.0, s.get("TAACrisp") * 0.25, if raw { 1.0 } else { 0.0 }, 0.0]);
        g.run(device, queue, encoder, p);
        g.run(device, queue, encoder, Pass::new("PS_TAAOut", dst, format).s(0, &taa[self.taa_index]));
        self.gpu.flush(queue);
        self.prev_jitter = inp.jitter;
        self.taa_valid = true;
        self.taa_ran = true;
        self.targets = Some(t);
    }

    /// Per-pass GPU timestamps on or off (needs `TIMESTAMP_QUERY`; stays off without it).
    pub(crate) fn set_timing(&mut self, device: &crate::dev::Dev, queue: &wgpu::Queue, on: bool) {
        if on != self.gpu.prof.is_some() {
            self.gpu.prof = if on { Profiler::new(device, queue) } else { None };
        }
    }

    /// Opens a frame's timestamps unless the renderer did (`timing_host`); the pack calls it before its passes and
    /// `timing_end` after them.
    pub(crate) fn timing_begin(&mut self, device: &crate::dev::Dev) {
        if let Some(p) = self.gpu.prof.as_mut().filter(|p| !p.open) {
            p.begin(device);
        }
    }

    /// Timestamp slots (begin, end = +1) for a renderer pass the chain asks for (label `host:<pass>`).
    pub(crate) fn timing_host(&mut self, device: &crate::dev::Dev, label: &str) -> Option<(wgpu::QuerySet, u32)> {
        self.timing_begin(device);
        let p = self.gpu.prof.as_mut()?;
        let w = p.pass(label)?;
        Some((w.query_set.clone(), w.beginning_of_pass_write_index?))
    }

    /// Timestamps for one of the pack's passes.
    pub(crate) fn timing_pass(&mut self, label: &str) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        self.gpu.prof.as_mut().and_then(|p| p.pass(label))
    }

    pub(crate) fn timing_end(&mut self, encoder: &mut wgpu::CommandEncoder) {
        if let Some(p) = self.gpu.prof.as_mut() {
            p.end(encoder);
        }
    }

    /// Averages since the last call; `None` while timing is off or unsupported.
    pub(crate) fn take_timings(&mut self) -> Option<Vec<PassTime>> {
        self.gpu.prof.as_mut().map(Profiler::take)
    }

    pub(crate) fn new(device: &crate::dev::Dev, queue: &wgpu::Queue) -> Chain {
        Chain { keep_world: false, gpu: Gpu::new(device, queue), targets: None, state: Default::default(), sky_index: 0, sky_valid: false, noise: None, cloud_index: 0, cloud_valid: false, cloud_views: Vec::new(), spill_index: 0, spill_valid: false, neon: None, neon_index: 0, neon_valid: false, lamps: None, gi_index: 0, gi_valid: false, height: Default::default(), last_time: None, dt: 0.0, height_valid: false, shelter_index: 0, shelter_valid: false, rain: None, taa: None, taa_index: 0, taa_valid: false, prev_jitter: [0.0; 2], taa_ran: false, focus: None, focus_valid: false, hdr2: None, water_atlas: None, probe: Default::default(), headlights: Default::default(), trail: Default::default(), trail_mask: None, trail_masked: false, water_read: None }
    }

    fn ensure(&mut self, device: &crate::dev::Dev, size: (u32, u32)) {
        if self.targets.as_ref().is_some_and(|t| t.size == size) {
            return;
        }
        self.gpu.forget_views();
        let half = (size.0.div_ceil(2), size.1.div_ceil(2));
        let quarter = (size.0.div_ceil(4), size.1.div_ceil(4));
        let mk = |l, s, f| make_view(device, l, s, f);
        let kept = self.targets.take().filter(|_| self.keep_world).map(|t| (t.sky_avg, t.shelter));
        let keep = kept.is_some();
        let (sky_avg, shelter) = kept.unwrap_or_else(|| {
            let one = |l| [mk(l, (1, 1), F16), mk(l, (1, 1), F16)];
            (one("tmvs-sky-avg"), one("tmvs-shelter"))
        });
        self.targets = Some(Targets {
            size,
            lin_z: mk("tmvs-linear-depth", size, R32),
            nd: mk("tmvs-nd", size, F16),
            nd_half: mk("tmvs-nd-half", half, F16),
            game: mk("tmvs-game", size, F16),
            sky: mk("tmvs-sky", size, F16),
            sky_blocks: mk("tmvs-sky-blocks", (size.0.div_ceil(4), size.1.div_ceil(4)), wgpu::TextureFormat::Rg8Unorm),
            sky_tiles: mk("tmvs-sky-tiles", (size.0.div_ceil(4), size.1.div_ceil(4)), wgpu::TextureFormat::R8Unorm),
            sky_env: mk("tmvs-sky-env", (512, 512), F16),
            aurora: mk("tmvs-aurora-half", half, F16),
            sky_avg,
            clouds: [mk("tmvs-clouds", half, F16), mk("tmvs-clouds", half, F16)],
            reflect: [mk("tmvs-reflect", half, F16), mk("tmvs-reflect-soft", half, F16)],
            lit: [0, 1, 2, 3].map(|_| mk("tmvs-lit", size, F16)),
            occlusion: [mk("tmvs-occlusion", half, wgpu::TextureFormat::Rgba8Unorm), mk("tmvs-occlusion-tmp", half, wgpu::TextureFormat::Rgba8Unorm)],
            gi: [mk("tmvs-gi", quarter, F16), mk("tmvs-gi", quarter, F16)],
            gi_hist: [mk("tmvs-gi-history", quarter, F16), mk("tmvs-gi-history", quarter, F16)],
            added: mk("tmvs-added", size, F16),
            spill_src: mk("tmvs-spill-source", size, F16),
            spill: [mk("tmvs-spill", quarter, F16), mk("tmvs-spill", quarter, F16)],
            spill_hist: [mk("tmvs-spill-history", quarter, F16), mk("tmvs-spill-history", quarter, F16)],
            rays: mk("tmvs-rays", half, F16),
            shafts: [mk("tmvs-shafts", half, F16), mk("tmvs-shafts", half, F16)],
            shelter,
        });
        self.shelter_valid &= keep;
        self.sky_valid &= keep;
        self.cloud_valid = false;
        self.spill_valid = false;
        self.gi_valid = false;
    }

    /// The chain stops for now: its images go, its pipelines stay, and the next frame starts without history.
    pub(crate) fn rest(&mut self) {
        self.targets = None;
        self.neon = None;
        self.neon_valid = false;
        self.taa = None;
        self.taa_valid = false;
        self.taa_ran = false;
        self.lamps = None;
        self.hdr2 = None;
        self.trail.reset();
        self.trail_mask = None;
        self.trail_masked = false;
        self.focus_valid = false;
        self.last_time = None;
        self.state.prev = None;
        self.height.forget();
        self.gpu.forget_views();
    }

    /// pipeline.cpp:1197-1218 (`ensureCloudNoise`): 64^3, one mip, wrap + linear (the wrap sampler).
    fn cloud_noise(&mut self, device: &crate::dev::Dev, queue: &wgpu::Queue) -> wgpu::TextureView {
        if let Some(v) = &self.noise {
            return v.clone();
        }
        const N: u32 = crate::skyclouds::NOISE;
        let t = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("tmvs-cloud-noise"),
            size: wgpu::Extent3d { width: N, height: N, depth_or_array_layers: N },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &t, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            &device.once("cloud-noise", || crate::skyclouds::volume().to_vec()),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(N * 4), rows_per_image: Some(N) },
            t.size(),
        );
        let v = t.create_view(&Default::default());
        self.noise = Some(v.clone());
        v
    }

    /// The chain for a frame: reads the hdr scene (`hdr_in`, linear light) and the raw depth (R32F copy of the main
    /// pass's reversed depth), writes the lit frame into `hdr_out`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode(
        &mut self,
        device: &crate::dev::Dev,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        s: &TmvsValues,
        host: &tmf_shaderpack::HostParams,
        inp: &FrameIn,
        hdr_in: &wgpu::TextureView,
        added_in: Option<&wgpu::TextureView>,
        casters: Option<&CasterMaps>,
        materials_in: Option<&wgpu::TextureView>,
        raw_depth: &wgpu::TextureView,
        hdr_out: &wgpu::TextureView,
        capture: Option<&capture::CaptureGpu>,
    ) {
        let raw_depth = capture.map_or(raw_depth, |c| &c.raw_z);
        let added_in = capture.map_or(added_in, |c| c.added.as_ref());
        let materials_in = capture.map_or(materials_in, |c| c.materials.as_ref());
        let inp = &FrameIn { engine: added_in.is_some(), materials: materials_in.is_some(), ..*inp };
        let engine = inp.engine;
        self.ensure(device, inp.size);
        let mut regs = regs::frame_regs(s, inp, &mut self.state, host.ao.unwrap_or(0.0), host.shafts.unwrap_or(0.0), host.shaft_decay.unwrap_or(0.99));
        // R32F/RG32F maps bound to the filtered slots need FLOAT32_FILTERABLE; without it no height map (TMVS point
        // samples them there: pipeline.cpp:965, 1135).
        let maps_ok = device.features().contains(wgpu::Features::FLOAT32_FILTERABLE);
        self.height.set_photo(inp.photo);
        let shadows = self.height.plan(s, &mut regs, inp.cam, self.state.frame, maps_ok, casters);
        // The light in the air comes through the clouds, too.
        if let Some(sun) = regs::sun_direction(s, inp.sun_dir).filter(|_| regs::real_clouds(s) && !inp.painted_sky) {
            let (layer, wind) = regs::cloud_layer(s, Some(sun), inp.time);
            regs[37][0] *= 0.35 + 0.65 * layer.sun_through(inp.cam, sun.normalize_or_zero(), wind);
        }
        let mut real = if regs[62][0] > 0.5 {
            self.cloud_views.resize_with(self.cloud_views.len().max(inp.trail.view + 1), || None);
            let mut c = self.cloud_views[inp.trail.view].take().filter(|c| c.size == inp.size).unwrap_or_else(|| {
                self.gpu.forget_views();
                CloudView::new(device, inp.size)
            });
            let wind = regs[62][1];
            c.begin(inp, wind, &mut regs);
            Some(c)
        } else {
            self.cloud_views.clear();
            None
        };
        let headlights = self.headlights.constants(s, inp.time, inp.car);
        if let Some(c) = &headlights {
            regs[64..68].copy_from_slice(c);
        }
        self.gpu.weather = regs[23][1] > 0.0 || regs[23][2] > 0.0 || regs[39][0] > 0.0 || regs[39][1] > 0.0;
        queue.write_buffer(&self.gpu.regs_buf, 0, bytemuck::cast_slice(&regs));
        self.state.frame = self.state.frame.wrapping_add(1);
        let dt = self.last_time.map_or(0.0, |l| (inp.time - l).max(0.0));
        self.last_time = Some(inp.time);
        // TAA not run in a frame: its history is stale (pipeline.cpp:4439-4441); the pack runs it after this.
        if !self.taa_ran {
            self.taa_valid = false;
        }
        self.taa_ran = false;
        self.dt = dt;
        self.height_valid = shadows.height;
        self.gpu.k = 0;
        let noise = (regs[26][0] > 0.0).then(|| self.cloud_noise(device, queue));
        let t = self.targets.take().expect("ensured");
        // m_neon (A8R8G8B8) and m_neonHistory (pipeline.cpp:3744-3765), only while the neon pass runs.
        let neon_pass = regs::neon_pass(s, inp);
        if !neon_pass {
            if self.neon.take().is_some() {
                self.gpu.forget_views();
            }
            self.neon_valid = false;
        } else if self.neon.as_ref().is_none_or(|n| n.0 != t.size) {
            self.gpu.forget_views();
            let mk = |l, f| make_view(device, l, t.size, f);
            self.neon = Some((t.size, [mk("tmvs-neon", wgpu::TextureFormat::Rgba8Unorm), mk("tmvs-neon-history-0", F16), mk("tmvs-neon-history-1", F16)]));
            self.neon_valid = false;
        }
        let neon = self.neon.take();
        let white = self.gpu.white.clone();
        let g = &mut self.gpu;
        let (w, h) = t.size;
        // 1. Geometry reconstruction (pipeline.cpp:3393-3403).
        g.run(device, queue, encoder, Pass::new("PS_LinearDepth", &t.lin_z, R32).s(S_RAW_Z, raw_depth));
        g.run(device, queue, encoder, Pass::new("PS_Prepare", &t.nd, F16).s(S_LIN_Z, &t.lin_z));
        g.run(device, queue, encoder, Pass::new("PS_DownsampleND", &t.nd_half, F16).s(0, &t.nd).p0([1.0 / w as f32, 1.0 / h as f32, 0.0, 0.0]));
        // 1a. The sea the game reports no height for, and the water around the car, from the water material
        // (pipeline.cpp:3467).
        if let Some(m) = materials_in.filter(|_| s.get("WaterSurfaces") > 0.0 && inp.water[2] >= 0.0 && capture.is_none()) {
            self.measure_sea_level(device, queue, encoder, inp, &t.nd, m);
        }
        let g = &mut self.gpu;
        // 1b. Height map, light grid, shadow heights (pipeline.cpp:3473-3520).
        self.height.encode(g, device, queue, encoder, &shadows, &t.lin_z, t.size, &regs);
        // The game's image the lighting pass starts from (host step, prep.wgsl).
        let black_in = g.black.clone();
        if let Some(c) = capture {
            let added = c.added.as_ref().unwrap_or(&black_in);
            g.run(device, queue, encoder, Pass::new("PS_CaptureImage", &t.game, F16).mrt(&[&t.game, &t.added], F16).s(0, &c.game).s(1, added));
        } else if let Some(a) = added_in {
            let linear = if inp.linear_target { 1.0 } else { 0.0 };
            g.run(device, queue, encoder, Pass::new("PS_GameImageAdded", &t.game, F16).mrt(&[&t.game, &t.added], F16).s(0, hdr_in).s(1, a).p0([linear, 0.0, 0.0, 0.0]));
        } else {
            g.run(device, queue, encoder, Pass::new("PS_GameImage", &t.game, F16).s(0, hdr_in));
        }

        let black = g.black.clone();
        let (hw, hh) = (w.div_ceil(2), h.div_ceil(2));
        let quality = (s.get("Quality") as i32).clamp(0, 2) as usize;
        // 2. AO and sun shadows at half resolution, bilateral blur (pipeline.cpp:3523-3586). AOStrength is the pack's
        // host `ao` (tmvs-needs H8). s5: the material mask (the car), black without it.
        let mat = materials_in.unwrap_or(&black);
        let near = casters.and_then(|c| c.near.as_ref()).filter(|_| shadows.casters).map_or(&black, |m| &m.view);
        let far = casters.and_then(|c| c.far.as_ref()).filter(|_| shadows.casters).map_or(&black, |m| &m.view);
        let long = if shadows.grid { self.height.grid() } else { self.height.map().filter(|_| shadows.long) };
        let debug = debug_view(s);
        let occlusion = if host.ao.unwrap_or(0.0) > 0.0 || s.get("ShadowStrength") > 0.0 || matches!(debug, 3 | 4 | 7) {
            let mut p = Pass::new("PS_OcclusionShadow", &t.occlusion[0], wgpu::TextureFormat::Rgba8Unorm).s(0, &t.nd_half).s(1, &t.nd).s(3, near).s(4, far).s(5, mat);
            if let Some(v) = long {
                p = p.l(2, v);
            }
            g.run(device, queue, encoder, p);
            let blur = |src, dst, p0| Pass::new("PS_BilateralBlur", dst, wgpu::TextureFormat::Rgba8Unorm).s(0, src).s(1, &t.nd_half).p0(p0);
            g.run(device, queue, encoder, blur(&t.occlusion[0], &t.occlusion[1], [1.0 / hw as f32, 0.0, 0.0, 0.0]));
            g.run(device, queue, encoder, blur(&t.occlusion[1], &t.occlusion[0], [0.0, 1.0 / hh as f32, 0.0, 0.0]));
            &t.occlusion[0]
        } else {
            &white
        };
        // 2b. Volumetric light: the view rays through the haze at half resolution (pipeline.cpp:3591-3617).
        let rays = match self.height.shadow_heights().filter(|_| shadows.volume) {
            Some(heights) => {
                g.run(
                    device,
                    queue,
                    encoder,
                    Pass::new("PS_Volumetric", &t.rays, F16).s(0, &t.nd_half).s(1, heights).s(3, near).s(4, far).p0([[8.0, 12.0, 16.0][quality], 0.0, 0.0, 0.0]),
                );
                &t.rays
            }
            None => &black,
        };
        // 2c. One-bounce global illumination (pipeline.cpp:3618-3649).
        let gi = if s.get("GlobalIllumination") > 0.0 {
            let (qw, qh) = (w.div_ceil(4), h.div_ceil(4));
            let taa = s.get("TAA") > 0.5;
            let frame = (self.state.frame % 64) as f32;
            g.run(
                device,
                queue,
                encoder,
                Pass::new("PS_GI", &t.gi[0], F16).s(0, &t.nd_half).l(1, &t.game).p0([[4.0, 6.0, 8.0][quality], 10.0, frame, if taa { 0.0 } else { 1.0 }]),
            );
            g.run(device, queue, encoder, Pass::new("PS_BilateralBlur", &t.gi[1], F16).s(0, &t.gi[0]).s(1, &t.nd_half).p0([1.0 / qw as f32, 0.0, 0.0, 0.0]));
            g.run(device, queue, encoder, Pass::new("PS_BilateralBlur", &t.gi[0], F16).s(0, &t.gi[1]).s(1, &t.nd_half).p0([0.0, 1.0 / qh as f32, 0.0, 0.0]));
            let previous = self.gi_index;
            self.gi_index ^= 1;
            g.run(
                device,
                queue,
                encoder,
                Pass::new("PS_GITemporal", &t.gi_hist[self.gi_index], F16)
                    .s(0, &t.gi[0])
                    .l(1, &t.gi_hist[previous])
                    .s(2, &t.nd_half)
                    .p0([if self.gi_valid { 1.0 } else { 0.0 }, if taa { 0.0 } else { 1.0 }, 0.0, 0.0]),
            );
            self.gi_valid = true;
            &t.gi_hist[self.gi_index]
        } else {
            self.gi_valid = false;
            &black
        };

        // 3. Custom sky (pipeline.cpp:3655-3684) and the sky average (3690-3700).
        let sky_mode = s.get("SkyMode") as i32;
        let mut sky_env = false;
        if sky_mode > 0 {
            let mode = sky_mode.clamp(1, 5);
            let entry = ["PS_SkyClear", "PS_SkyStars", "PS_SkyBlackHole", "PS_SkyAurora", "PS_SkyRing"][(mode - 1) as usize];
            let (hw, hh) = (w.div_ceil(2), h.div_ceil(2));
            let half = [hw as f32, hh as f32, 1.0 / hw as f32, 1.0 / hh as f32];
            g.run(device, queue, encoder, Pass::new("PS_SkyBlocks", &t.sky_blocks, wgpu::TextureFormat::Rg8Unorm).s(0, &t.nd));
            g.run(device, queue, encoder, Pass::new("PS_SkyTiles", &t.sky_tiles, wgpu::TextureFormat::R8Unorm).s(0, &t.sky_blocks));
            if mode == 4 {
                // pipeline.cpp:3656-3666 (slices per quality 16/26/40).
                let slices = [16.0, 26.0, 40.0][(s.get("Quality") as i32).clamp(0, 2) as usize];
                g.run(device, queue, encoder, Pass::new("PS_AuroraHalf", &t.aurora, F16).s(0, &t.nd).s(2, &t.game).p0([slices, 0.0, 1.0 / w as f32, 1.0 / h as f32]));
            }
            g.run(device, queue, encoder, Pass::new(entry, &t.sky, F16).s(0, &t.nd).s(1, &t.aurora).s(2, &t.game).s(3, &t.sky_tiles).p0(half));
            sky_env = mode != 5 && (s.get("Wetness") > 0.0 || s.get("Reflections") > 0.0 || s.get("WaterSurfaces") > 0.0);
            if sky_env {
                g.run(device, queue, encoder, Pass::new(entry, &t.sky_env, F16).label("sky-env").s(0, &t.nd).s(1, &t.aurora).s(2, &t.game).p0(half).p1([1.0, 0.0, 0.0, 0.0]));
            }
        }
        // Unbound in TMVS: (0, 0, 0, 1), "the plain sky colours" (pipeline.cpp:3880).
        let env = if sky_env { &t.sky_env } else { &black };
        let sky = if sky_mode > 0 { &t.sky } else { &black };
        // A large photo's tile keeps the haze colour (pipeline.cpp:3689).
        if !(inp.freeze && self.sky_valid) {
            let previous = self.sky_index;
            self.sky_index ^= 1;
            let first = !self.sky_valid;
            let last_clouds = match &real {
                Some(c) if !c.fresh => c.image(),
                None if self.cloud_valid => &t.clouds[self.cloud_index],
                _ => &black,
            };
            g.run(
                device,
                queue,
                encoder,
                Pass::new("PS_SkyAverage", &t.sky_avg[self.sky_index], F16)
                    .s(0, &t.game)
                    .s(1, &t.nd)
                    .s(2, sky)
                    .s(3, &t.sky_avg[previous])
                    .l(6, last_clouds)
                    .p0([1.0 - (-dt / 0.4).exp(), if first { 1.0 } else { 0.0 }, 0.0, 0.0]),
            );
            self.sky_valid = true;
        }
        let sky_avg = &t.sky_avg[self.sky_index];

        // Volumetric clouds with history (pipeline.cpp:3701-3737).
        let clouds = if let Some(noise) = &noise {
            if let Some(c) = &mut real {
                // The aurora's image is free: it needs a SkyMode, which has no realistic clouds. A tile of a large photo
                // has no frames to spread the march over.
                c.run(g, device, queue, encoder, sky_avg, noise, &t.aurora, inp.freeze);
                self.cloud_valid = false;
                c.image()
            } else {
                let previous = self.cloud_index;
                self.cloud_index ^= 1;
                let share = if self.cloud_valid { 0.1 } else { 1.0 };
                g.run(
                    device,
                    queue,
                    encoder,
                    Pass::new("PS_Clouds", &t.clouds[self.cloud_index], F16)
                        .s(4, sky_avg)
                        .l(5, &t.clouds[previous])
                        .s(S_NOISE, noise)
                        .p0([share, (self.state.frame % 64) as f32, 0.0, 0.0]),
                );
                self.cloud_valid = true;
                &t.clouds[self.cloud_index]
            }
        } else {
            self.cloud_valid = false;
            &black
        };

        // The neon strips by their material, by how much of a strip each pixel covers, over frames
        // (pipeline.cpp:3743-3767).
        let neon_source = neon.as_ref().map(|(_, n)| {
            g.run(device, queue, encoder, Pass::new("PS_NeonGlow", &n[0], wgpu::TextureFormat::Rgba8Unorm).s(0, &t.game).s(1, &t.nd).s(13, mat).s(14, &t.added));
            let previous = self.neon_index;
            self.neon_index ^= 1;
            g.run(
                device,
                queue,
                encoder,
                Pass::new("PS_NeonTemporal", &n[1 + self.neon_index], F16)
                    .s(0, &n[0])
                    .l(1, &n[1 + previous])
                    .s(2, &t.nd)
                    .p0([if self.neon_valid { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0]),
            );
            self.neon_valid = true;
            &n[1 + self.neon_index]
        });

        // Screen-space reflections (pipeline.cpp:3769-3784; Pass0.x WaterFarReflections, :3778).
        let reflect = if s.get("Wetness") > 0.0 || s.get("Reflections") > 0.0 || s.get("WaterSurfaces") > 0.0 {
            let (hw, hh) = (w.div_ceil(2), h.div_ceil(2));
            g.run(device, queue, encoder, Pass::new("PS_Reflect", &t.reflect[0], F16).l(0, &t.game).s(1, &t.nd).s(2, &t.nd_half).s(13, mat).p0([f32::from(u8::from(s.get("WaterFarReflections") > 0.5)), 0.0, 0.0, 0.0]));
            g.run(
                device,
                queue,
                encoder,
                Pass::new("PS_ReflectFilter", &t.reflect[1], F16).s(0, &t.reflect[0]).p0([0.0, 0.0, 1.0 / hw as f32, 1.0 / hh as f32]),
            );
            &t.reflect[1]
        } else {
            &black
        };

        // Neon light spill (pipeline.cpp:3786-3836); `in.color` and `in.hdr` are both the game image here. No camera
        // cut detection: the history is dropped only when the chain restarts.
        let added = if engine { &t.added } else { &black };
        let neon_glow = s.get("BorderGlow") * 0.8;
        let spill = if s.get("NeonLight") > 0.0 {
            let (qw, qh) = (w.div_ceil(4), h.div_ceil(4));
            if s.get("Quality") as i32 >= 2 {
                let mut p = match &neon_source {
                    Some(n) => Pass::new("PS_SpillSourceNeon", &t.spill_src, F16).s(2, n).p0([neon_glow, 0.0, 0.0, 0.0]),
                    None => Pass::new(if engine { "PS_SpillSourceEngine" } else { "PS_SpillSource" }, &t.spill_src, F16),
                };
                p = p.l(0, &t.game).s(1, &t.nd).s(13, mat).l(14, added);
                g.run(device, queue, encoder, p);
                g.run(device, queue, encoder, Pass::new("PS_SpillDownSource", &t.spill[0], F16).l(0, &t.spill_src).s(1, &t.nd));
            } else {
                let entry = if engine { "PS_SpillDownEngine" } else { "PS_SpillDown" };
                g.run(device, queue, encoder, Pass::new(entry, &t.spill[0], F16).l(0, &t.game).s(1, &t.nd).s(13, mat).l(14, added));
            }
            g.run(device, queue, encoder, Pass::new("PS_SpillBlur", &t.spill[1], F16).l(0, &t.spill[0]).p0([1.0 / qw as f32, 0.0, 0.0, 0.0]));
            g.run(device, queue, encoder, Pass::new("PS_SpillBlur", &t.spill[0], F16).l(0, &t.spill[1]).p0([0.0, 1.0 / qh as f32, 0.0, 0.0]));
            let previous = self.spill_index;
            self.spill_index ^= 1;
            g.run(
                device,
                queue,
                encoder,
                Pass::new("PS_SpillTemporal", &t.spill_hist[self.spill_index], F16)
                    .s(0, &t.spill[0])
                    .l(1, &t.spill_hist[previous])
                    .p0([if self.spill_valid { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0]),
            );
            self.spill_valid = true;
            &t.spill_hist[self.spill_index]
        } else {
            self.spill_valid = false;
            &black
        };

        // 5. The lighting: surface pass A into the four lit targets, then the composite (pipeline.cpp:3888-3906).
        let (surface_entry, lighting_entry) = if engine { ("PS_LightSurfaceEngine", "PS_LightingEngine") } else { ("PS_LightSurface", "PS_Lighting") };
        let lit: Vec<&wgpu::TextureView> = t.lit.iter().collect();
        g.run(
            device,
            queue,
            encoder,
            Pass::new(surface_entry, &t.lit[0], F16)
                .mrt(&lit, F16)
                .s(0, &t.game)
                .s(1, &t.nd)
                .s(2, occlusion)
                .s(3, &t.nd_half)
                .s(4, sky_avg)
                .s(5, sky)
                .l(6, clouds)
                .l(7, env)
                .l(8, reflect)
                .l(9, spill)
                .l(10, rays)
                .s(11, gi)
                .s(13, mat)
                .s(14, added),
        );
        g.run(
            device,
            queue,
            encoder,
            Pass::new(lighting_entry, hdr_out, F16)
                .s(0, &t.game)
                .s(1, &t.nd)
                .s(2, &t.lit[0])
                .s(3, &t.nd_half)
                .s(4, sky_avg)
                .s(5, sky)
                .l(6, clouds)
                .l(7, env)
                .l(8, reflect)
                .s(9, &t.lit[1])
                .l(10, rays)
                .s(11, &t.lit[2])
                .s(13, &t.lit[3])
                .s(14, added),
        );
        // The neon strips' glow added to the lit image (pipeline.cpp:3916-3926).
        if let Some(n) = &neon_source {
            let mut p = Pass::new("PS_NeonAdd", hdr_out, F16).s(0, n).s(1, &t.nd).p0([neon_glow, 0.0, 0.0, 0.0]);
            p.blend = Blend::Add;
            g.run(device, queue, encoder, p);
        }
        self.neon = neon;

        // 4a. The car's headlights on the lit image (pipeline.cpp:3928-4010).
        if headlights.is_some() {
            let mut p = Pass::new("PS_Headlights", hdr_out, F16).s(0, &t.game).s(1, &t.nd);
            p.blend = Blend::Add;
            g.run(device, queue, encoder, p);
        }

        // 4b. The neon trail behind the car, into the HDR image so it blooms (pipeline.cpp:4012-4014).
        let mask = s.get("NeonTrail") > 0.0 && s.get("TAA") > 0.5;
        if mask != self.trail_mask.is_some() || self.trail_mask.as_ref().is_some_and(|(size, _)| *size != t.size) {
            g.forget_views();
            self.trail_mask = mask.then(|| (t.size, make_view(device, "tmvs-trail-mask", t.size, F16)));
        }
        self.trail_masked = self.trail.draw(g, device, queue, encoder, s, inp, &t.nd, hdr_out, self.trail_mask.as_ref().map(|(_, v)| v));

        // 5. The depth of field's focus (pipeline.cpp:533-550, 4117-4127). One view stays the packs' input, so the new
        // value is copied back (TMVS swaps two). No held car position (photo mode, plugin.cpp:6112).
        if let Some([focus, new]) = self.focus.as_ref().filter(|_| !(inp.freeze && self.focus_valid)) {
            let car = inp.car.filter(|_| inp.focus_point.is_none() && s.get("DofAutofocus") > 0.5 && s.get("FocusDistance") <= 0.0);
            let reset = if self.focus_valid { 0.0 } else { 1.0 };
            let at = inp.focus_point.unwrap_or([-1.0; 2]);
            let p = Pass::new("PS_Focus", new, R32)
                .s(0, &t.nd)
                .s(S_LIN_Z, focus)
                .p0([1.0 - (-dt * 4.0).exp(), reset, at[0], at[1]])
                .p1(car.map_or([0.0; 4], |c| c.position.extend(1.0).to_array()));
            g.run(device, queue, encoder, p);
            g.run(device, queue, encoder, Pass::new("PS_CopyFocus", focus, R32).s(S_LIN_Z, new));
            self.focus_valid = true;
        }

        // 5b. Motion blur (pipeline.cpp:4095-4156): PS_Cinematic without its depth of field (u_Cine.y 0, the pack's
        // dof passes do it), back into `hdr_out` for the shafts and the packs.
        if regs[24][0] > 0.0 && regs[34][1] > 0.5 {
            if self.hdr2.as_ref().is_none_or(|(size, _)| *size != t.size) {
                g.forget_views();
                self.hdr2 = Some((t.size, make_view(device, "tmvs-hdr2", t.size, F16)));
            }
            let hdr2 = &self.hdr2.as_ref().expect("made above").1;
            g.run(device, queue, encoder, Pass::new("PS_Cinematic", hdr2, F16).l(0, hdr_out).l(1, &black).s(2, &t.nd));
            g.run(device, queue, encoder, Pass::new("PS_CopyHdr", hdr_out, F16).s(0, hdr2));
        }

        // 6. Light shafts (pipeline.cpp:4159-4174), skipped while the sun is off screen; PS_Final's sum of them
        // (tmvs.hlsl:4803-4810) as a host step, the packs' final pass leaves them out. Deviation: they start from the
        // lit frame before the packs' cinematic pass (TMVS: after it), and the packs' bloom sees them.
        // Debug view 5 makes them always (4161).
        let shafts = regs[13][0] > 0.0 && regs[8][2] > 0.001 && regs[8][3] > 0.0;
        if shafts || debug == 5 {
            let decay = regs[13][1];
            g.run(device, queue, encoder, Pass::new("PS_RayMask", &t.shafts[0], F16).l(0, hdr_out).s(1, &t.nd));
            g.run(device, queue, encoder, Pass::new("PS_RayBlur", &t.shafts[1], F16).l(0, &t.shafts[0]).p0([1.0, decay, 0.0, 0.0]));
            g.run(device, queue, encoder, Pass::new("PS_RayBlur", &t.shafts[0], F16).l(0, &t.shafts[1]).p0([0.3, decay, 0.0, 0.0]));
            if shafts {
                let mut p = Pass::new("PS_RayAdd", hdr_out, F16).l(0, &t.shafts[0]).s(1, &t.nd);
                p.blend = Blend::Add;
                g.run(device, queue, encoder, p);
            }
        }

        // 7b. Lamp glare and haze: the lamps' light at a quarter, its pyramid summed back up (pipeline.cpp:4201-4265).
        // The pack's final pass reads `lamps` (TMVS s10) and weights it (c33, lampScale).
        if let Some(l) = &self.lamps {
            if regs::lamp_light(s, inp) {
                g.run(device, queue, encoder, Pass::new("PS_LampSource", &l.source, F16).l(0, &t.game).s(1, &t.nd).l(14, &t.added));
                let mut above = (&l.source, l.source_size);
                for (v, size) in &l.down {
                    g.run(device, queue, encoder, Pass::new("PS_LampDown", v, F16).l(0, above.0).p0([1.0 / above.1 .0 as f32, 1.0 / above.1 .1 as f32, 0.0, 0.0]));
                    above = (v, *size);
                }
                for i in (0..LAMP_LEVELS - 1).rev() {
                    let lower = if i == LAMP_LEVELS - 2 { (&l.down[LAMP_LEVELS - 1].0, l.down[LAMP_LEVELS - 1].1) } else { (&l.up[i + 1], l.down[i + 1].1) };
                    let p0 = [1.0 / lower.1 .0 as f32, 1.0 / lower.1 .1 as f32, LAMP_GLARE_STEP, LAMP_HAZE_STEP];
                    g.run(device, queue, encoder, Pass::new("PS_LampUp", &l.up[i], F16).l(0, lower.0).l(1, &l.down[i].0).p0(p0));
                }
            } else {
                encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("tmvs-lamps-off"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &l.up[0],
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                    })],
                    ..Default::default()
                });
            }
        }
        // The roof over the camera, eased like the sky average: the lens dries off under a bridge (pipeline.cpp:4286-4301).
        let shelter = lens_weather(s) && shadows.height && s.get("WeatherShelter") > 0.5;
        match (shelter, self.height.map()) {
            (true, Some(map)) => {
                let previous = self.shelter_index;
                self.shelter_index ^= 1;
                let wind = s.get("Wind");
                let snow = s.get("Snow").min(1.5);
                let velocity = if s.get("Rain") > 0.0 { [2.5 + wind * 5.0, -9.0, 1.0 + wind * 2.0, 0.0] } else { [(1.0 + wind * 7.0) * snow, -1.1, (0.5 + wind * 3.0) * snow, 0.0] };
                let ceiling = self.height.ceiling().unwrap_or(&g.black_r32).clone();
                let p = Pass::new("PS_Shelter", &t.shelter[self.shelter_index], F16)
                    .s(0, map)
                    .s(1, &t.shelter[previous])
                    .s(2, &ceiling)
                    .p0([1.0 - (-dt / 0.8).exp(), if self.shelter_valid { 0.0 } else { 1.0 }, 0.0, 0.0])
                    .p1(velocity);
                g.run(device, queue, encoder, p);
                self.shelter_valid = true;
            }
            _ => self.shelter_valid = false,
        }
        if let Some(c) = real {
            self.cloud_views[inp.trail.view] = Some(c);
        }
        self.gpu.flush(queue);
        self.targets = Some(t);
    }

    /// The weather on the finished image, after the packs (pipeline.cpp:4446-4463): PS_LensWeather (TMVS does it in
    /// PS_Copy or PS_Sharpen) from `src` into `dst`, then the rain particles onto `dst`. Both are raw (non-sRGB)
    /// views of `format`: TMVS draws into the 8-bit back buffer without sRGB conversion. Runs after `encode` in the
    /// same frame.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode_weather(
        &mut self,
        device: &crate::dev::Dev,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        s: &TmvsValues,
        inp: &FrameIn,
        src: &wgpu::TextureView,
        dst: &wgpu::TextureView,
        format: wgpu::TextureFormat,
    ) {
        let Some(t) = self.targets.take() else { return };
        let wanted = rain::wanted(s, self.splashing(s, inp));
        if wanted && self.rain.is_none() {
            self.rain = Some(rain::Rain::new(device, queue, &self.gpu));
        }
        if s.get("WaterSplash") > 0.0 && self.water_atlas.is_none() {
            use wgpu::util::DeviceExt;
            let n = water::ATLAS_SIZE as u32;
            let tex = device.create_texture_with_data(
                queue,
                &wgpu::TextureDescriptor {
                    label: Some("tmvs-water-atlas"),
                    size: wgpu::Extent3d { width: n, height: n, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                &device.once("water-atlas", water::build_atlas),
            );
            self.water_atlas = Some(tex.create_view(&Default::default()));
        }
        let g = &mut self.gpu;
        let black = g.black.clone();
        let shelter = if self.shelter_valid { &t.shelter[self.shelter_index] } else { &black };
        g.run(device, queue, encoder, Pass::new("PS_LensWeather", dst, format).s(0, src).s(1, shelter));
        if let Some(r) = self.rain.as_mut().filter(|_| wanted) {
            let spill = (s.get("NeonLight") > 0.0 && self.spill_valid).then(|| &t.spill_hist[self.spill_index]);
            let height = self.height.map().filter(|_| self.height_valid);
            let i = rain::Inputs {
                nd: &t.nd,
                game: &t.game,
                sky_avg: &t.sky_avg[self.sky_index],
                spill,
                lin_z: &t.lin_z,
                height,
                ceiling: self.height.ceiling().filter(|_| self.height_valid),
                map: self.height.placement(),
                atlas: self.water_atlas.as_ref().unwrap_or(&black),
                probe: &self.probe,
            };
            r.draw(g, device, queue, encoder, s, inp, self.dt, self.height_valid, &i, dst, format);
        }
        self.gpu.flush(queue);
        self.targets = Some(t);
    }

    /// `DebugView`: the chain's buffer, or the materials over the finished image `src`, into `dst` (raw views of
    /// `format`), in place of the weather. Deviation: view 8 lies over the image after the pack's last pass (TMVS: in
    /// PS_Final). Runs after `encode` in the same frame.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode_debug(
        &mut self,
        device: &crate::dev::Dev,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        s: &TmvsValues,
        materials: Option<&wgpu::TextureView>,
        src: &wgpu::TextureView,
        dst: &wgpu::TextureView,
        format: wgpu::TextureFormat,
    ) {
        let Some(t) = &self.targets else { return };
        let g = &mut self.gpu;
        let black = g.black.clone();
        let p = Pass::new("PS_DebugView", dst, format)
            .s(0, src)
            .l(2, &t.shafts[0])
            .s(4, &t.nd)
            .l(5, &t.occlusion[0])
            .s(13, materials.unwrap_or(&black))
            .p0([debug_view(s) as f32, 0.0, 0.0, 0.0]);
        g.run(device, queue, encoder, p);
        g.flush(queue);
    }

    /// The lamp pyramid's top Up level for the packs' `lamps` input (TMVS `m_lampUp[0]`, an eighth of `size`), made on
    /// first use; while it exists the chain takes LampGlare's part out of the lamps' core (pipeline.cpp:3329).
    pub(crate) fn lamps_view(&mut self, device: &crate::dev::Dev, size: (u32, u32)) -> wgpu::TextureView {
        if self.lamps.as_ref().is_none_or(|l| l.size != size) {
            self.gpu.forget_views();
            self.lamps = Some(Lamps::new(device, size));
        }
        self.lamps.as_ref().expect("made above").up[0].clone()
    }

    /// TMVS's focus distance for the packs' `focus` input, made on first use; while it exists the chain measures it.
    pub(crate) fn focus_view(&mut self, device: &crate::dev::Dev) -> wgpu::TextureView {
        let f = self.focus.get_or_insert_with(|| ["tmvs-focus", "tmvs-focus-new"].map(|l| make_view(device, l, (1, 1), R32)));
        f[0].clone()
    }

    pub(crate) fn drop_focus(&mut self) {
        self.focus_valid = false;
        if self.focus.take().is_some() {
            self.gpu.forget_views();
        }
    }

    pub(crate) fn drop_lamps(&mut self) {
        if self.lamps.take().is_some() {
            self.gpu.forget_views();
        }
    }
}

/// pipeline.h:490: an eighth down to 1/128 of the resolution.
const LAMP_LEVELS: usize = 5;
/// pipeline.cpp:4246: weight of each wider level against the one above it.
const LAMP_GLARE_STEP: f32 = 1.2;
const LAMP_HAZE_STEP: f32 = 1.0;

/// `m_lampSource`, `m_lampDown`, `m_lampUp` (pipeline.h:596-599), A16B16G16R16F.
struct Lamps {
    size: (u32, u32),
    source: wgpu::TextureView,
    source_size: (u32, u32),
    down: Vec<(wgpu::TextureView, (u32, u32))>,
    up: Vec<wgpu::TextureView>,
}

impl Lamps {
    /// pipeline.cpp:4209-4216.
    fn new(device: &crate::dev::Dev, size: (u32, u32)) -> Lamps {
        let (mut lw, mut lh) = (size.0.div_ceil(4), size.1.div_ceil(4));
        let source_size = (lw, lh);
        let source = make_view(device, "tmvs-lamp-source", source_size, F16);
        let (mut down, mut up) = (Vec::new(), Vec::new());
        for i in 0..LAMP_LEVELS {
            lw = if lw > 3 { lw.div_ceil(2) } else { 2 };
            lh = if lh > 3 { lh.div_ceil(2) } else { 2 };
            down.push((make_view(device, "tmvs-lamp-down", (lw, lh), F16), (lw, lh)));
            if i < LAMP_LEVELS - 1 {
                up.push(make_view(device, "tmvs-lamp-up", (lw, lh), F16));
            }
        }
        Lamps { size, source, source_size, down, up }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn half_float(v: u16) -> f32 {
        let (e, m) = (i32::from(v >> 10 & 31), f32::from(v & 1023) / 1024.0);
        let a = if e == 0 { m * 2f32.powi(-14) } else { (1.0 + m) * 2f32.powi(e - 15) };
        if v >> 15 == 1 { -a } else { a }
    }

    fn camera(cam: Vec3, yaw: f32, time: f32, size: (u32, u32)) -> FrameIn {
        let rz = Mat4::from_cols(glam::Vec4::X, glam::Vec4::Y, glam::Vec4::new(0.0, 0.0, -1.0, 0.0), glam::Vec4::new(0.0, 0.0, 1.0, 1.0));
        FrameIn {
            view: glam::camera::rh::view::look_at_mat4(cam, cam + Vec3::new(yaw.sin(), 0.35, yaw.cos()), Vec3::Y),
            proj: rz * glam::camera::rh::proj::directx::perspective(1.0, 16.0 / 9.0, 0.5, 6000.0),
            cam,
            size,
            time,
            sun_dir: Some(Vec3::new(0.5, 0.6, 0.6).normalize()),
            moon_replaced: false,
            sun_color: [1.0; 3],
            water: [0.0; 3],
            photo: false,
            freeze: false,
            focus_point: None,
            engine: false,
            linear_target: true,
            materials: false,
            lamps: false,
            car: None,
            jitter: [0.0; 2],
            cinematic: false,
            splash_test: 0,
            supersampled: false,
            painted_sky: false,
            trail: Default::default(),
        }
    }

    #[test]
    fn a_cut_starts_the_clouds_anew() {
        // Frames a second, speed (m/s), turn (degrees a second).
        for (rate, speed, turn) in [(60.0, 100.0, 60.0), (30.0, 140.0, 180.0), (300.0, 20.0, 360.0)] {
            let at = |t: f32| camera(Vec3::new(t * speed, 20.0, 0.0), (t * turn).to_radians(), t, (64, 36));
            let mut last = None;
            for f in 0..60 {
                let now = CloudCamera::new(&at(f as f32 / rate), 0.0, last.as_ref());
                // The second one starts to move from nothing.
                assert!(f < 2 || !now.cut(&last.unwrap()), "{rate} {speed} {turn}: frame {f}");
                last = Some(now);
            }
            let (last, next) = (last.unwrap(), at(60.0 / rate));
            let cut = |inp: FrameIn| CloudCamera::new(&inp, 0.0, Some(&last)).cut(&last);
            assert!(cut(FrameIn { cam: next.cam + Vec3::new(0.0, 1.5, 1.5), ..next }), "the next camera of the car");
            assert!(cut(camera(next.cam, 2.0 + (60.0 / rate * turn).to_radians(), next.time, (64, 36))), "a look back");
            assert!(cut(FrameIn { time: next.time + 1.0, ..next }) && cut(FrameIn { time: next.time - 1.0, ..next }));
            for t in [trail::TrailIn { run: 1, ..Default::default() }, trail::TrailIn { respawns: 1, ..Default::default() }] {
                assert!(cut(FrameIn { trail: t, ..next }), "a restart or a respawn");
            }
            assert!(!cut(next));
        }
    }

    /// The clouds marched over four frames against all their pixels every frame, both to the mean of many marches in the
    /// last frame, in motion, turning and with two views by turns; the first picture after a cut is marched whole. Needs a
    /// GPU adapter, skips without one. `TMF_CLOUD_OUT`: a directory for the images.
    #[test]
    fn clouds_over_four_frames_are_as_good() {
        const SIZE: (u32, u32) = (1280, 720);
        let inst = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let Ok(adapter) = pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions::default())) else { return };
        let desc = wgpu::DeviceDescriptor { required_limits: adapter.limits(), ..Default::default() };
        let Ok((device, queue)) = pollster::block_on(adapter.request_device(&desc)) else { return };
        let device = crate::dev::Dev::open(&device, None);
        let mut s = TmvsValues::default();
        let on = [("VolumetricClouds", 0.5), ("CloudCoverage", 0.5), ("CloudHeight", 900.0), ("Quality", 2.0), ("Wind", 0.3)];
        let off = ["SkyMode", "Rain", "Snow", "SnowCover", "Lightning"].map(|k| (k, 0.0));
        for (k, v) in on.into_iter().chain(off) {
            s.set(k, [v, 0.0, 0.0, 0.0]);
        }
        assert!(regs::real_clouds(&s));
        let half = (SIZE.0 / 2, SIZE.1 / 2);
        let image = |v: &wgpu::TextureView| {
            let row = (half.0 * 8).next_multiple_of(256);
            let buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: u64::from(row * half.1),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut enc = device.create_command_encoder(&Default::default());
            let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(half.1) };
            let tex = v.texture();
            enc.copy_texture_to_buffer(tex.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &buf, layout }, tex.size());
            queue.submit(Some(enc.finish()));
            buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            let data = buf.slice(..).get_mapped_range().unwrap().to_vec();
            let lines = (0..half.1 as usize).map(|y| &data[y * row as usize..][..half.0 as usize * 8]);
            lines.flat_map(|l| bytemuck::cast_slice::<u8, u16>(l).iter().map(|v| half_float(*v)).collect::<Vec<_>>()).collect::<Vec<f32>>()
        };
        let mut chain = Chain::new(&device, &queue);
        let noise = chain.cloud_noise(&device, &queue);
        let (dark, spare) = (chain.gpu.black.clone(), make_view(&device, "spare", half, F16));
        let mut draw = |c: &mut CloudView, inp: &FrameIn, full: bool| {
            let mut r = regs::frame_regs(&s, inp, &mut chain.state, 0.0, 0.0, 0.99);
            let wind = r[62][1];
            c.begin(inp, wind, &mut r);
            queue.write_buffer(&chain.gpu.regs_buf, 0, bytemuck::cast_slice(&r));
            chain.gpu.k = 0;
            let mut enc = device.create_command_encoder(&Default::default());
            c.run(&mut chain.gpu, &device, &queue, &mut enc, &dark, &noise, &spare, full);
            chain.gpu.flush(&queue);
            queue.submit(Some(enc.finish()));
        };
        // Frames a second, speed (m/s), turn (degrees a second), views, may be how much worse than all pixels.
        let cases = [("drive", 140.0, 100.0, 60.0, 1), ("slow", 60.0, 100.0, 60.0, 1), ("spin", 60.0, 30.0, 300.0, 1), ("fast", 300.0, 100.0, 60.0, 1), ("two", 60.0, 100.0, 60.0, 2)];
        for (name, rate, speed, turn, views) in cases {
            const LAST: usize = 60;
            let at = |f: usize, k: usize| {
                let t = f as f32 / rate;
                camera(Vec3::new(t * speed, 20.0, k as f32 * 40.0), (t * turn + k as f32 * 150.0).to_radians(), 10.0 + t, SIZE)
            };
            let mut want = vec![0.0; (half.0 * half.1 * 4) as usize];
            for k in 0..64 {
                let mut c = CloudView::new(&device, SIZE);
                c.frame = k;
                draw(&mut c, &at(LAST, 0), true);
                want.iter_mut().zip(image(c.image())).for_each(|(a, b)| *a += b / 64.0);
            }
            let mut seen = Vec::new();
            for full in [true, false] {
                let mut c: Vec<_> = (0..views).map(|_| CloudView::new(&device, SIZE)).collect();
                for f in 0..=LAST {
                    for k in (0..views).rev() {
                        draw(&mut c[k], &at(f, k), full);
                        assert!(c[k].fresh == (f < 1) || f == 1, "{name}: frame {f}");
                    }
                }
                seen.push(image(c[0].image()));
                if !full {
                    // Another camera: nothing of the old one.
                    let next = camera(Vec3::new(500.0, 30.0, 90.0), 1.0, at(LAST, 0).time + 1.0 / rate, SIZE);
                    let mut alone = CloudView::new(&device, SIZE);
                    alone.frame = c[0].frame;
                    draw(&mut c[0], &next, false);
                    draw(&mut alone, &next, true);
                    assert!(image(c[0].image()) == image(alone.image()), "{name}: the first picture after a cut");
                }
            }
            if let Some(dir) = std::env::var_os("TMF_CLOUD_OUT") {
                for (kind, image) in [("mean", &want), ("full", &seen[0]), ("spread", &seen[1])] {
                    let mut ppm = format!("P6 {} {} 255\n", half.0, half.1).into_bytes();
                    for c in image.chunks(4) {
                        ppm.extend([0.10, 0.22, 0.45].iter().zip(c).map(|(sky, v)| ((sky * c[3] + v * 0.4).clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0) as u8));
                    }
                    std::fs::write(std::path::Path::new(&dir).join(format!("{name}-{kind}.ppm")), ppm).unwrap();
                }
            }
            let error = |image: &[f32]| {
                let sum = image.iter().zip(&want).map(|(a, b)| f64::from(a - b).powi(2)).sum::<f64>();
                (sum / image.len() as f64).sqrt()
            };
            let (full, spread) = (error(&seen[0]), error(&seen[1]));
            println!("{name}: rms full {full:.4}, spread {spread:.4}");
            assert!(spread < full * 1.5 + 0.005, "{name}: full {full}, spread {spread}");
        }
    }

    #[test]
    fn module_validates() {
        let src = super::source();
        let module = naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{e:?}"));
        for entry in ["PS_LinearDepth", "PS_Prepare", "PS_DownsampleND", "PS_GameImage", "PS_SkyBlocks", "PS_SkyTiles", "PS_SkyClear", "PS_SkyAverage", "PS_LightSurface", "PS_Lighting"] {
            assert!(module.entry_points.iter().any(|e| e.name == entry), "{entry}");
        }
    }
}
