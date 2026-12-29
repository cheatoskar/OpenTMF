
// Improved look (graphics option; off = the original look, and none of this is compiled in). Appended to
// shader.wgsl; `improved.rs` turns the `//#HOOK` comments there into calls.
// The night sky (`imp_hash13` .. `imp_night_sky`) is ported from TMVS (shaders/tmvs.hlsl `hash13`, `hash12`,
// `noise3`, `fbm`, `stars`, `galaxy`, `orion`, `meteors`, `nightDusk`, `nightClouds`, `shoulderCurve`, `tonemap`,
// `spaceBackground`, `customSky` mode 2), MIT licence, see docs/release/public/THIRD_PARTY_LICENSES.md.

// Class bit of the lamp lenses (improved.rs `LENS`).
const IMP_LENS: u32 = 0x2000u;
// The neon strips' share of their glow outside the night, and green to blue of the blue ones (gamma values).
const IMP_NEON_DAY: f32 = 0.35;
const IMP_TURQUOISE: f32 = 0.72;
// Share of a lens in the glow.
const IMP_LENS_GLOW: f32 = 0.45;

// Ordered so that the first four and the first six each cover all quadrants.
const IMP_POISSON = array<vec2<f32>, 12>(
    vec2<f32>(-0.696, 0.457), vec2<f32>(0.473, -0.480), vec2<f32>(0.519, 0.767), vec2<f32>(-0.792, -0.598),
    vec2<f32>(-0.326, -0.406), vec2<f32>(0.962, -0.195), vec2<f32>(-0.840, -0.074), vec2<f32>(-0.203, 0.621),
    vec2<f32>(0.185, -0.893), vec2<f32>(0.507, 0.064), vec2<f32>(0.896, 0.412), vec2<f32>(-0.322, -0.933),
);

// How much of the fragment is light of its own: the scene target's alpha is 1 minus this, and the glow takes its
// sources from there instead of guessing them from the colours (white walls and blue paint are as bright as a lamp).
var<private> imp_em: f32 = 0.0;
// The fragment is part of a car.
var<private> imp_on_car: bool = false;

// Neon strips are saturated paint under bright, tinted light in the block's lighting map (the light of lamps on bare metal
// in the same maps lies on grey paint: taken for a strip it lit up in patches just ahead of the car), lenses of the lamps are the glossy discs on a dark body. The original reads the
// lighting map only over the sunset and night lightmaps; by day the strips get a part of their light here.
fn imp_emit(s: Surface, i: VOut, c: vec3<f32>) -> vec3<f32> {
    let m = materials[i.mat];
    let lights = g.imp1.z;
    if ((m.kind & IMP_LENS) != 0u) {
        // The whole disc: the paint shows a lamp that is off, white in its glints only. The light in front of it is
        // geometry of its own, which some blocks lack (MultiLap/Air, three dirt roads).
        let e = smoothstep(0.85, 0.97, aux_tex(m.spec_slot, i.uv0).a) * smoothstep(0.15, 0.3, max(s.albedo.r, max(s.albedo.g, s.albedo.b))) * lights;
        imp_em = IMP_LENS_GLOW * e * (1.0 - fog_factor(i.world));
        return max(c, vec3<f32>(e));
    }
    let model = shading_model(m);
    if ((model != SHADING_BLOCK && model != SHADING_BLOCK_NRM) || m.light_slot == 0u || (i.class_lm.z & 2u) == 0u) {
        return c;
    }
    let l = aux_tex(m.light_slot, i.uv2).rgb;
    let peak = max(l.r, max(l.g, l.b));
    let paint = max(s.albedo.r, max(s.albedo.g, s.albedo.b));
    let hue = (paint - min(s.albedo.r, min(s.albedo.g, s.albedo.b))) / max(paint, 0.02);
    let e = smoothstep(0.06, 0.16, peak - min(l.r, min(l.g, l.b))) * smoothstep(0.65, 0.92, peak) * smoothstep(0.45, 0.7, hue);
    if (e <= 0.0) {
        return c;
    }
    let power = mix(0.35, 1.0, g.imp1.w);
    // The light around a strip shows in the dark; under the sun only the strip itself shines.
    imp_em = e * mix(IMP_NEON_DAY, 1.0, g.imp1.w) * (1.0 - fog_factor(i.world));
    let o = c + s.albedo.rgb * to_work(l) * select(e * power, 0.0, s.has_lm && g.lm.w < 0.5);
    // Blue strips a little towards turquoise.
    let blue = e * smoothstep(0.06, 0.16, l.b - l.r) * step(l.g, l.b);
    return vec3<f32>(o.r, mix(o.g, max(o.g, o.b * IMP_TURQUOISE), blue), o.b);
}

