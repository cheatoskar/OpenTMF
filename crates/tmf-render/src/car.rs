//! `tmf_scene::CarModel` as dynamic meshes. Transforms follow tmf-scene:
//! body `world = car * part`, wheel
//! `world = car * T(pivot + [0, suspension, 0]) * R_y(steer) * R_x(spin) * part`.
//! Additions copy the game's per-frame visual update: the feedback springs tilt the driver's
//! head, a running turbo pitches the body, and the suspension arms are re-aimed from the hub to the moved body.

use glam::{Mat3, Mat4, Quat, Vec3};
use tmf_scene::{BodyTilt, CarModel, CarState, WheelState};

use crate::material::surface_color;
use crate::renderer::{
    DynamicMaterial, DynamicMeshId, DynamicObject, SceneRenderer, material_setup,
};

/// A suspension part (`CSceneVehicleStruct` chunk 0a039009: arm, strut, drive shaft): its origin sits on the hub
/// and its +Z axis points at an anchor on the body.
struct Link {
    wheel: usize,
    /// Drive shaft (`flag_b` in the struct): scaled along its axis to span hub and body.
    stretch: bool,
    /// Origin at rest (car space), on the hub side.
    hub_rest: Vec3,
    /// Body-side end at rest: origin plus the mesh length along the part's +Z axis.
    body_rest: Vec3,
    /// Rest orientation relative to the canonical frame of the rest direction (identity in the stock car).
    rest_fix: Mat3,
}

struct PartRef {
    mesh: DynamicMeshId,
    wheel: Option<u8>,
    spins: bool,
    body: bool,
    link: Option<Link>,
    /// The driver's helmet (`1PilHead`; some skins spell it `1PiHead`), in the way of a camera in the seat.
    head: bool,
    transform: Mat4,
}

/// Registered car model: the visible parts of one level of detail.
pub struct CarHandle {
    parts: Vec<PartRef>,
    pivots: [Vec3; 4],
    body_pivot: Vec3,
    /// Origin of the head's node in car space.
    head_pivot: Vec3,
    /// Largest half side of the box around the car at rest, in car space.
    half_extent: f32,
}

/// Full pitch of the body during a turbo (radians, constant @00b9f200) and the random part of every frame (@00b9f1f8).
const TURBO_PITCH: f32 = 0.049_087_387;
const TURBO_SHAKE: f32 = 0.005;

/// Upward pitch of the body at the elapsed share `p` of a turbo, as analysis of the original executable @007c1a40
/// has it: up within the first 0.3, held, back within the last 0.3.
fn turbo_pitch(p: f32) -> f32 {
    let quarter = std::f32::consts::FRAC_PI_2;
    TURBO_PITCH
        * match p {
            p if p <= 0.0 || p >= 1.0 => 0.0,
            p if p < 0.3 => (p * quarter / 0.3).sin(),
            p if p <= 0.7 => 1.0,
            p => 1.0 - ((p - 0.7) * quarter / 0.3).sin(),
        }
}

/// The game draws a random number per frame; taken from the progress instead, a frame drawn twice stays the same.
fn turbo_shake(p: f32) -> f32 {
    if p <= 0.0 || p >= 1.0 {
        return 0.0;
    }
    let mut h = p.to_bits().wrapping_mul(0x9e37_79b1);
    h = (h ^ (h >> 15)).wrapping_mul(0x85eb_ca77);
    h ^= h >> 13;
    TURBO_SHAKE * (h as f32 / u32::MAX as f32 * 2.0 - 1.0)
}

fn turn_about(pivot: Vec3, r: Mat3) -> Mat4 {
    Mat4::from_translation(pivot) * Mat4::from_mat3(r) * Mat4::from_translation(-pivot)
}

