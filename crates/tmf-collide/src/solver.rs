//! Collisions between cars as a pure function: motions in, motions out. The cars are their collision ellipsoids; the
//! contacts are resolved by sequential impulses. The original has no car-to-car contact in a race, so nothing here is
//! ported; how a hit feels is set in [`Tuning`] alone.

use std::cmp::Ordering;

use tmf_scene::{CarBody, CarMotion, Ellipsoid};

use crate::math::*;

/// Every value that decides how a push feels, in one place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tuning {
    /// Share of the closing speed the cars bounce back with (0 = they stay together, 1 = billiard balls).
    pub restitution: f64,
    /// Closing speed below which nothing bounces (m/s).
    pub bounce_from: f64,
    /// Sideways drag between touching cars, as a share of the push.
    pub friction: f64,
    /// How much of the real spin a hit gives about the car's up axis (0 = none, 1 = full physics).
    pub spin_yaw: f64,
    /// The same for rolling over and nodding, for cars in the air.
    pub spin_tilt: f64,
    /// Share of an overlap that is taken back per tick.
    pub separation_rate: f64,
    /// Most a car is shifted out of an overlap per tick (m). Small against the wheel radius, so the track's own
    /// collision always pushes the car back before it could get through a wall.
    pub max_separation: f64,
    /// Overlap that is left alone (m).
    pub slop: f64,
    /// Share of the speed a car comes back with from a [`Block`]; there is no limit to how hard a block stops.
    pub block_restitution: f64,
    /// Cars that start in each other (start line, respawn) collide once there was this much room between them (m).
    pub clear_distance: f64,
}

impl Default for Tuning {
    fn default() -> Tuning {
        Tuning {
            restitution: 0.25,
            bounce_from: 1.0,
            friction: 0.15,
            spin_yaw: 0.35,
            spin_tilt: 0.1,
            separation_rate: 0.3,
            max_separation: 0.04,
            slop: 0.01,
            block_restitution: 0.1,
            clear_distance: 0.15,
        }
    }
}

impl Tuning {
    /// Overrides from a list like `restitution=0.4,spin_yaw=0`; the names are the fields above.
    pub fn with(mut self, list: &str) -> Result<Tuning, String> {
        for item in list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let (key, value) = item.split_once('=').ok_or_else(|| format!("{item}: expected name=value"))?;
            let value: f64 =
                value.trim().parse().ok().filter(|v: &f64| v.is_finite() && *v >= 0.0).ok_or_else(|| format!("{item}: not a positive number"))?;
            let field = match key.trim() {
                "restitution" => &mut self.restitution,
                "bounce_from" => &mut self.bounce_from,
                "friction" => &mut self.friction,
                "spin_yaw" => &mut self.spin_yaw,
                "spin_tilt" => &mut self.spin_tilt,
                "separation_rate" => &mut self.separation_rate,
                "max_separation" => &mut self.max_separation,
                "slop" => &mut self.slop,
                "block_restitution" => &mut self.block_restitution,
                "clear_distance" => &mut self.clear_distance,
                other => return Err(format!("{other}: no such value")),
            };
            *field = value;
        }
        self.restitution = self.restitution.min(1.0);
        self.block_restitution = self.block_restitution.min(1.0);
        self.separation_rate = self.separation_rate.min(1.0);
        Ok(self)
    }
}

/// Longest way two cars move against each other between two overlap tests (m); thinner than any car part.
const SWEEP_STEP: f64 = 0.2;
/// Enough for twice the game's speed limit (2 x 277.8 m/s x 10 ms = 5.6 m).
const MAX_SWEEP_STEPS: usize = 48;
/// Most rounds; a hit with several contact points needs some dozens, and stopping early favours the first of them.
const IMPULSE_ROUNDS: usize = 400;
/// The impulses are found when no contact changes a speed by more in a round (m/s).
const SETTLED: f64 = 1e-7;
const NORMAL_ROUNDS: usize = 32;

