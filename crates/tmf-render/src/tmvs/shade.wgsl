// TMVS shading passes (tmvs.hlsl:284-973): height map, long and caster shadows, light grid, volumetric light,
// AO + sun shadow, bilateral blur, GI and the temporal passes. Needs common.wgsl.
// Sampling: slots TMVS binds with point filtering (pipeline.cpp `bind(..., false)`) are read with `texp`
// (D3D9 point sampling, also legal on the unfilterable R32F/RG32F/depth maps); slots it binds filtered use `tex`.

// --- kSplatVS (pipeline.cpp:860-945): vertex constants c1..c8 ---
struct SplatRegs {
    Proj: vec4<f32>,  // c1: P00, P11, P20, P21
    V0: vec4<f32>,    // c2: view -> world rows, camera position in w
    V1: vec4<f32>,    // c3
    V2: vec4<f32>,    // c4
    Map: vec4<f32>,   // c5: map corner x, z, 1 / world size, camera height
    Half: vec4<f32>,  // c6: (-1 / map size, 1 / map size)
    Texel: vec4<f32>, // c7: full-res texel size of the depth (x, y)
    Mode: vec4<f32>,  // c8: x 1 = undersides, y max depth, z 1 = keep the car out
}

@group(2) @binding(0) var<uniform> cs: SplatRegs;

struct SplatOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) data: vec2<f32>,
}

// pipeline.cpp:873 (s_depth = the linear depth, R32F, point: lin_z)
fn worldAt(uv: vec2<f32>, z: ptr<function, f32>) -> vec3<f32> {
    *z = texp(lin_z, uv).r;
    // Without kSplatVS's D3D9 half-pixel shift (see uvToNdc).
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let v = vec3<f32>((ndc.x - cs.Proj.z) * *z / cs.Proj.x, (ndc.y - cs.Proj.w) * *z / cs.Proj.y, *z);
    return vec3<f32>(cs.V0.w, cs.V1.w, cs.V2.w) + v.x * cs.V0.xyz + v.y * cs.V1.xyz + v.z * cs.V2.xyz;
}

// pipeline.cpp:880
fn groundAt(uv: vec2<f32>) -> f32 {
    var zz: f32;
    let g = worldAt(uv, &zz);
    return select(1e5, g.y, zz > 0.3 && zz < 24.0);
}

const SPLAT_CORNERS = array<vec2<f32>, 6>(
    vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(-1.0, 1.0),
    vec2<f32>(-1.0, 1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0));

// pipeline.cpp:885 `main`. One instance per splat point (instance-rate `uv`, Float32x2), six vertices each:
// wgpu has no PSIZE, so each point is drawn as the size x size pixel square D3D9 rasterizes for it.
// The D3D9 half-texel shift of the map (c_Half.xy on o.pos) is dropped: wgpu pixel centres lie at +0.5.
@vertex
fn vs_splat(@builtin(vertex_index) corner: u32, @location(0) uv: vec2<f32>) -> SplatOut {
    var o: SplatOut;
    var z: f32;
    let w = worldAt(uv, &z);
    let m = (w.xz - cs.Map.xy) * cs.Map.z;
    var valid = z > 0.3 && z < cs.Mode.y && all(m > vec2<f32>(0.0)) && all(m < vec2<f32>(1.0));
    if (valid && cs.Mode.x > 0.5) {
        var zx: f32;
        var zy: f32;
        let wx = worldAt(uv + vec2<f32>(cs.Texel.x * 2.0, 0.0), &zx);
        let wy = worldAt(uv + vec2<f32>(0.0, cs.Texel.y * 2.0), &zy);
        let n = cross(wx - w, wy - w);
        let tol = 0.03 * z + 0.05;
        valid = n.y < -0.7 * length(n) && abs(zx - z) < tol && abs(zy - z) < tol;
    }
    let road = min(min(groundAt(vec2<f32>(0.3, 0.92)), groundAt(vec2<f32>(0.7, 0.92))), groundAt(vec2<f32>(0.5, 0.99)));
    let carHeight = road > 1e4 || (w.y > road + 0.35 && w.y < road + 2.2);
    if (cs.Mode.z > 0.5 && z < 16.0 && uv.x > 0.25 && uv.x < 0.75 && uv.y > 0.35 && carHeight) { valid = false; }
    let z0 = texp(lin_z, vec2<f32>(0.5, 0.6)).r;
    let z1 = texp(lin_z, vec2<f32>(0.5, 0.65)).r;
    let z2 = texp(lin_z, vec2<f32>(0.5, 0.7)).r;
    let cz = min(z0, min(z1, z2));
    let fwd = cs.V2.xyz;
    if (valid && cs.Mode.z > 0.5 && cz > 1.5 && cz < 16.0 && abs(fwd.y) < 0.45) {
        let cy = select(select(0.7, 0.65, cz == z1), 0.6, cz == z0);
        let cv = vec3<f32>((0.0 - cs.Proj.z) * cz / cs.Proj.x, (1.0 - cy * 2.0 - cs.Proj.w) * cz / cs.Proj.y, cz);
        let tail = vec3<f32>(cs.V0.w, cs.V1.w, cs.V2.w) + cv.x * cs.V0.xyz + cv.y * cs.V1.xyz + cv.z * cs.V2.xyz;
        let f = normalize(vec3<f32>(fwd.x, 0.0, fwd.z) + 1e-5);
        let d = w - (tail + f * 1.6);
        if (tail.y > road + 0.2 && abs(dot(d, f)) < 3.0 && abs(dot(d, vec3<f32>(f.z, 0.0, -f.x))) < 1.6 && d.y > -0.25 && d.y < 2.0) { valid = false; }
    }
    if (valid) {
        o.pos = vec4<f32>(m.x * 2.0 - 1.0, 1.0 - m.y * 2.0, saturate(0.5 - (w.y - cs.Map.w) / 1000.0), 1.0);
    } else {
        o.pos = vec4<f32>(-10.0, -10.0, 0.0, 1.0);
    }
    o.data = vec2<f32>(w.y + 10000.0, 0.0);
    var size = 1.0;
    if (valid && cs.Mode.x < 0.5 && z > 25.0) {
        var zn: f32;
        let wn = worldAt(uv + vec2<f32>(0.0, cs.Texel.y * 5.0), &zn);
        let gap = length(wn.xz - w.xz) * cs.Map.z / cs.Half.y;
        if (abs(wn.y - w.y) < 0.15 * gap / (cs.Map.z / cs.Half.y) + 0.3) { size = clamp(gap, 1.0, 6.0); }
    }
    // Half the point's size in NDC: one map pixel is 2 * c_Half.y.
    o.pos = vec4<f32>(o.pos.xy + SPLAT_CORNERS[corner] * size * cs.Half.y, o.pos.z, o.pos.w);
    return o;
}

