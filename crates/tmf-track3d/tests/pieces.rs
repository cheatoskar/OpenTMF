//! Own blocks on real tracks under the real physics (`--features fv`; needs the game's packs and fv_shim from ABI 16).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use tmf_editor::{Challenge, challenge::Dir, challenge::flags};
use tmf_physics::ForeverSimulation;
use tmf_scene::{Input, InputAction, Mode, Simulation};
use tmf_track3d::glam::{Quat, Vec3};
use tmf_track3d::glb_write::write;
use tmf_track3d::model::{Model, ModelMaterial, Part};
use tmf_track3d::pieces::{GameBlock, Ground, ModelFile, Piece, Pieces, Pose, from_angles, pack, physics};
use tmf_track3d::surface::Surface;

/// A box, or with `wedge` a ramp that rises along +Z.
fn solid(name: &str, size: [f32; 3], wedge: bool) -> Arc<ModelFile> {
    let at = |k: usize| std::array::from_fn(|i| if k >> i & 1 == 0 { 0.0 } else { size[i] });
    let quads: [[u32; 4]; 6] = [[0, 4, 6, 2], [1, 3, 7, 5], [0, 1, 5, 4], [2, 6, 7, 3], [0, 2, 3, 1], [4, 5, 7, 6]];
    let mut positions: Vec<[f32; 3]> = (0..8).map(at).collect();
    if wedge {
        (positions[2][1], positions[3][1]) = (0.0, 0.0);
    }
    let triangles = quads.iter().flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).collect();
    let part = Part { positions, triangles, ..Default::default() };
    let model = Model { materials: vec![ModelMaterial::named(name)], parts: vec![part], ..Default::default() };
    Arc::new(ModelFile::new(name, write(&model).unwrap()).unwrap())
}

/// A straight road along +Z on the ground, with these own blocks.
fn track(name: &str, pieces: Option<&Pieces>) -> PathBuf {
    track_without(name, pieces, None)
}

/// `gap`: the road has no block in this row.
fn track_without(name: &str, pieces: Option<&Pieces>, gap: Option<u8>) -> PathBuf {
    let mut m = tmf_editor::Map::new("Stadium", "Day", name, "tmnf-rust");
    let block = |n: &str, z: u8| tmf_editor::Block::new(n, [16, 1, z], Dir::North, flags::GROUND | if n.ends_with("Line") { 0 } else { 3 });
    m.challenge.blocks.push(block("StadiumRoadMainStartLine", 4));
    m.challenge.blocks.extend((5..15).filter(|z| Some(*z) != gap).map(|z| block("StadiumRoadMain", z)));
    m.challenge.blocks.push(block("StadiumRoadMainFinishLine", 15));
    let data = pieces.and_then(|p| pack::write(p).unwrap());
    m.challenge.set_pieces(data).unwrap();
    let bytes = m.challenge.write().unwrap();
    assert_eq!(Challenge::parse(&bytes).unwrap().pieces().unwrap().is_some(), pieces.is_some());
    let path = std::env::temp_dir().join(format!("tmf-pieces-{}-{name}.Challenge.Gbx", std::process::id()));
    std::fs::write(&path, bytes).unwrap();
    path
}

fn open(path: &PathBuf) -> ForeverSimulation {
    physics::install();
    let packs = tmf_paths::find_packs(None).expect("packs");
    ForeverSimulation::open(&packs, path, Mode::Live).unwrap()
}

/// Full throttle; position and ground under the first wheel of every tick.
fn drive(sim: &mut ForeverSimulation, ticks: usize) -> Vec<(Vec3, u16)> {
    sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed: true }).unwrap();
    (0..ticks)
        .map(|_| {
            let s = sim.step(1).unwrap();
            (Vec3::from_array(s.car.position), sim.wheel_ground().unwrap()[0].0)
        })
        .collect()
}

fn one(model: Arc<ModelFile>, position: Vec3, rotation: Quat, ground: Ground) -> Pieces {
    Pieces { models: vec![model], list: vec![Piece { model: 0, pose: Pose { position, rotation, scale: 1.0 }, ground }] }
}

const ROAD_Y: f32 = 9.2;

#[test]
#[ignore = "needs the game's packs"]
fn a_car_drives_over_a_ramp_and_against_a_block() {
    let plain = drive(&mut open(&track("plain", None)), 900);
    let far = |w: &[(Vec3, u16)]| w.iter().map(|p| p.0.z).fold(f32::MIN, f32::max);
    let high = |w: &[(Vec3, u16)]| w.iter().map(|p| p.0.y).fold(f32::MIN, f32::max);
    println!("plain: start {:?}, {:.1} m far, {:.2} m high", plain[0].0, far(&plain), high(&plain));
    let x = plain[0].0.x;

    // The block has no slope of its own; the ramp comes from tilting it.
    let slab = solid("metal", [12.0, 1.0, 30.0], false);
    let ramp = one(slab, Vec3::new(x, ROAD_Y + 1.2, 260.0), from_angles([0.0, -12.0, 0.0]), Ground::Named);
    let over = drive(&mut open(&track("ramp", Some(&ramp))), 900);
    println!("ramp: {:.1} m far, {:.2} m high", far(&over), high(&over));
    assert!(high(&over) > high(&plain) + 3.0, "carried up by the tilted slab");
    assert!(over.iter().any(|p| p.1 == u16::from(Surface(4).0)), "metal under the wheel");
    assert!(plain.iter().all(|p| p.1 != u16::from(Surface(4).0)));

    // The same slab as decoration changes nothing at all.
    let mut ghost = ramp.clone();
    ghost.list[0].ground = Ground::Scenery;
    assert_eq!(drive(&mut open(&track("ghost", Some(&ghost))), 900), plain, "bit for bit");

    // Another ground.
    let mut dirt = ramp.clone();
    dirt.list[0].ground = Ground::All(Surface::DIRT);
    let w = drive(&mut open(&track("dirt", Some(&dirt))), 900);
    assert!(w.iter().any(|p| p.1 == u16::from(Surface::DIRT.0)) && w.iter().all(|p| p.1 != 4));

    // A wall across the road; its face is at 300 - 1.
    let wall = one(solid("wall", [40.0, 8.0, 2.0], false), Vec3::new(x, ROAD_Y - 0.5, 300.0), Quat::IDENTITY, Ground::Named);
    let against = drive(&mut open(&track("wall", Some(&wall))), 900);
    println!("wall: {:.2} m far", far(&against));
    assert!((294.0..299.0).contains(&far(&against)) && far(&plain) > 320.0, "{}", far(&against));
    let mut turned = wall.clone();
    // Along the road and beside the car.
    turned.list[0].pose = Pose { position: Vec3::new(x + 6.0, ROAD_Y - 0.5, 300.0), rotation: from_angles([90.0, 0.0, 0.0]), scale: 1.0 };
    let beside = drive(&mut open(&track("beside", Some(&turned))), 900);
    assert!(far(&beside) > 320.0, "it stands elsewhere");
}

