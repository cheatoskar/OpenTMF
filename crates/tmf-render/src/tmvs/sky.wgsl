// TMVS sky (tmvs.hlsl:978-2140 without PS_Shelter, 2183-2289, 2723-2750): custom skies, sky environment, aurora,
// lightning, sky average, volumetric clouds, night haze. Literal port; builds on common.wgsl.
// Point-bound reads (pipeline.cpp bind(..., false): the normal/depth and the game's colour) use `texp`, the D3D9
// point sample; linear-bound ones use `tex`.

// tmvs.hlsl:978
fn sunScatter(rd: vec3<f32>, strength: f32) -> vec3<f32> {
    let mu = dot(rd, u.SunWorld.xyz);
    let mie = henyeyGreenstein(mu, 0.7) * 0.3 + henyeyGreenstein(mu, 0.25) * 0.4;
    return u.SunColor.rgb * mie * strength;
}

// tmvs.hlsl:988
fn hash13(p0: vec3<f32>) -> f32 {
    var p = fract(p0 * 0.1031);
    p += dot(p, p.zyx + 31.32);
    return fract((p.x + p.y) * p.z);
}

// tmvs.hlsl:994
fn noise3(p: vec3<f32>) -> f32 {
    let i = floor(p);
    var f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    let n000 = hash13(i);
    let n100 = hash13(i + vec3<f32>(1.0, 0.0, 0.0));
    let n010 = hash13(i + vec3<f32>(0.0, 1.0, 0.0));
    let n110 = hash13(i + vec3<f32>(1.0, 1.0, 0.0));
    let n001 = hash13(i + vec3<f32>(0.0, 0.0, 1.0));
    let n101 = hash13(i + vec3<f32>(1.0, 0.0, 1.0));
    let n011 = hash13(i + vec3<f32>(0.0, 1.0, 1.0));
    let n111 = hash13(i + vec3<f32>(1.0, 1.0, 1.0));
    return mix(mix(mix(n000, n100, f.x), mix(n010, n110, f.x), f.y),
               mix(mix(n001, n101, f.x), mix(n011, n111, f.x), f.y), f.z);
}

// tmvs.hlsl:1005
fn fbm(p0: vec3<f32>) -> f32 {
    var p = p0;
    var v = 0.0;
    var a = 0.5;
    for (var i = 0; i < 5; i++) {
        v += a * noise3(p);
        p = p * 2.03 + 17.1;
        a *= 0.5;
    }
    return v;
}

// tmvs.hlsl:1015
fn rotateY(v: vec3<f32>, a: f32) -> vec3<f32> {
    let c = cos(a);
    let s = sin(a);
    return vec3<f32>(c * v.x - s * v.z, v.y, s * v.x + c * v.z);
}

// tmvs.hlsl:1022
fn stars(rd: vec3<f32>, density: f32) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    for (var layer = 0; layer < 3; layer++) {
        let scale = select(select(340.0, 160.0, layer == 1), 70.0, layer == 0);
        let chance = select(select(0.065, 0.05, layer == 1), 0.02, layer == 0);
        let p = rd * scale;
        let cell = floor(p);
        let h = hash13(cell + f32(layer) * 71.0);
        if (h > 1.0 - chance * density) {
            let center = cell + 0.5 + (vec3<f32>(hash13(cell + 3.1), hash13(cell + 5.7), hash13(cell + 9.3)) - 0.5) * 0.6;
            let d = length(p - center);
            let size = select(select(0.15, 0.16, layer == 1), 0.07, layer == 0);
            var b = smoothstep(size, 0.0, d) * select(select(2.2, 4.0, layer == 1), 8.0, layer == 0);
            if (layer == 0) { b += exp(-d * 30.0) * 0.35; }
            let twinkle = 0.85 + 0.15 * sin(u.Proj2.z * (2.0 + h * 5.0) + h * 40.0);
            let t = fract(h * 91.7);
            let tint = select(select(vec3<f32>(1.0, 0.8, 0.6), vec3<f32>(1.0, 1.0, 1.0), t < 0.8), vec3<f32>(0.7, 0.8, 1.0), t < 0.3);
            sum += tint * b * twinkle;
        }
    }
    return sum;
}

// tmvs.hlsl:1053
fn galaxy(rd: vec3<f32>, grainy: bool) -> vec3<f32> {
    let bandNormal = normalize(vec3<f32>(0.35, 0.55, 0.76));
    let band = dot(rd, bandNormal);
    let core = exp(-band * band * 18.0);
    let wide = exp(-band * band * 4.0);
    let gas = fbm(rd * 5.0 + 3.0);
    let dust = smoothstep(0.45, 0.75, fbm(rd * 9.0 - 7.0));
    let axis = normalize(cross(bandNormal, vec3<f32>(0.0, 1.0, 0.0)));
    let bulge = pow(saturate(dot(rd, axis) * 0.5 + 0.5), 6.0);
    var col = mix(vec3<f32>(0.55, 0.62, 0.8), vec3<f32>(0.74, 0.78, 0.86), gas);
    col = mix(col, vec3<f32>(0.84, 0.85, 0.88), bulge);
    var grain = 1.0;
    if (grainy) {
        grain = noise3(rd * 70.0) * 0.6 + noise3(rd * 160.0 + 5.0) * 0.4;
        grain = 0.2 + 1.6 * grain * grain;
    }
    var g = col * (core * (0.0022 + gas * 0.0105) * (1.0 + bulge * 0.6) * grain + wide * 0.0005);
    g *= 1.0 - dust * core * 0.75;
    let neb = pow(fbm(rd * 2.5 + 11.0), 3.0);
    g += vec3<f32>(0.35, 0.12, 0.12) * neb * 0.006 + vec3<f32>(0.1, 0.18, 0.35) * pow(fbm(rd * 3.0 - 5.0), 4.0) * 0.015;
    return g;
}

// tmvs.hlsl:1083 (x: degrees east of the belt's middle, y: degrees north, z: magnitude, w: colour)
const kOrion = array<vec4<f32>, 8>(
    vec4<f32>(4.7, 8.6, 0.5, 1.0),
    vec4<f32>(-5.36, -7.0, 0.13, 0.0),
    vec4<f32>(-2.74, 7.55, 1.64, 0.15),
    vec4<f32>(2.86, -8.47, 2.07, 0.1),
    vec4<f32>(1.14, -0.74, 1.77, 0.1),
    vec4<f32>(0.0, 0.0, 1.69, 0.1),
    vec4<f32>(-1.05, 0.9, 2.23, 0.1),
    vec4<f32>(-0.27, 11.13, 3.4, 0.2),
);

// tmvs.hlsl:1095
fn orion(rd: vec3<f32>) -> vec3<f32> {
    let centre = normalize(rotateY(vec3<f32>(-0.55, 0.36, 0.56), u.Sky.z));
    let ex = normalize(cross(vec3<f32>(0.0, 1.0, 0.0), centre));
    let ey = cross(centre, ex);
    let local = vec3<f32>(dot(rd, ex), dot(rd, ey), dot(rd, centre));
    if (local.z < 0.9) { return vec3<f32>(0.0); }
    let deg = local.xy / local.z * 57.29578;
    var sum = vec3<f32>(0.0);
    var orionStars = kOrion;
    for (var i = 0; i < 8; i++) {
        let st = orionStars[i];
        let d = length(deg - st.xy);
        let b = pow(10.0, -0.4 * st.z);
        let tint = mix(vec3<f32>(0.75, 0.85, 1.0), vec3<f32>(1.0, 0.72, 0.45), st.w);
        sum += tint * b * (exp(-d * d * 180.0) * 10.0 + exp(-d * 9.0) * 0.05);
    }
    let m42 = deg - vec2<f32>(-0.22, -4.19);
    let neb = exp(-dot(m42, m42) * 1.4);
    sum += vec3<f32>(0.85, 0.42, 0.55) * neb * 0.05 + vec3<f32>(0.7, 0.9, 1.0) * exp(-dot(m42, m42) * 12.0) * 0.04;
    let r = length(deg - vec2<f32>(0.5, -1.0));
    let arc = exp(-(r - 8.5) * (r - 8.5) * 0.9) * smoothstep(-1.0, 3.0, deg.x) * (0.6 + 0.4 * fbm(rd * 40.0));
    sum += vec3<f32>(0.6, 0.1, 0.12) * arc * 0.012;
    return sum * saturate(u.Sky2.y);
}

