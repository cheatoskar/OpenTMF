//! Improved look: an optional graphics setting over the original look (docs/befund-optik-1.md,
//!). With no effect enabled the scene shader is compiled from exactly the original source (the
//! hooks are comments), the targets and passes are the original ones and no extra pass runs, so the original look
//! stays pixel-identical.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec2, Vec3};

/// Soft sun shadows: contact-hardening filter on the static cascade (penumbra grows with the blocker distance).
pub const IMPROVED_SHADOWS: u32 = 1;
/// Light shafts towards the sun (screen pass).
pub const IMPROVED_SHAFTS: u32 = 2;
/// Water: clearer mirror (physical Fresnel, less blur of the reflection), sun glint.
pub const IMPROVED_WATER: u32 = 4;
/// Glow of the neon strips and lamp lenses (screen pass); replaces the original's bloom, which veils every bright wall.
pub const IMPROVED_GLOW: u32 = 8;
/// The night sky of TMVS (stars, milky way, Orion, moon, night clouds) instead of the original's (dome; over the
/// dark parts of a panorama).
pub const IMPROVED_NIGHT_SKY: u32 = 16;
/// Ambient occlusion from the depth buffer (contact shadows; screen pass).
pub const IMPROVED_AO: u32 = 32;
/// The night a little darker than the original's, lights and sky left alone (screen pass).
pub const IMPROVED_GRADE: u32 = 64;
/// Volumetric clouds and a clear sky by day, at sunrise and sunset instead of the cloud sprites (`crate::improved_sky`).
pub const IMPROVED_CLOUDS: u32 = 128;
/// Shadows of the floodlights at night (shadow maps of the strongest spots near the camera).
pub const IMPROVED_SPOT_SHADOWS: u32 = 256;
/// Blocks built into each other: of two faces in one plane the later placed block's wins (`crate::tie`, z-fighting).
pub const IMPROVED_DEPTH_ORDER: u32 = 512;
/// Light beams of the lamps and floodlights (screen pass).
pub const IMPROVED_BEAMS: u32 = 1024;
/// Grass blades beyond the original's 32 m, growing shorter towards the end.
pub const IMPROVED_GRASS: u32 = 2048;
/// Without the floodlights' shadow maps: the Stadium's lightmap has these shadows already, and with four maps for all
/// the lamps of a hall whole patches of the road changed when another lamp came nearer.
pub const IMPROVED_ALL: u32 = 4095 & !IMPROVED_SPOT_SHADOWS;
const SCENE_EFFECTS: u32 =
    IMPROVED_SHADOWS | IMPROVED_WATER | IMPROVED_GLOW | IMPROVED_NIGHT_SKY | IMPROVED_SPOT_SHADOWS | IMPROVED_DEPTH_ORDER | IMPROVED_GRASS;
const POST_EFFECTS: u32 = IMPROVED_SHAFTS | IMPROVED_GLOW | IMPROVED_AO | IMPROVED_GRADE | IMPROVED_BEAMS;
const DEPTH_EFFECTS: u32 = POST_EFFECTS;

/// Strength of each effect of the improved look in percent: 100 = the tuned default, 0 = off, 200 = twice as strong.
/// Kept separate so that single effects can be turned up or down later; the menu has one switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ImprovedStrength {
    pub shadows: u16,
    pub shafts: u16,
    pub water: u16,
    pub glow: u16,
    pub night_sky: u16,
    pub ao: u16,
    pub grade: u16,
    pub spot_shadows: u16,
    pub clouds: u16,
    pub beams: u16,
}

impl Default for ImprovedStrength {
    fn default() -> Self {
        ImprovedStrength {
            shadows: 100,
            shafts: 100,
            water: 100,
            glow: 100,
            night_sky: 100,
            ao: 100,
            grade: 100,
            spot_shadows: 100,
            clouds: 100,
            beams: 100,
        }
    }
}

fn pct(v: u16) -> f32 {
    f32::from(v) / 100.0
}

/// Floodlights with a shadow map at a time (spot shadows).
pub(crate) const SPOT_MAPS: usize = 4;
/// Reach of a spot shadow map (m); the Stadium floodlight towers reach 1500 m.
pub(crate) const SPOT_RANGE: f32 = 1500.0;

