//! Track cost as the game counts it: for every placed block mobil the
//! vertex count of its tree, without the two helper trees; the
//! sum divided by 100 is the cost. Checked against the saved costs of
//! the game's own tracks, only the farthest level of a `CPlugTreeVisualMip` counts (see [`GAME_RULES`]).

use std::collections::HashMap;

use tmf_gbx::archive::{Archive, Field, NodeDump, NodeRef, Options, Value, read_archive_with};
use tmf_pak::PackSet;

const CPLUG_TREE_VISUAL_MIP: u32 = 0x0901_5000;
/// Low bits of a block's variant field: the variant; the bits above choose among its mobils.
const VARIANT_INDEX: u32 = 0x3f;

/// One archive plus the pack path it came from.
struct File {
    path: String,
    a: Archive,
}

fn open(packs: &PackSet, path: &str) -> Option<File> {
    let r = packs.resolve(path)?;
    let a = read_archive_with(packs.open_stream_ref(r).ok()?, &Options { keep_skipped: true, ..Options::default() });
    a.root().is_some().then(|| File { path: path.to_string(), a })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(not(test), allow(dead_code))]
pub enum Mip {
    All,
    First,
    /// The farthest level only: matches the saved costs (see [`GAME_RULES`]).
    #[default]
    Last,
}

/// The rules that reproduce the costs the game saved in its own tracks: 126 Stadium tracks of `GameData\Tracks`, counted
/// (with open clips) / (saved − base) median 1.001, 80 % between 0.91 and 1.03. Only the farthest mip level counts, although
/// the original's recursive vertex count seems to add every level (open question).
pub const GAME_RULES: Rules = Rules { visible_bit: 0, mip: Mip::Last, skip_helpers: false, invert: false };

/// Counting rules (for comparing hypotheses against the saved costs).
#[derive(Clone, Copy, Debug, Default)]
pub struct Rules {
    /// Count only trees whose flags carry `visible_bit`.
    pub visible_bit: u32,
    /// Which levels of a `CPlugTreeVisualMip` count.
    pub mip: Mip,
    /// Tree names left out (the helper trees).
    pub skip_helpers: bool,
    /// Skip trees that carry `visible_bit` instead of those that lack it.
    pub invert: bool,
}

#[derive(Default)]
pub struct Counter {
    files: HashMap<String, Option<File>>,
    solids: HashMap<(String, u32, Mip, bool), u64>,
    pub names: HashMap<String, u32>,
}

fn find_field<'a>(s: &'a [Field], name: &str) -> Option<&'a Value> {
    s.iter().find(|f| f.name == name).map(|f| &f.value)
}

fn node<'a>(a: &'a Archive, v: Option<&Value>) -> Option<&'a NodeDump> {
    match v?.as_node()? {
        NodeRef::External(_) | NodeRef::Null | NodeRef::Deferred => None,
        r => a.nodes.get(&r.index()?),
    }
}

fn ext(f: &File, v: Option<&Value>) -> Option<String> {
    let NodeRef::External(i) = v?.as_node()? else { return None };
    f.a.ref_path(&f.path, i).or_else(|| f.a.external_path(i)).filter(|p| !p.is_empty())
}

impl Counter {
    fn file(&mut self, packs: &PackSet, path: &str) -> bool {
        if !self.files.contains_key(path) {
            let f = open(packs, path);
            self.files.insert(path.to_string(), f);
        }
        self.files[path].is_some()
    }

