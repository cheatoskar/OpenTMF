//! The things of a track as a race shows them. The program around the editor makes them; without it they are the boxes of
//! `tmf_place`.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use glam::{Mat4, Quat, Vec2, Vec3};
use tmf_modes::objects::{Object, Spot};
use tmf_modes::portals::{Area, Gate};
use tmf_place::{Hit, Item, Look, World};
use tmf_render::{DynamicMaterial, DynamicMeshId, DynamicObject, PortalLook, PortalQuad, PortalRim, SceneRenderer, TextureImage};
use tmf_scene::Mesh;

use crate::App;

pub trait Models {
    /// For a thing on the origin that looks along +Z; `None`: it has no other look than its boxes.
    fn make(&mut self, scene: &mut SceneRenderer, o: &Object) -> Option<Vec<DynamicObject>>;
    /// [`tmf_place::Placer::fit_portal`] of a race.
    fn fit_portal(&self) -> Option<fn(&World, Hit, Vec3) -> Option<Gate>> {
        None
    }
    /// What the surfaces for portals look like, always the same materials in the same order.
    fn areas(&self, _: &World, _: &[Area]) -> Vec<(DynamicMaterial, Mesh)> {
        Vec::new()
    }
    /// The images of these materials.
    fn texture(&self) -> fn(&str) -> Option<TextureImage> {
        |_| None
    }
}

/// [`Models::texture`]; the threads that load images have no other way to the program around the editor.
static TEXTURE: OnceLock<fn(&str) -> Option<TextureImage>> = OnceLock::new();

pub(crate) fn texture(path: &str) -> Option<TextureImage> {
    TEXTURE.get()?(path)
}

/// The surfaces for portals as they were last made, and for which areas on which track.
#[derive(Default)]
struct Laid {
    of: Option<(Vec<Area>, Arc<World>)>,
    meshes: Vec<DynamicMeshId>,
    shown: Vec<DynamicObject>,
}

#[derive(Default)]
pub(crate) struct Known {
    laid: Laid,
    maker: Option<Box<dyn Models>>,
    /// [`crate::gfx::Gfx::mesh_round`] they belong to.
    round: u32,
    all: HashMap<String, Option<Vec<DynamicObject>>>,
    /// What a click would place, and since when it has this size.
    coming: Option<(String, Instant)>,
}

/// Meshes are not given back before the next scene, so a size that is just being changed gets none.
const REST: Duration = Duration::from_millis(400);
/// What stays free of the memory for such meshes, for the blocks being moved and the car.
const ROOM: usize = 48 << 20;
/// The same for what a click would place, whose width follows the pointer.
const REST_COMING: Duration = Duration::from_millis(150);
const PICKED: [f32; 4] = [1.5, 1.35, 0.55, 1.0];
const COMING: [f32; 4] = [1.1, 1.35, 1.1, 1.0];

fn at_home(o: &Object) -> Object {
    o.moved(Spot { ground: [0.0; 3], heading: 0.0 })
}

fn key(o: &Object) -> String {
    format!("{:?}", at_home(o))
}

impl Known {
    /// The surfaces for portals; empty: they have no other look than their boxes.
    pub(crate) fn surfaces(&self) -> &[DynamicObject] {
        &self.laid.shown
    }

    /// Puts the look of `o` into the picture; `false`: it has none yet.
    pub(crate) fn draw(&self, o: &Object, look: Look, out: &mut Vec<DynamicObject>) -> bool {
        if self.all.is_empty() {
            return false;
        }
        let Some(Some(parts)) = self.all.get(&key(o)) else { return false };
        let s = o.spot();
        let to = Mat4::from_rotation_translation(Quat::from_rotation_y(s.heading.to_radians()), Vec3::from_array(s.ground));
        let by = match look {
            Look::Placed => [1.0; 4],
            Look::Selected => PICKED,
            Look::Coming => COMING,
        };
        out.extend(parts.iter().map(|p| DynamicObject { transform: to * p.transform, tint: std::array::from_fn(|i| p.tint[i] * by[i]), ..*p }));
        true
    }
}

