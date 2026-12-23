// TMVS host chain (docs/PLUGIN-API.md 8.6): WGSL port of TM Vibrant Shaders' shaders/tmvs.hlsl (MIT). Functions keep
// TMVS's names and formulas; `u_X` registers are `u.X`, `u_Pass0/1` are `pc.Pass0/1`, and `tex2Dlod(sN, float4(uv, 0, 0))` is `tex(sN, uv)`. Host-internal: nothing here reaches a shader pack.

// The frame registers c0..c67 (tmvs.hlsl:13-89), in register order. c32/c33 (u_Pass0/1) live in `pc`.
struct Regs {
    Screen: vec4<f32>, Proj: vec4<f32>, Proj2: vec4<f32>, ViewToW0: vec4<f32>,
    ViewToW1: vec4<f32>, ViewToW2: vec4<f32>, SunView: vec4<f32>, SunWorld: vec4<f32>,
    SunScreen: vec4<f32>, SunColor: vec4<f32>, SkyColor: vec4<f32>, Light: vec4<f32>,
    Atmo: vec4<f32>, Rays: vec4<f32>, Bloom: vec4<f32>, Grade0: vec4<f32>,
    Grade1: vec4<f32>, Grade2: vec4<f32>, Post: vec4<f32>, UpView: vec4<f32>,
    Sky: vec4<f32>, Sky2: vec4<f32>, Quality: vec4<f32>, Weather: vec4<f32>,
    Cine: vec4<f32>, Nature: vec4<f32>, Clouds: vec4<f32>, Planet: vec4<f32>,
    PrevView0: vec4<f32>, PrevView1: vec4<f32>, PrevView2: vec4<f32>, PrevProj: vec4<f32>,
    R32: vec4<f32>, R33: vec4<f32>, Temporal: vec4<f32>, HeightMap: vec4<f32>,
    Light2: vec4<f32>, Volume: vec4<f32>, Water: vec4<f32>, Snow: vec4<f32>,
    BlackHole: vec4<f32>, Sky3: vec4<f32>, Lut: vec4<f32>, LensEye: vec4<f32>,
    Mat: vec4<f32>, Clean: vec4<f32>, Engine: vec4<f32>, CasterU: vec4<f32>,
    CasterV: vec4<f32>, CasterD: vec4<f32>, Casters: vec4<f32>, Water2: vec4<f32>,
    LightGrid: vec4<f32>, LightGrid2: vec4<f32>, FarU: vec4<f32>, FarV: vec4<f32>,
    FarD: vec4<f32>, Far: vec4<f32>, Neon: vec4<f32>, Wave: vec4<f32>,
    ShadowFilter: vec4<f32>, SkyLook: vec4<f32>, R62: vec4<f32>, R63: vec4<f32>,
    Head0: vec4<f32>, Head1: vec4<f32>, Head2: vec4<f32>, Head3: vec4<f32>,
    // Not TMVS's: the last picture of the same split screen view (clouds.wgsl)
    CloudView0: vec4<f32>, CloudView1: vec4<f32>, CloudView2: vec4<f32>, CloudProj: vec4<f32>,
}

struct PassRegs {
    Pass0: vec4<f32>,
    Pass1: vec4<f32>,
}

// Host: bit N set = slot N filtered linearly, else point (TMVS's bind(stage, texture, linear)). Fixed per pipeline, so
// the driver keeps one sample instead of a branch at every read.
override LINEAR: u32 = 0u;
// Host: false in the lighting passes while rain, puddles, snow and its cover are all 0: what they skip then leaves
// the shader.
override WEATHER: bool = true;

@group(0) @binding(0) var<uniform> u: Regs;
@group(0) @binding(1) var<uniform> pc: PassRegs;
@group(0) @binding(2) var smp: sampler;       // linear, clamp
@group(0) @binding(3) var smp_wrap: sampler;  // linear, wrap (noise volumes)
@group(0) @binding(4) var smp_pt: sampler;    // point, clamp

// TMVS's samplers s0..s15 (filterable float), the cloud noise volume (s7 as sampler3D), and two unfilterable
// float32 textures read with textureLoad: the linear depth (R32F, PS_LinearDepth) and the raw reversed depth.
@group(1) @binding(0) var s0: texture_2d<f32>;
@group(1) @binding(1) var s1: texture_2d<f32>;
@group(1) @binding(2) var s2: texture_2d<f32>;
@group(1) @binding(3) var s3: texture_2d<f32>;
@group(1) @binding(4) var s4: texture_2d<f32>;
@group(1) @binding(5) var s5: texture_2d<f32>;
@group(1) @binding(6) var s6: texture_2d<f32>;
@group(1) @binding(7) var s7e: texture_2d<f32>;
@group(1) @binding(8) var s8: texture_2d<f32>;
@group(1) @binding(9) var s9: texture_2d<f32>;
@group(1) @binding(10) var s10: texture_2d<f32>;
@group(1) @binding(11) var s11: texture_2d<f32>;
@group(1) @binding(12) var s12: texture_2d<f32>;
@group(1) @binding(13) var s13: texture_2d<f32>;
@group(1) @binding(14) var s14: texture_2d<f32>;
@group(1) @binding(15) var s15: texture_2d<f32>;
@group(1) @binding(16) var s7: texture_3d<f32>;
@group(1) @binding(17) var lin_z: texture_2d<f32>;
@group(1) @binding(18) var raw_z: texture_2d<f32>;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> VOut {
    let xy = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: VOut;
    o.pos = vec4<f32>(xy * 2.0 - 1.0, 0.0, 1.0);
    o.uv = vec2<f32>(xy.x, 1.0 - xy.y);
    return o;
}

