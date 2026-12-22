// TMVS screen-space and particle passes: cinematic (motion blur), lens weather, water level probe, TAA, rain/snow/
// spray/water-splash particles (pixel and vertex shaders), clear water, under water. Literal port of tmvs.hlsl and
// pipeline.cpp kRainVS; needs common.wgsl, plus noise2/water* helpers (light/surface packages) and waveSlope.

// ---------------------------------------------------------------------------------------------------------------
// Cinematic

// tmvs.hlsl:4357
fn dofComposite(uv: vec2<f32>) -> vec3<f32> {
    let sharp = tex(s0, uv).rgb;
    if (u.Cine.y <= 0.0) { return sharp; }
    let blur = tex(s1, uv);
    return mix(sharp, blur.rgb, smoothstep(0.05, 0.35, blur.a));
}

// tmvs.hlsl:4366
@fragment
fn PS_Cinematic(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let vpos = vpos_of(i.pos);
    let c = dofComposite(uv);
    if (u.Cine.x <= 0.0 || u.Temporal.y < 0.5) { return vec4<f32>(c, 1.0); }
    let z = tex(s2, uv).w;
    var prevZ: f32;
    let prevUV = reproject(worldPosition(viewPosition(uv, min(z, 20000.0))), &prevZ);
    var vel = (uv - prevUV) * u.Cine.x * smoothstep(5.0, 14.0, z);
    let len = length(vel);
    if (len > 0.025) { vel *= 0.025 / len; }
    if (len * u.Screen.x < 0.75) { return vec4<f32>(c, 1.0); }
    let jitter = ign(vpos) - 0.5;
    var sum = c;
    var wsum = 1.0;
    for (var k = 0; k < 10; k++) {
        let suv = saturate(uv + vel * ((f32(k) + 0.5 + jitter) / 10.0 - 0.5));
        let sz = tex(s2, suv).w;
        let w = select(1.0, 0.0, sz < z * 0.8 && sz < 14.0);
        sum += dofComposite(suv) * w;
        wsum += w;
    }
    return vec4<f32>(sum / wsum, 1.0);
}

// tmvs.hlsl:4270 (s0 full normal/depth, lin_z = the previous focus; pc.Pass0 = blend, reset, clicked uv or negative;
// pc.Pass1 = the car, w 1: DofAutofocus Car)
@fragment
fn PS_Focus(i_: VOut) -> @location(0) vec4<f32> {
    var focus = u.Cine.z;
    if (focus <= 0.0) {
        var inv = 0.0;
        let clicked = pc.Pass0.z >= 0.0;
        let at = select(vec2<f32>(0.5, 0.56), pc.Pass0.zw, clicked);
        let spread = select(0.05, 0.006, clicked);
        for (var j = -1; j <= 1; j++) {
            for (var i = -1; i <= 1; i++) {
                let z = tex(s0, at + vec2<f32>(f32(i), f32(j)) * spread).w;
                inv += 1.0 / min(z, 3000.0);
            }
        }
        focus = 9.0 / inv;
        if (pc.Pass1.w > 0.5) {
            let car = worldToViewDir(pc.Pass1.xyz + vec3<f32>(0.0, 0.3, 0.0) - cameraWorld());
            let carAt = projectToUV(car);
            if (car.z > 0.5 && all(abs(carAt - 0.5) < vec2<f32>(0.47))) {
                let step_ = vec2<f32>(u.Proj.x, u.Proj.y) * 0.25 / car.z;
                let tolerance = max(2.5, 0.1 * car.z);
                var carInv = 0.0;
                var count = 0.0;
                for (var cj = -2; cj <= 2; cj++) {
                    for (var ci = -2; ci <= 2; ci++) {
                        let z = tex(s0, carAt + vec2<f32>(f32(ci), f32(cj)) * step_).w;
                        if (abs(z - car.z) < tolerance) {
                            carInv += 1.0 / z;
                            count += 1.0;
                        }
                    }
                }
                focus = car.z;
                if (count > 0.0) { focus = count / carInv; }
            }
        }
    }
    var previous = textureLoad(lin_z, vec2<i32>(0), 0).r;
    if (pc.Pass0.y > 0.5 || !(previous > 0.0 && previous < 1e5)) { previous = focus; }
    return vec4<f32>(mix(previous, focus, pc.Pass0.x), 0.0, 0.0, 1.0);
}

@fragment
fn PS_CopyFocus(i: VOut) -> @location(0) vec4<f32> {
    return textureLoad(lin_z, vec2<i32>(0), 0);
}

// ---------------------------------------------------------------------------------------------------------------
// Tone curve (used by the particles' light)

// tmvs.hlsl:4701
fn shoulderCurve(x: vec3<f32>, top: f32) -> vec3<f32> {
    let knee = select(0.5, clamp(u.Mat.w, 0.2, 0.95), u.Mat.w > 0.0);
    let over = max(x - knee, vec3<f32>(0.0));
    let width = select(1.7, 3.0, u.Clean.y > 0.5);
    let shoulder = knee + (top - knee) * (1.0 - exp(-over / ((top - knee) * width)));
    return select(shoulder, x, x < vec3<f32>(knee));
}
// tmvs.hlsl:4712
fn tonemap(x: vec3<f32>, top: f32) -> vec3<f32> {
    let peak = max(x.r, max(x.g, x.b));
    let hue = x * (shoulderCurve(vec3<f32>(peak), top).x / max(peak, 1e-5));
    return mix(shoulderCurve(x, top), hue, 0.5);
}
// tmvs.hlsl:4719 (HLSL overload tonemap(x); WGSL has no overloading)
fn tonemap1(x: vec3<f32>) -> vec3<f32> { return tonemap(x, 1.0); }

// ---------------------------------------------------------------------------------------------------------------
// Lens weather (drops and flakes on the lens)

// tmvs.hlsl:5037
fn sheltered() -> f32 { return tex(s1, vec2<f32>(0.5, 0.5)).r; }

// tmvs.hlsl:5044
fn lensDrops(uv0: vec2<f32>) -> vec3<f32> {
    var uv = uv0;
    uv.x += u.LensEye.x;
    var r = vec3<f32>(0.0, 0.0, 1.0);
    var amount = u.Volume.w;
    if (amount <= 0.0) { return r; }
    amount *= 1.0 - sheltered();
    let aspect = u.Screen.x * u.Screen.w;
    let p = vec2<f32>(uv.x * aspect, uv.y);
    let t = u.Proj2.z;

    {
        let scale = 26.0;
        let q = p * scale;
        let cell = floor(q);
        let h = hash12(cell + 91.7);
        let cycle = t * (0.03 + 0.04 * h) + h * 11.0;
        let life = fract(cycle);
        if (hash12(cell + floor(cycle) * 7.7) < amount * 0.32) {
            let centre = (vec2<f32>(hash12(cell + 1.7), hash12(cell + 4.3)) - 0.5) * 0.5;
            let d = fract(q) - 0.5 - centre;
            let ang = atan2(d.y, d.x);
            let radius = mix(0.12, 0.3, hash12(cell + 8.1)) * smoothstep(0.0, 0.03, life) * (1.0 - smoothstep(0.6, 1.0, life));
            let k = length(d) / max(radius, 1e-4) * (1.0 + 0.12 * sin(ang * 3.0 + h * 20.0));
            if (k < 1.0) {
                let bulge = sqrt(1.0 - k * k);
                let rxy = -d / scale * vec2<f32>(1.0 / aspect, 1.0) * 1.4 * bulge;
                r = vec3<f32>(rxy, 1.0 + 0.06 * bulge - 0.12 * smoothstep(0.85, 1.0, k));
            }
        }
    }

    {
        let scale = 9.0;
        let col = floor(p.x * scale);
        let h = hash12(vec2<f32>(col, 17.3));
        let speed = 0.06 + 0.12 * h;
        let cycle = t * speed + h * 5.0;
        if (hash12(vec2<f32>(col, floor(cycle) * 3.1)) < amount * 0.5) {
            let y = fract(cycle) * 1.4 - 0.2;
            let cx = (col + 0.5 + (h - 0.5) * 0.5) / scale + sin(y * 9.0 + h * 30.0) * 0.006;
            let radius = mix(0.012, 0.022, fract(h * 7.3));
            var d = vec2<f32>(p.x - cx, p.y - y);
            d.y *= select(1.3, 0.8, d.y > 0.0);
            let k = length(d) / radius;
            if (k < 1.0) {
                let bulge = sqrt(1.0 - k * k);
                let rxy = -d * vec2<f32>(1.0 / aspect, 1.0) * 1.8 * bulge;
                r = vec3<f32>(rxy, 1.0 + 0.08 * bulge - 0.12 * smoothstep(0.85, 1.0, k));
            } else if (p.y < y && p.y > y - 0.25) {
                let along = (y - p.y) / 0.25;
                let tx = cx + sin(p.y * 9.0 + h * 30.0) * 0.006 - sin(y * 9.0 + h * 30.0) * 0.006;
                let w = radius * 0.3 * (1.0 - along);
                let trail = smoothstep(w, 0.0, abs(p.x - tx)) * (1.0 - along);
                r.x += (p.x - tx) * trail * 0.6 / aspect;
                r.z *= 1.0 + 0.03 * trail;
            }
        }
    }
    return r;
}

