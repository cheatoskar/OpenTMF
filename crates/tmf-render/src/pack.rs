//! Shader packs on the GPU (docs/PLUGIN-API.md 8.2, 8.3; the pack format is `tmf-shaderpack`).
//!
//! Without an active pack nothing here runs and the renderer keeps its own chain. With one, the host chain writes
//! into own targets instead of the swap chain: for the `hdr` slot the improved look's light (or the original frame,
//! linearised) goes into an `Rgba16Float` target, the packs' hdr passes run, then the result is only clamped into the
//! display target (the pack owns the tone curve, tmvs-needs H1); the `after-scene` passes follow, and the last one
//! writes the swap chain directly when it can.

use std::sync::Arc;
use tmf_shaderpack::{Blend, Format, HostParams, HostStep, Input, Output, Pack, Slot, State, FRAME_FIELDS, VS_ENTRY};

/// One active pack and its values, as the plugin host hands it over.
#[derive(Clone)]
pub struct ActivePack {
    pub pack: Arc<Pack>,
    pub state: State,
}

pub(crate) const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const DEPTH_COPY_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;

pub(crate) type FrameValues = [[f32; 4]; FRAME_FIELDS.len()];
/// Index of `exposure` and `mode` in [`FrameValues`].
pub(crate) const F_EXPOSURE: usize = 9;
const F_MODE: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Off,
    /// Only after-scene passes: the host chain stays as it is and writes the display target.
    After,
    /// At least one hdr pass: the host's tone curve, grade and original bloom are off.
    Hdr,
}

fn tex_format(f: Format) -> wgpu::TextureFormat {
    match f {
        Format::Rgba8Unorm => wgpu::TextureFormat::Rgba8Unorm,
        Format::Rgba16Float => wgpu::TextureFormat::Rgba16Float,
        Format::R16Float => wgpu::TextureFormat::R16Float,
        Format::R32Float => wgpu::TextureFormat::R32Float,
        Format::Rg16Float => wgpu::TextureFormat::Rg16Float,
    }
}

pub(crate) fn f16_bits(f: f32) -> u16 {
    let x = f.to_bits();
    let sign = ((x >> 16) & 0x8000) as u16;
    let exp = ((x >> 23) & 0xff) as i32;
    let man = x & 0x7f_ffff;
    if exp == 0xff {
        return sign | 0x7c00 | if man != 0 { 0x200 } else { 0 };
    }
    let e = exp - 127 + 15;
    if e >= 31 {
        return sign | 0x7c00;
    }
    if e <= 0 {
        if e < -10 {
            return sign;
        }
        let m = (man | 0x80_0000) >> (1 - e);
        return sign | ((m + 0x1000) >> 13) as u16;
    }
    let out = ((e as u32) << 10) + ((man + 0x1000) >> 13);
    sign | out.min(0x7c00) as u16
}

fn texture_entry(binding: u32, sample: wgpu::TextureSampleType, dim: wgpu::TextureViewDimension, multisampled: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture { sample_type: sample, view_dimension: dim, multisampled },
        count: None,
    }
}

fn uniform_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    }
}

const FILTERABLE: wgpu::TextureSampleType = wgpu::TextureSampleType::Float { filterable: true };
const UNFILTERABLE: wgpu::TextureSampleType = wgpu::TextureSampleType::Float { filterable: false };
const D2: wgpu::TextureViewDimension = wgpu::TextureViewDimension::D2;

fn make_tex(device: &crate::dev::Dev, label: &str, size: (u32, u32), format: wgpu::TextureFormat, extra: wgpu::TextureUsages, view_formats: &[wgpu::TextureFormat]) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: size.0.max(1), height: size.1.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | extra,
        view_formats,
        texture_binding_view_dimension: None,
    })
}

fn view_as(t: &wgpu::Texture, format: wgpu::TextureFormat) -> wgpu::TextureView {
    t.create_view(&wgpu::TextureViewDescriptor { format: Some(format), ..Default::default() })
}

struct GpuPack {
    pack: Arc<Pack>,
    state: State,
    params: wgpu::Buffer,
    /// group(0) for the after-scene and the hdr slot (they differ in `frame.exposure.z`).
    bind0: [wgpu::BindGroup; 2],
    layouts: Vec<wgpu::BindGroupLayout>,
    pipes: Vec<wgpu::RenderPipeline>,
    luts: Vec<wgpu::TextureView>,
    textures: Vec<wgpu::TextureView>,
    /// Per target: one texture, or two when a pass reads and writes it. Sized by `ensure`.
    targets: Vec<Vec<wgpu::TextureView>>,
    size: (u32, u32),
}

impl GpuPack {
    fn id(&self) -> &str {
        &self.pack.id
    }

    fn two_buffers(&self, t: usize) -> bool {
        self.pack.passes.iter().any(|p| p.output == Output::Target(t) && p.inputs.contains(&Input::Target(t)))
    }
}

/// The pack's params; `upscaled`: a pack with TMVS's render scale reads its TMVS sharpening as 0.
fn uniform(pack: &Pack, state: &State, upscaled: bool) -> Vec<u8> {
    let mut b = pack.uniform(state);
    if upscaled && pack.params.iter().any(|p| p.host.as_deref() == Some("tmvs.RenderScale")) {
        for p in pack.params.iter().filter(|p| ["Sharpen", "TAASharpen"].contains(&p.name.as_str())) {
            b[p.offset as usize..][..4].fill(0);
        }
    }
    b
}

/// Targets shared by every pack, at the frame size.
struct Shared {
    size: (u32, u32),
    hdr: [wgpu::TextureView; 2],
    ldr_tex: [wgpu::Texture; 2],
    /// Swap-chain format (the host chain writes these).
    ldr_host: [wgpu::TextureView; 2],
    /// The same textures as sRGB views (packs read and write linear light).
    ldr_lin: [wgpu::TextureView; 2],
    /// And without sRGB (the TMVS weather writes display values as they are).
    ldr_raw: [wgpu::TextureView; 2],
    depth: wgpu::TextureView,
    depth_tex: wgpu::Texture,
    history: Option<(wgpu::Texture, wgpu::TextureView)>,
}

enum Op {
    Draw {
        label: String,
        pipe: wgpu::RenderPipeline,
        binds: Vec<wgpu::BindGroup>,
        /// `None`: the frame's target (swap chain).
        out: Option<wgpu::TextureView>,
        load: bool,
    },
    Copy { src: wgpu::Texture, dst: wgpu::Texture, size: (u32, u32) },
    /// The TMVS host chain (docs/PLUGIN-API.md 8.6): hdr[0] and the depth copy in, hdr[1] out.
    Tmvs,
    /// The TMVS weather on the finished image (lens drops, rain): `src` in, `dst` out, raw views.
    Weather { src: wgpu::TextureView, dst: wgpu::TextureView },
    /// TMVS DebugView in the weather's place: `src` in, `dst` out, raw views.
    Debug { src: wgpu::TextureView, dst: wgpu::TextureView },
    /// The TMVS TAA (host step `taa`): `src` in, `dst` out (display values: raw views), `dst` of `format`.
    Taa { src: wgpu::TextureView, dst: wgpu::TextureView, format: wgpu::TextureFormat },
}