// tmvs.hlsl:1124
var<private> g_skyEnv: bool = false;

// tmvs.hlsl:1126
fn spaceBackground(rd: vec3<f32>, grainy: bool) -> vec3<f32> {
    var c = galaxy(rd, grainy) * 1.8 + vec3<f32>(0.0015, 0.0022, 0.0045) * (1.0 + 3.0 * exp(-max(rd.y, 0.0) * 5.0));
    if (!g_skyEnv) { c += stars(rd, u.Sky2.y) + orion(rd); }
    return c;
}

// tmvs.hlsl:1135
fn meteors(rd: vec3<f32>, amount: f32) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    if (g_skyEnv) { return sum; }
    let t = u.Proj2.z / 2.7;
    for (var k = 0; k < 2; k++) {
        let slot = floor(t + f32(k) * 0.5) - f32(k) * 0.5;
        let age = (t - slot) * 2.7;
        let h1 = hash12(vec2<f32>(slot, 1.7 + f32(k)));
        let h2 = hash12(vec2<f32>(slot, 9.3 + f32(k)));
        let h3 = hash12(vec2<f32>(slot, 4.1 + f32(k)));
        if (h3 > 0.6 || age > 0.9) { continue; }
        let az = h1 * 6.2832;
        let el = 0.35 + h2 * 0.6;
        let start = vec3<f32>(sin(az) * cos(el), sin(el), cos(az) * cos(el));
        let dir = normalize(cross(start, vec3<f32>(cos(az + 1.3), 0.4 - h2, sin(az + 1.3))));
        let travel = age * 0.45;
        let head = normalize(start + dir * travel);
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

// tmvs.hlsl:1162 (HLSL float3x3(a, b, c) takes rows, WGSL columns: frame[i] is the same vector either way)
fn skyFrame(f: vec3<f32>) -> mat3x3<f32> {
    let r = normalize(cross(vec3<f32>(0.0, 1.0, 0.0), f));
    return mat3x3<f32>(r, cross(f, r), f);
}

// tmvs.hlsl:1167
fn blackHoleDirection() -> vec3<f32> {
    return u.BlackHole.xyz;
}

// tmvs.hlsl:1174
fn diskSample(x: vec3<f32>, dir: vec3<f32>, n: vec3<f32>, e1: vec3<f32>, e2: vec3<f32>) -> vec4<f32> {
    let inner = 3.0;
    let outer = 11.0;
    let r = length(x);
    if (r < inner * 0.9 || r > outer) { return vec4<f32>(0.0); }
    let phi = atan2(dot(x, e2), dot(x, e1));
    let period = 6.0;
    let omega = 0.7 * pow(inner / r, 1.5);
    let cycle = u.Proj2.z / period;
    var gas = 0.0;
    var weightSum = 0.0;
    var weightSq = 0.0;
    for (var layer = 0; layer < 2; layer++) {
        let c = cycle + f32(layer) * 0.5;
        let phase = fract(c);
        let w = 1.0 - abs(phase * 2.0 - 1.0);
        let a = phi - omega * phase * period + log(r) * 1.2;
        let seed = floor(c) * 7.31 + f32(layer) * 3.7;
        let q = vec3<f32>(cos(a) * 1.6, sin(a) * 1.6, r * 3.2 + seed);
        let nn = noise3(q) * 0.6 + noise3(q * vec3<f32>(2.3, 2.3, 2.9) + 5.0) * 0.4;
        gas += nn * w;
        weightSum += w;
        weightSq += w * w;
    }
    gas = 0.5 + (gas - 0.5 * weightSum) / sqrt(max(weightSq, 1e-3));
    var density = saturate(mix(0.3, 1.1, smoothstep(0.2, 0.8, gas)));
    density *= smoothstep(inner * 0.9, inner * 1.15, r) * smoothstep(outer, outer * 0.55, r);

    let heat = pow(inner / r, 1.6);
    var col = mix(vec3<f32>(1.0, 0.45, 0.15), vec3<f32>(1.0, 0.9, 0.78), saturate(heat * 1.6 + 0.15));
    col = mix(col, vec3<f32>(0.85, 0.9, 1.0), saturate(heat - 0.75) * 1.5);
    let v = min(sqrt(0.5 / max(r - 1.0, 0.5)), 0.7);
    let orbit = normalize(cross(n, x));
    let g = sqrt(1.0 - v * v) / (1.0 - v * dot(orbit, -dir));
    let beaming = clamp(g * g * g, 0.12, 3.5);
    let redshift = sqrt(saturate(1.0 - 1.0 / r));
    let emission = col * (0.6 + heat * 5.5) * beaming * redshift;
    return vec4<f32>(emission * density, saturate(density * 1.4));
}

// tmvs.hlsl:1225
fn blackHoleSky(rd: vec3<f32>, bh: vec3<f32>, dist: f32, grainy: bool) -> vec3<f32> {
    let frame = skyFrame(bh);
    let cosA = dot(rd, bh);
    let angle = acos(clamp(cosA, -1.0, 1.0));
    let n = normalize(frame[1] * cos(0.09) - frame[2] * sin(0.09) + frame[0] * 0.06);
    let e1 = normalize(cross(n, frame[2]));
    let e2 = cross(n, e1);

    var col = vec3<f32>(0.0);
    var alpha = 0.0;
    var closest = 1e4;
    var outDir: vec3<f32>;
    var background = 1.0;
    let traceRadius = 26.0;
    let inside = dist < traceRadius;
    let cone = select(asin(min(traceRadius / dist, 0.99)), 4.0, inside);
    if (dist > 0.0 && angle < cone) {
        var p = -bh * dist;
        if (!inside) {
            let b = dot(p, rd);
            let c = dot(p, p) - traceRadius * traceRadius;
            p += rd * (-b - sqrt(max(b * b - c, 0.0)));
        }
        var v = rd;
        let h = cross(p, v);
        let h2 = dot(h, h);
        var captured = false;
        for (var i = 0; i < 220; i++) {
            let r = length(p);
            closest = min(closest, r);
            let dt = clamp(0.06 * r, 0.02, 1.5);
            let prev = p;
            v += -1.5 * h2 * p / pow(r, 5.0) * dt;
            p += v * dt;
            let s0_ = dot(prev, n);
            let s1_ = dot(p, n);
            if (s0_ * s1_ < 0.0 && alpha < 0.99) {
                let x = mix(prev, p, s0_ / (s0_ - s1_));
                let d = diskSample(x, normalize(v), n, e1, e2);
                col += (1.0 - alpha) * d.rgb;
                alpha += (1.0 - alpha) * d.a;
            }
            if (r < 1.0 || alpha > 0.99) { captured = true; break; }
            if (r > traceRadius && dot(p, v) > 0.0) { break; }
            if (i == 219) { captured = true; }
        }
        outDir = normalize(v);
        let impact = dist * sin(angle);
        let outside = 2.0 / max(impact, 1.0) * (1.0 - sqrt(max(1.0 - impact * impact / (traceRadius * traceRadius), 0.0)));
        outDir = normalize(outDir + normalize(bh - outDir * dot(outDir, bh) + 1e-5) * outside);
        background = select(1.0 - alpha, 0.0, captured);
        if (!captured) { col += vec3<f32>(1.0, 0.92, 0.82) * exp(-abs(closest - 2.65) * 9.0) * 1.6 * (1.0 - alpha); }
    } else {
        let deflect = select(0.0, 2.0 / (dist * max(sin(angle), 1e-4)), dist > 0.0);
        outDir = select(rd, normalize(rd + normalize(bh - rd * cosA + 1e-5) * deflect), deflect > 0.0);
    }
    col += background * spaceBackground(outDir, grainy);
    if (dist <= 0.0) { return col; }
    let glow = exp(-angle * dist / 9.0) * smoothstep(2.3, 3.4, angle * dist);
    let halo = exp(-angle * dist / 45.0);
    return col + vec3<f32>(1.0, 0.78, 0.55) * (glow * 0.5 + halo * 0.06);
}

// tmvs.hlsl:1303
fn dirFromAngles(azimuth: f32, elevation: f32) -> vec3<f32> {
    return vec3<f32>(sin(azimuth) * cos(elevation), sin(elevation), cos(azimuth) * cos(elevation));
}

// tmvs.hlsl:1308
fn wrapAngle(a: f32) -> f32 { return a - 6.2831853 * floor(a / 6.2831853 + 0.5); }

// tmvs.hlsl:1310 (`type` is a WGSL keyword: `type_`)
fn planetAlbedo(type_: i32, lat: f32, lon: f32) -> vec3<f32> {
    let t = u.Proj2.z * 0.004;
    let turn = u.Proj2.z * 0.05;
    let jet = sin(lat * 15.0) * 0.035;
    let lonW = lon + turn + u.Proj2.z * jet;
    let cl = sqrt(saturate(1.0 - lat * lat));
    let q = vec3<f32>(cos(lonW) * cl, lat, sin(lonW) * cl);
    let spotLon = lon + turn + u.Proj2.z * sin(-0.38 * 15.0) * 0.035;
    let warp = (noise3(q * 4.0 + vec3<f32>(t, 0.0, 0.0)) - 0.5) * 0.09 + (noise3(q * 11.0 - vec3<f32>(0.0, t, 0.0)) - 0.5) * 0.035;
    let l = lat + warp;
    let bands = noise3(vec3<f32>(l * 9.0, 0.5, 1.5)) * 0.65 + noise3(vec3<f32>(l * 27.0, 3.5, 0.5)) * 0.35;
    let fine = noise3(vec3<f32>(l * 70.0, 2.0, 0.0) + vec3<f32>(0.0, q.x, q.z) * 0.4);
    var col: vec3<f32>;
    if (type_ == 1) {
        col = mix(vec3<f32>(0.55, 0.36, 0.24), vec3<f32>(0.95, 0.88, 0.76), smoothstep(0.35, 0.65, bands));
        col = mix(col, vec3<f32>(0.78, 0.5, 0.32), smoothstep(0.55, 0.8, fine) * 0.35);
        let spot = vec2<f32>(wrapAngle(spotLon - 1.2) * 0.55, (lat + 0.38) * 2.2);
        let swirl = noise3(vec3<f32>(spot * 6.0, t * 3.0));
        let oval = smoothstep(0.32, 0.18, length(spot) + (swirl - 0.5) * 0.08);
        col = mix(col, vec3<f32>(0.8, 0.38, 0.24), oval * 0.85);
    } else if (type_ == 2) {
        col = mix(vec3<f32>(0.13, 0.27, 0.72), vec3<f32>(0.32, 0.52, 0.92), smoothstep(0.3, 0.7, bands));
        let streak = smoothstep(0.72, 0.9, noise3(vec3<f32>(l * 40.0, 7.0, 0.0) + vec3<f32>(0.0, q.x, q.z) * 3.0));
        col = mix(col, vec3<f32>(0.9, 0.95, 1.0), streak * 0.6);
        let spot = vec2<f32>(wrapAngle(spotLon + 0.8) * 0.6, (lat + 0.25) * 2.4);
        col *= 1.0 - smoothstep(0.22, 0.12, length(spot)) * 0.55;
    } else if (type_ == 3) {
        col = mix(vec3<f32>(0.42, 0.22, 0.62), vec3<f32>(0.9, 0.6, 0.82), smoothstep(0.3, 0.7, bands));
        col = mix(col, vec3<f32>(0.25, 0.7, 0.75), smoothstep(0.6, 0.85, fine) * 0.4);
    } else {
        col = mix(vec3<f32>(0.78, 0.66, 0.45), vec3<f32>(0.97, 0.9, 0.72), smoothstep(0.25, 0.75, bands));
        col = mix(col, vec3<f32>(0.88, 0.8, 0.62), fine * 0.25);
        col = mix(col, vec3<f32>(0.56, 0.64, 0.7), smoothstep(0.78, 0.95, abs(lat)));
    }
    return col;
}

// tmvs.hlsl:1357
fn ringColor(type_: i32) -> vec3<f32> {
    if (type_ == 1) { return vec3<f32>(0.75, 0.62, 0.5); }
    if (type_ == 2) { return vec3<f32>(0.62, 0.72, 0.85); }
    if (type_ == 3) { return vec3<f32>(0.7, 0.85, 1.0); }
    return vec3<f32>(0.93, 0.84, 0.68);
}

// tmvs.hlsl:1367
fn ringDensity(type_: i32, rr: f32, x: vec2<f32>, near: f32, foot: f32) -> f32 {
    let inner = 1.3;
    let outer = select(2.45, 2.0, type_ == 2);
    if (rr < inner || rr > outer) { return 0.0; }
    var bands = 0.5 + 0.5 * noise3(vec3<f32>(rr * 42.0, 0.0, 0.0)) * noise3(vec3<f32>(rr * 11.0, 3.0, 0.0));
    bands *= mix(1.0, 0.45 + 0.9 * smoothstep(0.25, 0.75, noise3(vec3<f32>(rr * 300.0, 5.1, 0.7))), saturate(1.0 - foot * 300.0) * 0.6);
    bands *= mix(1.0, 0.6 + 0.8 * noise3(vec3<f32>(rr * 1100.0, 2.3, 8.1)), saturate(1.0 - foot * 1100.0) * 0.5);
    var d = bands * smoothstep(inner, inner + 0.06, rr) * smoothstep(outer, outer - 0.12, rr);
    d *= 1.0 - 0.92 * smoothstep(0.02, 0.0, abs(rr - (inner + outer) * 0.5 - 0.17));
    d *= mix(0.45, 1.0, smoothstep(1.55, 1.65, rr));
    let ringlets = noise3(vec3<f32>(rr * 160.0, 0.3, 2.1));
    d *= mix(1.0, smoothstep(0.2, 0.7, ringlets) * 0.85 + 0.15, near);
    d *= mix(1.0, 0.55 + 0.6 * noise3(vec3<f32>(rr * 520.0, 1.7, 4.2)), near);
    d *= mix(1.0, 0.6 + 0.6 * noise3(vec3<f32>(x * 600.0, rr * 300.0)), near * 0.3);
    if (type_ == 1) { d *= 0.7; }
    if (type_ == 2) { d *= 0.5; }
    return saturate(d);
}

// tmvs.hlsl:1388
fn blackHoleLight() -> vec4<f32> {
    let mode = i32(u.Sky.x + 0.5);
    if (u.BlackHole.w <= 0.0) { return vec4<f32>(0.0); }
    if (mode == 3) { return vec4<f32>(blackHoleDirection(), saturate(u.BlackHole.w * 0.45)); }
    if (mode == 5) { return vec4<f32>(blackHoleDirection(), saturate(u.BlackHole.w * 0.25)); }
    return vec4<f32>(0.0);
}

// tmvs.hlsl:1397
fn ringedPlanet(rd: vec3<f32>, light: vec3<f32>, dir: vec3<f32>) -> vec4<f32> {
    let size = u.Sky2.w;
    if (size <= 0.0) { return vec4<f32>(0.0); }
    let radius = sin(0.16 * size);
    let center = dir;
    let ringN = normalize(vec3<f32>(0.18, 1.0, -0.12));
    let toC = center;

    let b = dot(rd, toC);
    let c = dot(toC, toC) - radius * radius;
    let disc = b * b - c;
    let tPlanet = select(1e9, b - sqrt(disc), disc > 0.0);
    let denom = dot(rd, ringN);
    let tRing = select(-1.0, dot(center, ringN) / denom, abs(denom) > 1e-5);

    var result = vec4<f32>(0.0);
    if (tRing > 0.0 && tRing < tPlanet) {
        let x = rd * tRing - center;
        let rr = length(x) / radius;
        if (rr > 1.22 && rr < 2.3) {
            let bands = 0.55 + 0.45 * noise3(vec3<f32>(rr * 38.0, 0.0, 0.0)) * noise3(vec3<f32>(rr * 9.0, 3.0, 0.0));
            var density = bands * smoothstep(1.22, 1.3, rr) * smoothstep(2.3, 2.15, rr);
            density *= 1.0 - 0.9 * smoothstep(0.015, 0.0, abs(rr - 1.95));
            density *= mix(0.55, 1.0, smoothstep(1.5, 1.6, rr));
            let wp = rd * tRing;
            let lb = dot(light, center - wp);
            let lc = dot(center - wp, center - wp) - radius * radius;
            let shadow = select(1.0, 0.08, lb > 0.0 && lb * lb - lc > 0.0);
            let type_ = i32(u.Planet.x + 0.5);
            density *= select(select(1.0, 0.6, type_ == 2), 0.7, type_ == 1);
            let ringCol = ringColor(type_) * (0.35 + 0.65 * abs(dot(light, ringN))) * shadow;
            result = vec4<f32>(ringCol * 0.7 * density, density * 0.85);
        }
    }
    if (tPlanet < 1e8 && (result.a < 0.999)) {
        let x = rd * tPlanet;
        let nrm = normalize(x - center);
        let lat = dot(nrm, ringN);
        let e1 = normalize(cross(ringN, vec3<f32>(0.3, 0.1, 0.9)));
        let lon = atan2(dot(nrm, cross(ringN, e1)), dot(nrm, e1));
        let albedo = planetAlbedo(i32(u.Planet.x + 0.5), lat, lon);
        let ndl = dot(nrm, light);
        let lit = smoothstep(-0.08, 0.35, ndl);
        let denomL = dot(light, ringN);
        let tl = select(-1.0, dot(center - x, ringN) / denomL, abs(denomL) > 1e-4);
        let rs = select(0.0, length(x + light * tl - center) / radius, tl > 0.0);
        let ringShadow = select(1.0, 0.35, rs > 1.25 && rs < 2.3);
        let limb = pow(saturate(dot(nrm, -rd)), 0.35);
        let planet = albedo * (lit * ringShadow * 0.8 * limb + 0.01);
        result = vec4<f32>(result.rgb + (1.0 - result.a) * planet, 1.0);
    }
    return result;
}

// tmvs.hlsl:1457
fn moon(rd: vec3<f32>, dir: vec3<f32>, radius: f32, light: vec3<f32>, tint: vec3<f32>) -> vec4<f32> {
    let b = dot(rd, dir);
    let disc = b * b - (1.0 - radius * radius);
    if (disc <= 0.0 || b <= 0.0) { return vec4<f32>(0.0); }
    let x = rd * (b - sqrt(disc));
    let nrm = normalize(x - dir);
    let craters = noise3(nrm * 9.0) * 0.6 + noise3(nrm * 23.0) * 0.4;
    let albedo = tint * (0.55 + 0.45 * craters);
    return vec4<f32>(albedo * (saturate(dot(nrm, light)) * 0.9 + 0.012), smoothstep(0.0, radius * radius * 0.08, disc));
}

// tmvs.hlsl:1468
fn ringWorldSky(rd: vec3<f32>) -> vec3<f32> {
    let type_ = i32(u.Planet.x + 0.5);
    var sun = u.SunWorld.xyz;
    if (u.SunView.w < 0.5 || sun.y < -0.3) { sun = normalize(vec3<f32>(0.5, 0.35, -0.8)); }

    var col = blackHoleSky(rd, blackHoleDirection(), select(0.0, 70.0 / (u.BlackHole.w * 0.55), u.BlackHole.w > 0.0), false);
    if (u.BlackHole.w <= 0.0) {
        let mu = dot(rd, sun);
        col += u.SunColor.rgb * (smoothstep(0.99955, 0.9998, mu) * 6.0 + pow(saturate(mu), 300.0) * 0.6 + pow(saturate(mu), 20.0) * 0.03);
    }

    let m1 = moon(rd, normalize(rotateY(vec3<f32>(-0.75, 0.38, -0.3), u.Sky.z)), 0.022, sun, vec3<f32>(0.8, 0.78, 0.74));
    col = mix(col, m1.rgb, m1.a);
    let m2 = moon(rd, normalize(rotateY(vec3<f32>(0.2, 0.55, -0.9), u.Sky.z)), 0.009, sun, vec3<f32>(0.85, 0.7, 0.55));
    col = mix(col, m2.rgb, m2.a);

    if (u.Sky2.w <= 0.0) { return col; }
    let view = i32(u.Planet.y + 0.5);
    let dir = dirFromAngles(u.Planet.z, u.Planet.w);
    let size = max(u.Sky2.w, 0.3);
    let dist = select(select(5.5, 2.6, view == 1), 2.8, view == 2) / size;
    var center = dir * dist;
    let side = normalize(cross(vec3<f32>(0.0, 1.0, 0.0), dir));
    var inPlane: vec3<f32>;
    var ringN: vec3<f32>;
    if (view == 0) {
        inPlane = normalize(side * cos(0.32) + vec3<f32>(0.0, 1.0, 0.0) * sin(0.32));
        ringN = normalize(cross(inPlane, dir));
        if (ringN.y < 0.0) { ringN = -ringN; }
        center -= ringN * (dist * 0.22 + dot(center, ringN));
    } else {
        let roll = select(0.45, 0.35, view == 2);
        let up = normalize(cross(dir, side));
        ringN = normalize(up * cos(roll) + side * sin(roll));
        inPlane = normalize(cross(dir, ringN));
        let offset = select(0.15, -0.06, view == 2);
        center -= ringN * (dot(center, ringN) - offset);
    }
    let axis = normalize(ringN + dir * 0.05);
    sun = normalize(-dir * 0.55 + side * 0.65 + select(select(ringN * 0.45, -ringN * 0.3, view == 1), vec3<f32>(0.0, 0.5, 0.0), view == 0));

    let b = dot(rd, center);
    let disc = b * b - (dot(center, center) - 1.0);
    let tPlanet = select(1e9, b - sqrt(disc), disc > 0.0 && b > 0.0);
    let denom = dot(rd, ringN);
    let tRing = select(-1.0, dot(center, ringN) / denom, abs(denom) > 1e-6);

    var planetCol = vec3<f32>(0.0);
    var planetA = 0.0;
    if (tPlanet < 1e8) {
        let x = rd * tPlanet;
        let nrm = normalize(x - center);
        let lat = dot(nrm, axis);
        let e1 = normalize(cross(axis, vec3<f32>(0.3, 0.1, 0.9)));
        let lon = atan2(dot(nrm, cross(axis, e1)), dot(nrm, e1));
        let albedo = planetAlbedo(type_, lat, lon);
        let ndl = dot(nrm, sun);
        let lit = smoothstep(-0.06, 0.4, ndl);
        let dl = dot(sun, ringN);
        let tl = select(-1.0, dot(center - x, ringN) / dl, abs(dl) > 1e-4);
        let sx = x + sun * tl - center;
        var ringShadow = 1.0;
        if (tl > 0.0) { ringShadow = 1.0 - ringDensity(type_, length(sx), sx.xz, 0.0, 1.0) * 0.75; }
        let rim = pow(1.0 - saturate(dot(nrm, -rd)), 3.0);
        let atmo = select(select(vec3<f32>(1.0, 0.85, 0.65), vec3<f32>(0.8, 0.5, 1.0), type_ == 3), vec3<f32>(0.4, 0.6, 1.0), type_ == 2);
        planetCol = albedo * (lit * ringShadow * 0.7 + 0.012) + atmo * rim * saturate(ndl + 0.3) * 0.35;
        planetA = smoothstep(0.0, 0.002 * dist, disc);
    }
    var ringCol = vec3<f32>(0.0);
    var ringA = 0.0;
    if (tRing > 0.0) {
        let x = rd * tRing - center;
        let rr = length(x);
        let px = vec2<f32>(dot(x, inPlane), dot(x, dir));
        let foot = tRing * 2.0 / (abs(u.Proj.y) * u.Screen.y) / max(abs(denom), 0.02);
        let d = ringDensity(type_, rr, px, saturate(1.0 - tRing / 1.2), foot);
        if (d > 0.0) {
            let wp = rd * tRing;
            let lb = dot(sun, center - wp);
            let lc = dot(center - wp, center - wp) - 1.0;
            let shadow = select(1.0, 0.06, lb > 0.0 && lb * lb - lc > 0.0);
            let litSide = dot(sun, ringN) * -denom > 0.0;
            let front = 0.35 + 0.65 * saturate(abs(dot(sun, ringN)) * 2.0);
            let forward = pow(saturate(dot(rd, sun)), 6.0) * 1.5;
            let near = saturate(1.0 - tRing / 1.2);
            ringCol = ringColor(type_) * select(front * 0.35 + forward, front, litSide) * shadow * mix(0.65, 0.8, near);
            ringA = d * mix(0.9, 0.8, near);
        }
    }
    if (tRing > 0.0 && tRing < tPlanet) {
        col = mix(mix(col, planetCol, planetA), ringCol, ringA);
    } else {
        col = mix(mix(col, ringCol, ringA), planetCol, planetA);
    }
    return col;
}

// tmvs.hlsl:1588
fn noise2(p: vec2<f32>) -> f32 {
    let i = floor(p);
    var f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    let a = hash12(i);
    let b = hash12(i + vec2<f32>(1.0, 0.0));
    let c = hash12(i + vec2<f32>(0.0, 1.0));
    let d = hash12(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

// tmvs.hlsl:1597
fn auroraCurtain(p0: vec2<f32>, t: f32, footprint: f32) -> f32 {
    var p = p0;
    let w = vec2<f32>(noise2(p * 0.45 + vec2<f32>(t, 0.0)), noise2(p * 0.45 + vec2<f32>(5.2, 1.3 - t)));
    p += (w - 0.5) * 3.2;
    let activity = smoothstep(0.4 - 0.12 * saturate(length(p) / 25.0), 0.75, noise2(p * 0.12 + vec2<f32>(3.7, t * 0.5)));
    let k = 26.0 / (1.0 + footprint * 12.0);
    let fine = saturate(1.0 - footprint * 3.0);
    let n = noise2(p * 0.7) * mix(1.0, 0.7, fine) + (noise2(p * 1.6 + 9.1) - 0.5) * 0.3 * fine + 0.15 * fine;
    return exp(-abs(n - 0.5) * k) * pow(k / 26.0, 0.6) * activity;
}

// tmvs.hlsl:1612
fn auroraCurtains(rd: vec3<f32>, slices: f32, jitter: f32, pixAngle: f32) -> vec3<f32> {
    if (rd.y <= 0.0) { return vec3<f32>(0.0); }
    let ca = cos(u.Sky.z);
    let sa = sin(u.Sky.z);
    let flat_ = vec2<f32>(rd.x * ca - rd.z * sa, rd.x * sa + rd.z * ca);
    let t = u.Proj2.z * 0.02 * u.Sky3.x;
    let stride = 40.0 / slices;
    var acc = vec3<f32>(0.0);
    var avg = vec3<f32>(0.0);
    for (var i = 0; i < i32(slices); i++) {
        let fi = (f32(i) + jitter) * stride;
        let height = 1.0 + pow(fi, 1.4) * 0.012;
        let den = rd.y * 1.6 + 0.12;
        let q = height / den * 1.6;
        let p = flat_ * q;
        let footprint = (q + 1.6 * q / den) * pixAngle;
        let curtain = auroraCurtain(p, t, footprint);
        var tint = mix(vec3<f32>(0.12, 1.0, 0.4), vec3<f32>(0.15, 0.65, 0.95), saturate((fi - 8.0) / 24.0));
        tint = mix(tint, vec3<f32>(0.75, 0.25, 0.9), saturate((fi - 22.0) / 18.0));
        avg = mix(avg, tint * curtain, 1.0 - pow(0.55, stride));
        acc += avg * exp2(-fi * 0.085) * smoothstep(0.0, 4.0, fi) * stride;
    }
    return acc * 0.2 * smoothstep(0.0, 0.06, rd.y);
}

// tmvs.hlsl:1639
fn clearSkyBase(rd: vec3<f32>, sun: vec3<f32>, elev: f32, warm: bool) -> vec3<f32> {
    let y = max(rd.y, 0.0);
    let day = saturate(elev * 4.0 + 0.3);
    var zenith = mix(vec3<f32>(0.02, 0.03, 0.08), vec3<f32>(0.12, 0.3, 0.75), day);
    var horizon = mix(vec3<f32>(0.9, 0.45, 0.25), vec3<f32>(0.6, 0.78, 1.0), saturate(elev * 3.0));
    var rise = 0.45;
    if (warm) {
        let t = saturate(elev * 3.0);
        horizon = mix(vec3<f32>(1.0, 0.53, 0.2), vec3<f32>(0.6, 0.78, 1.0), t * t);
        zenith *= vec3<f32>(1.15, 1.0, 0.78);
        rise = 0.65;
    }
    horizon *= mix(0.15, 1.0, day);
    var col = mix(horizon, zenith, pow(y, rise));
    let mu = dot(rd, sun);
    let sunCol = u.SunColor.rgb * select(vec3<f32>(1.0), mix(vec3<f32>(1.0, 0.62, 0.38), vec3<f32>(1.0), saturate(elev * 3.0)), warm);
    col += sunCol * (henyeyGreenstein(mu, 0.75) * 0.25 + pow(saturate(mu), 8.0) * 0.4) * day * u.Rays.z;
    let sunMu = saturate(mu);
    col += sunCol * (pow(sunMu, 1500.0) * 16.0 + pow(sunMu, 250.0) * 2.5 * u.Rays.z) * day;
    return col;
}

// tmvs.hlsl:1674
fn skyColourShifted() -> bool { return u.SkyLook.x > 1.5; }

// tmvs.hlsl:1677
fn clearSky(rd: vec3<f32>) -> vec3<f32> {
    let sun = u.SunWorld.xyz;
    let shifted = skyColourShifted() && !g_skyEnv;
    let elev = select(sun.y, u.SkyLook.x - 2.0, shifted);
    let day = saturate(elev * 4.0 + 0.3);
    var col = clearSkyBase(rd, sun, elev, shifted);
    if (rd.y > 0.01) {
        let cp = rd.xz / rd.y * 2.0 + vec2<f32>(u.Proj2.z * 0.01, u.Proj2.z * 0.004);
        let d = fbm(vec3<f32>(cp, 0.0));
        let cover = smoothstep(0.62 - u.Sky2.x * 0.3, 0.85, d);
        let light = saturate(0.6 + 0.6 * dot(normalize(vec3<f32>(rd.x, 0.0, rd.z) + 1e-4), normalize(vec3<f32>(sun.x, 0.0, sun.z) + 1e-4)));
        let cloudCol = mix(vec3<f32>(0.55, 0.6, 0.7) * mix(0.2, 1.0, day), u.SunColor.rgb * 1.2, light * day);
        col = mix(col, cloudCol, cover * smoothstep(0.01, 0.15, rd.y) * 0.9);
    }
    // Host: the stars only where they count (x 0 adds nothing; by day the factor is 0).
    let night = saturate(1.0 - day * 1.5);
    if (night > 0.0) { col += spaceBackground(rd, true) * night * 0.6; }
    return col;
}

// tmvs.hlsl:1805
fn nightDusk(rd: vec3<f32>) -> vec3<f32> {
    let west = normalize(rotateY(vec3<f32>(-0.8, 0.0, 0.6), u.Sky.z));
    let side = saturate(dot(normalize(vec3<f32>(rd.x, 0.0, rd.z) + 1e-5), west) * 0.5 + 0.5);
    return mix(vec3<f32>(0.016, 0.026, 0.055), vec3<f32>(0.070, 0.042, 0.026), side * side * side);
}

// tmvs.hlsl:1811
fn nightClouds(c0: vec3<f32>, rd: vec3<f32>) -> vec3<f32> {
    var c = c0;
    let y = rd.y;
    let band = exp(-max(y, 0.0) * 6.0);
    let dusk = nightDusk(rd);
    c += dusk * band * saturate(u.Sky.y * 1.5);
    if (y > 0.0) {
        let h = normalize(rd.xz + 1e-5);
        let d = fbm(vec3<f32>(h.x * 2.2, 0.55 / (y + 0.05) + u.Proj2.z * 0.002, h.y * 2.2) + vec3<f32>(3.1, 0.0, 7.7));
        let cover = smoothstep(0.38, 0.62, d) * smoothstep(0.0, 0.03, y) * (1.0 - smoothstep(0.3, 0.7, y));
        let cloud = mix(vec3<f32>(0.002, 0.003, 0.006), dusk * 1.4, band * smoothstep(0.6, 0.4, d));
        c = mix(c, cloud, cover * 0.95 * saturate(u.Sky.y * 1.5));
    }
    return c;
}

// tmvs.hlsl:1829
fn customSky(rd: vec3<f32>, mode: i32) -> vec3<f32> {
    var c: vec3<f32>;
    if (mode == 1) {
        c = clearSky(rd);
    } else if (mode == 2) {
        c = spaceBackground(rd, true);
        let moon = normalize(rotateY(vec3<f32>(0.4, 0.5, -0.75), u.Sky.z));
        let m = dot(rd, moon);
        c += vec3<f32>(0.9, 0.95, 1.0) * (smoothstep(0.9993, 0.9996, m) * 3.0 + pow(saturate(m), 400.0) * 0.4);
        let planet = ringedPlanet(rd, moon, normalize(rotateY(vec3<f32>(-0.62, 0.14, 0.8), u.Sky.z)));
        c = c * (1.0 - planet.a) + planet.rgb * 0.5;
        c += meteors(rd, saturate(u.Sky2.y));
        c = nightClouds(c, rd);
    } else if (mode == 3) {
        c = blackHoleSky(rd, blackHoleDirection(), select(0.0, 70.0 / u.BlackHole.w, u.BlackHole.w > 0.0), true);
        let pdir = dirFromAngles(u.Planet.z, u.Planet.w);
        let planet = ringedPlanet(rd, normalize(blackHoleDirection() * 0.45 - pdir * 0.75 + vec3<f32>(0.0, 0.35, 0.0)), pdir);
        c = c * (1.0 - planet.a) + planet.rgb;
        c += meteors(rd, saturate(u.Sky2.y));
    } else if (mode == 5) {
        c = ringWorldSky(rd);
        c += meteors(rd, saturate(u.Sky2.y) * 0.6);
    } else {
        c = spaceBackground(rd, true) * 0.7;
        c += meteors(rd, saturate(u.Sky2.y));
        c = mix(c, c * 0.15 + vec3<f32>(0.01, 0.012, 0.02), smoothstep(0.0, -0.08, rd.y));
    }
    return c * u.Sky.w;
}

// tmvs.hlsl:1883
fn skyCoverage(uv: vec2<f32>, rd: vec3<f32>) -> vec2<f32> {
    if (u.Light2.y < -0.5) { return vec2<f32>(1.0, 1.0); }
    let px = u.Screen.zw * 2.0;
    var lo = 1e3;
    var hi = 0.0;
    var l: array<f32, 9>;
    var w: array<f32, 9>;
    for (var j = -1; j <= 1; j++) {
        for (var i = -1; i <= 1; i++) {
            let q = uv + vec2<f32>(f32(i), f32(j)) * px;
            let k = (j + 1) * 3 + (i + 1);
            l[k] = luma(toLinear(texp(s2, q).rgb));
            w[k] = select(0.0, 1.0, texp(s0, q).w >= SKY_Z);
            lo = select(lo, min(lo, l[k]), w[k] > 0.5);
            hi = select(hi, max(hi, l[k]), w[k] > 0.5);
        }
    }
    let busy = (hi - lo) / (hi + 0.05);
    var bend = 0.0;
    for (var m = 0; m < 4; m++) { bend = max(bend, abs(l[m] + l[8 - m] - 2.0 * l[4]) * w[m] * w[8 - m]); }
    var keep = smoothstep(0.08, 0.2, busy) * smoothstep(0.25, 0.55, bend / (hi + 0.05));
    if (u.SunView.w > 0.5) { keep *= smoothstep(0.995, 0.98, dot(rd, u.SunWorld.xyz)); }
    let alpha = saturate((hi - l[4]) / max(hi - lo, 1e-4));
    return vec2<f32>(1.0 - keep * alpha, saturate(lo / max(l[4], 1e-4)));
}

// tmvs.hlsl:1913
fn skyEnvUV(r: vec3<f32>) -> vec2<f32> { return r.xz / (1.0 + abs(r.y)) * 0.5 + 0.5; }

// tmvs.hlsl:1925
fn skyEdgeTap(k: f32) -> vec2<f32> {
    let n = fmod_h(k, 8.0);
    let dy = select(select(1.0, 0.0, n < 4.5), -1.0, n < 2.5);
    let dx = select(select(n - 6.0, select(1.0, -1.0, n < 3.5), n < 4.5), n - 1.0, n < 2.5);
    return vec2<f32>(dx, dy) * select(2.0, 1.0, k < 7.5);
}

// tmvs.hlsl:1932
fn skyEdge(uv: vec2<f32>) -> vec4<f32> {
    let px = u.Screen.zw;
    var sky1 = vec3<f32>(0.0);
    var sky2 = vec3<f32>(0.0);
    var obj1 = vec3<f32>(0.0);
    var obj2 = vec3<f32>(0.0);
    var n1 = 0.0;
    var n2 = 0.0;
    var m1 = 0.0;
    var m2 = 0.0;
    var skyTaps = 0.0;
    for (var t = 0; t < 16; t++) { skyTaps += select(0.0, 1.0, texp(s0, uv + skyEdgeTap(f32(t)) * px).w >= SKY_Z); }
    if (skyTaps < 0.5 || skyTaps > 15.5) { return vec4<f32>(0.0, 0.0, 0.0, -1.0); }
    for (var k = 0; k < 16; k++) {
        let q = uv + skyEdgeTap(f32(k)) * px;
        let sky = select(0.0, 1.0, texp(s0, q).w >= SKY_Z);
        let c = toLinear(texp(s2, q).rgb);
        if (k < 8) { sky1 += c * sky; n1 += sky; obj1 += c * (1.0 - sky); m1 += 1.0 - sky; }
        else { sky2 += c * sky; n2 += sky; obj2 += c * (1.0 - sky); m2 += 1.0 - sky; }
    }
    if (m1 + m2 < 0.5 || n1 + n2 < 0.5) { return vec4<f32>(0.0, 0.0, 0.0, -1.0); }
    let g = select(sky1 / n1, sky2 / n2, n2 > 0.5);
    let o = select(obj1 / m1, obj2 / m2, m2 > 0.5);
    let d = o - g;
    let dd = dot(d, d);
    if (dd < 1e-3) { return vec4<f32>(0.0, 0.0, 0.0, -1.0); }
    let c = toLinear(texp(s2, uv).rgb);
    var a = saturate(dot(c - g, d) / dd);
    if (texp(s0, uv).w < SKY_Z) {
        var off = 0.0;
        for (var m = 0; m < 16; m++) {
            let q = uv + skyEdgeTap(f32(m)) * px;
            let e = toLinear(texp(s2, q).rgb) - g;
            let across = e - d * (dot(e, d) / dd);
            off = max(off, dot(across, across) * select(0.0, 1.0, texp(s0, q).w < SKY_Z));
        }
        let across = c - g - d * (dot(c - g, d) / dd);
        off = max(off, dot(across, across));
        a = mix(a, 1.0, smoothstep(0.03, 0.12, off / dd));
    }
    return vec4<f32>(g, a);
}

// Host optimisation, not TMVS passes: where skyEdge's taps (up to 2 px away) all see sky or all see objects, its
// answer is known and skyPass skips it; the result is the same. PS_SkyBlocks (s0 = full n/d, 1/4 size): per 4x4
// block, r = any sky, g = any object. PS_SkyTiles (s0 = the blocks, same size): 1 when the block and its 8 neighbours
// (every pixel within 4 px) are all sky, 0 when none is, 0.5 when mixed.
@fragment
fn PS_SkyBlocks(i: VOut) -> @location(0) vec4<f32> {
    let d = vec2<i32>(textureDimensions(s0));
    let b0 = vec2<i32>(i.pos.xy) * 4;
    var sky = 0.0;
    var obj = 0.0;
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            let isSky = textureLoad(s0, min(b0 + vec2<i32>(x, y), d - 1), 0).w >= SKY_Z;
            sky = max(sky, select(0.0, 1.0, isSky));
            obj = max(obj, select(1.0, 0.0, isSky));
        }
    }
    return vec4<f32>(sky, obj, 0.0, 1.0);
}

@fragment
fn PS_SkyTiles(i: VOut) -> @location(0) vec4<f32> {
    let d = vec2<i32>(textureDimensions(s0));
    let t = vec2<i32>(i.pos.xy);
    var seen = vec2<f32>(0.0);
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            seen = max(seen, textureLoad(s0, clamp(t + vec2<i32>(x, y), vec2<i32>(0), d - 1), 0).rg);
        }
    }
    return vec4<f32>(select(select(0.5, 1.0, seen.y < 0.5), 0.0, seen.x < 0.5), 0.0, 0.0, 1.0);
}

