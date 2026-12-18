//! Bink videos as material textures: block skins (`SignUp.bik` on the C12 screens) and videos that are a
//! material's own image (`StadiumScreenArrow2x1` → `SignRight.bik`). One thread per video decodes it through
//! `tmf_bink` (external ffmpeg); the render thread uploads a frame only when it changes. Without ffmpeg nothing
//! is decoded and every screen keeps the material's still image. See.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

use crate::texture::TextureSource;

pub(crate) enum VideoInput {
    File(PathBuf),
    /// A texture path whose image file is a Bink video ([`TextureSource::video`]).
    Texture { source: Arc<dyn TextureSource>, path: String },
}

pub(crate) struct VideoTex {
    pub key: String,
    /// Own texture slot once the first frame is uploaded, 0 before.
    pub slot: u32,
    /// Skin copies of materials that switch to `slot` once it exists.
    pub materials: Vec<u32>,
    /// The texture slot whose view the video replaces (a material's own image).
    pub replaces: Option<u32>,
    pub playback: Option<tmf_bink::Playback>,
    pub texture: Option<wgpu::Texture>,
    /// The decode thread has answered (with or without a video).
    pub done: bool,
}

type Decoded = (u64, String, Result<tmf_bink::Video, String>);

pub(crate) struct Videos {
    pub entries: Vec<VideoTex>,
    generation: u64,
    tx: Sender<Decoded>,
    rx: Receiver<Decoded>,
    /// Playback clock when the renderer has no fixed time: seconds since the scene was loaded.
    pub t0: Instant,
}

impl Videos {
    pub fn new() -> Videos {
        let (tx, rx) = channel();
        Videos { entries: Vec::new(), generation: 0, tx, rx, t0: Instant::now() }
    }

    /// New scene. With `keep` the uploaded videos stay (their slots survive the load) and only lose their
    /// material lists; otherwise everything is dropped and results of running decodes are ignored.
    pub fn reset(&mut self, keep: bool) {
        self.t0 = Instant::now();
        if keep {
            for e in &mut self.entries {
                e.materials.clear();
            }
        } else {
            self.entries.clear();
            self.generation += 1;
        }
    }

    /// Index of the entry for `key`, starting its decode thread when it is new.
    pub fn request(&mut self, key: &str, input: VideoInput) -> usize {
        if let Some(i) = self.entries.iter().position(|e| e.key == key) {
            return i;
        }
        let (tx, generation, k) = (self.tx.clone(), self.generation, key.to_string());
        let spawned = std::thread::Builder::new().name("tmf-render-bink".into()).spawn(move || {
            let Some(ff) = tmf_bink::Ffmpeg::shared() else {
                let _ = tx.send((generation, k, Err(String::new())));
                return;
            };
            let data: Result<Arc<[u8]>, String> = match input {
                VideoInput::File(p) => std::fs::read(&p).map(Into::into).map_err(|e| format!("{}: {e}", p.display())),
                VideoInput::Texture { source, path } => source.video(&path).map(Into::into).ok_or_else(String::new),
            };
            let video = data.and_then(|d| tmf_bink::Video::open(d, ff).map_err(|e| e.to_string()));
            let _ = tx.send((generation, k, video));
        });
        if let Err(e) = spawned {
            eprintln!("Bink {key}: {e}");
        }
        self.entries.push(VideoTex {
            key: key.to_string(),
            slot: 0,
            materials: Vec::new(),
            replaces: None,
            playback: None,
            texture: None,
            done: false,
        });
        self.entries.len() - 1
    }

    pub fn pending(&self) -> bool {
        self.entries.iter().any(|e| !e.done)
    }

    /// Takes finished decodes of the current scene into their entries.
    pub fn poll(&mut self) {
        while let Ok((generation, key, video)) = self.rx.try_recv() {
            if generation != self.generation {
                continue;
            }
            let Some(e) = self.entries.iter_mut().find(|e| e.key == key) else { continue };
            e.done = true;
            match video {
                Ok(v) => e.playback = Some(tmf_bink::Playback::new(v)),
                // A texture path that is no video answers "" and is not worth a line.
                Err(m) if !m.is_empty() => eprintln!("Bink {key}: {m}; the screen stays still"),
                Err(_) => {}
            }
        }
    }
}
