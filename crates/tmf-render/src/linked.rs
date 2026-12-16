//! Mobils a block carries through `CSceneObjectLink` that FV leaves out of the scene (the Rally windmill blades,
//! `RenderSceneExtras::linked_solids`): appended to the scene at load as ordinary instances; a part under a
//! `CFuncTreeRotate` gets its instance transform rewritten every frame.

use glam::{Mat3, Mat4, Vec3, Vec4};

/// `GmIso4` as stored (3x3 rotation row by row, then translation) to a column-major matrix.
pub fn iso4(m: &[f32; 12]) -> Mat4 {
    Mat4::from_cols(
        Vec4::new(m[0], m[3], m[6], 0.0),
        Vec4::new(m[1], m[4], m[7], 0.0),
        Vec4::new(m[2], m[5], m[8], 0.0),
        Vec4::new(m[9], m[10], m[11], 1.0),
    )
}

/// `CFuncTreeRotate` (`tmf_gbx::solid::TreeRotate`).
#[derive(Clone, Debug, PartialEq)]
pub struct Spin {
    pub axis: Vec3,
    pub period_s: f32,
    pub phase: f32,
    pub angle_from: f32,
    pub angle_to: f32,
}

impl Spin {
    /// Cycle position as for the tween tracks (`TweenTrack::sample`), then
    /// Rotation: from + (to - from) * u.
    pub fn angle(&self, time_s: f64) -> f32 {
        let period_ms = (f64::from(self.period_s) * 1000.0).round();
        if period_ms < 1.0 {
            return self.angle_from;
        }
        let t_ms = (time_s * 1000.0).round() + (period_ms * f64::from(self.phase)).round();
        let u = (t_ms.rem_euclid(period_ms) / period_ms) as f32;
        self.angle_from + (self.angle_to - self.angle_from) * u
    }
}

#[derive(Clone, Debug)]
pub struct LinkedPart {
    pub mesh: tmf_scene::Mesh,
    /// Plain pack path of the material.
    pub material: String,
    /// Product of the trees above the part's own tree (solid space).
    pub parent: Mat4,
    /// Location of the part's own tree.
    pub own: Mat4,
    pub spin: Option<Spin>,
}

impl LinkedPart {
    /// Solid-space transform at `time_s`; the rotation replaces the rotation of the own tree
    /// (the tree's rotation setter), its translation stays.
    pub fn local(&self, time_s: f64) -> Mat4 {
        match &self.spin {
            Some(s) => {
                let r = Mat3::from_axis_angle(s.axis.normalize_or(Vec3::Y), s.angle(time_s));
                self.parent * Mat4::from_translation(self.own.w_axis.truncate()) * Mat4::from_mat3(r)
            }
            None => self.parent * self.own,
        }
    }
}

#[derive(Clone, Debug)]
pub struct LinkedModel {
    /// Location of the link inside the block's mobil.
    pub link: Mat4,
    pub parts: Vec<LinkedPart>,
}

/// A spinning part placed in the scene: `base * part.local(t)` is its instance transform.
pub(crate) struct LinkedLive {
    pub gpu_instance: u32,
    pub base: Mat4,
    pub part: LinkedPart,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spin_angle_cycles() {
        let s = Spin { axis: Vec3::Y, period_s: 8.0, phase: 0.0, angle_from: 0.0, angle_to: std::f32::consts::TAU };
        assert_eq!(s.angle(0.0), 0.0);
        assert!((s.angle(2.0) - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        assert!(s.angle(8.0).abs() < 1e-5);
    }
}
