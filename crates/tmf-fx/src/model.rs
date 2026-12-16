//! Particle models (`*.ParticleModel.Gbx`, class `CMotionParticleEmitterModel`): a list of
//! particle types (`CMotionParticleType`), each one emitter definition.
//!
//! The chunks are parsed by `tmf_gbx::archive` (module `particle`); this module turns the field
//! dump into typed definitions. Enum values follow the original's name tables.

use tmf_gbx::archive::{Archive, NodeDump, NodeRef, Value, open_verified};
use tmf_pak::PackSet;

use crate::curve::{ColorGradient, Envelope};

/// Every particle model of the vehicles, as referenced by the vehicle structs
/// (`Vehicles\VehicleStructs\{StadiumCar,TmCars,TmCarsSunrise}.VehicleStruct.Gbx`).
pub const VEHICLE_MODELS: [&str; 9] = [
    r"Vehicles\MotionParticleEmitterModel\AsphaltSmoke.ParticleModel.Gbx",
    r"Vehicles\MotionParticleEmitterModel\AsphaltMarks.ParticleModel.Gbx",
    r"Vehicles\MotionParticleEmitterModel\DirtSmoke.ParticleModel.Gbx",
    r"Vehicles\MotionParticleEmitterModel\DirtSmokeHigh.ParticleModel.Gbx",
    r"Vehicles\MotionParticleEmitterModel\DirtMarks.ParticleModel.Gbx",
    r"Vehicles\MotionParticleEmitterModel\GrassMark.ParticleModel.Gbx",
    r"Vehicles\MotionParticleEmitterModel\WaterSplash.ParticleModel.Gbx",
    r"Vehicles\MotionParticleEmitterModel\WaterSplash3.ParticleModel.Gbx",
    r"Vehicles\MotionParticleEmitterModel\LightTrail.ParticleModel.Gbx",
];

#[derive(Debug)]
pub enum ModelError {
    Gbx(tmf_gbx::Error),
    Format(String),
}

impl std::error::Error for ModelError {}

impl std::fmt::Display for ModelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ModelError::Gbx(e) => write!(f, "{e}"),
            ModelError::Format(m) => write!(f, "particle model: {m}"),
        }
    }
}

impl From<tmf_gbx::Error> for ModelError {
    fn from(e: tmf_gbx::Error) -> Self {
        ModelError::Gbx(e)
    }
}

/// `ParticleType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParticleKind {
    /// Independent sprites, drawn by [`StandardRenderMode`].
    Standard,
    /// Particles linked to their predecessor: ribbons (marks, light trails) or splash sheets.
    MultiState,
    OneParticle,
}

/// `StandardRenderMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandardRenderMode {
    QuadCamera,
    WaterSplash,
    QuadSpeed,
    LinesSpeedCamera,
}

/// `MultiStateRenderMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MultiStateRenderMode {
    LineNormal,
    LineWideWorld,
    LineWideScreen,
    /// Quad strip between consecutive particles, across the emitter's x axis (wheel marks).
    QuadCenterLeft,
    QuadUp,
    WaterSplash,
    LightTrail,
    GrassMarks,
}

/// `BirthStepType`: when an active emitter spawns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BirthStep {
    /// Every `birth_period` seconds (20 ms if zero), positions interpolated along the path.
    FixedPeriod,
    /// One particle once the emitter moved more than `birth_min_dist` since the last one.
    MinDist,
    /// One particle per update.
    Active,
    /// `splash_part_count` particles thrown radially (event).
    Splash,
    /// Evenly every `birth_min_dist` metres along the path.
    FixedDist,
    /// `splash_part_count` particles at once (event).
    SplashSimple,
}

/// `BirthPosType`: start position in emitter space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BirthPos {
    Fixed,
    RandomInZone,
    ScaleZone,
    RandomInEllipsoid,
    RandomOnCircleXY,
}

/// `TextureAtlas`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Atlas {
    None,
    Fixed,
    Random,
}

/// `ColorGradientUse`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GradientUse {
    /// A random point of the gradient, fixed for the particle's life.
    RandomConstantColor,
    ColorOverLife,
}

