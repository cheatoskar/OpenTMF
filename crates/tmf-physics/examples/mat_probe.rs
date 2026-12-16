//! How many materials of the render scene have paths/bitmaps? (diagnostic)
use std::path::Path;
use tmf_scene::{Mode, Simulation};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let sim = tmf_physics::ForeverSimulation::open(Path::new(&a[1]), Path::new(&a[2]), Mode::Replay).unwrap();
    let s = sim.render_scene().unwrap();
    let with_src = s.materials.iter().filter(|m| !m.source_path.is_empty()).count();
    let with_bmp = s.materials.iter().filter(|m| !m.bitmap_paths.is_empty()).count();
    println!("materials {} | with source_path {} | with bitmap_paths {}", s.materials.len(), with_src, with_bmp);
    for m in s.materials.iter().filter(|m| !m.bitmap_paths.is_empty()).take(3) { println!("  {} -> {:?}", m.source_path, m.bitmap_paths); }
}
