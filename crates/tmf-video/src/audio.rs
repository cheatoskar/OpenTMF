//! Audio handed to the encoders, and WAV output.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

use crate::error::Result;

/// Interleaved f32 PCM, e.g. from `tmf_audio::OfflineEngine::render_timeline`.
#[derive(Clone, Debug, Default)]
pub struct AudioTrack {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples: Vec<f32>,
}

impl AudioTrack {
    pub fn stereo(sample_rate: u32, samples: Vec<f32>) -> Self {
        Self { sample_rate, channels: 2, samples }
    }

    pub fn frames(&self) -> usize {
        self.samples.len() / usize::from(self.channels.max(1))
    }

    pub fn duration_s(&self) -> f64 {
        self.frames() as f64 / f64::from(self.sample_rate.max(1))
    }

    /// Cuts or zero-pads to exactly `frames` sample frames, so audio and video end together.
    pub fn fit_to(&mut self, frames: u64) {
        self.samples.resize(frames as usize * usize::from(self.channels.max(1)), 0.0);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WavFormat {
    I16,
    F32,
}

pub fn write_wav(path: &Path, track: &AudioTrack, format: WavFormat) -> Result<()> {
    let mut f = BufWriter::new(File::create(path)?);
    write_wav_to(&mut f, track, format)?;
    f.flush()?;
    Ok(())
}

pub fn write_wav_to(w: &mut impl Write, track: &AudioTrack, format: WavFormat) -> std::io::Result<()> {
    let (tag, bits): (u16, u16) = match format {
        WavFormat::I16 => (1, 16),
        WavFormat::F32 => (3, 32),
    };
    let ch = track.channels.max(1);
    let block = ch * bits / 8;
    let data_len = (track.samples.len() * usize::from(bits / 8)) as u32;
    w.write_all(b"RIFF")?;
    w.write_all(&(36 + data_len).to_le_bytes())?;
    w.write_all(b"WAVEfmt ")?;
    w.write_all(&16u32.to_le_bytes())?;
    w.write_all(&tag.to_le_bytes())?;
    w.write_all(&ch.to_le_bytes())?;
    w.write_all(&track.sample_rate.to_le_bytes())?;
    w.write_all(&(track.sample_rate * u32::from(block)).to_le_bytes())?;
    w.write_all(&block.to_le_bytes())?;
    w.write_all(&bits.to_le_bytes())?;
    w.write_all(b"data")?;
    w.write_all(&data_len.to_le_bytes())?;
    let mut buf = Vec::with_capacity(1 << 16);
    for chunk in track.samples.chunks(16384) {
        buf.clear();
        for &s in chunk {
            match format {
                WavFormat::I16 => buf.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes()),
                WavFormat::F32 => buf.extend_from_slice(&s.to_le_bytes()),
            }
        }
        w.write_all(&buf)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_header_and_length() {
        let t = AudioTrack::stereo(48000, vec![0.5, -0.5, 1.0, -1.0]);
        let mut v = Vec::new();
        write_wav_to(&mut v, &t, WavFormat::I16).unwrap();
        assert_eq!(&v[0..4], b"RIFF");
        assert_eq!(v.len(), 44 + 8);
        assert_eq!(u32::from_le_bytes(v[24..28].try_into().unwrap()), 48000);
        assert_eq!(i16::from_le_bytes(v[44..46].try_into().unwrap()), 16384);
        assert_eq!(i16::from_le_bytes(v[50..52].try_into().unwrap()), -32767);
        let mut f = Vec::new();
        write_wav_to(&mut f, &t, WavFormat::F32).unwrap();
        assert_eq!(f.len(), 44 + 16);
        assert_eq!(u16::from_le_bytes(f[20..22].try_into().unwrap()), 3);
    }

    #[test]
    fn fit_pads_and_cuts() {
        let mut t = AudioTrack::stereo(100, vec![1.0; 20]);
        t.fit_to(15);
        assert_eq!(t.frames(), 15);
        assert_eq!(t.samples[20], 0.0);
        t.fit_to(4);
        assert_eq!(t.samples.len(), 8);
    }
}
