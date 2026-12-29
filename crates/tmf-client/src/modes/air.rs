//! Jumps and flights of a real car on the pitch that comes with the client, by the keys a player has. Without the
//! installed game they are skipped with a notice. Pictures of the flight:
//! `TMF_SHOTS=<folder> cargo test -p tmf-client --features fv -- --ignored --nocapture pictures_of_a_flight`

use glam::{Quat, Vec3};
use tmf_modes::football::{Football, Pitch};
use tmf_modes::objects::Course;
use tmf_modes::options::FootballOptions;
use tmf_scene::{CarMotion, Input, InputAction, Mode, SimSnapshot, Simulation};

use super::car::motion_of;
use super::shots::Stage;
use super::*;
use crate::interp::{InterpolatedCar, interpolate};
use crate::sim_thread::Frame;

pub(super) struct Pilot {
    pub(super) sim: ModeSim,
    pub(super) hub: Arc<Hub>,
    pub(super) pitch: Pitch,
    held: [bool; 2],
}

/// The keys of one tick.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Keys {
    pub gas: bool,
    pub brake: bool,
    pub steer: f32,
    pub boost: bool,
    pub jump: bool,
}

impl Pilot {
    /// Alone on the pitch, with a ball that drops from `ball`.
    fn new(ball: [f32; 3]) -> Option<Pilot> {
        Pilot::on(&kickabout::file(), ball)
    }

    pub(super) fn on(file: &Path, ball: [f32; 3]) -> Option<Pilot> {
        let packs = tmf_paths::find_packs(None).unwrap_or_default();
        if !tmf_paths::is_packs_dir(&packs) {
            eprintln!("SKIPPED: packs missing");
            return None;
        }
        tmf_track3d::pieces::physics::install();
        let bytes = std::fs::read(file).unwrap();
        let course = Course::parse(tmf_editor::mode_chunk::read(&bytes).unwrap().as_deref().unwrap()).unwrap();
        let pitch = Pitch::of(&course.objects).unwrap();
        let rules = Football::new(1, pitch, &FootballOptions::default()).with_ball(ball, [0.0; 3]);
        let hub = Hub::new(Game::new(1, 1).with(Box::new(rules)));
        let inner = Box::new(tmf_physics::ForeverSimulation::open(&packs, file, Mode::Live).unwrap());
        let sim = ModeSim::new(inner, hub.clone(), Arc::new(Blocks::new(Vec::new(), 1)), 0, 0).with(vec![football::wings(Some(pitch))]);
        Some(Pilot { sim, hub, pitch, held: [false; 2] })
    }

    /// As if it had just been on a large pad.
    pub(super) fn fill(&mut self) {
        self.sim.give(&tmf_modes::Effect::Fuel { ticks: tmf_modes::football::feel::TANK, anew: true });
    }

    pub(super) fn tick(&mut self, k: Keys) -> SimSnapshot {
        for (i, (action, pressed)) in [(InputAction::Accelerate, k.gas), (InputAction::Brake, k.brake)].into_iter().enumerate() {
            if std::mem::replace(&mut self.held[i], pressed) != pressed {
                self.sim.push_input(Input::Switch { action, pressed }).unwrap();
            }
        }
        self.sim.push_input(Input::Steer(k.steer)).unwrap();
        let b = self.hub.buttons(0).unwrap();
        if k.jump && !b.stick().jump {
            b.jump();
        }
        b.hold(k.boost, k.jump, 0.0);
        self.sim.step(1).unwrap()
    }

    pub(super) fn view(&self) -> View {
        self.hub.lock().view()
    }

    pub(super) fn motion(&self) -> CarMotion {
        motion_of(&self.sim, &self.sim.car)
    }

    /// Of the car's middle above the ground, and how upright it is.
    pub(super) fn pose(&self) -> (f32, f32) {
        let m = self.motion();
        (self.pitch.spot.local(m.position)[1], (Quat::from_array(m.rotation) * Vec3::Y).y)
    }

    pub(super) fn wheels(&self) -> usize {
        self.sim.car.wheel_contact.iter().filter(|c| **c).count()
    }
}