/// Orientation matrix from the direction of view and up = +Y, as in the game: columns left (`up x dir`), up-ish, direction of view.
fn aim_frame(dir: Vec3) -> Mat3 {
    let x = Vec3::Y.cross(dir);
    let x = if x.length_squared() > 1e-12 { x.normalize() } else { Vec3::X };
    Mat3::from_cols(x, dir.cross(x), dir)
}

/// Part name "<lod><FL|FR|RR|RL><ArmBot|ArmTop|ArmDir|Susp|Cardan>" -> (wheel index, drive shaft).
fn link_kind(name: &str) -> Option<(usize, bool)> {
    let rest = name.trim_start_matches(|c: char| c.is_ascii_digit());
    let wheel = ["FL", "FR", "RR", "RL"].iter().position(|w| rest.starts_with(w))?;
    match &rest[2..] {
        "ArmBot" | "ArmTop" | "ArmDir" | "Susp" => Some((wheel, false)),
        "Cardan" => Some((wheel, true)),
        _ => None,
    }
}

impl SceneRenderer {
    /// Textures come from the texture source of the current scene, so call after `load_scene`.
    pub fn add_car_model(&mut self, model: &CarModel) -> CarHandle {
        self.add_car_level(model, 0)
    }

    /// The coarser levels of a car for [`SceneRenderer::pick_crowd`], the finest of them first; empty for a car without.
    pub fn add_coarse_car(&mut self, model: &CarModel) -> Vec<CarHandle> {
        let last = model.parts.iter().filter(|p| p.visible).map(|p| p.lod_level).max().unwrap_or(0);
        (1..=last).map(|level| self.add_car_level(model, level)).filter(|c| c.part_count() > 0).collect()
    }

    fn add_car_level(&mut self, model: &CarModel, level: u32) -> CarHandle {
        if self.car_wheels.is_none() {
            self.car_wheels = tyre_layout(&model.wheels);
        }
        let mut parts = Vec::new();
        let (mut low, mut high) = (Vec3::MAX, Vec3::MIN);
        let mut cache: std::collections::HashMap<(u32, u32), Option<DynamicMeshId>> =
            std::collections::HashMap::new();
        for p in &model.parts {
            if !p.visible || p.lod_level != level {
                continue;
            }
            let Some(mesh) = model.meshes.get(p.mesh as usize) else {
                continue;
            };
            if mesh.indices.is_empty() {
                continue;
            }
            let key = (p.mesh, p.material);
            let id = match cache.get(&key) {
                Some(id) => *id,
                None => {
                    let mat = model.materials.get(p.material as usize);
                    let (class, texture, color) = match mat {
                        Some(m) => {
                            let (class, tex) = match &self.source {
                                Some(s) => material_setup(s.as_ref(), m),
                                None => (Some(crate::MaterialClass::Opaque), None),
                            };
                            let c = surface_color(m.surface_id, m.water);
                            let color = if tex.is_some() {
                                [1.0; 4]
                            } else {
                                [c[0], c[1], c[2], 1.0]
                            };
                            (class, tex, color)
                        }
                        None => (
                            Some(crate::MaterialClass::Opaque),
                            None,
                            [0.8, 0.8, 0.8, 1.0],
                        ),
                    };
                    let id = class.map(|class| {
                        self.add_dynamic_mesh(
                            mesh,
                            DynamicMaterial {
                                class,
                                color,
                                texture,
                            },
                        )
                    });
                    if let (Some(id), Some(m), Some(s)) = (id, mat, self.source.clone())
                        && let Some(d) = crate::renderer::describe(s.as_ref(), m)
                    {
                        self.set_car_paint(id, &d);
                    }
                    cache.insert(key, id);
                    id
                }
            };
            let Some(id) = id else { continue };
            let transform = Mat4::from_cols_array_2d(&p.transform);
            let pivot = p.wheel.and_then(|w| model.wheels.get(usize::from(w))).map_or(Vec3::ZERO, |w| Vec3::from_array(w.pivot));
            for v in &mesh.vertices {
                let at = pivot + transform.transform_point3(Vec3::from_array(v.position));
                (low, high) = (low.min(at), high.max(at));
            }
            let link = match (p.wheel, link_kind(&p.name)) {
                (None, Some((wheel, stretch))) => {
                    let (rot, hub_rest) = (Mat3::from_mat4(transform), transform.w_axis.truncate());
                    let reach = mesh.vertices.iter().map(|v| v.position[2]).fold(0.0f32, f32::max);
                    let body_rest = hub_rest + rot * Vec3::new(0.0, 0.0, reach);
                    (reach > 1e-4).then(|| Link {
                        wheel,
                        stretch,
                        hub_rest,
                        body_rest,
                        rest_fix: aim_frame(rot.z_axis.normalize()).transpose() * rot,
                    })
                }
                _ => None,
            };
            parts.push(PartRef { mesh: id, wheel: p.wheel, spins: p.spins, body: p.body, link, head: p.name.ends_with("Head"), transform });
        }
        let head_pivot = parts.iter().find(|p| p.head).map_or(Vec3::ZERO, |p| p.transform.w_axis.truncate());
        CarHandle {
            parts,
            pivots: model.wheels.map(|w| Vec3::from_array(w.pivot)),
            body_pivot: Vec3::from_array(model.body_pivot),
            head_pivot,
            half_extent: (high - low).max_element().max(0.0) * 0.5,
        }
    }
}

