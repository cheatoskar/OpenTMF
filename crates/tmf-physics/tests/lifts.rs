//! Lifts (ABI 14) under a real car, on a made-up ground in place of the replay's blocks. Data as in `forever.rs`; without
//! it, or with an older library, the tests are skipped with a notice.

use std::path::PathBuf;

use glam::Vec3;
use tmf_physics::ForeverSimulation;
use tmf_physics::static_mesh::{StaticMesh, with_static_mesh};
use tmf_physics_sys::LiftApi;
use tmf_scene::{CarMotion, Input, InputAction, LiftBox, Mode, SimSnapshot, Simulation};

fn data() -> Option<(PathBuf, PathBuf)> {
    let packs = tmf_paths::find_packs(None).unwrap_or_default();
    let replay = std::env::var("TMF_REPLAY").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/C15-Speed_4869.Replay.Gbx"));
    if !tmf_paths::is_packs_dir(&packs) || !replay.is_file() {
        eprintln!("SKIPPED: packs or replay missing");
        return None;
    }
    if LiftApi::load().is_none() {
        eprintln!("SKIPPED: the physics library is older than ABI 14");
        return None;
    }
    Some((packs, replay))
}

/// A level ground of asphalt; the car starts over the origin and looks along +Z.
fn open() -> Option<ForeverSimulation> {
    let (packs, replay) = data()?;
    let mut mesh = StaticMesh { start_position: [0.0, 0.3, 0.0], start_axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], ..Default::default() };
    mesh.positions = vec![[-300.0, 0.0, -300.0], [300.0, 0.0, -300.0], [300.0, 0.0, 300.0], [-300.0, 0.0, 300.0]];
    (mesh.triangles, mesh.surfaces, mesh.chunk_ends) = (vec![[0, 2, 1], [0, 3, 2]], vec![16, 16], vec![2]);
    let mut sim = with_static_mesh(&mesh, || ForeverSimulation::open(&packs, &replay, Mode::Live)).unwrap();
    // The start holds the car.
    sim.step(20).unwrap();
    Some(sim)
}

const TICK: f32 = 0.01;
const LIP: f32 = 0.04;

/// A lift of 14 m by 14 m that starts at `at` and goes `way` with 5 m/s² up to `speed`.
struct Lift {
    at: Vec3,
    way: Vec3,
    speed: f32,
    gone: f32,
    now: f32,
}

impl Lift {
    fn new(at: Vec3, way: Vec3, speed: f32) -> Lift {
        Lift { at, way, speed, gone: 0.0, now: 0.0 }
    }

    fn top(&self) -> Vec3 {
        self.at + self.way.normalize_or_zero() * self.gone + Vec3::Y * LIP
    }

    fn step(&mut self, on: bool) -> LiftBox {
        let left = self.way.length() - self.gone;
        let faster = if on && left > 0.5 * self.now * self.now / 5.0 + self.now * TICK { 5.0 * TICK } else { -5.0 * TICK };
        self.now = (self.now + faster).clamp(0.0, self.speed).min((left / TICK).max(0.0));
        self.gone += self.now * TICK;
        LiftBox { center: (self.top() - Vec3::Y * 0.25).into(), forward: [0.0, 0.0, 1.0], half: [7.0, 0.25, 7.0], velocity: (self.way.normalize_or_zero() * self.now).into() }
    }
}

fn tick(sim: &mut ForeverSimulation, lift: &mut Lift, on: bool) -> SimSnapshot {
    let b = lift.step(on);
    assert!(sim.set_lifts(&[b]));
    sim.step(1).unwrap()
}

fn at(s: &SimSnapshot) -> Vec3 {
    s.car.position.into()
}

/// What the car does on a lift along `way`: most it left its place on it, across, up and along, and ticks without all
/// wheels down.
fn ride(way: Vec3, speed: f32) -> Option<(Vec3, u32)> {
    let mut sim = open()?;
    let mut lift = Lift::new(Vec3::ZERO, way, speed);
    (0..150).for_each(|_| drop(tick(&mut sim, &mut lift, false)));
    assert_eq!(sim.lift_under(), Some(0));
    let start = at(&sim.snapshot().unwrap()) - lift.top();
    let turned = |sim: &ForeverSimulation| sim.wheel_turns().unwrap()[0];
    let before = turned(&sim);
    let (mut most, mut loose, mut ticks) = (Vec3::ZERO, 0, 0);
    while lift.gone < way.length() - 1e-3 || ticks < 50 {
        let s = tick(&mut sim, &mut lift, true);
        most = most.max((at(&s) - lift.top() - start).abs());
        loose += u32::from(s.car.wheel_contact != [true; 4]);
        ticks += 1;
        assert!(ticks < 5000, "gone {} of {}", lift.gone, way.length());
    }
    for _ in 0..200 {
        let s = tick(&mut sim, &mut lift, true);
        most = most.max((at(&s) - lift.top() - start).abs());
    }
    let wheels = (turned(&sim) - before).abs();
    println!("{way} at {speed} m/s: off its place by {most}, {loose} ticks not on all wheels, wheels turned by {wheels:.3}");
    assert!(wheels < 0.05, "{way}: the wheels of a car that stands turn {wheels} times");
    let end = at(&sim.snapshot().unwrap());
    assert!(end.distance(way + start + Vec3::Y * LIP) < 0.5, "it has gone along: {end}");
    Some((most, loose))
}

