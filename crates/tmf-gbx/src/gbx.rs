//! GBX base format: header, reference table, body (optionally LZO-packed), chunk iteration.
//!
//! Layout (version 6, as in TMNF/TMUF):
//! `"GBX"`, u16 version, 4 format bytes (`B`, header `U`/`C`, body `U`/`C`, `R`/`E`), u32 class ID,
//! u32 size of the header data + header data (header chunks), u32 node count, reference table,
//! then the body. A packed body starts with u32 unpacked and u32 packed size, followed by
//! LZO1X data.
//!
//! Reference table after ForeverValidator (`src/format/archive/tmnf_gbx_body_reader.cpp`, MIT).

use crate::{Error, Result};

/// `0xFACADE01`: end of a node.
pub const FACADE: u32 = 0xfaca_de01;
/// `"SKIP"`: skippable chunk with a length.
pub const SKIP: u32 = 0x534b_4950;

/// Read cursor over a byte slice (little endian).
#[derive(Debug, Clone)]
pub struct Cursor<'a> {
    pub bytes: &'a [u8],
    pub pos: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(bytes: &'a [u8], pos: usize) -> Self {
        Self { bytes, pos }
    }
    pub fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.pos)
    }
    pub fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.remaining() < n {
            return Err(Error::Truncated(self.pos));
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
    pub fn peek_u32(&self) -> Result<u32> {
        self.clone().u32()
    }
    pub fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_bits(self.u32()?))
    }
    /// GBX string: u32 length + bytes.
    pub fn string(&mut self) -> Result<String> {
        let n = self.u32()? as usize;
        if n > 0x0fff_ffff {
            return Err(Error::Format(format!("string length {n} at {}", self.pos)));
        }
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
}

/// An entry of the header data (header chunk).
#[derive(Debug, Clone)]
pub struct HeaderChunk {
    pub id: u32,
    pub heavy: bool,
    pub data: Vec<u8>,
}

/// GBX header.
#[derive(Debug, Clone)]
pub struct Header {
    pub version: u16,
    /// Format bytes, e.g. `b"BUUR"` or `b"BUCR"`.
    pub format: [u8; 4],
    pub class_id: u32,
    /// Raw header data (`user data`).
    pub user_data: Vec<u8>,
    pub num_nodes: u32,
}

impl Header {
    /// Whether the body is LZO-packed.
    pub fn body_compressed(&self) -> bool {
        self.format[2] == b'C'
    }
    /// Splits the header data into header chunks (empty if none present or unreadable).
    pub fn header_chunks(&self) -> Result<Vec<HeaderChunk>> {
        if self.user_data.is_empty() {
            return Ok(Vec::new());
        }
        let mut c = Cursor::new(&self.user_data, 0);
        let n = c.u32()? as usize;
        if n > 0x1000 {
            return Err(Error::Format(format!("{n} Header-Chunks")));
        }
        let mut entries = Vec::with_capacity(n);
        for _ in 0..n {
            let id = c.u32()?;
            let size = c.u32()?;
            entries.push((id, size));
        }
        let mut out = Vec::with_capacity(n);
        for (id, size) in entries {
            let len = (size & 0x7fff_ffff) as usize;
            out.push(HeaderChunk {
                id,
                heavy: size & 0x8000_0000 != 0,
                data: c.take(len)?.to_vec(),
            });
        }
        Ok(out)
    }
}

/// Folder of the reference table.
#[derive(Debug, Clone)]
pub struct RefFolder {
    /// 1-based index of the parent folder, 0 = root.
    pub parent: u32,
    pub name: String,
}

/// External reference (file or resource).
#[derive(Debug, Clone)]
pub struct ExternalRef {
    pub flags: u32,
    /// Node index in the body under which the reference is used.
    pub node_index: u32,
    /// 1-based, 0 = folder of the source file (after `ancestor_level`).
    pub folder_index: u32,
    pub resource_index: u32,
    pub use_file: bool,
    pub name: String,
}

impl ExternalRef {
    pub fn is_resource(&self) -> bool {
        self.flags & 4 != 0
    }
}

/// Reference table (external nodes).
#[derive(Debug, Clone, Default)]
pub struct RefTable {
    pub num_nodes: u32,
    pub ancestor_level: u32,
    pub folders: Vec<RefFolder>,
    pub refs: Vec<ExternalRef>,
}

