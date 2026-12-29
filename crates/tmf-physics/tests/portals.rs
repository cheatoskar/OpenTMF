//! Portals as holes (ABI 11) on a made-up track: grounds and walls in place of the replay's blocks. Data as in
//! `forever.rs`; without it, or with an older library, the tests are skipped with a notice.

use std::f32::consts::{FRAC_PI_2, PI};
use std::path::PathBuf;
use std::time::Instant;

use glam::{Mat3, Quat, Vec3};
use tmf_physics::sandbox::{Backend, OpenParams, Sandbox};
use tmf_physics::static_mesh::{StaticMesh, with_static_mesh};
use tmf_physics::{ForeverSimulation, Options};
use tmf_physics_sys::{FvPortal, PortalApi};
use tmf_scene::{CarMotion, Input, InputAction, Mode, PortalHole, Simulation};

/// As `PAST` and `HALF` in `crates/tmf-client/src/portal.rs`.
const PAST: f32 = 0.05;
const HALF: [f32; 2] = [2.2, 3.0];

fn data() -> Option<(PathBuf, PathBuf)> {
    let packs = tmf_paths::find_packs(None).unwrap_or_default();
    let replay = std::env::var("TMF_REPLAY").map(PathBuf::from).unwrap_or_else(|_| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/C15-Speed_4869.Replay.Gbx")
    });
    if !tmf_paths::is_packs_dir(&packs) || !replay.is_file() {
        eprintln!("SKIPPED: packs or replay missing");
        return None;
    }
    if PortalApi::load().is_none() {
        eprintln!("SKIPPED: the physics library is older than ABI 11");
        return None;
    }
    Some((packs, replay))
}

#[derive(Clone, Copy, Debug)]
struct Door {
    center: Vec3,
    right: Vec3,
    up: Vec3,
    normal: Vec3,
}

fn door(center: Vec3, normal: Vec3, up: Vec3) -> Door {
    Door { center, right: up.cross(normal), up, normal }
}

impl Door {
    fn hole(&self) -> PortalHole {
        PortalHole { center: self.center.into(), right: self.right.into(), up: self.up.into(), normal: self.normal.into(), half: HALF, open: true }
    }
    fn raw(&self) -> FvPortal {
        FvPortal { center: self.center.into(), right: self.right.into(), up: self.up.into(), normal: self.normal.into(), half: HALF, open: 1 }
    }
    fn height(&self, p: Vec3) -> f32 {
        (p - self.center).dot(self.normal)
    }
}

/// From before `a` to behind `b`.
fn turn(a: &Door, b: &Door) -> Quat {
    let out = Mat3::from_cols(-b.right, b.up, -b.normal);
    Quat::from_mat3(&(out * Mat3::from_cols(a.right, a.up, a.normal).transpose())).normalize()
}

/// Where room B lies.
const B: Vec3 = Vec3::new(600.0, 40.0, -300.0);

/// Two grounds, each with a wall across the middle: in room A it faces -Z, in room B +X. `y` raises the wall portals,
/// `lean` tilts the walls backwards.
struct Rooms {
    mesh: StaticMesh,
    wall: [Door; 2],
    floor: [Door; 2],
}

fn rooms(y: f32) -> Rooms {
    leaning_rooms(y, 0.0)
}