#[test]
fn a_real_car_jumps_and_jumps_again() {
    let mut highest = Vec::new();
    for second in [None, Some(30)] {
        let Some(mut p) = Pilot::new([30.0, 2.2, 60.0]) else { return };
        (0..150).for_each(|_| drop(p.tick(Keys::default())));
        let (rest, up) = p.pose();
        assert!(p.wheels() == 4 && up > 0.99, "it stands: {rest} {up}");
        let (mut top, mut down) = (0.0f32, None);
        for t in 0..400u32 {
            p.tick(Keys { jump: t < 8 || second.is_some_and(|s| (s..s + 8).contains(&t)), ..Default::default() });
            top = top.max(p.pose().0 - rest);
            if t > 20 && p.wheels() == 4 && down.is_none() {
                down = Some(t);
            }
        }
        println!("second jump {second:?}: {top:.2} m high, on the ground again after {down:?} ticks");
        assert!(p.pose().1 > 0.99 && down.is_some());
        highest.push(top);
    }
    assert!((1.2..3.0).contains(&highest[0]) && highest[1] > highest[0] + 1.5, "{highest:?}");
}

/// However it lies, it stands again: by itself after a moment, or at once with the jump key.
#[test]
fn a_real_car_on_its_roof_gets_up() {
    for (roll, pitch) in [(180.0f32, 0.0f32), (178.0, 4.0), (95.0, 0.0), (-120.0, 0.0), (180.0, 30.0), (0.0, 178.0)] {
        for press in [false, true] {
            let Some(mut p) = Pilot::new([30.0, 2.2, 60.0]) else { return };
            (0..60).for_each(|_| drop(p.tick(Keys::default())));
            let m = p.motion();
            let q = Quat::from_rotation_z(roll.to_radians()) * Quat::from_rotation_x(pitch.to_radians());
            let over = Vec3::from_array(m.position) + Vec3::Y * 1.2;
            p.sim.set_motion(&CarMotion { position: over.to_array(), rotation: q.to_array(), ..Default::default() }).unwrap();
            let up = (0..900u32).find(|t| {
                p.tick(Keys { jump: press && (80..90).contains(t), ..Default::default() });
                *t > 30 && p.wheels() == 4 && p.pose().1 > 0.95
            });
            println!("roll {roll}, pitch {pitch}, key {press}: up after {up:?} ticks");
            assert!(up.is_some_and(|t| t < 500), "{roll} {pitch} {press}: {:?}", p.pose());
        }
    }
}

/// Nobody touches the new keys: the car drives as without them, to the last bit.
#[test]
fn a_car_that_asks_for_nothing_drives_as_ever() {
    let Some(mut a) = Pilot::new([30.0, 2.2, 60.0]) else { return };
    let mut b = Pilot::new([30.0, 2.2, 60.0]).unwrap();
    b.sim = b.sim.with(Vec::new());
    for t in 0..500u32 {
        let k = Keys { gas: t > 20, brake: (300..360).contains(&t), steer: if t % 200 > 120 { 0.7 } else { 0.0 }, ..Default::default() };
        a.tick(k);
        b.tick(k);
        assert_eq!(a.motion(), b.motion(), "tick {t}");
    }
}

