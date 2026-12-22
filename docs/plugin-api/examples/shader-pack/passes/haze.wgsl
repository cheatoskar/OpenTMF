// First pass. The host prepends this prelude (no matrices, no camera position):
//   struct Frame { size, time, depth_lin, view, sun, sun_color, sun_view, fog, mood, exposure }
//   @group(0) @binding(0) var<uniform> frame: Frame;
//   @group(0) @binding(1) var<uniform> params: Params;   // generated from plugin.json "params"
//   @group(0) @binding(2) var samp: sampler;             // linear, clamp
//   fn linear_depth(d: f32) -> f32;                      // metres in front of the camera
//   fn view_ray(uv: vec2<f32>) -> vec3<f32>;             // camera space, z = 1
//   struct VsOut { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> }  // fullscreen triangle
// and the inputs in plugin.json order at group(1):
@group(1) @binding(0) var scene_tex: texture_2d<f32>;   // linear colour 0..1 (LDR, the frame as the player sees it)
@group(1) @binding(1) var depth_tex: texture_2d<f32>;   // R32Float, reversed-Z (1 = near, 0 = sky), single sample

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let c = textureSample(scene_tex, samp, in.uv).rgb;
    let px = vec2<i32>(in.uv * frame.size.xy);
    let d = textureLoad(depth_tex, px, 0).r;
    if (d <= 0.0) {
        return vec4<f32>(c, 1.0); // sky: the renderer's own sky and fog stay
    }
    let dist = linear_depth(d) * length(view_ray(in.uv));
    let k = 1.0 - exp(-params.FogDensity * 0.001 * max(dist - 1000.0 * params.HazeDistance, 0.0));
    return vec4<f32>(mix(c, frame.fog.rgb, clamp(k, 0.0, 1.0)), 1.0);
}
