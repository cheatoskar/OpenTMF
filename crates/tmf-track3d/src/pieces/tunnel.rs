//! Tunnels: a way with an outline ([`Way`]) that may bend and go through several blocks. Every block it meets keeps the way
//! beside its openings (`cut::Cut::ways`) and is only cut by it; the walls are a piece of their own ([`Bore`]), made from all
//! the blocks together. So they are closed where one block ends and the next begins, and where a block is hollow.
//!
//! The way is cut into bodies between two outlines ([`Tube`]), each the convex hull of both. Neighbours share an outline to
//! the bit, so there is no gap and no step from one to the next. As in `cut.rs` only `+ - * /` and `sqrt` decide.

use glam::{DVec2, DVec3, Quat, Vec3};
use tmf_modes::doorway::{Form, sin_cos};

use super::cut::{self, Edge, FAR, FLAT, Lost, Patch, Point, SIZES, Side, area, edges, fan, material, split, within};
use super::doors::OwnGate;
use super::{GameBlock, Pose};

pub const MAX_NODES: usize = 8;
/// Blocks one tunnel goes through.
pub const MAX_BLOCKS: usize = 40;
/// Longest way (m).
pub const MAX_LENGTH: f64 = 2000.0;
/// How far a bend reaches: 1 is as round as a circle.
pub const ROUNDS: std::ops::RangeInclusive<f32> = 0.2..=2.0;
pub const LEADS: std::ops::RangeInclusive<f32> = 0.0..=200.0;
const MAX_STEPS: usize = 48;
/// Cosine of the most one body turns against the next (3.5 degrees), and the most it rises or falls more steeply.
const TURN: f64 = 0.998_135;
const RISE: f64 = 0.02;
/// Bodies reach so far into the next one, so that no triangle between them is left standing (m).
const OVER: f64 = 2e-3;
/// The material is looked for so far on both sides of a wall.
const BESIDE: f64 = 5e-4;
/// What is seen of a block may begin so far before what is hit.
const BEFORE: f64 = 0.6;
/// Thickness of the walls in the open, between two blocks.
const SKIN: f32 = 0.3;
/// Places across a wall where its ends may bend.
const MAX_BENDS: usize = 400;
/// Work for all tunnels of a track, in triangles looked at for one wall: nobody waits minutes for a track.
pub const MAX_WORK: usize = 100_000_000;
/// So many are passed over in the time one is looked at.
const GLANCES: usize = 8;

/// A place the way goes through: the middle of its foot, and where it leads there.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Node {
    pub at: Vec3,
    /// Degrees as with [`cut::Opening`]; `roll` lifts its left side.
    pub turn: f32,
    pub tilt: f32,
    pub roll: f32,
}

impl Node {
    pub fn along(&self) -> Vec3 {
        let ((s, c), (sp, cp)) = (sin_cos(self.turn), sin_cos(self.tilt));
        DVec3::new(s * cp, -sp, c * cp).as_vec3()
    }

    /// Turned so that it leads this way.
    pub fn towards(mut self, d: Vec3) -> Node {
        let level = d.x.hypot(d.z);
        let round = |v: f32| (v * 100.0).round() / 100.0 + 0.0;
        self.tilt = round((-d.y).atan2(level).to_degrees());
        if level > 1e-3 * d.length() {
            self.turn = round(d.x.atan2(d.z).to_degrees());
        }
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Way {
    pub form: Form,
    pub width: f32,
    pub height: f32,
    pub round: f32,
    /// Straight on before the first place and behind the last one (m): out of the walls it begins and ends in.
    pub lead: [f32; 2],
    pub nodes: Vec<Node>,
}

impl Default for Way {
    fn default() -> Way {
        Way { form: Form::Square, width: 12.0, height: 8.0, round: 1.0, lead: [1.0; 2], nodes: Vec::new() }
    }
}

impl std::fmt::Display for Way {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {} {} {} {} {}", self.form.word(), self.width, self.height, self.round, self.lead[0], self.lead[1])?;
        self.nodes.iter().try_for_each(|n| write!(f, " {} {} {} {} {} {}", n.at.x, n.at.y, n.at.z, n.turn, n.tilt, n.roll))
    }
}

fn numbers<const N: usize>(words: &mut std::str::Split<'_, char>) -> Option<[f32; N]> {
    let mut out = [0.0; N];
    for v in &mut out {
        *v = words.next()?.parse().ok()?;
    }
    Some(out)
}

impl Way {
    /// Only what [`Way`] writes, letter by letter, and only what can be cut.
    pub fn parse(line: &str) -> Option<Way> {
        let mut words = line.split(' ');
        let form = Form::of(words.next()?)?;
        let [width, height, round, a, b] = numbers(&mut words)?;
        let mut w = Way { form, width, height, round, lead: [a, b], nodes: Vec::new() };
        while words.clone().next().is_some() {
            if w.nodes.len() == MAX_NODES {
                return None;
            }
            let [x, y, z, turn, tilt, roll] = numbers(&mut words)?;
            w.nodes.push(Node { at: Vec3::new(x, y, z), turn, tilt, roll });
        }
        (w.fits() && w.to_string() == line && Tube::of(&w).is_some()).then_some(w)
    }

    fn fits(&self) -> bool {
        (2..=MAX_NODES).contains(&self.nodes.len())
            && [self.width, self.height].iter().all(|s| SIZES.contains(s))
            && ROUNDS.contains(&self.round)
            && self.lead.iter().all(|l| LEADS.contains(l))
            && self.nodes.iter().all(|n| n.at.to_array().iter().all(|v| v.abs() <= FAR) && n.turn.abs() <= 360.0 && n.tilt.abs() <= 90.0 && n.roll.abs() <= 180.0)
    }

    /// Within the limits; `None`: with numbers that are none, or too few places.
    pub fn cleaned(mut self) -> Option<Way> {
        let numbers = self.nodes.iter().flat_map(|n| [n.at.x, n.at.y, n.at.z, n.turn, n.tilt, n.roll]).chain([self.width, self.height, self.round, self.lead[0], self.lead[1]]);
        if !numbers.into_iter().all(f32::is_finite) {
            return None;
        }
        let to = |v: f32, r: std::ops::RangeInclusive<f32>| v.clamp(*r.start(), *r.end());
        (self.width, self.height, self.round) = (to(self.width, SIZES), to(self.height, SIZES), to(self.round, ROUNDS));
        self.lead = self.lead.map(|l| to(l, LEADS));
        for n in &mut self.nodes {
            n.at = n.at.clamp(Vec3::splat(-FAR), Vec3::splat(FAR));
            (n.turn, n.tilt, n.roll) = (to(n.turn, -360.0..=360.0), to(n.tilt, -90.0..=90.0), to(n.roll, -180.0..=180.0));
        }
        self.fits().then_some(self)
    }

    /// Its outline seen along it, counter-clockwise, the foot at 0.
    fn outline(&self) -> Vec<DVec2> {
        self.form.outline(self.width, self.height).into_iter().map(DVec2::from_array).collect()
    }

    /// The same way, so much wider on every side.
    fn wider(&self, by: f32) -> Way {
        let mut w = Way { width: self.width + 2.0 * by, height: self.height + 2.0 * by, ..self.clone() };
        let ups: Vec<Vec3> = self.nodes.iter().map(|n| frame(n)[1].as_vec3()).collect();
        w.nodes.iter_mut().zip(ups).for_each(|(n, up)| n.at -= up * by);
        w
    }

    /// The straight opening as a way.
    pub fn of_opening(o: &cut::Opening) -> Way {
        let along = o.axes()[2];
        let node = |e: f32| Node { at: o.at + along * (e * o.length), turn: o.turn, tilt: o.tilt, roll: 0.0 };
        Way { form: o.form, width: o.width, height: o.height, lead: [0.0; 2], nodes: vec![node(-0.5), node(0.5)], round: 1.0 }
    }
}

/// Across, up and along a place.
fn frame(n: &Node) -> [DVec3; 3] {
    let ((s, c), (sp, cp), (sr, cr)) = (sin_cos(n.turn), sin_cos(n.tilt), sin_cos(n.roll));
    let along = DVec3::new(s * cp, -sp, c * cp);
    let across = DVec3::new(c, 0.0, -s);
    let up = along.cross(across);
    [across * cr + up * sr, up * cr - across * sr, along]
}

/// Where a block stands in the space of a tunnel. Written once and read by both, so the hole and its walls meet.
pub(super) struct Place {
    m: [DVec3; 3],
    at: DVec3,
    scale: f64,
}

impl Place {
    pub(super) fn of(p: &Pose) -> Place {
        let [x, y, z, w] = p.rotation.to_array().map(f64::from);
        let l = 2.0 / (x * x + y * y + z * z + w * w);
        let m = [
            DVec3::new(1.0 - l * (y * y + z * z), l * (x * y + w * z), l * (x * z - w * y)),
            DVec3::new(l * (x * y - w * z), 1.0 - l * (x * x + z * z), l * (y * z + w * x)),
            DVec3::new(l * (x * z + w * y), l * (y * z - w * x), 1.0 - l * (x * x + y * y)),
        ];
        Place { m, at: p.position.as_dvec3(), scale: f64::from(p.scale) }
    }

