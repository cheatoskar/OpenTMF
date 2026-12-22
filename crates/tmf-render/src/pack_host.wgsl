// Host steps around the shader packs (docs/PLUGIN-API.md 8.2): the original frame into the hdr target (with the
// sun disc above white, tmvs-needs H10), the hdr result into the display target (clamp only: the pack owns the tone
// curve, H1), and the copy into a non-sRGB swap chain.

struct Frame {
    size: vec4<f32>,
    time: vec4<f32>,
    depth_lin: vec4<f32>,
    view: vec4<f32>,
    sun: vec4<f32>,
    sun_color: vec4<f32>,
    sun_view: vec4<f32>,
    fog: vec4<f32>,
    mood: vec4<f32>,
    exposure: vec4<f32>,
    mode: vec4<f32>,
}

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var<uniform> frame: Frame;
@group(0) @binding(2) var depth_copy: texture_2d<f32>;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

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

// TMVS game-sky path: pow(mu, 1500) x 16 of the sun's colour, by day, on the sky only.
fn sun_disc(uv: vec2<f32>, px: vec2<i32>) -> vec3<f32> {
    if (frame.sun_color.w > 0.5 || frame.sun.w <= 0.0) {
        return vec3<f32>(0.0);
    }
    let d = vec2<i32>(textureDimensions(depth_copy));
    if (textureLoad(depth_copy, clamp(px, vec2<i32>(0), d - 1), 0).r > 0.0) {
        return vec3<f32>(0.0);
    }
    let rd = normalize(vec3<f32>((uv.x * 2.0 - 1.0) * frame.view.x, (1.0 - uv.y * 2.0) * frame.view.y, 1.0));
    let mu = max(dot(rd, frame.sun_view.xyz), 0.0);
    return frame.sun_color.rgb * pow(mu, 1500.0) * 16.0 * frame.sun.w;
}

// The frame without the improved look (read through an sRGB view: linear light) into the hdr target.
@fragment
fn fs_linear(i: VOut) -> @location(0) vec4<f32> {
    let px = vec2<i32>(i.pos.xy);
    return vec4<f32>(textureLoad(src, px, 0).rgb + sun_disc(i.uv, px), 1.0);
}

@fragment
fn fs_linear_plain(i: VOut) -> @location(0) vec4<f32> {
    return vec4<f32>(textureLoad(src, vec2<i32>(i.pos.xy), 0).rgb, 1.0);
}

@fragment
fn fs_linear_decode(i: VOut) -> @location(0) vec4<f32> {
    let c = max(textureLoad(src, vec2<i32>(i.pos.xy), 0).rgb, vec3<f32>(0.0));
    return vec4<f32>(select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045)), 1.0);
}

@fragment
fn fs_clamp(i: VOut) -> @location(0) vec4<f32> {
    return vec4<f32>(clamp(textureLoad(src, vec2<i32>(i.pos.xy), 0).rgb, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}

@fragment
fn fs_encode(i: VOut) -> @location(0) vec4<f32> {
    return vec4<f32>(srgb_encode(textureLoad(src, vec2<i32>(i.pos.xy), 0).rgb), 1.0);
}
