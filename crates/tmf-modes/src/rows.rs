//! Item boxes on a track that has none of its own: a row across every checkpoint. Where it lies comes from the body the
//! car has to touch and from the faces of the track, not from the names of blocks: from the place where the block puts a
//! car back, the road is followed to both sides until it ends, and the row lies on what was found, upright on the road.
//! A checkpoint without a road in it (a ring) has its row in the middle of the body.

use tmf_scene::{RaceRole, RaceTrigger};

use crate::items::{BOX_HEIGHT, BOX_RADIUS, BoxSpot, Walls};
use crate::math::{add, cross, distance, dot, length, scale, sub, V3};
use crate::objects::MAX_ITEM_BOXES;

/// Between two boxes: as far as this if there is room, and never so near that a car takes two at once.
const APART: f32 = 6.0;
const NEAREST: f32 = 2.0 * BOX_RADIUS + 0.2;
/// From the middle of a box to the end of the road.
const MARGIN: f32 = 1.4;
/// Free room around the middle of a box, and along the road before and behind it.
const ROOM: f32 = 1.1;
const APPROACH: f32 = 3.0;
/// The road is followed in such steps; from one to the next it may bend by 25 degrees and jump by this much, less than a
/// kerb.
const STEP: f32 = 0.5;
const BEND: f32 = 0.9;
const JUMP: f32 = 0.25;
const WIDEST: f32 = 64.0;
/// A road goes on this far before or behind the body, at most this far from its plane; the lower side of a ring does not.
const ONWARD: f32 = 4.0;
const LEVEL: f32 = 1.2;
/// How far the road may lie outside of the body.
const OUTSIDE: f32 = 1.0;
/// Two checkpoints in the same place get one row.
const SAME_PLACE: f32 = 4.0;

fn unit(v: V3) -> Option<V3> {
    let l = length(v);
    (l > 1e-6 && l.is_finite()).then(|| scale(v, 1.0 / l))
}

/// The body of a checkpoint in its own directions.
struct Body {
    middle: V3,
    /// Left, up and the way the cars go.
    axes: [V3; 3],
    half: V3,
}

impl Body {
    fn of(t: &RaceTrigger) -> Option<Body> {
        let spawn = t.spawn.filter(|s| s.iter().flatten().all(|v| v.is_finite()));
        let above = spawn.and_then(|s| unit(s[1])).unwrap_or([0.0, 1.0, 0.0]);
        let forward = spawn.and_then(|s| unit(s[2]));
        // The body is thin along the road, so its largest faces look along it. That of a ring that lies flat does not say
        // where the cars go.
        let faces: Vec<V3> = t.triangles.iter().map(|[a, b, c]| scale(cross(sub(*b, *a), sub(*c, *a)), 0.5)).collect();
        let upright = faces.iter().filter_map(|f| unit(*f)).filter(|n| dot(*n, above).abs() < 0.7);
        let sum = |n: V3| {
            let same = faces.iter().filter(|f| dot(**f, n).abs() > 0.97 * length(**f));
            same.fold([0.0; 3], |s, f| add(s, scale(*f, dot(*f, n).signum())))
        };
        let largest = upright.map(sum).max_by(|a, b| length(*a).total_cmp(&length(*b)));
        let flat = length(sum(above)) > largest.map_or(0.0, length);
        let ahead = match (largest.filter(|_| !flat || forward.is_none()).and_then(unit), forward) {
            (Some(n), Some(f)) if dot(n, f).abs() > 0.7 => scale(n, dot(n, f).signum()),
            (_, Some(f)) => f,
            (n, None) => n?,
        };
        let up = unit(sub(above, scale(ahead, dot(above, ahead))))?;
        let axes = [cross(up, ahead), up, ahead];
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for p in t.triangles.iter().flatten() {
            for (i, a) in axes.iter().enumerate() {
                let d = dot(*p, *a);
                (lo[i], hi[i]) = (lo[i].min(d), hi[i].max(d));
            }
        }
        let middle = axes.iter().enumerate().fold([0.0; 3], |m, (i, a)| add(m, scale(*a, 0.5 * (lo[i] + hi[i]))));
        let half = std::array::from_fn(|i| 0.5 * (hi[i] - lo[i]));
        (t.triangles.len() > 1 && middle.iter().chain(&half).all(|v| v.is_finite())).then_some(Body { middle, axes, half })
    }

