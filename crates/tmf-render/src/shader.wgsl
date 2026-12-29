// One module for all material classes. The TEXTURES placeholder becomes either a bindless
// binding_array (index from the material) or one texture per bind group.
// Branches on the material (flat per primitive, so every 2x2 quad takes them together) may read textures with
// implicit derivatives; WGSL's analysis counts flat inputs as non-uniform.
diagnostic(off, derivative_uniformity);

struct Globals {
    view_proj: mat4x4<f32>,
    sky_view_proj: mat4x4<f32>,
    inv_sky_view_proj: mat4x4<f32>,
    cam_pos: vec4<f32>,
    sun_dir: vec4<f32>,
    sun_color: vec4<f32>,
    ambient_sky: vec4<f32>,
    ambient_ground: vec4<f32>,
    fog_color: vec4<f32>,
    // start, end, max opacity, enabled
    fog: vec4<f32>,
    sky_zenith: vec4<f32>,
    sky_horizon: vec4<f32>,
    // rgb, min opacity
    water: vec4<f32>,
    // lightmap scale, unused, input gamma (textures), output gamma
    params: vec4<f32>,
    // AmbMin, AmbMax, DirScale, encoding (0 = RGB x scale, 1 = R ambient / G sun)
    lm: vec4<f32>,
    // debug view, lightmap on, block env textures loaded, profiling switches (set_debug_features)
    modes: vec4<u32>,
    // SkyGradV column at the mood time, zenith first; alpha = stars (tmf-mood)
    sky_grad: array<vec4<f32>, 16>,
    // flare angular size (rad), gradient valid, light is the moon, unused
    sky: vec4<f32>,
    // camera with the world mirrored at the water level
    refl_view_proj: mat4x4<f32>,
    // water level, time (s), reflection target valid, unused
    wave: vec4<f32>,
    // CloudsRgbMin / CloudsRgbMax of the mood (horizon cloud layer)
    clouds_min: vec4<f32>,
    clouds_max: vec4<f32>,
    // sun shadow map camera
    shadow_view_proj: mat4x4<f32>,
    // on, ShadowInShaderRgb (diffuse sun left in shadow), tap offset (uv), darkening of RGB-lightmap
    // (TLight) surfaces in full shadow
    shadow: vec4<f32>,
    // far cascade (other cars): its camera
    shadow_view_proj1: mat4x4<f32>,
    // far cascade on, its tap radius (uv), filter mode (0 four taps, 1 soft, 2 contact hardening), penumbra per metre
    shadow1: vec4<f32>,
    // near / far half extent (m), light-space depth range (m), widest penumbra (m)
    shadow2: vec4<f32>,
    // GbxLightDirRgbDblSided0 of the mood
    dbl_sided: vec4<f32>,
    // 2 * mean(Clouds texture) of the mood
    clouds_gain: vec4<f32>,
    // vertex-lit prelight scale, translation, ambient gain, light gain (env::light_gain)
    prelight: vec4<f32>,
    // headlight projector: world -> light space (z along the beam)
    proj_world_to_light: mat4x4<f32>,
    // on, texture slot, range (m), unused
    proj: vec4<f32>,
    // tangents of the half field of view (x, y), start of the fade (share of the range)
    proj_tan: vec4<f32>,
    // colour x intensity
    proj_color: vec4<f32>,
    // mean lightmap texel under the grass ground, w = 1 when known
    grass_lm: vec4<f32>,
    shadow_view_proj2: mat4x4<f32>,
    // static cascade on, tap radius (uv), half extent (m), offset towards the sun (m)
    shadow3: vec4<f32>,
    amb_cube: array<vec4<f32>, 6>,
    amb_grad: array<vec4<f32>, 17>,
    // on, ShadeMinY, 1 / (ShadeMaxY - ShadeMinY)
    amb_shade: vec4<f32>,
    // near cascade: uv rectangle of its casters grown by the widest filter reach; nearest caster depth in shadow4.x;
    // shadow4.yzw: fine static cascade on, its layer, offset towards the sun (m)
    shadow_box: vec4<f32>,
    shadow4: vec4<f32>,
    // wide static map: layer (0: none), offset towards the sun (m); static cascades unfiltered; its camera (one sun map
    // of the whole track)
    shadow5: vec4<f32>,
    shadow_view_projw: mat4x4<f32>,
    // lightmap red below the car (1 without), 1 by day
    car_lfm: vec4<f32>,
    // block spot/ball lights (renderer BLOCK_LIGHTS_MAX): count; per light (pos, radius), (dir, falloff),
    // (diffuse, k2), (cos inner, cos outer, k1, 1 - (d/r)^2 attenuation)
    blk_n: vec4<f32>,
    blk: array<vec4<f32>, 128>,
    // improved look (improved.rs `scene_params`): strengths (shadows, water, night sky, spot shadows); spot count,
    // static cascade depth range (m); per spot its map's camera, (position, range) and (beam, cos outer)
    imp: vec4<f32>,
    imp1: vec4<f32>,
    imp_spot_vp: array<mat4x4<f32>, 4>,
    imp_spot: array<vec4<f32>, 8>,
    // TMVS engine side while the chain runs: RoadSheenFix on; water calm lod bias (0 off), finest level, ripple share
    tmvs: vec4<f32>,
    // TMVS GhostTint: colour (display values), alpha
    ghost_tint: vec4<f32>,
    // render scale (fsr.rs): log2 and value, 0 and 1 at full size
    scale: vec4<f32>,
    // shadows of the player's car from block lamps: count; per lamp the light camera and (position, darkness)
    car_lamp_n: vec4<f32>,
    car_lamp_vp: array<mat4x4<f32>, 4>,
    car_lamp: array<vec4<f32>, 4>,
    // fine static cascade around the camera
    shadow_view_proj3: mat4x4<f32>,
    // light without a lightmap rectangle (renderer `FreeLight`): on, sun term by N.L; rows (base, sky, sun, lamps) per set
    free: vec4<f32>,
    free_rows: array<vec4<f32>, 192>,
    // portals in the ground (renderer/portal.rs `holes`), car_lamp_n.y of them: (centre, 1 / half width),
    // (right, 1 / half height), (up, 0)
    holes: array<vec4<f32>, 24>,
    // sea water (renderer/underwater.rs): 1 / FogMaxDepth (0: none), part of the refraction target in use (x, y)
    sea: vec4<f32>,
    // near plane: height above the water at the middle of the picture, per NDC x and y
    under: vec4<f32>,
    // colour and opacity by the way through the water, surface first
    sea_fog: array<vec4<f32>, 33>,
};

struct Material {
    color: vec4<f32>,
    slot: u32,
    kind: u32,
    flags: u32,
    // whole part: row set of the free light
    alpha_ref: f32,
    // 0 until the specular map is loaded
    spec_slot: u32,
    shading: u32,
    // occlusion map (TOcc) or mask (self-illuminated) and lighting map (TLight, a = occlusion),
    // all on uv2; 0 until loaded
    occ_slot: u32,
    light_slot: u32,
    // fresnel table of the block shaders; 0 = the global one
    fresnel_slot: u32,
    // layers of the ambient and soft reflection cube arrays
    amb_layer: u32,
    refl_layer: u32,
    // SHADING_TERRAIN: metres-to-UV scales as f32 bits, diffuse (Blend1) in fresnel_slot, Blend2
    // (spec_slot) in normal_slot; BlendI (occ_slot) as a half in the top 16 bits of flags
    // (renderer.rs terrain_scales)
    normal_slot: u32,
};

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var<storage, read> materials: array<Material>;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var lm_samp: sampler;
@group(0) @binding(4) var lm_tex: texture_2d<f32>;
// Block shaders: MapCubeAmbient, MapReflectSoft (alpha = baked sun lobe), MapFresnel (x = N.V, y = gloss).
@group(0) @binding(5) var env_ambient: texture_cube_array<f32>;
@group(0) @binding(6) var env_reflect: texture_cube_array<f32>;
@group(0) @binding(7) var env_fresnel: texture_2d<f32>;
// Repeat, trilinear, no anisotropy: low-frequency maps on uv2.
@group(0) @binding(8) var lin_samp: sampler;
// Background mirrored at the water level (alpha 0 where no background was drawn).
@group(0) @binding(9) var refl_tex: texture_2d<f32>;
// Scene below the water level from the main camera, unfogged; alpha = depth below the water
// level / WATER_DEPTH_RANGE (0 where nothing was drawn).
@group(0) @binding(10) var refr_tex: texture_2d<f32>;
@group(0) @binding(11) var shadow_tex: texture_depth_2d_array;
@group(0) @binding(12) var shadow_samp: sampler_comparison;

// Pipeline variant: a SHADING_* value fixes the shading model so the compiler drops the other
// models' texture samples; SHADING_DYNAMIC reads it from the material.
override SHADING: u32 = 255u;
// Pipelines of the lean shading models (renderer `SHADING_LEAN`) leave out the Techno special cases (`special`).
override LEAN: bool = false;
// Set in the cut-out pipelines: `mat_tex` reads with the bitmap's own mip bias and address modes. Too dear for all surfaces.
override SAMPLED: bool = false;
const SHADING_DYNAMIC: u32 = 255u;

//#TEXTURES

// must match MaterialClass
const CLASS_OPAQUE: u32 = 0u;
const CLASS_ALPHATEST: u32 = 1u;
const CLASS_DECAL: u32 = 2u;
const CLASS_UNDERWATER: u32 = 3u;
const CLASS_SKY: u32 = 4u;
const CLASS_WATER: u32 = 5u;
const CLASS_BLEND: u32 = 6u;
const CLASS_ADDITIVE: u32 = 7u;

// must match SHADING_* and MATERIAL_FLAG_* in renderer.rs / env.rs
const SHADING_LEGACY: u32 = 0u;
const SHADING_BLOCK: u32 = 1u;
const SHADING_SELF_ILLUM: u32 = 2u;
const SHADING_GRASS: u32 = 3u;
const SHADING_CAR: u32 = 4u;
const SHADING_BLOCK_NRM: u32 = 5u;
const SHADING_TERRAIN: u32 = 6u;
const FLAG_SRC_ONE: u32 = 2u;
const FLAG_FLAT_LAKE: u32 = 4u;
const FLAG_POS_UV: u32 = 8u;
const FLAG_SOIL: u32 = 16u;
const FLAG_START_GLOW: u32 = 32u;
const FLAG_GRASS_PLANAR: u32 = 64u;
const FLAG_FENCE: u32 = 128u;
// `class_lm.z` bit set by `fence_surface` over a lightmap: the blades' ground target holds no sun map, so only the
// car's shadow applies (and the static cascade is not sampled per blade fragment).
const CLASS_CAR_SHADOW_ONLY: u32 = 0x80000000u;
const FLAG_CSPEC: u32 = 256u;
const FLAG_VLIT: u32 = 512u;
const FLAG_VLIT_2SIDED: u32 = 1024u;
const FLAG_MULTI_Y: u32 = 2048u;
const FLAG_SELF_ILLUM: u32 = 4096u;
const FLAG_WINDOWS: u32 = 8192u;
const FLAG_ONE_SIDED: u32 = 16384u;
const FLAG_CAR_GLASS: u32 = 32768u;
const FLAG_SKY_PANORAMA: u32 = 0x40000000u;
const FLAG_TRAFFIC_GLOW: u32 = 0x20000000u;
const FLAG_ROAD_SHEEN: u32 = 0x10000000u;
const FLAG_ROAD_HORIZON: u32 = 0x08000000u;
const FLAG_VERTEX_ALPHA: u32 = 0x04000000u;
const FLAG_BLEND_EDGES: u32 = 0x02000000u;
const FLAG_NO_AMBIENT: u32 = 0x01000000u;

// Terrain and grass carry a half-float scale in the upper 16 flag bits, so the upper-half flags
// (sky panorama, traffic glow) only count for other shading models.
fn hi_flag(m: Material, f: u32) -> bool {
    let s = shading_model(m);
    return s != SHADING_TERRAIN && s != SHADING_GRASS && (m.flags & f) != 0u;
}

// Vertex-lit, CSpecL, Island windows, soil and traffic glow. The renderer draws materials carrying one with a full
// pipeline, so lean ones drop these branches and their registers.
fn special(m: Material, f: u32) -> bool {
    return !LEAN && (m.flags & f) != 0u;
}

// SpecularPower of the CSpecL shaders' specular tables (Specular_Exp20)
const CSPEC_POWER: f32 = 20.0;

// Mirror and clamp (border like clamp) for the repeating sampler; `edge` keeps its filter off the other side.
fn tex_address(v: f32, mode: u32, edge: f32) -> f32 {
    if (mode == 0u) {
        return v;
    }
    let t = select(v, 1.0 - abs(fract(v * 0.5) * 2.0 - 1.0), mode == 1u);
    return clamp(t, edge, 1.0 - edge);
}

// Diffuse map with the mip bias and the address modes of its bitmap (renderer.rs `sampling_bits`).
fn mat_tex(m: Material, uv: vec2<f32>) -> vec4<f32> {
    if (!SAMPLED) {
        return albedo_tex(m.slot, uv);
    }
    let bias = f32(bitcast<i32>(m.kind) >> 24u) / 16.0;
    let modes = (m.kind >> 16u) & 15u;
    let edge = min(0.5 * fwidth(uv) + vec2<f32>(0.0005), vec2<f32>(0.5));
    if (modes == 0u) {
        return albedo_bias(m.slot, uv, bias);
    }
    return albedo_bias(m.slot, vec2<f32>(tex_address(uv.x, modes & 3u, edge.x), tex_address(uv.y, modes >> 2u, edge.y)), bias);
}

fn shading_model(m: Material) -> u32 {
    if (SHADING != SHADING_DYNAMIC) {
        return SHADING;
    }
    return m.shading;
}

struct VIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec4<f32>,
    @location(2) color: vec4<f32>,
    @location(3) uv0: vec2<f32>,
    @location(4) uv1: vec2<f32>,
    @location(5) r0: vec4<f32>,
    @location(6) r1: vec4<f32>,
    @location(7) r2: vec4<f32>,
    @location(8) lm: vec4<f32>,
    @location(9) misc: vec4<u32>,
    @location(10) uv2: vec2<f32>,
    // Bit k: block light slot k may reach this instance (renderer `update_block_lights`).
    @location(11) light_mask: u32,
};

struct VOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(3) uv0: vec2<f32>,
    @location(4) uv_lm: vec2<f32>,
    @location(5) @interpolate(flat) mat: u32,
    // class, has lightmap, instance flags (1 = alpha from the tint only)
    @location(6) @interpolate(flat) class_lm: vec3<u32>,
    @location(7) tint: vec4<f32>,
    @location(8) uv2: vec2<f32>,
    @location(9) fence_uv: vec2<f32>,
    // Blade strips: eye-to-position x and z in the mesh's own space, divided per pixel
    @location(10) fence_eye: vec2<f32>,
    // block spot/ball lights at the vertex (vertex prelight, `block_prelight`)
    @location(11) prelit: vec3<f32>,
};

// Blade-strip material parameters and the engine's tree-mip depth limit.
// Blade strips, vertex side (written from a functional specification, clean-room): U along the strip in
// world metres, feet slide towards a near eye. Instance bit = renderer INSTANCE_FENCE.
const BLADE_INSTANCE: u32 = 4u;
// `lm` is a plane: what lies behind it is moved onto it.
const CUT_INSTANCE: u32 = 32u;
const BLADE_U_PER_M: f32 = 0.2;
const BLADE_FOOT_Y: f32 = 0.01;
const BLADE_SLIDE_RANGE: f32 = 2.0;
const BLADE_SLIDE: f32 = 0.4;
// GbxTreeMip_MinMaxZ.y: strips further than this along their normal collapse. The grass block
// solid (Zone\Grass\Base) puts the strips into a CPlugTreeVisualMip level that ends at 32 m.
const FENCE_MAX_Z: f32 = 32.0;