/// The body of a car, the same for the whole race.
#[derive(Clone, Debug)]
pub struct Shape {
    /// In car space.
    ellipsoids: Vec<Ellipsoid>,
    body: CarBody,
    /// Around the centre of mass, contains every ellipsoid.
    radius: f64,
}

impl Shape {
    pub fn new(ellipsoids: Vec<Ellipsoid>, body: CarBody) -> Shape {
        let com = wide(body.center_of_mass);
        let reach = |e: &Ellipsoid| len(sub(wide(e.center), com)) + e.radii.iter().fold(0.0, |m, r| f64::from(*r).max(m));
        let radius = ellipsoids.iter().map(reach).fold(0.0, f64::max);
        Shape { ellipsoids, body, radius }
    }

    pub(crate) fn center_of_mass(&self) -> V {
        wide(self.body.center_of_mass)
    }
}

/// One car at the start of a tick.
#[derive(Clone, Copy, Debug)]
pub struct Car<'a> {
    pub shape: &'a Shape,
    pub motion: CarMotion,
    /// Drives on its wheels. Two such cars push each other along the road only, never up or into it.
    pub grounded: bool,
}

/// A box that does not move during a tick: a closed gate or a part of one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Block {
    pub center: [f32; 3],
    /// Horizontal unit vector.
    pub forward: [f32; 3],
    /// Unit vector at right angles to it, straight up but for tilted blades.
    pub up: [f32; 3],
    /// Half of the width (across both), the height (along `up`) and the depth (along `forward`). A depth of a metre is five
    /// steps of the overlap test, so no speed carries a car through it.
    pub half: [f32; 3],
}

impl Block {
    /// Across, up, forward.
    fn axes(&self) -> [V; 3] {
        let (f, up) = (wide(self.forward), wide(self.up));
        [cross(up, f), up, f]
    }

    /// Distance of a point from the box, 0 inside.
    pub fn distance(&self, p: [f32; 3]) -> f32 {
        self.far(wide(p)) as f32
    }

    fn far(&self, p: V) -> f64 {
        let d = sub(p, wide(self.center));
        let axes = self.axes();
        len(std::array::from_fn(|i| (dot(d, axes[i]).abs() - f64::from(self.half[i])).max(0.0)))
    }

    /// The way out for an ellipsoid no farther away than `within`: normal towards it, its nearest point and the gap.
    /// Only the faces count, so the edges reach a little farther than they look. `level`: a car on its wheels is never
    /// lifted over the box or pressed under it.
    fn touch(&self, b: &Blob, within: f64, level: bool) -> Option<Touch> {
        let d = sub(b.center, wide(self.center));
        let mut best: Option<(f64, V)> = None;
        for (i, axis) in self.axes().into_iter().enumerate() {
            let at = dot(d, axis);
            let n = if at < 0.0 { scale(axis, -1.0) } else { axis };
            let gap = at.abs() - f64::from(self.half[i]) - dot(n, mul(&b.m, n)).sqrt();
            if gap > within {
                return None;
            }
            if !(level && axis[1].abs() > 0.5) && best.is_none_or(|(g, _)| gap > g) {
                best = Some((gap, n));
            }
        }
        let (gap, normal) = best?;
        Some(Touch { normal, point: sub(b.center, support(&b.m, normal).0), gap })
    }
}

/// An ellipsoid in world space: `m` maps a direction to `R diag(r^2) R^T` of it.
struct Blob {
    center: V,
    m: M,
    reach: f64,
}

fn blob(e: &Ellipsoid, com_local: V, com: V, q: [f64; 4], r: &M) -> Blob {
    let axes = matrix(unit_quat(quat_mul(q, e.rotation.map(f64::from))));
    let sq = wide(e.radii).map(|x| x * x);
    let m: M = std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| axes[i][k] * sq[k] * axes[j][k]).sum()));
    let reach = e.radii.iter().fold(0.0, |m, x| f64::from(*x).max(m));
    Blob { center: add(com, mul(r, sub(wide(e.center), com_local))), m, reach }
}

