// TMVS surface helpers: shelter, weather, water, reflection trace, glow guesses (tmvs.hlsl:2141-2177,
// 2295-2722, 2756-3239). Builds on common.wgsl; noise2 comes from the sky package.
// HLSL float2x2(a, b, c, d) is row-major and WGSL mat2x2(a, b, c, d) column-major: the arguments are kept and
// mul(M, v) is written v * M, mul(v, M) is M * v.

// tmvs.hlsl:2141
fn rainBlocked(w: vec3<f32>, d: vec3<f32>) -> f32 {
    var p = w;
    var under = false;
    for (var i = 1; i <= 7; i++) {
        let t = f32(i) / 7.0;
        let q = w + d * (40.0 * t * t);
        let m = (q.xz - u.HeightMap.xy) / u.HeightMap.z;
        if (any(m < vec2<f32>(0.0)) || any(m > vec2<f32>(1.0))) { return 0.0; }
        let top = tex(s0, m).r - 10000.0;
        let roof = tex(s2, m).r - 10000.0;
        under = roof > -9000.0 && q.y < roof;
        if (roof > -9000.0 && p.y < roof && q.y >= roof) { return 1.0; }
        if (!under && q.y < top - 0.3) { return 1.0; }
        p = q;
    }
    return select(0.0, 1.0, under);
}

// tmvs.hlsl:2159
@fragment
fn PS_Shelter(vin: VOut) -> @location(0) vec4<f32> {
    let cam = cameraWorld();
    let d = -normalize(pc.Pass1.xyz);
    var blocked = 0.0;
    for (var i = 0; i < 5; i++) {
        let o = select(vec2<f32>(select(select(0.0, -3.0, i == 2), 3.0, i == 1), select(select(0.0, -3.0, i == 4), 3.0, i == 3)),
                       vec2<f32>(0.0, 0.0), i == 0);
        blocked += rainBlocked(cam + vec3<f32>(o.x, 0.0, o.y), d);
    }
    let current = vec4<f32>(saturate((blocked - 1.0) / 3.0), 0.0, 0.0, 1.0);
    if (pc.Pass0.y > 0.5) { return current; }
    return mix(tex(s1, vec2<f32>(0.5, 0.5)), current, pc.Pass0.x);
}

// tmvs.hlsl:2295
fn grassMask(c: vec3<f32>, nWorld: vec3<f32>, emissive: f32) -> f32 {
    let greenness = (c.g - max(c.r, c.b)) / max(c.g, 1e-3);
    return smoothstep(0.22, 0.42, greenness) * smoothstep(0.55, 0.85, nWorld.y) * (1.0 - emissive) * step(c.g, 0.6);
}

// tmvs.hlsl:2300
fn puddleMask(world: vec3<f32>, flatness: f32, grass: f32) -> f32 {
    if (!WEATHER || u.Weather.z <= 0.0) { return 0.0; }
    let n = noise2(world.xz * 0.16) * 0.65 + noise2(world.xz * 0.55 + 13.0) * 0.35;
    let threshold = 0.8 - u.Weather.z * 0.32;
    return smoothstep(threshold, threshold + 0.18, n) * flatness * (1.0 - grass) * saturate(u.Weather.x * 2.0);
}

// tmvs.hlsl:2314
fn waterTolerance(level: f32) -> f32 {
    return clamp(0.15 + abs(cameraWorld().y - level) * 0.001, 0.15, 0.4);
}

// tmvs.hlsl:2326
fn depthStepHeight(uv: vec2<f32>, z: f32) -> f32 {
    return z * (0.0006 + z * 3e-7) * abs(viewToWorldDir(viewPosition(uv, 1.0)).y);
}

// tmvs.hlsl:2332
fn waterLevelMatch(world: vec3<f32>, level: ptr<function, f32>) -> f32 {
    *level = select(u.Water.y, u.Water.x, abs(world.y - u.Water.x) < abs(world.y - u.Water.y));
    let tol = waterTolerance(*level);
    return smoothstep(tol, tol * 0.6, abs(world.y - *level));
}

// tmvs.hlsl:2342
fn waterNear(dist: f32) -> f32 { return saturate((2500.0 - dist) / 1000.0); }

// tmvs.hlsl:2345
fn waterSurface(rd: vec3<f32>, level: f32, fallback: vec3<f32>) -> vec3<f32> {
    let cam = cameraWorld();
    let t = (level - cam.y) / select(-1e-4, rd.y, abs(rd.y) > 1e-4);
    return select(fallback, cam + rd * t, t > 0.0);
}

// tmvs.hlsl:2352
fn waterMask(c: vec3<f32>, nWorld: vec3<f32>, world: vec3<f32>, z: f32, emissive: f32) -> f32 {
    if (u.Weather.w <= 0.0 || u.Water.z == 0.0) { return 0.0; }
    let level = smoothstep(0.93, 0.99, nWorld.y) * (1.0 - emissive) * u.Weather.w * select(1.0, 1.0 - u.Mat.x, u.Water.z > 0.5);
    if (u.Water.z > 0.5) {
        var waterY: f32;
        return waterLevelMatch(world, &waterY) * saturate((600.0 - z) / 150.0) * level;
    }
    let blue = (c.b - max(c.r, c.g * 0.8)) / max(c.b, 1e-3);
    return smoothstep(0.15, 0.35, blue) * level;
}

