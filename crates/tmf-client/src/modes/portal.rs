//! Portals (experiment `portal`): where one can be placed, when the car goes in, and how it comes out. Pure maths on
//! render triangles and [`CarMotion`]; [`sim`] applies it to the simulation, [`view`] draws it; `sicht.rs`
//! has the aiming, which goes with the view from the seat.
//!
//! A portal is a frame on a surface: `normal` points off the surface, `right` is the right of someone facing it
//! (`right = up x normal`). What goes in against one normal comes out along the other one's.

use glam::{Mat3, Mat4, Quat, Vec2, Vec3};
use tmf_modes::portals::{self, Gate, Surfaces};
use tmf_scene::{CarMotion, PortalHole, RenderLayer, RenderScene};
use tmf_ui::player_keys::PlayerAction;

use super::registry::ModeEntry;

pub mod gun;
pub mod panel;
pub mod run;
#[cfg(all(test, feature = "fv"))]
mod shots;
pub mod sim;
mod unroll;
pub mod view;

/// Every car goes through on its own, so nothing here needs common rules.
pub static MODE: ModeEntry = ModeEntry {
    places: false,
    keys: &[("|Keys|FIRST PORTAL", "|Keys|Left click", PlayerAction::Portal1), ("|Keys|SECOND PORTAL", "|Keys|Right click", PlayerAction::Portal2)],
    ..ModeEntry::named("portal")
};

pub fn on() -> bool {
    crate::experiment::on(MODE.name)
}

/// Half width and half height of the opening (m): a car fits through with room on the sides.
pub const HALF: Vec2 = Vec2::new(portals::HALF[0], portals::HALF[1]);
/// Box around the car in car coordinates; covers the seven stock cars (measured on `<Env>Car.Solid`: x +-1.12,
/// z -2.6..2.6, body from 0.05 up) except for bumper corners.
const BOX_CENTER: Vec3 = Vec3::new(0.0, 0.6, 0.1);
const BOX_HALF: Vec3 = Vec3::new(1.05, 0.6, 2.3);
/// Distance to the surface at which the car goes in, on top of what it covers in a tick: the physics must not touch
/// the wall first.
const SKIN: f32 = 0.12;
/// Gap between the car and the surface it comes out of, and its slowest speed there (m/s).
const OUT_GAP: f32 = 0.1;
const OUT_SPEED: f32 = 3.0;
/// A portal this flat (y of the normal) is a hole in the floor: what stands or lies on it falls in.
const FLOOR: f32 = 0.5;
/// Below this speed (m/s) a car has no direction of travel that says how it comes out.
const SLOW: f32 = 3.0;
/// [`SKIN`] of a car that lies on its roof or side: the box is no measure of what it lies on.
const SKIN_LYING: f32 = 0.6;
/// How far the surface may stick out of a portal's plane, and how far it may lie behind it (m): the plane bridges bends
/// like the one between kerb and wall.
const STICKS_OUT: f32 = 0.08;
const BRIDGED: f32 = 0.9;
/// How far something may stick out where there is no better place for a portal (m, [`has_surface`]).
const BUMP: f32 = 0.35;

/// From this speed (m/s) on a car that drives over a portal is taken as a whole ([`Entry::Rolling`]): it would fly over
/// the hole.
const FAST: f32 = 8.0;
/// Below this speed (m/s) a car that does not fit through a portal runs against its edge; faster it is moved over.
const NUDGED: f32 = 3.0;
/// Height of a sill the wheels climb (m).
const SILL: f32 = 0.12;
/// How far below a sill a car on its wheels may seem to come by its bouncing: the ground before the wall stops it.
const BOUNCE: f32 = 0.5;
/// How far the centre of mass is behind the plane before the car changes sides (m), so that one that stands on the
/// middle does not do so all the time.
pub const PAST: f32 = 0.05;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Portal {
    pub center: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    pub normal: Vec3,
}

/// Rigid motion `x -> to + rot * (x - from)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rigid {
    pub rot: Quat,
    pub from: Vec3,
    pub to: Vec3,
}

impl Rigid {
    pub fn point(&self, p: Vec3) -> Vec3 {
        self.to + self.rot * (p - self.from)
    }

    pub fn matrix(&self) -> Mat4 {
        Mat4::from_translation(self.to) * Mat4::from_quat(self.rot) * Mat4::from_translation(-self.from)
    }
}

/// How the car meets a portal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    Into,
    /// It drives over the portal on its wheels: the direction of travel takes the part of the way in.
    Rolling,
    /// It stands or lies on a portal in the floor. It comes out on its wheels.
    Dropped,
}

impl Portal {
    pub fn new(center: Vec3, normal: Vec3, up: Vec3) -> Portal {
        let normal = normal.normalize_or(Vec3::Y);
        let up = (up - normal * up.dot(normal)).try_normalize().unwrap_or_else(|| normal.any_orthonormal_vector());
        Portal { center, right: up.cross(normal), up, normal }
    }

    /// Position on the surface (right, up) and height above it.
    fn local(&self, p: Vec3) -> (Vec2, f32) {
        let d = p - self.center;
        (Vec2::new(d.dot(self.right), d.dot(self.up)), d.dot(self.normal))
    }

    /// The car is clear of the opening: beside it or more than a metre in front.
    pub fn is_left_by(&self, m: &CarMotion) -> bool {
        let (at, h) = self.local(box_center(m));
        !self.contains(at, 1.2) || h - support(car_rot(m), self.normal) > 1.0
    }

    /// Inside the rounded opening, scaled by `grow`. The oval on the screen lies around it.
    fn contains(&self, at: Vec2, grow: f32) -> bool {
        let q = at / (HALF * grow);
        q.x.powi(4) + q.y.powi(4) < 1.0
    }

    /// The hole of the physics (`InOpening` in fv_shim_portal.cpp): below all but a rectangle. Rounded there as well, a
    /// car on the ground with its middle over the edge zone would neither go in nor find a hole.
    fn takes(&self, at: Vec2) -> bool {
        let q = at / HALF;
        if q.y < 0.0 { q.x.powi(12) + q.y.powi(12) < 1.0 } else { self.contains(at, 1.0) }
    }

    /// Height of `p` over the plane.
    pub fn height(&self, p: Vec3) -> f32 {
        self.local(p).1
    }

    pub fn hole(&self, open: bool) -> PortalHole {
        PortalHole { center: self.center.to_array(), right: self.right.to_array(), up: self.up.to_array(), normal: self.normal.to_array(), half: HALF.to_array(), open }
    }

    pub fn gate(&self) -> Gate {
        Gate { center: self.center.to_array(), normal: self.normal.to_array(), up: self.up.to_array() }
    }
}

impl From<Gate> for Portal {
    fn from(g: Gate) -> Portal {
        Portal::new(g.center.into(), g.normal.into(), g.up.into())
    }
}

/// Motion that takes what stands before `a` to behind `b`, so that `b` looks like the hole in `a`.
pub fn through(a: &Portal, b: &Portal) -> Rigid {
    let out = Mat3::from_cols(-b.right, b.up, -b.normal);
    let into = Mat3::from_cols(a.right, a.up, a.normal);
    Rigid { rot: Quat::from_mat3(&(out * into.transpose())).normalize(), from: a.center, to: b.center }
}

fn car_rot(m: &CarMotion) -> Quat {
    let q = Quat::from_array(m.rotation);
    if q.is_finite() && q.length_squared() > 1e-12 { q.normalize() } else { Quat::IDENTITY }
}

fn box_center(m: &CarMotion) -> Vec3 {
    Vec3::from_array(m.position) + car_rot(m) * BOX_CENTER
}

/// Half size of the car's box along `n`.
fn support(rot: Quat, n: Vec3) -> f32 {
    let l = (rot.inverse() * n).abs();
    l.dot(BOX_HALF)
}

/// The car, moving from `prev` to `now` in one tick of `dt` seconds, goes into `p` now: it stands before the opening and
/// would touch the surface in the next tick.
pub fn enters(p: &Portal, prev: &CarMotion, now: &CarMotion, dt: f32) -> Option<Entry> {
    let (c0, c1) = (box_center(prev), box_center(now));
    if p.local(c0).1 <= 0.0 {
        return None;
    }
    let v = Vec3::from_array(now.velocity);
    let (speed, toward) = (v.length(), -v.dot(p.normal));
    let rot = car_rot(now);
    let up = (rot * Vec3::Y).dot(p.normal);
    let entry = if p.normal.y > FLOOR && (speed < SLOW || up < 0.5 && toward < 0.5 * speed) {
        Entry::Dropped
    } else if up > 0.7 && toward < 0.5 * speed {
        Entry::Rolling
    } else {
        Entry::Into
    };
    if entry != Entry::Dropped && speed < 0.5 || entry == Entry::Into && toward < 0.1 * speed {
        return None;
    }
    let step = toward.max(0.0) * dt;
    let skin = if entry == Entry::Dropped && up < 0.7 { SKIN_LYING } else { SKIN };
    if p.local(c1).1 - support(rot, p.normal) > skin + step {
        return None;
    }
    // The centre's way over the surface in this tick and the next: at 1000 km/h it is 2.8 m per tick.
    let end = c1 + v * dt;
    (0..=8).any(|i| p.takes(p.local(c0.lerp(end, i as f32 / 8.0)).0)).then_some(entry)
}

