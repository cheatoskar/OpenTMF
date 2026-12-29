//! The walls of a pitch with a rounded foot ([`super::Pitch::bowl`]) and its roof: cars drive up them and over, the ball
//! rolls up them. One shape said twice: as triangles for the physics of the cars and for the picture ([`shell`]), and as a
//! formula for the ball ([`Pitch::wall`]), so that a server needs neither the physics engine nor the files of the game.
//!
//! Seen from above a rectangle with round corners, cut upright a quarter of a circle, a straight wall and another quarter of
//! a circle that ends in the flat roof. In the end walls the goals are cut out; the foot of the wall ends at their posts.

use super::Pitch;
use crate::math::{self, V3};

/// Pieces of the quarter circle at the foot and under the roof, and of a corner.
const STEPS: usize = 14;
const TURNS: usize = 12;
/// Longest piece of a wall along the pitch (m).
const PIECE: f32 = 8.0;

/// What a face belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    /// The round foot of the wall.
    Foot,
    Wall,
    /// The round way from the wall to the roof.
    Brow,
    Roof,
    /// The ends of the foot beside a goal, and the inside of the goal.
    Goal(u8),
}

/// Faces seen from inside, in the pitch: across, up, along.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shell {
    pub points: Vec<V3>,
    pub normals: Vec<V3>,
    /// Along the wall and up it, in metres.
    pub flat: Vec<[f32; 2]>,
    pub triangles: Vec<([u32; 3], Part)>,
}

impl Shell {
    /// Corners in any order around; `n` says which side is the inside.
    fn quad(&mut self, p: [V3; 4], n: [V3; 4], flat: [[f32; 2]; 4], part: Part) {
        let first = self.points.len() as u32;
        self.points.extend(p);
        self.normals.extend(n);
        self.flat.extend(flat);
        for [a, b, c] in [[0, 1, 2], [0, 2, 3]] {
            let face = math::cross(math::sub(p[b], p[a]), math::sub(p[c], p[a]));
            if math::length(face) < 1e-6 {
                continue;
            }
            let mean = math::add(math::add(n[a], n[b]), n[c]);
            let t = if math::dot(face, mean) > 0.0 { [a, b, c] } else { [a, c, b] };
            self.triangles.push((t.map(|i| first + i as u32), part));
        }
    }

    /// A flat one with the same normal everywhere.
    fn plate(&mut self, p: [V3; 4], n: V3, flat: [[f32; 2]; 4], part: Part) {
        self.quad(p, [n; 4], flat, part);
    }
}

/// A place on the line of the wall: seen from above, the way inwards, and metres since the start.
#[derive(Clone, Copy)]
struct Post {
    at: [f32; 2],
    inwards: [f32; 2],
    way: f32,
}

/// What holds the glass: outside of it, only to be seen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Beam {
    pub from: V3,
    pub to: V3,
    pub thick: f32,
}

/// Metres between two pillars.
const PILLARS: f32 = 26.0;

/// Pieces of a pillar where it bends over to the roof.
const BENDS: usize = 6;

/// Pillars around the pitch that go on over the roof, and rails along the foot of the wall and both ends of its brow.
pub fn beams(p: &Pitch) -> Vec<Beam> {
    let mut out = Vec::new();
    if p.bowl <= 0.0 {
        return out;
    }
    let (r, top) = (p.brow(), p.ceiling());
    let behind = |q: &Post, far: f32, y: f32| [q.at[0] - q.inwards[0] * far, y, q.at[1] - q.inwards[1] * far];
    for (side, half) in line(p).into_iter().enumerate() {
        let long = half.last().map_or(0.0, |q| q.way);
        let n = (long / PILLARS).round().max(1.0);
        for i in 0..=n as usize {
            let way = long * i as f32 / n;
            let Some(q) = half.iter().min_by(|a, b| (a.way - way).abs().total_cmp(&(b.way - way).abs())) else { continue };
            out.push(Beam { from: behind(q, 0.5, 0.0), to: behind(q, 0.5, top - r), thick: 0.6 });
            let bend = |k: usize| {
                let (s, c) = (std::f32::consts::FRAC_PI_2 * k as f32 / BENDS as f32).sin_cos();
                behind(q, (r + 0.5) * c - r, top - r + (r + 0.5) * s)
            };
            out.extend((0..BENDS).map(|k| Beam { from: bend(k), to: bend(k + 1), thick: 0.5 }));
            // Across to the other side, once.
            if side == 0 && q.inwards[1] == 0.0 {
                let [x, y, z] = bend(BENDS);
                out.push(Beam { from: [-x, y, z], to: [x, y, z], thick: 0.4 });
            }
        }
        for q in half.windows(2) {
            for (far, y, thick) in [(0.3, p.bowl, 0.35), (0.3, top - r, 0.5), (-r, top + 0.3, 0.5)] {
                out.push(Beam { from: behind(&q[0], far, y), to: behind(&q[1], far, y), thick });
            }
        }
    }
    let (g, line) = (p.goal_width() * 0.5, p.length * 0.5);
    for (out_by, y) in [(0.3, top - r), (-r, top + 0.3)] {
        out.extend([-line - out_by, line + out_by].map(|z| Beam { from: [-g, y, z], to: [g, y, z], thick: 0.5 }));
    }
    out
}

