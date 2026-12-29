//! GBX container (version 6, binary) and lookback strings (MwId).
//!
//! ```text
//! "GBX" u16 version | 'B' 'U' 'C'|'U' 'R' | u32 class | u32 user_data_len | user data
//! u32 num_nodes | u32 external refs (always 0 here)
//! body: u32 unpacked | u32 packed | LZO1X data
//! user data = u32 count | count x (u32 chunk_id, u32 size | 0x8000_0000 "heavy") | data
//! ```

use std::fmt;

pub const FACADE: u32 = 0xFACA_DE01;
pub const SKIP: u32 = 0x534B_4950;

#[derive(Debug)]
pub struct FormatError(pub String);

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for FormatError {}

pub type Result<T> = std::result::Result<T, FormatError>;

pub(crate) fn err<T>(msg: impl Into<String>) -> Result<T> {
    Err(FormatError(msg.into()))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeaderChunk {
    pub id: u32,
    pub heavy: bool,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Container {
    pub version: u16,
    pub format: [u8; 4],
    pub class_id: u32,
    pub header_chunks: Vec<HeaderChunk>,
    pub num_nodes: u32,
    pub body: Vec<u8>,
}

impl Container {
    pub fn parse(bytes: &[u8]) -> Result<Container> {
        let mut c = Reader::new(bytes);
        if c.take(3)? != b"GBX" {
            return err("not a GBX file");
        }
        let version = c.u16()?;
        if version != 6 {
            return err(format!("GBX version {version} not supported (only 6)"));
        }
        let mut format = [0u8; 4];
        format.copy_from_slice(c.take(4)?);
        if format[0] != b'B' {
            return err("binary GBX files only");
        }
        let class_id = c.u32()?;
        let ud_len = c.u32()? as usize;
        let ud = c.take(ud_len)?;
        let header_chunks = parse_user_data(ud)?;
        let num_nodes = c.u32()?;
        let num_external = c.u32()?;
        if num_external != 0 {
            return err("external references are not supported");
        }
        let body = match format[2] {
            b'C' => {
                let unpacked = c.u32()? as usize;
                let packed = c.u32()? as usize;
                let data = c.take(packed)?;
                let out = lzokay_native::decompress_all_bounded(data, unpacked.min(MAX_BODY))
                    .map_err(|e| FormatError(format!("LZO: {e:?}")))?;
                if out.len() != unpacked {
                    return err("LZO: wrong length");
                }
                out
            }
            b'U' => c.rest().to_vec(),
            _ => return err("unknown body compression"),
        };
        Ok(Container { version, format, class_id, header_chunks, num_nodes, body })
    }

    pub fn header_chunk(&self, id: u32) -> Option<&HeaderChunk> {
        self.header_chunks.iter().find(|h| normalize_class(h.id) == id)
    }

    /// Always writes `BUCR` (LZO-compressed body).
    pub fn write(&self) -> Result<Vec<u8>> {
        let mut ud = Writer::new();
        ud.u32(self.header_chunks.len() as u32);
        for h in &self.header_chunks {
            ud.u32(h.id);
            ud.u32(h.data.len() as u32 | if h.heavy { 0x8000_0000 } else { 0 });
        }
        for h in &self.header_chunks {
            ud.bytes(&h.data);
        }
        let packed = lzokay_native::compress(&self.body).map_err(|e| FormatError(format!("LZO: {e:?}")))?;
        let mut w = Writer::new();
        w.bytes(b"GBX");
        w.u16(6);
        w.bytes(b"BUCR");
        w.u32(self.class_id);
        w.u32(ud.out.len() as u32);
        w.bytes(&ud.out);
        w.u32(self.num_nodes);
        w.u32(0);
        w.u32(self.body.len() as u32);
        w.u32(packed.len() as u32);
        w.bytes(&packed);
        Ok(w.out)
    }
}

/// Largest unpacked body; a prepared file could otherwise fill the memory.
const MAX_BODY: usize = 256 << 20;

fn parse_user_data(ud: &[u8]) -> Result<Vec<HeaderChunk>> {
    if ud.len() < 4 {
        return Ok(Vec::new());
    }
    let mut c = Reader::new(ud);
    let n = c.u32()? as usize;
    if n > 256 {
        return err("too many header chunks");
    }
    let mut table = Vec::with_capacity(n);
    for _ in 0..n {
        let id = c.u32()?;
        let raw = c.u32()?;
        table.push((id, raw >> 31 != 0, (raw & 0x7FFF_FFFF) as usize));
    }
    table
        .into_iter()
        .map(|(id, heavy, size)| Ok(HeaderChunk { id, heavy, data: c.take(size)?.to_vec() }))
        .collect()
}

#[derive(Clone)]
pub struct Reader<'a> {
    pub bytes: &'a [u8],
    pub pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Reader { bytes, pos: 0 }
    }
    pub fn at(bytes: &'a [u8], pos: usize) -> Self {
        Reader { bytes, pos }
    }
    pub fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.pos)
    }
    pub fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.remaining() < n {
            return err(format!("data ends at offset {} (need {n} bytes)", self.pos));
        }
        let s = &self.bytes[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }
    pub fn rest(&mut self) -> &'a [u8] {
        let s = &self.bytes[self.pos.min(self.bytes.len())..];
        self.pos = self.bytes.len();
        s
    }
    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    pub fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    pub fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub fn i32(&mut self) -> Result<i32> {
        Ok(self.u32()? as i32)
    }
    pub fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub fn peek_u32(&self) -> Result<u32> {
        self.clone().u32()
    }
    pub fn string(&mut self) -> Result<String> {
        let n = self.u32()? as usize;
        if n > 0x0020_0000 {
            return err("String zu lang");
        }
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
}

