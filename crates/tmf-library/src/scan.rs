//! Parallel directory walk and incremental reconciliation with the cache.

use crate::extract::read_record;
use crate::model::*;
use rayon::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A found `.gbx` file with metadata (without opening it).
#[derive(Debug)]
pub struct WalkFile {
    pub meta: FileMeta,
}

#[derive(Debug, Default)]
pub struct WalkResult {
    pub files: Vec<WalkFile>,
    /// Directories that could not be read (path, error text).
    pub dir_errors: Vec<(String, String)>,
    /// Files with paths that are not UTF-8.
    pub bad_paths: Vec<String>,
    /// Files without a `.gbx` extension that were skipped.
    pub ignored: usize,
}

fn is_gbx(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("gbx"))
}

fn walk_dir(dir: &Path) -> WalkResult {
    let mut res = WalkResult::default();
    let rd = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) => {
            res.dir_errors.push((dir.display().to_string(), e.to_string()));
            return res;
        }
    };
    let mut subdirs: Vec<PathBuf> = Vec::new();
    for entry in rd {
        let Ok(entry) = entry else { continue };
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_dir() {
            subdirs.push(entry.path());
        } else if ft.is_file() {
            // Exactly one allocation per file (the path); file name and metadata come
            // from the directory listing on Windows, without a further system call.
            let path = entry.path();
            if !is_gbx(&path) {
                res.ignored += 1;
                continue;
            }
            let Ok(md) = entry.metadata() else {
                res.dir_errors.push((path.display().to_string(), "metadata unreadable".into()));
                continue;
            };
            match path.into_os_string().into_string() {
                Ok(p) => res.files.push(WalkFile {
                    meta: FileMeta {
                        path: p,
                        size: md.len(),
                        mtime_ns: md.modified().map(system_time_to_ns).unwrap_or(0),
                    },
                }),
                Err(os) => res.bad_paths.push(os.to_string_lossy().into_owned()),
            }
        }
        // Symlinks/junctions are not followed (no endless loops).
    }
    if !subdirs.is_empty() {
        let subs: Vec<WalkResult> = subdirs.par_iter().map(|d| walk_dir(d)).collect();
        for s in subs {
            res.files.extend(s.files);
            res.dir_errors.extend(s.dir_errors);
            res.bad_paths.extend(s.bad_paths);
            res.ignored += s.ignored;
        }
    }
    res
}

/// Walks all roots in parallel for `.gbx` files.
pub fn walk(roots: &[PathBuf]) -> WalkResult {
    let parts: Vec<WalkResult> = roots.par_iter().map(|r| walk_dir(r)).collect();
    let mut res = WalkResult::default();
    for p in parts {
        res.files.extend(p.files);
        res.dir_errors.extend(p.dir_errors);
        res.bad_paths.extend(p.bad_paths);
        res.ignored += p.ignored;
    }
    // The same file via overlapping roots only once.
    res.files.par_sort_unstable_by(|a, b| a.meta.path.cmp(&b.meta.path));
    res.files.dedup_by(|a, b| a.meta.path == b.meta.path);
    res
}

