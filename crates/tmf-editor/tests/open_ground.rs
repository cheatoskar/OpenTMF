//! Tracks on open ground in the original physics (`cpp/fv_patches/zworld-open-ground.patch`). Needs the game's packs:
//! `cargo test -p tmf-editor --features physics --test open_ground -- --ignored --nocapture`.
#![cfg(feature = "physics")]

use std::path::PathBuf;
use std::time::Instant;

use tmf_editor::challenge::{Block, Dir, Slot, flags};
use tmf_editor::mode_chunk::CHUNK;
use tmf_editor::map::Map;
use tmf_physics::ForeverSimulation;
use tmf_scene::{Ground, Input, InputAction, Mode, RenderLayer, SimSnapshot, Simulation};

const CELL: f32 = 32.0;
/// `EPlugSurfaceMaterialId` of grass.
const GRASS: u16 = 2;
/// Top of the plain ground.
const GROUND: f32 = 9.0;

fn packs() -> PathBuf {
    tmf_paths::find_packs(None).expect("packs")
}

/// Start line in `cell`, driving along `dir`; the finish stands in the next cell to the side.
fn field(mood: &str, size: u32, open: bool, cell: [u8; 2], dir: Dir) -> Map {
    let mut m = Map::new("Stadium", mood, "Field", "tmnf-rust");
    m.set_open_ground(size, Ground::Grass);
    if !open {
        m.challenge.set_mode_text(None).unwrap();
    }
    m.challenge.blocks.push(Block::new("StadiumRoadMainStartLine", [cell[0], 1, cell[1]], dir, flags::GROUND));
    m.challenge.blocks.push(Block::new("StadiumRoadMainFinishLine", [cell[0] - 1, 1, cell[1] - 1], dir, flags::GROUND));
    m
}

fn open(m: &Map, tag: &str) -> ForeverSimulation {
    let dir = std::env::temp_dir().join("tmf-open-ground");
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join(format!("{tag}.Challenge.Gbx"));
    std::fs::write(&p, m.challenge.write().unwrap()).unwrap();
    let t = Instant::now();
    let s = ForeverSimulation::open(&packs(), &p, Mode::Live).unwrap_or_else(|e| panic!("{tag}: {e}"));
    println!("{tag}: loaded in {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    s
}

/// Accelerates until `until` or for `seconds` of race time.
fn drive(sim: &mut ForeverSimulation, seconds: u64, until: impl Fn(&SimSnapshot) -> bool) -> SimSnapshot {
    sim.restart().unwrap();
    sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed: true }).unwrap();
    loop {
        let s = sim.step(1).unwrap();
        if until(&s) || s.race_time_ms >= seconds * 1000 {
            return s;
        }
    }
}

#[test]
#[ignore]
fn a_car_drives_onto_the_lawn_of_cell_50_50() {
    for size in [64, 128] {
        let mut sim = open(&field("Day", size, true, [50, 49], Dir::North), &format!("lawn-{size}"));
        let middle = 50.5 * CELL;
        let s = drive(&mut sim, 20, |s| s.car.position[2] >= middle);
        println!("{size}: {:?} at {} ms, ground {:?}", s.car.position, s.race_time_ms, sim.wheel_ground());
        assert_eq!([0, 2].map(|k| (s.car.position[k] / CELL).floor() as i32), [50, 50], "{:?}", s.car.position);
        // Brakes and stands.
        sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed: false }).unwrap();
        sim.push_input(Input::Switch { action: InputAction::Brake, pressed: true }).unwrap();
        while sim.snapshot().unwrap().car.signed_speed > 0.5 {
            sim.step(1).unwrap();
        }
        sim.push_input(Input::Switch { action: InputAction::Brake, pressed: false }).unwrap();
        let s = sim.step(200).unwrap();
        let ground = sim.wheel_ground().unwrap();
        println!("{size}: stands at {:?}, contact {:?}, ground {ground:?}", s.car.position, s.car.wheel_contact);
        assert!(s.car.wheel_contact == [true; 4] && ground.iter().all(|g| g.0 == GRASS), "{ground:?}");
        assert!((GROUND..GROUND + 1.0).contains(&s.car.position[1]) && s.car.signed_speed.abs() < 1.0, "{:?}", s.car);
    }
}

