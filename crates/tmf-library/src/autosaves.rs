//! Sorts the autosaves of our own replay folder: a folder for each track, or all side by side, and back again. Only files
//! with the names `tmf_replay` gives them, holding a run on the track of that name, are moved, and none is ever overwritten.
//!
//! ```text
//! Autosaves/<track>_<uid>/<track>_<uid>.Replay.Gbx                      Autosaves/<track>_<uid>.Replay.Gbx
//! Autosaves/<track>_<uid>/Tries/00042 open 0-12-34 cp2.Replay.Gbx       Autosaves/<track>_<uid> 00042 open 0-12-34 cp2.Replay.Gbx
//! ```

use std::io;
use std::path::{Path, PathBuf};

use crate::extract::{file_stem, read_record};
use crate::{FileMeta, Record};

const ENDING: &str = ".Replay.Gbx";
const TRIES: &str = "Tries";
/// As in `tmf_replay::recorder`; up to 0.4 names were not cut.
const NAME_LENGTH: usize = 40;

/// Where the name of an attempt begins: `00042 finish ...` or `00042 open ...`.
pub(crate) fn attempt(name: &str) -> Option<usize> {
    let starts = std::iter::once(0).chain(name.match_indices(' ').map(|(i, _)| i + 1));
    starts.into_iter().find(|&i| {
        let mut words = name[i..].split(' ');
        let number = words.next().unwrap_or_default();
        number.len() >= 5 && number.bytes().all(|b| b.is_ascii_digit()) && matches!(words.next(), Some("finish" | "open"))
    })
}

