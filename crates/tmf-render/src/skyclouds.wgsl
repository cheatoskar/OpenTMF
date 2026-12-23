// Realistic clouds, shared by the improved look (improved_sky.wgsl) and the TMVS chain (tmvs/clouds.wgsl), each of which
// brings `cloud_noise`: the noise volume, repeated and filtered. After TMVS (shaders/tmvs.hlsl: cloudShape,
// cloudDensity, PS_Clouds) (MIT), see docs/release/public/THIRD_PARTY_LICENSES.md. `skyclouds.rs` has the same density.

struct CloudSky {
    cam: vec3<f32>,
    // towards the sun
    sun: vec3<f32>,
    // sunlight and light of the sky on the clouds (linear)
    light: vec3<f32>,
    ambient: vec3<f32>,
    coverage: f32,
    // height of the base and of the layer (m)
    base: f32,
    thick: f32,
    // long steps through the layer, offset of the first one (0..1)
    steps: f32,
    jitter: f32,
    // time of the wind (s)
    wind: f32,
    // how much the clouds thin out around the sun
    gap: f32,
};

struct CloudRay {
    // scattered light (linear), transmittance
    color: vec4<f32>,
    // distance of the clouds (m)
    hit: f32,
};

fn cloud_phase(mu: f32, g: f32) -> f32 {
    let g2 = g * g;
    return (1.0 - g2) / (4.0 * 3.14159265 * pow(abs(1.0 + g2 - 2.0 * g * mu), 1.5));
}

// Weather over the whole sky: how much cloud there is around a place (x) and how high it towers (y).
fn cloud_weather(q: vec3<f32>, c: CloudSky) -> vec2<f32> {
    let t = c.wind;
    let n = cloud_noise(vec3<f32>(q.x + t * 12.8, 0.0, q.z + t * 4.8) / 19000.0 + vec3<f32>(0.0, 0.37, 0.0));
    let m = smoothstep(0.35, 0.75, n.g * 0.6 + n.r * 0.4);
    return vec2<f32>(c.coverage * mix(0.8, 1.22, m), mix(0.35, 1.0, m));
}

// `cloudShape`, with clouds of different sizes and heights.
fn cloud_shape(q: vec3<f32>, hf: f32, w: vec2<f32>, t: f32) -> f32 {
    if (hf <= 0.0 || hf >= w.y) {
        return 0.0;
    }
    let o = q + vec3<f32>(t * 12.8, t * 1.6, t * 4.8);
    let n = cloud_noise(o / 7200.0);
    let m = cloud_noise(o / 2700.0 + vec3<f32>(0.3, 0.1, 0.7));
    let h = hf / w.y;
    let shape = n.r * 0.55 + n.g * 0.15 + m.r * 0.2 + m.g * 0.1;
    // A flat base, a rounded top.
    let profile = smoothstep(0.0, 0.07, h) * (1.0 - 0.5 * smoothstep(0.2, 1.0, h));
    return saturate((shape * profile - (1.0 - w.x)) / 0.42);
}

// `cloudDensity`, eaten away in three finer steps: billows, cauliflower, frayed edges.
fn cloud_density(q: vec3<f32>, hf: f32, d: f32, t: f32) -> f32 {
    let drift = vec3<f32>(t * 20.0, t * -3.6, t * 7.6);
    let n = cloud_noise((q + drift) / 1100.0);
    let f = cloud_noise((q + drift * 1.3) / 270.0 + n.gba * 0.08);
    let billow = n.g * 0.55 + n.b * 0.3 + n.a * 0.15;
    let fine = f.g * 0.5 + f.b * 0.3 + f.a * 0.2;
    // Wisps at the base, billows above (`cloudDensity`).
    let detail = 1.0 - (billow * 0.55 + fine * 0.45);
    let erode = mix(1.0 - detail, detail, saturate(hf * 6.0)) * (1.0 - 0.35 * d);
    return saturate((d - erode) / (1.0 - erode) * 2.2);
}

// Extinction of the densest cloud (1/m).
const CLOUD_SIGMA = 0.035;

// Thin high streaks above the cumulus.
fn cloud_cirrus(rd: vec3<f32>, cam: vec3<f32>, t: f32) -> f32 {
    let q = (cam.xz + rd.xz / max(rd.y, 0.05) * 7500.0 + vec2<f32>(t * 9.0, t * 3.0));
    let u = vec2<f32>(q.x * 0.85 + q.y * 0.53, q.y * 0.85 - q.x * 0.53);
    let a = cloud_noise(vec3<f32>(u.x / 47000.0, 0.21, u.y / 26000.0));
    let b = cloud_noise(vec3<f32>(u.x / 14000.0 + a.g * 0.35, 0.63, u.y / 6500.0 + a.r * 0.4));
    let c = cloud_noise(vec3<f32>(u.x / 5200.0 + b.g * 0.3, 0.87, u.y / 2100.0 + b.r * 0.3));
    let v = a.r * 0.45 + b.g * 0.35 + c.g * 0.2;
    return smoothstep(0.48, 0.85, v) * CLOUD_CIRRUS * smoothstep(0.05, 0.3, rd.y);
}

