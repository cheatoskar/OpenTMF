// The neon trail: vertex shader (pipeline.cpp kRainVS, lines 2010-2170) and PS_Trail (tmvs.hlsl:5561). Quad k joins
// point k and k + 1 of the ring, widened across the road. Registers: RainRegs (screen.wgsl), of which c0..c4,
// c16/c17 (Trail: points written, next index, now, fade after; Trail2: sideways offset, half width) are set. Without
// TMVS's Runs (c20/c21, trail.rs). No vertex buffer: seed and corner come from the vertex index.

@group(2) @binding(4) var s_trail: texture_2d<f32>;

const TRAIL_W: i32 = 128;
const TRAIL_POINTS: i32 = 16384;

struct TrailVOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) data: vec4<f32>,
}

// The ring's texture: the points in its upper half, the car's up at each in the lower half.
fn trailTexel(i: f32, half: i32) -> vec4<f32> {
    let n = (i32(i) + 2 * TRAIL_POINTS) % TRAIL_POINTS;
    return textureLoad(s_trail, vec2<i32>(n % TRAIL_W, n / TRAIL_W + half * (TRAIL_POINTS / TRAIL_W)), 0);
}
fn trailPoint(i: f32) -> vec4<f32> { return trailTexel(i, 0); }
fn trailUp(i: f32) -> vec3<f32> {
    let up = trailTexel(i, 1).xyz;
    if (dot(up, up) > 0.25) { return normalize(up); }
    return vec3<f32>(0.0, 1.0, 0.0);
}

// pipeline.cpp:2040: each point averaged with its neighbours on the same line (weights 1 2 3 4 3 2 1), as many before
// as after, so the newest end stays on the car.
fn smoothPoint(i: f32, centre: vec4<f32>) -> vec3<f32> {
    let first = vc.Trail.y - vc.Trail.x;
    let last = vc.Trail.y - 1.0;
    var back: array<vec4<f32>, 3>;
    var ahead: array<vec4<f32>, 3>;
    var nb = 0;
    var nf = 0;
    var open = centre.w > 0.0;
    for (var k = 1; k <= 3; k++) {
        let p = trailPoint(i - f32(k));
        back[k - 1] = p;
        open = open && i - f32(k) >= first && p.w != 0.0 && distance(p.xyz, centre.xyz) < 12.0;
        if (open) { nb += 1; }
        open = open && p.w > 0.0;
    }
    open = true;
    for (var k = 1; k <= 3; k++) {
        let p = trailPoint(i + f32(k));
        ahead[k - 1] = p;
        open = open && i + f32(k) <= last && p.w > 0.0 && distance(p.xyz, centre.xyz) < 12.0;
        if (open) { nf += 1; }
    }
    let n = min(nb, nf);
    var sum = centre.xyz * 4.0;
    var weight = 4.0;
    for (var k = 1; k <= 3; k++) {
        if (k <= n) {
            sum += (back[k - 1].xyz + ahead[k - 1].xyz) * (4.0 - f32(k));
            weight += 2.0 * (4.0 - f32(k));
        }
    }
    return sum / weight;
}

// pipeline.cpp:2072: the line's direction at point j, from its smoothed neighbours on the same line.
fn trailTangent(j: f32, pj: vec4<f32>, sj: vec3<f32>) -> vec3<f32> {
    let first = vc.Trail.y - vc.Trail.x;
    let last = vc.Trail.y - 1.0;
    let pm = trailPoint(j - 1.0);
    let pp = trailPoint(j + 1.0);
    var m = sj;
    var n = sj;
    if (pj.w > 0.0 && j - 1.0 >= first && pm.w != 0.0 && distance(pm.xyz, pj.xyz) < 25.0) { m = smoothPoint(j - 1.0, pm); }
    if (j + 1.0 <= last && pp.w > 0.0 && distance(pp.xyz, pj.xyz) < 25.0) { n = smoothPoint(j + 1.0, pp); }
    return n - m;
}

