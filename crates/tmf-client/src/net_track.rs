//! Finds the track a server offers on this computer, and takes in one that was fetched. Reading and hashing happen on a
//! thread of their own: a 3D track has many megabytes.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use tmf_modes::football::arena::Size;
use tmf_mp::msg::TrackOffer;
use tmf_mp::track::{self, Track};
use tmf_track3d::library;

use crate::catalog::Catalog;

#[derive(Clone, Debug, PartialEq)]
pub enum Local {
    /// Can be loaded: a challenge file, or the model of a 3D track.
    Here(PathBuf),
    /// A file with this UID, but not the same one.
    Other,
    Missing,
    /// The library or the files are still being read.
    Searching,
}

/// The search for one offer.
#[derive(Default)]
pub struct Finder {
    found: Option<Local>,
    work: Option<Receiver<Option<PathBuf>>>,
    /// The library was still being read when the search began.
    early: bool,
    /// A file with the UID is there.
    named: bool,
}

/// Tracks from other players; never mixed with the player's own.
fn downloads() -> Option<PathBuf> {
    tmf_paths::shared_dir().map(|d| d.join("net_tracks"))
}

fn files(dir: Option<PathBuf>) -> Vec<PathBuf> {
    dir.and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| track::is_track(p)).collect()
}

/// The challenges in `dir` and the folders in it (`Nations/White/...`).
fn below(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let (path, folder) = (e.path(), e.file_type().is_ok_and(|t| t.is_dir()));
        if folder && depth > 0 {
            below(&path, depth - 1, out);
        } else if !folder && track::is_track(&path) {
            out.push(path);
        }
    }
}

/// A track of the game's campaigns: all of them are read, so only for what is nowhere else.
fn in_campaigns(dir: Option<PathBuf>, sha256: &[u8; 32]) -> Option<PathBuf> {
    let mut all = Vec::new();
    below(&dir?, 4, &mut all);
    all.into_iter().find(|p| track::matches(p, sha256))
}

fn models(root: Option<PathBuf>) -> Vec<PathBuf> {
    root.map(|r| library::list(&r)).unwrap_or_default().into_iter().filter(|e| e.finished).map(|e| e.file()).collect()
}

/// A shared 3D track is one file; to drive on it, it has to lie in a folder.
fn unpacked(file: &Path, sha256: &[u8; 32]) -> Result<PathBuf, String> {
    let name: String = sha256[..8].iter().map(|b| format!("{b:02x}")).collect();
    let root = downloads().ok_or("no data folder")?.join("3d").join(name);
    if let Some(e) = library::list(&root).into_iter().map(|e| e.file()).find(|p| track::matches(p, sha256)) {
        return Ok(e);
    }
    let dir = library::receive(&root, file)?;
    library::list(&root).into_iter().find(|e| e.dir == dir).map(|e| e.file()).ok_or_else(|| "it has no start or finish".into())
}

fn playable(file: PathBuf, sha256: &[u8; 32]) -> Option<PathBuf> {
    let shared = file.extension().is_some_and(|e| e.eq_ignore_ascii_case(library::EXTENSION));
    if !shared {
        return Some(file);
    }
    unpacked(&file, sha256).inspect_err(|e| eprintln!("Network: the 3D track cannot be unpacked: {e}")).ok()
}

/// A file from the server: read in full and compared before it is written, and only ever written to the own folder.
fn keep(bytes: &[u8], sha256: &[u8; 32]) -> Result<PathBuf, String> {
    let dir = downloads().ok_or("no data folder")?;
    let t = Track::from_bytes(bytes, Path::new(""))?;
    if t.sha256 != *sha256 {
        return Err("it is not the one that was offered".into());
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join(t.file_name());
    std::fs::write(&file, bytes).map_err(|e| e.to_string())?;
    Ok(file)
}

/// An arena is a part of the program. The player may have none of them as a track, or an older one.
fn arena(sha256: &[u8; 32]) -> Option<&'static [u8]> {
    Size::ALL.map(Size::file).into_iter().find(|b| tmf_mp::crypto::sha256(b) == *sha256)
}

