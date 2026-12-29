//! Openings and tunnels cut into a block of the game ([`Opening`]). The track stores the name of the block and the openings
//! as text; the shape is cut on every machine, the picture and what cars hit by the same planes. Where the opening goes
//! through material it gets walls of its own ([`lining`]), one set of triangles for both.
//!
//! Only `+ - * /` and `sqrt` decide where a triangle ends, and every sine is rounded to `f32`: all machines get the same bits.

use glam::{DVec2, DVec3, Vec3};
pub use tmf_modes::doorway::Form;
use tmf_modes::doorway::sin_cos;
use tmf_scene::{Mesh, Vertex};

use super::tunnel::{self, Way};
use super::{GameBlock, Pose};
use super::doors::{OwnGate, Through};
use crate::mesh::Collision;
use crate::surface::Surface;

pub const MAX_OPENINGS: usize = 8;
pub const SIZES: std::ops::RangeInclusive<f32> = 0.5..=200.0;
pub(super) const FAR: f32 = 1000.0;
/// So far beside a plane something still lies in it (m).
pub(super) const FLAT: f64 = 1e-4;
/// The material is looked for so far on both sides of the walls of the opening.
const BESIDE: f64 = 2e-3;
/// Places across a wall where its ends may bend; more are thinned out.
const MAX_BENDS: usize = 1500;

/// A straight tunnel, about the origin of the block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Opening {
    pub form: Form,
    /// Middle of its foot, half way through.
    pub at: Vec3,
    /// Degrees about the up axis as the heading of an object, and downwards.
    pub turn: f32,
    pub tilt: f32,
    pub width: f32,
    pub height: f32,
    pub length: f32,
    pub gate: Option<OwnGate>,
}

impl Default for Opening {
    fn default() -> Opening {
        Opening { form: Form::Square, at: Vec3::ZERO, turn: 0.0, tilt: 0.0, width: 12.0, height: 8.0, length: 40.0, gate: None }
    }
}

impl std::fmt::Display for Opening {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Vec3 { x, y, z } = self.at;
        write!(f, "{} {x} {y} {z} {} {} {} {} {}", self.form.word(), self.turn, self.tilt, self.width, self.height, self.length)?;
        self.gate.map_or(Ok(()), |g| write!(f, " {g}"))
    }
}

impl Opening {
    /// Only what [`Opening`] writes, letter by letter.
    pub fn parse(line: &str) -> Option<Opening> {
        let (word, rest) = line.split_once(' ')?;
        let form = Form::of(word)?;
        let mut words = rest.split(' ');
        let mut numbers = [0.0f32; 8];
        for n in &mut numbers {
            *n = words.next()?.parse().ok()?;
        }
        let [x, y, z, turn, tilt, width, height, length] = numbers;
        let gate = match words.next() {
            None => None,
            Some(w) => Some(OwnGate::parse(w, &mut words)?),
        };
        let o = Opening { form, at: Vec3::new(x, y, z), turn, tilt, width, height, length, gate };
        (o.fits() && o.to_string() == line).then_some(o)
    }

    fn fits(&self) -> bool {
        self.at.to_array().iter().all(|v| v.abs() <= FAR)
            && (-360.0..=360.0).contains(&self.turn)
            && (-90.0..=90.0).contains(&self.tilt)
            && [self.width, self.height, self.length].iter().all(|s| SIZES.contains(s))
            && self.gate.is_none_or(|g| g.fits())
    }

    /// The same hole, whatever gate is in it.
    pub fn same_hole(&self, o: &Opening) -> bool {
        Opening { gate: None, ..*self } == Opening { gate: None, ..*o }
    }

    /// Within the limits; numbers that are none become those of [`Opening::default`].
    pub fn cleaned(self) -> Opening {
        let d = Opening::default();
        let to = |v: f32, most: f32, or: f32| if v.is_finite() { v.clamp(-most, most) } else { or };
        let size = |v: f32, or: f32| if v.is_finite() { v.clamp(*SIZES.start(), *SIZES.end()) } else { or };
        Opening {
            form: self.form,
            at: Vec3::from_array(self.at.to_array().map(|v| to(v, FAR, 0.0))),
            turn: to(self.turn, 360.0, 0.0),
            tilt: to(self.tilt, 90.0, 0.0),
            width: size(self.width, d.width),
            height: size(self.height, d.height),
            length: size(self.length, d.length),
            gate: self.gate.filter(|g| g.fits()),
        }
    }

    /// Across, up and along it.
    pub fn axes(&self) -> [Vec3; 3] {
        let ((s, c), (sp, cp)) = (sin_cos(self.turn), sin_cos(self.tilt));
        let along = DVec3::new(s * cp, -sp, c * cp);
        let across = DVec3::new(c, 0.0, -s);
        [across, along.cross(across), along].map(|v| v.as_vec3())
    }

