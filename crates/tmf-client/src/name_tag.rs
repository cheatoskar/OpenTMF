//! Name tags over the other cars: which car carries which name and avatar, projected into the window.

use crate::menu::MenuFront;
use glam::{Mat4, Vec3};
use tmf_editor_app::tags::place;
use tmf_menu::scene::NameTag;

/// Where the picture left of the name comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum Avatar {
    /// Medal ghosts carry none.
    None,
    /// The picture of a local profile.
    Profile(String),
    /// The picture named in a replay (analysis of the original executable); none if this installation lacks it.
    File(String),
}

#[derive(Clone, Debug)]
pub struct Source {
    /// Car position lifted by 1 m.
    pub pos: Vec3,
    pub name: String,
    /// `name` is a text of the game's catalogue.
    pub msgid: bool,
    pub avatar: Avatar,
}

pub fn tags(sources: &[Source], proj: &Mat4, view: &Mat4, eye: Vec3, size: (f32, f32), menu: &mut MenuFront) -> Vec<NameTag> {
    sources
        .iter()
        .filter_map(|s| {
            let (anchor, alpha, up) = place(s.pos, proj, view, eye, size)?;
            let text = if s.msgid { menu.translate(&s.name) } else { s.name.clone() };
            Some(NameTag { anchor, alpha, up, text, icon: menu.tag_icon(&s.avatar) })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_sits_over_its_car_and_sinks_as_the_camera_looks_down() {
        use glam::camera::rh::view::look_at_mat4;
        // 45 degrees to each side, depth unused.
        let proj = Mat4::from_cols_array_2d(&[[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, -1.0, -1.0], [0.0, 0.0, 0.0, 0.0]]);
        let eye = Vec3::new(0.0, 2.0, 0.0);
        let car = Vec3::new(0.0, 2.0, 20.0);
        let level = look_at_mat4(eye, car, Vec3::Y);
        let (at, alpha, up) = place(car, &proj, &level, eye, (1600.0, 900.0)).unwrap();
        assert!((at[0] - 800.0).abs() < 0.01 && (at[1] - 450.0).abs() < 0.01, "{at:?}");
        assert_eq!(alpha, 1.0);
        assert!((up - 1.0).abs() < 1e-5);
        let steep = Vec3::new(0.0, 22.0, 0.0);
        let down = look_at_mat4(steep, car, Vec3::Y);
        let (_, _, up) = place(car, &proj, &down, steep, (1600.0, 900.0)).unwrap();
        assert!((up - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-4, "{up}");
        assert!(place(Vec3::new(0.0, 2.0, -20.0), &proj, &level, eye, (1600.0, 900.0)).is_none(), "behind the camera");
    }
}
