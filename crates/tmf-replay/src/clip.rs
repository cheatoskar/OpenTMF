//! A replay's own MediaTracker clip (replay chunk 0x03093015, the last chunk of the body): reading and writing it
//! back into an otherwise untouched replay.
//!
//! Layout of the body's end: `... ghosts, u32 0, u32 0, 0x03093015, clip node or 0xFFFFFFFF, FACADE01`. Only that
//! chunk is replaced; the ghost data, the embedded map and with them the physics inputs stay byte for byte as they
//! were, so the replay simulates exactly as before.
//!
//! Replays of game version 0.1.9 (`TMr.6`, ghost list 0x03093004) end in `... ghosts, u32 0, u32 0, 0x03093007, 0x0309300C clip
//! node or 0xFFFFFFFF, 0x0309300E, 0x03093011, 0x03093013, FACADE01`. TmForever reads each chunk on its own and both clip
//! chunks into the same field (analysis of the original executable), but once it has seen 0x0309300C it adds a track for
//! every ghost to the clip (analysis of the original executable). So a clip goes into 0x03093015 here too and the empty old chunk goes.

use tmf_gbx::mediatracker::{self, Clip, decode_clip_at};

use crate::file::ReplayFile;
use crate::gbx::{Container, FACADE, FormatError, Result, SKIP, err, normalize_class};

const CLIP_CHUNK: u32 = 0x0309_3015;
const REPLAY_GHOSTS_CHUNK: u32 = 0x0309_3014;
const OLD_GHOSTS_CHUNK: u32 = 0x0309_3004;
const OLD_CLIP_CHUNK: u32 = 0x0309_300C;

/// The clip a replay carries (`None` for the usual "no clip" replay). A clip in the chunk of older game versions counts as
/// none, see [`read_old_clip`]; [`with_clip`] refuses such a replay.
pub fn read_clip(replay: &[u8]) -> Result<Option<Clip>> {
    let c = Container::parse(replay)?;
    let at = match old_ghost_list(&c.body) {
        Some(_) => match old_tail(replay, &c.body) {
            Ok(OldTail { clip: Some(at), .. }) => at,
            _ => return Ok(None),
        },
        None => clip_chunk(&c.body)?,
    };
    if word(&c.body, at + 4) == Some(u32::MAX) {
        return Ok(None);
    }
    decode_clip_at(&c.body, at + 4).map(Some).map_err(|e| FormatError(format!("Replay-Clip: {e}")))
}

/// The clip in the chunk of game version 0.1.9, as it lies in the file: the tracks of the ghosts are not in it.
pub fn read_old_clip(replay: &[u8]) -> Result<Option<Clip>> {
    let c = Container::parse(replay)?;
    if old_ghost_list(&c.body).is_none() {
        return Ok(None);
    }
    // Two zero words end the ghost list.
    let mut at = c.body.len() - ReplayFile::parse_current(replay)?.body_tail.len() + 8;
    if (word(&c.body, at).map(normalize_class), word(&c.body, at + 4)) == (Some(0x0309_3007), Some(SKIP)) {
        at += 12 + word(&c.body, at + 8).ok_or_else(|| FormatError("replay truncated".into()))? as usize;
    }
    if word(&c.body, at).map(normalize_class) != Some(OLD_CLIP_CHUNK) || word(&c.body, at + 4) == Some(u32::MAX) {
        return Ok(None);
    }
    decode_clip_at(&c.body, at + 4).map(Some).map_err(|e| FormatError(format!("old replay clip: {e}")))
}

