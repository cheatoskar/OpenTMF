// Improved look, screen passes (graphics option; off = not run). The finished frame (after the original's bloom)
// gets ambient occlusion from the depth buffer, light shafts towards the sun and the glow of neon strips and lamps.
// Ported from TMVS (shaders/tmvs.hlsl: PS_RayMask, PS_RayBlur, PS_BloomDown, PS_BloomUp, shoulderCurve, tonemap), MIT
// licence, see docs/release/public/THIRD_PARTY_LICENSES.md. The frame is read as the game's gamma values; light is
// added in linear light, as in TMVS.

struct Params {
    // full texel (xy), quarter texel (zw)
    texel: vec4<f32>,
    // sun on screen (uv) xy, shaft strength z (0 = none), night (1) w
    sun: vec4<f32>,
    // sun colour rgb (gamma), w: 1 = scene/target store linear light
    sun_color: vec4<f32>,
    // glow strength, lift of the highlights, glow pyramid spread, aspect
    k: vec4<f32>,
    inv_vp: mat4x4<f32>,
    vp: mat4x4<f32>,
    // camera position, w: linear depth numerator (w = cam.w / (d + sun_dir.w))
    cam: vec4<f32>,
    // sun direction (towards the sun), w: depth offset of the linear depth
    sun_dir: vec4<f32>,
    // ao strength, ao radius (m), unused
    ao: vec4<f32>,
    // shoulder knee (linear), exposure away from the lights, shaft decay (shader packs), sun disc already drawn
    grade: vec4<f32>,
    // height of the ground under the grass blades (m), blade length (0: none), how far they are drawn
    grass: vec4<f32>,
    // strength of the lamps' beams
    beam: vec4<f32>,
};

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var aux: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var<uniform> p: Params;
@group(0) @binding(4) var base_tex: texture_2d<f32>;
@group(0) @binding(5) var depth_tex: DEPTH_TEXTURE;
@group(0) @binding(6) var ao_tex: texture_2d<f32>;
// Depth (sample 0) at half resolution: the depth-hungry passes read this instead of the multisampled buffer.
@group(0) @binding(7) var half_depth: texture_2d<f32>;
@group(0) @binding(8) var beam_tex: texture_2d<f32>;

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

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// Interleaved gradient noise (Jimenez).
fn ign(px: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(px, vec2<f32>(0.06711056, 0.00583715))));
}

// The original's frame in gamma values.
fn scene(uv: vec2<f32>) -> vec3<f32> {
    let c = textureSampleLevel(base_tex, samp, uv, 0.0).rgb;
    return select(c, srgb_encode(c), p.sun_color.w > 0.5);
}

// The original's frame in linear light; w = the share that is light of its own (scene shader `imp_emit`).
fn scene_at(px: vec2<i32>) -> vec4<f32> {
    let c = textureLoad(base_tex, px, 0);
    return vec4<f32>(select(srgb_decode(c.rgb), c.rgb, p.sun_color.w > 0.5), saturate(1.0 - c.a));
}

fn depth_at(px: vec2<i32>) -> f32 {
    let d = vec2<i32>(textureDimensions(depth_tex));
    return textureLoad(depth_tex, clamp(px, vec2<i32>(0), d - 1), 0);
}

// Depth near the full-resolution pixel `px`, from the half-resolution copy.
fn depth_half(px: vec2<i32>) -> f32 {
    let d = vec2<i32>(textureDimensions(half_depth));
    return textureLoad(half_depth, clamp(px / 2, vec2<i32>(0), d - 1), 0).r;
}

fn world_at(uv: vec2<f32>, d: f32) -> vec3<f32> {
    let h = p.inv_vp * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, d, 1.0);
    return h.xyz / h.w;
}

// Distance along the view axis (m); reversed depth, 0 = sky.
fn view_w(d: f32) -> f32 {
    return p.cam.w / max(d + p.sun_dir.w, 1e-9);
}

