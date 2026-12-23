//! The text of the added game modes (`tmf_modes::objects`) inside a track file: one skippable chunk of the challenge
//! body, so that a shared track brings its modes along.
//!
//! The chunk stands right behind the block list (0x0304301F): ForeverValidator refuses unknown chunks before the blocks,
//! skips any skippable chunk between them and 0x03043021, and reads nothing after that one. In front of 0x03043021 it
//! also stays out of the raw MediaTracker tail. A skippable chunk holds no lookback strings and no nodes, so it can come
//! and go without touching the rest of the file. How the original game treats the unknown class is not known yet.

use std::ops::Range;

use tmf_replay::gbx::{Container, SKIP};

use crate::challenge::{Challenge, Slot, challenge_bytes};
use crate::{Error, Result};

/// "OTM" in the class bits. The engines of TMNF/TMUF are 0x01 to 0x24 (`tmf_gbx::archive::class_table`) and
/// TMUnlimiter writes 0x3F001000 and up, so engine 0x4F belongs to nobody.
pub const CHUNK: u32 = 0x4F54_4D00;
/// The same limit as `tmf_modes::objects::MAX_FILE_BYTES`.
pub const MAX_BYTES: usize = 256 * 1024;
/// Start of every version of the text; tells the chunk from bytes that only look like it.
const START: &[u8] = b"opentmf-mode ";
const BLOCKS: u32 = 0x0304_301F;

/// The text in the bytes of a track, or of a replay with its track; `Ok(None)` without the chunk. The body is searched
/// and not parsed, so this also answers for tracks the editor cannot open.
pub fn read(file: &[u8]) -> Result<Option<String>> {
    let c = Container::parse(&challenge_bytes(file)?)?;
    Ok(find(&c.body)?.map(|(_, t)| t.to_string()))
}

/// Whole chunk (id, marker, length, text) and its text. `Err`: only damaged ones.
fn find(body: &[u8]) -> Result<Option<(Range<usize>, &str)>> {
    let mut mark = [0; 8];
    mark[..4].copy_from_slice(&CHUNK.to_le_bytes());
    mark[4..].copy_from_slice(&SKIP.to_le_bytes());
    let mut damaged = None;
    let mut from = 0;
    while let Some(at) = body.get(from..).and_then(|b| b.windows(8).position(|w| w == mark)).map(|i| from + i) {
        match text_at(body, at + 8) {
            Ok((end, t)) => return Ok(Some((at..end, t))),
            Err(e) => damaged = Some(e),
        }
        from = at + 8;
    }
    damaged.map_or(Ok(None), Err)
}

fn text_at(body: &[u8], at: usize) -> Result<(usize, &str)> {
    let damaged = || Error::Format("the mode data of the track is damaged".into());
    let len = body.get(at..at + 4).ok_or_else(damaged)?;
    let len = u32::from_le_bytes([len[0], len[1], len[2], len[3]]) as usize;
    if len > MAX_BYTES {
        return Err(too_large());
    }
    let end = at + 4 + len;
    let data = body.get(at + 4..end).ok_or_else(damaged)?;
    Ok((end, text(data)?))
}

fn text(data: &[u8]) -> Result<&str> {
    if data.len() > MAX_BYTES {
        return Err(too_large());
    }
    let damaged = || Error::Format("the mode data of the track is damaged".into());
    if !data.starts_with(START) {
        return Err(damaged());
    }
    std::str::from_utf8(data).map_err(|_| damaged())
}

fn too_large() -> Error {
    Error::Format(format!("the mode data of the track is larger than {} KiB", MAX_BYTES / 1024))
}

impl Challenge {
    /// The text of the game modes (`tmf_modes::objects::Course::parse` reads it).
    pub fn mode_text(&self) -> Result<Option<&str>> {
        let own = self.order.iter().find_map(|s| match s {
            Slot::Raw { id: CHUNK, data } => Some(data),
            _ => None,
        });
        match (own, &self.tail) {
            (Some(data), _) => text(data).map(Some),
            (None, Some(tail)) => Ok(find(&tail.bytes)?.map(|(_, t)| t)),
            (None, None) => Ok(None),
        }
    }

