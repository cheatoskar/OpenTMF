//! Minimal GBX header reader: only the preamble and header chunks, never the body.
//!
//! Layout (version 6, binary):
//! ```text
//! "GBX" | u16 version | 'B' | 'U'/'C' (reference table) | 'U'/'C' (body) | 'R'/'E' (from v4)
//! u32 class_id | u32 user_data_size (from v6)
//! user data: u32 count | count x (u32 chunk_id, u32 size; bit 31 = "heavy") | chunk data
//! ```
//! The parser works on a byte window from the start of the file and reports via
//! [`ParseError::NeedMore`] how many bytes it needs at least.

/// CGameCtnChallenge (map).
pub const CLASS_MAP: u32 = 0x0304_3000;
/// CGameCtnReplayRecord (replay).
pub const CLASS_REPLAY: u32 = 0x0309_3000;

pub const CHUNK_MAP_VERSION: u32 = 0x0304_3002;
pub const CHUNK_MAP_INFO: u32 = 0x0304_3003;
pub const CHUNK_MAP_STRING: u32 = 0x0304_3004;
pub const CHUNK_MAP_XML: u32 = 0x0304_3005;
pub const CHUNK_MAP_THUMB: u32 = 0x0304_3007;
pub const CHUNK_REPLAY_INFO: u32 = 0x0309_3000;
pub const CHUNK_REPLAY_XML: u32 = 0x0309_3001;
pub const CHUNK_REPLAY_AUTHOR: u32 = 0x0309_3002;

/// Marker before the JPEG bytes in the thumbnail chunk.
pub const THUMB_TAG: &[u8] = b"<Thumbnail.jpg>";
/// Bytes in the thumbnail chunk before the JPEG: u32 version, u32 size, marker.
pub const THUMB_PREFIX_LEN: usize = 8 + THUMB_TAG.len();

const MAX_USER_DATA: usize = 16 * 1024 * 1024;
const MAX_CHUNKS: usize = 256;

/// Map older class IDs (TMU/TMNF files) to the current ones.
pub fn normalize_id(id: u32) -> u32 {
    match id & 0xFFFF_F000 {
        0x2400_3000 => 0x0304_3000 | (id & 0xFFF),
        0x2407_E000 => 0x0309_3000 | (id & 0xFFF),
        _ => id,
    }
}

/// Chunk IDs: like [`normalize_id`]; in addition, old replays (class 0x2407E000, e.g. from
/// TMU 0.1.x) carry their header chunks under the old ghost ID 0x2403F00x instead of 0x0309300x.
fn normalize_chunk_id(class_id: u32, id: u32) -> u32 {
    if class_id == CLASS_REPLAY && id & 0xFFFF_F000 == 0x2403_F000 {
        return 0x0309_3000 | (id & 0xFFF);
    }
    normalize_id(id)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    /// The window is too small; at least this many bytes from the start of the file are needed.
    NeedMore(usize),
    NotGbx,
    TextFormat,
    UnsupportedVersion(u16),
    BadChunkTable(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkInfo {
    /// Normalized chunk ID.
    pub id: u32,
    pub heavy: bool,
    /// Absolute file offset of the chunk data.
    pub offset: u64,
    pub size: u32,
}

#[derive(Debug, Clone)]
pub struct HeaderLayout {
    pub version: u16,
    /// Normalized class ID.
    pub class_id: u32,
    pub chunks: Vec<ChunkInfo>,
    /// Number of bytes from the start of the file the extractor needs (all chunks except the
    /// thumbnail entirely, of the thumbnail only the preamble).
    pub required_len: usize,
}

impl HeaderLayout {
    pub fn chunk(&self, id: u32) -> Option<&ChunkInfo> {
        self.chunks.iter().find(|c| c.id == id)
    }

    /// Data of a chunk from the window; `None` if it is missing or not within the window.
    pub fn chunk_data<'a>(&self, buf: &'a [u8], id: u32) -> Option<&'a [u8]> {
        let c = self.chunk(id)?;
        let start = c.offset as usize;
        buf.get(start..start.checked_add(c.size as usize)?)
    }
}

fn u32_at(buf: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(buf.get(o..o + 4)?.try_into().ok()?))
}