    fn tree_count(&mut self, f_path: &str, n: &NodeDump, rules: Rules, depth: u32) -> u64 {
        let f = self.files[f_path].as_ref().unwrap();
        let flags = n.chunks.iter().find(|c| matches!(c.id, 0x0904_f010 | 0x0904_f018 | 0x0904_f019 | 0x0904_f01a)).and_then(|c| c.field("flags")).and_then(Value::as_u32);
        let name = n.chunk(0x0904_f00d).and_then(|c| c.field("name")).and_then(Value::as_str).unwrap_or("").to_string();
        *self.names.entry(format!("{name}|{:x}", flags.unwrap_or(0xffff_ffff))).or_default() += 1;
        if rules.skip_helpers && name.to_ascii_lowercase().contains("helper") {
            return 0;
        }
        if rules.visible_bit != 0 && flags.is_some_and(|fl| (fl & rules.visible_bit == 0) != rules.invert) {
            return 0;
        }
        let mut sum = 0u64;
        for id in [0x0904_f00e, 0x0904_f012, 0x0904_f014, 0x0904_f016] {
            if let Some(v) = n.chunk(id).and_then(|c| node(&f.a, c.field("visual"))) {
                sum += v.chunk(0x0900_600e).and_then(|c| c.field("vertex_count")).and_then(Value::as_u32).unwrap_or(0) as u64;
                break;
            }
        }
        let mut kids: Vec<NodeDump> = Vec::new();
        for ch in n.chunk(0x0904_f006).and_then(|c| c.field("children")).and_then(Value::as_list).unwrap_or(&[]) {
            if let Some(k) = ch.as_node().and_then(|r| f.a.nodes.get(&r.index()?)) {
                kids.push(k.clone());
            }
        }
        if n.class_id == CPLUG_TREE_VISUAL_MIP {
            let levels = n.chunk(0x0901_5002).and_then(|c| c.field("levels")).and_then(Value::as_list).unwrap_or(&[]);
            for (k, l) in levels.iter().enumerate() {
                let keep = match rules.mip {
                    Mip::All => true,
                    Mip::First => k == 0,
                    Mip::Last => k + 1 == levels.len(),
                };
                if !keep {
                    continue;
                }
                if let Some(t) = l.as_struct().and_then(|s| find_field(s, "tree")).and_then(|v| node(&f.a, Some(v))) {
                    kids.push(t.clone());
                }
            }
        }
        if depth < 64 {
            for k in kids {
                sum += self.tree_count(f_path, &k, rules, depth + 1);
            }
        }
        sum
    }

    /// Vertices of the solid at `path`.
    pub fn solid(&mut self, packs: &PackSet, path: &str, rules: Rules) -> u64 {
        let key = (path.to_ascii_lowercase(), rules.visible_bit | u32::from(rules.invert) << 31, rules.mip, rules.skip_helpers);
        if let Some(v) = self.solids.get(&key) {
            return *v;
        }
        let mut v = 0;
        if self.file(packs, path) {
            let f = self.files[path].as_ref().unwrap();
            if let Some(t) = f.a.root().and_then(|r| node(&f.a, r.chunk(0x0900_5011).and_then(|c| c.field("tree")))).cloned() {
                v = self.tree_count(path, &t, rules, 0);
            }
        }
        self.solids.insert(key, v);
        v
    }