// tmvs.hlsl:2372
fn rippleSlope(xz: vec2<f32>, t: f32) -> vec2<f32> {
    var g = vec2<f32>(0.0);
    for (var k = 0; k < 2; k++) {
        let q = xz * 2.3 + f32(k) * 3.71;
        let cell = floor(q);
        let f = fract(q) - 0.5;
        let h = hash12(cell + f32(k) * 17.0);
        let center = (vec2<f32>(h, hash12(cell + 5.3)) - 0.5) * 0.4;
        let phase = fract(t * 1.2 + h * 7.0);
        let d = f - center;
        let dl = length(d);
        let x = dl - phase * 0.5;
        let wave = cos(x * 45.0) * exp(-x * x * 300.0) * (1.0 - phase);
        g += d / max(dl, 1e-3) * wave;
    }
    return g * 0.3;
}

// tmvs.hlsl:2398 (s12w = s12 with the wrapping sampler; the HLSL divides the matrix by `tile`, done per element)
fn waveLayer(xz: vec2<f32>, cs: vec2<f32>, tile: f32, drift: vec2<f32>, fp: vec4<f32>) -> vec2<f32> {
    let turn = mat2x2<f32>(cs.x / tile, -cs.y / tile, cs.y / tile, cs.x / tile);
    let w = textureSampleGrad(s12, smp_wrap, xz * turn + drift, (fp.xy * fp.w) * turn, (vec2<f32>(-fp.y, fp.x) * fp.z) * turn);
    return mat2x2<f32>(cs.x, -cs.y, cs.y, cs.x) * ((w.rg * 2.0 - 1.0) * w.b);
}

// tmvs.hlsl:2410
fn waveSlope(xz0: vec2<f32>, t0: f32, rd: vec3<f32>, dist: f32) -> vec2<f32> {
    var t = t0;
    var xz = xz0;
    t *= select(1.0, u.Wave.w, u.Wave.w > 0.0);
    let px = dist * 2.0 * u.Wave.y / (abs(u.Proj.y) * u.Screen.y);
    let fp = vec4<f32>(normalize(rd.xz + vec2<f32>(1e-5, 0.0)), px, px / max(abs(rd.y), 0.02));
    xz *= u.Wave.y;
    let pace = select(1.0, u.Wave.w, u.Wave.w > 0.0);
    var g = waveLayer(xz, vec2<f32>(1.0, 0.0), 56.0, t * vec2<f32>(0.016, 0.006), fp) * 0.6;
    g += waveLayer(xz, vec2<f32>(0.391, 0.921), 21.0, t * vec2<f32>(-0.02, 0.028), fp) * (0.45 * pace * pace);
    return g * (0.35 * u.Wave.x);
}

// tmvs.hlsl:2425
fn grassBlades(ground: vec3<f32>, rd: vec3<f32>, t: f32) -> f32 {
    const H: f32 = 0.09;
    let cosView = max(-rd.y, 0.12);
    for (var k = 0; k < 6; k++) {
        let h = H * (1.0 - (f32(k) + 0.5) / 6.0);
        let p = ground - rd * (h / cosView);
        let q = p.xz / 0.04;
        let cell = floor(q);
        let f = fract(q);
        let r1 = hash12(cell);
        let r2 = hash12(cell + 7.31);
        let bladeH = H * (0.5 + 0.5 * r1);
        if (h < bladeH) {
            let k01 = h / bladeH;
            let sway = vec2<f32>(sin(t * 1.9 + cell.x * 0.37 + cell.y * 0.11), cos(t * 1.4 + cell.y * 0.29)) * (0.1 + 0.25 * u.Nature.z) * k01 * k01;
            let center = 0.5 + (vec2<f32>(r1, r2) - 0.5) * 0.5 + sway;
            let width = 0.3 * (1.0 - k01 * 0.85);
            if (length(f - center) < width) { return mix(0.62, 1.22, k01) * (0.9 + 0.2 * r2); }
        }
    }
    return 0.5;
}

// tmvs.hlsl:2447
fn grassDetail(c: vec3<f32>, world: vec3<f32>, rd: vec3<f32>, dist: f32, mask: f32) -> vec3<f32> {
    let n = noise2(world.xz * 0.045) * 0.6 + noise2(world.xz * 0.17 + 7.0) * 0.4;
    let detail = u.Nature.x;
    var g = c * mix(1.0 - 0.2 * detail, 1.0 + 0.18 * detail, n);
    g = mix(g, g * vec3<f32>(1.18, 1.06, 0.72), smoothstep(0.62, 0.85, n) * 0.5 * detail);
    if (u.Nature.y > 0.0) {
        let stripe = clamp(sin(world.x * PI / 8.0) * 1.6, -1.0, 1.0);
        let v = normalize(rd.xz + 1e-4);
        g *= 1.0 + (stripe * v.y * 0.15 + 0.02) * u.Nature.y;
    }
    if (u.Nature.x > 0.0) {
        let footprint = dist * 2.0 / (abs(u.Proj.y) * u.Screen.y);
        let tufts = noise2(world.xz * 2.2 + 3.3) * 0.6 + noise2(world.xz * 7.0 + 1.1) * 0.4;
        g *= mix(1.0, mix(0.62, 1.25, tufts), u.Nature.x * smoothstep(0.12, 0.04, footprint));
        let fade = smoothstep(0.085, 0.02, footprint);
        if (fade > 0.0) { g *= mix(1.0, grassBlades(world, rd, u.Proj2.z), fade * u.Nature.x); }
    }
    return mix(c, g, mask);
}

// tmvs.hlsl:2480
fn snowPile(xz: vec2<f32>) -> f32 {
    return noise2(xz * 0.06 + 3.0) * 0.5 + noise2(xz * 0.21 + 7.0) * 0.32 + noise2(xz * 0.8 + 1.0) * 0.18;
}

