//! The two pitches that come with the client, with walls to drive up, and what real cars do there.
//!
//! `cargo test --release -p tmf-client --features fv -- --ignored --nocapture arena_`

use glam::{Quat, Vec3};
use tmf_editor::challenge::{Block, Dir, flags};
use tmf_editor::{catalog::BlockCatalog, map::Map};
use tmf_modes::football::{Pitch, arena::Size, feel};
use tmf_modes::items::Walls;
use tmf_modes::objects::{Course, Spot};
use tmf_scene::{CarMotion, Mode, SimSnapshot, Simulation};
use tmf_track3d::grid::Placed;

use super::air::{Keys, Pilot};
use super::shots::Stage;
use super::*;
use crate::interp::{InterpolatedCar, interpolate};
use crate::sim_thread::Frame;

/// The middle of the stadium: 32 cells of 32 m each way.
const MIDDLE: f32 = 512.0;

pub(super) fn file(size: Size) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../tmf-modes/assets/{}.Challenge.Gbx", size.title().replace(' ', "-")))
}

/// The long side of the stadium, between its two covered stands, goes along x ([`arena_in_the_stadium`]).
const HEADING: f32 = 90.0;

/// The pitch on level ground in the middle of the stadium. `gates`: a start and a finish beside it, in the air: there the
/// lawn goes on under them, and nothing is missing where they are not shown (`football::start::hide_gates`).
fn build(packs: &Path, to: &Path, name: &str, [width, length, bowl]: [f32; 3], gates: [bool; 2]) {
    let cat = BlockCatalog::load(&tmf_pak::PackSet::open(packs).unwrap(), Some("Stadium")).unwrap();
    let mut map = Map::new("Stadium", "Day", name, "opentmf");
    let g = flags::GROUND;
    // Whole cells, an even number so that the middle of the pitch is that of the stadium; the goals stand on it too.
    let cells = [length + 20.0, width].map(|m| ((m / 64.0).ceil() as u8) * 2);
    let from = cells.map(|n| 16 - n / 2);
    for x in 0..cells[0] {
        for z in 0..cells[1] {
            map.place(&cat, Block::new("StadiumCircuitBase", [from[0] + x, 1, from[1] + z], Dir::North, g)).unwrap();
        }
    }
    for (i, name) in ["StadiumRoadMainStartLine", "StadiumRoadMainFinishLine"].into_iter().enumerate().filter(|(i, _)| gates[*i]) {
        map.place(&cat, Block::new(name, [14 + 3 * i as u8, 2, from[1] + cells[1] + 4], Dir::North, 0)).unwrap();
    }
    let p = &mut map.challenge.parameters;
    (p.bronze, p.silver, p.gold, p.author_time) = (400_000, 360_000, 330_000, 300_000);
    map.prepare_save(&cat);
    std::fs::write(to, map.to_bytes().unwrap()).unwrap();
    let sim = tmf_physics::ForeverSimulation::open(packs, to, Mode::Live).unwrap();
    let faces = Faces::of(&sim.render_scene().unwrap());
    let floor = |x: f32, z: f32| faces.face([x, 60.0, z], [x, 0.0, z]).map(|(s, n)| (60.0 - 60.0 * s, n[1]));
    let (y, _) = floor(MIDDLE + 1.0, MIDDLE + 1.0).expect("a floor");
    let pitch = Pitch { spot: Spot { ground: [MIDDLE, y, MIDDLE], heading: HEADING }, width, length, bowl };
    for (i, k) in (0..41).flat_map(|i| (0..41).map(move |k| (i, k))) {
        let [x, _, z] = pitch.world([(i as f32 / 40.0 - 0.5) * width + 0.013, 0.0, (k as f32 / 40.0 - 0.5) * (length + 18.0) + 0.017]);
        assert!(floor(x, z).is_some_and(|(h, up)| (h - y).abs() < 0.02 && up > 0.999), "not level at {x} {z}");
    }
    map.challenge.set_mode_text(Some(&format!("opentmf-mode 1\nneeds football\npitch {MIDDLE} {y} {MIDDLE} {HEADING} {width} {length} bowl {bowl}\n"))).unwrap();
    std::fs::write(to, map.to_bytes().unwrap()).unwrap();
}

