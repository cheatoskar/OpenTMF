//! `open_check <packs> <challenge|replay|@list>...`: opens every file as a live race and steps one second; one TSV line
//! per file: seconds to open, `OK` or the error.
use std::path::{Path, PathBuf};
use std::time::Instant;

use tmf_physics::ForeverSimulation;
use tmf_scene::{Mode, Simulation};

fn open(packs: &Path, file: &Path) -> Result<(), String> {
    let dir = std::env::temp_dir().join("tmf-fv-compat");
    let rewritten = tmf_replay::legacy::write_fv_compatible(file, &dir).ok().flatten();
    let mut sim = ForeverSimulation::open(packs, rewritten.as_deref().unwrap_or(file), Mode::Live).map_err(|e| e.to_string())?;
    sim.step(100).map(|_| ()).map_err(|e| format!("step: {e}"))
}

fn main() {
    let mut a = std::env::args().skip(1);
    let packs = PathBuf::from(a.next().expect("packs folder"));
    for arg in a {
        let files: Vec<String> = match arg.strip_prefix('@') {
            Some(list) => std::fs::read_to_string(list).unwrap().lines().map(str::to_string).collect(),
            None => vec![arg],
        };
        for f in files {
            let t = Instant::now();
            let result = open(&packs, Path::new(&f)).err().unwrap_or_else(|| "OK".into());
            println!("{f}\t{:.1}\t{}", t.elapsed().as_secs_f32(), result.replace('\n', " "));
        }
    }
}