// tmvs.hlsl:292 (s2, the linear depth, is lin_z)
@fragment
fn PS_HeightMerge(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let puv = uv + pc.Pass0.xy;
    var previous: f32;
    if (pc.Pass0.z > 0.5 || any(puv < vec2<f32>(0.0)) || any(puv > vec2<f32>(1.0))) {
        previous = 0.0;
    } else {
        previous = texp(s0, puv).r;
    }
    var seen = texp(s1, uv).r;
    if (seen <= 0.0) {
        let t = pc.Pass1.x;
        let l = texp(s1, uv - vec2<f32>(t, 0.0)).r;
        let r = texp(s1, uv + vec2<f32>(t, 0.0)).r;
        let u = texp(s1, uv - vec2<f32>(0.0, t)).r;
        let d = texp(s1, uv + vec2<f32>(0.0, t)).r;
        let fillX = select(0.0, min(l, r), l > 0.0 && r > 0.0 && abs(l - r) < 0.5);
        let fillY = select(0.0, min(u, d), u > 0.0 && d > 0.0 && abs(u - d) < 0.5);
        seen = max(fillX, fillY);
    }
    if (seen <= 0.0) { return vec4<f32>(previous, 0.0, 0.0, 1.0); }
    let drop = previous - seen;
    if (previous <= 0.0 || drop <= 0.5) { return vec4<f32>(seen, 0.0, 0.0, 1.0); }
    if (pc.Pass0.w <= 0.0) { return vec4<f32>(previous, 0.0, 0.0, 1.0); }
    let top = vec3<f32>(pc.Pass1.y + uv.x * pc.Pass1.w, previous - 10000.0, pc.Pass1.z + uv.y * pc.Pass1.w);
    let h = pc.Pass1.x * pc.Pass1.w * 0.5;
    var past = true;
    for (var k = 0; k < 5; k++) {
        let o = select(select(select(select(vec2<f32>(0.0, -h), vec2<f32>(0.0, h), k == 3), vec2<f32>(-h, 0.0), k == 2),
                              vec2<f32>(h, 0.0), k == 1), vec2<f32>(0.0, 0.0), k == 0);
        let v = worldToViewDir(top + vec3<f32>(o.x, 0.0, o.y) - cameraWorld());
        let suv = projectToUV(v);
        let inView = v.z > 0.5 && all(suv > vec2<f32>(0.0)) && all(suv < vec2<f32>(1.0));
        past = past && inView && texp(lin_z, suv).r > v.z + max(1.0, 0.03 * v.z);
    }
    return vec4<f32>(select(previous, max(seen, previous - pc.Pass0.w * 3.0), past), 0.0, 0.0, 1.0);
}

// tmvs.hlsl:334
@fragment
fn PS_HeightSplat(i: SplatOut) -> @location(0) vec4<f32> {
    let data = i.data;
    return vec4<f32>(data.x, 0.0, 0.0, 1.0);
}

