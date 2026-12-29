//! Sun, ambient, sky, fog and water colours.
//!
//! Colours are used as stored (TM computes in gamma space, no sRGB conversion anywhere).
//! [`Environment::from_mood`] takes them from the mood data (`tmf-mood`); `stadium_day` and
//! `desert_day` are the older estimates from screenshots, kept as fallback.

use glam::Vec3;
use tmf_mood::{MoodParams, SKY_ROWS};
use tmf_scene::RenderScene;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Environment {
    /// Normalised direction towards the sun.
    pub sun_dir: Vec3,
    pub sun_color: [f32; 3],
    /// Hemisphere ambient from above / below.
    pub ambient_sky: [f32; 3],
    pub ambient_ground: [f32; 3],
    pub sky_zenith: [f32; 3],
    pub sky_horizon: [f32; 3],
    pub fog_color: [f32; 3],
    /// Linear distance fog from `fog_start` to `fog_end` (m), capped at `fog_max` opacity.
    pub fog_start: f32,
    pub fog_end: f32,
    pub fog_max: f32,
    pub water_color: [f32; 3],
    /// Water opacity at normal incidence; Fresnel makes grazing angles opaque.
    pub water_alpha: f32,
    /// Lightmap scale (TM: diffuse x lightmap x 2, see tmf-lightmap).
    pub lightmap_intensity: f32,
    /// Column of the sky gradient, zenith first; alpha = stars. `None`: two-colour estimate.
    pub sky_gradient: Option<[[f32; 4]; SKY_ROWS]>,
    /// Angular size of the sun or moon flare in degrees.
    pub flare_deg: f32,
    /// `CameraFarZ` of the weather: `R` of the cloud grid (computed by the game before rendering the clouds).
    pub cloud_range: f32,
    pub light_is_moon: bool,
    /// `CloudsRgbMin/Max`: colour of the horizon cloud layer of the sky dome by its alpha.
    pub clouds_min: [f32; 3],
    pub clouds_max: [f32; 3],
    /// `LightGenP_ScaleAD_TransDA` of the mood (RG lightmap: r' = r*x + w, g' = g*y + z).
    pub lightgen_scale: [f32; 4],
    /// `GbxLightDirRgbDblSided0` of the mood: sun colour of the two-sided (foliage) vertex shaders.
    pub dbl_sided: [f32; 3],
    /// `2 * mean(Clouds texture)` of the mood (`MapClouds`; the GameSkin entry `Clouds` points at
    /// `DefaultClouds`, the mood folder replaces it). The world pixel shaders end in `Light*Diffuse*2*Clouds`.
    pub clouds_gain: [f32; 3],
    /// `(scale, trans)` applied to the vertex colour of the vertex-lit shaders (`GbxPrelight_ScaleTrans`).
    pub prelight: [f32; 2],
    /// Factor on the ambient of the vertex-lit shaders. 1 except in Sunset, where the original is about twice as
    /// bright as `GbxLightAmbient` of the mood explains (measured). Only used
    /// without `vlit_ambient`.
    pub vlit_ambient_gain: f32,
    /// Ambient of the vertex-lit shaders as the game prelights it (see [`VlitAmbient`]); `None`: `ambient_sky`
    /// times `vlit_ambient_gain`.
    pub vlit_ambient: Option<VlitAmbient>,
    /// Colour and opacity of the sea water by the way through it, surface first, up to `underwater::FOG_MAX_DEPTH`.
    /// `None` (Rally, Desert, no game data): what lies below the water gets the fog of the scene.
    pub water_fog: Option<[[f32; 4]; crate::env::WATER_FOG_ROWS]>,
    /// Factor on the light of the vertex-lit world shaders, 1 except where a capture shows a level our formulas miss
    /// ([`light_gain`]).
    pub light_gain: f32,
}

/// The `v.Color0` stream the original fills on the CPU for the vertex-lit shaders:
/// `saturate(2 * AmbientGrad(u) * AmbientCube(N))`, `u = (y - ShadeMinY) / (ShadeMaxY - ShadeMinY)` of the scene's
/// `GxLightAmbient` (chunk 0x04005000), the cube sampled by the vertex normal.
/// Gamma-space values in 0..1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VlitAmbient {
    /// Mean of each cube face: +X, -X, +Y, -Y, +Z, -Z.
    pub cube: [[f32; 3]; 6],
    /// The gradient at u = i / 16.
    pub grad: [[f32; 3]; 17],
    pub shade_min_y: f32,
    pub shade_max_y: f32,
}