/// A car before `p` that will not go through it as through a hole but as a whole ([`enters`]): fast over the floor, or so
/// askew that it would hit the edge. Never one that has a part inside.
pub fn leaps(p: &Portal, m: &CarMotion, dt: f32) -> bool {
    let (rot, v) = (car_rot(m), Vec3::from_array(m.velocity));
    let (speed, toward) = (v.length(), -v.dot(p.normal));
    let (at, h) = p.local(box_center(m));
    let gap = h - support(rot, p.normal);
    if !(-0.1..1.0 + 2.0 * speed * dt).contains(&gap) {
        return false;
    }
    if (rot * Vec3::Y).dot(p.normal) > 0.7 && toward < 0.5 * speed {
        return speed >= if p.normal.y > FLOOR { FAST } else { 0.5 };
    }
    if toward < 0.3 * speed && speed >= FAST {
        return true;
    }
    // The box's shadow on the plane along its way.
    let way = if toward > 0.3 * speed && speed > 0.5 { v / toward } else { -p.normal };
    let above = at.y - support(rot, p.up) + HALF.y;
    let at = at + Vec2::new(way.dot(p.right), way.dot(p.up)) * h;
    let half = |axis: Vec3| support(rot, axis + p.normal * way.dot(axis));
    let (x, y) = (half(p.right), half(p.up));
    let sill = if above >= -SILL && p.normal.y.abs() < FLOOR { BOUNCE } else { SILL };
    at.y - y < -HALF.y - sill || at.y + y > HALF.y || speed >= NUDGED && at.x.abs() + x > HALF.x
}

/// How far the car's box reaches behind the plane of `p`.
pub fn depth(p: &Portal, m: &CarMotion) -> f32 {
    (support(car_rot(m), p.normal) - p.height(box_center(m))).max(0.0)
}

/// The pair of doors the car reaches through, the one on its side first.
pub fn reaches(doors: impl IntoIterator<Item = (Portal, Portal)>, m: &CarMotion) -> Option<(Portal, Portal)> {
    let (rot, c) = (car_rot(m), box_center(m));
    doors.into_iter().find(|(a, _)| {
        let (_, h) = a.local(c);
        let half = support(rot, a.normal);
        // The point of the box nearest to the plane, or the middle of the cut.
        let l = rot.inverse() * a.normal;
        let tip = rot * (BOX_HALF * BOX_HALF * l) / (BOX_HALF * l).length().max(1e-6);
        let cut = c - tip * (h / half.max(1e-6)).clamp(-1.0, 1.0);
        h > -half && h - half < -PAST && h > -1.0 && a.contains(a.local(cut).0, 1.1)
    })
}

/// The motion of the car after it went into `a` as `entry`, coming out of `b` with all of its box in front of the
/// surface, and the rigid motion that took it there.
pub fn leave(a: &Portal, b: &Portal, now: &CarMotion, entry: Entry) -> (CarMotion, Rigid) {
    if entry == Entry::Dropped {
        return drop_out(b, now);
    }
    let v = Vec3::from_array(now.velocity);
    let at = a.local(box_center(now)).0;
    let ahead = (v - a.normal * v.dot(a.normal)).try_normalize().filter(|_| entry == Entry::Rolling);
    let (q, x) = match ahead {
        Some(fwd) => {
            let side = fwd.cross(a.normal);
            let out = Mat3::from_cols(b.normal.cross(b.up), b.up, b.normal);
            let into = Mat3::from_cols(side, a.normal, fwd);
            let x = (a.right * at.x + a.up * at.y).dot(side);
            (Quat::from_mat3(&(out * into.transpose())).normalize(), -x)
        }
        None => (through(a, b).rot, -at.x),
    };
    let rot = (q * car_rot(now)).normalize();
    let fit = |v: f32, half: f32, size: f32| {
        let room = half - size - 0.05;
        if room > 0.0 { v.clamp(-room, room) } else { 0.0 }
    };
    let x = fit(x, HALF.x, support(rot, b.right));
    // Rolling in there is no height to keep: out at the lower edge, where the ground is.
    let y = fit(if ahead.is_some() { -HALF.y } else { at.y }, HALF.y, support(rot, b.up));
    let c = b.center + b.right * x + b.up * y + b.normal * (support(rot, b.normal) + OUT_GAP);
    let position = c - rot * BOX_CENTER;
    let mut velocity = q * v;
    velocity += b.normal * (OUT_SPEED - velocity.dot(b.normal)).max(0.0);
    let out = CarMotion {
        position: position.to_array(),
        rotation: rot.to_array(),
        velocity: velocity.to_array(),
        angular_velocity: (q * Vec3::from_array(now.angular_velocity)).to_array(),
    };
    (out, Rigid { rot: q, from: Vec3::from_array(now.position), to: position })
}

/// [`leave`] for a car that fell in: upright, out of a wall nose first and at its lower edge, on a floor or under a
/// ceiling level with it.
fn drop_out(b: &Portal, now: &CarMotion) -> (CarMotion, Rigid) {
    let level = b.normal.y.abs() > 0.7;
    let (up, fwd) = if level { (b.normal * b.normal.y.signum(), b.up) } else { (b.up, b.normal) };
    let rot = Quat::from_mat3(&Mat3::from_cols(up.cross(fwd), up, fwd)).normalize();
    let y = if level { 0.0 } else { support(rot, b.up) + 0.05 - HALF.y };
    let c = b.center + b.up * y + b.normal * (support(rot, b.normal) + OUT_GAP);
    let position = c - rot * BOX_CENTER;
    let speed = Vec3::from_array(now.velocity).length().max(OUT_SPEED);
    let out = CarMotion { position: position.to_array(), rotation: rot.to_array(), velocity: (b.normal * speed).to_array(), angular_velocity: [0.0; 3] };
    (out, Rigid { rot: (rot * car_rot(now).inverse()).normalize(), from: Vec3::from_array(now.position), to: position })
}

/// A portal where the view hits a surface, moved off the edges around it; `None` without room for the opening.
/// `skip`: distance from the eye at which the ray starts (the outside cameras look over the own car); `reach`: how far
/// it goes from there.
pub fn place(world: &World, eye: Vec3, dir: Vec3, skip: f32, reach: f32) -> Option<Portal> {
    shot(world, &[], eye, dir, skip, reach).map(|s| s.portal)
}

/// Where a shot puts a portal, and how it gets there.
#[derive(Clone, Debug)]
pub struct Shot {
    pub portal: Portal,
    /// From the eye to the spot that is hit, a part for each side of the portals on the way.
    pub parts: Vec<[Vec3; 2]>,
}

impl Shot {
    /// Whether nothing stands in the way. The portal itself may move behind something.
    pub fn is_clear(&self, mut hides: impl FnMut(Vec3, Vec3) -> bool) -> bool {
        !self.parts.iter().any(|[from, to]| hides(*from, *to))
    }
}

/// [`place`] through the openings of `pairs`, those the player may use.
pub fn shot(world: &World, pairs: &[[Gate; 2]], eye: Vec3, dir: Vec3, skip: f32, mut reach: f32) -> Option<Shot> {
    let mut dir = dir.try_normalize()?;
    let mut from = eye + dir * skip;
    let mut parts = Vec::new();
    let mut exit: Option<Portal> = None;
    loop {
        let mut hit = world.hit(from, dir, reach);
        // What sticks out of the surface the exit hangs on is met from behind.
        while let (Some((t, n, _)), Some(b)) = (hit, &exit)
            && n.dot(b.normal) < -0.1
            && b.height(from + dir * t) < BUMP
        {
            let on = t + 1e-3;
            (from, reach) = (from + dir * on, reach - on);
            hit = world.hit(from, dir, reach);
        }
        let way = pairs.iter().flat_map(|[a, b]| [(a, b), (b, a)]).filter(|_| parts.len() < portals::SHOT_WAYS);
        let way = way.filter_map(|(a, b)| Some((opening(&(*a).into(), from, dir)?, a, b))).min_by(|x, y| x.0.total_cmp(&y.0));
        if let Some((t, a, b)) = way
            && t <= reach
            // The surface sticks out of the plane a little.
            && hit.is_none_or(|h| (t - h.0) * -dir.dot(Vec3::from_array(a.normal)) < BUMP)
        {
            let to = from + dir * t;
            parts.push([from, to]);
            let m = through(&(*a).into(), &(*b).into());
            (from, dir) = (m.point(to) + Vec3::from_array(b.normal) * 2.0 * STICKS_OUT, (m.rot * dir).normalize());
            reach -= t;
            exit = Some((*b).into());
            continue;
        }
        let (t, n, i) = hit?;
        let to = from + dir * t;
        parts.push([from, to]);
        return world.takes(i, to).then(|| fit(world, to, n, dir)).flatten().map(|portal| Shot { portal, parts });
    }
}

/// How far a ray goes until it is in the opening of `p`, from the front.
fn opening(p: &Portal, from: Vec3, dir: Vec3) -> Option<f32> {
    let (off, d) = ((from - p.center).dot(p.normal), dir.dot(p.normal));
    if off <= 0.0 || d >= -1e-4 {
        return None;
    }
    let t = off / -d;
    let at = from + dir * t - p.center;
    (Vec2::new(at.dot(p.right), at.dot(p.up)) / HALF).length_squared().lt(&1.0).then_some(t)
}

/// Where a portal is looked for: the track of a race or the one in the editor.
pub trait Walls {
    /// Distance and normal (towards `o`) of the nearest surface.
    fn ray(&self, o: Vec3, d: Vec3, max: f32) -> Option<(f32, Vec3)>;
    /// Distance of the nearest surface if that one takes portals.
    fn open(&self, o: Vec3, d: Vec3, max: f32) -> Option<f32>;
}