const PI: f32 = 3.14159265;
const SKY_Z: f32 = 60000.0;
const LUMA: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);

fn tex(t: texture_2d<f32>, uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(t, smp, uv, 0.0);
}

// `tex(sN, uv)` on a slot: source() rewrites it to this, filtered as the host bound slot N.
fn texs(t: texture_2d<f32>, slot: u32, uv: vec2<f32>) -> vec4<f32> {
    if (((LINEAR >> slot) & 1u) != 0u) {
        return textureSampleLevel(t, smp, uv, 0.0);
    }
    return textureSampleLevel(t, smp_pt, uv, 0.0);
}

// Point read of an unfilterable float32 texture at uv (D3D9 point sampling, clamp).
fn texp(t: texture_2d<f32>, uv: vec2<f32>) -> vec4<f32> {
    let d = vec2<i32>(textureDimensions(t));
    return textureLoad(t, clamp(vec2<i32>(floor(uv * vec2<f32>(d))), vec2<i32>(0), d - 1), 0);
}

// HLSL fmod: the sign of x.
fn fmod_h(x: f32, y: f32) -> f32 {
    return x - y * trunc(x / y);
}

// tmvs.hlsl:112-118
fn toLinear(c: vec3<f32>) -> vec3<f32> { return c * (c * (c * 0.305306011 + 0.682171111) + 0.012522878); }
fn toSRGB(c0: vec3<f32>) -> vec3<f32> {
    let c = max(c0, vec3<f32>(0.0));
    let s1 = sqrt(c);
    let s2 = sqrt(s1);
    let s3 = sqrt(s2);
    return saturate(0.585122381 * s1 + 0.783140355 * s2 - 0.368262736 * s3);
}
fn luma(c: vec3<f32>) -> f32 { return dot(c, LUMA); }

// Deviation (tmvs.hlsl:120): our depth is reversed with an infinite far plane (0 = sky): view z = Proj2.y / (d + Proj2.x).
fn linearDepth(d: f32) -> f32 {
    return select(u.Proj2.y / (d + u.Proj2.x), SKY_Z, d <= 0.0);
}

// tmvs.hlsl:132-147
// tmvs.hlsl shifts by half a pixel here (D3D9 put pixel centres at whole screen coordinates). Our depth comes from
// wgpu, whose pixel centres lie at +0.5: texel centre uv is ndc 2 uv - 1, so the shift is left out.
fn uvToNdc(uv: vec2<f32>) -> vec2<f32> { return vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0); }
fn ndcToUV(ndc: vec2<f32>) -> vec2<f32> { return vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5); }

fn viewPosition(uv: vec2<f32>, z: f32) -> vec3<f32> {
    let ndc = uvToNdc(uv);
    return vec3<f32>((ndc.x - u.Proj.z) * z / u.Proj.x, (ndc.y - u.Proj.w) * z / u.Proj.y, z);
}

fn projectToUV(p: vec3<f32>) -> vec2<f32> {
    return ndcToUV(vec2<f32>(p.x * u.Proj.x / p.z + u.Proj.z, p.y * u.Proj.y / p.z + u.Proj.w));
}

fn viewToWorldDir(v: vec3<f32>) -> vec3<f32> { return v.x * u.ViewToW0.xyz + v.y * u.ViewToW1.xyz + v.z * u.ViewToW2.xyz; }
fn worldToViewDir(w: vec3<f32>) -> vec3<f32> { return vec3<f32>(dot(w, u.ViewToW0.xyz), dot(w, u.ViewToW1.xyz), dot(w, u.ViewToW2.xyz)); }
fn cameraWorld() -> vec3<f32> { return vec3<f32>(u.ViewToW0.w, u.ViewToW1.w, u.ViewToW2.w); }
fn worldPosition(viewPos: vec3<f32>) -> vec3<f32> { return cameraWorld() + viewToWorldDir(viewPos); }

// tmvs.hlsl:150 (out prevZ as a pointer)
fn reproject(world: vec3<f32>, prevZ: ptr<function, f32>) -> vec2<f32> {
    let w = vec4<f32>(world, 1.0);
    let v = vec3<f32>(dot(w, u.PrevView0), dot(w, u.PrevView1), dot(w, u.PrevView2));
    *prevZ = v.z;
    return ndcToUV(vec2<f32>(v.x * u.PrevProj.x / v.z + u.PrevProj.z, v.y * u.PrevProj.y / v.z + u.PrevProj.w));
}

// tmvs.hlsl:157 (`pixel` = VPOS: the pixel's corner, as D3D9)
fn ign(pixel0: vec2<f32>) -> f32 {
    let pixel = pixel0 + u.Temporal.z * 5.588238;
    return fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715))));
}

fn hash12(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

fn henyeyGreenstein(cosTheta: f32, g: f32) -> f32 {
    let g2 = g * g;
    return (1.0 - g2) / (4.0 * PI * pow(abs(1.0 + g2 - 2.0 * g * cosTheta), 1.5));
}

// D3D9 VPOS of a fragment (pixel corner): @builtin(position).xy is the centre.
fn vpos_of(pos: vec4<f32>) -> vec2<f32> {
    return floor(pos.xy);
}
