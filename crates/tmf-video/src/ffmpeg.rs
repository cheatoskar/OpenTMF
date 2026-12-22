//! MP4 through the user's own `ffmpeg` executable (separate process, raw frames on stdin).
//! Nothing of ffmpeg is linked or shipped; x264/x265 stay GPL code in that other process.
//! Settings and quality mapping are taken from TMVS' ffmpeg backend (`videoencoder.cpp`).

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};

use crate::accum::OutputFormat;
use crate::audio::{AudioTrack, WavFormat, write_wav};
use crate::encoder::{EncodeSummary, VideoEncoder};
use crate::error::{Result, VideoError};
use crate::settings::{BitDepth, Codec, EncoderChoice, ExportSettings, Preset, RateControl};

#[derive(Clone, Debug)]
pub struct FfmpegInfo {
    pub path: PathBuf,
    pub version: String,
    pub encoders: Vec<String>,
}

fn command(path: &Path) -> Command {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut c = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

const SOFTWARE: [(Codec, &[&str]); 3] = [
    (Codec::H264, &["libx264", "libopenh264"]),
    (Codec::Hevc, &["libx265"]),
    (Codec::Av1, &["libsvtav1", "libaom-av1", "librav1e"]),
];
const HARDWARE: [(Codec, &[&str]); 3] = [
    (Codec::H264, &["h264_nvenc", "h264_qsv", "h264_amf", "h264_videotoolbox"]),
    (Codec::Hevc, &["hevc_nvenc", "hevc_qsv", "hevc_amf", "hevc_videotoolbox"]),
    (Codec::Av1, &["av1_nvenc", "av1_qsv", "av1_amf"]),
];

fn candidates_of(table: &[(Codec, &[&'static str])], codec: Codec) -> Vec<&'static str> {
    table.iter().find(|(c, _)| *c == codec).map(|(_, v)| v.to_vec()).unwrap_or_default()
}

impl FfmpegInfo {
    /// Explicit path, then `TMF_FFMPEG` / config / data folder (tmf-paths), then `ffmpeg` on PATH.
    pub fn locate(explicit: Option<&Path>) -> Result<Self> {
        let mut searched = Vec::new();
        let mut list: Vec<PathBuf> = explicit.map(Path::to_path_buf).into_iter().collect();
        list.extend(tmf_paths::ffmpeg_candidates().into_iter().filter(|p| p.is_file()));
        list.push(PathBuf::from(if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" }));
        for p in list {
            searched.push(p.display().to_string());
            if let Some(info) = Self::probe(&p) {
                return Ok(info);
            }
        }
        Err(VideoError::FfmpegMissing { searched })
    }

    /// Runs `ffmpeg -version` and `-encoders`; `None` when it does not start.
    pub fn probe(path: &Path) -> Option<Self> {
        let v = command(path).arg("-hide_banner").arg("-version").stdin(Stdio::null()).output().ok()?;
        if !v.status.success() {
            return None;
        }
        let version = String::from_utf8_lossy(&v.stdout)
            .lines()
            .next()
            .unwrap_or("")
            .trim_start_matches("ffmpeg version ")
            .split_whitespace()
            .next()
            .unwrap_or("unknown")
            .to_string();
        let e = command(path).args(["-hide_banner", "-encoders"]).stdin(Stdio::null()).output().ok()?;
        Some(Self { path: path.to_path_buf(), version, encoders: parse_encoders(&String::from_utf8_lossy(&e.stdout)) })
    }

    pub fn has_encoder(&self, name: &str) -> bool {
        self.encoders.iter().any(|e| e == name)
    }

    /// Codecs for which at least one encoder is listed (hardware ones may still fail at runtime).
    pub fn available_codecs(&self) -> Vec<Codec> {
        [Codec::H264, Codec::Hevc, Codec::Av1]
            .into_iter()
            .filter(|&c| {
                candidates_of(&SOFTWARE, c).iter().chain(&candidates_of(&HARDWARE, c)).any(|n| self.has_encoder(n))
            })
            .collect()
    }

    /// Encodes one tiny frame to prove the encoder starts (hardware encoders are listed without a GPU).
    pub fn encoder_works(&self, name: &str) -> bool {
        self.encoder_check(name).is_ok()
    }

    /// [`FfmpegInfo::encoder_works`] with ffmpeg's first error line (e.g. a driver too old for this ffmpeg's NVENC).
    pub fn encoder_check(&self, name: &str) -> std::result::Result<(), String> {
        self.check_depth(name, BitDepth::Eight)
    }

    fn check_depth(&self, name: &str, depth: BitDepth) -> std::result::Result<(), String> {
        let format = match depth {
            BitDepth::Eight => "yuv420p",
            BitDepth::Ten if name.starts_with("lib") => "yuv420p10le",
            BitDepth::Ten => "p010le",
        };
        let out = command(&self.path)
            .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "color=c=black:s=320x240:d=0.1", "-frames:v", "1", "-c:v", name])
            .args(["-pix_fmt", format, "-f", "null", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() {
            return Ok(());
        }
        let text = String::from_utf8_lossy(&out.stderr);
        // "[h264_nvenc @ 0x..] Driver does not support ..." -> the message after the context.
        let first = text.lines().map(|l| l.rsplit_once("] ").map_or(l, |(_, m)| m).trim()).find(|l| !l.is_empty());
        Err(first.unwrap_or("failed").to_string())
    }

    pub fn pick_encoder(&self, codec: Codec, choice: EncoderChoice) -> Option<String> {
        self.pick_encoder_why(codec, choice).0
    }

    /// The encoder and, when hardware was preferred but none worked, why (for the export's description).
    pub fn pick_encoder_why(&self, codec: Codec, choice: EncoderChoice) -> (Option<String>, Option<String>) {
        self.pick_depth(codec, choice, BitDepth::Eight)
    }

    /// With 10 bit every encoder has to prove it can (a libx265 may be built without).
    fn pick_depth(&self, codec: Codec, choice: EncoderChoice, depth: BitDepth) -> (Option<String>, Option<String>) {
        let soft = candidates_of(&SOFTWARE, codec)
            .into_iter()
            .find(|n| self.has_encoder(n) && (depth == BitDepth::Eight || self.check_depth(n, depth).is_ok()));
        let mut why = Vec::new();
        let mut hard = || {
            candidates_of(&HARDWARE, codec).into_iter().filter(|n| self.has_encoder(n)).find(|n| match self.check_depth(n, depth) {
                Ok(()) => true,
                Err(e) => {
                    why.push(format!("{n}: {e}"));
                    false
                }
            })
        };
        let pick = match choice {
            EncoderChoice::Auto => soft.or_else(&mut hard),
            EncoderChoice::PreferHardware => hard().or(soft),
        };
        let hardware = pick.is_some_and(|p| candidates_of(&HARDWARE, codec).contains(&p));
        let note = (choice == EncoderChoice::PreferHardware && !hardware && !why.is_empty())
            .then(|| format!("no graphics card encoder ({})", why.join("; ")));
        (pick.map(str::to_string), note)
    }
}

/// What to try for `codec`, best first (TMVS videoencoder.cpp:722-733): 10 bit is kept over the codec, H.264 has 8 only.
fn fallback_chain(codec: Codec, depth: BitDepth) -> Vec<(Codec, BitDepth)> {
    let codecs: &[Codec] = match codec {
        Codec::Av1 => &[Codec::Av1, Codec::Hevc],
        Codec::Hevc => &[Codec::Hevc],
        Codec::H264 => &[],
    };
    let ten = codecs.iter().filter(|_| depth == BitDepth::Ten).map(|&c| (c, BitDepth::Ten));
    ten.chain(codecs.iter().map(|&c| (c, BitDepth::Eight))).chain([(Codec::H264, BitDepth::Eight)]).collect()
}

fn parse_encoders(text: &str) -> Vec<String> {
    let mut seen_rule = false;
    let mut out = Vec::new();
    for line in text.lines() {
        if line.trim_start().starts_with("------") {
            seen_rule = true;
            continue;
        }
        if !seen_rule {
            continue;
        }
        let mut it = line.split_whitespace();
        if let (Some(flags), Some(name)) = (it.next(), it.next())
            && flags.len() == 6 && flags.starts_with('V') {
                out.push(name.to_string());
            }
    }
    out
}

/// TMVS' quality slider: gentler steps above 80 than below.
fn slider_step(q: u8, above: f64, below: f64) -> f64 {
    let d = 80.0 - f64::from(q.min(100));
    if q >= 80 { d * above } else { d * below }
}

/// Constant-quality value of the software encoders (x264/x265 CRF, SVT-AV1 CRF).
pub fn crf_for(quality: u8, codec: Codec) -> f64 {
    match codec {
        Codec::H264 => (20.5 + slider_step(quality, 0.15, 0.35)).clamp(0.0, 51.0),
        Codec::Hevc => (19.0 + slider_step(quality, 0.15, 0.35)).clamp(0.0, 51.0),
        Codec::Av1 => (33.0 + slider_step(quality, 0.33, 0.5)).clamp(1.0, 63.0),
    }
}

/// NVENC constant quality (CQ) from TMVS' measurements.
pub fn nvenc_cq_for(quality: u8) -> f64 {
    (24.5 + slider_step(quality, 1.0 / 6.0, 0.35)).clamp(1.0, 51.0)
}

/// Average bitrate (bit/s) for encoders without a constant-quality mode: 0.31 bit per pixel and
/// frame at quality 80 (H.264), 0.9 of it for HEVC/AV1.
pub fn bitrate_for(quality: u8, codec: Codec, width: u32, height: u32, fps: f64) -> u32 {
    let bpp = 0.31 * (-slider_step(quality, 0.02, 0.06)).exp() * if codec == Codec::H264 { 1.0 } else { 0.9 };
    let cap = if codec == Codec::H264 { 240e6 } else { 200e6 };
    (bpp * f64::from(width) * f64::from(height) * fps).clamp(2e6, cap) as u32
}

pub struct FfmpegPlan {
    pub encoder: String,
    pub input: OutputFormat,
    pub depth: BitDepth,
    pub args: Vec<String>,
    pub note: Option<String>,
}

const BT709_TAGS: &str = "setparams=range=tv:color_primaries=bt709:color_trc=bt709:colorspace=bt709";

/// Builds the ffmpeg arguments (without the program name). `audio_wav` adds the second input.
pub fn build_plan(s: &ExportSettings, encoder: &str, audio_wav: Option<&Path>) -> FfmpegPlan {
    let fps = s.fps.as_f64();
    let mut note = None;
    let mut depth = s.bit_depth;
    if depth == BitDepth::Ten && s.codec == Codec::H264 {
        depth = BitDepth::Eight;
        note = Some("H.264 stays 8 bit".to_string());
    }
    let input = OutputFormat::for_video(depth);
    let hardware = encoder.contains("nvenc") || encoder.contains("_qsv") || encoder.contains("_amf") || encoder.contains("videotoolbox");
    let mut a: Vec<String> = Vec::new();
    add(&mut a, &["-hide_banner", "-nostats", "-loglevel", "info", "-y"]);
    add(&mut a, &["-f", "rawvideo", "-pix_fmt", input.ffmpeg_name(), "-video_size", &format!("{}x{}", s.width, s.height)]);
    add(&mut a, &["-framerate", &format!("{}/{}", s.fps.num, s.fps.den), "-i", "-"]);
    if let Some(w) = audio_wav {
        add(&mut a, &["-i", &w.to_string_lossy()]);
        add(&mut a, &["-map", "0:v:0", "-map", "1:a:0"]);
    } else {
        add(&mut a, &["-map", "0:v:0", "-an"]);
    }
    let height = s.output_height();
    let filter = if height == s.height { BT709_TAGS.to_string() } else { format!("crop={}:{height}:0:{},{BT709_TAGS}", s.width, (s.height - height) / 2) };
    add(&mut a, &["-vf", &filter, "-c:v", encoder]);
    let p = |fast: &'static str, balanced: &'static str, best: &'static str| match s.preset {
        Preset::Fast => fast,
        Preset::Balanced => balanced,
        Preset::Best => best,
    };
    let cq = |a: &mut Vec<String>, flag: &str, v: f64| {
        a.push(flag.to_string());
        a.push(if encoder == "libsvtav1" { format!("{}", v.round() as i64) } else { format!("{v:.1}") });
    };
    let quality = match s.rate_control {
        RateControl::Quality(q) => Some(q),
        RateControl::Bitrate(_) => None,
    };
    let bitrate_args = |a: &mut Vec<String>, bps: u32| {
        for (k, v) in [("-b:v", bps), ("-maxrate", (f64::from(bps) * 1.5) as u32), ("-bufsize", bps * 2)] {
            a.push(k.to_string());
            a.push(v.to_string());
        }
    };
    match encoder {
        "libx264" => {
            a.extend(["-preset".into(), p("faster", "medium", "slow").into()]);
            match quality { Some(q) => cq(&mut a, "-crf", crf_for(q, s.codec)), None => rate(&mut a, &s.rate_control, &bitrate_args) }
        }
        "libx265" => {
            a.extend(["-preset".into(), p("veryfast", "fast", "slow").into(), "-x265-params".into(), "log-level=warning".into()]);
            match quality { Some(q) => cq(&mut a, "-crf", crf_for(q, s.codec)), None => rate(&mut a, &s.rate_control, &bitrate_args) }
        }
        "libsvtav1" => {
            a.extend(["-preset".into(), p("10", "7", "5").into()]);
            match quality { Some(q) => cq(&mut a, "-crf", crf_for(q, s.codec)), None => rate(&mut a, &s.rate_control, &bitrate_args) }
        }
        "libaom-av1" => {
            a.extend(["-cpu-used".into(), p("8", "6", "4").into(), "-row-mt".into(), "1".into()]);
            match quality {
                Some(q) => {
                    cq(&mut a, "-crf", crf_for(q, s.codec));
                    a.extend(["-b:v".into(), "0".into()]);
                }
                None => rate(&mut a, &s.rate_control, &bitrate_args),
            }
        }
        e if e.ends_with("_nvenc") => {
            a.extend(["-preset".into(), p("p4", "p5", "p7").into(), "-tune".into(), "hq".into(), "-spatial-aq".into(), "1".into()]);
            match quality {
                Some(q) => {
                    a.extend(["-rc".into(), "vbr".into()]);
                    cq(&mut a, "-cq", nvenc_cq_for(q));
                    let cap = 2 * bitrate_for(q, s.codec, s.width, height, fps);
                    a.extend(["-b:v".into(), "0".into(), "-maxrate".into(), cap.to_string(), "-bufsize".into(), (2 * cap).to_string()]);
                }
                None => rate(&mut a, &s.rate_control, &bitrate_args),
            }
        }
        _ => match s.rate_control {
            RateControl::Quality(q) => bitrate_args(&mut a, bitrate_for(q, s.codec, s.width, height, fps)),
            RateControl::Bitrate(b) => bitrate_args(&mut a, b),
        },
    }
    let gop = (fps * 2.0).round().max(1.0) as i64;
    // The raw input's own layout where the encoder takes it: no conversion pass inside ffmpeg.
    let pix = match (depth, hardware || encoder == "libx264") {
        (BitDepth::Eight, true) => "nv12",
        (BitDepth::Eight, false) => "yuv420p",
        (BitDepth::Ten, true) => "p010le",
        (BitDepth::Ten, false) => "yuv420p10le",
    };
    add(&mut a, &["-g", &gop.to_string(), "-pix_fmt", pix]);
    add(&mut a, &["-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv"]);
    if s.codec == Codec::Hevc {
        add(&mut a, &["-tag:v", "hvc1"]);
    }
    if audio_wav.is_some() {
        add(&mut a, &["-c:a", "aac", "-b:a", &format!("{}k", s.audio_bitrate_kbps)]);
    }
    for e in &s.ffmpeg_extra {
        a.push(e.clone());
    }
    add(&mut a, &["-movflags", "+faststart", "-f", "mp4", &s.output.to_string_lossy()]);
    FfmpegPlan { encoder: encoder.to_string(), input, depth, args: a, note }
}

fn add(a: &mut Vec<String>, items: &[&str]) {
    a.extend(items.iter().map(|x| (*x).to_string()));
}

fn rate(a: &mut Vec<String>, rc: &RateControl, bitrate_args: &dyn Fn(&mut Vec<String>, u32)) {
    if let RateControl::Bitrate(b) = rc {
        bitrate_args(a, *b);
    }
}

fn quote_for_log(a: &str) -> String {
    if a.contains(' ') { format!("\"{a}\"") } else { a.to_string() }
}

pub struct FfmpegEncoder {
    child: Child,
    stdin: Option<ChildStdin>,
    input: OutputFormat,
    frames: u64,
    output: PathBuf,
    log: PathBuf,
    wav: Option<PathBuf>,
    command_line: String,
    description: String,
}

impl FfmpegEncoder {
    pub fn open(s: &ExportSettings, info: &FfmpegInfo, audio: Option<AudioTrack>) -> Result<Self> {
        let mut fallback = None;
        let mut s = s;
        let (encoder, hardware_note) = match &s.encoder_name {
            Some(n) if info.has_encoder(n) => (n.clone(), None),
            Some(n) => return Err(VideoError::EncoderUnavailable(format!("{n} (ffmpeg {} does not list it)", info.version))),
            None => {
                let (mut pick, mut note) = (None, None);
                if s.codec_fallback && s.codec != Codec::H264 {
                    for (codec, depth) in fallback_chain(s.codec, s.bit_depth) {
                        (pick, note) = info.pick_depth(codec, s.encoder_choice, depth);
                        if pick.is_none() {
                            continue;
                        }
                        if (codec, depth) != (s.codec, s.bit_depth) {
                            let bits = |d| if d == BitDepth::Ten { "10 bit" } else { "8 bit" };
                            let changed = format!("no encoder for {:?} {}: {codec:?} {}", s.codec, bits(s.bit_depth), bits(depth));
                            note = Some(note.map_or(changed.clone(), |n| format!("{changed}; {n}")));
                            s = fallback.insert(ExportSettings { codec, bit_depth: depth, ..s.clone() });
                        }
                        break;
                    }
                } else {
                    (pick, note) = info.pick_encoder_why(s.codec, s.encoder_choice);
                }
                let pick = pick.ok_or_else(|| {
                    VideoError::EncoderUnavailable(format!("no encoder for {:?} in ffmpeg {}", s.codec, info.version))
                })?;
                (pick, note)
            }
        };
        if let Some(dir) = s.output.parent().filter(|d| !d.as_os_str().is_empty()) {
            fs::create_dir_all(dir)?;
        }
        let wav = match audio.as_ref().filter(|a| !a.samples.is_empty()) {
            Some(a) => {
                let p = with_suffix(&s.output, ".audio.tmp.wav");
                write_wav(&p, a, WavFormat::F32)?;
                Some(p)
            }
            None => None,
        };
        let mut plan = build_plan(s, &encoder, wav.as_deref());
        if let Some(n) = hardware_note {
            plan.note = Some(plan.note.map_or(n.clone(), |p| format!("{p}; {n}")));
        }
        let log = with_suffix(&s.output, ".ffmpeg.log");
        let log_file = File::create(&log)?;
        let command_line = std::iter::once(info.path.display().to_string())
            .chain(plan.args.iter().map(|a| quote_for_log(a)))
            .collect::<Vec<_>>()
            .join(" ");
        let mut child = command(&info.path)
            .args(&plan.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(log_file)
            .spawn()
            .map_err(|e| VideoError::FfmpegFailed { exit: None, log_tail: format!("cannot start {}: {e}", info.path.display()) })?;
        let stdin = child.stdin.take();
        let quality = match s.rate_control {
            RateControl::Quality(q) => format!("quality {q}"),
            RateControl::Bitrate(b) => format!("{:.1} Mbit/s", f64::from(b) / 1e6),
        };
        let description = format!(
            "MP4, {} ({}), {}x{} at {:.4} fps, {}{}{}, ffmpeg {}",
            plan.encoder,
            if plan.depth == BitDepth::Ten { "10 bit" } else { "8 bit" },
            s.width,
            s.output_height(),
            s.fps.as_f64(),
            quality,
            if wav.is_some() { format!(", AAC {} kbit/s", s.audio_bitrate_kbps) } else { ", no audio".into() },
            plan.note.map(|n| format!(" [{n}]")).unwrap_or_default(),
            info.version
        );
        Ok(Self { child, stdin, input: plan.input, frames: 0, output: s.output.clone(), log, wav, command_line, description })
    }

    pub fn command_line(&self) -> &str {
        &self.command_line
    }

    fn failure(&mut self, exit: Option<i32>) -> VideoError {
        VideoError::FfmpegFailed { exit, log_tail: log_tail(&self.log) }
    }

    fn cleanup_temp(&self) {
        if let Some(w) = &self.wav {
            let _ = fs::remove_file(w);
        }
    }
}

fn with_suffix(p: &Path, suffix: &str) -> PathBuf {
    let mut s = p.as_os_str().to_os_string();
    s.push(suffix);
    PathBuf::from(s)
}

/// The last lines of ffmpeg's log, for error messages.
fn log_tail(path: &Path) -> String {
    let Ok(mut f) = File::open(path) else { return String::new() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let _ = f.seek(SeekFrom::Start(len.saturating_sub(2000)));
    let mut text = String::new();
    let _ = f.read_to_string(&mut text);
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(6)..].join(" | ")
}

impl VideoEncoder for FfmpegEncoder {
    fn input_format(&self) -> OutputFormat {
        self.input
    }

    fn write_frame(&mut self, frame: &[u8]) -> Result<()> {
        let Some(stdin) = self.stdin.as_mut() else {
            return Err(VideoError::Encode("encoder already closed".into()));
        };
        if stdin.write_all(frame).is_err() {
            // The pipe broke: ffmpeg ended; its log says why.
            self.stdin = None;
            let exit = self.child.wait().ok().and_then(|s| s.code());
            return Err(self.failure(exit));
        }
        self.frames += 1;
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> Result<EncodeSummary> {
        drop(self.stdin.take());
        let status = self.child.wait()?;
        self.cleanup_temp();
        if !status.success() {
            return Err(self.failure(status.code()));
        }
        let _ = fs::remove_file(&self.log);
        Ok(EncodeSummary {
            frames: self.frames,
            bytes: fs::metadata(&self.output).map(|m| m.len()).unwrap_or(0),
            output: self.output.clone(),
            description: self.description.clone(),
            command: Some(self.command_line.clone()),
        })
    }

    fn abort(mut self: Box<Self>) {
        drop(self.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.cleanup_temp();
        let _ = fs::remove_file(&self.output);
        let _ = fs::remove_file(&self.log);
    }

    fn description(&self) -> String {
        self.description.clone()
    }
}

/// Muxes an audio file into a finished video-only MP4 without re-encoding the picture
/// (for flows where the sound is only known after the frames).
pub fn mux_audio(info: &FfmpegInfo, video: &Path, wav: &Path, out: &Path, audio_kbps: u32) -> Result<()> {
    let st = command(&info.path)
        .args(["-hide_banner", "-nostats", "-loglevel", "warning", "-y", "-i"])
        .arg(video)
        .arg("-i")
        .arg(wav)
        .args(["-map", "0:v:0", "-map", "1:a:0", "-c:v", "copy", "-c:a", "aac", "-b:a"])
        .arg(format!("{audio_kbps}k"))
        .args(["-movflags", "+faststart"])
        .arg(out)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()?;
    if st.status.success() {
        Ok(())
    } else {
        Err(VideoError::FfmpegFailed { exit: st.status.code(), log_tail: String::from_utf8_lossy(&st.stderr).trim().to_string() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crf_matches_tmvs_table() {
        assert!((crf_for(80, Codec::H264) - 20.5).abs() < 1e-9);
        assert!((crf_for(92, Codec::H264) - 18.7).abs() < 1e-9);
        assert!((crf_for(62, Codec::H264) - 26.8).abs() < 1e-9);
        assert!((crf_for(80, Codec::Hevc) - 19.0).abs() < 1e-9);
        assert!((crf_for(80, Codec::Av1) - 33.0).abs() < 1e-9);
        assert!((nvenc_cq_for(80) - 24.5).abs() < 1e-9);
    }

    #[test]
    fn bitrate_matches_tmvs_calibration() {
        // 1440p60 at quality 80: about 70 Mbit/s
        let b = bitrate_for(80, Codec::H264, 2560, 1440, 60.0);
        assert!((68e6..72e6).contains(&f64::from(b)), "{b}");
        assert!(bitrate_for(0, Codec::Hevc, 640, 360, 30.0) >= 2_000_000);
    }

    #[test]
    fn parses_encoder_list() {
        let text = "Encoders:\n V..... = Video\n ------\n V....D libx264              libx264 H.264\n A....D aac                  AAC\n V....D h264_nvenc           NVIDIA NVENC\n";
        assert_eq!(parse_encoders(text), vec!["libx264", "h264_nvenc"]);
    }

    fn settings() -> ExportSettings {
        ExportSettings { width: 1280, height: 720, output: PathBuf::from("out dir/x.mp4"), ..Default::default() }
    }

    fn has_pair(args: &[String], k: &str, v: &str) -> bool {
        args.windows(2).any(|w| w[0] == k && w[1] == v)
    }

    #[test]
    fn x264_command_line() {
        let p = build_plan(&settings(), "libx264", Some(Path::new("a.wav")));
        assert_eq!(p.input, OutputFormat::Nv12);
        assert!(has_pair(&p.args, "-crf", "20.5"));
        assert!(has_pair(&p.args, "-preset", "medium"));
        assert!(has_pair(&p.args, "-g", "120"));
        assert!(has_pair(&p.args, "-c:a", "aac"));
        assert!(has_pair(&p.args, "-pix_fmt", "nv12"));
        assert!(has_pair(&p.args, "-framerate", "60/1"));
        assert_eq!(p.args.last().unwrap(), "out dir/x.mp4");
        assert!(p.args.iter().position(|a| a == "-i").unwrap() < p.args.iter().position(|a| a == "-c:v").unwrap());
    }

    #[test]
    fn hevc_ten_bit_and_h264_downgrade() {
        let mut s = settings();
        s.codec = Codec::Hevc;
        s.bit_depth = BitDepth::Ten;
        let p = build_plan(&s, "libx265", None);
        assert_eq!(p.input, OutputFormat::P010);
        assert!(has_pair(&p.args, "-pix_fmt", "yuv420p10le"));
        assert!(has_pair(&p.args, "-tag:v", "hvc1"));
        assert!(p.args.iter().any(|a| a == "-an"));
        s.codec = Codec::H264;
        let p = build_plan(&s, "libx264", None);
        assert_eq!(p.input, OutputFormat::Nv12);
        assert!(p.note.is_some());
    }

    #[test]
    fn bitrate_mode_and_svtav1() {
        let mut s = settings();
        s.rate_control = RateControl::Bitrate(8_000_000);
        let p = build_plan(&s, "libx264", None);
        assert!(has_pair(&p.args, "-b:v", "8000000"));
        assert!(has_pair(&p.args, "-maxrate", "12000000"));
        assert!(!p.args.iter().any(|a| a == "-crf"));
        s.rate_control = RateControl::Quality(80);
        s.codec = Codec::Av1;
        let p = build_plan(&s, "libsvtav1", None);
        assert!(has_pair(&p.args, "-crf", "33"));
        assert!(has_pair(&p.args, "-preset", "7"));
    }

    #[test]
    fn nvenc_uses_cq() {
        let p = build_plan(&settings(), "h264_nvenc", None);
        assert!(has_pair(&p.args, "-cq", "24.5"));
        assert!(has_pair(&p.args, "-rc", "vbr"));
        assert!(has_pair(&p.args, "-pix_fmt", "nv12"));
        let mut s = settings();
        s.codec = Codec::Hevc;
        s.bit_depth = BitDepth::Ten;
        let p = build_plan(&s, "hevc_nvenc", None);
        assert!(has_pair(&p.args, "-pix_fmt", "p010le"));
        assert_eq!(p.input, OutputFormat::P010);
    }

    #[test]
    fn aspect_crops_before_the_tags() {
        let vf = |s: &ExportSettings| {
            let a = build_plan(s, "libx264", None).args;
            a[a.iter().position(|x| x == "-vf").unwrap() + 1].clone()
        };
        let mut s = settings();
        assert_eq!(vf(&s), BT709_TAGS);
        s.aspect = 2;
        assert_eq!(vf(&s), format!("crop=1280:536:0:92,{BT709_TAGS}"));
        s.height = 536;
        assert_eq!(vf(&s), BT709_TAGS);
    }

    #[test]
    fn fallback_keeps_ten_bit_over_the_codec() {
        use BitDepth::{Eight, Ten};
        use Codec::{Av1, H264, Hevc};
        assert_eq!(fallback_chain(Av1, Ten), [(Av1, Ten), (Hevc, Ten), (Av1, Eight), (Hevc, Eight), (H264, Eight)]);
        assert_eq!(fallback_chain(Av1, Eight), [(Av1, Eight), (Hevc, Eight), (H264, Eight)]);
        assert_eq!(fallback_chain(Hevc, Ten), [(Hevc, Ten), (Hevc, Eight), (H264, Eight)]);
        assert_eq!(fallback_chain(H264, Ten), [(H264, Eight)]);
    }

    /// Needs the ffmpeg of this machine: encoder lists without the codec, only when asked for.
    #[test]
    #[ignore]
    fn missing_codec_falls_back() {
        let mut info = FfmpegInfo::locate(None).unwrap();
        info.encoders = vec!["libx264".into()];
        let out = std::env::temp_dir().join(format!("tmf-video-fallback-{}.mp4", std::process::id()));
        let mut s = ExportSettings { width: 64, height: 48, codec: Codec::Hevc, bit_depth: BitDepth::Ten, aspect: 1, output: out, ..Default::default() };
        assert!(matches!(FfmpegEncoder::open(&s, &info, None), Err(VideoError::EncoderUnavailable(_))));
        s.codec_fallback = true;
        let mut e = Box::new(FfmpegEncoder::open(&s, &info, None).unwrap());
        assert_eq!(e.input_format(), OutputFormat::Nv12);
        e.write_frame(&vec![128; 64 * 48 * 3 / 2]).unwrap();
        let sum = e.finish().unwrap();
        assert!(sum.description.contains("libx264 (8 bit), 64x32") && sum.description.contains("no encoder for Hevc 10 bit: H264 8 bit"), "{}", sum.description);
        info.encoders.push("libx265".into());
        s.codec = Codec::Av1;
        let e = Box::new(FfmpegEncoder::open(&s, &info, None).unwrap());
        assert!(e.description().contains("libx265 (10 bit)") && e.description().contains("no encoder for Av1 10 bit: Hevc 10 bit"), "{}", e.description());
        e.abort();
        let _ = fs::remove_file(sum.output);
    }

    #[test]
    fn missing_ffmpeg_is_a_clear_error() {
        let r = FfmpegInfo::probe(Path::new("definitely-not-ffmpeg-xyz"));
        assert!(r.is_none());
        let e = VideoError::FfmpegMissing { searched: vec!["a".into(), "b".into()] };
        assert!(e.to_string().contains("PNG sequence"));
    }
}