    /// Replaces or removes the text of the game modes; on an error the track is unchanged.
    pub fn set_mode_text(&mut self, new: Option<&str>) -> Result<()> {
        if let Some(t) = new {
            text(t.as_bytes())?;
        }
        self.order.retain(|s| !matches!(s, Slot::Raw { id: CHUNK, .. }));
        if let Some(tail) = &mut self.tail {
            // Another program may have moved it behind the clips.
            while let Some(range) = find(&tail.bytes).ok().flatten().map(|f| f.0) {
                tail.bytes.drain(range);
            }
        }
        if let Some(t) = new {
            let blocks = self.order.iter().position(|s| *s == Slot::Known(BLOCKS));
            let at = blocks.map_or(self.order.len(), |i| i + 1);
            self.order.insert(at, Slot::Raw { id: CHUNK, data: t.as_bytes().to_vec() });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::challenge::RawTail;
    use crate::map::Map;

    const TEXT: &str = "opentmf-mode 1\nneeds items\nitembox 528 9.5 200\n";

    fn track() -> Challenge {
        Map::new("Stadium", "Day", "Modes", "tmnf-rust").challenge
    }

    fn chunk(data: &[u8]) -> Vec<u8> {
        [&CHUNK.to_le_bytes()[..], &SKIP.to_le_bytes(), &(data.len() as u32).to_le_bytes(), data].concat()
    }

    #[test]
    fn the_text_travels_in_the_track_and_leaves_no_trace() {
        let mut ch = track();
        let plain = ch.write().unwrap();
        assert_eq!((read(&plain).unwrap(), ch.mode_text().unwrap()), (None, None));
        ch.set_mode_text(Some("opentmf-mode 1\n")).unwrap();
        ch.set_mode_text(Some(TEXT)).unwrap();
        let bytes = ch.write().unwrap();
        assert_eq!(read(&bytes).unwrap().as_deref(), Some(TEXT));
        let mut back = Challenge::parse(&bytes).unwrap();
        assert_eq!(back.mode_text().unwrap(), Some(TEXT));
        assert_eq!(back.write().unwrap(), bytes);
        back.set_mode_text(None).unwrap();
        assert_eq!(back.write().unwrap(), plain);
    }

    #[test]
    fn it_stands_where_the_validator_skips_it() {
        let mut ch = track();
        ch.set_mode_text(Some(TEXT)).unwrap();
        let at = ch.order.iter().position(|s| matches!(s, Slot::Raw { id: CHUNK, .. })).unwrap();
        assert_eq!((&ch.order[at - 1], &ch.order[at + 1]), (&Slot::Known(BLOCKS), &Slot::Known(0x0304_3021)));
    }

    #[test]
    fn tracks_with_the_old_class_keep_the_id() {
        let mut ch = track();
        ch.class_id = 0x2400_3000;
        ch.set_mode_text(Some(TEXT)).unwrap();
        assert_eq!(read(&ch.write().unwrap()).unwrap().as_deref(), Some(TEXT));
    }

    #[test]
    fn a_chunk_behind_the_clips_is_found_and_replaced() {
        let mut ch = track();
        let bytes = [&[1, 2, 3][..], &chunk(b"no text"), &chunk(TEXT.as_bytes()), &[4, 5]].concat();
        ch.tail = Some(RawTail { bytes, ids_before: Default::default(), next_node_before: 1 });
        assert_eq!(ch.mode_text().unwrap(), Some(TEXT));
        ch.set_mode_text(Some("opentmf-mode 1\n")).unwrap();
        assert_eq!(ch.mode_text().unwrap(), Some("opentmf-mode 1\n"));
        assert_eq!(ch.tail.unwrap().bytes, [&[1, 2, 3][..], &chunk(b"no text"), &[4, 5]].concat());
    }

    #[test]
    fn damaged_data_is_an_error_and_never_a_panic() {
        assert!(find(&[]).unwrap().is_none());
        let whole = chunk(TEXT.as_bytes());
        for n in 0..whole.len() {
            let r = find(&whole[..n]);
            assert!(if n < 8 { matches!(r, Ok(None)) } else { r.is_err() }, "{n}");
        }
        let mut long = whole.clone();
        long[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(find(&long).is_err());
        assert!(find(&chunk(b"opentmf-mode \xff")).is_err());
        assert!(find(&chunk(b"something else")).is_err());

        let mut ch = track();
        ch.set_mode_text(Some(TEXT)).unwrap();
        assert!(ch.set_mode_text(Some("itembox 1 2 3")).is_err());
        assert!(ch.set_mode_text(Some(&format!("opentmf-mode 1\n{}", "#".repeat(MAX_BYTES)))).is_err());
        assert_eq!(ch.mode_text().unwrap(), Some(TEXT), "unchanged");
    }
}
