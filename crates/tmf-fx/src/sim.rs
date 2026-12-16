//! CPU particle simulation, modelled on `CMotionManagerParticles` (clean-room description in
//! `crates/tmf-fx/NOTIZEN.md`).
//!
//! Emission happens in [`ParticleSystem::update`] at integer millisecond times (call it once per
//! physics tick); every particle keeps its birth parameters and is evaluated in closed form at
//! any render time ([`ParticleSystem::frame`]): position and speed under constant vertical
//! acceleration with linear drag, size, colour and transparency from the life fraction. So
//! the particles do not depend on the frame rate, and the same input sequence gives the same
//! particles.

use std::cell::RefCell;
use std::f32::consts::PI;
use std::sync::Mutex;

use crate::curve::Envelope;
use crate::math::{self, M3, Rng, V3, add, dot, len, lerp, mat_mul, mat_vec, scale, sub};
use crate::model::{Atlas, BirthPos, BirthStep, GradientUse, MultiStateRenderMode, ParticleKind, ParticleModel, ParticleType, TypeTexture};
use crate::output::{Billboard, BillboardBatch, Blend, FxCamera, FxFrame, FxTexture, RibbonBatch, RibbonVertex};

const DEG: f32 = PI / 180.0;
/// A gap longer than this restarts periodic emission instead of filling it (as the game).
const MAX_GAP_MS: i64 = 5000;
const DEFAULT_PERIOD_MS: i64 = 20;

/// Emitter frame and parameters (`SEmitParams`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EmitParams {
    /// Emitter axes in world space; particles leave along local +Z, ribbons span local X.
    pub rot: M3,
    pub pos: V3,
    pub zone_scale: V3,
    /// World velocity added to every new particle.
    pub speed: V3,
    /// 0…1, mapped by the type's `intensity_filter`.
    pub intensity: f32,
    pub color: [f32; 3],
}

