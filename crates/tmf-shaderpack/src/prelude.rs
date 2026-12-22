//! The WGSL every pass gets (spec 8.3): `struct Frame` without matrices or camera position (TMX, spec 10), the
//! generated `struct Params`, the shared sampler, `linear_depth`, `view_ray` and the full-screen vertex stage.

use crate::{Param, ParamType};

/// Name of the host's vertex entry point (full-screen triangle).
pub const VS_ENTRY: &str = "otmf_vs_full";

/// `struct Frame` field names in order; each is a `vec4<f32>` (the host's uniform is `[[f32; 4]; N]`).
pub const FRAME_FIELDS: [&str; 11] =
    ["size", "time", "depth_lin", "view", "sun", "sun_color", "sun_view", "fog", "mood", "exposure", "mode"];

pub const PRELUDE: &str = r#"
// ---- OpenTMF shader-pack prelude (docs/PLUGIN-API.md 8.3) ----
struct Frame {
    size: vec4<f32>,       // w, h, 1/w, 1/h
    time: vec4<f32>,       // seconds (video clock in the export), delta, frame number, jitter index
    depth_lin: vec4<f32>,  // near, far (0 = infinite), a, b: linear_depth(d) = a / (d + b), reversed Z
    view: vec4<f32>,       // tan(fov_x / 2), tan(fov_y / 2), aspect, 0
    sun: vec4<f32>,        // sun on the image (uv, y down), z: on-screen weight 0..1, w: above the horizon 0..1
    sun_color: vec4<f32>,  // linear, w: 1 = moon
    sun_view: vec4<f32>,   // towards the sun in camera space (x right, y up, z forward), w = 0
    fog: vec4<f32>,        // fog colour linear, w: the original's fog density (1 / fog end distance)
    mood: vec4<f32>,       // x: 0 Sunrise 1 Day 2 Sunset 3 Night, y: night 0..1, z: sunset 0..1, w: improved look on
    exposure: vec4<f32>,   // x: host exposure, y: host tone-curve knee, z: slot (0 after-scene, 1 hdr), w: 1 = a pack owns the tone curve
    mode: vec4<f32>,       // x: 0 race, 1 replay, 2 replay editor, 3 video export, 4 menu, w: 1 = photo mode
}
@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<uniform> params: Params;
@group(0) @binding(2) var samp: sampler;

// Metres along the view axis in front of the camera.
fn linear_depth(d: f32) -> f32 {
    return frame.depth_lin.z / max(d + frame.depth_lin.w, 1e-9);
}

// Camera space, z = 1 (distance = linear_depth(d) * length(view_ray(uv))); no world coordinates.
fn view_ray(uv: vec2<f32>) -> vec3<f32> {
    return vec3<f32>((uv.x * 2.0 - 1.0) * frame.view.x, (1.0 - uv.y * 2.0) * frame.view.y, 1.0);
}

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn otmf_vs_full(@builtin(vertex_index) i: u32) -> VsOut {
    let xy = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: VsOut;
    o.pos = vec4<f32>(xy * 2.0 - 1.0, 0.0, 1.0);
    o.uv = vec2<f32>(xy.x, 1.0 - xy.y);
    return o;
}
"#;

pub(crate) fn params_struct(params: &[Param]) -> String {
    let mut s = String::from("struct Params {\n");
    for p in params {
        let ty = match p.ty {
            ParamType::Float => "f32",
            ParamType::Color | ParamType::Vec4 => "vec4<f32>",
            _ => "i32",
        };
        s.push_str(&format!("    {}: {ty},\n", p.name));
    }
    if params.is_empty() {
        s.push_str("    otmf_pad: vec4<f32>,\n");
    }
    s.push_str("}\n");
    s
}

/// The pack's file first: WGSL declarations are order-free, so naga's line numbers stay the file's.
pub(crate) fn assemble(file: &str, params_wgsl: &str) -> String {
    format!("{file}\n{PRELUDE}\n{params_wgsl}")
}

/// Parses and validates one module and rejects what packs may not use (spec 8.3).
pub(crate) fn check(src: &str) -> Result<naga::Module, String> {
    let module = naga::front::wgsl::parse_str(src).map_err(|e| e.emit_to_string(src))?;
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::default())
        .validate(&module)
        .map_err(|e| e.emit_to_string(src))?;
    for (_, g) in module.global_variables.iter() {
        let name = g.name.as_deref().unwrap_or("?");
        match g.space {
            naga::AddressSpace::Storage { .. } => return Err(format!("{name}: storage buffers are not allowed")),
            naga::AddressSpace::Immediate => return Err(format!("{name}: immediates are not allowed")),
            naga::AddressSpace::WorkGroup | naga::AddressSpace::TaskPayload => {
                return Err(format!("{name}: only fragment shaders are allowed"));
            }
            _ => {}
        }
        if let Some(b) = &g.binding {
            let prelude = b.group == 0 && matches!(name, "frame" | "params" | "samp");
            if !prelude && b.group != 1 {
                return Err(format!("{name}: bindings go to @group(1) (inputs in plugin.json order)"));
            }
        }
    }
    for (_, t) in module.types.iter() {
        match &t.inner {
            naga::TypeInner::Atomic(_) => return Err("atomics are not allowed".into()),
            naga::TypeInner::Image { class: naga::ImageClass::Storage { .. }, .. } => {
                return Err("storage textures are not allowed".into());
            }
            _ => {}
        }
    }
    if module.entry_points.iter().any(|e| e.stage != naga::ShaderStage::Fragment && e.name != crate::VS_ENTRY) {
        return Err("only fragment entry points are allowed".into());
    }
    Ok(module)
}