/// The stadium's border stands at z = 1024: without the mark in the track it stops the car, with it the car drives on.
#[test]
#[ignore]
fn nothing_of_the_stadium_is_left_to_hit() {
    let past = 34.0 * CELL;
    let z = |open_ground: bool| {
        let mut sim = open(&field("Day", 64, open_ground, [16, 28], Dir::North), &format!("border-{open_ground}"));
        drive(&mut sim, 15, |s| s.car.position[2] >= past).car
    };
    let (with, without) = (z(false), z(true));
    println!("stadium: {:?}, open: {:?}", with.position, without.position);
    assert!(with.position[2] < past - 1.0, "the stadium stops the car: {:?}", with.position);
    assert!(without.position[2] >= past && without.position[1] < GROUND + 1.0, "{:?}", without.position);
}

/// Picture: only the sky and the blocks are left, in every mood, and one cell of ground looks like any other.
#[test]
#[ignore]
fn only_the_sky_stays_around_the_ground() {
    for mood in ["Sunrise", "Day", "Sunset", "Night"] {
        let count = |open_ground: bool| {
            let sim = open(&field(mood, 32, open_ground, [16, 16], Dir::North), &format!("{mood}-{open_ground}"));
            let (scene, names) = (sim.render_scene().unwrap(), sim.instance_block_names().unwrap().unwrap());
            let nameless = scene.instances.iter().zip(&names).filter(|(_, n)| n.is_empty()).map(|(i, _)| i.layer == RenderLayer::Background);
            let (sky, other): (Vec<bool>, Vec<bool>) = nameless.partition(|b| *b);
            (sky.len(), other.len(), scene.instances.len() - sky.len() - other.len())
        };
        let (with, without) = (count(false), count(true));
        println!("{mood}: sky, stadium, blocks {with:?} -> {without:?}");
        assert!(with.0 > 0 && with.1 > 100 && without == (with.0, 0, with.2), "{mood}");
    }
}

/// Load time and size of the scene; run with `--release`.
#[test]
#[ignore]
fn cost_of_large_ground() {
    for size in [32, 64, 96, 128] {
        let sim = open(&field("Day", size, true, [size as u8 / 2, size as u8 / 2], Dir::North), &format!("cost-{size}"));
        let t = Instant::now();
        let scene = sim.render_scene().unwrap();
        let ms = t.elapsed().as_secs_f64() * 1e3;
        let triangles: usize = scene.meshes.iter().map(|m| m.indices.len() / 3).sum();
        println!("{size}: scene in {ms:.0} ms, {} instances, {} meshes, {triangles} triangles", scene.instances.len(), scene.meshes.len());
        let mut sim = sim;
        let t = Instant::now();
        drive(&mut sim, 10, |_| false);
        println!("{size}: {:.1} us per tick", t.elapsed().as_secs_f64() * 1e6 / 1000.0);
    }
}

