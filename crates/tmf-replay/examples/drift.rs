//! `drift <packs> <replay|@list>...`: simulated car position against the samples the game recorded in the ghost
//! (raw f32, 10 per second), one TSV line per replay: file, stated time, simulated time, samples compared, samples
//! with identical bits, largest distance in metres, race time of the first sample more than 1 cm off. Replays that are
//! only recorded (`legacy::recorded_only`) are played to the end and marked `RECORDED`.
use std::path::{Path, PathBuf};

use tmf_physics::ForeverSimulation;
use tmf_replay::file::ReplayFile;
use tmf_replay::recorded::RecordedRun;
use tmf_scene::{Mode, Simulation};

fn line(packs: &Path, replay: &Path) -> Result<String, String> {
    let dir = std::env::temp_dir().join("tmf-fv-compat");
    let rewritten = tmf_replay::legacy::write_fv_compatible(replay, &dir).map_err(|e| e.to_string())?;
    let file = ReplayFile::read_path(replay).map_err(|e| e.to_string())?;
    if tmf_replay::legacy::recorded_only(&file) {
        let track = tmf_replay::legacy::write_challenge(&file, &dir).map_err(|e| e.to_string())?;
        let mut sim = RecordedRun::open(packs, &track, &file).map_err(|e| e.to_string())?;
        let mut snap = sim.snapshot().map_err(|e| e.to_string())?;
        for _ in 0..360_000 {
            if snap.race_completed {
                break;
            }
            snap = sim.step(1).map_err(|e| e.to_string())?;
        }
        return Ok(format!(
            "{:?}\t{:?}\tRECORDED\tcp {}/{}\tghosts {}\tcamera {}",
            file.ghost.race_time_ms,
            snap.finish_time_ms,
            snap.checkpoints_collected,
            snap.checkpoints_total,
            file.ghost_count(),
            sim.race_camera(tmf_scene::RaceCamera::Close).is_some()
        ));
    }
    let mut sim = ForeverSimulation::open(packs, rewritten.as_deref().unwrap_or(replay), Mode::Replay).map_err(|e| e.to_string())?;
    let mut snap = sim.snapshot().map_err(|e| e.to_string())?;
    let (mut n, mut same, mut max, mut first) = (0, 0, 0f32, None);
    if let Some(s) = file.ghost.samples.as_ref() {
        for i in 1..s.count() {
            let tick = i as u64 * u64::from(s.period_ms) / 10 - 1;
            while snap.tick < tick && !snap.race_completed && sim.remaining_ticks() > 0 {
                snap = sim.step(1).map_err(|e| e.to_string())?;
            }
            if snap.tick != tick {
                break;
            }
            let b = s.sample(i);
            let p: [f32; 3] = std::array::from_fn(|k| f32::from_le_bytes(b[k * 4..k * 4 + 4].try_into().unwrap()));
            let q = snap.car.position;
            let d = (0..3).map(|k| (p[k] - q[k]).powi(2)).sum::<f32>().sqrt();
            n += 1;
            same += usize::from((0..3).all(|k| p[k].to_bits() == q[k].to_bits()));
            max = max.max(d);
            if d > 0.01 && first.is_none() {
                first = Some(snap.race_time_ms);
            }
        }
    }
    while !snap.race_completed && sim.remaining_ticks() > 0 {
        snap = sim.step(1).map_err(|e| e.to_string())?;
    }
    Ok(format!(
        "{:?}\t{:?}\t{n}\t{same}\t{max:.4}\t{first:?}\tcp {}/{}",
        file.ghost.race_time_ms, snap.finish_time_ms, snap.checkpoints_collected, file.ghost.checkpoints.len()
    ))
}

fn main() {
    let mut a = std::env::args().skip(1);
    let packs = PathBuf::from(a.next().unwrap());
    for arg in a {
        let files: Vec<String> = match arg.strip_prefix('@') {
            Some(list) => std::fs::read_to_string(list).unwrap().lines().map(str::to_string).collect(),
            None => vec![arg],
        };
        for f in files {
            println!("{f}\t{}", line(&packs, Path::new(&f)).unwrap_or_else(|e| format!("ERROR {e}")));
        }
    }
}
