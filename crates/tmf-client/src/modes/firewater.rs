//! Fire and water on the screen: the fields painted on the road.

use std::collections::BTreeMap;

use glam::{Mat4, Vec3};
use tmf_modes::fields::{CELL, Fields};
use tmf_modes::firewater::Element;
use tmf_modes::{CarView, Event};
use tmf_render::{DynamicMaterial, DynamicMeshId, DynamicObject, MaterialClass, SceneRenderer};
use tmf_scene::{Mesh, RenderLayer, RenderScene, Vertex};

use super::face::{Face, Moment, Out};
use super::registry::ModeEntry;
use super::start::{Place, Start};

pub static MODE: ModeEntry = ModeEntry { begin: Some(begin), ..ModeEntry::named("firewater") };

const FIRE: [f32; 4] = [1.0, 0.35, 0.05, 1.0];
const WATER: [f32; 4] = [0.1, 0.45, 1.0, 1.0];

fn begin(s: &mut Start) -> Box<dyn Face> {
    let mut face = FireWater::default();
    if let Some(scene) = s.scene() {
        let (environment, blocks) = s.blocks();
        let mut fields = Fields::from_blocks(&environment, &blocks);
        face.marks = paint(&mut fields, scene);
        if s.place == Place::Here {
            println!("Fire and water: {} fields on {} blocks", face.marks.len(), fields.tiles().count());
        }
        s.rules(|g| g.with_fire_water(fields));
    }
    Box::new(face)
}

#[derive(Default)]
struct FireWater {
    marks: Vec<Marks>,
    /// Of a field, with their colour.
    shapes: Vec<(usize, DynamicMeshId, [f32; 4])>,
}

impl Face for FireWater {
    fn load(&mut self, scene: &mut SceneRenderer) {
        self.shapes.clear();
        for (field, m) in self.marks.iter().enumerate() {
            for (mesh, color) in [(&m.fire, FIRE), (&m.water, WATER)] {
                if !mesh.indices.is_empty() {
                    self.shapes.push((field, scene.add_dynamic_mesh(mesh, DynamicMaterial { class: MaterialClass::Opaque, color: [1.0; 4], texture: None }), color));
                }
            }
        }
    }

    fn event(&mut self, e: &Event, m: &Moment, out: &mut Out) {
        if let Event::WrongField { player, .. } = e {
            out.say(*player, "|Modes|Wrong colour: you slow down", m.now);
        }
    }

    fn draw(&mut self, m: &Moment, views: &mut [Vec<DynamicObject>], _: &mut Out) {
        for v in views {
            v.extend(self.shapes.iter().filter(|(f, ..)| !m.view.opened.contains(f)).map(|(_, mesh, tint)| DynamicObject { mesh: *mesh, transform: Mat4::IDENTITY, tint: *tint }));
        }
    }

    fn status(&self, car: &CarView) -> Option<(&'static str, String)> {
        let text = if self.marks.iter().all(|m| m.fire.indices.is_empty()) {
            "|Modes|No fields on this track"
        } else {
            match car.element? {
                Element::Fire => "|Modes|Fire",
                Element::Water => "|Modes|Water",
            }
        };
        Some((text, String::new()))
    }
}

/// The painted marks of one field.
#[derive(Default)]
pub(super) struct Marks {
    pub fire: Mesh,
    pub water: Mesh,
}

/// Upward faces of the static scene over some cells.
struct Floor {
    faces: BTreeMap<[u8; 3], Vec<[Vec3; 3]>>,
}

/// Highest road surface above the floor of its cell; what is higher belongs to signs and roofs.
const ROAD_TOP: f32 = 4.0;

impl Floor {
    fn new(scene: &RenderScene, cells: impl Iterator<Item = [u8; 3]>) -> Floor {
        let mut faces: BTreeMap<[u8; 3], Vec<[Vec3; 3]>> = cells.map(|c| (c, Vec::new())).collect();
        let bounds: Vec<Option<(Vec3, Vec3)>> = scene
            .meshes
            .iter()
            .map(|m| m.vertices.iter().map(|v| Vec3::from_array(v.position)).fold(None, |b, p| Some(b.map_or((p, p), |(lo, hi): (Vec3, Vec3)| (lo.min(p), hi.max(p))))))
            .collect();
        for i in scene.instances.iter().filter(|i| i.visible && i.lod_level == 0 && i.layer == RenderLayer::World) {
            let (Some(mesh), Some(Some((lo, hi)))) = (scene.meshes.get(i.mesh as usize), bounds.get(i.mesh as usize)) else { continue };
            let world = Mat4::from_cols_array_2d(&i.transform);
            let corners = (0..8).map(|c| world.transform_point3(Vec3::select(glam::BVec3::new(c & 1 != 0, c & 2 != 0, c & 4 != 0), *hi, *lo)));
            let (lo, hi) = corners.fold((Vec3::MAX, Vec3::MIN), |(l, h), p| (l.min(p), h.max(p)));
            let mut near: Vec<_> = faces.iter_mut().filter(|(c, _)| overlaps(**c, lo, hi)).collect();
            if near.is_empty() {
                continue;
            }
            for t in mesh.indices.chunks_exact(3) {
                let corner = |k: usize| mesh.vertices.get(t[k] as usize).map(|v| world.transform_point3(Vec3::from_array(v.position)));
                let (Some(a), Some(b), Some(c)) = (corner(0), corner(1), corner(2)) else { continue };
                if (b - a).cross(c - a).normalize_or_zero().y.abs() < 0.7 {
                    continue;
                }
                let (lo, hi) = (a.min(b).min(c), a.max(b).max(c));
                for (_, list) in near.iter_mut().filter(|(cell, _)| overlaps(**cell, lo, hi)) {
                    list.push([a, b, c]);
                }
            }
        }
        Floor { faces }
    }