/// The line of the wall in pieces, without the two goals.
fn line(p: &Pitch) -> Vec<Vec<Post>> {
    let (w, l, r, g) = (p.width * 0.5, p.length * 0.5, p.corner(), p.goal_width() * 0.5);
    let straight = |a: [f32; 2], b: [f32; 2], inwards: [f32; 2]| {
        let long = (b[0] - a[0]).abs().max((b[1] - a[1]).abs());
        let n = (long / PIECE).ceil().max(1.0) as usize;
        (0..=n).map(|i| i as f32 / n as f32).map(|s| (std::array::from_fn(|k| a[k] + (b[k] - a[k]) * s), inwards)).collect::<Vec<([f32; 2], [f32; 2])>>()
    };
    let round = |middle: [f32; 2], from: usize| {
        (0..=TURNS).map(move |i| {
            // Exact at both ends, so that no gap is left to the straight walls.
            let (s, c) = if i == TURNS { (1.0, 0.0) } else { (std::f32::consts::FRAC_PI_2 * i as f32 / TURNS as f32).sin_cos() };
            let out = [[s, -c], [c, s], [-s, c], [-c, -s]][from];
            (std::array::from_fn(|k| middle[k] + r * out[k]), [-out[0], -out[1]])
        })
    };
    // Around once, from the goal of team 0 over the side at +X to the other goal and back.
    let mut halves = Vec::new();
    let (x, z) = (w - r, l - r);
    let mut one = straight([g, -l], [x, -l], [0.0, 1.0]);
    one.extend(round([x, -z], 0));
    one.extend(straight([w, -z], [w, z], [-1.0, 0.0]));
    one.extend(round([x, z], 1));
    one.extend(straight([x, l], [g, l], [0.0, -1.0]));
    halves.push(one);
    let mut two = straight([-g, l], [-x, l], [0.0, -1.0]);
    two.extend(round([-x, z], 2));
    two.extend(straight([-w, z], [-w, -z], [1.0, 0.0]));
    two.extend(round([-x, -z], 3));
    two.extend(straight([-x, -l], [-g, -l], [0.0, 1.0]));
    halves.push(two);
    halves
        .into_iter()
        .map(|half| {
            let mut way = 0.0;
            let mut out: Vec<Post> = Vec::new();
            for (at, inwards) in half {
                if let Some(last) = out.last() {
                    let step = (at[0] - last.at[0]).hypot(at[1] - last.at[1]);
                    if step < 1e-4 {
                        continue;
                    }
                    way += step;
                }
                out.push(Post { at, inwards, way });
            }
            out
        })
        .collect()
}

/// The painted line where the foot of the wall begins, a hand above the ground.
pub fn rim(p: &Pitch, wide: f32) -> Shell {
    let mut s = Shell::default();
    let place = |q: &Post, inwards: f32| [q.at[0] + q.inwards[0] * inwards, 0.05, q.at[1] + q.inwards[1] * inwards];
    for half in line(p) {
        for q in half.windows(2) {
            let (a, b) = (&q[0], &q[1]);
            let all = [place(a, p.bowl), place(b, p.bowl), place(b, p.bowl + wide), place(a, p.bowl + wide)];
            s.plate(all, [0.0, 1.0, 0.0], all.map(|q| [q[0], q[2]]), Part::Foot);
        }
    }
    s
}

