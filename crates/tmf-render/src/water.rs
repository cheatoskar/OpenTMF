//! Where a track has water, and the camera that keeps above it.
//!
//! Sources (Nations exe with its map file): analysis of the original executable,
//! analysis of the original executable; the collection's values from `Collections\*.TMCollection.Gbx`,
//! chunk 0x0303301e. The camera: analysis of the original executable,
//! analysis of the original executable.

use std::collections::HashMap;

use glam::{Mat3, Mat4, Quat, Vec3};
use tmf_scene::{CameraPose, RenderLayer, RenderScene};

/// Horizontal size of a block cell; the original's water map has one entry per cell.
const CELL: f32 = 32.0;
/// `WaterTop - WaterBottom` of the collection: how far below the surface its water reaches.
fn thickness(env: &str) -> f32 {
    match env {
        "Island" | "Bay" => 8.0,
        "Coast" => 5.0,
        _ => 1000.0,
    }
}

/// The water surfaces of a track.
#[derive(Clone, Debug, Default)]
pub struct Water {
    /// Surface height of the cells with water.
    pub cells: HashMap<[i32; 2], f32>,
    /// Surfaces larger than a few cells (the sea around the map).
    pub open: Vec<[Vec3; 3]>,
    thickness: f32,
}

impl Water {
    /// `is_water`: by material index. `Material::water` alone misses the pools of Stadium, whose material only names the
    /// sea shader.
    pub fn of(scene: &RenderScene, env: &str, is_water: impl Fn(usize) -> bool) -> Water {
        let mut w = Water { thickness: thickness(env), ..Default::default() };
        for i in scene.instances.iter().filter(|i| i.visible && i.lod_level == 0) {
            let (Some(mesh), true) = (scene.meshes.get(i.mesh as usize), is_water(i.material as usize)) else { continue };
            let place = Mat4::from_cols_array_2d(&i.transform);
            let points: Vec<Vec3> = mesh.vertices.iter().map(|v| place.transform_point3(v.position.into())).collect();
            for t in mesh.indices.chunks_exact(3) {
                if let [Some(&a), Some(&b), Some(&c)] = [t[0], t[1], t[2]].map(|k| points.get(k as usize)) {
                    w.add([a, b, c], i.layer == RenderLayer::Background);
                }
            }
        }
        w
    }

    fn add(&mut self, t: [Vec3; 3], backdrop: bool) {
        let (lo, hi) = (t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2]));
        if hi.y - lo.y > 0.1 {
            return;
        }
        if backdrop || (hi - lo).max_element() > 4.0 * CELL {
            self.open.push(t);
            return;
        }
        // A shore tile's surface that only touches the neighbour is not the neighbour's.
        let cell = |v: f32| (v / CELL).floor() as i32;
        for x in cell(lo.x + 0.5)..=cell(hi.x - 0.5) {
            for z in cell(lo.z + 0.5)..=cell(hi.z - 0.5) {
                let top = self.cells.entry([x, z]).or_insert(f32::MIN);
                *top = top.max(hi.y);
            }
        }
    }

    /// Height of the surface over `p` when `p` is less than `margin` above it.
    pub fn over(&self, p: Vec3, margin: f32) -> Option<f32> {
        let cell = [(p.x / CELL).floor() as i32, (p.z / CELL).floor() as i32];
        if let Some(&top) = self.cells.get(&cell) {
            return (p.y + margin > top - self.thickness && p.y - margin < top).then_some(top);
        }
        let side = |a: Vec3, b: Vec3| (b.x - a.x) * (p.z - a.z) - (b.z - a.z) * (p.x - a.x);
        let t = self.open.iter().find(|[a, b, c]| {
            let s = [side(*a, *b), side(*b, *c), side(*c, *a)];
            s.iter().all(|v| *v >= 0.0) || s.iter().all(|v| *v <= 0.0)
        })?;
        (p.y - margin < t[0].y).then_some(t[0].y)
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty() && self.open.is_empty()
    }
}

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
    use tmf_scene::{Instance, Material, Mesh, Vertex};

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
    fn water_is_per_cell_and_has_a_depth() {
        let w = Water::of(&pool(), "Stadium", |m| m == 0);
        assert_eq!(w.cells.len(), 1);
        assert_eq!(w.over(Vec3::new(40.0, 5.4, 40.0), 0.5), Some(5.0));
        assert_eq!(w.over(Vec3::new(40.0, 5.6, 40.0), 0.5), None);
        assert_eq!(w.over(Vec3::new(40.0, 5.01, 40.0), 0.0), None);
        assert_eq!(w.over(Vec3::new(40.0, 4.99, 40.0), 0.0), Some(5.0));
        assert_eq!(w.over(Vec3::new(20.0, 0.0, 40.0), 2.0), None, "the cell beside it is dry");
        let coast = Water::of(&pool(), "Coast", |m| m == 0);
        assert_eq!(coast.over(Vec3::new(40.0, -0.4, 40.0), 0.5), Some(5.0));
        assert_eq!(coast.over(Vec3::new(40.0, -0.6, 40.0), 0.5), None, "below the water of the collection");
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
}
