//! Measurements behind the camera and car-motion fixes (real data, `#[ignore]`d): run with
//! `cargo test -p tmf-client --features fv --release motion_probe -- --ignored --nocapture`.

use crate::camera;
use crate::sim_thread::{Frame, rest_frame};
use glam::{Quat, Vec3};
use std::path::PathBuf;
use tmf_physics::ForeverSimulation;
use tmf_scene::{Mode, Simulation};

fn packs() -> PathBuf {
    tmf_paths::find_packs(None).expect("packs")
}

fn heading(q: [f32; 4]) -> f32 {
    let f = Quat::from_array(q) * Vec3::Z;
    f.x.atan2(f.z).to_degrees()
}

/// Start pose of every given track: car heading against the heading of both FV race cameras.
#[test]
#[ignore = "needs the packs"]
fn start_camera_survey() {
    let root = std::env::var("TMF_SURVEY_DIR").expect("TMF_SURVEY_DIR=<folder with Challenge.Gbx files>");
    let mut tracks: Vec<PathBuf> = std::fs::read_dir(&root)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.to_string_lossy().to_lowercase().ends_with(".challenge.gbx"))
        .collect();
    tracks.sort();
    let limit: usize = std::env::var("TMF_SURVEY_N").ok().and_then(|v| v.parse().ok()).unwrap_or(usize::MAX);
    for t in tracks.into_iter().take(limit) {
        let mut sim = match ForeverSimulation::open(&packs(), &t, Mode::Live) {
            Ok(s) => s,
            Err(e) => {
                println!("{}\tFEHLER {e}", t.file_name().unwrap().to_string_lossy());
                continue;
            }
        };
        let start = Frame::capture(&sim, sim.snapshot().unwrap());
        let rest = rest_frame(&mut sim, &start).unwrap();
        let car = &rest.snap.car;
        let carh = heading(car.rotation);
        let mut line = format!("{}\tcar {carh:7.1}", t.file_name().unwrap().to_string_lossy());
        for (name, i) in [("close", 0), ("far", 1)] {
            match rest.cams[i] {
                Some(c) => {
                    let f = Vec3::from_array(c.forward);
                    let back = Vec3::from_array(car.position) - Vec3::from_array(c.position);
                    let along = -back.dot(Quat::from_array(car.rotation) * Vec3::Z);
                    line += &format!(
                        "\t{name} fwd {:7.1} off {:5.1} pitch {:5.1} dist {:5.2} along {along:6.2} h {:5.2}",
                        f.x.atan2(f.z).to_degrees(),
                        camera::angle_diff(carh.to_radians(), f.x.atan2(f.z)).to_degrees(),
                        f.y.asin().to_degrees(),
                        back.length(),
                        c.position[1] - car.position[1],
                    );
                }
                None => line += &format!("\t{name} -"),
            }
        }
        println!("{line}");
    }
}

/// Suspension travel the game stores per ghost sample (bytes 49/51/53/55, q8 over -2..2 m, 127 = rest).
#[test]
#[ignore = "needs testdata/C15-Speed_4869.Replay.Gbx"]
fn game_suspension_bytes() {
    let replay = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/C15-Speed_4869.Replay.Gbx");
    let file = tmf_replay::file::ReplayFile::read_path(&replay).unwrap();
    let s = file.ghost.samples.as_ref().unwrap();
    for w in 0..4 {
        let mut hist = std::collections::BTreeMap::<u8, u32>::new();
        for i in 0..s.count() {
            *hist.entry(s.sample(i)[49 + 2 * w]).or_default() += 1;
        }
        println!("wheel {w}: {} samples, byte histogram {hist:?}", s.count());
    }
}