fn is_path_segment(s: &str) -> bool {
    !s.is_empty() && s != "." && s != ".." && !s.contains(['/', '\\', '\0'])
}

impl RefTable {
    /// Reads the reference table starting at `numExternalNodes` (the node count precedes it).
    pub fn read(c: &mut Cursor<'_>, version: u16, num_nodes: u32) -> Result<Self> {
        let ext = c.u32()?;
        if num_nodes > 0x10_0000 || ext > num_nodes {
            return Err(Error::Format(format!(
                "reference table: {ext} external of {num_nodes} nodes"
            )));
        }
        let mut t = RefTable {
            num_nodes,
            ..Default::default()
        };
        if ext == 0 {
            return Ok(t);
        }
        t.ancestor_level = c.u32()?;
        read_folders(c, 0, 0, &mut t.folders)?;
        for _ in 0..ext {
            let flags = c.u32()?;
            let mut r = ExternalRef {
                flags,
                node_index: 0,
                folder_index: u32::MAX,
                resource_index: u32::MAX,
                use_file: flags & 4 == 0,
                name: String::new(),
            };
            if flags & 4 != 0 {
                r.resource_index = c.u32()?;
            } else {
                r.name = c.string()?;
                if !is_path_segment(&r.name) {
                    return Err(Error::Format(format!("invalid ref name {:?}", r.name)));
                }
            }
            r.node_index = c.u32()?;
            if r.node_index == 0 || r.node_index > num_nodes {
                return Err(Error::Format(format!("ref node index {}", r.node_index)));
            }
            if version >= 5 {
                let use_file = c.u32()?;
                if use_file > 1 {
                    return Err(Error::Format("Ref useFile > 1".into()));
                }
                r.use_file = use_file != 0;
            }
            if flags & 4 == 0 {
                r.folder_index = c.u32()?;
                if r.folder_index != u32::MAX && r.folder_index as usize > t.folders.len() {
                    return Err(Error::Format(format!("ref folder {}", r.folder_index)));
                }
            }
            t.refs.push(r);
        }
        Ok(t)
    }

    /// External reference for a node index.
    pub fn by_node(&self, node_index: u32) -> Option<&ExternalRef> {
        self.refs.iter().find(|r| r.node_index == node_index)
    }

    /// Path of the reference relative to the folder of the source file (shortened by `ancestor_level`).
    pub fn declared_path(&self, r: &ExternalRef) -> Option<String> {
        if r.is_resource() || r.name.is_empty() {
            return None;
        }
        let mut parts = Vec::new();
        let mut idx = r.folder_index;
        let mut depth = 0;
        while idx != 0 && idx != u32::MAX {
            let f = self.folders.get(idx as usize - 1)?;
            parts.push(f.name.as_str());
            idx = f.parent;
            depth += 1;
            if depth > 64 {
                return None;
            }
        }
        parts.reverse();
        parts.push(&r.name);
        Some(parts.join("\\"))
    }

    /// Plain path of the reference, starting from the plain path of the file that contains it
    /// (as the original resolves reference paths).
    pub fn resolve(&self, source_path: &str, r: &ExternalRef) -> Option<String> {
        let declared = self.declared_path(r)?;
        let mut src: Vec<&str> = source_path.split('\\').collect();
        if src.iter().any(|s| !is_path_segment(s)) || src.len() <= self.ancestor_level as usize {
            return None;
        }
        src.pop();
        src.truncate(src.len().checked_sub(self.ancestor_level as usize)?);
        let mut out = src.join("\\");
        if !out.is_empty() {
            out.push('\\');
        }
        out.push_str(&declared);
        Some(out)
    }
}

fn read_folders(
    c: &mut Cursor<'_>,
    depth: u32,
    parent: u32,
    out: &mut Vec<RefFolder>,
) -> Result<()> {
    if depth > 64 {
        return Err(Error::Format("folder nested too deep".into()));
    }
    let n = c.u32()?;
    if n > 0x10000 || out.len() + n as usize > 0x10_0000 {
        return Err(Error::Format(format!("{n} subfolders")));
    }
    for _ in 0..n {
        let name = c.string()?;
        if !is_path_segment(&name) {
            return Err(Error::Format(format!("invalid folder name {name:?}")));
        }
        out.push(RefFolder { parent, name });
        let idx = out.len() as u32;
        read_folders(c, depth + 1, idx, out)?;
    }
    Ok(())
}