impl Default for EmitParams {
    fn default() -> Self {
        Self {
            rot: math::IDENTITY,
            pos: [0.0; 3],
            zone_scale: [1.0; 3],
            speed: [0.0; 3],
            intensity: 1.0,
            color: [1.0; 3],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EmitterId(pub usize);

/// Free slot / no predecessor.
const NONE: u64 = u64::MAX;

/// What every frame reads of every particle (motion, life, linking, cull bound); kept apart from
/// [`Cold`] so the pass over all particles touches as little memory as possible.
#[derive(Debug, Clone, Copy)]
struct Hot {
    serial: u64,
    prev: u64,
    birth_ms: i64,
    death_ms: i64,
    pos0: V3,
    vel0: V3,
    accel_y: f32,
    friction: f32,
    /// With friction: `1/friction` and the terminal vertical speed `accel_y/friction`.
    inv_k: f32,
    term_y: f32,
    /// Upper bound of the distance from the position to any point of the quad or strip end.
    reach: f32,
}

const FREE: Hot = Hot {
    serial: NONE,
    prev: NONE,
    birth_ms: 0,
    death_ms: 0,
    pos0: [0.0; 3],
    vel0: [0.0; 3],
    accel_y: 0.0,
    friction: 0.0,
    inv_k: 0.0,
    term_y: 0.0,
    reach: 0.0,
};

/// Consecutive serials whose trajectories share one bounding box, so a frame can skip them
/// all with one test when the box lies behind the camera.
const BLOCK: u64 = 32;

#[derive(Debug, Clone, Copy)]
struct Block {
    /// First serial of the block; [`NONE`] while unused.
    base: u64,
    /// Box around every position the block's particles take during their lives.
    lo: V3,
    hi: V3,
    /// Largest particle reach in the block.
    reach: f32,
}

const UNUSED_BLOCK: Block = Block { base: NONE, lo: [f32::MAX; 3], hi: [f32::MIN; 3], reach: 0.0 };

impl Block {
    fn behind(&self, cam: &FxCamera) -> bool {
        let f = cam.forward;
        let centre = scale(add(self.lo, self.hi), 0.5);
        let half = scale(sub(self.hi, self.lo), 0.5);
        let extent = half[0] * f[0].abs() + half[1] * f[1].abs() + half[2] * f[2].abs();
        dot(sub(centre, cam.position), f) + extent + self.reach + CULL_SLACK < 0.0
    }
}

/// Box around `position(h, τ)` for τ in [0, life_s].
fn trajectory_box(h: &Hot, life_s: f32) -> (V3, V3) {
    let mut lo = h.pos0;
    let mut hi = h.pos0;
    let mut widen = |axis: usize, a: f32, b: f32| {
        lo[axis] += a.min(b);
        hi[axis] += a.max(b);
    };
    if h.friction > 1e-6 {
        // pos0 + term·τ + (vel0 − term)·decay with decay in [0, min(τ, 1/k)].
        let d = life_s.min(h.inv_k);
        let w = sub(h.vel0, [0.0, h.term_y, 0.0]);
        for (axis, w) in w.into_iter().enumerate() {
            widen(axis, 0.0, w * d);
        }
        widen(1, 0.0, h.term_y * life_s);
    } else {
        for axis in [0, 2] {
            widen(axis, 0.0, h.vel0[axis] * life_s);
        }
        let y = |t: f32| h.vel0[1] * t + 0.5 * h.accel_y * t * t;
        let (mut a, mut b) = (0.0f32.min(y(life_s)), 0.0f32.max(y(life_s)));
        if h.accel_y != 0.0 {
            let t = -h.vel0[1] / h.accel_y;
            if t > 0.0 && t < life_s {
                a = a.min(y(t));
                b = b.max(y(t));
            }
        }
        widen(1, a, b);
    }
    (lo, hi)
}

/// Read only for particles that are drawn.
#[derive(Debug, Clone, Copy, Default)]
struct Cold {
    size: [f32; 2],
    color: [f32; 3],
    transparency: f32,
    roll0: f32,
    roll_speed: f32,
    intensity: f32,
    uv_rect: [f32; 4],
    axis_x: V3,
    tex_v: f32,
}

/// Evaluated particle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PartState {
    pub pos: V3,
    pub size: [f32; 2],
    pub color: [f32; 4],
    pub roll: f32,
}

struct Group {
    ty: ParticleType,
    texture: FxTexture,
    /// Constant factor of the material on the vertex colour.
    tint: [f32; 4],
    blend: Blend,
    emitter: usize,
    /// Ring indexed by `serial % capacity`.
    hot: Vec<Hot>,
    cold: Vec<Cold>,
    /// Ring indexed by `serial / BLOCK % len`; long enough for every block of the live window.
    blocks: Vec<Block>,
    next_serial: u64,
    /// No particle older than this serial is alive: iteration covers only the window
    /// `oldest..next_serial`, not the whole (often mostly empty) ring.
    oldest: u64,
    /// Bound of the size envelopes: with a particle's base size it bounds how far its quad or
    /// strip reaches from its position (for skipping particles behind the camera).
    size_env_max: f32,
    /// Emitter record of the group: time and parameters of the last emission, and whether the
    /// next particle starts a new strip.
    last_ms: i64,
    last: EmitParams,
    first: bool,
    last_serial: Option<u64>,
}

impl Group {
    /// Calls `visit` with the slots of the live particles in serial order, skipping blocks that
    /// lie behind the camera. Strips (`keep_first`) still visit the first particle of a skipped
    /// block: its link to the previous block may be visible.
    fn for_each_candidate(&self, cam: &FxCamera, keep_first: bool, mut visit: impl FnMut(usize)) {
        let cap = self.hot.len();
        let nb = self.blocks.len() as u64;
        let mut serial = self.oldest;
        while serial < self.next_serial {
            let end = ((serial / BLOCK + 1) * BLOCK).min(self.next_serial);
            let b = &self.blocks[(serial / BLOCK % nb) as usize];
            let stop = if b.base == serial / BLOCK * BLOCK && b.behind(cam) {
                if !keep_first {
                    serial = end;
                    continue;
                }
                serial + 1
            } else {
                end
            };
            let mut slot = (serial % cap as u64) as usize;
            for s in serial..stop {
                if self.hot[slot].serial == s {
                    visit(slot);
                }
                slot += 1;
                if slot == cap {
                    slot = 0;
                }
            }
            serial = end;
        }
    }

    /// Slot of the live predecessor of the particle in `slot`; usually the slot before it.
    fn prev_of(&self, slot: usize) -> Option<usize> {
        let prev = self.hot[slot].prev;
        let before = if slot == 0 { self.hot.len() - 1 } else { slot - 1 };
        if prev != NONE && self.hot[before].serial == prev {
            return Some(before);
        }
        self.get(prev)
    }

    /// Slot of a live particle.
    fn get(&self, serial: u64) -> Option<usize> {
        let i = (serial % self.hot.len() as u64) as usize;
        (serial != NONE && self.hot[i].serial == serial).then_some(i)
    }

    /// Slots of the live particles in serial order: the window as (at most) two runs of the ring.
    fn live(&self) -> impl Iterator<Item = usize> + '_ {
        let cap = self.hot.len();
        let n = (self.next_serial - self.oldest) as usize;
        let start = (self.oldest % cap as u64) as usize;
        let first = n.min(cap - start);
        let (oldest, next) = (self.oldest, self.next_serial);
        let live = move |(i, h): (usize, &Hot)| (h.serial >= oldest && h.serial < next).then_some(i);
        let head = self.hot[start..start + first].iter().enumerate().map(move |(i, h)| (start + i, h));
        head.chain(self.hot[..n - first].iter().enumerate()).filter_map(live)
    }
}

struct Emitter {
    active: bool,
    params: EmitParams,
    trigger: bool,
}

/// Particles of any number of emitters.
pub struct ParticleSystem {
    groups: Vec<Group>,
    emitters: Vec<Emitter>,
    rng: Rng,
    now_ms: i64,
    /// Vectors of earlier frames handed back by [`recycle`](Self::recycle): fresh large buffers
    /// every frame cost page faults.
    pool: Mutex<Pool>,
    /// Batch order keys: per group the mean camera depth of all its live particles, refreshed
    /// for a few groups per frame (a full pass costs as much as the rest of the frame).
    order: Mutex<Order>,
}

#[derive(Default)]
struct Order {
    keys: Vec<Option<f32>>,
    next: usize,
}

/// Order keys refreshed per frame besides those of groups that just got particles.
const ORDER_REFRESH: usize = 2;

#[derive(Default)]
struct Pool {
    ribbons: Vec<Vec<RibbonVertex>>,
    billboards: Vec<Vec<Billboard>>,
}

impl ParticleSystem {
    pub fn new(seed: u64) -> Self {
        Self {
            groups: Vec::new(),
            emitters: Vec::new(),
            rng: Rng::new(seed),
            now_ms: 0,
            pool: Mutex::default(),
            order: Mutex::default(),
        }
    }

