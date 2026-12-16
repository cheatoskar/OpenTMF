//! `scene-dump [--car] [--diag] [<packs>] <out.csv> <replay-or-challenge>...`: one CSV row per FV render instance
//! (unfiltered). A `.Challenge.Gbx` is opened live (car at the start). `--car` also prints the car model
//! parts (visible, LOD, triangles, material) and the vehicle tree dump of the shim; `--diag` the render
//! scene diagnostics of the shim (unsupported visuals, skipped objects, ...).
//!
//! Columns: replay, environment, instance, id, purpose, layer, visible, lod, lod_far, block, collection, mesh,
//! triangles, material, material path, first bitmap, world translation, world AABB min/max, non-empty UV sets,
//! has uv1, lightmap corpus.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use tmf_physics::ForeverSimulation;
use tmf_scene::{Mode, RenderLayer, Simulation};

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let car = args.iter().any(|a| a == "--car");
    let diag = args.iter().any(|a| a == "--diag");
    args.retain(|a| a != "--car" && a != "--diag");
    let mut pos: Vec<PathBuf> = args.into_iter().map(PathBuf::from).collect();
    let explicit = if pos.first().is_some_and(|p| p.is_dir()) { Some(pos.remove(0)) } else { None };
    if pos.len() < 2 {
        eprintln!("Usage: scene-dump [--car] [--diag] [<packs>] <out.csv> <replay-or-challenge>...");
        return ExitCode::from(2);
    }
    let Some(packs) = tmf_paths::find_packs(explicit.as_deref()) else {
        eprintln!("Packs folder not found (pass as first argument or set TMF_PACKS)");
        return ExitCode::from(2);
    };
    let out = pos.remove(0);
    let mut csv = String::from(
        "replay,env,inst,id,purpose,layer,visible,lod,lod_far,block,collection,mesh,tris,material,material_path,bitmap0,\
         tx,ty,tz,minx,miny,minz,maxx,maxy,maxz,uv_sets,uv1,corpus\n",
    );
    let mut failed = false;
    for replay in &pos {
        if let Err(e) = dump(&packs, replay, car, diag, &mut csv) {
            eprintln!("{}: {e}", replay.display());
            failed = true;
        }
    }
    if let Err(e) = std::fs::write(&out, csv) {
        eprintln!("{}: {e}", out.display());
        return ExitCode::FAILURE;
    }
    if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

fn is_challenge(path: &Path) -> bool {
    path.file_name().is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().ends_with(".challenge.gbx"))
}

fn dump(packs: &Path, replay: &Path, car: bool, diag: bool, csv: &mut String) -> Result<(), Box<dyn std::error::Error>> {
    let mode = if is_challenge(replay) { Mode::Live } else { Mode::Replay };
    let sim = ForeverSimulation::open(packs, replay, mode)?;
    let env = sim.raw_state().map_environment;
    let scene = sim.raw_render_scene()?;
    let counts = scene.counts();
    let mut mesh_info = Vec::with_capacity(counts.meshes);
    for i in 0..counts.meshes {
        let m = scene.mesh(i)?;
        let uv_sets = scene.mesh_uv_sets(i)?.iter().filter(|s| !s.is_empty()).count();
        mesh_info.push((m.indices.len() / 3, m.raw.bounds_min, m.raw.bounds_max, uv_sets, m.raw.has_uv1));
    }
    let mut materials = Vec::with_capacity(counts.materials);
    for i in 0..counts.materials {
        let m = scene.material(i)?;
        materials.push((m.source_path, m.bitmap_paths.into_iter().next().unwrap_or_default()));
    }
    let name = replay.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    for i in 0..counts.instances {
        let v = scene.instance(i)?;
        let (block, collection) = scene.instance_provenance(i)?;
        let (tris, lo, hi, uv_sets, uv1) =
            mesh_info.get(v.mesh_index as usize).copied().unwrap_or((0, [0.0; 3], [0.0; 3], 0, 0));
        let corpus = scene.instance_corpus(i)?.map_or(-1, i64::from);
        let (mat, bmp) = materials.get(v.material_index as usize).cloned().unwrap_or_default();
        let (wmin, wmax) = world_aabb([v.basis_x, v.basis_y, v.basis_z, v.translation], lo, hi);
        writeln!(
            csv,
            "{},{env},{i},{},{},{},{},{},{},{},{},{},{tris},{},{},{},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{uv_sets},{uv1},{corpus}",
            q(&name),
            v.id,
            v.purpose,
            v.render_layer,
            v.visible,
            v.lod_level,
            v.lod_far_distance,
            q(&block),
            q(&collection),
            v.mesh_index,
            v.material_index,
            q(&mat),
            q(&bmp),
            v.translation[0],
            v.translation[1],
            v.translation[2],
            wmin[0],
            wmin[1],
            wmin[2],
            wmax[0],
            wmax[1],
            wmax[2],
        )?;
    }
    if car {
        print_car(&sim)?;
    }
    if diag {
        for i in 0..counts.diagnostics {
            let (code, message) = scene.diagnostic(i)?;
            println!("diag {code}: {message}");
        }
    }
    let fv_visible = (0..counts.instances).filter(|&i| scene.instance(i).is_ok_and(|v| v.visible != 0)).count();
    let instances = sim.render_scene()?.instances;
    let drawn = instances.iter().filter(|i| i.visible).count();
    let background = instances.iter().filter(|i| i.visible && i.layer == RenderLayer::Background).count();
    println!(
        "{name}: environment {env}, {} instances ({fv_visible} FV-visible, {drawn} after render_scene, {background} of them background), {} meshes, {} materials",
        counts.instances, counts.meshes, counts.materials
    );
    Ok(())
}

fn print_car(sim: &ForeverSimulation) -> Result<(), Box<dyn std::error::Error>> {
    for e in sim.visual_errors() {
        println!("car: visual error {e}");
    }
    let Some(car) = sim.car_model()? else {
        println!("car: none");
        return Ok(());
    };
    println!("car: {} parts, {} meshes, {} materials", car.parts.len(), car.meshes.len(), car.materials.len());
    for p in &car.parts {
        let tris = car.meshes.get(p.mesh as usize).map_or(0, |m| m.indices.len() / 3);
        let mat = car.materials.get(p.material as usize).map(|m| m.source_path.as_str()).unwrap_or_default();
        println!(
            "  part {:<32} vis {} lod {} far {:.0} wheel {:?} tris {tris} mat {mat}",
            p.name, p.visible as u8, p.lod_level, p.lod_far_distance, p.wheel
        );
    }
    if let Some(model) = sim.vehicle_model() {
        println!("car tree:
{}", model.tree_dump());
    }
    Ok(())
}

fn world_aabb([bx, by, bz, t]: [[f32; 3]; 4], lo: [f32; 3], hi: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let (mut wmin, mut wmax) = ([f32::MAX; 3], [f32::MIN; 3]);
    for c in 0..8 {
        let p = [
            if c & 1 == 0 { lo[0] } else { hi[0] },
            if c & 2 == 0 { lo[1] } else { hi[1] },
            if c & 4 == 0 { lo[2] } else { hi[2] },
        ];
        for a in 0..3 {
            let w = t[a] + bx[a] * p[0] + by[a] * p[1] + bz[a] * p[2];
            wmin[a] = wmin[a].min(w);
            wmax[a] = wmax[a].max(w);
        }
    }
    (wmin, wmax)
}

fn q(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}