// tmvs.hlsl:2485
fn snowHeight(xz: vec2<f32>, near: f32) -> f32 {
    var h = snowPile(xz) * 0.8;
    h += sin(dot(xz, vec2<f32>(0.8, 0.6)) * 3.0 + noise2(xz * 0.5) * 6.0) * 0.008 * near;
    h += (noise2(xz * 2.5 + 5.0) - 0.5) * 0.03 * near;
    return h;
}

// tmvs.hlsl:2492
fn snowCover(c: vec3<f32>, world: vec3<f32>, nWorld: vec3<f32>, dist: f32, grass: f32, emissive: f32, water: f32,
             snow: ptr<function, vec3<f32>>) -> f32 {
    *snow = vec3<f32>(0.0);
    let cover = u.Snow.y;
    if (!WEATHER || cover <= 0.0) { return 0.0; }
    let up = smoothstep(0.35, 0.8, nWorld.y);
    let facing = saturate(-dot(nWorld.xz, u.Snow.zw) * 1.4) * (1.0 - up) * (1.0 - emissive) * smoothstep(-0.5, 0.0, nWorld.y);
    if (facing > 0.0) {
        let along = dot(world.xz, vec2<f32>(u.Snow.w, -u.Snow.z));
        let streak = noise2(vec2<f32>(along * 0.13, world.y * 0.4) + 3.7) * 0.5 + noise2(vec2<f32>(along * 0.5, world.y * 1.3)) * 0.3 +
                     noise2(vec2<f32>(along * 1.9, world.y * 2.9) + 7.0) * 0.2;
        let pk = max(c.r, max(c.g, c.b));
        let painted = smoothstep(0.3, 0.55, (pk - min(c.r, min(c.g, c.b))) / max(pk, 1e-3));
        let crust = smoothstep(0.45, 0.9, streak) * facing * cover * 0.3 * (1.0 - 0.6 * painted);
        if (up <= 0.0) {
            *snow = vec3<f32>(0.84, 0.88, 0.95) * mix(0.7, 1.0, saturate(luma(c) * 4.0));
            return crust;
        }
    }
    if (up <= 0.0) { return 0.0; }
    let peak = max(c.r, max(c.g, c.b));
    let sat = (peak - min(c.r, min(c.g, c.b))) / max(peak, 1e-3);
    let built = 1.0 - grass;
    let colourful = smoothstep(0.3, 0.55, sat) * built;
    let pile = mix(snowPile(world.xz), 0.5, smoothstep(80.0, 200.0, dist));
    let t = 0.85 - cover * 0.8 + 0.03 * built;
    let depth = saturate((pile - t) / 0.2);
    let mask = saturate(smoothstep(0.0, 0.45, depth) * mix(1.0, 0.6, colourful) * up * (1.0 - emissive) * (1.0 - water));
    if (mask <= 0.0) { return 0.0; }
    let near = 1.0 - smoothstep(12.0, 45.0, dist);
    let e = vec2<f32>(0.06, 0.0);
    let h0 = snowHeight(world.xz, near);
    let grad = vec2<f32>(snowHeight(world.xz + e.xy, near) - h0, snowHeight(world.xz + e.yx, near) - h0) / e.x;
    let light = select(vec2<f32>(0.6, 0.8), normalize(u.SunWorld.xz), u.SunView.w > 0.5 && length(u.SunWorld.xz) > 0.05);
    let relief = clamp(dot(grad, light) * mix(1.2, 3.0, near), -0.35, 0.3);
    let edge = mask * (1.0 - mask) * 4.0;
    var shade = 1.0 + relief - edge * 0.18;
    shade *= mix(0.72, 1.0, saturate(luma(c) * 4.0));
    *snow = vec3<f32>(0.86, 0.9, 0.96) * shade;
    return saturate(mask + edge * 0.15);
}

// tmvs.hlsl:2550
fn carBody(world: vec3<f32>) -> f32 {
    let z0 = tex(s1, vec2<f32>(0.5, 0.6)).w;
    let z1 = tex(s1, vec2<f32>(0.5, 0.65)).w;
    let z2 = tex(s1, vec2<f32>(0.5, 0.7)).w;
    let z = min(z0, min(z1, z2));
    var fwd = viewToWorldDir(vec3<f32>(0.0, 0.0, 1.0));
    if (z < 1.5 || z > 16.0 || abs(fwd.y) > 0.95) { return 0.0; }
    let tail = worldPosition(viewPosition(vec2<f32>(0.5, select(select(0.7, 0.65, z == z1), 0.6, z == z0)), z));
    fwd = normalize(vec3<f32>(fwd.x, 0.0, fwd.z));
    let side = vec3<f32>(fwd.z, 0.0, -fwd.x);
    let centre = tail + fwd * 0.9;
    let d = world - centre;
    let along = dot(d, fwd);
    let across = dot(d, side);
    let box = smoothstep(3.7, 3.4, abs(along)) * smoothstep(1.5, 1.25, abs(across));
    if (box <= 0.0 || d.y > 2.0) { return 0.0; }
    let none = -1e5;
    var road = none;
    var roadAtTail = none;
    for (var k = 0; k < 6; k++) {
        var q = select(centre + side * select(0.6, -0.6, k == 4) - fwd * 4.3,
                       centre + side * select(2.2, -2.2, k == 0 || k == 2) + fwd * select(1.8, -1.0, k < 2), k < 4);
        q.y = tail.y - 0.8;
        let v = worldToViewDir(q - cameraWorld());
        if (v.z < 0.3) { continue; }
        let quv = projectToUV(v);
        if (any(quv < vec2<f32>(0.0)) || any(quv > vec2<f32>(1.0))) { continue; }
        let snd = tex(s1, quv);
        if (snd.w >= SKY_Z) { continue; }
        let pw = worldPosition(viewPosition(quv, snd.w));
        let nw = viewToWorldDir(snd.xyz);
        let o = pw - centre;
        let onTheCar = abs(dot(o, side)) < 1.3 && abs(dot(o, fwd)) < 2.8;
        if (onTheCar || nw.y < 0.7 || pw.y > tail.y - 0.35 || pw.y < tail.y - 1.6) { continue; }
        road = max(road, pw.y - dot(nw.xz, world.xz - pw.xz) / nw.y);
        roadAtTail = max(roadAtTail, pw.y - dot(nw.xz, tail.xz - pw.xz) / nw.y);
    }
    if (road <= none || tail.y < roadAtTail + 0.25) { return 0.0; }
    return box * smoothstep(road + 0.15, road + 0.3, world.y);
}

