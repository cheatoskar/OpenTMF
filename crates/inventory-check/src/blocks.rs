//! Block types per environment against the render scenes of the official campaign tracks.
//!
//! Universe: every `CGameCtnBlockInfo*` file in the packs (the block catalogue of the editor).
//! Evidence: `scene-dump --diag` over the campaign tracks, one CSV row per FV render instance with
//! the block it came from. A block counts as known to the physics/render side when FV built at least
//! one instance for it in a track it could open, and as drawn when such an instance is visible and has
//! triangles. Blocks no official track uses stay "not covered": nothing here says they are broken.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use anyhow::Result;
use tmf_gbx::PathCatalog;
use tmf_pak::PackSet;

use crate::assets::{ENVS, env_of_path};

const BLOCK_CLASSES: std::ops::RangeInclusive<u32> = 0x0304_e000..=0x0305_6000;
const CLIP: u32 = 0x0305_3000;

pub(crate) fn stem(plain: &str) -> String {
    let file = plain.rsplit(['\\', '/']).next().unwrap_or(plain);
    file.split('.').next().unwrap_or(file).to_ascii_lowercase()
}

/// Splits one CSV line with `"` quoting (as written by scene-dump's `q`).
fn split_csv(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut it = line.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '"' if quoted && it.peek() == Some(&'"') => {
                cur.push('"');
                it.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out
}

/// Block names with at least one visible instance that has triangles, from scene-dump CSV files.
pub fn drawn_names(csvs: &[PathBuf]) -> Result<BTreeSet<String>> {
    let mut drawn = BTreeSet::new();
    for f in csvs {
        let text = std::fs::read_to_string(f)?;
        for line in text.lines().skip(1) {
            let c = split_csv(line);
            if c.len() > 13 && !c[9].is_empty() && c[6] != "0" && c[12].parse::<u32>().unwrap_or(0) > 0 {
                drawn.insert(c[9].to_ascii_lowercase());
            }
        }
    }
    Ok(drawn)
}

pub fn run(set: &PackSet, csvs: &[PathBuf], diags: &[PathBuf], out: Option<&Path>) -> Result<()> {
    let catalog = PathCatalog::build(set);
    // block stem -> (environment, is a clip)
    let mut universe: HashMap<String, (&'static str, bool)> = HashMap::new();
    let mut clips_per_env: BTreeMap<&str, usize> = BTreeMap::new();
    for e in set.list() {
        if !BLOCK_CLASSES.contains(&e.class_id) {
            continue;
        }
        let plain = catalog.plain_path(e.file_ref).unwrap_or(e.path);
        let env = env_of_path(plain);
        let clip = e.class_id == CLIP;
        universe.insert(stem(plain), (env, clip));
        if clip {
            *clips_per_env.entry(env).or_default() += 1;
        }
    }

    let mut present: BTreeSet<String> = BTreeSet::new();
    let mut drawn: BTreeSet<String> = BTreeSet::new();
    let mut env_votes: HashMap<String, HashMap<&str, usize>> = HashMap::new();
    let mut tracks: BTreeSet<(String, String)> = BTreeSet::new();
    let mut no_block_rows = 0usize;
    for f in csvs {
        let text = std::fs::read_to_string(f)?;
        for line in text.lines().skip(1) {
            let c = split_csv(line);
            if c.len() < 14 {
                continue;
            }
            let (track, envid, block, visible, tris) = (&c[0], &c[1], c[9].to_ascii_lowercase(), &c[6], &c[12]);
            tracks.insert((track.clone(), envid.clone()));
            if block.is_empty() {
                no_block_rows += 1;
                continue;
            }
            if let Some((env, _)) = universe.get(&block) {
                *env_votes.entry(envid.clone()).or_default().entry(env).or_default() += 1;
            }
            present.insert(block.clone());
            if visible != "0" && tris.parse::<u32>().unwrap_or(0) > 0 {
                drawn.insert(block);
            }
        }
    }
    let env_of_id: HashMap<String, &str> = env_votes
        .iter()
        .filter_map(|(id, v)| v.iter().max_by_key(|(_, n)| **n).map(|(e, _)| (id.clone(), *e)))
        .collect();
    let mut tracks_per_env: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, id) in &tracks {
        if let Some(e) = env_of_id.get(id) {
            *tracks_per_env.entry(*e).or_default() += 1;
        }
    }

    println!("## Block types per environment (block catalogue of the paks against scenes of the official campaign tracks)\n");
    println!("| Environment | Block types | built in tracks (FV knows) | of which drawn | in no track | Clips (connectors, no geometry) | Tracks opened |");
    println!("|---|---:|---:|---:|---:|---:|---:|");
    let (mut tt, mut tp, mut td) = (0, 0, 0);
    let mut by_env: BTreeMap<&str, (usize, usize, usize, Vec<String>)> = BTreeMap::new();
    for (name, (env, clip)) in &universe {
        if *clip {
            continue;
        }
        let e = by_env.entry(env).or_default();
        e.0 += 1;
        if present.contains(name) {
            e.1 += 1;
            if drawn.contains(name) {
                e.2 += 1;
            } else {
                e.3.push(name.clone());
            }
        }
    }
    let mut report = String::new();
    for env in ENVS.iter().take(7) {
        let (n, p, d, silent) = by_env.get(env).cloned().unwrap_or_default();
        let clips = clips_per_env.get(env).copied().unwrap_or(0);
        println!(
            "| {env} | {n} | {p} ({:.0} %) | {d} | {} | {clips} | {} |",
            100.0 * p as f64 / n.max(1) as f64,
            n - p,
            tracks_per_env.get(env).copied().unwrap_or(0)
        );
        tt += n;
        tp += p;
        td += d;
        for s in silent {
            report.push_str(&format!("{env}\tbuilt but never visible\t{s}\n"));
        }
    }
    println!("| **Sum** | **{tt}** | **{tp}** ({:.1} %) | **{td}** | **{}** | | |", 100.0 * tp as f64 / tt.max(1) as f64, tt - tp);
    println!("\nInstances without block name (terrain, decoration): {no_block_rows}");

    // Shim diagnostics, attributed to the file whose summary line follows them.
    let mut codes: BTreeMap<u32, (usize, BTreeSet<String>)> = BTreeMap::new();
    let (mut ok, mut failed) = (0usize, 0usize);
    let mut failed_why: BTreeMap<String, usize> = BTreeMap::new();
    let mut with_code: BTreeMap<u32, usize> = BTreeMap::new();
    for f in diags {
        let text = std::fs::read_to_string(f)?;
        let mut seen: BTreeSet<u32> = BTreeSet::new();
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("diag ") {
                if let Some((code, msg)) = rest.split_once(": ")
                    && let Ok(code) = code.parse::<u32>()
                {
                    let norm: String = msg.chars().map(|c| if c.is_ascii_digit() { '#' } else { c }).take(110).collect();
                    let e = codes.entry(code).or_default();
                    e.0 += 1;
                    e.1.insert(norm);
                    seen.insert(code);
                }
            } else if line.contains(": environment") {
                ok += 1;
                for c in &seen {
                    *with_code.entry(*c).or_default() += 1;
                }
                seen.clear();
            } else if line.contains("(Code") {
                failed += 1;
                let why = if line.contains("unsupported map environment") { "Highlands environment not supported by FV" } else { "other error" };
                *failed_why.entry(why.to_string()).or_default() += 1;
                seen.clear();
            }
        }
    }
    println!("\n## Shim diagnostics over the campaign tracks\n");
    println!("Tracks opened: {ok}, not opened: {failed} ({failed_why:?})\n");
    println!("| Code | Messages | Tracks affected | Example (digits as #) |\n|---:|---:|---:|---|");
    for (code, (n, msgs)) in &codes {
        println!("| {code} | {n} | {} | {} |", with_code.get(code).copied().unwrap_or(0), msgs.iter().next().map(String::as_str).unwrap_or(""));
    }

    if let Some(out) = out {
        std::fs::create_dir_all(out)?;
        let mut s = String::from("environment\tstatus\tblock\n");
        s.push_str(&report);
        for (name, (env, clip)) in &universe {
            if !clip && !present.contains(name) {
                s.push_str(&format!("{env}\tin no track\t{name}\n"));
            }
        }
        std::fs::write(out.join("blocks.tsv"), s)?;
    }
    Ok(())
}