fn leaning_rooms(y: f32, lean: f32) -> Rooms {
    let mut mesh = StaticMesh { start_position: [0.0, 0.3, -60.0], start_axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], ..Default::default() };
    // Squares seen from the side `u` x `v` points to.
    let mut face = |at: Vec3, u: Vec3, v: Vec3, half: [f32; 2]| {
        let first = mesh.positions.len() as u32;
        for (s, t) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            mesh.positions.push((at + u * (s * half[0]) + v * (t * half[1])).into());
        }
        mesh.triangles.extend([[first, first + 1, first + 2], [first, first + 2, first + 3]]);
        mesh.surfaces.extend([0, 0]);
        mesh.chunk_ends.push(mesh.triangles.len() as u32);
    };
    for at in [Vec3::ZERO, B] {
        face(at, Vec3::Z, Vec3::X, [200.0, 200.0]);
    }
    let ups = [Vec3::Z, Vec3::NEG_X].map(|back| Vec3::Y * lean.cos() + back * lean.sin());
    let normals = [Vec3::NEG_X.cross(ups[0]), Vec3::NEG_Z.cross(ups[1])];
    face(ups[0] * 20.0, Vec3::NEG_X, ups[0], [60.0, 20.0]);
    face(B + ups[1] * 20.0, Vec3::NEG_Z, ups[1], [60.0, 20.0]);
    let [a, b] = ups.map(|up| up * (HALF[1] + y));
    Rooms {
        mesh,
        wall: [door(a, normals[0], ups[0]), door(B + b, normals[1], ups[1])],
        floor: [door(Vec3::Z * -30.0, Vec3::Y, Vec3::Z), door(B + Vec3::X * 30.0, Vec3::Y, Vec3::X)],
    }
}

/// `rooms` whose walls are made of two halves that meet in the middle of the portals.
fn halved_rooms() -> Rooms {
    let mut r = rooms(0.0);
    for wall in [2, 3] {
        let c: Vec<Vec3> = r.mesh.positions[wall * 4..][..4].iter().map(|p| Vec3::from_array(*p)).collect();
        let first = wall as u32 * 4;
        let (low, high) = ((c[0] + c[1]) * 0.5, (c[3] + c[2]) * 0.5);
        let new = r.mesh.positions.len() as u32;
        r.mesh.positions.extend([<[f32; 3]>::from(low), high.into()]);
        r.mesh.triangles[wall * 2..][..2].copy_from_slice(&[[first, new, new + 1], [first, new + 1, first + 3]]);
        r.mesh.triangles.extend([[new, first + 1, first + 2], [new, first + 2, new + 1]]);
        r.mesh.surfaces.extend([0, 0]);
        r.mesh.chunk_ends.push(r.mesh.triangles.len() as u32);
    }
    r
}

/// The grounds alone.
fn open_ground(r: &Rooms) -> Rooms {
    let mut mesh = r.mesh.clone();
    mesh.positions.truncate(8);
    mesh.triangles.truncate(4);
    mesh.surfaces.truncate(4);
    mesh.chunk_ends.truncate(2);
    Rooms { mesh, ..*r }
}

fn open(mesh: &StaticMesh, backend: Backend) -> ForeverSimulation {
    let (packs, replay) = data().unwrap();
    let mut sim = with_static_mesh(mesh, || ForeverSimulation::open_with(&packs, &replay, Mode::Live, Options { backend })).unwrap();
    // The start holds the car.
    sim.step(20).unwrap();
    sim
}

struct Run {
    sim: ForeverSimulation,
    doors: [Door; 2],
    center: Vec3,
    crossed: u32,
    inside: Option<usize>,
}

impl Run {
    /// A car whose centre of mass is over `ground`, `y` between the ground and its origin.
    fn new(r: &Rooms, doors: [Door; 2], ground: Vec3, y: f32, rot: Quat, velocity: Vec3) -> Run {
        Run::with(r, doors, ground, y, rot, velocity, Backend::OptimizedCpu)
    }

    fn with(r: &Rooms, doors: [Door; 2], ground: Vec3, y: f32, rot: Quat, velocity: Vec3, backend: Backend) -> Run {
        let mut sim = open(&r.mesh, backend);
        assert!(sim.set_portals(&doors.map(|d| d.hole())));
        let center = Vec3::from_array(sim.car_body().unwrap().center_of_mass);
        let off = rot * center;
        let position = ground + Vec3::new(-off.x, y, -off.z);
        sim.set_motion(&CarMotion { position: position.into(), rotation: rot.into(), velocity: velocity.into(), angular_velocity: [0.0; 3] }).unwrap();
        Run { sim, doors, center, crossed: 0, inside: None }
    }

