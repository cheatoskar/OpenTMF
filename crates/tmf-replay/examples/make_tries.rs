//! `make_tries <replay> <replays folder> <count>`: attempts for trials of the MediaTracker. Each drives the replay's inputs a
//! little later than the one before, each input a little off after the first 50, and gives up at another place, so the
//! cars spread over the track.

use std::path::PathBuf;

use tmf_physics::ForeverSimulation;
use tmf_physics_sys as sys;
use tmf_replay::{Player, ReplayStore, RunRecorder};
use tmf_scene::{Input, InputAction, Mode, Simulation};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (replay, out, count): (_, _, i64) = (PathBuf::from(&a[0]), PathBuf::from(&a[1]), a[2].parse().expect("count"));
    let packs = tmf_paths::find_packs(None).expect("Packs not found");
    let events = ForeverSimulation::open(&packs, &replay, Mode::Replay).unwrap().inputs().unwrap();
    let mut live = ForeverSimulation::open(&packs, &replay, Mode::Live).unwrap();
    let player = Player { nickname: "Tester".into(), login: "tester".into(), ..Player::default() };
    let mut rec = RunRecorder::new(ReplayStore::new(out), player, &replay).unwrap();
    for i in 0..count {
        let (late, end) = (i % 50 * 10, 5_000 + (i * 7_919 % 40_000) as u64);
        let mut snap = live.restart().unwrap();
        rec.observe_sim(&snap, &live);
        let mut next = 0;
        while !snap.race_completed && snap.race_time_ms < end {
            // Up to 10 ms more for each round of 50, another amount for each input.
            let off = |n: usize| (n as i64 + 1) * (i + 3) * 7_919 % 97 * (i / 50 + 1).min(8) * 10 / 97;
            while let Some(e) = events.get(next).filter(|e| i64::from(e.time_ms) + late + off(next) * i64::from(i >= 50) <= snap.race_time_ms as i64 + 10) {
                next += 1;
                let sw = |action| Input::Switch { action, pressed: e.switch_state == sys::FV_SWITCH_PRESSED };
                let input = match e.action {
                    sys::FV_ACTION_STEER => Input::Steer(e.analog as f32 / sys::FV_ANALOG_SCALE as f32),
                    sys::FV_ACTION_ACCELERATE => sw(InputAction::Accelerate),
                    sys::FV_ACTION_BRAKE => sw(InputAction::Brake),
                    sys::FV_ACTION_STEER_LEFT => sw(InputAction::SteerLeft),
                    sys::FV_ACTION_STEER_RIGHT => sw(InputAction::SteerRight),
                    _ => continue,
                };
                live.push_input(input).unwrap();
            }
            snap = live.step(1).unwrap();
            rec.observe_sim(&snap, &live);
        }
        let path = rec.take_try(&live).unwrap().expect("too short").write(1000).unwrap();
        println!("{}", path.file_name().unwrap().to_string_lossy());
    }
}
