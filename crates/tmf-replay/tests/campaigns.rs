//! Every replay the game ships, opened the way the client opens it and played to the finish.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use tmf_physics::ForeverSimulation;
use tmf_replay::file::ReplayFile;
use tmf_replay::legacy::{recorded_only, write_challenge, write_fv_compatible};
use tmf_replay::recorded::RecordedRun;
use tmf_scene::{Mode, Simulation};

fn replays(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
        if e.is_dir() {
            replays(&e, out);
        } else if e.to_string_lossy().to_ascii_lowercase().ends_with(".replay.gbx") {
            out.push(e);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Way {
    Simulated,
    /// Simulated until it left the samples.
    TakenOver,
    Recorded,
}

fn play(packs: &Path, path: &Path) -> Result<Way, String> {
    let e = |e: &dyn std::fmt::Display| e.to_string();
    let dir = std::env::temp_dir().join("tmf-fv-compat");
    let file = ReplayFile::read_path(path).map_err(|x| e(&x))?;
    let recorded = recorded_only(&file);
    let mut sim = if recorded {
        let track = write_challenge(&file, &dir).map_err(|x| e(&x))?;
        RecordedRun::open(packs, &track, &file).map_err(|x| e(&x))?
    } else {
        let copy = write_fv_compatible(path, &dir).map_err(|x| e(&x))?;
        let sim = ForeverSimulation::open(packs, copy.as_deref().unwrap_or(path), Mode::Replay).map_err(|x| e(&x))?;
        RecordedRun::guard(sim, &file).map_err(|_| "no samples".to_string())?
    };
    let mut snap = sim.snapshot().map_err(|x| e(&x))?;
    // E05-Endurance takes an hour.
    for _ in 0..500_000 {
        if snap.race_completed {
            break;
        }
        snap = sim.step(1).map_err(|x| e(&x))?;
    }
    let (said, got) = (file.ghost.race_time_ms, snap.finish_time_ms);
    if said.is_none() || said != got {
        return Err(format!("finish {got:?} instead of {said:?}"));
    }
    Ok(if recorded {
        Way::Recorded
    } else if sim.is_recorded() {
        Way::TakenOver
    } else {
        Way::Simulated
    })
}

/// Highlands is left out: ForeverValidator has no physics for it. `TMF_ONLY`: only names with this text.
#[test]
#[ignore = "needs the campaigns of an installed United Forever"]
fn every_replay_of_the_game_reaches_its_finish() {
    let packs = tmf_paths::find_packs(None).expect("Packs");
    let root = packs.parent().unwrap().join("GameData/Tracks/Campaigns");
    let mut all = Vec::new();
    replays(&root, &mut all);
    all.retain(|p| !p.strip_prefix(&root).unwrap().starts_with("Highlands"));
    all.sort();
    match std::env::var("TMF_ONLY") {
        Ok(only) => all.retain(|p| p.to_string_lossy().contains(&only)),
        Err(_) => assert!(all.len() > 300, "{} replays", all.len()),
    }
    let (next, done) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(2, |n| n.get().min(6)) {
            s.spawn(|| {
                while let Some(p) = all.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let name = p.strip_prefix(&root).unwrap().display().to_string();
                    done.lock().unwrap().push((name, play(&packs, p)));
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap();
    done.sort();
    let count = |w: Way| done.iter().filter(|(_, r)| *r == Ok(w)).count();
    println!("{} replays: {} simulated, {} taken over, {} recorded", done.len(), count(Way::Simulated), count(Way::TakenOver), count(Way::Recorded));
    for (name, _) in done.iter().filter(|(_, r)| *r == Ok(Way::TakenOver)) {
        println!("TAKEN OVER {name}");
    }
    let wrong: Vec<_> = done.iter().filter(|(_, r)| r.is_err()).collect();
    for (name, r) in &wrong {
        println!("WRONG {name}: {r:?}");
    }
    assert!(wrong.is_empty(), "{} of {}", wrong.len(), done.len());
}