// tmvs.hlsl:2603
fn smallObject(world: vec3<f32>, dist: f32) -> f32 {
    if (dist > 90.0) { return 0.0; }
    var lower = 0.0;
    for (var k = 0; k < 8; k++) {
        let s = sin(f32(k) * 0.7853982);
        let c = cos(f32(k) * 0.7853982);
        let q = world + vec3<f32>(c * 3.0, -0.8, s * 3.0);
        let v = worldToViewDir(q - cameraWorld());
        if (v.z < 0.3) { continue; }
        let quv = projectToUV(v);
        if (any(quv < vec2<f32>(0.0)) || any(quv > vec2<f32>(1.0))) { continue; }
        let snd = tex(s1, quv);
        if (snd.w >= SKY_Z) { return 0.0; }
        let pw = worldPosition(viewPosition(quv, snd.w));
        if (length(pw.xz - q.xz) > 1.2) { continue; }
        let dy = world.y - pw.y;
        if (dy < 0.3 || dy > 1.8) { return 0.0; }
        lower += 1.0;
    }
    return select(0.0, 1.0, lower >= 4.0);
}

// tmvs.hlsl:2628
fn onCar(world: vec3<f32>) -> f32 {
    let z0 = tex(s1, vec2<f32>(0.5, 0.6)).w;
    let z1 = tex(s1, vec2<f32>(0.5, 0.65)).w;
    let z2 = tex(s1, vec2<f32>(0.5, 0.7)).w;
    let z = min(z0, min(z1, z2));
    var fwd = viewToWorldDir(vec3<f32>(0.0, 0.0, 1.0));
    if (z < 1.5 || z > 16.0 || abs(fwd.y) > 0.45) { return 0.0; }
    let tail = worldPosition(viewPosition(vec2<f32>(0.5, select(select(0.7, 0.65, z == z1), 0.6, z == z0)), z));
    fwd = normalize(vec3<f32>(fwd.x, 0.0, fwd.z));
    let d = world - (tail + fwd * 1.6);
    let along = abs(dot(d, fwd));
    let across = abs(dot(d, vec3<f32>(fwd.z, 0.0, -fwd.x)));
    return smoothstep(2.7, 2.3, along) * smoothstep(1.4, 1.1, across) * smoothstep(-0.72, -0.6, d.y) * smoothstep(-2.0, -1.6, -d.y);
}

// tmvs.hlsl:2643
fn snowHaze(sky: vec3<f32>) -> vec3<f32> {
    return luma(sky) * vec3<f32>(0.95, 0.97, 1.0) * 1.25 + 0.02;
}

// tmvs.hlsl:2649
fn snowSparkle(world: vec3<f32>, rd: vec3<f32>, dist: f32, lit: f32) -> vec3<f32> {
    if (lit <= 0.0 || dist > 30.0) { return vec3<f32>(0.0); }
    let cell = floor(world.xz * 30.0);
    let h = hash12(cell + floor(rd.xz * 40.0) * 0.37);
    return u.SunColor.rgb * step(0.996, h) * lit * 3.0 * (1.0 - dist / 30.0);
}

// tmvs.hlsl:2658
fn snowVeil(rd: vec3<f32>, sceneDist: f32) -> f32 {
    let az = atan2(rd.x, rd.z);
    let horiz = max(sqrt(saturate(1.0 - rd.y * rd.y)), 0.05);
    let elevation = rd.y / horiz;
    let mppScale = 2.0 / (abs(u.Proj.y) * u.Screen.y);
    let t = u.Proj2.z;
    var acc = 0.0;
    for (var l = 0; l < 3; l++) {
        let d = select(select(30.0, 19.0, l == 1), 12.0, l == 0);
        if (sceneDist > d) {
            var q = vec2<f32>(az * d, elevation * d);
            q.x += t * u.Nature.z * (2.0 + f32(l)) + sin(q.y * 0.7 + t * 0.9 + f32(l)) * 0.3;
            q.y += t * (1.1 + f32(l) * 0.15);
            let cellSize = vec2<f32>(0.55, 0.55);
            let cell = floor(q / cellSize);
            let f = fract(q / cellSize) - 0.5;
            let h = hash12(cell + f32(l) * 17.0);
            if (h < saturate(u.Snow.x * 0.5) * 0.9) {
                let centre = vec2<f32>(fract(h * 91.7), fract(h * 47.3)) * 0.6 - 0.3;
                let size = max(0.012, d * mppScale * 0.8) / cellSize.x;
                let r = length(f - centre) / size;
                acc += saturate(1.2 - r) * (0.75 - f32(l) * 0.18);
            }
        }
    }
    return saturate(acc);
}