const TIE_STEP: f32 = 3e-6;

fn transform(v: VIn) -> VOut {
    var pos = v.pos;
    let n = v.normal.xyz;
    var o: VOut;
    o.fence_eye = vec2<f32>(0.0, 1.0);
    if ((v.misc.w & BLADE_INSTANCE) != 0u) {
        let c0 = vec3<f32>(v.r0.x, v.r1.x, v.r2.x);
        let c1 = vec3<f32>(v.r0.y, v.r1.y, v.r2.y);
        let c2 = vec3<f32>(v.r0.z, v.r1.z, v.r2.z);
        let rel = g.cam_pos.xyz - vec3<f32>(v.r0.w, v.r1.w, v.r2.w);
        // Rotation x uniform scale: the inverse is the transpose over the squared scale.
        let eye = vec3<f32>(dot(c0, rel), dot(c1, rel), dot(c2, rel)) / max(dot(c0, c0), 1e-8);
        let q = pos - eye;
        let depth = abs(q.z);
        // Draw each strip only inside a wedge around the view direction; beyond the depth limit it collapses.
        let half_w = select(0.5 * depth, 0.0, depth > FENCE_MAX_Z);
        pos.x = eye.x + clamp(q.x, -half_w, half_w);
        if (pos.y < BLADE_FOOT_Y) {
            let range = BLADE_SLIDE_RANGE * abs(q.y);
            pos.z = pos.z - BLADE_SLIDE * saturate(1.0 - depth / max(range, 1e-5)) * sign(q.z);
        }
        let q2 = pos - eye;
        o.fence_eye = vec2<f32>(q2.x, q2.z);
    }
    let p = vec4<f32>(pos, 1.0);
    o.world = vec3<f32>(dot(v.r0, p), dot(v.r1, p), dot(v.r2, p));
    let cut = (v.misc.w & CUT_INSTANCE) != 0u;
    if (cut) {
        o.world -= v.lm.xyz * min(dot(v.lm, vec4<f32>(o.world, 1.0)), 0.0);
    }
    let lm = select(v.lm, vec4<f32>(0.0), cut);
    let blade_height = dot(v.r1.xyz, pos);
    o.normal = vec3<f32>(dot(v.r0.xyz, n), dot(v.r1.xyz, n), dot(v.r2.xyz, n));
    o.color = v.color;
    o.uv0 = v.uv0;
    o.uv2 = select(v.uv2, vec2<f32>(blade_height, 0.0), (v.misc.w & BLADE_INSTANCE) != 0u);
    o.uv_lm = v.uv1 * lm.xy + lm.zw;
    o.mat = v.misc.x;
    o.fence_uv = vec2<f32>(BLADE_U_PER_M * dot(o.world, vec3<f32>(v.r0.x, v.r1.x, v.r2.x)) + v.uv0.x, v.uv0.y);
    o.class_lm = vec3<u32>(v.misc.y, select(0u, 1u, lm.x > 0.0), v.misc.w);
    o.tint = unpack4x8unorm(v.misc.z);
    let blade = g.free.x > 0.5 && (materials[o.mat].flags & FLAG_FENCE) != 0u;
    o.prelit = block_prelight(o.world, select(o.normal, vec3<f32>(0.0, 1.0, 0.0), blade), o.mat, v.light_mask);
    return o;
}

// Spot and ball lights of the block solids (balls: cone cosines -2), added per vertex to the prelight
// (blocklight.rs `BlockLight::contribution`).
fn block_prelight(p: vec3<f32>, normal: vec3<f32>, mat: u32, light_mask: u32) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    let count = u32(g.blk_n.x);
    var left = light_mask & select(0xffffffffu, (1u << count) - 1u, count < 32u);
    if (left == 0u) {
        return sum;
    }
    let nl = length(normal);
    let n = select(vec3<f32>(0.0, 1.0, 0.0), normal / nl, nl > 1e-5);
    // N.L only for materials that are not two-sided.
    let use_n = (materials[mat].flags & FLAG_VLIT_2SIDED) == 0u;
    // Same lights in the same order as a walk over all slots: the mask only drops lights out of range.
    while (left != 0u) {
        let k = firstTrailingBit(left);
        left &= left - 1u;
        let a = g.blk[4u * k];
        let to = a.xyz - p;
        let d = length(to);
        if (d < 1e-5 || d > a.w) {
            continue;
        }
        let b = g.blk[4u * k + 1u];
        let c = g.blk[4u * k + 2u];
        let e = g.blk[4u * k + 3u];
        let l = to / d;
        let cs = dot(b.xyz, -l);
        if (cs < e.y) {
            continue;
        }
        var att = select(1.0 / (d * (e.z + d * c.w) + 1.0), 1.0 - (d / a.w) * (d / a.w), e.w > 0.5);
        if (cs < e.x) {
            att *= pow((cs - e.y) / (e.x - e.y), b.w);
        }
        if (att < 1e-4) {
            continue;
        }
        sum += c.rgb * select(att, att * max(dot(n, l), 0.0), use_n);
    }
    return sum;
}

@vertex
fn vs_world(v: VIn) -> VOut {
    return world_vertex(v);
}

fn world_vertex(v: VIn) -> VOut {
    var o = transform(v);
    o.clip = g.view_proj * vec4<f32>(o.world, 1.0);
    // Coplanar surfaces of overlapping blocks tie in the original's 24-bit depth buffer (about 1 mm at 100 m) and the later draw wins;
    // with float depth they fight and flicker with the camera. A per-instance step of 3e-6 of the depth (0.3 mm at 100 m, 3 um at 1 m) orders them [M].
    let h = u32(abs(v.r0.w * 7.0 + v.r1.w * 13.0 + v.r2.w * 17.0) * 8.0) * 2654435761u;
    if ((v.misc.w & 8u) != 0u) {
        o.clip.z *= 1.0 + f32((h >> 13u) & 7u) * TIE_STEP;
    }
    //#HOOK tie
    return o;
}

@vertex
fn vs_shadow(v: VIn) -> @builtin(position) vec4<f32> {
    let o = transform(v);
    return g.shadow_view_proj * vec4<f32>(o.world, 1.0);
}

// Alpha above which a cut-out casts: `0x33`, "greater" (the shadow shader the original puts in for materials with alpha,
// TmForever.analysis of the original executable, unless the material brings its own reference). In view it is 128.
const CASTER_ALPHA: f32 = 0.2;

// Static cascade casters with texture alpha (cut-outs, `Trans` foliage); grass strips (VDep Fence) cast nothing.
@vertex
fn vs_shadow_cut(v: VIn) -> VOut {
    var o = transform(v);
    o.clip = g.shadow_view_proj * vec4<f32>(o.world, 1.0);
    return o;
}

@fragment
fn fs_shadow_cut(i: VOut) {
    let m = materials[i.mat];
    // Sampled like the surface itself (analysis of the original executable copies its bitmap apply): the mips keep bars thinner than a map texel whole.
    var passes = mat_tex(m, i.uv0).a > CASTER_ALPHA;
    if ((g.modes.w & 2147483648u) != 0u) {
        passes = tex_level(m.slot, i.uv0).a >= 0.5;
    }
    if ((m.flags & FLAG_FENCE) != 0u || !passes) {
        discard;
    }
}

// TMVS CasterShadows (casters.cpp:212-221): the depth along the light into an R32F map (TMVS: an INTZ depth map).
@fragment
fn fs_caster(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(p.z, 0.0, 0.0, 1.0);
}

@fragment
fn fs_caster_cut(i: VOut) -> @location(0) vec4<f32> {
    let m = materials[i.mat];
    let a = tex_level(m.slot, i.uv0).a;
    if ((m.flags & FLAG_FENCE) != 0u || a < 0.5) {
        discard;
    }
    return vec4<f32>(i.clip.z, 0.0, 0.0, 1.0);
}

// Tap disc. Written out at each use instead of an array: an array indexed in a loop went to per-pixel local
// memory and made the filter cost about 0.2 ms at 1440p (GTX 1080 Ti).
const SD0: vec2<f32> = vec2<f32>(-0.7071, 0.7071);
const SD1: vec2<f32> = vec2<f32>(0.0, -0.8);
const SD2: vec2<f32> = vec2<f32>(0.7071, 0.7071);
const SD3: vec2<f32> = vec2<f32>(-0.9, -0.1);
const SD4: vec2<f32> = vec2<f32>(0.9, 0.1);
const SD5: vec2<f32> = vec2<f32>(-0.45, -0.5);
const SD6: vec2<f32> = vec2<f32>(0.4, -0.4);
const SD7: vec2<f32> = vec2<f32>(0.0, 0.1);

fn shadow_texel(layer: i32, uv: vec2<f32>, dims: vec2<f32>) -> f32 {
    return textureLoad(shadow_tex, vec2<i32>(clamp(uv, vec2<f32>(0.0), vec2<f32>(0.9999)) * dims), layer, 0);
}

fn shadow_disc(layer: i32, uv: vec2<f32>, z: f32, r: f32) -> f32 {
    var v = textureSampleCompareLevel(shadow_tex, shadow_samp, uv + SD0 * r, layer, z);
    v += textureSampleCompareLevel(shadow_tex, shadow_samp, uv + SD1 * r, layer, z);
    v += textureSampleCompareLevel(shadow_tex, shadow_samp, uv + SD2 * r, layer, z);
    v += textureSampleCompareLevel(shadow_tex, shadow_samp, uv + SD3 * r, layer, z);
    v += textureSampleCompareLevel(shadow_tex, shadow_samp, uv + SD4 * r, layer, z);
    v += textureSampleCompareLevel(shadow_tex, shadow_samp, uv + SD5 * r, layer, z);
    v += textureSampleCompareLevel(shadow_tex, shadow_samp, uv + SD6 * r, layer, z);
    v += textureSampleCompareLevel(shadow_tex, shadow_samp, uv + SD7 * r, layer, z);
    return v * 0.125;
}

// One cascade: four bilinear comparison taps like the original's SoftShadow corners (mode 0),
// eight taps on a disc (mode 1), or the same disc with a radius that grows with the distance to
// the blocker found in a first search (mode 2, contact-hardening penumbra). `radius` is the tap
// offset in uv, `extent` the cascade's half width in metres.
fn shadow_cascade(layer: i32, uv: vec2<f32>, z: f32, radius: f32, extent: f32) -> f32 {
    let mode = u32(g.shadow1.z);
    if (mode == 0u) {
        let t = radius;
        var v = textureSampleCompareLevel(shadow_tex, shadow_samp, uv + vec2<f32>(-t, -t), layer, z);
        v += textureSampleCompareLevel(shadow_tex, shadow_samp, uv + vec2<f32>(t, -t), layer, z);
        v += textureSampleCompareLevel(shadow_tex, shadow_samp, uv + vec2<f32>(-t, t), layer, z);
        v += textureSampleCompareLevel(shadow_tex, shadow_samp, uv + vec2<f32>(t, t), layer, z);
        return v * 0.25;
    }
    var r = radius * 3.0;
    if (mode == 2u) {
        let max_uv = g.shadow2.w / (2.0 * extent);
        let dims = vec2<f32>(textureDimensions(shadow_tex).xy);
        let zb = z - 0.00012;
        let d = array<f32, 8>(
            shadow_texel(layer, uv + SD0 * max_uv, dims), shadow_texel(layer, uv + SD1 * max_uv, dims),
            shadow_texel(layer, uv + SD2 * max_uv, dims), shadow_texel(layer, uv + SD3 * max_uv, dims),
            shadow_texel(layer, uv + SD4 * max_uv, dims), shadow_texel(layer, uv + SD5 * max_uv, dims),
            shadow_texel(layer, uv + SD6 * max_uv, dims), shadow_texel(layer, uv + SD7 * max_uv, dims),
        );
        var sum = 0.0;
        var n = 0.0;
        if (d[0] < zb) { sum += d[0]; n += 1.0; }
        if (d[1] < zb) { sum += d[1]; n += 1.0; }
        if (d[2] < zb) { sum += d[2]; n += 1.0; }
        if (d[3] < zb) { sum += d[3]; n += 1.0; }
        if (d[4] < zb) { sum += d[4]; n += 1.0; }
        if (d[5] < zb) { sum += d[5]; n += 1.0; }
        if (d[6] < zb) { sum += d[6]; n += 1.0; }
        if (d[7] < zb) { sum += d[7]; n += 1.0; }
        if (n == 0.0) {
            return 1.0;
        }
        let metres = (z - sum / n) * g.shadow2.z;
        r = clamp(radius * 3.0 + metres * g.shadow1.w / (2.0 * extent), radius * 3.0, max_uv);
    }
    return shadow_disc(layer, uv, z, r);
}

// Shadow on the car itself: the taps follow the receiver (`slope`, depth per uv), else wide ones find the surface they
// start from. The original reads one texel with a slope bias of 0.75 (analysis of the original executable); this is a tent over
// 7 x 7 texels (Castano, "Shadow Mapping Summary"), narrow and without gaps: a few scattered taps drew the outline of
// the wing several times over.
fn shadow_own(layer: i32, uv: vec2<f32>, z: f32, radius: f32, slope: vec2<f32>) -> f32 {
    if (g.shadow1.z < 0.5) {
        let a = vec2<f32>(radius, radius);
        let b = vec2<f32>(radius, -radius);
        var v = textureSampleCompareLevel(shadow_tex, shadow_samp, uv - a, layer, z - dot(slope, a));
        v += textureSampleCompareLevel(shadow_tex, shadow_samp, uv + b, layer, z + dot(slope, b));
        v += textureSampleCompareLevel(shadow_tex, shadow_samp, uv - b, layer, z - dot(slope, b));
        v += textureSampleCompareLevel(shadow_tex, shadow_samp, uv + a, layer, z + dot(slope, a));
        return v * 0.25;
    }
    let size = vec2<f32>(textureDimensions(shadow_tex));
    let at = uv * size + 0.5;
    let base = floor(at);
    let f = at - base;
    let wx = vec4<f32>(6.0 - 5.0 * f.x, 28.0 - 11.0 * f.x, 17.0 + 11.0 * f.x, 1.0 + 5.0 * f.x);
    let wy = vec4<f32>(6.0 - 5.0 * f.y, 28.0 - 11.0 * f.y, 17.0 + 11.0 * f.y, 1.0 + 5.0 * f.y);
    let ox = vec4<f32>(5.0 - 4.0 * f.x, 16.0 - 4.0 * f.x, 5.0 + 7.0 * f.x, f.x) / wx + vec4<f32>(-3.0, -1.0, 1.0, 3.0);
    let oy = vec4<f32>(5.0 - 4.0 * f.y, 16.0 - 4.0 * f.y, 5.0 + 7.0 * f.y, f.y) / wy + vec4<f32>(-3.0, -1.0, 1.0, 3.0);
    var v = 0.0;
    for (var k = 0u; k < 16u; k++) {
        let p = (base - 0.5 + vec2<f32>(ox[k & 3u], oy[k >> 2u])) / size;
        v += wx[k & 3u] * wy[k >> 2u] * textureSampleCompareLevel(shadow_tex, shadow_samp, p, layer, z + dot(slope, p - uv));
    }
    return v / 2704.0;
}

