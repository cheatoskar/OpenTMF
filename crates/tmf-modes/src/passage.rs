//! Things that fly through portals. Cars do so in the client, which knows their size and turns them.

use crate::math::{self, V3};
use crate::portals::{Gate, HALF};

/// Something flying goes in this far before the surface, so that the wall behind does not take it first.
const SKIN: f32 = 0.1;
/// Flying along over a floor with a portal in it at most this high goes in as well, as a car rolls in.
const OVER: f32 = 1.5;

/// Where and how something comes out of a portal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Out {
    /// Share of the way up to the portal.
    pub share: f32,
    pub at: V3,
    pub velocity: V3,
}

/// Across, up and off the surface of `g`.
fn local(g: &Gate, d: V3) -> V3 {
    [math::dot(d, math::cross(g.up, g.normal)), math::dot(d, g.up), math::dot(d, g.normal)]
}

fn world(g: &Gate, [x, y, z]: V3) -> V3 {
    math::add(math::scale(math::cross(g.up, g.normal), x), math::add(math::scale(g.up, y), math::scale(g.normal, z)))
}

/// A point flying from `from` to `to` goes into `gate` and comes out of `other`.
fn through(gate: &Gate, other: &Gate, from: V3, to: V3, velocity: V3) -> Option<Out> {
    let (a, b) = (local(gate, math::sub(from, gate.center)), local(gate, math::sub(to, gate.center)));
    let inside = |p: V3| {
        let (x, y) = (p[0] / HALF[0], p[1] / HALF[1]);
        x * x * x * x + y * y * y * y < 1.0
    };
    if a[2] > 0.0 && b[2] <= SKIN && b[2] < a[2] {
        let share = ((a[2] - SKIN) / (a[2] - b[2])).clamp(0.0, 1.0);
        let p = math::add(a, math::scale(math::sub(b, a), share));
        if inside(p) {
            // In against one normal, out along the other; right and left as seen by someone who goes through.
            let v = local(gate, velocity);
            let at = math::add(other.center, world(other, [-p[0], p[1], 2.0 * SKIN]));
            return Some(Out { share, at, velocity: world(other, [-v[0], v[1], -v[2]]) });
        }
    }
    if gate.normal[1] > 0.7 && (0.0..OVER).contains(&b[2]) && !inside(a) && inside(b) {
        let at = math::add(other.center, math::scale(other.normal, 2.0 * SKIN));
        return Some(Out { share: 1.0, at, velocity: math::scale(other.normal, math::length(velocity)) });
    }
    None
}

/// The first portal on the way.
pub fn pass(pairs: &[[Gate; 2]], from: V3, to: V3, velocity: V3) -> Option<Out> {
    let both = pairs.iter().flat_map(|[a, b]| [(a, b), (b, a)]);
    both.filter_map(|(a, b)| through(a, b, from, to, velocity)).min_by(|x, y| x.share.total_cmp(&y.share))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_flies_in_comes_out_of_the_other() {
        // In a wall across +Z, out of one that looks along +X.
        let a = Gate::new([0.0, 2.0, 50.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]).unwrap();
        let b = Gate::new([100.0, 2.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]).unwrap();
        let o = pass(&[[a, b]], [1.0, 1.0, 49.5], [1.0, 1.0, 50.5], [0.0, 0.0, 100.0]).unwrap();
        assert!((o.share - 0.4).abs() < 1e-4, "{o:?}");
        assert!(math::distance(o.velocity, [100.0, 0.0, 0.0]) < 1e-3, "{o:?}");
        // Left of the way in (+X when looking along +Z) is left of the way out (-Z when looking along +X).
        assert!(math::distance(o.at, [100.2, 1.0, -1.0]) < 1e-3, "{o:?}");
        assert_eq!(pass(&[[a, b]], [4.0, 1.0, 49.5], [4.0, 1.0, 50.5], [0.0, 0.0, 100.0]), None, "beside it");
        assert_eq!(pass(&[[a, b]], [1.0, 1.0, 49.0], [1.0, 1.0, 48.0], [0.0, 0.0, -100.0]), None, "away from it");
        // A floor: along over it, out of the wall ahead.
        let f = Gate::new([0.0, 0.0, 20.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]).unwrap();
        let o = pass(&[[f, b]], [0.0, 0.7, 17.0], [0.0, 0.7, 18.0], [0.0, 0.0, 100.0]).unwrap();
        assert!(math::distance(o.velocity, [100.0, 0.0, 0.0]) < 1e-3, "{o:?}");
    }
}
