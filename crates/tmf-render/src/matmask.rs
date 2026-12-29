//! TMVS material classes (MIT): what TMVS's plugin tags into the stencil per draw (engine.cpp:1520 classify,
//! 1776 materialOf, selflit.h isBoosterPad, pipeline.h:178-207) and the mask the chain reads (pipeline.cpp:1288-1345
//! buildMaterialMask). Here the class rides in `GpuMaterial::class` bits 8..15 and the main pass writes it into an
//! extra target while the chain runs (`Mask`).

pub(crate) const OTHER: u32 = 0;
pub(crate) const LIGHT: u32 = 1;
pub(crate) const CAR: u32 = 2;
pub(crate) const GLASS: u32 = 3;
pub(crate) const GRASS: u32 = 4;
pub(crate) const WATER: u32 = 5;
pub(crate) const NEON: u32 = 6;
pub(crate) const DIRT: u32 = 7;
/// A booster pad (Pipeline::kSelfLitIdFlag).
pub(crate) const SELF_LIT: u32 = 0x80;
/// Shift of the class byte in `GpuMaterial::class`.
pub(crate) const SHIFT: u32 = 8;

/// The main pass's tag target: r class / 255, g light added on top, b booster pad (stencil bits kAddedLightBit and
/// kSelfLitBit as channels; write masks and max blending stand in for the stencil writes).
pub(crate) const TAG_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// The mask the chain reads (`m_materials`, A8R8G8B8).
pub(crate) const MASK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