/// The scene shader with the hooks of the enabled effects turned into calls.
pub(crate) fn apply(src: String, effects: u32) -> String {
    if !crate::MODS || effects & SCENE_EFFECTS == 0 {
        return src;
    }
    let mut s = src;
    if effects & IMPROVED_SHADOWS != 0 {
        s = s.replace("//#HOOK shadow", "if (true) { return imp_shadow(layer, metres_per_uv, uv, z, world); }")
            .replace("//#HOOK on_car", "imp_on_car = shading_model(m) == SHADING_CAR;");
    }
    if effects & IMPROVED_NIGHT_SKY != 0 {
        s = s.replace(
            "//#HOOK dome",
            "if (g.sky.z > 0.5 && g.imp.z > 0.0) { c = mix(c, imp_night_sky(normalize(i.world - g.cam_pos.xyz), i.fence_eye.y > 0.0), saturate(g.imp.z)); }",
        );
        s = s.replace(
            "//#HOOK pano",
            "let imp_w = saturate(g.imp.z) * (1.0 - smoothstep(0.08, 0.3, max(c.r, max(c.g, c.b)))); \
             if (g.sky.z > 0.5 && imp_w > 0.0) { c = mix(c, imp_night_sky(normalize(i.world - g.cam_pos.xyz), i.fence_eye.y > 0.0), imp_w); }",
        );
        // The water's mirrored background gets the sky without its detail (marked through the unused blade field).
        s = s.replace("//#HOOK refl_bg", "o.fence_eye = vec2<f32>(0.0, -1.0);");
    }
    if effects & IMPROVED_WATER != 0 {
        // Its own mix of calm mirror and glints is matched to the smooth ripples.
        s = s.replace("//#HOOK sea", "n0 = water_normal(m.normal_slot, uv0); n1 = water_normal(m.normal_slot, uv1);");
        s = s.replace("//#HOOK water", "if (true) { return imp_water(s, i, refr, refl, fr, vc, r, n, e); }");
    }
    // One `finish` only: a second inlined copy behind a branch cost more than the spots themselves.
    let spots = if effects & IMPROVED_SPOT_SHADOWS != 0 { "lit(s, i) * imp_spot_shadow(i.world, s.n)" } else { "lit(s, i)" };
    let glow = effects & IMPROVED_GLOW != 0;
    if glow {
        let emit = |light: &str| format!("if (true) {{ let imp_c = imp_emit(s, i, {light}); return finish(s, i, imp_c, 1.0 - imp_em); }}");
        s = s.replace("//#HOOK spots", &emit(spots)).replace("//#HOOK cutout", &emit("lit(s, i)"));
        // The alpha is the coverage here and never reaches the target.
        s = s.replace("//#HOOK coverage", "if (true) { return finish(s, i, imp_emit(s, i, lit(s, i)), a); }");
    } else if effects & IMPROVED_SPOT_SHADOWS != 0 {
        s = s.replace("//#HOOK spots", &format!("if (true) {{ return finish(s, i, {spots}, 1.0); }}"));
    }
    if effects & IMPROVED_DEPTH_ORDER != 0 {
        s = s.replace("//#HOOK tie", "o.clip.z *= imp_tie(v.misc.w, o, g.cam_pos.xyz);");
        s = s.replace("//#HOOK mirror_tie", "o.clip.z *= imp_tie(v.misc.w, o, vec3<f32>(g.cam_pos.x, 2.0 * g.wave.x - g.cam_pos.y, g.cam_pos.z));");
    }
    if effects & IMPROVED_GRASS != 0 {
        s = s.replace(BLADE_HOOKS[0], "depth > IMP_BLADES);\n        pos.y *= 1.0 - smoothstep(IMP_BLADES_SHORTER, IMP_BLADES, depth);");
        s = s.replace(BLADE_HOOKS[1], "smoothstep(IMP_BLADES_MELT, IMP_BLADES, abs(i.fence_eye.y))");
        s = s.replace(BLADE_HOOKS[2], "albedo_bias(m.slot, i.fence_uv, -saturate(abs(i.fence_eye.y) / (0.5 * IMP_BLADES)))");
        s.push_str(&format!(
            "const IMP_BLADES: f32 = {BLADE_REACH:?};\nconst IMP_BLADES_SHORTER: f32 = {BLADES_SHORTER:?};\nconst IMP_BLADES_MELT: f32 = {BLADES_MELT:?};\n"
        ));
    }
    s.push_str(include_str!("improved.wgsl"));
    s
}

pub(crate) fn shader_effects(effects: u32) -> u32 {
    effects & SCENE_EFFECTS
}

pub(crate) fn has_post(effects: u32) -> bool {
    effects & POST_EFFECTS != 0
}

/// The main pass keeps its depth for the screen passes.
pub(crate) fn needs_depth(effects: u32) -> bool {
    effects & DEPTH_EFFECTS != 0
}

/// Reach of the grass blades (m), 3 x the original's (the highest step of TMVS's GrassReach).
const BLADE_REACH: f32 = 96.0;
/// From here on (m) the blades grow shorter.
const BLADES_SHORTER: f32 = 80.0;
/// From here on (m) the blades take on the colour of the ground behind them. The game does that at half the reach within
/// a metre, which shows as an edge across the lawn.
const BLADES_MELT: f32 = 60.0;
/// The game's reach, its step to the ground behind and its sampling of the blades in the scene shader.
const BLADE_HOOKS: [&str; 3] = ["depth > FENCE_MAX_Z);", "saturate(abs(i.fence_eye.y) - 0.5 * FENCE_MAX_Z)", "albedo_tex(m.slot, i.fence_uv)"];

/// Whether the vertex shader collapses every strip of these blade meshes: it keeps a strip up to the reach along its
/// normal and half of that sideways, at any height. The game's own reach is shorter.
pub(crate) fn blades_collapsed(center: Vec3, radius: f32, eye: Vec3) -> bool {
    let d = Vec2::new(center.x - eye.x, center.z - eye.z).length() - radius;
    d > 1.25 * BLADE_REACH
}

/// Class bit (`crate::matmask::SHIFT`, one TMVS leaves free) of the materials with lamp lenses (glossy discs in `Specular`).
const LENS: u32 = 0x20;

pub(crate) fn light_class(d: &crate::material::MaterialDesc) -> u32 {
    let lens = d.bitmap("Diffuse").is_some_and(|p| p.rsplit(['\\', '/']).next().is_some_and(|f| f.starts_with("StadiumWarpSpotsD")));
    if lens && d.bitmap("Specular").is_some() { LENS << crate::matmask::SHIFT } else { 0 }
}