/// Farthest surface point along `n` from the centre, and how fast it moves sideways when `n` turns (upper bound).
fn support(m: &M, n: V) -> (V, f64) {
    let mn = mul(m, n);
    let h = dot(n, mn).sqrt().max(1e-9);
    let bend = ((m[0][0] + m[1][1] + m[2][2]) - dot(mn, mn) / (h * h)) / h;
    (scale(mn, 1.0 / h), bend)
}

struct Touch {
    /// From the first to the second car.
    normal: V,
    point: V,
    /// Negative: overlap.
    gap: f64,
}

/// The contact of two ellipsoids no farther apart than `within`.
///
/// The gap along a direction is a concave function of it and never larger than the real gap, so the search climbs to the
/// best direction and gives up as soon as one direction shows enough room.
///
/// `toward`: from the first car to the second. A part that got past the middle of its counterpart (a wheel between the
/// other car's wheels) would push the cars further into each other; it pushes along `toward` instead.
fn touch(a: &Blob, b: &Blob, within: f64, toward: V) -> Option<Touch> {
    let d = sub(b.center, a.center);
    if len(d) > a.reach + b.reach + within {
        return None;
    }
    let mut n = unit(d).unwrap_or(toward);
    let mut round = 0;
    loop {
        let (pa, bend_a) = support(&a.m, n);
        let (pb, bend_b) = support(&b.m, n);
        // From the surface point of `a` to that of `b`.
        let g = sub(d, add(pa, pb));
        let gap = dot(g, n);
        if gap > within {
            return None;
        }
        let side = sub(g, scale(n, gap));
        round += 1;
        if round == NORMAL_ROUNDS || dot(side, side) < 1e-14 {
            if dot(n, toward) < 0.0 {
                n = toward;
                round = NORMAL_ROUNDS - 1;
                continue;
            }
            let point = scale(add(add(a.center, pa), sub(b.center, pb)), 0.5);
            return Some(Touch { normal: n, point, gap });
        }
        n = unit(add(n, scale(side, 1.0 / (bend_a + bend_b + gap.max(0.0)).max(1e-6)))).unwrap_or(toward);
    }
}

/// Working state of a car; `v` belongs to the centre of mass.
struct Body<'a> {
    shape: &'a Shape,
    com_local: V,
    com: V,
    q: [f64; 4],
    r: M,
    v: V,
    w: V,
    inv_mass: f64,
    /// Inverse inertia in car axes after [`Tuning::spin_yaw`] and [`Tuning::spin_tilt`].
    inv_inertia: V,
    grounded: bool,
    shift: V,
    pushed: bool,
}

