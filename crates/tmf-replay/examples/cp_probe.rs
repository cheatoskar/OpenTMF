//! `cp_probe <packs> <replay>`: prints every tick where a checkpoint counter of the FV state changes.
use std::path::PathBuf;
use tmf_physics::ForeverSimulation;
use tmf_scene::{Mode, Simulation};

fn main() {
    let mut a = std::env::args().skip(1);
    let packs = PathBuf::from(a.next().unwrap());
    let replay = PathBuf::from(a.next().unwrap());
    let mut sim = ForeverSimulation::open(&packs, &replay, Mode::Replay).unwrap();
    let mut last = (0, 0, 0, 0);
    let mut snap = sim.snapshot().unwrap();
    println!("total {} laps {}", snap.checkpoints_total, sim.raw_state().total_laps);
    while !snap.race_completed && sim.remaining_ticks() > 0 {
        snap = sim.step(1).unwrap();
        let s = sim.raw_state();
        let cur = (s.checkpoints_collected, s.accepted_checkpoint_events, s.completed_laps, s.respawn_count);
        if cur != last {
            println!("t={} collected={} accepted={} laps={} respawns={}", s.time_ms, cur.0, cur.1, cur.2, cur.3);
            last = cur;
        }
    }
}
