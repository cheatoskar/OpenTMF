//! Another lap count for a multi-lap track: ForeverValidator takes the count from the challenge file (body chunk
//! 0x03043018: lap race flag, laps), so a race over the server setting `laps_nblaps` runs on a copy of the file in our
//! cache with that count. Only the physics reads the copy; the player's file stays untouched.

use std::path::{Path, PathBuf};

#[cfg(feature = "fv")]
use tmf_replay::gbx::Container;

#[cfg(feature = "fv")]
const LAPS_CHUNK: u32 = 0x0304_3018;
/// Class id of challenges written before TrackMania United.
#[cfg(feature = "fv")]
const LAPS_CHUNK_OLD: u32 = 0x2400_3018;

/// Position of the payload (lap race flag, laps) in an unpacked challenge body.
#[cfg(feature = "fv")]
fn laps_payload(body: &[u8]) -> Result<usize, String> {
    let head = |id: u32| {
        let mut h = [0u8; 12];
        h[..4].copy_from_slice(&id.to_le_bytes());
        h[4..8].copy_from_slice(b"PIKS");
        h[8..].copy_from_slice(&8u32.to_le_bytes());
        h
    };
    [LAPS_CHUNK, LAPS_CHUNK_OLD]
        .into_iter()
        .find_map(|id| body.windows(12).position(|w| w == head(id)))
        .map(|p| p + 12)
        .filter(|p| p + 8 <= body.len())
        .ok_or_else(|| "the track has no lap count".to_string())
}

/// `challenge` with `laps` laps; an error for a track without laps.
#[cfg(feature = "fv")]
pub fn with_laps(challenge: &[u8], laps: u32) -> Result<Vec<u8>, String> {
    let mut c = Container::parse(challenge).map_err(|e| e.to_string())?;
    let p = laps_payload(&c.body)?;
    if c.body[p..p + 4] != 1u32.to_le_bytes() {
        return Err("the track has no laps".into());
    }
    c.body[p + 4..p + 8].copy_from_slice(&laps.max(1).to_le_bytes());
    c.write().map_err(|e| e.to_string())
}

#[cfg(not(feature = "fv"))]
pub fn track_with_laps(_track: &Path, _laps: u32) -> Result<PathBuf, String> {
    Err("no real physics in this build".into())
}

/// The file to open for a race over `laps` laps on `track`: a copy in our cache, reused for the same track and count.
#[cfg(feature = "fv")]
pub fn track_with_laps(track: &Path, laps: u32) -> Result<PathBuf, String> {
    use std::hash::{Hash, Hasher};
    let bytes = crate::race_rules::challenge_bytes(std::fs::read(track).map_err(|e| format!("{}: {e}", track.display()))?)?;
    let out = with_laps(&bytes, laps)?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    let dir = tmf_paths::cache_dir().unwrap_or_else(std::env::temp_dir).join("laps");
    let path = dir.join(format!("{:016x}-{laps}.Challenge.Gbx", h.finish()));
    if std::fs::read(&path).ok().as_deref() != Some(out.as_slice()) {
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        std::fs::write(&path, &out).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(path)
}

#[cfg(all(test, feature = "fv"))]
mod tests {
    use super::*;

    fn challenge(lap_race: u32, laps: u32) -> Vec<u8> {
        let mut body = vec![0xAB; 40];
        body.extend(LAPS_CHUNK.to_le_bytes());
        body.extend(b"PIKS");
        body.extend(8u32.to_le_bytes());
        body.extend(lap_race.to_le_bytes());
        body.extend(laps.to_le_bytes());
        body.extend([0xCD; 40]);
        Container { version: 6, format: *b"BUCR", class_id: 0x0304_3000, header_chunks: Vec::new(), num_nodes: 1, body }.write().unwrap()
    }

    #[test]
    fn only_the_lap_count_changes() {
        let old = Container::parse(&challenge(1, 3)).unwrap();
        let new = Container::parse(&with_laps(&challenge(1, 3), 5).unwrap()).unwrap();
        let diff: Vec<usize> = (0..old.body.len()).filter(|&i| old.body[i] != new.body[i]).collect();
        assert_eq!((old.body.len(), diff.as_slice()), (new.body.len(), &[56][..]));
        assert_eq!(new.body[56..60], 5u32.to_le_bytes());
    }

    #[test]
    fn a_track_without_laps_is_refused() {
        assert!(with_laps(&challenge(0, 0), 5).is_err());
    }
}
