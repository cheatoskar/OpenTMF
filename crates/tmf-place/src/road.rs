//! Where the road under a point ends to both sides, and start places along it.

use glam::Vec3;
use tmf_modes::objects::Spot;

use crate::items::{forward_of, heading_of, left_of};
use crate::text::Text;
use crate::world::World;

const STEP: f32 = 0.5;
/// A road is not wider to one side.
const WIDEST: f32 = 40.0;
/// Up or down within a step: kerbs are road, walls and edges are not.
const KERB: f32 = 0.35;

/// Both edges of the road across `heading`, left first. The road is what has the group of the ground under `p`; `None`: no
/// ground there, or no edge within reach (a square, a plain).
pub fn edges(world: &World, p: Vec3, heading: f32) -> Option<[Vec3; 2]> {
    let middle = world.ground(p, 1.0, 1.0)?;
    let edge = |side: Vec3| {
        let mut last = middle.point;
        for k in 1..=(WIDEST / STEP) as usize {
            let next = Vec3::new(middle.point.x, last.y, middle.point.z) + side * (STEP * k as f32);
            // From above the kerb, so a wall that begins here is found as something higher.
            match world.ground(next, 2.0, KERB).filter(|h| world.group(h.tag) == world.group(middle.tag) && (h.point.y - last.y).abs() <= KERB) {
                Some(h) => last = h.point,
                None => return Some(last),
            }
        }
        None
    };
    let left = left_of(heading);
    Some([edge(left)?, edge(-left)?])
}

/// `count` places in two columns behind `start`, the first one `lead` metres back, following the road. All or nothing.
pub fn grid_behind(world: &World, start: &Spot, count: usize, lead: f32) -> Result<Vec<Spot>, Text> {
    /// From one place to the next, which stands in the other column.
    const PITCH: f32 = 3.5;
    /// Room of a car to the edge of the road.
    const MARGIN: f32 = 1.4;
    const SIDE: f32 = 2.2;
    const BUMPER: f32 = 0.7;
    let mut heading = start.heading;
    let mut middle = world.ground(Vec3::from_array(start.ground), 1.0, 1.0).ok_or(Text::new("The start is not on the ground."))?.point;
    let mut out = Vec::new();
    for k in 0..count {
        let blocked = || Text::new("Behind the start there is room for %1 cars only.").with(k);
        let back = middle - forward_of(heading) * if k == 0 { lead } else { PITCH };
        let mut here = world.ground(back, 1.5, 1.5).ok_or_else(blocked)?.point;
        let sides = edges(world, here, heading);
        if let Some([l, r]) = sides {
            // Slowly to the middle: a run-off area or a side road must not pull the row away.
            let off = ((l + r) * 0.5 - here).dot(left_of(heading));
            here += left_of(heading) * off.clamp(-0.6, 0.6);
        }
        let free = |a: Vec3, b: Vec3| world.ray(a + Vec3::Y * BUMPER, b - a, (b - a).length()).is_none_or(|h| h.is_level());
        if !free(middle, here) {
            return Err(blocked());
        }
        if k > 0 {
            heading = heading_of(middle - here);
        }
        let room = sides.map_or(f32::INFINITY, |[l, r]| (l - here).length().min((r - here).length()) - MARGIN);
        let side = if k % 2 == 0 { 1.0 } else { -1.0 };
        let place = here + left_of(heading) * (side * SIDE.min(room.max(0.0)));
        let ground = world.ground(place, 1.0, 1.0).ok_or_else(blocked)?.point;
        if !free(here, ground) {
            return Err(blocked());
        }
        out.push(Spot { ground: ground.to_array(), heading });
        middle = here;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::tests::{floor, wall};

    #[test]
    fn a_road_ends_at_grass_walls_and_drops() {
        let mut all = floor([-6, -50], [6, 50], 0.0, 1);
        let w = World::new(all.clone());
        let [l, r] = edges(&w, Vec3::new(2.0, 0.0, 0.3), 0.0).unwrap();
        assert!((l.x - 6.0).abs() <= STEP && (r.x + 6.0).abs() <= STEP);
        all.extend(floor([-60, -50], [-6, 50], -0.02, 2));
        all.extend(floor([6, -50], [60, 50], 0.0, 1));
        let w = World::new(all.clone());
        assert!(edges(&w, Vec3::new(2.0, 0.0, 0.3), 0.0).is_none(), "open to the left");
        assert!(edges(&w, Vec3::new(2.0, 9.0, 0.3), 0.0).is_none(), "in the air");
        all.extend(floor([10, -50], [11, 50], 1.0, 1));
        all.extend(wall([10.0, -50.0], [10.0, 50.0], 1.0, 1));
        let [l, r] = edges(&World::new(all), Vec3::new(2.0, 0.0, 0.3), 0.0).unwrap();
        assert!((l.x - 10.0).abs() <= STEP && (r.x + 6.0).abs() <= STEP);
    }

    #[test]
    fn twelve_places_on_a_road() {
        let w = World::new(floor([-6, -60], [6, 10], 0.0, 1));
        let start = Spot { ground: [1.0, 0.0, 0.0], heading: 0.0 };
        let g = grid_behind(&w, &start, 12, 1.0).unwrap();
        for (a, b) in g.iter().zip(&g[1..]) {
            assert!(Vec3::from_array(a.ground).distance(Vec3::from_array(b.ground)) > 3.4);
            assert!(b.ground[2] < a.ground[2] && b.ground[0].abs() < 5.0);
        }
        let turn = |h: f32| h.min(360.0 - h);
        assert!(g.iter().all(|s| turn(s.heading) < 12.0));
        assert!(g[11].ground[2] > -45.0);
        let e = grid_behind(&World::new(floor([-6, -20], [6, 10], 0.0, 1)), &start, 12, 1.0).unwrap_err();
        assert!(e.to_string().contains("room for 6"), "{e}");
        assert!(grid_behind(&w, &Spot { ground: [0.0, 9.0, 0.0], heading: 0.0 }, 1, 1.0).is_err());
    }

    #[test]
    fn the_row_bends_with_the_road() {
        // A ring of 12 m width about the origin, radius 60 m.
        let mut all = Vec::new();
        let p = |a: f32, r: f32| forward_of(a) * r;
        for a in 0..180 {
            let (a, b) = (a as f32 * 2.0, a as f32 * 2.0 + 2.0);
            all.push(([p(a, 54.0), p(a, 66.0), p(b, 66.0)], 1));
            all.push(([p(a, 54.0), p(b, 66.0), p(b, 54.0)], 1));
        }
        let start = Spot { ground: [0.0, 0.0, 60.0], heading: 90.0 };
        for s in grid_behind(&World::new(all), &start, 12, 1.0).unwrap() {
            let at = Vec3::from_array(s.ground);
            assert!((55.0..65.0).contains(&at.length()), "{at}");
            assert!(forward_of(s.heading).dot(at.normalize()).abs() < 0.2, "along the road");
        }
    }

    #[test]
    fn narrow_roads_give_one_column() {
        let w = World::new(floor([-2, -60], [2, 10], 0.0, 1));
        let g = grid_behind(&w, &Spot { ground: [0.0; 3], heading: 0.0 }, 4, 1.0).unwrap();
        assert!(g.iter().all(|s| s.ground[0].abs() < 1.0));
    }
}
