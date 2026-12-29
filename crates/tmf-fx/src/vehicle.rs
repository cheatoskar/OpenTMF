//! Car effects: which particle model runs where and when, driven by the physics state.
//!
//! The table comes from the vehicle struct (`Vehicles\VehicleStructs\*.VehicleStruct.Gbx`, class
//! `CSceneVehicleStruct`, chunk 0x0a039014): a list of `CSceneVehicleEmitter`s, each with a kind,
//! three models (one per particle quality), the wheel or light it sits at, a surface group, flags,
//! a local frame and 14 reals for intensity and emit speed. [`EmitterTable::stand_in`] holds the
//! same values typed in, for when the file cannot be read.
//!
//! Runtime behaviour as observed in the original (described, not ported):
//! a wheel emitter runs while the wheel's surface is in its group and, if `needs_skid`, this very wheel
//! slides or the car does a burnout (analysis of the original executable). With `(a, b)` = the car-local x and z ground speed:
//! `intensity = i0 + i1·|a| + i3·|b| + (1 if i4 ≠ 0 in a burnout)` and
//! `emit speed = s0..2 + (s3·a, 0, s5·b) + burnout·(s6·a, 0, s8·b)` in car space.

use tmf_gbx::archive::{Archive, Value, open_verified};
use tmf_pak::PackSet;

use crate::math::{self, M3, V3, add, dot, len, mat_mul, mat_vec, quat_to_m3, scale};
use crate::model::{Fields, ModelError, ParticleModel, TypeTexture, node_of, resolve_type_texture};
use crate::output::{FxCamera, FxFrame};
use crate::sim::{EmitParams, EmitterId, ParticleSystem};

/// Which vehicle struct the car uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VehicleStruct {
    /// `StadiumCar.VehicleStruct.Gbx` (Stadium).
    StadiumCar,
    /// `TmCars.VehicleStruct.Gbx` (Alpine, Rally, Speed).
    TmCars,
    /// `TmCarsSunrise.VehicleStruct.Gbx` (Bay, Coast, Island).
    TmCarsSunrise,
}

impl VehicleStruct {
    /// From the collection / environment name (`Stadium`, `Alpine`/`Snow`, `Rally`, `Speed`/`Desert`,
    /// `Bay`, `Coast`, `Island`).
    pub fn for_environment(env: &str) -> Self {
        match env.to_ascii_lowercase().as_str() {
            "stadium" => Self::StadiumCar,
            "bay" | "coast" | "island" => Self::TmCarsSunrise,
            _ => Self::TmCars,
        }
    }

    pub fn path(self) -> &'static str {
        match self {
            Self::StadiumCar => r"Vehicles\VehicleStructs\StadiumCar.VehicleStruct.Gbx",
            Self::TmCars => r"Vehicles\VehicleStructs\TmCars.VehicleStruct.Gbx",
            Self::TmCarsSunrise => r"Vehicles\VehicleStructs\TmCarsSunrise.VehicleStruct.Gbx",
        }
    }
}

/// `ESceneVehicleParticleQuality`: index into [`EmitterDef::models`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    Low = 0,
    Medium = 1,
    High = 2,
}

/// `CSceneVehicleEmitter` kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmitterKind {
    /// 0: at a wheel or the car body (marks, smoke, dirt).
    Wheel,
    /// 1: never emits.
    Off,
    /// 2: while the car drives through water (WaterSplash).
    Water,
    /// 3: once when the car hits the water (WaterSplash3, `Splash` birth).
    WaterEntry,
    /// 4: at a light while the lights are on (LightTrail).
    Light,
}