fn ray(uv: vec2<f32>) -> vec3<f32> {
    return normalize(world_at(uv, 1.0) - p.cam.xyz);
}

struct Prep {
    @location(0) depth: vec4<f32>,
    @location(1) glow: vec4<f32>,
};

// Depth of the ground behind a grass blade: every blade is an edge to the occlusion, which darkened the lawn in
// blotches up to where the blades end.
fn without_blades(uv: vec2<f32>, d: f32) -> f32 {
    if (p.grass.y <= 0.0 || d <= 0.0 || view_w(d) > p.grass.z) {
        return d;
    }
    let w = world_at(uv, d);
    let h = w.y - p.grass.x;
    let eye = p.cam.y - p.grass.x;
    if (h <= 0.0 || h > p.grass.y || eye <= p.grass.y) {
        return d;
    }
    let c = p.vp * vec4<f32>(mix(p.cam.xyz, w, eye / (eye - h)), 1.0);
    return c.z / c.w;
}

// Half resolution: the depth copy, and the light sources in linear light, averaged over the 2x2 block (a plain box
// filter: a strip that moves by a pixel hands its light over smoothly instead of switching a whole block).
@fragment
fn fs_prep(i: VOut) -> Prep {
    let base = vec2<i32>(i.pos.xy) * 2;
    var gl = vec3<f32>(0.0);
    for (var k = 0; k < 4; k++) {
        let c = scene_at(base + vec2<i32>(k & 1, k >> 1u));
        gl += c.rgb * c.a;
    }
    gl *= 0.25;
    var o: Prep;
    let uv0 = (vec2<f32>(base) + 0.5) / vec2<f32>(textureDimensions(depth_tex));
    o.depth = vec4<f32>(without_blades(uv0, depth_at(base)), 0.0, 0.0, 1.0);
    // The tube's colour, purer than its overexposed core.
    o.glow = vec4<f32>(max(mix(vec3<f32>(luma(gl)), gl, 1.35), vec3<f32>(0.0)) * p.k.x, 1.0);
    return o;
}

// Quarter resolution: the sky around the sun in linear light (TMVS PS_RayMask); whatever stands in front of it
// stays black and becomes the gaps between the shafts.
@fragment
fn fs_ray_mask(i: VOut) -> @location(0) vec4<f32> {
    let full = vec2<i32>(i.uv / p.texel.xy);
    if (depth_half(full) > 0.0 || depth_half(full + vec2<i32>(2, 2)) > 0.0) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let mu = saturate(dot(ray(i.uv), p.sun_dir.xyz));
    let c = srgb_decode(scene(i.uv));
    // Narrower than TMVS's window, and only what is bright: clouds in front of the sun cut the shafts up, and the sky
    // around it does not veil the picture.
    let lit = smoothstep(0.3, 0.95, luma(c));
    let window = pow(mu, 24.0) * 0.6 + pow(mu, 160.0) * 0.6;
    return vec4<f32>((min(c, vec3<f32>(1.5)) * window + srgb_decode(p.sun_color.rgb) * pow(mu, 50.0) * 0.3) * lit, 1.0);
}

// Radial blur towards the sun with decay along the ray (TMVS PS_RayBlur: 28 taps, run twice, over the whole way to
// the sun and then over 0.3 of it), jittered.
fn ray_blur(i: VOut, scale: f32) -> vec4<f32> {
    let n = 28;
    let delta = (i.uv - p.sun.xy) * (scale / f32(n));
    var uv = i.uv - delta * ign(i.pos.xy);
    var w = 1.0;
    var sum = vec3<f32>(0.0);
    var ws = 0.0;
    for (var k = 0; k < n; k++) {
        sum += textureSampleLevel(src, samp, uv, 0.0).rgb * w;
        ws += w;
        w *= 0.985;
        uv -= delta;
    }
    return vec4<f32>(sum / ws, 1.0);
}