    pub(super) fn point(&self, p: [f32; 3]) -> DVec3 {
        let p = Vec3::from_array(p).as_dvec3() * self.scale;
        self.at + self.m[0] * p.x + self.m[1] * p.y + self.m[2] * p.z
    }

    fn back(&self, p: DVec3) -> DVec3 {
        self.back_turned(p - self.at)
    }

    fn back_turned(&self, d: DVec3) -> DVec3 {
        DVec3::new(self.m[0].dot(d), self.m[1].dot(d), self.m[2].dot(d)) / self.scale
    }
}

/// `inner` seen from `outer`, both in the world.
pub fn seen_from(outer: &Pose, inner: &Pose) -> Pose {
    let back = outer.rotation.inverse();
    let round = |v: f32| (v * 1e5).round() / 1e5 + 0.0;
    let position = back * (inner.position - outer.position) / outer.scale;
    Pose { position: Vec3::from_array(position.to_array().map(round)), rotation: Quat::from_array((back * inner.rotation).normalize().to_array().map(round)).normalize(), scale: round(inner.scale / outer.scale) }
}

pub(super) fn pose_text(p: &Pose) -> String {
    let (v, q) = (p.position, p.rotation);
    format!("{} {} {} {} {} {} {} {}", v.x, v.y, v.z, q.x, q.y, q.z, q.w, p.scale)
}

pub(super) fn parse_pose(words: &mut std::str::Split<'_, char>) -> Option<Pose> {
    let [x, y, z, a, b, c, d, scale] = numbers(words)?;
    let p = Pose { position: Vec3::new(x, y, z), rotation: Quat::from_xyzw(a, b, c, d), scale };
    // Not `max_element`: that passes over a NaN.
    let near = p.position.to_array().iter().all(|v| v.abs() <= 4.0 * FAR) && (1e-4..=1e4).contains(&scale);
    (near && (p.rotation.length() - 1.0).abs() < 1e-3).then_some(p)
}

/// The outline at one place of the way.
#[derive(Clone, Debug)]
pub struct Ring {
    pub at: DVec3,
    /// Across, up and along.
    pub axes: [DVec3; 3],
    /// From the beginning (m).
    pub way: f64,
    line: Vec<DVec3>,
}

struct Plane {
    out: DVec3,
    far: f64,
}

impl Plane {
    fn through(p: DVec3, out: DVec3) -> Plane {
        Plane { out, far: out.dot(p) }
    }

    fn over(&self, p: DVec3) -> f64 {
        self.out.dot(p) - self.far
    }
}

/// One wall of a body.
#[derive(Clone)]
struct Wall {
    /// Two at the first outline and one or two at the second, or the other way round; counter-clockwise from outside.
    corners: Vec<DVec3>,
    /// Metres around the outline and along the way.
    flat: Vec<DVec2>,
    /// Away from the tunnel.
    out: DVec3,
}

struct Body {
    lo: DVec3,
    hi: DVec3,
    /// Both ends first.
    planes: Vec<Plane>,
    walls: Vec<Wall>,
}

pub struct Tube {
    pub rings: Vec<Ring>,
    bodies: Vec<Body>,
}

fn unit(v: DVec3) -> Option<DVec3> {
    let l = v.length();
    (l > 1e-9).then(|| v / l)
}

/// Places and directions of the bend from one node to the next.
struct Bend([DVec3; 4]);

impl Bend {
    fn between(a: &Node, b: &Node, round: f32) -> Option<Bend> {
        let (p, q) = (a.at.as_dvec3(), b.at.as_dvec3());
        let (d, e) = (frame(a)[2], frame(b)[2]);
        let long = (q - p).length();
        let to = unit(q - p)?;
        // The handles of a circle, if both ends lean against the line between them by the same angle.
        let handle = |along: DVec3| (2.0 / 3.0) * long / (1.0 + along.dot(to)).max(0.35) * f64::from(round);
        Some(Bend([p, p + d * handle(d), q - e * handle(e), q]))
    }

    fn at(&self, t: f64) -> DVec3 {
        let ([a, b, c, d], s) = (self.0, 1.0 - t);
        a * (s * s * s) + b * (3.0 * s * s * t) + c * (3.0 * s * t * t) + d * (t * t * t)
    }

    fn along(&self, t: f64) -> Option<DVec3> {
        let ([a, b, c, d], s) = (self.0, 1.0 - t);
        unit((b - a) * (s * s) + (c - b) * (2.0 * s * t) + (d - c) * (t * t))
    }

    /// In how many parts it is cut; `roll`: degrees from end to end.
    fn steps(&self, roll: f64) -> Option<usize> {
        let least = ((roll.abs() / 2.0) as usize + 1).min(MAX_STEPS);
        'more: for n in least..MAX_STEPS {
            let parts = 4 * n;
            let mut last = self.along(0.0)?;
            let mut before = last;
            for i in 1..=parts {
                let d = self.along(i as f64 / parts as f64)?;
                if d.dot(last) < TURN || (d.y - last.y).abs() > RISE || d.dot(before) < 0.0 {
                    continue 'more;
                }
                before = d;
                if i % 4 == 0 {
                    last = d;
                }
            }
            return Some(n);
        }
        Some(MAX_STEPS)
    }
}

impl Tube {
    /// `None`: it crosses itself in a bend, or stands still.
    pub fn of(w: &Way) -> Option<Tube> {
        if !w.fits() {
            return None;
        }
        // Middle of the foot, along, roll.
        let mut line: Vec<(DVec3, DVec3, f64)> = Vec::new();
        for (i, two) in w.nodes.windows(2).enumerate() {
            let b = Bend::between(&two[0], &two[1], w.round)?;
            let (from, to) = (f64::from(two[0].roll), f64::from(two[1].roll));
            let n = b.steps(to - from)?;
            for k in usize::from(i > 0)..=n {
                let t = k as f64 / n as f64;
                let along = if k == 0 { frame(&two[0])[2] } else if k == n { frame(&two[1])[2] } else { b.along(t)? };
                line.push((b.at(t), along, from + (to - from) * (t * t * (3.0 - 2.0 * t))));
            }
        }
        let (first, last) = (line[0], line[line.len() - 1]);
        if w.lead[0] > 0.0 {
            line.insert(0, (first.0 - first.1 * f64::from(w.lead[0]), first.1, first.2));
        }
        if w.lead[1] > 0.0 {
            line.push((last.0 + last.1 * f64::from(w.lead[1]), last.1, last.2));
        }
        let outline = w.outline();
        let mut across = frame(&Node { roll: 0.0, ..w.nodes[0] })[0];
        let mut rings: Vec<Ring> = Vec::with_capacity(line.len());
        for (at, along, roll) in line {
            // Level across; where it goes straight up or down, as it was before.
            let kept = unit(across - along * along.dot(across))?;
            let flat = DVec3::new(along.z, 0.0, -along.x);
            let share = ((flat.length() - 0.2) / 0.3).clamp(0.0, 1.0);
            across = match unit(flat) {
                Some(level) if share > 0.0 => unit(kept * (1.0 - share) + if level.dot(kept) < 0.0 { -level } else { level } * share)?,
                _ => kept,
            };
            let up = along.cross(across);
            let (s, c) = sin_cos(roll as f32);
            let axes = [across * c + up * s, up * c - across * s, along];
            let way = rings.last().map_or(0.0, |r| r.way + (at - r.at).length());
            // Straight on: one body instead of two.
            if let [.., a, b] = &rings[..] {
                let same = |r: &Ring| (0..3).all(|k| (r.axes[k] - axes[k]).length() < 1e-7);
                let on = unit(at - a.at).is_some_and(|d| (d - along).length() < 1e-7);
                if same(a) && same(b) && on {
                    rings.pop();
                }
            }
            rings.push(Ring { at, axes, way, line: outline.iter().map(|p| at + axes[0] * p.x + axes[1] * p.y).collect() });
        }
        if rings.len() < 2 || rings[rings.len() - 1].way > MAX_LENGTH {
            return None;
        }
        let mut around = vec![0.0];
        for (i, p) in outline.iter().enumerate() {
            around.push(around[i] + (outline[(i + 1) % outline.len()] - *p).length());
        }
        let bodies = rings.windows(2).enumerate().map(|(i, r)| Body::between(&r[0], &r[1], &around, [i > 0, i + 2 < rings.len()])).collect::<Option<_>>()?;
        Some(Tube { rings, bodies })
    }

    /// What it takes to pass so many triangles through it, as [`MAX_WORK`] counts.
    pub(super) fn work(&self, triangles: usize) -> usize {
        triangles.saturating_mul(self.bodies.len()) / GLANCES
    }

    pub fn length(&self) -> f64 {
        self.rings[self.rings.len() - 1].way
    }

    /// The least of a body's way that is left at the inner side of a bend: 1 for a straight one, 0 where it has no room.
    pub fn room(&self) -> f64 {
        let of = |r: &[Ring]| {
            let long = (r[1].at - r[0].at).length();
            let ahead = r[1].line.iter().map(|p| (*p - r[0].at).dot(r[0].axes[2]));
            let behind = r[0].line.iter().map(|p| (r[1].at - *p).dot(r[1].axes[2]));
            ahead.chain(behind).fold(f64::MAX, f64::min) / long
        };
        self.rings.windows(2).map(of).fold(1.0, f64::min)
    }

