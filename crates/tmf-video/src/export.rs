//! The export loop: for each video frame render the sub-frames, average them in float, convert,
//! and hand the result to the encoder thread.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::accum::{Accumulator, OutputFormat};
use crate::audio::AudioTrack;
use crate::encoder::{VideoEncoder, open_encoder, open_encoder_or_fallback};
use crate::error::{Result, VideoError};
use crate::settings::ExportSettings;
use crate::source::{ConvertSpec, FrameBuffer, FrameSource};
use crate::timing::{FramePlan, SubFrame};
use crate::worker::EncodeWorker;

/// Converted frames a source may have queued on the GPU before the export waits for the oldest: the CPU
/// records frame n + 1 while the GPU renders frame n and the readback of n - 1 completes.
const FRAMES_IN_FLIGHT: usize = 2;

#[derive(Clone, Copy, Debug)]
pub struct Progress {
    pub frame: u64,
    pub total_frames: u64,
    pub elapsed: Duration,
    /// Finished video frames per second so far.
    pub frames_per_s: f64,
    pub eta: Duration,
}

pub type ProgressFn = Box<dyn FnMut(&Progress) + Send>;

#[derive(Default)]
pub struct ExportControl {
    /// Set from another thread to stop after the current frame (the partial output is removed).
    pub cancel: Option<Arc<AtomicBool>>,
    pub on_progress: Option<ProgressFn>,
    /// MP4 requested but no ffmpeg: write a PNG sequence + WAV instead of failing.
    pub fallback_to_png: bool,
}

#[derive(Clone, Debug)]
pub struct ExportReport {
    pub frames: u64,
    pub sub_frames: u64,
    pub output: PathBuf,
    pub description: String,
    pub command: Option<String>,
    pub bytes: u64,
    pub elapsed: Duration,
    pub note: Option<String>,
}

/// A running export that is driven from outside, one video frame at a time, so that a window keeps answering meanwhile.
/// Dropped before [`Export::finish`] it stops and removes what it has written.
pub struct Export {
    settings: ExportSettings,
    worker: EncodeWorker,
    out_format: OutputFormat,
    plan: FramePlan,
    note: Option<String>,
    opened: Instant,
    started: Option<Instant>,
    /// The source averages and converts itself.
    converted: bool,
    next: u64,
    done: u64,
    sub_frames: u64,
    subs: Vec<SubFrame>,
    cpu: Option<(Accumulator, FrameBuffer)>,
}

impl Export {
    /// Opens the encoder; that tries out the graphics card's encoders and can take a second. `audio` is cut or
    /// zero-padded to the video's exact length.
    pub fn open(settings: &ExportSettings, mut audio: Option<AudioTrack>, fallback_to_png: bool) -> Result<Export> {
        settings.validate()?;
        if let Some(a) = audio.as_mut() {
            if a.sample_rate == 0 || a.channels == 0 {
                return Err(VideoError::Settings("audio track has no sample rate or channels".into()));
            }
            a.fit_to(settings.audio_frames(a.sample_rate));
        }
        let (encoder, settings, note): (Box<dyn VideoEncoder>, ExportSettings, Option<String>) = if fallback_to_png {
            open_encoder_or_fallback(settings, audio)?
        } else {
            (open_encoder(settings, audio)?, settings.clone(), None)
        };
        let out_format = encoder.input_format();
        let frame_bytes = out_format.frame_bytes(settings.width, settings.height);
        let worker = EncodeWorker::spawn(encoder, frame_bytes, settings.queue_depth);
        Ok(Export {
            plan: FramePlan::new(&settings),
            settings,
            worker,
            out_format,
            note,
            opened: Instant::now(),
            started: None,
            converted: false,
            next: 0,
            done: 0,
            sub_frames: 0,
            subs: Vec::new(),
            cpu: None,
        })
    }

    pub fn settings(&self) -> &ExportSettings {
        &self.settings
    }

    pub fn progress(&self) -> Progress {
        let total = self.plan.frames();
        let elapsed = self.started.map_or(Duration::ZERO, |s| s.elapsed());
        let fps = self.done as f64 / elapsed.as_secs_f64().max(1e-9);
        Progress {
            frame: self.done,
            total_frames: total,
            elapsed,
            frames_per_s: fps,
            eta: Duration::from_secs_f64((total - self.done) as f64 / fps.max(1e-9)),
        }
    }

    fn start(&mut self, source: &mut dyn FrameSource) -> Result<()> {
        let s = &self.settings;
        source.prepare(s.width, s.height)?;
        self.started = Some(Instant::now());
        let spec = ConvertSpec {
            width: s.width,
            height: s.height,
            format: self.out_format,
            dither: s.dither,
            average_in_linear: s.average_in_linear,
        };
        self.converted = s.source_converts && source.begin_converted(&spec)?;
        if !self.converted {
            self.cpu = Some((Accumulator::new(s.width, s.height, s.average_in_linear), FrameBuffer::new(s.width, s.height, source.format().pixel)));
        }
        Ok(())
    }