/// One `CMotionParticleType`. Angles in degrees as stored, times in seconds, distances in metres.
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleType {
    pub name: Option<String>,
    /// Material (or, without one, shader) path, as declared in the model file.
    pub material: Option<String>,
    /// The same path resolved against the model file (plain pack path).
    pub material_path: Option<String>,
    pub kind: ParticleKind,
    pub standard_render_mode: StandardRenderMode,
    pub multi_state_render_mode: MultiStateRenderMode,
    pub ratio_xy: f32,
    /// Pivot of the quad in quad space (−1…1 per axis): (0, −1) puts the particle position at
    /// the bottom edge.
    pub ref_pos: [f32; 2],
    pub pitch: f32,
    pub pitch_variation: f32,
    pub yaw: f32,
    pub yaw_variation: f32,
    pub roll: f32,
    pub roll_variation: f32,
    pub color_gradient: ColorGradient,
    pub gradient_use: GradientUse,
    pub color_modulate_with_transparency: bool,
    pub color_use_intensity: bool,
    pub max_particle_count: u32,
    pub birth_step: BirthStep,
    pub birth_period: f32,
    pub birth_min_dist: f32,
    pub birth_pos_type: BirthPos,
    pub birth_pos: [f32; 3],
    pub life: f32,
    pub life_variation: f32,
    pub size: f32,
    pub size_variation: f32,
    pub size_use_intensity: bool,
    pub size_use_emission_zone: bool,
    pub size_emission_zone_scale: f32,
    pub size_over_life: Envelope,
    pub size_use_size_x: bool,
    pub size_x_over_life: Envelope,
    pub size_speed_scale: f32,
    pub velocity: f32,
    pub velocity_variation: f32,
    /// Vertical acceleration in m/s² (positive = up).
    pub weight: f32,
    pub weight_variation: f32,
    /// rad/s.
    pub roll_speed: f32,
    pub roll_speed_variation: f32,
    pub transparency: f32,
    pub transparency_variation: f32,
    pub transparency_use_intensity: bool,
    pub transparency_over_life: Envelope,
    /// Linear drag coefficient (1/s).
    pub fluid_friction: f32,
    pub fluid_friction_variation: f32,
    pub fluid_friction_use_intensity: bool,
    pub fluid_friction_intensity_base: f32,
    /// Maps the emitter intensity (0…1) to the particle intensity.
    pub intensity_filter: Envelope,
    pub atlas: Atlas,
    pub atlas_dim: [u32; 2],
    pub atlas_fixed_index: u32,
    /// Texture repeat along a ribbon per metre.
    pub u_scale_dist: f32,
    pub v_scale_dist: f32,
    /// Squared camera distance beyond which the emitter does not spawn.
    pub view_dist2_max: f32,
    pub sort_sprites: bool,
    pub splash: Splash,
    pub use_game_timer: bool,
}

/// `Splash*` fields (chunk 0x013).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Splash {
    pub part_count: u32,
    pub radius: f32,
    pub radius_variation: f32,
    /// Degrees above the horizontal.
    pub speed_angle_y: f32,
    pub speed_angle_variation: f32,
    pub speed_center_scale_min: f32,
    pub speed_center_scale_max: f32,
    pub velocity: f32,
    pub velocity_variation: f32,
}

/// A loaded `.ParticleModel.Gbx`.
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleModel {
    pub path: String,
    pub types: Vec<ParticleType>,
}

impl ParticleModel {
    /// Loads a model from the packs (plain path).
    pub fn load(packs: &PackSet, path: &str) -> Result<Self, ModelError> {
        let (_, a) = open_verified(packs, path)?;
        Self::from_archive(&a, path)
    }

    pub fn from_archive(a: &Archive, path: &str) -> Result<Self, ModelError> {
        let root = a.root().ok_or_else(|| ModelError::Format("no root node".into()))?;
        if root.class_id != 0x0805_b000 {
            return Err(ModelError::Format(format!("{path}: class {:08x}", root.class_id)));
        }
        let list = root
            .field("particle_types")
            .and_then(Value::as_list)
            .ok_or_else(|| ModelError::Format(format!("{path}: no particle types")))?;
        let mut types = Vec::new();
        for v in list {
            let node = node_of(a, v).ok_or_else(|| ModelError::Format(format!("{path}: particle type not inline")))?;
            types.push(read_type(a, node, path)?);
        }
        Ok(Self {
            path: path.to_string(),
            types,
        })
    }

