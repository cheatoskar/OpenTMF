//! What moves in a gate, as one sees it: steel with chamfered edges, pale plates with bolts and slots on it, a striped band
//! where it closes. Everything is made of convex faces, so that a part can be cut to the opening it moves in.

use glam::{Vec2, Vec3};
use tmf_modes::machines::{BLADES, Door, HINGE, blade_angle};
use tmf_scene::{Mesh, Vertex};

use super::machines::{BLACK, DARK, GREY, LEAF, LIGHT, ORANGE, PLATE_SIZE, SLAT, STEEL};

/// Where the paint is gone.
const WORN: [f32; 3] = [1.0, 0.98, 0.95];
/// Of a chamfer (m).
const CHAMFER: f32 = 0.05;
/// How far a plate stands out (m).
const HIGH: f32 = 0.03;
/// Width of the striped band and of one stripe on it (m).
const BAND: f32 = 0.34;
const STRIPE: f32 = 0.55;

#[derive(Clone, Copy)]
struct Corner {
    at: Vec3,
    uv: Vec2,
    rgb: Vec3,
}

impl Corner {
    fn lerp(&self, o: &Corner, t: f32) -> Corner {
        Corner { at: self.at.lerp(o.at, t), uv: self.uv.lerp(o.uv, t), rgb: self.rgb.lerp(o.rgb, t) }
    }
}

#[derive(Clone)]
struct Face {
    corners: Vec<Corner>,
    normal: Vec3,
}

/// The side of a line to keep: `normal · p >= at`.
#[derive(Clone, Copy)]
struct Line {
    normal: Vec2,
    at: f32,
}

impl Line {
    fn deep(&self, p: Vec3) -> f32 {
        self.normal.dot(p.truncate()) - self.at
    }

    fn turned(self) -> Line {
        Line { normal: -self.normal, at: -self.at }
    }
}

/// The lines around a convex polygon, counterclockwise.
fn lines(area: &[Vec2]) -> Vec<Line> {
    let edge = |i: usize| (area[i], area[(i + 1) % area.len()]);
    (0..area.len()).map(edge).filter(|(a, b)| a.distance(*b) > 1e-5).map(|(a, b)| {
        let normal = (b - a).normalize().perp();
        Line { normal, at: normal.dot(a) }
    }).collect()
}

fn cut(corners: &[Corner], line: Line) -> Vec<Corner> {
    if corners.iter().all(|c| line.deep(c.at) >= 0.0) {
        return corners.to_vec();
    }
    let mut out = Vec::new();
    for (i, p) in corners.iter().enumerate() {
        let q = &corners[(i + 1) % corners.len()];
        let (dp, dq) = (line.deep(p.at), line.deep(q.at));
        if dp >= 0.0 {
            out.push(*p);
        }
        if (dp >= 0.0) != (dq >= 0.0) {
            out.push(p.lerp(q, dp / (dp - dq)));
        }
    }
    out
}

/// Moves every edge of a convex polygon (counterclockwise) inwards.
fn inset(polygon: &[Vec2], by: f32) -> Vec<Vec2> {
    let n = polygon.len();
    (0..n).map(|i| {
        let (before, p, next) = (polygon[(i + n - 1) % n], polygon[i], polygon[(i + 1) % n]);
        let (a, b) = ((p - before).normalize().perp(), (next - p).normalize().perp());
        p + (a + b) * (by / (1.0 + a.dot(b)))
    }).collect()
}

/// Across, up and along the way through the gate, 0 along being its front.
#[derive(Clone, Default)]
pub(super) struct Sheet(Vec<Face>);

impl Sheet {
    fn face(&mut self, corners: &[Vec3], normal: Vec3, rgb: [f32; 3]) {
        let flat = |p: &Vec3| if normal.x.abs() > 0.8 { Vec2::new(p.z, p.y) } else if normal.y.abs() > 0.8 { Vec2::new(p.x, p.z) } else { p.truncate() };
        self.0.push(Face { corners: corners.iter().map(|p| Corner { at: *p, uv: flat(p) / PLATE_SIZE, rgb: rgb.into() }).collect(), normal: normal.normalize() });
    }

    fn flat(&mut self, polygon: &[Vec2], z: f32, rgb: [f32; 3]) {
        let all: Vec<Vec3> = polygon.iter().map(|p| p.extend(z)).collect();
        self.face(&all, Vec3::Z, rgb);
    }