impl Walls for World {
    fn ray(&self, o: Vec3, d: Vec3, max: f32) -> Option<(f32, Vec3)> {
        World::ray(self, o, d, max)
    }

    fn open(&self, o: Vec3, d: Vec3, max: f32) -> Option<f32> {
        self.hit(o, d, max).filter(|h| self.takes(h.2, o + d * h.0)).map(|h| h.0)
    }
}

/// The author of a track may use every surface.
impl Walls for tmf_place::World {
    fn ray(&self, o: Vec3, d: Vec3, max: f32) -> Option<(f32, Vec3)> {
        tmf_place::World::ray(self, o, d, max).map(|h| (h.way, h.normal))
    }

    fn open(&self, o: Vec3, d: Vec3, max: f32) -> Option<f32> {
        Walls::ray(self, o, d, max).map(|h| h.0)
    }
}

/// [`place`] for the editor.
pub fn placed(world: &tmf_place::World, hit: tmf_place::Hit, ahead: Vec3) -> Option<Gate> {
    fit(world, hit.point, hit.normal, ahead).map(|p| p.gate())
}

/// A portal at `hit` on a surface with the normal `n`, seen along `dir`, or as near to it as there is room.
fn fit(world: &impl Walls, hit: Vec3, n: Vec3, dir: Vec3) -> Option<Portal> {
    // Rooms are looked for from [`LOOK`] before a surface: a wall closer than that would be found from behind.
    let free = |p: &Portal| world.ray(hit + p.normal * 0.02, p.normal, (p.center - hit).dot(p.normal).max(0.0)).is_none();
    let first = settle(world, hit, n, dir);
    if let Ok(p) = &first
        && free(p)
    {
        return Some(*p);
    }
    // Narrow or bent surfaces: the nearest place around the hit that has room.
    let p = Portal::new(hit, n, upward(n, dir));
    let around = [(0.0, 0.8), (0.0, -0.8), (0.8, 0.0), (-0.8, 0.0), (0.0, 1.6), (0.0, -1.6), (1.6, 0.0), (-1.6, 0.0)];
    let near = around.into_iter().find_map(|(x, y)| {
        let from = p.center + p.right * x + p.up * y + n * LOOK;
        let (d, n) = world.ray(from, -n, 2.0 * LOOK)?;
        settle(world, from - p.normal * d, n, dir).ok().filter(free)
    });
    near.or_else(|| first.err().filter(|p| has_surface(world, p)))
}

/// Upright on walls; on floors and ceilings the way the player looks is up.
fn upward(n: Vec3, dir: Vec3) -> Vec3 {
    if n.y.abs() < 0.7 { Vec3::Y } else { dir }
}

/// A portal at `hit` with a surface close behind all of it; `Err`: how it would stand without one.
fn settle(world: &impl Walls, hit: Vec3, n: Vec3, dir: Vec3) -> Result<Portal, Portal> {
    let mut p = Portal::new(hit, n, upward(n, dir));
    for (axis, half) in [(-p.up, HALF.y), (p.up, HALF.y), (-p.right, HALF.x), (p.right, HALF.x)] {
        if let Some((d, _)) = world.ray(p.center + p.normal * 0.3, axis, half) {
            p.center -= axis * (half - d);
        }
    }
    if let Some(low) = stood_on_ground(world, &p) {
        // The foot of a wall can be a little above the ground.
        if fits(world, &Portal { center: low.center + low.up * 0.4, ..low }, 0.15) {
            return Ok(low);
        }
        if let Ok(low) = level(world, low) {
            return Ok(low);
        }
    }
    level(world, p)
}

/// `p` as it is or turned to what lies behind it, if that takes it.
fn level(world: &impl Walls, p: Portal) -> Result<Portal, Portal> {
    if fits(world, &p, 0.15) {
        return Ok(p);
    }
    let mut q = p;
    for _ in 0..2 {
        q = lean(world, &q).ok_or(p)?;
    }
    if q.normal.dot(p.normal) > 0.6 && fits(world, &q, BRIDGED) { Ok(q) } else { Err(p) }
}

/// A portal in a wall this little above the ground comes down to it (m): one aimed at the lower half of a block of 8 m or
/// at its middle, where a car could not get in. One aimed at the upper half stays up.
const STEP: f32 = 1.2;

fn stood_on_ground(world: &impl Walls, p: &Portal) -> Option<Portal> {
    if p.normal.y.abs() > 0.5 {
        return None;
    }
    // A road can end a little before the wall.
    let below = [0.3, 1.5].into_iter().filter_map(|out| world.ray(p.center + p.normal * out, -p.up, HALF.y + STEP));
    let (d, n) = below.min_by(|a, b| a.0.total_cmp(&b.0))?;
    let low = Portal { center: p.center - p.up * (d - HALF.y), ..*p };
    (n.y > 0.7 && d > HALF.y).then_some(low)
}

/// From how far in front of a portal the surface behind it is looked for (m).
const LOOK: f32 = 1.2;

/// Height of the surface over the plane of `p` at `at` (m, right and up).
fn height(world: &impl Walls, p: &Portal, at: Vec2) -> Option<f32> {
    let from = p.center + p.right * at.x + p.up * at.y + p.normal * LOOK;
    world.open(from, -p.normal, 2.0 * LOOK).map(|d| LOOK - d)
}

/// Points of the opening, `share` of the way to its edge.
fn ring(share: f32) -> impl Iterator<Item = Vec2> {
    (0..8).map(move |i| Vec2::from_angle(i as f32 * std::f32::consts::FRAC_PI_4) * HALF * share)
}

/// The surface lies behind all of the opening, at most `depth` away.
fn fits(world: &impl Walls, p: &Portal, depth: f32) -> bool {
    ring(0.9).chain([Vec2::ZERO]).all(|at| height(world, p, at).is_some_and(|h| h < STICKS_OUT && h > -depth))
}

/// `p` turned to the plane through the surface behind it (least squares) and moved out until nothing sticks out of it.
fn lean(world: &impl Walls, p: &Portal) -> Option<Portal> {
    let points: Vec<Vec3> = ring(0.9).chain(ring(0.45)).chain([Vec2::ZERO]).filter_map(|at| Some(at.extend(height(world, p, at)?))).collect();
    if points.len() < 15 {
        return None;
    }
    let mid = points.iter().sum::<Vec3>() / points.len() as f32;
    let [mut xx, mut xy, mut yy, mut xz, mut yz] = [0.0; 5];
    for d in points.iter().map(|q| *q - mid) {
        (xx, xy, yy, xz, yz) = (xx + d.x * d.x, xy + d.x * d.y, yy + d.y * d.y, xz + d.x * d.z, yz + d.y * d.z);
    }
    let det = xx * yy - xy * xy;
    let slope = Vec2::new(xz * yy - yz * xy, yz * xx - xz * xy) / det;
    let normal = (p.normal - p.right * slope.x - p.up * slope.y).try_normalize().filter(|_| det > 1e-3)?;
    let at = |q: Vec3| p.center + p.right * q.x + p.up * q.y + p.normal * q.z;
    let on = at(Vec3::new(0.0, 0.0, mid.z - slope.dot(mid.truncate())));
    let out = points.iter().map(|q| (at(*q) - on).dot(normal)).fold(0.0, f32::max);
    Some(Portal::new(on + normal * out, normal, p.up))
}

/// There is a surface behind (nearly) all of the opening. Also asked before a stranger's portal is shown.
pub fn has_surface(world: &impl Walls, p: &Portal) -> bool {
    ring(0.9).filter(|at| height(world, p, *at).is_some_and(|h| h < BUMP && h > -BRIDGED - 0.05)).count() >= 6
}

/// The view of a car that stands in `a`, which leads to `b`: where the line from the car to the camera goes through the
/// opening, the camera belongs to the other side.
pub fn carry_camera(a: &Portal, b: &Portal, cam: Vec3, car: Vec3) -> Option<Rigid> {
    let ((_, hc), (_, ho)) = (a.local(cam), a.local(car));
    // The car's own side is in front, whatever is left of it there.
    let ho = ho.max(0.01);
    if hc >= 0.0 {
        return None;
    }
    let at = car.lerp(cam, ho / (ho - hc));
    a.contains(a.local(at).0, 1.1).then(|| through(a, b))
}

/// The camera behind the car would stand in the wall the car just came out of: pull it to the front of the portal.
pub fn pull_camera(p: &Portal, cam: Vec3, car: Vec3) -> Vec3 {
    const FRONT: f32 = 0.3;
    let ((_, hc), (_, ho)) = (p.local(cam), p.local(car));
    if hc >= FRONT || ho <= FRONT {
        return cam;
    }
    let at = cam.lerp(car, (FRONT - hc) / (ho - hc));
    if p.contains(p.local(at).0, 1.5) { at } else { cam }
}

#[derive(Clone, Copy, Debug)]
struct Aabb {
    lo: Vec3,
    hi: Vec3,
}

impl Aabb {
    const EMPTY: Aabb = Aabb { lo: Vec3::INFINITY, hi: Vec3::NEG_INFINITY };

    fn of(points: impl IntoIterator<Item = Vec3>) -> Aabb {
        points.into_iter().fold(Aabb::EMPTY, |b, p| Aabb { lo: b.lo.min(p), hi: b.hi.max(p) })
    }

    fn join(self, o: Aabb) -> Aabb {
        Aabb { lo: self.lo.min(o.lo), hi: self.hi.max(o.hi) }
    }
}

struct Node {
    bounds: Aabb,
    /// Leaf (`count` > 0): range of `order`; else the index of the first of two children.
    first: u32,
    count: u32,
}

