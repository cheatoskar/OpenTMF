// Appended to the Globals block of shader.wgsl (see portal.rs).

@group(0) @binding(0) var<uniform> g: Globals;
@group(1) @binding(0) var view: texture_2d<f32>;

struct QIn {
    // w: x and y of the picture's first screen pixel, its texels per screen pixel
    @location(0) center: vec4<f32>,
    @location(1) right: vec4<f32>,
    @location(2) up: vec4<f32>,
    // w: 0 ring, 1 closed, 2 view, 3 faint (glow only)
    @location(3) color: vec4<f32>,
    // x: rim (0 plain, 1 the pair's other end, 2 dashed), y: number of marks
    @location(4) rim: vec4<f32>,
};

struct QOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) at: vec2<f32>,
    @location(1) @interpolate(flat) color: vec4<f32>,
    @location(2) @interpolate(flat) rim: vec4<f32>,
    @location(3) @interpolate(flat) picture: vec3<f32>,
};

// The glow reaches this far beyond the opening.
const GLOW: f32 = 1.45;

// Everything here lies in the plane of a surface: a ring over a portal and the glow over both are a little nearer (depth is
// about near / distance, so the factor moves nothing on the screen).
const NEARER: f32 = 1e-4;

fn corner(vi: u32, q: QIn, size: f32, over: f32) -> QOut {
    let at = (vec2<f32>(f32(vi & 1u), f32(vi >> 1u)) * 2.0 - 1.0) * size;
    var o: QOut;
    o.clip = g.view_proj * vec4<f32>(q.center.xyz + q.right.xyz * at.x + q.up.xyz * at.y, 1.0);
    o.clip.z *= 1.0 + NEARER * (over + select(0.0, 2.0, q.color.w == 0.0));
    o.at = at;
    o.color = q.color;
    o.rim = q.rim;
    o.picture = vec3<f32>(q.center.w, q.right.w, q.up.w);
    return o;
}

@vertex
fn vs_portal(@builtin(vertex_index) vi: u32, q: QIn) -> QOut {
    return corner(vi, q, 1.0, 0.0);
}

@vertex
fn vs_glow(@builtin(vertex_index) vi: u32, q: QIn) -> QOut {
    return corner(vi, q, GLOW, 1.0);
}

