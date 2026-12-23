// The clouds of a look in fair weather (`regs::real_clouds`), a deliberate deviation from TMVS: skyclouds.wgsl instead of
// `PS_Clouds`, in that pass's light and with its history.

fn cloud_noise(q: vec3<f32>) -> vec4<f32> {
    return textureSampleLevel(s7, smp_wrap, q, 0.0);
}

fn realClouds() -> bool { return u.R62.x > 0.5; }

// The clouds over a sky colour, with the strength of the look.
fn overSky(sky: vec3<f32>, cloud: vec4<f32>) -> vec3<f32> {
    return sky * mix(1.0, cloud.a, u.Clouds.x) + cloud.rgb * mix(1.0, 0.45, u.Sky.y) * u.Clouds.x;
}

struct CloudOut {
    @location(0) color: vec4<f32>,
    // distance of the clouds (m)
    @location(1) hit: vec4<f32>,
};

// The march, for every pixel of the cloud image or for one of each Pass1.z x Pass1.z (Pass1.xy which): `PS_CloudsKeep`
// carries the others.
@fragment
fn PS_CloudsReal(i: VOut) -> CloudOut {
    let pixel = vpos_of(i.pos) * pc.Pass1.z + pc.Pass1.xy;
    let rd = viewToWorldDir(normalize(viewPosition((pixel + 0.5) * pc.Pass0.zw, 1.0)));
    let sunKnown = u.SunView.w > 0.5;
    let day = select(0.2, u.SunWorld.w, sunKnown);
    let skyAvg = tex(s4, vec2<f32>(0.5, 0.5));
    var c: CloudSky;
    c.cam = cameraWorld();
    c.sun = select(vec3<f32>(0.0, 1.0, 0.0), u.SunWorld.xyz, sunKnown);
    c.light = u.SunColor.rgb / max(luma(u.SunColor.rgb), 0.1) * 2.2 * day;
    if (u.Light2.y < -0.5) { c.light = mix(vec3<f32>(luma(u.SunColor.rgb)), u.SunColor.rgb, 0.35) / max(luma(u.SunColor.rgb), 0.1) * 0.8 * day; }
    c.ambient = skyAvg.rgb * select(0.8, 0.55, u.Light2.y < -0.5) + u.SkyColor.rgb * 0.25 * day * day;
    c.coverage = u.Clouds.y;
    c.base = u.Clouds.z;
    c.thick = u.Clouds.w;
    c.steps = u.Quality.z;
    c.jitter = fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715))) + pc.Pass0.y * 0.618034);
    c.wind = u.R62.y;
    c.gap = u.R62.z;
    let ray = cloud_march(rd, c);
    let hit = vec4<f32>(ray.hit, 0.0, 0.0, 0.0);
    var kept: vec4<f32>;
    if (pc.Pass0.x >= 1.0 || !cloudHistory(rd, ray.hit, &kept)) { return CloudOut(ray.color, hit); }
    return CloudOut(mix(kept, ray.color, pc.Pass0.x), hit);
}

// The last picture's clouds where the ray's cloud was then: seen from there, and Pass1.w of the wind's time earlier.
fn cloudHistory(rd: vec3<f32>, hit: f32, kept: ptr<function, vec4<f32>>) -> bool {
    if (hit <= 0.0) { return false; }
    let w = vec4<f32>(cameraWorld() + rd * hit + vec3<f32>(12.8, 1.6, 4.8) * pc.Pass1.w, 1.0);
    let v = vec3<f32>(dot(w, u.CloudView0), dot(w, u.CloudView1), dot(w, u.CloudView2));
    if (v.z <= 0.0) { return false; }
    let at = ndcToUV(vec2<f32>(v.x * u.CloudProj.x / v.z + u.CloudProj.z, v.y * u.CloudProj.y / v.z + u.CloudProj.w));
    if (any(at < vec2<f32>(0.0)) || any(at > vec2<f32>(1.0))) { return false; }
    *kept = tex(s5, at);
    return true;
}

// The cloud image from the marched quarter of its pixels (s0, their distance s1) and last frame's image (s5).
@fragment
fn PS_CloudsKeep(i: VOut) -> @location(0) vec4<f32> {
    let pixel = vpos_of(i.pos);
    let cell = floor(pixel * 0.5);
    let marched = (cell + 0.5) / vec2<f32>(textureDimensions(s0));
    let rd = viewToWorldDir(normalize(viewPosition(i.uv, 1.0)));
    var kept: vec4<f32>;
    if (pc.Pass0.x >= 1.0 || !cloudHistory(rd, tex(s1, marched).x, &kept)) {
        return tex(s0, ((pixel - pc.Pass1.xy) * 0.5 + 0.5) / vec2<f32>(textureDimensions(s0)));
    }
    if (any(pixel - cell * 2.0 != pc.Pass1.xy)) { return kept; }
    return mix(kept, tex(s0, marched), pc.Pass0.x);
}