impl CarHandle {
    /// Car-to-world matrix of a car state, for `SceneRenderer::set_headlight_pose`.
    pub fn car_matrix(car: &CarState) -> Mat4 {
        Mat4::from_rotation_translation(
            Quat::from_array(car.rotation).normalize(),
            Vec3::from_array(car.position),
        )
    }

    pub fn half_extent(&self) -> f32 {
        self.half_extent
    }

    pub fn part_count(&self) -> usize {
        self.parts.len()
    }

    pub fn objects(
        &self,
        car: &CarState,
        wheels: Option<[WheelState; 4]>,
        tint: [f32; 4],
        out: &mut Vec<DynamicObject>,
    ) {
        self.objects_tilted(car, wheels, None, tint, out);
    }

    /// As [`CarHandle::objects`] with the body tilt of `Simulation::body_tilt`.
    pub fn objects_tilted(
        &self,
        car: &CarState,
        wheels: Option<[WheelState; 4]>,
        tilt: Option<BodyTilt>,
        tint: [f32; 4],
        out: &mut Vec<DynamicObject>,
    ) {
        self.push_parts(car, wheels, tilt, tint, false, out);
    }

    /// The car seen from the driver's seat: without the driver's head.
    pub fn objects_inside(&self, car: &CarState, wheels: Option<[WheelState; 4]>, tilt: Option<BodyTilt>, out: &mut Vec<DynamicObject>) {
        self.push_parts(car, wheels, tilt, [1.0; 4], true, out);
    }

    /// Motion of the body in car space for a camera in it: without the shaking of a turbo.
    pub fn body_matrix(&self, tilt: Option<BodyTilt>) -> Mat4 {
        self.pitched(tilt.map_or(0.0, |t| turbo_pitch(t.turbo))).unwrap_or(Mat4::IDENTITY)
    }

    /// `None` at rest, so that nothing moves by a rounding error.
    fn pitched(&self, up: f32) -> Option<Mat4> {
        (up != 0.0).then(|| turn_about(self.body_pivot, Mat3::from_rotation_x(-up)))
    }

    fn head_matrix(&self, t: BodyTilt) -> Option<Mat4> {
        (t.forward != 0.0 || t.side != 0.0)
            .then(|| turn_about(self.head_pivot, Mat3::from_rotation_x(t.forward) * Mat3::from_rotation_z(t.side)))
    }