// s3 = PS_SkyTiles (host).
fn skyTile(uv: vec2<f32>) -> f32 {
    let d = vec2<i32>(textureDimensions(s3));
    return textureLoad(s3, clamp(vec2<i32>(floor(uv * u.Screen.xy)) / 4, vec2<i32>(0), d - 1), 0).r;
}

// tmvs.hlsl:1977 (plus the host's tile test: skyEdge only where its taps can see both sky and objects)
fn skyPass(uv: vec2<f32>, mode: i32) -> vec4<f32> {
    let env = mode != 5 && pc.Pass1.x > 0.5;
    var q = uv * 2.0 - 1.0;
    q /= max(length(q), 1.0);
    let q2 = dot(q, q);
    var rd = vec3<f32>(2.0 * q.x, 1.0 - q2, 2.0 * q.y) / (1.0 + q2);
    var edge = vec4<f32>(0.0, 0.0, 0.0, -1.0);
    var objectEdge = false;
    if (!env) {
        let tile = skyTile(uv);
        if (tile < 0.25) { return vec4<f32>(0.0); }
        if (texp(s0, uv).w < SKY_Z) {
            if (mode == 5) { return vec4<f32>(0.0); }
            edge = skyEdge(uv);
            if (edge.w < 0.0) { return vec4<f32>(0.0); }
            objectEdge = true;
        } else if (mode != 5 && tile < 0.75) {
            edge = skyEdge(uv);
        }
        rd = viewToWorldDir(normalize(viewPosition(uv, 1.0)));
    }
    g_skyEnv = env;
    var c = customSky(rd, mode);
    if (env) { return vec4<f32>(min(c, vec3<f32>(12.0)), 0.0); }
    if (mode != 5 && edge.w >= 0.0) {
        let here = toLinear(texp(s2, uv).rgb);
        let ours = (1.0 - edge.w) * min(c, vec3<f32>(12.0));
        let k = saturate(luma(max(here - (1.0 - edge.w) * edge.xyz, vec3<f32>(0.0))) / max(luma(here), 1e-4));
        if (objectEdge) { return vec4<f32>(ours, -1.0 - k); }
        return vec4<f32>(max(here - (1.0 - edge.w) * edge.xyz, vec3<f32>(0.0)) + ours, 1.0 - edge.w);
    }
    if (mode == 4) { c += easuSample(s1, uv, pc.Pass0) * u.Sky.w * u.Sky2.z; }
    let coverage = skyCoverage(uv, rd);
    let cover = coverage.x;
    var game = toLinear(texp(s2, uv).rgb) * coverage.y;
    game = mix(game, luma(game) * vec3<f32>(0.55, 0.72, 1.0), u.Sky.y * 0.55) * mix(1.0, 0.16, u.Sky.y);
    return vec4<f32>(mix(game, min(c, vec3<f32>(12.0)), cover), cover);
}

