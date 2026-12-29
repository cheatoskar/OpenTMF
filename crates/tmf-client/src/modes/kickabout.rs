//! The track with the pitch that comes with the client, and two cars that play on it.
//!
//! `TMF_SHOTS=<folder> cargo test -p tmf-client --features fv -- --ignored --nocapture kickabout`

use glam::{Quat, Vec3};
use tmf_editor::challenge::{Block, Dir, flags};
use tmf_editor::{catalog::BlockCatalog, map::Map};
use tmf_modes::items::Walls;
use tmf_modes::objects::Course;
use tmf_scene::{Mode, Simulation};

use super::shots::Stage;
use tmf_scene::{CarMotion, Input, InputAction, SimSnapshot};

use super::car::motion_of;
use super::*;
use crate::interp::{InterpolatedCar, interpolate};
use crate::sim_thread::Frame;

/// Cells of the pitch with a rim of one around it, driving along +Z.
const FROM: [u8; 2] = [13, 8];
const CELLS: [u8; 2] = [5, 8];

pub(super) fn file() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../tmf-client/assets/OpenTMF-Football.Challenge.Gbx")
}

fn floor(faces: &Faces, x: f32, z: f32) -> Option<(f32, Vec3)> {
    let (from, to) = ([x, 60.0, z], [x, 0.0, z]);
    faces.face(from, to).map(|(s, n)| (60.0 - 60.0 * s, Vec3::from_array(n)))
}

/// Builds the track: a flat floor of asphalt, start and finish beside it.
#[test]
#[ignore = "needs the installed game; writes assets/OpenTMF-Football.Challenge.Gbx"]
fn kickabout_track() {
    let packs = rides::packs();
    let cat = BlockCatalog::load(&tmf_pak::PackSet::open(&packs).unwrap(), Some("Stadium")).unwrap();
    let mut map = Map::new("Stadium", "Day", "OpenTMF Football", "opentmf");
    let g = flags::GROUND;
    for x in 0..CELLS[0] {
        for z in 0..CELLS[1] {
            map.place(&cat, Block::new("StadiumCircuitBase", [FROM[0] + x, 1, FROM[1] + z], Dir::North, g)).unwrap();
        }
    }
    // Nobody drives here; a track needs both.
    for (i, name) in ["StadiumRoadMainStartLine", "StadiumRoadMainFinishLine"].into_iter().enumerate() {
        map.place(&cat, Block::new(name, [FROM[0] + CELLS[0] + 4, 1, FROM[1] + 2 + 3 * i as u8], Dir::North, g)).unwrap();
    }
    let p = &mut map.challenge.parameters;
    (p.bronze, p.silver, p.gold, p.author_time) = (400_000, 360_000, 330_000, 300_000);
    map.prepare_save(&cat);
    std::fs::create_dir_all(file().parent().unwrap()).unwrap();
    std::fs::write(file(), map.to_bytes().unwrap()).unwrap();

    let sim = tmf_physics::ForeverSimulation::open(&packs, &file(), Mode::Live).unwrap();
    let faces = Faces::of(&sim.render_scene().unwrap());
    let middle = [0, 1].map(|i| 32.0 * (f32::from(FROM[i]) + f32::from(CELLS[i]) * 0.5));
    let (y, _) = floor(&faces, middle[0] + 1.0, middle[1] + 1.0).expect("a floor");
    let (width, length) = (96.0f32, 160.0f32);
    let mut worst = 0.0f32;
    for i in 0..49 {
        for k in 0..81 {
            let (x, z) = (middle[0] + (i as f32 / 48.0 - 0.5) * (width + 8.0) + 0.013, middle[1] + (k as f32 / 80.0 - 0.5) * (length + 8.0) + 0.017);
            let (h, n) = floor(&faces, x, z).unwrap_or_else(|| panic!("a hole at {x} {z}"));
            worst = worst.max((h - y).abs());
            assert!(n.y > 0.999, "not level at {x} {z}: {n}");
        }
    }
    println!("the floor lies at {y}, {worst} m off at most");
    assert!(worst < 0.02);
    map.challenge.set_mode_text(Some(&format!("opentmf-mode 1\nneeds football\npitch {} {y} {} 0 {width} {length}\n", middle[0], middle[1]))).unwrap();
    std::fs::write(file(), map.to_bytes().unwrap()).unwrap();
}