// Depth factor of a block's rank (crate::tie), more than the position hash of `vs_world` can add. The plane moves by a
// part of a millimetre per rank along its normal, a little more with the distance (the rasteriser's snapping), which is
// d / h of the depth for a plane at the height h over the eye: the same for the whole face, and the outline stays.
fn imp_tie(flags: u32, o: VOut, eye: vec3<f32>) -> f32 {
    let rank = f32((flags >> 24u) & 15u);
    if (rank == 0.0) {
        return 1.0;
    }
    let to = o.world - eye;
    let h = abs(dot(o.normal, to)) / max(length(o.normal), 1e-5);
    return 1.0 + rank * (8.0 * TIE_STEP + max(0.0006 + 0.000015 * o.clip.w, 0.0) / max(h, 0.05 + 0.02 * length(to)));
}

// Static sun shadow with a penumbra that grows with the distance to the blocker (contact hardening, PCSS): sharp
// where a pole meets the ground, wide and soft under tall stands, instead of the original's four corner taps on
// 0.25 m texels (stair-stepped edges). Blockers from eight depth reads, then twelve filtered taps, both rotated per
// position against banding.
fn imp_shadow(layer: i32, metres_per_uv: f32, uv: vec2<f32>, z: f32, world: vec3<f32>) -> f32 {
    if (imp_on_car) {
        return imp_shadow_car(layer, metres_per_uv, uv, z);
    }
    let dims = vec2<f32>(textureDimensions(shadow_tex).xy);
    // The turned pattern only where its cells cover more than a pixel; further away it is noise that flickers with every
    // movement of the camera. It turns back gradually: a sudden end showed as an edge moving ahead of the car.
    let turn = 1.0 - smoothstep(12.0, 30.0, distance(world, g.cam_pos.xyz));
    let ang = imp_hash13(floor(world * 41.0)) * 6.2831853 * turn;
    let rot = mat2x2<f32>(cos(ang), sin(ang), -sin(ang), cos(ang));
    let search = 1.4 / metres_per_uv;
    var sum = 0.0;
    var n = 0.0;
    // The point itself decides with: without it, cells whose four turned taps all hit or all missed came out black or
    // lit as single dots (Island's carrier walls).
    let own = shadow_texel(layer, uv, dims);
    if (own < z - 0.00005) {
        sum = own;
        n = 1.0;
    }
    for (var k = 0; k < 4; k++) {
        let o = rot * IMP_POISSON[k] * search;
        let d = vec2<f32>(shadow_texel(layer, uv + o, dims), shadow_texel(layer, uv - o, dims));
        let hit = select(vec2<f32>(0.0), vec2<f32>(1.0), d < vec2<f32>(z - 0.00005));
        sum += dot(d, hit);
        n += hit.x + hit.y;
    }
    if (n == 0.0) {
        return 1.0;
    }
    let metres = (z - sum / n) * g.imp1.y;
    // The sun's disc blurs an edge over 0.0093 of the distance to the caster (this is half of it); wider filters washed whole shadows and
    // the sunlit strips between them away.
    let pen = max(clamp(metres * 0.0047 * g.imp.x, 0.06, 0.8) / metres_per_uv, 1.0 / dims.x);
    // Inside the umbra every search tap hit a caster and the filter would stay within them.
    if (n == 9.0 && pen <= search * 0.5) {
        return 0.0;
    }
    var v = 0.0;
    for (var k = 0; k < 6; k++) {
        v += textureSampleCompareLevel(shadow_tex, shadow_samp, uv + rot * IMP_POISSON[k] * pen, layer, z);
        v += textureSampleCompareLevel(shadow_tex, shadow_samp, uv - rot * IMP_POISSON[k] * pen, layer, z);
    }
    return v / 12.0;
}

