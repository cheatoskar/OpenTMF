//! The built-in race circuit "Quarzring": invented for this experiment, no real circuit's layout or name.
//!
//! A closed polygon with rounded corners gives the centre line; a cross-section from the left to the right skirt is
//! pulled along it. About 4 km: start straight with pit lane, chicane, fast bends with banking, hairpin, kerbs, gravel
//! traps and a wall on both sides all the way round.

use glam::Vec3;
use tmf_modes::objects::{Course, Object};

use crate::model::{ImageData, Model, ModelMaterial, Part};
use crate::settings::{Gate, Place, Rule, Settings, Target};
use crate::surface::{Surface, Treatment};

const NAME: &str = "Quarzring";
pub const LAPS: u32 = 3;
pub const ROAD_HALF: f32 = 8.0;
/// Inner faces of the walls.
pub const WALL_AT: f32 = 18.0;
const WALL_TOP: f32 = 18.4;
const WALL_HEIGHT: f32 = 1.2;
const KERB: f32 = 1.2;
const KERB_HEIGHT: f32 = 0.05;
const PAINT: f32 = 0.2;
const STEP: f32 = 3.0;
const BANK_BLEND: f32 = 60.0;
/// Kerbs start before and end after the bend; gravel ends later.
const KERB_LEAD: f32 = 12.0;
const GRAVEL_TAIL: f32 = 40.0;
/// Start line and pit lane on the start straight (z = 100, driven towards +X).
const LINE_X: f32 = 320.0;
const START_X: f32 = 296.0;
const PIT_X: (f32, f32) = (230.0, 880.0);
const PIT_WALL_X: (f32, f32) = (270.0, 830.0);
const CHECKPOINTS: usize = 8;
/// Rows of item boxes per lap, for the game mode with items.
const ITEM_ROWS: usize = 5;

/// x, z, radius, height, banking in degrees.
const CORNERS: [[f32; 5]; 15] = [
    [60.0, 100.0, 62.0, 2.0, 0.0],
    [1010.0, 100.0, 34.0, 2.0, 0.0],
    [1052.0, 172.0, 34.0, 2.0, 0.0],
    [1290.0, 172.0, 95.0, 3.0, 5.0],
    [1290.0, 520.0, 90.0, 6.0, 8.0],
    [1000.0, 560.0, 120.0, 8.0, 0.0],
    [930.0, 390.0, 45.0, 8.0, 0.0],
    [740.0, 330.0, 70.0, 6.0, 0.0],
    [640.0, 560.0, 30.0, 4.0, 0.0],
    [560.0, 790.0, 28.0, 3.0, 0.0],
    [505.0, 790.0, 28.0, 3.0, 0.0],
    [450.0, 420.0, 70.0, 4.0, 0.0],
    [300.0, 330.0, 60.0, 5.0, 0.0],
    [220.0, 560.0, 75.0, 4.0, 6.0],
    [40.0, 520.0, 70.0, 3.0, 0.0],
];

/// Materials by index; the names are what the rules of [`settings`] match.
const MATERIALS: [&str; 11] = [
    "asphalt_track",
    "paint_edge",
    "kerb",
    "grass",
    "gravel_trap",
    "asphalt_pit_lane",
    "barrier",
    "pit_wall",
    "line_checker",
    "gantry",
    "stand",
];
const TRACK: usize = 0;
const EDGE: usize = 1;
const KERBS: usize = 2;
const GRASS: usize = 3;
const GRAVEL: usize = 4;
const PIT_LANE: usize = 5;
const BARRIER: usize = 6;
const PIT_WALL: usize = 7;
const CHECKER: usize = 8;
const GANTRY: usize = 9;
const STAND: usize = 10;
/// Metres one texture covers.
const TILE: [f32; 11] = [8.0, 2.0, 2.0, 8.0, 4.0, 8.0, 4.0, 4.0, 2.0, 4.0, 4.0];