/// What the physics makes of an arena without a start or a finish.
#[test]
#[ignore = "a question to the physics: needs the installed game"]
fn arena_without_gates() {
    let packs = there().unwrap();
    let path = std::env::temp_dir().join(format!("tmf-gates-{}.Challenge.Gbx", std::process::id()));
    for gates in [[true, true], [true, false], [false, true], [false, false]] {
        let done = std::panic::catch_unwind(|| build(&packs, &path, "Probe", Size::Small.pitch(), gates));
        let sim = tmf_physics::ForeverSimulation::open(&packs, &path, Mode::Live);
        let car = sim.as_ref().ok().and_then(|s| s.snapshot().ok()).map(|s| s.car.position);
        println!("start {}, finish {}: built {}, {:?}, the car at {car:?}", gates[0], gates[1], done.is_ok(), sim.err().map(|e| e.to_string()));
    }
    let _ = std::fs::remove_file(path);
}

/// Which way the stadium is longer, and how much room is left around both arenas.
#[test]
#[ignore = "a measurement: needs the installed game"]
fn arena_in_the_stadium() {
    let packs = there().unwrap();
    for size in Size::ALL {
        let p = Pilot::on(&file(size), [20.0, 2.2, 0.0]).unwrap().pitch;
        let sim = tmf_physics::ForeverSimulation::open(&packs, &file(size), Mode::Live).unwrap();
        let faces = Faces::of(&sim.render_scene().unwrap());
        let y = p.spot.ground[1];
        let free = |from: [f32; 3], to: [f32; 3]| faces.face(from, to).map_or(f32::INFINITY, |(s, _)| s * Vec3::from_array(to).distance(Vec3::from_array(from)));
        for (word, dir) in [("+x", [1.0f32, 0.0f32]), ("-x", [-1.0, 0.0]), ("+z", [0.0, 1.0]), ("-z", [0.0, -1.0])] {
            let far = |high: f32| free([MIDDLE + 0.3, y + high, MIDDLE + 0.3], [MIDDLE + 0.3 + dir[0] * 900.0, y + high, MIDDLE + 0.3 + dir[1] * 900.0]);
            println!("{size:?} {word}: {:?} m free at 2, 5, 10, 20, 30 and 40 m", [2.0, 5.0, 10.0, 20.0, 30.0, 40.0].map(|h| far(h).round()));
        }
        // Along the frame and behind the goals, a little farther out, up to over the roof.
        let (w, l) = (p.width * 0.5 + 3.0, p.length * 0.5 + p.goal_depth() + 3.0);
        for high in [1.0f32, 4.0, 9.0, 18.0, 27.0, 38.0] {
            let c = [[-w, -l], [w, -l], [w, l], [-w, l]].map(|[x, z]| p.world([x, high, z]));
            for i in 0..4 {
                assert_eq!(free(c[i], c[(i + 1) % 4]), f32::INFINITY, "{size:?}: something stands there, {high} m up");
            }
        }
    }
}

fn there() -> Option<std::path::PathBuf> {
    let packs = tmf_paths::find_packs(None).unwrap_or_default();
    tmf_track3d::pieces::physics::install();
    if tmf_paths::is_packs_dir(&packs) { Some(packs) } else { eprintln!("SKIPPED: packs missing"); None }
}

#[test]
#[ignore = "needs the installed game; with TMF_WRITE_ASSETS=1 it writes tmf-modes/assets"]
fn arena_tracks() {
    let packs = there().unwrap();
    // Every arena written has another UID, and a game only knows the ones it was built with.
    let write = std::env::var_os("TMF_WRITE_ASSETS").is_some_and(|v| v == "1");
    for s in Size::ALL {
        let to = if write { file(s) } else { std::env::temp_dir().join(format!("tmf-arena-{}-{s:?}.Challenge.Gbx", std::process::id())) };
        build(&packs, &to, s.title(), s.pitch(), [true; 2]);
        if !write {
            let _ = std::fs::remove_file(to);
        }
    }
}

/// From a standstill on the own goal line over the other one, with the gas alone and with a full tank.
#[test]
#[ignore = "needs the installed game"]
fn arena_from_goal_to_goal() {
    let packs = there().unwrap();
    for size in Size::ALL.map(Size::pitch) {
        let path = std::env::temp_dir().join(format!("tmf-arena-{}-{}.Challenge.Gbx", std::process::id(), size[1]));
        build(&packs, &path, "Probe", size, [true; 2]);
        for boost in [false, true] {
            let mut p = Pilot::on(&path, [60.0, 2.2, 0.0]).unwrap();
            let line = p.pitch.length * 0.5;
            p.put([12.0, 0.4, -line], [0.0, 0.0, 1.0], 0.0);
            (0..60).for_each(|_| drop(p.tick(Keys::default())));
            p.fill();
            let mut fast = 0.0f32;
            let over = (1..3000u32).find(|_| {
                p.tick(Keys { gas: true, boost, ..Default::default() });
                fast = fast.max(Vec3::from_array(p.motion().velocity).length());
                p.pitch.spot.local(p.motion().position)[2] > line
            });
            println!("{} x {} m, thrust {boost}: {:.2} s, {:.0} m/s at most", size[0], size[1], over.unwrap_or(0) as f32 * 0.01, fast);
        }
        println!("  at full thrust ({} m/s) all the way: {:.2} s", feel::THRUST_TOP, size[1] / feel::THRUST_TOP);
        let _ = std::fs::remove_file(path);
    }
}

