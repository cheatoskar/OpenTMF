// Menu background: the slowly turning planet (soil top, soil edges, sea) and the full-screen
// picture behind it, both tinted by look-up tables indexed by the local time of day.
// Output stays gamma-encoded, as the tables and pictures are stored.
// Written from a functional specification (clean-room).

struct Params {
    object_to_clip: mat4x4<f32>,
    object_to_world: mat4x4<f32>,
    world_to_view: mat4x4<f32>,
    eye_object: vec4<f32>,
    sphere_center: vec4<f32>,
    // Direction the light travels (world).
    light_travel: vec4<f32>,
    light_color: vec4<f32>,
    // x: time of day, y: normal source (0 map, 1 radial, 2 vertex), z: see-through on, w: encode for sRGB target.
    flags: vec4<f32>,
    // Planet: tiling, relief strength, refraction ratio, picture distance.
    // Underlay: aspect correction, brightness.
    extra: vec4<f32>,
};

@group(0) @binding(0) var<uniform> prm: Params;

// Planet resources.
@group(1) @binding(0) var relief_map: texture_2d<f32>;
@group(1) @binding(1) var lut_fresnel: texture_2d<f32>;
@group(1) @binding(2) var lut_sky: texture_2d<f32>;
@group(1) @binding(3) var lut_glint: texture_2d<f32>;
@group(1) @binding(4) var lut_edge_fog: texture_2d<f32>;
@group(1) @binding(5) var behind_pic: texture_2d<f32>;
@group(1) @binding(6) var smp_tiled: sampler;
@group(1) @binding(7) var smp_lut: sampler;

// Underlay resources (same slots, separate pipeline; no entry point uses both sets).
@group(1) @binding(0) var under_pic: texture_2d<f32>;
@group(1) @binding(1) var under_tint: texture_2d<f32>;
@group(1) @binding(2) var under_smp: sampler;

const PI: f32 = 3.14159265358979;

fn mat3_of(m: mat4x4<f32>) -> mat3x3<f32> {
    return mat3x3<f32>(m[0].xyz, m[1].xyz, m[2].xyz);
}

fn finish(rgb: vec3<f32>) -> vec4<f32> {
    if prm.flags.w > 0.5 {
        let c = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0));
        let lin = select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
        return vec4<f32>(lin, 1.0);
    }
    return vec4<f32>(rgb, 1.0);
}

struct PlanetIn {
    @location(0) pos: vec3<f32>,
    @location(1) nrm: vec3<f32>,
};

struct PlanetOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) to_eye: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) tan_u: vec3<f32>,
    @location(3) tan_v: vec3<f32>,
    @location(4) radial: vec3<f32>,
    @location(5) uv: vec2<f32>,
};

@vertex
fn vs_planet(vin: PlanetIn) -> PlanetOut {
    let rot = mat3_of(prm.object_to_world);
    let r = vin.pos - prm.sphere_center.xyz;

    var o: PlanetOut;
    o.clip = prm.object_to_clip * vec4<f32>(vin.pos, 1.0);
    o.to_eye = rot * (prm.eye_object.xyz - vin.pos);
    o.normal = select(rot * r, rot * vin.nrm, prm.flags.y > 1.5);

    // Tangent frame around the radial direction, world "up" as reference.
    let dir_obj = r / length(r);
    let up_w = rot * dir_obj;
    let tu = normalize(cross(vec3<f32>(0.0, 1.0, 0.0), up_w));
    let tv = cross(up_w, tu);
    o.tan_u = tu * prm.extra.y;
    o.tan_v = tv * prm.extra.y;
    o.radial = up_w;

    // Longitude/latitude mapping in object space, so the relief turns with the planet.
    let lon = atan2(dir_obj.x, dir_obj.z);
    let polar = acos(clamp(dir_obj.y, -1.0, 1.0));
    o.uv = vec2<f32>(1.0 + lon / PI, 1.0 - polar / PI) * prm.extra.x;
    return o;
}

@fragment
fn fs_planet(fin: PlanetOut) -> @location(0) vec4<f32> {
    let tod = prm.flags.x;

    // Relief texel: x in alpha, y in green, z in blue; byte 127 maps to zero.
    let texel = textureSample(relief_map, smp_tiled, fin.uv);
    let ts = vec3<f32>(texel.a, texel.g, texel.b) * 2.0 - vec3<f32>(254.0 / 255.0);
    let bumped = normalize(fin.tan_u * ts.x + fin.tan_v * ts.y + fin.radial * ts.z);
    let n = select(bumped, normalize(fin.normal), prm.flags.y > 0.5);

    let e = normalize(fin.to_eye);
    let ne = dot(n, e);
    let mirror = 2.0 * ne * n - e;
    let facing = 1.0 - ne;

    let fres = textureSample(lut_fresnel, smp_lut, vec2<f32>(tod, facing)).r;
    let sky = textureSample(lut_sky, smp_lut, vec2<f32>(tod, 0.5 + 0.5 * mirror.y)).rgb * fres;
    let hit = clamp(dot(mirror, -prm.light_travel.xyz), 0.0, 1.0);
    let hit2 = hit * hit;
    let glint = textureSample(lut_glint, smp_lut, vec2<f32>(tod, hit2 * hit2)).rgb * prm.light_color.rgb;

    // See-through: bend the view ray, find where it leaves the sphere, look that direction up in the picture.
    let bent = refract(-e, n, prm.extra.z);
    let exit_dir = n - 2.0 * dot(n, bent) * bent;
    let exit_view = mat3_of(prm.world_to_view) * exit_dir;
    let pic_uv = vec2<f32>(-exit_view.x * prm.extra.w + 0.5, exit_view.y * prm.extra.w + 0.5);
    let pic = textureSample(behind_pic, smp_lut, pic_uv).rgb;
    let fog = textureSample(lut_edge_fog, smp_lut, vec2<f32>(tod, facing));
    let through = select(vec3<f32>(0.0), mix(pic, fog.rgb, fog.a), prm.flags.z > 0.5);

    return finish(through + glint + sky);
}

struct UnderOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_under(@builtin(vertex_index) idx: u32) -> UnderOut {
    // Oversized triangle (-1,-1), (3,-1), (-1,3) covering the screen.
    let q = vec2<f32>(select(-1.0, 3.0, idx == 1u), select(-1.0, 3.0, idx == 2u));
    var o: UnderOut;
    // Just in front of the far plane: only fills where the planet left no depth.
    o.clip = vec4<f32>(q.x, -q.y, 1.0 - 1e-7, 1.0);
    o.uv = vec2<f32>(0.5 + 0.5 * q.x * prm.extra.x, 0.5 - 0.5 * q.y);
    return o;
}

@fragment
fn fs_under(fin: UnderOut) -> @location(0) vec4<f32> {
    let pic = textureSample(under_pic, under_smp, fin.uv).rgb;
    let tint = textureSample(under_tint, under_smp, vec2<f32>(prm.flags.x, 0.5)).rgb;
    return finish(pic * tint * prm.extra.y);
}