// The car is smooth and moves through the turned pattern: its cells of 2.4 cm showed as dice on the tyres. More taps on a
// spiral that does not turn; the car covers few pixels.
const IMP_GOLDEN = mat2x2<f32>(-0.7373688, 0.6754903, -0.6754903, -0.7373688);

fn imp_shadow_car(layer: i32, metres_per_uv: f32, uv: vec2<f32>, z: f32) -> f32 {
    let dims = vec2<f32>(textureDimensions(shadow_tex).xy);
    let search = 1.4 / metres_per_uv;
    let own = shadow_texel(layer, uv, dims);
    var n = select(0.0, 1.0, own < z - 0.00005);
    var sum = own * n;
    var turn = vec2<f32>(1.0, 0.0);
    for (var k = 0; k < 16; k++) {
        let d = shadow_texel(layer, uv + turn * sqrt((f32(k) + 0.5) / 16.0) * search, dims);
        let hit = select(0.0, 1.0, d < z - 0.00005);
        sum += d * hit;
        n += hit;
        turn = IMP_GOLDEN * turn;
    }
    if (n == 0.0) {
        return 1.0;
    }
    let metres = (z - sum / n) * g.imp1.y;
    let pen = max(clamp(metres * 0.0047 * g.imp.x, 0.06, 0.8) / metres_per_uv, 1.0 / dims.x);
    if (n == 17.0 && pen <= search * 0.5) {
        return 0.0;
    }
    var v = 0.0;
    turn = vec2<f32>(1.0, 0.0);
    for (var k = 0; k < 32; k++) {
        v += textureSampleCompareLevel(shadow_tex, shadow_samp, uv + turn * sqrt((f32(k) + 0.5) / 32.0) * pen, layer, z);
        turn = IMP_GOLDEN * turn;
    }
    return v / 32.0;
}

// Shadows of the floodlights (night): the strongest spots near the camera have a shadow map each (layers 3..);
// where a spot's cone reaches a surface that its map sees occluded, the light there is darkened (lattice shadows of
// masts and stands on the ground).
fn imp_spot_shadow(world: vec3<f32>, n: vec3<f32>) -> f32 {
    var f = 1.0;
    let count = u32(g.imp1.x);
    for (var k = 0u; k < count; k++) {
        let sp = g.imp_spot[2u * k];
        let sd = g.imp_spot[2u * k + 1u];
        let to = world - sp.xyz;
        let d = length(to);
        if (d > sp.w || d < 0.5) {
            continue;
        }
        let l = to / d;
        let c = dot(l, sd.xyz);
        if (c < sd.w) {
            continue;
        }
        let facing = saturate(dot(n, -l));
        if (facing <= 0.02) {
            continue;
        }
        let cone = smoothstep(sd.w, mix(sd.w, 1.0, 0.35), c);
        let q = g.imp_spot_vp[k] * vec4<f32>(world - l * (0.02 + d * 0.004) + n * 0.03, 1.0);
        if (q.w <= 0.0) {
            continue;
        }
        let uv = vec2<f32>(q.x / q.w * 0.5 + 0.5, 0.5 - q.y / q.w * 0.5);
        if (any(uv <= vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0))) {
            continue;
        }
        let z = q.z / q.w;
        let t = 0.7 / f32(textureDimensions(shadow_tex).x);
        let layer = i32(3u + k);
        var vis = textureSampleCompareLevel(shadow_tex, shadow_samp, uv + vec2<f32>(-t, -t), layer, z);
        vis += textureSampleCompareLevel(shadow_tex, shadow_samp, uv + vec2<f32>(t, -t), layer, z);
        vis += textureSampleCompareLevel(shadow_tex, shadow_samp, uv + vec2<f32>(-t, t), layer, z);
        vis += textureSampleCompareLevel(shadow_tex, shadow_samp, uv + vec2<f32>(t, t), layer, z);
        let x = d / sp.w;
        let w = cone * sqrt(facing) * (1.0 - x * x);
        f *= 1.0 - saturate(g.imp.w * 0.55 * w) * (1.0 - vis * 0.25);
    }
    return f;
}

