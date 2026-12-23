//! Generic node/chunk reader for pack GBX files, including encrypted ones that need parser
//! feedback to decrypt.
//!
//! What the decryption feedback consists of (port of ForeverValidator's `StaticSolidArchiveStream`,
//! `src/format/static_solid/`, MIT, extended with values measured on the installed packs):
//!
//! 1. Every node that starts in the stream (the root and each inline node) reports a "feedback
//!    class" right after its class id has been read. It is a fixed per-class value, usually the
//!    direct parent class ([`classes::feedback_class_id`]).
//! 2. A few chunks report a value read from their payload (`CPlugSurfaceGeom` reports the minimum
//!    x of its bounding box as a float; `CPlugVisualIndexed` reports the class of its embedded index
//!    buffer).
//!
//! The values only depend on the class, but finding every inline node requires knowing the layout
//! of every non-skippable chunk in front of it. So the reader is generic (header, reference table,
//! chunk loop, `SKIP` chunks, node references, ids) and needs per-class chunk parsers
//! ([`plug`], [`game`]). An unknown non-skippable chunk stops the reader; the stop position is
//! reported in [`Archive::stop`].

pub mod classes;
mod class_table;
mod dump;
mod engine;
mod game;
pub mod particle;
pub mod vehicle_struct;
mod plug;
pub mod scene;
mod value;

use std::collections::{BTreeMap, HashMap};

use tmf_pak::PayloadStream;

use crate::gbx::{FACADE, Header, RefTable, SKIP, read_header_and_refs};
use crate::{Error, Result};

pub use dump::to_json;
pub use plug::{VertexAttr, VertexLayout, vertex_stride};
pub use value::{ChunkDump, Field, NodeDump, NodeRef, Value};
pub(crate) use value::find as find_field;

const MAX_ARRAY: u32 = 0x10_0000;
const MAX_STRING: u32 = 0x10_0000;
const SEGMENT_CAPACITY: usize = 64;
/// Bytes after a stop kept for diagnosis (decoded with the feedback known so far).
const STOP_PREVIEW: usize = 256;
/// Node indices for embedded nodes (no index in the stream) are allocated downwards from here.
const EMBEDDED_BASE: u32 = 0xf000_0000;

/// Where and why reading stopped before the end of the file.
#[derive(Debug, Clone)]
pub struct Stop {
    pub offset: usize,
    /// Nodes being read (outermost first): node index, class, current chunk.
    pub path: Vec<(u32, u32, Option<u32>)>,
    pub message: String,
    /// Up to 64 bytes from `offset` (already decrypted).
    pub next_bytes: Vec<u8>,
}

impl Stop {
    pub fn class_id(&self) -> Option<u32> {
        self.path.last().map(|p| p.1)
    }
    pub fn chunk_id(&self) -> Option<u32> {
        self.path.last().and_then(|p| p.2)
    }
}

/// Result of reading a GBX file with [`read_archive`].
#[derive(Debug, Clone)]
pub struct Archive {
    pub header: Header,
    pub refs: RefTable,
    /// Parsed nodes by index; the root is 0. Embedded nodes use indices from `0xf0000000` down.
    pub nodes: BTreeMap<u32, NodeDump>,
    /// Decoded size of the file.
    pub size: usize,
    /// Bytes consumed by the parser.
    pub parsed: usize,
    /// The file was parsed to its last byte and the decoder verified the end of the stream.
    pub complete: bool,
    pub stop: Option<Stop>,
    pub encrypted: bool,
    pub feedback_count: u32,
    /// Classes that started a node without a known feedback value (decryption after that point
    /// may be wrong if the class needs one).
    pub unknown_feedback: Vec<u32>,
    /// Skippable chunks whose layout is unknown and that were skipped by length.
    pub skipped_chunks: Vec<(u32, u32)>,
    /// The decoded file if [`Archive::complete`].
    pub bytes: Option<Vec<u8>>,
    /// With [`Options::decode_tail`]: the file decoded to the end after a stop, without further
    /// feedback. Only correct if no node starts after the stop (zlib accepted the stream).
    pub unverified_bytes: Option<Vec<u8>>,
}

impl Archive {
    pub fn class_id(&self) -> u32 {
        self.header.class_id
    }
    pub fn root(&self) -> Option<&NodeDump> {
        self.nodes.get(&0)
    }
    /// Declared path of an external node (relative to the folder of this file, see
    /// [`RefTable::resolve`]).
    pub fn external_path(&self, node: u32) -> Option<String> {
        let r = self.refs.by_node(node)?;
        self.refs.declared_path(r)
    }

    /// Plain path of an external node, resolved from the plain path of this file.
    pub fn ref_path(&self, source_path: &str, node: u32) -> Option<String> {
        self.refs.resolve(source_path, self.refs.by_node(node)?)
    }

    /// Complete, and every feedback value the file needed is known. A wrong value corrupts
    /// only 8 bytes per page, which a complete parse does not always notice.
    pub fn verified(&self) -> bool {
        self.complete && (self.unknown_feedback.is_empty() || !self.encrypted || self.size <= 256)
    }