    /// Adds an emitter that spawns every particle type of `model`. `textures[i]` is the texture
    /// of type `i` (see [`crate::model::resolve_type_texture`]); missing entries stay unresolved.
    pub fn add_emitter(&mut self, model: &ParticleModel, textures: &[TypeTexture]) -> EmitterId {
        let id = self.emitters.len();
        self.emitters.push(Emitter {
            active: false,
            params: EmitParams::default(),
            trigger: false,
        });
        for (i, ty) in model.types.iter().enumerate() {
            let cap = ty.max_particle_count.clamp(1, 20_000) as usize;
            self.groups.push(Group {
                texture: FxTexture {
                    material: ty.material_path.clone(),
                    texture: textures.get(i).and_then(|t| t.path.clone()),
                },
                tint: textures.get(i).map_or([1.0; 4], |t| t.tint),
                blend: blend_for(ty),
                ty: ty.clone(),
                emitter: id,
                hot: vec![FREE; cap],
                cold: vec![Cold::default(); cap],
                blocks: vec![UNUSED_BLOCK; cap.div_ceil(BLOCK as usize) + 2],
                next_serial: 0,
                oldest: 0,
                size_env_max: size_env_max(ty),
                last_ms: 0,
                last: EmitParams::default(),
                first: true,
                last_serial: None,
            });
        }
        EmitterId(id)
    }

    /// State used by the next [`update`](Self::update).
    pub fn set_emitter(&mut self, id: EmitterId, active: bool, params: EmitParams) {
        let e = &mut self.emitters[id.0];
        e.active = active;
        e.params = params;
    }

    /// Fires the splash types (`Splash`, `SplashSimple`) of an emitter at the next update.
    pub fn trigger(&mut self, id: EmitterId) {
        self.emitters[id.0].trigger = true;
    }

    /// Removes every particle (restart, respawn); emitters stay.
    pub fn clear(&mut self) {
        for g in &mut self.groups {
            g.hot.iter_mut().for_each(|h| *h = FREE);
            g.blocks.iter_mut().for_each(|b| *b = UNUSED_BLOCK);
            g.oldest = g.next_serial;
            g.first = true;
            g.last_serial = None;
        }
    }

    pub fn now_ms(&self) -> i64 {
        self.now_ms
    }

    /// Textures of all groups (repeats included), e.g. to upload them before the first frame.
    pub fn textures(&self) -> impl Iterator<Item = &FxTexture> + '_ {
        self.groups.iter().map(|g| &g.texture)
    }

    pub fn live_count(&self) -> usize {
        self.groups.iter().map(|g| g.live().count()).sum()
    }

    /// Emits for the time `now_ms` and drops dead particles. Times must not go backwards
    /// (call [`clear`](Self::clear) and continue at the new time instead).
    pub fn update(&mut self, now_ms: i64) {
        self.now_ms = now_ms;
        for gi in 0..self.groups.len() {
            let e = &self.emitters[self.groups[gi].emitter];
            let (active, params, trigger) = (e.active, e.params, e.trigger);
            self.emit_group(gi, now_ms, active, params, trigger);
        }
        for e in &mut self.emitters {
            e.trigger = false;
        }
        for g in &mut self.groups {
            g.oldest = g.oldest.max(g.next_serial.saturating_sub(g.hot.len() as u64));
            let cap = g.hot.len() as u64;
            for serial in g.oldest..g.next_serial {
                let h = &mut g.hot[(serial % cap) as usize];
                if h.serial == serial && h.death_ms <= now_ms {
                    *h = FREE;
                }
            }
            while g.oldest < g.next_serial && g.get(g.oldest).is_none() {
                g.oldest += 1;
            }
        }
    }