/// A block of the game beside its raster is the block: put exactly into the gap of a road, the car drives as on the road.
#[test]
#[ignore = "needs the game's packs"]
fn a_block_of_the_game_stands_freely() {
    let road = |ground| Arc::new(ModelFile::of_block(&GameBlock { environment: "Stadium".into(), name: "StadiumRoadMain".into(), variant: 3, ground }));
    let whole = open(&track("whole", None));
    let whole_scene = whole.render_scene().unwrap();
    let on_road = drive(&mut { whole }, 900);
    let gap = drive(&mut open(&track_without("gap", None, Some(9))), 900);
    let p = one(road(true), Vec3::new(16.5 * 32.0, 8.0, 9.5 * 32.0), Quat::IDENTITY, Ground::Named);
    assert!(pack::write(&p).unwrap().unwrap().len() < 200, "only the name is in the track");
    let t = Instant::now();
    let filled = open(&track_without("filled", Some(&p), Some(9)));
    println!("track with a free block of the game: {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    let scene = filled.render_scene().unwrap();
    println!("{} instances with the road, {} with the free block", whole_scene.instances.len(), scene.instances.len());
    let on_free = drive(&mut { filled }, 900);
    let off = |w: &[(Vec3, u16)]| w.iter().zip(&on_road).map(|(a, b)| a.0.distance(b.0)).fold(0.0, f32::max);
    println!("off the way on the road: gap {:.3} m, free block {:.3} m", off(&gap), off(&on_free));
    assert!(off(&on_free) < 0.3 && off(&gap) > 1.0);
    assert!(on_free.iter().zip(&on_road).filter(|(a, b)| a.1 != b.1).count() < 10, "the same ground under the wheel");

    // Tilted and out of every cell it is a ramp.
    let ramp = one(road(false), Vec3::new(16.5 * 32.0 + 3.0, 10.0, 270.0), from_angles([10.0, -14.0, 0.0]), Ground::Named);
    let w = drive(&mut open(&track("tilted", Some(&ramp))), 900);
    let high = |w: &[(Vec3, u16)]| w.iter().map(|p| p.0.y).fold(f32::MIN, f32::max);
    println!("tilted: {:.2} m high, road {:.2}", high(&w), high(&on_road));
    assert!(high(&w) > high(&on_road) + 2.0);

    let unknown = one(Arc::new(ModelFile::of_block(&GameBlock { environment: "Stadium".into(), name: "NoSuchBlock".into(), variant: 0, ground: true })), Vec3::ZERO, Quat::IDENTITY, Ground::Named);
    let file = track("unknown", Some(&unknown));
    assert!(ForeverSimulation::open(&tmf_paths::find_packs(None).expect("packs"), &file, Mode::Live).is_err());
}

/// Some blocks of every environment, and names and variants nobody has.
#[test]
#[ignore = "needs the game's packs"]
fn blocks_of_every_environment_are_read() {
    use tmf_track3d::pieces::probe;
    let packs = tmf_paths::find_packs(None).expect("packs");
    probe::set_packs(&packs);
    let set = tmf_pak::PackSet::open(&packs).unwrap();
    for env in ["Stadium", "Island", "Coast", "Bay", "Rally", "Alpine", "Speed"] {
        let cat = tmf_editor::catalog::BlockCatalog::load(&set, Some(env)).unwrap();
        let free = cat.blocks.values().filter(|i| i.waypoint == tmf_editor::catalog::WaypointType::None && !i.is_terrain());
        let all: Vec<_> = free.map(|i| GameBlock { environment: env.into(), name: i.name.clone(), variant: 0, ground: !i.has_air() }).collect();
        let some: Vec<_> = all.iter().step_by((all.len() / 12).max(1)).cloned().collect();
        let t = Instant::now();
        let failed: Vec<_> = some.iter().filter_map(|b| probe::blocks(std::slice::from_ref(b)).err()).collect();
        println!("{env}: {} of {} read, {:.0} ms each; {failed:?}", some.len() - failed.len(), some.len(), t.elapsed().as_secs_f64() * 1e3 / some.len() as f64);
        assert!(failed.len() * 4 < some.len(), "{failed:?}");
        // All at once are the same as one by one.
        let good: Vec<_> = some.into_iter().filter(|b| probe::blocks(std::slice::from_ref(b)).is_ok()).collect();
        for (b, together) in good.iter().zip(probe::blocks(&good).unwrap()) {
            let alone = probe::blocks(std::slice::from_ref(b)).unwrap().remove(0);
            assert_eq!((alone.instances.len(), alone.solid.triangles.len()), (together.instances.len(), together.solid.triangles.len()), "{}", b.name);
        }
    }
    for (name, variant) in [("StadiumRoadMain", 4095), ("NoSuchBlock", 0)] {
        println!("{name} {variant}: {:?}", probe::blocks(&[GameBlock { environment: "Stadium".into(), name: name.into(), variant, ground: true }]).map(|p| p[0].instances.len()));
    }
}

/// The replay has the track with its own blocks inside and gives the same run again.
#[test]
#[ignore = "needs the game's packs"]
fn a_replay_brings_them_along() {
    let slab = solid("metal", [12.0, 1.0, 30.0], false);
    let file = track("replay", Some(&one(slab, Vec3::new(528.0, ROAD_Y + 1.2, 260.0), from_angles([0.0, -12.0, 0.0]), Ground::Named)));
    let mut sim = open(&file);
    let dir = std::env::temp_dir().join(format!("tmf-pieces-replays-{}", std::process::id()));
    let mut rec = tmf_replay::RunRecorder::new(tmf_replay::ReplayStore::new(dir.clone()), tmf_replay::Player::default(), &file).unwrap();
    let mut s = sim.restart().unwrap();
    rec.observe_sim(&s, &sim);
    sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed: true }).unwrap();
    while !s.race_completed {
        assert!(s.race_time_ms < 60_000, "no finish");
        s = sim.step(1).unwrap();
        rec.observe_sim(&s, &sim);
    }
    let run = rec.finish(&sim).unwrap().expect("a finish");
    for _ in 0..320 {
        s = sim.step(1).unwrap();
        rec.observe_sim(&s, &sim);
    }
    rec.finish_tail().unwrap();
    let saved = run.autosaved.clone().expect("kept by itself");
    let mut again = ForeverSimulation::open(&tmf_paths::find_packs(None).expect("packs"), &saved, Mode::Replay).unwrap();
    let mut top = f32::MIN;
    let mut s = again.restart().unwrap();
    while !s.race_completed && s.race_time_ms < 60_000 {
        s = again.step(1).unwrap();
        top = top.max(s.car.position[1]);
    }
    println!("driven {} ms, replay {:?} ms, {top:.2} m high", run.finish_ms, s.finish_time_ms);
    assert_eq!(s.finish_time_ms, Some(run.finish_ms));
    assert!(top > 13.0, "over the slab");
    // Without them the same inputs give another run.
    let (mut plain, mut s) = (open(&track("replay-plain", None)), None);
    plain.push_input(Input::Switch { action: InputAction::Accelerate, pressed: true }).unwrap();
    while s.is_none() {
        s = plain.step(1).unwrap().finish_time_ms;
    }
    assert_ne!(s, Some(run.finish_ms));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
