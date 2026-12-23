//! Acceptance tests against real game data.
//!
//! Need the TMUF packs (`TMF_PACKS`, default: install folder) and the test replay
//! `testdata/C15-Speed_4869.Replay.Gbx` (finish time 48.69 s; other replay: `TMF_REPLAY` plus
//! `TMF_REPLAY_FINISH_MS`). If the data is missing, the test is skipped with a notice.

use std::path::PathBuf;

use tmf_physics::ForeverSimulation;
use tmf_physics::sandbox::FvInputEvent;
use tmf_scene::{CarMotion, Input, InputAction, Mode, RaceCamera, Simulation};

fn data() -> Option<(PathBuf, PathBuf, u32)> {
    let packs = tmf_paths::find_packs(None).unwrap_or_default();
    let replay = std::env::var("TMF_REPLAY").map(PathBuf::from).unwrap_or_else(|_| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/C15-Speed_4869.Replay.Gbx")
    });
    let finish = std::env::var("TMF_REPLAY_FINISH_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(48_690);
    if tmf_paths::is_packs_dir(&packs) && replay.is_file() {
        Some((packs, replay, finish))
    } else {
        eprintln!("SKIPPED: packs ({}) or replay ({}) missing", packs.display(), replay.display());
        None
    }
}

#[test]
fn replay_reaches_exact_finish_time() {
    let Some((packs, replay, expected)) = data() else { return };
    let mut sim = ForeverSimulation::open(&packs, &replay, Mode::Replay).unwrap();
    let start = sim.snapshot().unwrap();
    assert_eq!(start.tick, 0);
    assert!(!start.race_completed);

    let mut snap = start;
    while !snap.race_completed {
        assert!(sim.remaining_ticks() > 0, "replay ends without reaching the finish");
        snap = sim.step(1).unwrap();
    }
    assert_eq!(snap.finish_time_ms, Some(expected), "finish time");
    // The game registers the finish in the tick whose timestamp = finish time.
    assert_eq!(snap.race_time_ms, u64::from(expected));
    assert_eq!(snap.checkpoints_collected, snap.checkpoints_total);
    let precise = sim.precise_finish_ns().expect("precise finish time");
    assert!(precise > u64::from(expected) * 1_000_000 && precise <= u64::from(expected + 10) * 1_000_000);
}

#[test]
fn restart_reproduces_identical_state() {
    let Some((packs, replay, _)) = data() else { return };
    const N: u32 = 1500;
    for mode in [Mode::Replay, Mode::Live] {
        let mut sim = ForeverSimulation::open(&packs, &replay, mode).unwrap();
        let initial = *sim.raw_state();
        let drive = |sim: &mut ForeverSimulation| {
            sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed: true }).unwrap();
            sim.step(N / 2).unwrap();
            sim.push_input(Input::Steer(-0.4)).unwrap();
            sim.step(N / 2).unwrap();
            *sim.raw_state()
        };
        let first = drive(&mut sim);
        let restarted = sim.restart().unwrap();
        assert_eq!(*sim.raw_state(), initial, "{mode:?}: restart must yield the start state");
        assert_eq!(restarted.tick, 0);
        let second = drive(&mut sim);
        assert_eq!(first.tick, u64::from(N));
        assert_eq!(first, second, "{mode:?}: N ticks twice after restart must be bit-identical");
        if mode == Mode::Live {
            let d: f32 = (0..3).map(|i| (first.car.position[i] - initial.car.position[i]).powi(2)).sum::<f32>().sqrt();
            assert!(d > 10.0, "Live: car must have moved ({d} m)");
        }
    }
}

