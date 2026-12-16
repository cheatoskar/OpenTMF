//! library-scan: measures a cold run (own cache deleted) and several warm runs
//! of the map/replay library and prints counters, failure causes and environment distribution.
//!
//! Reads only; writes only its own cache (default
//! `%LOCALAPPDATA%\tmnf-rust\library-scan.bin`, not the client's cache).
//!
//! Usage: `library-scan [--root DIR]... [--cache FILE] [--threads N] [--warm N]
//!                       [--no-cold] [--examples N] [--query TEXT]`

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tmf_library::*;

fn ms(d: Duration) -> String {
    format!("{:.1} ms", d.as_secs_f64() * 1000.0)
}

fn print_report(label: &str, lib: &Library) {
    let r = lib.report();
    println!("--- {label} ---");
    println!(
        "  total {:>10} | load cache {:>9} | file system {:>9} | reconcile {:>9} | read {:>9} | write cache {:>9}",
        ms(r.t_total),
        ms(r.t_load_cache),
        ms(r.t_walk),
        ms(r.t_diff),
        ms(r.t_read),
        ms(r.t_save)
    );
    println!(
        "  found {} | from cache {} | read {} | removed {} | cache status {:?}{}",
        r.found,
        r.reused,
        r.read,
        r.removed,
        r.cache_status,
        match (&r.cache_save_error, r.cache_saved) {
            (Some(e), _) => format!(" | SAVE ERROR {e}"),
            (None, true) => " | cache written".to_string(),
            _ => String::new(),
        }
    );
}