/// Reads header and reference table; also returns the byte offset after them.
pub fn read_header_and_refs(bytes: &[u8]) -> Result<(Header, RefTable, usize)> {
    let mut c = Cursor::new(bytes, 0);
    if c.take(3)? != b"GBX" {
        return Err(Error::Format("not a GBX file".into()));
    }
    let version = c.u16()?;
    if !(3..=6).contains(&version) {
        return Err(Error::Format(format!(
            "GBX version {version} not supported"
        )));
    }
    let mut format = *b"BUUR";
    let n_fmt = if version >= 4 { 4 } else { 3 };
    format[..n_fmt].copy_from_slice(c.take(n_fmt)?);
    let class_id = c.u32()?;
    let user_data = if version >= 6 {
        let n = c.u32()? as usize;
        c.take(n)?.to_vec()
    } else {
        Vec::new()
    };
    let num_nodes = c.u32()?;
    let refs = RefTable::read(&mut c, version, num_nodes)?;
    Ok((
        Header {
            version,
            format,
            class_id,
            user_data,
            num_nodes,
        },
        refs,
        c.pos,
    ))
}

/// A completely read GBX file.
#[derive(Debug, Clone)]
pub struct Gbx {
    pub header: Header,
    pub refs: RefTable,
    /// Body of the root node (already unpacked for LZO).
    pub body: Vec<u8>,
}

impl Gbx {
    /// Reads a GBX file from memory.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let (header, refs, off) = read_header_and_refs(bytes)?;
        let body = if header.body_compressed() {
            let mut c = Cursor::new(bytes, off);
            let unpacked = c.u32()? as usize;
            let packed = c.u32()? as usize;
            let data = c.take(packed)?;
            lzo_decompress(data, unpacked)?
        } else {
            bytes[off..].to_vec()
        };
        Ok(Self { header, refs, body })
    }

    /// Chunks of the root node.
    pub fn chunks(&self) -> ChunkCursor<'_> {
        ChunkCursor::new(&self.body)
    }
}

/// Largest unpacked body; a prepared file could otherwise fill the memory.
const MAX_BODY: usize = 256 << 20;

/// LZO1X decompression (GBX body).
pub fn lzo_decompress(data: &[u8], expected: usize) -> Result<Vec<u8>> {
    let out = lzokay_native::decompress_all_bounded(data, expected.min(MAX_BODY))
        .map_err(|e| Error::Format(format!("LZO: {e:?}")))?;
    if out.len() != expected {
        return Err(Error::Format(format!(
            "LZO: {} instead of {expected} bytes",
            out.len()
        )));
    }
    Ok(out)
}

/// Header of a chunk.
#[derive(Debug, Clone, Copy)]
pub struct ChunkHeader {
    pub id: u32,
    /// For skippable chunks (`SKIP` + length): range of the payload in the body.
    pub skip_range: Option<(usize, usize)>,
}

/// Iterates over the chunks of a node. Skippable chunks are delivered with their payload;
/// for others the caller must read the payload itself via [`ChunkCursor::cursor`]
/// before calling `next_chunk` again (their length is known only from the class).
pub struct ChunkCursor<'a> {
    pub cursor: Cursor<'a>,
    done: bool,
}

impl<'a> ChunkCursor<'a> {
    pub fn new(body: &'a [u8]) -> Self {
        Self {
            cursor: Cursor::new(body, 0),
            done: false,
        }
    }

    /// Next chunk; `None` after `0xFACADE01` or at the end of the data.
    pub fn next_chunk(&mut self) -> Result<Option<ChunkHeader>> {
        if self.done || self.cursor.remaining() == 0 {
            return Ok(None);
        }
        let id = self.cursor.u32()?;
        if id == FACADE {
            self.done = true;
            return Ok(None);
        }
        if self.cursor.remaining() >= 8 && self.cursor.peek_u32()? == SKIP {
            self.cursor.skip(4)?;
            let n = self.cursor.u32()? as usize;
            let start = self.cursor.pos;
            self.cursor.skip(n)?;
            return Ok(Some(ChunkHeader {
                id,
                skip_range: Some((start, start + n)),
            }));
        }
        Ok(Some(ChunkHeader {
            id,
            skip_range: None,
        }))
    }

