//! Every attempt on a track as a replay of its own, finished or not (own option, the game keeps the best run only).
//! They lie in the folder `Tries` beside the track's autosave: `00042 finish 0-48-69.Replay.Gbx`, `00043 open 0-12-34 cp2.Replay.Gbx`.
//! Without folders for the tracks the name of the track stands before that.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::recorder::{RecorderError, write_atomic};
use crate::writer::{RunData, WriteOptions, write_replay_with_checkpoint_stunts};

pub const FOLDER: &str = "Tries";
/// Shorter ones are false starts.
pub const SHORTEST_MS: u32 = 3000;
const ENDING: &str = ".Replay.Gbx";
const OPEN: &str = "open";

pub(crate) enum Content {
    Written(Vec<u8>),
    Data { data: Box<RunData>, checkpoint_stunts: Vec<u32>, options: WriteOptions },
}

/// An attempt that is over; writing it may happen on another thread.
pub struct Try {
    pub(crate) dir: PathBuf,
    pub(crate) prefix: String,
    pub(crate) label: String,
    pub(crate) content: Content,
}

pub(crate) fn label(finish_ms: Option<u32>, end_ms: u32, checkpoints: usize) -> String {
    let time = |ms: u32| format!("{}-{:02}-{:02}", ms / 60_000, ms / 1000 % 60, ms / 10 % 100);
    match finish_ms {
        Some(ms) => format!("finish {}", time(ms)),
        None => format!("{OPEN} {} cp{checkpoints}", time(end_ms)),
    }
}

pub(crate) fn seat_mark(seat: Option<usize>) -> String {
    seat.map(|k| format!(" P{}", k + 1)).unwrap_or_default()
}

/// The attempt is one of another player at this computer (split screen).
pub fn of_a_guest(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(ENDING));
    name.is_some_and(|n| [" P2", " P3", " P4"].iter().any(|p| n.ends_with(p)) && n.split(' ').any(|w| matches!(w, "finish" | OPEN)))
}

/// Number and whether it was finished; `None`: not a file of ours.
fn read_name(name: &str) -> Option<(u32, bool)> {
    let (number, rest) = name.strip_suffix(ENDING)?.split_once(' ')?;
    let kind = rest.split(' ').next()?;
    let ours = number.len() >= 5 && number.bytes().all(|b| b.is_ascii_digit()) && matches!(kind, "finish" | OPEN);
    ours.then(|| number.parse().ok().map(|n| (n, kind != OPEN)))?
}

fn listed(dir: &Path, prefix: &str) -> Vec<(bool, u32, PathBuf)> {
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten();
    files.filter_map(|f| read_name(f.file_name().to_str()?.strip_prefix(prefix)?).map(|(n, finished)| (finished, n, f.path()))).collect()
}

/// Files of the attempts on a track in both orders of the autosaves, oldest first; `true`: finished.
pub fn of_track(store: &crate::ReplayStore, map: &crate::MapInfo) -> Vec<(PathBuf, bool)> {
    let mut all: Vec<_> = store.tries_in_both(map).iter().flat_map(|(dir, prefix)| listed(dir, prefix)).map(|(finished, n, p)| (n, p, finished)).collect();
    all.sort();
    all.into_iter().map(|(_, p, finished)| (p, finished)).collect()
}

impl Try {
    /// A race with game modes or with others: `replay` is the whole file, which counts for nothing wherever it lies.
    /// `seat` in split screen, from 0.
    #[allow(clippy::too_many_arguments)]
    pub fn of_modes(store: &crate::ReplayStore, map: &crate::MapInfo, finish_ms: Option<u32>, end_ms: u32, checkpoints: usize, seat: Option<usize>, replay: Vec<u8>) -> Try {
        let (dir, prefix) = store.tries(map);
        Try { dir, prefix, label: format!("{}{} (Mod)", label(finish_ms, end_ms, checkpoints), seat_mark(seat)), content: Content::Written(replay) }
    }

    /// Keeps at most `limit` on the track: the oldest unfinished ones go first.
    pub fn write(self, limit: usize) -> Result<PathBuf, RecorderError> {
        let bytes = match self.content {
            Content::Written(b) => b,
            Content::Data { data, checkpoint_stunts, options } => write_replay_with_checkpoint_stunts(&data, &checkpoint_stunts, &options)?,
        };
        // Two attempts that end shortly after each other must not take the same number.
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        std::fs::create_dir_all(&self.dir)?;
        let mut there = listed(&self.dir, &self.prefix);
        let next = there.iter().map(|t| t.1).max().unwrap_or(0).saturating_add(1);
        let path = self.dir.join(format!("{}{next:05} {}{ENDING}", self.prefix, self.label));
        write_atomic(&path, &bytes)?;
        let over = (there.len() + 1).saturating_sub(limit.max(1));
        there.sort();
        for (_, _, old) in there.into_iter().take(over) {
            std::fs::remove_file(old)?;
        }
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attempts_of_a_track_are_found_in_both_orders() {
        use crate::gbx::{Id, Ident};
        let root = std::env::temp_dir().join(format!("tmf-tries-both-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = crate::ReplayStore::new(root.clone());
        let name = |s: &str| Id::Name(s.into());
        let map = crate::MapInfo { ident: Ident { id: name("UID"), collection: name("Stadium"), author: name("a") }, name: "$fffA01".into() };
        let folders = store.tries_in_both(&map);
        for ((dir, prefix), file) in folders.iter().zip(["00002 open 0-05-00 cp0", "00001 finish 0-48-69"]) {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join(format!("{prefix}{file}{ENDING}")), "x").unwrap();
        }
        // The best run and another track do not belong to them.
        std::fs::write(folders[1].0.join("A01_UID.Replay.Gbx"), "x").unwrap();
        std::fs::write(folders[1].0.join("B01_OTHER 00003 open 0-05-00 cp0.Replay.Gbx"), "x").unwrap();
        let found: Vec<bool> = of_track(&store, &map).into_iter().map(|t| t.1).collect();
        assert_eq!(found, [true, false]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_oldest_unfinished_ones_make_room_and_other_files_stay() {
        let dir = std::env::temp_dir().join(format!("tmf-tries-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let keep_as = |prefix: &str, label: String| Try { dir: dir.clone(), prefix: prefix.into(), label, content: Content::Written(vec![1]) }.write(3).unwrap();
        let keep = |label: String| keep_as("", label);
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["mine.Replay.Gbx", "00007 best one.Replay.Gbx", "00009 open.txt"] {
            std::fs::write(dir.join(name), "x").unwrap();
        }
        assert!(keep(label(Some(48_690), 48_690, 7)).ends_with("00001 finish 0-48-69.Replay.Gbx"));
        assert!(keep(label(None, 72_340, 2)).ends_with("00002 open 1-12-34 cp2.Replay.Gbx"));
        for _ in 0..3 {
            keep(label(None, 5_000, 0));
        }
        // The same folder for all tracks: each counts its own.
        assert!(keep_as("A01_UID ", label(None, 5_000, 0)).ends_with("A01_UID 00001 open 0-05-00 cp0.Replay.Gbx"));
        let mut left: Vec<_> = listed(&dir, "").into_iter().map(|t| (t.1, t.0)).collect();
        left.sort();
        assert_eq!(left, [(1, true), (4, false), (5, false)]);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 7);
        assert_eq!(read_name("00004 finish 0-48-69 (Mod).Replay.Gbx"), Some((4, true)));
        assert_eq!(read_name("00005 open 0-08-69 cp2 P2 (Mod).Replay.Gbx"), Some((5, false)));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