// tmvs.hlsl:2023-2027
@fragment fn PS_SkyClear(i: VOut) -> @location(0) vec4<f32> { return skyPass(i.uv, 1); }
@fragment fn PS_SkyStars(i: VOut) -> @location(0) vec4<f32> { return skyPass(i.uv, 2); }
@fragment fn PS_SkyBlackHole(i: VOut) -> @location(0) vec4<f32> { return skyPass(i.uv, 3); }
@fragment fn PS_SkyAurora(i: VOut) -> @location(0) vec4<f32> { return skyPass(i.uv, 4); }
@fragment fn PS_SkyRing(i: VOut) -> @location(0) vec4<f32> { return skyPass(i.uv, 5); }

// tmvs.hlsl:2031
@fragment
fn PS_AuroraHalf(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let vpos = vpos_of(i.pos);
    let o = pc.Pass0.zw * 0.5;
    let z = max(max(texp(s0, uv + vec2<f32>(-o.x, -o.y)).w, texp(s0, uv + vec2<f32>(o.x, -o.y)).w),
                max(texp(s0, uv + vec2<f32>(-o.x, o.y)).w, texp(s0, uv + vec2<f32>(o.x, o.y)).w));
    if (z < SKY_Z) { return vec4<f32>(0.0); }
    let rd = viewToWorldDir(normalize(viewPosition(uv, 1.0)));
    let rdNext = viewToWorldDir(normalize(viewPosition(uv + vec2<f32>(0.0, pc.Pass0.w * 2.0), 1.0)));
    return vec4<f32>(auroraCurtains(rd, pc.Pass0.x, ign(vpos), length(rdNext - rd)), 1.0);
}

