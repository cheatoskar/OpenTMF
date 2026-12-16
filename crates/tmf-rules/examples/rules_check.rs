//! Validation of tmf-rules against real replays.
//!
//! `rules_check scan <out.tsv> <root>...`  header scan: mode, laps, medals of the embedded challenge,
//!                                          respawns/stunt score/checkpoints of the replay's ghost
//! `rules_check run [--packs <dir>] <replay>...`  re-simulate with ForeverValidator, track with
//!                                          `RaceTracker`, compare with the replay header and ghost
//! `rules_check probe <replay>`             print every change of the race fields while simulating
//! `rules_check synth <challenge> <out> <duration_ms> [<respawn_ms>...]`  write a replay that holds
//!                                          gas on any challenge (Platform/Stunts have no corpus replays)
//! `rules_check convert <replay> <out>`      rewrite a replay FV cannot open (the 2008 Stunts author replays in
//!                                          GameData) from its own challenge and input stream

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use tmf_physics::ForeverSimulation;
use tmf_replay::ReplayFile;
use tmf_rules::{ChallengeRules, GameMode, RaceTracker, RaceEvent};
use tmf_scene::{Mode, SimSnapshot, Simulation};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("scan") if args.len() >= 3 => scan(Path::new(&args[1]), &args[2..]),
        Some("run") => run(&args[1..]),
        Some("probe") if args.len() == 2 => probe(Path::new(&args[1])),
        Some("synth") if args.len() >= 4 => synth(&args[1..]),
        Some("convert") if args.len() == 3 => convert(Path::new(&args[1]), Path::new(&args[2])),
        _ => {
            eprintln!("usage: rules_check scan <out.tsv> <root>... | run [--packs <dir>] <replay>... | probe <replay> | synth ... | convert <replay> <out>");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.to_string_lossy().to_ascii_lowercase().ends_with(".replay.gbx") {
            out.push(p);
        }
    }
}

fn xml_times(xml: &str) -> (Option<i64>, Option<i64>, Option<i64>) {
    let tag = xml.find("<times").map(|i| &xml[i..]).and_then(|s| s.find('>').map(|e| &s[..e])).unwrap_or("");
    let get = |k: &str| {
        let pat = format!("{k}=\"");
        tag.find(&pat).and_then(|i| {
            let s = &tag[i + pat.len()..];
            s[..s.find('"')?].parse::<i64>().ok()
        })
    };
    (get("best"), get("respawns"), get("stuntscore"))
}

fn scan(out: &Path, roots: &[String]) -> Res<()> {
    let mut files = Vec::new();
    for r in roots {
        walk(Path::new(r), &mut files);
    }
    files.sort();
    eprintln!("{} replays", files.len());
    let mut w = std::io::BufWriter::new(std::fs::File::create(out)?);
    writeln!(
        w,
        "path\tmode\tnblaps\tbronze\tsilver\tgold\tauthor\tauthor_time\ttime_limit\thdr_best\thdr_respawns\thdr_stunts\tghost_time\tghost_respawns\tghost_stunts\tghost_cps"
    )?;
    let mut errors = 0;
    for (i, p) in files.iter().enumerate() {
        if i % 1000 == 0 {
            eprintln!("{i}");
        }
        let Ok(rf) = ReplayFile::read_path(p) else {
            errors += 1;
            continue;
        };
        let rules = ChallengeRules::from_challenge_gbx(&rf.embedded_map);
        let (mode, laps, m) = match &rules {
            Ok(r) => (r.mode.header_name().to_string(), r.header_laps, Some(r.medals)),
            Err(e) => (format!("ERR {e}"), 0, None),
        };
        let limit = rules.as_ref().ok().and_then(|r| r.time_limit_ms);
        let (best, resp, stunts) = rf.xml.as_deref().map(xml_times).unwrap_or_default();
        let o = |v: Option<u32>| v.map(|x| x.to_string()).unwrap_or_default();
        let oi = |v: Option<i64>| v.map(|x| x.to_string()).unwrap_or_default();
        writeln!(
            w,
            "{}\t{mode}\t{laps}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            p.display(),
            o(m.and_then(|m| m.bronze)),
            o(m.and_then(|m| m.silver)),
            o(m.and_then(|m| m.gold)),
            o(m.and_then(|m| m.author)),
            o(m.and_then(|m| m.author_time_ms)),
            o(limit),
            oi(best),
            oi(resp),
            oi(stunts),
            o(rf.ghost.race_time_ms),
            o(rf.ghost.respawns),
            o(rf.ghost.stunt_score),
            rf.ghost.checkpoints.len(),
        )?;
    }
    eprintln!("unreadable: {errors}");
    Ok(())
}