    /// Set bits in the low 16 mantissa bits of all parsed floats. Hand-made values are mostly
    /// round; bytes decrypted with a wrong feedback value are not. Used to rank probe candidates.
    pub fn float_noise(&self) -> u32 {
        fn walk(v: &Value, n: &mut u32) {
            match v {
                Value::F32(x) => *n += (x.to_bits() & 0xffff).count_ones(),
                Value::Floats(xs) => xs.iter().for_each(|x| *n += (x.to_bits() & 0xffff).count_ones()),
                Value::List(l) => l.iter().for_each(|v| walk(v, n)),
                Value::Struct(fs) => fs.iter().for_each(|f| walk(&f.value, n)),
                _ => {}
            }
        }
        let mut n = 0;
        for node in self.nodes.values() {
            for c in &node.chunks {
                c.fields.iter().for_each(|f| walk(&f.value, &mut n));
            }
        }
        n
    }
}

/// What a node index of the file stands for once it has been seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// Entry of the reference table.
    External,
    /// Node defined in the stream, with its class.
    Inline(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum IdMode {
    #[default]
    Unknown,
    TextTagged,
    Inline,
    Shared,
}

/// A `CMwId` as stored in the stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Id {
    Invalid,
    Number(u32),
    Name(String),
}

impl Id {
    /// Name, or the number as text; `None` for the invalid id.
    pub fn into_string(self) -> Option<String> {
        match self {
            Id::Invalid => None,
            Id::Number(n) => Some(n.to_string()),
            Id::Name(s) => Some(s),
        }
    }
}

/// Lookback id state of one file (FV `CGameCtnReplayStaticSolidArchiveCMwIdState`): the version
/// word read on first use and the names seen so far.
#[derive(Debug, Clone, Default)]
pub struct Ids {
    mode: IdMode,
    names: Vec<String>,
}

impl Ids {
    /// Names in lookback order (reference `n` is `names()[n - 1]`).
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// Reads one id.
    pub fn read(&mut self, s: &mut PayloadStream<'_>) -> Result<Id> {
        let err = |s: &PayloadStream<'_>, m: String| Error::Format(format!("{m} (offset {})", s.offset()));
        let mut word = s.read_u32()?;
        if self.mode == IdMode::Unknown && (1..=3).contains(&word) {
            self.mode = match word {
                1 => IdMode::TextTagged,
                2 => IdMode::Inline,
                _ => IdMode::Shared,
            };
            word = s.read_u32()?;
        }
        if self.mode == IdMode::TextTagged {
            if word == 0 {
                return Ok(Id::Invalid);
            }
            return Ok(Id::Name(read_string(s)?));
        }
        if word == u32::MAX {
            return Ok(Id::Invalid);
        }
        let kind = word & 0xc000_0000;
        if kind == 0 || kind == 0xc000_0000 {
            return Ok(Id::Number(word & 0x3fff_ffff));
        }
        let payload = word & 0x0fff_ffff;
        if self.mode == IdMode::Shared && payload != 0 {
            return self
                .names
                .get(payload as usize - 1)
                .cloned()
                .map(Id::Name)
                .ok_or_else(|| err(s, format!("id reference {payload}")));
        }
        if self.mode == IdMode::Unknown && payload != 0 {
            return Err(err(s, "id reference before id version".into()));
        }
        let name = read_string(s)?;
        // FV caps its cache at 128 names; the menu files need more, and the original keeps them all.
        if self.mode == IdMode::Shared {
            self.names.push(name.clone());
        }
        Ok(Id::Name(name))
    }
}

fn read_string(s: &mut PayloadStream<'_>) -> Result<String> {
    let n = s.read_u32()?;
    if n > MAX_STRING {
        return Err(Error::Format(format!("string length {n} (offset {})", s.offset())));
    }
    let mut v = vec![0u8; n as usize];
    s.read(&mut v)?;
    Ok(String::from_utf8_lossy(&v).into_owned())
}

/// Per-file reader state that outlives a single node: node table, lookback ids, indices for
/// embedded nodes and feedback overrides. A reader for classes outside this crate (tmf-menu)
/// keeps one per file and lends it to [`parse_node_in`] so both readers share one node and id
/// table.
#[derive(Debug, Clone)]
pub struct State {
    /// Node count from the file header; larger indices are invalid.
    pub num_nodes: u32,
    pub slots: HashMap<u32, Slot>,
    pub ids: Ids,
    /// Next index for an embedded node is `next_embedded - 1` (allocated downwards).
    pub next_embedded: u32,
    /// Feedback value per class, replacing [`classes::feedback_class_id`].
    pub feedback_overrides: HashMap<u32, u32>,
    /// See [`Options::keep_skipped`].
    pub keep_skipped: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            num_nodes: 0,
            slots: HashMap::new(),
            ids: Ids::default(),
            next_embedded: EMBEDDED_BASE,
            feedback_overrides: HashMap::new(),
            keep_skipped: false,
        }
    }
}

impl State {
    /// Takes the next index for an embedded node (no index in the stream).
    pub fn alloc_embedded(&mut self) -> u32 {
        self.next_embedded -= 1;
        self.next_embedded
    }
}

