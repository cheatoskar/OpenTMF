#![allow(clippy::chunks_exact_to_as_chunks)]
//! Synthetic export demo: a moving gradient, a bouncing disc and a scrolling checker strip, with a
//! white flash and a 1 kHz beep at the same timestamps. `--verify` decodes the finished MP4 with
//! ffmpeg and compares flash and beep onsets, which proves audio/video sync end to end.
//!
//! video-demo [--backend mp4|png|both] [--out DIR] [--seconds 4] [--fps 30] [--size 640x360]
//!            [--ss N] [--blur K] [--shutter DEG] [--f16] [--codec h264|hevc|av1] [--ten-bit]
//!            [--ffmpeg PATH] [--verify]

use std::path::{Path, PathBuf};
use std::process::Command;

use tmf_video::half::f32_to_f16;
use tmf_video::{
    AudioTrack, BitDepth, Codec, Container, Encoding, ExportControl, ExportSettings, FfmpegInfo, FrameBuffer, FrameFormat,
    FrameSource, MotionBlur, PixelFormat, Rational, ShutterPhase, SubFrame, run_export,
};

const FLASHES: [f64; 3] = [0.5, 1.5, 2.7];
const FLASH_LEN: f64 = 0.1;
const RATE: u32 = 48000;

struct Args {
    backend: String,
    out: PathBuf,
    seconds: f64,
    fps: u32,
    size: (u32, u32),
    ss: u32,
    blur: u32,
    shutter: f32,
    f16: bool,
    codec: Codec,
    ten: bool,
    ffmpeg: Option<PathBuf>,
    verify: bool,
}

fn parse() -> Result<Args, String> {
    let mut a = Args {
        backend: "both".into(),
        out: tmf_paths::video_dir().unwrap_or_else(|| PathBuf::from(".")).join("demo"),
        seconds: 4.0,
        fps: 30,
        size: (640, 360),
        ss: 1,
        blur: 0,
        shutter: 360.0,
        f16: false,
        codec: Codec::H264,
        ten: false,
        ffmpeg: None,
        verify: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let mut val = || it.next().ok_or(format!("{k} needs a value"));
        match k.as_str() {
            "--backend" => a.backend = val()?,
            "--out" => a.out = val()?.into(),
            "--seconds" => a.seconds = val()?.parse().map_err(|e| format!("{e}"))?,
            "--fps" => a.fps = val()?.parse().map_err(|e| format!("{e}"))?,
            "--size" => {
                let v = val()?;
                let (w, h) = v.split_once('x').ok_or("size is WxH")?;
                a.size = (w.parse().map_err(|e| format!("{e}"))?, h.parse().map_err(|e| format!("{e}"))?);
            }
            "--ss" => a.ss = val()?.parse().map_err(|e| format!("{e}"))?,
            "--blur" => a.blur = val()?.parse().map_err(|e| format!("{e}"))?,
            "--shutter" => a.shutter = val()?.parse().map_err(|e| format!("{e}"))?,
            "--f16" => a.f16 = true,
            "--ten-bit" => a.ten = true,
            "--codec" => {
                a.codec = match val()?.as_str() {
                    "h264" => Codec::H264,
                    "hevc" => Codec::Hevc,
                    "av1" => Codec::Av1,
                    o => return Err(format!("unknown codec {o}")),
                }
            }
            "--ffmpeg" => a.ffmpeg = Some(val()?.into()),
            "--verify" => a.verify = true,
            o => return Err(format!("unknown argument {o}")),
        }
    }
    Ok(a)
}