    fn receive(&mut self, source: &mut dyn FrameSource) -> Result<()> {
        let mut out = self.worker.acquire()?;
        let n = source.receive_frame(&mut out)?;
        if n != self.done {
            return Err(VideoError::Source(format!("frame {n} arrived, {} expected", self.done)));
        }
        self.worker.submit(out)?;
        self.done += 1;
        Ok(())
    }

    /// Renders the next video frame, or fetches one the source still works on. `false`: the encoder has them all.
    pub fn step(&mut self, source: &mut dyn FrameSource) -> Result<bool> {
        if self.started.is_none() {
            self.start(source)?;
        }
        let frame = self.next;
        if frame >= self.plan.frames() {
            if self.converted && source.frames_in_flight() > 0 {
                self.receive(source)?;
                return Ok(true);
            }
            return Ok(false);
        }
        self.next += 1;
        self.subs.clear();
        self.subs.extend(self.plan.sub_frames(frame));
        self.sub_frames += self.subs.len() as u64;
        let Some((accum, buf)) = self.cpu.as_mut() else {
            source.submit_frame(frame, &self.subs)?;
            while source.frames_in_flight() > FRAMES_IN_FLIGHT {
                self.receive(source)?;
            }
            return Ok(true);
        };
        accum.clear();
        let format = source.format();
        for sub in &self.subs {
            source.render(sub, buf)?;
            accum.add(buf, format)?;
        }
        let mut out = self.worker.acquire()?;
        accum.resolve(self.out_format, self.settings.dither, frame, &mut out)?;
        self.worker.submit(out)?;
        self.done += 1;
        Ok(true)
    }

    /// Waits for the encoder and closes the file (with sound: joins picture and sound).
    pub fn finish(self) -> Result<ExportReport> {
        let s = self.worker.finish()?;
        let description = if self.converted { format!("{}, averaged and converted on the GPU", s.description) } else { s.description };
        Ok(ExportReport {
            frames: s.frames,
            sub_frames: self.sub_frames,
            output: s.output,
            description,
            command: s.command,
            bytes: s.bytes,
            elapsed: self.opened.elapsed(),
            note: self.note,
        })
    }

    /// Stops and removes what was written.
    pub fn abort(self) {
        self.worker.abort();
    }
}

