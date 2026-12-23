// Improved look, sky: volumetric clouds in front of a warm, clear sky instead of the original's cloud sprites, in the
// main pass where those are drawn, so glass, smoke and lights still draw over them. Ported from TMVS (shaders/tmvs.hlsl:
// clearSkyBase, tonemap; the clouds: skyclouds.wgsl) (MIT), see docs/release/public/THIRD_PARTY_LICENSES.md.

struct Params {
    inv_vp: mat4x4<f32>,
    // last frame's view projection
    prev_vp: mat4x4<f32>,
    // camera position, share of the new frame in the history
    cam: vec4<f32>,
    // towards the sun, daylight
    sun: vec4<f32>,
    // sunlight on the clouds (linear), time (s)
    light: vec4<f32>,
    // light of the sky on the clouds (linear), jitter frame
    ambient: vec4<f32>,
    // coverage, base (m), thickness (m), steps
    clouds: vec4<f32>,
    // colour of the sun disc and its halo (linear), glow
    disc: vec4<f32>,
    // share of the clear sky, share of the clouds, target stores linear light, warm
    mix: vec4<f32>,
    // how much the clouds thin out around the sun
    sky: vec4<f32>,
};

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var samp_wrap: sampler;
@group(0) @binding(3) var noise: texture_3d<f32>;
// The previous frame's clouds in the march, this frame's in the main pass.
@group(0) @binding(4) var tex: texture_2d<f32>;

const PI = 3.14159265;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

// At the far plane (reversed depth).
@vertex
fn vs_sky(@builtin(vertex_index) i: u32) -> VOut {
    let xy = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0;
    var o: VOut;
    o.pos = vec4<f32>(xy, 0.0, 1.0);
    o.ndc = xy;
    return o;
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn srgb_encode(c: vec3<f32>) -> vec3<f32> {
    let x = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    return select(1.055 * pow(x, vec3<f32>(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3<f32>(0.0031308));
}

fn hg(mu: f32, g: f32) -> f32 {
    let g2 = g * g;
    return (1.0 - g2) / (4.0 * PI * pow(abs(1.0 + g2 - 2.0 * g * mu), 1.5));
}

fn view_dir(ndc: vec2<f32>) -> vec3<f32> {
    let h = p.inv_vp * vec4<f32>(ndc, 1.0, 1.0);
    return normalize(h.xyz / h.w - p.cam.xyz);
}

fn cloud_noise(q: vec3<f32>) -> vec4<f32> {
    return textureSampleLevel(noise, samp_wrap, q, 0.0);
}

// The clouds (`cloud_march`) at half resolution, with a history.
@fragment
fn fs_march(i: VOut) -> @location(0) vec4<f32> {
    let rd = view_dir(i.ndc);
    let cam = p.cam.xyz;
    var c: CloudSky;
    c.cam = cam;
    c.sun = p.sun.xyz;
    c.light = p.light.rgb;
    c.ambient = p.ambient.rgb;
    c.coverage = p.clouds.x;
    c.base = p.clouds.y;
    c.thick = p.clouds.z;
    c.steps = p.clouds.w;
    c.jitter = fract(52.9829189 * fract(dot(floor(i.pos.xy), vec2<f32>(0.06711056, 0.00583715))) + p.ambient.w * 0.618034);
    c.wind = p.light.w;
    c.gap = p.sky.x;
    let ray = cloud_march(rd, c);
    if (p.cam.w >= 1.0 || ray.hit <= 0.0) {
        return ray.color;
    }
    let at = p.prev_vp * vec4<f32>(cam + rd * ray.hit, 1.0);
    let uv = vec2<f32>(at.x, -at.y) / max(at.w, 1e-6) * 0.5 + 0.5;
    if (at.w <= 0.0 || any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) {
        return ray.color;
    }
    return mix(textureSampleLevel(tex, samp, uv, 0.0), ray.color, p.cam.w);
}

// `clearSkyBase`
fn clear_sky(rd: vec3<f32>) -> vec3<f32> {
    let y = max(rd.y, 0.0);
    let elev = p.sun.y;
    let day = saturate(elev * 4.0 + 0.3);
    var zenith = mix(vec3<f32>(0.02, 0.03, 0.08), vec3<f32>(0.12, 0.3, 0.75), day);
    let t = saturate(elev * 3.0);
    let warm = p.mix.w;
    var horizon = mix(vec3<f32>(0.9, 0.45, 0.25), vec3<f32>(0.6, 0.78, 1.0), t);
    horizon = mix(horizon, mix(vec3<f32>(1.0, 0.53, 0.2), vec3<f32>(0.6, 0.78, 1.0), t * t), warm);
    zenith *= mix(vec3<f32>(1.0), vec3<f32>(1.15, 1.0, 0.78), warm);
    horizon *= mix(0.15, 1.0, day);
    var col = mix(horizon, zenith, pow(y, mix(0.45, 0.65, warm)));
    let mu = saturate(dot(rd, p.sun.xyz));
    col += p.disc.rgb * (hg(mu, 0.75) * 0.25 + pow(mu, 8.0) * 0.4) * day * p.disc.w;
    return col;
}

fn shoulder(x: vec3<f32>, knee: f32) -> vec3<f32> {
    let room = 1.0 - knee;
    let s = knee + room * (1.0 - exp(-max(x - knee, vec3<f32>(0.0)) / room));
    return select(s, x, x < vec3<f32>(knee));
}

fn tonemap(x: vec3<f32>) -> vec3<f32> {
    let peak = max(x.r, max(x.g, x.b));
    return mix(shoulder(x, 0.65), x * (shoulder(vec3<f32>(peak), 0.65).x / max(peak, 1e-5)), 0.5);
}

fn out_of(c: vec3<f32>) -> vec3<f32> {
    let m = tonemap(c);
    return select(srgb_encode(m), m, p.mix.z > 0.5);
}

// Over the original's sky (blend: one, source alpha; the target's alpha is left alone).
@fragment
fn fs_sky(i: VOut) -> @location(0) vec4<f32> {
    let rd = view_dir(i.ndc);
    let uv = vec2<f32>(i.ndc.x, -i.ndc.y) * 0.5 + 0.5;
    // A tent of a texel: the march's jitter shows as a pattern along thin edges.
    let o = 0.75 / vec2<f32>(textureDimensions(tex));
    let c = (textureSampleLevel(tex, samp, uv - o, 0.0) + textureSampleLevel(tex, samp, uv + o, 0.0)
        + textureSampleLevel(tex, samp, uv + vec2<f32>(o.x, -o.y), 0.0) + textureSampleLevel(tex, samp, uv + vec2<f32>(-o.x, o.y), 0.0)) * 0.25;
    let a = (1.0 - c.a) * p.mix.y;
    let cloud = out_of(c.rgb / max(1.0 - c.a, 1e-3));
    let w = p.mix.x;
    let clear = out_of(clear_sky(rd));
    // The glare around the sun, which a cloud in front only softens: without it the brightest part of the sky is lost.
    let mu = saturate(dot(rd, p.sun.xyz));
    let glare = p.disc.rgb * (pow(mu, 900.0) * 0.55 + pow(mu, 90.0) * 0.16) * p.mix.w * p.mix.y * (1.0 - 0.6 * a);
    return vec4<f32>(cloud * a + clear * w * (1.0 - a) + glare, (1.0 - a) * (1.0 - w));
}
