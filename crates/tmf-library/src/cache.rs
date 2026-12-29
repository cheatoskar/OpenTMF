//! Binary cache (postcard) with magic and format version.
//!
//! File layout: `"TMLB"` | u32 format version (LE) | u32 segment count | per segment u32 byte length |
//! segments. Each segment is `postcard(Vec<Record>)`; records are sorted by path
//! and distributed consecutively over the segments. This lets the cache be decoded
//! in parallel (rayon), which shortens the warm start at ~19,000 files considerably.
//! Writes are atomic: first `<name>.tmp`, then rename.

use crate::model::Record;
use crate::scan::CacheStatus;
use rayon::prelude::*;
use std::io;
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 4] = b"TMLB";
/// Bump on every change to `Record`, its subtypes or the layout.
pub const FORMAT_VERSION: u32 = 7;
/// Target records per segment.
const SEGMENT_RECORDS: usize = 1024;
const MAX_SEGMENTS: usize = 4096;

/// Default location: `%LOCALAPPDATA%\tmnf-rust\library.bin` or `tmf_paths::library_cache_file`
/// (never under Documents\TrackMania).
pub fn default_cache_path() -> PathBuf {
    tmf_paths::library_cache_file()
        .unwrap_or_else(|| std::env::temp_dir().join(tmf_paths::APP_DIR).join("library.bin"))
}

/// Reads the cache. If it is missing or invalid, an empty list plus a status is returned.
pub fn load(path: &Path) -> (Vec<Record>, CacheStatus) {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return (Vec::new(), CacheStatus::Missing),
        Err(e) => return (Vec::new(), CacheStatus::Invalid(format!("unreadable: {e}"))),
    };
    decode(&bytes)
}

pub fn decode(bytes: &[u8]) -> (Vec<Record>, CacheStatus) {
    let invalid = |m: String| (Vec::new(), CacheStatus::Invalid(m));
    if bytes.len() < 12 || &bytes[..4] != MAGIC {
        return invalid("wrong magic".into());
    }
    let u32_at = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
    let version = u32_at(4);
    if version != FORMAT_VERSION {
        return invalid(format!("format version {version}, expected {FORMAT_VERSION}"));
    }
    let n = u32_at(8) as usize;
    if n > MAX_SEGMENTS || bytes.len() < 12 + n * 4 {
        return invalid("segment table implausible".into());
    }
    let mut segs: Vec<&[u8]> = Vec::with_capacity(n);
    let mut off = 12 + n * 4;
    for i in 0..n {
        let len = u32_at(12 + i * 4) as usize;
        let Some(seg) = bytes.get(off..off + len) else {
            return invalid("segment past end of file".into());
        };
        segs.push(seg);
        off += len;
    }
    let parts: Result<Vec<Vec<Record>>, postcard::Error> =
        segs.par_iter().map(|s| postcard::from_bytes::<Vec<Record>>(s)).collect();
    match parts {
        Ok(parts) => {
            let mut all = Vec::with_capacity(parts.iter().map(Vec::len).sum());
            for p in parts {
                all.extend(p);
            }
            (all, CacheStatus::Loaded)
        }
        Err(e) => invalid(format!("decode error: {e}")),
    }
}

pub fn encode(records: &[Record]) -> Result<Vec<u8>, postcard::Error> {
    let chunks: Vec<&[Record]> = if records.is_empty() { Vec::new() } else { records.chunks(SEGMENT_RECORDS).collect() };
    let blobs: Result<Vec<Vec<u8>>, postcard::Error> = chunks.par_iter().map(postcard::to_stdvec).collect();
    let blobs = blobs?;
    let mut out = Vec::with_capacity(12 + blobs.len() * 4 + blobs.iter().map(Vec::len).sum::<usize>());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    out.extend_from_slice(&(blobs.len() as u32).to_le_bytes());
    for b in &blobs {
        out.extend_from_slice(&(b.len() as u32).to_le_bytes());
    }
    for b in &blobs {
        out.extend_from_slice(b);
    }
    Ok(out)
}