// tmvs.hlsl:341 (s2 = height map, filtered where the GPU can: pipeline.cpp:3530 m_heightFilter)
fn longShadow(pView: vec3<f32>, nView: vec3<f32>, noise: f32, jitter: vec2<f32>) -> f32 {
    let sun = u.SunWorld.xyz;
    if (sun.y < 0.02) { return 0.0; }
    var origin = worldPosition(pView) + viewToWorldDir(nView) * 0.2;
    origin = vec3<f32>(origin.x + (jitter.x - 0.5) * 0.7, origin.y, origin.z + (jitter.y - 0.5) * 0.7);
    let range = u.HeightMap.w;
    let steps = u.Quality.w;
    var occlusion = 0.0;
    for (var i = 0; i < i32(steps); i++) {
        var t = (f32(i) + noise) / steps;
        t = t * t * range + 0.7;
        let q = origin + sun * t;
        let m = (q.xz - u.HeightMap.xy) / u.HeightMap.z;
        if (any(m < vec2<f32>(0.0)) || any(m > vec2<f32>(1.0))) { break; }
        let h = tex(s2, m).r;
        if (h > 0.0) {
            let above = h - 10000.0 - q.y - (0.35 + t * (0.012 + 0.02 * saturate(1.0 - sun.y * 3.0)));
            occlusion = max(occlusion, saturate(above / (0.3 + t * 0.04)));
            if (occlusion > 0.99) { break; }
        }
    }
    return occlusion;
}

// tmvs.hlsl:384 (`map` is an INTZ caster map, point: texp; `w` is a parameter, so it is copied to a var)
fn casterTaps(map: texture_2d<f32>, ru: vec4<f32>, rv: vec4<f32>, rd: vec4<f32>, prm: vec4<f32>, w_in: vec4<f32>, jitter: vec2<f32>,
              nWorld: vec3<f32>, slack: f32, footX: vec3<f32>, footY: vec3<f32>) -> f32 {
    var w = w_in;
    let texelM = max(prm.y / max(length(ru.xyz), 1e-6), prm.z / max(length(rv.xyz), 1e-6));
    let au = normalize(ru.xyz);
    let av = normalize(rv.xyz);
    let stretch = max(prm.y / max(length(ru.xyz), 1e-6) / max(sqrt(saturate(1.0 - dot(au, nWorld) * dot(au, nWorld))), 0.02),
                      prm.z / max(length(rv.xyz), 1e-6) / max(sqrt(saturate(1.0 - dot(av, nWorld) * dot(av, nWorld))), 0.02));
    let filterNew = u.ShadowFilter.x > 0.5;
    let keep = select(1.0, 1.0 - smoothstep(4.0, 8.0, stretch), filterNew);
    w = vec4<f32>(w.xyz + nWorld * (texelM * 1.5 * slack * select(0.0, 1.0, filterNew)), w.w);
    let uv = vec2<f32>(dot(w, ru), dot(w, rv));
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) { return -1.0; }
    if (keep <= 0.0) { return 0.0; }
    let d = dot(w, rd) - prm.w - prm.y / max(length(ru.xyz), 1e-6) * length(rd.xyz);
    if (d > 1.0) { return -1.0; }
    let t = prm.yz;
    if (u.Temporal.x < 0.5 && filterNew) {
        let cellT = uv / t - 0.5;
        let ax = abs(vec2<f32>(dot(footX, ru.xyz), dot(footX, rv.xyz)) / t);
        let ay = abs(vec2<f32>(dot(footY, ru.xyz), dot(footY, rv.xyz)) / t);
        let spread2 = clamp(max(ax, ay), vec2<f32>(1.0), vec2<f32>(4.0));
        let spread = max(spread2.x, spread2.y);
        if (spread > 1.01) {
            let dd = d - (spread - 1.0) * prm.w;
            var sumS = 0.0;
            for (var j = 0; j < 4; j++) {
                for (var i = 0; i < 4; i++) {
                    let o = vec2<f32>(f32(i), f32(j)) - 1.5;
                    let q = floor(cellT + o * spread2) + 0.5;
                    let a = 2.0 - abs(o);
                    sumS += select(0.0, 1.0, texp(map, q * t).r < dd) * a.x * a.y;
                }
            }
            return sumS / 16.0 * keep;
        }
        let baseT = floor(cellT) - 1.0;
        var sum = 0.0;
        var wsum = 0.0;
        for (var j = 0; j < 4; j++) {
            for (var i = 0; i < 4; i++) {
                let k = baseT + vec2<f32>(f32(i), f32(j));
                let a = saturate(1.5 - abs(k - cellT));
                let wt = a.x * a.y;
                sum += select(0.0, 1.0, texp(map, (k + 0.5) * t).r < d) * wt;
                wsum += wt;
            }
        }
        return sum / max(wsum, 1e-4) * keep;
    }
    let cell = uv / t - 0.5 + (jitter - 0.5);
    let f = fract(cell);
    let c = (floor(cell) + 0.5) * t;
    let s00 = select(0.0, 1.0, texp(map, c).r < d);
    let s10 = select(0.0, 1.0, texp(map, c + vec2<f32>(t.x, 0.0)).r < d);
    let s01 = select(0.0, 1.0, texp(map, c + vec2<f32>(0.0, t.y)).r < d);
    let s11 = select(0.0, 1.0, texp(map, c + t).r < d);
    return mix(mix(s00, s10, f.x), mix(s01, s11, f.x), f.y) * keep;
}

