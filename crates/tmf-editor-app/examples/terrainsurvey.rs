//! `terrainsurvey <folder>..`: where terrain blocks (StadiumGrass/Dirt/Water, Flat kind) sit in real tracks.
use std::collections::BTreeMap;
use std::path::Path;

fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.to_string_lossy().to_ascii_lowercase().ends_with(".challenge.gbx") {
            out.push(p);
        }
    }
}

fn main() {
    let mut files = Vec::new();
    for a in std::env::args().skip(1) {
        walk(Path::new(&a), &mut files);
    }
    let names = ["StadiumGrass", "StadiumDirt", "StadiumWater", "StadiumDirtBorder", "StadiumDirtHill"];
    let mut by: BTreeMap<(String, u8, bool), usize> = BTreeMap::new();
    let (mut tracks, mut with) = (0, 0);
    for f in &files {
        let Ok(bytes) = std::fs::read(f) else { continue };
        let Ok(c) = tmf_editor::challenge::challenge_bytes(&bytes).and_then(|b| tmf_editor::challenge::Challenge::parse(&b)) else { continue };
        if c.environment() != "Stadium" {
            continue;
        }
        tracks += 1;
        let mut any = false;
        for b in &c.blocks {
            if names.contains(&b.name.as_str()) {
                any = true;
                *by.entry((b.name.clone(), b.pos[1], b.is_ground())).or_default() += 1;
            }
        }
        with += usize::from(any);
    }
    println!("{tracks} stadium tracks, {with} with terrain blocks");
    for ((n, y, g), k) in by {
        println!("{n} y={y} ground={g}: {k}");
    }
}
