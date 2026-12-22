// TMVS RenderScale's upscale (tmvs.hlsl:5460-5510), after tmvs/easu.wgsl. Reads and writes display values.
struct Pass {
    // EASU: the small image's w, h, 1/w, 1/h; RCAS: the screen's texel size, sharpness
    Pass0: vec4<f32>,
    // the target encodes sRGB itself
    linear: vec4<f32>,
};

@group(0) @binding(0) var<uniform> pc: Pass;
@group(0) @binding(1) var smp_pt: sampler;
@group(0) @binding(2) var s0: texture_2d<f32>;

fn tex(t: texture_2d<f32>, uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(t, smp_pt, uv, 0.0);
}

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> VOut {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return VOut(vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0), uv);
}

fn out(c: vec3<f32>) -> vec4<f32> {
    if (pc.linear.x > 0.5) {
        let lo = c / 12.92;
        let hi = pow((max(c, vec3<f32>(0.0)) + 0.055) / 1.055, vec3<f32>(2.4));
        return vec4<f32>(select(hi, lo, c <= vec3<f32>(0.04045)), 1.0);
    }
    return vec4<f32>(c, 1.0);
}

// tmvs.hlsl:5467
@fragment
fn PS_FsrEasu(i: VOut) -> @location(0) vec4<f32> {
    return out(easuSample(s0, i.uv, pc.Pass0));
}

// tmvs.hlsl:5476
@fragment
fn PS_FsrRcas(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let t = pc.Pass0.xy;
    let b = tex(s0, uv + vec2<f32>(0.0, -t.y)).rgb;
    let d = tex(s0, uv + vec2<f32>(-t.x, 0.0)).rgb;
    let e = tex(s0, uv).rgb;
    let f = tex(s0, uv + vec2<f32>(t.x, 0.0)).rgb;
    let h = tex(s0, uv + vec2<f32>(0.0, t.y)).rgb;
    let bL = b.b * 0.5 + (b.r * 0.5 + b.g);
    let dL = d.b * 0.5 + (d.r * 0.5 + d.g);
    let eL = e.b * 0.5 + (e.r * 0.5 + e.g);
    let fL = f.b * 0.5 + (f.r * 0.5 + f.g);
    let hL = h.b * 0.5 + (h.r * 0.5 + h.g);
    let range = max(max(max(bL, dL), max(eL, fL)), hL) - min(min(min(bL, dL), min(eL, fL)), hL);
    var nz = saturate(abs(0.25 * (bL + dL + fL + hL) - eL) / max(range, 1e-5));
    nz = 1.0 - 0.5 * nz;
    let mn4 = min(min(b, d), min(f, h));
    let mx4 = max(max(b, d), max(f, h));
    let hitMin = min(mn4, e) / max(4.0 * mx4, vec3<f32>(1e-5));
    let hitMax = (1.0 - max(mx4, e)) / min(4.0 * mn4 - 4.0, vec3<f32>(-1e-5));
    let lobeRGB = max(-hitMin, hitMax);
    // 0.1875 = 1/4 - 1/16: AMD's limit
    let lobe = max(-0.1875, min(max(lobeRGB.r, max(lobeRGB.g, lobeRGB.b)), 0.0)) * pc.Pass0.z * nz;
    return out((lobe * (b + d + f + h) + e) / (4.0 * lobe + 1.0));
}