// tmvs.hlsl:5110
fn lensSnow(uv0: vec2<f32>) -> vec4<f32> {
    var uv = uv0;
    uv.x += u.LensEye.x;
    var amount = u.Sky3.y;
    if (amount <= 0.0) { return vec4<f32>(0.0); }
    amount *= 1.0 - sheltered();
    let aspect = u.Screen.x * u.Screen.w;
    let p = vec2<f32>(uv.x * aspect, uv.y);
    let t = u.Proj2.z;
    var result = vec4<f32>(0.0);
    for (var layer = 0; layer < 2; layer++) {
        let scale = select(13.0, 7.0, layer == 0);
        let q = p * scale + f32(layer) * 17.3;
        let cell = floor(q);
        let h = hash12(cell + 23.1 + f32(layer) * 5.0);
        let cycle = t * (0.12 + 0.1 * h) + h * 13.0;
        let life = fract(cycle);
        if (hash12(cell + floor(cycle) * 5.3) < amount * select(0.1, 0.06, layer == 0)) {
            let centre = (vec2<f32>(hash12(cell + 2.9), hash12(cell + 6.1)) - 0.5) * 0.5;
            let d = fract(q) - 0.5 - centre;
            let ang = atan2(d.y, d.x) + h * 6.0;
            let melt = smoothstep(0.35, 1.0, life);
            let radius = mix(0.14, 0.3, hash12(cell + 3.3)) * (1.0 - 0.6 * melt);
            let arms = 1.0 + 0.07 * (1.0 - melt) * cos(ang * 6.0);
            let k = length(d) / radius * arms;
            let a = smoothstep(1.0, 0.0, k) * (1.0 - melt) * smoothstep(0.0, 0.02, life) * 0.55;
            result = max(result, vec4<f32>(0.0, 0.0, 0.0, a));
        }
    }
    result = vec4<f32>(vec3<f32>(0.9, 0.93, 0.97) * mix(0.95, 0.3, saturate(u.Sky.y)), result.a);
    return result;
}

// tmvs.hlsl:5454 (PS_Copy: TMVS applies the lens weather there, or in PS_Sharpen 5151-5155/5163/5204 when sharpening runs;
// PS_Final does not touch it). s0 = image (after TAA), s1 = shelter (1x1).
@fragment
fn PS_LensWeather(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let drop = lensDrops(uv);
    let flake = lensSnow(uv);
    return vec4<f32>(mix(tex(s0, uv + drop.xy).rgb * drop.z, flake.rgb, flake.a), 1.0);
}

// ---------------------------------------------------------------------------------------------------------------
// Debug views

// tmvs.hlsl:4770-4781, 4899-4907 (PS_Final): s0 the finished image (view 8), pc.Pass0.x = DebugView. 6 (the bloom)
// is the pack's.
@fragment
fn PS_DebugView(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let view = i32(pc.Pass0.x + 0.5);
    if (view == 1) {
        let z = tex(s4, uv).w;
        return vec4<f32>(select(vec3<f32>(saturate(log2(z) / 10.0)), vec3<f32>(0.4, 0.6, 1.0), z >= SKY_Z), 1.0);
    }
    if (view == 2) { return vec4<f32>(tex(s4, uv).xyz * 0.5 + 0.5, 1.0); }
    if (view == 3) { return vec4<f32>(tex(s5, uv).rrr, 1.0); }
    if (view == 4) { return vec4<f32>(tex(s5, uv).ggg, 1.0); }
    if (view == 5) { return vec4<f32>(toSRGB(tex(s2, uv).rgb), 1.0); }
    if (view == 7) { return vec4<f32>(tex(s5, uv).bbb, 1.0); }
    var srgb = tex(s0, uv).rgb;
    if (view == 8 && u.Mat.x > 0.5) {
        let m = tex(s13, uv);
        let car = step(0.75, m.g);
        let glass = step(0.375, m.g) * (1.0 - car);
        let grassM = step(0.125, m.g) * (1.0 - car - glass);
        let tint = m.r * vec3<f32>(1.0, 0.9, 0.1) + car * vec3<f32>(1.0, 0.15, 0.15) + glass * vec3<f32>(0.1, 1.0, 1.0) +
                   grassM * vec3<f32>(0.2, 1.0, 0.2) + m.b * vec3<f32>(0.1, 0.3, 1.0) + m.a * vec3<f32>(1.0, 0.2, 1.0);
        srgb = mix(srgb, saturate(tint), 0.6 * saturate(m.r + car + glass + grassM + m.b + m.a));
    }
    return vec4<f32>(srgb, 1.0);
}

// ---------------------------------------------------------------------------------------------------------------
// Water level probe (2x1)

// tmvs.hlsl:5218
@fragment
fn PS_WaterLevel(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    if (uv.x > 0.5) {
        if (pc.Pass1.w < 0.5) { return vec4<f32>(0.0); }
        var onWater = 0.0;
        var seen = 0.0;
        for (var ring = 0; ring < 4; ring++) {
            let radius = select(select(select(22.0, 12.0, ring == 2), 6.0, ring == 1), 2.5, ring == 0);
            for (var k = 0; k < 12; k++) {
                let a = (f32(k) + f32(ring) * 0.5) * 0.5235988;
                let v = worldToViewDir(vec3<f32>(pc.Pass1.x + cos(a) * radius, pc.Pass1.y, pc.Pass1.z + sin(a) * radius) - cameraWorld());
                if (v.z < 0.3) { continue; }
                let q = projectToUV(v);
                if (any(q < vec2<f32>(0.0)) || any(q > vec2<f32>(1.0))) { continue; }
                let zq = tex(s0, q).w;
                if (zq >= SKY_Z || zq < v.z - (0.4 + v.z * 0.01)) { continue; }
                seen += 1.0;
                onWater += select(0.0, 1.0, tex(s1, q).b > 0.5);
            }
        }
        return vec4<f32>(onWater, seen, 0.0, 0.0);
    }
    var sum = 0.0;
    var n = 0.0;
    var lo = 1e6;
    var hi = -1e6;
    for (var j = 0; j < 16; j++) {
        for (var k = 0; k < 24; k++) {
            let suv = (vec2<f32>(f32(k), f32(j)) + 0.5) / vec2<f32>(24.0, 16.0);
            if (tex(s1, suv).b < 0.5) { continue; }
            let nd = tex(s0, suv);
            if (nd.w > 800.0 || viewToWorldDir(nd.xyz).y < 0.95) { continue; }
            let y = worldPosition(viewPosition(suv, nd.w)).y;
            sum += y;
            n += 1.0;
            lo = min(lo, y);
            hi = max(hi, y);
        }
    }
    return vec4<f32>(sum, n, lo, hi);
}

// ---------------------------------------------------------------------------------------------------------------
// TAA

// tmvs.hlsl:5277
fn toYCoCg(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(dot(c, vec3<f32>(0.25, 0.5, 0.25)), dot(c, vec3<f32>(0.5, 0.0, -0.5)), dot(c, vec3<f32>(-0.25, 0.5, -0.25)));
}
fn fromYCoCg(c: vec3<f32>) -> vec3<f32> { return vec3<f32>(c.x + c.y - c.z, c.x + c.z, c.x - c.y - c.z); }

// tmvs.hlsl:5281
fn historyCatmullRom(uv: vec2<f32>) -> vec3<f32> {
    let pos = uv * u.Screen.xy;
    let p1 = floor(pos - 0.5) + 0.5;
    let f = pos - p1;
    let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    let w3 = f * f * (-0.5 + 0.5 * f);
    let w12 = w1 + w2;
    let t0 = (p1 - 1.0) * u.Screen.zw;
    let t3 = (p1 + 2.0) * u.Screen.zw;
    let t12 = (p1 + w2 / w12) * u.Screen.zw;
    var r = tex(s1, vec2<f32>(t12.x, t0.y)).rgb * (w12.x * w0.y);
    r += tex(s1, vec2<f32>(t0.x, t12.y)).rgb * (w0.x * w12.y);
    r += tex(s1, vec2<f32>(t12.x, t12.y)).rgb * (w12.x * w12.y);
    r += tex(s1, vec2<f32>(t3.x, t12.y)).rgb * (w3.x * w12.y);
    r += tex(s1, vec2<f32>(t12.x, t3.y)).rgb * (w12.x * w3.y);
    let w = w12.x * w0.y + w0.x * w12.y + w12.x * w12.y + w3.x * w12.y + w12.x * w3.y;
    return max(r / w, vec3<f32>(0.0));
}

