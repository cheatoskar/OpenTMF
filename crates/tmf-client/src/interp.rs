//! Interpolation between two simulation snapshots (for display only; the physics stays
//! untouched).

use crate::camera::angle_diff;
use crate::sim_thread::Frame;
use glam::{Quat, Vec3};
use tmf_scene::{BodyTilt, CameraPose, CarState, Ellipsoid, WheelState};

pub fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    Vec3::from_array(a).lerp(Vec3::from_array(b), t).to_array()
}

/// Spherical interpolation along the shorter arc. Inputs are normalised so that a
/// slightly degenerate physics quaternion carries no scaling into the display.
pub fn slerp(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    let qa = norm_or_identity(a);
    let qb = norm_or_identity(b);
    qa.slerp(qb, t).normalize().to_array()
}

fn norm_or_identity(q: [f32; 4]) -> Quat {
    let q = Quat::from_array(q);
    if q.length_squared() > 1e-12 && q.is_finite() { q.normalize() } else { Quat::IDENTITY }
}

pub fn lerp_car(a: &CarState, b: &CarState, t: f32) -> CarState {
    CarState {
        position: lerp3(a.position, b.position, t),
        rotation: slerp(a.rotation, b.rotation, t),
        linear_velocity: lerp3(a.linear_velocity, b.linear_velocity, t),
        angular_velocity: lerp3(a.angular_velocity, b.angular_velocity, t),
        signed_speed: a.signed_speed + (b.signed_speed - a.signed_speed) * t,
        gear: b.gear,
        rpm: a.rpm + (b.rpm - a.rpm) * t,
        wheel_contact: b.wheel_contact,
        burnout: b.burnout,
    }
}

/// Writes the interpolated ellipsoids to `out` (buffer is reused). If the two
/// snapshots have different numbers of ellipsoids, the newer one applies unchanged.
pub fn lerp_ellipsoids(a: &[Ellipsoid], b: &[Ellipsoid], t: f32, out: &mut Vec<Ellipsoid>) {
    out.clear();
    if a.len() != b.len() {
        out.extend_from_slice(b);
        return;
    }
    out.extend(a.iter().zip(b).map(|(ea, eb)| Ellipsoid {
        center: lerp3(ea.center, eb.center, t),
        radii: lerp3(ea.radii, eb.radii, t),
        rotation: slerp(ea.rotation, eb.rotation, t),
    }));
}

/// Wheel states between two ticks; spin takes the shorter way round.
pub fn lerp_wheels(a: &[WheelState; 4], b: &[WheelState; 4], t: f32) -> [WheelState; 4] {
    std::array::from_fn(|i| {
        let (a, b) = (a[i], b[i]);
        WheelState {
            spin: (a.spin + angle_diff(a.spin, b.spin) * t).rem_euclid(std::f32::consts::TAU),
            steer: a.steer + (b.steer - a.steer) * t,
            suspension: a.suspension + (b.suspension - a.suspension) * t,
        }
    })
}

/// Body tilt between two ticks. As in the game, whether a turbo runs is taken from the newer tick, the rest is blended.
pub fn lerp_tilt(a: &BodyTilt, b: &BodyTilt, t: f32) -> BodyTilt {
    let mix = |a: f32, b: f32| a + (b - a) * t;
    BodyTilt { side: mix(a.side, b.side), forward: mix(a.forward, b.forward), turbo: if b.turbo > 0.0 { mix(a.turbo, b.turbo) } else { 0.0 } }
}

/// Camera pose between two ticks. Direction vectors are blended and renormalised.
pub fn lerp_camera(a: &CameraPose, b: &CameraPose, t: f32) -> CameraPose {
    let dir = |x: [f32; 3], y: [f32; 3]| {
        let v = Vec3::from_array(x).lerp(Vec3::from_array(y), t);
        if v.length_squared() > 1e-12 { v.normalize().to_array() } else { y }
    };
    CameraPose {
        position: lerp3(a.position, b.position, t),
        rotation: slerp(a.rotation, b.rotation, t),
        forward: dir(a.forward, b.forward),
        up: dir(a.up, b.up),
        fov_deg: a.fov_deg + (b.fov_deg - a.fov_deg) * t,
        near: b.near,
        far: b.far,
    }
}

/// Interpolated display state of the car.
#[derive(Clone, Debug, Default)]
pub struct InterpolatedCar {
    pub car: CarState,
    pub ellipsoids: Vec<Ellipsoid>,
    pub wheels: Option<[WheelState; 4]>,
    pub tilt: Option<BodyTilt>,
    pub cams: [Option<CameraPose>; 3],
    pub in_portal: bool,
}

/// Distance between two ticks above which the car did not drive but jumped (respawn, restart): no extrapolation then.
const JUMP_DISTANCE: f32 = 5.0;