    /// A plate on the front with chamfers all around it.
    pub(super) fn plate(&mut self, polygon: &[Vec2], z: f32, rgb: [f32; 3]) {
        let top = inset(polygon, CHAMFER);
        for i in 0..polygon.len() {
            let j = (i + 1) % polygon.len();
            let out = -(polygon[j] - polygon[i]).normalize().perp();
            self.face(&[polygon[i].extend(z), polygon[j].extend(z), top[j].extend(z + HIGH), top[i].extend(z + HIGH)], out.extend(1.0), rgb.map(|v| 0.9 * v));
        }
        self.flat(&top, z + HIGH, rgb);
    }

    pub(super) fn bolt(&mut self, at: Vec2, z: f32) {
        let round = |size: f32| -> Vec<Vec2> { (0..6).map(|k| at + Vec2::from_angle(std::f32::consts::FRAC_PI_3 * k as f32) * size).collect() };
        self.flat(&round(0.085), z + 0.004, BLACK);
        self.flat(&round(0.055), z + 0.012, WORN);
    }

    /// Dark, with the light on its lower edge.
    fn slot(&mut self, a: Vec2, b: Vec2, wide: f32, z: f32) {
        let up = (b - a).normalize().perp() * (0.5 * wide);
        self.flat(&[a - up, b - up, b + up, a + up], z + 0.004, BLACK);
        self.flat(&[a - up * 1.5, b - up * 1.5, b - up, a - up], z + 0.004, WORN);
    }

    /// Slanted stripes between two seams, on the rectangle from `a` along `u` and `v`.
    fn band(&mut self, a: Vec2, u: Vec2, v: Vec2, z: f32) {
        let (long, wide) = (u.length(), v.length());
        let area = lines(&[Vec2::ZERO, Vec2::new(long, 0.0), Vec2::new(long, wide), Vec2::new(0.0, wide)]);
        let mut put = |corners: [Vec2; 4], lift: f32, rgb| {
            let mut c = corners.map(|p| Corner { at: p.extend(0.0), uv: Vec2::ZERO, rgb: Vec3::ZERO }).to_vec();
            area.iter().for_each(|l| c = cut(&c, *l));
            let there: Vec<Vec2> = c.iter().map(|c| a + u * (c.at.x / long) + v * (c.at.y / wide)).collect();
            if there.len() > 2 {
                self.flat(&there, z + lift, rgb);
            }
        };
        for i in 0..((long + wide) / STRIPE).ceil() as i32 {
            let x = i as f32 * STRIPE;
            put([Vec2::new(x - wide, 0.0), Vec2::new(x - wide + STRIPE, 0.0), Vec2::new(x + STRIPE, wide), Vec2::new(x, wide)], 0.002, if i % 2 == 0 { ORANGE } else { BLACK });
        }
        for y in [0.0, wide - 0.03] {
            put([Vec2::new(0.0, y), Vec2::new(long, y), Vec2::new(long, y + 0.03), Vec2::new(0.0, y + 0.03)], 0.004, DARK);
        }
    }

    /// The same on the other side, as deep behind the middle as this is before it.
    pub(super) fn both(mut self) -> Sheet {
        let back: Vec<Face> = self.0.iter().map(|f| Face {
            corners: f.corners.iter().map(|c| Corner { at: c.at * Vec3::new(1.0, 1.0, -1.0), ..*c }).collect(),
            normal: f.normal * Vec3::new(1.0, 1.0, -1.0),
        }).collect();
        self.0.extend(back);
        self
    }

    /// Adds it to a mesh, turned and moved, as far as it is within the lines. `shade`: what lies close behind this line is
    /// in the shadow of what covers it from there on.
    fn put(&self, out: &mut Mesh, turn: Vec2, from: Vec2, keep: &[Line], shade: Option<(Line, f32)>) {
        for f in &self.0 {
            let mut c: Vec<Corner> = f.corners.iter().map(|c| Corner { at: (from + turn.rotate(c.at.truncate())).extend(c.at.z), ..*c }).collect();
            for l in keep {
                c = cut(&c, *l);
            }
            let normal = turn.rotate(f.normal.truncate()).extend(f.normal.z);
            match shade {
                None => add(out, &c, normal),
                Some((line, wide)) => {
                    let edge = Line { at: line.at + wide, ..line };
                    add(out, &cut(&c, edge), normal);
                    let mut near = cut(&c, edge.turned());
                    near.iter_mut().for_each(|c| c.rgb *= 0.35 + 0.65 * (line.deep(c.at) / wide).clamp(0.0, 1.0));
                    add(out, &near, normal);
                }
            }
        }
    }