// tmvs.hlsl:5306
@fragment
fn PS_TAA(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let raw = pc.Pass1.z > 0.5;
    let cuv = select(uv + pc.Pass0.xy, uv, raw);
    let current = tex(s0, cuv).rgb;
    let z = tex(s2, cuv).w;
    if (u.Temporal.y < 0.5) { return vec4<f32>(current, z); }

    var prevZ: f32;
    var prevUV = reproject(worldPosition(viewPosition(cuv, min(z, 20000.0))), &prevZ) - pc.Pass0.zw + select(vec2<f32>(0.0), pc.Pass0.xy, raw);
    var isCar = false;
    if (u.Mat.x > 0.5 && z < 40.0 && tex(s13, cuv).g > 0.45) {
        isCar = true;
        let screenUV = uv;
        let screenZ = tex(s1, screenUV).a;
        if (abs(screenZ - z) < 0.03 * z + 0.05) {
            prevUV = screenUV;
            prevZ = z;
        }
    }
    if (any(prevUV < vec2<f32>(0.0)) || any(prevUV > vec2<f32>(1.0))) { return vec4<f32>(current, z); }

    var m1 = vec3<f32>(0.0);
    var m2 = vec3<f32>(0.0);
    var yMin = 1e4;
    var yMax = -1e4;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let s = toYCoCg(tex(s0, cuv + vec2<f32>(f32(x), f32(y)) * u.Screen.zw).rgb);
            m1 += s;
            m2 += s * s;
            yMin = min(yMin, s.x);
            yMax = max(yMax, s.x);
        }
    }
    m1 /= 9.0;
    m2 /= 9.0;
    let sigma = sqrt(max(m2 - m1 * m1, vec3<f32>(0.0)));
    let speed = length((uv - prevUV) * u.Screen.xy);
    let still = 1.0 - saturate(speed / 3.0);
    var gamma = mix(1.25, 2.25, still);
    let overlayFix = isCar && pc.Pass1.x > 0.5;
    if (overlayFix) { gamma = mix(1.0, 1.5, still); }
    let boxMin = m1 - sigma * gamma;
    let boxMax = m1 + sigma * gamma;

    var history = toYCoCg(historyCatmullRom(prevUV));
    let historyY = history.x;
    let centre = (boxMin + boxMax) * 0.5;
    let extent = (boxMax - boxMin) * 0.5 + 1e-4;
    let v = history - centre;
    let a = abs(v / extent);
    let m = max(a.x, max(a.y, a.z));
    if (m > 1.0) { history = centre + v / m; }

    var weight = max(mix(0.1, 0.06, still), pc.Pass1.y);
    let historyZ = tex(s1, prevUV).a;
    if (any(pc.Pass0 != vec4<f32>(0.0))) {
        weight = max(mix(0.1, 0.04, still), pc.Pass1.y);
        var zNear = z;
        var zFar = z;
        for (var j = 0; j < 9; j++) {
            let zj = tex(s2, cuv + vec2<f32>(f32(j % 3 - 1), f32(j / 3 - 1)) * u.Screen.zw).w;
            zNear = min(zNear, zj);
            zFar = max(zFar, zj);
        }
        let k = prevZ / min(z, 20000.0);
        let lo = zNear * k;
        let hi = select(zFar * k, 1e30, zFar >= SKY_Z);
        let error = max(max(lo - historyZ, historyZ - hi), 0.0);
        let refZ = clamp(historyZ, lo, hi);
        let near = 1.0 - smoothstep(12.0, 25.0, refZ);
        let reset = max(smoothstep(0.02, 0.08, error / max(refZ, 0.1)), near * smoothstep(0.06, 0.2, error));
        weight = mix(weight, 1.0, reset);
    } else if (z < SKY_Z) {
        let error = abs(historyZ - prevZ);
        let near = 1.0 - smoothstep(12.0, 25.0, min(historyZ, prevZ));
        let reset = max(smoothstep(0.02, 0.08, error / max(prevZ, 0.1)), near * smoothstep(0.06, 0.2, error));
        weight = mix(weight, 1.0, reset);
    } else if (historyZ < SKY_Z * 0.5) {
        weight = 1.0;
    }
    weight = max(weight, saturate(speed / 60.0) * 0.4);
    if (u.Water.z > 0.5 && z < SKY_Z) {
        let y = worldPosition(viewPosition(cuv, z)).y;
        let level = select(u.Water.y, u.Water.x, abs(y - u.Water.x) < abs(y - u.Water.y));
        let tol = waterTolerance(level);
        let onWater = saturate(1.0 - (y - level) / tol) * saturate((y - level + 3.0) / 0.3);
        weight = mix(weight, max(weight, mix(0.5, 0.15, still)), onWater);
    }
    if (overlayFix) {
        let dY = abs(toYCoCg(current).x - historyY);
        let change = dY / (yMax - yMin + 0.04);
        weight = max(weight, smoothstep(0.6, 1.0, change) * smoothstep(0.1, 0.2, dY) * 0.9);
    }
    if (pc.Pass1.w > 0.5) {
        var overlay = 0.0;
        for (var k = 0; k < 9; k++) {
            overlay = max(overlay, tex(s4, uv + vec2<f32>(f32(k % 3 - 1), f32(k / 3 - 1)) * 2.0 * u.Screen.zw).r);
        }
        weight = mix(weight, 1.0, overlay);
    }
    weight = mix(weight, 1.0, saturate(tex(s3, cuv).a - 1.0));
    // Deviation: rounded to f16 here; the F16 target's conversion may round towards zero, which makes the history drift
    // darker on a still image (about 0.3 % with weight 0.06).
    return vec4<f32>(quantizeToF16(fromYCoCg(mix(history, toYCoCg(current), weight))), z);
}

// Host helpers (no TMVS counterpart). PS_TAA's own first frame (u_Temporal.y = 0 in TMVS's c34 of the TAA pass,
// pipeline.cpp:4417): the chain's registers are the frame's, so the invalid history runs this entry instead.
@fragment
fn PS_TAAReset(i: VOut) -> @location(0) vec4<f32> {
    let cuv = select(i.uv + pc.Pass0.xy, i.uv, pc.Pass1.z > 0.5);
    return vec4<f32>(tex(s0, cuv).rgb, tex(s2, cuv).w);
}

// The motion-blurred frame (m_hdr2) back into the chain's output.
@fragment
fn PS_CopyHdr(i: VOut) -> @location(0) vec4<f32> {
    return textureLoad(s0, vec2<i32>(i.pos.xy), 0);
}

// The TAA history (F16) back into the pack's display target for its next pass.
@fragment
fn PS_TAAOut(i: VOut) -> @location(0) vec4<f32> {
    return vec4<f32>(tex(s0, i.uv).rgb, 1.0);
}

// ---------------------------------------------------------------------------------------------------------------
// Rain, snow, spray, splash: pixel shaders (s0 = full normal/depth, s1 = scene colour sRGB, s2 = sky average 1x1,
// s3 = neon light, s4 = adapted exposure 1x1, s5 = water pictures)

struct RainVOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) data: vec4<f32>,
}

struct SnowVOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) data: vec4<f32>,
    @location(1) len: f32,
}

struct WaterVOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) data: vec4<f32>,
    @location(1) data2: vec4<f32>,
}

// tmvs.hlsl:5507
fn rainLight(uv: vec2<f32>) -> vec3<f32> {
    let sky = tex(s2, vec2<f32>(0.5, 0.5)).rgb;
    let behind = toLinear(tex(s1, uv + vec2<f32>(0.0, -0.02)).rgb);
    let neon = tex(s3, uv).rgb;
    let peak = max(behind.r, max(behind.g, behind.b));
    var light = sky * 0.8 + behind * 0.25 + behind * smoothstep(0.6, 1.0, peak) * u.Rays.w * 0.5 + neon * 4.0 + 0.015;
    let autoEv = clamp(log2(0.2) - tex(s4, vec2<f32>(0.5, 0.5)).r, -1.5, 0.15) * u.Grade0.y;
    let night = u.Sky.y;
    light *= mix(1.0, 0.25, night);
    return toSRGB(tonemap1(light * u.Grade0.x * exp2(autoEv)));
}

// tmvs.hlsl:5522
@fragment
fn PS_RainDrop(i: RainVOut) -> @location(0) vec4<f32> {
    let data = i.data;
    let vpos = vpos_of(i.pos);
    let uv = (vpos + 0.5) * u.Screen.zw;
    if (tex(s0, uv).w - data.z < 0.0) { discard; }
    let across = saturate(1.0 - abs(data.x));
    let along = smoothstep(0.0, 0.3, data.y) * smoothstep(1.0, 0.5, data.y);
    return vec4<f32>(rainLight(uv) * (across * along * data.w * pc.Pass0.x), 0.0);
}

// tmvs.hlsl:5531
@fragment
fn PS_Spray(i: RainVOut) -> @location(0) vec4<f32> {
    let data = i.data;
    let vpos = vpos_of(i.pos);
    let uv = (vpos + 0.5) * u.Screen.zw;
    if (tex(s0, uv).w - (data.z * 0.985 - 0.05) < 0.0) { discard; }
    let r2 = dot(data.xy, data.xy);
    var puff = saturate(1.0 - r2);
    puff *= puff;
    let a = puff * pow(1.0 - data.w, 2.0) * pc.Pass0.x * 0.05;
    return vec4<f32>(rainLight(uv) * a, 0.0);
}

// tmvs.hlsl:5581
@fragment
fn PS_SnowFlake(i: SnowVOut) -> @location(0) vec4<f32> {
    let data = i.data;
    let len = i.len;
    let vpos = vpos_of(i.pos);
    let uv = (vpos + 0.5) * u.Screen.zw;
    if (tex(s0, uv).w - data.z < 0.0) { discard; }
    let along = data.y - clamp(data.y, 0.0, len);
    let r = length(vec2<f32>(data.x, along));
    let a = smoothstep(1.0, 0.35, r) * data.w * pc.Pass0.x;
    let sky = tex(s2, vec2<f32>(0.5, 0.5)).rgb;
    let neon = tex(s3, uv).rgb;
    var light = luma(sky) * vec3<f32>(0.95, 0.97, 1.0) * 1.3 + u.SunColor.rgb * u.SunWorld.w * 0.25 + neon * 3.0 + 0.02;
    let autoEv = clamp(log2(0.2) - tex(s4, vec2<f32>(0.5, 0.5)).r, -1.5, 0.15) * u.Grade0.y;
    light *= mix(1.0, 0.3, u.Sky.y);
    var colour = toSRGB(tonemap1(light * u.Grade0.x * exp2(autoEv)));
    let behind = luma(tex(s1, uv).rgb);
    colour = max(colour, vec3<f32>(behind * 1.08 + 0.03));
    return vec4<f32>(colour * a, a);
}