/// FV damper absorb at the tick of every game sample next to the game's stored byte (49/51/53/55).
#[test]
#[ignore = "needs testdata/C15-Speed_4869.Replay.Gbx and the patched shim"]
fn suspension_vs_game_samples() {
    let replay = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/C15-Speed_4869.Replay.Gbx");
    let file = tmf_replay::file::ReplayFile::read_path(&replay).unwrap();
    let s = file.ghost.samples.as_ref().unwrap();
    let mut sim = ForeverSimulation::open(&packs(), &replay, Mode::Replay).unwrap();
    let mut snap = sim.snapshot().unwrap();
    println!("rest {:?}", sim.raw_wheel_suspension());
    for i in 0..s.count() {
        let tick = if i == 0 { 0 } else { i as u64 * 10 - 1 };
        while snap.tick < tick && !snap.race_completed {
            snap = sim.step(1).unwrap();
        }
        let w = sim.raw_wheel_suspension().unwrap();
        let x = s.sample(i);
        let c = sim.raw_state().car.wheel_contact;
        println!(
            "{i}\t{}\t{:?}\t{:.4} {:.4} {:.4} {:.4}\t{} {} {} {}\trest {:.4}",
            snap.tick, c, w.damper_absorb[0], w.damper_absorb[1], w.damper_absorb[2], w.damper_absorb[3],
            x[49], x[51], x[53], x[55], w.rest_absorb
        );
    }
}

/// Race camera 1 of FV in the standing start at several race times next to the original's capture 426
/// (A02, race time 2.97 s, car standing on the start block): camera offset and pitch relative to the car.
#[test]
#[ignore = "needs the packs, the patched or old shim and the capture file in TMF_CAPTURE_426"]
fn start_camera_vs_capture_426() {
    let track = PathBuf::from("C:/Program Files (x86)/TmUnitedForever/GameData/Tracks/Campaigns/Nations/White/A02-Race.Challenge.Gbx");
    let mut sim = ForeverSimulation::open(&packs(), &track, Mode::Live).unwrap();
    let mut snap = sim.snapshot().unwrap();
    let report = |tag: &str, car_pos: Vec3, car_rot: Quat, eye: Vec3, fwd: Vec3, fov: f32| {
        let cf = car_rot * Vec3::Z;
        let d = eye - car_pos;
        println!(
            "{tag}\talong {:6.2} lateral {:5.2} h {:5.2} pitch {:5.1} fov {fov:5.1} (car {:.2},{:.2},{:.2})",
            d.dot(cf),
            d.dot(car_rot * Vec3::X),
            d.y,
            fwd.y.asin().to_degrees(),
            car_pos.x,
            car_pos.y,
            car_pos.z
        );
    };
    let b = std::fs::read(std::env::var("TMF_CAPTURE_426").expect("TMF_CAPTURE_426")).unwrap();
    let f = |i: usize| f32::from_le_bytes(b[12 + i * 4..16 + i * 4].try_into().unwrap());
    let row = |r: usize| Vec3::new(f(r * 4), f(r * 4 + 1), f(r * 4 + 2));
    let t = row(3);
    let eye = Vec3::new(-t.dot(row(0)), -t.dot(row(1)), -t.dot(row(2)));
    let fwd = Vec3::new(f(2), f(6), f(10));
    let fov = 2.0 * (1.0 / f(16 + 5)).atan().to_degrees();
    println!("capture 426: eye {eye:?} fwd {fwd:?} fov {fov}");
    for t_ms in [0u64, 100, 300, 1000, 2000, 2970, 4000, 8000] {
        while snap.race_time_ms < t_ms {
            snap = sim.step(1).unwrap();
        }
        let car = &snap.car;
        for (name, which) in [("close", tmf_scene::RaceCamera::Close), ("far", tmf_scene::RaceCamera::Far)] {
            let c = sim.race_camera(which).unwrap();
            report(
                &format!("{t_ms:5} ms {name}"),
                Vec3::from_array(car.position),
                Quat::from_array(car.rotation),
                Vec3::from_array(c.position),
                Vec3::from_array(c.forward),
                c.fov_deg,
            );
        }
    }
}