// tmvs.hlsl:455
fn casterShadow(pView: vec3<f32>, nView: vec3<f32>, jitter: vec2<f32>, car: f32, grass: f32, footX: vec3<f32>, footY: vec3<f32>) -> f32 {
    let nWorld = mix(viewToWorldDir(nView), vec3<f32>(0.0, 1.0, 0.0), grass);
    let r = 0.1 + 0.002 * pView.z;
    let ndl = saturate(dot(nWorld, u.SunWorld.xyz));
    let w = vec4<f32>(worldPosition(pView) + nWorld * r * (2.0 - ndl) + u.SunWorld.xyz * (r * 2.0 + car * 1.5), 1.0);
    let slack = sqrt(saturate(1.0 - ndl * ndl));
    var s = -1.0;
    if (u.Casters.x > 0.5) { s = casterTaps(s3, u.CasterU, u.CasterV, u.CasterD, u.Casters, w, jitter, nWorld, slack, footX, footY); }
    if (u.Far.x > 0.5 && u.ShadowFilter.x < 0.5) {
        if (s < 0.0) { s = casterTaps(s4, u.FarU, u.FarV, u.FarD, u.Far, w, jitter, nWorld, slack, footX, footY); }
    } else if (u.Far.x > 0.5) {
        var fade = 0.0;
        if (s >= 0.0) {
            let nuv = vec2<f32>(dot(w, u.CasterU), dot(w, u.CasterV));
            let e = min(nuv, 1.0 - nuv);
            fade = saturate(min(e.x, e.y) * 20.0);
        }
        if (fade < 1.0) {
            let f = casterTaps(s4, u.FarU, u.FarV, u.FarD, u.Far, w, jitter, nWorld, slack, footX, footY);
            if (f >= 0.0) { s = select(f, mix(f, s, fade), s >= 0.0); }
        }
    }
    return s;
}

// tmvs.hlsl:489
fn casterLit(world: vec3<f32>) -> f32 {
    let w = vec4<f32>(world, 1.0);
    var uv = vec2<f32>(dot(w, u.CasterU), dot(w, u.CasterV));
    if (u.Casters.x > 0.5 && all(uv > vec2<f32>(0.0)) && all(uv < vec2<f32>(1.0))) {
        return select(1.0, 0.0, texp(s3, uv).r < dot(w, u.CasterD) - u.Casters.w);
    }
    uv = vec2<f32>(dot(w, u.FarU), dot(w, u.FarV));
    if (u.Far.x > 0.5 && all(uv > vec2<f32>(0.0)) && all(uv < vec2<f32>(1.0))) {
        return select(1.0, 0.0, texp(s4, uv).r < dot(w, u.FarD) - u.Far.w);
    }
    return -1.0;
}

// tmvs.hlsl:505 (s2 = light grid, RG32F, filtered where the GPU can: pipeline.cpp:3528 m_lightGridFilter)
fn longShadowGrid(pView: vec3<f32>, nView: vec3<f32>) -> f32 {
    let sun = u.SunWorld.xyz;
    if (sun.y < 0.02) { return 0.0; }
    let nWorld = viewToWorldDir(nView);
    let floor01 = smoothstep(0.6, 0.95, abs(nWorld.y));
    let origin = worldPosition(pView) + nWorld * 0.2 + vec3<f32>(nWorld.x, 0.0, nWorld.z) * (1.6 * (1.0 - floor01)) / u.LightGrid2.x / 1024.0;
    let t0 = 0.7;
    let q = origin + sun * t0;
    let along = vec2<f32>(dot(q.xz, u.LightGrid.xy), dot(q.xz, vec2<f32>(-u.LightGrid.y, u.LightGrid.x)));
    let uv = (along - u.LightGrid.zw) * u.LightGrid2.x;
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) { return 0.0; }
    let caster = tex(s2, uv).rg;
    let t = t0 + max(caster.g, 0.0) / u.LightGrid2.y;
    let width = (0.3 + t * 0.04) * u.LightGrid2.x;
    let level = q.y + 0.35 + pView.z * 0.004 + t0 * u.LightGrid2.z + 10000.0;
    let cell3 = 3.0 / u.LightGrid2.x / 1024.0;
    let own = cell3 * (1.0 + pView.z / 120.0);
    var occlusion = 0.0;
    for (var k = 0; k < 4; k++) {
        let c = tex(s2, vec2<f32>(uv.x, uv.y + (f32(k) - 1.5) * 0.5 * width)).rg;
        let tc = t0 + c.g / u.LightGrid2.y;
        let lv = level + floor01 * (0.6 * saturate(1.0 - (tc - t0) / (cell3 * 0.667)) + tc * 0.03);
        if (c.r > 5000.0) {
            occlusion += saturate((c.r - lv) / (0.3 + tc * 0.04)) * saturate((u.LightGrid2.w - tc) * 5.0 / u.LightGrid2.w) *
                         mix(saturate((tc - t0) / own - 1.0), saturate((tc - t0) / (cell3 * pView.z / 60.0 + 1e-3) - 1.0), floor01);
        }
    }
    return occlusion * 0.25;
}