pub const WATER_FOG_ROWS: usize = 33;

impl Environment {
    pub fn stadium_day() -> Self {
        Environment {
            sun_dir: Vec3::new(-0.45, 0.8, -0.35).normalize(),
            sun_color: [0.78, 0.75, 0.68],
            ambient_sky: [0.46, 0.5, 0.56],
            ambient_ground: [0.32, 0.31, 0.29],
            sky_zenith: [0.28, 0.48, 0.78],
            sky_horizon: [0.72, 0.82, 0.92],
            fog_color: [0.72, 0.8, 0.88],
            fog_start: 250.0,
            fog_end: 2200.0,
            fog_max: 0.85,
            water_color: [0.08, 0.25, 0.35],
            water_alpha: 0.55,
            lightmap_intensity: 2.0,
            sky_gradient: None,
            flare_deg: 0.0,
            cloud_range: 30_000.0,
            clouds_min: [0.75, 0.75, 0.78],
            clouds_max: [1.0, 1.0, 1.0],
            light_is_moon: false,
            lightgen_scale: [0.6, 1.2, 0.0, 0.5],
            dbl_sided: [1.0, 1.0, 1.0],
            clouds_gain: [1.0, 1.0, 1.0],
            prelight: [1.0, 0.0],
            vlit_ambient_gain: 1.0,
            vlit_ambient: None,
            water_fog: None,
            light_gain: 1.0,
        }
    }

    /// Desert ("Speed").
    pub fn desert_day() -> Self {
        Environment {
            sun_dir: Vec3::new(-0.5, 0.75, 0.42).normalize(),
            sun_color: [0.85, 0.76, 0.6],
            ambient_sky: [0.5, 0.48, 0.45],
            ambient_ground: [0.4, 0.33, 0.25],
            sky_zenith: [0.33, 0.5, 0.75],
            sky_horizon: [0.86, 0.8, 0.68],
            fog_color: [0.84, 0.78, 0.66],
            fog_start: 300.0,
            fog_end: 2500.0,
            fog_max: 0.8,
            water_color: [0.1, 0.25, 0.3],
            water_alpha: 0.6,
            lightmap_intensity: 2.0,
            sky_gradient: None,
            flare_deg: 0.0,
            cloud_range: 30_000.0,
            clouds_min: [0.75, 0.75, 0.78],
            clouds_max: [1.0, 1.0, 1.0],
            light_is_moon: false,
            lightgen_scale: [0.6, 1.2, 0.0, 0.5],
            dbl_sided: [1.0, 1.0, 1.0],
            clouds_gain: [1.0, 1.0, 1.0],
            prelight: [1.0, 0.0],
            vlit_ambient_gain: 1.0,
            vlit_ambient: None,
            water_fog: None,
            light_gain: 1.0,
        }
    }

    /// Light, fog and sky of a mood. The ambient is the constant `GbxLightAmbient` of the
    /// vertex-lit shaders (`LightAD_Dir1`), so both hemisphere colours get it.
    pub fn from_mood(m: &MoodParams) -> Self {
        let base = Self::stadium_day();
        let s = &m.sky_gradient.value;
        let rgb = |r: &[f32; 4]| [r[0], r[1], r[2]];
        Environment {
            sun_dir: Vec3::from_array(m.light_dir.value).normalize(),
            sun_color: m.light_color.value,
            ambient_sky: m.ambient.value,
            ambient_ground: m.ambient.value,
            sky_zenith: rgb(&s[0]),
            sky_horizon: rgb(&s[SKY_ROWS - 1]),
            fog_color: m.fog_color.value,
            fog_start: m.fog_start.value,
            fog_end: m.fog_end.value,
            fog_max: m.fog_density.value,
            sky_gradient: Some(*s),
            flare_deg: if m.light_is_moon {
                m.moon_flare_size.value
            } else {
                m.sun_flare_size.value
            },
            cloud_range: m.camera_far_z.filter(|r| *r > 1000.0).unwrap_or(30_000.0),
            light_is_moon: m.light_is_moon,
            clouds_min: m.clouds_min.value,
            clouds_max: m.clouds_max.value,
            lightgen_scale: m.lightmap_scale_ad_trans_da.value,
            dbl_sided: m.dbl_sided.value,
            prelight: [m.lightmap_scale_ad_trans_da.value[0], m.lightmap_scale_ad_trans_da.value[3]],
            // `gain` of the mood's CHmsAmbientOcc is 1.5/1.6/2.0 (Day/Sunrise/Sunset); only Sunset's 2.0 matches the
            // captures [M]: the Day value 1.5 worsens 003/004/010/011.
            vlit_ambient_gain: if m.mood == tmf_mood::Mood::Sunset { m.ambient_occ_gain.value } else { 1.0 },
            light_gain: light_gain(&m.environment, m.mood),
            ..base
        }
    }

