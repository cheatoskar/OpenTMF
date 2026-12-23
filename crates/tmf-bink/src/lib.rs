//! Bink 1 videos the game uses as textures: block skins (`Skins\Any\Advertisement\SignUp.bik`, the Stadium
//! `CircuitScreen` borders, Highlands screens), the default image of `StadiumScreenArrow2x1` and the menu planet.
//!
//! [`Header`] is read by our own code. Frames come from the native decoder ([`native`], a port of FFmpeg's
//! Bink 1 decoder, bit-identical to `ffmpeg` for every stock file); an external `ffmpeg` ([`Ffmpeg`]) is only
//! the fallback for files the native decoder rejects (Bink 1 revision `b`). [`Video`] keeps short clips
//! decoded in memory and streams long ones; [`Playback`] turns a clock into the frame to upload, looping at
//! the file's frame rate. [`skins`] finds the render instances of skinned blocks (pictures and videos).

mod decode;
mod ffmpeg;
mod header;
pub mod native;
pub mod yuv;
#[cfg(feature = "map")]
pub mod map;
pub mod skins;
pub mod verify;

use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use decode::NativeFrames;
pub use ffmpeg::{Ffmpeg, FrameStream};
pub use header::{HEADER_LEN, Header, frame_at};
pub use skins::{MapSkins, SkinFile};

/// Clips up to this many RGBA bytes per loop are decoded once and kept; larger ones are streamed.
/// Every stock skin except the Highlands 8x1 screens fits (largest kept: 1024x256x39 = 39 MiB).
pub const PRELOAD_LIMIT: u64 = 64 << 20;

#[derive(Debug)]
pub enum Error {
    NotBink,
    Unsupported(String),
    Truncated { needed: usize, have: usize },
    Format(String),
    Io(String),
    Ffmpeg(String),
    /// Broken video data in the native decoder.
    Decode(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NotBink => write!(f, "not a Bink file"),
            Error::Unsupported(w) => write!(f, "unsupported: {w}"),
            Error::Truncated { needed, have } => {
                write!(f, "truncated Bink header ({have} of {needed} bytes)")
            }
            Error::Format(m) => write!(f, "Bink header: {m}"),
            Error::Io(m) => write!(f, "Bink file: {m}"),
            Error::Ffmpeg(m) => write!(f, "ffmpeg: {m}"),
            Error::Decode(m) => write!(f, "Bink video: {m}"),
        }
    }
}

impl std::error::Error for Error {}

/// File of a block skin path as maps store it (`Skins\Any\Advertisement\SignUp.bik`): the install's
/// `GameData` first, then the game's user folders (`Documents\TrackMania`) and our downloads, each case-insensitive.
pub fn resolve_skin(packs: &Path, skin_path: &str) -> Option<PathBuf> {
    let game_data = tmf_paths::child_ci(&tmf_paths::game_dir_of(packs), "GameData");
    std::iter::once(game_data)
        .chain(tmf_paths::user_dirs_for(Some(packs)))
        .chain(tmf_paths::downloads_dir())
        .find_map(|root| tmf_paths::resolve_ci(&root, skin_path))
}

/// `true` for paths the renderer has to treat as video (`.bik`, any case).
pub fn is_bink_path(path: &str) -> bool {
    path.len() >= 4 && path[path.len() - 4..].eq_ignore_ascii_case(".bik")
}

/// Header of a complete file (every frame present).
pub fn check(data: &[u8]) -> Result<Header, Error> {
    let header = Header::parse(data)?;
    if (data.len() as u64) < header.file_size {
        return Err(Error::Truncated {
            needed: header.file_size as usize,
            have: data.len(),
        });
    }
    Ok(header)
}

enum Frames {
    Kept(Vec<u8>),
    Streamed(FrameStream),
}

/// One opened video: header plus its frames, kept or streamed.
pub struct Video {
    pub header: Header,
    frames: Frames,
}

impl Video {
    /// Native decoder first; ffmpeg ([`Ffmpeg::shared`]) only when the native one rejects the file.
    pub fn load(data: Arc<[u8]>) -> Result<Video, Error> {
        match Video::open_native(Arc::clone(&data)) {
            Ok(v) => Ok(v),
            Err(native) => {
                let Some(ff) = Ffmpeg::shared() else { return Err(native) };
                eprintln!("Bink video: {native}; trying ffmpeg");
                Video::open(data, ff)
            }
        }
    }

