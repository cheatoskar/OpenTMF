//! Find the lightmap cache of a map.
//!
//! Established (behaviour of the original):
//! The assignment does **not** go by file name but by `SHmsPackLightMapCacheId`
//! = (challenge UID, decoration/mood, atlas size), which is stored in the `LightMapCache.Gbx` of every ZIP.
//! File name: `<32 hex>_<author>.<map name>[.<quality>].<mood>.LightMap.zip`
//! (quality is absent at default = 2048²). Locations:
//! - bundled: `<game>/GameData/LightmapsCache/{Common,Nations,United}/`
//! - self-computed / downloaded online: `C:/ProgramData/TrackMania/Cache/` (TMF, both games).
//!
//! The `.Challenge.Gbx` itself holds **no** lightmap in TMF (checked: C15-Speed from the
//! replay and all 26 maps under `Documents/TrackMania/Tracks`, no chunk 0x0304303D).

use std::collections::{HashMap, HashSet};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use rayon::prelude::*;

use crate::cache::{CacheInfo, CacheMap};
use crate::gbx::{Error, Gbx, Reader, Result, err};

/// Identifier of a map for the lightmap search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapIdent {
    pub uid: String,
    pub environment: String,
    pub author: String,
    pub name: String,
    /// Mood (decoration), e.g. `Sunset`, `Day`, `Night`, `Sunrise`.
    pub decoration: String,
}

/// Reads UID, name and mood from header chunk 0x03043003 of a `.Challenge.Gbx`; older headers with
/// class 0x24003000 count like the current ones (`tmf_gbx::ident::normalize_id`).
pub fn map_ident(challenge_gbx: &[u8]) -> Result<MapIdent> {
    let i = tmf_gbx::ident::challenge_ident(challenge_gbx).map_err(|e| Error(e.to_string()))?;
    Ok(MapIdent {
        uid: i.uid,
        environment: i.environment,
        author: i.author,
        name: i.name,
        decoration: mood_name(&i.decoration),
    })
}

/// Mood name of a decoration: `30x30Sunset` -> `Sunset`, `30x30` or empty -> `Day`
/// (evidence in `tmf_mood::Mood::from_decoration`); unknown stays unchanged.
pub fn mood_name(decoration: &str) -> String {
    tmf_mood::Mood::from_decoration(decoration).map_or_else(|| decoration.to_string(), |m| m.name().to_string())
}

/// Extracts the embedded challenge from a `.Replay.Gbx` (body chunk 0x03093002).
pub fn challenge_from_replay(replay_gbx: &[u8]) -> Result<Vec<u8>> {
    let g = Gbx::parse(replay_gbx)?;
    let mut r = Reader::new(&g.body);
    // In TMF replays 0x03093002 is the first body chunk.
    if r.remaining() >= 8 {
        let id = r.u32()?;
        if id == 0x0309_3002 || id == 0x2403_F002 {
            let n = r.u32()? as usize;
            return Ok(r.take(n)?.to_vec());
        }
    }
    err("replay without embedded challenge (chunk 0x03093002)")
}

/// Default search locations: `LightmapsCache` of the install and TM's cache (`tmf_paths::lightmap_cache_dirs`),
/// our own bakes last ([`crate::bakefile::bake_dir`]); TM's atlas wins if both exist.
pub fn default_search_dirs(game_dir: &Path) -> Vec<PathBuf> {
    let mut d = game_cache_dirs(game_dir);
    d.extend(crate::bakefile::bake_dir());
    d
}

/// Only the game's storage locations (without our bakes), e.g. for comparison.
pub fn game_cache_dirs(game_dir: &Path) -> Vec<PathBuf> {
    tmf_paths::lightmap_cache_dirs(game_dir)
}

/// A found cache file.
#[derive(Debug, Clone)]
pub struct CacheFile {
    pub path: PathBuf,
    pub info: CacheInfo,
}

const INDEX_MAGIC: &[u8; 8] = b"LMIDX001";
const INDEX_VERSION: u32 = 1;

#[derive(Debug, Clone)]
struct ZipMeta {
    path: PathBuf,
    key: String,
    len: u64,
    mtime_secs: u64,
    mtime_nanos: u32,
}