/// How high real cars get, and that they come back onto their wheels.
#[test]
fn a_real_car_drives_up_the_wall_and_back() {
    if there().is_none() {
        return;
    }
    for (size, speed, least) in Size::ALL.into_iter().flat_map(|s| [(s, 15.0f32, 1.0f32), (s, 30.0, 4.0), (s, 50.0, 8.0)]) {
        let mut p = Pilot::on(&file(size), [-60.0, 2.2, 0.0]).unwrap();
        let half = p.pitch.width * 0.5;
        (0..60).for_each(|_| drop(p.tick(Keys::default())));
        // A little along the wall, as somebody drives there.
        p.put([half - 40.0, 0.4, -20.0], [0.9, 0.0, 0.43], speed);
        let (mut high, mut lean, mut wheels_up) = (0.0f32, 1.0f32, 0);
        for _ in 0..400 {
            p.tick(Keys { gas: true, ..Default::default() });
            let (h, up) = p.pose();
            assert!(p.within(1.2), "{:?}", p.motion());
            (high, lean) = (high.max(h), lean.min(up));
            wheels_up += u32::from(h > 1.5 && p.wheels() >= 3);
        }
        println!("{size:?}, {speed} m/s at the wall: {high:.1} m up, leaning to {lean:.2}, {wheels_up} ticks with its wheels on the wall");
        assert!(high > least && wheels_up > 10, "{speed}: {high} m, {wheels_up} ticks on the wall");
        let mut stands = false;
        // From the roof it may come down upside down and has to get up first.
        for _ in 0..1600 {
            p.tick(Keys::default());
            stands |= p.wheels() == 4 && p.pose().1 > 0.97 && p.pose().0 < 0.8;
        }
        assert!(stands, "{speed}: it does not come back: {:?}", p.pose());
    }
}

/// Up a wall and onto the roof at full gas, with and without thrust: the roof lets go of it soon, whatever its speed.
#[test]
fn a_real_car_stays_under_the_roof_for_a_second_at_most() {
    if there().is_none() {
        return;
    }
    for (size, speed, boost) in Size::ALL.into_iter().flat_map(|s| [38.0f32, 50.0, 65.0].into_iter().flat_map(move |v| [(s, v, false), (s, v, true)])) {
        let mut p = Pilot::on(&file(size), [-60.0, 2.2, 0.0]).unwrap();
        let half = p.pitch.width * 0.5;
        (0..60).for_each(|_| drop(p.tick(Keys::default())));
        p.fill();
        p.put([half - 30.0, 0.4, -30.0], [1.0, 0.0, 0.0], speed);
        let (mut first, mut last, mut off) = (None, 0, 0);
        for t in 0..900u32 {
            p.tick(Keys { gas: true, boost, ..Default::default() });
            assert!(p.within(1.2), "{size:?}, {speed}: {:?}", p.motion());
            let at = p.pitch.spot.local(p.motion().position);
            let looks_down = p.pitch.face(at).is_some_and(|(_, n)| n[1] < feel::ROOF_FROM);
            if p.wheels() > 0 && looks_down {
                first.get_or_insert(t);
                last = t;
            }
            // All the way up the wheels are on the wall.
            off += u32::from(first.is_none() && t > 20 && p.wheels() == 0);
            if first.is_some() && at[1] < 25.0 {
                break;
            }
        }
        let first = first.expect("it gets to the roof");
        let held = last + 1 - first;
        println!("{size:?}, {speed} m/s, thrust {boost}: under the roof after {first} ticks, held for {held}");
        assert!((40..=100).contains(&held) && off < 5, "{size:?}, {speed}, {boost}: {held} ticks, {off} without a wheel on the wall");
        assert!(p.pitch.spot.local(p.motion().position)[1] < 25.0, "it falls");
    }
}