/// `t` in 0..=1 interpolates, above 1 it extrapolates along the last tick step (late next tick).
pub fn interpolate(prev: &Frame, curr: &Frame, t: f32, out: &mut InterpolatedCar) {
    let jumped = Vec3::from_array(prev.snap.car.position).distance(Vec3::from_array(curr.snap.car.position)) > JUMP_DISTANCE;
    let t = t.clamp(0.0, if jumped { 1.0 } else { 1.0 + crate::sim_thread::MAX_EXTRAPOLATION });
    out.car = lerp_car(&prev.snap.car, &curr.snap.car, t);
    lerp_ellipsoids(&prev.snap.car_ellipsoids, &curr.snap.car_ellipsoids, t, &mut out.ellipsoids);
    out.wheels = match (&prev.wheels, &curr.wheels) {
        (Some(a), Some(b)) => Some(lerp_wheels(a, b, t)),
        (_, b) => *b,
    };
    out.tilt = match (&prev.tilt, &curr.tilt) {
        (Some(a), Some(b)) => Some(lerp_tilt(a, b, t)),
        (_, b) => *b,
    };
    out.in_portal = prev.in_portal || curr.in_portal;
    for i in 0..3 {
        out.cams[i] = match (&prev.cams[i], &curr.cams[i]) {
            (Some(a), Some(b)) => Some(lerp_camera(a, b, t)),
            (_, b) => *b,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    #[test]
    fn lerp_endpoints_and_middle() {
        let a = [0.0, 10.0, -4.0];
        let b = [2.0, 20.0, 4.0];
        assert_eq!(lerp3(a, b, 0.0), a);
        assert_eq!(lerp3(a, b, 1.0), b);
        assert_eq!(lerp3(a, b, 0.5), [1.0, 15.0, 0.0]);
        assert_eq!(lerp3(a, b, 0.25), [0.5, 12.5, -2.0]);
    }

    #[test]
    fn slerp_quarter_turn_midpoint_is_eighth_turn() {
        let id = [0.0, 0.0, 0.0, 1.0];
        let q90 = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2).to_array();
        let m = Quat::from_array(slerp(id, q90, 0.5));
        let expect = Quat::from_rotation_y(std::f32::consts::FRAC_PI_4);
        assert!(m.dot(expect).abs() > 1.0 - 1e-6, "{m:?} vs {expect:?}");
        // Endpunkte
        assert!(Quat::from_array(slerp(id, q90, 0.0)).dot(Quat::IDENTITY).abs() > 1.0 - 1e-6);
        assert!(Quat::from_array(slerp(id, q90, 1.0)).dot(Quat::from_array(q90)).abs() > 1.0 - 1e-6);
    }

    #[test]
    fn slerp_takes_shortest_arc_and_stays_unit_length() {
        let a = Quat::from_rotation_y(0.1).to_array();
        let b = Quat::from_rotation_y(0.3);
        let b_neg = [-b.x, -b.y, -b.z, -b.w]; // same rotation, opposite sign
        let m = Quat::from_array(slerp(a, b_neg, 0.5));
        assert!(close(m.length(), 1.0));
        let expect = Quat::from_rotation_y(0.2);
        assert!(m.dot(expect).abs() > 1.0 - 1e-6, "long arc chosen: {m:?}");
    }

    #[test]
    fn slerp_survives_zero_quaternion() {
        let m = slerp([0.0; 4], [0.0, 0.0, 0.0, 1.0], 0.5);
        assert!(Quat::from_array(m).is_finite());
    }

    #[test]
    fn wheel_spin_interpolates_across_wrap() {
        let a = [WheelState { spin: 6.2, steer: 0.0, suspension: 0.0 }; 4];
        let b = [WheelState { spin: 0.1, steer: 0.2, suspension: 0.0 }; 4];
        let m = lerp_wheels(&a, &b, 0.5);
        let expect = (6.2 + (0.1 + std::f32::consts::TAU - 6.2) * 0.5).rem_euclid(std::f32::consts::TAU);
        assert!((m[0].spin - expect).abs() < 1e-4, "{}", m[0].spin);
        assert!((m[0].steer - 0.1).abs() < 1e-6);
    }

    #[test]
    fn camera_pose_blends_position_and_direction() {
        let a = CameraPose { position: [0.0; 3], forward: [0.0, 0.0, 1.0], up: [0.0, 1.0, 0.0], fov_deg: 70.0, ..Default::default() };
        let b = CameraPose { position: [2.0, 0.0, 0.0], forward: [1.0, 0.0, 0.0], up: [0.0, 1.0, 0.0], fov_deg: 80.0, ..Default::default() };
        let m = lerp_camera(&a, &b, 0.5);
        assert!(close(m.position[0], 1.0) && close(m.fov_deg, 75.0));
        let f = Vec3::from_array(m.forward);
        assert!(close(f.length(), 1.0) && close(f.x, f.z));
        let mut fa = Frame::default();
        let mut fb = Frame::default();
        fb.cams[1] = Some(b);
        let mut out = InterpolatedCar::default();
        interpolate(&fa, &fb, 0.5, &mut out);
        assert_eq!(out.cams[1], Some(b), "present only in the younger tick");
        fa.cams[1] = Some(a);
        interpolate(&fa, &fb, 0.5, &mut out);
        assert!(close(out.cams[1].unwrap().position[0], 1.0));
    }

    #[test]
    fn late_tick_extrapolates_along_the_last_step_but_not_over_a_jump() {
        let mut fa = Frame::default();
        let mut fb = Frame::default();
        fa.snap.car.position = [0.0, 0.0, 0.0];
        fb.snap.car.position = [0.8, 0.0, 0.0];
        fa.snap.car.rotation = [0.0, 0.0, 0.0, 1.0];
        fb.snap.car.rotation = Quat::from_rotation_y(0.02).to_array();
        let mut out = InterpolatedCar::default();
        interpolate(&fa, &fb, 1.25, &mut out);
        assert!(close(out.car.position[0], 1.0), "{:?}", out.car.position);
        let q = Quat::from_array(out.car.rotation);
        assert!(q.dot(Quat::from_rotation_y(0.025)).abs() > 1.0 - 1e-6);
        interpolate(&fa, &fb, 9.0, &mut out);
        assert!(close(out.car.position[0], 1.2), "capped at 1.5 ticks: {:?}", out.car.position);
        fb.snap.car.position = [40.0, 0.0, 0.0];
        interpolate(&fa, &fb, 1.4, &mut out);
        assert!(close(out.car.position[0], 40.0), "a respawn jump must not overshoot");
    }

    #[test]
    fn interpolate_snapshot_pose_and_ellipsoids() {
        let mut fa = Frame::default();
        let mut fb = Frame::default();
        let (a, b) = (&mut fa.snap, &mut fb.snap);
        a.car.position = [0.0, 0.0, 0.0];
        b.car.position = [10.0, 0.0, 0.0];
        a.car.rotation = [0.0, 0.0, 0.0, 1.0];
        b.car.rotation = Quat::from_rotation_y(1.0).to_array();
        let e = |x: f32| Ellipsoid { center: [x, 0.0, 0.0], radii: [1.0, 1.0, 2.0], rotation: [0.0, 0.0, 0.0, 1.0] };
        a.car_ellipsoids = vec![e(0.0), e(1.0)];
        b.car_ellipsoids = vec![e(10.0), e(11.0)];
        let mut out = InterpolatedCar::default();
        interpolate(&fa, &fb, 0.3, &mut out);
        assert!(close(out.car.position[0], 3.0));
        assert!(close(out.ellipsoids[0].center[0], 3.0));
        assert!(close(out.ellipsoids[1].center[0], 4.0));
        let q = Quat::from_array(out.car.rotation);
        assert!(q.dot(Quat::from_rotation_y(0.3)).abs() > 1.0 - 1e-6);
        // t is clamped to [0,1]
        interpolate(&fa, &fb, 5.0, &mut out);
        assert!(close(out.car.position[0], 10.0));
        // unequal count: the newer snapshot applies
        fa.snap.car_ellipsoids.pop();
        interpolate(&fa, &fb, 0.5, &mut out);
        assert_eq!(out.ellipsoids.len(), 2);
        assert!(close(out.ellipsoids[0].center[0], 10.0));
    }

    #[test]
    fn tilt_blends_linearly_and_falls_back_to_the_newer_tick() {
        let (a, b) = (BodyTilt { side: -0.5, forward: 0.1, turbo: 0.0 }, BodyTilt { side: 0.5, forward: 0.3, turbo: 0.2 });
        let m = lerp_tilt(&a, &b, 0.25);
        assert!(close(m.side, -0.25) && close(m.forward, 0.15) && close(m.turbo, 0.05));
        assert_eq!(lerp_tilt(&b, &a, 0.25).turbo, 0.0, "the turbo has ended");
        let (mut p, mut c) = (crate::sim_thread::Frame::default(), crate::sim_thread::Frame::default());
        c.tilt = Some(b);
        let mut out = InterpolatedCar::default();
        interpolate(&p, &c, 0.5, &mut out);
        assert_eq!(out.tilt, Some(b));
        p.tilt = Some(a);
        interpolate(&p, &c, 0.5, &mut out);
        assert!(close(out.tilt.unwrap().side, 0.0));
    }
}
