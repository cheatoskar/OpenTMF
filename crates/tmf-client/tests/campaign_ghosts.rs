#![cfg(feature = "fv")]

use std::path::PathBuf;

fn campaign_replays() -> Vec<PathBuf> {
    let Some(packs) = tmf_paths::find_packs(None) else { return Vec::new() };
    let root = tmf_paths::game_dir_of(&packs).join("GameData").join("Tracks").join("Campaigns").join("Nations");
    let mut out = Vec::new();
    for group in std::fs::read_dir(root).into_iter().flatten().flatten() {
        for f in std::fs::read_dir(group.path()).into_iter().flatten().flatten() {
            if f.file_name().to_string_lossy().to_ascii_lowercase().ends_with(".replay.gbx") {
                out.push(f.path());
            }
        }
    }
    out.sort();
    out
}

#[test]
#[ignore = "needs the game install"]
fn campaign_replays_ghost_counts() {
    let mut counts = std::collections::BTreeMap::new();
    for p in campaign_replays() {
        let bytes = std::fs::read(&p).unwrap();
        let s = tmf_replay::conformance::structure(&bytes).unwrap();
        let first = tmf_replay::ReplayFile::parse(&bytes).unwrap();
        println!("{} ghosts={} first_ms={:?}", p.file_name().unwrap().to_string_lossy(), s.ghost_list.1, first.info.as_ref().and_then(|i| i.time_ms));
        *counts.entry(s.ghost_list.1).or_insert(0usize) += 1;
    }
    println!("ghost count histogram: {counts:?}");
}
