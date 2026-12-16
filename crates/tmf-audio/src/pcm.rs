//! Decoded audio: WAV (PCM 8/16 bit) and OGG Vorbis to stereo f32.

use std::io::Cursor;

/// Stereo frames (mono is duplicated) with their sample rate.
#[derive(Clone, Debug, Default)]
pub struct Pcm {
    pub rate: u32,
    pub frames: Vec<[f32; 2]>,
}

impl Pcm {
    pub fn duration_s(&self) -> f32 {
        if self.rate == 0 {
            0.0
        } else {
            self.frames.len() as f32 / self.rate as f32
        }
    }

    /// Both channels carry the same mono mix. The original plays vehicle sounds as 3D sources,
    /// which are mono; the stereo engine files of the Stadium-type cars lean left (up to 2.4 dB,
    /// correlation 0.3 to 0.5). The mix keeps the loudness of the stereo original.
    pub fn centered(mut self) -> Pcm {
        let (mut stereo, mut mono) = (0.0f64, 0.0f64);
        for f in &self.frames {
            let m = f64::from(f[0] + f[1]) * 0.5;
            stereo += f64::from(f[0] * f[0] + f[1] * f[1]) * 0.5;
            mono += m * m;
        }
        let gain = if mono > 1e-12 { (stereo / mono).sqrt().min(1.5) as f32 } else { 1.0 };
        for f in &mut self.frames {
            let m = (f[0] + f[1]) * 0.5 * gain;
            *f = [m, m];
        }
        self
    }

    /// Seamless loop: the last `fade` frames are blended into the start and cut off. The engine
    /// samples do not end on zero crossings and would click at the loop point otherwise.
    pub fn into_loop(mut self, fade: usize) -> Pcm {
        let n = self.frames.len();
        let fade = fade.min(n / 4);
        if fade == 0 {
            return self;
        }
        let body = n - fade;
        for i in 0..fade {
            let t = (i as f32 + 0.5) / fade as f32;
            let head = self.frames[i];
            let tail = self.frames[body + i];
            self.frames[i] = [
                tail[0] * (1.0 - t) + head[0] * t,
                tail[1] * (1.0 - t) + head[1] * t,
            ];
        }
        self.frames.truncate(body);
        self
    }
}

fn s16(b: &[u8]) -> f32 {
    f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0
}

/// WAV (RIFF, PCM 8 or 16 bit, 1 or 2 channels).
pub fn parse_wav(bytes: &[u8]) -> Result<Pcm, String> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a WAV file".into());
    }
    let (mut channels, mut rate, mut bits, mut format) = (0u16, 0u32, 0u16, 0u16);
    let mut data: Option<&[u8]> = None;
    let mut pos = 12;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let start = pos + 8;
        let end = (start + size).min(bytes.len());
        match id {
            b"fmt " if end - start >= 16 => {
                let f = &bytes[start..end];
                format = u16::from_le_bytes([f[0], f[1]]);
                channels = u16::from_le_bytes([f[2], f[3]]);
                rate = u32::from_le_bytes([f[4], f[5], f[6], f[7]]);
                bits = u16::from_le_bytes([f[14], f[15]]);
            }
            b"data" => data = Some(&bytes[start..end]),
            _ => {}
        }
        pos = start + size + (size & 1);
    }
    if format != 1 {
        return Err(format!("WAV format {format} unsupported (PCM only)"));
    }
    let data = data.ok_or("WAV without data chunk")?;
    let frames: Vec<[f32; 2]> = match (channels, bits) {
        (1, 16) => data.as_chunks::<2>().0.iter().map(|b| [s16(b); 2]).collect(),
        (2, 16) => data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| [s16(&b[0..2]), s16(&b[2..4])])
            .collect(),
        (1, 8) => data
            .iter()
            .map(|&b| [(f32::from(b) - 128.0) / 128.0; 2])
            .collect(),
        (2, 8) => data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| {
                [
                    (f32::from(b[0]) - 128.0) / 128.0,
                    (f32::from(b[1]) - 128.0) / 128.0,
                ]
            })
            .collect(),
        _ => return Err(format!("{channels} channels, {bits} bit unsupported")),
    };
    if rate == 0 {
        return Err("sample rate 0".into());
    }
    Ok(Pcm { rate, frames })
}