    fn emit_group(&mut self, gi: usize, now: i64, active: bool, p: EmitParams, trigger: bool) {
        let step = self.groups[gi].ty.birth_step;
        if matches!(step, BirthStep::Splash | BirthStep::SplashSimple) {
            if trigger {
                let n = self.groups[gi].ty.splash.part_count;
                for _ in 0..n {
                    let q = if step == BirthStep::Splash { self.splash_params(gi, &p) } else { p };
                    self.emit_one(gi, now, &q);
                }
                self.groups[gi].first = true;
            }
            return;
        }
        if !active {
            self.groups[gi].first = true;
            return;
        }
        let g = &self.groups[gi];
        let (first, last_ms, last) = (g.first, g.last_ms, g.last);
        let min_dist = g.ty.birth_min_dist;
        match step {
            BirthStep::Active => self.emit_one(gi, now, &p),
            BirthStep::MinDist => {
                if first || len(sub(p.pos, last.pos)) > min_dist {
                    self.emit_one(gi, now, &p);
                }
            }
            BirthStep::FixedDist => {
                if first {
                    self.emit_one(gi, now, &p);
                    return;
                }
                let d = len(sub(p.pos, last.pos));
                if d <= 1e-6 || min_dist <= 0.0 {
                    return;
                }
                let n = (d / min_dist).round() as u32;
                for k in 1..=n {
                    let f = (k as f32 * min_dist / d).min(1.0);
                    let t = last_ms + ((now - last_ms) * k as i64) / n as i64;
                    let q = EmitParams {
                        pos: lerp(last.pos, p.pos, f),
                        ..p
                    };
                    self.emit_one(gi, t, &q);
                }
            }
            BirthStep::FixedPeriod => {
                if first || now <= last_ms || now - last_ms >= MAX_GAP_MS {
                    if first {
                        self.emit_one(gi, now, &p);
                    } else {
                        let g = &mut self.groups[gi];
                        g.last_ms = now;
                        g.last = p;
                    }
                    return;
                }
                let period = match (self.groups[gi].ty.birth_period * 1000.0).round() as i64 {
                    x if x > 0 => x,
                    _ => DEFAULT_PERIOD_MS,
                };
                let span = now - last_ms;
                let mut t = last_ms;
                for _ in 0..span / period {
                    t += period;
                    let f = (t - last_ms) as f32 / span as f32;
                    let q = EmitParams {
                        pos: lerp(last.pos, p.pos, f),
                        ..p
                    };
                    self.emit_one(gi, t, &q);
                }
            }
            BirthStep::Splash | BirthStep::SplashSimple => unreachable!(),
        }
    }

    /// Per-particle frame of a radial splash: start on a ring around the emitter, thrown
    /// outwards and up by `speed_angle_y`.
    fn splash_params(&mut self, gi: usize, p: &EmitParams) -> EmitParams {
        let s = self.groups[gi].ty.splash;
        let az = self.rng.unit() * 2.0 * PI;
        let r = s.radius * (1.0 + s.radius_variation * self.rng.sym());
        let elev = self.rng.vary(s.speed_angle_y, s.speed_angle_variation) * DEG;
        let v = self.rng.vary(s.velocity, s.velocity_variation).max(0.0);
        let center = s.speed_center_scale_min + (s.speed_center_scale_max - s.speed_center_scale_min) * self.rng.unit();
        let out = mat_vec(&p.rot, [az.cos(), 0.0, az.sin()]);
        let up = p.rot[1];
        let dir = add(scale(out, elev.cos()), scale(up, elev.sin()));
        EmitParams {
            pos: add(p.pos, scale(out, r)),
            speed: add(scale(p.speed, center), scale(dir, v)),
            ..*p
        }
    }

