//! Clip blocks of the game's own tracks and the zones that choose them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use tmf_editor::catalog::BlockKind;
use tmf_editor::challenge::Challenge;
use tmf_editor::BlockCatalog;

const ENVS: [&str; 7] = ["Stadium", "Island", "Bay", "Coast", "Rally", "Alpine", "Speed"];

/// Tracks whose file lacks end pieces the rule asks for, and how many. Not explained: the same side of the same block has
/// its end piece in other tracks (`StadiumSculptBridgeSuspendSlope2`: 12 with, these 16 without).
const STORED_WITHOUT: [(&str, usize); 6] =
    [("StadiumC4", 4), ("StadiumC5", 6), ("StadiumD4", 4), ("StadiumD5", 2), ("StarBayE", 1), ("BaseRally", 2)];

fn tracks(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            tracks(&p, out);
        } else if p.to_string_lossy().to_ascii_lowercase().ends_with(".challenge.gbx") {
            out.push(p);
        }
    }
    out.sort();
}

#[test]
#[ignore = "needs the game install"]
fn survey() {
    let packs = tmf_paths::find_packs(None).expect("packs");
    let set = tmf_pak::PackSet::open(&packs).unwrap();
    for e in set.list() {
        if matches!(e.class_id, 0x0305_C000..=0x0305_E000) {
            let a = tmf_gbx::archive::read_archive(set.open_stream_ref(e.file_ref).unwrap());
            println!("ZONE {} {} class {:x} stop {:?}", e.pack, e.path, e.class_id, a.stop.as_ref().map(|s| (&s.message, s.offset)));
            for r in &a.refs.refs {
                println!("   ref {} {:?}", r.node_index, a.refs.resolve(e.path, r));
            }
            if let Ok(b) = set.read_ref(e.file_ref) {
                println!("   text {}", b.iter().map(|&c| if (32..127).contains(&c) { c as char } else { '.' }).collect::<String>());
            }
        }
    }
    let mut maps = Vec::new();
    tracks(&tmf_paths::game_dir_of(&packs).join("GameData/Tracks"), &mut maps);
    let parsed: Vec<Challenge> = maps
        .iter()
        .filter_map(|p| Challenge::parse(&tmf_editor::challenge::challenge_bytes(&std::fs::read(p).ok()?).ok()?).ok())
        .collect();
    println!("{} tracks, {} parsed", maps.len(), parsed.len());
    for env in ENVS {
        let cat = BlockCatalog::load(&set, Some(env)).unwrap();
        println!("== {env} failed {:?}", cat.failed);
        for i in cat.blocks.values().filter(|i| i.is_clip() || i.is_terrain()) {
            println!(
                "  {:?} {} ground units {} mobils {} air units {} mobils {} asym {:?} surface {:?} pos {}",
                i.kind,
                i.name,
                i.ground.len(),
                i.ground_variants,
                i.air.len(),
                i.air_variants,
                i.asym_clip,
                i.ground.first().and_then(|u| u.surface.clone()),
                i.catalog_position,
            );
        }
        let mut seen: BTreeMap<(String, u32, u8, i32), usize> = BTreeMap::new();
        let mut n = 0;
        for c in parsed.iter().filter(|c| c.environment() == env) {
            n += 1;
            for b in c.blocks.iter().filter(|b| cat.get(&b.name).is_some_and(|i| i.kind == BlockKind::Clip)) {
                *seen.entry((b.name.clone(), b.flags, b.dir as u8, i32::from(b.pos[1]))).or_default() += 1;
            }
        }
        println!("  {n} tracks, clip blocks (name, flags, dir, y):");
        for (k, v) in seen {
            println!("    {} {:x} {} y {}: {v}", k.0, k.1, k.2, k.3);
        }
    }
}