/// Runs a complete export. `audio` is cut or zero-padded to the video's exact length.
pub fn run_export(settings: &ExportSettings, source: &mut dyn FrameSource, audio: Option<AudioTrack>, mut ctl: ExportControl) -> Result<ExportReport> {
    let mut export = Export::open(settings, audio, ctl.fallback_to_png)?;
    let mut run = || -> Result<()> {
        loop {
            if ctl.cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Err(VideoError::Cancelled);
            }
            let before = export.done;
            if !export.step(source)? {
                return Ok(());
            }
            if let Some(cb) = ctl.on_progress.as_mut().filter(|_| export.done > before) {
                cb(&export.progress());
            }
        }
    };
    let result = run();
    source.finish();
    match result {
        Ok(()) => export.finish(),
        Err(e) => {
            export.abort();
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::half::f32_to_f16;
    use crate::settings::{Container, MotionBlur, Rational, ShutterPhase};
    use crate::source::{Encoding, FrameFormat, PixelFormat};
    use std::fs;

    /// Brightness encodes the sample time so the average is checkable.
    struct Ramp {
        times: Vec<f64>,
        f16: bool,
    }

    impl FrameSource for Ramp {
        fn format(&self) -> FrameFormat {
            if self.f16 {
                FrameFormat { pixel: PixelFormat::Rgba16F, encoding: Encoding::Srgb }
            } else {
                FrameFormat { pixel: PixelFormat::Rgba8, encoding: Encoding::Srgb }
            }
        }
        fn render(&mut self, sub: &SubFrame, out: &mut FrameBuffer) -> Result<()> {
            self.times.push(sub.time_s);
            let v = (sub.time_s / 4.0).clamp(0.0, 1.0);
            if self.f16 {
                let h = f32_to_f16(v as f32).to_le_bytes();
                for p in out.data.chunks_exact_mut(8) {
                    p[..2].copy_from_slice(&h);
                    p[2..4].copy_from_slice(&h);
                    p[4..6].copy_from_slice(&h);
                    p[6..8].copy_from_slice(&f32_to_f16(1.0).to_le_bytes());
                }
            } else {
                let b = (v * 255.0).round() as u8;
                for p in out.data.chunks_exact_mut(4) {
                    p.copy_from_slice(&[b, b, b, 255]);
                }
            }
            Ok(())
        }
    }

    fn png_settings(name: &str) -> (ExportSettings, PathBuf) {
        let dir = std::env::temp_dir().join(format!("tmf-video-export-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let s = ExportSettings {
            width: 16,
            height: 16,
            fps: Rational::new(10, 1),
            duration_s: 0.5,
            start_s: 1.0,
            container: Container::PngSequence,
            output: dir.clone(),
            ..Default::default()
        };
        (s, dir)
    }

    fn red_of(path: PathBuf) -> u8 {
        let d = png::Decoder::new(std::io::BufReader::new(fs::File::open(path).unwrap()));
        let mut r = d.read_info().unwrap();
        let mut b = vec![0; r.output_buffer_size().unwrap()];
        r.next_frame(&mut b).unwrap();
        b[0]
    }

    #[test]
    fn exports_png_sequence_with_audio_and_exact_times() {
        let (s, dir) = png_settings("seq");
        let mut src = Ramp { times: vec![], f16: false };
        let audio = AudioTrack::stereo(48000, vec![0.1; 2 * 48000]);
        let r = run_export(&s, &mut src, Some(audio), ExportControl::default()).unwrap();
        assert_eq!(r.frames, 5);
        assert_eq!(src.times.len(), 5);
        for (i, t) in src.times.iter().enumerate() {
            assert!((t - (1.0 + i as f64 * 0.1)).abs() < 1e-12);
        }
        // 5 frames at 10 fps = 0.5 s of audio
        let wav = fs::read(dir.join("audio.wav")).unwrap();
        assert_eq!(wav.len(), 44 + 24000 * 2 * 2);
        // frame 2 shows t = 1.2 s -> 0.3 * 255 = 77
        assert_eq!(red_of(dir.join("frame_000003.png")), 77);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn motion_blur_averages_the_shutter_interval() {
        let (mut s, dir) = png_settings("blur");
        s.duration_s = 0.1;
        s.start_s = 0.0;
        s.motion_blur = Some(MotionBlur { subframes: 4, shutter_angle_deg: 360.0, phase: ShutterPhase::Forward });
        s.dither = false;
        let mut src = Ramp { times: vec![], f16: true };
        let r = run_export(&s, &mut src, None, ExportControl::default()).unwrap();
        assert_eq!((r.frames, r.sub_frames), (1, 4));
        // times 0, 0.025, 0.05, 0.075 -> mean 0.0375 -> /4 = 0.009375 (display value)
        let expect = (0.009375f32 * 255.0).round() as u8;
        assert_eq!(red_of(dir.join("frame_000001.png")), expect);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_cancelled_export_leaves_nothing() {
        let (s, dir) = png_settings("cancel");
        let flag = Arc::new(AtomicBool::new(true));
        let mut src = Ramp { times: vec![], f16: false };
        let ctl = ExportControl { cancel: Some(flag), ..Default::default() };
        assert!(matches!(run_export(&s, &mut src, None, ctl), Err(VideoError::Cancelled)));
        assert!(src.times.is_empty() && !dir.exists());
    }

    #[test]
    fn an_export_dropped_halfway_leaves_nothing() {
        let (s, dir) = png_settings("dropped");
        let mut src = Ramp { times: vec![], f16: false };
        let mut e = Export::open(&s, Some(AudioTrack::stereo(48000, vec![0.1; 960])), false).unwrap();
        for _ in 0..3 {
            assert!(e.step(&mut src).unwrap());
        }
        assert_eq!((e.progress().frame, e.progress().total_frames), (3, 5));
        assert!(dir.join("audio.wav").is_file());
        drop(e);
        assert!(!dir.exists());
    }

    #[test]
    fn an_aborted_export_keeps_foreign_files() {
        let (s, dir) = png_settings("foreign");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("notes.txt"), "x").unwrap();
        let mut src = Ramp { times: vec![], f16: false };
        let mut e = Export::open(&s, None, false).unwrap();
        e.step(&mut src).unwrap();
        e.abort();
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn step_by_step_gives_the_same_files() {
        let (s, dir) = png_settings("steps");
        let mut src = Ramp { times: vec![], f16: true };
        let mut e = Export::open(&s, None, false).unwrap();
        while e.step(&mut src).unwrap() {}
        assert_eq!(e.finish().unwrap().frames, 5);
        let read = |d: &PathBuf| (1..=5).map(|n| fs::read(d.join(format!("frame_{n:06}.png"))).unwrap()).collect::<Vec<_>>();
        let steps = read(&dir);
        let (s, whole) = png_settings("whole");
        run_export(&s, &mut Ramp { times: vec![], f16: true }, None, ExportControl::default()).unwrap();
        assert_eq!(steps, read(&whole));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&whole);
    }

    #[test]
    fn missing_ffmpeg_falls_back_to_png() {
        let (mut s, dir) = png_settings("fallback");
        s.container = Container::Mp4;
        s.ffmpeg_path = Some(PathBuf::from("no-such-ffmpeg-binary"));
        // Graphics card encoders refuse pictures this small.
        s.encoder_choice = crate::EncoderChoice::Auto;
        s.output = dir.with_extension("mp4");
        let mut src = Ramp { times: vec![], f16: false };
        let ctl = ExportControl { fallback_to_png: true, ..Default::default() };
        let r = run_export(&s, &mut src, None, ctl);
        // On a machine with ffmpeg on PATH the locator still finds it; both outcomes are valid.
        let r = r.unwrap();
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(dir.with_extension("mp4"));
        assert_eq!(r.frames, 5);
    }
}