/// The reader. Chunk parsers get `&mut Reader` plus the field list of the chunk being read and
/// use the recording helpers (`u32`, `f32`, `node`, ...).
pub struct Reader<'s, 'a> {
    s: &'s mut PayloadStream<'a>,
    st: State,
    nodes: BTreeMap<u32, NodeDump>,
    frames: Vec<(u32, u32, Option<u32>)>,
    unknown_feedback: Vec<u32>,
    skipped: Vec<(u32, u32)>,
    /// Byte count of the `SKIP` block of the chunk being parsed, if it had one.
    skip_len: Option<u32>,
    visual: Option<plug::VisualState>,
    /// LOD count of the `CSceneVehicleStruct` being read (its chunk 0x006).
    vehicle_lods: u32,
    /// Feedback words reported to the stream: (class or chunk id, value).
    fed: Vec<(u32, u32)>,
}

type F = Vec<Field>;

impl<'s, 'a> Reader<'s, 'a> {
    fn new(s: &'s mut PayloadStream<'a>, st: State) -> Self {
        Self {
            s,
            st,
            nodes: BTreeMap::new(),
            frames: Vec::new(),
            unknown_feedback: Vec::new(),
            skipped: Vec::new(),
            skip_len: None,
            visual: None,
            vehicle_lods: 0,
            fed: Vec::new(),
        }
    }

    fn feed(&mut self, source: u32, value: u32) {
        self.s.feedback_u32(value);
        self.fed.push((source, value));
    }

    pub fn err(&self, msg: impl Into<String>) -> Error {
        Error::Format(format!("{} (offset {})", msg.into(), self.s.offset()))
    }

    pub fn offset(&self) -> usize {
        self.s.offset()
    }

    /// Size of the `SKIP` block around the current chunk (`None` for streamed chunks).
    pub fn skip_len(&self) -> Option<u32> {
        self.skip_len
    }

    // --- raw reads (not recorded) ---

    pub fn read_u32(&mut self) -> Result<u32> {
        Ok(self.s.read_u32()?)
    }

    pub fn read_u16(&mut self) -> Result<u16> {
        let mut b = [0u8; 2];
        self.s.read(&mut b)?;
        Ok(u16::from_le_bytes(b))
    }

    pub fn read_u8(&mut self) -> Result<u8> {
        let mut b = [0u8; 1];
        self.s.read(&mut b)?;
        Ok(b[0])
    }

    pub fn read_f32(&mut self) -> Result<f32> {
        Ok(f32::from_bits(self.read_u32()?))
    }

    pub fn peek_u32(&mut self) -> Result<u32> {
        Ok(self.s.peek_u32()?)
    }

    fn can_peek(&self) -> bool {
        self.s.offset() + 4 <= self.s.len()
    }

    pub fn read_string(&mut self) -> Result<String> {
        read_string(self.s)
    }

    pub fn skip_raw(&mut self, n: usize) -> Result<()> {
        Ok(self.s.skip(n)?)
    }

    pub fn count(&mut self, max: u32) -> Result<u32> {
        let n = self.read_u32()?;
        if n > max {
            return Err(self.err(format!("count {n} > {max}")));
        }
        Ok(n)
    }

    /// Reports an extra feedback value (in addition to the per-node class feedback).
    pub fn feedback(&mut self, value: u32) {
        let source = self.frames.last().and_then(|f| f.2).unwrap_or(0);
        self.feed(source, value);
    }

    // --- recording reads ---

    pub fn u32(&mut self, f: &mut F, name: &'static str) -> Result<u32> {
        let v = self.read_u32()?;
        f.push(Field::new(name, Value::U32(v)));
        Ok(v)
    }

    pub fn hex(&mut self, f: &mut F, name: &'static str) -> Result<u32> {
        let v = self.read_u32()?;
        f.push(Field::new(name, Value::Hex(v)));
        Ok(v)
    }

    pub fn u16(&mut self, f: &mut F, name: &'static str) -> Result<u16> {
        let v = self.read_u16()?;
        f.push(Field::new(name, Value::U32(v.into())));
        Ok(v)
    }

    pub fn u8(&mut self, f: &mut F, name: &'static str) -> Result<u8> {
        let v = self.read_u8()?;
        f.push(Field::new(name, Value::U32(v.into())));
        Ok(v)
    }

    pub fn f32(&mut self, f: &mut F, name: &'static str) -> Result<f32> {
        let v = self.read_f32()?;
        f.push(Field::new(name, Value::F32(v)));
        Ok(v)
    }

    /// 32-bit boolean. Values other than 0/1 are recorded as numbers.
    pub fn bool(&mut self, f: &mut F, name: &'static str) -> Result<u32> {
        let v = self.read_u32()?;
        f.push(Field::new(
            name,
            if v <= 1 {
                Value::Bool(v == 1)
            } else {
                Value::U32(v)
            },
        ));
        Ok(v)
    }

    /// 32-bit boolean that must be 0 or 1.
    pub fn strict_bool(&mut self, f: &mut F, name: &'static str) -> Result<bool> {
        let v = self.bool(f, name)?;
        if v > 1 {
            return Err(self.err(format!("{name}: bool {v}")));
        }
        Ok(v == 1)
    }

    pub fn floats(&mut self, f: &mut F, name: &'static str, n: usize) -> Result<Vec<f32>> {
        let mut v = Vec::with_capacity(n);
        for _ in 0..n {
            v.push(self.read_f32()?);
        }
        f.push(Field::new(name, Value::Floats(v.clone())));
        Ok(v)
    }

    pub fn vec3(&mut self, f: &mut F, name: &'static str) -> Result<[f32; 3]> {
        let v = self.floats(f, name, 3)?;
        Ok([v[0], v[1], v[2]])
    }

