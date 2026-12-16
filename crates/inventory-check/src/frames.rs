//! Menu frames and dialogs (ids printed by `menu-dump <menu gbx> --layout <none>`) against the
//! frames our code names. "Named" means the quoted id occurs in the Rust sources of the menu
//! front-end; that proves a page or dialog was built for it, not that it looks right.

use std::path::{Path, PathBuf};

use anyhow::Result;

const ONLINE: &[&str] = &[
    "InternetLeague", "Network", "Manialink", "Online", "Buddy", "Vote", "Referee", "DialogJoin", "Connect", "Password",
    "Subscription", "Register", "ConvertAccount", "ImportAccount", "ChangeTeam", "ManageGroup", "LaunchScores",
    "ChallengeRankings", "SendScore", "InternetBrowse", "GetNewChallenge", "ManiaCode", "LoadingMulti", "SubFrameRankings",
    "Reward",
];

fn sources(dir: &Path, out: &mut String) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            sources(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs")
            && let Ok(t) = std::fs::read_to_string(&p)
        {
            out.push_str(&t);
        }
    }
}

pub fn run(lists: &[PathBuf], srcs: &[PathBuf]) -> Result<()> {
    let mut code = String::new();
    for s in srcs {
        sources(s, &mut code);
    }
    println!("| File | Frames | of which online | named in code (without online) | missing (without online) |\n|---|---:|---:|---:|---:|");
    let (mut tf, mut to, mut tn, mut tm) = (0, 0, 0, 0);
    let mut missing: Vec<String> = Vec::new();
    for l in lists {
        let text = std::fs::read_to_string(l)?;
        let ids: Vec<&str> = text.lines().map(str::trim).filter(|s| !s.is_empty() && !s.starts_with('(')).collect();
        let (mut online, mut named, mut miss) = (0, 0, 0);
        for id in &ids {
            if ONLINE.iter().any(|o| id.contains(o)) {
                online += 1;
            } else if code.contains(&format!("\"{id}\"")) {
                named += 1;
            } else {
                miss += 1;
                missing.push((*id).to_string());
            }
        }
        let name = l.file_stem().map(|s| s.to_string_lossy().replace("frames-", "")).unwrap_or_default();
        println!("| {name} | {} | {online} | {named} | {miss} |", ids.len());
        tf += ids.len();
        to += online;
        tn += named;
        tm += miss;
    }
    println!("| **Sum** | **{tf}** | **{to}** | **{tn}** | **{tm}** |");
    let offline = tf - to;
    println!("\nWithout online: {tn} of {offline} frames named in code ({:.1} %).", 100.0 * tn as f64 / offline.max(1) as f64);
    println!("\nNot named without online: {}", missing.join(", "));
    Ok(())
}