impl<'a> Body<'a> {
    fn new(car: &Car<'a>, t: &Tuning) -> Body<'a> {
        let m = &car.motion;
        let q = unit_quat(m.rotation.map(f64::from));
        let r = matrix(q);
        let com_local = wide(car.shape.body.center_of_mass);
        let inv = wide(car.shape.body.inverse_inertia);
        Body {
            shape: car.shape,
            com_local,
            com: add(wide(m.position), mul(&r, com_local)),
            q,
            r,
            v: wide(m.velocity),
            w: wide(m.angular_velocity),
            inv_mass: 1.0 / f64::from(car.shape.body.mass),
            inv_inertia: [inv[0] * t.spin_tilt, inv[1] * t.spin_yaw, inv[2] * t.spin_tilt],
            grounded: car.grounded,
            shift: [0.0; 3],
            pushed: false,
        }
    }

    fn up(&self) -> V {
        [self.r[0][1], self.r[1][1], self.r[2][1]]
    }

    /// Where a push along the road acts on a car on its wheels: at the height of its centre of mass. The road takes up
    /// what would tip the car over, so the push only turns it.
    fn road_arm(&self, arm: V) -> V {
        let up = self.up();
        sub(arm, scale(up, dot(arm, up)))
    }

    fn center_at(&self, time: f64) -> V {
        add(self.com, scale(self.v, time))
    }

    /// The ellipsoids `time` seconds later when nothing acts on the car.
    fn blobs_at(&self, time: f64) -> Vec<Blob> {
        let com = self.center_at(time);
        let half = scale(self.w, 0.5 * time);
        let turned = quat_mul([half[0], half[1], half[2], 0.0], self.q);
        let q = unit_quat(std::array::from_fn(|i| self.q[i] + turned[i]));
        let r = matrix(q);
        self.shape.ellipsoids.iter().map(|e| blob(e, self.com_local, com, q, &r)).collect()
    }

    fn turn(&self, torque: V) -> V {
        let local = mul_transposed(&self.r, torque);
        mul(&self.r, [local[0] * self.inv_inertia[0], local[1] * self.inv_inertia[1], local[2] * self.inv_inertia[2]])
    }

    fn speed_at(&self, arm: V) -> V {
        add(self.v, cross(self.w, arm))
    }

    fn push(&mut self, impulse: V, arm: V) {
        self.v = add(self.v, scale(impulse, self.inv_mass));
        self.w = add(self.w, self.turn(cross(arm, impulse)));
        self.pushed = true;
    }

    /// How much speed along `n` a unit impulse along `n` gives at `arm`.
    fn give(&self, arm: V, n: V) -> f64 {
        self.inv_mass + dot(cross(self.turn(cross(arm, n)), arm), n)
    }
}

struct Contact {
    a: usize,
    b: usize,
    normal: V,
    arm_a: V,
    arm_b: V,
    /// Speed apart the contact has to end with.
    target: f64,
    normal_mass: f64,
    side: Option<(V, f64)>,
    push: f64,
    drag: f64,
}

fn speed_apart(bodies: &[Body], a: usize, b: usize, arm_a: V, arm_b: V) -> V {
    sub(bodies[b].speed_at(arm_b), bodies[a].speed_at(arm_a))
}

/// Two mutable bodies; `a < b`.
fn two<'s, 'a>(bodies: &'s mut [Body<'a>], a: usize, b: usize) -> (&'s mut Body<'a>, &'s mut Body<'a>) {
    let (left, right) = bodies.split_at_mut(b);
    (&mut left[a], &mut right[0])
}

/// Two cars on their wheels push each other along the road.
fn along_road(n: V, a: &Body, b: &Body) -> V {
    let Some(up) = unit(add(a.up(), b.up())) else { return n };
    let flat = |v: V| sub(v, scale(up, dot(v, up)));
    let level = flat(n);
    if len(level) > 0.3 {
        return unit(level).unwrap_or(n);
    }
    unit(flat(sub(b.com, a.com))).unwrap_or(n)
}