/// The replay with its clip replaced (or removed with `None`). Everything else is copied unchanged.
pub fn with_clip(replay: &[u8], clip: Option<&Clip>) -> Result<Vec<u8>> {
    let mut c = Container::parse(replay)?;
    let nodes = ghost_count(&c.body)? + 1;
    if old_ghost_list(&c.body).is_some() {
        let tail = old_tail(replay, &c.body)?;
        c.body.truncate(tail.clip.unwrap_or(c.body.len() - 4));
        if let Some(at) = tail.empty {
            c.body.drain(at..at + 8);
        }
    } else {
        let at = clip_chunk(&c.body)?;
        c.body.truncate(at);
    }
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

/// The end of a replay with the old ghost list.
struct OldTail {
    /// Offset of the old clip chunk, which holds none.
    empty: Option<usize>,
    /// Offset of chunk 0x03093015, always the last one.
    clip: Option<usize>,
}

/// Fails for every end that is not known through and through.
fn old_tail(replay: &[u8], body: &[u8]) -> Result<OldTail> {
    let mut at = body.len() - ReplayFile::parse_current(replay)?.body_tail.len();
    let mut tail = OldTail { empty: None, clip: None };
    if (word(body, at), word(body, at + 4)) != (Some(0), Some(0)) || word(body, body.len() - 4) != Some(FACADE) {
        return err("unknown end of the ghost list");
    }
    at += 8;
    loop {
        let id = word(body, at).map(normalize_class).ok_or_else(|| FormatError("replay truncated".into()))?;
        let next = word(body, at + 4);
        match id {
            FACADE if at + 4 == body.len() => return Ok(tail),
            CLIP_CHUNK => {
                tail.clip = Some(at);
                return Ok(tail);
            }
            0x0309_3011 => at += 4,
            OLD_CLIP_CHUNK if next == Some(u32::MAX) && tail.empty.is_none() => {
                tail.empty = Some(at);
                at += 8;
            }
            0x0309_300E if next == Some(u32::MAX) => at += 8,
            0x0309_3007 | 0x0309_3013 if next == Some(SKIP) => at += 12 + word(body, at + 8).ok_or_else(|| FormatError("replay truncated".into()))? as usize,
            _ => return err(format!("replay chunk {id:08x} behind the ghosts")),
        }
    }
}

/// Offset of the version of a ghost list of older game versions (`u32 version, u32 10, u32 count`).
fn old_ghost_list(body: &[u8]) -> Option<usize> {
    ghost_list(body).ok().filter(|(id, _)| *id == OLD_GHOSTS_CHUNK).map(|(_, at)| at)
}

fn ghost_count(body: &[u8]) -> Result<u32> {
    let (id, at) = ghost_list(body)?;
    // The current list has no version of its own before the 10.
    word(body, at + if id == OLD_GHOSTS_CHUNK { 8 } else { 4 }).ok_or_else(|| FormatError("replay ghost list truncated".into()))
}

/// Id of the ghost list and the offset behind it.
fn ghost_list(body: &[u8]) -> Result<(u32, usize)> {
    let mut at = 0;
    for _ in 0..64 {
        let Some(id) = word(body, at).map(normalize_class) else { break };
        if matches!(id, REPLAY_GHOSTS_CHUNK | OLD_GHOSTS_CHUNK) {
            return Ok((id, at + 4));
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

    /// A `TMr.6` replay: `clip` is the node of its old clip chunk.
    fn old_replay(clip: &[u32]) -> Vec<u8> {
        let mut words = vec![0x2403_F002, 4, 0xDEAD_BEEF, 0x2403_F004, 6, 10, 1, 1, 0x2401_B000, FACADE, 0, 0, 0x2403_F007, SKIP, 4, u32::MAX, 0x2403_F00C];
        words.extend(clip);
        words.extend([0x2403_F00E, u32::MAX, 0x2403_F011, 0x2403_F013, SKIP, 4, 0, FACADE]);
        let body = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        Container { version: 6, format: *b"BUCR", class_id: 0x2403_F000, header_chunks: Vec::new(), num_nodes: 2, body }.write().unwrap()
    }

    #[test]
    fn an_old_replay_takes_a_clip_in_the_chunk_of_today() {
        let original = old_replay(&[u32::MAX]);
        assert_eq!(read_clip(&original).unwrap(), None);
        let with = with_clip(&original, Some(&clip())).unwrap();
        assert_eq!(read_clip(&with).unwrap(), Some(clip()));
        let (a, b) = (Container::parse(&original).unwrap().body, Container::parse(&with).unwrap().body);
        // Up to the old clip chunk, and from behind it to the end marker.
        let old = 16 * 4;
        assert_eq!(a[..old], b[..old]);
        let rest = &a[old + 8..a.len() - 4];
        assert_eq!(rest, &b[old..old + rest.len()]);
        assert_eq!(word(&b, old + rest.len()), Some(CLIP_CHUNK));
        assert_eq!(with_clip(&with, Some(&clip())).unwrap(), with, "saving again changes nothing");
        assert_eq!(read_clip(&with_clip(&with, None).unwrap()).unwrap(), None);
        assert!(ReplayFile::parse(&with).is_ok());
    }

    #[test]
    fn an_old_replay_with_a_clip_of_its_own_is_not_written() {
        let own = old_replay(&[2, 0x2407_6000, FACADE]);
        assert_eq!(read_clip(&own).unwrap(), None);
        assert_eq!(read_old_clip(&own).unwrap(), Some(Clip { local_player_clip_ent_index: -1, ..Default::default() }));
        assert_eq!(read_old_clip(&old_replay(&[u32::MAX])).unwrap(), None);
        assert_eq!(read_old_clip(&tiny_replay()).unwrap(), None);
        assert!(with_clip(&own, Some(&clip())).is_err());
    }

    #[test]
    fn rejects_files_without_the_clip_chunk() {
        let mut c = Container::parse(&tiny_replay()).unwrap();
        c.body.truncate(c.body.len() - 12);
        c.body.extend_from_slice(&FACADE.to_le_bytes());
        assert!(read_clip(&c.write().unwrap()).is_err());
    }
}