/// The whole name of an attempt, as `tmf_replay::tries` writes it.
fn is_ours(name: &str) -> bool {
    let time = |t: &str| {
        let parts: Vec<&str> = t.split('-').collect();
        parts.len() == 3 && parts[1].len() == 2 && parts[2].len() == 2 && parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
    };
    let Some(name) = name.strip_suffix(ENDING).filter(|n| attempt(n) == Some(0)) else { return false };
    let words: Vec<&str> = name.strip_suffix(" (Mod)").unwrap_or(name).split(' ').skip(1).collect();
    match words[..] {
        ["finish", t] => time(t),
        ["open", t, cp] => time(t) && cp.strip_prefix("cp").is_some_and(|n| n.parse::<u32>().is_ok()),
        _ => false,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Moved {
    pub files: usize,
    /// Stayed where they were: the place is taken, or the file is in use.
    pub stayed: usize,
}

/// `dir`: the folder `Autosaves`; `by_track`: into a folder for each track, else out of these.
pub fn arrange(dir: &Path, by_track: bool) -> io::Result<Moved> {
    let mut out = Moved::default();
    if !dir.is_dir() {
        return Ok(out);
    }
    let mut to = |from: &Path, to: PathBuf| {
        let there = to.parent().is_some_and(|p| std::fs::create_dir_all(p).is_ok());
        let moved = there && !to.exists() && std::fs::rename(from, to).is_ok();
        if moved { out.files += 1 } else { out.stayed += 1 }
        moved
    };
    for entry in std::fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()? {
        let (path, name) = (entry.path(), entry.file_name());
        let Some(name) = name.to_str() else { continue };
        // Not through links: what they lead to is not ours.
        let kind = entry.file_type()?;
        if by_track && kind.is_file() && name.ends_with(ENDING) {
            let (stem, file) = match attempt(name) {
                Some(at) if at > 1 => (&name[..at - 1], Some(&name[at..])),
                _ => (file_stem(name), None),
            };
            if file.is_some_and(|f| !is_ours(f)) {
                continue;
            }
            let Some(track) = folder_of(&path, stem) else { continue };
            let place = dir.join(&track);
            to(&path, file.map_or_else(|| place.join(format!("{track}{ENDING}")), |f| place.join(TRIES).join(f)));
        } else if !by_track && kind.is_dir() {
            let of_track = |p: &Path| p.is_file() && folder_of(p, name).as_deref() == Some(name);
            let mut any = false;
            let best = path.join(format!("{name}{ENDING}"));
            if of_track(&best) {
                any |= to(&best, dir.join(format!("{name}{ENDING}")));
            }
            let tries = path.join(TRIES);
            for t in std::fs::read_dir(&tries).into_iter().flatten().flatten() {
                let file = t.file_name();
                if let Some(file) = file.to_str().filter(|f| is_ours(f) && of_track(&t.path())) {
                    any |= to(&t.path(), dir.join(format!("{name} {file}")));
                }
            }
            // These only go when nothing is left in them.
            if any {
                let _ = std::fs::remove_dir(&tries);
                let _ = std::fs::remove_dir(&path);
            }
        }
    }
    Ok(out)
}

/// Name of the folder of an autosave called `stem`; `None`: the name is not that of an autosave of its track.
fn folder_of(path: &Path, stem: &str) -> Option<String> {
    let Record::Replay(r) = read_record(FileMeta { path: path.to_string_lossy().into_owned(), size: 0, mtime_ns: 0 }) else { return None };
    let name = stem.strip_suffix(&r.map_uid)?.strip_suffix('_')?;
    let short: String = name.chars().take(NAME_LENGTH).collect();
    Some(format!("{}_{}", short.trim().trim_end_matches('.'), r.map_uid))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(dir: &Path) -> Vec<String> {
        let mut all: Vec<String> = walkdir(dir).into_iter().map(|p| p.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/")).collect();
        all.sort();
        all
    }

    fn walkdir(dir: &Path) -> Vec<PathBuf> {
        let all = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path());
        all.flat_map(|p| if p.is_dir() { walkdir(&p) } else { vec![p] }).collect()
    }

    #[test]
    fn names_of_attempts() {
        assert_eq!(attempt("00042 open 0-12-34 cp2.Replay.Gbx"), Some(0));
        assert_eq!(attempt("My 12345 map_uid 00042 finish 0-12-34.Replay.Gbx"), Some(17));
        assert_eq!(attempt("00042 opening_uid.Replay.Gbx"), None);
        for ours in ["00042 finish 0-12-34", "00001 open 10-02-00 cp12", "123456 finish 1-00-00 (Mod)", "00007 open 0-05-00 cp0 (Mod)"] {
            assert!(is_ours(&format!("{ours}{ENDING}")), "{ours}");
        }
        for other in ["00042 finish", "00042 finish line", "00042 finish 0-12-34 best", "00042 open 0-12-34", "00042 open 0-1-2 cp1", "A 00042 finish 0-12-34"] {
            assert!(!is_ours(&format!("{other}{ENDING}")), "{other}");
        }
    }

    /// What the player keeps in the folder stays, even with names close to ours.
    #[test]
    fn files_of_the_player_stay() {
        let dir = std::env::temp_dir().join(format!("tmf-autosaves-own-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let run = crate::extract::tests::sample_replay("UID");
        for file in ["Best 12345 finish line", "A01_OTHER", "A01_OTHER 00001 finish 0-05-00", "Cup/Cup", "A01_UID/Tries/00002 finish line", "A01_OTHER/Tries/00003 finish 0-05-00"] {
            let path = dir.join(format!("{file}{ENDING}"));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, &run).unwrap();
        }
        std::fs::create_dir_all(dir.join("Later")).unwrap();
        let before = files(&dir);
        for by_track in [true, false] {
            assert_eq!(arrange(&dir, by_track).unwrap(), Moved::default());
            assert_eq!(files(&dir), before);
        }
        assert!(dir.join("Later").is_dir());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `TMF_AUTOSAVES=<copy of a real folder>`: there and back.
    #[test]
    #[ignore = "needs TMF_AUTOSAVES, a copy of a folder with autosaves"]
    fn a_real_folder_there_and_back() {
        let dir = PathBuf::from(std::env::var_os("TMF_AUTOSAVES").expect("TMF_AUTOSAVES"));
        let contents = |dir: &Path| {
            let mut all: Vec<_> = walkdir(dir).iter().map(|p| std::fs::read(p).unwrap()).collect();
            all.sort();
            all
        };
        let before = contents(&dir);
        for by_track in [true, false, true, false] {
            let at = std::time::Instant::now();
            println!("by track {by_track}: {:?} in {:?}, {} beside each other", arrange(&dir, by_track).unwrap(), at.elapsed(), std::fs::read_dir(&dir).unwrap().count());
            assert!(contents(&dir) == before, "no file is lost or changed");
        }
    }

    #[test]
    fn into_folders_and_out_again() {
        let dir = std::env::temp_dir().join(format!("tmf-autosaves-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let long = "A very long name of a track that somebody gave it_UID";
        let replay = |uid: &str| crate::extract::tests::sample_replay(uid);
        for name in ["A01_UID", long, "mine"] {
            std::fs::write(dir.join(format!("{name}{ENDING}")), replay("UID")).unwrap();
        }
        std::fs::write(dir.join("A01_UID 00001 open 0-05-00 cp0.Replay.Gbx"), replay("UID")).unwrap();
        std::fs::write(dir.join("notes.txt"), "x").unwrap();
        let short = "A very long name of a track that somebod_UID";
        assert_eq!(arrange(&dir, true).unwrap(), Moved { files: 3, stayed: 0 });
        let sorted = [format!("{short}/{short}{ENDING}"), "A01_UID/A01_UID.Replay.Gbx".into(), "A01_UID/Tries/00001 open 0-05-00 cp0.Replay.Gbx".into(), "mine.Replay.Gbx".into(), "notes.txt".into()];
        assert_eq!(files(&dir), sorted);
        assert_eq!(arrange(&dir, true).unwrap(), Moved::default(), "sorted already");
        // A file of the player in a folder stays, and so does the folder.
        std::fs::write(dir.join("A01_UID/keep.txt"), "x").unwrap();
        assert_eq!(arrange(&dir, false).unwrap(), Moved { files: 3, stayed: 0 });
        let flat = [format!("{short}{ENDING}"), "A01_UID 00001 open 0-05-00 cp0.Replay.Gbx".into(), "A01_UID.Replay.Gbx".into(), "A01_UID/keep.txt".into(), "mine.Replay.Gbx".into(), "notes.txt".into()];
        assert_eq!(files(&dir), flat);
        // A place that is taken is not written over.
        std::fs::write(dir.join("A01_UID/A01_UID.Replay.Gbx"), "newer").unwrap();
        assert_eq!(arrange(&dir, true).unwrap(), Moved { files: 2, stayed: 1 });
        assert_eq!(std::fs::read(dir.join("A01_UID/A01_UID.Replay.Gbx")).unwrap(), b"newer");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