fn starts_ci(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len() && s.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

fn vehicles(path: &str) -> bool {
    path.contains("Vehicles\\") || path.contains("Vehicles/")
}

/// engine.cpp:1520 classify: the class of a shader file.
fn classify(shader: &str) -> u32 {
    let file = file_name(shader);
    if shader.contains("\\Menu") || shader.contains("/Menu") {
        return OTHER;
    }
    if starts_ci(file, "TSelfI") {
        return LIGHT;
    }
    if vehicles(shader) {
        if file.contains("Light") {
            return LIGHT;
        }
        if starts_ci(file, "Particle") || starts_ci(file, "WheelMarks") {
            return OTHER;
        }
        return if file.contains("Glass") { GLASS } else { CAR };
    }
    if starts_ci(file, "Grass") {
        return GRASS;
    }
    if starts_ci(file, "Soil") {
        return DIRT;
    }
    let sea = file.find("Sea").is_some_and(|i| file.as_bytes().get(i + 3) != Some(&b't'));
    if sea || file.contains("Water") { WATER } else { OTHER }
}

/// engine.cpp:1581 neonTexture.
fn neon_texture(path: &str) -> bool {
    let file = file_name(path);
    starts_ci(file, "StadiumRoadBorder") || starts_ci(file, "StadiumRoadCircuitBorder")
}

/// selflit.h isBoosterPad: "turbo" in the shader's file name or the diffuse (first) texture's.
fn booster_pad(shader: &str, first_texture: Option<&str>) -> bool {
    if shader.contains("\\Menu") || shader.contains("/Menu") {
        return false;
    }
    let turbo = |s: &str| s.to_ascii_lowercase().contains("turbo");
    turbo(file_name(shader)) || first_texture.is_some_and(|t| turbo(file_name(t)))
}

/// engine.cpp:1776 materialOf plus the booster pad flag: `shader` the shader file, `textures` the material's
/// bitmap paths (the diffuse first).
pub(crate) fn material_class(shader: &str, textures: &[&str]) -> u32 {
    let mut c = classify(shader);
    if c == OTHER && textures.iter().any(|t| neon_texture(t)) {
        c = NEON;
    }
    // engine.cpp:1766 detailGrassMaterial: VDep fences with grass-fence textures.
    if c == OTHER && starts_ci(file_name(shader), "VDep") && textures.iter().any(|t| t.to_ascii_lowercase().contains("grassfence")) {
        c = GRASS;
    }
    c | if booster_pad(shader, textures.first().copied()) { SELF_LIT } else { 0 }
}

/// The class bits of a described material: its shader file and textures, the diffuse first.
pub(crate) fn of_desc(d: &crate::material::MaterialDesc) -> u32 {
    let diffuse = d.bitmap("Diffuse");
    let mut textures: Vec<&str> = diffuse.into_iter().collect();
    textures.extend(d.bitmaps.iter().map(|(_, p)| p.as_str()).filter(|p| Some(*p) != diffuse));
    material_class(&d.shader, &textures) << SHIFT
}

/// Fragment entries of the scene shader that tag, and their tag (location 1; `i` is the entry's input).
pub(crate) const SCENE_TAGS: [(&str, &str); 9] = [
    ("fs_opaque", "tmvs_tag_solid(i.mat)"),
    ("fs_alphatest", "tmvs_tag_solid(i.mat)"),
    ("fs_alphatest_a2c", "tmvs_tag_solid(i.mat)"),
    ("fs_cut_color", "tmvs_tag_solid(i.mat)"),
    ("fs_water", "tmvs_tag_solid(i.mat)"),
    ("fs_blend", "tmvs_tag_pad(i.mat)"),
    ("fs_additive", "vec4<f32>(0.0, 1.0, 0.0, 0.0)"),
    ("fs_sprite_cutout", "vec4<f32>(0.0)"),
    ("fs_sprite_color", "vec4<f32>(0.0)"),
];
pub(crate) const PARTICLE_TAGS: [(&str, &str); 2] =
    [("fs_particle_add", "vec4<f32>(0.0, 1.0, 0.0, 0.0)"), ("fs_particle_nofog", "vec4<f32>(0.0, 1.0, 0.0, 0.0)")];

/// How the scene draws of fragment entry `fs` tag (`SCENE_TAGS`, `PARTICLE_TAGS` for the additive ones).
pub(crate) fn tag_of(fs: &str) -> Tag {
    match fs {
        "fs_opaque" | "fs_alphatest" | "fs_alphatest_a2c" | "fs_cut_color" | "fs_water" | "fs_sprite_cutout" | "fs_sprite_color" => Tag::Solid,
        "fs_blend" => Tag::Pad,
        "fs_additive" => Tag::Added,
        _ => Tag::None,
    }
}

/// The scene shader's tag functions (class byte of `Material::kind`).
pub(crate) const SCENE_TAG_FNS: &str = "
fn tmvs_tag_solid(mat: u32) -> vec4<f32> {
    let c = materials[mat].kind >> 8u;
    return vec4<f32>(f32(c & 7u) / 255.0, 0.0, select(0.0, 1.0, (c & 0x80u) != 0u), 0.0);
}
fn tmvs_tag_pad(mat: u32) -> vec4<f32> {
    return vec4<f32>(0.0, 0.0, select(0.0, 1.0, ((materials[mat].kind >> 8u) & 0x80u) != 0u), 0.0);
}
";

/// How a draw changes the tag target, as TMVS's plugin changes the stencil (plugin.cpp:6994-7030).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tag {
    /// No depth test or nothing to tag (`untagStencil`).
    None,
    /// Depth writes: its class and pad flag replace what was there.
    Solid,
    /// Blended without depth writes: only a booster pad's bit.
    Pad,
    /// One-one blending without depth writes: the "added light" bit.
    Added,
}

impl Tag {
    pub(crate) fn target(self) -> wgpu::ColorTargetState {
        let max = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Max };
        let (blend, write_mask) = match self {
            Tag::None => (None, wgpu::ColorWrites::empty()),
            Tag::Solid => (None, wgpu::ColorWrites::ALL),
            Tag::Pad => (Some(wgpu::BlendState { color: max, alpha: max }), wgpu::ColorWrites::BLUE),
            Tag::Added => (Some(wgpu::BlendState { color: max, alpha: max }), wgpu::ColorWrites::GREEN),
        };
        wgpu::ColorTargetState { format: TAG_FORMAT, blend, write_mask }
    }
}

