//! Local best times per track (FUNKTIONSUMFANG 2.10, basis for the local leaderboard 2.11).
//!
//! One text file, `%LOCALAPPDATA%\tmnf-rust\records.tsv` by default: a version line, then one line
//! per run, tab-separated:
//!
//! ```text
//! tmnf-rust records 1
//! <map uid> <map name> <finish ms> <unix ms> <login> <nickname> <respawns> <cp ms,cp ms,...> <replay path>
//! ```
//!
//! Strings escape `\`, tab, CR and LF as `\\`, `\t`, `\r`, `\n`; the replay path is empty when the
//! run has no file. Only the [`RecordStore::keep`] fastest runs per track are kept (ties: the
//! earlier run ranks first, as in the game). A single file rather than one per track: map uids
//! differ in letter case only, which case-insensitive file systems would merge. Lines this version
//! cannot parse are kept unchanged; a file with a newer version line is never overwritten.
//! The best run's ghost is the track's autosave (`ReplayStore::autosave_path`), which the
//! [`RunRecorder`](crate::RunRecorder) writes in the same step.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::file::ReplayFile;

const MAGIC: &str = "tmnf-rust records";
const VERSION: u32 = 1;
pub const FILE_NAME: &str = "records.tsv";
/// Runs kept per track by default.
pub const DEFAULT_KEEP: usize = 10;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunRecord {
    pub map_uid: String,
    /// With format codes, as in the map.
    pub map_name: String,
    pub finish_ms: u32,
    /// When the run was driven (milliseconds since 1970, UTC).
    pub unix_ms: u64,
    pub login: String,
    /// With format codes.
    pub nickname: String,
    pub respawns: u32,
    /// Race time per checkpoint including lap lines and the finish.
    pub checkpoints: Vec<u32>,
    /// Replay file of this run, if one was written (the autosave for the best run).
    pub replay: Option<PathBuf>,
}

impl RunRecord {
    /// The finished run of a replay file (`None` without a finish time); the date is the file's
    /// modification time.
    pub fn from_replay(file: &ReplayFile, path: &Path) -> Option<RunRecord> {
        let info = file.info.as_ref()?;
        let finish_ms = info.time_ms?;
        let map = file.map_info().ok()?;
        let unix_ms = std::fs::metadata(path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as u64);
        Some(RunRecord {
            map_uid: map.uid().to_string(),
            map_name: map.name.clone(),
            finish_ms,
            unix_ms,
            login: info.login.clone(),
            nickname: info.nickname.clone(),
            respawns: file.ghost.respawns.unwrap_or(0),
            checkpoints: file.ghost.checkpoints.iter().map(|c| c.0).filter(|&t| t != u32::MAX).collect(),
            replay: Some(path.to_path_buf()),
        })
    }
}

/// Outcome of [`RecordStore::submit`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordUpdate {
    /// Place among the kept runs (0 = best); `None`: not fast enough to be kept.
    pub rank: Option<usize>,
    /// Best time before this run.
    pub previous_best_ms: Option<u32>,
}

impl RecordUpdate {
    /// Strictly faster than the previous best, or the first finish on the track.
    pub fn is_new_best(&self) -> bool {
        self.rank == Some(0)
    }
}

#[derive(Debug)]
pub struct RecordError(pub String);

impl std::fmt::Display for RecordError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for RecordError {}

impl From<std::io::Error> for RecordError {
    fn from(e: std::io::Error) -> Self {
        RecordError(e.to_string())
    }
}

/// All tracks of one records file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Records {
    /// Runs per map uid, fastest first.
    pub tracks: BTreeMap<String, Vec<RunRecord>>,
    /// Lines this version could not read, kept as they are.
    pub unknown_lines: Vec<String>,
}

impl Records {
    pub fn track(&self, map_uid: &str) -> &[RunRecord] {
        self.tracks.get(map_uid).map_or(&[], Vec::as_slice)
    }

    pub fn best(&self, map_uid: &str) -> Option<&RunRecord> {
        self.track(map_uid).first()
    }

    pub fn parse(text: &str) -> Result<Records, RecordError> {
        let mut lines = text.lines();
        match lines.next().map(str::trim_end) {
            None | Some("") => return Ok(Records::default()),
            Some(head) => {
                let version = head
                    .strip_prefix(MAGIC)
                    .and_then(|v| v.trim().parse::<u32>().ok())
                    .ok_or_else(|| RecordError(format!("not a best-times file (first line {head:?})")))?;
                if version > VERSION {
                    return Err(RecordError(format!("best-times file version {version} is newer than {VERSION}")));
                }
            }
        }
        let mut r = Records::default();
        for line in lines.filter(|l| !l.trim().is_empty()) {
            match parse_line(line) {
                Some(run) => r.tracks.entry(run.map_uid.clone()).or_default().push(run),
                None => r.unknown_lines.push(line.to_string()),
            }
        }
        for runs in r.tracks.values_mut() {
            runs.sort_by_key(|x| (x.finish_ms, x.unix_ms));
        }
        Ok(r)
    }