    /// Its outline seen along it, counter-clockwise, the foot at 0.
    fn outline(&self) -> Vec<DVec2> {
        self.form.outline(self.width, self.height).into_iter().map(DVec2::from_array).collect()
    }

    /// Corners of both ends in the block, for lines around the opening.
    pub fn ends(&self) -> [Vec<Vec3>; 2] {
        let f = Frame::of(self);
        [-0.5, 0.5].map(|e| self.outline().iter().map(|p| f.world(DVec3::new(p.x, p.y, e * f64::from(self.length))).as_vec3()).collect())
    }
}

/// A block of the game with openings.
#[derive(Clone, Debug, PartialEq)]
pub struct Cut {
    pub block: GameBlock,
    pub openings: Vec<Opening>,
    /// Tunnels that go through it, and where the block stands seen from them.
    pub ways: Vec<(Way, Pose)>,
}

impl Cut {
    const START: &str = "cut\n";

    pub(super) fn text(&self) -> String {
        let t = self.openings.iter().fold(format!("{}{}", Self::START, self.block.text()), |t, o| format!("{t}\n{o}"));
        self.ways.iter().fold(t, |t, w| format!("{t}\n{}", tunnel::way_text(w)))
    }

    pub(super) fn parse(text: &[u8]) -> Option<Cut> {
        let text = std::str::from_utf8(text).ok()?.strip_prefix(Self::START)?;
        let lines: Vec<&str> = text.splitn(GameBlock::LINES + MAX_OPENINGS + 1, '\n').collect();
        let (block, cuts) = lines.split_at_checked(GameBlock::LINES)?;
        if !(1..=MAX_OPENINGS).contains(&cuts.len()) {
            return None;
        }
        let (openings, ways) = cuts.split_at(cuts.iter().position(|l| tunnel::is_way(l)).unwrap_or(cuts.len()));
        let openings = openings.iter().map(|l| Opening::parse(l)).collect::<Option<Vec<_>>>()?;
        let ways = ways.iter().map(|l| tunnel::parse_way(l)).collect::<Option<Vec<_>>>()?;
        Some(Cut { block: GameBlock::parse(block.join("\n").as_bytes())?, openings, ways })
    }
}

/// The opening's own space: x across, y up from its foot, z along it from the middle.
struct Frame {
    at: DVec3,
    axes: [DVec3; 3],
}

impl Frame {
    fn of(o: &Opening) -> Frame {
        Frame { at: o.at.as_dvec3(), axes: o.axes().map(|a| a.as_dvec3()) }
    }

    fn local(&self, p: [f32; 3]) -> DVec3 {
        let d = Vec3::from_array(p).as_dvec3() - self.at;
        DVec3::from_array(self.axes.map(|a| a.dot(d)))
    }

    fn turned(&self, v: DVec3) -> DVec3 {
        self.axes[0] * v.x + self.axes[1] * v.y + self.axes[2] * v.z
    }

    fn world(&self, p: DVec3) -> DVec3 {
        self.at + self.turned(p)
    }
}

/// One wall of the opening or one of its two ends.
pub(super) struct Side {
    /// Away from the opening.
    pub out: DVec3,
    /// A corner of it, and the axes in it: the walls are scanned along the second.
    pub from: DVec3,
    pub u: DVec3,
    pub v: DVec3,
    /// In these axes, counter-clockwise or not.
    pub outline: Vec<DVec2>,
    /// Way around the opening up to here, so that a picture runs on over a bow.
    pub around: f64,
}

impl Side {
    fn over(&self, p: DVec3) -> f64 {
        (p - self.from).dot(self.out)
    }

    pub(super) fn at(&self, p: DVec2) -> DVec3 {
        self.from + self.u * p.x + self.v * p.y
    }
}

/// The walls first, then the ends.
fn sides(o: &Opening) -> Vec<Side> {
    let (line, half) = (o.outline(), f64::from(o.length) * 0.5);
    let mut out = Vec::new();
    let mut around = 0.0;
    for (i, a) in line.iter().enumerate() {
        let b = line[(i + 1) % line.len()];
        let way = b - *a;
        let long = way.length();
        if long < 1e-6 {
            continue;
        }
        let u = way / long;
        out.push(Side {
            out: DVec3::new(u.y, -u.x, 0.0),
            from: DVec3::new(a.x, a.y, -half),
            u: DVec3::new(u.x, u.y, 0.0),
            v: DVec3::Z,
            outline: vec![DVec2::ZERO, DVec2::new(long, 0.0), DVec2::new(long, 2.0 * half), DVec2::new(0.0, 2.0 * half)],
            around,
        });
        around += long;
    }
    for end in [-1.0, 1.0] {
        out.push(Side { out: DVec3::Z * end, from: DVec3::Z * (end * half), u: DVec3::X, v: DVec3::Y, outline: line.clone(), around: 0.0 });
    }
    out
}