// tmvs.hlsl:2044
fn boltWalk(x: f32, seed: f32) -> f32 {
    let i = floor(x);
    let a = hash12(vec2<f32>(i, seed)) * 2.0 - 1.0;
    let b = hash12(vec2<f32>(i + 1.0, seed)) * 2.0 - 1.0;
    return mix(a, b, fract(x));
}

// tmvs.hlsl:2051
fn boltPath(h: f32, seed: f32) -> f32 {
    return boltWalk(h * 6.0, seed) * 0.55 + boltWalk(h * 21.0, seed + 3.1) * 0.2 + boltWalk(h * 67.0, seed + 7.7) * 0.06;
}

// tmvs.hlsl:2055
fn boltLine(d: f32, width: f32) -> f32 {
    return exp(-d * d / (width * width)) + 0.015 * exp(-abs(d) / (width * 6.0));
}

// tmvs.hlsl:2059
fn lightningBolt(rd: vec3<f32>) -> vec3<f32> {
    if (u.Light2.w < 0.0 || u.Light2.z <= 0.02) { return vec3<f32>(0.0); }
    let stepD = floor(u.Light2.w / 7.0);
    let az = u.Light2.w - stepD * 7.0;
    let distance = stepD / 50.0;
    let range = mix(900.0, 4500.0, distance);
    let base = max(select(650.0, u.Clouds.z, u.Clouds.x > 0.0), 900.0) - u.UpView.w;
    let top = atan(max(base, 100.0) / range);
    var da = atan2(rd.x, rd.z) - az;
    da -= 6.2831853 * floor(da / 6.2831853 + 0.5);
    let e = asin(clamp(rd.y, -1.0, 1.0));
    let h = e / top;
    let q = vec2<f32>(da * cos(e), e) / top;
    if (h < -0.1 || h > 1.1 || abs(q.x) > 1.2) { return vec3<f32>(0.0); }
    let px = 2.0 / (u.Proj.y * u.Screen.y);
    let width = max(4.0 / range, px * 0.8) / top;
    let seed = az * 13.7;
    let mainX = boltPath(h, seed) * 0.35;
    var b = boltLine(q.x - mainX, width);
    for (var k = 0; k < 2; k++) {
        let h0 = select(0.5, 0.78, k == 0);
        let len = select(0.25, 0.35, k == 0);
        let t = (h0 - h) / len;
        if (t < 0.0 || t > 1.0) { continue; }
        let side = select(-1.0, 1.0, hash12(vec2<f32>(seed, f32(k))) > 0.5);
        let x = boltPath(h0, seed) * 0.35 + side * t * len * 0.8 + boltWalk(t * 9.0, seed + f32(k) * 5.3) * 0.05 * t;
        b += boltLine(q.x - x, width * 0.7) * 0.5 * (1.0 - t);
    }
    b *= smoothstep(1.08, 0.92, h) * (1.0 - 0.55 * distance);
    let strobe = saturate(u.Light2.z * 1.4 - 0.15);
    return vec3<f32>(0.82, 0.86, 1.0) * b * strobe * 10.0;
}