    /// Place and axes so far from the beginning.
    pub fn at(&self, way: f64) -> (DVec3, [DVec3; 3]) {
        let i = self.rings.partition_point(|r| r.way < way).clamp(1, self.rings.len() - 1);
        let (a, b) = (&self.rings[i - 1], &self.rings[i]);
        let t = ((way - a.way) / (b.way - a.way).max(1e-9)).clamp(0.0, 1.0);
        let mix = |k: usize| a.axes[k] + (b.axes[k] - a.axes[k]) * t;
        let along = unit(mix(2)).unwrap_or(a.axes[2]);
        let across = unit(mix(0) - along * along.dot(mix(0))).unwrap_or(a.axes[0]);
        (a.at + (b.at - a.at) * t, [across, along.cross(across), along])
    }

    /// Lines around it and along it, for showing where it goes.
    pub fn lines(&self) -> Vec<(Vec3, Vec3)> {
        let n = self.rings[0].line.len();
        let last = self.rings.len() - 1;
        let along = (0..n).step_by((n / 4).max(1)).flat_map(|k| self.rings.windows(2).map(move |r| (r[0].line[k], r[1].line[k])));
        let mut shown = 0.0;
        let some = self.rings.iter().enumerate().filter(move |(i, r)| {
            let is = *i == 0 || *i == last || r.way >= shown;
            if is {
                shown = r.way + 8.0;
            }
            is
        });
        let around = some.flat_map(|(_, r)| (0..n).map(|k| (r.line[k], r.line[(k + 1) % n])));
        along.chain(around).map(|(a, b)| (a.as_vec3(), b.as_vec3())).collect()
    }

    /// What is left of a triangle outside of the tunnel, as convex shapes; `None`: all of it.
    pub(super) fn outside(&self, corners: [DVec3; 3]) -> Option<Vec<Vec<Point>>> {
        let whole: Vec<Point> = (0..3).map(|i| (corners[i], std::array::from_fn(|k| if i == k { 1.0 } else { 0.0 }))).collect();
        let (lo, hi) = bounds(&whole);
        let mut all = vec![whole];
        let mut any = false;
        for b in self.bodies.iter().filter(|b| b.near(lo, hi)) {
            let mut next = Vec::with_capacity(all.len());
            for shape in all {
                let (lo, hi) = bounds(&shape);
                match Some(()).filter(|()| b.near(lo, hi)).and_then(|()| b.beyond(&shape)) {
                    None => next.push(shape),
                    Some(parts) => {
                        any = true;
                        next.extend(parts);
                    }
                }
            }
            all = next;
        }
        any.then_some(all)
    }

    /// Whether the way itself, without its ends in the open, comes into a box.
    pub fn meets(&self, lead: [f32; 2], place: &Pose, lo: Vec3, hi: Vec3) -> bool {
        let p = Place::of(place);
        let corners: [DVec3; 8] = std::array::from_fn(|k| p.point(std::array::from_fn(|i| if k >> i & 1 == 0 { lo[i] } else { hi[i] })));
        let sides: Vec<Plane> = (0..3)
            .flat_map(|k| {
                let out = p.m[k];
                [Plane::through(corners[7], out), Plane::through(corners[0], -out)]
            })
            .collect();
        let inner = [f64::from(lead[0]), self.length() - f64::from(lead[1])];
        self.rings.windows(2).zip(&self.bodies).any(|(r, b)| {
            if r[1].way <= inner[0] + 1e-6 || r[0].way >= inner[1] - 1e-6 {
                return false;
            }
            let points = || r[0].line.iter().chain(&r[1].line);
            // More than a touch: a road the tunnel leads onto stays as it is.
            sides.iter().all(|s| points().any(|q| s.over(*q) < -0.02)) && b.planes.iter().all(|s| corners.iter().any(|q| s.over(*q) < -0.02))
        })
    }
}

fn bounds(shape: &[Point]) -> (DVec3, DVec3) {
    shape.iter().fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(lo, hi), p| (lo.min(p.0), hi.max(p.0)))
}

impl Body {
    /// `inner`: whether another body follows at this end.
    fn between(a: &Ring, b: &Ring, around: &[f64], inner: [bool; 2]) -> Option<Body> {
        let n = a.line.len();
        let clear = a.line.iter().all(|p| (b.at - *p).dot(b.axes[2]) > 1e-3) && b.line.iter().all(|p| (*p - a.at).dot(a.axes[2]) > 1e-3);
        if !clear {
            return None;
        }
        let (p, q) = (|i: usize| a.line[i % n], |j: usize| b.line[j % n]);
        // Metres around the outline, also past its beginning.
        let round = |k: isize| around[k.rem_euclid(n as isize) as usize] + around[n] * k.div_euclid(n as isize) as f64;
        let over = |x: DVec3, y: DVec3, z: DVec3, of: DVec3| unit((y - x).cross(z - x)).map(|out| (of - x).dot(out));
        // The point of the second outline that makes a wall of the hull with the first edge.
        let start = [0, 1, n - 1].into_iter().chain(2..n - 1).find(|j| (0..n).all(|k| over(p(0), p(1), q(*j), q(k)).is_some_and(|d| d <= 1e-5)))?;
        let shift = if start == n - 1 { -1 } else { start as isize };
        let (mut i, mut j) = (0, 0);
        let mut walls = Vec::with_capacity(2 * n);
        while i < n || j < n {
            let (a0, a1, b0, b1) = (p(i), p(i + 1), q(j + start), q(j + start + 1));
            let first = [DVec2::new(round(i as isize), a.way), DVec2::new(round(i as isize + 1), a.way)];
            let second = [DVec2::new(round(j as isize + shift), b.way), DVec2::new(round(j as isize + shift + 1), b.way)];
            let d = if i == n { 1.0 } else if j == n { -1.0 } else { over(a0, a1, b0, b1)? };
            let (corners, flat) = if d.abs() <= 1e-6 {
                (i, j) = (i + 1, j + 1);
                (vec![a0, a1, b1, b0], vec![first[0], first[1], second[1], second[0]])
            } else if d < 0.0 {
                i += 1;
                (vec![a0, a1, b0], vec![first[0], first[1], second[0]])
            } else {
                j += 1;
                (vec![b1, b0, a0], vec![second[1], second[0], first[0]])
            };
            let out = unit((corners[1] - corners[0]).cross(corners[2] - corners[0]))?;
            walls.push(Wall { corners, flat, out });
        }
        let mut planes = vec![Plane::through(a.at - a.axes[2] * if inner[0] { OVER } else { 0.0 }, -a.axes[2]), Plane::through(b.at + b.axes[2] * if inner[1] { OVER } else { 0.0 }, b.axes[2])];
        planes.extend(walls.iter().map(|w| Plane::through(w.corners[0], w.out)));
        let points = || a.line.iter().chain(&b.line);
        if !points().all(|x| planes[2..].iter().all(|s| s.over(*x) <= 1e-4)) {
            return None;
        }
        let (lo, hi) = points().fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(lo, hi), x| (lo.min(*x), hi.max(*x)));
        Some(Body { lo: lo - DVec3::splat(2.0 * OVER), hi: hi + DVec3::splat(2.0 * OVER), planes, walls })
    }

    fn near(&self, lo: DVec3, hi: DVec3) -> bool {
        self.lo.cmple(hi).all() && self.hi.cmpge(lo).all()
    }

    fn beyond(&self, shape: &[Point]) -> Option<Vec<Vec<Point>>> {
        if self.planes.iter().any(|s| shape.iter().all(|p| s.over(p.0) >= -FLAT)) {
            return None;
        }
        let mut rest = shape.to_vec();
        let mut out = Vec::new();
        for s in &self.planes {
            let far: Vec<f64> = rest.iter().map(|p| s.over(p.0)).collect();
            if far.iter().all(|d| *d >= -FLAT) {
                return None;
            }
            if far.iter().any(|d| *d > FLAT) {
                let [inside, beyond] = split(&rest, &far);
                if beyond.len() > 2 {
                    out.push(beyond);
                }
                if inside.len() < 3 {
                    return None;
                }
                rest = inside;
            }
        }
        Some(out)
    }
}

impl Wall {
    /// With u around the outline and v along the way.
    fn side(&self) -> Side {
        let u = unit(self.corners[1] - self.corners[0]).unwrap_or(DVec3::X);
        // The second outline's edge runs the other way in its triangle.
        let u = if self.flat[1].x < self.flat[0].x { -u } else { u };
        let (from, v) = (self.corners[0], self.out.cross(u));
        let outline = self.corners.iter().map(|p| DVec2::new((*p - from).dot(u), (*p - from).dot(v))).collect();
        Side { out: self.out, from, u, v, outline, around: 0.0 }
    }

