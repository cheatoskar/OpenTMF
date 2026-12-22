// Second pass (see haze.wgsl for the prelude). Output "scene": what the next pack and the rest of the frame see.
@group(1) @binding(0) var hazed_tex: texture_2d<f32>;

fn luma(c: vec3<f32>) -> f32 { return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722)); }

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    var c = textureSample(hazed_tex, samp, in.uv).rgb * exp2(params.Exposure);
    c = (c - 0.18) * params.Contrast + 0.18;
    c = mix(vec3<f32>(luma(c)), c, params.Saturation);
    c = c * vec3<f32>(1.0 + 0.1 * params.Temperature, 1.0, 1.0 - 0.1 * params.Temperature);
    let r = distance(in.uv, vec2<f32>(0.5));
    c = c * (1.0 - params.Vignette * smoothstep(0.35, 0.85, r));
    return vec4<f32>(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