fn probe(replay: &Path) -> Res<()> {
    let packs = tmf_paths::find_packs(None).ok_or("packs not found")?;
    let rf = ReplayFile::read_path(replay)?;
    let rules = ChallengeRules::from_challenge_gbx(&rf.embedded_map)?;
    println!("rules: {rules:?}");
    println!("ghost: time {:?} respawns {:?} stunts {:?} cps {:?}", rf.ghost.race_time_ms, rf.ghost.respawns, rf.ghost.stunt_score, rf.ghost.checkpoints);
    let mut sim = ForeverSimulation::open(&packs, replay, Mode::Replay)?;
    let mut s = sim.snapshot()?;
    let key = |s: &SimSnapshot| {
        (s.checkpoints_collected, s.checkpoints_total, s.laps_completed, s.laps_total, s.respawn_count, s.stunts_score, s.race_completed, s.finish_time_ms)
    };
    let mut last = key(&s);
    println!("t={} {:?}", s.race_time_ms, last);
    let first: Vec<_> = sim.inputs()?.into_iter().take(4).map(|e| (e.time_ms, e.action, e.switch_state)).collect();
    println!("first inputs: {first:?}");
    let limit = rf.ghost.race_time_ms.unwrap_or(600_000) as u64 + 5_000;
    while s.race_time_ms < limit && sim.remaining_ticks() > 0 {
        s = sim.step(1)?;
        let k = key(&s);
        if k != last {
            println!("t={} {:?}", s.race_time_ms, k);
            last = k;
        }
        if s.race_completed {
            break;
        }
    }
    println!("end t={} pos {:?} speed {:.1} m/s", s.race_time_ms, s.car.position, s.car.signed_speed);
    Ok(())
}

fn synth(args: &[String]) -> Res<()> {
    use tmf_physics::sandbox::FvInputEvent;
    use tmf_physics_sys as sys;
    let challenge = std::fs::read(&args[0])?;
    let rules = ChallengeRules::from_challenge_gbx(&challenge)?;
    let limit = rules.time_limit_ms;
    println!("rules: {rules:?}, body time limit: {limit:?}");
    let duration: u32 = args[2].parse()?;
    let switch = |t: i32, action: u8| FvInputEvent {
        time_ms: t,
        action,
        kind: sys::FV_VALUE_SWITCH,
        switch_state: sys::FV_SWITCH_PRESSED,
        reserved: 0,
        analog: 0,
    };
    let mut events = vec![switch(0, sys::FV_ACTION_RACE_RUNNING), switch(0, sys::FV_ACTION_ACCELERATE)];
    // Optional zig-zag steering (`SYNTH_STEER_MS` = half period) to provoke stunts.
    if let Some(half) = std::env::var("SYNTH_STEER_MS").ok().and_then(|v| v.parse::<i32>().ok()).filter(|&h| h > 0) {
        let mut t = half;
        let mut sign = 1;
        while t < duration as i32 {
            events.push(FvInputEvent {
                time_ms: t,
                action: sys::FV_ACTION_STEER,
                kind: sys::FV_VALUE_ANALOG,
                switch_state: 0,
                reserved: 0,
                analog: sign * sys::FV_ANALOG_SCALE,
            });
            sign = -sign;
            t += half;
        }
    }
    for r in &args[3..] {
        let t: i32 = r.parse()?;
        events.push(switch(t, sys::FV_ACTION_RESPAWN));
        events.push(switch(t + 10, sys::FV_ACTION_ACCELERATE));
    }
    write_run(challenge, &args[1], events, duration, None)
}

fn convert(replay: &Path, out: &Path) -> Res<()> {
    use tmf_physics::sandbox::FvInputEvent;
    use tmf_physics_sys as sys;
    let rf = ReplayFile::read_path(replay)?;
    let inputs = rf.ghost.inputs.as_ref().ok_or("replay has no input stream")?;
    let code = |name: &str| match name {
        "Steer" => Some(sys::FV_ACTION_STEER),
        "Accelerate" => Some(sys::FV_ACTION_ACCELERATE),
        "Brake" => Some(sys::FV_ACTION_BRAKE),
        "Gas" => Some(sys::FV_ACTION_GAS),
        "SteerLeft" => Some(sys::FV_ACTION_STEER_LEFT),
        "SteerRight" => Some(sys::FV_ACTION_STEER_RIGHT),
        "Respawn" => Some(sys::FV_ACTION_RESPAWN),
        "_FakeIsRaceRunning" => Some(sys::FV_ACTION_RACE_RUNNING),
        _ => None,
    };
    let mut events = Vec::new();
    for e in &inputs.events {
        let name = inputs.actions.get(e.action as usize).ok_or("action index out of range")?;
        let Some(action) = code(name) else { continue };
        let time_ms = e.time_ms as i32 - tmf_replay::file::INPUT_TIME_BASE_MS as i32;
        events.push(if action == sys::FV_ACTION_STEER {
            // 24-bit signed, negated relative to FV (tmf-replay writer).
            let raw = ((e.value << 8) as i32) >> 8;
            FvInputEvent { time_ms, action, kind: sys::FV_VALUE_ANALOG, switch_state: 0, reserved: 0, analog: -raw }
        } else {
            let switch_state = if e.value != 0 { sys::FV_SWITCH_PRESSED } else { sys::FV_SWITCH_RELEASED };
            FvInputEvent { time_ms, action, kind: sys::FV_VALUE_SWITCH, switch_state, reserved: 0, analog: 0 }
        });
    }
    let finish = rf.ghost.race_time_ms;
    let end = finish.unwrap_or(inputs.duration_ms) + 1000;
    println!("{} events, finish {finish:?}, ghost stunts {:?}", events.len(), rf.ghost.stunt_score);
    write_run(rf.embedded_map, &out.to_string_lossy(), events, end, finish)
}