    /// Metres around and along for a point on it; the same on both sides of an edge.
    fn flat(&self, p: DVec3) -> DVec2 {
        let c = &self.corners;
        if let [a, b, d] = c[..] {
            let whole = (b - a).cross(d - a).dot(self.out);
            let (s, t) = ((p - a).cross(d - a).dot(self.out) / whole, (b - a).cross(p - a).dot(self.out) / whole);
            return self.flat[0] + (self.flat[1] - self.flat[0]) * s + (self.flat[2] - self.flat[0]) * t;
        }
        let from = |x: DVec3, y: DVec3| (y - x).cross(p - x).dot(self.out).abs() / (y - x).length().max(1e-9);
        let share = |a: f64, b: f64| if a + b > 1e-9 { a / (a + b) } else { 0.0 };
        let (g, f) = (share(from(c[0], c[3]), from(c[1], c[2])), share(from(c[0], c[1]), from(c[3], c[2])));
        let (near, far) = (self.flat[0] + (self.flat[1] - self.flat[0]) * g, self.flat[3] + (self.flat[2] - self.flat[3]) * g);
        near + (far - near) * f
    }
}

/// The walls of a tunnel through these blocks, a piece of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Bore {
    pub way: Way,
    /// At its beginning and its end; `at` counts from there (m).
    pub gates: [Option<OwnGate>; 2],
    /// Where they stand, seen from the tunnel.
    pub blocks: Vec<(GameBlock, Pose)>,
    /// What crosses it, and where this tunnel stands seen from there.
    pub ways: Vec<(Way, Pose)>,
}

/// Ways across one tunnel.
pub const MAX_CROSSINGS: usize = 8;

impl Bore {
    const START: &str = "tunnel\n";

    pub(super) fn text(&self) -> String {
        let mut t = format!("{}{}", Self::START, self.way);
        for (g, end) in self.gates.iter().zip(["first", "last"]) {
            if let Some(g) = g {
                t += &format!("\n{end} {g}");
            }
        }
        for (b, p) in &self.blocks {
            t += &format!("\nblock {} {} {} {} {}", b.environment, b.name, b.variant, u8::from(b.ground), pose_text(p));
        }
        self.ways.iter().fold(t, |t, w| format!("{t}\n{}", way_text(w)))
    }

    /// Only what [`Bore::text`] writes, letter by letter.
    pub(super) fn parse(text: &[u8]) -> Option<Bore> {
        let whole = std::str::from_utf8(text).ok()?;
        let mut lines = whole.strip_prefix(Self::START)?.split('\n');
        let mut b = Bore { way: Way::parse(lines.next()?)?, gates: [None; 2], blocks: Vec::new(), ways: Vec::new() };
        for line in lines {
            let (word, rest) = line.split_once(' ')?;
            match word {
                "first" | "last" => {
                    let mut words = rest.split(' ');
                    let g = OwnGate::parse(words.next()?, &mut words)?;
                    b.gates[usize::from(word == "last")] = Some(g).filter(|g| g.fits() && words.next().is_none());
                }
                "block" if b.blocks.len() < MAX_BLOCKS => {
                    let mut words = rest.split(' ');
                    let [environment, name, variant, ground] = std::array::from_fn(|_| words.next().unwrap_or(""));
                    let block = GameBlock::parse(format!("{}\n{environment}\n{name}\n{variant}\n{ground}", GameBlock::START).as_bytes())?;
                    b.blocks.push((block, parse_pose(&mut words).filter(|_| words.next().is_none())?));
                }
                "way" if b.ways.len() < MAX_CROSSINGS => b.ways.push(parse_way(line)?),
                _ => return None,
            }
        }
        (!b.blocks.is_empty() && b.text() == whole).then_some(b)
    }
}

/// A way in a block, and the block seen from it.
pub(super) fn way_text((w, p): &(Way, Pose)) -> String {
    format!("way {} {w}", pose_text(p))
}

pub(super) fn is_way(line: &str) -> bool {
    line.starts_with("way ")
}

pub(super) fn parse_way(line: &str) -> Option<(Way, Pose)> {
    let mut words = line.strip_prefix("way ")?.split(' ');
    let pose = parse_pose(&mut words)?;
    let way = Way::parse(&words.collect::<Vec<_>>().join(" "))?;
    Some((way, pose)).filter(|w| way_text(w) == line)
}

/// A block a tunnel goes through, in the space of the tunnel.
pub(super) struct Stone {
    place: Place,
    lo: DVec3,
    hi: DVec3,
    /// What is hit and what is seen of it.
    shapes: [Vec<[DVec3; 3]>; 2],
}

impl Stone {
    pub(super) fn new(pose: &Pose, hit: impl Iterator<Item = [[f32; 3]; 3]>, seen: impl Iterator<Item = [[f32; 3]; 3]>) -> Stone {
        let place = Place::of(pose);
        let (mut lo, mut hi) = (DVec3::INFINITY, DVec3::NEG_INFINITY);
        let mut taken = |all: &mut dyn Iterator<Item = [[f32; 3]; 3]>, counts: bool| -> Vec<[DVec3; 3]> {
            let mut out = Vec::new();
            for t in all {
                let at = t.map(|p| place.point(p));
                if area(at[0], at[1], at[2]) > 1e-9 {
                    if counts {
                        t.iter().map(|p| Vec3::from_array(*p).as_dvec3()).for_each(|p| (lo, hi) = (lo.min(p), hi.max(p)));
                    }
                    out.push(at);
                }
            }
            out
        };
        let hit = taken(&mut { hit }, true);
        let nothing = hit.is_empty();
        let seen = taken(&mut { seen }, nothing);
        Stone { place, lo, hi, shapes: [hit, seen] }
    }

    /// From where to where a line is in the box around it.
    fn reach(&self, from: DVec3, way: DVec3) -> Option<[f64; 2]> {
        let (p, d) = (self.place.back(from), self.place.back_turned(way));
        let (mut near, mut far) = (f64::MIN, f64::MAX);
        for k in 0..3 {
            let (lo, hi) = (self.lo[k] - 1e-3, self.hi[k] + 1e-3);
            if d[k].abs() < 1e-9 {
                if p[k] < lo || p[k] > hi {
                    return None;
                }
                continue;
            }
            let (a, b) = ((lo - p[k]) / d[k], (hi - p[k]) / d[k]);
            (near, far) = (near.max(a.min(b)), far.min(a.max(b)));
        }
        (near < far).then_some([near, far])
    }

    fn holds(&self, p: DVec3) -> bool {
        let q = self.place.back(p);
        (0..3).all(|k| q[k] > self.lo[k] - 0.1 && q[k] < self.hi[k] + 0.1)
    }
}

/// Where a wall begins and ends between two upright lines.
#[derive(Clone, Copy)]
struct Strip {
    u: [f64; 2],
    ends: Option<[[f64; 2]; 2]>,
}

/// The parts of a wall between the first material along it and the last.
struct Filled {
    strips: Vec<Strip>,
    /// Somewhere in between there is neither material nor a block around it.
    bare: bool,
    work: usize,
}

