//! What placed things look like while a track is made: boxes and panes of glass, the same in every editor.

use glam::{Mat4, Quat, Vec3};
use tmf_modes::football::Pitch;
use tmf_modes::doorway::{Frame, Opens};
use tmf_modes::machines::{BLADES, Door, LIFT_THICK, LIP, PANELS, Part};
use tmf_modes::pull;
use tmf_modes::towers::{EYE, Tower};
use tmf_modes::objects::{Call, GateKind, Object, Spot};
use tmf_modes::portals::{HALF, Look as AreaLook};

use crate::items::Item;
use crate::world::Hit;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Placed,
    Selected,
    /// Would be placed by a click.
    Coming,
}

/// Transforms of a unit cube that stands on y = 0 with its middle over the origin, and their colours.
pub type Boxes = Vec<(Mat4, [f32; 4])>;

/// How fast cars fall in the game, m/s2.
const FALL: f32 = 25.0;
const GATE: [f32; 3] = [0.60, 0.20, 0.70];

/// A part of a gate, `thin` as deep as it is.
fn block(p: &Part, thin: f32) -> Mat4 {
    let (up, forward) = (Vec3::from_array(p.up), Vec3::from_array(p.forward));
    let axes = Mat4::from_cols(up.cross(forward).extend(0.0), up.extend(0.0), forward.extend(0.0), Vec3::from_array(p.center).extend(1.0));
    let [w, h, d] = p.half;
    axes * Mat4::from_translation(Vec3::NEG_Y * h) * Mat4::from_scale(Vec3::new(2.0 * w, 2.0 * h, 2.0 * d * thin))
}

/// Where cars count for a gate that opens by itself: a frame on the ground, and across the gate the line it stands on.
fn doorstep(f: &Frame, o: &Opens, colour: [f32; 4], solid: &mut Boxes, glass: &mut Boxes) {
    let [across, before, behind] = o.area;
    let [x, y, z] = f.axes.map(Vec3::from_array);
    let axes = Mat4::from_cols(x.extend(0.0), y.extend(0.0), z.extend(0.0), Vec3::from_array(f.at).extend(1.0));
    // As high as a car, for the foot of an opening may be under the road.
    let mut line = |size: Vec3, at: Vec3| {
        for y in [0.0, 1.9] {
            solid.push((axes * Mat4::from_translation(at + Vec3::Y * y) * Mat4::from_scale(size), colour));
        }
        let [r, g, b, _] = colour;
        glass.push((axes * Mat4::from_translation(at) * Mat4::from_scale(size.with_y(2.0)), [r, g, b, 0.2]));
    };
    for side in [-0.5, 0.5] {
        line(Vec3::new(0.25, 0.1, before + behind), Vec3::new(across * side, 0.0, 0.5 * (behind - before)));
    }
    for end in [-before, behind] {
        line(Vec3::new(across, 0.1, 0.25), Vec3::Z * end);
    }
}