#[derive(Debug, Clone)]
struct IndexEntry {
    len: u64,
    mtime_secs: u64,
    mtime_nanos: u32,
    info: Option<CacheInfo>,
}

#[derive(Default)]
struct IndexState {
    loaded: bool,
    entries: HashMap<String, IndexEntry>,
}

static INDEX: OnceLock<Mutex<IndexState>> = OnceLock::new();

fn path_key(p: &Path) -> String {
    let s = p.to_string_lossy();
    if cfg!(windows) {
        s.to_ascii_lowercase()
    } else {
        s.into_owned()
    }
}

fn dir_prefix(d: &Path) -> String {
    let mut s = path_key(d);
    if !s.ends_with(std::path::MAIN_SEPARATOR) && !s.ends_with('/') {
        s.push(std::path::MAIN_SEPARATOR);
    }
    s
}

fn file_stamp(meta: &std::fs::Metadata) -> (u64, u64, u32) {
    let len = meta.len();
    let (secs, nanos) = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or((0, 0), |d| (d.as_secs(), d.subsec_nanos()));
    (len, secs, nanos)
}

fn collect_zips(dir: &Path, out: &mut Vec<ZipMeta>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else {
            continue;
        };
        if ft.is_dir() {
            collect_zips(&e.path(), out);
        } else if ft.is_file()
            && e.file_name()
                .to_str()
                .is_some_and(|n| n.to_ascii_lowercase().ends_with(".lightmap.zip"))
        {
            let path = e.path();
            let (len, mtime_secs, mtime_nanos) = e.metadata().map_or((0, 0, 0), |m| file_stamp(&m));
            let key = path_key(&path);
            out.push(ZipMeta {
                path,
                key,
                len,
                mtime_secs,
                mtime_nanos,
            });
        }
    }
}

/// Reads a file from a lightmap ZIP.
pub fn read_zip_entry(zip_path: &Path, name: &str) -> Result<Vec<u8>> {
    let f =
        std::fs::File::open(zip_path).map_err(|e| Error(format!("{}: {e}", zip_path.display())))?;
    let mut z = zip::ZipArchive::new(BufReader::new(f))
        .map_err(|e| Error(format!("{}: {e}", zip_path.display())))?;
    let mut entry = z
        .by_name(name)
        .map_err(|e| Error(format!("{} in {}: {e}", name, zip_path.display())))?;
    let mut v = Vec::with_capacity(entry.size().min(16 * 1024 * 1024) as usize);
    entry
        .read_to_end(&mut v)
        .map_err(|e| Error(format!("{name}: {e}")))?;
    Ok(v)
}

fn index_file_path() -> Option<PathBuf> {
    tmf_paths::cache_dir().map(|d| d.join("lightmap-index-v1.bin"))
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&(s.len() as u32).to_le_bytes());
    out.extend_from_slice(s.as_bytes());
}

