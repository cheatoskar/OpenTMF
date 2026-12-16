//! A replay's own MediaTracker clip (replay chunk 0x03093015, the last chunk of the body): reading and writing it
//! back into an otherwise untouched replay.
//!
//! Layout of the body's end: `... ghosts, u32 0, u32 0, 0x03093015, clip node or 0xFFFFFFFF, FACADE01`. Only that
//! chunk is replaced; the ghost data, the embedded map and with them the physics inputs stay byte for byte as they
//! were, so the replay simulates exactly as before.

use tmf_gbx::mediatracker::{self, Clip, decode_clip_at};

use crate::gbx::{Container, FACADE, FormatError, Result, err, normalize_class};

const CLIP_CHUNK: u32 = 0x0309_3015;
const REPLAY_GHOSTS_CHUNK: u32 = 0x0309_3014;

/// The clip a replay carries (`None` for the usual "no clip" replay).
pub fn read_clip(replay: &[u8]) -> Result<Option<Clip>> {
    let c = Container::parse(replay)?;
    let at = clip_chunk(&c.body)?;
    if word(&c.body, at + 4) == Some(u32::MAX) {
        return Ok(None);
    }
    decode_clip_at(&c.body, at + 4).map(Some).map_err(|e| FormatError(format!("Replay-Clip: {e}")))
}

/// The replay with its clip replaced (or removed with `None`). Everything else is copied unchanged.
pub fn with_clip(replay: &[u8], clip: Option<&Clip>) -> Result<Vec<u8>> {
    let mut c = Container::parse(replay)?;
    let at = clip_chunk(&c.body)?;
    c.body.truncate(at);
    let nodes = ghost_count(&c.body)? + 1;
    c.body.extend_from_slice(&CLIP_CHUNK.to_le_bytes());
    match clip {
        Some(clip) => {
            // Ghost nodes are 1..=count; the clip's nodes follow. The ghosts already wrote the lookback version.
            let node = tmf_gbx::write_clip_node(clip, nodes, true).map_err(|e| FormatError(format!("write clip: {e}")))?;
            c.body.extend_from_slice(&node.bytes);
            c.num_nodes = c.num_nodes.max(node.next_node);
        }
        None => c.body.extend_from_slice(&u32::MAX.to_le_bytes()),
    }
    c.body.extend_from_slice(&FACADE.to_le_bytes());
    c.write()
}

fn word(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at + 4).map(|w| u32::from_le_bytes(w.try_into().unwrap()))
}

/// Offset of the clip chunk id: the lowest position behind two zero words (end of the ghost list) that is followed
/// by "no clip" or by a clip node that decodes, and whose chunk ends the body.
fn clip_chunk(body: &[u8]) -> Result<usize> {
    if word(body, body.len().saturating_sub(4)) != Some(FACADE) {
        return err("replay body does not end with FACADE01");
    }
    for at in 8..=body.len().saturating_sub(12) {
        if word(body, at).map(normalize_class) != Some(CLIP_CHUNK) || word(body, at - 8) != Some(0) || word(body, at - 4) != Some(0) {
            continue;
        }
        if word(body, at + 4) == Some(u32::MAX) {
            if at + 12 == body.len() {
                return Ok(at);
            }
        } else if word(body, at + 8).map(normalize_class) == Some(mediatracker::CLIP) && decode_clip_at(body, at + 4).is_ok() {
            return Ok(at);
        }
    }
    err("clip chunk 0x03093015 not found")
}

/// Number of ghosts from chunk 0x03093014 (`u32 version, u32 count`).
fn ghost_count(body: &[u8]) -> Result<u32> {
    let mut at = 0;
    for _ in 0..64 {
        let Some(id) = word(body, at).map(normalize_class) else { break };
        if id == REPLAY_GHOSTS_CHUNK {
            return word(body, at + 8).ok_or_else(|| FormatError("replay ghost list truncated".into()));
        }
        at += 4;
        if id == 0x0309_3002 {
            at += 4 + word(body, at).ok_or_else(|| FormatError("replay truncated".into()))? as usize;
        } else if matches!(id, 0x0309_300B | 0x0309_300C | 0x0309_300E | 0x0309_3010) {
            at += 4;
        } else if id == 0x0309_3011 {
            // Empty chunk of older game versions.
        } else if word(body, at) == Some(crate::gbx::SKIP) {
            at += 8 + word(body, at + 4).ok_or_else(|| FormatError("replay truncated".into()))? as usize;
        } else {
            break;
        }
    }
    err("replay ghost list not found")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_gbx::mediatracker::{Block, Track};

    fn clip() -> Clip {
        Clip {
            name: "Test".into(),
            tracks: vec![Track {
                name: "Cam".into(),
                keep_playing: false,
                blocks: vec![
                    Block::CameraGame { start: 0.0, end: 2.0, camera: "Behind".into(), clip_ent_id: -1 },
                    Block::Ghost { start: 0.0, end: 4.0, ghost_node: 1, inline: false, offset: 0.0, ghost_raw: Vec::new() },
                ],
                extra: [0, 0],
            }],
            local_player_clip_ent_index: -1,
        }
    }

    /// Smallest replay container the clip code accepts: map chunk, ghost list with one fake ghost, no clip.
    fn tiny_replay() -> Vec<u8> {
        let mut body = Vec::new();
        for w in [0x0309_3002u32, 4, 0xDEAD_BEEF, 0x0309_3014, 7, 1, 1, 0x0309_2000, FACADE, 0, 0, CLIP_CHUNK, u32::MAX, FACADE] {
            body.extend_from_slice(&w.to_le_bytes());
        }
        Container { version: 6, format: *b"BUCR", class_id: 0x0309_3000, header_chunks: Vec::new(), num_nodes: 2, body }.write().unwrap()
    }

    #[test]
    fn writes_reads_and_removes_a_clip() {
        let original = tiny_replay();
        assert_eq!(read_clip(&original).unwrap(), None);
        let with = with_clip(&original, Some(&clip())).unwrap();
        assert_eq!(read_clip(&with).unwrap(), Some(clip()));
        let (a, b) = (Container::parse(&original).unwrap(), Container::parse(&with).unwrap());
        let keep = a.body.len() - 8;
        assert_eq!(a.body[..keep], b.body[..keep], "everything before the clip chunk is untouched");
        assert!(b.num_nodes > a.num_nodes);
        let without = with_clip(&with, None).unwrap();
        assert_eq!(Container::parse(&without).unwrap().body, a.body);
        let mut other = clip();
        other.name = "Second".into();
        assert_eq!(read_clip(&with_clip(&with, Some(&other)).unwrap()).unwrap(), Some(other));
    }

    #[test]
    fn rejects_files_without_the_clip_chunk() {
        let mut c = Container::parse(&tiny_replay()).unwrap();
        c.body.truncate(c.body.len() - 12);
        c.body.extend_from_slice(&FACADE.to_le_bytes());
        assert!(read_clip(&c.write().unwrap()).is_err());
    }
}
