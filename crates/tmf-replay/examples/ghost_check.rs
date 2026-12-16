//! `ghost_check [--packs <dir>] [--limit N] <dir|file>...`: re-simulates every ghost of every replay with ForeverValidator
//! (`GhostTrack::from_replay_nth`) and compares the finish time with the one the file states for that ghost.

use std::path::{Path, PathBuf};

use tmf_replay::file::ReplayFile;
use tmf_replay::{GhostTrack, Progress};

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
    let mut packs = None;
    let mut limit = usize::MAX;
    let mut files = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--packs" => packs = args.next().map(PathBuf::from),
            "--limit" => limit = args.next().and_then(|v| v.parse().ok()).unwrap_or(usize::MAX),
            _ => collect(Path::new(&a), &mut files),
        }
    }
    let packs = tmf_paths::find_packs(packs.as_deref()).expect("Packs not found");
    let (mut ok, mut bad, mut failed) = (0, 0, 0);
    for p in files.iter().take(limit) {
        let Ok(file) = ReplayFile::read_path(p) else { continue };
        for (n, g) in file.ghosts().enumerate() {
            let want = g.race_time_ms;
            match GhostTrack::from_replay_nth(&packs, p, n, &Progress::default()) {
                Ok(t) if t.finish_ms == want => {
                    ok += 1;
                    println!("OK\t{}\t#{n}\t{:?}", p.file_name().unwrap().to_string_lossy(), want);
                }
                Ok(t) => {
                    bad += 1;
                    println!("DIFF\t{}\t#{n}\tfile {:?}\tFV {:?}", p.file_name().unwrap().to_string_lossy(), want, t.finish_ms);
                }
                Err(e) => {
                    failed += 1;
                    println!("ERR\t{}\t#{n}\t{e}", p.file_name().unwrap().to_string_lossy());
                }
            }
        }
    }
    println!("ghosts: same time {ok}, different {bad}, FV error {failed}");
}