/// A stripe on the wall over its foot, a hand before the glass.
pub fn stripe(p: &Pitch, high: f32) -> Shell {
    let mut s = Shell::default();
    let place = |q: &Post, y: f32| [q.at[0] + q.inwards[0] * 0.05, y, q.at[1] + q.inwards[1] * 0.05];
    let n = |q: &Post| [q.inwards[0], 0.0, q.inwards[1]];
    for half in line(p) {
        for q in half.windows(2) {
            let (a, b) = (&q[0], &q[1]);
            let y = [p.bowl, p.bowl + high];
            s.quad([place(a, y[0]), place(b, y[0]), place(b, y[1]), place(a, y[1])], [n(a), n(b), n(b), n(a)], [[a.way, 0.0], [b.way, 0.0], [b.way, high], [a.way, high]], Part::Wall);
        }
    }
    s
}

/// Every face of the arena but its ground; without [`super::Pitch::bowl`] there is none.
pub fn shell(p: &Pitch) -> Shell {
    let mut s = Shell::default();
    let r = p.bowl;
    if r <= 0.0 {
        return s;
    }
    let (g, high, roof, deep) = (p.goal_width() * 0.5, p.goal_height(), p.ceiling() - p.brow(), p.goal_depth());
    let place = |q: &Post, inwards: f32, y: f32| [q.at[0] + q.inwards[0] * inwards, y, q.at[1] + q.inwards[1] * inwards];
    let round = |i: usize| if i == STEPS { (1.0, 0.0) } else { (std::f32::consts::FRAC_PI_2 * i as f32 / STEPS as f32).sin_cos() };
    // From the ground to the straight wall, and from there to the roof: how far inwards, how high, the normal there
    // (inwards, up) and the way so far.
    let foot: Vec<[f32; 5]> = (0..=STEPS).map(|i| (round(i), i)).map(|((sin, cos), i)| [r - r * sin, r - r * cos, sin, cos, r * angle(i)]).collect();
    let arc = std::f32::consts::FRAC_PI_2 * r;
    let b = p.brow();
    let brow: Vec<[f32; 5]> = (0..=STEPS).map(|i| (round(i), i)).map(|((sin, cos), i)| [b - b * cos, roof + b * sin, cos, -sin, arc + roof - r + b * angle(i)]).collect();
    let halves = line(p);
    for half in &halves {
        for q in half.windows(2) {
            let [a, b] = [&q[0], &q[1]];
            let normal = |q: &Post, f: &[f32; 5]| [q.inwards[0] * f[2], f[3], q.inwards[1] * f[2]];
            for (f, part) in foot.windows(2).map(|f| (f, Part::Foot)).chain(brow.windows(2).map(|f| (f, Part::Brow))) {
                s.quad(
                    [place(a, f[0][0], f[0][1]), place(b, f[0][0], f[0][1]), place(b, f[1][0], f[1][1]), place(a, f[1][0], f[1][1])],
                    [normal(a, &f[0]), normal(b, &f[0]), normal(b, &f[1]), normal(a, &f[1])],
                    [[a.way, f[0][4]], [b.way, f[0][4]], [b.way, f[1][4]], [a.way, f[1][4]]],
                    part,
                );
            }
            let n = |q: &Post| [q.inwards[0], 0.0, q.inwards[1]];
            // In two storeys: beside a goal its bar is a corner of the wall.
            for [lo, hi] in [[r, high], [high, roof]] {
                let up = [lo, hi].map(|y| arc + y - r);
                s.quad([place(a, 0.0, lo), place(b, 0.0, lo), place(b, 0.0, hi), place(a, 0.0, hi)], [n(a), n(b), n(b), n(a)], [[a.way, up[0]], [b.way, up[0]], [b.way, up[1]], [a.way, up[1]]], Part::Wall);
            }
        }
    }
    for (team, side) in [(0u8, -1.0f32), (1, 1.0)] {
        let (line, part) = (side * p.length * 0.5, Part::Goal(team));
        let back = line + side * deep;
        // The wall above the bar.
        s.plate([[-g, high, line], [g, high, line], [g, roof, line], [-g, roof, line]], [0.0, 0.0, -side], [[-g, arc + high - r], [g, arc + high - r], [g, arc + roof - r], [-g, arc + roof - r]], Part::Wall);
        for f in brow.windows(2) {
            let at = |x: f32, f: &[f32; 5]| [x, f[1], line - side * f[0]];
            let n = f.iter().map(|f| [0.0, f[3], -side * f[2]]).collect::<Vec<_>>();
            s.quad([at(-g, &f[0]), at(g, &f[0]), at(g, &f[1]), at(-g, &f[1])], [n[0], n[0], n[1], n[1]], [[-g, f[0][4]], [g, f[0][4]], [g, f[1][4]], [-g, f[1][4]]], Part::Brow);
        }
        s.plate([[-g, 0.0, back], [g, 0.0, back], [g, high, back], [-g, high, back]], [0.0, 0.0, -side], [[-g, 0.0], [g, 0.0], [g, high], [-g, high]], part);
        s.plate([[-g, high, line], [g, high, line], [g, high, back], [-g, high, back]], [0.0, -1.0, 0.0], [[-g, 0.0], [g, 0.0], [g, deep], [-g, deep]], part);
        for x in [-g, g] {
            let n = [-x / g, 0.0, 0.0];
            s.plate([[x, 0.0, line], [x, 0.0, back], [x, high, back], [x, high, line]], n, [[0.0, 0.0], [deep, 0.0], [deep, high], [0.0, high]], part);
            // Where the foot of the wall ends.
            for f in foot.windows(2) {
                let at = |f: &[f32; 5], y: f32| [x, y, line - side * f[0]];
                s.plate([at(&f[0], 0.0), at(&f[1], 0.0), at(&f[1], f[1][1]), at(&f[0], f[0][1])], n, [[f[0][0], 0.0], [f[1][0], 0.0], [f[1][0], f[1][1]], [f[0][0], f[0][1]]], part);
            }
        }
    }
    // The flat roof in strips across, from one end of the brow at the side to the other.
    let n = (p.width / 32.0).ceil() as usize;
    for q in halves[0].windows(2) {
        let [a, b] = [0, 1].map(|i| place(&q[i], p.brow(), p.ceiling()));
        let at = |c: V3, i: usize| [c[0] * (2.0 * i as f32 / n as f32 - 1.0), c[1], c[2]];
        for i in 0..n {
            let q = [at(a, i), at(a, i + 1), at(b, i + 1), at(b, i)];
            s.plate(q, [0.0, -1.0, 0.0], q.map(|q| [q[0], q[2]]), Part::Roof);
        }
    }
    s
}