/// One `CSceneVehicleEmitter`.
#[derive(Debug, Clone, PartialEq)]
pub struct EmitterDef {
    pub kind: EmitterKind,
    /// Plain model paths per [`Quality`]; `None` = no effect at that level.
    pub models: [Option<String>; 3],
    pub wheel: Option<usize>,
    /// Index into the struct's first-LOD light list.
    pub light: Option<usize>,
    /// Surface ids (`EPlugSurfaceMaterialId`) the wheel must be on; `None` = any.
    pub surfaces: Option<Vec<u16>>,
    /// Only while the wheel slides, or in a burnout.
    pub needs_skid: bool,
    /// Only while all four wheels slide, or in a burnout (chunk 0x005).
    pub needs_sliding: bool,
    /// Frame follows the car (else world-fixed: water).
    pub move_with_car: bool,
    /// Turn +Z into the wheel's direction of travel (marks).
    pub align_to_speed: bool,
    /// Local frame relative to the wheel contact (or car origin): rotation, translation.
    pub loc_rot: M3,
    pub loc_pos: V3,
    pub intensity: [f32; 5],
    pub speed: [f32; 9],
}

/// The emitter list of one vehicle struct.
#[derive(Debug, Clone, PartialEq)]
pub struct EmitterTable {
    pub path: String,
    pub emitters: Vec<EmitterDef>,
    /// First-LOD light part names (`1RRLight`, …).
    pub lights: Vec<String>,
    /// False for [`EmitterTable::stand_in`].
    pub from_file: bool,
}

const MODEL_DIR: &str = r"Vehicles\MotionParticleEmitterModel\";

fn opt_index(v: u32) -> Option<usize> {
    (v != u32::MAX).then_some(v as usize)
}

/// Row-major 3×3 then translation (GBX `Iso4`) → column matrix and position.
fn iso4(f: [f32; 12]) -> (M3, V3) {
    ([[f[0], f[3], f[6]], [f[1], f[4], f[7]], [f[2], f[5], f[8]]], [f[9], f[10], f[11]])
}

impl EmitterTable {
    pub fn load(packs: &PackSet, vehicle: VehicleStruct) -> Result<Self, ModelError> {
        let (_, a) = open_verified(packs, vehicle.path())?;
        Self::from_archive(&a, vehicle.path())
    }

    /// The file's table, or [`Self::stand_in`] with the error when it cannot be read.
    pub fn load_or_stand_in(packs: &PackSet, vehicle: VehicleStruct) -> (Self, Option<ModelError>) {
        match Self::load(packs, vehicle) {
            Ok(t) => (t, None),
            Err(e) => (Self::stand_in(vehicle), Some(e)),
        }
    }

    pub fn from_archive(a: &Archive, path: &str) -> Result<Self, ModelError> {
        let fmt = |m: &str| ModelError::Format(format!("{path}: {m}"));
        let root = a.root().ok_or_else(|| fmt("no root node"))?;
        if root.class_id != 0x0a03_9000 {
            return Err(fmt(&format!("class {:08x}", root.class_id)));
        }
        let mut groups = Vec::new();
        for v in root.field("material_groups").and_then(Value::as_list).unwrap_or_default() {
            let n = node_of(a, v).ok_or_else(|| fmt("material group not inline"))?;
            let ids = n
                .field("surface_ids")
                .and_then(Value::as_list)
                .unwrap_or_default()
                .iter()
                .filter_map(|s| s.as_struct()?.iter().find(|f| f.name == "surface_id")?.value.as_u32())
                .map(|x| x as u16)
                .collect::<Vec<_>>();
            groups.push(ids);
        }
        let lights = root
            .field("lights")
            .and_then(Value::as_list)
            .and_then(|l| l.first())
            .and_then(Value::as_struct)
            .and_then(|s| s.iter().find(|f| f.name == "items"))
            .and_then(|f| f.value.as_list())
            .unwrap_or_default()
            .iter()
            .filter_map(|it| it.as_struct()?.iter().find(|f| f.name == "light")?.value.as_str().map(str::to_string))
            .collect();
        let list = root.field("emitters").and_then(Value::as_list).ok_or_else(|| fmt("no emitters"))?;
        let mut emitters = Vec::new();
        for v in list {
            let n = node_of(a, v).ok_or_else(|| fmt("emitter not inline"))?;
            let g = Fields { a, n, path };
            let kind = match g.u("kind")? {
                0 => EmitterKind::Wheel,
                1 => EmitterKind::Off,
                2 => EmitterKind::Water,
                3 => EmitterKind::WaterEntry,
                4 => EmitterKind::Light,
                k => return Err(fmt(&format!("emitter kind {k}"))),
            };
            let models = ["model_low", "model_medium", "model_high"].map(|m| g.ext_path(m).and_then(|(_, plain)| plain));
            let (loc_rot, loc_pos) = iso4(g.floats::<12>("loc")?);
            let group = opt_index(g.u("material_group")?);
            let surfaces = match group {
                Some(i) => Some(groups.get(i).cloned().ok_or_else(|| fmt(&format!("material group {i}")))?),
                None => None,
            };
            emitters.push(EmitterDef {
                kind,
                models,
                wheel: opt_index(g.u("wheel")?),
                light: opt_index(g.u("light")?),
                surfaces,
                needs_skid: g.b("needs_contact")?,
                needs_sliding: n.field("needs_sliding").and_then(Value::as_u32).is_some_and(|x| x != 0),
                move_with_car: g.b("move_with_car")?,
                align_to_speed: n.field("align_to_speed").and_then(Value::as_u32).is_some_and(|x| x != 0),
                loc_rot,
                loc_pos,
                intensity: g.floats::<5>("intensity")?,
                speed: g.floats::<9>("speed")?,
            });
        }
        Ok(Self {
            path: path.to_string(),
            emitters,
            lights,
            from_file: true,
        })
    }