/// First contact of the pair within the tick, as contacts for the impulse rounds, and the overlap at its start.
fn meet(bodies: &[Body], a: usize, b: usize, dt: f64, t: &Tuning, out: &mut Vec<Contact>) -> Option<(V, f64)> {
    let (ba, bb) = (&bodies[a], &bodies[b]);
    let (ra, rb) = (ba.shape.radius, bb.shape.radius);
    let travel = (len(sub(bb.v, ba.v)) + len(ba.w) * ra + len(bb.w) * rb) * dt;
    let between = sub(bb.com, ba.com);
    if len(between) > ra + rb + travel + t.slop {
        return None;
    }
    let toward = unit(between).unwrap_or([1.0, 0.0, 0.0]);
    let steps = ((travel / SWEEP_STEP).ceil() as usize).clamp(1, MAX_SWEEP_STEPS);
    let level = ba.grounded && bb.grounded;
    for step in 0..=steps {
        let time = dt * step as f64 / steps as f64;
        if len(sub(bb.center_at(time), ba.center_at(time))) > ra + rb + t.slop {
            continue;
        }
        let (blobs_a, blobs_b) = (ba.blobs_at(time), bb.blobs_at(time));
        let mut found: Vec<Touch> = Vec::new();
        for x in &blobs_a {
            found.extend(blobs_b.iter().filter_map(|y| touch(x, y, t.slop, toward)));
        }
        if level {
            for f in &mut found {
                f.normal = along_road(f.normal, ba, bb);
            }
        }
        let (com_a, com_b) = (ba.center_at(time), bb.center_at(time));
        let arms = |f: &Touch| {
            let (arm_a, arm_b) = (sub(f.point, com_a), sub(f.point, com_b));
            if level { (ba.road_arm(arm_a), bb.road_arm(arm_b)) } else { (arm_a, arm_b) }
        };
        let closing = |f: &Touch| {
            let (arm_a, arm_b) = arms(f);
            dot(speed_apart(bodies, a, b, arm_a, arm_b), f.normal) < -1e-6
        };
        if found.is_empty() || (step > 0 && !found.iter().any(closing)) {
            continue;
        }
        for f in &found {
            let (arm_a, arm_b) = arms(f);
            let rel = speed_apart(bodies, a, b, arm_a, arm_b);
            let vn = dot(rel, f.normal);
            let slide = sub(rel, scale(f.normal, vn));
            let slide = unit(if level { ba.road_arm(slide) } else { slide });
            out.push(Contact {
                a,
                b,
                normal: f.normal,
                arm_a,
                arm_b,
                target: if vn < -t.bounce_from { -t.restitution * vn } else { 0.0 },
                normal_mass: 1.0 / (ba.give(arm_a, f.normal) + bb.give(arm_b, f.normal)),
                side: slide.map(|s| (s, 1.0 / (ba.give(arm_a, s) + bb.give(arm_b, s)))),
                push: 0.0,
                drag: 0.0,
            });
        }
        let deepest = found.iter().min_by(|x, y| x.gap.total_cmp(&y.gap)).filter(|_| step == 0)?;
        return (deepest.gap < -t.slop).then_some((deepest.normal, -deepest.gap - t.slop));
    }
    None
}

struct BlockContact {
    car: usize,
    /// Away from the block.
    normal: V,
    arm: V,
    target: f64,
    normal_mass: f64,
    side: Option<(V, f64)>,
    push: f64,
    drag: f64,
}

/// [`meet`] for a car and a block.
fn meet_block(body: &Body, car: usize, block: &Block, dt: f64, t: &Tuning, out: &mut Vec<BlockContact>) -> Option<(V, f64)> {
    let radius = body.shape.radius;
    let travel = (len(body.v) + len(body.w) * radius) * dt;
    if block.far(body.com) > radius + travel + t.slop {
        return None;
    }
    let steps = ((travel / SWEEP_STEP).ceil() as usize).clamp(1, MAX_SWEEP_STEPS);
    for step in 0..=steps {
        let time = dt * step as f64 / steps as f64;
        let com = body.center_at(time);
        if block.far(com) > radius + t.slop {
            continue;
        }
        let mut found: Vec<Touch> = body.blobs_at(time).iter().filter_map(|b| block.touch(b, t.slop, body.grounded)).collect();
        if body.grounded {
            let up = body.up();
            for f in &mut found {
                // Along the road; on a slope as steep as the block nothing is left of it.
                let along = sub(f.normal, scale(up, dot(f.normal, up)));
                if len(along) > 0.3 {
                    f.normal = unit(along).unwrap_or(f.normal);
                }
            }
        }
        let arm = |f: &Touch| {
            let arm = sub(f.point, com);
            if body.grounded { body.road_arm(arm) } else { arm }
        };
        if found.is_empty() || (step > 0 && !found.iter().any(|f| dot(body.speed_at(arm(f)), f.normal) < -1e-6)) {
            continue;
        }
        // The share of the tick that is still free road.
        let free = step.saturating_sub(1) as f64 / steps as f64;
        for f in &found {
            let arm = arm(f);
            let rel = body.speed_at(arm);
            let vn = dot(rel, f.normal);
            let slide = sub(rel, scale(f.normal, vn));
            let slide = unit(if body.grounded { body.road_arm(slide) } else { slide });
            out.push(BlockContact {
                car,
                normal: f.normal,
                arm,
                target: match step {
                    0 if vn < -t.bounce_from => -t.block_restitution * vn,
                    0 => 0.0,
                    _ => vn.min(0.0) * free,
                },
                normal_mass: 1.0 / body.give(arm, f.normal),
                side: slide.map(|s| (s, 1.0 / body.give(arm, s))),
                push: 0.0,
                drag: 0.0,
            });
        }
        let deepest = found.iter().min_by(|x, y| x.gap.total_cmp(&y.gap)).filter(|_| step == 0)?;
        return (deepest.gap < -t.slop).then_some((deepest.normal, -deepest.gap - t.slop));
    }
    None
}