fn hash(p: vec2<f32>) -> f32 {
    var q = fract(vec3<f32>(p.xyx) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

fn noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = p - i;
    let u = f * f * (3.0 - 2.0 * f);
    let e = vec2<f32>(1.0, 0.0);
    return mix(mix(hash(i), hash(i + e.xy), u.x), mix(hash(i + e.yx), hash(i + e.xx), u.x), u.y);
}

// Flames along the rim: `dir` from the middle, `r` outwards; `way` is the direction they run in.
fn flames(dir: vec2<f32>, r: f32, way: f32) -> f32 {
    let t = g.wave.y;
    let a = t * 0.35 * way;
    let d = vec2<f32>(dir.x * cos(a) - dir.y * sin(a), dir.x * sin(a) + dir.y * cos(a));
    let p = d * (4.0 + 2.5 * r);
    return noise(p + vec2<f32>(0.0, t * 0.7)) * 0.6 + noise(p * 2.7 - vec2<f32>(t * 1.1, 0.0)) * 0.4;
}

// Sparks drifting from the rim to the middle.
fn sparks(turn: f32, r: f32) -> f32 {
    let p = vec2<f32>(turn * 96.0, r * 16.0 + g.wave.y * 1.3);
    let i = floor(p);
    let c = vec2<f32>(i.x - 96.0 * floor(i.x / 96.0), i.y);
    let h = hash(c + 7.0);
    let at = vec2<f32>(0.3 + 0.4 * hash(c + 19.0), 0.3 + 0.4 * hash(c + 41.0));
    let d = (p - i - at) * vec2<f32>(1.0, 0.7);
    return step(0.86, h) * smoothstep(0.24, 0.05, length(d)) * (0.55 + 0.45 * sin(g.wave.y * 9.0 + h * 90.0));
}

// Blend of the four texels around `p` (in texels). At full resolution `p` is a texel's middle and the blend is that texel.
fn picture_at(p: vec2<f32>) -> vec3<f32> {
    let last = vec2<i32>(textureDimensions(view)) - 1;
    let q = p - 0.5;
    let b = floor(q);
    let f = q - b;
    let i = vec2<i32>(b);
    let t00 = textureLoad(view, clamp(i, vec2<i32>(0), last), 0).rgb;
    let t10 = textureLoad(view, clamp(i + vec2<i32>(1, 0), vec2<i32>(0), last), 0).rgb;
    let t01 = textureLoad(view, clamp(i + vec2<i32>(0, 1), vec2<i32>(0), last), 0).rgb;
    let t11 = textureLoad(view, clamp(i + vec2<i32>(1, 1), vec2<i32>(0), last), 0).rgb;
    return mix(mix(t00, t10, f.x), mix(t01, t11, f.x), f.y);
}

struct QFrag {
    @location(0) color: vec4<f32>,
//TAG    @location(1) tag: vec4<f32>,
};

@fragment
fn fs_portal(i: QOut) -> QFrag {
    let r = length(i.at);
    let dir = i.at / max(r, 1e-4);
    // Turns from the top.
    let turn = atan2(i.at.x, i.at.y) / 6.2831853;
    let way = select(1.0, -1.0, i.rim.x == 1.0);
    let heat = flames(dir, r, way);
    let inner = 0.955 - 0.085 * heat;
    let ring = r > inner;
    let gap = i.rim.x == 2.0 && fract(turn * 12.0 + 0.25) > 0.5;
    if (r >= 1.0 || (i.color.w == 0.0 && (!ring || gap))) {
        discard;
    }
    let bright = mix(i.color.rgb, vec3<f32>(1.0), 0.45);
    var c = i.color.rgb;
    if (ring) {
        // Hottest in the middle of the rim and at the bottom.
        let k = (r - inner) / (1.0 - inner);
        let core = 1.0 - abs(k * 2.0 - 1.0);
        c = mix(c * (0.55 + 0.6 * core), bright, core * smoothstep(0.45, 0.8, heat + 0.18 * (0.5 - 0.5 * dir.y)));
        let n = i.rim.y;
        if (n > 0.0 && abs(fract(turn * n + 0.5) - 0.5) < 0.012 * n) {
            c = vec3<f32>(1.0);
        }
    } else {
        if (i.color.w == 2.0) {
            c = picture_at((i.clip.xy - i.picture.xy) * i.picture.z);
        } else {
            c = c * (0.06 + 0.3 * r * flames(dir, r * 3.0 - g.wave.y * 0.3, way));
        }
        let near = smoothstep(inner - 0.14, inner, r);
        c = c * (1.0 - 0.55 * near) + i.color.rgb * 0.35 * near * near;
        c = mix(c, bright, sparks(turn, r) * smoothstep(0.62, 0.88, r));
    }
    var o: QFrag;
    o.color = vec4<f32>(c, 1.0);
//TAG    o.tag = vec4<f32>(0.0);
    return o;
}

// Light of the rim on what is around it, over everything else and without depth.
@fragment
fn fs_glow(i: QOut) -> QFrag {
    let r = length(i.at);
    let dir = i.at / max(r, 1e-4);
    let heat = flames(dir, r, select(1.0, -1.0, i.rim.x == 1.0));
    let out = saturate((GLOW - r) / (GLOW - 1.0));
    let into = smoothstep(0.86, 1.0, r);
    let tight = exp(-max(r - 1.0, 0.0) * 26.0);
    var k = into * (0.42 * out * out * (0.5 + heat) + 0.5 * tight);
    if (i.color.w == 0.0) {
        k *= 0.4;
    }
    if (i.color.w == 3.0) {
        let inner = 0.955 - 0.085 * heat;
        k = 0.3 * k + 0.45 * smoothstep(inner - 0.03, inner + 0.01, r) * smoothstep(1.01, 0.99, r);
    }
    if (k < 0.004) {
        discard;
    }
    var o: QFrag;
    o.color = vec4<f32>(i.color.rgb * k, k * 0.6);
//TAG    o.tag = vec4<f32>(0.0);
    return o;
}