// tmvs.hlsl:5601 (pow(e, 2.0) of a possibly negative e written as e * e: fxc expands it so, WGSL pow is NaN there)
@fragment
fn PS_RainSplash(i: RainVOut) -> @location(0) vec4<f32> {
    let data = i.data;
    let vpos = vpos_of(i.pos);
    let uv = (vpos + 0.5) * u.Screen.zw;
    if (tex(s0, uv).w - (data.z * 0.985 - 0.05) < 0.0) { discard; }
    let p = data.w;
    let q = data.xy;
    let h = 0.55 * sin(saturate(p * 2.5) * PI * 0.5) * (1.0 - 0.6 * p);
    let r = 0.2 + 0.55 * sqrt(p);
    let e = (abs(q.x) - r * (0.7 + 0.3 * q.y / max(h, 0.05))) * 8.0;
    var wall = exp(-(e * e));
    wall *= smoothstep(h, h * 0.6, q.y) * saturate(q.y / max(h * 0.3, 0.02));
    var drops = 0.0;
    for (var k = 0; k < 4; k++) {
        let dx = (f32(k) - 1.5) / 1.5;
        let pos = vec2<f32>(dx * (0.25 + 0.7 * p), 3.2 * p * (1.0 - p) * (0.55 + 0.25 * fract(f32(k) * 0.618 + 0.3)));
        drops += smoothstep(0.1, 0.03, length((q - pos) * vec2<f32>(1.0, 1.4)));
    }
    let hit = exp(-q.y * 14.0 - q.x * q.x * 5.0) * saturate(1.0 - p * 2.5);
    let a = (wall * 0.7 + drops * 0.8 + hit) * (1.0 - p) * pc.Pass0.x;
    return vec4<f32>(rainLight(uv) * a * 0.7, 0.0);
}

// tmvs.hlsl:5633 (pow(e, 2.0) as e * e, see PS_RainSplash)
@fragment
fn PS_WaterSplash(i: WaterVOut) -> @location(0) vec4<f32> {
    let data = i.data;
    let data2 = i.data2;
    let vpos = vpos_of(i.pos);
    let uv = (vpos + 0.5) * u.Screen.zw;
    if (tex(s0, uv).w - (data.z * 0.985 - 0.05) < 0.0) { discard; }
    let kind = data2.x;
    let q = data.xy;
    let r = length(q);
    let light = rainLight(uv);
    let amount = data2.y * pc.Pass0.x;
    if (kind < 0.5) {
        if (1.0 - r < 0.0) { discard; }
        let d = tex(s5, q * 0.5 + 0.5).r;
        let a = d * amount;
        return vec4<f32>(light * a * 1.5 + a * 0.05, a * 0.4);
    }
    if (kind < 1.5) {
        let puff = saturate(1.0 - r * r);
        let a = puff * puff * amount * 0.22;
        return vec4<f32>(light * a * 1.1, a * 0.6);
    }
    if (kind < 2.5) {
        let w = tex(s5, fract(q * 0.8 + data2.zw)).ba * 2.0 - 1.0;
        let rr = r + dot(w, q / max(r, 1e-3)) * 0.035;
        let width = 0.07 + 0.1 * data.w;
        let e = (rr - 0.86) / width;
        let band = exp(-(e * e));
        let side = 0.5 + 0.5 * dot(normalize(q + 1e-4), vec2<f32>(0.0, -1.0));
        let foam = tex(s5, fract(q * 1.3 + data2.zw)).g;
        let a = band * amount * smoothstep(0.0, 0.25, r);
        let colour = light * (0.45 + 1.1 * side) + light * foam * 0.8;
        return vec4<f32>(colour * a * 0.7, a * 0.5);
    }
    let f = tex(s5, fract(q * 0.5 + data2.zw)).g;
    let edge = smoothstep(1.0, 0.45, r);
    let erode = data.w * select(0.55, 0.7, kind < 3.5);
    let cover = smoothstep(erode, erode + 0.3, f * edge * 1.25);
    let a = cover * amount;
    let colour = light * 1.35 + 0.02;
    return vec4<f32>(colour * a, a);
}

// ---------------------------------------------------------------------------------------------------------------
// Rain particles: vertex shaders (pipeline.cpp kRainVS, line 1473). Own register file (vertex constants c0..c36,
// set by drawRain/drawWater), vertex textures point sampled (clamp).
// Vertex buffer: one stream, stride 24: @location(0) seed = float4 (TEXCOORD0), @location(1) corner = float2
// (TEXCOORD1); four vertices per quad with corners (-1,0) (1,0) (-1,1) (1,1), the same seed on all four.

struct RainRegs {
    V0: vec4<f32>, V1: vec4<f32>, V2: vec4<f32>, Proj: vec4<f32>,
    Proj2: vec4<f32>, Cam: vec4<f32>, Streak: vec4<f32>, Box: vec4<f32>,
    Wind: vec4<f32>, Map: vec4<f32>, Prev0: vec4<f32>, Prev1: vec4<f32>,
    Prev2: vec4<f32>, PrevP: vec4<f32>, Motion: vec4<f32>, Spray: vec4<f32>,
    Trail: vec4<f32>, Trail2: vec4<f32>, SnowWind: vec4<f32>, Splash: vec4<f32>,
    Runs: vec4<f32>, Runs2: vec4<f32>, Car: vec4<f32>, CarFwd: vec4<f32>,
    CarRight: vec4<f32>, CarUp: vec4<f32>, CarVel: vec4<f32>, WLevel: vec4<f32>,
    WEv: array<vec4<f32>, 8>,
    WKind: vec4<f32>,
}

@group(2) @binding(0) var<uniform> vc: RainRegs;
@group(2) @binding(1) var s_height: texture_2d<f32>;
@group(2) @binding(2) var s_depth: texture_2d<f32>;
@group(2) @binding(3) var s_ceiling: texture_2d<f32>;

// pipeline.cpp:1496
fn toView(w: vec3<f32>) -> vec3<f32> {
    let p = vec4<f32>(w, 1.0);
    return vec3<f32>(dot(p, vc.V0), dot(p, vc.V1), dot(p, vc.V2));
}
// pipeline.cpp:1497 without D3D9's half-pixel shift (wgpu's pixel centres lie at +0.5, common.wgsl uvToNdc). The
// screen uv of a point below (suv, buv) and viewRay leave out their half-pixel terms with it: the depth read is the
// pixel that holds the point.
fn toClip(v: vec3<f32>) -> vec4<f32> {
    return vec4<f32>(v.x * vc.Proj.x + v.z * vc.Proj.z, v.y * vc.Proj.y + v.z * vc.Proj.w, v.z * vc.Proj2.x + vc.Proj2.y, v.z);
}

// pipeline.cpp:1508 (HLSL `sheltered(w, velocity, jitter)`; renamed: tmvs.hlsl's sheltered() lives in the same module)
fn shelteredRain(w: vec3<f32>, velocity: vec3<f32>, jitter: f32) -> bool {
    if (vc.Map.w < 0.5) { return false; }
    let d = -normalize(velocity);
    var p = w;
    var under = false;
    for (var i = 1; i <= 7; i++) {
        let t = (f32(i) + jitter - 0.5) / 7.0;
        let q = w + d * (40.0 * t * t);
        let m = (q.xz - vc.Map.xy) * vc.Map.z;
        if (any(m < vec2<f32>(0.0)) || any(m > vec2<f32>(1.0))) { return false; }
        let top = texp(s_height, m).r - 10000.0;
        let roof = texp(s_ceiling, m).r - 10000.0;
        under = roof > -9000.0 && q.y < roof;
        if (roof > -9000.0 && p.y < roof && q.y >= roof) { return true; }
        if (!under && q.y < top - 0.3) { return true; }
        p = q;
    }
    return under;
}

fn rainHidden() -> RainVOut {
    var o: RainVOut;
    o.pos = vec4<f32>(0.0, 0.0, -2.0, 1.0);
    o.data = vec4<f32>(0.0);
    return o;
}

// pipeline.cpp:1528
@vertex
fn dropVS(@location(0) seed: vec4<f32>, @location(1) corner: vec2<f32>) -> RainVOut {
    var o = rainHidden();
    let box = vec3<f32>(vc.Box.x, vc.Box.y, vc.Box.x);
    let velocity = vec3<f32>(vc.Wind.x, -vc.Box.z * (0.85 + 0.3 * seed.w), vc.Wind.y);
    let local = (fract((seed.xyz * box + velocity * vc.Cam.w - vc.Cam.xyz) / box) - 0.5) * box;
    let w = vc.Cam.xyz + local;
    let va = toView(w);
    if (va.z < 0.4 || shelteredRain(w, velocity, fract(seed.w * 5.17))) { return o; }
    let ca = toClip(va);
    let na = ca.xy / ca.w;
    var nb: vec2<f32>;
    if (vc.Motion.y > 0.5) {
        let p = vec4<f32>(w - velocity * vc.Motion.z, 1.0);
        let vp = vec3<f32>(dot(p, vc.Prev0), dot(p, vc.Prev1), dot(p, vc.Prev2));
        if (vp.z < 0.4) { return o; }
        let np = vec2<f32>(vp.x * vc.PrevP.x / vp.z + vc.PrevP.z, vp.y * vc.PrevP.y / vp.z + vc.PrevP.w);
        let move_ = (np - na) * vc.Motion.x;
        let l = length(move_);
        nb = na + select(move_, move_ * (vc.Motion.w / l), l > vc.Motion.w);
    } else {
        let vb = toView(w + vc.Streak.xyz);
        if (vb.z < 0.4) { return o; }
        let cb = toClip(vb);
        nb = cb.xy / cb.w;
    }
    let d = (nb - na) / vc.Proj2.zw;
    let len = length(d);
    let dir = select(vec2<f32>(0.0, 1.0), d / len, len > 1e-3);
    if (len < 4.0) { nb = na + dir * 4.0 * vc.Proj2.zw; }
    let z = va.z;
    let widthPx = 0.0025 * vc.Proj.y / (vc.Proj2.w * z);
    let shown = max(widthPx, vc.Box.w);
    let n = mix(na, nb, corner.y) + vec2<f32>(-dir.y, dir.x) * corner.x * shown * 0.5 * vc.Proj2.zw;
    o.pos = vec4<f32>(n * ca.w, ca.z, ca.w);
    let edge = saturate(2.0 - 4.0 * max(abs(local.x), abs(local.z)) / box.x);
    let depth = smoothstep(0.7, 2.5, z) * exp(-z / 28.0) * (0.55 + 0.9 * fract(seed.w * 7.31));
    o.data = vec4<f32>(corner.x, corner.y, z, edge * depth * sqrt(saturate(widthPx / shown)));
    return o;
}