    /// The installed files' values, typed in (game version 2011-01-28).
    pub fn stand_in(vehicle: VehicleStruct) -> Self {
        let m = |name: &str| Some(format!("{MODEL_DIR}{name}.ParticleModel.Gbx"));
        let road: Vec<u16> = if vehicle == VehicleStruct::StadiumCar { vec![0, 7, 27, 16] } else { vec![0, 7, 27, 16, 1, 19] };
        let base = EmitterDef {
            kind: EmitterKind::Wheel,
            models: [None, None, None],
            wheel: None,
            light: None,
            surfaces: None,
            needs_skid: false,
            needs_sliding: false,
            move_with_car: true,
            align_to_speed: false,
            loc_rot: math::IDENTITY,
            loc_pos: [0.0; 3],
            intensity: [1.0, 0.0, 0.0, 0.0, 0.0],
            speed: [0.0; 9],
        };
        let stadium = vehicle == VehicleStruct::StadiumCar;
        let mut v = Vec::new();
        for w in 0..4 {
            v.push(EmitterDef {
                models: [m("AsphaltMarks"), m("AsphaltMarks"), m("AsphaltMarks")],
                wheel: Some(w),
                surfaces: Some(road.clone()),
                needs_skid: true,
                needs_sliding: vehicle == VehicleStruct::TmCarsSunrise,
                align_to_speed: true,
                loc_pos: [0.0, if stadium { 0.04 } else { 0.02 }, 0.0],
                ..base.clone()
            });
        }
        if !stadium {
            for l in 0..2 {
                v.push(EmitterDef {
                    kind: EmitterKind::Light,
                    models: [m("LightTrail"), m("LightTrail"), m("LightTrail")],
                    light: Some(l),
                    ..base.clone()
                });
            }
        }
        for w in [2, 3] {
            v.push(EmitterDef {
                models: [None, m("AsphaltSmoke"), m("AsphaltSmoke")],
                wheel: Some(w),
                surfaces: Some(road.clone()),
                needs_skid: true,
                loc_pos: [0.0, if stadium { 0.02 } else { 0.0 }, 0.0],
                ..base.clone()
            });
        }
        if stadium {
            for w in 0..4 {
                v.push(EmitterDef {
                    models: [None, m("GrassMark"), m("GrassMark")],
                    wheel: Some(w),
                    surfaces: Some(vec![2]),
                    loc_pos: [0.0, 0.05, 0.0],
                    ..base.clone()
                });
            }
            for w in 0..4 {
                v.push(EmitterDef {
                    models: [m("DirtMarks"), m("DirtMarks"), m("DirtMarks")],
                    wheel: Some(w),
                    surfaces: Some(vec![6]),
                    align_to_speed: true,
                    loc_pos: [0.0, 0.03, 0.0],
                    ..base.clone()
                });
            }
            for w in [2, 3, 1, 0] {
                // Spray outwards: right wheels (FR, RR: −x) yaw −1.6 rad, left ones +1.6.
                let yaw: f32 = if w == 1 || w == 2 { -1.6 } else { 1.6 };
                v.push(EmitterDef {
                    models: [None, m("DirtSmoke"), m("DirtSmokeHigh")],
                    wheel: Some(w),
                    surfaces: Some(vec![6]),
                    loc_rot: math::rot_y(yaw),
                    loc_pos: [0.0, 0.02, 0.0],
                    intensity: [0.0, 0.0, 0.0, 0.04, 1.0],
                    speed: [0.0, 0.0, 0.0, 0.5, 0.01, 0.5, 0.5, 0.0, 0.2],
                    ..base.clone()
                });
            }
        }
        v.push(EmitterDef {
            kind: EmitterKind::Water,
            models: [m("WaterSplash"), m("WaterSplash"), m("WaterSplash")],
            move_with_car: false,
            ..base.clone()
        });
        v.push(EmitterDef {
            kind: EmitterKind::WaterEntry,
            models: [m("WaterSplash3"), m("WaterSplash3"), m("WaterSplash3")],
            move_with_car: false,
            ..base
        });
        Self {
            path: vehicle.path().to_string(),
            emitters: v,
            lights: if stadium { Vec::new() } else { vec!["1RRLight".into(), "1RLLight".into()] },
            from_file: false,
        }
    }
}

