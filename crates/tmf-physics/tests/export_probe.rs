//! Probes of the exported render scene (sky dome UV sets, LOD levels). Needs the TMUF packs; skipped otherwise.

use std::path::PathBuf;

use tmf_physics::ForeverSimulation;
use tmf_scene::{Mode, Simulation};

fn a02() -> Option<(PathBuf, PathBuf)> {
    let packs = tmf_paths::find_packs(None).unwrap_or_default();
    if !tmf_paths::is_packs_dir(&packs) {
        return None;
    }
    let replay = packs
        .parent()?
        .join("GameData/Tracks/Campaigns/Nations/White/A02-Race.Replay.gbx");
    replay.is_file().then_some((packs, replay))
}

#[test]
fn sky_dome_exports_its_second_uv_set() {
    let Some((packs, replay)) = a02() else { return };
    let sim = ForeverSimulation::open(&packs, &replay, Mode::Replay).unwrap();
    let scene = sim.render_scene().unwrap();
    let extras = sim.render_scene_extras().unwrap().expect("extras");
    let mut found = 0;
    for inst in &scene.instances {
        let path = &scene.materials[inst.material as usize].source_path;
        if !path.to_ascii_lowercase().contains("skyday") {
            continue;
        }
        found += 1;
        let sets = &extras.mesh_uv_sets[inst.mesh as usize];
        let mesh = &scene.meshes[inst.mesh as usize];
        let uv1 = extras.mesh_uv1[inst.mesh as usize].as_ref();
        let range = |uv: &[[f32; 2]]| {
            uv.iter()
                .fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |a, p| {
                    [
                        a[0].min(p[0]),
                        a[1].min(p[1]),
                        a[2].max(p[0]),
                        a[3].max(p[1]),
                    ]
                })
        };
        eprintln!(
            "sky {path}: {} vertices, uv sets {}",
            mesh.vertices.len(),
            sets.len()
        );
        for (i, s) in sets.iter().enumerate() {
            eprintln!(
                "  set {i}: {} entries, range {:?}",
                s.len(),
                if s.is_empty() { [0.0; 4] } else { range(s) }
            );
        }
        eprintln!(
            "  uv0 (vertex) range {:?}",
            range(&mesh.vertices.iter().map(|v| v.uv0).collect::<Vec<_>>())
        );
        if let Some(uv1) = uv1 {
            eprintln!("  uv1 (extras) range {:?}", range(uv1));
        }
    }
    assert!(found > 0, "no sky dome instance");
}

#[test]
fn rally_tree_leaves_are_exported_as_sprite_batches() {
    let packs = tmf_paths::find_packs(None).unwrap_or_default();
    if !tmf_paths::is_packs_dir(&packs) {
        return;
    }
    let Some(track) = packs
        .parent()
        .map(|r| r.join("GameData/Tracks/Campaigns/StarTrack/Rally/Blue/StarRallyC1.Replay.gbx"))
        .filter(|p| p.is_file())
    else {
        return;
    };
    let sim = ForeverSimulation::open(&packs, &track, Mode::Replay).unwrap();
    let scene = sim.render_scene().unwrap();
    let extras = sim.render_scene_extras().unwrap().expect("extras");
    assert!(!extras.sprites.is_empty(), "no sprite batches");
    let mut total = 0;
    for batch in &extras.sprites {
        assert!((batch.material as usize) < scene.materials.len());
        assert!(batch.atlas_columns >= 1 && batch.atlas_rows >= 1);
        let cells = batch.atlas_columns * batch.atlas_rows;
        for s in &batch.sprites {
            assert!(s.size > 0.0 && s.size < 100.0, "size {}", s.size);
            assert!(s.frame < cells, "frame {} of {cells}", s.frame);
            assert!(s.position.iter().all(|c| c.is_finite()));
            let t = batch.transform;
            let w = |i: usize| {
                t[0][i] * s.position[0] + t[1][i] * s.position[1] + t[2][i] * s.position[2] + t[3][i]
            };
            assert!(
                (-300.0..1400.0).contains(&w(0))
                    && (-64.0..400.0).contains(&w(1))
                    && (-300.0..1400.0).contains(&w(2)),
                "world position {:?} of {}",
                [w(0), w(1), w(2)],
                batch.block_name
            );
        }
        total += batch.sprites.len();
    }
    let path = &scene.materials[extras.sprites[0].material as usize].source_path;
    eprintln!(
        "{} batches, {total} sprites, first material {path}",
        extras.sprites.len()
    );
    assert!(path.to_ascii_lowercase().contains("sprite"));
    // The leaves hang inside the mesh box of the tree branches of the same block (checked by hand on
    // RallyFieldTetrisURoadMedium: sprites x 33..50, z 130..152; branch mesh x 15..58, z 1..158).
}