/// Parameters of the improved look in the scene globals (`Globals::imp*`).
/// `lights`: the lamps are on (sunset, night).
pub(crate) fn scene_params(effects: u32, s: &ImprovedStrength, spots: usize, lights: bool, night: bool) -> [[f32; 4]; 2] {
    let on = |bit: u32, v: u16| if effects & bit != 0 { pct(v) } else { 0.0 };
    [
        [
            on(IMPROVED_SHADOWS, s.shadows),
            on(IMPROVED_WATER, s.water),
            on(IMPROVED_NIGHT_SKY, s.night_sky),
            on(IMPROVED_SPOT_SHADOWS, s.spot_shadows),
        ],
        [spots as f32, 0.0, f32::from(u8::from(lights)), f32::from(u8::from(night))],
    ]
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    texel: [f32; 4],
    sun: [f32; 4],
    sun_color: [f32; 4],
    k: [f32; 4],
    inv_vp: [[f32; 4]; 4],
    vp: [[f32; 4]; 4],
    cam: [f32; 4],
    sun_dir: [f32; 4],
    ao: [f32; 4],
    grade: [f32; 4],
    grass: [f32; 4],
    beam: [f32; 4],
}

/// What the screen passes need of the frame.
pub(crate) struct Frame {
    /// Sun on screen (uv, y down) and its weight (0: behind the camera or far off screen, or no sun).
    pub sun_uv: [f32; 2],
    pub sun_weight: f32,
    pub sun_color: [f32; 3],
    /// Towards the sun (or moon).
    pub sun_dir: Vec3,
    pub night: bool,
    pub sunset: bool,
    /// Reversed-depth view projection of the main camera.
    pub view_proj: Mat4,
    pub proj: Mat4,
    pub cam: Vec3,
    /// Ground height under the grass blades and their length (m); length 0 without blades.
    pub grass: [f32; 2],
    pub effects: u32,
    pub strength: ImprovedStrength,
    /// Host effects an active shader pack drives (tmvs-needs H8); `None` without a pack.
    pub pack: Option<tmf_shaderpack::HostParams>,
    /// A pack owns the hdr slot: the composite writes its light into an `Rgba16Float` target without tone curve.
    pub hdr_out: bool,
    pub beams: Vec<Beam>,
}

/// A lamp's visible beam, an instance of `vs_beam`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct Beam {
    /// Lamp (m) and length of the beam.
    pos: [f32; 4],
    /// Along the beam, cosine of its half angle.
    dir: [f32; 4],
    color: [f32; 4],
}

/// Pipelines that only run while a shader pack is active (the shaft decay as a parameter, the hdr composite).
struct PackPipes {
    rays: wgpu::RenderPipeline,
    rays2: wgpu::RenderPipeline,
    compose_hdr: wgpu::RenderPipeline,
}

const SHAFT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const GLOW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const AO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;
const HALF_DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
/// Glow pyramid below the half-resolution source: 1/4 .. 1/64.
const GLOW_LEVELS: usize = 5;

struct Targets {
    size: (u32, u32),
    depth: wgpu::TextureView,
    hdr_base: bool,
    /// The original's output (bloom composite), read by the composite.
    base: wgpu::TextureView,
    shafts_a: wgpu::TextureView,
    shafts_b: wgpu::TextureView,
    glow_src: wgpu::TextureView,
    /// Down levels and up levels (up[k] = level k plus the upsampled level k + 1); up[0] is the glow.
    down: Vec<wgpu::TextureView>,
    up: Vec<wgpu::TextureView>,
    ao_a: wgpu::TextureView,
    ao_b: wgpu::TextureView,
    bind_prep: wgpu::BindGroup,
    bind_plain: wgpu::BindGroup,
    bind_rays: wgpu::BindGroup,
    bind_rays2: wgpu::BindGroup,
    bind_down: Vec<wgpu::BindGroup>,
    bind_up: Vec<wgpu::BindGroup>,
    bind_ao_h: wgpu::BindGroup,
    bind_ao_v: wgpu::BindGroup,
    bind_composite: wgpu::BindGroup,
    half_depth: wgpu::TextureView,
    beams: wgpu::TextureView,
}

pub(crate) struct ImprovedPost {
    layout: wgpu::BindGroupLayout,
    prep: wgpu::RenderPipeline,
    ray_mask: wgpu::RenderPipeline,
    rays: wgpu::RenderPipeline,
    rays2: wgpu::RenderPipeline,
    down: wgpu::RenderPipeline,
    up: wgpu::RenderPipeline,
    ao: wgpu::RenderPipeline,
    ao_h: wgpu::RenderPipeline,
    ao_v: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    beam: wgpu::RenderPipeline,
    beam_buf: wgpu::Buffer,
    sampler: wgpu::Sampler,
    params: wgpu::Buffer,
    format: wgpu::TextureFormat,
    linear: bool,
    samples: u32,
    dummy_depth: wgpu::TextureView,
    dummy: wgpu::TextureView,
    dummy_half_depth: wgpu::TextureView,
    targets: Option<Targets>,
    pipeline_layout: wgpu::PipelineLayout,
    pack_pipes: Option<PackPipes>,
}

