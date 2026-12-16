//! `roundtrip [--packs <dir>] [--out <dir>] [--live] [--chunks] <replay>...`
//!
//! Writes each replay again with our writer (inputs replayed, or `--live`: pushed into a Live
//! simulation), simulates the new file and compares finish time, checkpoints, final car state and
//! header fields with the original. Output files go to `%LOCALAPPDATA%\tmnf-rust\roundtrip` by default.
//! Exit code 1 if any replay differs.

use std::path::PathBuf;
use std::process::ExitCode;

use tmf_replay::roundtrip::{Drive, roundtrip};

fn main() -> ExitCode {
    let mut packs = None;
    let mut out = None;
    let mut drive = Drive::Replay;
    let mut chunks = false;
    let mut files = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--packs" => packs = args.next().map(PathBuf::from),
            "--out" => out = args.next().map(PathBuf::from),
            "--live" => drive = Drive::Live,
            "--chunks" => chunks = true,
            _ => files.push(PathBuf::from(a)),
        }
    }
    let Some(packs) = tmf_paths::find_packs(packs.as_deref()) else {
        eprintln!("Packs not found");
        return ExitCode::from(2);
    };
    let out = out.unwrap_or_else(|| tmf_paths::data_dir().map(|d| d.join("roundtrip")).expect("data folder"));
    let mut all_ok = true;
    println!("replay | original ms | round trip ms | checkpoints | state | header | file");
    for f in &files {
        let stem = f.file_name().map_or_else(
            || "replay".into(),
            |n| {
                let n = n.to_string_lossy();
                let cut = n.len() - if n.to_ascii_lowercase().ends_with(".replay.gbx") { 11 } else { 0 };
                n[..cut].to_string()
            },
        );
        let dir = out.join(match drive {
            Drive::Replay => "replay",
            Drive::Live => "live",
        });
        let name = format!("rt_{stem}");
        let _ = std::fs::remove_file(dir.join(format!("{name}.Replay.Gbx")));
        let t = std::time::Instant::now();
        let r = match roundtrip(&packs, f, &dir, &name, drive) {
            Ok(r) => r,
            Err(e) => {
                println!("{stem} | ERROR: {e}");
                all_ok = false;
                continue;
            }
        };
        let diffs = r.header_differences();
        let ok = r.time_equal() && r.checkpoints_equal() && r.state_equal() && diffs.is_empty();
        all_ok &= ok;
        let meta = std::fs::metadata(&r.path).unwrap();
        let lib = tmf_library::read_record(tmf_library::FileMeta {
            path: r.path.to_string_lossy().into_owned(),
            size: meta.len(),
            mtime_ns: 0,
        });
        let lib_ok = matches!(&lib, tmf_library::Record::Replay(e) if e.time_ms == r.written.finish_ms);
        println!(
            "{stem} | {:?} | {:?} | {} ({}) | {} | {} | {} B, library {} ({:.1}s)",
            r.original.finish_ms,
            r.written.finish_ms,
            if r.checkpoints_equal() { "equal" } else { "DIFFER" },
            r.original.checkpoints.len(),
            if r.state_equal() { "equal" } else { "DIFFER" },
            if diffs.is_empty() { "equal".to_string() } else { diffs.join("; ") },
            r.written_bytes,
            if lib_ok { "ok" } else { "FAIL" },
            t.elapsed().as_secs_f64()
        );
        println!(
            "   respawns {} / {}  stunts sim {:?} / {:?}  file xml/ghost orig {:?}/{:?} ours {:?}/{:?}",
            r.original.respawns,
            r.written.respawns,
            r.original.stunts,
            r.written.stunts,
            r.original_file.xml.as_deref().and_then(|x| x.split("stuntscore=\"").nth(1)).and_then(|x| x.split('"').next()),
            r.original_file.ghost.stunt_score,
            r.written_file.xml.as_deref().and_then(|x| x.split("stuntscore=\"").nth(1)).and_then(|x| x.split('"').next()),
            r.written_file.ghost.stunt_score,
        );
        for n in r.original_notes() {
            println!("   note: {n}");
        }
        if !r.checkpoints_equal() {
            println!("   cp original {:?}\n   cp written  {:?}", r.original.checkpoints, r.written.checkpoints);
        }
        if chunks {
            let (a, b) = (&r.original_file, &r.written_file);
            let hex = |v: &[u32]| v.iter().map(|c| format!("{c:08x}")).collect::<Vec<_>>().join(" ");
            println!("   header chunks  orig {}\n                  ours {}", hex(&a.header_chunk_ids), hex(&b.header_chunk_ids));
            println!("   body chunks    orig {}\n                  ours {}", hex(&a.body_chunk_ids), hex(&b.body_chunk_ids));
            println!("   ghost chunks   orig {}\n                  ours {}", hex(&a.ghost.chunk_ids), hex(&b.ghost.chunk_ids));
            println!("   body tail      orig {} B, ours {} B", a.body_tail.len(), b.body_tail.len());
            println!(
                "   samples        orig {:?}\n                  ours {:?}",
                a.ghost.samples.as_ref().map(|s| (s.count(), s.period_ms, s.state_version, s.sample_size)),
                b.ghost.samples.as_ref().map(|s| (s.count(), s.period_ms, s.state_version, s.sample_size))
            );
        }
    }
    if all_ok { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