    pub fn string(&mut self, f: &mut F, name: &'static str) -> Result<String> {
        let v = self.read_string()?;
        f.push(Field::new(name, Value::Str(v.clone())));
        Ok(v)
    }

    pub fn skip(&mut self, f: &mut F, name: &'static str, n: usize) -> Result<()> {
        let start = self.s.offset();
        self.skip_raw(n)?;
        let keep = if self.st.keep_skipped { n } else { n.min(16) };
        let preview = self.s.produced()[start..start + keep].to_vec();
        f.push(Field::new(name, Value::Bytes { len: n, preview }));
        Ok(())
    }

    /// `u32 count` followed by `count * stride` bytes.
    pub fn skip_counted(&mut self, f: &mut F, name: &'static str, stride: usize) -> Result<u32> {
        let n = self.count(0x1000_0000)?;
        let total = (n as usize)
            .checked_mul(stride)
            .filter(|t| self.s.offset() + t <= self.s.len())
            .ok_or_else(|| self.err(format!("{name}: {n} x {stride} bytes")))?;
        let start = self.s.offset();
        self.skip_raw(total)?;
        let keep = if self.st.keep_skipped { total } else { total.min(16) };
        let preview = self.s.produced()[start..start + keep].to_vec();
        f.push(Field::new(name, Value::Array { count: n, stride, preview }));
        Ok(n)
    }

    /// Id (lookback string), as ForeverValidator resolves ids in static-solid archives.
    pub fn id(&mut self, f: &mut F, name: &'static str) -> Result<Option<String>> {
        let v = self.st.ids.read(self.s)?;
        f.push(Field::new(
            name,
            match &v {
                Id::Invalid => Value::Null,
                Id::Number(n) => Value::U32(*n),
                Id::Name(s) => Value::Str(s.clone()),
            },
        ));
        Ok(v.into_string())
    }

    /// Node reference; parses an inline node that starts here
    /// (FV `ReadNodeRefWithInlineState`). Returns the index (`u32::MAX` = null).
    pub fn node(&mut self, f: &mut F, name: &'static str) -> Result<u32> {
        let (index, r) = self.read_node_ref()?;
        f.push(Field::new(name, Value::Node(r)));
        Ok(index)
    }

    /// Reference to an external node (FV `ReadFidRef`).
    pub fn fid(&mut self, f: &mut F, name: &'static str) -> Result<u32> {
        let index = self.read_u32()?;
        if index == u32::MAX {
            f.push(Field::new(name, Value::Node(NodeRef::Null)));
            return Ok(index);
        }
        if index > self.st.num_nodes || self.st.slots.get(&index) != Some(&Slot::External) {
            return Err(self.err(format!("{name}: node {index} is not external")));
        }
        f.push(Field::new(name, Value::Node(NodeRef::External(index))));
        Ok(index)
    }

    fn read_node_ref(&mut self) -> Result<(u32, NodeRef)> {
        let index = self.read_u32()?;
        if index == u32::MAX {
            return Ok((index, NodeRef::Null));
        }
        if index == 0xffff_fffe {
            return Ok((index, NodeRef::Deferred));
        }
        if index > self.st.num_nodes {
            return Err(self.err(format!("node index {index} > {}", self.st.num_nodes)));
        }
        match self.st.slots.get(&index) {
            Some(Slot::External) => return Ok((index, NodeRef::External(index))),
            Some(Slot::Inline(_)) => return Ok((index, NodeRef::Backref(index))),
            None => {}
        }
        self.s.ensure(self.s.offset() + 4)?;
        let class = canonical_class(self.peek_u32()?);
        if !classes::is_node_class(class)
            && !(self.st.feedback_overrides.contains_key(&class) && classes::has_parser(class))
        {
            if class & 0xfff == 0 && (1..=0x2f).contains(&(class >> 24)) {
                return Err(self.err(format!(
                    "node {index}: no parser for class {}",
                    classes::label(class)
                )));
            }
            // As in FV: no class id follows, the node is defined elsewhere.
            return Ok((index, NodeRef::Forward(index)));
        }
        self.read_u32()?;
        self.st.slots.insert(index, Slot::Inline(class));
        self.parse_node(index, class)?;
        Ok((index, NodeRef::Inline(index)))
    }

    /// Node without index whose chunk stream follows directly (FV `ParseEmbeddedNodeArchive`).
    pub fn embedded(&mut self, f: &mut F, name: &'static str, class: u32) -> Result<()> {
        let index = self.st.alloc_embedded();
        self.parse_node(index, class)?;
        f.push(Field::new(name, Value::Node(NodeRef::Embedded(index))));
        Ok(())
    }

    /// `count` items read by `item`, recorded as a list of structs.
    pub fn list(
        &mut self,
        f: &mut F,
        name: &'static str,
        n: u32,
        mut item: impl FnMut(&mut Self, &mut F) -> Result<()>,
    ) -> Result<()> {
        let mut items = Vec::new();
        for _ in 0..n {
            let mut g = Vec::new();
            let r = item(self, &mut g);
            items.push(Value::Struct(g));
            if let Err(e) = r {
                f.push(Field::new(name, Value::List(items)));
                return Err(e);
            }
        }
        f.push(Field::new(name, Value::List(items)));
        Ok(())
    }