    fn push_parts(
        &self,
        car: &CarState,
        wheels: Option<[WheelState; 4]>,
        tilt: Option<BodyTilt>,
        tint: [f32; 4],
        inside: bool,
        out: &mut Vec<DynamicObject>,
    ) {
        let auto = Mat4::from_rotation_translation(
            Quat::from_array(car.rotation).normalize(),
            Vec3::from_array(car.position),
        );
        let wheels = wheels.unwrap_or_default();
        let tilt_body = tilt.and_then(|t| self.pitched(turbo_pitch(t.turbo) + turbo_shake(t.turbo)));
        let tilt_head = tilt.and_then(|t| self.head_matrix(t));
        for p in self.parts.iter().filter(|p| !(inside && p.head)) {
            let world = match p.wheel {
                None if p.link.is_some() => auto * self.link_pose(p, &wheels, tilt_body),
                None if p.head => auto * tilt_head.unwrap_or(Mat4::IDENTITY) * p.transform,
                None if p.body => auto * tilt_body.unwrap_or(Mat4::IDENTITY) * p.transform,
                None => auto * p.transform,
                Some(i) => {
                    let i = usize::from(i).min(3);
                    let s = wheels[i];
                    let rad =
                        Mat4::from_translation(self.pivots[i] + Vec3::new(0.0, s.suspension, 0.0))
                            * Mat4::from_rotation_y(s.steer)
                            * Mat4::from_rotation_x(if p.spins { s.spin } else { 0.0 });
                    auto * rad * p.transform
                }
            };
            out.push(DynamicObject {
                mesh: p.mesh,
                transform: world,
                tint,
            });
        }
    }