    /// Payload of a skippable chunk.
    pub fn payload(&self, h: &ChunkHeader) -> Option<&'a [u8]> {
        h.skip_range.map(|(a, b)| &self.cursor.bytes[a..b])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &mut Vec<u8>, text: &str) {
        v.extend_from_slice(&(text.len() as u32).to_le_bytes());
        v.extend_from_slice(text.as_bytes());
    }
    fn u(v: &mut Vec<u8>, x: u32) {
        v.extend_from_slice(&x.to_le_bytes());
    }

    /// Small GBX file: one header chunk, two external references, body with two chunks.
    fn sample(body_lzo: bool) -> Vec<u8> {
        let mut v = b"GBX".to_vec();
        v.extend_from_slice(&6u16.to_le_bytes());
        v.extend_from_slice(if body_lzo { b"BUCR" } else { b"BUUR" });
        u(&mut v, 0x0901_1000);
        // header data: 1 chunk, id 0x09011001, 4 bytes
        let mut ud = Vec::new();
        u(&mut ud, 1);
        u(&mut ud, 0x0901_1001);
        u(&mut ud, 4);
        u(&mut ud, 0xdead_beef);
        u(&mut v, ud.len() as u32);
        v.extend_from_slice(&ud);
        u(&mut v, 3); // num nodes
        u(&mut v, 2); // external
        u(&mut v, 1); // ancestor level
        u(&mut v, 1); // 1 folder
        s(&mut v, "Image");
        u(&mut v, 0); // no subfolders
        // ref 1: file in Image\
        u(&mut v, 0);
        s(&mut v, "Foo.dds");
        u(&mut v, 1);
        u(&mut v, 1); // use file
        u(&mut v, 1); // folder 1
        // ref 2: resource
        u(&mut v, 4);
        u(&mut v, 77);
        u(&mut v, 2);
        u(&mut v, 0);
        let mut body = Vec::new();
        u(&mut body, 0x0901_1015);
        u(&mut body, 1);
        u(&mut body, 0x0901_1030);
        u(&mut body, SKIP);
        u(&mut body, 3);
        body.extend_from_slice(&[1, 2, 3]);
        u(&mut body, FACADE);
        if body_lzo {
            let packed = lzokay_native::compress(&body).unwrap();
            u(&mut v, body.len() as u32);
            u(&mut v, packed.len() as u32);
            v.extend_from_slice(&packed);
        } else {
            v.extend_from_slice(&body);
        }
        v
    }

    #[test]
    fn header_and_reference_table() {
        let g = Gbx::parse(&sample(false)).unwrap();
        assert_eq!(g.header.version, 6);
        assert_eq!(g.header.class_id, 0x0901_1000);
        let hc = g.header.header_chunks().unwrap();
        assert_eq!(hc.len(), 1);
        assert_eq!(hc[0].data, 0xdead_beefu32.to_le_bytes());
        assert_eq!(g.refs.num_nodes, 3);
        assert_eq!(g.refs.refs.len(), 2);
        let r = g.refs.by_node(1).unwrap();
        assert_eq!(g.refs.declared_path(r).unwrap(), "Image\\Foo.dds");
        // ancestor_level 1: shorten the source folder by one level
        assert_eq!(
            g.refs
                .resolve("Stadium\\Media\\Texture\\Bar.Texture.Gbx", r)
                .unwrap(),
            "Stadium\\Media\\Image\\Foo.dds"
        );
        assert!(g.refs.by_node(2).unwrap().is_resource());
    }

    #[test]
    fn body_chunks_plain_and_lzo() {
        for lzo in [false, true] {
            let g = Gbx::parse(&sample(lzo)).unwrap();
            let mut cc = g.chunks();
            let a = cc.next_chunk().unwrap().unwrap();
            assert_eq!(a.id, 0x0901_1015);
            assert!(a.skip_range.is_none());
            assert_eq!(cc.cursor.u32().unwrap(), 1);
            let b = cc.next_chunk().unwrap().unwrap();
            assert_eq!(cc.payload(&b).unwrap(), &[1, 2, 3]);
            assert!(cc.next_chunk().unwrap().is_none());
        }
    }

    #[test]
    fn lzo_known_stream() {
        // Hand-built LZO1X stream: 4 literals "abcd" + end marker (0x11 0x00 0x00).
        let data = [0x15, b'a', b'b', b'c', b'd', 0x11, 0x00, 0x00];
        assert_eq!(lzo_decompress(&data, 4).unwrap(), b"abcd");
        assert!(lzo_decompress(&data, 5).is_err());
    }

    #[test]
    fn rejects_non_gbx() {
        assert!(Gbx::parse(b"DDS \0\0\0\0").is_err());
    }
}