/// Parses the preamble and chunk table from a window at the start of the file.
pub fn parse_layout(buf: &[u8]) -> Result<HeaderLayout, ParseError> {
    let n = buf.len().min(3);
    if buf[..n] != b"GBX"[..n] {
        return Err(ParseError::NotGbx);
    }
    if buf.len() < 5 {
        return Err(ParseError::NeedMore(5));
    }
    let version = u16::from_le_bytes([buf[3], buf[4]]);
    // Only version 6 (TMNF/TMUF) has header chunks in this form.
    if version != 6 {
        return Err(ParseError::UnsupportedVersion(version));
    }
    let mut o = 5;
    // format, ref-table compression, body compression, unknown ('R')
    let fixed = 4;
    if buf.len() < o + fixed {
        return Err(ParseError::NeedMore(o + fixed + 12));
    }
    match buf[o] {
        b'B' => {}
        b'T' => return Err(ParseError::TextFormat),
        _ => return Err(ParseError::BadChunkTable("unknown format byte")),
    }
    o += fixed;
    let class_raw = u32_at(buf, o).ok_or(ParseError::NeedMore(o + 12))?;
    let class_id = normalize_id(class_raw);
    o += 4;
    let ud_size = u32_at(buf, o).ok_or(ParseError::NeedMore(o + 8))? as usize;
    o += 4;
    if ud_size > MAX_USER_DATA {
        return Err(ParseError::BadChunkTable("user data too large"));
    }
    let ud_end = o + ud_size;
    if ud_size < 4 {
        // No room for the chunk count: class without header chunks.
        return Ok(HeaderLayout { version, class_id, chunks: Vec::new(), required_len: o });
    }
    let n = u32_at(buf, o).ok_or(ParseError::NeedMore(o + 4))? as usize;
    o += 4;
    if n > MAX_CHUNKS || o + n * 8 > ud_end {
        return Err(ParseError::BadChunkTable("chunk count implausible"));
    }
    let table_end = o + n * 8;
    if buf.len() < table_end {
        return Err(ParseError::NeedMore(table_end));
    }
    let mut chunks = Vec::with_capacity(n);
    let mut data_off = table_end as u64;
    for i in 0..n {
        let id = u32_at(buf, o + i * 8).unwrap();
        let raw = u32_at(buf, o + i * 8 + 4).unwrap();
        let size = raw & 0x7FFF_FFFF;
        chunks.push(ChunkInfo { id: normalize_chunk_id(class_id, id), heavy: raw >> 31 != 0, offset: data_off, size });
        data_off += size as u64;
    }
    if data_off > ud_end as u64 {
        return Err(ParseError::BadChunkTable("chunk data exceed user data"));
    }
    let mut required = table_end;
    for c in &chunks {
        let end = if c.id == CHUNK_MAP_THUMB {
            c.offset as usize + (c.size as usize).min(THUMB_PREFIX_LEN)
        } else {
            (c.offset + c.size as u64) as usize
        };
        required = required.max(end);
    }
    Ok(HeaderLayout { version, class_id, chunks, required_len: required })
}

/// Read cursor over chunk data (little endian) with TM strings and lookback strings.
pub struct Cursor<'a> {
    buf: &'a [u8],
    pos: usize,
    lookback_seen: bool,
    stored: Vec<String>,
}

/// Result of a lookback string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookback {
    Empty,
    /// Plain number (older files: collection ID).
    Id(u32),
    Str(String),
}

impl Lookback {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Lookback::Str(s) => Some(s),
            _ => None,
        }
    }
}

impl<'a> Cursor<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        Cursor { buf, pos: 0, lookback_seen: false, stored: Vec::new() }
    }

    pub fn u8(&mut self) -> Option<u8> {
        let v = *self.buf.get(self.pos)?;
        self.pos += 1;
        Some(v)
    }

    pub fn u32(&mut self) -> Option<u32> {
        let v = u32_at(self.buf, self.pos)?;
        self.pos += 4;
        Some(v)
    }

    pub fn peek_u32(&self) -> Option<u32> {
        u32_at(self.buf, self.pos)
    }

    pub fn skip(&mut self, n: usize) -> Option<()> {
        if self.pos + n > self.buf.len() {
            return None;
        }
        self.pos += n;
        Some(())
    }

    /// u32 length plus bytes. Non-UTF-8 is replaced.
    pub fn string(&mut self) -> Option<String> {
        let len = self.u32()? as usize;
        if len > 1 << 16 {
            return None;
        }
        let s = self.buf.get(self.pos..self.pos + len)?;
        self.pos += len;
        let s = String::from_utf8_lossy(s);
        // Some old files start strings with a UTF-8 BOM.
        Some(s.strip_prefix('\u{feff}').unwrap_or(&s).to_string())
    }

    /// Lookback string: on the first call a u32 version (3) precedes it.
    pub fn lookback(&mut self) -> Option<Lookback> {
        if !self.lookback_seen {
            let _version = self.u32()?;
            self.lookback_seen = true;
        }
        let index = self.u32()?;
        if index == u32::MAX {
            return Some(Lookback::Empty);
        }
        let top = index >> 30;
        let low = index & 0x3FFF_FFFF;
        if top == 0 {
            return Some(Lookback::Id(low));
        }
        if low == 0 {
            let s = self.string()?;
            self.stored.push(s.clone());
            return Some(Lookback::Str(s));
        }
        self.stored.get(low as usize - 1).cloned().map(Lookback::Str)
    }
}