const CLOUD_CIRRUS = 0.55;

// `PS_Clouds`. The march goes in long steps through the clear air and in short ones through a cloud: with one length for
// both the slices showed as terraces.
fn cloud_march(rd: vec3<f32>, c: CloudSky) -> CloudRay {
    if (rd.y < 0.012 || c.cam.y > c.base) {
        return CloudRay(vec4<f32>(0.0, 0.0, 0.0, 1.0), 0.0);
    }
    let t0 = (c.base - c.cam.y) / rd.y;
    let t1 = min((c.base + c.thick - c.cam.y) / rd.y, t0 + c.thick * 6.0);
    let long = (t1 - t0) / c.steps;
    let short = max(long * 0.2, 18.0);
    let mu = dot(rd, c.sun);
    let gap = 1.0 - c.gap * pow(saturate(mu), 40.0);
    let fwd = cloud_phase(mu, 0.65) * 4.0 * 3.14159265;
    let back = cloud_phase(mu, -0.15) * 4.0 * 3.14159265;
    var trans = 1.0;
    var sum = vec3<f32>(0.0);
    var depth_sum = 0.0;
    var depth_weight = 0.0;
    var t = t0 + long * c.jitter;
    var inside = 0;
    for (var k = 0; k < 110; k++) {
        if (t >= t1) {
            break;
        }
        let q = c.cam + rd * t;
        let hf = (q.y - c.base) / c.thick;
        var w = cloud_weather(q, c);
        w.x *= gap;
        let s = cloud_shape(q, hf, w, c.wind);
        if (s <= 0.0) {
            inside -= 1;
            t += select(long, short, inside > 0);
            continue;
        }
        if (inside <= 0) {
            // Back to where the cloud may have begun.
            inside = 5;
            t = max(t - long + short * c.jitter, t0);
            continue;
        }
        inside = 5;
        // Longer steps the less one still sees of the cloud behind.
        let step = short * (1.0 + 1.5 * (1.0 - trans));
        let d = cloud_density(q, hf, s, c.wind);
        if (d > 0.002) {
            var od = 0.0;
            for (var j = 1; j <= 4; j++) {
                let lp = q + c.sun * (f32(j * j) * 32.0);
                let lh = (lp.y - c.base) / c.thick;
                let ls = cloud_shape(lp, lh, w, c.wind);
                if (ls > 0.0) {
                    od += select(ls * 0.6, cloud_density(lp, lh, ls, c.wind), j < 2) * f32(j * 2 - 1) * 32.0;
                }
            }
            // The first term lights the edges towards the sun from behind; the others stand for light scattered often.
            let direct = exp(-od * CLOUD_SIGMA) * (fwd * 0.7 + back * 0.3)
                + exp(-od * CLOUD_SIGMA * 0.25) * 0.45 * mix(fwd, 1.0, 0.6)
                + exp(-od * CLOUD_SIGMA * 0.06) * 0.18;
            let powder = mix(1.0 - exp(-d * 12.0), 1.0, saturate(mu * 0.5 + 0.5));
            let sky_lit = mix(0.35, 1.0, saturate(hf * 1.4)) * mix(1.0, 0.7, saturate(d));
            let light = c.light * direct * powder + c.ambient * sky_lit * 1.1;
            let step_t = exp(-CLOUD_SIGMA * d * step);
            let absorbed = trans * (1.0 - step_t);
            sum += absorbed * light;
            depth_sum += absorbed * t;
            depth_weight += absorbed;
            trans *= step_t;
            if (trans < 0.02) {
                trans = 0.0;
                break;
            }
        }
        t += step;
    }
    let fade = exp(-t0 / 22000.0) * smoothstep(0.012, 0.07, rd.y);
    sum *= fade;
    trans = mix(1.0, trans, fade);
    let ci = cloud_cirrus(rd, c.cam, c.wind);
    sum += trans * ci * (c.light * (0.35 + 0.25 * min(fwd, 3.0)) + c.ambient * 0.6);
    trans *= 1.0 - ci;
    return CloudRay(vec4<f32>(sum, trans), select(t0, depth_sum / depth_weight, depth_weight > 1e-3));
}
