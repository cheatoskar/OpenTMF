//! Diagnostic runner comparing `TmForever` header/ghost stunt scores against `tmf_physics::stunts`.

use std::path::{Path, PathBuf};
use tmf_physics::ForeverSimulation;
use tmf_physics::stunts::FvStuntTracker;
use tmf_replay::ReplayFile;
use tmf_scene::{Mode, Simulation};

fn packs_dir() -> PathBuf {
    for p in [
        r"C:\Program Files (x86)\TmUnitedForever\Packs",
        r"C:\Program Files (x86)\TmNationsForever\Packs",
    ] {
        if Path::new(p).is_dir() {
            return PathBuf::from(p);
        }
    }
    panic!("no Packs directory found");
}

fn check_replay(path: &Path, packs: &Path, verbose: bool, trace: Option<(u32, u32)>) -> Result<(Option<u32>, u32, Vec<(u32, u32)>, Vec<u32>), String> {
    let rep = ReplayFile::read_path(path).map_err(|e| format!("parse: {e}"))?;
    let ghost = rep.ghost_at(0).ok_or_else(|| "no ghost".to_string())?;
    let orig_score = ghost.stunt_score;
    let orig_cps = ghost.checkpoints.clone();

    let limit_ms = tmf_gbx::challenge_parameters(&rep.embedded_map)
        .ok()
        .flatten()
        .map(|p| p.time_limit_ms)
        .unwrap_or(60_000);
    let mut sim = ForeverSimulation::open(packs, path, Mode::Replay).map_err(|e| format!("sim open: {e}"))?;
    if verbose {
        eprintln!("  time_limit_ms={} respawns={:?}", limit_ms, ghost.respawns);
    }
    let mut stunts = FvStuntTracker::new();
    let mut prev_cp_count = 0usize;
    let mut our_cps = Vec::new();

    for _ in 0..120_000 {
        let st = sim.raw_state();
        let time_ms = st.time_ms as u32;
        let finished = st.race_completed != 0;

        let cp_count = st.checkpoints_collected as usize;
        if cp_count > prev_cp_count {
            for _ in prev_cp_count..cp_count {
                our_cps.push(stunts.score());
            }
            prev_cp_count = cp_count;
        }

        let in_trace = trace.is_some_and(|(a, b)| time_ms >= a && time_ms <= b);
        if in_trace {
            eprintln!(
                "  t={} wh={:?} sld={:?} surf={:?} lat={} free={} in=({:.0},{:.0},{:.2}) pos={:?} ang={:?} frc={:?} trq={:?}",
                time_ms,
                st.car.wheel_contact,
                st.car.wheel_sliding,
                st.car.wheel_surface,
                st.car.lateral_contact,
                st.car.free_wheeling,
                st.accelerate,
                st.brake,
                st.steering,
                st.car.position,
                st.car.angular_speed,
                st.car.force,
                st.car.torque
            );
        }
        let prev_score = stunts.score();
        if let Some(ev) = stunts.step_view(st, limit_ms) {
            if verbose {
                eprintln!(
                    "  stunt takeoff={} land={} fig={} angle={} bad={} str={} rev={} master={} chain={} pts={} total={}",
                    ev.takeoff_ms,
                    ev.landing_ms,
                    ev.figure_id,
                    ev.angle_deg,
                    ev.bad_landing,
                    ev.straight,
                    ev.reverse,
                    ev.master_jump,
                    ev.chain,
                    ev.points,
                    ev.total_score,
                );
            }
        } else if verbose && stunts.score() != prev_score {
            eprintln!("  score changed @ t={}: {} -> {} (respawns={})", time_ms, prev_score, stunts.score(), st.respawn_count);
        }
        if finished {
            our_cps.push(stunts.score());
            break;
        }
        sim.step(1).map_err(|e| format!("step: {e}"))?;
    }

    Ok((orig_score, stunts.score(), orig_cps, our_cps))
}

fn parse_xml_stuntscore(xml: &Option<String>) -> Option<u32> {
    let xml = xml.as_deref()?;
    let idx = xml.find("stuntscore=\"")?;
    let rest = &xml[idx + 12..];
    let end = rest.find('"')?;
    rest[..end].parse().ok()
}

fn collect_replays(dir: &Path, out: &mut Vec<PathBuf>, limit: usize) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        if out.len() >= limit {
            break;
        }
        let p = entry.path();
        if p.is_dir() {
            collect_replays(&p, out, limit);
        } else if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            if name.ends_with(".Replay.Gbx") || name.ends_with(".Replay.gbx") {
                out.push(p);
            }
        }
    }
}

