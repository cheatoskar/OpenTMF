//! Counts the rows of item boxes (`tmf_modes::rows`) over all installed campaign tracks. Reads the game data only.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use glam::{Mat4, Vec3};
use tmf_modes::items::Walls;
use tmf_modes::rows;
use tmf_scene::{Mode, RaceRole, RenderScene, Simulation};

fn tracks(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for p in entries.flatten().map(|e| e.path()) {
        if p.is_dir() {
            tracks(&p, out);
        } else if p.to_string_lossy().to_ascii_lowercase().ends_with(".challenge.gbx") {
            out.push(p);
        }
    }
}

struct Found {
    block: String,
    boxes: usize,
    in_air: bool,
    /// Of the middle box, from the vertical.
    degrees: f32,
    line: String,
}

/// Material of the highest drawn face within 1.5 m under a box.
fn material_under(scene: &RenderScene, ground: [f32; 3], up: [f32; 3]) -> String {
    let (o, d) = (Vec3::from_array(ground) + Vec3::from_array(up) * 0.5, -Vec3::from_array(up));
    let mut best = (1.5, String::from("nothing"));
    for i in scene.instances.iter().filter(|i| i.visible && i.lod_level == 0) {
        let Some(mesh) = scene.meshes.get(i.mesh as usize) else { continue };
        let place = Mat4::from_cols_array_2d(&i.transform);
        let corners: Vec<Vec3> = mesh.vertices.iter().map(|v| place.transform_point3(Vec3::from_array(v.position))).collect();
        for t in mesh.indices.chunks_exact(3) {
            let [a, b, c] = [0, 1, 2].map(|k| corners[t[k] as usize]);
            let (e1, e2) = (b - a, c - a);
            let p = d.cross(e2);
            let det = e1.dot(p);
            if det.abs() < 1e-9 {
                continue;
            }
            let s = o - a;
            let q = s.cross(e1);
            let (u, v, far) = (s.dot(p) / det, d.dot(q) / det, e2.dot(q) / det);
            if u >= 0.0 && v >= 0.0 && u + v <= 1.0 && (0.0..best.0).contains(&far) {
                best = (far, scene.materials[i.material as usize].source_path.clone());
            }
        }
    }
    best.1.rsplit(['\\', '/']).next().unwrap_or_default().to_string()
}

/// Kinds of rows whose ground was looked at.
static SEEN: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// One line per checkpoint, and what is wrong with a box that was placed.
fn look(packs: &Path, track: &Path, name: &str) -> Result<Vec<Found>, String> {
    let sim = tmf_physics::ForeverSimulation::open(packs, track, Mode::Live).map_err(|e| e.to_string())?;
    let scene = sim.render_scene().map_err(|e| e.to_string())?;
    let faces = crate::modes::Faces::of(&scene);
    let extras = sim.render_scene_extras().map_err(|e| e.to_string())?.unwrap_or_default();
    assert!(extras.triggers.iter().any(|t| t.role != RaceRole::Checkpoint), "{name}: no finish");
    let mut out = Vec::new();
    for t in extras.triggers.iter().filter(|t| t.role == RaceRole::Checkpoint) {
        let r = rows::row(t, &*faces);
        let middle = r.boxes.get(r.boxes.len() / 2);
        let degrees = middle.map_or(0.0, |b| b.up[1].clamp(-1.0, 1.0).acos().to_degrees());
        let spawn = t.spawn.map_or([0.0; 3], |s| s[3]);
        for b in &r.boxes {
            let [x, y, z] = b.middle();
            let below = [x - 1.2 * b.up[0], y - 1.2 * b.up[1], z - 1.2 * b.up[2]];
            assert!(r.in_air || faces.face([x, y, z], below).is_some(), "{name} {}: a box beside the road at {:?}", t.block_name, b.ground);
        }
        if SEEN.lock().unwrap().insert(format!("{} {} {}", t.block_name, r.width, r.boxes.len())) {
            let under: Vec<_> = r.boxes.iter().map(|b| material_under(&scene, b.ground, b.up)).collect();
            println!("UNDER {} | width {:.1} | {under:?} | {name}", t.block_name, r.width);
        }
        assert!(r.boxes.len() == 3 || r.width < 13.0, "{name} {}: too few boxes on {} m", t.block_name, r.width);
        let line = format!("{name} | {} | boxes {} | width {:.1} | air {} | {degrees:.0} deg | spawn {spawn:.1?} | {:.1?}", t.block_name, r.boxes.len(), r.width, r.in_air, r.boxes.iter().map(|b| b.ground).collect::<Vec<_>>());
        out.push(Found { block: t.block_name.clone(), boxes: r.boxes.len(), in_air: r.in_air, degrees, line });
    }
    Ok(out)
}

#[test]
#[ignore = "needs the game data and the shim"]
fn campaign_checkpoints_get_their_boxes() {
    let packs = tmf_paths::find_packs(None).expect("Packs");
    let root = tmf_paths::game_dir_of(&packs).join("GameData/Tracks/Campaigns");
    let mut all = Vec::new();
    tracks(&root, &mut all);
    all.sort();
    let only = std::env::var("TMF_ROWS_TRACK").unwrap_or_default();
    // The empty tracks of the editor have no start.
    all.retain(|p| p.to_string_lossy().contains(&only) && !p.to_string_lossy().contains("BaseEditorSimple"));
    let (next, found, errors) = (AtomicUsize::new(0), Mutex::new(Vec::new()), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..3 {
            s.spawn(|| {
                while let Some(p) = all.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let name = p.strip_prefix(&root).unwrap_or(p).to_string_lossy().replace('\\', "/").replace(".Challenge.Gbx", "");
                    println!("TRACK {name}");
                    match look(&packs, p, &name) {
                        Ok(f) => found.lock().unwrap().extend(f),
                        Err(e) => errors.lock().unwrap().push(format!("{name}: {e}")),
                    }
                }
            });
        }
    });
    let mut found = found.into_inner().unwrap();
    found.sort_by(|a, b| a.line.cmp(&b.line));
    let mut by_block: BTreeMap<&str, [usize; 6]> = BTreeMap::new();
    let mut sum = [0; 4];
    for f in &found {
        println!("ROW {}", f.line);
        let b = by_block.entry(&f.block).or_default();
        b[f.boxes] += 1;
        b[4] += usize::from(f.in_air);
        b[5] = b[5].max(f.degrees as usize);
        sum[f.boxes] += 1;
    }
    let mut table = String::new();
    for (name, [none, one, two, three, air, degrees]) in by_block {
        let _ = writeln!(table, "BLOCK {name}: 3 {three} | 2 {two} | 1 {one} | 0 {none} | in the air {air} | up to {degrees} deg");
    }
    println!("{table}SUM {} tracks, {} checkpoints: 3 {} | 2 {} | 1 {} | 0 {}", all.len(), found.len(), sum[3], sum[2], sum[1], sum[0]);
    let errors = errors.into_inner().unwrap();
    errors.iter().for_each(|e| println!("ERROR {e}"));
    assert!(errors.is_empty() && !found.is_empty());
    assert_eq!(sum[0], 0, "checkpoints without a box");
}