/// Where a pack target's content is while `skip_if` skips the pass that writes it (docs/PLUGIN-API.md 8.7).
#[derive(Clone)]
enum Fwd {
    Own,
    /// The forwarded input's image.
    View(wgpu::TextureView),
    /// Nothing: the load rules keep readers away; a pass overwrote the forwarded image.
    Gone,
}

/// Inputs of the plan that come from the renderer and can change under it.
#[derive(Clone, PartialEq)]
struct PlanKey {
    depth: Option<wgpu::TextureView>,
    bloom: Option<wgpu::TextureView>,
    improved: bool,
    tmvs: bool,
    game: Option<wgpu::TextureView>,
    materials: Option<wgpu::TextureView>,
    lamps: Option<wgpu::TextureView>,
    focus: Option<wgpu::TextureView>,
    weather: bool,
    debug: bool,
    taa: bool,
    states: Vec<(Vec<bool>, Vec<Option<usize>>)>,
}

pub(crate) struct Packs {
    list: Vec<GpuPack>,
    /// Running packs with `tmvs.Enabled` 0.
    parked: Vec<GpuPack>,
    format: wgpu::TextureFormat,
    lin_format: wgpu::TextureFormat,
    samples: u32,
    bgl0: wgpu::BindGroupLayout,
    frame_buf: [wgpu::Buffer; 2],
    sampler: wgpu::Sampler,
    host_bgl: wgpu::BindGroupLayout,
    depth_bgl: wgpu::BindGroupLayout,
    depth_pipe: wgpu::RenderPipeline,
    lin_pipe: wgpu::RenderPipeline,
    /// `lin_pipe` without the sun disc: the TMVS chain adds its own (light.wgsl sky pass).
    lin_plain_pipe: wgpu::RenderPipeline,
    /// The float scene (`game_hdr`) into the hdr target: it holds the frame format's values (display values on a
    /// format without linear light, decoded here as its sRGB view would, beyond 1 too).
    lin_game_pipe: wgpu::RenderPipeline,
    clamp_pipe: wgpu::RenderPipeline,
    swap_pipe: wgpu::RenderPipeline,
    neutral_lut: wgpu::TextureView,
    black: wgpu::TextureView,
    shared: Option<Shared>,
    plans: Option<(PlanKey, [Vec<Op>; 2])>,
    /// Frame parity for persistent targets written by a pass that also reads them.
    parity: usize,
    flips: bool,
    frame_no: u64,
    last_time: Option<f64>,
    /// A new size keeps the 1x1 values (TMVS `keepWorldOnResize`: photo mode leaves the render scale).
    pub(crate) keep_world: bool,
    /// The packs draw into the small image of a render scale (`set_upscaled`).
    upscaled: bool,
    tmvs: Option<crate::tmvs::Chain>,
    tmvs_in: Option<crate::tmvs::FrameIn>,
    /// Per-pass GPU timestamps of the TMVS chain (render-bench `--tmvs-timing`).
    pub(crate) tmvs_timing: bool,
    /// The scene's additive light (`crate::added`) for the chain's engine lights; `None` without `GameHdr`.
    pub(crate) tmvs_added: Option<wgpu::TextureView>,
    /// The main pass's float scene while the TMVS chain runs with GameHdr (`crate::renderer::GAME_HDR_FORMAT`): the
    /// hdr slot's input instead of the 8-bit frame.
    pub(crate) game_hdr: Option<wgpu::TextureView>,
    /// The TMVS material mask (`crate::matmask::Mask::mask`): the chain's s5/s13 and the packs' `materials` input.
    pub(crate) tmvs_materials: Option<wgpu::TextureView>,
    /// The chain's lamp pyramid while an enabled hdr pass reads `lamps`.
    tmvs_lamps: Option<wgpu::TextureView>,
    /// The chain's focus distance while an enabled hdr pass reads `focus`.
    tmvs_focus: Option<wgpu::TextureView>,
    /// TMVS CasterShadows maps of this frame (renderer-drawn).
    pub(crate) tmvs_casters: Option<crate::tmvs::CasterMaps>,
    /// render-bench `--tmvs-capture`: the chain and the packs read this capture instead of the main pass.
    pub(crate) tmvs_capture: Option<std::sync::Arc<crate::tmvs::capture::TmvsCapture>>,
    capture_gpu: Option<crate::tmvs::capture::CaptureGpu>,
}

fn full_pass(
    device: &crate::dev::Dev,
    label: &str,
    module: &wgpu::ShaderModule,
    bgl: &wgpu::BindGroupLayout,
    fs: &str,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(bgl)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        vertex: wgpu::VertexState { module, entry_point: Some("vs_full"), compilation_options: Default::default(), buffers: &[] },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(fs),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// The pass that copies the frame's depth, the only one that depends on the MSAA samples.
fn depth_pass(device: &crate::dev::Dev, samples: u32) -> (wgpu::BindGroupLayout, wgpu::RenderPipeline) {
    let depth_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("tmf-render-pack-depth"),
        entries: &[texture_entry(0, wgpu::TextureSampleType::Depth, D2, samples > 1)],
    });
    let depth_ty = if samples > 1 { "texture_depth_multisampled_2d" } else { "texture_depth_2d" };
    let depth_src = format!(
        "@group(0) @binding(0) var depth: {depth_ty};\n\
         @vertex fn vs_full(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {{\n\
             let xy = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));\n\
             return vec4<f32>(xy * 2.0 - 1.0, 0.0, 1.0);\n\
         }}\n\
         @fragment fn fs_depth(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {{\n\
             return vec4<f32>(textureLoad(depth, vec2<i32>(pos.xy), 0), 0.0, 0.0, 1.0);\n\
         }}\n"
    );
    let depth_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("tmf-render-pack-depth"),
        source: wgpu::ShaderSource::Wgsl(depth_src.into()),
    });
    let pipe = full_pass(device, "tmf-render-pack-depth", &depth_mod, &depth_bgl, "fs_depth", DEPTH_COPY_FORMAT);
    (depth_bgl, pipe)
}

