//! Fire, smoke, sparks and streaks of the items: soft quads for the particle pass of the renderer. All of it follows from
//! the time alone, so nothing is kept between two pictures. The one picture they share is made here.

use glam::Vec3;
use tmf_render::{Particle, ParticleBatch, ParticleBlend, ParticleTextureId, RibbonBatch, RibbonVertex, TexFormat, TextureImage};

/// What the items add to one picture.
#[derive(Default)]
pub struct Puffs {
    smoke: Vec<Particle>,
    light: Vec<Particle>,
    /// On the road: what darkens or colours it, and what lights it.
    flat: Vec<RibbonVertex>,
    lit: Vec<RibbonVertex>,
    shines: Vec<Shine>,
}

/// Light on something polished; where it is depends on the eye.
#[derive(Clone, Copy)]
enum Shine {
    /// A lacquered ball: middle and radius.
    Ball(Vec3, f32),
    /// The rim of a disc: middle, normal and radius.
    Rim(Vec3, Vec3, f32),
    /// A bright line across something curved: middle, direction, length and strength.
    Sheen(Vec3, Vec3, f32, f32),
    /// A flash with four points: place, size, colour and strength.
    Flash(Vec3, f32, [f32; 3], f32),
}

/// The particles as one eye sees them, see [`Puffs::seen`].
pub struct Seen {
    smoke: Vec<Particle>,
    light: Vec<Particle>,
}

/// Parts of [`picture`].
#[derive(Clone, Copy)]
enum Look {
    Glow,
    Cloud,
    Billow,
    /// Clear in the middle, bright towards the edge: a ball against the light.
    Edge,
}

impl Look {
    fn rect(self) -> [f32; 4] {
        let (u, v) = ((self as u32 % 2) as f32 * 0.5, (self as u32 / 2) as f32 * 0.5);
        [u, v, u + 0.5, v + 0.5]
    }
}

/// Where the light on polished things comes from: the bright part of the sky, whatever the hour.
const SKY: Vec3 = Vec3::new(0.35, 0.86, 0.37);

/// 0 to 1, the same for the same `i` and `k`.
fn chance(i: u32, k: u32) -> f32 {
    let mut h = i.wrapping_mul(0x9e37_79b9) ^ k.wrapping_mul(0x85eb_ca6b);
    h = (h ^ (h >> 15)).wrapping_mul(0x2c1b_3c6d);
    h = (h ^ (h >> 12)).wrapping_mul(0x297a_2d39);
    ((h ^ (h >> 15)) & 0xffff) as f32 / 65535.0
}

/// A direction in the half above the road with the normal `up`.
fn away(i: u32, up: Vec3) -> Vec3 {
    let d = Vec3::from_array([1, 2, 3].map(|k| chance(i, k) * 2.0 - 1.0)).normalize_or(up);
    (if d.dot(up) < 0.0 { d - up * 2.0 * d.dot(up) } else { d } + up * 0.5).normalize_or(up)
}

fn quad(position: Vec3, size: [f32; 2], rotation: f32, color: [f32; 4], axis: Vec3) -> Particle {
    Particle { position: position.to_array(), rotation, size, color, uv_rect: Look::Glow.rect(), axis: axis.to_array() }
}

fn look(p: Particle, l: Look) -> Particle {
    Particle { uv_rect: l.rect(), ..p }
}

impl Puffs {
    pub fn is_empty(&self) -> bool {
        self.smoke.is_empty() && self.light.is_empty() && self.flat.is_empty() && self.lit.is_empty() && self.shines.is_empty()
    }

    pub fn clear(&mut self) {
        self.smoke.clear();
        self.light.clear();
        self.flat.clear();
        self.lit.clear();
        self.shines.clear();
    }

    pub fn add(&mut self, other: &Puffs) {
        self.smoke.extend_from_slice(&other.smoke);
        self.light.extend_from_slice(&other.light);
        self.flat.extend_from_slice(&other.flat);
        self.lit.extend_from_slice(&other.lit);
        self.shines.extend_from_slice(&other.shines);
    }