#[derive(Debug, Clone, Default)]
pub struct ScanReport {
    /// Found .gbx files.
    pub found: usize,
    /// Taken over unchanged from the cache.
    pub reused: usize,
    /// New or changed and therefore read.
    pub read: usize,
    /// Removed from the cache because the file no longer exists.
    pub removed: usize,
    pub ignored_non_gbx: usize,
    pub dir_errors: Vec<(String, String)>,
    pub bad_paths: Vec<String>,
    pub cache_status: CacheStatus,
    pub cache_saved: bool,
    pub cache_save_error: Option<String>,
    pub t_load_cache: Duration,
    pub t_walk: Duration,
    pub t_diff: Duration,
    pub t_read: Duration,
    pub t_save: Duration,
    pub t_total: Duration,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum CacheStatus {
    #[default]
    Missing,
    Loaded,
    /// File present, but unreadable or another format version.
    Invalid(String),
}

/// Reconciles the found files with the known records; reads only what is new/changed.
/// Returns the new record list and a change flag. If nothing changed,
/// `old` is returned unchanged (and unmoved).
///
/// `walked.files` must be sorted by path (which [`walk`] does); `old` is sorted here
/// (linear if the input is already sorted). Reconciliation is a merge join without a hash table.
pub fn reconcile(mut old: Vec<Record>, walked: WalkResult, report: &mut ScanReport) -> (Vec<Record>, bool) {
    let t = std::time::Instant::now();
    old.sort_unstable_by(|a, b| a.file().path.cmp(&b.file().path));

    let mut drop_idx: Vec<usize> = Vec::new();
    let mut todo: Vec<FileMeta> = Vec::new();
    let mut removed = 0usize;
    let mut i = 0usize;
    for f in walked.files {
        while i < old.len() && old[i].file().path < f.meta.path {
            drop_idx.push(i);
            removed += 1;
            i += 1;
        }
        if i < old.len() && old[i].file().path == f.meta.path {
            let of = old[i].file();
            if of.size != f.meta.size || of.mtime_ns != f.meta.mtime_ns {
                drop_idx.push(i);
                todo.push(f.meta);
            }
            i += 1;
        } else {
            todo.push(f.meta);
        }
    }
    while i < old.len() {
        drop_idx.push(i);
        removed += 1;
        i += 1;
    }

    report.reused = old.len() - drop_idx.len();
    report.removed = removed;
    report.read = todo.len();
    report.found = report.reused + todo.len();
    report.ignored_non_gbx = walked.ignored;
    report.dir_errors = walked.dir_errors;
    report.bad_paths = walked.bad_paths;

    if !drop_idx.is_empty() {
        let mut n = 0usize;
        let mut next = drop_idx.iter().copied().peekable();
        old.retain(|_| {
            let k = next.next_if_eq(&n).is_none();
            n += 1;
            k
        });
    }
    report.t_diff = t.elapsed();

    let t = std::time::Instant::now();
    let fresh: Vec<Record> = todo.into_par_iter().map(read_record).collect();
    report.t_read = t.elapsed();
    let changed = !fresh.is_empty() || !drop_idx.is_empty();
    old.extend(fresh);
    (old, changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{FileMeta, OtherEntry};
    use std::time::SystemTime;

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tmf-library-test-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn other(path: &str, size: u64, mtime: i64) -> Record {
        Record::Other(OtherEntry { file: FileMeta { path: path.into(), size, mtime_ns: mtime }, class_id: 1 })
    }

    fn walked(files: &[(&str, u64, i64)]) -> WalkResult {
        WalkResult {
            files: files
                .iter()
                .map(|(p, s, m)| WalkFile { meta: FileMeta { path: (*p).into(), size: *s, mtime_ns: *m } })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn unchanged_files_are_reused_without_reading() {
        let old = vec![other("a", 1, 10), other("b", 2, 20)];
        let mut rep = ScanReport::default();
        let (out, changed) = reconcile(old.clone(), walked(&[("a", 1, 10), ("b", 2, 20)]), &mut rep);
        assert!(!changed);
        assert_eq!(out, old);
        assert_eq!((rep.found, rep.reused, rep.read, rep.removed), (2, 2, 0, 0));
    }

    #[test]
    fn removed_new_and_changed_files_are_detected() {
        // "a" unchanged, "b" changed (mtime), "c" removed, "d" new; files "b" and "d"
        // do not exist, reading them fails in a controlled way (I/O), which suffices here.
        let old = vec![other("a", 1, 10), other("b", 2, 20), other("c", 3, 30)];
        let mut rep = ScanReport::default();
        let (out, changed) = reconcile(old, walked(&[("a", 1, 10), ("b", 2, 21), ("d", 4, 40)]), &mut rep);
        assert!(changed);
        assert_eq!((rep.found, rep.reused, rep.read, rep.removed), (3, 1, 2, 1));
        assert_eq!(out.len(), 3);
        let mut paths: Vec<_> = out.iter().map(|r| r.file().path.clone()).collect();
        paths.sort();
        assert_eq!(paths, ["a", "b", "d"]);
        assert!(matches!(out.iter().find(|r| r.file().path == "a"), Some(Record::Other(_))));
        assert!(matches!(out.iter().find(|r| r.file().path == "b"), Some(Record::Failed(_))));
    }

    #[test]
    fn size_change_alone_triggers_reread() {
        let mut rep = ScanReport::default();
        let (_, changed) = reconcile(vec![other("a", 1, 10)], walked(&[("a", 2, 10)]), &mut rep);
        assert!(changed);
        assert_eq!(rep.read, 1);
    }

    #[test]
    fn walk_finds_gbx_recursively_case_insensitive_and_skips_other_files() {
        let d = tmpdir("walk");
        fs::create_dir_all(d.join("sub").join("deep")).unwrap();
        fs::write(d.join("a.Challenge.Gbx"), b"x").unwrap();
        fs::write(d.join("sub").join("b.replay.gbx"), b"xy").unwrap();
        fs::write(d.join("sub").join("deep").join("c.GBX"), b"xyz").unwrap();
        fs::write(d.join("sub").join("readme.txt"), b"t").unwrap();
        let w = walk(&[d.clone(), d.join("sub")]); // overlapping roots: no duplicates
        let names: Vec<_> = w.files.iter().map(|f| f.meta.file_name().to_string()).collect();
        assert_eq!(names.len(), 3, "{names:?}");
        assert_eq!(w.ignored, 2); // readme.txt, twice via the overlapping root
        let c = w.files.iter().find(|f| f.meta.file_name() == "c.GBX").unwrap();
        assert_eq!(c.meta.size, 3);
        assert!(c.meta.modified() > SystemTime::UNIX_EPOCH);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn missing_root_is_reported_not_fatal() {
        let w = walk(&[PathBuf::from("Z:/gibt/es/nicht/tmf-library")]);
        assert!(w.files.is_empty());
        assert_eq!(w.dir_errors.len(), 1);
    }
}