/// Where the profile stores the key bindings (CInputBindingsConfig): hex around the action name "Accelerate".
#[test]
#[ignore = "reads the user's profiles (read only); set TMF_PROFILES_DIR"]
fn profile_bindings_layout() {
    let dir = std::path::PathBuf::from(std::env::var("TMF_PROFILES_DIR").expect("TMF_PROFILES_DIR"));
    let dir = dir.as_path();
    for (n, e) in std::fs::read_dir(dir).unwrap().flatten().enumerate() {
        let p = e.path();
        if !p.to_string_lossy().to_lowercase().ends_with(".profile.gbx") {
            continue;
        }
        let Ok(b) = std::fs::read(&p) else { continue };
        let Ok(c) = tmf_replay::gbx::Container::parse(&b) else {
            println!("profile #{n}: container parse failed");
            continue;
        };
        let body = c.body;
        let hits: Vec<usize> = body.windows(10).enumerate().filter(|(_, w)| *w == b"Accelerate").map(|(i, _)| i).collect();
        println!("profile #{n}: body {} bytes, 'Accelerate' at {hits:?}", body.len());
        if n == std::env::var("TMF_DUMP_N").ok().and_then(|v| v.parse().ok()).unwrap_or(1) {
            let from: usize = std::env::var("TMF_DUMP_FROM").ok().and_then(|v| v.parse().ok()).unwrap_or(hits[0].saturating_sub(300));
            let len: usize = std::env::var("TMF_DUMP_LEN").ok().and_then(|v| v.parse().ok()).unwrap_or(900);
            for (k, row) in body[from..(from + len).min(body.len())].chunks(24).enumerate() {
                let hex = row.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ");
                let txt: String = row.iter().map(|&c| if (32..127).contains(&c) { c as char } else { '.' }).collect();
                println!("{:6} {hex:72} {txt}", from + k * 24);
            }
        }
    }
}

/// C15 driven tick by tick, displayed at several frame rates with the client's interpolation: step per frame
/// against the speed of the tick pair (position) and the rotation angle per frame (spikes = bad quaternion path).
#[test]
#[ignore = "needs testdata/C15-Speed_4869.Replay.Gbx"]
fn interpolated_motion_of_c15() {
    use crate::interp::{InterpolatedCar, interpolate};
    use std::sync::Arc;
    let replay = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/C15-Speed_4869.Replay.Gbx");
    let mut sim = ForeverSimulation::open(&packs(), &replay, Mode::Replay).unwrap();
    let mut frames = vec![Arc::new(Frame::capture(&sim, sim.snapshot().unwrap()))];
    for _ in 0..4000 {
        let s = sim.step(1).unwrap();
        frames.push(Arc::new(Frame::capture(&sim, s)));
    }
    let tick_angle = |a: &Frame, b: &Frame| {
        (Quat::from_array(a.snap.car.rotation).inverse() * Quat::from_array(b.snap.car.rotation)).normalize().to_axis_angle().1
    };
    let ang = |a: f32| if a > std::f32::consts::PI { std::f32::consts::TAU - a } else { a };
    let mut worst_tick_angle = 0.0f32;
    for w in frames.windows(2) {
        worst_tick_angle = worst_tick_angle.max(ang(tick_angle(&w[0], &w[1])).to_degrees());
    }
    println!("largest rotation between two ticks: {worst_tick_angle:.2} deg ({} ticks)", frames.len() - 1);
    let mut per_tick: Vec<(f32, usize)> =
        frames.windows(2).enumerate().map(|(i, w)| (ang(tick_angle(&w[0], &w[1])).to_degrees(), i)).collect();
    let over = |d: f32| per_tick.iter().filter(|(a, _)| *a > d).count();
    println!("ticks with more than 1 / 2 / 4 deg rotation: {} / {} / {}", over(1.0), over(2.0), over(4.0));
    per_tick.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (a, i) in per_tick.iter().take(6) {
        let c = &frames[*i + 1].snap.car;
        println!("  tick {i}: {a:.2} deg, speed {:.1} m/s, ground {:?}", c.signed_speed, frames[*i + 1].ground);
    }
    for hz in [60.0f64, 144.0, 600.0] {
        let dt = 1.0 / hz;
        let mut out = InterpolatedCar::default();
        let mut last: Option<(Vec3, Quat)> = None;
        let (mut max_pos_dev, mut max_ang_dev, mut max_ang) = (0.0f32, 0.0f32, 0.0f32);
        let mut t = 1.0f64;
        while t < 38.0 {
            let tick = t * 100.0;
            let i = tick.floor() as usize;
            let alpha = (tick - i as f64) as f32;
            interpolate(&frames[i], &frames[i + 1], alpha, &mut out);
            let (p, q) = (Vec3::from_array(out.car.position), Quat::from_array(out.car.rotation));
            if let Some((lp, lq)) = last {
                let speed = Vec3::from_array(frames[i + 1].snap.car.position).distance(Vec3::from_array(frames[i].snap.car.position)) * 100.0;
                let expect = speed * dt as f32;
                max_pos_dev = max_pos_dev.max((p.distance(lp) - expect).abs() / expect.max(1e-3));
                let a = ang(tick_angle_q(lq, q)).to_degrees();
                max_ang = max_ang.max(a);
                let expect_a = ang(tick_angle(&frames[i], &frames[i + 1])).to_degrees() * (dt as f32 * 100.0);
                max_ang_dev = max_ang_dev.max((a - expect_a).abs());
            }
            last = Some((p, q));
            t += dt;
        }
        println!(
            "{hz:5.0} Hz: step per frame deviates at most {:.1} % from the tick pair's speed, rotation per frame at most {max_ang:.2} deg (deviation {max_ang_dev:.3} deg)",
            max_pos_dev * 100.0
        );
    }
}