    /// A cloud above the road, high enough that the road does not cut it off: the quads have no soft edge there.
    fn cloud(&mut self, i: u32, road: Vec3, up: Vec3, out: Vec3, size: f32, [r, g, b, a]: [f32; 4]) {
        if a <= 0.0 {
            return;
        }
        let high = out.dot(up);
        let p = road + out + up * (high.max(0.46 * size) - high);
        // Lit from above in the picture, so it only leans a little.
        let lean = 0.9 * (chance(i, 8) - 0.5);
        self.smoke.push(look(quad(p, [size; 2], lean, [r, g, b, a.min(1.0)], Vec3::ZERO), if i % 2 == 0 { Look::Cloud } else { Look::Billow }));
    }

    /// A round patch on the road: full up to `core` of its radius, clear at its edge.
    fn patch(&mut self, light: bool, at: Vec3, up: Vec3, radius: f32, core: f32, [r, g, b, a]: [f32; 4]) {
        const SIDES: u32 = 24;
        let x = up.any_orthonormal_vector();
        let z = up.cross(x);
        let to = if light { &mut self.lit } else { &mut self.flat };
        let p = |i: u32, k: f32, a: f32| {
            let (s, c) = (i as f32 / SIDES as f32 * std::f32::consts::TAU).sin_cos();
            RibbonVertex { position: (at + up * 0.04 + (x * c + z * s) * radius * k).to_array(), uv: [0.25; 2], color: [r, g, b, a] }
        };
        for i in 0..SIDES {
            to.extend([p(i, 0.0, a), p(i, core, a), p(i + 1, core, a)]);
            // Two steps fade rounder than one.
            for (k, l, a, b) in [(core, 0.5 * (core + 1.0), a, 0.32 * a), (0.5 * (core + 1.0), 1.0, 0.32 * a, 0.0)] {
                to.extend([p(i, k, a), p(i, l, b), p(i + 1, l, b), p(i, k, a), p(i + 1, l, b), p(i + 1, k, a)]);
            }
        }
    }

    /// The shadow of something that touches the road or nearly does.
    pub fn shadow(&mut self, at: Vec3, up: Vec3, radius: f32, a: f32) {
        self.patch(false, at, up, radius * 1.55, 0.55, [0.0, 0.0, 0.0, a]);
    }

    pub fn ball(&mut self, middle: Vec3, radius: f32) {
        self.shines.push(Shine::Ball(middle, radius));
    }

    pub fn sheen(&mut self, middle: Vec3, along: Vec3, long: f32, a: f32) {
        self.shines.push(Shine::Sheen(middle, along, long, a));
    }

    pub fn rim(&mut self, middle: Vec3, up: Vec3, radius: f32) {
        self.shines.push(Shine::Rim(middle, up, radius));
    }

    fn glow(&mut self, at: Vec3, size: f32, [r, g, b]: [f32; 3], a: f32) {
        if a > 0.0 {
            self.light.push(quad(at, [size; 2], 0.0, [r, g, b, a.min(1.0)], Vec3::ZERO));
        }
    }

    fn spark(&mut self, at: Vec3, way: Vec3, [wide, long]: [f32; 2], color: [f32; 3], a: f32) {
        if a > 0.0 {
            let [r, g, b] = color;
            self.light.push(quad(at, [wide, long], 0.0, [r, g, b, a.min(1.0)], way.normalize_or(Vec3::Y)));
        }
    }

    /// A strip on the road that is clear along both edges; every point has its half width and its strength.
    fn strip(&mut self, line: &[(Vec3, Vec3, f32)], [r, g, b]: [f32; 3]) {
        let v = |p: Vec3, a: f32| RibbonVertex { position: p.to_array(), uv: [0.25; 2], color: [r, g, b, a] };
        for w in line.windows(2) {
            let ((p, s, a), (q, t, c)) = (w[0], w[1]);
            for side in [-1.0, 1.0] {
                let corners = [v(p, a), v(p + s * side, 0.0), v(q + t * side, 0.0), v(q, c)];
                self.flat.extend([0, 1, 2, 0, 2, 3].map(|i| corners[i]));
            }
        }
    }

