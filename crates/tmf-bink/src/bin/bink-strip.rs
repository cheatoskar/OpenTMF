//! `bink-strip <out-dir> <file.bik>...`: header line per file and a PNG contact sheet of the decoded frames
//! (`<stem>-strip.png`, frame 0 top left, row-major, at most 48 frames), plus `<stem>-f00.png`. Streamed clips: the first 48 frames.
//! Writes nothing into the game folder; `TMF_FFMPEG` picks the ffmpeg.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use tmf_bink::{Ffmpeg, Video};

const MAX_FRAMES: u32 = 48;

fn write_png(path: &Path, w: u32, h: u32, rgba: &[u8]) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut wr = enc.write_header().map_err(|e| e.to_string())?;
    wr.write_image_data(rgba).map_err(|e| e.to_string())
}

fn sheet(video: &Video, out: &Path, stem: &str) -> Result<String, String> {
    let h = &video.header;
    let n = h.frames.min(MAX_FRAMES);
    let mut frames: Vec<Vec<u8>> = Vec::with_capacity(n as usize);
    for i in 0..n {
        let f = match video.stream() {
            Some(st) => st.next_blocking().ok_or("stream ended")?,
            None => video.frame(i).ok_or("frame missing")?.to_vec(),
        };
        frames.push(f);
    }
    let cols = if n.is_multiple_of(12) || n > 24 {
        12.min(n)
    } else {
        6.min(n)
    };
    let rows = n.div_ceil(cols);
    let (fw, fh) = (h.width as usize, h.height as usize);
    let (sw, sh) = (fw * cols as usize, fh * rows as usize);
    let mut img = vec![0u8; sw * sh * 4];
    for (i, f) in frames.iter().enumerate() {
        let (cx, cy) = (i % cols as usize, i / cols as usize);
        for y in 0..fh {
            let dst = ((cy * fh + y) * sw + cx * fw) * 4;
            img[dst..dst + fw * 4].copy_from_slice(&f[y * fw * 4..(y + 1) * fw * 4]);
        }
    }
    let strip = out.join(format!("{stem}-strip.png"));
    write_png(&strip, sw as u32, sh as u32, &img)?;
    write_png(
        &out.join(format!("{stem}-f00.png")),
        h.width,
        h.height,
        &frames[0],
    )?;
    Ok(format!("{} ({cols}x{rows}, {n} frames)", strip.display()))
}

fn main() -> ExitCode {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    if args.len() < 2 {
        eprintln!("Usage: bink-strip <out-dir> <file.bik>...");
        return ExitCode::from(2);
    }
    let Some(ff) = Ffmpeg::locate(None) else {
        eprintln!("No ffmpeg with the binkvideo decoder (set TMF_FFMPEG)");
        return ExitCode::FAILURE;
    };
    let out = &args[0];
    if let Err(e) = std::fs::create_dir_all(out) {
        eprintln!("{}: {e}", out.display());
        return ExitCode::FAILURE;
    }
    let mut failed = false;
    for file in &args[1..] {
        // Parent folder in the name: Highlands and Stadium both have Up/Down/Left/Right.
        let parent = file
            .parent()
            .and_then(|p| p.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let name = file
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let stem = format!("{parent}-{name}").replace(' ', "_");
        let t0 = std::time::Instant::now();
        match Video::open_file(file, &ff) {
            Ok(v) => {
                let h = &v.header;
                print!(
                    "{}: BIK{} {}x{} {} frames {}/{} fps ({:.3}), loop {:.3} s, flags {:#010x}, audio {}, {}, decoded in {:.0} ms",
                    file.display(),
                    h.revision as char,
                    h.width,
                    h.height,
                    h.frames,
                    h.fps_num,
                    h.fps_den,
                    h.fps(),
                    h.duration(),
                    h.flags,
                    h.audio_tracks,
                    if v.is_streamed() { "streamed" } else { "kept" },
                    t0.elapsed().as_secs_f64() * 1000.0
                );
                match sheet(&v, out, &stem) {
                    Ok(s) => println!(" -> {s}"),
                    Err(e) => {
                        println!(" -> {e}");
                        failed = true;
                    }
                }
            }
            Err(e) => {
                println!("{}: {e}", file.display());
                failed = true;
            }
        }
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