#[ignore = "needs the game's packs"]
fn the_scene_shows_them_behind_the_blocks_and_runs_repeat() {
    let p = one(solid("wood", [4.0, 2.0, 4.0], true), Vec3::new(500.0, ROAD_Y, 200.0), from_angles([45.0, 0.0, 0.0]), Ground::Named);
    let (a, b) = (open(&track("scene0", None)), open(&track("scene1", Some(&p))));
    let (sa, sb) = (a.render_scene().unwrap(), b.render_scene().unwrap());
    assert_eq!((sb.instances.len(), sb.meshes.len()), (sa.instances.len() + 1, sa.meshes.len() + 1));
    let mark = sb.materials.len() as u32 - 1;
    assert_eq!(sb.materials[mark as usize].source_path, tmf_track3d::pieces::build::PREFIX, "tells that they are there");
    assert!(sb.instances.iter().all(|i| i.material != mark));
    assert_eq!(b.instance_block_names().unwrap().unwrap().len(), sb.instances.len());
    let e = b.render_scene_extras().unwrap().unwrap();
    assert_eq!((e.instance_corpus.len(), e.mesh_uv_sets.len()), (sb.instances.len(), sb.meshes.len()));
    let file = track("again", Some(&p));
    let (mut c, mut d) = (open(&file), open(&file));
    let first = drive(&mut c, 500);
    assert_eq!(first, drive(&mut d, 500));
    c.restart().unwrap();
    assert_eq!(first, drive(&mut c, 500));
}

#[test]
#[ignore = "measures; needs the game's packs"]
fn what_they_cost() {
    let model = solid("wood", [6.0, 1.0, 6.0], true);
    let mut plain = 0.0;
    for n in [0usize, 1, 50, 500, 2000] {
        // Beside the road, all over the field, and some under the car's way.
        let list = (0..n).map(|i| Piece {
            model: 0,
            pose: Pose { position: Vec3::new(545.0 + (i % 40) as f32 * 7.0, ROAD_Y - 0.2, 40.0 + (i / 40) as f32 * 9.0), rotation: from_angles([i as f32 * 7.0, 0.0, 0.0]), scale: 1.0 },
            ground: Ground::Named,
        });
        let p = Pieces { models: vec![model.clone()], list: list.collect() };
        let file = track(&format!("cost{n}"), (n > 0).then_some(&p));
        let t = Instant::now();
        let mut sim = open(&file);
        let load = t.elapsed();
        let mut best = f64::MAX;
        for _ in 0..3 {
            sim.restart().unwrap();
            let t = Instant::now();
            drive(&mut sim, 900);
            best = best.min(t.elapsed().as_secs_f64() * 1e6 / 900.0);
        }
        if n == 0 {
            plain = best;
        }
        println!("{n} own blocks: load {:.0} ms, {best:.1} us per tick ({:+.1})", load.as_secs_f64() * 1e3, best - plain);
    }
}

#[test]
#[ignore = "needs the game's packs"]
fn damaged_own_blocks_are_told_and_do_not_crash() {
    let mut m = Challenge::parse(&std::fs::read(track("bad", None)).unwrap()).unwrap();
    m.set_pieces(Some(b"opentmf-blocks\x01\x00\x05\x00".to_vec())).unwrap();
    let file = std::env::temp_dir().join(format!("tmf-pieces-{}-bad2.Challenge.Gbx", std::process::id()));
    std::fs::write(&file, m.write().unwrap()).unwrap();
    physics::install();
    let e = ForeverSimulation::open(&tmf_paths::find_packs(None).expect("packs"), &file, Mode::Live).err().unwrap();
    assert!(e.to_string().contains("damaged"), "{e}");
}

/// What stands in the way of a car is cut open: it drives through, and against the block beside the opening.
#[test]
#[ignore = "needs the game's packs"]
fn a_car_drives_through_an_opening() {
    use tmf_track3d::pieces::cut::{Cut, Form, Opening};
    let far = |w: &[(Vec3, u16)]| w.iter().map(|p| p.0.z).fold(f32::MIN, f32::max);
    let plain = drive(&mut open(&track("cut-plain", None)), 900);
    let x = plain[0].0.x;
    let block = GameBlock { environment: "Stadium".into(), name: std::env::var("TMF_BLOCK").unwrap_or("StadiumControlRoadGlass".into()), variant: 0, ground: false };
    let with = |name: &str, openings: Vec<Opening>| {
        let model = if openings.is_empty() { ModelFile::of_block(&block) } else { ModelFile::of_cut(&Cut { block: block.clone(), openings, ways: Vec::new() }) };
        let p = one(Arc::new(model), Vec3::new(x, ROAD_Y - 4.0, 300.0), Quat::IDENTITY, Ground::Named);
        far(&drive(&mut open(&track(name, Some(&p))), 900))
    };
    let closed = with("cut-closed", Vec::new());
    println!("{}: plain {:.1} m, closed {closed:.1} m", block.name, far(&plain));
    for form in Form::ALL {
        let o = Opening { form, at: Vec3::new(0.0, 3.5, 0.0), width: 14.0, height: 9.0, length: 80.0, ..Default::default() };
        let through = with("cut-through", vec![o]);
        let beside = with("cut-beside", vec![Opening { at: Vec3::new(12.0, 3.5, 0.0), width: 6.0, ..o }]);
        println!("{form:?}: through {through:.1} m, beside {beside:.1} m");
        assert!(through > far(&plain) - 1.0 && beside < through - 10.0);
    }
    assert!(closed < far(&plain) - 10.0);
}

