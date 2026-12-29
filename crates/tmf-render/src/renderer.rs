//! GPU side: one vertex/index buffer for all meshes, one instance buffer, instanced draws per
//! (class, mesh, cell) group, culling per group, bindless textures.
//!
//! Why bindless: a bind group per material costs CPU validation and tracking in wgpu on every
//! switch (~1-2 µs); with ~550 materials that alone caps the frame rate below ~1000 FPS, and
//! instances of one mesh with different materials would need separate draws. Texture arrays need
//! equal size and mip count per array (Stadium mixes 1x128 to 2048², BC1/BC3/RGBA8). With
//! `binding_array` the texture index lives in the material buffer and the material index in the
//! instance: one bind group per frame. Without the device features the renderer falls back to
//! one bind group per texture with draws sorted by texture.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec2, Vec3, Vec4};
use tmf_scene::{Mesh, RenderScene};
use wgpu::util::{DeviceExt, RenderEncoder};

use crate::dev::Dev;
use crate::env::Environment;
use crate::loader::Loader;
use crate::tween::{TweenFrames, TweenLive};
use crate::particles::{Particle, ParticleBatch, ParticleTextureId, RibbonBatch};
use crate::material::{
    MaterialClass, MaterialDesc, classify, classify_desc, pick_diffuse, surface_color,
};
use crate::scene::{
    DrawGroup, Frustum, GpuInstance, GpuVertex, MaterialInfo, MeshRange, back_to_front,
    build_groups, convert_vertex, front_to_back, mesh_aabb, mesh_bounds, pack_rgba8,
};
use crate::texture::{
    PreparedTexture, TexFormat, TextureImage, TextureQuality, TextureSource, prepare, prepare_for_gpu,
};

mod dynwater;
mod fsr;
mod mirror;
pub mod portal;
mod underwater;
mod warm;

pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Initial dynamic instance capacity; the buffer grows on demand.
const DYNAMIC_INSTANCES: usize = 256;
/// `GpuInstance::misc[3]` bit: alpha comes from the tint only (ghost of an opaque material).
const INSTANCE_ALPHA_FROM_TINT: u32 = 1;
/// `GpuInstance::misc[3]` bit of dynamic instances: part of the player's own best-run ghost, drawn with
/// `fs_ghost_glass` (see [`SceneRenderer::set_ghost_glass`]). Bits 2, 4 and 8 are taken by static instances.
const INSTANCE_GHOST_GLASS: u32 = 16;
/// `GpuInstance::misc[3]` bit of dynamic instances: `lm` holds a plane, see [`SceneRenderer::set_cuts`].
const INSTANCE_CUT: u32 = 32;
/// Rebuilding the bindless bind group is costly; throttle it while textures stream in.
const REBIND_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebugView {
    None,
    Albedo,
    /// Lighting only, halved.
    Lighting,
    MaterialClass,
    /// Needs `POLYGON_MODE_LINE`, otherwise falls back to `MaterialClass`.
    Wireframe,
    /// Scene material index: r = (index % 16) * 16 + 8, g = (index / 16) * 16 + 8.
    MaterialId,
    /// Raw track lightmap texel.
    TrackLightmap,
    /// Raw material `Lighting` map (uv2), rgb.
    LightingMap,
    /// Raw material `Lighting` map alpha (occlusion).
    LightingOcc,
    /// Ambient cube sample (TLight blocks).
    Ambient,
    /// Specular terms (TLight blocks).
    Specular,
    /// Shading normal after the normal map (block materials).
    Normal,
}

const QUALCOMM_VENDOR_ID: u32 = 0x5143;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawMode {
    Direct,
    /// One `multi_draw_indexed_indirect` per class with CPU-culled groups. Needs bindless and
    /// `INDIRECT_FIRST_INSTANCE`, otherwise behaves like `Direct`.
    Indirect,
    /// Opaque classes as a render bundle without culling.
    Bundles,
}

/// Graphics level of an option (mirrors the menu's four steps).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum QualityLevel {
    Off,
    Low,
    Medium,
    High,
}

/// The menu's graphics options as the renderer understands them (`SceneRenderer::set_quality`).
/// The default is the highest level everywhere. `Off` shadows switch the sun shadow pass off;
/// the remaining fields are stored and read through `quality()` so each feature can gate on its
/// own switch as it lands (see for the status per field).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderQuality {
    pub shadows: QualityLevel,
    pub shader_quality: QualityLevel,
    pub detail: QualityLevel,
    pub high_quality_trees: bool,
    pub water_geometry: bool,
    pub dynamic_colors: bool,
    /// Strength per effect of the improved look (`set_improved`); no effect while it is off.
    pub improved: crate::improved::ImprovedStrength,
}

impl Default for RenderQuality {
    fn default() -> Self {
        RenderQuality {
            shadows: QualityLevel::High,
            shader_quality: QualityLevel::High,
            detail: QualityLevel::High,
            high_quality_trees: true,
            water_geometry: true,
            dynamic_colors: true,
            improved: Default::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Rounded down to what the device supports.
    pub msaa: u32,
    pub anisotropy: u16,
    /// Applies to textures loaded afterwards.
    pub texture_quality: TextureQuality,
    pub fog: bool,
    pub lightmap: bool,
    pub debug_view: DebugView,
    pub draw_mode: DrawMode,
    pub frustum_culling: bool,
    pub alpha_to_coverage: bool,
    /// `false` lights in gamma space like TMUF.
    pub linear_lighting: bool,
    pub loader_threads: usize,
    /// Texture upload budget per frame, to avoid streaming hitches.
    pub upload_budget_bytes: usize,
    /// Bindless array size, fixed at `new`.
    pub texture_slots: u32,
    /// GPU timestamps per pass section (`take_gpu_timings`); needs `TIMESTAMP_QUERY`, sections
    /// also `TIMESTAMP_QUERY_INSIDE_PASSES`. Fixed at `new`.
    pub gpu_timing: bool,
    /// Stadium post effects (Bloom; Colors is neutral), like TMUF's `PostFxEnable`. Off in debug
    /// views. Off by default: the TMVS reference captures show no bloom halos.
    pub post_fx: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            msaa: 4,
            anisotropy: 16,
            texture_quality: TextureQuality::Full,
            fog: true,
            lightmap: true,
            debug_view: DebugView::None,
            draw_mode: DrawMode::Indirect,
            frustum_culling: true,
            alpha_to_coverage: true,
            linear_lighting: false,
            loader_threads: 2,
            upload_budget_bytes: 8 << 20,
            texture_slots: 1024,
            gpu_timing: false,
            post_fx: false,
        }
    }
}

fn env_on(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|v| !v.is_empty() && v != "0")
}

/// Culling cell of the draw groups of small meshes without indirect draws (phones): there one draw call costs the
/// Adreno 750 about 1.7 us of GPU time, more than binning the few triangles a coarser cell lets through the frustum
/// test. Heavier meshes keep `scene::CELL`: 512 m cells for all meshes cost C15 more triangles than draws
/// (phone 114 -> 104..108 FPS while Bay/Island/Coast gained 8..14 %).
const DIRECT_CELL: f32 = 512.0;
/// Meshes up to this many triangles count as small. Phone (S24 Ultra, FPS): IslandA1 64 -> 67.6/65.7, 256 -> 69.1,
/// 1024 -> 69.6; C15 64 -> 107.3/110.2, 256 -> 108.4, 1024 -> 102.1 (128 m everywhere: 110.1).
const DIRECT_CELL_TRIS: u32 = 256;

/// Cell of a mesh's draw groups; `TMF_GROUP_CELL=<m>` and `TMF_GROUP_CELL_TRIS=<n>` override the direct path's
/// values (measurement).
fn group_cell(direct: bool) -> impl Fn(&crate::scene::MeshRange) -> f32 {
    let env = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<f32>().ok());
    let big = env("TMF_GROUP_CELL").filter(|c| *c > 0.0).unwrap_or(DIRECT_CELL);
    let tris = env("TMF_GROUP_CELL_TRIS").map_or(DIRECT_CELL_TRIS, |t| t as u32);
    move |r: &crate::scene::MeshRange| if direct && r.index_count / 3 <= tris { big } else { crate::scene::CELL }
}

/// Depth pre-pass for the static opaque groups: on for immediate-mode GPUs, off for tilers, whose own hidden
/// surface removal already culls (a second geometry pass only costs binning there). `TMF_DEPTH_PREPASS=0|1`
/// overrides.
fn depth_prepass_on(adapter: Option<&wgpu::Adapter>) -> bool {
    if let Some(v) = std::env::var_os("TMF_DEPTH_PREPASS") {
        return v != "0";
    }
    const TILERS: [u32; 4] = [QUALCOMM_VENDOR_ID, 0x13B5, 0x1010, 0x106B];
    adapter.is_some_and(|a| !TILERS.contains(&a.get_info().vendor))
}

/// Target of pictures without a window (`render-bench`, picture tests): blends like [`surface_format`]'s choice.
pub const OFFSCREEN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// The window's format out of those its surface offers. Without sRGB: the original's D3D9 target has no sRGB write, so it
/// blends gamma values; an sRGB target blends linear light and makes every glow too weak.
/// A surface with sRGB formats only gets one of them, the shaders then write linear values.
/// `TMF_SRGB_WINDOW=1` takes that way on any device, for comparisons.
pub fn surface_format(offered: &[wgpu::TextureFormat]) -> Option<wgpu::TextureFormat> {
    pick_surface_format(offered, env_on("TMF_SRGB_WINDOW"))
}

fn pick_surface_format(offered: &[wgpu::TextureFormat], srgb: bool) -> Option<wgpu::TextureFormat> {
    use wgpu::TextureFormat::{Bgra8Unorm, Bgra8UnormSrgb, Rgba8Unorm, Rgba8UnormSrgb};
    let first = |set: [wgpu::TextureFormat; 2]| offered.iter().copied().find(|f| set.contains(f));
    let (plain, encoded) = (first([Bgra8Unorm, Rgba8Unorm]), first([Bgra8UnormSrgb, Rgba8UnormSrgb]));
    let (wish, other) = if srgb { (encoded, plain) } else { (plain, encoded) };
    wish.or(other).or_else(|| offered.first().copied())
}

/// Features tmf-render uses, limited to what the adapter offers. Pass to `request_device`.
///
/// Developer switches to run the phone paths on a PC: `TMF_FORCE_NO_BC=1` hides BC texture compression
/// (most Adreno/Mali GPUs lack it; BCn is then decoded to RGBA8 on load), `TMF_FORCE_NO_BINDLESS=1` hides
/// texture binding arrays (drivers without descriptor indexing).
pub fn wanted_features(adapter: &wgpu::Adapter) -> wgpu::Features {
    let mut want = wgpu::Features::TEXTURE_COMPRESSION_BC
        | wgpu::Features::TEXTURE_BINDING_ARRAY
        | wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING
        | wgpu::Features::POLYGON_MODE_LINE
        | wgpu::Features::INDIRECT_FIRST_INSTANCE
        // MSAA 8x on Rgba8Unorm/Bgra8Unorm is adapter-specific (WebGPU guarantees 1 and 4)
        | wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES
        | wgpu::Features::TIMESTAMP_QUERY
        | wgpu::Features::TIMESTAMP_QUERY_INSIDE_PASSES
        | wgpu::Features::PIPELINE_CACHE
        | wgpu::Features::PARTIALLY_BOUND_BINDING_ARRAY
        // TMVS height map, light grid and caster maps: R32F/RG32F in filtered slots
        | wgpu::Features::FLOAT32_FILTERABLE;
    if env_on("TMF_FORCE_NO_BC") {
        want.remove(wgpu::Features::TEXTURE_COMPRESSION_BC);
    }
    if env_on("TMF_FORCE_NO_BINDLESS") {
        want.remove(wgpu::Features::TEXTURE_BINDING_ARRAY);
    }
    adapter.features() & want
}

/// WebGPU defaults plus large binding arrays for bindless, each clamped to the adapter: phone GPUs report less
/// than the defaults in places (SwiftShader: 16 KiB uniform bindings) and the device request would fail.
/// `TMF_LIMITS=downlevel` starts from `Limits::downlevel_defaults()` to find what the renderer needs on weak devices.
pub fn wanted_limits(adapter: &wgpu::Adapter) -> wgpu::Limits {
    let a = adapter.limits();
    let downlevel = std::env::var("TMF_LIMITS").is_ok_and(|v| v == "downlevel");
    let mut want = if downlevel {
        wgpu::Limits::downlevel_defaults()
    } else {
        wgpu::Limits {
            max_sampled_textures_per_shader_stage: a.max_sampled_textures_per_shader_stage,
            ..wgpu::Limits::default()
        }
    };
    want.max_binding_array_elements_per_shader_stage = a.max_binding_array_elements_per_shader_stage.min(1 << 16);
    want.or_worse_values_from(&a)
}

/// Pixel rectangle of the target the 3D scene is drawn into (the finish screen's bars sit outside
/// it); the rest of the target is cleared to black. Build the camera with [`Viewport::aspect`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Viewport {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Viewport {
    /// Full width, `top` and `bottom` as fractions of the target height cut off at the edges.
    pub fn letterbox(target: (u32, u32), top: f32, bottom: f32) -> Self {
        let (w, h) = (target.0.max(1), target.1.max(1));
        let y0 = (top.clamp(0.0, 0.49) * h as f32).round() as u32;
        let y1 = h - (bottom.clamp(0.0, 0.49) * h as f32).round() as u32;
        Viewport { x: 0, y: y0, width: w, height: (y1 - y0).max(1) }
    }

    pub fn aspect(&self) -> f32 {
        self.width as f32 / self.height.max(1) as f32
    }

    fn clamped(self, size: (u32, u32)) -> Viewport {
        let x = self.x.min(size.0 - 1);
        let y = self.y.min(size.1 - 1);
        Viewport { x, y, width: self.width.clamp(1, size.0 - x), height: self.height.clamp(1, size.1 - y) }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub view: Mat4,
    pub proj: Mat4,
    pub position: Vec3,
}

impl Camera {
    pub fn look_at(eye: Vec3, target: Vec3, fov_y: f32, aspect: f32, near: f32, far: f32) -> Self {
        Camera {
            view: glam::camera::rh::view::look_at_mat4(eye, target, Vec3::Y),
            proj: glam::camera::rh::proj::directx::perspective(fov_y, aspect, near, far),
            position: eye,
        }
    }
}

/// What [`SceneRenderer::set_backdrop_blur`] accepts.
pub trait BackdropSwitch {
    fn is_on(&self) -> bool;
}

impl BackdropSwitch for bool {
    fn is_on(&self) -> bool {
        *self
    }
}

impl BackdropSwitch for f32 {
    fn is_on(&self) -> bool {
        *self > 0.0
    }
}

/// Distance of the sun flare quad (m); it is pinned to the far plane, so only the angle matters.
const SUN_DISTANCE: f32 = 1000.0;
/// Angular radius of the occlusion probe at the sun. The original draws one point (the flare occlusion query,
/// `DrawPrimitive(POINTLIST, 0, 1)`); a quad of about two pixels at 1440p stands in, a smaller one can miss every
/// sample centre.
const SUN_PROBE_DEG: f32 = 0.05;

/// `BitmapFlareSun` / `BitmapFlareMoon` of the weather, drawn as one camera-facing quad.
struct SunLayer {
    tex: ParticleTextureId,
}

/// A lens flare of this frame for `SceneRenderer::update_lamps` (world space).
struct FlareNow {
    pos: Vec3,
    dir: Vec3,
    /// Cosine of the cone the eye must be in.
    cos: f32,
    bias_z: f32,
    size: f32,
    color: [f32; 3],
    intensity: f32,
}

struct LampLayer {
    lamps: Vec<CarLamp>,
    tex: ParticleTextureId,
}

struct CloudLayer {
    data: crate::clouds::CloudData,
    tex: ParticleTextureId,
    cache: crate::clouds::CloudCache,
    /// Alpha of the cloud sprite texture at a small mip (width, height, texels) for the sun occlusion test.
    alpha: Option<(u32, u32, Vec<u8>)>,
}

impl CloudLayer {
    /// Opacity of the cloud sprites along the ray from `eye` in direction `dir`: `1 - Π(1 - a)` over the hit quads,
    /// with the quads' orientation and the wind shift of `particles.wgsl` (`particle_vertex`, `vs_cloud`).
    fn cover(&self, eye: Vec3, dir: Vec3, shift: f32) -> f32 {
        let Some((w, h, px)) = &self.alpha else { return 0.0 };
        let mut clear = 1.0;
        let dir64 = dir.as_dvec3();
        let dir_len2 = dir64.length_squared().max(1e-12);
        for s in &self.cache.sprites {
            let centre = Vec3::from_array(s.position) + Vec3::new(0.0, 0.0, shift);
            // A hit point lies on the ray and inside the quad, so the ray passes the centre at most half a diagonal
            // away. Skipping quads farther off (with margin) leaves the product unchanged and saves the exact test for
            // all but a few of the 13 500 sprites (0.4 ms per frame while the sun is in view).
            let v = (centre - eye).as_dvec3();
            let along = v.dot(dir64);
            let off2 = v.length_squared() - along * along / dir_len2;
            let half_diag2 = 0.25 * (f64::from(s.size[0]).powi(2) + f64::from(s.size[1]).powi(2));
            if off2 > 1.01 * half_diag2 + 1.0 {
                continue;
            }
            let to_cam = eye - centre;
            let dist = to_cam.length();
            if dist < 1e-3 {
                continue;
            }
            let fwd = to_cam / dist;
            let denom = dir.dot(fwd);
            if denom > -1e-4 {
                continue;
            }
            let t = (centre - eye).dot(fwd) / denom;
            if t <= 0.0 {
                continue;
            }
            let world_up = if fwd.y.abs() > 0.999 { Vec3::Z } else { Vec3::Y };
            let r0 = world_up.cross(fwd).normalize();
            let u0 = fwd.cross(r0);
            let (sn, cs) = s.rotation.sin_cos();
            let (right, up) = (r0 * cs + u0 * sn, u0 * cs - r0 * sn);
            let d = eye + dir * t - centre;
            let lx = d.dot(right) / s.size[0] + 0.5;
            let ly = d.dot(up) / s.size[1] + 0.5;
            if !(0.0..1.0).contains(&lx) || !(0.0..1.0).contains(&ly) {
                continue;
            }
            let u = s.uv_rect[0] + (s.uv_rect[2] - s.uv_rect[0]) * lx;
            let v = s.uv_rect[1] + (s.uv_rect[3] - s.uv_rect[1]) * (1.0 - ly);
            let x = ((u.rem_euclid(1.0) * *w as f32) as u32).min(w - 1);
            let y = ((v.rem_euclid(1.0) * *h as f32) as u32).min(h - 1);
            let a = f32::from(px[(y * w + x) as usize]) / 255.0 * s.color[3];
            clear *= 1.0 - a.clamp(0.0, 1.0);
        }
        1.0 - clear
    }
}

/// Alpha channel of a decoded mip no wider than 128 texels.
fn alpha_map(img: TextureImage) -> Option<(u32, u32, Vec<u8>)> {
    let p = prepare(img, false, TextureQuality::Full).ok()?;
    let k = (0..p.mips.len()).find(|&k| (p.width >> k) <= 128).unwrap_or(p.mips.len() - 1);
    let (w, h) = ((p.width >> k).max(1), (p.height >> k).max(1));
    let m = p.mips.get(k)?;
    (m.len() == (w * h * 4) as usize).then(|| (w, h, m.iter().skip(3).step_by(4).copied().collect()))
}

#[derive(Clone, Debug, Default)]
pub struct SceneExtras {
    /// Per mesh and vertex; missing entries become (0, 0).
    pub mesh_uv1: Vec<Vec<[f32; 2]>>,
}

impl SceneExtras {
    pub fn from_scene_extras(e: &tmf_scene::RenderSceneExtras) -> Self {
        SceneExtras {
            mesh_uv1: e
                .mesh_uv1
                .iter()
                .map(|o| o.clone().unwrap_or_default())
                .collect(),
        }
    }
}

/// Lightmap channel meaning; both are reconstructions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LightmapEncoding {
    /// Sunset/Night: `colour = diffuse x lightmap x scale` (TM: 2).
    Rgb { scale: f32 },
    /// Day/Sunrise: R = ambient, G = sun visibility,
    /// `light = ambient·(amb_min + R·(amb_max−amb_min)) + sun·G·dir_scale·max(0, N·L)`.
    AmbientSun {
        amb_min: f32,
        amb_max: f32,
        dir_scale: f32,
    },
}

/// Stadium light where an instance has no lightmap rectangle: the texel the lightmap would hold with nothing in the way,
/// `rows[0] + rows[1] + rows[2] * sun + rows[3] * lamps` ([`SceneRenderer::set_free_light`]).
#[derive(Clone, Debug, PartialEq)]
pub struct FreeLight {
    pub encoding: LightmapEncoding,
    /// The sun term falls with N.L.
    pub sun_cosine: bool,
    pub general: [[f32; 3]; 4],
    /// Per scene material, where it differs from `general`.
    pub materials: Vec<Option<[[f32; 3]; 4]>>,
    /// Factor on each block light's colour (`set_block_lights`).
    pub lamp_gain: Vec<f32>,
}

/// Rect per scene instance as `[scale_u, scale_v, offset_u, offset_v]`,
/// `atlas_uv = uv1 * scale + offset`; scale 0 = no lightmap (fallback lighting).
#[derive(Clone, Debug)]
pub struct LightmapData {
    pub atlas: TextureImage,
    pub instance_rects: Vec<[f32; 4]>,
    pub encoding: LightmapEncoding,
}

impl LightmapData {
    /// Takes the hard bright block floors out (`even_light`); for the game's own atlases.
    pub fn even_out(&mut self, scene: &RenderScene, mesh_uv: &[Vec<[f32; 2]>]) {
        if matches!(self.encoding, LightmapEncoding::Rgb { .. }) {
            crate::even_light::even_out(scene, mesh_uv, &self.instance_rects, &mut self.atlas);
        }
    }
}

/// A lightmap whose atlas is on the GPU, for [`SceneRenderer::show_lightmap`].
pub struct ReadyLightmap {
    view: wgpu::TextureView,
    instance_rects: Vec<[f32; 4]>,
    encoding: LightmapEncoding,
    ground: [f32; 4],
    red: Option<crate::light_from_map::RedChannel>,
}

/// The slow part of [`SceneRenderer::set_lightmap`] for the loaded scene, on any thread.
pub struct LightmapMaker {
    device: wgpu::Device,
    queue: wgpu::Queue,
    bc: bool,
    /// Scene instances of the ground, whose mean light the grass blades take.
    ground: Vec<u32>,
}

impl LightmapMaker {
    pub fn make(&self, lm: &LightmapData) -> Result<ReadyLightmap, String> {
        let p = prepare_for_gpu(lm.atlas.clone(), self.bc, TextureQuality::Full)?;
        let tex = upload_texture_in_strips(&self.device, &self.queue, &p, "tmf-render-lightmap");
        let ground = self.ground.iter().map(|&i| lm.instance_rects.get(i as usize).copied().unwrap_or([0.0; 4]));
        Ok(ReadyLightmap {
            view: tex.create_view(&wgpu::TextureViewDescriptor::default()),
            instance_rects: lm.instance_rects.clone(),
            encoding: lm.encoding,
            ground: ground_lightmap_mean(&lm.atlas, ground),
            red: crate::light_from_map::RedChannel::of(&lm.atlas),
        })
    }
}

/// Lens of the start lights that glows (`StadiumStartSignGlow`); the countdown of the race sets it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StartLights {
    Off,
    Red,
    Yellow,
    /// Race running: the state of the original reference captures.
    #[default]
    Green,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DynamicMeshId(pub u32);

#[derive(Clone, Debug)]
pub struct DynamicMaterial {
    pub class: MaterialClass,
    /// sRGB; multiplies the texture.
    pub color: [f32; 4],
    /// Resolved by the scene's texture source.
    pub texture: Option<String>,
}

#[derive(Clone, Copy, Debug)]
pub struct DynamicObject {
    pub mesh: DynamicMeshId,
    pub transform: Mat4,
    /// sRGB multiplier.
    pub tint: [f32; 4],
}

/// How the entries of [`SceneRenderer::render`]'s `dynamic` slice cast sun shadows, for scenes whose map is made of
/// dynamic objects (the editor). Entries in neither range cast no sun shadow. Without roles (the default) the first
/// opaque, untinted entry is the car and every entry may reach the car cascades.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShadowRoles {
    /// The first opaque, untinted one is the focus of the car cascades; the others can reach the far cascade.
    pub cars: std::ops::Range<usize>,
    /// Map parts: drawn into the static cascade like the static scene; it is redrawn when they change.
    pub map: std::ops::Range<usize>,
}

const ROLE_CAR: u8 = 0;
const ROLE_MAP: u8 = 1;
const ROLE_NONE: u8 = 2;

impl ShadowRoles {
    fn role(roles: Option<&ShadowRoles>, i: usize) -> u8 {
        match roles {
            None => ROLE_CAR,
            Some(r) if r.cars.contains(&i) => ROLE_CAR,
            Some(r) if r.map.contains(&i) => ROLE_MAP,
            Some(_) => ROLE_NONE,
        }
    }

    /// Cheap fingerprint of the map parts (mesh and transform); 0 without roles.
    fn map_key(roles: Option<&ShadowRoles>, dynamic: &[DynamicObject]) -> u64 {
        let Some(r) = roles else { return 0 };
        let parts = dynamic.get(r.map.start.min(dynamic.len())..r.map.end.min(dynamic.len())).unwrap_or(&[]);
        let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ parts.len() as u64;
        let mut mix = |w: u32| h = (h.rotate_left(5) ^ u64::from(w)).wrapping_mul(0x517c_c1b7_2722_0a95);
        for o in parts {
            mix(o.mesh.0);
            for v in o.transform.to_cols_array() {
                mix(v.to_bits());
            }
        }
        h | 1
    }
}

/// Reach of the car projector in metres when the light file has no frustum far distance (`PlugLight::frustum_far`,
/// 100 m for `SportFrontProjs`).
#[cfg_attr(not(feature = "pak"), allow(dead_code))]
pub(crate) const HEADLIGHT_RANGE: f32 = 100.0;
/// Where the fade to zero starts, share of the reach (`RatioFadeZ` 0.5 of the frustum chunk [V]).
#[cfg_attr(not(feature = "pak"), allow(dead_code))]
pub(crate) const HEADLIGHT_FADE_START: f32 = 0.5;

/// The projector light of the player car (`CPlugLight` `SportFrontProjs`: a frustum that projects
/// `CarLights.Texture` ahead of the car, added to `Light` by the Techno pixel shaders:
/// `Light += ProjectorDiffus`). From `TextureSource::headlight`;
/// place it with `SceneRenderer::set_headlight_pose`.
#[derive(Clone, Debug, PartialEq)]
pub struct Headlight {
    /// Light node of the car solid (car-local, y up, z forward): the light looks along +z.
    pub local: Mat4,
    /// Tangents of the half field of view (horizontal, vertical).
    pub tan: [f32; 2],
    /// Reach in metres.
    pub range: f32,
    /// Fraction of the reach where the fade to zero starts.
    pub fade_start: f32,
    /// Light colour (`GxLight` colour). The first `GxLight` parameter (4 for `SportFrontProjs`) is left out: as an
    /// intensity it burns the lit road white, the captures 000/001 show the colour times 1.
    pub color: [f32; 3],
    /// Projected texture (plain path for the texture source).
    pub texture: String,
    /// On in the moods with the car lights on (Sunset, Night) only.
    pub night_only: bool,
}

/// A flare light of the player car (`CPlugTreeLight` of the car solid whose `CPlugLight` has a flare bitmap:
/// `CarRearLight`, `CarFrontLight`, `CarFrontLightSmall`), drawn as an additive camera-facing quad. From
/// `TextureSource::car_lamps`; follows `set_headlight_pose`.
#[derive(Clone, Debug, PartialEq)]
pub struct CarLamp {
    /// Car-local position (y up, z forward).
    pub position: [f32; 3],
    /// Car-local direction the light shines in (the node's z axis).
    pub dir: [f32; 3],
    /// Flare size (`GxLight` flare chunk 0x04003004, first float): half width of the quad in view-space metres
    /// (`LensFlareAdd` 00959260: rect = centre ± size · proj).
    pub size: f32,
    /// Shift towards the camera in metres (second float of the flare chunk), used by the original's visibility ray.
    pub bias_z: f32,
    pub color: [f32; 3],
    /// First two `GxLightSpot` floats, taken as the inner and outer cone angle in degrees (180 for other lights).
    pub cone_deg: [f32; 2],
    pub texture: String,
    pub night_only: bool,
}

/// GPU time of the main pass in ms, averaged over `frames`. Sections are 0 without
/// `TIMESTAMP_QUERY_INSIDE_PASSES`.
#[derive(Clone, Copy, Debug, Default)]
pub struct GpuTimings {
    pub frames: u32,
    /// Whole pass including the MSAA resolve.
    pub total_ms: f64,
    /// Opaque, alpha-tested and decal scene groups.
    pub opaque_ms: f64,
    /// Opaque dynamic objects (cars).
    pub dynamic_ms: f64,
    /// Procedural sky, sky dome and background layer.
    pub sky_ms: f64,
    /// Water, blended and additive groups, transparent dynamic objects.
    pub transparent_ms: f64,
    /// End of the pass: store and MSAA resolve.
    pub resolve_ms: f64,
    /// Post effects (bloom), 0 while off.
    pub post_ms: f64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FrameStats {
    pub draw_calls: u32,
    pub bind_group_switches: u32,
    pub pipeline_switches: u32,
    pub visible_groups: u32,
    pub triangles: u64,
    pub textures_loaded: u32,
    pub textures_failed: u32,
    pub textures_pending: u32,
    pub uploaded_bytes: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct Caps {
    pub bindless: bool,
    pub bc: bool,
    pub wireframe: bool,
    pub indirect_first_instance: bool,
    pub texture_slots: u32,
    pub samples: u32,
    /// Static opaque groups get a depth-only pass first (`depth_prepass_on`, `Pipelines::prepass`).
    pub depth_prepass: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    sky_view_proj: [[f32; 4]; 4],
    inv_sky_view_proj: [[f32; 4]; 4],
    cam_pos: [f32; 4],
    sun_dir: [f32; 4],
    sun_color: [f32; 4],
    ambient_sky: [f32; 4],
    ambient_ground: [f32; 4],
    fog_color: [f32; 4],
    fog: [f32; 4],
    sky_zenith: [f32; 4],
    sky_horizon: [f32; 4],
    water: [f32; 4],
    params: [f32; 4],
    lm: [f32; 4],
    modes: [u32; 4],
    sky_grad: [[f32; 4]; tmf_mood::SKY_ROWS],
    sky: [f32; 4],
    refl_view_proj: [[f32; 4]; 4],
    wave: [f32; 4],
    clouds_min: [f32; 4],
    clouds_max: [f32; 4],
    shadow_view_proj: [[f32; 4]; 4],
    shadow: [f32; 4],
    shadow_view_proj1: [[f32; 4]; 4],
    // far cascade on, its tap radius (uv), filter mode (0 four taps, 1 soft, 2 contact hardening), penumbra per metre
    shadow1: [f32; 4],
    // near / far half extent (m), light-space depth range (m), widest penumbra (m)
    shadow2: [f32; 4],
    // GbxLightDirRgbDblSided0 of the mood
    dbl_sided: [f32; 4],
    // 2 * mean(Clouds texture) of the mood
    clouds_gain: [f32; 4],
    // vertex colour scale / trans of the vertex-lit shaders
    prelight: [f32; 4],
    // headlight projector: world -> light space (x, y across, z along the beam)
    proj_world_to_light: [[f32; 4]; 4],
    // on, texture slot, range (m), unused
    proj: [f32; 4],
    // horizontal / vertical tangent of the half field of view, start of the fade (share of the range)
    proj_tan: [f32; 4],
    // colour x intensity
    proj_color: [f32; 4],
    // mean lightmap texel under the grass ground (rgb), 1 in w when known: the grass blades take their ground's light from it
    grass_lm: [f32; 4],
    // static cascade: world -> light space of the sun map around the camera (static geometry only)
    shadow_view_proj2: [[f32; 4]; 4],
    // static cascade on, tap radius (uv), half extent (m), offset towards the sun (m)
    shadow3: [f32; 4],
    // vertex-lit ambient (`VlitAmbient`): cube face means, gradient, (on, ShadeMinY, 1 / (max - min), 0)
    amb_cube: [[f32; 4]; 6],
    amb_grad: [[f32; 4]; 17],
    amb_shade: [f32; 4],
    // near cascade: uv rectangle of everything drawn into it (min x, min y, max x, max y), grown by the widest filter reach
    shadow_box: [f32; 4],
    // near cascade: nearest light-space depth drawn into it; fine static cascade: on, layer, offset towards the sun (m)
    shadow4: [f32; 4],
    // wide static map: layer (0: none), offset towards the sun (m), unused x2
    shadow5: [f32; 4],
    // wide static map: world -> light space
    shadow_view_projw: [[f32; 4]; 4],
    // car LightFromMap: r' of the day branch below the focus car, 1 by day, unused x2
    car_lfm: [f32; 4],
    // block spot/ball lights of the vertex prelight (`blocklight.rs`): count, unused x3; then per light (pos, radius),
    // (dir, falloff), (diffuse, k2), (cos inner, cos outer, k1, 1 - (d/r)^2 attenuation)
    blk_n: [f32; 4],
    blk: [[f32; 4]; 4 * BLOCK_LIGHTS_MAX],
    // improved look (`improved::scene_params`), spot shadow maps: light-space matrices, (position, range), (beam, cos outer)
    imp: [[f32; 4]; 2],
    imp_spot_vp: [[[f32; 4]; 4]; crate::improved::SPOT_MAPS],
    imp_spot: [[f32; 4]; 2 * crate::improved::SPOT_MAPS],
    // TMVS engine side while the chain runs (`tmvs_engine_globals`): RoadSheenFix; water calm lod bias, finest level,
    // ripple share
    tmvs: [f32; 4],
    // TMVS GhostTint: colour, alpha
    ghost_tint: [f32; 4],
    // render scale (`fsr.rs`): log2 and value, 0 and 1 at full size
    scale: [f32; 4],
    // shadows of the player's car from block lamps (`CasterLamp`): count, unused x3; light cameras; (position, darkness)
    car_lamp_n: [f32; 4],
    car_lamp_vp: [[[f32; 4]; 4]; CAR_LAMPS],
    car_lamp: [[f32; 4]; CAR_LAMPS],
    // fine static cascade (`FINE_SHADOW_EXTENT`)
    shadow_view_proj3: [[f32; 4]; 4],
    // light without a lightmap rectangle (`FreeLight`): on, sun term by N.L; level of the mirror image that has the
    // game's size, unused; rows of 4, the general ones first
    free: [f32; 4],
    free_rows: [[f32; 4]; 4 * FREE_ROWS],
    // portals in the ground, `car_lamp_n[1]` of them (`portal::holes`)
    holes: [[f32; 4]; 3 * portal::HOLES],
    // 1 / FogMaxDepth of the sea water (0: none), part of the refraction target in use (x, y)
    sea: [f32; 4],
    // height of the near plane above the water at the middle of the picture, and per NDC x and y (`Under`)
    under: [f32; 4],
    sea_fog: [[f32; 4]; crate::env::WATER_FOG_ROWS],
}

/// Different row sets of a [`FreeLight`]; materials beyond take the general one.
const FREE_ROWS: usize = 48;

/// Shadows of the player's car from block lamps at a time (`ShadowCountCarHuman` is 4 by night and at sunset).
const CAR_LAMPS: usize = 4;
/// Sphere around the car that a lamp's shadow camera covers: radius and height of its centre above the car's origin.
const CAR_LAMP_RADIUS: f32 = 3.2;
const CAR_LAMP_CENTRE: f32 = 0.5;

/// A block lamp that throws a shadow of the player's car this frame.
#[derive(Clone, Copy, Debug)]
struct CasterLamp {
    view_proj: Mat4,
    pos: Vec3,
    dark: f32,
}

/// Block lights in the shader at a time: the nearest to the camera.
const BLOCK_LIGHTS_MAX: usize = 32;

/// Mean lightmap texel (level 0) over the rectangles of the grass ground instances; w = 1, or 0 without any.
fn ground_lightmap_mean(atlas: &TextureImage, rects: impl Iterator<Item = [f32; 4]>) -> [f32; 4] {
    let Some(base) = atlas.mips.first() else { return [0.0; 4] };
    let (w, h) = (atlas.width as usize, atlas.height as usize);
    let rgba;
    let px: &[u8] = match atlas.format {
        crate::texture::TexFormat::Rgba8 => base,
        f => match crate::texture::decode_bc(f, base, atlas.width, atlas.height) {
            Some(d) => {
                rgba = d;
                &rgba
            }
            None => return [0.0; 4],
        },
    };
    if px.len() < w * h * 4 {
        return [0.0; 4];
    }
    let (mut sum, mut n) = ([0.0f64; 3], 0u64);
    for r in rects {
        if r[0] <= 0.0 || r[1] <= 0.0 {
            continue;
        }
        let (x0, x1) = (((r[2] * w as f32) as usize).min(w - 1), (((r[2] + r[0]) * w as f32) as usize).min(w));
        let (y0, y1) = (((r[3] * h as f32) as usize).min(h - 1), (((r[3] + r[1]) * h as f32) as usize).min(h));
        for y in y0..y1.max(y0 + 1) {
            for x in x0..x1.max(x0 + 1) {
                let o = (y * w + x) * 4;
                for (c, s) in sum.iter_mut().enumerate() {
                    *s += f64::from(px[o + c]) / 255.0;
                }
                n += 1;
            }
        }
    }
    if n == 0 {
        return [0.0; 4];
    }
    [(sum[0] / n as f64) as f32, (sum[1] / n as f64) as f32, (sum[2] / n as f64) as f32, 1.0]
}

/// Sun shadow maps: a near cascade around the car and, from
/// `QualityLevel::Medium`, a far one for the other cars. Texels per side by quality level.
const SHADOW_SIZE_LOW: u32 = 1024;
const SHADOW_SIZE_HIGH: u32 = 2048;
/// Half extent of the far cascade (m, in light space around the car): opponents and ghosts.
pub(crate) const SHADOW_FAR_EXTENT: f32 = 48.0;
/// Near/far plane distance of the light camera (m).
const SHADOW_DEPTH_RANGE: f32 = 399.0;
/// Contact-hardening filter (`QualityLevel::High`): penumbra width per metre between receiver and
/// blocker, and its limits in metres. The original's SoftShadow widths are not known [V].
const SHADOW_PENUMBRA: f32 = 0.15;
const SHADOW_PENUMBRA_MAX: f32 = 0.45;

fn shadow_size(level: QualityLevel) -> u32 {
    if level >= QualityLevel::Medium { SHADOW_SIZE_HIGH } else { SHADOW_SIZE_LOW }
}
/// Only the car casts, so the map covers the car alone (in light space; its shadow reaches any
/// distance along the light): receivers outside this footprint skip the taps.
pub(crate) const SHADOW_EXTENT: f32 = 4.0;
/// Static cascade (scenes without a baked lightmap): the original lights these with its shadow buffer
/// (`DeferredShadowPssm`, `ShadowDiffus` in the Techno shaders); one sun map of the static scene around the
/// camera stands in for its splits. Half width, snapping step of the centre, distance of the eye along the sun.
const STATIC_SHADOW_EXTENT: f32 = 256.0;
const STATIC_SHADOW_SNAP: f32 = 32.0;
/// Largest half width of the wide static map, which covers the whole track beyond the static cascade.
const WIDE_SHADOW_MAX: f32 = 1500.0;
/// Fine static cascade: the original's splits end at 4, 10, 27, 60 and 140 m (analysis of the original executable,
/// analysis of the original executable) with 1280 texels each; the 0.25 m texels of the wide one lose anything as thin as a lamp
/// head (BayA3) or the girder of a start arch (A04).
const FINE_SHADOW_EXTENT: f32 = 64.0;
const FINE_SHADOW_SNAP: f32 = 8.0;
/// Over a lightmap the fine cascade serves the original's splits up to this depth and is cut to what the camera sees of it:
/// the original fits each split to its slice of the view (analysis of the original executable), which gives the third one
/// about 0.05 x 0.03 m texels at the start of A04. With 0.0625 m the grid above it falls into dots.
const FINE_SPLIT_FAR: f32 = 27.0;
const FINE_SPLIT_SNAP: f32 = 4.0;
/// Step of the fitted reach, so that the map stands still while the camera nods.
const FINE_REACH_STEP: f32 = 4.0;
/// Fixed-pipeline draw lists that go through the indirect buffer: water reflection (opaque, cut-out, sky; above
/// the water), refraction (opaque, underwater, cut-out; below it), each split into the groups wholly on that side
/// (`water_side`) and the rest, then the static cascade (opaque, cut-out).
const WATER_LISTS: [(MaterialClass, bool); 6] = [
    (MaterialClass::Opaque, true),
    (MaterialClass::AlphaTest, true),
    (MaterialClass::Sky, true),
    (MaterialClass::Opaque, false),
    (MaterialClass::Underwater, false),
    (MaterialClass::AlphaTest, false),
];
const FIXED_STATIC: usize = 12;
const FIXED_LISTS: usize = 14;
const STATIC_SHADOW_EYE: f32 = 1500.0;
/// Offset of the four taps in metres (soft edge).
const SHADOW_SOFT: f32 = 0.018;
/// `GbxShadowInShaderRgb1`: the share of direct sun left in shadow (ShadowDiffus floor).
const SHADOW_IN_SHADER_RGB: f32 = 0.15;
/// Darkening of RGB-lightmap (TLight) surfaces in full shadow, a multiplicative pass in the
/// original (ShadowBufferSoft); fitted to capture 404 (banner 217 in shadow against 252).
const SHADOW_TLIGHT: f32 = 0.14;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct GpuMaterial {
    color: [f32; 4],
    slot: u32,
    class: u32,
    flags: u32,
    alpha_ref: f32,
    /// Specular map slot; 0 until the texture is loaded.
    spec_slot: u32,
    /// `SHADING_*`.
    shading: u32,
    /// Occlusion map (TOcc) or mask (self-illuminated) and lighting map (TLight, alpha =
    /// occlusion), all on `uv2`; 0 until loaded.
    occ_slot: u32,
    light_slot: u32,
    /// Fresnel table of a block material; 0 = the global one.
    fresnel_slot: u32,
    /// Layers of the ambient and soft reflection cube arrays.
    amb_layer: u32,
    refl_layer: u32,
    /// Tangent-space normal map on `uv0` (`.agb`, block materials); 0 = vertex normal.
    /// `SHADING_TERRAIN` reuses this and `fresnel_slot` (see `terrain_scales`).
    normal_slot: u32,
}

/// `SHADING_TERRAIN` with `MATERIAL_FLAG_POS_UV`: metres-to-UV scales, planar on world x/z, of
/// the diffuse (Blend1, f32 bits in `fresnel_slot`), Blend2 (f32 bits in `normal_slot`) and the
/// low-frequency BlendI mask (a half in the top 16 bits of `flags`). Blend2/BlendI sit in the
/// specular/occlusion slots, Blend3 or Borders (`TDiffA`, mesh uv0) in the lighting slot. Keeps the
/// entry at 64 bytes (one cache line).
fn terrain_scales(main: f32, blend2: f32, mask: f32) -> (u32, u32, u32) {
    (main.to_bits(), blend2.to_bits(), u32::from(f16_bits(mask)) << 16)
}

/// f32 to IEEE half (round to nearest, tiny values flushed to zero, no NaN handling).
fn f16_bits(v: f32) -> u16 {
    let b = v.to_bits();
    let sign = ((b >> 16) & 0x8000) as u16;
    let exp = ((b >> 23) & 0xff) as i32 - 127 + 15;
    if exp <= 0 {
        return sign;
    }
    if exp >= 31 {
        return sign | 0x7c00;
    }
    sign | ((exp as u32) << 10).wrapping_add(((b & 0x7f_ffff) + 0x1000) >> 13).min(0x7c00) as u16
}

/// Instance flag (`GpuInstance::misc[3]`): the mesh has a second texture set (`uv2`).
const INSTANCE_HAS_UV2: u32 = 2;
/// Instance of a `VDep Fence` strip mesh (vertex shader collapses and slides the strips).
const INSTANCE_FENCE: u32 = 4;
/// More blade meshes than any field of 32 x 32 cells has (up to 5 per cell).
const BLADES_OF_A_STADIUM: u32 = 5 * 32 * 32;
/// Opaque and cut-out scene instances: `vs_world` orders coplanar surfaces of different instances by a tiny depth step.
const INSTANCE_TIE_ORDER: u32 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AuxMap {
    Specular,
    /// Occlusion (block) or mask (self-illuminated).
    Occlusion,
    Lighting,
    Fresnel,
    Normal,
}

/// Shading models of `GpuMaterial::shading` (must match shader.wgsl).
const SHADING_LEGACY: u32 = 0;
/// Techno2 block shaders `TDiff… TOcc/TLight CSpecSoft`.
const SHADING_BLOCK: u32 = 1;
/// `TSelfI TDiffA PX2` (screens, adverts): unlit, `lerp(Advert, Mask, Mask.a)` (5.7).
const SHADING_SELF_ILLUM: u32 = 2;
/// Stadium grass (`Grass … PC3`, `Diff Diff A [Light] X2 Grass[2] PC3`, 5.3).
const SHADING_GRASS: u32 = 3;
/// Car paint `CarSkin/CarDetails MultiSpec PC3` (5.4), dynamic meshes only.
const SHADING_CAR: u32 = 4;
/// `SHADING_BLOCK` with a tangent-space normal map: only these pipelines build the derivative
/// frame and read the map (both cost ~15 % of the opaque pass when done for every block pixel).
const SHADING_BLOCK_NRM: u32 = 5;
/// Terrain `PDiff PDiff PA [TDiffA] PX2`, `PDisp PDiff …`: position-mapped blend layers
/// (`terrain_scales`); own pipelines so no other model pays for the derivatives.
const SHADING_TERRAIN: u32 = 6;
/// Opaque and alpha-tested pipelines exist once per model; index = `SHADING_*`.
const SHADING_MODELS: usize = 7;
/// Shading models with lean pipelines: without the special-case branches (`special` in the shader), which are
/// heavy in registers. Their materials with a special-case flag get the full pipeline (`pipeline_shading`).
const SHADING_LEAN: [u32; 4] = [SHADING_SELF_ILLUM, SHADING_GRASS, SHADING_CAR, SHADING_BLOCK_NRM];
/// Marks the full pipeline of a lean shading model in a draw group's shading.
const SHADING_FULL: u32 = 16;
/// Marks blended draw groups of one-sided materials: their pipeline culls back faces, which `fs_blend` would
/// discard anyway (RallyA3 start: the bridge underside cost 0.2 ms at 1440p).
const SHADING_ONE_SIDED: u32 = 32;
/// Marks cut-out groups of the scenery (foliage, grids): drawn after the other cut-outs in two passes, coverage into the depth
/// first, then the colour at equal depth. In one pass discard and alpha-to-coverage cost up to a quarter of the frame rate
///.
pub(crate) const SHADING_CUT: u32 = 64;
const SPECIAL_FLAGS: u32 = crate::env::MATERIAL_FLAG_CSPEC
    | crate::env::MATERIAL_FLAG_VLIT
    | crate::env::MATERIAL_FLAG_SOIL
    | crate::env::MATERIAL_FLAG_WINDOWS
    | crate::env::MATERIAL_FLAG_CAR_GLASS
    | crate::env::MATERIAL_FLAG_TRAFFIC_GLOW
    | crate::env::MATERIAL_FLAG_NO_AMBIENT;

/// Pipeline key of a material: its shading model, plus `SHADING_FULL` where a lean pipeline would drop a
/// branch it needs (the upper flag half holds texture scales for terrain and grass).
fn pipeline_shading(shading: u32, flags: u32) -> u32 {
    let flags = if shading == SHADING_GRASS || shading == SHADING_TERRAIN { flags & 0xffff } else { flags };
    if SHADING_LEAN.contains(&shading) && flags & SPECIAL_FLAGS != 0 { shading | SHADING_FULL } else { shading }
}

/// `pipeline_shading` plus the one-sided mark for the blended class.
fn class_pipeline_shading(class: MaterialClass, shading: u32, flags: u32) -> u32 {
    let one_sided = class == MaterialClass::AlphaBlend && flags & crate::env::MATERIAL_FLAG_ONE_SIDED != 0;
    pipeline_shading(shading, flags) | if one_sided { SHADING_ONE_SIDED } else { 0 }
}

/// The scenery cut-outs `SHADING_CUT` covers: their alpha comes from the diffuse map alone (`vs_cut_depth`).
fn cut_in_two_passes(d: &MaterialDesc, class: MaterialClass, shading: u32) -> bool {
    class == MaterialClass::AlphaBlend && shading == SHADING_LEGACY && d.cut_out() && !d.island_windows() && !car_glass(d)
}

const SHADING_ALL: [u32; SHADING_MODELS] = [
    SHADING_LEGACY,
    SHADING_BLOCK,
    SHADING_SELF_ILLUM,
    SHADING_GRASS,
    SHADING_CAR,
    SHADING_BLOCK_NRM,
    SHADING_TERRAIN,
];

/// TMVS RoadSheenFix's materials (plugin.cpp:5064-5070, 3790-3810, 4514-4540): Stadium blocks, whose first texture
/// (the diffuse map) has `Stadium` in its path, with a FresnelSpec table; their reflection cube too where it is
/// DefaultCubeReflectSoft (plugin.cpp:5080). Capture 464's material table: 20-62, 66-71 and 84, not the grass or the ads.
fn road_sheen_flags(shading: u32, diffuse: Option<&str>, desc: Option<&MaterialDesc>) -> u32 {
    let (true, Some(file), Some(d)) = (is_block(shading), diffuse, desc) else { return 0 };
    let fresnel = d.shader_fresnel.as_deref().or(d.bitmap("Fresnel"));
    if !file.contains("Stadium") || !fresnel.is_some_and(|f| f.to_ascii_lowercase().contains("fresnelspec")) {
        return 0;
    }
    let horizon = d.bitmap("ReflectSoft").is_some_and(|c| c.to_ascii_lowercase().contains("cubereflectsoft"));
    crate::env::MATERIAL_FLAG_ROAD_SHEEN | if horizon { crate::env::MATERIAL_FLAG_ROAD_HORIZON } else { 0 }
}

fn is_block(shading: u32) -> bool {
    shading == SHADING_BLOCK || shading == SHADING_BLOCK_NRM
}
/// Cube array layers for the ambient and reflection cubes of a scene.
const ENV_LAYERS: usize = 8;
/// The hard environment cube of the car paint shaders (`EnvCubic` of every `*CarSkin`/
/// `*CarDetails` material, remapped per mood like the block cubes).
const CAR_ENV_CUBE: &str = r"Techno\Media\Texture\DefaultEnvCubic.Texture.gbx";

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct IndirectArgs {
    index_count: u32,
    instance_count: u32,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SlotState {
    Pending,
    Loaded,
    Failed,
    /// Not requested: no static instance uses it (yet); dynamic meshes request it on use.
    Unused,
}

struct Slot {
    path: String,
    state: SlotState,
    view: wgpu::TextureView,
    /// Materials using this texture as diffuse.
    users: Vec<u32>,
    /// Materials using this texture as specular, occlusion or lighting map.
    aux_users: Vec<(u32, AuxMap)>,
    error: Option<String>,
}

struct Pipelines {
    sky: wgpu::RenderPipeline,
    background: wgpu::RenderPipeline,
    /// Per shading model.
    opaque: [wgpu::RenderPipeline; SHADING_MODELS],
    alphatest: [wgpu::RenderPipeline; SHADING_MODELS],
    /// Full shader for the lean shading models, per `SHADING_LEAN`.
    opaque_full: [wgpu::RenderPipeline; 4],
    alphatest_full: [wgpu::RenderPipeline; 4],
    /// `SHADING_CUT`: depth of the covered samples, then colour at equal depth; two-sided, one-sided.
    cut_depth: [wgpu::RenderPipeline; 2],
    cut_color: [wgpu::RenderPipeline; 2],
    decal: wgpu::RenderPipeline,
    water: wgpu::RenderPipeline,
    /// Background, opaque and cut-out geometry drawn mirrored at the water level into the
    /// reflection target (single-sampled, mirroring flips the winding).
    reflect: wgpu::RenderPipeline,
    reflect_opaque: wgpu::RenderPipeline,
    reflect_cutout: wgpu::RenderPipeline,
    /// `SHADING_CUT` in the mirror: depth of the solid parts, then colour at equal depth.
    reflect_cut: [wgpu::RenderPipeline; 2],
    /// Opaque groups wholly above the water level: no discard, so the early depth test stays on.
    reflect_solid: wgpu::RenderPipeline,
    /// Opaque and cut-out geometry below the water level into the refraction target.
    refract_opaque: wgpu::RenderPipeline,
    refract_cutout: wgpu::RenderPipeline,
    /// Opaque and underwater groups wholly below the water level (no discard).
    refract_solid: wgpu::RenderPipeline,
    /// Cars and moving parts below the water level: solid, blended (colour only, alpha keeps the depth of what lies
    /// behind), ghost glass.
    refract_moving: [wgpu::RenderPipeline; 3],
    /// The refraction target over the whole picture (`underwater.rs`).
    under: wgpu::RenderPipeline,
    blend: wgpu::RenderPipeline,
    blend_one_sided: wgpu::RenderPipeline,
    /// Parts of the own best-run ghost (`INSTANCE_GHOST_GLASS`): blended, one-sided, no texture reads.
    ghost_glass: wgpu::RenderPipeline,
    /// TMVS GhostTint: two-sided, one-sided.
    ghost_tint: [wgpu::RenderPipeline; 2],
    additive: wgpu::RenderPipeline,
    /// `additive` into the TMVS added-light target (`crate::added`).
    additive_added: wgpu::RenderPipeline,
    wire: Option<wgpu::RenderPipeline>,
    /// Depth only, into the sun shadow map.
    shadow: wgpu::RenderPipeline,
    /// Static cascade casters with a texture alpha (cut-outs, `Trans` foliage): alpha tested at 0.5.
    shadow_cut: wgpu::RenderPipeline,
    /// `Caps::depth_prepass`: depth only for the static opaque class, pushed slightly towards the far plane.
    prepass: Option<wgpu::RenderPipeline>,
}

impl Pipelines {
    fn for_class(&self, c: MaterialClass, shading: u32) -> &wgpu::RenderPipeline {
        if c == MaterialClass::AlphaTest && shading & SHADING_CUT != 0 {
            return &self.cut_color[usize::from(shading & SHADING_ONE_SIDED != 0)];
        }
        if shading & SHADING_FULL != 0
            && let Some(k) = SHADING_LEAN.iter().position(|&l| l == shading & !SHADING_FULL)
        {
            match c {
                MaterialClass::Opaque | MaterialClass::Underwater => return &self.opaque_full[k],
                MaterialClass::AlphaTest => return &self.alphatest_full[k],
                _ => {}
            }
        }
        let s = ((shading & !SHADING_FULL) as usize).min(SHADING_MODELS - 1);
        match c {
            MaterialClass::Opaque => &self.opaque[s],
            MaterialClass::AlphaTest => &self.alphatest[s],
            MaterialClass::Decal => &self.decal,
            MaterialClass::Sky => &self.background,
            MaterialClass::Water => &self.water,
            MaterialClass::AlphaBlend if shading & SHADING_ONE_SIDED != 0 => &self.blend_one_sided,
            MaterialClass::AlphaBlend => &self.blend,
            MaterialClass::Additive => &self.additive,
            MaterialClass::Underwater => &self.opaque[s],
        }
    }
}

struct Reflection {
    /// The mirror image with its mip chain, as the water reads it.
    view: wgpu::TextureView,
    levels: Vec<wgpu::TextureView>,
    halve: Vec<wgpu::BindGroup>,
    /// Refraction target: the scene below the water level from the main camera.
    refr: wgpu::TextureView,
    depth: wgpu::TextureView,
    size: (u32, u32),
    /// Level whose texels are as large as those of the game's image.
    game_level: f32,
    bind: wgpu::BindGroup,
}

/// See [`SceneRenderer::dynamic_limit`].
const DYNAMIC_BYTES: usize = 192 << 20;

fn box_around(mesh: &Mesh) -> Mesh {
    let (lo, hi) = mesh_aabb(&mesh.vertices);
    let (lo, hi) = (Vec3::from(lo), Vec3::from(hi));
    let n = mesh.vertices.len().max(1) as f32;
    let color = mesh.vertices.iter().fold([0.0; 4], |sum: [f32; 4], v| std::array::from_fn(|i| sum[i] + v.color[i] / n));
    let mut out = Mesh::default();
    for axis in 0..3 {
        for side in [0.0f32, 1.0] {
            let mut normal = [0.0; 3];
            normal[axis] = 2.0 * side - 1.0;
            let base = out.vertices.len() as u32;
            for [a, b] in [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0f32]] {
                let mut share = Vec3::splat(side);
                (share[(axis + 1) % 3], share[(axis + 2) % 3]) = (a, b);
                out.vertices.push(tmf_scene::Vertex { position: (lo + (hi - lo) * share).to_array(), normal, color, uv0: [a, b] });
            }
            out.indices.extend(if side > 0.0 { [0, 1, 2, 0, 2, 3] } else { [0, 2, 1, 0, 3, 2] }.map(|i| base + i));
        }
    }
    out
}

struct DynMesh {
    range: MeshRange,
    material: u32,
    /// Vertices and indices [`SceneRenderer::replace_dynamic_mesh`] may write.
    room: [usize; 2],
}

struct Bundles {
    list: Vec<wgpu::RenderBundle>,
    draws: u32,
}

pub struct SceneRenderer {
    device: Dev,
    queue: wgpu::Queue,
    format: wgpu::TextureFormat,
    settings: Settings,
    caps: Caps,
    pub env: Environment,

    bgl0: wgpu::BindGroupLayout,
    bgl1: wgpu::BindGroupLayout,
    particles: crate::particles::Particles,
    /// Clouds of the original sky (Stadium) and their billboards of the current frame.
    clouds: Option<CloudLayer>,
    sun: Option<SunLayer>,
    lamps: Option<LampLayer>,
    sun_occ: crate::sunocc::SunOcclusion,
    /// Wind shift (m along z) of the cloud list since its last rebuild, `Globals::clouds_gain.w`.
    cloud_shift: f32,
    sprites: crate::sprites::Sprites,
    /// Sprite batches for the next `load_scene*` (`set_sprites`).
    pending_sprites: Option<Vec<tmf_scene::SpriteBatch>>,
    pending_blocks: Vec<u32>,
    /// Linked mobils for the next `load_scene*` (`set_linked_solids`).
    pending_linked: Vec<tmf_scene::LinkedSolid>,
    /// Spinning linked parts of the current scene.
    linked: Vec<crate::linked::LinkedLive>,
    /// Block spot lights of the scene (`set_block_lights`).
    block_lights: Vec<crate::blocklight::BlockLight>,
    beam_lamps: Vec<crate::improved::BeamLamp>,
    /// Lens flares of the block lights (`set_block_flares`) and their textures by path.
    block_flares: Vec<crate::blocklight::BlockFlare>,
    flare_tex: HashMap<String, ParticleTextureId>,
    /// Current flare value per block flare (`SLensFlare` +0x38), the clock of the last update and a request to
    /// jump to the steady state (stills).
    flare_fade: Vec<f32>,
    flare_clock: Option<f64>,
    flare_settle: bool,
    /// Camera-bound state of the views not being drawn (`select_view`); the drawn view's lives in the fields above.
    views: Vec<Option<ViewState>>,
    view: usize,
    /// Bumped by every `rebuild_bind0`: a view's cached bind groups older than this are rebuilt when it is selected.
    bind0_gen: u64,
    /// The selected view's cloud sprites go to the particle buffer at the next `render` even when its cache holds.
    clouds_reupload: bool,
    /// Bumped whenever the render bundles are dropped: a view's cached bundles older than this are not used.
    bundles_gen: u64,
    /// Time-driven animation (tweens, linked parts) is already written for this frame by an earlier view.
    skip_frame_updates: bool,
    layout: wgpu::PipelineLayout,
    shader: wgpu::ShaderModule,
    pipes: Pipelines,

    globals_buf: wgpu::Buffer,
    material_buf: wgpu::Buffer,
    material_cap: usize,
    sampler: wgpu::Sampler,
    lm_sampler: wgpu::Sampler,
    lin_sampler: wgpu::Sampler,
    /// The caller's projection of this frame, with the TAA jitter, before ViewDistance.
    sky_proj: Mat4,
    /// TMVS TextureFiltering in force (`update_texture_filtering`), 0 = off.
    tex_filtering: u16,
    lm_view: wgpu::TextureView,
    /// Ambient cube array, reflection cube array, global fresnel table (placeholders until a
    /// scene provides them).
    env_views: [wgpu::TextureView; 3],
    /// Mood of the next and current scene: environment colours and the texture remap.
    mood: Option<tmf_mood::MoodParams>,
    /// Texture source, mood and quality the slots were loaded with: a scene load with the same
    /// key keeps the slots (and their textures).
    slot_key: Option<(Arc<dyn TextureSource>, Option<tmf_mood::MoodParams>, TextureQuality)>,
    /// Aux maps per scene material (also the unloaded ones), for [`SceneRenderer::use_scene_material`].
    scene_aux: Vec<Vec<(AuxMap, u32)>>,
    /// Dynamic material -> scene material it copies (re-applied after a scene load).
    dyn_scene_mat: Vec<(u32, u32)>,
    timing: Option<Timing>,
    bloom: crate::postfx::Bloom,
    media: crate::media::MediaFx,
    media_overlays: crate::media::Overlays,
    /// Top of the background dome in its own space (`world.y`); 0 = none, sample by direction.
    dome_height: f32,
    /// Most common height of the water surfaces; `None`: no water, no reflection pass.
    water_level: Option<f32>,
    water: crate::water::Water,
    under: Option<underwater::Under>,
    dyn_water: dynwater::DynWater,
    /// Water reflection target (half size) with its depth, recreated with the size, and the
    /// group-0 bindings for drawing into it (without the target itself).
    reflection: Option<Reflection>,
    mirror_mips: Option<mirror::MirrorMips>,
    clock: Instant,
    /// Animation time set by the caller (video export); otherwise the time since creation.
    time: Option<f64>,
    /// With a set time: seconds it advances per rendered frame (a fixed-rate clock), and whether a frame was
    /// rendered since `set_time`.
    time_step: Option<f64>,
    time_rendered: bool,
    /// Bink videos on materials (`crate::bink`) and the block skins for the next scene load.
    videos: crate::bink::Videos,
    pending_skins: Option<Arc<tmf_bink::MapSkins>>,
    start_lights: StartLights,
    env_loaded: bool,
    /// Reflection cube layer of the car paint (`CAR_ENV_CUBE`), `u32::MAX` without one.
    car_env_layer: u32,
    has_lightmap: bool,
    lm_encoding: LightmapEncoding,
    free_light: Option<FreeLight>,
    free_rows: [[f32; 4]; 4 * FREE_ROWS],
    grass_lm: [f32; 4],
    lfm: crate::light_from_map::LightFromMap,
    car_lfm: f32,
    /// Car position `car_lfm` was probed at (NaN: probe again).
    car_lfm_at: Vec3,
    white_view: wgpu::TextureView,
    white_bind: wgpu::BindGroup,
    bind0: wgpu::BindGroup,
    bind_textures: Option<wgpu::BindGroup>,
    /// Without bindless: the texture bind group of each material (`materials` order), and the bind groups by
    /// slot set, kept until a texture view changes.
    mat_binds: Vec<wgpu::BindGroup>,
    mat_bind_cache: HashMap<[u32; 8], wgpu::BindGroup>,
    /// Bindless: slot views as of the last rebind, and how many array entries the bind group holds (rest
    /// unbound with `PARTIALLY_BOUND_BINDING_ARRAY`; `usize::MAX` before the first rebind).
    bound_views: Vec<wgpu::TextureView>,
    bound_len: usize,
    tex_dirty: bool,
    last_rebind: Instant,

    pub(crate) source: Option<Arc<dyn TextureSource>>,
    loader: Option<Loader>,
    slots: Vec<Slot>,
    path_to_slot: HashMap<String, u32>,

    vbuf: wgpu::Buffer,
    ibuf: wgpu::Buffer,
    inst_buf: wgpu::Buffer,
    /// Per scene instance: bit k set where block light slot k (`blk_sel`) may reach a vertex (vertex buffer 2).
    light_mask_buf: wgpu::Buffer,
    /// Per scene instance: world bounding sphere (centre, radius) of its vertices; infinite radius where the
    /// vertices move on the GPU or per frame (grass blades, tweened meshes, linked parts).
    inst_bounds: Vec<(Vec3, f32)>,
    /// Indices into `block_lights` of the slots in `Globals::blk`, as last written to `light_mask_buf`.
    blk_sel: Vec<u32>,
    /// `light_mask_buf` no longer matches `blk_sel` or the instances.
    light_masks_stale: bool,
    /// Per block light, once it was selected: the scene instances within its radius (`inst_bounds`).
    light_reach: Vec<Option<Vec<u32>>>,
    mask_scratch: Vec<u32>,
    ranges: Vec<MeshRange>,
    /// First range of the tweened vertex copies (all ranges from here on are animated).
    tween_ranges_from: usize,
    tweens: Vec<TweenLive>,
    tween_scratch: Vec<GpuVertex>,
    groups: Vec<DrawGroup>,
    instances: Vec<GpuInstance>,
    scene_index: Vec<u32>,
    materials: Vec<GpuMaterial>,
    scene_material_count: usize,
    pub scene_instances: usize,
    pub scene_triangles: u64,
    /// Time spent describing the scene's materials in the last `load_scene`.
    pub material_time: Duration,

    dyn_meshes: Vec<DynMesh>,
    dyn_verts: Vec<GpuVertex>,
    dyn_idx: Vec<u32>,
    dyn_materials: Vec<DynamicMaterial>,
    /// TMVS class bits (`crate::matmask`) per dynamic material, from its description (`set_car_paint`).
    dyn_tmvs_class: Vec<u32>,
    /// Dynamic materials with car paint and their Fresnel table, kept across scene reloads.
    dyn_car_paint: Vec<(u32, Option<String>)>,
    /// Car glass materials (`SportCarGlassPC3`) and their fresnel table, re-applied like `dyn_car_paint`.
    dyn_car_glass: Vec<(u32, Option<String>)>,
    /// Effects of the improved look (`crate::improved`), 0 = the original look.
    improved: u32,
    improved_post: Option<crate::improved::ImprovedPost>,
    improved_sky: Option<crate::improved_sky::ImprovedSky>,
    /// Shader packs (`crate::pack`, docs/PLUGIN-API.md 8): made when the first one is set; the list to rebuild them.
    packs: Option<crate::pack::Packs>,
    pack_list: Vec<crate::pack::ActivePack>,
    tmvs_capture: Option<std::sync::Arc<crate::TmvsCapture>>,
    pack_failures: Vec<(String, String)>,
    pack_mode_value: f32,
    tmvs_timing: bool,
    /// The additive draws again into a float target while the TMVS chain runs with `GameHdr` (`crate::added`).
    added: Option<crate::added::AddedLight>,
    /// TMVS caster maps (`crate::casters`), built on the first frame the chain asks for them.
    casters: Option<crate::casters::Casters>,
    /// The chain reads the caster maps this frame.
    casters_on: bool,
    /// The main pass's float targets and pipelines while the TMVS chain runs with GameHdr; made on first use.
    game_hdr: Option<GameHdr>,
    /// The main pass's pipelines while the chain runs: (float scene, tag target) and the set.
    pipes_chain: Option<((bool, bool), Pipelines)>,
    /// The scene shader with the TMVS tag outputs (`crate::matmask::tag_source`), made on first use.
    tag_shader: Option<wgpu::ShaderModule>,
    /// The TMVS material mask's targets while the chain runs with GameMaterials.
    mat_mask: Option<crate::matmask::Mask>,
    /// Floodlights with a shadow map (improved look): light index, light-space matrix; their globals and the pass
    /// bind groups. The maps hold the static scene and are redrawn when the selection changes.
    spots: Vec<(usize, Mat4)>,
    spot_redraw: bool,
    spot_globals: Vec<wgpu::Buffer>,
    spot_binds: Vec<wgpu::BindGroup>,
    /// Lamps with a shadow of the player's car this frame; globals and pass bind groups per lamp.
    car_lamps: Vec<CasterLamp>,
    lamp_globals: Vec<wgpu::Buffer>,
    lamp_binds: Vec<wgpu::BindGroup>,
    headlight: Option<Headlight>,
    /// Car matrix of this frame (`set_headlight_pose`); `None`: projector off.
    headlight_pose: Option<Mat4>,
    trail_in: crate::tmvs::trail::TrailIn,
    /// The first car model's tyres since the scene load (the player's), for the TMVS spray (`CarPose::wheels`).
    pub(crate) car_wheels: Option<[f32; 4]>,
    /// The video export's samples per frame (1 live): above 1 TMVS turns its edge smoothing and the TAA jitter off.
    pub(crate) export_samples: u32,
    /// A video export renders (TMVS `g_exporting`).
    pub(crate) exporting: bool,
    splash_test: u8,
    photo: Option<PhotoView>,
    photo_dof: Option<crate::photo_dof::PhotoDof>,
    car_lamps_hidden: bool,
    focus: Option<crate::focus::FocusProbe>,
    /// The compare split's other side with a look of its own (TMVS `g_pipelineB`), and its packs as set.
    other_packs: Option<crate::pack::Packs>,
    other_list: Vec<crate::pack::ActivePack>,
    /// [`Self::render_other`] draws.
    other_side: bool,
    portals: Option<portal::Portals>,
    /// The camera behind a portal draws ([`Self::render_portal_view`]).
    nested: Option<portal::Nested>,
    /// TMVS GameNight and EngineMoon.
    night: crate::tmvs::night::Night,
    /// Scene materials with the horizon painted on, and the groups drawn with them (TMVS GameSkyClouds).
    horizon_materials: Vec<bool>,
    horizon_groups: Vec<u32>,
    /// Ground height under the grass blades and their length (m); length 0 without blades.
    blades: [f32; 2],
    /// `s_index` of TMVS's Halton jitter (plugin.cpp:6516) and this frame's jitter in uv (`g_jitterUV`).
    taa_jitter_index: u32,
    taa_jitter_uv: [f32; 2],
    headlight_slot: u32,
    /// Texture paths of the `*CarSkin` materials and the replacement set by `set_car_skin`.
    car_skin_paths: Vec<String>,
    car_skin_view: Option<wgpu::TextureView>,
    dyn_vbuf: wgpu::Buffer,
    dyn_ibuf: wgpu::Buffer,
    dyn_inst_buf: wgpu::Buffer,
    /// All bits set for every dynamic instance (cars take every selected block light).
    dyn_mask_buf: wgpu::Buffer,
    dyn_scratch: Vec<GpuInstance>,
    /// (mesh, first instance, class, own-ghost glass, TMVS ghost tint) runs of `dyn_scratch`.
    dyn_draws: Vec<(u32, u32, MaterialClass, bool, bool)>,
    /// Shadow role (`ROLE_*`) of each entry of `dyn_scratch`.
    dyn_roles: Vec<u8>,
    shadow_roles: Option<ShadowRoles>,
    ghost_glass: std::ops::Range<usize>,
    ghost_cars: std::ops::Range<usize>,
    cuts: Vec<(std::ops::Range<usize>, Vec4)>,
    /// `ShadowRoles::map_key` of the map parts last drawn into the static cascade.
    map_shadow_key: u64,
    shadow: ShadowMap,
    /// Sun shadow camera of this frame; `None`: no shadows.
    shadow_vp: Option<Mat4>,
    /// Far cascade of this frame (other casters beyond the car's box); `None`: off.
    shadow_vp_far: Option<Mat4>,
    /// Near cascade: uv rectangle and nearest depth of its casters (`caster_bounds`).
    shadow_box: ([f32; 4], f32),
    globals_far_buf: wgpu::Buffer,
    globals_static_buf: wgpu::Buffer,
    globals_fine_buf: wgpu::Buffer,
    globals_wide_buf: wgpu::Buffer,
    /// Fine static cascade (`FINE_SHADOW_EXTENT`), in the last layer; `None`: off.
    fine: FineShadow,
    /// Sun map of the static scene around the camera; redrawn when its snapped centre or the sun moves.
    shadow_vp_static: Option<Mat4>,
    /// Static cascade casters over an RG lightmap (all but grass blades and the planar grass ground).
    lm_casters: Vec<bool>,
    /// Per group: backdrop, casts no sun shadow (`mark_backdrop`).
    backdrop: Vec<bool>,
    static_shadow_key: Option<[i32; 6]>,
    static_shadow_redraw: bool,
    /// One coarse sun map of the whole track over an RG lightmap, and its half width: the original has no baked sun
    /// where shadows are on, and the lightmap's leaves the Stadium's roofs and masts dark.
    shadow_vp_wide: Option<(Mat4, f32)>,
    wide_shadow_redraw: bool,
    shadow_focus: Vec3,
    shadows_on: bool,
    quality: RenderQuality,
    viewport: Option<Viewport>,
    /// A look being prepared (`request_shader_packs`).
    warm: warm::Warm,
    /// Geometry or materials changed since the last upload.
    dyn_dirty: bool,
    pending_uv2: Option<Vec<Option<Vec<[f32; 2]>>>>,
    /// All texture coordinate sets per mesh (`set_mesh_uv_sets`), for the next load.
    pending_uv_sets: Vec<Vec<Vec<[f32; 2]>>>,

    /// The 3D image's size: the target's (`fsr.full`), or smaller with TMVS RenderScale.
    size: (u32, u32),
    fsr: fsr::Fsr,
    msaa_view: Option<wgpu::TextureView>,
    depth_view: wgpu::TextureView,

    visible: [Vec<u32>; 8],
    indirect_buf: wgpu::Buffer,
    indirect_cap: usize,
    indirect_scratch: Vec<IndirectArgs>,
    bundles: Option<Bundles>,
    /// Profiling switches (`set_debug_features`).
    debug_features: u32,
    pub stats: FrameStats,
}

/// Timestamp indices in the query set.
const TS_BEGIN: u32 = 0;
const TS_OPAQUE: u32 = 1;
const TS_DYNAMIC: u32 = 2;
const TS_SKY: u32 = 3;
const TS_TRANSPARENT: u32 = 4;
const TS_END: u32 = 5;
/// End of the post effects (written only while they run).
const TS_POST: u32 = 6;
const TS_COUNT: u32 = 7;
const UPLOAD_TIME_BUDGET: std::time::Duration = std::time::Duration::from_micros(2000);
const TIMING_RING: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReadbackState {
    Free,
    /// Copy encoded in the last `render`; mapped at the next one (after the caller's submit).
    Written,
    Mapping,
}

struct Readback {
    buf: wgpu::Buffer,
    state: ReadbackState,
    /// The frame wrote the post-effect timestamp.
    post: bool,
    /// 0 pending, 1 mapped, 2 failed.
    done: Arc<std::sync::atomic::AtomicU8>,
}

#[derive(Clone, Copy, Debug, Default)]
struct FineShadow {
    vp: Option<Mat4>,
    key: Option<[i32; 8]>,
    redraw: bool,
    /// Half width and height (m); height runs up across the sun direction.
    half: Vec2,
    /// `fine_reach` in steps; (0, 0) with the fixed size.
    reach: [i32; 2],
}

struct ViewState {
    sun_occ: crate::sunocc::SunOcclusion,
    flare_fade: Vec<f32>,
    flare_clock: Option<f64>,
    /// `None` until the view was drawn once.
    cache: Option<ViewCache>,
}

/// Camera-bound maps of a view kept between frames, so a view redraws them only when its own camera asks for it:
/// the shadow maps (static cascade and floodlight maps; the car cascades are redrawn every frame anyway), the bind
/// groups that sample them, the floodlight choice and the block-light masks of the instances.
struct ViewCache {
    shadow: ShadowMap,
    bind0: wgpu::BindGroup,
    refl_bind: Option<wgpu::BindGroup>,
    spot_binds: Vec<wgpu::BindGroup>,
    bundles: Option<Bundles>,
    bundles_gen: u64,
    bind_gen: u64,
    spots: Vec<(usize, Mat4)>,
    spot_redraw: bool,
    shadow_vp_static: Option<Mat4>,
    static_shadow_key: Option<[i32; 6]>,
    static_shadow_redraw: bool,
    shadow_vp_wide: Option<(Mat4, f32)>,
    wide_shadow_redraw: bool,
    fine: FineShadow,
    map_shadow_key: u64,
    blk_sel: Vec<u32>,
    light_mask_buf: wgpu::Buffer,
    light_masks_stale: bool,
    clouds: crate::clouds::CloudCache,
}

struct Timing {
    set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    ring: Vec<Readback>,
    inside_passes: bool,
    period_ns: f64,
    /// Sums in ms: total, opaque, dynamic, sky, transparent, resolve.
    sum: [f64; 6],
    frames: u32,
    post_sum: f64,
    post_frames: u32,
    /// Ring entry written by the current frame.
    current: Option<usize>,
}

impl Timing {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
        let f = device.features();
        if !f.contains(wgpu::Features::TIMESTAMP_QUERY) {
            return None;
        }
        let bytes = u64::from(TS_COUNT) * 8;
        let set = device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("tmf-render-timestamps"),
            ty: wgpu::QueryType::Timestamp,
            count: TS_COUNT,
        });
        let resolve = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tmf-render-timestamps-resolve"),
            // BEGIN, END, POST at 256-byte steps when only pass timestamps exist (resolve alignment)
            size: 2 * wgpu::QUERY_RESOLVE_BUFFER_ALIGNMENT + 8,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let ring = (0..TIMING_RING)
            .map(|_| Readback {
                buf: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("tmf-render-timestamps-read"),
                    size: bytes,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
                state: ReadbackState::Free,
                post: false,
                done: Arc::new(std::sync::atomic::AtomicU8::new(0)),
            })
            .collect();
        Some(Timing {
            set,
            resolve,
            ring,
            inside_passes: f.contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_PASSES),
            period_ns: f64::from(queue.get_timestamp_period()),
            sum: [0.0; 6],
            frames: 0,
            post_sum: 0.0,
            post_frames: 0,
            current: None,
        })
    }

    /// Collects finished readbacks and maps the ones written by the previous frame.
    fn collect(&mut self, device: &wgpu::Device) {
        use std::sync::atomic::Ordering;
        let _ = device.poll(wgpu::PollType::Poll);
        for rb in &mut self.ring {
            if rb.state != ReadbackState::Mapping {
                continue;
            }
            match rb.done.load(Ordering::Acquire) {
                1 => {
                    let t: Vec<u64> = match rb.buf.slice(..).get_mapped_range() {
                        Ok(v) => bytemuck::cast_slice::<u8, u64>(&v).to_vec(),
                        Err(_) => Vec::new(),
                    };
                    rb.buf.unmap();
                    rb.state = ReadbackState::Free;
                    if t.len() == TS_COUNT as usize && t[TS_END as usize] > t[TS_BEGIN as usize] {
                        let ms = |a: u32, b: u32| {
                            t[b as usize].saturating_sub(t[a as usize]) as f64 * self.period_ns * 1e-6
                        };
                        let v = [
                            ms(TS_BEGIN, TS_END),
                            ms(TS_BEGIN, TS_OPAQUE),
                            ms(TS_OPAQUE, TS_DYNAMIC),
                            ms(TS_DYNAMIC, TS_SKY),
                            ms(TS_SKY, TS_TRANSPARENT),
                            ms(TS_TRANSPARENT, TS_END),
                        ];
                        let n = if self.inside_passes { 6 } else { 1 };
                        for k in 0..n {
                            self.sum[k] += v[k];
                        }
                        self.frames += 1;
                        let (end, post) = (t[TS_END as usize], t[TS_POST as usize]);
                        if rb.post && post > end {
                            self.post_sum += (post - end) as f64 * self.period_ns * 1e-6;
                            self.post_frames += 1;
                        }
                    }
                }
                2 => {
                    rb.state = ReadbackState::Free;
                }
                _ => {}
            }
        }
        for rb in &mut self.ring {
            if rb.state == ReadbackState::Written {
                rb.state = ReadbackState::Mapping;
                rb.done.store(0, Ordering::Release);
                let done = Arc::clone(&rb.done);
                rb.buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
                    done.store(if r.is_ok() { 1 } else { 2 }, Ordering::Release);
                });
            }
        }
        self.current = self.ring.iter().position(|r| r.state == ReadbackState::Free);
    }

    fn write(&self, pass: &mut wgpu::RenderPass<'_>, index: u32) {
        if self.current.is_some() && self.inside_passes {
            pass.write_timestamp(&self.set, index);
        }
    }

    /// `begin`: false when the water reflection pass already wrote `TS_BEGIN` (it counts as opaque).
    fn pass_writes(&self, begin: bool) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        self.current.map(|_| wgpu::RenderPassTimestampWrites {
            query_set: &self.set,
            beginning_of_pass_write_index: begin.then_some(TS_BEGIN),
            end_of_pass_write_index: Some(TS_END),
        })
    }

    fn reflection_writes(&self) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        self.current.map(|_| wgpu::RenderPassTimestampWrites {
            query_set: &self.set,
            beginning_of_pass_write_index: Some(TS_BEGIN),
            end_of_pass_write_index: None,
        })
    }

    fn post_writes(&self) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        self.current.map(|_| wgpu::RenderPassTimestampWrites {
            query_set: &self.set,
            beginning_of_pass_write_index: None,
            end_of_pass_write_index: Some(TS_POST),
        })
    }

    /// `post`: the post effects wrote `TS_POST` this frame (unwritten queries must not be resolved).
    fn resolve(&mut self, encoder: &mut wgpu::CommandEncoder, post: bool) {
        let Some(i) = self.current.take() else { return };
        self.ring[i].post = post;
        let dst = &self.ring[i].buf;
        if self.inside_passes {
            let n = if post { TS_COUNT } else { TS_POST };
            encoder.resolve_query_set(&self.set, 0..n, &self.resolve, 0);
            encoder.copy_buffer_to_buffer(&self.resolve, 0, dst, 0, Some(u64::from(n) * 8));
        } else {
            // only the pass begin/end (and post) queries were written
            let qs: &[u32] = if post { &[TS_BEGIN, TS_END, TS_POST] } else { &[TS_BEGIN, TS_END] };
            for (k, &q) in qs.iter().enumerate() {
                let at = k as u64 * wgpu::QUERY_RESOLVE_BUFFER_ALIGNMENT;
                encoder.resolve_query_set(&self.set, q..q + 1, &self.resolve, at);
                encoder.copy_buffer_to_buffer(&self.resolve, at, dst, u64::from(q) * 8, Some(8));
            }
        }
        self.ring[i].state = ReadbackState::Written;
    }

    fn take(&mut self) -> GpuTimings {
        let n = f64::from(self.frames.max(1));
        let t = GpuTimings {
            frames: self.frames,
            total_ms: self.sum[0] / n,
            opaque_ms: self.sum[1] / n,
            dynamic_ms: self.sum[2] / n,
            sky_ms: self.sum[3] / n,
            transparent_ms: self.sum[4] / n,
            resolve_ms: self.sum[5] / n,
            post_ms: self.post_sum / f64::from(self.post_frames.max(1)),
        };
        self.sum = [0.0; 6];
        self.frames = 0;
        self.post_sum = 0.0;
        self.post_frames = 0;
        t
    }
}

/// Light masks (vertex buffer 2) with every bit set: `n` instances that take all selected block lights.
fn all_lights_buffer(device: &wgpu::Device, n: usize) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("tmf-render-light-masks"),
        contents: &vec![0xffu8; n.max(1) * 4],
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
    })
}

/// Measurement only: `TMF_INDIRECT_SINGLE=1` issues one indirect draw per argument instead of one multi-draw.
fn multi_draw(pass: &mut wgpu::RenderPass<'_>, buf: &wgpu::Buffer, offset: u64, count: u32) {
    static SINGLE: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var_os("TMF_INDIRECT_SINGLE").is_some());
    if *SINGLE {
        for i in 0..u64::from(count) {
            pass.draw_indexed_indirect(buf, offset + i * 20);
        }
    } else {
        pass.multi_draw_indexed_indirect(buf, offset, count);
    }
}

fn class_slot(c: MaterialClass) -> usize {
    c.index() as usize
}

/// `2 * mean` of the Clouds texture the mood's source resolves (`DefaultClouds`, replaced by the mood folder).
fn clouds_gain(source: &dyn TextureSource) -> [f32; 3] {
    const PATH: &str = r"Techno\Media\Texture\DefaultClouds.Texture.Gbx";
    let Some(p) = source.load(PATH).ok().and_then(|i| prepare(i, false, TextureQuality::Full).ok()) else {
        return [1.0; 3];
    };
    let px = &p.mips[0];
    let n = (px.len() / 4).max(1) as f32;
    [0, 1, 2].map(|c| 2.0 * px.iter().skip(c).step_by(4).map(|&v| f32::from(v)).sum::<f32>() / (255.0 * n))
}

/// ShadeMinY / ShadeMaxY of the base scenes' `GxLightAmbient` (chunk 0x04005000, same in every size of
/// `<Env>Base*.Scene3d.Gbx`; Rally/Speed/Alpine keep the constructor default 0 / 500). Stadium (-16 / 256) has no gradient node, which the default branch does not model.
fn ambient_shade_y(environment: &str) -> [f32; 2] {
    match environment.to_ascii_lowercase().as_str() {
        "rally" | "speed" | "alpine" => [0.0, 500.0],
        "island" => [-8.0, 300.0],
        "coast" => [0.0, 150.0],
        _ => [-16.0, 256.0],
    }
}

/// The mood's `AmbientCube` and `AmbientGrad` (defaults `Techno\Media\Texture\DefaultAmbient*.Texture.gbx`, redirected
/// to `<Env>\Media\Moods\<Mood>\AmbCube.dds` / `AmbGrad.dds`).
fn vlit_ambient(source: &dyn TextureSource, shade_y: [f32; 2]) -> Option<crate::env::VlitAmbient> {
    let cube = source.load(r"Techno\Media\Texture\DefaultAmbientCube.Texture.gbx").ok().filter(|i| i.cube)?;
    let faces = cube_faces(&cube, false, false)?;
    let mut means = [[0.0f32; 3]; 6];
    for (m, f) in means.iter_mut().zip(&faces) {
        if f.format != TexFormat::Rgba8 {
            return None;
        }
        let px = &f.mips[0];
        let n = (px.len() / 4).max(1) as f32;
        *m = [0, 1, 2].map(|c| px.iter().skip(c).step_by(4).map(|&v| f32::from(v)).sum::<f32>() / (255.0 * n));
    }
    let g = source.load(r"Techno\Media\Texture\DefaultAmbientGrad.Texture.gbx").ok()?;
    let g = prepare(g, false, TextureQuality::Full).ok()?;
    if g.format != TexFormat::Rgba8 || g.width < 2 {
        return None;
    }
    let row = &g.mips[0][..g.width as usize * 4];
    let grad = std::array::from_fn(|i| {
        let x = ((i as f32 / 16.0) * (g.width - 1) as f32).round() as usize;
        [0, 1, 2].map(|c| f32::from(row[x * 4 + c]) / 255.0)
    });
    Some(crate::env::VlitAmbient { cube: means, grad, shade_min_y: shade_y[0], shade_max_y: shade_y[1] })
}

fn srgb_pow(c: [f32; 3], gamma: f32) -> [f32; 4] {
    [
        c[0].max(0.0).powf(gamma),
        c[1].max(0.0).powf(gamma),
        c[2].max(0.0).powf(gamma),
        1.0,
    ]
}

/// Sample count for colour `format` + depth. Counts other than 1 and 4 need
/// TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES on the device, whatever the adapter reports.
fn supported_samples(
    device: &wgpu::Device,
    adapter: Option<&wgpu::Adapter>,
    format: wgpu::TextureFormat,
    want: u32,
) -> u32 {
    let specific = device
        .features()
        .contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES);
    let mut s = want.clamp(1, 8).next_power_of_two().min(8);
    if !specific {
        return if s >= 4 { 4 } else { 1 };
    }
    let Some(a) = adapter else { return s };
    let (c, d) = (
        a.get_texture_format_features(format).flags,
        a.get_texture_format_features(DEPTH_FORMAT).flags,
    );
    while s > 1 && !(c.sample_count_supported(s) && d.sample_count_supported(s)) {
        s /= 2;
    }
    s
}

fn empty_buffer(
    device: &wgpu::Device,
    label: &str,
    size: u64,
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    crate::activity::buffer();
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size.max(16),
        usage,
        mapped_at_creation: false,
    })
}

/// What photo mode asks of a frame (TMVS `Pipeline::Inputs`: `focusPoint`, `freeze`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PhotoView {
    /// The clicked focus point in uv; `None`: the usual spot.
    pub focus: Option<[f32; 2]>,
    /// The tiles of a large photo: the focus and the haze colour keep their values.
    pub freeze: bool,
    /// Depth of field and sharpening for a frame without packs.
    pub plain: crate::PlainPhoto,
}

impl SceneRenderer {
    /// Compiles all pipelines up front (TM compiled on first bind and hitched). `format` may be
    /// sRGB or not; the shader compensates. `adapter` only clamps MSAA to what is supported.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        settings: Settings,
        adapter: Option<&wgpu::Adapter>,
    ) -> Self {
        let device = Dev::open(device, adapter);
        let r = Self::with_dev(&device, queue, format, settings, adapter);
        device.save_cache_later();
        r
    }

    fn with_dev(device: &Dev, queue: &wgpu::Queue, format: wgpu::TextureFormat, settings: Settings, adapter: Option<&wgpu::Adapter>) -> Self {
        let features = device.features();
        let limits = device.limits();
        // A device that holds fewer slots (some Android drivers report 21) would show every texture past the
        // last slot white; the non-bindless path draws all of them.
        let slots_cap = settings.texture_slots.max(16);
        let bindless = bindless_support(features, &limits, slots_cap);
        let samples = supported_samples(device, adapter, format, settings.msaa);
        let caps = Caps {
            bindless,
            bc: features.contains(wgpu::Features::TEXTURE_COMPRESSION_BC),
            wireframe: features.contains(wgpu::Features::POLYGON_MODE_LINE),
            // Qualcomm Adreno (vendor 0x5143): with wgpu's indirect-call validation the arguments come out zeroed (whole
            // track missing); without it the image is right, but BayA1 runs 42 instead of 45 FPS and C15 72 instead of
            // 100 (Adreno 750), so it keeps the direct path.
            indirect_first_instance: features.contains(wgpu::Features::INDIRECT_FIRST_INSTANCE)
                && (adapter.is_none_or(|a| a.get_info().vendor != QUALCOMM_VENDOR_ID)
                    || std::env::var_os("TMF_FORCE_INDIRECT").is_some()),
            texture_slots: if bindless { slots_cap } else { u32::MAX },
            samples,
            depth_prepass: depth_prepass_on(adapter),
        };

        let tex_entry = |binding, count| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count,
        };
        let cube_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::CubeArray,
                multisampled: false,
            },
            count: None,
        };
        let bgl0 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tmf-render-g0"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                tex_entry(4, None),
                cube_entry(5),
                cube_entry(6),
                tex_entry(7, None),
                wgpu::BindGroupLayoutEntry {
                    binding: 8,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                tex_entry(9, None),
                tex_entry(10, None),
                wgpu::BindGroupLayoutEntry {
                    binding: 11,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 12,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
            ],
        });
        let g1_entries: Vec<wgpu::BindGroupLayoutEntry> = if bindless {
            vec![tex_entry(0, std::num::NonZeroU32::new(slots_cap))]
        } else {
            (0..FB_TEXTURES as u32)
                .map(|b| tex_entry(b, None))
                .chain(std::iter::once(wgpu::BindGroupLayoutEntry {
                    binding: FB_TEXTURES as u32,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                }))
                .collect()
        };
        let bgl1 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tmf-render-g1"),
            entries: &g1_entries,
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tmf-render-layout"),
            bind_group_layouts: &[Some(&bgl0), Some(&bgl1)],
            immediate_size: 0,
        });
        let src = shader_source(bindless, slots_cap);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tmf-render-shader"),
            source: wgpu::ShaderSource::Wgsl(src.as_str().into()),
        });
        let pipes = make_pipelines(device, &shader, &layout, format, &caps, &settings, None);

        let globals_buf = empty_buffer(
            device,
            "tmf-render-globals",
            std::mem::size_of::<Globals>() as u64,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        let material_cap = 64;
        let material_buf = empty_buffer(
            device,
            "tmf-render-materials",
            (material_cap * std::mem::size_of::<GpuMaterial>()) as u64,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        );
        let sampler = make_sampler(device, settings.anisotropy);
        let lm_sampler = make_lm_sampler(device, 1);
        let lin_sampler = make_sampler(device, 1);
        let white = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("tmf-render-white"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &[255, 255, 255, 255],
        );
        let white_view = white.create_view(&wgpu::TextureViewDescriptor::default());
        let white_bind = if bindless {
            let white_views = vec![&white_view; slots_cap as usize];
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("tmf-render-white-bind"),
                layout: &bgl1,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureViewArray(&white_views),
                }],
            })
        } else {
            material_bind(device, &bgl1, &[&white_view; FB_TEXTURES], [0; 8])
        };
        let grey_cube = upload_cube_array(
            device,
            queue,
            vec![TextureImage {
                format: TexFormat::Rgba8,
                width: 1,
                height: 1,
                mips: (0..6).map(|_| vec![128, 128, 128, 0]).collect(),
                cube: true,
            }],
            false,
        )
        .expect("1x1 cube")
        .0;
        let env_views = [grey_cube.clone(), grey_cube, white_view.clone()];
        let shadow = ShadowMap::new(device, shadow_size(RenderQuality::default().shadows), 5);
        let globals_far_buf = empty_buffer(
            device,
            "tmf-render-globals-far",
            std::mem::size_of::<Globals>() as u64,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        let globals_fine_buf = empty_buffer(
            device,
            "tmf-render-globals-fine",
            std::mem::size_of::<Globals>() as u64,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        let globals_wide_buf = empty_buffer(
            device,
            "tmf-render-globals-wide",
            std::mem::size_of::<Globals>() as u64,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        let globals_static_buf = empty_buffer(
            device,
            "tmf-render-globals-static",
            std::mem::size_of::<Globals>() as u64,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        let bind0 = make_bind0(
            device,
            &bgl0,
            (&globals_buf, &material_buf),
            [&sampler, &lm_sampler, &lin_sampler],
            [&white_view, &white_view, &white_view],
            &env_views,
            (&shadow.view, &shadow.sampler),
        );
        let timing = if settings.gpu_timing {
            Timing::new(device, queue)
        } else {
            None
        };
        let vertex_usage = wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST;
        let index_usage = wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST;
        let (depth_view, msaa_view) = make_targets(device, format, (1, 1), samples, false);
        let slot0 = Slot {
            path: String::new(),
            state: SlotState::Loaded,
            view: white_view.clone(),
            users: Vec::new(),
            aux_users: Vec::new(),
            error: None,
        };
        let particles = crate::particles::Particles::new(
            device,
            &bgl0,
            &white_view,
            &particle_target(format, &caps),
        );
        let sprites = crate::sprites::Sprites::new(
            device,
            &bgl0,
            &bgl1,
            &shader,
            &crate::sprites::Target { format, samples: caps.samples, alpha_to_coverage: settings.alpha_to_coverage },
        );
        SceneRenderer {
            particles,
            clouds: None,
            sun: None,
            lamps: None,
            sun_occ: crate::sunocc::SunOcclusion::new(device),
            cloud_shift: 0.0,
            sprites,
            pending_sprites: None,
            pending_blocks: Vec::new(),
            pending_linked: Vec::new(),
            linked: Vec::new(),
            block_lights: Vec::new(),
            beam_lamps: Vec::new(),
            block_flares: Vec::new(),
            flare_tex: HashMap::new(),
            flare_fade: Vec::new(),
            flare_clock: None,
            flare_settle: false,
            views: Vec::new(),
            view: 0,
            bind0_gen: 0,
            clouds_reupload: false,
            bundles_gen: 0,
            skip_frame_updates: false,
            device: device.clone(),
            queue: queue.clone(),
            format,
            settings,
            caps,
            env: Environment::default(),
            bgl0,
            bgl1,
            layout,
            shader,
            pipes,
            globals_buf,
            material_buf,
            material_cap,
            sampler,
            lm_sampler,
            lin_sampler,
            tex_filtering: 0,
            sky_proj: Mat4::IDENTITY,
            lm_view: white_view.clone(),
            env_views,
            mood: None,
            timing,
            bloom: crate::postfx::Bloom::new(device, format),
            media: crate::media::MediaFx::default(),
            media_overlays: crate::media::Overlays::new(device, queue, format),
            dome_height: 0.0,
            water_level: None,
            water: Default::default(),
            under: None,
            dyn_water: Default::default(),
            reflection: None,
            mirror_mips: None,
            clock: Instant::now(),
            time: None,
            time_step: None,
            time_rendered: false,
            videos: crate::bink::Videos::new(),
            pending_skins: None,
            start_lights: StartLights::default(),
            env_loaded: false,
            car_env_layer: u32::MAX,
            has_lightmap: false,
            lm_encoding: LightmapEncoding::Rgb { scale: 2.0 },
            free_light: None,
            free_rows: [[0.0; 4]; 4 * FREE_ROWS],
            grass_lm: [0.0; 4],
            lfm: Default::default(),
            car_lfm: 1.0,
            car_lfm_at: Vec3::NAN,
            white_view,
            white_bind: white_bind.clone(),
            bind0,
            bind_textures: bindless.then_some(white_bind),
            mat_binds: Vec::new(),
            mat_bind_cache: HashMap::new(),
            bound_views: Vec::new(),
            bound_len: usize::MAX,
            tex_dirty: false,
            last_rebind: Instant::now(),
            source: None,
            loader: None,
            slots: vec![slot0],
            path_to_slot: HashMap::new(),
            vbuf: empty_buffer(device, "tmf-render-vertices", 64, vertex_usage),
            ibuf: empty_buffer(device, "tmf-render-indices", 64, index_usage),
            inst_buf: empty_buffer(device, "tmf-render-instances", 80, vertex_usage),
            light_mask_buf: all_lights_buffer(device, 1),
            inst_bounds: Vec::new(),
            blk_sel: Vec::new(),
            light_masks_stale: true,
            light_reach: Vec::new(),
            mask_scratch: Vec::new(),
            ranges: Vec::new(),
            tween_ranges_from: 0,
            tweens: Vec::new(),
            tween_scratch: Vec::new(),
            groups: Vec::new(),
            instances: Vec::new(),
            scene_index: Vec::new(),
            materials: Vec::new(),
            scene_material_count: 0,
            scene_instances: 0,
            scene_triangles: 0,
            material_time: Duration::ZERO,
            dyn_meshes: Vec::new(),
            dyn_verts: Vec::new(),
            dyn_idx: Vec::new(),
            dyn_materials: Vec::new(),
            dyn_tmvs_class: Vec::new(),
            dyn_car_paint: Vec::new(),
            dyn_car_glass: Vec::new(),
            improved: 0,
            improved_post: None,
            improved_sky: None,
            packs: None,
            pack_list: Vec::new(),
            tmvs_capture: None,
            pack_failures: Vec::new(),
            pack_mode_value: 0.0,
            tmvs_timing: false,
            added: None,
            casters: None,
            casters_on: false,
            game_hdr: None,
            pipes_chain: None,
            tag_shader: None,
            mat_mask: None,
            spots: Vec::new(),
            spot_redraw: false,
            spot_globals: Vec::new(),
            spot_binds: Vec::new(),
            car_lamps: Vec::new(),
            lamp_globals: Vec::new(),
            lamp_binds: Vec::new(),
            headlight: None,
            headlight_pose: None,
            trail_in: Default::default(),
            car_wheels: None,
            export_samples: 1,
            exporting: false,
            splash_test: 0,
            photo: None,
            focus: None,
            photo_dof: None,
            car_lamps_hidden: false,
            other_packs: None,
            other_list: Vec::new(),
            other_side: false,
            portals: None,
            nested: None,
            night: crate::tmvs::night::Night::new(),
            horizon_materials: Vec::new(),
            horizon_groups: Vec::new(),
            blades: [0.0; 2],
            taa_jitter_index: 0,
            taa_jitter_uv: [0.0; 2],
            headlight_slot: 0,
            car_skin_paths: Vec::new(),
            car_skin_view: None,
            slot_key: None,
            scene_aux: Vec::new(),
            dyn_scene_mat: Vec::new(),
            dyn_vbuf: empty_buffer(device, "tmf-render-dyn-vertices", 64, vertex_usage),
            dyn_ibuf: empty_buffer(device, "tmf-render-dyn-indices", 64, index_usage),
            dyn_inst_buf: empty_buffer(
                device,
                "tmf-render-dyn-instances",
                (DYNAMIC_INSTANCES * std::mem::size_of::<GpuInstance>()) as u64,
                vertex_usage,
            ),
            dyn_mask_buf: all_lights_buffer(device, DYNAMIC_INSTANCES),
            dyn_scratch: Vec::with_capacity(DYNAMIC_INSTANCES),
            dyn_draws: Vec::new(),
            dyn_roles: Vec::with_capacity(DYNAMIC_INSTANCES),
            shadow_roles: None,
            ghost_glass: 0..0,
            ghost_cars: 0..0,
            cuts: Vec::new(),
            map_shadow_key: 0,
            shadow,
            shadow_vp: None,
            shadow_vp_far: None,
            shadow_box: EMPTY_CASTER_BOUNDS,
            shadow_vp_static: None,
            lm_casters: Vec::new(),
            backdrop: Vec::new(),
            static_shadow_key: None,
            static_shadow_redraw: false,
            shadow_vp_wide: None,
            wide_shadow_redraw: false,
            globals_static_buf,
            globals_fine_buf,
            globals_wide_buf,
            fine: FineShadow::default(),
            globals_far_buf,
            shadow_focus: Vec3::ZERO,
            shadows_on: true,
            viewport: None,
            warm: Default::default(),
            quality: RenderQuality::default(),
            dyn_dirty: false,
            pending_uv2: None,
            pending_uv_sets: Vec::new(),
            size: (1, 1),
            fsr: fsr::Fsr::new(device, adapter, format, caps.samples),
            msaa_view,
            depth_view,
            visible: Default::default(),
            indirect_buf: empty_buffer(
                device,
                "tmf-render-indirect",
                20 * 64,
                wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
            ),
            indirect_cap: 64,
            indirect_scratch: Vec::new(),
            bundles: None,
            debug_features: 0,
            stats: FrameStats::default(),
        }
    }

    pub fn caps(&self) -> Caps {
        self.caps
    }

    /// Averages since the last call; `None` without `Settings::gpu_timing` or device support.
    /// Results arrive a few frames late.
    pub fn take_gpu_timings(&mut self) -> Option<GpuTimings> {
        self.timing.as_mut().map(Timing::take)
    }

    /// Switches [`Self::take_gpu_timings`] on or off while running; `false`: no timestamps on this device.
    pub fn set_gpu_timing(&mut self, on: bool) -> bool {
        if on != self.timing.is_some() {
            self.timing = if on { Timing::new(&self.device, &self.queue) } else { None };
        }
        self.device.features().contains(wgpu::Features::TIMESTAMP_QUERY)
    }

    /// GPU time per pass of the TMVS chain (`TIMESTAMP_QUERY`); off by default.
    pub fn set_tmvs_timing(&mut self, on: bool) {
        self.tmvs_timing = on;
    }

    /// Averages per TMVS pass since the last call (label "chain": the whole chain); `None` while off, unsupported
    /// or before the chain ran.
    pub fn take_tmvs_timings(&mut self) -> Option<Vec<crate::tmvs::PassTime>> {
        self.packs.as_mut().and_then(crate::pack::Packs::take_tmvs_timings)
    }

    pub fn settings(&self) -> Settings {
        self.settings
    }

    pub fn groups(&self) -> &[DrawGroup] {
        &self.groups
    }

    /// Changing MSAA or alpha to coverage rebuilds pipelines and targets once.
    pub fn set_settings(&mut self, s: Settings, adapter: Option<&wgpu::Adapter>) {
        let old = self.settings;
        self.settings = s;
        if s.msaa != old.msaa || s.alpha_to_coverage != old.alpha_to_coverage {
            self.fsr.own_samples = supported_samples(&self.device, adapter, self.format, s.msaa);
            self.caps.samples = self.wanted_samples();
            self.rebuild_for_samples();
        }
        if s.anisotropy != old.anisotropy {
            self.sampler = make_sampler(&self.device, self.albedo_anisotropy());
            self.rebuild_bind0();
        }
    }

    /// Pipelines and targets for `caps.samples` and `settings.alpha_to_coverage`.
    fn rebuild_for_samples(&mut self) {
        let s = self.settings;
        self.pipes = make_pipelines(
            &self.device,
            &self.shader,
            &self.layout,
            self.format,
            &self.caps,
            &s,
            None,
        );
        self.device.save_cache_later();
        self.pipes_chain = None;
        self.game_hdr = None;
        self.mat_mask = None;
        (self.depth_view, self.msaa_view) =
            make_targets(&self.device, self.format, self.size, self.caps.samples, self.sampled_depth());
        self.particles.retarget(&self.device, &particle_target(self.format, &self.caps));
        self.sprites.retarget(
            &self.device,
            &crate::sprites::Target {
                format: self.format,
                samples: self.caps.samples,
                alpha_to_coverage: s.alpha_to_coverage,
            },
        );
        self.drop_bundles();
    }

    /// Improved look (graphics option): a mask of `IMPROVED_*` effects, 0 = the original look. Rebuilds the scene
    /// pipelines when the shader effects change.
    pub fn set_improved(&mut self, effects: u32) {
        self.drop_request(false, true);
        let effects = if crate::MODS { effects & crate::improved::IMPROVED_ALL } else { 0 };
        if effects == self.improved {
            return;
        }
        let shader_changed = crate::improved::shader_effects(effects) != crate::improved::shader_effects(self.improved);
        let pd = self.packs_need_depth();
        let depth_changed = (crate::improved::needs_depth(effects) || pd) != (crate::improved::needs_depth(self.improved) || pd);
        let spots_changed = (effects ^ self.improved) & crate::improved::IMPROVED_SPOT_SHADOWS != 0;
        self.improved = effects;
        if effects & crate::improved::IMPROVED_CLOUDS != 0 {
            crate::skyclouds::prepare();
        } else {
            self.improved_sky = None;
        }
        if depth_changed {
            (self.depth_view, self.msaa_view) =
                make_targets(&self.device, self.format, self.size, self.caps.samples, crate::improved::needs_depth(effects) || pd);
        }
        if spots_changed {
            self.shadow = ShadowMap::new(&self.device, self.shadow.size, self.shadow_layers());
            self.static_shadow_key = None;
            self.spots.clear();
            self.views.clear();
            self.rebuild_bind0();
        }
        if let Some(c) = &mut self.clouds {
            c.cache = Default::default();
        }
        if shader_changed {
            let src = crate::improved::apply(shader_source(self.caps.bindless, self.caps.texture_slots), effects);
            self.shader = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("tmf-render-shader"),
                source: wgpu::ShaderSource::Wgsl(src.as_str().into()),
            });
            self.pipes = make_pipelines(
                &self.device,
                &self.shader,
                &self.layout,
                self.format,
                &self.caps,
                &self.settings,
                None,
            );
            self.pipes_chain = None;
            self.tag_shader = None;
            self.sprites.reset_chain();
            self.drop_bundles();
        }
    }

    pub fn improved(&self) -> u32 {
        self.improved
    }

    /// Shadow map layers: both car cascades, the static cascade, with the improved spot shadows one per spot, the wide
    /// static map (scenes with a lightmap) and last the fine static cascade.
    fn shadow_layers(&self) -> u32 {
        if self.improved & crate::improved::IMPROVED_SPOT_SHADOWS != 0 { 5 + crate::improved::SPOT_MAPS as u32 } else { 5 }
    }

    /// Picks the floodlights with a shadow map for this frame (improved look, lamps on); marks the maps for
    /// redrawing when the choice changed.
    fn update_spots(&mut self, camera: &Camera) {
        let on = self.improved & crate::improved::IMPROVED_SPOT_SHADOWS != 0
            && self.quality.improved.spot_shadows > 0
            && self.shadows_on
            && self.mood.as_ref().is_some_and(|m| m.is_night);
        if !on {
            self.spots.clear();
            return;
        }
        let picked = crate::improved::pick_spots(&self.block_lights, camera.position, true);
        if picked.iter().map(|p| p.0).ne(self.spots.iter().map(|p| p.0)) {
            self.spots = picked.into_iter().map(|(k, vp, _)| (k, vp)).collect();
            self.spot_redraw = !self.spots.is_empty();
            while self.spot_globals.len() < self.spots.len() {
                let b = empty_buffer(
                    &self.device,
                    "tmf-render-globals-spot",
                    std::mem::size_of::<Globals>() as u64,
                    wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                );
                self.spot_globals.push(b);
                self.rebuild_bind0();
            }
        }
    }

    /// The block lamps that throw a shadow of the player's car (`blocklight::car_shadow_lamps`). The sun comes first
    /// and takes one of the mood's places. Their maps share the layer of the far cascade: the moods of the
    /// environments with such lamps give other cars no shadow (`ShadowCountCarOpponent` 0).
    fn update_car_lamps(&mut self, focus: Option<Vec3>, wire: bool) {
        self.car_lamps.clear();
        let (Some(at), Some(mood)) = (focus, self.mood.as_ref()) else { return };
        if !self.shadows_on || wire || self.debug_features & 256 != 0 {
            return;
        }
        let count = (mood.shadow_count_car.value as usize).min(CAR_LAMPS).saturating_sub(usize::from(self.light_casts()));
        let centre = at + Vec3::Y * CAR_LAMP_CENTRE;
        let picked = crate::blocklight::car_shadow_lamps(&self.block_lights, centre, self.lights_on(), count, mood.shadow_car_intensity.value);
        for (k, dark) in picked {
            let pos = self.block_lights[k].pos;
            if let Some(view_proj) = car_lamp_view_proj(pos, centre) {
                self.car_lamps.push(CasterLamp { view_proj, pos, dark });
            }
        }
        while self.lamp_globals.len() < self.car_lamps.len() {
            let b = empty_buffer(
                &self.device,
                "tmf-render-globals-car-lamp",
                std::mem::size_of::<Globals>() as u64,
                wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            );
            self.lamp_globals.push(b);
            self.rebuild_bind0();
        }
    }

    /// The player's car seen from its lamps, one quarter of layer 1 each.
    fn encode_car_lamps(&self, encoder: &mut wgpu::CommandEncoder, st: &mut FrameStats) {
        let mut pass = self.shadow_pass(encoder, 1);
        let half = (self.shadow.size / 2) as f32;
        for (k, bind) in self.lamp_binds.iter().enumerate().take(self.car_lamps.len()) {
            pass.set_viewport((k & 1) as f32 * half, (k >> 1) as f32 * half, half, half, 0.0, 1.0);
            self.draw_car_casters(&mut pass, bind, CAR_LAMP_RADIUS, false, st);
        }
    }

    /// The spots' shadow maps from the static scene (cut-outs alpha tested), into layers 3...
    fn encode_spot_shadows(&self, encoder: &mut wgpu::CommandEncoder, st: &mut FrameStats) {
        for (k, &(_, vp)) in self.spots.iter().enumerate() {
            let (Some(view), Some(bind)) = (self.shadow.layers.get(3 + k), self.spot_binds.get(k)) else { continue };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("tmf-render-shadow-spot"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            let [opaque, cut] = self.static_shadow_lists(vp);
            self.encode_list_in(&mut pass, bind, MaterialClass::Opaque, &opaque, st, Some(&self.pipes.shadow));
            self.encode_list_in(&mut pass, bind, MaterialClass::AlphaTest, &cut, st, Some(&self.pipes.shadow_cut));
        }
    }

    /// Strengths of the improved look's effects (`RenderQuality::improved`) as scene globals.
    fn improved_globals(&self) -> ([[f32; 4]; 2], [[[f32; 4]; 4]; crate::improved::SPOT_MAPS], [[f32; 4]; 2 * crate::improved::SPOT_MAPS]) {
        let mut strength = self.quality.improved;
        if self.tmvs_chain().is_some_and(|t| crate::tmvs::regs::own_sky(&t)) {
            strength.night_sky = 0;
        }
        let night = self.env.light_is_moon || self.mood.as_ref().is_some_and(|m| m.is_night);
        let mut imp = crate::improved::scene_params(self.improved, &strength, self.spots.len(), self.lights_on(), night);
        imp[1][1] = 2.0 * STATIC_SHADOW_EYE - 1.0;
        let mut vps = [[[0.0; 4]; 4]; crate::improved::SPOT_MAPS];
        let mut sp = [[0.0; 4]; 2 * crate::improved::SPOT_MAPS];
        for (k, &(l, vp)) in self.spots.iter().enumerate() {
            let light = &self.block_lights[l];
            vps[k] = vp.to_cols_array_2d();
            sp[2 * k] = light.pos.extend(light.radius.min(crate::improved::SPOT_RANGE)).to_array();
            sp[2 * k + 1] = light.dir.normalize_or_zero().extend(light.cos_outer).to_array();
        }
        (imp, vps, sp)
    }

    fn improved_frame(&self, camera: &Camera) -> crate::improved::Frame {
        let proj = REVERSE_Z * camera.proj;
        let d = self.env.sun_dir.normalize_or_zero();
        let clip = camera.proj * camera.view * (camera.position + d * 1000.0).extend(1.0);
        let (sun_uv, sun_weight) = if clip.w > 1e-4 {
            let ndc = clip.truncate().truncate() / clip.w;
            let off = ndc.x.abs().max(ndc.y.abs());
            ([ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5], (1.0 - (off - 0.8) / 0.8).clamp(0.0, 1.0))
        } else {
            ([0.5, 0.5], 0.0)
        };
        crate::improved::Frame {
            sun_uv,
            sun_weight,
            sun_color: self.env.sun_color,
            sun_dir: d,
            night: self.env.light_is_moon || self.mood.as_ref().is_some_and(|m| m.is_night),
            sunset: self.mood.as_ref().is_some_and(|m| m.mood == tmf_mood::Mood::Sunset),
            view_proj: proj * camera.view,
            proj,
            cam: camera.position,
            grass: self.blades,
            effects: self.improved,
            strength: self.quality.improved,
            pack: self.packs.as_ref().and_then(crate::pack::Packs::host_params),
            hdr_out: self.packs.as_ref().is_some_and(|p| p.mode() == crate::pack::Mode::Hdr),
            beams: if self.improved & crate::improved::IMPROVED_BEAMS != 0 {
                let night = self.mood.as_ref().is_some_and(|m| m.is_night);
                crate::improved::beams(&self.beam_lamps, camera.position, if night { 1.0 } else if self.lights_on() { 0.8 } else { 0.15 })
            } else {
                Vec::new()
            },
        }
    }

    fn packs_need_depth(&self) -> bool {
        self.packs.as_ref().is_some_and(crate::pack::Packs::needs_depth)
    }

    /// The depth target is read by a screen pass (improved look or a shader pack).
    fn sampled_depth(&self) -> bool {
        crate::improved::needs_depth(self.improved) || self.packs_need_depth() || self.photo.is_some()
    }

    /// Shader packs (docs/PLUGIN-API.md 8), in any order (the renderer sorts by `order`, then id); empty = none, and the
    /// frame is drawn exactly as without this function. Returns the packs whose shaders or pipelines failed: they are
    /// left out (the plugin host switches them off with a message).
    pub fn set_shader_packs(&mut self, list: Vec<crate::pack::ActivePack>) -> Vec<(String, String)> {
        self.drop_request(true, false);
        let list = if crate::MODS { list } else { Vec::new() };
        let before = self.sampled_depth();
        self.pack_list = list.clone();
        let mut failed = Vec::new();
        if !crate::MODS || list.is_empty() {
            if let Some(p) = &mut self.packs {
                p.set(&self.device, &self.queue, Vec::new());
            }
        } else {
            let p = self.packs.get_or_insert_with(|| crate::pack::Packs::new(&self.device, &self.queue, self.format, self.caps.samples));
            failed = p.set(&self.device, &self.queue, list);
            self.pack_list.retain(|a| !failed.iter().any(|(id, _)| *id == a.pack.id));
        }
        if self.sampled_depth() != before {
            (self.depth_view, self.msaa_view) =
                make_targets(&self.device, self.format, self.size, self.caps.samples, self.sampled_depth());
        }
        failed
    }

    /// A pack draws its own light, sky and grade (hdr slot), or will with the look being prepared.
    pub fn hdr_pack(&self) -> bool {
        if let Some(list) = self.requested_packs() {
            return list.iter().any(|p| p.pack.has_slot(tmf_shaderpack::Slot::Hdr) && !p.pack.host_params(&p.state).tmvs.off());
        }
        self.packs.as_ref().is_some_and(|p| p.mode() == crate::pack::Mode::Hdr)
    }

    /// The mood for the shader packs' looks: 0 Sunrise, 1 Day, 2 Sunset, 3 Night.
    pub fn shader_mood(&self) -> u32 {
        match self.mood.as_ref() {
            Some(m) if m.is_night => 3,
            Some(m) if m.mood == tmf_mood::Mood::Sunrise => 0,
            Some(m) if m.mood == tmf_mood::Mood::Sunset => 2,
            Some(m) if m.mood == tmf_mood::Mood::Night => 3,
            // The map's own time of day, also while GameNight lights it at midnight (plugin.cpp:8092).
            Some(_) => 1,
            _ if self.env.light_is_moon => 3,
            _ => 1,
        }
    }

    /// Packs that failed while drawing (switched off), since the last call.
    pub fn take_shader_pack_failures(&mut self) -> Vec<(String, String)> {
        std::mem::take(&mut self.pack_failures)
    }

    /// TMVS's water splash test for checking the splash without a car in the water: 0 off, 1 splash, 2 with the
    /// wake, 3 drips (TMVS `WaterSplashTest`, a developer setting).
    pub fn set_water_splash_test(&mut self, mode: u8) {
        self.splash_test = mode.min(3);
    }

    /// TMVS photo mode: `in.photo` of the chain, no ViewDistance, the wider maps; the packs read `frame.mode.w` 1.
    pub fn set_photo(&mut self, view: Option<PhotoView>) {
        let before = self.sampled_depth();
        self.photo = view.filter(|_| crate::MODS);
        if view.is_none() {
            self.focus = None;
            self.photo_dof = None;
        }
        if self.sampled_depth() != before {
            (self.depth_view, self.msaa_view) =
                make_targets(&self.device, self.format, self.size, self.caps.samples, self.sampled_depth());
        }
    }

    /// Photo mode hides the cars: the flares of the car's lamps go with them.
    pub fn set_car_lamps_hidden(&mut self, hidden: bool) {
        self.car_lamps_hidden = hidden;
    }

    /// The measured focus distance in metres (photo mode, from the second or third frame on).
    pub fn photo_focus(&self) -> Option<f32> {
        self.focus.as_ref().and_then(crate::focus::FocusProbe::value)
    }

    /// `frame.mode.x` of the shader-pack prelude: 0 race, 1 replay, 2 replay editor, 3 video export, 4 menu.
    pub fn set_shader_frame_mode(&mut self, mode: u32) {
        self.pack_mode_value = mode as f32;
    }

    /// The prelude's `struct Frame` (spec 8.3): no matrices, no camera position.
    /// Camera and light for the TMVS chain (only built while a pack drives `tmvs.*`).
    /// TMVS's TAA jitter (plugin.cpp:6483-6521): a Halton (2, 3) offset of up to half a pixel in NDC, one of 8 per
    /// frame, while the TMVS TAA and TAAJitter are on and TAA ran in the last frame; none in a supersampled export.
    fn taa_jitter(&mut self) -> Option<[f32; 2]> {
        fn halton(index: u32, base: u32) -> f32 {
            let (mut f, mut r, mut i) = (1.0f32, 0.0f32, index);
            while i > 0 {
                f /= base as f32;
                r += f * (i % base) as f32;
                i /= base;
            }
            r
        }
        let on = self.export_samples <= 1
            && self.packs.as_ref().is_some_and(|p| {
                p.mode() == crate::pack::Mode::Hdr
                    && p.tmvs_taa_ran()
                    && p.host_params().is_some_and(|h| h.tmvs.get("TAA") > 0.5 && h.tmvs.get("TAAJitter") > 0.5)
            });
        if !on {
            self.taa_jitter_uv = [0.0; 2];
            return None;
        }
        self.taa_jitter_index = self.taa_jitter_index % 8 + 1;
        let (w, h) = (self.size.0.max(1) as f32, self.size.1.max(1) as f32);
        let jx = (halton(self.taa_jitter_index, 2) - 0.5) * 2.0 / w;
        let jy = (halton(self.taa_jitter_index, 3) - 0.5) * 2.0 / h;
        self.taa_jitter_uv = [jx * 0.5, -jy * 0.5];
        Some([jx, jy])
    }

    fn tmvs_frame(&self, camera: &Camera) -> crate::tmvs::FrameIn {
        let f = self.improved_frame(camera);
        let t = self.time.unwrap_or_else(|| self.clock.elapsed().as_secs_f64());
        let cap = self.tmvs_capture.as_deref();
        crate::tmvs::FrameIn {
            view: camera.view,
            proj: f.proj,
            cam: camera.position,
            size: self.size,
            painted_sky: self.clouds.is_none(),
            time: (t % 100_000.0) as f32,
            sun_dir: match cap {
                Some(c) => c.sun_dir.map(Vec3::from),
                None => Some(f.sun_dir),
            },
            // The light's colour as the game sets it (TMVS reads the D3D light's Diffuse, plugin.cpp:7738), not linearised.
            sun_color: cap.and_then(|c| c.sun_color).unwrap_or(f.sun_color),
            moon_replaced: self.night.applied().moon != crate::tmvs::night::Moon::Game,
            // engine.cpp:5165-5182: Stadium's water blocks at 8 m (kind 2), else the water plane the scene draws
            // (kind 1) or none (0: the chain measures the sea on the water material). A capture: the previewer's
            // default (pipeline.h:70, no engine).
            water: match cap {
                Some(_) => [0.0, 0.0, -1.0],
                None if self.mood.as_ref().is_some_and(|m| m.environment.eq_ignore_ascii_case("Stadium")) => [8.0, self.water_level.unwrap_or(8.0), 2.0],
                None => match self.water_level {
                    Some(y) => [-1e30, y, 1.0],
                    None => [-1e30, -1e30, 0.0],
                },
            },
            photo: self.photo.is_some(),
            freeze: self.photo.is_some_and(|v| v.freeze),
            focus_point: self.photo.and_then(|v| v.focus),
            car: self.headlight_pose.zip(self.car_wheels.filter(|_| cap.is_none()).or(cap.map(|_| [0.0; 4]))).map(|(m, wheels)| crate::tmvs::CarPose {
                position: m.w_axis.truncate(),
                forward: m.z_axis.truncate().normalize_or_zero(),
                right: m.x_axis.truncate().normalize_or_zero(),
                up: m.y_axis.truncate().normalize_or_zero(),
                wheels,
            }),
            jitter: self.taa_jitter_uv,
            cinematic: self.exporting || (1.0..=3.0).contains(&self.pack_mode_value),
            splash_test: self.splash_test,
            supersampled: self.export_samples > 1,
            engine: false,
            linear_target: linear_target(self.format),
            materials: false,
            lamps: false,
            trail: crate::tmvs::trail::TrailIn { view: self.view, ..self.trail_in },
        }
    }

    /// TMVS GameHdr (plugin.cpp:2902): the main pass draws into float targets while the chain runs with it. They hold
    /// the frame format's values (the same globals), without the clamp at 1.
    fn game_hdr_wanted(&self) -> bool {
        self.settings.debug_view == DebugView::None
            && self.packs.as_ref().is_some_and(|p| {
                p.mode() == crate::pack::Mode::Hdr && p.host_params().is_some_and(|h| h.tmvs.any() && h.tmvs.get("GameHdr") > 0.5)
            })
    }

    /// The TMVS values while the chain runs; the engine-side switches (tmvs-pre-capture.md) act only then.
    fn tmvs_chain(&self) -> Option<tmf_shaderpack::TmvsValues> {
        if self.settings.debug_view != DebugView::None {
            return None;
        }
        let p = self.packs.as_ref().filter(|p| p.mode() == crate::pack::Mode::Hdr)?;
        p.host_params().map(|h| h.tmvs).filter(tmf_shaderpack::TmvsValues::any)
    }

    /// For the weather sound: the TMVS values while the chain runs and the clock its lightning follows (`tmvs_frame`).
    pub fn tmvs_weather(&self) -> Option<(tmf_shaderpack::TmvsValues, f32)> {
        let t = self.time.unwrap_or_else(|| self.clock.elapsed().as_secs_f64());
        self.tmvs_chain().map(|v| (v, (t % 100_000.0) as f32))
    }

    /// GameNight and EngineMoon: the light of this frame.
    fn update_night(&mut self) {
        let t = self.tmvs_chain();
        let now = self.clock.elapsed().as_secs_f64();
        if let Some(env) = self.night.update(t.as_ref(), now, self.other_side, &self.env) {
            self.env = env;
        }
    }

    /// The game's sun halo goes under a night sky (plugin.cpp:6543); only for packs that know GameSkyClouds, which
    /// TMVS decides next to it, or on a map lit at midnight.
    fn sun_flare_hidden(&self) -> bool {
        self.tmvs_chain().is_some_and(|t| {
            crate::tmvs::regs::sky_replaces_sun(&t) && (t.has("GameSkyClouds") || self.night.applied().midnight)
        })
    }

    /// GameSkyClouds off (plugin.cpp:6544, engine.cpp:1948): the painted horizon isn't drawn under a night sky.
    fn horizon_hidden(&self) -> bool {
        !self.horizon_groups.is_empty()
            && self.tmvs_chain().is_some_and(|t| {
                crate::tmvs::regs::sky_replaces_sun(&t) && t.has("GameSkyClouds") && t.get("GameSkyClouds") <= 0.5
            })
    }

    /// A look with a sky or volumetric clouds of its own shows those only. Deviation from TMVS 2.3.0, where the game's
    /// clouds stay in front of them; GameSkyClouds keeps them.
    fn game_clouds_hidden(&self) -> bool {
        self.tmvs_chain().is_some_and(|t| crate::tmvs::regs::own_clouds(&t))
    }

    /// `Globals::tmvs`. RoadSheenFix: plugin.cpp:5048-5093 (shader.wgsl `road_sheen`). WaterCalm (plugin.cpp:4044-4085,
    /// WaterLook not 0): the water normal map's lod bias plus calm x 4, its finest level that many whole levels (at most
    /// its last; our height map has 10), its ripples drawn towards their mean by mirrorms.h:56 `calmRippleShare`.
    fn tmvs_engine_globals(&self) -> [f32; 4] {
        let Some(t) = self.tmvs_chain() else { return [0.0, 0.0, 0.0, 1.0] };
        let sheen = if t.get("RoadSheenFix") > 0.5 { 1.0 } else { 0.0 };
        let calm = t.get("WaterCalm").min(1.0);
        if t.get("WaterLook") as i32 == 0 || calm <= 0.0 {
            return [sheen, 0.0, 0.0, 1.0];
        }
        let share = (1.0 - 0.6 * calm) * if t.get("SharpWaterMirror") > 0.5 { 0.5 } else { 1.0 };
        [sheen, calm * 4.0, (calm * 4.0).floor().min(9.0), share]
    }

    /// TMVS GhostTint (plugin.cpp:3519-3524): GhostColor and alpha 0.25 + 0.5 x GhostVisibility; `None` = off.
    fn ghost_tint(&self) -> Option<[f32; 4]> {
        let t = self.tmvs_chain().filter(|t| t.get("GhostTint") > 0.5)?;
        let c = t.color("GhostColor");
        Some([c[0], c[1], c[2], 0.25 + 0.5 * t.get("GhostVisibility")])
    }

    /// TMVS ViewDistance (settings.h:85-87; plugin.cpp:6553-6557; engine.cpp:1466-1495): steps 1..4 stop the main
    /// camera at 1500 / 1000 / 700 / 500 m (its ZClip far, or its own far when that is nearer); not in the video export.
    /// Deviation: as the projection's far plane, so the frustum culling drops the groups beyond it as well.
    fn view_distance(&self) -> Option<f32> {
        const METRES: [f32; 5] = [0.0, 1500.0, 1000.0, 700.0, 500.0];
        if self.exporting || self.photo.is_some() {
            return None;
        }
        let step = self.tmvs_chain().map_or(0, |t| t.get("ViewDistance") as usize);
        METRES.get(step).copied().filter(|m| *m > 0.0)
    }

    fn albedo_anisotropy(&self) -> u16 {
        if self.settings.anisotropy >= 2 { self.settings.anisotropy } else { self.tex_filtering.max(1) }
    }

    /// TMVS TextureFiltering (plugin.cpp:3685-3750): N (2..16) x anisotropic filtering for every mipped texture the
    /// draws read that is not filtered anisotropic already (our albedo maps keep the graphics setting when it is on).
    /// Deviation: also in the water mirror's pass, which shares the samplers (TMVS: the main camera only).
    fn update_texture_filtering(&mut self) {
        let n = self.tmvs_chain().map_or(0, |t| t.get("TextureFiltering") as u16);
        let n = if n >= 2 { n } else { 0 };
        if n == self.tex_filtering {
            return;
        }
        self.tex_filtering = n;
        self.sampler = make_sampler(&self.device, self.albedo_anisotropy());
        self.lin_sampler = make_sampler(&self.device, n.max(1));
        self.lm_sampler = make_lm_sampler(&self.device, n.max(1));
        self.rebuild_bind0();
    }

    /// TMVS GameMaterials (settings.h:27, pipeline.cpp:1288): the material mask while the chain runs.
    fn tag_wanted(&self) -> bool {
        self.settings.debug_view == DebugView::None
            && self.packs.as_ref().is_some_and(|p| {
                p.mode() == crate::pack::Mode::Hdr && p.host_params().is_some_and(|h| h.tmvs.any() && h.tmvs.get("GameMaterials") > 0.5)
            })
    }

    fn pack_frame(&mut self, camera: &Camera, improved_on: bool) -> crate::pack::FrameValues {
        let f = self.improved_frame(camera);
        let t = self.time.unwrap_or_else(|| self.clock.elapsed().as_secs_f64());
        let hdr = f.hdr_out || self.packs.as_ref().is_some_and(|p| p.mode() == crate::pack::Mode::Hdr);
        let time = self.packs.as_mut().map_or([0.0; 4], |p| p.clock(t));
        let lin = |c: f32| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
        let (w, h) = self.size;
        let (a, b) = (f.proj.w_axis.z, f.proj.z_axis.z);
        let sv = camera.view.transform_vector3(f.sun_dir);
        let up = {
            let y = f.sun_dir.y;
            let x = ((y + 0.02) / 0.07).clamp(0.0, 1.0);
            x * x * (3.0 - 2.0 * x)
        };
        let mood = match self.mood.as_ref().map(|m| m.mood) {
            _ if f.night => 3.0,
            Some(tmf_mood::Mood::Sunrise) => 0.0,
            Some(tmf_mood::Mood::Sunset) => 2.0,
            _ => 1.0,
        };
        // A TMVS capture as input brings its own light colour, as in `tmvs_frame`.
        let sc = self.tmvs_capture.as_deref().and_then(|c| c.sun_color).unwrap_or(f.sun_color).map(lin);
        let fc = self.env.fog_color.map(lin);
        [
            [w as f32, h as f32, 1.0 / w.max(1) as f32, 1.0 / h.max(1) as f32],
            time,
            [a / (1.0 + b), if b.abs() > 1e-9 { a / b } else { 0.0 }, a, b],
            [1.0 / f.proj.x_axis.x, 1.0 / f.proj.y_axis.y, f.proj.y_axis.y / f.proj.x_axis.x, 0.0],
            [f.sun_uv[0], f.sun_uv[1], f.sun_weight, up],
            [sc[0], sc[1], sc[2], f32::from(u8::from(self.env.light_is_moon))],
            [sv.x, sv.y, -sv.z, 0.0],
            [fc[0], fc[1], fc[2], if self.env.fog_end > 0.0 { 1.0 / self.env.fog_end } else { 0.0 }],
            [mood, f32::from(u8::from(f.night)), f32::from(u8::from(f.sunset)), f32::from(u8::from(improved_on))],
            [1.0, 0.8, 1.0, f32::from(u8::from(hdr))],
            [
                if self.exporting { 3.0 } else { self.pack_mode_value },
                self.caps.samples as f32,
                self.export_samples as f32,
                f32::from(u8::from(self.photo.is_some() || self.exporting)),
            ],
        ]
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        let size = (width.max(1), height.max(1));
        if size != self.fsr.full {
            self.fsr.full = size;
            self.set_scene_size(self.scene_size());
            self.update_reflection();
        }
    }

    fn set_scene_size(&mut self, size: (u32, u32)) {
        if size != self.size {
            self.size = size;
            crate::activity::target();
            (self.depth_view, self.msaa_view) =
                make_targets(&self.device, self.format, size, self.caps.samples, self.sampled_depth());
        }
    }

    /// The target's size, as given to [`Self::resize`].
    pub fn size(&self) -> (u32, u32) {
        self.fsr.full
    }

    /// Restricts the 3D scene to a rectangle of the target (`None`: the whole target). Outside it
    /// the target is black. The camera's aspect must be the rectangle's ([`Viewport::aspect`]).
    pub fn set_viewport(&mut self, viewport: Option<Viewport>) {
        self.viewport = viewport;
    }

    /// Pixels the 3D scene is high.
    pub(crate) fn view_height(&self) -> f32 {
        self.viewport.map_or(self.size.1 as f32, |v| v.clamped(self.size).height as f32)
    }

    pub(crate) fn sun_dir(&self) -> Vec3 {
        self.env.sun_dir
    }

    /// A TMVS capture as the TMVS chain's input instead of this renderer's frame (render-bench `--tmvs-capture`): its
    /// float image, added light, depth, materials, sun and light colour. The frame size must be the capture's.
    pub fn set_tmvs_capture(&mut self, capture: Option<std::sync::Arc<crate::TmvsCapture>>) {
        self.tmvs_capture = capture;
    }

    /// Shadow roles of the `dynamic` entries for the following renders; see [`ShadowRoles`].
    pub fn set_shadow_roles(&mut self, roles: Option<ShadowRoles>) {
        self.shadow_roles = roles;
    }

    /// Entries of the `dynamic` slice of the following renders that form the player's own best-run ghost.
    /// The original (analysis of the original executable)
    /// gives every part of that car one replacement shader: no texture, white material lit by the mood's ambient and
    /// sun, the tint's alpha, alpha blended without depth writes, one-sided, fogged. Other entries are unaffected.
    pub fn set_ghost_glass(&mut self, parts: std::ops::Range<usize>) {
        self.ghost_glass = parts;
    }

    /// Entries of the `dynamic` slice of the following renders that belong to ghost cars, the own best run's and the
    /// opponents'. Only TMVS's GhostTint reads them.
    pub fn set_ghost_cars(&mut self, parts: std::ops::Range<usize>) {
        self.ghost_cars = parts;
    }

    /// Entries of the `dynamic` slice of the following renders of which only the part in front of a plane (normal,
    /// `-normal . point`) is drawn: vertices behind it are moved onto it, in the shadow maps too.
    pub fn set_cuts(&mut self, cuts: Vec<(std::ops::Range<usize>, Vec4)>) {
        self.cuts = cuts;
    }

    pub fn viewport(&self) -> Option<Viewport> {
        self.viewport
    }

    /// Aspect of the scene: the viewport's, or the whole target's.
    pub fn scene_aspect(&self) -> f32 {
        let full = self.fsr.full;
        self.viewport.map_or(full.0 as f32 / full.1.max(1) as f32, |v| v.clamped(full).aspect())
    }

    /// Profiling: bits switch shader features off for A/B timing (render-bench `--ab`):
    /// 1 normal maps, 2 grass model, 4 car paint, 8 block specular, 16 the fitted view-angle
    /// factor of the soft reflection, 32 the world in the water reflection, 64 the water reflection and
    /// refraction, 128 the world in the water refraction, 256 the sun shadow map, 512 the sun flare quad
    /// (back to the glow of the sky shader), 1024 show the backdrop blur texture instead of the scene, 2048 no clouds, 4096 clouds and sun after the blended
    /// classes (the order before render12, for A/B), 8192 the static sun cascade, 16384 the sun occlusion query, 262144 the blended sprites,
    /// 524288 the block lights of the vertex prelight, 1048576 the refraction scissor (whole target again), 2097152 the
    /// discard-free pipelines of the water passes, 4194304 the per-instance block light masks (every slot again),
    /// 8388608 the lightmap G as sun limit inside the static cascade too (the rule before light2), 33554432 the material's
    /// own Fresnel table on block shaders (read at scene load; the rule before light3), 67108864 the depth pre-pass,
    /// 134217728 the water refraction pass even where no water reads it, 536870912 the fine static cascade,
    /// 2147483648 the fitted size of the fine cascade over a lightmap, the original's alpha test of its cut-out casters and the roof's night
    /// shader (the latter read at scene load).
    #[doc(hidden)]
    pub fn set_debug_features(&mut self, bits: u32) {
        self.debug_features = bits;
        self.light_masks_stale = true;
        self.views.clear();
    }

    /// Switches the backdrop blur of dialogs over the race: after the scene and before the UI, a
    /// 512 x 512 blurred copy of the finished scene is made (`BackgroundRenderBlur`; see
    /// [`Self::backdrop_blur_view`]). The scene itself stays sharp. Costs nothing while off. A positive
    /// `f32` also switches it on (older callers).
    pub fn set_backdrop_blur(&mut self, on: impl BackdropSwitch) {
        self.bloom.set_backdrop(on.is_on());
    }

    /// The blurred scene while the backdrop blur is on (valid after the next `render`): 512 x 512,
    /// `Rgba16Float`, in the colour space of the render target, read with the screen position as UV
    /// (origin top left) at the window's place.
    pub fn backdrop_blur_view(&self) -> Option<&wgpu::TextureView> {
        self.bloom.overlay_view()
    }

    /// [`Self::backdrop_blur_view`] of a split-screen frame, from its finished `views` with their rectangles `[x, y, w, h]`
    /// in fractions of the frame; leave [`Self::set_backdrop_blur`] off meanwhile.
    pub fn blur_split_backdrop(&self, encoder: &mut wgpu::CommandEncoder, views: &[(&wgpu::TextureView, [f32; 4])]) {
        self.bloom.encode_views(&self.device, &self.queue, encoder, views);
    }

    pub fn split_backdrop_view(&self) -> &wgpu::TextureView {
        self.bloom.views_backdrop()
    }

    /// MediaTracker effects of the next frames (clip time `t` evaluated by `tmf_media::evaluate`): fade over the
    /// image, `FxColors` colour correction, bloom strength and image/triangle overlays. `None` (or a default
    /// `MediaFx`) is the plain frame. Text overlays and the camera (`Camera::shaken`) stay with the host.
    pub fn set_media_fx(&mut self, fx: Option<crate::media::MediaFx>) {
        self.media = fx.unwrap_or_default();
    }

    /// [`Self::set_media_fx`] from an evaluated clip frame. Call once per rendered frame with the frame of the
    /// current clip time, `None` when no clip runs.
    pub fn set_media_frame(&mut self, frame: Option<&tmf_media::Frame<'_>>) {
        self.set_media_fx(frame.map(crate::media::MediaFx::from_frame));
    }

    pub fn media_fx(&self) -> &crate::media::MediaFx {
        &self.media
    }

    /// Real-time sun shadows of the dynamic objects (car) on everything opaque; on by default.
    pub fn set_shadows(&mut self, on: bool) {
        self.shadows_on = on;
    }

    pub fn shadows(&self) -> bool {
        self.shadows_on
    }

    pub fn set_quality(&mut self, q: RenderQuality) {
        let pc2 = self.sea_pc2();
        self.quality = q;
        if self.sea_pc2() != pc2 {
            self.upload_materials();
        }
        self.shadows_on = q.shadows != QualityLevel::Off;
        let size = shadow_size(q.shadows);
        if size != self.shadow.size {
            self.shadow = ShadowMap::new(&self.device, size, self.shadow_layers());
            self.static_shadow_key = None;
            self.views.clear();
            self.rebuild_bind0();
        }
    }

    pub fn quality(&self) -> RenderQuality {
        self.quality
    }

    /// Target format the pipelines were built for.
    pub fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    fn rebuild_bind0(&mut self) {
        self.make_bind0s();
        self.bind0_gen += 1;
    }

    fn drop_bundles(&mut self) {
        self.bundles = None;
        self.bundles_gen += 1;
    }

    fn make_bind0s(&mut self) {
        self.bind0 = make_bind0(
            &self.device,
            &self.bgl0,
            (&self.globals_buf, &self.material_buf),
            [&self.sampler, &self.lm_sampler, &self.lin_sampler],
            [
                &self.lm_view,
                self.reflection.as_ref().map_or(&self.white_view, |r| &r.view),
                self.reflection.as_ref().map_or(&self.white_view, |r| &r.refr),
            ],
            &self.env_views,
            (&self.shadow.view, &self.shadow.sampler),
        );
        if let Some(r) = &mut self.reflection {
            r.bind = make_bind0(
                &self.device,
                &self.bgl0,
                (&self.globals_buf, &self.material_buf),
                [&self.sampler, &self.lm_sampler, &self.lin_sampler],
                [&self.lm_view, &self.white_view, &self.white_view],
                &self.env_views,
                (&self.shadow.view, &self.shadow.sampler),
            );
        }
        for (k, globals) in [&self.globals_buf, &self.globals_far_buf, &self.globals_static_buf, &self.globals_fine_buf, &self.globals_wide_buf].into_iter().enumerate() {
            self.shadow.pass_bind[k] = Some(make_bind0(
                &self.device,
                &self.bgl0,
                (globals, &self.material_buf),
                [&self.sampler, &self.lm_sampler, &self.lin_sampler],
                [&self.lm_view, &self.white_view, &self.white_view],
                &self.env_views,
                (&self.shadow.dummy, &self.shadow.sampler),
            ));
        }
        self.make_caster_binds();
        let bind = |globals: &wgpu::Buffer| {
            make_bind0(
                &self.device,
                &self.bgl0,
                (globals, &self.material_buf),
                [&self.sampler, &self.lm_sampler, &self.lin_sampler],
                [&self.lm_view, &self.white_view, &self.white_view],
                &self.env_views,
                (&self.shadow.dummy, &self.shadow.sampler),
            )
        };
        let spots = self.spot_globals.iter().map(bind).collect();
        let lamps = self.lamp_globals.iter().map(bind).collect();
        self.spot_binds = spots;
        self.lamp_binds = lamps;
        self.bundles = None;
    }

    /// Creates or drops the water reflection target to match the scene and the size.
    fn update_reflection(&mut self) {
        // TMVS SharpWaterMirror (plugin.cpp:4269-4280 waterMirrorSide): the game's 512 mirror and pool floor at up to
        // 4x, a power of two, at most the screen's shorter side. Deviation: ours are screen-aligned at half size, so
        // the same factor, at most the screen's size.
        let sharp = self.tmvs_chain().is_some_and(|t| t.get("SharpWaterMirror") > 0.5);
        let mut side = 512;
        let full = self.fsr.full;
        while sharp && side * 2 <= full.0.min(full.1).min(4 * 512) {
            side *= 2;
        }
        let scale = |v: u32| (v / 2 * (side / 512)).clamp(1, v.max(1));
        let want = self.water_level.map(|_| (scale(full.0), scale(full.1)));
        if want == self.reflection.as_ref().map(|r| r.size) {
            return;
        }
        crate::activity::target();
        if want.is_some() && !self.mirror_mips.as_ref().is_some_and(|m| m.fits(self.format)) {
            self.mirror_mips = Some(mirror::MirrorMips::new(&self.device, self.format));
        }
        self.reflection = want.map(|(w, h)| {
            let color = |label, levels| {
                self.device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some(label),
                        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                        mip_level_count: levels,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: self.format,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                            | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                        texture_binding_view_dimension: None,
                    })
            };
            let depth = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("tmf-render-water-reflection-depth"),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let image = color("tmf-render-water-reflection", mirror::levels((w, h)));
            let levels = mirror::level_views(&image);
            Reflection {
                view: image.create_view(&Default::default()),
                halve: self.mirror_mips.as_ref().map(|m| m.binds(&self.device, &levels)).unwrap_or_default(),
                levels,
                refr: color("tmf-render-water-refraction", 1).create_view(&Default::default()),
                depth: depth.create_view(&wgpu::TextureViewDescriptor::default()),
                size: (w, h),
                game_level: mirror::game_level((w, h), side),
                bind: self.bind0.clone(),
            }
        });
        self.rebuild_bind0();
    }

    /// Uploads a particle texture (any [`TextureImage`] format; RGBA8 without mips gets mips).
    pub fn add_particle_texture(&mut self, image: TextureImage) -> Result<ParticleTextureId, String> {
        let p = prepare_for_gpu(image, self.caps.bc, TextureQuality::Full)?;
        let tex = upload_texture(&self.device, &self.queue, &p, "tmf-render-particle-tex");
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        Ok(self.particles.add_view(&self.device, &view))
    }

    /// Loads a particle texture by game path through the current scene's texture source
    /// (e.g. a `.dds` under `GameData`), synchronously.
    pub fn load_particle_texture(&mut self, path: &str) -> Result<ParticleTextureId, String> {
        let source = self.source.clone().ok_or("no texture source (no scene loaded)")?;
        let img = source.load(path).map_err(|e| e.to_string())?;
        self.add_particle_texture(img)
    }

    /// The particles of the following frames, replacing the previous ones (see [`crate::particles`]).
    pub fn set_particles(&mut self, batches: &[ParticleBatch<'_>]) {
        self.particles.set(&self.device, &self.queue, batches);
    }

    /// The flat ribbons (skid marks, trails) of the following frames, replacing the previous ones;
    /// drawn before the particles (see [`crate::particles`]).
    pub fn set_ribbons(&mut self, batches: &[RibbonBatch<'_>]) {
        self.particles.set_ribbons(&self.device, &self.queue, batches);
    }

    /// Fixes the animation time (seconds) of the water and the flags, e.g. to the video timeline;
    /// `None` returns to wall-clock time.
    pub fn set_time(&mut self, seconds: Option<f64>) {
        self.time = seconds;
        self.time_rendered = false;
    }

    /// With a time from [`Self::set_time`], every frame after the first renders `step` seconds later, like a
    /// video's clock (time-weighted histories need a frame delta); `None` keeps the time fixed.
    pub fn set_time_step(&mut self, step: Option<f64>) {
        self.time_step = step;
    }

    /// The flares with an occlusion query and a fade of their own: block lights, then the car's lamps.
    fn flare_count(&self) -> usize {
        self.block_flares.len() + self.lamps.as_ref().map_or(0, |l| l.lamps.len())
    }

    /// Frames [`Self::capture`] renders.
    pub fn capture_frames(&self) -> usize {
        if self.sun.is_some() || self.flare_count() > 0 { 2 } else { 1 }
    }

    /// Block skins of the next scene ([`tmf_bink::map::map_skins`] on that scene); consumed by the next
    /// `load_scene*`. A skin replaces the `Advert` image of the materials of its instances: pictures at once,
    /// videos once decoded (never if a video cannot be decoded; the still image stays).
    pub fn set_block_skins(&mut self, skins: Option<Arc<tmf_bink::MapSkins>>) {
        self.pending_skins = skins;
    }

    /// Which lens of the start lights glows; takes effect with the next frame.
    pub fn set_start_lights(&mut self, lights: StartLights) {
        self.start_lights = lights;
    }

    /// The improved look draws the clouds: where the original has cloud sprites (elsewhere they are painted on the
    /// panorama), not at night.
    fn improved_clouds(&self) -> bool {
        self.improved & crate::improved::IMPROVED_CLOUDS != 0
            && self.quality.improved.clouds > 0
            && self.clouds.is_some()
            && !self.env.light_is_moon
            && self.debug_features & 2048 == 0
            && self.settings.debug_view == DebugView::None
    }

    fn update_clouds(&mut self, camera: &Camera) {
        let hidden = self.debug_features & 2048 != 0 || self.game_clouds_hidden();
        let own_sky = self.improved_clouds() || self.improved & crate::improved::IMPROVED_NIGHT_SKY != 0 && self.env.light_is_moon;
        let Some(c) = &mut self.clouds else { return };
        if hidden {
            self.particles.set_clouds(&self.device, &self.queue, &[]);
            c.cache = Default::default();
            return;
        }
        let t = self.time.unwrap_or_else(|| self.clock.elapsed().as_secs_f64()) * 1000.0;
        let rgb = (Vec3::from_array(self.env.clouds_min), Vec3::from_array(self.env.clouds_max));
        let cam = crate::clouds::Camera3 { position: camera.position };
        let rebuilt = c.cache.update(&c.data, &cam, t, self.env.cloud_range, self.env.sun_dir, rgb);
        if rebuilt || std::mem::take(&mut self.clouds_reupload) {
            // The improved skies bring their own clouds.
            let thin = own_sky.then(Vec::new);
            let batch = ParticleBatch {
                texture: c.tex,
                blend: crate::particles::ParticleBlend::Alpha,
                particles: thin.as_deref().unwrap_or(&c.cache.sprites),
            };
            self.particles.set_clouds(&self.device, &self.queue, &[batch]);
        }
        self.cloud_shift = c.cache.shift(&c.data, t);
    }

    /// Lens flare for the directional light: a quad of angular radius
    /// `FlareAngularSize` around the light direction, tinted with the light colour (clamped to 1;
    /// the original's flare colour computation leaves it as is with `FlareIntensPower` 0, which no file sets).
    /// Hidden while the occlusion query on the sun point fails (`crate::sunocc`, the flare occlusion test).
    /// Clouds write no depth, so the cloud sprites' opacity on the sun ray dims it [V: the
    /// original's clouds and the query; the fade in/out over time (3 per second) is left out].
    fn update_sun(&mut self, camera: &Camera) {
        let hidden = self.debug_features & 512 != 0 || self.sun_flare_hidden() || self.nested.is_some_and(|n| n.plain);
        let Some(s) = self.sun.as_ref().filter(|_| !hidden) else {
            self.particles.set_sun(&self.device, &self.queue, &[]);
            self.particles.set_sun_probe(&self.device, &self.queue, &[]);
            return;
        };
        let probe = Particle {
            position: (camera.position + self.env.sun_dir * SUN_DISTANCE).to_array(),
            rotation: 0.0,
            size: [2.0 * SUN_DISTANCE * SUN_PROBE_DEG.to_radians().tan(); 2],
            // black on the additive pipeline leaves the image as it is
            color: [0.0, 0.0, 0.0, 1.0],
            uv_rect: [0.0, 0.0, 1.0, 1.0],
            axis: [0.0; 3],
        };
        let probe_batch = ParticleBatch {
            texture: ParticleTextureId::WHITE,
            blend: crate::particles::ParticleBlend::Additive,
            particles: std::slice::from_ref(&probe),
        };
        self.particles.set_sun_probe(&self.device, &self.queue, &[probe_batch]);
        if self.sun_occ.visible() == Some(false) && self.debug_features & 16384 == 0 {
            self.particles.set_sun(&self.device, &self.queue, &[]);
            return;
        }
        let radius = SUN_DISTANCE * self.env.flare_deg.to_radians().tan();
        let seen = match self.improved_sky.as_ref().filter(|_| self.improved_clouds()) {
            Some(s) => s.sun_through(camera.position, self.env.sun_dir, self.time.unwrap_or_else(|| self.clock.elapsed().as_secs_f64())),
            None => 1.0 - self.clouds.as_ref().filter(|_| !self.game_clouds_hidden()).map_or(0.0, |c| c.cover(camera.position, self.env.sun_dir, self.cloud_shift)),
        };
        let c = self.env.sun_color.map(|v| v.clamp(0.0, 1.0) * seen);
        let p = Particle {
            position: (camera.position + self.env.sun_dir * SUN_DISTANCE).to_array(),
            rotation: 0.0,
            size: [2.0 * radius; 2],
            color: [c[0], c[1], c[2], 1.0],
            uv_rect: [0.0, 0.0, 1.0, 1.0],
            axis: [0.0; 3],
        };
        let batch = ParticleBatch {
            texture: s.tex,
            blend: crate::particles::ParticleBlend::Additive,
            particles: std::slice::from_ref(&p),
        };
        self.particles.set_sun(&self.device, &self.queue, &[batch]);
    }

    /// Lens flares of the car's lamps and of the block lights, after `LensFlaresFindVisible` (00959730) and
    /// `LensFlareAdd` (00959260). Accepted when the eye is inside the flare cone and the centre inside the view frustum
    /// (analysis of the original executable); a block light also only while the eye is within its range (+0x74), cone `to_eye · dir >=
    /// cos(flare angle / 2)` (+0xb4 from `UpdateCosHalfAngles` 00838ca0) [V: which cone angle the car's lamps use].
    /// An accepted, unoccluded flare fades in by 3·dt·I up to I (peak intensity), otherwise it fades out by 3·dt; after
    /// the fade-in the value is scaled by `LensFlareGetIntensityAtZ01` (1 up to 0.8 of the far plane, 0.8,
    /// then linear to 0 at the far plane). Colour = light colour × value, clamped to 1. Occlusion: a query at the point
    /// the original's ray ends (`sunocc`), issued only for accepted flares as in the original.
    fn update_lamps(&mut self, camera: &Camera) {
        // view space looks down -z (right-handed)
        let fwd = -camera.view.row(2).truncate();
        let px = 2.0 / (camera.proj.y_axis.y * self.size.1.max(1) as f32);
        // directx perspective: w.z = n·f/(n−f), z.z = f/(n−f)
        let far = camera.proj.w_axis.z / (camera.proj.z_axis.z + 1.0);
        let clock = self.time.unwrap_or_else(|| self.clock.elapsed().as_secs_f64());
        let dt = self.flare_clock.map_or(0.0, |c| (clock - c).clamp(0.0, 0.25)) as f32;
        self.flare_clock = Some(clock);
        let settle = std::mem::take(&mut self.flare_settle);
        let view_proj = camera.proj * camera.view;
        let mut fades = std::mem::take(&mut self.flare_fade);
        fades.resize(self.flare_count(), 0.0);
        let mut sets: Vec<(ParticleTextureId, Vec<Particle>)> = Vec::new();
        let mut candidates = Vec::new();
        let mut probes = Vec::new();
        let mut add = |id: usize, fade: &mut f32, tex: ParticleTextureId, f: FlareNow| {
            let to = f.pos - camera.position;
            let clip = view_proj * f.pos.extend(1.0);
            let in_frustum = clip.w >= 1e-5 && clip.x.abs() <= clip.w && clip.y.abs() <= clip.w && clip.z >= 0.0 && clip.z <= clip.w;
            let accept = in_frustum && (-to).normalize_or_zero().dot(f.dir) >= f.cos;
            if !accept && *fade == 0.0 {
                return;
            }
            let z = to.dot(fwd);
            let visible = accept && {
                candidates.push(id as u32);
                let at = f.pos - to.normalize_or_zero() * f.bias_z;
                probes.push(Particle {
                    position: at.to_array(),
                    rotation: 0.0,
                    // about three pixels, so that the quad always covers a sample
                    size: [3.0 * px * z.max(0.0); 2],
                    color: [0.0, 0.0, 0.0, 1.0],
                    uv_rect: [0.0, 0.0, 1.0, 1.0],
                    axis: [0.0; 3],
                });
                self.sun_occ.flare_visible(id as u32) == Some(true) || self.debug_features & 16384 != 0
            };
            if visible {
                let x = if far.is_finite() && far > 0.0 { z / far } else { 0.0 };
                let at_z = (1.0 - (x - 0.8) / (1.0 - 0.8)).clamp(0.0, 1.0);
                let up = if settle { f.intensity } else { (*fade + 3.0 * dt * f.intensity).min(f.intensity) };
                *fade = up * at_z;
            } else {
                *fade = if settle { 0.0 } else { (*fade - 3.0 * dt).max(0.0) };
            }
            if *fade <= 0.0 || clip.w < 1e-5 {
                return;
            }
            let k = *fade;
            let p = Particle {
                position: f.pos.to_array(),
                rotation: 0.0,
                size: [2.0 * f.size; 2],
                color: [(f.color[0] * k).clamp(0.0, 1.0), (f.color[1] * k).clamp(0.0, 1.0), (f.color[2] * k).clamp(0.0, 1.0), 1.0],
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                axis: [0.0; 3],
            };
            match sets.iter_mut().find(|(t, _)| *t == tex) {
                Some((_, v)) => v.push(p),
                None => sets.push((tex, vec![p])),
            }
        };
        let (block_fades, car_fades) = fades.split_at_mut(self.block_flares.len());
        // The rear lights carry no NightOnly flag, yet the reference captures of the original show their flares only
        // when the car lights are on (sunset, night: 000, 001, 007-009, 404, 405 and the night starts) and never by
        // day or at sunrise (003, 004, 010, 011, 012, IslandA1 start). Mechanism in the exe not read.
        let lights_on = self.lights_on();
        // The car's lamps first: they get their queries even with many block lights in view.
        if let (Some(layer), Some(pose)) = (self.lamps.as_ref().filter(|_| lights_on && !self.car_lamps_hidden), self.headlight_pose) {
            for (k, l) in layer.lamps.iter().enumerate() {
                let f = FlareNow {
                    pos: pose.transform_point3(Vec3::from_array(l.position)),
                    dir: pose.transform_vector3(Vec3::from_array(l.dir)).normalize_or_zero(),
                    cos: l.cone_deg[1].to_radians().cos(),
                    bias_z: l.bias_z,
                    size: l.size,
                    color: l.color,
                    intensity: 1.0,
                };
                add(self.block_flares.len() + k, &mut car_fades[k], layer.tex, f);
            }
        } else {
            car_fades.fill(0.0);
        }
        // NightOnly block lights flare only at night: at sunset the Stadium masts show none (capture 409),
        // unlike the car lamps.
        let night = self.mood.as_ref().is_none_or(|m| m.is_night);
        for (id, f) in self.block_flares.iter().enumerate() {
            let d2 = (f.pos - camera.position).length_squared();
            let Some(&tex) = self.flare_tex.get(&f.texture) else { continue };
            if (f.night_only && !night) || d2 < 1e-10 || d2 > f.radius * f.radius {
                block_fades[id] = 0.0;
                continue;
            }
            let now = FlareNow {
                pos: f.pos,
                dir: f.dir,
                cos: (f.cone_deg * 0.5).to_radians().cos(),
                bias_z: f.bias_z,
                size: f.size,
                color: f.color,
                intensity: f.intensity,
            };
            add(id, &mut block_fades[id], tex, now);
        }
        self.flare_fade = fades;
        let queued = self.sun_occ.queue_flares(candidates).len();
        probes.truncate(queued);
        self.particles.set_flare_probes(&self.device, &self.queue, &probes);
        let batches: Vec<ParticleBatch<'_>> = sets
            .iter()
            .map(|(tex, parts)| ParticleBatch { texture: *tex, blend: crate::particles::ParticleBlend::Additive, particles: parts })
            .collect();
        self.particles.set_lamps(&self.device, &self.queue, &batches);
    }

    /// Lens flares of the block lights (`blocklight::place_flares`), drawn at night and sunset like the car's lamps.
    pub fn set_block_flares(&mut self, flares: Vec<crate::blocklight::BlockFlare>) {
        self.block_flares = flares;
        self.flare_fade.clear();
        self.sun_occ.reset_flares(self.flare_count());
        self.views.clear();
        self.load_flare_textures();
    }

    /// Several cameras per frame (local split screen): the following renders belong to view `k`. Each view keeps its
    /// own flare occlusion results and flare fades, which lag a frame and would otherwise mix the cameras. Views must
    /// be submitted in separate command buffers: every `render` stages buffer writes on the queue.
    pub fn select_view(&mut self, k: usize) {
        if k == self.view {
            return;
        }
        let len = self.views.len().max(k.max(self.view) + 1);
        self.views.resize_with(len, || None);
        let incoming = self.views[k].take().unwrap_or_else(|| {
            let mut sun_occ = crate::sunocc::SunOcclusion::new(&self.device);
            sun_occ.reset_flares(self.flare_count());
            ViewState { sun_occ, flare_fade: Vec::new(), flare_clock: None, cache: None }
        });
        let cache = self.swap_view_cache(incoming.cache);
        let outgoing = ViewState {
            sun_occ: std::mem::replace(&mut self.sun_occ, incoming.sun_occ),
            flare_fade: std::mem::replace(&mut self.flare_fade, incoming.flare_fade),
            flare_clock: std::mem::replace(&mut self.flare_clock, incoming.flare_clock),
            cache: Some(cache),
        };
        self.views[self.view] = Some(outgoing);
        self.view = k;
    }

    /// Split screen: the views after the first of a frame leave the time-driven animation (tweens, linked parts) as the
    /// first view wrote it.
    pub fn skip_frame_updates(&mut self, skip: bool) {
        self.skip_frame_updates = skip;
    }

    /// Every view redraws its camera-bound maps at its next `render` (check of the per-view caches: the picture must
    /// not change).
    #[doc(hidden)]
    pub fn redraw_camera_maps(&mut self) {
        self.static_shadow_key = None;
        self.spots.clear();
        self.light_masks_stale = true;
        for c in self.views.iter_mut().flatten().filter_map(|v| v.cache.as_mut()) {
            c.static_shadow_key = None;
            c.spots.clear();
            c.light_masks_stale = true;
        }
    }

    /// Puts a view's cached maps in place (a first-time view gets empty ones, drawn by its first `render`) and returns
    /// those of the view left.
    fn swap_view_cache(&mut self, incoming: Option<ViewCache>) -> ViewCache {
        let inc = incoming.unwrap_or_else(|| ViewCache {
            shadow: ShadowMap::new(&self.device, self.shadow.size, self.shadow_layers()),
            bind0: self.bind0.clone(),
            refl_bind: None,
            spot_binds: Vec::new(),
            bundles: None,
            bundles_gen: 0,
            bind_gen: u64::MAX,
            spots: Vec::new(),
            spot_redraw: false,
            shadow_vp_static: None,
            static_shadow_key: None,
            static_shadow_redraw: false,
            shadow_vp_wide: None,
            wide_shadow_redraw: false,
            fine: FineShadow::default(),
            map_shadow_key: 0,
            blk_sel: Vec::new(),
            light_mask_buf: all_lights_buffer(&self.device, 1),
            light_masks_stale: true,
            clouds: Default::default(),
        });
        let stale = inc.bind_gen != self.bind0_gen || (self.reflection.is_some() && inc.refl_bind.is_none());
        let refl_bind = match (self.reflection.as_mut(), inc.refl_bind) {
            (Some(r), Some(b)) => Some(std::mem::replace(&mut r.bind, b)),
            (Some(r), None) => Some(r.bind.clone()),
            (None, _) => None,
        };
        let out = ViewCache {
            shadow: std::mem::replace(&mut self.shadow, inc.shadow),
            bind0: std::mem::replace(&mut self.bind0, inc.bind0),
            refl_bind,
            spot_binds: std::mem::replace(&mut self.spot_binds, inc.spot_binds),
            bundles: std::mem::replace(&mut self.bundles, inc.bundles.filter(|_| inc.bundles_gen == self.bundles_gen)),
            bundles_gen: self.bundles_gen,
            bind_gen: self.bind0_gen,
            spots: std::mem::replace(&mut self.spots, inc.spots),
            spot_redraw: std::mem::replace(&mut self.spot_redraw, inc.spot_redraw),
            shadow_vp_static: std::mem::replace(&mut self.shadow_vp_static, inc.shadow_vp_static),
            static_shadow_key: std::mem::replace(&mut self.static_shadow_key, inc.static_shadow_key),
            static_shadow_redraw: std::mem::replace(&mut self.static_shadow_redraw, inc.static_shadow_redraw),
            shadow_vp_wide: std::mem::replace(&mut self.shadow_vp_wide, inc.shadow_vp_wide),
            wide_shadow_redraw: std::mem::replace(&mut self.wide_shadow_redraw, inc.wide_shadow_redraw),
            fine: std::mem::replace(&mut self.fine, inc.fine),
            map_shadow_key: std::mem::replace(&mut self.map_shadow_key, inc.map_shadow_key),
            blk_sel: std::mem::replace(&mut self.blk_sel, inc.blk_sel),
            light_mask_buf: std::mem::replace(&mut self.light_mask_buf, inc.light_mask_buf),
            light_masks_stale: std::mem::replace(&mut self.light_masks_stale, inc.light_masks_stale),
            clouds: match self.clouds.as_mut() {
                Some(c) => std::mem::replace(&mut c.cache, inc.clouds),
                None => inc.clouds,
            },
        };
        self.clouds_reupload = true;
        if stale {
            self.make_bind0s();
        }
        out
    }

    fn load_flare_textures(&mut self) {
        let Some(src) = self.source.clone() else { return };
        let mut paths: Vec<String> = self.block_flares.iter().map(|f| f.texture.clone()).collect();
        paths.sort();
        paths.dedup();
        for path in paths {
            if self.flare_tex.contains_key(&path) {
                continue;
            }
            match src.load(&path).map_err(|e| e.to_string()).and_then(|i| self.add_particle_texture(i)) {
                Ok(tex) => {
                    self.flare_tex.insert(path, tex);
                }
                Err(e) => eprintln!("Flare texture {path}: {e}"),
            }
        }
    }

    fn update_tweens(&mut self) {
        if self.tweens.is_empty() {
            return;
        }
        let t = self.time.unwrap_or_else(|| self.clock.elapsed().as_secs_f64());
        // The copies sit back to back at the end of the vertex buffer: one write covers every changed one.
        let (mut first, mut last) = (usize::MAX, 0);
        for (i, tw) in self.tweens.iter_mut().enumerate() {
            if tw.update(t) {
                first = first.min(i);
                last = i;
            }
        }
        if first == usize::MAX {
            return;
        }
        self.tween_scratch.clear();
        for tw in &self.tweens[first..=last] {
            debug_assert_eq!(tw.base_vertex as usize, self.tweens[first].base_vertex as usize + self.tween_scratch.len());
            self.tween_scratch.extend_from_slice(&tw.verts);
        }
        let at = u64::from(self.tweens[first].base_vertex) * std::mem::size_of::<GpuVertex>() as u64;
        self.queue.write_buffer(&self.vbuf, at, bytemuck::cast_slice(&self.tween_scratch));
    }

    /// Geometry is uploaded immediately; textures stream in the background and replace the
    /// surface colours as they arrive.
    pub fn load_scene(&mut self, scene: &RenderScene, source: Arc<dyn TextureSource>) {
        self.load_scene_with(scene, source, &SceneExtras::default());
    }

    /// The meshes' second texture coordinate set (`RenderSceneExtras::mesh_uv1`), used by the
    /// occlusion and lighting maps of block materials; applies to the next `load_scene*`.
    /// Without it those maps are skipped (occlusion 1, no lighting map).
    pub fn set_texture_uv1(&mut self, per_mesh: Vec<Option<Vec<[f32; 2]>>>) {
        self.pending_uv2 = Some(per_mesh);
    }

    /// All texture coordinate sets of the meshes (`RenderSceneExtras::mesh_uv_sets`), for the
    /// next `load_scene*`: set 1 feeds the occlusion/lighting maps (unless `set_texture_uv1` gave
    /// it), and materials whose shader reads the lightmap from a fixed set get that set as
    /// lightmap UV instead of the one `SceneExtras` picked by coverage.
    pub fn set_mesh_uv_sets(&mut self, sets: Vec<Vec<Vec<[f32; 2]>>>) {
        self.pending_uv_sets = sets;
    }

    /// The block of every scene instance, later placed = higher (`crate::block_order`), for the next `load_scene*`;
    /// without it consecutive instances of one origin count as a block. Only the improved look reads the ranks made of it.
    pub fn set_instance_blocks(&mut self, blocks: Vec<u32>) {
        self.pending_blocks = blocks;
    }

    /// Marks the groups of the backdrop (`crate::tie::BACKDROP`), which cast no sun shadow, and takes the mark off the blocks.
    fn mark_backdrop(&mut self, scene: &RenderScene) {
        let blocks = &self.pending_blocks;
        let marked = |si: &u32| blocks.len() == scene.instances.len() && blocks.get(*si as usize).is_some_and(|b| b & crate::tie::BACKDROP != 0);
        self.backdrop = self
            .groups
            .iter()
            .map(|g| self.scene_index[g.first_instance as usize..(g.first_instance + g.count) as usize].iter().all(marked))
            .collect();
        for b in &mut self.pending_blocks {
            *b &= !crate::tie::BACKDROP;
        }
    }

    /// Ranks of blocks with faces in one plane (`crate::tie`) into the instances.
    fn rank_blocks(&mut self, scene: &RenderScene) {
        let mut blocks = std::mem::take(&mut self.pending_blocks);
        if blocks.len() != scene.instances.len() || blocks.iter().all(|b| *b == 0) {
            blocks = blocks_by_origin(&scene.instances);
        }
        let mut at = Vec::new();
        let mut parts = Vec::new();
        // Every strip of grass is a face of its own: on a large open ground they alone took gigabytes here.
        let blades = self.groups.iter().filter(|g| self.is_blades(g)).map(|g| g.count).sum::<u32>();
        let skip_blades = blades > BLADES_OF_A_STADIUM;
        for g in self.groups.iter().filter(|g| !matches!(g.class, MaterialClass::Sky | MaterialClass::Water)) {
            if skip_blades && self.is_blades(g) {
                continue;
            }
            for k in g.first_instance..g.first_instance + g.count {
                let si = self.scene_index[k as usize] as usize;
                let (Some(i), Some(&block)) = (scene.instances.get(si), blocks.get(si)) else { continue };
                at.push(k as usize);
                parts.push(crate::tie::Part {
                    block,
                    mesh: i.mesh,
                    transform: Mat4::from_cols_array_2d(&i.transform),
                    two_sided: g.class != MaterialClass::Opaque,
                });
            }
        }
        for (k, rank) in at.into_iter().zip(crate::tie::ranks(&parts, &scene.meshes)) {
            self.instances[k].misc[3] |= u32::from(rank) << crate::tie::SHIFT;
        }
    }

    /// Sprite batches (`RenderSceneExtras::sprites`, the Rally tree leaves) of the next `load_scene*`,
    /// Drawn as camera-facing quads by the sprite pipeline; without this call a scene has none.
    /// Mobils the blocks link in (`RenderSceneExtras::linked_solids`, the Rally windmill blades) for the
    /// next `load_scene*`: read through `TextureSource::linked_model`, drawn with their scene material,
    /// `CFuncTreeRotate` parts turned every frame.
    pub fn set_linked_solids(&mut self, solids: Vec<tmf_scene::LinkedSolid>) {
        self.pending_linked = solids;
    }

    /// Spot and ball lights of the block solids (`blocklight::place`); they add to the vertex prelight outside the Stadium.
    pub fn set_block_lights(&mut self, lights: Vec<crate::blocklight::BlockLight>) {
        self.beam_lamps = crate::improved::beam_lamps(&lights);
        self.block_lights = lights;
        self.light_reach.clear();
        self.light_masks_stale = true;
        self.views.clear();
    }

    /// Lamps of the mood: night and sunset light every block light, day only those not marked night-only.
    fn lights_on(&self) -> bool {
        self.mood.as_ref().is_none_or(|m| m.is_night || m.mood == tmf_mood::Mood::Sunset)
    }

    /// The lit block lights nearest to the camera (indices into `block_lights`), at most `BLOCK_LIGHTS_MAX`.
    fn block_light_selection(&self, cam: Vec3) -> Vec<u32> {
        // The Stadium bakes its lights into the lightmap (VertexLighting mode 2).
        if self.free_light.is_none() && self.mood.as_ref().is_none_or(|m| m.environment.eq_ignore_ascii_case("Stadium"))
            || self.debug_features & 524288 != 0
        {
            return Vec::new();
        }
        let lights_on = self.lights_on();
        let mut near: Vec<(f32, u32)> = self
            .block_lights
            .iter()
            .enumerate()
            .filter(|(_, l)| lights_on || !l.night_only)
            .map(|(i, l)| ((l.pos - cam).length() - l.radius, i as u32))
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        if self.free_light.is_some() {
            // A solid placed twice at one spot lights once, as in the bake (`tmf_lightmap::bake::unique_lights`).
            let mut kept: Vec<(f32, u32)> = Vec::new();
            for n in near {
                let l = &self.block_lights[n.1 as usize];
                if !kept.iter().any(|k| self.block_lights[k.1 as usize] == *l) {
                    kept.push(n);
                    if kept.len() == BLOCK_LIGHTS_MAX {
                        break;
                    }
                }
            }
            near = kept;
        }
        near.truncate(BLOCK_LIGHTS_MAX);
        near.into_iter().map(|(_, i)| i).collect()
    }

    /// `blk_sel` packed for `Globals::blk`.
    fn block_light_globals(&self) -> ([f32; 4], [[f32; 4]; 4 * BLOCK_LIGHTS_MAX]) {
        let mut blk = [[0.0; 4]; 4 * BLOCK_LIGHTS_MAX];
        for (i, l) in self.blk_sel.iter().map(|&k| &self.block_lights[k as usize]).enumerate() {
            blk[4 * i] = l.pos.extend(l.radius).to_array();
            if let Some(f) = &self.free_light {
                // The falloff of the lightmap pass (`LightSpot PC3`): 1 - (d/r)^2 and a linear cone.
                let gain = f.lamp_gain.get(self.blk_sel[i] as usize).copied().unwrap_or(1.0);
                blk[4 * i + 1] = l.dir.extend(1.0).to_array();
                blk[4 * i + 2] = [l.diffuse[0] * gain, l.diffuse[1] * gain, l.diffuse[2] * gain, 0.0];
                blk[4 * i + 3] = [l.cos_inner, l.cos_outer, 0.0, 1.0];
                continue;
            }
            blk[4 * i + 1] = l.dir.extend(l.falloff).to_array();
            blk[4 * i + 2] = [l.diffuse[0], l.diffuse[1], l.diffuse[2], l.k2];
            blk[4 * i + 3] = [l.cos_inner, l.cos_outer, l.k1, f32::from(u8::from(l.one_minus_d2))];
        }
        ([self.blk_sel.len() as f32, 0.0, 0.0, 0.0], blk)
    }

    /// Selects this frame's block lights and, when the selection changed, which of them each scene instance can
    /// reach. `block_prelight` skips a light beyond its radius for every vertex; the mask only drops the lights that
    /// are beyond it for the whole instance, so the sum (same lights, same order) stays bit-identical while the
    /// vertex shader no longer walks all slots (Adreno 750, BayA1:).
    fn update_block_lights(&mut self, cam: Vec3) {
        let sel = self.block_light_selection(cam);
        if self.inst_bounds.len() != self.instances.len() {
            self.inst_bounds = self.instance_bounds();
            self.light_reach.clear();
            self.light_masks_stale = true;
        }
        // The selection is sorted by distance, so its order changes with almost every camera move.
        if !self.light_masks_stale && sel == self.blk_sel {
            return;
        }
        self.blk_sel = sel;
        self.light_masks_stale = false;
        if self.light_reach.len() != self.block_lights.len() {
            self.light_reach = vec![None; self.block_lights.len()];
        }
        let all = self.debug_features & 4194304 != 0;
        let full = u32::MAX >> (32 - self.blk_sel.len().max(1));
        let masks = &mut self.mask_scratch;
        masks.clear();
        masks.extend(self.inst_bounds.iter().map(|b| if all || !b.1.is_finite() { full } else { 0 }));
        if !all {
            let bounds = &self.inst_bounds;
            for (k, &l) in self.blk_sel.iter().enumerate() {
                let light = &self.block_lights[l as usize];
                let reach = self.light_reach[l as usize].get_or_insert_with(|| {
                    let (p, lr) = (light.pos, light.radius);
                    bounds
                        .iter()
                        .enumerate()
                        // Margin against rounding of the per-vertex distance (`d > a.w` in the shader).
                        .filter(|&(_, &(c, r))| r.is_finite() && p.distance(c) - r <= lr * (1.0 + 1e-4) + 1e-3)
                        .map(|(i, _)| i as u32)
                        .collect()
                });
                for &i in reach.iter() {
                    masks[i as usize] |= 1 << k;
                }
            }
        }
        let need = (masks.len().max(1) * 4) as u64;
        if self.light_mask_buf.size() < need {
            self.light_mask_buf = all_lights_buffer(&self.device, masks.len());
            // Only this view's bundles bind its mask buffer.
            self.bundles = None;
        }
        if !masks.is_empty() {
            self.queue.write_buffer(&self.light_mask_buf, 0, bytemuck::cast_slice(masks));
        }
    }

    /// World bounding spheres of the scene instances (`inst_bounds`): the instance transform applied to the corners
    /// of the mesh's bounding box, so the sphere holds every vertex also under non-uniform scale or shear.
    fn instance_bounds(&self) -> Vec<(Vec3, f32)> {
        let mut out = vec![(Vec3::ZERO, f32::INFINITY); self.instances.len()];
        for g in &self.groups {
            let Some(r) = self.ranges.get(g.mesh as usize) else { continue };
            let animated = g.mesh as usize >= self.tween_ranges_from;
            for i in g.first_instance as usize..(g.first_instance + g.count) as usize {
                let inst = &self.instances[i];
                if animated || inst.misc[3] & INSTANCE_FENCE != 0 {
                    continue;
                }
                let [r0, r1, r2] = inst.rows.map(glam::Vec4::from_array);
                let apply = |p: Vec3| {
                    let p = p.extend(1.0);
                    Vec3::new(r0.dot(p), r1.dot(p), r2.dot(p))
                };
                let c = apply((r.lo + r.hi) * 0.5);
                let mut rad = 0.0f32;
                for k in 0..8 {
                    let corner = Vec3::new(
                        if k & 1 == 0 { r.lo.x } else { r.hi.x },
                        if k & 2 == 0 { r.lo.y } else { r.hi.y },
                        if k & 4 == 0 { r.lo.z } else { r.hi.z },
                    );
                    rad = rad.max(apply(corner).distance(c));
                }
                out[i] = (c, rad);
            }
        }
        for l in &self.linked {
            if let Some(b) = out.get_mut(l.gpu_instance as usize) {
                *b = (Vec3::ZERO, f32::INFINITY);
            }
        }
        out
    }

    /// The scene plus the parts of the pending linked mobils (instances appended after the scene's own,
    /// so lightmap rects by scene index stay valid), and per appended instance its spinning part.
    fn scene_with_linked(
        &mut self,
        scene: &RenderScene,
        source: &dyn TextureSource,
    ) -> Option<(RenderScene, Vec<(u32, Mat4, crate::linked::LinkedPart)>)> {
        let solids = std::mem::take(&mut self.pending_linked);
        let mut models: HashMap<(String, String), Option<Arc<crate::linked::LinkedModel>>> = HashMap::new();
        let mut placed = Vec::new();
        for l in &solids {
            let m = models
                .entry((l.solid_path.clone(), l.block_name.clone()))
                .or_insert_with(|| source.linked_model(&l.solid_path, &l.block_name))
                .clone();
            if let Some(m) = m {
                placed.push((Mat4::from_cols_array_2d(&l.transform) * m.link, m));
            }
        }
        if placed.is_empty() {
            return None;
        }
        let mut out = scene.clone();
        let mut live = Vec::new();
        let mut mesh_of: HashMap<(usize, usize), u32> = HashMap::new();
        let mut mat_of: HashMap<String, u32> = HashMap::new();
        let time = self.time.unwrap_or_else(|| self.clock.elapsed().as_secs_f64());
        for (base, m) in &placed {
            for (pi, part) in m.parts.iter().enumerate() {
                let mesh = *mesh_of.entry((Arc::as_ptr(m) as usize, pi)).or_insert_with(|| {
                    out.meshes.push(part.mesh.clone());
                    out.meshes.len() as u32 - 1
                });
                let material = *mat_of.entry(part.material.clone()).or_insert_with(|| {
                    out.materials
                        .iter()
                        .position(|x| x.source_path.eq_ignore_ascii_case(&part.material))
                        .unwrap_or_else(|| {
                            out.materials.push(tmf_scene::Material { source_path: part.material.clone(), ..Default::default() });
                            out.materials.len() - 1
                        }) as u32
                });
                if part.spin.is_some() {
                    live.push((out.instances.len() as u32, *base, part.clone()));
                }
                out.instances.push(tmf_scene::Instance {
                    mesh,
                    material,
                    transform: (*base * part.local(time)).to_cols_array_2d(),
                    layer: tmf_scene::RenderLayer::World,
                    visible: true,
                    lod_level: 0,
                    lod_far_distance: 0.0,
                });
            }
        }
        Some((out, live))
    }

    fn update_linked(&mut self) {
        if self.linked.is_empty() {
            return;
        }
        let t = self.time.unwrap_or_else(|| self.clock.elapsed().as_secs_f64());
        for l in &self.linked {
            let rows = GpuInstance::new(l.base * l.part.local(t), [0.0; 4], 0, MaterialClass::Opaque, 0).rows;
            let at = u64::from(l.gpu_instance) * std::mem::size_of::<GpuInstance>() as u64;
            self.queue.write_buffer(&self.inst_buf, at, bytemuck::cast_slice(&rows));
            if let Some(i) = self.instances.get_mut(l.gpu_instance as usize) {
                i.rows = rows;
            }
        }
    }

    pub fn set_sprites(&mut self, batches: Vec<tmf_scene::SpriteBatch>) {
        self.pending_sprites = Some(batches);
    }

    /// The player car's projector light (normally from `TextureSource::headlight` at scene load).
    pub fn set_headlight(&mut self, h: Option<Headlight>) {
        self.headlight = h;
        self.ensure_headlight_slot();
    }

    pub fn headlight(&self) -> Option<&Headlight> {
        self.headlight.as_ref()
    }

    /// Car-to-world matrix of the car that carries the light this frame (`CarHandle::car_matrix`);
    /// `None` switches the projector off.
    pub fn set_headlight_pose(&mut self, car_to_world: Option<Mat4>) {
        self.headlight_pose = car_to_world;
    }

    /// The race start and the respawns so far of the car of `set_headlight_pose` (TMVS NeonTrail: a new run, a new
    /// line).
    pub fn set_trail_run(&mut self, run: u64, respawns: u32) {
        self.trail_in.run = run;
        self.trail_in.respawns = respawns;
    }

    fn ensure_headlight_slot(&mut self) {
        let Some(path) = self.headlight.as_ref().map(|h| h.texture.clone()) else {
            self.headlight_slot = 0;
            return;
        };
        let known = self.path_to_slot.get(&path).copied();
        let slot = known.unwrap_or_else(|| {
            let s = self.slot_for(&path, u32::MAX);
            if s != 0 {
                self.slots[s as usize].users.retain(|&m| m != u32::MAX);
            }
            s
        });
        if slot != 0
            && (known.is_none() || matches!(self.slots[slot as usize].state, SlotState::Unused | SlotState::Failed))
        {
            self.request_slot(slot);
        }
        if slot != self.headlight_slot && !self.caps.bindless {
            self.tex_dirty = true;
        }
        self.headlight_slot = slot;
    }

    /// Mood of the following scenes: sets [`Self::env`] now; the next `load_scene*` resolves
    /// textures through the mood's remap folder and picks the night shaders (`shader_b`) of the
    /// materials when the mood is night. `None`: estimated environment, default files.
    pub fn set_mood(&mut self, mood: Option<&tmf_mood::MoodParams>) {
        self.mood = mood.cloned();
        if let Some(m) = mood {
            self.env = Environment::from_mood(m);
        }
        self.night.load(mood);
    }

    /// Where the loaded track has water.
    pub fn water(&self) -> &crate::water::Water {
        &self.water
    }

    pub fn load_scene_with(
        &mut self,
        scene: &RenderScene,
        source: Arc<dyn TextureSource>,
        extras: &SceneExtras,
    ) {
        self.car_wheels = None;
        self.trail_in.map = self.trail_in.map.wrapping_add(1);
        let key = (Arc::clone(&source), self.mood.clone(), self.settings.texture_quality);
        let keep_slots = self
            .slot_key
            .as_ref()
            .is_some_and(|(s, m, q)| Arc::ptr_eq(s, &key.0) && *m == key.1 && *q == key.2);
        self.slot_key = Some(key);
        let (env, source) = match &self.mood {
            Some(m) => (
                Environment::from_mood(m),
                source.for_mood(m).unwrap_or(source),
            ),
            None => (Environment::for_scene(scene), source),
        };
        self.env = env;
        if self.mood.is_some() {
            self.env.clouds_gain = clouds_gain(source.as_ref());
            let shade_y = ambient_shade_y(self.mood.as_ref().map_or("", |m| m.environment.as_str()));
            self.env.vlit_ambient = vlit_ambient(source.as_ref(), shade_y);
            self.env.water_fog = self.mood.as_ref().and_then(|m| underwater::water_fog(source.as_ref(), m));
            if let Some(p) = self.mood.as_ref().and_then(|m| source.prelight(&m.environment)) {
                self.env.prelight = p;
            }
        }
        self.night.load(self.mood.as_ref());
        let with_linked = self.scene_with_linked(scene, source.as_ref());
        let (scene, linked_parts) = match &with_linked {
            Some((s, l)) => (s, l.as_slice()),
            None => (scene, &[][..]),
        };
        // slot 0 stays the white placeholder
        self.loader = None;
        if keep_slots {
            for s in &mut self.slots {
                s.users.clear();
                s.aux_users.clear();
            }
        } else {
            self.slots.truncate(1);
            self.path_to_slot.clear();
        }
        self.videos.reset(keep_slots);
        self.scene_aux.clear();
        self.source = Some(Arc::clone(&source));
        self.has_lightmap = false;
        self.free_light = None;
        self.static_shadow_key = None;
        self.lm_view = self.white_view.clone();

        let skins = self.pending_skins.take();
        let base_count = scene.materials.len();
        // Skinned instances draw with a copy of their material (appended after the scene's own), one per
        // (material, skin); the skin replaces the copy's `Advert` image.
        let mut skin_mats: Vec<(usize, String)> = Vec::new();
        let mut skin_of_instance: HashMap<u32, u32> = HashMap::new();
        if let Some(sk) = skins.as_deref() {
            let mut advert: HashMap<u32, bool> = HashMap::new();
            for s in &sk.instances {
                let Some(inst) = scene.instances.get(s.instance as usize) else { continue };
                let base = inst.material;
                let has_advert = *advert.entry(base).or_insert_with(|| {
                    scene
                        .materials
                        .get(base as usize)
                        .and_then(|m| describe(source.as_ref(), m))
                        .is_some_and(|d| d.bitmap("Advert").is_some())
                });
                if !has_advert {
                    continue;
                }
                let k = match skin_mats.iter().position(|(b, p)| *b == base as usize && *p == s.path) {
                    Some(k) => k,
                    None => {
                        skin_mats.push((base as usize, s.path.clone()));
                        skin_mats.len() - 1
                    }
                };
                skin_of_instance.insert(s.instance, (base_count + k) as u32);
            }
            let mut pictures: Vec<&str> = skin_mats.iter().map(|(_, p)| p.as_str()).collect();
            pictures.dedup();
            for p in pictures {
                if let Some(tmf_bink::SkinFile::Picture(bytes)) = sk.files.get(p) {
                    self.skin_picture_slot(p, bytes);
                }
            }
        }
        let mut video_mats: Vec<(String, std::path::PathBuf, u32)> = Vec::new();
        let total_materials = base_count + skin_mats.len();
        let mut classes = Vec::with_capacity(total_materials);
        let mut mat_slots = Vec::with_capacity(total_materials);
        let mut visible = Vec::with_capacity(total_materials);
        self.materials.clear();
        self.horizon_materials.clear();
        let t0 = Instant::now();
        let mut aux_slots = vec![[0u32; 5]; total_materials];
        let mut mat_shading = Vec::with_capacity(scene.materials.len());
        let mut mat_lm_set: Vec<Option<usize>> = Vec::with_capacity(scene.materials.len());
        // Cube paths per array layer; the global fresnel table is the first block material's.
        let mut amb_paths: Vec<String> = Vec::new();
        let mut refl_paths: Vec<String> = Vec::new();
        let mut fresnel: Option<String> = None;
        let layer = |list: &mut Vec<String>, p: &str| -> u32 {
            match list.iter().position(|x| x == p) {
                Some(i) => i as u32,
                None if list.len() < ENV_LAYERS => {
                    list.push(p.to_string());
                    list.len() as u32 - 1
                }
                None => 0,
            }
        };
        for mi in 0..total_materials {
            let m = &scene.materials[if mi < base_count { mi } else { skin_mats[mi - base_count].0 }];
            let desc = describe(source.as_ref(), m);
            let (class, mut diffuse) = setup_from(m, desc.as_ref());
            if let Some((_, path)) = mi.checked_sub(base_count).map(|k| &skin_mats[k]) {
                match skins.as_deref().and_then(|s| s.files.get(path)) {
                    Some(tmf_bink::SkinFile::Picture(_)) => {
                        let key = format!("skin:{path}");
                        if self.path_to_slot.contains_key(&key) {
                            diffuse = Some(key);
                        }
                    }
                    Some(tmf_bink::SkinFile::Video(file)) => video_mats.push((path.clone(), file.clone(), mi as u32)),
                    None => {}
                }
            }
            let shading = match desc.as_ref().map_or(SHADING_LEGACY, shading_of) {
                SHADING_LEGACY if desc.as_ref().is_some_and(|d| !d.pos_scale.is_empty()) => {
                    SHADING_TERRAIN
                }
                s => s,
            };
            let roles: &[(AuxMap, &str)] = match shading {
                SHADING_BLOCK | SHADING_BLOCK_NRM => &[
                    (AuxMap::Specular, "Specular"),
                    (AuxMap::Occlusion, "Occlusion"),
                    (AuxMap::Lighting, "Lighting"),
                    (AuxMap::Fresnel, "Fresnel"),
                    (AuxMap::Normal, "Normal"),
                ],
                SHADING_SELF_ILLUM => &[(AuxMap::Occlusion, "Mask")],
                SHADING_GRASS => &[
                    (AuxMap::Fresnel, "Fresnel"),
                    (AuxMap::Occlusion, "Stripe"),
                    (AuxMap::Specular, "Blend2"),
                    (AuxMap::Lighting, "BlendI"),
                ],
                _ if desc.as_ref().is_some_and(MaterialDesc::fence) => &[(AuxMap::Lighting, "FadeXZ")],
                _ if desc.as_ref().is_some_and(MaterialDesc::self_illum) => &[(AuxMap::Occlusion, "SelfIllum")],
                _ if desc.as_ref().is_some_and(MaterialDesc::island_windows) => &[(AuxMap::Fresnel, "Fresnel")],
                // the sea's "Normal" names a height map (SeaHeightPC3); `sea_normal_map` makes the normals at load
                _ if class == Some(MaterialClass::Water) => {
                    &[(AuxMap::Normal, "Normal"), (AuxMap::Fresnel, "Fresnel")]
                }
                _ if desc.as_ref().is_some_and(MaterialDesc::sky_panorama) => &[(AuxMap::Occlusion, "Clouds")],
                _ if desc.as_ref().is_some_and(MaterialDesc::traffic_glow) => &[(AuxMap::Occlusion, "Glow")],
                _ if desc.as_ref().is_some_and(|d| d.bitmap("HorizonClouds").is_some()) => {
                    &[(AuxMap::Occlusion, "HorizonClouds")]
                }
                SHADING_TERRAIN => {
                    &[
                        (AuxMap::Specular, "Blend2"),
                        (AuxMap::Occlusion, "BlendI"),
                        (AuxMap::Lighting, "Blend3"),
                        (AuxMap::Lighting, "Borders"),
                        (AuxMap::Lighting, "SoilFix"),
                    ]
                }
                _ => &[],
            };
            let aux: Vec<(AuxMap, String)> = match desc.as_ref() {
                Some(d) => roles
                    .iter()
                    .filter_map(|&(k, role)| {
                        // Draft: the original draws StadiumFabricFloorNoOcc (own GrassFresnel) like the shader's
                        // FresnelSpec next to it (uniform hall floor); bit 33554432 restores the material's table.
                        let shader_default = matches!(k, AuxMap::Fresnel)
                            && is_block(shading)
                            && self.debug_features & 33_554_432 == 0;
                        let p = if shader_default { d.shader_fresnel.as_deref().or(d.bitmap(role)) } else { d.bitmap(role) };
                        p.map(|p| (k, p.to_string()))
                    })
                    .collect(),
                None => Vec::new(),
            };
            let (mut amb_layer, mut refl_layer) = (0, 0);
            if is_block(shading)
                && let Some(d) = &desc
                && let (a, Some(r)) = (d.bitmap("CubeAmbient"), d.bitmap("ReflectSoft"))
                && (a.is_some() || (d.no_ambient() && self.debug_features & 2147483648 == 0))
            {
                amb_layer = a.map_or(0, |a| layer(&mut amb_paths, a));
                refl_layer = layer(&mut refl_paths, r);
                if fresnel.is_none() {
                    fresnel = d.shader_fresnel.as_deref().or(d.bitmap("Fresnel")).map(str::to_string);
                }
            } else if let Some(d) = desc.as_ref().filter(|d| d.island_windows())
                && let Some(e) = d.bitmap("EnvCubic")
            {
                refl_layer = layer(&mut refl_paths, e);
            }
            visible.push(class.is_some());
            let class = class.unwrap_or(MaterialClass::Opaque);
            let two_pass = desc.as_ref().is_some_and(|d| cut_in_two_passes(d, class, shading));
            let class = if two_pass { MaterialClass::AlphaTest } else { class };
            let slot = diffuse.as_ref().map_or(0, |p| self.slot_for(p, mi as u32));
            let c = if self.slots[slot as usize].state == SlotState::Loaded && slot != 0 {
                [1.0; 3]
            } else {
                surface_color(m.surface_id, m.water)
            };
            let pos_uv = match &desc {
                Some(d) if shading == SHADING_TERRAIN => {
                    let scale = |role: &str| {
                        d.pos_scale
                            .iter()
                            .find(|(r, _)| r == role)
                            .map_or(0.0, |(_, s)| s[0].abs() * s[1].signum())
                    };
                    // several roles can name one bitmap (AlpineGreatWall: `Blend1PC0` and `Blend1`); only one is mapped
                    let main = diffuse
                        .as_deref()
                        .into_iter()
                        .flat_map(|p| d.bitmaps.iter().filter(move |(_, b)| b == p))
                        .map(|(r, _)| scale(r))
                        .find(|s| *s != 0.0)
                        .unwrap_or(0.0);
                    Some((main, scale("Blend2"), scale("BlendI")))
                }
                _ => None,
            }
            .filter(|s| s.0 != 0.0);
            let (fresnel_slot, normal_slot, mask_scale) =
                pos_uv.map_or((0, 0, 0), |(a, b, c)| terrain_scales(a, b, c));
            // Grass: Blend1/Blend2/BlendI/Stripe are all planar; the four scales ride in the block
            // fields (normal_slot, amb_layer, refl_layer, upper half of the flags).
            let grass_scales = match &desc {
                Some(d) if shading == SHADING_GRASS => {
                    let scale = |role: &str| {
                        d.pos_scale
                            .iter()
                            .find(|(r, _)| r == role)
                            .map_or(0.0, |(_, s)| s[0].abs() * s[1].signum())
                    };
                    let s = [scale("Blend1"), scale("Blend2"), scale("BlendI"), scale("Stripe")];
                    s.iter().all(|v| *v != 0.0).then_some(s)
                }
                _ => None,
            };
            let (normal_slot, mask_scale, amb_layer, refl_layer) = match grass_scales {
                Some(s) => (
                    s[0].to_bits(),
                    u32::from(f16_bits(s[3])) << 16,
                    s[1].to_bits(),
                    s[2].to_bits(),
                ),
                None => (normal_slot, mask_scale, amb_layer, refl_layer),
            };
            let sky_pano = desc.as_ref().filter(|d| d.sky_panorama());
            let (fresnel_slot, normal_slot, amb_layer, refl_layer) = match sky_pano {
                Some(d) => {
                    let t = d.uv_transform("Clouds").unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
                    let (scale, offset, speed) = match d.uv_anim("Clouds") {
                        Some(a) => (
                            a.scale,
                            a.from,
                            [(a.to[0] - a.from[0]) / a.period_s, (a.to[1] - a.from[1]) / a.period_s],
                        ),
                        None => ([t[0], t[3]], [t[4], t[5]], [0.0; 2]),
                    };
                    let half2 = |v: [f32; 2]| u32::from(f16_bits(v[0])) | u32::from(f16_bits(v[1])) << 16;
                    (scale[0].to_bits(), scale[1].to_bits(), half2(offset), half2(speed))
                }
                None => (fresnel_slot, normal_slot, amb_layer, refl_layer),
            };
            let traffic_glow = desc.as_ref().filter(|d| d.traffic_glow());
            // Glow atlas layout as seen in the textures: Speed's cells side by side, Island's stacked.
            let fresnel_slot = match traffic_glow {
                Some(d) => u32::from(d.bitmap("Glow").is_some_and(|p| p.to_ascii_lowercase().starts_with("speed"))),
                None => fresnel_slot,
            };
            let grass_planar = if grass_scales.is_some() { crate::env::MATERIAL_FLAG_GRASS_PLANAR } else { 0 };
            let src_one = desc.as_ref().is_some_and(|d| d.blend & 0xf == 1);
            let flat_lake = desc.as_ref().is_some_and(MaterialDesc::flat_lake);
            self.horizon_materials.push(desc.as_ref().is_some_and(MaterialDesc::painted_horizon));
            self.materials.push(GpuMaterial {
                color: [c[0], c[1], c[2], 1.0],
                slot,
                class: class.index() | desc.as_ref().map_or(0, |d| crate::matmask::of_desc(d) | crate::improved::light_class(d) | sampling_bits(d)),
                flags: crate::env::material_flags(&m.source_path)
                    | if src_one { crate::env::MATERIAL_FLAG_SRC_ONE } else { 0 }
                    | if flat_lake { crate::env::MATERIAL_FLAG_FLAT_LAKE } else { 0 }
                    | if desc.as_ref().is_some_and(MaterialDesc::multi_y) { crate::env::MATERIAL_FLAG_MULTI_Y } else { 0 }
                    | if pos_uv.is_some() { crate::env::MATERIAL_FLAG_POS_UV } else { 0 }
                    | road_sheen_flags(shading, diffuse.as_deref(), desc.as_ref())
                    | if desc.as_ref().is_some_and(MaterialDesc::soil) { crate::env::MATERIAL_FLAG_SOIL } else { 0 }
                    | grass_planar
                    | if sky_pano.is_some() { crate::env::MATERIAL_FLAG_SKY_PANORAMA } else { 0 }
                    | if traffic_glow.is_some() { crate::env::MATERIAL_FLAG_TRAFFIC_GLOW } else { 0 }
                    | if desc.as_ref().is_some_and(MaterialDesc::fence) { crate::env::MATERIAL_FLAG_FENCE } else { 0 }
                    | if desc.as_ref().is_some_and(MaterialDesc::cspec) { crate::env::MATERIAL_FLAG_CSPEC } else { 0 }
                    | if desc.as_ref().is_some_and(MaterialDesc::self_illum) { crate::env::MATERIAL_FLAG_SELF_ILLUM } else { 0 }
                    | if desc.as_ref().is_some_and(MaterialDesc::island_windows) { crate::env::MATERIAL_FLAG_WINDOWS } else { 0 }
                    | if desc.as_ref().is_some_and(MaterialDesc::one_sided) { crate::env::MATERIAL_FLAG_ONE_SIDED } else { 0 }
                    | if is_block(shading) && self.debug_features & 2147483648 == 0 && desc.as_ref().is_some_and(MaterialDesc::no_ambient) {
                        crate::env::MATERIAL_FLAG_NO_AMBIENT
                    } else {
                        0
                    }
                    | if desc.as_ref().is_some_and(MaterialDesc::blends_edges) { crate::env::MATERIAL_FLAG_BLEND_EDGES } else { 0 }
                    | if desc.as_ref().is_some_and(MaterialDesc::vertex_lit) { crate::env::MATERIAL_FLAG_VLIT } else { 0 }
                    | if desc.as_ref().is_some_and(|d| d.vertex_lit() && d.two_sided_light()) {
                        crate::env::MATERIAL_FLAG_VLIT_2SIDED
                    } else {
                        0
                    }
                    | mask_scale,
                alpha_ref: 0.5,
                spec_slot: 0,
                shading,
                occ_slot: 0,
                light_slot: 0,
                fresnel_slot,
                amb_layer,
                refl_layer,
                normal_slot,
            });
            let mut own_aux = Vec::with_capacity(aux.len());
            for (k, (kind, p)) in aux.iter().enumerate() {
                let (s, loaded) = self.aux_slot_for(p, mi as u32, *kind);
                if loaded {
                    set_aux(&mut self.materials[mi], *kind, s);
                }
                aux_slots[mi][k] = s;
                own_aux.push((*kind, s));
            }
            self.scene_aux.push(own_aux);
            classes.push(class);
            // Without bindless a draw binds its material's textures: one group per material.
            mat_slots.push(if self.caps.bindless { slot } else { mi as u32 });
            mat_shading.push(if two_pass {
                let one_sided = self.materials[mi].flags & crate::env::MATERIAL_FLAG_ONE_SIDED != 0;
                SHADING_CUT | if one_sided { SHADING_ONE_SIDED } else { 0 }
            } else {
                class_pipeline_shading(class, shading, self.materials[mi].flags)
            });
            mat_lm_set.push(desc.as_ref().and_then(lightmap_uv_set));
        }
        self.material_time = t0.elapsed();
        self.scene_material_count = total_materials;
        for (path, file, mi) in video_mats {
            let i = self.videos.request(&format!("skin:{path}"), crate::bink::VideoInput::File(file));
            let e = &mut self.videos.entries[i];
            e.materials.push(mi);
            if e.slot != 0 {
                self.materials[mi as usize].slot = e.slot;
                self.materials[mi as usize].color = [1.0; 4];
            }
        }
        // Grass blades colour themselves like the ground grass material next to them.
        let ground = self
            .materials
            .iter()
            .position(|m| m.flags & crate::env::MATERIAL_FLAG_GRASS_PLANAR != 0 && m.shading == SHADING_GRASS);
        for m in &mut self.materials {
            if m.flags & crate::env::MATERIAL_FLAG_FENCE != 0 {
                match ground {
                    Some(g) => m.normal_slot = g as u32,
                    None => m.flags &= !crate::env::MATERIAL_FLAG_FENCE,
                }
            }
        }

        let uv_sets = std::mem::take(&mut self.pending_uv_sets);
        let uv2_sets = self.pending_uv2.take().unwrap_or_else(|| {
            uv_sets
                .iter()
                .map(|s| s.get(1).filter(|u| !u.is_empty()).cloned())
                .collect()
        });
        // lightmap set required by the shaders of the instances' materials, per mesh
        let mut mesh_lm_set: Vec<Option<usize>> = vec![None; scene.meshes.len()];
        for inst in &scene.instances {
            if let (Some(slot), Some(Some(k))) = (
                mesh_lm_set.get_mut(inst.mesh as usize),
                mat_lm_set.get(inst.material as usize),
            ) {
                *slot = Some(*k);
            }
        }
        let mut mesh_has_uv2 = Vec::with_capacity(scene.meshes.len());
        let mut verts: Vec<GpuVertex> = Vec::new();
        let mut idx: Vec<u32> = Vec::new();
        self.ranges.clear();
        for (mi, m) in scene.meshes.iter().enumerate() {
            let (center, radius) = mesh_bounds(&m.vertices);
            let (lo, hi) = mesh_aabb(&m.vertices);
            self.ranges.push(MeshRange {
                first_index: idx.len() as u32,
                index_count: m.indices.len() as u32,
                base_vertex: verts.len() as i32,
                center,
                radius,
                lo,
                hi,
            });
            let sets = uv_sets.get(mi).filter(|s| !s.is_empty());
            let fixed = mesh_lm_set[mi]
                .and_then(|k| sets?.get(k))
                .filter(|u| u.len() == m.vertices.len());
            // Only measured for the stadium hull (two sets, shader reads set 2): the coverage-picked
            // set 1 lands on unrelated texels there, the rect origin texel is closer
            //. One-set meshes (Desert) keep the coverage pick.
            let missing = mesh_lm_set[mi] == Some(2) && sets.is_some_and(|s| s.len() == 2);
            let uv1 = if missing { None } else { fixed.or_else(|| extras.mesh_uv1.get(mi)) };
            let uv2 = uv2_sets.get(mi).and_then(Option::as_ref);
            // an all-zero set is a missing one (FV exports some second sets that way)
            mesh_has_uv2.push(uv2.is_some_and(|u| u.len() == m.vertices.len() && u.iter().any(|t| *t != [0.0; 2])));
            verts.extend(m.vertices.iter().enumerate().map(|(vi, v)| {
                convert_vertex(
                    v,
                    uv1.and_then(|u| u.get(vi)).copied().unwrap_or([0.0; 2]),
                    uv2.and_then(|u| u.get(vi)).copied().unwrap_or([0.0; 2]),
                )
            }));
            idx.extend_from_slice(&m.indices);
        }
        // Flags: every instance gets its own copy of the first frame, `update_tweens` animates it.
        self.tweens.clear();
        let mut tween_moves: Vec<(usize, u32)> = Vec::new();
        self.tween_ranges_from = self.ranges.len();
        {
            let mut frames_of: HashMap<u32, Option<Arc<TweenFrames>>> = HashMap::new();
            let mut tracks_of: HashMap<String, Vec<crate::texture::TweenTrack>> = HashMap::new();
            for (si, inst) in scene.instances.iter().enumerate() {
                if !inst.visible || inst.layer != tmf_scene::RenderLayer::World {
                    continue;
                }
                let Some(mat) = scene.materials.get(inst.material as usize) else {
                    continue;
                };
                let Some((prefix, rest)) = mat.source_path.split_once("WarpFlag") else {
                    continue;
                };
                let Some(letter) = rest.chars().next().filter(char::is_ascii_uppercase) else {
                    continue;
                };
                let frames = frames_of
                    .entry(inst.mesh)
                    .or_insert_with(|| {
                        scene.meshes.get(inst.mesh as usize).and_then(TweenFrames::from_mesh).map(Arc::new)
                    })
                    .clone();
                let Some(frames) = frames else { continue };
                let tracks = tracks_of
                    .entry(prefix.to_string())
                    .or_insert_with(|| source.tween_tracks(&mat.source_path));
                let Some(track) = tracks.get(letter as usize - 'A' as usize).cloned() else {
                    continue;
                };
                let orig = self.ranges[inst.mesh as usize];
                let first = orig.base_vertex as usize;
                let copy = verts[first..first + frames.len].to_vec();
                let base = verts.len() as u32;
                verts.extend_from_slice(&copy);
                tween_moves.push((si, self.ranges.len() as u32));
                self.ranges.push(MeshRange { base_vertex: base as i32, ..orig });
                mesh_has_uv2.push(mesh_has_uv2[inst.mesh as usize]);
                self.tweens.push(TweenLive::new(track, frames, base, copy));
            }
        }
        let moved_scene;
        let scene_groups = if tween_moves.is_empty() && skin_of_instance.is_empty() {
            scene
        } else {
            let mut instances = scene.instances.clone();
            for &(si, mesh) in &tween_moves {
                instances[si].mesh = mesh;
            }
            for (&si, &material) in &skin_of_instance {
                instances[si as usize].material = material;
            }
            moved_scene = RenderScene { instances, ..RenderScene::default() };
            &moved_scene
        };
        self.lfm.set_geometry(&verts, &idx, &self.ranges);
        self.car_lfm_at = Vec3::NAN;
        let vertex_usage = wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST;
        self.vbuf = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("tmf-render-vertices"),
                contents: if verts.is_empty() {
                    &[0u8; 64]
                } else {
                    bytemuck::cast_slice(&verts)
                },
                usage: vertex_usage,
            });
        self.ibuf = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("tmf-render-indices"),
                contents: if idx.is_empty() {
                    &[0u8; 64]
                } else {
                    bytemuck::cast_slice(&idx)
                },
                usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            });

        let sprites = self.pending_sprites.take().unwrap_or_default();
        let near = crate::sprites::lod_near(sprites.iter().map(|b| {
            let t = b.transform[3];
            ([t[0], t[1], t[2]], b.lod_level, b.lod_far_distance)
        }));
        let blend: Vec<bool> = classes.iter().map(|c| c.is_transparent()).collect();
        self.sprites.load(&self.device, &sprites, &near, &blend, &visible);

        let built = build_groups(
            scene_groups,
            &self.ranges,
            &MaterialInfo {
                class: &classes,
                slot: &mat_slots,
                shading: &mat_shading,
                visible: &visible,
            },
            self.caps.bindless,
            None,
            &group_cell(!self.indirect_draws()),
        );
        self.dome_height = dome_height(scene, &built.groups, &built.scene_index);
        let scene_water = water_heights(scene, &built.groups, &built.scene_index);
        self.water_level = common_height(&scene_water);
        let env = self.mood.as_ref().map_or("", |m| m.environment.as_str());
        self.water = crate::water::Water::of(scene, env, |m| classes.get(m) == Some(&MaterialClass::Water));
        self.dyn_water = dynwater::DynWater { scene: scene_water, ..Default::default() };
        self.update_reflection();
        self.groups = built.groups;
        if let Some(c) = &mut self.casters {
            c.reset();
        }
        self.instances = built.instances;
        self.scene_index = built.scene_index;
        self.linked = linked_parts
            .iter()
            .filter_map(|(si, base, part)| {
                let gi = self.scene_index.iter().position(|x| x == si)?;
                Some(crate::linked::LinkedLive { gpu_instance: gi as u32, base: *base, part: part.clone() })
            })
            .collect();
        self.blades = [0.0; 2];
        for g in &self.groups {
            if matches!(g.class, MaterialClass::Opaque | MaterialClass::AlphaTest) {
                for inst in &mut self.instances[g.first_instance as usize..(g.first_instance + g.count) as usize] {
                    inst.misc[3] |= INSTANCE_TIE_ORDER;
                }
            }
            if mesh_has_uv2.get(g.mesh as usize).copied().unwrap_or(false) {
                for inst in &mut self.instances[g.first_instance as usize..(g.first_instance + g.count) as usize] {
                    inst.misc[3] |= INSTANCE_HAS_UV2;
                }
            }
            let first = &self.instances[g.first_instance as usize];
            if self.materials.get(first.misc[0] as usize).is_some_and(|m| m.flags & crate::env::MATERIAL_FLAG_FENCE != 0) {
                let up = first.rows[1];
                self.blades = [up[3], up[1] * self.ranges[g.mesh as usize].hi.y];
                for inst in &mut self.instances[g.first_instance as usize..(g.first_instance + g.count) as usize] {
                    inst.misc[3] |= INSTANCE_FENCE;
                }
            }
        }
        self.mark_backdrop(scene);
        self.rank_blocks(scene);
        self.horizon_groups = (0..self.groups.len() as u32)
            .filter(|&gi| {
                let g = &self.groups[gi as usize];
                let m = self.instances[g.first_instance as usize].misc[0] as usize;
                self.horizon_materials.get(m).copied().unwrap_or(false)
            })
            .collect();
        self.scene_instances = self.instances.len();
        self.scene_triangles = self
            .groups
            .iter()
            .map(|g| u64::from(g.count) * u64::from(self.ranges[g.mesh as usize].index_count / 3))
            .sum();
        self.upload_instances();

        // most used textures first
        let mut uses = vec![0u64; self.slots.len()];
        for g in &self.groups {
            for gi in g.first_instance..g.first_instance + g.count {
                let mat = self.instances[gi as usize].misc[0] as usize;
                if let Some(m) = self.materials.get(mat) {
                    uses[m.slot as usize] += 1;
                }
                if let Some(a) = aux_slots.get(mat) {
                    for &s in a {
                        uses[s as usize] += 1;
                    }
                }
            }
        }
        for b in &sprites {
            if let Some(m) = self.materials.get(b.material as usize) {
                uses[m.slot as usize] += b.sprites.len() as u64;
            }
        }
        let mut order: Vec<u32> = (1..self.slots.len() as u32)
            .filter(|&s| uses[s as usize] > 0 && self.slots[s as usize].state != SlotState::Loaded)
            .collect();
        for &s in &order {
            self.slots[s as usize].state = SlotState::Pending;
        }
        order.sort_by_key(|&s| std::cmp::Reverse(uses[s as usize]));
        // Without block materials (outside the Stadium) the paint keeps the neutral grey cube: an empty path loads
        // nothing and becomes the grey layer, also when window materials bring their own env cube.
        let car_env = (refl_paths.len() < ENV_LAYERS)
            .then(|| layer(&mut refl_paths, if amb_paths.is_empty() { "" } else { CAR_ENV_CUBE }));
        self.load_env_textures(source.as_ref(), &amb_paths, &refl_paths, fresnel.as_deref(), car_env);
        let mut loader = Loader::new(
            source,
            ((*self.device).clone(), self.queue.clone()),
            self.settings.loader_threads,
            self.caps.bc,
            self.settings.texture_quality,
        );
        for s in order {
            loader.request(s, self.slots[s as usize].path.clone());
        }
        // slots without visible users are not loaded until a dynamic mesh uses them
        for (i, s) in self.slots.iter_mut().enumerate().skip(1) {
            if uses[i] == 0 && s.state == SlotState::Pending {
                s.state = SlotState::Unused;
            }
        }
        self.tex_dirty = true;
        self.loader = Some(loader);
        // re-register dynamic materials so their textures are requested again
        let dyn_mats = std::mem::take(&mut self.dyn_materials);
        for (i, dm) in dyn_mats.iter().enumerate() {
            let table = (self.scene_material_count + i) as u32;
            let slot = dm.texture.as_deref().map_or(0, |p| self.slot_for(p, table));
            self.request_if_new(slot);
            let mut g = dyn_gpu_material(dm, slot);
            g.class |= self.dyn_tmvs_class.get(i).copied().unwrap_or(0);
            self.materials.push(g);
        }
        self.dyn_materials = dyn_mats;
        for (mat, fresnel) in self.dyn_car_paint.clone() {
            self.apply_car_paint(self.scene_material_count + mat as usize, fresnel.as_deref());
        }
        for (mat, fresnel) in self.dyn_car_glass.clone() {
            self.apply_car_glass(self.scene_material_count + mat as usize, fresnel.as_deref());
        }
        self.apply_car_skin();
        if let Some(m) = &self.mood {
                self.headlight = self.source.as_ref().and_then(|s| s.headlight(&m.environment));
            }
        self.clouds = None;
        if let (Some(m), Some(src)) = (&self.mood, self.source.clone())
            && let Some(data) = src.clouds(&m.environment)
            && let Ok(img) = src.load(&data.texture)
            && let Ok(tex) = self.add_particle_texture(img.clone())
        {
            let alpha = alpha_map(img);
            self.clouds = Some(CloudLayer { data, tex, cache: Default::default(), alpha });
        }
        self.lamps = None;
        if let (Some(m), Some(src)) = (&self.mood, self.source.clone()) {
            let lamps = src.car_lamps(&m.environment);
            // all car flares share VehicleFXFlare
            if let Some(path) = lamps.first().map(|l| l.texture.clone())
                && let Ok(tex) = src.load(&path).map_err(|e| e.to_string()).and_then(|i| self.add_particle_texture(i))
            {
                self.lamps = Some(LampLayer { lamps, tex });
            }
        }
        self.load_flare_textures();
        self.flare_fade.clear();
        self.sun_occ.reset_flares(self.flare_count());
        self.sun = None;
        self.sun_occ.reset();
        self.views.clear();
        if let (Some(m), Some(src)) = (&self.mood, self.source.clone())
            && let Some(path) = if m.light_is_moon { m.flare_moon.as_ref() } else { m.flare_sun.as_ref() }
            && let Ok(tex) = src.load(path).map_err(|e| e.to_string()).and_then(|i| self.add_particle_texture(i))
        {
            self.sun = Some(SunLayer { tex });
        }
        self.ensure_headlight_slot();
        for (dm, sm) in std::mem::take(&mut self.dyn_scene_mat) {
            if (sm as usize) < self.scene_material_count {
                self.dyn_scene_mat.push((dm, sm));
                self.copy_scene_material(dm, sm);
            }
        }
        for (i, dm) in self.dyn_meshes.iter_mut().enumerate() {
            let _ = i;
            dm.material = dm
                .material
                .min(self.dyn_materials.len().saturating_sub(1) as u32);
        }
        self.upload_materials();
        self.tex_dirty = true;
        self.rebuild_texture_bindings();
        self.drop_bundles();
    }

    /// Deduplicated by path.
    fn slot_for(&mut self, path: &str, material: u32) -> u32 {
        if path.is_empty() {
            return 0;
        }
        if let Some(&s) = self.path_to_slot.get(path) {
            self.slots[s as usize].users.push(material);
            return s;
        }
        let s = self.slots.len() as u32;
        if s >= self.caps.texture_slots {
            return 0;
        }
        self.slots.push(Slot {
            path: path.to_string(),
            state: SlotState::Pending,
            view: self.white_view.clone(),
            users: vec![material],
            aux_users: Vec::new(),
            error: None,
        });
        self.path_to_slot.insert(path.to_string(), s);
        s
    }

    /// Slot of a specular/occlusion/lighting map and whether it is already loaded.
    fn aux_slot_for(&mut self, path: &str, material: u32, kind: AuxMap) -> (u32, bool) {
        let s = match self.path_to_slot.get(path) {
            Some(&s) => s,
            None => {
                let s = self.slot_for(path, material);
                if s == 0 {
                    return (0, false);
                }
                self.slots[s as usize].users.retain(|&m| m != material);
                s
            }
        };
        let slot = &mut self.slots[s as usize];
        slot.aux_users.push((material, kind));
        (s, slot.state == SlotState::Loaded)
    }

    /// Ambient and soft reflection cubes (one array layer per distinct file) and the global
    /// fresnel table of the block shaders; loaded synchronously (small). Remaps the materials'
    /// layer indices to the uploaded layers.
    fn load_env_textures(
        &mut self,
        source: &dyn TextureSource,
        amb: &[String],
        refl: &[String],
        fresnel: Option<&str>,
        car_env: Option<u32>,
    ) {
        self.env_loaded = false;
        self.car_env_layer = u32::MAX;
        let cubes = |paths: &[String]| {
            let imgs = paths
                .iter()
                .map(|p| {
                    source.load(p).ok().filter(|i| i.cube).unwrap_or(TextureImage {
                        format: TexFormat::Rgba8,
                        width: 0,
                        height: 0,
                        mips: Vec::new(),
                        cube: true,
                    })
                })
                .collect();
            upload_cube_array(&self.device, &self.queue, imgs, self.caps.bc)
        };
        let flat = fresnel.and_then(|f| {
            let p = prepare_for_gpu(source.load(f).ok()?, self.caps.bc, TextureQuality::Full).ok()?;
            Some(upload_texture(&self.device, &self.queue, &p, f).create_view(&Default::default()))
        });
        // Without block materials (all environments but Stadium) only the reflection cubes matter (car, windows).
        let blocks = !amb.is_empty();
        let flat = flat.or_else(|| (!blocks).then(|| self.white_view.clone()));
        if let (Some((a, amb_map)), Some((r, refl_map)), Some(f)) = (cubes(if blocks { amb } else { refl }), cubes(refl), flat) {
            for m in self.materials.iter_mut() {
                if is_block(m.shading) {
                    m.amb_layer = amb_map.get(m.amb_layer as usize).copied().unwrap_or(0);
                    m.refl_layer = refl_map.get(m.refl_layer as usize).copied().unwrap_or(0);
                } else if m.flags & crate::env::MATERIAL_FLAG_WINDOWS != 0 {
                    m.refl_layer = refl_map.get(m.refl_layer as usize).copied().unwrap_or(0);
                }
            }
            self.car_env_layer = car_env
                .and_then(|l| refl_map.get(l as usize).copied())
                .unwrap_or(u32::MAX);
            self.env_views = [a, r, f];
            self.env_loaded = true;
        }
        self.rebuild_bind0();
    }

    /// `request_if_new` for a slot that only has aux users.
    fn request_if_new_aux(&mut self, slot: u32) {
        if slot == 0 {
            return;
        }
        let s = &self.slots[slot as usize];
        let first = s.state == SlotState::Pending && s.users.is_empty() && s.aux_users.len() == 1;
        if first || matches!(s.state, SlotState::Unused | SlotState::Failed) {
            self.request_slot(slot);
        }
    }

    /// Requests a new slot, one no static instance uses (`Unused`) and retries a failed one.
    fn request_if_new(&mut self, slot: u32) {
        if slot == 0 {
            return;
        }
        let s = &self.slots[slot as usize];
        let first = s.state == SlotState::Pending && s.users.len() == 1;
        if first || matches!(s.state, SlotState::Unused | SlotState::Failed) {
            self.request_slot(slot);
        }
    }

    fn request_slot(&mut self, slot: u32) {
        let s = &mut self.slots[slot as usize];
        if let Some(l) = self.loader.as_mut() {
            s.state = SlotState::Pending;
            s.error = None;
            l.request(slot, s.path.clone());
        }
    }

    /// Gives a dynamic mesh the full setup of a scene material (shading model, class, aux maps;
    /// without lightmap, occlusion and lighting maps, which need the scene's second UV set).
    /// Textures the scene itself does not use are loaded now. Kept across scene loads while the
    /// index exists. Returns false for an unknown mesh or material.
    pub fn use_scene_material(&mut self, mesh: DynamicMeshId, scene_material: u32) -> bool {
        let Some(dm) = self.dyn_meshes.get(mesh.0 as usize).map(|d| d.material) else {
            return false;
        };
        if scene_material as usize >= self.scene_material_count {
            return false;
        }
        self.dyn_scene_mat.retain(|(m, _)| *m != dm);
        self.dyn_scene_mat.push((dm, scene_material));
        self.copy_scene_material(dm, scene_material);
        self.upload_materials();
        self.drop_bundles();
        true
    }

    fn copy_scene_material(&mut self, dm: u32, sm: u32) {
        let table = self.scene_material_count + dm as usize;
        let (Some(src), true) = (self.materials.get(sm as usize).copied(), table < self.materials.len()) else {
            return;
        };
        let mut gm = src;
        gm.color = self.materials[table].color;
        let slot = gm.slot;
        if slot != 0 {
            self.slots[slot as usize].users.push(table as u32);
            self.request_if_new(slot);
        }
        for &(kind, s) in self.scene_aux.get(sm as usize).cloned().unwrap_or_default().iter() {
            if s == 0 {
                continue;
            }
            if self.slots[s as usize].state == SlotState::Loaded {
                set_aux(&mut gm, kind, s);
            } else {
                self.slots[s as usize].aux_users.push((table as u32, kind));
                self.request_if_new_aux(s);
            }
        }
        self.materials[table] = gm;
        if let Some(c) = MaterialClass::ALL.get((gm.class & 0xffff) as usize)
            && let Some(d) = self.dyn_materials.get_mut(dm as usize)
        {
            d.class = *c;
        }
    }

    fn upload_instances(&mut self) {
        self.inst_bounds.clear();
        self.light_masks_stale = true;
        self.views.clear();
        let bytes: &[u8] = if self.instances.is_empty() {
            &[0u8; 80]
        } else {
            bytemuck::cast_slice(&self.instances)
        };
        if self.inst_buf.size() >= bytes.len() as u64 {
            self.queue.write_buffer(&self.inst_buf, 0, bytes);
        } else {
            self.inst_buf = self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("tmf-render-instances"),
                    contents: bytes,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                });
            self.drop_bundles();
        }
    }

    fn upload_materials(&mut self) {
        if self.materials.len() > self.material_cap {
            self.material_cap = self.materials.len().next_power_of_two();
            self.material_buf = empty_buffer(
                &self.device,
                "tmf-render-materials",
                (self.material_cap * std::mem::size_of::<GpuMaterial>()) as u64,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            );
            self.rebuild_bind0();
        }
        if self.sea_pc2() && !self.materials.is_empty() {
            // No bump map: the white slot 0 gives `sea_normal` and `water_normal` the normal straight up.
            let water = MaterialClass::Water.index();
            let flat: Vec<GpuMaterial> =
                self.materials.iter().map(|m| GpuMaterial { normal_slot: if m.class & 0xff == water { 0 } else { m.normal_slot }, ..*m }).collect();
            self.queue.write_buffer(&self.material_buf, 0, bytemuck::cast_slice(&flat));
            self.bind_materials(&flat);
        } else if !self.materials.is_empty() {
            self.queue
                .write_buffer(&self.material_buf, 0, bytemuck::cast_slice(&self.materials));
            let mats = std::mem::take(&mut self.materials);
            self.bind_materials(&mats);
            self.materials = mats;
        }
    }

    /// Without bindless: the texture bind group of every material from its slot fields as uploaded.
    fn bind_materials(&mut self, mats: &[GpuMaterial]) {
        if self.caps.bindless {
            return;
        }
        let mut binds = Vec::with_capacity(mats.len());
        for m in mats {
            let key = [m.slot, m.spec_slot, m.occ_slot, m.light_slot, m.fresnel_slot, m.normal_slot, self.headlight_slot, 0];
            let b = match self.mat_bind_cache.get(&key) {
                Some(b) => b.clone(),
                None => {
                    // Fields that hold no slot (terrain scales as f32 bits) bind white.
                    let views: [&wgpu::TextureView; FB_TEXTURES] = std::array::from_fn(|k| {
                        self.slots.get(key[k] as usize).map_or(&self.white_view, |s| &s.view)
                    });
                    let b = material_bind(&self.device, &self.bgl1, &views, key);
                    self.mat_bind_cache.insert(key, b.clone());
                    b
                }
            };
            binds.push(b);
        }
        self.mat_binds = binds;
        self.drop_bundles();
    }

    /// Texture bind group of a draw of material `m` (`None`: white).
    fn mat_bind(&self, m: Option<u32>) -> &wgpu::BindGroup {
        if let Some(b) = &self.bind_textures {
            return b;
        }
        m.and_then(|m| self.mat_binds.get(m as usize)).unwrap_or(&self.white_bind)
    }

    /// Lights whatever has no lightmap rectangle as the lightmap would without shadows. For the loaded scene: call it after
    /// `load_scene*`, `set_block_lights` and `set_lightmap`, before dynamic meshes take over scene materials.
    pub fn set_free_light(&mut self, light: Option<FreeLight>) {
        let rows4 = |r: &[[f32; 3]; 4]| r.map(|c| [c[0], c[1], c[2], 0.0]);
        let mut sets = Vec::new();
        if let Some(f) = &light {
            sets.push(f.general);
            for (i, m) in self.materials.iter_mut().take(self.scene_material_count).enumerate() {
                let own = f.materials.get(i).copied().flatten().unwrap_or(f.general);
                let k = sets.iter().position(|s| *s == own).or_else(|| {
                    (sets.len() < FREE_ROWS).then(|| {
                        sets.push(own);
                        sets.len() - 1
                    })
                });
                // The row set rides in the whole part of the alpha reference.
                m.alpha_ref = m.alpha_ref.fract() + k.unwrap_or(0) as f32;
            }
            self.lm_encoding = f.encoding;
        }
        self.free_rows = [[0.0; 4]; 4 * FREE_ROWS];
        for (to, set) in self.free_rows.chunks_exact_mut(4).zip(&sets) {
            to.copy_from_slice(&rows4(set));
        }
        self.free_light = light;
        self.static_shadow_key = None;
        self.light_masks_stale = true;
        self.views.clear();
        self.upload_materials();
        self.drop_bundles();
    }

    /// Rects are indexed like `RenderScene::instances`.
    pub fn set_lightmap(&mut self, lm: Option<&LightmapData>) -> Result<(), String> {
        let ready = match lm {
            Some(lm) => Some(self.lightmap_maker().make(lm)?),
            None => None,
        };
        self.show_lightmap(ready);
        Ok(())
    }

    pub fn lightmap_maker(&self) -> LightmapMaker {
        let planar = |i: &GpuInstance| {
            self.materials.get(i.misc[0] as usize).is_some_and(|m| m.flags & crate::env::MATERIAL_FLAG_GRASS_PLANAR != 0)
        };
        LightmapMaker {
            device: (*self.device).clone(),
            queue: self.queue.clone(),
            bc: self.caps.bc,
            ground: self.instances.iter().zip(&self.scene_index).filter(|(i, _)| planar(i)).map(|(_, &s)| s).collect(),
        }
    }

    /// Shows a lightmap made for the loaded scene (`None`: no lightmap).
    pub fn show_lightmap(&mut self, lm: Option<ReadyLightmap>) {
        self.views.clear();
        match lm {
            None => {
                self.has_lightmap = false;
                self.static_shadow_key = None;
                self.grass_lm = [0.0; 4];
                self.lfm.set_lightmap(None, &self.instances, &self.groups);
                self.car_lfm_at = Vec3::NAN;
                self.lm_view = self.white_view.clone();
                for i in &mut self.instances {
                    i.lm = [0.0; 4];
                }
            }
            Some(lm) => {
                self.lm_view = lm.view;
                self.has_lightmap = true;
                self.static_shadow_key = None;
                self.lm_encoding = lm.encoding;
                for (gi, si) in self.scene_index.iter().enumerate() {
                    self.instances[gi].lm = lm
                        .instance_rects
                        .get(*si as usize)
                        .copied()
                        .unwrap_or([0.0; 4]);
                }
                self.grass_lm = lm.ground;
                self.lfm.set_lightmap(lm.red, &self.instances, &self.groups);
                self.car_lfm_at = Vec3::NAN;
                // Grass blades (VDep Fence) collapse only in their own vertex shader; the ground cannot shade itself.
                let no_cast = crate::env::MATERIAL_FLAG_FENCE | crate::env::MATERIAL_FLAG_GRASS_PLANAR;
                self.lm_casters = self
                    .groups
                    .iter()
                    .map(|g| {
                        let r = g.first_instance as usize..(g.first_instance + g.count) as usize;
                        self.instances[r]
                            .iter()
                            .all(|i| self.materials.get(i.misc[0] as usize).is_some_and(|m| m.flags & no_cast == 0))
                    })
                    .collect();
            }
        }
        self.upload_instances();
        self.rebuild_bind0();
    }

    /// Car paint for a dynamic mesh of `add_car_model`: the shader's Fresnel table (aux map) and
    /// the mood's hard env cube (`CAR_ENV_CUBE`, else the first soft reflection cube). Needs
    /// bindless; otherwise the mesh keeps the plain shading.
    pub(crate) fn set_car_paint(&mut self, id: DynamicMeshId, desc: &MaterialDesc) {
        let stem = desc.shader.rsplit(['\\', '/']).next().unwrap_or("");
        let Some(dm) = self.dyn_meshes.get(id.0 as usize) else { return };
        let mat = dm.material;
        let bits = crate::matmask::of_desc(desc);
        if let Some(c) = self.dyn_tmvs_class.get_mut(mat as usize) {
            *c = bits;
        }
        if let Some(m) = self.materials.get_mut(self.scene_material_count + mat as usize) {
            m.class = (m.class & 0xffff_00ff) | bits;
            self.dyn_dirty = true;
        }
        if stem.contains("CarSkin")
            && let Some(path) = self.dyn_materials.get(mat as usize).and_then(|m| m.texture.clone())
            && !self.car_skin_paths.contains(&path)
        {
            self.car_skin_paths.push(path);
            self.apply_car_skin();
        }
        if car_glass(desc) {
            let fresnel = desc.bitmap("Fresnel").map(str::to_string);
            self.dyn_car_glass.retain(|(m, _)| *m != mat);
            self.dyn_car_glass.push((mat, fresnel.clone()));
            self.apply_car_glass(self.scene_material_count + mat as usize, fresnel.as_deref());
            return;
        }
        if !(stem.contains("CarSkin") || stem.contains("CarDetails")) {
            return;
        }
        let fresnel = desc.bitmap("Fresnel").map(str::to_string);
        self.dyn_car_paint.retain(|(m, _)| *m != mat);
        self.dyn_car_paint.push((mat, fresnel.clone()));
        self.apply_car_paint(self.scene_material_count + mat as usize, fresnel.as_deref());
    }

    /// Replaces the diffuse texture of the player car's `*CarSkin` materials at run time (Car Painter preview):
    /// RGB = paint, A = gloss. The scene is not reloaded; call after `add_car_model` (before it, the skin is
    /// applied once the car is registered). Mips are box-filtered here. The replacement survives `load_scene*`;
    /// `clear_car_skin` removes it. Cheap enough to call on every brush stroke at 1024x1024.
    pub fn set_car_skin(&mut self, skin: &tmf_skin::Rgba8) -> Result<(), String> {
        self.set_car_skin_rgba(skin.width, skin.height, &skin.data)
    }

    /// [`Self::set_car_skin`] on raw RGBA8 bytes (row-major, top row first).
    pub fn set_car_skin_rgba(&mut self, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
        if width == 0 || height == 0 || rgba.len() != width as usize * height as usize * 4 {
            return Err(format!(
                "Skin {width}x{height}: {} bytes instead of {}",
                rgba.len(),
                width as usize * height as usize * 4
            ));
        }
        let prepared = crate::texture::PreparedTexture {
            format: crate::texture::TexFormat::Rgba8,
            width,
            height,
            mips: crate::texture::build_mips_rgba8(rgba.to_vec(), width, height),
        };
        let tex = upload_texture(&self.device, &self.queue, &prepared, "tmf-render-car-skin");
        self.car_skin_view = Some(tex.create_view(&wgpu::TextureViewDescriptor::default()));
        self.apply_car_skin();
        Ok(())
    }

    /// Back to the skin the texture source resolves (the stock skin until the next scene load).
    pub fn clear_car_skin(&mut self) {
        if self.car_skin_view.take().is_none() {
            return;
        }
        for path in self.car_skin_paths.clone() {
            if let Some(&s) = self.path_to_slot.get(&path) {
                self.request_slot(s);
            }
        }
    }

    /// Number of texture slots `set_car_skin` replaces.
    pub fn car_skin_slots(&self) -> usize {
        self.car_skin_paths
            .iter()
            .filter(|p| self.path_to_slot.contains_key(*p))
            .count()
    }

    fn apply_car_skin(&mut self) {
        let Some(view) = self.car_skin_view.clone() else { return };
        let mut changed = false;
        for path in &self.car_skin_paths {
            let Some(&s) = self.path_to_slot.get(path) else { continue };
            let slot = &mut self.slots[s as usize];
            slot.view = view.clone();
            slot.state = SlotState::Loaded;
            slot.error = None;
            changed = true;
        }
        if changed {
            self.tex_dirty = true;
            self.rebuild_texture_bindings();
        }
    }

    fn apply_car_paint(&mut self, table: usize, fresnel: Option<&str>) {
        let Some(m) = self.materials.get_mut(table) else { return };
        m.shading = SHADING_CAR;
        if self.car_env_layer != u32::MAX {
            m.refl_layer = self.car_env_layer;
        }
        if let Some(f) = fresnel {
            let (slot, loaded) = self.aux_slot_for(f, table as u32, AuxMap::Fresnel);
            if loaded {
                set_aux(&mut self.materials[table], AuxMap::Fresnel, slot);
            } else {
                self.request_if_new_aux(slot);
            }
        }
        self.dyn_dirty = true;
    }

    /// Car glass (`CarGlassMultiSpecPC3`): see `car_glass` in shader.wgsl.
    fn apply_car_glass(&mut self, table: usize, fresnel: Option<&str>) {
        let Some(m) = self.materials.get_mut(table) else { return };
        m.flags |= crate::env::MATERIAL_FLAG_CAR_GLASS;
        if self.car_env_layer != u32::MAX {
            m.refl_layer = self.car_env_layer;
        }
        if let Some(f) = fresnel {
            let (slot, loaded) = self.aux_slot_for(f, table as u32, AuxMap::Fresnel);
            if loaded {
                set_aux(&mut self.materials[table], AuxMap::Fresnel, slot);
            } else {
                self.request_if_new_aux(slot);
            }
        }
        self.dyn_dirty = true;
    }

    /// Bytes the vertices, and as many the indices, of all dynamic meshes may take. They lie in one buffer each, and a
    /// device takes one of 256 MB for certain; asking for more ends the program.
    fn dynamic_limit(&self) -> usize {
        DYNAMIC_BYTES.min((self.device.limits().max_buffer_size / 4 * 3) as usize)
    }

    /// How many more bytes of meshes are drawn as they are.
    pub fn dynamic_room(&self) -> usize {
        let used = (self.dyn_verts.len() * size_of::<GpuVertex>()).max(self.dyn_idx.len() * 4);
        self.dynamic_limit().saturating_sub(used)
    }

    fn dynamic_fits(&self, mesh: &Mesh, times: usize) -> bool {
        times * (mesh.vertices.len() * size_of::<GpuVertex>()).max(mesh.indices.len() * 4) <= self.dynamic_room()
    }

    /// Without room for the mesh it becomes the box around it: whatever stops a car can still be seen.
    pub fn add_dynamic_mesh(&mut self, mesh: &Mesh, material: DynamicMaterial) -> DynamicMeshId {
        let boxed = (!self.dynamic_fits(mesh, 1)).then(|| box_around(mesh));
        let mesh = boxed.as_ref().unwrap_or(mesh);
        let (center, radius) = mesh_bounds(&mesh.vertices);
        let (lo, hi) = mesh_aabb(&mesh.vertices);
        let range = MeshRange {
            first_index: self.dyn_idx.len() as u32,
            index_count: mesh.indices.len() as u32,
            base_vertex: self.dyn_verts.len() as i32,
            center,
            radius,
            lo,
            hi,
        };
        self.dyn_verts
            .extend(mesh.vertices.iter().map(|v| convert_vertex(v, [0.0; 2], [0.0; 2])));
        self.dyn_idx.extend_from_slice(&mesh.indices);
        let mat_idx = self.dyn_materials.len() as u32;
        let table = (self.scene_material_count + self.dyn_materials.len()) as u32;
        let slot = material
            .texture
            .as_deref()
            .map_or(0, |p| self.slot_for(p, table));
        self.request_if_new(slot);
        self.materials.push(dyn_gpu_material(&material, slot));
        self.dyn_materials.push(material);
        self.dyn_tmvs_class.push(0);
        self.dyn_meshes.push(DynMesh {
            range,
            material: mat_idx,
            room: [mesh.vertices.len(), mesh.indices.len()],
        });
        // uploaded once before the next frame instead of per mesh
        self.dyn_dirty = true;
        DynamicMeshId(self.dyn_meshes.len() as u32 - 1)
    }

    /// Another shape under the same id, for a mesh that changes while the player looks. It is written over the old one
    /// where that has room; else it gets twice the room at the end, so that changing often does not fill the memory.
    pub fn replace_dynamic_mesh(&mut self, id: DynamicMeshId, mesh: &Mesh) {
        let Some(room) = self.dyn_meshes.get(id.0 as usize).map(|m| m.room) else { return };
        let grows = mesh.vertices.len() > room[0] || mesh.indices.len() > room[1];
        let boxed = (grows && !self.dynamic_fits(mesh, 2)).then(|| box_around(mesh));
        let mesh = boxed.as_ref().unwrap_or(mesh);
        let dm = &mut self.dyn_meshes[id.0 as usize];
        let need = [mesh.vertices.len(), mesh.indices.len()];
        if need[0] > dm.room[0] || need[1] > dm.room[1] {
            dm.room = need.map(|n| n * 2);
            (dm.range.base_vertex, dm.range.first_index) = (self.dyn_verts.len() as i32, self.dyn_idx.len() as u32);
            self.dyn_verts.resize(self.dyn_verts.len() + dm.room[0], bytemuck::Zeroable::zeroed());
            self.dyn_idx.resize(self.dyn_idx.len() + dm.room[1], 0);
        }
        let r = &mut dm.range;
        r.index_count = need[1] as u32;
        (r.center, r.radius) = mesh_bounds(&mesh.vertices);
        (r.lo, r.hi) = mesh_aabb(&mesh.vertices);
        let (v, i) = (r.base_vertex as usize, r.first_index as usize);
        for (to, from) in self.dyn_verts[v..].iter_mut().zip(&mesh.vertices) {
            *to = convert_vertex(from, [0.0; 2], [0.0; 2]);
        }
        self.dyn_idx[i..i + need[1]].copy_from_slice(&mesh.indices);
        self.dyn_dirty = true;
    }

    /// Clear glass: the vertex colours carry the opacity, and each face shows from its front only.
    pub fn set_vertex_glass(&mut self, id: DynamicMeshId) {
        let Some(dm) = self.dyn_meshes.get(id.0 as usize) else { return };
        if let Some(m) = self.materials.get_mut(self.scene_material_count + dm.material as usize) {
            m.flags |= crate::env::MATERIAL_FLAG_VERTEX_ALPHA | crate::env::MATERIAL_FLAG_ONE_SIDED;
            self.dyn_dirty = true;
        }
    }

    /// The painted parts of all cars added so far once more, by the id of the part: same shape and texture, but in `class`
    /// and without the reflection of the paint, which no tint changes.
    pub fn add_unpolished_cars(&mut self, class: MaterialClass) -> HashMap<DynamicMeshId, DynamicMeshId> {
        let painted: Vec<u32> = self.dyn_car_paint.iter().map(|(m, _)| *m).collect();
        let mut out = HashMap::new();
        for i in 0..self.dyn_meshes.len() {
            let material = self.dyn_meshes[i].material;
            if !painted.contains(&material) {
                continue;
            }
            let range = self.dyn_meshes[i].range.clone();
            let copy = DynamicMaterial { class, ..self.dyn_materials[material as usize].clone() };
            let table = (self.scene_material_count + self.dyn_materials.len()) as u32;
            let slot = copy.texture.as_deref().map_or(0, |p| self.slot_for(p, table));
            self.request_if_new(slot);
            self.materials.push(dyn_gpu_material(&copy, slot));
            self.dyn_materials.push(copy);
            self.dyn_tmvs_class.push(0);
            self.dyn_meshes.push(DynMesh { range, material: self.dyn_materials.len() as u32 - 1, room: [0; 2] });
            out.insert(DynamicMeshId(i as u32), DynamicMeshId(self.dyn_meshes.len() as u32 - 1));
        }
        self.dyn_dirty = true;
        out
    }

    /// Removes all dynamic meshes and their materials; ids handed out before become invalid.
    /// Textures stay cached for the scene.
    pub fn clear_dynamic_meshes(&mut self) {
        self.dyn_meshes.clear();
        self.dyn_verts.clear();
        self.dyn_idx.clear();
        self.dyn_materials.clear();
        self.dyn_tmvs_class.clear();
        self.dyn_car_paint.clear();
        self.dyn_car_glass.clear();
        self.car_skin_paths.clear();
        self.dyn_scene_mat.clear();
        self.dyn_draws.clear();
        self.dyn_scratch.clear();
        self.materials.truncate(self.scene_material_count);
        let n = self.scene_material_count as u32;
        for s in &mut self.slots {
            s.users.retain(|&m| m < n);
            s.aux_users.retain(|&(m, _)| m < n);
        }
        self.dyn_dirty = true;
    }

    /// Index count of a dynamic mesh; `None` for an id from before [`Self::clear_dynamic_meshes`].
    pub fn dynamic_mesh_indices(&self, id: DynamicMeshId) -> Option<u32> {
        self.dyn_meshes.get(id.0 as usize).map(|m| m.range.index_count)
    }

    pub fn dynamic_mesh_count(&self) -> usize {
        self.dyn_meshes.len()
    }

    fn upload_dynamic(&mut self) {
        if !self.dyn_dirty {
            return;
        }
        self.dyn_dirty = false;
        self.upload_materials();
        let vertex_usage = wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST;
        let bytes = |b: &[u8]| -> Vec<u8> {
            if b.is_empty() { vec![0u8; 64] } else { b.to_vec() }
        };
        self.dyn_vbuf = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("tmf-render-dyn-vertices"),
                contents: &bytes(bytemuck::cast_slice(&self.dyn_verts)),
                usage: vertex_usage,
            });
        self.dyn_ibuf = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("tmf-render-dyn-indices"),
                contents: &bytes(bytemuck::cast_slice(&self.dyn_idx)),
                usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            });
    }

    /// Textures that could not be loaded: `(path, reason)`.
    pub fn texture_failures(&self) -> Vec<(String, String)> {
        self.slots
            .iter()
            .filter_map(|s| Some((s.path.clone(), s.error.clone()?)))
            .collect()
    }

    pub fn textures_pending(&self) -> usize {
        self.loader.as_ref().map_or(0, |l| l.pending)
    }

    /// GPU bytes (all mips) of the loaded material textures and of the lightmap atlas, for load reports.
    pub fn texture_bytes(&self) -> (u64, u64) {
        let slots = self.slots.iter().filter(|s| s.state == SlotState::Loaded).map(|s| texture_size(s.view.texture())).sum();
        let lightmap = if self.has_lightmap { texture_size(self.lm_view.texture()) } else { 0 };
        (slots, lightmap)
    }

    /// For screenshots and benchmarks.
    pub fn wait_for_textures(&mut self, timeout: Duration) -> bool {
        let t0 = Instant::now();
        while self.textures_pending() > 0 && t0.elapsed() < timeout {
            let Some(l) = self.loader.as_mut() else { break };
            if let Some(r) = l.recv_timeout(Duration::from_millis(20)) {
                self.accept_texture(r);
            }
        }
        self.tex_dirty = true;
        self.rebuild_texture_bindings();
        self.textures_pending() == 0
    }

    fn accept_texture(&mut self, r: crate::loader::Loaded) -> u64 {
        crate::activity::texture();
        let Some(slot) = self.slots.get(r.slot as usize) else {
            return 0;
        };
        if slot.path != r.path {
            return 0; // stale result from a previous scene
        }
        if self.car_skin_view.is_some() && self.car_skin_paths.contains(&slot.path) {
            return 0; // replaced by set_car_skin
        }
        let _ = r.load_time;
        match r.result {
            Ok(up) => {
                let bytes = up.bytes;
                let view = up.texture.create_view(&wgpu::TextureViewDescriptor::default());
                let s = &mut self.slots[r.slot as usize];
                s.view = view;
                s.state = SlotState::Loaded;
                for &(m, kind) in &s.aux_users {
                    if let Some(gm) = self.materials.get_mut(m as usize) {
                        set_aux(gm, kind, r.slot);
                    }
                }
                for &m in &s.users {
                    if let Some(gm) = self.materials.get_mut(m as usize) {
                        // drop the placeholder colour; dynamic materials keep theirs
                        if (m as usize) < self.scene_material_count {
                            gm.color = [1.0, 1.0, 1.0, 1.0];
                        }
                    }
                }
                self.tex_dirty = true;
                bytes
            }
            Err(e) => {
                let s = &mut self.slots[r.slot as usize];
                s.state = SlotState::Failed;
                s.error = Some(e.to_string());
                // The image may be a Bink video (`StadiumScreenArrow2x1`): the decode thread asks the source.
                if let Some(source) = self.source.clone() {
                    let path = s.path.clone();
                    let i = self.videos.request(&format!("tex:{path}"), crate::bink::VideoInput::Texture { source, path });
                    self.videos.entries[i].replaces = Some(r.slot);
                }
                0
            }
        }
    }

    /// Texture slot of a block skin picture, uploaded at once (small, a few per map); 0 if it cannot be decoded.
    fn skin_picture_slot(&mut self, path: &str, bytes: &[u8]) -> u32 {
        let key = format!("skin:{path}");
        if let Some(&s) = self.path_to_slot.get(&key) {
            return s;
        }
        let s = self.slots.len() as u32;
        if s >= self.caps.texture_slots {
            return 0;
        }
        #[cfg(feature = "pak")]
        let prepared = tmf_gbx::image::decode_image(bytes)
            .map_err(|e| e.to_string())
            .and_then(|i| prepare_for_gpu(crate::pak::convert(i), self.caps.bc, self.settings.texture_quality));
        #[cfg(not(feature = "pak"))]
        let prepared: Result<PreparedTexture, String> = Err(format!("{} bytes, no image decoder without `pak`", bytes.len()));
        let prepared = match prepared {
            Ok(p) => p,
            Err(e) => {
                eprintln!("Block skin {path}: {e}");
                return 0;
            }
        };
        let view = upload_texture(&self.device, &self.queue, &prepared, "tmf-render-block-skin").create_view(&Default::default());
        self.slots.push(Slot { path: key.clone(), state: SlotState::Loaded, view, users: Vec::new(), aux_users: Vec::new(), error: None });
        self.path_to_slot.insert(key, s);
        s
    }

    /// Takes finished video decodes and uploads the frame due now where it changed (12 or 30 times a second per
    /// video, not per rendered frame). Clock: [`Self::set_time`] if set, else seconds since the scene load.
    fn update_videos(&mut self) {
        if self.videos.entries.is_empty() {
            return;
        }
        self.videos.poll();
        let t = self.time.unwrap_or_else(|| self.videos.t0.elapsed().as_secs_f64());
        let mut ready = Vec::new();
        for (i, e) in self.videos.entries.iter_mut().enumerate() {
            let Some(pb) = e.playback.as_mut() else { continue };
            let (w, h) = (pb.video.header.width, pb.video.header.height);
            let Some(frame) = pb.update(t) else { continue };
            // Mips: the LED raster in the video flickers from afar without them.
            let mips = crate::texture::build_mips_rgba8(frame.to_vec(), w, h);
            match &e.texture {
                Some(tex) => write_rgba_mips(&self.queue, tex, w, h, &mips),
                None => {
                    let p = PreparedTexture { format: TexFormat::Rgba8, width: w, height: h, mips };
                    let tex = upload_texture(&self.device, &self.queue, &p, "tmf-render-bink");
                    ready.push((i, tex.create_view(&Default::default())));
                    e.texture = Some(tex);
                }
            }
        }
        if ready.is_empty() {
            return;
        }
        for (i, view) in ready {
            self.place_video(i, view);
        }
        self.tex_dirty = true;
        self.rebuild_texture_bindings();
    }

    /// Shows a video's first uploaded frame: in the slot it replaces, or in an own slot its skin materials switch to.
    fn place_video(&mut self, i: usize, view: wgpu::TextureView) {
        let replaces = self.videos.entries[i].replaces;
        let s = match replaces {
            Some(s) => s,
            None => {
                let s = self.slots.len() as u32;
                if s >= self.caps.texture_slots {
                    self.videos.entries[i].playback = None;
                    return;
                }
                self.slots.push(Slot {
                    path: self.videos.entries[i].key.clone(),
                    state: SlotState::Pending,
                    view: view.clone(),
                    users: Vec::new(),
                    aux_users: Vec::new(),
                    error: None,
                });
                s
            }
        };
        self.videos.entries[i].slot = s;
        let slot = &mut self.slots[s as usize];
        slot.view = view;
        slot.state = SlotState::Loaded;
        slot.error = None;
        let users: Vec<u32> = slot.users.iter().copied().chain(self.videos.entries[i].materials.iter().copied()).collect();
        for m in users {
            if (m as usize) < self.scene_material_count
                && let Some(gm) = self.materials.get_mut(m as usize)
            {
                gm.slot = if replaces.is_some() { gm.slot } else { s };
                gm.color = [1.0; 4];
            }
        }
    }

    /// For screenshots and benchmarks: waits until every requested video is decoded (or known not to be).
    pub fn wait_for_videos(&mut self, timeout: Duration) -> bool {
        let t0 = Instant::now();
        while self.videos.pending() && t0.elapsed() < timeout {
            self.videos.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        self.update_videos();
        !self.videos.pending()
    }

    fn pump_textures(&mut self) -> u64 {
        let mut bytes = 0u64;
        let budget = self.settings.upload_budget_bytes as u64;
        let start = Instant::now();
        // The loader threads upload; accepting costs a view (and without bindless a bind group).
        // The caps bound how many materials change per frame.
        while bytes < budget && (bytes == 0 || start.elapsed() < UPLOAD_TIME_BUDGET) {
            let Some(r) = self.loader.as_mut().and_then(Loader::try_recv) else {
                break;
            };
            bytes += self.accept_texture(r);
        }
        if self.tex_dirty
            && (self.textures_pending() == 0 || self.last_rebind.elapsed() >= REBIND_INTERVAL)
        {
            self.rebuild_texture_bindings();
        }
        bytes
    }

    fn rebuild_texture_bindings(&mut self) {
        if !self.tex_dirty {
            return;
        }
        crate::activity::bindings();
        self.tex_dirty = false;
        self.last_rebind = Instant::now();
        self.mat_bind_cache.clear();
        self.upload_materials();
        if self.caps.bindless {
            let cap = self.caps.texture_slots as usize;
            self.bound_views = self.slots.iter().take(cap).map(|s| s.view.clone()).collect();
            self.bind_texture_array();
        }
        self.drop_bundles();
    }

    /// The bindless bind group from `bound_views`, white past them. wgpu tracks every entry of it in every pass
    /// (1024 entries: 0.26 ms of `finish` a frame), so with partial binding it holds only a power of two that
    /// covers the slots; `render` grows it before a slot past the end can be drawn.
    fn bind_texture_array(&mut self) {
        let cap = self.caps.texture_slots as usize;
        let len = if self.device.features().contains(wgpu::Features::PARTIALLY_BOUND_BINDING_ARRAY) {
            self.slots.len().max(self.bound_views.len()).next_power_of_two().max(64).min(cap)
        } else {
            cap
        };
        let mut views: Vec<&wgpu::TextureView> = self.bound_views.iter().take(len).collect();
        views.resize(len, &self.white_view);
        self.bind_textures = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tmf-render-textures"),
            layout: &self.bgl1,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureViewArray(&views),
            }],
        }));
        self.bound_len = len;
        self.drop_bundles();
    }

    fn write_globals(&self, cam: &Camera, reflection: bool) {
        let e = &self.env;
        let in_g = if self.settings.linear_lighting {
            2.2
        } else {
            1.0
        };
        let out_g = match (self.settings.linear_lighting, linear_target(self.format)) {
            (false, true) => 2.2,
            (false, false) | (true, true) => 1.0,
            (true, false) => 1.0 / 2.2,
        };
        let c = |rgb: [f32; 3]| srgb_pow(rgb, in_g);
        let mut view_rot = cam.view;
        view_rot.w_axis = glam::Vec4::W;
        let proj = REVERSE_Z * cam.proj;
        // The sky and the water mirror keep the far plane ViewDistance cut (TMVS: the main camera's ZClip only).
        let sky_vp = REVERSE_Z * self.sky_proj * view_rot;
        let lights_on = self.lights_on();
        let (headlight_on, headlight_matrix) = match (&self.headlight, self.headlight_pose) {
            (Some(h), Some(pose)) if self.headlight_slot != 0 && (lights_on || !h.night_only) => {
                (true, (pose * h.local).inverse())
            }
            _ => (false, Mat4::IDENTITY),
        };
        let debug = match self.settings.debug_view {
            DebugView::None => 0,
            DebugView::Albedo => 1,
            DebugView::Lighting => 2,
            DebugView::MaterialClass | DebugView::Wireframe => 3,
            DebugView::MaterialId => 4,
            DebugView::TrackLightmap => 5,
            DebugView::LightingMap => 6,
            DebugView::LightingOcc => 7,
            DebugView::Ambient => 8,
            DebugView::Specular => 9,
            DebugView::Normal => 10,
        };
        let mut water = c(e.water_color);
        water[3] = e.water_alpha;
        let (blk_n, blk) = self.block_light_globals();
        let (imp, imp_spot_vp, imp_spot) = self.improved_globals();
        let (holes, hole_count) = portal::holes(self.portals.as_ref(), cam.position);
        let g = Globals {
            view_proj: (proj * cam.view).to_cols_array_2d(),
            sky_view_proj: sky_vp.to_cols_array_2d(),
            inv_sky_view_proj: sky_vp.inverse().to_cols_array_2d(),
            cam_pos: cam.position.extend(1.0).to_array(),
            sun_dir: e.sun_dir.normalize().extend(0.0).to_array(),
            sun_color: c(e.sun_color),
            ambient_sky: c(e.ambient_sky),
            ambient_ground: c(e.ambient_ground),
            fog_color: c(e.fog_color),
            fog: [
                e.fog_start,
                e.fog_end,
                e.fog_max,
                if self.settings.fog { 1.0 } else { 0.0 },
            ],
            sky_zenith: c(e.sky_zenith),
            sky_horizon: c(e.sky_horizon),
            water,
            params: [
                match self.lm_encoding {
                    LightmapEncoding::Rgb { scale } => scale,
                    LightmapEncoding::AmbientSun { .. } => e.lightmap_intensity,
                },
                0.0,
                in_g,
                out_g,
            ],
            lm: match self.lm_encoding {
                LightmapEncoding::Rgb { .. } => [0.0; 4],
                LightmapEncoding::AmbientSun {
                    amb_min,
                    amb_max,
                    dir_scale,
                } => [amb_min, amb_max, dir_scale, 1.0],
            },
            modes: [
                debug,
                u32::from(self.settings.lightmap && self.has_lightmap),
                u32::from(self.env_loaded),
                self.debug_features,
            ],
            sky_grad: e.sky_gradient.map_or([[0.0; 4]; tmf_mood::SKY_ROWS], |rows| {
                rows.map(|r| {
                    let mut o = c([r[0], r[1], r[2]]);
                    o[3] = r[3];
                    o
                })
            }),
            sky: [
                if self.sun.is_some() && self.debug_features & 512 == 0 { 0.0 } else { e.flare_deg.to_radians() },
                if e.sky_gradient.is_some() { 1.0 } else { 0.0 },
                if e.light_is_moon { 1.0 } else { 0.0 },
                self.dome_height,
            ],
            refl_view_proj: (REVERSE_Z * self.sky_proj * cam.view * mirror_y(self.water_level.unwrap_or(0.0)))
                .to_cols_array_2d(),
            wave: [
                self.water_level.unwrap_or(0.0),
                (self.time.unwrap_or_else(|| self.clock.elapsed().as_secs_f64()) % 10_000.0) as f32,
                if reflection { 1.0 } else { 0.0 },
                match self.start_lights {
                    StartLights::Off => 0.0,
                    StartLights::Red => 1.0,
                    StartLights::Yellow => 2.0,
                    StartLights::Green => 3.0,
                },
            ],
            clouds_min: c(e.clouds_min),
            clouds_max: c(e.clouds_max),
            shadow_view_proj: self.shadow_vp.unwrap_or(Mat4::IDENTITY).to_cols_array_2d(),
            shadow: [
                f32::from(u8::from(self.shadow_vp.is_some())),
                SHADOW_IN_SHADER_RGB,
                SHADOW_SOFT / (2.0 * SHADOW_EXTENT),
                SHADOW_TLIGHT,
            ],
            shadow_view_proj1: self.shadow_vp_far.unwrap_or(Mat4::IDENTITY).to_cols_array_2d(),
            shadow1: [
                f32::from(u8::from(self.shadow_vp_far.is_some())),
                SHADOW_SOFT / (2.0 * SHADOW_FAR_EXTENT),
                match self.quality.shadows {
                    QualityLevel::High => 2.0,
                    QualityLevel::Medium => 1.0,
                    _ => 0.0,
                },
                SHADOW_PENUMBRA,
            ],
            shadow2: [SHADOW_EXTENT, SHADOW_FAR_EXTENT, SHADOW_DEPTH_RANGE, SHADOW_PENUMBRA_MAX],
            dbl_sided: {
                let d = c(e.dbl_sided);
                [d[0], d[1], d[2], 0.0]
            },
            clouds_gain: {
                let d = e.clouds_gain;
                [d[0], d[1], d[2], self.cloud_shift]
            },
            prelight: [e.prelight[0], e.prelight[1], e.vlit_ambient_gain, e.light_gain],
            proj_world_to_light: headlight_matrix.to_cols_array_2d(),
            proj: [
                f32::from(u8::from(headlight_on)),
                self.headlight_slot as f32,
                self.headlight.as_ref().map_or(1.0, |h| h.range),
                0.0,
            ],
            proj_tan: self
                .headlight
                .as_ref()
                .map_or([1.0, 1.0, 1.0, 0.0], |h| [h.tan[0], h.tan[1], h.fade_start, 0.0]),
            proj_color: self
                .headlight
                .as_ref()
                .map_or([0.0; 4], |h| [h.color[0], h.color[1], h.color[2], 0.0]),
            grass_lm: self.grass_lm,
            shadow_view_proj2: self.shadow_vp_static.unwrap_or(Mat4::IDENTITY).to_cols_array_2d(),
            shadow3: [
                f32::from(u8::from(self.shadow_vp_static.is_some())),
                // Four corner taps like the original's SoftShadow; over a lightmap (without the fine cascade) one texel
                // apart: a single tap left stair-stepped bands on the StadiumA1 start block.
                if self.has_lightmap && self.settings.lightmap { 1.0 } else { 0.5 } / self.shadow.size as f32,
                STATIC_SHADOW_EXTENT,
                2.5 * STATIC_SHADOW_EXTENT / self.shadow.size as f32,
            ],
            amb_cube: e.vlit_ambient.map_or([[0.0; 4]; 6], |a| a.cube.map(|c| [c[0], c[1], c[2], 0.0])),
            amb_grad: e.vlit_ambient.map_or([[0.0; 4]; 17], |a| a.grad.map(|c| [c[0], c[1], c[2], 0.0])),
            amb_shade: e.vlit_ambient.map_or([0.0; 4], |a| {
                [1.0, a.shade_min_y, 1.0 / (a.shade_max_y - a.shade_min_y).max(1e-3), 0.0]
            }),
            shadow_box: self.shadow_box.0,
            shadow4: [
                self.shadow_box.1,
                f32::from(u8::from(self.fine.vp.is_some())),
                (self.shadow.layers.len() - 1) as f32,
                2.5 * self.fine.half.max_element() / self.shadow.size as f32,
            ],
            car_lfm: [self.car_lfm, f32::from(u8::from(self.car_lfm_on())), 0.0, 0.0],
            blk_n,
            blk,
            imp,
            imp_spot_vp,
            imp_spot,
            tmvs: self.tmvs_engine_globals(),
            ghost_tint: self.ghost_tint().unwrap_or_default(),
            scale: self.scale_globals(),
            car_lamp_n: [self.car_lamps.len() as f32, hole_count as f32, 0.0, 0.0],
            car_lamp_vp: std::array::from_fn(|k| self.car_lamps.get(k).map_or([[0.0; 4]; 4], |l| l.view_proj.to_cols_array_2d())),
            car_lamp: std::array::from_fn(|k| self.car_lamps.get(k).map_or([0.0; 4], |l| l.pos.extend(l.dark).to_array())),
            shadow5: [
                self.shadow_vp_wide.map_or(0.0, |_| (self.shadow_layers() - 2) as f32),
                self.shadow_vp_wide.map_or(0.0, |(_, e)| 2.5 * e / self.shadow.size as f32),
                f32::from(u8::from(self.has_lightmap && self.settings.lightmap && self.fine.vp.is_some())),
                0.0,
            ],
            shadow_view_projw: self.shadow_vp_wide.map_or(Mat4::IDENTITY, |(vp, _)| vp).to_cols_array_2d(),
            shadow_view_proj3: self.fine.vp.unwrap_or(Mat4::IDENTITY).to_cols_array_2d(),
            free: [
                f32::from(u8::from(self.free_light.is_some())),
                f32::from(u8::from(self.free_light.as_ref().is_some_and(|f| f.sun_cosine))),
                self.reflection.as_ref().map_or(0.0, |r| r.game_level),
                0.0,
            ],
            free_rows: self.free_rows,
            holes,
            sea: self.sea_globals(),
            under: self.under.map_or([0.0; 4], |u| u.plane.extend(1.0).to_array()),
            sea_fog: e.water_fog.map_or([[0.0; 4]; crate::env::WATER_FOG_ROWS], |f| {
                f.map(|r| {
                    let k = c([r[0], r[1], r[2]]);
                    [k[0], k[1], k[2], r[3]]
                })
            }),
        };
        self.queue
            .write_buffer(&self.globals_buf, 0, bytemuck::bytes_of(&g));
        // The light maps' passes have their own size.
        let g = Globals { scale: fsr::FULL_SCALE, ..g };
        for (l, buf) in self.car_lamps.iter().zip(&self.lamp_globals) {
            let mut lamp_g = g;
            lamp_g.shadow_view_proj = l.view_proj.to_cols_array_2d();
            self.queue.write_buffer(buf, 0, bytemuck::bytes_of(&lamp_g));
        }
        if let Some(far) = self.shadow_vp_far {
            let mut far_g = g;
            far_g.shadow_view_proj = far.to_cols_array_2d();
            self.queue
                .write_buffer(&self.globals_far_buf, 0, bytemuck::bytes_of(&far_g));
        }
        if self.static_shadow_redraw && let Some(vp) = self.shadow_vp_static {
            let mut st_g = g;
            st_g.shadow_view_proj = vp.to_cols_array_2d();
            self.queue
                .write_buffer(&self.globals_static_buf, 0, bytemuck::bytes_of(&st_g));
        }
        if self.wide_shadow_redraw && let Some((vp, _)) = self.shadow_vp_wide {
            let mut w_g = g;
            w_g.shadow_view_proj = vp.to_cols_array_2d();
            self.queue
                .write_buffer(&self.globals_wide_buf, 0, bytemuck::bytes_of(&w_g));
        }
        if self.fine.redraw && let Some(vp) = self.fine.vp {
            let mut fine_g = g;
            fine_g.shadow_view_proj = vp.to_cols_array_2d();
            self.queue.write_buffer(&self.globals_fine_buf, 0, bytemuck::bytes_of(&fine_g));
        }
        if let Some(c) = self.casters.as_ref().filter(|_| self.casters_on) {
            for k in [crate::casters::NEAR, crate::casters::FAR].into_iter().filter(|&k| c.redraw[k]) {
                let mut cg = g;
                cg.shadow_view_proj = c.clip(k).to_cols_array_2d();
                self.queue.write_buffer(&c.globals[k], 0, bytemuck::bytes_of(&cg));
            }
        }
        if self.spot_redraw {
            for (k, &(_, vp)) in self.spots.iter().enumerate() {
                let mut sp_g = g;
                sp_g.shadow_view_proj = vp.to_cols_array_2d();
                self.queue.write_buffer(&self.spot_globals[k], 0, bytemuck::bytes_of(&sp_g));
            }
        }
    }

    /// Visible groups of a class that reach above (`above`) or below the water level.
    /// Visible groups of `c` that reach the given side of the water level, as (wholly on that side, the rest), each
    /// in draw order. Only opaque (and, below, underwater) groups count as wholly on one side: their materials have no
    /// alpha test, so the solid pipelines without discard draw them exactly like the general ones. Switch 2097152:
    /// everything in the rest.
    fn water_side(&self, c: MaterialClass, above: bool) -> (Vec<u32>, Vec<u32>) {
        let level = self.water_level.unwrap_or(0.0);
        let list = &self.visible[class_slot(c)];
        if c == MaterialClass::Sky {
            return (Vec::new(), list.clone());
        }
        if above && c == MaterialClass::AlphaTest {
            // The scenery cut-outs take the place of the solid part (`reflect_cut`).
            let reaches = |gi: &u32| self.groups[*gi as usize].center.y + self.groups[*gi as usize].radius > level;
            return list.iter().copied().filter(reaches).partition(|&gi| self.groups[gi as usize].shading & SHADING_CUT != 0);
        }
        let solid_class = c == MaterialClass::Opaque || (!above && c == MaterialClass::Underwater);
        let split = solid_class && self.debug_features & 2097152 == 0;
        let (mut solid, mut rest) = (Vec::new(), Vec::new());
        for &gi in list {
            let g = &self.groups[gi as usize];
            // The original's mirror takes the scenery cut-outs (visible id `Reflected`), its refraction does not (`Refracted`).
            if g.shading & SHADING_CUT != 0 {
                continue;
            }
            let (reaches, wholly) = if above {
                (g.center.y + g.radius > level, g.center.y - g.radius > level)
            } else {
                (g.center.y - g.radius < level, g.center.y + g.radius < level)
            };
            if !reaches {
                continue;
            }
            if split && wholly { solid.push(gi) } else { rest.push(gi) }
        }
        (solid, rest)
    }

    /// One `WATER_LISTS` entry: the groups wholly on its side with `pipes[0]`, then the rest with `pipes[1]`.
    #[allow(clippy::too_many_arguments)]
    fn encode_water_list(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        bind0: &wgpu::BindGroup,
        mode: DrawMode,
        k: usize,
        fixed_runs: &[(u64, u32); FIXED_LISTS],
        pipes: [Option<&wgpu::RenderPipeline>; 2],
        st: &mut FrameStats,
    ) {
        let (c, above) = WATER_LISTS[k];
        if mode == DrawMode::Indirect {
            for (part, p) in pipes.into_iter().enumerate().filter_map(|(part, p)| Some((part, p?))) {
                self.encode_fixed_indirect(pass, bind0, fixed_runs[2 * k + part], p, st);
            }
        } else {
            let (solid, rest) = self.water_side(c, above);
            for (list, p) in [(&solid, pipes[0]), (&rest, pipes[1])].into_iter().filter(|(_, p)| p.is_some()) {
                self.encode_list_in(pass, bind0, c, list, st, p);
            }
        }
    }

    /// Part of the refraction target the water can read: `fs_water` samples it along the view direction bent by up to
    /// `REFRAC_PERTUB` times the slope of the waves (plus the bilinear footprint), so texels outside the screen bounds of the
    /// visible water groups are never read. `None`: the whole target (a group reaches behind the camera).
    /// Switch 1048576: whole target.
    fn refraction_rect(&self, cam: &Camera, size: (u32, u32)) -> Option<[u32; 4]> {
        if self.debug_features & 1048576 != 0 || self.dyn_water.on {
            return None;
        }
        let vp = cam.proj * cam.view;
        let (mut lo, mut hi) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
        for &gi in &self.visible[class_slot(MaterialClass::Water)] {
            let g = &self.groups[gi as usize];
            for k in 0..8 {
                let corner = g.center
                    + g.radius * Vec3::new([-1.0, 1.0][k & 1], [-1.0, 1.0][(k >> 1) & 1], [-1.0, 1.0][(k >> 2) & 1]);
                let c = vp * corner.extend(1.0);
                if c.w <= 1e-3 {
                    return None;
                }
                let uv = Vec2::new(0.5 + 0.5 * c.x / c.w, 0.5 - 0.5 * c.y / c.w);
                lo = lo.min(uv);
                hi = hi.max(uv);
            }
        }
        let dims = Vec2::new(size.0 as f32, size.1 as f32);
        let margin = Vec2::new(cam.proj.x_axis.x, cam.proj.y_axis.y).abs() * 0.05 + 2.0 / dims;
        let lo = ((lo - margin).max(Vec2::ZERO) * dims).floor();
        let hi = ((hi + margin).min(Vec2::ONE) * dims).ceil();
        if hi.x <= lo.x || hi.y <= lo.y {
            return Some([0, 0, 1, 1]);
        }
        Some([lo.x as u32, lo.y as u32, (hi.x - lo.x) as u32, (hi.y - lo.y) as u32])
    }

    /// Whether a visible water group samples the refraction target: Multi-Y seas use a fixed deep colour and flat
    /// lakes no refraction (`fs_water`), so for them the pass is skipped and the stale target is never read.
    /// Switch 0x8000000 draws it anyway.
    fn water_reads_refraction(&self) -> bool {
        self.debug_features & 0x8000000 != 0
            || self.dyn_water.on && self.dyn_water.refracts
            || self.visible[class_slot(MaterialClass::Water)].iter().any(|&gi| {
                let g = &self.groups[gi as usize];
                self.instances[g.first_instance as usize..(g.first_instance + g.count) as usize]
                    .iter()
                    .any(|i| self.materials.get(i.misc[0] as usize).is_none_or(|m| m.flags & NO_REFRACTION == 0))
            })
    }

    /// Shader quality below High draws the sea like `SeaTransPC2` (no bump map; Island, Bay, Coast and Stadium ship
    /// that level). The lower levels `SeaPC1`/`SeaPC0` are fixed-function stages that are not decoded, so Low and Off
    /// use PC2 as well. Rally and Speed seas have no PC2 shader (only `SeaTransPC2_4`/PC3) and stay as they are.
    fn sea_pc2(&self) -> bool {
        self.quality.shader_quality < QualityLevel::High
            && !self.mood.as_ref().is_some_and(|m| {
                m.environment.eq_ignore_ascii_case("Rally") || m.environment.eq_ignore_ascii_case("Speed")
            })
    }

    /// The groups go through `multi_draw_indexed_indirect` (not on Qualcomm, see `Caps::indirect_first_instance`).
    fn indirect_draws(&self) -> bool {
        self.settings.draw_mode == DrawMode::Indirect && self.caps.bindless && self.caps.indirect_first_instance
    }

    fn is_blades(&self, g: &DrawGroup) -> bool {
        self.instances.get(g.first_instance as usize).is_some_and(|i| i.misc[3] & INSTANCE_FENCE != 0)
    }

    fn plan(&mut self, cam: &Camera) {
        for v in &mut self.visible {
            v.clear();
        }
        let frustum = Frustum::from_view_proj(cam.proj * cam.view);
        let cull = self.settings.frustum_culling;
        for (i, g) in self.groups.iter().enumerate() {
            if g.class != MaterialClass::Sky && cull && !frustum.sphere_visible(g.center, g.radius)
            {
                continue;
            }
            // Switch 0x40000000 draws them anyway (same image).
            if self.debug_features & 0x4000_0000 == 0 && self.is_blades(g) && crate::improved::blades_collapsed(g.center, g.radius, cam.position) {
                continue;
            }
            self.visible[class_slot(g.class)].push(i as u32);
        }
        if self.horizon_hidden() {
            for v in &mut self.visible {
                v.retain(|gi| !self.horizon_groups.contains(gi));
            }
        }
        for c in [MaterialClass::Opaque, MaterialClass::AlphaTest] {
            front_to_back(&self.groups, &mut self.visible[class_slot(c)], cam.position);
        }
        for c in [MaterialClass::Water, MaterialClass::AlphaBlend] {
            back_to_front(&self.groups, &mut self.visible[class_slot(c)], cam.position);
        }
    }

    fn build_bundles(&self) -> Bundles {
        let mut list = Vec::new();
        let mut draws = 0;
        for class in [
            MaterialClass::Opaque,
            MaterialClass::AlphaTest,
            MaterialClass::Decal,
        ] {
            let mut enc =
                self.device
                    .create_render_bundle_encoder(&wgpu::RenderBundleEncoderDescriptor {
                        label: Some("tmf-render-bundle"),
                        color_formats: &[Some(self.format)],
                        depth_stencil: Some(wgpu::RenderBundleDepthStencil {
                            format: DEPTH_FORMAT,
                            depth_read_only: false,
                            stencil_read_only: true,
                        }),
                        sample_count: self.caps.samples,
                        multiview: None,
                    });
            let all: Vec<u32> = self
                .groups
                .iter()
                .enumerate()
                .filter(|(_, g)| g.class == class)
                .map(|(i, _)| i as u32)
                .collect();
            let mut st = FrameStats::default();
            self.encode_list(&mut enc, class, &all, &mut st, None);
            draws += st.draw_calls;
            list.push(enc.finish(&wgpu::RenderBundleDescriptor {
                label: Some("tmf-render-bundle"),
            }));
        }
        Bundles { list, draws }
    }

    fn encode_list<'a, E: RenderEncoder<'a>>(
        &self,
        enc: &mut E,
        class: MaterialClass,
        list: &[u32],
        st: &mut FrameStats,
        pipeline: Option<&wgpu::RenderPipeline>,
    ) {
        self.encode_list_in(enc, &self.bind0, class, list, st, pipeline);
    }

    fn encode_list_in<'a, E: RenderEncoder<'a>>(
        &self,
        enc: &mut E,
        bind0: &wgpu::BindGroup,
        class: MaterialClass,
        list: &[u32],
        st: &mut FrameStats,
        pipeline: Option<&wgpu::RenderPipeline>,
    ) {
        if list.is_empty() {
            return;
        }
        if class == MaterialClass::AlphaTest && pipeline.is_none() {
            let (cut, rest): (Vec<u32>, Vec<u32>) = list.iter().copied().partition(|&gi| self.groups[gi as usize].shading & SHADING_CUT != 0);
            if !cut.is_empty() {
                self.encode_list_in(enc, bind0, class, &rest, st, None);
                for side in [0, SHADING_ONE_SIDED] {
                    let part: Vec<u32> = cut.iter().copied().filter(|&gi| self.groups[gi as usize].shading & SHADING_ONE_SIDED == side).collect();
                    self.encode_list_in(enc, bind0, class, &part, st, Some(&self.pipes.cut_depth[usize::from(side != 0)]));
                }
                for side in [0, SHADING_ONE_SIDED] {
                    let part: Vec<u32> = cut.iter().copied().filter(|&gi| self.groups[gi as usize].shading & SHADING_ONE_SIDED == side).collect();
                    self.encode_list_in(enc, bind0, class, &part, st, Some(&self.pipes.cut_color[usize::from(side != 0)]));
                }
                return;
            }
        }
        enc.set_bind_group(0, Some(bind0), &[]);
        enc.set_vertex_buffer(0, Some(self.vbuf.slice(..)));
        enc.set_vertex_buffer(1, Some(self.inst_buf.slice(..)));
        enc.set_vertex_buffer(2, Some(self.light_mask_buf.slice(..)));
        enc.set_index_buffer(self.ibuf.slice(..), wgpu::IndexFormat::Uint32);
        let mut cur_slot = u32::MAX;
        let mut cur_shading = u32::MAX;
        for &gi in list {
            let g = &self.groups[gi as usize];
            if g.shading != cur_shading && (pipeline.is_none() || cur_shading == u32::MAX) {
                enc.set_pipeline(pipeline.unwrap_or_else(|| self.pipes.for_class(class, g.shading)));
                cur_shading = g.shading;
                st.pipeline_switches += 1;
            }
            // Without bindless `slot` is the group's material (`build_groups` key).
            let slot = if self.caps.bindless { 0 } else { g.slot };
            if slot != cur_slot {
                enc.set_bind_group(1, Some(self.mat_bind(Some(slot))), &[]);
                cur_slot = slot;
                st.bind_group_switches += 1;
            }
            let r = self.ranges[g.mesh as usize];
            enc.draw_indexed(
                r.first_index..r.first_index + r.index_count,
                r.base_vertex,
                g.first_instance..g.first_instance + g.count,
            );
            st.draw_calls += 1;
            st.triangles += u64::from(g.count) * u64::from(r.index_count / 3);
        }
    }

    /// `target` must match the format from `new` and the size from `resize`. Writes uniforms via
    /// the queue, so call exactly once per submit.
    pub fn render(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        camera: &Camera,
        dynamic: &[DynamicObject],
    ) {
        self.render_scaled(encoder, target, camera, dynamic);
        self.encode_media_overlays(encoder, target);
    }

    /// The 3D image at `size` (`target` has it).
    fn render_scene(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        camera: &Camera,
        dynamic: &[DynamicObject],
    ) {
        let jittered;
        let camera = match self.taa_jitter() {
            Some(j) => {
                jittered = Camera { proj: jitter_proj(camera.proj, j), ..*camera };
                &jittered
            }
            None => camera,
        };
        self.sky_proj = camera.proj;
        let limited;
        let camera = match self.view_distance() {
            Some(far) => {
                limited = Camera { proj: limit_far(camera.proj, far), ..*camera };
                &limited
            }
            None => camera,
        };
        let cut;
        let camera = match self.nested {
            Some(n) => {
                cut = Camera { proj: portal::oblique(camera.proj, camera.view, n.plane), ..*camera };
                &cut
            }
            None => camera,
        };
        if let (Some(t), Some(step), true) = (self.time, self.time_step, self.time_rendered) {
            self.time = Some(t + step);
        }
        self.time_rendered = true;
        if let Some(t) = &mut self.timing {
            t.collect(&self.device);
        }
        self.upload_dynamic();
        if !self.skip_frame_updates {
            self.update_tweens();
            self.update_linked();
        }
        self.update_night();
        self.update_clouds(camera);
        self.sun_occ.collect(&self.device);
        self.update_sun(camera);
        self.update_lamps(camera);
        self.update_spots(camera);
        let uploaded = self.pump_textures();
        self.update_videos();
        self.sync_dyn_water(dynamic);
        self.update_reflection();
        self.update_texture_filtering();
        if self.caps.bindless && self.bound_len != usize::MAX && self.slots.len() > self.bound_len {
            self.bind_texture_array();
        }
        self.plan(camera);
        let wire = self.settings.debug_view == DebugView::Wireframe && self.pipes.wire.is_some();
        self.under = self.under_water(camera).filter(|_| !wire && self.debug_features & 64 == 0);
        let reflection = self.reflection.is_some()
            && !wire
            && self.debug_features & 64 == 0
            && (self.dyn_water.on || self.under.is_some() || !self.visible[class_slot(MaterialClass::Water)].is_empty());
        let roles = self.shadow_roles.clone();
        let car = |i: usize| ShadowRoles::role(roles.as_ref(), i) == ROLE_CAR;
        // The car casts: the first opaque, untinted dynamic object (of the car role) is the focus.
        let focus = dynamic.iter().enumerate().find(|&(i, o)| {
            car(i)
                && o.tint[3] >= 1.0
                && self.dyn_meshes.get(o.mesh.0 as usize).is_some_and(|dm| {
                    !self.dyn_materials[dm.material as usize].class.is_transparent()
                })
        }).map(|(_, o)| o);
        // Skipped when neither the car nor the ground its shadow can reach is on screen.
        self.shadow_focus = focus.map_or(Vec3::ZERO, |o| o.transform.w_axis.truncate());
        if let Some(p) = focus.map(|o| o.transform.w_axis.truncate()).filter(|_| self.car_lfm_on())
            && !(p.distance_squared(self.car_lfm_at) <= 1e-4)
        {
            self.car_lfm = crate::light_from_map::day_scale(self.lfm.red_below(p));
            self.car_lfm_at = p;
        }
        self.shadow_vp = focus
            .filter(|_| self.shadows_on && self.light_casts() && !wire && self.debug_features & 256 == 0)
            .filter(|_| {
                let (c, r) = shadow_reach(self.env.sun_dir, self.shadow_focus);
                Frustum::from_view_proj(camera.proj * camera.view).sphere_visible(c, r)
            })
            .and_then(|_| shadow_view_proj(self.env.sun_dir, self.shadow_focus, SHADOW_EXTENT, self.shadow.size));
        let at = focus.map(|o| o.transform.w_axis.truncate());
        self.update_car_lamps(at, wire);
        // Other cars (ghosts, opponents) beyond the near box get their shadows from the far cascade.
        self.shadow_vp_far = self
            .shadow_vp
            .filter(|_| self.car_lamps.is_empty())
            .filter(|_| self.quality.shadows >= QualityLevel::Medium)
            .filter(|_| {
                dynamic.iter().enumerate().any(|(i, o)| {
                    let d = o.transform.w_axis.truncate().distance(self.shadow_focus);
                    car(i) && d > SHADOW_EXTENT && d <= SHADOW_FAR_EXTENT && (o.mesh.0 as usize) < self.dyn_meshes.len()
                })
            })
            .and_then(|_| shadow_view_proj(self.env.sun_dir, self.shadow_focus, SHADOW_FAR_EXTENT, self.shadow.size));
        // Profiling switch 32768: no caster bounds (every receiver in the near box runs the filter).
        self.shadow_box = self.shadow_vp.filter(|_| self.debug_features & 32768 == 0).map_or(([-1.0, -1.0, 2.0, 2.0], -1.0), |vp| {
            let grow = (SHADOW_PENUMBRA_MAX / (2.0 * SHADOW_EXTENT))
                .max(3.0 * SHADOW_SOFT / (2.0 * SHADOW_EXTENT))
                + 2.0 / self.shadow.size as f32;
            caster_bounds(
                vp,
                dynamic
                    .iter()
                    .enumerate()
                    .filter(|&(i, o)| car(i) && o.transform.w_axis.truncate().distance(self.shadow_focus) <= SHADOW_EXTENT)
                    .filter_map(|(_, o)| self.dyn_meshes.get(o.mesh.0 as usize).map(|dm| (o.transform, dm.range.lo, dm.range.hi))),
                grow,
            )
        });
        self.update_static_shadow(camera, wire);
        self.update_casters(camera, wire);
        let map_key = ShadowRoles::map_key(roles.as_ref(), dynamic);
        if map_key != self.map_shadow_key {
            self.map_shadow_key = map_key;
            self.static_shadow_redraw |= self.shadow_vp_static.is_some();
            self.wide_shadow_redraw |= self.shadow_vp_wide.is_some();
            self.fine.redraw |= self.fine.vp.is_some();
        }
        self.update_block_lights(camera.position);
        self.write_globals(camera, reflection);
        self.sprites.set_camera(&self.queue, &camera.view);

        self.dyn_scratch.clear();
        self.dyn_draws.clear();
        // A tint alpha below 1 on an opaque material (ghost car) blends with the tint alpha only:
        // the texture alpha of opaque materials is gloss, not coverage.
        // Own-ghost parts are all blended whatever their material; those of opaque materials keep the alpha-from-tint
        // bit, which also keeps their shadow as before.
        let glass = self.ghost_glass.clone();
        let class_of = |i: usize, o: &DynamicObject, c: MaterialClass| {
            let from_tint = if o.tint[3] < 1.0 && !c.is_transparent() { INSTANCE_ALPHA_FROM_TINT } else { 0 };
            if glass.contains(&i) {
                (MaterialClass::AlphaBlend, INSTANCE_GHOST_GLASS | if c.is_transparent() { 0 } else { INSTANCE_ALPHA_FROM_TINT })
            } else if from_tint != 0 {
                (MaterialClass::AlphaBlend, from_tint)
            } else {
                (c, 0)
            }
        };
        self.dyn_roles.clear();
        let eye = camera.position;
        let tinted = if self.ghost_tint().is_some() { self.ghost_cars.clone() } else { 0..0 };
        let mut sorted: Vec<(&DynamicObject, MaterialClass, u32, u8, bool, Option<Vec4>)> = dynamic
            .iter()
            .enumerate()
            .filter(|(_, o)| (o.mesh.0 as usize) < self.dyn_meshes.len())
            .map(|(i, o)| {
                let dm = &self.dyn_meshes[o.mesh.0 as usize];
                let (c, flags) = class_of(i, o, self.dyn_materials[dm.material as usize].class);
                let cut = self.cuts.iter().find(|(r, _)| r.contains(&i)).map(|(_, plane)| *plane);
                (o, c, flags, ShadowRoles::role(roles.as_ref(), i), tinted.contains(&i), cut)
            })
            .collect();
        // Own-ghost parts last, far to near (the original sorts each blended part by depth); the others keep their order.
        sorted.sort_by_key(|(o, c, flags, ..)| {
            let glass = flags & INSTANCE_GHOST_GLASS != 0;
            let far_first = if glass { u32::MAX - o.transform.w_axis.truncate().distance(eye).to_bits() } else { 0 };
            (glass, far_first, o.mesh.0, *c)
        });
        for (o, class, flags, role, tint, cut) in sorted {
            self.dyn_roles.push(role);
            let dm = &self.dyn_meshes[o.mesh.0 as usize];
            let table = (self.scene_material_count + dm.material as usize) as u32;
            let first = self.dyn_scratch.len() as u32;
            let mut inst =
                GpuInstance::new(o.transform, [0.0; 4], table, class, pack_rgba8(o.tint));
            inst.misc[3] = flags;
            if let Some(plane) = cut {
                (inst.lm, inst.misc[3]) = (plane.to_array(), flags | INSTANCE_CUT);
            }
            self.dyn_scratch.push(inst);
            let glass = flags & INSTANCE_GHOST_GLASS != 0;
            match self.dyn_draws.last() {
                Some(d) if d.0 == o.mesh.0 && d.2 == class && d.3 == glass && d.4 == tint => {}
                _ => self.dyn_draws.push((o.mesh.0, first, class, glass, tint)),
            }
        }
        let need = (self.dyn_scratch.len() * std::mem::size_of::<GpuInstance>()) as u64;
        if need > self.dyn_inst_buf.size() {
            self.dyn_inst_buf = empty_buffer(
                &self.device,
                "tmf-render-dyn-instances",
                need.next_power_of_two(),
                wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            );
            let n = self.dyn_inst_buf.size() as usize / std::mem::size_of::<GpuInstance>();
            self.dyn_mask_buf = all_lights_buffer(&self.device, n);
        }
        if !self.dyn_scratch.is_empty() {
            self.queue.write_buffer(
                &self.dyn_inst_buf,
                0,
                bytemuck::cast_slice(&self.dyn_scratch),
            );
        }

        // Render bundles are recorded for the frame's format; the float scene draws without them.
        let game_hdr = !wire && self.game_hdr_wanted();
        let tag = !wire && self.tag_wanted();
        let chain_main = game_hdr || tag;
        let mode = match self.settings.draw_mode {
            DrawMode::Indirect if self.indirect_draws() && !wire => DrawMode::Indirect,
            DrawMode::Bundles if chain_main && self.indirect_draws() => DrawMode::Indirect,
            DrawMode::Bundles if !wire && !chain_main => DrawMode::Bundles,
            _ => DrawMode::Direct,
        };
        if mode == DrawMode::Bundles && self.bundles.is_none() {
            self.bundles = Some(self.build_bundles());
        }
        // Measured at 2560x1440, MSAA 8 (GTX 1080 Ti): the pre-pass saves 0.06 to 0.16 ms on Stadium, whose block
        // shading is the most expensive per fragment, and costs up to 0.17 ms elsewhere (CoastA1), so Stadium only.
        let prepass = self.pipes.prepass.is_some()
            && !wire
            && mode != DrawMode::Bundles
            && self.debug_features & 0x4000000 == 0
            && self.mood.as_ref().is_some_and(|m| m.environment.eq_ignore_ascii_case("Stadium"));
        // indirect args for all visible groups; per class runs of one shading model
        // (byte offset, count, shading)
        let mut class_ranges: [Vec<(u64, u32, u32)>; 8] = Default::default();
        // (byte offset, count) of the fixed-pipeline lists, see `WATER_LISTS` and `FIXED_STATIC`
        let mut fixed_runs = [(0u64, 0u32); FIXED_LISTS];
        if mode == DrawMode::Indirect {
            self.indirect_scratch.clear();
            for c in MaterialClass::ALL {
                let runs = &mut class_ranges[class_slot(c)];
                for &gi in &self.visible[class_slot(c)] {
                    let g = &self.groups[gi as usize];
                    let r = self.ranges[g.mesh as usize];
                    let at = self.indirect_scratch.len();
                    match runs.last_mut() {
                        Some(run) if run.2 == g.shading => run.1 += 1,
                        _ => runs.push(((at * 20) as u64, 1, g.shading)),
                    }
                    self.indirect_scratch.push(IndirectArgs {
                        index_count: r.index_count,
                        instance_count: g.count,
                        first_index: r.first_index,
                        base_vertex: r.base_vertex,
                        first_instance: g.first_instance,
                    });
                }
            }
            // Passes with one pipeline per list draw the same groups in the same order with one call
            // per list (Island: about 1 800 direct draws of the water passes, 0.6 ms of recording).
            let mut lists: [Vec<u32>; FIXED_LISTS] = Default::default();
            if reflection {
                for (k, (c, above)) in WATER_LISTS.into_iter().enumerate() {
                    (lists[2 * k], lists[2 * k + 1]) = self.water_side(c, above);
                }
            }
            if self.static_shadow_redraw && let Some(vp) = self.shadow_vp_static {
                [lists[FIXED_STATIC], lists[FIXED_STATIC + 1]] = self.static_shadow_lists(vp);
            }
            for (k, list) in lists.iter().enumerate() {
                fixed_runs[k] = ((self.indirect_scratch.len() * 20) as u64, list.len() as u32);
                for &gi in list {
                    let g = &self.groups[gi as usize];
                    let r = self.ranges[g.mesh as usize];
                    self.indirect_scratch.push(IndirectArgs {
                        index_count: r.index_count,
                        instance_count: g.count,
                        first_index: r.first_index,
                        base_vertex: r.base_vertex,
                        first_instance: g.first_instance,
                    });
                }
            }
            if self.indirect_scratch.len() > self.indirect_cap {
                self.indirect_cap = self.indirect_scratch.len().next_power_of_two();
                self.indirect_buf = empty_buffer(
                    &self.device,
                    "tmf-render-indirect",
                    (self.indirect_cap * 20) as u64,
                    wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
                );
            }
            if !self.indirect_scratch.is_empty() {
                self.queue.write_buffer(
                    &self.indirect_buf,
                    0,
                    bytemuck::cast_slice(&self.indirect_scratch),
                );
            }
        }

        let mut st = FrameStats {
            uploaded_bytes: uploaded,
            ..FrameStats::default()
        };
        if mode == DrawMode::Indirect {
            st.triangles = self
                .indirect_scratch
                .iter()
                .map(|a| u64::from(a.instance_count) * u64::from(a.index_count / 3))
                .sum();
        }
        if self.shadow_vp.is_some() {
            self.encode_shadow(encoder, &mut st, 0);
        }
        if self.shadow_vp_far.is_some() {
            self.encode_shadow(encoder, &mut st, 1);
        }
        if !self.car_lamps.is_empty() {
            self.encode_car_lamps(encoder, &mut st);
        }
        if self.static_shadow_redraw && self.shadow_vp_static.is_some() {
            let runs = (mode == DrawMode::Indirect).then(|| [fixed_runs[FIXED_STATIC], fixed_runs[FIXED_STATIC + 1]]);
            self.encode_static_shadow(encoder, &mut st, runs);
            self.static_shadow_redraw = false;
        }
        if self.wide_shadow_redraw && let Some((vp, _)) = self.shadow_vp_wide {
            self.encode_static_map(encoder, &mut st, None, vp, 4, self.shadow_layers() as usize - 2);
            self.wide_shadow_redraw = false;
        }
        if self.fine.redraw {
            if let Some(vp) = self.fine.vp {
                self.encode_static_map(encoder, &mut st, None, vp, 3, self.shadow_layers() as usize - 1);
            }
            self.fine.redraw = false;
        }
        self.encode_casters(encoder, &mut st);
        if self.spot_redraw {
            self.encode_spot_shadows(encoder, &mut st);
            self.spot_redraw = false;
        }
        // Reflection: what the main camera sees above the water, mirrored (objects outside the
        // main frustum are missing from it), then the background.
        if reflection && self.under.is_none_or(|u| !u.whole) && let Some(rf) = &self.reflection {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("tmf-render-water-reflection"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &rf.levels[0],
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &rf.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: self.timing.as_ref().and_then(Timing::reflection_writes),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            let world = self.debug_features & 32 == 0;
            for (k, p) in [&self.pipes.reflect_opaque, &self.pipes.reflect_cutout, &self.pipes.reflect].into_iter().enumerate() {
                if !world && WATER_LISTS[k].0 != MaterialClass::Sky {
                    continue;
                }
                let [cut_depth, cut_color] = &self.pipes.reflect_cut;
                let cut = WATER_LISTS[k].0 == MaterialClass::AlphaTest;
                self.encode_water_list(&mut pass, &rf.bind, mode, k, &fixed_runs, [Some(if cut { cut_depth } else { &self.pipes.reflect_solid }), Some(p)], &mut st);
                if cut {
                    self.encode_water_list(&mut pass, &rf.bind, mode, k, &fixed_runs, [Some(cut_color), None], &mut st);
                }
                self.encode_dyn_water_list(&mut pass, &rf.bind, k, p, &mut st);
                if cut {
                    st.draw_calls += self.sprites.encode_mirror(&mut pass, &rf.bind, |m| self.mat_bind(Some(m)));
                }
            }
            drop(pass);
            if let Some(m) = &self.mirror_mips {
                m.encode(encoder, &rf.levels, &rf.halve);
            }
        }
        // Refraction: the main camera's view of what lies below the water level; alpha
        // holds the depth below the water (0 = nothing drawn).
        if reflection && (self.under.is_some() || self.water_reads_refraction()) && let Some(rf) = &self.reflection {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("tmf-render-water-refraction"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &rf.refr,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(underwater::clear(self.env.water_fog.as_ref(), self.format)),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &rf.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if self.debug_features & 128 == 0 {
                if self.under.is_some() {
                    let [w, h] = underwater::size(rf.size);
                    pass.set_viewport(0.0, 0.0, w, h, 0.0, 1.0);
                } else if let Some([x, y, w, h]) = self.refraction_rect(camera, rf.size) {
                    pass.set_scissor_rect(x, y, w, h);
                }
                for (k, p) in [&self.pipes.refract_opaque, &self.pipes.refract_opaque, &self.pipes.refract_cutout].into_iter().enumerate() {
                    self.encode_water_list(&mut pass, &rf.bind, mode, 3 + k, &fixed_runs, [Some(&self.pipes.refract_solid), Some(p)], &mut st);
                    self.encode_dyn_water_list(&mut pass, &rf.bind, 3 + k, p, &mut st);
                }
                self.encode_dyn_refraction(&mut pass, &rf.bind, &mut st);
            }
        }
        // The picture in a portal gets its post-processing with the image around it.
        let debug_none = self.settings.debug_view == DebugView::None && self.nested.is_none();
        let media_post = debug_none && self.media.needs_post();
        let improved_post = debug_none && crate::improved::has_post(self.improved);
        let post = (self.settings.post_fx && debug_none) || self.bloom.backdrop_on() && self.nested.is_none() || media_post || improved_post;
        if let Some(p) = &mut self.packs {
            p.set_samples(&self.device, self.caps.samples);
        }
        if self.packs.as_ref().is_some_and(|p| p.format() != self.format) {
            self.packs = None;
            let list = std::mem::take(&mut self.pack_list);
            let failed = self.set_shader_packs(list);
            self.pack_failures.extend(failed);
        }
        let pack_mode = match &self.packs {
            Some(p) if debug_none => p.mode(),
            _ => crate::pack::Mode::Off,
        };
        let own_glow = improved_post && self.improved & crate::improved::IMPROVED_GLOW != 0;
        self.bloom.set_media(
            &self.queue,
            if media_post {
                crate::postfx::MediaParams { intensity: self.media.bloom, grade: self.media.grade, fade: self.media.fade }
            } else {
                Default::default()
            },
            // A pack in the hdr slot does its own bloom (tmvs-needs H2). The original's glow is every bright pixel's, so
            // with the improved look's own glow only a clip that asks for bloom gets it.
            !(media_post && self.media.bloom.is_some()) && (!self.settings.post_fx || own_glow) || pack_mode == crate::pack::Mode::Hdr,
            improved_post,
        );
        self.bloom.show_overlay = self.debug_features & 1024 != 0;
        let scene_view = post.then(|| self.bloom.scene_view(&self.device, &self.queue, self.size).clone());
        let improved_depth = improved_post && crate::improved::needs_depth(self.improved);
        let plain_photo = self.photo.filter(|v| debug_none && pack_mode == crate::pack::Mode::Off && v.plain.runs());
        let keep_depth = improved_depth || pack_mode != crate::pack::Mode::Off && self.packs_need_depth() || plain_photo.is_some();
        if improved_post {
            if self.improved_post.as_ref().is_none_or(|ip| ip.samples() != self.caps.samples) {
                self.improved_post = Some(crate::improved::ImprovedPost::new(&self.device, self.format, self.caps.samples));
            }
            let depth = improved_depth.then_some(&self.depth_view);
            if let Some(ip) = self.improved_post.as_mut() {
                ip.ensure(&self.device, depth, self.size, game_hdr);
                if pack_mode != crate::pack::Mode::Off {
                    ip.ensure_pack_pipes(&self.device);
                }
            }
        }
        // With a pack the host chain writes the packs' targets instead of `target` (spec 8.2).
        let chain_view = match self.packs.as_mut().filter(|_| pack_mode != crate::pack::Mode::Off) {
            Some(p) => {
                p.keep_world = self.fsr.keep_world;
                p.ensure(&self.device, self.size);
                p.chain_view(improved_post).cloned()
            }
            None if plain_photo.is_some() => {
                if self.photo_dof.as_ref().is_none_or(|d| !d.fits(self.format, self.caps.samples)) {
                    self.photo_dof = Some(crate::photo_dof::PhotoDof::new(&self.device, self.format, self.caps.samples));
                }
                self.photo_dof.as_mut().map(|d| d.image(&self.device, self.size).clone())
            }
            None => None,
        };
        let host_target = chain_view.as_ref().unwrap_or(target);
        let hdr_views = if game_hdr {
            if self.game_hdr.as_ref().is_none_or(|g| g.size != self.size || g.samples != self.caps.samples) {
                self.game_hdr = Some(GameHdr::new(&self.device, self.size, self.caps.samples));
            }
            let g = self.game_hdr.as_mut().expect("made above");
            if post && !improved_post && g.out.is_none() {
                g.out = Some(game_hdr_target(&self.device, "tmf-render-game-hdr-out", self.size, 1));
            }
            Some((g.msaa.clone(), g.scene.clone(), g.out.clone()))
        } else {
            self.game_hdr = None;
            None
        };
        if tag {
            if self.mat_mask.as_ref().is_none_or(|m| m.size != self.size || m.samples != self.caps.samples) {
                self.mat_mask = Some(crate::matmask::Mask::new(&self.device, self.size, self.caps.samples));
            }
            if self.tag_shader.is_none() {
                let src = crate::improved::apply(shader_source(self.caps.bindless, self.caps.texture_slots), self.improved);
                let src = crate::matmask::tag_source(&src, &crate::matmask::SCENE_TAGS, crate::matmask::SCENE_TAG_FNS);
                self.tag_shader = Some(self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("tmf-render-shader-tag"),
                    source: wgpu::ShaderSource::Wgsl(src.into()),
                }));
            }
        } else {
            self.mat_mask = None;
        }
        if chain_main {
            let format = if game_hdr { GAME_HDR_FORMAT } else { self.format };
            let tag_shader = self.tag_shader.as_ref().filter(|_| tag);
            if self.pipes_chain.as_ref().is_none_or(|(k, _)| *k != (game_hdr, tag)) {
                let pipes = make_pipelines(
                    &self.device,
                    &self.shader,
                    &self.layout,
                    format,
                    &self.caps,
                    &self.settings,
                    tag_shader,
                );
                self.pipes_chain = Some(((game_hdr, tag), pipes));
            }
            std::mem::swap(&mut self.pipes, &mut self.pipes_chain.as_mut().expect("made above").1);
            self.particles.set_chain(&self.device, Some((format, tag)));
            self.sprites.set_chain(&self.device, Some((format, tag_shader)));
        }
        if post {
            self.bloom.set_hdr_source(&self.device, hdr_views.as_ref().map(|h| &h.1));
        }
        self.prepare_portals(game_hdr);
        let own_sky = !wire && !chain_main && self.improved_clouds();
        if own_sky {
            if self.improved_sky.as_ref().is_none_or(|s| !s.fits(self.format, self.caps.samples)) {
                self.improved_sky = Some(crate::improved_sky::ImprovedSky::new(&self.device, &self.queue, self.format, self.caps.samples));
            }
            let frame = crate::improved_sky::Frame {
                view_proj: REVERSE_Z * camera.proj * camera.view,
                cam: camera.position,
                env: &self.env,
                time: self.time.unwrap_or_else(|| self.clock.elapsed().as_secs_f64()),
                strength: f32::from(self.quality.improved.clouds) / 100.0,
                fresh: self.viewport.is_some(),
            };
            if let Some(s) = self.improved_sky.as_mut() {
                s.encode(&self.device, &self.queue, encoder, self.size, &frame);
            }
        }
        let mut sun_queried = false;
        {
            let (color, resolve) = match &hdr_views {
                Some((Some(ms), scene, _)) => (ms, Some(scene)),
                Some((None, scene, _)) => (scene, None),
                None => {
                    let main_target = scene_view.as_ref().unwrap_or(host_target);
                    match &self.msaa_view {
                        Some(ms) => (ms, Some(main_target)),
                        None => (main_target, None),
                    }
                }
            };
            let tag_attachment = self.mat_mask.as_ref().map(crate::matmask::Mask::attachment);
            let attachments = [
                Some(wgpu::RenderPassColorAttachment {
                    view: color,
                    depth_slice: None,
                    resolve_target: resolve,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: if resolve.is_some() {
                            wgpu::StoreOp::Discard
                        } else {
                            wgpu::StoreOp::Store
                        },
                    },
                }),
                tag_attachment,
            ];
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("tmf-render-main"),
                color_attachments: &attachments[..if self.mat_mask.is_some() { 2 } else { 1 }],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: if keep_depth { wgpu::StoreOp::Store } else { wgpu::StoreOp::Discard },
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: self.timing.as_ref().and_then(|t| t.pass_writes(!reflection)),
                occlusion_query_set: self.sun_occ.query_set(),
                multiview_mask: None,
            });
            if let Some(v) = self.viewport.map(|v| v.clamped(self.size)) {
                pass.set_viewport(v.x as f32, v.y as f32, v.width as f32, v.height as f32, 0.0, 1.0);
                pass.set_scissor_rect(v.x, v.y, v.width, v.height);
            }
            if let Some([x, y, w, h]) = self.nested.and_then(|n| n.rect) {
                pass.set_scissor_rect(x, y, w, h);
            }
            let mark = |pass: &mut wgpu::RenderPass<'_>, t: &Option<Timing>, index| {
                if let Some(t) = t {
                    t.write(pass, index);
                }
            };

            let opaque_classes = [
                MaterialClass::Opaque,
                MaterialClass::AlphaTest,
                MaterialClass::Decal,
            ];
            if wire {
                let wp = self.pipes.wire.as_ref().expect("checked");
                for c in MaterialClass::ALL {
                    if c == MaterialClass::Sky {
                        continue;
                    }
                    let list = std::mem::take(&mut self.visible[class_slot(c)]);
                    self.encode_list(&mut pass, c, &list, &mut st, Some(wp));
                    self.visible[class_slot(c)] = list;
                }
            } else {
                // Depth of the static opaque groups first, a few steps behind their own depth: the shading pass (strict
                // greater with writes, unchanged) then skips what lies clearly behind, while every fragment at the front
                // depth still passes in the same order as without the pre-pass, so ties resolve as before.
                if prepass && let Some(pp) = &self.pipes.prepass {
                    if mode == DrawMode::Indirect {
                        let runs = &class_ranges[class_slot(MaterialClass::Opaque)];
                        if let Some(first) = runs.first() {
                            let count = runs.iter().map(|r| r.1).sum();
                            self.encode_fixed_indirect(&mut pass, &self.bind0, (first.0, count), pp, &mut st);
                        }
                    } else {
                        let list = std::mem::take(&mut self.visible[class_slot(MaterialClass::Opaque)]);
                        self.encode_list(&mut pass, MaterialClass::Opaque, &list, &mut st, Some(pp));
                        self.visible[class_slot(MaterialClass::Opaque)] = list;
                    }
                }
                // opaque first to fill depth early
                match mode {
                    DrawMode::Bundles => {
                        if let Some(b) = &self.bundles {
                            pass.execute_bundles(b.list.iter());
                            st.draw_calls += b.draws;
                        }
                    }
                    DrawMode::Indirect => {
                        for c in opaque_classes {
                            self.encode_indirect(&mut pass, c, &class_ranges[class_slot(c)], &mut st);
                        }
                    }
                    DrawMode::Direct => {
                        for c in opaque_classes {
                            let list = std::mem::take(&mut self.visible[class_slot(c)]);
                            self.encode_list(&mut pass, c, &list, &mut st, None);
                            self.visible[class_slot(c)] = list;
                        }
                    }
                }
                mark(&mut pass, &self.timing, TS_OPAQUE);
                self.encode_dynamic(&mut pass, false, &mut st);
                if let Some(p) = self.portals.as_ref().filter(|_| self.under.is_none()) {
                    st.draw_calls += p.encode(&mut pass, &self.bind0, false);
                }
                if !self.sprites.is_empty() {
                    st.draw_calls += self.sprites.encode(&mut pass, &self.bind0, false, |m| {
                        self.mat_bind(Some(m))
                    });
                }
            }
            mark(&mut pass, &self.timing, TS_DYNAMIC);
            // sky after opaque: depth 0 (far) with GreaterEqual only touches empty pixels
            pass.set_pipeline(&self.pipes.sky);
            pass.set_bind_group(0, &self.bind0, &[]);
            pass.set_bind_group(1, self.mat_bind(None), &[]);
            pass.draw(0..3, 0..1);
            st.draw_calls += 1;
            if !wire {
                let list = std::mem::take(&mut self.visible[class_slot(MaterialClass::Sky)]);
                if mode == DrawMode::Indirect {
                    self.encode_indirect(
                        &mut pass,
                        MaterialClass::Sky,
                        &class_ranges[class_slot(MaterialClass::Sky)],
                        &mut st,
                    );
                } else {
                    self.encode_list(&mut pass, MaterialClass::Sky, &list, &mut st, None);
                }
                self.visible[class_slot(MaterialClass::Sky)] = list;
                if let Some(q) = self.sun_occ.index() {
                    pass.begin_occlusion_query(q);
                    st.draw_calls += self.particles.encode_sun_probe(&mut pass, &self.bind0);
                    pass.end_occlusion_query();
                    let occ = &self.sun_occ;
                    st.draw_calls +=
                        self.particles.encode_flare_probes(&mut pass, &self.bind0, crate::sunocc::FLARE_MAX, |k| occ.flare_index(k));
                    sun_queried = true;
                }
                // Clouds and sun belong to the sky: glass and other blended surfaces draw over them.
                if own_sky && let Some(s) = &self.improved_sky {
                    st.draw_calls += s.draw(&mut pass);
                }
                if self.debug_features & 4096 == 0 {
                    st.draw_calls += self.particles.encode_sky(&mut pass, &self.bind0);
                }
                mark(&mut pass, &self.timing, TS_SKY);
                for c in [
                    MaterialClass::Water,
                    MaterialClass::AlphaBlend,
                    MaterialClass::Additive,
                ] {
                    if mode == DrawMode::Indirect {
                        self.encode_indirect(&mut pass, c, &class_ranges[class_slot(c)], &mut st);
                    } else {
                        let list = std::mem::take(&mut self.visible[class_slot(c)]);
                        self.encode_list(&mut pass, c, &list, &mut st, None);
                        self.visible[class_slot(c)] = list;
                    }
                }
                if !self.sprites.is_empty() && self.debug_features & 262144 == 0 {
                    st.draw_calls += self.sprites.encode(&mut pass, &self.bind0, true, |m| {
                        self.mat_bind(Some(m))
                    });
                }
                self.encode_dynamic(&mut pass, true, &mut st);
                if let Some(p) = self.portals.as_ref().filter(|_| self.under.is_none()) {
                    st.draw_calls += p.encode(&mut pass, &self.bind0, true);
                }
                if self.debug_features & 4096 != 0 {
                    st.draw_calls += self.particles.encode_sky(&mut pass, &self.bind0);
                }
                st.draw_calls += self.particles.encode(&mut pass, &self.bind0);
                self.encode_under_water(&mut pass, &mut st);
                mark(&mut pass, &self.timing, TS_TRANSPARENT);
            }
        }
        if chain_main {
            std::mem::swap(&mut self.pipes, &mut self.pipes_chain.as_mut().expect("swapped in above").1);
            self.particles.set_chain(&self.device, None);
            self.sprites.set_chain(&self.device, None);
            if let Some(m) = &self.mat_mask {
                m.encode(encoder);
            }
        }
        self.sun_occ.resolve(encoder, sun_queried);
        // TMVS EngineLights (pipeline.cpp:3297): the light the additive draws added, apart.
        let tmvs_added = !wire
            && keep_depth
            && pack_mode == crate::pack::Mode::Hdr
            && self.packs.as_ref().and_then(crate::pack::Packs::host_params).is_some_and(|h| h.tmvs.any() && h.tmvs.get("GameHdr") > 0.5);
        if tmvs_added {
            if self.added.as_ref().is_none_or(|a| !a.fits(self.size, self.caps.samples)) {
                self.added = Some(crate::added::AddedLight::new(&self.device, self.size, self.caps.samples));
            }
            self.particles.ensure_added(&self.device);
            let added = self.added.as_ref().expect("made above");
            let mut pass = added.begin(&self.device, encoder, &self.depth_view);
            if let Some(v) = self.viewport.map(|v| v.clamped(self.size)) {
                pass.set_viewport(v.x as f32, v.y as f32, v.width as f32, v.height as f32, 0.0, 1.0);
                pass.set_scissor_rect(v.x, v.y, v.width, v.height);
            }
            let pipe = &self.pipes.additive_added;
            let c = MaterialClass::Additive;
            if mode == DrawMode::Indirect {
                self.encode_indirect_with(&mut pass, c, &class_ranges[class_slot(c)], &mut st, Some(pipe));
            } else {
                self.encode_list(&mut pass, c, &self.visible[class_slot(c)], &mut st, Some(pipe));
            }
            st.draw_calls += self.particles.encode_added(&mut pass, &self.bind0);
        }
        if improved_post && let Some(base) = self.improved_post.as_ref().and_then(|ip| ip.base()).cloned() {
            self.bloom.encode(encoder, &base, None);
            let frame = self.improved_frame(camera);
            let writes = self.timing.as_ref().and_then(Timing::post_writes);
            let hdr = self.packs.as_ref().filter(|_| pack_mode == crate::pack::Mode::Hdr).and_then(|p| p.hdr_view()).cloned();
            if let Some(ip) = self.improved_post.as_mut() {
                ip.encode(&self.queue, encoder, hdr.as_ref().unwrap_or(host_target), &frame, writes);
            }
        } else if post {
            let out = hdr_views.as_ref().and_then(|h| h.2.as_ref()).unwrap_or(host_target);
            self.bloom.encode(encoder, out, self.timing.as_ref().and_then(Timing::post_writes));
        }
        if pack_mode != crate::pack::Mode::Off {
            let frame = self.pack_frame(camera, improved_post);
            let depth_lin = (frame[2][2], frame[2][3]);
            let tmvs = self
                .packs
                .as_ref()
                .is_some_and(|p| pack_mode == crate::pack::Mode::Hdr && p.host_params().is_some_and(|h| h.tmvs.any()))
                .then(|| self.tmvs_frame(camera));
            if let Some(p) = self.packs.as_mut() {
                p.set_tmvs_frame(tmvs);
                p.tmvs_timing = self.tmvs_timing;
                p.tmvs_added = self.added.as_ref().filter(|_| tmvs_added).map(|a| a.color.clone());
                p.tmvs_materials = self.mat_mask.as_ref().map(|m| m.mask.clone());
                p.game_hdr = match &hdr_views {
                    Some((_, scene, out)) if !improved_post => Some(out.clone().unwrap_or_else(|| scene.clone())),
                    _ => None,
                };
                p.tmvs_casters = self.casters.as_ref().filter(|_| self.casters_on).map(crate::casters::Casters::maps);
                p.tmvs_capture = self.tmvs_capture.clone();
            }
            let depth = keep_depth.then(|| self.depth_view.clone());
            let bloom = self.improved_post.as_ref().filter(|_| improved_post).and_then(|ip| ip.glow_view()).cloned();
            let vp = self.viewport.map(|v| v.clamped(self.size)).map(|v| [v.x, v.y, v.width, v.height]);
            if let Some(p) = self.packs.as_mut() {
                let failed = p.encode(&self.device, &self.queue, encoder, target, depth.as_ref(), bloom.as_ref(), improved_post, frame, vp);
                if !failed.is_empty() {
                    self.pack_list.clear();
                    self.pack_failures.extend(failed);
                }
                if let Some(v) = self.photo.filter(|v| !v.freeze && !self.other_side)
                    && let Some(depth) = p.depth_texture()
                {
                    let probe = self.focus.get_or_insert_with(|| crate::focus::FocusProbe::new(&self.device));
                    probe.collect(&self.device);
                    probe.copy(encoder, depth, v.focus, depth_lin);
                }
            }
        }
        if let Some(v) = plain_photo {
            let proj = REVERSE_Z * camera.proj;
            let lin = (proj.w_axis.z, proj.z_axis.z);
            let focus = self.photo_focus();
            if let Some(d) = self.photo_dof.as_mut() {
                d.encode(&self.device, &self.queue, encoder, &self.depth_view, target, v.plain, focus, lin);
                if !v.freeze && !self.other_side
                    && let Some(depth) = d.depth_texture()
                {
                    let probe = self.focus.get_or_insert_with(|| crate::focus::FocusProbe::new(&self.device));
                    probe.collect(&self.device);
                    probe.copy(encoder, depth, v.focus, lin);
                }
            }
        }
        if let Some(t) = &mut self.timing {
            t.resolve(encoder, post);
        }
        st.visible_groups = self.visible.iter().map(|v| v.len() as u32).sum();
        st.textures_pending = self.textures_pending() as u32;
        st.textures_loaded = self
            .slots
            .iter()
            .skip(1)
            .filter(|s| s.state == SlotState::Loaded)
            .count() as u32;
        st.textures_failed = self
            .slots
            .iter()
            .skip(1)
            .filter(|s| s.state == SlotState::Failed)
            .count() as u32;
        self.stats = st;
    }

    /// The MediaTracker images and texts, over the scaled-up 3D image.
    fn encode_media_overlays(&mut self, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView) {
        if self.settings.debug_view == DebugView::None && !self.media.overlays.is_empty() {
            let full = self.fsr.full;
            let aspect = self.viewport.map_or(full.0 as f32 / full.1.max(1) as f32, |v| {
                let v = v.clamped(full);
                v.width as f32 / v.height.max(1) as f32
            });
            let source = self.source.clone();
            let bc = self.caps.bc;
            let quality = self.settings.texture_quality;
            self.media_overlays.prepare(&self.device, &self.queue, &self.media.overlays, aspect, &|path| {
                let img = source.as_ref()?.load(path).ok()?;
                crate::texture::prepare_for_gpu(img, bc, quality).ok()
            });
            let vp = self.viewport.map(|v| v.clamped(full)).map(|v| [v.x, v.y, v.width, v.height]);
            self.media_overlays.encode(encoder, target, vp);
        }
    }

    fn encode_indirect(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        class: MaterialClass,
        runs: &[(u64, u32, u32)],
        st: &mut FrameStats,
    ) {
        self.encode_indirect_with(pass, class, runs, st, None);
    }

    fn encode_indirect_with(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        class: MaterialClass,
        runs: &[(u64, u32, u32)],
        st: &mut FrameStats,
        pipeline: Option<&wgpu::RenderPipeline>,
    ) {
        if runs.is_empty() {
            return;
        }
        pass.set_bind_group(0, &self.bind0, &[]);
        pass.set_bind_group(1, self.mat_bind(None), &[]);
        pass.set_vertex_buffer(0, self.vbuf.slice(..));
        pass.set_vertex_buffer(1, self.inst_buf.slice(..));
        pass.set_vertex_buffer(2, self.light_mask_buf.slice(..));
        pass.set_index_buffer(self.ibuf.slice(..), wgpu::IndexFormat::Uint32);
        st.bind_group_switches += 1;
        // Runs are ordered by shading, so the two-pass cut-outs come last.
        let cut = if pipeline.is_none() && class == MaterialClass::AlphaTest {
            runs.partition_point(|r| r.2 & SHADING_CUT == 0)
        } else {
            runs.len()
        };
        let depth = runs[cut..].iter().map(|r| (r, Some(&self.pipes.cut_depth[usize::from(r.2 & SHADING_ONE_SIDED != 0)])));
        let order = runs[..cut].iter().map(|r| (r, pipeline)).chain(depth).chain(runs[cut..].iter().map(|r| (r, None)));
        for (&(offset, count, shading), pipeline) in order {
            pass.set_pipeline(pipeline.unwrap_or_else(|| self.pipes.for_class(class, shading)));
            multi_draw(pass, &self.indirect_buf, offset, count);
            st.draw_calls += 1;
            st.pipeline_switches += 1;
        }
    }

    /// A depth pass into a layer of the shadow map, cleared to far = 1.
    fn shadow_pass<'e>(&self, encoder: &'e mut wgpu::CommandEncoder, layer: usize) -> wgpu::RenderPass<'e> {
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("tmf-render-shadow"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.shadow.layers[layer],
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        })
    }

    /// Opaque dynamic objects into the sun shadow map.
    fn encode_shadow(&self, encoder: &mut wgpu::CommandEncoder, st: &mut FrameStats, cascade: usize) {
        let mut pass = self.shadow_pass(encoder, cascade);
        let Some(bind) = &self.shadow.pass_bind[cascade] else { return };
        let reach = if cascade == 0 { SHADOW_EXTENT } else { SHADOW_FAR_EXTENT };
        self.draw_car_casters(&mut pass, bind, reach, true, st);
    }

    /// The cars within `reach` of the focus car; `tinted`: also the translucent ghost cars.
    fn draw_car_casters(&self, pass: &mut wgpu::RenderPass<'_>, bind: &wgpu::BindGroup, reach: f32, tinted: bool, st: &mut FrameStats) {
        pass.set_pipeline(&self.pipes.shadow);
        pass.set_bind_group(0, bind, &[]);
        pass.set_bind_group(1, self.mat_bind(None), &[]);
        pass.set_vertex_buffer(0, self.dyn_vbuf.slice(..));
        pass.set_vertex_buffer(1, self.dyn_inst_buf.slice(..));
        pass.set_vertex_buffer(2, self.dyn_mask_buf.slice(..));
        pass.set_index_buffer(self.dyn_ibuf.slice(..), wgpu::IndexFormat::Uint32);
        for (k, &(mesh, first, class, ..)) in self.dyn_draws.iter().enumerate() {
            if class == MaterialClass::Sky {
                continue;
            }
            let end = self.dyn_draws.get(k + 1).map_or(self.dyn_scratch.len() as u32, |d| d.1);
            let r = self.dyn_meshes[mesh as usize].range;
            // Only instances inside the cascade; glass and other transparent parts cast nothing, but
            // the translucent ghost cars (opaque materials drawn with a tint) do.
            let casts = |i: u32| {
                let inst = &self.dyn_scratch[i as usize];
                let ghost = inst.misc[3] & INSTANCE_ALPHA_FROM_TINT != 0;
                let t = &inst.rows;
                self.dyn_roles[i as usize] == ROLE_CAR
                    && (ghost && tinted || !ghost && !class.is_transparent())
                    && Vec3::new(t[0][3], t[1][3], t[2][3]).distance(self.shadow_focus) <= reach
            };
            for run in runs_of(first..end, casts) {
                pass.draw_indexed(r.first_index..r.first_index + r.index_count, r.base_vertex, run);
                st.draw_calls += 1;
            }
        }
    }

    /// Day branch of the paint's `LightFromMap` only over an RG lightmap (Day/Sunrise). Without one (environments
    /// without a lightmap atlas, Stadium without cache) the paint stays as before: the 23 captures without a lightmap
    /// get 25 % too bright with r = 1. Sunset/Night (RGB lightmap): night branch
    /// not built. Switch 65536: off.
    fn car_lfm_on(&self) -> bool {
        matches!(self.lm_encoding, LightmapEncoding::AmbientSun { .. })
            && self.settings.lightmap
            && self.has_lightmap
            && self.debug_features & 65536 == 0
    }

    /// The original clears the shadow flag of the directional light while it is the moon (analysis of the original executable,
    /// `GxLight` flag 4). A moon moved by a TMVS look keeps its shadows: TMVS moves the light that has them.
    fn light_casts(&self) -> bool {
        !self.env.light_is_moon || self.night.applied().moon != crate::tmvs::night::Moon::Game
    }

    /// Picks the static cascade for this frame, centred on the camera snapped to `STATIC_SHADOW_SNAP`; marks it for
    /// redrawing when the centre or the sun changed. Also over an RG lightmap: with shadows on, the original's TOcc
    /// and grass shaders take the sun from the shadow buffer instead of the lightmap, which lacks e.g. the flag poles
    ///. Not over RGB lightmaps (Sunset/Night: TLight reads no shadow map).
    /// Switch 131072 turns the lightmap case off.
    fn update_static_shadow(&mut self, camera: &Camera, wire: bool) {
        let baked = self.has_lightmap && self.settings.lightmap;
        let on = self.shadows_on
            && self.light_casts()
            && !(self.free_light.is_some() && matches!(self.lm_encoding, LightmapEncoding::Rgb { .. }))
            && (!baked
                || (matches!(self.lm_encoding, LightmapEncoding::AmbientSun { .. })
                    && self.debug_features & 131072 == 0
                    && self.lm_casters.iter().any(|&u| u)))
            && !wire
            && self.debug_features & 8192 == 0;
        let snap = (camera.position / STATIC_SHADOW_SNAP).round();
        let centre = snap * STATIC_SHADOW_SNAP;
        let d = self.env.sun_dir;
        let key = [snap.x as i32, snap.y as i32, snap.z as i32, (d.x * 1e4) as i32, (d.y * 1e4) as i32, (d.z * 1e4) as i32];
        if !on {
            self.shadow_vp_static = None;
            self.static_shadow_key = None;
            self.shadow_vp_wide = None;
            self.fine = FineShadow::default();
            return;
        }
        if self.static_shadow_key.is_none_or(|k| k[3..] != key[3..]) {
            self.shadow_vp_wide = if baked { self.wide_shadow_view(d) } else { None };
            self.wide_shadow_redraw = self.shadow_vp_wide.is_some();
        }
        if self.static_shadow_key != Some(key) {
            // Also after a reset of the key (new scene, new maps).
            self.fine.key = None;
            self.static_shadow_key = Some(key);
            self.shadow_vp_static = static_shadow_view_proj(d, centre, Vec2::splat(STATIC_SHADOW_EXTENT), self.shadow.size);
            self.static_shadow_redraw = self.shadow_vp_static.is_some();
        }
        // The improved shadows over a lightmap are tuned to the wide cascade.
        let improved = baked && self.improved & crate::improved::IMPROVED_SHADOWS != 0;
        if improved || self.quality.shadows < QualityLevel::Medium || self.debug_features & 536870912 != 0 {
            self.fine = FineShadow::default();
            return;
        }
        let (step, reach) = if baked && self.debug_features & 2147483648 == 0 {
            (FINE_SPLIT_SNAP, hold_reach(self.fine.reach, fine_reach(camera)))
        } else {
            (FINE_SHADOW_SNAP, [0; 2])
        };
        let snap = (camera.position / step).round();
        let key = [snap.x as i32, snap.y as i32, snap.z as i32, key[3], key[4], key[5], reach[0], reach[1]];
        if self.fine.key != Some(key) {
            let half = if reach == [0; 2] { Vec2::splat(FINE_SHADOW_EXTENT) } else { fine_half(d, reach) };
            let vp = static_shadow_view_proj(d, snap * step, half, self.shadow.size);
            self.fine = FineShadow { vp, key: Some(key), redraw: vp.is_some(), half, reach };
        }
    }

    /// View of the wide static map over all its casters; `None` when the static cascade already covers them.
    fn wide_shadow_view(&self, sun_dir: Vec3) -> Option<(Mat4, f32)> {
        let (mut lo, mut hi) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for (g, _) in self.groups.iter().zip(&self.lm_casters).filter(|(g, c)| **c && g.class == MaterialClass::Opaque) {
            lo = lo.min(g.center - Vec3::splat(g.radius));
            hi = hi.max(g.center + Vec3::splat(g.radius));
        }
        if !(lo.is_finite() && hi.is_finite()) {
            return None;
        }
        let extent = ((hi - lo) * 0.5).max_element().min(WIDE_SHADOW_MAX);
        (extent > STATIC_SHADOW_EXTENT)
            .then(|| static_shadow_view_proj(sun_dir, (lo + hi) * 0.5, Vec2::splat(extent), self.shadow.size))
            .flatten()
            .map(|vp| (vp, extent))
    }

    /// TMVS CasterShadows (pipeline.cpp:3489-3500): the maps the chain's long shadows and volumetric light read,
    /// only while a pack drives the chain with them on.
    fn update_casters(&mut self, camera: &Camera, wire: bool) {
        let sun = if wire || !self.device.features().contains(wgpu::Features::FLOAT32_FILTERABLE) {
            None
        } else {
            self.packs
                .as_ref()
                .filter(|p| p.mode() == crate::pack::Mode::Hdr)
                .and_then(crate::pack::Packs::host_params)
                .filter(|h| {
                    let t = &h.tmvs;
                    t.any()
                        && t.get("CasterShadows") > 0.5
                        && (t.get("LongShadows") > 0.0 && t.get("ShadowStrength") > 0.0 || t.get("VolumetricLight") > 0.0)
                })
                .and_then(|h| crate::tmvs::regs::light_world(&h.tmvs, Some(self.env.sun_dir.normalize_or_zero())))
        };
        let alpha = self.tmvs_chain().is_none_or(|t| t.get("CasterAlphaTest") > 0.5);
        let no_horizon = self.horizon_hidden();
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        if sun.is_some() {
            for (gi, g) in self.groups.iter().enumerate() {
                let casts = g.class == MaterialClass::Opaque || alpha && g.class == MaterialClass::AlphaTest;
                if !casts || no_horizon && self.horizon_groups.contains(&(gi as u32)) {
                    continue;
                }
                lo = lo.min(g.center - g.radius);
                hi = hi.max(g.center + g.radius);
            }
        }
        self.casters_on = sun.is_some() && lo.x <= hi.x;
        let Some(sun) = sun.filter(|_| self.casters_on) else {
            if let Some(c) = &mut self.casters {
                c.redraw = [false; 2];
            }
            return;
        };
        if self.casters.is_none() {
            let pipes = caster_pipelines(&self.device, &self.shader, &self.layout);
            self.casters = Some(crate::casters::Casters::new(&self.device, pipes, std::mem::size_of::<Globals>() as u64));
            self.make_caster_binds();
        }
        if let Some(c) = &mut self.casters {
            c.set_photo(self.photo.is_some());
            c.set_no_horizon(no_horizon);
            c.update(sun, camera.position, (lo, hi), alpha);
        }
    }

    fn make_caster_binds(&mut self) {
        let Some(mut c) = self.casters.take() else { return };
        c.binds = [0, 1].map(|k| {
            Some(make_bind0(
                &self.device,
                &self.bgl0,
                (&c.globals[k], &self.material_buf),
                [&self.sampler, &self.lm_sampler, &self.lin_sampler],
                [&self.lm_view, &self.white_view, &self.white_view],
                &self.env_views,
                (&self.shadow.dummy, &self.shadow.sampler),
            ))
        });
        self.casters = Some(c);
    }

    /// The caster maps due this frame: opaque and alpha-tested static groups (the near map: those over its region).
    fn encode_casters(&mut self, encoder: &mut wgpu::CommandEncoder, st: &mut FrameStats) {
        let Some(redraw) = self.casters.as_ref().filter(|_| self.casters_on).map(|c| c.redraw) else { return };
        let ts: Vec<_> = [crate::casters::NEAR, crate::casters::FAR]
            .into_iter()
            .map(|k| {
                let label = if k == crate::casters::NEAR { "host:casters-near" } else { "host:casters-far" };
                if redraw[k] { self.packs.as_mut().and_then(|p| p.timing_host(&self.device, label)) } else { None }
            })
            .collect();
        let Some(c) = self.casters.as_ref() else { return };
        let mut drawn = [false; 2];
        for k in [crate::casters::NEAR, crate::casters::FAR] {
            let Some(bind) = c.binds[k].as_ref().filter(|_| c.redraw[k]) else { continue };
            let (mut opaque, mut cut) = (Vec::new(), Vec::new());
            for (gi, g) in self.groups.iter().enumerate() {
                if k == crate::casters::NEAR && !c.overlaps(k, g.center, g.radius)
                    || c.no_horizon && self.horizon_groups.contains(&(gi as u32))
                {
                    continue;
                }
                match g.class {
                    MaterialClass::Opaque => opaque.push(gi as u32),
                    MaterialClass::AlphaTest if c.alpha => cut.push(gi as u32),
                    _ => {}
                }
            }
            let mut pass = c.begin(encoder, k, ts[k].as_ref());
            self.encode_list_in(&mut pass, bind, MaterialClass::Opaque, &opaque, st, Some(&c.pipes[0]));
            self.encode_list_in(&mut pass, bind, MaterialClass::AlphaTest, &cut, st, Some(&c.pipes[1]));
            drawn[k] = true;
        }
        if let Some(c) = &mut self.casters {
            for k in [crate::casters::NEAR, crate::casters::FAR].into_iter().filter(|&k| drawn[k]) {
                c.drawn(k);
            }
        }
    }

    /// Static opaque and cut-out scene groups inside the static cascade into its layer.
    fn encode_static_shadow(&self, encoder: &mut wgpu::CommandEncoder, st: &mut FrameStats, runs: Option<[(u64, u32); 2]>) {
        if let Some(vp) = self.shadow_vp_static {
            self.encode_static_map(encoder, st, runs, vp, 2, 2);
        }
    }

    /// The static casters inside `vp` into shadow map layer `layer`, with the globals of `pass_bind[bind]`.
    fn encode_static_map(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        st: &mut FrameStats,
        runs: Option<[(u64, u32); 2]>,
        vp: Mat4,
        bind: usize,
        layer: usize,
    ) {
        let (Some(bind), Some(view)) = (&self.shadow.pass_bind[bind], self.shadow.layers.get(layer)) else { return };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("tmf-render-shadow-static"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        if let Some([opaque, cut]) = runs {
            self.encode_fixed_indirect(&mut pass, bind, opaque, &self.pipes.shadow, st);
            self.encode_fixed_indirect(&mut pass, bind, cut, &self.pipes.shadow_cut, st);
        } else {
            let [opaque, cut] = self.static_shadow_lists(vp);
            self.encode_list_in(&mut pass, bind, MaterialClass::Opaque, &opaque, st, Some(&self.pipes.shadow));
            self.encode_list_in(&mut pass, bind, MaterialClass::AlphaTest, &cut, st, Some(&self.pipes.shadow_cut));
        }
        self.encode_static_shadow_map_parts(&mut pass, bind, vp, st);
    }

    /// Dynamic objects of the map role (`ShadowRoles::map`) inside the static cascade `vp`, with the same pipelines
    /// as the static scene's casters.
    fn encode_static_shadow_map_parts(&self, pass: &mut wgpu::RenderPass<'_>, bind: &wgpu::BindGroup, vp: Mat4, st: &mut FrameStats) {
        if !self.dyn_roles.contains(&ROLE_MAP) {
            return;
        }
        let frustum = Frustum::from_view_proj(vp);
        pass.set_bind_group(0, bind, &[]);
        pass.set_vertex_buffer(0, self.dyn_vbuf.slice(..));
        pass.set_vertex_buffer(1, self.dyn_inst_buf.slice(..));
        pass.set_vertex_buffer(2, self.dyn_mask_buf.slice(..));
        pass.set_index_buffer(self.dyn_ibuf.slice(..), wgpu::IndexFormat::Uint32);
        let mut cur: Option<(bool, u32)> = None;
        for (k, &(mesh, first, class, ..)) in self.dyn_draws.iter().enumerate() {
            let cut = match class {
                MaterialClass::Opaque => false,
                MaterialClass::AlphaTest | MaterialClass::AlphaBlend => true,
                _ => continue,
            };
            let end = self.dyn_draws.get(k + 1).map_or(self.dyn_scratch.len() as u32, |d| d.1);
            let dm = &self.dyn_meshes[mesh as usize];
            let r = dm.range;
            let slot = if cut && !self.caps.bindless { (self.scene_material_count + dm.material as usize) as u32 } else { u32::MAX };
            let mut run: Option<u32> = None;
            for i in first..=end {
                let visible = i < end && self.dyn_roles[i as usize] == ROLE_MAP && {
                    let t = &self.dyn_scratch[i as usize].rows;
                    let m = Mat4::from_cols(
                        Vec4::new(t[0][0], t[1][0], t[2][0], 0.0),
                        Vec4::new(t[0][1], t[1][1], t[2][1], 0.0),
                        Vec4::new(t[0][2], t[1][2], t[2][2], 0.0),
                        Vec4::new(t[0][3], t[1][3], t[2][3], 1.0),
                    );
                    let scale = m.x_axis.truncate().length().max(m.y_axis.truncate().length()).max(m.z_axis.truncate().length());
                    frustum.sphere_visible(m.transform_point3(r.center), r.radius * scale)
                };
                match (visible, run) {
                    (true, None) => run = Some(i),
                    (false, Some(s)) => {
                        if cur != Some((cut, slot)) {
                            pass.set_pipeline(if cut { &self.pipes.shadow_cut } else { &self.pipes.shadow });
                            pass.set_bind_group(1, self.mat_bind((slot != u32::MAX).then_some(slot)), &[]);
                            cur = Some((cut, slot));
                            st.pipeline_switches += 1;
                        }
                        pass.draw_indexed(r.first_index..r.first_index + r.index_count, r.base_vertex, s..i);
                        st.draw_calls += 1;
                        st.triangles += u64::from(i - s) * u64::from(r.index_count / 3);
                        run = None;
                    }
                    _ => {}
                }
            }
        }
    }

    /// Opaque and cut-out casters of the static cascade `vp`.
    fn static_shadow_lists(&self, vp: Mat4) -> [Vec<u32>; 2] {
        let frustum = Frustum::from_view_proj(vp);
        let baked = self.has_lightmap && self.settings.lightmap;
        let mut opaque = Vec::new();
        let mut cut = Vec::new();
        for (gi, g) in self.groups.iter().enumerate() {
            if self.backdrop.get(gi) == Some(&true) {
                continue;
            }
            if !frustum.sphere_visible(g.center, g.radius) || (baked && !self.lm_casters.get(gi).copied().unwrap_or(false)) {
                continue;
            }
            match g.class {
                MaterialClass::Opaque => opaque.push(gi as u32),
                MaterialClass::AlphaTest | MaterialClass::AlphaBlend => cut.push(gi as u32),
                _ => {}
            }
        }
        [opaque, cut]
    }

    /// One fixed pipeline over `count` indirect args from byte `offset` (bindless only).
    fn encode_fixed_indirect(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        bind0: &wgpu::BindGroup,
        (offset, count): (u64, u32),
        pipeline: &wgpu::RenderPipeline,
        st: &mut FrameStats,
    ) {
        if count == 0 {
            return;
        }
        pass.set_bind_group(0, bind0, &[]);
        pass.set_bind_group(1, self.mat_bind(None), &[]);
        pass.set_vertex_buffer(0, self.vbuf.slice(..));
        pass.set_vertex_buffer(1, self.inst_buf.slice(..));
        pass.set_vertex_buffer(2, self.light_mask_buf.slice(..));
        pass.set_index_buffer(self.ibuf.slice(..), wgpu::IndexFormat::Uint32);
        pass.set_pipeline(pipeline);
        multi_draw(pass, &self.indirect_buf, offset, count);
        st.draw_calls += 1;
        st.pipeline_switches += 1;
        st.bind_group_switches += 1;
    }

    fn encode_dynamic(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        transparent: bool,
        st: &mut FrameStats,
    ) {
        if self.dyn_draws.is_empty() {
            return;
        }
        let mut set = false;
        for (k, &(mesh, first, class, glass, tint)) in self.dyn_draws.iter().enumerate() {
            if class.is_transparent() != transparent || class == MaterialClass::Sky {
                continue;
            }
            let end = self
                .dyn_draws
                .get(k + 1)
                .map_or(self.dyn_scratch.len() as u32, |d| d.1);
            if !set {
                pass.set_bind_group(0, &self.bind0, &[]);
                pass.set_vertex_buffer(0, self.dyn_vbuf.slice(..));
                pass.set_vertex_buffer(1, self.dyn_inst_buf.slice(..));
                pass.set_vertex_buffer(2, self.dyn_mask_buf.slice(..));
                pass.set_index_buffer(self.dyn_ibuf.slice(..), wgpu::IndexFormat::Uint32);
                set = true;
            }
            let dm = &self.dyn_meshes[mesh as usize];
            let gm = &self.materials[self.scene_material_count + dm.material as usize];
            let shading = class_pipeline_shading(class, gm.shading, gm.flags);
            pass.set_pipeline(if glass { &self.pipes.ghost_glass } else { self.pipes.for_class(class, shading) });
            pass.set_bind_group(1, self.mat_bind(Some((self.scene_material_count + dm.material as usize) as u32)), &[]);
            let r = dm.range;
            pass.draw_indexed(
                r.first_index..r.first_index + r.index_count,
                r.base_vertex,
                first..end,
            );
            st.draw_calls += 1;
            // plugin.cpp:3526-3560 (ghostRedrawBegin): the ghost's blended draw once more in the colour.
            if tint && matches!(class, MaterialClass::AlphaBlend | MaterialClass::Additive) {
                let one_sided = glass || class == MaterialClass::Additive || shading & SHADING_ONE_SIDED != 0;
                pass.set_pipeline(&self.pipes.ghost_tint[usize::from(one_sided)]);
                pass.draw_indexed(r.first_index..r.first_index + r.index_count, r.base_vertex, first..end);
                st.draw_calls += 1;
            }
        }
    }

    /// The packs of the compare split's other side; empty: the game's image, and their targets are freed.
    pub fn set_other_packs(&mut self, list: Vec<crate::pack::ActivePack>, reset_history: bool) {
        if !crate::MODS {
            return;
        }
        self.other_list = list.clone();
        if list.is_empty() {
            self.other_packs = None;
            return;
        }
        let p = self.other_packs.get_or_insert_with(|| crate::pack::Packs::new(&self.device, &self.queue, self.format, self.caps.samples));
        if reset_history {
            p.reset_history();
        }
        // The same packs run on the first side, which reports a failure.
        p.set(&self.device, &self.queue, list);
    }

    /// The frame for the other side of photo mode's compare split: with [`Self::set_other_packs`]'s look, or as without
    /// the shader packs. In its own submission, before [`Self::render`] draws the same frame.
    pub fn render_other(&mut self, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, camera: &Camera, dynamic: &[DynamicObject]) {
        // The packs' targets wait aside: the next render uses them again.
        let packs = std::mem::replace(&mut self.packs, self.other_packs.take());
        let list = std::mem::replace(&mut self.pack_list, std::mem::take(&mut self.other_list));
        let plain = self.packs.is_none();
        let photo = self.photo;
        // plugin.cpp:985: the game's image takes the lens and nothing else, not even the sharpening.
        if plain && let Some(v) = &mut self.photo {
            v.plain.sharpen = 0.0;
        }
        let jitter = self.taa_jitter_index;
        self.other_side = true;
        let game_hdr = self.game_hdr.take();
        let mat_mask = self.mat_mask.take();
        self.select_view(1);
        self.skip_frame_updates = true;
        self.render(encoder, target, camera, dynamic);
        self.skip_frame_updates = false;
        self.select_view(0);
        self.other_side = false;
        self.taa_jitter_index = jitter;
        self.other_packs = std::mem::replace(&mut self.packs, packs);
        self.other_list = std::mem::replace(&mut self.pack_list, list);
        self.photo = photo;
        self.game_hdr = game_hdr;
        self.mat_mask = mat_mask;
    }

    /// Renders into an own texture and reads it back as RGBA8. Blocks on the GPU.
    pub fn capture(
        &mut self,
        camera: &Camera,
        dynamic: &[DynamicObject],
    ) -> Result<(u32, u32, Vec<u8>), String> {
        let (w, h) = self.fsr.full;
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("tmf-render-capture"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        if self.capture_frames() == 2 {
            // The flares' occlusion results lag a frame; a still takes them from its own camera first.
            let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("tmf-render-capture-sun") });
            self.render(&mut enc, &view, camera, dynamic);
            self.queue.submit(Some(enc.finish()));
            self.sun_occ.reset();
        }
        self.flare_settle = true;
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("tmf-render-capture"),
            });
        self.render(&mut enc, &view, camera, dynamic);
        let rgba = read_back(&self.device, &self.queue, enc, &tex, self.format)?;
        Ok((w, h, rgba))
    }

    /// The last frame's float game image (the main pass's resolved target while the TMVS chain runs with GameHdr)
    /// as RGBA half floats, rows top-down; `None` without it.
    pub fn read_game_hdr(&self) -> Result<Option<(u32, u32, Vec<u8>)>, String> {
        let Some(g) = &self.game_hdr else { return Ok(None) };
        let tex = g.scene.texture();
        let (w, h) = (tex.width(), tex.height());
        let row = w * 8;
        let padded = row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tmf-render-game-hdr-readback"),
            size: u64::from(padded) * u64::from(h),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("tmf-render-game-hdr-readback") });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: Some(h) },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        self.queue.submit(Some(enc.finish()));
        let (tx, rx) = std::sync::mpsc::channel();
        buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| format!("GPU: {e}"))?;
        rx.recv().map_err(|e| format!("Readback: {e}"))?.map_err(|e| format!("Readback: {e}"))?;
        let data = buf.slice(..).get_mapped_range().map_err(|e| format!("Readback: {e:?}"))?;
        let mut out = Vec::with_capacity((row * h) as usize);
        for y in 0..h as usize {
            out.extend_from_slice(&data[y * padded as usize..][..row as usize]);
        }
        drop(data);
        buf.unmap();
        Ok(Some((w, h, out)))
    }
}

/// Reads `tex` back after the commands in `enc`; alpha is forced to 255.
pub fn read_back(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    mut enc: wgpu::CommandEncoder,
    tex: &wgpu::Texture,
    format: wgpu::TextureFormat,
) -> Result<Vec<u8>, String> {
    let (w, h) = (tex.width(), tex.height());
    let padded =
        (w * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("tmf-render-readback"),
        size: u64::from(padded) * u64::from(h),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(Some(enc.finish()));
    let (tx, rx) = std::sync::mpsc::channel();
    buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| format!("GPU: {e}"))?;
    rx.recv()
        .map_err(|e| format!("Readback: {e}"))?
        .map_err(|e| format!("Readback: {e}"))?;
    let data = buf
        .slice(..)
        .get_mapped_range()
        .map_err(|e| format!("Readback: {e:?}"))?;
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for row in 0..h as usize {
        rgba.extend_from_slice(&data[row * padded as usize..][..(w * 4) as usize]);
    }
    drop(data);
    buf.unmap();
    let bgra = matches!(
        format,
        wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
    );
    for px in rgba.as_chunks_mut::<4>().0 {
        if bgra {
            px.swap(0, 2);
        }
        px[3] = 255;
    }
    Ok(rgba)
}

/// The main pass's target while the TMVS chain runs with GameHdr (plugin.cpp:2902: the main camera draws into an
/// A16B16G16R16F target, multisampled like the frame, resolved at its end). It holds the values the frame's format
/// would (display values on a format without linear light, as the game's own float target does).
pub(crate) const GAME_HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

struct GameHdr {
    size: (u32, u32),
    samples: u32,
    msaa: Option<wgpu::TextureView>,
    scene: wgpu::TextureView,
    /// The original's post chain (media grade and fade) into float when it runs without the improved passes.
    out: Option<wgpu::TextureView>,
}

impl GameHdr {
    fn new(device: &Dev, size: (u32, u32), samples: u32) -> Self {
        GameHdr {
            size,
            samples,
            msaa: (samples > 1).then(|| game_hdr_target(device, "tmf-render-game-hdr-msaa", size, samples)),
            scene: game_hdr_target(device, "tmf-render-game-hdr", size, 1),
            out: None,
        }
    }
}

fn game_hdr_target(device: &Dev, label: &str, size: (u32, u32), samples: u32) -> wgpu::TextureView {
    let usage = if samples > 1 {
        wgpu::TextureUsages::RENDER_ATTACHMENT
    } else {
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC
    };
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: size.0.max(1), height: size.1.max(1), depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format: GAME_HDR_FORMAT,
            usage,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

/// Targets that store linear light: sRGB formats (encoded on write) and float formats.
pub(crate) fn linear_target(format: wgpu::TextureFormat) -> bool {
    format != format.remove_srgb_suffix() || format == wgpu::TextureFormat::Rgba16Float
}

/// Bindless needs binding arrays with non-uniform indexing and `slots` array entries per stage. Without it the
/// renderer binds the textures per material; `TMF_NO_BINDLESS` forces that path (comparison runs).
fn bindless_support(features: wgpu::Features, limits: &wgpu::Limits, slots: u32) -> bool {
    let mut missing = Vec::new();
    if !features.contains(wgpu::Features::TEXTURE_BINDING_ARRAY) {
        missing.push("TEXTURE_BINDING_ARRAY".to_string());
    }
    if !features.contains(wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING) {
        missing.push("SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING".to_string());
    }
    if limits.max_binding_array_elements_per_shader_stage < slots {
        missing.push(format!(
            "max_binding_array_elements_per_shader_stage {} < {slots}",
            limits.max_binding_array_elements_per_shader_stage
        ));
    }
    if std::env::var_os("TMF_NO_BINDLESS").is_some() {
        missing.push("TMF_NO_BINDLESS set".to_string());
    }
    if !missing.is_empty() {
        eprintln!("Textures per material (no bindless): {}", missing.join(", "));
    }
    missing.is_empty()
}

/// Per-material texture bindings without bindless: diffuse, specular, occlusion, lighting, fresnel and normal
/// slot of the material, then the headlight mask (see `shader_source`).
const FB_TEXTURES: usize = 7;

fn material_bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    views: &[&wgpu::TextureView; FB_TEXTURES],
    slots: [u32; 8],
) -> wgpu::BindGroup {
    let buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("tmf-render-material-slots"),
        contents: bytemuck::cast_slice(&slots),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let mut entries: Vec<wgpu::BindGroupEntry> = views
        .iter()
        .enumerate()
        .map(|(k, v)| wgpu::BindGroupEntry { binding: k as u32, resource: wgpu::BindingResource::TextureView(v) })
        .collect();
    entries.push(wgpu::BindGroupEntry { binding: FB_TEXTURES as u32, resource: buf.as_entire_binding() });
    device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("tmf-render-material-textures"), layout, entries: &entries })
}

/// WGSL source; the texture binding is either a bindless array or one texture per bind group.
pub(crate) fn shader_source(bindless: bool, slots: u32) -> String {
    // aux_tex: uv2 maps without anisotropy; tex_level: tables read at mip 0 (any control flow).
    // Without bindless only the draw's diffuse texture is bound and aux slots stay 0.
    let textures_decl = if bindless {
        format!(
            "@group(1) @binding(0) var textures: binding_array<texture_2d<f32>, {slots}>;
             fn albedo_tex(slot: u32, uv: vec2<f32>) -> vec4<f32> {{ return textureSampleBias(textures[slot], samp, uv, g.scale.x); }}
             fn albedo_bias(slot: u32, uv: vec2<f32>, bias: f32) -> vec4<f32> {{ return textureSampleBias(textures[slot], samp, uv, g.scale.x + bias); }}
             fn aux_tex(slot: u32, uv: vec2<f32>) -> vec4<f32> {{ return textureSampleBias(textures[slot], lin_samp, uv, g.scale.x); }}
             fn aux_grad(slot: u32, uv: vec2<f32>, gx: vec2<f32>, gy: vec2<f32>) -> vec4<f32> {{ return textureSampleGrad(textures[slot], lin_samp, uv, gx * g.scale.y, gy * g.scale.y); }}
             fn tex_level(slot: u32, uv: vec2<f32>) -> vec4<f32> {{ return textureSampleLevel(textures[slot], lm_samp, uv, 0.0); }}
             fn tex_mean(slot: u32) -> vec4<f32> {{ return textureSampleLevel(textures[slot], lm_samp, vec2<f32>(0.5), 16.0); }}"
        )
    } else {
        // Per material: the texture of each slot field at a fixed binding, `fb_slots` names their slots (same order).
        // A draw is one material, so the branches are uniform across it.
        let mut d = String::from(
            "@group(1) @binding(0) var tex: texture_2d<f32>;
             @group(1) @binding(1) var tex1: texture_2d<f32>;
             @group(1) @binding(2) var tex2: texture_2d<f32>;
             @group(1) @binding(3) var tex3: texture_2d<f32>;
             @group(1) @binding(4) var tex4: texture_2d<f32>;
             @group(1) @binding(5) var tex5: texture_2d<f32>;
             @group(1) @binding(6) var tex6: texture_2d<f32>;
             @group(1) @binding(7) var<uniform> fb_slots: array<vec4<u32>, 2>;
             fn fb_index(slot: u32) -> u32 {
                 for (var k = 0u; k < 7u; k++) { if (fb_slots[k / 4u][k % 4u] == slot) { return k; } }
                 return 7u;
             }",
        );
        for (name, sig, call, miss) in [
            ("albedo_tex", "uv: vec2<f32>", "textureSampleBias(T, samp, uv, g.scale.x)", "textureSampleBias(tex, samp, uv, g.scale.x)"),
            (
                "albedo_bias",
                "uv: vec2<f32>, bias: f32",
                "textureSampleBias(T, samp, uv, g.scale.x + bias)",
                "textureSampleBias(tex, samp, uv, g.scale.x + bias)",
            ),
            ("aux_tex", "uv: vec2<f32>", "textureSampleBias(T, lin_samp, uv, g.scale.x)", "vec4<f32>(1.0)"),
            (
                "aux_grad",
                "uv: vec2<f32>, gx: vec2<f32>, gy: vec2<f32>",
                "textureSampleGrad(T, lin_samp, uv, gx * g.scale.y, gy * g.scale.y)",
                "vec4<f32>(1.0)",
            ),
            ("tex_level", "uv: vec2<f32>", "textureSampleLevel(T, lm_samp, uv, 0.0)", "vec4<f32>(1.0)"),
            ("tex_mean", "", "textureSampleLevel(T, lm_samp, vec2<f32>(0.5), 16.0)", "vec4<f32>(0.5)"),
        ] {
            let sep = if sig.is_empty() { "" } else { ", " };
            d.push_str(&format!("\nfn {name}(slot: u32{sep}{sig}) -> vec4<f32> {{\n    switch fb_index(slot) {{\n"));
            for (k, t) in ["tex", "tex1", "tex2", "tex3", "tex4", "tex5", "tex6"].iter().enumerate() {
                d.push_str(&format!("        case {k}u: {{ return {}; }}\n", call.replace('T', t)));
            }
            d.push_str(&format!("        default: {{ return {miss}; }}\n    }}\n}}\n"));
        }
        d
    };
    let body = include_str!("shader.wgsl").replace("//#TEXTURES", &textures_decl);
    if bindless {
        format!(
            "enable wgpu_binding_array;
{body}"
        )
    } else {
        body
    }
}

/// Sampler of the diffuse map in the upper half of the class word (shader.wgsl `mat_tex`): mip bias in sixteenths, address modes.
fn sampling_bits(d: &MaterialDesc) -> u32 {
    u32::from((d.lod_bias * 16.0).round().clamp(-127.0, 127.0) as i8 as u8) << 24 | (d.tex_address & 15) << 16
}

/// Car glass with the `car_glass` shading (shader.wgsl). Not the Stadium car: there the reference capture of the
/// original shows a dark screen, which the old shading matches better than this one (light blue).
fn car_glass(d: &MaterialDesc) -> bool {
    d.shader.contains("CarGlass") && d.bitmap("Translucent").is_some_and(|t| !t.contains("StadiumCar"))
}

/// Class (`None`: not drawn) and diffuse bitmap of a scene material: from the material GBX when
/// the source can describe it, else from `bitmap_paths` and name rules.
pub fn material_setup(
    source: &dyn TextureSource,
    m: &tmf_scene::Material,
) -> (Option<MaterialClass>, Option<String>) {
    setup_from(m, describe(source, m).as_ref())
}

pub(crate) fn describe(source: &dyn TextureSource, m: &tmf_scene::Material) -> Option<MaterialDesc> {
    (!m.source_path.is_empty())
        .then(|| source.describe_material(&m.source_path))
        .flatten()
}

/// Texture coordinate set the material's shader reads the lightmap (`TcLightGenP` / `TcPreLightGen`) from: the
/// coord_index of its `PreLightGen` apply (e.g. `Grass PC3` and `PDiff_Spec_Nrm CSpecSoft` 0, `Grass TOcc`,
/// `SoilGen21` and `PDiff_Spec_Nrm TOcc CSpecSoft` 1, TDiff 2). Without that apply: TEXCOORD2 for the Techno2
/// block shaders (TOcc, TLight) and SoilFix; the rest keeps the coverage pick of `tmf_lightmap::prepare`.
fn lightmap_uv_set(d: &MaterialDesc) -> Option<usize> {
    if d.lightmap_set.is_some() {
        return d.lightmap_set;
    }
    let stem = d.shader.rsplit(['\\', '/']).next().unwrap_or("");
    (stem.starts_with("TDiff") || stem.starts_with("T2 Diff") || stem.starts_with("SoilFix")).then_some(2)
}

fn shading_of(d: &MaterialDesc) -> u32 {
    let stem = d.shader.rsplit(['\\', '/']).next().unwrap_or("");
    if d.cspec() {
        SHADING_LEGACY
    } else if (stem.starts_with("TDiff") || stem.starts_with("PDiff_Spec")) && d.bitmap("Specular").is_some() {
        // `PDiff_Spec_Nrm [TOcc] CSpecSoft PC3` runs the same pixel shader (`TDiff_Spec_Nrm TOcc CSpecSoft PC3.PHlsl.Txt`,
        // referenced by the shader file), only its vertex shader differs.
        if d.bitmap("Normal").is_some() { SHADING_BLOCK_NRM } else { SHADING_BLOCK }
    } else if stem.starts_with("TSelfI TDiffA") && d.bitmap("Advert").is_some() {
        SHADING_SELF_ILLUM
    } else if stem.contains("Grass") && d.bitmap("Blend1").is_some() {
        SHADING_GRASS
    } else {
        SHADING_LEGACY
    }
}

fn setup_from(
    m: &tmf_scene::Material,
    desc: Option<&MaterialDesc>,
) -> (Option<MaterialClass>, Option<String>) {
    let world = tmf_scene::RenderLayer::World;
    let from_list = pick_diffuse(&m.bitmap_paths)
        .map(|i| m.bitmap_paths[i].clone())
        .filter(|s| !s.is_empty());
    match desc {
        Some(d) => {
            // Car glass: the shader's `Diffuse` default is a cube map; the colour map is `Translucent`
            // (`CarGlassMultiSpecPC3` pass 1).
            let glass = car_glass(d).then(|| d.bitmap("Translucent")).flatten().map(str::to_string);
            (classify_desc(m, d, world), glass.or(from_list).or_else(|| d.diffuse().map(str::to_string)))
        }
        None => (Some(classify(m, world)), from_list),
    }
}

fn dyn_gpu_material(m: &DynamicMaterial, slot: u32) -> GpuMaterial {
    GpuMaterial {
        color: m.color,
        slot,
        class: m.class.index(),
        flags: 0,
        alpha_ref: 0.5,
        spec_slot: 0,
        shading: SHADING_LEGACY,
        occ_slot: 0,
        light_slot: 0,
        fresnel_slot: 0,
        amb_layer: 0,
        refl_layer: 0,
        normal_slot: 0,
    }
}

fn set_aux(m: &mut GpuMaterial, kind: AuxMap, slot: u32) {
    match kind {
        AuxMap::Specular => m.spec_slot = slot,
        AuxMap::Occlusion => m.occ_slot = slot,
        AuxMap::Lighting => m.light_slot = slot,
        AuxMap::Fresnel => m.fresnel_slot = slot,
        AuxMap::Normal => m.normal_slot = slot,
    }
}

/// A directx perspective (left- or right-handed, depth 0..1) with its far plane at most `far`.
fn limit_far(proj: Mat4, far: f32) -> Mat4 {
    let (zz, wz) = (proj.z_axis.z, proj.w_axis.z);
    if zz == 0.0 {
        return proj;
    }
    let near = (wz / zz).abs();
    let own = if (zz.abs() - 1.0).abs() < 1e-7 { f32::INFINITY } else { zz.abs() * near / (zz.abs() - 1.0) };
    if own <= far || far <= near {
        return proj;
    }
    let mut p = proj;
    p.z_axis.z = zz.signum() * far / (far - near);
    p.w_axis.z = -near * far / (far - near);
    p
}

fn make_lm_sampler(device: &wgpu::Device, anisotropy: u16) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("tmf-render-lm-sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        anisotropy_clamp: anisotropy.clamp(1, 16),
        ..Default::default()
    })
}

fn make_sampler(device: &wgpu::Device, anisotropy: u16) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("tmf-render-sampler"),
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::Repeat,
        address_mode_w: wgpu::AddressMode::Repeat,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        anisotropy_clamp: anisotropy.clamp(1, 16),
        ..Default::default()
    })
}

/// Samplers: aniso (albedo), clamp (lightmap, cubes, tables), repeat without aniso (uv2 maps).
fn make_bind0(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    (globals, materials): (&wgpu::Buffer, &wgpu::Buffer),
    [sampler, lm_sampler, lin_sampler]: [&wgpu::Sampler; 3],
    [lm_view, reflection, refraction]: [&wgpu::TextureView; 3],
    env: &[wgpu::TextureView; 3],
    (shadow, shadow_sampler): (&wgpu::TextureView, &wgpu::Sampler),
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("tmf-render-bind0"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: materials.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::Sampler(lm_sampler),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::TextureView(lm_view),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::TextureView(&env[0]),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                resource: wgpu::BindingResource::TextureView(&env[1]),
            },
            wgpu::BindGroupEntry {
                binding: 7,
                resource: wgpu::BindingResource::TextureView(&env[2]),
            },
            wgpu::BindGroupEntry {
                binding: 8,
                resource: wgpu::BindingResource::Sampler(lin_sampler),
            },
            wgpu::BindGroupEntry {
                binding: 9,
                resource: wgpu::BindingResource::TextureView(reflection),
            },
            wgpu::BindGroupEntry {
                binding: 10,
                resource: wgpu::BindingResource::TextureView(refraction),
            },
            wgpu::BindGroupEntry {
                binding: 11,
                resource: wgpu::BindingResource::TextureView(shadow),
            },
            wgpu::BindGroupEntry {
                binding: 12,
                resource: wgpu::BindingResource::Sampler(shadow_sampler),
            },
        ],
    })
}

/// The sun shadow map, a 1x1 stand-in bound while the map itself is the render target, and the
/// comparison sampler.
struct ShadowMap {
    /// One array (sampled) and one view per layer (render targets), see `shadow_layers`.
    view: wgpu::TextureView,
    layers: Vec<wgpu::TextureView>,
    size: u32,
    dummy: wgpu::TextureView,
    sampler: wgpu::Sampler,
    /// `bind0` with `dummy` in place of the map, for the shadow passes of cascade 0 and 1
    /// (each with its own globals).
    pass_bind: [Option<wgpu::BindGroup>; 5],
}

impl ShadowMap {
    fn new(device: &Dev, size: u32, count: u32) -> Self {
        let depth = |label, size| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: count },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let array = |t: &wgpu::Texture| {
            t.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            })
        };
        let map = depth("tmf-render-shadow", size);
        let layer = |k| {
            map.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: k,
                array_layer_count: Some(1),
                ..Default::default()
            })
        };
        Self {
            view: array(&map),
            layers: (0..count).map(layer).collect(),
            size,
            dummy: array(&depth("tmf-render-shadow-dummy", 1)),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("tmf-render-shadow-sampler"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                compare: Some(wgpu::CompareFunction::LessEqual),
                ..Default::default()
            }),
            pass_bind: [const { None }; 5],
        }
    }
}

/// Sphere around the car and the ground its shadow can fall on: a 2.5 m high caster's shadow
/// runs away from the sun for 2.5 / tan(elevation), capped at 80 m.
pub(crate) fn shadow_reach(sun_dir: Vec3, focus: Vec3) -> (Vec3, f32) {
    let d = sun_dir.normalize_or_zero();
    let flat = Vec3::new(d.x, 0.0, d.z);
    let len = (2.5 * flat.length() / d.y.max(0.03)).min(80.0);
    let away = -flat.normalize_or_zero() * (len * 0.5);
    (focus + away, len * 0.5 + SHADOW_EXTENT * std::f32::consts::SQRT_2)
}

/// Camera of a lamp at `pos` that sees the sphere around the car's `centre`; `None` from inside it.
fn car_lamp_view_proj(pos: Vec3, centre: Vec3) -> Option<Mat4> {
    let d = pos.distance(centre);
    if d <= CAR_LAMP_RADIUS * 1.1 {
        return None;
    }
    let up = if ((pos - centre) / d).y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
    let view = glam::camera::rh::view::look_at_mat4(pos, centre, up);
    // 1.05: the shader leaves a margin for the filter.
    let fov = 2.0 * (CAR_LAMP_RADIUS / d).asin() * 1.05;
    let proj = glam::camera::rh::proj::directx::perspective(fov, 1.0, (d - CAR_LAMP_RADIUS).max(0.1), d + CAR_LAMP_RADIUS);
    Some(proj * view)
}

/// Orthographic sun view around `focus`, snapped to whole shadow texels against shimmering.
/// `None` with the sun at or below the horizon.
/// The neighbours in `all` that pass `test`, each stretch once.
fn runs_of(all: std::ops::Range<u32>, test: impl Fn(u32) -> bool) -> impl Iterator<Item = std::ops::Range<u32>> {
    let mut at = all.start;
    std::iter::from_fn(move || {
        while at < all.end && !test(at) {
            at += 1;
        }
        let first = at;
        while at < all.end && test(at) {
            at += 1;
        }
        (first < at).then_some(first..at)
    })
}

/// No caster: every receiver is outside.
const EMPTY_CASTER_BOUNDS: ([f32; 4], f32) = ([2.0, 2.0, -1.0, -1.0], 2.0);

/// Light-space bounds of the meshes a cascade draws (transform, local AABB): uv rectangle grown by `grow`,
/// and the nearest depth less a margin for float rounding. A receiver outside the rectangle or in front of
/// that depth finds only the cleared map (or farther depths, the pass biases away) in every filter tap,
/// so the shader skips the taps: same result, exactly 1.
fn caster_bounds(vp: Mat4, casters: impl Iterator<Item = (Mat4, Vec3, Vec3)>, grow: f32) -> ([f32; 4], f32) {
    let (mut lo, mut hi, mut z) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN), f32::MAX);
    for (m, a, b) in casters {
        let to_light = vp * m;
        for k in 0..8 {
            let c = Vec3::new(
                if k & 1 == 0 { a.x } else { b.x },
                if k & 2 == 0 { a.y } else { b.y },
                if k & 4 == 0 { a.z } else { b.z },
            );
            let p = to_light.project_point3(c);
            let uv = Vec2::new(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
            lo = lo.min(uv);
            hi = hi.max(uv);
            z = z.min(p.z);
        }
    }
    if z == f32::MAX {
        return EMPTY_CASTER_BOUNDS;
    }
    ([lo.x - grow, lo.y - grow, hi.x + grow, hi.y + grow], z - 1e-5)
}

fn shadow_view_proj(sun_dir: Vec3, focus: Vec3, extent: f32, size: u32) -> Option<Mat4> {
    let d = sun_dir.normalize_or_zero();
    if d.y < 0.03 {
        return None;
    }
    let up = if d.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
    let view = glam::camera::rh::view::look_at_mat4(focus + d * 200.0, focus, up);
    let e = extent;
    let proj = glam::camera::rh::proj::directx::orthographic(-e, e, -e, e, 1.0, 400.0);
    let o = (proj * view).project_point3(Vec3::ZERO);
    let half = size as f32 * 0.5;
    let snap = |v: f32| (v * half).round() / half - v;
    let fix = Mat4::from_translation(Vec3::new(snap(o.x), snap(o.y), 0.0));
    Some(fix * proj * view)
}

/// How far the view reaches from the camera up to `FINE_SPLIT_FAR`: along the ground and up or down (m).
fn fine_reach(camera: &Camera) -> [f32; 2] {
    let turn = camera.view.transpose();
    let (tx, ty) = (1.0 / camera.proj.x_axis.x.abs(), 1.0 / camera.proj.y_axis.y.abs());
    let mut reach = [0.0f32; 2];
    for (x, y) in [(tx, ty), (-tx, ty), (tx, -ty), (-tx, -ty)] {
        let p = turn.transform_vector3(Vec3::new(x, y, -1.0)) * FINE_SPLIT_FAR;
        reach = [reach[0].max(p.x.hypot(p.z)), reach[1].max(p.y.abs())];
    }
    reach
}

/// `need` in whole steps; a reach that still suffices stays until it is two steps too wide.
fn hold_reach(now: [i32; 2], need: [f32; 2]) -> [i32; 2] {
    std::array::from_fn(|k| {
        let n = (need[k] / FINE_REACH_STEP).ceil().min(1e3) as i32;
        if n <= now[k] && now[k] < n + 2 { now[k] } else { n }
    })
}

/// Half size of the fine cascade for a `reach` in steps: its up axis sees heights at cos and the ground at sin of the sun's
/// elevation. Room for the snapped centre and the edge the shader leaves out (0.96); never wider than the fixed size.
fn fine_half(sun_dir: Vec3, reach: [i32; 2]) -> Vec2 {
    let d = sun_dir.normalize_or_zero();
    let [ground, up] = reach.map(|r| r as f32 * FINE_REACH_STEP);
    let off = FINE_SPLIT_SNAP * 0.5 * 3f32.sqrt();
    let y = (up * d.x.hypot(d.z) + ground * d.y).min(ground.hypot(up));
    ((Vec2::new(ground, y) + off) / 0.96).min(Vec2::splat(FINE_SHADOW_EXTENT))
}

/// Orthographic sun view of a static sun map around `centre`, half width and height `e`; the eye sits far up the sun direction so that
/// casters towards a low sun stay inside the depth range. `None` with the sun at or below the horizon.
fn static_shadow_view_proj(sun_dir: Vec3, centre: Vec3, e: Vec2, size: u32) -> Option<Mat4> {
    let d = sun_dir.normalize_or_zero();
    if d.y < 0.03 {
        return None;
    }
    let up = if d.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
    let view = glam::camera::rh::view::look_at_mat4(centre + d * STATIC_SHADOW_EYE, centre, up);
    let proj = glam::camera::rh::proj::directx::orthographic(-e.x, e.x, -e.y, e.y, 1.0, 2.0 * STATIC_SHADOW_EYE);
    let o = (proj * view).project_point3(Vec3::ZERO);
    let half = size as f32 * 0.5;
    let snap = |v: f32| (v * half).round() / half - v;
    let fix = Mat4::from_translation(Vec3::new(snap(o.x), snap(o.y), 0.0));
    Some(fix * proj * view)
}

/// The block of every scene instance by its place: runs of consecutive instances with one origin.
fn blocks_by_origin(instances: &[tmf_scene::Instance]) -> Vec<u32> {
    let mut block = 0;
    let mut last = None;
    instances
        .iter()
        .map(|i| {
            let t = i.transform[3];
            let at = [t[0], t[1], t[2]].map(|v| (v * 20.0).round() as i32);
            block += u32::from(last.replace(at).is_some_and(|l| l != at));
            block
        })
        .collect()
}

fn make_targets(
    device: &Dev,
    format: wgpu::TextureFormat,
    size: (u32, u32),
    samples: u32,
    sampled_depth: bool,
) -> (wgpu::TextureView, Option<wgpu::TextureView>) {
    let ext = wgpu::Extent3d {
        width: size.0,
        height: size.1,
        depth_or_array_layers: 1,
    };
    let mk = |label, format, usage| {
        device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: ext,
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&wgpu::TextureViewDescriptor::default())
    };
    let depth_usage = if sampled_depth {
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING
    } else {
        wgpu::TextureUsages::RENDER_ATTACHMENT
    };
    (
        mk("tmf-render-depth", DEPTH_FORMAT, depth_usage),
        (samples > 1).then(|| mk("tmf-render-msaa", format, wgpu::TextureUsages::RENDER_ATTACHMENT)),
    )
}

/// The six faces of a cube image (`mips[face * levels + level]`), prepared for upload.
/// `round`: the device has no BC (see [`crate::texture::prepare_for_gpu`]).
fn cube_faces(img: &TextureImage, bc_supported: bool, round: bool) -> Option<Vec<PreparedTexture>> {
    let levels = img.mips.len() / 6;
    if levels == 0 || img.width != img.height {
        return None;
    }
    (0..6)
        .map(|f| {
            let face = TextureImage {
                format: img.format,
                width: img.width,
                height: img.height,
                mips: img.mips[f * levels..(f + 1) * levels].to_vec(),
                cube: false,
            };
            crate::texture::prepare_with(face, bc_supported, TextureQuality::Full, round).ok()
        })
        .collect()
}

/// Cube array with one layer per usable image and the layer of each input. Unusable or
/// mismatching inputs, and inputs beyond `max_texture_array_layers`, get a neutral grey layer
/// without specular alpha (then all layers are RGBA8). `None` if no input is a complete cube.
pub(crate) fn upload_cube_array(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    images: Vec<TextureImage>,
    bc_supported: bool,
) -> Option<(wgpu::TextureView, Vec<u32>)> {
    let shape = |f: &[PreparedTexture]| (f[0].format, f[0].width);
    let max_cubes = (device.limits().max_texture_array_layers / 6).max(2) as usize;
    let mut bc = bc_supported;
    let (format, size, used, layer_of, neutral) = loop {
        let mut faces: Vec<Option<Vec<PreparedTexture>>> =
            images.iter().map(|i| cube_faces(i, bc, !bc_supported)).collect();
        // larger cubes (HardSpecA 256 vs Soft 128) drop their top mips to the smallest size
        let size = faces.iter().flatten().map(|f| f[0].width).min()?;
        for f in faces.iter_mut().flatten() {
            while f[0].width > size && f[0].mips.len() > 1 {
                for p in f.iter_mut() {
                    p.mips.remove(0);
                    p.width = (p.width / 2).max(1);
                    p.height = (p.height / 2).max(1);
                }
            }
        }
        let (format, size) = faces.iter().flatten().map(|f| shape(f)).next()?;
        let mut used: Vec<Vec<PreparedTexture>> = Vec::new();
        let mut neutral = false;
        let mut layer_of = Vec::with_capacity(faces.len());
        for f in faces {
            match f {
                Some(f) if shape(&f) == (format, size) && used.len() + 1 < max_cubes => {
                    used.push(f);
                    layer_of.push(used.len() as u32 - 1);
                }
                _ => {
                    neutral = true;
                    layer_of.push(u32::MAX);
                }
            }
        }
        if neutral && bc && format.block_bytes().is_some() {
            bc = false;
            continue;
        }
        break (format, size, used, layer_of, neutral);
    };
    if images.len() > max_cubes {
        eprintln!(
            "tmf-render: {} environment cubes, the device holds {max_cubes}; the rest are neutral",
            images.len()
        );
    }
    let mut used = used;
    let layer_of: Vec<u32> = if neutral {
        let levels = used.iter().flat_map(|f| f.iter().map(|p| p.mips.len())).min()?;
        let grey = PreparedTexture {
            format,
            width: size,
            height: size,
            mips: (0..levels)
                .map(|l| [128u8, 128, 128, 0].repeat(((size >> l).max(1) as usize).pow(2)))
                .collect(),
        };
        let n = used.len() as u32;
        used.push((0..6).map(|_| grey.clone()).collect());
        layer_of.into_iter().map(|l| if l == u32::MAX { n } else { l }).collect()
    } else {
        layer_of
    };
    let used: Vec<&Vec<PreparedTexture>> = used.iter().collect();
    let levels = used
        .iter()
        .flat_map(|f| f.iter().map(|p| p.mips.len()))
        .min()?;
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("tmf-render-cubes"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 6 * used.len() as u32,
        },
        mip_level_count: levels as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: format.wgpu(),
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: Some(wgpu::TextureViewDimension::CubeArray),
    });
    for (f, face) in used.iter().flat_map(|l| l.iter()).enumerate() {
        for (level, data) in face.mips.iter().take(levels).enumerate() {
            let w = (size >> level).max(1);
            let (bytes_per_row, rows, e) = match format.block_bytes() {
                Some(bb) => (w.div_ceil(4) * bb as u32, w.div_ceil(4), w.div_ceil(4) * 4),
                None => (w * 4, w, w),
            };
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &tex,
                    mip_level: level as u32,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: f as u32,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(rows),
                },
                wgpu::Extent3d {
                    width: e,
                    height: e,
                    depth_or_array_layers: 1,
                },
            );
        }
    }
    let view = tex.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::CubeArray),
        ..Default::default()
    });
    Some((view, layer_of))
}

fn texture_size(t: &wgpu::Texture) -> u64 {
    let f = t.format();
    let (bw, bh) = f.block_dimensions();
    let block = u64::from(f.block_copy_size(None).unwrap_or(4));
    (0..t.mip_level_count())
        .map(|l| {
            let (w, h) = ((t.width() >> l).max(1), (t.height() >> l).max(1));
            u64::from(w.div_ceil(bw)) * u64::from(h.div_ceil(bh)) * block * u64::from(t.depth_or_array_layers())
        })
        .sum()
}

/// BC levels are rounded up to whole blocks.
/// Rewrites every level of an `Rgba8` texture of the same size.
fn write_rgba_mips(queue: &wgpu::Queue, tex: &wgpu::Texture, width: u32, height: u32, mips: &[Vec<u8>]) {
    for (level, data) in mips.iter().enumerate() {
        let (w, h) = ((width >> level).max(1), (height >> level).max(1));
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: tex, mip_level: level as u32, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            data,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
    }
}

pub(crate) fn upload_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    p: &PreparedTexture,
    label: &str,
) -> wgpu::Texture {
    upload_texture_by(device, queue, p, label, usize::MAX)
}

/// [`upload_texture`] for a large texture beside a running frame loop: 16 MiB per submission, so no frame waits for all
/// of it.
fn upload_texture_in_strips(device: &wgpu::Device, queue: &wgpu::Queue, p: &PreparedTexture, label: &str) -> wgpu::Texture {
    upload_texture_by(device, queue, p, label, 16 << 20)
}

fn upload_texture_by(device: &wgpu::Device, queue: &wgpu::Queue, p: &PreparedTexture, label: &str, strip: usize) -> wgpu::Texture {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: p.width,
            height: p.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: p.mips.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: p.format.wgpu(),
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    for (level, data) in p.mips.iter().enumerate() {
        let (w, h) = ((p.width >> level).max(1), (p.height >> level).max(1));
        let (bytes_per_row, rows, ew, eh) = match p.format.block_bytes() {
            Some(bb) => (
                w.div_ceil(4) * bb as u32,
                h.div_ceil(4),
                w.div_ceil(4) * 4,
                h.div_ceil(4) * 4,
            ),
            None => (w * 4, h, w, h),
        };
        debug_assert!(p.format != TexFormat::Rgba8 || data.len() >= (w * h * 4) as usize);
        // `rows` counts rows of blocks for the compressed formats.
        let texels = eh / rows;
        let step = (strip / bytes_per_row as usize).clamp(1, rows as usize) as u32;
        for y in (0..rows).step_by(step as usize) {
            let n = step.min(rows - y);
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &tex,
                    mip_level: level as u32,
                    origin: wgpu::Origin3d { x: 0, y: y * texels, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                &data[y as usize * bytes_per_row as usize..],
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bytes_per_row), rows_per_image: Some(n) },
                wgpu::Extent3d { width: ew, height: n * texels, depth_or_array_layers: 1 },
            );
            if step < rows {
                queue.submit([]);
            }
        }
    }
    tex
}

#[derive(Clone, Copy)]
struct PipeDesc<'a> {
    label: &'a str,
    vs: &'a str,
    fs: &'a str,
    blend: Option<wgpu::BlendState>,
    depth_write: bool,
    compare: wgpu::CompareFunction,
    cull: Option<wgpu::Face>,
    a2c: bool,
    polygon: wgpu::PolygonMode,
    buffers: bool,
    bias: wgpu::DepthBiasState,
    /// `SHADING_*` fixed for this pipeline; `None`: read from the material.
    shading: Option<u32>,
    /// Lean pipeline (`LEAN` in the shader).
    lean: bool,
    /// `SAMPLED` in the shader.
    sampled: bool,
    color_writes: wgpu::ColorWrites,
    /// One sample into `crate::added::FORMAT` instead of the scene target.
    added: bool,
}

/// Reflection at the plane y = `level`.
fn mirror_y(level: f32) -> glam::Mat4 {
    glam::Mat4::from_translation(Vec3::new(0.0, 2.0 * level, 0.0)) * glam::Mat4::from_scale(Vec3::new(1.0, -1.0, 1.0))
}

/// Water materials that read no refraction (`fs_water`).
const NO_REFRACTION: u32 = crate::env::MATERIAL_FLAG_MULTI_Y | crate::env::MATERIAL_FLAG_FLAT_LAKE;

/// Most common of the [`water_heights`]: the sea level of the environments; lakes at other heights reflect the sky as
/// if they were at that level.
fn common_height(count: &HashMap<i32, u32>) -> Option<f32> {
    count.iter().max_by_key(|&(&y, &n)| (n, y)).map(|(&y, _)| y as f32 / 10.0)
}

fn add_height(count: &mut HashMap<i32, u32>, y: f32) {
    *count.entry((y * 10.0).round() as i32).or_default() += 1;
}

/// Heights (10 cm steps) of the transformed water vertices.
fn water_heights(scene: &RenderScene, groups: &[DrawGroup], scene_index: &[u32]) -> HashMap<i32, u32> {
    let mut count: HashMap<i32, u32> = HashMap::new();
    for g in groups.iter().filter(|g| g.class == MaterialClass::Water) {
        let Some(mesh) = scene.meshes.get(g.mesh as usize) else { continue };
        for &si in &scene_index[g.first_instance as usize..(g.first_instance + g.count) as usize] {
            let m = glam::Mat4::from_cols_array_2d(&scene.instances[si as usize].transform);
            for v in &mesh.vertices {
                add_height(&mut count, m.transform_point3(Vec3::from_array(v.position)).y);
            }
        }
    }
    count
}

/// Highest transformed vertex of the background (Sky class) meshes.
fn dome_height(scene: &RenderScene, groups: &[DrawGroup], scene_index: &[u32]) -> f32 {
    let mut top = 0.0f32;
    for g in groups.iter().filter(|g| g.class == MaterialClass::Sky) {
        let Some(mesh) = scene.meshes.get(g.mesh as usize) else { continue };
        for &si in &scene_index[g.first_instance as usize..(g.first_instance + g.count) as usize] {
            let m = glam::Mat4::from_cols_array_2d(&scene.instances[si as usize].transform);
            for v in &mesh.vertices {
                top = top.max(m.transform_point3(Vec3::from_array(v.position)).y);
            }
        }
    }
    top
}

/// Reversed depth (`z' = w - z`): near maps to 1, far to 0, so Depth32Float keeps its precision
/// at distance (30 km far planes on Stadium without z-fighting). Cameras keep standard
/// projections; clears are 0, tests Greater.
const REVERSE_Z: Mat4 = Mat4::from_cols(
    glam::Vec4::X,
    glam::Vec4::Y,
    glam::Vec4::new(0.0, 0.0, -1.0, 0.0),
    glam::Vec4::new(0.0, 0.0, 1.0, 1.0),
);

fn particle_target(format: wgpu::TextureFormat, caps: &Caps) -> crate::particles::Target {
    crate::particles::Target {
        format,
        samples: caps.samples,
        depth_compare: wgpu::CompareFunction::GreaterEqual,
        ribbon_bias: 4,
        tag: false,
    }
}

/// Depth steps the pre-pass lies behind the shading pass (`Pipelines::prepass`).
const PREPASS_BIAS: i32 = 16;

const VATTRS: [wgpu::VertexAttribute; 6] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Snorm8x4, 2 => Unorm8x4, 3 => Float32x2, 4 => Float32x2, 10 => Float32x2];
const IATTRS: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![5 => Float32x4, 6 => Float32x4, 7 => Float32x4, 8 => Float32x4, 9 => Uint32x4];
const MATTRS: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![11 => Uint32];

/// Vertex, instance and light-mask streams of the scene pipelines.
fn scene_buffers() -> [Option<wgpu::VertexBufferLayout<'static>>; 3] {
    [
        Some(wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<GpuVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &VATTRS,
        }),
        Some(wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<GpuInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &IATTRS,
        }),
        Some(wgpu::VertexBufferLayout { array_stride: 4, step_mode: wgpu::VertexStepMode::Instance, attributes: &MATTRS }),
    ]
}

/// TMVS caster maps (`crate::casters`): the static cascade's shaders writing the depth into an R32F target, both
/// faces, no bias (casters.cpp:1390-1404).
fn caster_pipelines(device: &Dev, shader: &wgpu::ShaderModule, layout: &wgpu::PipelineLayout) -> [wgpu::RenderPipeline; 2] {
    let buffers = scene_buffers();
    let make = |label, vs, fs| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(layout),
            vertex: wgpu::VertexState { module: shader, entry_point: Some(vs), compilation_options: Default::default(), buffers: &buffers },
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some(fs),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: crate::casters::FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        })
    };
    [make("tmvs-caster", "vs_shadow", "fs_caster"), make("tmvs-caster-cut", "vs_shadow_cut", "fs_caster_cut")]
}

fn make_pipelines(
    device: &Dev,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    caps: &Caps,
    settings: &Settings,
    tag: Option<&wgpu::ShaderModule>,
) -> Pipelines {
    let buffers = scene_buffers();
    let samples = caps.samples;
    let make = |d: PipeDesc| {
        // The TMVS tag target (crate::matmask) as a second attachment of the main pass.
        let tagged = tag.filter(|_| !d.added);
        let shader = tagged.unwrap_or(shader);
        let targets = [
            Some(wgpu::ColorTargetState {
                format: if d.added { crate::added::FORMAT } else { format },
                blend: d.blend,
                // The coverage is no colour: left out, the target's alpha stays free for the improved look's light mask.
                write_mask: if d.a2c && tagged.is_none() { d.color_writes & wgpu::ColorWrites::COLOR } else { d.color_writes },
            }),
            Some(crate::matmask::tag_of(d.fs).target()),
        ];
        let constants = d.shading.map(|s| {
            [("SHADING", f64::from(s)), ("LEAN", f64::from(u8::from(d.lean))), ("SAMPLED", f64::from(u8::from(d.sampled)))]
        });
        let only_sampled = [("SAMPLED", 1.0)];
        let options = wgpu::PipelineCompilationOptions {
            constants: constants.as_ref().map_or(if d.sampled { &only_sampled[..] } else { &[] }, |c| &c[..]),
            ..Default::default()
        };
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(d.label),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some(d.vs),
                compilation_options: options.clone(),
                buffers: if d.buffers { &buffers } else { &[] },
            },
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some(d.fs),
                compilation_options: options.clone(),
                targets: &targets[..if tagged.is_some() { 2 } else { 1 }],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: d.cull,
                polygon_mode: d.polygon,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(d.depth_write),
                depth_compare: Some(d.compare),
                stencil: wgpu::StencilState::default(),
                bias: d.bias,
            }),
            multisample: wgpu::MultisampleState {
                count: if d.added { 1 } else { samples },
                mask: !0,
                alpha_to_coverage_enabled: d.a2c && !d.added,
            },
            multiview_mask: None,
            cache: None,
        })
    };
    let base = PipeDesc {
        label: "tmf-render-opaque",
        vs: "vs_world",
        fs: "fs_opaque",
        blend: None,
        depth_write: true,
        compare: wgpu::CompareFunction::Greater,
        cull: Some(wgpu::Face::Back),
        a2c: false,
        polygon: wgpu::PolygonMode::Fill,
        buffers: true,
        bias: wgpu::DepthBiasState::default(),
        shading: None,
        lean: false,
        sampled: false,
        color_writes: wgpu::ColorWrites::ALL,
        added: false,
    };
    let additive = wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Zero,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        },
    };
    let a2c = settings.alpha_to_coverage && samples > 1;
    let reflect_pipe = |vs: &str, fs: &str, cull: Option<wgpu::Face>, opaque: bool| {
        let (depth_only, equal) = (fs == "fs_cut_depth_refl", vs == "vs_cut_color_refl");
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("tmf-render-reflect"),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some(vs),
                compilation_options: Default::default(),
                buffers: &buffers,
            },
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some(fs),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: (!opaque).then_some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: if depth_only {
                        wgpu::ColorWrites::empty()
                    } else if !opaque && fs.starts_with("fs_refract") {
                        wgpu::ColorWrites::COLOR
                    } else {
                        wgpu::ColorWrites::ALL
                    },
                })],
            }),
            primitive: wgpu::PrimitiveState { cull_mode: cull, ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(opaque && !equal),
                depth_compare: Some(if equal {
                    wgpu::CompareFunction::Equal
                } else if opaque {
                    wgpu::CompareFunction::Greater
                } else {
                    wgpu::CompareFunction::GreaterEqual
                }),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        })
    };
    let transparent = |label, fs, blend| PipeDesc {
        label,
        fs,
        blend: Some(blend),
        depth_write: false,
        cull: None,
        ..PipeDesc { ..base_copy(&base) }
    };
    // Pre-pass depth = own depth minus PREPASS_BIAS steps (reversed depth: towards far). A float depth step is
    // 2^(e - 23) of the primitive's largest depth exponent, so the result lies strictly behind every fragment of the
    // primitive, also when the pre-pass computes the position a few ulps differently. The shading pass keeps its
    // strict greater test with writes: whatever passed before at the front depth still passes, in the same order.
    let prepass = caps.depth_prepass.then(|| {
        make(PipeDesc {
            label: "tmf-render-depth-prepass",
            fs: "fs_depth",
            color_writes: wgpu::ColorWrites::empty(),
            bias: wgpu::DepthBiasState { constant: -PREPASS_BIAS, slope_scale: 0.0, clamp: 0.0 },
            ..base_copy(&base)
        })
    });
    let cut_pass = |label, vs, fs| PipeDesc { label, vs, fs, shading: Some(SHADING_LEGACY), sampled: true, ..base_copy(&base) };
    let sides = [None, Some(wgpu::Face::Back)];
    Pipelines {
        prepass,
        cut_depth: sides.map(|cull| {
            let fs = if a2c { "fs_cut_depth_a2c" } else { "fs_cut_depth" };
            make(PipeDesc { cull, a2c, color_writes: wgpu::ColorWrites::empty(), ..cut_pass("tmf-render-cut-depth", "vs_cut_depth", fs) })
        }),
        cut_color: sides.map(|cull| {
            let equal = wgpu::CompareFunction::Equal;
            make(PipeDesc { cull, compare: equal, depth_write: false, ..cut_pass("tmf-render-cut-color", "vs_cut_color", "fs_cut_color") })
        }),
        opaque: SHADING_ALL.map(|sh| {
            make(PipeDesc {
                shading: Some(sh),
                lean: SHADING_LEAN.contains(&sh),
                ..base_copy(&base)
            })
        }),
        opaque_full: SHADING_LEAN.map(|sh| {
            make(PipeDesc {
                shading: Some(sh),
                ..base_copy(&base)
            })
        }),
        alphatest_full: SHADING_LEAN.map(|sh| {
            make(PipeDesc {
                label: "tmf-render-alphatest",
                fs: if a2c { "fs_alphatest_a2c" } else { "fs_alphatest" },
                cull: None,
                a2c,
                sampled: true,
                shading: Some(sh),
                ..base_copy(&base)
            })
        }),
        // decals: no depth writes, biased towards the camera against z-fighting
        decal: make(PipeDesc {
            label: "tmf-render-decal",
            fs: "fs_blend",
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            depth_write: false,
            compare: wgpu::CompareFunction::GreaterEqual,
            cull: None,
            bias: wgpu::DepthBiasState {
                constant: 8,
                slope_scale: 1.5,
                clamp: 0.0,
            },
            ..base_copy(&base)
        }),
        alphatest: SHADING_ALL.map(|sh| {
            make(PipeDesc {
                label: "tmf-render-alphatest",
                fs: if a2c {
                    "fs_alphatest_a2c"
                } else {
                    "fs_alphatest"
                },
                cull: None,
                a2c,
                sampled: true,
                shading: Some(sh),
                lean: SHADING_LEAN.contains(&sh),
                ..base_copy(&base)
            })
        }),
        sky: make(PipeDesc {
            label: "tmf-render-sky",
            vs: "vs_sky",
            fs: "fs_sky",
            depth_write: false,
            compare: wgpu::CompareFunction::GreaterEqual,
            cull: None,
            buffers: false,
            ..base_copy(&base)
        }),
        background: make(PipeDesc {
            label: "tmf-render-background",
            vs: "vs_background",
            fs: "fs_background",
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            depth_write: false,
            compare: wgpu::CompareFunction::GreaterEqual,
            cull: None,
            ..base_copy(&base)
        }),
        // TMVS reads the water plane from the game's depth (its captures hold it there), so the chain's pipelines write
        // it; the original image needs no such depth.
        water: make(PipeDesc {
            depth_write: tag.is_some() || format == GAME_HDR_FORMAT,
            ..transparent("tmf-render-water", "fs_water", wgpu::BlendState::ALPHA_BLENDING)
        }),
        shadow: device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("tmf-render-shadow"),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("vs_shadow"),
                compilation_options: Default::default(),
                buffers: &buffers,
            },
            fragment: None,
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState { constant: 2, slope_scale: 2.0, clamp: 0.0 },
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        }),
        shadow_cut: device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("tmf-render-shadow-cut"),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("vs_shadow_cut"),
                compilation_options: Default::default(),
                buffers: &buffers,
            },
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("fs_shadow_cut"),
                compilation_options: wgpu::PipelineCompilationOptions { constants: &[("SAMPLED", 1.0)], ..Default::default() },
                targets: &[],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState { constant: 2, slope_scale: 2.0, clamp: 0.0 },
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        }),
        reflect: reflect_pipe("vs_background_refl", "fs_background", None, false),
        reflect_opaque: reflect_pipe("vs_world_refl", "fs_reflect", Some(wgpu::Face::Front), true),
        reflect_cutout: reflect_pipe("vs_world_refl", "fs_reflect", None, true),
        reflect_cut: [("vs_cut_depth_refl", "fs_cut_depth_refl"), ("vs_cut_color_refl", "fs_reflect_solid")].map(|(vs, fs)| reflect_pipe(vs, fs, None, true)),
        refract_opaque: reflect_pipe("vs_world", "fs_refract", Some(wgpu::Face::Back), true),
        refract_cutout: reflect_pipe("vs_world", "fs_refract", None, true),
        reflect_solid: reflect_pipe("vs_world_refl", "fs_reflect_solid", Some(wgpu::Face::Front), true),
        refract_solid: reflect_pipe("vs_world", "fs_refract_solid", Some(wgpu::Face::Back), true),
        refract_moving: [
            reflect_pipe("vs_world", "fs_refract_moving", None, true),
            reflect_pipe("vs_world", "fs_refract_blend", None, false),
            reflect_pipe("vs_world", "fs_refract_ghost_glass", Some(wgpu::Face::Back), false),
        ],
        under: make(PipeDesc {
            label: "tmf-render-under-water",
            vs: "vs_under",
            fs: "fs_under",
            depth_write: false,
            compare: wgpu::CompareFunction::Always,
            cull: None,
            buffers: false,
            ..base_copy(&base)
        }),
        blend: make(transparent(
            "tmf-render-blend",
            "fs_blend",
            wgpu::BlendState::ALPHA_BLENDING,
        )),
        blend_one_sided: make(PipeDesc {
            cull: Some(wgpu::Face::Back),
            ..transparent("tmf-render-blend-one-sided", "fs_blend", wgpu::BlendState::ALPHA_BLENDING)
        }),
        ghost_glass: make(PipeDesc {
            cull: Some(wgpu::Face::Back),
            ..transparent("tmf-render-ghost-glass", "fs_ghost_glass", wgpu::BlendState::ALPHA_BLENDING)
        }),
        ghost_tint: [None, Some(wgpu::Face::Back)].map(|cull| {
            make(PipeDesc { cull, ..transparent("tmf-render-ghost-tint", "fs_ghost_tint", wgpu::BlendState::ALPHA_BLENDING) })
        }),
        additive: make(PipeDesc {
            cull: Some(wgpu::Face::Back),
            ..transparent("tmf-render-additive", "fs_additive", additive)
        }),
        additive_added: make(PipeDesc {
            cull: Some(wgpu::Face::Back),
            added: true,
            ..transparent("tmf-render-additive-added", "fs_additive", additive)
        }),
        wire: caps.wireframe.then(|| {
            make(PipeDesc {
                label: "tmf-render-wire",
                fs: "fs_wire",
                cull: None,
                compare: wgpu::CompareFunction::GreaterEqual,
                polygon: wgpu::PolygonMode::Line,
                ..base_copy(&base)
            })
        }),
    }
}

fn base_copy<'a>(b: &PipeDesc<'a>) -> PipeDesc<'a> {
    *b
}

#[cfg(test)]
mod tests {
    use super::{ambient_shade_y, car_lamp_view_proj, runs_of, shader_source, CAR_LAMP_RADIUS};
    use glam::Vec3;

    #[test]
    fn neighbouring_instances_make_one_draw() {
        let of = |v: &[u32]| runs_of(3..10, |i| v.contains(&i)).collect::<Vec<_>>();
        assert_eq!(of(&[3, 4, 6, 8, 9]), [3..5, 6..7, 8..10]);
        assert_eq!(of(&[2, 10]), []);
    }

    #[test]
    fn ambient_shade_y_per_environment() {
        assert_eq!(ambient_shade_y("Rally"), [0.0, 500.0]);
        assert_eq!(ambient_shade_y("speed"), [0.0, 500.0]);
        assert_eq!(ambient_shade_y("Alpine"), [0.0, 500.0]);
        assert_eq!(ambient_shade_y("Bay"), [-16.0, 256.0]);
        assert_eq!(ambient_shade_y("Island"), [-8.0, 300.0]);
        assert_eq!(ambient_shade_y("Coast"), [0.0, 150.0]);
    }

    fn validate(bindless: bool) {
        let src = shader_source(bindless, 1024);
        let module = naga::front::wgsl::parse_str(&src)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
        let caps = naga::valid::Capabilities::all();
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), caps)
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
    }

    #[test]
    fn shader_validates_bindless() {
        validate(true);
    }

    #[test]
    fn shader_validates_per_texture() {
        validate(false);
    }

    struct SkinSource;

    impl crate::TextureSource for SkinSource {
        fn load(&self, path: &str) -> Result<crate::TextureImage, crate::TextureError> {
            Err(crate::TextureError::NoImage(path.to_string()))
        }

        fn describe_material(&self, _: &str) -> Option<crate::MaterialDesc> {
            Some(crate::MaterialDesc {
                bitmaps: vec![("Diffuse".into(), r"Vehicles\Media\Texture\RallyCarSkin.Texture.gbx".into())],
                own_bitmaps: 1,
                model: String::new(),
                shader: r"Rally\Media\Shader\Techno\DiffG X2 CarSkin PC3.Shader.Gbx".into(),
                shader_flags: 0,
                blend: 1,
                pos_scale: Vec::new(),
                uv_transforms: Vec::new(),
                uv_anims: Vec::new(),
                lightmap_set: None,
                shader_fresnel: None,
                lod_bias: 0.0,
                tex_address: 0,
            })
        }
    }

    /// `set_car_skin` swaps the texture of the registered `*CarSkin` material and validates its input. Needs a
    /// GPU adapter, skips without one.
    #[test]
    fn car_skin_replaces_the_registered_slot() {
        use std::sync::Arc;
        let inst = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let Ok(adapter) = pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            return;
        };
        let Ok((device, queue)) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: crate::wanted_features(&adapter),
            required_limits: crate::wanted_limits(&adapter),
            ..Default::default()
        })) else {
            return;
        };
        let mut r = super::SceneRenderer::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm, super::Settings::default(), Some(&adapter));
        r.load_scene(&tmf_scene::RenderScene::default(), Arc::new(SkinSource));
        let tri = tmf_scene::Mesh {
            vertices: vec![tmf_scene::Vertex { position: [0.0; 3], normal: [0.0, 1.0, 0.0], color: [1.0; 4], uv0: [0.0; 2] }; 3],
            indices: vec![0, 1, 2],
        };
        let part = tmf_scene::CarPart {
            mesh: 0,
            material: 0,
            wheel: None,
            spins: false,
            transform: glam::Mat4::IDENTITY.to_cols_array_2d(),
            visible: true,
            lod_level: 0,
            lod_far_distance: 0.0,
            name: "1Body".into(),
            body: true,
        };
        let wheel = tmf_scene::CarWheel { pivot: [0.0; 3], radius: 0.3, front: true };
        let model = tmf_scene::CarModel {
            meshes: vec![tri],
            materials: vec![tmf_scene::Material { source_path: "RallyCarSkin".into(), ..Default::default() }],
            parts: vec![part],
            wheels: [wheel.clone(), wheel.clone(), wheel.clone(), wheel],
            mesh_uv1: Vec::new(),
            body_pivot: [0.0; 3],
        };
        let car = r.add_car_model(&model);
        assert_eq!(car.part_count(), 1);
        assert_eq!(r.car_skin_slots(), 1);
        assert!(r.car_skin_view.is_none());

        assert!(r.set_car_skin(&tmf_skin::Rgba8 { width: 4, height: 4, data: vec![0; 10] }).is_err());
        assert!(r.set_car_skin(&tmf_skin::Rgba8::new(0, 0, [0; 4])).is_err());
        assert!(r.car_skin_view.is_none());

        r.set_car_skin(&tmf_skin::Rgba8::new(8, 8, [200, 30, 30, 255])).expect("skin");
        let path = r.car_skin_paths[0].clone();
        let slot = &r.slots[r.path_to_slot[&path] as usize];
        assert_eq!(slot.state, super::SlotState::Loaded);
        assert_eq!(slot.view.texture().width(), 8);

        // a loader result for the same path (the stock skin) must not undo the replacement
        r.clear_car_skin();
        assert!(r.car_skin_view.is_none());
    }

    struct ScreenSource;

    impl crate::TextureSource for ScreenSource {
        fn load(&self, path: &str) -> Result<crate::TextureImage, crate::TextureError> {
            Err(crate::TextureError::NoImage(path.to_string()))
        }

        fn describe_material(&self, source_path: &str) -> Option<crate::MaterialDesc> {
            let role = if source_path == "Screen" { "Advert" } else { "Diffuse" };
            Some(crate::MaterialDesc {
                bitmaps: vec![(role.into(), format!("{source_path}.Texture.gbx"))],
                own_bitmaps: 1,
                model: String::new(),
                shader: String::new(),
                shader_flags: 0,
                blend: 0,
                pos_scale: Vec::new(),
                uv_transforms: Vec::new(),
                uv_anims: Vec::new(),
                lightmap_set: None,
                shader_fresnel: None,
                lod_bias: 0.0,
                tex_address: 0,
            })
        }
    }

    /// A video skin gets a copy of the instance's material only where the material has an `Advert` image, and the
    /// copy switches to the video's own slot once a frame is there; the scene's own materials stay as they were.
    #[test]
    fn block_skin_copies_advert_materials() {
        use std::sync::Arc;
        let inst = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let Ok(adapter) = pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            return;
        };
        let Ok((device, queue)) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: crate::wanted_features(&adapter),
            required_limits: crate::wanted_limits(&adapter),
            ..Default::default()
        })) else {
            return;
        };
        let mut r = super::SceneRenderer::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm, super::Settings::default(), Some(&adapter));
        let tri = tmf_scene::Mesh {
            vertices: vec![tmf_scene::Vertex { position: [0.0; 3], normal: [0.0, 1.0, 0.0], color: [1.0; 4], uv0: [0.0; 2] }; 3],
            indices: vec![0, 1, 2],
        };
        let instance = |material| tmf_scene::Instance {
            mesh: 0,
            material,
            transform: glam::Mat4::IDENTITY.to_cols_array_2d(),
            layer: tmf_scene::RenderLayer::World,
            visible: true,
            lod_level: 0,
            lod_far_distance: 0.0,
        };
        let scene = tmf_scene::RenderScene {
            meshes: vec![tri],
            materials: vec![
                tmf_scene::Material { source_path: "Screen".into(), ..Default::default() },
                tmf_scene::Material { source_path: "Wall".into(), ..Default::default() },
            ],
            instances: vec![instance(0), instance(0), instance(1)],
            ..Default::default()
        };
        let path = r"Skins\Any\Advertisement\SignUp.bik".to_string();
        let skins = tmf_bink::MapSkins {
            instances: [0, 2].map(|i| tmf_scene::InstanceSkin { instance: i, path: path.clone() }).to_vec(),
            files: [(path.clone(), tmf_bink::SkinFile::Video("missing.bik".into()))].into_iter().collect(),
            missing: Vec::new(),
        };
        r.set_block_skins(Some(Arc::new(skins)));
        r.load_scene(&scene, Arc::new(ScreenSource));
        assert_eq!(r.scene_material_count, 3, "one copy: the wall has no Advert image");
        let e = &r.videos.entries[0];
        assert_eq!((e.key.as_str(), e.materials.as_slice(), e.slot), (format!("skin:{path}").as_str(), &[2u32][..], 0));
        let screen_slot = r.materials[0].slot;
        assert_eq!(r.materials[2].slot, screen_slot, "the still image until the video is decoded");
        let used: Vec<u32> = r.instances.iter().map(|i| i.misc[0]).collect();
        assert!(used.contains(&2) && used.contains(&0) && used.contains(&1));

        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: 4, height: 2, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        r.place_video(0, tex.create_view(&Default::default()));
        let s = r.videos.entries[0].slot;
        assert!(s != 0 && r.slots[s as usize].state == super::SlotState::Loaded);
        assert_eq!(r.materials[2].slot, s);
        assert_eq!(r.materials[0].slot, screen_slot);
    }

    /// More meshes than a device has room for become boxes instead of ending the program.
    #[test]
    fn meshes_without_room_become_boxes() {
        let Some((_device, _queue, mut r)) = super::warm::tests::renderer() else { return };
        let corner = |i: u32| tmf_scene::Vertex { position: [(i % 2) as f32, (i / 2 % 2) as f32 + 50.0, (i % 5) as f32], normal: [0.0, 1.0, 0.0], color: [0.5; 4], uv0: [0.0; 2] };
        let large = tmf_scene::Mesh { vertices: (0..1_600_000).map(corner).collect(), indices: (0..1_600_000).collect() };
        let plain = || super::DynamicMaterial { class: crate::MaterialClass::Opaque, color: [1.0; 4], texture: None };
        let ids: Vec<_> = (0..5).map(|_| r.add_dynamic_mesh(&large, plain())).collect();
        let count = |r: &super::SceneRenderer, k: usize| r.dyn_meshes[ids[k].0 as usize].range.index_count;
        assert_eq!([0, 1, 2, 3, 4].map(|k| count(&r, k)), [1_600_000, 1_600_000, 36, 36, 36]);
        r.replace_dynamic_mesh(ids[4], &large);
        assert_eq!(count(&r, 4), 36);
        r.replace_dynamic_mesh(ids[0], &large);
        assert_eq!(count(&r, 0), 1_600_000);
        let (boxed, whole) = (&r.dyn_meshes[ids[3].0 as usize].range, &r.dyn_meshes[ids[0].0 as usize].range);
        assert_eq!((boxed.lo, boxed.hi), (whole.lo, whole.hi));
        let camera = crate::Camera::look_at(Vec3::new(0.0, 50.0, 8.0), Vec3::new(0.0, 50.0, 0.0), 1.0, 1.6, 0.3, 5000.0);
        r.capture(&camera, &[crate::DynamicObject { mesh: ids[3], transform: glam::Mat4::IDENTITY, tint: [1.0; 4] }]).unwrap();
    }

    /// Without cuts, and before the plane of one, the picture is the same to the last byte, in every look; behind it
    /// there is nothing. Needs a GPU adapter, skips without one.
    #[test]
    fn a_cut_takes_what_is_behind_it_and_nothing_else() {
        use super::warm::tests::{pack, renderer};
        use super::{Camera, DynamicMaterial, DynamicObject};
        let Some((_device, _queue, mut r)) = renderer() else { return };
        let corner = |x: f32, y: f32| tmf_scene::Vertex { position: [x, y, 0.0], normal: [0.0, 0.0, 1.0], color: [1.0; 4], uv0: [0.0; 2] };
        let quad = tmf_scene::Mesh { vertices: vec![corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)], indices: vec![0, 1, 2, 0, 2, 3] };
        let mesh = r.add_dynamic_mesh(&quad, DynamicMaterial { class: super::MaterialClass::Opaque, color: [1.0, 0.3, 0.1, 1.0], texture: None });
        let at = |y: f32| DynamicObject { mesh, transform: glam::Mat4::from_translation(Vec3::new(0.0, y, 0.0)), tint: [1.0; 4] };
        let objects = [at(51.5), at(48.5)];
        let camera = Camera::look_at(Vec3::new(0.0, 50.0, 8.0), Vec3::new(0.0, 50.0, 0.0), 1.0, 1.6, 0.3, 5000.0);
        let shot = |r: &mut super::SceneRenderer, objects: &[DynamicObject]| r.capture(&camera, objects).unwrap();
        let far = (0..2, glam::Vec4::new(-1.0, 0.0, 0.0, 5.0));
        r.set_time(Some(100.0));
        for look in 0..3 {
            r.set_improved(if look == 1 { crate::improved::IMPROVED_ALL } else { 0 });
            let failed = r.set_shader_packs(if look == 2 { vec![pack("cut", "")] } else { Vec::new() });
            assert!(failed.is_empty(), "{failed:?}");
            r.set_ghost_cars(if look == 2 { 1..2 } else { 0..0 });
            // TMVS without the jitter of its TAA.
            r.export_samples = if look == 2 { 2 } else { 1 };
            // The first pictures of a look differ: things load, and TMVS keeps a history.
            for _ in 0..if look == 2 { 40 } else { 4 } {
                shot(&mut r, &objects);
            }
            let plain = shot(&mut r, &objects);
            if shot(&mut r, &objects) != plain {
                eprintln!("look {look}: two pictures of the same differ, nothing to compare");
                continue;
            }
            r.set_cuts(Vec::new());
            assert!(shot(&mut r, &objects) == plain, "look {look}: empty list");
            r.set_cuts(vec![far.clone()]);
            assert!(shot(&mut r, &objects) == plain, "look {look}: all of it before the plane");
            r.set_cuts(Vec::new());
            assert!(shot(&mut r, &objects) == plain, "look {look}: the cut is gone again");
        }
        r.set_shader_packs(Vec::new());
        r.set_ghost_cars(0..0);
        r.export_samples = 1;
        for _ in 0..4 {
            shot(&mut r, &objects);
        }
        let ((w, h, empty), (.., plain)) = (shot(&mut r, &[]), shot(&mut r, &objects));
        r.set_cuts(vec![(0..1, glam::Vec4::new(-1.0, 0.0, 0.0, 0.0))]);
        let cut = shot(&mut r, &objects).2;
        let mut seen = [0; 4];
        for (y, x) in (0..h).flat_map(|y| (0..w).map(move |x| (y, x))) {
            // Edges are blended.
            if x.abs_diff(w / 2) < 2 || y.abs_diff(h / 2) < 2 {
                continue;
            }
            let (part, i) = (usize::from(x > w / 2) + 2 * usize::from(y > h / 2), ((y * w + x) * 4) as usize);
            let of = |p: &Vec<u8>| p[i..i + 4].to_vec();
            let want = if part == 1 { of(&empty) } else { of(&plain) };
            assert_eq!(of(&cut), want, "{x} {y}");
            seen[part] += u32::from(of(&plain) != of(&empty));
        }
        assert!(seen.iter().all(|n| *n > 500), "{seen:?}");
    }

    #[test]
    fn windows_blend_gamma_values_like_the_original() {
        use super::{OFFSCREEN_FORMAT, linear_target, pick_surface_format as pick};
        use wgpu::TextureFormat::{Bgra8Unorm, Bgra8UnormSrgb, Rgb10a2Unorm, Rgba8Unorm, Rgba8UnormSrgb, Rgba16Float};
        // The orders of DX12, Vulkan and Android.
        assert_eq!(pick(&[Bgra8UnormSrgb, Bgra8Unorm, Rgba16Float], false), Some(Bgra8Unorm));
        assert_eq!(pick(&[Rgba16Float, Rgb10a2Unorm, Bgra8UnormSrgb, Bgra8Unorm], false), Some(Bgra8Unorm));
        assert_eq!(pick(&[Rgba8UnormSrgb, Rgba8Unorm], false), Some(Rgba8Unorm));
        // Ways back: sRGB formats only, neither of them, no surface.
        assert_eq!(pick(&[Rgba16Float, Bgra8UnormSrgb], false), Some(Bgra8UnormSrgb));
        assert_eq!(pick(&[Rgba16Float], false), Some(Rgba16Float));
        assert_eq!(pick(&[], false), None);
        assert_eq!(pick(&[Bgra8UnormSrgb, Bgra8Unorm], true), Some(Bgra8UnormSrgb));
        assert!(!linear_target(OFFSCREEN_FORMAT), "render-bench blends like the window");
    }

    #[test]
    fn only_cut_out_scenery_goes_in_two_passes() {
        use super::{MaterialDesc, SHADING_BLOCK, SHADING_LEGACY, cut_in_two_passes};
        use crate::material::{SHADER_ALPHA, SHADER_ALPHA_BLENDED};
        use super::MaterialClass::{AlphaBlend, AlphaTest, Opaque};
        let leaves = MaterialDesc { blend: 0xa4, shader_flags: SHADER_ALPHA, ..Default::default() };
        assert!(cut_in_two_passes(&leaves, AlphaBlend, SHADING_LEGACY));
        // Banners (already tested), dense faces and other shading models keep their pass.
        assert!(!cut_in_two_passes(&leaves, AlphaTest, SHADING_LEGACY));
        assert!(!cut_in_two_passes(&leaves, Opaque, SHADING_LEGACY));
        assert!(!cut_in_two_passes(&leaves, AlphaBlend, SHADING_BLOCK));
        let glass = MaterialDesc { shader_flags: SHADER_ALPHA | SHADER_ALPHA_BLENDED, ..leaves };
        assert!(!cut_in_two_passes(&glass, AlphaBlend, SHADING_LEGACY));
    }

    /// Leaves as in the game's cut-out materials: a texture whose left half is solid and whose right half is empty.
    struct Leaves;

    impl crate::TextureSource for Leaves {
        fn load(&self, path: &str) -> Result<crate::TextureImage, crate::TextureError> {
            let c: [u8; 3] = if path.starts_with("Near") { [220, 40, 40] } else { [40, 220, 40] };
            let mips = (0..4).map(|m| {
                let n = 8 >> m;
                (0..n * n).flat_map(|i| [c[0], c[1], c[2], if n > 1 && i % n < n / 2 { 255 } else { 0 }]).collect()
            });
            Ok(crate::TextureImage { format: crate::TexFormat::Rgba8, width: 8, height: 8, mips: mips.collect(), cube: false })
        }

        fn describe_material(&self, source_path: &str) -> Option<crate::MaterialDesc> {
            let bitmaps = vec![("Diffuse".into(), format!("{source_path}.Texture.gbx"))];
            Some(crate::MaterialDesc { bitmaps, own_bitmaps: 1, blend: 0xa4, shader_flags: crate::material::SHADER_ALPHA, ..Default::default() })
        }
    }

    /// Meshes and leaf sprites, near and far in both orders: the picture does not depend on the order, and no far tree shows
    /// through a near one.
    /// Needs a GPU adapter, skips without one.
    #[test]
    fn a_far_tree_does_not_show_through_a_near_one() {
        use super::warm::tests::renderer;
        let Some((_device, _queue, mut r)) = renderer() else { return };
        let camera = super::Camera::look_at(Vec3::new(0.0, 50.0, 8.0), Vec3::new(0.0, 50.0, 0.0), 1.0, 1.6, 0.3, 5000.0);
        let corner = |x: f32, y: f32| tmf_scene::Vertex { position: [x, y, 0.0], normal: [0.0, 0.0, 1.0], color: [1.0; 4], uv0: [x + 0.5, y + 0.5] };
        let quad = tmf_scene::Mesh { vertices: vec![corner(-0.5, -0.5), corner(0.5, -0.5), corner(0.5, 0.5), corner(-0.5, 0.5)], indices: vec![0, 1, 2, 0, 2, 3] };
        // `trees`: near or far, as sprites or as a mesh; the drawing order follows the materials.
        let mut shot = |trees: &[(bool, bool)]| {
            let place = |near: bool| {
                let (z, size) = if near { (0.0, 3.0) } else { (-6.0, 12.0) };
                (glam::Mat4::from_translation(Vec3::new(0.0, 50.0, z)) * glam::Mat4::from_scale(Vec3::splat(size))).to_cols_array_2d()
            };
            let of = |sprite: bool| trees.iter().enumerate().filter(move |(_, t)| t.1 == sprite);
            let scene = tmf_scene::RenderScene {
                meshes: vec![quad.clone()],
                materials: trees.iter().map(|t| tmf_scene::Material { source_path: if t.0 { "Near" } else { "Far" }.into(), ..Default::default() }).collect(),
                instances: of(false)
                    .map(|(m, t)| tmf_scene::Instance {
                        mesh: 0,
                        material: m as u32,
                        transform: place(t.0),
                        layer: tmf_scene::RenderLayer::World,
                        visible: true,
                        lod_level: 0,
                        lod_far_distance: 0.0,
                    })
                    .collect(),
                ..Default::default()
            };
            r.set_sprites(
                of(true)
                    .map(|(m, t)| tmf_scene::SpriteBatch {
                        material: m as u32,
                        transform: place(t.0),
                        visible: true,
                        atlas_columns: 1,
                        atlas_rows: 1,
                        scale: 1.0,
                        sprites: vec![tmf_scene::Sprite { size: if t.0 { 3.0 } else { 12.0 }, extra: 1.0, color: u32::MAX, ..Default::default() }],
                        ..Default::default()
                    })
                    .collect(),
            );
            r.load_scene(&scene, std::sync::Arc::new(Leaves));
            r.set_time(Some(100.0));
            let mut last = r.capture(&camera, &[]).unwrap();
            for _ in 0..200 {
                let next = r.capture(&camera, &[]).unwrap();
                if r.textures_pending() == 0 && next == last {
                    break;
                }
                last = next;
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            last
        };
        for (near, far) in [(false, false), (true, true), (true, false), (false, true)] {
            let case = format!("near sprite {near}, far sprite {far}");
            let (n, f) = ((true, near), (false, far));
            let ((w, h, one), (.., other)) = (shot(&[n, f]), shot(&[f, n]));
            let ((.., only_near), (.., only_far)) = (shot(&[n]), shot(&[f]));
            assert!(one == other, "{case}: the order shows");
            // The solid half of the near tree, away from its edges; the far one stands behind all of it.
            let (mut seen, mut through) = (0, 0);
            for y in h / 2 - h / 16..h / 2 + h / 16 {
                for x in w / 2 - w / 12..w / 2 - w / 24 {
                    let i = ((y * w + x) * 4) as usize;
                    seen += u32::from(only_near[i..i + 3] != only_far[i..i + 3]);
                    through += u32::from(one[i..i + 3] != only_near[i..i + 3]);
                }
            }
            assert!(seen > 500, "{case}: nothing to see, {seen}");
            assert_eq!(through, 0, "{case}: the far tree shows through");
        }
    }

    /// White glass in front of a white ambient cube and a blue reflection cube; the path names the shader.
    struct Glass;

    impl crate::TextureSource for Glass {
        fn load(&self, path: &str) -> Result<crate::TextureImage, crate::TextureError> {
            let cube = path.starts_with("Cube");
            let c: [u8; 4] = if path == "CubeBlue" { [0, 0, 200, 0] } else { [255; 4] };
            let mips = vec![c.repeat(16); if cube { 6 } else { 1 }];
            Ok(crate::TextureImage { format: crate::TexFormat::Rgba8, width: 4, height: 4, mips, cube })
        }

        fn describe_material(&self, source_path: &str) -> Option<crate::MaterialDesc> {
            use crate::material::{SHADER_ALPHA, SHADER_ALPHA_BLENDED, SHADER_DOUBLE_SIDED};
            let roles = [("Diffuse", "White"), ("Specular", "White"), ("Fresnel", "White"), ("CubeAmbient", "CubeWhite"), ("ReflectSoft", "CubeBlue")];
            Some(crate::MaterialDesc {
                shader: format!(r"Techno2\Media\Shader\{source_path} PC3.Shader.Gbx"),
                bitmaps: roles.iter().map(|(r, p)| (r.to_string(), p.to_string())).collect(),
                own_bitmaps: roles.len(),
                blend: 0xa4,
                shader_flags: SHADER_ALPHA | SHADER_ALPHA_BLENDED | SHADER_DOUBLE_SIDED,
                ..Default::default()
            })
        }
    }

    /// The roof's night shader takes nothing from the ambient cube and reflects at full strength.
    /// Needs a GPU adapter, skips without one.
    #[test]
    fn no_ambient_glass_only_reflects_without_its_light_map() {
        use super::warm::tests::renderer;
        let Some((_device, _queue, mut r)) = renderer() else { return };
        let camera = super::Camera::look_at(Vec3::new(0.0, 50.0, 3.0), Vec3::new(0.0, 50.0, 0.0), 1.0, 1.6, 0.3, 5000.0);
        let corner = |x: f32, y: f32| tmf_scene::Vertex { position: [x, y, 0.0], normal: [0.0, 0.0, 1.0], color: [1.0; 4], uv0: [0.5; 2] };
        let quad = tmf_scene::Mesh { vertices: vec![corner(-1.0, 49.0), corner(1.0, 49.0), corner(1.0, 51.0), corner(-1.0, 51.0)], indices: vec![0, 1, 2, 0, 2, 3] };
        let mut shot = |shader: &str| {
            let scene = tmf_scene::RenderScene {
                meshes: vec![quad.clone()],
                materials: vec![tmf_scene::Material { source_path: shader.into(), ..Default::default() }],
                instances: vec![tmf_scene::Instance {
                    mesh: 0,
                    material: 0,
                    transform: glam::Mat4::IDENTITY.to_cols_array_2d(),
                    layer: tmf_scene::RenderLayer::World,
                    visible: true,
                    lod_level: 0,
                    lod_far_distance: 0.0,
                }],
                ..Default::default()
            };
            r.load_scene(&scene, std::sync::Arc::new(Glass));
            r.set_time(Some(100.0));
            let mut last = r.capture(&camera, &[]).unwrap();
            for _ in 0..200 {
                let next = r.capture(&camera, &[]).unwrap();
                if r.textures_pending() == 0 && next == last {
                    break;
                }
                last = next;
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let (w, h, px) = last;
            let i = ((h / 2 * w + w / 2) * 4) as usize;
            [px[i], px[i + 1], px[i + 2]]
        };
        let night = shot("TDiff_Spec_Nrm TLight CSpecSoft NoLightV");
        assert!(night[0] < 12 && night[1] < 12 && night[2].abs_diff(200) < 12, "{night:?}");
        let other = shot("TDiff_Spec_Nrm TLight CSpecSoft");
        assert!(other[0] > 60, "the ambient cube lights the others: {other:?}");
    }

    /// A material whose texture has the alpha its path names.
    struct Panel;

    impl crate::TextureSource for Panel {
        fn load(&self, path: &str) -> Result<crate::TextureImage, crate::TextureError> {
            let alpha = path.parse::<u8>().map_err(|_| crate::TextureError::NoImage(path.into()))?;
            Ok(crate::TextureImage { format: crate::TexFormat::Rgba8, width: 4, height: 4, mips: vec![[255, 255, 255, alpha].repeat(16)], cube: false })
        }

        fn describe_material(&self, source_path: &str) -> Option<crate::MaterialDesc> {
            use crate::material::{SHADER_ALPHA, SHADER_DOUBLE_SIDED};
            source_path.parse::<u8>().ok()?;
            Some(crate::MaterialDesc {
                shader: r"Techno\Media\Shader\TDiff PX2 Trans.Shader.Gbx".into(),
                bitmaps: vec![("Diffuse".into(), source_path.into())],
                own_bitmaps: 1,
                blend: 1,
                shader_flags: SHADER_ALPHA | SHADER_DOUBLE_SIDED,
                ..Default::default()
            })
        }
    }

    /// Cut-outs cast from alpha 0x34 on although the view shows them from 128 on.
    /// Needs a GPU adapter, skips without one.
    #[test]
    fn cut_outs_cast_above_the_shadow_alpha() {
        use super::warm::tests::renderer;
        let Some((_device, _queue, mut r)) = renderer() else { return };
        let camera = super::Camera::look_at(Vec3::new(0.0, 3.0, 0.5), Vec3::ZERO, 1.0, 1.6, 0.3, 5000.0);
        let plane = |y: f32| {
            let corner = |x: f32, z: f32| tmf_scene::Vertex { position: [x, y, z], normal: [0.0, 1.0, 0.0], color: [1.0; 4], uv0: [0.5; 2] };
            tmf_scene::Mesh { vertices: vec![corner(-30.0, 30.0), corner(30.0, 30.0), corner(30.0, -30.0), corner(-30.0, -30.0)], indices: vec![0, 1, 2, 0, 2, 3] }
        };
        let mut shot = |alpha: &str| {
            let instance = |k: u32| tmf_scene::Instance {
                mesh: k,
                material: k,
                transform: glam::Mat4::IDENTITY.to_cols_array_2d(),
                layer: tmf_scene::RenderLayer::World,
                visible: true,
                lod_level: 0,
                lod_far_distance: 0.0,
            };
            let scene = tmf_scene::RenderScene {
                meshes: vec![plane(0.0), plane(5.0)],
                materials: ["Ground", alpha].map(|p| tmf_scene::Material { source_path: p.into(), ..Default::default() }).into(),
                instances: vec![instance(0), instance(1)],
                ..Default::default()
            };
            r.load_scene(&scene, std::sync::Arc::new(Panel));
            r.set_time(Some(100.0));
            // The map stays as first drawn when a caster's texture arrives later.
            r.capture(&camera, &[]).unwrap();
            assert!(r.wait_for_textures(std::time::Duration::from_secs(20)));
            r.redraw_camera_maps();
            let (w, h, px) = r.capture(&camera, &[]).unwrap();
            i32::from(px[((h / 2 * w + w / 2) * 4 + 1) as usize])
        };
        let (below, above) = (shot("50"), shot("60"));
        assert!(above + 20 < below, "alpha 60 shades the ground: {above}, alpha 50 does not: {below}");
    }

    /// The soft edge of a track's shadow runs smoothly over a car with the improved look, without dice.
    /// Needs a GPU adapter, skips without one.
    #[test]
    fn soft_shadows_have_no_dice_on_the_car() {
        use super::warm::tests::renderer;
        let Some((_device, _queue, mut r)) = renderer() else { return };
        let quad = |x0: f32, x1: f32, z: f32, y: f32| {
            let corner = |x: f32, z: f32| tmf_scene::Vertex { position: [x, y, z], normal: [0.0, 1.0, 0.0], color: [1.0; 4], uv0: [0.5; 2] };
            tmf_scene::Mesh { vertices: vec![corner(x0, z), corner(x1, z), corner(x1, -z), corner(x0, -z)], indices: vec![0, 1, 2, 0, 2, 3] }
        };
        let scene = tmf_scene::RenderScene {
            meshes: vec![quad(0.0, 40.0, 40.0, 40.0)],
            materials: vec![tmf_scene::Material { source_path: "Ground".into(), ..Default::default() }],
            instances: vec![tmf_scene::Instance {
                mesh: 0,
                material: 0,
                transform: glam::Mat4::IDENTITY.to_cols_array_2d(),
                layer: tmf_scene::RenderLayer::World,
                visible: true,
                lod_level: 0,
                lod_far_distance: 0.0,
            }],
            ..Default::default()
        };
        r.load_scene(&scene, std::sync::Arc::new(Panel));
        r.env.sun_dir = Vec3::Y;
        r.set_time(Some(100.0));
        r.set_improved(crate::improved::IMPROVED_SHADOWS);
        let car = r.add_dynamic_mesh(&quad(-1.0, 1.0, 1.0, 0.0), super::DynamicMaterial { class: crate::MaterialClass::Opaque, color: [0.5, 0.5, 0.5, 1.0], texture: None });
        let table = r.scene_material_count;
        r.materials[table].shading = super::SHADING_CAR;
        let camera = super::Camera::look_at(Vec3::new(0.0, 1.5, 0.01), Vec3::ZERO, 1.0, 1.6, 0.3, 5000.0);
        let object = super::DynamicObject { mesh: car, transform: glam::Mat4::IDENTITY, tint: [1.0; 4] };
        for _ in 0..4 {
            r.capture(&camera, &[object]).unwrap();
        }
        let (w, h, px) = r.capture(&camera, &[object]).unwrap();
        let at = |x: u32, y: u32| i32::from(px[((y * w + x) * 4 + 1) as usize]);
        let (xs, ys) = (w / 2 - h / 3..w / 2 + h / 3, h / 4..h * 3 / 4);
        let all: Vec<i32> = ys.clone().flat_map(|y| xs.clone().map(move |x| (x, y))).map(|(x, y)| at(x, y)).collect();
        let range = all.iter().max().unwrap() - all.iter().min().unwrap();
        assert!(range > 40, "the edge of the shadow is on the car: {range}");
        let step = ys.flat_map(|y| xs.clone().map(move |x| (x, y))).map(|(x, y)| (at(x + 1, y) - at(x, y)).abs().max((at(x, y + 1) - at(x, y)).abs())).max().unwrap();
        assert!(step * 8 < range, "largest step {step} of {range}");
    }

    /// Over a lightmap the fine cascade holds the view up to the third split and has the original's texels at the start of A04.
    #[test]
    fn the_fine_cascade_is_cut_to_the_view() {
        use super::{Camera, FINE_REACH_STEP, FINE_SHADOW_EXTENT, FINE_SPLIT_FAR, FINE_SPLIT_SNAP, fine_half, fine_reach, hold_reach, static_shadow_view_proj};
        let mut texels = Vec::new();
        for elevation in [6.0f32, 11.2, 30.0, 60.0, 85.0] {
            let (s, c) = elevation.to_radians().sin_cos();
            let sun = Vec3::new(c * 0.6, s, c * 0.8);
            for pitch in [-80.0f32, -30.0, -10.0, 0.0, 45.0] {
                for yaw in [0.0f32, 40.0, 130.0, 250.0] {
                    let eye = Vec3::new(301.9, 33.9, -77.9);
                    let ahead = glam::Mat4::from_rotation_y(yaw.to_radians()).transform_vector3(Vec3::new(0.0, pitch.to_radians().sin(), pitch.to_radians().cos()));
                    let cam = Camera::look_at(eye, eye + ahead, 58f32.to_radians(), 16.0 / 9.0, 0.3, 5000.0);
                    let half = fine_half(sun, hold_reach([0; 2], fine_reach(&cam)));
                    let centre = (eye / FINE_SPLIT_SNAP).round() * FINE_SPLIT_SNAP;
                    let vp = static_shadow_view_proj(sun, centre, half, 2048).unwrap();
                    let back = (cam.proj * cam.view).inverse();
                    for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0), (0.0, 0.0)] {
                        let ray = back.project_point3(Vec3::new(x, y, 0.5)) - eye;
                        let p = vp.project_point3(eye + ray * (FINE_SPLIT_FAR / ray.dot(ahead.normalize())));
                        assert!(half.max_element() >= FINE_SHADOW_EXTENT || (p.x.abs() < 0.96 && p.y.abs() < 0.96), "sun {elevation}, pitch {pitch}, yaw {yaw}: {p}");
                    }
                    if elevation == 11.2 && pitch == -10.0 {
                        texels.push(half / 1024.0);
                    }
                }
            }
        }
        assert!(texels.iter().all(|t| t.x < 0.048 && t.y < 0.034), "{texels:?}");
        // Nodding by less than a step keeps the map.
        let now = hold_reach([0; 2], [40.0, 18.0]);
        assert_eq!(hold_reach(now, [40.0 - FINE_REACH_STEP, 18.0 - FINE_REACH_STEP]), now);
        assert_ne!(hold_reach(now, [40.0 + 0.1, 18.0]), now);
    }

    /// A slanted plate of the car, lit by the sun, finds no shadow of its own in the wide taps; what stands above it still
    /// casts one.
    /// Needs a GPU adapter, skips without one.
    #[test]
    fn a_car_surface_does_not_shade_itself() {
        use super::warm::tests::renderer;
        let Some((_device, _queue, mut r)) = renderer() else { return };
        r.env.sun_dir = Vec3::new(0.3, 0.9, 0.3).normalize();
        r.set_time(Some(100.0));
        let corner = |x: f32, z: f32| tmf_scene::Vertex { position: [x, 0.0, z], normal: [0.0, 1.0, 0.0], color: [1.0; 4], uv0: [0.0; 2] };
        let plate = tmf_scene::Mesh { vertices: vec![corner(-1.0, -1.0), corner(-1.0, 1.0), corner(1.0, 1.0), corner(1.0, -1.0)], indices: vec![0, 1, 2, 0, 2, 3] };
        let id = r.add_dynamic_mesh(&plate, super::DynamicMaterial { class: crate::MaterialClass::Opaque, color: [0.5, 0.5, 0.5, 1.0], texture: None });
        let table = r.scene_material_count;
        r.materials[table].shading = super::SHADING_CAR;
        let at = Vec3::new(0.0, 50.0, 0.0);
        for quality in [super::QualityLevel::Low, super::QualityLevel::Medium, super::QualityLevel::High] {
            r.set_quality(super::RenderQuality { shadows: quality, ..r.quality });
            for tilt in [0.2f32, 0.5, 0.8, 1.1] {
                let turn = glam::Mat4::from_rotation_x(-tilt);
                let normal = turn.transform_vector3(Vec3::Y);
                assert!(normal.dot(r.env.sun_dir) > 0.1, "{tilt}: the plate faces the sun");
                let place = glam::Mat4::from_translation(at) * turn;
                let object = |transform| super::DynamicObject { mesh: id, transform, tint: [1.0; 4] };
                let camera = super::Camera::look_at(at + normal * 3.0, at, 1.0, 1.6, 0.3, 5000.0);
                let above = glam::Mat4::from_translation(r.env.sun_dir * 2.0) * place * glam::Mat4::from_scale(Vec3::splat(0.2));
                let mut shot = |on: bool, objects: &[super::DynamicObject]| {
                    r.set_shadows(on);
                    let mut last = r.capture(&camera, objects).unwrap();
                    for _ in 0..200 {
                        let next = r.capture(&camera, objects).unwrap();
                        if next == last {
                            break;
                        }
                        last = next;
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    last
                };
                let case = format!("{quality:?}, tilt {tilt}");
                let ((w, h, free), (.., own)) = (shot(false, &[object(place)]), shot(true, &[object(place)]));
                let (.., cast) = shot(true, &[object(place), object(above)]);
                let differ = |other: &[u8]| {
                    (h / 2 - 40..h / 2 + 40).flat_map(|y| (w / 2 - 40..w / 2 + 40).map(move |x| ((y * w + x) * 4) as usize)).filter(|&i| free[i..i + 3] != other[i..i + 3]).count()
                };
                assert!(differ(&shot(true, &[]).2) > 6000, "{case}: no plate");
                assert_eq!(differ(&own), 0, "{case}: the plate shades itself");
                assert!(differ(&cast) > 100, "{case}: no shadow falls on the plate");
            }
        }
    }

    #[test]
    fn car_lamp_camera_holds_the_car() {
        let c = Vec3::new(100.0, 20.0, 50.0);
        let vp = car_lamp_view_proj(c + Vec3::new(9.0, 12.0, 14.0), c).unwrap();
        for v in [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y, Vec3::Z, Vec3::NEG_Z] {
            let p = vp.project_point3(c + v * CAR_LAMP_RADIUS * 0.95);
            assert!(p.x.abs() < 1.0 && p.y.abs() < 1.0 && (0.0..1.0).contains(&p.z), "{v} -> {p}");
        }
        assert!(car_lamp_view_proj(c + Vec3::Y, c).is_none());
    }

    #[test]
    fn half_floats_for_terrain_scales() {
        use super::{f16_bits, terrain_scales};
        assert_eq!(f16_bits(1.0), 0x3c00);
        assert_eq!(f16_bits(-2.0), 0xc000);
        assert_eq!(f16_bits(0.0), 0);
        // 0.0008 (BlendingClouds masks)
        assert_eq!(f16_bits(0.0008), 0x128e);
        let (a, b, c) = terrain_scales(0.004, 0.005, 0.0008);
        assert_eq!((f32::from_bits(a), f32::from_bits(b), c >> 16), (0.004, 0.005, 0x128e));
    }
}

/// Shifts the image by `ndc` (x right, y up), as TMVS adds its jitter to the projection's third row
/// (engine.cpp:3103-3107); RH projection, w = -z.
fn jitter_proj(mut proj: Mat4, ndc: [f32; 2]) -> Mat4 {
    proj.z_axis.x -= ndc[0];
    proj.z_axis.y -= ndc[1];
    proj
}
