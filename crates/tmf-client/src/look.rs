//! Looking around with the right stick or the mouse, and the driver's seat (experiment `firstperson`). Pure maths; the
//! hooks are in `sicht.rs`.
//!
//! Angles are offsets to the camera of the frame: `yaw` > 0 turns left (right-handed, right = -X), `pitch` > 0 up.

use crate::input::steer_curve;
use glam::{Mat4, Quat, Vec3};
use std::f32::consts::PI;
use tmf_scene::{CameraPose, CarState};

const STICK_DEAD_ZONE: f32 = 0.15;
/// Full stick deflection as an angle (not aiming).
const STICK_YAW: f32 = 0.9 * PI;
const STICK_PITCH: f32 = 0.7;
/// Aiming: turn rate at full deflection (rad/s).
const AIM_RATE: f32 = 2.4;
/// The view follows the stick and falls back with these rates (1/s).
const FOLLOW: f32 = 12.0;
const RETURN: f32 = 5.0;
/// Seconds without input until the view returns: after the mouse, and while aiming.
const HOLD_MOUSE: f32 = 0.8;
const HOLD_AIM: f32 = 1.5;
/// How far the head turns in the seat.
const HEAD_YAW: f32 = 2.6;
const PITCH_DOWN: f32 = -1.2;
const PITCH_UP: f32 = 1.2;
/// Turn per window height of mouse travel (rad).
pub const MOUSE_TURN: f32 = 1.6;
/// Point above the car's origin the outside cameras turn around.
const PIVOT: Vec3 = Vec3::new(0.0, 0.9, 0.0);
/// The windscreen frame is closer to the eye than the near plane of the race cameras.
const SEAT_NEAR: f32 = 0.05;

#[derive(Clone, Copy, Debug, Default)]
pub struct LookInput {
    /// Raw right stick, x right, y up.
    pub stick: [f32; 2],
    /// Mouse travel of the frame in radians, x right, y down.
    pub mouse: [f32; 2],
    /// Portals are aimed with the view: the stick turns at a rate and the view stays longer.
    pub aim: bool,
    pub inside: bool,
    /// The key for a closer look is held.
    pub zoom: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    pub yaw: f32,
    pub pitch: f32,
    idle: f32,
    hold: f32,
    /// Direction in the world the view had in the last frame, as long as the mouse or the aiming stick has it: the car
    /// turns below it.
    seen: Option<Vec3>,
}

fn approach(rate: f32, dt: f32) -> f32 {
    1.0 - (-rate * dt).exp()
}

/// Same angle in (-pi, pi].
fn wrapped(a: f32) -> f32 {
    crate::camera::angle_diff(0.0, a)
}

/// What the view turns around. Outside the world's up; on a wall or upside down (the game's cameras roll with the car) the
/// camera's.
fn axis(up: Vec3, inside: bool) -> Vec3 {
    if inside {
        return up;
    }
    let w = ((up.y - 0.3) / 0.5).clamp(0.0, 1.0);
    up.lerp(Vec3::Y, w).normalize_or(up)
}

impl Look {
    /// Before [`Self::update`]: while the player looks around, the angles follow from where the view was, not from the car.
    pub fn keep(&mut self, pose: &CameraPose, inside: bool) {
        let Some(seen) = self.seen.take().filter(|_| self.hold > 0.0 && self.idle <= self.hold) else { return };
        let axis = axis(Vec3::from_array(pose.up), inside);
        let flat = |v: Vec3| (v - axis * v.dot(axis)).try_normalize();
        let steep = |v: Vec3| v.dot(axis).clamp(-1.0, 1.0).asin();
        // Outside with a rolled camera `turn` tilts around a slanted axis: one step is not exact and the view would drift.
        for _ in 0..4 {
            let now = Vec3::from_array(self.turn(pose, Vec3::ZERO, inside).forward);
            let (Some(a), Some(b)) = (flat(now), flat(seen)) else { return };
            self.yaw = wrapped(self.yaw + a.cross(b).dot(axis).atan2(a.dot(b)));
            self.pitch += steep(seen) - steep(now);
        }
    }

    /// After [`Self::turn`].
    pub fn saw(&mut self, turned: &CameraPose) {
        self.seen = (!self.is_rest()).then(|| Vec3::from_array(turned.forward));
    }

    /// The car was put elsewhere, or went through a portal: the view goes along with it.
    pub fn moved(&mut self) {
        self.seen = None;
    }

