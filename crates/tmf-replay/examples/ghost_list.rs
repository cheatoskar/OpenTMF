//! `ghost_list <dir|file>...`: per replay one block with every ghost (login, nickname, time, checkpoints, inputs)
//! next to the medal times of the embedded challenge.

use std::path::{Path, PathBuf};

use tmf_replay::file::ReplayFile;

fn collect(p: &Path, out: &mut Vec<PathBuf>) {
    if p.is_dir() {
        let mut v: Vec<_> = std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).collect();
        v.sort();
        for c in v {
            collect(&c, out);
        }
    } else if p.to_string_lossy().to_ascii_lowercase().ends_with(".replay.gbx") {
        out.push(p.to_path_buf());
    }
}

fn main() {
    let mut files = Vec::new();
    for a in std::env::args().skip(1) {
        collect(Path::new(&a), &mut files);
    }
    for p in &files {
        let Ok(r) = ReplayFile::read_path(p) else { continue };
        let times = r.medal_times();
        println!("{}  header time {:?}  medals {:?}", p.file_name().unwrap().to_string_lossy(), r.info.as_ref().and_then(|i| i.time_ms), times);
        for (i, g) in r.ghosts().enumerate() {
            println!(
                "   #{i} login={:?} nick={:?} time={:?} cps={} inputs={} samples={} (+{} trailing) respawns={:?} stunts={:?}",
                g.login,
                g.nickname,
                g.race_time_ms,
                g.checkpoints.len(),
                g.inputs.as_ref().map_or(0, |s| s.events.len()),
                g.samples.as_ref().map_or(0, |s| s.count()),
                g.samples.as_ref().map_or(0, |s| s.trailing_samples),
                g.respawns,
                g.stunt_score
            );
        }
    }
}