/// Along and into the walls of a passage through a thick block, slowly and fast: no edge of the cut holds the car. Beside it the
/// same passage between two plain walls.
#[test]
#[ignore = "needs the game's packs"]
fn no_edge_of_an_opening_holds_a_car() {
    use tmf_track3d::pieces::cut::{Cut, Form, Opening};
    tmf_track3d::pieces::probe::set_packs(&tmf_paths::find_packs(None).expect("packs"));
    let at = open(&track("edge-plain", None)).snapshot().unwrap().car.position;
    let block = GameBlock { environment: "Stadium".into(), name: "StadiumPlatformRoad".into(), variant: 0, ground: true };
    let (z, wide) = (260.0, 14.0);
    // The game holds the body of this block 1 m above the ground, and cars get stuck under it with or without an opening: it
    // stands lower here. A round opening on the ground leaves more than a metre of the block beside its middle: lower still.
    let sunk = 1.5;
    let opening = |form, height| Opening { form, at: Vec3::Y * if form == Form::Round { sunk - 2.5 } else { sunk }, width: wide, height, length: 80.0, ..Default::default() };
    let cut = |name: &str, o: Opening| {
        let model = Arc::new(ModelFile::of_cut(&Cut { block: block.clone(), openings: vec![o], ways: Vec::new() }));
        let foot = tmf_track3d::pieces::Shape::read(model.clone()).unwrap().lo.y;
        track(name, Some(&one(model, Vec3::new(at[0], ROAD_Y - foot - sunk, z), Quat::IDENTITY, Ground::Named)))
    };
    // Two walls with the same passage between them.
    let wall = Vec3::new(8.0, 7.0, 32.0);
    let model = solid("metal", wall.to_array(), false);
    let side = |s: f32| Piece { model: 0, pose: Pose { position: Vec3::new(at[0] + s * 0.5 * (wide + wall.x), ROAD_Y, z), rotation: Quat::IDENTITY, scale: 1.0 }, ground: Ground::Named };
    let plain = track("edge-walls", Some(&Pieces { models: vec![model], list: vec![side(-1.0), side(1.0)] }));
    let run = |file: &PathBuf, x: f32, turn: f32, speed: f32| {
        let mut sim = open(file);
        sim.step(30).unwrap();
        let q = from_angles([turn, 0.0, 0.0]);
        let m = sim.motion().unwrap();
        let from = Vec3::new(at[0] + x, at[1], z - 24.0);
        sim.set_motion(&tmf_scene::CarMotion { position: from.to_array(), rotation: (q * Quat::from_array(m.rotation)).to_array(), velocity: (q * Vec3::Z * speed).to_array(), angular_velocity: [0.0; 3] }).unwrap();
        sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed: true }).unwrap();
        let (mut slowest, mut high) = (f32::MAX, 0.0f32);
        for t in 1..=600 {
            let c = sim.step(1).unwrap().car;
            slowest = slowest.min(Vec3::from_array(c.linear_velocity).with_y(0.0).length());
            high = high.max(c.position[1] - at[1]);
            if c.position[2] > z + 20.0 {
                return Some((t, slowest, high));
            }
        }
        println!("    held at the end: {:?}", sim.snapshot().unwrap().car.position);
        None
    };
    // The block as the game has it, its side where the wall of the opening is.
    let model = Arc::new(ModelFile::of_block(&block));
    let foot = tmf_track3d::pieces::Shape::read(model.clone()).unwrap().lo.y;
    let whole = track("edge-whole", Some(&one(model, Vec3::new(at[0] + 7.0 + 13.2, ROAD_Y - foot, z), Quat::IDENTITY, Ground::Named)));
    for speed in [15.0, 55.0, 110.0] {
        println!("beside the whole block turned 25 at {speed} m/s: {:.1?}", run(&whole, -3.0, 25.0, speed));
    }
    let mut held = Vec::new();
    for (form, height) in [(Form::Square, 6.0), (Form::Arch, 7.0), (Form::Round, 10.0)] {
        let file = cut(&format!("edge-{form:?}"), opening(form, height));
        // In the middle, along the wall, and into it at an angle.
        for (x, turn) in [(0.0, 0.0), (-5.0, 0.0), (0.0, 8.0), (-3.0, 15.0), (-3.0, 25.0)] {
            for speed in [15.0, 55.0, 110.0] {
                let (a, b) = (run(&file, x, turn, speed), run(&plain, x, turn, speed));
                println!("{form:?} x {x} turned {turn} at {speed} m/s: (ticks, slowest, height) {a:.1?}, between walls {b:.1?}");
                if a.is_none() && b.is_some() || a.zip(b).is_some_and(|(a, b)| a.1 < 0.5 * b.1) {
                    held.push((form, x, turn, speed));
                }
            }
        }
    }
    assert!(held.is_empty(), "{held:?}");
}

/// What cars hit of the wall beside an opening, seen from within it.
#[test]
#[ignore = "prints; needs the game's packs"]
fn the_wall_of_an_opening() {
    use tmf_track3d::pieces::{Shape, cut::{Cut, Opening}, probe};
    probe::set_packs(&tmf_paths::find_packs(None).expect("packs"));
    let block = GameBlock { environment: "Stadium".into(), name: std::env::var("TMF_BLOCK").unwrap_or("StadiumPlatformRoad".into()), variant: 0, ground: true };
    let whole = Shape::read(Arc::new(ModelFile::of_block(&block))).unwrap();
    let foot = std::env::var("TMF_FOOT").ok().and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let s = Shape::read(Arc::new(ModelFile::of_cut(&Cut { block, openings: vec![Opening { at: Vec3::Y * foot, width: 14.0, height: 6.0, length: 80.0, ..Default::default() }], ways: Vec::new() }))).unwrap();
    println!("whole {} {}, cut {} {}", whole.lo, whole.hi, s.lo, s.hi);
    for (word, c) in [("whole", whole.collision(Ground::Named)), ("cut", s.collision(Ground::Named))] {
        println!("{word}: {} triangles", c.triangles.len());
        println!("  chunks end at {:?}", c.chunk_ends);
        for (t, surface) in c.triangles.iter().zip(&c.surfaces) {
            let [a, b, d] = t.map(|i| Vec3::from_array(c.positions[i as usize]));
            let n = (b - a).cross(d - a);
            println!("  {a:.2} {b:.2} {d:.2} normal {:.2} area {:.3} {surface}", n.normalize_or_zero(), n.length() * 0.5);
        }
    }
}

/// How closed the shapes of the blocks are: where an opening meets no end of the material.
#[test]
#[ignore = "prints; needs the game's packs"]
fn openings_in_all_blocks_of_the_stadium() {
    use tmf_track3d::pieces::{Shape, cut::{Cut, Opening}, probe};
    let packs = tmf_paths::find_packs(None).expect("packs");
    probe::set_packs(&packs);
    let set = tmf_pak::PackSet::open(&packs).unwrap();
    let env = std::env::var("TMF_ENV").unwrap_or("Stadium".into());
    let cat = tmf_editor::catalog::BlockCatalog::load(&set, Some(&env)).unwrap();
    for i in cat.blocks.values().filter(|i| i.waypoint == tmf_editor::catalog::WaypointType::None && !i.is_terrain()) {
        let block = GameBlock { environment: env.clone(), name: i.name.clone(), variant: 0, ground: !i.has_air() };
        let Ok(whole) = Shape::read(Arc::new(ModelFile::of_block(&block))) else { println!("{}: no shape", i.name); continue };
        let o = Opening { at: Vec3::new(0.0, (whole.lo.y + whole.hi.y) * 0.5 - 2.0, 0.0), width: 8.0, height: 4.0, length: 200.0, ..Default::default() };
        let t = Instant::now();
        let s = Shape::read(Arc::new(ModelFile::of_cut(&Cut { block, openings: vec![o], ways: Vec::new() }))).unwrap();
        let (a, b) = (whole.collision(Ground::Named), s.collision(Ground::Named));
        println!("{}: {:?} high {:.1}, {} -> {} triangles to hit, {} meshes -> {}, {:.1} ms", i.name, (whole.hi - whole.lo).round().to_array(), whole.hi.y - whole.lo.y, a.triangles.len(), b.triangles.len(), whole.visual.meshes.len(), s.visual.meshes.len(), t.elapsed().as_secs_f64() * 1e3);
    }
}

/// Blocks of the game side by side along +Z, the first one's near side at `z`; numbers of cells across and along.
fn field(name: &str, x: f32, y: f32, z: f32, [across, along]: [usize; 2]) -> Vec<(Arc<ModelFile>, Pose)> {
    let file = Arc::new(ModelFile::of_block(&GameBlock { environment: "Stadium".into(), name: name.into(), variant: 0, ground: false }));
    let cell = |i: usize| Vec3::new(x + 32.0 * ((i % across) as f32 - 0.5 * (across - 1) as f32), y, z + 16.0 + 32.0 * (i / across) as f32);
    (0..across * along).map(|i| (file.clone(), Pose { position: cell(i), rotation: Quat::IDENTITY, scale: 1.0 })).collect()
}