#[test]
fn a_car_stands_still_on_a_lift_that_moves() {
    for (way, speed) in [(Vec3::Y * 8.0, 5.0), (Vec3::Y * 40.0, 15.0), (Vec3::X * 30.0, 8.0), (Vec3::Z * -30.0, 8.0), (Vec3::new(8.0, 6.0, 8.0), 5.0)] {
        let Some((most, loose)) = ride(way, speed) else { return };
        // The springs give way by a few centimetres while it gets faster.
        assert!(most.y < 0.08, "{way}: up and down by {}", most.y);
        assert!(most.x < 0.05 && most.z < 0.05, "{way}: slid by {most}");
        assert_eq!(loose, 0, "{way}");
    }
}

/// The counter-check: a platform that moves but does not say so leaves the car behind.
#[test]
fn without_its_velocity_a_lift_carries_nobody() {
    let Some(mut sim) = open() else { return };
    let mut lift = Lift::new(Vec3::ZERO, Vec3::X * 5.0, 2.0);
    (0..100).for_each(|_| drop(tick(&mut sim, &mut lift, false)));
    let start = at(&sim.snapshot().unwrap());
    for _ in 0..400 {
        let b = lift.step(true);
        assert!(sim.set_lifts(&[LiftBox { velocity: [0.0; 3], ..b }]));
        sim.step(1).unwrap();
    }
    let gone = at(&sim.snapshot().unwrap()).x - start.x;
    assert!(lift.gone > 4.9 && gone.abs() < 0.5, "the lift is at {}, the car has gone {gone}", lift.gone);
}

#[test]
fn down_again_and_off_the_edge() {
    let Some(mut sim) = open() else { return };
    let mut lift = Lift::new(Vec3::ZERO, Vec3::Y * 8.0, 5.0);
    (0..600).for_each(|_| drop(tick(&mut sim, &mut lift, true)));
    let up = at(&sim.snapshot().unwrap()).y;
    let mut down = Lift::new(Vec3::Y * 8.0, Vec3::Y * -8.0, 5.0);
    let mut loose = 0;
    for _ in 0..600 {
        loose += u32::from(tick(&mut sim, &mut down, true).car.wheel_contact != [true; 4]);
    }
    let s = sim.snapshot().unwrap();
    assert!((up - at(&s).y - 8.0).abs() < 0.03, "{up} {}", at(&s).y);
    assert_eq!(loose, 0, "the ground never drops away from the wheels");
    // Up once more, then gas: it drives off the lift and lands on the ground.
    let mut lift = Lift::new(Vec3::ZERO, Vec3::Y * 8.0, 5.0);
    (0..400).for_each(|_| drop(tick(&mut sim, &mut lift, true)));
    sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed: true }).unwrap();
    (0..450).for_each(|_| drop(tick(&mut sim, &mut lift, true)));
    let s = sim.snapshot().unwrap();
    assert!(at(&s).z > 7.0 && at(&s).y < 1.0 && sim.lift_under().is_none(), "{}", at(&s));
}

/// At rest, level with the road and in the way of a fast car.
#[test]
fn the_rim_is_no_obstacle() {
    let run = |with: bool| {
        let mut sim = open()?;
        let mut lift = Lift::new(Vec3::Z * 60.0, Vec3::Y, 5.0);
        let m = sim.motion().unwrap();
        sim.set_motion(&CarMotion { velocity: [0.0, 0.0, 70.0], ..m }).unwrap();
        let (mut high, mut under) = (f32::MIN, false);
        for t in 0..200 {
            let s = if with { tick(&mut sim, &mut lift, false) } else { sim.step(1).unwrap() };
            if t > 40 {
                high = high.max(at(&s).y);
            }
            under |= sim.lift_under().is_some();
        }
        assert_eq!(under, with);
        let m = sim.motion().unwrap();
        Some((high, m.velocity[2], m.position[2]))
    };
    let (Some(plain), Some(over)) = (run(false), run(true)) else { return };
    println!("plain {plain:?}, over the lift {over:?}");
    assert!((over.0 - plain.0).abs() < 0.12 && (over.1 - plain.1).abs() < 2.0, "{plain:?} {over:?}");
}

/// Against the side of a raised one it stops, and does not get in.
#[test]
fn the_side_stops_a_car() {
    let Some(mut sim) = open() else { return };
    let mut lift = Lift::new(Vec3::new(0.0, 0.6, 40.0), Vec3::Y, 5.0);
    let m = sim.motion().unwrap();
    sim.set_motion(&CarMotion { velocity: [0.0, 0.0, 40.0], ..m }).unwrap();
    let far = (0..300).map(|_| at(&tick(&mut sim, &mut lift, false)).z).fold(f32::MIN, f32::max);
    assert!((25.0..33.0).contains(&far), "nose at the edge at 33: {far}");
}

#[test]
fn a_lift_elsewhere_changes_no_bit() {
    let run = |with: bool| {
        let mut sim = open()?;
        sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed: true }).unwrap();
        let mut lift = Lift::new(Vec3::new(-200.0, 0.0, 0.0), Vec3::Y * 9.0, 5.0);
        let mut all = Vec::new();
        for t in 0..600 {
            if t == 200 {
                sim.push_input(Input::Steer(0.4)).unwrap();
            }
            if with {
                tick(&mut sim, &mut lift, true);
            } else {
                sim.step(1).unwrap();
            }
            all.push(format!("{:?}", sim.motion().unwrap()));
        }
        Some(all)
    };
    let (Some(a), Some(b)) = (run(false), run(true)) else { return };
    assert_eq!(a, b);
}