/// Colours of the pairs, so that one finds the partner; a race shows all of them in one colour.
const PAIRS: [[f32; 3]; 6] = [[0.04, 0.4, 1.0], [1.0, 0.5, 0.05], [0.1, 0.9, 0.3], [0.9, 0.1, 0.9], [1.0, 0.85, 0.15], [0.2, 0.95, 1.0]];
const GOLD: [f32; 3] = [1.0, 0.85, 0.0];

fn portal(n: u16, g: &Gate, look: Look) -> PortalQuad {
    let (normal, up) = (Vec3::from_array(g.normal), Vec3::from_array(g.up));
    let k = usize::from(n.saturating_sub(1));
    PortalQuad {
        center: Vec3::from_array(g.center) + normal * 0.05,
        right: up.cross(normal),
        up,
        half: Vec2::from_array(tmf_modes::portals::HALF),
        color: if look == Look::Selected { GOLD } else { PAIRS[k % PAIRS.len()] },
        rim: PortalRim::Plain,
        marks: (k % 8) as u8 + 1,
        look: if look == Look::Coming { PortalLook::Ring } else { PortalLook::Closed },
    }
}

impl App {
    /// The portals of the track, and the one a click would place.
    pub(crate) fn sync_portals(&mut self) {
        if let (Some(p), Some(m)) = (self.placing.as_mut(), &self.models.maker) {
            p.placer.fit_portal = m.fit_portal();
        }
        let Some(g) = self.gfx.as_mut() else { return };
        let shown = self.placing.as_ref().filter(|_| self.drive.is_none() && self.replay.is_none() && self.painter.is_none());
        let quads: Vec<_> = shown.map_or(Vec::new(), |p| p.portals().iter().map(|(n, g, l)| portal(*n, g, *l)).collect());
        g.scene.set_portals(&quads);
    }

    pub fn set_models(&mut self, maker: Box<dyn Models>) {
        let _ = TEXTURE.set(maker.texture());
        self.models = Known { maker: Some(maker), ..Known::default() };
    }

    /// Makes what is on the track and not known yet.
    pub(crate) fn sync_models(&mut self) {
        let (Some(maker), Some(g), Some(p)) = (self.models.maker.as_mut(), self.gfx.as_mut(), self.placing.as_ref()) else { return };
        if std::mem::replace(&mut self.models.round, g.mesh_round) != g.mesh_round {
            self.models.all.clear();
            self.models.laid = Laid::default();
        }
        let coming = p.placer.preview().into_iter().find_map(|i| if let Item::Object(o) = i { Some(o) } else { None }).filter(|_| p.open);
        let new = coming.map(|o| key(&o));
        if new.as_ref() != self.models.coming.as_ref().map(|c| &c.0) {
            self.models.coming = new.map(|k| (k, Instant::now()));
        }
        let coming = coming.filter(|_| self.models.coming.as_ref().is_some_and(|c| c.1.elapsed() >= REST_COMING));
        let rests = self.state.changed_at.is_none_or(|t| t.elapsed() >= REST);
        let (laid, world) = (&mut self.models.laid, &p.placer.world);
        let areas: Vec<Area> = p.placer.plan.areas().collect();
        let same = |(a, w): &(Vec<Area>, Arc<World>)| *a == areas && Arc::ptr_eq(w, world);
        if rests && !laid.of.as_ref().map_or(areas.is_empty(), same) {
            let made = maker.areas(world, &areas);
            laid.shown.clear();
            for (i, (material, mesh)) in made.into_iter().enumerate() {
                match laid.meshes.get(i) {
                    Some(_) if mesh.indices.is_empty() => {}
                    Some(id) => g.scene.replace_dynamic_mesh(*id, &mesh),
                    None => laid.meshes.push(g.scene.add_dynamic_mesh(&mesh, material)),
                }
                if !mesh.indices.is_empty() {
                    laid.shown.push(DynamicObject { mesh: laid.meshes[i], transform: Mat4::IDENTITY, tint: [1.0; 4] });
                }
            }
            laid.of = Some((areas, world.clone()));
        }
        let placed = p.objects().chain(p.doors().iter().copied()).filter(|_| rests);
        for o in placed.chain(coming) {
            let key = key(&o);
            if !self.models.all.contains_key(&key) {
                let made = if g.scene.dynamic_room() > ROOM { maker.make(&mut g.scene, &at_home(&o)) } else { None };
                self.models.all.insert(key, made.filter(|m| !m.is_empty()));
            }
        }
    }
}