// pipeline.cpp:1574
@vertex
fn splashVS(@location(0) seed: vec4<f32>, @location(1) corner: vec2<f32>) -> RainVOut {
    var o = rainHidden();
    let cycle = vc.Cam.w * vc.Wind.z * (0.8 + 0.4 * seed.w) + seed.z;
    let k = floor(cycle);
    let age = fract(cycle) / 0.3;
    if (age > 1.0) { return o; }
    let r = fract(sin(vec2<f32>(k * 12.9898 + seed.x * 78.233, k * 39.3468 + seed.y * 11.135)) * 43758.5453);
    let size = vc.Splash.x;
    let forward = normalize(vc.V2.xz + 1e-4);
    let ahead = vc.Cam.xz + forward * size * vc.Splash.w;
    let xz = ahead + (fract((r * size - ahead) / size) - 0.5) * size;
    let edge = abs(xz - ahead) / (size * 0.5);
    var fade = 1.0 - smoothstep(0.5, 1.0, max(edge.x, edge.y));
    if (vc.Splash.y > 0.0) {
        let near = abs(xz - (vc.Cam.xz + forward * vc.Splash.y * 0.4)) / (vc.Splash.y * 0.5);
        fade *= smoothstep(0.45, 1.0, max(near.x, near.y));
    }
    if (fade <= 0.02) { return o; }
    let m = (xz - vc.Map.xy) * vc.Map.z;
    if (any(m < vec2<f32>(0.0)) || any(m > vec2<f32>(1.0))) { return o; }
    let h = texp(s_height, m).r;
    if (h <= 0.0) { return o; }
    let v = toView(vec3<f32>(xz.x, h - 10000.0, xz.y));
    if (v.z < 0.6) { return o; }
    let c = toClip(v);
    let suv = vec2<f32>(c.x / c.w * 0.5 + 0.5, 0.5 - c.y / c.w * 0.5);
    if (any(suv < vec2<f32>(0.0)) || any(suv > vec2<f32>(1.0))) { return o; }
    let sceneZ = texp(s_depth, suv).r;
    if (abs(sceneZ - v.z) > 0.25 + v.z * 0.02) { return o; }
    let s = (0.08 + 0.06 * seed.w) * vc.Splash.z * fade;
    let up = vec3<f32>(vc.V0.y, vc.V1.y, vc.V2.y);
    let right = normalize(vec3<f32>(1.0, 0.0, 0.0) - up * up.x);
    o.pos = toClip(v + right * corner.x * s * 1.7 + up * corner.y * s * 1.6);
    o.data = vec4<f32>(corner.x, corner.y, v.z, age);
    return o;
}

// pipeline.cpp:1626
@vertex
fn snowVS(@location(0) seed: vec4<f32>, @location(1) corner: vec2<f32>) -> SnowVOut {
    var o: SnowVOut;
    o.pos = vec4<f32>(0.0, 0.0, -2.0, 1.0);
    o.data = vec4<f32>(0.0);
    o.len = 0.0;
    let box = vec3<f32>(28.0, 16.0, 28.0);
    let centre = vc.Cam.xyz + normalize(vec3<f32>(vc.V2.x, 0.0, vc.V2.z) + 1e-5) * 9.0;
    let t = vc.Cam.w;
    let gust = 0.75 + 0.25 * sin(t * 0.6 + seed.x * 2.0) + 0.15 * sin(t * 1.7 + seed.z * 5.0);
    let velocity = vec3<f32>(vc.SnowWind.x * gust, -vc.SnowWind.z * (0.7 + 0.6 * seed.w), vc.SnowWind.y * gust);
    var local = (fract((seed.xyz * box + velocity * t - centre) / box) - 0.5) * box;
    let phase = seed.w * 40.0;
    let sway = 0.12 + 0.35 * fract(seed.x * 17.3);
    let swing = vec2<f32>(sin(t * (1.3 + seed.x) + phase), cos(t * (1.1 + seed.z) + phase)) * sway;
    local = vec3<f32>(local.x + swing.x, local.y, local.z + swing.y);
    let w = centre + local;
    let va = toView(w);
    if (va.z < 0.25 || shelteredRain(w, velocity, fract(seed.w * 5.17))) { return o; }
    let ca = toClip(va);
    let na = ca.xy / ca.w;
    var nb = na;
    if (vc.Motion.y > 0.5) {
        let p = vec4<f32>(w - velocity * vc.Motion.z, 1.0);
        let vp = vec3<f32>(dot(p, vc.Prev0), dot(p, vc.Prev1), dot(p, vc.Prev2));
        if (vp.z > 0.25) {
            let np = vec2<f32>(vp.x * vc.PrevP.x / vp.z + vc.PrevP.z, vp.y * vc.PrevP.y / vp.z + vc.PrevP.w);
            let move_ = (np - na) * vc.Motion.x * 0.5;
            let l = length(move_);
            nb = na + select(move_, move_ * (vc.Motion.w * 0.5 / l), l > vc.Motion.w * 0.5);
        }
    }
    let z = va.z;
    let kind = fract(seed.w * 13.7);
    let sizeM = select(0.006 + 0.016 * kind / 0.9, 0.025 + 0.15 * (kind - 0.9), kind > 0.9);
    let px = sizeM * vc.Proj.y / (vc.Proj2.w * z);
    let blur = 5.0 * saturate((1.5 - z) / 1.25);
    let r = max(px, 1.2) + blur;
    var opacity = saturate(px / 1.2) * 0.85 + 0.15;
    opacity *= 1.0 / (1.0 + blur * 0.35);
    opacity *= 0.7 + 0.3 * sin(t * (3.0 + 4.0 * seed.z) + phase);
    let d = (nb - na) / vc.Proj2.zw;
    let len = length(d);
    let dir = select(vec2<f32>(0.0, 1.0), d / len, len > 1e-3);
    let lenR = len / r;
    opacity /= 1.0 + lenR * 0.5;
    let along = corner.y * (lenR + 2.0) - 1.0;
    let n = na + (dir * along + vec2<f32>(-dir.y, dir.x) * corner.x) * r * vc.Proj2.zw;
    o.pos = vec4<f32>(n * ca.w, ca.z, ca.w);
    var edge = saturate((0.5 - max(abs(local.x), abs(local.z)) / box.x) * 8.0);
    edge *= saturate((0.5 - abs(local.y) / box.y) * 8.0);
    let far = exp(-z / 24.0);
    o.data = vec4<f32>(corner.x, along, z, opacity * edge * far * smoothstep(0.25, 0.6, z));
    o.len = lenR;
    return o;
}

// pipeline.cpp:1692
fn viewRay(uv: vec2<f32>, z: f32) -> vec3<f32> {
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    return vec3<f32>((ndc.x - vc.Proj.z) / vc.Proj.x * z, (ndc.y - vc.Proj.w) / vc.Proj.y * z, z);
}

// pipeline.cpp:1709
fn roadAt(contact: vec3<f32>, outward: vec3<f32>, up: vec3<f32>, dh: ptr<function, f32>) -> f32 {
    *dh = 0.0;
    let bv = toView(contact + outward * 0.55);
    if (bv.z < 0.5) { return 0.0; }
    let bc = toClip(bv);
    let buv = vec2<f32>(bc.x / bc.w * 0.5 + 0.5, 0.5 - bc.y / bc.w * 0.5);
    if (any(buv < vec2<f32>(0.0)) || any(buv > vec2<f32>(1.0))) { return 0.0; }
    let rv = viewRay(buv, texp(s_depth, buv).r);
    let road = vc.Cam.xyz + vc.V0.xyz * rv.x + vc.V1.xyz * rv.y + vc.V2.xyz * rv.z;
    *dh = dot(road - contact, up);
    return saturate(1.0 - (abs(*dh) - 0.8) / 0.4);
}

// pipeline.cpp:1723
fn sprayTyres(seed: vec4<f32>, corner: vec2<f32>) -> RainVOut {
    var o = rainHidden();
    let fwd = vc.CarFwd.xyz;
    let right = vc.CarRight.xyz;
    let up = vc.CarUp.xyz;
    var road = vc.Car.xyz + up * vc.CarVel.w;
    var grounded = 0.0;
    var lift = 0.0;
    var weights = 0.0;
    for (var k = 0; k < 4; k++) {
        let s = select(-1.0, 1.0, k == 1 || k == 3);
        let contact = road + fwd * select(vc.CarRight.w, vc.CarFwd.w, k < 2) + right * s * vc.CarUp.w;
        var dh: f32;
        let w = roadAt(contact, right * s, up, &dh);
        grounded = max(grounded, w);
        lift += w * dh;
        weights += w;
    }
    if (grounded <= 0.0) { return o; }
    road += up * (lift / max(weights, 1e-3));
    let rear = seed.x < 0.7;
    let side = select(select(1.0, -1.0, seed.x < 0.85), select(1.0, -1.0, seed.x < 0.35), rear);
    let strength = select(0.55, 1.0, rear);
    let life = 0.6;
    let age = fract(vc.Cam.w / life * (0.85 + 0.3 * seed.w) + seed.z);
    let ts = age * life;
    let t = vc.Cam.w;
    let wheel = side + select(3.0, 0.0, rear);
    let gust = 0.6 + 0.2 * sin(t * (1.7 + 0.6 * side) + wheel) + 0.15 * sin(t * (4.3 - 1.1 * side) + 2.0 * wheel);
    if (fract(seed.w * 5.31 + seed.z * 2.7) > gust * grounded * strength) { return o; }
    let contact = road + fwd * select(vc.CarFwd.w, vc.CarRight.w, rear) + right * side * vc.CarUp.w;
    let v = vc.CarVel.xyz;
    let rolling = dot(v, fwd);
    let sliding = dot(v, right);
    let back = select(-1.0, 1.0, rolling >= 0.0);
    let tyre = contact - fwd * back * 0.3 + up * 0.1;
    let rel = -fwd * (back * (1.5 + 3.0 * seed.y) + rolling * 0.25)
            + right * (sliding * (-0.1 + 0.45 * fract(seed.z * 9.7)) + side * (0.3 + 1.5 * fract(seed.x * 13.3)))
            + up * (1.2 + 2.8 * fract(seed.y * 7.1));
    var p = tyre + rel * ts;
    p.y -= 4.9 * ts * ts;
    let h = dot(p - contact, up);
    p += up * max(-0.05 - h, 0.0);
    let view = toView(p);
    if (view.z < 0.5) { return o; }
    let size = mix(0.15, 1.1, sqrt(age)) * (0.7 + 0.6 * fract(seed.w * 3.7)) * (0.6 + 0.4 * gust) * select(0.75, 1.0, rear);
    o.pos = toClip(view + vec3<f32>(corner.x, corner.y * 2.0 - 1.0, 0.0) * size);
    o.data = vec4<f32>(corner.x, corner.y * 2.0 - 1.0, view.z, age);
    return o;
}

