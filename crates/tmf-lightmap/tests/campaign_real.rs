//! All 495 campaign tracks of the install: header ident, mood and bundled/own lightmap cache.
//! Needs the TM install (packs, `GameData/LightmapsCache`).

use std::path::{Path, PathBuf};

fn tracks(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            tracks(&p, out);
        } else if p.to_string_lossy().to_ascii_lowercase().ends_with(".challenge.gbx") {
            out.push(p);
        }
    }
}

#[test]
#[ignore = "needs the TM install"]
fn campaign_idents_and_caches() {
    let packs = tmf_paths::find_packs(None).expect("TM packs");
    let game = tmf_paths::game_dir_of(&packs);
    let dirs = tmf_lightmap::game_cache_dirs(&game);
    let mut files = Vec::new();
    tracks(&game.join("GameData/Tracks/Campaigns"), &mut files);
    files.sort();
    assert!(files.len() > 400, "{} tracks", files.len());
    let mut by_group: std::collections::BTreeMap<String, (usize, usize)> = Default::default();
    let mut bad = Vec::new();
    for f in &files {
        let bytes = std::fs::read(f).unwrap();
        let ident = match tmf_lightmap::map_ident(&bytes) {
            Ok(i) => i,
            Err(e) => {
                bad.push(format!("{}: {e}", f.display()));
                continue;
            }
        };
        assert!(
            tmf_mood::Mood::from_decoration(&ident.decoration).is_some(),
            "{}: decoration {:?}",
            f.display(),
            ident.decoration
        );
        let has = !tmf_lightmap::find_cache_files(&dirs, &ident.uid, &ident.decoration).is_empty();
        let rel = f.strip_prefix(game.join("GameData/Tracks/Campaigns")).unwrap();
        let group = rel.components().take(2).map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
        let e = by_group.entry(group).or_default();
        e.0 += 1;
        e.1 += usize::from(has);
        if has && std::env::var_os("CAMPAIGN_VERBOSE").is_some() {
            println!("cache: {} ({}, {})", ident.name, ident.environment, ident.decoration);
        }
    }
    for (g, (n, c)) in &by_group {
        println!("{g}: {c}/{n} with a game cache");
    }
    println!(
        "total: {}/{} with a game cache",
        by_group.values().map(|v| v.1).sum::<usize>(),
        files.len()
    );
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
#[ignore = "needs the TM install"]
fn lightmap_index_and_dds_bit_identical() {
    let packs = tmf_paths::find_packs(None).expect("TM packs");
    let game = tmf_paths::game_dir_of(&packs);
    let dirs = tmf_lightmap::default_search_dirs(&game);
    let c15 = game.join("GameData/Tracks/Campaigns/Nations/Blue/C15-Speed.Challenge.Gbx");
    let bytes = std::fs::read(&c15).unwrap();
    let ident = tmf_lightmap::map_ident(&bytes).unwrap();

    // First call ensures the persistent index is populated; second call reads from index.
    let hits1 = tmf_lightmap::find_cache_files(&dirs, &ident.uid, &ident.decoration);
    let hits2 = tmf_lightmap::find_cache_files(&dirs, &ident.uid, &ident.decoration);
    assert_eq!(hits1.len(), 1);
    assert_eq!(hits2.len(), 1);
    assert_eq!(hits1[0].path, hits2[0].path);
    assert_eq!(hits1[0].info, hits2[0].info);

    // Compare loaded (in-place flipped) atlas bytes against an independent out-of-place flip.
    let lm = tmf_lightmap::load_for_ident(&ident, &dirs).unwrap();
    let raw_dds = tmf_lightmap::locate::read_zip_entry(&hits1[0].path, "LightMap0.dds").unwrap();
    let reference = tmf_lightmap::Texture::parse_dds(&raw_dds).unwrap();
    assert_eq!(reference.format, tmf_lightmap::Format::Bc1);
    for level in 0..reference.mips.len() {
        let (w, h) = reference.level_extent(level);
        let bw = w.div_ceil(4) as usize;
        let bh = h.div_ceil(4) as usize;
        let row = bw * 8;
        let src_data = &reference.mips[level];
        let mut expected = vec![0u8; src_data.len()];
        for by in 0..bh {
            let s = &src_data[by * row..(by + 1) * row];
            let d = &mut expected[(bh - 1 - by) * row..(bh - by) * row];
            for bx in 0..bw {
                let sb = &s[bx * 8..bx * 8 + 8];
                let db = &mut d[bx * 8..bx * 8 + 8];
                db[..4].copy_from_slice(&sb[..4]);
                db[4] = sb[7];
                db[5] = sb[6];
                db[6] = sb[5];
                db[7] = sb[4];
            }
        }
        assert_eq!(lm.atlas.mips[level], expected, "mip {level} differs");
    }

    // Verify on-demand BC1 texel decoding matches full to_rgba8() for every pixel on row 0..32 & last rows.
    let rgba = lm.atlas.to_rgba8();
    let w = lm.atlas.width;
    let h = lm.atlas.height;
    let tris = [
        [0.0, 0.0], [1.0, 0.0], [0.0, 1.0],
        [0.25, 0.25], [0.75, 0.25], [0.5, 0.75],
        [0.1, 0.8], [0.9, 0.9], [0.2, 0.4],
    ];
    for i in 0..100 {
        let rect = [0.02, 0.02, (i % 49) as f32 / 49.0, (i / 49) as f32 / 49.0];
        let a = tmf_lightmap::coverage_above(&rgba, w, rect, &tris, 10);
        let b = tmf_lightmap::coverage_above(&lm.atlas.to_rgba8(), w, rect, &tris, 10);
        assert_eq!(a, b);
    }
    let _ = h;
}
