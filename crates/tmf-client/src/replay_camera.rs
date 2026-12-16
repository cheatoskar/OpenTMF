//! Replay cameras beyond the three race cameras, as pure functions of the car pose and time.
//!
//! Reproduces the original's replay cameras (behaviour and constants only §12):
//! * Orbit: orbital camera (default distances, continuous update).
//! * Look-at: eye fixed or carried along, view towards the target.
//! * Shake: four cosines with the original's exact constants.
//! * Adaptive near plane.
//! * Trackside cuts: no counterpart in the original; our own director on top of the look-at camera.
// Lookahead, adaptive near plane and view parsing/cycling are not wired into the client yet.
#![cfg_attr(not(test), allow(dead_code))]

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use glam::{Mat3, Quat, Vec3};
use tmf_scene::CameraPose;

use crate::camera::{CAR_FORWARD_LOCAL, NEAR};

/// Orbital3d ctor: Radius = DefaultRadius 7, RadiusMin 4, RadiusMax 10.
pub const ORBIT_RADIUS: f32 = 7.0;
pub const ORBIT_RADIUS_MIN: f32 = 4.0;
pub const ORBIT_RADIUS_MAX: f32 = 10.0;
/// Latitude is stored normalised (x π/2), LatitudeMin/Max = -1/1; longitude normalised (x π).
pub const ORBIT_LAT_MIN: f32 = -1.0;
pub const ORBIT_LAT_MAX: f32 = 1.0;
/// RotateSpeed = (0.8, 1.0): normalised longitude/latitude units per second at full input.
pub const ORBIT_ROTATE_SPEED: [f32; 2] = [0.8, 1.0];
/// Orbital3d sets the base `Fov` to 50 (the race cameras use 75).
pub const ORBIT_FOV_DEG: f32 = 50.0;
/// `AddZoom` never lets the radius drop below 0.1.
const ORBIT_RADIUS_FLOOR: f32 = 0.1;

/// Eye, view direction and up -> pose; rotation columns are (left, up, forward) like the car frame.
pub fn look_pose(eye: Vec3, forward: Vec3, up_hint: Vec3, fov_deg: f32) -> CameraPose {
    let fwd = forward.normalize_or(CAR_FORWARD_LOCAL);
    let mut side = up_hint.cross(fwd);
    if side.length_squared() < 1e-8 {
        side = Vec3::Y.cross(fwd);
        if side.length_squared() < 1e-8 {
            side = Vec3::X;
        }
    }
    let side = side.normalize();
    let up = fwd.cross(side);
    let rot = Quat::from_mat3(&Mat3::from_cols(side, up, fwd)).normalize();
    CameraPose {
        position: eye.to_array(),
        rotation: rot.to_array(),
        forward: fwd.to_array(),
        up: up.to_array(),
        fov_deg,
        near: Some(NEAR),
        far: None,
    }
}