    pub fn load_file(path: &Path) -> Result<Video, Error> {
        let data = std::fs::read(path).map_err(|e| Error::Io(format!("{}: {e}", path.display())))?;
        Video::load(data.into())
    }

    /// Native decoder only; short clips are decoded here, long ones on a worker thread.
    pub fn open_native(data: Arc<[u8]>) -> Result<Video, Error> {
        let frames = NativeFrames::new(data)?;
        let header = frames.header().clone();
        let frames = if header.rgba_bytes() <= PRELOAD_LIMIT {
            Frames::Kept(frames.decode_all()?)
        } else {
            Frames::Streamed(decode::stream(frames)?)
        };
        Ok(Video { header, frames })
    }

    pub fn open_file(path: &Path, ff: &Ffmpeg) -> Result<Video, Error> {
        let data =
            std::fs::read(path).map_err(|e| Error::Io(format!("{}: {e}", path.display())))?;
        Video::open(data.into(), ff)
    }

    pub fn open(data: Arc<[u8]>, ff: &Ffmpeg) -> Result<Video, Error> {
        let header = check(&data)?;
        let frames = if header.rgba_bytes() <= PRELOAD_LIMIT {
            Frames::Kept(ff.decode_all(&data, &header)?)
        } else {
            Frames::Streamed(ff.stream(data, &header)?)
        };
        Ok(Video { header, frames })
    }

    /// Frame `i` of a kept clip (`None` for streamed videos).
    pub fn frame(&self, i: u32) -> Option<&[u8]> {
        let Frames::Kept(all) = &self.frames else {
            return None;
        };
        let n = self.header.frame_bytes();
        all.get(i as usize * n..(i as usize + 1) * n)
    }

    /// The running decoder of a streamed video.
    pub fn stream(&self) -> Option<&FrameStream> {
        match &self.frames {
            Frames::Streamed(s) => Some(s),
            Frames::Kept(_) => None,
        }
    }

    pub fn is_streamed(&self) -> bool {
        matches!(self.frames, Frames::Streamed(_))
    }
}

/// Playback state of one video texture.
pub struct Playback {
    pub video: Video,
    /// Absolute frame number on screen (kept clips: index in the loop).
    shown: Option<u64>,
    current: Vec<u8>,
}

impl Playback {
    pub fn new(video: Video) -> Playback {
        Playback {
            video,
            shown: None,
            current: Vec::new(),
        }
    }

    /// RGBA of the frame due at `seconds` after playback start if it differs from the one shown; the
    /// caller uploads it. Streamed videos never wait: if the decoder lags, the last frame stays.
    pub fn update(&mut self, seconds: f64) -> Option<&[u8]> {
        let h = &self.video.header;
        match &self.video.frames {
            Frames::Kept(_) => {
                let i = u64::from(h.frame_at(seconds));
                if self.shown == Some(i) {
                    return None;
                }
                self.shown = Some(i);
                self.video.frame(i as u32)
            }
            Frames::Streamed(s) => {
                let due = if seconds.is_finite() && seconds > 0.0 {
                    (seconds * f64::from(h.fps_num) / f64::from(h.fps_den)).floor() as u64
                } else {
                    0
                };
                let mut changed = false;
                while self.shown.is_none_or(|n| n < due) {
                    let Some(f) = s.try_next() else { break };
                    self.current = f;
                    self.shown = Some(self.shown.map_or(0, |n| n + 1));
                    changed = true;
                }
                changed.then_some(self.current.as_slice())
            }
        }
    }