fn apply(bodies: &mut [Body], c: &Contact, impulse: V) {
    let (a, b) = two(bodies, c.a, c.b);
    a.push(scale(impulse, -1.0), c.arm_a);
    b.push(impulse, c.arm_b);
}

/// Any order of the players must give the same bits, so the cars are worked on in the order of their state.
fn by_state(a: &Car, b: &Car) -> Ordering {
    let key = |c: &Car| {
        let m = c.motion;
        [
            m.position[0], m.position[1], m.position[2], m.velocity[0], m.velocity[1], m.velocity[2], m.rotation[0], m.rotation[1],
            m.rotation[2], m.rotation[3], m.angular_velocity[0], m.angular_velocity[1], m.angular_velocity[2],
            f32::from(u8::from(c.grounded)),
        ]
    };
    key(a).iter().zip(key(b)).map(|(x, y)| x.total_cmp(&y)).find(|o| o.is_ne()).unwrap_or(Ordering::Equal)
}

/// Motions of the cars for the coming tick of `dt` seconds. `pairs`: which cars may touch (indices into `cars`). A car
/// that touches nothing keeps its motion bit by bit.
pub fn solve(cars: &[Car], pairs: &[(usize, usize)], dt: f32, t: &Tuning) -> Vec<CarMotion> {
    solve_with_blocks(cars, pairs, &[], &[], dt, t)
}

