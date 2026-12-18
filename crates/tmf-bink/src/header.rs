//! Bink container header and frame index.
//!
//! Layout after the public description at <https://wiki.multimedia.cx/index.php/Bink_Container>: 44-byte
//! little-endian header, 12 bytes per audio track, then `frames + 1` absolute offsets whose bit 0 marks a
//! key frame; the last offset is the file size.

use crate::Error;

pub const HEADER_LEN: usize = 44;
const AUDIO_TRACK_LEN: usize = 12;
const FLAG_ALPHA: u32 = 1 << 20;
const FLAG_GRAY: u32 = 1 << 17;
/// Frame counts above this are treated as a broken header (the largest stock file has 1745 frames).
const MAX_FRAMES: u32 = 1 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    /// Codec revision letter (`b`, `d`, `f`, `g`, `h`, `i`).
    pub revision: u8,
    /// File size as stored (without the first 8 bytes) plus 8.
    pub file_size: u64,
    pub frames: u32,
    pub largest_frame: u32,
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub flags: u32,
    pub audio_tracks: u32,
    /// `frames + 1` absolute offsets, key-frame bit removed.
    pub offsets: Vec<u32>,
    pub key_frames: Vec<bool>,
}

fn u32_at(b: &[u8], at: usize) -> Result<u32, Error> {
    b.get(at..at + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or(Error::Truncated {
            needed: at + 4,
            have: b.len(),
        })
}

impl Header {
    /// Parses the header and frame index; `bytes` may be only the start of the file.
    pub fn parse(bytes: &[u8]) -> Result<Header, Error> {
        if bytes.len() < HEADER_LEN {
            return Err(Error::Truncated {
                needed: HEADER_LEN,
                have: bytes.len(),
            });
        }
        match &bytes[0..3] {
            b"BIK" => {}
            b"KB2" => return Err(Error::Unsupported("Bink 2 (KB2)".into())),
            _ => return Err(Error::NotBink),
        }
        let revision = bytes[3];
        if !matches!(revision, b'b' | b'd' | b'f' | b'g' | b'h' | b'i') {
            return Err(Error::Unsupported(format!(
                "Bink revision {:?}",
                revision as char
            )));
        }
        let frames = u32_at(bytes, 8)?;
        if frames == 0 || frames > MAX_FRAMES {
            return Err(Error::Format(format!("frame count {frames}")));
        }
        let width = u32_at(bytes, 20)?;
        let height = u32_at(bytes, 24)?;
        if width == 0 || height == 0 || width > 32767 || height > 32767 {
            return Err(Error::Format(format!("size {width}x{height}")));
        }
        let fps_num = u32_at(bytes, 28)?;
        let fps_den = u32_at(bytes, 32)?;
        if fps_num == 0 || fps_den == 0 {
            return Err(Error::Format(format!("frame rate {fps_num}/{fps_den}")));
        }
        let audio_tracks = u32_at(bytes, 40)?;
        if audio_tracks > 256 {
            return Err(Error::Format(format!("{audio_tracks} audio tracks")));
        }
        let index_at = HEADER_LEN + AUDIO_TRACK_LEN * audio_tracks as usize;
        let mut offsets = Vec::with_capacity(frames as usize + 1);
        let mut key_frames = Vec::with_capacity(frames as usize);
        for i in 0..=frames as usize {
            let raw = u32_at(bytes, index_at + 4 * i)?;
            if i < frames as usize {
                key_frames.push(raw & 1 != 0);
            }
            offsets.push(raw & !1);
        }
        if offsets.windows(2).any(|w| w[1] < w[0]) {
            return Err(Error::Format("frame offsets not ascending".into()));
        }
        Ok(Header {
            revision,
            file_size: u64::from(u32_at(bytes, 4)?) + 8,
            frames,
            largest_frame: u32_at(bytes, 12)?,
            width,
            height,
            fps_num,
            fps_den,
            flags: u32_at(bytes, 36)?,
            audio_tracks,
            offsets,
            key_frames,
        })
    }

    pub fn fps(&self) -> f64 {
        f64::from(self.fps_num) / f64::from(self.fps_den)
    }

    /// Length of one loop in seconds.
    pub fn duration(&self) -> f64 {
        f64::from(self.frames) * f64::from(self.fps_den) / f64::from(self.fps_num)
    }

    pub fn has_alpha(&self) -> bool {
        self.flags & FLAG_ALPHA != 0
    }

    pub fn grayscale(&self) -> bool {
        self.flags & FLAG_GRAY != 0
    }

    pub fn frame_bytes(&self) -> usize {
        self.width as usize * self.height as usize * 4
    }

    /// Size of one decoded loop in RGBA bytes.
    pub fn rgba_bytes(&self) -> u64 {
        self.frame_bytes() as u64 * u64::from(self.frames)
    }

    /// Frame shown `seconds` after playback start, looping.
    pub fn frame_at(&self, seconds: f64) -> u32 {
        frame_at(seconds, self.fps_num, self.fps_den, self.frames)
    }
}

/// Looping frame index for a playback time; exact for integer rates such as 10000000/833333.
pub fn frame_at(seconds: f64, fps_num: u32, fps_den: u32, frames: u32) -> u32 {
    if !(seconds.is_finite() && seconds > 0.0) || frames == 0 || fps_den == 0 {
        return 0;
    }
    let n = (seconds * f64::from(fps_num) / f64::from(fps_den)).floor();
    (n.min(u64::MAX as f64) as u64 % u64::from(frames)) as u32
}

#[cfg(test)]
pub(crate) fn synthetic(
    revision: u8,
    frames: u32,
    w: u32,
    h: u32,
    fps: (u32, u32),
    flags: u32,
    tracks: u32,
) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(b"BIK");
    b.push(revision);
    let index_at = HEADER_LEN + AUDIO_TRACK_LEN * tracks as usize;
    let data_at = (index_at + 4 * (frames as usize + 1)) as u32;
    let frame_len = 16u32;
    let total = data_at + frame_len * frames;
    for v in [
        total - 8,
        frames,
        frame_len,
        frames,
        w,
        h,
        fps.0,
        fps.1,
        flags,
        tracks,
    ] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.resize(index_at, 0);
    for i in 0..=frames {
        let off = data_at + frame_len * i;
        let key = u32::from(i == 0 || i == frames / 2) & u32::from(i < frames);
        b.extend_from_slice(&(off | key).to_le_bytes());
    }
    b.resize(total as usize, 0xAA);
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sign_like_header() {
        let b = synthetic(b'i', 36, 256, 128, (10_000_000, 833_333), 0, 0);
        let h = Header::parse(&b).unwrap();
        assert_eq!(
            (h.revision, h.frames, h.width, h.height),
            (b'i', 36, 256, 128)
        );
        assert_eq!(h.offsets.len(), 37);
        assert_eq!(*h.offsets.last().unwrap() as u64, h.file_size);
        assert_eq!(h.file_size, b.len() as u64);
        assert!(h.key_frames[0] && h.key_frames[18] && !h.key_frames[1]);
        assert!((h.fps() - 12.0).abs() < 1e-4);
        assert!((h.duration() - 3.0).abs() < 1e-4);
        assert_eq!(h.frame_bytes(), 256 * 128 * 4);
        assert!(!h.has_alpha() && !h.grayscale());
    }

    #[test]
    fn audio_tracks_shift_the_index() {
        let b = synthetic(b'g', 5, 64, 32, (30, 1), (1 << 20) | (1 << 17), 2);
        let h = Header::parse(&b).unwrap();
        assert_eq!(h.audio_tracks, 2);
        assert_eq!(h.offsets[0] as usize, HEADER_LEN + 24 + 4 * 6);
        assert!(h.has_alpha() && h.grayscale());
    }

    #[test]
    fn rejects_other_files() {
        let mut b = synthetic(b'i', 2, 16, 16, (30, 1), 0, 0);
        assert!(matches!(
            Header::parse(&b[..20]),
            Err(Error::Truncated { .. })
        ));
        assert!(matches!(
            Header::parse(&b[..HEADER_LEN + 4]),
            Err(Error::Truncated { .. })
        ));
        b[3] = b'z';
        assert!(matches!(Header::parse(&b), Err(Error::Unsupported(_))));
        b[0..4].copy_from_slice(b"KB2i");
        assert!(matches!(Header::parse(&b), Err(Error::Unsupported(_))));
        b[0..4].copy_from_slice(b"DDS ");
        assert!(matches!(Header::parse(&b), Err(Error::NotBink)));
        let mut z = synthetic(b'i', 2, 16, 16, (0, 1), 0, 0);
        assert!(matches!(Header::parse(&z), Err(Error::Format(_))));
        z = synthetic(b'i', 3, 16, 16, (30, 1), 0, 0);
        let i = HEADER_LEN + 4;
        z[i..i + 4].copy_from_slice(&1u32.to_le_bytes());
        assert!(matches!(Header::parse(&z), Err(Error::Format(_))));
    }

    #[test]
    fn frame_clock_loops() {
        let (num, den) = (10_000_000, 833_333);
        assert_eq!(frame_at(0.0, num, den, 36), 0);
        assert_eq!(frame_at(-1.0, num, den, 36), 0);
        assert_eq!(frame_at(f64::NAN, num, den, 36), 0);
        assert_eq!(frame_at(0.0834, num, den, 36), 1);
        assert_eq!(frame_at(2.99, num, den, 36), 35);
        assert_eq!(frame_at(3.001, num, den, 36), 0);
        assert_eq!(frame_at(3600.0 + 0.5, num, den, 36), 6);
        assert_eq!(frame_at(1.0, 30, 1, 31), 30);
        assert_eq!(frame_at(1.04, 30, 1, 31), 0);
    }
}