impl ImprovedPost {
    pub(crate) fn new(device: &crate::dev::Dev, format: wgpu::TextureFormat, samples: u32) -> Self {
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
            label: Some("tmf-render-improved"),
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
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                tex(4),
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: samples > 1,
                    },
                    count: None,
                },
                tex(6),
                wgpu::BindGroupLayoutEntry {
                    binding: 7,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                tex(8),
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tmf-render-improved"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let depth_ty = if samples > 1 { "texture_depth_multisampled_2d" } else { "texture_depth_2d" };
        let src = include_str!("improved_post.wgsl").replace("DEPTH_TEXTURE", depth_ty);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tmf-render-improved"),
            source: wgpu::ShaderSource::Wgsl(src.into()),
        });
        let pipe = |label, fs, targets: &[Option<wgpu::ColorTargetState>]| {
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
                    targets,
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let plain = |format| Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL });
        let beam = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("tmf-render-improved-beams"),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_beam"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Beam>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_beam"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: GLOW_FORMAT,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent::REPLACE,
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            // The far side of the cone only: it is there from inside, too.
            primitive: wgpu::PrimitiveState { cull_mode: Some(wgpu::Face::Front), ..Default::default() },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("tmf-render-improved"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let small = |label, format, sample_count| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        ImprovedPost {
            prep: pipe("tmf-render-improved-prep", "fs_prep", &[plain(HALF_DEPTH_FORMAT), plain(GLOW_FORMAT)]),
            ray_mask: pipe("tmf-render-improved-ray-mask", "fs_ray_mask", &[plain(SHAFT_FORMAT)]),
            rays: pipe("tmf-render-improved-rays", "fs_rays", &[plain(SHAFT_FORMAT)]),
            rays2: pipe("tmf-render-improved-rays2", "fs_rays2", &[plain(SHAFT_FORMAT)]),
            down: pipe("tmf-render-improved-down", "fs_down", &[plain(GLOW_FORMAT)]),
            up: pipe("tmf-render-improved-up", "fs_up", &[plain(GLOW_FORMAT)]),
            ao: pipe("tmf-render-improved-ao", "fs_ao", &[plain(AO_FORMAT)]),
            ao_h: pipe("tmf-render-improved-ao-h", "fs_ao_h", &[plain(AO_FORMAT)]),
            ao_v: pipe("tmf-render-improved-ao-v", "fs_ao_v", &[plain(AO_FORMAT)]),
            composite: pipe("tmf-render-improved-composite", "fs_composite", &[plain(format)]),
            beam,
            beam_buf: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("tmf-render-improved-beams"),
                size: (MAX_BEAMS * std::mem::size_of::<Beam>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            layout,
            sampler,
            params: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("tmf-render-improved"),
                size: std::mem::size_of::<Params>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            format,
            linear: crate::renderer::linear_target(format),
            samples,
            dummy_depth: small("tmf-render-improved-dummy-depth", crate::renderer::DEPTH_FORMAT, samples),
            dummy: small("tmf-render-improved-dummy", wgpu::TextureFormat::Rgba8Unorm, 1),
            dummy_half_depth: small("tmf-render-improved-dummy-half-depth", HALF_DEPTH_FORMAT, 1),
            targets: None,
            pipeline_layout: pl,
            pack_pipes: None,
        }
    }

    pub(crate) fn samples(&self) -> u32 {
        self.samples
    }

    /// Builds the pipelines a shader pack needs (once, the first time a pack is active).
    pub(crate) fn ensure_pack_pipes(&mut self, device: &crate::dev::Dev) {
        if self.pack_pipes.is_some() {
            return;
        }
        let depth_ty = if self.samples > 1 { "texture_depth_multisampled_2d" } else { "texture_depth_2d" };
        let src = include_str!("improved_post.wgsl").replace("DEPTH_TEXTURE", depth_ty).replace("w *= 0.985;", "w *= p.grade.z;")
            + include_str!("improved_hdr.wgsl");
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tmf-render-improved-pack"),
            source: wgpu::ShaderSource::Wgsl(src.into()),
        });
        let pipe = |label, fs, format| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&self.pipeline_layout),
                vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs_full"), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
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
        };
        self.pack_pipes = Some(PackPipes {
            rays: pipe("tmf-render-improved-rays-pack", "fs_rays", SHAFT_FORMAT),
            rays2: pipe("tmf-render-improved-rays2-pack", "fs_rays2", SHAFT_FORMAT),
            compose_hdr: pipe("tmf-render-improved-compose-hdr", "fs_compose_hdr", crate::pack::HDR_FORMAT),
        });
    }

    /// The glow pyramid's top level (a pack's `bloom` input).
    pub(crate) fn glow_view(&self) -> Option<&wgpu::TextureView> {
        self.targets.as_ref().map(|t| &t.up[0])
    }

    /// The target the original's post chain writes while the improved passes run (valid after `ensure`).
    pub(crate) fn base(&self) -> Option<&wgpu::TextureView> {
        self.targets.as_ref().map(|t| &t.base)
    }

    /// Makes the targets for `size` and the main pass's depth view (or the stand-in without depth). `hdr_base`: `base`
    /// holds the float scene (`crate::renderer::GAME_HDR_FORMAT`).
    pub(crate) fn ensure(&mut self, device: &crate::dev::Dev, depth: Option<&wgpu::TextureView>, size: (u32, u32), hdr_base: bool) {
        let depth = depth.unwrap_or(&self.dummy_depth).clone();
        if self.targets.as_ref().is_some_and(|t| t.size == size && t.depth == depth && t.hdr_base == hdr_base) {
            return;
        }
        let mk = |label, w: u32, h: u32, format| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width: w.max(1), height: h.max(1), depth_or_array_layers: 1 },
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
        let (w, h) = size;
        let (qw, qh) = (w.div_ceil(4), h.div_ceil(4));
        let (hw, hh) = (w.div_ceil(2), h.div_ceil(2));
        let base = mk("tmf-render-improved-base", w, h, if hdr_base { crate::renderer::GAME_HDR_FORMAT } else { self.format });
        let shafts_a = mk("tmf-render-shafts-a", qw, qh, SHAFT_FORMAT);
        let shafts_b = mk("tmf-render-shafts-b", qw, qh, SHAFT_FORMAT);
        let glow_src = mk("tmf-render-glow-src", hw, hh, GLOW_FORMAT);
        let down: Vec<_> = (0..GLOW_LEVELS)
            .map(|k| mk("tmf-render-glow-down", w.div_ceil(4 << k), h.div_ceil(4 << k), GLOW_FORMAT))
            .collect();
        let up: Vec<_> = (0..GLOW_LEVELS - 1)
            .map(|k| mk("tmf-render-glow-up", w.div_ceil(4 << k), h.div_ceil(4 << k), GLOW_FORMAT))
            .collect();
        let ao_a = mk("tmf-render-ao-a", qw, qh, AO_FORMAT);
        let ao_b = mk("tmf-render-ao-b", qw, qh, AO_FORMAT);
        let half_depth = mk("tmf-render-half-depth", hw, hh, HALF_DEPTH_FORMAT);
        let beams = mk("tmf-render-beams", hw, hh, GLOW_FORMAT);
        let bind_with = |a: &wgpu::TextureView, b: &wgpu::TextureView, ao: &wgpu::TextureView, hd: &wgpu::TextureView, bm: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("tmf-render-improved"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(a) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(b) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    wgpu::BindGroupEntry { binding: 3, resource: self.params.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&base) },
                    wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&depth) },
                    wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(ao) },
                    wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(hd) },
                    wgpu::BindGroupEntry { binding: 8, resource: wgpu::BindingResource::TextureView(bm) },
                ],
            })
        };
        let bind = |a: &wgpu::TextureView, b: &wgpu::TextureView, ao: &wgpu::TextureView| bind_with(a, b, ao, &half_depth, &self.dummy);
        let d = &self.dummy;
        let bind_down = (0..GLOW_LEVELS).map(|k| bind(if k == 0 { &glow_src } else { &down[k - 1] }, d, d)).collect();
        // up[k] = down[k] + tent(up[k + 1], or the last down level).
        let bind_up = (0..GLOW_LEVELS - 1)
            .map(|k| bind(if k + 1 == GLOW_LEVELS - 1 { &down[k + 1] } else { &up[k + 1] }, &down[k], d))
            .collect();
        let targets = Targets {
            bind_prep: bind_with(d, d, d, &self.dummy_half_depth, d),
            bind_plain: bind(d, d, d),
            bind_rays: bind(&shafts_a, d, d),
            bind_rays2: bind(&shafts_b, d, d),
            bind_down,
            bind_up,
            bind_ao_h: bind(&ao_a, d, d),
            bind_ao_v: bind(&ao_b, d, d),
            bind_composite: bind_with(&shafts_a, &up[0], &ao_a, &half_depth, &beams),
            size,
            depth,
            hdr_base,
            base,
            shafts_a,
            shafts_b,
            glow_src,
            down,
            up,
            ao_a,
            ao_b,
            half_depth,
            beams,
        };
        self.targets = Some(targets);
    }

    /// Runs after the original's post chain (which wrote `base`): writes the finished frame into `target`.
    pub(crate) fn encode(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        f: &Frame,
        end_write: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        let Some(t) = &self.targets else { return };
        let params = params(f, t.size, self.linear);
        let shafts = params.sun[2] > 0.0;
        let glow = params.k[0] > 0.0;
        let ao = params.ao[0] > 0.0;
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&params));
        let run = |encoder: &mut wgpu::CommandEncoder,
                   pipe: &wgpu::RenderPipeline,
                   views: &[&wgpu::TextureView],
                   bind: &wgpu::BindGroup,
                   writes: Option<wgpu::RenderPassTimestampWrites<'_>>| {
            let attachments: Vec<_> = views
                .iter()
                .map(|v| {
                    Some(wgpu::RenderPassColorAttachment {
                        view: v,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })
                })
                .collect();
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("tmf-render-improved"),
                color_attachments: &attachments,
                depth_stencil_attachment: None,
                timestamp_writes: writes,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, bind, &[]);
            pass.draw(0..3, 0..1);
        };
        let beams = if params.beam[0] > 0.0 { &f.beams[..f.beams.len().min(MAX_BEAMS)] } else { &[] };
        if shafts || glow || ao || !beams.is_empty() {
            run(encoder, &self.prep, &[&t.half_depth, &t.glow_src], &t.bind_prep, None);
        }
        let pp = self.pack_pipes.as_ref().filter(|_| f.pack.is_some());
        if shafts {
            run(encoder, &self.ray_mask, &[&t.shafts_a], &t.bind_plain, None);
            run(encoder, pp.map_or(&self.rays, |p| &p.rays), &[&t.shafts_b], &t.bind_rays, None);
            run(encoder, pp.map_or(&self.rays2, |p| &p.rays2), &[&t.shafts_a], &t.bind_rays2, None);
        }
        if glow {
            for k in 0..GLOW_LEVELS {
                run(encoder, &self.down, &[&t.down[k]], &t.bind_down[k], None);
            }
            for k in (0..GLOW_LEVELS - 1).rev() {
                run(encoder, &self.up, &[&t.up[k]], &t.bind_up[k], None);
            }
        } else {
            // The composite always adds the glow: black (the dummy source is black).
            run(encoder, &self.down, &[&t.up[0]], &t.bind_plain, None);
        }
        if ao {
            run(encoder, &self.ao, &[&t.ao_a], &t.bind_plain, None);
            run(encoder, &self.ao_h, &[&t.ao_b], &t.bind_ao_h, None);
            run(encoder, &self.ao_v, &[&t.ao_a], &t.bind_ao_v, None);
        }
        if !beams.is_empty() {
            queue.write_buffer(&self.beam_buf, 0, bytemuck::cast_slice(beams));
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("tmf-render-improved-beams"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.beams,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.beam);
            pass.set_bind_group(0, &t.bind_plain, &[]);
            pass.set_vertex_buffer(0, self.beam_buf.slice(..));
            pass.draw(0..BEAM_VERTICES, 0..beams.len() as u32);
        }
        let composite = match pp {
            Some(p) if f.hdr_out => &p.compose_hdr,
            _ => &self.composite,
        };
        run(encoder, composite, &[target], &t.bind_composite, end_write);
    }
}