    pub fn update(&mut self, dt: f32, i: &LookInput) {
        let dt = dt.clamp(0.0, 0.1);
        let [x, y] = i.stick.map(|v| steer_curve(v.clamp(-1.0, 1.0), STICK_DEAD_ZONE, 1.0));
        let stick = x != 0.0 || y != 0.0;
        let mouse = i.mouse != [0.0; 2];
        if stick && i.aim {
            self.yaw -= x * x.abs() * AIM_RATE * dt;
            self.pitch += y * y.abs() * AIM_RATE * dt;
        } else if stick {
            let k = approach(FOLLOW, dt);
            let yaw = -x * if i.inside { HEAD_YAW } else { STICK_YAW };
            self.yaw += (yaw - self.yaw) * k;
            self.pitch += (y * STICK_PITCH - self.pitch) * k;
        }
        self.yaw -= i.mouse[0];
        self.pitch -= i.mouse[1];
        self.yaw = if i.inside { self.yaw.clamp(-HEAD_YAW, HEAD_YAW) } else { wrapped(self.yaw) };
        self.pitch = self.pitch.clamp(PITCH_DOWN, PITCH_UP);
        if stick || mouse {
            self.idle = 0.0;
            self.hold = if i.aim {
                HOLD_AIM
            } else if mouse {
                HOLD_MOUSE
            } else {
                0.0
            };
            return;
        }
        self.idle += dt;
        if self.idle > self.hold {
            let k = 1.0 - approach(RETURN, dt);
            self.yaw *= k;
            self.pitch *= k;
            if self.yaw.abs() < 1e-3 && self.pitch.abs() < 1e-3 {
                (self.yaw, self.pitch) = (0.0, 0.0);
            }
        }
    }

    pub fn is_rest(&self) -> bool {
        self.yaw == 0.0 && self.pitch == 0.0
    }

    /// `pose` with the view turned. Inside, the head turns in place. Outside, the camera moves around the car; looking up
    /// it stays where it is, otherwise it would go under the road.
    pub fn turn(&self, pose: &CameraPose, car: Vec3, inside: bool) -> CameraPose {
        if self.is_rest() {
            return *pose;
        }
        let v = Vec3::from_array;
        let (mut pos, mut fwd, mut up) = (v(pose.position), v(pose.forward), v(pose.up));
        let pivot = car + PIVOT;
        let axis = axis(up, inside);
        let q = Quat::from_axis_angle(axis, self.yaw);
        (fwd, up) = (q * fwd, q * up);
        if !inside {
            pos = pivot + q * (pos - pivot);
        }
        let right = fwd.cross(up).normalize_or(Vec3::NEG_X);
        // Outside the camera already looks down on the car: keep the sum short of straight down or up.
        let steep = fwd.dot(axis).clamp(-1.0, 1.0).asin();
        let pitch = if inside { self.pitch } else { (steep + self.pitch).clamp(-1.4, 1.4) - steep };
        let p = Quat::from_axis_angle(right, pitch);
        (fwd, up) = (p * fwd, p * up);
        if !inside && pitch < 0.0 {
            pos = pivot + p * (pos - pivot);
        }
        let rot = (p * q * Quat::from_array(pose.rotation)).normalize();
        CameraPose { position: pos.to_array(), rotation: rot.to_array(), forward: fwd.to_array(), up: up.to_array(), ..*pose }
    }
}

/// Eye of the driver in car coordinates (left = +X), by pack name of the environment.
///
/// Stadium: the driver's helmet (`1PilHead` of StadiumCar.Solid: y 0.68..1.02, z -0.44..-0.07). The others have no driver;
/// their seats are those of TMFOXR (MIT, Copyright (c) 2026 jiink, `TMFOXR.defaults.ini`), given there as right/up/forward
/// from the internal camera (0, 1.5, 0.7).
pub fn seat(pack: &str) -> Vec3 {
    let (x, y, z) = match pack {
        "Island" => (0.43, 0.95, -0.05),
        "Speed" => (0.43, 1.41, 0.10),
        "Rally" => (0.43, 1.26, 0.30),
        "Bay" => (0.47, 1.36, 0.10),
        "Coast" => (0.43, 1.09, -0.28),
        "Alpine" => (0.43, 1.70, -0.01),
        _ => (0.0, 0.98, -0.10),
    };
    Vec3::new(x, y, z)
}

/// The driver's view through a spin-out: it keeps the direction it had, then goes back to the car's, as the race cameras
/// do (`modes::Held`).
#[derive(Clone, Copy, Debug, Default)]
pub struct Steady(Option<(Quat, f32)>);

/// Seconds the view takes to go back.
const STEADY_BACK: f32 = 0.4;

impl Steady {
    /// The rotation to look along this frame.
    pub fn rotation(&mut self, car: Quat, spinning: bool, dt: f32) -> Quat {
        let Some((kept, age)) = &mut self.0 else {
            if spinning {
                self.0 = Some((car, 0.0));
            }
            return car;
        };
        *age = if spinning { 0.0 } else { *age + dt };
        let t = *age / STEADY_BACK;
        if t >= 1.0 {
            self.0 = None;
            return car;
        }
        kept.slerp(car, t * t * (3.0 - 2.0 * t))
    }