    fn motion(&self) -> CarMotion {
        self.sim.motion().unwrap()
    }

    fn mass_center(&self) -> Vec3 {
        let m = self.motion();
        Vec3::from_array(m.position) + Quat::from_array(m.rotation) * self.center
    }

    /// One tick; the car changes sides as in the client.
    fn step(&mut self) {
        self.sim.step(1).unwrap();
        self.inside = self.sim.portal_inside();
        let Some(i) = self.inside else { return };
        let (a, b) = (self.doors[i], self.doors[i ^ 1]);
        if a.height(self.mass_center()) > -PAST {
            return;
        }
        let (q, m) = (turn(&a, &b), self.motion());
        let out = CarMotion {
            position: (b.center + q * (Vec3::from_array(m.position) - a.center)).into(),
            rotation: (q * Quat::from_array(m.rotation)).normalize().into(),
            velocity: (q * Vec3::from_array(m.velocity)).into(),
            angular_velocity: (q * Vec3::from_array(m.angular_velocity)).into(),
        };
        self.sim.set_motion(&out).unwrap();
        (self.crossed, self.inside) = (self.crossed + 1, Some(i ^ 1));
    }

    /// Centre of mass and speed as if the car had stayed on the side it was put on.
    fn seen(&self) -> (Vec3, Vec3) {
        let (c, v) = (self.mass_center(), Vec3::from_array(self.motion().velocity));
        if self.crossed % 2 == 0 {
            return (c, v);
        }
        // An odd number of crossings: it is at the door the first one led to.
        let now = usize::from(self.doors[1].center.distance(c) < self.doors[0].center.distance(c));
        let (at, home) = (self.doors[now], self.doors[now ^ 1]);
        let q = turn(&at, &home);
        (home.center + q * (c - at.center), q * v)
    }

    /// Lets the car settle, then watches the centre of mass for 10 s: way, reach and top speed.
    fn rest(&mut self, name: &str, settle: u32) -> (f32, f32, f32) {
        (0..settle).for_each(|_| self.step());
        let mut at = vec![self.seen().0];
        let (mut top, mut half) = (0f32, 0);
        for _ in 0..1000 {
            self.step();
            half += u32::from(self.inside.is_some());
            let (c, v) = self.seen();
            at.push(c);
            top = top.max(v.length());
        }
        let way: f32 = at.windows(2).map(|w| w[0].distance(w[1])).sum();
        let reach = at.iter().map(|p| p.distance(at[0])).fold(0.0, f32::max);
        let up = (Quat::from_array(self.motion().rotation) * Vec3::Y).y;
        eprintln!("{name}: way {way:.4} m, reach {reach:.4} m, top speed {top:.4} m/s, half in for {half} of 1000 ticks, crossed {}, {:?} -> {:?}, up {up:.3}", self.crossed, at[0], at[1000]);
        (way, reach, top)
    }
}

