//! The car in the water: splash, mist, rings, foam, wake, bow wave and drips (pipeline.cpp:2638-2945 `ensureWaterAtlas`,
//! `waterLevelOf`, `waterAroundCar`, `updateWater`, `drawWater`; atlas from waterfx.cpp). Drawn inside the rain pass.

use super::regs::FrameIn;
use glam::Vec3;

/// waterfx.h:15
pub(super) const ATLAS_SIZE: usize = 128;

fn hash(x: i32, y: i32, period: i32, seed: i32) -> f32 {
    let x = x.rem_euclid(period) as u32;
    let y = y.rem_euclid(period) as u32;
    let mut h = x.wrapping_mul(374_761_393).wrapping_add(y.wrapping_mul(668_265_263)).wrapping_add((seed as u32).wrapping_mul(2_246_822_519));
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^= h >> 16;
    (h & 0xFF_FFFF) as f32 / 16_777_216.0
}

fn value_noise(u: f32, v: f32, period: i32, seed: i32) -> f32 {
    let (x, y) = (u * period as f32, v * period as f32);
    let (ix, iy) = (x.floor() as i32, y.floor() as i32);
    let (fx, fy) = (x - ix as f32, y - iy as f32);
    let sx = fx * fx * (3.0 - 2.0 * fx);
    let sy = fy * fy * (3.0 - 2.0 * fy);
    let a = hash(ix, iy, period, seed);
    let b = hash(ix + 1, iy, period, seed);
    let c = hash(ix, iy + 1, period, seed);
    let d = hash(ix + 1, iy + 1, period, seed);
    (a + (b - a) * sx) + ((c + (d - c) * sx) - (a + (b - a) * sx)) * sy
}