    /// Short name (file stem without `.ParticleModel.Gbx`).
    pub fn short_name(&self) -> &str {
        let file = self.path.rsplit(['\\', '/']).next().unwrap_or(&self.path);
        file.split('.').next().unwrap_or(file)
    }
}

pub(crate) fn node_of<'a>(a: &'a Archive, v: &Value) -> Option<&'a NodeDump> {
    match v.as_node()? {
        NodeRef::Inline(i) | NodeRef::Backref(i) | NodeRef::Embedded(i) => a.nodes.get(&i),
        _ => None,
    }
}

pub(crate) struct Fields<'a> {
    pub(crate) a: &'a Archive,
    pub(crate) n: &'a NodeDump,
    pub(crate) path: &'a str,
}

impl Fields<'_> {
    pub(crate) fn v(&self, name: &str) -> Result<&Value, ModelError> {
        self.n
            .field(name)
            .ok_or_else(|| ModelError::Format(format!("{}: field {name} missing", self.path)))
    }
    pub(crate) fn f(&self, name: &str) -> Result<f32, ModelError> {
        self.v(name)?
            .as_f32()
            .ok_or_else(|| ModelError::Format(format!("{}: {name} is not a float", self.path)))
    }
    pub(crate) fn u(&self, name: &str) -> Result<u32, ModelError> {
        self.v(name)?
            .as_u32()
            .ok_or_else(|| ModelError::Format(format!("{}: {name} is not an integer", self.path)))
    }
    pub(crate) fn b(&self, name: &str) -> Result<bool, ModelError> {
        Ok(self.u(name)? != 0)
    }
    pub(crate) fn floats<const N: usize>(&self, name: &str) -> Result<[f32; N], ModelError> {
        self.v(name)?
            .as_floats()
            .and_then(|s| s.try_into().ok())
            .ok_or_else(|| ModelError::Format(format!("{}: {name} is not {N} floats", self.path)))
    }
    fn envelope(&self, name: &str) -> Result<Envelope, ModelError> {
        let Some(n) = node_of(self.a, self.v(name)?) else {
            return Ok(Envelope::ONE);
        };
        let g = Fields { n, ..*self };
        let values = g.floats::<4>("key_values")?;
        Ok(Envelope {
            values,
            pos1: g.f("key_pos1")?,
            pos2: g.f("key_pos2")?,
            frequency: g.f("frequency")?,
            amplitude: g.f("amplitude")?,
            mod_func: g.u("mod_func")?,
        })
    }
    fn gradient(&self, name: &str) -> Result<ColorGradient, ModelError> {
        let Some(n) = node_of(self.a, self.v(name)?) else {
            return Ok(ColorGradient::WHITE);
        };
        let g = Fields { n, ..*self };
        let c = g.floats::<12>("key_colors")?;
        Ok(ColorGradient {
            colors: [0, 1, 2, 3].map(|i| [c[i * 3], c[i * 3 + 1], c[i * 3 + 2]]),
            pos1: g.f("key_pos1")?,
            pos2: g.f("key_pos2")?,
        })
    }
    pub(crate) fn ext_path(&self, name: &str) -> Option<(String, Option<String>)> {
        let NodeRef::External(i) = self.n.field(name)?.as_node()? else {
            return None;
        };
        Some((self.a.external_path(i)?, self.a.ref_path(self.path, i)))
    }
}

fn enum_of<T: Copy>(table: &[T], v: u32, what: &str, path: &str) -> Result<T, ModelError> {
    table
        .get(v as usize)
        .copied()
        .ok_or_else(|| ModelError::Format(format!("{path}: {what} {v} unknown")))
}