    /// The frame shown last (empty before the first [`Playback::update`] of a streamed video).
    pub fn current(&self) -> &[u8] {
        match self.shown {
            Some(i) if !self.video.is_streamed() => self.video.frame(i as u32).unwrap_or(&[]),
            _ => &self.current,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(frames: u32, w: u32, h: u32) -> Video {
        let data = header::synthetic(b'i', frames, w, h, (10_000_000, 833_333), 0, 0);
        let header = Header::parse(&data).unwrap();
        let mut rgba = Vec::new();
        for f in 0..frames {
            rgba.extend(std::iter::repeat_n(f as u8, header.frame_bytes()));
        }
        Video {
            header,
            frames: Frames::Kept(rgba),
        }
    }

    #[test]
    fn playback_uploads_only_on_frame_change() {
        let mut p = Playback::new(kept(36, 4, 2));
        assert_eq!(p.update(0.0).unwrap()[0], 0);
        assert!(p.update(0.05).is_none());
        assert_eq!(p.update(0.09).unwrap()[0], 1);
        assert_eq!(p.update(2.999).unwrap()[0], 35);
        assert_eq!(p.update(3.01).unwrap()[0], 0);
        assert_eq!(p.current()[0], 0);
        assert_eq!(
            p.update(3.51).map(|f| (f[0], f.len())),
            Some((6, 4 * 2 * 4))
        );
    }

    #[test]
    fn frame_slices() {
        let v = kept(3, 2, 2);
        assert_eq!(v.frame(2).unwrap(), &[2u8; 16][..]);
        assert!(v.frame(3).is_none());
        assert!(!v.is_streamed());
    }

    #[test]
    fn bink_paths() {
        assert!(is_bink_path(r"Skins\Any\Advertisement\SignUp.bik"));
        assert!(is_bink_path("X.BIK"));
        assert!(!is_bink_path(r"Skins\Any\Advertisement\Nadeo.zip"));
        assert!(!is_bink_path("bik"));
    }

    #[test]
    fn check_rejects_short_data() {
        let data = header::synthetic(b'i', 4, 16, 16, (30, 1), 0, 0);
        assert_eq!(check(&data).unwrap().frames, 4);
        assert!(matches!(
            check(&data[..data.len() - 8]),
            Err(Error::Truncated { .. })
        ));
    }

    /// Real data (not in the repo): `cargo test -p tmf-bink -- --ignored`, needs the game (and ffmpeg for
    /// `native_matches_ffmpeg`).
    #[test]
    #[ignore]
    fn decodes_stock_sign_up() {
        let packs = tmf_paths::find_packs(None).expect("packs");
        let path = resolve_skin(&packs, r"Skins\Any\Advertisement\SignUp.bik").expect("SignUp.bik");
        let v = Video::open_native(std::fs::read(&path).unwrap().into()).unwrap();
        assert_eq!(
            (
                v.header.revision,
                v.header.frames,
                v.header.width,
                v.header.height
            ),
            (b'i', 36, 256, 128)
        );
        assert!((v.header.fps() - 12.0).abs() < 1e-3);
        let mut p = Playback::new(v);
        let a = p.update(0.0).unwrap().to_vec();
        let b = p.update(0.5).unwrap().to_vec();
        assert_ne!(a, b, "the arrows move");
    }

    #[test]
    #[ignore]
    fn streams_large_clip_in_order() {
        let packs = tmf_paths::find_packs(None).expect("packs");
        let path = resolve_skin(&packs, r"Skins\Highlands\Screen8x1\Overdrive.bik")
            .expect("Overdrive.bik");
        let v = Video::open_native(std::fs::read(&path).unwrap().into()).unwrap();
        assert!(v.is_streamed());
        let n = v.header.frame_bytes();
        let Frames::Streamed(s) = &v.frames else {
            unreachable!()
        };
        for _ in 0..v.header.frames + 3 {
            assert_eq!(s.next_blocking().map(|f| f.len()), Some(n));
        }
    }

    /// Every frame of every `.bik` under the install's `GameData`, native against ffmpeg, YUV and RGBA.
    #[test]
    #[ignore]
    fn native_matches_ffmpeg() {
        let ff = Ffmpeg::locate(None).expect("ffmpeg with binkvideo");
        let packs = tmf_paths::find_packs(None).expect("packs");
        let game_data = tmf_paths::child_ci(&tmf_paths::game_dir_of(&packs), "GameData");
        let files = verify::bink_files(&game_data);
        assert!(!files.is_empty(), "no .bik under {}", game_data.display());
        for f in &files {
            let c = verify::compare_with_ffmpeg(&ff, f).unwrap();
            assert!(c.identical(), "{}: {c:?}", f.display());
        }
    }

    #[test]
    #[ignore]
    fn ffmpeg_fallback_still_decodes() {
        let ff = Ffmpeg::locate(None).expect("ffmpeg with binkvideo");
        let packs = tmf_paths::find_packs(None).expect("packs");
        let path = resolve_skin(&packs, r"Skins\Any\Advertisement\SignUp.bik").expect("SignUp.bik");
        let data: Arc<[u8]> = std::fs::read(&path).unwrap().into();
        let a = Video::open(Arc::clone(&data), &ff).unwrap();
        let b = Video::open_native(data).unwrap();
        for i in 0..a.header.frames {
            assert_eq!(a.frame(i), b.frame(i), "frame {i}");
        }
    }
}
