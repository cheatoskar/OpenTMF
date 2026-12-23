//! The free camera of the track editor: it turns about a point on the ground, moves over it and zooms. Angles and look
//! speeds are those of `tmf_editor_app::view`; the zoom goes closer, because the things placed here are small.

use glam::Vec3;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

const PITCH_MIN: f32 = -0.2;
const PITCH_MAX: f32 = FRAC_PI_2 - 0.002;
const NEAREST: f32 = 4.0;
const FARTHEST: f32 = 5000.0;
const ZOOM: f32 = 1.15;
/// Turn across the whole window width and height, for a pointer that runs from -1 to 1.
const LOOK_X: f32 = PI / 1.3;
const LOOK_Y: f32 = PI;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub target: Vec3,
    /// Radians about +Y; 0 looks along +Z.
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    pub fov_y_deg: f32,
}

impl View {
    /// Looks at the whole of a scene.
    pub fn over(lo: Vec3, hi: Vec3) -> View {
        let size = (hi - lo).length();
        let distance = if size.is_finite() { (size * 0.8).clamp(NEAREST, FARTHEST) } else { 250.0 };
        View { target: (lo + hi) * 0.5, yaw: 0.0, pitch: 0.9, distance, fov_y_deg: 60.0 }
    }

    pub fn eye(&self) -> Vec3 {
        let (s, c) = self.pitch.sin_cos();
        self.target + self.distance * Vec3::new(c * self.yaw.sin(), s, -c * self.yaw.cos())
    }

    /// Over the ground, away from the viewer; length 1.
    pub fn forward(&self) -> Vec3 {
        Vec3::new(-self.yaw.sin(), 0.0, self.yaw.cos())
    }

    pub fn heading(&self) -> f32 {
        crate::heading_of(self.forward())
    }

    /// Ray through a pixel of a window of `size` pixels; the direction has length 1.
    pub fn ray(&self, px: [f32; 2], size: [f32; 2]) -> (Vec3, Vec3) {
        let eye = self.eye();
        let ahead = (self.target - eye).normalize();
        let right = ahead.cross(Vec3::Y).normalize();
        let up = right.cross(ahead);
        let t = (self.fov_y_deg.to_radians() * 0.5).tan();
        let x = (2.0 * px[0] / size[0].max(1.0) - 1.0) * t * size[0] / size[1].max(1.0);
        let y = (1.0 - 2.0 * px[1] / size[1].max(1.0)) * t;
        (eye, (ahead + right * x + up * y).normalize())
    }

    /// Where a point is in the window; `None` behind the viewer.
    pub fn project(&self, p: Vec3, size: [f32; 2]) -> Option<[f32; 2]> {
        let eye = self.eye();
        let ahead = (self.target - eye).normalize();
        let right = ahead.cross(Vec3::Y).normalize();
        let up = right.cross(ahead);
        let d = p - eye;
        let depth = d.dot(ahead);
        let t = (self.fov_y_deg.to_radians() * 0.5).tan() * depth;
        (depth > 0.1).then(|| [(d.dot(right) / t * size[1] / size[0] + 1.0) * 0.5 * size[0], (1.0 - d.dot(up) / t) * 0.5 * size[1]])
    }

    /// The pointer moved by `dx`, `dy` pixels with the look button held.
    pub fn look(&mut self, dx: f32, dy: f32, size: [f32; 2]) {
        self.yaw = (self.yaw + 2.0 * dx / size[0].max(1.0) * LOOK_X).rem_euclid(TAU);
        self.pitch = (self.pitch + 2.0 * dy / size[1].max(1.0) * LOOK_Y).clamp(PITCH_MIN, PITCH_MAX);
    }

    /// The point under a pixel at the height `y`.
    pub fn level(&self, px: [f32; 2], size: [f32; 2], y: f32) -> Option<Vec3> {
        let (eye, d) = self.ray(px, size);
        let way = (y - eye.y) / d.y;
        // Near the horizon a pixel is worth kilometres.
        (d.y.abs() > 0.02 && way > 0.0).then(|| eye + d * way)
    }