/// A point of a triangle: where it is in the opening's space, and its shares of the three corners.
pub(super) type Point = (DVec3, [f64; 3]);

fn mixed(a: &Point, b: &Point, t: f64) -> Point {
    (a.0 + (b.0 - a.0) * t, std::array::from_fn(|i| a.1[i] + (b.1[i] - a.1[i]) * t))
}

/// Both parts of a convex shape beside a plane, `far` holding its distances: inside (below 0), outside.
pub(super) fn split(shape: &[Point], far: &[f64]) -> [Vec<Point>; 2] {
    let mut out = [Vec::new(), Vec::new()];
    for i in 0..shape.len() {
        let k = (i + 1) % shape.len();
        let (a, b) = (far[i], far[k]);
        if a <= FLAT {
            out[0].push(shape[i]);
        }
        if a >= -FLAT {
            out[1].push(shape[i]);
        }
        if a < -FLAT && b > FLAT || a > FLAT && b < -FLAT {
            let p = mixed(&shape[i], &shape[k], a / (a - b));
            out[0].push(p);
            out[1].push(p);
        }
    }
    out
}

/// What is left of a triangle outside of the opening, as convex shapes; `None`: all of it.
fn outside(corners: [DVec3; 3], sides: &[Side]) -> Option<Vec<Vec<Point>>> {
    if sides.iter().any(|s| corners.iter().all(|c| s.over(*c) >= -FLAT)) {
        return None;
    }
    let mut rest: Vec<Point> = (0..3).map(|i| (corners[i], std::array::from_fn(|k| if i == k { 1.0 } else { 0.0 }))).collect();
    let mut out = Vec::new();
    for s in sides {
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

pub(super) fn fan(n: usize) -> impl Iterator<Item = [usize; 3]> {
    (2..n).map(|i| [0, i - 1, i])
}

pub(super) fn area(a: DVec3, b: DVec3, c: DVec3) -> f64 {
    (b - a).cross(c - a).length() * 0.5
}

/// Of what was cut away, for choosing what the walls look like.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Lost {
    /// Square metres, and those of all of it.
    pub gone: f64,
    pub metres: f64,
    pub picture: f64,
}

/// Further coordinates of the vertices of a mesh.
pub(super) type Sets<'a> = (&'a mut Option<Vec<[f32; 2]>>, &'a mut Vec<Vec<[f32; 2]>>);

/// `local`: into the space in which `outside` takes the corners of a triangle and gives what is left of it.
pub(super) fn cut_mesh(m: &mut Mesh, (uv1, uv_sets): Sets, local: impl Fn([f32; 3]) -> DVec3, outside: impl Fn([DVec3; 3]) -> Option<Vec<Vec<Point>>>) -> Lost {
    let at: Vec<DVec3> = m.vertices.iter().map(|v| local(v.position)).collect();
    let mut lost = Lost::default();
    let mut indices = Vec::with_capacity(m.indices.len());
    let old = std::mem::take(&mut m.indices);
    let usable = |sets: &Vec<[f32; 2]>| sets.len() >= at.len();
    for t in old.chunks_exact(3) {
        let t = [t[0], t[1], t[2]];
        if t.iter().any(|i| *i as usize >= at.len()) {
            continue;
        }
        let corners = t.map(|i| at[i as usize]);
        let whole = area(corners[0], corners[1], corners[2]);
        let v = t.map(|i| m.vertices[i as usize]);
        let uv = |k: usize| [f64::from(v[k].uv0[0] - v[0].uv0[0]), f64::from(v[k].uv0[1] - v[0].uv0[1])];
        lost.metres += whole;
        lost.picture += (uv(1)[0] * uv(2)[1] - uv(1)[1] * uv(2)[0]).abs() * 0.5;
        let Some(left) = outside(corners) else {
            indices.extend(t);
            continue;
        };
        lost.gone += whole;
        for shape in left {
            let first = m.vertices.len() as u32;
            for (_, s) in &shape {
                let mix = |k: &dyn Fn(usize) -> f32| (0..3).map(|i| f64::from(k(i)) * s[i]).sum::<f64>() as f32;
                m.vertices.push(Vertex {
                    position: std::array::from_fn(|k| mix(&|i| v[i].position[k])),
                    normal: Vec3::from_array(std::array::from_fn(|k| mix(&|i| v[i].normal[k]))).normalize_or_zero().to_array(),
                    color: std::array::from_fn(|k| mix(&|i| v[i].color[k])),
                    uv0: std::array::from_fn(|k| mix(&|i| v[i].uv0[k])),
                });
                for set in uv1.iter_mut().chain(uv_sets.iter_mut()).filter(|s| usable(s)) {
                    set.push(std::array::from_fn(|k| mix(&|i| set[t[i] as usize][k])));
                }
            }
            for [a, b, c] in fan(shape.len()) {
                let piece = area(shape[a].0, shape[b].0, shape[c].0);
                lost.gone -= piece;
                if piece > 1e-7 {
                    indices.extend([a, b, c].map(|i| first + i as u32));
                }
            }
        }
    }
    m.indices = indices;
    lost
}

/// `true`: something was cut away. The chunks have to be made anew.
pub(super) fn cut_solid(c: &mut Collision, local: impl Fn([f32; 3]) -> DVec3, outside: impl Fn([DVec3; 3]) -> Option<Vec<Vec<Point>>>) -> bool {
    let at: Vec<DVec3> = c.positions.iter().map(|p| local(*p)).collect();
    let (old, surfaces) = (std::mem::take(&mut c.triangles), std::mem::take(&mut c.surfaces));
    let mut any = false;
    for (t, surface) in old.into_iter().zip(surfaces) {
        let corners = t.map(|i| at[i as usize]);
        let Some(left) = outside(corners) else {
            c.triangles.push(t);
            c.surfaces.push(surface);
            continue;
        };
        any = true;
        let v = t.map(|i| c.positions[i as usize]);
        for shape in left {
            let first = c.positions.len() as u32;
            c.positions.extend(shape.iter().map(|(_, s)| -> [f32; 3] { std::array::from_fn(|k| (0..3).map(|i| f64::from(v[i][k]) * s[i]).sum::<f64>() as f32) }));
            for t in fan(shape.len()) {
                c.triangles.push(t.map(|i| first + i as u32));
                c.surfaces.push(surface);
            }
        }
    }
    any
}

/// A line where a triangle goes through the plane of a side, from left to right.
pub(super) struct Edge {
    pub a: DVec2,
    pub b: DVec2,
    /// The way along v leads into the material here, not out of it.
    pub enters: bool,
}

impl Edge {
    pub fn at(&self, u: f64) -> f64 {
        self.a.y + (self.b.y - self.a.y) * ((u - self.a.x) / (self.b.x - self.a.x)).clamp(0.0, 1.0)
    }
}

pub(super) fn edges(s: &Side, triangles: &[[DVec3; 3]], beside: f64) -> Vec<Edge> {
    let mut out = Vec::new();
    let most = s.outline.iter().fold(DVec2::ZERO, |m, p| m.max(*p)).x;
    let least = s.outline.iter().fold(DVec2::splat(f64::MAX), |m, p| m.min(*p)).x;
    for t in triangles {
        let far = t.map(|p| s.over(p) - beside);
        if far.iter().all(|d| *d >= 0.0) || far.iter().all(|d| *d < 0.0) {
            continue;
        }
        let mut ends = (0..3).filter_map(|i| {
            let k = (i + 1) % 3;
            ((far[i] >= 0.0) != (far[k] >= 0.0)).then(|| {
                let p = t[i] + (t[k] - t[i]) * (far[i] / (far[i] - far[k])) - s.from;
                DVec2::new(p.dot(s.u), p.dot(s.v))
            })
        });
        let (Some(a), Some(b)) = (ends.next(), ends.next()) else { continue };
        let normal = (t[1] - t[0]).cross(t[2] - t[0]);
        // Along v itself: neither in nor out.
        if (b.x - a.x).abs() < 1e-6 || a.x.max(b.x) <= least || a.x.min(b.x) >= most {
            continue;
        }
        let (a, b) = if a.x < b.x { (a, b) } else { (b, a) };
        out.push(Edge { a, b, enters: normal.dot(s.v) < 0.0 });
    }
    out
}

/// Four corners between two upright lines; the upper and the lower side are straight.
#[derive(Clone, Copy)]
pub(super) struct Patch {
    pub u: [f64; 2],
    pub low: [f64; 2],
    pub high: [f64; 2],
}

impl Patch {
    pub(super) fn middle(ends: [f64; 2]) -> f64 {
        0.5 * (ends[0] + ends[1])
    }
}

/// The material between two upright lines, from below. The second number counts the places where the shape does not say
/// where it ends.
pub(super) fn material(all: &[Edge], u: [f64; 2], reach: [f64; 2]) -> (Vec<Patch>, usize) {
    let middle = Patch::middle(u);
    // Where two shapes touch, into the next one goes before out of the last one.
    let mut met: Vec<(f64, &Edge)> = all.iter().filter(|e| e.a.x < middle && e.b.x > middle).map(|e| (e.at(middle), e)).collect();
    met.sort_by(|a, b| if (a.0 - b.0).abs() < 1e-3 { b.1.enters.cmp(&a.1.enters) } else { a.0.total_cmp(&b.0) });
    let (mut out, mut open, mut depth) = (Vec::new(), 0, 0i32);
    // At the first line that leads out the material began before what is known.
    let mut begin: Option<[f64; 2]> = met.first().filter(|m| !m.1.enters).map(|_| {
        (open, depth) = (1, 1);
        [reach[0]; 2]
    });
    for (_, e) in &met {
        let v = u.map(|u| e.at(u));
        if e.enters {
            depth += 1;
            begin = begin.or(Some(v));
        } else if depth > 0 {
            depth -= 1;
            if depth == 0
                && let Some(low) = begin.take()
            {
                out.push(Patch { u, low, high: v });
            }
        }
    }
    if let Some(low) = begin {
        open += 1;
        out.push(Patch { u, low, high: [reach[1]; 2] });
    }
    (out, open)
}

/// Where a side is between the material that goes and the material that stays; the second number as with [`material`].
pub(super) fn patches(s: &Side, triangles: &[[DVec3; 3]], reach: [f64; 2]) -> (Vec<Patch>, usize) {
    let [stays, goes] = [BESIDE, -BESIDE].map(|b| edges(s, triangles, b));
    let (from, to) = s.outline.iter().fold((f64::MAX, f64::MIN), |(l, h), p| (l.min(p.x), h.max(p.x)));
    let inner = |u: &f64| *u > from && *u < to;
    let mut bends: Vec<f64> = stays.iter().chain(&goes).flat_map(|e| [e.a.x, e.b.x]).chain(s.outline.iter().map(|p| p.x)).filter(inner).collect();
    bends.sort_by(f64::total_cmp);
    let apart = if bends.len() > MAX_BENDS { (to - from) / MAX_BENDS as f64 } else { 5e-4 };
    let mut line = vec![from];
    for b in bends {
        if b - line[line.len() - 1] > apart && to - b > apart {
            line.push(b);
        }
    }
    line.push(to);
    let (mut out, mut open): (Vec<Patch>, usize) = (Vec::new(), 0);
    let mut before: Vec<Patch> = Vec::new();
    for w in line.windows(2) {
        let u = [w[0], w[1]];
        let [(a, more), (b, _)] = [&stays, &goes].map(|e| material(e, u, reach));
        open += more;
        let mut now: Vec<Patch> = Vec::new();
        for (p, q) in a.iter().flat_map(|p| b.iter().map(move |q| (p, q))) {
            let low = if Patch::middle(p.low) >= Patch::middle(q.low) { p.low } else { q.low };
            let high = if Patch::middle(p.high) <= Patch::middle(q.high) { p.high } else { q.high };
            if Patch::middle(low) < Patch::middle(high) {
                now.push(Patch { u, low, high });
            }
        }
        now.retain(|p| p.high[0] - p.low[0] > 1e-3 || p.high[1] - p.low[1] > 1e-3);
        // Goes on straight: one patch instead of two.
        let straight = |a: [f64; 2], b: [f64; 2], p: &Patch| {
            let rise = (a[1] - a[0]) / (p.u[1] - p.u[0]);
            (a[1] - b[0]).abs() < 1e-4 && (b[0] + rise * (u[1] - u[0]) - b[1]).abs() < 1e-4
        };
        if now.len() == before.len() && before.iter().zip(&now).all(|(p, n)| straight(p.low, n.low, p) && straight(p.high, n.high, p)) {
            for (p, n) in before.iter_mut().zip(&now) {
                (p.u[1], p.low[1], p.high[1]) = (n.u[1], n.low[1], n.high[1]);
            }
        } else {
            out.append(&mut before);
            before = now;
        }
    }
    out.append(&mut before);
    (out, open)
}

/// The part of a patch within the outline of its side.
pub(super) fn within(p: &Patch, outline: &[DVec2]) -> Vec<DVec2> {
    let mut shape: Vec<Point> = [(p.u[0], p.low[0]), (p.u[1], p.low[1]), (p.u[1], p.high[1]), (p.u[0], p.high[0])].map(|(u, v)| (DVec3::new(u, v, 0.0), [0.0; 3])).to_vec();
    let turn: f64 = (0..outline.len()).map(|i| outline[i].perp_dot(outline[(i + 1) % outline.len()])).sum();
    for i in 0..outline.len() {
        let (a, b) = (outline[i], outline[(i + 1) % outline.len()]);
        let out = (b - a).normalize_or_zero() * turn.signum();
        let far: Vec<f64> = shape.iter().map(|p| (p.0.truncate() - a).perp_dot(out)).collect();
        [shape, _] = split(&shape, &far);
        if shape.len() < 3 {
            return Vec::new();
        }
    }
    shape.into_iter().map(|p| p.0.truncate()).collect()
}

/// The walls of the opening where it goes through material.
#[derive(Clone, Debug, Default)]
pub(super) struct Lining {
    pub points: Vec<Vec3>,
    /// Into the opening.
    pub normals: Vec<Vec3>,
    /// Metres along the wall and through the opening.
    pub flat: Vec<[f32; 2]>,
    pub triangles: Vec<[u32; 3]>,
    /// Places where the block has no face at the end of its material.
    pub open: usize,
    pub through: Through,
}

/// `triangles`: of the block before it was cut. What is seen through the opening ends where the block ends.
pub(super) fn lining(o: &Opening, triangles: &[[[f32; 3]; 3]]) -> Lining {
    let f = Frame::of(o);
    let local: Vec<[DVec3; 3]> = triangles.iter().map(|t| t.map(|p| f.local(p))).filter(|t| area(t[0], t[1], t[2]) > 1e-9).collect();
    let (mut out, count) = (Lining::default(), sides(o).len());
    let half = f64::from(o.length) * 0.5;
    for (i, s) in sides(o).into_iter().enumerate() {
        let wall = i + 2 < count;
        let reach = local.iter().flatten().map(|p| (*p - s.from).dot(s.v)).fold([f64::MAX, f64::MIN], |[l, h], v| [l.min(v), h.max(v)]);
        let (all, open) = patches(&s, &local, reach);
        out.open += open;
        if wall {
            out.through.0.extend(all.iter().map(|p| {
                let [low, high] = [p.low, p.high].map(|e| (Patch::middle(e) - half).clamp(-half, half) as f32);
                ((p.u[1] - p.u[0]) as f32, [low, high])
            }));
        }
        for p in &all {
            let shape = within(p, &s.outline);
            let first = out.points.len() as u32;
            for q in &shape {
                out.points.push(f.world(s.from + s.u * q.x + s.v * q.y).as_vec3());
                out.normals.push((-f.turned(s.out)).as_vec3());
                out.flat.push([(s.around + q.x) as f32, q.y as f32]);
            }
            for [a, b, c] in fan(shape.len()) {
                let [x, y, z] = [a, b, c].map(|i| (s.from + s.u * shape[i].x + s.v * shape[i].y, i as u32 + first));
                let front = (y.0 - x.0).cross(z.0 - x.0).dot(s.out);
                if front.abs() > 1e-7 {
                    out.triangles.push(if front < 0.0 { [x.1, y.1, z.1] } else { [x.1, z.1, y.1] });
                }
            }
        }
    }
    out
}

/// Cuts everything of a block. `false`: the opening does not meet it.
pub(super) fn apply(meshes: &mut Vec<Mesh>, solid: &mut Collision, uv1: &mut [Option<Vec<[f32; 2]>>], uv_sets: &mut [Vec<Vec<[f32; 2]>>], o: &Opening) -> Option<(Mesh, Vec<Lost>, Through)> {
    let seen: Vec<[[f32; 3]; 3]> = meshes.iter().flat_map(|m| m.indices.chunks_exact(3).filter_map(|t| corners(&m.vertices, t))).collect();
    let hit: Vec<_> = solid.triangles.iter().map(|t| t.map(|i| solid.positions[i as usize])).collect();
    // One of the two says better where the material ends.
    let [a, b] = [&hit, &seen].map(|t| lining(o, t));
    let walls = if a.triangles.is_empty() || (b.open < a.open && !b.triangles.is_empty()) { b } else { a };
    let (f, sides) = (Frame::of(o), sides(o));
    let (local, outside) = (|p| f.local(p), |t| outside(t, &sides));
    let any = cut_solid(solid, local, outside);
    let lost: Vec<Lost> = meshes.iter_mut().zip(uv1.iter_mut().zip(uv_sets)).map(|(m, sets)| cut_mesh(m, sets, local, outside)).collect();
    if !any && lost.iter().all(|l| l.gone < 1e-6) {
        return None;
    }
    let first = solid.positions.len() as u32;
    solid.positions.extend(walls.points.iter().map(|p| p.to_array()));
    solid.triangles.extend(walls.triangles.iter().map(|t| t.map(|i| i + first)));
    solid.surfaces.resize(solid.triangles.len(), Surface::CONCRETE.0);
    let vertices = (0..walls.points.len()).map(|i| Vertex { position: walls.points[i].to_array(), normal: walls.normals[i].to_array(), color: [1.0; 4], uv0: walls.flat[i] }).collect();
    Some((Mesh { vertices, indices: walls.triangles.concat() }, lost, walls.through))
}

pub(super) fn corners(v: &[Vertex], t: &[u32]) -> Option<[[f32; 3]; 3]> {
    let at = |k: usize| v.get(t[k] as usize).map(|v| v.position);
    Some([at(0)?, at(1)?, at(2)?])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box, faces outwards.
    fn solid(lo: [f32; 3], hi: [f32; 3]) -> Collision {
        let at = |k: usize| std::array::from_fn(|i| if k >> i & 1 == 0 { lo[i] } else { hi[i] });
        let quads = [[0, 4, 6, 2], [1, 3, 7, 5], [0, 1, 5, 4], [2, 6, 7, 3], [0, 2, 3, 1], [4, 5, 7, 6]];
        let triangles: Vec<_> = quads.iter().flat_map(|q: &[u32; 4]| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).collect();
        Collision { positions: (0..8).map(at).collect(), surfaces: vec![16; triangles.len()], triangles, ..Default::default() }
    }

    fn picture(c: &Collision) -> Mesh {
        let vertices = c.positions.iter().map(|p| Vertex { position: *p, normal: [0.0, 1.0, 0.0], color: [1.0; 4], uv0: [p[0], p[2]] }).collect();
        Mesh { vertices, indices: c.triangles.concat() }
    }

    fn cut(c: &Collision, o: &Opening) -> Option<(Collision, Mesh, Mesh)> {
        let (mut s, mut m) = (c.clone(), vec![picture(c)]);
        let (walls, _, _) = apply(&mut m, &mut s, &mut [None], &mut [Vec::new()], o)?;
        Some((s, m.remove(0), walls))
    }

    /// Volume within the triangles; right only without a hole in them.
    fn volume(c: &Collision) -> f64 {
        c.triangles.iter().map(|t| t.map(|i| Vec3::from_array(c.positions[i as usize]).as_dvec3())).map(|[a, b, c]| a.dot(b.cross(c)) / 6.0).sum()
    }

    /// Hits of a way through the triangles, as (share, normal along the way).
    fn hits(t: impl Iterator<Item = [DVec3; 3]>, from: DVec3, way: DVec3) -> Vec<(f64, f64)> {
        let mut out: Vec<_> = t
            .filter_map(|[a, b, c]| {
                let n = (b - a).cross(c - a);
                let along = n.dot(way);
                let s = (a - from).dot(n) / along;
                let p = from + way * s;
                let inside = [(a, b), (b, c), (c, a)].iter().all(|(x, y)| (*y - *x).cross(p - *x).dot(n) >= -1e-9);
                (along != 0.0 && (0.0..=1.0).contains(&s) && inside).then_some((s, along.signum()))
            })
            .collect();
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out
    }

    fn faces(m: &Mesh) -> impl Iterator<Item = [DVec3; 3]> {
        m.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]].map(|i| Vec3::from_array(m.vertices[i as usize].position).as_dvec3()))
    }

    const TOWER: ([f32; 3], [f32; 3]) = ([-16.0, 0.0, -16.0], [16.0, 40.0, 16.0]);

    #[test]
    fn a_tunnel_leaves_a_closed_block_of_the_right_size() {
        let tower = solid(TOWER.0, TOWER.1);
        let whole = volume(&tower);
        assert!((whole - 40960.0).abs() < 1e-3);
        let o = Opening { at: Vec3::new(2.0, 5.0, 0.0), width: 12.0, height: 8.0, length: 50.0, ..Default::default() };
        let (c, m, walls) = cut(&tower, &o).unwrap();
        assert!((volume(&c) - (whole - 12.0 * 8.0 * 32.0)).abs() < 0.05, "{}", volume(&c));
        assert_eq!(c.surfaces.len(), c.triangles.len());
        assert_eq!(walls.indices.len() / 3, 8, "four plain walls");
        assert!(m.vertices.iter().all(|v| (v.uv0[0] - v.position[0]).abs() < 1e-4), "the picture on the faces stays where it was");
        // Not all the way through: a niche with a back.
        let (c, ..) = cut(&tower, &Opening { at: Vec3::new(2.0, 5.0, 16.0), length: 20.0, ..o }).unwrap();
        assert!((volume(&c) - (whole - 12.0 * 8.0 * 10.0)).abs() < 0.05, "{}", volume(&c));
        // Turned: longer through the block than straight.
        let (c, ..) = cut(&tower, &Opening { at: Vec3::new(0.0, 5.0, 0.0), turn: 20.0, length: 90.0, ..o }).unwrap();
        let through = 32.0 / 20f64.to_radians().cos();
        assert!((volume(&c) - (whole - 12.0 * 8.0 * through)).abs() < 0.1, "{}", volume(&c));
        // From the top down.
        let (c, ..) = cut(&tower, &Opening { at: Vec3::new(0.0, 20.0, 4.0), tilt: 90.0, length: 90.0, ..o }).unwrap();
        assert!((volume(&c) - (whole - 12.0 * 8.0 * 40.0)).abs() < 0.05, "{}", volume(&c));
    }

    #[test]
    fn round_openings_and_two_that_cross() {
        let tower = solid(TOWER.0, TOWER.1);
        let whole = volume(&tower);
        for (form, share) in [(Form::Round, std::f64::consts::FRAC_PI_4), (Form::Arch, (4.0 + std::f64::consts::FRAC_PI_4 * 8.0) / 12.0)] {
            let o = Opening { form, at: Vec3::new(0.0, 6.0, 0.0), width: 16.0, height: 12.0, length: 60.0, ..Default::default() };
            let gone = whole - volume(&cut(&tower, &o).unwrap().0);
            let want = 16.0 * 12.0 * 32.0 * share;
            assert!(gone < want && gone > 0.98 * want, "{form:?}: {gone} of {want}");
        }
        let o = Opening { at: Vec3::new(0.0, 5.0, 0.0), width: 10.0, height: 8.0, length: 50.0, ..Default::default() };
        let once = cut(&tower, &o).unwrap().0;
        let twice = cut(&once, &Opening { turn: 90.0, height: 6.0, ..o }).unwrap().0;
        let want = whole - 32.0 * 80.0 - 32.0 * 60.0 + 10.0 * 10.0 * 6.0;
        assert!((volume(&twice) - want).abs() < 0.1, "{} {want}", volume(&twice));
    }

    #[test]
    fn what_is_seen_and_what_is_hit_are_open_at_the_same_places() {
        let tower = solid(TOWER.0, TOWER.1);
        let mut x = 11u64;
        for form in Form::ALL {
            let o = Opening { form, at: Vec3::new(1.0, 7.0, -3.0), turn: 20.0, tilt: 6.0, width: 11.0, height: 9.0, length: 70.0, gate: None };
            let (c, m, walls) = cut(&tower, &o).unwrap();
            for _ in 0..2000 {
                let mut next = |lo: f64, hi: f64| {
                    x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    lo + (hi - lo) * (x >> 33) as f64 / (1u64 << 31) as f64
                };
                let (from, to) = (DVec3::new(next(-30.0, 30.0), next(1.0, 39.0), -40.0), DVec3::new(next(-30.0, 30.0), next(1.0, 39.0), 40.0));
                let hit = hits(c.triangles.iter().map(|t| t.map(|i| Vec3::from_array(c.positions[i as usize]).as_dvec3())), from, to - from);
                let seen = hits(faces(&m).chain(faces(&walls)), from, to - from);
                assert_eq!(hit.len(), seen.len());
                assert!(hit.iter().zip(&seen).all(|(a, b)| (a.0 - b.0).abs() < 1e-4));
                // In and out in turns, as with a closed block.
                assert!(hit.windows(2).all(|w| (w[1].0 - w[0].0).abs() < 1e-5 || w[0].1 != w[1].1), "{hit:?}");
            }
        }
    }

    #[test]
    fn between_two_walls_nothing_is_put_into_the_way() {
        let mut c = solid([-16.0, 0.0, -10.0], [16.0, 20.0, -9.0]);
        let second = solid([-16.0, 0.0, 9.0], [16.0, 20.0, 10.0]);
        let n = c.positions.len() as u32;
        c.positions.extend(second.positions);
        c.triangles.extend(second.triangles.iter().map(|t| t.map(|i| i + n)));
        c.surfaces.extend(second.surfaces);
        let (_, _, walls) = cut(&c, &Opening { at: Vec3::new(0.0, 2.0, 0.0), ..Default::default() }).unwrap();
        assert!(!walls.vertices.is_empty() && walls.vertices.iter().all(|v| v.position[2].abs() > 8.99), "the lane between them stays free");
    }

    #[test]
    fn beside_the_block_nothing_happens() {
        assert!(cut(&solid(TOWER.0, TOWER.1), &Opening { at: Vec3::new(100.0, 0.0, 0.0), ..Default::default() }).is_none());
    }

    #[test]
    fn openings_are_read_as_they_were_written_and_nothing_else() {
        let block = GameBlock { environment: "Stadium".into(), name: "StadiumTower".into(), variant: 3, ground: true };
        let o = Opening { form: Form::Arch, at: Vec3::new(1.25, 0.1, -7.0), turn: 22.5, tilt: -5.0, width: 9.5, height: 7.0, length: 33.3, gate: None };
        let c = Cut { block, openings: vec![o; 3], ways: Vec::new() };
        assert_eq!(Cut::parse(c.text().as_bytes()), Some(c.clone()));
        let with = |line: &str| Cut::parse(format!("{}\n{line}", c.text()).as_bytes());
        assert!(with(&o.to_string()).is_some());
        for bad in ["", "square", "square 0 0 0 0 0 1 1", "square 0 0 0 0 0 1 1 1 1", "square 0 0 0 0 0 NaN 1 1", "square 0 0 0 0 0 0.1 1 1", "square 0 0 0 0 0 1e9 1 1", "square 1e9 0 0 0 0 1 1 1", "square 01 0 0 0 0 1 1 1", "square inf 0 0 0 0 1 1 1", "square 0 0 0 0 91 1 1 1"] {
            assert!(with(bad).is_none(), "{bad}");
        }
        assert!(Cut::parse(Cut { openings: vec![], ..c.clone() }.text().as_bytes()).is_none());
        assert!(Cut::parse(Cut { openings: vec![o; MAX_OPENINGS + 1], ..c }.text().as_bytes()).is_none());
        let wild = Opening { at: Vec3::splat(f32::NAN), turn: f32::INFINITY, tilt: 1e9, width: -5.0, height: f32::NAN, length: 1e9, ..o }.cleaned();
        assert!(wild.fits(), "{wild:?}");
    }
}