// Sun visibility from the shadow maps (1 = lit): the near cascade around the car, else the far one
// (other cars); 1 outside both.
// Static cascade, sampled a few texels towards the sun and along the receiver normal `n` against
// self-shadowing: without the normal offset, receivers nearly parallel to the sun (start block ramps of StadiumA1)
// showed wide regular bands, one per 0.25 m map texel.
fn static_shadow(world: vec3<f32>, n: vec3<f32>) -> f32 {
    if (g.shadow3.x == 0.0) {
        return 1.0;
    }
    let to_sun = g.sun_dir.xyz + 0.6 * n;
    var layer = 2;
    var metres_per_uv = 2.0 * g.shadow3.z;
    var p = vec4<f32>(2.0);
    // The original's splits from 27 m on have texels near the 0.25 m of the wide cascade (sun patches in the StadiumA1 hall).
    let far_split = g.shadow5.z > 0.5 && (g.view_proj * vec4<f32>(world, 1.0)).w > 27.0;
    if (g.shadow4.y > 0.5 && !far_split) {
        p = g.shadow_view_proj3 * vec4<f32>(world + to_sun * g.shadow4.w, 1.0);
    }
    if (all(abs(p.xy) < vec2<f32>(0.96)) && p.z < 1.0) {
        layer = i32(g.shadow4.z);
        metres_per_uv = 128.0;
    } else {
        p = g.shadow_view_proj2 * vec4<f32>(world + to_sun * g.shadow3.w, 1.0);
    }
    let uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    if (any(uv <= vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0)) || p.z >= 1.0) {
        return wide_shadow(world, n);
    }
    if (g.shadow5.x == 0.0) {
        return cascade_shadow(uv, p.z, layer, metres_per_uv, world);
    }
    // Over to the wide map gradually, measured from the camera: the cascade itself moves in steps.
    let cam = g.shadow_view_proj2 * vec4<f32>(g.cam_pos.xyz, 1.0);
    let off = abs(p.xy - cam.xy);
    let w = saturate((0.92 - max(off.x, off.y)) * 4.0);
    if (w >= 1.0) {
        return cascade_shadow(uv, p.z, layer, metres_per_uv, world);
    }
    let coarse = wide_shadow(world, n);
    if (w <= 0.0) {
        return coarse;
    }
    return mix(coarse, cascade_shadow(uv, p.z, layer, metres_per_uv, world), w);
}

fn cascade_shadow(uv: vec2<f32>, z: f32, layer: i32, metres_per_uv: f32, world: vec3<f32>) -> f32 {
    let t = g.shadow3.y;
    //#HOOK shadow
    // `DeferredShadowPssmPC3` reads each split once (`tex2Dproj`); the sun patches in the StadiumA1 hall show its bare texels.
    if (g.shadow5.z > 0.5) {
        return select(1.0, 0.0, shadow_texel(layer, uv, vec2<f32>(textureDimensions(shadow_tex).xy)) < z);
    }
    var v = textureSampleCompareLevel(shadow_tex, shadow_samp, uv + vec2<f32>(-t, -t), layer, z);
    v += textureSampleCompareLevel(shadow_tex, shadow_samp, uv + vec2<f32>(t, -t), layer, z);
    v += textureSampleCompareLevel(shadow_tex, shadow_samp, uv + vec2<f32>(-t, t), layer, z);
    v += textureSampleCompareLevel(shadow_tex, shadow_samp, uv + vec2<f32>(t, t), layer, z);
    return v * 0.25;
}

// Beyond the static cascade: one coarse sun map of the whole track (over a lightmap only).
fn wide_shadow(world: vec3<f32>, n: vec3<f32>) -> f32 {
    if (g.shadow5.x == 0.0) {
        return 1.0;
    }
    let p = g.shadow_view_projw * vec4<f32>(world + (g.sun_dir.xyz + 0.6 * n) * g.shadow5.y, 1.0);
    let uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    if (any(uv <= vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0)) || p.z >= 1.0) {
        return 1.0;
    }
    let l = i32(g.shadow5.x);
    let t = g.shadow3.y;
    var v = textureSampleCompareLevel(shadow_tex, shadow_samp, uv + vec2<f32>(-t, -t), l, p.z);
    v += textureSampleCompareLevel(shadow_tex, shadow_samp, uv + vec2<f32>(t, -t), l, p.z);
    v += textureSampleCompareLevel(shadow_tex, shadow_samp, uv + vec2<f32>(-t, t), l, p.z);
    v += textureSampleCompareLevel(shadow_tex, shadow_samp, uv + vec2<f32>(t, t), l, p.z);
    return v * 0.25;
}

// Whether a static sun map covers `world`: there the original's shadow buffer is complete.
fn static_covers(world: vec3<f32>) -> bool {
    if (g.shadow3.x == 0.0) {
        return false;
    }
    let p = g.shadow_view_proj2 * vec4<f32>(world, 1.0);
    let uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    if (all(uv > vec2<f32>(0.0)) && all(uv < vec2<f32>(1.0)) && p.z < 1.0) {
        return true;
    }
    if (g.shadow5.x == 0.0) {
        return false;
    }
    let q = g.shadow_view_projw * vec4<f32>(world, 1.0);
    let uv3 = vec2<f32>(q.x * 0.5 + 0.5, 0.5 - q.y * 0.5);
    return all(uv3 > vec2<f32>(0.0)) && all(uv3 < vec2<f32>(1.0)) && q.z < 1.0;
}

// Sun factor of the RG-lightmap shaders (TOcc, grass, soil). With a shadow buffer the original takes the sun from
// ShadowDiffus alone and drops LightGenP.g (`#ifndef DGbxPDefinedPC3_Shadow` in `TDiff_Spec_Nrm TOcc CSpecSoft PC3`
// and the grass shaders), so sunlight falls through gaps the lightmap bake closed (StadiumA1 hall). Outside the
// static cascade, and for receivers without it, the baked G stands in for the missing casters.
fn sun_rg(s: Surface, lm_g: f32) -> f32 {
    if (s.buffer && (g.modes.w & 8388608u) == 0u) {
        return s.sun;
    }
    return min(lm_g * g.lm.z, s.sun);
}

fn sun_shadow(world: vec3<f32>, n: vec3<f32>) -> f32 {
    return min(car_shadow(world, vec3<f32>(0.0)), static_shadow(world, n));
}

// Depth per uv of a map with view-projection `vp` along the plane with normal `n`; 0 away from the sun.
fn shadow_slope(vp: mat4x4<f32>, n: vec3<f32>) -> vec2<f32> {
    let to_sun = dot(n, g.sun_dir.xyz);
    if (to_sun <= 0.0) {
        return vec2<f32>(0.0);
    }
    let x = vec3<f32>(vp[0].x, vp[1].x, vp[2].x);
    let y = vec3<f32>(vp[0].y, vp[1].y, vp[2].y);
    let z = vec3<f32>(vp[0].z, vp[1].z, vp[2].z);
    // Metres along the light per metre across it, at most `SLOPE_MAX`; depth grows away from the sun.
    let across = vec2<f32>(dot(n, x), dot(n, y)) / dot(x, x);
    let k = min(1.0 / to_sun, SLOPE_MAX / max(length(across) * length(x), 1e-6));
    return across * k * length(z) * vec2<f32>(2.0, -2.0);
}

const SLOPE_MAX: f32 = 8.0;

// `n`: the receiver's normal where it is part of the car itself, else 0.
fn car_shadow(world: vec3<f32>, n: vec3<f32>) -> f32 {
    let own = any(n != vec3<f32>(0.0));
    if (g.shadow.x == 0.0) {
        return 1.0;
    }
    let p = g.shadow_view_proj * vec4<f32>(world, 1.0);
    let uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    if (all(uv > vec2<f32>(0.0)) && all(uv < vec2<f32>(1.0)) && p.z < 1.0) {
        // Beside or in front of every caster all taps read the cleared map (or farther depths): exactly 1, without the taps.
        if (p.z <= g.shadow4.x || any(uv < g.shadow_box.xy) || any(uv > g.shadow_box.zw)) {
            return 1.0;
        }
        if (own) {
            return shadow_own(0, uv, p.z, g.shadow.z, shadow_slope(g.shadow_view_proj, n));
        }
        return shadow_cascade(0, uv, p.z, g.shadow.z, g.shadow2.x);
    }
    if (g.shadow1.x > 0.5) {
        let q = g.shadow_view_proj1 * vec4<f32>(world, 1.0);
        let uv1 = vec2<f32>(q.x * 0.5 + 0.5, 0.5 - q.y * 0.5);
        if (all(uv1 > vec2<f32>(0.0)) && all(uv1 < vec2<f32>(1.0)) && q.z < 1.0) {
            if (own) {
                return shadow_own(1, uv1, q.z, g.shadow1.y, shadow_slope(g.shadow_view_proj1, n));
            }
            return shadow_cascade(1, uv1, q.z, g.shadow1.y, g.shadow2.y);
        }
    }
    return 1.0;
}

// Shadows of the player's car from the block lamps (`blocklight::car_shadow_lamps`): the original draws each as a pass
// of its own that multiplies the lit scene. The maps are quarters of layer 1, which no far cascade uses then.
const CAR_LAMP_SOFT: f32 = 0.002;

fn car_lamp_shade(world: vec3<f32>, n: vec3<f32>) -> f32 {
    var v = 1.0;
    let count = u32(g.car_lamp_n.x);
    for (var k = 0u; k < count; k++) {
        let lamp = g.car_lamp[k];
        let to = lamp.xyz - world;
        if (dot(n, to) <= 0.0) {
            continue;
        }
        // Towards the lamp against self-shadowing.
        let p = g.car_lamp_vp[k] * vec4<f32>(world + normalize(to) * 0.04, 1.0);
        if (p.w <= 0.0) {
            continue;
        }
        let f = vec2<f32>(p.x / p.w * 0.5 + 0.5, 0.5 - p.y / p.w * 0.5);
        if (any(f < vec2<f32>(3.0 * CAR_LAMP_SOFT)) || any(f > vec2<f32>(1.0 - 3.0 * CAR_LAMP_SOFT))) {
            continue;
        }
        let corner = vec2<f32>(f32(k & 1u), f32(k >> 1u));
        v *= 1.0 - lamp.w * (1.0 - shadow_disc(1, (corner + f) * 0.5, min(p.z / p.w, 0.99999), CAR_LAMP_SOFT));
    }
    return v;
}

// Full camera transform (sky domes are placed in the world: a high camera sees the terrain horizon
// below the dome base), depth fixed at 0 = far (reversed depth, drawn with GreaterEqual).
@vertex
fn vs_background(v: VIn) -> VOut {
    var o = transform(v);
    let c = g.view_proj * vec4<f32>(o.world, 1.0);
    o.clip = vec4<f32>(c.xy, 0.0, c.w);
    return o;
}

@vertex
fn vs_world_refl(v: VIn) -> VOut {
    var o = transform(v);
    o.clip = g.refl_view_proj * vec4<f32>(o.world, 1.0);
    //#HOOK mirror_tie
    return o;
}

@vertex
fn vs_background_refl(v: VIn) -> VOut {
    var o = transform(v);
    let c = g.refl_view_proj * vec4<f32>(o.world, 1.0);
    o.clip = vec4<f32>(c.xy, 0.0, c.w);
    //#HOOK refl_bg
    return o;
}

// Prelit ambient of the vertex-lit shaders: saturate(2 * ambient gradient(height) * ambient cube(N) + block lights), gamma
// space (see env::VlitAmbient).
fn vlit_ambient(n: vec3<f32>, y: f32, lights: vec3<f32>) -> vec3<f32> {
    let w = n * n;
    let cube = w.x * select(g.amb_cube[1].rgb, g.amb_cube[0].rgb, n.x >= 0.0)
        + w.y * select(g.amb_cube[3].rgb, g.amb_cube[2].rgb, n.y >= 0.0)
        + w.z * select(g.amb_cube[5].rgb, g.amb_cube[4].rgb, n.z >= 0.0);
    let u = clamp((y - g.amb_shade.y) * g.amb_shade.z, 0.0, 1.0) * 16.0;
    let i = min(u32(u), 15u);
    let grad = mix(g.amb_grad[i].rgb, g.amb_grad[i + 1u].rgb, u - f32(i));
    return saturate(2.0 * grad * cube / max(w.x + w.y + w.z, 1e-4) + lights);
}

fn to_work(c: vec3<f32>) -> vec3<f32> {
    return pow(max(c, vec3<f32>(0.0)), vec3<f32>(g.params.z));
}

// TM writes its gamma-space values 1:1. On an sRGB target the exact inverse of the encoding keeps
// them unchanged (params.w = 2.2 marks that case).
fn to_out(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0));
    if (g.params.w > 1.5) {
        return select(pow((x + 0.055) / 1.055, vec3<f32>(2.4)), x / 12.92, x <= vec3<f32>(0.04045));
    }
    return pow(x, vec3<f32>(g.params.w));
}