#[cfg(test)]
pub(crate) mod testutil {
    use super::*;
    /// Builds a synthetic GBX file (v6) with header chunks and a dummy body.
    pub fn build_gbx(class_id: u32, chunks: &[(u32, bool, Vec<u8>)]) -> Vec<u8> {
        let mut table = Vec::new();
        let mut data = Vec::new();
        for (id, heavy, d) in chunks {
            table.extend_from_slice(&id.to_le_bytes());
            let sz = d.len() as u32 | if *heavy { 0x8000_0000 } else { 0 };
            table.extend_from_slice(&sz.to_le_bytes());
            data.extend_from_slice(d);
        }
        let mut ud = Vec::new();
        ud.extend_from_slice(&(chunks.len() as u32).to_le_bytes());
        ud.extend_from_slice(&table);
        ud.extend_from_slice(&data);
        let mut f = Vec::new();
        f.extend_from_slice(b"GBX");
        f.extend_from_slice(&6u16.to_le_bytes());
        f.extend_from_slice(b"BUCR");
        f.extend_from_slice(&class_id.to_le_bytes());
        f.extend_from_slice(&(ud.len() as u32).to_le_bytes());
        f.extend_from_slice(&ud);
        // body placeholder (never read)
        f.extend_from_slice(&1u32.to_le_bytes());
        f.extend_from_slice(&[0xAB; 64]);
        f
    }

    /// Synthetic map (XML chunk, optionally with thumbnail).
    pub fn map_file(uid: &str, name: &str, envir: &str, author_ms: u32, thumb: Option<&[u8]>) -> Vec<u8> {
        let xml = format!(
            r#"<header type="challenge" version="TMc.6"><ident uid="{uid}" name="{name}" author="tester"/><desc envir="{envir}" mood="Day" type="Race" nblaps="0" price="1"/><times bronze="9000" silver="7000" gold="5000" authortime="{author_ms}" authorscore="{author_ms}"/></header>"#
        );
        let mut chunks = vec![(CHUNK_MAP_XML, true, tm_string(&xml))];
        if let Some(jpeg) = thumb {
            let mut t = 1u32.to_le_bytes().to_vec();
            t.extend_from_slice(&(jpeg.len() as u32).to_le_bytes());
            t.extend_from_slice(THUMB_TAG);
            t.extend_from_slice(jpeg);
            t.extend_from_slice(b"</Thumbnail.jpg>");
            chunks.push((CHUNK_MAP_THUMB, true, t));
        }
        build_gbx(CLASS_MAP, &chunks)
    }