/// How the Stadium car drives on each surface of the game: what the grounds of a large area were chosen from.
#[test]
#[ignore]
fn surfaces_side_by_side() {
    use tmf_physics::static_mesh::{StaticMesh, with_static_mesh};
    let track = field("Day", 32, true, [16, 16], Dir::North);
    println!("surface: km/h after 2, 5, 10 s | m to stop from there | 1.5 s of steering at 5 s: heading, km/h left, sideways m/s");
    for id in (0..=30u8).filter(|i| !matches!(i, 11 | 13 | 23..=28)) {
        let far = 7000.0;
        let mesh = StaticMesh {
            positions: vec![[-far, GROUND, -far], [far, GROUND, -far], [far, GROUND, far], [-far, GROUND, far]],
            triangles: vec![[0, 2, 1], [0, 3, 2]],
            surfaces: vec![id; 2],
            chunk_ends: vec![2],
            start_position: [0.0, GROUND + 0.5, -6000.0],
            start_axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        };
        let mut sim = with_static_mesh(&mesh, || Ok(open(&track, "surfaces"))).unwrap();
        let speed: Vec<f32> = [2, 5, 10].iter().map(|t| drive(&mut sim, *t, |_| false).car.signed_speed * 3.6).collect();
        let at = sim.snapshot().unwrap().car.position;
        sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed: false }).unwrap();
        sim.push_input(Input::Switch { action: InputAction::Brake, pressed: true }).unwrap();
        let mut s = sim.step(1).unwrap();
        for _ in 0..3000 {
            if s.car.signed_speed < 1.0 {
                break;
            }
            s = sim.step(1).unwrap();
        }
        let stop = s.car.position[2] - at[2];
        drive(&mut sim, 5, |_| false);
        sim.push_input(Input::Switch { action: InputAction::SteerLeft, pressed: true }).unwrap();
        let s = sim.step(150).unwrap();
        let ahead = tmf_physics::quat_rotate(s.car.rotation, [0.0, 0.0, 1.0]);
        let v = s.car.linear_velocity;
        let side = v[0] * ahead[2] - v[2] * ahead[0];
        let (heading, left) = (ahead[0].atan2(ahead[2]).to_degrees(), (v[0] * v[0] + v[2] * v[2]).sqrt() * 3.6);
        println!("{id:2}: {:4.0} {:4.0} {:4.0} | {stop:5.0} | {heading:4.0} {left:4.0} {side:5.1}", speed[0], speed[1], speed[2]);
    }
}

/// Which blocks bring grass of their own to be driven on, and how high it lies.
#[test]
#[ignore]
fn blocks_with_grass() {
    let set = tmf_pak::PackSet::open(packs()).unwrap();
    let cat = tmf_editor::BlockCatalog::load(&set, Some("Stadium")).unwrap();
    for b in cat.blocks.values() {
        for ground in [true, false] {
            if b.units(ground).is_empty() {
                continue;
            }
            let mut m = Map::new("Stadium", "Day", "Grass", "tmnf-rust");
            m.set_open_ground(32, Ground::Grass);
            let mut start = |x: u8, name: &str, y: u8, f: u32| m.challenge.blocks.push(Block::new(name, [x, y, 16], Dir::North, f));
            start(2, "StadiumRoadMainStartLine", 1, flags::GROUND);
            start(16, &b.name, if ground { 1 } else { 5 }, if ground { flags::GROUND } else { 0 });
            let dir = std::env::temp_dir().join("tmf-open-ground");
            std::fs::create_dir_all(&dir).unwrap();
            let p = dir.join("grass.Challenge.Gbx");
            std::fs::write(&p, m.challenge.write().unwrap()).unwrap();
            let Ok(sim) = ForeverSimulation::open(&packs(), &p, Mode::Live) else {
                println!("{} {ground}: does not load", b.name);
                continue;
            };
            let size = b.size(ground);
            let within = |v: f32, n: i32| (15.9 * CELL..(16.1 + n as f32) * CELL).contains(&v);
            let (mut area, mut heights) = (0.0, std::collections::BTreeSet::new());
            for t in sim.collision_triangles().unwrap().iter().filter(|t| t.surface == u32::from(GRASS)) {
                let [a, b, c] = t.corners;
                if t.corners.iter().all(|v| within(v[0], size[0].max(size[2])) && within(v[2], size[0].max(size[2]))) {
                    let (e, f) = ([0, 1, 2].map(|k| b[k] - a[k]), [0, 1, 2].map(|k| c[k] - a[k]));
                    let up = e[2] * f[0] - e[0] * f[2];
                    area += up.abs() * 0.5;
                    heights.extend(t.corners.iter().map(|v| (v[1] * 10.0).round() as i32));
                }
            }
            println!("{} {}: {:.2} cells of grass over {size:?}, heights {:?}", b.name, if ground { "ground" } else { "air" }, area / CELL / CELL, heights.iter().take(6).map(|h| *h as f32 / 10.0).collect::<Vec<_>>());
        }
    }
}