/// Under the roof it needs its speed, and is free the moment it falls. The jump goes away from whatever it drives on.
#[test]
fn a_real_car_falls_off_the_roof_when_it_stands_or_jumps() {
    if there().is_none() {
        return;
    }
    let on_roof = |speed: f32| {
        let mut p = Pilot::on(&file(Size::Small), [-50.0, 2.2, 0.0]).unwrap();
        (0..60).for_each(|_| drop(p.tick(Keys::default())));
        let top = p.pitch.ceiling();
        p.put_on([0.0, top - 0.4, -60.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0], speed);
        p
    };
    let gap = |p: &Pilot| p.pitch.ceiling() - p.pitch.spot.local(p.motion().position)[1];
    let mut p = on_roof(0.0);
    (0..60).for_each(|_| drop(p.tick(Keys::default())));
    assert!(gap(&p) > 3.0, "it stands under the roof: {} m", gap(&p));
    // Once the roof has let go everything works at once: the nose, the thrust, and the jump, which goes up as in any flight.
    let mut p = on_roof(30.0);
    p.fill();
    let fell = (0..200u32).find(|_| {
        p.tick(Keys { gas: true, ..Default::default() });
        gap(&p) > 1.0
    });
    let was = p.motion();
    (0..12).for_each(|_| drop(p.tick(Keys { brake: true, boost: true, ..Default::default() })));
    let now = p.motion();
    let turns = (Quat::from_array(now.rotation).inverse() * Vec3::from_array(now.angular_velocity)).x;
    let faster = Vec3::from_array(now.velocity).with_y(0.0).length() - Vec3::from_array(was.velocity).with_y(0.0).length();
    p.tick(Keys { jump: true, ..Default::default() });
    let lifts = p.motion().velocity[1] - now.velocity[1];
    println!("off the roof after {fell:?} ticks; then its nose turns with {turns:.1} rad/s, the thrust gives {faster:.1} m/s, the jump {lifts:.1} m/s");
    assert!(fell.is_some_and(|t| t < 100) && turns < -1.0 && faster > 2.0 && lifts > 8.0);
    let mut p = on_roof(30.0);
    (0..20).for_each(|_| drop(p.tick(Keys { gas: true, ..Default::default() })));
    assert!(p.wheels() >= 3 && gap(&p) < 1.0, "it drives under the roof");
    for t in 0..40 {
        p.tick(Keys { gas: true, jump: t < 6, ..Default::default() });
    }
    assert!(gap(&p) > 3.5, "the jump goes down: {} m", gap(&p));
    // From a wall into the pitch, and the second jump too.
    let off_wall = |second: bool| {
        let mut p = on_roof(0.0);
        let half = p.pitch.width * 0.5;
        p.put_on([half - 0.4, 12.0, -60.0], [0.0, 0.0, 1.0], [-1.0, 0.0, 0.0], 30.0);
        (0..30).for_each(|_| drop(p.tick(Keys { gas: true, ..Default::default() })));
        assert!(p.wheels() >= 3, "it drives along the wall");
        (0..45).for_each(|t| drop(p.tick(Keys { gas: true, jump: t < 6 || second && (20..26).contains(&t), ..Default::default() })));
        half - p.pitch.spot.local(p.motion().position)[0]
    };
    let away = [false, true].map(off_wall);
    println!("0.45 s after a jump off the wall: {away:?} m away from it");
    assert!(away[0] > 3.5 && away[1] > away[0] + 1.5);
}

/// Everybody of a match as the first picture has them: the own simulation of each, before its first tick.
pub(super) fn first_pictures(file: &Path, each: usize) -> Vec<(Placed, Frame)> {
    let packs = there().unwrap();
    let p = Pilot::on(file, [20.0, 2.2, 0.0]).unwrap().pitch;
    (0..2 * each)
        .map(|k| {
            let sim = Box::new(tmf_physics::ForeverSimulation::open(&packs, file, Mode::Live).unwrap());
            let at = football::start::place(&p, Pitch::told((k as u8, 2 * each as u8)), &[]);
            let sim = Placed::later(sim, Arc::new(std::sync::Mutex::new(Some(at)))).map_err(|(_, e)| e).unwrap();
            let snap = sim.snapshot().unwrap();
            let f = Frame::capture(&sim, snap);
            (sim, f)
        })
        .collect()
}

