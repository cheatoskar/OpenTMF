//! `corpus-check [--parallel N] [--env <name>] [--limit N] [--packs <dir>] [--cache <file>] [--csv <file>]`
//!
//! Per environment, picks up to `--limit` (default 40) replays with a finish time from the library
//! (mix of autosaves and own ones, tracks as varied as possible), recomputes each to the finish
//! and compares with the time in the replay header. The render scene is read once per track.
//! Each replay runs in its own child process (`--worker`) so a crash in the C++ part affects
//! only that one replay. Replays are only read.

use std::collections::{BTreeMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tmf_library::{Environment, Library, default_roots};
use tmf_physics::ForeverSimulation;
use tmf_physics::sandbox::{Backend, OpenParams, Sandbox};
use tmf_scene::{Mode, RenderLayer, Simulation};

const WORKER_TIMEOUT: Duration = Duration::from_secs(600);

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--worker") {
        return worker(&args[1..]);
    }
    let mut parallel = 2usize;
    let mut env_filter: Option<String> = None;
    let mut limit = 40usize;
    let (mut packs, mut cache, mut csv) = (None, None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().unwrap_or_default();
        match a.as_str() {
            "--parallel" => parallel = val().parse().unwrap_or(2).max(1),
            "--env" => env_filter = Some(val()),
            "--limit" => limit = val().parse().unwrap_or(40),
            "--packs" => packs = Some(PathBuf::from(val())),
            "--cache" => cache = Some(PathBuf::from(val())),
            "--csv" => csv = Some(PathBuf::from(val())),
            "-h" | "--help" => {
                eprintln!("Usage: corpus-check [--parallel N] [--env <name>] [--limit N] [--packs <dir>] [--cache <file>] [--csv <file>]");
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("Unknown option {other}");
                return ExitCode::from(2);
            }
        }
    }
    let envs: Vec<Environment> = Environment::ALL
        .into_iter()
        .filter(|e| *e != Environment::Unknown)
        .filter(|e| env_filter.as_ref().is_none_or(|f| e.name().eq_ignore_ascii_case(f)))
        .collect();
    if envs.is_empty() {
        eprintln!("Environment not found");
        return ExitCode::from(2);
    }
    let Some(packs) = tmf_paths::find_packs(packs.as_deref()) else {
        eprintln!("Packs folder not found (set --packs or TMF_PACKS)");
        return ExitCode::from(2);
    };
    let work = tmf_paths::cache_dir().unwrap_or_else(std::env::temp_dir).join("corpus");
    let cache = cache.unwrap_or_else(|| work.join("library.bin"));
    let csv = csv.unwrap_or_else(|| work.join("results.csv"));
    orchestrate(&envs, parallel, limit, &packs, &cache, &csv)
}

// ---------------------------------------------------------------------------------------------
// Selection and flow

#[derive(Clone)]
struct Job {
    env: Environment,
    path: String,
    autosave: bool,
    expected_ms: u32,
    scene: bool,
}

#[derive(Default, Clone)]
struct Outcome {
    kv: BTreeMap<String, String>,
}

impl Outcome {
    fn get(&self, k: &str) -> Option<&str> {
        self.kv.get(k).map(String::as_str)
    }
    fn num(&self, k: &str) -> Option<f64> {
        self.get(k).and_then(|v| v.parse().ok())
    }
}