fn tick_angle_q(a: Quat, b: Quat) -> f32 {
    (a.inverse() * b).normalize().to_axis_angle().1
}

/// Feedback springs that tilt the driver's head (`Simulation::body_tilt`) over the C15 replay: range, and how they
/// relate to the car-local acceleration (which axis each spring answers to).
#[test]
#[ignore = "needs testdata/C15-Speed_4869.Replay.Gbx and the patched shim (ABI 7)"]
fn body_tilt_c15() {
    let replay = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/C15-Speed_4869.Replay.Gbx");
    let mut sim = ForeverSimulation::open(&packs(), &replay, Mode::Replay).unwrap();
    let mut snap = sim.snapshot().unwrap();
    let mut rows: Vec<(f32, f32, f32, f32, f32)> = Vec::new();
    let mut air: Vec<(f32, f32)> = Vec::new();
    let mut prev_v = Vec3::from_array(snap.car.linear_velocity);
    while !snap.race_completed && snap.tick < 4900 {
        snap = sim.step(1).unwrap();
        let t = sim.body_tilt().expect("patched shim");
        let q = Quat::from_array(snap.car.rotation);
        let v = Vec3::from_array(snap.car.linear_velocity);
        let a_local = q.inverse() * ((v - prev_v) * 100.0);
        prev_v = v;
        rows.push((t.side, t.forward, a_local.x, a_local.z, (q * Vec3::Y).y));
        if sim.raw_state().car.wheel_contact.iter().all(|c| *c == 0) {
            air.push((t.side, t.forward));
        }
    }
    let n = rows.len() as f32;
    let stat = |f: &dyn Fn(&(f32, f32, f32, f32, f32)) -> f32| {
        let m = rows.iter().map(f).sum::<f32>() / n;
        let sd = (rows.iter().map(|r| (f(r) - m).powi(2)).sum::<f32>() / n).sqrt();
        let max = rows.iter().map(|r| f(r).abs()).fold(0.0, f32::max);
        (m, sd, max)
    };
    let corr = |a: &dyn Fn(&(f32, f32, f32, f32, f32)) -> f32, b: &dyn Fn(&(f32, f32, f32, f32, f32)) -> f32| {
        let (ma, sa, _) = stat(a);
        let (mb, sb, _) = stat(b);
        rows.iter().map(|r| (a(r) - ma) * (b(r) - mb)).sum::<f32>() / n / (sa * sb).max(1e-9)
    };
    println!("ticks {}", rows.len());
    println!("side    (mean, sd, max) {:?}", stat(&|r| r.0));
    println!("forward (mean, sd, max) {:?}", stat(&|r| r.1));
    println!("a_local.x {:?}  a_local.z {:?}", stat(&|r| r.2), stat(&|r| r.3));
    println!("corr(side, a.x) {:.2}  corr(side, a.z) {:.2}", corr(&|r| r.0, &|r| r.2), corr(&|r| r.0, &|r| r.3));
    println!("corr(forward, a.x) {:.2}  corr(forward, a.z) {:.2}", corr(&|r| r.1, &|r| r.2), corr(&|r| r.1, &|r| r.3));
    let summary = |name: &str, v: &mut Vec<(f32, f32)>| {
        if v.is_empty() {
            return println!("{name}: no samples");
        }
        for (axis, pick) in [("roll from lateral spring (Rz)", 0usize), ("pitch from longitudinal spring (Rx)", 1)] {
            let mut a: Vec<f32> = v.iter().map(|r| (if pick == 0 { r.0 } else { r.1 }).abs().to_degrees()).collect();
            a.sort_by(|x, y| x.total_cmp(y));
            println!("{name} {axis}: n {} median {:.1} deg, p95 {:.1} deg, max {:.1} deg", a.len(), a[a.len() / 2], a[a.len() * 95 / 100], a[a.len() - 1]);
        }
    };
    let mut corner: Vec<(f32, f32)> = rows.iter().filter(|r| r.2.abs() > 10.0 && r.2.abs() < 40.0).map(|r| (r.0, r.1)).collect();
    let mut all: Vec<(f32, f32)> = rows.iter().map(|r| (r.0, r.1)).collect();
    let mut straight: Vec<(f32, f32)> = rows.iter().filter(|r| r.2.abs() < 5.0 && r.4 > 0.99).map(|r| (r.0, r.1)).collect();
    let mut gentle: Vec<(f32, f32)> = rows.iter().filter(|r| r.2.abs() >= 5.0 && r.2.abs() < 15.0).map(|r| (r.0, r.1)).collect();
    summary("straight (|a.x| < 5, level)", &mut straight);
    summary("gentle (5 <= |a.x| < 15 m/s2)", &mut gentle);
    summary("all ticks", &mut all);
    summary("cornering (10 < |a.x| < 40 m/s2)", &mut corner);
    summary("airborne (no wheel contact)", &mut air);
    for (i, r) in rows.iter().enumerate().step_by(50) {
        println!("{i}\tside {:+.4}\tfwd {:+.4}\ta.x {:+7.2}\ta.z {:+7.2}", r.0, r.1, r.2, r.3);
    }
}

