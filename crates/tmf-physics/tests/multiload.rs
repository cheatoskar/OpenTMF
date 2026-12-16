//! Several tracks one after another in one process, with and without the decoded-payload cache: results must be
//! identical. Needs the TMUF packs and the campaign replays of the install; skipped otherwise.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::Instant;

use tmf_physics::ForeverSimulation;
use tmf_physics::sandbox::{FvStateView, set_decoded_cache_dir};
use tmf_scene::{Mode, RenderScene, Simulation};

const TRACKS: [&str; 2] = [
    "GameData/Tracks/Campaigns/Nations/White/A02-Race.Replay.gbx",
    "GameData/Tracks/Campaigns/StarTrack/Rally/Blue/StarRallyC1.Replay.gbx",
];

fn scene_hash(scene: &RenderScene) -> u64 {
    let mut h = DefaultHasher::new();
    scene.map_name.hash(&mut h);
    for m in &scene.meshes {
        m.indices.hash(&mut h);
        for v in &m.vertices {
            for f in v
                .position
                .iter()
                .chain(&v.normal)
                .chain(&v.color)
                .chain(&v.uv0)
            {
                f.to_bits().hash(&mut h);
            }
        }
    }
    for m in &scene.materials {
        (&m.source_path, &m.bitmap_paths, m.surface_id, m.water).hash(&mut h);
    }
    for i in &scene.instances {
        (
            i.mesh,
            i.material,
            i.visible,
            i.lod_level,
            i.lod_far_distance.to_bits(),
            i.layer as u8,
        )
            .hash(&mut h);
        i.transform
            .iter()
            .flatten()
            .for_each(|f| f.to_bits().hash(&mut h));
    }
    h.finish()
}

#[derive(Debug, PartialEq)]
struct Fingerprint {
    scene: u64,
    instances: usize,
    state: FvStateView,
}

fn load(packs: &Path, replay: &Path) -> (Fingerprint, f64) {
    let started = Instant::now();
    let mut sim = ForeverSimulation::open(packs, replay, Mode::Replay).unwrap();
    let seconds = started.elapsed().as_secs_f64();
    let scene = sim.render_scene().unwrap();
    sim.step(300).unwrap();
    (
        Fingerprint {
            scene: scene_hash(&scene),
            instances: scene.instances.len(),
            state: *sim.raw_state(),
        },
        seconds,
    )
}

fn install_root(packs: &Path) -> PathBuf {
    packs.parent().unwrap().to_path_buf()
}

#[test]
fn tracks_load_identically_in_any_order_with_and_without_cache() {
    let packs = tmf_paths::find_packs(None).unwrap_or_default();
    if !tmf_paths::is_packs_dir(&packs) {
        eprintln!("SKIPPED: packs missing");
        return;
    }
    let replays: Vec<PathBuf> = TRACKS
        .iter()
        .map(|t| install_root(&packs).join(t))
        .collect();
    if let Some(missing) = replays.iter().find(|p| !p.is_file()) {
        eprintln!("SKIPPED: {} missing", missing.display());
        return;
    }

    let cache = std::env::temp_dir().join(format!("tmf-fv-cache-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&cache);

    // Reference: no cache.
    set_decoded_cache_dir(None).unwrap();
    let reference: Vec<Fingerprint> = replays.iter().map(|r| load(&packs, r).0).collect();

    // Cold cache (writes the entries), then A02 again in the same process, then warm: all equal the reference.
    set_decoded_cache_dir(Some(&cache)).unwrap();
    for pass in ["cold", "warm"] {
        for (i, replay) in replays.iter().enumerate() {
            let (got, seconds) = load(&packs, replay);
            eprintln!(
                "{pass}: {} {seconds:.2} s",
                replay.file_name().unwrap().to_string_lossy()
            );
            assert_eq!(got, reference[i], "{pass}: {}", replay.display());
        }
    }
    let (again, _) = load(&packs, &replays[0]);
    assert_eq!(again, reference[0], "A02 after the other track");
    // Entries live in segment files under seg/ (data .fvs, index .fvi).
    let segments: Vec<PathBuf> = std::fs::read_dir(cache.join("seg"))
        .expect("the cache has no segment folder")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "fvs"))
        .collect();
    assert!(!segments.is_empty(), "the cache stayed empty");

    // A damaged entry is a miss, not an error.
    let victim = segments[0].clone();
    let mut bytes = std::fs::read(&victim).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0x55;
    std::fs::write(&victim, bytes).unwrap();
    let (damaged, _) = load(&packs, &replays[0]);
    let (damaged_b, _) = load(&packs, &replays[1]);
    assert_eq!(damaged, reference[0], "damaged cache entry (A02)");
    assert_eq!(damaged_b, reference[1], "damaged cache entry (Rally)");
    // The damaged entry was written again, so a further load is as fast as a warm one and still equal.
    let (healed, _) = load(&packs, &replays[0]);
    assert_eq!(healed, reference[0], "healed cache entry (A02)");

    set_decoded_cache_dir(None).unwrap();
    let _ = std::fs::remove_dir_all(&cache);
}