    /// Height of the road at a point of `cell`.
    fn height(&self, cell: [u8; 3], x: f32, z: f32) -> Option<f32> {
        let base = f32::from(cell[1]) * CELL[1];
        let heights = self.faces.get(&cell)?.iter().filter_map(|[a, b, c]| {
            let det = (b.z - c.z) * (a.x - c.x) + (c.x - b.x) * (a.z - c.z);
            if det.abs() < 1e-6 {
                return None;
            }
            let u = ((b.z - c.z) * (x - c.x) + (c.x - b.x) * (z - c.z)) / det;
            let v = ((c.z - a.z) * (x - c.x) + (a.x - c.x) * (z - c.z)) / det;
            let w = 1.0 - u - v;
            (u >= -1e-3 && v >= -1e-3 && w >= -1e-3).then_some(u * a.y + v * b.y + w * c.y)
        });
        heights.filter(|y| (0.0..ROAD_TOP).contains(&(y - base))).max_by(f32::total_cmp)
    }
}

fn overlaps(cell: [u8; 3], lo: Vec3, hi: Vec3) -> bool {
    let base = Vec3::new(f32::from(cell[0]) * CELL[0], f32::from(cell[1]) * CELL[1], f32::from(cell[2]) * CELL[2]);
    let top = base + Vec3::new(CELL[0], ROAD_TOP, CELL[2]);
    lo.cmple(top).all() && hi.cmpge(base).all()
}

/// Paints the fields onto the road: triangles for fire, bars for water, so that they differ without colour too. A block
/// where nothing can be painted is taken out of the rules.
pub(super) fn paint(fields: &mut Fields, scene: &RenderScene) -> Vec<Marks> {
    const LIFT: f32 = 0.04;
    const LENGTH: f32 = 1.6;
    const WIDTH: f32 = 2.6;
    let floor = Floor::new(scene, fields.tiles().map(|t| t.cell));
    let mut marks: Vec<Marks> = (0..fields.len()).map(|_| Marks::default()).collect();
    fields.retain(|t| {
        let at = |along: f32, across: f32| {
            let p = t.point(along, across);
            floor.height(t.cell, p[0], p[2]).map(|y| Vec3::new(p[0], y + LIFT, p[2]))
        };
        let Some(m) = marks.get_mut(t.field) else { return false };
        let mut painted = [0; 2];
        for (row, column, side) in (0..8).flat_map(|r| (0..4).flat_map(move |c| [-1.0f32, 1.0].map(|s| (r, c, s)))) {
            let (along, across) = (1.2 + 4.0 * row as f32, side * (3.0 + 3.0 * column as f32));
            let corner = |a: f32, c: f32| at(along + a * LENGTH, across + c * WIDTH);
            let (Some(a), Some(b), Some(c), Some(d), Some(tip)) = (corner(0.0, -0.5), corner(0.0, 0.5), corner(1.0, 0.5), corner(1.0, -0.5), corner(1.0, 0.0)) else { continue };
            let heights = [a.y, b.y, c.y, d.y];
            // A kerb or wall runs through the mark.
            if heights.iter().copied().fold(f32::MIN, f32::max) - heights.iter().copied().fold(f32::MAX, f32::min) > 0.4 {
                continue;
            }
            painted[usize::from(side > 0.0)] += 1;
            match t.element(across) {
                Element::Fire => push_face(&mut m.fire, &[a, b, tip]),
                Element::Water => push_face(&mut m.water, &[a, b, c, d]),
            }
        }
        painted.iter().all(|n| *n >= 4)
    });
    marks
}