    pub(super) fn add_to(&self, out: &mut Mesh, at: Vec2) {
        self.put(out, Vec2::X, at, &[], None);
    }

    pub(super) fn mesh(&self) -> Mesh {
        let mut out = Mesh::default();
        self.add_to(&mut out, Vec2::ZERO);
        out
    }

    /// Moved to `at` (`flip`: turned about its left side), and only what is in the opening.
    pub(super) fn cut_to(&self, out: &mut Mesh, at: Vec2, flip: bool, area: &[Vec2]) {
        let side = |v: Vec3| if flip { v * Vec3::new(-1.0, 1.0, 1.0) } else { v };
        let turned = Sheet(self.0.iter().map(|f| Face { corners: f.corners.iter().map(|c| Corner { at: side(c.at), ..*c }).collect(), normal: side(f.normal) }).collect());
        turned.put(out, Vec2::X, at, &lines(area), None);
    }
}

fn add(out: &mut Mesh, corners: &[Corner], normal: Vec3) {
    // A cut can leave less than a triangle.
    let span = corners.iter().skip(1).zip(corners.iter().skip(2)).map(|(b, c)| (b.at - corners[0].at).cross(c.at - corners[0].at));
    let area = span.fold(Vec3::ZERO, |a, b| a + b);
    if area.length() < 1e-6 {
        return;
    }
    let base = out.vertices.len() as u32;
    out.vertices.extend(corners.iter().map(|c| Vertex { position: c.at.to_array(), normal: normal.to_array(), color: c.rgb.extend(1.0).to_array(), uv0: c.uv.to_array() }));
    for i in 1..corners.len() as u32 - 1 {
        out.indices.extend(if area.dot(normal) < 0.0 { [base, base + i + 1, base + i] } else { [base, base + i, base + i + 1] });
    }
}

fn rectangle(lo: Vec2, hi: Vec2) -> [Vec2; 4] {
    [lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)]
}

/// Plates in rows and columns with bolts in their corners; every second row has slots.
fn plates(s: &mut Sheet, lo: Vec2, hi: Vec2, z: f32) {
    let size = hi - lo;
    if size.min_element() < 0.5 {
        return;
    }
    let count = |long: f32, each: f32| (long / each).round().max(1.0) as usize;
    let (columns, rows) = (count(size.x, 3.4), count(size.y, 2.4));
    let each = size / Vec2::new(columns as f32, rows as f32);
    for (x, y) in (0..columns).flat_map(|x| (0..rows).map(move |y| (x, y))) {
        let a = lo + each * Vec2::new(x as f32, y as f32) + 0.05;
        let b = a + each - 0.1;
        let slots = y % 2 == 1;
        s.plate(&rectangle(a, b), z, if slots { GREY } else { LIGHT });
        let front = z + HIGH;
        for c in [Vec2::new(a.x, a.y), Vec2::new(b.x, a.y), Vec2::new(a.x, b.y), Vec2::new(b.x, b.y)] {
            s.bolt(c + ((a + b) * 0.5 - c).signum() * 0.24, front);
        }
        if slots && b.x - a.x > 1.6 {
            let middle = 0.5 * (a.y + b.y);
            for k in -1..=1 {
                let y = middle + 0.26 * k as f32;
                s.slot(Vec2::new(a.x + 0.5, y), Vec2::new(b.x - 0.5, y), 0.1, front);
            }
        }
    }
}

/// The largest area with plates, bolts and stripes of their usual size (m²).
const USUAL: f32 = 144.0;

/// By how much the plates and bolts of something so large are larger than usual: they stay as many.
pub(super) fn growth(w: f32, h: f32) -> f32 {
    if w * h > 1.01 * USUAL { (w * h / USUAL).sqrt() } else { 1.0 }
}

/// A mesh made smaller, back at its size. Its depth is the right one already.
pub(super) fn grown(mut m: Mesh, by: f32) -> Mesh {
    for v in &mut m.vertices {
        (v.position[0], v.position[1]) = (v.position[0] * by, v.position[1] * by);
    }
    m
}

