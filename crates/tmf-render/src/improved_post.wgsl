// Improved look, screen passes (graphics option; off = not run). The finished frame (after the original's bloom)
// gets ambient occlusion from the depth buffer, the sun's scattered light in the haze, light shafts towards the sun,
// wide glows of lamps and neon strips and a colour grade. Ported from TMVS (shaders/tmvs.hlsl: PS_RayMask,
// PS_RayBlur, PS_BloomDown, PS_BloomUp, neonExcess, sunScatter, henyeyGreenstein, shoulderCurve, tonemap, grade), MIT
// licence, see docs/release/public/THIRD_PARTY_LICENSES.md. The frame is read as the game's gamma values; light is
// added and graded in linear light, as in TMVS.

struct Params {
    // full texel (xy), quarter texel (zw)
    texel: vec4<f32>,
    // sun on screen (uv) xy, shaft strength z (0 = none), night (1) w
    sun: vec4<f32>,
    // sun colour rgb (gamma), w: 1 = scene/target store linear light
    sun_color: vec4<f32>,
    // neon glow, lamp glow, glow pyramid spread, aspect
    k: vec4<f32>,
    inv_vp: mat4x4<f32>,
    vp: mat4x4<f32>,
    // camera position, w: linear depth numerator (w = cam.w / (d + sun_dir.w))
    cam: vec4<f32>,
    // sun direction (towards the sun), w: depth offset of the linear depth
    sun_dir: vec4<f32>,
    // sky tint rgb (cool side of the split toning), sun scatter in the haze
    haze: vec4<f32>,
    // ao strength, ao radius (m), sun glow on the sky, sunset (1)
    ao: vec4<f32>,
    // contrast, saturation, vignette, split toning
    grade: vec4<f32>,
    // shoulder knee (linear), exposure, unused, unused
    grade2: vec4<f32>,
    // world to car box (-1..1), x: number of cars
    car_box: array<mat4x4<f32>, 8>,
    cars: vec4<f32>,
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

fn scene_at(px: vec2<i32>) -> vec3<f32> {
    let c = textureLoad(base_tex, px, 0).rgb;
    return select(c, srgb_encode(c), p.sun_color.w > 0.5);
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

// Neon strips: clearly bluer than red and green and bright (TMVS `neonExcess`).
fn neon(c: vec3<f32>) -> f32 {
    let ex = max(c.b - max(c.r, c.g), 0.0);
    return smoothstep(0.12, 0.4, ex) * smoothstep(0.35, 0.75, c.b);
}

fn hot_of(c: vec3<f32>) -> f32 {
    let h = smoothstep(0.7, 0.97, max(c.r, max(c.g, c.b)));
    return h * h;
}

// Inside a car: white or blue paint is as bright as a lamp or a neon strip.
fn on_car(world: vec3<f32>) -> bool {
    for (var k = 0; k < i32(p.cars.x); k++) {
        let q = abs((p.car_box[k] * vec4<f32>(world, 1.0)).xyz);
        if (max(q.x, max(q.y, q.z)) < 1.0) {
            return true;
        }
    }
    return false;
}

struct Prep {
    @location(0) depth: vec4<f32>,
    @location(1) glow: vec4<f32>,
};

// Half resolution: the depth copy, and the glow sources in linear light, found per full-resolution pixel and then
// averaged over the 2x2 block (a plain box filter: a strip that moves by a pixel hands its light over smoothly
// instead of switching a whole block). Sources: neon strips and, at night and at sunset, lamps (small near-white
// spots; lit white walls and banners are as bright but large: a ring around the block that is mostly bright too
// marks a surface, not a lamp).
@fragment
fn fs_prep(i: VOut) -> Prep {
    let base = vec2<i32>(i.pos.xy) * 2;
    var neon_sum = vec3<f32>(0.0);
    var hot_sum = vec3<f32>(0.0);
    var hot_n = 0.0;
    // Two of the four depth samples (multisampled loads are the expensive part): the other two pixels count as
    // geometry when either diagonal neighbour is.
    let d0 = depth_at(base);
    let d3 = depth_at(base + vec2<i32>(1, 1));
    for (var k = 0; k < 4; k++) {
        let px = base + vec2<i32>(k & 1, k >> 1u);
        let d = select(max(d0, d3), select(d0, d3, k == 3), k == 0 || k == 3);
        if (d > 0.0) {
            let c = scene_at(px);
            let l = srgb_decode(c);
            neon_sum += l * neon(c);
            let h = hot_of(c);
            hot_sum += l * h;
            hot_n += h;
        }
    }
    var gl = neon_sum * (0.25 * p.k.x);
    let car = p.cars.x > 0.0 && (hot_n > 0.0 || gl.b > 0.0) && on_car(world_at(i.uv, max(d0, d3)));
    if (car) {
        gl = vec3<f32>(0.0);
    } else if (hot_n > 0.0 && p.k.y > 0.0) {
        var area = 0.0;
        for (var k = 0; k < 8; k++) {
            let a = f32(k) * 0.7853982;
            area += hot_of(scene(i.uv + vec2<f32>(cos(a), sin(a)) * p.texel.xy * 28.0));
        }
        gl += hot_sum * (0.25 * p.k.y) * (1.0 - smoothstep(0.08, 0.3, area / 8.0));
    }
    var o: Prep;
    o.depth = vec4<f32>(d0, 0.0, 0.0, 1.0);
    o.glow = vec4<f32>(gl, 1.0);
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
    let window = pow(mu, 12.0) * 0.6 + pow(mu, 120.0) * 0.45;
    return vec4<f32>(min(c, vec3<f32>(1.5)) * window + srgb_decode(p.sun_color.rgb) * pow(mu, 40.0) * 0.25, 1.0);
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

// Henyey-Greenstein phase.
fn hg(mu: f32, g: f32) -> f32 {
    let d = 1.0 + g * g - 2.0 * g * mu;
    return (1.0 - g * g) / (d * sqrt(d));
}

// TMVS sunScatter without the sun's colour: a narrow and a wide forward lobe.
fn sun_scatter(mu: f32) -> f32 {
    return hg(mu, 0.7) * 0.3 + hg(mu, 0.25) * 0.4;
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

@fragment
fn fs_composite(i: VOut) -> @location(0) vec4<f32> {
    let px = vec2<i32>(i.pos.xy);
    let g0 = scene(i.uv);
    var c = srgb_decode(g0);
    let d = depth_at(px);
    let sky = d <= 0.0;
    let rd = ray(i.uv);
    let dist = select(view_w(d), 1e5, sky);
    let night = p.sun.w > 0.5;
    let sun = srgb_decode(min(p.sun_color.rgb, vec3<f32>(1.0)));
    // Occlusion: not on lamps, screens and the sky.
    if (p.ao.x > 0.0 && !sky) {
        let ao = ao_up(i.uv, dist);
        let k = p.ao.x * (1.0 - smoothstep(0.7, 0.98, luma(g0))) * (1.0 - smoothstep(150.0, 400.0, dist));
        c *= pow(mix(1.0, ao, k), 2.2);
    }
    let pre = min(c, vec3<f32>(1.0));
    // The sun's light scattered in the haze between the eye and the surface (TMVS fogColor + sunScatter), and its
    // glow on the sky; only with the sun up.
    if (!night) {
        let mu = dot(rd, p.sun_dir.xyz);
        let low_sun = mix(0.55, 1.0, smoothstep(0.1, 0.4, p.sun_dir.y));
        if (sky) {
            c += sun * sun_scatter(mu) * p.ao.z;
        } else if (p.haze.w > 0.0) {
            let amount = 1.0 - exp(-max(min(dist, 3000.0) - 40.0, 0.0) * 0.00025);
            c += sun * sun_scatter(mu) * amount * p.haze.w * low_sun;
        }
    }
    // Shafts: light scattered in the air in front of the surface, so they grow with its distance (TMVS PS_Final).
    if (p.sun.z > 0.0) {
        let reach = select(1.0 - exp(-dist / 150.0), 1.0, sky);
        c += textureSampleLevel(src, samp, i.uv, 0.0).rgb * p.sun.z * reach;
    }
    // Glow, a tent over the quarter-resolution pyramid (four bilinear taps half a texel out).
    let q = p.texel.zw * 0.5;
    c += (textureSampleLevel(aux, samp, i.uv + vec2<f32>(-q.x, -q.y), 0.0).rgb
        + textureSampleLevel(aux, samp, i.uv + vec2<f32>(q.x, -q.y), 0.0).rgb
        + textureSampleLevel(aux, samp, i.uv + vec2<f32>(-q.x, q.y), 0.0).rgb
        + textureSampleLevel(aux, samp, i.uv + vec2<f32>(q.x, q.y), 0.0).rgb) * 0.25;
    // Grade (TMVS tonemap and grade): exposure, the soft shoulder above the knee, contrast in log space around mid
    // grey, saturation, cool shadows and warm light, vignette.
    // The shoulder only takes back what was added: the original's own whites stay.
    c *= p.grade2.y;
    c = max(tonemap(c, p.grade2.x), pre * p.grade2.y);
    // Contrast and toning leave the highlights alone, so that a bright sky does not run into white.
    let cc = exp2((log2(max(c, vec3<f32>(1e-5))) - log2(0.18)) * p.grade.x + log2(0.18));
    c = mix(cc, c, smoothstep(vec3<f32>(0.4), vec3<f32>(0.9), c));
    let l = luma(c);
    c = max(mix(vec3<f32>(l), c, p.grade.y), vec3<f32>(0.0));
    let warm = min(sun / max(luma(sun), 1e-3), vec3<f32>(1.6));
    let cool = p.haze.rgb / max(luma(p.haze.rgb), 1e-3);
    c *= mix(vec3<f32>(1.0), mix(cool, warm, smoothstep(0.0, 0.6, l)), p.grade.w * 0.25 * (1.0 - smoothstep(0.6, 0.95, l)));
    let v = (i.uv - 0.5) * vec2<f32>(p.k.w, 1.0) / max(p.k.w, 1.0) * 2.0;
    c *= 1.0 - p.grade.z * pow(saturate(dot(v, v) * 0.5), 1.4);
    c = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(select(srgb_encode(c), c, p.sun_color.w > 0.5), 1.0);
}