fn read_type(a: &Archive, n: &NodeDump, path: &str) -> Result<ParticleType, ModelError> {
    use MultiStateRenderMode as M;
    let x = Fields { a, n, path };
    let (material, material_path) = match x.ext_path("material").or_else(|| x.ext_path("shader")) {
        Some((m, p)) => (Some(m), p),
        None => (None, None),
    };
    let splash = if n.field("splash_part_count").is_some() {
        Splash {
            part_count: x.u("splash_part_count")?,
            radius: x.f("splash_radius")?,
            radius_variation: x.f("splash_radius_variation")?,
            speed_angle_y: x.f("splash_speed_angle_y")?,
            speed_angle_variation: x.f("splash_speed_angle_variation")?,
            speed_center_scale_min: x.f("splash_speed_center_scale_min").unwrap_or(0.0),
            speed_center_scale_max: x.f("splash_speed_center_scale_max").unwrap_or(0.0),
            velocity: x.f("splash_velocity")?,
            velocity_variation: x.f("splash_velocity_variation")?,
        }
    } else {
        Splash::default()
    };
    Ok(ParticleType {
        name: n.field("name").and_then(Value::as_str).map(str::to_string),
        material,
        material_path,
        kind: enum_of(
            &[ParticleKind::Standard, ParticleKind::MultiState, ParticleKind::OneParticle],
            x.u("particle_type")?,
            "particle type",
            path,
        )?,
        standard_render_mode: enum_of(
            &[
                StandardRenderMode::QuadCamera,
                StandardRenderMode::WaterSplash,
                StandardRenderMode::QuadSpeed,
                StandardRenderMode::LinesSpeedCamera,
            ],
            x.u("standard_render_mode")?,
            "standard render mode",
            path,
        )?,
        multi_state_render_mode: enum_of(
            &[
                M::LineNormal,
                M::LineWideWorld,
                M::LineWideScreen,
                M::QuadCenterLeft,
                M::QuadUp,
                M::WaterSplash,
                M::LightTrail,
                M::GrassMarks,
            ],
            x.u("multi_state_render_mode")?,
            "multi-state render mode",
            path,
        )?,
        ratio_xy: x.f("ratio_xy")?,
        ref_pos: x.floats::<2>("ref_pos")?,
        pitch: x.f("pitch")?,
        pitch_variation: x.f("pitch_variation")?,
        yaw: x.f("yaw")?,
        yaw_variation: x.f("yaw_variation")?,
        roll: x.f("roll").unwrap_or(0.0),
        roll_variation: x.f("roll_variation").unwrap_or(0.0),
        color_gradient: x.gradient("color_gradient")?,
        gradient_use: enum_of(
            &[GradientUse::RandomConstantColor, GradientUse::ColorOverLife],
            x.u("color_gradient_use")?,
            "gradient use",
            path,
        )?,
        color_modulate_with_transparency: x.b("color_modulate_with_transparency")?,
        color_use_intensity: x.b("color_use_intensity").unwrap_or(false),
        max_particle_count: x.u("max_particle_count")?,
        birth_step: enum_of(
            &[
                BirthStep::FixedPeriod,
                BirthStep::MinDist,
                BirthStep::Active,
                BirthStep::Splash,
                BirthStep::FixedDist,
                BirthStep::SplashSimple,
            ],
            x.u("birth_step_type")?,
            "birth step",
            path,
        )?,
        birth_period: x.f("birth_period")?,
        birth_min_dist: x.f("birth_min_dist")?,
        birth_pos_type: enum_of(
            &[
                BirthPos::Fixed,
                BirthPos::RandomInZone,
                BirthPos::ScaleZone,
                BirthPos::RandomInEllipsoid,
                BirthPos::RandomOnCircleXY,
            ],
            x.u("birth_pos_type").unwrap_or(0),
            "birth position type",
            path,
        )?,
        birth_pos: x.floats::<3>("birth_pos").unwrap_or([0.0; 3]),
        life: x.f("life")?,
        life_variation: x.f("life_variation")?,
        size: x.f("size")?,
        size_variation: x.f("size_variation")?,
        size_use_intensity: x.b("size_use_intensity").unwrap_or(false),
        size_use_emission_zone: x.b("size_use_emission_zone")?,
        size_emission_zone_scale: x.f("size_emission_zone_scale").unwrap_or(1.0),
        size_over_life: x.envelope("size_over_life")?,
        size_use_size_x: x.b("size_use_size_x")?,
        size_x_over_life: x.envelope("size_x_over_life")?,
        size_speed_scale: x.f("size_speed_scale").unwrap_or(1.0),
        velocity: x.f("velocity")?,
        velocity_variation: x.f("velocity_variation")?,
        weight: x.f("weight")?,
        weight_variation: x.f("weight_variation")?,
        roll_speed: x.f("roll_speed")?,
        roll_speed_variation: x.f("roll_speed_variation")?,
        transparency: x.f("transparency")?,
        transparency_variation: x.f("transparency_variation")?,
        transparency_use_intensity: x.b("transparency_use_intensity").unwrap_or(false),
        transparency_over_life: x.envelope("transparency_over_life")?,
        fluid_friction: x.f("fluid_friction")?,
        fluid_friction_variation: x.f("fluid_friction_variation")?,
        fluid_friction_use_intensity: x.b("fluid_friction_use_intensity").unwrap_or(false),
        fluid_friction_intensity_base: x.f("fluid_friction_intensity_base").unwrap_or(0.0),
        intensity_filter: if n.field("intensity_filter").is_some() {
            x.envelope("intensity_filter")?
        } else {
            Envelope {
                values: [0.0, 0.2, 0.8, 1.0],
                ..Envelope::ONE
            }
        },
        atlas: enum_of(
            &[Atlas::None, Atlas::Fixed, Atlas::Random],
            x.u("texture_atlas").unwrap_or(0),
            "texture atlas",
            path,
        )?,
        atlas_dim: [
            x.u("texture_atlas_dim_x").unwrap_or(1).max(1),
            x.u("texture_atlas_dim_y").unwrap_or(1).max(1),
        ],
        atlas_fixed_index: x.u("texture_atlas_fixed_index").unwrap_or(0),
        u_scale_dist: x.f("u_scale_dist")?,
        v_scale_dist: x.f("v_scale_dist")?,
        view_dist2_max: x.f("view_dist2_max").unwrap_or(f32::MAX),
        sort_sprites: x.b("sort_sprites").unwrap_or(false),
        splash,
        use_game_timer: x.b("use_game_timer_else_human").unwrap_or(true),
    })
}

