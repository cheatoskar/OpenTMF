struct Locals {
    screen_size: vec2<f32>, // in Punkten (egui-Einheiten)
    pad: vec2<f32>,
};
@group(0) @binding(0) var<uniform> r_locals: Locals;

struct VsOut {
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>, // sRGB-gamma, vormultipliziert
    @builtin(position) position: vec4<f32>,
};

@vertex
fn vs_main(
    @location(0) a_pos: vec2<f32>,
    @location(1) a_uv: vec2<f32>,
    @location(2) a_color: vec4<f32>,
) -> VsOut {
    var out: VsOut;
    out.uv = a_uv;
    out.color = a_color;
    out.position = vec4<f32>(
        2.0 * a_pos.x / r_locals.screen_size.x - 1.0,
        1.0 - 2.0 * a_pos.y / r_locals.screen_size.y,
        0.0,
        1.0,
    );
    return out;
}

@group(1) @binding(0) var r_tex: texture_2d<f32>;
@group(1) @binding(1) var r_samp: sampler;

fn linear_from_gamma(srgb: vec3<f32>) -> vec3<f32> {
    let cutoff = srgb < vec3<f32>(0.04045);
    let lower = srgb / vec3<f32>(12.92);
    let higher = pow((srgb + vec3<f32>(0.055)) / vec3<f32>(1.055), vec3<f32>(2.4));
    return select(higher, lower, cutoff);
}

// Ziel ist ein sRGB-Format (die Hardware kodiert beim Schreiben): erst nach linear umrechnen.
@fragment
fn fs_srgb_target(in: VsOut) -> @location(0) vec4<f32> {
    let c = in.color * textureSample(r_tex, r_samp, in.uv);
    return vec4<f32>(linear_from_gamma(c.rgb), c.a);
}

// Ziel ist ein Unorm-Format: Gammawerte direkt schreiben.
@fragment
fn fs_gamma_target(in: VsOut) -> @location(0) vec4<f32> {
    return in.color * textureSample(r_tex, r_samp, in.uv);
}
