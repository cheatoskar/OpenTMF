//! The built-in circuit, and with `TMF_TRACK3D_FILE` a track of the player's, under the real physics (`--features fv`;
//! skipped without the game's packs).

use tmf_physics::ForeverSimulation;
use tmf_physics::static_mesh::{StaticMesh, with_static_mesh};
use tmf_scene::{CarMotion, Input, InputAction, Mode, SimSnapshot, Simulation};
use tmf_place::World;
use tmf_track3d::circuit;
use tmf_track3d::grid::{Placed, Surroundings, places};
use tmf_track3d::sim::{DROP_M, Track3dSim};
use tmf_track3d::{Track, glam::Vec3, surface::Surface};

fn open() -> Option<Track3dSim> {
    open_with_track().map(|(s, _)| s)
}

fn open_with_track() -> Option<(Track3dSim, std::sync::Arc<Track>)> {
    let (model, mut settings) = circuit::build();
    settings.laps = 1;
    let track = Track::build(&model, settings).unwrap();
    Some((open_track(&track)?, track))
}

fn open_track(track: &std::sync::Arc<Track>) -> Option<Track3dSim> {
    let packs = tmf_paths::find_packs(None)?;
    let carrier = tmf_paths::resolve_ci(
        &tmf_paths::game_dir_of(&packs),
        "GameData/Tracks/Campaigns/Nations/White/A01-Race.Challenge.Gbx",
    )?;
    let c = &track.collision;
    let mesh = StaticMesh {
        positions: c.positions.clone(),
        triangles: c.triangles.clone(),
        surfaces: c.surfaces.clone(),
        chunk_ends: c.chunk_ends.clone(),
        start_position: track.course.start.above(DROP_M),
        start_axes: track.course.start.axes(),
    };
    let sim = with_static_mesh(&mesh, || ForeverSimulation::open(&packs, &carrier, Mode::Live)).unwrap();
    Some(Track3dSim::new(Box::new(sim), track.clone()).unwrap())
}

/// Metres per second for the bend that starts within the braking distance.
fn wanted_speed(line: &[Vec3], at: usize) -> f32 {
    let n = line.len();
    let forward = |i: usize| (line[(i + 1) % n] - line[i]).normalize_or(Vec3::Z);
    (0..40)
        .map(|k| {
            let (a, b) = ((at + k) % n, (at + k + 3) % n);
            let turn = forward(a).dot(forward(b)).clamp(-1.0, 1.0).acos();
            let radius = line[a].distance(line[b]) / turn.max(1e-3);
            // Sideways 10 m/s², braking 8 m/s².
            (10.0 * radius + 2.0 * 8.0 * k as f32 * 3.0).sqrt()
        })
        .fold(50.0, f32::min)
}

/// Follows a closed line with a point every three metres until `done`; the error says where it ended.
fn follow(sim: &mut dyn Simulation, line: &[Vec3], ticks: usize, mut done: impl FnMut(&SimSnapshot, f32) -> Result<bool, String>) -> Result<SimSnapshot, String> {
    let (mut gas, mut brake) = (false, false);
    let mut last = sim.snapshot().unwrap();
    for _ in 0..ticks {
        let p = Vec3::from_array(last.car.position);
        let (at, near) = line.iter().enumerate().map(|(i, s)| (i, s.distance(p))).min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        let v = last.car.signed_speed;
        let ahead = line[(at + 3 + (v * 0.12) as usize) % line.len()] - p;
        let q = tmf_track3d::glam::Quat::from_array(last.car.rotation);
        let local = q.inverse() * ahead;
        // Local +X is left, steering to the right is positive.
        let steer = (-local.x.atan2(local.z) * 2.5).clamp(-1.0, 1.0);
        sim.push_input(Input::Steer(steer)).unwrap();
        let want = wanted_speed(line, at);
        for (action, on, held) in [(InputAction::Accelerate, v < want, &mut gas), (InputAction::Brake, v > want + 3.0, &mut brake)] {
            if on != *held {
                sim.push_input(Input::Switch { action, pressed: on }).unwrap();
                *held = on;
            }
        }
        last = sim.step(1).unwrap();
        if done(&last, near)? {
            return Ok(last);
        }
    }
    Err(format!("stopped at {:?} after {} ms with {} checkpoints", last.car.position, last.race_time_ms, last.checkpoints_collected))
}