/// Of point `i` of a quarter circle.
fn angle(i: usize) -> f32 {
    std::f32::consts::FRAC_PI_2 * i as f32 / STEPS as f32
}

impl Pitch {
    /// The nearest place of the wall, its foot or its brow, for a point within the pitch or just behind the wall: how far it
    /// is (negative behind it) and the way from there. Neither the ground nor the flat roof, and nothing of the goals.
    pub(super) fn side(&self, at: V3) -> (f32, V3) {
        let (w, l, r) = (self.width * 0.5, self.length * 0.5, self.corner());
        let sign = [at[0], at[2]].map(|v| if v < 0.0 { -1.0 } else { 1.0 });
        let q = [at[0].abs(), at[2].abs()];
        let over = [q[0] - (w - r), q[1] - (l - r)];
        let (d, inwards) = if over[0] > 0.0 && over[1] > 0.0 {
            let far = (over[0] * over[0] + over[1] * over[1]).sqrt();
            (r - far, [-over[0] / far, -over[1] / far])
        } else if w - q[0] < l - q[1] {
            (w - q[0], [-1.0, 0.0])
        } else {
            (l - q[1], [0.0, -1.0])
        };
        let (gap, n) = self.profile(d, at[1]);
        (gap, [sign[0] * inwards[0] * n[0], n[1], sign[1] * inwards[1] * n[0]])
    }