// Inverse of to_out (reading back a target written by this shader).
fn from_out(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0));
    if (g.params.w > 1.5) {
        return select(1.055 * pow(x, vec3<f32>(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3<f32>(0.0031308));
    }
    return pow(x, vec3<f32>(1.0 / g.params.w));
}

fn class_color(c: u32) -> vec3<f32> {
    switch c {
        case 0u: { return vec3<f32>(0.75, 0.75, 0.75); }
        case 1u: { return vec3<f32>(0.2, 0.85, 0.2); }
        case 2u: { return vec3<f32>(1.0, 0.55, 0.1); }
        case 3u: { return vec3<f32>(0.1, 0.6, 0.6); }
        case 4u: { return vec3<f32>(0.4, 0.6, 1.0); }
        case 5u: { return vec3<f32>(0.1, 0.3, 0.9); }
        case 6u: { return vec3<f32>(0.95, 0.85, 0.1); }
        default: { return vec3<f32>(1.0, 0.2, 0.8); }
    }
}

struct Surface {
    albedo: vec4<f32>,
    light: vec3<f32>,
    n: vec3<f32>,
    // raw lightmap texel, valid if has_lm
    lm: vec4<f32>,
    has_lm: bool,
    // sun shadow: visibility (ShadowSpecular) and the diffuse factor (ShadowDiffus)
    vis: f32,
    sun: f32,
    // multiplier of TLight (RGB lightmap) surfaces
    tlight: f32,
    // `vis` includes the static cascade at this point (stands in for the original's full shadow buffer)
    buffer: bool,
};

// Terrain materials: two layers mixed by the red channel of the blend-index map, all three planar on the
// position, then a further layer (light_slot) mixed by its alpha on the
// mesh uv0. FV delivers no uv0 for some terrain meshes (constant): Blend3 is skipped there.
// The sign of a terrain scale is the sign of the v axis (the textures' transform is (su, sv) with
// sv = -su for most blend maps), u is always +x. v is negated like the meshes' uv0 (`convert_vertex`): the pack
// textures are stored bottom-up against the game's v, which the Stadium grass logo (BlendI) shows.
fn pos_tc(p: vec2<f32>, s: f32) -> vec2<f32> {
    return vec2<f32>(p.x * abs(s), -p.y * s);
}

// Grass blades: colour = ground colour x blade texture x 2, alpha = blade
// silhouette. The original reads the lit ground from a render target seen from the camera; here the ground grass
// material is evaluated at the point that target would show.
fn fence_surface(i: VOut, m: Material) -> Surface {
    // No grass grows in a portal.
    for (var k = 0u; k < u32(g.car_lamp_n.y); k++) {
        let at = g.holes[3u * k];
        let right = g.holes[3u * k + 1u];
        let up = g.holes[3u * k + 2u].xyz;
        let d = vec3<f32>(i.world.x, i.world.y - i.uv2.x, i.world.z) - at.xyz;
        let p = vec2<f32>(dot(d, right.xyz) * at.w, dot(d, up) * right.w);
        if (dot(p, p) < 1.0 && abs(dot(d, cross(right.xyz, up))) < 0.5) {
            discard;
        }
    }
    let blade = albedo_tex(m.slot, i.fence_uv);
    // FadeXZ (FenceShadeXZ, 256 x 1): 255 near the wedge edges, 0 inside; u = 0.5 + x / z
    var fade = 0.0;
    if (m.light_slot != 0u) {
        let u = clamp(0.5 + i.fence_eye.x / select(i.fence_eye.y, 1e-4, abs(i.fence_eye.y) < 1e-4), 0.0, 1.0);
        fade = tex_level(m.light_slot, vec2<f32>(u, 0.5)).r;
    }
    let alpha = saturate(blade.a - fade);
    if (alpha <= 0.0) {
        discard;
    }
    // `PositionOnXZ.y *= saturate(EyeToPosAbsZ - MaxZ / 2)` (VDep Fence PC3.VHlsl): near blades take the ground at their
    // foot, far ones the ground seen behind them, so they dissolve into it. Above the ground's horizon nothing is
    // visible (IsVisible, alpha of the ground target).
    var i2 = i;
    let h = i.uv2.x;
    let h_sample = h * saturate(abs(i.fence_eye.y) - 0.5 * FENCE_MAX_Z);
    let eye_h = g.cam_pos.y - (i.world.y - h);
    if (h_sample >= eye_h && eye_h > 0.0) {
        discard;
    }
    let seen = vec3<f32>(i.world.x, i.world.y - h + h_sample, i.world.z);
    i2.world = mix(g.cam_pos.xyz, seen, eye_h / max(eye_h - h_sample, 1e-3));
    i2.uv2 = vec2<f32>(0.0);
    i2.mat = m.normal_slot;
    i2.normal = vec3<f32>(0.0, 1.0, 0.0);
    i2.class_lm.y = 0u;
    let gm = materials[i2.mat];
    if (g.grass_lm.w > 0.5 && g.modes.y == 1u) {
        i2.class_lm.z = i2.class_lm.z | CLASS_CAR_SHADOW_ONLY;
    }
    var s = surface_plain(i2);
    // The original reads the lit ground (lightmap included) from its render target; the blades have no lightmap rectangle,
    // so they take the mean lightmap texel of the ground instead (renderer: ground_lightmap_mean).
    if (g.grass_lm.w > 0.5 && g.modes.y == 1u) {
        s.lm = vec4<f32>(g.grass_lm.rgb, 1.0);
        s.has_lm = true;
    }
    s.albedo = vec4<f32>(grass_planar_tex(i2, gm).rgb * gm.color.rgb, 1.0);
    s.albedo = vec4<f32>(to_work(s.albedo.rgb), 1.0);
    let ground = grass(s, i2, gm);
    s.albedo = vec4<f32>(saturate(ground * to_work(blade.rgb) * 2.0), alpha);
    return s;
}

fn surface(i: VOut) -> Surface {
    let m = materials[i.mat];
    if ((m.flags & FLAG_FENCE) != 0u) {
        return fence_surface(i, m);
    }
    return surface_plain(i);
}

fn grass_planar_tex(i: VOut, m: Material) -> vec4<f32> {
    let wxz = vec2<f32>(i.world.x, i.world.z);
    let s1 = bitcast<f32>(m.normal_slot);
    let s2 = bitcast<f32>(m.amb_layer);
    let si = bitcast<f32>(m.refl_layer);
    let dx = dpdx(wxz);
    let dy = dpdy(wxz);
    var tex = albedo_tex(m.slot, pos_tc(wxz, s1));
    if (m.spec_slot != 0u && m.light_slot != 0u) {
        let b2 = aux_grad(m.spec_slot, pos_tc(wxz, s2), pos_tc(dx, s2), pos_tc(dy, s2));
        let bi = aux_grad(m.light_slot, pos_tc(wxz, si), pos_tc(dx, si), pos_tc(dy, si)).r;
        tex = mix(tex, b2, bi);
    }
    return tex;
}

// Projector light term of the Techno pixel shaders: the projected texture times the colour x intensity of the
// light. No N.L factor [M]: the original lights the flat bridge ahead of the
// car evenly, which a surface normal against the light direction cannot (grazing angle, 0.06). The distance fade is [V].
// Sampled unconditionally (implicit derivatives), the cone test only scales the result.
fn projector_diffus(world: vec3<f32>) -> vec3<f32> {
    if (g.proj.x == 0.0) {
        return vec3<f32>(0.0);
    }
    let pl = (g.proj_world_to_light * vec4<f32>(world, 1.0)).xyz;
    let z = max(pl.z, 1e-3);
    let ndc = vec2<f32>(pl.x / (z * g.proj_tan.x), pl.y / (z * g.proj_tan.y));
    let uv = vec2<f32>(0.5 + 0.5 * ndc.x, 0.5 - 0.5 * ndc.y);
    let mask = aux_tex(u32(g.proj.y), clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0))).rgb;
    let inside = select(0.0, 1.0, pl.z > 0.0 && pl.z < g.proj.z && all(abs(ndc) <= vec2<f32>(1.0)));
    let att = 1.0 - smoothstep(g.proj_tan.z * g.proj.z, g.proj.z, pl.z);
    return g.proj_color.rgb * mask * (inside * att);
}

// Island window glass: glass fresnel term from the view angle, plus a sun specular (exponent 20) scaled by the sun shadow.
// rgb = fresnel x environment cube at R x 2 x clouds + specular x sun colour, alpha = fresnel + specular.
// Returns (fresnel, specular). The 1 x 128 table rises from 0.34 to 0.96 towards its last row, which is the grazing end
// in our upload (v = 1 - N.E); the specular curve is procedural in the original, taken here as pow(x, 20).
fn windows_terms(i: VOut, m: Material, n: vec3<f32>, vis: f32) -> vec2<f32> {
    let eye = normalize(g.cam_pos.xyz - i.world);
    let d = clamp(dot(eye, n), 0.0, 1.0);
    let fa = tex_level(m.fresnel_slot, vec2<f32>(0.5, 1.0 - d)).a;
    let spec = pow(max(dot(reflect(-eye, n), g.sun_dir.xyz), 0.0), 20.0) * vis;
    return vec2<f32>(fa, spec);
}

// Car glass, `CarGlassMultiSpecPC3`: pass 1 Translucent x Fresnel(N.E) x 2 x clouds, pass 2 (Fresnel(R towards the
// view axis) x environment cube + the sun's highlight, `HemiSpec.rgb * HemiSpec.a` as in `car_paint`, without a shadow
// term) x the map light below the car by day. Table rows are stored flipped (v = 1 - x).
// The pass blend states are not read [V]: pass 1 is taken as a tint of what lies behind (dst x colour) and pass 2 as
// added, which matches the reference captures of the original (Desert, Bay, Island: the interior and engine show
// through darkened glass). One alpha-blended pass carries both with the tint's grey: a = 1 - tint, rgb = pass 2 / a.
fn car_glass(i: VOut, m: Material, n: vec3<f32>, tex: vec4<f32>) -> vec4<f32> {
    let eye_to_pos = normalize(i.world - g.cam_pos.xyz);
    let f1 = tex_level(m.fresnel_slot, vec2<f32>(0.5, 1.0 - saturate(dot(n, -eye_to_pos)))).r;
    let r = reflect(eye_to_pos, n);
    let f2 = tex_level(m.fresnel_slot, vec2<f32>(0.5, 1.0 - saturate(dot(r, eye_to_pos)))).r;
    let tint = saturate(to_work(tex.rgb) * f1 * 2.0 * pow(g.clouds_gain.rgb, vec3<f32>(g.params.z)));
    let under = select(1.0, g.car_lfm.x, g.car_lfm.y > 0.5);
    let aim = saturate(dot(r, g.sun_dir.xyz));
    let flash = saturate(g.sun_color.rgb) * pow(aim, 507.0);
    let c2 = under * (f2 * to_work(textureSampleLevel(env_reflect, lm_samp, r, m.refl_layer, 0.0).rgb) + flash);
    let a = saturate(1.0 - dot(tint, vec3<f32>(1.0 / 3.0)));
    return vec4<f32>(saturate(c2 / max(a, 1e-3)), a);
}

// The lightmap's texel with nothing in the way (tmf-lightmap `FreeLight`).
fn free_texel(i: VOut, m: Material, ndl: f32) -> vec3<f32> {
    let k = 4u * u32(m.alpha_ref);
    let sun = select(1.0, ndl, g.free.y > 0.5);
    return saturate(g.free_rows[k].rgb + g.free_rows[k + 1u].rgb + g.free_rows[k + 2u].rgb * sun + g.free_rows[k + 3u].rgb * i.prelit);
}

fn surface_plain(i: VOut) -> Surface {
    let m = materials[i.mat];
    var tex: vec4<f32>;
    // only the terrain pipelines (and the per-material ones of the water passes) pay for this
    if (SHADING == SHADING_TERRAIN || SHADING == SHADING_DYNAMIC) {
        let pos_uv = (m.flags & FLAG_POS_UV) != 0u;
        let sc = vec3<f32>(bitcast<f32>(m.fresnel_slot), bitcast<f32>(m.normal_slot), unpack2x16float(m.flags).y);
        let wxz = vec2<f32>(i.world.x, i.world.z);
        tex = mat_tex(m, select(i.uv0, pos_tc(wxz, sc.x), pos_uv));
        let dx = dpdx(wxz);
        let dy = dpdy(wxz);
        if (pos_uv && m.spec_slot != 0u && m.occ_slot != 0u) {
            let b2 = aux_grad(m.spec_slot, pos_tc(wxz, sc.y), pos_tc(dx, sc.y), pos_tc(dy, sc.y));
            let bi = aux_grad(m.occ_slot, pos_tc(wxz, sc.z), pos_tc(dx, sc.z), pos_tc(dy, sc.z)).r;
            tex = mix(tex, b2, bi);
        }
        let ux = dpdx(i.uv0);
        let uy = dpdy(i.uv0);
        if (pos_uv && m.light_slot != 0u && any(abs(ux) + abs(uy) > vec2<f32>(1e-7))) {
            let b3 = aux_grad(m.light_slot, i.uv0, ux, uy);
            tex = mix(tex, b3, b3.a);
        }
    } else if (SHADING == SHADING_GRASS && (m.flags & FLAG_GRASS_PLANAR) != 0u) {
        // Grass: two layers mixed by the blend-index map, all planar on the position
        tex = grass_planar_tex(i, m);
    } else {
        tex = mat_tex(m, i.uv0);
    }
    var lmc = textureSampleBias(lm_tex, lm_samp, i.uv_lm, g.scale.x).rgb;
    var s: Surface;
    let va = select(1.0, i.color.a, (m.flags & FLAG_VERTEX_ALPHA) != 0u);
    let a = select(tex.a * m.color.a * va, 1.0, (i.class_lm.z & 1u) != 0u);
    s.albedo = vec4<f32>(to_work(tex.rgb * m.color.rgb * i.tint.rgb), a * i.tint.a);
    let nl = length(i.normal);
    s.n = select(vec3<f32>(0.0, 1.0, 0.0), i.normal / nl, nl > 1e-5);
    let vc = to_work(i.color.rgb);
    let ndl = max(dot(s.n, g.sun_dir.xyz), 0.0);
    let hemi = mix(g.ambient_ground.rgb, g.ambient_sky.rgb, s.n.y * 0.5 + 0.5);
    s.has_lm = g.modes.y == 1u && i.class_lm.y == 1u;
    if (g.free.x > 0.5 && !s.has_lm && (m.flags & FLAG_VLIT) == 0u) {
        lmc = free_texel(i, m, ndl);
        s.has_lm = true;
    }
    s.lm = vec4<f32>(lmc, 1.0);
    if ((i.class_lm.z & CLASS_CAR_SHADOW_ONLY) != 0u) {
        s.vis = car_shadow(i.world, vec3<f32>(0.0));
        s.buffer = false;
    } else {
        //#HOOK on_car
        s.vis = min(car_shadow(i.world, select(vec3<f32>(0.0), s.n, shading_model(m) == SHADING_CAR)), static_shadow(i.world, s.n));
        s.buffer = static_covers(i.world);
    }
    s.sun = g.shadow.y + (1.0 - g.shadow.y) * s.vis;
    s.tlight = 1.0 - g.shadow.w * (1.0 - s.vis);
    if (special(m, FLAG_WINDOWS)) {
        let w = windows_terms(i, m, s.n, s.vis);
        s.albedo = vec4<f32>(1.0, 1.0, 1.0, saturate(w.x + w.y) * i.tint.a);
        s.light = vec3<f32>(1.0);
        return s;
    }
    if (special(m, FLAG_CAR_GLASS)) {
        let cg = car_glass(i, m, s.n, tex);
        s.albedo = vec4<f32>(cg.rgb, cg.a * i.tint.a);
        s.light = vec3<f32>(1.0);
        return s;
    }
    if (special(m, FLAG_VLIT)) {
        // Vertex-lit Techno shaders: an ambient-only and a sun-lit vertex colour are
        // blended per pixel by the sun shadow (two-sided variant: separate sun term). The original's shadow buffer (sun shadow, ambient occlusion) is
        // stood in for by the baked sun visibility (G, where an instance has a lightmap rectangle) and the car's
        // shadow map; AO stays 1 (the baked sky visibility made 6 of 8 captures worse, 14.3).
        var sv = s.vis;
        if (s.has_lm && g.lm.w > 0.5) {
            sv = min(sv, lmc.g);
        }
        let sd = g.shadow.y + (1.0 - g.shadow.y) * sv;
        let dir = select(g.sun_color.rgb * ndl, g.dbl_sided.rgb, (m.flags & FLAG_VLIT_2SIDED) != 0u);
        // `TDiffG_SelfI CSpecL` has no `2 * Clouds` term.
        let clouds = select(pow(g.clouds_gain.rgb, vec3<f32>(g.params.z)), vec3<f32>(1.0), (m.flags & FLAG_SELF_ILLUM) != 0u);
        var amb = hemi * g.prelight.z;
        if (g.amb_shade.x != 0.0) {
            amb = to_work(vlit_ambient(s.n, i.world.y, i.prelit));
        }
        s.light = saturate(vc * g.prelight.x + g.prelight.y) * (amb + (saturate(amb + dir) - amb) * sd) * clouds * g.prelight.w;
        s.light += projector_diffus(i.world);
    } else if (s.has_lm && special(m, FLAG_SOIL)) {
        // Soil shaders: night variant uses the pre-light
        // alone; day variant saturate(LG.r x (0.52, 0.6, 0.7) + LG.g x sun x N.L). No hemisphere
        // ambient, no vertex colour.
        if (g.lm.w > 0.5) {
            let amb = g.lm.x + lmc.r * (g.lm.y - g.lm.x);
            s.light = saturate(amb * vec3<f32>(0.52, 0.6, 0.7) + g.sun_color.rgb * (sun_rg(s, lmc.g) * ndl));
        } else {
            s.light = lmc * s.tlight;
        }
    } else if (s.has_lm) {
        // Lightmap texels stay raw like in the original shaders (no gamma)
        if (g.lm.w > 0.5) {
            // TOcc: saturate(ambient x lm.r + sun x N.L x lm.g), lm = lightmap rg scaled by the instance's scale/offset.
            let amb = g.lm.x + lmc.r * (g.lm.y - g.lm.x);
            // With the shadow map the original replaces lm.g by the shadow factor; min keeps both.
            s.light = saturate(hemi * amb + g.sun_color.rgb * (sun_rg(s, lmc.g) * ndl)) * vc;
        } else {
            // TLight without occlusion/lighting maps: ambient + lightmap.rgb. The sun shadow is not
            // applied here; the original darkens the lit surface in a separate grey multiplicative pass.
            s.light = (hemi + lmc * g.params.x) * vc * s.tlight;
        }
    } else {
        // Most maps have no lightmap: sun x N.L + hemisphere ambient.
        s.light = (hemi + g.sun_color.rgb * ndl * s.sun) * vc;
    }
    return s;
}

fn fog_at(d: f32) -> f32 {
    if (g.fog.w == 0.0) {
        return 0.0;
    }
    return clamp((d - g.fog.x) / max(g.fog.y - g.fog.x, 1.0), 0.0, 1.0) * g.fog.z;
}