// pipeline.cpp:2082
@vertex
fn trailVS(@builtin(vertex_index) index: u32) -> TrailVOut {
    let corner = vec2<f32>(select(-1.0, 1.0, (index & 1u) != 0u), select(0.0, 1.0, (index & 2u) != 0u));
    let k = f32(index / 4u);
    var o: TrailVOut;
    o.pos = vec4<f32>(0.0, 0.0, -2.0, 1.0);
    o.data = vec4<f32>(0.0);
    if (k >= vc.Trail.x - 1.0) { return o; }
    let first = vc.Trail.y - vc.Trail.x;
    let a = trailPoint(first + k);
    let b = trailPoint(first + k + 1.0);
    if (a.w == 0.0 || b.w <= 0.0) { return o; }
    if (distance(a.xyz, b.xyz) > 25.0) { return o; }
    if (distance(a.xyz, b.xyz) < 1e-3) { return o; }
    let j = first + k + corner.y;
    let ahead = corner.y > 0.5;
    let pj = select(a, b, ahead);
    var s = smoothPoint(j, pj);
    let d = trailTangent(j, pj, s);
    let len = length(d);
    if (len < 1e-3) { return o; }
    let stamp = select(abs(a.w), b.w, ahead);
    let age = vc.Trail.z - stamp;
    var fade = 1.0;
    if (vc.Trail.w > 0.0) { fade = saturate(1.0 - age / vc.Trail.w); }
    if (fade <= 0.0) { return o; }
    // The way back to the car along the line, for the fade-in behind it (PS_Trail). TMVS stops at `j` (pipeline.cpp:2120),
    // but its compiler drops that `break`: the newest 24 points all get the whole way, and the line starts at the car.
    var fromCar = 100.0;
    let newest = vc.Trail.y - 1.0;
    if (newest - j < 24.0) {
        var path = 0.0;
        var q = trailPoint(newest).xyz;
        for (var i = 1; i <= 24; i++) {
            let r = trailPoint(max(newest - f32(i), first)).xyz;
            path += distance(q, r);
            q = r;
        }
        fromCar = path;
    }
    let dir = d / len;
    // Across the line in the road's plane: the car's up there, with its neighbours'.
    var up = trailUp(j) * 2.0;
    if (j - 1.0 >= first) { up += trailUp(j - 1.0); }
    if (j + 1.0 <= newest) { up += trailUp(j + 1.0); }
    up = normalize(up);
    // Smoothing never sinks the line below where the car was (crests).
    s += up * max(dot(pj.xyz - s, up), 0.0);
    let right = cross(up, dir);
    let rl = length(right);
    var across = vec3<f32>(1.0, 0.0, 0.0);
    if (rl > 1e-3) { across = right / rl; }
    let p = s + across * vc.Trail2.x;
    let v = toView(p);
    // Right in front of the lens it would fill the screen.
    fade *= smoothstep(0.5, 2.5, v.z);
    let dv = toView(p + dir) - v;
    var side = cross(dv, v);
    let sl = length(side);
    if (sl > 1e-6) { side = side / sl; } else { side = vec3<f32>(1.0, 0.0, 0.0); }
    // Flat on the road, turned to the camera only where the line runs along the car's up.
    let flatness = saturate((rl - 0.15) / 0.35);
    let wide = normalize(mix(side, normalize(toView(p + across) - v), flatness));
    let facing = dot(wide, side);
    // At least a pixel wide as seen; thinner lines are dimmed instead.
    let pixel = abs(v.z) * vc.Proj2.z / vc.Proj.x;
    let seen = vc.Trail2.y * abs(facing);
    let more = max(pixel * 1.2 - seen, 0.0);
    fade *= vc.Trail2.y / max(vc.Trail2.y, pixel * 1.2);
    o.pos = toClip(v + (wide * vc.Trail2.y + side * select(more, -more, facing < 0.0)) * corner.x);
    o.data = vec4<f32>(corner.x, fade, v.z, fromCar);
    return o;
}

// tmvs.hlsl:5563, s0 = full normal/depth, u_Pass0.rgb = colour * strength
fn trailLight(pos: vec4<f32>, data: vec4<f32>) -> f32 {
    let uv = (vpos_of(pos) + 0.5) * u.Screen.zw;
    if (tex(s0, uv).w - (data.z * 0.995 - 0.03) < 0.0) { discard; }
    let x = data.x;
    let light = exp(-x * x * 10.0) * 2.5 + exp(-x * x * 2.5) * 0.4;
    return light * data.y * smoothstep(1.6, 2.6, data.w);
}

@fragment
fn PS_Trail(i: TrailVOut) -> @location(0) vec4<f32> {
    return vec4<f32>(pc.Pass0.rgb * trailLight(i.pos, i.data), 0.0);
}

struct TrailMasked {
    @location(0) colour: vec4<f32>,
    @location(1) mask: vec4<f32>,
}

// Deviation: TMVS adds the coverage to the HDR image's alpha, which the packs' passes would not keep; it goes to a
// target of its own (alpha 1 elsewhere) for PS_TAA's s3.
@fragment
fn PS_TrailMasked(i: TrailVOut) -> TrailMasked {
    let light = trailLight(i.pos, i.data);
    var o: TrailMasked;
    o.colour = vec4<f32>(pc.Pass0.rgb * light, 0.0);
    o.mask = vec4<f32>(0.0, 0.0, 0.0, saturate(light * 2.0));
    return o;
}