impl Packs {
    pub(crate) fn new(device: &crate::dev::Dev, queue: &wgpu::Queue, format: wgpu::TextureFormat, samples: u32) -> Packs {
        let lin_format = format.add_srgb_suffix();
        let bgl0 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tmf-render-pack-frame"),
            entries: &[
                uniform_entry(0),
                uniform_entry(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let frame_buf = [0, 1].map(|_| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("tmf-render-pack-frame"),
                size: std::mem::size_of::<FrameValues>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("tmf-render-pack"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let host_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tmf-render-pack-host"),
            entries: &[texture_entry(0, UNFILTERABLE, D2, false), uniform_entry(1), texture_entry(2, UNFILTERABLE, D2, false)],
        });
        let (depth_bgl, depth_pipe) = depth_pass(device, samples);
        let host_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tmf-render-pack-host"),
            source: wgpu::ShaderSource::Wgsl(include_str!("pack_host.wgsl").into()),
        });
        let pipe = |label: &str, module: &wgpu::ShaderModule, bgl: &wgpu::BindGroupLayout, fs: &str, format| full_pass(device, label, module, bgl, fs, format);
        let linear_swap = crate::renderer::linear_target(format);
        let small = |label: &str, dim: wgpu::TextureDimension, n: u32, data: &[u16]| {
            let t = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: n, height: n, depth_or_array_layers: if dim == wgpu::TextureDimension::D3 { n } else { 1 } },
                mip_level_count: 1,
                sample_count: 1,
                dimension: dim,
                format: HDR_FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &t, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                bytemuck::cast_slice(data),
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(n * 8), rows_per_image: Some(n) },
                t.size(),
            );
            t.create_view(&wgpu::TextureViewDescriptor::default())
        };
        let identity: Vec<u16> = (0..8u32)
            .flat_map(|i| [i & 1, (i >> 1) & 1, (i >> 2) & 1, 1].map(|c| f16_bits(c as f32)))
            .collect();
        Packs {
            list: Vec::new(),
            parked: Vec::new(),
            format,
            lin_format,
            samples,
            depth_pipe,
            lin_pipe: pipe("tmf-render-pack-linear", &host_mod, &host_bgl, "fs_linear", HDR_FORMAT),
            lin_plain_pipe: pipe("tmf-render-pack-linear-plain", &host_mod, &host_bgl, "fs_linear_plain", HDR_FORMAT),
            lin_game_pipe: pipe(
                "tmf-render-pack-linear-game",
                &host_mod,
                &host_bgl,
                if linear_swap { "fs_linear_plain" } else { "fs_linear_decode" },
                HDR_FORMAT,
            ),
            clamp_pipe: pipe("tmf-render-pack-clamp", &host_mod, &host_bgl, "fs_clamp", lin_format),
            swap_pipe: if linear_swap {
                pipe("tmf-render-pack-out", &host_mod, &host_bgl, "fs_clamp", format)
            } else {
                pipe("tmf-render-pack-out", &host_mod, &host_bgl, "fs_encode", format)
            },
            neutral_lut: small("tmf-render-pack-neutral-lut", wgpu::TextureDimension::D3, 2, &identity),
            black: small("tmf-render-pack-black", wgpu::TextureDimension::D2, 1, &[0, 0, 0, f16_bits(1.0)]),
            bgl0,
            frame_buf,
            sampler,
            host_bgl,
            depth_bgl,
            shared: None,
            plans: None,
            parity: 0,
            flips: false,
            frame_no: 0,
            last_time: None,
            keep_world: false,
            upscaled: false,
            tmvs: None,
            tmvs_in: None,
            tmvs_timing: false,
            tmvs_added: None,
            game_hdr: None,
            tmvs_materials: None,
            tmvs_lamps: None,
            tmvs_focus: None,
            tmvs_casters: None,
            tmvs_capture: None,
            capture_gpu: None,
        }
    }

    /// The packs, their targets and the TMVS chain's history outlive a change of the MSAA samples.
    pub(crate) fn set_samples(&mut self, device: &crate::dev::Dev, samples: u32) {
        if self.samples == samples {
            return;
        }
        self.samples = samples;
        (self.depth_bgl, self.depth_pipe) = depth_pass(device, samples);
        self.plans = None;
    }

    pub(crate) fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    pub(crate) fn mode(&self) -> Mode {
        if self.list.is_empty() {
            Mode::Off
        } else if self.list.iter().any(|p| p.pack.has_slot(Slot::Hdr)) {
            Mode::Hdr
        } else {
            Mode::After
        }
    }

    /// The hdr host step reads depth for the sun disc (H10); packs say it in `needs`.
    pub(crate) fn needs_depth(&self) -> bool {
        self.mode() == Mode::Hdr || self.list.iter().any(|p| p.pack.needs_depth)
    }

    fn needs_history(&self) -> bool {
        self.list.iter().any(|p| p.pack.needs_history)
    }

    /// Host effects the active packs drive; a later pack wins.
    pub(crate) fn host_params(&self) -> Option<HostParams> {
        if self.list.is_empty() {
            return None;
        }
        let mut h = HostParams::default();
        for p in &self.list {
            let x = p.pack.host_params(&p.state);
            h.shafts = x.shafts.or(h.shafts);
            h.shaft_decay = x.shaft_decay.or(h.shaft_decay);
            h.ao = x.ao.or(h.ao);
            h.glow = x.glow.or(h.glow);
            h.tmvs.merge(&x.tmvs);
        }
        Some(h)
    }

    /// Takes the active list (sorted by `order`, then id). A pack with `tmvs.Enabled` 0 is built but parked: nothing of
    /// it or for it runs (TMVS returns before it touches the frame, plugin.cpp:5754), and switching back costs no
    /// pipelines, only its targets, which start without history. Packs whose GPU objects fail are left out and returned with
    /// the reason; the caller switches them off.
    pub(crate) fn set(&mut self, device: &crate::dev::Dev, queue: &wgpu::Queue, mut list: Vec<ActivePack>) -> Vec<(String, String)> {
        list.sort_by(|a, b| a.pack.order.cmp(&b.pack.order).then_with(|| a.pack.id.cmp(&b.pack.id)));
        let mut old = std::mem::take(&mut self.list);
        old.append(&mut self.parked);
        let mut failed = Vec::new();
        for ap in list {
            if let Some(i) = old.iter().position(|g| Arc::ptr_eq(&g.pack, &ap.pack)) {
                let mut g = old.swap_remove(i);
                if g.state != ap.state {
                    queue.write_buffer(&g.params, 0, &uniform(&g.pack, &ap.state, self.upscaled));
                    g.state = ap.state;
                }
                self.take(g);
                continue;
            }
            match self.build(device, queue, ap) {
                Ok(g) => self.take(g),
                Err((id, e)) => failed.push((id, e)),
            }
        }
        self.flips = false;
        if self.list.is_empty() {
            self.shared = None;
            self.plans = None;
            self.tmvs_in = None;
            if let Some(c) = &mut self.tmvs {
                c.rest();
            }
        }
        failed
    }

    /// pipeline.cpp:4352-4355: under the FSR upscale the look's sharpening is off, RCAS takes its place.
    pub(crate) fn set_upscaled(&mut self, queue: &wgpu::Queue, on: bool) {
        if self.upscaled == on {
            return;
        }
        self.upscaled = on;
        for g in self.list.iter().chain(&self.parked) {
            queue.write_buffer(&g.params, 0, &uniform(&g.pack, &g.state, on));
        }
    }

    fn take(&mut self, mut g: GpuPack) {
        if g.pack.host_params(&g.state).tmvs.off() {
            g.targets = vec![Vec::new(); g.pack.targets.len()];
            g.size = (0, 0);
            self.parked.push(g);
        } else {
            self.list.push(g);
        }
    }

    fn build(&self, device: &crate::dev::Dev, queue: &wgpu::Queue, ap: ActivePack) -> Result<GpuPack, (String, String)> {
        let pack = ap.pack;
        let id = pack.id.clone();
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let modules: Vec<wgpu::ShaderModule> = pack
            .modules
            .iter()
            .map(|m| {
                device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some(&format!("pack {} {}", pack.id, m.file)),
                    source: wgpu::ShaderSource::Wgsl(m.source.as_str().into()),
                })
            })
            .collect();
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tmf-render-pack-params"),
            size: u64::from(pack.uniform_size),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&params, 0, &uniform(&pack, &ap.state, self.upscaled));
        let bind0 = [0, 1].map(|s| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("tmf-render-pack-frame"),
                layout: &self.bgl0,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.frame_buf[s].as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: params.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                ],
            })
        });
        let mut layouts = Vec::new();
        let mut pipes = Vec::new();
        for p in &pack.passes {
            let entries: Vec<_> = p
                .inputs
                .iter()
                .enumerate()
                .map(|(k, i)| {
                    let k = k as u32;
                    match i {
                        Input::Depth | Input::Focus => texture_entry(k, UNFILTERABLE, D2, false),
                        Input::Target(t) if !pack.targets[*t].format.filterable() => texture_entry(k, UNFILTERABLE, D2, false),
                        Input::Lut(_) | Input::LutParam(_) => texture_entry(k, FILTERABLE, wgpu::TextureViewDimension::D3, false),
                        _ => texture_entry(k, FILTERABLE, D2, false),
                    }
                })
                .collect();
            let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(&format!("pack {} {}", pack.id, p.name)),
                entries: &entries,
            });
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(&format!("pack {} {}", pack.id, p.name)),
                bind_group_layouts: &[Some(&self.bgl0), Some(&bgl)],
                immediate_size: 0,
            });
            let format = match (p.output, p.slot) {
                (Output::Scene, Slot::Hdr) => HDR_FORMAT,
                (Output::Scene, Slot::AfterScene) => self.lin_format,
                (Output::Target(t), _) => tex_format(pack.targets[t].format),
            };
            let blend = match p.blend {
                Blend::Replace => None,
                Blend::Add => Some(wgpu::BlendState {
                    color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
                    alpha: wgpu::BlendComponent::OVER,
                }),
                Blend::Alpha => Some(wgpu::BlendState::ALPHA_BLENDING),
            };
            let module = &modules[p.module];
            pipes.push(device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(&format!("pack {} {}", pack.id, p.name)),
                layout: Some(&layout),
                vertex: wgpu::VertexState { module, entry_point: Some(VS_ENTRY), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some(&p.entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            }));
            layouts.push(bgl);
        }
        let luts = pack
            .luts
            .iter()
            .map(|l| {
                let t = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("tmf-render-pack-lut"),
                    size: wgpu::Extent3d { width: l.size, height: l.size, depth_or_array_layers: l.size },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D3,
                    format: HDR_FORMAT,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                });
                let half: Vec<u16> = l.rgba.iter().map(|v| f16_bits(*v)).collect();
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo { texture: &t, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                    bytemuck::cast_slice(&half),
                    wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(l.size * 8), rows_per_image: Some(l.size) },
                    t.size(),
                );
                t.create_view(&wgpu::TextureViewDescriptor::default())
            })
            .collect();
        let mut textures = Vec::new();
        for t in &pack.textures {
            let img = match image::load_from_memory_with_format(&t.png, image::ImageFormat::Png) {
                Ok(i) => i.to_rgba8(),
                Err(e) => return Err((id, format!("texture {}: {e}", t.name))),
            };
            let (w, h) = img.dimensions();
            let format = if t.srgb { wgpu::TextureFormat::Rgba8UnormSrgb } else { wgpu::TextureFormat::Rgba8Unorm };
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("tmf-render-pack-texture"),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                &img,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
                tex.size(),
            );
            textures.push(tex.create_view(&wgpu::TextureViewDescriptor::default()));
        }
        if let Some(e) = pollster::block_on(scope.pop()) {
            return Err((id, e.to_string()));
        }
        Ok(GpuPack {
            targets: vec![Vec::new(); pack.targets.len()],
            size: (0, 0),
            pack,
            state: ap.state,
            params,
            bind0,
            layouts,
            pipes,
            luts,
            textures,
        })
    }

    /// Makes the shared and the packs' targets for `size`.
    pub(crate) fn ensure(&mut self, device: &crate::dev::Dev, size: (u32, u32)) {
        if self.list.is_empty() {
            return;
        }
        let history = self.needs_history();
        if self.shared.as_ref().is_none_or(|s| s.size != size || s.history.is_some() != history) {
            let hdr = [0, 1].map(|_| make_tex(device, "tmf-render-pack-hdr", size, HDR_FORMAT, wgpu::TextureUsages::empty(), &[]).create_view(&Default::default()));
            let raw = self.format.remove_srgb_suffix();
            let vf = if self.lin_format != self.format { vec![self.lin_format] } else { Vec::new() };
            let mut ldr_vf = vf.clone();
            if raw != self.format {
                ldr_vf.push(raw);
            }
            let ldr_tex = [0, 1].map(|_| make_tex(device, "tmf-render-pack-ldr", size, self.format, wgpu::TextureUsages::COPY_SRC, &ldr_vf));
            let ldr_host = [0, 1].map(|k| ldr_tex[k].create_view(&Default::default()));
            let ldr_lin = [0, 1].map(|k| view_as(&ldr_tex[k], self.lin_format));
            let ldr_raw = [0, 1].map(|k| view_as(&ldr_tex[k], raw));
            let depth_tex = make_tex(device, "tmf-render-pack-depth", size, DEPTH_COPY_FORMAT, wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC, &[]);
            let depth = depth_tex.create_view(&Default::default());
            let history = history.then(|| {
                let t = make_tex(device, "tmf-render-pack-history", size, self.format, wgpu::TextureUsages::COPY_DST, &vf);
                let v = view_as(&t, self.lin_format);
                (t, v)
            });
            self.shared = Some(Shared { size, hdr, ldr_tex, ldr_host, ldr_lin, ldr_raw, depth, depth_tex, history });
            self.plans = None;
        }
        for k in 0..self.list.len() {
            if self.list[k].size == size {
                continue;
            }
            let g = &self.list[k];
            let targets = (0..g.pack.targets.len())
                .map(|t| {
                    let tg = &g.pack.targets[t];
                    if self.keep_world && tg.persistent && !g.targets[t].is_empty() {
                        return g.targets[t].clone();
                    }
                    let n = if g.two_buffers(t) { 2 } else { 1 };
                    (0..n)
                        .map(|_| {
                            make_tex(device, &format!("pack {} {}", g.pack.id, tg.name), tg.size(size.0, size.1), tex_format(tg.format), wgpu::TextureUsages::empty(), &[])
                                .create_view(&Default::default())
                        })
                        .collect()
                })
                .collect();
            let g = &mut self.list[k];
            g.targets = targets;
            g.size = size;
            self.plans = None;
        }
    }

    /// Where the host chain writes this frame (`None`: the swap chain as without packs, or with the improved look in
    /// the hdr mode the improved composite's own hdr target, [`Self::hdr_view`]).
    pub(crate) fn chain_view(&self, improved: bool) -> Option<&wgpu::TextureView> {
        let s = self.shared.as_ref()?;
        match self.mode() {
            Mode::Off => None,
            Mode::After => Some(&s.ldr_host[0]),
            Mode::Hdr if improved => None,
            Mode::Hdr => Some(&s.ldr_host[1]),
        }
    }

    /// The TMVS chain runs when an hdr pack drives a `tmvs.*` host param and the renderer gave the frame.
    /// Nothing of the frames before blends into the next one (photo mode's compare split picks another look).
    pub(crate) fn reset_history(&mut self) {
        if let Some(c) = &mut self.tmvs {
            c.rest();
        }
    }

    pub(crate) fn tmvs_taa_ran(&self) -> bool {
        self.tmvs.as_ref().is_some_and(crate::tmvs::Chain::taa_ran)
    }

    pub(crate) fn tmvs_on(&self) -> bool {
        self.mode() == Mode::Hdr && self.tmvs_in.is_some() && self.host_params().is_some_and(|h| h.tmvs.any())
    }

    /// Camera and light of the coming frame for the TMVS chain (`None` keeps it off).
    pub(crate) fn set_tmvs_frame(&mut self, frame: Option<crate::tmvs::FrameIn>) {
        self.tmvs_in = frame;
    }

    /// GPU timestamps for a renderer pass of the TMVS port (`--tmvs-timing`).
    pub(crate) fn timing_host(&mut self, device: &crate::dev::Dev, label: &str) -> Option<(wgpu::QuerySet, u32)> {
        if !self.tmvs_timing {
            return None;
        }
        self.tmvs.as_mut()?.timing_host(device, label)
    }

    pub(crate) fn take_tmvs_timings(&mut self) -> Option<Vec<crate::tmvs::PassTime>> {
        self.tmvs.as_mut().and_then(crate::tmvs::Chain::take_timings)
    }

    /// The frame's resolved depth (R32F), once [`Self::encode`] ran.
    pub(crate) fn depth_texture(&self) -> Option<&wgpu::Texture> {
        self.shared.as_ref().map(|s| &s.depth_tex)
    }

    pub(crate) fn hdr_view(&self) -> Option<&wgpu::TextureView> {
        self.shared.as_ref().map(|s| &s.hdr[0])
    }

    /// The chain runs and an enabled pass reads `input`.
    fn chain_input_read(&self, input: Input) -> bool {
        self.tmvs_on()
            && self.list.iter().any(|g| {
                g.pack.passes.iter().enumerate().any(|(i, p)| g.pack.pass_enabled(&g.state, i) && p.inputs.contains(&input))
            })
    }

    fn ensure_focus(&mut self, device: &crate::dev::Dev) {
        let read = self.chain_input_read(Input::Focus);
        self.tmvs_focus = match self.tmvs.as_mut() {
            Some(chain) if read => Some(chain.focus_view(device)),
            Some(chain) => {
                chain.drop_focus();
                None
            }
            None => None,
        };
    }

    fn ensure_lamps(&mut self, device: &crate::dev::Dev) {
        let read = self.chain_input_read(Input::Lamps);
        match (self.tmvs.as_mut(), self.shared.as_ref()) {
            (Some(chain), Some(s)) if read => self.tmvs_lamps = Some(chain.lamps_view(device, s.size)),
            (chain, _) => {
                if let Some(c) = chain {
                    c.drop_lamps();
                }
                self.tmvs_lamps = None;
            }
        }
    }

    /// `mode`: `frame.mode.y`, `.z` and `.w` for the packs' `skip_if`.
    fn plan_key(&self, depth: Option<&wgpu::TextureView>, bloom: Option<&wgpu::TextureView>, improved: bool, mode: [u32; 3]) -> PlanKey {
        // TMVS leaves out everything after PS_Final in a debug view (`post`, pipeline.cpp:4282).
        let debug = self.tmvs_on() && self.host_params().is_some_and(|h| crate::tmvs::debug_view(&h.tmvs) != 0);
        PlanKey {
            depth: depth.cloned(),
            bloom: bloom.cloned(),
            improved,
            tmvs: self.tmvs_on(),
            game: self.game_hdr.clone(),
            materials: self.tmvs_materials.clone(),
            lamps: self.tmvs_lamps.clone(),
            focus: self.tmvs_focus.clone(),
            debug,
            weather: !debug
                && self.tmvs_on()
                && self.host_params().is_some_and(|h| {
                    let splashing = match (&self.tmvs, &self.tmvs_in) {
                        (Some(c), Some(f)) => c.splashing(&h.tmvs, f),
                        _ => false,
                    };
                    crate::tmvs::weather_on(&h.tmvs, splashing)
                }),
            taa: !debug
                && self.mode() == Mode::Hdr
                && self.tmvs_on()
                && self.tmvs_in.as_ref().is_some_and(|f| !f.supersampled)
                && self.host_params().is_some_and(|h| h.tmvs.get("TAA") > 0.5),
            states: self
                .list
                .iter()
                .map(|g| {
                    let on = (0..g.pack.passes.len()).map(|i| g.pack.pass_runs(&g.state, i, mode)).collect();
                    let luts = g.pack.passes.iter().flat_map(|p| p.inputs.iter().map(|i| g.pack.lut_choice(&g.state, *i))).collect();
                    (on, luts)
                })
                .collect(),
        }
    }

    fn host_bind(&self, device: &crate::dev::Dev, src: &wgpu::TextureView, slot: usize) -> wgpu::BindGroup {
        let s = self.shared.as_ref().expect("ensured");
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tmf-render-pack-host"),
            layout: &self.host_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) },
                wgpu::BindGroupEntry { binding: 1, resource: self.frame_buf[slot].as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&s.depth) },
            ],
        })
    }

    /// The ops of one frame. `parity`: start buffer of the persistent targets that flip.
    fn plan(&self, device: &crate::dev::Dev, key: &PlanKey, parity: usize) -> Result<(Vec<Op>, bool), String> {
        let s = self.shared.as_ref().expect("ensured");
        let mode = self.mode();
        let history = s.history.as_ref();
        let mut ops = Vec::new();
        let draw = |label: String, pipe: &wgpu::RenderPipeline, binds: Vec<wgpu::BindGroup>, out: Option<&wgpu::TextureView>, load: bool| Op::Draw {
            label,
            pipe: pipe.clone(),
            binds,
            out: out.cloned(),
            load,
        };
        if self.needs_depth() {
            let Some(src) = &key.depth else { return Err("no depth buffer".into()) };
            let b = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("tmf-render-pack-depth"),
                layout: &self.depth_bgl,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) }],
            });
            ops.push(draw("depth copy".into(), &self.depth_pipe, vec![b], Some(&s.depth), false));
        }
        if mode == Mode::Hdr && !key.improved {
            let (pipe, src) = match &key.game {
                Some(g) => (&self.lin_game_pipe, g),
                None if key.tmvs => (&self.lin_plain_pipe, &s.ldr_lin[1]),
                None => (&self.lin_pipe, &s.ldr_lin[1]),
            };
            ops.push(draw("linear".into(), pipe, vec![self.host_bind(device, src, 1)], Some(&s.hdr[0]), false));
        }
        let mut cur_hdr = 0usize;
        if key.tmvs {
            ops.push(Op::Tmvs);
            cur_hdr = 1;
        }
        let mut cur_ldr = 0usize;
        let mut flips_odd = false;
        // Per pack, per target: the buffer that holds the current content.
        let runs: Vec<&Vec<bool>> = key.states.iter().map(|s| &s.0).collect();
        let mut cur: Vec<Vec<usize>> = self
            .list
            .iter()
            .enumerate()
            .map(|(gi, g)| {
                (0..g.pack.targets.len())
                    .map(|t| {
                        let flips = g.pack.passes.iter().enumerate().filter(|(i, p)| {
                            runs[gi][*i] && p.output == Output::Target(t) && p.inputs.contains(&Input::Target(t))
                        });
                        let odd = flips.count() % 2 == 1 && g.pack.targets[t].persistent;
                        if odd {
                            flips_odd = true;
                        }
                        if odd { parity } else { 0 }
                    })
                    .collect()
            })
            .collect();
        let has_after = self.list.iter().any(|g| g.pack.has_slot(Slot::AfterScene));
        let mut fwds: Vec<Vec<Fwd>> = self.list.iter().map(|g| vec![Fwd::Own; g.pack.targets.len()]).collect();
        for slot in [Slot::Hdr, Slot::AfterScene] {
            if slot == Slot::AfterScene && mode == Mode::Hdr {
                // The hdr result, clamped (the pack owns the tone curve): into the display target or the swap chain.
                let to_swap = !has_after && history.is_none() && !key.weather && !key.debug && !key.taa;
                let b = self.host_bind(device, &s.hdr[cur_hdr], 0);
                if to_swap {
                    ops.push(draw("hdr out".into(), &self.swap_pipe, vec![b], None, false));
                    return Ok((ops, flips_odd));
                }
                ops.push(draw("hdr out".into(), &self.clamp_pipe, vec![b], Some(&s.ldr_lin[0]), false));
                cur_ldr = 0;
            }
            // Host steps a pack places between its passes (8.6); TAA without a placement runs right after "hdr out".
            let placed = |gi: usize, k: usize| {
                self.list[gi].pack.host_steps.iter().find(|h| h.step == HostStep::Taa && h.slot == slot && h.before == k).map(|h| h.io)
            };
            let taa_placed = self.list.iter().any(|g| g.pack.host_steps.iter().any(|h| h.step == HostStep::Taa));
            let format_raw = self.format.remove_srgb_suffix();
            let taa_scene = |ops: &mut Vec<Op>, cur_ldr: &mut usize| {
                ops.push(Op::Taa { src: s.ldr_raw[*cur_ldr].clone(), dst: s.ldr_raw[*cur_ldr ^ 1].clone(), format: format_raw });
                *cur_ldr ^= 1;
            };
            let taa_here = |ops: &mut Vec<Op>, cur_ldr: &mut usize, gi: usize, io: Option<(usize, usize)>, cur: &[Vec<usize>], fwd: &mut [Fwd]| {
                match io {
                    None => taa_scene(ops, cur_ldr),
                    Some((i, o)) => {
                        let g = &self.list[gi];
                        let src = match &fwd[i] {
                            Fwd::Own => g.targets[i][cur[gi][i]].clone(),
                            Fwd::View(v) => v.clone(),
                            Fwd::Gone => return Err(format!("host step taa: target {} has no content (its pass was skipped)", g.pack.targets[i].name)),
                        };
                        ops.push(Op::Taa { src, dst: g.targets[o][cur[gi][o]].clone(), format: tex_format(g.pack.targets[o].format) });
                        fwd[o] = Fwd::Own;
                    }
                }
                Ok::<(), String>(())
            };
            if key.taa && slot == Slot::AfterScene && !taa_placed {
                taa_scene(&mut ops, &mut cur_ldr);
            }
            for (gi, g) in self.list.iter().enumerate() {
                let mut k = 0usize;
                // Per target: where its content is while passes are skipped (8.7). Kept across the slots.
                let fwd = &mut fwds[gi];
                for (pi, p) in g.pack.passes.iter().enumerate() {
                    if p.slot != slot {
                        continue;
                    }
                    if key.taa && let Some(io) = placed(gi, k) {
                        taa_here(&mut ops, &mut cur_ldr, gi, io, &cur, fwd)?;
                    }
                    k += 1;
                    let hdr = slot == Slot::Hdr;
                    let scene_now = |cur_hdr: usize, cur_ldr: usize| if hdr { &s.hdr[cur_hdr] } else { &s.ldr_lin[cur_ldr] };
                    let input_view = |i: &Input, fwd: &[Fwd]| -> Result<wgpu::TextureView, String> {
                        Ok(match i {
                            Input::Scene => scene_now(cur_hdr, cur_ldr).clone(),
                            Input::Depth => s.depth.clone(),
                            Input::History => history.ok_or("history missing")?.1.clone(),
                            Input::Bloom => key.bloom.as_ref().unwrap_or(&self.black).clone(),
                            Input::Materials => key.materials.as_ref().unwrap_or(&self.black).clone(),
                            Input::Lamps => key.lamps.as_ref().unwrap_or(&self.black).clone(),
                            Input::Focus => key.focus.as_ref().unwrap_or(&self.black).clone(),
                            // A host step that is off: its output target reads as its input.
                            Input::Target(t) => {
                                let t = g.pack.host_steps.iter().find_map(|h| h.io.filter(|&(_, o)| o == *t && !key.taa).map(|(i, _)| i)).unwrap_or(*t);
                                match &fwd[t] {
                                    Fwd::Own => g.targets[t][cur[gi][t]].clone(),
                                    Fwd::View(v) => v.clone(),
                                    Fwd::Gone => return Err(format!("pass {}: target {} has no content (its pass was skipped)", p.name, g.pack.targets[t].name)),
                                }
                            }
                            Input::Texture(t) => g.textures[*t].clone(),
                            Input::Lut(_) | Input::LutParam(_) => g.pack.lut_choice(&g.state, *i).map_or(&self.neutral_lut, |k| &g.luts[k]).clone(),
                        })
                    };
                    if !runs[gi][pi] {
                        // skip_if: later readers read the forwarded input; a blended pass or a persistent target
                        // keeps its content.
                        if g.pack.pass_enabled(&g.state, pi)
                            && let Output::Target(t) = p.output
                            && p.blend == Blend::Replace
                            && !g.pack.targets[t].persistent
                        {
                            fwd[t] = match p.skip_forward {
                                Some(i) => Fwd::View(input_view(&p.inputs[i], fwd)?),
                                None => Fwd::Gone,
                            };
                        }
                        continue;
                    }
                    let views: Vec<wgpu::TextureView> = p.inputs.iter().map(|i| input_view(i, fwd)).collect::<Result<_, _>>()?;
                    let entries: Vec<_> = views
                        .iter()
                        .enumerate()
                        .map(|(k, v)| wgpu::BindGroupEntry { binding: k as u32, resource: wgpu::BindingResource::TextureView(v) })
                        .collect();
                    let bind1 = device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some(&format!("pack {} {}", g.id(), p.name)),
                        layout: &g.layouts[pi],
                        entries: &entries,
                    });
                    let out_now = match p.output {
                        Output::Scene => scene_now(cur_hdr, cur_ldr),
                        Output::Target(t) => &g.targets[t][cur[gi][t]],
                    };
                    let reads_out = views.iter().any(|v| v == out_now);
                    let load = p.blend != Blend::Replace;
                    if load && reads_out {
                        return Err(format!("pass {}: a blended pass cannot read its own output", p.name));
                    }
                    let out = match p.output {
                        Output::Scene if hdr => {
                            if reads_out {
                                cur_hdr ^= 1;
                            }
                            &s.hdr[cur_hdr]
                        }
                        Output::Scene => {
                            if reads_out {
                                cur_ldr ^= 1;
                            }
                            &s.ldr_lin[cur_ldr]
                        }
                        Output::Target(t) => {
                            if reads_out {
                                cur[gi][t] ^= 1;
                            }
                            fwd[t] = Fwd::Own;
                            &g.targets[t][cur[gi][t]]
                        }
                    };
                    // A forwarded image this pass overwrites is gone for its later readers.
                    for f in fwd.iter_mut() {
                        if matches!(f, Fwd::View(v) if v == out) {
                            *f = Fwd::Gone;
                        }
                    }
                    ops.push(Op::Draw {
                        label: format!("pack {} {}", g.id(), p.name),
                        pipe: g.pipes[pi].clone(),
                        binds: vec![g.bind0[usize::from(hdr)].clone(), bind1],
                        out: Some(out.clone()),
                        load,
                    });
                }
                if key.taa && let Some(io) = placed(gi, k) {
                    taa_here(&mut ops, &mut cur_ldr, gi, io, &cur, fwd)?;
                }
            }
        }
        // The display target into the swap chain: the last pass that writes the scene does it directly when the swap
        // chain is the same sRGB format and nothing reads the scene after it.
        let direct = history.is_none()
            && !key.weather
            && !key.debug
            && !matches!(ops.last(), Some(Op::Taa { .. }))
            && self.format == self.lin_format
            && matches!(ops.last(), Some(Op::Draw { out: Some(v), load: false, label, .. }) if *v == s.ldr_lin[cur_ldr] && label.starts_with("pack "));
        if direct {
            if let Some(Op::Draw { out, .. }) = ops.last_mut() {
                *out = None;
            }
        } else {
            if let Some((t, _)) = history {
                ops.push(Op::Copy { src: s.ldr_tex[cur_ldr].clone(), dst: t.clone(), size: s.size });
            }
            // After the history: TMVS keeps the drops out of its TAA history (pipeline.cpp:4453-4455).
            if key.weather && mode == Mode::Hdr {
                ops.push(Op::Weather { src: s.ldr_raw[cur_ldr].clone(), dst: s.ldr_raw[cur_ldr ^ 1].clone() });
                cur_ldr ^= 1;
            }
            if key.debug {
                ops.push(Op::Debug { src: s.ldr_raw[cur_ldr].clone(), dst: s.ldr_raw[cur_ldr ^ 1].clone() });
                cur_ldr ^= 1;
            }
            let b = self.host_bind(device, &s.ldr_lin[cur_ldr], 0);
            ops.push(draw("display out".into(), &self.swap_pipe, vec![b], None, false));
        }
        Ok((ops, flips_odd))
    }

    /// Runs the packs after the host chain wrote [`Self::chain_view`] / [`Self::hdr_view`]. `depth`: the main pass's
    /// depth (kept), `bloom`: the improved look's glow pyramid. Returns the packs that failed (switched off here).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode(
        &mut self,
        device: &crate::dev::Dev,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        depth: Option<&wgpu::TextureView>,
        bloom: Option<&wgpu::TextureView>,
        improved: bool,
        mut frame: FrameValues,
        viewport: Option<[u32; 4]>,
    ) -> Vec<(String, String)> {
        if self.list.is_empty() || self.shared.is_none() {
            return Vec::new();
        }
        self.ensure_lamps(device);
        self.ensure_focus(device);
        match (&self.tmvs_capture, &self.tmvs_in) {
            (Some(cap), Some(inp)) if self.shared.as_ref().is_some_and(|s| s.size == cap.size) => {
                crate::tmvs::capture::CaptureGpu::ensure(&mut self.capture_gpu, device, queue, cap, [inp.proj.z_axis.z, inp.proj.w_axis.z]);
                let c = self.capture_gpu.as_ref().expect("ensured");
                self.tmvs_materials = c.materials.clone();
                self.tmvs_casters = None;
            }
            _ => self.capture_gpu = None,
        }
        let key = self.plan_key(depth, bloom, improved, [1, 2, 3].map(|k| frame[F_MODE][k] as u32));
        let tmvs_on = key.tmvs;
        if self.plans.as_ref().is_none_or(|(k, _)| *k != key) {
            let built = self.plan(device, &key, 0).and_then(|(a, odd)| Ok((a, self.plan(device, &key, 1)?.0, odd)));
            match built {
                Ok((a, b, odd)) => {
                    self.flips = odd;
                    self.parity = 0;
                    self.plans = Some((key, [a, b]));
                }
                Err(e) => {
                    let ids: Vec<_> = self.list.iter().map(|g| (g.pack.id.clone(), e.clone())).collect();
                    self.list.clear();
                    self.shared = None;
                    self.plans = None;
                    return ids;
                }
            }
        }
        frame[F_EXPOSURE][2] = 1.0;
        queue.write_buffer(&self.frame_buf[1], 0, bytemuck::cast_slice(&frame));
        frame[F_EXPOSURE][2] = 0.0;
        queue.write_buffer(&self.frame_buf[0], 0, bytemuck::cast_slice(&frame));
        let host = if tmvs_on { self.host_params() } else { None };
        if tmvs_on && self.tmvs.is_none() {
            self.tmvs = Some(crate::tmvs::Chain::new(device, queue));
        }
        if let Some(c) = self.tmvs.as_mut() {
            c.set_timing(device, queue, self.tmvs_timing);
            c.timing_begin(device);
        }
        let (_, plans) = self.plans.as_ref().expect("built");
        for op in &plans[self.parity] {
            match op {
                Op::Draw { label, pipe, binds, out, load } => {
                    let view = out.as_ref().unwrap_or(target);
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some(label),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                // The swap target keeps what lies outside the viewport (split screen, letterbox).
                                load: if *load || out.is_none() { wgpu::LoadOp::Load } else { wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT) },
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: None,
                        timestamp_writes: if self.tmvs_timing { self.tmvs.as_mut().and_then(|c| c.timing_pass(&format!("pack:{label}"))) } else { None },
                        occlusion_query_set: None,
                        multiview_mask: None,
                    });
                    if out.is_none()
                        && let Some([x, y, w, h]) = viewport
                    {
                        pass.set_scissor_rect(x, y, w, h);
                    }
                    pass.set_pipeline(pipe);
                    for (k, b) in binds.iter().enumerate() {
                        pass.set_bind_group(k as u32, b, &[]);
                    }
                    pass.draw(0..3, 0..1);
                }
                Op::Tmvs => {
                    if let (Some(chain), Some(h), Some(inp), Some(s)) = (self.tmvs.as_mut(), host.as_ref(), self.tmvs_in.as_ref(), self.shared.as_ref()) {
                        let inp = crate::tmvs::FrameIn { size: s.size, lamps: self.tmvs_lamps.is_some(), ..*inp };
                        let capture = self.capture_gpu.as_ref();
                        if let Some(c) = capture {
                            encoder.copy_texture_to_texture(c.raw_z_tex.as_image_copy(), s.depth_tex.as_image_copy(), c.raw_z_tex.size());
                        }
                        chain.keep_world = self.keep_world;
                        chain.encode(device, queue, encoder, &h.tmvs, h, &inp, &s.hdr[0], self.tmvs_added.as_ref(), self.tmvs_casters.as_ref(), self.tmvs_materials.as_ref(), &s.depth, &s.hdr[1], capture);
                    }
                }
                Op::Weather { src, dst } => {
                    if let (Some(chain), Some(h), Some(inp), Some(s)) = (self.tmvs.as_mut(), host.as_ref(), self.tmvs_in.as_ref(), self.shared.as_ref()) {
                        let inp = crate::tmvs::FrameIn { size: s.size, ..*inp };
                        chain.encode_weather(device, queue, encoder, &h.tmvs, &inp, src, dst, self.format.remove_srgb_suffix());
                    }
                }
                Op::Debug { src, dst } => {
                    if let (Some(chain), Some(h)) = (self.tmvs.as_mut(), host.as_ref()) {
                        let materials = self.tmvs_materials.as_ref();
                        chain.encode_debug(device, queue, encoder, &h.tmvs, materials, src, dst, self.format.remove_srgb_suffix());
                    }
                }
                Op::Taa { src, dst, format } => {
                    if let (Some(chain), Some(h), Some(inp), Some(s)) = (self.tmvs.as_mut(), host.as_ref(), self.tmvs_in.as_ref(), self.shared.as_ref()) {
                        let inp = crate::tmvs::FrameIn { size: s.size, ..*inp };
                        let materials = self.tmvs_materials.as_ref();
                        chain.encode_taa(device, queue, encoder, &h.tmvs, &inp, materials, src, dst, *format);
                    }
                }
                Op::Copy { src, dst, size } => encoder.copy_texture_to_texture(
                    wgpu::TexelCopyTextureInfo { texture: src, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                    wgpu::TexelCopyTextureInfo { texture: dst, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                    wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                ),
            }
        }
        if let Some(c) = self.tmvs.as_mut() {
            c.timing_end(encoder);
        }
        if self.flips {
            self.parity ^= 1;
        }
        Vec::new()
    }

    /// `frame.time` values: seconds, delta, frame number, jitter index.
    pub(crate) fn clock(&mut self, t: f64) -> [f32; 4] {
        let dt = self.last_time.map_or(0.0, |l| (t - l).max(0.0));
        self.last_time = Some(t);
        let n = self.frame_no;
        self.frame_no += 1;
        [(t % 100_000.0) as f32, dt as f32, n as f32, (n % 8) as f32]
    }
}

#[cfg(test)]
mod tests {
    use super::f16_bits;

    #[test]
    fn half_floats() {
        assert_eq!(f16_bits(0.0), 0);
        assert_eq!(f16_bits(1.0), 0x3c00);
        assert_eq!(f16_bits(0.5), 0x3800);
        assert_eq!(f16_bits(-2.0), 0xc000);
        assert_eq!(f16_bits(65504.0), 0x7bff);
        assert_eq!(f16_bits(1e9), 0x7c00);
        assert_eq!(f16_bits(1.0 / 3.0), 0x3555);
    }
}