// tmvs.hlsl:2102
@fragment
fn PS_SkyAverage(i: VOut) -> @location(0) vec4<f32> {
    var sum = vec3<f32>(0.0);
    var wsum = 0.0;
    for (var y = 0; y < 10; y++) {
        for (var x = 0; x < 16; x++) {
            let suv = vec2<f32>((f32(x) + 0.5) / 16.0, (f32(y) + 0.5) / 10.0 * 0.75);
            let z = texp(s1, suv).w;
            if (z >= SKY_Z) {
                let rd = viewToWorldDir(normalize(viewPosition(suv, 1.0)));
                let w = exp(-max(rd.y, 0.0) * 6.0);
                var skyCol: vec3<f32>;
                if (u.Sky.x > 0.5) { skyCol = texp(s2, suv).rgb; } else { skyCol = toLinear(texp(s0, suv).rgb); }
                if (u.Sky.x > 0.5 && u.Sky.x < 1.5 && skyColourShifted()) {
                    let sun = u.SunWorld.xyz;
                    skyCol = max(skyCol + (clearSkyBase(rd, sun, sun.y, false) - clearSkyBase(rd, sun, u.SkyLook.x - 2.0, true)) * u.Sky.w, vec3<f32>(0.0));
                }
                // Last frame's clouds: the look hides the game's own, which TMVS averages here.
                if (realClouds()) { skyCol = overSky(skyCol, tex(s6, suv)); }
                sum += skyCol * w;
                wsum += w;
            }
        }
    }
    let fallback = u.SkyColor.rgb * 0.6;
    let avg = mix(fallback, sum / max(wsum, 1e-4), saturate(wsum / 2.0));
    let current = vec4<f32>(avg, saturate(wsum / 20.0));
    if (pc.Pass0.y > 0.5) { return current; }
    return mix(tex(s3, vec2<f32>(0.5, 0.5)), current, pc.Pass0.x);
}