    /// `age` in seconds since a bomb went off at `at` on a road with the normal `up`; gone after `life`.
    pub fn blast(&mut self, at: Vec3, up: Vec3, age: f32, life: f32, reach: f32) {
        let left = |of: f32| (1.0 - age / of).max(0.0);
        // The road is lit and stays burnt.
        self.patch(true, at, up, 9.0, 0.1, [1.0, 0.55, 0.2, 0.9 * left(0.35)]);
        self.patch(false, at, up, 4.2, 0.35, [0.02, 0.02, 0.02, 0.7 * (age / 0.08).min(1.0) * left(life).sqrt()]);
        self.glow(at + up * 3.6, 7.5, [1.0, 0.95, 0.85], left(0.1));
        self.glow(at + up * 3.4, 6.5 + 3.0 * age, [1.0, 0.45, 0.1], 0.5 * left(0.45));
        let burst = 1.0 - (-9.0 * age).exp();
        for i in 0..16 {
            let out = away(i, up) * (0.5 + 2.7 * chance(i, 4)) * burst;
            let hot = left(0.26 + 0.24 * chance(i, 6));
            let color = [1.0, 0.24 + 0.62 * hot * hot, 0.04 + 0.4 * hot.powi(4), (3.0 * hot).min(0.95)];
            self.cloud(i, at, up, out + up * 0.8, 1.7 + 1.5 * chance(i, 5) + 2.6 * age, color);
        }
        for i in 100..140 {
            let v = away(i, up) * (9.0 + 15.0 * chance(i, 4));
            let p = at + up + v * age - Vec3::Y * 9.81 * age * age;
            self.spark(p, v - Vec3::Y * 19.6 * age, [0.1, 1.0 * left(0.7) + 0.15], [1.0, 0.72, 0.28], left(0.3 + 0.4 * chance(i, 5)));
        }
        let come = ((age - 0.05) / 0.16).clamp(0.0, 1.0);
        let go = left(life).powf(0.8);
        // The column that rises, and what rolls out over the road.
        for i in 200..230 {
            let out = away(i, up) * (0.4 + 2.6 * chance(i, 4)) * (0.45 + 0.55 * burst) + up * (0.6 + 3.2 * age * (0.4 + chance(i, 7)));
            let dark = 0.11 + 0.13 * chance(i, 6) + 0.07 * age;
            // Fire still shines through from below.
            let warm = 0.35 * left(0.5);
            self.cloud(i, at, up, out, 1.9 + 1.5 * chance(i, 5) + 2.0 * age, [dark + warm, dark * 0.97 + 0.4 * warm, dark * 0.95, 0.92 * come * go]);
        }
        let (x, z) = (up.any_orthonormal_vector(), up.cross(up.any_orthonormal_vector()));
        for i in 300..318 {
            let (s, c) = ((i as f32 + 0.6 * chance(i, 4)) / 18.0 * std::f32::consts::TAU).sin_cos();
            let out = (x * c + z * s) * (1.2 + (3.2 + 1.6 * chance(i, 3)) * burst + 0.8 * age);
            let dust = 0.26 + 0.12 * chance(i, 6);
            self.cloud(i, at, up, out, 1.3 + 0.8 * chance(i, 5) + 1.3 * age, [dust, dust * 0.95, dust * 0.88, 0.6 * come * go]);
        }
        // The reach, as a wave that runs over the road.
        let wide = reach * (age * 4.0).min(1.0);
        let line: Vec<_> = (0..=48).map(|i| (i as f32 / 48.0 * std::f32::consts::TAU).sin_cos()).map(|(s, c)| x * c + z * s).map(|d| (at + up * 0.08 + d * wide, d * (0.3 + 0.7 * age), 0.7 * left(0.6))).collect();
        self.strip(&line, [1.0, 0.8, 0.55]);
    }