/// `most`: how far the way goes back and on from here.
fn filled(s: &Side, stones: &[Stone], near: &[[Vec<usize>; 2]], most: [f64; 2]) -> Filled {
    // By block: hit and seen, each a little into the block and a little out of it.
    let all: Vec<[[Vec<Edge>; 2]; 2]> = stones
        .iter()
        .zip(near)
        .map(|(b, near)| {
            std::array::from_fn(|k| {
                let some: Vec<[DVec3; 3]> = near[k].iter().map(|i| b.shapes[k][*i]).collect();
                [BESIDE, -BESIDE].map(|by| edges(s, &some, by))
            })
        })
        .collect();
    let (from, to) = s.outline.iter().fold((f64::MAX, f64::MIN), |(l, h), p| (l.min(p.x), h.max(p.x)));
    let mut bends: Vec<f64> = all.iter().flatten().flatten().flatten().flat_map(|e| [e.a.x, e.b.x]).chain(s.outline.iter().map(|p| p.x)).filter(|u| *u > from && *u < to).collect();
    bends.sort_by(f64::total_cmp);
    let apart = if bends.len() > MAX_BENDS { (to - from) / MAX_BENDS as f64 } else { 1e-3 };
    let mut line = vec![from];
    for b in bends {
        if b - line[line.len() - 1] > apart && to - b > apart {
            line.push(b);
        }
    }
    line.push(to);
    let mut bare = false;
    let mut strips: Vec<Strip> = Vec::new();
    let mut parts: Vec<Patch> = Vec::new();
    // Per strip: its beginning and its end is only where the box around a block ends.
    let mut open: Vec<[bool; 2]> = Vec::new();
    for w in line.windows(2) {
        let u = [w[0], w[1]];
        let foot = s.from + s.u * Patch::middle(u);
        parts.clear();
        let mut boxes: [Vec<f64>; 2] = Default::default();
        for (b, [hit, seen]) in stones.iter().zip(&all) {
            let Some(reach) = b.reach(foot, s.v) else { continue };
            (0..2).for_each(|k| boxes[k].push(reach[k]));
            let of = |e: &[Vec<Edge>; 2]| -> Vec<Patch> {
                let both = e.iter().flat_map(|e| material(e, u, reach).0);
                both.filter(|p| Patch::middle(p.high) > most[0] && Patch::middle(p.low) < most[1] && Patch::middle(p.high) - Patch::middle(p.low) > 1e-3).collect()
            };
            let (hit, seen) = (of(hit), of(seen));
            // What is seen a little before what is hit belongs to it; a rail in front of a wall does not.
            let first = hit.iter().map(|p| Patch::middle(p.low)).fold(f64::MAX, f64::min);
            let last = hit.iter().map(|p| Patch::middle(p.high)).fold(f64::MIN, f64::max);
            let counts = |p: &&Patch| hit.is_empty() || Patch::middle(p.high) > first - BEFORE && Patch::middle(p.low) > first - BEFORE && Patch::middle(p.high) < last + BEFORE;
            parts.extend(seen.iter().filter(counts));
            parts.extend(hit);
        }
        parts.sort_by(|a, b| Patch::middle(a.low).total_cmp(&Patch::middle(b.low)));
        let at_box = |v: [f64; 2], k: usize| boxes[k].iter().any(|b| v == [*b; 2]);
        let ends = parts.first().map(|first| {
            let mut last = *first;
            for p in &parts[1..] {
                let (end, next) = (Patch::middle(last.high), Patch::middle(p.low));
                let between = foot + s.v * (0.5 * (end + next));
                bare |= next - end > 0.1 && !stones.iter().any(|b| b.holds(between));
                if Patch::middle(p.high) > end {
                    last = *p;
                }
            }
            [first.low, last.high]
        });
        strips.push(Strip { u, ends });
        open.push(ends.map_or([false; 2], |e| [0, 1].map(|k| at_box(e[k], k))));
    }
    // Bodies that overlap or are not closed do not say where they end. A wall ends there as beside it, at a face if there
    // is one, and does not go on to the box.
    for k in 0..2 {
        let known: Vec<(f64, f64)> = strips.iter().zip(&open).filter(|(_, o)| !o[k]).filter_map(|(s, _)| Some((Patch::middle(s.u), Patch::middle(s.ends?[k])))).collect();
        for (s, _) in strips.iter_mut().zip(&open).filter(|(_, o)| o[k]) {
            let (u, middle) = (s.u, Patch::middle(s.u));
            let beside = known.iter().min_by(|a, b| (a.0 - middle).abs().total_cmp(&(b.0 - middle).abs()));
            let (Some((_, beside)), Some(ends)) = (beside, &mut s.ends) else { continue };
            let faces = all.iter().flatten().flatten().flatten().filter(|e| e.enters == (k == 0) && e.a.x < middle && e.b.x > middle).map(|e| u.map(|u| e.at(u)));
            let off = |v: &[f64; 2]| (Patch::middle(*v) - beside).abs();
            let end = faces.filter(|v| off(v) < BEFORE).min_by(|a, b| off(a).total_cmp(&off(b))).unwrap_or([*beside; 2]);
            let mut new = *ends;
            new[k] = end;
            if Patch::middle(new[0]) < Patch::middle(new[1]) {
                *ends = new;
            }
        }
    }
    // A line through a window meets nothing: as beside it.
    let known: Vec<(f64, [[f64; 2]; 2])> = strips.iter().filter_map(|s| Some((Patch::middle(s.u), s.ends?))).collect();
    for s in strips.iter_mut().filter(|s| s.ends.is_none()) {
        let middle = Patch::middle(s.u);
        let next = known.iter().min_by(|a, b| (a.0 - middle).abs().total_cmp(&(b.0 - middle).abs()));
        s.ends = next.map(|(_, e)| e.map(|e| [Patch::middle(e); 2]));
    }
    let work = all.iter().flatten().flatten().map(Vec::len).sum::<usize>() * strips.len() / GLANCES;
    Filled { strips: joined(strips), bare, work }
}

/// Strips that go straight on in one.
fn joined(all: Vec<Strip>) -> Vec<Strip> {
    let mut out: Vec<Strip> = Vec::new();
    for s in all {
        if let Some(before) = out.last_mut()
            && match (before.ends, s.ends) {
                (Some(a), Some(b)) => (0..2).all(|k| {
                    let rise = (a[k][1] - a[k][0]) / (before.u[1] - before.u[0]);
                    (a[k][1] - b[k][0]).abs() < 1e-4 && (b[k][0] + rise * (s.u[1] - s.u[0]) - b[k][1]).abs() < 1e-4
                }),
                (None, None) => true,
                _ => false,
            }
        {
            before.u[1] = s.u[1];
            before.ends = before.ends.zip(s.ends).map(|(a, b)| [0, 1].map(|k| [a[k][0], b[k][1]]));
            continue;
        }
        out.push(s);
    }
    out
}

fn size(shape: &[DVec2]) -> f64 {
    (0..shape.len()).map(|i| shape[i].perp_dot(shape[(i + 1) % shape.len()])).sum::<f64>().abs() * 0.5
}

/// The walls as triangles.
#[derive(Clone, Debug, Default)]
pub(super) struct Lining {
    pub points: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    /// Metres around the tunnel and along it.
    pub flat: Vec<[f32; 2]>,
    pub triangles: Vec<[u32; 3]>,
    /// From where to where the outline is whole (m from the beginning).
    pub whole: [f64; 2],
    pub work: usize,
}

impl Lining {
    /// `out`: the walls are seen from there.
    fn add(&mut self, shape: &[DVec3], flat: &[DVec2], out: DVec3) {
        let first = self.points.len() as u32;
        for (p, f) in shape.iter().zip(flat) {
            self.points.push(p.as_vec3());
            self.normals.push(out.as_vec3());
            self.flat.push(f.as_vec2().to_array());
        }
        for [a, b, c] in fan(shape.len()) {
            let front = (shape[b] - shape[a]).cross(shape[c] - shape[a]).dot(out);
            if front.abs() > 1e-7 {
                let [a, b, c] = [a, b, c].map(|i| first + i as u32);
                self.triangles.push(if front > 0.0 { [a, b, c] } else { [a, c, b] });
            }
        }
    }
}

/// Of one body: every wall with what of it is there.
type Covered = Vec<(Wall, Side, Filled, bool)>;

/// `ends`: the first body that is whole and the last one, if they are known. Between them everything is closed and nothing
/// has to be looked for: only so the work does not grow with the square of the length.
fn cover(tube: &Tube, stones: &[Stone], ends: Option<[Option<usize>; 2]>, work: &mut usize) -> Option<Vec<Covered>> {
    let shapes: usize = stones.iter().flat_map(|s| &s.shapes).map(Vec::len).sum();
    let mut of_body = |i: usize| -> Option<Covered> {
        let (r, b) = (&tube.rings[i..i + 2], &tube.bodies[i]);
        // Lines along this body only meet what is near its axis.
        let (axis, along) = (r[0].at, unit(r[1].at - r[0].at)?);
        let far = |p: DVec3| (p - axis - along * along.dot(p - axis)).length();
        let wide = r[0].line.iter().chain(&r[1].line).map(|p| far(*p)).fold(0.0, f64::max) + 0.1;
        let near: Vec<[Vec<usize>; 2]> = stones
            .iter()
            .map(|s| {
                std::array::from_fn(|k| {
                    let close = |t: &[DVec3; 3]| {
                        let middle = (t[0] + t[1] + t[2]) / 3.0;
                        far(middle) <= wide + t.iter().map(|p| (*p - middle).length()).fold(0.0, f64::max)
                    };
                    (0..s.shapes[k].len()).filter(|i| close(&s.shapes[k][*i])).collect()
                })
            })
            .collect();
        *work += shapes / GLANCES + near.iter().flatten().map(Vec::len).sum::<usize>() * b.walls.len();
        let mut covered = Vec::with_capacity(b.walls.len());
        for w in &b.walls {
            if *work > MAX_WORK {
                return None;
            }
            let s = w.side();
            // v is 0 at the first corner.
            let zero = w.flat[0].y;
            let f = filled(&s, stones, &near, [-zero - 1e-3, tube.length() - zero + 1e-3]);
            let there: f64 = f.strips.iter().map(|p| size(&within(&patch(p), &s.outline))).sum();
            let full = there >= 0.9995 * size(&s.outline);
            *work += f.work;
            covered.push((w.clone(), s, f, full));
        }
        Some(covered)
    };
    let n = tube.bodies.len();
    let mut out: Vec<Option<Covered>> = (0..n).map(|_| None).collect();
    if let Some([first, last]) = ends {
        for i in (0..n).filter(|i| !between([first, last], *i)) {
            out[i] = Some(of_body(i)?);
        }
    } else {
        // From both ends as far as the first that is whole.
        for back in [false, true] {
            for i in (0..n).map(|i| if back { n - 1 - i } else { i }) {
                if out[i].is_some() {
                    break;
                }
                let c = of_body(i)?;
                let whole = c.iter().all(|w| w.3);
                out[i] = Some(c);
                if whole {
                    break;
                }
            }
        }
    }
    let nothing = |b: &Body| -> Covered { b.walls.iter().map(|w| (w.clone(), w.side(), Filled { strips: Vec::new(), bare: false, work: 0 }, true)).collect() };
    Some(out.into_iter().zip(&tube.bodies).map(|(c, b)| c.unwrap_or_else(|| nothing(b))).collect())
}

