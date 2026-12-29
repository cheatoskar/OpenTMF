//! Acceptance tests against real game data (TMUF packs + testdata/C15-Speed_4869.Replay.Gbx).
//! Run with `cargo test -p tmf-replay -- --ignored`.

use std::path::{Path, PathBuf};

use tmf_physics::ForeverSimulation;
use tmf_physics::sandbox::FvInputEvent;
use tmf_physics_sys as sys;
use tmf_replay::samples::{SAMPLE_SIZE, VehicleBytes};
use tmf_replay::{
    GhostLoader, GhostSource, GhostTrack, Player, ReplayFile, ReplayStore, RunRecorder, SplitComparer, TOOL_NAME,
};
use tmf_scene::{Input, InputAction, Mode, SimSnapshot, Simulation};

const FINISH_MS: u32 = 48_690;

fn data() -> (PathBuf, PathBuf) {
    let packs = tmf_paths::find_packs(None).expect("packs missing (set TMF_PACKS)");
    let replay = std::env::var_os("TMF_TEST_REPLAY")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/C15-Speed_4869.Replay.Gbx"));
    assert!(packs.join("packlist.dat").is_file(), "packs missing: {}", packs.display());
    assert!(replay.is_file(), "test replay missing: {}", replay.display());
    (packs, replay)
}