#[test]
fn the_first_picture_already_shows_the_line_up_and_nothing_jumps() {
    if there().is_none() {
        return;
    }
    for (size, each) in Size::ALL.into_iter().flat_map(|s| [1, 2, 3, 5].map(|n| (s, n))) {
        let course = course_of(&file(size));
        let p = Pitch::of(&course.objects).unwrap();
        let hub = Hub::new(Game::new(2 * each, 1).with_football(&course.objects));
        let gates = Arc::new(Blocks::new(Vec::new(), 2 * each));
        let mut sims: Vec<ModeSim> = first_pictures(&file(size), each)
            .into_iter()
            .enumerate()
            .map(|(k, (sim, f))| {
                let spot = p.place(k % 2, k / 2, each);
                let car = Vec3::from_array(f.snap.car.position);
                assert!(car.distance(Vec3::from_array(spot.ground)) < 0.5, "{size:?}, {each}: {k} is at {car}");
                let cam = f.cams[0].expect("the camera of a race");
                let behind = (Vec3::from_array(cam.position) - car).dot(Vec3::from_array(spot.forward()));
                let ahead = Vec3::from_array(cam.forward).dot(Vec3::from_array(spot.forward()));
                assert!((-14.0..-2.0).contains(&behind) && ahead > 0.9, "{size:?}, {each}: the camera of {k} is {behind} m behind, {ahead}");
                ModeSim::new(Box::new(sim), hub.clone(), gates.clone(), k, k).with(vec![football::wings(Some(p))])
            })
            .collect();
        // No more fit at one computer.
        for round in 0..if each > 2 { 0 } else { 2 } {
            let at: Vec<Vec3> = sims.iter().map(|s| Vec3::from_array(s.snapshot().unwrap().car.position)).collect();
            for t in 0..60 {
                let snaps: Vec<SimSnapshot> = std::thread::scope(|s| {
                    let all: Vec<_> = sims.iter_mut().map(|sim| s.spawn(move || sim.step(1).unwrap())).collect();
                    all.into_iter().map(|h| h.join().unwrap()).collect()
                });
                for (k, s) in snaps.iter().enumerate() {
                    let off = Vec3::from_array(s.car.position) - at[k];
                    assert!(off.length() < 0.6 && off.with_y(0.0).length() < 0.1, "{size:?}, {each}, round {round}: {k} moved by {off} until tick {t}");
                }
            }
            // The same once more after a restart.
            sims.iter_mut().for_each(|s| drop(s.restart().unwrap()));
        }
    }
}

/// No part of the start and the finish is shown, and nothing that flies over the pitch comes near them: not a car that got
/// out before it is put back, nor the camera behind it.
#[test]
fn nobody_sees_or_reaches_the_start_and_the_finish() {
    let Some(packs) = there() else { return };
    for size in Size::ALL {
        let p = Pitch::of(&course_of(&file(size)).objects).unwrap();
        let sim = tmf_physics::ForeverSimulation::open(&packs, &file(size), Mode::Live).unwrap();
        let (mut scene, names) = (sim.render_scene().unwrap(), sim.instance_block_names().unwrap().unwrap());
        let gone = football::start::hide_gates(&p, &mut scene, &names);
        let gates: Vec<_> = scene.instances.iter().zip(&names).filter(|(_, n)| n.contains("StadiumRoadMain")).map(|(i, _)| i).collect();
        let seen: Vec<_> = gates.iter().filter(|i| i.visible).map(|i| i.transform[3]).collect();
        assert!(gone > 0 && seen.is_empty(), "{size:?}: {gone} of {} are gone, still there: {seen:?}", gates.len());
        let extras = sim.render_scene_extras().unwrap().unwrap();
        assert!(extras.linked_solids.iter().all(|l| !l.block_name.contains("StadiumRoadMain")), "nothing is linked to them");
        let mut near = f32::INFINITY;
        for i in gates {
            let m = glam::Mat4::from_cols_array_2d(&i.transform);
            for v in &scene.meshes[i.mesh as usize].vertices {
                let at = p.spot.local(m.transform_point3(Vec3::from_array(v.position)).to_array());
                let out = Vec3::new(at[0].abs() - p.width * 0.5, at[1] - p.ceiling(), at[2].abs() - p.length * 0.5 - p.goal_depth());
                near = near.min(out.max(Vec3::ZERO).length());
            }
        }
        println!("{size:?}: {gone} parts are not shown, {near:.0} m from the arena");
        assert!(near > 80.0, "{size:?}: {near} m");
    }
}

/// Neither team has the sun in the picture when it looks at the other goal: a picture is about 92 degrees wide.
#[test]
#[ignore = "a measurement: needs the installed game"]
fn arena_and_the_sun() {
    let set = tmf_pak::PackSet::open(&there().unwrap()).unwrap();
    for size in Size::ALL {
        let p = Pitch::of(&course_of(&file(size)).objects).unwrap();
        let mood = tmf_mood::read::read_mood_for_file(&set, &std::fs::read(file(size)).unwrap()).unwrap().1;
        // Towards the sun.
        let sun = Vec3::from_array(mood.light_dir.value).normalize();
        let ahead = Vec3::from_array(p.spot.forward());
        let flat = sun.with_y(0.0).normalize();
        assert!([ahead, -ahead].iter().all(|a| flat.dot(*a).acos().to_degrees() > 55.0));
        println!(
            "{size:?}: the sun is {:.0} degrees up, {:.0} degrees off the way team 0 looks and {:.0} off that of team 1; {:?}",
            sun.y.asin().to_degrees(),
            flat.dot(ahead).acos().to_degrees(),
            flat.dot(-ahead).acos().to_degrees(),
            sun
        );
    }
}