// By depth, not distance: `Fog = dot(Position, GbxVisualToFogTnL)`
fn fog_factor(world: vec3<f32>) -> f32 {
    return fog_at((g.view_proj * vec4<f32>(world, 1.0)).w);
}

// Stadium grass RGB lightmap (Sunset/Night): light =
// lightmap.rgb, no ambient; RG: saturate(LG.r x (0.52, 0.6, 0.7) + (0.2 + 0.8 LG.g) x sun x N.L).
// Fresnel x 2 by view height (1D table, either orientation). Blend1/Blend2/BlendI and Stripe use
// planar projections with engine scales not yet known: Blend1 on uv0, Stripe x 2 by its mean colour.
// The RGB variant's Lighting x 2 is left out: the capture matches without it.
fn grass(s: Surface, i: VOut, m: Material) -> vec3<f32> {
    let up = clamp(normalize(g.cam_pos.xyz - i.world).y, 0.0, 1.0);
    var fres = vec3<f32>(0.5);
    if (m.fresnel_slot != 0u) {
        fres = to_work(tex_level(m.fresnel_slot, vec2<f32>(up, up)).rgb);
    }
    var light = s.light;
    if (s.has_lm) {
        let ndl = max(dot(s.n, g.sun_dir.xyz), 0.0);
        if (g.lm.w < 0.5) {
            light = s.lm.rgb * s.tlight;
        } else {
            let r = g.lm.x + s.lm.r * (g.lm.y - g.lm.x);
            let d = 0.2 + 0.8 * sun_rg(s, s.lm.g);
            light = saturate(r * vec3<f32>(0.52, 0.6, 0.7) + d * g.sun_color.rgb * ndl);
        }
    }
    var stripe = vec3<f32>(0.5);
    if (m.occ_slot != 0u) {
        if ((m.flags & FLAG_GRASS_PLANAR) != 0u) {
            // The stripe layer (x 2) and the blend layers have no distance fade: the mow stripes reach the horizon.
            let st = unpack2x16float(m.flags).y;
            let wxz = vec2<f32>(i.world.x, i.world.z);
            stripe = to_work(aux_grad(m.occ_slot, pos_tc(wxz, st), pos_tc(dpdx(wxz), st), pos_tc(dpdy(wxz), st)).rgb);
        } else {
            stripe = to_work(tex_mean(m.occ_slot).rgb);
        }
    }
    return light * s.albedo.rgb * fres * stripe * 4.0;
}

// Car paint. Written from a functional specification (clean-room).
// Body (with Fresnel table): diffuse light dimmed by a clear-coat mirror of the hard env cube, metallic
// sparkle and a small sharp sun glint; the paint alpha encodes gloss (0..0.5) and metal (0.5..1).
// Attachments (no table): diffuse light plus alpha-weighted sparkle. The map light below the car only
// applies by day.
fn car_paint(s: Surface, i: VOut, m: Material, env_tex: vec4<f32>, r: vec3<f32>, eye_to_pos: vec3<f32>) -> vec3<f32> {
    let under = select(1.0, g.car_lfm.x, g.car_lfm.y > 0.5);
    let ambient = under * g.ambient_sky.rgb;
    let mirror_rgb = under * to_work(env_tex.rgb);
    let mirror_w = under * env_tex.a;
    let to_sun = g.sun_dir.xyz;
    let aim = saturate(dot(r, to_sun));
    // Exponents: chunk 0x09058001 of the car's hemisphere texture (7, 500), over the defaults 1 and 50 in the exe's shader.
    let sparkle = saturate(g.sun_color.rgb) * pow(aim, 7.0) * s.vis;
    let glint = 2.0 * sparkle * pow(aim, 500.0);
    let facing_sun = select(0.0, 1.0, dot(i.normal, to_sun) > 0.0);
    // LDiffus = ball and spot lights (CarSkinMultiSpecPC3.VHlsl: GbxLight8Ball/Spot, the block lights per vertex)
    // + sun x shadow.
    let direct = g.sun_color.rgb * max(0.0, dot(s.n, to_sun)) * facing_sun * s.sun + select(to_work(i.prelit), vec3<f32>(0.0), g.free.x > 0.5);
    let paint = s.albedo.rgb;
    let a = s.albedo.a;
    if (m.fresnel_slot == 0u) {
        return paint * (ambient + direct) + a * sparkle;
    }
    let gloss = saturate(2.0 * a);
    let metal = saturate(2.0 * a - 1.0);
    // Table rows are stored flipped.
    let grazing = saturate(dot(r, eye_to_pos));
    let coat = to_work(tex_level(m.fresnel_slot, vec2<f32>(0.5, 1.0 - grazing)).rgb).r * gloss;
    let dim = coat * (1.0 - direct.r) * mirror_w;
    return paint * (ambient + direct * (1.0 - metal)) * (1.0 - dim)
        + paint * sparkle * metal
        + coat * mirror_rgb
        + gloss * glint;
}

// Normal maps beyond this distance (m) are mip-averaged to almost flat: skipping the fetch there
// saves most of their cost (0.3 ms at 1080p MSAA 8x on the Arc 140V); a fade hides the edge.
const NORMAL_MAP_FADE: vec2<f32> = vec2<f32>(45.0, 70.0);

// Tangent-space normal map (TDiff_Spec_Nrm: NormalInTgt = tex.agb x 2 - 254/255) without stored
// tangents: cotangent frame from screen derivatives (Schüler 2013). uv0.v is flipped against the
// pack meshes (scene.rs), so the frame uses -v. Derivatives are taken before the distance branch.
fn bumped_normal(n: vec3<f32>, i: VOut, m: Material) -> vec3<f32> {
    let dp1 = dpdx(i.world);
    let dp2 = dpdy(i.world);
    let guv1 = dpdx(i.uv0);
    let guv2 = dpdy(i.uv0);
    let d = distance(i.world, g.cam_pos.xyz);
    if (m.normal_slot == 0u || d >= NORMAL_MAP_FADE.y || (g.modes.w & 1u) != 0u) {
        return n;
    }
    let nt = aux_grad(m.normal_slot, i.uv0, guv1, guv2).agb * 2.0 - vec3<f32>(254.0 / 255.0);
    let duv1 = guv1 * vec2<f32>(1.0, -1.0);
    let duv2 = guv2 * vec2<f32>(1.0, -1.0);
    let dp2perp = cross(dp2, n);
    let dp1perp = cross(n, dp1);
    let tt = dp2perp * duv1.x + dp1perp * duv2.x;
    let bb = dp2perp * duv1.y + dp1perp * duv2.y;
    let inv = inverseSqrt(max(max(dot(tt, tt), dot(bb, bb)), 1e-20));
    let pn = (tt * nt.x + bb * nt.y) * inv + n * nt.z;
    if (dot(pn, pn) <= 1e-8) {
        return n;
    }
    return normalize(mix(normalize(pn), n, smoothstep(NORMAL_MAP_FADE.x, NORMAL_MAP_FADE.y, d)));
}

// CFuncShaderLayerUV `IslandTrafficLightGlow` / `TrafficLightGlow`: kind 3, period 5 s, 3 cells.
const TRAFFIC_GLOW_PERIOD: f32 = 5.0;

// Glow apply of the United start lights (IslandTrafficLightPC1, SpeedAnimatedTrafficLight; added, apply_flags 3): the
// shader's 2x3 transform scales one axis by 1/3 and the layer func steps through the thirds with the clock, like a
// traffic light. Cell 0 is Island's green and Speed's red.
fn traffic_glow(i: VOut, m: Material, dx: vec2<f32>, dy: vec2<f32>) -> vec3<f32> {
    if (m.occ_slot == 0u) {
        return vec3<f32>(0.0);
    }
    let k = floor(3.0 * fract(g.wave.y / TRAFFIC_GLOW_PERIOD));
    var uv: vec2<f32>;
    var gx: vec2<f32>;
    var gy: vec2<f32>;
    if (m.fresnel_slot == 1u) {
        uv = vec2<f32>((i.uv0.x + k) / 3.0, i.uv0.y);
        gx = vec2<f32>(dx.x / 3.0, dx.y);
        gy = vec2<f32>(dy.x / 3.0, dy.y);
    } else {
        uv = vec2<f32>(i.uv0.x, (i.uv0.y + k) / 3.0);
        gx = vec2<f32>(dx.x, dx.y / 3.0);
        gy = vec2<f32>(dy.x, dy.y / 3.0);
    }
    return to_work(aux_grad(m.occ_slot, uv, gx, gy).rgb);
}

// Colour of an opaque surface. Block materials follow TOcc (RG lightmap or none) and TLight (RGB
// lightmap) of, without normal maps (no tangents) and cloud
// maps (clouds x 2 is neutral); occlusion and lighting maps need `uv2`. Self-illuminated
// materials (5.7) are unlit: advert mixed with mask by the mask alpha. All samples happen
// before the branches: derivatives need uniform control flow.
fn lit(s: Surface, i: VOut) -> vec3<f32> {
    let m = materials[i.mat];
    if ((m.flags & FLAG_FENCE) != 0u) {
        return s.albedo.rgb;
    }
    let model = select(shading_model(m), SHADING_BLOCK, shading_model(m) == SHADING_BLOCK_NRM);
    // SelfIllum of `TDiffG_SelfI CSpecL` rides in the occlusion slot on the first UV set.
    let occ_uv = select(i.uv2, i.uv0, (m.flags & FLAG_SELF_ILLUM) != 0u);
    let has_uv2 = (i.class_lm.z & 2u) != 0u;
    // Each map is read only on the paths that use it (blended Rally bridge, 1440p: 0.2 ms for unused reads).
    if (g.modes.x == 6u || g.modes.x == 7u) {
        let light_tex = aux_tex(m.light_slot, i.uv2);
        if (g.modes.x == 6u) {
            return select(vec3<f32>(1.0, 0.0, 1.0), light_tex.rgb, has_uv2 && m.light_slot != 0u);
        }
        return select(vec3<f32>(1.0, 0.0, 1.0), vec3<f32>(light_tex.a), has_uv2 && m.light_slot != 0u);
    }
    var n = s.n;
    if (SHADING == SHADING_BLOCK_NRM) {
        n = bumped_normal(s.n, i, m);
    }
    if (g.modes.x == 10u) {
        return n * 0.5 + 0.5;
    }
    let eye_to_pos = normalize(i.world - g.cam_pos.xyz);
    let r = reflect(eye_to_pos, n);
    if (special(m, FLAG_WINDOWS)) {
        let soft_tex = textureSampleBias(env_reflect, lm_samp, r, m.refl_layer, g.scale.x);
        let w = windows_terms(i, m, n, s.vis);
        return w.x * to_work(soft_tex.rgb) * pow(g.clouds_gain.rgb, vec3<f32>(g.params.z)) + w.y * g.sun_color.rgb;
    }
    if (special(m, FLAG_CAR_GLASS)) {
        return s.albedo.rgb;
    }
    if (model == SHADING_SELF_ILLUM) {
        if (has_uv2 && m.occ_slot != 0u) {
            let occ_tex = aux_tex(m.occ_slot, occ_uv);
            return mix(s.albedo.rgb, to_work(occ_tex.rgb), occ_tex.a);
        }
        return s.albedo.rgb;
    }
    if (model == SHADING_GRASS && (g.modes.w & 2u) == 0u) {
        return grass(s, i, m);
    }
    if (model == SHADING_CAR && (g.modes.w & 4u) == 0u) {
        let soft_tex = textureSampleBias(env_reflect, lm_samp, r, m.refl_layer, g.scale.x);
        return car_paint(s, i, m, soft_tex, r, eye_to_pos);
    }
    if (special(m, FLAG_CSPEC)) {
        // CSpecL: lit diffuse x 2 x clouds (0.5) plus sun colour x specular x gloss x sun shadow
        let spec = pow(clamp(dot(r, g.sun_dir.xyz), 0.0, 1.0), CSPEC_POWER);
        if ((m.flags & FLAG_SELF_ILLUM) != 0u && m.occ_slot != 0u) {
            // Self-illuminated CSpecL: lit diffuse + gloss x specular + self-illumination (no sun colour, no shadow on the gloss)
            return s.albedo.rgb * s.light + vec3<f32>(spec * s.albedo.a) + to_work(aux_tex(m.occ_slot, occ_uv).rgb);
        }
        return s.albedo.rgb * s.light + g.sun_color.rgb * (spec * s.albedo.a * s.vis);
    }
    if (!LEAN && hi_flag(m, FLAG_TRAFFIC_GLOW)) {
        return s.albedo.rgb * s.light + traffic_glow(i, m, dpdx(i.uv0), dpdy(i.uv0));
    }
    if (model != SHADING_BLOCK || g.modes.z == 0u || m.spec_slot == 0u || (g.modes.w & 8u) != 0u) {
        return s.albedo.rgb * s.light;
    }
    // Trilinear like the other maps: anisotropic specular cost 0.15 ms at 1080p for no visible gain.
    // The occlusion map is read only by the RG branch, the lighting map only by the RGB branch (flat and uniform
    // conditions: the quad stays together for the implicit derivatives).
    let spec_tex = aux_tex(m.spec_slot, i.uv0);
    let amb = to_work(textureSampleBias(env_ambient, lm_samp, n, m.amb_layer, g.scale.x).rgb);
    let soft_tex = textureSampleBias(env_reflect, lm_samp, r, m.refl_layer, g.scale.x);
    // Written from a functional specification (clean-room).
    // Diffuse light, soft environment reflection weighted by the fresnel table, and the sun lobe baked into
    // the alpha of the reflection cube. Explicit mip 0 everywhere: this branch is non-uniform.
    let to_eye = -eye_to_pos;
    let gloss_rgb = to_work(spec_tex.rgb);
    let gloss = spec_tex.a;
    let sheen = g.tmvs.x > 0.5 && hi_flag(m, FLAG_ROAD_SHEEN);
    let refl_rgb = to_work(select(soft_tex.rgb, soft_tex.rgb * road_horizon(r), sheen && hi_flag(m, FLAG_ROAD_HORIZON)));
    let sun_lobe = soft_tex.a;
    let view_cos = saturate(dot(to_eye, n));
    // Table rows are stored flipped, hence 1 - gloss.
    let fres_uv = vec2<f32>(view_cos, saturate(1.0 - gloss));
    var fres_raw = block_fresnel(m.fresnel_slot, fres_uv);
    if (sheen) {
        fres_raw = road_sheen(m.fresnel_slot, fres_uv, fres_raw);
    }
    // Suppress reflection where the bumped mirror direction dips below the unbumped surface.
    let front = saturate(4.0 * (dot(r, s.n) + 0.3));
    let fres = to_work(fres_raw.rgb) * front;
    let n_dot_sun = max(0.0, dot(n, g.sun_dir.xyz));
    let facing_sun = select(0.0, 1.0, dot(i.normal, g.sun_dir.xyz) > 0.0);
    let sun_rgb = g.sun_color.rgb;

    if (!LEAN && hi_flag(m, FLAG_NO_AMBIENT)) {
        // `TDiff_Spec_Nrm TLight CSpecSoft NoAmbient PC3.PHlsl`: no lightmap, no ambient cube, and nothing scales the reflection.
        var light = vec3<f32>(0.0);
        if (has_uv2 && m.light_slot != 0u) {
            light = 2.0 * to_work(aux_tex(m.light_slot, i.uv2).rgb);
        }
        let shine = (fres * refl_rgb + (sun_lobe * facing_sun * gloss) * sun_rgb) * gloss_rgb;
        return select(s.albedo.rgb * light, vec3<f32>(0.0), g.modes.x == 9u) + shine;
    }
    if (s.has_lm && g.lm.w < 0.5) {
        // RGB lightmap (sunset / night): the raw texel is the light itself.
        let lm_rgb = s.lm.rgb;
        // Own deviation, matched to captures: flat ground under grazing view gets less soft reflection.
        let view_w = select(view_cos, 1.0, (g.modes.w & 16u) != 0u);
        let soft = fres * refl_rgb * gloss_rgb * saturate(vec3<f32>(0.1) + 2.5 * lm_rgb) * view_w;
        let glint = (sun_lobe * facing_sun * gloss) * sun_rgb * gloss_rgb * saturate(vec3<f32>(0.2) + 2.5 * lm_rgb);
        var occl = 1.0;
        var extra = vec3<f32>(0.0);
        if (has_uv2 && m.light_slot != 0u) {
            let light_tex = aux_tex(m.light_slot, i.uv2);
            occl = light_tex.a;
            extra = to_work(light_tex.rgb);
        }
        if (g.modes.x == 8u) {
            return amb;
        }
        if (g.modes.x == 9u) {
            return soft + glint;
        }
        return s.albedo.rgb * ((amb + lm_rgb) * occl + extra) * s.tlight + soft + glint;
    }

    // RG lightmap (day: R ambient, G sun visibility) or no lightmap.
    var amb_w = 1.0;
    var sun_w = s.sun;
    // The sun lobe keeps LightGenP.g with the shadow buffer too (`SpecIntens *= ShadowSpecular; *= LightGenP.g`).
    var glint_w = s.sun;
    if (s.has_lm) {
        amb_w = g.lm.x + s.lm.r * (g.lm.y - g.lm.x);
        sun_w = sun_rg(s, s.lm.g);
        glint_w = min(s.lm.g * g.lm.z, s.sun);
    }
    var occl = 1.0;
    if (has_uv2 && m.occ_slot != 0u) {
        occl = aux_tex(m.occ_slot, occ_uv).x;
    }
    let diffuse = saturate(amb * amb_w * occl + n_dot_sun * sun_rgb * facing_sun * sun_w);
    let soft = fres * refl_rgb * amb_w * gloss_rgb;
    let glint = sun_lobe * facing_sun * gloss * glint_w;
    // Developer views (renderer DebugView::Ambient / Specular), not part of the shading.
    if (g.modes.x == 8u) {
        return amb;
    }
    if (g.modes.x == 9u) {
        return soft + glint * sun_rgb * gloss_rgb;
    }
    // Order matters: each added term first dims what is already there.
    var c = diffuse * s.albedo.rgb;
    let soft_lum = (soft.r + soft.g + soft.b) / sqrt(3.0);
    c = c * (1.0 - 0.5 * soft_lum) + soft;
    c = c * (1.0 - 0.3 * glint) + glint * sun_rgb * gloss_rgb;
    return c;
}