/// Two real cars with a simple driver each play for a minute; goals, the ball and the cars are looked at every tick.
/// `TMF_KICK_TRACK` and `TMF_KICK_CARS`: on another pitch, with more cars (four at most).
#[test]
#[ignore = "needs a GPU, the installed game and TMF_SHOTS"]
fn kickabout_with_two_cars() {
    let file = std::env::var_os("TMF_KICK_TRACK").map_or_else(file, Into::into);
    let n: usize = std::env::var("TMF_KICK_CARS").map_or(2, |n| n.parse().unwrap());
    tmf_track3d::pieces::physics::install();
    let bytes = std::fs::read(&file).unwrap();
    let course = Course::parse(tmf_editor::mode_chunk::read(&bytes).unwrap().as_deref().unwrap()).unwrap();
    let pitch = tmf_modes::football::Pitch::of(&course.objects).unwrap();
    let mut stage = Stage::new(&file);
    let hub = Hub::new(Game::new(n, 1).with_football(&course.objects));
    let gates = Arc::new(Blocks::new(Vec::new(), n));
    // As in a race: the cars hit each other.
    let open = |_| Box::new(tmf_physics::ForeverSimulation::open(&rides::packs(), &file, Mode::Live).unwrap()) as Box<dyn Simulation>;
    let mut sims: Vec<ModeSim> = tmf_collide::share_track((0..n).map(open).collect(), true, gates.clone(), Default::default())
        .into_iter()
        .enumerate()
        .map(|(k, sim)| ModeSim::new(sim, hub.clone(), gates.clone(), k, k).with(vec![football::wings(Some(pitch))]))
        .collect();
    let mut modes = Modes::new(vec![(&football::MODE, football::face(&course))], hub.clone(), 0, n, &Arc::new(course), true);
    modes.load_shapes(&mut stage.scene);
    let goals = [pitch.world([0.0, 0.0, pitch.length * 0.5]), pitch.world([0.0, 0.0, -pitch.length * 0.5])].map(Vec3::from_array);
    let shots: Vec<u32> = std::env::var("TMF_KICK_AT").unwrap_or_else(|_| "60,230,330,420,520,700,1000,1500".into()).split(',').map(|t| t.parse().unwrap()).collect();
    let start = Instant::now();
    let (mut before, mut touched, mut scored, mut off) = (Vec::new(), 0, Vec::new(), 0);
    let mut last: Option<tmf_modes::football::BallView> = None;
    let (mut runs, mut filled, mut burned) = (vec![false; n], 0, vec![0u32; n]);
    for t in 0..6000u32 {
        // Both report the tick before either computes it, or one waits for the other.
        let snaps: Vec<SimSnapshot> = std::thread::scope(|s| {
            let all: Vec<_> = sims.iter_mut().map(|sim| s.spawn(move || sim.step(1).unwrap())).collect();
            all.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let frames: Vec<Frame> = sims.iter().zip(snaps).map(|(sim, s)| Frame::capture(sim, s)).collect();
        let view = hub.lock().view();
        let ball = view.ball.expect("a ball");
        for (k, sim) in sims.iter_mut().enumerate() {
            let m = motion_of(sim, &frames[k].snap.car);
            let b = hub.buttons(k).unwrap();
            let tank = b.tank().unwrap_or(0);
            let (steer, gas, brake, boost) = football::trial::steer(&m, Vec3::from_array(ball.at), goals[k % 2], &pitch, &mut runs[k], tank, ball.pads);
            b.hold(boost, false, 0.0);
            burned[k] = b.burned();
            if let Some(l) = last {
                // Fewer loaded pads: somebody took one.
                filled += (l.pads & !ball.pads).count_ones() * u32::from(k == 0);
            }
            sim.push_input(Input::Steer(steer)).unwrap();
            sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed: gas }).unwrap();
            sim.push_input(Input::Switch { action: InputAction::Brake, pressed: brake }).unwrap();
            let p = pitch.spot.local(m.position);
            off += u32::from(p[1] < -0.5 || p[0].abs() > pitch.width * 0.75 || p[2].abs() > pitch.length * 0.75);
        }
        if let Some(l) = last {
            touched += u32::from(Vec3::from_array(l.velocity).distance(Vec3::from_array(ball.velocity)) > 4.0);
            if l.goals != ball.goals {
                scored.push((t, ball.goals));
            }
        }
        last = Some(ball);
        if shots.contains(&t) && !before.is_empty() {
            let cars: Vec<InterpolatedCar> = frames
                .iter()
                .zip(&before)
                .map(|(b, a)| {
                    let mut c = InterpolatedCar::default();
                    interpolate(a, b, 1.0, &mut c);
                    c
                })
                .collect();
            let states: Vec<&CarState> = cars.iter().map(|c| &c.car).collect();
            let mut views = vec![Vec::new(), Vec::new()];
            modes.frame(start + Duration::from_millis(10 * u64::from(t)), 1.0, &states, &mut views);
            for v in &mut views {
                cars.iter().for_each(|c| crate::split::push_car(stage.gpu.car.as_ref(), c, false, v));
            }
            let car = &cars[0].car;
            let (at, q) = (Vec3::from_array(car.position), Quat::from_array(car.rotation).normalize());
            let camera = tmf_render::Camera::look_at(at + q * Vec3::new(0.0, 3.2, -8.0), at + q * Vec3::new(0.0, 1.4, 6.0), 60f32.to_radians(), 16.0 / 9.0, 0.3, 3000.0);
            stage.save(&format!("spiel-{t:04}"), &camera, &views[0], modes.puffs());
            let (w, l) = (pitch.width * 0.5, pitch.length * 0.5);
            let from_a_goal = [[-1.24 * w, 34.0, -1.1 * l], [0.0, 0.0, 0.1 * l]];
            let mut places = vec![("feld", from_a_goal)];
            if pitch.bowl > 0.0 {
                places = vec![
                    ("feld", [[-0.8 * w, 30.0, -0.8 * l], [0.2 * w, 0.0, 0.2 * l]]),
                    ("oben", [[-2.0 * w, 190.0, -1.0 * l], [0.0, 0.0, 0.0]]),
                    ("wand", [[w - 22.0, 3.0, 0.3 * l], [w, 6.0, 0.3 * l + 30.0]]),
                    ("tor", [[-14.0, 4.0, l - 60.0], [0.0, 6.0, l]]),
                    // Behind the foot of the wall, where the camera is when a car leaves it.
                    ("hinten", [[w - 1.0, 3.0, 20.0], [w - 10.0, 1.2, 20.0]]),
                ];
            }
            for (name, [from, to]) in places {
                let [from, to] = [from, to].map(|p| Vec3::from_array(pitch.world(p)));
                let camera = tmf_render::Camera::look_at(from, to, 60f32.to_radians(), 16.0 / 9.0, 0.3, 3000.0);
                stage.save(&format!("{name}-{t:04}"), &camera, &views[0], modes.puffs());
            }
        }
        before = frames;
    }
    println!("touched {touched} times, goals {scored:?}, {off} ticks beside the pitch, {filled} pads taken, thrust for {burned:?} ticks");
    let v = hub.lock().view();
    println!("points: {:?}", v.cars.iter().map(|c| (c.play.score.0, c.play.score.points())).collect::<Vec<_>>());
    assert!(touched > 2 && !scored.is_empty() && filled > 2 && burned.iter().all(|b| *b > 50));
}