pub(super) fn course_of(file: &Path) -> Course {
    Course::parse(tmf_editor::mode_chunk::read(&std::fs::read(file).unwrap()).unwrap().as_deref().unwrap()).unwrap()
}

/// The first picture of a countdown, and the whole stadium from above: `pictures_of_the_line_up` with `TMF_SHOTS`.
#[test]
#[ignore = "needs a GPU, the installed game and TMF_SHOTS"]
fn pictures_of_the_line_up() {
    for size in Size::ALL {
        let file = file(size);
        let course = Arc::new(course_of(&file));
        let p = Pitch::of(&course.objects).unwrap();
        let mut stage = Stage::new(&file);
        let word = if size == Size::Small { "klein" } else { "gross" };
        for each in [1usize, 2, 3, 5] {
            let n = 2 * each;
            let hub = Hub::new(Game::new(n, 1).with_football(&course.objects));
            let mut modes = Modes::new(vec![(&football::MODE, football::face(&course))], hub, 0, n, &course, true);
            modes.load_shapes(&mut stage.scene);
            let frames: Vec<Frame> = first_pictures(&file, each).into_iter().map(|(_, f)| f).collect();
            let cars: Vec<InterpolatedCar> = frames
                .iter()
                .map(|f| {
                    let mut c = InterpolatedCar::default();
                    interpolate(f, f, 1.0, &mut c);
                    c
                })
                .collect();
            let states: Vec<&CarState> = cars.iter().map(|c| &c.car).collect();
            let mut views = vec![Vec::new()];
            modes.frame(Instant::now(), 1.0, &states, &mut views);
            cars.iter().for_each(|c| crate::split::push_car(stage.gpu.car.as_ref(), c, false, &mut views[0]));
            let look = |from: Vec3, to: Vec3, wide: f32| tmf_render::Camera::look_at(from, to, wide.to_radians(), 16.0 / 9.0, 0.3, 3000.0);
            for k in 0..2 {
                let cam = frames[k].cams[0].unwrap();
                let from = Vec3::from_array(cam.position);
                stage.save(&format!("{word}-{each}-fahrer{}", k + 1), &look(from, from + Vec3::from_array(cam.forward) * 10.0, 60.0), &views[0], modes.puffs());
            }
            let at = |a: [f32; 3]| Vec3::from_array(p.world(a));
            stage.save(&format!("{word}-{each}-schraeg"), &look(at([-34.0, 34.0, -128.0]), at([0.0, 0.0, -30.0]), 60.0), &views[0], modes.puffs());
            if each == 5 {
                stage.save(&format!("{word}-stadion"), &look(at([-430.0, 420.0, -1.0]), at([0.0, 0.0, 0.0]), 60.0), &views[0], modes.puffs());
                stage.save(&format!("{word}-stadion-oben"), &look(at([-1.0, 800.0, 0.0]), at([0.0, 0.0, 0.0]), 60.0), &views[0], modes.puffs());
            }
        }
    }
}