/// One point of the centre line.
#[derive(Clone, Copy, Debug)]
pub struct Station {
    pub at: Vec3,
    /// Horizontal unit vector.
    pub forward: Vec3,
    /// Way from the first station.
    pub way: f32,
    /// Rise per metre to the left (banked right-hand bends are positive).
    pub bank: f32,
    kerb: bool,
    /// Outer side of the bend: -1 left, 1 right, 0 none.
    gravel: i8,
}

impl Station {
    /// `u` metres to the right of the centre line, on the plane of the road.
    pub fn point(&self, u: f32) -> Vec3 {
        self.at + self.right() * u - Vec3::Y * self.bank * u
    }

    fn right(&self) -> Vec3 {
        Vec3::new(-self.forward.z, 0.0, self.forward.x)
    }

    fn on_start_straight(&self) -> bool {
        self.forward.x > 0.999 && (self.at.z - 100.0).abs() < 1.0
    }
}

struct Bend {
    /// Signed, right-hand bends positive.
    turn: f32,
    radius: f32,
    entry: Vec3,
    into: Vec3,
    exit: Vec3,
    out: Vec3,
    height: f32,
    bank: f32,
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn bends() -> Vec<Bend> {
    let n = CORNERS.len();
    let at = |i: usize| Vec3::new(CORNERS[i % n][0], 0.0, CORNERS[i % n][1]);
    (0..n)
        .map(|i| {
            let [_, _, radius, height, bank] = CORNERS[i];
            let into = (at(i) - at(i + n - 1)).normalize();
            let out = (at(i + 1) - at(i)).normalize();
            let turn = (into.x * out.z - into.z * out.x).atan2(into.dot(out));
            let tangent = radius * (turn.abs() * 0.5).tan();
            Bend {
                turn,
                radius,
                entry: at(i) - into * tangent,
                into,
                exit: at(i) + out * tangent,
                out,
                height,
                bank: bank.to_radians().tan() * turn.signum(),
            }
        })
        .collect()
}

/// Centre line, about every 3 m; the last station is one step before the first. Also the length of the lap.
pub fn centre_line() -> (Vec<Station>, f32) {
    let bends = bends();
    let mut out: Vec<Station> = Vec::new();
    let mut way = 0.0;
    for (i, b) in bends.iter().enumerate() {
        let next = &bends[(i + 1) % bends.len()];
        let outer = if b.turn.abs() > 0.3 { -b.turn.signum() as i8 } else { 0 };
        let arc = b.radius * b.turn.abs();
        let steps = (arc / STEP).ceil().max(1.0) as usize;
        let to_centre = Vec3::new(-b.into.z, 0.0, b.into.x) * b.turn.signum();
        for k in 0..steps {
            let a = b.turn.abs() * k as f32 / steps as f32;
            let at = b.entry + to_centre * b.radius * (1.0 - a.cos()) + b.into * b.radius * a.sin();
            out.push(Station {
                at: at + Vec3::Y * b.height,
                forward: (b.into * a.cos() + to_centre * a.sin()).normalize(),
                way: way + arc * k as f32 / steps as f32,
                bank: b.bank,
                kerb: outer != 0,
                gravel: outer,
            });
        }
        way += arc;
        let length = b.exit.distance(next.entry);
        let steps = (length / STEP).ceil().max(1.0) as usize;
        let blend = BANK_BLEND.min(length * 0.5);
        for k in 0..steps {
            let done = length * k as f32 / steps as f32;
            let left = length - done;
            let bank = b.bank * smooth(1.0 - done / blend) + next.bank * smooth(1.0 - left / blend);
            out.push(Station {
                at: b.exit + b.out * done + Vec3::Y * (b.height + (next.height - b.height) * smooth(done / length)),
                forward: b.out,
                way: way + done,
                bank,
                kerb: (outer != 0 && done < KERB_LEAD) || (next.turn.abs() > 0.3 && left < KERB_LEAD),
                gravel: if done < GRAVEL_TAIL { outer } else { 0 },
            });
        }
        way += length;
    }
    (out, way)
}

#[derive(Default)]
struct Builder {
    parts: Vec<Part>,
}

impl Builder {
    fn new() -> Builder {
        let parts = MATERIALS.iter().enumerate().map(|(material, m)| Part {
            node: (*m).into(),
            mesh: (*m).into(),
            material,
            ..Default::default()
        });
        Builder { parts: parts.collect() }
    }