    /// `u32 count` then items.
    pub fn counted(
        &mut self,
        f: &mut F,
        name: &'static str,
        item: impl FnMut(&mut Self, &mut F) -> Result<()>,
    ) -> Result<()> {
        let n = self.count(MAX_ARRAY)?;
        self.list(f, name, n, item)
    }

    /// `u32 count` then node references.
    pub fn nodes(&mut self, f: &mut F, name: &'static str) -> Result<()> {
        let n = self.count(MAX_ARRAY)?;
        let mut items = Vec::new();
        for _ in 0..n {
            match self.read_node_ref() {
                Ok((_, r)) => items.push(Value::Node(r)),
                Err(e) => {
                    f.push(Field::new(name, Value::List(items)));
                    return Err(e);
                }
            }
        }
        f.push(Field::new(name, Value::List(items)));
        Ok(())
    }

    // --- node parsing ---

    fn apply_class_feedback(&mut self, class: u32) {
        let v = match self.st.feedback_overrides.get(&class) {
            Some(v) => Some(*v),
            None => classes::feedback_class_id(class),
        };
        match v {
            Some(0) => {}
            Some(v) => self.feed(class, v),
            None => {
                if !self.unknown_feedback.contains(&class) {
                    self.unknown_feedback.push(class);
                }
            }
        }
    }

    /// FV `ParseNodeArchiveInternal`.
    fn parse_node(&mut self, index: u32, class: u32) -> Result<()> {
        self.apply_class_feedback(class);
        let owner = self.frames.last().map(|fr| fr.1);
        self.frames.push((index, class, None));
        self.nodes.insert(
            index,
            NodeDump {
                index,
                class_id: class,
                chunks: Vec::new(),
            },
        );
        if let Some(special) = plug::special_node(class) {
            let mut f = Vec::new();
            let start = self.s.offset();
            let r = special(self, &mut f);
            self.push_chunk(index, class, start, None, f, r.is_ok());
            r?;
            self.frames.pop();
            return Ok(());
        }
        loop {
            let next = self.peek_u32()?;
            if let Some(owner) = owner
                && !known_chunk(class, canonical_chunk(class, next))
                && known_chunk(owner, canonical_chunk(owner, next))
            {
                // Inline node without its own end marker: the owner's next chunk follows.
                break;
            }
            let raw = self.read_u32()?;
            if raw == FACADE {
                break;
            }
            let chunk = canonical_chunk(class, raw);
            self.frames.last_mut().unwrap().2 = Some(chunk);
            let start = self.s.offset() - 4;
            let mut skip_len = None;
            // An embedded node reports its class before the next read. Looking ahead over a page boundary would fetch the
            // page without that value and garble its first eight bytes.
            if !matches!(chunk, 0x0a01_1005 | classes::ids::CSCENE_LIGHT | 0x0503_1000) && self.can_peek() && self.peek_u32()? == SKIP {
                self.read_u32()?;
                skip_len = Some(self.read_u32()?);
            }
            if !known_chunk(class, chunk) {
                let Some(n) = skip_len else {
                    return Err(self.err(format!(
                        "unknown chunk {chunk:08x} in {}",
                        classes::label(class)
                    )));
                };
                self.skip_raw(n as usize)?;
                self.skipped.push((class, chunk));
                self.push_chunk(index, chunk, start, skip_len, Vec::new(), true);
                continue;
            }
            self.skip_len = skip_len;
            let body = self.s.offset();
            let mut f = Vec::new();
            let mut r = parse_chunk(self, &mut f, class, chunk);
            if r.is_ok()
                && let Some(n) = skip_len
                && self.s.offset() != body + n as usize
            {
                r = Err(self.err(format!(
                    "chunk {chunk:08x}: parsed {} of {n} bytes",
                    self.s.offset() - body
                )));
            }
            self.push_chunk(index, chunk, start, skip_len, f, r.is_ok());
            r?;
        }
        self.frames.pop();
        Ok(())
    }

    fn push_chunk(
        &mut self,
        index: u32,
        id: u32,
        offset: usize,
        skip: Option<u32>,
        fields: F,
        ok: bool,
    ) {
        if let Some(n) = self.nodes.get_mut(&index) {
            n.chunks.push(ChunkDump {
                id,
                offset,
                skippable: skip,
                fields,
                ok,
            });
        }
    }

    /// `ReadGbxRootArchive` + `ParseRefSection` (FV `static_solid_archive_root_reader.cpp`).
    /// The `ensure` calls reproduce the read pattern exactly; they decide which bytes are already
    /// decrypted when the first feedback arrives.
    fn read_root_header(&mut self) -> Result<u32> {
        let mut magic = [0u8; 3];
        self.s.read(&mut magic)?;
        if &magic != b"GBX" {
            return Err(self.err("not a GBX file"));
        }
        let version = self.read_u16()?;
        self.skip_raw(4)?;
        let class_id = self.read_u32()?;
        let header_size = self.read_u32()?;
        if header_size as usize > self.s.len() {
            return Err(self.err("header size"));
        }
        self.skip_raw(header_size as usize)?;
        let num_nodes = self.read_u32()?;
        let ext = self.read_u32()?;
        if num_nodes > 0x10_0000 || ext > 0x10_0000 {
            return Err(self.err("reference table"));
        }
        self.st.num_nodes = num_nodes;
        if ext > 0 {
            self.read_u32()?; // ancestor level
            self.read_subfolders(0)?;
            for _ in 0..ext {
                let flags = self.read_u32()?;
                if flags & 4 != 0 {
                    self.skip_raw(4)?;
                } else {
                    let n = self.read_u32()? as usize;
                    if n >= SEGMENT_CAPACITY * 4 {
                        return Err(self.err("reference name too long"));
                    }
                    self.s.ensure(self.s.offset() + n)?;
                    self.skip_raw(n)?;
                }
                let node = self.read_u32()?;
                if node > num_nodes {
                    return Err(self.err("reference node index"));
                }
                if version >= 5 {
                    self.read_u32()?;
                }
                if flags & 4 == 0 {
                    self.read_u32()?;
                }
                self.st.slots.insert(node, Slot::External);
            }
        }
        Ok(class_id)
    }

