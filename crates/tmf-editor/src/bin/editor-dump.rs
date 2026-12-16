//! `editor-dump catalog [env]` | `editor-dump parse <file|dir>...` | `editor-dump roundtrip <file|dir>...`
//!
//! Replays are accepted wherever a challenge is (their embedded map is used).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use tmf_editor::catalog::{BlockCatalog, WaypointType};
use tmf_editor::challenge::Challenge;
use tmf_pak::PackSet;

fn files(args: &[String]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for a in args {
        let p = PathBuf::from(a);
        if p.is_dir() {
            let mut stack = vec![p];
            while let Some(d) = stack.pop() {
                let Ok(rd) = std::fs::read_dir(&d) else { continue };
                for e in rd.flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        stack.push(p);
                    } else if p.to_string_lossy().to_ascii_lowercase().ends_with(".gbx") {
                        out.push(p);
                    }
                }
            }
        } else {
            out.push(p);
        }
    }
    out.sort();
    out
}

pub fn load_challenge(p: &Path) -> Result<Challenge, String> {
    let bytes = std::fs::read(p).map_err(|e| e.to_string())?;
    let map = tmf_editor::challenge::challenge_bytes(&bytes).map_err(|e| e.to_string())?;
    Challenge::parse(&map).map_err(|e| e.to_string())
}

fn packs() -> PackSet {
    let dir = tmf_paths::find_packs(None).expect("packs folder not found (TMF_PACKS)");
    PackSet::open(&dir).expect("open packs")
}

fn catalog(env: Option<&str>) {
    let set = packs();
    let t = std::time::Instant::now();
    let cat = BlockCatalog::load(&set, env).expect("catalog");
    println!("{} block infos in {:.2} s, {} incomplete", cat.blocks.len(), t.elapsed().as_secs_f64(), cat.failed.len());
    for (p, why) in &cat.failed {
        println!("  incomplete: {p}: {why}");
    }
    let mut per_env: BTreeMap<(&str, String), usize> = BTreeMap::new();
    let mut waypoints: BTreeMap<(&str, String), usize> = BTreeMap::new();
    for b in cat.blocks.values() {
        *per_env.entry((&b.collection, format!("{:?}", b.kind))).or_default() += 1;
        if b.waypoint != WaypointType::None {
            *waypoints.entry((&b.collection, format!("{:?}", b.waypoint))).or_default() += 1;
        }
    }
    for env in ["Stadium", "Alpine", "Bay", "Coast", "Island", "Rally", "Speed"] {
        if environment_matches(env, &cat) {
            println!("decoration sizes {env}: {:?}", tmf_editor::catalog::decoration_sizes(&set, env).unwrap_or_default());
        }
    }
    println!("\nper environment and kind:");
    for ((e, k), n) in &per_env {
        println!("  {e:<10} {k:<10} {n}");
    }
    println!("\nwaypoints:");
    for ((e, k), n) in &waypoints {
        println!("  {e:<10} {k:<12} {n}");
    }
    println!("\nfolders:");
    for (folder, blocks) in cat.folders() {
        let env = blocks.first().map_or("", |b| b.collection.as_str());
        println!("  {env:<8} {folder:<32} {:>3}  {}", blocks.len(), blocks.iter().take(4).map(|b| b.name.as_str()).collect::<Vec<_>>().join(", "));
    }
    println!("\nblocks:");
    for b in cat.blocks.values() {
        let gs = b.size(true);
        let as_ = b.size(false);
        let clips: usize = b.ground.iter().chain(&b.air).map(|u| u.clips.iter().flatten().count()).sum();
        let heads: Vec<String> = b.ground.iter().chain(&b.air).filter(|u| u.head != [0; 3]).map(|u| format!("{:?}", u.head)).take(2).collect();
        println!(
            "  {:<8} {:<44} {:<9} {:<26} pos {:>3} ground {:>2} {:?} air {:>2} {:?} var {}/{} wp {:?} clips {} cw {:?} {}",
            b.collection,
            b.name,
            format!("{:?}", b.kind),
            b.folder,
            b.catalog_position,
            b.ground.len(),
            gs,
            b.air.len(),
            as_,
            b.ground_variants,
            b.air_variants,
            b.waypoint,
            clips,
            &b.collector_words[3..],
            heads.join(" ")
        );
    }
}

