//! `kompat_record <scenario> <out dir> [--inputs <replay>] [--gas] [--name <save name>] [--nick <n>] [--horn <ms,..>]`
//! `[--skin <Skins\Vehicles\..\x.zip>]`
//!
//! Records a live run the way the client does (`tmf-client/src/recording.rs`): `RunRecorder` observes every tick,
//! the autosave is written at the finish and rewritten with the 3 s post-finish tail; `--name` additionally stores
//! the run replay of the finish like the result screen's "save replay" (`write_run_replay`, bytes before the tail).
//! Inputs come from `--inputs` (default: the scenario itself when it is a replay) or, with `--gas`, the
//! accelerator held from the start (the editor's validation drive). `--horn` presses the horn at these race times
//! (released one tick later, like `tmf-client/src/recording.rs`).

use std::path::PathBuf;

use tmf_physics::ForeverSimulation;
use tmf_physics_sys as sys;
use tmf_replay::{Player, ReplayStore, RunRecorder};
use tmf_scene::{Input, InputAction, Mode, Simulation};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (scenario, out) = (PathBuf::from(&a[0]), PathBuf::from(&a[1]));
    let opt = |k: &str| a.iter().position(|x| x == k).and_then(|i| a.get(i + 1)).cloned();
    let gas = a.iter().any(|x| x == "--gas");
    let inputs = opt("--inputs").map(PathBuf::from).unwrap_or_else(|| scenario.clone());
    let nick = opt("--nick").unwrap_or_else(|| "kompat".into());
    let mut horns: Vec<u64> = opt("--horn").map(|h| h.split(',').map(|t| t.parse().unwrap()).collect()).unwrap_or_default();
    let mut horn_release = false;
    let packs = tmf_paths::find_packs(None).expect("packs not found");
    let events = if gas { Vec::new() } else { ForeverSimulation::open(&packs, &inputs, Mode::Replay).unwrap().inputs().unwrap() };
    let mut live = ForeverSimulation::open(&packs, &scenario, Mode::Live).unwrap();
    let skin = opt("--skin").unwrap_or_default();
    let player = Player { nickname: nick.clone(), login: nick, skin, ..Player::default() };
    let store = ReplayStore::new(out.clone());
    let mut rec = RunRecorder::new(ReplayStore::new(out), player, &scenario).unwrap();
    let mut snap = live.restart().unwrap();
    rec.observe_sim(&snap, &live);
    if gas {
        live.push_input(Input::Switch { action: InputAction::Accelerate, pressed: true }).unwrap();
    }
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
                sys::FV_ACTION_RESPAWN => sw(InputAction::Respawn),
                _ => continue,
            };
            live.push_input(input).unwrap();
        }
        snap = live.step(1).unwrap();
        rec.observe_sim(&snap, &live);
        if std::mem::take(&mut horn_release) {
            rec.horn(false);
        }
        if horns.first().is_some_and(|&t| snap.race_time_ms >= t) {
            horns.remove(0);
            rec.horn(true);
            horn_release = true;
        }
    }
    let run = rec.finish(&live).unwrap().expect("no finish");
    if let Some(name) = opt("--name") {
        let path = store.save(&name, &run.replay).unwrap();
        println!("saved {path:?}");
    }
    for _ in 0..320 {
        let s = live.step(1).unwrap();
        rec.observe_sim(&s, &live);
    }
    rec.finish_tail().unwrap();
    println!("finish {} ms, stunts {}, autosave {:?}", run.finish_ms, rec.stunt_score(), run.autosaved);
}