    /// From the middle, along left, up and ahead.
    fn local(&self, p: V3) -> V3 {
        self.axes.map(|a| dot(sub(p, self.middle), a))
    }

    fn holds(&self, p: V3) -> bool {
        let l = self.local(p);
        (0..3).all(|i| l[i].abs() <= self.half[i] + OUTSIDE)
    }
}

/// The first face between two points: where, and its normal towards the start.
fn face(walls: &dyn Walls, from: V3, to: V3) -> Option<(V3, V3)> {
    walls.face(from, to).map(|(s, n)| (add(from, scale(sub(to, from), s)), n))
}

/// A point of the road and its normal.
type Ground = (V3, V3);

/// The road in the middle of the body, or next to it.
fn below(b: &Body, spawn: Option<V3>, walls: &dyn Walls) -> Option<Ground> {
    // A car is put back a little above the road, but under what hangs over it.
    let high = match spawn.map(|s| b.local(s)[1]).filter(|h| h.abs() <= b.half[1] + 3.0) {
        Some(h) => h + 1.5,
        None => b.half[1],
    };
    let low = -b.half[1] - OUTSIDE;
    let aside = std::iter::successors(Some(0.0f32), |s| Some(s + 1.0)).take_while(|s| *s <= b.half[0] - 1.0);
    aside.flat_map(|s| [s, -s]).find_map(|s| {
        let at = |h: f32| add(add(b.middle, scale(b.axes[0], s)), scale(b.axes[1], h));
        // What looks down is the roof of a tunnel or the lower side of a sign.
        let (mut from, to) = (at(high), at(low.min(high - 0.1)));
        for _ in 0..8 {
            let (p, n) = face(walls, from, to)?;
            if dot(n, b.axes[1]) > 0.5 && b.holds(p) {
                return Some((p, n));
            }
            from = sub(p, scale(b.axes[1], 0.02));
        }
        None
    })
}

fn goes_on(b: &Body, (p, n): Ground, walls: &dyn Walls) -> bool {
    let Some(way) = unit(sub(b.axes[2], scale(n, dot(b.axes[2], n)))) else { return false };
    [1.0, -1.0].iter().any(|side| {
        let at = add(p, scale(way, side * (b.half[2] + ONWARD)));
        face(walls, add(at, scale(n, LEVEL)), sub(at, scale(n, LEVEL))).is_some_and(|(_, m)| dot(m, n) > 0.5)
    })
}

/// From `start` along the road to one side (`side`: 1 or -1) until it ends in grass, at an edge or a wall, or the body
/// does.
fn follow(b: &Body, start: Ground, side: f32, walls: &dyn Walls) -> Vec<Ground> {
    let mut out = Vec::new();
    let (mut p, mut n) = start;
    let grass = |p: V3, n: V3| walls.grass(add(p, scale(n, 0.3)), sub(p, scale(n, 0.3)));
    let on_grass = grass(p, n);
    while (out.len() as f32) * STEP < WIDEST {
        let Some(way) = unit(cross(n, b.axes[2])).map(|w| scale(w, side * STEP)) else { break };
        let over = |p: V3| add(p, scale(n, BOX_HEIGHT));
        let q = add(p, way);
        if walls.face(over(p), over(q)).is_some() {
            break;
        }
        let Some((at, m)) = face(walls, over(q), sub(q, scale(n, 0.6))) else { break };
        if dot(m, n) < BEND || dot(sub(at, q), n).abs() > JUMP || !b.holds(at) || (!on_grass && grass(at, m)) {
            break;
        }
        (p, n) = (at, m);
        out.push((p, n));
    }
    out
}