fn environment_matches(env: &str, cat: &BlockCatalog) -> bool {
    cat.blocks.values().any(|b| b.collection == env)
}

fn parse(args: &[String]) {
    let mut ok = 0;
    let mut errs: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for f in files(args) {
        match load_challenge(&f) {
            Ok(c) => {
                ok += 1;
                if args.len() == 1 && !Path::new(&args[0]).is_dir() {
                    println!("{c:#?}");
                }
            }
            Err(e) => errs.entry(e).or_default().push(f.display().to_string()),
        }
    }
    println!("parsed {ok}, failed {}", errs.values().map(Vec::len).sum::<usize>());
    for (e, fs) in &errs {
        println!("  {:>4}x {e}  (e.g. {})", fs.len(), fs[0]);
    }
}

fn roundtrip(args: &[String]) {
    let (mut same, mut differ, mut failed, mut identical_bytes) = (0, 0, 0, 0);
    for f in files(args) {
        let bytes = match std::fs::read(&f).map_err(|e| e.to_string()).and_then(|b| tmf_editor::challenge::challenge_bytes(&b).map_err(|e| e.to_string())) {
            Ok(b) => b,
            Err(e) => {
                println!("skip {}: {e}", f.display());
                continue;
            }
        };
        let Ok(a) = Challenge::parse(&bytes) else {
            failed += 1;
            continue;
        };
        let written = match a.write() {
            Ok(w) => w,
            Err(e) => {
                println!("write failed {}: {e}", f.display());
                failed += 1;
                continue;
            }
        };
        match Challenge::parse(&written) {
            Ok(b) if b == a => {
                same += 1;
                let orig = tmf_replay::gbx::Container::parse(&bytes).unwrap();
                let new = tmf_replay::gbx::Container::parse(&written).unwrap();
                if orig.body == new.body && orig.header_chunks.iter().map(|h| &h.data).eq(new.header_chunks.iter().map(|h| &h.data)) {
                    identical_bytes += 1;
                } else if std::env::var_os("EDITOR_DIFF").is_some() {
                    let pos = orig.body.iter().zip(&new.body).position(|(x, y)| x != y);
                    println!("bytes differ {}: body {} vs {} first diff {:?}", f.display(), orig.body.len(), new.body.len(), pos);
                    if let Some(p) = pos {
                        let a = p.saturating_sub(8);
                        println!("   old {:02x?}
   new {:02x?}", &orig.body[a..(p + 16).min(orig.body.len())], &new.body[a..(p + 16).min(new.body.len())]);
                    }
                    for (h, n) in orig.header_chunks.iter().zip(&new.header_chunks) {
                        if h.data != n.data {
                            println!("   header {:08x}: {} vs {} bytes", h.id, h.data.len(), n.data.len());
                            let p = h.data.iter().zip(&n.data).position(|(x, y)| x != y).unwrap_or(0);
                            let a = p.saturating_sub(8);
                            println!("   old {:02x?}
   new {:02x?}", &h.data[a..(p + 16).min(h.data.len())], &n.data[a..(p + 16).min(n.data.len())]);
                        }
                    }
                }
            }
            Ok(_) => {
                differ += 1;
                println!("model differs: {}", f.display());
            }
            Err(e) => {
                differ += 1;
                println!("re-read failed {}: {e}", f.display());
            }
        }
    }
    println!("round trip: {same} identical models ({identical_bytes} byte-identical header+body), {differ} differ, {failed} unreadable");
}

fn analyze(args: &[String]) {
    use tmf_editor::map::{Convention, Issue, Map};
    let set = packs();
    let cat = BlockCatalog::load(&set, Some("Stadium")).expect("catalog");
    let convs = Convention::all();
    let mut conn = [(0usize, 0usize, 0usize); 4];
    let (mut maps, mut blocks, mut unknown) = (0, 0, 0);
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    let mut unknown_names: BTreeMap<String, usize> = BTreeMap::new();
    let (mut cp_same, mut cp_diff, mut complete, mut tails) = (0, 0, 0, 0);
    let mut ground_dy: BTreeMap<i32, usize> = BTreeMap::new();
    let mut ground_examples: BTreeMap<String, usize> = BTreeMap::new();
    let mut overlap_names: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut per_clip: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut free_entries = 0usize;
    let mut road_pred: BTreeMap<String, (usize, usize, usize)> = BTreeMap::new();
    // road name -> (local neighbour mask, dir) -> variant -> count
    let mut road: BTreeMap<String, VariantsByNeighbours> = BTreeMap::new();
    let mut per_block_open: BTreeMap<String, usize> = BTreeMap::new();
    for f in files(args) {
        let Ok(c) = load_challenge(&f) else { continue };
        if c.environment() != "Stadium" {
            continue;
        }
        maps += 1;
        if c.tail.is_some() {
            tails += 1;
        }
        let map = Map::from_challenge(c.clone());
        for b in c.blocks.iter().filter(|b| !b.is_free()) {
            blocks += 1;
            if cat.get(&b.name).is_none() {
                unknown += 1;
                *unknown_names.entry(b.name.clone()).or_default() += 1;
            }
        }
        for (k, conv) in convs.iter().enumerate() {
            let s = map.clip_stats(&cat, *conv);
            conn[k].0 += s.connected;
            conn[k].1 += s.blocked;
            conn[k].2 += s.open_air;
        }
        free_entries += c.blocks.iter().filter(|b| b.is_free()).count();
        {
            use tmf_editor::map::{placed_units, world_side};
            let occ = map.occupancy(&cat);
            for b in c.blocks.iter().filter(|b| !b.is_free()) {
                let Some(info) = cat.get(&b.name) else { continue };
                if info.kind != tmf_editor::catalog::BlockKind::Road || b.name != "StadiumRoadMain" { continue; }
                let pu = placed_units(info, b, Convention::GAME);
                let Some(u) = pu.first() else { continue };
                let mut mask = 0u8;
                for k in 0..4 {
                    let st = world_side(k, b.dir, Convention::GAME);
                    let n = [u.cell[0] + st.0, u.cell[1], u.cell[2] + st.1];
                    if occ.get(&n).is_some_and(|v| v.iter().any(|&j| c.blocks[j].name.starts_with("StadiumRoadMain"))) {
                        mask |= 1 << k;
                    }
                }
                *road.entry(b.name.clone()).or_default().entry((mask, b.is_ground() as u8)).or_default().entry(b.variant()).or_default() += 1;
            }
        }
        {
            use tmf_editor::map::RoadShape;
            let occ = map.occupancy(&cat);
            for (i, b) in c.blocks.iter().enumerate() {
                if b.is_free() || !cat.get(&b.name).is_some_and(|x| x.kind == tmf_editor::catalog::BlockKind::Road) {
                    continue;
                }
                let (shape, dir) = RoadShape::for_connections(map.road_connections(&cat, i, &occ));
                let e = road_pred.entry(b.name.clone()).or_default();
                e.0 += 1;
                if shape as u32 == b.flags & 0x3F {
                    e.1 += 1;
                    if dir == b.dir || matches!(shape, RoadShape::Cross | RoadShape::Base) {
                        e.2 += 1;
                    }
                }
            }
        }
        let st = map.clip_stats(&cat, Convention::GAME);
        for issue in &st.open {
            if let Issue::OpenClip { clip, index, .. } = issue {
                per_clip.entry(clip.clone()).or_default().1 += 1;
                *per_block_open.entry(c.blocks[*index].name.clone()).or_default() += 1;
            }
        }
        for b in c.blocks.iter().filter(|b| !b.is_free()) {
            if let Some(info) = cat.get(&b.name) {
                if info.is_clip() { continue; }
                for u in info.units(b.is_ground()) {
                    for cl in u.clips.iter().flatten() {
                        per_clip.entry(cl.clone()).or_default().0 += 1;
                    }
                }
            }
        }
        let mut m2 = map.clone();
        m2.prepare_save(&cat);
        if m2.challenge.checkpoints == c.checkpoints { cp_same += 1 } else { cp_diff += 1 }
        if map.is_complete(&cat) {
            complete += 1;
        }
        for issue in map.validate(&cat) {
            let key = match &issue {
                Issue::GroundNotOnTerrain { index, y, terrain } => {
                    *ground_dy.entry(y - terrain).or_default() += 1;
                    *ground_examples.entry(format!("{} dy {}", c.blocks[*index].name, y - terrain)).or_default() += 1;
                    "GroundNotOnTerrain".to_string()
                }
                Issue::Overlap { a, b, .. } => {
                    let mut p = [c.blocks[*a].name.clone(), c.blocks[*b].name.clone()];
                    p.sort();
                    *overlap_names.entry((p[0].clone(), p[1].clone())).or_default() += 1;
                    "Overlap".to_string()
                }
                other => format!("{other:?}").split([' ', '(', '{']).next().unwrap_or("").to_string(),
            };
            *kinds.entry(key).or_default() += 1;
        }
    }
    println!("{maps} Stadium maps, {blocks} blocks, {unknown} with names not in the catalog, {tails} with MediaTracker tail");
    for (n, c) in unknown_names.iter().take(20) {
        println!("  unknown {n}: {c}");
    }
    for (k, conv) in convs.iter().enumerate() {
        let (c, b, o) = conn[k];
        println!("convention {conv:?}: clip sides connected {c}, blocked {b}, open {o} -> {:.1} % connected", 100.0 * c as f64 / (c + b + o).max(1) as f64);
    }
    for (n, (all, open)) in &per_clip {
        println!("  clip {n:<36} sides {all:>6} open {open:>6} ({:.0} % connected)", 100.0 * (all - open) as f64 / (*all).max(1) as f64);
    }
    let mut po: Vec<_> = per_block_open.into_iter().collect();
    po.sort_by_key(|e| std::cmp::Reverse(e.1));
    for (n, c) in po.iter().take(25) {
        println!("  open sides on {n}: {c}");
    }
    println!("free entries: {free_entries}");
    for (n, (all, shape, both)) in &road_pred {
        println!("  road shape {n}: {all} blocks, shape predicted {shape}, shape+dir {both}");
    }
    for (n, m) in &road {
        for ((mask, ground), vars) in m {
            println!("  road {n} local mask {mask:04b} ground {ground}: variants {vars:?}");
        }
    }
    println!("checkpoint list recomputed: {cp_same} equal, {cp_diff} differ; complete maps {complete}");
    println!("issues: {kinds:?}");
    println!("ground dy: {ground_dy:?}");
    let mut ge: Vec<_> = ground_examples.into_iter().collect();
    ge.sort_by_key(|e| std::cmp::Reverse(e.1));
    for (n, c) in ge.iter().take(15) {
        println!("  ground {n}: {c}");
    }
    let mut ov: Vec<_> = overlap_names.into_iter().collect();
    ov.sort_by_key(|e| std::cmp::Reverse(e.1));
    for ((a, b), c) in ov.iter().take(15) {
        println!("  overlap {a} / {b}: {c}");
    }
}

/// One line per map: price, then name=count for all blocks (for fitting the price formula).
fn prices(args: &[String]) {
    let set = packs();
    let cat = BlockCatalog::load(&set, Some("Stadium")).expect("catalog");
    for f in files(args) {
        let Ok(c) = load_challenge(&f) else { continue };
        if c.environment() != "Stadium" || !c.xml.contains("exever=\"2.11") {
            continue;
        }
        let mut units = 0;
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for b in c.blocks.iter().filter(|b| !b.is_free()) {
            *counts.entry(&b.name).or_default() += 1;
            units += cat.get(&b.name).map_or(0, |i| i.units(b.is_ground()).len());
        }
        let list: Vec<String> = counts.iter().map(|(n, k)| format!("{n}={k}")).collect();
        println!("{} {} {} {} {}", c.info.cost, c.uid(), c.blocks.len(), units, list.join(" "));
    }
}

/// Edits maps that carry MediaTracker data (remove the first, middle and last block in turn) and
/// checks the written file reads back with the same blocks and the tail kept.
fn edit(args: &[String]) {
    let (mut ok, mut invalidated, mut bad) = (0, 0, 0);
    for f in files(args) {
        let Ok(c) = load_challenge(&f) else { continue };
        if c.tail.is_none() || c.blocks.is_empty() {
            continue;
        }
        for i in [0, c.blocks.len() / 2, c.blocks.len() - 1] {
            let mut e = c.clone();
            e.blocks.remove(i);
            match e.write() {
                Err(tmf_editor::Error::TailInvalidated) => invalidated += 1,
                Err(err) => {
                    bad += 1;
                    println!("{}: write failed: {err}", f.display());
                }
                Ok(bytes) => {
                    let sorted = |v: &[tmf_editor::Block]| {
                        let mut k: Vec<String> = v
                            .iter()
                            .map(|b| {
                                let skin = b.skin.as_ref().map(|s| (&s.author, &s.text, &s.pack_desc, &s.parent_pack_desc));
                                format!("{} {:?} {:?} {} {skin:?}", b.name, b.dir, b.pos, b.flags)
                            })
                            .collect();
                        k.sort();
                        k
                    };
                    match Challenge::parse(&bytes) {
                        Ok(back) if back.tail.is_some() && sorted(&back.blocks) == sorted(&e.blocks) => ok += 1,
                        Ok(_) => {
                            bad += 1;
                            println!("{}: edited map reads back different", f.display());
                        }
                        Err(err) => {
                            bad += 1;
                            println!("{}: edited map unreadable: {err}", f.display());
                        }
                    }
                }
            }
        }
    }
    println!("edits with MediaTracker kept: {ok} ok, {invalidated} need drop_media_tracker, {bad} broken");
}

/// (neighbour mask, direction) -> variant -> count.
type VariantsByNeighbours = BTreeMap<(u8, u8), BTreeMap<u32, usize>>;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("catalog") => catalog(args.get(1).map(String::as_str)),
        Some("parse") => parse(&args[1..]),
        Some("roundtrip") => roundtrip(&args[1..]),
        Some("analyze") => analyze(&args[1..]),
        Some("prices") => prices(&args[1..]),
        Some("edit") => edit(&args[1..]),
        Some("xml") => println!("{}", load_challenge(Path::new(&args[1])).unwrap().xml),
        Some("body") => {
            let b = std::fs::read(&args[1]).unwrap();
            let m = tmf_editor::challenge::challenge_bytes(&b).unwrap();
            let c = tmf_replay::gbx::Container::parse(&m).unwrap();
            std::fs::write(&args[2], &c.body).unwrap();
            for h in &c.header_chunks {
                println!("header {:08x} heavy {} {} bytes", h.id, h.heavy, h.data.len());
            }
            println!("num_nodes {}, body {} bytes", c.num_nodes, c.body.len());
        }
        _ => eprintln!("usage: editor-dump catalog [env] | parse <files> | roundtrip <files>"),
    }
}
