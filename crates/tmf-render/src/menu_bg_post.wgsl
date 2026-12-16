// Menu background post passes: copy of the planet frame onto the surface, and the 512 x 512
// blurred copy that the menu windows (`BackgroundLayerBlur`, Bgs1) show behind them.
// Same kernel as the race backdrop (postfx.rs `OVERLAY_BLUR_SIZE`, 17 taps).

struct Post {
    // xy: texel step of the source, z: 1 = decode for an sRGB target.
    step: vec4<f32>,
};

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var<uniform> post: Post;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> VsOut {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: VsOut;
    o.pos = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    o.uv = uv;
    return o;
}

fn decode(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

@fragment
fn fs_copy(i: VsOut) -> @location(0) vec4<f32> {
    let c = textureSample(src, samp, i.uv).rgb;
    if post.step.z > 0.5 {
        return vec4<f32>(decode(c), 1.0);
    }
    return vec4<f32>(c, 1.0);
}

// Gaussian, sigma 4.4 texels, 17 taps along `post.step.xy`.
@fragment
fn fs_blur(i: VsOut) -> @location(0) vec4<f32> {
    var acc = vec3<f32>(0.0);
    var wsum = 0.0;
    for (var k = -8; k <= 8; k++) {
        let x = f32(k);
        let w = exp(-x * x / (2.0 * 4.4 * 4.4));
        acc += textureSample(src, samp, i.uv + post.step.xy * x).rgb * w;
        wsum += w;
    }
    return vec4<f32>(acc / wsum, 1.0);
}