/// Adds a flat polygon that looks up.
fn push_face(m: &mut Mesh, corners: &[Vec3]) {
    let base = m.vertices.len() as u32;
    let up = (corners[1] - corners[0]).cross(corners[2] - corners[0]).y > 0.0;
    m.vertices.extend(corners.iter().map(|p| Vertex { position: p.to_array(), normal: [0.0, 1.0, 0.0], color: [1.0; 4], uv0: [0.0; 2] }));
    for i in 1..corners.len() as u32 - 1 {
        m.indices.extend(if up { [base, base + i, base + i + 1] } else { [base, base + i + 1, base + i] });
    }
}

#[cfg(all(test, feature = "fv"))]
mod tests {
    use glam::Quat;
    use tmf_modes::items::Walls;
    use tmf_physics::ForeverSimulation;
    use tmf_scene::{CarMotion, Input, InputAction, Mode, Simulation};

    use super::super::*;
    use super::*;

    /// Both cars come with 250 km/h and gas onto the same half of each long field of the real track, turbo blocks too.
    #[test]
    fn a_real_car_on_the_wrong_colour_is_slowed_to_90_and_not_put_back() {
        let Some((packs, replay)) = yard::data() else { return };
        let open = || ForeverSimulation::open(&packs, &replay, Mode::Live).unwrap();
        let (environment, blocks) = track::track_blocks(&replay).unwrap();
        let mut fields = Fields::from_blocks(&environment, &blocks);
        let scene = open().render_scene().unwrap();
        paint(&mut fields, &scene);
        let faces = Faces::of(&scene);
        let hub = Hub::new(Game::new(2, 1).with_fire_water(fields.clone()));
        let gates = Arc::new(Blocks::new(Vec::new(), 2));
        let mut sims: Vec<ModeSim> = (0..2).map(|k| ModeSim::new(Box::new(open()), hub.clone(), gates.clone(), k, k)).collect();
        let tick = |sims: &mut Vec<ModeSim>| {
            std::thread::scope(|s| {
                let all: Vec<_> = sims.iter_mut().map(|sim| s.spawn(move || sim.step(1).unwrap())).collect();
                all.into_iter().map(|h| h.join().unwrap().car).collect::<Vec<_>>()
            })
        };
        // The start holds the cars.
        (0..20).for_each(|_| drop(tick(&mut sims)));
        for sim in &mut sims {
            sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed: true }).unwrap();
        }
        let mut measured = [0; 2];
        // Two tiles in a row, 64 m.
        for tile in fields.tiles().filter(|t| fields.at(t.point(40.0, 0.0)).is_some_and(|(n, _)| n.field == t.field)) {
            let across = if tile.low == Element::Water { -6.0 } else { 6.0 };
            let from = Vec3::from_array(tile.point(2.0, across));
            let forward = (Vec3::from_array(tile.point(3.0, across)) - from).normalize();
            let (a, b) = (from + Vec3::Y * 5.0, from - Vec3::Y * 5.0);
            let ground = a.y - 10.0 * faces.face(a.to_array(), b.to_array()).expect("a road").0;
            for sim in &mut sims {
                let m = sim.motion().unwrap();
                let rotation = Quat::from_rotation_y(forward.x.atan2(forward.z)).to_array();
                sim.set_motion(&CarMotion { position: from.with_y(ground + 0.3).to_array(), rotation, velocity: (forward * 250.0 / 3.6).to_array(), angular_velocity: [0.0; 3], ..m }).unwrap();
            }
            let turbo = fields.tiles().filter(|t| t.field == tile.field).any(|t| blocks.iter().any(|b| b.cell == t.cell && b.name.contains("Turbo")));
            let mut last = [from; 2];
            // Speed at the end of the field.
            let mut speed = [0.0; 2];
            let mut time = [0; 2];
            for t in 1..=300 {
                for (k, c) in tick(&mut sims).iter().enumerate() {
                    if time[k] + 1 < t {
                        continue;
                    }
                    let at = Vec3::from_array(c.position);
                    let way = (at - last[k]).dot(forward);
                    assert!((-0.01..1.5).contains(&way), "player {k} was moved by {way} m in tick {t}");
                    last[k] = at;
                    if fields.at(c.position).is_some_and(|(n, _)| n.field == tile.field) {
                        (speed[k], time[k]) = (Vec3::from_array(c.linear_velocity).length() * 3.6, t);
                    }
                }
            }
            println!("field {} at {:?}{}: {speed:.1?} km/h after {time:?} ticks", tile.field, tile.cell, if turbo { ", turbo" } else { "" });
            assert!(speed[0] < 95.0, "fire on water: {} km/h", speed[0]);
            // Something stands in the way of both where the road is not driven in this direction.
            if speed[1] > 230.0 {
                measured[usize::from(turbo)] += 1;
            }
        }
        assert!(measured.iter().all(|n| *n > 0), "{measured:?} fields without and with a turbo");
    }
}