// pipeline.cpp:1780
@vertex
fn sprayVS(@location(0) seed: vec4<f32>, @location(1) corner: vec2<f32>) -> RainVOut {
    var o = rainHidden();
    let speed = vc.Spray.x;
    if (speed < 4.0 || vc.Spray.y <= 0.0) { return o; }
    if (vc.Car.w > 0.5) { return sprayTyres(seed, corner); }
    let z0 = texp(s_depth, vec2<f32>(0.5, 0.6)).r;
    let z1 = texp(s_depth, vec2<f32>(0.5, 0.65)).r;
    let z2 = texp(s_depth, vec2<f32>(0.5, 0.7)).r;
    let bestZ = min(z0, min(z1, z2));
    let bestUV = vec2<f32>(0.5, select(select(0.7, 0.65, bestZ == z1), 0.6, bestZ == z0));
    if (bestZ < 1.5 || bestZ > 16.0) { return o; }
    if (abs(vc.V2.y) > 0.45) { return o; }
    let v = viewRay(bestUV, bestZ);
    let car = vc.Cam.xyz + vc.V0.xyz * v.x + vc.V1.xyz * v.y + vc.V2.xyz * v.z;
    let fwd = normalize(vec3<f32>(vc.V2.x, 0.0, vc.V2.z) + 1e-5);
    let right = vec3<f32>(fwd.z, 0.0, -fwd.x);
    let under = car.y - 0.85;
    var grounded = 0.0;
    for (var k = 0; k < 2; k++) {
        var beside = car + right * select(1.7, -1.7, k == 0);
        beside.y = under;
        let bv = toView(beside);
        if (bv.z < 0.5) { continue; }
        let bc = toClip(bv);
        let buv = vec2<f32>(bc.x / bc.w * 0.5 + 0.5, 0.5 - bc.y / bc.w * 0.5);
        let rv = viewRay(buv, texp(s_depth, buv).r);
        let roadY = vc.Cam.y + vc.V0.y * rv.x + vc.V1.y * rv.y + vc.V2.y * rv.z;
        grounded = max(grounded, saturate(1.0 - (abs(roadY - under) - 0.45) / 0.45));
    }
    if (grounded <= 0.0) { return o; }
    let life = 0.6;
    let age = fract(vc.Cam.w / life * (0.85 + 0.3 * seed.w) + seed.z);
    let ts = age * life;
    let side = select(1.0, -1.0, seed.x < 0.5);
    let t = vc.Cam.w;
    let gust = 0.6 + 0.2 * sin(t * (1.7 + 0.6 * side) + side) + 0.15 * sin(t * (4.3 - 1.1 * side) + 2.0 * side);
    if (fract(seed.w * 5.31 + seed.z * 2.7) > gust * grounded) { return o; }
    var tyre = car + right * side * 0.8 - fwd * 0.2;
    tyre.y = car.y - 0.8;
    let vel = -fwd * (1.5 + 3.0 * seed.y) + vec3<f32>(0.0, 1.2 + 2.8 * fract(seed.y * 7.1), 0.0) + right * side * (0.3 + 1.5 * fract(seed.x * 13.3));
    var p = tyre - fwd * speed * ts * 0.25 + vel * ts;
    p.y = max(p.y - 4.9 * ts * ts, tyre.y - 0.05);
    let view = toView(p);
    if (view.z < 0.5) { return o; }
    let size = mix(0.15, 1.1, sqrt(age)) * (0.7 + 0.6 * fract(seed.w * 3.7)) * (0.6 + 0.4 * gust);
    o.pos = toClip(view + vec3<f32>(corner.x, corner.y * 2.0 - 1.0, 0.0) * size);
    o.data = vec4<f32>(corner.x, corner.y * 2.0 - 1.0, view.z, age);
    return o;
}

// pipeline.cpp:1853
fn waterHidden() -> WaterVOut {
    var o: WaterVOut;
    o.pos = vec4<f32>(0.0, 0.0, -2.0, 1.0);
    o.data = vec4<f32>(0.0);
    o.data2 = vec4<f32>(0.0);
    return o;
}

// pipeline.cpp:1862
fn waterBillboard(p: vec3<f32>, corner: vec2<f32>, size: f32, age: f32, kind: f32, opacity: f32, rnd: vec2<f32>) -> WaterVOut {
    var o = waterHidden();
    let view = toView(p);
    if (view.z < 0.5 || opacity <= 0.0) { return o; }
    let c = vec2<f32>(corner.x, corner.y * 2.0 - 1.0);
    o.pos = toClip(view + vec3<f32>(c, 0.0) * size);
    o.data = vec4<f32>(c, view.z, age);
    o.data2 = vec4<f32>(kind, opacity, rnd);
    return o;
}

// pipeline.cpp:1874
fn waterFlat(centre: vec3<f32>, corner: vec2<f32>, size: f32, turn: f32, age: f32, kind: f32, opacity: f32, rnd: vec2<f32>) -> WaterVOut {
    var o = waterHidden();
    if (opacity <= 0.0) { return o; }
    let c = vec2<f32>(corner.x, corner.y * 2.0 - 1.0);
    let cs = cos(turn);
    let sn = sin(turn);
    let view = toView(centre + vec3<f32>(c.x * cs - c.y * sn, 0.0, c.x * sn + c.y * cs) * size);
    if (view.z < 0.5) { return o; }
    o.pos = toClip(view);
    o.data = vec4<f32>(c, view.z, age);
    o.data2 = vec4<f32>(kind, opacity, rnd);
    return o;
}

// pipeline.cpp:1888
fn waterCar(fwdH: ptr<function, vec3<f32>>, rightH: ptr<function, vec3<f32>>, velH: ptr<function, vec3<f32>>, speed: ptr<function, f32>) {
    *fwdH = normalize(vec3<f32>(vc.CarFwd.x, 0.0, vc.CarFwd.z) + 1e-5);
    *rightH = vec3<f32>((*fwdH).z, 0.0, -(*fwdH).x);
    *velH = vec3<f32>(vc.CarVel.x, 0.0, vc.CarVel.z);
    *speed = length(*velH);
}