    /// A car is struck at `at`: a flash, sparks and a puff, `age` seconds ago.
    pub fn knock(&mut self, at: Vec3, up: Vec3, age: f32, life: f32) {
        let left = |of: f32| (1.0 - age / of).max(0.0);
        let middle = at + up * 0.7;
        if age < 0.2 {
            self.shines.push(Shine::Flash(middle + up * 0.5, 5.0 * left(0.2) + 1.0, [1.0, 0.9, 0.6], left(0.2)));
        }
        self.glow(middle + up * 0.6, 3.4, [1.0, 0.6, 0.2], 0.7 * left(0.18));
        for i in 400..428 {
            let v = away(i, up) * (6.0 + 9.0 * chance(i, 4));
            self.spark(middle + v * age - Vec3::Y * 9.81 * age * age, v - Vec3::Y * 19.6 * age, [0.06, 0.55 * left(0.6) + 0.1], [1.0, 0.8, 0.35], left(0.25 + 0.3 * chance(i, 5)));
        }
        let burst = 1.0 - (-8.0 * age).exp();
        for i in 430..444 {
            let out = away(i, up) * (0.8 + 1.8 * chance(i, 4)) * burst + up * 0.9 * age;
            let grey = 0.5 + 0.2 * chance(i, 6);
            self.cloud(i, at, up, out, 0.8 + 0.7 * chance(i, 5) + 1.2 * age, [grey, grey, grey * 0.98, 0.5 * (age / 0.05).min(1.0) * left(life)]);
        }
    }

    /// Smoke of the tyres of a car that turns on the spot.
    pub fn skid(&mut self, wheel: Vec3, up: Vec3, k: u32, t: f32) {
        for i in 0..5 {
            let run = t / 0.5 + chance(i + 7 * k, 5);
            let (n, age) = (run.floor() as u32, run.fract());
            let j = i + 7 * k + 37 * (n % 4096);
            let out = away(j, up) * 0.9 * age;
            self.cloud(j, wheel, up, out, 0.45 + 1.1 * age, [0.78, 0.78, 0.8, 0.42 * (1.0 - age) * (age / 0.12).min(1.0)]);
        }
    }

    /// What a disc leaves on the road behind it: a narrow streak in its colour and sparks from the edge that touches.
    pub fn rolling(&mut self, at: Vec3, ahead: Vec3, up: Vec3, size: f32, color: [f32; 3], t: f32) {
        let side = up.cross(ahead).normalize_or(Vec3::X);
        let line: Vec<_> = (0..=6).map(|i| i as f32 / 6.0).map(|k| (at + up * 0.05 - ahead * (0.6 * size + 3.4 * k), side * size * (0.42 - 0.25 * k), 0.42 * (1.0 - k))).collect();
        self.strip(&line, color);
        for i in 0..12 {
            let life = 0.16 + 0.14 * chance(i, 4);
            let run = t / life + chance(i, 5);
            let (n, k) = (run.floor() as u32, run.fract());
            let j = i + 31 * (n % 4096);
            let from = at + up * 0.08 - ahead * size * 0.8 + side * size * 1.2 * (chance(j, 6) - 0.5);
            let v = -ahead * (3.0 + 5.0 * chance(j, 7)) + side * 4.0 * (chance(j, 8) - 0.5) + up * (1.0 + 3.0 * chance(j, 9));
            let old = k * life;
            self.spark(from + v * old - up * 6.0 * old * old, v, [0.035, 0.3], [1.0, 0.8, 0.4], 0.9 * (1.0 - k));
        }
    }

    /// The burning end of a fuse.
    pub fn fuse(&mut self, tip: Vec3, t: f32) {
        self.glow(tip, 0.55 + 0.15 * (40.0 * t).sin(), [1.0, 0.65, 0.2], 0.9);
        for i in 0..10 {
            let run = t / 0.18 + chance(i, 5);
            let (n, k) = (run.floor() as u32, run.fract());
            let v = away(i + 17 * (n % 4096), Vec3::Y) * 3.0;
            self.spark(tip + v * k * 0.18, v, [0.03, 0.2], [1.0, 0.85, 0.45], 1.0 - k);
        }
    }