// tmvs.hlsl:564 (s0 = height map, R32F, point)
@fragment
fn PS_LightGridInit(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let a = u.LightGrid.zw + uv / u.LightGrid2.x;
    let xz = a.x * u.LightGrid.xy + a.y * vec2<f32>(-u.LightGrid.y, u.LightGrid.x);
    let m = (xz - u.HeightMap.xy) / u.HeightMap.z;
    if (any(m < vec2<f32>(0.0)) || any(m > vec2<f32>(1.0))) { return vec4<f32>(0.0); }
    let t = pc.Pass0.x;
    let h = max(max(texp(s0, m + vec2<f32>(-t, -t)).r, texp(s0, m + vec2<f32>(t, -t)).r),
                max(texp(s0, m + vec2<f32>(-t, t)).r, texp(s0, m + vec2<f32>(t, t)).r));
    return vec4<f32>(h, 0.0, 0.0, 1.0);
}

// tmvs.hlsl:579 (s0 = previous sweep, RG32F, point)
@fragment
fn PS_LightGridSweep(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    var best = texp(s0, uv).rg;
    for (var j = 0; j < 3; j++) {
        let o = select(select(pc.Pass0.z, pc.Pass0.y, j == 1), pc.Pass0.x, j == 0);
        let v = texp(s0, vec2<f32>(uv.x + o, uv.y)).rg;
        let s = v.r - o * pc.Pass0.w;
        if (uv.x + o < 1.0 && v.r > 0.0 && s > best.r) { best = vec2<f32>(s, v.g + o * pc.Pass1.x); }
    }
    return vec4<f32>(best, 0.0, 1.0);
}

// tmvs.hlsl:597 (s0 = height map, R32F, point)
@fragment
fn PS_ShadowHeight(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let sun = u.SunWorld.xyz;
    let hl = length(sun.xz);
    if (sun.y < 0.02 || hl < 1e-3) { return vec4<f32>(0.0); }
    let dir = sun.xz / hl / u.HeightMap.z;
    let slope = sun.y / hl;
    var best = 0.0;
    for (var i = 0; i < 40; i++) {
        let d = pow((f32(i) + 0.5) / 40.0, 1.5) * 160.0;
        let m = uv + dir * d;
        if (any(m < vec2<f32>(0.0)) || any(m > vec2<f32>(1.0))) { break; }
        let h = texp(s0, m).r;
        if (h > 0.0) { best = max(best, h - d * slope); }
    }
    return vec4<f32>(best, 0.0, 0.0, 1.0);
}

// tmvs.hlsl:617 (s0 half normal/depth and s1 shadow height map R32F: point)
@fragment
fn PS_Volumetric(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let vpos = vpos_of(i.pos);
    let z = texp(s0, uv).w;
    let rdView = normalize(viewPosition(uv, 1.0));
    let dist = select(z / max(rdView.z, 1e-3), 1e6, z >= SKY_Z);
    let range = min(dist, u.Volume.y);
    let rd = viewToWorldDir(rdView);
    let cam = cameraWorld();
    let steps = pc.Pass0.x;
    let noise = ign(vpos);
    let falloff = max(u.Atmo.y * 0.012, 1e-4);
    var lit = 0.0;
    var total = 0.0;
    var prev = 0.0;
    for (var i = 0; i < i32(steps); i++) {
        let f = (f32(i) + noise) / steps;
        let t = f * f * range;
        let dt = t - prev;
        prev = t;
        let p = cam + rd * t;
        var l = -1.0;
        if (u.Casters.x > 0.5 || u.Far.x > 0.5) { l = casterLit(p); }
        if (l < 0.0) {
            let m = (p.xz - u.HeightMap.xy) / u.HeightMap.z;
            var sh = 0.0;
            if (!(any(m < vec2<f32>(0.0)) || any(m > vec2<f32>(1.0)))) { sh = texp(s1, m).r; }
            l = select(1.0, saturate((p.y - (sh - 10000.0)) * 0.7 + 0.5), sh > 0.0);
        }
        let w = dt * exp(-max(p.y - cam.y, 0.0) * falloff);
        lit += l * w;
        total += w;
    }
    let rest = max(range - prev, 0.0);
    lit += rest;
    total += rest;
    return vec4<f32>(select(1.0, lit / total, total > 0.0), lit / u.Volume.y, 0.0, 1.0);
}

// tmvs.hlsl:656 (s10 = the half-res march, bound filtered: pipeline.cpp:3883)
fn volumetricLight(uv: vec2<f32>, rd: vec3<f32>, daylight: f32) -> vec4<f32> {
    if (u.Volume.x <= 0.0) { return vec4<f32>(0.0, 0.0, 0.0, 1.0); }
    let o = u.Screen.zw * 2.0;
    let v = (tex(s10, uv + vec2<f32>(-o.x, -o.y)).rg + tex(s10, uv + vec2<f32>(o.x, -o.y)).rg +
             tex(s10, uv + vec2<f32>(-o.x, o.y)).rg + tex(s10, uv + o).rg) * 0.25;
    let mu = dot(rd, u.SunWorld.xyz);
    let phase = henyeyGreenstein(mu, 0.6) * 0.6 + 0.05;
    let haze = 1.0 - exp(-v.y * u.Volume.y * (u.Atmo.x * 0.0009 + 0.0015) * 3.0);
    let shaft = u.SunColor.rgb * daylight * phase * haze * u.Volume.x;
    return vec4<f32>(shaft, mix(1.0, v.x, saturate(u.Volume.x)));
}