impl EmitterDef {
    /// Whether a wheel emitter runs: its wheel's ground is in the group, and the sliding it asks for is there.
    pub fn wheel_runs(&self, input: &VehicleInput) -> bool {
        let slides = |w: &WheelInput| w.contact && w.sliding;
        let wheel = self.wheel.and_then(|i| input.wheels.get(i));
        let on_surface = match (wheel, &self.surfaces) {
            (Some(w), Some(list)) => w.contact && list.contains(&w.surface),
            _ => true,
        };
        on_surface
            && (!self.needs_skid || input.burnout || wheel.is_some_and(slides))
            && (!self.needs_sliding || input.burnout || input.wheels.iter().all(slides))
    }
}

/// One wheel as the physics reports it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct WheelInput {
    /// Contact point (bottom of the wheel) in world space.
    pub contact_pos: V3,
    pub contact: bool,
    /// `EPlugSurfaceMaterialId` (FV `wheel_surface`).
    pub surface: u16,
    /// FV `wheel_sliding`.
    pub sliding: bool,
}

/// Car state for one physics tick.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct VehicleInput {
    /// Race time of the tick in ms.
    pub time_ms: i64,
    pub position: V3,
    /// `[x, y, z, w]`.
    pub rotation: [f32; 4],
    pub velocity: V3,
    /// FL, FR, RR, RL (FV order).
    pub wheels: [WheelInput; 4],
    /// `CarState::burnout`.
    pub burnout: bool,
    /// Light-trail emitters run (MediaTracker `Trails`, Stunts master jump; not the mood).
    pub lights_on: bool,
}

const WATER: u16 = 13;
/// Below this speed (m/s) the car does not splash.
const WATER_MIN_SPEED: f32 = 2.0;

/// Loaded models for one emitter table and quality.
pub struct FxModels {
    pub models: Vec<(ParticleModel, Vec<TypeTexture>)>,
    pub errors: Vec<(String, ModelError)>,
}

impl FxModels {
    pub fn load(packs: &PackSet, table: &EmitterTable, quality: Quality) -> Self {
        let mut models: Vec<(ParticleModel, Vec<TypeTexture>)> = Vec::new();
        let mut errors = Vec::new();
        for e in &table.emitters {
            let Some(path) = &e.models[quality as usize] else { continue };
            if models.iter().any(|(m, _)| m.path.eq_ignore_ascii_case(path)) || errors.iter().any(|(p, _)| p == path) {
                continue;
            }
            match ParticleModel::load(packs, path) {
                Ok(m) => {
                    let tex = m
                        .types
                        .iter()
                        .map(|t| t.material_path.as_deref().map(|p| resolve_type_texture(packs, p)).unwrap_or_default())
                        .collect();
                    models.push((m, tex));
                }
                Err(e) => errors.push((path.clone(), e)),
            }
        }
        Self { models, errors }
    }