fn select(lib: &Library, env: Environment, limit: usize) -> Vec<Job> {
    let mut all: Vec<_> = lib.replays().iter().filter(|r| r.environment == env && r.time_ms.is_some()).collect();
    all.sort_by(|a, b| a.file.path.cmp(&b.file.path));
    // Round-robin over different tracks within each group (autosave / own) so that not all 40 runs
    // are picked from the same map.
    let pick = |group: Vec<&tmf_library::ReplayEntry>, n: usize| -> Vec<tmf_library::ReplayEntry> {
        let mut by_uid: BTreeMap<&str, Vec<&tmf_library::ReplayEntry>> = BTreeMap::new();
        for r in &group {
            by_uid.entry(r.map_uid.as_str()).or_default().push(r);
        }
        let mut out = Vec::new();
        let mut round = 0;
        while out.len() < n {
            let mut any = false;
            for list in by_uid.values() {
                if let Some(r) = list.get(round) {
                    any = true;
                    if out.len() < n {
                        out.push((*r).clone());
                    }
                }
            }
            if !any {
                break;
            }
            round += 1;
        }
        out
    };
    let (auto, own): (Vec<_>, Vec<_>) = all.into_iter().partition(|r| r.autosave);
    let half = limit.div_ceil(2);
    let mut chosen = pick(own.clone(), half.min(limit));
    let rest = limit - chosen.len();
    let mut chosen_auto = pick(auto.clone(), rest);
    chosen.append(&mut chosen_auto);
    // Fill up if a group was too small.
    if chosen.len() < limit {
        let have: HashSet<String> = chosen.iter().map(|r| r.file.path.clone()).collect();
        let more: Vec<_> = own.iter().chain(auto.iter()).filter(|r| !have.contains(&r.file.path)).cloned().collect();
        for r in more.into_iter().take(limit - chosen.len()) {
            chosen.push((*r).clone());
        }
    }
    let mut seen = HashSet::new();
    chosen
        .into_iter()
        .map(|r| Job {
            env,
            scene: seen.insert(r.map_uid.clone()),
            path: r.file.path.clone(),
            autosave: r.autosave,
            expected_ms: r.time_ms.unwrap_or(0),
        })
        .collect()
}

fn orchestrate(envs: &[Environment], parallel: usize, limit: usize, packs: &Path, cache: &Path, csv: &Path) -> ExitCode {
    if let Some(dir) = cache.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let lib = Library::open(&default_roots(), cache);
    let mut jobs: Vec<Job> = Vec::new();
    for &e in envs {
        let j = select(&lib, e, limit);
        eprintln!("{}: {} replays selected ({} tracks with scene)", e.name(), j.len(), j.iter().filter(|j| j.scene).count());
        jobs.extend(j);
    }
    let exe = std::env::current_exe().expect("own path");
    let total = jobs.len();
    let jobs = Arc::new(jobs);
    let next = Arc::new(AtomicUsize::new(0));
    let results: Arc<Mutex<Vec<Option<Outcome>>>> = Arc::new(Mutex::new(vec![None; total]));
    let started = Instant::now();
    let mut handles = Vec::new();
    for _ in 0..parallel {
        let (jobs, next, results, exe, packs) = (jobs.clone(), next.clone(), results.clone(), exe.clone(), packs.to_path_buf());
        handles.push(std::thread::spawn(move || {
            loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                if i >= jobs.len() {
                    break;
                }
                let out = run_child(&exe, &packs, &jobs[i]);
                eprintln!(
                    "[{}/{}] {} {} {}",
                    i + 1,
                    jobs.len(),
                    jobs[i].env.name(),
                    out.get("status").unwrap_or("?"),
                    jobs[i].path.rsplit(['\\', '/']).next().unwrap_or("")
                );
                results.lock().unwrap()[i] = Some(out);
            }
        }));
    }
    for h in handles {
        let _ = h.join();
    }
    eprintln!("Total duration {:.0} s", started.elapsed().as_secs_f64());
    let results: Vec<Outcome> = results.lock().unwrap().iter().map(|o| o.clone().unwrap_or_default()).collect();
    report(envs, &jobs, &results, csv);
    ExitCode::SUCCESS
}

fn run_child(exe: &Path, packs: &Path, job: &Job) -> Outcome {
    let mut cmd = Command::new(exe);
    cmd.arg("--worker").arg(packs).arg(&job.path);
    if job.scene {
        cmd.arg("--scene");
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).stdin(Stdio::null());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return failed(format!("Child process cannot be started: {e}")),
    };
    // Read the outputs in separate threads so full pipes do not block.
    let mut so = child.stdout.take().unwrap();
    let mut se = child.stderr.take().unwrap();
    let t1 = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut so, &mut s);
        s
    });
    let t2 = std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = std::io::Read::read_to_end(&mut se, &mut s);
        String::from_utf8_lossy(&s).into_owned()
    });
    let t0 = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if t0.elapsed() > WORKER_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => break None,
        }
    };
    let stdout = t1.join().unwrap_or_default();
    let stderr = t2.join().unwrap_or_default();
    let line = stdout.lines().find_map(|l| l.strip_prefix("RESULT\t"));
    match (line, status) {
        (Some(l), _) => {
            let mut o = Outcome::default();
            for f in l.split('\t') {
                if let Some((k, v)) = f.split_once('=') {
                    o.kv.insert(k.to_string(), v.to_string());
                }
            }
            o
        }
        (None, Some(s)) => failed(format!("Process crashed ({s}): {}", clean(stderr.trim()))),
        (None, None) => failed("Timeout (600 s)".to_string()),
    }
}