// Water: a clearer mirror. The reflection is read again with a calmer normal (half the bump), mixed by a physical
// Fresnel (Schlick, F0 0.02) over the original's table, and only partly darkened by the vertex colour; the sun's glint
// on the waves by day.
fn imp_water(s: Surface, i: VOut, refr: vec3<f32>, refl: vec3<f32>, fr: f32, vc: vec3<f32>, r: vec3<f32>, n: vec3<f32>, e: vec3<f32>) -> vec4<f32> {
    let k = g.imp.y;
    let nc = normalize(mix(vec3<f32>(0.0, 1.0, 0.0), n, 0.4));
    let r2 = reflect(-e, nc);
    let rc = g.refl_view_proj * vec4<f32>(i.world + r2 * WATER_REFL_DIST, 1.0);
    let ruv = clamp(vec2<f32>(0.5, -0.5) * rc.xy / max(rc.w, 1e-3) + 0.5, vec2<f32>(0.0), vec2<f32>(1.0));
    let rt = textureSampleLevel(refl_tex, lin_samp, ruv, 0.0);
    let cover = select(0.0, rt.a, g.wave.z > 0.5 && rc.w > 0.0);
    let refl2 = mix(sky_color(r2), from_out(rt.rgb), cover);
    let edn = saturate(dot(e, nc));
    let schlick = 0.02 + 0.98 * pow(1.0 - edn, 5.0);
    let f = saturate(mix(fr, max(fr, schlick + 0.12), min(k, 1.0)));
    let day = 1.0 - step(0.5, g.sky.z);
    let sdot = max(dot(r, g.sun_dir.xyz), 0.0);
    let glint = g.sun_color.rgb * (pow(sdot, 700.0) * 1.6 + pow(sdot, 60.0) * 0.12) * day * k;
    let mirror = mix(refl, refl2, saturate(0.75 * k)) * mix(vc, vec3<f32>(1.0), saturate(0.55 * k));
    return finish(s, i, mix(refr * vc, mirror, f) + glint, 1.0);
}

fn imp_hash13(p0: vec3<f32>) -> f32 {
    var p = fract(p0 * 0.1031);
    p += dot(p, p.zyx + 31.32);
    return fract((p.x + p.y) * p.z);
}

fn imp_hash12(p0: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p0.x, p0.y, p0.x) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

fn imp_noise3(p: vec3<f32>) -> f32 {
    let i = floor(p);
    var f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    let n000 = imp_hash13(i);
    let n100 = imp_hash13(i + vec3<f32>(1.0, 0.0, 0.0));
    let n010 = imp_hash13(i + vec3<f32>(0.0, 1.0, 0.0));
    let n110 = imp_hash13(i + vec3<f32>(1.0, 1.0, 0.0));
    let n001 = imp_hash13(i + vec3<f32>(0.0, 0.0, 1.0));
    let n101 = imp_hash13(i + vec3<f32>(1.0, 0.0, 1.0));
    let n011 = imp_hash13(i + vec3<f32>(0.0, 1.0, 1.0));
    let n111 = imp_hash13(i + vec3<f32>(1.0, 1.0, 1.0));
    return mix(mix(mix(n000, n100, f.x), mix(n010, n110, f.x), f.y), mix(mix(n001, n101, f.x), mix(n011, n111, f.x), f.y), f.z);
}

// TMVS fbm has five octaves; `octaves` lower only where the finest ones cannot show.
fn imp_fbm(p0: vec3<f32>, octaves: i32) -> f32 {
    var v = 0.0;
    var a = 0.5;
    var p = p0;
    for (var k = 0; k < octaves; k++) {
        v += a * imp_noise3(p);
        p = p * 2.03 + 17.1;
        a *= 0.5;
    }
    return v;
}