/// A leaf and a shutter without anything on them, for tracks with more gates than there is room for.
pub(super) fn plain(w: f32, h: f32, edge: Vec2) -> Sheet {
    let mut s = Sheet::default();
    s.flat(&rectangle(Vec2::ZERO, Vec2::new(w, h)), LEAF, GREY);
    let band = if edge.x > 0.0 { Vec2::new(BAND.min(w), h) } else { Vec2::new(w, BAND.min(h)) };
    s.flat(&rectangle(Vec2::ZERO, band), LEAF + 0.01, ORANGE);
    let mut s = s.both();
    let to = Vec2::new(w, h) * edge.perp().abs();
    s.face(&[Vec3::new(0.0, 0.0, -LEAF), Vec3::new(0.0, 0.0, LEAF), to.extend(LEAF), to.extend(-LEAF)], -edge.extend(0.0), DARK);
    s
}

/// One leaf of a sliding gate, from its left side. `edge`: that side meets the other leaf.
pub(super) fn leaf(w: f32, h: f32, edge: bool) -> Sheet {
    let mut s = Sheet::default();
    let (z, low) = (LEAF, -0.3);
    s.flat(&rectangle(Vec2::new(CHAMFER, low), Vec2::new(w, h)), z, STEEL);
    s.face(&[Vec3::new(0.0, low, z - CHAMFER), Vec3::new(CHAMFER, low, z), Vec3::new(CHAMFER, h, z), Vec3::new(0.0, h, z - CHAMFER)], Vec3::new(-1.0, 0.0, 1.0), if edge { WORN } else { GREY });
    let from = if edge { CHAMFER + 0.03 + BAND } else { CHAMFER };
    if edge {
        s.band(Vec2::new(from, 0.0), Vec2::Y * h, Vec2::NEG_X * BAND, z);
    }
    plates(&mut s, Vec2::new(from + 0.05, 0.1), Vec2::new(w - 0.05, h - 0.08), z);
    let mut s = s.both();
    let deep = z - CHAMFER;
    s.face(&[Vec3::new(0.0, low, -deep), Vec3::new(0.0, low, deep), Vec3::new(0.0, h, deep), Vec3::new(0.0, h, -deep)], Vec3::NEG_X, DARK);
    s.face(&[Vec3::new(w, low, -z), Vec3::new(w, low, z), Vec3::new(w, h, z), Vec3::new(w, h, -z)], Vec3::X, DARK);
    s
}

/// One slat of a shutter, `w` to either side, `SLAT` high.
pub(super) fn slat(w: f32) -> Sheet {
    let mut s = Sheet::default();
    let (z, joint, bend) = (LEAF, 0.05, 0.10);
    let strip = |s: &mut Sheet, y: [f32; 2], z: [f32; 2], normal: Vec3, rgb| {
        s.face(&[Vec3::new(-w, y[0], z[0]), Vec3::new(w, y[0], z[0]), Vec3::new(w, y[1], z[1]), Vec3::new(-w, y[1], z[1])], normal, rgb);
    };
    strip(&mut s, [0.0, joint], [z - 0.05; 2], Vec3::Z, BLACK);
    strip(&mut s, [joint, joint + bend], [z - 0.05, z + 0.02], Vec3::new(0.0, -0.7, 1.0), GREY);
    strip(&mut s, [joint + bend, SLAT - bend], [z + 0.02; 2], Vec3::Z, LIGHT);
    strip(&mut s, [SLAT - bend, SLAT], [z + 0.02, z - 0.05], Vec3::new(0.0, 0.7, 1.0), WORN);
    // A strap about every 3 m holds the slats together.
    let n = (2.0 * w / 3.0).round().max(1.0) as i32;
    for i in 0..=n {
        let x = (-w + 0.22) + (2.0 * w - 0.44) * i as f32 / n as f32;
        s.flat(&rectangle(Vec2::new(x - 0.16, joint), Vec2::new(x + 0.16, SLAT)), z + 0.025, STEEL);
        s.bolt(Vec2::new(x, 0.5 * (joint + SLAT)), z + 0.025);
    }
    s.both()
}

/// How high the bar under the slats is.
pub(super) const BAR: f32 = 0.36;