/// `src` with each fragment entry of `entries` turned into a function and an entry of the same name that also writes
/// its tag to location 1. Entries must read `@fragment` then `fn name(...) -> @location(0) vec4<f32>`.
pub(crate) fn tag_source(src: &str, entries: &[(&str, &str)], extra: &str) -> String {
    let mut s = src.replace("\r\n", "\n");
    let mut wrappers = String::from("\nstruct TmvsTagOut {\n    @location(0) c: vec4<f32>,\n    @location(1) t: vec4<f32>,\n}\n");
    wrappers.push_str(extra);
    for (name, tag) in entries {
        let head = format!("@fragment\nfn {name}(");
        let Some(at) = s.find(&head) else { panic!("tag_source: no entry {name}") };
        let open = at + head.len();
        let mut depth = 1;
        let mut close = open;
        for (k, ch) in s[open..].char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                close = open + k;
                break;
            }
        }
        let ret = " -> @location(0) vec4<f32>";
        assert!(s[close + 1..].starts_with(ret), "tag_source: {name} returns something else");
        let params = s[open..close].to_string();
        let mut plain = Vec::new();
        let mut args = Vec::new();
        for p in params.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let mut q = p;
            while let Some(rest) = q.strip_prefix('@') {
                let end = rest.find(')').map_or(rest.find(' ').unwrap_or(rest.len()), |e| e + 1);
                q = rest[end..].trim_start();
            }
            args.push(q.split(':').next().unwrap_or("").trim().to_string());
            plain.push(q.to_string());
        }
        s.replace_range(at..close + 1 + ret.len(), &format!("fn {name}_untagged({}) -> vec4<f32>", plain.join(", ")));
        wrappers.push_str(&format!(
            "@fragment\nfn {name}({params}) -> TmvsTagOut {{\n    var o: TmvsTagOut;\n    o.c = {name}_untagged({});\n    o.t = {tag};\n    return o;\n}}\n",
            args.join(", ")
        ));
    }
    s.push_str(&wrappers);
    s
}

/// The tag target the main pass draws into and the mask made from it (`buildMaterialMask`).
pub(crate) struct Mask {
    pub size: (u32, u32),
    pub samples: u32,
    pub tag: wgpu::TextureView,
    pub mask: wgpu::TextureView,
    pipe: wgpu::RenderPipeline,
    bind: wgpu::BindGroup,
}