/// `EPlugSurfaceMaterialId` a ground is driven on.
fn surface(g: Ground) -> u32 {
    match g {
        Ground::Grass => 2,
        Ground::Asphalt => 16,
        Ground::Sand => 5,
        Ground::Moon => 21,
    }
}

/// The physics and `mode_chunk` read the same out of every line, and only the lawn changes.
#[test]
#[ignore]
fn the_physics_lays_the_ground_of_the_text() {
    if !tmf_physics::knows_grounds() {
        panic!("needs fv_shim from ABI 17");
    }
    let track = |text: &str| {
        let mut m = field("Day", 32, true, [16, 16], Dir::North);
        m.challenge.set_mode_text(Some(text)).unwrap();
        for (i, name) in ["StadiumRoadMain", "StadiumPlatformRoad", "StadiumRoadDirtHighGTCurve3", "StadiumGrass", "StadiumPool", "StadiumDirt"].iter().enumerate() {
            m.challenge.blocks.push(Block::new(name, [4 + 4 * i as u8, 1, 24], Dir::North, flags::GROUND));
        }
        m
    };
    let faces = |m: &Map| open(m, "ground").collision_triangles().unwrap().iter().map(|t| (t.corners, t.surface)).collect::<Vec<_>>();
    let (lawn, stadium) = (faces(&track("opentmf-mode 1\nground open")), faces(&track("opentmf-mode 1\n")));
    assert!(stadium.len() > lawn.len() && lawn.iter().filter(|t| t.1 == 2).count() > 100);
    let long = |n: usize| format!("ground open moon\n#{}", "x".repeat(n));
    let more = [(long(200 * 1024), Some(Ground::Moon)), (long(256 * 1024 - 40), Some(Ground::Moon))];
    for (line, ground) in tmf_editor::mode_chunk::GROUND_LINES.iter().map(|(l, g)| (l.to_string(), *g)).chain(more) {
        let m = track(&format!("opentmf-mode 1\n{line}"));
        let now = faces(&m);
        let name = line.chars().take(60).collect::<String>();
        assert_eq!(m.challenge.open_ground().then(|| m.challenge.ground()), ground, "{name:?}");
        if line.starts_with("ground open moon\n") {
            // A second text behind the first one.
            let mut twice = track("opentmf-mode 1\nground open moon");
            let at = twice.challenge.order.iter().position(|s| matches!(s, Slot::Raw { id: CHUNK, .. })).unwrap();
            twice.challenge.order.insert(at + 1, Slot::Raw { id: CHUNK, data: b"opentmf-mode 1\nground open sand".to_vec() });
            assert!(faces(&twice) == now);
        }
        let Some(g) = ground else {
            assert!(now == stadium, "{name:?} is an ordinary track");
            continue;
        };
        let wanted: Vec<_> = lawn.iter().map(|&(c, s)| (c, if s == 2 { surface(g) } else { s })).collect();
        assert!(now == wanted, "{name:?}: only the grass is another surface");
    }
}

/// The same inputs give the same race, and on a road it is the race of the lawn to the last bit.
#[test]
#[ignore]
fn races_on_other_grounds() {
    let run = |g: Ground, on_road: bool| {
        let mut m = field("Day", 32, true, [16, 4], Dir::North);
        m.challenge.set_mode_text(Some(&tmf_editor::map::open_ground_text(g))).unwrap();
        if on_road {
            m.challenge.blocks.extend((5..28).map(|z| Block::new("StadiumRoadMain", [16, 1, z], Dir::North, flags::GROUND | 3)));
        }
        let mut sim = open(&m, &format!("race-{}-{on_road}", g.name()));
        sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed: true }).unwrap();
        let mut way = Vec::new();
        for t in 0..900 {
            if t == 500 && !on_road {
                sim.push_input(Input::Switch { action: InputAction::SteerLeft, pressed: true }).unwrap();
            }
            let c = sim.step(1).unwrap().car;
            way.push((c.position.map(f32::to_bits), c.rotation.map(f32::to_bits), c.linear_velocity.map(f32::to_bits)));
        }
        println!("{g:?} road {on_road}: {:.1?} m, {:.0} km/h, ground {:?}", sim.snapshot().unwrap().car.position, sim.snapshot().unwrap().car.signed_speed * 3.6, sim.wheel_ground().unwrap()[0].0);
        way
    };
    let (lawn, road) = (run(Ground::Grass, false), run(Ground::Grass, true));
    for g in [Ground::Asphalt, Ground::Sand, Ground::Moon] {
        let way = run(g, false);
        assert!(way == run(g, false), "{g:?} twice");
        assert!(way != lawn, "{g:?} drives like the lawn");
        assert!(run(g, true) == road, "{g:?}: the road is the same");
    }
}