    /// Front side: `corners` counter-clockwise.
    fn quad(&mut self, material: usize, corners: [Vec3; 4], normals: [Vec3; 4], uvs: [[f32; 2]; 4]) {
        let p = &mut self.parts[material];
        let n = p.positions.len() as u32;
        p.positions.extend(corners.map(|c| c.to_array()));
        p.normals.extend(normals.map(|c| c.to_array()));
        p.uvs.extend(uvs);
        p.triangles.extend([[n, n + 1, n + 2], [n, n + 2, n + 3]]);
    }

    fn flat(&mut self, material: usize, corners: [Vec3; 4]) {
        let [a, b, _, d] = corners;
        let normal = (b - a).cross(d - a).normalize_or(Vec3::Y);
        let (w, h) = (a.distance(b) / TILE[material], a.distance(d) / TILE[material]);
        self.quad(material, corners, [normal; 4], [[0.0, h], [w, h], [w, 0.0], [0.0, 0.0]]);
    }

    /// Upright box without a bottom.
    fn block(&mut self, material: usize, lo: Vec3, hi: Vec3) {
        let c = |x: bool, y: bool, z: bool| {
            Vec3::new(if x { hi.x } else { lo.x }, if y { hi.y } else { lo.y }, if z { hi.z } else { lo.z })
        };
        self.flat(material, [c(false, false, true), c(true, false, true), c(true, true, true), c(false, true, true)]);
        self.flat(material, [c(true, false, false), c(false, false, false), c(false, true, false), c(true, true, false)]);
        self.flat(material, [c(true, false, true), c(true, false, false), c(true, true, false), c(true, true, true)]);
        self.flat(material, [c(false, false, false), c(false, false, true), c(false, true, true), c(false, true, false)]);
        self.flat(material, [c(false, true, true), c(true, true, true), c(true, true, false), c(false, true, false)]);
    }
}

/// Points of the cross-section from left to right as (u, height above the road plane); `None`: down on the ground.
const SECTION: [(f32, Option<f32>); 21] = {
    const KERB_MID: f32 = ROAD_HALF + KERB * 0.5;
    const KERB_END: f32 = ROAD_HALF + KERB;
    const INNER: f32 = ROAD_HALF - PAINT;
    [
        (-WALL_TOP, None),
        (-WALL_TOP, Some(0.0)),
        (-WALL_TOP, Some(WALL_HEIGHT)),
        (-WALL_AT, Some(WALL_HEIGHT)),
        (-WALL_AT, Some(0.0)),
        (-KERB_END, Some(0.0)),
        (-KERB_MID, Some(KERB_HEIGHT)),
        (-ROAD_HALF, Some(0.0)),
        (-INNER, Some(0.0)),
        (-4.0, Some(0.0)),
        (0.0, Some(0.0)),
        (4.0, Some(0.0)),
        (INNER, Some(0.0)),
        (ROAD_HALF, Some(0.0)),
        (KERB_MID, Some(KERB_HEIGHT)),
        (KERB_END, Some(0.0)),
        (WALL_AT, Some(0.0)),
        (WALL_AT, Some(WALL_HEIGHT)),
        (WALL_TOP, Some(WALL_HEIGHT)),
        (WALL_TOP, Some(0.0)),
        (WALL_TOP, None),
    ]
};

fn section_point(s: &Station, i: usize) -> Vec3 {
    let (u, height) = SECTION[i];
    let on_road = s.point(u);
    match height {
        Some(h) if h == KERB_HEIGHT && !s.kerb => on_road,
        Some(h) => on_road + Vec3::Y * h,
        // Slope of 1 : 2 down to the ground plane.
        None => {
            let foot = on_road + s.right() * u.signum() * 2.0 * on_road.y;
            Vec3::new(foot.x, 0.0, foot.z)
        }
    }
}

fn section_material(s: &Station, i: usize) -> usize {
    let in_pit = |x: (f32, f32)| s.on_start_straight() && s.at.x >= x.0 && s.at.x < x.1;
    match i {
        0 | 19 => GRASS,
        1..=3 | 16..=18 => BARRIER,
        4 if s.gravel < 0 => GRAVEL,
        15 if s.gravel > 0 => GRAVEL,
        15 if in_pit(PIT_X) => PIT_LANE,
        5 | 6 | 13 | 14 if s.kerb => KERBS,
        4..=6 | 13..=15 => GRASS,
        7 | 12 => EDGE,
        _ => TRACK,
    }
}

pub fn build() -> (Model, Settings) {
    let (line, length) = centre_line();
    let mut b = Builder::new();
    let n = line.len();
    for k in 0..n {
        let (s, e) = (&line[k], &line[(k + 1) % n]);
        let end = if k + 1 == n { length } else { e.way };
        let mut across = 0.0;
        for i in 0..SECTION.len() - 1 {
            let c = [section_point(s, i), section_point(s, i + 1), section_point(e, i + 1), section_point(e, i)];
            let material = section_material(s, i);
            // Whole tiles per lap, so the texture has no seam at the end.
            let tile = length / (length / TILE[material]).round();
            let wide = c[0].distance(c[1]);
            let (u0, u1) = (across / TILE[material], (across + wide) / TILE[material]);
            across += wide;
            let (v0, v1) = (-s.way / tile, -end / tile);
            let along = c[3] - c[0];
            let normal = |from: Vec3, to: Vec3, f: Vec3| (to - from).cross(f).normalize_or(Vec3::Y);
            let (n0, n1) = (normal(c[0], c[1], along), normal(c[3], c[2], along));
            b.quad(material, c, [n0, n0, n1, n1], [[u0, v0], [u1, v0], [u1, v1], [u0, v1]]);
        }
    }
    surroundings(&mut b);

    let materials = MATERIALS
        .iter()
        .enumerate()
        .map(|(i, m)| ModelMaterial { image: Some(i), ..ModelMaterial::named(m) })
        .collect();
    let images = (0..MATERIALS.len()).map(texture).collect();
    (Model { materials, images, parts: b.parts, warnings: Vec::new() }, settings(&line, length))
}

fn surroundings(b: &mut Builder) {
    // Ground plane in 50 m squares; its texture runs on across them.
    let (mut x, side, tile) = (-250.0, 50.0, TILE[GRASS]);
    while x < 1600.0 {
        let mut z = -250.0;
        while z < 1100.0 {
            let c = [[x, z + side], [x + side, z + side], [x + side, z], [x, z]];
            b.quad(GRASS, c.map(|p| Vec3::new(p[0], 0.0, p[1])), [Vec3::Y; 4], c.map(|p| [p[0] / tile, p[1] / tile]));
            z += side;
        }
        x += side;
    }
    let road = CORNERS[0][3];
    let z = CORNERS[0][1];
    // Start line, a little above the road so it does not flicker.
    let y = road + 0.02;
    b.flat(
        CHECKER,
        [
            Vec3::new(LINE_X - 1.0, y, z + ROAD_HALF),
            Vec3::new(LINE_X + 1.0, y, z + ROAD_HALF),
            Vec3::new(LINE_X + 1.0, y, z - ROAD_HALF),
            Vec3::new(LINE_X - 1.0, y, z - ROAD_HALF),
        ],
    );
    for side in [-1.0, 1.0] {
        let post = z + side * 19.5;
        b.block(GANTRY, Vec3::new(LINE_X - 0.5, 0.0, post - 0.5), Vec3::new(LINE_X + 0.5, road + 9.0, post + 0.5));
    }
    b.block(GANTRY, Vec3::new(LINE_X - 0.6, road + 7.0, z - 20.0), Vec3::new(LINE_X + 0.6, road + 9.0, z + 20.0));
    // The beam is seen from below.
    let (lo, hi) = (Vec3::new(LINE_X - 0.6, road + 7.0, z - 20.0), Vec3::new(LINE_X + 0.6, road + 7.0, z + 20.0));
    b.flat(GANTRY, [lo, Vec3::new(hi.x, lo.y, lo.z), hi, Vec3::new(lo.x, lo.y, hi.z)]);
    b.block(PIT_WALL, Vec3::new(PIT_WALL_X.0, road - 0.1, z + 10.8), Vec3::new(PIT_WALL_X.1, road + 1.0, z + 11.1));
    for step in 0..8 {
        let s = step as f32;
        b.block(STAND, Vec3::new(260.0, 0.0, z - 29.0 - s * 1.5), Vec3::new(460.0, road + 1.0 + s, z - 27.5 - s * 1.5));
    }
}

fn settings(line: &[Station], length: f32) -> Settings {
    let rule = |pattern: &str, text: Treatment| Rule { target: Target::Material, pattern: pattern.into(), treatment: text };
    let wall = Treatment { sides: crate::surface::Sides::Both, ..Treatment::solid(Surface::CONCRETE) };
    let gate = |ground: Vec3, forward: Vec3| Gate {
        place: Place { ground: ground.to_array(), heading_deg: tmf_modes::objects::turn(forward.x.atan2(forward.z).to_degrees()) },
        width: 2.0 * WALL_AT,
        height: 8.0,
        depth: 2.0,
    };
    let start = line
        .iter()
        .filter(|s| s.on_start_straight())
        .min_by(|a, b| (a.at.x - LINE_X).abs().total_cmp(&(b.at.x - LINE_X).abs()))
        .map_or(0.0, |s| s.way);
    let checkpoints = (1..=CHECKPOINTS)
        .filter_map(|i| {
            let way = (start + length * i as f32 / (CHECKPOINTS + 1) as f32) % length;
            line.iter().min_by(|a, b| (a.way - way).abs().total_cmp(&(b.way - way).abs()))
        })
        .map(|s| gate(s.at, s.forward))
        .collect();
    let mut modes = Course::default();
    for i in 0..ITEM_ROWS {
        let way = (start + length * (i as f32 + 0.5) / ITEM_ROWS as f32) % length;
        let Some(s) = line.iter().min_by(|a, b| (a.way - way).abs().total_cmp(&(b.way - way).abs())) else { continue };
        for u in [-5.4, -1.8, 1.8, 5.4] {
            // Far below the limit of the list.
            let _ = modes.objects.add(Object::ItemBox { ground: s.point(u).to_array() });
        }
    }
    let on_line = |x: f32| Vec3::new(x, CORNERS[0][3], CORNERS[0][1]);
    Settings {
        name: NAME.into(),
        credit: None,
        laps: LAPS,
        scale: 1.0,
        rotate_deg: [0.0; 3],
        offset: [0.0; 3],
        rules: vec![
            rule("asphalt*", Treatment::solid(Surface::ASPHALT)),
            rule("paint*", Treatment::solid(Surface::ASPHALT)),
            rule("kerb*", Treatment::solid(Surface::ASPHALT)),
            rule("grass*", Treatment::solid(Surface::GRASS)),
            rule("gravel*", Treatment::solid(Surface::DIRT)),
            rule("barrier*", wall),
            rule("pit_wall*", wall),
            rule("*", Treatment::SCENERY),
        ],
        default: None,
        start: gate(on_line(START_X), Vec3::X).place,
        checkpoints,
        finish: gate(on_line(LINE_X), Vec3::X),
        // It has a line and a gantry of its own.
        banner: false,
        fall_below: Some(-20.0),
        modes,
    }
}

/// Repeatable noise 0..1.
fn noise(x: u32, y: u32, seed: u32) -> f32 {
    let mut h = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77) ^ seed.wrapping_mul(0xC2B2_AE3D);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    ((h ^ (h >> 15)) & 0xFFFF) as f32 / 65535.0
}

