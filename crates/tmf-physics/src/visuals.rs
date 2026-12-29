//! Car model, visible wheel pose and race cameras for [`crate::ForeverSimulation`].
//!
//! FV computes the visual wheel state only internally; [`WheelTracker`] re-derives it per tick from the
//! public state, ported from the wheel visual state update, the wheel speed from vehicle speed and the
//! real-time state integration (forevervalidator src/engine/scene, MIT). Not reproduced (state not exposed):
//! burnout wheel-speed override, airborne spin-up under throttle (lowSpeedGate). Suspension travel comes from the
//! patched shim (`fv_sandbox_read_wheels`, ABI 4) and is 0 with an older DLL.

use std::f32::consts::PI;

use tmf_physics_sys as sys;
use tmf_scene::{CameraPose, CarModel, CarPart, CarWheel, Material, Mesh, RaceCamera, SimResult, Vertex, WheelState};

use crate::sandbox::{FvStateView, FvVehicleVisualTuning, VehicleModelHandle};

const DT: f32 = tmf_scene::TICK_MS as f32 / 1000.0;
const NO_CONTACT_DAMPING: f32 = 0.995;
const STEER_RATE_RAD_PER_S: f32 = 1.0;
const TWO_PI: f64 = std::f64::consts::TAU;

#[derive(Clone, Copy, Debug)]
pub struct WheelSetup {
    pub radius: [f32; 4],
    pub front: [bool; 4],
    pub tuning: FvVehicleVisualTuning,
}

impl WheelSetup {
    pub fn from_model(model: &VehicleModelHandle) -> SimResult<Self> {
        let mut radius = [0.0; 4];
        let mut front = [false; 4];
        for i in 0..4 {
            let (w, _) = model.wheel(i)?;
            radius[i] = if w.rolling_radius > 0.0 { w.rolling_radius } else { w.visual_radius };
            front[i] = w.front != 0;
        }
        Ok(WheelSetup { radius, front, tuning: model.visual_tuning() })
    }