/// A run over the ground to the finish, written as a replay, drives the same way again, and only on its own ground.
#[test]
#[ignore]
fn a_replay_carries_its_ground() {
    use tmf_replay::{Player, ReplayStore, RunRecorder};
    let dir = std::env::temp_dir().join("tmf-open-ground");
    let mut times = Vec::new();
    for g in Ground::ALL {
        let mut m = Map::new("Stadium", "Day", "Field", "tmnf-rust");
        m.set_open_ground(32, g);
        for (name, z) in [("StadiumRoadMainStartLine", 4), ("StadiumRoadMainFinishLine", 14)] {
            m.challenge.blocks.push(Block::new(name, [16, 1, z], Dir::North, flags::GROUND));
        }
        let mut sim = open(&m, &format!("finish-{}", g.name()));
        let track = dir.join(format!("finish-{}.Challenge.Gbx", g.name()));
        let mut rec = RunRecorder::new(ReplayStore::new(dir.join("replays")), Player::default(), &track).unwrap();
        rec.set_autosave(false);
        rec.observe_sim(&sim.snapshot().unwrap(), &sim);
        let mut end = sim.snapshot().unwrap();
        let mut held = [false; 3];
        for t in 0..4000 {
            // Out to the left first, then back to the middle of the gate; left is +x here.
            let middle = if t < 250 { 531.0 } else { 528.0 };
            let missing = (middle - end.car.position[0]) * 0.8 - end.car.linear_velocity[0];
            let gas = end.car.signed_speed < 22.0;
            for (i, (action, press)) in [(InputAction::SteerLeft, missing > 0.5), (InputAction::SteerRight, missing < -0.5), (InputAction::Accelerate, gas)].into_iter().enumerate() {
                if held[i] != press {
                    held[i] = press;
                    sim.push_input(Input::Switch { action, pressed: press }).unwrap();
                }
            }
            end = sim.step(1).unwrap();
            rec.observe_sim(&end, &sim);
            if end.race_completed {
                break;
            }
        }
        let run = rec.finish(&sim).unwrap().unwrap_or_else(|| panic!("{g:?}: no finish, car at {:?}", end.car.position));
        assert_eq!(tmf_editor::mode_chunk::ground(&run.replay).unwrap(), g);
        let file = dir.join(format!("finish-{}.Replay.Gbx", g.name()));
        std::fs::write(&file, &run.replay).unwrap();
        let mut back = ForeverSimulation::open(&packs(), &file, Mode::Replay).unwrap();
        let mut now = back.snapshot().unwrap();
        while !now.race_completed && back.remaining_ticks() > 0 {
            now = back.step(1).unwrap();
        }
        println!("{g:?}: {} ms, again {:?} ms, {}", run.finish_ms, now.finish_time_ms, file.display());
        assert_eq!(now.finish_time_ms, Some(run.finish_ms), "{g:?}");
        assert!(back.raw_state().car == sim.raw_state().car, "{g:?}: the same state at the finish");
        times.push(run.finish_ms);
    }
    times.dedup();
    assert_eq!(times.len(), Ground::ALL.len(), "every ground has its own time");
}
