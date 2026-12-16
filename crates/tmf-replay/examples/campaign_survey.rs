//! `campaign_survey <dir|file>...`: parses every `.Replay.Gbx` below the given paths and prints one line each
//! (parse result, ghost count, chunk list), then a summary of how many parsed without error.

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
    let (mut ok, mut bad, mut ghosts) = (0, 0, 0usize);
    for p in &files {
        match ReplayFile::read_path(p) {
            Ok(r) => {
                ok += 1;
                ghosts += r.ghost_count();
                println!("OK\t{}\tghosts={}\tbody={:x?}", p.display(), r.ghost_count(), r.body_chunk_ids);
            }
            Err(e) => {
                bad += 1;
                println!("ERR\t{}\t{e}", p.display());
            }
        }
    }
    println!("total {} ok {ok} err {bad} ghosts {ghosts}", files.len());
}
