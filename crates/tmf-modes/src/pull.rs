//! Places with a gravity of their own, and tracks: beside every simulation, which gets the difference to the usual one
//! as speed before each tick.

use crate::TICK_S;
use crate::math::{self, V3};
use crate::objects::{Object, Objects, Spot};

/// How fast cars fall in the game (m/s²): in the air, and with a wheel on the ground.
pub const AIR: f32 = 25.0;
pub const GROUND: f32 = 30.0;

#[derive(Clone, Copy, Debug)]
struct Place {
    /// With half of the width and depth, and the height.
    zone: Option<(Spot, V3)>,
    /// More than usual, 1 as the usual one.
    more: V3,
}

#[derive(Clone, Debug, Default)]
pub struct Pulls(Vec<Place>);

/// Direction things fall there, length 1.
pub fn direction(heading: f32, tilt: f32) -> V3 {
    // Through f64, so that the last bit of `sin` on a platform does not reach the f32.
    let (s, c) = f64::from(tilt).to_radians().sin_cos();
    let f = Spot { ground: [0.0; 3], heading }.forward();
    [f[0] * s as f32, -(c as f32), f[2] * s as f32]
}

impl Pulls {
    pub fn new(objects: &Objects) -> Pulls {
        let mut all: Vec<_> = objects.iter().filter_map(|o| {
            let Object::Gravity { spot, zone, strength, tilt } = *o else { return None };
            let g = math::scale(direction(spot.heading, tilt), strength);
            let more = math::sub(g, [0.0, -1.0, 0.0]);
            Some(Place { zone: zone.map(|[w, d, h]| (spot, [0.5 * w, h, 0.5 * d])), more })
        }).collect();
        // A zone counts before what holds for the whole track.
        all.sort_by_key(|p| p.zone.is_none());
        Pulls(all)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Before a tick: what a car at `p` gets as speed, the first zone it is in counts.
    pub fn at(&self, p: V3, grounded: bool) -> Option<V3> {
        let holds = |place: &&Place| place.zone.is_none_or(|(spot, [w, h, d])| {
            let l = spot.local(p);
            l[0].abs() <= w && l[2].abs() <= d && (-1.0..=h).contains(&l[1])
        });
        let usual = if grounded { GROUND } else { AIR };
        self.0.iter().find(holds).map(|p| math::scale(p.more, usual * TICK_S))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::Course;

    #[test]
    fn zones_count_before_the_whole_track() {
        let c = Course::parse("opentmf-mode 2\ngravity 0 0 0 0 all 0.5 0\ngravity 100 0 0 90 20 10 8 1 90\ngravity 100 0 0 0 40 40 30 0 0").unwrap();
        assert!(c.needs("machines"));
        let p = Pulls::new(&c.objects);
        let close = |a: Option<V3>, b: V3| assert!(math::distance(a.unwrap(), b) < 1e-5, "{a:?} {b:?}");
        let g = AIR * TICK_S;
        close(p.at([0.0; 3], true), [0.0, 0.5 * GROUND * TICK_S, 0.0]);
        close(p.at([0.0; 3], false), [0.0, 0.5 * g, 0.0]);
        // Sideways along +X: 5 m along the heading, 10 m across.
        close(p.at([104.0, 1.0, 9.0], false), [g, g, 0.0]);
        close(p.at([106.0, 1.0, 9.0], false), [0.0, g, 0.0]);
        close(p.at([104.0, 9.0, 9.0], false), [0.0, g, 0.0]);
        close(p.at([104.0, 31.0, 9.0], false), [0.0, 0.5 * g, 0.0]);
        assert_eq!(Pulls::new(&Default::default()).at([0.0; 3], false), None);
        assert_eq!(p.at([f32::NAN; 3], false).map(|v| v[1].is_finite()), Some(true));
    }
}