    /// Somebody has scored, `age` seconds ago (not yet if negative): smoke, light and scraps in the colour of the team.
    /// `floor`: the height the scraps fall to; `n`: every burst looks different.
    pub fn cheer(&mut self, at: Vec3, [r, g, b]: [f32; 3], age: f32, floor: f32, n: u32) {
        const LIFE: f32 = 2.6;
        if !(0.0..LIFE).contains(&age) {
            return;
        }
        let left = |of: f32| (1.0 - age / of).max(0.0);
        let size = if n == 0 { 1.0 } else { 0.55 };
        // How far something with drag has come that starts with 1 m/s.
        let run = (1.0 - (-2.4 * age).exp()) / 2.4;
        self.shines.push(Shine::Flash(at, size * (4.0 + 18.0 * left(0.3)), [1.0, 1.0, 0.95], left(0.3)));
        self.glow(at, size * (11.0 + 14.0 * run), [r, g, b], 0.9 * left(0.7));
        let come = (age / 0.06).min(1.0);
        for i in 0..34 {
            let i = i + 500 + 200 * n;
            let out = away(i, Vec3::Y) * size * (7.0 + 17.0 * chance(i, 4)) * run;
            let light = 0.75 + 0.5 * chance(i, 6);
            let p = at + out;
            let wide = size * (2.0 + 1.6 * chance(i, 5) + 2.2 * run);
            let part = if i % 2 == 0 { Look::Cloud } else { Look::Billow };
            let color = [r, g, b].map(|c| ((c + 0.12) * light).min(1.0));
            self.smoke.push(look(quad(p.with_y(p.y.max(floor + 0.46 * wide)), [wide; 2], 0.9 * (chance(i, 8) - 0.5), [color[0], color[1], color[2], 0.85 * come * left(1.9)], Vec3::ZERO), part));
        }
        for i in 0..64 {
            let i = i + 600 + 200 * n;
            let v = away(i, Vec3::Y) * size * (16.0 + 30.0 * chance(i, 4));
            let p = at + v * run - Vec3::Y * 2.6 * age * age;
            if p.y < floor + 0.1 {
                continue;
            }
            let white = if i % 3 == 0 { 0.75 } else { 0.0 };
            let color = [r, g, b].map(|c| c + (1.0 - c) * white);
            let turn = 9.0 * age * (chance(i, 7) - 0.5) + 6.0 * chance(i, 8);
            let shown = (left(LIFE) * 3.0).min(1.0);
            self.smoke.push(quad(p, [0.5, 0.5 * (0.35 + 0.65 * turn.sin().abs())], turn, [color[0], color[1], color[2], shown], Vec3::ZERO));
            self.spark(p, v - Vec3::Y * 5.2 * age, [0.12, 0.3 + 2.2 * left(0.6)], color, 0.9 * left(0.6 + 0.5 * chance(i, 5)));
        }
    }

    /// Thrust out of the back of a car: a bright core, light behind it and a little smoke. `back`: where it goes.
    pub fn jet(&mut self, from: Vec3, back: Vec3, t: f32) {
        self.glow(from + back * 0.2, 1.1 + 0.2 * (47.0 * t).sin(), [1.0, 0.62, 0.22], 0.95);
        self.glow(from + back * 0.9, 1.6, [1.0, 0.34, 0.10], 0.5);
        for i in 0..18 {
            let run = t / 0.16 + chance(i, 5);
            let (n, k) = (run.floor() as u32, run.fract());
            let j = i + 41 * (n % 4096);
            let v = back * (14.0 + 8.0 * chance(j, 6)) + away(j, back) * 2.2;
            self.spark(from + v * k * 0.16, v, [0.07, 0.55 * (1.0 - 0.5 * k)], [1.0, 0.72 - 0.35 * k, 0.28 - 0.2 * k], 1.0 - k);
        }
    }

    /// Light on the ground around something that shines.
    pub fn lamp(&mut self, at: Vec3, radius: f32, [r, g, b]: [f32; 3], a: f32) {
        self.patch(true, at, Vec3::Y, radius, 0.35, [r, g, b, a]);
    }

    /// Gold light around a car with a star: on the road below, sparks behind it, and flashes that run along `places` of its
    /// body.
    pub fn glitter(&mut self, at: Vec3, up: Vec3, back: Vec3, places: impl Iterator<Item = Vec3>, t: f32) {
        self.patch(true, at, up, 3.4, 0.05, [1.0, 0.62, 0.1, 0.3 + 0.06 * (9.0 * t).sin()]);
        for i in 0..36 {
            let run = t / 0.4 + chance(i, 5);
            let (n, k) = (run.floor() as u32, run.fract());
            let j = i + 29 * (n % 4096);
            let out = away(j, up).reject_from(back);
            let p = at + up * 0.3 + out * (0.9 + 0.8 * chance(j, 6)) - back * 1.6 + back * (4.0 + 4.0 * chance(j, 7)) * k;
            self.spark(p, back + out * 0.2, [0.07, 0.75 * (1.0 - 0.5 * k)], [1.0, 0.7, 0.16], 1.0 - k);
        }
        for (i, p) in places.enumerate() {
            let k = (1.6 * t + 0.37 * i as f32).fract();
            // Short, then dark for a while.
            let a = (1.0 - (k / 0.18 - 1.0).abs()).max(0.0);
            if a > 0.0 {
                self.shines.push(Shine::Flash(p, 0.7 + 0.8 * a, [1.0, 0.88, 0.5], a));
            }
        }
    }