// tmvs.hlsl:677 (s0 half n/d, s1 full n/d, s3/s4 caster maps, s5 materials: point; s2 see longShadow/longShadowGrid)
@fragment
fn PS_OcclusionShadow(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let vpos = vpos_of(i.pos);
    let nd = texp(s0, uv);
    if (nd.w >= SKY_Z) { return vec4<f32>(1.0, 1.0, 1.0, 1.0); }
    var matG = 0.0;
    if (u.Mat.x > 0.5) { matG = texp(s5, uv).g; }
    let car = saturate(matG * 2.0 - 1.0);
    let grass = select(0.0, 1.0, u.Mat.x > 0.5 && u.ShadowFilter.x > 0.5 && abs(matG - 0.251) < 0.03);
    let p = viewPosition(uv, nd.w);
    let n = nd.xyz;
    let nS = select(n, worldToViewDir(vec3<f32>(0.0, 1.0, 0.0)), grass > 0.5);
    let noise = ign(vpos);
    let noise2 = select(ign(vpos + vec2<f32>(47.0, 17.0)), fract(hash12(vpos + 17.31) + u.Temporal.z * 0.618034), u.Temporal.x > 0.5);

    let radius = u.Light.y;
    let projScale = abs(u.Proj.y) * 0.5 * u.Screen.y * 0.5;
    let radiusPx = clamp(radius * projScale / p.z, 3.0, u.Screen.y * 0.1);
    var occlusion = 0.0;
    let AO_SAMPLES = u.Quality.x;
    let angle = noise * 2.0 * PI;
    for (var i = 0; i < i32(AO_SAMPLES); i++) {
        let t = (f32(i) + noise2) / AO_SAMPLES;
        let a = angle + t * 9.0 * 2.0 * PI;
        let suv = uv + vec2<f32>(cos(a), sin(a)) * (radiusPx * t + 1.0) * u.Screen.zw * 2.0;
        let v = viewPosition(suv, texp(s0, suv).w) - p;
        let vv = dot(v, v);
        let cosine = dot(v, nS) * inverseSqrt(vv + 1e-6);
        let minDist = 0.01 * p.z;
        var occ = saturate(cosine - 0.12) * saturate(1.0 - vv / (radius * radius)) * saturate(vv / (minDist * minDist) - 1.0);
        if (grass > 0.5 && occ > 0.0) { occ *= select(1.0, 0.0, abs(texp(s5, suv).g - 0.251) < 0.03); }
        occlusion += occ;
    }
    var ao = saturate(1.0 - occlusion * 2.2 / AO_SAMPLES);
    ao = ao * ao;
    ao = mix(1.0, ao, saturate(1.5 - p.z / (250.0 * u.Water.w)));
    ao = mix(ao, 1.0, car);

    var sunVis = 1.0;
    let l = u.SunView.xyz;
    let ndl = dot(nS, l);
    if (u.SunView.w > 0.5 && ndl > 0.0 && u.Light.z > 0.0) {
        let STEPS = u.Quality.y;
        let maxLen = u.Light.w;
        let origin = p + nS * (0.02 + p.z * 0.003);
        var hit = 0.0;
        for (var s = 0; s < i32(STEPS); s++) {
            var t = (f32(s) + noise) / STEPS;
            t = t * t * maxLen + 0.08;
            let q = origin + l * t;
            if (q.z <= 0.21) { break; }
            let quv = projectToUV(q);
            if (any(quv < vec2<f32>(0.0)) || any(quv > vec2<f32>(1.0))) { break; }
            let sceneZ = texp(s1, quv).w;
            let delta = q.z - sceneZ;
            if (delta > 0.02 + q.z * 0.004 && delta < 0.3 + t * 0.12 &&
                (grass < 0.5 || abs(texp(s5, quv).g - 0.251) >= 0.03)) {
                let edge = min(min(quv.x, 1.0 - quv.x), min(quv.y, 1.0 - quv.y));
                hit = saturate(edge * 20.0);
                break;
            }
        }
        hit *= saturate(ndl * 6.0) * (1.0 - car);
        sunVis = 1.0 - hit * saturate(1.5 - p.z / (300.0 * u.Water.w));
    }
    var longVis = 1.0;
    if (u.Temporal.w > 0.0 && u.SunView.w > 0.5 && ndl > -0.25) {
        let jitter = vec2<f32>(noise2, fract(noise2 * 13.71 + noise));
        let v0 = viewPosition(uv, 1.0);
        let vx = viewPosition(uv + vec2<f32>(u.Screen.z * 2.0, 0.0), 1.0) - v0;
        let vy = viewPosition(uv + vec2<f32>(0.0, u.Screen.w * 2.0), 1.0) - v0;
        var nv = dot(nS, v0);
        nv = select(1.0, -1.0, nv < 0.0) * max(abs(nv), 0.25 * length(v0));
        let footX = viewToWorldDir((vx * nv - v0 * dot(nS, vx)) * (p.z / nv));
        let footY = viewToWorldDir((vy * nv - v0 * dot(nS, vy)) * (p.z / nv));
        var casters = -1.0;
        if (u.Casters.x > 0.5 || u.Far.x > 0.5) { casters = casterShadow(p, n, jitter, car, grass, footX, footY); }
        var occluded: f32;
        if (casters >= 0.0) {
            occluded = casters;
        } else if (u.LightGrid2.w > 0.5) {
            occluded = longShadowGrid(p, nS);
        } else {
            occluded = longShadow(p, nS, fract(noise + 0.5), jitter);
        }
        longVis = 1.0 - occluded * u.Temporal.w;
        sunVis = min(sunVis, longVis);
    }
    if (u.ShadowFilter.x > 0.5 && u.SunView.w > 0.5) {
        let nW = viewToWorldDir(nS);
        let floorUp = smoothstep(0.75, 0.92, nW.y);
        let strength = mix(smoothstep(0.02, 0.3, dot(nS, u.SunView.xyz)), saturate(u.SunWorld.y * 4.0), floorUp);
        sunVis = 1.0 - (1.0 - sunVis) * strength;
        longVis = 1.0 - (1.0 - longVis) * strength;
    }
    return vec4<f32>(ao, sunVis, longVis, 1.0);
}

