//! `MockSimulation`: placeholder for the real physics. A grid track of cubes and
//! ramps, a car made of four ellipsoids and a simple, deterministic kinematic model at a
//! 100 Hz tick (no collision, no terrain). Coordinates as in the game: Y up, +Z forward.

use crate::mesh_gen;
use crate::palette::{SURF_ASPHALT, SURF_CONCRETE, SURF_DIRT, SURF_GRASS, SURF_ICE, SURF_TURBO};
use glam::{Mat4, Quat, Vec3};
use tmf_scene::{
    CarState, Ellipsoid, Input, InputAction, Instance, Material, Mesh, Mode, RenderLayer,
    RenderScene, SimResult, SimSnapshot, Simulation,
};

const DT: f32 = tmf_scene::TICK_MS as f32 / 1000.0;
const START: Vec3 = Vec3::new(0.0, 0.5, -150.0);
const CHECKPOINTS: [Vec3; 3] = [Vec3::new(0.0, 0.5, 0.0), Vec3::new(0.0, 0.5, 200.0), Vec3::new(0.0, 0.5, 400.0)];
const CHECKPOINT_RADIUS: f32 = 15.0;
const MAX_SPEED: f32 = 83.0; // ~300 km/h
const AUTOPILOT_SPEED: f32 = 45.0;

pub const MESH_GROUND: u32 = 0;
pub const MESH_CUBE: u32 = 1;
pub const MESH_RAMP: u32 = 2;
pub const MESH_MOUNTAINS: u32 = 3;

#[derive(Clone, Copy, Default)]
struct Keys {
    accel: bool,
    brake: bool,
    left: bool,
    right: bool,
    /// Analogue steering overrides the keys until a key comes again.
    axis: Option<f32>,
}

pub struct MockSimulation {
    mode: Mode,
    tick: u64,
    pos: Vec3,
    yaw: f32,
    speed: f32,
    keys: Keys,
    checkpoints: u32,
    finish_ms: Option<u32>,
}

impl MockSimulation {
    /// `autopilot`: drives by itself (mode `Replay`, inputs are ignored).
    pub fn new(autopilot: bool) -> Self {
        Self {
            mode: if autopilot { Mode::Replay } else { Mode::Live },
            tick: 0,
            pos: START,
            yaw: 0.0,
            speed: 0.0,
            keys: Keys::default(),
            checkpoints: 0,
            finish_ms: None,
        }
    }

    fn reset(&mut self) {
        let mode = self.mode;
        *self = MockSimulation::new(mode == Mode::Replay);
    }

    fn controls(&self) -> (bool, bool, f32) {
        if self.mode == Mode::Replay {
            // Script: constant throttle up to cruising speed, gentle weaving.
            let t = self.tick as f32 * DT;
            let steer = 0.55 * (t * 0.35).sin() + 0.25;
            return (self.speed < AUTOPILOT_SPEED, false, steer);
        }
        let k = &self.keys;
        let steer = k.axis.unwrap_or(f32::from(i8::from(k.right) - i8::from(k.left)));
        (k.accel, k.brake, steer.clamp(-1.0, 1.0))
    }

    fn tick_once(&mut self) {
        let (gas, brake, steer) = self.controls();
        if gas {
            self.speed = (self.speed + 25.0 * DT).min(MAX_SPEED);
        }
        if brake {
            self.speed = if self.speed > 0.5 {
                self.speed - 55.0 * DT
            } else {
                (self.speed - 15.0 * DT).max(-20.0)
            };
        }
        if !gas && !brake {
            self.speed *= 1.0 - 0.25 * DT;
        }
        // Steering: directed yaw rate, grows with speed and saturates. Right = yaw decreases
        // (right-handed system like the physics: Z forward, Y up, right = -X).
        let grip = (self.speed.abs() / 8.0).min(1.0) * self.speed.signum();
        self.yaw -= steer * 1.7 * grip * DT;
        let fwd = Vec3::new(self.yaw.sin(), 0.0, self.yaw.cos());
        self.pos += fwd * self.speed * DT;
        self.tick += 1;

        if self.finish_ms.is_none()
            && let Some(cp) = CHECKPOINTS.get(self.checkpoints as usize)
            && self.pos.distance(*cp) < CHECKPOINT_RADIUS
        {
            // The finish line is not a checkpoint of `checkpoints_collected` (as in ForeverValidator).
            if self.checkpoints as usize + 1 == CHECKPOINTS.len() {
                self.finish_ms = Some((self.tick * 10) as u32);
            } else {
                self.checkpoints += 1;
            }
        }
    }