/// Per frontier block, variant and turn: what lies in the eight cells around it, turned back into the block's frame.
#[test]
#[ignore = "needs the game install"]
fn survey_frontiers() {
    let packs = tmf_paths::find_packs(None).expect("packs");
    let set = tmf_pak::PackSet::open(&packs).unwrap();
    let mut maps = Vec::new();
    tracks(&tmf_paths::game_dir_of(&packs).join("GameData/Tracks"), &mut maps);
    let parsed: Vec<Challenge> = maps
        .iter()
        .filter_map(|p| Challenge::parse(&tmf_editor::challenge::challenge_bytes(&std::fs::read(p).ok()?).ok()?).ok())
        .collect();
    let around = [(0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1), (1, 0), (1, 1)];
    for env in ENVS {
        let cat = BlockCatalog::load(&set, Some(env)).unwrap();
        let mut seen: BTreeMap<(String, u32, String), (usize, String)> = BTreeMap::new();
        let mut stats: BTreeMap<String, usize> = BTreeMap::new();
        for (c, p) in parsed.iter().zip(&maps).filter(|c| c.0.environment() == env) {
            let mut land: BTreeMap<(i32, i32), Vec<&tmf_editor::Block>> = BTreeMap::new();
            for b in c.blocks.iter().filter(|b| cat.get(&b.name).is_some_and(|i| i.is_terrain())) {
                land.entry((i32::from(b.pos[0]), i32::from(b.pos[2]))).or_default().push(b);
                *stats.entry(format!("{} y {} flags {:x}", b.name, b.pos[1], b.flags)).or_default() += 1;
            }
            for (k, v) in &land {
                if v.len() > 1 {
                    *stats.entry(format!("column of {}: {:?}", v.len(), v.iter().map(|b| (b.name.as_str(), b.pos[1])).collect::<Vec<_>>())).or_default() += 1;
                }
                let b = v[0];
                if cat.get(&b.name).is_some_and(|i| i.kind != BlockKind::Frontier) {
                    continue;
                }
                let sight: Vec<String> = (0..8)
                    .map(|i| {
                        let (dx, dz) = around[(i + 2 * b.dir as usize) % 8];
                        let (x, z) = (k.0 + dx, k.1 + dz);
                        if x < 0 || z < 0 || x >= c.size[0] as i32 || z >= c.size[2] as i32 {
                            return "out".to_string();
                        }
                        match land.get(&(x, z)) {
                            Some(v) => format!("{}{:+}", v[0].name.trim_start_matches(env), i32::from(v[0].pos[1]) - i32::from(b.pos[1])),
                            None => format!("-{}", b.pos[1]),
                        }
                    })
                    .collect();
                let e = seen.entry((b.name.clone(), b.flags & 0x3f, sight.join(" "))).or_default();
                e.0 += 1;
                e.1 = format!("{} {:?} dir {}", p.file_name().unwrap().to_string_lossy(), b.pos, b.dir as u8);
            }
        }
        println!("== {env}");
        for (k, n) in stats {
            println!("  {k}: {n}");
        }
        let mut rows: Vec<_> = seen.into_iter().collect();
        rows.sort_by(|a, b| (&a.0.0, a.0.1, b.1.0).cmp(&(&b.0.0, b.0.1, a.1.0)));
        let mut last = (String::new(), 0, 0);
        for ((name, variant, sight), (n, at)) in rows {
            last = if (last.0.as_str(), last.1) == (name.as_str(), variant) { (name.clone(), variant, last.2 + 1) } else { (name.clone(), variant, 0) };
            if last.2 < 12 {
                println!("  {name} v{variant}: {n} x [{sight}] {at}");
            }
        }
    }
}