#[test]
fn the_car_stands_on_the_start_and_drives_a_lap() {
    let Some(mut sim) = open() else {
        eprintln!("SKIPPED: game data missing");
        return;
    };
    let (line, _) = circuit::centre_line();
    let start = sim.snapshot().unwrap().car;
    let settled = sim.step(200).unwrap().car;
    let drift = Vec3::from_array(settled.position).distance(Vec3::from_array(start.position));
    println!("start height {} m, after 2 s {} m, moved {drift} m", start.position[1], settled.position[1]);
    assert!(drift < 1.0 && settled.linear_velocity.iter().all(|v| v.abs() < 0.2), "{settled:?}");
    assert!(settled.position[1] > 2.0 && settled.position[1] < 2.6, "stands on the road");

    let line: Vec<Vec3> = line.iter().map(|s| s.at).collect();
    let mut top = 0.0f32;
    let last = follow(&mut sim, &line, 30_000, |s, near| {
        top = top.max(s.car.signed_speed);
        if near < circuit::WALL_AT + 1.0 { Ok(s.race_completed) } else { Err(format!("left the circuit at {:?}", s.car.position)) }
    })
    .unwrap();
    println!("lap {:?} ms, {} checkpoints, top speed {top} m/s", last.finish_time_ms, last.checkpoints_collected);
    assert_eq!(last.checkpoints_collected, last.checkpoints_total);
}

#[test]
fn a_restart_gives_the_same_run() {
    let Some(mut sim) = open() else { return };
    let run = |sim: &mut Track3dSim| {
        sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed: true }).unwrap();
        sim.step(300).unwrap();
        sim.push_input(Input::Steer(0.6)).unwrap();
        sim.step(500).unwrap().car
    };
    let a = run(&mut sim);
    sim.restart().unwrap();
    let b = run(&mut sim);
    assert_eq!(a, b);
}

/// The car comes to rest where it was put, races from tick 0 and drives off. Without the brake, which is the reverse gear
/// here: in half a second it took a car three metres back, over the edge behind a short start block.
fn settles(sim: Box<dyn Simulation>, own: &CarMotion) -> Result<(), String> {
    let (mut sim, error) = Placed::put(sim, *own);
    if let Some(e) = error {
        return Err(e.to_string());
    }
    let s = sim.snapshot().unwrap();
    if s.tick != 0 || s.race_time_ms != 0 || s.car.position != own.position {
        return Err(format!("put to {:?} in tick {}", s.car.position, s.tick));
    }
    let early = sim.step(50).unwrap();
    let up = tmf_track3d::glam::Quat::from_array(early.car.rotation) * Vec3::Y;
    let fell = own.position[1] - early.car.position[1];
    let wheels = early.car.wheel_contact.iter().filter(|c| **c).count();
    if fell.abs() > 0.8 || wheels < 4 || up.y < 0.8 {
        return Err(format!("fell {fell} m, {wheels} wheels on the ground, up {up}"));
    }
    if early.race_time_ms != 500 {
        return Err(format!("race time {} ms", early.race_time_ms));
    }
    sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed: true }).unwrap();
    let s = sim.step(100).unwrap();
    let ahead = tmf_track3d::glam::Quat::from_array(own.rotation) * Vec3::Z;
    let way = (Vec3::from_array(s.car.position) - Vec3::from_array(early.car.position)).dot(ahead);
    if way < 3.0 {
        return Err(format!("{way} m in the first second on the gas"));
    }
    Ok(())
}

#[test]
fn twelve_cars_stand_on_the_grid_of_the_circuit() {
    let Some((_, track)) = open_with_track() else { return };
    for (k, own) in track.start_places(12).unwrap().iter().enumerate() {
        settles(Box::new(open().unwrap()), own).unwrap_or_else(|e| panic!("place {k}: {e}"));
    }
}