    fn make_snapshot(&self) -> SimSnapshot {
        let q = Quat::from_rotation_y(self.yaw);
        let fwd = q * Vec3::Z;
        let offs = [(-0.9, 1.35), (0.9, 1.35), (-0.9, -1.35), (0.9, -1.35)];
        let ellipsoids = offs
            .iter()
            .map(|&(x, z)| Ellipsoid {
                center: (self.pos + q * Vec3::new(x, 0.0, z)).to_array(),
                radii: [0.45, 0.4, 0.8],
                rotation: q.to_array(),
            })
            .collect();
        SimSnapshot {
            tick: self.tick,
            race_time_ms: self.tick * 10,
            car: CarState {
                position: self.pos.to_array(),
                rotation: q.to_array(),
                linear_velocity: (fwd * self.speed).to_array(),
                angular_velocity: [0.0; 3],
                signed_speed: self.speed,
                gear: 1,
                rpm: 3000.0 + self.speed.abs() * 60.0,
                wheel_contact: [true; 4],
                burnout: false,
            },
            car_ellipsoids: ellipsoids,
            checkpoints_collected: self.checkpoints,
            checkpoints_total: CHECKPOINTS.len() as u32 - 1,
            finish_time_ms: self.finish_ms,
            race_completed: self.finish_ms.is_some(),
            ..Default::default()
        }
    }
}

/// Simple integer hash for reproducible "scatter" without a random-number library.
fn hash(a: i32, b: i32) -> u32 {
    let mut h = (a as u32).wrapping_mul(0x9E37_79B1) ^ (b as u32).wrapping_mul(0x85EB_CA77);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h
}

fn instance(mesh: u32, material: u32, m: Mat4, layer: RenderLayer) -> Instance {
    Instance {
        mesh,
        material,
        transform: m.to_cols_array_2d(),
        layer,
        visible: true,
        lod_level: 0,
        lod_far_distance: 0.0,
    }
}

/// Builds the mock track: ground, road, a grid of cubes/ramps, mountain background.
pub fn build_scene() -> RenderScene {
    let mat = |name: &str, surf: u8| Material {
        source_path: format!("mock/{name}"),
        bitmap_paths: Vec::new(),
        surface_id: surf,
        water: false,
    };
    let materials = vec![
        mat("asphalt", SURF_ASPHALT),
        mat("grass", SURF_GRASS),
        mat("dirt", SURF_DIRT),
        mat("ice", SURF_ICE),
        mat("concrete", SURF_CONCRETE),
        mat("turbo", SURF_TURBO),
    ];
    let meshes: Vec<Mesh> = vec![
        mesh_gen::plane(),
        mesh_gen::cube(),
        mesh_gen::ramp(),
        mesh_gen::mountain_ring(96),
    ];
    let mut inst = Vec::new();
    // Background: mountains, radius 3000 (moves with the camera)
    inst.push(instance(MESH_MOUNTAINS, 4, Mat4::from_scale(Vec3::splat(3000.0)), RenderLayer::Background));
    // Ground and road (road slightly above)
    inst.push(instance(MESH_GROUND, 1, Mat4::from_scale(Vec3::new(4000.0, 1.0, 4000.0)), RenderLayer::World));
    inst.push(instance(
        MESH_GROUND,
        0,
        Mat4::from_translation(Vec3::new(0.0, 0.03, 100.0)) * Mat4::from_scale(Vec3::new(16.0, 1.0, 1200.0)),
        RenderLayer::World,
    ));
    // Grid of obstacles left and right of the road and further out
    for i in -20..20_i32 {
        for j in -20..20_i32 {
            let x = i as f32 * 26.0 + 13.0;
            let z = j as f32 * 26.0 + 13.0;
            if x.abs() < 24.0 {
                continue; // keep the road free
            }
            let h = hash(i, j);
            let size = 3.0 + (h % 7) as f32 * 1.5;
            let height = 1.0 + ((h >> 8) % 6) as f32 * 1.3;
            let material = (h >> 16) % 6;
            let yaw = ((h >> 20) % 8) as f32 * std::f32::consts::FRAC_PI_4;
            let mesh = if h.is_multiple_of(5) { MESH_RAMP } else { MESH_CUBE };
            let m = Mat4::from_translation(Vec3::new(x, 0.0, z))
                * Mat4::from_rotation_y(yaw)
                * Mat4::from_scale(Vec3::new(size, height, size));
            inst.push(instance(mesh, material, m, RenderLayer::World));
        }
    }
    // Small ramps on the road (turbo-strip look) and checkpoints as thin pillars
    for k in 0..12 {
        let z = -100.0 + k as f32 * 60.0;
        let m = Mat4::from_translation(Vec3::new(0.0, 0.03, z)) * Mat4::from_scale(Vec3::new(8.0, 0.4, 10.0));
        inst.push(instance(MESH_RAMP, if k % 3 == 0 { 5 } else { 4 }, m, RenderLayer::World));
    }
    for cp in CHECKPOINTS {
        for sx in [-1.0_f32, 1.0] {
            let m = Mat4::from_translation(Vec3::new(sx * 10.0, 0.0, cp.z))
                * Mat4::from_scale(Vec3::new(1.0, 8.0, 1.0));
            inst.push(instance(MESH_CUBE, 5, m, RenderLayer::World));
        }
    }
    RenderScene { map_name: "Mock track".to_string(), meshes, materials, instances: inst }
}