    fn emit_one(&mut self, gi: usize, t: i64, p: &EmitParams) {
        let rng = &mut self.rng;
        let g = &mut self.groups[gi];
        let ty = &g.ty;
        let life_ms = (rng.vary(ty.life, ty.life_variation) * 1000.0).round().max(1.0) as i64;
        let accel_y = rng.vary(ty.weight, ty.weight_variation);
        let pitch = rng.vary(ty.pitch, ty.pitch_variation) * DEG;
        let yaw = rng.vary(ty.yaw, ty.yaw_variation) * DEG;
        let roll0 = rng.vary(ty.roll, ty.roll_variation) * DEG;
        let rot = mat_mul(&p.rot, &mat_mul(&math::rot_y(yaw), &math::rot_x(pitch)));
        let zone = p.zone_scale;
        let local = match ty.birth_pos_type {
            BirthPos::Fixed => ty.birth_pos,
            BirthPos::RandomInZone => [rng.sym() * zone[0], rng.sym() * zone[1], rng.sym() * zone[2]],
            BirthPos::ScaleZone => math::mul(ty.birth_pos, zone),
            BirthPos::RandomInEllipsoid => loop {
                let v = [rng.sym(), rng.sym(), rng.sym()];
                if dot(v, v) <= 1.0 {
                    break math::mul(v, zone);
                }
            },
            BirthPos::RandomOnCircleXY => {
                let a = rng.unit() * 2.0 * PI;
                [a.cos() * zone[0], a.sin() * zone[1], 0.0]
            }
        };
        let pos0 = add(p.pos, mat_vec(&p.rot, local));
        let size = if ty.size_use_emission_zone {
            let s = ty.size_emission_zone_scale * zone[0];
            [s, s]
        } else {
            let s = rng.vary(ty.size, ty.size_variation);
            [s * ty.ratio_xy, s]
        };
        let roll_speed = rng.vary(ty.roll_speed, ty.roll_speed_variation);
        let ff_scale = if ty.fluid_friction_use_intensity {
            (1.0 - ty.fluid_friction_intensity_base) * p.intensity + ty.fluid_friction_intensity_base
        } else {
            1.0
        };
        let friction = rng.vary(ty.fluid_friction, ty.fluid_friction_variation) * ff_scale;
        let v = rng.vary(ty.velocity, ty.velocity_variation);
        let vel0 = add(mat_vec(&rot, [0.0, 0.0, v]), p.speed);
        let color = match ty.gradient_use {
            GradientUse::ColorOverLife => p.color,
            GradientUse::RandomConstantColor => math::mul(ty.color_gradient.eval(rng.unit()), p.color),
        };
        let atlas = match ty.atlas {
            Atlas::None => None,
            Atlas::Fixed => Some(ty.atlas_fixed_index),
            Atlas::Random => Some(rng.below(ty.atlas_dim[0] * ty.atlas_dim[1])),
        };
        let intensity = ty.intensity_filter.eval(p.intensity);
        let cap = g.hot.len() as u64;
        let prev = if g.first { None } else { g.last_serial.and_then(|s| g.get(s)) };
        let tex_v = prev.map_or(0.0, |q| g.cold[q].tex_v + len(sub(pos0, g.hot[q].pos0)) * ty.u_scale_dist);
        let axis_x = p.rot[0];
        let base_size = size[0].abs().max(size[1].abs()) * if ty.size_use_intensity { intensity.abs() } else { 1.0 };
        let reach = if is_ribbon(ty) {
            g.size_env_max * base_size * len(axis_x)
        } else {
            let [rx, ry] = ty.ref_pos;
            g.size_env_max * base_size * 0.5 * SPRITE_SIZE_SCALE * (2.0 + rx.abs() + ry.abs())
        };
        let serial = g.next_serial;
        g.next_serial += 1;
        let slot = (serial % cap) as usize;
        g.hot[slot] = Hot {
            serial,
            prev: prev.map_or(NONE, |q| g.hot[q].serial),
            birth_ms: t,
            death_ms: t + life_ms,
            pos0,
            vel0,
            accel_y,
            friction,
            inv_k: if friction > 1e-6 { 1.0 / friction } else { 0.0 },
            term_y: if friction > 1e-6 { accel_y * (1.0 / friction) } else { 0.0 },
            reach,
        };
        g.cold[slot] = Cold {
            size,
            color,
            transparency: ty.transparency,
            roll0,
            roll_speed,
            intensity,
            uv_rect: uv_rect(ty, atlas),
            axis_x,
            tex_v,
        };
        let (lo, hi) = trajectory_box(&g.hot[slot], life_ms as f32 / 1000.0);
        let nb = g.blocks.len() as u64;
        let base = serial / BLOCK * BLOCK;
        let b = &mut g.blocks[(serial / BLOCK % nb) as usize];
        if b.base != base {
            *b = Block { base, ..UNUSED_BLOCK };
        }
        for axis in 0..3 {
            b.lo[axis] = b.lo[axis].min(lo[axis]);
            b.hi[axis] = b.hi[axis].max(hi[axis]);
        }
        b.reach = b.reach.max(reach);
        g.last_serial = Some(serial);
        g.first = false;
        g.last_ms = t;
        g.last = *p;
    }

    /// Billboards and ribbons at render time `time_ms` (may lie between two updates; particles
    /// born later are skipped). Particles that lie entirely behind the camera are left out.
    pub fn frame(&self, time_ms: f64, camera: &FxCamera) -> FxFrame {
        let buffers: Vec<Buffer> = {
            let mut pool = self.pool.lock().unwrap_or_else(|e| e.into_inner());
            self.groups
                .iter()
                .map(|g| match (g.next_serial == g.oldest, is_ribbon(&g.ty)) {
                    (true, _) => Buffer::None,
                    (false, true) => Buffer::Ribbon(pool.ribbons.pop().unwrap_or_default()),
                    (false, false) => Buffer::Billboards(pool.billboards.pop().unwrap_or_default()),
                })
                .collect()
        };
        let mut order = self.order.lock().unwrap_or_else(|e| e.into_inner());
        let order = &mut *order;
        order.keys.resize(self.groups.len(), None);
        for _ in 0..ORDER_REFRESH.min(self.groups.len()) {
            order.next = (order.next + 1) % self.groups.len();
            order.keys[order.next] = None;
        }
        for (g, key) in self.groups.iter().zip(&mut order.keys) {
            if g.next_serial == g.oldest {
                *key = None;
            } else if key.is_none() {
                *key = Some(mean_depth(g, time_ms, camera));
            }
        }
        let parts = self.groups.iter().zip(buffers).map(|(g, b)| group_frame(g, time_ms, camera, b));
        let mut out = FxFrame::default();
        let mut sorted: Vec<(f32, BillboardBatch)> = Vec::new();
        let mut spare = Vec::new();
        for (part, key) in parts.zip(&order.keys) {
            match part {
                GroupFrame::Ribbon(r) => out.ribbons.push(r),
                GroupFrame::Billboards(b) => sorted.push((key.unwrap_or(0.0), b)),
                GroupFrame::Empty(b) => spare.push(b),
            }
        }
        sorted.sort_by(|a, b| b.0.total_cmp(&a.0));
        out.billboards = sorted.into_iter().map(|s| s.1).collect();
        let mut pool = self.pool.lock().unwrap_or_else(|e| e.into_inner());
        for b in spare {
            match b {
                Buffer::Ribbon(v) => pool.ribbons.push(v),
                Buffer::Billboards(v) => pool.billboards.push(v),
                Buffer::None => {}
            }
        }
        out
    }

