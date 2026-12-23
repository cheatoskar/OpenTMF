//! Minimal GBX reader, only as much as the lightmap needs.
//!
//! Deliberately independent of `tmf-gbx` (which is being reworked in parallel): header (version 6),
//! header chunks, skip the reference table, unpack the LZO body, find skippable chunks,
//! plus a reader with lookback strings (`Id`) as used by the body chunks.

use std::fmt;

/// Error while reading.
#[derive(Debug)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn err<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error(msg.into()))
}

/// `SKIP` as a little-endian u32.
pub const SKIP: u32 = 0x534B_4950;
/// End of the chunk list of a node.
pub const FACADE: u32 = 0xFACA_DE01;

/// Byte reader with lookback strings.
#[derive(Clone)]
pub struct Reader<'a> {
    pub bytes: &'a [u8],
    pub pos: usize,
    lookback_seen: bool,
    lookback: Vec<String>,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            pos: 0,
            lookback_seen: false,
            lookback: Vec::new(),
        }
    }

    pub fn at(bytes: &'a [u8], pos: usize) -> Self {
        let mut r = Self::new(bytes);
        r.pos = pos;
        r
    }

    pub fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.pos)
    }

    pub fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.remaining() < n {
            return err(format!(
                "file too short: {n} bytes requested at {}, {} available",
                self.pos,
                self.remaining()
            ));
        }
        let s = &self.bytes[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    pub fn skip(&mut self, n: usize) -> Result<()> {
        self.take(n).map(|_| ())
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
        Ok(f32::from_bits(self.u32()?))
    }

    pub fn peek_u32(&self) -> Result<u32> {
        self.clone().u32()
    }

    /// GBX string: u32 length + bytes (Latin-1/UTF-8, read lossily).
    pub fn string(&mut self) -> Result<String> {
        let n = self.u32()? as usize;
        if n > 1 << 24 {
            return err(format!("string length {n} implausible at {}", self.pos - 4));
        }
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }

    /// Lookback string (`Id`). Numeric IDs (without bit 30/31) are returned as `#<n>`.
    pub fn id(&mut self) -> Result<String> {
        if !self.lookback_seen {
            let v = self.u32()?;
            if v < 2 {
                return err(format!("unknown lookback version {v}"));
            }
            self.lookback_seen = true;
        }
        let v = self.u32()?;
        if v == 0xFFFF_FFFF {
            return Ok(String::new());
        }
        if v & 0xC000_0000 == 0 {
            return Ok(format!("#{v}"));
        }
        let idx = (v & 0x3FFF_FFFF) as usize;
        if idx == 0 {
            let s = self.string()?;
            self.lookback.push(s.clone());
            Ok(s)
        } else {
            match self.lookback.get(idx - 1) {
                Some(s) => Ok(s.clone()),
                None => err(format!("unknown lookback index {idx}")),
            }
        }
    }

    /// Resets the lookback state (new node or new file).
    pub fn reset_lookback(&mut self) {
        self.lookback_seen = false;
        self.lookback.clear();
    }
}

/// A header chunk (user data).
#[derive(Debug, Clone)]
pub struct HeaderChunk {
    pub id: u32,
    pub heavy: bool,
    pub data: Vec<u8>,
}

/// Parsed GBX file: class, header chunks, unpacked body of the root node.
#[derive(Debug, Clone)]
pub struct Gbx {
    pub version: u16,
    pub class_id: u32,
    pub header_chunks: Vec<HeaderChunk>,
    pub num_nodes: u32,
    pub num_external_refs: u32,
    pub body: Vec<u8>,
}

fn skip_folders(r: &mut Reader<'_>) -> Result<()> {
    let n = r.u32()?;
    for _ in 0..n {
        r.string()?;
        skip_folders(r)?;
    }
    Ok(())
}