impl Simulation for MockSimulation {
    fn render_scene(&self) -> SimResult<RenderScene> {
        Ok(build_scene())
    }

    fn mode(&self) -> Mode {
        self.mode
    }

    fn step(&mut self, ticks: u32) -> SimResult<SimSnapshot> {
        for _ in 0..ticks {
            self.tick_once();
        }
        Ok(self.make_snapshot())
    }

    fn snapshot(&self) -> SimResult<SimSnapshot> {
        Ok(self.make_snapshot())
    }

    fn push_input(&mut self, input: Input) -> SimResult<()> {
        if self.mode != Mode::Live {
            return Ok(());
        }
        match input {
            Input::Steer(v) => self.keys.axis = Some(v),
            Input::Switch { action, pressed } => match action {
                InputAction::Accelerate => self.keys.accel = pressed,
                InputAction::Brake => self.keys.brake = pressed,
                InputAction::SteerLeft => {
                    self.keys.left = pressed;
                    self.keys.axis = None;
                }
                InputAction::SteerRight => {
                    self.keys.right = pressed;
                    self.keys.axis = None;
                }
                InputAction::Respawn => {
                    if pressed {
                        self.pos = START;
                        self.yaw = 0.0;
                        self.speed = 0.0;
                    }
                }
            },
        }
        Ok(())
    }

    fn restart(&mut self) -> SimResult<SimSnapshot> {
        self.reset();
        Ok(self.make_snapshot())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(sim: &mut MockSimulation, ticks: u32) -> SimSnapshot {
        sim.step(ticks).unwrap()
    }

    #[test]
    fn deterministic_and_step_split_invariant() {
        let mut a = MockSimulation::new(true);
        let mut b = MockSimulation::new(true);
        let sa = run(&mut a, 1000);
        let mut sb = SimSnapshot::default();
        for _ in 0..10 {
            sb = run(&mut b, 100);
        }
        assert_eq!(sa.car, sb.car);
        assert_eq!(sa.tick, 1000);
        assert_eq!(sa.race_time_ms, 10_000);
    }

    #[test]
    fn live_throttle_accelerates_and_steers() {
        let mut s = MockSimulation::new(false);
        s.push_input(Input::Switch { action: InputAction::Accelerate, pressed: true }).unwrap();
        let s0 = s.snapshot().unwrap();
        let s1 = run(&mut s, 200);
        assert!(s1.car.signed_speed > 20.0);
        assert!(s1.car.position[2] > s0.car.position[2], "faehrt vorwaerts (+Z)");
        s.push_input(Input::Switch { action: InputAction::SteerRight, pressed: true }).unwrap();
        let s2 = run(&mut s, 100);
        assert!(s2.car.position[0] < s1.car.position[0], "steering right goes towards -X");
        let s3 = run(&mut s, 1);
        assert_eq!(s3.car_ellipsoids.len(), 4);
    }

    #[test]
    fn restart_resets_and_replay_ignores_input() {
        let mut s = MockSimulation::new(true);
        s.push_input(Input::Switch { action: InputAction::Brake, pressed: true }).unwrap();
        run(&mut s, 50);
        let r = s.restart().unwrap();
        assert_eq!(r.tick, 0);
        assert_eq!(r.car.position, START.to_array());
        assert_eq!(s.mode(), Mode::Replay);
    }

    #[test]
    fn scene_is_consistent() {
        let sc = build_scene();
        assert!(sc.instances.len() > 300, "{}", sc.instances.len());
        for i in &sc.instances {
            assert!((i.mesh as usize) < sc.meshes.len());
            assert!((i.material as usize) < sc.materials.len().max(5));
        }
    }
}