fn sky_color(dir: vec3<f32>) -> vec3<f32> {
    let h = clamp(dir.y, -1.0, 1.0);
    if (g.sky.y > 0.5) {
        return sky_mood(dir, 0.0, sky_v(dir * g.sky.w));
    }
    let up = pow(clamp(h, 0.0, 1.0), 0.6);
    var c = mix(g.sky_horizon.rgb, g.sky_zenith.rgb, up);
    // below the horizon fade into fog colour
    c = mix(c, g.fog_color.rgb, clamp(-h * 4.0, 0.0, 1.0));
    let sd = max(dot(dir, g.sun_dir.xyz), 0.0);
    c += g.sun_color.rgb * (pow(sd, 900.0) * 3.0 + pow(sd, 12.0) * 0.18);
    return c;
}

// The dome is centred on the stadium, so the position is used as the view direction. The dome is
// not fogged: with the mood's real fog colour (Sunset: CloudsMinColor, pink) a fogged dome is
// flat pink, while the TMVS captures show the SkyColor gradient.
fn sky_dome(i: VOut) -> vec4<f32> {
    var c = sky_mood(normalize(i.world), 0.0, sky_v(i.world));
    let m = materials[i.mat];
    if (m.slot != 0u) {
        let t = mat_tex(m, i.uv0);
        c = mix(c, t.rgb, t.a);
    }
    // Day sky: cloud colour interpolated between its max and min by the cloud alpha, then blended over the gradient;
    // the horizon cloud layer uses the second UV set. FV delivers that set as zeros
    // today, so the layer stays off until the shim exports it.
    if (m.occ_slot != 0u && (i.class_lm.z & 2u) != 0u) {
        let h = aux_tex(m.occ_slot, i.uv2);
        c = mix(c, mix(g.clouds_min.rgb, g.clouds_max.rgb, h.a), h.a);
    }
    //#HOOK dome
    return vec4<f32>(to_out(c), 1.0);
}

fn sky_hash(p: vec3<f32>) -> f32 {
    let q = fract(p * vec3<f32>(0.1031, 0.1030, 0.0973));
    let r = q + dot(q, q.yzx + 33.33);
    return fract((r.x + r.y) * r.z);
}

// SkyGradV is sampled with v linear in the dome position height: v = 1 - height / dome top (g.sky.w). Off the dome
// (reflections) the direction is scaled to the dome top, which overestimates v for flat domes.
fn sky_v(p: vec3<f32>) -> f32 {
    if (g.sky.w <= 0.0) {
        return 1.0 - clamp(normalize(p).y, 0.0, 1.0);
    }
    return 1.0 - clamp(p.y / g.sky.w, 0.0, 1.0);
}

// Flare, moon disc and stars are approximations; TM draws them as separate textured objects.
fn sky_mood(dir: vec3<f32>, fog_amount: f32, v: f32) -> vec3<f32> {
    let f = v * 15.0;
    let i0 = u32(floor(f));
    let i1 = min(i0 + 1u, 15u);
    let row = mix(g.sky_grad[i0], g.sky_grad[i1], fract(f));
    var c = mix(row.rgb, g.fog_color.rgb, max(clamp(-dir.y * 4.0, 0.0, 1.0), fog_amount));
    let ang = acos(clamp(dot(dir, g.sun_dir.xyz), -1.0, 1.0));
    // FlareAngularSize taken as the glow radius (matches the TMVS capture of C15 by eye).
    let radius = max(g.sky.x, 1e-4);
    if (g.sky.z > 0.5) {
        let disc = radius * 0.5;
        c += g.sun_color.rgb * (1.0 - smoothstep(disc * 0.8, disc, ang));
        let p = dir * 260.0;
        let cell = floor(p);
        let star = step(0.996, sky_hash(cell)) * (1.0 - smoothstep(0.1, 0.35, length(fract(p) - 0.5)));
        c += vec3<f32>(star * row.a * 0.8);
    } else {
        let t = clamp(1.0 - ang / radius, 0.0, 1.0);
        c += g.sun_color.rgb * (t * t * 1.1 + smoothstep(0.94, 0.98, t) * 0.8);
    }
    return c;
}

fn finish(s: Surface, i: VOut, c: vec3<f32>, alpha: f32) -> vec4<f32> {
    var o: vec3<f32>;
    switch g.modes.x {
        case 1u: { o = s.albedo.rgb; }
        case 2u: { o = s.light * 0.5; }
        case 3u: { o = class_color(i.class_lm.x) * (0.45 + 0.55 * max(dot(s.n, g.sun_dir.xyz), 0.0)); }
        case 4u: { o = vec3<f32>(f32((i.mat % 16u) * 16u + 8u), f32(((i.mat / 16u) % 16u) * 16u + 8u), 0.0) / 255.0; }
        case 5u: { o = s.lm.rgb; }
        case 6u, 7u, 8u, 9u, 10u: { o = c; }
        default: {
            o = c;
            if (g.car_lamp_n.x > 0.0) {
                o *= car_lamp_shade(i.world, s.n);
            }
            o = mix(o, g.fog_color.rgb, fog_factor(i.world));
        }
    }
    return vec4<f32>(to_out(o), alpha);
}

// Depth pre-pass (renderer `Pipelines::prepass`): colour writes masked off.
@fragment
fn fs_depth() -> @location(0) vec4<f32> {
    return vec4<f32>(0.0);
}

@fragment
fn fs_opaque(i: VOut) -> @location(0) vec4<f32> {
    // Grass blades (VDep Fence) are cut-outs and never reach the opaque pipelines; their branch in `surface` cost
    // registers in every opaque pixel (C15 1440p, GTX 1080 Ti: 0.15 ms).
    let s = surface_plain(i);
    //#HOOK spots
    return finish(s, i, lit(s, i), 1.0);
}

// Mirrored world for the water reflection: only what lies above the water level, cut-outs
// tested like fs_alphatest. Diffuse light only (no specular): the targets are half size and
// seen distorted.
@fragment
fn fs_reflect(i: VOut) -> @location(0) vec4<f32> {
    if (i.world.y < g.wave.x - 0.05) {
        discard;
    }
    let s = surface(i);
    let m = materials[i.mat];
    if ((m.kind & 0xffu) == CLASS_ALPHATEST && s.albedo.a < fract(m.alpha_ref)) {
        discard;
    }
    return finish(s, i, s.albedo.rgb * s.light, 1.0);
}

// fs_reflect for opaque groups wholly above the water level: neither of its discards can fire there, and without
// them the hardware keeps its early depth test.
@fragment
fn fs_reflect_solid(i: VOut) -> @location(0) vec4<f32> {
    let s = surface_plain(i);
    return finish(s, i, s.albedo.rgb * s.light, 1.0);
}

const WATER_DEPTH_RANGE: f32 = 64.0;

// Water fog in place of the scene's in the refraction pass (standard shaders 0x1a-0x1f, FogVPos `EyeWaterLen`): the part
// of the view ray that runs through the water picks the row of SeaWaterFog.tga, blended by its alpha.
fn water_fog(c: vec3<f32>, world: vec3<f32>) -> vec3<f32> {
    if (g.sea.x == 0.0) {
        return mix(c, g.fog_color.rgb, fog_factor(world));
    }
    let to = world - g.cam_pos.xyz;
    let depth = max(g.wave.x - world.y, 1e-4);
    let way = length(to) * depth / max(depth, -to.y);
    let t = min(way * g.sea.x, 1.0) * 32.0;
    let k = min(u32(t), 31u);
    let f = mix(g.sea_fog[k], g.sea_fog[k + 1u], t - f32(k));
    return mix(c, f.rgb, f.a);
}

// `finish` with the water's fog.
fn finish_under(s: Surface, i: VOut, c: vec3<f32>, alpha: f32) -> vec4<f32> {
    if (g.sea.x == 0.0 || g.modes.x != 0u) {
        return finish(s, i, c, alpha);
    }
    var o = c;
    if (g.car_lamp_n.x > 0.0) {
        o *= car_lamp_shade(i.world, s.n);
    }
    return vec4<f32>(to_out(water_fog(o, i.world)), alpha);
}

// What the refraction target shows where nothing was drawn: `BitmapClearSetUV` clears it with the deepest
// row of the same picture.
fn water_deepest() -> vec3<f32> {
    return select(g.sea_fog[32].rgb, g.fog_color.rgb, g.sea.x == 0.0);
}

fn refraction_at(uv: vec2<f32>) -> vec4<f32> {
    let half_texel = 0.5 / vec2<f32>(textureDimensions(refr_tex));
    return textureSampleLevel(refr_tex, lin_samp, min(clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0)) * g.sea.yz, g.sea.yz - half_texel), 0.0);
}

struct UnderOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) height: f32,
};

// Camera below the water (analysis of the original executable): the refraction target over the whole picture, cut off where the
// near plane leaves the water.
@vertex
fn vs_under(@builtin(vertex_index) vi: u32) -> UnderOut {
    let p = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u)) * 2.0 - 1.0;
    return UnderOut(vec4<f32>(p, 1.0, 1.0), vec2<f32>(0.5, -0.5) * p + 0.5, g.under.x + g.under.y * p.x + g.under.z * p.y);
}

@fragment
fn fs_under(i: UnderOut) -> @location(0) vec4<f32> {
    if (i.height > 0.0) {
        discard;
    }
    return vec4<f32>(refraction_at(i.uv).rgb, 1.0);
}

@fragment
fn fs_refract(i: VOut) -> @location(0) vec4<f32> {
    let depth = g.wave.x - i.world.y;
    if (depth < -0.05) {
        discard;
    }
    let s = surface(i);
    let m = materials[i.mat];
    if ((m.kind & 0xffu) == CLASS_ALPHATEST && s.albedo.a < fract(m.alpha_ref)) {
        discard;
    }
    let c = water_fog(s.albedo.rgb * s.light, i.world);
    return vec4<f32>(to_out(c), max(depth / WATER_DEPTH_RANGE, 1.0 / 255.0));
}

// fs_refract for opaque and underwater groups wholly below the water level (no discard can fire, see fs_reflect_solid).
@fragment
fn fs_refract_solid(i: VOut) -> @location(0) vec4<f32> {
    let depth = g.wave.x - i.world.y;
    let s = surface_plain(i);
    let c = water_fog(s.albedo.rgb * s.light, i.world);
    return vec4<f32>(to_out(c), max(depth / WATER_DEPTH_RANGE, 1.0 / 255.0));
}

// Cars and moving parts below the water level (`encode_dyn_refraction`), lit like in the main pass.
@fragment
fn fs_refract_moving(i: VOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let depth = g.wave.x - i.world.y;
    if (depth < 0.0 || (!front && (materials[i.mat].flags & FLAG_ONE_SIDED) != 0u)) {
        discard;
    }
    let s = surface(i);
    let m = materials[i.mat];
    if ((m.kind & 0xffu) == CLASS_ALPHATEST && s.albedo.a < fract(m.alpha_ref)) {
        discard;
    }
    return finish_under(s, i, lit(s, i), max(depth / WATER_DEPTH_RANGE, 1.0 / 255.0));
}

@fragment
fn fs_refract_blend(i: VOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    if (i.world.y > g.wave.x || (!front && (materials[i.mat].flags & FLAG_ONE_SIDED) != 0u)) {
        discard;
    }
    let s = surface_plain(i);
    return finish_under(s, i, lit(s, i), s.albedo.a);
}

@fragment
fn fs_refract_ghost_glass(i: VOut) -> @location(0) vec4<f32> {
    if (i.world.y > g.wave.x) {
        discard;
    }
    return ghost_glass(i);
}

@fragment
fn fs_alphatest(i: VOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    if (!front && (materials[i.mat].flags & FLAG_ONE_SIDED) != 0u) {
        discard;
    }
    let s = surface(i);
    let r = fract(materials[i.mat].alpha_ref);
    if (s.albedo.a < r) {
        discard;
    }
    //#HOOK cutout
    return finish(s, i, lit(s, i), 1.0);
}

// Scenery cut-outs (renderer SHADING_CUT) in two passes: the first writes the depth of the covered samples only, the second
// shades at equal depth without discard, so it keeps the early depth test and shades each pixel about once. Both need
// bit-identical positions.
struct CutDepthOut {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) uv0: vec2<f32>,
    @location(1) alpha: f32,
    @location(2) @interpolate(flat) mat: u32,
};

// VOut with an invariant position; locations as there.
struct CutOut {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(3) uv0: vec2<f32>,
    @location(4) uv_lm: vec2<f32>,
    @location(5) @interpolate(flat) mat: u32,
    @location(6) @interpolate(flat) class_lm: vec3<u32>,
    @location(7) tint: vec4<f32>,
    @location(8) uv2: vec2<f32>,
    @location(9) fence_uv: vec2<f32>,
    @location(10) fence_eye: vec2<f32>,
    @location(11) prelit: vec3<f32>,
};

@vertex
fn vs_cut_depth(v: VIn) -> CutDepthOut {
    let w = world_vertex(v);
    let m = materials[w.mat];
    var o: CutDepthOut;
    o.clip = w.clip;
    o.uv0 = w.uv0;
    // The factors `surface_plain` puts on the texture's alpha.
    o.alpha = m.color.a * select(1.0, w.color.a, (m.flags & FLAG_VERTEX_ALPHA) != 0u) * w.tint.a;
    o.mat = w.mat;
    return o;
}