/// `x z` per line, the middle of the road once around; a point every three metres on a smooth line through them.
fn way(text: &str, world: &World) -> Vec<Vec3> {
    let point = |l: &str| {
        let mut v = l.split_whitespace().map(|w| w.parse::<f32>().unwrap());
        Vec3::new(v.next().unwrap(), 0.0, v.next().unwrap())
    };
    let at: Vec<Vec3> = text.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()).map(point).collect();
    let n = at.len();
    let mut out: Vec<Vec3> = Vec::new();
    for i in 0..n {
        let [a, b, c, d] = [0, 1, 2, 3].map(|k| at[(i + k) % n]);
        for k in 0..200 {
            let t = k as f32 / 200.0;
            let p = 0.5 * (2.0 * b + (c - a) * t + (2.0 * a - 5.0 * b + 4.0 * c - d) * t * t + (3.0 * b - a - 3.0 * c + d) * t * t * t);
            if out.last().is_none_or(|l| l.distance(p) >= 3.0) {
                out.push(p);
            }
        }
    }
    let ground = |p: &Vec3| world.ground(*p, 500.0, 1000.0).unwrap_or_else(|| panic!("no road at {p}")).point;
    out.iter().map(ground).collect()
}

/// A track of the player's: `TMF_TRACK3D_FILE` names its `.track3d`, next to it lie the model and `<name>.weg.txt` with
/// the middle of the road.
#[test]
fn a_track_from_a_file_can_be_raced() {
    let Some(file) = std::env::var_os("TMF_TRACK3D_FILE").map(std::path::PathBuf::from) else {
        eprintln!("SKIPPED: no TMF_TRACK3D_FILE");
        return;
    };
    let track = Track::load(&file, None).unwrap();
    let c = &track.collision;
    let corner = |i: u32| Vec3::from_array(c.positions[i as usize]);
    let world = World::new(c.triangles.iter().zip(&c.surfaces).map(|(t, s)| (t.map(corner), u32::from(*s))));
    println!("{}: {} faces, {} warnings {:?}", track.settings.name, c.triangles.len(), track.warnings.len(), track.warnings);
    let road = |p: Vec3, who: &str| {
        let g = world.ground(p, 0.5, 2.0).unwrap_or_else(|| panic!("{who}: nothing under {p}"));
        assert_eq!(Surface(g.tag as u8).name(), "asphalt", "{who} at {p}");
        g.point.y
    };
    for (i, k) in track.settings.checkpoints.iter().chain([&track.settings.finish]).enumerate() {
        road(Vec3::from_array(k.place.ground), &format!("gate {i}"));
    }
    let mut plan = tmf_place::Plan::default();
    plan.add_course(&track.settings.modes).unwrap();
    for p in tmf_place::check(&world, &plan, tmf_place::Wants { lines: false, laps: 1, cars: 12 }) {
        println!("check: {}", p.text);
        assert!(!p.stops, "{}", p.text);
    }

    let line = way(&std::fs::read_to_string(file.with_extension("weg.txt")).unwrap(), &world);
    let places = track.start_places(12).unwrap();
    let mut bad = Vec::new();
    for (k, own) in places.iter().enumerate() {
        let p = Vec3::from_array(own.position);
        let gap = p.y - road(p, &format!("place {}", k + 1));
        let Some(sim) = open_track(&track) else {
            eprintln!("SKIPPED: game data missing");
            return;
        };
        if let Err(e) = settles(Box::new(sim), own) {
            bad.push(format!("place {}: {e}", k + 1));
            continue;
        }
        let (mut sim, error) = Placed::put(Box::new(open_track(&track).unwrap()), *own);
        assert!(error.is_none());
        match follow(sim.as_mut(), &line, 6_000, |s, _| on_ground(&world, s).map(|()| s.checkpoints_collected > 0)) {
            Ok(s) => println!("place {}: {gap:.2} m over the road, first checkpoint after {} ms", k + 1, s.race_time_ms),
            Err(e) => bad.push(format!("place {}: {e}", k + 1)),
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));

    let mut sim = open_track(&track).unwrap();
    let (mut top, mut wide, mut off, mut n) = (0.0f32, 0.0f32, 0u32, 0u32);
    let end = follow(&mut sim, &line, 60_000, |s, near| {
        (top, wide, n) = (top.max(s.car.signed_speed), wide.max(near), n + 1);
        let p = Vec3::from_array(s.car.position);
        off += u32::from(world.ground(p, 0.5, 20.0).is_none_or(|g| g.tag != u32::from(Surface::ASPHALT.0)));
        on_ground(&world, s).map(|()| s.race_completed)
    })
    .unwrap();
    println!(
        "{} laps in {:?} ms, {} of {} checkpoints, top speed {top:.1} m/s, at most {wide:.1} m from the middle, {:.1} % beside the asphalt",
        track.settings.laps,
        end.finish_time_ms,
        end.checkpoints_collected,
        end.checkpoints_total,
        100.0 * off as f32 / n as f32
    );
    // Collected ones count over all laps, the total is that of one lap.
    assert_eq!(end.checkpoints_collected, end.checkpoints_total * track.settings.laps);
}

