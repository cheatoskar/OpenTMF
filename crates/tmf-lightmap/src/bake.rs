//! Own lightmap baker for tracks the game never lit (no cache): CPU ray tracing over the render
//! scene into exactly the atlas layout TM would use (same corpus allocation, same lightmap UVs),
//! so the result goes through [`crate::prepare::prepare`] like a cached atlas.
//!
//! Per texel: world position and normal from rasterising the corpus' lightmap UVs, sun visibility
//! (jittered rays in a small cone) and cosine-weighted sky visibility. Encoding follows the game's
//! two modes: Day/Sunrise R = ambient occlusion, G = sun
//! visibility; Sunset/Night RGB light. Coefficients are fitted against the game's own caches
//! (`lightmap-bake --compare`).

use std::time::{Duration, Instant};

use rayon::prelude::*;
use tmf_scene::{RenderLayer, RenderScene, RenderSceneExtras};

use crate::bvh::{Bvh, Tri, add, cross, dot, normalize, scale, sub};
use crate::cache::{CacheInfo, CacheMap};
use crate::{CorpusTable, Format, Texture};

/// Bump when the output of the same input changes; part of the cache key. v10: Night adds the shadowed block
/// lights. v11: soft spot sources, no shell shadows, Night moon cone 40°. v12: only the receivers of the game's
/// lightmap pass write texels ([`writes_lightmap`]). v13: stadium lamps on the ground in Sunset. v14: Sunset lamps on most
/// materials, fabric tents, small parts keep off the islands of others. v15: every block material writes the UV set its
/// shader reads.
pub const BAKER_VERSION: u32 = 15;
pub const ATLAS_SIZE: u32 = 2048;

/// Atlas for a track on open ground of any size: from about twice the cells of the game's field on, 2k leaves each
/// cell too few texels for the shadows on it. Other tracks keep the size they always had.
pub fn open_ground_size(size: u32, corpora: usize) -> u32 {
    if corpora > 2500 { size.max(2 * ATLAS_SIZE) } else { size }
}
/// First quality parameter of our cache files ("KBML"); TM writes small counts there.
pub const BAKED_MARKER: u32 = 0x4C4D_424B;

/// Whether a cache header comes from our baker (then the lightmap UV set per mesh follows
/// [`choose_uv_set`], since the atlas has no black gutters to rank the sets by).
pub fn is_baked(c: &CacheInfo) -> bool {
    c.params_u32[0] == BAKED_MARKER
}
/// TM's `LightMapQuality` setting (`8k^2`, `4k^2`, `2k^2`, `None`): the atlas
/// edge. 2k is what every bundled cache uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Quality {
    Off,
    #[default]
    K2,
    K4,
    K8,
}

impl Quality {
    pub fn size(self) -> Option<u32> {
        match self {
            Quality::Off => None,
            Quality::K2 => Some(2048),
            Quality::K4 => Some(4096),
            Quality::K8 => Some(8192),
        }
    }

    /// `2k`, `4k^2`, `8192`, `off`, `none` (case-insensitive).
    pub fn parse(s: &str) -> Option<Quality> {
        match s.trim().to_ascii_lowercase().trim_end_matches("^2").trim_end_matches("k²") {
            "off" | "none" | "0" => Some(Quality::Off),
            "2" | "2k" | "2048" => Some(Quality::K2),
            "4" | "4k" | "4096" => Some(Quality::K4),
            "8" | "8k" | "8192" => Some(Quality::K8),
            _ => None,
        }
    }
}

/// Outside block (stadium shell "Warp") in cells; read from every Stadium cache.
pub const STADIUM_OUTSIDE: (u32, u32) = (6, 10);

/// R of open texels in the Day/Sunrise caches tops out at 30/31 (DXT1); G reaches 1 (measured).
const AMB_SCALE: f32 = 0.969;
const DIR_SCALE: f32 = 1.0;
/// Materials whose texels the game's Day/Sunrise caches show without any sky occlusion (R at its
/// maximum on every Nadeo track): the stadium shell.
const SHELL: &str = "stadiumwarp";

/// Material stems without the lightmap shader flag (0x1000) that sit in lightmapped solids. Their texture
/// coordinates span the whole cell, so as receivers they overwrite the ground of their block.
const NO_LIGHTMAP: &[&str] = &["skyday", "stadiumgrassfence", "stadiumstartsignglow", "stadiumwarpspotsglow", "stadiumwarpspotsglowback", "stadiumwater"];

/// The one shell material the game writes: the outside block of every shipped cache holds its islands and black.
const SHELL_RECEIVER: &str = "stadiumwarpgrassprelightgen";

/// City-block distance in texels of a 2k atlas by which the game grows the islands of the outside block.
const SHELL_GROW: u32 = 8;

/// Whether a mesh with this material writes texels of its corpus' block (`outside` = the stadium shell's block).
pub fn writes_lightmap(source_path: &str, outside: bool) -> bool {
    let name = source_path.rsplit(['\\', '/']).next().unwrap_or("").to_ascii_lowercase();
    let stem = name.strip_suffix(".material.gbx").unwrap_or(&name);
    if outside { stem == SHELL_RECEIVER } else { !NO_LIGHTMAP.contains(&stem) }
}

/// Parts of the stadium shell that read a lightmap but write none: the game leaves them black, in every mood
///. `StadiumWarpGrass` reads none (`Grass TOcc NoLightGenP`).
pub(crate) fn shell_stays_black(source_path: &str) -> bool {
    let name = source_path.rsplit(['\\', '/']).next().unwrap_or("").to_ascii_lowercase();
    name.starts_with("stadiumwarp") && name != "stadiumwarpgrass.material.gbx" && !writes_lightmap(source_path, true)
}