/// With the game's own camera, and from the side: `TMF_SHOTS=<folder> ... --ignored pictures_of_a_car_on_the_wall`.
#[test]
#[ignore = "needs a GPU, the installed game and TMF_SHOTS"]
fn pictures_of_a_car_on_the_wall() {
    for size in Size::ALL {
        let file = file(size);
        let mut p = Pilot::on(&file, [20.0, 2.2, 0.0]).unwrap();
        let mut stage = Stage::new(&file);
        let course = Arc::new(course_of(&file));
        let still = Arc::new(super::tests::Still(std::sync::Mutex::new(View::default())));
        let mut modes = Modes::new(vec![(&football::MODE, football::face(&course))], still.clone(), 0, 1, &course, true);
        modes.load_shapes(&mut stage.scene);
        let half = p.pitch.width * 0.5;
        (0..60).for_each(|_| drop(p.tick(Keys::default())));
        p.put([half - 46.0, 0.4, -20.0], [0.85, 0.0, 0.53], 26.0);
        let start = Instant::now();
        let mut before: Option<Frame> = None;
        let mut behind = f32::MIN;
        for t in 0..240u32 {
            let snap = p.tick(Keys { gas: true, ..Default::default() });
            let now = Frame::capture(&p.sim, snap);
            let pose = now.cams[0].expect("the camera of a race");
            behind = behind.max(p.pitch.spot.local(pose.position)[0] - half);
            if let Some(a) = before.as_ref().filter(|_| t >= 30 && t % 30 == 0) {
                *still.0.lock().unwrap() = p.view();
                let mut c = InterpolatedCar::default();
                interpolate(a, &now, 1.0, &mut c);
                let mut views = vec![Vec::new()];
                modes.frame(start + Duration::from_millis(10 * u64::from(t)), 1.0, &[&c.car], &mut views);
                crate::split::push_car(stage.gpu.car.as_ref(), &c, false, &mut views[0]);
                let word = if size == Size::Small { "klein" } else { "gross" };
                let (from, ahead) = (Vec3::from_array(pose.position), Vec3::from_array(pose.forward));
                let own = tmf_render::Camera::look_at(from, from + ahead * 10.0, 60f32.to_radians(), 16.0 / 9.0, 0.3, 3000.0);
                stage.save(&format!("{word}-fahrt-{t:03}"), &own, &views[0], modes.puffs());
                let car = Vec3::from_array(c.car.position);
                let aside = car + Vec3::from_array(p.pitch.turned([-9.0, 2.0, 13.0]));
                let side = tmf_render::Camera::look_at(aside, car, 60f32.to_radians(), 16.0 / 9.0, 0.3, 3000.0);
                stage.save(&format!("{word}-seite-{t:03}"), &side, &views[0], modes.puffs());
            }
            before = Some(now);
        }
        println!("{size:?}: the camera is {behind:.1} m behind the wall at most");
    }
}

/// The arena with its pads from above, from outside and from inside, a car all the way around it, and a goal for each team
/// up to the next kickoff, both with the cameras of a race: `TMF_SHOTS=<folder> ... --ignored pictures_of_the_roof`.
#[test]
#[ignore = "needs a GPU, the installed game and TMF_SHOTS"]
fn pictures_of_the_roof_and_the_cheer() {
    use crate::camera::{CamMode, Camera};
    for size in Size::ALL {
        let file = file(size);
        let word = if size == Size::Small { "klein" } else { "gross" };
        let course = Arc::new(course_of(&file));
        let pitch = Pitch::of(&course.objects).unwrap();
        let (half, line) = (pitch.width * 0.5, pitch.length * 0.5);
        let mut stage = Stage::new(&file);
        let at = |a: [f32; 3]| Vec3::from_array(pitch.world(a));
        for (case, ball) in [("runde", [20.0, 2.2, 0.0]), ("tor-blau", [3.0, 2.6, line + 3.0]), ("tor-orange", [-3.0, 2.6, -line - 3.0])] {
            let around = case == "runde";
            let mut p = Pilot::on(&file, ball).unwrap();
            let mut modes = Modes::new(vec![(&football::MODE, football::face(&course))], p.hub.clone(), 0, 1, &course, true);
            modes.load_shapes(&mut stage.scene);
            let mut cam = Camera::new();
            cam.set_mode(CamMode::Race(crate::camera::CAM1_BEHIND));
            if around {
                (0..60).for_each(|_| drop(p.tick(Keys::default())));
                p.put([half - 40.0, 0.4, -30.0], [1.0, 0.0, 0.0], 50.0);
            }
            let start = Instant::now();
            let mut before: Option<Frame> = None;
            for t in 0..if around { 640u32 } else { 330 } {
                let snap = p.tick(Keys { gas: around, ..Default::default() });
                let frame = Frame::capture(&p.sim, snap);
                let mut c = InterpolatedCar::default();
                interpolate(before.as_ref().unwrap_or(&frame), &frame, 1.0, &mut c);
                before = Some(frame);
                let now = start + Duration::from_millis(10 * u64::from(t));
                cam.set_race_pose(&c.cams[0].expect("the camera of a race"));
                modes.follow_car(0, &mut cam, &c.car, 0.01);
                modes.film(&mut cam, now);
                let mut views = vec![Vec::new()];
                modes.frame(now, 1.0, &[&c.car], &mut views);
                crate::split::push_car(stage.gpu.car.as_ref(), &c, false, &mut views[0]);
                if around && t == 10 {
                    let look = |from: [f32; 3], to: [f32; 3]| tmf_render::Camera::look_at(at(from), at(to), 60f32.to_radians(), 16.0 / 9.0, 0.3, 3000.0);
                    for (name, camera) in [
                        ("oben", look([-1.0, 1.15 * pitch.length, 0.0], [0.0; 3])),
                        ("aussen", look([-half - 90.0, 75.0, -0.7 * line], [0.0, 5.0, 0.0])),
                        ("innen", look([-0.6 * half, 9.0, -0.8 * line], [0.1 * half, 13.0, 0.3 * line])),
                    ] {
                        stage.save(&format!("{word}-{name}"), &camera, &views[0], modes.puffs());
                    }
                }
                if if around { t % 50 == 40 } else { [6, 25, 60, 120, 200, 300].contains(&t) } {
                    stage.save(&format!("{word}-{case}-{t:03}"), &tmf_render::Camera { view: cam.view(), proj: cam.proj(16.0 / 9.0), position: cam.pos }, &views[0], modes.puffs());
                }
            }
        }
    }
}