/// The car has something under it and is upright.
fn on_ground(world: &World, s: &SimSnapshot) -> Result<(), String> {
    let p = Vec3::from_array(s.car.position);
    let up = tmf_track3d::glam::Quat::from_array(s.car.rotation) * Vec3::Y;
    if world.ray(p + Vec3::Y * 0.5, Vec3::NEG_Y, 20.0).is_none() {
        return Err(format!("fell through or off at {p}, {} ms", s.race_time_ms));
    }
    if up.y < 0.3 { Err(format!("rolled over at {p}, {} ms", s.race_time_ms)) } else { Ok(()) }
}

/// Start places of the game's own tracks, per start block. Long: `-- --ignored --nocapture`; `TMF_GRID_TRACKS` limits the
/// number of tracks, each start block is driven at most twice.
#[test]
#[ignore]
fn start_blocks_of_the_campaigns() {
    let (Some(packs), Some(dir)) = (tmf_paths::find_packs(None), tmf_paths::campaigns_dir()) else { return };
    let limit = std::env::var("TMF_GRID_TRACKS").ok().and_then(|v| v.parse().ok()).unwrap_or(usize::MAX);
    let (mut open, mut files) = (vec![dir], Vec::new());
    while let Some(d) = open.pop() {
        for p in std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()) {
            if p.is_dir() {
                open.push(p);
            } else if p.to_string_lossy().to_lowercase().ends_with(".challenge.gbx") {
                files.push(p);
            }
        }
    }
    files.sort();
    let mut seen = std::collections::BTreeMap::<String, usize>::new();
    let mut bad = Vec::new();
    for f in files.iter().take(limit) {
        let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let Ok(sim) = ForeverSimulation::open(&packs, f, Mode::Live) else {
            println!("{name}: not opened");
            continue;
        };
        let car = sim.snapshot().unwrap().car;
        let start = CarMotion { position: car.position, rotation: car.rotation, ..Default::default() };
        let scene = sim.render_scene().unwrap();
        let blocks = sim.instance_block_names().unwrap().unwrap_or_default();
        let at = Vec3::from_array(start.position);
        let block = scene
            .instances
            .iter()
            .zip(&blocks)
            .filter(|(_, b)| b.contains("Start"))
            .min_by(|(a, _), (b, _)| {
                let far = |i: &tmf_scene::Instance| Vec3::from_slice(&i.transform[3][..3]).distance(at);
                far(a).total_cmp(&far(b))
            })
            .map_or("?".to_string(), |(_, b)| b.clone());
        let times = seen.entry(block.clone()).or_default();
        *times += 1;
        if *times > 2 {
            continue;
        }
        let around = Surroundings::of_scene(&scene, start.position);
        for count in [2, 3, 4] {
            match places(&around, &start, count) {
                None => println!("{block} ({name}): no room for {count}"),
                Some(p) => {
                    println!("{block} ({name}): {count} places, last {:.1} m away", Vec3::from_array(p[count - 1].position).distance(at));
                    for own in &p {
                        let sim = ForeverSimulation::open(&packs, f, Mode::Live).unwrap();
                        if let Err(e) = settles(Box::new(sim), own) {
                            bad.push(format!("{block} ({name}), {count} cars, {:?}: {e}", own.position));
                        }
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
