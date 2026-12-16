//! `conformance [--against <game replay>] <list.txt | file...>`
//!
//! Runs `tmf_replay::conformance::consistency` on every replay (one line per file with problems,
//! counts per rule at the end) and, with `--against`, compares each file's shape with that game
//! replay. Used on the user's corpus to make sure every rule holds for the game's own files.

use std::collections::BTreeMap;
use std::path::PathBuf;

use tmf_replay::conformance::{consistency, differences, structure};

fn main() {
    let mut against = None;
    let mut paths = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--against" {
            against = args.next().map(PathBuf::from);
        } else if a.ends_with(".txt") {
            let list = std::fs::read_to_string(&a).unwrap();
            paths.extend(list.lines().filter(|l| !l.trim().is_empty()).map(|l| PathBuf::from(l.trim())));
        } else {
            paths.push(PathBuf::from(a));
        }
    }
    let reference = against.map(|p| structure(&std::fs::read(&p).unwrap()).unwrap());
    let (mut checked, mut clean, mut unreadable) = (0, 0, 0);
    let mut rules: BTreeMap<String, usize> = BTreeMap::new();
    for p in &paths {
        let Ok(bytes) = std::fs::read(p) else { continue };
        let mut problems = match consistency(&bytes) {
            Ok(v) => v,
            Err(_) => {
                unreadable += 1;
                continue;
            }
        };
        if let Some(r) = &reference {
            problems.extend(differences(r, &structure(&bytes).unwrap()));
        }
        checked += 1;
        if problems.is_empty() {
            clean += 1;
            continue;
        }
        println!("{}\t{}", p.display(), problems.join(" | "));
        for pr in problems {
            let rule: String = pr.split(|c: char| c.is_ascii_digit() || c == '[' || c == '"').next().unwrap_or("").into();
            *rules.entry(rule.trim().to_string()).or_default() += 1;
        }
    }
    eprintln!("checked {checked}, consistent {clean}, not readable by our parser {unreadable}");
    for (rule, n) in rules {
        eprintln!("{n:6}  {rule}");
    }
}