/// Nothing stands where the box is or right before or behind it.
fn free(b: &Body, spot: &BoxSpot, walls: &dyn Walls) -> bool {
    let middle = spot.middle();
    let Some(left) = unit(cross(spot.up, b.axes[2])) else { return false };
    let ahead = cross(left, spot.up);
    let ways = [scale(left, ROOM), scale(left, -ROOM), scale(spot.up, ROOM), scale(ahead, APPROACH), scale(ahead, -APPROACH)];
    // The road itself may rise.
    ways.into_iter().all(|w| walls.face(middle, add(middle, w)).is_none_or(|(_, n)| dot(n, spot.up) > 0.5))
}

/// How many boxes fit side by side into this width, and how far apart.
fn fit(width: f32) -> (usize, f32) {
    let room = width - 2.0 * MARGIN;
    match room {
        r if r >= 2.0 * NEAREST => (3, APART.min(0.5 * r)),
        r if r >= NEAREST => (2, APART.min(r)),
        r if r >= -0.4 => (1, 0.0),
        _ => (0, 0.0),
    }
}

/// What was found at a checkpoint.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    /// From left to right: three, or fewer where there is no room.
    pub boxes: Vec<BoxSpot>,
    /// Of the road, or of the body where there is none.
    pub width: f32,
    pub in_air: bool,
}

pub fn row(t: &RaceTrigger, walls: &dyn Walls) -> Row {
    let Some(b) = Body::of(t) else { return Row::default() };
    let start = below(&b, t.spawn.map(|s| s[3]), walls).filter(|g| goes_on(&b, *g, walls));
    let mut center = 0;
    let road: Vec<Ground> = match start {
        Some(start) => {
            let mut all = follow(&b, start, 1.0, walls);
            all.reverse();
            center = all.len();
            all.push(start);
            all.extend(follow(&b, start, -1.0, walls));
            all
        }
        None => {
            let steps = (b.half[0].min(0.5 * WIDEST) / STEP) as i32;
            center = steps as usize;
            (-steps..=steps).map(|i| (add(b.middle, add(scale(b.axes[0], -STEP * i as f32), scale(b.axes[1], -BOX_HEIGHT))), b.axes[1])).collect()
        }
    };
    let width = (road.len() - 1) as f32 * STEP;
    let (count, apart) = fit(width);
    let mut out: Vec<BoxSpot> = Vec::new();
    // In the middle of the checkpoint if the road reaches as far to both sides.
    let half = (0.5 * count.saturating_sub(1) as f32 * apart + MARGIN) / STEP;
    let last = (road.len() - 1) as f32;
    let center = if 2.0 * half < last { (center as f32).clamp(half, last - half) } else { 0.5 * last };
    for i in 0..count {
        let want = center + (i as f32 - 0.5 * (count - 1) as f32) * apart / STEP;
        // A post in the way: a little to the side.
        for off in [0.0, 1.0, -1.0, 2.0, -2.0, 3.0, -3.0, 4.0, -4.0] {
            let k = (want + off).round();
            let edge = (MARGIN - 0.2) / STEP;
            if k < edge.floor() || k > (road.len() - 1) as f32 - edge.floor() {
                continue;
            }
            let (ground, up) = road[k as usize];
            let spot = BoxSpot { ground, up };
            if out.iter().all(|o| distance(o.middle(), spot.middle()) >= NEAREST - 0.01) && free(&b, &spot, walls) {
                out.push(spot);
                break;
            }
        }
    }
    Row { boxes: out, width, in_air: start.is_none() }
}

