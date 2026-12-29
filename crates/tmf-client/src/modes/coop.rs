//! Co-op on the screen: plates, joins and gates with bars, and what a player waits for.

use glam::{Mat4, Quat, Vec3};
use tmf_modes::objects::{Course, Object, Objects, Spot};
use tmf_modes::{CarView, Event, View};
use tmf_render::{DynamicMeshId, DynamicObject, SceneRenderer};

use super::face::{Face, Moment, Out};
use super::gate_look;
use super::machines::{self, Coat};
use super::registry::ModeEntry;
use super::start::{Place, Start};
use super::track::Faces;

pub static MODE: ModeEntry = ModeEntry {
    begin: Some(begin),
    // The gates open for several cars at once.
    gates_work: |_, players| players > 1,
    merge: Some(merge),
    ..ModeEntry::named("coop")
};

fn begin(s: &mut Start) -> Box<dyn Face> {
    if s.place == Place::Here {
        println!("Co-op: {} gates", s.gates.list().len());
    }
    let course = s.course;
    s.rules(|g| g.with_coop(&course.objects));
    let empty = !course.needs("coop") && !s.runs("firewater") && !s.runs("machines");
    Box::new(Coop { signs: Signs::on(s), empty })
}

fn merge(v: &mut View, new: &View) {
    if v.cars.len() < new.cars.len() {
        v.cars.resize(new.cars.len(), CarView::default());
    }
    for (a, b) in v.cars.iter_mut().zip(&new.cars) {
        (a.closed, a.at_gate, a.waits) = (b.closed, b.at_gate, b.waits);
    }
    v.plates.clone_from(&new.plates);
    v.joins.clone_from(&new.joins);
    (v.over, v.team_ms) = (new.over, new.team_ms);
}

struct Coop {
    signs: Signs,
    /// Nothing on the track is about it.
    empty: bool,
}

impl Face for Coop {
    fn load(&mut self, scene: &mut SceneRenderer) {
        self.signs.load(scene);
    }

    fn event(&mut self, e: &Event, m: &Moment, out: &mut Out) {
        if let Event::Freed { player } = e {
            out.say(*player, "|Modes|Gates open for you", m.now);
        }
    }

    fn draw(&mut self, m: &Moment, views: &mut [Vec<DynamicObject>], _: &mut Out) {
        self.signs.draw(m, views);
    }

    fn status(&self, car: &CarView) -> Option<(&'static str, String)> {
        at_gate(car).or_else(|| self.empty.then(|| ("|Modes|No gates on this track", String::new())))
    }
}

/// What a car waits for at a gate, plate or join.
pub(super) fn at_gate(car: &CarView) -> Option<(&'static str, String)> {
    match car.waits {
        Some((here, needed)) => Some(("|Modes|Waiting for the others", format!("{here}/{needed}"))),
        None => car.at_gate.then(|| ("|Modes|Gate closed", String::new())),
    }
}

const POST: [f32; 4] = [0.25, 0.25, 0.28, 1.0];
/// A plate, its gate and its join share the colour of their channel.
const CHANNELS: [[f32; 3]; 6] = [[1.0, 0.8, 0.1], [0.2, 0.8, 1.0], [1.0, 0.4, 0.7], [0.5, 1.0, 0.3], [0.7, 0.5, 1.0], [1.0, 0.55, 0.2]];

pub(super) fn channel_tint(channel: u8, bright: bool) -> [f32; 4] {
    let [r, g, b] = CHANNELS[usize::from(channel) % CHANNELS.len()].map(|v| if bright { v } else { 0.35 * v });
    [r, g, b, 1.0]
}

/// What stands and lies on the track for plates, joins, switches and gates with bars. Drawn once, whichever of the modes with
/// gates run.
pub(super) struct Signs {
    objects: Objects,
    /// Of the areas of the gates, in their order.
    marks: Vec<Vec<Mat4>>,
    cube: Option<DynamicMeshId>,
    /// The same with the worn look of the parts, for marks on the road.
    paint: Option<DynamicMeshId>,
    /// Of the plates, in their order: steel, lights, and the lights once more to add to the picture.
    plates: Vec<[DynamicMeshId; 3]>,
}

impl Signs {
    pub fn new(course: &Course, faces: Option<&Faces>) -> Signs {
        let gates = course.objects.iter().filter(|o| matches!(o, Object::Gate { .. }));
        Signs { objects: course.objects.clone(), marks: gates.map(|o| super::fitted::marks(o, faces)).collect(), cube: None, paint: None, plates: Vec::new() }
    }

    pub fn on(s: &Start) -> Signs {
        let faces = if super::fitted::any_marks(&s.course.objects) { s.faces() } else { None };
        Signs::new(s.course, faces.as_deref())
    }

