//! Allocation ORDER against the game's own caches (not just grid and cell count): our baked terms
//! must correlate with the game texels in the predicted cell and clearly less with the cells next to
//! it in allocation order. Needs the game install, the C15 replay in testdata and the physics DLL.
#![cfg(feature = "bake-cli")]

use std::path::{Path, PathBuf};

use tmf_lightmap::{BakeParams, bake_scene, order::shift_profile};
use tmf_physics::ForeverSimulation;
use tmf_scene::{Mode, Simulation};

fn packs() -> Option<PathBuf> {
    tmf_paths::find_packs(None)
}

fn check(map: &Path, mode: Mode) {
    let packs = packs().expect("TM packs");
    let bytes = std::fs::read(map).expect("map file");
    let challenge = if matches!(mode, Mode::Replay) { tmf_lightmap::challenge_from_replay(&bytes).unwrap() } else { bytes };
    let ident = tmf_lightmap::map_ident(&challenge).unwrap();
    let game_dir = tmf_paths::game_dir_of(&packs);
    let game = tmf_lightmap::load_for_ident(&ident, &tmf_lightmap::game_cache_dirs(&game_dir)).expect("game cache for the map");
    let mood = tmf_mood::Mood::from_decoration(&ident.decoration).unwrap();
    let set = tmf_pak::PackSet::open(&packs).unwrap();
    let (mp, _) = tmf_mood::read::read_mood(&set, &ident.environment, mood);
    let sim = ForeverSimulation::open(&packs, map, mode).unwrap();
    let scene = sim.render_scene().unwrap();
    let extras = sim.render_scene_extras().unwrap().unwrap();
    drop(sim);
    let mut p = BakeParams::new(&ident.environment, &ident.decoration, mp.bake_light_dir());
    p.sun_rays = 2;
    p.sky_rays = 4;
    p.want_features = true;
    let out = bake_scene(&scene, &extras, &ident.uid, &ident.decoration, &p).unwrap();
    assert_eq!((out.mapping.cols, out.mapping.rows, out.mapping.used), {
        let m = &game.cache.maps[0];
        (m.cols, m.rows, m.used)
    });
    let shifts = [-2, -1, 0, 1, 2];
    let (n, prof) = shift_profile(&out.features, &out.table, &out.mapping, &game.atlas.to_rgba8(), &shifts);
    let off = prof.iter().enumerate().filter(|(i, _)| shifts[*i] != 0).map(|(_, v)| *v).fold(f32::MIN, f32::max);
    println!("{}: {n} cells, profile {prof:?}", ident.name);
    assert!(n > 300, "{n} structured cells");
    assert!(prof[2] > 0.18 && prof[2] > off + 0.1, "{}: order does not match the game cache: {prof:?}", ident.name);
}

#[test]
#[ignore = "needs the TM install, its lightmap caches and the physics DLL"]
fn allocation_order_matches_game_caches() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    check(&root.join("testdata/C15-Speed_4869.Replay.Gbx"), Mode::Replay);
    let packs = packs().unwrap();
    let tracks = tmf_paths::game_dir_of(&packs).join("GameData/Tracks/Campaigns/Nations");
    for t in ["Green/B05-Race", "White/A11-Race", "White/A04-Acrobatic"] {
        check(&tracks.join(format!("{t}.Challenge.Gbx")), Mode::Live);
    }
}