impl Gbx {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let mut r = Reader::new(bytes);
        if r.take(3)? != b"GBX" {
            return err("not a GBX file");
        }
        let version = r.u16()?;
        if !(3..=6).contains(&version) {
            return err(format!("GBX version {version} not supported"));
        }
        let fmt = if version >= 4 { r.take(4)? } else { r.take(3)? };
        let compressed_body = fmt.get(2) == Some(&b'C');
        let class_id = r.u32()?;
        let mut header_chunks = Vec::new();
        if version >= 6 {
            let n = r.u32()? as usize;
            let ud = r.take(n)?;
            if n > 0 {
                let mut u = Reader::new(ud);
                let count = u.u32()?;
                let mut heads = Vec::new();
                for _ in 0..count {
                    let id = u.u32()?;
                    let size = u.u32()?;
                    heads.push((id, size));
                }
                for (id, size) in heads {
                    let len = (size & 0x7FFF_FFFF) as usize;
                    header_chunks.push(HeaderChunk {
                        id,
                        heavy: size & 0x8000_0000 != 0,
                        data: u.take(len)?.to_vec(),
                    });
                }
            }
        }
        let num_nodes = r.u32()?;
        let num_external_refs = r.u32()?;
        if num_external_refs > 0 {
            r.u32()?; // ancestor level
            skip_folders(&mut r)?;
            for _ in 0..num_external_refs {
                let flags = r.u32()?;
                if flags & 4 == 0 {
                    r.string()?;
                } else {
                    r.u32()?;
                }
                r.u32()?; // node index
                if version >= 5 {
                    r.u32()?; // use file
                }
                if flags & 4 == 0 {
                    r.u32()?; // folder index
                }
            }
        }
        let body = if compressed_body {
            let unpacked = r.u32()? as usize;
            let packed = r.u32()? as usize;
            let data = r.take(packed)?;
            lzo_decompress(data, unpacked)?
        } else {
            bytes[r.pos..].to_vec()
        };
        Ok(Self {
            version,
            class_id,
            header_chunks,
            num_nodes,
            num_external_refs,
            body,
        })
    }

    /// Finds a skippable chunk in the body (pattern `id SKIP len`) and returns its payload.
    ///
    /// Non-skippable chunks before it cannot be skipped cleanly (only the class knows their
    /// length); so we search for the pattern and check that the length fits in the body.
    pub fn find_skippable(&self, chunk_id: u32) -> Option<&[u8]> {
        find_skippable(&self.body, chunk_id)
    }
}

pub fn find_skippable(body: &[u8], chunk_id: u32) -> Option<&[u8]> {
    let mut pat = Vec::with_capacity(8);
    pat.extend_from_slice(&chunk_id.to_le_bytes());
    pat.extend_from_slice(&SKIP.to_le_bytes());
    let mut start = 0;
    while let Some(off) = find(&body[start..], &pat) {
        let p = start + off + 8;
        if p + 4 <= body.len() {
            let len = u32::from_le_bytes(body[p..p + 4].try_into().unwrap()) as usize;
            if p + 4 + len <= body.len() {
                return Some(&body[p + 4..p + 4 + len]);
            }
        }
        start += off + 1;
    }
    None
}

pub fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Largest unpacked body; a prepared file could otherwise fill the memory.
const MAX_BODY: usize = 256 << 20;

/// LZO1X decompression.
pub fn lzo_decompress(data: &[u8], expected: usize) -> Result<Vec<u8>> {
    let out = lzokay_native::decompress_all_bounded(data, expected.min(MAX_BODY))
        .map_err(|e| Error(format!("LZO: {e:?}")))?;
    if out.len() != expected {
        return err(format!("LZO: {} instead of {expected} bytes", out.len()));
    }
    Ok(out)
}

/// zlib decompression (embedded lightmap data).
pub fn zlib_decompress(data: &[u8]) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(data)
        .take(MAX_BODY as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|e| Error(format!("zlib: {e}")))?;
    if out.len() > MAX_BODY {
        return err("zlib: too large");
    }
    Ok(out)
}