const MAX_BEAMS: usize = 192;
/// 16 sides and the end of the cone.
const BEAM_VERTICES: u32 = 16 * 6;
/// Longest visible beam (m).
const BEAM_REACH: f32 = 260.0;
/// Beams show up to this distance (m).
const BEAM_VIEW: f32 = 900.0;
const BEAM: f32 = 0.25;
/// Share of the lamp's cone a beam takes.
const BEAM_WIDTH: f32 = 0.38;
/// Lamps side by side (the stands): each more takes this share from the beams, which would run together into a haze.
const BEAM_CROWD: f32 = 0.5;
const BEAM_NEAR: f32 = 48.0;
/// Light the glow adds next to a strip, as a share of the strip's own.
const GLOW: f32 = 1.1;
/// How far the glow reaches (weight of the wider pyramid levels) at night and otherwise.
const SPREAD: (f32, f32) = (0.8, 0.6);
/// Lift of sunlit surfaces.
const LIFT: f32 = 0.2;
/// Occlusion: with TMVS's 0.85 whole track pieces under an arch lost their light.
const AO: f32 = 0.35;
/// The night's exposure (linear light) away from lamps, strips and sky.
const NIGHT_EXPOSURE: f32 = 0.72;

/// The screen passes' parameters for a frame. Levels after TMVS's Realistic and Replay Cinema presets (config.cpp):
/// shafts 0.85 x 0.3.
fn params(f: &Frame, size: (u32, u32), linear: bool) -> Params {
    let st = &f.strength;
    let e = f.effects;
    let on = |bit: u32, v: u16| if e & bit != 0 { pct(v) } else { 0.0 };
    let (w, h) = size;
    let (qw, qh) = (w.div_ceil(4), h.div_ceil(4));
    // A low sun already fills the sunset sky with light.
    let low = if f.sunset { 0.8 } else { 1.0 };
    let shafts = if !f.night && f.sun_weight > 0.0 { 0.85 * 0.3 * low * f.sun_weight * on(IMPROVED_SHAFTS, st.shafts) } else { 0.0 };
    let glow = on(IMPROVED_GLOW, st.glow);
    let exposure = if f.night { 1.0 - (1.0 - NIGHT_EXPOSURE) * on(IMPROVED_GRADE, st.grade).min(2.0) } else { 1.0 };
    let mut p = Params {
        texel: [1.0 / w as f32, 1.0 / h as f32, 1.0 / qw as f32, 1.0 / qh as f32],
        sun: [f.sun_uv[0], f.sun_uv[1], shafts, f32::from(u8::from(f.night))],
        sun_color: [f.sun_color[0], f.sun_color[1], f.sun_color[2], f32::from(u8::from(linear))],
        k: [GLOW * glow, if f.night { 0.0 } else { LIFT * glow }, if f.night { SPREAD.0 } else { SPREAD.1 }, w as f32 / h.max(1) as f32],
        inv_vp: f.view_proj.inverse().to_cols_array_2d(),
        vp: f.view_proj.to_cols_array_2d(),
        cam: f.cam.extend(f.proj.w_axis.z).to_array(),
        sun_dir: f.sun_dir.normalize_or_zero().extend(f.proj.z_axis.z).to_array(),
        ao: [AO * on(IMPROVED_AO, st.ao), 0.9, 0.0, 0.0],
        grade: [0.8, exposure, 0.0, 0.0],
        grass: [f.grass[0], f.grass[1], if e & IMPROVED_GRASS != 0 { 1.5 * BLADE_REACH } else { 50.0 }, 0.0],
        beam: [if f.beams.is_empty() { 0.0 } else { BEAM * on(IMPROVED_BEAMS, st.beams) }, 0.0, 0.0, 0.0],
    };
    // A shader pack's host params in TMVS scale (tmvs-needs H8): shafts = GodRays x 0.3 x sun weight (no sunset step),
    // ray-blur decay per tap, AOStrength as is, glow as a factor. Only the pack pipelines read grade.z.
    if let Some(h) = f.pack {
        if let Some(g) = h.shafts {
            p.sun[2] = if !f.night && f.sun_weight > 0.0 && e & IMPROVED_SHAFTS != 0 { g * 0.3 * f.sun_weight } else { 0.0 };
        }
        if let Some(a) = h.ao {
            p.ao[0] = if e & IMPROVED_AO != 0 { a } else { 0.0 };
        }
        if let Some(g) = h.glow {
            p.k[0] *= g;
        }
        p.grade[2] = h.shaft_decay.unwrap_or(0.985);
        // The TMVS chain brings its own AO (PS_OcclusionShadow), glow (emissive x HighlightBoost in PS_Lighting)
        // and sun (sky pass): ours step aside so nothing is added twice.
        if f.hdr_out && h.tmvs.any() {
            p.ao[0] = 0.0;
            p.k[0] = 0.0;
            p.grade[1] = 1.0;
            p.grade[3] = 1.0;
        }
    }
    p
}