    /// Solid paths of the mobils of one variant (`ground`, index `variant`) of block `name`.
    pub fn block_solids(&mut self, packs: &PackSet, info_path: &str, ground: bool, variant: u32) -> Vec<String> {
        let info = info_path.to_string();
        if !self.file(packs, &info) {
            return Vec::new();
        }
        let mut mobil_paths: Vec<(bool, Option<String>, Option<NodeDump>)> = Vec::new();
        {
            let f = self.files[&info].as_ref().unwrap();
            let root = f.a.root().unwrap();
            let list = root.field(if ground { "ground_mobils" } else { "air_mobils" }).and_then(Value::as_list).unwrap_or(&[]);
            let v = list.get((variant & VARIANT_INDEX) as usize).or(list.first());
            let mobils = v.and_then(Value::as_struct).and_then(|s| find_field(s, "mobils")).and_then(Value::as_list).unwrap_or(&[]);
            for m in mobils {
                mobil_paths.push((true, ext(f, Some(m)), node(&f.a, Some(m)).cloned()));
            }
        }
        let mut out = Vec::new();
        for (_, p, n) in mobil_paths {
            let (fp, mn) = match (p, n) {
                (Some(p), _) => {
                    if !self.file(packs, &p) {
                        continue;
                    }
                    let r = self.files[&p].as_ref().unwrap().a.root().cloned();
                    (p, r)
                }
                (None, Some(n)) => (info.clone(), Some(n)),
                _ => continue,
            };
            let Some(mn) = mn else { continue };
            let f = self.files[&fp].as_ref().unwrap();
            // CSceneMobil -> item (CGameObject...) -> solid -> model file
            let item = mn.field("item");
            let solid_path = ext(f, item).or_else(|| {
                let it = node(&f.a, item)?;
                let s = it.field("solid");
                ext(f, s).or_else(|| {
                    let sn = node(&f.a, s)?;
                    let i = sn.field("model_file").and_then(Value::as_u32)?;
                    f.a.ref_path(&f.path, i)
                })
            });
            // Some mobil files (StadiumRoadMainStart*) stop parsing at chunk 0x0a005003 before `item`; their only
            // solid reference is the model.
            let solid_path = solid_path.or_else(|| {
                if fp == info {
                    return None;
                }
                let solids: Vec<String> = f
                    .a
                    .refs
                    .refs
                    .iter()
                    .filter_map(|r| f.a.refs.resolve(&f.path, r))
                    .filter(|p| p.to_ascii_lowercase().ends_with(".solid.gbx"))
                    .collect();
                (solids.len() == 1).then(|| solids[0].clone())
            });
            if let Some(sp) = solid_path {
                out.push(sp);
            }
        }
        out
    }

    pub fn block(&mut self, packs: &PackSet, info_path: &str, ground: bool, variant: u32, rules: Rules) -> u64 {
        let solids = self.block_solids(packs, info_path, ground, variant);
        // The mobils of a variant are alternatives (A, B, C ... of the same piece); the bits above the variant index
        // pick one (terrain borders store e.g. 5 + 3 * 64 for DirtDeadendC).
        solids.get((variant >> 6) as usize).or(solids.first()).map_or(0, |s| self.solid(packs, s, rules))
    }
}

/// The game closes every open clip side of a block with the clip block's mobil (`StadiumRoadMainClip` ...). Where a
/// track file stores those clip blocks they are the same pieces and must not be counted again.
pub fn open_clip_vertices(c: &mut Counter, packs: &PackSet, cat: &tmf_editor::catalog::BlockCatalog, map: &tmf_editor::Map, rules: Rules) -> u64 {
    let mut sum = 0;
    for issue in map.open_clips(cat, tmf_editor::map::Convention::GAME) {
        let tmf_editor::Issue::OpenClip { index, clip, .. } = issue else { continue };
        let Some(info) = cat.get(&clip).map(|i| i.pack_path.clone()) else { continue };
        let ground = map.challenge.blocks[index].is_ground();
        sum += c.block(packs, &info, ground, 0, rules);
    }
    sum
}

/// Cost of the editor's track: the base map's saved cost plus the placed blocks and the clips closing their open sides.
pub struct CostTable {
    packs: PackSet,
    cat: std::sync::Arc<tmf_editor::catalog::BlockCatalog>,
    base: u32,
    counter: Counter,
    per_block: HashMap<(String, bool, u32), u64>,
}

impl CostTable {
    pub fn new(packs: PackSet, cat: std::sync::Arc<tmf_editor::catalog::BlockCatalog>, base: u32) -> CostTable {
        CostTable { packs, cat, base, counter: Counter::default(), per_block: HashMap::new() }
    }

