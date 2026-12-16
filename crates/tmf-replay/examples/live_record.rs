//! `live_record <replay> <out dir>`: drives a Live simulation with the replay's inputs through a `RunRecorder` exactly
//! like the client does (finish, then 3 s of rolling on so the post-finish tail is written) and keeps the autosave in
//! `<out dir>\Autosaves`. Prints the finish time and the file name.

use std::path::PathBuf;

use tmf_physics::ForeverSimulation;
use tmf_physics_sys as sys;
use tmf_replay::{Player, ReplayStore, RunRecorder};
use tmf_scene::{Input, InputAction, Mode, Simulation};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (replay, out) = (PathBuf::from(&a[0]), PathBuf::from(&a[1]));
    let packs = tmf_paths::find_packs(None).expect("Packs not found");
    let events = ForeverSimulation::open(&packs, &replay, Mode::Replay).unwrap().inputs().unwrap();
    let mut live = ForeverSimulation::open(&packs, &replay, Mode::Live).unwrap();
    let player = Player { nickname: "Tester".into(), login: "tester".into(), ..Player::default() };
    let mut rec = RunRecorder::new(ReplayStore::new(out), player, &replay).unwrap();
    let mut snap = live.restart().unwrap();
    rec.observe_sim(&snap, &live);
    let mut next = 0;
    while !snap.race_completed && snap.race_time_ms < 600_000 {
        while next < events.len() && i64::from(events[next].time_ms) <= snap.race_time_ms as i64 + 10 {
            let e = events[next];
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
    let run = rec.finish(&live).unwrap().expect("no finish");
    for _ in 0..320 {
        let s = live.step(1).unwrap();
        rec.observe_sim(&s, &live);
    }
    rec.finish_tail().unwrap();
    println!("finish {} ms, autosave {:?}", run.finish_ms, run.autosaved);
}