    /// Hands a frame's vectors back for reuse by the next [`frame`](Self::frame) (optional).
    pub fn recycle(&self, frame: FxFrame) {
        let mut pool = self.pool.lock().unwrap_or_else(|e| e.into_inner());
        pool.ribbons.extend(frame.ribbons.into_iter().map(|r| r.vertices));
        pool.billboards.extend(frame.billboards.into_iter().map(|b| b.billboards));
    }
}

enum GroupFrame {
    Ribbon(RibbonBatch),
    Billboards(BillboardBatch),
    /// Nothing to draw; the unused buffer goes back to the pool.
    Empty(Buffer),
}

/// Output vector lent to a group for one frame.
enum Buffer {
    None,
    Ribbon(Vec<RibbonVertex>),
    Billboards(Vec<Billboard>),
}

type SortScratch = (Vec<Billboard>, Vec<(f32, u32)>);

thread_local! {
    /// Unsorted billboards and their (depth, index) keys, reused across frames per thread.
    static SORT_SCRATCH: RefCell<SortScratch> = const { RefCell::new((Vec::new(), Vec::new())) };
}

fn group_frame(g: &Group, time_ms: f64, camera: &FxCamera, buffer: Buffer) -> GroupFrame {
    match buffer {
        Buffer::Ribbon(mut vertices) => {
            vertices.clear();
            ribbon_vertices(g, time_ms, camera, &mut vertices);
            if vertices.is_empty() {
                return GroupFrame::Empty(Buffer::Ribbon(vertices));
            }
            GroupFrame::Ribbon(RibbonBatch {
                texture: g.texture.clone(),
                blend: g.blend,
                vertices,
            })
        }
        Buffer::Billboards(mut out) => {
            out.clear();
            SORT_SCRATCH.with_borrow_mut(|(billboards, depth)| billboard_frame(g, time_ms, camera, billboards, depth, out))
        }
        Buffer::None => GroupFrame::Empty(Buffer::None),
    }
}

fn billboard_frame(
    g: &Group,
    time_ms: f64,
    camera: &FxCamera,
    billboards: &mut Vec<Billboard>,
    depth: &mut Vec<(f32, u32)>,
    mut out: Vec<Billboard>,
) -> GroupFrame {
    billboards.clear();
    depth.clear();
    g.for_each_candidate(camera, false, |i| {
        let h = &g.hot[i];
        let Some((age_ms, tau)) = age(h, time_ms) else { return };
        if surely_behind(h, tau, camera) {
            return;
        }
        let pos = position(h, tau);
        let d = dot(sub(pos, camera.position), camera.forward);
        if d < -h.reach {
            return;
        }
        let c = &g.cold[i];
        let s = appearance(&g.ty, c, &Kinematics { frac: life_fraction(h, age_ms), tau, pos });
        depth.push((d, billboards.len() as u32));
        billboards.push(billboard(&g.ty, c, &s, camera));
    });
    if billboards.is_empty() {
        return GroupFrame::Empty(Buffer::Billboards(out));
    }
    if g.blend == Blend::Alpha {
        depth.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        out.extend(depth.iter().map(|&(_, i)| billboards[i as usize]));
    } else {
        out.extend_from_slice(billboards);
    }
    GroupFrame::Billboards(BillboardBatch {
        texture: g.texture.clone(),
        blend: g.blend,
        billboards: out,
    })
}

/// Mean camera depth of every live billboard particle of the group, those behind the camera
/// included (the batch order key; the game sorts a group by all of its particles too).
fn mean_depth(g: &Group, time_ms: f64, camera: &FxCamera) -> f32 {
    if is_ribbon(&g.ty) {
        return 0.0;
    }
    let (mut sum, mut n) = (0.0f32, 0usize);
    for i in g.live() {
        let h = &g.hot[i];
        if let Some((_, tau)) = age(h, time_ms) {
            sum += dot(sub(position(h, tau), camera.position), camera.forward);
            n += 1;
        }
    }
    sum / n.max(1) as f32
}

/// Light trails are the only additive models; everything else blends with alpha.
fn blend_for(ty: &ParticleType) -> Blend {
    let lit = ty.multi_state_render_mode == MultiStateRenderMode::LightTrail && ty.kind == ParticleKind::MultiState;
    if lit || ty.material.as_deref().is_some_and(|m| m.to_ascii_lowercase().contains("lighttrail")) {
        Blend::Additive
    } else {
        Blend::Alpha
    }
}

/// Every multi-state mode is a strip between consecutive particles; the water splash one too
/// (the original builds it from four vertices per particle across the emitter X axis).
fn is_ribbon(ty: &ParticleType) -> bool {
    ty.kind == ParticleKind::MultiState
}