/// OGG Vorbis, fully decoded.
pub fn decode_ogg(bytes: &[u8]) -> Result<Pcm, String> {
    let mut r = lewton::inside_ogg::OggStreamReader::new(Cursor::new(bytes))
        .map_err(|e| format!("OGG: {e}"))?;
    let rate = r.ident_hdr.audio_sample_rate;
    let ch = r.ident_hdr.audio_channels;
    let mut frames = Vec::new();
    while let Some(packet) = r
        .read_dec_packet_itl()
        .map_err(|e| format!("OGG packet: {e}"))?
    {
        match ch {
            1 => frames.extend(packet.iter().map(|&s| [f32::from(s) / 32768.0; 2])),
            _ => frames.extend(packet.chunks_exact(usize::from(ch)).map(|c| {
                [f32::from(c[0]) / 32768.0, f32::from(c[1]) / 32768.0]
            })),
        }
    }
    Ok(Pcm { rate, frames })
}

/// Picks the decoder by file extension.
pub fn decode_any(path: &str, bytes: &[u8]) -> Result<Pcm, String> {
    if path.to_ascii_lowercase().ends_with(".ogg") {
        decode_ogg(bytes)
    } else {
        parse_wav(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(channels: u16, bits: u16, rate: u32, data: &[u8]) -> Vec<u8> {
        let mut v = b"RIFF".to_vec();
        v.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        v.extend_from_slice(b"WAVEfmt ");
        v.extend_from_slice(&16u32.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes());
        v.extend_from_slice(&channels.to_le_bytes());
        v.extend_from_slice(&rate.to_le_bytes());
        v.extend_from_slice(&(rate * u32::from(channels) * u32::from(bits) / 8).to_le_bytes());
        v.extend_from_slice(&(channels * bits / 8).to_le_bytes());
        v.extend_from_slice(&bits.to_le_bytes());
        v.extend_from_slice(b"data");
        v.extend_from_slice(&(data.len() as u32).to_le_bytes());
        v.extend_from_slice(data);
        v
    }

    #[test]
    fn wav_mono_16_becomes_stereo() {
        let data: Vec<u8> = [16384i16, -16384].iter().flat_map(|s| s.to_le_bytes()).collect();
        let p = parse_wav(&wav(1, 16, 22050, &data)).unwrap();
        assert_eq!(p.rate, 22050);
        assert_eq!(p.frames, vec![[0.5, 0.5], [-0.5, -0.5]]);
    }

    #[test]
    fn wav_stereo_16() {
        let data: Vec<u8> = [32767i16, 0, -32768, 16384]
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect();
        let p = parse_wav(&wav(2, 16, 44100, &data)).unwrap();
        assert_eq!(p.frames.len(), 2);
        assert!((p.frames[0][0] - 0.99997).abs() < 1e-4);
        assert_eq!(p.frames[1], [-1.0, 0.5]);
    }

    #[test]
    fn wav_8_bit() {
        let p = parse_wav(&wav(1, 8, 22050, &[128, 255, 0])).unwrap();
        assert_eq!(p.frames[0], [0.0, 0.0]);
        assert!((p.frames[1][0] - 0.992).abs() < 0.01);
        assert_eq!(p.frames[2][0], -1.0);
    }

    #[test]
    fn centered_is_identical_on_both_channels_and_keeps_loudness() {
        let frames: Vec<[f32; 2]> = (0..4800)
            .map(|i| {
                let a = (i as f32 * 0.07).sin();
                [0.8 * a, 0.2 * (i as f32 * 0.07 + 1.0).sin()]
            })
            .collect();
        let rms = |p: &Pcm, c: usize| (p.frames.iter().map(|f| f64::from(f[c] * f[c])).sum::<f64>() / p.frames.len() as f64).sqrt();
        let before = Pcm { rate: 48000, frames };
        let loud = ((rms(&before, 0).powi(2) + rms(&before, 1).powi(2)) / 2.0).sqrt();
        let after = before.centered();
        assert!(after.frames.iter().all(|f| f[0] == f[1]));
        assert!((rms(&after, 0) / loud - 1.0).abs() < 0.02, "{} {loud}", rms(&after, 0));
    }

    #[test]
    fn wav_error() {
        assert!(parse_wav(b"nope").is_err());
    }

    #[test]
    fn loop_shortens_and_blends() {
        let frames: Vec<[f32; 2]> = (0..100).map(|i| [i as f32, i as f32]).collect();
        let p = Pcm { rate: 100, frames }.into_loop(10);
        assert_eq!(p.frames.len(), 90);
        assert!(p.frames[0][0] > 80.0);
        assert!(p.frames[9][0] < 15.0);
    }
}