    fn read_subfolders(&mut self, depth: u32) -> Result<()> {
        if depth > 16 {
            return Err(self.err("folders nested too deep"));
        }
        let n = self.read_u32()?;
        if n > 0x10000 {
            return Err(self.err("too many folders"));
        }
        for _ in 0..n {
            let len = self.read_u32()? as usize;
            if len >= SEGMENT_CAPACITY {
                return Err(self.err("folder name too long"));
            }
            self.s.ensure(self.s.offset() + len)?;
            self.skip_raw(len)?;
            self.read_subfolders(depth + 1)?;
        }
        Ok(())
    }
}

/// `TMNF_CPlugTreeCanonicalChunkIdFromArchiveWord`: packed solids encode tree selectors with a
/// different high byte.
fn canonical_class(word: u32) -> u32 {
    let low = word & 0xffff;
    if word & 0xff00_0000 != 0x0900_0000 && (0xf000..=0xf01a).contains(&low) {
        0x0904_0000 | low
    } else {
        word
    }
}

fn canonical_chunk(class: u32, chunk: u32) -> u32 {
    use classes::ids::*;
    match class {
        CPLUG_SOLID => {
            let low = chunk & 0xffff;
            if chunk & 0xffff_0000 != 0x0900_0000 && (0x5000..=0x5012).contains(&low) {
                0x0900_0000 | low
            } else {
                chunk
            }
        }
        CPLUG_TREE | CPLUG_TREE_VISUAL_MIP | CPLUG_TREE_LIGHT => canonical_class(chunk),
        _ => chunk,
    }
}

fn known_chunk(class: u32, chunk: u32) -> bool {
    plug::known_chunk(class, chunk)
        || game::known_chunk(class, chunk)
        || engine::known_chunk(class, chunk)
        || scene::known_chunk(class, chunk)
}

fn parse_chunk(r: &mut Reader, f: &mut F, class: u32, chunk: u32) -> Result<()> {
    if plug::known_chunk(class, chunk) {
        plug::parse_chunk(r, f, class, chunk)
    } else if engine::known_chunk(class, chunk) {
        engine::parse_chunk(r, f, class, chunk)
    } else if scene::known_chunk(class, chunk) {
        scene::parse_chunk(r, f, class, chunk)
    } else {
        game::parse_chunk(r, f, class, chunk)
    }
}

/// Reads a GBX file from a pack stream (feedback is applied if it is encrypted) as far as the
/// chunk parsers allow. Never fails: problems are reported in [`Archive::stop`].
pub fn read_archive(stream: PayloadStream<'_>) -> Archive {
    read_archive_with(stream, &Options::default())
}

/// Options for [`read_archive_with`].
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Feedback value per class, replacing [`classes::feedback_class_id`] (for probing).
    pub feedback_overrides: HashMap<u32, u32>,
    /// After a stop, decode the rest of the file without further feedback into
    /// [`Archive::unverified_bytes`].
    pub decode_tail: bool,
    /// Keep the full bytes of skipped fields in their `preview` instead of the first 16 (for
    /// callers that decode vertex or index data themselves).
    pub keep_skipped: bool,
}

pub fn read_archive_with(mut stream: PayloadStream<'_>, opts: &Options) -> Archive {
    let size = stream.len();
    let encrypted = stream.is_encrypted();
    let st = State {
        feedback_overrides: opts.feedback_overrides.clone(),
        keep_skipped: opts.keep_skipped,
        ..State::default()
    };
    let mut r = Reader::new(&mut stream, st);
    let header_result = r.read_root_header();
    let mut stop = None;
    let mut class_id = 0;
    match header_result {
        Ok(c) => {
            class_id = c;
            r.st.slots.insert(0, Slot::Inline(c));
            if let Err(e) = r.parse_node(0, c) {
                stop = Some(make_stop(&mut r, e));
            } else if r.s.offset() != size {
                let e = r.err(format!("root node ends at {} of {size}", r.s.offset()));
                stop = Some(make_stop(&mut r, e));
            }
        }
        Err(e) => stop = Some(make_stop(&mut r, e)),
    }
    let parsed = r.s.offset();
    let nodes = std::mem::take(&mut r.nodes);
    let unknown_feedback = std::mem::take(&mut r.unknown_feedback);
    let skipped_chunks = std::mem::take(&mut r.skipped);
    drop(r);
    let feedback_count = stream.feedback_count();
    let (header, refs) = match read_header_and_refs(stream.produced()) {
        Ok((h, t, _)) => (h, t),
        Err(_) => (
            Header {
                version: 0,
                format: *b"????",
                class_id,
                user_data: Vec::new(),
                num_nodes: 0,
            },
            RefTable::default(),
        ),
    };
    let mut bytes = None;
    let mut unverified_bytes = None;
    if stop.is_some() && opts.decode_tail {
        unverified_bytes = stream.finish().ok();
    } else if stop.is_none() {
        match stream.finish() {
            Ok(b) => bytes = Some(b),
            Err(e) => {
                stop = Some(Stop {
                    offset: parsed,
                    path: Vec::new(),
                    message: format!("end of stream: {e}"),
                    next_bytes: Vec::new(),
                })
            }
        }
    }
    Archive {
        header,
        refs,
        nodes,
        size,
        parsed,
        complete: bytes.is_some(),
        stop,
        encrypted,
        feedback_count,
        unknown_feedback,
        skipped_chunks,
        bytes,
        unverified_bytes,
    }
}