/// [`solve`] with boxes in the way; `walls`: which car a block stops, as (car, block).
pub fn solve_with_blocks(cars: &[Car], pairs: &[(usize, usize)], blocks: &[Block], walls: &[(usize, usize)], dt: f32, t: &Tuning) -> Vec<CarMotion> {
    let mut order: Vec<usize> = (0..cars.len()).collect();
    order.sort_by(|x, y| by_state(&cars[*x], &cars[*y]));
    let mut place = vec![0; cars.len()];
    for (k, i) in order.iter().enumerate() {
        place[*i] = k;
    }
    let mut pairs: Vec<(usize, usize)> =
        pairs.iter().filter(|(a, b)| a != b).map(|&(a, b)| (place[a].min(place[b]), place[a].max(place[b]))).collect();
    pairs.sort_unstable();
    pairs.dedup();
    let mut walls: Vec<(usize, usize)> = walls.iter().map(|&(car, block)| (place[car], block)).collect();
    walls.sort_unstable();
    walls.dedup();

    let mut bodies: Vec<Body> = order.iter().map(|i| Body::new(&cars[*i], t)).collect();
    let mut contacts = Vec::new();
    for &(a, b) in &pairs {
        let Some((normal, depth)) = meet(&bodies, a, b, f64::from(dt), t, &mut contacts) else { continue };
        let way = (depth * t.separation_rate).min(t.max_separation);
        let share = bodies[a].inv_mass / (bodies[a].inv_mass + bodies[b].inv_mass);
        for (k, part) in [(a, -way * share), (b, way * (1.0 - share))] {
            let mut shift = scale(normal, part);
            let up = bodies[k].up();
            let down = dot(shift, up).min(0.0);
            if bodies[k].grounded {
                shift = sub(shift, scale(up, down));
            }
            bodies[k].shift = add(bodies[k].shift, shift);
        }
    }
    let mut stops = Vec::new();
    for &(k, block) in &walls {
        let Some((normal, depth)) = meet_block(&bodies[k], k, &blocks[block], f64::from(dt), t, &mut stops) else { continue };
        // What another car shifted it into the block is taken back as well.
        let into = dot(bodies[k].shift, normal).min(0.0);
        bodies[k].shift = add(bodies[k].shift, scale(normal, (depth * t.separation_rate).min(t.max_separation) - into));
    }

    for _ in 0..IMPULSE_ROUNDS {
        let mut change = 0.0f64;
        for c in &mut contacts {
            let speed = dot(speed_apart(&bodies, c.a, c.b, c.arm_a, c.arm_b), c.normal);
            let push = (c.push + (c.target - speed) * c.normal_mass).max(0.0);
            let more = push - c.push;
            c.push = push;
            if more != 0.0 {
                change = change.max(more.abs() / c.normal_mass);
                apply(&mut bodies, c, scale(c.normal, more));
            }
            let Some((side, mass)) = c.side else { continue };
            let slide = dot(speed_apart(&bodies, c.a, c.b, c.arm_a, c.arm_b), side);
            let most = t.friction * c.push;
            let drag = (c.drag - slide * mass).clamp(-most, most);
            let more = drag - c.drag;
            c.drag = drag;
            if more != 0.0 {
                change = change.max(more.abs() / mass);
                apply(&mut bodies, c, scale(side, more));
            }
        }
        // Last in every round: whatever the cars do to each other, the block has the final word.
        for c in &mut stops {
            let body = &mut bodies[c.car];
            let push = (c.push + (c.target - dot(body.speed_at(c.arm), c.normal)) * c.normal_mass).max(0.0);
            let more = push - c.push;
            c.push = push;
            if more != 0.0 {
                change = change.max(more.abs() / c.normal_mass);
                body.push(scale(c.normal, more), c.arm);
            }
            let Some((side, mass)) = c.side else { continue };
            let most = t.friction * c.push;
            let drag = (c.drag - dot(body.speed_at(c.arm), side) * mass).clamp(-most, most);
            let more = drag - c.drag;
            c.drag = drag;
            if more != 0.0 {
                change = change.max(more.abs() / mass);
                body.push(scale(side, more), c.arm);
            }
        }
        if change < SETTLED {
            break;
        }
    }

    let mut out: Vec<CarMotion> = cars.iter().map(|c| c.motion).collect();
    for (k, body) in bodies.iter().enumerate() {
        let m = &mut out[order[k]];
        if body.pushed {
            m.velocity = narrow(body.v);
            let most = f64::from(body.shape.body.max_angular_speed);
            let spin = len(body.w);
            m.angular_velocity = narrow(if most > 0.0 && spin > most { scale(body.w, most / spin) } else { body.w });
        }
        let way = len(body.shift);
        if way > 0.0 {
            let shift = scale(body.shift, (t.max_separation / way).min(1.0));
            m.position = narrow(add(wide(m.position), shift));
        }
    }
    out
}

/// More than `distance` between the two cars.
pub fn apart(a: &Car, b: &Car, distance: f64) -> bool {
    let t = Tuning::default();
    let (a, b) = (Body::new(a, &t), Body::new(b, &t));
    let between = sub(b.com, a.com);
    if len(between) > a.shape.radius + b.shape.radius + distance {
        return true;
    }
    let toward = unit(between).unwrap_or([1.0, 0.0, 0.0]);
    let blobs_b = b.blobs_at(0.0);
    !a.blobs_at(0.0).iter().any(|x| blobs_b.iter().any(|y| touch(x, y, distance, toward).is_some()))
}
