//! The library: load/update the index and query it.

use crate::cache;
use crate::model::*;
use crate::scan::{self, CacheStatus, ScanReport};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Instant;

#[derive(Debug, Clone, Default)]
pub struct OpenOptions {
    /// Number of read threads; `None` = rayon default (number of logical cores).
    pub threads: Option<usize>,
    /// Write the cache after changes (default: yes).
    pub no_save: bool,
}

/// Default roots: `Documents\TrackMania\Tracks` (inside the prefix under Wine), see `tmf_paths::tracks_dirs`.
pub fn default_roots() -> Vec<PathBuf> {
    tmf_paths::tracks_dirs()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MapSort {
    #[default]
    Name,
    /// File modification time.
    Date,
    /// Author time (maps without a time last).
    AuthorTime,
}

#[derive(Debug, Clone, Default)]
pub struct MapQuery {
    pub environment: Option<Environment>,
    pub map_type: Option<MapType>,
    /// All words must occur in name, author or file name (case-insensitive).
    pub text: Option<String>,
    pub sort: MapSort,
    /// Reverse the sort order (name: Z-A, date: newest first, author time: slowest first).
    pub descending: bool,
    /// The same map UID only once (the newest file each).
    pub unique_uid: bool,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Autosaves {
    #[default]
    Include,
    Exclude,
    Only,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReplaySort {
    /// File modification time.
    #[default]
    Date,
    /// Time (replays without a time last).
    Time,
    /// Player name without format codes.
    Player,
}

#[derive(Debug, Clone, Default)]
pub struct ReplayQuery {
    pub environment: Option<Environment>,
    pub map_uid: Option<String>,
    /// All words must occur in player name, login or file name.
    pub text: Option<String>,
    pub autosaves: Autosaves,
    pub sort: ReplaySort,
    pub descending: bool,
    pub limit: Option<usize>,
}

pub struct Library {
    pub(crate) maps: Vec<MapEntry>,
    pub(crate) replays: Vec<ReplayEntry>,
    pub(crate) others: Vec<OtherEntry>,
    failures: Vec<FailedEntry>,
    /// Indices into `maps`, sorted by UID; built on first UID access.
    map_by_uid: OnceLock<Vec<u32>>,
    /// Indices into `replays`, sorted by UID; built on first UID access.
    replay_by_uid: OnceLock<Vec<u32>>,
    /// Directory index for [`Library::list_dir`]; built on first use.
    pub(crate) dir_index: OnceLock<crate::tree::DirIndex>,
    pub(crate) best_with_autosaves: OnceLock<HashMap<String, u32>>,
    pub(crate) best_without_autosaves: OnceLock<HashMap<String, u32>>,
    report: ScanReport,
}

impl Library {
    /// Loads the index and reconciles it with the file system. Unchanged files come from the
    /// cache, only new or changed ones are read (in parallel, only the GBX header).
    /// Afterwards the index is ready; the cache is rewritten on changes.
    pub fn open(roots: &[PathBuf], cache_path: &Path) -> Library {
        Self::open_with(roots, cache_path, &OpenOptions::default())
    }

    pub fn open_with(roots: &[PathBuf], cache_path: &Path, opts: &OpenOptions) -> Library {
        let t_all = Instant::now();
        let mut report = ScanReport::default();
        let (records, status, changed) = run_in_pool(opts.threads, || {
            // Decode the cache and walk the file system concurrently; reconciliation follows.
            let ((records, status, t_load), (walked, t_walk)) = rayon::join(
                || {
                    let t = Instant::now();
                    let (r, s) = cache::load(cache_path);
                    (r, s, t.elapsed())
                },
                || {
                    let t = Instant::now();
                    (scan::walk(roots), t.elapsed())
                },
            );
            report.t_load_cache = t_load;
            report.t_walk = t_walk;
            report.cache_status = status.clone();
            let (records, changed) = scan::reconcile(records, walked, &mut report);
            (records, status, changed)
        });

        if (changed || status != CacheStatus::Loaded) && !opts.no_save {
            let t = Instant::now();
            let mut sorted = records;
            sorted.sort_unstable_by(|a, b| a.file().path.cmp(&b.file().path));
            match cache::save(cache_path, &sorted) {
                Ok(()) => report.cache_saved = true,
                Err(e) => report.cache_save_error = Some(e.to_string()),
            }
            report.t_save = t.elapsed();
            let mut lib = Self::from_records(sorted, report);
            lib.report.t_total = t_all.elapsed();
            return lib;
        }
        let mut lib = Self::from_records(records, report);
        lib.report.t_total = t_all.elapsed();
        lib
    }

    /// Load only the cache, without touching the file system. For the instant start of the menu:
    /// show this first, then [`Library::refresh`] in the background.
    pub fn load_cached(cache_path: &Path) -> Library {
        let t = Instant::now();
        let (records, status) = cache::load(cache_path);
        let report = ScanReport {
            found: records.len(),
            reused: records.len(),
            cache_status: status,
            t_load_cache: t.elapsed(),
            t_total: t.elapsed(),
            ..Default::default()
        };
        Self::from_records(records, report)
    }

    /// Reconciles the index with the file system again (e.g. in the background after `load_cached`)
    /// and writes the cache on changes. Returns the report.
    pub fn refresh(&mut self, roots: &[PathBuf], cache_path: &Path, opts: &OpenOptions) -> &ScanReport {
        let t_all = Instant::now();
        let records = std::mem::take(self).into_records();
        let mut report = ScanReport { cache_status: CacheStatus::Loaded, ..Default::default() };
        let (mut records, changed) = run_in_pool(opts.threads, || {
            let t = Instant::now();
            let walked = scan::walk(roots);
            report.t_walk = t.elapsed();
            scan::reconcile(records, walked, &mut report)
        });
        if changed && !opts.no_save {
            let t = Instant::now();
            records.sort_unstable_by(|a, b| a.file().path.cmp(&b.file().path));
            match cache::save(cache_path, &records) {
                Ok(()) => report.cache_saved = true,
                Err(e) => report.cache_save_error = Some(e.to_string()),
            }
            report.t_save = t.elapsed();
        }
        *self = Self::from_records(records, report);
        self.report.t_total = t_all.elapsed();
        &self.report
    }

    fn from_records(records: Vec<Record>, report: ScanReport) -> Library {
        let mut lib = Library {
            maps: Vec::new(),
            replays: Vec::new(),
            others: Vec::new(),
            failures: Vec::new(),
            map_by_uid: OnceLock::new(),
            replay_by_uid: OnceLock::new(),
            dir_index: OnceLock::new(),
            best_with_autosaves: OnceLock::new(),
            best_without_autosaves: OnceLock::new(),
            report,
        };
        for r in records {
            match r {
                Record::Map(e) => lib.maps.push(e),
                Record::Replay(e) => lib.replays.push(e),
                Record::Other(e) => lib.others.push(e),
                Record::Failed(e) => lib.failures.push(e),
            }
        }
        lib
    }

    fn into_records(self) -> Vec<Record> {
        let mut v = Vec::with_capacity(self.maps.len() + self.replays.len() + self.others.len() + self.failures.len());
        v.extend(self.maps.into_iter().map(Record::Map));
        v.extend(self.replays.into_iter().map(Record::Replay));
        v.extend(self.others.into_iter().map(Record::Other));
        v.extend(self.failures.into_iter().map(Record::Failed));
        v
    }

    /// Leaves tracks out of the index in memory; the cache keeps them.
    pub fn leave_out(&mut self, uids: &[&str]) {
        self.maps.retain(|m| !uids.contains(&m.uid.as_str()));
        (self.map_by_uid, self.dir_index) = (OnceLock::new(), OnceLock::new());
    }

    // ---- Raw access -------------------------------------------------------------------

    pub fn maps(&self) -> &[MapEntry] {
        &self.maps
    }

    pub fn replays(&self) -> &[ReplayEntry] {
        &self.replays
    }

    /// Valid GBX files of other classes (ghosts, clips, campaigns ...).
    pub fn others(&self) -> &[OtherEntry] {
        &self.others
    }

    /// Files whose header could not be read (with cause).
    pub fn failures(&self) -> &[FailedEntry] {
        &self.failures
    }

    /// Report of the last reconciliation (counters, timings, cache status).
    pub fn report(&self) -> &ScanReport {
        &self.report
    }

    // ---- Queries ----------------------------------------------------------------------

    fn map_index(&self) -> &[u32] {
        self.map_by_uid.get_or_init(|| {
            let mut v: Vec<u32> = (0..self.maps.len() as u32).collect();
            v.sort_unstable_by(|&a, &b| self.maps[a as usize].uid.cmp(&self.maps[b as usize].uid));
            v
        })
    }

    fn replay_index(&self) -> &[u32] {
        self.replay_by_uid.get_or_init(|| {
            let mut v: Vec<u32> = (0..self.replays.len() as u32).collect();
            v.sort_unstable_by(|&a, &b| self.replays[a as usize].map_uid.cmp(&self.replays[b as usize].map_uid));
            v
        })
    }

    /// Maps with this UID (several files possible), sorted by path.
    pub fn maps_by_uid(&self, uid: &str) -> Vec<&MapEntry> {
        let idx = self.map_index();
        let lo = idx.partition_point(|&i| self.maps[i as usize].uid.as_str() < uid);
        let mut v: Vec<&MapEntry> = idx[lo..]
            .iter()
            .map(|&i| &self.maps[i as usize])
            .take_while(|m| m.uid == uid)
            .collect();
        v.sort_by(|a, b| a.file.path.cmp(&b.file.path));
        v
    }

    /// All replays for a map, fastest first (without a time last).
    pub fn replays_for_map(&self, uid: &str) -> Vec<&ReplayEntry> {
        let idx = self.replay_index();
        let lo = idx.partition_point(|&i| self.replays[i as usize].map_uid.as_str() < uid);
        let mut v: Vec<&ReplayEntry> = idx[lo..]
            .iter()
            .map(|&i| &self.replays[i as usize])
            .take_while(|r| r.map_uid == uid)
            .collect();
        v.sort_by(|a, b| cmp_time(a.time_ms, b.time_ms).then_with(|| a.file.path.cmp(&b.file.path)));
        v
    }

    /// Fastest replay for a map.
    pub fn best_replay(&self, uid: &str, include_autosaves: bool) -> Option<&ReplayEntry> {
        self.replays_for_map(uid)
            .into_iter()
            .find(|r| r.time_ms.is_some() && (include_autosaves || !r.autosave))
    }

    /// Best time per map UID over all replays (one pass, without sorting).
    pub fn best_replays(&self, include_autosaves: bool) -> HashMap<&str, &ReplayEntry> {
        let mut best: HashMap<&str, &ReplayEntry> = HashMap::new();
        for r in &self.replays {
            let Some(t) = r.time_ms else { continue };
            if r.autosave && !include_autosaves {
                continue;
            }
            best.entry(r.map_uid.as_str())
                .and_modify(|b| {
                    if t < b.time_ms.unwrap_or(u32::MAX) {
                        *b = r;
                    }
                })
                .or_insert(r);
        }
        best
    }

    pub fn query_maps(&self, q: &MapQuery) -> Vec<&MapEntry> {
        let words = words(q.text.as_deref());
        let mut v: Vec<&MapEntry> = self
            .maps
            .iter()
            .filter(|m| q.environment.is_none_or(|e| m.environment == e))
            .filter(|m| q.map_type.is_none_or(|t| m.map_type == t))
            .filter(|m| {
                words.is_empty() || {
                    let hay = format!("{} {} {}", m.name_clean, m.author, m.file.file_name()).to_lowercase();
                    words.iter().all(|w| hay.contains(w.as_str()))
                }
            })
            .collect();
        if q.unique_uid {
            let mut newest: HashMap<&str, &MapEntry> = HashMap::new();
            for m in &v {
                newest
                    .entry(m.uid.as_str())
                    .and_modify(|b| {
                        if (m.file.mtime_ns, &m.file.path) > (b.file.mtime_ns, &b.file.path) {
                            *b = m;
                        }
                    })
                    .or_insert(m);
            }
            v.retain(|m| std::ptr::eq(newest[m.uid.as_str()], *m));
        }
        match q.sort {
            MapSort::Name => v.sort_by_cached_key(|m| (m.name_clean.to_lowercase(), m.file.path.clone())),
            MapSort::Date => v.sort_by(|a, b| a.file.mtime_ns.cmp(&b.file.mtime_ns).then_with(|| a.file.path.cmp(&b.file.path))),
            MapSort::AuthorTime => v.sort_by(|a, b| {
                cmp_time(a.author_ms, b.author_ms).then_with(|| a.name_clean.to_lowercase().cmp(&b.name_clean.to_lowercase()))
            }),
        }
        if q.descending {
            v.reverse();
        }
        if let Some(n) = q.limit {
            v.truncate(n);
        }
        v
    }

    pub fn query_replays(&self, q: &ReplayQuery) -> Vec<&ReplayEntry> {
        let words = words(q.text.as_deref());
        let mut v: Vec<&ReplayEntry> = self
            .replays
            .iter()
            .filter(|r| q.environment.is_none_or(|e| r.environment == e))
            .filter(|r| q.map_uid.as_deref().is_none_or(|u| r.map_uid == u))
            .filter(|r| match q.autosaves {
                Autosaves::Include => true,
                Autosaves::Exclude => !r.autosave,
                Autosaves::Only => r.autosave,
            })
            .filter(|r| {
                words.is_empty() || {
                    let hay = format!("{} {} {}", r.player_clean, r.login, r.file.file_name()).to_lowercase();
                    words.iter().all(|w| hay.contains(w.as_str()))
                }
            })
            .collect();
        match q.sort {
            ReplaySort::Date => v.sort_by(|a, b| a.file.mtime_ns.cmp(&b.file.mtime_ns).then_with(|| a.file.path.cmp(&b.file.path))),
            ReplaySort::Time => v.sort_by(|a, b| cmp_time(a.time_ms, b.time_ms).then_with(|| a.file.path.cmp(&b.file.path))),
            ReplaySort::Player => v.sort_by_cached_key(|r| (r.player_clean.to_lowercase(), r.file.path.clone())),
        }
        if q.descending {
            v.reverse();
        }
        if let Some(n) = q.limit {
            v.truncate(n);
        }
        v
    }

    /// Number of maps per environment (non-empty only, in fixed order).
    pub fn map_counts_by_environment(&self) -> Vec<(Environment, usize)> {
        let mut c: HashMap<Environment, usize> = HashMap::new();
        for m in &self.maps {
            *c.entry(m.environment).or_default() += 1;
        }
        Environment::ALL.iter().filter_map(|e| c.get(e).map(|&n| (*e, n))).collect()
    }

    /// Errors grouped by cause, most frequent first.
    pub fn failures_by_cause(&self) -> Vec<(ErrorKind, usize)> {
        let mut c: HashMap<ErrorKind, usize> = HashMap::new();
        for f in &self.failures {
            *c.entry(f.kind).or_default() += 1;
        }
        let mut v: Vec<_> = c.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        v
    }

    /// Copper cost of a map (`price` of the header `<desc>`, the "889C" on the original's track cards), read from
    /// the file on demand like [`Library::thumbnail`]; `None` when the attribute or the file is missing.
    pub fn price(&self, map: &MapEntry) -> Option<u32> {
        let buf = crate::extract::read_window(&map.file).ok()?;
        crate::extract::map_price_mood(&buf).0
    }

    /// Loads the preview JPEG of a map from the file only now.
    /// `Ok(None)` if the map has no thumbnail. The bytes are a JPEG; TM usually stores it
    /// upside down (rows bottom to top), the caller may have to flip it.
    pub fn thumbnail(&self, map: &MapEntry) -> std::io::Result<Option<Vec<u8>>> {
        let Some(t) = map.thumbnail else { return Ok(None) };
        let mut f = std::fs::File::open(map.file.path())?;
        f.seek(SeekFrom::Start(t.offset))?;
        let mut buf = vec![0u8; t.len as usize];
        f.read_exact(&mut buf)?;
        if buf.len() < 2 || buf[..2] != [0xFF, 0xD8] {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "thumbnail is not a JPEG (file changed since indexing?)",
            ));
        }
        Ok(Some(buf))
    }
}

impl Default for Library {
    fn default() -> Self {
        Library::from_records(Vec::new(), ScanReport::default())
    }
}

/// Time comparison: smaller first, `None` last.
fn cmp_time(a: Option<u32>, b: Option<u32>) -> Ordering {
    match (a, b) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn words(text: Option<&str>) -> Vec<String> {
    text.map(|t| t.split_whitespace().map(str::to_lowercase).collect()).unwrap_or_default()
}

fn run_in_pool<R: Send>(threads: Option<usize>, f: impl FnOnce() -> R + Send) -> R {
    match threads {
        Some(n) if n > 0 => match rayon::ThreadPoolBuilder::new().num_threads(n).build() {
            Ok(pool) => pool.install(f),
            Err(_) => f(),
        },
        _ => f(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gbx::testutil::{map_file, replay_file};
    use std::fs;

    struct Fixture {
        dir: PathBuf,
        cache: PathBuf,
    }

    impl Fixture {
        fn new(tag: &str) -> Fixture {
            let dir = std::env::temp_dir().join(format!("tmf-library-test-{}-lib-{tag}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("Replays").join("Autosaves")).unwrap();
            fs::create_dir_all(dir.join("Challenges")).unwrap();
            let cache = dir.join("cache-out").join("library.bin");
            Fixture { dir, cache }
        }
        fn put(&self, rel: &str, bytes: &[u8]) {
            fs::write(self.dir.join(rel), bytes).unwrap();
        }
        fn roots(&self) -> Vec<PathBuf> {
            vec![self.dir.join("Challenges"), self.dir.join("Replays")]
        }
        fn open(&self) -> Library {
            Library::open(&self.roots(), &self.cache)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn populate(f: &Fixture) {
        f.put("Challenges/Sweet.Challenge.Gbx", &map_file("UID_A", "$oSweet Tech", "Stadium", 27030, Some(&[0xFF, 0xD8, 9, 9, 0xFF, 0xD9])));
        f.put("Challenges/Zebra.Challenge.Gbx", &map_file("UID_B", "Zebra", "Rally", 41000, None));
        f.put("Challenges/Alpha.Challenge.Gbx", &map_file("UID_C", "alpha tech", "Stadium", 15000, None));
        f.put("Challenges/kaputt.Challenge.Gbx", b"fake map");
        f.put("Replays/r1.Replay.Gbx", &replay_file("UID_A", 28000));
        f.put("Replays/r2.Replay.Gbx", &replay_file("UID_A", 27500));
        f.put("Replays/Autosaves/auto.Replay.Gbx", &replay_file("UID_A", 27000));
        f.put("Replays/r3.Replay.Gbx", &replay_file("UID_C", 16000));
        f.put("Replays/notes.txt", b"ignoriert");
    }

    #[test]
    fn cold_then_warm_then_incremental() {
        let f = Fixture::new("incr");
        populate(&f);

        let lib = f.open();
        let r = lib.report();
        assert_eq!((r.found, r.reused, r.read), (8, 0, 8));
        assert_eq!(r.cache_status, CacheStatus::Missing);
        assert!(r.cache_saved, "{:?}", r.cache_save_error);
        assert_eq!((lib.maps().len(), lib.replays().len(), lib.failures().len()), (3, 4, 1));
        assert_eq!(lib.failures_by_cause(), vec![(ErrorKind::NotGbx, 1)]);
        assert_eq!(r.ignored_non_gbx, 1);

        // Warm: everything from the cache, nothing read, nothing written.
        let lib = f.open();
        let r = lib.report();
        assert_eq!((r.found, r.reused, r.read, r.removed), (8, 8, 0, 0));
        assert_eq!(r.cache_status, CacheStatus::Loaded);
        assert!(!r.cache_saved);
        assert_eq!(lib.maps().len(), 3);

        // Cache-only start yields the same data without the file system.
        let quick = Library::load_cached(&f.cache);
        assert_eq!((quick.maps().len(), quick.replays().len()), (3, 4));

        // Change: different size -> exactly one file is re-read.
        f.put("Replays/r1.Replay.Gbx", &replay_file("UID_B", 12345));
        fs::remove_file(f.dir.join("Replays/r3.Replay.Gbx")).unwrap();
        f.put("Challenges/Neu.Challenge.Gbx", &map_file("UID_D", "Neu", "Snow", 1, None));
        let lib = f.open();
        let r = lib.report();
        assert_eq!((r.found, r.reused, r.read, r.removed), (8, 6, 2, 1), "{r:?}");
        assert!(r.cache_saved);
        assert_eq!(lib.replays_for_map("UID_B")[0].time_ms, Some(12345));
        assert_eq!(lib.replays_for_map("UID_C").len(), 0);
        assert_eq!(lib.maps().len(), 4);

        // And warm again.
        let lib = f.open();
        assert_eq!((lib.report().reused, lib.report().read), (8, 0));
    }

    #[test]
    fn refresh_picks_up_changes_after_quick_start() {
        let f = Fixture::new("refresh");
        populate(&f);
        drop(f.open());
        let mut lib = Library::load_cached(&f.cache);
        f.put("Challenges/Neu.Challenge.Gbx", &map_file("UID_D", "Neu", "Snow", 1, None));
        let r = lib.refresh(&f.roots(), &f.cache, &OpenOptions::default());
        assert_eq!((r.read, r.reused), (1, 8));
        assert_eq!(lib.maps().len(), 4);
        assert_eq!(Library::load_cached(&f.cache).maps().len(), 4);
    }

    #[test]
    fn corrupt_or_foreign_cache_is_rebuilt() {
        let f = Fixture::new("corrupt");
        populate(&f);
        fs::create_dir_all(f.cache.parent().unwrap()).unwrap();
        fs::write(&f.cache, b"das ist kein cache").unwrap();
        let lib = f.open();
        assert!(matches!(lib.report().cache_status, CacheStatus::Invalid(_)));
        assert_eq!(lib.report().read, 8);
        assert_eq!(f.open().report().cache_status, CacheStatus::Loaded);
    }

    #[test]
    fn map_queries_filter_and_sort() {
        let f = Fixture::new("maps");
        populate(&f);
        let lib = f.open();
        let names = |v: Vec<&MapEntry>| v.iter().map(|m| m.name_clean.clone()).collect::<Vec<_>>();

        assert_eq!(names(lib.query_maps(&MapQuery::default())), ["alpha tech", "Sweet Tech", "Zebra"]);
        let q = MapQuery { environment: Some(Environment::Stadium), text: Some("TECH".into()), ..Default::default() };
        assert_eq!(names(lib.query_maps(&q)), ["alpha tech", "Sweet Tech"]);
        let q = MapQuery { environment: Some(Environment::Rally), ..Default::default() };
        assert_eq!(names(lib.query_maps(&q)), ["Zebra"]);
        let q = MapQuery { text: Some("tech sweet".into()), ..Default::default() };
        assert_eq!(names(lib.query_maps(&q)), ["Sweet Tech"]);
        let q = MapQuery { sort: MapSort::AuthorTime, ..Default::default() };
        assert_eq!(names(lib.query_maps(&q)), ["alpha tech", "Sweet Tech", "Zebra"]);
        let q = MapQuery { sort: MapSort::AuthorTime, descending: true, limit: Some(1), ..Default::default() };
        assert_eq!(names(lib.query_maps(&q)), ["Zebra"]);
        let q = MapQuery { text: Some("sweet".into()), ..Default::default() };
        assert_eq!(lib.query_maps(&q)[0].name_raw, "$oSweet Tech");
    }

    #[test]
    fn unique_uid_keeps_newest_file() {
        let f = Fixture::new("uniq");
        f.put("Challenges/a.Challenge.Gbx", &map_file("SAME", "Eins", "Stadium", 10, None));
        let lib = f.open();
        assert_eq!(lib.query_maps(&MapQuery { unique_uid: true, ..Default::default() }).len(), 1);
        f.put("Challenges/b.Challenge.Gbx", &map_file("SAME", "Zwei", "Stadium", 10, None));
        let lib = f.open();
        assert_eq!(lib.maps().len(), 2);
        let u = lib.query_maps(&MapQuery { unique_uid: true, ..Default::default() });
        assert_eq!(u.len(), 1);
        assert_eq!(lib.maps_by_uid("SAME").len(), 2);
        assert!(lib.maps_by_uid("NOPE").is_empty());
    }

    #[test]
    fn replay_queries_best_times_and_autosaves() {
        let f = Fixture::new("replays");
        populate(&f);
        let lib = f.open();

        let times: Vec<_> = lib.replays_for_map("UID_A").iter().map(|r| r.time_ms.unwrap()).collect();
        assert_eq!(times, [27000, 27500, 28000]);
        assert_eq!(lib.best_replay("UID_A", true).unwrap().time_ms, Some(27000));
        assert!(lib.best_replay("UID_A", true).unwrap().autosave);
        assert_eq!(lib.best_replay("UID_A", false).unwrap().time_ms, Some(27500));
        assert!(lib.best_replay("UID_B", true).is_none());

        let best = lib.best_replays(false);
        assert_eq!(best.len(), 2);
        assert_eq!(best["UID_C"].time_ms, Some(16000));

        let q = ReplayQuery { autosaves: Autosaves::Only, ..Default::default() };
        assert_eq!(lib.query_replays(&q).len(), 1);
        let q = ReplayQuery { map_uid: Some("UID_A".into()), autosaves: Autosaves::Exclude, sort: ReplaySort::Time, ..Default::default() };
        let t: Vec<_> = lib.query_replays(&q).iter().map(|r| r.time_ms.unwrap()).collect();
        assert_eq!(t, [27500, 28000]);
        let q = ReplayQuery { sort: ReplaySort::Time, descending: true, limit: Some(1), ..Default::default() };
        assert_eq!(lib.query_replays(&q)[0].time_ms, Some(28000));
    }

    #[test]
    fn thumbnail_is_loaded_lazily_and_checked() {
        let f = Fixture::new("thumb");
        populate(&f);
        let lib = f.open();
        let sweet = lib.maps_by_uid("UID_A")[0];
        assert_eq!(lib.thumbnail(sweet).unwrap().unwrap(), [0xFF, 0xD8, 9, 9, 0xFF, 0xD9]);
        let zebra = lib.maps_by_uid("UID_B")[0];
        assert!(lib.thumbnail(zebra).unwrap().is_none());
        // File is overwritten after indexing: no silent garbage, but an error.
        f.put("Challenges/Sweet.Challenge.Gbx", &vec![0u8; 400]);
        assert!(lib.thumbnail(sweet).is_err());
    }

    #[test]
    fn empty_and_missing_roots_give_empty_library() {
        let f = Fixture::new("empty");
        let lib = Library::open(&[f.dir.join("gibt-es-nicht")], &f.cache);
        assert_eq!((lib.maps().len(), lib.replays().len()), (0, 0));
        assert_eq!(lib.report().dir_errors.len(), 1);
        assert!(lib.query_maps(&MapQuery::default()).is_empty());
        assert!(lib.replays_for_map("x").is_empty());
    }

    #[test]
    fn explicit_thread_count_works() {
        let f = Fixture::new("threads");
        populate(&f);
        let lib = Library::open_with(&f.roots(), &f.cache, &OpenOptions { threads: Some(2), no_save: true });
        assert_eq!(lib.maps().len(), 3);
        assert!(!f.cache.exists(), "no_save must not write anything");
    }
}