    pub fn get(&self, path: &str) -> Option<&(ParticleModel, Vec<TypeTexture>)> {
        self.models.iter().find(|(m, _)| m.path.eq_ignore_ascii_case(path))
    }
}

struct Slot {
    def: EmitterDef,
    id: EmitterId,
}

/// The car's particle effects.
pub struct VehicleFx {
    system: ParticleSystem,
    slots: Vec<Slot>,
    was_in_water: bool,
    /// Car-space light positions, by the table's light index.
    pub light_positions: Vec<V3>,
}

/// Rear lights of the TM cars when the car model is not at hand (car space, metres).
pub const DEFAULT_LIGHTS: [V3; 2] = [[-0.62, 0.72, -2.02], [0.62, 0.72, -2.02]];

impl VehicleFx {
    pub fn new(models: &FxModels, table: &EmitterTable, quality: Quality, seed: u64) -> Self {
        let mut system = ParticleSystem::new(seed);
        let mut slots = Vec::new();
        for e in &table.emitters {
            if e.kind == EmitterKind::Off {
                continue;
            }
            let Some((m, tex)) = e.models[quality as usize].as_deref().and_then(|p| models.get(p)) else { continue };
            slots.push(Slot {
                def: e.clone(),
                id: system.add_emitter(m, tex),
            });
        }
        Self {
            system,
            slots,
            was_in_water: false,
            light_positions: DEFAULT_LIGHTS.to_vec(),
        }
    }

    pub fn system(&self) -> &ParticleSystem {
        &self.system
    }

    pub fn emitter_count(&self) -> usize {
        self.slots.len()
    }

    /// Respawn / restart: all particles go.
    pub fn reset(&mut self) {
        self.system.clear();
        self.was_in_water = false;
    }

    /// Feed one physics tick (10 ms steps; ticks must be in order).
    pub fn update(&mut self, input: &VehicleInput) {
        let car = quat_to_m3(input.rotation);
        let local_v = [dot(car[0], input.velocity), dot(car[1], input.velocity), dot(car[2], input.velocity)];
        let (a, b) = (local_v[0], local_v[2]);
        let burnout = if input.burnout { 1.0 } else { 0.0 };
        let in_water: Vec<&WheelInput> = input.wheels.iter().filter(|w| w.contact && w.surface == WATER).collect();
        let entered = !in_water.is_empty() && !self.was_in_water;
        self.was_in_water = !in_water.is_empty();
        let water_pos = (!in_water.is_empty())
            .then(|| scale(in_water.iter().fold([0.0; 3], |s, w| add(s, w.contact_pos)), 1.0 / in_water.len() as f32));
        for s in &self.slots {
            let d = &s.def;
            let wheel = d.wheel.and_then(|i| input.wheels.get(i));
            let active = match d.kind {
                EmitterKind::Off => false,
                EmitterKind::Wheel => d.wheel_runs(input),
                EmitterKind::Water => water_pos.is_some() && len(input.velocity) >= WATER_MIN_SPEED,
                EmitterKind::WaterEntry => false,
                EmitterKind::Light => input.lights_on,
            };
            let i = d.intensity;
            let bonus = if i[4] * burnout != 0.0 { 1.0 } else { 0.0 };
            let intensity = i[0] + i[1] * a.abs() + i[3] * b.abs() + bonus;
            let sp = d.speed;
            let speed_local = [
                sp[0] + sp[3] * a + burnout * sp[6] * a,
                sp[1],
                sp[2] + sp[5] * b + burnout * sp[8] * b,
            ];
            let local_rot = if d.align_to_speed && a * a + b * b > 1e-4 {
                let n = (a * a + b * b).sqrt();
                let (dx, dz) = (a / n, b / n);
                [[dz, 0.0, -dx], [0.0, 1.0, 0.0], [dx, 0.0, dz]]
            } else {
                d.loc_rot
            };
            let (rot, pos) = match d.kind {
                EmitterKind::Water | EmitterKind::WaterEntry => {
                    let p = water_pos.unwrap_or(input.position);
                    (car, add(p, d.loc_pos))
                }
                EmitterKind::Light => {
                    let l = d.light.and_then(|l| self.light_positions.get(l)).copied().unwrap_or([0.0; 3]);
                    (mat_mul(&car, &local_rot), add(input.position, mat_vec(&car, add(l, d.loc_pos))))
                }
                _ => {
                    let base = wheel.map_or(input.position, |w| w.contact_pos);
                    (mat_mul(&car, &local_rot), add(base, mat_vec(&car, d.loc_pos)))
                }
            };
            let params = EmitParams {
                rot,
                pos,
                zone_scale: [1.0; 3],
                speed: mat_vec(&car, speed_local),
                intensity,
                color: [1.0; 3],
            };
            self.system.set_emitter(s.id, active, params);
            if d.kind == EmitterKind::WaterEntry && entered && len(input.velocity) >= WATER_MIN_SPEED {
                self.system.trigger(s.id);
            }
        }
        self.system.update(input.time_ms);
    }