fn flash_at(t: f64) -> bool {
    FLASHES.iter().any(|&f| t >= f - 1e-9 && t < f + FLASH_LEN - 1e-9)
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

struct Scene {
    f16: bool,
    duration: f64,
}

impl Scene {
    /// Display-encoded colour of the scene at pixel position (x, y) in 0..1 coordinates.
    fn shade(&self, u: f32, v: f32, px_w: f32, t: f64) -> ([f32; 3], f32) {
        let tf = t as f32;
        let tau = std::f32::consts::TAU;
        let mut c = [
            0.5 + 0.5 * (tau * (u + 0.2 * tf)).sin(),
            0.5 + 0.5 * (tau * (v * 0.5 + 0.1 * tf) + 2.0).sin(),
            0.5 + 0.5 * (tau * (u * 0.3 + v * 0.3 - 0.15 * tf) + 4.0).sin(),
        ];
        for ch in &mut c {
            *ch *= 0.55;
        }
        let mut highlight = 0.0;
        if v > 0.86 {
            let sx = ((u * px_w + tf * 200.0) / 16.0).floor() as i64;
            let sy = ((v - 0.86) * 360.0 / 16.0).floor() as i64;
            let on = (sx + sy) & 1 == 0;
            c = if on { [0.92; 3] } else { [0.05; 3] };
        }
        if v < 0.04 {
            let fill = (t / self.duration) as f32;
            c = if u < fill { [0.95, 0.8, 0.1] } else { [0.1, 0.1, 0.12] };
        }
        let phase = (tf * 0.4).rem_euclid(2.0);
        let cx = 0.1 + 0.8 * if phase < 1.0 { phase } else { 2.0 - phase };
        let cy = 0.45 + 0.2 * (tf * 2.3).sin();
        let aspect = 16.0 / 9.0;
        let (dx, dy) = ((u - cx) * aspect, v - cy);
        let d = (dx * dx + dy * dy).sqrt();
        if d < 0.11 {
            c = [1.0, 0.85, 0.2];
            if d < 0.025 && dx > 0.0 {
                highlight = 6.0;
            }
        }
        (c, highlight)
    }
}

impl FrameSource for Scene {
    fn format(&self) -> FrameFormat {
        if self.f16 {
            FrameFormat { pixel: PixelFormat::Rgba16F, encoding: Encoding::Linear }
        } else {
            FrameFormat { pixel: PixelFormat::Rgba8, encoding: Encoding::Srgb }
        }
    }

    fn render(&mut self, sub: &SubFrame, out: &mut FrameBuffer) -> tmf_video::Result<()> {
        let (w, h) = (out.width as usize, out.height as usize);
        let flash = flash_at(sub.time_s);
        for y in 0..h {
            let row = &mut out.data[y * out.stride..y * out.stride + w * out.pixel.bytes_per_pixel()];
            for x in 0..w {
                let u = (x as f32 + 0.5 + sub.jitter_px[0]) / w as f32;
                let v = (y as f32 + 0.5 + sub.jitter_px[1]) / h as f32;
                let (c, hi) = if flash { ([1.0; 3], 0.0) } else { self.shade(u, v, w as f32, sub.time_s) };
                if self.f16 {
                    let p = &mut row[x * 8..x * 8 + 8];
                    for k in 0..3 {
                        let lin = srgb_to_linear(c[k]) + hi;
                        p[k * 2..k * 2 + 2].copy_from_slice(&f32_to_f16(lin).to_le_bytes());
                    }
                    p[6..8].copy_from_slice(&f32_to_f16(1.0).to_le_bytes());
                } else {
                    let p = &mut row[x * 4..x * 4 + 4];
                    for k in 0..3 {
                        p[k] = (c[k].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                    }
                    p[3] = 255;
                }
            }
        }
        Ok(())
    }
}

fn beeps(start: f64, seconds: f64) -> AudioTrack {
    let n = (seconds * f64::from(RATE)).round() as usize;
    let mut s = vec![0.0f32; n * 2];
    for &f in &FLASHES {
        let first = ((f - start) * f64::from(RATE)).round() as i64;
        let len = (FLASH_LEN * f64::from(RATE)) as i64;
        for i in 0..len {
            let idx = first + i;
            if idx < 0 || idx as usize >= n {
                continue;
            }
            let t = i as f32 / RATE as f32;
            let fade = (i.min(len - i) as f32 / (0.005 * RATE as f32)).min(1.0);
            let v = (t * 1000.0 * std::f32::consts::TAU).sin() * 0.6 * fade;
            s[idx as usize * 2] = v;
            s[idx as usize * 2 + 1] = v;
        }
    }
    AudioTrack::stereo(RATE, s)
}

fn run_one(a: &Args, container: Container) -> Result<PathBuf, String> {
    let mut s = ExportSettings {
        width: a.size.0,
        height: a.size.1,
        fps: Rational::new(a.fps, 1),
        start_s: 0.0,
        duration_s: a.seconds,
        supersample: a.ss,
        container,
        codec: a.codec,
        bit_depth: if a.ten { BitDepth::Ten } else { BitDepth::Eight },
        ffmpeg_path: a.ffmpeg.clone(),
        ..Default::default()
    };
    if a.blur > 0 {
        s.motion_blur = Some(MotionBlur { subframes: a.blur, shutter_angle_deg: a.shutter, phase: ShutterPhase::Forward });
    }
    s.output = match container {
        Container::Mp4 => a.out.join("demo.mp4"),
        Container::PngSequence => a.out.join("demo_png"),
    };
    std::fs::create_dir_all(&a.out).map_err(|e| e.to_string())?;
    let mut scene = Scene { f16: a.f16, duration: a.seconds };
    let ctl = ExportControl {
        on_progress: Some(Box::new(|p| {
            if p.frame % 30 == 0 || p.frame == p.total_frames {
                eprint!("\r  frame {}/{}  {:.1} fps  ", p.frame, p.total_frames, p.frames_per_s);
            }
        })),
        ..Default::default()
    };
    let r = run_export(&s, &mut scene, Some(beeps(0.0, a.seconds)), ctl).map_err(|e| e.to_string())?;
    eprintln!();
    println!(
        "{:?}: {} frames ({} sub-frames) in {:.2} s -> {} ({:.1} KB)\n  {}",
        container,
        r.frames,
        r.sub_frames,
        r.elapsed.as_secs_f64(),
        r.output.display(),
        r.bytes as f64 / 1024.0,
        r.description
    );
    if let Some(c) = r.command {
        println!("  command: {c}");
    }
    Ok(r.output)
}

fn tool(ffmpeg: &Path, name: &str) -> PathBuf {
    let exe = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
    match ffmpeg.parent().filter(|p| !p.as_os_str().is_empty()) {
        Some(dir) => dir.join(exe),
        None => PathBuf::from(exe),
    }
}

fn verify_mp4(info: &FfmpegInfo, mp4: &Path, a: &Args) -> Result<(), String> {
    let probe = Command::new(tool(&info.path, "ffprobe"))
        .args(["-v", "error", "-show_entries", "stream=index,codec_name,codec_type,width,height,pix_fmt,r_frame_rate,start_time,duration,nb_frames"])
        .args(["-show_entries", "format=duration,start_time,format_name", "-of", "default=nw=1"])
        .arg(mp4)
        .output()
        .map_err(|e| format!("ffprobe: {e}"))?;
    println!("ffprobe:\n{}", String::from_utf8_lossy(&probe.stdout).lines().map(|l| format!("  {l}")).collect::<Vec<_>>().join("\n"));

    let audio = Command::new(&info.path)
        .args(["-v", "error", "-i"])
        .arg(mp4)
        .args(["-vn", "-ac", "1", "-ar", &RATE.to_string(), "-f", "f32le", "-"])
        .output()
        .map_err(|e| e.to_string())?;
    let samples: Vec<f32> = audio.stdout.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    let mut audio_on = Vec::new();
    let mut last = -1.0f64;
    for (i, s) in samples.iter().enumerate() {
        let t = i as f64 / f64::from(RATE);
        if s.abs() > 0.1 && t - last > 0.3 {
            audio_on.push(t);
            last = t;
        }
    }
    let video = Command::new(&info.path)
        .args(["-v", "error", "-i"])
        .arg(mp4)
        .args(["-an", "-vf", "scale=8:8:flags=area,format=gray", "-f", "rawvideo", "-"])
        .output()
        .map_err(|e| e.to_string())?;
    let mut video_on = Vec::new();
    let mut prev_bright = false;
    for (i, f) in video.stdout.chunks_exact(64).enumerate() {
        let mean = f.iter().map(|&v| f64::from(v)).sum::<f64>() / 64.0;
        let bright = mean > 200.0;
        if bright && !prev_bright {
            video_on.push(i as f64 / f64::from(a.fps));
        }
        prev_bright = bright;
    }
    println!("decoded: {} audio samples ({:.3} s), {} video frames", samples.len(), samples.len() as f64 / f64::from(RATE), video.stdout.len() / 64);
    println!("  expected onsets: {FLASHES:?}\n  video flash onsets: {video_on:.4?}\n  audio beep onsets:  {audio_on:.4?}");
    if audio_on.len() != FLASHES.len() || video_on.len() != FLASHES.len() {
        return Err("onset count mismatch".into());
    }
    let mut worst = 0.0f64;
    for i in 0..FLASHES.len() {
        worst = worst.max((audio_on[i] - video_on[i]).abs());
        if (video_on[i] - FLASHES[i]).abs() > 1.0 / f64::from(a.fps) {
            return Err(format!("video onset {} off", video_on[i]));
        }
    }
    println!("  worst audio-video offset: {:.1} ms (frame = {:.1} ms)", worst * 1000.0, 1000.0 / f64::from(a.fps));
    if worst > 1.0 / f64::from(a.fps) {
        return Err("audio and video drift by more than a frame".into());
    }
    println!("SYNC OK");
    Ok(())
}

fn verify_png(dir: &Path, a: &Args) -> Result<(), String> {
    let count = std::fs::read_dir(dir).map_err(|e| e.to_string())?.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "png")).count();
    let expected = (a.seconds * f64::from(a.fps)).ceil() as usize;
    let wav = std::fs::metadata(dir.join("audio.wav")).map_err(|e| e.to_string())?.len();
    println!("png check: {count} frames (expected {expected}), audio.wav {} bytes (expected {})", wav, 44 + expected * RATE as usize / a.fps as usize * 4);
    let idx = (FLASHES[0] * f64::from(a.fps)).round() as usize + 1;
    let d = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(dir.join(format!("frame_{idx:06}.png"))).map_err(|e| e.to_string())?));
    let mut r = d.read_info().map_err(|e| e.to_string())?;
    let mut b = vec![0; r.output_buffer_size().ok_or("png size")?];
    r.next_frame(&mut b).map_err(|e| e.to_string())?;
    let mean = b.iter().map(|&v| u64::from(v)).sum::<u64>() as f64 / b.len() as f64;
    println!("  frame {idx} (first flash) mean level {mean:.0}");
    if count != expected || mean < 240.0 {
        return Err("png sequence check failed".into());
    }
    Ok(())
}

fn main() {
    let a = match parse() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}\nsee the header of video-demo.rs for options");
            std::process::exit(2);
        }
    };
    let mut failed = false;
    if matches!(a.backend.as_str(), "mp4" | "both") {
        match run_one(&a, Container::Mp4) {
            Ok(path) if a.verify => match FfmpegInfo::locate(a.ffmpeg.as_deref()).map_err(|e| e.to_string()).and_then(|i| verify_mp4(&i, &path, &a)) {
                Ok(()) => {}
                Err(e) => {
                    eprintln!("verify failed: {e}");
                    failed = true;
                }
            },
            Ok(_) => {}
            Err(e) => {
                eprintln!("mp4 export failed: {e}");
                failed = true;
            }
        }
    }
    if matches!(a.backend.as_str(), "png" | "both") {
        match run_one(&a, Container::PngSequence) {
            Ok(dir) if a.verify => {
                if let Err(e) = verify_png(&dir, &a) {
                    eprintln!("verify failed: {e}");
                    failed = true;
                }
            }
            Ok(_) => {}
            Err(e) => {
                eprintln!("png export failed: {e}");
                failed = true;
            }
        }
    }
    if failed {
        std::process::exit(1);
    }
}