/// Bounding volume tree by median splits.
struct Tree {
    nodes: Vec<Node>,
    order: Vec<u32>,
}

const LEAF: usize = 4;

impl Tree {
    fn build(boxes: &[Aabb]) -> Tree {
        let mut order: Vec<u32> = (0..boxes.len() as u32).collect();
        let mut nodes = vec![Node { bounds: Aabb::EMPTY, first: 0, count: 0 }];
        let mut todo = vec![(0usize, 0usize, boxes.len())];
        let mid = |i: u32| boxes[i as usize].lo + boxes[i as usize].hi;
        while let Some((n, start, end)) = todo.pop() {
            let part = &mut order[start..end];
            nodes[n].bounds = part.iter().fold(Aabb::EMPTY, |b, i| b.join(boxes[*i as usize]));
            if part.len() <= LEAF {
                (nodes[n].first, nodes[n].count) = (start as u32, part.len() as u32);
                continue;
            }
            let spread = Aabb::of(part.iter().map(|i| mid(*i)));
            let axis = (spread.hi - spread.lo).max_position();
            let half = part.len() / 2;
            part.select_nth_unstable_by(half, |a, b| mid(*a)[axis].total_cmp(&mid(*b)[axis]));
            let child = nodes.len();
            nodes[n].first = child as u32;
            for _ in 0..2 {
                nodes.push(Node { bounds: Aabb::EMPTY, first: 0, count: 0 });
            }
            todo.push((child, start, start + half));
            todo.push((child + 1, start + half, end));
        }
        Tree { nodes, order }
    }

    /// Nearest hit up to `max`; `test(item, max)` returns the item's hit distance below `max`.
    fn ray(&self, o: Vec3, d: Vec3, max: f32, mut test: impl FnMut(u32, f32) -> Option<f32>) -> Option<(u32, f32)> {
        if self.order.is_empty() {
            return None;
        }
        let safe = |x: f32| if x.abs() < 1e-12 { 1e-12f32.copysign(x) } else { x };
        let inv = Vec3::new(safe(d.x), safe(d.y), safe(d.z)).recip();
        let (mut max, mut best) = (max, None);
        let mut todo = vec![0u32];
        while let Some(n) = todo.pop() {
            let node = &self.nodes[n as usize];
            let (a, b) = ((node.bounds.lo - SEAM - o) * inv, (node.bounds.hi + SEAM - o) * inv);
            let (near, far) = (a.min(b).max_element().max(0.0), a.max(b).min_element().min(max));
            if near > far {
                continue;
            }
            if node.count == 0 {
                todo.extend([node.first, node.first + 1]);
                continue;
            }
            for i in &self.order[node.first as usize..(node.first + node.count) as usize] {
                if let Some(t) = test(*i, max) {
                    (max, best) = (t, Some((*i, t)));
                }
            }
        }
        best
    }
}

/// Neighbours round their common edge differently: without this much (m) a ray gets through between them.
const SEAM: f32 = 2e-3;

fn triangle(o: Vec3, d: Vec3, [a, b, c]: [Vec3; 3], max: f32) -> Option<f32> {
    let (e1, e2) = (b - a, c - a);
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-12 {
        return None;
    }
    let s = o - a;
    let u = s.dot(p) / det;
    let q = s.cross(e1);
    let v = d.dot(q) / det;
    let t = e2.dot(q) / det;
    // `SEAM` on a side of 20 m.
    const EDGE: f32 = 1e-4;
    (u >= -EDGE && v >= -EDGE && u + v <= 1.0 + EDGE && t > 1e-4 && t < max).then_some(t)
}

struct Shape {
    points: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
    tree: Tree,
}

impl Shape {
    fn corners(&self, i: u32) -> [Vec3; 3] {
        self.triangles[i as usize].map(|v| self.points[v as usize])
    }
}

/// The track's render triangles for ray tests: one tree per mesh, one over the placed meshes.
pub struct World {
    shapes: Vec<Shape>,
    /// Shape, shape -> world, world -> shape.
    placed: Vec<(u32, Mat4, Mat4)>,
    /// Of the placed ones.
    grass: Vec<bool>,
    /// They take no portal.
    closed: Vec<bool>,
    /// Boxes in which even those do.
    surfaces: Surfaces,
    tree: Tree,
}

/// What [`World::build`] needs of a scene; copied so that the trees can be built on another thread.
pub struct Triangles {
    meshes: Vec<(Vec<Vec3>, Vec<u32>)>,
    placed: Vec<(u32, Mat4)>,
    grass: Vec<bool>,
    closed: Vec<bool>,
    surfaces: Surfaces,
}

impl Triangles {
    /// Solid surfaces of the track: no water, no backdrop, the finest level of detail.
    pub fn of(scene: &RenderScene) -> Triangles {
        Triangles::gather(scene, &Surfaces::default(), true)
    }

    /// What a shot can hit; `surfaces`: the only ones that take portals, if the track names any.
    pub fn with_portals_on(scene: &RenderScene, surfaces: &Surfaces) -> Triangles {
        Triangles::gather(scene, surfaces, false)
    }

    fn gather(scene: &RenderScene, surfaces: &Surfaces, blades: bool) -> Triangles {
        let mut index = vec![u32::MAX; scene.meshes.len()];
        let mut out = Triangles { meshes: Vec::new(), placed: Vec::new(), grass: Vec::new(), closed: Vec::new(), surfaces: surfaces.clone() };
        for i in &scene.instances {
            let material = scene.materials.get(i.material as usize);
            let wet = material.is_some_and(|m| m.water);
            let Some(mesh) = scene.meshes.get(i.mesh as usize) else { continue };
            // Signs glued to a block; the block is right behind them.
            let glued = material.is_some_and(|m| panel::name_of(&m.source_path).ends_with(panel::GLUED) || panel::lies_on(m));
            let passed = !blades && material.is_some_and(panel::is_blades);
            if !i.visible || i.lod_level != 0 || i.layer != RenderLayer::World || wet || glued || passed || mesh.indices.is_empty() {
                continue;
            }
            let slot = &mut index[i.mesh as usize];
            if *slot == u32::MAX {
                *slot = out.meshes.len() as u32;
                let points = mesh.vertices.iter().map(|v| Vec3::from_array(v.position)).collect();
                out.meshes.push((points, mesh.indices.clone()));
            }
            let place = Mat4::from_cols_array_2d(&i.transform);
            // No ray meets one without a volume.
            if place.determinant().abs() > 1e-9 {
                out.placed.push((*slot, place));
                let name = material.map(|m| m.source_path.to_ascii_lowercase()).unwrap_or_default();
                out.grass.push(name.contains("grass"));
                let open = surfaces.everywhere() || material.is_some_and(|m| panel::is(m) || surfaces.materials.contains(&panel::name_of(&m.source_path)));
                out.closed.push(!open);
            }
        }
        out
    }
}