// Closed-form particle state at `time_ms`: [`age`] (`None` before birth or after death),
// [`position`], then [`appearance`]; the split lets particles behind the camera stop early.

/// Life fraction, age (s) and position.
#[derive(Clone, Copy)]
struct Kinematics {
    frac: f32,
    tau: f32,
    pos: V3,
}

/// Age as (ms, s); `None` before birth or after death.
fn age(h: &Hot, time_ms: f64) -> Option<(f64, f32)> {
    let age_ms = time_ms - h.birth_ms as f64;
    let life_ms = (h.death_ms - h.birth_ms) as f64;
    if age_ms < 0.0 || age_ms >= life_ms {
        return None;
    }
    Some((age_ms, (age_ms / 1000.0) as f32))
}

fn life_fraction(h: &Hot, age_ms: f64) -> f32 {
    (age_ms / (h.death_ms - h.birth_ms) as f64) as f32
}

fn position(b: &Hot, tau: f32) -> V3 {
    // Particles at rest (marks) skip the exponential; the formula would give `pos0` exactly.
    if b.accel_y == 0.0 && b.vel0 == [0.0; 3] {
        b.pos0
    } else if b.friction > 1e-6 {
        let k = b.friction;
        let term = [0.0, b.term_y, 0.0];
        let decay = (1.0 - (-k * tau).exp()) / k;
        add(add(b.pos0, scale(term, tau)), scale(sub(b.vel0, term), decay))
    } else {
        add(add(b.pos0, scale(b.vel0, tau)), scale([0.0, b.accel_y, 0.0], 0.5 * tau * tau))
    }
}

/// Margin (m) for float rounding between [`surely_behind`] and the exact depth.
const CULL_SLACK: f32 = 0.05;

/// Whether the particle is behind the camera by more than its reach, decided without the
/// exponential of [`position`]: the friction decay (1 − e^(−k·τ))/k lies in [0, min(τ, 1/k)], which
/// bounds the depth from above. `false` means "evaluate exactly", not "visible".
fn surely_behind(h: &Hot, tau: f32, cam: &FxCamera) -> bool {
    if h.friction <= 1e-6 {
        return false;
    }
    let f = cam.forward;
    let term = h.term_y * f[1];
    let rest = dot(h.vel0, f) - term;
    let bound = dot(sub(h.pos0, cam.position), f) + term * tau + (rest * tau.min(h.inv_k)).max(0.0);
    bound + CULL_SLACK < -h.reach
}

/// A strip end: its state is filled in only as far as needed.
#[derive(Clone, Copy)]
struct End {
    age_ms: f64,
    tau: f32,
    far_behind: bool,
    pos: Option<V3>,
    look: Option<PartState>,
}

impl End {
    fn new(h: &Hot, time_ms: f64, cam: &FxCamera) -> Option<End> {
        let (age_ms, tau) = age(h, time_ms)?;
        Some(End { age_ms, tau, far_behind: surely_behind(h, tau, cam), pos: None, look: None })
    }

    fn pos(&mut self, h: &Hot) -> V3 {
        *self.pos.get_or_insert_with(|| position(h, self.tau))
    }

    fn look(&mut self, ty: &ParticleType, h: &Hot, c: &Cold) -> PartState {
        if let Some(l) = self.look {
            return l;
        }
        let k = Kinematics { frac: life_fraction(h, self.age_ms), tau: self.tau, pos: self.pos(h) };
        *self.look.insert(appearance(ty, c, &k))
    }
}

fn appearance(ty: &ParticleType, b: &Cold, k: &Kinematics) -> PartState {
    let Kinematics { frac, tau, pos } = *k;
    let int_scale = |use_it: bool| if use_it { b.intensity } else { 1.0 };
    let e = ty.size_over_life.eval(frac);
    let ex = if ty.size_use_size_x { ty.size_x_over_life.eval(frac) } else { e };
    let si = int_scale(ty.size_use_intensity);
    let size = [ex * b.size[0] * si, e * b.size[1] * si];
    let mut rgb = match ty.gradient_use {
        GradientUse::ColorOverLife => math::mul(ty.color_gradient.eval(frac), b.color),
        GradientUse::RandomConstantColor => b.color,
    };
    if ty.color_use_intensity {
        rgb = scale(rgb, b.intensity);
    }
    let alpha = (b.transparency * int_scale(ty.transparency_use_intensity) * ty.transparency_over_life.eval(frac)).clamp(0.0, 1.0);
    if ty.color_modulate_with_transparency {
        rgb = scale(rgb, alpha);
    }
    PartState {
        pos,
        size,
        color: [rgb[0], rgb[1], rgb[2], alpha],
        roll: b.roll0 + b.roll_speed * tau,
    }
}

/// Largest |value| of the size envelopes in use (they interpolate linearly between their keys).
fn size_env_max(ty: &ParticleType) -> f32 {
    let m = |e: &crate::curve::Envelope| e.values.iter().fold(0.0f32, |a, v| a.max(v.abs()));
    if ty.size_use_size_x { m(&ty.size_over_life).max(m(&ty.size_x_over_life)) } else { m(&ty.size_over_life) }
}