fn fbm(u: f32, v: f32, seed: i32) -> f32 {
    0.5 * value_noise(u, v, 4, seed) + 0.3 * value_noise(u, v, 8, seed + 1) + 0.2 * value_noise(u, v, 16, seed + 2)
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

fn droplet(u: f32, v: f32) -> f32 {
    let (x, y) = (u * 2.0 - 1.0, v * 2.0 - 1.0);
    let r = (x * x + y * y).sqrt();
    let body = smooth(1.0, 0.72, r);
    let spot = (-((x + 0.32) * (x + 0.32) + (y + 0.34) * (y + 0.34)) * 34.0).exp();
    let rim = smooth(0.5, 0.9, r) * body;
    (body * 0.5 + spot * 0.9 + rim * 0.35).clamp(0.0, 1.0)
}

fn foam(u: f32, v: f32) -> f32 {
    const G: i32 = 9;
    let (x, y) = (u * G as f32, v * G as f32);
    let (ix, iy) = (x.floor() as i32, y.floor() as i32);
    let (mut f1, mut f2) = (9.0f32, 9.0f32);
    for j in -1..=1 {
        for i in -1..=1 {
            let px = (ix + i) as f32 + 0.15 + 0.7 * hash(ix + i, iy + j, G, 11);
            let py = (iy + j) as f32 + 0.15 + 0.7 * hash(ix + i, iy + j, G, 12);
            let d = ((px - x) * (px - x) + (py - y) * (py - y)).sqrt();
            if d < f1 {
                f2 = f1;
                f1 = d;
            } else if d < f2 {
                f2 = d;
            }
        }
    }
    let walls = smooth(0.32, 0.0, f2 - f1) * 0.75;
    let bubbles = smooth(0.38, 0.1, f1) * 0.55;
    let cover = 0.35 + 0.65 * smooth(0.25, 0.7, fbm(u, v, 21));
    ((walls + bubbles) * cover + 0.18 * cover).clamp(0.0, 1.0)
}

fn ripple(u: f32, v: f32) -> (f32, f32) {
    let e = 1.0 / ATLAS_SIZE as f32;
    let dx = fbm(u + e, v, 31) - fbm(u - e, v, 31);
    let dy = fbm(u, v + e, 31) - fbm(u, v - e, 31);
    ((0.5 + dx * 9.0).clamp(0.0, 1.0), (0.5 + dy * 9.0).clamp(0.0, 1.0))
}

/// waterfx.cpp:124-162 with the built-in pictures: RGBA8 rows top-down, r droplet, g foam, b/a ripple slope x/y.
/// Pictures from files (`textures/water/*.png`) are not read: resource packs are a later step.
pub(super) fn build_atlas() -> Vec<u8> {
    let n = ATLAS_SIZE;
    let mut out = Vec::with_capacity(n * n * 4);
    for y in 0..n {
        for x in 0..n {
            let (u, v) = ((x as f32 + 0.5) / n as f32, (y as f32 + 0.5) / n as f32);
            let (nx, ny) = ripple(u, v);
            out.extend_from_slice(&[byte(droplet(u, v)), byte(foam(u, v)), byte(nx), byte(ny)]);
        }
    }
    out
}

/// pipeline.cpp:2741-2745
fn entry_strength(speed: f32, sin_angle: f32) -> f32 {
    let fast = ((speed - 2.0) / 30.0).clamp(0.0, 1.0);
    fast.powf(0.8) * (0.45 + 0.55 * (sin_angle * 2.2).min(1.0))
}

#[derive(Clone, Copy)]
struct Entry {
    position: Vec3,
    velocity: Vec3,
    strength: f32,
    time: f32,
}

impl Default for Entry {
    fn default() -> Self {
        Entry { position: Vec3::ZERO, velocity: Vec3::ZERO, strength: 0.0, time: -1e9 }
    }
}

/// The measured sea and the probe around the car (pipeline.cpp:4485-4535): what the readback of PS_WaterLevel told.
pub(super) struct Probe {
    pub sea: Option<f32>,
    pub car_water_time: f32,
    pub car_dry_time: f32,
    /// `m_carProbeTime`: when the pending readback was drawn.
    pub probe_time: f32,
}

impl Default for Probe {
    fn default() -> Self {
        Probe { sea: None, car_water_time: -1e9, car_dry_time: -1e9, probe_time: 0.0 }
    }
}

impl Probe {
    /// pipeline.cpp:4491-4516: one readback (`both`: the two pixels' RGBA).
    pub(super) fn take(&mut self, both: [f32; 8]) {
        let around = if both[4] >= 1.0 {
            1
        } else if both[5] >= 6.0 {
            0
        } else {
            -1
        };
        if around == 1 {
            self.car_water_time = self.probe_time;
        }
        if around == 0 {
            self.car_dry_time = self.probe_time;
        }
        if both[1] >= 24.0 && both[3] - both[2] < 0.6 {
            self.sea = Some(both[0] / both[1]);
        }
    }
}

/// pipeline.cpp:2716-2733: the height of the water surface nearest `y`.
pub(super) fn level_of(inp: &FrameIn, sea: Option<f32>, y: f32) -> Option<f32> {
    let measured = inp.water[2] >= 0.0 && inp.water[2] < 0.5 && sea.is_some();
    let mut levels = Vec::with_capacity(2);
    if measured {
        levels.push(sea.expect("measured"));
    } else if inp.water[2] > 0.5 {
        if inp.water[0] > -1e29 {
            levels.push(inp.water[0]);
        }
        if inp.water[1] > -1e29 && inp.water[1] != inp.water[0] {
            levels.push(inp.water[1]);
        }
    }
    let mut level = *levels.first()?;
    for &l in &levels[1..] {
        if (l - y).abs() < (level - y).abs() {
            level = l;
        }
    }
    Some(level)
}

/// TMVS's water state of the car (`m_water*`).
pub(super) struct Water {
    valid: bool,
    inside: bool,
    in_for: f32,
    wake: f32,
    drip: f32,
    exit_time: f32,
    prev: Vec3,
    prev_bottom: f32,
    level_known: bool,
    level: f32,
    entries: [Entry; 4],
    next: usize,
}

impl Default for Water {
    fn default() -> Self {
        Water {
            valid: false,
            inside: false,
            in_for: 0.0,
            wake: 0.0,
            drip: 0.0,
            exit_time: -1e9,
            prev: Vec3::ZERO,
            prev_bottom: 0.0,
            level_known: false,
            level: 0.0,
            entries: [Entry::default(); 4],
            next: 0,
        }
    }
}

/// One frame's water draws: registers c27..c35 and per draw c36 (kind, entry, drip age, ring) with its quad count.
pub(super) struct Draws {
    pub regs: [[f32; 4]; 9],
    /// c22..c26: the splash test's car (pipeline.cpp:2899-2906).
    pub pose: Option<[[f32; 4]; 5]>,
    pub draws: Vec<([f32; 4], u32)>,
}

impl Water {
    /// pipeline.cpp:2737-2742
    fn around_car(probe: &Probe, time: f32) -> bool {
        let (water, dry) = (time - probe.car_water_time, time - probe.car_dry_time);
        if (0.0..2.0).contains(&water) {
            return true;
        }
        !(0.0..2.0).contains(&dry)
    }

    /// pipeline.cpp:2754-2829 (`updateWater`), once per frame on the effects' clock.
    pub(super) fn update(&mut self, inp: &FrameIn, splash: f32, probe: &Probe, dt: f32) {
        if dt <= 1e-4 {
            return;
        }
        let Some(car) = inp.car.filter(|_| splash > 0.0) else {
            self.reset();
            return;
        };
        let w = car.wheels;
        let bottom = car.position.y + car.up.y * w[3];
        let Some(level) = level_of(inp, probe.sea, bottom) else {
            self.reset();
            return;
        };
        self.level_known = true;
        self.level = level;
        let depth = level - bottom;
        let p = car.position;
        let moved = (p - self.prev).length();
        let around = Self::around_car(probe, inp.time);
        if !self.valid || moved > 150.0 * dt + 1.0 {
            self.inside = depth > 0.05 && around;
            self.in_for = 0.0;
            if !self.inside {
                self.wake = 0.0;
            }
        } else if !self.inside && depth > 0.05 && !around {
            // Under the water's height but dry ground around the car: no splash.
        } else if !self.inside && depth > 0.05 {
            let before = level - self.prev_bottom;
            let f = ((0.0 - before) / (depth - before)).clamp(0.0, 1.0);
            let v = (p - self.prev) / dt;
            let speed = v.length();
            if speed > 2.0 {
                let e = &mut self.entries[self.next & 3];
                self.next += 1;
                e.position = self.prev + (p - self.prev) * f;
                e.velocity = v;
                e.position.y = level;
                e.strength = entry_strength(speed, (-v.y).max(0.0) / speed);
                e.time = inp.time;
            }
            self.inside = true;
            self.in_for = 0.0;
        } else if self.inside && depth < -0.05 {
            self.inside = false;
            self.exit_time = inp.time;
            self.drip = (self.in_for / 0.5).min(1.0);
        }
        if self.inside {
            self.in_for += dt;
        }
        let roof_under = depth - 1.0;
        let surfaced = (1.0 - roof_under / 0.3).clamp(0.0, 1.0);
        let target = if self.inside { (depth / 0.35).min(1.0) * surfaced } else { 0.0 };
        self.wake += (target - self.wake) * (dt * 6.0).min(1.0);
        self.prev = p;
        self.prev_bottom = bottom;
        self.valid = true;
    }

    fn reset(&mut self) {
        self.level_known = false;
        self.valid = false;
        self.inside = false;
        self.wake = 0.0;
        self.in_for = 0.0;
    }

    /// pipeline.cpp:2832-2945 (`drawWater`) without the splash test: nothing when no entry is young and the car is
    /// neither in the water nor dripping.
    pub(super) fn draws(&self, inp: &FrameIn, splash: f32) -> Option<Draws> {
        let mut regs = [[0.0f32; 4]; 9];
        let mut any = false;
        for (i, e) in self.entries.iter().enumerate() {
            let age = inp.time - e.time;
            let young = (0.0..6.0).contains(&age) && e.strength > 0.0;
            any |= young;
            regs[1 + i * 2] = [e.position.x, e.position.y, e.position.z, if young { age } else { -1.0 }];
            regs[2 + i * 2] = [e.velocity.x, e.velocity.y, e.velocity.z, e.strength];
        }
        let mut car = inp.car.is_some() && self.level_known;
        let mut level = self.level;
        let mut wake = self.wake;
        let mut drip = self.drip;
        let mut drip_since = inp.time - self.exit_time;
        let mut pose = None;
        if inp.splash_test > 0 {
            // pipeline.cpp:2861-2907: on the water where the ray 0.8 of the way down the screen meets it.
            let t = inp.time % 8.0;
            let (speed, angle, mode) = (24.0f32, 40.0f32.to_radians(), inp.splash_test);
            let tv = super::regs::tmvs_view(&inp.view, &inp.proj);
            let (mut fx, mut fz) = (tv.fwd.x, tv.fwd.z);
            let fl = (fx * fx + fz * fz).sqrt();
            (fx, fz) = if fl > 1e-4 { (fx / fl, fz / fl) } else { (0.0, 1.0) };
            level = level_of(inp, None, inp.water[0]).unwrap_or(0.0);
            let (rx, ry) = ((0.0 - tv.proj[2]) / tv.proj[0], (-0.62 - tv.proj[3]) / tv.proj[1]);
            let ray = tv.right * rx + tv.up * ry + tv.fwd;
            let reach = if ray.y < -0.02 { (level - inp.cam.y) / ray.y } else { 12.0 };
            let along = reach.clamp(4.0, 40.0);
            let spot = Vec3::new(inp.cam.x + ray.x * along, level, inp.cam.z + ray.z * along);
            let run = if mode == 2 { speed * t } else { 0.0 };
            let v = Vec3::new(fx * speed * angle.cos(), -speed * angle.sin(), fz * speed * angle.cos());
            let strength = if mode <= 2 { entry_strength(speed, angle.sin()) } else { 0.0 };
            regs[1] = [spot.x - fx * run, level, spot.z - fz * run, if mode <= 2 { t } else { -1.0 }];
            regs[2] = [v.x, v.y, v.z, strength];
            for i in 1..4 {
                regs[1 + i * 2][3] = -1.0;
            }
            any = mode <= 2;
            wake = if mode == 2 { 1.0 } else { 0.0 };
            drip = if mode == 3 { 1.0 } else { 0.0 };
            drip_since = if mode == 3 { t } else { -1.0 };
            car = true;
            let w = inp.car.map_or([1.7, -1.2, 0.86, -0.35], |c| c.wheels);
            let height = if mode == 3 { 0.9 } else { -0.25 };
            pose = Some([
                [spot.x, level + height - w[3], spot.z, 1.0],
                [fx, 0.0, fz, w[0]],
                [fz, 0.0, -fx, w[1]],
                [0.0, 1.0, 0.0, w[2]],
                [fx * speed, 0.0, fz * speed, w[3]],
            ]);
        }
        if !(0.0..=3.2).contains(&drip_since) {
            drip_since = -1.0;
            drip = 0.0;
        }
        let driving = car && (wake > 0.01 || drip_since >= 0.0);
        if !any && !driving {
            return None;
        }
        regs[0] = [level, splash, wake, drip];
        let mut draws = Vec::new();
        for i in 0..4 {
            if regs[1 + i * 2][3] < 0.0 {
                continue;
            }
            let e = i as f32;
            draws.push(([0.0, e, drip_since, 0.0], 420));
            draws.push(([1.0, e, drip_since, 0.0], 90));
            for ring in 0..3 {
                draws.push(([2.0, e, drip_since, ring as f32], 1));
            }
            draws.push(([3.0, e, drip_since, 0.0], 14));
        }
        if wake > 0.01 && car {
            draws.push(([4.0, 0.0, drip_since, 0.0], 160));
            draws.push(([5.0, 0.0, drip_since, 0.0], 120));
        }
        if drip_since >= 0.0 && car {
            draws.push(([6.0, 0.0, drip_since, 0.0], 120));
        }
        Some(Draws { regs, pose, draws })
    }
}