fn main() {
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut cache: Option<PathBuf> = None;
    let mut threads: Option<usize> = None;
    let mut warm_runs = 5usize;
    let mut cold = true;
    let mut examples = 3usize;
    let mut query: Option<String> = None;
    let mut list: Vec<PathBuf> = Vec::new();
    let mut flat = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut val = |name: &str| args.next().unwrap_or_else(|| panic!("{name} needs a value"));
        match a.as_str() {
            "--root" => roots.push(PathBuf::from(val("--root"))),
            "--cache" => cache = Some(PathBuf::from(val("--cache"))),
            "--threads" => threads = Some(val("--threads").parse().expect("number")),
            "--warm" => warm_runs = val("--warm").parse().expect("number"),
            "--examples" => examples = val("--examples").parse().expect("number"),
            "--query" => query = Some(val("--query")),
            "--no-cold" => cold = false,
            "--list" => list.push(PathBuf::from(val("--list"))),
            "--flat" => flat = true,
            "-h" | "--help" => {
                println!("library-scan [--root DIR]... [--cache FILE] [--threads N] [--warm N] [--no-cold] [--examples N] [--query TEXT] [--list DIR [--flat]]");
                return;
            }
            other => panic!("unknown option {other}"),
        }
    }
    if roots.is_empty() {
        roots = default_roots();
    }
    let cache = cache.unwrap_or_else(|| {
        let mut p = default_cache_path();
        p.set_file_name("library-scan.bin");
        p
    });
    assert!(
        !cache.to_string_lossy().to_lowercase().contains("trackmania"),
        "The cache must not be under TrackMania"
    );
    let opts = OpenOptions { threads, no_save: false };
    println!("Roots:   {roots:?}\nCache:   {}\nThreads: {}", cache.display(), threads.map_or("default".into(), |n| n.to_string()));

    if cold {
        let _ = std::fs::remove_file(&cache);
        let lib = Library::open_with(&roots, &cache, &opts);
        print_report("COLD (cache deleted, everything is read)", &lib);
        if let Ok(md) = std::fs::metadata(&cache) {
            println!("  Cache file: {:.2} MiB", md.len() as f64 / 1048576.0);
        }
    }

    let mut totals: Vec<Duration> = Vec::new();
    let mut lib = Library::default();
    for i in 0..warm_runs {
        lib = Library::open_with(&roots, &cache, &opts);
        totals.push(lib.report().t_total);
        print_report(&format!("WARM {}", i + 1), &lib);
    }
    if !totals.is_empty() {
        totals.sort();
        println!(
            "WARM open (cache + file system reconciliation): min {} | median {} | max {}",
            ms(totals[0]),
            ms(totals[totals.len() / 2]),
            ms(*totals.last().unwrap())
        );
        let mut cache_only: Vec<Duration> = (0..warm_runs.max(3))
            .map(|_| {
                let t = Instant::now();
                let l = Library::load_cached(&cache);
                std::hint::black_box(&l);
                t.elapsed()
            })
            .collect();
        cache_only.sort();
        println!(
            "Instant start, cache only (load_cached, no file system): min {} | median {}",
            ms(cache_only[0]),
            ms(cache_only[cache_only.len() / 2])
        );
    }

    // ---- Statistics ----
    let r = lib.report();
    let total_gbx = r.found + r.bad_paths.len();
    let ok = lib.maps().len() + lib.replays().len() + lib.others().len();
    println!("\n=== Result ===");
    println!("GBX files found:        {total_gbx} (plus {} non-GBX files skipped)", r.ignored_non_gbx);
    println!("  Maps:                    {}", lib.maps().len());
    println!(
        "  Replays:                 {} (of which autosaves: {})",
        lib.replays().len(),
        lib.replays().iter().filter(|x| x.autosave).count()
    );
    println!("  other GBX classes:      {} (valid, not indexed)", lib.others().len());
    let fails = lib.failures().len() + r.bad_paths.len();
    println!("  Errors:                  {fails}");
    println!(
        "Read (map/replay/other class): {ok} of {total_gbx} = {:.2} %  |  of which map+replay: {:.2} %",
        100.0 * ok as f64 / total_gbx.max(1) as f64,
        100.0 * (lib.maps().len() + lib.replays().len()) as f64 / total_gbx.max(1) as f64,
    );

    let mut classes: BTreeMap<u32, usize> = BTreeMap::new();
    for o in lib.others() {
        *classes.entry(o.class_id).or_default() += 1;
    }
    if !classes.is_empty() {
        println!("\nOther classes:");
        for (c, n) in &classes {
            println!("  0x{c:08X}: {n}");
        }
    }

    println!("\nErrors by cause:");
    if fails == 0 {
        println!("  none");
    }
    for (kind, n) in lib.failures_by_cause() {
        println!("  {n:>6}  {}", kind.label());
        for f in lib.failures().iter().filter(|f| f.kind == kind).take(examples) {
            println!("          e.g. {}  [{}]", f.file.path, f.detail);
        }
    }
    if !r.bad_paths.is_empty() {
        println!("  {:>6}  {}", r.bad_paths.len(), ErrorKind::BadPath.label());
    }
    for (p, e) in r.dir_errors.iter().take(10) {
        println!("  Directory/metadata unreadable: {p} ({e})");
    }

    println!("\nEnvironments (maps):");
    for (e, n) in lib.map_counts_by_environment() {
        println!("  {:<10} {n}", e.name());
    }
    let mut renv: BTreeMap<Environment, usize> = BTreeMap::new();
    for x in lib.replays() {
        *renv.entry(x.environment).or_default() += 1;
    }
    println!("Environments (replays):");
    for (e, n) in &renv {
        println!("  {:<10} {n}", e.name());
    }
    for m in lib.maps().iter().filter(|m| m.environment == Environment::Unknown).take(examples) {
        println!("  Map with unknown environment, e.g. {}", m.file.path);
    }
    for x in lib.replays().iter().filter(|x| x.environment == Environment::Unknown).take(examples) {
        println!("  Replay with unknown environment, e.g. {}", x.file.path);
    }
    let mut types: BTreeMap<&str, usize> = BTreeMap::new();
    for m in lib.maps() {
        *types.entry(m.map_type.name()).or_default() += 1;
    }
    println!("Map types: {types:?}");
    println!(
        "Maps with thumbnail: {} | with author time: {}",
        lib.maps().iter().filter(|m| m.thumbnail.is_some()).count(),
        lib.maps().iter().filter(|m| m.author_ms.is_some()).count()
    );
    let distinct: std::collections::HashSet<&str> = lib.maps().iter().map(|m| m.uid.as_str()).collect();
    let replay_maps: std::collections::HashSet<&str> = lib.replays().iter().map(|r| r.map_uid.as_str()).collect();
    println!(
        "Distinct map UIDs: {} | replay maps: {} (of which without a map in the library: {})",
        distinct.len(),
        replay_maps.len(),
        replay_maps.iter().filter(|u| !distinct.contains(**u)).count()
    );

    // ---- Folder tree (Library::list_dir) ----
    for dir in &list {
        let t = Instant::now();
        let l = lib.list_dir(dir, &tmf_library::ListOptions { flat, include_empty_folders: true, ..Default::default() });
        let dt = t.elapsed();
        println!("
=== Folder {} ({}): {} folders, {} maps, {} replays in {} ===", dir.display(), if flat { "flat" } else { "level" }, l.folders.len(), l.maps.len(), l.replays.len(), ms(dt));
        for f in l.folders.iter().take(examples.max(5)) {
            println!("  [Folder] {:30} {} maps, {} replays below", f.label(), f.maps, f.replays);
        }
        for r in l.maps.iter().take(examples.max(5)) {
            println!(
                "  [Map] {:40} {:9} author {:12} author time {:?} gold {:?} best {:?} copper {:?}",
                r.map.name_clean, r.map.environment.name(), r.map.author, r.map.author_ms, r.map.gold_ms, r.best_ms, r.price(&lib)
            );
        }
    }

    // ---- Query timings ----
    println!("\n=== Queries (duration, after index build) ===");
    let t = Instant::now();
    let q = MapQuery { environment: Some(Environment::Stadium), text: query.clone().or(Some("tech".into())), ..Default::default() };
    let res = lib.query_maps(&q);
    println!("Stadium + text '{}' by name: {} hits in {}", q.text.as_deref().unwrap(), res.len(), ms(t.elapsed()));
    let t = Instant::now();
    let all = lib.query_maps(&MapQuery { sort: MapSort::Date, descending: true, unique_uid: true, ..Default::default() });
    println!("all maps, unique UID, newest first: {} in {}", all.len(), ms(t.elapsed()));
    let t = Instant::now();
    let best = lib.best_replays(true);
    println!("best time per map: {} maps in {}", best.len(), ms(t.elapsed()));
    if let Some((uid, rep)) = best.iter().max_by_key(|(u, _)| lib.replays_for_map(u).len()) {
        let t = Instant::now();
        let n = lib.replays_for_map(uid).len();
        let name = lib.maps_by_uid(uid).first().map(|m| m.name_clean.clone()).unwrap_or_else(|| "(map not in the library)".into());
        println!(
            "Map with the most replays: '{name}' with {n} replays (query {}), best time {:?} ms",
            ms(t.elapsed()),
            rep.time_ms
        );
    }
    if let Some(m) = lib.maps().iter().find(|m| m.thumbnail.is_some()) {
        let t = Instant::now();
        let jpg = lib.thumbnail(m).expect("thumbnail readable").expect("present");
        println!("Thumbnail loaded lazily: '{}' {} bytes in {}", m.name_clean, jpg.len(), ms(t.elapsed()));
    }
}
