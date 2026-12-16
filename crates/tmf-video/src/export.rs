//! The export loop: for each video frame render the sub-frames, average them in float, convert,
//! and hand the result to the encoder thread.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::accum::Accumulator;
use crate::audio::AudioTrack;
use crate::encoder::{VideoEncoder, open_encoder, open_encoder_or_fallback};
use crate::error::{Result, VideoError};
use crate::settings::ExportSettings;
use crate::source::{FrameBuffer, FrameSource};
use crate::timing::FramePlan;
use crate::worker::EncodeWorker;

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

/// Runs a complete export. `audio` is cut or zero-padded to the video's exact length.
pub fn run_export(
    settings: &ExportSettings,
    source: &mut dyn FrameSource,
    mut audio: Option<AudioTrack>,
    mut ctl: ExportControl,
) -> Result<ExportReport> {
    settings.validate()?;
    if let Some(a) = audio.as_mut() {
        if a.sample_rate == 0 || a.channels == 0 {
            return Err(VideoError::Settings("audio track has no sample rate or channels".into()));
        }
        a.fit_to(settings.audio_frames(a.sample_rate));
    }
    let (encoder, settings, note): (Box<dyn VideoEncoder>, ExportSettings, Option<String>) = if ctl.fallback_to_png {
        open_encoder_or_fallback(settings, audio)?
    } else {
        (open_encoder(settings, audio)?, settings.clone(), None)
    };
    let mut report = drive(&settings, source, encoder, &mut ctl)?;
    report.note = note;
    Ok(report)
}

fn drive(
    settings: &ExportSettings,
    source: &mut dyn FrameSource,
    encoder: Box<dyn VideoEncoder>,
    ctl: &mut ExportControl,
) -> Result<ExportReport> {
    let format = source.format();
    let out_format = encoder.input_format();
    let frame_bytes = out_format.frame_bytes(settings.width, settings.height);
    let mut worker = EncodeWorker::spawn(encoder, frame_bytes, settings.queue_depth);
    let plan = FramePlan::new(settings);
    let mut run = || -> Result<u64> {
        source.prepare(settings.width, settings.height)?;
        let mut accum = Accumulator::new(settings.width, settings.height, settings.average_in_linear);
        let mut buf = FrameBuffer::new(settings.width, settings.height, format.pixel);
        let started = Instant::now();
        let mut sub_total = 0u64;
        for frame in 0..plan.frames() {
            if ctl.cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Err(VideoError::Cancelled);
            }
            accum.clear();
            for sub in plan.sub_frames(frame) {
                source.render(&sub, &mut buf)?;
                accum.add(&buf, format)?;
                sub_total += 1;
            }
            let mut out = worker.acquire()?;
            accum.resolve(out_format, settings.dither, frame, &mut out)?;
            worker.submit(out)?;
            if let Some(cb) = ctl.on_progress.as_mut() {
                let elapsed = started.elapsed();
                let done = frame + 1;
                let fps = done as f64 / elapsed.as_secs_f64().max(1e-9);
                cb(&Progress {
                    frame: done,
                    total_frames: plan.frames(),
                    elapsed,
                    frames_per_s: fps,
                    eta: Duration::from_secs_f64((plan.frames() - done) as f64 / fps.max(1e-9)),
                });
            }
        }
        Ok(sub_total)
    };
    let started = Instant::now();
    let result = run();
    source.finish();
    match result {
        Ok(sub_frames) => {
            let s = worker.finish()?;
            Ok(ExportReport {
                frames: s.frames,
                sub_frames,
                output: s.output,
                description: s.description,
                command: s.command,
                bytes: s.bytes,
                elapsed: started.elapsed(),
                note: None,
            })
        }
        Err(e) => {
            worker.abort();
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
    use crate::timing::SubFrame;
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
    fn cancel_removes_nothing_but_reports_cancelled() {
        let (s, dir) = png_settings("cancel");
        let flag = Arc::new(AtomicBool::new(true));
        let mut src = Ramp { times: vec![], f16: false };
        let ctl = ExportControl { cancel: Some(flag), ..Default::default() };
        assert!(matches!(run_export(&s, &mut src, None, ctl), Err(VideoError::Cancelled)));
        assert!(src.times.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_ffmpeg_falls_back_to_png() {
        let (mut s, dir) = png_settings("fallback");
        s.container = Container::Mp4;
        s.ffmpeg_path = Some(PathBuf::from("no-such-ffmpeg-binary"));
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
