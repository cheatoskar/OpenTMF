//! What placed things look like while a track is made: boxes and panes of glass, the same in every editor.

use glam::{Mat4, Quat, Vec3};
use tmf_modes::objects::{Object, Spot};
use tmf_modes::portals::HALF;

use crate::items::Item;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Placed,
    Selected,
    /// Would be placed by a click.
    Coming,
}

/// Transforms of a unit cube that stands on y = 0 with its middle over the origin, and their colours.
pub type Boxes = Vec<(Mat4, [f32; 4])>;

/// Adds the solid parts of an item to `solid` and its glass to `glass`.
pub fn shape(item: &Item, look: Look, solid: &mut Boxes, glass: &mut Boxes) {
    let colour = |rgb: [f32; 3], a: f32| match look {
        Look::Placed => [rgb[0], rgb[1], rgb[2], a],
        Look::Selected => [1.0, 0.85, 0.0, a],
        Look::Coming => [rgb[0] * 0.6 + 0.4, rgb[1] * 0.6 + 0.4, rgb[2] * 0.6 + 0.4, a],
    };
    let turn = |heading: f32| Quat::from_rotation_y(heading.to_radians());
    let stand = |s: &Spot, size: Vec3, offset: Vec3| {
        let q = turn(s.heading);
        Mat4::from_scale_rotation_translation(size, q, Vec3::from_array(s.ground) + q * offset)
    };
    // Two posts and a beam with glass between them; the middle stays open to see through.
    let mut arch = |s: &Spot, width: f32, height: f32, rgb: [f32; 3]| {
        for side in [-0.5, 0.5] {
            solid.push((stand(s, Vec3::new(0.4, height, 0.4), Vec3::X * (width * side)), colour(rgb, 1.0)));
        }
        solid.push((stand(s, Vec3::new(width, 0.4, 0.4), Vec3::Y * height), colour(rgb, 1.0)));
        glass.push((stand(s, Vec3::new(width, height, 0.1), Vec3::ZERO), colour(rgb, 0.25)));
    };
    match item {
        Item::Finish(b) => return arch(&b.spot, b.width, b.height, [0.85, 0.10, 0.10]),
        Item::Checkpoint(b) => return arch(&b.spot, b.width, b.height, [0.10, 0.35, 0.90]),
        Item::Object(Object::Gate { spot, width, height, .. }) => return arch(spot, *width, *height, [0.60, 0.20, 0.70]),
        _ => {}
    }
    let mut car = |s: &Spot, rgb: [f32; 3]| {
        // Size of a car, with its nose marked.
        glass.push((stand(s, Vec3::new(1.9, 1.0, 4.2), Vec3::ZERO), colour(rgb, 0.45)));
        solid.push((stand(s, Vec3::new(0.5, 0.3, 1.4), Vec3::new(0.0, 0.1, 2.4)), colour(rgb, 1.0)));
    };
    match item {
        Item::Start(s) => car(s, [0.10, 0.80, 0.20]),
        Item::Object(Object::Grid { spot }) => car(spot, [0.85, 0.85, 0.85]),
        Item::Object(Object::ItemBox { ground }) => {
            solid.push((Mat4::from_scale_rotation_translation(Vec3::splat(1.6), turn(45.0), Vec3::from_array(*ground) + Vec3::Y * 0.8), colour([0.95, 0.60, 0.10], 1.0)));
        }
        Item::Object(Object::Plate { spot, width, depth, .. }) => solid.push((stand(spot, Vec3::new(*width, 0.15, *depth), Vec3::ZERO), colour([0.60, 0.20, 0.70], 1.0))),
        Item::Object(Object::Join { spot, width, depth, .. }) => solid.push((stand(spot, Vec3::new(*width, 0.15, *depth), Vec3::ZERO), colour([0.10, 0.70, 0.70], 1.0))),
        Item::Portal(n, g) => {
            let (normal, up) = (Vec3::from_array(g.normal), Vec3::from_array(g.up));
            let axes = Mat4::from_cols(up.cross(normal).extend(0.0), up.extend(0.0), normal.extend(0.0), Vec3::from_array(g.center).extend(1.0));
            let [half_width, half_height] = HALF;
            let size = Vec3::new(2.0 * half_width, 2.0 * half_height, 0.2);
            let rgb = if n % 2 == 1 { [0.15, 0.45, 1.0] } else { [1.0, 0.50, 0.10] };
            glass.push((axes * Mat4::from_translation(Vec3::Y * -half_height) * Mat4::from_scale(size), colour(rgb, 0.6)));
        }
        Item::Finish(_) | Item::Checkpoint(_) | Item::Object(Object::Gate { .. }) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_modes::portals::Gate;

    #[test]
    fn things_stand_where_they_were_placed() {
        let spot = Spot { ground: [5.0, 1.0, 7.0], heading: 90.0 };
        let (mut solid, mut glass) = (Boxes::new(), Boxes::new());
        shape(&Item::Object(Object::Gate { spot, width: 10.0, height: 4.0, channel: 1 }), Look::Placed, &mut solid, &mut glass);
        let foot = |m: &Mat4| m.transform_point3(Vec3::ZERO);
        // Across the driving direction +X, so the posts are apart in z.
        assert!((foot(&solid[0].0).z - foot(&solid[1].0).z).abs() > 9.9 && foot(&solid[0].0).y == 1.0);
        assert!(foot(&glass[0].0).distance(Vec3::new(5.0, 1.0, 7.0)) < 1e-4);

        glass.clear();
        let g = Gate { center: [0.0, 5.0, 0.0], normal: [1.0, 0.0, 0.0], up: [0.0, 1.0, 0.0] };
        shape(&Item::Portal(1, g), Look::Selected, &mut solid, &mut glass);
        let top = glass[0].0.transform_point3(Vec3::Y);
        assert!((top.y - 5.0 - HALF[1]).abs() < 1e-4 && glass[0].1[0] == 1.0);
    }
}
