//! `physics-probe [<packs>] <replay> <out.csv> [--every N]` (without `<packs>`: `tmf_paths::find_packs`)
//!
//! Replays a run tick by tick and writes the car state every `N` ticks (default 10) to a CSV.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use tmf_physics::ForeverSimulation;
use tmf_scene::{Mode, Simulation};

fn main() -> ExitCode {
    let mut pos = Vec::new();
    let mut every = 10u64;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--every" {
            every = args.next().and_then(|v| v.parse().ok()).unwrap_or(10);
        } else {
            pos.push(PathBuf::from(a));
        }
    }
    let (explicit, replay, out) = match pos.as_slice() {
        [replay, out] => (None, replay, out),
        [packs, replay, out] => (Some(packs.as_path()), replay, out),
        _ => {
            eprintln!("Usage: physics-probe [<packs>] <replay> <out.csv> [--every N]");
            return ExitCode::from(2);
        }
    };
    let Some(packs) = tmf_paths::find_packs(explicit) else {
        eprintln!("Packs folder not found (pass as first argument or set TMF_PACKS)");
        return ExitCode::from(2);
    };
    match run(&packs, replay, out, every) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(packs: &Path, replay: &Path, out: &Path, every: u64) -> Result<(), Box<dyn std::error::Error>> {
    let mut sim = ForeverSimulation::open(packs, replay, Mode::Replay)?;
    let raw = *sim.raw_state();
    println!(
        "Loaded in {:.0} ms; duration {} ms; environment {} vehicle {}; CP total {}; laps {}",
        sim.load_time().as_secs_f64() * 1e3,
        raw.duration_ms,
        raw.map_environment,
        raw.vehicle_model,
        raw.checkpoints_total,
        raw.total_laps
    );
    let inputs = sim.inputs()?;
    println!("Inputs: {} events", inputs.len());
    let mut kinds = std::collections::BTreeMap::<(u8, u8), usize>::new();
    for e in &inputs {
        *kinds.entry((e.action, e.kind)).or_default() += 1;
    }
    println!("  by (action, kind): {kinds:?}");
    // Steering (action 4) is too dense to list; everything else is printed in full.
    for e in inputs.iter().filter(|e| e.action != 4) {
        println!(
            "  ev t={:>7} action {} kind {} switch {} analog {}",
            e.time_ms, e.action, e.kind, e.switch_state, e.analog
        );
    }
    for e in inputs.iter().take(40) {
        println!(
            "  t={:>7} action {} kind {} switch {} analog {}",
            e.time_ms, e.action, e.kind, e.switch_state, e.analog
        );
    }
    if inputs.len() > 40 {
        println!("  ... last:");
        for e in inputs.iter().skip(inputs.len().saturating_sub(10)) {
            println!(
                "  t={:>7} action {} kind {} switch {} analog {}",
                e.time_ms, e.action, e.kind, e.switch_state, e.analog
            );
        }
    }

    let start = sim.snapshot()?;
    println!("Start: Position {:?}", start.car.position);
    let mut csv = String::from(
        "tick,t_ms,x,y,z,vx,vy,vz,kmh,cp,cp_events,respawns,laps,gear,rpm,turbo,contact,surfaces,acc,brake,steer\n",
    );
    let (mut last_cp, mut last_resp, mut max_kmh, mut max_t) = (0u32, 0u32, 0f32, 0u64);
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    let mut snap = start;
    loop {
        let s = *sim.raw_state();
        let c = &s.car;
        let v = c.linear_speed;
        let kmh = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt() * 3.6;
        if kmh > max_kmh {
            max_kmh = kmh;
            max_t = s.time_ms;
        }
        for a in 0..3 {
            lo[a] = lo[a].min(c.position[a]);
            hi[a] = hi[a].max(c.position[a]);
        }
        if s.checkpoints_collected != last_cp || s.accepted_checkpoint_events != 0 && s.tick % 1000 == 0 {
            if s.checkpoints_collected != last_cp {
                println!(
                    "CP {} -> {} bei t={} ms, Position {:?}, {:.1} km/h",
                    last_cp, s.checkpoints_collected, s.time_ms, c.position, kmh
                );
            }
            last_cp = s.checkpoints_collected;
        }
        if s.respawn_count != last_resp {
            println!("Respawn {} bei t={} ms, Position {:?}", s.respawn_count, s.time_ms, c.position);
            last_resp = s.respawn_count;
        }
        if s.tick % every == 0 || snap.race_completed || sim.remaining_ticks() == 0 {
            writeln!(
                csv,
                "{},{},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.2},{},{},{},{},{},{:.0},{:.3},{}{}{}{},{}/{}/{}/{},{:.2},{:.2},{:.3}",
                s.tick,
                s.time_ms,
                c.position[0],
                c.position[1],
                c.position[2],
                v[0],
                v[1],
                v[2],
                kmh,
                s.checkpoints_collected,
                s.accepted_checkpoint_events,
                s.respawn_count,
                s.completed_laps,
                c.gear,
                c.rpm,
                c.turbo,
                c.wheel_contact[0],
                c.wheel_contact[1],
                c.wheel_contact[2],
                c.wheel_contact[3],
                c.wheel_surface[0],
                c.wheel_surface[1],
                c.wheel_surface[2],
                c.wheel_surface[3],
                s.accelerate,
                s.brake,
                s.steering
            )?;
        }
        if snap.race_completed || sim.remaining_ticks() == 0 {
            break;
        }
        snap = sim.step(1)?;
    }
    std::fs::write(out, csv)?;
    let s = sim.raw_state();
    println!(
        "End t={} ms: CP {}/{}, finish {}, respawns {}, position {:?}",
        s.time_ms, s.checkpoints_collected, s.checkpoints_total, snap.race_completed, s.respawn_count, s.car.position
    );
    println!("Top speed {max_kmh:.1} km/h at t={max_t} ms; range min {lo:?} max {hi:?}");
    println!("CSV: {}", out.display());
    Ok(())
}