fn main() {
    let packs = packs_dir();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        eprintln!("usage: stunt_check [--corpus <dir> <max>] <replay.gbx>...");
        std::process::exit(1);
    }
    if args[0] == "--corpus" {
        let Some(dir) = args.get(1).map(PathBuf::from) else {
            eprintln!("usage: stunt_check --corpus <dir> <max>");
            std::process::exit(1);
        };
        let limit: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(50);
        let verbose_diff = args.iter().any(|a| a == "--verbose-diff");
        let trace = args.windows(3).find(|w| w[0] == "--trace").and_then(|w| {
            Some((w[1].parse().ok()?, w[2].parse().ok()?))
        });
        let filter = args.windows(2).find(|w| w[0] == "--filter").map(|w| w[1].clone());
        let mut paths = if filter.is_some() {
            Vec::new()
        } else {
            vec![PathBuf::from(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../testdata/C15-Speed_4869.Replay.Gbx"
            ))]
        };
        let mut scanned = Vec::new();
        collect_replays(&dir, &mut scanned, 400);
        let mut seen_uids = std::collections::HashSet::new();
        for p in scanned {
            if paths.len() >= limit {
                break;
            }
            if let Some(ref f) = filter {
                if !p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.contains(f.as_str())) {
                    continue;
                }
            }
            if let Ok(rep) = ReplayFile::read_path(&p) {
                let xml_sc = parse_xml_stuntscore(&rep.xml);
                let g_sc = rep.ghost_at(0).and_then(|g| g.stunt_score);
                let uid = rep.info.as_ref().map(|i| format!("{:?}", i.map.id)).unwrap_or_default();
                if (xml_sc.is_some() || g_sc.is_some())
                    && !rep.embedded_map.is_empty()
                    && !uid.is_empty()
                    && seen_uids.insert(uid)
                {
                    paths.push(p);
                }
            }
        }
        let mut ok_cnt = 0usize;
        let mut diff_cnt = 0usize;
        for p in &paths {
            let xml_sc = ReplayFile::read_path(p).ok().and_then(|r| parse_xml_stuntscore(&r.xml));
            match check_replay(p, &packs, false, None) {
                Ok((orig_g, ours, orig_cps, our_cps)) => {
                    let orig = orig_g.or(xml_sc);
                    let eq = orig == Some(ours);
                    let cps_eq = orig_cps.iter().map(|c| c.1).eq(our_cps.iter().copied());
                    if eq {
                        ok_cnt += 1;
                    } else {
                        diff_cnt += 1;
                    }
                    println!(
                        "{} | xml={:?} ghost={:?} | ours={} | cps_eq={} | {}",
                        if eq { "OK  " } else { "DIFF" },
                        xml_sc,
                        orig_g,
                        ours,
                        cps_eq,
                        p.file_name().unwrap_or_default().to_string_lossy()
                    );
                    if !eq {
                        println!("     orig_cps={:?} our_cps={:?}", orig_cps, our_cps);
                        if verbose_diff || trace.is_some() {
                            let _ = check_replay(p, &packs, true, trace);
                        }
                    } else if trace.is_some() {
                        let _ = check_replay(p, &packs, true, trace);
                    }
                }
                Err(e) => {
                    println!("ERR  | {} | {}", p.file_name().unwrap_or_default().to_string_lossy(), e);
                }
            }
        }
        println!("SUMMARY: match={ok_cnt} diff={diff_cnt}");
        return;
    }
    let trace = args.windows(3).find(|w| w[0] == "--trace").and_then(|w| {
        Some((w[1].parse().ok()?, w[2].parse().ok()?))
    });
    let mut skip_next = 0usize;
    for arg in &args {
        if skip_next > 0 {
            skip_next -= 1;
            continue;
        }
        if arg == "--trace" {
            skip_next = 2;
            continue;
        }
        let p = Path::new(arg);
        match check_replay(p, &packs, args.len() <= 5 || trace.is_some(), trace) {
            Ok((orig, ours, orig_cps, our_cps)) => {
                println!(
                    "{}: orig={:?} ours={} orig_cps={:?} our_cps={:?}",
                    p.display(),
                    orig,
                    ours,
                    orig_cps,
                    our_cps
                );
            }
            Err(e) => println!("{}: ERR {e}", p.display()),
        }
    }
}