pub(super) fn bar(w: f32) -> Sheet {
    let mut s = Sheet::default();
    let (z, c) = (0.16, 0.04);
    let strip = |s: &mut Sheet, y: [f32; 2], z: [f32; 2], normal: Vec3, rgb| {
        s.face(&[Vec3::new(-w, y[0], z[0]), Vec3::new(w, y[0], z[0]), Vec3::new(w, y[1], z[1]), Vec3::new(-w, y[1], z[1])], normal, rgb);
    };
    strip(&mut s, [0.0, c], [z - c, z], Vec3::new(0.0, -1.0, 1.0), WORN);
    strip(&mut s, [c, BAR - c], [z; 2], Vec3::Z, STEEL);
    strip(&mut s, [BAR - c, BAR], [z, z - c], Vec3::new(0.0, 1.0, 1.0), WORN);
    s.band(Vec2::new(-w, c), Vec2::X * (2.0 * w), Vec2::Y * (BAR - 2.0 * c), z);
    let mut s = s.both();
    let deep = z - c;
    for (y, n) in [(0.0, Vec3::NEG_Y), (BAR, Vec3::Y)] {
        s.face(&[Vec3::new(-w, y, -deep), Vec3::new(w, y, -deep), Vec3::new(w, y, deep), Vec3::new(-w, y, deep)], n, DARK);
    }
    s
}

/// A pressure plate lying on the road: the steel, and what of it shines in the colour of its channel, a line around the
/// middle and a bar for each car it asks for. Cars roll over it, so it is as flat as it can be.
pub(super) fn pressure(w: f32, d: f32, cars: u8) -> [Mesh; 2] {
    let by = growth(w, d);
    if by > 1.0 {
        return pressure(w / by, d / by, cars).map(|mut m| {
            m.vertices.iter_mut().for_each(|v| (v.position[0], v.position[2]) = (v.position[0] * by, v.position[2] * by));
            m
        });
    }
    let half = Vec2::new(0.5 * w, 0.5 * d);
    let rim = (0.13 * w.min(d)).min(0.5);
    let (mut s, mut light) = (Sheet::default(), Sheet::default());
    let base = 0.01;
    s.plate(&rectangle(-half, half), base, STEEL);
    let on = base + HIGH;
    let (outer, inner) = (half - 0.06, half - rim);
    for side in [-1.0f32, 1.0] {
        let mut bar = |a: Vec2, b: Vec2| {
            let (lo, hi) = (a.min(b), a.max(b));
            s.plate(&rectangle(lo, hi), on, LIGHT);
            let (middle, reach) = (0.5 * (lo + hi), 0.5 * (hi - lo) - 0.5 * (rim - 0.06));
            let n = (2.0 * reach.max_element() / 2.0).round().max(1.0) as i32;
            for i in 0..=n {
                s.bolt(middle + reach.max(Vec2::ZERO) * (2.0 * i as f32 / n as f32 - 1.0), on + HIGH);
            }
        };
        bar(Vec2::new(-outer.x, side * outer.y), Vec2::new(outer.x, side * inner.y));
        bar(Vec2::new(side * outer.x, -inner.y + 0.02), Vec2::new(side * inner.x, inner.y - 0.02));
    }
    let line = (0.35 * rim).min(0.16);
    let (from, to) = (inner - 0.05, inner - 0.05 - line);
    s.flat(&rectangle(-inner, inner), on + 0.002, BLACK);
    for side in [-1.0f32, 1.0] {
        for [a, b] in [[Vec2::new(-from.x, side * from.y), Vec2::new(from.x, side * to.y)], [Vec2::new(side * from.x, -to.y), Vec2::new(side * to.x, to.y)]] {
            light.flat(&rectangle(a.min(b), a.max(b)), on + 0.012, [1.0; 3]);
        }
    }
    plates(&mut s, -to + 0.02, to - 0.02, on);
    let step = 2.0 * to.x / f32::from(cars.max(1));
    for i in 0..cars.max(1) {
        let at = Vec2::new((f32::from(i) + 0.5) * step - to.x, 0.0);
        let size = Vec2::new((0.2 * step).min(0.16), 0.36 * d * 0.5);
        s.flat(&rectangle(at - size - 0.06, at + size + 0.06), on + HIGH + 0.014, BLACK);
        light.flat(&rectangle(at - size, at + size), on + HIGH + 0.022, [1.0; 3]);
    }
    [s, light].map(|s| {
        let mut m = s.mesh();
        for v in &mut m.vertices {
            for p in [&mut v.position, &mut v.normal] {
                *p = [p[0], p[2], -p[1]];
            }
        }
        m
    })
}