/// A plate on the surface where nothing can be placed.
pub fn no_room(at: &Hit, glass: &mut Boxes) {
    let q = Quat::from_rotation_arc(Vec3::Y, at.normal);
    glass.push((Mat4::from_scale_rotation_translation(Vec3::new(3.0, 0.15, 3.0), q, at.point), [1.0, 0.08, 0.05, 0.6]));
}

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
    match item {
        Item::Object(Object::Switch { spot, width, depth, rule, .. }) => {
            // A post for the hand; the area only where it counts.
            solid.push((stand(spot, Vec3::new(0.5, 1.8, 0.5), Vec3::ZERO), colour([0.35, 0.37, 0.40], 1.0)));
            solid.push((stand(spot, Vec3::new(0.9, 0.6, 0.9), Vec3::Y * 1.8), colour([0.95, 0.75, 0.05], 1.0)));
            if rule.uses_area() {
                for side in [-0.5, 0.5] {
                    solid.push((stand(spot, Vec3::new(0.25, 0.1, *depth), Vec3::X * (width * side)), colour([0.95, 0.75, 0.05], 1.0)));
                    solid.push((stand(spot, Vec3::new(*width, 0.1, 0.25), Vec3::Z * (depth * side)), colour([0.95, 0.75, 0.05], 1.0)));
                }
                glass.push((stand(spot, Vec3::new(*width, 0.06, *depth), Vec3::ZERO), colour([0.95, 0.75, 0.05], 0.25)));
            }
            return;
        }
        Item::Object(Object::Lift { spot, width, depth, way, call, .. }) => {
            let rgb = if matches!(call, Call::Channel(_)) { [0.30, 0.55, 0.35] } else { [0.25, 0.50, 0.70] };
            let (size, down, way) = (Vec3::new(*width, LIFT_THICK, *depth), Vec3::Y * (LIP - LIFT_THICK), Vec3::from_array(*way));
            // Raised a little, so that it can be told from the road it is flush with.
            solid.push((stand(spot, size, down + Vec3::Y * 0.06), colour(rgb, 1.0)));
            // The other end, and the corners on their way there.
            glass.push((stand(spot, size, down + way), colour(rgb, 0.45)));
            let along = Quat::from_rotation_arc(Vec3::Y, way.normalize_or(Vec3::Y));
            for (x, z) in [(-0.5, -0.5), (0.5, -0.5), (-0.5, 0.5), (0.5, 0.5)] {
                let foot = turn(spot.heading) * Vec3::new(x * width, 0.0, z * depth) + Vec3::from_array(spot.ground);
                solid.push((Mat4::from_scale_rotation_translation(Vec3::new(0.15, way.length(), 0.15), turn(spot.heading) * along, foot), colour(rgb, 1.0)));
            }
            return;
        }
        Item::Object(Object::Jump { spot, width, depth, push }) => {
            let rgb = [0.10, 0.65, 0.85];
            solid.push((stand(spot, Vec3::new(*width, 0.15, *depth), Vec3::ZERO), colour(rgb, 1.0)));
            // The first half second of a car that stood there.
            for i in 1..=6 {
                let t = i as f32 / 12.0;
                let at = Vec3::from_array(*push) * t + Vec3::NEG_Y * (0.5 * FALL * t * t);
                solid.push((stand(spot, Vec3::splat(0.5), at), colour(rgb, 1.0)));
            }
            return;
        }
        Item::Object(Object::Cube { spot, width, depth, size, there }) => {
            let rgb = [0.93, 0.62, 0.03];
            for side in [-0.5, 0.5] {
                solid.push((stand(spot, Vec3::new(0.3, 0.12, *depth), Vec3::X * (width * side)), colour(rgb, 1.0)));
                solid.push((stand(spot, Vec3::new(*width, 0.12, 0.3), Vec3::Z * (depth * side)), colour(rgb, 1.0)));
            }
            glass.push((stand(spot, Vec3::new(*width, 0.06, *depth), Vec3::ZERO), colour(rgb, 0.2)));
            if *there {
                solid.push((stand(spot, Vec3::splat(*size), Vec3::ZERO), colour([0.50, 0.52, 0.55], 1.0)));
                solid.push((stand(spot, Vec3::new(size * 0.6, size * 1.02, size * 0.6), Vec3::ZERO), colour([0.30, 0.31, 0.34], 1.0)));
            }
            return;
        }
        Item::Object(o @ Object::Tower { spot, .. }) => {
            let Some(t) = Tower::of(o) else { return };
            let rgb = if t.slows { [0.10, 0.55, 1.0] } else { [0.93, 0.62, 0.03] };
            solid.push((stand(spot, Vec3::new(3.0, 1.3, 3.0), Vec3::ZERO), colour([0.34, 0.36, 0.39], 1.0)));
            solid.push((stand(spot, Vec3::new(1.3, EYE - 0.7, 1.3), Vec3::ZERO), colour([0.34, 0.36, 0.39], 1.0)));
            solid.push((stand(spot, Vec3::new(2.2, 1.5, 2.3), Vec3::Y * (EYE - 0.75)), colour(rgb, 1.0)));
            solid.push((stand(spot, Vec3::new(0.8, 0.7, 1.7), Vec3::new(0.0, EYE - 0.35, 1.7)), colour([0.1, 0.1, 0.12], 1.0)));
            // As far as it sees.
            let n = ((t.angle / 6.0).ceil() as usize).max(4);
            let half = 0.5 * t.angle.to_radians();
            let place = |a: f32| Quat::from_rotation_y(a) * Vec3::Z * t.range;
            let around = Mat4::from_rotation_translation(turn(spot.heading), Vec3::from_array(spot.ground));
            let mut line = |a: Vec3, b: Vec3| {
                let way = b - a;
                let q = Quat::from_rotation_arc(Vec3::Z, way.normalize_or(Vec3::Z));
                solid.push((around * Mat4::from_scale_rotation_translation(Vec3::new(0.25, 0.12, way.length()), q, a + way * 0.5), colour(rgb, 1.0)));
            };
            for i in 0..n {
                let at = |i: usize| -half + 2.0 * half * i as f32 / n as f32;
                line(place(at(i)), place(at(i + 1)));
            }
            if t.angle < 360.0 {
                line(Vec3::ZERO, place(-half));
                line(Vec3::ZERO, place(half));
            }
            return;
        }
        Item::Object(Object::Gravity { spot, zone, strength, tilt }) => {
            let rgb = if *strength <= 1.0 { [0.25, 0.55, 1.0] } else { [1.0, 0.5, 0.15] };
            // For the whole track a sample of it over its point.
            let [w, d, h] = zone.unwrap_or([4.0, 4.0, 6.0]);
            for (x, z) in [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)] {
                solid.push((stand(spot, Vec3::new(0.2, h, 0.2), Vec3::new(x * w, 0.0, z * d)), colour(rgb, 1.0)));
            }
            for y in [0.0, h] {
                for side in [-0.5, 0.5] {
                    solid.push((stand(spot, Vec3::new(0.2, 0.2, d), Vec3::new(w * side, y, 0.0)), colour(rgb, 1.0)));
                    solid.push((stand(spot, Vec3::new(w, 0.2, 0.2), Vec3::new(0.0, y, d * side)), colour(rgb, 1.0)));
                }
            }
            glass.push((stand(spot, Vec3::new(w, h, d), Vec3::ZERO), colour(rgb, 0.12)));
            // The way things fall, as long as they fall hard.
            let way = Vec3::from_array(pull::direction(spot.heading, *tilt));
            let (from, long) = (Vec3::from_array(spot.ground) + Vec3::Y * (0.5 * h), 0.4 * h.min(12.0) * strength.max(0.1));
            let q = Quat::from_rotation_arc(Vec3::Y, way);
            solid.push((Mat4::from_scale_rotation_translation(Vec3::new(0.4, long, 0.4), q, from), colour(rgb, 1.0)));
            for i in 0..3 {
                let wide = 1.5 - 0.5 * i as f32;
                solid.push((Mat4::from_scale_rotation_translation(Vec3::new(wide, 0.45, wide), q, from + way * (long + 0.4 * i as f32)), colour(rgb, 1.0)));
            }
            return;
        }
        // What moves away shows where it goes to.
        Item::Object(o @ Object::Gate { spot, width, height, kind, fit, opens, .. }) => {
            let rgb = GATE;
            if let Some(opens) = opens.filter(|o| o.rule.uses_area()) {
                doorstep(&Frame::of(spot, *fit), &opens, colour([0.95, 0.75, 0.05], 1.0), solid, glass);
            }
            if fit.is_some() {
                let Some(d) = Door::of(o) else { return };
                let mut parts = Vec::new();
                d.parts(1.0, &mut parts);
                // Leaves and blades beside each other differ a little in shade and depth.
                let each = if *kind == GateKind::Iris { parts.len() / BLADES } else { parts.len() / 2 }.max(1);
                solid.extend(parts.iter().enumerate().map(|(i, p)| {
                    let k = i / each;
                    (block(p, 0.4 + 0.02 * k as f32), colour(rgb.map(|v| if k % 2 == 0 { v } else { 0.72 * v }), 1.0))
                }));
                return;
            }
            match kind {
                GateKind::Bars | GateKind::Iris => {}
                GateKind::Slide => {
                    let pocket = width * 0.5 / PANELS as f32;
                    for side in [-1.0, 1.0] {
                        solid.push((stand(spot, Vec3::new(pocket, *height, 0.9), Vec3::X * (side * 0.5 * (width + pocket))), colour(rgb, 1.0)));
                    }
                }
                GateKind::Roll => solid.push((stand(spot, Vec3::new(width + 0.8, 1.2, 1.0), Vec3::Y * height), colour(rgb, 1.0))),
            }
            if *kind == GateKind::Iris {
                let Some((y, r)) = Door::of(o).map(|d| d.round()) else { return };
                for i in 0..16 {
                    let a = std::f32::consts::TAU * i as f32 / 16.0;
                    let at = Vec3::new(1.2 * r * a.cos(), y + 1.2 * r * a.sin(), 0.0);
                    let place = Mat4::from_rotation_translation(turn(spot.heading), Vec3::from_array(spot.ground));
                    solid.push((place * Mat4::from_translation(at) * Mat4::from_rotation_z(a) * Mat4::from_translation(Vec3::Y * (-0.25 * r)) * Mat4::from_scale(Vec3::new(0.3 * r, 0.5 * r, 0.8)), colour(rgb, 1.0)));
                    glass.push((place * Mat4::from_translation(Vec3::new(0.5 * r * a.cos(), y + 0.5 * r * a.sin(), 0.0)) * Mat4::from_rotation_z(a) * Mat4::from_translation(Vec3::Y * (-0.2 * r)) * Mat4::from_scale(Vec3::new(r, 0.4 * r, 0.1)), colour(rgb, 0.12)));
                }
                return;
            }
        }
        _ => {}
    }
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
        Item::Object(Object::Gate { spot, width, height, .. }) => return arch(spot, *width, *height, GATE),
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
        Item::Object(Object::Pitch { spot, width, length, bowl }) => {
            let p = Pitch { spot: *spot, width: *width, length: *length, bowl: *bowl };
            let (goal, high) = (p.goal_width(), p.goal_height());
            for side in [-0.5, 0.5] {
                solid.push((stand(spot, Vec3::new(0.4, 0.1, *length), Vec3::X * (width * side)), colour([0.9; 3], 1.0)));
                solid.push((stand(spot, Vec3::new(*width, 0.1, 0.4), Vec3::Z * (length * side)), colour([0.9; 3], 1.0)));
                let rgb = if side < 0.0 { [0.10, 0.36, 1.0] } else { [1.0, 0.42, 0.04] };
                for x in [-0.5, 0.5] {
                    solid.push((stand(spot, Vec3::new(0.5, high, 0.5), Vec3::new(goal * x, 0.0, length * side)), colour(rgb, 1.0)));
                }
                solid.push((stand(spot, Vec3::new(goal, 0.5, 0.5), Vec3::new(0.0, high, length * side)), colour(rgb, 1.0)));
                glass.push((stand(spot, Vec3::new(goal, high, 0.1), Vec3::Z * (length * side)), colour(rgb, 0.3)));
            }
            solid.push((stand(spot, Vec3::new(*width, 0.1, 0.4), Vec3::ZERO), colour([0.9; 3], 1.0)));
        }
        Item::Portal(n, g) => {
            let (normal, up) = (Vec3::from_array(g.normal), Vec3::from_array(g.up));
            let axes = Mat4::from_cols(up.cross(normal).extend(0.0), up.extend(0.0), normal.extend(0.0), Vec3::from_array(g.center).extend(1.0));
            let [half_width, half_height] = HALF;
            let size = Vec3::new(2.0 * half_width, 2.0 * half_height, 0.2);
            let rgb = if n % 2 == 1 { [0.15, 0.45, 1.0] } else { [1.0, 0.50, 0.10] };
            glass.push((axes * Mat4::from_translation(Vec3::Y * -half_height) * Mat4::from_scale(size), colour(rgb, 0.6)));
        }
        Item::Area(a) => {
            let ([w, d, h], rgb) = (a.size, area_colour(a.look));
            glass.push((stand(&a.spot, Vec3::new(w, h, d), Vec3::ZERO), colour(rgb, 0.3)));
            // The twelve edges, a little outside so that no surface hides them.
            let t = 0.15;
            for (x, z) in [(-0.5, -0.5), (-0.5, 0.5), (0.5, -0.5), (0.5, 0.5)] {
                solid.push((stand(&a.spot, Vec3::new(t, h + t, t), Vec3::new(w * x, -t * 0.5, d * z)), colour(rgb, 1.0)));
            }
            for y in [-t * 0.5, h - t * 0.5] {
                for side in [-0.5, 0.5] {
                    solid.push((stand(&a.spot, Vec3::new(w, t, t), Vec3::new(0.0, y, d * side)), colour(rgb, 1.0)));
                    solid.push((stand(&a.spot, Vec3::new(t, t, d), Vec3::new(w * side, y, 0.0)), colour(rgb, 1.0)));
                }
            }
        }
        Item::Finish(_) | Item::Checkpoint(_) | Item::Object(Object::Gate { .. } | Object::Switch { .. } | Object::Lift { .. } | Object::Jump { .. } | Object::Cube { .. } | Object::Tower { .. } | Object::Gravity { .. }) => {}
    }
}

/// A line between two things that work together.
pub fn link(a: Vec3, b: Vec3, solid: &mut Boxes) {
    let Some(way) = (b - a).try_normalize() else { return };
    let size = Vec3::new(0.3, a.distance(b), 0.3);
    solid.push((Mat4::from_scale_rotation_translation(size, Quat::from_rotation_arc(Vec3::Y, way), a), [1.0, 0.85, 0.10, 1.0]));
}

fn area_colour(look: AreaLook) -> [f32; 3] {
    match look {
        AreaLook::Panel => [0.92, 0.94, 0.96],
        AreaLook::Quiet => [0.45, 0.75, 0.85],
        AreaLook::Dark => [0.12, 0.13, 0.16],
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
        shape(&Item::Object(Object::Gate { spot, width: 10.0, height: 4.0, channel: 1, kind: GateKind::Bars, fit: None, opens: None }), Look::Placed, &mut solid, &mut glass);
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
