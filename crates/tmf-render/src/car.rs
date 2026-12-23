//! `tmf_scene::CarModel` as dynamic meshes. Transforms follow tmf-scene:
//! body `world = car * part`, wheel
//! `world = car * T(pivot + [0, suspension, 0]) * R_y(steer) * R_x(spin) * part`.
//! Two additions copy the game's per-frame visual update: the body tilts by the feedback
//! springs about its node origin, and the suspension arms are re-aimed from the hub to the (tilted) body.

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

/// Registered car model (visible parts of LOD 0 only).
pub struct CarHandle {
    parts: Vec<PartRef>,
    pivots: [Vec3; 4],
    body_pivot: Vec3,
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
        if self.car_wheels.is_none() {
            self.car_wheels = tyre_layout(&model.wheels);
        }
        let mut parts = Vec::new();
        let mut cache: std::collections::HashMap<(u32, u32), Option<DynamicMeshId>> =
            std::collections::HashMap::new();
        for p in &model.parts {
            if !p.visible || p.lod_level != 0 {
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
        CarHandle {
            parts,
            pivots: model.wheels.map(|w| Vec3::from_array(w.pivot)),
            body_pivot: Vec3::from_array(model.body_pivot),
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

    /// Motion of the body in car space by the feedback springs.
    pub fn body_matrix(&self, tilt: Option<BodyTilt>) -> Mat4 {
        self.tilt_matrix(tilt).unwrap_or(Mat4::IDENTITY)
    }

    fn tilt_matrix(&self, tilt: Option<BodyTilt>) -> Option<Mat4> {
        let r = tilt.map(|t| Mat3::from_rotation_x(t.forward) * Mat3::from_rotation_z(t.side))?;
        Some(Mat4::from_translation(self.body_pivot) * Mat4::from_mat3(r) * Mat4::from_translation(-self.body_pivot))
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
        let tilt_body = self.tilt_matrix(tilt);
        for p in self.parts.iter().filter(|p| !(inside && p.head)) {
            let world = match p.wheel {
                None if p.link.is_some() => auto * self.link_pose(p, &wheels, tilt_body),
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
        let h = CarHandle { parts: vec![part(true, None, Mat4::IDENTITY), head], pivots: [Vec3::ZERO; 4], body_pivot: Vec3::Y };
        let car = CarState { rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() };
        let tilt = Some(BodyTilt { side: 0.3, forward: 0.1 });
        let (mut all, mut seat) = (Vec::new(), Vec::new());
        h.objects_tilted(&car, None, tilt, [1.0; 4], &mut all);
        h.objects_inside(&car, None, tilt, &mut seat);
        assert_eq!((all.len(), seat.len()), (2, 1));
        assert_eq!(seat[0].transform, all[0].transform);
        assert_eq!(seat[0].transform, h.body_matrix(tilt));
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
        };
        let car = CarState { rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() };
        let mut out = Vec::new();
        h.objects_tilted(&car, Some([WheelState::default(); 4]), None, [1.0; 4], &mut out);
        assert!(out[0].transform.abs_diff_eq(transform, 1e-5), "rest pose must be unchanged");

        let mut ws = [WheelState::default(); 4];
        ws[0].suspension = 0.1;
        out.clear();
        h.objects_tilted(&car, Some(ws), Some(BodyTilt { side: 0.2, forward: -0.1 }), [1.0; 4], &mut out);
        let t = &out[0].transform;
        assert!((t.transform_point3(Vec3::ZERO) - (hub_rest + Vec3::new(0.0, 0.1, 0.0))).length() < 1e-5);
        let tilted = Mat4::from_translation(h.body_pivot)
            * Mat4::from_mat3(Mat3::from_rotation_x(-0.1) * Mat3::from_rotation_z(0.2))
            * Mat4::from_translation(-h.body_pivot);
        let end = t.transform_point3(Vec3::new(0.0, 0.0, 0.6));
        let want = tilted.transform_point3(body_rest);
        assert!((end - want).length() < 1e-4, "stretched link must end on the tilted body anchor: {end} vs {want}");
    }

    #[test]
    fn body_tilt_pivots_about_node_origin() {
        let pivot = Vec3::new(0.0, 0.608, 0.161);
        let h = CarHandle { parts: vec![part(true, None, Mat4::IDENTITY), part(false, None, Mat4::IDENTITY)], pivots: [Vec3::ZERO; 4], body_pivot: pivot };
        let car = CarState { rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() };
        let mut out = Vec::new();
        h.objects_tilted(&car, None, Some(BodyTilt { side: 0.3, forward: 0.2 }), [1.0; 4], &mut out);
        assert!((out[0].transform.transform_point3(pivot) - pivot).length() < 1e-6);
        assert!(out[0].transform.transform_point3(pivot + Vec3::Y).distance(pivot + Vec3::Y) > 0.1);
        assert!(out[1].transform.abs_diff_eq(Mat4::IDENTITY, 1e-6), "parts outside the body node stay put");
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