/// Reads a loose (unencrypted) GBX file, e.g. from `GameData`; an LZO body is unpacked first.
pub fn read_loose(bytes: &[u8]) -> Result<Archive> {
    read_loose_with(bytes, &Options::default())
}

/// [`read_loose`] with options (e.g. `keep_skipped` for vertex data).
pub fn read_loose_with(bytes: &[u8], opts: &Options) -> Result<Archive> {
    let (header, _, off) = read_header_and_refs(bytes)?;
    let plain = if header.body_compressed() {
        let g = crate::gbx::Gbx::parse(bytes)?;
        let mut v = bytes[..off].to_vec();
        v.extend_from_slice(&g.body);
        v
    } else {
        bytes.to_vec()
    };
    Ok(read_archive_with(PayloadStream::decoded(plain), opts))
}

/// Nodes read by [`parse_node_in`].
#[derive(Debug, Clone, Default)]
pub struct Parsed {
    /// The node and every node defined inline or embedded in it, by index.
    pub nodes: BTreeMap<u32, NodeDump>,
    /// Feedback words reported to the stream, in order: (class for a node start, chunk id for a
    /// chunk's extra value, value). The class feedback of the node itself comes first.
    pub feedback: Vec<(u32, u32)>,
    /// Classes that started a node without a known feedback value.
    pub unknown_feedback: Vec<u32>,
    /// Skippable chunks of unknown layout that were skipped by length.
    pub skipped_chunks: Vec<(u32, u32)>,
    /// Why reading stopped; the stream is then left inside the node.
    pub stop: Option<Stop>,
}

/// Whether [`parse_node_in`] can read nodes of `class`: chunk parsers and feedback value are
/// known.
pub fn parses_class(class: u32) -> bool {
    classes::is_node_class(class)
}

/// Parses node `index` of `class` with this crate's chunk parsers, for a reader of another crate
/// that met the node in its own stream (inline after a node reference, class id already read).
///
/// Uses and updates the caller's per-file `state` (node table, lookback ids, embedded indices,
/// feedback overrides), so ids and nodes stay shared with the caller's reader. Reports the class
/// feedback of `class` and of every nested node to the stream, as [`read_archive`] does; the
/// caller must not report its own value for this node. Stops at the node's end marker
/// (`FACADE`), which it consumes.
pub fn parse_node_in(stream: &mut PayloadStream<'_>, state: &mut State, index: u32, class: u32) -> Parsed {
    let mut r = Reader::new(stream, std::mem::take(state));
    r.st.slots.insert(index, Slot::Inline(class));
    let stop = r.parse_node(index, class).err().map(|e| {
        let offset = r.s.offset();
        let produced = r.s.produced();
        let end = (offset + 64).min(produced.len());
        Stop {
            offset,
            path: r.frames.clone(),
            message: e.to_string(),
            next_bytes: produced[offset.min(end)..end].to_vec(),
        }
    });
    *state = std::mem::take(&mut r.st);
    Parsed {
        nodes: std::mem::take(&mut r.nodes),
        feedback: std::mem::take(&mut r.fed),
        unknown_feedback: std::mem::take(&mut r.unknown_feedback),
        skipped_chunks: std::mem::take(&mut r.skipped),
        stop,
    }
}

fn make_stop(r: &mut Reader, e: Error) -> Stop {
    let offset = r.s.offset();
    let have = r.s.produced().len();
    let want = (offset + STOP_PREVIEW).min(r.s.len());
    if want > have {
        let _ = r.s.ensure(want);
    }
    let produced = r.s.produced();
    let next_bytes = produced[offset.min(produced.len())..want.min(produced.len())].to_vec();
    Stop {
        offset,
        path: r.frames.clone(),
        message: e.to_string(),
        next_bytes,
    }
}

/// Reads a pack file (`Pack:` prefix optional, plain or hashed path) and requires a verified
/// parse ([`Archive::verified`]).
pub fn open_verified(packs: &tmf_pak::PackSet, path: &str) -> Result<(tmf_pak::FileRef, Archive)> {
    let r = packs.resolve(path).ok_or_else(|| Error::NotFound(path.to_string()))?;
    let a = read_archive(packs.open_stream_ref(r)?);
    if !a.verified() {
        let why = match (&a.stop, a.complete) {
            (Some(s), _) => s.message.clone(),
            (None, true) => format!("feedback unknown for {:08x?}", a.unknown_feedback),
            (None, false) => "incomplete".into(),
        };
        return Err(Error::Unsupported(format!("{path}: {why}")));
    }
    Ok((r, a))
}