/// Recomputes every flat and border block of the game's tracks from the columns around it.
#[test]
#[ignore = "needs the game install"]
fn borders_follow_from_the_neighbours() {
    use tmf_editor::terrain::Terrain;
    let packs = tmf_paths::find_packs(None).expect("packs");
    let set = tmf_pak::PackSet::open(&packs).unwrap();
    let mut maps = Vec::new();
    tracks(&tmf_paths::game_dir_of(&packs).join("GameData/Tracks"), &mut maps);
    let mut bad_envs = Vec::new();
    for env in ENVS {
        let cat = BlockCatalog::load(&set, Some(env)).unwrap();
        for z in &cat.zones {
            println!("{env} zone {z:?}");
            assert!(cat.get(&z.block).is_some() && z.clip.as_ref().is_none_or(|c| cat.get(c).is_some()), "{z:?}");
        }
        for i in cat.blocks.values().filter(|i| i.is_terrain()) {
            println!("{env} {} models {:?}", i.name, i.ground_models);
        }
        let base = match env {
            "Stadium" => 0,
            "Bay" | "Island" => 4,
            _ => 3,
        };
        let Some(t) = Terrain::new(&cat, base) else {
            println!("{env}: no root zone");
            bad_envs.push(env);
            continue;
        };
        println!("{env}: root {}", t.root_block());
        let (mut good, mut bad, mut lost, mut model, mut carried) = (0, 0, 0, 0, BTreeMap::new());
        let mut in_track: BTreeMap<String, usize> = BTreeMap::new();
        for p in &maps {
            let Some(c) = std::fs::read(p).ok().and_then(|b| Challenge::parse(&tmf_editor::challenge::challenge_bytes(&b).ok()?).ok()) else { continue };
            if c.environment() != env {
                continue;
            }
            let map = tmf_editor::Map::from_challenge(c);
            let cols = t.columns(&map);
            let occ = map.occupancy(&cat);
            for b in map.blocks() {
                let Some(info) = cat.get(&b.name).filter(|i| i.is_terrain()) else { continue };
                let at = [i32::from(b.pos[0]), i32::from(b.pos[2])];
                let above = [at[0], i32::from(b.pos[1]) + 1, at[1]];
                for &i in occ.get(&above).into_iter().flatten().filter(|&&i| map.blocks()[i].is_ground()) {
                    *carried.entry((b.name.clone(), cat.get(&map.blocks()[i].name).map(|i| format!("{:?}", i.kind)))).or_insert(0) += 1;
                }
                if (b.flags >> 6 & 0x3f) as usize >= info.ground_models.get((b.flags & 0x3f) as usize).copied().unwrap_or(0).max(1) {
                    model += 1;
                }
                let tops: std::collections::BTreeSet<_> = t.levels(b).iter().filter_map(|l| l.last().copied()).collect();
                let Some(&level) = tops.first() else {
                    lost += 1;
                    continue;
                };
                if tops.iter().any(|&l| t.fits(b, t.outside(&cols, at, l))) {
                    good += 1;
                } else {
                    bad += 1;
                    *in_track.entry(p.file_name().unwrap().to_string_lossy().into_owned()).or_default() += 1;
                    if bad <= 10 {
                        println!("{env}: {} {:x} {:?} {:?} outside {:08b} {}", b.name, b.flags, b.dir, b.pos, t.outside(&cols, at, level), p.display());
                    }
                }
            }
        }
        println!("{env}: {good} right, {bad} wrong, {lost} without a way down, {model} models out of range; ground blocks on {carried:?}");
        println!("{env}: wrong in {in_track:?}");
        if bad * 100 > good {
            bad_envs.push(env);
        }
    }
    assert!(bad_envs.is_empty(), "{bad_envs:?}");
}