fn temp_store(name: &str) -> ReplayStore {
    let dir = std::env::temp_dir().join(format!("tmf-replay-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    ReplayStore::new(dir)
}

fn rot_close(a: [f32; 4], b: [f32; 4]) -> bool {
    let dot: f32 = (0..4).map(|i| a[i] * b[i]).sum();
    dot.abs() > 1.0 - 1e-6
}

/// Simulates the replay and returns the snapshots at the given ticks.
fn reference_snapshots(packs: &Path, replay: &Path, ticks: &[u64]) -> Vec<SimSnapshot> {
    let mut sim = ForeverSimulation::open(packs, replay, Mode::Replay).unwrap();
    let mut out = Vec::new();
    let mut snap = sim.snapshot().unwrap();
    for &t in ticks {
        while snap.tick < t {
            snap = sim.step(1).unwrap();
        }
        out.push(snap.clone());
    }
    out
}

#[test]
#[ignore = "needs packs and test replay"]
fn ghost_from_replay_matches_simulation() {
    let (packs, replay) = data();
    let t0 = std::time::Instant::now();
    let ghost = GhostTrack::from_replay(&packs, &replay).unwrap();
    eprintln!("Ghost: {} Ticks in {:?}, {} KB", ghost.ticks.len(), t0.elapsed(), ghost.sample_bytes() / 1024);
    assert_eq!(ghost.finish_ms, Some(FINISH_MS));
    assert_eq!(ghost.duration_ms(), FINISH_MS);

    // Splits equal the checkpoint times the game stored in the ghost.
    let file = ReplayFile::read_path(&replay).unwrap();
    let stored: Vec<u32> = file.ghost.checkpoints.iter().map(|c| c.0).collect();
    assert_eq!(ghost.checkpoint_ms, stored);

    let ticks = [0u64, 1, 123, 2000, 3700, 4868, 4869];
    let snaps = reference_snapshots(&packs, &replay, &ticks);
    for s in &snaps {
        let p = ghost.pose_at(s.race_time_ms as f64).unwrap();
        assert_eq!(p.position, s.car.position, "Position bei {} ms", s.race_time_ms);
        assert!(rot_close(p.rotation, s.car.rotation), "Rotation bei {} ms", s.race_time_ms);
        assert_eq!(p.velocity, s.car.linear_velocity);
        assert_eq!(p.rpm, s.car.rpm);
        assert_eq!(p.gear, s.car.gear);
    }
    // Between two ticks: halfway point.
    let mid = ghost.pose_at(1235.0).unwrap();
    let (a, b) = (ghost.pose_at(1230.0).unwrap(), ghost.pose_at(1240.0).unwrap());
    for i in 0..3 {
        assert!((mid.position[i] - (a.position[i] + b.position[i]) / 2.0).abs() < 1e-3);
    }
    // Clamped beyond the end.
    assert_eq!(ghost.pose_at(1e9).unwrap().position, ghost.pose_at(f64::from(FINISH_MS)).unwrap().position);
}

#[test]
#[ignore = "needs packs and test replay"]
fn ghost_loader_runs_in_background() {
    let (packs, replay) = data();
    let mut loader = GhostLoader::spawn(packs, replay);
    let mut seen_progress = 0.0f32;
    let ghost = loop {
        seen_progress = seen_progress.max(loader.progress());
        if let Some(r) = loader.try_take() {
            break r.unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    eprintln!("highest observed progress: {seen_progress}");
    assert_eq!(ghost.finish_ms, Some(FINISH_MS));
    assert!(loader.is_finished());
}

#[test]
#[ignore = "needs packs and test replay"]
fn ghost_from_recorded_samples_is_close_to_simulation() {
    let (packs, replay) = data();
    let t0 = std::time::Instant::now();
    let ghost = GhostTrack::from_recorded_samples(&replay).unwrap();
    eprintln!("Samples-Ghost: {} Samples in {:?}", ghost.ticks.len(), t0.elapsed());
    assert_eq!(ghost.source, GhostSource::RecordedSamples);
    assert_eq!(ghost.finish_ms, Some(FINISH_MS));
    assert_eq!(ghost.checkpoint_ms.last(), Some(&FINISH_MS));

    let ticks: Vec<u64> = (1..48).map(|i| i * 100 - 1).collect();
    let snaps = reference_snapshots(&packs, &replay, &ticks);
    let (mut max_pos, mut min_dot) = (0.0f32, 1.0f32);
    for s in &snaps {
        let p = ghost.pose_at(s.race_time_ms as f64).unwrap();
        let d = (0..3).map(|i| (p.position[i] - s.car.position[i]).powi(2)).sum::<f32>().sqrt();
        max_pos = max_pos.max(d);
        let dot: f32 = (0..4).map(|i| p.rotation[i] * s.car.rotation[i]).sum::<f32>().abs();
        min_dot = min_dot.min(dot);
    }
    eprintln!("Samples vs simulation: max. position deviation {max_pos} m, min |dot| rotation {min_dot}");
    assert!(max_pos < 1e-3, "positions of the samples deviate: {max_pos} m");
    assert!(min_dot > 0.9999, "rotation of the samples deviates: {min_dot}");
}

/// Drives a live simulation with the test replay's inputs through `push_input`, like a player would.
fn drive_live(sim: &mut ForeverSimulation, events: &[FvInputEvent], mut each: impl FnMut(&SimSnapshot)) -> SimSnapshot {
    let mut snap = sim.restart().unwrap();
    each(&snap);
    let mut next = 0;
    while !snap.race_completed {
        assert!(snap.race_time_ms < 60_000, "live run does not reach the finish");
        // An event stamped T acts on the tick ending at T: push it while the sim is at T - 10.
        while next < events.len() && i64::from(events[next].time_ms) <= snap.race_time_ms as i64 + 10 {
            let e = events[next];
            next += 1;
            let input = match e.action {
                sys::FV_ACTION_RACE_RUNNING | sys::FV_ACTION_FINISH_LINE => continue,
                sys::FV_ACTION_STEER => Input::Steer(e.analog as f32 / sys::FV_ANALOG_SCALE as f32),
                sys::FV_ACTION_ACCELERATE | sys::FV_ACTION_BRAKE | sys::FV_ACTION_STEER_LEFT | sys::FV_ACTION_STEER_RIGHT => {
                    let action = match e.action {
                        sys::FV_ACTION_ACCELERATE => InputAction::Accelerate,
                        sys::FV_ACTION_BRAKE => InputAction::Brake,
                        sys::FV_ACTION_STEER_LEFT => InputAction::SteerLeft,
                        _ => InputAction::SteerRight,
                    };
                    Input::Switch { action, pressed: e.switch_state == sys::FV_SWITCH_PRESSED }
                }
                other => panic!("action {other} not expected in the test replay"),
            };
            assert_eq!(i64::from(e.time_ms), snap.race_time_ms as i64 + 10, "event not on the tick grid");
            sim.push_input(input).unwrap();
        }
        snap = sim.step(1).unwrap();
        each(&snap);
    }
    snap
}

#[test]
#[ignore = "needs packs and test replay"]
fn live_run_written_as_replay_replays_bit_exactly() {
    let (packs, replay) = data();
    let recorded = ForeverSimulation::open(&packs, &replay, Mode::Replay).unwrap().inputs().unwrap();
    let reference = GhostTrack::from_replay(&packs, &replay).unwrap();

    let mut live = ForeverSimulation::open(&packs, &replay, Mode::Live).unwrap();
    let store = temp_store("roundtrip");
    let player = Player { nickname: "$f00Test$zFahrer".into(), login: "testlogin".into(), ..Default::default() };
    let mut rec = RunRecorder::new(store.clone(), player, &replay).unwrap();
    let mut splits = SplitComparer::new(&reference);
    let mut split_count = 0;
    let end = drive_live(&mut live, &recorded, |s| {
        rec.observe(s);
        if let Some(d) = splits.observe(s) {
            assert_eq!(d.diff_ms, 0, "same inputs, same split time");
            split_count += 1;
        }
    });
    assert_eq!(end.finish_time_ms, Some(FINISH_MS), "live run with the replay inputs");
    assert_eq!(split_count, reference.checkpoint_ms.len());
    let live_state = *live.raw_state();

    let run = rec.finish(&live).unwrap().expect("finish reached");
    assert_eq!(run.finish_ms, FINISH_MS);
    assert_eq!(run.previous_best_ms, None);
    let path = run.autosaved.clone().expect("first autosave");
    assert!(path.starts_with(store.autosave_dir()));
    eprintln!("written: {} ({} B)", path.display(), run.replay.len());

    // (a) ForeverSimulation loads the file and recomputes the run bit for bit.
    let mut back = ForeverSimulation::open(&packs, &path, Mode::Replay).unwrap();
    let mut snap = back.snapshot().unwrap();
    while !snap.race_completed {
        assert!(back.remaining_ticks() > 0, "written replay ends without finish");
        snap = back.step(1).unwrap();
    }
    assert_eq!(snap.finish_time_ms, Some(FINISH_MS));
    assert_eq!(back.raw_state().car, live_state.car, "final car state bit-identical");
    assert_eq!(back.raw_state().tick, live_state.tick);

    // (b) tmf-library reads the header.
    let meta = std::fs::metadata(&path).unwrap();
    let rec_entry = tmf_library::read_record(tmf_library::FileMeta {
        path: path.to_string_lossy().into_owned(),
        size: meta.len(),
        mtime_ns: 0,
    });
    let tmf_library::Record::Replay(entry) = rec_entry else { panic!("not a replay record: {rec_entry:?}") };
    assert_eq!(entry.map_uid, "n4QZfCzSzwMxsY2ILHFUEEipjtg");
    assert_eq!(entry.time_ms, Some(FINISH_MS));
    assert_eq!(entry.player_raw, "$f00Test$zFahrer");
    assert_eq!(entry.player_clean, "TestFahrer");
    assert_eq!(entry.login, "testlogin");
    assert!(entry.autosave);

    // Own reader: tool marker, ghost data, samples on the game's grid.
    let file = ReplayFile::read_path(&path).unwrap();
    assert!(!file.xml.as_deref().unwrap().contains("<tool"), "header XML shaped like the game's");
    assert_eq!(file.ghost.inputs.as_ref().unwrap().tail_string_a, format!("{TOOL_NAME}.{}", tmf_replay::TOOL_VERSION));
    assert_eq!(file.ghost.race_time_ms, Some(FINISH_MS));
    assert_eq!(file.ghost.checkpoints.iter().map(|c| c.0).collect::<Vec<_>>(), reference.checkpoint_ms);
    let inputs = file.ghost.inputs.as_ref().unwrap();
    assert_eq!(inputs.duration_ms, FINISH_MS);
    let samples_ghost = GhostTrack::from_recorded_samples(&path).unwrap();
    for t in [0.0, 990.0, 25_990.0, 48_590.0] {
        assert_eq!(samples_ghost.pose_at(t).unwrap().position, reference.pose_at(t).unwrap().position, "{t} ms");
    }

    // Same time again: the autosave is kept (only a faster run replaces it).
    let mut rec2 = RunRecorder::new(store.clone(), Player::default(), &replay).unwrap();
    drive_live(&mut live, &recorded, |s| {
        rec2.observe(s);
    });
    let again = rec2.finish(&live).unwrap().unwrap();
    assert_eq!(again.previous_best_ms, Some(FINISH_MS));
    assert!(again.autosaved.is_none(), "an equally fast run must not replace the autosave");
    let manual = rec2.save_as(&live, &rec2.default_name()).unwrap();
    assert!(manual.starts_with(store.root()) && !manual.starts_with(store.autosave_dir()));

    let _ = std::fs::remove_dir_all(store.root());
}

#[test]
#[ignore = "needs packs and test replay"]
fn unfinished_run_is_loadable() {
    let (packs, replay) = data();
    let mut live = ForeverSimulation::open(&packs, &replay, Mode::Live).unwrap();
    let store = temp_store("dnf");
    let mut rec = RunRecorder::new(store.clone(), Player::default(), &replay).unwrap();
    rec.observe(&live.restart().unwrap());
    live.push_input(Input::Switch { action: InputAction::Accelerate, pressed: true }).unwrap();
    for i in 0..300 {
        if i == 100 {
            live.push_input(Input::Steer(-0.5)).unwrap();
        }
        let s = live.step(1).unwrap();
        rec.observe(&s);
    }
    let end = *live.raw_state();
    assert!(rec.finish(&live).unwrap().is_none());
    let path = rec.save_as(&live, "unfinished").unwrap();
    let mut back = ForeverSimulation::open(&packs, &path, Mode::Replay).unwrap();
    back.step(300).unwrap();
    assert_eq!(back.raw_state().car, end.car);
    // In the MediaTracker it has no time and its car goes when the run ends.
    let g = tmf_replay::imported::Imported::read(&path).unwrap().remove(0);
    assert_eq!(g.race_time_ms, None);
    let ends = g.path.duration();
    assert!((2.9..=3.2).contains(&ends), "{ends}");
    let near = g.path.pose_at(2900.0).unwrap().position;
    // A tenth of a second before the end.
    assert!(near.iter().zip(end.car.position).all(|(a, b)| (a - b).abs() < 6.0), "{near:?} {:?}", end.car.position);
    assert!(g.path.pose_at(f64::from(ends) * 1000.0 + 10.0).is_none());
    let again = tmf_replay::imported::Imported::from_block(g.raw.clone()).unwrap();
    assert_eq!((again.name, again.race_time_ms, again.path.duration()), (g.name, None, ends));
    let _ = std::fs::remove_dir_all(store.root());
}

#[test]
#[ignore = "needs packs and test replay"]
fn ghost_skin_chunk_is_read() {
    let (_, replay) = data();
    let f = ReplayFile::read_path(&replay).unwrap();
    // C15 was driven with the default skin: empty skin reference, avatar = flag.
    assert!(f.ghost.skins.is_empty(), "{:?}", f.ghost.skins);
    assert_eq!(f.ghost.avatar, r"Skins\Avatars\Flags\GER.dds");
}

fn assert_round_trip(packs: &Path, replay: &Path, drive: tmf_replay::roundtrip::Drive) {
    let out = std::env::temp_dir().join(format!("tmf-replay-roundtrip-{}-{drive:?}", std::process::id()));
    let r = tmf_replay::roundtrip::roundtrip(packs, replay, &out, "rt", drive).unwrap();
    assert_eq!(r.original.finish_ms, r.written.finish_ms, "{}", replay.display());
    if replay.file_name().is_some_and(|n| n.to_string_lossy().starts_with("C15")) {
        assert_eq!(r.written.finish_ms, Some(FINISH_MS));
    }
    assert_eq!(r.original.checkpoints, r.written.checkpoints, "{}", replay.display());
    assert!(r.state_equal(), "{}: final state deviates", replay.display());
    assert_eq!(r.header_differences(), Vec::<String>::new(), "{}", replay.display());
    let _ = std::fs::remove_dir_all(out);
}

#[test]
#[ignore = "needs packs and test replay"]
fn c15_round_trip_replay_and_live() {
    let (packs, replay) = data();
    for drive in [tmf_replay::roundtrip::Drive::Replay, tmf_replay::roundtrip::Drive::Live] {
        assert_round_trip(&packs, &replay, drive);
    }
}

/// Extra replays: `TMF_ROUNDTRIP_REPLAYS=<path>;<path>` (platform path separator), Replay mode.
#[test]
#[ignore = "needs packs and replays from TMF_ROUNDTRIP_REPLAYS"]
fn listed_replays_round_trip() {
    let (packs, _) = data();
    let Some(list) = std::env::var_os("TMF_ROUNDTRIP_REPLAYS") else { return };
    for p in std::env::split_paths(&list) {
        assert_round_trip(&packs, &p, tmf_replay::roundtrip::Drive::Replay);
    }
}

/// Our vehicle state bytes, recorded from FV, against the game's samples of the same run.
#[test]
#[ignore = "needs packs and test replay"]
fn vehicle_bytes_match_game_samples() {
    let (packs, replay) = data();
    let game = ReplayFile::read_path(&replay).unwrap();
    let gs = game.ghost.samples.as_ref().unwrap();

    // Game samples keep all 61 bytes through decode/encode.
    for i in 0..gs.count() {
        let t = tmf_replay::samples::decode(gs.sample(i)).unwrap();
        assert_eq!(&tmf_replay::samples::encode(&t)[22..], &gs.sample(i)[22..], "Sample {i}");
    }

    let store = temp_store("vehicle");
    let mut rec = RunRecorder::new(store.clone(), Player::default(), &replay).unwrap();
    rec.set_autosave(false);
    let mut sim = ForeverSimulation::open(&packs, &replay, Mode::Replay).unwrap();
    let mut snap = sim.snapshot().unwrap();
    rec.observe_sim(&snap, &sim);
    while !snap.race_completed {
        snap = sim.step(1).unwrap();
        rec.observe_sim(&snap, &sim);
    }
    let run = rec.finish(&sim).unwrap().unwrap();
    let ours = ReplayFile::parse(&run.replay).unwrap();
    let os = ours.ghost.samples.as_ref().unwrap();
    assert_eq!(os.sample(0), gs.sample(0), "Startsample");

    let n = os.count().min(gs.count());
    let mut exact = [0usize; 39];
    let mut head = [0usize; 22];
    let (mut fwd, mut side, mut ang, mut wsteer) = (0f32, 0f32, 0f32, 0u8);
    for i in 1..n {
        let vehicle = |x: &[u8]| VehicleBytes(x[22..].try_into().unwrap());
        let (a, b) = (vehicle(os.sample(i)), vehicle(gs.sample(i)));
        for (k, e) in exact.iter_mut().enumerate() {
            *e += usize::from(a.0[k] == b.0[k]);
        }
        fwd = fwd.max((a.forward_speed() - b.forward_speed()).abs());
        side = side.max((a.side_speed() - b.side_speed()).abs());
        let (wa, wb) = (a.angular_velocity(), b.angular_velocity());
        for (h, (x, y)) in head.iter_mut().zip(os.sample(i).iter().zip(gs.sample(i))) {
            *h += usize::from(x == y);
        }
        ang = ang.max((0..3).map(|j| (wa[j] - wb[j]).abs()).fold(0.0, f32::max));
        wsteer = wsteer.max(a.0[26].abs_diff(b.0[26]));
    }
    eprintln!("Byte hits 0..22 of {}: {:?}", n - 1, head.map(|e| e * 100 / (n - 1)));
    eprintln!("Byte hits 22..61 of {}: {:?}", n - 1, exact.map(|e| e * 100 / (n - 1)));
    eprintln!("max. deviation: forward {fwd} m/s, lateral {side} m/s, turn rate {ang} rad/s, wheel steer {wsteer}");
    // Exact: angular velocity, speeds in the car frame, rpm (0..10), steering, gas, brake, first event
    // byte (18..22), surfaces (28, 30, 32, 34), contact bits; position (0..12).
    for (k, &h) in head.iter().enumerate().take(12) {
        assert_eq!(h, n - 1, "Byte {k}");
    }
    for k in [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 18, 19, 20, 21, 28, 30, 32, 34] {
        assert_eq!(exact[k], n - 1, "Byte {}", 22 + k);
    }
    for i in 1..n {
        let (a, b) = (&os.sample(i)[22..], &gs.sample(i)[22..]);
        assert_eq!(a[36] & 0x80, b[36] & 0x80, "contact wheel 0, sample {i}");
        assert_eq!(a[37] & 0x2A, b[37] & 0x2A, "contact wheels 1-3, sample {i}");
    }
    assert!(fwd == 0.0 && side == 0.0 && ang == 0.0);
    assert!(wsteer <= 1, "wheel steer (steering delay reproduced)");
    let _ = std::fs::remove_dir_all(store.root());
}

/// Like the game, the file keeps the samples after the finish; FV still replays it to the same time.
#[test]
#[ignore = "needs packs and test replay"]
fn post_finish_samples_are_written() {
    let (packs, replay) = data();
    let recorded = ForeverSimulation::open(&packs, &replay, Mode::Replay).unwrap().inputs().unwrap();
    let store = temp_store("tail");
    let mut rec = RunRecorder::new(store.clone(), Player::default(), &replay).unwrap();
    let mut live = ForeverSimulation::open(&packs, &replay, Mode::Live).unwrap();
    drive_live(&mut live, &recorded, |s| {
        rec.observe(s);
    });
    let first = rec.finish(&live).unwrap().unwrap();
    let path = first.autosaved.clone().unwrap();
    let before = ReplayFile::read_path(&path).unwrap().ghost.samples.unwrap().count();
    assert_eq!(before, (FINISH_MS as usize + 10) / 100 + 1);
    // The car rolls on; the tail is written automatically 3 s after the finish.
    for _ in 0..400 {
        let s = live.step(1).unwrap();
        rec.observe_sim(&s, &live);
    }
    let file = ReplayFile::read_path(&path).unwrap();
    let after = file.ghost.samples.as_ref().unwrap().count();
    assert_eq!(after, (FINISH_MS + tmf_replay::recorder::POST_FINISH_MS + 10) as usize / 100 + 1);
    assert_eq!(file.ghost.race_time_ms, Some(FINISH_MS));
    assert_eq!(file.ghost.inputs.as_ref().unwrap().duration_ms, FINISH_MS);
    assert!(rec.finish_tail().unwrap().is_none(), "only once");
    let mut back = ForeverSimulation::open(&packs, &path, Mode::Replay).unwrap();
    let mut snap = back.snapshot().unwrap();
    while !snap.race_completed && back.remaining_ticks() > 0 {
        snap = back.step(1).unwrap();
    }
    assert_eq!(snap.finish_time_ms, Some(FINISH_MS));
    let _ = std::fs::remove_dir_all(store.root());
}

/// Chunks the game writes and we used to leave out or fill with placeholders.
#[test]
#[ignore = "needs packs and test replay"]
fn written_chunks_match_the_game_layout() {
    let (packs, replay) = data();
    let store = temp_store("layout");
    let game = ReplayFile::read_path(&replay).unwrap();
    let player = Player::from_replay(&game, game.info.as_ref().unwrap());
    assert_eq!(player.avatar, r"Skins\Avatars\Flags\GER.dds");
    let mut rec = RunRecorder::new(store.clone(), player, &replay).unwrap();
    rec.set_autosave(false);
    // testdata is not inside a campaign folder; the game drove C15 from its campaign.
    rec.set_write_options(tmf_replay::writer::WriteOptions { context: 1, ..rec.write_options().clone() });
    let mut sim = ForeverSimulation::open(&packs, &replay, Mode::Replay).unwrap();
    let mut snap = sim.snapshot().unwrap();
    rec.observe_sim(&snap, &sim);
    while !snap.race_completed {
        snap = sim.step(1).unwrap();
        rec.observe_sim(&snap, &sim);
    }
    let run = rec.finish(&sim).unwrap().unwrap();
    let ours = ReplayFile::parse(&run.replay).unwrap();
    assert_eq!(ours.ghost.chunk_ids, game.ghost.chunk_ids, "ghost chunks in the same order");
    for id in [0x0309_2009, 0x0309_200C, 0x0309_2013, 0x0309_2014, 0x0309_2017] {
        assert_eq!(ours.ghost.raw_chunk(id), game.ghost.raw_chunk(id), "Chunk {id:08x}");
    }
    assert!(ours.xml.as_deref().unwrap().contains(r#"exever="2.11.26""#));
    let (a, b) = (ours.ghost.inputs.as_ref().unwrap(), game.ghost.inputs.as_ref().unwrap());
    // Deliberately our own identity and checksum 0, not the original's.
    assert_eq!(a.tail_string_a, format!("{TOOL_NAME}.{}", tmf_replay::TOOL_VERSION));
    assert_eq!(a.tail_bytes[0..4], [0; 4]);
    assert_eq!(a.tail_string_b, b.tail_string_b, "race parameters (campaign, 1 lap)");
    assert_eq!(a.tail_bytes[4..8], b.tail_bytes[4..8], "OsKind");
    let _ = std::fs::remove_dir_all(store.root());
}

#[test]
fn sample_size_is_the_game_layout() {
    assert_eq!(SAMPLE_SIZE, 61);
    assert_eq!(VehicleBytes::default().0.len(), 39);
}

/// FUNKTIONSUMFANG 7.11 and 2.10: a live run written by the recorder (with the post-finish samples)
/// has exactly the container shape of the game's C15 replay and consistent redundant fields, and
/// lands in the local best times. `TMF_KEEP_WRITTEN=<dir>` keeps the file for external parsers.
#[test]
#[ignore = "needs packs and test replay"]
fn written_replay_has_the_game_shape_and_enters_the_records() {
    use tmf_replay::conformance::{consistency, differences, structure};
    use tmf_replay::records::{FILE_NAME, RecordStore};

    let (packs, replay) = data();
    let game_bytes = std::fs::read(&replay).unwrap();
    let game = ReplayFile::parse(&game_bytes).unwrap();
    let recorded = ForeverSimulation::open(&packs, &replay, Mode::Replay).unwrap().inputs().unwrap();
    let store = temp_store("shape");
    let records = RecordStore::new(store.root().join(FILE_NAME));
    let mut rec = RunRecorder::new(store.clone(), Player::from_replay(&game, game.info.as_ref().unwrap()), &replay).unwrap();
    rec.set_records(Some(records.clone()));

    let mut live = ForeverSimulation::open(&packs, &replay, Mode::Live).unwrap();
    tmf_replay::roundtrip::drive_live(&mut live, &recorded, u64::MAX, |sim, s| {
        rec.observe_sim(s, sim);
    })
    .unwrap();
    let run = rec.finish(&live).unwrap().unwrap();
    let update = run.record.clone().expect("best time recorded");
    assert!(update.is_new_best());
    assert_eq!(update.previous_best_ms, None);
    for _ in 0..400 {
        let s = live.step(1).unwrap();
        rec.observe_sim(&s, &live);
    }
    let path = run.autosaved.clone().unwrap();
    let ours = std::fs::read(&path).unwrap();

    let diffs = differences(&structure(&game_bytes).unwrap(), &structure(&ours).unwrap());
    assert!(diffs.is_empty(), "shape differs from the game: {diffs:#?}");
    assert_eq!(consistency(&game_bytes).unwrap(), Vec::<String>::new(), "rules hold for the original");
    assert_eq!(consistency(&ours).unwrap(), Vec::<String>::new());
    let samples = ReplayFile::parse(&ours).unwrap().ghost.samples.unwrap().count();
    assert_eq!(samples, (FINISH_MS + tmf_replay::recorder::POST_FINISH_MS + 10) as usize / 100 + 1, "post-finish tail");

    let best = records.best("n4QZfCzSzwMxsY2ILHFUEEipjtg").unwrap().unwrap();
    assert_eq!(best.finish_ms, FINISH_MS);
    assert_eq!(best.replay.as_deref(), Some(path.as_path()));
    assert_eq!(best.checkpoints, game.ghost.checkpoints.iter().map(|c| c.0).collect::<Vec<_>>());
    assert!(!best.login.is_empty(), "record carries the player login");

    // Same time again: kept as second place, autosave and best unchanged.
    tmf_replay::roundtrip::drive_live(&mut live, &recorded, u64::MAX, |sim, s| {
        rec.observe_sim(s, sim);
    })
    .unwrap();
    let again = rec.finish(&live).unwrap().unwrap();
    assert_eq!(again.record.as_ref().unwrap().rank, Some(1));
    assert_eq!(again.record.as_ref().unwrap().previous_best_ms, Some(FINISH_MS));
    assert!(again.autosaved.is_none());
    let track = records.track("n4QZfCzSzwMxsY2ILHFUEEipjtg").unwrap();
    assert_eq!(track.len(), 2);
    assert_eq!(track[1].replay, None);

    // A records file that does not know the existing autosave takes it over first.
    let fresh = RecordStore::new(store.root().join("fresh").join(FILE_NAME));
    rec.set_records(Some(fresh.clone()));
    tmf_replay::roundtrip::drive_live(&mut live, &recorded, u64::MAX, |sim, s| {
        rec.observe_sim(s, sim);
    })
    .unwrap();
    let third = rec.finish(&live).unwrap().unwrap().record.unwrap();
    assert_eq!(third.previous_best_ms, Some(FINISH_MS));
    assert_eq!(third.rank, Some(1));
    let imported = fresh.best("n4QZfCzSzwMxsY2ILHFUEEipjtg").unwrap().unwrap();
    assert_eq!(imported.replay.as_deref(), Some(path.as_path()));
    assert_eq!(imported.checkpoints, best.checkpoints);

    if let Ok(dir) = std::env::var("TMF_KEEP_WRITTEN") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(Path::new(&dir).join("written_C15_live.Replay.Gbx"), &ours).unwrap();
    }
    let _ = std::fs::remove_dir_all(store.root());
}

/// Frames that advance several ticks at once (the client steps as many ticks as the frame time asks for):
/// the file must still parse and replay to a finish.
#[test]
#[ignore = "needs packs and test replay"]
fn multi_tick_steps_write_a_loadable_file() {
    let (packs, replay) = data();
    let recorded = ForeverSimulation::open(&packs, &replay, Mode::Replay).unwrap().inputs().unwrap();
    for k in [2u32, 3, 7] {
        let store = temp_store(&format!("multi{k}"));
        let mut rec = RunRecorder::new(store.clone(), Player::default(), &replay).unwrap();
        let mut live = ForeverSimulation::open(&packs, &replay, Mode::Live).unwrap();
        if let Ok(s) = live.snapshot() {
            rec.observe_sim(&s, &live);
        }
        let mut snap = live.restart().unwrap();
        rec.observe_sim(&snap, &live);
        let mut next = 0;
        while !snap.race_completed {
            if snap.race_time_ms >= 60_000 {
                break;
            }
            while next < recorded.len() && i64::from(recorded[next].time_ms) <= snap.race_time_ms as i64 + 10 {
                let e = recorded[next];
                next += 1;
                let input = match e.action {
                    sys::FV_ACTION_STEER => Input::Steer(e.analog as f32 / sys::FV_ANALOG_SCALE as f32),
                    sys::FV_ACTION_ACCELERATE => Input::Switch { action: InputAction::Accelerate, pressed: e.switch_state == sys::FV_SWITCH_PRESSED },
                    sys::FV_ACTION_BRAKE => Input::Switch { action: InputAction::Brake, pressed: e.switch_state == sys::FV_SWITCH_PRESSED },
                    _ => continue,
                };
                live.push_input(input).unwrap();
            }
            snap = live.step(k).unwrap();
            rec.observe_sim(&snap, &live);
        }
        for _ in 0..40 {
            let s = live.step(k).unwrap();
            rec.observe_sim(&s, &live);
        }
        let finished = rec.finish(&live).unwrap();
        eprintln!("k={k}: finish {:?}", finished.as_ref().map(|r| r.finish_ms));
        rec.finish_tail().unwrap();
        let path = match &finished {
            Some(r) => r.autosaved.clone().unwrap(),
            None => rec.save_as(&live, "multi").unwrap(),
        };
        let file = ReplayFile::read_path(&path).unwrap_or_else(|e| panic!("k={k}: {e}"));
        assert!(file.ghost.samples.as_ref().unwrap().count() > 400);
        let mut back = ForeverSimulation::open(&packs, &path, Mode::Replay).unwrap();
        let mut b = back.snapshot().unwrap();
        while !b.race_completed && back.remaining_ticks() > 0 {
            b = back.step(1).unwrap();
        }
        if let Some(r) = &finished {
            assert_eq!(b.finish_time_ms, Some(r.finish_ms), "k={k}");
        }
        let _ = std::fs::remove_dir_all(store.root());
    }
}

fn campaigns() -> PathBuf {
    let packs = tmf_paths::find_packs(None).expect("packs missing (set TMF_PACKS)");
    packs.parent().unwrap().join("GameData").join("Tracks").join("Campaigns")
}

/// Every ghost of a campaign replay re-simulates to the time the file states; the ghosts are author, gold, silver,
/// bronze in file order. E04 of the Nations campaign carries the old null chunks 0x0309300E/0x03093011.
#[test]
#[ignore = "needs packs"]
fn campaign_ghosts_replay_to_their_stated_times() {
    let packs = tmf_paths::find_packs(None).expect("packs missing (set TMF_PACKS)");
    let nations = campaigns().join("Nations");
    for (rel, expect) in [
        ("White/A01-Race.Replay.gbx", Some([24_540, 25_870, 29_190, 38_030])),
        ("Black/E04-Obstacle.Replay.gbx", None),
    ] {
        // 2008 campaign replays have no input stream for FV (`replay_missing_ghost_buffer`): samples only.
        let simulate = expect.is_some();
        let path = nations.join(rel);
        let file = ReplayFile::read_path(&path).unwrap();
        assert_eq!(file.ghost_count(), 4, "{rel}");
        let times: Vec<u32> = file.ghosts().map(|g| g.race_time_ms.unwrap()).collect();
        assert!(times.windows(2).all(|w| w[0] < w[1]), "{rel}: ascending {times:?}");
        if let Some(e) = expect {
            assert_eq!(times, e);
        }
        for (n, &t) in times.iter().enumerate() {
            if simulate {
                let track = GhostTrack::from_replay_nth(&packs, &path, n, &tmf_replay::Progress::default()).unwrap();
                assert_eq!(track.finish_ms, Some(t), "{rel} ghost {n}");
            }
            let rec = GhostTrack::from_recorded_samples_nth(&path, n).unwrap();
            assert_eq!(rec.finish_ms, Some(t));
        }
    }
}

/// A game autosave whose sample buffer holds samples of another attempt behind the run's (seen in TAS files):
/// our reader keeps the run's samples and FV simulates it through the repaired copy.
#[test]
#[ignore = "needs packs and Documents/TrackMania"]
fn game_autosave_with_trailing_samples_loads() {
    let packs = tmf_paths::find_packs(None).expect("packs missing (set TMF_PACKS)");
    let docs = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap().join("Documents/TrackMania/Tracks/Replays/Autosaves");
    let path = docs.join("Kunde_A01-Race.Replay.gbx");
    if !path.is_file() {
        eprintln!("no test file: {}", path.display());
        return;
    }
    let file = ReplayFile::read_path(&path).unwrap();
    let samples = file.ghost.samples.as_ref().unwrap();
    assert_eq!((samples.count(), samples.trailing_samples), (258, 31));
    let track = GhostTrack::from_replay_nth(&packs, &path, 0, &tmf_replay::Progress::default()).unwrap();
    assert_eq!(track.finish_ms, Some(25_760));
    assert_eq!(file.ghost.checkpoints.last().map(|c| c.0), Some(25_760));
}

/// Replay of exever 0.1.7.x (`TMF_LEGACY_REPLAY`, e.g. a TMr.4 replay of exever 0.1.7.9): FV rejects the
/// file itself; the rewritten copy simulates to the time in its header.
#[test]
#[ignore = "needs packs and TMF_LEGACY_REPLAY"]
fn legacy_replay_simulates_to_its_time() {
    let packs = tmf_paths::find_packs(None).expect("packs missing (set TMF_PACKS)");
    let replay = PathBuf::from(std::env::var_os("TMF_LEGACY_REPLAY").expect("set TMF_LEGACY_REPLAY"));
    let dir = std::env::temp_dir().join(format!("tmf-replay-legacy-{}", std::process::id()));
    let fixed = tmf_replay::legacy::write_fv_compatible(&replay, &dir).unwrap().expect("needs a rewrite");
    let want = ReplayFile::read_path(&fixed).unwrap().ghost.race_time_ms.unwrap();
    let ghost = GhostTrack::from_replay(&packs, &replay).unwrap();
    assert_eq!(ghost.finish_ms, Some(want));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The game stores both feedback springs and the progress of a turbo with every ghost sample. They are the check of what
/// tilts the driver's head and the body, since nothing else of the run depends on them.
#[test]
#[ignore = "needs packs, the campaign replays and test replay"]
fn recorded_springs_and_turbos_match_the_simulation() {
    let (packs, replay) = data();
    let stars = packs.parent().unwrap().join("GameData/Tracks/Campaigns/StarTrack");
    let of = |env: &str| ["White/Star{}A1", "Green/Star{}B1", "Blue/Star{}C1", "Red/Star{}D1"].map(|t| stars.join(env).join(t.replace("{}", env) + ".Replay.gbx"));
    let mut files = vec![replay];
    files.extend(["Stadium", "Rally", "Snow", "Desert", "Island", "Bay", "Coast"].iter().flat_map(|e| of(e)));
    let mut turbos = 0;
    for path in files {
        let file = ReplayFile::read_path(&path).unwrap();
        let samples = file.ghost.samples.as_ref().unwrap();
        let mut sim = ForeverSimulation::open(&packs, &path, Mode::Replay).unwrap();
        let mut snap = sim.snapshot().unwrap();
        let (mut n, mut worst, mut worst_turbo, mut largest) = (0, 0.0f32, 0.0f32, 0.0f32);
        for i in 1..samples.count() {
            while snap.tick < i as u64 * 10 - 1 && !snap.race_completed {
                snap = sim.step(1).unwrap();
            }
            if snap.race_completed {
                break;
            }
            let v = VehicleBytes(samples.sample(i)[SAMPLE_SIZE - 39..].try_into().unwrap());
            let (t, game) = (sim.body_tilt().unwrap(), v.springs());
            worst = worst.max((t.forward - game[0]).abs()).max((t.side - game[1]).abs());
            worst_turbo = worst_turbo.max((t.turbo - v.turbo_progress()).abs());
            largest = largest.max(t.side.abs()).max(t.forward.abs());
            turbos += i32::from(t.turbo > 0.0);
            n += 1;
        }
        eprintln!("{}: {n} samples, largest spring {largest:.3}, worst deviation {worst:.4}, turbo {worst_turbo:.4}", path.file_name().unwrap().display());
        assert!(n > 50 && largest > 0.1);
        assert!(worst < 0.008 && worst_turbo < 0.008, "one step of the recording is 0.0078 and 0.0039");
    }
    assert!(turbos > 100);
}