#[test]
fn live_input_applies_from_next_tick() {
    let Some((packs, replay, _)) = data() else { return };
    let mut sim = ForeverSimulation::open(&packs, &replay, Mode::Live).unwrap();

    // Without input: no throttle.
    sim.step(5).unwrap();
    assert_eq!(sim.raw_state().accelerate, 0.0);

    // Throttle from race time 50 ms: takes effect exactly on the next tick (50 -> 60 ms), not earlier.
    sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed: true }).unwrap();
    assert_eq!(sim.raw_state().accelerate, 0.0, "push_input must not compute by itself");
    sim.step(1).unwrap();
    assert_eq!(sim.raw_state().tick, 6);
    assert_eq!(sim.raw_state().accelerate, 1.0, "throttle must take effect on the next tick");

    // Steering and releasing likewise.
    sim.push_input(Input::Steer(-1.0)).unwrap();
    sim.step(1).unwrap();
    assert!(sim.raw_state().steering < 0.0, "steering left must take effect on the next tick");
    sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed: false }).unwrap();
    sim.step(1).unwrap();
    assert_eq!(sim.raw_state().accelerate, 0.0, "releasing must take effect on the next tick");

    // The input list contains the events with timestamp = end of the effective tick.
    let times: Vec<(i32, u8)> = sim.inputs().unwrap().iter().map(|e| (e.time_ms, e.action)).collect();
    assert!(times.contains(&(60, tmf_physics_sys::FV_ACTION_ACCELERATE)), "{times:?}");
    assert!(times.contains(&(70, tmf_physics_sys::FV_ACTION_STEER)), "{times:?}");
    assert!(times.contains(&(80, tmf_physics_sys::FV_ACTION_ACCELERATE)), "{times:?}");

    // Digital steering must stay held, not act for a single tick only (regression:
    // a narrow ReplaceInputWindow lost SteerRight after the first tick).
    sim.push_input(Input::Steer(0.0)).unwrap();
    sim.step(1).unwrap();
    sim.push_input(Input::Switch { action: InputAction::SteerRight, pressed: true }).unwrap();
    for _ in 0..5 {
        sim.step(1).unwrap();
        assert!(sim.raw_state().steering > 0.0, "SteerRight held, tick {}", sim.raw_state().tick);
    }
}

#[test]
fn respawn_reissues_the_inputs_held_when_the_tick_is_computed() {
    let Some((packs, replay, _)) = data() else { return };
    let mut sim = ForeverSimulation::open(&packs, &replay, Mode::Live).unwrap();
    sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed: true }).unwrap();
    sim.push_input(Input::Steer(-0.5)).unwrap();
    sim.step(300).unwrap();

    // Respawn, then in the same tick new steering and gas released (R063 lost its finish this way).
    let respawn_at = sim.snapshot().unwrap().race_time_ms as i32 + 10;
    sim.push_input(Input::Switch { action: InputAction::Respawn, pressed: true }).unwrap();
    sim.push_input(Input::Steer(1.0)).unwrap();
    sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed: false }).unwrap();
    sim.step(1).unwrap();
    sim.step(1).unwrap();
    assert_eq!(sim.snapshot().unwrap().respawn_count, 1);

    let events = sim.inputs().unwrap();
    let reissue: Vec<(u8, i32)> =
        events.iter().filter(|e| e.time_ms == respawn_at + 10).map(|e| (e.action, e.analog)).collect();
    assert!(
        !reissue.iter().any(|&(a, _)| a == tmf_physics_sys::FV_ACTION_ACCELERATE),
        "released gas must not be re-pressed: {reissue:?}"
    );
    assert!(
        reissue.contains(&(tmf_physics_sys::FV_ACTION_STEER, tmf_physics_sys::FV_ANALOG_SCALE)),
        "latest steering re-issued: {reissue:?}"
    );
    assert!(sim.raw_state().steering > 0.0);
    assert_eq!(sim.raw_state().accelerate, 0.0);
}

#[test]
fn live_inputs_replay_bit_exactly_from_start() {
    let Some((packs, replay, _)) = data() else { return };
    let mut sim = ForeverSimulation::open(&packs, &replay, Mode::Live).unwrap();

    // Drive live: inputs between the ticks, as they would arrive from the window.
    let script: &[(u32, Input)] = &[
        (3, Input::Switch { action: InputAction::Accelerate, pressed: true }),
        (120, Input::Steer(-0.6)),
        (40, Input::Steer(0.0)),
        (25, Input::Switch { action: InputAction::SteerRight, pressed: true }),
        (30, Input::Switch { action: InputAction::SteerRight, pressed: false }),
        (60, Input::Switch { action: InputAction::Brake, pressed: true }),
        (15, Input::Switch { action: InputAction::Brake, pressed: false }),
    ];
    for (ticks_before, input) in script {
        sim.step(*ticks_before).unwrap();
        sim.push_input(*input).unwrap();
    }
    sim.step(200).unwrap();
    let live_end = *sim.raw_state();
    let recorded: Vec<FvInputEvent> = sim.inputs().unwrap();
    let total = live_end.tick as u32;

    // The same inputs as a timeline from the start: must end bit-identical.
    sim.restart().unwrap();
    sim.replace_all_inputs(&recorded).unwrap();
    sim.step(total).unwrap();
    assert_eq!(*sim.raw_state(), live_end, "replaying the live inputs must be bit-identical");

    // Control: with timestamp = current time (10 ms earlier) the run would not be reproducible.
    let shifted: Vec<FvInputEvent> = recorded
        .iter()
        .map(|e| {
            let mut e = *e;
            if e.action != tmf_physics_sys::FV_ACTION_RACE_RUNNING {
                e.time_ms -= 10;
            }
            e
        })
        .collect();
    sim.restart().unwrap();
    sim.replace_all_inputs(&shifted).unwrap();
    sim.step(total).unwrap();
    assert_ne!(sim.raw_state().car.position, live_end.car.position, "control must differ");
}