/// The rows of all checkpoints, or of every `every`-th, counted back from the finish; the same for all who have the track.
pub fn of_track(triggers: &[RaceTrigger], every: u32, walls: &dyn Walls) -> Vec<BoxSpot> {
    let middle = |t: &RaceTrigger| Body::of(t).map(|b| b.middle);
    let mut left: Vec<(V3, &RaceTrigger)> = triggers.iter().filter(|t| t.role == RaceRole::Checkpoint).filter_map(|t| Some((middle(t)?, t))).collect();
    let mut at = triggers.iter().filter(|t| matches!(t.role, RaceRole::Finish | RaceRole::StartFinish)).find_map(middle).or(left.first().map(|l| l.0)).unwrap_or_default();
    // The next one is the nearest: the order of the race is not known.
    let mut rows: Vec<Vec<BoxSpot>> = Vec::new();
    let mut places: Vec<V3> = Vec::new();
    while let Some(i) = (0..left.len()).min_by(|a, b| distance(left[*a].0, at).total_cmp(&distance(left[*b].0, at))) {
        let (m, t) = left.swap_remove(i);
        at = m;
        if places.iter().any(|p| distance(*p, m) < SAME_PLACE) {
            continue;
        }
        if places.len() as u32 % every.max(1) == 0 {
            rows.push(row(t, walls).boxes);
        }
        places.push(m);
    }
    if rows.iter().map(Vec::len).sum::<usize>() > MAX_ITEM_BOXES {
        rows.iter_mut().filter(|r| !r.is_empty()).for_each(|r| *r = vec![r[r.len() / 2]]);
    }
    let mut all: Vec<BoxSpot> = rows.into_iter().flatten().collect();
    all.truncate(MAX_ITEM_BOXES);
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::items::ItemSet;
    use crate::{Game, math};

    #[derive(Debug, Default)]
    struct World(Vec<[V3; 3]>);

    impl World {
        /// From corner to corner, seen from both sides.
        fn quad(mut self, a: V3, b: V3, c: V3, d: V3) -> World {
            self.0.extend([[a, b, c], [a, c, d]]);
            self
        }

        /// Road along +Z, from `x0` to `x1`, at a height that depends on the place.
        fn road(self, x0: f32, x1: f32, y: impl Fn(f32, f32) -> f32) -> World {
            let p = |x: f32, z: f32| [x, y(x, z), z];
            self.quad(p(x0, -30.0), p(x1, -30.0), p(x1, 30.0), p(x0, 30.0))
        }

        fn turned(mut self, q: [f32; 4]) -> World {
            self.0.iter_mut().flatten().for_each(|p| *p = math::rotate(q, *p));
            self
        }
    }

    impl Walls for World {
        fn face(&self, from: V3, to: V3) -> Option<(f32, V3)> {
            let way = sub(to, from);
            let hit = |[a, b, c]: &[V3; 3]| {
                let (e1, e2) = (sub(*b, *a), sub(*c, *a));
                let p = cross(way, e2);
                let det = dot(e1, p);
                if det.abs() < 1e-9 {
                    return None;
                }
                let s = sub(from, *a);
                let q = cross(s, e1);
                let (u, v, share) = (dot(s, p) / det, dot(way, q) / det, dot(e2, q) / det);
                let n = unit(cross(e1, e2))?;
                (u >= -1e-4 && v >= -1e-4 && u + v <= 1.0001 && (0.0..=1.0).contains(&share)).then_some((share, if dot(n, way) > 0.0 { scale(n, -1.0) } else { n }))
            };
            self.0.iter().filter_map(hit).min_by(|a, b| a.0.total_cmp(&b.0))
        }
    }

    /// A body like those of the game: 32 m wide, 1 m thick, from 1 m under the ground to 7 m above, spawn on the road.
    fn gate(half: V3, lift: f32) -> RaceTrigger {
        let c = |i: usize| [if i & 1 == 0 { -half[0] } else { half[0] }, lift + if i & 2 == 0 { -half[1] } else { half[1] }, if i & 4 == 0 { -half[2] } else { half[2] }];
        let faces = [[0, 2, 6, 4], [1, 5, 7, 3], [0, 4, 5, 1], [2, 3, 7, 6], [0, 1, 3, 2], [4, 6, 7, 5]];
        let triangles = faces.iter().flat_map(|f| [[c(f[0]), c(f[1]), c(f[2])], [c(f[0]), c(f[2]), c(f[3])]]).collect();
        RaceTrigger { role: RaceRole::Checkpoint, block_name: String::new(), triangles, spawn: Some([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.5, 0.0]]) }
    }

    fn row(t: &RaceTrigger, walls: &dyn Walls) -> Vec<BoxSpot> {
        super::row(t, walls).boxes
    }

    fn wide() -> RaceTrigger {
        gate([16.0, 4.0, 0.5], 3.0)
    }

    fn turned(mut t: RaceTrigger, q: [f32; 4]) -> RaceTrigger {
        t.triangles.iter_mut().flatten().for_each(|p| *p = math::rotate(q, *p));
        t.spawn = t.spawn.map(|s| s.map(|v| math::rotate(q, v)));
        t
    }

    fn near(a: V3, b: V3) -> bool {
        distance(a, b) < 0.4
    }

    #[test]
    fn three_across_a_level_road() {
        let r = row(&wide(), &World::default().road(-10.0, 10.0, |_, _| 0.0));
        assert_eq!(r.len(), 3, "{r:?}");
        for (s, x) in r.iter().zip([6.0, 0.0, -6.0]) {
            assert!(near(s.ground, [x, 0.0, 0.0]) && s.up[1] > 0.999, "{s:?}");
        }
    }

    #[test]
    fn a_narrow_road_has_fewer() {
        let count = |w: f32| row(&wide(), &World::default().road(-0.5 * w, 0.5 * w, |_, _| 0.0));
        assert_eq!([20.0, 14.0, 10.0, 5.0].map(|w| count(w).len()), [3, 3, 2, 1]);
        for w in [14.0f32, 10.0, 5.0, 3.0] {
            assert!(count(w).iter().all(|s| s.ground[0].abs() <= 0.5 * w - 1.0), "{w}: never beside the road");
        }
        let three = count(14.0);
        assert!(three.windows(2).all(|p| distance(p[0].ground, p[1].ground) >= 2.0 * BOX_RADIUS));
    }

    #[test]
    fn off_the_middle_it_lies_on_the_road() {
        let r = row(&wide(), &World::default().road(-2.0, 14.0, |_, _| 0.0));
        assert!(r.len() == 3 && r.iter().all(|s| s.ground[0] >= -1.0) && r[1].ground[0] < 6.1, "{r:?}");
        let r = row(&wide(), &World::default().road(5.0, 14.0, |_, _| 0.0));
        assert!(r.len() == 2 && r.iter().all(|s| s.ground[0] > 6.0), "the road is not under the spawn: {r:?}");
    }

    #[test]
    fn tilted_to_the_side_they_stand_upright_on_the_road() {
        for slope in [0.27f32, -0.27, 0.5, -0.5] {
            let r = row(&wide(), &World::default().road(-10.0, 10.0, |x, _| x * slope));
            let up = unit([-slope, 1.0, 0.0]).unwrap();
            assert_eq!(r.len(), 3, "{slope}: {r:?}");
            assert!(r.iter().all(|s| (s.ground[1] - s.ground[0] * slope).abs() < 0.01 && near(s.up, up)), "{slope}: {r:?}");
            assert!(distance(r[0].ground, r[1].ground) > 5.4);
        }
    }

    #[test]
    fn uphill_and_downhill() {
        for slope in [0.5f32, -0.5, 0.25] {
            let r = row(&wide(), &World::default().road(-10.0, 10.0, |_, z| z * slope));
            assert!(r.len() == 3 && r.iter().all(|s| s.ground[1].abs() < 0.3 && dot(s.up, unit([0.0, 1.0, -slope]).unwrap()) > 0.999), "{slope}: {r:?}");
        }
    }

    #[test]
    fn under_a_roof_between_walls() {
        let wall = |w: World, x: f32| w.quad([x, 0.0, -30.0], [x, 6.0, -30.0], [x, 6.0, 30.0], [x, 0.0, 30.0]);
        let hall = World::default().road(-16.0, 16.0, |_, _| 0.0).road(-16.0, 16.0, |_, _| 6.0);
        let r = row(&wide(), &wall(wall(hall, -8.0), 8.0));
        assert!(r.len() == 3 && r.iter().all(|s| s.ground[1].abs() < 0.01 && s.ground[0].abs() < 7.0), "{r:?}");
        // A spawn point is not needed for it.
        let t = RaceTrigger { spawn: None, ..gate([16.0, 2.5, 0.5], 2.0) };
        assert_eq!(row(&t, &World::default().road(-10.0, 10.0, |_, _| 0.0)).len(), 3);
    }

    #[test]
    fn beside_a_post_and_not_through_a_barrier() {
        let post = |w: World, x: f32| w.quad([x - 0.4, 0.0, 0.8], [x + 0.4, 0.0, 0.8], [x + 0.4, 4.0, 0.8], [x - 0.4, 4.0, 0.8]);
        let r = row(&wide(), &post(World::default().road(-10.0, 10.0, |_, _| 0.0), 6.0));
        assert!(r.len() == 3 && (r[0].ground[0] - 6.0).abs() >= 0.4, "{r:?}");
        let barrier = World::default().road(-10.0, 10.0, |_, _| 0.0).quad([0.0, 0.0, 1.0], [10.0, 0.0, 1.0], [10.0, 3.0, 1.0], [0.0, 3.0, 1.0]);
        let r = row(&wide(), &barrier);
        assert!(!r.is_empty() && r.iter().all(|s| s.ground[0] < 0.0), "{r:?}");
    }

    #[test]
    fn a_kerb_ends_the_road() {
        let road = World::default().road(-8.0, 8.0, |_, _| 0.0).road(8.0, 12.0, |_, _| 0.4).road(-12.0, -8.0, |_, _| 0.4);
        assert!(row(&wide(), &road).iter().all(|s| s.ground[0].abs() < 7.0 && s.ground[1] == 0.0));
    }

    #[test]
    fn grass_beside_the_road_is_not_the_road() {
        #[derive(Debug)]
        struct Verge(World);
        impl Walls for Verge {
            fn face(&self, from: V3, to: V3) -> Option<(f32, V3)> {
                self.0.face(from, to)
            }
            fn grass(&self, from: V3, _: V3) -> bool {
                from[0].abs() > 5.0
            }
        }
        let r = row(&wide(), &Verge(World::default().road(-12.0, 12.0, |_, _| 0.0)));
        assert!(r.len() == 2 && r.iter().all(|s| s.ground[0].abs() < 4.0), "{r:?}");
    }

    #[test]
    fn on_a_wall_and_on_the_ceiling_of_a_loop() {
        let flat = || World::default().road(-10.0, 10.0, |_, _| 0.0);
        let h = std::f32::consts::FRAC_1_SQRT_2;
        // Half a turn and a quarter turn around the way the cars go; half a turn around the axis across it.
        for q in [[0.0, 0.0, 1.0, 0.0], [0.0, 0.0, h, h], [1.0, 0.0, 0.0, 0.0]] {
            let r = row(&turned(wide(), q), &flat().turned(q));
            assert_eq!(r.len(), 3, "{q:?}");
            assert!(r.iter().all(|s| near(s.up, math::rotate(q, [0.0, 1.0, 0.0]))), "{q:?}: {r:?}");
        }
    }

    #[test]
    fn a_ring_in_the_air_and_one_near_the_ground() {
        let ring = gate([8.0, 8.0, 0.5], 30.0);
        let ring = RaceTrigger { spawn: ring.spawn.map(|s| [s[0], s[1], s[2], [0.0, 30.0, 0.0]]), ..ring };
        let r = row(&ring, &World::default().road(-50.0, 50.0, |_, _| 0.0));
        assert!(r.len() == 3 && r.iter().all(|s| (s.middle()[1] - 30.0).abs() < 0.01 && s.middle()[0].abs() < 7.0), "{r:?}");
        assert!(row(&ring, &World::default().road(-50.0, 50.0, |_, _| 24.0)).iter().all(|s| s.ground[1] == 24.0));
    }

    #[test]
    fn the_lower_side_of_a_ring_is_no_road() {
        let ring = gate([8.0, 8.0, 1.0], 30.0);
        let ring = RaceTrigger { spawn: ring.spawn.map(|s| [s[0], s[1], s[2], [0.0, 30.0, 0.0]]), ..ring };
        let arc = World::default().quad([-6.0, 22.5, -1.5], [6.0, 22.5, -1.5], [6.0, 22.5, 1.5], [-6.0, 22.5, 1.5]);
        assert!(row(&ring, &arc).iter().all(|s| (s.middle()[1] - 30.0).abs() < 0.01));
        assert_eq!(row(&ring, &arc).len(), 3);
    }

    #[test]
    fn a_ring_that_lies_flat_has_its_row_across_the_way_of_the_spawn() {
        let r = row(&gate([12.0, 0.5, 12.0], 30.0), &World::default());
        assert_eq!(r.len(), 3);
        assert!(r.iter().all(|s| (s.middle()[1] - 30.0).abs() < 0.01 && s.ground[2].abs() < 0.01), "{r:?}");
    }

    #[test]
    fn nothing_usable_gives_nothing() {
        let world = World::default().road(-10.0, 10.0, |_, _| 0.0);
        for t in [RaceTrigger::default(), RaceTrigger { triangles: vec![[[f32::NAN; 3]; 3]; 4], ..Default::default() }, RaceTrigger { triangles: vec![[[1.0; 3]; 3]; 4], ..Default::default() }] {
            assert!(row(&t, &world).is_empty(), "{t:?}");
        }
    }

    #[test]
    fn every_second_checkpoint_and_no_more_than_allowed() {
        let shifted = |z: f32, role| {
            let mut t = wide();
            t.role = role;
            t.triangles.iter_mut().flatten().for_each(|p| p[2] += z);
            t.spawn.as_mut().unwrap()[3][2] += z;
            t
        };
        let world = World::default().quad([-10.0, 0.0, -10.0], [10.0, 0.0, -10.0], [10.0, 0.0, 9000.0], [-10.0, 0.0, 9000.0]);
        let mut all: Vec<_> = (1..5).map(|i| shifted(100.0 * i as f32, RaceRole::Checkpoint)).collect();
        all.push(shifted(500.0, RaceRole::Finish));
        // One more in the same place.
        all.push(shifted(101.0, RaceRole::Checkpoint));
        assert_eq!(of_track(&all, 1, &world).len(), 12);
        let second: Vec<f32> = of_track(&all, 2, &world).iter().map(|s| s.ground[2].round()).collect();
        assert_eq!(second, [400.0, 400.0, 400.0, 200.0, 200.0, 200.0]);
        assert_eq!(of_track(&all, 99, &world).len(), 3, "never none");
        all.reverse();
        assert_eq!(of_track(&all, 2, &world).len(), 6);
        let many: Vec<_> = (0..90).map(|i| shifted(50.0 * i as f32, RaceRole::Checkpoint)).collect();
        assert_eq!(of_track(&many, 1, &world).len(), 90);
        assert!(of_track(&[], 1, &world).is_empty());
    }

    /// A car on the road takes the box it drives over, and only that one.
    #[test]
    fn a_tilted_box_is_taken_one_by_one() {
        let world = World::default().road(-10.0, 10.0, |x, _| x * 0.5);
        let r = row(&wide(), &world);
        for lane in 0..3 {
            let mut g = Game::new(1, 1).with_boxes(r.clone(), None).allow_items(ItemSet::ALL);
            let mut out = crate::Outcome::default();
            for i in 0..100 {
                let at = add(add(r[lane].ground, scale(r[lane].up, 0.5)), [0.0, 0.0, -10.0 + 0.2 * i as f32]);
                let p = crate::PlayerTick { motion: tmf_scene::CarMotion { position: at, rotation: [0.0, 0.0, 0.0, 1.0], velocity: [0.0, 0.0, 20.0], ..Default::default() }, ground: [Some(0); 4], progress: 0, respawns: 0, finish_ms: None, button: false, burned: 0 };
                g.tick(&[Some(p)], &mut out);
            }
            let left = g.view().boxes;
            assert_eq!((0..3).filter(|i| !left[*i]).collect::<Vec<_>>(), [lane]);
        }
    }
}