    /// The same in the cut through the wall: `d` metres before it and `y` above the ground; the way as inwards and up.
    fn profile(&self, d: f32, y: f32) -> (f32, [f32; 2]) {
        let round = |r: f32, v: [f32; 2]| {
            let far = (v[0] * v[0] + v[1] * v[1]).sqrt();
            (v[0] > 0.0 && v[1] > 0.0).then(|| (r - far, [v[0] / far, v[1] / far]))
        };
        let (r, b) = (self.bowl, self.brow());
        if let Some(foot) = round(r, [r - d, r - y]) {
            return foot;
        }
        match round(b, [b - d, y - (self.ceiling() - b)]) {
            Some((gap, n)) => (gap, [n[0], -n[1]]),
            None => (d, [1.0, 0.0]),
        }
    }

    /// In a goal or right in front of it, where the walls have no foot.
    fn at_goal(&self, at: V3) -> bool {
        self.in_opening(at) && self.length * 0.5 - at[2].abs() < self.bowl
    }

    /// The nearest face of a bowl a car can drive on, the ground and the roof among them: how far it is and the way from
    /// there. `None` at the goals.
    pub fn face(&self, at: V3) -> Option<(f32, V3)> {
        if self.bowl <= 0.0 || self.at_goal(at) {
            return None;
        }
        let all = [(at[1], [0.0, 1.0, 0.0]), (self.ceiling() - at[1], [0.0, -1.0, 0.0]), self.side(at)];
        all.into_iter().min_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// `at` in the pitch, or the nearest place that is `room` away from all of its faces: for a camera. At a goal it stays.
    pub fn inside(&self, at: V3, room: f32) -> V3 {
        if self.bowl <= 0.0 || self.at_goal(at) {
            return at;
        }
        let (gap, n) = self.side(at);
        let at = if gap < room { math::add(at, math::scale(n, room - gap)) } else { at };
        [at[0], at[1].clamp(room.min(0.5), self.ceiling() - room), at[2]]
    }

    /// Whether a point before the end wall or behind it is in the opening of the goal, seen along the pitch.
    pub(super) fn in_opening(&self, at: V3) -> bool {
        at[0].abs() < self.goal_width() * 0.5 && at[1] < self.goal_height()
    }

    /// The nearest place of the walls: how far it is and the way from there. In front of a goal that is the edge of the
    /// opening: a post with the end of the foot, or the bar.
    pub fn wall(&self, at: V3) -> (f32, V3) {
        let d = self.length * 0.5 - at[2].abs();
        if d > self.corner() || !self.in_opening(at) {
            return self.side(at);
        }
        let (x, up) = (if at[0] < 0.0 { 1.0 } else { -1.0 }, self.goal_height() - at[1]);
        let along = if at[2] < 0.0 { 1.0 } else { -1.0 };
        let post = self.goal_width() * 0.5 - at[0].abs();
        let (gap, n) = self.profile(d, at[1]);
        let gap = gap.max(0.0);
        let to_post = (post * post + gap * gap).sqrt();
        let to_bar = (up * up + d.max(0.0) * d.max(0.0)).sqrt();
        if to_post <= to_bar {
            let k = 1.0 / to_post.max(1e-3);
            (to_post, [x * post * k, n[1] * gap * k, along * n[0] * gap * k])
        } else {
            let k = 1.0 / to_bar.max(1e-3);
            (to_bar, [0.0, -up * k, along * d.max(0.0) * k])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stripe_goes_around_and_looks_inwards() {
        let p = Pitch { bowl: 8.0, width: 160.0, length: 240.0, spot: Default::default() };
        let s = stripe(&p, 0.7);
        for (t, _) in &s.triangles {
            let [a, b, c] = t.map(|i| s.points[i as usize]);
            let face = math::cross(math::sub(b, a), math::sub(c, a));
            assert!(math::dot(face, s.normals[t[0] as usize]) > 0.0 && face[0] * a[0] + face[2] * a[2] < 0.0);
            assert!([a, b, c].iter().all(|q| q[0].abs() < 80.0 && q[2].abs() < 120.0 && (8.0..=8.7).contains(&q[1])));
        }
        assert!([-1.0, 1.0].iter().all(|k| s.points.iter().any(|q| q[2] * k > 119.0) && s.points.iter().any(|q| q[0] * k > 79.0)));
    }
    use crate::objects::Spot;

    fn pitch() -> Pitch {
        Pitch { spot: Spot { ground: [0.0; 3], heading: 0.0 }, width: 176.0, length: 256.0, bowl: 8.0 }
    }

    /// Nearest point of a triangle.
    fn nearest(p: V3, [a, b, c]: [V3; 3]) -> V3 {
        let (ab, ac, ap) = (math::sub(b, a), math::sub(c, a), math::sub(p, a));
        let n = math::cross(ab, ac);
        let nn = math::dot(n, n);
        let v = math::dot(math::cross(ap, ac), n) / nn;
        let w = math::dot(math::cross(ab, ap), n) / nn;
        if v >= 0.0 && w >= 0.0 && v + w <= 1.0 {
            return math::add(a, math::add(math::scale(ab, v), math::scale(ac, w)));
        }
        let edge = |a: V3, b: V3| {
            let d = math::sub(b, a);
            math::add(a, math::scale(d, (math::dot(math::sub(p, a), d) / math::dot(d, d)).clamp(0.0, 1.0)))
        };
        [edge(a, b), edge(b, c), edge(c, a)].into_iter().min_by(|x, y| math::length(math::sub(*x, p)).total_cmp(&math::length(math::sub(*y, p)))).unwrap()
    }

    #[test]
    fn the_ball_meets_the_same_walls_as_the_cars() {
        let p = pitch();
        let s = shell(&p);
        let solid: Vec<[V3; 3]> = s.triangles.iter().filter(|(_, part)| *part != Part::Roof).map(|(t, _)| t.map(|i| s.points[i as usize])).collect();
        let (mut x, mut seen, mut worst) = (7u32, 0, 0.0f32);
        let mut random = |lo: f32, hi: f32| {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            lo + (hi - lo) * ((x >> 16) & 0x7fff) as f32 / 32767.0
        };
        while seen < 3000 {
            let at = [random(-88.0, 88.0), random(0.3, 35.7), random(-128.0, 128.0)];
            let (gap, n) = p.wall(at);
            // As near as the ball gets, and not within the wall.
            if !(0.2..4.0).contains(&gap) {
                continue;
            }
            seen += 1;
            let near = solid.iter().map(|t| nearest(at, *t)).min_by(|a, b| math::length(math::sub(*a, at)).total_cmp(&math::length(math::sub(*b, at)))).unwrap();
            let from = math::sub(at, near);
            let d = math::length(from);
            worst = worst.max((d - gap).abs());
            assert!((d - gap).abs() < 0.06, "at {at:?}: {gap} m by the formula, {d} m to the faces");
            assert!(math::dot(math::scale(from, 1.0 / d), n) > 0.99, "at {at:?}: {n:?} and {from:?}");
        }
        println!("{} triangles, {worst} m off at most", s.triangles.len());
    }

    #[test]
    fn every_face_looks_inside_and_no_gap_is_left() {
        let p = pitch();
        let s = shell(&p);
        let mut edges = std::collections::HashMap::new();
        let key = |v: V3| v.map(|c| (c * 200.0).round() as i32);
        for (t, _) in &s.triangles {
            let [a, b, c] = t.map(|i| s.points[i as usize]);
            let n = math::cross(math::sub(b, a), math::sub(c, a));
            let said = s.normals[t[0] as usize];
            assert!(math::dot(n, said) > 0.0, "{a:?} {b:?} {c:?}");
            for (a, b) in [(a, b), (b, c), (c, a)] {
                *edges.entry((key(a), key(b))).or_insert(0) += 1;
            }
        }
        // Every edge has its neighbour, but on the ground and where walls and roof meet.
        for ((a, b), _) in edges.iter().filter(|((a, b), _)| !edges.contains_key(&(*b, *a))) {
            let on = |y: f32| (a[1] - (y * 200.0) as i32).abs() <= 1 && (b[1] - (y * 200.0) as i32).abs() <= 1;
            // The bar and the posts are edges where one wall ends and the goal begins, cut into other lengths.
            let post = [a, b].iter().all(|v| (v[0].abs() - (p.goal_width() * 100.0) as i32).abs() <= 1);
            assert!(on(0.0) || on(p.ceiling()) || on(p.goal_height()) || post, "a gap at {a:?} {b:?}");
        }
        assert!(shell(&Pitch { bowl: 0.0, ..p }).triangles.is_empty());
    }
}