// tmvs.hlsl:805 (s0 and s1 point)
@fragment
fn PS_BilateralBlur(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let centerND = texp(s1, uv);
    var sum = vec3<f32>(0.0);
    var wsum = 0.0;
    for (var i = -4; i <= 4; i++) {
        let suv = uv + pc.Pass0.xy * f32(i);
        let nd = texp(s1, suv);
        var w = exp(f32(-i * i) / 10.0);
        w *= exp(-abs(nd.w - centerND.w) / (0.02 * centerND.w + 0.05));
        // Past 120 m the exponent is 0: D3D9 gives 0^0 = 1, pow here gives NaN.
        let e = 4.0 * saturate(1.0 - centerND.w / 120.0);
        w *= select(pow(saturate(dot(nd.xyz, centerND.xyz)), e), 1.0, e <= 0.0) + 0.001;
        sum += texp(s0, suv).rgb * w;
        wsum += w;
    }
    return vec4<f32>(sum / max(wsum, 1e-4), 1.0);
}

// tmvs.hlsl:831 (s0 half n/d point; s1 scene colour filtered)
@fragment
fn PS_GI(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let vpos = vpos_of(i.pos);
    let nd = texp(s0, uv);
    if (nd.w >= SKY_Z) { return vec4<f32>(0.0); }
    let p = viewPosition(uv, nd.w);
    let n = nd.xyz;
    let seed = vpos + pc.Pass0.z * 5.588238;
    let noise = fract(52.9829189 * fract(dot(seed, vec2<f32>(0.06711056, 0.00583715))));
    let seed2 = vpos.yx + vec2<f32>(23.0, 61.0) + pc.Pass0.z * 3.141593;
    let noise2 = select(fract(hash12(vpos + 41.7) + pc.Pass0.z * 0.618034),
                        fract(52.9829189 * fract(dot(seed2, vec2<f32>(0.06711056, 0.00583715)))), pc.Pass0.w > 0.5);
    let radius = pc.Pass0.y;
    let projScale = abs(u.Proj.y) * 0.5 * u.Screen.y * 0.25;
    let radiusPx = clamp(radius * projScale / p.z, 2.0, u.Screen.y * 0.08);
    let samples = pc.Pass0.x;
    var sum = vec3<f32>(0.0);
    let angle = noise * 2.0 * PI;
    for (var i = 0; i < i32(samples); i++) {
        let t = (f32(i) + noise2) / samples;
        let a = angle + t * 7.0 * 2.0 * PI;
        let suv = uv + vec2<f32>(cos(a), sin(a)) * (radiusPx * sqrt(t) + 1.0) * u.Screen.zw * 4.0;
        if (any(suv < vec2<f32>(0.0)) || any(suv > vec2<f32>(1.0))) { continue; }
        let snd = texp(s0, suv);
        if (snd.w >= SKY_Z) { continue; }
        let d = viewPosition(suv, snd.w) - p;
        let dd = dot(d, d) + 1e-4;
        let dir = d * inverseSqrt(dd);
        let w = saturate(dot(n, dir)) * saturate(dot(snd.xyz, -dir)) * radius * radius / max(dd, 0.1 * radius * radius);
        sum += toLinear(tex(s1, suv).rgb) * w;
    }
    let fade = saturate(2.0 - p.z / (120.0 * u.Water.w));
    return vec4<f32>(min(sum / samples * fade, vec3<f32>(4.0)), 1.0);
}