#[test]
fn render_scene_is_consistent() {
    let Some((packs, replay, _)) = data() else { return };
    let sim = ForeverSimulation::open(&packs, &replay, Mode::Replay).unwrap();
    let scene = sim.render_scene().unwrap();
    assert!(!scene.map_name.is_empty());
    assert!(!scene.meshes.is_empty() && !scene.instances.is_empty() && !scene.materials.is_empty());
    for inst in &scene.instances {
        assert!((inst.mesh as usize) < scene.meshes.len());
        assert!((inst.material as usize) < scene.materials.len());
        assert_eq!(inst.transform[3][3], 1.0);
    }
    for mesh in &scene.meshes {
        assert_eq!(mesh.indices.len() % 3, 0);
        assert!(mesh.indices.iter().all(|&i| (i as usize) < mesh.vertices.len()));
    }
}

fn quat_rotate(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    tmf_physics::quat_rotate(q, v)
}

fn apply(m: &[[f32; 4]; 4], p: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|r| m[0][r] * p[0] + m[1][r] * p[1] + m[2][r] * p[2] + m[3][r])
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

#[test]
fn car_model_matches_collision_ellipsoids_and_wheels() {
    let Some((packs, replay, _)) = data() else { return };
    let sim = ForeverSimulation::open(&packs, &replay, Mode::Replay).unwrap();
    assert!(sim.visual_errors().is_empty(), "{:?}", sim.visual_errors());
    let model = sim.car_model().unwrap().expect("car model");
    assert!(!model.meshes.is_empty() && !model.parts.is_empty());
    assert_eq!(model.mesh_uv1.len(), model.meshes.len());
    for p in &model.parts {
        assert!((p.mesh as usize) < model.meshes.len() && (p.material as usize) < model.materials.len());
        assert!(p.wheel.is_none_or(|w| w < 4), "{}", p.name);
        assert!(!p.spins || p.wheel.is_some(), "{}", p.name);
    }
    for m in &model.meshes {
        assert_eq!(m.indices.len() % 3, 0);
        assert!(m.indices.iter().all(|&i| (i as usize) < m.vertices.len()));
    }
    assert!(model.materials.iter().all(|m| !m.source_path.is_empty()), "material paths resolved");
    for i in 0..4 {
        assert!(model.parts.iter().any(|p| p.wheel == Some(i as u8) && p.spins && p.lod_level == 0), "wheel {i}");
        assert_eq!(model.wheels[i].front, i < 2);
    }

    // Finest LOD at rest vs. the bounding box of the collision ellipsoids.
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in model.parts.iter().filter(|p| p.visible && p.lod_level == 0) {
        let pivot = p.wheel.map_or([0.0; 3], |w| model.wheels[w as usize].pivot);
        for v in &model.meshes[p.mesh as usize].vertices {
            let q = apply(&p.transform, v.position);
            for a in 0..3 {
                lo[a] = lo[a].min(q[a] + pivot[a]);
                hi[a] = hi[a].max(q[a] + pivot[a]);
            }
        }
    }
    let length = hi[2] - lo[2];
    assert!((3.5..=4.6).contains(&length), "length {length} m");
    let (mut elo, mut ehi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for e in sim.local_car_ellipsoids() {
        let cols = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|c| quat_rotate(e.rotation, c));
        for a in 0..3 {
            let half = (0..3).map(|j| (cols[j][a] * e.radii[j]).powi(2)).sum::<f32>().sqrt();
            elo[a] = elo[a].min(e.center[a] - half);
            ehi[a] = ehi[a].max(e.center[a] + half);
        }
    }
    for a in 0..3 {
        assert!((lo[a] - elo[a]).abs() < 0.5 && (hi[a] - ehi[a]).abs() < 0.5, "axis {a}: {lo:?}..{hi:?} vs {elo:?}..{ehi:?}");
    }
    for (i, w) in model.wheels.iter().enumerate() {
        let d = sim.local_car_ellipsoids().iter().map(|e| dist(e.center, w.pivot)).fold(f32::MAX, f32::min);
        assert!(d < 0.02, "wheel {i}: {d} m from the ellipsoid");
        assert!((0.3..0.45).contains(&w.radius), "Rad {i}: Radius {}", w.radius);
    }
}