@fragment
fn fs_rays(i: VOut) -> @location(0) vec4<f32> {
    return ray_blur(i, 1.0);
}

@fragment
fn fs_rays2(i: VOut) -> @location(0) vec4<f32> {
    return ray_blur(i, 0.3);
}

// Glow pyramid (TMVS PS_BloomDown, 13 taps): src = the larger level.
@fragment
fn fs_down(i: VOut) -> @location(0) vec4<f32> {
    let t = 1.0 / vec2<f32>(textureDimensions(src));
    let uv = i.uv;
    let a = textureSampleLevel(src, samp, uv + t * vec2<f32>(-2.0, -2.0), 0.0).rgb;
    let b = textureSampleLevel(src, samp, uv + t * vec2<f32>(0.0, -2.0), 0.0).rgb;
    let c = textureSampleLevel(src, samp, uv + t * vec2<f32>(2.0, -2.0), 0.0).rgb;
    let d = textureSampleLevel(src, samp, uv + t * vec2<f32>(-1.0, -1.0), 0.0).rgb;
    let e = textureSampleLevel(src, samp, uv + t * vec2<f32>(1.0, -1.0), 0.0).rgb;
    let f = textureSampleLevel(src, samp, uv + t * vec2<f32>(-2.0, 0.0), 0.0).rgb;
    let g = textureSampleLevel(src, samp, uv, 0.0).rgb;
    let h = textureSampleLevel(src, samp, uv + t * vec2<f32>(2.0, 0.0), 0.0).rgb;
    let ii = textureSampleLevel(src, samp, uv + t * vec2<f32>(-1.0, 1.0), 0.0).rgb;
    let j = textureSampleLevel(src, samp, uv + t * vec2<f32>(1.0, 1.0), 0.0).rgb;
    let k = textureSampleLevel(src, samp, uv + t * vec2<f32>(-2.0, 2.0), 0.0).rgb;
    let l = textureSampleLevel(src, samp, uv + t * vec2<f32>(0.0, 2.0), 0.0).rgb;
    let m = textureSampleLevel(src, samp, uv + t * vec2<f32>(2.0, 2.0), 0.0).rgb;
    let r = (d + e + ii + j) * 0.125 + (a + c + k + m) * 0.03125 + (b + f + h + l) * 0.0625 + g * 0.125;
    return vec4<f32>(r, 1.0);
}

// 3x3 tent around uv on texture `t` (texel size `ts`).
fn tent(uv: vec2<f32>, ts: vec2<f32>) -> vec3<f32> {
    var s = textureSampleLevel(src, samp, uv + ts * vec2<f32>(-1.0, -1.0), 0.0).rgb
        + textureSampleLevel(src, samp, uv + ts * vec2<f32>(1.0, -1.0), 0.0).rgb
        + textureSampleLevel(src, samp, uv + ts * vec2<f32>(-1.0, 1.0), 0.0).rgb
        + textureSampleLevel(src, samp, uv + ts * vec2<f32>(1.0, 1.0), 0.0).rgb;
    s += (textureSampleLevel(src, samp, uv + ts * vec2<f32>(0.0, -1.0), 0.0).rgb
        + textureSampleLevel(src, samp, uv + ts * vec2<f32>(-1.0, 0.0), 0.0).rgb
        + textureSampleLevel(src, samp, uv + ts * vec2<f32>(1.0, 0.0), 0.0).rgb
        + textureSampleLevel(src, samp, uv + ts * vec2<f32>(0.0, 1.0), 0.0).rgb) * 2.0;
    s += textureSampleLevel(src, samp, uv, 0.0).rgb * 4.0;
    return s / 16.0;
}

// TMVS PS_BloomUp: src = the smaller level (upsampled with a tent), aux = this level.
@fragment
fn fs_up(i: VOut) -> @location(0) vec4<f32> {
    let s = tent(i.uv, 1.0 / vec2<f32>(textureDimensions(src)));
    return vec4<f32>(textureSampleLevel(aux, samp, i.uv, 0.0).rgb + s * p.k.z, 1.0);
}