/// Follows the references of a material or shader file (material → shader → texture, at most
/// three levels) to the first `CPlugBitmap` (`*.Texture.Gbx`). Returns its plain pack path.
pub fn resolve_texture(packs: &PackSet, material_path: &str) -> Option<String> {
    resolve_textures(packs, material_path).into_iter().next()
}

/// Every `CPlugBitmap` a material or shader reaches, depth-first in declaration order.
pub fn resolve_textures(packs: &PackSet, material_path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut queue = vec![(material_path.to_string(), 0)];
    let mut seen = Vec::new();
    while let Some((p, depth)) = queue.pop() {
        if seen.contains(&p) {
            continue;
        }
        seen.push(p.clone());
        if p.to_ascii_lowercase().ends_with(".texture.gbx") {
            out.push(p);
            continue;
        }
        if depth > 3 {
            continue;
        }
        let Some(r) = packs.resolve(&p) else { continue };
        let Ok(stream) = packs.open_stream_ref(r) else { continue };
        let a = tmf_gbx::archive::read_archive(stream);
        let mut next: Vec<String> = a.refs.refs.iter().filter_map(|e| a.refs.resolve(&p, e)).collect();
        next.reverse();
        queue.extend(next.into_iter().map(|n| (n, depth + 1)));
    }
    out
}

/// Texture of one particle type plus a constant factor for its vertex colour.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeTexture {
    pub path: Option<String>,
    pub tint: [f32; 4],
}

impl Default for TypeTexture {
    fn default() -> Self {
        Self { path: None, tint: [1.0; 4] }
    }
}

/// Ground marks (`GrassMarkGround`, shader `GrassMarkGroundPC3`) are `Intens * BlendXZ * 2`: the
/// first bitmap is a white shape mask, the second a planar ground tile. The tile is folded into
/// a constant tint (its mean colour), since the ribbon has no planar second sampler.
pub fn resolve_type_texture(packs: &PackSet, material_path: &str) -> TypeTexture {
    let all = resolve_textures(packs, material_path);
    let mut t = TypeTexture { path: all.first().cloned(), tint: [1.0; 4] };
    let is_mask = all.first().is_some_and(|p| p.to_ascii_lowercase().contains("intens"));
    if is_mask && let Some(m) = all.get(1).and_then(|p| bitmap_mean(packs, p)) {
        t.tint = [(m[0] * 2.0).min(1.0), (m[1] * 2.0).min(1.0), (m[2] * 2.0).min(1.0), m[3]];
    }
    t
}