impl Finder {
    pub fn missing(&self) -> bool {
        matches!(self.found, Some(Local::Missing | Local::Other))
    }

    pub fn find(&mut self, given: &[PathBuf], catalog: &Catalog, offer: &TrackOffer) -> Local {
        if let Some(f) = &self.found {
            return f.clone();
        }
        let Some(work) = &self.work else {
            self.search(given, catalog, offer);
            return Local::Searching;
        };
        let answer = match work.try_recv() {
            Ok(a) => a,
            Err(TryRecvError::Empty) => return Local::Searching,
            Err(TryRecvError::Disconnected) => None,
        };
        match answer {
            Some(p) => self.found = Some(Local::Here(p)),
            None if self.early && catalog.scanning() => return Local::Searching,
            None if std::mem::take(&mut self.early) => {
                self.search(given, catalog, offer);
                return Local::Searching;
            }
            None => self.found = Some(if self.named { Local::Other } else { Local::Missing }),
        }
        self.found.clone().unwrap_or(Local::Missing)
    }

    fn search(&mut self, given: &[PathBuf], catalog: &Catalog, offer: &TrackOffer) {
        self.early = catalog.scanning();
        let own = catalog.track_by_uid(&offer.uid);
        self.named = own.is_some();
        let (mut all, model, sha256): (Vec<PathBuf>, _, _) = (given.iter().cloned().chain(own).collect(), offer.model, offer.sha256);
        let campaigns = catalog.campaigns_dir().filter(|_| !model);
        self.start(move || {
            all.extend(files(downloads()));
            if model {
                all.extend(models(tmf_paths::tracks3d_dir()));
            }
            all.retain(|p| track::is_model(p) == model);
            let here = all.into_iter().find(|p| track::matches(p, &sha256));
            let built_in = || keep(arena(&sha256)?, &sha256).inspect_err(|e| eprintln!("Network: the arena cannot be written: {e}")).ok();
            here.or_else(built_in).or_else(|| in_campaigns(campaigns, &sha256)).and_then(|p| playable(p, &sha256))
        });
    }

    fn start(&mut self, work: impl FnOnce() -> Option<PathBuf> + Send + 'static) {
        let (tx, rx) = channel();
        self.work = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(work());
        });
    }

    /// The file asked for has arrived.
    pub fn take_file(&mut self, offer: &TrackOffer, bytes: Vec<u8>) {
        (self.found, self.early) = (None, false);
        let sha256 = offer.sha256;
        self.start(move || keep(&bytes, &sha256).inspect_err(|e| eprintln!("Network: the track from the server is refused: {e}")).ok().and_then(|f| playable(f, &sha256)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arenas_of_a_server_are_in_the_program() {
        for size in Size::ALL {
            let t = tmf_mp::arena::track(size, &[]).unwrap();
            assert_eq!(arena(&t.sha256), Some(size.file()));
        }
        assert_eq!(arena(&[0; 32]), None);
    }

    #[test]
    fn a_campaign_track_of_the_game_is_found() {
        let root = std::env::temp_dir().join(format!("tmf-net-campaign-{}", std::process::id()));
        let dir = root.join("Nations").join("White");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("A01-Race.Challenge.Gbx"), b"one").unwrap();
        std::fs::write(dir.join("A02-Race.Challenge.Gbx"), b"two").unwrap();
        std::fs::write(dir.join("A03-Race.Replay.Gbx"), b"three").unwrap();
        let find = |b: &[u8]| in_campaigns(Some(root.clone()), &tmf_mp::crypto::sha256(b));
        assert_eq!(find(b"two"), Some(dir.join("A02-Race.Challenge.Gbx")));
        assert_eq!((find(b"three"), find(b"four")), (None, None), "a replay, and a track that is not there");
        let _ = std::fs::remove_dir_all(&root);
    }
}