fn dug(way: &tmf_track3d::pieces::tunnel::Way, at: Vec3, stones: &[(Arc<ModelFile>, Pose)]) -> (Pieces, tmf_track3d::pieces::dig::Dug) {
    use tmf_track3d::pieces::dig;
    tmf_track3d::pieces::probe::set_packs(&tmf_paths::find_packs(None).expect("packs"));
    let at = Pose { position: at, ..Default::default() };
    let t = Instant::now();
    let d = dig::dig(way, &at, [None; 2], stones).unwrap().expect("it meets them");
    println!("  {} of {} blocks cut in {:.0} ms, {:.1} m long, whole from {:.1} to {:.1}, {} bytes", d.changed.len(), stones.len(), t.elapsed().as_secs_f64() * 1e3, d.length, d.whole[0], d.whole[1], d.walls.packed.len());
    let mut p = Pieces::default();
    for (n, (file, pose)) in stones.iter().enumerate() {
        let file = d.changed.iter().find(|c| c.0 == n).map_or(file, |c| &c.1);
        let model = p.number_of(file);
        p.list.push(Piece { model, pose: *pose, ground: Ground::Named });
    }
    let model = p.number_of(&d.walls);
    p.list.push(Piece { model, pose: at, ground: Ground::Named });
    // Saved and read again.
    let back = pack::read(&pack::write(&p).unwrap().unwrap()).unwrap();
    assert_eq!(back, p);
    (back, d)
}

/// The first triangle on a ray, as way and whether it is met from the front.
fn first_hit(all: &[[Vec3; 3]], from: Vec3, d: Vec3) -> Option<(f32, bool)> {
    let hits = all.iter().filter_map(|[a, b, c]| {
        let (a, b, c) = ((*a - from).as_dvec3(), (*b - from).as_dvec3(), (*c - from).as_dvec3());
        let (n, d) = ((b - a).cross(c - a), d.as_dvec3());
        let along = n.dot(d);
        let s = a.dot(n) / along;
        let p = d * s;
        let within = [(a, b), (b, c), (c, a)].iter().all(|(x, y)| (*y - *x).cross(p - *x).dot(n) >= -1e-7 * n.length());
        (along != 0.0 && s > 0.0 && within).then_some((s as f32, along < 0.0))
    });
    hits.min_by(|a, b| a.0.total_cmp(&b.0))
}

/// Rays from within: nothing stands in the tunnel, and its walls have no hole, to the touch and in the picture.
fn inside_is_closed(p: &Pieces, d: &tmf_track3d::pieces::dig::Dug, what: &str) {
    use tmf_track3d::pieces::{build, tunnel::Tube};
    let b = build::build(p).unwrap();
    let hit: Vec<[Vec3; 3]> = b.triangles.iter().map(|t| t.map(|i| Vec3::from_array(b.positions[i as usize]))).collect();
    let mut seen = Vec::new();
    for i in &b.scene.instances {
        let (m, to) = (&b.scene.meshes[i.mesh as usize], tmf_track3d::glam::Mat4::from_cols_array_2d(&i.transform));
        seen.extend(m.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]].map(|k| to.transform_point3(Vec3::from_array(m.vertices[k as usize].position)))));
    }
    let bore = d.walls.bore().unwrap();
    let at = p.list[p.list.len() - 1].pose.position;
    let tube = Tube::of(&bore.way).unwrap();
    let (half, high) = (0.5 * bore.way.width, bore.way.height);
    let mut bad = 0;
    let steps = ((d.whole[1] - d.whole[0] - 1.0) / 0.37) as usize;
    for i in 0..steps {
        let (foot, axes) = tube.at(f64::from(d.whole[0] + 0.5 + 0.37 * i as f32));
        let (foot, [across, up, _]) = (foot.as_vec3() + at, axes.map(|a| a.as_vec3()));
        let middle = foot + up * (0.5 * high);
        for k in 0..36 {
            let (s, c) = (k as f32 * 10.0 + 3.0 + i as f32).to_radians().sin_cos();
            let dir = across * c + up * s;
            // To the wall of a square tunnel.
            let far = (half / c.abs().max(1e-6)).min(0.5 * high / s.abs().max(1e-6));
            for (all, word) in [(&hit, "hit"), (&seen, "seen")] {
                let r = first_hit(all, middle, dir);
                if r.is_none_or(|(w, front)| (w - far).abs() > 0.05 || !front) {
                    bad += 1;
                    if bad < 8 {
                        println!("  {what}: {word} at {:.1} m, {k}: {r:?} instead of {far:.2}", d.whole[0] + 0.5 + 0.37 * i as f32);
                    }
                }
            }
        }
    }
    println!("  {what}: {bad} of {} rays wrong, {} triangles to hit, {} seen", steps * 72, hit.len(), seen.len());
    assert_eq!(bad, 0, "{what}");
}

/// Tunnels through blocks of the game are closed, whatever these are like inside.
#[test]
#[ignore = "needs the game's packs"]
fn tunnels_through_blocks_of_the_game_are_closed() {
    use tmf_track3d::pieces::tunnel::{Node, Way};
    let names = std::env::var("TMF_BLOCK").unwrap_or("StadiumPlatformRoad StadiumControlRoadGlass StadiumPlatformWall1 StadiumPlatformWall2 StadiumPlatformWall4 StadiumPlatformLoopStart StadiumSculptA".into());
    for name in names.split(' ') {
        println!("{name}");
        let (stones, high) = {
            tmf_track3d::pieces::probe::set_packs(&tmf_paths::find_packs(None).expect("packs"));
            let stones = field(name, 0.0, 100.0, 0.0, [3, 3]);
            let s = tmf_track3d::pieces::Shape::read(stones[0].0.clone()).unwrap();
            println!("  from {:.1} to {:.1}", s.lo, s.hi);
            (stones, s.hi.y)
        };
        let foot = (0.3 * high).min(4.0);
        let node = |x: f32, z: f32, turn: f32| Node { at: Vec3::new(x, foot, z), turn, tilt: 0.0, roll: 0.0 };
        let way = |nodes: Vec<Node>| Way { width: 9.0, height: 5.0, lead: [10.0; 2], nodes, ..Way::default() };
        for (word, nodes) in [("straight", vec![node(3.0, 0.0, 0.0), node(3.0, 96.0, 0.0)]), ("slanted", vec![node(-20.0, 0.0, 20.0), node(14.9, 96.0, 20.0)]), ("bend", vec![node(3.0, 0.0, 0.0), node(48.0, 45.0, 90.0)])] {
            let (p, d) = dug(&way(nodes), Vec3::Y * 100.0, &stones);
            inside_is_closed(&p, &d, word);
        }
    }
}