    pub fn max_steer_deg(&self, speed_kmh: f32) -> f32 {
        let t = &self.tuning;
        let n = (t.steer_curve_key_count as usize).min(t.steer_curve_x.len());
        if n == 0 {
            return t.default_max_steer_deg;
        }
        let (xs, ys) = (&t.steer_curve_x[..n], &t.steer_curve_y[..n]);
        if speed_kmh <= xs[0] {
            return ys[0];
        }
        for i in 1..n {
            if speed_kmh < xs[i] {
                if t.steer_curve_linear == 0 {
                    return ys[i - 1];
                }
                let f = (speed_kmh - xs[i - 1]) / (xs[i] - xs[i - 1]);
                return ys[i - 1] + (ys[i] - ys[i - 1]) * f;
            }
        }
        ys[n - 1]
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct WheelTracker {
    /// Rolled distance in metres (angle = distance / radius); f64 so hour-long runs keep precision.
    rolled: [f64; 4],
    /// `ω · r` in m/s.
    rim_speed: [f32; 4],
    steer: [f32; 4],
    /// Damper state of the last tick (shim ABI 4); `None` without the FV patch or on a read error.
    damper: Option<sys::FvWheelSuspension>,
    /// Elapsed share of the running turbo (shim ABI 12, 0 with an older DLL).
    pub turbo: f32,
}

impl WheelTracker {
    pub fn reset(&mut self) {
        *self = WheelTracker::default();
    }

    /// `state` is the state after the tick, `ground` the velocity of what the car stands on.
    pub fn tick(&mut self, state: &FvStateView, ground: [f32; 3], setup: Option<&WheelSetup>) {
        // FvCarState::local_speed is never filled by FV (always 0).
        let [qx, qy, qz, qw] = state.car.rotation;
        let over_ground = std::array::from_fn(|i| state.car.linear_speed[i] - ground[i]);
        let v = crate::quat_rotate([-qx, -qy, -qz, qw], over_ground)[2];
        let target_steer = setup.map_or(0.0, |s| -state.steering * s.max_steer_deg(v.abs() * 3.6) * PI / 180.0);
        for i in 0..4 {
            self.rim_speed[i] =
                if state.car.wheel_contact[i] != 0 { v } else { self.rim_speed[i] * NO_CONTACT_DAMPING };
            self.rolled[i] += f64::from(self.rim_speed[i] * DT);
            let front = setup.map_or(i < 2, |s| s.front[i]);
            let target = if front { target_steer } else { 0.0 };
            let step = STEER_RATE_RAD_PER_S * DT;
            self.steer[i] = target.clamp(self.steer[i] - step, self.steer[i] + step);
        }
    }

    pub fn set_suspension(&mut self, w: Option<sys::FvWheelSuspension>) {
        self.damper = w;
    }

    pub fn damper(&self) -> Option<sys::FvWheelSuspension> {
        self.damper
    }

    pub fn turns(&self, setup: &WheelSetup) -> [f64; 4] {
        std::array::from_fn(|i| self.rolled[i] / f64::from(setup.radius[i].max(1e-3)) / TWO_PI)
    }

    pub fn states(&self, setup: &WheelSetup) -> [WheelState; 4] {
        std::array::from_fn(|i| {
            let r = f64::from(setup.radius[i].max(1e-3));
            // FV offsets the wheel surface by -damperAbsorb from the model's rest position; the game's ghost
            // samples store the same quantity (0 on the ground, up to ~0.2 m in the air).
            let suspension = self.damper.map_or(0.0, |d| -d.damper_absorb[i]);
            WheelState { spin: (self.rolled[i] / r).rem_euclid(TWO_PI) as f32, steer: self.steer[i], suspension }
        })
    }
}

fn basis_to_matrix(bx: [f32; 3], by: [f32; 3], bz: [f32; 3], t: [f32; 3]) -> [[f32; 4]; 4] {
    [[bx[0], bx[1], bx[2], 0.0], [by[0], by[1], by[2], 0.0], [bz[0], bz[1], bz[2], 0.0], [t[0], t[1], t[2], 1.0]]
}

pub fn read_car_model(model: &VehicleModelHandle) -> SimResult<CarModel> {
    let counts = model.counts();
    let mut meshes = Vec::with_capacity(counts.meshes);
    let mut mesh_uv1 = Vec::with_capacity(counts.meshes);
    for i in 0..counts.meshes {
        let m = model.mesh(i)?;
        mesh_uv1.push((m.raw.has_uv1 != 0).then(|| m.vertices.iter().map(|v| v.uv1).collect()));
        meshes.push(Mesh {
            vertices: m
                .vertices
                .iter()
                .map(|v| Vertex { position: v.position, normal: v.normal, color: v.color, uv0: v.uv0 })
                .collect(),
            indices: m.indices.to_vec(),
        });
    }
    let mut materials = Vec::with_capacity(counts.materials);
    for i in 0..counts.materials {
        let m = model.material(i)?;
        materials.push(Material {
            source_path: m.source_path,
            bitmap_paths: m.bitmap_paths,
            surface_id: m.surface_material_id,
            water: m.water,
        });
    }
    let mut parts = Vec::with_capacity(counts.parts);
    let mut body_pivot = [0.0f32; 3];
    for i in 0..counts.parts {
        let (p, name) = model.part(i)?;
        parts.push(CarPart {
            mesh: p.mesh_index,
            material: p.material_index,
            wheel: u8::try_from(p.wheel).ok(),
            spins: p.spins != 0,
            transform: basis_to_matrix(p.basis_x, p.basis_y, p.basis_z, p.translation),
            visible: p.visible != 0,
            lod_level: p.lod_level,
            lod_far_distance: p.lod_far_distance,
            name,
            body: p.body != 0,
        });
        if p.body != 0 && body_pivot == [0.0; 3] {
            body_pivot = p.body_pivot;
        }
    }
    show_switched_off_lod_levels(&mut parts);
    let mut wheels = [CarWheel::default(); 4];
    for (i, w) in wheels.iter_mut().enumerate() {
        let (v, _) = model.wheel(i)?;
        *w = CarWheel { pivot: v.rest_translation, radius: v.rolling_radius, front: v.front != 0 };
    }
    Ok(CarModel { meshes, materials, parts, wheels, mesh_uv1, body_pivot })
}

/// The depth-1 LOD group nodes ("1", "2", ...) of a vehicle tree carry the game's runtime LOD switch: the
/// stored state of SpeedCar (American.Solid) and SnowCar shows group "2" and hides group "1", and the shim
/// ANDs that flag into every part below. The flag of the group itself cannot be told apart from the parts'
/// own flags here, so a level whose visual parts are all hidden counts as switched off and is shown again.
/// Data (scene-dump --car, the seven cars): hidden visual parts occur only in such fully hidden levels.
fn show_switched_off_lod_levels(parts: &mut [CarPart]) {
    let levels: std::collections::BTreeSet<u32> = parts.iter().map(|p| p.lod_level).collect();
    for level in levels {
        if parts.iter().filter(|p| p.lod_level == level).all(|p| !p.visible) {
            parts.iter_mut().filter(|p| p.lod_level == level).for_each(|p| p.visible = true);
        }
    }
}

/// Mapping by the pack resource names (Stadium: Race2 = "CameraCloseStadium", Race3 = "CameraClose2Stadium");
/// the in-game key binding is unverified. FV has no cockpit camera.
pub fn camera_profiles(which: RaceCamera) -> &'static [usize] {
    match which {
        RaceCamera::Close => &[sys::FV_CAMERA_RACE2 as usize, sys::FV_CAMERA_RACE as usize],
        RaceCamera::Far => &[sys::FV_CAMERA_RACE3 as usize, sys::FV_CAMERA_RACE as usize],
        RaceCamera::Cockpit => &[],
    }
}

pub fn camera_pose(p: &sys::FvCameraPose) -> Option<CameraPose> {
    (p.valid != 0).then(|| CameraPose {
        position: p.position,
        rotation: p.rotation,
        forward: p.forward,
        up: p.up,
        fov_deg: p.fov_deg,
        near: (p.near_clip > 0.0).then_some(p.near_clip),
        far: (p.far_clip > 0.0).then_some(p.far_clip),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> WheelSetup {
        let mut tuning = FvVehicleVisualTuning {
            default_max_steer_deg: 30.0,
            steer_curve_key_count: 2,
            steer_curve_linear: 1,
            ..Default::default()
        };
        tuning.steer_curve_x[1] = 100.0;
        tuning.steer_curve_y[0] = 30.0;
        tuning.steer_curve_y[1] = 10.0;
        WheelSetup { radius: [0.5; 4], front: [true, true, false, false], tuning }
    }

    fn part(lod_level: u32, visible: bool) -> CarPart {
        CarPart {
            mesh: 0,
            material: 0,
            wheel: None,
            spins: false,
            transform: [[0.0; 4]; 4],
            visible,
            lod_level,
            lod_far_distance: 0.0,
            name: String::new(),
            body: false,
        }
    }

    #[test]
    fn switched_off_lod_level_is_shown() {
        let mut speed_car = vec![part(0, false), part(0, false), part(1, true)];
        show_switched_off_lod_levels(&mut speed_car);
        assert!(speed_car.iter().all(|p| p.visible));
        let mut mixed = vec![part(0, true), part(0, false), part(1, true)];
        show_switched_off_lod_levels(&mut mixed);
        assert!(!mixed[1].visible);
    }

    #[test]
    fn steer_curve_interpolates_and_clamps() {
        let s = setup();
        assert_eq!(s.max_steer_deg(0.0), 30.0);
        assert_eq!(s.max_steer_deg(50.0), 20.0);
        assert_eq!(s.max_steer_deg(400.0), 10.0);
    }

    #[test]
    fn wheels_roll_and_steer_like_the_game() {
        let s = setup();
        let mut state = FvStateView::default();
        state.car.rotation = [0.0, 0.0, 0.0, 1.0];
        state.car.linear_speed = [0.0, 0.0, 1.0];
        state.car.wheel_contact = [1, 1, 1, 0];
        state.steering = -1.0; // left
        let mut t = WheelTracker::default();
        for _ in 0..100 {
            t.tick(&state, [0.0; 3], Some(&s));
        }
        let w = t.states(&s);
        // 1 m/s for 1 s at r = 0.5 m.
        assert!((w[0].spin - 2.0).abs() < 1e-4, "{}", w[0].spin);
        assert_eq!(w[3].spin, 0.0);
        // Steer rate is 1 rad/s, so the target is reached within 1 s.
        assert!((w[0].steer - s.max_steer_deg(3.6).to_radians()).abs() < 1e-4, "{}", w[0].steer);
        assert_eq!(w[2].steer, 0.0);
    }
}