@vertex
fn vs_cut_color(v: VIn) -> CutOut {
    let w = world_vertex(v);
    return CutOut(w.clip, w.world, w.normal, w.color, w.uv0, w.uv_lm, w.mat, w.class_lm, w.tint, w.uv2, w.fence_uv, w.fence_eye, w.prelit);
}

@fragment
fn fs_cut_depth_a2c(i: CutDepthOut) -> @location(0) vec4<f32> {
    let m = materials[i.mat];
    let t = mat_tex(m, i.uv0).a * i.alpha;
    let a = clamp((t - fract(m.alpha_ref)) / max(fwidth(t), 1e-4) + 0.5, 0.0, 1.0);
    return vec4<f32>(0.0, 0.0, 0.0, a * select(1.0, t, hi_flag(m, FLAG_BLEND_EDGES)));
}

@fragment
fn fs_cut_depth(i: CutDepthOut) -> @location(0) vec4<f32> {
    let m = materials[i.mat];
    if (mat_tex(m, i.uv0).a * i.alpha < fract(m.alpha_ref)) {
        discard;
    }
    return vec4<f32>(0.0);
}

// The same two passes for the water mirror; its colour comes from `fs_reflect_solid`.
struct CutMirrorOut {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) uv0: vec2<f32>,
    @location(1) alpha: f32,
    @location(2) @interpolate(flat) mat: u32,
    @location(3) height: f32,
};

@vertex
fn vs_cut_depth_refl(v: VIn) -> CutMirrorOut {
    let c = vs_cut_color_mirrored(v);
    return CutMirrorOut(c.clip, c.uv0, materials[c.mat].color.a * select(1.0, c.color.a, (materials[c.mat].flags & FLAG_VERTEX_ALPHA) != 0u) * c.tint.a, c.mat, c.world.y);
}

@vertex
fn vs_cut_color_refl(v: VIn) -> CutOut {
    return vs_cut_color_mirrored(v);
}

fn vs_cut_color_mirrored(v: VIn) -> CutOut {
    let w = world_vertex(v);
    return CutOut(g.refl_view_proj * vec4<f32>(w.world, 1.0), w.world, w.normal, w.color, w.uv0, w.uv_lm, w.mat, w.class_lm, w.tint, w.uv2, w.fence_uv, w.fence_eye, w.prelit);
}

@fragment
fn fs_cut_depth_refl(i: CutMirrorOut) -> @location(0) vec4<f32> {
    let m = materials[i.mat];
    if (i.height < g.wave.x - 0.05 || mat_tex(m, i.uv0).a * i.alpha < fract(m.alpha_ref)) {
        discard;
    }
    return vec4<f32>(0.0);
}

@fragment
fn fs_cut_color(i: VOut) -> @location(0) vec4<f32> {
    let s = surface_plain(i);
    //#HOOK cutout
    return finish(s, i, lit(s, i), 1.0);
}

// Alpha to coverage: sharpened alpha gives soft cutout edges without sorting.
@fragment
fn fs_alphatest_a2c(i: VOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    if (!front && (materials[i.mat].flags & FLAG_ONE_SIDED) != 0u) {
        discard;
    }
    let s = surface(i);
    let r = fract(materials[i.mat].alpha_ref);
    var a = clamp((s.albedo.a - r) / max(fwidth(s.albedo.a), 1e-4) + 0.5, 0.0, 1.0);
    // Blades: the plain alpha is the coverage. Their shader has neither the alpha-test nor the blend bit, and the
    // original shows them translucent, with less contrast the smaller they get.
    if ((materials[i.mat].flags & FLAG_FENCE) != 0u) {
        a = s.albedo.a;
    }
    if (hi_flag(materials[i.mat], FLAG_BLEND_EDGES)) {
        a *= s.albedo.a;
    }
    if (a <= 0.0) {
        discard;
    }
    //#HOOK coverage
    return finish(s, i, lit(s, i), a);
}

@fragment
fn fs_blend(i: VOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let m = materials[i.mat];
    if (!front && (m.flags & FLAG_ONE_SIDED) != 0u) {
        discard;
    }
    // The alpha `surface_plain` will give, where it comes from uv0 alone. At 0 the fragment leaves colour and alpha of
    // the target unchanged under ALPHA_BLENDING, so it is dropped before the shadow taps and the lighting
    // (RallyA3 1440p: the tree walls and bushes are mostly empty texels).
    if ((m.flags & (FLAG_POS_UV | FLAG_GRASS_PLANAR)) == 0u && !special(m, FLAG_WINDOWS | FLAG_CAR_GLASS)) {
        let a = select(mat_tex(m, i.uv0).a * m.color.a, 1.0, (i.class_lm.z & 1u) != 0u) * i.tint.a;
        if (a == 0.0) {
            discard;
        }
    }
    // Blended classes never carry grass blades (`classify_desc`): the fence branch of `surface` only costs registers.
    let s = surface_plain(i);
    return finish(s, i, lit(s, i), s.albedo.a);
}

// Own best-run ghost (renderer INSTANCE_GHOST_GLASS): the original's empty replacement
// shader runs the fixed-function light on a white material, saturate(ambient + sun x max(0, N.L)) in gamma space, alpha
// from the material colour (the tint). Per pixel here, per vertex in the original. No texture, specular, reflection
// or received shadow; fogged like the world. The pipeline culls back faces (one-sided).
@fragment
fn fs_ghost_glass(i: VOut) -> @location(0) vec4<f32> {
    return ghost_glass(i);
}

fn ghost_glass(i: VOut) -> vec4<f32> {
    let nl = length(i.normal);
    let n = select(vec3<f32>(0.0, 1.0, 0.0), i.normal / nl, nl > 1e-5);
    let gamma = vec3<f32>(1.0 / g.params.z);
    let amb = pow(max(g.ambient_sky.rgb, vec3<f32>(0.0)), gamma);
    let sun = pow(max(g.sun_color.rgb, vec3<f32>(0.0)), gamma);
    let c = to_work(saturate(amb + sun * max(dot(n, g.sun_dir.xyz), 0.0)));
    var s: Surface;
    s.albedo = vec4<f32>(1.0, 1.0, 1.0, i.tint.a);
    s.light = c;
    s.n = n;
    return finish(s, i, c, i.tint.a);
}

// TMVS GhostTint (plugin.cpp:3350 ghostColourShader): one colour and alpha over the ghost's own draw, unfogged.
@fragment
fn fs_ghost_tint(i: VOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    if (!front && (materials[i.mat].flags & FLAG_ONE_SIDED) != 0u) {
        discard;
    }
    return vec4<f32>(to_out(to_work(g.ghost_tint.rgb)), g.ghost_tint.a);
}

// One/One blending: fades out in fog instead of tinting.
@fragment
fn fs_additive(i: VOut) -> @location(0) vec4<f32> {
    let start_glow = (materials[i.mat].flags & FLAG_START_GLOW) != 0u;
    var j = i;
    if (start_glow) {
        // StadiumStartSign.FuncShader (TransSubTexture, 3 sub-textures, one per line): each lamp quad spans the
        // 3x3 atlas along u (lens = u third), the countdown picks the v third; the lit lens is the diagonal cell.
        // g.wave.w: 3 green, 2 yellow, 1 red, 0 none; atlas rows 0 green, 1 yellow, 2 red.
        j.uv0 = vec2<f32>(i.uv0.x, (i.uv0.y + clamp(3.0 - g.wave.w, 0.0, 2.0)) / 3.0);
    }
    let s = surface(j);
    if (g.modes.x != 0u) {
        return finish(s, i, s.albedo.rgb, 1.0);
    }
    let fade = 1.0 - fog_factor(i.world);
    if (start_glow && g.wave.w < 0.5) {
        return vec4<f32>(0.0);
    }
    // source factor One (`TSelfI Add`) ignores the texture alpha; SrcAlpha (`TAdd`) uses it
    let a = select(s.albedo.a, 1.0, (materials[i.mat].flags & FLAG_SRC_ONE) != 0u);
    return vec4<f32>(to_out(s.albedo.rgb * a * fade), 0.0);
}

fn block_fresnel(slot: u32, uv: vec2<f32>) -> vec4<f32> {
    if (slot != 0u) {
        return tex_level(slot, uv);
    }
    return textureSampleLevel(env_fresnel, lm_samp, uv, 0.0);
}

// TMVS RoadSheenFix (plugin.cpp:4549-4643, constants :4629): below column 0.6 (x = dot(eye, n)) each texel held at
// most at that column's and cut towards grazing to a quarter, and below 0.15 faded on to a tenth. Deviation: applied to
// the filtered read, not to a point-sampled 8-bit copy of the table.
fn road_sheen(slot: u32, uv: vec2<f32>, v: vec4<f32>) -> vec4<f32> {
    var o = v;
    if (uv.x < 0.6) {
        o = min(o, block_fresnel(slot, vec2<f32>(0.6, uv.y))) * mix(0.25, 1.0, uv.x / 0.6);
    }
    return o * mix(0.1, 1.0, smoothstep(0.0, 0.15, uv.x));
}

// ... and the reflection cube's horizon (plugin.cpp:4723-4732): directions within about 17 degrees of level at 70 %.
// Deviation: applied at the read's direction, not to the cube's texels.
fn road_horizon(d: vec3<f32>) -> f32 {
    return mix(0.7, 1.0, smoothstep(0.05, 0.3, abs(normalize(d).y)));
}

// Normal of the sea (y up) from the map the game computes at load (texture.rs `sea_normal_map`), read with the
// anisotropic sampler (bitmap filter 3 in SeaTransPC3.Shader): at grazing view it keeps the fine levels whose ripples
// break up the mirror image. The white stand-in texture (b = 1) is flat.
fn sea_normal(slot: u32, uv: vec2<f32>) -> vec3<f32> {
    let t = albedo_tex(slot, uv);
    let d = (t.rg * 2.0 - vec2<f32>(256.0 / 255.0)) * step(t.b, 0.5);
    return vec3<f32>(d.x, sqrt(max(1.0 - dot(d, d), 0.0)), d.y);
}

// Smooth ripples of the improved look and of TMVS WaterCalm, from the height in alpha: water map texel (512 x 512)
// and the amplitude of the engine's conversion.
const WATER_TEXEL: f32 = 1.0 / 512.0;
const WATER_AMPLITUDE: f32 = 4.0;
// Reflected rays are projected at this distance: the reflection holds only the far background.
const WATER_REFL_DIST: f32 = 2000.0;

// Normal (y up) from forward differences of the height.
fn water_normal(slot: u32, uv: vec2<f32>) -> vec3<f32> {
    let h = aux_tex(slot, uv).a;
    let hx = aux_tex(slot, uv + vec2<f32>(WATER_TEXEL, 0.0)).a;
    let hz = aux_tex(slot, uv + vec2<f32>(0.0, WATER_TEXEL)).a;
    let d = vec2<f32>(hx - h, hz - h) * WATER_AMPLITUDE;
    return normalize(vec3<f32>(-d.x, 1.0, -d.y));
}

// TMVS WaterCalm (plugin.cpp:4044-4085): the normal map read g.tmvs.y levels softer, not finer than level g.tmvs.z
// (lod bias and MAXMIPLEVEL), its slopes drawn towards their mean (0 on a tiling map) by g.tmvs.w (calmNormalCopy). The
// level is set through the gradients (lin_samp has no anisotropy: the longer one picks it). Deviation: our height map's
// softer levels instead of the game's normal map's; their slopes agree to first order.
fn water_normal_calm(slot: u32, uv: vec2<f32>, gx: vec2<f32>, gy: vec2<f32>) -> vec3<f32> {
    let h = aux_grad(slot, uv, gx, gy).a;
    let hx = aux_grad(slot, uv + vec2<f32>(WATER_TEXEL, 0.0), gx, gy).a;
    let hz = aux_grad(slot, uv + vec2<f32>(0.0, WATER_TEXEL), gx, gy).a;
    let d = vec2<f32>(hx - h, hz - h) * WATER_AMPLITUDE * g.tmvs.w;
    return normalize(vec3<f32>(-d.x, 1.0, -d.y));
}

// Refraction colour of Rally's lakes [M]: the deepest row of Techno\Media\Texture\Image\SeaWaterFog.tga is
// (49, 51, 52) / 255, but with it the lakes of capture 006 come out at (63, 64, 67) against the original's (33, 36, 41); this grey gives (39, 39, 43).
const WATER_DEEP: vec3<f32> = vec3<f32>(0.07, 0.075, 0.085);

// The water's refraction fades into the fog colour below this slope of the view ray (|E.y|) and
// beyond this distance (m).
const REFRACTION_FADE: vec4<f32> = vec4<f32>(0.04, 0.12, 1500.0, 3000.0);

const REFRAC_PERTUB: f32 = 0.1;