/// Slanted through three blocks, around a corner of 90 degrees and up to a higher level: a car gets through at every speed,
/// steered along the middle and sliding along the walls. The track is written and read before.
#[test]
#[ignore = "needs the game's packs"]
fn a_car_drives_through_tunnels() {
    use tmf_track3d::pieces::cut::Form;
    use tmf_track3d::pieces::tunnel::{Node, Tube, Way};
    let rest = open(&track("tunnel-plain", None)).snapshot().unwrap().car.position[1] - ROAD_Y;
    // The lawn is at 9 m, the blocks begin a metre below.
    let (x, z, lawn) = (20.5 * 32.0, 8.0 * 32.0, 9.0);
    let node = |x: f32, y: f32, z: f32, turn: f32| Node { at: Vec3::new(x, y, z), turn, tilt: 0.0, roll: 0.0 };
    let flat = |shape| field("StadiumPlatformRoad", x, lawn - 1.0, z, shape);
    let high = || flat([1, 3]).into_iter().chain(field("StadiumPlatformRoad", x, lawn + 7.0, z, [1, 3])).collect::<Vec<_>>();
    let slant = (16.0f32 / 96.0).atan().to_degrees();
    let cases = [
        ("slanted", flat([1, 3]), vec![node(-8.0, 0.02, 0.0, slant), node(8.0, 0.02, 96.0, slant)]),
        ("bend", flat([3, 3]), vec![node(0.0, 0.02, 0.0, 0.0), node(48.0, 0.02, 48.0, 90.0)]),
        ("up", high(), vec![node(0.0, 0.02, 0.0, 0.0), node(0.0, 7.0, 96.0, 0.0)]),
    ];
    let mut held = Vec::new();
    for (word, stones, nodes) in cases {
        for form in Form::ALL {
            let height = if word == "up" { 6.0 } else { 6.5 };
            // A round one lies lower, or its sides are a kerb.
            let (height, sunk) = if form == Form::Round { (height + 1.5, 1.2) } else { (height, 0.0) };
            let nodes = nodes.iter().map(|n| Node { at: n.at - Vec3::Y * sunk, ..*n }).collect();
            let way = Way { form, width: 12.0, height, lead: [4.0; 2], nodes, ..Way::default() };
            let at = Vec3::new(x, lawn, z);
            let (p, d) = dug(&way, at, &stones);
            if word == "slanted" {
                assert_eq!(d.changed.len(), 3);
            }
            let file = track(&format!("tunnel-{word}-{form:?}"), Some(&p));
            let read = Challenge::parse(&std::fs::read(&file).unwrap()).unwrap();
            assert_eq!(pack::read(read.pieces().unwrap().unwrap()).unwrap(), p);
            let t = Instant::now();
            let mut sim = open(&file);
            println!("{word} {form:?}: track read in {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
            let tube = Tube::of(&way).unwrap();
            let long = tube.length() as f32;
            let spot = |far: f32| {
                let (p, [_, up, along]) = tube.at(f64::from(far));
                (p.as_vec3() + at + Vec3::Y * sunk, up.as_vec3(), along.as_vec3())
            };
            for steered in [true, false] {
                for off in [0.0, 3.0, -3.0] {
                    for speed in [12.0, 30.0, 60.0, 100.0] {
                        // Without steering the walls lead; around a corner only slowly, and round ones turn the car over.
                        if !steered && (word == "bend" && (speed > 30.0 || form == Form::Round) || off < 0.0) {
                            continue;
                        }
                        sim.restart().unwrap();
                        sim.step(30).unwrap();
                        let (foot, _, along) = spot(0.0);
                        let across = Vec3::Y.cross(along);
                        let m = sim.motion().unwrap();
                        let q = from_angles([along.x.atan2(along.z).to_degrees(), 0.0, 0.0]);
                        let from = foot - along * 6.0 + across * off;
                        let y = ROAD_Y + rest - 0.15;
                        sim.set_motion(&tmf_scene::CarMotion { position: from.with_y(y).to_array(), rotation: (q * Quat::from_array(m.rotation)).to_array(), velocity: (along * speed).to_array(), angular_velocity: [0.0; 3] }).unwrap();
                        let (mut far, mut slowest, mut gas, mut out) = (0.0f32, (f32::MAX, 0.0), false, None);
                        for t in 0..3000 {
                            let c = sim.step(1).unwrap().car;
                            let (pos, v) = (Vec3::from_array(c.position), Vec3::from_array(c.linear_velocity));
                            // The nearest place of the way, never back.
                            while far < long && (spot(far + 0.25).0 - pos).length() < (spot(far).0 - pos).length() {
                                far += 0.25;
                            }
                            if v.with_y(0.0).length() < slowest.0 {
                                slowest = (v.with_y(0.0).length(), far);
                            }
                            if std::env::var("TMF_TRACE").is_ok_and(|w| w == format!("{word} {form:?} {steered} {off} {speed}")) && t % 2 == 0 {
                                let (foot, _, along) = spot(far);
                                let beside = Vec3::Y.cross(along).dot(pos - foot);
                                println!("    {t}: at {far:.1}, beside {beside:.2}, high {:.3}, v {:.1} up {:.2}, ground {:?}", pos.y - foot.y, v.with_y(0.0).length(), v.y, sim.wheel_ground().unwrap());
                            }
                            if far >= long - 0.5 {
                                out = Some(t);
                                break;
                            }
                            let want = v.length() < speed;
                            if want != gas {
                                gas = want;
                                sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed: gas }).unwrap();
                            }
                            if steered {
                                let q = Quat::from_array(c.rotation);
                                let to = (q.inverse() * (spot((far + 6.0 + 0.25 * v.length()).min(long)).0 - pos)).with_y(0.0).normalize_or_zero();
                                sim.push_input(Input::Steer((-to.x * 4.0).clamp(-1.0, 1.0))).unwrap();
                            }
                        }
                        sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed: false }).unwrap();
                        sim.push_input(Input::Steer(0.0)).unwrap();
                        println!("  steered {steered} off {off} at {speed} m/s: {out:?} ticks, slowest {:.1} m/s at {:.1} m, {far:.0} of {long:.0} m", slowest.0, slowest.1);
                        if out.is_none() || slowest.0 < 0.25 * speed {
                            held.push((word, form, steered, off, speed));
                        }
                    }
                }
            }
        }
    }
    assert!(held.is_empty(), "{held:?}");
}

