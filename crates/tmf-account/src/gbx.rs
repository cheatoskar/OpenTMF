//! Just enough GBX (version 6, binary) to read what the account view needs: the header chunks of a
//! profile and the chunk stream of the system configuration.

const FACADE: u32 = 0xFACA_DE01;
/// Largest unpacked body; a prepared file could otherwise fill the memory.
const MAX_BODY: usize = 256 << 20;

pub struct Container<'a> {
    pub class_id: u32,
    /// Header chunks in file order: `(id, data)`.
    pub header: Vec<(u32, &'a [u8])>,
    compression: u8,
    body_at: usize,
    bytes: &'a [u8],
    external_refs: u32,
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        b.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

impl<'a> Container<'a> {
    pub fn parse(bytes: &'a [u8]) -> Option<Container<'a>> {
        if bytes.get(..3)? != b"GBX"
            || u16::from_le_bytes(bytes.get(3..5)?.try_into().ok()?) != 6
            || *bytes.get(5)? != b'B'
        {
            return None;
        }
        let compression = *bytes.get(7)?;
        let class_id = u32_at(bytes, 9)?;
        let ud_len = u32_at(bytes, 13)? as usize;
        let ud = bytes.get(17..17usize.checked_add(ud_len)?)?;
        let mut at = 17 + ud_len;
        let _nodes = u32_at(bytes, at)?;
        let external_refs = u32_at(bytes, at + 4)?;
        at += 8;
        Some(Container {
            class_id,
            header: header_chunks(ud)?,
            compression,
            body_at: at,
            bytes,
            external_refs,
        })
    }

    /// Unpacked body; `None` for files with external references or a damaged body.
    pub fn body(&self) -> Option<Vec<u8>> {
        if self.external_refs != 0 {
            return None;
        }
        let at = self.body_at;
        match self.compression {
            b'C' => {
                let unpacked = u32_at(self.bytes, at)? as usize;
                let packed = u32_at(self.bytes, at + 4)? as usize;
                let data = self.bytes.get(at + 8..(at + 8).checked_add(packed)?)?;
                let out = lzokay_native::decompress_all_bounded(data, unpacked.min(MAX_BODY)).ok()?;
                (out.len() == unpacked).then_some(out)
            }
            b'U' => Some(self.bytes.get(at..)?.to_vec()),
            _ => None,
        }
    }
}

/// `u32 count | count x (u32 id, u32 size | 0x80000000 heavy) | data`.
fn header_chunks(ud: &[u8]) -> Option<Vec<(u32, &[u8])>> {
    if ud.len() < 4 {
        return Some(Vec::new());
    }
    let n = u32_at(ud, 0)? as usize;
    if n > 256 {
        return None;
    }
    let mut at = 4 + n * 8;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let id = u32_at(ud, 4 + i * 8)?;
        let size = (u32_at(ud, 8 + i * 8)? & 0x7fff_ffff) as usize;
        out.push((id, ud.get(at..at.checked_add(size)?)?));
        at += size;
    }
    Some(out)
}

/// Skippable chunks (`id`, `"PIKS"`, size, data) up to the `0xFACADE01` terminator; stops quietly at the first
/// chunk that is not skippable (its length is unknown).
pub fn skippable_chunks(body: &[u8]) -> Vec<(u32, &[u8])> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(id) = u32_at(body, at) {
        if id == FACADE || body.get(at + 4..at + 8) != Some(b"PIKS") {
            break;
        }
        let Some(size) = u32_at(body, at + 8).map(|s| s as usize) else {
            break;
        };
        let Some(data) = body.get(at + 12..at + 12 + size) else {
            break;
        };
        out.push((id, data));
        at += 12 + size;
    }
    out
}

/// A length-prefixed string at `at`: `(bytes, position after it)`.
pub fn lp_string(b: &[u8], at: usize) -> Option<(&[u8], usize)> {
    let n = u32_at(b, at)? as usize;
    let end = (at + 4).checked_add(n)?;
    Some((b.get(at + 4..end)?, end))
}

pub fn u32_le(b: &[u8], at: usize) -> Option<u32> {
    u32_at(b, at)
}

#[cfg(test)]
pub mod testing {
    /// A GBX file with the given header chunks and an uncompressed body.
    pub fn file(class: u32, header: &[(u32, Vec<u8>)], body: &[u8]) -> Vec<u8> {
        let mut table = (header.len() as u32).to_le_bytes().to_vec();
        for (id, d) in header {
            table.extend(id.to_le_bytes());
            table.extend((d.len() as u32).to_le_bytes());
        }
        for (_, d) in header {
            table.extend(d);
        }
        let mut v = b"GBX".to_vec();
        v.extend(6u16.to_le_bytes());
        v.extend(b"BUUR");
        v.extend(class.to_le_bytes());
        v.extend((table.len() as u32).to_le_bytes());
        v.extend(table);
        v.extend(1u32.to_le_bytes());
        v.extend(0u32.to_le_bytes());
        v.extend(body);
        v
    }

    pub fn lp(s: &str) -> Vec<u8> {
        let mut v = (s.len() as u32).to_le_bytes().to_vec();
        v.extend(s.as_bytes());
        v
    }

    /// A profile file whose header carries the online login and support key (`0x0308C000`).
    pub fn profile_file(login: &str, key: &str) -> Vec<u8> {
        file(
            0x240b_5000,
            &[(0x0308_c000, [lp(login), lp(key)].concat())],
            b"body",
        )
    }

    pub fn skippable(id: u32, data: &[u8]) -> Vec<u8> {
        let mut v = id.to_le_bytes().to_vec();
        v.extend(b"PIKS");
        v.extend((data.len() as u32).to_le_bytes());
        v.extend(data);
        v
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

    #[test]
    fn header_chunks_and_body_round_trip() {
        let bytes = file(
            0x240b_5000,
            &[(0x0308_c000, [lp("a"), lp("")].concat())],
            b"body",
        );
        let c = Container::parse(&bytes).unwrap();
        assert_eq!(c.class_id, 0x240b_5000);
        assert_eq!(c.header.len(), 1);
        assert_eq!(c.header[0].0, 0x0308_c000);
        assert_eq!(c.body().unwrap(), b"body");
    }

    #[test]
    fn garbage_is_none_not_a_panic() {
        assert!(Container::parse(b"").is_none());
        assert!(Container::parse(b"GBX").is_none());
        let mut bytes = file(1, &[], b"");
        bytes.truncate(12);
        assert!(Container::parse(&bytes).is_none());
        assert!(skippable_chunks(&[1, 2, 3]).is_empty());
    }

    #[test]
    fn skippable_stream_stops_at_the_terminator() {
        let mut body = skippable(5, b"xy");
        body.extend(skippable(6, b""));
        body.extend(FACADE.to_le_bytes());
        body.extend(skippable(7, b"never"));
        let ch = skippable_chunks(&body);
        assert_eq!(ch, vec![(5, &b"xy"[..]), (6, &b""[..])]);
    }
}