fn failed(msg: String) -> Outcome {
    let mut o = Outcome::default();
    o.kv.insert("status".into(), "crash".into());
    o.kv.insert("error".into(), clean(&msg));
    o
}

fn clean(s: &str) -> String {
    s.replace(['\t', '\r'], " ").replace('\n', " | ")
}

// ---------------------------------------------------------------------------------------------
// Report

fn report(envs: &[Environment], jobs: &[Job], results: &[Outcome], csv: &Path) {
    // CSV
    if let Some(dir) = csv.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut f = std::fs::File::create(csv).expect("create CSV");
    f.write_all(b"\xEF\xBB\xBF").ok();
    writeln!(
        f,
        "env;path;autosave;expected_ms;actual_ms;status;load_ms;us_per_tick;ticks;scene;meshes;instances;materials;materials_with_path;missing_material;scene_ms;tris_unique;tris_drawn;diag_count;scene_notes;error"
    )
    .ok();
    for (j, o) in jobs.iter().zip(results) {
        let g = |k: &str| o.get(k).unwrap_or("").replace(';', ",");
        writeln!(
            f,
            "{};{};{};{};{};{};{};{};{};{};{};{};{};{};{};{};{};{};{};{};{}",
            j.env.name(),
            j.path,
            j.autosave,
            j.expected_ms,
            g("actual_ms"),
            g("status"),
            g("load_ms"),
            g("us_per_tick"),
            g("ticks"),
            j.scene,
            g("meshes"),
            g("instances"),
            g("materials"),
            g("materials_with_path"),
            g("missing_material"),
            g("scene_ms"),
            g("tris_unique"),
            g("tris_drawn"),
            g("diag_count"),
            g("scene_notes"),
            g("error")
        )
        .ok();
    }

    println!("\n| Environment | Count | Matches | Deviations | Load errors | Avg load time | Avg µs/tick | Avg triangles (meshes) | Avg triangles drawn | Tracks with scene | Materials with path | Instances without material | Avg scene read |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    let mut problems: Vec<String> = Vec::new();
    for &e in envs {
        let idx: Vec<usize> = (0..jobs.len()).filter(|&i| jobs[i].env == e).collect();
        let (mut hit, mut dev, mut loadfail) = (0, 0, 0);
        let (mut load, mut us, mut tris, mut drawn) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut scenes = 0;
        let (mut mats, mut mats_path, mut missing) = (0.0, 0.0, 0.0);
        let mut scene_ms = Vec::new();
        for &i in &idx {
            let (j, o) = (&jobs[i], &results[i]);
            match o.get("status") {
                Some("ok") => {
                    if o.num("actual_ms") == Some(f64::from(j.expected_ms)) {
                        hit += 1;
                    } else {
                        dev += 1;
                        problems.push(format!(
                            "DEVIATION {} | {} | expected {} ms, computed {} ms (Δ {:+} ms) | {}",
                            e.name(),
                            j.path,
                            j.expected_ms,
                            o.get("actual_ms").unwrap_or("?"),
                            o.num("actual_ms").unwrap_or(0.0) as i64 - i64::from(j.expected_ms),
                            if j.autosave { "Autosave" } else { "own replay" }
                        ));
                    }
                }
                Some("nofinish") => {
                    dev += 1;
                    problems.push(format!(
                        "NO FINISH {} | {} | expected {} ms, replay ends without finish at {} ms | {}",
                        e.name(),
                        j.path,
                        j.expected_ms,
                        o.get("actual_ms").unwrap_or("?"),
                        if j.autosave { "Autosave" } else { "own replay" }
                    ));
                }
                _ => {
                    loadfail += 1;
                    problems.push(format!(
                        "LOAD ERROR {} | {} | {} | {}",
                        e.name(),
                        j.path,
                        o.get("error").unwrap_or("unknown"),
                        if j.autosave { "Autosave" } else { "own replay" }
                    ));
                }
            }
            if let Some(v) = o.num("load_ms") {
                load.push(v);
            }
            if let Some(v) = o.num("us_per_tick") {
                us.push(v);
            }
            if j.scene {
                if let Some(v) = o.num("tris_unique") {
                    scenes += 1;
                    tris.push(v);
                    drawn.extend(o.num("tris_drawn"));
                    mats += o.num("materials").unwrap_or(0.0);
                    mats_path += o.num("materials_with_path").unwrap_or(0.0);
                    missing += o.num("missing_material").unwrap_or(0.0);
                    scene_ms.extend(o.num("scene_ms"));
                }
                if let Some(n) = o.get("scene_notes").filter(|n| !n.is_empty()) {
                    problems.push(format!("SCENE {} | {} | {}", e.name(), j.path, n));
                }
                if let Some(er) = o.get("scene_error") {
                    problems.push(format!("SZENENFEHLER {} | {} | {}", e.name(), j.path, er));
                }
            }
        }
        let avg = |v: &[f64]| if v.is_empty() { "-".to_string() } else { format!("{:.0}", v.iter().sum::<f64>() / v.len() as f64) };
        let avg1 = |v: &[f64]| if v.is_empty() { "-".to_string() } else { format!("{:.1}", v.iter().sum::<f64>() / v.len() as f64) };
        println!(
            "| {} | {} | {} | {} | {} | {} ms | {} | {} | {} | {} | {} | {} | {} ms |",
            e.name(),
            idx.len(),
            hit,
            dev,
            loadfail,
            avg(&load),
            avg1(&us),
            avg(&tris),
            avg(&drawn),
            scenes,
            if mats > 0.0 { format!("{mats_path:.0}/{mats:.0} ({:.1} %)", 100.0 * mats_path / mats) } else { "-".into() },
            missing,
            avg(&scene_ms)
        );
    }
    println!("\nDeviations, errors and scene anomalies ({}):", problems.len());
    for p in &problems {
        println!("{p}");
    }
    println!("\nCSV: {}", csv.display());
}

// ---------------------------------------------------------------------------------------------
// Worker: one replay in its own process

fn worker(args: &[String]) -> ExitCode {
    let scene = args.iter().any(|a| a == "--scene");
    let pos: Vec<&String> = args.iter().filter(|a| *a != "--scene").collect();
    let [packs, replay] = pos.as_slice() else {
        return ExitCode::from(2);
    };
    let mut kv: Vec<(String, String)> = Vec::new();
    run_worker(Path::new(packs), Path::new(replay), scene, &mut kv);
    let line: Vec<String> = kv.iter().map(|(k, v)| format!("{k}={}", clean(v))).collect();
    println!("RESULT\t{}", line.join("\t"));
    ExitCode::SUCCESS
}

fn run_worker(packs: &Path, replay: &Path, scene: bool, kv: &mut Vec<(String, String)>) {
    let mut put = |k: &str, v: String| kv.push((k.to_string(), v));
    let rewritten = tmf_replay::legacy::write_fv_compatible(replay, &std::env::temp_dir().join("tmf-fv-compat")).ok().flatten();
    let mut sim = match ForeverSimulation::open(packs, rewritten.as_deref().unwrap_or(replay), Mode::Replay) {
        Ok(s) => s,
        Err(e) => {
            put("status", "loadfail".into());
            put("error", e.to_string());
            return;
        }
    };
    put("load_ms", format!("{:.0}", sim.load_time().as_secs_f64() * 1e3));

    if scene {
        let t = Instant::now();
        match sim.render_scene() {
            Ok(s) => {
                let unique: usize = s.meshes.iter().map(|m| m.indices.len() / 3).sum();
                let drawn: usize = s
                    .instances
                    .iter()
                    .filter(|i| i.visible)
                    .map(|i| s.meshes.get(i.mesh as usize).map_or(0, |m| m.indices.len() / 3))
                    .sum();
                put("meshes", s.meshes.len().to_string());
                put("instances", s.instances.len().to_string());
                put("materials", s.materials.len().to_string());
                put(
                    "materials_with_path",
                    s.materials.iter().filter(|m| !m.source_path.is_empty()).count().to_string(),
                );
                put("tris_unique", unique.to_string());
                put("tris_drawn", drawn.to_string());
                put("scene_ms", format!("{:.0}", t.elapsed().as_secs_f64() * 1e3));
                let mut notes: Vec<String> = Vec::new();
                let bad_mesh = s.instances.iter().filter(|i| i.mesh as usize >= s.meshes.len()).count();
                let bad_mat = s.instances.iter().filter(|i| i.material as usize >= s.materials.len()).count();
                let empty_mesh = s.meshes.iter().filter(|m| m.indices.is_empty()).count();
                let bad_idx = s.meshes.iter().filter(|m| m.indices.iter().any(|&i| i as usize >= m.vertices.len())).count();
                let no_src = s.materials.iter().filter(|m| m.source_path.is_empty()).count();
                let no_bmp = s.materials.iter().filter(|m| m.bitmap_paths.is_empty()).count();
                let bg = s.instances.iter().filter(|i| i.layer == RenderLayer::Background).count();
                let nonfinite = s
                    .instances
                    .iter()
                    .filter(|i| i.transform.iter().flatten().any(|v| !v.is_finite()))
                    .count();
                if s.instances.is_empty() {
                    notes.push("no instances".into());
                }
                if bad_mesh > 0 {
                    notes.push(format!("{bad_mesh} instances with missing mesh"));
                }
                if bad_mat > 0 {
                    notes.push(format!("{bad_mat} instances with missing material"));
                }
                if empty_mesh > 0 {
                    notes.push(format!("{empty_mesh} empty meshes"));
                }
                if bad_idx > 0 {
                    notes.push(format!("{bad_idx} meshes with out-of-range index"));
                }
                if no_src > 0 {
                    notes.push(format!("{no_src} materials without path"));
                }
                if no_bmp > 0 {
                    notes.push(format!("{no_bmp}/{} materials without bitmap", s.materials.len()));
                }
                if nonfinite > 0 {
                    notes.push(format!("{nonfinite} instances with NaN/Inf"));
                }
                put("background", bg.to_string());
                // Scene diagnostics (second load via the sandbox).
                match diagnostics(packs, replay) {
                    Ok((n, summary, missing)) => {
                        put("diag_count", n.to_string());
                        put("missing_material", missing.to_string());
                        if n > 0 {
                            notes.push(format!("{n} diagnostics: {summary}"));
                        }
                    }
                    Err(e) => notes.push(format!("Diagnostics not readable: {e}")),
                }
                put("scene_notes", notes.join("; "));
            }
            Err(e) => put("scene_error", e.to_string()),
        }
    }

    let wall = Instant::now();
    let mut snap = match sim.snapshot() {
        Ok(s) => s,
        Err(e) => {
            put("status", "loadfail".into());
            put("error", format!("Start state: {e}"));
            return;
        }
    };
    while !snap.race_completed && sim.remaining_ticks() > 0 {
        match sim.step(1) {
            Ok(s) => snap = s,
            Err(e) => {
                put("status", "simfail".into());
                put("error", format!("Tick {}: {e}", snap.tick));
                return;
            }
        }
    }
    let _ = wall;
    let stats = sim.tick_stats();
    put("ticks", stats.ticks.to_string());
    put("us_per_tick", format!("{:.2}", stats.per_tick().as_secs_f64() * 1e6));
    match snap.finish_time_ms {
        Some(ms) if snap.race_completed => {
            put("status", "ok".into());
            put("actual_ms", ms.to_string());
        }
        _ => {
            put("status", "nofinish".into());
            put("actual_ms", snap.race_time_ms.to_string());
        }
    }
}

/// Returns the diagnostic count, a summary and the count of code 3 (instance without material).
fn diagnostics(packs: &Path, replay: &Path) -> Result<(usize, String, usize), String> {
    let bytes = std::fs::read(replay).map_err(|e| e.to_string())?;
    let name = replay.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (sandbox, _) = Sandbox::open(&OpenParams {
        packs_dir: packs,
        scenario_bytes: &bytes,
        scenario_name: &name,
        backend: Backend::OptimizedCpu,
        canonical_horizon_ms: None,
    })
    .map_err(|e| e.to_string())?;
    let handle = sandbox.render_scene().map_err(|e| e.to_string())?;
    let n = handle.counts().diagnostics;
    let mut by_code: BTreeMap<u32, (usize, Vec<String>)> = BTreeMap::new();
    for i in 0..n {
        let (code, msg) = handle.diagnostic(i).map_err(|e| e.to_string())?;
        let e = by_code.entry(code).or_default();
        e.0 += 1;
        if e.1.len() < 3 {
            e.1.push(msg);
        }
    }
    let summary: Vec<String> =
        by_code.iter().map(|(c, (k, m))| format!("code {c} x{k} [{}]", m.join(" / "))).collect();
    let missing = by_code.get(&3).map_or(0, |e| e.0);
    Ok((n, summary.join(", "), missing))
}