/// A lamp with a visible beam.
pub(crate) struct BeamLamp {
    pos: Vec3,
    len: f32,
    dir: Vec3,
    cos: f32,
    color: Vec3,
}

/// The track's lamps with a visible beam. The original's cones (30 to 45 degrees half angle) would be a haze, so a beam
/// takes the bright middle; the floodlights high above the stadium (large sources) and the light of screens are not lamps one sees.
pub(crate) fn beam_lamps(lights: &[crate::blocklight::BlockLight]) -> Vec<BeamLamp> {
    let mut out: Vec<BeamLamp> = Vec::new();
    for l in lights.iter().filter(|l| l.cos_outer > -1.5 && l.source_size < 20.0 && l.radius > 4.0 && !l.surface) {
        let dir = l.dir.normalize_or_zero();
        // Several solids can carry the same lamp.
        if dir == Vec3::ZERO || out.iter().any(|b| b.pos.distance(l.pos) < 0.5 && b.dir.dot(dir) > 0.999) {
            continue;
        }
        let lin = Vec3::from_array(l.diffuse.map(|v| v.max(0.0).powf(2.2)));
        out.push(BeamLamp {
            pos: l.pos,
            len: l.radius.min(BEAM_REACH) * 0.9,
            dir,
            cos: (l.cos_outer.clamp(-0.5, 0.999).acos() * BEAM_WIDTH).cos(),
            // The lamps shine whiter than their light is set.
            color: lin.lerp(Vec3::splat(lin.max_element()), 0.5),
        });
    }
    let alone: Vec<f32> = out
        .iter()
        .map(|l| 1.0 / (1.0 + BEAM_CROWD * (out.iter().filter(|o| o.pos.distance(l.pos) < BEAM_NEAR).count().saturating_sub(4)) as f32))
        .collect();
    for (l, k) in out.iter_mut().zip(alone) {
        l.color *= k;
        l.len *= k.sqrt();
    }
    out
}

