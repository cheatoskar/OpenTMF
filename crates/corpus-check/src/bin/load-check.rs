//! `load-check [--packs <dir>] [--tier parse|full] [--limit N] [--timeout S] [--chunk N] [--csv <file>] <root>...`
//!
//! Robustness run: loads every `*.Challenge.Gbx`, `*.Map.Gbx`, `*.Replay.Gbx` (and `*.zip` skins) below the
//! given roots through the parsers the client uses, headless, files read-only. Each chunk of files runs
//! in a child process; the parent notices panics, aborts and hangs per file (timeout) and restarts the
//! child behind the culprit. Tier `parse` covers the pure parsers (fast, whole corpus); tier `full` also
//! opens the simulation, render scene, lightmap search and textures (one file per map uid).
//! Output: ok / error / panic / timeout / crash counts, grouped by normalised cause.

use std::collections::{BTreeMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

static PANIC_LOC: Mutex<String> = Mutex::new(String::new());

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Challenge,
    Replay,
    Skin,
}

fn kind_of(p: &Path) -> Option<Kind> {
    let n = p.file_name()?.to_string_lossy().to_ascii_lowercase();
    if n.ends_with(".challenge.gbx") || n.ends_with(".map.gbx") {
        Some(Kind::Challenge)
    } else if n.ends_with(".replay.gbx") {
        Some(Kind::Replay)
    } else if n.ends_with(".zip") {
        Some(Kind::Skin)
    } else {
        None
    }
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if kind_of(&p).is_some() {
            out.push(p);
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--worker") {
        worker(&args[1..]);
        return;
    }
    let (mut packs, mut tier, mut limit, mut timeout, mut chunk, mut csv) =
        (None, "parse".to_string(), usize::MAX, 60u64, 0usize, None::<PathBuf>);
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().unwrap_or_default();
        match a.as_str() {
            "--packs" => packs = Some(PathBuf::from(val())),
            "--tier" => tier = val(),
            "--limit" => limit = val().parse().unwrap_or(usize::MAX),
            "--timeout" => timeout = val().parse().unwrap_or(60),
            "--chunk" => chunk = val().parse().unwrap_or(0),
            "--csv" => csv = Some(PathBuf::from(val())),
            other => roots.push(PathBuf::from(other)),
        }
    }
    let packs = tmf_paths::find_packs(packs.as_deref()).expect("Packs not found; use --packs");
    let mut files = Vec::new();
    for r in &roots {
        walk(r, &mut files);
    }
    files.sort();
    if tier == "full" {
        files = dedupe_by_uid(files);
    }
    if files.len() > limit {
        let step = files.len() as f64 / limit as f64;
        files = (0..limit).map(|i| files[(i as f64 * step) as usize].clone()).collect();
    }
    if chunk == 0 {
        chunk = if tier == "full" { 20 } else { 400 };
    }
    eprintln!("{} files, tier {tier}, chunk {chunk}, timeout {timeout}s", files.len());
    let list = std::env::temp_dir().join(format!("load-check-{}.lst", std::process::id()));
    std::fs::write(&list, files.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>().join("\n")).unwrap();
    let results = orchestrate(&packs, &tier, &list, files.len(), chunk, Duration::from_secs(timeout));
    let _ = std::fs::remove_file(&list);
    report(&files, &results, csv.as_deref());
}

struct Res {
    status: String,
    ms: u64,
    detail: String,
}