    pub fn to_text(&self) -> String {
        let mut s = format!("{MAGIC} {VERSION}\n");
        for run in self.tracks.values().flatten() {
            let cps: Vec<String> = run.checkpoints.iter().map(u32::to_string).collect();
            let fields = [
                escape(&run.map_uid),
                escape(&run.map_name),
                run.finish_ms.to_string(),
                run.unix_ms.to_string(),
                escape(&run.login),
                escape(&run.nickname),
                run.respawns.to_string(),
                cps.join(","),
                run.replay.as_deref().map_or_else(String::new, |p| escape(&p.to_string_lossy())),
            ];
            s.push_str(&fields.join("\t"));
            s.push('\n');
        }
        for l in &self.unknown_lines {
            s.push_str(l);
            s.push('\n');
        }
        s
    }

    /// Inserts `run` and keeps the `keep` fastest runs of its track. A replay file belongs to one
    /// run: older runs naming the same file (an overwritten autosave) lose their file.
    pub fn insert(&mut self, run: RunRecord, keep: usize) -> RecordUpdate {
        let runs = self.tracks.entry(run.map_uid.clone()).or_default();
        if run.replay.is_some() {
            for r in runs.iter_mut().filter(|r| r.replay == run.replay) {
                r.replay = None;
            }
        }
        let previous_best_ms = runs.first().map(|r| r.finish_ms);
        let pos = runs.partition_point(|r| (r.finish_ms, r.unix_ms) <= (run.finish_ms, run.unix_ms));
        runs.insert(pos, run);
        runs.truncate(keep.max(1));
        RecordUpdate { rank: (pos < runs.len()).then_some(pos), previous_best_ms }
    }
}

fn parse_line(line: &str) -> Option<RunRecord> {
    let f: Vec<&str> = line.split('\t').collect();
    if f.len() != 9 {
        return None;
    }
    let checkpoints = if f[7].is_empty() {
        Vec::new()
    } else {
        f[7].split(',').map(|v| v.parse().ok()).collect::<Option<Vec<u32>>>()?
    };
    let map_uid = unescape(f[0])?;
    if map_uid.is_empty() {
        return None;
    }
    Some(RunRecord {
        map_uid,
        map_name: unescape(f[1])?,
        finish_ms: f[2].parse().ok()?,
        unix_ms: f[3].parse().ok()?,
        login: unescape(f[4])?,
        nickname: unescape(f[5])?,
        respawns: f[6].parse().ok()?,
        checkpoints,
        replay: if f[8].is_empty() { None } else { Some(PathBuf::from(unescape(f[8])?)) },
    })
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out
}

fn unescape(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        out.push(match it.next()? {
            '\\' => '\\',
            't' => '\t',
            'n' => '\n',
            'r' => '\r',
            _ => return None,
        });
    }
    Some(out)
}

/// The records file. Every call reads the file anew (it is small), so several readers and the
/// recorder never work on stale data; writes replace it atomically.
#[derive(Clone, Debug)]
pub struct RecordStore {
    path: PathBuf,
    keep: usize,
}

impl RecordStore {
    /// `%LOCALAPPDATA%\tmnf-rust\records.tsv` (`tmf_paths::data_dir`).
    #[cfg(feature = "physics")]
    pub fn default_path() -> Option<PathBuf> {
        tmf_paths::data_dir().map(|d| d.join(FILE_NAME))
    }

    #[cfg(feature = "physics")]
    pub fn open_default() -> Result<RecordStore, RecordError> {
        Self::default_path()
            .map(RecordStore::new)
            .ok_or_else(|| RecordError("no data folder (LOCALAPPDATA or HOME not set)".into()))
    }

    pub fn new(path: PathBuf) -> RecordStore {
        RecordStore { path, keep: DEFAULT_KEEP }
    }

    pub fn with_keep(mut self, keep: usize) -> RecordStore {
        self.keep = keep.max(1);
        self
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn keep(&self) -> usize {
        self.keep
    }

    /// All records; an absent file is empty.
    pub fn load(&self) -> Result<Records, RecordError> {
        match std::fs::read_to_string(&self.path) {
            Ok(text) => Records::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Records::default()),
            Err(e) => Err(RecordError(format!("{}: {e}", self.path.display()))),
        }
    }

    /// Kept runs of one track, fastest first.
    pub fn track(&self, map_uid: &str) -> Result<Vec<RunRecord>, RecordError> {
        Ok(self.load()?.track(map_uid).to_vec())
    }

    pub fn best(&self, map_uid: &str) -> Result<Option<RunRecord>, RecordError> {
        Ok(self.load()?.best(map_uid).cloned())
    }

    /// Adds a finished run and saves the file.
    pub fn submit(&self, run: RunRecord) -> Result<RecordUpdate, RecordError> {
        let mut all = self.load()?;
        let update = all.insert(run, self.keep);
        self.save(&all)?;
        Ok(update)
    }