/// Two tunnels that cross stay open for each other, a straight opening too; taken out again the blocks are whole.
#[test]
#[ignore = "needs the game's packs"]
fn tunnels_cross_and_are_taken_out_again() {
    use tmf_track3d::pieces::cut::{Cut, Opening};
    use tmf_track3d::pieces::tunnel::{Node, Tube, Way};
    use tmf_track3d::pieces::{build, dig, probe};
    probe::set_packs(&tmf_paths::find_packs(None).expect("packs"));
    let stones = field("StadiumPlatformRoad", 0.0, 100.0, 0.0, [3, 3]);
    let mut bare = Pieces::default();
    for (n, (file, pose)) in stones.iter().enumerate() {
        // One has a straight opening across.
        let block = file.block().unwrap();
        let opening = Opening { at: Vec3::new(0.0, 1.5, 0.0), turn: 90.0, width: 8.0, height: 4.0, length: 60.0, ..Default::default() };
        let file = if n == 4 { Arc::new(ModelFile::of_cut(&Cut { block, openings: vec![opening], ways: Vec::new() })) } else { file.clone() };
        let model = bare.number_of(&file);
        bare.list.push(Piece { model, pose: *pose, ground: Ground::Named });
    }
    let node = |x: f32, z: f32, turn: f32| Node { at: Vec3::new(x, 1.5, z), turn, tilt: 0.0, roll: 0.0 };
    let way = |a, b| Way { width: 9.0, height: 5.0, lead: [6.0; 2], nodes: vec![a, b], ..Way::default() };
    let at = Pose { position: Vec3::Y * 100.0, ..Default::default() };
    let (a, b) = (way(node(3.0, 0.0, 0.0), node(3.0, 96.0, 0.0)), way(node(-48.0, 50.0, 90.0), node(6.0, 96.0, 0.0)));
    let one = dig::lay(&bare, &a, &at, [None; 2]).unwrap().unwrap().0;
    let two = dig::lay(&one, &b, &at, [None; 2]).unwrap().unwrap().0;
    let built = build::build(&two).unwrap();
    let hit: Vec<[Vec3; 3]> = built.triangles.iter().map(|t| t.map(|i| Vec3::from_array(built.positions[i as usize]))).collect();
    for w in [&a, &b] {
        let tube = Tube::of(w).unwrap();
        let spot = |far: f64| tube.at(far).0.as_vec3() + at.position + Vec3::Y * 2.0;
        for i in 0..(tube.length() as usize - 1) {
            let (p, q) = (spot(i as f64), spot(i as f64 + 1.0));
            let met = first_hit(&hit, p, (q - p).normalize());
            assert!(met.is_none_or(|h| h.0 > 1.0), "something stands at {i} m: {met:?}");
        }
    }
    let names = |p: &Pieces| p.list.iter().map(|i| (p.models[i.model].id, i.pose)).collect::<Vec<_>>();
    assert_eq!(dig::tunnel_of(&two, 4), Some(10), "the last one through the block in the middle");
    let walls: Vec<usize> = (0..two.list.len()).collect();
    assert!(!dig::parted(&two, &walls) && !dig::parted(&two, &[]) && dig::parted(&two, &walls[..9]) && dig::parted(&two, &[4]));
    let left = dig::fill(&two, 9).unwrap();
    assert_eq!(left.list.len(), 10);
    assert_eq!(names(&left), names(&dig::lay(&bare, &b, &at, [None; 2]).unwrap().unwrap().0), "as if there had only been the other one");
    assert_eq!(names(&dig::fill(&left, 9).unwrap()), names(&bare));
    assert_eq!(names(&dig::again(&two, &[(a, at, [None; 2])]).unwrap()).len(), 11);
    let tight = Way { width: 30.0, ..way(node(0.0, 0.0, 0.0), node(8.0, 8.0, 90.0)) };
    assert_eq!(dig::lay(&bare, &tight, &at, [None; 2]).err().map(|e| e.msgid), Some(dig::TOO_TIGHT));
}

#[test]
#[ignore = "needs the game's packs"]
fn the_floor_of_a_free_block_lies_above_the_open_ground() {
    physics::install();
    tmf_track3d::pieces::probe::set_packs(&tmf_paths::find_packs(None).expect("packs"));
    for name in ["StadiumFabricPillarCornerOut", "StadiumRoadDirtHigh", "StadiumControlRoadGlass"] {
        let block = GameBlock { environment: "Stadium".into(), name: name.into(), variant: 0, ground: true };
        let s = tmf_track3d::pieces::Shape::read(Arc::new(ModelFile::of_block(&block))).unwrap();
        // The lawn is a metre above the floor of its cells.
        let heights: Vec<f32> = s.visual.meshes.iter().flat_map(|m| &m.vertices).map(|v| v.position[1]).collect();
        let near = |y: f32| heights.iter().filter(|h| (*h - y).abs() < 2e-3).count();
        assert!(near(1.015) > 0 && near(1.0) == 0, "{name}: {} at the lawn, {} above it", near(1.0), near(1.015));
        let touched = s.collision(Ground::Named).positions;
        assert!(touched.iter().all(|p| (p[1] - 1.015).abs() > 2e-3), "{name}: what a car touches stays");
    }
}

/// What tunnels cost, those anybody would build and the most a track may have: that limit has to be far from the first and
/// to keep the second short.
#[test]
#[ignore = "needs the game's packs"]
fn the_most_tunnels_a_track_may_have() {
    use tmf_track3d::pieces::cut::Form;
    use tmf_track3d::pieces::tunnel::{Bore, MAX_WORK, Node, Way};
    use tmf_track3d::pieces::{Shape, TOO_MUCH_TO_DIG, build, probe};
    probe::set_packs(&tmf_paths::find_packs(None).expect("packs"));
    let names = ["StadiumPlatformRoad", "StadiumControlRoadGlass", "StadiumDirtHill", "StadiumPlatformLoopStart", "StadiumSculptA"];
    let node = |x: f32, z: f32, turn: f32, roll: f32| Node { at: Vec3::new(x, 1.0, z), turn, tilt: 0.0, roll };
    let work = |p: &Pieces| -> usize { build::shapes(p).unwrap().iter().map(|s| s.work).sum() };
    let mut most = 0;
    for name in names {
        println!("{name}: {} triangles", Shape::read(field(name, 0.0, 0.0, 0.0, [1, 1])[0].0.clone()).unwrap().triangles);
        let bend = vec![node(0.0, 0.0, 0.0, 0.0), node(-48.0, 48.0, -90.0, 0.0)];
        // In curves through a whole row.
        let snake = (0..8).map(|i| node(if i % 2 == 0 { -5.0 } else { 5.0 }, 120.0 * i as f32, 0.0, 0.0)).collect();
        for (word, nodes, shape) in [("bend", bend, [3, 3]), ("snake", snake, [1, 26])] {
            let way = Way { form: Form::Round, width: 14.0, height: 7.0, nodes, ..Way::default() };
            let w = work(&dug(&way, Vec3::Y * 100.0, &field(name, 0.0, 100.0, 0.0, shape)).0);
            println!("  {word}: {:.2} million of {}", w as f64 / 1e6, MAX_WORK / 1_000_000);
            most = most.max(w);
        }
    }
    println!("at most {:.2} million", most as f64 / 1e6);
    // As a file might hold them: many blocks in one place, and a way that turns about itself all the time.
    let mut slowest = 0.0f64;
    for name in [names[0], names[3]] {
        for twisted in [true, false] {
            for blocks in [1, 40] {
                let nodes = (0..if twisted { 8 } else { 2 }).map(|i| node(0.0, if twisted { 4.0 * i as f32 - 14.0 } else { 40.0 * i as f32 - 20.0 }, 0.0, if twisted && i % 2 == 0 { 180.0 } else { -180.0 })).collect::<Vec<_>>();
                let mut p = Pieces::default();
                let (mut sum, mut took, mut refused) = (0, 0.0, false);
                for n in 0..128 {
                    let way = Way { form: Form::Round, width: 14.0 + 0.01 * n as f32, height: 7.0, nodes: nodes.clone(), ..Way::default() };
                    let block = field(name, 0.0, 0.0, 0.0, [1, 1])[0].0.block().unwrap();
                    let b = Bore { way, gates: [None; 2], blocks: (0..blocks).map(|i| (block.clone(), Pose { position: Vec3::new(0.01 * i as f32, 0.0, 0.0), ..Default::default() })).collect(), ways: Vec::new() };
                    let file = Arc::new(ModelFile::of_bore(&b));
                    let t = Instant::now();
                    let s = build::shape(&file);
                    took += t.elapsed().as_secs_f64();
                    match s {
                        Ok(s) => sum += s.work,
                        Err(e) => {
                            assert_eq!(e.msgid, TOO_MUCH_TO_DIG);
                            refused = true;
                        }
                    }
                    let model = p.number_of(&file);
                    p.list.push(Piece { model, pose: Pose::default(), ground: Ground::Named });
                    if refused || sum > MAX_WORK {
                        assert_eq!(build::shapes(&p).err().map(|e| e.msgid), Some(TOO_MUCH_TO_DIG));
                        refused = true;
                        break;
                    }
                }
                println!("{name} twisted {twisted}, {blocks} blocks: {} tunnels in {took:.1} s, {:.1} million, refused {refused}", p.list.len(), sum as f64 / 1e6);
                slowest = slowest.max(took);
            }
        }
    }
    println!("slowest {slowest:.1} s");
    assert!(most * 4 < MAX_WORK, "{most}");
}