    /// Car-space pose of a suspension part, as the game's per-frame vehicle update computes it:
    /// origin on the moved hub, +Z towards the body anchor, drive shafts stretched to the distance.
    fn link_pose(&self, p: &PartRef, wheels: &[WheelState; 4], tilt_body: Option<Mat4>) -> Mat4 {
        let Some(l) = p.link.as_ref() else { return p.transform };
        let s = wheels[l.wheel];
        let pivot = self.pivots[l.wheel];
        let hub = Mat4::from_translation(pivot + Vec3::new(0.0, s.suspension, 0.0)) * Mat4::from_rotation_y(s.steer);
        let from = hub.transform_point3(l.hub_rest - pivot);
        let to = tilt_body.map_or(l.body_rest, |t| t.transform_point3(l.body_rest));
        let span = to - from;
        let len = span.length();
        let rest_len = (l.body_rest - l.hub_rest).length();
        if len < 1e-5 || rest_len < 1e-5 {
            return p.transform;
        }
        let k = if l.stretch { len / rest_len } else { 1.0 };
        let m = aim_frame(span / len) * Mat3::from_diagonal(Vec3::new(1.0, 1.0, k)) * l.rest_fix;
        Mat4::from_cols(m.x_axis.extend(0.0), m.y_axis.extend(0.0), m.z_axis.extend(0.0), from.extend(1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_transform_follows_formula() {
        let h = CarHandle {
            parts: vec![
                PartRef {
                    mesh: DynamicMeshId(0),
                    wheel: None,
                    spins: false,
                    body: false,
                    link: None,
                    head: false,
                    transform: Mat4::IDENTITY,
                },
                PartRef {
                    mesh: DynamicMeshId(1),
                    wheel: Some(0),
                    spins: true,
                    body: false,
                    link: None,
                    head: false,
                    transform: Mat4::IDENTITY,
                },
            ],
            pivots: [
                Vec3::new(0.8, 0.3, 1.78),
                Vec3::ZERO,
                Vec3::ZERO,
                Vec3::ZERO,
            ],
            body_pivot: Vec3::ZERO,
            head_pivot: Vec3::ZERO, half_extent: 0.0,
        };
        let car = CarState {
            position: [10.0, 0.0, 0.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            ..Default::default()
        };
        let mut ws = [WheelState::default(); 4];
        ws[0].suspension = 0.1;
        ws[0].steer = std::f32::consts::FRAC_PI_2;
        let mut out = Vec::new();
        h.objects(&car, Some(ws), [1.0; 4], &mut out);
        assert_eq!(out.len(), 2);
        let wheel_center = out[1].transform.transform_point3(Vec3::ZERO);
        assert!((wheel_center - Vec3::new(10.8, 0.4, 1.78)).length() < 1e-5);
        // steering left turns local +Z towards +X
        let fwd = out[1].transform.transform_vector3(Vec3::Z);
        assert!((fwd - Vec3::X).length() < 1e-5);
    }

    #[test]
    fn the_seat_view_leaves_out_the_head_only() {
        let mut head = part(false, None, Mat4::IDENTITY);
        head.head = true;
        let h = CarHandle { parts: vec![part(true, None, Mat4::IDENTITY), head], pivots: [Vec3::ZERO; 4], body_pivot: Vec3::Y, head_pivot: Vec3::Y, half_extent: 0.0 };
        let car = CarState { rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() };
        let tilt = Some(BodyTilt { side: 0.3, forward: 0.1, turbo: 0.5 });
        let (mut all, mut seat) = (Vec::new(), Vec::new());
        h.objects_tilted(&car, None, tilt, [1.0; 4], &mut all);
        h.objects_inside(&car, None, tilt, &mut seat);
        assert_eq!((all.len(), seat.len()), (2, 1));
        assert_eq!(seat[0].transform, all[0].transform);
        assert!(seat[0].transform.abs_diff_eq(h.body_matrix(tilt), 2.0 * TURBO_SHAKE), "the camera sits still in the shaking body");
        assert_eq!(h.body_matrix(None), Mat4::IDENTITY);
    }

    fn part(body: bool, link: Option<Link>, transform: Mat4) -> PartRef {
        PartRef { mesh: DynamicMeshId(0), wheel: None, spins: false, body, link, head: false, transform }
    }

    #[test]
    fn link_reproduces_rest_pose_and_follows_hub_and_body() {
        let dir = Vec3::new(-0.8, 0.1, -0.3).normalize();
        let rot = aim_frame(dir) * Mat3::from_rotation_z(0.2);
        let hub_rest = Vec3::new(0.8, 0.3, 1.78);
        let transform = Mat4::from_cols(rot.x_axis.extend(0.0), rot.y_axis.extend(0.0), rot.z_axis.extend(0.0), hub_rest.extend(1.0));
        let body_rest = hub_rest + rot * Vec3::new(0.0, 0.0, 0.6);
        let link = Link { wheel: 0, stretch: true, hub_rest, body_rest, rest_fix: aim_frame(rot.z_axis).transpose() * rot };
        let h = CarHandle {
            parts: vec![part(false, Some(link), transform)],
            pivots: [hub_rest, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO],
            body_pivot: Vec3::new(0.0, 0.6, 0.16),
            head_pivot: Vec3::ZERO, half_extent: 0.0,
        };
        let car = CarState { rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() };
        let mut out = Vec::new();
        h.objects_tilted(&car, Some([WheelState::default(); 4]), None, [1.0; 4], &mut out);
        assert!(out[0].transform.abs_diff_eq(transform, 1e-5), "rest pose must be unchanged");

        let mut ws = [WheelState::default(); 4];
        ws[0].suspension = 0.1;
        out.clear();
        h.objects_tilted(&car, Some(ws), Some(BodyTilt { side: 0.2, forward: -0.1, turbo: 0.5 }), [1.0; 4], &mut out);
        let t = &out[0].transform;
        assert!((t.transform_point3(Vec3::ZERO) - (hub_rest + Vec3::new(0.0, 0.1, 0.0))).length() < 1e-5);
        let tilted = Mat4::from_translation(h.body_pivot)
            * Mat4::from_rotation_x(-turbo_pitch(0.5) - turbo_shake(0.5))
            * Mat4::from_translation(-h.body_pivot);
        let end = t.transform_point3(Vec3::new(0.0, 0.0, 0.6));
        let want = tilted.transform_point3(body_rest);
        assert!((end - want).length() < 1e-4, "stretched link must end on the pitched body anchor: {end} vs {want}");
    }

    /// Body, head and another part.
    fn driven(tilt: BodyTilt) -> [Mat4; 3] {
        let mut head = part(false, None, Mat4::from_translation(HEAD));
        head.head = true;
        let h = CarHandle { parts: vec![part(true, None, Mat4::IDENTITY), head, part(false, None, Mat4::IDENTITY)], pivots: [Vec3::ZERO; 4], body_pivot: BODY, head_pivot: HEAD, half_extent: 0.0 };
        let car = CarState { rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() };
        let mut out = Vec::new();
        h.objects_tilted(&car, None, Some(tilt), [1.0; 4], &mut out);
        std::array::from_fn(|i| out[i].transform)
    }

    const BODY: Vec3 = Vec3::new(0.0, 0.608, 0.161);
    const HEAD: Vec3 = Vec3::new(0.0, 0.7, -0.25);

    /// At a wall both springs reach their limit of 1 rad. In the game the driver's head takes that, not the body.
    #[test]
    fn the_springs_move_the_head_and_leave_the_body() {
        let [body, head, rest] = driven(BodyTilt { side: 1.0, forward: 0.2, turbo: 0.0 });
        assert_eq!((body, rest), (Mat4::IDENTITY, Mat4::IDENTITY));
        assert!((head.transform_point3(Vec3::ZERO) - HEAD).length() < 1e-6, "it turns about its own node");
        let up = Mat3::from_rotation_x(0.2) * Mat3::from_rotation_z(1.0) * Vec3::Y;
        assert!((head.transform_vector3(Vec3::Y) - up).length() < 1e-6);
        assert!(up.x < 0.0, "a force to the left throws the head to the right");
    }

    #[test]
    fn a_turbo_lifts_the_nose_and_shakes_the_body() {
        let at = |turbo: f32| driven(BodyTilt { turbo, ..Default::default() });
        for (p, degrees) in [(0.1, 1.41), (0.3, 2.81), (0.5, 2.81), (0.7, 2.81), (0.9, 0.38)] {
            let [body, head, rest] = at(p);
            let nose = body.transform_vector3(Vec3::Z).y.asin();
            assert!((nose - f32::to_radians(degrees)).abs() < TURBO_SHAKE + 1e-4, "{p}: {}", nose.to_degrees());
            assert!((body.transform_point3(BODY) - BODY).length() < 1e-6);
            assert_eq!((head, rest), (Mat4::from_translation(HEAD), Mat4::IDENTITY));
        }
        assert_ne!(at(0.5)[0], at(0.501)[0], "it shakes while held");
    }

    #[test]
    fn a_car_at_rest_keeps_every_bit_of_its_pose() {
        assert_eq!(driven(BodyTilt::default()), [Mat4::IDENTITY, Mat4::from_translation(HEAD), Mat4::IDENTITY]);
    }
}

/// TMVS `CarPose` tyres (pipeline.h:85-95): front axle, rear axle (along forward), half the track, contact height
/// (along up), metres from the car's origin.
fn tyre_layout(wheels: &[tmf_scene::CarWheel; 4]) -> Option<[f32; 4]> {
    let axle = |front: bool| {
        let w: Vec<_> = wheels.iter().filter(|w| w.front == front).collect();
        (!w.is_empty()).then(|| w.iter().map(|w| w.pivot[2]).sum::<f32>() / w.len() as f32)
    };
    let half_track = wheels.iter().map(|w| w.pivot[0].abs()).sum::<f32>() / 4.0;
    let contact = wheels.iter().map(|w| w.pivot[1] - w.radius).sum::<f32>() / 4.0;
    Some([axle(true)?, axle(false)?, half_track, contact]).filter(|_| half_track > 0.1)
}