fn between([first, last]: [Option<usize>; 2], i: usize) -> bool {
    first.zip(last).is_some_and(|(f, l)| i > f && i < l)
}

/// Beyond the whole part a wall comes from there: the line along a bent body may miss what lies behind it.
fn run_on(all: &mut [Covered], [first, last]: [Option<usize>; 2]) {
    for (i, body) in all.iter_mut().enumerate() {
        let ends = body.iter_mut().flat_map(|w| &mut w.2.strips).filter_map(|s| s.ends.as_mut());
        if first.is_some_and(|f| i < f) {
            ends.for_each(|e| e[1] = [e[1][0].max(FAR.into()), e[1][1].max(FAR.into())]);
        } else if last.is_some_and(|l| i > l) {
            ends.for_each(|e| e[0] = [e[0][0].min((-FAR).into()), e[0][1].min((-FAR).into())]);
        }
    }
}

fn patch(s: &Strip) -> Patch {
    let [low, high] = s.ends.unwrap_or([[0.0; 2]; 2]);
    Patch { u: s.u, low, high }
}

/// The walls of a tunnel through these blocks; `None`: too much to look at.
pub(super) fn lining(way: &Way, tube: &Tube, stones: &[Stone]) -> Option<Lining> {
    let mut out = Lining { whole: [0.0, tube.length()], ..Default::default() };
    let mut inner = cover(tube, stones, None, &mut out.work)?;
    let full: Vec<usize> = inner.iter().enumerate().filter(|(_, c)| c.iter().all(|w| w.3)).map(|(i, _)| i).collect();
    let (first, last) = (full.first().copied(), full.last().copied());
    run_on(&mut inner, [first, last]);
    // Everything between two whole bodies is closed, whatever the blocks are like there.
    let forced = |i: usize| first.zip(last).is_some_and(|(f, l)| (f..=l).contains(&i));
    let mut bare = false;
    for (i, body) in inner.iter().enumerate() {
        for (w, s, f, _) in body {
            let middle = w.corners.iter().sum::<DVec3>() / w.corners.len() as f64;
            if forced(i) {
                bare |= !stones.iter().any(|b| b.holds(middle));
                out.add(&w.corners, &w.flat, -w.out);
                continue;
            }
            bare |= f.bare;
            let empty = |p: &Strip| p.ends.is_none() || within(&patch(p), &s.outline).len() < 3;
            if f.strips.iter().any(empty) {
                // Somewhere on this side there is nothing at all: whole only farther in.
                let [begins, ends] = w.flat.iter().fold([f64::MAX, f64::MIN], |[l, h], f| [l.min(f.y), h.max(f.y)]);
                if first.is_some_and(|f| i < f) {
                    out.whole[0] = out.whole[0].max(ends);
                } else if last.is_some_and(|l| i > l) {
                    out.whole[1] = out.whole[1].min(begins);
                }
            }
            for p in f.strips.iter().filter(|p| p.ends.is_some()) {
                let flat = within(&patch(p), &s.outline);
                if flat.len() < 3 {
                    continue;
                }
                // Where the walls begin and end within this body.
                for (end, counts) in [first.is_none_or(|f| i < f), last.is_none_or(|l| i > l)].into_iter().enumerate() {
                    for q in flat.iter().filter(|_| counts) {
                        let ends = p.ends.map_or([0.0; 2], |e| e[end]);
                        let line = ends[0] + (ends[1] - ends[0]) * ((q.x - p.u[0]) / (p.u[1] - p.u[0]));
                        if (line - q.y).abs() < 1e-6 {
                            let way = w.flat(s.at(*q)).y;
                            out.whole[end] = if end == 0 { out.whole[0].max(way) } else { out.whole[1].min(way) };
                        }
                    }
                }
                let shape: Vec<DVec3> = flat.iter().map(|q| s.at(*q)).collect();
                let flat: Vec<DVec2> = shape.iter().map(|p| w.flat(*p)).collect();
                out.add(&shape, &flat, -w.out);
            }
        }
    }
    // An end within a block has a wall.
    for (ring, away) in [(&tube.rings[0], -1.0), (&tube.rings[tube.rings.len() - 1], 1.0)] {
        let outline = ring.line.iter().map(|p| DVec2::new((*p - ring.at).dot(ring.axes[0]), (*p - ring.at).dot(ring.axes[1]))).collect();
        let s = Side { out: ring.axes[2] * away, from: ring.at, u: ring.axes[0], v: ring.axes[1], outline, around: 0.0 };
        for b in stones {
            let shape = if b.shapes[0].is_empty() { &b.shapes[1] } else { &b.shapes[0] };
            let reach = shape.iter().flatten().map(|p| (*p - s.from).dot(s.v)).fold([f64::MAX, f64::MIN], |[l, h], v| [l.min(v), h.max(v)]);
            for p in cut::patches(&s, shape, reach).0 {
                let flat = within(&p, &s.outline);
                let shape: Vec<DVec3> = flat.iter().map(|q| s.at(*q)).collect();
                out.add(&shape, &flat, -s.out);
            }
        }
    }
    if bare {
        skin(way, stones, [first, last], tube.bodies.len(), &mut out);
    }
    (out.work <= MAX_WORK).then_some(out)
}

/// Between two blocks the tunnel is seen and hit from outside too.
fn skin(way: &Way, stones: &[Stone], [first, last]: [Option<usize>; 2], bodies: usize, out: &mut Lining) {
    // Too narrow a bend for thicker walls: they stay thin.
    let Some(tube) = [SKIN, 0.05].into_iter().find_map(|by| Tube::of(&way.wider(by)).filter(|t| t.bodies.len() == bodies)) else { return };
    let Some(mut all) = cover(&tube, stones, Some([first, last]), &mut out.work) else { return };
    run_on(&mut all, [first, last]);
    for (i, body) in all.iter().enumerate() {
        let between = between([first, last], i);
        let held = |p: DVec3| stones.iter().any(|b| b.holds(p));
        // Along its edges, a body may reach from one block into the next.
        let open = |c: &[DVec3]| {
            (0..c.len()).any(|i| {
                let (from, d) = (c[i], c[(i + 1) % c.len()] - c[i]);
                let parts = if between { (d.length() / 0.25).ceil().max(1.0) as usize } else { 1 };
                (0..parts).any(|k| !held(from + d * (k as f64 / parts as f64)))
            })
        };
        let bare = body.iter().any(|(w, _, f, _)| f.bare || open(&w.corners));
        for (w, s, f, _) in body.iter().filter(|_| bare) {
            if between {
                out.add(&w.corners, &w.flat, w.out);
                continue;
            }
            for p in f.strips.iter().filter(|p| p.ends.is_some()) {
                let shape: Vec<DVec3> = within(&patch(p), &s.outline).iter().map(|q| s.at(*q)).collect();
                let flat: Vec<DVec2> = shape.iter().map(|p| w.flat(*p)).collect();
                if shape.len() > 2 {
                    out.add(&shape, &flat, w.out);
                }
            }
        }
    }
}