/// Fast cars against walls, corners, posts and the roof from everywhere.
#[test]
fn no_real_car_gets_out_of_the_arena() {
    let Some(_) = there() else { return };
    for size in Size::ALL {
        nobody_gets_out(size);
    }
}

fn nobody_gets_out(size: Size) {
    let mut p = Pilot::on(&file(size), [-60.0, 2.2, 0.0]).unwrap();
    let (w, l, g) = (p.pitch.width * 0.5, p.pitch.length * 0.5, p.pitch.goal_width() * 0.5);
    let mut out = Vec::new();
    (0..60).for_each(|_| drop(p.tick(Keys::default())));
    for n in 0..160u64 {
        let r = |i: u64| (tmf_modes::rng::mix(n, i) % 2001) as f32 / 1000.0 - 1.0;
        // Towards a side, a corner, a post, into the goal, the roof.
        let to = match n % 5 {
            0 => Vec3::new(w, 1.0 + 8.0 * r(1).abs(), 0.85 * l * r(2)),
            1 => Vec3::new(w - 3.0, 1.0 + 8.0 * r(1).abs(), l - 3.0 - 12.0 * r(2).abs()),
            2 => Vec3::new(g + r(1), 1.0, l),
            3 => Vec3::new(g * r(1), 1.0 + 5.0 * r(2).abs(), l + 9.0),
            _ => Vec3::new(40.0 * r(1), 36.0, 60.0 * r(2)),
        };
        let from = Vec3::new(to.x * 0.3, if n % 5 == 4 { 6.0 } else { 0.6 + 3.0 * r(3).abs() }, to.z - 60.0 * if to.z > 0.0 { 1.0 } else { -1.0 });
        let speed = 40.0 + 60.0 * r(4).abs();
        p.put(from.to_array(), (to - from).normalize().to_array(), speed);
        for t in 0..220 {
            p.tick(Keys { gas: true, boost: true, ..Default::default() });
            if !p.within(1.5) {
                out.push((n, t, speed, p.pitch.spot.local(p.motion().position)));
                break;
            }
        }
    }
    println!("{size:?}: {} of 160 got out: {out:?}", out.len());
    assert!(out.is_empty(), "{out:?}");
}

impl Pilot {
    /// `at` and `ahead` in the pitch.
    fn put(&mut self, at: [f32; 3], ahead: [f32; 3], speed: f32) {
        self.put_on(at, ahead, [0.0, 1.0, 0.0], speed);
    }

    fn put_on(&mut self, at: [f32; 3], ahead: [f32; 3], up: [f32; 3], speed: f32) {
        let ahead = Vec3::from_array(self.pitch.turned(ahead)).normalize();
        let left = Vec3::from_array(self.pitch.turned(up)).cross(ahead).normalize();
        let q = Quat::from_mat3(&glam::Mat3::from_cols(left, ahead.cross(left), ahead));
        self.sim.set_motion(&CarMotion { position: self.pitch.world(at), rotation: q.to_array(), velocity: (ahead * speed).to_array(), ..Default::default() }).unwrap();
    }

    fn within(&self, room: f32) -> bool {
        let at = self.pitch.spot.local(self.motion().position);
        let deep = if at[0].abs() < self.pitch.goal_width() * 0.5 + 1.0 { self.pitch.goal_depth() } else { 0.0 };
        // Not behind the round ways to the walls either.
        let round = self.pitch.face(at).is_none_or(|(gap, _)| gap > -room);
        round && at[0].abs() < self.pitch.width * 0.5 + room && at[2].abs() < self.pitch.length * 0.5 + deep + room && (-room..self.pitch.ceiling() + room).contains(&at[1])
    }
}