/// Whether a point is on a triangle.
fn touches(p: Vec3, [a, b, c]: &[Vec3; 3]) -> bool {
    let n = (*b - *a).cross(*c - *a).normalize_or_zero();
    let sides = [(*a, *b), (*b, *c), (*c, *a)];
    n != Vec3::ZERO && (p - *a).dot(n).abs() < 0.01 && sides.iter().all(|(x, y)| (*y - *x).normalize().cross(p - *x).dot(n) > -0.01)
}

/// How far the walls of a tunnel at `at` stand out of the blocks as they were before, at the beginning and at the end (m).
/// The lawn a block brings along and its grass are nothing a wall could stand in.
fn overhang(stones: &[(Arc<ModelFile>, Pose)], at: Vec3, d: &tmf_track3d::pieces::dig::Dug) -> [f32; 2] {
    use tmf_track3d::pieces::{Shape, tunnel::Tube};
    let mut solid: Vec<[Vec3; 3]> = Vec::new();
    for (file, pose) in stones {
        let s = Shape::read(file.clone()).unwrap();
        let lawn = |t: &[Vec3; 3]| t.iter().all(|v| (v.y - 1.0).abs() < 0.017);
        let to = |t: [Vec3; 3]| t.map(|v| pose.position + pose.rotation * (v * pose.scale));
        let hit = s.collision(Ground::Named);
        solid.extend(hit.triangles.iter().map(|t| t.map(|i| Vec3::from_array(hit.positions[i as usize]))).filter(|t| !lawn(t)).map(to));
        for i in s.visual.instances.iter().filter(|i| !s.visual.materials[i.material as usize].source_path.contains("GrassFence")) {
            let m = &s.visual.meshes[i.mesh as usize];
            solid.extend(m.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]].map(|k| Vec3::from_array(m.vertices[k as usize].position))).filter(|t| !lawn(t)).map(to));
        }
    }
    let walls = Shape::read(d.walls.clone()).unwrap();
    let hit = walls.collision(Ground::Named);
    let places = |all: Vec<[f32; 3]>| {
        let mut all: Vec<_> = all.into_iter().map(|p| p.map(f32::to_bits)).collect();
        all.sort_unstable();
        all.dedup();
        all
    };
    let seen: Vec<[f32; 3]> = walls.visual.meshes.iter().flat_map(|m| m.indices.iter().map(|i| m.vertices[*i as usize].position)).collect();
    assert_eq!(places(seen), places(hit.triangles.iter().flatten().map(|i| hit.positions[*i as usize]).collect()), "what is seen of the walls is what is hit");
    let tube = Tube::of(&d.walls.bore().unwrap().way).unwrap();
    [(0, -1.0), (1, 1.0)].map(|(end, out)| {
        let (foot, axes) = tube.at(f64::from(d.whole[end]));
        let (foot, out) = (foot.as_vec3() + at, axes[2].as_vec3() * out);
        let beyond = hit.triangles.iter().flatten().map(|i| Vec3::from_array(hit.positions[*i as usize]) + at).filter(|q| (*q - foot).dot(out) > -0.01 && (*q - foot).length() < 25.0);
        // On no face of a block and with none before it, but with one behind it. Some blocks are open to a side, and their
        // walls go as far as their cells: then there is none behind it, or those there and above it are met from within.
        let free = |q: Vec3| first_hit(&solid, q - out * 0.02, out).is_none() && !solid.iter().any(|t| touches(q, t));
        let far = beyond.filter(|q| free(*q)).filter_map(|q| {
            let (behind, front) = first_hit(&solid, q, -out)?;
            let within = !front && first_hit(&solid, q - out * 0.05, Vec3::Y).is_some_and(|h| !h.1);
            (!within).then_some((behind, q))
        });
        let far = far.fold((0.0, Vec3::ZERO), |a, b| if b.0 > a.0 { b } else { a });
        println!("    end {end}: {:.2} m out of the blocks at {}", far.0, far.1);
        far.0
    })
}

/// At both mouths the walls end where the blocks do, straight, in a bend and up a slope.
#[test]
#[ignore = "needs the game's packs"]
fn the_walls_of_a_tunnel_end_with_the_blocks() {
    use tmf_track3d::pieces::cut::Form;
    use tmf_track3d::pieces::tunnel::{Node, Way};
    let mut bad = Vec::new();
    for (name, height) in [("StadiumPlatformRoad", 6.0), ("StadiumControlRoadGlass", 6.0), ("StadiumDirtHill", 5.0)] {
        let file = Arc::new(ModelFile::of_block(&GameBlock { environment: "Stadium".into(), name: name.into(), variant: 0, ground: true }));
        for slope in [0.0, -10.0f32] {
            // Three by three cells about the way's beginning at the middle of the near side, all of it on the slope.
            let up = from_angles([0.0, slope, 0.0]);
            let at = Vec3::new(528.0, 9.02, 448.0);
            let stones: Vec<_> = (0..9).map(|i| (file.clone(), Pose { position: at + up * Vec3::new(32.0 * (i % 3) as f32 - 32.0, -1.02, 32.0 * (i / 3) as f32 + 16.0), rotation: up, scale: 1.0 })).collect();
            let ways = [("straight", vec![(0.0, 0.0, 0.0), (0.0, 96.0, 0.0)]), ("bend", vec![(0.0, 0.0, 0.0), (-48.0, 48.0, -90.0)])];
            // Sideways out of a slope there is no level mouth, and a hill is too low there.
            for (word, nodes) in ways.into_iter().take(if slope == 0.0 && name != "StadiumDirtHill" { 2 } else { 1 }) {
                for form in Form::ALL {
                    let nodes = nodes.iter().map(|(x, z, turn)| Node { at: up * Vec3::new(*x, 0.0, *z), turn: *turn, tilt: slope, roll: 0.0 }).collect();
                    let way = Way { form, width: 14.0, height, lead: [1.0; 2], nodes, ..Way::default() };
                    println!("{name} {word} {form:?} slope {slope}");
                    let (_, d) = dug(&way, at, &stones);
                    let far = overhang(&stones, at, &d);
                    if far.iter().any(|f| *f > 0.1) {
                        bad.push((name, word, form, slope, far));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