// tmvs.hlsl:2183
fn cloudShape(p: vec3<f32>, heightFrac: f32) -> f32 {
    let wind = vec3<f32>(u.Proj2.z * 32.0, u.Proj2.z * 4.0, u.Proj2.z * 12.0) * (0.4 + u.Nature.z * 4.0);
    let n = textureSampleLevel(s7, smp_wrap, (p + wind) / 5600.0, 0.0);
    let shape = n.r * 0.75 + n.g * 0.25;
    let profile = smoothstep(0.0, 0.1, heightFrac) * smoothstep(1.0, 0.5, heightFrac);
    let coverage = u.Clouds.y;
    return saturate((shape * profile - (1.0 - coverage * 0.9)) / max(coverage * 0.3, 0.05));
}

// tmvs.hlsl:2195
fn cloudDensity(p: vec3<f32>, heightFrac: f32, d: f32) -> f32 {
    let wind = vec3<f32>(u.Proj2.z * 50.0, -u.Proj2.z * 9.0, u.Proj2.z * 19.0) * (0.4 + u.Nature.z * 4.0);
    let n = textureSampleLevel(s7, smp_wrap, (p + wind) / 620.0, 0.0);
    var detail = n.g * 0.5 + n.b * 0.3 + n.a * 0.2;
    detail = mix(1.0 - detail, detail, saturate(heightFrac * 4.0));
    let erode = detail * 0.6;
    return saturate((d - erode) / (1.0 - erode));
}