    /// The car was put elsewhere.
    pub fn drop_hold(&mut self) {
        self.0 = None;
    }
}

/// View from the seat. `body`: tilt of the body in car space, which the drawn cockpit has too.
pub fn seat_pose(car: &CarState, seat: Vec3, body: Mat4) -> CameraPose {
    let car_rot = Quat::from_array(car.rotation).normalize();
    let rot = (car_rot * Quat::from_mat4(&body)).normalize();
    CameraPose {
        position: (Vec3::from_array(car.position) + car_rot * body.transform_point3(seat)).to_array(),
        rotation: rot.to_array(),
        forward: (rot * Vec3::Z).to_array(),
        up: (rot * Vec3::Y).to_array(),
        fov_deg: crate::camera::INTERNAL_FOV_DEG,
        near: Some(SEAT_NEAR),
        far: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn behind() -> CameraPose {
        CameraPose {
            position: [0.0, 3.0, -7.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            forward: [0.0, 0.0, 1.0],
            up: [0.0, 1.0, 0.0],
            fov_deg: 75.0,
            near: None,
            far: None,
        }
    }

    fn run(l: &mut Look, i: LookInput, secs: f32) {
        for _ in 0..(secs * 100.0) as u32 {
            l.update(0.01, &i);
        }
    }

    #[test]
    fn stick_right_looks_right_and_returns_softly() {
        let mut l = Look::default();
        run(&mut l, LookInput { stick: [1.0, 0.0], ..Default::default() }, 1.0);
        assert!((l.yaw + STICK_YAW).abs() < 0.01, "{l:?}");
        let fwd = Vec3::from_array(Look { yaw: -0.5, ..Default::default() }.turn(&behind(), Vec3::ZERO, true).forward);
        assert!(fwd.x < 0.0, "right is -X: {fwd}");
        let before = l.yaw;
        run(&mut l, LookInput::default(), 0.1);
        assert!(l.yaw.abs() < before.abs() && l.yaw.abs() > 0.4 * before.abs(), "no jump: {l:?}");
        run(&mut l, LookInput::default(), 3.0);
        assert!(l.is_rest());
    }

    #[test]
    fn mouse_view_stays_for_a_moment_and_aiming_holds_longer() {
        let mut l = Look::default();
        l.update(0.01, &LookInput { mouse: [0.5, -0.2], ..Default::default() });
        assert!((l.yaw + 0.5).abs() < 1e-6 && (l.pitch - 0.2).abs() < 1e-6);
        let turned = l;
        run(&mut l, LookInput::default(), 0.7);
        assert_eq!((l.yaw, l.pitch), (turned.yaw, turned.pitch));
        run(&mut l, LookInput::default(), 2.0);
        assert!(l.is_rest());
        let aim = LookInput { aim: true, ..Default::default() };
        l.update(0.01, &LookInput { mouse: [0.5, 0.0], ..aim });
        run(&mut l, aim, HOLD_AIM - 0.1);
        assert!((l.yaw + 0.5).abs() < 1e-6);
    }

    /// `behind`, with the car turned by `yaw`, its nose up by `nose`, and rolled.
    fn base(yaw: f32, nose: f32, roll: f32) -> CameraPose {
        let rot = Quat::from_rotation_y(yaw) * Quat::from_rotation_x(-nose) * Quat::from_rotation_z(roll);
        CameraPose { rotation: rot.to_array(), forward: (rot * Vec3::Z).to_array(), up: (rot * Vec3::Y).to_array(), ..behind() }
    }

    fn frame(l: &mut Look, pose: &CameraPose, i: LookInput) -> Vec3 {
        l.keep(pose, i.inside);
        l.update(0.01, &i);
        let t = l.turn(pose, Vec3::ZERO, i.inside);
        l.saw(&t);
        Vec3::from_array(t.forward)
    }

    #[test]
    fn the_car_turns_below_a_view_the_mouse_holds() {
        for inside in [false, true] {
            let still = LookInput { aim: true, inside, ..Default::default() };
            let mut l = Look::default();
            let first = frame(&mut l, &base(0.0, 0.0, 0.0), LookInput { mouse: [0.4, 0.2], ..still });
            for k in 1..140 {
                let f = k as f32 * 0.01;
                let now = frame(&mut l, &base(f, 0.2 * (f * 5.0).sin(), 0.15 * f), still);
                assert!(now.angle_between(first) < 2e-3, "{inside} {k}: {now} {first}");
            }
            // The mouse turns it as far as before, whatever the car does.
            let moved = frame(&mut l, &base(1.9, 0.0, 0.0), LookInput { mouse: [0.1, 0.0], ..still });
            let turn = |v: Vec3| v.x.atan2(v.z);
            assert!((crate::camera::angle_diff(turn(first), turn(moved)) + 0.1).abs() < 5e-3, "{inside}: {first} {moved}");
            // Then it goes back behind the car.
            let end = (0..500).map(|_| frame(&mut l, &base(2.4, 0.0, 0.0), still)).last().unwrap();
            assert!(l.is_rest() && end.angle_between(Vec3::from_array(base(2.4, 0.0, 0.0).forward)) < 1e-3);
        }
    }

    #[test]
    fn a_portal_takes_the_view_along() {
        let still = LookInput { aim: true, ..Default::default() };
        let mut l = Look::default();
        frame(&mut l, &base(0.0, 0.0, 0.0), LookInput { mouse: [0.4, 0.0], ..still });
        l.moved();
        let there = frame(&mut l, &base(2.0, 0.0, 0.0), still);
        assert!((there.x.atan2(there.z) - 1.6).abs() < 1e-3, "{there}");
    }

    #[test]
    fn stick_noise_inside_the_dead_zone_does_nothing() {
        let mut l = Look::default();
        run(&mut l, LookInput { stick: [0.1, -0.12], ..Default::default() }, 1.0);
        assert!(l.is_rest());
    }

    #[test]
    fn outside_the_camera_circles_the_car_and_keeps_looking_at_it() {
        let car = Vec3::new(5.0, 1.0, 9.0);
        let mut pose = behind();
        pose.position = (car + Vec3::new(0.0, PIVOT.y, -7.0)).to_array();
        for (yaw, pitch) in [(1.0, 0.0), (-2.0, -0.6), (3.0, -0.3)] {
            let t = Look { yaw, pitch, ..Default::default() }.turn(&pose, car, false);
            let to = car + PIVOT - Vec3::from_array(t.position);
            assert!((to.length() - 7.0).abs() < 1e-3);
            assert!(to.normalize().dot(Vec3::from_array(t.forward)) > 0.9999);
            assert!(Vec3::from_array(t.forward).dot(Vec3::from_array(t.up)).abs() < 1e-4);
        }
        let up = Look { pitch: 0.8, ..Default::default() }.turn(&pose, car, false);
        assert_eq!(up.position, pose.position, "looking up does not sink the camera");
        assert!(up.forward[1] > 0.7);
    }

    #[test]
    fn inside_the_eye_stays_in_place() {
        let t = Look { yaw: 1.0, pitch: -0.5, ..Default::default() }.turn(&behind(), Vec3::ZERO, true);
        assert_eq!(t.position, behind().position);
        assert!(t.forward[0] > 0.0 && t.forward[1] < 0.0);
        let f = Quat::from_array(t.rotation) * Vec3::Z;
        assert!((f - Vec3::from_array(t.forward)).length() < 1e-5, "rotation and forward agree");
    }

    #[test]
    fn the_seat_moves_with_car_and_body() {
        let car = CarState { position: [10.0, 2.0, 0.0], rotation: Quat::from_rotation_y(PI / 2.0).to_array(), ..Default::default() };
        let p = seat_pose(&car, Vec3::new(0.0, 1.0, 1.0), Mat4::IDENTITY);
        assert!((Vec3::from_array(p.position) - Vec3::new(11.0, 3.0, 0.0)).length() < 1e-5);
        let tilt = Mat4::from_rotation_z(0.3);
        let p = seat_pose(&car, Vec3::Y, tilt);
        let up = Quat::from_array(car.rotation) * tilt.transform_vector3(Vec3::Y);
        assert!((Vec3::from_array(p.up) - up).length() < 1e-5);
    }

    #[test]
    fn a_spin_out_does_not_turn_the_driver_s_view() {
        let turned = |a: f32| Quat::from_rotation_y(a);
        let mut s = Steady::default();
        assert_eq!(s.rotation(turned(0.3), false, 0.01), turned(0.3));
        for i in 0..100 {
            let seen = s.rotation(turned(0.3 + i as f32 * 0.06), true, 0.01);
            assert!(seen.angle_between(turned(0.3)) < 1e-3);
        }
        let mut last = 0.0;
        for _ in 0..60 {
            let a = s.rotation(turned(1.3), false, 0.01).angle_between(turned(0.3));
            assert!(a >= last - 1e-3 && a <= 1.0 + 1e-3);
            last = a;
        }
        assert!((last - 1.0).abs() < 1e-3, "back with the car");
        s.rotation(turned(0.0), true, 0.01);
        s.drop_hold();
        assert_eq!(s.rotation(turned(2.0), false, 0.01), turned(2.0));
    }
}