/// Writes the cache atomically (the directory is created if needed).
pub fn save(path: &Path, records: &[Record]) -> io::Result<()> {
    let bytes = encode(records).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, &bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;

    fn sample() -> Vec<Record> {
        let file = |p: &str| FileMeta { path: p.into(), size: 123, mtime_ns: -5 };
        vec![
            Record::Map(MapEntry {
                file: file("a"),
                uid: "U".into(),
                name_raw: "$oN".into(),
                name_clean: "N".into(),
                environment: Environment::Bay,
                author: "me".into(),
                map_type: MapType::Stunts,
                laps: 3,
                bronze_ms: Some(1),
                silver_ms: None,
                gold_ms: Some(3),
                author_ms: Some(4),
                author_score: Some(0),
                thumbnail: Some(Thumbnail { offset: 99, len: 7 }),
                own_blocks: true,
            }),
            Record::Replay(ReplayEntry {
                file: file("b"),
                map_uid: "U".into(),
                time_ms: Some(1234),
                player_raw: "p".into(),
                player_clean: "p".into(),
                login: "l".into(),
                environment: Environment::Bay,
                map_author: "me".into(),
                autosave: true,
                mods: Some(crate::model::ModRun { modes: "portal".into(), time_ms: Some(5) }),
            }),
            Record::Other(OtherEntry { file: file("c"), class_id: 0x0309_2000 }),
            Record::Failed(FailedEntry { file: file("d"), kind: ErrorKind::Truncated, detail: "x".into() }),
        ]
    }

    #[test]
    fn roundtrip() {
        let recs = sample();
        let bytes = encode(&recs).unwrap();
        let (back, status) = decode(&bytes);
        assert_eq!(status, CacheStatus::Loaded);
        assert_eq!(back, recs);
    }

    #[test]
    fn roundtrip_many_segments_keeps_order() {
        let recs: Vec<Record> = (0..SEGMENT_RECORDS * 2 + 17)
            .map(|i| {
                Record::Other(OtherEntry {
                    file: FileMeta { path: format!("p{i:06}"), size: i as u64, mtime_ns: 1 },
                    class_id: 7,
                })
            })
            .collect();
        let (back, status) = decode(&encode(&recs).unwrap());
        assert_eq!(status, CacheStatus::Loaded);
        assert_eq!(back, recs);
        // empty list
        let (back, status) = decode(&encode(&[]).unwrap());
        assert_eq!((back.len(), status), (0, CacheStatus::Loaded));
    }

    #[test]
    fn rejects_bad_magic_version_and_truncation() {
        let bytes = encode(&sample()).unwrap();
        assert!(matches!(decode(b"XXXX\x01\0\0\0").1, CacheStatus::Invalid(_)));
        let mut v = bytes.clone();
        v[4] = 99;
        assert!(matches!(decode(&v).1, CacheStatus::Invalid(_)));
        let (r, s) = decode(&bytes[..bytes.len() - 5]);
        assert!(r.is_empty() && matches!(s, CacheStatus::Invalid(_)));
        // corrupt segment count
        let mut v = bytes.clone();
        v[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(matches!(decode(&v).1, CacheStatus::Invalid(_)));
        assert!(matches!(decode(b"").1, CacheStatus::Invalid(_)));
    }

    #[test]
    fn save_and_load_file_atomically() {
        let dir = std::env::temp_dir().join(format!("tmf-library-test-{}-cache", std::process::id()));
        let p = dir.join("sub").join("library.bin");
        assert_eq!(load(&p).1, CacheStatus::Missing);
        save(&p, &sample()).unwrap();
        save(&p, &sample()).unwrap(); // overwrite
        let (r, s) = load(&p);
        assert_eq!((r.len(), s), (4, CacheStatus::Loaded));
        assert!(!p.with_extension("bin.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn default_path_is_not_under_trackmania_documents() {
        let p = default_cache_path();
        let s = p.to_string_lossy().to_ascii_lowercase();
        assert!(s.ends_with("tmnf-rust\\library.bin") || s.ends_with("tmnf-rust/library.bin"));
        assert!(!s.contains("documents"));
    }
}