    /// Removes every run of a track (e.g. "reset best time").
    pub fn clear_track(&self, map_uid: &str) -> Result<(), RecordError> {
        let mut all = self.load()?;
        if all.tracks.remove(map_uid).is_some() {
            self.save(&all)?;
        }
        Ok(())
    }

    fn save(&self, all: &Records) -> Result<(), RecordError> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("tsv.tmp");
        std::fs::write(&tmp, all.to_text())?;
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }
}

/// Milliseconds since 1970 (UTC) now.
pub fn now_unix_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(uid: &str, ms: u32, at: u64) -> RunRecord {
        RunRecord {
            map_uid: uid.into(),
            map_name: "$o$f00C15\tSpeed".into(),
            finish_ms: ms,
            unix_ms: at,
            login: "login".into(),
            nickname: "$f00Nick\\name\n".into(),
            respawns: 1,
            checkpoints: vec![ms / 2, ms],
            replay: Some(PathBuf::from(r"C:\data\replays\Autosaves\C15_x.Replay.Gbx")),
        }
    }

    fn temp_store(name: &str) -> RecordStore {
        let dir = std::env::temp_dir().join(format!("tmf-records-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        RecordStore::new(dir.join(FILE_NAME))
    }

    #[test]
    fn text_round_trip_keeps_every_field() {
        let mut r = Records::default();
        r.insert(run("uidA", 48_690, 1), 10);
        r.insert(RunRecord { replay: None, checkpoints: vec![], ..run("uida", 50_000, 2) }, 10);
        r.unknown_lines.push("from a newer minor version\tx".into());
        let back = Records::parse(&r.to_text()).unwrap();
        assert_eq!(back, r);
        assert_eq!(back.best("uidA").unwrap().nickname, "$f00Nick\\name\n");
        assert_eq!(back.track("uida").len(), 1, "uids differing in case are different tracks");
    }

    #[test]
    fn ranking_keeps_the_fastest_and_earlier_ties() {
        let mut r = Records::default();
        assert_eq!(r.insert(run("u", 50_000, 1), 3), RecordUpdate { rank: Some(0), previous_best_ms: None });
        assert!(r.insert(run("u", 49_000, 2), 3).is_new_best());
        let tie = r.insert(run("u", 49_000, 3), 3);
        assert_eq!(tie, RecordUpdate { rank: Some(1), previous_best_ms: Some(49_000) });
        assert!(!tie.is_new_best(), "equal time does not beat the best");
        assert_eq!(r.insert(run("u", 60_000, 4), 3).rank, None, "slower than the kept runs");
        assert_eq!(r.insert(run("u", 10_000, 5), 3).rank, Some(0));
        let times: Vec<(u32, u64)> = r.track("u").iter().map(|x| (x.finish_ms, x.unix_ms)).collect();
        assert_eq!(times, [(10_000, 5), (49_000, 2), (49_000, 3)]);
        let with_file: Vec<bool> = r.track("u").iter().map(|x| x.replay.is_some()).collect();
        assert_eq!(with_file, [true, false, false], "the overwritten autosave belongs to the newest run");
    }

    #[test]
    fn store_persists_and_refuses_newer_files() {
        let store = temp_store("persist").with_keep(2);
        assert_eq!(store.best("u").unwrap(), None);
        store.submit(run("u", 50_000, 1)).unwrap();
        let up = store.submit(run("u", 40_000, 2)).unwrap();
        assert_eq!(up.previous_best_ms, Some(50_000));
        assert!(up.is_new_best());
        store.submit(run("v", 30_000, 3)).unwrap();
        assert_eq!(store.track("u").unwrap().len(), 2);
        assert_eq!(store.best("u").unwrap().unwrap().finish_ms, 40_000);
        store.clear_track("u").unwrap();
        assert!(store.track("u").unwrap().is_empty());
        assert_eq!(store.best("v").unwrap().unwrap().finish_ms, 30_000);

        std::fs::write(store.path(), "tmnf-rust records 99\nanything\n").unwrap();
        assert!(store.submit(run("u", 1, 4)).is_err());
        assert_eq!(std::fs::read_to_string(store.path()).unwrap(), "tmnf-rust records 99\nanything\n");
        std::fs::write(store.path(), "something else\n").unwrap();
        assert!(store.load().is_err(), "foreign file is not overwritten");
        let _ = std::fs::remove_dir_all(store.path().parent().unwrap());
    }

    #[test]
    fn unparsable_lines_survive_a_rewrite() {
        let store = temp_store("unknown");
        std::fs::create_dir_all(store.path().parent().unwrap()).unwrap();
        std::fs::write(store.path(), "tmnf-rust records 1\nbroken line\n").unwrap();
        store.submit(run("u", 50_000, 1)).unwrap();
        let text = std::fs::read_to_string(store.path()).unwrap();
        assert!(text.contains("broken line\n") && text.contains("\t50000\t"));
        let _ = std::fs::remove_dir_all(store.path().parent().unwrap());
    }
}