// Hemisphere kernel (tangent space, z = normal), lengths growing towards the centre. The first eight cover all
// directions; the frame budget takes only those (TMVS's medium quality uses 10, low 6).
const AO_TAPS = 8;
const AO_KERNEL = array<vec3<f32>, 12>(
    vec3<f32>(0.53, 0.12, 0.30), vec3<f32>(-0.41, 0.38, 0.22), vec3<f32>(0.06, -0.62, 0.33), vec3<f32>(-0.18, -0.21, 0.55),
    vec3<f32>(0.72, -0.35, 0.18), vec3<f32>(-0.66, -0.48, 0.25), vec3<f32>(0.21, 0.77, 0.28), vec3<f32>(-0.85, 0.15, 0.32),
    vec3<f32>(0.35, -0.12, 0.86), vec3<f32>(-0.08, 0.31, 0.92), vec3<f32>(0.62, 0.55, 0.47), vec3<f32>(-0.43, -0.81, 0.30),
);

// Ambient occlusion at quarter resolution (frame budget; the composite upsamples by depth) from the depth buffer (normal-oriented hemisphere): contact shadows under
// the car, in corners and where blocks meet. r = openness (1 = open), g = view distance for the blur.
@fragment
fn fs_ao(i: VOut) -> @location(0) vec4<f32> {
    let px = vec2<i32>(i.pos.xy) * 4 + 1;
    let d = depth_half(px);
    if (d <= 0.0) {
        return vec4<f32>(1.0, 1e5, 0.0, 1.0);
    }
    let full = vec2<f32>(textureDimensions(depth_tex));
    let uv = (vec2<f32>(px) + 0.5) / full;
    let wp = world_at(uv, d);
    let dist = view_w(d);
    // Normal from the nearer neighbour on each axis (no smearing over silhouettes).
    let dx1 = world_at(uv + vec2<f32>(2.0 / full.x, 0.0), depth_half(px + vec2<i32>(2, 0))) - wp;
    let dx0 = wp - world_at(uv - vec2<f32>(2.0 / full.x, 0.0), depth_half(px - vec2<i32>(2, 0)));
    let dy1 = world_at(uv + vec2<f32>(0.0, 2.0 / full.y), depth_half(px + vec2<i32>(0, 2))) - wp;
    let dy0 = wp - world_at(uv - vec2<f32>(0.0, 2.0 / full.y), depth_half(px - vec2<i32>(0, 2)));
    let ddx = select(dx0, dx1, dot(dx1, dx1) < dot(dx0, dx0));
    let ddy = select(dy0, dy1, dot(dy1, dy1) < dot(dy0, dy0));
    var n = normalize(cross(ddy, ddx));
    if (dot(n, p.cam.xyz - wp) < 0.0) {
        n = -n;
    }
    let radius = p.ao.y * (1.0 + dist * 0.004);
    let ang = ign(i.pos.xy) * 6.2831853;
    let helper = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(n.y) > 0.9);
    let t0 = normalize(cross(helper, n));
    let b0 = cross(n, t0);
    let ca = cos(ang);
    let sa = sin(ang);
    let t = t0 * ca + b0 * sa;
    let b = b0 * ca - t0 * sa;
    var occ = 0.0;
    for (var k = 0; k < AO_TAPS; k++) {
        let kv = AO_KERNEL[k];
        let s = wp + (t * kv.x + b * kv.y + n * kv.z) * radius;
        let c = p.vp * vec4<f32>(s, 1.0);
        if (c.w <= 0.05) {
            continue;
        }
        let suv = vec2<f32>(c.x / c.w * 0.5 + 0.5, 0.5 - c.y / c.w * 0.5);
        let sd = depth_half(vec2<i32>(suv * full));
        if (sd <= 0.0) {
            continue;
        }
        let sw = view_w(sd);
        let diff = c.w - sw;
        if (diff > 0.03) {
            occ += smoothstep(0.0, 1.0, radius * 1.5 / diff);
        }
    }
    let ao = 1.0 - occ / f32(AO_TAPS);
    return vec4<f32>(ao, dist, 0.0, 1.0);
}

