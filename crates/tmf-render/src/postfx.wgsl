// Stadium post effects: Bloom (high pass, 1/4 glow, blur, composite) in
// gamma space like TMUF. Colors is neutral for Stadium until its encrypted values are known.

struct Params {
    // scene texel size (xy), glow texel size (zw)
    texel: vec4<f32>,
    // x: 1 = scene/target store linear light (sRGB or float formats), y: high-pass exponent, z: FakeHdrExponent
    misc: vec4<f32>,
    // x: RemapS, y: RemapT, z: 1 = the composite keeps the scene's alpha (improved look), w: half width of the backdrop blur kernel ((taps - 1) / 2)
    remap: vec4<f32>,
    // MediaTracker FxColors: rows of rgb' = M * (c', 1); contrast exponent in x, y = 1 when on
    grade0: vec4<f32>,
    grade1: vec4<f32>,
    grade2: vec4<f32>,
    grade: vec4<f32>,
    // MediaTracker fade: colour (gamma values) and coverage
    fade: vec4<f32>,
};

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var glow: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var<uniform> p: Params;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> VOut {
    let xy = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: VOut;
    o.pos = vec4<f32>(xy * 2.0 - 1.0, 0.0, 1.0);
    o.uv = vec2<f32>(xy.x, 1.0 - xy.y);
    return o;
}

fn srgb_encode(c: vec3<f32>) -> vec3<f32> {
    let x = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    return select(1.055 * pow(x, vec3<f32>(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3<f32>(0.0031308));
}

fn srgb_decode(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0));
    return select(pow((x + 0.055) / 1.055, vec3<f32>(2.4)), x / 12.92, x <= vec3<f32>(0.04045));
}

// Scene colour as TMUF's 8-bit gamma value.
fn scene(uv: vec2<f32>) -> vec3<f32> {
    let c = textureSampleLevel(src, samp, uv, 0.0).rgb;
    return select(c, srgb_encode(c), p.misc.x > 0.5);
}

fn high(c: vec3<f32>) -> vec3<f32> {
    let l = (c.r + c.g + c.b) / 3.0;
    return c * pow(clamp(l + 0.001, 0.0, 1.0), p.misc.y);
}

// High pass of the 4x4 scene pixels under one glow texel (four bilinear taps).
@fragment
fn fs_high(i: VOut) -> @location(0) vec4<f32> {
    let d = p.texel.xy;
    let c = high(scene(i.uv + vec2<f32>(-d.x, -d.y))) + high(scene(i.uv + vec2<f32>(d.x, -d.y)))
        + high(scene(i.uv + vec2<f32>(-d.x, d.y))) + high(scene(i.uv + vec2<f32>(d.x, d.y)));
    return vec4<f32>(c * 0.25, 1.0);
}

// TexRender_BlurHV: BlurSize 7 taps, w_i = A^-((i - 3) / 3)^2 with A = 2,
// normalised to 1. The original pairs neighbours into 4 bilinear taps; 7 point taps give the same sum.
fn blur_pair(uv: vec2<f32>, o: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(src, samp, uv + o, 0.0).rgb + textureSampleLevel(src, samp, uv - o, 0.0).rgb;
}

fn blur(uv: vec2<f32>, dir: vec2<f32>) -> vec4<f32> {
    let c = textureSampleLevel(src, samp, uv, 0.0).rgb * 0.18792 + blur_pair(uv, dir) * 0.17399
        + blur_pair(uv, dir * 2.0) * 0.13809 + blur_pair(uv, dir * 3.0) * 0.09396;
    return vec4<f32>(c, 1.0);
}

@fragment
fn fs_blur_h(i: VOut) -> @location(0) vec4<f32> {
    return blur(i.uv, vec2<f32>(p.texel.z, 0.0));
}

@fragment
fn fs_blur_v(i: VOut) -> @location(0) vec4<f32> {
    return blur(i.uv, vec2<f32>(0.0, p.texel.w));
}

// Backdrop blur behind in-race dialogs (`BackgroundRenderBlur`, 512 x 512): the finished scene
// stretched down, then the same TexRender_BlurHV kernel as the bloom (w = 2^-((i / half)^2),
// normalised) with the overlay's tap count. Blurred in gamma values; the last pass writes the
// target's colour space.
const OV_TEXEL: f32 = 1.0 / 512.0;

@fragment
fn fs_ov_down(i: VOut) -> @location(0) vec4<f32> {
    let d = vec2<f32>(0.25 * OV_TEXEL);
    let c = scene(i.uv + vec2<f32>(-d.x, -d.y)) + scene(i.uv + vec2<f32>(d.x, -d.y))
        + scene(i.uv + vec2<f32>(-d.x, d.y)) + scene(i.uv + vec2<f32>(d.x, d.y));
    return vec4<f32>(c * 0.25, 1.0);
}

@fragment
fn fs_ov_show(i: VOut) -> @location(0) vec4<f32> {
    return vec4<f32>(textureSampleLevel(src, samp, i.uv, 0.0).rgb, 1.0);
}

fn ov_blur(uv: vec2<f32>, dir: vec2<f32>) -> vec3<f32> {
    let half_w = max(p.remap.w, 1.0);
    let n = i32(half_w);
    var acc = vec3<f32>(0.0);
    var sum = 0.0;
    for (var k = -n; k <= n; k++) {
        let x = f32(k) / half_w;
        let w = exp2(-x * x);
        acc += textureSampleLevel(src, samp, uv + dir * f32(k), 0.0).rgb * w;
        sum += w;
    }
    return acc / sum;
}

@fragment
fn fs_ov_blur_h(i: VOut) -> @location(0) vec4<f32> {
    return vec4<f32>(ov_blur(i.uv, vec2<f32>(OV_TEXEL, 0.0)), 1.0);
}

@fragment
fn fs_ov_blur_v(i: VOut) -> @location(0) vec4<f32> {
    let o = ov_blur(i.uv, vec2<f32>(0.0, OV_TEXEL));
    return vec4<f32>(select(o, srgb_decode(o), p.misc.x > 0.5), 1.0);
}

// Colors with the MediaTracker near set: contrast curve, then the colour matrix.
fn colors(c: vec3<f32>) -> vec3<f32> {
    let x = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let q = p.grade.x;
    let y = select(0.5 * pow(2.0 * x, vec3<f32>(q)), 1.0 - 0.5 * pow(2.0 * (1.0 - x), vec3<f32>(q)), x > vec3<f32>(0.5));
    let r = vec3<f32>(dot(p.grade0.xyz, y) + p.grade0.w, dot(p.grade1.xyz, y) + p.grade1.w, dot(p.grade2.xyz, y) + p.grade2.w);
    return clamp(r, vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fs_composite(i: VOut) -> @location(0) vec4<f32> {
    let c = scene(i.uv);
    let l = (c.r + c.g + c.b) / 3.0;
    let k = clamp((1.0 - pow(l, p.misc.z)) * p.remap.x + p.remap.y, 0.0, 1.0);
    var o = c + textureSampleLevel(glow, samp, i.uv, 0.0).rgb * k;
    if (p.grade.y > 0.5) {
        o = colors(o);
    }
    o = mix(o, p.fade.rgb, p.fade.a);
    let alpha = select(1.0, textureSampleLevel(src, samp, i.uv, 0.0).a, p.remap.z > 0.5);
    return vec4<f32>(select(o, srgb_decode(o), p.misc.x > 0.5), alpha);
}
