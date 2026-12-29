//! Where a track has water.
//!
//! Sources (Nations exe with its map file): analysis of the original executable,
//! analysis of the original executable; the collection's values from `Collections\*.TMCollection.Gbx`,
//! chunk 0x0303301e.

use std::collections::HashMap;

use glam::{Mat4, Vec3};
use tmf_scene::{RenderLayer, RenderScene};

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
}