fn ao_blur(i: VOut, dir: vec2<f32>) -> vec4<f32> {
    let t = dir / vec2<f32>(textureDimensions(src));
    let c = textureSampleLevel(src, samp, i.uv, 0.0);
    var sum = c.r;
    var ws = 1.0;
    // Two bilinear taps per side between texels 1-2 and 3-4 stand for the four single ones.
    for (var k = 0; k < 2; k++) {
        let o = 1.5 + 2.0 * f32(k);
        for (var s = -1; s <= 1; s += 2) {
            let v = textureSampleLevel(src, samp, i.uv + t * o * f32(s), 0.0);
            let w = 2.0 * exp(-o * o * 0.12) * (1.0 - smoothstep(0.0, 0.08, abs(v.g - c.g) / max(c.g, 0.1)));
            sum += v.r * w;
            ws += w;
        }
    }
    return vec4<f32>(sum / ws, c.g, 0.0, 1.0);
}

@fragment
fn fs_ao_h(i: VOut) -> @location(0) vec4<f32> {
    return ao_blur(i, vec2<f32>(1.0, 0.0));
}

@fragment
fn fs_ao_v(i: VOut) -> @location(0) vec4<f32> {
    return ao_blur(i, vec2<f32>(0.0, 1.0));
}

// Linear up to the knee, then a soft roll-off that reaches 1 only for bright light (TMVS shoulderCurve/tonemap:
// half per channel, half on the brightest channel).
fn shoulder(x: vec3<f32>, knee: f32) -> vec3<f32> {
    let room = 1.0 - knee;
    let s = knee + room * (1.0 - exp(-max(x - knee, vec3<f32>(0.0)) / room));
    return select(s, x, x < vec3<f32>(knee));
}

fn tonemap(x: vec3<f32>, knee: f32) -> vec3<f32> {
    let peak = max(x.r, max(x.g, x.b));
    let hue = x * (shoulder(vec3<f32>(peak), knee).x / max(peak, 1e-5));
    return mix(shoulder(x, knee), hue, 0.5);
}

// Glow, a tent over the quarter-resolution pyramid (four bilinear taps half a texel out).
fn glow_at(uv: vec2<f32>) -> vec3<f32> {
    let q = p.texel.zw * 0.5;
    return (textureSampleLevel(aux, samp, uv + vec2<f32>(-q.x, -q.y), 0.0).rgb
        + textureSampleLevel(aux, samp, uv + vec2<f32>(q.x, -q.y), 0.0).rgb
        + textureSampleLevel(aux, samp, uv + vec2<f32>(-q.x, q.y), 0.0).rgb
        + textureSampleLevel(aux, samp, uv + vec2<f32>(q.x, q.y), 0.0).rgb) * 0.25;
}

// The finished frame in linear light: src = shafts, aux = glow (quarter resolution), base = the original's output,
// ao = occlusion.
// Joint bilateral upsample of the quarter-resolution occlusion: the four nearest texels, weighted bilinearly and by
// how close their view distance (g) is to this pixel's, so it does not bleed over silhouettes.
fn ao_up(uv: vec2<f32>, dist: f32) -> f32 {
    let dims = vec2<i32>(textureDimensions(ao_tex));
    let f = uv * vec2<f32>(dims) - 0.5;
    let b = vec2<i32>(floor(f));
    let t = f - floor(f);
    var sum = 0.0;
    var ws = 0.0;
    for (var k = 0; k < 4; k++) {
        let o = vec2<i32>(k & 1, k >> 1u);
        let v = textureLoad(ao_tex, clamp(b + o, vec2<i32>(0), dims - 1), 0);
        let bl = select(1.0 - t.x, t.x, o.x == 1) * select(1.0 - t.y, t.y, o.y == 1);
        let w = (bl + 1e-3) / (1e-3 + abs(v.g - dist) / max(dist, 0.1) * 20.0);
        sum += v.r * w;
        ws += w;
    }
    return sum / max(ws, 1e-6);
}