fn orchestrate(packs: &Path, tier: &str, list: &Path, n: usize, chunk: usize, timeout: Duration) -> Vec<Res> {
    let exe = std::env::current_exe().unwrap();
    let mut res: Vec<Option<Res>> = (0..n).map(|_| None).collect();
    let mut next = 0usize;
    let t0 = Instant::now();
    while next < n {
        let end = (next + chunk).min(n);
        let mut child = Command::new(&exe)
            .args(["--worker", tier])
            .arg(packs)
            .arg(list)
            .arg(next.to_string())
            .arg(end.to_string())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn worker");
        let (tx, rx) = mpsc::channel::<String>();
        let out = child.stdout.take().unwrap();
        std::thread::spawn(move || {
            for l in BufReader::new(out).lines().map_while(Result::ok) {
                if tx.send(l).is_err() {
                    break;
                }
            }
        });
        let mut started: Option<(usize, Instant)> = None;
        let mut done_upto = next;
        loop {
            let wait = match started {
                Some((_, t)) => timeout.saturating_sub(t.elapsed()),
                None => Duration::from_secs(120),
            };
            match rx.recv_timeout(wait) {
                Ok(l) => {
                    let f: Vec<&str> = l.splitn(5, '\t').collect();
                    match f.as_slice() {
                        ["S", i] => started = Some((i.parse().unwrap_or(0), Instant::now())),
                        ["R", i, st, ms, d] => {
                            let i: usize = i.parse().unwrap_or(0);
                            if i < n {
                                res[i] = Some(Res { status: (*st).into(), ms: ms.parse().unwrap_or(0), detail: (*d).into() });
                            }
                            done_upto = i + 1;
                            started = None;
                        }
                        _ => {}
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let _ = child.kill();
                    let culprit = started.map_or(done_upto, |(i, _)| i);
                    if culprit < n {
                        res[culprit] = Some(Res { status: "timeout".into(), ms: timeout.as_millis() as u64, detail: "no result within the time limit".into() });
                    }
                    done_upto = culprit + 1;
                    break;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let code = child.wait().ok().and_then(|s| s.code());
                    if done_upto < end {
                        let culprit = started.map_or(done_upto, |(i, _)| i);
                        if culprit < n {
                            res[culprit] = Some(Res { status: "crash".into(), ms: 0, detail: format!("worker died (exit {code:?})") });
                        }
                        done_upto = culprit + 1;
                    }
                    break;
                }
            }
            if done_upto >= end {
                let _ = child.wait();
                break;
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        next = done_upto.max(next + 1);
        eprintln!("  {next}/{n} ({:.0}s)", t0.elapsed().as_secs_f64());
    }
    res.into_iter().map(|r| r.unwrap_or(Res { status: "crash".into(), ms: 0, detail: "no result".into() })).collect()
}

fn normalise(s: &str) -> String {
    let mut out = String::new();
    let mut prev_digit = false;
    for ch in s.chars().take(160) {
        if ch.is_ascii_digit() {
            if !prev_digit {
                out.push('#');
            }
            prev_digit = true;
        } else {
            prev_digit = false;
            out.push(ch);
        }
    }
    out
}

fn report(files: &[PathBuf], res: &[Res], csv: Option<&Path>) {
    let mut by_status: BTreeMap<&str, usize> = BTreeMap::new();
    let mut causes: BTreeMap<(String, String), (usize, usize)> = BTreeMap::new();
    for (i, r) in res.iter().enumerate() {
        *by_status.entry(r.status.as_str()).or_default() += 1;
        if r.status != "ok" {
            let e = causes.entry((r.status.clone(), normalise(&r.detail))).or_insert((0, i));
            e.0 += 1;
        }
    }
    println!("total {}", res.len());
    for (s, c) in &by_status {
        println!("  {s}: {c}");
    }
    let slow = res.iter().filter(|r| r.ms > 5000).count();
    println!("  slower than 5 s: {slow}");
    println!("causes:");
    let mut v: Vec<_> = causes.into_iter().collect();
    v.sort_by_key(|(_, (n, _))| std::cmp::Reverse(*n));
    for ((st, cause), (n, first)) in v {
        println!("  [{st}] x{n} {cause}   (example: #{first})");
    }
    if let Some(p) = csv {
        let mut f = std::fs::File::create(p).unwrap();
        for (i, r) in res.iter().enumerate() {
            // Hash prefix instead of the file name: the corpus belongs to the user.
            let h = fnv(files[i].to_string_lossy().as_bytes());
            let _ = writeln!(f, "{i}\t{h:08x}\t{}\t{}\t{}\t{}", r.status, r.ms, files[i].display(), r.detail.replace('\t', " "));
        }
    }
}

fn fnv(b: &[u8]) -> u32 {
    b.iter().fold(0x811c_9dc5u32, |h, &c| (h ^ c as u32).wrapping_mul(0x0100_0193))
}

fn dedupe_by_uid(files: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen: HashSet<(String, bool)> = HashSet::new();
    let mut out = Vec::new();
    for p in files {
        let k = kind_of(&p);
        if k == Some(Kind::Skin) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&p) else { continue };
        let uid = tmf_replay::file::challenge_bytes(&bytes)
            .ok()
            .and_then(|c| tmf_replay::MapInfo::from_challenge(&c).ok())
            .map(|m| m.uid().to_string())
            .unwrap_or_else(|| format!("unparsable-{:08x}", fnv(&bytes)));
        if seen.insert((uid, k == Some(Kind::Replay))) {
            out.push(p);
        }
    }
    out
}

// ---------------------------------------------------------------- worker

fn worker(args: &[String]) {
    let [tier, packs, list, from, to] = args else { return };
    let packs = PathBuf::from(packs);
    let files: Vec<String> = std::fs::read_to_string(list).unwrap_or_default().lines().map(String::from).collect();
    let (from, to): (usize, usize) = (from.parse().unwrap_or(0), to.parse().unwrap_or(0));
    std::panic::set_hook(Box::new(|info| {
        let loc = info.location().map(|l| format!("{}:{}", l.file().replace('\\', "/"), l.line())).unwrap_or_default();
        *PANIC_LOC.lock().unwrap() = loc;
    }));
    let full = tier == "full";
    let stdout = std::io::stdout();
    for i in from..to.min(files.len()) {
        {
            let mut o = stdout.lock();
            let _ = writeln!(o, "S\t{i}");
            let _ = o.flush();
        }
        let path = PathBuf::from(&files[i]);
        let t = Instant::now();
        let r = catch_unwind(AssertUnwindSafe(|| load_one(&path, &packs, full)));
        let (st, detail) = match r {
            Ok(Ok(())) => ("ok", String::new()),
            Ok(Err(e)) => ("error", e),
            Err(p) => {
                let msg = p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
                ("panic", format!("{} @ {}", msg, PANIC_LOC.lock().unwrap()))
            }
        };
        let mut o = stdout.lock();
        let _ = writeln!(o, "R\t{i}\t{st}\t{}\t{}", t.elapsed().as_millis(), detail.replace(['\n', '\r', '\t'], " "));
        let _ = o.flush();
    }
}

macro_rules! step {
    ($name:expr, $e:expr) => {
        $e.inspect(|_| trace($name)).map_err(|e| format!("{}: {}", $name, e))?
    };
}

fn load_one(path: &Path, packs: &Path, full: bool) -> Result<(), String> {
    let kind = kind_of(path).ok_or("unknown file type")?;
    let mut bytes = std::fs::read(path).map_err(|e| format!("read: {e}"))?;
    if let Some(seed) = std::env::var("LOAD_MUTATE").ok().and_then(|v| v.parse::<u64>().ok()) {
        mutate(&mut bytes, seed ^ u64::from(fnv(path.to_string_lossy().as_bytes())));
    }
    match kind {
        Kind::Skin => {
            let s = step!("skin zip", tmf_skin::SkinZip::from_bytes(&bytes));
            let _ = s.icon();
            let _ = tmf_skin::body::read(path);
            Ok(())
        }
        Kind::Challenge => {
            parse_challenge(&bytes)?;
            if full {
                full_load(path, packs, false)?;
            }
            Ok(())
        }
        Kind::Replay => {
            let rf = step!("replay", tmf_replay::ReplayFile::parse(&bytes));
            let _ = rf.map_info();
            let _ = rf.medal_times();
            for n in 0..rf.ghost_count() {
                // Re-simulated ghosts are not built here; recorded samples only.
                let _ = tmf_replay::GhostTrack::from_file_ghost(&rf, n);
            }
            let map = step!("embedded map", tmf_replay::file::challenge_bytes(&bytes));
            parse_challenge(&map)?;
            if full {
                full_load(path, packs, true)?;
            }
            Ok(())
        }
    }
}

/// Deterministic corruption: truncation, byte flips, overwritten length-like words.
fn mutate(b: &mut Vec<u8>, seed: u64) {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    if b.is_empty() {
        return;
    }
    match next() % 4 {
        0 => {
            let n = (next() as usize) % b.len();
            b.truncate(n);
        }
        1 => {
            for _ in 0..1 + next() % 8 {
                let i = (next() as usize) % b.len();
                b[i] ^= 1 << (next() % 8);
            }
        }
        2 => {
            for _ in 0..1 + next() % 4 {
                let i = (next() as usize) % b.len();
                let v = [0xFFu8, 0x7F, 0x00, 0x80][(next() % 4) as usize];
                for k in 0..4.min(b.len() - i) {
                    b[i + k] = v;
                }
            }
        }
        _ => {
            let i = (next() as usize) % b.len();
            let n = ((next() as usize) % 64).min(b.len() - i);
            b.drain(i..i + n);
        }
    }
}

fn parse_challenge(bytes: &[u8]) -> Result<(), String> {
    let g = step!("gbx", tmf_gbx::Gbx::parse(bytes));
    drop(g);
    step!("challenge parameters", tmf_gbx::challenge_parameters(bytes));
    step!("custom music", tmf_gbx::custom_music(bytes));
    step!("map info", tmf_replay::MapInfo::from_challenge(bytes));
    let _ = tmf_replay::file::MedalTimes::from_challenge(bytes);
    step!("media inventory", tmf_gbx::media_inventory(bytes));
    let clips = step!("media clips", tmf_gbx::media_clips(bytes));
    let mut s = tmf_media::session::Session::new(clips, [0.0; 3]);
    for src in s.sources() {
        if s.start(src) {
            for k in 0..6 {
                s.seek(k as f32 * 2.5);
                let _ = s.frame(None);
            }
            s.stop();
        }
    }
    Ok(())
}

fn trace(step: &str) {
    if std::env::var_os("LOAD_TRACE").is_some() {
        eprintln!("[{step}]");
    }
}

static SOURCE: OnceLock<Result<tmf_render::pak::PakTextureSource, String>> = OnceLock::new();

fn full_load(path: &Path, packs: &Path, replay: bool) -> Result<(), String> {
    use tmf_scene::{Mode, Simulation};
    let mode = if replay { Mode::Replay } else { Mode::Live };
    if std::env::var_os("LOAD_TRACE").is_some() {
        use tmf_physics::sandbox::{Backend, OpenParams, Sandbox};
        let b = std::fs::read(path).map_err(|e| e.to_string())?;
        let r = Sandbox::open(&OpenParams { packs_dir: packs, scenario_bytes: &b, scenario_name: "x", backend: Backend::OptimizedCpu, canonical_horizon_ms: std::env::var("LOAD_HORIZON").ok().and_then(|v| v.parse().ok()) });
        eprintln!("[sandbox open probe {:?}]", r.as_ref().err().map(|e| e.to_string()));
    }
    let mut sim = step!("sim open", tmf_physics::ForeverSimulation::open(packs, path, mode));
    let scene = step!("render scene", sim.render_scene());
    let extras = step!("render extras", sim.render_scene_extras());
    step!("snapshot", sim.snapshot());
    for _ in 0..20 {
        step!("step", sim.step(5));
    }
    let lm = tmf_render::lightmap::load(path, &tmf_paths::game_dir_of(packs));
    let _ = tmf_render::lightmap::prepare(lm, &scene, extras.as_ref(), None, false);
    let src = SOURCE.get_or_init(|| tmf_render::pak::PakTextureSource::open(packs));
    let src = src.as_ref().map_err(|e| format!("texture source: {e}"))?;
    use tmf_render::texture::TextureSource;
    let mut seen = HashSet::new();
    let mut bad = 0usize;
    for m in &scene.materials {
        let _ = src.describe_material(&m.source_path);
        for b in &m.bitmap_paths {
            if seen.len() < 300 && seen.insert(b.clone()) && src.load(b).is_err() {
                bad += 1;
            }
        }
    }
    let _ = bad;
    Ok(())
}
