//! `drive_track <track> <out dir>`: drives a track live with the accelerator held (the editor's own
//! validation drive) and records the run as a replay in `<out dir>\Autosaves`, so the client can
//! replay it on the track (`TMF_DRIVE=<replay> tmf-client <track>`).

use std::path::PathBuf;

use tmf_physics::ForeverSimulation;
use tmf_replay::{Player, ReplayStore, RunRecorder};
use tmf_scene::{Input, InputAction, Mode, Simulation};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (track, out) = (PathBuf::from(&a[0]), PathBuf::from(&a[1]));
    let packs = tmf_paths::find_packs(None).expect("packs not found");
    let mut live = ForeverSimulation::open(&packs, &track, Mode::Live).unwrap();
    let player = Player { nickname: "Tester".into(), login: "tester".into(), ..Player::default() };
    let mut rec = RunRecorder::new(ReplayStore::new(out), player, &track).unwrap();
    let mut snap = live.restart().unwrap();
    rec.observe_sim(&snap, &live);
    live.push_input(Input::Switch { action: InputAction::Accelerate, pressed: true }).unwrap();
    while !snap.race_completed && snap.race_time_ms < 60_000 {
        snap = live.step(1).unwrap();
        rec.observe_sim(&snap, &live);
    }
    let run = rec.finish(&live).unwrap().expect("no finish");
    for _ in 0..320 {
        let s = live.step(1).unwrap();
        rec.observe_sim(&s, &live);
    }
    rec.finish_tail().unwrap();
    println!("finish {} ms, replay {:?}", run.finish_ms, run.autosaved);
}
