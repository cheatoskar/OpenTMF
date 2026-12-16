//! Class and chunk ids of older GBX files, and the track identity from header chunk 0x03043003.
//!
//! TMU-era campaign tracks (about a third of the 495 in `GameData\Tracks\Campaigns`) carry class id
//! `0x24003000` and header chunks `0x2400300x` instead of `0x03043000` / `0x0304300x`; the layout is
//! identical. Every reader that looks up a chunk by id must go through [`normalize_id`].

use crate::gbx::{Cursor, read_header_and_refs};
use crate::{Error, Result};

/// `CGameCtnChallenge`.
pub const CLASS_CHALLENGE: u32 = 0x0304_3000;
/// Header chunk with ident, name and decoration.
pub const CHUNK_CHALLENGE_INFO: u32 = 0x0304_3003;

/// Older class and chunk ids on the current ones (challenge 0x24003xxx, replay 0x2407Exxx).
pub fn normalize_id(id: u32) -> u32 {
    match id & 0xFFFF_F000 {
        0x2400_3000 => 0x0304_3000 | (id & 0xFFF),
        0x2407_E000 => 0x0309_3000 | (id & 0xFFF),
        _ => id,
    }
}

/// Track identity of header chunk 0x03043003.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChallengeIdent {
    pub version: u8,
    pub uid: String,
    pub environment: String,
    pub author: String,
    pub name: String,
    /// Decoration id as stored (trailing spaces trimmed): a mood (`Sunset`), an older size plus mood
    /// (`30x30Sunset`, `20x60`), or empty (StarTrack campaign).
    pub decoration: String,
}

/// Reads the identity from a `.Challenge.Gbx` (header only, the body is not touched).
pub fn challenge_ident(bytes: &[u8]) -> Result<ChallengeIdent> {
    let (header, _, _) = read_header_and_refs(bytes)?;
    if normalize_id(header.class_id) != CLASS_CHALLENGE {
        return Err(Error::Format(format!("not a map (class {:08X})", header.class_id)));
    }
    let chunks = header.header_chunks()?;
    let chunk = chunks
        .iter()
        .find(|c| normalize_id(c.id) == CHUNK_CHALLENGE_INFO)
        .ok_or_else(|| Error::Format("header chunk 0x03043003 missing".into()))?;
    parse_info_chunk(&chunk.data)
}

/// Layout: u8 version, ident (uid, environment, author as lookback ids), name, u8 kind, from v1 u32
/// locked + password, from v2 the decoration id.
pub fn parse_info_chunk(data: &[u8]) -> Result<ChallengeIdent> {
    let mut c = Cursor::new(data, 0);
    let version = c.u8()?;
    let mut ids = LookbackIds::default();
    let uid = ids.read(&mut c)?;
    let environment = ids.read(&mut c)?;
    let author = ids.read(&mut c)?;
    let name = c.string()?;
    let _kind = c.u8()?;
    if version >= 1 {
        c.u32()?;
        c.string()?;
    }
    let decoration = if version >= 2 { ids.read(&mut c)?.trim().to_string() } else { String::new() };
    Ok(ChallengeIdent { version, uid, environment, author, name, decoration })
}

/// Lookback strings of one chunk; the version word precedes the first id.
#[derive(Default)]
struct LookbackIds {
    table: Option<Vec<String>>,
}

impl LookbackIds {
    fn read(&mut self, c: &mut Cursor<'_>) -> Result<String> {
        if self.table.is_none() {
            c.u32()?;
            self.table = Some(Vec::new());
        }
        let v = c.u32()?;
        if v == u32::MAX {
            return Ok(String::new());
        }
        if v & 0xc000_0000 != 0 && v & 0x3fff_ffff == 0 {
            let s = c.string()?;
            self.table.as_mut().unwrap().push(s.clone());
            return Ok(s);
        }
        if v & 0xc000_0000 == 0 {
            return Ok(v.to_string());
        }
        let i = (v & 0x3fff_ffff) as usize;
        self.table
            .as_ref()
            .unwrap()
            .get(i.wrapping_sub(1))
            .cloned()
            .ok_or_else(|| Error::Format(format!("Lookback-Index {i}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_ids_map_to_current() {
        assert_eq!(normalize_id(0x2400_3000), CLASS_CHALLENGE);
        assert_eq!(normalize_id(0x2400_3003), CHUNK_CHALLENGE_INFO);
        assert_eq!(normalize_id(0x2407_E000), 0x0309_3000);
        assert_eq!(normalize_id(0x0309_3001), 0x0309_3001);
    }

    fn string(out: &mut Vec<u8>, s: &str) {
        out.extend((s.len() as u32).to_le_bytes());
        out.extend(s.as_bytes());
    }

    fn fresh_id(out: &mut Vec<u8>, s: &str) {
        out.extend(0x4000_0000u32.to_le_bytes());
        string(out, s);
    }

    #[test]
    fn info_chunk_with_lookback_and_padded_decoration() {
        let mut d = vec![5u8];
        d.extend(3u32.to_le_bytes());
        fresh_id(&mut d, "uid1");
        fresh_id(&mut d, "Bay");
        d.extend(0x4000_0001u32.to_le_bytes());
        string(&mut d, "Name");
        d.push(8);
        d.extend(0u32.to_le_bytes());
        string(&mut d, "");
        fresh_id(&mut d, "Sunrise ");
        let i = parse_info_chunk(&d).unwrap();
        assert_eq!((i.uid.as_str(), i.environment.as_str(), i.author.as_str()), ("uid1", "Bay", "uid1"));
        assert_eq!((i.name.as_str(), i.decoration.as_str()), ("Name", "Sunrise"));
    }
}