// tmvs.hlsl:2205
@fragment
fn PS_Clouds(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let vpos = vpos_of(i.pos);
    let rd = viewToWorldDir(normalize(viewPosition(uv, 1.0)));
    let base = u.Clouds.z;
    let thickness = u.Clouds.w;
    let camY = u.UpView.w;
    if (rd.y < 0.012 || camY > base) { return vec4<f32>(0.0, 0.0, 0.0, 1.0); }
    let t0 = (base - camY) / rd.y;
    let t1 = min((base + thickness - camY) / rd.y, t0 + thickness * 5.0);
    let steps = u.Quality.z;
    let dt = (t1 - t0) / steps;
    let jitter = fract(52.9829189 * fract(dot(vpos, vec2<f32>(0.06711056, 0.00583715))) + pc.Pass0.y * 0.618034);
    var t = t0 + dt * jitter;
    let cam = cameraWorld();

    let sunKnown = u.SunView.w > 0.5;
    let sun = select(vec3<f32>(0.0, 1.0, 0.0), u.SunWorld.xyz, sunKnown);
    let mu = dot(rd, sun);
    let day = select(0.2, u.SunWorld.w, sunKnown);
    var sunLight = u.SunColor.rgb / max(luma(u.SunColor.rgb), 0.1) * 2.2 * day;
    if (u.Light2.y < -0.5) { sunLight = mix(vec3<f32>(luma(u.SunColor.rgb)), u.SunColor.rgb, 0.35) / max(luma(u.SunColor.rgb), 0.1) * 0.8 * day; }
    let skyAvg = tex(s4, vec2<f32>(0.5, 0.5));
    let ambient = skyAvg.rgb * select(0.8, 0.55, u.Light2.y < -0.5) + u.SkyColor.rgb * 0.25 * day * day;
    let phaseFwd = henyeyGreenstein(mu, 0.65) * 4.0 * PI;
    let phaseBack = henyeyGreenstein(mu, -0.15) * 4.0 * PI;

    var transmittance = 1.0;
    var scattered = vec3<f32>(0.0);
    var depthSum = 0.0;
    var depthWeight = 0.0;
    for (var k = 0; k < i32(steps); k++) {
        let pos = cam + rd * t;
        let hf = (pos.y - base) / thickness;
        let shape = cloudShape(pos, hf);
        if (shape > 0.0) {
            let d = cloudDensity(pos, hf, shape);
            if (d > 0.003) {
                var od = 0.0;
                for (var j = 1; j <= 4; j++) {
                    let lp = pos + sun * (f32(j * j) * 45.0);
                    od += cloudShape(lp, (lp.y - base) / thickness) * f32(j * 2 - 1) * 45.0;
                }
                let direct = exp(-od * 0.016) * (phaseFwd * 0.7 + phaseBack * 0.3) +
                             exp(-od * 0.004) * 0.45 * mix(phaseFwd, 1.0, 0.6) +
                             exp(-od * 0.001) * 0.18;
                let powder = mix(1.0 - exp(-d * 12.0), 1.0, saturate(mu * 0.5 + 0.5));
                let skyLit = mix(0.2, 1.0, saturate(hf * 1.4)) * mix(1.0, 0.6, saturate(d));
                let light = sunLight * direct * powder + ambient * skyLit * 1.1;
                let stepT = exp(-0.05 * d * dt);
                let absorbed = transmittance * (1.0 - stepT);
                scattered += absorbed * light;
                depthSum += absorbed * t;
                depthWeight += absorbed;
                transmittance *= stepT;
                if (transmittance < 0.02) { break; }
            }
        }
        t += dt;
    }
    let fade = exp(-t0 / 22000.0) * smoothstep(0.012, 0.07, rd.y);
    let current = vec4<f32>(scattered * fade, mix(1.0, transmittance, fade));
    if (pc.Pass0.x >= 1.0) { return current; }

    let hit = select(t0, depthSum / depthWeight, depthWeight > 1e-3);
    var prevZ: f32;
    let prevUV = reproject(cam + rd * hit, &prevZ);
    if (prevZ <= 0.0 || any(prevUV < vec2<f32>(0.0)) || any(prevUV > vec2<f32>(1.0))) { return current; }
    let history = tex(s5, prevUV);
    return mix(history, current, pc.Pass0.x);
}

// tmvs.hlsl:2723
fn horizonGlow(y: f32) -> f32 {
    return 0.6 * exp(-abs(y) * 22.0);
}

// tmvs.hlsl:2727
fn nightHaze(d: vec3<f32>, daylight: f32, skyAvg: vec4<f32>) -> vec4<f32> {
    let falloff = max(u.Atmo.y * 0.012, 1e-4);
    let haze = (u.Atmo.x * 0.0009 + u.Snow.x * 0.005) * u.Sky3.w * exp(-u.UpView.w * falloff) / (max(d.y, 1e-4) * falloff);
    var fog = mix(u.SkyColor.rgb * 0.7 * (0.3 + 0.7 * daylight), skyAvg.rgb, skyAvg.a * 0.75);
    fog = mix(fog, luma(fog) * vec3<f32>(0.55, 0.72, 1.0), u.Sky.y * 0.55) * mix(1.0, 0.16, u.Sky.y);
    var e = vec4<f32>(1.0);
    if (abs(u.Sky.x - 2.0) < 0.5) { e = vec4<f32>((nightDusk(d) * saturate(u.Sky.y * 1.5) + 0.006) * u.Sky.w, 0.0); }
    else if (u.Sky.x > 0.5) { e = tex(s7e, skyEnvUV(normalize(vec3<f32>(d.x, 0.01, d.z) + 1e-5))); }
    fog = mix(e.rgb, fog, e.a);
    return vec4<f32>(fog, max(1.0 - exp(-haze), horizonGlow(d.y)) * u.Sky.y);
}

// tmvs.hlsl:2747
fn skyReflection(r: vec3<f32>, skyAvg: vec4<f32>, daylight: f32) -> vec3<f32> {
    let zenith = u.SkyColor.rgb * (0.2 + 0.8 * daylight) * 0.8;
    return mix(skyAvg.rgb, zenith, saturate(r.y * 1.5));
}
