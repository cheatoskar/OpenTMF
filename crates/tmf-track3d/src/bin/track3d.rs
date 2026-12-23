//! `track3d export <folder>` writes the built-in circuit as an example (`quarzring.glb` + `.track3d`),
//! `track3d check <file>` reads a track and lists what was understood.

use std::path::Path;
use std::process::ExitCode;

use tmf_track3d::surface::Surface;
use tmf_track3d::{Track, circuit, glb_write};

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["export", dir] => {
            let (model, settings) = circuit::build();
            for (ext, bytes) in [("glb", glb_write::write(&model)?), ("track3d", settings.to_string().into_bytes())] {
                let path = Path::new(dir).join(format!("quarzring.{ext}"));
                if path.exists() {
                    return Err(format!("{} exists already", path.display()));
                }
                std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
                println!("{}", path.display());
            }
        }
        ["check", file] => {
            let t = Track::load(Path::new(file), None)?;
            println!("{}: {} laps, {} checkpoints", t.settings.name, t.course.laps, t.course.checkpoints.len());
            println!("{} triangles to drive on, {} drawn meshes", t.collision.triangles.len(), t.visual.meshes.len());
            let mut count = [0usize; 256];
            t.collision.surfaces.iter().for_each(|&s| count[s as usize] += 1);
            for (id, n) in count.iter().enumerate().filter(|(_, n)| **n > 0) {
                println!("  {:14} {n}", Surface(id as u8).name());
            }
            t.warnings.iter().for_each(|w| println!("note: {w}"));
        }
        _ => return Err("usage: track3d export <folder> | track3d check <file.glb>".into()),
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