/// The springs (which used to turn the whole body, now the head), the pitch of the body during turbos and the lean of the
/// car on its own wheels, over the author replays of every environment.
#[test]
#[ignore = "needs the installed game"]
fn tilt_in_every_environment() {
    let root = packs().parent().unwrap().join("GameData/Tracks/Campaigns/StarTrack");
    let quantiles = |v: &mut Vec<f32>| {
        v.sort_by(f32::total_cmp);
        let at = |q: f32| v[((v.len() - 1) as f32 * q) as usize].to_degrees();
        format!("{:5.1} {:5.1} {:5.1}", at(0.5), at(0.95), at(1.0))
    };
    println!("degrees: median, p95, max");
    for env in ["Stadium", "Rally", "Snow", "Desert", "Island", "Bay", "Coast"] {
        let (mut roll, mut pitch, mut turbo, mut lean, mut names) = (vec![], vec![], vec![], vec![], String::new());
        for track in ["White/Star{}A1", "Green/Star{}B1", "Blue/Star{}C1", "Red/Star{}D1"] {
            let replay = root.join(env).join(track.replace("{}", env) + ".Replay.gbx");
            let mut sim = ForeverSimulation::open(&packs(), &replay, Mode::Replay).unwrap();
            let model = sim.car_model().unwrap().unwrap();
            let fine = || model.parts.iter().filter(|p| p.visible && p.lod_level == 0 && p.wheel.is_none());
            let head = fine().find(|p| p.name.ends_with("Head")).map(|p| p.transform[3]);
            let others: Vec<_> = fine().filter(|p| !p.body).map(|p| p.name.as_str()).collect();
            names = format!("{} parts of the body about {:?}, head {head:?}, others {others:?}", fine().filter(|p| p.body).count(), model.body_pivot);
            let width = (model.wheels[0].pivot[0] - model.wheels[1].pivot[0]).abs();
            let mut snap = sim.snapshot().unwrap();
            while !snap.race_completed && snap.tick < 9000 {
                snap = sim.step(1).unwrap();
                let (b, w) = (sim.body_tilt().unwrap(), sim.wheel_states().unwrap());
                roll.push(b.side.abs());
                pitch.push(b.forward.abs());
                turbo.push(b.turbo);
                lean.push(((w[0].suspension + w[3].suspension - w[1].suspension - w[2].suspension) * 0.5 / width).atan().abs());
            }
        }
        let running = turbo.iter().filter(|t| **t > 0.0).count();
        println!("{env:8} head roll {}  head pitch {}  lean on the wheels {}  ticks with turbo {running} of {}", quantiles(&mut roll), quantiles(&mut pitch), quantiles(&mut lean), turbo.len());
        println!("         {names}");
    }
}