struct BeamOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) world: vec3<f32>,
    // lamp, length
    @location(1) @interpolate(flat) lamp: vec4<f32>,
    // along the beam, cosine of the half angle
    @location(2) @interpolate(flat) dir: vec4<f32>,
    @location(3) @interpolate(flat) color: vec3<f32>,
};

// The cone around a beam (16 sides and the end), faces outwards.
@vertex
fn vs_beam(@builtin(vertex_index) i: u32, @location(0) lamp: vec4<f32>, @location(1) dir: vec4<f32>, @location(2) color: vec4<f32>) -> BeamOut {
    let up = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(dir.y) > 0.9);
    let u = normalize(cross(up, dir.xyz));
    let v = cross(dir.xyz, u);
    let k = i % 6u;
    let side = i / 6u;
    var at = lamp.xyz + dir.xyz * lamp.w * select(0.0, 1.0, k > 0u);
    if (k != 0u && k != 3u) {
        let a = f32(side + select(0u, 1u, k == 1u || k == 5u)) * 0.39269908;
        // 1.02: the sides lie outside the round cone.
        let r = lamp.w * sqrt(1.0 - dir.w * dir.w) / dir.w * 1.02;
        at += (u * cos(a) + v * sin(a)) * r;
    }
    var o: BeamOut;
    o.pos = p.vp * vec4<f32>(at, 1.0);
    o.world = at;
    o.lamp = lamp;
    o.dir = dir;
    o.color = color.rgb;
    return o;
}

// Light scattered in the air of a lamp's cone along the view ray, up to the surface behind (half resolution).
@fragment
fn fs_beam(i: BeamOut) -> @location(0) vec4<f32> {
    let rd = normalize(i.world - p.cam.xyz);
    let o = p.cam.xyz - i.lamp.xyz;
    let axis = i.dir.xyz;
    let len = i.lamp.w;
    let c2 = i.dir.w * i.dir.w;
    let rz = dot(rd, axis);
    let oz = dot(o, axis);
    let qa = rz * rz - c2;
    let qb = rz * oz - c2 * dot(rd, o);
    let qc = oz * oz - c2 * dot(o, o);
    let disc = qb * qb - qa * qc;
    if (disc <= 0.0 || abs(qa) < 1e-6) {
        discard;
    }
    let s = sqrt(disc);
    let ra = (-qb - s) / qa;
    let rb = (-qb + s) / qa;
    var t0 = min(ra, rb);
    var t1 = max(ra, rb);
    if (qa > 0.0) {
        // The ray runs along the beam: into it for good, or out of it.
        if (rz > 0.0) { t0 = t1; t1 = 1e6; } else { t1 = t0; t0 = 0.0; }
    }
    // Between the lamp and the beam's end.
    let e0 = -oz / rz;
    let e1 = (len - oz) / rz;
    if (abs(rz) > 1e-4) {
        t0 = max(t0, min(e0, e1));
        t1 = min(t1, max(e0, e1));
    }
    let px = vec2<i32>(i.pos.xy);
    let d = textureLoad(half_depth, px, 0).r;
    if (d > 0.0) {
        let uv = (vec2<f32>(px * 2) + 0.5) * p.texel.xy;
        t1 = min(t1, distance(world_at(uv, d), p.cam.xyz));
    }
    t0 = max(t0, 0.0);
    if (t1 <= t0) {
        discard;
    }
    let n = 8;
    let dt = (t1 - t0) / f32(n);
    var sum = 0.0;
    for (var k = 0; k < n; k++) {
        let q = o + rd * (t0 + dt * (f32(k) + 0.5));
        let z = max(dot(q, axis), 1e-3);
        let edge = saturate((z / max(length(q), 1e-3) - i.dir.w) / (1.0 - i.dir.w));
        let far = 1.0 - saturate(z / len);
        // A clear outline, and no ball of haze around the lamp.
        sum += smoothstep(0.0, 0.7, edge) * far * sqrt(far) / (0.14 + z / len);
    }
    // Dust scatters forwards: brighter towards the lamp.
    let towards = saturate(-rz);
    let phase = 0.5 + 1.5 * towards * towards * towards;
    return vec4<f32>(i.color * sum * dt / len * phase * p.beam.x, 1.0);
}