impl World {
    pub fn build(t: Triangles) -> World {
        let shapes: Vec<Shape> = t
            .meshes
            .into_iter()
            .map(|(points, indices)| {
                let n = points.len() as u32;
                let triangles: Vec<[u32; 3]> = indices.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).filter(|c| c.iter().all(|i| *i < n)).collect();
                let boxes: Vec<Aabb> = triangles.iter().map(|c| Aabb::of(c.map(|i| points[i as usize]))).collect();
                Shape { points, triangles, tree: Tree::build(&boxes) }
            })
            .collect();
        let placed: Vec<(u32, Mat4, Mat4)> =
            t.placed.into_iter().map(|(s, m)| (s, m, m.inverse())).collect();
        let boxes: Vec<Aabb> = placed
            .iter()
            .map(|(s, m, _)| {
                let Aabb { lo, hi } = shapes[*s as usize].tree.nodes[0].bounds;
                if !lo.is_finite() {
                    return Aabb { lo: Vec3::ZERO, hi: Vec3::ZERO };
                }
                Aabb::of((0..8).map(|k| {
                    let pick = |bit: u32, a: f32, b: f32| if k & bit == 0 { a } else { b };
                    m.transform_point3(Vec3::new(pick(1, lo.x, hi.x), pick(2, lo.y, hi.y), pick(4, lo.z, hi.z)))
                }))
            })
            .collect();
        let tree = Tree::build(&boxes);
        World { shapes, placed, grass: t.grass, closed: t.closed, surfaces: t.surfaces, tree }
    }

    /// Distance and surface normal (towards the ray's origin) of the nearest hit; `d` must have length 1.
    pub fn ray(&self, o: Vec3, d: Vec3, max: f32) -> Option<(f32, Vec3)> {
        self.hit(o, d, max).map(|(t, n, _)| (t, n))
    }

    /// Whether the surface `i` takes portals at `p`.
    fn takes(&self, i: u32, p: Vec3) -> bool {
        !self.closed[i as usize] || self.surfaces.area_at(p.to_array()).is_some()
    }

    /// Whether the nearest hit is on grass.
    pub fn is_grass(&self, o: Vec3, d: Vec3, max: f32) -> bool {
        self.hit(o, d, max).is_some_and(|(_, _, i)| self.grass[i as usize])
    }

    fn hit(&self, o: Vec3, d: Vec3, max: f32) -> Option<(f32, Vec3, u32)> {
        let mut face = 0;
        let (i, t) = self.tree.ray(o, d, max, |i, max| {
            let (s, _, inv) = &self.placed[i as usize];
            let shape = &self.shapes[*s as usize];
            // The direction keeps the scale, so distances are the world's.
            let (lo, ld) = (inv.transform_point3(o), inv.transform_vector3(d));
            let (f, t) = shape.tree.ray(lo, ld, max, |f, max| triangle(lo, ld, shape.corners(f), max))?;
            face = f;
            Some(t)
        })?;
        let (s, m, _) = &self.placed[i as usize];
        let [a, b, c] = self.shapes[*s as usize].corners(face).map(|p| m.transform_point3(p));
        let n = (b - a).cross(c - a).try_normalize()?;
        Some((t, if n.dot(d) > 0.0 { -n } else { n }, i))
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use tmf_scene::{Instance, Mesh, Vertex};

    const DT: f32 = 0.01;

    /// Quad mesh in the XY plane, 1 x 1, placed by `m`.
    fn scene(quads: &[Mat4]) -> RenderScene {
        let v = |x: f32, y: f32| Vertex { position: [x, y, 0.0], ..Default::default() };
        RenderScene {
            meshes: vec![Mesh { vertices: vec![v(-0.5, -0.5), v(0.5, -0.5), v(0.5, 0.5), v(-0.5, 0.5)], indices: vec![0, 1, 2, 0, 2, 3] }],
            instances: quads
                .iter()
                .map(|m| Instance {
                    mesh: 0,
                    material: 0,
                    transform: m.to_cols_array_2d(),
                    layer: RenderLayer::World,
                    visible: true,
                    lod_level: 0,
                    lod_far_distance: 0.0,
                })
                .collect(),
            ..Default::default()
        }
    }

    /// Ground at y = 0 and a wall at z = 50 facing the origin, both 100 m wide.
    pub fn world() -> World {
        let ground = Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2) * Mat4::from_scale(Vec3::new(100.0, 200.0, 1.0));
        let wall = Mat4::from_translation(Vec3::new(0.0, 20.0, 50.0)) * Mat4::from_rotation_y(std::f32::consts::PI) * Mat4::from_scale(Vec3::new(100.0, 40.0, 1.0));
        World::build(Triangles::of(&scene(&[ground, wall])))
    }

    #[test]
    fn a_track_can_name_the_surfaces_that_take_portals() {
        let mut s = scene(&[
            Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2) * Mat4::from_scale(Vec3::new(100.0, 200.0, 1.0)),
            Mat4::from_translation(Vec3::new(0.0, 20.0, 50.0)) * Mat4::from_rotation_y(std::f32::consts::PI) * Mat4::from_scale(Vec3::new(100.0, 40.0, 1.0)),
        ]);
        s.materials = ["Floor", "Wall"].map(|n| tmf_scene::Material { source_path: format!("Stadium\\Media\\{n}.Material.Gbx"), ..Default::default() }).into();
        s.instances[1].material = 1;
        let eye = Vec3::new(0.0, 1.5, 0.0);
        let at = |on: &str, to: Vec3| {
            let w = World::build(Triangles::with_portals_on(&s, &tmf_modes::portals::surfaces(&[on])));
            place(&w, eye, to - eye, 0.0, f32::INFINITY).is_some()
        };
        let (floor, wall) = (Vec3::new(0.0, 0.0, 20.0), Vec3::new(0.0, 5.0, 50.0));
        assert_eq!(["", "portal on Wall", "portal on floor"].map(|on| (at(on, floor), at(on, wall))), [(true, true), (false, true), (true, false)]);
        // Boxes around a part of the wall and of the floor, whatever they are made of.
        let wall_box = "portal area 0 2 50 180 16 1 8 quiet";
        assert_eq!([(wall_box, floor), (wall_box, wall), (wall_box, wall + Vec3::X * 12.0), ("portal area 0 0 20 0 8 8 1", floor)].map(|(on, to)| at(on, to)), [false, true, false, true]);
        // The ground still carries what stands on it.
        let w = World::build(Triangles::with_portals_on(&s, &tmf_modes::portals::surfaces(&["portal on wall"])));
        assert_eq!(place(&w, eye, Vec3::new(0.0, 3.4, 50.0) - eye, 0.0, f32::INFINITY).unwrap().center.y.round(), HALF.y);
    }

    fn driving(position: Vec3, yaw: f32, speed: f32) -> CarMotion {
        let q = Quat::from_rotation_y(yaw);
        CarMotion { position: position.to_array(), rotation: q.to_array(), velocity: (q * Vec3::Z * speed).to_array(), angular_velocity: [0.0; 3] }
    }

    /// Drives on in a straight line until the car goes in.
    fn drive_into(p: &Portal, mut m: CarMotion, ticks: usize) -> Option<(CarMotion, Entry)> {
        for _ in 0..ticks {
            let prev = m;
            m.position = (Vec3::from_array(m.position) + Vec3::from_array(m.velocity) * DT).to_array();
            if let Some(e) = enters(p, &prev, &m, DT) {
                return Some((m, e));
            }
        }
        None
    }

    fn gap(p: &Portal, m: &CarMotion) -> f32 {
        p.local(box_center(m)).1 - support(car_rot(m), p.normal)
    }

    #[test]
    fn rays_hit_the_nearest_triangle() {
        let w = world();
        let (t, n) = w.ray(Vec3::new(3.0, 2.0, 0.0), Vec3::Z, 100.0).unwrap();
        assert!((t - 50.0).abs() < 1e-3 && (n - Vec3::NEG_Z).length() < 1e-4, "{t} {n}");
        let (t, n) = w.ray(Vec3::new(3.0, 2.0, 0.0), Vec3::NEG_Y, 100.0).unwrap();
        assert!((t - 2.0).abs() < 1e-3 && (n - Vec3::Y).length() < 1e-4, "{t} {n}");
        assert!(w.ray(Vec3::new(3.0, 2.0, 0.0), Vec3::Z, 49.0).is_none());
        assert!(w.ray(Vec3::new(3.0, 2.0, 0.0), Vec3::Y, 100.0).is_none());
    }

    #[test]
    fn the_tree_finds_what_a_full_search_finds() {
        let mut seed = 7u32;
        let mut r = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1 << 24) as f32 * 2.0 - 1.0
        };
        let quads: Vec<Mat4> = (0..200)
            .map(|_| Mat4::from_translation(Vec3::new(r(), r(), r()) * 40.0) * Mat4::from_rotation_y(r() * 3.0) * Mat4::from_rotation_x(r() * 3.0) * Mat4::from_scale(Vec3::splat(6.0)))
            .collect();
        let w = World::build(Triangles::of(&scene(&quads)));
        let mut hits = 0;
        for _ in 0..300 {
            let (o, d) = (Vec3::new(r(), r(), r()) * 60.0, Vec3::new(r(), r(), r()).normalize());
            let c = [Vec3::new(-0.5, -0.5, 0.0), Vec3::new(0.5, -0.5, 0.0), Vec3::new(0.5, 0.5, 0.0), Vec3::new(-0.5, 0.5, 0.0)];
            let full = quads.iter().flat_map(|m| [[0, 1, 2], [0, 2, 3]].map(|t| t.map(|i: usize| m.transform_point3(c[i])))).filter_map(|t| triangle(o, d, t, 200.0)).min_by(f32::total_cmp);
            let tree = w.ray(o, d, 200.0).map(|h| h.0);
            match (full, tree) {
                (Some(a), Some(b)) => {
                    assert!((a - b).abs() < 1e-2, "{a} {b}");
                    hits += 1;
                }
                (None, None) => {}
                other => panic!("{other:?}"),
            }
        }
        assert!(hits > 20, "the test must hit something: {hits}");
    }

    #[test]
    fn a_portal_on_a_wall_stands_on_the_ground() {
        let w = world();
        let eye = Vec3::new(0.0, 1.0, 0.0);
        assert!(place(&w, eye, Vec3::Z, 0.0, 5.0).is_none(), "out of reach");
        let p = place(&w, eye, Vec3::Z, 0.0, 300.0).unwrap();
        assert!((p.normal - Vec3::NEG_Z).length() < 1e-4 && (p.up - Vec3::Y).length() < 1e-4);
        assert!((p.center - Vec3::new(0.0, HALF.y, 50.0)).length() < 1e-2, "{:?}", p.center);
        assert!((p.right - p.up.cross(p.normal)).length() < 1e-5);
        let floor = place(&w, Vec3::new(0.0, 5.0, 0.0), Vec3::new(0.0, -1.0, 1.0), 0.0, 300.0).unwrap();
        assert!((floor.normal - Vec3::Y).length() < 1e-4 && (floor.up - Vec3::Z).length() < 1e-4, "up is away from the player");
        assert!(place(&w, eye, Vec3::Y, 0.0, 300.0).is_none(), "no portal on the sky");
        let p = place(&w, Vec3::new(49.5, 20.0, 0.0), Vec3::Z, 0.0, 300.0).unwrap();
        assert!(p.center.x < 48.1 && p.center.x > 47.0, "moved back from the wall's end: {}", p.center.x);
        let post = World::build(Triangles::of(&scene(&[Mat4::from_translation(Vec3::Z * 50.0) * Mat4::from_scale(Vec3::new(2.4, 40.0, 1.0))])));
        assert!(place(&post, eye, Vec3::Z, 0.0, 300.0).is_none(), "wider than what it is on");
        assert!(place(&w, eye, Vec3::Z, 0.0, f32::INFINITY).is_some(), "no limit");
    }

    #[test]
    fn a_portal_just_above_the_ground_comes_down_to_it() {
        let w = world();
        let at = |y: f32| place(&w, Vec3::new(0.0, y, 0.0), Vec3::Z, 0.0, 300.0).unwrap().center.y;
        for y in [1.0, 3.3, 4.0, HALF.y + STEP - 0.05] {
            assert!((at(y) - HALF.y).abs() < 1e-2, "shot {y} m high: {}", at(y));
        }
        for y in [HALF.y + STEP + 0.05, 4.5, 4.9, 5.5] {
            assert!((at(y) - y).abs() < 1e-2, "one in the wall stays there: {y} {}", at(y));
        }
        // A wall that begins a little above the ground.
        let raised = Mat4::from_translation(Vec3::new(0.0, 4.4, 50.0)) * Mat4::from_scale(Vec3::new(32.0, 8.0, 1.0));
        let ground = Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2) * Mat4::from_scale(Vec3::new(100.0, 200.0, 1.0));
        let w2 = World::build(Triangles::of(&scene(&[ground, raised])));
        for aim in [3.3, HALF.y + STEP - 0.05] {
            assert!((place(&w2, Vec3::new(0.0, aim, 0.0), Vec3::Z, 0.0, 300.0).unwrap().center.y - HALF.y).abs() < 1e-2, "{aim}");
        }
        // Where the ground ends before the wall there is nothing to stand on.
        let ledge = Mat4::from_translation(Vec3::Z * 10.0) * Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2) * Mat4::from_scale(Vec3::new(100.0, 20.0, 1.0));
        let wall = Mat4::from_translation(Vec3::new(0.0, 0.0, 50.0)) * Mat4::from_scale(Vec3::new(100.0, 40.0, 1.0));
        let w = World::build(Triangles::of(&scene(&[ledge, wall])));
        assert!((place(&w, Vec3::new(0.0, 4.0, 0.0), Vec3::Z, 0.0, 300.0).unwrap().center.y - 4.0).abs() < 1e-2);
    }

    #[test]
    fn a_portal_that_does_not_come_down_is_out_of_reach_from_the_ground() {
        let up = |sill: f32| Portal::new(Vec3::new(0.0, HALF.y + sill, 50.0), Vec3::NEG_Z, Vec3::Y);
        for speed in [5.0, 60.0, 280.0] {
            let into = |sill: f32| drive_into(&up(sill), driving(Vec3::new(0.0, 0.0, 20.0), 0.0, speed), 2000).is_some();
            assert!(into(BOX_CENTER.y - 0.05), "{speed} m/s");
            assert!(!into(BOX_CENTER.y + 0.05) && !into(STEP + 0.05), "{speed} m/s");
        }
    }

    /// One block of 8 m: the opening goes up to its top edge and not down to the ground.
    #[test]
    fn a_shot_at_the_upper_part_of_a_block_stays_up() {
        let wall = Mat4::from_translation(Vec3::new(0.0, 4.0, 50.0)) * Mat4::from_scale(Vec3::new(32.0, 8.0, 1.0));
        let ground = Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2) * Mat4::from_scale(Vec3::new(100.0, 200.0, 1.0));
        let w = World::build(Triangles::of(&scene(&[ground, wall])));
        let eye = Vec3::new(0.0, 1.2, 20.0);
        for y in [4.3, 5.0, 6.0, 6.8] {
            let p = place(&w, eye, Vec3::new(0.0, y, 50.0) - eye, 0.0, 300.0).unwrap_or_else(|| panic!("nothing at {y}"));
            println!("aimed {y} m high: middle at {:.2}", p.center.y);
            assert!((p.center.y - y).abs() < if y < 5.3 { 1e-2 } else { 2.0 } && p.center.y > 3.9, "{y}: {}", p.center.y);
        }
    }

    #[test]
    fn the_editor_hangs_a_portal_where_a_shot_would() {
        let post = Mat4::from_translation(Vec3::new(300.0, 0.0, 50.0)) * Mat4::from_scale(Vec3::new(2.4, 40.0, 1.0));
        let wall = Mat4::from_translation(Vec3::Z * 50.0) * Mat4::from_scale(Vec3::new(100.0, 40.0, 1.0));
        let ground = Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2) * Mat4::from_scale(Vec3::new(1000.0, 200.0, 1.0));
        let s = scene(&[ground, wall, post]);
        let (race, editor) = (World::build(Triangles::of(&s)), tmf_place::World::of_scene(&s));
        for (x, y, d, room) in [(0.0, 3.5, Vec3::Z, true), (0.0, 4.5, Vec3::Z, true), (0.0, 5.5, Vec3::Z, true), (49.5, 12.0, Vec3::Z, true), (0.0, 5.0, Vec3::new(0.0, -1.0, 1.0), true), (300.0, 12.0, Vec3::Z, false)] {
            let (eye, d) = (Vec3::new(x, y, 0.0), d.normalize());
            let shot = place(&race, eye, d, 0.0, 300.0).map(|p| p.gate());
            let set = placed(&editor, editor.ray(eye, d, 300.0).unwrap(), d);
            assert_eq!((shot.is_some(), set.is_some()), (room, room), "{eye}");
            if let (Some(a), Some(b)) = (shot, set) {
                let apart = |a: [f32; 3], b: [f32; 3]| Vec3::from_array(a).distance(Vec3::from_array(b));
                assert!(apart(a.center, b.center) < 1e-2 && apart(a.normal, b.normal) < 1e-3 && apart(a.up, b.up) < 1e-3, "{eye}: {a:?} {b:?}");
            }
        }
    }

    #[test]
    fn no_shot_gets_through_between_two_triangles() {
        // Walls of two quads each that meet in x = 0, turned about so that their edges are no round numbers.
        let mut missed = 0;
        for i in 0..200 {
            let turn = Mat4::from_rotation_y(0.013 * i as f32) * Mat4::from_translation(Vec3::new(560.0, 24.0, 288.0));
            let half = |side: f32| turn * Mat4::from_translation(Vec3::new(8.0 * side, 4.0, 0.0)) * Mat4::from_scale(Vec3::new(16.0, 8.0, 1.0));
            let w = World::build(Triangles::of(&scene(&[half(-1.0), half(1.0)])));
            for k in 0..50 {
                let to = turn.transform_point3(Vec3::new(0.0, 0.1 + 0.15 * k as f32, 0.0));
                let eye = turn.transform_point3(Vec3::new(-32.0, 1.1, -101.0 + 0.7 * k as f32));
                missed += usize::from(w.ray(eye, (to - eye).normalize(), 300.0).is_none());
            }
        }
        assert_eq!(missed, 0);
    }

    #[test]
    fn a_portal_leans_over_the_bend_between_kerb_and_wall() {
        // Floor, a kerb 2 m wide that rises 0.5 m, a wall behind it.
        let quad = |from: Vec3, to: Vec3| {
            let (mid, along) = ((from + to) * 0.5, to - from);
            Mat4::from_cols((Vec3::X * 60.0).extend(0.0), along.extend(0.0), Vec3::X.cross(along).normalize().extend(0.0), mid.extend(1.0))
        };
        let (a, b, c) = (Vec3::new(0.0, 0.0, 20.0), Vec3::new(0.0, 0.5, 22.0), Vec3::new(0.0, 6.0, 22.6));
        let w = World::build(Triangles::of(&scene(&[quad(Vec3::ZERO, a), quad(a, b), quad(b, c)])));
        let eye = Vec3::new(1.0, 3.0, 8.0);
        for at in [Vec3::new(1.0, 0.25, 21.0), Vec3::new(1.0, 0.45, 21.8), Vec3::new(1.0, 1.0, 22.05), Vec3::new(1.0, 2.0, 22.16)] {
            let p = place(&w, eye, at - eye, 0.0, 300.0).unwrap_or_else(|| panic!("nothing at {at}"));
            assert!(has_surface(&w, &p) && p.center.distance(at) < 3.5, "{at}: {p:?}");
            let over = ring(0.9).map(|q| height(&w, &p, q).unwrap()).fold(f32::MIN, f32::max);
            assert!(over < STICKS_OUT + 1e-3, "nothing covers it: {over}");
        }
    }

    #[test]
    fn the_view_continues_through_the_hole() {
        let a = Portal::new(Vec3::new(0.0, HALF.y, 50.0), Vec3::NEG_Z, Vec3::Y);
        let b = Portal::new(Vec3::new(40.0, 7.0, -3.0), Vec3::X, Vec3::Y);
        let m = through(&a, &b);
        let eye = m.point(Vec3::new(0.0, HALF.y, 40.0));
        assert!((eye - Vec3::new(30.0, 7.0, -3.0)).length() < 1e-4, "10 m before a is 10 m behind b: {eye}");
        assert!((m.rot * Vec3::Z - Vec3::X).length() < 1e-5 && (m.rot * Vec3::Y - Vec3::Y).length() < 1e-5);
        let back = through(&b, &a);
        let x = Vec3::new(1.0, 2.0, 3.0);
        assert!((back.point(m.point(x)) - x).length() < 1e-4, "there and back is nothing");
        assert!((m.matrix().transform_point3(x) - m.point(x)).length() < 1e-4);
        assert!((m.point(a.center + a.right) - (b.center - b.right)).length() < 1e-5, "left and right are not mirrored");
    }

    #[test]
    fn driving_into_a_wall_portal_keeps_the_speed_and_turns_the_car() {
        let a = Portal::new(Vec3::new(0.0, HALF.y, 50.0), Vec3::NEG_Z, Vec3::Y);
        let b = Portal::new(Vec3::new(40.0, HALF.y, 0.0), Vec3::X, Vec3::Y);
        for speed in [5.0, 60.0, 280.0] {
            let start = driving(Vec3::new(0.0, 0.0, 20.0), 0.05, speed);
            let (mut m, e) = drive_into(&a, start, 2000).expect("goes in");
            assert!(gap(&a, &m) > -speed * DT, "before the wall at {speed} m/s: {}", gap(&a, &m));
            m.angular_velocity = [0.0, 0.0, 1.0];
            let (out, rigid) = leave(&a, &b, &m, e);
            let v = Vec3::from_array(out.velocity);
            assert!((v.length() - speed).abs() < 1e-2 * speed);
            assert!((gap(&b, &out) - OUT_GAP).abs() < 1e-3, "all of the car is out");
            assert!((Vec3::from_array(out.angular_velocity) - Vec3::X).length() < 1e-4);
            let fwd = car_rot(&out) * Vec3::Z;
            assert!((fwd - v.normalize()).length() < 1e-3 && fwd.x > 0.9);
            assert!((out.position[1] - m.position[1]).abs() < 0.06, "wheels stay on the ground: {}", out.position[1]);
            assert!((rigid.point(Vec3::from_array(m.position)) - Vec3::from_array(out.position)).length() < 1e-3);
            assert!(enters(&b, &out, &out, DT).is_none(), "it does not go back in");
        }
    }

    #[test]
    fn a_shot_goes_through_an_open_pair() {
        use tmf_modes::options::PortalOptions;
        use tmf_modes::portals::{Answer, Board, Change, Refused};
        let w = world();
        let on_wall = |x: f32| Portal::new(Vec3::new(x, HALF.y, 50.0), Vec3::NEG_Z, Vec3::Y);
        let (a, b) = (on_wall(0.0), on_wall(-30.0));
        let (eye, dir) = (Vec3::new(0.0, 4.0, 30.0), Vec3::new(0.0, -2.0, 20.0));
        let pair = [[a.gate(), b.gate()]];
        let s = shot(&w, &pair, eye, dir, 0.0, 100.0).unwrap();
        assert!(s.portal.normal.y > 0.99 && s.portal.center.distance(Vec3::new(-30.0, 0.0, 30.0)) < 2.0, "{:?}", s.portal);
        assert!(s.parts.len() == 2 && s.parts[0][1].distance(Vec3::new(0.0, 2.0, 50.0)) < 0.01 && s.parts[1][0].distance(Vec3::new(-30.0, 2.0, 49.84)) < 0.01, "{:?}", s.parts);
        assert!(shot(&w, &pair, eye, dir, 0.0, 30.0).is_none(), "the reach is that of the whole way");
        // Something on either side is in the way.
        assert!(s.is_clear(|_, _| false) && !s.is_clear(|p, _| p.x > -10.0) && !s.is_clear(|p, _| p.x < -10.0));
        assert_eq!(shot(&w, &pair, eye, Vec3::new(4.0, -2.0, 20.0), 0.0, 100.0).unwrap().parts.len(), 1, "beside it");

        // The second player through the pair of the first one; the server's way of asking.
        let go = |own_only: bool, both: bool| {
            let mut board = Board::default().with_options(&PortalOptions { own_only, ..Default::default() });
            for (slot, p) in [(0, a), (1, b)].into_iter().take(1 + usize::from(both)) {
                board.apply(&Change { owner: 0, slot, tick: 1, gate: Some(p.gate()) }, None);
            }
            let s = shot(&w, &board.pairs_for(1).collect::<Vec<_>>(), eye, dir, 0.0, 100.0).unwrap();
            match board.ask(&Change { owner: 1, slot: 0, tick: 1, gate: Some(s.portal.gate()) }, eye.to_array(), 0, |_| true) {
                Answer::All(_) => None,
                Answer::Owner(_, why) => Some(why),
            }
        };
        assert_eq!([go(false, true), go(false, false), go(true, true)], [None, Some(Refused::Taken), Some(Refused::Taken)]);

        // Between two that face each other it ends at the third.
        let back = Portal::new(Vec3::new(0.0, HALF.y, 20.0), Vec3::Z, Vec3::Y);
        let s = shot(&w, &[[a.gate(), back.gate()]], eye, Vec3::new(0.0, -0.01, 1.0), 0.0, f32::INFINITY).unwrap();
        assert!(s.parts.len() == portals::SHOT_WAYS + 1 && s.portal.gate().overlaps(&a.gate()), "{s:?}");
    }

    #[test]
    fn a_bar_on_the_wall_stops_no_shot_through_a_portal() {
        let ground = Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2) * Mat4::from_scale(Vec3::new(100.0, 200.0, 1.0));
        let facing = |at: Vec3, size: Vec3| Mat4::from_translation(at) * Mat4::from_rotation_y(std::f32::consts::PI) * Mat4::from_scale(size);
        let wall = facing(Vec3::new(0.0, 20.0, 50.0), Vec3::new(100.0, 40.0, 1.0));
        let bar = |x: f32| facing(Vec3::new(x, 2.8, 49.75), Vec3::new(3.0, 0.4, 1.0));
        let w = World::build(Triangles::of(&scene(&[ground, wall, bar(0.0), bar(-30.0)])));
        let pair = [[0.0, -30.0].map(|x| Portal::new(Vec3::new(x, HALF.y, 50.0), Vec3::NEG_Z, Vec3::Y).gate())];
        let s = shot(&w, &pair, Vec3::new(0.0, 3.8, 30.0), Vec3::new(0.0, -1.0, 20.0), 0.0, 200.0).unwrap();
        assert!(s.parts.len() == 2 && s.portal.normal.y > 0.99 && s.portal.center.distance(Vec3::new(-30.0, 0.0, -6.0)) < 2.0, "{s:?}");
    }

    #[test]
    fn a_shot_at_something_small_near_a_wall_never_ends_on_the_back_of_the_wall() {
        let ground = Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2) * Mat4::from_scale(Vec3::new(100.0, 200.0, 1.0));
        let facing = |at: Vec3, size: Vec3| Mat4::from_translation(at) * Mat4::from_rotation_y(std::f32::consts::PI) * Mat4::from_scale(size);
        let wall = facing(Vec3::new(0.0, 20.0, 50.0), Vec3::new(100.0, 40.0, 1.0));
        for out in [0.2, 0.5, 1.05] {
            let plate = facing(Vec3::new(-30.0, 2.0, 50.0 - out), Vec3::ONE);
            let w = World::build(Triangles::of(&scene(&[ground, wall, plate])));
            // From the wall outwards, as a shot out of a portal comes.
            let hit = Vec3::new(-30.0, 2.0, 50.0 - out);
            let found = settle(&w, hit, Vec3::Z, Vec3::NEG_Z);
            assert!(found.is_ok_and(|p| p.normal.z > 0.99 && p.center.z > 49.9), "the search alone finds the back: {found:?}");
            let p = fit(&w, hit, Vec3::Z, Vec3::NEG_Z);
            assert!(p.is_none(), "{out}: {p:?}");
            if out > BUMP {
                let pair = [[0.0, -30.0].map(|x| Portal::new(Vec3::new(x, HALF.y, 50.0), Vec3::NEG_Z, Vec3::Y).gate())];
                let s = shot(&w, &pair, Vec3::new(0.0, 2.0, 30.0), Vec3::Z, 0.0, 200.0);
                assert!(s.is_none(), "{out}: {s:?}");
            }
            // From the front there is room on the side that is seen.
            let s = shot(&w, &[], Vec3::new(-30.0, 2.0, 30.0), Vec3::Z, 0.0, 200.0).unwrap_or_else(|| panic!("{out}: no room"));
            assert!(s.portal.normal.z < -0.9 && s.portal.center.distance(Vec3::new(-30.0, HALF.y, 50.0)) < 2.5, "{out}: {s:?}");
        }
    }

    #[test]
    fn a_flat_shot_passes_the_blades_of_the_lawn_but_no_grid() {
        let ground = Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2) * Mat4::from_scale(Vec3::new(100.0, 200.0, 1.0));
        let facing = |at: Vec3, size: Vec3| Mat4::from_translation(at) * Mat4::from_rotation_y(std::f32::consts::PI) * Mat4::from_scale(size);
        let mut quads = vec![ground, facing(Vec3::new(0.0, 20.0, 50.0), Vec3::new(100.0, 40.0, 1.0))];
        quads.extend((-40..40).map(|z| facing(Vec3::new(0.0, 0.25, z as f32), Vec3::new(100.0, 0.5, 1.0))));
        let on = |x: f32| Portal::new(Vec3::new(x, HALF.y, 50.0), Vec3::NEG_Z, Vec3::Y).gate();
        let (eye, flat) = (Vec3::new(0.0, 3.0, 30.0), Vec3::new(0.0, -1.0, 12.0));
        for (name, passes) in [("StadiumGrassFence", true), ("StadiumRoadGrid", false), ("StadiumGrassOccNoFence", false)] {
            let mut s = scene(&quads);
            s.materials = ["StadiumGrass", name].map(|n| tmf_scene::Material { source_path: format!("Stadium\\Media\\Material\\{n}.Material.Gbx"), ..Default::default() }).into();
            s.instances[2..].iter_mut().for_each(|i| i.material = 1);
            let w = World::build(Triangles::with_portals_on(&s, &Surfaces::default()));
            let alone = shot(&w, &[], eye - Vec3::Z * 30.0, flat, 0.0, 100.0);
            let paired = shot(&w, &[[on(0.0), on(-30.0)]], eye, flat, 0.0, 100.0).filter(|s| s.parts.len() == 2);
            assert_eq!([&alone, &paired].map(|s| s.as_ref().is_some_and(|s| s.portal.normal.y > 0.99)), [passes; 2], "{name}: {alone:?} {paired:?}");
            assert!(World::build(Triangles::of(&s)).ray(Vec3::new(0.0, 0.3, 0.5), Vec3::Z, 5.0).is_some(), "what the modes throw still meets it");
        }
    }

    #[test]
    fn driving_past_or_beside_a_portal_does_nothing() {
        let a = Portal::new(Vec3::new(0.0, HALF.y, 50.0), Vec3::NEG_Z, Vec3::Y);
        assert!(drive_into(&a, driving(Vec3::new(8.0, 0.0, 20.0), 0.0, 60.0), 45).is_none(), "beside");
        for (x, goes) in [(1.9, true), (2.05, true), (2.3, false)] {
            assert_eq!(drive_into(&a, driving(Vec3::new(x, 0.0, 40.0), 0.0, 12.0), 80).is_some(), goes, "its middle {x} m beside that of the opening");
        }
        assert!(drive_into(&a, driving(Vec3::new(-20.0, 0.0, 48.0), std::f32::consts::FRAC_PI_2, 60.0), 80).is_none(), "along the wall");
        assert!(drive_into(&a, driving(Vec3::new(0.0, 0.0, 80.0), std::f32::consts::PI, 60.0), 40).is_none(), "from behind");
    }

    #[test]
    fn a_floor_portal_takes_the_car_that_drives_over_it() {
        let floor = Portal::new(Vec3::new(0.0, 0.0, 30.0), Vec3::Y, Vec3::Z);
        let wall = Portal::new(Vec3::new(40.0, HALF.y, 0.0), Vec3::X, Vec3::Y);
        let (m, e) = drive_into(&floor, driving(Vec3::new(1.0, 0.0, 0.0), 0.0, 200.0), 60).expect("goes in");
        let (out, _) = leave(&floor, &wall, &m, e);
        assert!((Vec3::from_array(out.velocity) - Vec3::X * 200.0).length() < 1e-2, "{:?}", out.velocity);
        assert!((car_rot(&out) * Vec3::Y - Vec3::Y).length() < 1e-3, "upright");
        assert!(out.position[1] > 0.0 && out.position[1] < 0.2, "at the lower edge: {}", out.position[1]);
        // Out of the floor it flies up.
        let (into, e) = drive_into(&wall, driving(Vec3::new(60.0, 0.0, 0.0), -std::f32::consts::FRAC_PI_2, 50.0), 60).expect("goes in");
        let (up, _) = leave(&wall, &floor, &into, e);
        assert!((Vec3::from_array(up.velocity) - Vec3::Y * 50.0).length() < 1e-2);
        assert!(gap(&floor, &up) > 0.0);
    }

    #[test]
    fn a_car_falls_into_the_floor_however_it_stands_or_lies_there() {
        let floor = Portal::new(Vec3::ZERO, Vec3::Y, Vec3::Z);
        let wall = Portal::new(Vec3::new(40.0, HALF.y, 0.0), Vec3::X, Vec3::Y);
        let ceiling = Portal::new(Vec3::new(0.0, 30.0, 0.0), Vec3::NEG_Y, Vec3::Z);
        let turned = |angle: f32, height: f32| CarMotion { rotation: Quat::from_rotation_z(angle).to_array(), ..driving(Vec3::Y * height, 0.0, 0.0) };
        // On the wheels, on the roof, on the side.
        for m in [turned(0.0, 0.0), turned(std::f32::consts::PI, 1.4), turned(std::f32::consts::FRAC_PI_2, 1.1)] {
            let (m, e) = drive_into(&floor, m, 3).expect("falls in");
            assert_eq!(e, Entry::Dropped);
            for out in [wall, ceiling, Portal { center: Vec3::X * 90.0, ..floor }] {
                let (o, rigid) = leave(&floor, &out, &m, e);
                assert!((car_rot(&o) * Vec3::Y - Vec3::Y).length() < 1e-3, "on its wheels");
                assert!((Vec3::from_array(o.velocity) - out.normal * OUT_SPEED).length() < 1e-3);
                assert!((gap(&out, &o) - OUT_GAP).abs() < 1e-3 && !out.is_left_by(&o));
                assert!((rigid.point(Vec3::from_array(m.position)) - Vec3::from_array(o.position)).length() < 1e-3);
            }
        }
        assert!(drive_into(&floor, driving(Vec3::X * 2.4, 0.0, 0.0), 3).is_none(), "less than half of it is over the hole");
        assert!(floor.is_left_by(&driving(Vec3::X * 3.0, 0.0, 0.0)) && floor.is_left_by(&driving(Vec3::Y * 1.2, 0.0, 0.0)));
        assert!(drive_into(&wall, driving(Vec3::new(42.4, 0.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0), 3).is_none(), "a wall pulls nobody in");
    }

    #[test]
    fn only_what_is_too_fast_or_does_not_fit_goes_through_as_a_whole() {
        let wall = Portal::new(Vec3::new(0.0, HALF.y, 50.0), Vec3::NEG_Z, Vec3::Y);
        let floor = Portal::new(Vec3::ZERO, Vec3::Y, Vec3::Z);
        for speed in [0.0, 1.0, FAST - 0.1, FAST + 0.1, 60.0, 270.0] {
            for yaw in [0.0, 0.2, std::f32::consts::PI] {
                assert!(!leaps(&wall, &driving(Vec3::new(0.0, 0.0, 47.0), yaw, speed * yaw.cos()), DT), "{speed} {yaw}");
            }
            assert_eq!(leaps(&floor, &driving(Vec3::Y * 0.05, 0.0, speed), DT), speed > FAST, "{speed}");
        }
        for (speed, whole) in [(0.0, false), (NUDGED - 0.1, false), (NUDGED + 0.1, true), (60.0, true)] {
            assert_eq!(leaps(&wall, &driving(Vec3::new(1.6, 0.0, 47.0), 0.0, speed), DT), whole, "{speed}");
        }
        assert!(!leaps(&wall, &driving(Vec3::ZERO, 0.0, 20.0), DT), "far away");
        for (y, down, whole) in [(0.03, 0.8, false), (0.03, 4.0, true), (-0.2, 0.0, true)] {
            let m = driving(Vec3::new(0.0, y, 46.8), 0.0, 20.0);
            let velocity = [m.velocity[0], -down, m.velocity[2]];
            assert_eq!(leaps(&wall, &CarMotion { velocity, ..m }, DT), whole, "{y} m over the sill, {down} m/s down");
        }
    }

    #[test]
    fn a_car_in_the_opening_reaches_through() {
        let (a, b) = (Portal::new(Vec3::new(0.0, HALF.y, 50.0), Vec3::NEG_Z, Vec3::Y), Portal::new(Vec3::new(40.0, HALF.y, 0.0), Vec3::X, Vec3::Y));
        let floor = Portal::new(Vec3::new(0.0, 0.0, -50.0), Vec3::Y, Vec3::Z);
        let doors = [(a, b), (b, a), (floor, b), (b, floor)];
        assert_eq!(reaches(doors, &driving(Vec3::new(0.0, 0.0, 49.0), 0.0, 0.0)), Some((a, b)));
        assert_eq!(reaches(doors, &driving(Vec3::new(0.0, 0.0, 49.0), 1.0, 0.0)), Some((a, b)));
        assert_eq!(reaches(doors, &driving(Vec3::new(41.0, 0.0, 0.0), 1.0, 0.0)), Some((b, a)));
        for (x, z) in [(0.0, 47.5), (4.0, 49.0), (0.0, 54.0), (0.0, -50.0)] {
            assert_eq!(reaches(doors, &driving(Vec3::new(x, 0.0, z), 0.0, 0.0)), None, "{x} {z}");
        }
    }

    #[test]
    fn the_camera_looks_through_the_portal_the_car_is_in() {
        let (a, b) = (Portal::new(Vec3::new(0.0, HALF.y, 50.0), Vec3::NEG_Z, Vec3::Y), Portal::new(Vec3::new(40.0, HALF.y, 0.0), Vec3::X, Vec3::Y));
        let car = Vec3::new(40.5, 1.0, 0.0);
        let eye = carry_camera(&b, &a, Vec3::new(34.0, 4.0, 0.0), car).unwrap().point(Vec3::new(34.0, 4.0, 0.0));
        assert!(eye.distance(Vec3::new(0.0, 4.0, 44.0)) < 1e-3, "{eye}");
        assert!(carry_camera(&b, &a, Vec3::new(41.0, 4.0, 0.0), car).is_none());
        assert!(carry_camera(&b, &a, Vec3::new(36.0, 3.0, 8.0), Vec3::new(44.0, 1.0, 8.0)).is_none(), "past the opening");
    }

    #[test]
    fn the_camera_comes_out_of_the_wall() {
        let b = Portal::new(Vec3::new(40.0, HALF.y, 0.0), Vec3::X, Vec3::Y);
        let car = Vec3::new(44.0, 1.0, 0.0);
        let cam = pull_camera(&b, Vec3::new(36.0, 3.0, 0.0), car);
        assert!((cam.x - 40.3).abs() < 1e-4 && cam.y > 1.0 && cam.y < 3.0);
        let free = Vec3::new(41.0, 3.0, 0.0);
        assert_eq!(pull_camera(&b, free, car), free);
        let far = Vec3::new(36.0, 3.0, 60.0);
        assert_eq!(pull_camera(&b, far, Vec3::new(44.0, 1.0, 60.0)), far, "another wall is none of its business");
    }
}
