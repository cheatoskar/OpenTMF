//! The camera that keeps above the water.
//!
//! Sources (Nations exe with its map file): analysis of the original executable,
//! analysis of the original executable.

use glam::{Mat3, Quat, Vec3};
use tmf_scene::CameraPose;

pub use tmf_render::water::Water;

/// The camera counts as below the surface from this far above it on (`OverrideCamVal`: 0.5 to switch the water camera
/// on, 2.0 to switch it off again); the picture and the sound switch at the surface itself (analysis of the original executable).
const ENTER: f32 = 0.5;
const LEAVE: f32 = 2.0;
/// Height of the water camera above the surface, its distance from the car on the plane, its field of view.
const ABOVE: f64 = 4.0;
const MIN_DIST: f32 = 4.5;
const MAX_DIST: f32 = 6.5;
const FOV: f32 = 75.0;

/// The camera that takes over from "Behind" and "Close" near the water.
#[derive(Clone, Debug, Default)]
pub struct WaterCamera {
    on: bool,
    /// Its last position: it is dragged behind the car as on a rope, also from where it was the last time.
    at: Vec3,
}

impl WaterCamera {
    pub fn off(&mut self) {
        self.on = false;
    }

    /// The pose in place of the race camera's at `eye`, `None` while that one is dry.
    pub fn pose(&mut self, water: &Water, eye: Vec3, car: Vec3, rot: Quat) -> Option<CameraPose> {
        let level = water.over(eye, if self.on { LEAVE } else { ENTER });
        self.on = level.is_some();
        let origin = Vec3::new(car.x, (f64::from(level?) + ABOVE) as f32, car.z);
        let f = rot * Vec3::Z;
        let ahead = Vec3::new(f.x, 0.0, f.z).normalize_or(Vec3::Z);
        let mut away = self.at - origin;
        away.y = 0.0;
        if away.length_squared() <= 1e-10 {
            away = -ahead * MIN_DIST;
        }
        self.at = origin + away.normalize() * away.length().clamp(MIN_DIST, MAX_DIST);
        let to = car - self.at;
        let look = Vec3::new(to.x, 0.5 * to.y, to.z).normalize();
        let side = Vec3::Y.cross(look).normalize();
        let up = look.cross(side);
        Some(CameraPose {
            position: self.at.to_array(),
            rotation: Quat::from_mat3(&Mat3::from_cols(side, up, look)).to_array(),
            forward: look.to_array(),
            up: up.to_array(),
            fov_deg: FOV,
            near: None,
            far: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Mat4;
    use tmf_scene::{Instance, Material, Mesh, RenderLayer, RenderScene, Vertex};

    /// Water at 5 m over the cell from (32, 32) to (64, 64), and what `add` puts there.
    fn pool() -> RenderScene {
        let v = |x: f32, z: f32| Vertex { position: [x, 0.0, z], normal: [0.0, 1.0, 0.0], color: [1.0; 4], uv0: [0.0; 2] };
        let mut place = Mat4::from_translation(Vec3::new(32.0, 5.0, 32.0)).to_cols_array_2d();
        place[3][3] = 1.0;
        RenderScene {
            meshes: vec![Mesh { vertices: vec![v(0.0, 0.0), v(0.0, 32.0), v(32.0, 32.0), v(32.0, 0.0)], indices: vec![0, 1, 2, 0, 2, 3] }],
            materials: vec![Material { water: true, ..Default::default() }],
            instances: vec![Instance { mesh: 0, material: 0, transform: place, layer: RenderLayer::World, visible: true, lod_level: 0, lod_far_distance: 0.0 }],
            ..Default::default()
        }
    }

    #[test]
    fn the_water_camera_switches_with_a_margin_and_stays_above() {
        let w = Water::of(&pool(), "Stadium", |m| m == 0);
        let mut c = WaterCamera::default();
        let car = Vec3::new(45.0, 1.0, 45.0);
        let at = |c: &mut WaterCamera, y: f32| c.pose(&w, Vec3::new(45.0, y, 40.0), car, Quat::IDENTITY).map(|p| Vec3::from_array(p.position));
        assert_eq!(at(&mut c, 5.6), None);
        let p = at(&mut c, 5.4).expect("on");
        assert_eq!(p.y, 9.0);
        assert!((Vec3::new(p.x, car.y, p.z).distance(car) - MAX_DIST).abs() < 1e-3);
        assert!(at(&mut c, 6.9).is_some(), "on until 2 m above the water");
        assert_eq!(at(&mut c, 7.1), None);
        assert_eq!(at(&mut c, 6.9), None, "and on again only at 0.5 m");
    }

    #[test]
    fn the_water_camera_is_dragged_along() {
        let w = Water::of(&pool(), "Stadium", |m| m == 0);
        let mut c = WaterCamera { on: true, at: Vec3::new(45.0, 9.0, 40.0) };
        let eye = Vec3::new(45.0, 3.0, 40.0);
        let pose = c.pose(&w, eye, Vec3::new(45.0, 1.0, 45.0), Quat::IDENTITY).unwrap();
        assert!(Vec3::from_array(pose.position).distance(Vec3::new(45.0, 9.0, 40.0)) < 1e-4, "5 m lie between 4.5 and 6.5");
        // Half the drop to the car: (0, -4, 5).
        assert!(Vec3::from_array(pose.forward).distance(Vec3::new(0.0, -4.0, 5.0).normalize()) < 1e-5);
        assert!((Quat::from_array(pose.rotation) * Vec3::Z).distance(Vec3::from_array(pose.forward)) < 1e-5);
        c.pose(&w, eye, Vec3::new(45.0, 1.0, 50.0), Quat::IDENTITY);
        assert!((c.at.z - 43.5).abs() < 1e-3, "pulled at 6.5 m");
        c.pose(&w, eye, Vec3::new(45.0, 1.0, 46.0), Quat::IDENTITY);
        assert!((c.at.z - 41.5).abs() < 1e-3, "pushed at 4.5 m");
        // The car right below it: behind the car.
        let above = Vec3::new(45.0, 1.0, c.at.z);
        c.pose(&w, eye, above, Quat::IDENTITY);
        assert!((c.at.z - (above.z - MIN_DIST)).abs() < 1e-3);
    }

    /// `TMF_WATER_TRACKS=<a.Gbx;b.Gbx>`: the water of real tracks (diagnosis).
    #[cfg(feature = "fv")]
    #[test]
    #[ignore = "needs the game data and the shim"]
    fn water_of_real_tracks() {
        let packs = tmf_paths::find_packs(None).expect("Packs");
        for t in std::env::var("TMF_WATER_TRACKS").unwrap_or_default().split(';').filter(|t| !t.is_empty()) {
            let path = std::path::Path::new(t);
            let env = crate::packs::track_environment(path).unwrap_or("Stadium");
            let sim = tmf_physics::ForeverSimulation::open(&packs, path, tmf_scene::Mode::Live).unwrap();
            let scene = tmf_scene::Simulation::render_scene(&sim).unwrap();
            let w = Water::of(&scene, env, |m| scene.materials[m].water || scene.materials[m].surface_id == 13);
            let mut tops: std::collections::BTreeMap<i32, usize> = Default::default();
            w.cells.values().for_each(|y| *tops.entry((y * 100.0).round() as i32).or_default() += 1);
            let range = |k: usize| w.cells.keys().map(|c| c[k]).fold((i32::MAX, i32::MIN), |(a, b), v| (a.min(v), b.max(v)));
            let ground = scene.instances.iter().filter(|i| i.layer == RenderLayer::World).map(|i| i.transform[3][1]).fold(f32::MAX, f32::min);
            let car = tmf_scene::Simulation::snapshot(&sim).unwrap().car.position;
            println!("{t} | {env} | tops in cm {tops:?} | x {:?} z {:?} | open {} at {:?} | lowest part {ground} | car {car:?}", range(0), range(1), w.open.len(), w.open.first().map(|t| t[0]));
        }
    }
}
