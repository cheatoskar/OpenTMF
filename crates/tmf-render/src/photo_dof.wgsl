// TMVS photo mode with the effects off (tmvs.hlsl:4316-4390 `PS_DofBlur`, `PS_Cinematic`, :5150 `PS_Sharpen`; MIT):
// depth of field and sharpening on the game's own image, whose values stay encoded as in the game's back buffer.

struct P {
    // width, height, 1/width, 1/height
    screen: vec4<f32>,
    // linear depth = x / (d + y); z: focus (m), w: depth of field amount
    lens: vec4<f32>,
    // blur radius at 1080 lines (px), sharpening, samples, radius factor
    amount: vec4<f32>,
    // x: the target encodes to sRGB itself
    out_: vec4<f32>,
}

const SKY_Z: f32 = 60000.0;

@group(0) @binding(0) var s0: texture_2d<f32>;
@group(0) @binding(1) var depth: texture_2d<f32>;
@group(0) @binding(2) var s1: texture_2d<f32>;
@group(0) @binding(3) var lin: sampler;
@group(0) @binding(4) var<uniform> p: P;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> VOut {
    let xy = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return VOut(vec4<f32>(xy.x * 2.0 - 1.0, 1.0 - xy.y * 2.0, 0.0, 1.0), xy);
}

fn view_z(uv: vec2<f32>) -> f32 {
    let at = clamp(vec2<i32>(floor(uv * p.screen.xy)), vec2<i32>(0), vec2<i32>(p.screen.xy) - 1);
    let d = textureLoad(depth, at, 0).r;
    return select(p.lens.x / (d + p.lens.y), SKY_Z, d <= 0.0);
}

fn colour(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(s0, lin, uv, 0.0).rgb;
}

fn max_px() -> f32 {
    return p.amount.x * p.screen.y / 1080.0;
}

fn coc(z: f32) -> f32 {
    return abs(clamp((1.0 - p.lens.z / max(z, 0.1)) * p.lens.w * 2.5, -1.0, 1.0)) * max_px();
}

@fragment
fn fs_blur(i: VOut) -> @location(0) vec4<f32> {
    let z = view_z(i.uv);
    let own = coc(z);
    let maxPx = max_px();
    let reachPx = maxPx * p.amount.w;
    var sum = colour(i.uv);
    var wsum = 1.0;
    var foreground = 0.0;
    let n = i32(p.amount.z);
    // Golden-angle spiral, turned step by step (`mul(golden, dir)`); u_Pass0.y is 0 here: the same for every pixel.
    var dir = vec2<f32>(1.0, 0.0);
    for (var k = 0; k < n; k++) {
        let r = sqrt((f32(k) + 0.5) / f32(n)) * reachPx;
        dir = vec2<f32>(-0.737369 * dir.x - 0.675490 * dir.y, 0.675490 * dir.x - 0.737369 * dir.y);
        let suv = i.uv + dir * r * p.screen.zw;
        let sz = view_z(suv);
        let scoc = coc(sz);
        let inFront = sz < z;
        let reach = select(min(scoc, own), scoc, inFront);
        let w = saturate(reach - r + 1.0);
        if (inFront) { foreground = max(foreground, w * saturate(scoc / maxPx * 4.0)); }
        sum += colour(suv) * w;
        wsum += w;
    }
    return vec4<f32>(sum / wsum, max(saturate(own / maxPx * 4.0), foreground));
}

@fragment
fn fs_composite(i: VOut) -> @location(0) vec4<f32> {
    let blur = textureSampleLevel(s1, lin, i.uv, 0.0);
    return vec4<f32>(mix(colour(i.uv), blur.rgb, smoothstep(0.05, 0.35, blur.a)), 1.0);
}

fn encode(c: vec3<f32>) -> vec4<f32> {
    let v = saturate(c);
    let l = select(pow((v + 0.055) / 1.055, vec3<f32>(2.4)), v / 12.92, v <= vec3<f32>(0.04045));
    return vec4<f32>(select(v, l, p.out_.x > 0.5), 1.0);
}

// PS_Copy, or PS_Sharpen without its TAA term (c33 = 0) and the lens' drops and flakes (no weather runs here).
@fragment
fn fs_out(i: VOut) -> @location(0) vec4<f32> {
    let e = textureLoad(s0, vec2<i32>(i.pos.xy), 0).rgb;
    if (p.amount.y <= 0.001) { return encode(e); }
    let t = p.screen.zw;
    let b = colour(i.uv + vec2<f32>(0.0, -t.y));
    let d = colour(i.uv + vec2<f32>(-t.x, 0.0));
    let f = colour(i.uv + vec2<f32>(t.x, 0.0));
    let h = colour(i.uv + vec2<f32>(0.0, t.y));
    let mn = min(min(min(d, e), min(f, b)), h);
    let mx = max(max(max(d, e), max(f, b)), h);
    let amp = sqrt(saturate(min(mn, 2.0 - mx) / max(mx, vec3<f32>(1e-4))));
    let viewZ = view_z(i.uv);
    let near = select(1.0 - smoothstep(60.0, 250.0, viewZ), 0.0, viewZ >= SKY_Z);
    let range = max(mx.r - mn.r, max(mx.g - mn.g, mx.b - mn.b));
    let edge = smoothstep(24.0 / 255.0, 96.0 / 255.0, range) * (1.0 - smoothstep(64.0 / 255.0, 128.0 / 255.0, range)) * near;
    let w = amp * (-1.0 / mix(8.0, 5.0, saturate(p.amount.y))) * edge;
    let c = (b * w + d * w + f * w + h * w + e) / (1.0 + 4.0 * w);
    let overshoot = (mx - mn) * 0.1;
    return encode(clamp(c, mn - overshoot, mx + overshoot));
}