#[test]
fn race_cameras_follow_the_car_and_restart_cleanly() {
    let Some((packs, replay, _)) = data() else { return };
    let mut sim = ForeverSimulation::open(&packs, &replay, Mode::Replay).unwrap();
    let initial = (sim.race_camera(RaceCamera::Close), sim.race_camera(RaceCamera::Far));
    assert!(initial.0.is_some() && initial.1.is_some());
    assert!(sim.race_camera(RaceCamera::Cockpit).is_none(), "FV has no cockpit view");

    let mut snap = sim.snapshot().unwrap();
    for target in [1_000u64, 20_000, 40_000] {
        while snap.race_time_ms < target {
            snap = sim.step(1).unwrap();
        }
        let car = snap.car;
        let speed = car.linear_velocity.map(|x| x * x).iter().sum::<f32>().sqrt();
        let dir = car.linear_velocity.map(|x| x / speed);
        for which in [RaceCamera::Close, RaceCamera::Far] {
            let c = sim.race_camera(which).unwrap();
            let to_car = [0, 1, 2].map(|a| car.position[a] - c.position[a]);
            let d = dist(car.position, c.position);
            let behind = (0..3).map(|a| to_car[a] * dir[a]).sum::<f32>();
            let look = (0..3).map(|a| to_car[a] * c.forward[a]).sum::<f32>() / d;
            let qf = quat_rotate(c.rotation, [0.0, 0.0, 1.0]);
            assert!((3.0..12.0).contains(&d), "{which:?} t={target}: distance {d}");
            assert!(behind > 0.5 && -to_car[1] > 1.0, "{which:?} t={target}: behind {behind}, above {}", -to_car[1]);
            assert!(look > 0.85, "{which:?} t={target}: view {look}");
            assert!(dist(qf, c.forward) < 1e-3, "rotation and view direction agree");
            assert!(c.fov_deg > 30.0 && c.fov_deg < 120.0);
        }
        let wheels = sim.wheel_states().expect("wheel pose");
        assert!(wheels.iter().all(|w| (0.0..std::f32::consts::TAU).contains(&w.spin)));
        assert_eq!(wheels[2].steer, 0.0, "rear wheels do not steer");
    }

    sim.restart().unwrap();
    assert_eq!((sim.race_camera(RaceCamera::Close), sim.race_camera(RaceCamera::Far)), initial, "camera after restart");
    assert!(sim.wheel_states().unwrap().iter().all(|w| w.spin == 0.0 && w.steer == 0.0));
}

#[test]
fn wheel_slip_agrees_with_the_sliding_flag() {
    let Some((packs, replay, _)) = data() else { return };
    let mut sim = ForeverSimulation::open(&packs, &replay, Mode::Replay).unwrap();
    let (mut flagged, mut over_one, mut unflagged, mut ticks) = (0u32, 0u32, 0u32, 0u32);
    let (mut ratios, mut speeds) = (Vec::new(), Vec::new());
    let mut snap = sim.snapshot().unwrap();
    while !snap.race_completed {
        snap = sim.step(1).unwrap();
        let slip = sim.wheel_slip().expect("wheel slip");
        let ground = sim.wheel_ground().unwrap();
        ticks += 1;
        for i in 0..4 {
            let (ratio, speed) = (slip[i].ratio, slip[i].speed);
            assert!(ratio.is_finite() && ratio >= 0.0 && speed.is_finite() && speed >= 0.0, "wheel {i}: {:?}", slip[i]);
            if ground[i].0 == u16::MAX {
                assert_eq!((ratio, speed), (0.0, 0.0), "no contact, wheel {i}");
                continue;
            }
            ratios.push(ratio);
            speeds.push(speed);
            flagged += u32::from(ground[i].1);
            if ratio > 1.0 {
                over_one += 1;
                unflagged += u32::from(!ground[i].1);
            }
        }
    }
    let pct = |v: &mut Vec<f32>, f: f32| {
        v.sort_by(|a, b| a.total_cmp(b));
        v[((v.len() - 1) as f32 * f) as usize]
    };
    eprintln!(
        "ticks {ticks}, wheel-ticks with contact {}, flagged {flagged}, ratio > 1 in {over_one} (without flag {unflagged})",
        ratios.len()
    );
    eprintln!(
        "ratio: median {:.3} p90 {:.1} p99 {:.1}; speed m/s: median {:.3} p90 {:.3} p99 {:.3} max {:.3}",
        pct(&mut ratios, 0.5),
        pct(&mut ratios, 0.9),
        pct(&mut ratios, 0.99),
        pct(&mut speeds, 0.5),
        pct(&mut speeds, 0.9),
        pct(&mut speeds, 0.99),
        pct(&mut speeds, 1.0)
    );
    assert_eq!(unflagged, 0, "a ratio above 1 is always a sliding wheel");
    assert!(over_one > 0, "the replay slides, so some wheel must exceed the limit");
    assert!(flagged >= over_one);
}