    /// Guessed from the first folder of the material paths (`Speed\…`, `Stadium\…`).
    pub fn for_scene(scene: &RenderScene) -> Self {
        let mut speed = 0usize;
        let mut stadium = 0usize;
        for m in &scene.materials {
            for p in std::iter::once(&m.source_path).chain(&m.bitmap_paths) {
                let first = p.trim_start_matches(['\\', '/']);
                let first = first
                    .split(['\\', '/'])
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                match first.as_str() {
                    "speed" | "desert" => speed += 1,
                    "stadium" => stadium += 1,
                    _ => {}
                }
            }
        }
        if speed > stadium {
            Self::desert_day()
        } else {
            Self::stadium_day()
        }
    }
}

/// Exposure correction of the vertex-lit world per environment and mood, measured against the original TMVS captures
/// (mean of three lit world regions each, no sky, car or HUD; update 1, strand D). The formulas leave these two cases
/// off by a uniform factor in all channels; the cause is open. Every other measured case (Desert Sunset, Rally Day and
/// Sunset, Coast Sunrise far field, Alpine Day, Island Day) is within 5 %.
pub fn light_gain(environment: &str, mood: tmf_mood::Mood) -> f32 {
    match (environment.to_ascii_lowercase().as_str(), mood) {
        // BayA2 start (capture 010): floor, walls and sign 1.07 to 1.14 brighter in the original.
        ("bay", tmf_mood::Mood::Sunrise) => 1.11,
        // PlatformA2 start (capture 000): road and chequers 0.77 to 0.82 of ours.
        ("island", tmf_mood::Mood::Sunset) => 0.81,
        _ => 1.0,
    }
}