    pub fn cost(&mut self, map: &tmf_editor::Map) -> u32 {
        let mut verts = open_clip_vertices(&mut self.counter, &self.packs, &self.cat, map, GAME_RULES);
        for b in map.blocks() {
            if self.cat.get(&b.name).is_some_and(|i| i.is_clip()) {
                continue;
            }
            let key = (b.name.clone(), b.is_ground(), b.variant());
            let v = match self.per_block.get(&key) {
                Some(v) => *v,
                None => {
                    let v = self.cat.get(&b.name).map_or(0, |i| {
                        let path = i.pack_path.clone();
                        self.counter.block(&self.packs, &path, key.1, key.2, GAME_RULES)
                    });
                    self.per_block.insert(key, v);
                    v
                }
            };
            verts += v;
        }
        self.base + (verts / 100) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_editor::challenge::Challenge;

    #[test]
    #[ignore = "needs the game install"]
    fn cost_bit_scan() {
        let Some(packs) = tmf_paths::find_packs(None) else { return };
        let set = PackSet::open(&packs).unwrap();
        let cat = tmf_editor::catalog::BlockCatalog::load(&set, Some("Stadium")).unwrap();
        let root = tmf_paths::game_dir_of(&packs).join("GameData/Tracks");
        let mut maps = Vec::new();
        let mut dirs = vec![root];
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    dirs.push(p);
                } else if p.to_string_lossy().to_ascii_lowercase().ends_with(".challenge.gbx") {
                    maps.push(p);
                }
            }
        }
        let chs: Vec<Challenge> = maps
            .iter()
            .filter_map(|p| Challenge::parse(&tmf_editor::challenge::challenge_bytes(&std::fs::read(p).ok()?).ok()?).ok())
            .filter(|c| c.environment() == "Stadium" && !c.blocks.is_empty())
            .collect();
        let mut c = Counter::default();
        let bits: Vec<u32> = std::env::var("COST_BITS").map_or(vec![0], |v| v.split(',').filter_map(|b| u32::from_str_radix(b.trim_start_matches("0x"), 16).ok()).collect());
        for bit in bits {
            for invert in [false, true] {
                if bit == 0 && invert {
                    continue;
                }
                for skip_terrain in [false, true] {
                for mip in [Mip::All, Mip::First, Mip::Last] {
                    let rules = Rules { visible_bit: bit, mip, skip_helpers: false, invert };
                    let mut ratios = Vec::new();
                    for ch in &chs {
                        let mut sum = 0u64;
                        for b in &ch.blocks {
                            let Some(bi) = cat.get(&b.name) else { continue };
                            if skip_terrain && bi.is_terrain() {
                                continue;
                            }
                            let info = bi.pack_path.clone();
                            let solids = c.block_solids(&set, &info, b.is_ground(), b.variant());
                            let each: Vec<u64> = solids.iter().map(|p| c.solid(&set, p, rules)).collect();
                            if mip == Mip::Last && !skip_terrain && std::env::var("COST_MAP").is_ok_and(|m| ch.name.contains(&m)) {
                                println!("BLOCK {} ground {} variant {} {:?} {:?}", b.name, b.is_ground(), b.variant(), solids, each);
                            }
                            sum += match std::env::var("COST_MOBILS").as_deref() {
                                Ok("max") => each.iter().copied().max().unwrap_or(0),
                                Ok("sum") => each.iter().sum(),
                                Ok("last") => each.last().copied().unwrap_or(0),
                                _ => each.get((b.variant() >> 6) as usize).or(each.first()).copied().unwrap_or(0),
                            };
                        }
                        if std::env::var("COST_CLIPS").is_ok() {
                            sum += open_clip_vertices(&mut c, &set, &cat, &tmf_editor::Map::from_challenge(ch.clone()), rules);
                        }
                        let want = ch.info.cost as f64 - 290.0;
                        if mip == Mip::Last && !skip_terrain && bit == 0 && std::env::var("COST_WORST").is_ok_and(|t| ((sum as f64 / 100.0) / want - 1.0).abs() > t.parse::<f64>().unwrap_or(0.15)) {
                            let mut names: HashMap<String, u32> = HashMap::new();
                            for b in &ch.blocks {
                                *names.entry(format!("{}{}", b.name, if b.is_ground() { "" } else { "@air" })).or_default() += 1;
                            }
                            let mut v: Vec<_> = names.into_iter().collect();
                            v.sort_by(|a, b| b.1.cmp(&a.1));
                            println!("WORST {} file {} counted {} missing {}: {:?}", ch.name, ch.info.cost, 290 + sum / 100, ch.info.cost as i64 - 290 - (sum / 100) as i64, &v[..v.len().min(14)]);
                        }
                        if mip == Mip::Last && !skip_terrain && bit == 0 && ["A01-Race", "B05-Race", "E01-Obstacle", "PuzzleD5"].iter().any(|n| ch.name.contains(n)) {
                            println!("  {} file {} counted {} (290 + {})", ch.name, ch.info.cost, 290 + sum / 100, sum / 100);
                        }
                        if want > 50.0 {
                            ratios.push(sum as f64 / 100.0 / want);
                        }
                    }
                    ratios.sort_by(|a, b| a.partial_cmp(b).unwrap());
                    let n = ratios.len();
                    println!(
                        "bit {bit:#x} inv {invert} mips {mip:?} no-terrain {skip_terrain}: n {n} min {:.3} p10 {:.3} median {:.3} p90 {:.3} max {:.3}",
                        ratios[0],
                        ratios[n / 10],
                        ratios[n / 2],
                        ratios[n * 9 / 10],
                        ratios[n - 1]
                    );
                }
                }
            }
        }
    }

    #[test]
    #[ignore = "needs the game install"]
    fn block_solids_counts() {
        let packs = tmf_paths::find_packs(None).unwrap();
        let set = PackSet::open(&packs).unwrap();
        let cat = tmf_editor::catalog::BlockCatalog::load(&set, Some("Stadium")).unwrap();
        let mut c = Counter::default();
        for (name, g, v) in [("StadiumDirtBorder", true, 5u32), ("StadiumPlatformLoopStart", false, 0), ("StadiumRoadMain", true, 3), ("StadiumGrass", true, 0)] {
            let info = cat.get(name).unwrap().pack_path.clone();
            let solids = c.block_solids(&set, &info, g, v);
            for sp in solids {
                let all = c.solid(&set, &sp, Rules { visible_bit: 0, mip: Mip::All, skip_helpers: false, invert: false });
                let first = c.solid(&set, &sp, Rules { visible_bit: 0, mip: Mip::First, skip_helpers: false, invert: false });
                println!("{name} {g} {v}: {sp} all {all} first {first}");
            }
        }
    }

    #[test]
    #[ignore = "needs the game install"]
    fn block_variants() {
        let packs = tmf_paths::find_packs(None).unwrap();
        let set = PackSet::open(&packs).unwrap();
        let cat = tmf_editor::catalog::BlockCatalog::load(&set, Some("Stadium")).unwrap();
        let name = std::env::var("COST_BLOCK").unwrap_or_else(|_| "StadiumGrassClip".into());
        let info = cat.get(&name).expect("block").pack_path.clone();
        let mut c = Counter::default();
        for ground in [true, false] {
            for v in 0..16 {
                let solids = c.block_solids(&set, &info, ground, v);
                let each: Vec<u64> = solids.iter().map(|p| c.solid(&set, p, GAME_RULES)).collect();
                println!("{name} ground {ground} variant {v}: {solids:?} {each:?}");
            }
        }
    }

    #[test]
    #[ignore = "needs the game install"]
    fn dump_block() {
        let packs = tmf_paths::find_packs(None).unwrap();
        let set = PackSet::open(&packs).unwrap();
        let name = std::env::var("COST_BLOCK").unwrap_or_else(|_| "StadiumRoadMain".into());
        let cat = tmf_editor::catalog::BlockCatalog::load(&set, Some("Stadium")).unwrap();
        let info = std::env::var("COST_FILE").unwrap_or_else(|_| cat.get(&name).expect("block").pack_path.clone());
        println!("info {info}");
        let f = open(&set, &info).expect("info");
        std::fs::write(std::env::temp_dir().join("tmf-cost-tmed.json"), tmf_gbx::archive::to_json(&f.a)).unwrap();
        for r in &f.a.refs.refs {
            println!("ref {:?}", f.a.refs.resolve(&f.path, r));
        }
    }

    #[test]
    #[ignore = "needs the game install"]
    fn cost_against_campaign_files() {
        let Some(packs) = tmf_paths::find_packs(None) else { return };
        let set = PackSet::open(&packs).unwrap();
        let root = tmf_paths::game_dir_of(&packs).join("GameData/Tracks");
        let mut maps = Vec::new();
        let mut dirs = vec![root];
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    dirs.push(p);
                } else if p.to_string_lossy().to_ascii_lowercase().ends_with(".challenge.gbx") {
                    maps.push(p);
                }
            }
        }
        maps.sort();
        let only = std::env::var("COST_ENV").unwrap_or_else(|_| "Stadium".into());
        let n_max: usize = std::env::var("COST_N").ok().and_then(|s| s.parse().ok()).unwrap_or(8);
        let rules_set = [
            Rules { visible_bit: 0, mip: Mip::All, skip_helpers: false, invert: false },
            Rules { visible_bit: 0, mip: Mip::All, skip_helpers: false, invert: false },
            Rules { visible_bit: 0, mip: Mip::All, skip_helpers: false, invert: false },
        ];
        let mut c = Counter::default();
        let cat = tmf_editor::catalog::BlockCatalog::load(&set, Some(&only)).unwrap();
        let mut done = 0;
        for p in &maps {
            let raw = tmf_editor::challenge::challenge_bytes(&std::fs::read(p).unwrap()).unwrap();
            let ch = Challenge::parse(&raw).unwrap();
            let env = ch.environment();
            if env != only {
                continue;
            }
            let mut sums = [0u64; 3];
            let mut missing = 0;
            for b in &ch.blocks {
                let ground = b.is_ground();
                let variant = b.variant();
                let Some(info) = cat.get(&b.name).map(|i| i.pack_path.clone()) else {
                    missing += 1;
                    continue;
                };
                for (k, r) in rules_set.iter().enumerate() {
                    let (g, var) = match k {
                        0 => (ground, variant),
                        1 => (ground, 0),
                        _ => (true, 0),
                    };
                    let v = c.block(&set, &info, g, var, *r);
                    if v == 0 && k == 0 {
                        missing += 1;
                    }
                    sums[k] += v;
                }
            }
            {
                use std::io::Write;
                let mut counts: std::collections::BTreeMap<String, u32> = Default::default();
                for b in &ch.blocks {
                    *counts.entry(format!("{}#{}#{}", b.name, if b.is_ground() { "g" } else { "a" }, b.variant())).or_default() += 1;
                }
                let line = counts.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(",");
                let mut out = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("tmf-cost-costs.txt")).unwrap();
                writeln!(out, "{}\t{}\t{}", p.file_name().unwrap().to_string_lossy(), ch.info.cost, line).unwrap();
            }
            println!(
                "{} file {} | own-variant {} | variant0 {} | ground-variant0 {} | blocks {} zero {}",
                p.file_name().unwrap().to_string_lossy(),
                ch.info.cost,
                sums[0] / 100,
                sums[1] / 100,
                sums[2] / 100,
                ch.blocks.len(),
                missing
            );
            done += 1;
            if done >= n_max {
                break;
            }
        }
        {
            use std::io::Write;
            let mut out = std::fs::File::create(std::env::temp_dir().join("tmf-cost-verts.txt")).unwrap();
            for name in cat.folders().values().flatten().map(|b| b.name.clone()).collect::<Vec<_>>() {
                let Some(info) = cat.get(&name).map(|i| i.pack_path.clone()) else { continue };
                for g in [true, false] {
                    for v in 0..8u32 {
                        let all = c.block(&set, &info, g, v, Rules { visible_bit: 0, mip: Mip::All, skip_helpers: false, invert: false });
                        let first = c.block(&set, &info, g, v, Rules { visible_bit: 0, mip: Mip::First, skip_helpers: false, invert: false });
                        writeln!(out, "{name}#{}#{v}\t{all}\t{first}", if g { "g" } else { "a" }).unwrap();
                    }
                }
            }
        }
        let mut names: Vec<_> = c.names.iter().collect();
        names.sort_by(|a, b| b.1.cmp(a.1));
        println!("tree names: {:?}", &names[..names.len().min(40)]);
    }
}