#[test]
fn writing_back_the_motion_changes_nothing() {
    let Some((packs, replay, expected)) = data() else { return };
    let mut plain = ForeverSimulation::open(&packs, &replay, Mode::Replay).unwrap();
    let mut touched = ForeverSimulation::open(&packs, &replay, Mode::Replay).unwrap();
    loop {
        let motion = touched.motion().unwrap();
        touched.set_motion(&motion).unwrap();
        let (a, b) = (plain.step(1).unwrap(), touched.step(1).unwrap());
        assert_eq!(plain.raw_state(), touched.raw_state(), "tick {}", a.tick);
        if a.race_completed {
            assert_eq!(b.finish_time_ms, Some(expected));
            break;
        }
        assert!(plain.remaining_ticks() > 0);
    }
}

#[test]
fn a_jump_collects_no_checkpoint_on_the_way_and_stays_calm() {
    let Some((packs, replay, _)) = data() else { return };
    // Where the recorded run is half a second after its first checkpoint.
    let mut guide = ForeverSimulation::open(&packs, &replay, Mode::Replay).unwrap();
    while guide.step(1).unwrap().checkpoints_collected == 0 {
        assert!(guide.remaining_ticks() > 0, "the track has no checkpoint");
    }
    guide.step(50).unwrap();
    let target = guide.motion().unwrap();
    let speed = |m: &CarMotion| dist(m.velocity, [0.0; 3]);

    let mut sim = ForeverSimulation::open(&packs, &replay, Mode::Live).unwrap();
    sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed: true }).unwrap();
    sim.step(100).unwrap();
    let from = sim.motion().unwrap();
    assert!(dist(from.position, target.position) > 20.0);
    sim.set_motion(&target).unwrap();
    assert_eq!(sim.motion().unwrap().position, target.position);
    for tick in 1..=30 {
        let snap = sim.step(1).unwrap();
        assert_eq!(snap.checkpoints_collected, 0, "tick {tick} after the jump");
        let m = sim.motion().unwrap();
        assert!((speed(&m) - speed(&target)).abs() < 5.0, "tick {tick}: {} -> {} m/s", speed(&target), speed(&m));
        assert!(dist(m.angular_velocity, target.angular_velocity) < 5.0, "tick {tick}: {:?}", m.angular_velocity);
    }
}

#[test]
fn a_push_moves_the_car_and_bad_motions_are_refused() {
    let Some((packs, replay, _)) = data() else { return };
    let mut sim = ForeverSimulation::open(&packs, &replay, Mode::Live).unwrap();
    sim.step(100).unwrap();
    let before = sim.motion().unwrap();
    let mut pushed = before;
    pushed.velocity[1] += 10.0;
    sim.set_motion(&pushed).unwrap();
    sim.step(1).unwrap();
    let rise = sim.motion().unwrap().position[1] - before.position[1];
    assert!((0.08..0.12).contains(&rise), "10 m/s for one tick: {rise} m");

    let state = *sim.raw_state();
    assert!(sim.set_motion(&CarMotion { velocity: [f32::NAN; 3], ..before }).is_err());
    assert!(sim.set_motion(&CarMotion { rotation: [0.0; 4], ..before }).is_err());
    assert_eq!(*sim.raw_state(), state);

    let body = sim.car_body().unwrap();
    assert!(body.mass > 0.0 && body.inverse_inertia.iter().all(|i| *i > 0.0), "{body:?}");
    eprintln!("{body:?}");
}