/// Half as thick as a blade is at its edge, and how much thinner it gets over the length of a blade.
const THICK: f32 = 0.27;
const THIN: f32 = 0.24;

/// One blade of an iris: the hinge at the origin, the edge along -X, the rest below it. `long`: from the hinge to the middle
/// of the gate. It has no end; the opening and the next blade cut it.
fn blade(long: f32, fine: bool) -> Sheet {
    let mut s = Sheet::default();
    let (left, right, low) = (-1.6 * long, 0.4 * long, -1.7 * long);
    let steps = [CHAMFER, CHAMFER + 0.03, CHAMFER + 0.03 + BAND];
    let row = |y: [f32; 2]| rectangle(Vec2::new(left, -y[1]), Vec2::new(right, -y[0]));
    s.face(&[Vec3::new(left, 0.0, -CHAMFER), Vec3::new(left, -CHAMFER, 0.0), Vec3::new(right, -CHAMFER, 0.0), Vec3::new(right, 0.0, -CHAMFER)], Vec3::new(0.0, 1.0, 1.0), WORN);
    s.flat(&row([steps[0], steps[1]]), 0.0, DARK);
    s.flat(&rectangle(Vec2::new(left, low), Vec2::new(right, -steps[1])), 0.0, STEEL);
    if fine {
        plates_of_a_blade(&mut s, long, right, steps[2]);
    }
    // It leans behind the next blade. The light shows that more than it is.
    for f in &mut s.0 {
        f.corners.iter_mut().for_each(|c| c.at.z += THICK + THIN * (c.at.y / long).max(-1.05));
        f.normal = (f.normal - Vec3::Y * 0.22).normalize();
    }
    let mut s = s.both();
    let deep = THICK - CHAMFER;
    s.face(&[Vec3::new(left, 0.0, -deep), Vec3::new(right, 0.0, -deep), Vec3::new(right, 0.0, deep), Vec3::new(left, 0.0, deep)], Vec3::Y, STEEL);
    s
}

/// `edge`: where the band ends that begins `BAND` before it.
fn plates_of_a_blade(s: &mut Sheet, long: f32, right: f32, edge: f32) {
    let at = |x: f32, y: f32| Vec2::new(x * long, y * long);
    // The band ends before the tip, so that the middle of a shut gate is plain steel.
    let tip = -0.80 * long;
    s.band(Vec2::new(tip, -edge), Vec2::X * (right - tip), Vec2::Y * BAND, 0.0);
    // The inner and the outer plate, clear of the blade that lies over them in a shut gate.
    let y = -(edge + 0.12) / long;
    let inner = [at(-0.575, y - 0.175), at(-0.575, y), at(-0.90 - y, y)];
    let outer = [at(-0.545, y), at(-0.545, -0.355), at(-0.40, -0.49), at(-0.24, -0.36), at(-0.17, y)];
    for (polygon, rgb) in [(&inner[..], GREY), (&outer[..], LIGHT)] {
        s.plate(polygon, 0.0, rgb);
        let middle = polygon.iter().sum::<Vec2>() / polygon.len() as f32;
        for p in polygon {
            s.bolt(p.lerp(middle, (0.36 / p.distance(middle)).min(0.45)), HIGH);
        }
    }
    for k in 0..3 {
        let y = y - 0.085 - 0.03 * k as f32;
        s.slot(at(-0.47, y), at(-0.27, y), 0.012 * long, HIGH);
    }
}