// tmvs.hlsl:2688
fn rainStreaks(rd: vec3<f32>, sceneDist: f32) -> f32 {
    let az = atan2(rd.x, rd.z);
    let horiz = max(sqrt(saturate(1.0 - rd.y * rd.y)), 0.05);
    let elevation = rd.y / horiz;
    let mppScale = 2.0 / (abs(u.Proj.y) * u.Screen.y);
    var acc = 0.0;
    for (var l = 0; l < 3; l++) {
        let d = select(select(32.0, 20.0, l == 1), 13.0, l == 0);
        if (sceneDist > d) {
            var q = vec2<f32>(az * d, elevation * d);
            q.x += q.y * 0.12 * u.Nature.z;
            q.y += u.Proj2.z * (7.5 + f32(l) * 0.6);
            let cellSize = vec2<f32>(0.16, 1.25);
            let cell = floor(q / cellSize);
            let f = fract(q / cellSize);
            let h = hash12(cell + f32(l) * 31.0);
            if (h < u.Weather.y * 0.85) {
                let h2 = fract(h * 97.31);
                let h3 = fract(h * 57.17);
                let h4 = fract(h * 23.93);
                let width = max(0.0012, d * mppScale * 0.75);
                let dx = abs(f.x - (0.2 + 0.6 * h2)) * cellSize.x;
                let len = 0.3 + 0.4 * h3;
                let y0 = h4 * (1.0 - len);
                let inY = smoothstep(y0, y0 + 0.08, f.y) * smoothstep(y0 + len, y0 + len - 0.12, f.y);
                acc += saturate(1.0 - dx / width) * (0.0012 / width) * inY * (0.8 - f32(l) * 0.2);
            }
        }
    }
    return acc;
}

// tmvs.hlsl:2756
fn reflectsWater(quv: vec2<f32>, sceneZ: f32) -> bool {
    var level: f32;
    return tex(s13, quv).b > 0.5 || waterLevelMatch(worldPosition(viewPosition(quv, sceneZ)), &level) > 0.1;
}

// tmvs.hlsl:2768
fn traceWaterFar(p: vec3<f32>, r: vec3<f32>, noise: f32, steps: f32) -> vec4<f32> {
    var tMax = 1500.0 * u.Water.w;
    if (r.z < 0.0) { tMax = min(tMax, (p.z - 0.3) / -r.z); }
    let e = p + r * tMax;
    let uv0 = projectToUV(p);
    var dir = projectToUV(e) - uv0;
    let k0 = 1.0 / p.z;
    var k1 = 1.0 / e.z;
    let room = select(vec2<f32>(1e6), (step(vec2<f32>(0.0), dir) - uv0) / dir, abs(dir) > vec2<f32>(1e-6));
    let sEnd = saturate(min(room.x, room.y));
    dir *= sEnd;
    k1 = mix(k0, k1, sEnd);
    var sPrev = 0.0;
    var zPrev = p.z;
    for (var i = 1; i <= i32(steps); i++) {
        let x = (f32(i - 1) + noise) / steps;
        let s = x * (0.5 + 0.5 * x);
        var quv = uv0 + dir * s;
        var rayZ = 1.0 / mix(k0, k1, s);
        let sceneZ = tex(s1, quv).w;
        var delta = rayZ - sceneZ;
        if (delta > 0.0 && reflectsWater(quv, sceneZ)) { delta = -1.0; }
        var t = length(viewPosition(quv, rayZ) - p);
        if (delta > 0.0 && delta < 0.4 + t * 0.1 + abs(rayZ - zPrev)) {
            var a = sPrev;
            var b = s;
            for (var k = 0; k < 6; k++) {
                let m = (a + b) * 0.5;
                if (1.0 / mix(k0, k1, m) - tex(s1, uv0 + dir * m).w > 0.0) { b = m; } else { a = m; }
            }
            quv = uv0 + dir * b;
            rayZ = 1.0 / mix(k0, k1, b);
            t = length(viewPosition(quv, rayZ) - p);
            let hitNd = tex(s1, quv);
            if (dot(hitNd.xyz, r) > 0.0 || rayZ - hitNd.w > 0.1 + t * 0.03) {
                sPrev = s;
                zPrev = rayZ;
                continue;
            }
            let edge = min(min(quv.x, 1.0 - quv.x), min(quv.y, 1.0 - quv.y));
            let confidence = saturate(edge * 8.0) * saturate((1.0 - t / tMax) * 3.0);
            var hit = toLinear(tex(s0, quv).rgb);
            let peak = max(hit.r, max(hit.g, hit.b));
            hit *= 1.0 + u.Rays.w * 0.5 * smoothstep(0.75, 1.0, peak) * u.Engine.z;
            return vec4<f32>(hit, confidence);
        }
        sPrev = s;
        zPrev = rayZ;
    }
    return vec4<f32>(0.0);
}