/// Stadium sun per mood as the game's lightmap pass uses it: half angle of the sample cone in degrees
/// (`GxLightDirectional` +0x5c, chunk 0x04007005 of `Stadium\Media\Moods\<mood>\Directional.SceneLight.Gbx`,
/// read by `ComputeSpherePoints_Dir` 00543500) and sample count (`CHmsPackLightMap` +0x200, stored in the
/// cache header as the second quality parameter: 64 Day/Sunrise, 25 Sunset/Night). Sunset (4°) keeps the 1° cone
/// its encodings were fitted with: two refits with the exe's settings matched the atlas as well but the image worse
///.
fn stadium_sun(decoration: &str) -> Option<(f32, u32)> {
    match decoration.to_ascii_lowercase().as_str() {
        "day" => Some((40.0, 64)),
        "sunrise" => Some((10.0, 64)),
        "night" => Some((40.0, 25)),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Encoding {
    /// Day/Sunrise (`AmbDirOccAsRedGreen`): `R = r[0] + r[1]·sky^r[2]`, `G = g[0] + g[1]·sun^g[2]`, B = 0.
    AmbDirOcc { r: [f32; 3], g: [f32; 3] },
    /// Sunset/Night: `rgb = bias + sun·vis·max(0, N·L) + sky·skyvis + light·lamps` (lamps = [`BakeLight`] sum).
    Rgb { bias: [f32; 3], sun: [f32; 3], sky: [f32; 3], light: [f32; 3] },
}

impl Encoding {
    /// Day/Sunrise follow the exe (`RenderAccumEnd` 00543cb0, `AccumNorm` shader): `pow(accum, power)` with
    /// power = mood settings f0 (R, 0.8) and f1 (G, Day 1.25, Sunrise 1.0); the scales are measured on the
    /// caches. Sunset/Night: least squares over 8/12 Nadeo tracks, all
    /// materials together, `material_encoding`. `decoration` = mood name.
    pub fn for_mood(decoration: &str) -> Encoding {
        match decoration.to_ascii_lowercase().as_str() {
            "day" => Encoding::AmbDirOcc { r: [0.0, AMB_SCALE, 0.8], g: [0.0, DIR_SCALE, 1.25] },
            "sunrise" => Encoding::AmbDirOcc { r: [0.0, AMB_SCALE, 0.8], g: [0.0, DIR_SCALE, 1.0] },
            "night" => crate::material_encoding::rgb(crate::material_encoding::NIGHT_ALL),
            _ => crate::material_encoding::scaled(crate::material_encoding::SUNSET_ALL, crate::material_encoding::SUNSET_GAIN),
        }
    }

    /// [`Encoding::for_mood`] for an environment. Outside the Stadium the pixel shaders read no lightmap
    /// at all (`Techno\\*` shaders: `Light = Color0*VDepAmbOcc + (Color1 - Color0)*ShadowDiffus`, the two
    /// factors come from the shadow buffer), and the game ships no cache
    /// for them. The bake stands in for that buffer, so it stores the visibilities as they are:
    /// R = sky (ambient occlusion), G = sun (shadow), identity, any mood.
    pub fn for_environment(environment: &str, decoration: &str) -> Encoding {
        if environment.eq_ignore_ascii_case("stadium") {
            Encoding::for_mood(decoration)
        } else {
            Encoding::AmbDirOcc { r: [0.0, 1.0, 1.0], g: [0.0, 1.0, 1.0] }
        }
    }

    pub fn amb_dir_occ(&self) -> bool {
        matches!(self, Encoding::AmbDirOcc { .. })
    }
}

/// A spot or ball light of a block (`CPlugTreeLight`) in world space. The game's lightmap pass adds these in the
/// RGB moods only (analysis of the original executable 00545d60 renders spots and balls when the atlas is not
/// `AmbDirOccAsRedGreen`), per light `rgb · max(0, 1 − d²/r²) · max(N·L, 0) · cone · lit` with a linear cone
/// ramp (`LightMap\Media\Shader\LightSpot PC3`, `Lights.Phlsl.Inc` `DoLightSpot`) and a shadow map from the
/// light (`ShadowLightSpot` 00543970).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BakeLight {
    pub pos: [f32; 3],
    /// Beam direction (unit), unused for balls.
    pub dir: [f32; 3],
    pub color: [f32; 3],
    pub radius: f32,
    /// Cosines of the half cone angles; both below -1.5 for a ball.
    pub cos_inner: f32,
    pub cos_outer: f32,
    /// Half extent of the square light source (`GxLightBall` +0x80); above 0.01 a spot is averaged over
    /// [`SPOT_GRID`]² positions spread over it (soft shadows).
    pub source_size: f32,
}

/// Spot positions per side of the source square: analysis of the original executable (00541690) takes
/// `(round(sqrt(n) + 0.5) / 2) · 2 + 1` with n = 25 spot samples (third sample count of every Sunset/Night cache,
/// `[1, 25, 25]`; Day/Sunrise `[256, 64, 1]`).
pub const SPOT_GRID: usize = 7;

impl BakeLight {
    pub fn is_ball(&self) -> bool {
        self.cos_outer < -1.5
    }

    /// Distance from `pos` within which some source position can light a point.
    pub(crate) fn reach(&self) -> f32 {
        self.radius + if self.is_ball() { 0.0 } else { self.source_size * std::f32::consts::SQRT_2 }
    }

    /// Positions the lightmap pass renders this light from: `RenderLightSpotMulti` (00545a40) moves a spot with a
    /// source above 0.01 m over a square grid in its own x/y plane, step `2 · size / (n − 1)`.
    pub fn positions(&self) -> Vec<[f32; 3]> {
        if self.is_ball() || self.source_size <= 0.01 {
            return vec![self.pos];
        }
        let (t, b) = onb(self.dir);
        let n = SPOT_GRID;
        let step = 2.0 * self.source_size / (n - 1) as f32;
        let h = (n / 2) as f32;
        let mut v = Vec::with_capacity(n * n);
        for j in 0..n {
            for i in 0..n {
                let (x, y) = ((i as f32 - h) * step, (j as f32 - h) * step);
                v.push(add(self.pos, add(scale(t, x), scale(b, y))));
            }
        }
        v
    }

    /// Light at `p` with normal `n` without shadows, and the distance to the light (0 = no light).
    pub fn unshadowed(&self, p: [f32; 3], n: [f32; 3]) -> ([f32; 3], f32) {
        let to = sub(self.pos, p);
        let d2 = dot(to, to);
        let r2 = self.radius * self.radius;
        if d2 >= r2 || d2 < 1e-8 {
            return ([0.0; 3], 0.0);
        }
        let d = d2.sqrt();
        let l = scale(to, 1.0 / d);
        let ndl = dot(n, l);
        if ndl <= 0.0 {
            return ([0.0; 3], 0.0);
        }
        let cone = if self.is_ball() {
            1.0
        } else {
            let c = -dot(l, self.dir);
            ((c - self.cos_outer) / (self.cos_inner - self.cos_outer).max(1e-4)).clamp(0.0, 1.0)
        };
        let a = (1.0 - d2 / r2) * ndl * cone;
        if a <= 0.0 {
            return ([0.0; 3], 0.0);
        }
        (self.color.map(|c| c * a), d)
    }
}

/// Lights of the scene with exact duplicates removed (a solid placed by several corpora at one spot).
pub fn unique_lights(lights: &[BakeLight]) -> Vec<BakeLight> {
    let mut seen = std::collections::HashSet::new();
    lights
        .iter()
        .filter(|l| {
            let key: Vec<u32> =
                l.pos.iter().chain(&l.dir).chain(&l.color).chain(&[l.radius, l.cos_inner, l.cos_outer, l.source_size]).map(|v| v.to_bits()).collect();
            seen.insert(key)
        })
        .copied()
        .collect()
}

const SUNSET: &str = "sunset";

/// Strength of a lamp in the game's Stadium atlases relative to its colour, measured per lamp group and mood
///: stand floodlights (radius 2000), corner floodlights (1500), floodlight masts
/// (700), lamps of blocks.
pub(crate) fn lamp_gain(sunset: bool, radius: f32) -> f32 {
    let g = if sunset { [2.0, 0.33, 2.5, 0.5] } else { [1.85, 0.92, 1.9, 0.75] };
    g[[1900.0, 1400.0, 600.0].iter().position(|r| radius >= *r).unwrap_or(3)]
}

#[derive(Clone, Debug)]
pub struct BakeParams {
    pub size: u32,
    /// Outside block size in cells (applies only when exactly one corpus is the shell).
    pub outside: (u32, u32),
    /// Unit vector towards the sun (or moon), as `tmf_mood::MoodParams::bake_light_dir`.
    pub light_dir: [f32; 3],
    pub encoding: Encoding,
    pub sun_rays: u32,
    /// Half angle of the sun cone in degrees (soft shadow edge).
    pub sun_cone_deg: f32,
    /// Rounded up to a square number (stratified).
    pub sky_rays: u32,
    /// Sky rays further than this count as open sky; 0 = no limit.
    pub sky_distance: f32,
    /// Edge-aware box filter radius in texels over sun / sky visibility (noise of few rays).
    pub sun_filter: u32,
    pub sky_filter: u32,
    /// Dots on stderr per 10 % traced.
    /// Stadium Sunset/Night: per-material encoding for this mood (`material_encoding`, lowercase
    /// mood name); `None` = [`BakeParams::encoding`] for everything.
    pub material_table: Option<String>,
    /// Own rayon pool of this many threads (e.g. in a game client next to rendering); `None` =
    /// the global pool.
    pub threads: Option<usize>,
    pub progress: bool,
    /// Calibration: the game's atlas (RGBA8, loaded orientation) decides the lightmap UV set.
    pub reference: Option<std::sync::Arc<Vec<u8>>>,
    /// Lower-case substrings of material paths that cast no shadow.
    pub skip_occluders: Vec<String>,
    /// Further substrings that hide no sky but still cast sun shadows (GPU atlas and CPU paths; the
    /// point-list GPU path `gpu_raster = false` ignores them).
    pub sky_skip_occluders: Vec<String>,
    /// Extra materials (substrings) that cast no shadow from the block lights.
    pub light_skip_occluders: Vec<String>,
    /// `AmbDirOcc`: receivers whose material path contains one of these substrings get the open-sky R.
    pub open_sky_receivers: Vec<String>,
    /// One-sided sun occluders: 1 = a triangle casts a shadow only if its back faces the sun (like a
    /// shadow-map pass with front faces culled); fits the game's G channel best. 0 = two-sided.
    pub sun_cull: i32,
    /// Sky occluders one-sided like [`BakeParams::sun_cull`] (1) or two-sided (0).
    pub sky_cull: i32,
    /// Sun samples below the surface's horizon still count when nothing hides them (the game's
    /// `AmbDirOcc` pass tests depth only; N·L is applied when the lightmap is shaded).
    pub sun_backfacing: bool,
    /// Sun term = mean over the cone directions of visibility·max(N·L, 0) (stored N·L = 1): the RGB pass
    /// lights each direction with `DoLightDir` (shader `AccumLightDir`), so a wide cone (Night 40°) still
    /// lights surfaces the cone's axis grazes.
    pub sun_cosine: bool,
    /// Calibration: estimate the light direction from the reference atlas' G channel and bake with it.
    pub fit_light: bool,
    /// Visibility from shadow maps on the GPU when an adapter exists (`gpu.rs`); else rays.
    pub gpu: bool,
    /// GPU: sun shadow maps (directions inside the cone) and sky shadow maps (directions on a sphere).
    pub gpu_sun_passes: u32,
    pub gpu_sky_dirs: u32,
    /// GPU: shadow map edge in pixels.
    pub gpu_sun_res: u32,
    pub gpu_sky_res: u32,
    /// GPU: depth bias and normal offset in shadow map texels.
    pub gpu_bias: (f32, f32),
    /// GPU: slab width for the range-limited sky term, as a fraction of `sky_distance`.
    pub gpu_slab: f32,
    /// GPU: raster, smoothing, encoding and dilation on the GPU too (`gpu_atlas`); off = only the
    /// visibility terms come from the GPU, the rest runs on the CPU.
    pub gpu_raster: bool,
    /// Keep the per-texel terms ([`Features`]); the CLI diagnostics need them, a game client does not.
    pub want_features: bool,
    /// Lamps: skip materials whose encoding reads none and what cannot stand in a ray's way ([`crate::sight`]). Same atlas.
    pub lamp_shortcuts: bool,
    /// Diagnostics: cell in metres and cells per side of a coarse one of [`crate::sight::SightGrid`].
    pub sight_cells: Option<(f32, usize)>,
    /// GPU: wait after every stage so [`BakeStats::stages`] are exact (slightly slower).
    pub profile: bool,
    /// GPU: memory one atlas strip may use (bytes); larger atlases are baked in strips.
    pub gpu_budget: u64,
    /// Stage progress in thousandths (setup 100, GPU atlas or rays done 950); the caller sets 1000 when it is done.
    pub progress_permille: Option<std::sync::Arc<std::sync::atomic::AtomicU32>>,
    /// Block lights; used by the RGB encodings only (Day/Sunrise atlases carry no lamp light).
    pub lights: Vec<BakeLight>,
}

impl BakeParams {
    /// The encodings read the block light term. `LM_BAKE_ALL_LIGHTS` computes it anyway (fitting the tables).
    pub fn uses_lights(&self) -> bool {
        let gain = |e: &Encoding| matches!(e, Encoding::Rgb { light, .. } if light.iter().any(|v| *v != 0.0));
        gain(&self.encoding)
            || self.material_table.as_deref().is_some_and(|m| m == SUNSET || crate::material_encoding::mood_uses_lights(m))
            || std::env::var_os("LM_BAKE_ALL_LIGHTS").is_some()
    }

    /// Stadium Sunset/Night with the scene's lamps: the fixed stadium lamps give the field its light in the game's
    /// atlas, bright at the border and darker towards the middle. Without lamps (the caller has none) the encoding
    /// fitted for that stays.
    pub(crate) fn with_scaled_lamps(&self) -> Option<BakeParams> {
        use crate::material_encoding as me;
        let mood = self.material_table.as_deref().filter(|m| !self.lights.is_empty() && !m.ends_with(me::LAMPS))?;
        let sunset = mood == SUNSET;
        let mut p = self.clone();
        p.material_table = Some(format!("{mood}{}", me::LAMPS));
        if !sunset {
            p.encoding = me::rgb(me::NIGHT_LAMPS_ALL);
        }
        // The game lights the bottom of pools: the water above hides no lamp.
        p.light_skip_occluders.push("stadiumwater".into());
        for l in &mut p.lights {
            let g = lamp_gain(sunset, l.radius);
            l.color = l.color.map(|c| c * g);
        }
        Some(p)
    }

    pub fn new(environment: &str, decoration: &str, light_dir: [f32; 3]) -> Self {
        let mut p = Self::base(environment, decoration, light_dir);
        // Sunset: see `stadium_sun`.
        p.sun_cosine = !p.encoding.amb_dir_occ() && !decoration.eq_ignore_ascii_case("sunset");
        let stadium = environment.eq_ignore_ascii_case("stadium");
        if stadium {
            // The shell casts no lamp shadows in the game's atlases: the stand floodlights sit behind it and still
            // light the field (per-light-group fit to the A03/C12 caches).
            p.light_skip_occluders = vec![SHELL.into()];
        }
        if let Some((cone, samples)) = stadium.then(|| stadium_sun(decoration)).flatten() {
            p.sun_cone_deg = cone;
            p.gpu_sun_passes = samples;
        }
        if stadium && p.encoding.amb_dir_occ() {
            p.sun_rays = 16;
            p.sun_backfacing = true;
            // Water and other one-sided surfaces seen from below hide no sky in the game's caches.
            p.sky_cull = 1;
            // No range: elevated roads darken the ground far below them in the caches.
            p.sky_distance = 0.0;
            // Neither the stadium shell nor the ground hides sky in the caches (the shell's sun shadows
            // are there, the ground casts none anyway with one-sided occluders).
            p.sky_skip_occluders = vec![SHELL.into(), "stadiumgrass".into()];
            p.open_sky_receivers = vec![SHELL.into()];
        }
        p
    }

    fn base(environment: &str, decoration: &str, light_dir: [f32; 3]) -> Self {
        BakeParams {
            size: ATLAS_SIZE,
            outside: if environment.eq_ignore_ascii_case("stadium") { STADIUM_OUTSIDE } else { (0, 0) },
            light_dir: normalize(light_dir),
            encoding: Encoding::for_environment(environment, decoration),
            sun_rays: 4,
            sun_cone_deg: 1.0,
            sky_rays: 16,
            sky_distance: 100.0,
            sun_filter: 1,
            sky_filter: 2,
            progress: false,
            threads: None,
            // Day/Sunrise per-material fits were not better than the binned constants on held-out tracks.
            material_table: {
                let mood = decoration.to_ascii_lowercase();
                (environment.eq_ignore_ascii_case("stadium") && (mood == "sunset" || mood == "night")).then_some(mood)
            },
            reference: None,
            skip_occluders: vec!["skydome".into(), "grassfence".into()],
            sky_skip_occluders: Vec::new(),
            light_skip_occluders: Vec::new(),
            open_sky_receivers: Vec::new(),
            fit_light: false,
            sun_cull: 1,
            sky_cull: 0,
            sun_backfacing: false,
            sun_cosine: false,
            gpu: cfg!(feature = "gpu"),
            gpu_sun_passes: 8,
            gpu_sky_dirs: 64,
            gpu_sun_res: 4096,
            gpu_sky_res: 2048,
            gpu_bias: (0.5, 0.3),
            gpu_slab: 0.25,
            gpu_raster: true,
            want_features: false,
            lamp_shortcuts: true,
            sight_cells: None,
            profile: false,
            gpu_budget: 768 << 20,
            progress_permille: None,
            lights: Vec::new(),
        }
    }
}

/// Raw per-texel terms before encoding (dense, `size²`, row 0 = atlas v 0).
pub struct Features {
    pub size: u32,
    /// Texel index -> sample, `u32::MAX` = no geometry.
    pub index: Vec<u32>,
    /// `[sun visibility, N·L, sky visibility]` per sample.
    pub samples: Vec<[f32; 3]>,
    /// Material of the surface per sample (diagnostics).
    pub material: Vec<u32>,
    /// Mesh index per sample.
    pub mesh: Vec<u32>,
    /// World position and normal per sample (diagnostics).
    pub points: Vec<([f32; 3], [f32; 3])>,
    /// Atlas grid (cols, rows); texels are dilated within their cell.
    pub grid: (u32, u32),
    /// Block light per sample (RGB, shadowed, before encoding); empty without lights.
    pub lights: Vec<[f32; 3]>,
}

#[derive(Clone, Debug, Default)]
pub struct BakeStats {
    pub grid: (u32, u32, u32),
    pub corpora: usize,
    pub receivers: usize,
    pub occluder_triangles: usize,
    pub texels: usize,
    pub meshes_per_set: Vec<usize>,
    pub meshes_without_set: usize,
    /// With [`BakeParams::reference`]: meshes where the heuristic picked the same set, of all.
    pub reference_agree: (usize, usize),
    /// Tile counts were estimated from the UVs (no shim data for this environment).
    pub estimated_tiles: bool,
    /// With [`BakeParams::fit_light`]: direction and correlation with the reference.
    pub fitted_light: Option<([f32; 3], f32)>,
    pub t_setup: Duration,
    pub t_bvh: Duration,
    pub t_raster: Duration,
    pub t_trace: Duration,
    pub t_smooth: Duration,
    pub t_encode: Duration,
    /// Visibility came from the GPU shadow maps ([`crate::gpu`]), not from the CPU rays.
    pub gpu: bool,
    /// Whole bake on the GPU ([`crate::gpu_atlas`]): the CPU stage times above are then 0.
    pub gpu_atlas: bool,
    /// GPU stage times, in order of first use.
    pub stages: Vec<(&'static str, Duration)>,
    pub strips: u32,
    /// GPU submissions of the block light pass (each waited for).
    pub light_tiles: u32,
}

pub struct BakeOutput {
    /// RGBA8, 2 mips, flipped like a loaded cache atlas (row 0 = atlas v 0).
    pub atlas: Texture,
    /// Cache header describing the grid (for [`crate::Lightmap`] / the cache file).
    pub cache: CacheInfo,
    /// Lightmap UV set chosen per mesh (`None`: mesh not lit by the atlas).
    pub mesh_set: Vec<Option<usize>>,
    /// [`uv_set_metrics`] per mesh (empty for meshes without receivers).
    pub mesh_metrics: Vec<Vec<Option<(f32, f32)>>>,
    pub features: Features,
    pub stats: BakeStats,
    /// Allocation input and result (diagnostics: cell order against a game atlas).
    pub table: CorpusTable,
    pub mapping: crate::alloc::Mapping,
}

/// Bakes the atlas for a scene with the shim's corpus data.
pub fn bake_scene(
    scene: &RenderScene,
    extras: &RenderSceneExtras,
    map_uid: &str,
    decoration: &str,
    p: &BakeParams,
) -> Result<BakeOutput, String> {
    let lamps = p.with_scaled_lamps();
    let p = lamps.as_ref().unwrap_or(p);
    match p.threads {
        Some(n) => rayon::ThreadPoolBuilder::new()
            .num_threads(n.max(1))
            .thread_name(|i| format!("lightmap-bake-{i}"))
            .build()
            .map_err(|e| e.to_string())?
            .install(|| bake_in_pool(scene, extras, map_uid, decoration, p)),
        None => bake_in_pool(scene, extras, map_uid, decoration, p),
    }
}

fn bake_in_pool(
    scene: &RenderScene,
    extras: &RenderSceneExtras,
    map_uid: &str,
    decoration: &str,
    p: &BakeParams,
) -> Result<BakeOutput, String> {
    let t0 = Instant::now();
    let mut stats = BakeStats::default();
    let prog = |v: u32| {
        if let Some(a) = &p.progress_permille {
            a.store(v, std::sync::atomic::Ordering::Relaxed);
        }
    };
    if extras.corpora.is_empty() {
        return Err("render scene without corpus data".into());
    }
    if crate::original_has_no_lightmap(extras) {
        return Err(crate::prepare::Fallback::NoLightmapInOriginal.to_string());
    }
    let mut tiles: Vec<u32> = extras.corpora.iter().map(|c| c.tile_count_u.unwrap_or(0)).collect();
    if tiles.iter().all(|&t| t == 0) {
        // The shim has no PreLightGenTileCountU for this environment: take it from the UVs.
        tiles = estimate_tiles(scene, extras);
        stats.estimated_tiles = true;
    }
    let table = CorpusTable::from_scene_with_tiles(extras, false, &tiles);
    let blocks = table.blocks();
    let mapping = crate::allocate(&blocks, p.size, p.outside);
    stats.grid = (mapping.cols, mapping.rows, mapping.used);
    stats.corpora = blocks.len();
    let mut rects = crate::instance_rects(&mapping, &table.instance_corpus);
    rects.resize(scene.instances.len(), [0.0; 4]);
    let span = |inst: usize| -> u32 {
        table
            .instance_corpus
            .get(inst)
            .copied()
            .flatten()
            .map(|c| &table.corpora[c as usize])
            .map_or(1, |c| if c.outside { 1 } else { c.tile_count_u.max(1) })
    };

    // Receivers per mesh, then one lightmap UV set per mesh.
    let is_shell = |inst: usize| table.instance_corpus.get(inst).copied().flatten().is_some_and(|c| table.corpora[c as usize].outside);
    let mut by_mesh: Vec<Vec<usize>> = vec![Vec::new(); scene.meshes.len()];
    for (i, inst) in scene.instances.iter().enumerate() {
        let writes = |m: &tmf_scene::Material| writes_lightmap(&m.source_path, is_shell(i));
        if rects[i][0] > 0.0
            && inst.lod_level == 0
            && (inst.mesh as usize) < scene.meshes.len()
            && scene.materials.get(inst.material as usize).is_none_or(writes)
        {
            by_mesh[inst.mesh as usize].push(i);
        }
    }
    let mut mesh_set = vec![None; scene.meshes.len()];
    let mut mesh_metrics = vec![Vec::new(); scene.meshes.len()];
    let mut mesh_uv: Vec<Vec<[f32; 2]>> = vec![Vec::new(); scene.meshes.len()];
    struct Choice {
        metrics: Vec<Option<(f32, f32)>>,
        set: Option<usize>,
        uv: Vec<[f32; 2]>,
        /// With a reference atlas: did the heuristic agree with the best set.
        agree: Option<bool>,
    }
    let choices: Vec<Option<Choice>> = by_mesh
        .par_iter()
        .enumerate()
        .map(|(mi, insts)| {
            if insts.is_empty() {
                return None;
            }
            let tiles = insts.iter().map(|&i| span(i)).max().unwrap_or(1);
            let sets = crate::prepare::uv_sets(scene, Some(extras), mi);
            let metrics = uv_set_metrics(&sets, &scene.meshes[mi].indices, scene.meshes[mi].vertices.len(), tiles);
            let material = &scene.materials[scene.instances[insts[0]].material as usize].source_path;
            let table = table_uv_set(material, &sets, &scene.meshes[mi].indices, scene.meshes[mi].vertices.len(), tiles);
            let mut choice = table.or_else(|| pick(&metrics));
            let mut agree = None;
            if let Some(reference) = &p.reference {
                // Calibration only: among the valid sets, the one landing on the most lit texels.
                let heuristic = choice;
                let mut best = (-1.0f32, None);
                for (k, m) in metrics.iter().enumerate() {
                    if m.is_none() {
                        continue;
                    }
                    let tris = crate::prepare::sample_triangles(&sets[k], &scene.meshes[mi].indices);
                    let c: f32 = insts
                        .iter()
                        .take(4)
                        .map(|&i| crate::coverage_above(reference, p.size, rects[i], &tris, 0))
                        .sum();
                    if c > best.0 {
                        best = (c, Some(k));
                    }
                }
                choice = best.1;
                if choice.is_some() {
                    agree = Some(heuristic == choice);
                }
            }
            let uv = choice.and_then(|k| sets.into_iter().nth(k)).unwrap_or_default();
            Some(Choice { metrics, set: choice, uv, agree })
        })
        .collect();
    for (mi, c) in choices.into_iter().enumerate() {
        let Some(c) = c else { continue };
        if let Some(a) = c.agree {
            stats.reference_agree.1 += 1;
            stats.reference_agree.0 += a as usize;
        }
        mesh_metrics[mi] = c.metrics;
        match c.set {
            Some(k) => {
                if stats.meshes_per_set.len() <= k {
                    stats.meshes_per_set.resize(k + 1, 0);
                }
                stats.meshes_per_set[k] += 1;
                mesh_set[mi] = Some(k);
                mesh_uv[mi] = c.uv;
            }
            None => stats.meshes_without_set += 1,
        }
    }
    // Later meshes overwrite texels of earlier ones. A set that covers its texels several times over is no lightmap
    // parametrisation (small parts mapped by their texture's set): it gives way to the meshes with islands of their own.
    let shared = |mi: usize| mesh_set[mi].and_then(|k| *mesh_metrics[mi].get(k)?).is_some_and(|(overlap, _)| overlap > SHARED);
    let mut order: Vec<usize> = (0..by_mesh.len()).filter(|&mi| mesh_set[mi].is_some()).collect();
    order.sort_by_key(|&mi| !shared(mi));
    stats.t_setup = t0.elapsed();
    prog(100);
    if p.progress {
        eprintln!("Setup {:.2} s", stats.t_setup.as_secs_f64());
    }

    let finish_shell = |atlas: &mut Texture| {
        let shell: Vec<(usize, usize)> =
            by_mesh.iter().enumerate().flat_map(|(mi, v)| v.iter().filter(|&&i| is_shell(i)).map(move |&i| (mi, i))).collect();
        let Some(&(_, first)) = shell.first() else { return };
        let block = Block::of(rects[first], 1, atlas.width);
        let mut lit = vec![false; block.w * block.h];
        for (mi, i) in shell {
            for t in scene.meshes[mi].indices.as_chunks::<3>().0 {
                let Some(px) = tri_px(&mesh_uv[mi], t, rects[i], atlas.width as f32) else { continue };
                let px = px.map(|q| [q[0] - block.x as f32, q[1] - block.y as f32]);
                raster_tri(px, block.w, block.h, |x, y, _| lit[y * block.w + x] = true);
            }
        }
        blacken_beyond(atlas, &block, &lit, SHELL_GROW * atlas.width / ATLAS_SIZE);
    };

    let make_cache = |p: &BakeParams| CacheInfo {
        map_uid: map_uid.to_string(),
        decoration: decoration.to_string(),
        maps: vec![CacheMap {
            cols: mapping.cols,
            rows: mapping.rows,
            used: mapping.used,
            outside_cols: if blocks.iter().filter(|b| b.outside).count() == 1 { p.outside.0 } else { 0 },
            outside_rows: if blocks.iter().filter(|b| b.outside).count() == 1 { p.outside.1 } else { 0 },
        }],
        flag: p.encoding.amb_dir_occ(),
        params_u32: [BAKED_MARKER, BAKER_VERSION, p.sky_rays],
        params_f32: [p.sun_cone_deg, p.sky_distance],
        sort_mode: 1,
        alloc_mode: 2,
        size: p.size,
    };
    let gpu = gpu_baker(p);
    #[cfg(feature = "gpu")]
    let _alone = gpu.map(|g| g.alone());
    #[cfg(feature = "gpu")]
    if let Some(g) = gpu.filter(|_| p.gpu_raster && !p.fit_light) {
        let t = Instant::now();
        match bake_atlas_gpu(g, scene, p, &by_mesh, &order, &shared, &mesh_uv, &rects, &span, (mapping.cols, mapping.rows), &mut stats) {
            Ok((mut atlas, features)) => {
                let _ = t;
                finish_shell(&mut atlas);
                prog(950);
                return Ok(BakeOutput { atlas, cache: make_cache(p), mesh_set, mesh_metrics, features, stats, table, mapping });
            }
            Err(e) => eprintln!("Lightmap bake: GPU bake failed ({e}), continuing with CPU raster"),
        }
    }

    let t1 = Instant::now();
    let occ = occluders(scene, &p.skip_occluders);
    stats.occluder_triangles = occ.len();
    // Calibration (`fit_light`) and the CPU fallback need the BVH; the GPU path does not.
    let (mut bvh, mut gpu_tris) = if gpu.is_some() && !p.fit_light { (None, occ) } else { (Some(Bvh::build(occ)), Vec::new()) };
    stats.t_bvh = t1.elapsed();
    if p.progress {
        match &bvh {
            Some(b) => eprintln!("BVH {:.2} s, {} triangles, largest leaf {}", stats.t_bvh.as_secs_f64(), stats.occluder_triangles, b.max_leaf()),
            None => eprintln!("Triangles {:.2} s, {}", stats.t_bvh.as_secs_f64(), stats.occluder_triangles),
        }
    }

    let t2 = Instant::now();
    let size = p.size as usize;
    let mut index = vec![u32::MAX; size * size];
    let mut points: Vec<([f32; 3], [f32; 3])> = Vec::new();
    let mut material: Vec<u32> = Vec::new();
    let mut mesh_of: Vec<u32> = Vec::new();
    let jobs: Vec<(usize, usize)> = order.iter().flat_map(|&mi| by_mesh[mi].iter().map(move |&i| (mi, i))).collect();
    let rastered: Vec<Vec<Texel>> = jobs
        .par_iter()
        .map(|&(mi, i)| {
            let mut out = Vec::new();
            rasterize(scene, mi, &mesh_uv[mi], i, rects[i], span(i), p.size, &mut out);
            out
        })
        .collect();
    // Merged in order: a later instance overwrites a texel an earlier one wrote.
    let total: usize = rastered.iter().map(Vec::len).sum();
    points.reserve(total);
    material.reserve(total);
    mesh_of.reserve(total);
    for (&(mi, i), texels) in jobs.iter().zip(rastered) {
        stats.receivers += 1;
        for (t, pos, n) in texels {
            let slot = &mut index[t as usize];
            if *slot == u32::MAX {
                *slot = points.len() as u32;
                points.push((pos, n));
            } else {
                let s = *slot as usize;
                points[s] = (pos, n);
                // As on the GPU: the first writer's material, one with a shared set only where no other writes.
                if !shared(mi) && mesh_of.get(s).is_some_and(|&m| shared(m as usize)) {
                    material[s] = scene.instances[i].material;
                    mesh_of[s] = mi as u32;
                }
            }
        }
        material.resize(points.len(), scene.instances[i].material);
        mesh_of.resize(points.len(), mi as u32);
    }
    stats.texels = points.len();
    stats.t_raster = t2.elapsed();
    prog(300);
    if p.progress {
        eprintln!("Raster {:.2} s, {} texels", stats.t_raster.as_secs_f64(), stats.texels);
    }

    let mut p = p.clone();
    if p.fit_light
        && let Some(reference) = &p.reference
    {
        let (dir, score) = fit_light_dir(bvh.as_ref().expect("BVH for the light fit"), &index, &points, reference);
        if p.progress {
            eprintln!("Light direction from the game atlas: {dir:?} (correlation {score:.3}), mood: {:?}", p.light_dir);
        }
        stats.fitted_light = Some((dir, score));
        p.light_dir = dir;
    }
    let p = &p;
    let t3 = Instant::now();
    #[cfg_attr(not(feature = "gpu"), allow(unused_mut))]
    let mut samples: Option<Vec<[f32; 3]>> = None;
    #[cfg(feature = "gpu")]
    if let (Some(g), None) = (gpu, &bvh) {
        let req = crate::gpu::GpuRequest {
            sun_dirs: crate::gpu::cone_dirs(p.light_dir, p.sun_cone_deg, p.gpu_sun_passes),
            sky_dirs: crate::gpu::sphere_dirs(p.gpu_sky_dirs),
            sun_res: p.gpu_sun_res,
            sky_res: p.gpu_sky_res,
            light_dir: p.light_dir,
            bias_depth: p.gpu_bias.0,
            bias_normal: p.gpu_bias.1,
            sky_range: p.sky_distance,
            sky_slab: p.sky_distance * p.gpu_slab,
            sky_cull: p.sky_cull != 0,
            sun_backfacing: p.sun_backfacing,
            sun_cosine: p.sun_cosine,
        };
        match g.visibility(&gpu_tris, &points, &req) {
            Ok(s) => {
                stats.gpu = true;
                samples = Some(s);
            }
            Err(e) => eprintln!("Lightmap bake: GPU failed ({e}), rays on the CPU"),
        }
    }
    let samples: Vec<[f32; 3]> = match samples {
        Some(s) => s,
        None => {
            let bvh: &Bvh = bvh.get_or_insert_with(|| Bvh::build(std::mem::take(&mut gpu_tris)));
            let sky_bvh = (!p.sky_skip_occluders.is_empty()).then(|| Bvh::build(occluders(scene, &sky_skip(p))));
            let sky_bvh = sky_bvh.as_ref().unwrap_or(bvh);
            let done = std::sync::atomic::AtomicUsize::new(0);
            let tenth = (points.len() / 10).max(1);
            let s = points
                .par_iter()
                .enumerate()
                .map(|(k, &(pos, n))| {
                    let r = shade(bvh, sky_bvh, pos, n, k as u32, p);
                    if p.progress && done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % tenth == tenth - 1 {
                        eprint!(".");
                    }
                    r
                })
                .collect();
            if p.progress {
                eprintln!();
            }
            s
        }
    };
    let lights = if p.lights.is_empty() || !p.uses_lights() {
        Vec::new()
    } else {
        let own;
        let bvh: &Bvh = if p.light_skip_occluders.is_empty() {
            bvh.get_or_insert_with(|| Bvh::build(std::mem::take(&mut gpu_tris)))
        } else {
            own = Bvh::build(occluders(scene, &light_skip(p)));
            &own
        };
        let lights = unique_lights(&p.lights);
        let grid = LightGrid::new(&lights);
        points.par_iter().map(|&(pos, n)| light_term(bvh, &grid, &lights, pos, n)).collect()
    };
    stats.t_trace = t3.elapsed();
    prog(900);
    let t4 = Instant::now();
    let samples = smooth(&index, samples, &points, p);
    stats.t_smooth = t4.elapsed();

    let features = Features { size: p.size, index, samples, material, mesh: mesh_of, points, grid: (mapping.cols, mapping.rows), lights };
    let per_material = material_encodings(scene, p);
    let t5 = Instant::now();
    let mut atlas = encode_with(&features, &p.encoding, &per_material);
    finish_shell(&mut atlas);
    stats.t_encode = t5.elapsed();
    let cache = make_cache(p);
    Ok(BakeOutput { atlas, cache, mesh_set, mesh_metrics, features, stats, table, mapping })
}

/// Tile count per corpus from its meshes' texture coordinates: the largest `n` of a set lying in
/// `[0, n] x [0, 1]` (lightmap UVs span `n` cells in U); 0 when no set fits (no lightmap).
pub(crate) fn estimate_tiles(scene: &RenderScene, extras: &RenderSceneExtras) -> Vec<u32> {
    const MAX_TILES: u32 = 8;
    let mut per_mesh: Vec<Option<u32>> = vec![None; scene.meshes.len()];
    let mut tiles = vec![0u32; extras.corpora.len()];
    for (i, inst) in scene.instances.iter().enumerate() {
        let Some(c) = extras.instance_corpus.get(i).copied().flatten() else { continue };
        let mi = inst.mesh as usize;
        let Some(mesh) = scene.meshes.get(mi) else { continue };
        let n = *per_mesh[mi].get_or_insert_with(|| {
            crate::prepare::uv_sets(scene, Some(extras), mi)
                .iter()
                .map(|set| {
                    crate::tile_count_from_uv(mesh.indices.iter().filter_map(|&k| set.get(k as usize).copied()))
                })
                .filter(|&n| n <= MAX_TILES)
                .max()
                .unwrap_or(0)
        });
        if let Some(t) = tiles.get_mut(c as usize) {
            *t = (*t).max(n);
        }
    }
    tiles
}

/// The whole bake on the GPU ([`crate::gpu_atlas`]); fills the stage times of `stats`.
#[cfg(feature = "gpu")]
#[allow(clippy::too_many_arguments)]
fn bake_atlas_gpu(
    g: &crate::gpu::GpuBaker,
    scene: &RenderScene,
    p: &BakeParams,
    by_mesh: &[Vec<usize>],
    order: &[usize],
    shared: &dyn Fn(usize) -> bool,
    mesh_uv: &[Vec<[f32; 2]>],
    rects: &[[f32; 4]],
    span: &(dyn Fn(usize) -> u32 + Sync),
    grid: (u32, u32),
    stats: &mut BakeStats,
) -> Result<(Texture, Features), String> {
    use crate::gpu_atlas::{AtlasJob, Receiver};
    let receivers: Vec<Receiver> = order
        .iter()
        .flat_map(|&mi| by_mesh[mi].iter().map(move |&i| Receiver { inst: i, rect: rects[i], tiles: span(i), shared: shared(mi) }))
        .collect();
    stats.receivers = receivers.len();
    // Sky casters first: the sky maps draw only that leading part of the occluder list.
    let mut occ = occluder_instances(scene, &p.skip_occluders);
    let sky_only = occluder_instances(scene, &sky_skip(p));
    let casts_sky: std::collections::HashSet<usize> = sky_only.iter().copied().collect();
    occ.sort_by_key(|i| !casts_sky.contains(i));
    let sky_occluders = sky_only.len();
    stats.occluder_triangles = occ.iter().map(|&i| scene.meshes[scene.instances[i].mesh as usize].indices.len() / 3).sum();
    let per_material = material_encodings(scene, p);
    let encodings: Vec<Encoding> = if per_material.iter().any(Option::is_some) {
        per_material.into_iter().map(|e| e.unwrap_or_else(|| p.encoding.clone())).collect()
    } else {
        Vec::new()
    };
    let req = crate::gpu::GpuRequest {
        sun_dirs: crate::gpu::cone_dirs(p.light_dir, p.sun_cone_deg, p.gpu_sun_passes),
        sky_dirs: crate::gpu::sphere_dirs(p.gpu_sky_dirs),
        sun_res: p.gpu_sun_res,
        sky_res: p.gpu_sky_res,
        light_dir: p.light_dir,
        bias_depth: p.gpu_bias.0,
        bias_normal: p.gpu_bias.1,
        sky_range: p.sky_distance,
        sky_slab: p.sky_distance * p.gpu_slab,
        sky_cull: p.sky_cull != 0,
        sun_backfacing: p.sun_backfacing,
        sun_cosine: p.sun_cosine,
    };
    let lights = if p.uses_lights() { unique_lights(&p.lights) } else { Vec::new() };
    let light_bvh = (!lights.is_empty()).then(|| Bvh::build(occluders(scene, &light_skip(p))));
    let lamps_of = |inst: usize| {
        let e = encodings.get(scene.instances[inst].material as usize).unwrap_or(&p.encoding);
        matches!(e, Encoding::Rgb { light, .. } if *light != [0.0; 3])
    };
    let sight = light_bvh.as_ref().filter(|_| p.lamp_shortcuts).and_then(|bvh| {
        // The ground outside the stadium is wide and has few texels.
        let shell = |i: usize| writes_lightmap(&scene.materials[scene.instances[i].material as usize].source_path, true);
        let (y, lo, hi) = flat_ground(scene, receivers.iter().map(|r| r.inst).filter(|&i| lamps_of(i) && !shell(i)))?;
        let (cell, coarse) = p.sight_cells.unwrap_or(if p.size > ATLAS_SIZE { (1.0, 16) } else { (2.0, 16) });
        let t = Instant::now();
        let grid = crate::sight::SightGrid::new(bvh, &lights, y + BIAS, lo, hi, cell, coarse);
        if std::env::var_os("LM_LIGHT_LOG").is_some() {
            eprintln!("Sight grid: {:?} cells of {} m, coarse {}, {} targets, {:.2} s", grid.dims, grid.cell, grid.coarse, grid.targets, t.elapsed().as_secs_f64());
        }
        Some(grid)
    });
    let job = AtlasJob {
        scene,
        mesh_uv,
        occluders: &occ,
        sky_occluders,
        receivers: &receivers,
        size: p.size,
        grid,
        req: &req,
        filters: (p.sun_filter, p.sky_filter),
        encodings: &encodings,
        default: &p.encoding,
        want_features: p.want_features,
        profile: p.profile,
        budget: p.gpu_budget,
        lights: &lights,
        light_bvh: light_bvh.as_ref(),
        sight: sight.as_ref(),
        lamp_shortcuts: p.lamp_shortcuts,
    };
    let r = g.bake_atlas(&job)?;
    stats.gpu = true;
    stats.gpu_atlas = true;
    stats.texels = r.texels;
    stats.strips = r.strips;
    stats.light_tiles = r.light_tiles;
    let t = |names: &[&str]| r.stages.iter().filter(|(n, _)| names.contains(n)).map(|s| s.1).sum::<Duration>();
    stats.t_bvh = t(&["Data", "Upload"]);
    stats.t_raster = t(&["Raster", "Bounds"]);
    stats.t_trace = t(&["Prepare", "Shadows", "Lights"]);
    stats.t_smooth = t(&["Smooth+Encode"]);
    stats.t_encode = t(&["Readback"]);
    stats.stages = r.stages;
    let features = match r.features {
        Some(f) => Features { size: p.size, index: f.index, samples: f.samples, material: f.material, mesh: f.mesh, points: f.points, grid, lights: f.lights },
        None => Features {
            size: p.size,
            index: Vec::new(),
            samples: Vec::new(),
            material: Vec::new(),
            mesh: Vec::new(),
            points: Vec::new(),
            grid,
            lights: Vec::new(),
        },
    };
    let atlas = Texture { width: p.size, height: p.size, format: Format::Rgba8, mips: vec![r.pixels, r.mip] };
    Ok((atlas, features))
}

/// Height with the largest area of level ground among the instances, and that ground's extent in x and z.
#[cfg(feature = "gpu")]
fn flat_ground(scene: &RenderScene, insts: impl Iterator<Item = usize>) -> Option<(f32, [f32; 2], [f32; 2])> {
    // Area in square millimetres per height in millimetres: whole numbers, the order of the instances does not matter.
    let mut levels: std::collections::BTreeMap<i32, (u64, [f32; 2], [f32; 2])> = Default::default();
    for i in insts {
        let inst = &scene.instances[i];
        let (mesh, m) = (&scene.meshes[inst.mesh as usize], &inst.transform);
        for t in mesh.indices.as_chunks::<3>().0 {
            let [a, b, c] = t.map(|v| {
                let p = mesh.vertices[v as usize].position;
                [0, 1, 2].map(|k| m[0][k] * p[0] + m[1][k] * p[1] + m[2][k] * p[2] + m[3][k])
            });
            if a[1].max(b[1]).max(c[1]) - a[1].min(b[1]).min(c[1]) > 1e-3 {
                continue;
            }
            let area = ((b[0] - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (b[2] - a[2])).abs() * 0.5;
            let l = levels.entry((a[1] * 1000.0).round() as i32).or_insert((0, [f32::MAX; 2], [f32::MIN; 2]));
            l.0 += (f64::from(area) * 1e6) as u64;
            for p in [a, b, c] {
                l.1 = [l.1[0].min(p[0]), l.1[1].min(p[2])];
                l.2 = [l.2[0].max(p[0]), l.2[1].max(p[2])];
            }
        }
    }
    let (y, (_, lo, hi)) = levels.into_iter().max_by_key(|(_, l)| l.0)?;
    Some((y as f32 / 1000.0, lo, hi))
}

#[cfg(feature = "gpu")]
fn gpu_baker(p: &BakeParams) -> Option<&'static crate::gpu::GpuBaker> {
    if p.gpu { crate::gpu::GpuBaker::shared() } else { None }
}

#[cfg(not(feature = "gpu"))]
fn gpu_baker(_: &BakeParams) -> Option<()> {
    None
}

/// Instances that cast shadows: opaque world geometry, each mesh at each place once.
pub(crate) fn occluder_instances(scene: &RenderScene, skip: &[String]) -> Vec<usize> {
    let skip_mat: Vec<bool> = scene
        .materials
        .iter()
        .map(|m| {
            let name = m.source_path.to_ascii_lowercase();
            m.water || skip.iter().any(|s| name.contains(s.as_str()))
        })
        .collect();
    let mut order: Vec<usize> = Vec::new();
    // FV may list the same mesh at the same place more than once (passes); one copy suffices.
    let mut seen = std::collections::HashSet::new();
    for (idx, inst) in scene.instances.iter().enumerate() {
        let key = (inst.mesh, inst.transform.as_flattened().iter().map(|v| v.to_bits()).collect::<Vec<_>>());
        if !seen.insert(key) {
            continue;
        }
        if inst.layer != RenderLayer::World
            || !inst.visible
            || inst.lod_level != 0
            || skip_mat.get(inst.material as usize).copied().unwrap_or(false)
        {
            continue;
        }
        if scene.meshes.get(inst.mesh as usize).is_some() {
            order.push(idx);
        }
    }
    order
}

/// Opaque world geometry in world space.
/// Encoding per scene material where it differs from [`BakeParams::encoding`].
fn material_encodings(scene: &RenderScene, p: &BakeParams) -> Vec<Option<Encoding>> {
    if let Some(mood) = &p.material_table {
        return scene.materials.iter().map(|m| crate::material_encoding::encoding(mood, &m.source_path)).collect();
    }
    match &p.encoding {
        Encoding::AmbDirOcc { r, g } if !p.open_sky_receivers.is_empty() => scene
            .materials
            .iter()
            .map(|m| {
                let name = m.source_path.to_ascii_lowercase();
                p.open_sky_receivers
                    .iter()
                    .any(|s| name.contains(s.as_str()))
                    .then(|| Encoding::AmbDirOcc { r: [r[0] + r[1], 0.0, 1.0], g: *g })
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn light_skip(p: &BakeParams) -> Vec<String> {
    p.skip_occluders.iter().chain(&p.light_skip_occluders).cloned().collect()
}

fn sky_skip(p: &BakeParams) -> Vec<String> {
    p.skip_occluders.iter().chain(&p.sky_skip_occluders).cloned().collect()
}

fn occluders(scene: &RenderScene, skip: &[String]) -> Vec<Tri> {
    let order = occluder_instances(scene, skip);
    let parts: Vec<Vec<Tri>> = order
        .par_iter()
        .map(|&idx| {
            let inst = &scene.instances[idx];
            let mesh = &scene.meshes[inst.mesh as usize];
            let m = &inst.transform;
            let world: Vec<[f32; 3]> = mesh.vertices.iter().map(|v| xform(m, v.position)).collect();
            // A mirroring transform flips the winding; keep front faces front.
            let col = |k: usize| [m[k][0], m[k][1], m[k][2]];
            let mirrored = dot(col(0), cross(col(1), col(2))) < 0.0;
            let mut tris = Vec::new();
            for t in mesh.indices.as_chunks::<3>().0 {
                let (a, mut b, mut c) = (t[0] as usize, t[1] as usize, t[2] as usize);
                if a.max(b).max(c) >= world.len() {
                    continue;
                }
                if mirrored {
                    std::mem::swap(&mut b, &mut c);
                }
                let tri = Tri::new(world[a], world[b], world[c]);
                let sane = [world[a], world[b], world[c]].iter().flatten().all(|v| v.is_finite() && v.abs() < 1e5);
                if sane && dot(cross(tri.e1, tri.e2), cross(tri.e1, tri.e2)) > 1e-12 {
                    tris.push(tri);
                }
            }
            tris
        })
        .collect();
    parts.concat()
}

/// Column-major `m` times point.
#[inline]
fn xform(m: &[[f32; 4]; 4], p: [f32; 3]) -> [f32; 3] {
    let mut o = [0.0; 3];
    for (r, v) in o.iter_mut().enumerate() {
        *v = m[0][r] * p[0] + m[1][r] * p[1] + m[2][r] * p[2] + m[3][r];
    }
    o
}

/// Cofactor matrix of the upper 3x3 (normal transform up to scale), as rows.
pub(crate) fn normal_matrix(m: &[[f32; 4]; 4]) -> [[f32; 3]; 3] {
    let c = |i: usize| [m[i][0], m[i][1], m[i][2]];
    let (a, b, cc) = (c(0), c(1), c(2));
    let r = [cross(b, cc), cross(cc, a), cross(a, b)];
    let det = dot(a, r[0]);
    let s = if det < 0.0 { -1.0 } else { 1.0 };
    // n_world = sum_i n_local[i] * r[i]
    [scale(r[0], s), scale(r[1], s), scale(r[2], s)]
}

/// Picks the texture coordinate set that is a lightmap parametrisation: inside the corpus'
/// `[0, tiles] x [0, 1]`, covering a real area and with the least overlap (lightmap UVs are
/// unique per surface; tiling and mirrored sets overlap).
pub fn choose_uv_set(sets: &[Vec<[f32; 2]>], indices: &[u32], n_vertices: usize, tiles: u32) -> Option<usize> {
    pick(&uv_set_metrics(sets, indices, n_vertices, tiles))
}

/// The set the game's atlases use for this material ([`crate::uv_set_table`]), if the mesh has it inside
/// `[0, tiles] x [0, 1]`. Unlike [`choose_uv_set`] it keeps small parts (signs, rims) that cover under 2 % of a tile.
pub fn table_uv_set(material: &str, sets: &[Vec<[f32; 2]>], indices: &[u32], n_vertices: usize, tiles: u32) -> Option<usize> {
    let k = crate::uv_set_table::material_uv_set(material)?;
    let set = sets.get(k)?;
    (set.len() == n_vertices && crate::prepare::in_lightmap_range(set, indices, tiles)).then_some(k)
}

/// Lightmap UV set of a mesh in our own atlas: the material table first, then [`choose_uv_set`]. Bake and
/// [`crate::prepare::prepare`] must agree on it.
pub fn baked_uv_set(material: &str, sets: &[Vec<[f32; 2]>], indices: &[u32], n_vertices: usize, tiles: u32) -> Option<usize> {
    table_uv_set(material, sets, indices, n_vertices, tiles).or_else(|| choose_uv_set(sets, indices, n_vertices, tiles))
}

/// Overlap ([`uv_set_metrics`]) above which a set maps several surfaces to the same texels.
const SHARED: f32 = 1.5;

fn pick(m: &[Option<(f32, f32)>]) -> Option<usize> {
    let mut best: Option<(usize, f32, f32)> = None;
    for (k, v) in m.iter().enumerate() {
        let Some((overlap, union)) = *v else { continue };
        let better = match best {
            None => true,
            Some((_, o, u)) => overlap < o * 0.8 || (overlap < o * 1.25 && union > u),
        };
        if better {
            best = Some((k, overlap, union));
        }
    }
    best.map(|b| b.0)
}

/// Per set `(overlap, covered share)`: summed triangle UV area over covered area, and the share of
/// `[0, tiles] x [0, 1]` covered; `None` for sets outside the range or covering almost nothing.
pub fn uv_set_metrics(sets: &[Vec<[f32; 2]>], indices: &[u32], n_vertices: usize, tiles: u32) -> Vec<Option<(f32, f32)>> {
    const RES: usize = 64;
    let w = RES * tiles as usize;
    sets.iter()
        .map(|set| {
            if set.len() != n_vertices || !crate::prepare::in_lightmap_range(set, indices, tiles) {
                return None;
            }
            let mut grid = vec![0u8; w * RES];
            let mut area = 0.0f32;
            for t in indices.as_chunks::<3>().0 {
                let p = [set[t[0] as usize], set[t[1] as usize], set[t[2] as usize]];
                let px = p.map(|q| [q[0] * RES as f32, q[1] * RES as f32]);
                let a = ((px[1][0] - px[0][0]) * (px[2][1] - px[0][1]) - (px[2][0] - px[0][0]) * (px[1][1] - px[0][1])) * 0.5;
                area += a.abs();
                raster_tri(px, w, RES, |x, y, _| {
                    let c = &mut grid[y * w + x];
                    *c = c.saturating_add(1);
                });
            }
            let union = grid.iter().filter(|&&c| c > 0).count();
            if union < (w * RES) / 50 {
                return None;
            }
            Some((area / union as f32, union as f32 / (w * RES) as f32))
        })
        .collect()
}

/// Calls `f(x, y, bary)` for every pixel centre inside the triangle (pixel coordinates).
#[doc(hidden)]
pub fn raster_tri(p: [[f32; 2]; 3], w: usize, h: usize, mut f: impl FnMut(usize, usize, [f32; 3])) {
    let area = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
    if area.abs() < 1e-9 {
        return;
    }
    let minx = p.iter().map(|q| q[0]).fold(f32::INFINITY, f32::min).floor().max(0.0) as usize;
    let maxx = (p.iter().map(|q| q[0]).fold(f32::NEG_INFINITY, f32::max).ceil() as isize).min(w as isize) as usize;
    let miny = p.iter().map(|q| q[1]).fold(f32::INFINITY, f32::min).floor().max(0.0) as usize;
    let maxy = (p.iter().map(|q| q[1]).fold(f32::NEG_INFINITY, f32::max).ceil() as isize).min(h as isize) as usize;
    let inv = 1.0 / area;
    for y in miny..maxy {
        let cy = y as f32 + 0.5;
        for x in minx..maxx {
            let cx = x as f32 + 0.5;
            let w0 = ((p[1][0] - cx) * (p[2][1] - cy) - (p[2][0] - cx) * (p[1][1] - cy)) * inv;
            let w1 = ((p[2][0] - cx) * (p[0][1] - cy) - (p[0][0] - cx) * (p[2][1] - cy)) * inv;
            let w2 = 1.0 - w0 - w1;
            const E: f32 = -1e-4;
            if w0 >= E && w1 >= E && w2 >= E {
                f(x, y, [w0, w1, w2]);
            }
        }
    }
}

/// Texels of a corpus' block with its 1 px border.
struct Block {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

impl Block {
    fn of(rect: [f32; 4], tiles: u32, size: u32) -> Block {
        let s = size as f32;
        let r = |v: f32| ((v * s).round() as usize).min(size as usize);
        let (x, y) = (r(rect[2] - 1.0 / s), r(rect[3] - 1.0 / s));
        Block { x, y, w: r(rect[2] + rect[0] * tiles as f32 + 1.0 / s) - x, h: r(rect[3] + rect[1] + 1.0 / s) - y }
    }
}

/// Atlas pixel coordinates of a triangle's lightmap UVs.
fn tri_px(uv: &[[f32; 2]], t: &[u32; 3], rect: [f32; 4], size: f32) -> Option<[[f32; 2]; 3]> {
    let v = [uv.get(t[0] as usize)?, uv.get(t[1] as usize)?, uv.get(t[2] as usize)?];
    Some(v.map(|q| [(q[0] * rect[0] + rect[2]) * size, (q[1] * rect[1] + rect[3]) * size]))
}

/// What an own bake leaves of the outside block, without its light: a 2k atlas, white where the shell's grass (UVs and
/// rect of each instance) or its margin is, black elsewhere in the block.
pub(crate) fn shell_islands(scene: &RenderScene, grass: &[(usize, &[[f32; 2]], [f32; 4])]) -> Texture {
    let size = ATLAS_SIZE;
    let mut t = Texture { width: size, height: size, format: crate::Format::Rgba8, mips: vec![vec![255; (size * size * 4) as usize]] };
    let Some(first) = grass.first() else { return t };
    let block = Block::of(first.2, 1, size);
    let mut lit = vec![false; block.w * block.h];
    for (mi, uv, rect) in grass {
        for tri in scene.meshes[*mi].indices.as_chunks::<3>().0 {
            let Some(px) = tri_px(uv, tri, *rect, size as f32) else { continue };
            let px = px.map(|q| [q[0] - block.x as f32, q[1] - block.y as f32]);
            raster_tri(px, block.w, block.h, |x, y, _| lit[y * block.w + x] = true);
        }
    }
    blacken_beyond(&mut t, &block, &lit, SHELL_GROW);
    t
}

/// Black for every texel of the block further than `grow` (city-block distance) from a `lit` one; the block's part
/// of mip 1 follows (blocks start at multiples of 4 px).
fn blacken_beyond(atlas: &mut Texture, b: &Block, lit: &[bool], grow: u32) {
    let mut d: Vec<u32> = lit.iter().map(|&l| if l { 0 } else { u32::MAX / 2 }).collect();
    for y in 0..b.h {
        for x in 0..b.w {
            let i = y * b.w + x;
            if x > 0 {
                d[i] = d[i].min(d[i - 1] + 1);
            }
            if y > 0 {
                d[i] = d[i].min(d[i - b.w] + 1);
            }
        }
    }
    for y in (0..b.h).rev() {
        for x in (0..b.w).rev() {
            let i = y * b.w + x;
            if x + 1 < b.w {
                d[i] = d[i].min(d[i + 1] + 1);
            }
            if y + 1 < b.h {
                d[i] = d[i].min(d[i + b.w] + 1);
            }
        }
    }
    let w = atlas.width as usize;
    let (m0, rest) = atlas.mips.split_at_mut(1);
    for (i, _) in d.iter().enumerate().filter(|(_, d)| **d > grow) {
        let o = ((b.y + i / b.w) * w + b.x + i % b.w) * 4;
        m0[0][o..o + 3].fill(0);
    }
    let Some(m1) = rest.first_mut() else { return };
    for y in b.y / 2..(b.y + b.h) / 2 {
        for x in b.x / 2..(b.x + b.w) / 2 {
            for c in 0..3 {
                let at = |k: usize| u32::from(m0[0][((2 * y + k / 2) * w + 2 * x + k % 2) * 4 + c]);
                m1[(y * (w / 2) + x) * 4 + c] = (((0..4).map(at).sum::<u32>() + 2) / 4) as u8;
            }
        }
    }
}

/// Atlas texel index, world position, normal.
type Texel = (u32, [f32; 3], [f32; 3]);

#[allow(clippy::too_many_arguments)]
fn rasterize(
    scene: &RenderScene,
    mi: usize,
    uv: &[[f32; 2]],
    inst: usize,
    rect: [f32; 4],
    tiles: u32,
    size: u32,
    out: &mut Vec<Texel>,
) {
    let mesh = &scene.meshes[mi];
    let m = &scene.instances[inst].transform;
    let nm = normal_matrix(m);
    let s = size as f32;
    // Cell including its 1 px border.
    let x0 = (rect[2] * s - 1.0).max(0.0) as usize;
    let y0 = (rect[3] * s - 1.0).max(0.0) as usize;
    let x1 = (((rect[2] + rect[0] * tiles as f32) * s + 1.0).ceil() as usize).min(size as usize);
    let y1 = (((rect[3] + rect[1]) * s + 1.0).ceil() as usize).min(size as usize);
    let (cw, ch) = (x1 - x0, y1 - y0);
    for t in mesh.indices.as_chunks::<3>().0 {
        let v = [t[0] as usize, t[1] as usize, t[2] as usize];
        if v.iter().any(|&i| i >= mesh.vertices.len() || i >= uv.len()) {
            continue;
        }
        let px = v.map(|i| {
            [(uv[i][0] * rect[0] + rect[2]) * s - x0 as f32, (uv[i][1] * rect[1] + rect[3]) * s - y0 as f32]
        });
        let pos = v.map(|i| xform(m, mesh.vertices[i].position));
        let nrm = v.map(|i| {
            let n = mesh.vertices[i].normal;
            add(add(scale(nm[0], n[0]), scale(nm[1], n[1])), scale(nm[2], n[2]))
        });
        let face = normalize(cross(sub(pos[1], pos[0]), sub(pos[2], pos[0])));
        raster_tri(px, cw, ch, |x, y, b| {
            let p = add(add(scale(pos[0], b[0]), scale(pos[1], b[1])), scale(pos[2], b[2]));
            let mut n = normalize(add(add(scale(nrm[0], b[0]), scale(nrm[1], b[1])), scale(nrm[2], b[2])));
            if !n.iter().all(|v| v.is_finite()) || dot(n, n) < 0.5 {
                n = face;
            }
            if !n.iter().chain(&p).all(|v| v.is_finite()) {
                return;
            }
            out.push((((y0 + y) * size as usize + x0 + x) as u32, p, n));
        });
    }
}

/// Direction whose hard-shadow visibility correlates best with the reference's G channel (sun
/// visibility in Day/Sunrise atlases): coarse grid over the upper hemisphere, then refined.
fn fit_light_dir(bvh: &Bvh, index: &[u32], points: &[([f32; 3], [f32; 3])], reference: &[u8]) -> ([f32; 3], f32) {
    const N: usize = 30_000;
    let mut texel = vec![0u32; points.len()];
    for (t, &s) in index.iter().enumerate() {
        if s != u32::MAX {
            texel[s as usize] = t as u32;
        }
    }
    // Upward-facing texels only: there G is shadow, not the facing of the surface.
    let up: Vec<usize> = (0..points.len()).filter(|&k| points[k].1[1] > 0.9).collect();
    let step = (up.len() / N).max(1);
    let probe: Vec<(usize, f32)> = up
        .iter()
        .step_by(step)
        .map(|&k| (k, reference[texel[k] as usize * 4 + 1] as f32 / 255.0))
        .filter(|&(_, g)| g > 0.0)
        .collect();
    let score = |d: [f32; 3]| -> f32 {
        let vis: Vec<f32> = probe
            .par_iter()
            .map(|&(k, _)| {
                let (pos, n) = points[k];
                if dot(n, d) <= 0.0 || bvh.occluded(add(pos, scale(n, BIAS)), d, SUN_DISTANCE) { 0.0 } else { 1.0 }
            })
            .collect();
        let m = probe.len() as f32;
        let (mx, my) = (vis.iter().sum::<f32>() / m, probe.iter().map(|p| p.1).sum::<f32>() / m);
        let (mut sxy, mut sxx, mut syy) = (0.0, 0.0, 0.0);
        for (v, &(_, g)) in vis.iter().zip(&probe) {
            sxy += (v - mx) * (g - my);
            sxx += (v - mx) * (v - mx);
            syy += (g - my) * (g - my);
        }
        sxy / (sxx * syy).sqrt().max(1e-9)
    };
    let dir = |az: f32, el: f32| {
        let (a, e) = (az.to_radians(), el.to_radians());
        [e.cos() * a.cos(), e.sin(), e.cos() * a.sin()]
    };
    let mut best = (f32::MIN, 0.0, 45.0);
    for el in (5..=85).step_by(5) {
        for az in (0..360).step_by(6) {
            let sc = score(dir(az as f32, el as f32));
            if sc > best.0 {
                best = (sc, az as f32, el as f32);
            }
        }
    }
    let (c_az, c_el) = (best.1, best.2);
    for de in -5..=5 {
        for da in -6..=6 {
            let (az, el) = (c_az + da as f32, (c_el + de as f32).clamp(1.0, 89.0));
            let sc = score(dir(az, el));
            if sc > best.0 {
                best = (sc, az, el);
            }
        }
    }
    (dir(best.1, best.2), best.0)
}

#[inline]
fn hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

#[inline]
fn rnd(seed: &mut u32) -> f32 {
    *seed = hash(seed.wrapping_add(0x9e37_79b9));
    (*seed >> 8) as f32 * (1.0 / 16_777_216.0)
}

pub(crate) fn onb(n: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let a = if n[0].abs() > 0.9 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] };
    let t = normalize(cross(a, n));
    (t, cross(n, t))
}

const BIAS: f32 = 0.03;
const SUN_DISTANCE: f32 = 3000.0;

/// `[sun visibility, N·L, sky visibility]` for one texel.
fn shade(bvh: &Bvh, sky_bvh: &Bvh, pos: [f32; 3], n: [f32; 3], k: u32, p: &BakeParams) -> [f32; 3] {
    let mut seed = hash(k ^ 0xa511_e9b3);
    let o = add(pos, scale(n, BIAS));
    let l = p.light_dir;
    let ndl = dot(n, l);
    let mut sun = 0.0;
    if (p.sun_cull != 0 || ndl > -0.05) && p.sun_rays > 0 {
        let (t, b) = onb(l);
        let h = 1.0 - p.sun_cone_deg.to_radians().cos();
        let mut free = 0.0;
        for _ in 0..p.sun_rays {
            let (a, z) = (rnd(&mut seed) * std::f32::consts::TAU, 1.0 - h * rnd(&mut seed));
            let d = (1.0 - z * z).max(0.0).sqrt();
            let dir = normalize(add(scale(l, z), add(scale(t, a.cos() * d), scale(b, a.sin() * d))));
            // Like the GPU maps: a direction below the horizon counts only with `sun_backfacing`.
            if !p.sun_backfacing && dot(dir, n) <= 0.0 {
                continue;
            }
            if !bvh.occluded_culled(o, dir, SUN_DISTANCE, p.sun_cull) {
                free += if p.sun_cosine { dot(dir, n).max(0.0) } else { 1.0 };
            }
        }
        sun = free / p.sun_rays as f32;
    }
    let ndl = if p.sun_cosine { 1.0 } else { ndl };
    let side = (p.sky_rays as f32).sqrt().ceil().max(1.0) as u32;
    let (t, b) = onb(n);
    let (ju, jv) = (rnd(&mut seed), rnd(&mut seed));
    let mut free = 0;
    for i in 0..side * side {
        let u = ((i % side) as f32 + ju) / side as f32;
        let v = ((i / side) as f32 + jv) / side as f32;
        let (u, v) = (u.fract(), v.fract());
        let (phi, r) = (u * std::f32::consts::TAU, v.sqrt());
        let z = (1.0 - v).max(0.0).sqrt();
        let dir = add(add(scale(t, r * phi.cos()), scale(b, r * phi.sin())), scale(n, z));
        let range = if p.sky_distance > 0.0 { p.sky_distance } else { SUN_DISTANCE };
        let hidden = if p.sky_cull != 0 { sky_bvh.occluded_culled(o, dir, range, p.sky_cull) } else { sky_bvh.occluded(o, dir, range) };
        if !hidden {
            free += 1;
        }
    }
    [sun, ndl, free as f32 / (side * side) as f32]
}

/// Lights whose sphere of influence touches a cell of a coarse world grid (cell lists), so a texel tests only the
/// lights near it.
pub(crate) struct LightGrid {
    pub(crate) lo: [f32; 3],
    pub(crate) cell: f32,
    pub(crate) dims: [usize; 3],
    pub(crate) start: Vec<u32>,
    pub(crate) items: Vec<u32>,
}

impl LightGrid {
    pub(crate) fn new(lights: &[BakeLight]) -> LightGrid {
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        for l in lights {
            for k in 0..3 {
                lo[k] = lo[k].min(l.pos[k] - l.reach());
                hi[k] = hi[k].max(l.pos[k] + l.reach());
            }
        }
        if lights.is_empty() {
            return LightGrid { lo: [0.0; 3], cell: 1.0, dims: [1; 3], start: vec![0, 0], items: Vec::new() };
        }
        let cell = ((0..3).map(|k| hi[k] - lo[k]).fold(0.0f32, f32::max) / 48.0).max(8.0);
        let dims = [0, 1, 2].map(|k| (((hi[k] - lo[k]) / cell).ceil() as usize).clamp(1, 64));
        let n = dims[0] * dims[1] * dims[2];
        let mut lists: Vec<Vec<u32>> = vec![Vec::new(); n];
        for (i, l) in lights.iter().enumerate() {
            let a = [0, 1, 2].map(|k| (((l.pos[k] - l.reach() - lo[k]) / cell).floor().max(0.0) as usize).min(dims[k] - 1));
            let b = [0, 1, 2].map(|k| (((l.pos[k] + l.reach() - lo[k]) / cell).floor().max(0.0) as usize).min(dims[k] - 1));
            for z in a[2]..=b[2] {
                for y in a[1]..=b[1] {
                    for x in a[0]..=b[0] {
                        lists[(z * dims[1] + y) * dims[0] + x].push(i as u32);
                    }
                }
            }
        }
        let mut start = Vec::with_capacity(n + 1);
        let mut items = Vec::new();
        for l in &lists {
            start.push(items.len() as u32);
            items.extend_from_slice(l);
        }
        start.push(items.len() as u32);
        LightGrid { lo, cell, dims, start, items }
    }

    pub(crate) fn near(&self, p: [f32; 3]) -> &[u32] {
        let mut c = [0usize; 3];
        for k in 0..3 {
            let v = ((p[k] - self.lo[k]) / self.cell).floor();
            if v < 0.0 || v >= self.dims[k] as f32 {
                return &[];
            }
            c[k] = v as usize;
        }
        let i = (c[2] * self.dims[1] + c[1]) * self.dims[0] + c[0];
        &self.items[self.start[i] as usize..self.start[i + 1] as usize]
    }
}

/// Sum of the block lights at a texel; each light is the mean over its source positions
/// ([`BakeLight::positions`]) with one shadow ray per position. When the grid's corners and centre agree, the whole
/// source counts as (un)occluded without further rays.
pub(crate) fn light_term(bvh: &Bvh, grid: &LightGrid, lights: &[BakeLight], pos: [f32; 3], n: [f32; 3]) -> [f32; 3] {
    let o = add(pos, scale(n, BIAS));
    let free = |lp: [f32; 3]| {
        let d = dot(sub(lp, o), sub(lp, o)).sqrt();
        d > 1e-4 && !bvh.occluded(o, scale(sub(lp, o), 1.0 / d), (d - 0.05).max(0.0))
    };
    let mut acc = [0.0f32; 3];
    for &i in grid.near(pos) {
        let l = &lights[i as usize];
        let ps = l.positions();
        if ps.len() == 1 {
            let (c, d) = l.unshadowed(pos, n);
            if d > 0.0 && free(l.pos) {
                acc = add(acc, c);
            }
            continue;
        }
        // Same as the GPU pass (`cs_lights`): shadow rays to a 3x3 subset of the grid (every m-th position), the
        // other positions mix their four neighbours in it bilinearly; corners and centre first, and when they agree
        // the whole source counts as (un)occluded.
        let g = SPOT_GRID;
        let m = (g - 1) / 2;
        let mut wq = [[0.0f32; 3]; 9];
        let mut tot = [0.0f32; 3];
        for (s, &lp) in ps.iter().enumerate() {
            let (c, d) = BakeLight { pos: lp, ..*l }.unshadowed(pos, n);
            if d <= 0.0 {
                continue;
            }
            let (fx, fy) = ((s % g) as f32 / m as f32, (s / g) as f32 / m as f32);
            let (cx, cy) = ((fx as usize).min(1), (fy as usize).min(1));
            let (ux, uy) = (fx - cx as f32, fy - cy as f32);
            let k = cy * 3 + cx;
            for (q, f) in [(k, (1.0 - ux) * (1.0 - uy)), (k + 1, ux * (1.0 - uy)), (k + 3, (1.0 - ux) * uy), (k + 4, ux * uy)] {
                wq[q] = add(wq[q], scale(c, f));
            }
            tot = add(tot, c);
        }
        if tot == [0.0; 3] {
            continue;
        }
        let probe = |q: usize| free(ps[(q / 3) * m * g + (q % 3) * m]);
        let first = [0, 2, 6, 8, 4].map(probe);
        let free_first = first.iter().filter(|&&f| f).count();
        let lit = if free_first == 0 || free_first == 5 {
            scale(tot, free_first as f32 / 5.0)
        } else {
            let mut lit = [0.0f32; 3];
            for (q, f) in [0, 2, 6, 8, 4].into_iter().zip(first).chain([1, 3, 5, 7].map(|q| (q, probe(q)))) {
                if f {
                    lit = add(lit, wq[q]);
                }
            }
            lit
        };
        acc = add(acc, scale(lit, 1.0 / ps.len() as f32));
    }
    acc
}

/// Averages sun and sky visibility over neighbouring texels of the same surface (similar normal,
/// close in space), so a few rays per texel give a smooth result without bleeding across edges.
fn smooth(index: &[u32], samples: Vec<[f32; 3]>, points: &[([f32; 3], [f32; 3])], p: &BakeParams) -> Vec<[f32; 3]> {
    let size = p.size as usize;
    let r = p.sun_filter.max(p.sky_filter) as i32;
    if r == 0 {
        return samples;
    }
    let mut texel = vec![0u32; samples.len()];
    for (t, &s) in index.iter().enumerate() {
        if s != u32::MAX {
            texel[s as usize] = t as u32;
        }
    }
    (0..samples.len())
        .into_par_iter()
        .map(|k| {
            let (x, y) = ((texel[k] as usize % size) as i32, (texel[k] as usize / size) as i32);
            let (pk, nk) = points[k];
            let (mut sun, mut ns, mut sky, mut na) = (0.0, 0.0, 0.0, 0.0);
            for dy in -r..=r {
                for dx in -r..=r {
                    let (xx, yy) = (x + dx, y + dy);
                    if xx < 0 || yy < 0 || xx >= size as i32 || yy >= size as i32 {
                        continue;
                    }
                    let j = index[yy as usize * size + xx as usize];
                    if j == u32::MAX {
                        continue;
                    }
                    let (pj, nj) = points[j as usize];
                    let d = sub(pj, pk);
                    if dot(nj, nk) < 0.9 || dot(d, d) > 4.0 {
                        continue;
                    }
                    let sj = samples[j as usize];
                    if dx.unsigned_abs() <= p.sun_filter && dy.unsigned_abs() <= p.sun_filter {
                        sun += sj[0];
                        ns += 1.0;
                    }
                    if dx.unsigned_abs() <= p.sky_filter && dy.unsigned_abs() <= p.sky_filter {
                        sky += sj[2];
                        na += 1.0;
                    }
                }
            }
            let s = samples[k];
            [if ns > 0.0 { sun / ns } else { s[0] }, s[1], if na > 0.0 { sky / na } else { s[2] }]
        })
        .collect()
}

fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// Encodes the features; texels without geometry take their neighbours' value (bilinear
/// filtering and the 1 px cell border read them), the rest stays black like TM's gutters.
pub fn encode(f: &Features, e: &Encoding) -> Texture {
    encode_with(f, e, &[])
}

/// [`encode`] with the encoding of `per_material[material]` where it is set.
pub fn encode_with(f: &Features, e: &Encoding, per_material: &[Option<Encoding>]) -> Texture {
    let size = f.size as usize;
    let mut px = vec![0u8; size * size * 4];
    let mut have = vec![false; size * size];
    for (t, &s) in f.index.iter().enumerate() {
        if s == u32::MAX {
            continue;
        }
        let [sun, ndl, sky] = f.samples[s as usize];
        let e = f
            .material
            .get(s as usize)
            .and_then(|&m| per_material.get(m as usize))
            .and_then(Option::as_ref)
            .unwrap_or(e);
        let rgb = match e {
            Encoding::AmbDirOcc { r, g } => [r[0] + r[1] * sky.max(0.0).powf(r[2]), g[0] + g[1] * sun.max(0.0).powf(g[2]), 0.0],
            Encoding::Rgb { bias, sun: ks, sky: ka, light } => {
                let d = sun * ndl.max(0.0);
                let lamps = f.lights.get(s as usize).copied().unwrap_or([0.0; 3]);
                [0, 1, 2].map(|c| bias[c] + ks[c] * d + ka[c] * sky + light[c] * lamps[c])
            }
        };
        let o = t * 4;
        px[o..o + 4].copy_from_slice(&[to_u8(rgb[0]), to_u8(rgb[1]), to_u8(rgb[2]), 255]);
        have[t] = true;
    }
    dilate(&mut px, &mut have, size, &cell_ids(f.size, f.grid), 64);
    // Cells nothing was baked into (meshes without a usable lightmap UV set) read as open sky
    // rather than black, which would look like deep shadow.
    let open = match e {
        Encoding::AmbDirOcc { r, g } => [r[0] + r[1], g[0] + g[1], 0.0],
        Encoding::Rgb { bias, sun, sky, .. } => [0, 1, 2].map(|c| bias[c] + 0.5 * sun[c] + sky[c]),
    };
    let open = [to_u8(open[0]), to_u8(open[1]), to_u8(open[2]), 255];
    for (t, h) in have.iter().enumerate() {
        if !h {
            px[t * 4..t * 4 + 4].copy_from_slice(&open);
        }
    }
    let mip1 = downsample(&px, size);
    Texture { width: f.size, height: f.size, format: Format::Rgba8, mips: vec![px, mip1] }
}

/// Grows the baked texels into the empty rest of their atlas cell (TM's atlases fill each cell),
/// never across cell borders; `cell` = cell id per texel.
fn dilate(px: &mut [u8], have: &mut [bool], size: usize, cell: &[u32], passes: usize) {
    let mut frontier: Vec<usize> = Vec::new();
    for _ in 0..passes {
        frontier.clear();
        for y in 0..size {
            for x in 0..size {
                let i = y * size + x;
                if have[i] {
                    continue;
                }
                let near = [(-1i32, 0i32), (1, 0), (0, -1), (0, 1)].iter().any(|&(dx, dy)| {
                    let (xx, yy) = (x as i32 + dx, y as i32 + dy);
                    xx >= 0 && yy >= 0 && xx < size as i32 && yy < size as i32 && {
                        let j = yy as usize * size + xx as usize;
                        have[j] && cell[j] == cell[i]
                    }
                });
                if near {
                    frontier.push(i);
                }
            }
        }
        if frontier.is_empty() {
            break;
        }
        let updates: Vec<(usize, [u8; 3])> = frontier
            .iter()
            .map(|&i| {
                let (x, y) = ((i % size) as i32, (i / size) as i32);
                let mut acc = [0u32; 3];
                let mut n = 0;
                for (dx, dy) in [(-1i32, 0i32), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)] {
                    let (xx, yy) = (x + dx, y + dy);
                    if xx < 0 || yy < 0 || xx >= size as i32 || yy >= size as i32 {
                        continue;
                    }
                    let j = yy as usize * size + xx as usize;
                    if have[j] && cell[j] == cell[i] {
                        for c in 0..3 {
                            acc[c] += px[j * 4 + c] as u32;
                        }
                        n += 1;
                    }
                }
                (i, acc.map(|a| (a / n.max(1)) as u8))
            })
            .collect();
        for (j, c) in updates {
            px[j * 4..j * 4 + 4].copy_from_slice(&[c[0], c[1], c[2], 255]);
            have[j] = true;
        }
    }
}

/// Cell id per texel for a `cols x rows` grid (TM's 4 px aligned cell edges).
fn cell_ids(size: u32, grid: (u32, u32)) -> Vec<u32> {
    let (cols, rows) = (grid.0.max(1), grid.1.max(1));
    let (xs, _) = crate::alloc::cell_edges(cols, size);
    let (ys, _) = crate::alloc::cell_edges(rows, size);
    let col_of: Vec<u32> = (0..size).map(|x| xs.partition_point(|&e| e <= x).saturating_sub(1) as u32).collect();
    let row_of: Vec<u32> = (0..size).map(|y| ys.partition_point(|&e| e <= y).saturating_sub(1) as u32).collect();
    let mut ids = Vec::with_capacity((size * size) as usize);
    for row in &row_of {
        ids.extend(col_of.iter().map(|c| row * cols + c));
    }
    ids
}

fn downsample(px: &[u8], size: usize) -> Vec<u8> {
    let h = size / 2;
    let mut out = vec![0u8; h * h * 4];
    for y in 0..h {
        for x in 0..h {
            for c in 0..4 {
                let s: u32 = [(0, 0), (1, 0), (0, 1), (1, 1)]
                    .iter()
                    .map(|(dx, dy)| px[((2 * y + dy) * size + 2 * x + dx) * 4 + c] as u32)
                    .sum();
                out[(y * h + x) * 4 + c] = ((s + 2) / 4) as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_scene::{Instance, LightmapCorpus, Mesh, Vertex};

    fn spot() -> BakeLight {
        let (ci, co) = (30f32.to_radians().cos(), 45f32.to_radians().cos());
        BakeLight { pos: [0.0, 10.0, 0.0], dir: [0.0, -1.0, 0.0], color: [1.0, 0.5, 0.25], radius: 20.0, cos_inner: ci, cos_outer: co, source_size: 0.0 }
    }

    #[test]
    fn spot_light_follows_the_lightmap_shader() {
        let l = spot();
        // Straight below: 1 - d²/r² = 0.75, N·L = 1, inside the inner cone.
        let (c, d) = l.unshadowed([0.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        assert!((c[0] - 0.75).abs() < 1e-5 && (c[1] - 0.375).abs() < 1e-5 && (d - 10.0).abs() < 1e-5);
        // Outside the outer cone, behind the surface and beyond the radius: nothing.
        assert_eq!(l.unshadowed([20.0, 0.0, 0.0], [0.0, 1.0, 0.0]).0, [0.0; 3]);
        assert_eq!(l.unshadowed([0.0, 0.0, 0.0], [0.0, -1.0, 0.0]).0, [0.0; 3]);
        assert_eq!(l.unshadowed([0.0, -11.0, 0.0], [0.0, 1.0, 0.0]).0, [0.0; 3]);
        // A ball has no cone.
        let ball = BakeLight { cos_inner: -2.0, cos_outer: -2.0, ..l };
        assert!(ball.unshadowed([15.0, 9.0, 0.0], [-1.0, 0.0, 0.0]).0[0] > 0.0);
    }

    #[test]
    fn light_grid_lists_every_light_that_reaches_a_point() {
        let lights: Vec<BakeLight> = (0..50).map(|i| BakeLight { pos: [i as f32 * 37.0, 5.0, (i % 7) as f32 * 50.0], ..spot() }).collect();
        let grid = LightGrid::new(&lights);
        for p in [[0.0, 0.0, 0.0], [400.0, 3.0, 120.0], [1800.0, 0.0, 300.0], [903.0, 7.0, 49.0]] {
            let near = grid.near(p);
            for (i, l) in lights.iter().enumerate() {
                if l.unshadowed(p, [0.0, 1.0, 0.0]).1 > 0.0 {
                    assert!(near.contains(&(i as u32)), "light {i} missing at {p:?}");
                }
            }
        }
        assert_eq!(unique_lights(&[spot(), spot()]).len(), 1);
    }

    #[test]
    fn spot_source_spreads_over_a_square_grid() {
        assert_eq!(spot().positions(), vec![spot().pos]);
        let l = BakeLight { source_size: 2.0, ..spot() };
        let ps = l.positions();
        assert_eq!(ps.len(), SPOT_GRID * SPOT_GRID);
        for k in 0..3 {
            let mean = ps.iter().map(|p| p[k]).sum::<f32>() / ps.len() as f32;
            assert!((mean - l.pos[k]).abs() < 1e-4);
        }
        // The grid lies in the plane across the spot direction and spans ±size on both axes.
        assert!(ps.iter().all(|p| (p[1] - l.pos[1]).abs() < 1e-5));
        let span = ps.iter().map(|p| (p[0] - l.pos[0]).abs().max((p[2] - l.pos[2]).abs())).fold(0.0f32, f32::max);
        assert!((span - 2.0).abs() < 1e-4);
        let ball = BakeLight { cos_inner: -2.0, cos_outer: -2.0, source_size: 2.0, ..spot() };
        assert_eq!(ball.positions().len(), 1);
    }

    const ID: [[f32; 4]; 4] = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

    fn quad(y: f32, half: f32, uv_flip: bool) -> Mesh {
        let p = [[-half, y, -half], [half, y, -half], [half, y, half], [-half, y, half]];
        let uv = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        Mesh {
            vertices: (0..4)
                .map(|i| Vertex {
                    position: p[i],
                    normal: [0.0, 1.0, 0.0],
                    uv0: if uv_flip { [uv[i][0] * 7.0, uv[i][1] * 7.0] } else { uv[i] },
                    ..Vertex::default()
                })
                .collect(),
            indices: vec![0, 2, 1, 0, 3, 2],
        }
    }

    fn two_sided(mut m: Mesh) -> Mesh {
        let back: Vec<u32> = m.indices.as_chunks::<3>().0.iter().flat_map(|t| [t[0], t[2], t[1]]).collect();
        m.indices.extend(back);
        m
    }

    /// Ground 20x20 m lit by the atlas, a 4x4 m roof 2 m above its centre; sun straight up.
    fn scene() -> (RenderScene, RenderSceneExtras) {
        let inst = |mesh| Instance {
            mesh,
            material: 0,
            transform: ID,
            layer: RenderLayer::World,
            visible: true,
            lod_level: 0,
            lod_far_distance: 0.0,
        };
        let scene = RenderScene {
            meshes: vec![quad(0.0, 10.0, false), two_sided(quad(2.0, 2.0, false))],
            materials: vec![tmf_scene::Material::default()],
            instances: vec![inst(0), inst(1)],
            ..RenderScene::default()
        };
        let extras = RenderSceneExtras {
            instance_corpus: vec![Some(0), None],
            corpora: vec![LightmapCorpus { half_extents: [10.0, 1.0, 10.0], tile_count_u: Some(1), ..Default::default() }],
            ..Default::default()
        };
        (scene, extras)
    }

    #[test]
    fn roof_shadows_the_ground_below() {
        let (scene, extras) = scene();
        // Narrow sun cone: the Stadium Day cone (40°) would reach past the roof's edge.
        let mut p = BakeParams::base("Stadium", "Day", [0.0, 1.0, 0.0]);
        p.size = 64;
        p.want_features = true;
        p.encoding = Encoding::AmbDirOcc { r: [0.0, 1.0, 1.0], g: [0.0, 1.0, 1.0] };
        let out = bake_scene(&scene, &extras, "uid", "Day", &p).unwrap();
        assert_eq!(out.mesh_set, vec![Some(0), None]);
        assert!(out.cache.flag);
        let f = &out.features;
        // Cell 0 of a 2x1 grid: x in [1, 31), y in [1, 63); ground x in -10..10 maps to u 0..1.
        let at = |wx: f32, wz: f32| {
            let x = (1.0 + (wx + 10.0) / 20.0 * 30.0) as usize;
            let y = (1.0 + (wz + 10.0) / 20.0 * 62.0) as usize;
            f.samples[f.index[y * 64 + x] as usize]
        };
        let centre = at(0.0, 0.0);
        let edge = at(-8.0, -8.0);
        assert_eq!(centre[0], 0.0, "under the roof");
        assert_eq!(edge[0], 1.0, "open ground");
        assert!(centre[2] < edge[2] && edge[2] > 0.9, "{centre:?} {edge:?}");
        let rgba = &out.atlas.mips[0];
        let g = |wx: f32, wz: f32| {
            let x = (1.0 + (wx + 10.0) / 20.0 * 30.0) as usize;
            let y = (1.0 + (wz + 10.0) / 20.0 * 62.0) as usize;
            rgba[(y * 64 + x) * 4 + 1]
        };
        assert!(g(0.0, 0.0) < 10 && g(-8.0, -8.0) > 245);
    }

    /// The 18 lamps every Stadium map has, one quarter mirrored; rounded.
    fn stadium_lamps() -> Vec<BakeLight> {
        let deg = |a: f32| a.to_radians().cos();
        let mast = |x, z, dx, dz| ([x, 119.6, z], [dx, -0.83, dz], [0.7, 0.681, 0.565], 700.0, (35.0, 45.0));
        let quarter = [
            mast(1212.0, 97.1, -0.475, 0.274),
            mast(1294.3, 236.3, -0.54, 0.134),
            mast(1347.5, 390.3, -0.538, 0.134),
            ([1141.1, 250.6, 75.7], [-0.72, -0.342, 0.604], [1.2, 1.148, 1.021], 1500.0, (15.0, 35.0)),
        ];
        let mirror = |flip: bool, p: f32, d: f32| if flip { (1024.0 - p, -d) } else { (p, d) };
        let mut out = Vec::new();
        for (pos, dir, color, radius, cone) in quarter {
            for i in 0..4 {
                let ((x, dx), (z, dz)) = (mirror(i & 1 != 0, pos[0], dir[0]), mirror(i & 2 != 0, pos[2], dir[2]));
                out.push(BakeLight { pos: [x, pos[1], z], dir: [dx, dir[1], dz], color, radius, cos_inner: deg(cone.0), cos_outer: deg(cone.1), source_size: 0.0 });
            }
        }
        for z in [-890.0, 1914.0] {
            let color = [1.5, 1.476, 1.412];
            out.push(BakeLight { pos: [512.0, 812.2, z], dir: [0.0, -1.0, 0.0], color, radius: 2000.0, cos_inner: deg(47.5), cos_outer: deg(55.0), source_size: 0.0 });
        }
        out
    }

    /// Largest and mean step in R (0..255) between the field's grass and the shell's grass along the field border, in
    /// open sky without shadows.
    fn border_step(p: &BakeParams, mood: &str) -> (f32, f32) {
        let value = |stem: &str, pos: [f32; 3]| {
            let path = material(stem).source_path;
            let e = p.material_table.as_deref().and_then(|m| crate::material_encoding::encoding(m, &path)).unwrap_or_else(|| p.encoding.clone());
            let lamps: f32 = p.lights.iter().map(|l| l.unshadowed(pos, [0.0, 1.0, 0.0]).0[0]).sum();
            let r = match e {
                Encoding::AmbDirOcc { r, .. } => r[0] + r[1],
                Encoding::Rgb { bias, sky, light, .. } => bias[0] + sky[0] + light[0] * lamps,
            };
            r.clamp(0.0, 1.0) * 255.0
        };
        let steps: Vec<f32> = (0..32)
            .flat_map(|i| {
                let t = 16.0 + 32.0 * i as f32;
                [[t, 9.0, 0.0], [t, 9.0, 1024.0], [0.0, 9.0, t], [1024.0, 9.0, t]]
            })
            .map(|q| (value("StadiumGrass9m", q) - value("StadiumWarpGrassPreLightGen", q)).abs())
            .collect();
        let (max, mean) = (steps.iter().copied().fold(0.0, f32::max), steps.iter().sum::<f32>() / steps.len() as f32);
        println!("{mood}: border step max {max:.1} mean {mean:.1}");
        (max, mean)
    }

    /// In the game's atlases the field's grass meets the grass outside the stadium without a step (mean 0 to 2 of 255).
    #[test]
    fn field_grass_meets_the_grass_outside() {
        for mood in ["Day", "Sunrise", "Sunset", "Night"] {
            let mut p = BakeParams::new("Stadium", mood, [0.0, 1.0, 0.0]);
            p.lights = stadium_lamps();
            assert_eq!(p.lights.len(), 18);
            let scaled = p.with_scaled_lamps();
            assert_eq!(scaled.is_some(), matches!(mood, "Sunset" | "Night"));
            let (max, mean) = border_step(scaled.as_ref().unwrap_or(&p), mood);
            assert!(max < 16.0 && mean < 6.0, "{mood}: {max} {mean}");
            // What v12 baked: the table without scaled lamps.
            if scaled.is_some() {
                assert!(border_step(&p, "v12").1 > 20.0, "{mood}");
            }
        }
    }

    fn material(stem: &str) -> tmf_scene::Material {
        tmf_scene::Material { source_path: format!("Stadium\\Media\\Material\\{stem}.Material.Gbx"), ..Default::default() }
    }

    /// The grass blades of a ground tile share its block and their UVs cover all of it: as receivers they
    /// overwrote its texels with the light along one strip.
    #[test]
    fn grass_blades_leave_the_ground_tile_alone() {
        let (mut scene, mut extras) = scene();
        let mut p = BakeParams::base("Stadium", "Day", [0.0, 1.0, 0.0]);
        p.size = 64;
        let ground = |s: &RenderScene, e: &RenderSceneExtras| bake_scene(s, e, "uid", "Day", &p).unwrap();
        scene.materials = vec![material("StadiumGrass"), material("StadiumGrassFence")];
        let before = ground(&scene, &extras);
        // One strip along the tile's border, last in the instance list.
        let mut strip = quad(0.0, 10.0, false);
        for (v, y) in strip.vertices.iter_mut().zip([0.0, 0.0, 0.5, 0.5]) {
            v.position = [v.position[0], y, 9.0];
            v.normal = [0.0, 0.0, 1.0];
        }
        scene.meshes.push(strip);
        scene.instances.push(Instance { mesh: 2, material: 1, ..scene.instances[0].clone() });
        extras.instance_corpus.push(Some(0));
        let after = ground(&scene, &extras);
        assert_eq!(after.mesh_set, vec![Some(0), None, None]);
        assert_eq!(before.atlas.mips, after.atlas.mips);
        let g = |x: usize, y: usize| after.atlas.mips[0][(y * 64 + x) * 4 + 1];
        assert!(g(16, 32) < 10 && g(4, 6) > 200, "shadow under the roof {} next to open ground {}", g(16, 32), g(4, 6));
    }

    /// The awning of a tent, mapped by its texture's set, lay as a rectangle of its own light on the tent.
    #[test]
    fn a_texture_set_takes_no_texels_from_an_island() {
        let (mut scene, mut extras) = scene();
        scene.materials = vec![material("StadiumFabric"), material("NotInTheTable")];
        let mut p = BakeParams::base("Stadium", "Sunset", [0.0, 1.0, 0.0]);
        p.size = 64;
        let before = bake_scene(&scene, &extras, "uid", "Sunset", &p).unwrap();
        // Both sides of a quad on the same texels, far below the ground: dark.
        let mut folded = quad(-50.0, 10.0, false);
        folded.indices.extend(folded.indices.clone().iter().rev());
        scene.meshes.push(folded);
        scene.instances.push(Instance { mesh: scene.meshes.len() as u32 - 1, material: 1, ..scene.instances[0].clone() });
        extras.instance_corpus.push(Some(0));
        let after = bake_scene(&scene, &extras, "uid", "Sunset", &p).unwrap();
        assert_eq!(after.mesh_set.last(), Some(&Some(0)), "it is a receiver");
        assert_eq!(before.atlas.mips, after.atlas.mips, "neither position nor material");
    }

    /// The details below a platform between others are strips too small for [`uv_set_metrics`]. With their texture's set they
    /// lay as bright strokes on the plate; the shader reads the lightmap from set 2, where they have islands of their own.
    #[test]
    fn small_parts_write_the_set_their_shader_reads() {
        let (mut scene, mut extras) = scene();
        scene.materials = vec![material("StadiumPlatform"), material("StadiumPlatformRoadDetails")];
        extras.corpora[0].tile_count_u = Some(2);
        let sets = |texture: [[f32; 2]; 2], light: [[f32; 2]; 2]| {
            let of = |[a, b]: [[f32; 2]; 2]| vec![[a[0], a[1]], [b[0], a[1]], [b[0], b[1]], [a[0], b[1]]];
            vec![of(texture), Vec::new(), of(light)]
        };
        extras.mesh_uv_sets = vec![sets([[0.0, 0.0], [7.0, 7.0]], [[0.0, 0.0], [1.0, 1.0]]), Vec::new()];
        let mut p = BakeParams::base("Stadium", "Sunset", [0.0, 1.0, 0.0]);
        p.size = 128;
        // In the place of the plate: the shadow maps span all receivers, one elsewhere would shift every texel.
        scene.meshes.push(quad(0.0, 10.0, false));
        extras.mesh_uv_sets.push(sets([[0.5, 0.6], [0.55, 0.95]], [[1.2, 0.1], [1.9, 0.9]]));
        scene.instances.push(Instance { mesh: 2, material: 1, ..scene.instances[0].clone() });
        extras.instance_corpus.push(None);
        let before = bake_scene(&scene, &extras, "uid", "Sunset", &p).unwrap();
        extras.instance_corpus[2] = Some(0);
        let after = bake_scene(&scene, &extras, "uid", "Sunset", &p).unwrap();
        assert_eq!(after.mesh_set, vec![Some(2), None, Some(2)]);
        let r = crate::instance_rects(&after.mapping, &after.table.instance_corpus)[0];
        let px = |v: f32| (v * 128.0) as usize;
        let (mut plate, mut strip) = (0, 0);
        for y in px(r[3])..px(r[3] + r[1]) {
            for x in px(r[2])..px(r[2] + 2.0 * r[0]) {
                let o = (y * 128 + x) * 4;
                // One step is the rounding of the graphics card.
                let differs = usize::from((o..o + 3).any(|k| before.atlas.mips[0][k].abs_diff(after.atlas.mips[0][k]) > 1));
                *(if x < px(r[2] + r[0]) { &mut plate } else { &mut strip }) += differs;
            }
        }
        let far = before.atlas.mips[0].iter().zip(&after.atlas.mips[0]).map(|(a, b)| a.abs_diff(*b)).max();
        let gpu = (before.stats.gpu_atlas, after.stats.gpu_atlas);
        assert!(plate == 0 && strip > 0, "{plate} texels of the plate changed, {strip} beside it, up to {far:?}, on the graphics card: {gpu:?}");
    }

    /// The outside block holds the islands of the shell's grass, grown a little, and black.
    #[test]
    fn only_the_shell_grass_writes_the_outside_block() {
        let (mut scene, mut extras) = scene();
        scene.materials = vec![material("StadiumWarpGrassPreLightGen"), material("StadiumWarpStands2")];
        for v in &mut scene.meshes[0].vertices {
            v.uv0 = [0.25 + 0.25 * v.uv0[0], 0.25 + 0.25 * v.uv0[1]];
        }
        scene.meshes.push(quad(5.0, 10.0, false));
        scene.instances.push(Instance { mesh: 2, material: 1, ..scene.instances[0].clone() });
        extras.instance_corpus.push(Some(0));
        extras.corpora[0].outside = true;
        let mut p = BakeParams::base("Stadium", "Sunset", [0.0, 1.0, 0.0]);
        p.size = 512;
        p.outside = (1, 1);
        let out = bake_scene(&scene, &extras, "uid", "Sunset", &p).unwrap();
        let s = 512usize;
        let r = crate::instance_rects(&out.mapping, &out.table.instance_corpus)[0];
        let at = |u: f32, v: f32, mip: usize| {
            let n = s >> mip;
            let (x, y) = (((u * r[0] + r[2]) * n as f32) as usize, ((v * r[1] + r[3]) * n as f32) as usize);
            out.atlas.mips[mip][(y * n + x) * 4]
        };
        for mip in 0..2 {
            assert!(at(0.4, 0.4, mip) > 100, "inside the island");
            assert_eq!(at(0.8, 0.8, mip), 0, "only the stands' UVs are there");
            assert_eq!(at(0.01, 0.01, mip), 0);
        }
        assert!(at(0.5 + 1.0 / (r[0] * s as f32), 0.4, 0) > 100, "grown by {} texels", SHELL_GROW * s as u32 / ATLAS_SIZE);
    }

    /// Were one mesh planned with another set, the finished atlas would need the whole track loaded again.
    #[test]
    fn the_shell_gets_the_planned_uvs() {
        let (mut scene, mut extras) = scene();
        scene.materials = vec![material("StadiumWarpGrassPreLightGen"), material("StadiumWarpStands2")];
        for v in &mut scene.meshes[0].vertices {
            v.uv0 = v.uv0.map(|q| 0.25 + 0.25 * q);
        }
        // The stands' set 0 fills the block, their set 1 lies on the grass.
        let stands = quad(5.0, 10.0, false);
        extras.mesh_uv1 = vec![None, None, Some(stands.vertices.iter().map(|v| v.uv0.map(|q| 0.27 + 0.2 * q)).collect())];
        scene.meshes.push(stands);
        scene.instances.push(Instance { mesh: 2, material: 1, ..scene.instances[0].clone() });
        extras.instance_corpus.push(Some(0));
        extras.corpora[0].outside = true;
        let mut p = BakeParams::base("Stadium", "Sunset", [0.0, 1.0, 0.0]);
        p.size = 512;
        p.outside = (1, 1);
        let out = bake_scene(&scene, &extras, "uid", "Sunset", &p).unwrap();
        let ident = crate::MapIdent {
            uid: "uid".into(),
            environment: "Stadium".into(),
            author: String::new(),
            name: String::new(),
            decoration: "Sunset".into(),
        };
        let lm = crate::Lightmap { ident, cache: out.cache, atlas: out.atlas, source: Default::default() };
        let prep = crate::prepare::prepare(Ok(lm), &scene, Some(&extras), None, false);
        assert_eq!(prep.mesh_uv, crate::prepare::planned_uvs(&scene, &extras, p.outside));
        assert_eq!(Some(&prep.mesh_uv[2]), extras.mesh_uv1[2].as_ref(), "the set on the grass");
    }

    #[test]
    fn receivers_follow_the_lightmap_flag() {
        let m = |s: &str| format!("Stadium\\Media\\Material\\{s}.Material.Gbx");
        assert!(writes_lightmap(&m("StadiumGrass9m"), false) && writes_lightmap(&m("StadiumRoad"), false));
        assert!(!writes_lightmap(&m("StadiumGrassFence"), false) && !writes_lightmap(&m("StadiumWarpSpotsGlow"), false));
        assert!(writes_lightmap(&m("StadiumWarpGrassPreLightGen"), true) && !writes_lightmap(&m("StadiumWarpGrass"), true));
        assert!(writes_lightmap("", false));
    }

    fn bake_with(p: &BakeParams) -> BakeOutput {
        let (scene, extras) = scene();
        bake_scene(&scene, &extras, "uid", "Sunset", p).unwrap()
    }

    /// The same bake twice: one in some hundred has a few texels one step off (Arc 140V, also alone on the device).
    #[cfg(feature = "gpu")]
    fn same(a: &[Vec<u8>], b: &[Vec<u8>]) -> bool {
        let steps = |x: &Vec<u8>, y: &Vec<u8>| x.iter().zip(y).filter(|(x, y)| x != y).map(|(x, y)| x.abs_diff(*y)).collect::<Vec<_>>();
        a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.len() == y.len() && { let d = steps(x, y); d.len() * 2000 <= x.len() && d.iter().all(|s| *s == 1) })
    }

    fn mean_abs_diff(a: &[u8], b: &[u8]) -> f64 {
        a.iter().zip(b).map(|(x, y)| (*x as f64 - *y as f64).abs()).sum::<f64>() / a.len() as f64
    }

    /// The all-GPU bake and the older path (CPU raster, smoothing and encoding around the GPU
    /// visibility) lay out and encode the same atlas.
    #[cfg(feature = "gpu")]
    #[test]
    fn gpu_atlas_matches_the_cpu_stages() {
        if crate::gpu::GpuBaker::shared().is_none() {
            return;
        }
        let mut p = BakeParams::new("Stadium", "Sunset", [0.3, 0.8, 0.2]);
        p.size = 256;
        p.want_features = true;
        let new = bake_with(&p);
        assert!(new.stats.gpu_atlas);
        p.gpu_raster = false;
        let old = bake_with(&p);
        assert!(!old.stats.gpu_atlas && old.stats.gpu);
        let (a, b) = (&new.features, &old.features);
        let (na, nb) = (a.samples.len() as f64, b.samples.len() as f64);
        assert!((na - nb).abs() / nb < 0.01, "texels {na} vs {nb}");
        let mut diff = 0.0;
        let mut n = 0.0;
        for (t, &s) in a.index.iter().enumerate() {
            if s != u32::MAX && b.index[t] != u32::MAX {
                let (x, y) = (a.samples[s as usize], b.samples[b.index[t] as usize]);
                diff += (x[0] - y[0]).abs() + (x[2] - y[2]).abs();
                n += 2.0;
            }
        }
        assert!(diff / n < 0.03, "terms differ by {} on average", diff / n);
        let d = mean_abs_diff(&new.atlas.mips[0], &old.atlas.mips[0]);
        assert!(d < 3.0, "atlas differs by {d}/255 on average");
        assert_eq!(new.atlas.mips[1].len(), old.atlas.mips[1].len());
        assert!(mean_abs_diff(&new.atlas.mips[1], &old.atlas.mips[1]) < 3.0);
    }

    /// The skipped lamp work changes no texel: ground that reads lamps, a roof, a material that reads none.
    #[cfg(feature = "gpu")]
    #[test]
    fn lamp_shortcuts_leave_the_atlas_alone() {
        if crate::gpu::GpuBaker::shared().is_none() {
            return;
        }
        let (mut scene, extras) = scene();
        scene.materials = vec![material("StadiumGrass"), material("StadiumRoad")];
        scene.meshes[0] = quad(0.0, 100.0, false);
        scene.meshes[1] = two_sided(quad(12.0, 30.0, false));
        for mood in ["Sunset", "Night"] {
            let mut p = BakeParams::new("Stadium", mood, [0.3, 0.8, 0.2]);
            p.size = 256;
            p.lights = stadium_lamps();
            for (i, l) in p.lights.iter_mut().enumerate() {
                l.pos = [l.pos[0] - 512.0, l.pos[1], l.pos[2] - 512.0];
                l.source_size = if i % 3 == 0 { 50.0 } else { 0.0 };
            }
            for ground in [0, 1] {
                scene.instances[0].material = ground;
                p.lamp_shortcuts = true;
                let short = bake_scene(&scene, &extras, "uid", mood, &p).unwrap();
                p.lamp_shortcuts = false;
                let full = bake_scene(&scene, &extras, "uid", mood, &p).unwrap();
                assert!(short.stats.gpu_atlas && full.stats.light_tiles > 0);
                assert!(same(&short.atlas.mips, &full.atlas.mips), "{mood}, ground material {ground}");
            }
        }
    }

    /// The bake of the last track still runs when the next one is loaded.
    #[cfg(feature = "gpu")]
    #[test]
    fn bakes_at_the_same_time_do_not_disturb_each_other() {
        if crate::gpu::GpuBaker::shared().is_none() {
            return;
        }
        let of = |mood: &str| {
            let mut p = BakeParams::new("Stadium", mood, [0.3, 0.8, 0.2]);
            p.size = 256;
            bake_with(&p)
        };
        let moods = ["Day", "Sunset", "Night"];
        let alone = moods.map(|m| of(m).atlas.mips);
        std::thread::scope(|s| {
            for k in 0..6 {
                let (of, alone) = (&of, &alone);
                s.spawn(move || {
                    for i in 0..3 {
                        let m = (k + i) % 3;
                        assert!(same(&of(moods[m]).atlas.mips, &alone[m]), "{}", moods[m]);
                    }
                });
            }
        });
    }

    /// A strip needs the halo for smoothing and dilation: baking in strips must not leave seams.
    #[cfg(feature = "gpu")]
    #[test]
    fn strips_agree_with_a_single_pass() {
        if crate::gpu::GpuBaker::shared().is_none() {
            return;
        }
        let mut p = BakeParams::new("Stadium", "Sunset", [0.3, 0.8, 0.2]);
        p.size = 256;
        let single = bake_with(&p);
        assert_eq!(single.stats.strips, 1);
        p.gpu_budget = 1 << 20;
        let strips = bake_with(&p);
        assert!(strips.stats.strips > 1, "{} strips", strips.stats.strips);
        let d = mean_abs_diff(&single.atlas.mips[0], &strips.atlas.mips[0]);
        assert!(d < 1.5, "strips differ by {d}/255 on average");
        // No row, in particular none at a seam, is off by much more than the average.
        let (a, b) = (&single.atlas.mips[0], &strips.atlas.mips[0]);
        let worst = (0..256).map(|r| mean_abs_diff(&a[r * 1024..(r + 1) * 1024], &b[r * 1024..(r + 1) * 1024])).fold(0.0, f64::max);
        assert!(worst < 6.0, "worst row differs by {worst}/255");
        assert_eq!(single.stats.texels, strips.stats.texels);
    }

    #[test]
    fn tiling_set_loses_against_unique_parametrisation() {
        let q = quad(0.0, 1.0, false);
        let unique: Vec<[f32; 2]> = q.vertices.iter().map(|v| v.uv0).collect();
        let mirrored = vec![[0.0, 0.0], [1.0, 0.0], [0.0, 0.0], [1.0, 0.0]];
        let tiling: Vec<[f32; 2]> = unique.iter().map(|u| [u[0] * 7.0, u[1] * 7.0]).collect();
        assert_eq!(choose_uv_set(&[tiling.clone(), mirrored, unique.clone()], &q.indices, 4, 1), Some(2));
        assert_eq!(choose_uv_set(&[tiling], &q.indices, 4, 1), None);
    }
}