    /// Billboards and ribbons at render time `time_ms` (interpolated frame time).
    pub fn frame(&self, time_ms: f64, camera: &FxCamera) -> FxFrame {
        self.system.frame(time_ms, camera)
    }

    /// See [`ParticleSystem::recycle`].
    pub fn recycle(&self, frame: FxFrame) {
        self.system.recycle(frame);
    }
}

/// `EPlugSurfaceMaterialId` → is it water.
pub fn is_water(surface: u16) -> bool {
    surface == WATER
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stand_in_matches_shape() {
        let s = EmitterTable::stand_in(VehicleStruct::StadiumCar);
        assert_eq!(s.emitters.len(), 20);
        let t = EmitterTable::stand_in(VehicleStruct::TmCars);
        assert_eq!(t.emitters.len(), 10);
        assert_eq!(t.emitters.iter().filter(|e| e.kind == EmitterKind::Light).count(), 2);
    }

    #[test]
    fn only_the_wheel_that_slides_leaves_marks() {
        let table = EmitterTable::stand_in(VehicleStruct::TmCars);
        let running = |sliding: [bool; 4], contact: [bool; 4], burnout: bool, model: &str| -> Vec<usize> {
            let wheels = std::array::from_fn(|i| WheelInput { contact: contact[i], surface: 16, sliding: sliding[i], ..Default::default() });
            let input = VehicleInput { wheels, burnout, ..Default::default() };
            let of = |e: &&EmitterDef| e.models[1].as_deref().is_some_and(|m| m.contains(model));
            table.emitters.iter().filter(of).filter(|e| e.wheel_runs(&input)).filter_map(|e| e.wheel).collect()
        };
        let (on, off) = ([true; 4], [false; 4]);
        let front = [true, true, false, false];
        assert_eq!(running(off, on, false, "AsphaltMarks"), [0usize; 0]);
        assert_eq!(running(front, on, false, "AsphaltMarks"), [0, 1]);
        assert_eq!(running(front, on, false, "AsphaltSmoke"), [0usize; 0], "the smoke comes from the rear wheels");
        assert_eq!(running(on, on, false, "AsphaltSmoke"), [2, 3]);
        // A wheel in the air keeps its flag in recorded samples.
        assert_eq!(running(on, front, false, "AsphaltMarks"), [0, 1]);
        assert_eq!(running(off, on, true, "AsphaltMarks"), [0, 1, 2, 3], "burnout");
        // An emitter that asks for a sliding car waits for all four wheels.
        let all = EmitterDef { needs_sliding: true, ..table.emitters[0].clone() };
        let with = |sliding: [bool; 4]| all.wheel_runs(&VehicleInput { wheels: sliding.map(|sliding| WheelInput { contact: true, surface: 16, sliding, ..Default::default() }), ..Default::default() });
        assert!(!with([true, true, true, false]) && with(on));
    }

    #[test]
    fn iso4_is_row_major() {
        let (r, p) = iso4([0.0, 0.0, -1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 2.0, 3.0]);
        assert_eq!(mat_vec(&r, [0.0, 0.0, 1.0]), [-1.0, 0.0, 0.0]);
        assert_eq!(p, [1.0, 2.0, 3.0]);
    }
}