// tmvs.hlsl:2838 (s0 scene colour sRGB, s1 full normal/depth, s2 half normal/depth, s13 materials;
// pc.Pass0.x = WaterFarReflections)
@fragment
fn PS_Reflect(vin: VOut) -> @location(0) vec4<f32> {
    let uv = vin.uv;
    let vpos = vpos_of(vin.pos);
    let nd = tex(s2, uv);
    if (nd.w >= SKY_Z) { return vec4<f32>(0.0); }
    let nWorld = viewToWorldDir(nd.xyz);
    let glossy = (u.Weather.x > 0.0 || u.Nature.w > 0.0) && nWorld.y > 0.5;
    let matWater = u.Water.z > 0.5 && tex(s13, uv).b > 0.5;
    let water = u.Weather.w > 0.0 && u.Water.z != 0.0 && (nWorld.y > 0.9 || matWater);
    if (!glossy && !water) { return vec4<f32>(0.0); }

    var p = viewPosition(uv, nd.w);
    var n = nd.xyz;
    var onWater = false;
    if (water && u.Water.z > 0.5) {
        var waterY: f32;
        let world = worldPosition(p);
        // `match` is a reserved word in WGSL; waterY is set by the first call before the second operand reads it.
        let levelMatch = waterLevelMatch(world, &waterY);
        let match_ = max(levelMatch, select(0.0, 1.0, matWater && (abs(world.y - waterY) < 1.0 + depthStepHeight(uv, nd.w) * 2.0 || nd.w > 600.0)));
        onWater = match_ > 0.5 || (u.Water2.x > 0.5 && abs(world.y - waterY) < waterTolerance(waterY) * 0.8 + nd.w / (abs(u.Proj.y) * u.Screen.y) * 1.5 + depthStepHeight(uv, nd.w));
        if (onWater) {
            let rdView = normalize(viewPosition(uv, 1.0));
            p = worldToViewDir(waterSurface(viewToWorldDir(rdView), waterY, world) - cameraWorld());
            n = u.UpView.xyz;
        }
    }
    let r = reflect(normalize(p), n);
    let maxDist = min(120.0 * u.Water.w, p.z * 1.5 + 25.0);
    let photo = u.Water.w > 1.5;
    let noise = select(ign(vpos), fract(52.9829189 * fract(dot(vpos, vec2<f32>(0.06711056, 0.00583715)))), onWater) * select(0.5, 0.25, photo);
    var tPrev = 0.05;
    let steps = select(32.0, 48.0, u.Nature.w > 1.0) * select(1.0, 2.0, photo);
    if (onWater && u.Water2.x > 0.5 && pc.Pass0.x > 0.5) {
        let far = traceWaterFar(p, r, noise, steps);
        return vec4<f32>(far.rgb, far.a * saturate(1.0 + r.z / 0.3));
    }
    for (var i = 1; i <= i32(steps); i++) {
        var t = (f32(i - 1) + noise) / steps;
        t = t * t * maxDist + 0.1;
        let q = p + r * t;
        if (q.z < 0.25) { break; }
        var quv = projectToUV(q);
        if (any(quv < vec2<f32>(0.0)) || any(quv > vec2<f32>(1.0))) { break; }
        let sceneZ = tex(s1, quv).w;
        var delta = q.z - sceneZ;
        if (onWater && delta > 0.0 && reflectsWater(quv, sceneZ)) { delta = -1.0; }
        if (delta > 0.0 && delta < 0.4 + t * 0.1) {
            var a = tPrev;
            var b = t;
            for (var k = 0; k < 6; k++) {
                let m = (a + b) * 0.5;
                let qm = p + r * m;
                if (qm.z - tex(s1, projectToUV(qm)).w > 0.0) { b = m; } else { a = m; }
            }
            quv = projectToUV(p + r * b);
            if (onWater && u.Water2.x > 0.5) {
                let hitNd = tex(s1, quv);
                if (dot(hitNd.xyz, r) > 0.0 || (p + r * b).z - hitNd.w > 0.1 + b * 0.03) {
                    tPrev = t;
                    continue;
                }
            }
            let edge = min(min(quv.x, 1.0 - quv.x), min(quv.y, 1.0 - quv.y));
            let confidence = saturate(edge * 4.0) * saturate((1.0 - t / maxDist) * 3.0);
            var hit = toLinear(tex(s0, quv).rgb);
            let peak = max(hit.r, max(hit.g, hit.b));
            hit *= 1.0 + u.Rays.w * 0.5 * smoothstep(0.75, 1.0, peak) * u.Engine.z;
            return vec4<f32>(hit, confidence);
        }
        tPrev = t;
    }
    return vec4<f32>(0.0);
}

// tmvs.hlsl:2948 (s0 = PS_Reflect, pc.Pass0.zw = its texel)
@fragment
fn PS_ReflectFilter(vin: VOut) -> @location(0) vec4<f32> {
    let uv = vin.uv;
    var sum = vec4<f32>(0.0);
    for (var j = -1; j <= 1; j++) {
        for (var i = -1; i <= 1; i++) {
            let s = tex(s0, uv + vec2<f32>(f32(i), f32(j)) * pc.Pass0.zw);
            let k = (2.0 - f32(abs(i))) * (2.0 - f32(abs(j)));
            sum += vec4<f32>(s.rgb * s.a, s.a) * k;
        }
    }
    return vec4<f32>(sum.rgb / max(sum.a, 1e-4), sum.a / 16.0);
}