/// Mean RGBA (0..1) of a bitmap, taken from its smallest mip level.
pub fn bitmap_mean(packs: &PackSet, texture_path: &str) -> Option<[f32; 4]> {
    let img = tmf_gbx::load_bitmap(packs, texture_path).ok()?;
    if img.cube {
        return None;
    }
    let level = img.mips.last()?;
    let mut sum = [0.0f64; 4];
    let mut n = 0.0f64;
    let mut add = |px: [u8; 4]| {
        for (s, v) in sum.iter_mut().zip(px) {
            *s += f64::from(v);
        }
        n += 1.0;
    };
    match img.format {
        tmf_gbx::Format::Rgba8 => level.as_chunks::<4>().0.iter().for_each(|c| add(*c)),
        tmf_gbx::Format::Bc1 => level.as_chunks::<8>().0.iter().for_each(|b| bc_color(b, None, &mut add)),
        tmf_gbx::Format::Bc2 => level.as_chunks::<16>().0.iter().for_each(|b| {
            let alpha: [u8; 16] = std::array::from_fn(|i| ((b[i / 2] >> (4 * (i % 2))) & 0xF) * 17);
            bc_color(&b[8..], Some(alpha), &mut add)
        }),
        tmf_gbx::Format::Bc3 => level.as_chunks::<16>().0.iter().for_each(|b| bc_color(&b[8..], Some(bc3_alpha(b)), &mut add)),
        _ => return None,
    }
    (n > 0.0).then(|| sum.map(|s| (s / n / 255.0) as f32))
}

fn rgb565(c: u16) -> [f32; 3] {
    [f32::from((c >> 11) & 31) * 255.0 / 31.0, f32::from((c >> 5) & 63) * 255.0 / 63.0, f32::from(c & 31) * 255.0 / 31.0]
}

/// Decodes the colour half of a BC1/2/3 block; `alpha` replaces BC1's 1-bit alpha.
fn bc_color(b: &[u8], alpha: Option<[u8; 16]>, out: &mut impl FnMut([u8; 4])) {
    let (c0, c1) = (u16::from_le_bytes([b[0], b[1]]), u16::from_le_bytes([b[2], b[3]]));
    let (e0, e1) = (rgb565(c0), rgb565(c1));
    let mix = |w0: f32, w1: f32| -> [f32; 3] { std::array::from_fn(|k| (e0[k] * w0 + e1[k] * w1) / (w0 + w1)) };
    let four = alpha.is_some() || c0 > c1;
    let pal = if four { [e0, e1, mix(2.0, 1.0), mix(1.0, 2.0)] } else { [e0, e1, mix(1.0, 1.0), [0.0; 3]] };
    let bits = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    for i in 0..16 {
        let idx = ((bits >> (2 * i)) & 3) as usize;
        let a = match alpha {
            Some(a) => a[i],
            None if !four && idx == 3 => 0,
            None => 255,
        };
        let c = pal[idx];
        out([c[0] as u8, c[1] as u8, c[2] as u8, a]);
    }
}

fn bc3_alpha(b: &[u8]) -> [u8; 16] {
    let (a0, a1) = (f32::from(b[0]), f32::from(b[1]));
    let pal: [f32; 8] = if b[0] > b[1] {
        std::array::from_fn(|i| match i {
            0 => a0,
            1 => a1,
            _ => (a0 * (8 - i) as f32 + a1 * (i - 1) as f32) / 7.0,
        })
    } else {
        std::array::from_fn(|i| match i {
            0 => a0,
            1 => a1,
            6 => 0.0,
            7 => 255.0,
            _ => (a0 * (6 - i) as f32 + a1 * (i - 1) as f32) / 5.0,
        })
    };
    let bits = u64::from_le_bytes([b[2], b[3], b[4], b[5], b[6], b[7], 0, 0]);
    std::array::from_fn(|i| pal[((bits >> (3 * i)) & 7) as usize] as u8)
}