    /// The particles for the eye at `eye`: farther smoke first, light on what is polished where it is seen.
    pub fn seen(&self, eye: Vec3) -> Seen {
        let far = |p: &Particle| Vec3::from_array(p.position).distance_squared(eye);
        let mut smoke = self.smoke.clone();
        smoke.sort_by(|a, b| far(b).total_cmp(&far(a)));
        let mut light = self.light.clone();
        // Towards the eye, so that the thing itself does not hide it: the place in the picture stays the same.
        let front = |p: Vec3, by: f32| p + (eye - p).clamp_length_max(by);
        for s in &self.shines {
            match *s {
                Shine::Ball(c, r) => {
                    let v = (eye - c).normalize_or(Vec3::Y);
                    let h = (v + SKY).normalize_or(v);
                    let p = front(c + h * r, r * (1.0 - h.dot(v)) + 0.05);
                    light.push(quad(p, [0.95 * r; 2], 0.0, [0.75, 0.85, 1.0, 0.55], Vec3::ZERO));
                    light.push(quad(p, [0.4 * r; 2], 0.0, [1.0, 1.0, 1.0, 1.0], Vec3::ZERO));
                    light.push(look(quad(front(c, 0.4 * r), [2.0 * r; 2], 0.0, [0.55, 0.62, 0.8, 0.22], Vec3::ZERO), Look::Edge));
                }
                Shine::Rim(c, up, r) => {
                    let v = (eye - c).normalize_or(Vec3::Y);
                    let h = (v + SKY).normalize_or(v);
                    let side = h.reject_from(up).normalize_or(up.any_orthonormal_vector());
                    let along = side.cross(up);
                    for (k, a) in [(1.0, 0.9), (-1.0, 0.4)] {
                        let p = front(c + side * k * r * 0.93 + up * r * 0.24, 0.08);
                        light.push(quad(p, [0.2 * r, 0.9 * r], 0.0, [1.0, 1.0, 1.0, a], along));
                    }
                }
                Shine::Sheen(p, along, long, a) => {
                    let p = front(p, 0.35);
                    light.push(quad(p, [0.42, 1.25 * long], 0.0, [1.0, 0.85, 0.45, 0.55 * a], along));
                    light.push(quad(p, [0.13, long], 0.0, [1.0, 1.0, 0.88, a], along));
                }
                Shine::Flash(p, size, [r, g, b], a) => {
                    let v = (eye - p).normalize_or(Vec3::Y);
                    let across = v.cross(Vec3::Y).normalize_or(Vec3::X);
                    let p = front(p, 0.5);
                    light.push(quad(p, [0.45 * size; 2], 0.0, [r, g, b, 0.8 * a], Vec3::ZERO));
                    for axis in [across, across.cross(v)] {
                        light.push(quad(p, [0.09 * size, size], 0.0, [1.0, 1.0, 0.9, a], axis));
                    }
                }
            }
        }
        Seen { smoke, light }
    }

    pub fn ribbons(&self) -> [RibbonBatch<'_>; 2] {
        [
            RibbonBatch { texture: ParticleTextureId::WHITE, blend: ParticleBlend::Alpha, vertices: &self.flat },
            RibbonBatch { texture: ParticleTextureId::WHITE, blend: ParticleBlend::Additive, vertices: &self.lit },
        ]
    }
}

impl Seen {
    /// Light goes over the smoke.
    pub fn batches(&self, texture: ParticleTextureId) -> [ParticleBatch<'_>; 2] {
        [
            ParticleBatch { texture, blend: ParticleBlend::Alpha, particles: &self.smoke },
            ParticleBatch { texture, blend: ParticleBlend::Additive, particles: &self.light },
        ]
    }
}