// tmvs.hlsl:2966 (`match` renamed: reserved in WGSL)
fn upsampleOcclusion(uv: vec2<f32>, z: f32, n: vec3<f32>) -> vec3<f32> {
    let halfTexel = u.Screen.zw * 2.0;
    let base = (floor(uv / halfTexel - 0.5) + 0.5) * halfTexel;
    var sum = vec3<f32>(0.0);
    var wsum = 0.0;
    var match_ = 0.0;
    var nearest = 1e9;
    for (var j = 0; j < 2; j++) {
        for (var i = 0; i < 2; i++) {
            let suv = base + vec2<f32>(f32(i), f32(j)) * halfTexel;
            let nd = tex(s3, suv);
            let f = 1.0 - abs(uv - suv) / halfTexel;
            let m = exp(-abs(nd.w - z) / (0.03 * z + 0.05)) *
                    (select(pow(saturate(dot(nd.xyz, n)), 8.0), smoothstep(0.5, 0.85, dot(nd.xyz, n)), u.ShadowFilter.x > 0.5) + 0.002);
            let w = max(f.x * f.y, 0.001) * m;
            match_ = max(match_, m);
            nearest = min(nearest, nd.w);
            sum += tex(s2, suv).rgb * w;
            wsum += w;
        }
    }
    let inFront = step(z, nearest * 0.97 - 0.05);
    return mix(vec3<f32>(1.0), sum / max(wsum, 1e-6), max(smoothstep(0.05, 0.3, match_), 1.0 - inFront));
}

// tmvs.hlsl:3007 (local `u` renamed `uc`: it would shadow the register block)
fn rainOnSurfaces(c0: vec3<f32>, world: vec3<f32>, nWorld: vec3<f32>, dist: f32, skyLight: vec3<f32>, puddle: f32) -> vec3<f32> {
    var c = c0;
    let rain = saturate(u.Weather.y) * saturate(u.Weather.x * 1.5);
    if (!WEATHER || rain <= 0.0 || dist > 40.0) { return c; }
    let t = u.Proj2.z;
    let fade = 1.0 - smoothstep(20.0, 40.0, dist);
    let steep = 1.0 - smoothstep(0.35, 0.7, abs(nWorld.y));
    if (steep > 0.0) {
        let tangent = normalize(cross(vec3<f32>(0.0, 1.0, 0.0), nWorld) + 1e-5);
        let uc = dot(world, tangent) * 6.0;
        let col = floor(uc);
        let h = hash12(vec2<f32>(col, 3.7));
        let x = fract(uc) - 0.5 - (h - 0.5) * 0.4 + sin(world.y * 7.0 + h * 6.0) * 0.08;
        let seg = fract(world.y * 1.5 + t * (0.8 + h) + h * 10.0);
        let stream = smoothstep(0.09, 0.0, abs(x)) * smoothstep(0.0, 0.1, seg) * smoothstep(0.75, 0.3, seg) * step(0.55, h);
        c = mix(c, c * 0.6 + skyLight * 0.35, stream * steep * fade * rain);
    }
    let up = smoothstep(0.5, 0.8, nWorld.y) * (1.0 - puddle);
    if (up > 0.0) {
        let q = world.xz * 5.0;
        let cell = floor(q);
        let h = hash12(cell);
        let cycle = t * 2.5 * (0.5 + h) + h * 13.0;
        let phase = fract(cycle);
        let hit = step(1.0 - rain * 0.6, hash12(cell + floor(cycle) * 1.37));
        let centre = vec2<f32>(hash12(cell + 1.3), hash12(cell + 2.9)) * 0.6 + 0.2;
        let d = length(fract(q) - centre);
        let ring = smoothstep(0.045, 0.0, abs(d - phase * 0.3)) * (1.0 - phase) * (1.0 - phase) * hit;
        c += skyLight * ring * up * fade * 0.35;
    }
    return c;
}

// tmvs.hlsl:3041
fn upsampleSpill(uv: vec2<f32>, z: f32) -> vec3<f32> {
    let t = u.Screen.zw * 4.0;
    var sum = vec3<f32>(0.0);
    var wsum = 0.0;
    for (var k = 0; k < 4; k++) {
        let o = vec2<f32>(select(-0.5, 0.5, k == 1 || k == 3), select(-0.5, 0.5, k >= 2)) * t;
        let s = tex(s9, uv + o);
        let w = exp(-abs(s.a - z) / (0.06 * z + 0.15));
        sum += s.rgb * w;
        wsum += w;
    }
    return sum / max(wsum, 0.5);
}

// tmvs.hlsl:3055 (`match` renamed: reserved in WGSL)
fn upsampleGI(uv: vec2<f32>, z: f32, n: vec3<f32>) -> vec3<f32> {
    let halfTexel = u.Screen.zw * 4.0;
    let base = (floor(uv / halfTexel - 0.5) + 0.5) * halfTexel;
    var sum = vec3<f32>(0.0);
    var wsum = 0.0;
    var match_ = 0.0;
    var nearest = 1e9;
    for (var j = 0; j < 2; j++) {
        for (var i = 0; i < 2; i++) {
            let suv = base + vec2<f32>(f32(i), f32(j)) * halfTexel;
            let nd = tex(s3, suv);
            let f = 1.0 - abs(uv - suv) / halfTexel;
            let m = exp(-abs(nd.w - z) / (0.03 * z + 0.05)) * (pow(saturate(dot(nd.xyz, n)), 8.0) + 0.002);
            let w = max(f.x * f.y, 0.001) * m;
            match_ = max(match_, m);
            nearest = min(nearest, nd.w);
            sum += tex(s11, suv).rgb * w;
            wsum += w;
        }
    }
    return sum / max(wsum, 1e-6) * max(smoothstep(0.05, 0.3, match_), 1.0 - step(z, nearest * 0.97 - 0.05));
}