/// GPU material flag: sky dome coloured from the mood's `SkyGradV` column.
pub const MATERIAL_FLAG_SKY_GRADIENT: u32 = 1;
/// GPU material flag: blend source factor One (`TSelfI Add`): additive ignores the texture alpha.
pub const MATERIAL_FLAG_SRC_ONE: u32 = 2;
/// GPU material flag: water drawn as `RallyLakeWarpPC3` (flat, opaque, base colour).
pub const MATERIAL_FLAG_FLAT_LAKE: u32 = 4;
/// GPU material flag: terrain shader mapping by world position (`GpuMaterial::pos_uv`).
pub const MATERIAL_FLAG_POS_UV: u32 = 8;
/// GPU material flag: `Soil*` shaders, lit by the lightmap alone (no hemisphere ambient).
pub const MATERIAL_FLAG_SOIL: u32 = 16;
/// GPU material flag: `StadiumStartSignGlow`, an atlas with one lens glow per diagonal cell
/// (green, yellow, red); only the lens of the current start light phase is drawn.
pub const MATERIAL_FLAG_START_GLOW: u32 = 32;
/// GPU material flag: grass with planar Blend1/Blend2/BlendI/Stripe (scales in the block fields).
pub const MATERIAL_FLAG_GRASS_PLANAR: u32 = 64;
/// GPU material flag: `VDep Fence` (grass blades); `normal_slot` holds the ground grass material.
pub const MATERIAL_FLAG_FENCE: u32 = 128;
/// GPU material flag: `TDiffG … CSpecL*` shaders, which add the sun's specular lobe.
pub const MATERIAL_FLAG_CSPEC: u32 = 256;
/// GPU material flag: vertex-lit Techno shader (`Light = Color0*AO + (Color1 - Color0)*ShadowDiffus`).
pub const MATERIAL_FLAG_VLIT: u32 = 512;
/// GPU material flag: the two-sided variant (`Prelight_NoDot`: sun term = `GbxLightDirRgbDblSided0`).
pub const MATERIAL_FLAG_VLIT_2SIDED: u32 = 1024;
/// GPU material flag: water drawn as `SeaTransMultiYPC3` (Rally).
pub const MATERIAL_FLAG_MULTI_Y: u32 = 2048;
/// GPU material flag: `TDiffG_SelfI CSpecL` adds `SelfIllum` (occlusion slot, first UV set); no `2 * Clouds`.
pub const MATERIAL_FLAG_SELF_ILLUM: u32 = 4096;
/// GPU material flag: `IslandWindowsPC3` (environment cube in `refl_layer`, fresnel table in `fresnel_slot`).
pub const MATERIAL_FLAG_WINDOWS: u32 = 8192;
/// Cut-out or blended material whose shader is not `IsDoubleSided` (CPlugShader flag 0x400): back faces are
/// dropped like the original's culling; our cut-out and blend pipelines draw both sides.
pub const MATERIAL_FLAG_ONE_SIDED: u32 = 16384;
/// GPU material flag: car glass (`SportCarGlassPC3`): `Translucent` in `slot`, glass fresnel table in `fresnel_slot`,
/// the car's environment cube in `refl_layer`.
pub const MATERIAL_FLAG_CAR_GLASS: u32 = 32768;
// Bits 16..31 hold the half-float mask or stripe scale of terrain and grass materials; flags up there are only
// valid for other shading models (`hi_flag` in shader.wgsl).
/// GPU material flag: non-Stadium sky dome (`MaterialDesc::sky_panorama`): Panorama on uv2 over the Clouds ceiling
/// (occlusion slot) on uv0; the Clouds 2x3 transform rides in `fresnel_slot`, `normal_slot`, `amb_layer`,
/// `refl_layer` as f32 bits (scale u, scale v, offset u, offset v).
pub const MATERIAL_FLAG_SKY_PANORAMA: u32 = 0x4000_0000;
/// GPU material flag: start light with a `Glow` atlas (`MaterialDesc::traffic_glow`) in the occlusion slot; `fresnel_slot`
/// = 1 when the atlas cells run along u (Speed: red, yellow, green), 0 along v (Island: green, yellow, red).
pub const MATERIAL_FLAG_TRAFFIC_GLOW: u32 = 0x2000_0000;
/// GPU material flag: block material TMVS RoadSheenFix damps (`renderer::road_sheen_flags`): its fresnel table.
pub const MATERIAL_FLAG_ROAD_SHEEN: u32 = 0x1000_0000;
/// GPU material flag: ... and its reflection cube's horizon (DefaultCubeReflectSoft).
pub const MATERIAL_FLAG_ROAD_HORIZON: u32 = 0x0800_0000;
/// Own shapes only: the vertex colours carry the opacity.
pub const MATERIAL_FLAG_VERTEX_ALPHA: u32 = 0x0400_0000;
/// GPU material flag: cut-out whose edges are blended (`MaterialDesc::blends_edges`).
pub const MATERIAL_FLAG_BLEND_EDGES: u32 = 0x0200_0000;
/// GPU material flag: `TLight … NoLightV` block shader (`MaterialDesc::no_ambient`), lit by its own `Lighting` map alone.
pub const MATERIAL_FLAG_NO_AMBIENT: u32 = 0x0100_0000;

/// Sky dome materials whose colour comes from the gradient (`Sky\Media\Material\SkyDay`, shader
/// `SkyDayPC2`: `TcGradientV = Position * GbxVPositionToTexCoord0`).
pub fn material_flags(source_path: &str) -> u32 {
    let l = source_path.to_ascii_lowercase().replace('/', "\\");
    let stem = l.rsplit('\\').next().unwrap_or("");
    if l.contains("sky\\media\\material\\") && stem.starts_with("sky") {
        MATERIAL_FLAG_SKY_GRADIENT
    } else if stem.starts_with("stadiumstartsignglow") {
        MATERIAL_FLAG_START_GLOW
    } else {
        0
    }
}

impl Default for Environment {
    fn default() -> Self {
        Self::stadium_day()
    }
}