    /// Moves level until `held` lies under the pixel `to`.
    pub fn drag(&mut self, held: Vec3, to: [f32; 2], size: [f32; 2]) {
        if let Some(now) = self.level(to, size, held.y) {
            self.target += held - now;
        }
    }

    /// Metres to the right and ahead; the target goes to the height `ground` gives for it.
    pub fn shift(&mut self, right: f32, ahead: f32, ground: impl Fn(Vec3) -> Option<f32>) {
        let f = self.forward();
        self.target += f.cross(Vec3::Y) * right + f * ahead;
        if let Some(y) = ground(self.target) {
            self.target.y = y;
        }
    }

    /// Positive: closer. `at` stays where it is on the screen.
    pub fn zoom(&mut self, steps: f32, at: Option<Vec3>) {
        let old = self.distance;
        self.distance = (old * ZOOM.powf(-steps)).clamp(NEAREST, FARTHEST);
        if let Some(p) = at {
            self.target = p + (self.target - p) * (self.distance / old);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: [f32; 2] = [1600.0, 900.0];

    fn view() -> View {
        View { target: Vec3::new(10.0, 2.0, -5.0), yaw: 0.8, pitch: 0.6, distance: 80.0, fov_y_deg: 60.0 }
    }

    #[test]
    fn ray_and_projection_are_inverse() {
        let v = view();
        let (eye, d) = v.ray([800.0, 450.0], SIZE);
        assert!((eye + d * 80.0).distance(v.target) < 1e-3);
        for px in [[10.0, 20.0], [1500.0, 880.0], [400.0, 700.0]] {
            let (eye, d) = v.ray(px, SIZE);
            let back = v.project(eye + d * 37.0, SIZE).unwrap();
            assert!((back[0] - px[0]).abs() < 0.05 && (back[1] - px[1]).abs() < 0.05, "{px:?} {back:?}");
        }
        assert!(v.project(eye - d * 5.0, SIZE).is_none());
    }

    #[test]
    fn right_is_right() {
        let v = View { yaw: 0.0, ..view() };
        assert!(v.heading().abs() < 1e-3);
        // Looking along +Z with +X to the left (right-handed, Y up).
        assert!(v.project(v.target + Vec3::X, SIZE).unwrap()[0] < 800.0);
        let mut moved = v;
        moved.shift(3.0, 4.0, |_| Some(7.0));
        assert!(moved.target.distance(Vec3::new(7.0, 7.0, -1.0)) < 1e-4);
    }

    #[test]
    fn dragging_keeps_the_point_under_the_pointer() {
        // On the ground, on a roof and below the target.
        for y in [2.0, 12.0, -6.0] {
            let mut v = view();
            let p = v.level([700.0, 600.0], SIZE, y).unwrap();
            for to in [[900.0, 500.0], [300.0, 880.0], [20.0, 640.0]] {
                v.drag(p, to, SIZE);
                let at = v.project(p, SIZE).unwrap();
                assert!((at[0] - to[0]).abs() < 0.1 && (at[1] - to[1]).abs() < 0.1, "{y}: {to:?} {at:?}");
                assert_eq!(v.target.y, 2.0);
            }
        }
        let mut v = View { pitch: 0.0, ..view() };
        let before = v;
        v.drag(Vec3::ZERO, [800.0, 10.0], SIZE);
        assert_eq!(v, before, "the sky holds nothing");
    }

    #[test]
    fn zoom_goes_to_the_pointer_and_stops() {
        let mut v = view();
        let p = Vec3::new(20.0, 2.0, 0.0);
        let before = v.project(p, SIZE).unwrap();
        v.zoom(3.0, Some(p));
        let after = v.project(p, SIZE).unwrap();
        assert!(v.distance < 60.0 && (before[0] - after[0]).abs() < 0.1 && (before[1] - after[1]).abs() < 0.1);
        v.zoom(1e3, None);
        assert_eq!(v.distance, NEAREST);
    }
}