#[derive(Default)]
pub struct Writer {
    pub out: Vec<u8>,
}

impl Writer {
    pub fn new() -> Self {
        Writer { out: Vec::new() }
    }
    pub fn bytes(&mut self, b: &[u8]) {
        self.out.extend_from_slice(b);
    }
    pub fn u8(&mut self, v: u8) {
        self.out.push(v);
    }
    pub fn u16(&mut self, v: u16) {
        self.bytes(&v.to_le_bytes());
    }
    pub fn u32(&mut self, v: u32) {
        self.bytes(&v.to_le_bytes());
    }
    pub fn i32(&mut self, v: i32) {
        self.bytes(&v.to_le_bytes());
    }
    pub fn f32(&mut self, v: f32) {
        self.bytes(&v.to_le_bytes());
    }
    pub fn string(&mut self, s: &str) {
        self.u32(s.len() as u32);
        self.bytes(s.as_bytes());
    }
    /// Skippable chunk: id, "SKIP", length, payload.
    pub fn skippable(&mut self, id: u32, payload: &[u8]) {
        self.u32(id);
        self.u32(SKIP);
        self.u32(payload.len() as u32);
        self.bytes(payload);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Id {
    Empty,
    /// Numeric id without a name (old files store collection 26 = Stadium this way).
    Number(u32),
    Name(String),
}

impl Id {
    pub fn as_str(&self) -> &str {
        match self {
            Id::Name(s) => s,
            _ => "",
        }
    }
}

/// Lookback table of one archive (header chunks each start their own; the body shares one).
#[derive(Default)]
pub struct IdReader {
    started: bool,
    /// Unknown names read as empty ones.
    inside: bool,
    names: Vec<String>,
}

impl IdReader {
    /// For a part of a body whose table was begun before it.
    pub fn inside() -> IdReader {
        IdReader { started: true, inside: true, names: Vec::new() }
    }

    pub fn read(&mut self, c: &mut Reader<'_>) -> Result<Id> {
        if !self.started {
            let v = c.u32()?;
            if v != 3 {
                return err(format!("lookback version {v} instead of 3"));
            }
            self.started = true;
        }
        let v = c.u32()?;
        if v == 0xFFFF_FFFF {
            return Ok(Id::Empty);
        }
        if v & 0xC000_0000 == 0 {
            return Ok(Id::Number(v));
        }
        let index = v & 0x3FFF_FFFF;
        if index == 0 {
            let s = c.string()?;
            self.names.push(s.clone());
            return Ok(Id::Name(s));
        }
        match self.names.get(index as usize - 1) {
            Some(s) => Ok(Id::Name(s.clone())),
            None if self.inside => Ok(Id::Name(String::new())),
            None => err(format!("lookback index {index} unknown")),
        }
    }
}

#[derive(Default)]
pub struct IdWriter {
    started: bool,
    /// Every name is written out, also one that was there before.
    definitions_only: bool,
    names: Vec<String>,
}

impl IdWriter {
    /// For a part of a body whose table was begun before it.
    pub fn definitions_only() -> IdWriter {
        IdWriter { started: true, definitions_only: true, names: Vec::new() }
    }

    pub fn write(&mut self, w: &mut Writer, id: &Id) {
        self.write_flagged(w, id, 0x4000_0000);
    }

    /// `flag`: bit 30 or bit 31 for a new name (the game uses both; readers accept either).
    pub fn write_flagged(&mut self, w: &mut Writer, id: &Id, flag: u32) {
        if !self.started {
            w.u32(3);
            self.started = true;
        }
        match id {
            Id::Empty => w.u32(0xFFFF_FFFF),
            Id::Number(n) => w.u32(*n),
            Id::Name(s) => {
                if let Some(i) = self.names.iter().position(|n| n == s).filter(|_| !self.definitions_only) {
                    w.u32(0x4000_0000 | (i as u32 + 1));
                } else {
                    w.u32(flag);
                    w.string(s);
                    self.names.push(s.clone());
                }
            }
        }
    }
}

/// `(id, collection, author)` as used for maps and vehicles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ident {
    pub id: Id,
    pub collection: Id,
    pub author: Id,
}

impl Ident {
    pub fn read(ids: &mut IdReader, c: &mut Reader<'_>) -> Result<Ident> {
        Ok(Ident { id: ids.read(c)?, collection: ids.read(c)?, author: ids.read(c)? })
    }
    pub fn write(&self, ids: &mut IdWriter, w: &mut Writer) {
        ids.write(w, &self.id);
        ids.write(w, &self.collection);
        ids.write(w, &self.author);
    }
}

/// Maps deprecated class ids (TMU-era files) to current ones, for the classes used here.
pub fn normalize_class(id: u32) -> u32 {
    match id & 0xFFFF_F000 {
        0x2400_3000 => 0x0304_3000 | (id & 0xFFF),
        0x2407_E000 => 0x0309_3000 | (id & 0xFFF),
        0x2401_B000 => 0x0309_2000 | (id & 0xFFF),
        0x2403_F000 => 0x0309_3000 | (id & 0xFFF),
        0x0A01_9000 => 0x0303_F000 | (id & 0xFFF),
        _ => id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_roundtrip() {
        let mut w = Writer::new();
        let mut iw = IdWriter::default();
        let ids = [Id::Name("abc".into()), Id::Number(26), Id::Empty, Id::Name("abc".into()), Id::Name("x".into())];
        for id in &ids {
            iw.write(&mut w, id);
        }
        let mut r = Reader::new(&w.out);
        let mut ir = IdReader::default();
        for id in &ids {
            assert_eq!(&ir.read(&mut r).unwrap(), id);
        }
        assert_eq!(r.remaining(), 0);
    }

    #[test]
    fn container_roundtrip() {
        let c = Container {
            version: 6,
            format: *b"BUCR",
            class_id: 0x0309_3000,
            header_chunks: vec![HeaderChunk { id: 0x0309_3001, heavy: true, data: vec![1, 2, 3] }],
            num_nodes: 3,
            body: (0..5000u32).flat_map(|v| (v % 17).to_le_bytes()).collect(),
        };
        let bytes = c.write().unwrap();
        let back = Container::parse(&bytes).unwrap();
        assert_eq!(back.header_chunks, c.header_chunks);
        assert_eq!(back.body, c.body);
        assert_eq!(back.num_nodes, 3);
    }

    /// The body unpacks to more than the file states: refused before it is written out.
    #[test]
    fn a_body_larger_than_stated_is_refused() {
        let c = Container {
            version: 6,
            format: *b"BUCR",
            class_id: 0x0309_3000,
            header_chunks: Vec::new(),
            num_nodes: 1,
            body: vec![0; 1 << 20],
        };
        let mut bytes = c.write().unwrap();
        let size = (1u32 << 20).to_le_bytes();
        let at = bytes.windows(4).position(|w| w == size).unwrap();
        for stated in [16u32, u32::MAX] {
            bytes[at..at + 4].copy_from_slice(&stated.to_le_bytes());
            assert!(Container::parse(&bytes).is_err(), "{stated}");
        }
    }
}
