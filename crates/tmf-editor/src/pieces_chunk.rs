//! The own blocks of a track (`tmf_track3d::pieces`) as a skippable chunk of the challenge body, beside the text of
//! [`crate::mode_chunk`] and for the same reasons in the same place. Only the bytes are handled here; what they mean and
//! whether they are whole is said by `tmf_track3d::pieces::pack`.

use std::ops::Range;

use tmf_replay::gbx::{Container, SKIP};

use crate::challenge::{Challenge, Slot, challenge_bytes};
use crate::{Error, Result};

/// See `mode_chunk::CHUNK`.
pub const CHUNK: u32 = 0x4F54_4D01;
/// The same limit as `tmf_track3d::pieces::pack::MAX_BYTES`.
pub const MAX_BYTES: usize = 24 << 20;
const START: &[u8] = b"opentmf-blocks";
const BLOCKS: u32 = 0x0304_301F;

/// The bytes in a track, or in a replay with its track; `Ok(None)` without the chunk.
pub fn read(file: &[u8]) -> Result<Option<Vec<u8>>> {
    let c = Container::parse(&challenge_bytes(file)?)?;
    Ok(find(&c.body)?.map(|r| c.body[r.start + 12..r.end].to_vec()))
}

/// The whole chunk: id, marker, length, bytes. `Err`: only damaged ones.
fn find(body: &[u8]) -> Result<Option<Range<usize>>> {
    let mut mark = [0; 8];
    mark[..4].copy_from_slice(&CHUNK.to_le_bytes());
    mark[4..].copy_from_slice(&SKIP.to_le_bytes());
    let (mut damaged, mut from) = (false, 0);
    while let Some(at) = body.get(from..).and_then(|b| b.windows(8).position(|w| w == mark)).map(|i| from + i) {
        let len = body.get(at + 8..at + 12).map(|l| u32::from_le_bytes([l[0], l[1], l[2], l[3]]) as usize);
        let data = len.filter(|n| *n <= MAX_BYTES).and_then(|n| body.get(at + 12..at + 12 + n));
        match data {
            Some(d) if d.starts_with(START) => return Ok(Some(at..at + 12 + d.len())),
            _ => damaged = true,
        }
        from = at + 8;
    }
    if damaged { Err(broken()) } else { Ok(None) }
}

fn broken() -> Error {
    Error::Format("the own blocks of the track are damaged".into())
}

impl Challenge {
    pub fn pieces(&self) -> Result<Option<&[u8]>> {
        let own = self.order.iter().find_map(|s| match s {
            Slot::Raw { id: CHUNK, data } => Some(data),
            _ => None,
        });
        match (own, &self.tail) {
            (Some(d), _) if d.starts_with(START) && d.len() <= MAX_BYTES => Ok(Some(d)),
            (Some(_), _) => Err(broken()),
            (None, Some(tail)) => Ok(find(&tail.bytes)?.map(|r| &tail.bytes[r.start + 12..r.end])),
            (None, None) => Ok(None),
        }
    }

    /// Replaces or removes the own blocks; on an error the track is unchanged.
    pub fn set_pieces(&mut self, new: Option<Vec<u8>>) -> Result<()> {
        if new.as_ref().is_some_and(|d| !d.starts_with(START) || d.len() > MAX_BYTES) {
            return Err(broken());
        }
        self.order.retain(|s| !matches!(s, Slot::Raw { id: CHUNK, .. }));
        if let Some(tail) = &mut self.tail {
            while let Some(range) = find(&tail.bytes).ok().flatten() {
                tail.bytes.drain(range);
            }
        }
        if let Some(data) = new {
            let blocks = self.order.iter().position(|s| *s == Slot::Known(BLOCKS));
            self.order.insert(blocks.map_or(self.order.len(), |i| i + 1), Slot::Raw { id: CHUNK, data });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::Map;

    fn track() -> Challenge {
        Map::new("Stadium", "Day", "Own blocks", "tmnf-rust").challenge
    }

    #[test]
    fn the_bytes_travel_in_the_track_and_leave_no_trace() {
        let mut ch = track();
        ch.set_mode_text(Some("opentmf-mode 1\nitembox 1 2 3\n")).unwrap();
        let plain = ch.write().unwrap();
        assert_eq!((read(&plain).unwrap(), ch.pieces().unwrap()), (None, None));
        let data = [START, &[7; 5000]].concat();
        ch.set_pieces(Some(b"opentmf-blocks old".to_vec())).unwrap();
        ch.set_pieces(Some(data.clone())).unwrap();
        let bytes = ch.write().unwrap();
        assert_eq!(read(&bytes).unwrap(), Some(data.clone()));
        let mut back = Challenge::parse(&bytes).unwrap();
        assert_eq!((back.pieces().unwrap(), back.mode_text().unwrap()), (Some(&data[..]), ch.mode_text().unwrap()));
        assert_eq!(back.write().unwrap(), bytes);
        back.set_pieces(None).unwrap();
        assert_eq!(back.write().unwrap(), plain);
    }

    #[test]
    fn damage_is_an_error_and_never_a_panic() {
        let mut ch = track();
        assert!(ch.set_pieces(Some(b"something else".to_vec())).is_err() && ch.pieces().unwrap().is_none());
        assert!(ch.set_pieces(Some([START, &vec![0; MAX_BYTES]].concat())).is_err());
        let whole = [&CHUNK.to_le_bytes()[..], &SKIP.to_le_bytes(), &20u32.to_le_bytes(), START, &[1; 6]].concat();
        assert_eq!(find(&whole).unwrap(), Some(0..whole.len()));
        for n in 0..whole.len() {
            assert!(if n < 8 { matches!(find(&whole[..n]), Ok(None)) } else { find(&whole[..n]).is_err() }, "{n}");
        }
        let mut long = whole;
        long[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(find(&long).is_err());
    }
}
