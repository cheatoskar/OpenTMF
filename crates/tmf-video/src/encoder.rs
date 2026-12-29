//! Encoder backends behind one trait, and the PNG sequence + WAV fallback.

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use crate::accum::OutputFormat;
use crate::audio::{AudioTrack, WavFormat, write_wav};
use crate::error::{Result, VideoError};
use crate::ffmpeg::{FfmpegEncoder, FfmpegInfo};
use crate::settings::{BitDepth, Container, ExportSettings};

#[derive(Clone, Debug, Default)]
pub struct EncodeSummary {
    pub frames: u64,
    pub output: PathBuf,
    pub description: String,
    /// The ffmpeg command line, for logs and bug reports.
    pub command: Option<String>,
    pub bytes: u64,
}

/// Runs on the encoder thread; receives frames in presentation order.
pub trait VideoEncoder: Send {
    /// Pixel layout of the frames passed to `write_frame`.
    fn input_format(&self) -> OutputFormat;
    fn write_frame(&mut self, frame: &[u8]) -> Result<()>;
    /// Flushes and closes the output (muxes audio).
    fn finish(self: Box<Self>) -> Result<EncodeSummary>;
    /// Drops the partial output.
    fn abort(self: Box<Self>);
    fn description(&self) -> String;
}

/// Opens the backend for `settings.container`. MP4 needs ffmpeg and fails with
/// `FfmpegMissing` otherwise; callers may then offer `Container::PngSequence`.
pub fn open_encoder(settings: &ExportSettings, audio: Option<AudioTrack>) -> Result<Box<dyn VideoEncoder>> {
    settings.validate()?;
    match settings.container {
        Container::PngSequence => Ok(Box::new(PngSequenceEncoder::open(settings, audio)?)),
        Container::Mp4 => {
            let info = FfmpegInfo::locate(settings.ffmpeg_path.as_deref())?;
            Ok(Box::new(FfmpegEncoder::open(settings, &info, audio)?))
        }
    }
}

/// Like `open_encoder`, but a missing ffmpeg falls back to a PNG sequence next to the wanted file.
/// Returns the settings actually used and a note for the user when it fell back.
pub fn open_encoder_or_fallback(
    settings: &ExportSettings,
    audio: Option<AudioTrack>,
) -> Result<(Box<dyn VideoEncoder>, ExportSettings, Option<String>)> {
    match open_encoder(settings, audio.clone()) {
        Err(e @ VideoError::FfmpegMissing { .. }) if settings.container == Container::Mp4 => {
            let mut s = settings.clone();
            s.container = Container::PngSequence;
            s.output = settings.output.with_extension("");
            let enc = open_encoder(&s, audio)?;
            Ok((enc, s, Some(format!("{e}; wrote a PNG sequence instead"))))
        }
        Err(e) => Err(e),
        Ok(enc) => Ok((enc, settings.clone(), None)),
    }
}

pub struct PngSequenceEncoder {
    dir: PathBuf,
    width: u32,
    /// Rows written; `skip` bytes of each frame are cropped at the top.
    height: u32,
    skip: usize,
    format: OutputFormat,
    next: u64,
    /// Pictures begun: one more than `next` after a failure.
    begun: u64,
    bytes: u64,
    sound: bool,
}

impl PngSequenceEncoder {
    pub fn open(settings: &ExportSettings, audio: Option<AudioTrack>) -> Result<Self> {
        let dir = settings.output.clone();
        fs::create_dir_all(&dir)?;
        let audio = audio.filter(|a| !a.samples.is_empty());
        let sound = audio.is_some();
        if let Some(a) = &audio {
            write_wav(&dir.join("audio.wav"), a, WavFormat::I16)?;
        }
        let format = match settings.bit_depth {
            BitDepth::Eight => OutputFormat::Rgb8,
            BitDepth::Ten => OutputFormat::Rgb16,
        };
        let height = settings.output_height();
        let skip = format.frame_bytes(settings.width, (settings.height - height) / 2);
        Ok(Self { dir, width: settings.width, height, skip, format, next: 0, begun: 0, bytes: 0, sound })
    }

    pub fn frame_path(dir: &Path, index: u64) -> PathBuf {
        dir.join(format!("frame_{:06}.png", index + 1))
    }
}

impl VideoEncoder for PngSequenceEncoder {
    fn input_format(&self) -> OutputFormat {
        self.format
    }

    fn write_frame(&mut self, frame: &[u8]) -> Result<()> {
        let frame = &frame[self.skip..self.skip + self.format.frame_bytes(self.width, self.height)];
        let path = Self::frame_path(&self.dir, self.next);
        let file = File::create(&path)?;
        self.begun = self.next + 1;
        write_png(file, (self.width, self.height), self.format, frame)?;
        self.bytes += fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        self.next += 1;
        Ok(())
    }

    fn finish(self: Box<Self>) -> Result<EncodeSummary> {
        Ok(EncodeSummary {
            frames: self.next,
            output: self.dir.clone(),
            description: self.description(),
            command: None,
            bytes: self.bytes,
        })
    }