/// Recomputes the clip blocks of the game's tracks and prints what the clip models are made of.
#[test]
#[ignore = "needs the game install"]
fn clips_follow_from_the_neighbours() {
    use std::collections::BTreeSet;
    let packs = tmf_paths::find_packs(None).expect("packs");
    let set = tmf_pak::PackSet::open(&packs).unwrap();
    let mut maps = Vec::new();
    tracks(&tmf_paths::game_dir_of(&packs).join("GameData/Tracks"), &mut maps);
    let mut off = std::collections::BTreeMap::new();
    for env in ENVS {
        let cat = BlockCatalog::load(&set, Some(env)).unwrap();
        for i in cat.blocks.values().filter(|i| i.is_clip()) {
            println!("{env} {} zone clip {}", i.name, cat.zones.iter().any(|z| z.clip.as_deref() == Some(&i.name)));
            model_files(&set, i.pack_path.split_once(':').map_or("", |p| p.1), 1);
        }
        let base = match env {
            "Stadium" => 0,
            "Bay" | "Island" => 4,
            _ => 3,
        };
        println!("{env}: unreadable {:?}", cat.failed);
        let mut at_block: std::collections::BTreeMap<String, (usize, usize)> = Default::default();
        let mut unknown: std::collections::BTreeMap<String, usize> = Default::default();
        let (mut same, mut missing, mut extra, mut ms) = (0, 0, 0, 0.0f64);
        for p in &maps {
            let Some(c) = std::fs::read(p).ok().and_then(|b| Challenge::parse(&tmf_editor::challenge::challenge_bytes(&b).ok()?).ok()) else { continue };
            if c.environment() != env {
                continue;
            }
            let map = tmf_editor::Map::from_challenge(c);
            let stored: BTreeSet<(String, [u8; 3], bool)> =
                map.blocks().iter().filter(|b| cat.get(&b.name).is_some_and(|i| i.is_clip())).map(|b| (b.name.clone(), b.pos, b.is_ground())).collect();
            for b in map.blocks().iter().filter(|b| cat.get(&b.name).is_none()) {
                *unknown.entry(b.name.clone()).or_default() += 1;
            }
            let t0 = std::time::Instant::now();
            let ours: BTreeSet<_> = tmf_editor::clips::clip_cells(&map, &cat, base).iter().map(|c| c.block()).map(|b| (b.name.clone(), b.pos, b.is_ground())).collect();
            ms = ms.max(t0.elapsed().as_secs_f64() * 1e3);
            for b in map.blocks() {
                let Some(info) = cat.get(&b.name).filter(|i| !i.is_clip() && !i.is_terrain()) else { continue };
                for pu in tmf_editor::map::placed_units(info, b, tmf_editor::map::Convention::GAME) {
                    for (k, clip) in pu.unit.clips.iter().enumerate() {
                        let Some(clip) = clip else { continue };
                        let s = tmf_editor::map::world_side(k, b.dir, tmf_editor::map::Convention::GAME);
                        let at = [pu.cell[0] + s.0, pu.cell[1], pu.cell[2] + s.1];
                        let has = |set: &BTreeSet<(String, [u8; 3], bool)>| set.iter().any(|c| c.1.map(i32::from) == at);
                        if has(&ours) || has(&stored) {
                            if !has(&stored) || b.name == "StadiumSculptBridgeSuspendSlope2" && pu.unit.offset == [0, 1, 2] {
                                println!("{env}: {} at {at:?} beside {}: stored {}", p.file_name().unwrap().to_string_lossy(), b.name, has(&stored));
                            }
                            let e = at_block.entry(format!("{} {} {:?} side {k} {clip}", b.name, b.is_ground(), pu.unit.offset)).or_default();
                            e.0 += usize::from(has(&stored));
                            e.1 += usize::from(!has(&stored));
                        }
                    }
                }
            }
            same += stored.intersection(&ours).count();
            for (what, b) in stored.difference(&ours).map(|b| ("missing", b)).chain(ours.difference(&stored).map(|b| ("extra", b))) {
                let n = if what == "missing" { &mut missing } else { &mut extra };
                *n += 1;
                *off.entry(p.file_name().unwrap().to_string_lossy().split('.').next().unwrap().to_string()).or_insert(0) += 1;
                if *n <= 20 {
                    println!("{env}: {what} {b:?} {}", p.display());
                    for c in tmf_editor::clips::clip_cells(&map, &cat, base).iter().filter(|c| c.block().pos == b.1) {
                        println!("      sides {:?}", c.sides);
                    }
                    let at = b.1.map(i32::from);
                    let occ = map.occupancy(&cat);
                    for c in [[0, 0, 0], [0, 0, 1], [1, 0, 0], [0, 0, -1], [-1, 0, 0], [0, -1, 0], [0, 1, 0]] {
                        for &i in occ.get(&[0, 1, 2].map(|k| at[k] + c[k])).into_iter().flatten() {
                            let o = &map.blocks()[i];
                            println!("      {c:?}: {} {:?} {:?} {:x}", o.name, o.pos, o.dir, o.flags);
                        }
                    }
                    for o in map.blocks().iter().filter(|o| cat.get(&o.name).is_none() && (0..3).all(|k| (i32::from(o.pos[k]) - at[k]).abs() <= 4)) {
                        println!("      unknown: {} {:?} {:?} {:x}", o.name, o.pos, o.dir, o.flags);
                    }
                    for o in map.blocks().iter().filter(|o| i32::from(o.pos[0]) == at[0] && i32::from(o.pos[2]) == at[2] && cat.get(&o.name).is_some_and(|i| i.is_terrain())) {
                        println!("      column: {} {:?} {:x}", o.name, o.pos, o.flags);
                    }
                }
            }
        }
        println!("{env}: not in the catalog {unknown:?}");
        for (k, (with, without)) in at_block.iter().filter(|(_, v)| v.1 > 0) {
            println!("{env}: {k}: end piece stored {with} times, not {without} times");
        }
        println!("{env}: {same} clip blocks the same, {missing} missing, {extra} extra, at most {ms:.2} ms a track");
    }
    let open: std::collections::BTreeMap<String, usize> = STORED_WITHOUT.iter().map(|&(t, n)| (t.to_string(), n)).collect();
    assert_eq!(off, open);
}

fn model_files(set: &tmf_pak::PackSet, path: &str, depth: usize) {
    let Some(r) = set.resolve(path) else { return };
    let Ok(stream) = set.open_stream_ref(r) else { return };
    let a = tmf_gbx::archive::read_archive(stream);
    for r in &a.refs.refs {
        let Some(p) = a.refs.resolve(path, r).or_else(|| Some(format!("{}\\{}", path.split('\\').next()?, a.refs.declared_path(r)?))) else { continue };
        println!("{}{} {p}", "  ".repeat(depth), r.node_index);
        if depth < 4 && !p.contains("Clip.TMEDClip") {
            model_files(set, &p, depth + 1);
        }
    }
}