// tmvs.hlsl:879 (s0 this frame's GI point; s1 history filtered)
fn giTemporalOwn(uv: vec2<f32>, current: vec3<f32>, z: f32, prevUV: vec2<f32>, prevZ: f32) -> vec4<f32> {
    var history = tex(s1, prevUV);
    var error = select(abs(history.a - prevZ) / max(prevZ, 0.1), 1.0, any(prevUV < vec2<f32>(0.0)) || any(prevUV > vec2<f32>(1.0)));
    if (error > 0.03) {
        let still = tex(s1, uv);
        let stillError = abs(still.a - z) / max(z, 0.1);
        if (stillError < error) {
            history = still;
            error = stillError;
        }
    }
    let q = u.Screen.zw * 4.0;
    var m1 = current;
    var m2 = current * current;
    var ring = array<vec2<f32>, 8>(vec2<f32>(2.0, 0.0), vec2<f32>(-2.0, 0.0), vec2<f32>(0.0, 2.0), vec2<f32>(0.0, -2.0),
                                   vec2<f32>(2.0, 2.0), vec2<f32>(-2.0, 2.0), vec2<f32>(2.0, -2.0), vec2<f32>(-2.0, -2.0));
    for (var k = 0; k < 8; k++) {
        let c = texp(s0, uv + ring[k] * q).rgb;
        m1 += c;
        m2 += c * c;
    }
    m1 /= 9.0;
    let sigma = sqrt(max(m2 / 9.0 - m1 * m1, vec3<f32>(0.0)));
    let lo = min(m1 - sigma * 2.0, current) - 0.01;
    let hi = max(m1 + sigma * 2.0, current) + 0.01;
    history = vec4<f32>(clamp(history.rgb, lo, hi), history.a);
    let weight = mix(0.06, 1.0, smoothstep(0.03, 0.1, error));
    return vec4<f32>(mix(history.rgb, current, weight), z);
}

// tmvs.hlsl:910 (s0, s2 point; s1 history filtered)
@fragment
fn PS_GITemporal(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let current = texp(s0, uv).rgb;
    let z = texp(s2, uv).w;
    if (pc.Pass0.x < 0.5 || z >= SKY_Z) { return vec4<f32>(current, z); }
    var prevZ: f32;
    let prevUV = reproject(worldPosition(viewPosition(uv, z)), &prevZ);
    if (pc.Pass0.y > 0.5) { return giTemporalOwn(uv, current, z, prevUV, prevZ); }
    if (any(prevUV < vec2<f32>(0.0)) || any(prevUV > vec2<f32>(1.0))) { return vec4<f32>(current, z); }
    var history = tex(s1, prevUV);
    let error = abs(history.a - prevZ) / max(prevZ, 0.1);
    let weight = mix(0.1, 1.0, smoothstep(0.03, 0.1, error));
    let t = u.Screen.zw * 2.0;
    var lo = current;
    var hi = current;
    for (var k = 0; k < 4; k++) {
        let o = select(select(select(vec2<f32>(0.0, -t.y), vec2<f32>(0.0, t.y), k == 2), vec2<f32>(-t.x, 0.0), k == 1),
                       vec2<f32>(t.x, 0.0), k == 0);
        let n = texp(s0, uv + o * 1.5).rgb;
        lo = min(lo, n);
        hi = max(hi, n);
    }
    let margin = (hi - lo) * 0.25 + 0.01;
    history = vec4<f32>(clamp(history.rgb, lo - margin, hi + margin), history.a);
    return vec4<f32>(mix(history.rgb, current, weight), z);
}

// tmvs.hlsl:945 (s0, s2 point; s1 history filtered)
@fragment
fn PS_AOTemporal(i: VOut) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let current = texp(s0, uv).rgb;
    let nd = texp(s2, uv);
    let z = nd.w;
    if (pc.Pass0.x < 0.5 || z >= SKY_Z) { return vec4<f32>(current, z); }
    var prevZ: f32;
    let prevUV = reproject(worldPosition(viewPosition(uv, z)), &prevZ);
    if (any(prevUV < vec2<f32>(0.0)) || any(prevUV > vec2<f32>(1.0))) { return vec4<f32>(current, z); }
    var history = tex(s1, prevUV);
    let error = abs(history.a - prevZ) / max(prevZ, 0.1);
    let t = u.Screen.zw * 2.0;
    var lo = current;
    var hi = current;
    var jump = 0.0;
    for (var k = 0; k < 4; k++) {
        let o = select(select(select(vec2<f32>(0.0, -2.0), vec2<f32>(0.0, 2.0), k == 2), vec2<f32>(-2.0, 0.0), k == 1),
                       vec2<f32>(2.0, 0.0), k == 0);
        let suv = uv + o * t;
        let c = texp(s0, suv).rgb;
        lo = min(lo, c);
        hi = max(hi, c);
        jump = max(jump, abs(texp(s2, suv).w - z) / z);
    }
    let margin = (hi - lo) * 0.15 + 0.01;
    history = vec4<f32>(clamp(history.rgb, lo - margin, hi + margin), history.a);
    var weight = max(pc.Pass0.y, smoothstep(0.02, 0.06, error));
    weight = max(weight, smoothstep(0.03, 0.1, jump));
    return vec4<f32>(mix(history.rgb, current, weight), z);
}
