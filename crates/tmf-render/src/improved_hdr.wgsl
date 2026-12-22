
// Shader packs (docs/PLUGIN-API.md 8.2, hdr slot): the light of fs_composite without its tone curve, grade and
// clamp, into an Rgba16Float target; the pack does the rest. Plus the sun disc above white (TMVS game-sky path,
// pow(mu, 1500) x 16; tmvs-needs H10). Only compiled while a pack is active.
@fragment
fn fs_compose_hdr(i: VOut) -> @location(0) vec4<f32> {
    let px = vec2<i32>(i.pos.xy);
    let g0 = scene(i.uv);
    var c = srgb_decode(g0);
    let d = depth_at(px);
    let sky = d <= 0.0;
    let rd = ray(i.uv);
    let dist = select(view_w(d), 1e5, sky);
    let night = p.sun.w > 0.5;
    let sun = srgb_decode(min(p.sun_color.rgb, vec3<f32>(1.0)));
    if (p.ao.x > 0.0 && !sky) {
        let ao = ao_up(i.uv, dist);
        let k = p.ao.x * (1.0 - smoothstep(0.7, 0.98, luma(g0))) * (1.0 - smoothstep(150.0, 400.0, dist));
        c *= pow(mix(1.0, ao, k), 2.2);
    }
    if (!night) {
        let mu = dot(rd, p.sun_dir.xyz);
        let low_sun = mix(0.55, 1.0, smoothstep(0.1, 0.4, p.sun_dir.y));
        if (sky) {
            c += sun * sun_scatter(mu) * p.ao.z;
            if (p.grade2.w == 0.0) {
                c += sun * pow(max(mu, 0.0), 1500.0) * 16.0 * smoothstep(-0.02, 0.05, p.sun_dir.y);
            }
        } else if (p.haze.w > 0.0) {
            let amount = 1.0 - exp(-max(min(dist, 3000.0) - 40.0, 0.0) * 0.00025);
            c += sun * sun_scatter(mu) * amount * p.haze.w * low_sun;
        }
    }
    if (p.sun.z > 0.0) {
        let reach = select(1.0 - exp(-dist / 150.0), 1.0, sky);
        c += textureSampleLevel(src, samp, i.uv, 0.0).rgb * p.sun.z * reach;
    }
    let q = p.texel.zw * 0.5;
    c += (textureSampleLevel(aux, samp, i.uv + vec2<f32>(-q.x, -q.y), 0.0).rgb
        + textureSampleLevel(aux, samp, i.uv + vec2<f32>(q.x, -q.y), 0.0).rgb
        + textureSampleLevel(aux, samp, i.uv + vec2<f32>(-q.x, q.y), 0.0).rgb
        + textureSampleLevel(aux, samp, i.uv + vec2<f32>(q.x, q.y), 0.0).rgb) * 0.25;
    return vec4<f32>(max(c, vec3<f32>(0.0)), 1.0);
}