    /// Synthetic replay (XML chunk only; time and map UID as in the header of TMNF replays).
    pub fn replay_file(uid: &str, time_ms: u32) -> Vec<u8> {
        let xml = format!(r#"<header type="replay" version="TMr.7"><challenge uid="{uid}"/><times best="{time_ms}"/></header>"#);
        build_gbx(CLASS_REPLAY, &[(CHUNK_REPLAY_XML, true, tm_string(&xml))])
    }

    pub fn tm_string(s: &str) -> Vec<u8> {
        let mut v = (s.len() as u32).to_le_bytes().to_vec();
        v.extend_from_slice(s.as_bytes());
        v
    }

    /// Lookback strings as in the game: the first use writes the version, new strings carry a flag.
    pub struct LbWriter {
        pub out: Vec<u8>,
        started: bool,
    }

    impl LbWriter {
        pub fn new() -> Self {
            LbWriter { out: Vec::new(), started: false }
        }
        fn ver(&mut self) {
            if !self.started {
                self.out.extend_from_slice(&3u32.to_le_bytes());
                self.started = true;
            }
        }
        pub fn new_str(&mut self, flag: u32, s: &str) {
            self.ver();
            self.out.extend_from_slice(&flag.to_le_bytes());
            self.out.extend_from_slice(&tm_string(s));
        }
        pub fn raw(&mut self, v: u32) {
            self.ver();
            self.out.extend_from_slice(&v.to_le_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testutil::*;
    use super::*;

    #[test]
    fn layout_basic() {
        let f = build_gbx(
            0x0304_3000,
            &[(0x0304_3002, false, vec![1, 2, 3]), (0x0304_3005, true, vec![9; 10]), (CHUNK_MAP_THUMB, true, vec![7; 100])],
        );
        let l = parse_layout(&f).unwrap();
        assert_eq!(l.version, 6);
        assert_eq!(l.class_id, CLASS_MAP);
        assert_eq!(l.chunks.len(), 3);
        assert!(!l.chunks[0].heavy && l.chunks[1].heavy);
        assert_eq!(l.chunk_data(&f, 0x0304_3005).unwrap(), &[9; 10]);
        // The thumbnail counts toward the required window only with its preamble.
        let thumb = l.chunk(CHUNK_MAP_THUMB).unwrap();
        assert_eq!(l.required_len, thumb.offset as usize + THUMB_PREFIX_LEN);
    }

    #[test]
    fn layout_needs_more_for_short_buffer() {
        let f = build_gbx(0x0304_3000, &[(0x0304_3005, true, vec![9; 10])]);
        assert!(matches!(parse_layout(&f[..2]), Err(ParseError::NeedMore(_))));
        assert!(matches!(parse_layout(&f[..12]), Err(ParseError::NeedMore(n)) if n > 12));
        assert!(matches!(parse_layout(&f[..27]), Err(ParseError::NeedMore(_))));
        assert!(parse_layout(&f).is_ok());
    }

    #[test]
    fn layout_rejects_foreign_and_text() {
        assert_eq!(parse_layout(b"PK\x03\x04abc").unwrap_err(), ParseError::NotGbx);
        assert_eq!(parse_layout(b"GBX\x06\x00TUCR").unwrap_err(), ParseError::TextFormat);
        assert_eq!(parse_layout(b"GBX\x02\x00BUCR").unwrap_err(), ParseError::UnsupportedVersion(2));
        assert_eq!(parse_layout(b"GBX\x09\x00BUCR").unwrap_err(), ParseError::UnsupportedVersion(9));
    }

    #[test]
    fn layout_rejects_oversized_chunk_table() {
        let mut f = build_gbx(0x0304_3000, &[(0x0304_3005, false, vec![1; 4])]);
        // inflate the chunk size beyond user data
        let size_pos = 17 + 4 + 4;
        f[size_pos..size_pos + 4].copy_from_slice(&5000u32.to_le_bytes());
        assert!(matches!(parse_layout(&f), Err(ParseError::BadChunkTable(_))));
    }

    #[test]
    fn old_class_ids_are_normalized() {
        assert_eq!(normalize_id(0x2407_E000), CLASS_REPLAY);
        assert_eq!(normalize_id(0x2400_3000), CLASS_MAP);
        assert_eq!(normalize_id(0x2400_3002), 0x0304_3002);
        assert_eq!(normalize_id(0x0309_3001), 0x0309_3001);
        let f = build_gbx(0x2407_E000, &[(0x0309_3001, true, vec![1; 4])]);
        assert_eq!(parse_layout(&f).unwrap().class_id, CLASS_REPLAY);
    }

    #[test]
    fn lookback_strings() {
        let mut w = LbWriter::new();
        w.new_str(0x8000_0000, "abc"); // new
        w.new_str(0x4000_0000, "Stadium"); // new (other flag)
        w.raw(0x8000_0001); // reference to no. 1
        w.raw(26); // Collection-ID
        w.raw(u32::MAX); // empty
        let mut c = Cursor::new(&w.out);
        assert_eq!(c.lookback(), Some(Lookback::Str("abc".into())));
        assert_eq!(c.lookback(), Some(Lookback::Str("Stadium".into())));
        assert_eq!(c.lookback(), Some(Lookback::Str("abc".into())));
        assert_eq!(c.lookback(), Some(Lookback::Id(26)));
        assert_eq!(c.lookback(), Some(Lookback::Empty));
        assert_eq!(c.lookback(), None);
    }

    #[test]
    fn old_replay_chunk_ids_and_bom() {
        // replay class 0x2407E000 with chunk IDs 0x2403F000/1 (TMU 0.1.x)
        let f = build_gbx(0x2407_E000, &[(0x2403_F000, false, vec![1; 4]), (0x2403_F001, true, vec![2; 4])]);
        let l = parse_layout(&f).unwrap();
        assert_eq!(l.chunks[0].id, CHUNK_REPLAY_INFO);
        assert_eq!(l.chunks[1].id, CHUNK_REPLAY_XML);
        // The same chunk IDs in a ghost file stay untouched.
        let g = build_gbx(0x2403_F000, &[(0x2403_F000, false, vec![1; 4])]);
        assert_eq!(parse_layout(&g).unwrap().chunks[0].id, 0x2403_F000);
        let mut v = 6u32.to_le_bytes().to_vec();
        v.extend_from_slice(b"\xEF\xBB\xBFabc");
        assert_eq!(Cursor::new(&v).string().as_deref(), Some("abc"));
    }

    #[test]
    fn cursor_string_bounds() {
        let mut v = 1000u32.to_le_bytes().to_vec();
        v.extend_from_slice(b"short");
        assert_eq!(Cursor::new(&v).string(), None);
    }
}