/// Heading of a forward vector as the game measures it: `atan2(x, z)`, 0 = +Z.
pub fn heading(forward: Vec3) -> f32 {
    forward.x.atan2(forward.z)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Orbit {
    pub radius: f32,
    /// Normalised: -1..1 maps to -90°..90°, positive = above the target.
    pub latitude: f32,
    /// Normalised: x π; 0 = looking along +Z, or along the car's heading with `follow_heading`.
    pub longitude: f32,
    /// `UseFollowedOrientation` of CGameControlCamera; the Orbital3d default is off (world-fixed).
    pub follow_heading: bool,
}

impl Default for Orbit {
    /// The original's ctor values: on the target's height, no rotation, world-fixed.
    fn default() -> Self {
        Orbit { radius: ORBIT_RADIUS, latitude: 0.0, longitude: 0.0, follow_heading: false }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OrbitInput {
    /// Longitude axis, -1..1 (keys or mouse drag).
    pub yaw: f32,
    /// Latitude axis, -1..1.
    pub pitch: f32,
    /// Zoom step in metres (positive = closer), already scaled by the caller.
    pub zoom: f32,
}

impl Orbit {
    pub fn update(&mut self, dt: f32, input: OrbitInput) {
        self.longitude += ORBIT_ROTATE_SPEED[0] * input.yaw * dt;
        // Keep the normalised longitude in [-1, 1) so it cannot grow without bound.
        self.longitude = (self.longitude + 1.0).rem_euclid(2.0) - 1.0;
        self.latitude = (self.latitude + ORBIT_ROTATE_SPEED[1] * input.pitch * dt).clamp(ORBIT_LAT_MIN, ORBIT_LAT_MAX);
        if input.zoom != 0.0 {
            self.radius = (self.radius - input.zoom).clamp(ORBIT_RADIUS_MIN, ORBIT_RADIUS_MAX).max(ORBIT_RADIUS_FLOOR);
        }
    }

    /// analysis of the original executable: view direction from (lon, lat), eye = target - dir * radius.
    pub fn pose(&self, target: Vec3, target_forward: Vec3) -> CameraPose {
        let mut lon = self.longitude * PI;
        if self.follow_heading {
            lon += heading(target_forward);
        }
        let lat = self.latitude * FRAC_PI_2;
        let fwd = Vec3::new(lon.sin() * lat.cos(), -lat.sin(), lon.cos() * lat.cos());
        // The original derives the side axis from the longitude alone, so the poles stay defined.
        let side = Vec3::new(lon.cos(), 0.0, -lon.sin());
        let up = fwd.cross(side);
        let eye = target - fwd * self.radius;
        look_pose(eye, fwd, up, ORBIT_FOV_DEG)
    }
}

/// `CGameControlCameraTarget`: view from `eye` towards `target`. World up, or the target's up
/// with `IsUpLinked`. `None` when eye and target coincide (the original keeps the last rotation).
pub fn target_pose(eye: Vec3, target: Vec3, up_linked: Option<Vec3>, fov_deg: f32) -> Option<CameraPose> {
    let d = target - eye;
    if d.length_squared() < 1e-6 {
        return None;
    }
    Some(look_pose(eye, d, up_linked.unwrap_or(Vec3::Y), fov_deg))
}

/// Moves `current` towards `desired` by at most `max_speed * dt` (the target camera's
/// `Interpolate` path clamps the eye's velocity to `MaxSpeed`). Approximation: the original also
/// carries an offset relative to the followed mobil; that part is not reproduced.
pub fn step_limited(current: Vec3, desired: Vec3, max_speed: f32, dt: f32) -> Vec3 {
    let d = desired - current;
    let max = (max_speed * dt).max(0.0);
    let len = d.length();
    if len <= max || len < 1e-9 {
        desired
    } else {
        current + d * (max / len)
    }
}

/// `CGameControlCameraEffectShake` parameters; the ctor sets both to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shake {
    pub intensity: f32,
    pub speed: f32,
}

impl Default for Shake {
    fn default() -> Self {
        Shake { intensity: 1.0, speed: 1.0 }
    }
}

/// Shake state at effect time `t` (seconds since install): (yaw, pitch, roll) in radians and the
/// world-space eye offset in metres. Exact constants of analysis of the original executable.
pub fn shake_at(t: f32, s: Shake) -> ([f32; 3], Vec3) {
    let p = t * s.speed * TAU;
    let a = (p * 1.13).cos() * 0.0068 * s.intensity;
    let b = (p * 1.27).cos() * 0.0056 * s.intensity;
    let c = (p * 1.42).cos() * 0.0044 * s.intensity;
    let d = (p * 1.58).cos() * 0.0032 * s.intensity;
    ([a + d, b + c, c], Vec3::new(c + d, b + d, a + c))
}

/// `ApplyEffect`: eye += offset, rotation = rotation * yaw/pitch/roll in the camera frame.
/// The axis order of analysis of the original executable is assumed Y-X-Z; at these angles (< 0.6° per unit
/// intensity) the order is not visible.
pub fn apply_shake(pose: &mut CameraPose, t: f32, s: Shake) {
    let ([yaw, pitch, roll], offset) = shake_at(t, s);
    let rot = Quat::from_array(pose.rotation).normalize() * Quat::from_euler(glam::EulerRot::YXZ, yaw, pitch, roll);
    pose.position = (Vec3::from_array(pose.position) + offset).to_array();
    pose.rotation = rot.to_array();
    pose.forward = (rot * Vec3::Z).to_array();
    pose.up = (rot * Vec3::Y).to_array();
}

/// analysis of the original executable: the near plane blends from `near_min`
/// to `near_max` as the eye rises from `height_min` over `height_range` metres. The original stores
/// the range in the field named `HeightMax`. Its parameters come from MediaTracker code paths;
/// no caller with non-zero values was found.
pub fn adaptive_near(eye_y: f32, height_min: f32, height_range: f32, near_min: f32, near_max: f32) -> f32 {
    let blend = if height_range > 0.0 { (eye_y - height_min).clamp(0.0, height_range) / height_range } else { 0.0 };
    near_min + (near_max - near_min) * blend
}

/// Trackside director (own design, approximated: no automatic TV camera was found in the original).
/// A fixed eye looks at the car and cuts to a new spot once the car is far enough away. Without
/// track geometry the eye is put where the car itself drives (that space is free): a path point
/// ahead of the car when the replay's future is known, else the car's own position at the cut.
pub const TV_HEIGHT: f32 = 3.0;
/// Distance along the path of the spot ahead (metres).
pub const TV_AHEAD_DIST: f32 = 70.0;
/// Spot ahead: cut once the car has passed it and is this far away.
pub const TV_PASSED_CUT_DIST: f32 = 35.0;
/// Spot behind (no future known): cut at this distance.
pub const TV_BEHIND_CUT_DIST: f32 = 110.0;
/// Frame about this many metres around the car (vertical half-extent).
pub const TV_FRAME_HALF: f32 = 4.0;
const TV_FOV_MIN: f32 = 6.0;
const TV_FOV_MAX: f32 = 60.0;

/// Vertical FOV that keeps roughly `TV_FRAME_HALF` metres around the car in frame (TV zoom).
pub fn trackside_fov(dist: f32) -> f32 {
    (2.0 * (TV_FRAME_HALF / dist.max(1.0)).atan()).to_degrees().clamp(TV_FOV_MIN, TV_FOV_MAX)
}

/// First sampled path position at least `dist` metres (straight line) from `from`, searching
/// `sample(t)` forward from `t` in 0.1 s steps for at most 6 s.
pub fn path_point_ahead(sample: impl Fn(f32) -> Option<Vec3>, t: f32, from: Vec3, dist: f32) -> Option<Vec3> {
    (1..=60).map(|k| t + k as f32 * 0.1).filter_map(&sample).find(|p| (*p - from).length() >= dist)
}

#[derive(Clone, Debug, Default)]
pub struct Trackside {
    eye: Option<Vec3>,
    ahead: bool,
    pub cuts: u32,
}

impl Trackside {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// `ahead`: a path point in front of the car (see `path_point_ahead`), if the replay's future
    /// is known. Deterministic in the sequence of inputs: the same replay gives the same cuts.
    pub fn update(&mut self, car_pos: Vec3, car_dir: Vec3, ahead: Option<Vec3>) -> CameraPose {
        let cut = match self.eye {
            None => true,
            Some(eye) => {
                let ground = eye - Vec3::Y * TV_HEIGHT;
                let to_car = car_pos - ground;
                let dist = to_car.length();
                let passed = to_car.dot(car_dir) > 0.0;
                if self.ahead {
                    (passed && dist > TV_PASSED_CUT_DIST) || dist > 2.0 * TV_BEHIND_CUT_DIST
                } else {
                    dist > TV_BEHIND_CUT_DIST
                }
            }
        };
        if cut {
            self.ahead = ahead.is_some();
            self.eye = Some(ahead.unwrap_or(car_pos) + Vec3::Y * TV_HEIGHT);
            self.cuts += 1;
        }
        let eye = self.eye.unwrap_or(car_pos + Vec3::Y * TV_HEIGHT);
        let dist = (car_pos - eye).length();
        target_pose(eye, car_pos, None, trackside_fov(dist)).unwrap_or_else(|| look_pose(eye, car_dir, Vec3::Y, TV_FOV_MAX))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplayView {
    /// Orbit around the car, world-fixed longitude (the original's default).
    Orbit,
    /// Orbit that turns with the car's heading (`UseFollowedOrientation`).
    OrbitFollow,
    /// Trackside cuts (own design).
    Trackside,
}

impl ReplayView {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "orbit" | "orbital" => Some(ReplayView::Orbit),
            "orbit-follow" | "orbital-follow" => Some(ReplayView::OrbitFollow),
            "trackside" | "tv" => Some(ReplayView::Trackside),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ReplayView::Orbit => "Orbit",
            ReplayView::OrbitFollow => "Orbit (following)",
            ReplayView::Trackside => "Trackside",
        }
    }

    pub fn next(self) -> Self {
        match self {
            ReplayView::Orbit => ReplayView::OrbitFollow,
            ReplayView::OrbitFollow => ReplayView::Trackside,
            ReplayView::Trackside => ReplayView::Orbit,
        }
    }
}

/// State of the replay cameras between frames; all poses are derived from the car state.
#[derive(Clone, Debug)]
pub struct ReplayRig {
    pub orbit: Orbit,
    pub trackside: Trackside,
    pub shake: Option<Shake>,
    /// Effect time for the shake (seconds since the rig was reset).
    pub time: f32,
}

impl Default for ReplayRig {
    fn default() -> Self {
        ReplayRig {
            // Own choice: start slightly above the car (the original's default latitude 0 looks
            // straight at the chassis from wheel height).
            orbit: Orbit { latitude: 0.15, ..Orbit::default() },
            trackside: Trackside::default(),
            shake: None,
            time: 0.0,
        }
    }
}

impl ReplayRig {
    pub fn reset(&mut self) {
        self.trackside.reset();
        self.time = 0.0;
    }

    /// `ahead`: path point in front of the car for the trackside view (`path_point_ahead`).
    pub fn pose(&mut self, view: ReplayView, dt: f32, car_pos: Vec3, car_rot: Quat, ahead: Option<Vec3>) -> CameraPose {
        self.time += dt.max(0.0);
        let fwd = car_rot.normalize() * CAR_FORWARD_LOCAL;
        let mut pose = match view {
            ReplayView::Orbit | ReplayView::OrbitFollow => {
                let orbit = Orbit { follow_heading: view == ReplayView::OrbitFollow, ..self.orbit };
                orbit.pose(car_pos, fwd)
            }
            ReplayView::Trackside => self.trackside.update(car_pos, fwd, ahead),
        };
        if let Some(s) = self.shake {
            apply_shake(&mut pose, self.time, s);
        }
        pose
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: [f32; 3]) -> Vec3 {
        Vec3::from_array(a)
    }

    #[test]
    fn orbit_defaults_match_the_original_ctor() {
        let o = Orbit::default();
        assert_eq!((o.radius, o.latitude, o.longitude, o.follow_heading), (7.0, 0.0, 0.0, false));
        let p = o.pose(Vec3::new(10.0, 5.0, 20.0), Vec3::X);
        // Longitude 0, world-fixed: looking along +Z, 7 m behind the target on its height.
        assert!((v(p.position) - Vec3::new(10.0, 5.0, 13.0)).length() < 1e-5, "{:?}", p.position);
        assert!((v(p.forward) - Vec3::Z).length() < 1e-6);
        assert!((v(p.up) - Vec3::Y).length() < 1e-6);
        assert_eq!(p.fov_deg, ORBIT_FOV_DEG);
    }

    #[test]
    fn orbit_latitude_raises_eye_and_follow_turns_with_heading() {
        let target = Vec3::new(0.0, 10.0, 0.0);
        let o = Orbit { latitude: 0.5, ..Orbit::default() };
        let p = o.pose(target, Vec3::Z);
        let eye = v(p.position);
        assert!(((eye - target).length() - 7.0).abs() < 1e-4);
        assert!((eye.y - (10.0 + 7.0 * (PI / 4.0).sin())).abs() < 1e-4, "45° above");
        assert!(v(p.forward).y < -0.7);

        let car_fwd = Vec3::X;
        let follow = Orbit { follow_heading: true, ..Orbit::default() }.pose(target, car_fwd);
        assert!((v(follow.forward) - Vec3::X).length() < 1e-5, "behind the car, looking along its heading");
        let half = Orbit { follow_heading: true, longitude: 1.0, ..Orbit::default() }.pose(target, car_fwd);
        assert!((v(half.forward) + Vec3::X).length() < 1e-5, "longitude 1 = in front, looking back");
    }

    #[test]
    fn orbit_target_projects_to_screen_centre_also_at_the_pole() {
        for lat in [-1.0, -0.3, 0.0, 0.7, 1.0] {
            let target = Vec3::new(3.0, 1.0, -2.0);
            let p = Orbit { latitude: lat, longitude: 0.3, ..Orbit::default() }.pose(target, Vec3::Z);
            let to = (target - v(p.position)).normalize();
            assert!((to - v(p.forward)).length() < 1e-4, "lat {lat}");
            assert!(v(p.up).is_finite() && (v(p.up).length() - 1.0).abs() < 1e-4);
            assert!(v(p.forward).dot(v(p.up)).abs() < 1e-4);
        }
    }

    #[test]
    fn orbit_input_rates_and_clamps() {
        let mut o = Orbit::default();
        o.update(1.0, OrbitInput { yaw: 1.0, pitch: 0.5, zoom: 0.0 });
        assert!((o.longitude - 0.8).abs() < 1e-6 && (o.latitude - 0.5).abs() < 1e-6);
        o.update(2.0, OrbitInput { yaw: 0.0, pitch: 1.0, zoom: 100.0 });
        assert_eq!((o.latitude, o.radius), (ORBIT_LAT_MAX, ORBIT_RADIUS_MIN));
        o.update(0.0, OrbitInput { zoom: -100.0, ..Default::default() });
        assert_eq!(o.radius, ORBIT_RADIUS_MAX);
        o.update(1.0, OrbitInput { yaw: 1.0, ..Default::default() });
        assert!((o.longitude - (-0.4)).abs() < 1e-5, "wraps: {}", o.longitude);
    }

    #[test]
    fn target_camera_looks_at_target_with_world_or_linked_up() {
        let eye = Vec3::new(0.0, 20.0, 0.0);
        let car = Vec3::new(30.0, 0.0, 40.0);
        let p = target_pose(eye, car, None, 60.0).unwrap();
        assert!((v(p.forward) - (car - eye).normalize()).length() < 1e-5);
        assert!(v(p.up).y > 0.0 && v(p.up).dot(v(p.forward)).abs() < 1e-5);
        let banked = Quat::from_rotation_z(0.5) * Vec3::Y;
        let p = target_pose(eye, car, Some(banked), 60.0).unwrap();
        assert!(v(p.up).x.abs() > 0.1, "up follows the car's up");
        assert!(target_pose(eye, eye, None, 60.0).is_none());
    }

    #[test]
    fn step_limited_caps_speed() {
        let p = step_limited(Vec3::ZERO, Vec3::new(100.0, 0.0, 0.0), 30.0, 0.5);
        assert!((p.x - 15.0).abs() < 1e-5);
        assert_eq!(step_limited(Vec3::ZERO, Vec3::ONE, 30.0, 1.0), Vec3::ONE);
    }

    #[test]
    fn shake_matches_the_original_formula() {
        let s = Shake::default();
        let ([yaw, pitch, roll], off) = shake_at(0.0, s);
        assert!((yaw - 0.0100).abs() < 1e-6 && (pitch - 0.0100).abs() < 1e-6 && (roll - 0.0044).abs() < 1e-6);
        assert!((off - Vec3::new(0.0076, 0.0088, 0.0112)).length() < 1e-6);
        let ([y2, ..], o2) = shake_at(0.37, Shake { intensity: 3.0, speed: 2.0 });
        let p = 0.37 * 2.0 * TAU;
        let a = (p * 1.13).cos() * 0.0068 * 3.0;
        let d = (p * 1.58).cos() * 0.0032 * 3.0;
        assert!((y2 - (a + d)).abs() < 1e-6);
        assert!(o2.length() < 3.0 * 0.0200);
        let zero = shake_at(1.234, Shake { intensity: 0.0, speed: 1.0 });
        assert_eq!(zero.1, Vec3::ZERO);
    }

    #[test]
    fn apply_shake_keeps_an_orthonormal_frame() {
        let mut p = Orbit::default().pose(Vec3::ZERO, Vec3::Z);
        let before = v(p.position);
        apply_shake(&mut p, 0.5, Shake { intensity: 10.0, speed: 1.0 });
        let (f, u) = (v(p.forward), v(p.up));
        assert!((f.length() - 1.0).abs() < 1e-5 && (u.length() - 1.0).abs() < 1e-5 && f.dot(u).abs() < 1e-5);
        assert!((v(p.position) - before).length() > 0.0 && (v(p.position) - before).length() < 0.3);
        assert!(f.angle_between(Vec3::Z) < 0.2);
    }

    #[test]
    fn adaptive_near_blends_over_height() {
        assert_eq!(adaptive_near(5.0, 10.0, 20.0, 0.2, 2.0), 0.2);
        assert!((adaptive_near(20.0, 10.0, 20.0, 0.2, 2.0) - 1.1).abs() < 1e-6);
        assert_eq!(adaptive_near(99.0, 10.0, 20.0, 0.2, 2.0), 2.0);
        assert_eq!(adaptive_near(99.0, 10.0, 0.0, 0.2, 2.0), 0.2);
    }

    fn drive(tv: &mut Trackside, steps: usize, with_future: bool) -> Vec<Vec3> {
        let path = |t: f32| Some(Vec3::new(0.0, 0.0, 80.0 * t));
        let mut eyes: Vec<Vec3> = Vec::new();
        for i in 0..steps {
            let t = i as f32 * 0.01;
            let pos = path(t).unwrap();
            let ahead = if with_future { path_point_ahead(path, t, pos, TV_AHEAD_DIST) } else { None };
            let p = tv.update(pos, Vec3::Z, ahead);
            let eye = v(p.position);
            if (pos - eye).length() > 0.1 {
                assert!((v(p.forward) - (pos - eye).normalize()).length() < 1e-4, "always looks at the car");
            }
            if eyes.last() != Some(&eye) {
                eyes.push(eye);
            }
        }
        eyes
    }

    #[test]
    fn trackside_with_known_future_waits_ahead_then_cuts() {
        let mut tv = Trackside::default();
        let eyes = drive(&mut tv, 1000, true);
        assert_eq!(eyes.len() as u32, tv.cuts);
        assert!(tv.cuts >= 4, "{} cuts in 10 s", tv.cuts);
        assert!((eyes[0] - Vec3::new(0.0, TV_HEIGHT, TV_AHEAD_DIST)).length() < 8.0 + 1e-3, "{:?}", eyes[0]);
        assert!(eyes.windows(2).all(|w| w[1].z > w[0].z), "spots advance along the path");
        let mut again = Trackside::default();
        assert_eq!(drive(&mut again, 1000, true), eyes, "deterministic");
    }

    #[test]
    fn trackside_without_future_uses_the_cars_own_path() {
        let mut tv = Trackside::default();
        let eyes = drive(&mut tv, 1000, false);
        assert_eq!(eyes[0], Vec3::new(0.0, TV_HEIGHT, 0.0));
        assert!(eyes.iter().all(|e| e.x == 0.0 && e.y == TV_HEIGHT), "always above the driven line");
        assert_eq!(tv.cuts as usize, eyes.len());
        assert!((7..=8).contains(&tv.cuts), "800 m / 110 m: {}", tv.cuts);
    }

    #[test]
    fn trackside_fov_zooms_with_distance() {
        assert_eq!(trackside_fov(1.0), 60.0);
        assert!(trackside_fov(50.0) < 10.0 && trackside_fov(50.0) > 9.0);
        assert_eq!(trackside_fov(1000.0), 6.0);
    }

    #[test]
    fn path_point_ahead_finds_the_first_far_enough_sample() {
        let path = |t: f32| (t <= 3.0).then(|| Vec3::new(0.0, 0.0, 10.0 * t));
        let p = path_point_ahead(path, 0.0, Vec3::ZERO, 15.0).unwrap();
        assert!((p.z - 15.0).abs() < 1.0 + 1e-3);
        assert!(path_point_ahead(path, 0.0, Vec3::ZERO, 100.0).is_none());
    }

    #[test]
    fn trackside_cuts_after_a_teleport() {
        let mut tv = Trackside::default();
        tv.update(Vec3::ZERO, Vec3::Z, None);
        tv.update(Vec3::new(1000.0, 0.0, 0.0), Vec3::Z, None);
        assert_eq!(tv.cuts, 2);
    }

    #[test]
    fn rig_switches_views_and_parses_names() {
        let mut rig = ReplayRig::default();
        let p = rig.pose(ReplayView::OrbitFollow, 0.01, Vec3::ZERO, Quat::from_rotation_y(FRAC_PI_2), None);
        assert!(v(p.forward).x > 0.9, "follows heading +X");
        rig.shake = Some(Shake::default());
        let p = rig.pose(ReplayView::Orbit, 0.01, Vec3::ZERO, Quat::IDENTITY, None);
        assert!(v(p.forward).z > 0.9);
        assert_eq!(ReplayView::parse("tv"), Some(ReplayView::Trackside));
        assert_eq!(ReplayView::parse("orbital-follow"), Some(ReplayView::OrbitFollow));
        assert_eq!(ReplayView::Trackside.next(), ReplayView::Orbit);
    }
}