/// Takes off below the ball and steers its nose so that the thrust carries it there.
fn fly_to(m: &CarMotion, wheels: usize, ball: (Vec3, Vec3), t: u32) -> Keys {
    const GRAVITY: Vec3 = Vec3::new(0.0, -25.0, 0.0);
    let (at, v, q) = (Vec3::from_array(m.position), Vec3::from_array(m.velocity), Quat::from_array(m.rotation).normalize());
    let there = |s: f32| ball.0 + ball.1 * s - Vec3::Y * 0.5 * tmf_modes::football::feel::BALL_GRAVITY * s * s;
    let need = |s: f32| (there(s) - Vec3::Y * 1.2 - at - v * s) * 2.0 / (s * s) - GRAVITY;
    let far = (ball.0 - at).with_y(0.0).length();
    if wheels >= 2 && t < 1000 {
        let side = q.inverse() * (ball.0 - at);
        let steer = (-side.x.atan2(side.z) * 2.0).clamp(-1.0, 1.0);
        return Keys { gas: true, steer, jump: t > 60 && far < 1.15 * v.length() && ball.1.y > -6.0, ..Default::default() };
    }
    let s = (4..32).map(|i| i as f32 * 0.05).find(|s| need(*s).length() < 42.0).unwrap_or(1.6);
    let a = need(s);
    let dir = q.inverse() * a.normalize_or(Vec3::Y);
    let turning = q.inverse() * Vec3::from_array(m.angular_velocity);
    let lift = dir.y.atan2(dir.z) + 0.12 * turning.x;
    let side = -dir.x.atan2(dir.z.max(0.2)) + 0.12 * turning.y;
    Keys { brake: lift > 0.08, gas: lift < -0.08, steer: if side.abs() > 0.06 { side.signum() } else { 0.0 }, boost: dir.z > 0.85 && a.length() > 14.0, jump: false }
}

struct Hit {
    tick: u32,
    /// Of the ball above the ground.
    high: f32,
    tank: u8,
    frames: Vec<(Frame, View)>,
}

/// Drives, jumps, flies and hits the ball as it hangs in the air after its first bounce.
fn flight() -> Option<Hit> {
    let mut p = Pilot::new([0.0, 24.0, -4.0])?;
    let log = std::env::var_os("TMF_AIR_LOG").is_some();
    let (mut frames, mut keys, mut old) = (Vec::new(), Keys::default(), None::<Vec3>);
    for t in 0..600u32 {
        let snap = p.tick(keys);
        let view = p.hub.lock().view();
        let b = view.ball.unwrap();
        let (at, v) = (Vec3::from_array(b.at), Vec3::from_array(b.velocity));
        let m = p.motion();
        let tank = p.hub.buttons(0).unwrap().tank().unwrap_or(0);
        if log && t % 10 == 0 {
            let (high, up) = p.pose();
            println!("{t}: car {high:.1} m, up {up:.2}, {:.1} m/s, ball {:.1} m, {:.1} m away, tank {tank}, {keys:?}", Vec3::from_array(m.velocity).length(), at.y - p.pitch.spot.ground[1], at.distance(Vec3::from_array(m.position)));
        }
        frames.push((Frame::capture(&p.sim, snap), view));
        // Something else than the ground changed its way.
        let struck = old.is_some_and(|o| (v - o).with_y(0.0).length() > 1.0);
        if struck {
            let hit = Hit { tick: t, high: at.y - p.pitch.spot.ground[1], tank, frames };
            println!("hit after {t} ticks, {:.1} m above the ground, tank {tank} %, the ball leaves with {:.1} m/s", hit.high, v.length());
            return Some(hit);
        }
        old = Some(v);
        keys = fly_to(&m, p.wheels(), (at, v), t);
    }
    panic!("never reached the ball");
}

/// What somebody does who has just learned it: jumps once, holds the brake until the nose points up, holds the thrust once
/// it has lifted. Height, lean of the nose and what is in the tank, every ten ticks. `pull`: ticks from the jump to the
/// brake, and until the finger is off it again.
fn fly_up(p: &mut Pilot, gas: bool, pull: u32) -> Vec<(f32, f32, u8)> {
    let mut out = Vec::new();
    let (mut up, mut thrust) = (None, false);
    for t in 0..500u32 {
        let nose = (Quat::from_array(p.motion().rotation) * Vec3::Z).y;
        thrust |= nose > 0.4;
        if nose > 0.8 {
            up.get_or_insert(t + 10);
        }
        let pulls = t > pull && up.is_none_or(|u| t < u);
        p.tick(Keys { gas, brake: pulls, jump: t < 12, boost: thrust, ..Default::default() });
        if t % 10 == 9 {
            let tank = p.hub.buttons(0).unwrap().tank().unwrap_or(0);
            out.push((p.pose().0, nose, tank));
        }
    }
    out
}