/// All blades of an iris around the height `y`, `open` from 0 to 1, as far as they are in `area` around the middle. Each
/// ends where the edge of the next one lies over it, so that they meet in the middle. `fine`: with plates and shadows.
pub(super) fn blades(y: f32, r: f32, open: f32, area: &[Vec2], fine: bool) -> Mesh {
    let long = HINGE * r;
    let (one, around) = (blade(long, fine), lines(area));
    let turned = Door::turned(1.0 - open) as f32;
    let edge = |i: usize| {
        let a = blade_angle(i % BLADES) as f32;
        let normal = Vec2::from_angle(a + turned).rotate(Vec2::NEG_Y);
        Line { normal, at: normal.dot(Vec2::from_angle(a) * long) }
    };
    let mut out = Mesh::default();
    for i in 0..BLADES {
        let a = blade_angle(i) as f32;
        let over = edge(i + BLADES - 1).turned();
        let mut keep = vec![over];
        keep.extend(&around);
        one.put(&mut out, Vec2::from_angle(a + turned), Vec2::from_angle(a) * long, &keep, fine.then_some((over, 0.07 * long)));
    }
    out.vertices.iter_mut().for_each(|v| v.position[1] += y);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn circle(r: f32) -> Vec<Vec2> {
        (0..32).map(|i| Vec2::from_angle(std::f32::consts::TAU * i as f32 / 32.0) * r).collect()
    }

    /// Shut, the blades reach exactly to the middle, none beyond it, and none lies twice.
    #[test]
    fn the_blades_of_a_shut_iris_meet_in_the_middle() {
        let m = blades(0.0, 6.0, 0.0, &circle(6.0), true);
        let (mut front, mut near) = (0.0, f32::MAX);
        for t in m.indices.chunks_exact(3) {
            let v = [0, 1, 2].map(|i| &m.vertices[t[i] as usize]);
            let [a, b, c] = v.map(|v| Vec3::from_array(v.position));
            near = [a, b, c].iter().fold(near, |n, p| n.min(p.truncate().length()));
            // Steel, chamfer and seam are the ground of a blade; plates and paint lie on it.
            let on_it = [a, b, c].iter().any(|p| p.z.is_nan());
            if v[0].normal[2] > 0.0 && !on_it {
                front += 0.5 * (b - a).truncate().perp_dot((c - a).truncate()).abs();
            }
        }
        assert!(near < 1e-3, "{near}");
        let whole = 0.5 * 32.0 * 36.0 * (std::f32::consts::TAU / 32.0).sin();
        assert!(front > whole && front < 1.9 * whole, "{front} of {whole}");
        assert!(m.vertices.iter().all(|v| v.position[2].abs() < THICK + 0.05));
    }

    #[test]
    fn a_part_is_cut_to_its_opening() {
        let area = circle(3.0);
        for s in [leaf(4.0, 8.0, true), slat(5.0), bar(5.0)] {
            let mut m = Mesh::default();
            s.cut_to(&mut m, Vec2::new(-0.5, 0.0), false, &area);
            assert!(!m.indices.is_empty() && m.vertices.iter().all(|v| Vec2::new(v.position[0], v.position[1]).length() < 3.001));
            assert!(m.vertices.len() < s.mesh().vertices.len() * 2);
        }
    }

    /// It lies within its area, low enough to roll over, and shows how many cars it wants.
    #[test]
    fn a_pressure_plate_is_flat_and_faces_up() {
        for (w, d, cars) in [(10.0, 6.0, 1u8), (3.0, 3.0, 2), (16.0, 12.0, 4)] {
            let [steel, light] = pressure(w, d, cars);
            for v in steel.vertices.iter().chain(&light.vertices) {
                assert!(v.position[0].abs() <= 0.5 * w + 1e-4 && v.position[2].abs() <= 0.5 * d + 1e-4 && (0.0..0.1).contains(&v.position[1]));
                assert!(v.normal[1] > 0.5);
            }
            assert_eq!(light.indices.len(), 6 * (4 + usize::from(cars)));
            let up = |m: &Mesh| m.indices.chunks_exact(3).all(|t| {
                let [a, b, c] = [0, 1, 2].map(|i| Vec3::from_array(m.vertices[t[i] as usize].position));
                (b - a).cross(c - a).y > 0.0
            });
            assert!(up(&steel) && up(&light));
        }
    }

    #[test]
    fn plates_have_their_bolts_on_them() {
        let mut s = Sheet::default();
        s.plate(&rectangle(Vec2::ZERO, Vec2::new(2.0, 1.0)), 0.1, LIGHT);
        let m = s.mesh();
        let front = m.vertices.iter().filter(|v| v.normal[2] > 0.99).map(|v| (v.position[0], v.position[2]));
        assert!(front.clone().count() == 4 && front.clone().all(|(x, z)| (x > 0.04 && x < 1.96) && (z - 0.13).abs() < 1e-5));
    }
}