fn texture(material: usize) -> ImageData {
    const SIZE: u32 = 128;
    let mut pixels = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let fine = noise(x, y, material as u32) - 0.5;
            let coarse = noise(x / 8, y / 8, material as u32 + 50) - 0.5;
            let half = |v: u32| v < SIZE / 2;
            let (base, grain): ([f32; 3], f32) = match material {
                TRACK => ([78.0, 78.0, 82.0], 26.0),
                PIT_LANE => ([104.0, 104.0, 108.0], 20.0),
                EDGE => ([232.0, 232.0, 228.0], 12.0),
                KERBS if half(y) => ([200.0, 32.0, 30.0], 10.0),
                KERBS => ([236.0, 236.0, 232.0], 10.0),
                GRASS => ([74.0, 116.0, 48.0], 44.0),
                GRAVEL => ([176.0, 158.0, 122.0], 60.0),
                BARRIER if half(y) => ([222.0, 224.0, 228.0], 8.0),
                BARRIER => ([34.0, 76.0, 150.0], 8.0),
                PIT_WALL => ([196.0, 196.0, 190.0], 14.0),
                CHECKER if half(x) == half(y) => ([238.0; 3], 6.0),
                CHECKER => ([24.0; 3], 6.0),
                GANTRY => ([54.0, 58.0, 66.0], 6.0),
                _ => ([128.0, 132.0, 140.0], 16.0),
            };
            pixels.extend(base.map(|c| (c + (fine + coarse * 0.5) * grain).clamp(0.0, 255.0) as u8));
            pixels.push(255);
        }
    }
    ImageData::Rgba { width: SIZE, height: SIZE, pixels }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::race::{Passed, Progress};
    use crate::{Collision, Track, glb, glb_write};
    use std::collections::HashMap;

    /// Triangles by 16 m square, for rays straight down.
    struct Ground<'a> {
        c: &'a Collision,
        cells: HashMap<(i32, i32), Vec<usize>>,
    }

    impl<'a> Ground<'a> {
        fn new(c: &'a Collision) -> Ground<'a> {
            let mut cells: HashMap<_, Vec<usize>> = HashMap::new();
            let cell = |v: f32| (v / 16.0).floor() as i32;
            for (i, t) in c.triangles.iter().enumerate() {
                let p = t.map(|v| c.positions[v as usize]);
                let range = |k: usize| {
                    let (lo, hi) = p.iter().fold((f32::MAX, f32::MIN), |(l, h), q| (l.min(q[k]), h.max(q[k])));
                    cell(lo)..=cell(hi)
                };
                for x in range(0) {
                    for z in range(2) {
                        cells.entry((x, z)).or_default().push(i);
                    }
                }
            }
            Ground { c, cells }
        }

        /// Highest upward face below `from`: height, surface, normal.
        fn below(&self, from: Vec3) -> Option<(f32, u8, Vec3)> {
            let key = ((from.x / 16.0).floor() as i32, (from.z / 16.0).floor() as i32);
            let mut best: Option<(f32, u8, Vec3)> = None;
            for &i in self.cells.get(&key)? {
                let [a, b, c] = self.c.triangles[i].map(|v| Vec3::from_array(self.c.positions[v as usize]));
                let n = (b - a).cross(c - a);
                if n.y <= 1e-6 {
                    continue;
                }
                let inside = [(a, b), (b, c), (c, a)].iter().all(|(p, q)| {
                    (q.z - p.z) * (from.x - p.x) - (q.x - p.x) * (from.z - p.z) >= -1e-2
                });
                let y = a.y - (n.x * (from.x - a.x) + n.z * (from.z - a.z)) / n.y;
                if inside && y <= from.y && best.is_none_or(|h| y > h.0) {
                    best = Some((y, self.c.surfaces[i], n.normalize()));
                }
            }
            best
        }
    }

    #[test]
    fn the_centre_line_is_closed_and_smooth() {
        let (line, length) = centre_line();
        assert!((3000.0..5000.0).contains(&length), "{length}");
        for k in 0..line.len() {
            let (s, e) = (&line[k], &line[(k + 1) % line.len()]);
            let d = s.at.distance(e.at);
            assert!(d > 0.5 && d < STEP * 1.05, "{k}: {d}");
            assert!((e.at - s.at).normalize().dot(s.forward) > 0.99, "{k}: kink");
            assert!(s.forward.dot(e.forward) > 0.99, "{k}: kink");
            assert!((s.bank - e.bank).abs() < 0.02, "{k}: twist {}", (s.bank - e.bank).abs());
            assert!(((e.at.y - s.at.y) / d).abs() < 0.06, "{k}: steep");
        }
    }

    #[test]
    fn no_part_of_the_circuit_touches_another() {
        let (line, length) = centre_line();
        for (i, a) in line.iter().enumerate() {
            for b in &line[i + 1..] {
                let way = (b.way - a.way).min(length - (b.way - a.way));
                if way > 60.0 {
                    assert!(a.at.distance(b.at) > 2.0 * WALL_TOP + 5.0, "{:?} and {:?}", a.at, b.at);
                }
            }
        }
    }

    #[test]
    fn the_road_is_drivable_over_its_whole_width() {
        let track = Track::circuit(None).unwrap();
        assert!(track.warnings.is_empty(), "{:?}", track.warnings);
        let ground = Ground::new(&track.collision);
        let (line, _) = centre_line();
        let mut before: Option<[f32; 7]> = None;
        for s in line.iter().chain(line.first()) {
            // Half a step on, away from the edges between the triangles.
            let mut heights = [0.0; 7];
            for (h, u) in heights.iter_mut().zip([-7.9, -5.0, -2.0, 0.1, 2.0, 5.0, 7.9]) {
                let p = s.point(u) + s.forward * 0.7;
                let (y, surface, normal) = ground.below(p + Vec3::Y * 4.0).unwrap_or_else(|| panic!("hole at {p}"));
                assert_eq!(surface, Surface::ASPHALT.0, "{p}: only road up to 4 m above it");
                assert!((y - p.y).abs() < 0.15, "{p}: {y}");
                assert!(normal.y > 0.97, "{p}: {normal}");
                *h = y;
            }
            if let Some(b) = before {
                assert!(heights.iter().zip(b).all(|(h, b)| (h - b).abs() < 0.4), "step at {}", s.at);
            }
            before = Some(heights);
            for u in [-18.2, 18.2] {
                let p = s.point(u) + s.forward * 0.7;
                let top = ground.below(p + Vec3::Y * 4.0).unwrap();
                assert!(top.0 > p.y + 1.0, "no wall at {p}");
            }
            for u in [-13.0, 13.0] {
                assert!(ground.below(s.point(u) + Vec3::Y * 4.0).is_some(), "hole beside the road");
            }
        }
        let used: std::collections::BTreeSet<u8> = track.collision.surfaces.iter().copied().collect();
        assert_eq!(used, [0, 2, 6, 16].into());
        assert!(track.collision.triangles.len() < 100_000, "{}", track.collision.triangles.len());
    }

    #[test]
    fn twelve_cars_find_a_place_behind_the_start() {
        let track = Track::circuit(None).unwrap();
        let ground = Ground::new(&track.collision);
        let places = track.start_places(12).unwrap();
        assert_eq!(places.len(), 12);
        for p in places {
            let at = Vec3::from_array(p.position);
            let (y, surface, _) = ground.below(at).unwrap();
            assert!((at.y - y - crate::sim::DROP_M).abs() < 0.02 && surface == Surface::ASPHALT.0, "{at}");
            assert!(at.x <= START_X + 0.01, "{at}: before the start");
        }
    }

    #[test]
    fn three_laps_along_the_centre_line_finish_the_race() {
        let track = Track::circuit(None).unwrap();
        let c = &track.course;
        let (line, _) = centre_line();
        let first = line.iter().position(|s| s.on_start_straight() && s.at.x > START_X).unwrap();
        let mut p = Progress::default();
        let mut events = Vec::new();
        let mut at = c.start.above(0.5);
        for k in 0..line.len() * 3 + 20 {
            let to = line[(first + k) % line.len()].at + Vec3::Y * 0.5;
            events.extend(p.advance(c, at, to.to_array()));
            at = to.to_array();
        }
        assert_eq!(events.len(), 3 * CHECKPOINTS + 3);
        assert_eq!(events.iter().filter(|e| matches!(e, Passed::Lap(_))).count(), 2);
        assert_eq!(events.last(), Some(&Passed::Finish));
        let order: Vec<_> = (0..CHECKPOINTS).map(Passed::Checkpoint).collect();
        assert_eq!(events[..CHECKPOINTS], order, "in driving order");
        assert_eq!(track.settings.modes.objects.item_boxes().count(), 4 * ITEM_ROWS);
    }

    #[test]
    fn the_workshop_finds_nothing_that_stops_a_race() {
        use tmf_modes::objects::Spot;
        use tmf_place::{Bar, Item, PASS, Plan, Wants, World};
        let (model, s) = build();
        let spot = |p: Place| Spot { ground: p.ground, heading: p.heading_deg };
        let bar = |g: &Gate| Bar { spot: spot(g.place), width: g.width, height: g.height, depth: g.depth };
        let mut plan = Plan::default();
        plan.add(Item::Start(spot(s.start))).unwrap();
        for c in &s.checkpoints {
            plan.add(Item::Checkpoint(bar(c))).unwrap();
        }
        plan.add(Item::Finish(bar(&s.finish))).unwrap();
        plan.add_course(&s.modes).unwrap();
        let mut world = World::new(crate::author::faces(&model, &s, false));
        let group = |p| crate::author::treatment(&s, &model, p).surface.map_or(PASS, |f| u32::from(f.0));
        world.set_groups(model.parts.iter().map(group).collect());
        let since = std::time::Instant::now();
        let bad: Vec<_> = tmf_place::check(&world, &plan, Wants { lines: true, laps: s.laps, cars: 12 }).into_iter().filter(|p| p.stops).collect();
        println!("checked in {} ms", since.elapsed().as_millis());
        assert!(bad.is_empty(), "{bad:?}");
    }

    #[test]
    fn the_exported_file_gives_the_same_track() {
        let (model, settings) = build();
        let bytes = glb_write::write(&model).unwrap();
        let read = glb::parse(&bytes).unwrap();
        assert!(read.warnings.is_empty(), "{:?}", read.warnings);
        assert_eq!(read.images[0].decode().unwrap(), model.images[0].decode().unwrap());
        let settings2 = Settings::parse(&settings.to_string()).unwrap();
        let a = Track::build(&model, settings).unwrap();
        let b = Track::build(&read, settings2).unwrap();
        assert_eq!(a.settings, b.settings);
        assert_eq!(a.collision.surfaces, b.collision.surfaces);
        assert_eq!(a.collision.triangles, b.collision.triangles);
        assert_eq!(a.collision.positions, b.collision.positions);
        assert_eq!(a.visual.meshes.len(), b.visual.meshes.len());
    }
}
