//! The things of a track for the track editor, drawn as at the start of a race.

use std::time::Instant;

use tmf_modes::CarView;
use tmf_modes::items::BoxSpot;
use tmf_modes::objects::Object;

use super::coop::Signs;
use super::items::Items;
use super::machines::Machines;
use super::*;

pub struct Models;

impl tmf_editor_app::models::Models for Models {
    fn fit_portal(&self) -> Option<fn(&tmf_place::World, tmf_place::Hit, glam::Vec3) -> Option<tmf_modes::portals::Gate>> {
        Some(portal::placed)
    }

    fn areas(&self, world: &tmf_place::World, areas: &[tmf_modes::portals::Area]) -> Vec<(tmf_render::DynamicMaterial, tmf_scene::Mesh)> {
        portal::panel::in_editor(world, areas)
    }

    fn texture(&self) -> fn(&str) -> Option<tmf_render::TextureImage> {
        portal::panel::texture
    }

    fn make(&mut self, scene: &mut SceneRenderer, o: &Object) -> Option<Vec<DynamicObject>> {
        let mut course = Course::default();
        course.objects.add(*o).ok()?;
        let shut = CarView { closed: !0, ..Default::default() };
        let view = View { boxes: vec![true], cars: vec![shut], plates: vec![false], ..Default::default() };
        let m = Moment { now: Instant::now(), time: 0.0, view: &view, was: &view, alpha: 0.0, flight: 0.0, cars: &[], first: 0, seats: 1, columns: &[0.0; MAX_PLAYERS] };
        let mut out = [Vec::new()];
        match o {
            Object::ItemBox { ground } => {
                let mut items = Items::new(None, 1);
                items.rows = vec![BoxSpot { ground: *ground, up: [0.0, 1.0, 0.0] }];
                items.load(scene);
                items.draw(&m, &mut out, &mut Out::default());
            }
            Object::Cube { .. } | Object::Tower { .. } | Object::Gravity { .. } => {
                let mut devices = devices::shown(&course, None, 0, false);
                devices.load(scene);
                devices.draw(&m, &mut out, &mut Out::default());
            }
            _ => {
                let mut machines = Machines::new(&course, true, true);
                let mut signs = Signs::new(&course, None);
                machines.load(scene);
                signs.load(scene);
                machines.draw(&view, 0, 0.0, &[], &mut out, |_| {});
                signs.draw(&m, &mut out);
            }
        }
        let [out] = out;
        Some(out)
    }
}