    fn abort(self: Box<Self>) {
        for i in 0..self.begun {
            let _ = fs::remove_file(Self::frame_path(&self.dir, i));
        }
        if self.sound {
            let _ = fs::remove_file(self.dir.join("audio.wav"));
        }
        // Stays when something else lies in it.
        let _ = fs::remove_dir(&self.dir);
    }

    fn description(&self) -> String {
        let depth = if self.format == OutputFormat::Rgb16 { 16 } else { 8 };
        format!("PNG sequence ({depth} bit) + audio.wav in {}", self.dir.display())
    }
}

/// Ends the picture and empties the buffer itself: dropping them would hide what fails there.
fn write_png(out: impl Write, (width, height): (u32, u32), format: OutputFormat, frame: &[u8]) -> Result<()> {
    let failed = |e: png::EncodingError| VideoError::Encode(e.to_string());
    let mut out = BufWriter::new(out);
    let mut enc = png::Encoder::new(&mut out, width, height);
    enc.set_color(png::ColorType::Rgb);
    enc.set_compression(png::Compression::Fast);
    // PNG stores 16 bit big endian
    let mut be = Vec::new();
    let data = if format == OutputFormat::Rgb16 {
        enc.set_depth(png::BitDepth::Sixteen);
        be.extend(frame.chunks_exact(2).flat_map(|p| [p[1], p[0]]));
        &be[..]
    } else {
        enc.set_depth(png::BitDepth::Eight);
        frame
    };
    let mut w = enc.write_header().map_err(failed)?;
    w.write_image_data(data).map_err(failed)?;
    w.finish().map_err(failed)?;
    out.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A disk with `0` bytes left.
    struct Full(usize);

    impl Write for Full {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            let n = b.len().min(self.0);
            self.0 -= n;
            if n == 0 { Err(std::io::ErrorKind::StorageFull.into()) } else { Ok(n) }
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_full_disk_is_noticed_up_to_the_last_byte() {
        let frame = [7; 16 * 16 * 3];
        let mut whole = Vec::new();
        write_png(&mut whole, (16, 16), OutputFormat::Rgb8, &frame).unwrap();
        for room in [0, 20, whole.len() - 1] {
            assert!(write_png(Full(room), (16, 16), OutputFormat::Rgb8, &frame).is_err(), "{room}");
        }
        write_png(Full(whole.len()), (16, 16), OutputFormat::Rgb8, &frame).unwrap();
    }

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tmf-video-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn png_sequence_writes_frames_and_audio() {
        let dir = temp_dir("png");
        let s = ExportSettings { width: 16, height: 16, container: Container::PngSequence, output: dir.clone(), ..Default::default() };
        let audio = AudioTrack::stereo(48000, vec![0.25; 480]);
        let mut enc = Box::new(PngSequenceEncoder::open(&s, Some(audio)).unwrap());
        let frame: Vec<u8> = (0..16 * 16 * 3).map(|i| (i % 256) as u8).collect();
        enc.write_frame(&frame).unwrap();
        enc.write_frame(&frame).unwrap();
        let sum = enc.finish().unwrap();
        assert_eq!(sum.frames, 2);
        assert!(dir.join("audio.wav").exists());
        let decoder = png::Decoder::new(std::io::BufReader::new(File::open(dir.join("frame_000002.png")).unwrap()));
        let mut reader = decoder.read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut buf).unwrap();
        assert_eq!(buf, frame);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn png_leaves_out_the_cropped_rows() {
        let dir = temp_dir("pngcrop");
        let s = ExportSettings { width: 64, height: 48, aspect: 1, container: Container::PngSequence, output: dir.clone(), ..Default::default() };
        let mut enc = Box::new(PngSequenceEncoder::open(&s, None).unwrap());
        let frame: Vec<u8> = (0..48u8).flat_map(|y| [y; 64 * 3]).collect();
        enc.write_frame(&frame).unwrap();
        enc.finish().unwrap();
        let decoder = png::Decoder::new(std::io::BufReader::new(File::open(dir.join("frame_000001.png")).unwrap()));
        let mut reader = decoder.read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut buf).unwrap();
        assert_eq!((buf.len(), buf[0], buf[buf.len() - 1]), (64 * 32 * 3, 8, 39));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn png_16_bit_is_big_endian_on_disk() {
        let dir = temp_dir("png16");
        let s = ExportSettings {
            width: 16,
            height: 16,
            container: Container::PngSequence,
            bit_depth: BitDepth::Ten,
            output: dir.clone(),
            ..Default::default()
        };
        let mut enc = Box::new(PngSequenceEncoder::open(&s, None).unwrap());
        let mut frame = vec![0u8; 16 * 16 * 6];
        for p in frame.chunks_exact_mut(2) {
            p.copy_from_slice(&0x1234u16.to_le_bytes());
        }
        enc.write_frame(&frame).unwrap();
        enc.finish().unwrap();
        let decoder = png::Decoder::new(std::io::BufReader::new(File::open(dir.join("frame_000001.png")).unwrap()));
        let mut reader = decoder.read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut buf).unwrap();
        assert_eq!(&buf[..2], &[0x12, 0x34]);
        let _ = fs::remove_dir_all(&dir);
    }
}