fn write_run(
    challenge: Vec<u8>,
    out: &str,
    mut events: Vec<tmf_physics::sandbox::FvInputEvent>,
    duration: u32,
    finish_ms: Option<u32>,
) -> Res<()> {
    events.sort_by_key(|e| e.time_ms);
    let map = tmf_replay::MapInfo::from_challenge(&challenge)?;
    let vehicle = tmf_replay::writer::default_vehicle(map.ident.collection.as_str());
    let run = tmf_replay::RunData {
        challenge,
        map,
        vehicle,
        player: tmf_replay::Player::default(),
        events,
        finish_ms,
        end_ms: duration,
        checkpoints: Vec::new(),
        respawns: 0,
        stunt_score: 0,
        // FV rejects a replay without ghost samples; their content is not used for the simulation.
        samples: vec![
            tmf_replay::GhostTick::new([0.0; 3], [0.0, 0.0, 0.0, 1.0], [0.0; 3]);
            (duration / tmf_replay::writer::SAMPLE_PERIOD_MS + 1) as usize
        ],
    };
    std::fs::write(out, tmf_replay::write_replay(&run)?)?;
    Ok(())
}

fn run(args: &[String]) -> Res<()> {
    let mut packs = None;
    let mut replays = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--packs" {
            packs = it.next().map(PathBuf::from);
        } else {
            replays.push(PathBuf::from(a));
        }
    }
    let packs = tmf_paths::find_packs(packs.as_deref()).ok_or("packs not found")?;
    println!(
        "file\tmode\tlaps\tsim_time\tghost_time\tsim_resp\tghost_resp\tsim_stunts\tghost_stunts\tsim_laps\tcps_equal\tmedal\tok"
    );
    for p in replays {
        match run_one(&packs, &p) {
            Ok(line) => println!("{line}"),
            Err(e) => println!("{}\tERROR {e}", p.display()),
        }
    }
    Ok(())
}

fn run_one(packs: &Path, replay: &Path) -> Res<String> {
    let rf = ReplayFile::read_path(replay)?;
    let rules = ChallengeRules::from_challenge_gbx(&rf.embedded_map)?;
    let mut sim = ForeverSimulation::open(packs, replay, Mode::Replay)?;
    let mut tracker = RaceTracker::new(rules.clone());
    let mut s = sim.restart()?;
    tracker.observe(&s);
    let limit = rf.ghost.race_time_ms.unwrap_or(600_000) as u64 + 5_000;
    let mut result = None;
    while result.is_none() && s.race_time_ms < limit && sim.remaining_ticks() > 0 {
        s = sim.step(1)?;
        for e in tracker.observe(&s) {
            if let RaceEvent::Finished(r) = e {
                result = Some(r);
            }
        }
    }
    let r = result.ok_or("no finish")?;
    let ghost_cps: Vec<u32> = rf.ghost.checkpoints.iter().map(|c| c.0).collect();
    let our_cps: Vec<u32> = r.splits.iter().map(|c| c.race_time_ms).collect();
    let o = |v: Option<u32>| v.map(|x| x.to_string()).unwrap_or("-".into());
    let ok = r.finish_time_ms == rf.ghost.race_time_ms
        && rf.ghost.respawns.is_none_or(|g| g == r.respawns)
        && (rules.mode != GameMode::Stunts || r.stunts_score == rf.ghost.stunt_score)
        && our_cps == ghost_cps
        && r.laps.len() as u32 == rules.laps();
    Ok(format!(
        "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:?}\t{}",
        replay.file_name().unwrap().to_string_lossy(),
        rules.mode.header_name(),
        rules.laps(),
        o(r.finish_time_ms),
        o(rf.ghost.race_time_ms),
        r.respawns,
        o(rf.ghost.respawns),
        o(r.stunts_score),
        o(rf.ghost.stunt_score),
        r.laps.len(),
        if our_cps == ghost_cps {
            "yes".to_string()
        } else if our_cps.starts_with(&ghost_cps) {
            format!("ghost list is a prefix ({} of {})", ghost_cps.len(), our_cps.len())
        } else {
            format!("no {our_cps:?} vs {ghost_cps:?}")
        },
        r.medal(&rules),
        if ok { "OK" } else { "MISMATCH" },
    ))
}