impl Mask {
    pub(crate) fn new(device: &crate::dev::Dev, size: (u32, u32), samples: u32) -> Self {
        let mk = |label, format, samples, usage| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width: size.0.max(1), height: size.1.max(1), depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: samples,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let rt = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let tag = mk("tmf-render-tmvs-tag", TAG_FORMAT, samples, rt);
        let mask = mk("tmf-render-tmvs-materials", MASK_FORMAT, 1, rt);
        let ms = samples > 1;
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tmf-render-tmvs-mask"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: ms,
                },
                count: None,
            }],
        });
        let src = MASK_WGSL.replace("TAG_TEXTURE", if ms { "texture_multisampled_2d<f32>" } else { "texture_2d<f32>" });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tmf-render-tmvs-mask"),
            source: wgpu::ShaderSource::Wgsl(src.into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tmf-render-tmvs-mask"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("tmf-render-tmvs-mask"),
            layout: Some(&layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: MASK_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tmf-render-tmvs-mask"),
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&tag) }],
        });
        Mask { size, samples, tag, mask, pipe, bind }
    }

    /// The main pass's tag attachment (cleared: class Other, no bits).
    pub(crate) fn attachment(&self) -> wgpu::RenderPassColorAttachment<'_> {
        wgpu::RenderPassColorAttachment {
            view: &self.tag,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
        }
    }

    pub(crate) fn encode(&self, encoder: &mut wgpu::CommandEncoder) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("tmf-render-tmvs-mask"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.mask,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipe);
        pass.set_bind_group(0, &self.bind, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// pipeline.cpp:1307-1345: the clear (g kNotNeonG: the neon strips are known by their material), one colour per
/// class, then alpha 1 under added light and kSelfLitAlpha / kSelfLitAddedAlpha on booster pads. Sample 0 of each
/// pixel stands in for the stencil test.
const MASK_WGSL: &str = "
@group(0) @binding(0) var tag: TAG_TEXTURE;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let xy = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(xy * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let t = textureLoad(tag, vec2<i32>(p.xy), 0);
    let c = u32(round(t.r * 255.0)) & 7u;
    var g = 28.0;
    if (c == 2u) { g = 255.0; } else if (c == 3u) { g = 128.0; } else if (c == 4u) { g = 64.0; } else if (c == 7u) { g = 77.0; } else if (c == 6u) { g = 0.0; }
    let added = t.g > 0.5;
    var a = select(0.0, 1.0, added);
    if (t.b > 0.5) { a = select(0.5, 0.75, added); }
    return vec4<f32>(select(0.0, 1.0, c == 1u), g / 255.0, select(0.0, 1.0, c == 5u), a);
}
";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_as_tmvs() {
        assert_eq!(material_class(r"Techno\Media\Shader\TSelfI TDiffA PX2 PC3.Shader.Gbx", &[]), LIGHT);
        assert_eq!(material_class(r"Vehicles\Media\Shader\SportCarGlassPC3.Shader.Gbx", &[]), GLASS);
        assert_eq!(material_class(r"Vehicles\Media\Shader\SportCarRearLightsPC3.Shader.Gbx", &[]), LIGHT);
        assert_eq!(material_class(r"Vehicles\Media\Shader\CarSkin.Shader.Gbx", &[]), CAR);
        assert_eq!(material_class(r"Vehicles\Media\Shader\WheelMarks.Shader.Gbx", &[]), OTHER);
        assert_eq!(material_class(r"Stadium\Media\Shader\GrassPC3.Shader.Gbx", &[]), GRASS);
        assert_eq!(material_class(r"Stadium\Media\Shader\SoilGen21.Shader.Gbx", &[]), DIRT);
        assert_eq!(material_class(r"Island\Media\Shader\SeaPC2.Shader.Gbx", &[]), WATER);
        assert_eq!(material_class(r"Stadium\Media\Shader\StadiumSeats.Shader.Gbx", &[]), OTHER);
        assert_eq!(
            material_class(r"Techno2\Media\Shader\TDiff_Spec_Nrm TOcc CSpecSoft.Shader.Gbx", &[r"Stadium\Media\Texture\StadiumRoadBorderD.dds"]),
            NEON
        );
        assert_eq!(
            material_class(r"Techno2\Media\Shader\TDiff_Spec_Nrm.Shader.Gbx", &[r"Stadium\Media\Texture\StadiumRoadTurboD.dds"]),
            SELF_LIT
        );
        assert_eq!(
            material_class(
                r"Techno2\Media\Shader\TDiff_Spec_Nrm.Shader.Gbx",
                &[r"Stadium\Media\Texture\StadiumRoadFreeWheelingD.dds", r"Stadium\Media\Texture\StadiumRoadTurboN.dds"]
            ),
            OTHER
        );
    }

    #[test]
    fn tagged_scene_shader_validates() {
        let src = tag_source(&crate::renderer::shader_source(true, 1024), &SCENE_TAGS, SCENE_TAG_FNS);
        naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
        let p = tag_source(&crate::particles::source(), &PARTICLE_TAGS, "");
        naga::front::wgsl::parse_str(&p).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&p)));
        for t in ["texture_multisampled_2d<f32>", "texture_2d<f32>"] {
            let m = MASK_WGSL.replace("TAG_TEXTURE", t);
            naga::front::wgsl::parse_str(&m).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&m)));
        }
    }
}