    pub fn load(&mut self, scene: &mut SceneRenderer) {
        self.cube = Some(scene.add_dynamic_mesh(&crate::mesh_gen::cube(), Coat::Plain.material()));
        self.paint = Some(scene.add_dynamic_mesh(&crate::mesh_gen::cube(), Coat::Metal.material()));
        let mut known: Vec<((f32, f32, u8), [DynamicMeshId; 3])> = Vec::new();
        for o in self.objects.iter() {
            let Object::Plate { width, depth, cars, .. } = o else { continue };
            // Equal ones share their meshes.
            let key = (*width, *depth, *cars);
            let all = known.iter().find(|k| k.0 == key).map(|k| k.1).unwrap_or_else(|| {
                let [steel, light] = gate_look::pressure(*width, *depth, *cars);
                [(&steel, Coat::Metal), (&light, Coat::Plain), (&light, Coat::Glow)].map(|(m, c)| scene.add_dynamic_mesh(m, c.material()))
            });
            known.push((key, all));
        }
        self.plates = known.into_iter().map(|k| k.1).collect();
    }

    pub fn draw(&self, m: &Moment, views: &mut [Vec<DynamicObject>]) {
        let Some(cube) = self.cube else { return };
        let mut out = Vec::new();
        self.draw_plates(cube, m.view, &mut out);
        for (k, v) in views.iter_mut().enumerate() {
            v.extend_from_slice(&out);
            self.draw_gates(cube, m.view.cars.get(m.first + k).map_or(0, |c| c.closed), v);
        }
    }

    /// Plates and joins: flat on the road, bright while their channel is on.
    fn draw_plates(&self, cube: DynamicMeshId, view: &View, out: &mut Vec<DynamicObject>) {
        let mut flat = |spot: &Spot, across: f32, along: f32, size: Vec3, tint| {
            let turn = Quat::from_rotation_y(spot.heading.to_radians());
            let at = Vec3::from_array(spot.ground) + turn * Vec3::new(across, 0.0, along);
            out.push(DynamicObject { mesh: cube, transform: Mat4::from_scale_rotation_translation(size, turn, at), tint });
        };
        let mut lit = Vec::new();
        let mut meshes = self.plates.iter();
        let (mut plates, mut joins) = (view.plates.iter(), view.joins.iter());
        for o in self.objects.iter() {
            match o {
                Object::Plate { spot, channel, .. } => {
                    let on = plates.next().copied().unwrap_or_default();
                    lit.extend(meshes.next().map(|m| (spot, m, channel_tint(*channel, on), on)));
                }
                Object::Join { spot, width, depth, channel } => {
                    let tint = channel_tint(*channel, joins.next().copied().unwrap_or_default());
                    for side in [-0.5, 0.5] {
                        flat(spot, side * width, 0.0, Vec3::new(0.4, 0.08, *depth), tint);
                        flat(spot, 0.0, side * depth, Vec3::new(*width, 0.08, 0.4), tint);
                    }
                }
                _ => {}
            }
        }
        for (spot, [steel, light, glow], tint, on) in lit {
            let transform = Mat4::from_rotation_translation(Quat::from_rotation_y(spot.heading.to_radians()), Vec3::from_array(spot.ground));
            // Road at night is dark: most of what one sees of it then is this.
            let shine = tint.map(|v| if on { 0.9 * v } else { v });
            // At the depth of the light its shine would be hidden.
            let above = Mat4::from_translation(Vec3::Y * 0.01) * transform;
            for (mesh, transform, tint) in [(*steel, transform, [1.0; 4]), (*light, transform, tint), (*glow, above, shine)] {
                out.push(DynamicObject { mesh, transform, tint });
            }
        }
        for o in self.objects.iter() {
            if let Object::Switch { channel, .. } = o {
                machines::draw_switch(cube, o, view.on & 1 << channel != 0, out);
            }
            machines::draw_jump(cube, o, out);
        }
    }

    /// Two posts that always stand, and between them three bars while the gate is closed for the player of this view.
    fn draw_gates(&self, cube: DynamicMeshId, closed: u64, out: &mut Vec<DynamicObject>) {
        let gates = self.objects.iter().filter_map(|o| if let Object::Gate { spot, width, height, channel, kind, .. } = o { Some((spot, *width, *height, *channel, kind)) } else { None });
        let shut = |i: usize| closed & 1u64.checked_shl(i as u32).unwrap_or(0) != 0;
        if let Some(paint) = self.paint {
            super::fitted::draw_marks(paint, &self.marks, out);
        }
        for (i, (spot, width, height, channel, _)) in gates.enumerate().filter(|(_, g)| !g.4.moves()) {
            let turn = Quat::from_rotation_y(spot.heading.to_radians());
            let mut part = |at: Vec3, size: Vec3, tint| {
                let at = Vec3::from_array(spot.ground) + turn * at;
                out.push(DynamicObject { mesh: cube, transform: Mat4::from_scale_rotation_translation(size, turn, at), tint });
            };
            let shut = shut(i);
            for side in [-0.5, 0.5] {
                part(Vec3::new(side * width, 0.0, 0.0), Vec3::new(0.5, height + 0.3, 0.8), if shut { POST } else { channel_tint(channel, true) });
            }
            if shut {
                for bar in 0..3 {
                    let h = height / 3.0;
                    part(Vec3::new(0.0, bar as f32 * h + 0.15 * h, 0.0), Vec3::new(width, 0.7 * h, 0.5), channel_tint(channel, true));
                }
            }
        }
    }
}