// Sea: two scrolling layers of the bump map, reflection over the mirrored background
// (Reflect), fresnel from the fresnel table at E.N, output refraction and reflection mixed by fresnel, times the vertex colour.
// The refraction target is the scene already drawn behind the surface (blended with
// 1 - fresnel, without the shader's 0.1 perturbation).
@fragment
fn fs_water(i: VOut) -> @location(0) vec4<f32> {
    let s = surface(i);
    let m = materials[i.mat];
    let t = g.wave.y;
    let tc = i.world.xz * 0.05;
    let uv0 = tc - 0.01 * t * vec2<f32>(1.27389, -0.8975) * 0.5;
    let uv1 = tc + vec2<f32>(0.01 * t);
    var n0: vec3<f32>;
    var n1: vec3<f32>;
    if (g.tmvs.y > 0.0) {
        let gx = dpdx(tc);
        let gy = dpdy(tc);
        let lod = log2(max(max(length(gx), length(gy)), 1e-8) / WATER_TEXEL);
        let k = exp2(max(lod + g.tmvs.y, g.tmvs.z) - lod);
        n0 = water_normal_calm(m.normal_slot, uv0, gx * k, gy * k);
        n1 = water_normal_calm(m.normal_slot, uv1, gx * k, gy * k);
    } else {
        n0 = sea_normal(m.normal_slot, uv0);
        n1 = sea_normal(m.normal_slot, uv1);
        //#HOOK sea
    }
    var n = normalize(n0 + n1);
    let e = normalize(g.cam_pos.xyz - i.world);
    if ((m.flags & FLAG_MULTI_Y) != 0u) {
        // Multi-Y sea: horizontal normal bump scaled by pow(mirror alpha along the upward reflection, 6): no bump where the flat mirror
        // sees nothing of the world.
        let r0 = reflect(-e, vec3<f32>(0.0, 1.0, 0.0));
        let rc0 = g.refl_view_proj * vec4<f32>(i.world + r0 * WATER_REFL_DIST, 1.0);
        let ruv0 = clamp(vec2<f32>(0.5, -0.5) * rc0.xy / max(rc0.w, 1e-3) + 0.5, vec2<f32>(0.0), vec2<f32>(1.0));
        let bump = pow(select(0.0, textureSampleLevel(refl_tex, lin_samp, ruv0, 0.0).a, g.wave.z > 0.5 && rc0.w > 0.0), 6.0);
        let sum = n0 + n1;
        n = normalize(vec3<f32>(sum.x * bump, sum.y, sum.z * bump));
    }
    let r = reflect(-e, n);
    let rc = g.refl_view_proj * vec4<f32>(i.world + r * WATER_REFL_DIST, 1.0);
    let ruv = vec2<f32>(0.5, -0.5) * rc.xy / max(rc.w, 1e-3) + 0.5;
    // The shader's tex2Dbias: the level of the screen derivatives (written out, lm_samp clamps but is anisotropic) plus
    // MipLodBias = min(0.000003 * distance^2, 2.7), never finer than the game's own 512 x 512 image.
    let rsize = vec2<f32>(textureDimensions(refl_tex));
    let rdx = dpdx(ruv) * rsize;
    let rdy = dpdy(ruv) * rsize;
    let eye = g.cam_pos.xyz - i.world;
    let rlod = 0.5 * log2(max(max(dot(rdx, rdx), dot(rdy, rdy)), 1e-8)) + min(0.000003 * dot(eye, eye), 2.7);
    let rt = textureSampleLevel(refl_tex, lm_samp, ruv, max(rlod, g.free.z));
    let cover = select(0.0, rt.a, g.wave.z > 0.5 && rc.w > 0.0);
    let refl = mix(sky_color(r), from_out(rt.rgb), cover);
    let edn = clamp(dot(e, n), 0.0, 1.0);
    let vc = to_work(i.color.rgb);
    // Flat lake: flat normal (no bump map), base mixed with the reflection by 0.6 * (1 - E.N)^2, opaque
    if ((m.flags & FLAG_FLAT_LAKE) != 0u) {
        let ef = clamp(e.y, 0.0, 1.0);
        let c = mix(vec3<f32>(0.22, 0.196, 0.1455), refl, 0.6 * (1.0 - ef) * (1.0 - ef)) * vc;
        return finish(s, i, c, 1.0);
    }
    // The table is radial (0.13 in the centre, 0.59 from r = 0.4 on). Read at r = sin/2 like a
    // projected eye vector; a lookup on the (E.N, E.N) diagonal would rise again
    // to 0.59 when looking straight down and turn steep views into a mirror.
    let f_tab = tex_level(m.fresnel_slot, vec2<f32>(0.5 + 0.5 * sqrt(1.0 - edn * edn), 0.5)).r;
    let fr = select((1.0 - edn) * (1.0 - edn), f_tab, m.fresnel_slot != 0u);
    // Output: refraction and reflection mixed by F, times the vertex colour. The refraction target is read along the
    // view direction bent by n.xz * RefracPertub (SeaTransPC3.PHlsl), so the shift does not shrink with the distance;
    // where the shifted texel shows nothing below the water (a pier, the shore) the unshifted one is used.
    let sc = g.view_proj * vec4<f32>(i.world, 1.0);
    let suv = vec2<f32>(0.5, -0.5) * sc.xy / sc.w + 0.5;
    let bent = g.view_proj * vec4<f32>(g.cam_pos.xyz - e + vec3<f32>(n.x, 0.0, n.z) * REFRAC_PERTUB, 1.0);
    var under = refraction_at(vec2<f32>(0.5, -0.5) * bent.xy / max(bent.w, 1e-3) + 0.5);
    if (under.a == 0.0) {
        under = refraction_at(suv);
    }
    var refr = select(water_deepest(), from_out(under.rgb), under.a > 0.0);
    if (g.sea.x == 0.0) {
        // Without the water's own fog the edge of the map's sea floor would show as a stepped line near the horizon.
        let to_pos = i.world - g.cam_pos.xyz;
        let far = max(
            1.0 - smoothstep(REFRACTION_FADE.x, REFRACTION_FADE.y, abs(normalize(to_pos).y)),
            smoothstep(REFRACTION_FADE.z, REFRACTION_FADE.w, length(to_pos)),
        );
        refr = mix(refr, g.fog_color.rgb, far);
    }
    if ((m.flags & FLAG_MULTI_Y) != 0u) {
        refr = WATER_DEEP;
    }
    if (g.wave.z < 0.5) {
        let lum = dot(vc, vec3<f32>(0.299, 0.587, 0.114));
        let a = clamp(1.0 - (1.0 - fr) * lum, 1e-3, 1.0);
        return finish(s, i, refl * vc * fr / a, a);
    }
    //#HOOK water
    return finish(s, i, mix(refr, refl, fr) * vc, 1.0);
}

// Sky (fixed-function applies): the Clouds ceiling on
// the first set through the apply's 2x3 transform, the Panorama on the second set (coord_index 0x8000) over it by
// its alpha (0 at the zenith), times the vertex colour (Vertex Lighting apply). The ceiling scrolls by the shader's
// CFuncShaderLayerUV (offset + speed * time, material.rs UvAnim).
fn sky_panorama(i: VOut) -> vec4<f32> {
    let m = materials[i.mat];
    let pano = albedo_tex(m.slot, i.uv2);
    var c = pano.rgb;
    if (m.occ_slot != 0u) {
        let scale = vec2<f32>(bitcast<f32>(m.fresnel_slot), bitcast<f32>(m.normal_slot));
        let offset = unpack2x16float(m.amb_layer) + unpack2x16float(m.refl_layer) * g.wave.y;
        c = mix(aux_tex(m.occ_slot, i.uv0 * scale + offset).rgb, pano.rgb, pano.a);
    }
    //#HOOK pano
    return vec4<f32>(to_out(to_work(c * m.color.rgb * i.tint.rgb) * to_work(i.color.rgb)), 1.0);
}

// Background layer is unlit; alpha only for transparent materials.
@fragment
fn fs_background(i: VOut) -> @location(0) vec4<f32> {
    if (hi_flag(materials[i.mat], FLAG_SKY_PANORAMA) && (i.class_lm.z & 2u) != 0u && g.modes.x == 0u) {
        return sky_panorama(i);
    }
    if (g.sky.y > 0.5 && (materials[i.mat].flags & 1u) != 0u && g.modes.x == 0u) {
        return sky_dome(i);
    }
    let s = surface(i);
    let cls = materials[i.mat].kind & 0xffu;
    let a = select(1.0, s.albedo.a, cls >= CLASS_WATER || cls == CLASS_ALPHATEST || cls == CLASS_DECAL);
    var c = s.albedo.rgb * to_work(i.color.rgb);
    if (g.modes.x == 3u) {
        c = class_color(CLASS_SKY);
    }
    return vec4<f32>(to_out(c), a);
}

@fragment
fn fs_wire(i: VOut) -> @location(0) vec4<f32> {
    return vec4<f32>(to_out(class_color(i.class_lm.x) * 0.9), 1.0);
}

// Procedural sky: fullscreen triangle at depth 0 (far, reversed depth).
struct SkyOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

@vertex
fn vs_sky(@builtin(vertex_index) vi: u32) -> SkyOut {
    let x = f32((vi << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(vi & 2u) * 2.0 - 1.0;
    var o: SkyOut;
    o.clip = vec4<f32>(x, y, 0.0, 1.0);
    o.ndc = vec2<f32>(x, y);
    return o;
}

@fragment
fn fs_sky(i: SkyOut) -> @location(0) vec4<f32> {
    let p = g.inv_sky_view_proj * vec4<f32>(i.ndc, 1.0, 1.0);
    let dir = normalize(p.xyz / p.w);
    var c = sky_color(dir);
    if (g.modes.x == 3u) {
        c = class_color(CLASS_SKY);
    }
    return vec4<f32>(to_out(c), 1.0);
}

// Rally tree leaves (`CPlugVisualSprite`, high-quality sprite shader,
//): camera-facing quads expanded here, lit by the position inside the batch's
// bounding box (a sphere of light and occlusion), not by normals.
struct SpriteCam {
    right: vec4<f32>,
    up: vec4<f32>,
};
@group(2) @binding(0) var<uniform> sprite_cam: SpriteCam;
// 8 vec4 per batch: three transform rows, bbox scale, bbox bias, (columns, rows, near, far), (material bits), spare
@group(2) @binding(1) var<storage, read> sprite_batches: array<vec4<f32>>;
// Leaf lighting by position in the batch (written from a functional specification, clean-room):
// eye distance (in half box sizes) over which the inner occlusion fades, its gain, the floor of the
// shadow-map term and the cap of ambient + sun.
const LEAF_OCC_RANGE: f32 = 15.0;
const LEAF_OCC_GAIN: f32 = 1.5;
const LEAF_SHADOW_MIN: f32 = 0.55;
const LEAF_SHADOW_SPAN: f32 = 0.45;
const LEAF_LIGHT_CAP: f32 = 1.25;

struct SpriteIn {
    @location(0) pos_size: vec4<f32>,
    @location(1) ids: vec2<u32>,
};

struct SpriteOut {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) pos01: vec4<f32>,
    @location(2) world: vec3<f32>,
    @location(3) @interpolate(flat) ldir: vec3<f32>,
    @location(4) @interpolate(flat) mat: u32,
};

// Point from world space into the batch's own space (rotation times uniform scale, inverted).
fn batch_local(x: vec3<f32>, c0: vec3<f32>, c1: vec3<f32>, c2: vec3<f32>, shift: vec3<f32>) -> vec3<f32> {
    let d = x - shift;
    return vec3<f32>(dot(c0, d), dot(c1, d), dot(c2, d)) / max(dot(c0, c0), 1e-8);
}

fn sprite_centre(v: SpriteIn) -> vec3<f32> {
    let base = v.ids.x * 8u;
    let centre_h = vec4<f32>(v.pos_size.xyz, 1.0);
    return vec3<f32>(dot(sprite_batches[base], centre_h), dot(sprite_batches[base + 1u], centre_h), dot(sprite_batches[base + 2u], centre_h));
}

@vertex
fn vs_sprite(v: SpriteIn, @builtin(vertex_index) vi: u32) -> SpriteOut {
    let atlas = sprite_batches[v.ids.x * 8u + 5u];
    let centre = sprite_centre(v);
    let dist = length(centre - g.cam_pos.xyz);
    if (dist < atlas.z || (atlas.w > 0.0 && dist >= atlas.w)) {
        var o: SpriteOut;
        o.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        return o;
    }
    var o = sprite_corner(v, vi, centre, g.cam_pos.xyz, sprite_cam.right.xyz, sprite_cam.up.xyz);
    o.clip = g.view_proj * vec4<f32>(o.world, 1.0);
    return o;
}

// The water mirror sees the leaves from the mirrored camera; its draws hold only the coarsest level (`Sprites::mirror`).
@vertex
fn vs_sprite_refl(v: SpriteIn, @builtin(vertex_index) vi: u32) -> SpriteOut {
    let flip = vec3<f32>(1.0, -1.0, 1.0);
    let eye = vec3<f32>(g.cam_pos.x, 2.0 * g.wave.x - g.cam_pos.y, g.cam_pos.z);
    var o = sprite_corner(v, vi, sprite_centre(v), eye, sprite_cam.right.xyz * flip, sprite_cam.up.xyz * flip);
    o.clip = g.refl_view_proj * vec4<f32>(o.world, 1.0);
    return o;
}

fn sprite_corner(v: SpriteIn, vi: u32, centre: vec3<f32>, eye: vec3<f32>, right: vec3<f32>, up: vec3<f32>) -> SpriteOut {
    let base = v.ids.x * 8u;
    let row0 = sprite_batches[base];
    let row1 = sprite_batches[base + 1u];
    let row2 = sprite_batches[base + 2u];
    let box_scale = sprite_batches[base + 3u].xyz;
    let box_bias = sprite_batches[base + 4u].xyz;
    let atlas = sprite_batches[base + 5u];

    var o: SpriteOut;
    o.mat = u32(sprite_batches[base + 6u].x);

    let c0 = vec3<f32>(row0.x, row1.x, row2.x);
    let c1 = vec3<f32>(row0.y, row1.y, row2.y);
    let c2 = vec3<f32>(row0.z, row1.z, row2.z);
    let shift = vec3<f32>(row0.w, row1.w, row2.w);

    let corner = vec2<f32>(f32(vi & 1u), f32(vi >> 1u));
    let half_edge = 0.5 * v.pos_size.w;
    let world = centre
        + right * ((2.0 * corner.x - 1.0) * half_edge)
        + up * ((2.0 * corner.y - 1.0) * half_edge);

    // Atlas row 0 is at the bottom of the image.
    let cols = max(atlas.x, 1.0);
    let rows = max(atlas.y, 1.0);
    let cell = f32(v.ids.y);
    o.uv = vec2<f32>((cell % cols + corner.x) / cols, (rows - floor(cell / cols) - corner.y) / rows);

    let in_box = batch_local(world, c0, c1, c2, shift) * box_scale + box_bias;
    let eye_box = 2.0 * (batch_local(eye, c0, c1, c2, shift) * box_scale + box_bias) - 1.0;
    let occ_strength = 1.0 - length(eye_box) / LEAF_OCC_RANGE;
    // Clamped like a colour interpolator.
    o.pos01 = saturate(vec4<f32>(in_box, occ_strength));
    o.world = world;
    let to_sun = g.sun_dir.xyz;
    // Not normalised on purpose: its length is the inverse batch scale.
    o.ldir = vec3<f32>(dot(c0, to_sun), dot(c1, to_sun), dot(c2, to_sun)) / max(dot(c0, c0), 1e-8);
    return o;
}

fn sprite_light(i: SpriteOut) -> vec3<f32> {
    let p = 2.0 * i.pos01.xyz - 1.0;
    let occ = mix(1.0, saturate(LEAF_OCC_GAIN * length(p)), i.pos01.w);
    let toward = 0.5 + 0.5 * dot(p, i.ldir);
    let shadow = LEAF_SHADOW_MIN + LEAF_SHADOW_SPAN * sun_shadow(i.world, vec3<f32>(0.0));
    let low = g.ambient_sky.rgb;
    let high = min(low + g.sun_color.rgb, vec3<f32>(LEAF_LIGHT_CAP));
    let light = occ * mix(low, high, toward * shadow);
    return light * pow(g.clouds_gain.rgb, vec3<f32>(g.params.z));
}

fn sprite_color(i: SpriteOut) -> vec4<f32> {
    return sprite_shade(i, mat_tex(materials[i.mat], i.uv));
}

fn sprite_shade(i: SpriteOut, tex: vec4<f32>) -> vec4<f32> {
    let c = to_work(tex.rgb) * sprite_light(i);
    return vec4<f32>(to_out(mix(c, g.fog_color.rgb, fog_factor(i.world))), tex.a);
}

@fragment
fn fs_sprite_cutout(i: SpriteOut) -> @location(0) vec4<f32> {
    let c = sprite_color(i);
    if (c.a < fract(materials[i.mat].alpha_ref)) {
        discard;
    }
    return vec4<f32>(c.rgb, 1.0);
}

@fragment
fn fs_sprite_refl_depth(i: SpriteOut) -> @location(0) vec4<f32> {
    if (i.world.y < g.wave.x - 0.05 || mat_tex(materials[i.mat], i.uv).a < fract(materials[i.mat].alpha_ref)) {
        discard;
    }
    return vec4<f32>(0.0);
}

@fragment
fn fs_sprite_blend(i: SpriteOut) -> @location(0) vec4<f32> {
    let tex = mat_tex(materials[i.mat], i.uv);
    // Alpha 0 leaves colour and alpha of the target unchanged under ALPHA_BLENDING: skipping the lighting,
    // the shadow taps and the blend gives the same image (most of each crown quad is empty).
    if (tex.a == 0.0) {
        discard;
    }
    return sprite_shade(i, tex);
}

// The two passes of the leaf cut-outs, like fs_cut_depth_a2c and fs_cut_color.
@fragment
fn fs_sprite_depth_a2c(i: SpriteOut) -> @location(0) vec4<f32> {
    let t = mat_tex(materials[i.mat], i.uv).a;
    let a = clamp((t - fract(materials[i.mat].alpha_ref)) / max(fwidth(t), 1e-4) + 0.5, 0.0, 1.0);
    return vec4<f32>(0.0, 0.0, 0.0, a);
}

@fragment
fn fs_sprite_color(i: SpriteOut) -> @location(0) vec4<f32> {
    return vec4<f32>(sprite_color(i).rgb, 1.0);
}