/// Decodes a pack file completely (with feedback when encrypted). Fails unless every chunk could be
/// parsed to the end of the file.
pub fn decode_file(stream: PayloadStream<'_>) -> Result<Vec<u8>> {
    let a = read_archive(stream);
    match (a.bytes, a.stop) {
        (Some(b), _) => Ok(b),
        (None, Some(s)) => Err(Error::Unsupported(s.message)),
        (None, None) => Err(Error::Unsupported("incomplete".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::classes::ids;
    use super::*;

    fn u(v: &mut Vec<u8>, x: u32) {
        v.extend_from_slice(&x.to_le_bytes());
    }

    fn s(v: &mut Vec<u8>, t: &str) {
        u(v, t.len() as u32);
        v.extend_from_slice(t.as_bytes());
    }

    fn file(class: u32, num_nodes: u32, body: &[u8]) -> Vec<u8> {
        let mut v = b"GBX".to_vec();
        v.extend_from_slice(&6u16.to_le_bytes());
        v.extend_from_slice(b"BUUR");
        u(&mut v, class);
        u(&mut v, 0); // no header chunks
        u(&mut v, num_nodes);
        u(&mut v, 0); // no external references
        v.extend_from_slice(body);
        v
    }

    fn read(bytes: Vec<u8>) -> Archive {
        read_archive(PayloadStream::decoded(bytes))
    }

    /// CPlugMaterial with an inline CPlugMaterialCustom whose bitmap names use the id cache.
    #[test]
    fn inline_node_and_id_lookback() {
        let mut b = Vec::new();
        u(&mut b, 0x0907_9007);
        u(&mut b, 1); // node 1, inline
        u(&mut b, ids::CPLUG_MATERIAL_CUSTOM);
        u(&mut b, 0x0903_a006);
        u(&mut b, 2);
        u(&mut b, 3); // id version: shared cache
        u(&mut b, 0x4000_0000);
        s(&mut b, "Diffuse");
        u(&mut b, 0);
        u(&mut b, u32::MAX);
        u(&mut b, 0x4000_0001); // cache entry 1
        u(&mut b, 0);
        u(&mut b, u32::MAX);
        u(&mut b, FACADE);
        u(&mut b, FACADE);
        let a = read(file(ids::CPLUG_MATERIAL, 2, &b));
        assert!(a.complete, "{:?}", a.stop.map(|s| s.message));
        assert!(a.verified());
        let custom = &a.nodes[&1];
        assert_eq!(custom.class_id, ids::CPLUG_MATERIAL_CUSTOM);
        let list = custom.field("bitmaps").unwrap().as_list().unwrap();
        let names: Vec<_> = list
            .iter()
            .map(|v| super::value::find(v.as_struct().unwrap(), "name").unwrap().as_str().unwrap())
            .collect();
        assert_eq!(names, ["Diffuse", "Diffuse"]);
        let json = to_json(&a);
        assert!(json.contains("\"CPlugMaterialCustom\""));
    }

    #[test]
    fn unknown_skippable_chunk_is_skipped() {
        let mut b = Vec::new();
        u(&mut b, 0x0907_9020);
        u(&mut b, SKIP);
        u(&mut b, 4);
        u(&mut b, 0x1234_5678);
        u(&mut b, 0x0907_900e);
        u(&mut b, 0x10);
        u(&mut b, FACADE);
        let a = read(file(ids::CPLUG_MATERIAL, 1, &b));
        assert!(a.complete);
        assert_eq!(a.skipped_chunks, [(ids::CPLUG_MATERIAL, 0x0907_9020)]);
    }

    #[test]
    fn unknown_chunk_without_skip_stops_cleanly() {
        let mut b = Vec::new();
        u(&mut b, 0x0907_9020);
        u(&mut b, 7);
        u(&mut b, FACADE);
        let a = read(file(ids::CPLUG_MATERIAL, 1, &b));
        assert!(!a.complete);
        let stop = a.stop.unwrap();
        assert_eq!(stop.class_id(), Some(ids::CPLUG_MATERIAL));
        assert_eq!(stop.chunk_id(), Some(0x0907_9020));
        assert_eq!(&stop.next_bytes[..4], &7u32.to_le_bytes());
    }

    #[test]
    fn trailing_bytes_are_an_error() {
        let mut b = Vec::new();
        u(&mut b, FACADE);
        u(&mut b, 0);
        let a = read(file(ids::CPLUG_MATERIAL, 1, &b));
        assert!(!a.complete);
    }

    #[test]
    fn vertex_stride_from_flags() {
        // Pack visuals: optional, packed attributes.
        assert_eq!(vertex_stride(0x380), 12);
        assert_eq!(vertex_stride(0x3a0), 16);
        assert_eq!(vertex_stride(0x3e0), 20);
        assert_eq!(vertex_stride(0x3b8), 16);
        // Skin bodies (flags 0x38 in all 910 visuals of 64 CarCommon solids): float normal and colour, 40 bytes.
        assert_eq!(vertex_stride(0x38), 40);
        assert_eq!(VertexLayout::from_flags(0x38).color_offset(), 24);
    }
}