fn uv_rect(ty: &ParticleType, atlas: Option<u32>) -> [f32; 4] {
    let Some(i) = atlas else {
        return [0.0, 0.0, 1.0, 1.0];
    };
    let [dx, dy] = ty.atlas_dim;
    let (cx, cy) = ((i % dx) as f32, ((i / dx) % dy) as f32);
    let (w, h) = (1.0 / dx as f32, 1.0 / dy as f32);
    [cx * w, cy * h, (cx + 1.0) * w, (cy + 1.0) * h]
}

/// Full quad extent per unit of particle size: the original's sprite loader
/// offsets the corners by ±0.5·size along half camera axes, so a quad is
/// `size` wide (ribbons, by contrast, span ±size).
pub const SPRITE_SIZE_SCALE: f32 = 1.0;

/// `ref_pos` (quad space, −1…1) is the point of the quad that sits at the particle position,
/// so the centre moves by `−ref_pos · half extent` in the (rolled) camera plane.
fn billboard(ty: &ParticleType, p: &Cold, s: &PartState, cam: &FxCamera) -> Billboard {
    let (sn, cs) = s.roll.sin_cos();
    let right = add(scale(cam.right, cs), scale(cam.up, sn));
    let up = sub(scale(cam.up, cs), scale(cam.right, sn));
    let half = [0.5 * SPRITE_SIZE_SCALE * s.size[0], 0.5 * SPRITE_SIZE_SCALE * s.size[1]];
    let off = add(scale(right, -ty.ref_pos[0] * half[0]), scale(up, -ty.ref_pos[1] * half[1]));
    Billboard {
        position: add(s.pos, off),
        rotation: s.roll,
        size: [2.0 * half[0], 2.0 * half[1]],
        color: s.color,
        uv_rect: p.uv_rect,
        axis: [0.0; 3],
    }
}

/// Quad strip between each particle and its predecessor (`MultiStateAddLinkVisual`): both ends
/// span `±size_x` along the emitter's x axis at birth (flipped to agree with the older end);
/// u runs across (0…1), v along the strip.
fn ribbon_vertices(g: &Group, time_ms: f64, camera: &FxCamera, v: &mut Vec<RibbonVertex>) {
    v.reserve(6 * (g.next_serial - g.oldest) as usize);
    // An end is behind the camera when even its full half width cannot reach the eye plane.
    let behind = |e: &mut End, h: &Hot| e.far_behind || dot(sub(e.pos(h), camera.position), camera.forward) < -h.reach;
    // Strips run in serial order, so the predecessor is usually the particle evaluated last.
    let mut last: Option<(u64, Option<End>)> = None;
    g.for_each_candidate(camera, true, |i| {
        let h = &g.hot[i];
        let eb = End::new(h, time_ms, camera);
        let cached = last.filter(|l| l.0 == h.prev);
        last = Some((h.serial, eb));
        let Some(qi) = g.prev_of(i) else { return };
        let qh = &g.hot[qi];
        let ea = match cached {
            Some((_, ea)) => ea,
            None => End::new(qh, time_ms, camera),
        };
        let (Some(mut ea), Some(mut eb)) = (ea, eb) else {
            return;
        };
        if ea.far_behind && eb.far_behind {
            return;
        }
        let hidden = behind(&mut ea, qh) && behind(&mut eb, h);
        last = Some((h.serial, Some(eb)));
        if hidden {
            return;
        }
        let (q, p) = (&g.cold[qi], &g.cold[i]);
        let mut a = ea.look(&g.ty, qh, q);
        let mut b = eb.look(&g.ty, h, p);
        a.color = math::mul4(a.color, g.tint);
        b.color = math::mul4(b.color, g.tint);
        last = Some((h.serial, Some(eb)));
        let ax = q.axis_x;
        let bx = if dot(ax, p.axis_x) < 0.0 { scale(p.axis_x, -1.0) } else { p.axis_x };
        let (ha, hb) = (scale(ax, a.size[0]), scale(bx, b.size[0]));
        let vert = |pos: V3, u: f32, tv: f32, c: [f32; 4]| RibbonVertex {
            position: pos,
            uv: [u, tv],
            color: c,
        };
        let a0 = vert(add(a.pos, ha), 0.0, q.tex_v, a.color);
        let a1 = vert(sub(a.pos, ha), 1.0, q.tex_v, a.color);
        let b0 = vert(add(b.pos, hb), 0.0, p.tex_v, b.color);
        let b1 = vert(sub(b.pos, hb), 1.0, p.tex_v, b.color);
        // Counter-clockwise seen from +Y, whichever way the strip runs.
        let n = math::cross(sub(b0.position, a0.position), sub(a1.position, a0.position));
        if n[1] >= 0.0 {
            v.extend([a0, b0, a1, a1, b0, b1]);
        } else {
            v.extend([a0, a1, b0, a1, b1, b0]);
        }
    });
}

/// Envelope at a few points, for diagnostics.
pub fn sample_envelope(e: &Envelope, n: usize) -> Vec<f32> {
    (0..n).map(|i| e.eval(i as f32 / (n - 1).max(1) as f32)).collect()
}