// pipeline.cpp:1895 (`where` is a WGSL reserved word: where_)
@vertex
fn waterVS(@location(0) seed: vec4<f32>, @location(1) corner: vec2<f32>) -> WaterVOut {
    let kind = i32(vc.WKind.x + 0.5);
    let level = vc.WLevel.x;
    if (kind != 2 && fract(seed.w * 7.31 + seed.z * 3.7) > saturate(vc.WLevel.y * 1.5)) { return waterHidden(); }
    if (kind <= 3) {
        let e = i32(vc.WKind.y + 0.5);
        let where_ = vc.WEv[e * 2];
        let motion = vc.WEv[e * 2 + 1];
        let age = where_.w;
        let strength = motion.w;
        if (age < 0.0 || strength <= 0.0) { return waterHidden(); }
        let sd = fract(seed + f32(e) * 0.3819 + vec4<f32>(0.1, 0.7, 0.3, 0.9));
        let vh = vec3<f32>(motion.x, 0.0, motion.z);
        let phi = sd.x * 6.2831853;
        let radial = vec3<f32>(cos(phi), 0.0, sin(phi));
        let lean = dot(radial, normalize(vh + 1e-4)) * 0.5 + 0.5;
        let spot = vec3<f32>(where_.x, level, where_.z);
        if (kind == 0) {
            let t = age - sd.w * 0.12;
            if (t < 0.0) { return waterHidden(); }
            let up = (2.0 + 6.5 * sd.y * sd.y) * (0.35 + 0.65 * strength) * (0.6 + 0.4 * lean);
            let out2 = (0.8 + 3.2 * sd.z) * (0.3 + 0.7 * strength);
            let v = radial * out2 + vec3<f32>(0.0, up, 0.0) + vh * (0.15 + 0.35 * lean * sd.z);
            var p = spot + radial * 0.5 + v * t;
            p.y -= 4.9 * t * t;
            if (p.y < level) { return waterHidden(); }
            let size = (0.035 + 0.075 * sd.w) * (0.7 + 0.5 * strength);
            return waterBillboard(p, corner, size, t, 0.0, 1.0, vec2<f32>(0.0));
        }
        if (kind == 1) {
            let life = 1.7;
            let t = age - sd.w * 0.2;
            if (t < 0.0 || t > life) { return waterHidden(); }
            let k = t / life;
            let drag = (1.0 - exp(-2.0 * t)) * 0.5;
            let p = spot + radial * 0.4 + (radial * (1.0 + 2.5 * sd.z) + vec3<f32>(0.0, 1.5 + 3.5 * sd.y, 0.0)) * (0.4 + 0.6 * strength) * drag + vh * 0.25 * t;
            let size = mix(0.4, 2.0, sqrt(k)) * (0.6 + 0.8 * sd.x) * (0.6 + 0.6 * strength);
            return waterBillboard(p, corner, size, k, 1.0, strength * (1.0 - k) * (1.0 - k) * smoothstep(0.0, 0.1, k), vec2<f32>(0.0));
        }
        if (kind == 2) {
            let ring = vc.WKind.w;
            let t = age - ring * 0.2;
            let life = 2.4;
            if (t < 0.0 || t > life) { return waterHidden(); }
            let k = t / life;
            let radius = 0.7 + t * (2.2 + 3.5 * strength);
            let opacity = strength * pow(1.0 - k, 1.5) * smoothstep(0.0, 0.06, k) * (1.0 - ring * 0.25);
            return waterFlat(spot + vec3<f32>(0.0, 0.03, 0.0), corner, radius / 0.86, 0.0, k, 2.0, opacity, fract(sd.zw + ring * 0.37));
        }
        let life = 4.0;
        let t = age - 0.05 - sd.w * 0.15;
        if (t < 0.0 || t > life) { return waterHidden(); }
        let k = t / life;
        let reach = (0.4 + 2.2 * sd.y) * (0.5 + 0.8 * strength);
        let centre = spot + radial * reach * (0.55 + 0.45 * saturate(t * 1.2)) + vh * 0.1 * t + vec3<f32>(0.0, 0.02, 0.0);
        let size = (0.5 + 0.9 * sd.z) * (0.6 + 0.6 * strength) * (0.8 + 0.4 * k);
        let opacity = strength * smoothstep(0.0, 0.08, k) * pow(1.0 - k, 1.2) * 0.9;
        return waterFlat(centre, corner, size, sd.w * 6.2831853, k, 3.0, opacity, sd.xy);
    }
    if (vc.Car.w < 0.5) { return waterHidden(); }
    var fwdH: vec3<f32>;
    var rightH: vec3<f32>;
    var velH: vec3<f32>;
    var speed: f32;
    waterCar(&fwdH, &rightH, &velH, &speed);
    let sd = fract(seed + vec4<f32>(0.45, 0.15, 0.85, 0.55));
    let wake = vc.WLevel.z;
    var bow = vc.Car.xyz + fwdH * (vc.CarFwd.w + 0.3);
    bow.y = level;
    let halfTrack = vc.CarUp.w;
    let side = select(1.0, -1.0, sd.x < 0.5);
    if (kind == 4) {
        if (wake <= 0.0 || speed < 1.5) { return waterHidden(); }
        let life = 3.0;
        let age = fract(vc.Cam.w / life * (0.85 + 0.3 * sd.w) + sd.z);
        let t = age * life;
        let rear = sd.y < 0.3;
        let origin = select(bow, vec3<f32>(vc.Car.x, level, vc.Car.z) + fwdH * vc.CarRight.w, rear);
        let spread = select(side * (halfTrack * 0.8 + t * 0.45 * (0.5 + speed / 25.0)), (sd.x - 0.5) * halfTrack * 2.0 * (1.0 + t), rear);
        let centre = origin - velH * t + rightH * spread + vec3<f32>(0.0, 0.02, 0.0);
        let size = mix(0.45, 1.3, sqrt(age)) * (0.7 + 0.6 * sd.z);
        let opacity = wake * saturate((speed - 1.5) / 6.0) * pow(1.0 - age, 1.5) * smoothstep(0.0, 0.08, age) * 0.8;
        return waterFlat(centre, corner, size, sd.w * 6.2831853, age, 4.0, opacity, sd.xy);
    }
    if (kind == 5) {
        if (wake <= 0.0 || speed < 3.0) { return waterHidden(); }
        let life = 0.7;
        let age = fract(vc.Cam.w / life * (0.85 + 0.3 * sd.w) + sd.z);
        let t = age * life;
        let f = saturate(speed / 18.0);
        let v = rightH * side * (1.0 + 3.0 * sd.y) * f + vec3<f32>(0.0, (1.5 + 3.5 * sd.x) * f, 0.0) + velH * 0.4;
        var p = bow - velH * t + rightH * side * halfTrack * 0.8 + v * t;
        p.y -= 4.9 * t * t;
        if (p.y < level) { return waterHidden(); }
        let size = 0.03 + 0.04 * sd.w;
        return waterBillboard(p, corner, size, age, 0.0, wake * saturate((speed - 3.0) / 8.0) * (1.0 - age * 0.5), vec2<f32>(0.0));
    }
    let since = vc.WKind.z;
    if (since < 0.0 || vc.WLevel.w <= 0.0) { return waterHidden(); }
    let released = 2.5 * sd.z * sd.z;
    let age = since - released;
    if (age < 0.0 || age > 1.5) { return waterHidden(); }
    let local = vc.CarFwd.xyz * mix(vc.CarRight.w, vc.CarFwd.w, sd.x) + vc.CarRight.xyz * (sd.y - 0.5) * 2.2 * halfTrack + vc.CarUp.xyz * (-0.1 + 0.6 * sd.w);
    var p = vc.Car.xyz + local - vc.CarVel.xyz * age * 0.5;
    p.y -= 4.9 * age * age;
    let road = vc.Car.xyz + vc.CarUp.xyz * vc.CarVel.w;
    if (p.y < road.y) { return waterHidden(); }
    return waterBillboard(p, corner, 0.025 + 0.025 * sd.w, age, 0.0, vc.WLevel.w * (1.0 - age / 1.5) * (1.0 - since / 3.2), vec2<f32>(0.0));
}

// ---------------------------------------------------------------------------------------------------------------
// Clear water

// tmvs.hlsl:5690
fn causticLines(p: vec2<f32>, t: f32) -> f32 {
    var q = p;
    var v = 0.0;
    for (var k = 0; k < 3; k++) {
        let fi = f32(k);
        q += 0.55 * vec2<f32>(sin(q.y * 1.7 + t * 0.8 + fi * 1.9), cos(q.x * 1.4 - t * 0.7 + fi * 2.7));
        v += 1.0 - abs(sin(q.x * 1.3 + q.y * 0.9 + fi));
    }
    return pow(saturate(v * 0.3333), 3.0);
}

// tmvs.hlsl:5703
fn poolFloor(xz: vec2<f32>, footprint: f32) -> vec3<f32> {
    let f1 = saturate(1.0 - footprint * 11.0 * 0.5);
    let f2 = saturate(1.0 - footprint * 23.0 * 0.5);
    let v = 0.55 * noise2(xz * 0.9) + 0.3 * noise2(xz * 3.1 + 7.3) + 0.15 * mix(0.5, noise2(xz * 11.0 + 2.1), f1);
    let sand = mix(vec3<f32>(0.46, 0.40, 0.30), vec3<f32>(0.70, 0.63, 0.48), v);
    return sand * (0.8 + 0.4 * mix(0.5, noise2(xz * 23.0), f2));
}

// tmvs.hlsl:5713
fn gameWaterSoft(uv: vec2<f32>, game: vec3<f32>) -> vec3<f32> {
    var sum = game * 2.0;
    var n = 2.0;
    let rp = max(6.0, 0.012 * u.Screen.y);
    for (var k = 0; k < 8; k++) {
        let a = f32(k) * 1.5707963 + select(0.0, 0.7853982, k >= 4);
        let q = uv + vec2<f32>(cos(a), sin(a)) * select(rp, rp * 2.2, k >= 4) * u.Screen.zw;
        let w = select(0.0, 1.0, tex(s13, q).b > 0.5);
        sum += toLinear(tex(s0, q).rgb) * w;
        n += w;
    }
    return sum / n;
}

// tmvs.hlsl:5730
const WATER_ABSORB: vec3<f32> = vec3<f32>(0.36, 0.075, 0.045);
const WATER_SCATTER: vec3<f32> = vec3<f32>(0.025, 0.075, 0.11);

