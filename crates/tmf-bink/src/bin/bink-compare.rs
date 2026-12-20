//! `bink-compare <file.bik | folder>...`: decodes every frame of each Bink file with the native decoder and
//! with ffmpeg and compares them as YUV planes and as RGBA ([`tmf_bink::verify`]). Folders are searched
//! recursively for `.bik`. Exit code 1 when anything differs. `TMF_FFMPEG` picks the ffmpeg. Reads the files only.
//!
//! `bink-compare --bench <file.bik | folder>...`: native decoder only, 10 loops per file; best loop's time per
//! frame for decoding and for the RGBA conversion.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use tmf_bink::verify::{bink_files, compare_with_ffmpeg};
use tmf_bink::{Ffmpeg, NativeFrames};

fn bench(files: &[PathBuf]) -> ExitCode {
    println!("file\tsize\tframes\tdecode_ms_per_frame\tconvert_ms_per_frame");
    for file in files {
        let data: Arc<[u8]> = match std::fs::read(file) {
            Ok(d) => d.into(),
            Err(e) => {
                eprintln!("{}: {e}", file.display());
                return ExitCode::FAILURE;
            }
        };
        let (mut best_dec, mut best_conv) = (f64::MAX, f64::MAX);
        let mut header = None;
        for _ in 0..10 {
            let mut nf = match NativeFrames::new(Arc::clone(&data)) {
                Ok(n) => n,
                Err(e) => {
                    eprintln!("{}: {e}", file.display());
                    return ExitCode::FAILURE;
                }
            };
            let h = nf.header().clone();
            let mut rgba = vec![0u8; h.frame_bytes()];
            let (mut dec, mut conv) = (0.0, 0.0);
            for _ in 0..h.frames {
                let t = Instant::now();
                let _ = nf.decode_next();
                dec += t.elapsed().as_secs_f64();
                let t = Instant::now();
                nf.rgba(&mut rgba);
                conv += t.elapsed().as_secs_f64();
            }
            let n = f64::from(h.frames);
            best_dec = best_dec.min(dec * 1000.0 / n);
            best_conv = best_conv.min(conv * 1000.0 / n);
            header = Some(h);
        }
        let h = header.expect("ran");
        println!(
            "{}\t{}x{}\t{}\t{best_dec:.3}\t{best_conv:.3}",
            file.display(),
            h.width,
            h.height,
            h.frames
        );
    }
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    if args.first().is_some_and(|a| a.as_os_str() == "--bench") {
        let files: Vec<PathBuf> = args[1..].iter().flat_map(|a| bink_files(a)).collect();
        return bench(&files);
    }
    if args.is_empty() {
        eprintln!("usage: bink-compare <file.bik | folder>...");
        return ExitCode::from(2);
    }
    let Some(ff) = Ffmpeg::locate(std::env::var_os("TMF_FFMPEG").as_deref().map(Path::new)) else {
        eprintln!("no ffmpeg with the binkvideo decoder");
        return ExitCode::from(2);
    };
    let files: Vec<PathBuf> = args.iter().flat_map(|a| bink_files(a)).collect();
    let (mut bad, mut frames) = (0, 0u64);
    println!(
        "file\trev\tsize\tframes\tyuv_frames_diff\tyuv_max\trgba_frames_diff\trgba_max\trgba_diff_bytes(1/2/3+)\tdecode_errors\tdecode_ms\tconvert_ms"
    );
    for file in &files {
        match compare_with_ffmpeg(&ff, file) {
            Ok(c) => {
                let h = &c.header;
                frames += u64::from(h.frames);
                bad += usize::from(!c.identical());
                println!(
                    "{}\t{}\t{}x{}\t{}\t{}\t{}\t{}\t{}\t{}/{}/{}\t{}\t{:.3}\t{:.3}",
                    file.display(),
                    h.revision as char,
                    h.width,
                    h.height,
                    h.frames,
                    c.yuv.frames,
                    c.yuv.max,
                    c.rgba.frames,
                    c.rgba.max,
                    c.rgba.hist[1],
                    c.rgba.hist[2],
                    c.rgba.hist[3],
                    c.errors,
                    c.decode_ms,
                    c.convert_ms
                );
            }
            Err(e) => {
                bad += 1;
                println!("{}\tERROR {e}", file.display());
            }
        }
    }
    println!("{} files, {frames} frames, {bad} not identical", files.len());
    if bad == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