/// Smooth noise around 0.5, the same everywhere.
fn noise(x: f32, y: f32, seed: u32) -> f32 {
    let (i, j) = (x.floor(), y.floor());
    let soft = |t: f32| t * t * (3.0 - 2.0 * t);
    let (u, v) = (soft(x - i), soft(y - j));
    let at = |a: f32, b: f32| chance((i + a) as i32 as u32, ((j + b) as i32 as u32).wrapping_mul(57) ^ seed);
    let row = |b: f32| at(0.0, b) + (at(1.0, b) - at(0.0, b)) * u;
    row(0.0) + (row(1.0) - row(0.0)) * v
}

/// How dense a cloud is at a point of its quad (-1 to 1, y down).
fn density(x: f32, y: f32, seed: u32) -> f32 {
    let rough = [(2.3, 0.6), (4.9, 0.28), (10.0, 0.12)].map(|(f, w)| w * noise(x * f + 40.0, y * f + 40.0, seed)).iter().sum::<f32>();
    let r = x.hypot(y);
    (1.0 - r) * 2.3 + (rough - 0.5) * 1.5
}

/// The four parts of [`Look`] in one picture, each clear at its edge.
pub fn picture() -> TextureImage {
    const N: u32 = 256;
    const HALF: u32 = N / 2;
    let at = |v: u32| (v as f32 + 0.5) / HALF as f32 * 2.0 - 1.0;
    let soft = |a: f32, b: f32, x: f32| {
        let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let cloud = |x: f32, y: f32, seed: u32| {
        let d = density(x, y, seed);
        // Lit from above: bright where it gets thinner upwards.
        let light = (0.7 + 1.0 * (d - density(x - 0.05, y - 0.11, seed)) - 0.1 * y).clamp(0.35, 1.0);
        (light, soft(0.1, 1.0, d) * soft(1.0, 0.8, x.hypot(y)))
    };
    let pixels = (0..N * N).flat_map(|i| {
        let (px, py) = (i % N, i / N);
        let (x, y) = (at(px % HALF), at(py % HALF));
        let r = x.hypot(y);
        let (light, a) = match (px / HALF, py / HALF) {
            (0, 0) => (1.0, soft(1.0, 0.0, r)),
            (1, 0) => cloud(x, y, 1),
            (0, _) => cloud(x, y, 2),
            _ => (1.0, soft(0.5, 0.9, r) * soft(0.98, 0.9, r)),
        };
        let l = (light * 255.0) as u8;
        [l, l, l, (a * 255.0) as u8]
    });
    TextureImage { format: TexFormat::Rgba8, width: N, height: N, mips: vec![pixels.collect()], cube: false }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blast_ends_dark_and_stays_within_bounds() {
        for age in [0.0, 0.05, 0.3, 0.6, 0.75] {
            let mut p = Puffs::default();
            p.blast(Vec3::ZERO, Vec3::Y, age, 0.75, 12.0);
            assert!(p.smoke.iter().chain(&p.light).all(|q| q.color.iter().all(|c| (0.0..=1.1).contains(c)) && q.size.iter().all(|s| *s > 0.0) && Vec3::from_array(q.position).length() < 25.0));
            assert!(p.flat.len().is_multiple_of(3) && p.flat.iter().all(|v| v.position.iter().chain(&v.color).all(|c| c.is_finite())));
        }
        let mut p = Puffs::default();
        p.blast(Vec3::ZERO, Vec3::Y, 0.75, 0.75, 12.0);
        assert!(p.light.is_empty() && p.smoke.iter().all(|q| q.color[3] == 0.0));
    }

    /// The quads have no soft edge where the road cuts them, so nothing may reach into it.
    #[test]
    fn no_cloud_is_cut_by_the_road() {
        // Upright, on a banking, upside down.
        for up in [Vec3::Y, Vec3::new(0.8, 0.6, 0.0), Vec3::NEG_Y] {
            for age in [0.02, 0.1, 0.23, 0.5, 1.2] {
                let mut p = Puffs::default();
                p.blast(Vec3::ZERO, up, age, 1.5, 12.0);
                p.knock(Vec3::ZERO, up, age.min(0.8), 0.9);
                p.skid(Vec3::ZERO, up, 1, age);
                // The picture is clear in the last tenth towards its edge.
                let deep = |q: &Particle| 0.45 * q.size[0] - Vec3::from_array(q.position).dot(up);
                assert!(!p.smoke.is_empty() && p.smoke.iter().all(|q| deep(q) < 1e-3), "{up} {age}");
                let glow = |q: &&Particle| q.axis == [0.0; 3];
                assert!(p.light.iter().filter(glow).all(|q| deep(q) < 0.4), "{up} {age}");
            }
        }
    }

    #[test]
    fn the_smoke_is_dark_and_dense() {
        let mut p = Puffs::default();
        p.blast(Vec3::ZERO, Vec3::Y, 0.6, 1.5, 12.0);
        // Along a line of sight through the middle of the column.
        let seen = p.smoke.iter().fold(1.0, |clear, q| {
            let off = (Vec3::from_array(q.position) - Vec3::Y * 2.5).with_z(0.0).length() / (0.5 * q.size[0]);
            clear * (1.0 - q.color[3] * (1.0 - off).clamp(0.0, 1.0))
        });
        assert!(seen < 0.1, "what is behind it still shows: {seen}");
        assert!(p.smoke.iter().filter(|q| q.color[0] < 0.4).count() > 20);
    }

    #[test]
    fn a_shine_stays_between_the_eye_and_the_sky() {
        let mut p = Puffs::default();
        p.ball(Vec3::Y, 1.0);
        p.rim(Vec3::ZERO, Vec3::Y, 0.6);
        assert!(!p.is_empty());
        for eye in [Vec3::new(0.0, 3.0, -8.0), Vec3::new(8.0, 1.0, 0.0)] {
            let l = p.seen(eye).light;
            assert_eq!(l.len(), 5);
            let spot = Vec3::from_array(l[1].position);
            // In front of the ball as seen from the eye, on its upper half.
            let way = (eye - spot).normalize();
            let past = (Vec3::Y - spot).dot(way);
            assert!(past < 0.0, "hidden by the ball");
            assert!((Vec3::Y - spot - way * past).length() < 1.0, "beside the ball");
            assert!(spot.y > 1.2, "{spot}");
        }
        let mut s = Puffs::default();
        s.shadow(Vec3::ZERO, Vec3::Y, 0.6, 0.8);
        let under = |v: &&RibbonVertex| Vec3::from_array(v.position).length() > 0.6 && v.color[3] > 0.1;
        assert!(s.flat.iter().filter(under).count() > 10, "it is wider than the disc that throws it");
        assert!(s.flat.iter().all(|v| v.color[..3] == [0.0; 3]));
    }

    #[test]
    fn every_part_of_the_picture_is_clear_at_its_edge() {
        let p = picture();
        let (n, a) = (p.width, |x: u32, y: u32| p.mips[0][((y * p.width + x) * 4 + 3) as usize]);
        for i in 0..n {
            for k in [0, n / 2 - 1, n / 2, n - 1] {
                assert!(a(i, k) < 4 && a(k, i) < 4, "{i} {k}");
            }
        }
        for l in [Look::Glow, Look::Cloud, Look::Billow] {
            let [u, v, ..] = l.rect();
            assert!(a((u * n as f32) as u32 + n / 4, (v * n as f32) as u32 + n / 4) > 200);
        }
    }

    #[test]
    fn nothing_hangs_on_the_time_of_day() {
        let mut p = Puffs::default();
        for t in [0.0, 12.3, 86_400.0] {
            p.rolling(Vec3::ZERO, Vec3::Z, Vec3::Y, 0.6, [0.1, 0.9, 0.2], t);
            p.fuse(Vec3::ZERO, t);
            p.glitter(Vec3::ZERO, Vec3::Y, Vec3::NEG_Z, [Vec3::X].into_iter(), t);
            p.skid(Vec3::ZERO, Vec3::Y, 3, t);
        }
        assert!(p.light.iter().all(|q| Vec3::from_array(q.position).length() < 8.0));
        p.clear();
        assert!(p.is_empty());
    }
}