// TMVS `stars`: point stars on a 3D grid in three cell sizes, the brightest with a glow, gentle twinkle.
fn imp_stars(rd: vec3<f32>, density: f32) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    for (var layer = 0; layer < 3; layer++) {
        let scale = select(select(340.0, 160.0, layer == 1), 70.0, layer == 0);
        let chance = select(select(0.065, 0.05, layer == 1), 0.02, layer == 0);
        let p = rd * scale;
        let cell = floor(p);
        let h = imp_hash13(cell + f32(layer) * 71.0);
        if (h > 1.0 - chance * density) {
            let jitter = vec3<f32>(imp_hash13(cell + 3.1), imp_hash13(cell + 5.7), imp_hash13(cell + 9.3)) - 0.5;
            let d = length(p - (cell + 0.5 + jitter * 0.6));
            let size = select(select(0.15, 0.16, layer == 1), 0.07, layer == 0);
            var b = smoothstep(size, 0.0, d) * select(select(2.2, 4.0, layer == 1), 8.0, layer == 0);
            if (layer == 0) {
                b += exp(-d * 30.0) * 0.35;
            }
            let twinkle = 0.85 + 0.15 * sin(g.wave.y * (2.0 + h * 5.0) + h * 40.0);
            let t = fract(h * 91.7);
            let tint = select(select(vec3<f32>(1.0, 0.8, 0.6), vec3<f32>(1.0), t < 0.8), vec3<f32>(0.7, 0.8, 1.0), t < 0.3);
            sum += tint * b * twinkle;
        }
    }
    return sum;
}

// TMVS `galaxy` (grainy): a band of faint star clouds and gas along a great circle with dust lanes, faint red and
// blue nebulae. Away from the band only its wide glow (the band's noise is invisible there). The band runs lower than in
// TMVS and shines stronger: over a stadium only the sky up to 35 degrees is in sight.
fn imp_galaxy(rd: vec3<f32>) -> vec3<f32> {
    let band_n = normalize(vec3<f32>(0.3, 1.0, 0.64));
    let warp = imp_fbm(rd * 3.0 + 9.0, 3) - 0.45;
    let band = dot(rd, band_n) + warp * 0.12;
    let core = exp(-band * band * 34.0);
    let wide = exp(-band * band * 5.0);
    var gl = vec3<f32>(0.5, 0.58, 0.8) * wide * 0.0035;
    if (core > 0.01) {
        let gas = imp_fbm(rd * 5.0 + 3.0, 4);
        let rift = imp_fbm(rd * vec3<f32>(6.0, 11.0, 6.0) - 7.0, 4);
        let dust = smoothstep(0.4, 0.62, rift) * exp(-band * band * 160.0);
        let axis = normalize(cross(band_n, vec3<f32>(0.0, 1.0, 0.0)));
        let bulge = pow(saturate(dot(rd, axis) * 0.5 + 0.5), 6.0);
        var col = mix(vec3<f32>(0.5, 0.58, 0.85), vec3<f32>(0.9, 0.72, 0.86), smoothstep(0.35, 0.65, gas));
        col = mix(col, vec3<f32>(1.0, 0.84, 0.66), bulge * 0.7);
        var grain = imp_noise3(rd * 70.0) * 0.6 + imp_noise3(rd * 160.0 + 5.0) * 0.4;
        grain = 0.45 + 1.1 * grain * grain;
        gl += col * core * (0.006 + 0.36 * gas * gas * gas) * (1.0 + bulge) * grain;
        gl *= 1.0 - dust * 0.8;
    }
    let neb = pow(imp_fbm(rd * 2.5 + 11.0, 3), 3.0);
    gl += vec3<f32>(0.35, 0.12, 0.16) * neb * 0.02 + vec3<f32>(0.1, 0.18, 0.35) * pow(imp_fbm(rd * 3.0 - 5.0, 3), 4.0) * 0.03;
    return gl;
}