// Joint bilateral upsample of the half-resolution beams.
fn beams_at(px: vec2<i32>, dist: f32) -> vec3<f32> {
    let dims = vec2<i32>(textureDimensions(beam_tex));
    let f = (vec2<f32>(px) - 0.0) * 0.5;
    let b = vec2<i32>(floor(f));
    let t = f - floor(f);
    var sum = vec3<f32>(0.0);
    var ws = 0.0;
    for (var k = 0; k < 4; k++) {
        let o = vec2<i32>(k & 1, k >> 1u);
        let q = clamp(b + o, vec2<i32>(0), dims - 1);
        let hd = textureLoad(half_depth, q, 0).r;
        let z = select(view_w(hd), 1e5, hd <= 0.0);
        let bl = select(1.0 - t.x, t.x, o.x == 1) * select(1.0 - t.y, t.y, o.y == 1);
        let w = (bl + 1e-3) / (1e-3 + abs(z - dist) / max(dist, 0.1) * 5.0);
        sum += textureLoad(beam_tex, q, 0).rgb * w;
        ws += w;
    }
    return sum / max(ws, 1e-6);
}

@fragment
fn fs_composite(i: VOut) -> @location(0) vec4<f32> {
    let px = vec2<i32>(i.pos.xy);
    let g0 = scene_at(px);
    var c = g0.rgb;
    let d = depth_at(px);
    let sky = d <= 0.0;
    let dist = select(view_w(d), 1e5, sky);
    if (!sky) {
        // Neither lamps nor strips are darkened, by the occlusion or by the night.
        var k = 1.0;
        if (p.ao.x > 0.0) {
            let bright = smoothstep(0.7, 0.98, luma(srgb_encode(c)));
            k = pow(mix(1.0, ao_up(i.uv, dist), p.ao.x * (1.0 - bright) * (1.0 - smoothstep(150.0, 400.0, dist))), 2.2);
        }
        c *= mix(k * p.grade.y, 1.0, g0.a);
    }
    let pre = min(c, vec3<f32>(1.0));
    if (!sky) {
        // The original's bloom also lifts what is bright itself; without its veil the sunlit road keeps that.
        // White walls get none of it: the room above them is what is left for their folds.
        let l = luma(c);
        c *= 1.0 + p.k.y * smoothstep(0.0, 0.35, l) * (1.0 - smoothstep(0.4, 0.9, l));
    }
    // Shafts: light scattered in the air in front of the surface, so they grow with its distance (TMVS PS_Final).
    if (p.sun.z > 0.0) {
        let reach = select(1.0 - exp(-dist / 150.0), 1.0, sky);
        c += textureSampleLevel(src, samp, i.uv, 0.0).rgb * p.sun.z * reach;
    }
    if (p.beam.x > 0.0) {
        c += beams_at(px, dist);
    }
    c += glow_at(i.uv);
    // The shoulder only takes back what was added: the original's own whites stay.
    c = max(tonemap(c, p.grade.x), pre);
    c = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(select(srgb_encode(c), c, p.sun_color.w > 0.5), 1.0);
}
