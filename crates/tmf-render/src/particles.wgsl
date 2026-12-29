// Appended to the Globals block of shader.wgsl (see particles.rs).

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(2) var samp: sampler;
@group(1) @binding(0) var tex: texture_2d<f32>;

struct PIn {
    @location(0) pos_rot: vec4<f32>,
    @location(1) size: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) uv_rect: vec4<f32>,
    @location(4) axis: vec3<f32>,
};

struct POut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) fog: f32,
};

fn particle_vertex(vi: u32, p: PIn, shift: vec3<f32>) -> POut {
    let corner = vec2<f32>(f32(vi & 1u), f32(vi >> 1u));
    let centre = p.pos_rot.xyz + shift;
    let to_cam = g.cam_pos.xyz - centre;
    let dist = length(to_cam);
    let fwd = select(vec3<f32>(0.0, 0.0, 1.0), to_cam / dist, dist > 1e-4);
    var right: vec3<f32>;
    var up: vec3<f32>;
    let axis_len = length(p.axis);
    if (axis_len > 0.0) {
        up = p.axis / axis_len;
        right = cross(up, fwd);
        let rl = length(right);
        right = select(vec3<f32>(1.0, 0.0, 0.0), right / rl, rl > 1e-4);
    } else {
        let world_up = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), abs(fwd.y) > 0.999);
        let r0 = normalize(cross(world_up, fwd));
        let u0 = cross(fwd, r0);
        let c = cos(p.pos_rot.w);
        let s = sin(p.pos_rot.w);
        right = r0 * c + u0 * s;
        up = u0 * c - r0 * s;
    }
    let local = (corner - 0.5) * p.size;
    let world = centre + right * local.x + up * local.y;
    var o: POut;
    o.clip = g.view_proj * vec4<f32>(world, 1.0);
    o.uv = mix(p.uv_rect.xy, p.uv_rect.zw, vec2<f32>(corner.x, 1.0 - corner.y));
    o.color = p.color;
    var f = 0.0;
    if (g.fog.w != 0.0) {
        f = clamp((dist - g.fog.x) / max(g.fog.y - g.fog.x, 1.0), 0.0, 1.0) * g.fog.z;
    }
    o.fog = f;
    return o;
}

@vertex
fn vs_particle(@builtin(vertex_index) vi: u32, p: PIn) -> POut {
    return particle_vertex(vi, p, vec3<f32>(0.0));
}

// The sun flare sits at an arbitrary distance along the sun direction; pinned to the far plane
// (reversed depth: 0) it only shows where nothing else was drawn, like the sky.
@vertex
fn vs_sun(@builtin(vertex_index) vi: u32, p: PIn) -> POut {
    var o = particle_vertex(vi, p, vec3<f32>(0.0));
    o.clip.z = 0.0;
    return o;
}

// The cloud list is rebuilt only after the camera moved a few metres; the wind moves it in between
// (clouds_gain.w, z shift since the rebuild). Pinned to the far plane like the sun.
@vertex
fn vs_cloud(@builtin(vertex_index) vi: u32, p: PIn) -> POut {
    var o = particle_vertex(vi, p, vec3<f32>(0.0, 0.0, g.clouds_gain.w));
    o.clip.z = 0.0;
    return o;
}

struct RIn {
    @location(0) pos: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
};

@vertex
fn vs_ribbon(r: RIn) -> POut {
    var o: POut;
    o.clip = g.view_proj * vec4<f32>(r.pos, 1.0);
    o.uv = r.uv;
    o.color = r.color;
    var f = 0.0;
    if (g.fog.w != 0.0) {
        f = clamp((distance(r.pos, g.cam_pos.xyz) - g.fog.x) / max(g.fog.y - g.fog.x, 1.0), 0.0, 1.0) * g.fog.z;
    }
    o.fog = f;
    return o;
}

// Same conversions as shader.wgsl to_work / to_out.
fn p_to_work(c: vec3<f32>) -> vec3<f32> {
    return pow(max(c, vec3<f32>(0.0)), vec3<f32>(g.params.z));
}

fn p_to_out(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0));
    if (g.params.w > 1.5) {
        return select(pow((x + 0.055) / 1.055, vec3<f32>(2.4)), x / 12.92, x <= vec3<f32>(0.04045));
    }
    return pow(x, vec3<f32>(g.params.w));
}

fn shade(i: POut) -> vec4<f32> {
    let t = textureSampleBias(tex, samp, i.uv, g.scale.x);
    return vec4<f32>(p_to_work(t.rgb) * i.color.rgb, t.a * i.color.a);
}

@fragment
fn fs_particle(i: POut) -> @location(0) vec4<f32> {
    let c = shade(i);
    return vec4<f32>(p_to_out(mix(c.rgb, g.fog_color.rgb, i.fog)), c.a);
}

@fragment
fn fs_particle_add(i: POut) -> @location(0) vec4<f32> {
    let c = shade(i);
    return vec4<f32>(p_to_out(c.rgb * (1.0 - i.fog)), c.a);
}

// Lens flares (additive, no depth test, large quads at MSAA 8): a texel that adds nothing is dropped before the
// blend, which leaves the colour unchanged exactly. No fog: the original draws them as pretransformed quads with a
// state block of their own (`LensFlareRasterizeQuads` 009a1980).
@fragment
fn fs_particle_lamp(i: POut) -> @location(0) vec4<f32> {
    let c = shade(i);
    let o = p_to_out(c.rgb);
    if (all(o * c.a == vec3<f32>(0.0))) {
        discard;
    }
    return vec4<f32>(o, c.a);
}

@fragment
fn fs_particle_nofog(i: POut) -> @location(0) vec4<f32> {
    let c = shade(i);
    return vec4<f32>(p_to_out(c.rgb), c.a);
}
