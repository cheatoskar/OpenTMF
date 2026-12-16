//! Find the lightmap of a map and store the atlas as PNG.
//!
//! Usage: `lightmap-dump <map.Challenge.Gbx | replay.Replay.Gbx> [--game <game folder>] [--out <folder>]`
//! Default: game folder and output (`<extract>/lightmap`) from `tmf-paths`.
//! The PNG is in atlas orientation (row 0 = atlas v 0, outside block top left).

use std::path::PathBuf;

use tmf_lightmap::{challenge_from_replay, default_search_dirs, load_for_map, map_ident};

/// Lists all cache ZIPs with UID, mood, size and grid (errors per file are shown).
fn scan(dirs: &[PathBuf]) {
    let (mut ok, mut bad) = (0, 0);
    for d in dirs {
        let mut stack = vec![d.clone()];
        while let Some(p) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&p) else {
                continue;
            };
            for e in rd.flatten() {
                let q = e.path();
                if q.is_dir() {
                    stack.push(q);
                    continue;
                }
                let name = q.file_name().unwrap().to_string_lossy().to_string();
                if !name.to_ascii_lowercase().ends_with(".lightmap.zip") {
                    continue;
                }
                let r = tmf_lightmap::locate::read_zip_entry(&q, "LightMapCache.Gbx")
                    .and_then(|b| tmf_lightmap::CacheInfo::parse(&b));
                match r {
                    Ok(c) => {
                        ok += 1;
                        println!(
                            "{}\t{}\t{}\t{:?}\t{} {:?} {:?}\t{}",
                            c.map_uid,
                            c.decoration,
                            c.size,
                            c.maps,
                            c.flag,
                            c.params_u32,
                            c.params_f32,
                            name
                        );
                    }
                    Err(e) => {
                        bad += 1;
                        println!("ERROR {name}: {e}");
                    }
                }
            }
        }
    }
    println!("{ok} read, {bad} errors");
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut input = None;
    let mut game = tmf_paths::find_packs(None).map_or_else(PathBuf::new, |p| tmf_paths::game_dir_of(&p));
    let mut out = tmf_paths::extract_dir().unwrap_or_default().join("lightmap");
    while let Some(a) = args.next() {
        match a.as_str() {
            "--game" => game = PathBuf::from(args.next().expect("--game <folder>")),
            "--out" => out = PathBuf::from(args.next().expect("--out <folder>")),
            "--scan" => {
                scan(&default_search_dirs(&game));
                return;
            }
            _ => input = Some(PathBuf::from(a)),
        }
    }
    let Some(input) = input else {
        eprintln!(
            "Usage: lightmap-dump <Challenge.Gbx|Replay.Gbx> [--game <folder>] [--out <folder>]"
        );
        std::process::exit(2);
    };
    let bytes = std::fs::read(&input).expect("read input");
    let map = if input
        .to_string_lossy()
        .to_ascii_lowercase()
        .contains(".replay.")
    {
        challenge_from_replay(&bytes).expect("embedded map")
    } else {
        bytes
    };
    let ident = map_ident(&map).expect("map header");
    println!(
        "Map {} by {}, UID {}, environment {}, mood {}",
        ident.name, ident.author, ident.uid, ident.environment, ident.decoration
    );
    let dirs = default_search_dirs(&game);
    let lm = match load_for_map(&map, &dirs) {
        Ok(lm) => lm,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    println!("Cache: {}", lm.source.display());
    println!(
        "Atlas {}×{} {:?}, {} mip levels; grid {:?}; parameters {:?} {:?} {}; SortMode {} AllocMode {}",
        lm.atlas.width,
        lm.atlas.height,
        lm.atlas.format,
        lm.atlas.mips.len(),
        lm.cache.maps,
        lm.cache.params_u32,
        lm.cache.params_f32,
        lm.cache.flag,
        lm.cache.sort_mode,
        lm.cache.alloc_mode
    );
    std::fs::create_dir_all(&out).expect("output folder");
    let safe: String = ident
        .name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let png = out.join(format!("{safe}.{}.atlas.png", ident.decoration));
    let rgba = lm.atlas.to_rgba8();
    image::save_buffer(
        &png,
        &rgba,
        lm.atlas.width,
        lm.atlas.height,
        image::ColorType::Rgba8,
    )
    .expect("write PNG");
    // Channel statistics (for the findings on channel assignment)
    let mut sum = [0u64; 4];
    let mut gray = 0u64;
    for p in rgba.as_chunks::<4>().0 {
        for k in 0..4 {
            sum[k] += p[k] as u64;
        }
        if p[0].abs_diff(p[1]) < 8 && p[1].abs_diff(p[2]) < 8 {
            gray += 1;
        }
    }
    let n = (rgba.len() / 4) as f64;
    println!(
        "Means R {:.1} G {:.1} B {:.1} A {:.1}; grey texels {:.1} %",
        sum[0] as f64 / n,
        sum[1] as f64 / n,
        sum[2] as f64 / n,
        sum[3] as f64 / n,
        gray as f64 / n * 100.0
    );
    println!("PNG: {}", png.display());
}