// TMVS `orion`: the constellation's eight stars at their real places (degrees about the belt; magnitude; colour),
// the Orion nebula and a faint arc of Barnard's loop.
const IMP_ORION = array<vec4<f32>, 8>(
    vec4<f32>(4.7, 8.6, 0.5, 1.0), vec4<f32>(-5.36, -7.0, 0.13, 0.0), vec4<f32>(-2.74, 7.55, 1.64, 0.15),
    vec4<f32>(2.86, -8.47, 2.07, 0.1), vec4<f32>(1.14, -0.74, 1.77, 0.1), vec4<f32>(0.0, 0.0, 1.69, 0.1),
    vec4<f32>(-1.05, 0.9, 2.23, 0.1), vec4<f32>(-0.27, 11.13, 3.4, 0.2),
);

fn imp_orion(rd: vec3<f32>, amount: f32) -> vec3<f32> {
    let centre = normalize(vec3<f32>(-0.55, 0.36, 0.56));
    let ex = normalize(cross(vec3<f32>(0.0, 1.0, 0.0), centre));
    let ey = cross(centre, ex);
    let local = vec3<f32>(dot(rd, ex), dot(rd, ey), dot(rd, centre));
    if (local.z < 0.9) {
        return vec3<f32>(0.0);
    }
    let deg = local.xy / local.z * 57.29578;
    var sum = vec3<f32>(0.0);
    for (var k = 0; k < 8; k++) {
        let st = IMP_ORION[k];
        let d = length(deg - st.xy);
        let b = pow(10.0, -0.4 * st.z);
        let tint = mix(vec3<f32>(0.75, 0.85, 1.0), vec3<f32>(1.0, 0.72, 0.45), st.w);
        sum += tint * b * (exp(-d * d * 180.0) * 10.0 + exp(-d * 9.0) * 0.05);
    }
    let m42 = deg - vec2<f32>(-0.22, -4.19);
    sum += vec3<f32>(0.85, 0.42, 0.55) * exp(-dot(m42, m42) * 1.4) * 0.05 + vec3<f32>(0.7, 0.9, 1.0) * exp(-dot(m42, m42) * 12.0) * 0.04;
    let r = length(deg - vec2<f32>(0.5, -1.0));
    let arc = exp(-(r - 8.5) * (r - 8.5) * 0.9) * smoothstep(-1.0, 3.0, deg.x) * (0.6 + 0.4 * imp_fbm(rd * 40.0, 3));
    sum += vec3<f32>(0.6, 0.1, 0.12) * arc * 0.012;
    return sum * saturate(amount);
}

// TMVS `meteors`: now and then a shooting star across the upper sky.
fn imp_meteors(rd: vec3<f32>, amount: f32) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    let t = g.wave.y / 2.7;
    for (var k = 0; k < 2; k++) {
        let fk = f32(k);
        let slot = floor(t + fk * 0.5) - fk * 0.5;
        let age = (t - slot) * 2.7;
        let h1 = imp_hash12(vec2<f32>(slot, 1.7 + fk));
        let h2 = imp_hash12(vec2<f32>(slot, 9.3 + fk));
        let h3 = imp_hash12(vec2<f32>(slot, 4.1 + fk));
        if (h3 > 0.6 || age > 0.9) {
            continue;
        }
        let az = h1 * 6.2832;
        let el = 0.35 + h2 * 0.6;
        let start = vec3<f32>(sin(az) * cos(el), sin(el), cos(az) * cos(el));
        let dir = normalize(cross(start, vec3<f32>(cos(az + 1.3), 0.4 - h2, sin(az + 1.3))));
        let head = normalize(start + dir * age * 0.45);
        let v = rd - head;
        let along = -dot(v, dir);
        let across = length(v + dir * along);
        let trail = saturate(along / 0.12);
        let fade = smoothstep(0.0, 0.1, age) * smoothstep(0.9, 0.5, age);
        let glow = smoothstep(0.0015, 0.0, across) * select(0.0, 1.0 - trail, along > 0.0) * step(-0.002, along);
        sum += vec3<f32>(0.85, 0.9, 1.0) * glow * fade * 4.0;
    }
    return sum * amount;
}