/// How much of a mesh a tunnel takes away.
pub(super) fn lost(m: &tmf_scene::Mesh, place: &Place, tube: &Tube) -> Lost {
    let mut l = Lost::default();
    for t in m.indices.chunks_exact(3) {
        let Some(v) = cut::corners(&m.vertices, t) else { continue };
        let at = v.map(|p| place.point(p));
        let uv = [t[0], t[1], t[2]].map(|i| m.vertices[i as usize].uv0.map(f64::from));
        let whole = area(at[0], at[1], at[2]);
        l.metres += whole;
        l.picture += ((uv[1][0] - uv[0][0]) * (uv[2][1] - uv[0][1]) - (uv[1][1] - uv[0][1]) * (uv[2][0] - uv[0][0])).abs() * 0.5;
        if let Some(left) = tube.outside(at) {
            let stays: f64 = left.iter().map(|s| fan(s.len()).map(|[a, b, c]| area(s[a].0, s[b].0, s[c].0)).sum::<f64>()).sum();
            l.gone += whole - stays;
        }
    }
    l
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Collision;

    struct Dice(u64);

    impl Dice {
        fn next(&mut self, lo: f64, hi: f64) -> f64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            lo + (hi - lo) * (self.0 >> 33) as f64 / (1u64 << 31) as f64
        }

        fn of(&mut self, n: usize) -> usize {
            (self.next(0.0, n as f64) as usize).min(n - 1)
        }
    }

    /// A box, faces outwards.
    fn block(lo: [f32; 3], hi: [f32; 3]) -> Collision {
        let at = |k: usize| std::array::from_fn(|i| if k >> i & 1 == 0 { lo[i] } else { hi[i] });
        let quads = [[0, 4, 6, 2], [1, 3, 7, 5], [0, 1, 5, 4], [2, 6, 7, 3], [0, 2, 3, 1], [4, 5, 7, 6]];
        let triangles: Vec<_> = quads.iter().flat_map(|q: &[u32; 4]| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).collect();
        Collision { positions: (0..8).map(at).collect(), surfaces: vec![16; triangles.len()], triangles, ..Default::default() }
    }

    fn corners(c: &Collision) -> Vec<[[f32; 3]; 3]> {
        c.triangles.iter().map(|t| t.map(|i| c.positions[i as usize])).collect()
    }

    /// What is left of the blocks and the walls, in the space of the way.
    struct Made {
        tube: Tube,
        all: Vec<[DVec3; 3]>,
        walls: Lining,
    }

    fn make(w: &Way, blocks: &[(Collision, Pose)]) -> Made {
        let tube = Tube::of(w).unwrap_or_else(|| panic!("no tube: {w}"));
        let stones: Vec<Stone> = blocks.iter().map(|(c, p)| Stone::new(p, corners(c).into_iter(), std::iter::empty())).collect();
        let walls = lining(w, &tube, &stones).unwrap();
        let mut all = Vec::new();
        for (c, p) in blocks {
            let (mut c, place) = (c.clone(), Place::of(p));
            cut::cut_solid(&mut c, |v| place.point(v), |t| tube.outside(t));
            all.extend(corners(&c).iter().map(|t| t.map(|v| place.point(v))));
        }
        all.extend(walls.triangles.iter().map(|t| t.map(|i| walls.points[i as usize].as_dvec3())));
        Made { tube, all, walls }
    }

    fn inside(t: &Tube, p: DVec3, by: f64) -> bool {
        t.bodies.iter().any(|b| b.planes[2..].iter().all(|s| s.over(p) < -by) && b.planes[..2].iter().all(|s| s.over(p) <= 1e-9))
    }

    /// The first hit of a ray.
    fn ray(all: &[[DVec3; 3]], from: DVec3, d: DVec3) -> Option<(f64, bool)> {
        let hits = all.iter().filter_map(|[a, b, c]| {
            let n = (*b - *a).cross(*c - *a);
            let along = n.dot(d);
            let s = (*a - from).dot(n) / along;
            let p = from + d * s;
            let within = [(a, b), (b, c), (c, a)].iter().all(|(x, y)| (**y - **x).cross(p - **x).dot(n) >= -1e-9 * n.length());
            (along != 0.0 && s > 0.0 && within).then_some((s, along < 0.0))
        });
        hits.min_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// From within the tunnel every ray meets its wall where it is, from the front.
    fn closed(m: &Made, x: &mut Dice, rays: usize, what: &str) {
        let [from, to] = m.walls.whole;
        assert!(to - from > 1.0, "{what}: whole from {from} to {to} of {}", m.tube.length());
        for _ in 0..rays {
            let (at, axes) = m.tube.at(x.next(from + 0.3, to - 0.3));
            let p = at + axes[1] * x.next(0.3, 1.5) + axes[0] * x.next(-1.0, 1.0);
            if !inside(&m.tube, p, 0.05) {
                continue;
            }
            let Some(d) = unit(DVec3::new(x.next(-1.0, 1.0), x.next(-1.0, 1.0), x.next(-1.0, 1.0))) else { continue };
            // Where it leaves the tunnel.
            let mut t = 0.0;
            let mut step = 0.5;
            while step > 1e-5 {
                if inside(&m.tube, p + d * (t + step), 0.0) { t += step } else { step *= 0.5 }
            }
            let out = p + d * t;
            let way = m.tube.rings.windows(2).position(|r| (out - r[1].at).dot(r[1].axes[2]) <= 0.0 && (out - r[0].at).dot(r[0].axes[2]) >= 0.0 && (out - r[0].at).length() < 60.0);
            let near_mouth = way.is_none_or(|i| m.tube.rings[i].way < from + 0.2 || m.tube.rings[i + 1].way > to - 0.2);
            let hit = ray(&m.all, p, d);
            if near_mouth {
                continue;
            }
            let (s, front) = hit.unwrap_or_else(|| panic!("{what}: a hole from {p} along {d} at {out}"));
            assert!((s - t).abs() < 0.02 && front, "{what}: from {p} along {d} hit after {s}, wall after {t}, front {front}");
        }
    }

    fn pose(x: f32, y: f32, z: f32, turn: f32) -> Pose {
        Pose { position: Vec3::new(x, y, z), rotation: super::super::from_angles([turn, 0.0, 0.0]), scale: 1.0 }
    }

    fn node(x: f32, y: f32, z: f32, turn: f32, tilt: f32) -> Node {
        Node { at: Vec3::new(x, y, z), turn, tilt, roll: 0.0 }
    }

    /// Cells of 32 m side by side, `n` along +Z from 0.
    fn row(n: usize) -> Vec<(Collision, Pose)> {
        (0..n).map(|i| (block([-16.0, 0.0, -16.0], [16.0, 40.0, 16.0]), pose(0.0, 0.0, 16.0 + 32.0 * i as f32, 90.0 * (i % 4) as f32))).collect()
    }

    fn volume(all: &[[DVec3; 3]]) -> f64 {
        all.iter().map(|[a, b, c]| a.dot(b.cross(*c)) / 6.0).sum()
    }

    #[test]
    fn straight_and_slanted_through_any_number_of_blocks() {
        let mut x = Dice(5);
        for round in 0..24 {
            let n = 1 + x.of(5);
            let form = Form::ALL[x.of(3)];
            let long = 32.0 * n as f64;
            // Steeper only where the row is wide enough for it.
            let most = (18.0 / long).atan().to_degrees();
            let turn = x.next(-most, most) as f32;
            let tilt = x.next(-15.0 / n as f64, 0.0) as f32;
            let (s, c) = sin_cos(turn);
            let rise = -sin_cos(tilt).0 / sin_cos(tilt).1;
            // Through the middle of the row.
            let middle = Vec3::new(0.0, 8.0 + 0.5 * (long * rise / c) as f32, 0.5 * long as f32);
            let at = |z: f64| middle + Vec3::new((s / c * (z - 0.5 * long)) as f32, ((z - 0.5 * long) / c * rise) as f32, (z - 0.5 * long) as f32);
            let w = Way { form, width: x.next(4.0, 10.0) as f32, height: x.next(4.0, 9.0) as f32, lead: [12.0; 2], nodes: vec![Node { at: at(0.0), turn, tilt, roll: 0.0 }, Node { at: at(long), turn, tilt, roll: 0.0 }], round: 1.0 };
            let what = format!("{round}: {n} blocks, {w}");
            let m = make(&w, &row(n));
            assert_eq!(m.tube.bodies.len(), 1, "{what}");
            closed(&m, &mut x, 80, &what);
            // Nothing is lost and nothing too much: the blocks without the tunnel.
            let outline = w.outline();
            let through = size(&outline) * long / (sin_cos(turn).1 * sin_cos(tilt).1);
            let (have, want) = (volume(&m.all), long * 32.0 * 40.0 - through);
            assert!((have - want).abs() < 2.0, "{what}: {have} instead of {want}");
        }
    }

    #[test]
    fn bends_to_every_side_and_upwards() {
        let mut x = Dice(9);
        for round in 0..24 {
            let form = Form::ALL[x.of(3)];
            // A field of blocks, in at -Z and out at the side, with a step up.
            let blocks: Vec<_> = (0..9).map(|i| (block([-16.0, 0.0, -16.0], [16.0, 60.0, 16.0]), pose(32.0 * (i % 3) as f32, 0.0, 32.0 * (i / 3) as f32, 90.0 * (i % 4) as f32))).collect();
            let side = if x.of(2) == 0 { 1.0 } else { -1.0f32 };
            let (z, up) = (x.next(20.0, 60.0) as f32, x.next(0.0, 25.0) as f32);
            let w = Way {
                form,
                width: x.next(4.0, 11.0) as f32,
                height: x.next(4.0, 9.0) as f32,
                round: x.next(0.7, 1.3) as f32,
                lead: [14.0; 2],
                nodes: vec![node(32.0 + x.next(-10.0, 10.0) as f32, 4.0, -16.0, x.next(-25.0, 25.0) as f32, 0.0), node(32.0 + side * 48.0, 4.0 + up, z, side * 90.0 + x.next(-25.0, 25.0) as f32, x.next(-10.0, 5.0) as f32)],
            };
            let what = format!("{round}: {w}");
            let Some(tube) = Tube::of(&w) else { continue };
            if tube.room() < 0.15 {
                continue;
            }
            // Never rolled: across it is level.
            assert!(tube.rings.iter().all(|r| r.axes[0].y.abs() < 1e-9), "{what}");
            closed(&make(&w, &blocks), &mut x, 80, &what);
        }
    }

    #[test]
    fn a_level_bend_has_a_level_floor() {
        let blocks = [(block([-40.0, 0.0, -40.0], [40.0, 30.0, 40.0]), pose(0.0, 0.0, 0.0, 0.0))];
        let w = Way { nodes: vec![node(0.0, 5.0, -40.0, 0.0, 0.0), node(40.0, 5.0, 0.0, 90.0, 0.0)], ..Way::default() };
        let m = make(&w, &blocks);
        println!("{} bodies, {} triangles of the walls, room {:.2}", m.tube.bodies.len(), m.walls.triangles.len(), m.tube.room());
        let floor: Vec<_> = (0..m.walls.points.len()).filter(|i| m.walls.normals[*i].y > 0.5).collect();
        assert!(!floor.is_empty() && floor.iter().all(|i| (m.walls.points[*i].y - 5.0).abs() < 1e-5));
        assert!(m.walls.points.iter().all(|p| p.x < 40.001 && p.z > -40.001), "nothing stands out of the block");
        // It is a circle as near as one can say.
        for r in &m.tube.rings[1..m.tube.rings.len() - 1] {
            let far = (r.at - DVec3::new(40.0, 5.0, -40.0)).length();
            assert!((far - 40.0).abs() < 0.05, "{far}");
        }
        // The picture runs on over the bodies: a metre is a metre.
        for t in &m.walls.triangles {
            let [a, b, c] = t.map(|i| i as usize);
            for (i, k) in [(a, b), (b, c), (c, a)] {
                let (d, f) = (m.walls.points[i].distance(m.walls.points[k]), DVec2::new(f64::from(m.walls.flat[i][0] - m.walls.flat[k][0]), f64::from(m.walls.flat[i][1] - m.walls.flat[k][1])).length());
                assert!(f < 1.6 * f64::from(d) + 0.05 && f > 0.5 * f64::from(d) - 0.05, "{d} {f}");
            }
        }
    }

    /// Two hollow boxes with open air between them: the tunnel is a tube there, seen from both sides.
    #[test]
    fn hollow_blocks_and_the_air_between_them_are_closed() {
        let mut x = Dice(3);
        let hollow = |z: f32| {
            let mut c = block([-16.0, 0.0, -16.0], [16.0, 30.0, 16.0]);
            let mut inner = block([-15.0, 1.0, -15.0], [15.0, 29.0, 15.0]);
            inner.triangles.iter_mut().for_each(|t| t.swap(1, 2));
            let n = c.positions.len() as u32;
            c.positions.extend(inner.positions);
            c.triangles.extend(inner.triangles.iter().map(|t| t.map(|i| i + n)));
            c.surfaces.extend(inner.surfaces);
            (c, pose(0.0, 0.0, z, 0.0))
        };
        let blocks = [hollow(0.0), hollow(50.0)];
        for (turn, end) in [(0.0, [0.0, 66.0]), (12.0, [8.0, 66.0])] {
            let w = Way { width: 8.0, height: 6.0, lead: [4.0; 2], nodes: vec![node(0.0, 5.0, -16.0, turn, 0.0), node(end[0], 5.0, end[1], 0.0, 0.0)], ..Way::default() };
            let m = make(&w, &blocks);
            closed(&m, &mut x, 800, &w.to_string());
            let outer = ray(&m.all, DVec3::new(-14.0, 7.0, 25.0), DVec3::X).unwrap();
            assert!(outer.1 && outer.0 > 5.0 && outer.0 < 20.0, "the wall is hit from outside: {outer:?}");
            assert!(m.walls.points.iter().all(|p| p.z > -16.01 && p.z < 66.01));
        }
    }

    #[test]
    fn down_from_a_roof_and_out_of_a_wall() {
        let mut x = Dice(4);
        let blocks = [(block([-30.0, 0.0, -30.0], [30.0, 60.0, 30.0]), pose(0.0, 0.0, 0.0, 0.0))];
        for tilt in [90.0, 70.0] {
            let w = Way { width: 8.0, height: 6.0, lead: [6.0; 2], nodes: vec![node(0.0, 60.0, 0.0, 0.0, tilt), node(0.0, 10.0, 30.0, 0.0, 0.0)], ..Way::default() };
            closed(&make(&w, &blocks), &mut x, 400, &w.to_string());
        }
    }

    #[test]
    fn too_tight_a_bend_is_no_tunnel() {
        let w = Way { width: 30.0, nodes: vec![node(0.0, 0.0, 0.0, 0.0, 0.0), node(6.0, 0.0, 6.0, 90.0, 0.0)], ..Way::default() };
        assert!(Tube::of(&w).is_none());
        let same = Way { nodes: vec![node(1.0, 0.0, 0.0, 0.0, 0.0); 2], ..w.clone() };
        assert!(Tube::of(&same).is_none());
        let wide = Way { width: 10.0, nodes: vec![node(0.0, 0.0, 0.0, 0.0, 0.0), node(40.0, 0.0, 40.0, 90.0, 0.0)], ..w };
        assert!(Tube::of(&wide).unwrap().room() > 0.5);
    }

    #[test]
    fn tunnels_are_read_as_they_were_written_and_nothing_else() {
        let way = Way { form: Form::Arch, nodes: vec![node(0.0, 1.25, 0.0, 10.0, 0.0), node(30.0, 4.0, 60.0, 90.0, -5.0)], ..Way::default() };
        let stands = pose(1.5, 0.0, -20.0, 33.0);
        let block = GameBlock { environment: "Stadium".into(), name: "StadiumPlatformRoad".into(), variant: 1, ground: true };
        let gate = OwnGate { kind: tmf_modes::objects::GateKind::Iris, seat: super::super::doors::Seat::Front, at: 1.5, channel: 2, opens: None };
        let bore = Bore { way: way.clone(), gates: [None, Some(gate)], blocks: vec![(block.clone(), stands); 3], ways: vec![(way.clone(), stands)] };
        assert_eq!(Bore::parse(bore.text().as_bytes()), Some(bore.clone()));
        let cut = cut::Cut { block, openings: vec![cut::Opening::default()], ways: vec![(way.clone(), stands)] };
        assert_eq!(cut::Cut::parse(cut.text().as_bytes()), Some(cut.clone()));
        let good = bore.text().into_bytes();
        let mut x = Dice(8);
        for _ in 0..20_000 {
            let mut bad = good.clone();
            for _ in 0..1 + x.of(3) {
                let at = x.of(bad.len());
                bad[at] = b"0123456789.- \nex"[x.of(16)];
            }
            // Whatever is still read can be built: neither endless nor a crash.
            if let Some(b) = Bore::parse(&bad) {
                let _ = Tube::of(&b.way);
            }
        }
        // No number, or an endless one, in any place.
        for text in [good.clone(), cut.text().into_bytes()] {
            let text = String::from_utf8(text).unwrap();
            let words: Vec<&str> = text.split_inclusive([' ', '\n']).collect();
            for i in (0..words.len()).filter(|i| words[*i].trim().parse::<f64>().is_ok()) {
                for none in ["NaN", "-NaN", "inf", "-inf"] {
                    let gap = &words[i][words[i].trim_end().len()..];
                    let bad = format!("{}{none}{gap}{}", words[..i].concat(), words[i + 1..].concat());
                    assert!(Bore::parse(bad.as_bytes()).is_none() && cut::Cut::parse(bad.as_bytes()).is_none(), "{bad}");
                }
            }
        }
        for v in [f32::NAN, f32::INFINITY] {
            let p = Pose { position: Vec3::new(v, 0.0, 0.0), ..pose(0.0, 0.0, 0.0, 0.0) };
            assert!(parse_pose(&mut pose_text(&p).split(' ')).is_none());
        }
        for bad in ["", "round 1 1", "square 12 8 1 1 1 0 0 0 0 0 0", "square 12 8 1 1 1 0 0 0 0 0 0 0 0 9 0 0", "square 12 8 9 1 1 0 0 0 0 0 0 0 0 9 0 0 0", "square 12 8 1 1 1 0 0 0 0 0 0 0 0 NaN 0 0 0", "square 12 8 1 1 1 0 0 0 0 0 0 0 0 9999 0 0 0"] {
            assert!(Way::parse(bad).is_none(), "{bad}");
        }
        assert!(Way::parse(&Way { nodes: vec![way.nodes[0]; MAX_NODES + 1], ..way }.to_string()).is_none());
    }

    /// Whatever numbers a file holds: a tube within its limits, or none.
    #[test]
    fn wild_ways_are_survived() {
        let mut x = Dice(77);
        let mut most = 0;
        for _ in 0..3000 {
            let n = 2 + x.of(MAX_NODES - 1);
            let far = [5.0, 60.0, 900.0][x.of(3)];
            let nodes = (0..n).map(|_| Node { at: Vec3::from_array(std::array::from_fn(|_| x.next(-far, far) as f32)), turn: x.next(-360.0, 360.0) as f32, tilt: x.next(-90.0, 90.0) as f32, roll: x.next(-180.0, 180.0) as f32 }).collect();
            let w = Way { form: Form::ALL[x.of(3)], width: x.next(0.5, 40.0) as f32, height: x.next(0.5, 40.0) as f32, round: x.next(0.2, 2.0) as f32, lead: [x.next(0.0, 200.0) as f32, 0.0], nodes };
            if let Some(t) = Tube::of(&w) {
                most = most.max(t.bodies.len());
                assert!(t.rings.iter().all(|r| r.at.is_finite() && r.axes.iter().all(|a| (a.length() - 1.0).abs() < 1e-6)));
                assert!(t.bodies.iter().all(|b| b.walls.len() <= 60));
            }
        }
        println!("{most} bodies at most");
        assert!(most <= MAX_NODES * MAX_STEPS + 2);
    }
}
