//! `editor-probe [challenge-or-replay...]`: proves written tracks load in ForeverValidator.
//!
//! 1. Builds a small Stadium track (start, straight roads, checkpoint, finish) with the editor API,
//!    writes it to `%LOCALAPPDATA%\tmnf-rust\editor\`, loads it in FV and drives it at full throttle.
//! 2. For each given file: parse -> write -> load both the original and the rewritten map in FV and
//!    compare collision geometry and start state.

use std::path::{Path, PathBuf};

use tmf_editor::catalog::BlockCatalog;
use tmf_editor::challenge::Challenge;
use tmf_pak::PackSet;
use tmf_physics::ForeverSimulation;
use tmf_scene::{Input, InputAction, Mode, Simulation};

fn out_dir() -> PathBuf {
    let d = tmf_paths::shared_dir().unwrap_or_else(|| std::env::temp_dir().join(tmf_paths::APP_DIR)).join("editor");
    std::fs::create_dir_all(&d).expect("output folder");
    d
}

fn drive(path: &Path, packs: &Path) -> Result<Option<u32>, String> {
    let mut sim = ForeverSimulation::open(packs, path, Mode::Live).map_err(|e| e.to_string())?;
    let start = sim.snapshot().map_err(|e| e.to_string())?;
    println!(
        "  FV loaded in {:.0} ms, start {:?}, checkpoints total {}",
        sim.load_time().as_secs_f64() * 1e3,
        start.car.position,
        start.checkpoints_total
    );
    sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed: true }).map_err(|e| e.to_string())?;
    for _ in 0..600 {
        let s = sim.step(10).map_err(|e| e.to_string())?;
        if let Some(t) = s.finish_time_ms {
            println!("  finished: {t} ms, checkpoints {}/{}, end {:?}", s.checkpoints_collected, s.checkpoints_total, s.car.position);
            return Ok(Some(t));
        }
    }
    let s = sim.snapshot().map_err(|e| e.to_string())?;
    println!("  not finished after 60 s, car at {:?}, cps {}", s.car.position, s.checkpoints_collected);
    Ok(None)
}

fn compare(file: &Path, packs: &Path) -> Result<(), String> {
    let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
    let orig = tmf_editor::challenge::challenge_bytes(&bytes).map_err(|e| e.to_string())?;
    let parsed = Challenge::parse(&orig).map_err(|e| e.to_string())?;
    let written = parsed.write().map_err(|e| e.to_string())?;
    let stem = file.file_name().and_then(|n| n.to_str()).unwrap_or("map").split('.').next().unwrap_or("map").to_string();
    let a = out_dir().join(format!("{stem}.orig.Challenge.Gbx"));
    let b = out_dir().join(format!("{stem}.rewritten.Challenge.Gbx"));
    std::fs::write(&a, &orig).map_err(|e| e.to_string())?;
    std::fs::write(&b, &written).map_err(|e| e.to_string())?;
    let open = |p: &Path| ForeverSimulation::open(packs, p, Mode::Live).map_err(|e| e.to_string());
    let (sa, sb) = (open(&a)?, open(&b)?);
    let ta = sa.collision_triangle_count().map_err(|e| e.to_string())?;
    let tb = sb.collision_triangle_count().map_err(|e| e.to_string())?;
    let (pa, pb) = (sa.snapshot().map_err(|e| e.to_string())?, sb.snapshot().map_err(|e| e.to_string())?);
    println!(
        "{}: {} blocks, file bytes identical {} (LZO output may differ), FV collision triangles {ta} / {tb}, start {:?} / {:?}, cps {} / {}",
        file.display(),
        parsed.blocks.len(),
        orig == written,
        pa.car.position,
        pb.car.position,
        pa.checkpoints_total,
        pb.checkpoints_total
    );
    if ta != tb || pa.car.position != pb.car.position {
        return Err("FV sees a different track".into());
    }
    // Edit with MediaTracker data kept: drop one plain road block.
    if parsed.tail.is_some()
        && let Some(i) = parsed.blocks.iter().position(|b| b.name == "StadiumRoadMain")
    {
        let mut edited = parsed.clone();
        edited.blocks.remove(i);
        let (bytes, kept) = match edited.write() {
            Err(tmf_editor::Error::TailInvalidated) => {
                edited.drop_media_tracker();
                (edited.write().map_err(|e| e.to_string())?, "dropped")
            }
            other => (other.map_err(|e| e.to_string())?, "kept"),
        };
        let c = out_dir().join(format!("{stem}.edited.Challenge.Gbx"));
        std::fs::write(&c, bytes).map_err(|e| e.to_string())?;
        let sc = open(&c)?;
        let tris = sc.collision_triangle_count().map_err(|e| e.to_string())?;
        println!("  edited (one road removed, MediaTracker {kept}): FV collision triangles {tris}");
    }
    Ok(())
}

fn main() {
    let packs = tmf_paths::find_packs(None).expect("packs folder");
    let set = PackSet::open(&packs).expect("open packs");
    let cat = BlockCatalog::load(&set, Some("Stadium")).expect("catalog");
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut failed = false;
    for f in &args {
        if let Err(e) = compare(Path::new(f), &packs) {
            println!("{f}: FAILED {e}");
            failed = true;
        }
    }

    let map = tmf_editor::demo::straight_track(&cat, 4).expect("probe track");
    let issues = map.validate(&cat);
    println!("probe track: {} blocks, complete {}, issues {:?}", map.blocks().len(), map.is_complete(&cat), issues);
    let bytes = map.to_bytes().expect("write");
    let path = out_dir().join("EditorProbe.Challenge.Gbx");
    std::fs::write(&path, &bytes).expect("write file");
    let back = Challenge::parse(&bytes).expect("re-read");
    assert_eq!(back, map.challenge, "re-read model differs");
    println!("written {} ({} bytes), re-read identical", path.display(), bytes.len());
    match drive(&path, &packs) {
        Ok(Some(t)) if t > 0 => println!("PROBE OK: finish {t} ms"),
        Ok(_) => {
            println!("PROBE: no finish");
            failed = true;
        }
        Err(e) => {
            println!("PROBE: FV failed: {e}");
            failed = true;
        }
    }
    std::process::exit(i32::from(failed));
}