// TMVS `nightDusk`/`nightClouds`: the last of the dusk along the horizon (warm towards the west) and long thin
// cloud streaks over it that hide the stars.
fn imp_night_dusk(rd: vec3<f32>) -> vec3<f32> {
    let west = normalize(vec3<f32>(-0.8, 0.0, 0.6));
    let side = saturate(dot(normalize(vec3<f32>(rd.x, 0.0, rd.z) + 1e-5), west) * 0.5 + 0.5);
    return mix(vec3<f32>(0.016, 0.026, 0.055), vec3<f32>(0.070, 0.042, 0.026), side * side * side);
}

fn imp_night_clouds(c0: vec3<f32>, rd: vec3<f32>) -> vec3<f32> {
    let y = rd.y;
    let band = exp(-max(y, 0.0) * 6.0);
    let dusk = imp_night_dusk(rd);
    var c = c0 + dusk * band;
    if (y > 0.0 && y < 0.7) {
        let h = normalize(rd.xz + 1e-5);
        let d = imp_fbm(vec3<f32>(h.x * 2.2, 0.55 / (y + 0.05) + g.wave.y * 0.002, h.y * 2.2) + vec3<f32>(3.1, 0.0, 7.7), 4);
        // Higher up the stretched noise shows its cells.
        let cover = smoothstep(0.42, 0.66, d) * smoothstep(0.0, 0.03, y) * (1.0 - smoothstep(0.12, 0.3, y));
        let cloud = mix(vec3<f32>(0.002, 0.003, 0.006), dusk * 1.4, band * smoothstep(0.6, 0.4, d));
        c = mix(c, cloud, cover * 0.95);
    }
    return c;
}

// TMVS tone curve (`shoulderCurve`, `tonemap`; knee 0.5, top 1): half per channel, half on the brightest channel.
fn imp_shoulder(x: vec3<f32>) -> vec3<f32> {
    let knee = 0.5;
    let over = max(x - knee, vec3<f32>(0.0));
    let s = knee + (1.0 - knee) * (1.0 - exp(-over / ((1.0 - knee) * 1.7)));
    return select(s, x, x < vec3<f32>(knee));
}

fn imp_tonemap(x: vec3<f32>) -> vec3<f32> {
    let peak = max(x.r, max(x.g, x.b));
    let hue = x * (imp_shoulder(vec3<f32>(peak)).x / max(peak, 1e-5));
    return mix(imp_shoulder(x), hue, 0.5);
}

// The night sky of TMVS's starry-night sky (sky mode 2, `customSky` without the ringed planet, which its presets
// switch off below Extreme): stars (the Night preset's amount 1.5), milky way, Orion, the moon, shooting stars,
// the dusk band and night clouds. TMVS's values are linear light; tone curve and sRGB encoding give the sky's gamma
// values.
// Gas and cloud noise one octave short of TMVS (5 -> 4; the last one is 1/32 of the amplitude), for the frame budget.
// `detail` off (the water's mirror image): airglow and the dusk band only, without the noise layers.
fn imp_night_sky(rd: vec3<f32>, detail: bool) -> vec3<f32> {
    let stars = 1.5;
    var c = vec3<f32>(0.0015, 0.0022, 0.0045) * (1.0 + 3.0 * exp(-max(rd.y, 0.0) * 5.0));
    if (!detail) {
        c += imp_night_dusk(rd) * exp(-max(rd.y, 0.0) * 6.0);
        let x = clamp(imp_tonemap(c), vec3<f32>(0.0), vec3<f32>(1.0));
        return select(1.055 * pow(x, vec3<f32>(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3<f32>(0.0031308));
    }
    c += imp_galaxy(rd) * 1.8;
    if (rd.y > -0.05) {
        c += imp_stars(rd, stars) + imp_orion(rd, stars);
        let moon = normalize(vec3<f32>(0.4, 0.5, -0.75));
        let m = dot(rd, moon);
        c += vec3<f32>(0.9, 0.95, 1.0) * (smoothstep(0.9993, 0.9996, m) * 3.0 + pow(saturate(m), 400.0) * 0.4);
        c += imp_meteors(rd, saturate(stars));
    }
    c = imp_night_clouds(c, rd);
    let x = clamp(imp_tonemap(c), vec3<f32>(0.0), vec3<f32>(1.0));
    return select(1.055 * pow(x, vec3<f32>(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3<f32>(0.0031308));
}