// tmvs.hlsl:3079
fn emissiveAmount(uv: vec2<f32>, c: vec3<f32>, nWorld: vec3<f32>, rd: vec3<f32>, dist: f32, z: f32) -> f32 {
    let low = mix(0.5, 0.28, saturate((dist - 20.0) / 150.0));
    var peak = max(c.r, max(c.g, c.b));
    if (peak <= low) { return 0.0; }
    let sat = (peak - min(c.r, min(c.g, c.b))) / max(peak, 1e-3);
    var along = 0.0;
    for (var e = 0; e < 4; e++) {
        let eo = select(select(select(vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0), e == 2), vec2<f32>(0.0, 1.0), e == 1), vec2<f32>(1.0, 0.0), e == 0) * u.Screen.zw;
        let ea = toLinear(tex(s0, uv + eo).rgb);
        let eb = toLinear(tex(s0, uv - eo).rgb);
        along = max(along, min(max(ea.r, max(ea.g, ea.b)), max(eb.r, max(eb.g, eb.b))));
    }
    peak = min(peak, along);
    var surround = 0.0;
    let r = vec2<f32>(0.012 * u.Screen.y * u.Screen.z, 0.012);
    for (var k = 0; k < 8; k++) {
        let a = f32(k) * (PI / 4.0) + 0.39;
        let suv = uv + vec2<f32>(cos(a), sin(a)) * r;
        let sc = toLinear(tex(s0, suv).rgb);
        let front = select(0.0, 1.0, tex(s3, suv).w < z * 0.85);
        surround += mix(max(sc.r, max(sc.g, sc.b)), peak, front);
    }
    surround /= 8.0;
    var contrast = saturate((peak - surround) * 3.0) * pow(smoothstep(0.75, 1.0, peak), 2.0);
    if (u.Neon.z > 0.5 && u.Light2.y > -0.5) { contrast *= 0.5 * smoothstep(0.35, 0.7, sat); }
    let neon = select(smoothstep(0.5, 0.8, sat) * smoothstep(low, low + 0.35, peak), 0.0, u.Neon.z > 0.5);
    let amount = max(contrast, neon * 0.75);
    let white = 1.0 - smoothstep(0.3, 0.6, sat);
    let mirror = select(0.0, smoothstep(0.75, 0.95, dot(reflect(rd, nWorld), u.SunWorld.xyz)), u.Light2.y > 0.5);
    var glare = max(smoothstep(0.7, 0.9, nWorld.y) * white, mirror * (1.0 - smoothstep(0.6, 0.9, sat)));
    if (u.Light2.y < -0.5) { glare = 0.0; }
    return amount * (1.0 - glare);
}

// tmvs.hlsl:3137
fn removeGameSun(c: vec3<f32>, nWorld: vec3<f32>, rd: vec3<f32>, sat: f32, night: f32, around: f32) -> f32 {
    if (night <= 0.0 || u.Light2.y < 0.5) { return 1.0; }
    let sun = u.SunWorld.xyz;
    let above = saturate(sun.y * 6.0 + 0.4);
    let direct = saturate(dot(nWorld, sun)) * above;
    let k = 1.0 / (1.0 + direct * 1.1 * night);
    let mirror = pow(saturate(dot(reflect(rd, nWorld), sun)), 4.0) * above;
    let glare = mirror * (1.0 - smoothstep(0.45, 0.8, sat)) * smoothstep(0.15, 0.5, luma(c));
    let l = luma(c) * k;
    let cap = mix(1.0, min(1.0, 0.11 / max(l, 1e-3)), saturate(glare * 2.0) * night);
    let lf = select(l, around * k, u.Neon.z > 0.5) * cap;
    let flatten = 1.0 / (1.0 + 2.5 * night * lf);
    return k * cap * flatten;
}

// tmvs.hlsl:3168
fn neonStrip(c: vec3<f32>, dist: f32, mat: vec4<f32>) -> f32 {
    let peak = max(c.r, max(c.g, c.b));
    let cl = min(c, vec3<f32>(1.0));
    let pl = min(peak, 1.0);
    let sat = (pl - min(cl.r, min(cl.g, cl.b))) / max(pl, 1e-3);
    let blue = (cl.b - max(cl.r, cl.g)) / max(pl, 1e-3);
    let low = mix(0.6, 0.35, saturate((dist - 20.0) / 150.0));
    return smoothstep(0.7, 0.9, sat) * smoothstep(0.25, 0.45, blue) * smoothstep(low, low + 0.4, peak) * select(0.0, 1.0, mat.g < 0.1);
}

// tmvs.hlsl:3185
fn neonBand(c: vec3<f32>, dist: f32, mat: vec4<f32>) -> f32 {
    let peak = max(c.r, max(c.g, c.b));
    let cl = min(c, vec3<f32>(1.0));
    let pl = min(peak, 1.0);
    let blue = (cl.b - max(cl.r, cl.g)) / max(pl, 1e-3);
    let low = mix(0.6, 0.35, saturate((dist - 20.0) / 150.0));
    return smoothstep(0.25, 0.45, blue) * smoothstep(low, low + 0.4, peak) * select(0.0, 1.0, mat.g < 0.1);
}

// tmvs.hlsl:3200
fn neonStripAt(uv: vec2<f32>, c: vec3<f32>, dist: f32, mat: vec4<f32>) -> f32 {
    if (u.Neon.z > 0.5 && u.Neon.x < 0.5) { return 0.0; }
    return neonStrip(c, dist, mat);
}

// tmvs.hlsl:3215
fn lampLight(uv: vec2<f32>, dist: f32) -> f32 {
    let g = tex(s15, uv);
    let known = g.w > 0.0 && abs(g.w - dist) < 0.01 * dist + 0.03;
    return select(0.0, smoothstep(1.0, 1.6, max(g.r, max(g.g, g.b))), known);
}

// tmvs.hlsl:3236
fn lampCore(added: vec3<f32>) -> f32 {
    return smoothstep(0.35, 1.0, max(added.r, max(added.g, added.b)));
}