#[test]
fn a_car_stands_half_here_and_half_there() {
    if data().is_none() {
        return;
    }
    let r = rooms(0.0);
    let mut failed = Vec::new();
    for (name, ground, y, rot) in [
        ("on its wheels, middle", Vec3::ZERO, 0.05, Quat::IDENTITY),
        ("on its wheels, just past the middle", Vec3::Z * 0.045, 0.05, Quat::IDENTITY),
        ("on its wheels, nose in", Vec3::Z * -1.5, 0.05, Quat::IDENTITY),
        ("on its wheels, tail still in", B + Vec3::X * 1.2, 0.05, Quat::from_rotation_y(FRAC_PI_2)),
        ("backwards", Vec3::ZERO, 0.05, Quat::from_rotation_y(PI)),
        ("askew", Vec3::ZERO, 0.05, Quat::from_rotation_y(0.6)),
        ("on its roof", Vec3::ZERO, 1.4, Quat::from_rotation_z(PI)),
        ("on its side", Vec3::ZERO, 1.3, Quat::from_rotation_z(FRAC_PI_2)),
    ] {
        let mut run = Run::new(&r, r.wall, ground, y, rot, Vec3::ZERO);
        let (way, reach, top) = run.rest(name, 500);
        let mut free = Run::new(&open_ground(&r), r.wall.map(|d| Door { center: d.center + Vec3::Y * 1000.0, ..d }), ground, y, rot, Vec3::ZERO);
        let plain = free.rest(&format!("  the same on open ground, {name}"), 500);
        if run.inside.is_none() || reach > 0.02 + plain.1 || way > 0.05 + plain.0 || top > 0.02 + plain.2 {
            failed.push(name);
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

/// The two sides pull it at an angle to each other: it creeps by some centimetres, as on a slope.
#[test]
fn a_car_stands_in_leaning_walls() {
    if data().is_none() {
        return;
    }
    let mut failed = Vec::new();
    for (lean, z) in [(0.2, -0.3), (0.2, -1.5), (0.4, -0.3), (0.4, -1.5)] {
        let r = leaning_rooms(0.0, lean);
        let mut run = Run::new(&r, r.wall, Vec3::Z * z, 0.05, Quat::IDENTITY, Vec3::ZERO);
        let name = format!("wall leaning by {lean}, {z}");
        let (way, reach, top) = run.rest(&name, 500);
        if run.inside.is_none() || run.crossed > 0 || reach > 0.1 || way > 0.2 || top > 0.05 {
            failed.push(name);
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

/// It comes out with its nose up by twice the angle.
#[test]
fn a_car_drives_through_leaning_walls() {
    if data().is_none() {
        return;
    }
    let mut failed = Vec::new();
    for lean in [0.1, 0.2, 0.4, 0.8] {
        for (speed, back) in [(5.0, false), (7.9, false), (7.9, true), (12.0, false), (30.0, false), (30.0, true)] {
            let r = leaning_rooms(0.0, lean);
            let rot = if back { Quat::from_rotation_y(PI) } else { Quat::IDENTITY };
            let mut run = Run::new(&r, r.wall, Vec3::Z * -4.0, 0.05, rot, Vec3::Z * speed);
            let (mut last, mut kick, mut low) = (run.motion(), 0.0f32, f32::MAX);
            for _ in 0..200 {
                let sides = run.crossed;
                run.step();
                let now = run.motion();
                if run.crossed == sides {
                    kick = kick.max(Vec3::from_array(now.velocity).distance(last.velocity.into()));
                }
                low = low.min(run.mass_center().y);
                last = now;
            }
            eprintln!("lean {lean}, {speed} m/s, backwards {back}: crossed {}, in a portal {:?}, at {:?}, lowest {low:.2} m, at most {kick:.2} m/s in one tick", run.crossed, run.inside, run.mass_center());
            if low < 0.0 || !run.mass_center().is_finite() || speed > 10.0 && run.crossed == 0 {
                failed.push((lean, speed, back));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

/// With the pedals: through the wall, stop, and back in reverse; straight and at an angle.
#[test]
fn a_car_drives_there_and_back() {
    if data().is_none() {
        return;
    }
    let r = rooms(0.0);
    let mut failed = Vec::new();
    for yaw in [0.0, 0.2, 0.4] {
        let rot = Quat::from_rotation_y(yaw);
        let mut run = Run::new(&r, r.wall, rot * Vec3::Z * -6.0, 0.05, rot, Vec3::ZERO);
        let mut half = [0; 2];
        for (way, action) in [InputAction::Accelerate, InputAction::Brake].into_iter().enumerate() {
            run.sim.push_input(Input::Switch { action, pressed: true }).unwrap();
            for _ in 0..1500 {
                run.step();
                half[way] += u32::from(run.inside.is_some());
                if run.crossed as usize == way + 1 && run.inside.is_none() {
                    break;
                }
            }
            run.sim.push_input(Input::Switch { action, pressed: false }).unwrap();
        }
        let (c, up) = (run.mass_center(), Quat::from_array(run.motion().rotation) * Vec3::Y);
        eprintln!("there and back, yaw {yaw}: crossed {}, half in for {half:?} ticks, at {c:?}, up {:.3}", run.crossed, up.y);
        if run.crossed != 2 || c.z > 0.0 || c.length() > 12.0 || c.y < 0.0 || up.y < 0.95 {
            failed.push(yaw);
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

/// Drives through a wall portal and, without one, on over open ground: the largest distance and difference in speed.
fn against_open_ground(r: &Rooms, speed: f32, ticks: u32, yaw: f32, back: bool) -> (f32, f32, u32) {
    let rot = Quat::from_rotation_y(yaw);
    let ground = rot * Vec3::Z * -(6.0 + 0.1 * speed);
    let looks = if back { rot * Quat::from_rotation_y(PI) } else { rot };
    let mut run = Run::new(r, r.wall, ground, 0.05, looks, rot * Vec3::Z * speed);
    let from = run.motion();
    let mut plain = open(&open_ground(r).mesh, Backend::OptimizedCpu);
    plain.set_motion(&from).unwrap();
    let (mut apart, mut dv) = (0f32, 0f32);
    for t in 0..ticks {
        plain.step(1).unwrap();
        run.step();
        let m = plain.motion().unwrap();
        let c = Vec3::from_array(m.position) + Quat::from_array(m.rotation) * run.center;
        let (p, v) = run.seen();
        let (d, e) = (p.distance(c), v.distance(m.velocity.into()));
        if e > 0.05 && dv <= 0.05 {
            eprintln!("  {speed} m/s: first apart in tick {t}: {d:.4} m, {e:.4} m/s at z {:.3}, inside {:?}", p.z, run.inside);
        }
        (apart, dv) = (apart.max(d), dv.max(e));
    }
    (apart, dv, run.crossed)
}

#[test]
fn driving_through_a_wall_is_like_driving_on() {
    if data().is_none() {
        return;
    }
    let mut failed = Vec::new();
    for (speed, ticks, yaw) in [(1.0, 1200, 0.0), (2.0, 700, 0.0), (5.0, 300, 0.0), (5.0, 300, 0.15), (7.9, 200, 0.0), (8.1, 200, 0.0), (6.0, 300, 0.5), (8.1, 200, 0.35), (20.0, 120, 0.5), (20.0, 120, 0.0), (60.0, 60, 0.0), (150.0, 40, 0.0), (270.0, 30, 0.0)] {
        for back in [false, true] {
            let (apart, dv, crossed) = against_open_ground(&rooms(0.0), speed, ticks, yaw, back);
            eprintln!("{speed} m/s, yaw {yaw}, backwards {back}: at most {apart:.4} m and {dv:.4} m/s apart, crossed {crossed}");
            if apart > 0.1 || dv > 0.1 || speed > 4.0 && crossed != 1 {
                failed.push((speed, yaw, back));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

/// The walls of the game's blocks have edges inside; a portal over one is as open as anywhere else.
#[test]
fn an_edge_inside_the_opening_stops_nothing() {
    if data().is_none() {
        return;
    }
    let mut failed = Vec::new();
    for speed in [5.0, 20.0, 35.0, 45.0, 52.0, 60.0, 68.0, 90.0] {
        for back in [false, true] {
            let (apart, dv, crossed) = against_open_ground(&halved_rooms(), speed, 60 + (1200.0 / speed) as u32, 0.0, back);
            eprintln!("edge, {speed} m/s, backwards {back}: at most {apart:.4} m and {dv:.4} m/s apart, crossed {crossed}");
            if apart > 0.1 || dv > 0.1 || crossed != 1 {
                failed.push((speed, back));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

#[test]
fn the_edge_carries_the_car() {
    if data().is_none() {
        return;
    }
    let r = rooms(4.0);
    let mut run = Run::new(&r, r.wall, Vec3::ZERO, 4.3, Quat::IDENTITY, Vec3::ZERO);
    let mut lowest = f32::INFINITY;
    let mut held = 0;
    for t in 0..200 {
        run.step();
        held += u32::from(run.inside.is_some());
        // It lies on the edge, then tips over backwards. In this time it would fall 4.9 m.
        if t < 100 {
            lowest = lowest.min(run.seen().0.y);
        }
    }
    eprintln!("on an edge 4 m up: in it for {held} of 200 ticks, centre of mass not below {lowest:.3} m in the first 100, ends at {:?}", run.seen().0);
    assert!(held > 100 && lowest > 4.0);
}

#[test]
fn a_car_falls_through_the_floor_and_out_of_a_wall() {
    if data().is_none() {
        return;
    }
    let r = rooms(0.0);
    let mut failed = Vec::new();
    for (name, back, y, rot, speed) in [
        ("standing", 0.0, 0.05, Quat::IDENTITY, 0.0),
        ("rolling", 5.5, 0.05, Quat::IDENTITY, 4.0),
        ("rolling at 7.9", 7.0, 0.05, Quat::IDENTITY, 7.9),
        ("on its roof", 0.0, 1.4, Quat::from_rotation_z(PI), 0.0),
    ] {
        let mut run = Run::new(&r, [r.floor[0], r.wall[1]], Vec3::Z * (-30.0 - back), y, rot, Vec3::Z * speed);
        let (mut kick, mut last) = (0f32, run.seen().1);
        for t in 0..400 {
            run.step();
            let v = run.seen().1;
            if v.distance(last) > 1.5 {
                eprintln!("  {name}: tick {t} {last:?} -> {v:?} at {:?}, inside {:?}", run.seen().0, run.inside);
            }
            (kick, last) = (kick.max(v.distance(last)), v);
        }
        if run.crossed == 0 {
            eprintln!("  {name}: lies on the edge at {:?}, inside {:?}, gas now", run.seen(), run.inside);
            run.sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed: true }).unwrap();
            for _ in 0..300 {
                if run.crossed == 0 {
                    run.step();
                }
            }
            run.sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed: false }).unwrap();
            (0..200).for_each(|_| run.step());
        }
        let end = run.mass_center() - B;
        eprintln!("{name}: crossed {}, largest change of speed in a tick {kick:.3} m/s, ends at B + {end:?}", run.crossed);
        if run.crossed % 2 == 0 || end.length() > 100.0 || end.y < 0.0 || end.x < 0.0 {
            failed.push(name);
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

#[test]
fn from_floor_to_floor() {
    if data().is_none() {
        return;
    }
    let r = rooms(0.0);
    let mut failed = Vec::new();
    for (name, y, rot) in [
        ("floor to floor, let go in the middle", -0.4, Quat::IDENTITY),
        ("floor to floor, from its wheels", 0.05, Quat::IDENTITY),
        ("floor to floor, from 3 m", 3.0, Quat::IDENTITY),
        ("floor to floor, askew", 0.5, Quat::from_rotation_y(0.5) * Quat::from_rotation_x(0.4)),
        ("floor to floor, on its roof", 1.4, Quat::from_rotation_z(PI)),
    ] {
        let mut run = Run::new(&r, r.floor, Vec3::Z * -30.0, y, rot, Vec3::ZERO);
        let (way, reach, top) = run.rest(name, 1000);
        if run.inside.is_none() || reach > 0.05 || way > 0.2 || top > 0.05 {
            failed.push(name);
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

fn us(sim: &ForeverSimulation) -> f64 {
    sim.tick_stats().per_tick().as_secs_f64() * 1e6
}

#[test]
fn far_portals_change_no_bit() {
    let Some((packs, replay)) = data() else { return };
    for backend in [Backend::OptimizedCpu, Backend::Reference] {
        let open = || ForeverSimulation::open_with(&packs, &replay, Mode::Replay, Options { backend }).unwrap();
        let (mut plain, mut far) = (open(), open());
        let doors = [door(Vec3::new(-3000.0, 50.0, 0.0), Vec3::X, Vec3::Y), door(Vec3::Y * -2000.0, Vec3::Y, Vec3::Z)];
        assert!(far.set_portals(&doors.map(|d| d.hole())));
        let mut ticks = 0;
        while plain.remaining_ticks() > 0 && (backend == Backend::OptimizedCpu || ticks < 1000) {
            let (a, b) = (plain.step(1).unwrap(), far.step(1).unwrap());
            assert_eq!(plain.raw_state(), far.raw_state(), "tick {ticks}");
            assert_eq!(a.finish_time_ms, b.finish_time_ms);
            ticks += 1;
        }
        eprintln!("{backend:?}: {ticks} ticks alike; {:.2} us per tick without portals, {:.2} with", us(&plain), us(&far));
    }
}

/// To compare two libraries: one line per replay in `testdata` and in the campaigns of the installed game, the same for
/// the same states in every tick.
#[test]
#[ignore = "prints numbers to compare"]
fn states_of_every_replay() {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let packs = tmf_paths::find_packs(None).unwrap();
    let game = tmf_paths::game_dir_of(&packs);
    let mut dirs = vec![PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata"), game.join("GameData/Tracks/Campaigns")];
    let mut all = Vec::new();
    while let Some(d) = dirs.pop() {
        for p in std::fs::read_dir(d).into_iter().flatten().map(|f| f.unwrap().path()) {
            if p.is_dir() {
                dirs.push(p);
            } else if p.to_string_lossy().to_lowercase().ends_with(".replay.gbx") {
                all.push(p);
            }
        }
    }
    all.sort();
    let (mut spent, mut steps) = (std::time::Duration::ZERO, 0u32);
    for p in all {
        let name = p.strip_prefix(&game).unwrap_or(p.file_name().unwrap().as_ref()).display().to_string();
        let mut sim = match ForeverSimulation::open_with(&packs, &p, Mode::Replay, Options { backend: Backend::OptimizedCpu }) {
            Ok(sim) => sim,
            Err(e) => {
                println!("STATES {name}: {e}");
                continue;
            }
        };
        let (mut hash, mut ticks, mut time) = (DefaultHasher::new(), 0, None);
        while sim.remaining_ticks() > 0 {
            let t = Instant::now();
            time = sim.step(1).unwrap().finish_time_ms;
            spent += t.elapsed();
            format!("{:?}", sim.raw_state()).hash(&mut hash);
            ticks += 1;
        }
        println!("STATES {name}: {ticks} ticks, {time:?} ms, {:016x}", hash.finish());
        steps += ticks;
    }
    println!("COST {:.2} us per tick over {steps} ticks", spent.as_secs_f64() * 1e6 / f64::from(steps));
}

/// To compare two libraries: a normal race, the fastest and the middle one of many runs.
#[test]
#[ignore = "prints numbers to compare"]
fn cost_of_a_race() {
    let packs = tmf_paths::find_packs(None).unwrap();
    let replay = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/C15-Speed_4869.Replay.Gbx");
    let mut all: Vec<f64> = (0..25)
        .map(|_| {
            let mut sim = ForeverSimulation::open_with(&packs, &replay, Mode::Replay, Options { backend: Backend::OptimizedCpu }).unwrap();
            let (t, ticks) = (Instant::now(), sim.remaining_ticks());
            while sim.remaining_ticks() > 0 {
                sim.step(1).unwrap();
            }
            t.elapsed().as_secs_f64() * 1e6 / ticks as f64
        })
        .collect();
    all.sort_by(f64::total_cmp);
    println!("RACE library {}: fastest {:.2}, middle {:.2} us per tick", if PortalApi::load().is_some() { "with portals" } else { "without" }, all[0], all[12]);
}

fn hooked() -> bool {
    // SAFETY: only reads a variable of this thread.
    unsafe { (PortalApi::load().unwrap().hook_active)() != 0 }
}

#[test]
fn two_cars_on_one_thread_do_not_share_portals() {
    let Some((packs, replay)) = data() else { return };
    let r = rooms(0.0);
    let run = |with: bool| {
        let mut run = Run::new(&r, r.wall, Vec3::Z * -4.0, 0.05, Quat::IDENTITY, Vec3::Z * 5.0);
        assert!(with || run.sim.set_portals(&[]));
        run
    };
    let alone = |with: bool| {
        let mut run = run(with);
        (0..300)
            .map(|_| {
                run.step();
                *run.sim.raw_state()
            })
            .collect::<Vec<_>>()
    };
    let (through, stopped) = (alone(true), alone(false));
    let (mut a, mut b) = (run(true), run(false));
    for t in 0..300 {
        a.step();
        assert!(!hooked());
        b.step();
        assert!(!hooked());
        assert_eq!(*a.sim.raw_state(), through[t], "tick {t}, with portals");
        assert_eq!(*b.sim.raw_state(), stopped[t], "tick {t}, without");
    }
    assert!(a.crossed == 1 && b.crossed == 0 && b.mass_center().z < 0.0);

    // Beyond the end of the time line the library refuses: the hook must be off after that as well.
    let bytes = std::fs::read(&replay).unwrap();
    let params = OpenParams { packs_dir: &packs, scenario_bytes: &bytes, scenario_name: "r", backend: Backend::OptimizedCpu, canonical_horizon_ms: Some(1000) };
    let (mut raw, _) = Sandbox::open(&params).unwrap();
    assert!(raw.set_portals(&r.wall.map(|d| d.raw())).unwrap());
    assert!((0..2).any(|_| raw.advance(1000).is_err()));
    assert!(!hooked());
    assert!(raw.set_portals(&[r.wall[0].raw()]).is_err(), "half a pair");
    assert!(raw.set_portals(&[FvPortal::default(); 2]).is_err(), "no axes");
}

#[test]
fn both_ways_of_computing_know_portals() {
    if data().is_none() {
        return;
    }
    let r = rooms(0.0);
    let ends = [Backend::OptimizedCpu, Backend::Reference].map(|b| {
        let mut run = Run::with(&r, r.wall, Vec3::Z * -4.0, 0.05, Quat::IDENTITY, Vec3::Z * 5.0, b);
        (0..300).for_each(|_| run.step());
        eprintln!("{b:?}: crossed {}, {:?}", run.crossed, run.seen());
        assert_eq!(run.crossed, 1);
        run.seen()
    });
    assert!(ends[0].0.distance(ends[1].0) < 1e-3 && ends[0].1.distance(ends[1].1) < 1e-3);
}

#[test]
#[ignore = "a measurement"]
fn cost_per_tick() {
    if data().is_none() {
        return;
    }
    let r = rooms(0.0);
    let mut run = Run::new(&r, r.wall, Vec3::Z * -30.0, 0.05, Quat::IDENTITY, Vec3::ZERO);
    let mut time = |name: &str, portals: bool, z: f32| {
        run.sim.set_portals(&if portals { r.wall.map(|d| d.hole()).to_vec() } else { Vec::new() });
        let m = CarMotion { position: [0.0, 0.05, z], rotation: Quat::IDENTITY.into(), ..Default::default() };
        run.sim.set_motion(&m).unwrap();
        run.sim.step(200).unwrap();
        let mut best = f64::INFINITY;
        for _ in 0..40 {
            let t = Instant::now();
            run.sim.step(50).unwrap();
            best = best.min(t.elapsed().as_secs_f64() * 2e4);
        }
        eprintln!("{name}: {best:.2} us per tick, inside {:?}", run.sim.portal_inside());
    };
    time("no portals", false, -30.0);
    time("portals 30 m away", true, -30.0);
    time("4 m before a portal", true, -4.0);
    time("half in", true, -0.3);
}
