//! Where downloads and answers are kept. All of it below our own folders (`tmf-paths`), never in the
//! game's user folder.
//!
//! - `<data>/downloads/Tracks/Challenges/Downloaded/TMX-<site>/<id>.Challenge.Gbx`
//! - `<data>/downloads/Tracks/Replays/Downloaded/TMX-<site>/<id>.Replay.Gbx`
//!   (`<data>/downloads` has the layout of the game's user folder, so it can be added as one more root
//!   next to `Documents\TrackMania`; the original keeps downloads in `Tracks\Challenges\Downloaded`.)
//! - `<cache>/tmx/api/<hash>.json` (answers), `<cache>/tmx/modpacks/<hash>/`, `<cache>/tmx/music/<hash>.<ext>`

use std::path::{Path, PathBuf};

use crate::site::Site;

#[derive(Clone, Debug)]
pub struct Dirs {
    pub data: PathBuf,
    pub cache: PathBuf,
}

impl Dirs {
    /// The real folders (`tmf_paths::data_dir` / `cache_dir`); `None` if the platform has none.
    pub fn system() -> Option<Dirs> {
        Some(Dirs { data: tmf_paths::shared_dir()?, cache: tmf_paths::cache_dir()? })
    }

    /// Everything below one folder (tests, `TMF_CACHE_DIR`-style overrides).
    pub fn at(root: &Path) -> Dirs {
        Dirs { data: root.join("data"), cache: root.join("cache") }
    }

    /// Root with the layout of the game's user folder that holds our downloads.
    pub fn downloads_root(&self) -> PathBuf {
        self.data.join("downloads")
    }

    pub fn tracks_dir(&self, site: Site) -> PathBuf {
        self.downloads_root().join("Tracks").join("Challenges").join("Downloaded").join(format!("TMX-{}", site.name()))
    }

    pub fn replays_dir(&self, site: Site) -> PathBuf {
        self.downloads_root().join("Tracks").join("Replays").join("Downloaded").join(format!("TMX-{}", site.name()))
    }

    pub fn track_file(&self, site: Site, id: u32) -> PathBuf {
        self.tracks_dir(site).join(format!("{id}.Challenge.Gbx"))
    }

    pub fn replay_file(&self, site: Site, replay_id: u32) -> PathBuf {
        self.replays_dir(site).join(format!("{replay_id}.Replay.Gbx"))
    }

    pub fn api_dir(&self) -> PathBuf {
        self.cache.join("tmx").join("api")
    }

    pub fn modpacks_dir(&self) -> PathBuf {
        self.cache.join("tmx").join("modpacks")
    }

    pub fn music_dir(&self) -> PathBuf {
        self.cache.join("tmx").join("music")
    }
}

/// Stable 64-bit FNV-1a of a URL, as 16 hex digits (file names; not security relevant).
pub fn url_hash(url: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in url.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

/// Writes through a temporary file so an interrupted download never leaves a half file under the final name.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension(format!("part{}", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

pub fn fresh(path: &Path, ttl: std::time::Duration) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < ttl)
}

#[cfg(test)]
pub fn temp_root(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("tmf-tmx-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}