fn encode_index(entries: &HashMap<String, IndexEntry>) -> Vec<u8> {
    let mut out = Vec::with_capacity(entries.len() * 128);
    out.extend_from_slice(INDEX_MAGIC);
    out.extend_from_slice(&INDEX_VERSION.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for (k, e) in entries {
        put_str(&mut out, k);
        out.extend_from_slice(&e.len.to_le_bytes());
        out.extend_from_slice(&e.mtime_secs.to_le_bytes());
        out.extend_from_slice(&e.mtime_nanos.to_le_bytes());
        match &e.info {
            Some(c) => {
                out.push(1);
                put_str(&mut out, &c.map_uid);
                put_str(&mut out, &c.decoration);
                out.push(u8::from(c.flag));
                for v in c.params_u32 {
                    out.extend_from_slice(&v.to_le_bytes());
                }
                for v in c.params_f32 {
                    out.extend_from_slice(&v.to_bits().to_le_bytes());
                }
                out.extend_from_slice(&c.sort_mode.to_le_bytes());
                out.extend_from_slice(&c.alloc_mode.to_le_bytes());
                out.extend_from_slice(&c.size.to_le_bytes());
                out.extend_from_slice(&(c.maps.len() as u32).to_le_bytes());
                for m in &c.maps {
                    for v in [m.cols, m.rows, m.used, m.outside_cols, m.outside_rows] {
                        out.extend_from_slice(&v.to_le_bytes());
                    }
                }
            }
            None => out.push(0),
        }
    }
    out
}

fn decode_index(bytes: &[u8]) -> Option<HashMap<String, IndexEntry>> {
    if bytes.len() < 16 || &bytes[..8] != INDEX_MAGIC {
        return None;
    }
    let mut r = Reader::at(bytes, 8);
    if r.u32().ok()? != INDEX_VERSION {
        return None;
    }
    let count = r.u32().ok()? as usize;
    if count > 100_000 {
        return None;
    }
    let mut entries = HashMap::with_capacity(count);
    for _ in 0..count {
        let key = r.string().ok()?;
        let len_lo = r.u32().ok()? as u64;
        let len_hi = r.u32().ok()? as u64;
        let len = len_lo | (len_hi << 32);
        let secs_lo = r.u32().ok()? as u64;
        let secs_hi = r.u32().ok()? as u64;
        let mtime_secs = secs_lo | (secs_hi << 32);
        let mtime_nanos = r.u32().ok()?;
        let has_info = r.u8().ok()?;
        let info = if has_info == 1 {
            let map_uid = r.string().ok()?;
            let decoration = r.string().ok()?;
            let flag = r.u8().ok()? != 0;
            let params_u32 = [r.u32().ok()?, r.u32().ok()?, r.u32().ok()?];
            let params_f32 = [r.f32().ok()?, r.f32().ok()?];
            let sort_mode = r.u32().ok()?;
            let alloc_mode = r.u32().ok()?;
            let size = r.u32().ok()?;
            let n_maps = r.u32().ok()? as usize;
            if n_maps > 64 {
                return None;
            }
            let mut maps = Vec::with_capacity(n_maps);
            for _ in 0..n_maps {
                maps.push(CacheMap {
                    cols: r.u32().ok()?,
                    rows: r.u32().ok()?,
                    used: r.u32().ok()?,
                    outside_cols: r.u32().ok()?,
                    outside_rows: r.u32().ok()?,
                });
            }
            Some(CacheInfo {
                map_uid,
                decoration,
                maps,
                flag,
                params_u32,
                params_f32,
                sort_mode,
                alloc_mode,
                size,
            })
        } else if has_info == 0 {
            None
        } else {
            return None;
        };
        entries.insert(
            key,
            IndexEntry {
                len,
                mtime_secs,
                mtime_nanos,
                info,
            },
        );
    }
    Some(entries)
}

fn load_index_file(path: &Path) -> Option<HashMap<String, IndexEntry>> {
    let bytes = std::fs::read(path).ok()?;
    decode_index(&bytes)
}

fn save_index_file(path: &Path, entries: &HashMap<String, IndexEntry>) {
    let Some(parent) = path.parent() else {
        return;
    };
    if std::fs::create_dir_all(parent).is_err() {
        return;
    }
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    let bytes = encode_index(entries);
    if let Ok(mut f) = std::fs::File::create(&tmp)
        && f.write_all(&bytes).is_ok()
    {
        let _ = std::fs::rename(&tmp, path);
    }
    let _ = std::fs::remove_file(&tmp);
}

/// Looks up all cache files for `uid` + `decoration` (mood case-insensitive).
/// Result sorted by atlas size, descending.
pub fn find_cache_files(dirs: &[PathBuf], uid: &str, decoration: &str) -> Vec<CacheFile> {
    let t0 = std::time::Instant::now();
    let mut zips = Vec::new();
    for d in dirs {
        collect_zips(d, &mut zips);
    }
    let t_collect = t0.elapsed();
    let t_scan0 = std::time::Instant::now();
    let zip_count = zips.len();
    let target_mood = mood_name(decoration);

    let index_path = index_file_path();
    let mutex = INDEX.get_or_init(|| Mutex::new(IndexState::default()));
    let mut state = mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if !state.loaded {
        if let Some(p) = &index_path
            && let Some(loaded) = load_index_file(p)
        {
            state.entries = loaded;
        }
        state.loaded = true;
    }

    let mut to_scan = Vec::new();
    let mut seen = HashSet::with_capacity(zips.len());
    for z in &zips {
        seen.insert(z.key.as_str());
        let hit = state.entries.get(&z.key).is_some_and(|e| {
            z.len > 0 && e.len == z.len && e.mtime_secs == z.mtime_secs && e.mtime_nanos == z.mtime_nanos
        });
        if !hit {
            to_scan.push(z);
        }
    }

    let mut dirty = false;
    if !to_scan.is_empty() {
        let scanned: Vec<(String, IndexEntry)> = to_scan
            .par_iter()
            .map(|z| {
                let info = read_zip_entry(&z.path, "LightMapCache.Gbx")
                    .ok()
                    .and_then(|bytes| CacheInfo::parse(&bytes).ok());
                (
                    z.key.clone(),
                    IndexEntry {
                        len: z.len,
                        mtime_secs: z.mtime_secs,
                        mtime_nanos: z.mtime_nanos,
                        info,
                    },
                )
            })
            .collect();
        for (k, entry) in scanned {
            state.entries.insert(k, entry);
        }
        dirty = true;
    }

    let prefixes: Vec<String> = dirs.iter().map(|d| dir_prefix(d)).collect();
    let before = state.entries.len();
    state.entries.retain(|k, _| {
        seen.contains(k.as_str()) || !prefixes.iter().any(|p| k.starts_with(p))
    });
    if state.entries.len() != before {
        dirty = true;
    }

    if dirty && let Some(p) = &index_path {
        save_index_file(p, &state.entries);
    }

    let mut out = Vec::new();
    for z in &zips {
        if let Some(entry) = state.entries.get(&z.key)
            && let Some(info) = &entry.info
            && info.map_uid == uid
            && (info.decoration.eq_ignore_ascii_case(decoration) || mood_name(&info.decoration) == target_mood)
        {
            out.push(CacheFile {
                path: z.path.clone(),
                info: info.clone(),
            });
        }
    }
    drop(state);

    out.sort_by_key(|c| std::cmp::Reverse(c.info.size));
    if crate::load_timing_enabled() {
        println!(
            "[load-timing] lightmap::find_cache_files: {:.1} ms ({} zips, {} scanned, {} matches; collect {:.1} ms, scan {:.1} ms)",
            t0.elapsed().as_secs_f64() * 1e3,
            zip_count,
            to_scan.len(),
            out.len(),
            t_collect.as_secs_f64() * 1e3,
            t_scan0.elapsed().as_secs_f64() * 1e3,
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_roundtrip_preserves_entries() {
        let mut map = HashMap::new();
        map.insert(
            "c:\\test\\a.lightmap.zip".to_string(),
            IndexEntry {
                len: 123456,
                mtime_secs: 1700000000,
                mtime_nanos: 42,
                info: Some(CacheInfo {
                    map_uid: "uid1".into(),
                    decoration: "Sunset".into(),
                    maps: vec![CacheMap {
                        cols: 49,
                        rows: 49,
                        used: 2318,
                        outside_cols: 6,
                        outside_rows: 10,
                    }],
                    flag: false,
                    params_u32: [1, 25, 25],
                    params_f32: [0.8, 1.25],
                    sort_mode: 1,
                    alloc_mode: 2,
                    size: 2048,
                }),
            },
        );
        map.insert(
            "c:\\test\\bad.lightmap.zip".to_string(),
            IndexEntry {
                len: 10,
                mtime_secs: 1,
                mtime_nanos: 2,
                info: None,
            },
        );
        let bytes = encode_index(&map);
        let decoded = decode_index(&bytes).expect("decode");
        assert_eq!(decoded.len(), 2);
        assert_eq!(decoded["c:\\test\\a.lightmap.zip"].info, map["c:\\test\\a.lightmap.zip"].info);
        assert_eq!(decoded["c:\\test\\bad.lightmap.zip"].info, None);
    }
}