// tmvs.hlsl:5733
@fragment
fn PS_ClearWater(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let vpos = vpos_of(i.pos);
    let src = tex(s0, uv);
    if (tex(s13, uv).b < 0.5 || u.Water.z < 0.5) { return src; }
    let nd = tex(s1, uv);
    let clarity = pc.Pass0.x;
    let pools = u.Water.z > 1.5;
    let floorKnown = pc.Pass0.y > 0.5;
    let reach = saturate((350.0 - nd.w) / 120.0);
    let distant = saturate((nd.w - 150.0) / 250.0);
    let rd = viewToWorldDir(normalize(viewPosition(uv, 1.0)));
    let cam = cameraWorld();
    let world = worldPosition(viewPosition(uv, nd.w));
    var level: f32;
    waterLevelMatch(world, &level);
    let allow = 0.5 + nd.w / (abs(u.Proj.y) * u.Screen.y) * 1.5 + depthStepHeight(uv, nd.w) * 2.0;
    let onPlane = 1.0 - smoothstep(allow * 0.7, allow, abs(world.y - level));
    var blend = saturate(clarity * 2.0) * onPlane * mix(0.3, 1.0, reach);
    let steep = saturate((-rd.y - 0.17) / 0.4) * reach;
    blend = max(blend, onPlane * steep);
    let surf = waterSurface(rd, level, world);
    let dSurf = length(surf - cam);
    blend *= waterNear(dSurf);
    if (blend <= 0.0 || rd.y > -0.01) { return src; }
    let t = u.Proj2.z;

    let game = toLinear(src.rgb);
    var gameSoft: vec3<f32>;
    if (pools) { gameSoft = gameWaterSoft(uv, game); } else { gameSoft = game; }
    let lit = clamp(luma(gameSoft), 0.02, 1.2) * select(1.0, 0.5, pools);

    let footprint = nd.w / (abs(u.Proj.y) * 0.5 * u.Screen.y * max(abs(rd.y), 0.05));
    let slope = waveSlope(surf.xz, t, rd, dSurf) * (1.0 - distant) * (1.0 - saturate((footprint - 0.03) / 0.09));
    var colour: vec3<f32>;
    var foam = 0.0;
    var hue = 0.8;
    var zFloor: f32;
    if (floorKnown) { zFloor = linearDepth(tex(s2, uv).r); } else { zFloor = SKY_Z; }
    let floorW = worldPosition(viewPosition(uv, min(zFloor, 1e4)));
    if (zFloor < SKY_Z && floorW.y < level - 0.05) {
        let path = max(length(floorW - cam) - dSurf, 0.0);
        let below = clamp(level - floorW.y, 0.0, 8.0);
        let shiftV = worldToViewDir(vec3<f32>(slope.x, 0.0, slope.y) * (-0.25 * min(path, 4.0)));
        let zs = worldToViewDir(surf - cam).z;
        var uvF = uv + shiftV.xy * vec2<f32>(0.5 * u.Proj.x, -0.5 * u.Proj.y) / max(zs, 0.5);
        if (tex(s13, uvF).b < 0.5 || linearDepth(tex(s2, uvF).r) < zs) { uvF = uv; }
        var floorCol = toLinear(tex(s3, uvF).rgb);
        floorCol *= 1.0 + causticLines(floorW.xz, t) * 0.8 * u.SunWorld.w * exp(-0.3 * below) * (1.0 - distant);
        let k = WATER_ABSORB * mix(1.5, 0.5, clarity);
        let through = exp(-k * (path + below));
        colour = floorCol * through + WATER_SCATTER * lit * 2.2 * (1.0 - through.g);
        colour = mix(floorCol, colour, saturate(path / 0.3));
        hue = 0.35;
    } else {
        let turn = ign(vpos) * 1.0471976;
        var hit = vec3<f32>(0.0);
        if (reach > 0.0) {
            for (var ring = 0; ring < 3; ring++) {
                let radius = select(select(5.5, 2.4, ring == 1), 0.9, ring == 0);
                var count = 0.0;
                for (var k = 0; k < 6; k++) {
                    let a = turn + (f32(k) + f32(ring) * 0.5) * 1.0471976;
                    let qv = worldToViewDir(surf + vec3<f32>(cos(a), 0.0, sin(a)) * radius - cam);
                    if (qv.z < 0.3) { continue; }
                    let quv = projectToUV(qv);
                    if (any(quv < vec2<f32>(0.003)) || any(quv > vec2<f32>(0.997))) { continue; }
                    let zq = tex(s1, quv).w;
                    let yq = worldPosition(viewPosition(quv, zq)).y;
                    count += select(0.0, 1.0, zq < SKY_Z && yq > level + 0.3 && yq < level + 5.0);
                }
                hit[ring] = saturate(count / 3.0) * reach;
            }
        }
        let depth = 2.6 * (1.0 - 0.92 * hit.x) * (1.0 - 0.7 * hit.y) * (1.0 - 0.4 * hit.z) + 0.05;
        let refracted = refract(rd, normalize(vec3<f32>(-slope.x * 0.8, 1.0, -slope.y * 0.8)), 0.752);
        let cosT = max(-refracted.y, 0.25);
        let floorXZ = surf.xz + refracted.xz * (depth / cosT);
        let k = select(vec3<f32>(0.30, 0.06, 0.04), WATER_ABSORB, pools) * mix(1.5, 0.4, clarity);
        let through = exp(-k * 2.0 * depth / cosT);
        var bottom = select(vec3<f32>(0.42, 0.37, 0.28), vec3<f32>(0.40, 0.40, 0.38), pools);
        if (distant < 1.0) {
            var sand: vec3<f32>;
            if (pools) { sand = mix(0.85, 1.05, noise2(floorXZ * 0.4)) * vec3<f32>(0.42, 0.42, 0.40); } else { sand = poolFloor(floorXZ, footprint); }
            bottom = mix(sand, bottom, distant);
            bottom *= 1.0 + causticLines(floorXZ, t) * select(1.6, 0.8, pools) * u.SunWorld.w * exp(-0.18 * depth) * (1.0 - distant);
        }
        let deep = select(vec3<f32>(0.015, 0.13, 0.16), WATER_SCATTER * 1.6, pools);
        colour = (bottom * through * 1.5 + deep * (1.0 - through.g) * 2.4) * lit * 1.5;

        let lace = tex(s5, fract(surf.xz * 0.45 + vec2<f32>(t * 0.011, -t * 0.007))).g;
        foam = saturate(hit.x * (0.55 + 0.7 * lace) + hit.y * 0.25 * lace * lace) * select(1.0, 0.25, pools);
        colour = mix(colour, vec3<f32>(0.9, 0.95, 1.0) * lit * 1.7, foam * 0.8);
    }

    if (u.Sky.x > 0.5 && u.Sky.y > 0.0) {
        let gq = (surf.xz + t * vec2<f32>(0.06, 0.025)) / 3.0;
        let gc = floor(gq);
        let gh = hash12(gc);
        let gd = (gq - gc - 0.5 - (vec2<f32>(gh, hash12(gc + 7.1)) - 0.5) * 0.6) * 3.0;
        let gr = max(0.08, nd.w / (abs(u.Proj.y) * 0.5 * u.Screen.y));
        let along = normalize(rd.xz + 1e-5);
        let ga = dot(gd, along) * max(-rd.y, 0.05);
        let gx = dot(gd, vec2<f32>(-along.y, along.x));
        let twinkle = 0.5 + 0.5 * sin(t * 0.7 + gh * 60.0);
        let flat = 1.0 - saturate(-rd.y * 1.5);
        colour += step(0.97, gh) * exp(-(ga * ga + gx * gx) / (gr * gr)) * (0.08 / gr) * twinkle * twinkle * flat * flat *
                  smoothstep(40.0, 150.0, dSurf) * saturate(u.Sky2.y) * u.Sky.y * 18.0;
    }

    colour = mix(colour, luma(colour) * gameSoft / max(luma(gameSoft), 1e-4), hue * (1.0 - foam) * (1.0 - 0.45 * steep));
    if (pools) { colour = mix(vec3<f32>(luma(colour)), colour, 0.8); }
    let water = toSRGB(mix(gameSoft, colour, blend));
    return vec4<f32>(water, src.a);
}

// ---------------------------------------------------------------------------------------------------------------
// Under water

// tmvs.hlsl:5910
const UNDERWATER_TINT: vec3<f32> = vec3<f32>(0.16, 0.62, 0.66);

// tmvs.hlsl:5912
@fragment
fn PS_Underwater(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let c = tex(s0, uv).rgb;
    let nd = tex(s1, uv);
    let level = pc.Pass0.x;
    let cam = cameraWorld();
    let rd = viewToWorldDir(normalize(viewPosition(uv, 1.0)));
    let under = max(level - cam.y, 0.0);
    let skyA = tex(s4, vec2<f32>(0.5, 0.5)).rgb;
    let light = skyA + u.SunColor.rgb * u.SunColor.w * saturate(u.SunWorld.y + 0.2) * u.SunWorld.w * 0.4;
    var fog = UNDERWATER_TINT * 0.3 * light * exp(-WATER_ABSORB * under);
    fog *= mix(0.45, 1.3, saturate(rd.y * 0.5 + 0.5));
    let k = WATER_ABSORB * 0.8 + 0.02;
    let tSurf = select(1e6, under / rd.y, rd.y > 1e-3);
    let surfW = cam + rd * min(tSurf, 1e4);
    let slope = waveSlope(surfW.xz, u.Proj2.z, rd, min(tSurf, 1e4)) * 2.0;
    let n = normalize(vec3<f32>(-slope.x, 1.0, -slope.y));
    let cosI = saturate(dot(rd, n));
    let sinT2 = 1.7778 * (1.0 - cosI * cosI);
    let cosT = sqrt(saturate(1.0 - sinT2));
    let F = max(0.02 + 0.98 * pow(1.0 - cosT, 5.0), smoothstep(0.85, 1.0, sinT2));
    let mirrored = fog * 0.9;
    let sheet = pc.Pass0.y > 0.5 && nd.w < 0.35;
    var res: vec3<f32>;
    if (!sheet) {
        var dist: f32;
        if (nd.w >= SKY_Z) { dist = 1e6; } else { dist = length(worldPosition(viewPosition(uv, nd.w)) - cam); }
        var seen = c;
        var path = dist;
        if (dist > tSurf) {
            seen = mix(c, mirrored, F);
            path = tSurf;
        }
        let T = exp(-k * path);
        res = seen * T + fog * (1.0 - T);
    } else {
        let tint = UNDERWATER_TINT / luma(UNDERWATER_TINT);
        let lum = luma(c);
        res = lum * mix(vec3<f32>(1.0, 1.0, 1.0), tint, 0.75) * 0.9 + max(c - 0.8, vec3<f32>(0.0));
        let T = exp(-k * min(tSurf, 1e3));
        let up = mix(skyA * 1.4, mirrored, F) * T + fog * (1.0 - T);
        res = mix(res, up + max(c - 0.8, vec3<f32>(0.0)), saturate(rd.y * 3.0));
    }
    return vec4<f32>(res, 1.0);
}