/// The nearest beams in linear light. They fade out towards the first lamp that no longer has a place in the list, so
/// none appears or goes at once.
pub(crate) fn beams(lamps: &[BeamLamp], cam: Vec3, level: f32) -> Vec<Beam> {
    let mut near: Vec<(f32, usize)> = lamps.iter().enumerate().map(|(k, l)| (l.pos.distance(cam), k)).filter(|(d, _)| *d < BEAM_VIEW).collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let end = near.get(MAX_BEAMS).map_or(BEAM_VIEW, |n| n.0);
    near.truncate(MAX_BEAMS);
    near.into_iter()
        .map(|(d, k)| {
            let l = &lamps[k];
            let c = l.color * level * ((1.0 - d / end) / 0.6).clamp(0.0, 1.0);
            Beam { pos: l.pos.extend(l.len).to_array(), dir: l.dir.extend(l.cos).to_array(), color: c.extend(0.0).to_array() }
        })
        .collect()
}

/// Spot shadow selection: the strongest lit spots whose cone reaches near the camera. Returns the light indices and
/// their light-space matrices (perspective along the beam).
pub(crate) fn pick_spots(lights: &[crate::blocklight::BlockLight], cam: Vec3, lights_on: bool) -> Vec<(usize, Mat4, f32)> {
    let mut cand: Vec<(f32, usize)> = lights
        .iter()
        .enumerate()
        .filter(|(_, l)| (lights_on || !l.night_only) && l.cos_outer > -1.5 && l.radius > 20.0)
        .filter_map(|(k, l)| {
            let i = l.diffuse[0].max(l.diffuse[1]).max(l.diffuse[2]);
            let d = l.pos.distance(cam);
            (d < l.radius * 1.2 && i > 0.0).then(|| (i / (1.0 + d / 60.0), k))
        })
        .collect();
    cand.sort_by(|a, b| b.0.total_cmp(&a.0));
    // Several solids can carry the same lamp (same place and beam): one map each.
    let mut seen: Vec<(Vec3, Vec3)> = Vec::new();
    cand.retain(|&(_, k)| {
        let l = &lights[k];
        let dup = seen.iter().any(|(p, d)| p.distance(l.pos) < 0.5 && d.dot(l.dir) > 0.999);
        if !dup {
            seen.push((l.pos, l.dir));
        }
        !dup
    });
    cand.truncate(SPOT_MAPS);
    cand.into_iter()
        .filter_map(|(_, k)| {
            let l = &lights[k];
            let dir = l.dir.normalize_or_zero();
            if dir == Vec3::ZERO {
                return None;
            }
            let half = l.cos_outer.clamp(-0.99, 0.999).acos().clamp(0.2, 1.4);
            let up = if dir.y.abs() > 0.95 { Vec3::Z } else { Vec3::Y };
            let view = glam::camera::rh::view::look_at_mat4(l.pos, l.pos + dir, up);
            let far = l.radius.min(SPOT_RANGE);
            let proj = glam::camera::rh::proj::directx::perspective(2.0 * half, 1.0, (far * 0.01).clamp(0.5, 10.0), far);
            Some((k, proj * view, far))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the vertex shader leaves of a strip lies nearer than the distance at which a group is dropped.
    #[test]
    fn dropped_blades_are_collapsed_ones() {
        let eye = Vec3::new(10.0, 300.0, -5.0);
        let farthest = Vec2::new(BLADE_REACH, 0.5 * BLADE_REACH).length();
        for a in 0..16 {
            let dir = Vec2::from_angle(a as f32 * 0.4);
            let at = |d: f32| Vec3::new(eye.x + dir.x * d, 9.0, eye.z + dir.y * d);
            assert!(!blades_collapsed(at(farthest + 20.0), 20.0, eye));
            assert!(blades_collapsed(at(1.25 * BLADE_REACH + 20.5), 20.0, eye));
        }
        assert!(farthest < 1.25 * BLADE_REACH);
    }

    /// The scene shader still holds each piece the longer blades replace, once.
    #[test]
    fn longer_blades_find_their_places() {
        let src = include_str!("shader.wgsl");
        for h in BLADE_HOOKS {
            assert_eq!(src.matches(h).count(), 1, "{h}");
        }
        let far = apply(src.to_string(), IMPROVED_GRASS);
        assert!(BLADE_HOOKS.iter().all(|h| !far.contains(h)));
        assert!(BLADES_MELT < BLADE_REACH && BLADES_SHORTER < BLADE_REACH);
    }

    #[test]
    fn screens_have_no_beam() {
        use crate::blocklight::{BlockLight, is_surface_light};
        let light = |file: &str, x: f32| BlockLight {
            pos: Vec3::new(x, 8.0, 0.0),
            dir: Vec3::NEG_Y,
            diffuse: [1.0; 3],
            radius: 48.0,
            k1: 0.0,
            k2: 0.0035,
            one_minus_d2: false,
            cos_inner: 0.7,
            cos_outer: 0.5,
            falloff: 1.0,
            night_only: true,
            source_size: 0.0,
            shadow: 0.0,
            shadow_range: 0.0,
            surface: is_surface_light(&format!(r"Stadium\Media\Light\{file}.Light.Gbx")),
        };
        let files = ["StadiumSpotAdvert", "StadiumspotCP", "StadiumspotScreenInflatable", "StadiumspotGlass", "StadiumSpotLight2", "StadiumspotFabric"];
        let lights: Vec<_> = files.iter().enumerate().map(|(k, f)| light(f, 10.0 * k as f32)).collect();
        assert_eq!(beam_lamps(&lights).iter().map(|l| l.pos.x).collect::<Vec<_>>(), [10.0, 40.0, 50.0]);
    }

    fn validate(src: &str) {
        let module = naga::front::wgsl::parse_str(src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
    }

    #[test]
    fn scene_shader_with_every_effect_validates() {
        for bindless in [true, false] {
            let src = apply(crate::renderer::shader_source(bindless, 1024), IMPROVED_ALL);
            assert!(!src.contains("//#HOOK shadow") && !src.contains("//#HOOK on_car") && !src.contains("//#HOOK water") && !src.contains("//#HOOK spots"));
            assert!(!src.contains("//#HOOK tie") && !src.contains("//#HOOK mirror_tie") && !src.contains("//#HOOK dome") && !src.contains("//#HOOK pano"));
            assert!(!src.contains("//#HOOK cutout") && !src.contains("//#HOOK coverage") && !src.contains("//#HOOK sea"));
            assert!(src.contains("depth > IMP_BLADES);"));
            validate(&src);
        }
    }

    #[test]
    fn off_keeps_the_original_source() {
        let src = crate::renderer::shader_source(true, 1024);
        assert_eq!(apply(src.clone(), 0), src);
        assert_eq!(apply(src.clone(), POST_EFFECTS & !SCENE_EFFECTS), src);
    }

    #[test]
    fn screen_passes_validate() {
        for depth in ["texture_depth_multisampled_2d", "texture_depth_2d"] {
            validate(&include_str!("improved_post.wgsl").replace("DEPTH_TEXTURE", depth));
            let pack = include_str!("improved_post.wgsl").replace("DEPTH_TEXTURE", depth).replace("w *= 0.985;", "w *= p.grade.z;");
            assert!(pack.contains("w *= p.grade.z;"), "shaft decay hook gone");
            validate(&(pack + include_str!("improved_hdr.wgsl")));
        }
        validate(include_str!("pack_host.wgsl"));
    }

    #[test]
    fn strengths_reach_the_scene_globals() {
        let s = ImprovedStrength { shadows: 50, water: 200, ..Default::default() };
        let p = scene_params(IMPROVED_ALL | IMPROVED_SPOT_SHADOWS, &s, 2, false, false);
        assert_eq!(p[0], [0.5, 2.0, 1.0, 1.0]);
        assert_eq!(p[1][0], 2.0);
        assert_eq!((p[1][2], scene_params(IMPROVED_ALL, &s, 0, true, true)[1][2]), (0.0, 1.0));
        assert_eq!(scene_params(0, &s, 0, false, false), [[0.0; 4]; 2]);
    }
}