/// One jump, the nose up, thrust: from a standstill and out of a drive, with a full tank and with that of a kickoff.
#[test]
fn a_real_car_flies_up_after_one_jump() {
    let mut low = Vec::new();
    for (i, pull) in (0..12).map(|i| (i, [10u32, 30, 45][i / 4])) {
        let (speed, full) = ([0.0f32, 25.0][i % 2], i % 4 < 2);
        let word = format!("{} the ground, tank of {}, brake after 0.{pull} s", ["from a standstill on", "driving over"][i % 2], if full { "a large pad" } else { "a kickoff" });
        let Some(mut p) = Pilot::new([30.0, 2.2, 60.0]) else { return };
        (0..60).for_each(|_| drop(p.tick(Keys::default())));
        while Vec3::from_array(p.motion().velocity).length() < speed {
            p.tick(Keys { gas: true, ..Default::default() });
        }
        if full {
            p.fill();
        }
        let all = fly_up(&mut p, speed > 0.0, pull);
        let line = |f: &dyn Fn(&(f32, f32, u8)) -> String| all.iter().map(f).collect::<Vec<_>>().join(" ");
        println!("{word}, metres each 0.1 s: {}", line(&|(h, ..)| format!("{h:.1}")));
        println!("{word}, nose: {}", line(&|(_, n, _)| format!("{n:.1}")));
        let top = all.iter().fold(0.0f32, |a, (h, ..)| a.max(*h));
        println!("{word}: {top:.1} m at most");
        if top < 15.0 {
            low.push(format!("{word}: {top:.1} m"));
        }
    }
    assert!(low.is_empty(), "{low:#?}");
}

#[test]
fn a_real_car_flies_to_a_ball_ten_metres_up() {
    let Some(hit) = flight() else { return };
    assert!(hit.high > 8.5 && hit.tank > 10, "{} m, {} % left", hit.high, hit.tank);
}

#[test]
#[ignore = "needs a GPU, the installed game and TMF_SHOTS"]
fn pictures_of_a_flight() {
    let hit = flight().unwrap();
    let mut stage = Stage::new(&kickabout::file());
    let bytes = std::fs::read(kickabout::file()).unwrap();
    let course = Arc::new(Course::parse(tmf_editor::mode_chunk::read(&bytes).unwrap().as_deref().unwrap()).unwrap());
    let pitch = Pitch::of(&course.objects).unwrap();
    let still = Arc::new(super::tests::Still(std::sync::Mutex::new(View::default())));
    let mut modes = Modes::new(vec![(&football::MODE, football::face(&course))], still.clone(), 0, 1, &course, true);
    modes.load_shapes(&mut stage.scene);
    let start = Instant::now();
    let end = hit.tick as usize;
    for (i, back) in [150usize, 70, 45, 25, 8, 0].into_iter().enumerate() {
        let n = end.saturating_sub(back).max(1);
        let ((a, _), (b, view)) = (&hit.frames[n - 1], &hit.frames[n]);
        *still.0.lock().unwrap() = view.clone();
        let mut c = InterpolatedCar::default();
        interpolate(a, b, 1.0, &mut c);
        let mut views = vec![Vec::new()];
        modes.frame(start + Duration::from_millis(10 * n as u64), 1.0, &[&c.car], &mut views);
        crate::split::push_car(stage.gpu.car.as_ref(), &c, false, &mut views[0]);
        let ball = Vec3::from_array(view.ball.unwrap().at);
        let car = Vec3::from_array(c.car.position);
        let middle = car.lerp(ball, 0.45);
        let away = car.distance(ball).max(9.0);
        let from = middle + Vec3::new(1.15 * away, 0.12 * away, -0.45 * away);
        let from = from.with_y(from.y.max(pitch.spot.ground[1] + 1.2));
        let camera = tmf_render::Camera::look_at(from, middle, 60f32.to_radians(), 16.0 / 9.0, 0.3, 3000.0);
        stage.save(&format!("flug-{i}"), &camera, &views[0], modes.puffs());
    }
}
