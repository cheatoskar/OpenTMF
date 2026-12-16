//! Node/chunk reader for the menu GBX classes (CGameMenu, CControl*, styles, fonts).
//!
//! Same stream rules as `tmf_gbx::archive` (node refs with inline nodes, lookback ids, `SKIP`
//! chunks, decryption feedback per started node) with its own chunk parsers for the menu classes.
//! Plug, function and light nodes (bitmaps, materials, shaders, solids, ...) are handed to
//! `tmf_gbx::archive::parse_node_in`, which shares this reader's node and id table
//! (`tmf_gbx::archive::State`). Fields are recorded per node as named values; `model` turns them
//! into typed controls.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use tmf_gbx::archive::{self as gbx_archive, NodeDump, Slot, State};
use tmf_gbx::gbx::{RefTable, read_header_and_refs};
use tmf_pak::{PackSet, PayloadStream};

use crate::chunks;
use crate::classes;

pub const FACADE: u32 = 0xfaca_de01;
pub const SKIP: u32 = 0x534b_4950;
const MAX_COUNT: u32 = 0x10_0000;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    U32(u32),
    F32(f32),
    Str(String),
    /// Node index (see [`Archive::nodes`] / [`Archive::external`]).
    Node(u32),
    Floats(Vec<f32>),
    Bytes(Vec<u8>),
    List(Vec<Value>),
    Struct(Vec<(&'static str, Value)>),
}

impl Value {
    pub fn as_u32(&self) -> Option<u32> {
        match self {
            Value::U32(v) => Some(*v),
            _ => None,
        }
    }
    pub fn as_f32(&self) -> Option<f32> {
        match self {
            Value::F32(v) => Some(*v),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_node(&self) -> Option<u32> {
        match self {
            Value::Node(n) => Some(*n),
            _ => None,
        }
    }
    pub fn as_floats(&self) -> Option<&[f32]> {
        match self {
            Value::Floats(v) => Some(v),
            _ => None,
        }
    }
    pub fn as_list(&self) -> Option<&[Value]> {
        match self {
            Value::List(v) => Some(v),
            _ => None,
        }
    }
    pub fn field(&self, name: &str) -> Option<&Value> {
        match self {
            Value::Struct(f) => f.iter().rev().find(|(n, _)| *n == name).map(|(_, v)| v),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Node {
    pub index: u32,
    pub class: u32,
    /// Fields in stream order; later chunks may repeat a name (the last one wins).
    pub fields: Vec<(&'static str, Value)>,
    pub chunks: Vec<u32>,
}

impl Node {
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.fields.iter().rev().find(|(n, _)| *n == name).map(|(_, v)| v)
    }
    pub fn u32(&self, name: &str) -> Option<u32> {
        self.get(name).and_then(Value::as_u32)
    }
    pub fn f32(&self, name: &str) -> Option<f32> {
        self.get(name).and_then(Value::as_f32)
    }
    pub fn str(&self, name: &str) -> Option<&str> {
        self.get(name).and_then(Value::as_str)
    }
    pub fn node(&self, name: &str) -> Option<u32> {
        self.get(name).and_then(Value::as_node).filter(|n| *n != u32::MAX)
    }
    pub fn floats(&self, name: &str) -> Option<&[f32]> {
        self.get(name).and_then(Value::as_floats)
    }
}

#[derive(Debug, Clone)]
pub struct Stop {
    pub offset: usize,
    pub message: String,
    /// (node index, class, chunk) from the outermost node inwards.
    pub path: Vec<(u32, u32, u32)>,
    pub next: Vec<u8>,
}

impl std::fmt::Display for Stop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} at {}; path", self.message, self.offset)?;
        for (n, c, ch) in &self.path {
            write!(f, " #{n} {}[{ch:08x}]", classes::name(*c))?;
        }
        write!(f, "; next")?;
        for w in self.next.chunks(4).take(24) {
            write!(f, " ")?;
            for b in w {
                write!(f, "{b:02x}")?;
            }
        }
        Ok(())
    }
}

/// A parsed menu GBX file.
#[derive(Debug, Clone)]
pub struct Archive {
    /// Plain path inside the packs (or below GameData).
    pub path: String,
    pub class: u32,
    pub refs: RefTable,
    pub nodes: BTreeMap<u32, Node>,
    /// External nodes: index -> resolved plain path (or `resource:N`).
    pub external: HashMap<u32, String>,
    pub stop: Option<Stop>,
    pub size: usize,
    pub parsed: usize,
    pub unknown_feedback: Vec<u32>,
    /// Decoded bytes up to the stop (plus a little), for diagnostics.
    pub data: Vec<u8>,
    /// (offset, node index, chunk id) of every chunk read.
    pub trace: Vec<(usize, u32, u32)>,
}

impl Archive {
    pub fn root(&self) -> Option<&Node> {
        self.nodes.get(&0)
    }
    pub fn node(&self, index: u32) -> Option<&Node> {
        self.nodes.get(&index)
    }
    pub fn complete(&self) -> bool {
        self.stop.is_none()
    }
}

type R<T> = Result<T, String>;

pub struct Reader<'s, 'a> {
    s: &'s mut PayloadStream<'a>,
    lib: Option<&'s mut Library<'a>>,
    /// Node table, lookback ids and embedded indices, shared with `tmf_gbx` for delegated nodes.
    st: State,
    /// Resolved plain paths of external nodes.
    paths: HashMap<u32, String>,
    pub nodes: BTreeMap<u32, Node>,
    frames: Vec<(u32, u32, u32)>,
    extra: HashMap<u32, u32>,
    log_feedback: bool,
    unknown_feedback: Vec<u32>,
    /// `DoMobilPtr` table (archive-local mobil indices).
    mobils: HashMap<u32, u32>,
    skip_len: Option<u32>,
    trace: Vec<(usize, u32, u32)>,
}

impl<'s, 'a> Reader<'s, 'a> {
    pub fn err(&self, msg: impl Into<String>) -> String {
        msg.into()
    }

    pub fn offset(&self) -> usize {
        self.s.offset()
    }

    pub fn skip_len(&self) -> Option<u32> {
        self.skip_len
    }

    pub fn u32(&mut self) -> R<u32> {
        self.s.read_u32().map_err(|e| e.to_string())
    }

    pub fn peek(&mut self) -> R<u32> {
        self.s.peek_u32().map_err(|e| e.to_string())
    }

    pub fn f32(&mut self) -> R<f32> {
        Ok(f32::from_bits(self.u32()?))
    }

    pub fn floats(&mut self, n: usize) -> R<Vec<f32>> {
        (0..n).map(|_| self.f32()).collect()
    }

    pub fn bool(&mut self) -> R<u32> {
        let v = self.u32()?;
        match v {
            0 | 1 => Ok(v),
            // Uninitialised memory of a debug build, written as is by Nadeo's tools.
            0xcccc_cccc => Ok(1),
            _ => Err(format!("bool {v}")),
        }
    }

    pub fn count(&mut self) -> R<u32> {
        let n = self.u32()?;
        if n > MAX_COUNT {
            return Err(format!("count {n}"));
        }
        Ok(n)
    }

    pub fn bytes(&mut self, n: usize) -> R<Vec<u8>> {
        let mut v = vec![0u8; n];
        self.s.read(&mut v).map_err(|e| e.to_string())?;
        Ok(v)
    }

    pub fn string(&mut self) -> R<String> {
        let n = self.u32()?;
        if n > 0x10_0000 {
            return Err(format!("string length {n}"));
        }
        let b = self.bytes(n as usize)?;
        Ok(String::from_utf8(b.clone()).unwrap_or_else(|_| b.iter().map(|&c| c as char).collect()))
    }

    pub fn skip(&mut self, n: usize) -> R<()> {
        self.s.skip(n).map_err(|e| e.to_string())
    }

    /// Archive of an id (`CMwId`): lookback string, version word on first use.
    pub fn id(&mut self) -> R<Option<String>> {
        self.st.ids.read(self.s).map(|i| i.into_string()).map_err(|e| e.to_string())
    }

    /// Node reference (`CClassicArchive`); parses a node defined inline here.
    pub fn nodref(&mut self) -> R<u32> {
        let index = self.u32()?;
        self.nodref_from(index)
    }

    /// [`Self::nodref`] with the index word already read.
    pub fn nodref_from(&mut self, index: u32) -> R<u32> {
        if index == u32::MAX {
            return Ok(index);
        }
        if index > self.st.num_nodes {
            return Err(format!("node index {index} > {}", self.st.num_nodes));
        }
        if self.st.slots.contains_key(&index) {
            return Ok(index);
        }
        let class = self.peek()?;
        if !classes::is_class_id(class) {
            return Err(format!("node {index}: {class:08x} is not a class id"));
        }
        self.u32()?;
        self.st.slots.insert(index, Slot::Inline(class));
        self.parse_node(index, class)?;
        Ok(index)
    }

    /// Whether node `index` was defined inline in this archive (not an external reference).
    pub fn is_inline(&self, index: u32) -> bool {
        matches!(self.st.slots.get(&index), Some(Slot::Inline(_)))
    }

    /// Node whose chunk stream follows directly without an index (`ArchiveNod` of a member).
    pub fn embedded(&mut self, class: u32) -> R<u32> {
        let index = self.st.alloc_embedded();
        self.parse_node(index, class)?;
        Ok(index)
    }

    /// Mobil pointer of a `CSceneMobil` with version 1 (archive-local mobil table) or 0.
    pub fn mobil_ptr(&mut self, versioned: bool) -> R<u32> {
        if !versioned {
            return self.internal_mobil();
        }
        let idx = self.u32()?;
        match idx {
            u32::MAX => Ok(u32::MAX),
            0xffff_fffe => self.nodref(),
            _ => {
                if let Some(n) = self.mobils.get(&idx) {
                    return Ok(*n);
                }
                let n = self.internal_mobil()?;
                self.mobils.insert(idx, n);
                Ok(n)
            }
        }
    }

    /// `InternalDoMobilPtr`: a model ref; non-null means an instance of the model whose
    /// `ArchiveOwnDataOld` follows, null means a plain node ref follows.
    fn internal_mobil(&mut self) -> R<u32> {
        let model = self.nodref()?;
        if model == u32::MAX {
            return self.nodref();
        }
        let class = self.model_info(model)?.0;
        let index = self.st.alloc_embedded();
        self.frames.push((index, class, 0));
        self.nodes.insert(
            index,
            Node {
                index,
                class,
                fields: vec![("model", Value::Node(model))],
                chunks: Vec::new(),
            },
        );
        let mut f = vec![("model", Value::Node(model))];
        let r = chunks::own_data_old(self, &mut f, class, model);
        if let Some(n) = self.nodes.get_mut(&index) {
            n.fields = f;
        }
        r?;
        self.frames.pop();
        Ok(index)
    }

    /// Class of an instance model and its anchor containers as (id, class), loading an external
    /// model through the [`Library`].
    pub fn model_info(&mut self, model: u32) -> R<ModelInfo> {
        match self.st.slots.get(&model) {
            Some(Slot::Inline(c)) => {
                let class = *c;
                let mut list = Vec::new();
                anchors(&self.nodes, model, false, &mut list);
                let anchors = list.iter().map(|a| anchor_info(&self.nodes, *a)).collect();
                Ok((class, anchors, false))
            }
            Some(Slot::External) => {
                let p = self.paths.get(&model).cloned().unwrap_or_default();
                let lib = self.lib.as_mut().ok_or_else(|| format!("external model {p} without library"))?;
                let a = lib.load(&p)?;
                // A model read only in part (an unknown plug class deep inside, e.g. the
                // CPlugVisualLines2D of FrameDownload) still gives its root's anchor containers when
                // those were read before the stop; the instance keeps its place in the parent.
                if let Some(s) = &a.stop
                    && a.root().is_none()
                {
                    return Err(format!("external model {p}: {s}"));
                }
                let mut list = Vec::new();
                anchors(&a.nodes, 0, false, &mut list);
                let anchors = list.iter().map(|x| anchor_info(&a.nodes, *x)).collect();
                Ok((a.class, anchors, true))
            }
            None => Err(format!("mobil model {model} unknown")),
        }
    }

    pub fn feedback(&mut self, v: u32) {
        self.s.feedback_u32(v);
    }

    fn apply_class_feedback(&mut self, class: u32) {
        if let Some(&v) = self.extra.get(&class) {
            self.apply_class_feedback_inner(class);
            self.s.feedback_u32(v);
            return;
        }
        self.apply_class_feedback_inner(class);
    }

    fn apply_class_feedback_inner(&mut self, class: u32) {
        let v = self.st.feedback_overrides.get(&class).copied().or_else(|| classes::feedback(class));
        match v {
            Some(0) => {}
            Some(v) => {
                if self.log_feedback {
                    eprintln!(
                        "feedback @{} (cipher {}) {} -> {v:08x}",
                        self.s.offset(),
                        self.s.encrypted_bytes_read(),
                        classes::name(class)
                    );
                }
                self.s.feedback_u32(v)
            }
            None => {
                if !self.unknown_feedback.contains(&class) {
                    self.unknown_feedback.push(class);
                }
            }
        }
    }

    pub fn parse_node(&mut self, index: u32, class: u32) -> R<()> {
        if delegated(class) {
            return self.parse_gbx_node(index, class);
        }
        self.apply_class_feedback(class);
        self.frames.push((index, class, 0));
        self.nodes.insert(
            index,
            Node {
                index,
                class,
                fields: Vec::new(),
                chunks: Vec::new(),
            },
        );
        let mut fields = Vec::new();
        let mut list = Vec::new();
        let r = self.chunk_loop(class, &mut fields, &mut list);
        if let Some(n) = self.nodes.get_mut(&index) {
            n.fields = fields;
            n.chunks = list;
        }
        r?;
        self.frames.pop();
        Ok(())
    }

    /// Node read by `tmf_gbx` (which also reports its feedback); its nodes join this archive.
    fn parse_gbx_node(&mut self, index: u32, class: u32) -> R<()> {
        let p = gbx_archive::parse_node_in(self.s, &mut self.st, index, class);
        if self.log_feedback {
            for (src, v) in &p.feedback {
                eprintln!("feedback (tmf_gbx) {} -> {v:08x}", classes::name(*src & 0xffff_f000));
            }
        }
        for c in p.unknown_feedback {
            if !self.unknown_feedback.contains(&c) {
                self.unknown_feedback.push(c);
            }
        }
        for (i, n) in p.nodes {
            for c in &n.chunks {
                self.trace.push((c.offset, i, c.id));
            }
            self.nodes.insert(i, convert_node(n));
        }
        self.trace.sort_by_key(|t| t.0);
        if let Some(stop) = p.stop {
            self.frames.extend(stop.path.iter().map(|&(n, c, ch)| (n, c, ch.unwrap_or(0))));
            return Err(stop.message);
        }
        Ok(())
    }

    fn chunk_loop(
        &mut self,
        class: u32,
        f: &mut Vec<(&'static str, Value)>,
        list: &mut Vec<u32>,
    ) -> R<()> {
        loop {
            let chunk = self.u32()?;
            if chunk == FACADE {
                return Ok(());
            }
            if let Some(fr) = self.frames.last_mut() {
                fr.2 = chunk;
            }
            list.push(chunk);
            let node = self.frames.last().map(|f| f.0).unwrap_or(0);
            self.trace.push((self.s.offset() - 4, node, chunk));
            let mut skip = None;
            if self.s.offset() + 4 <= self.s.len() && self.peek()? == SKIP {
                self.u32()?;
                skip = Some(self.u32()?);
            }
            self.skip_len = skip;
            let body = self.s.offset();
            match chunks::parse(self, f, class, chunk) {
                Ok(true) => {
                    if let Some(n) = skip
                        && self.s.offset() != body + n as usize
                    {
                        return Err(format!(
                            "chunk {chunk:08x}: parsed {} of {n} bytes",
                            self.s.offset() - body
                        ));
                    }
                }
                Ok(false) => match skip {
                    Some(n) => self.skip(n as usize)?,
                    None => {
                        return Err(format!(
                            "unknown chunk {chunk:08x} in {}",
                            classes::name(class)
                        ));
                    }
                },
                Err(e) => return Err(e),
            }
        }
    }
}

/// Classes read by `tmf_gbx`: plug, function, motion and light classes it has parsers for. The menu
/// classes (controls, scene objects, `CFuncEnum`, `CPlugFontBitmap`) stay here.
fn delegated(class: u32) -> bool {
    matches!(class >> 24, 0x04 | 0x05 | 0x08 | 0x09) && gbx_archive::parses_class(class)
}

/// `tmf_gbx` node → menu node: fields of all chunks in stream order.
fn convert_node(n: NodeDump) -> Node {
    let mut fields = Vec::new();
    let mut chunks = Vec::new();
    for c in n.chunks {
        chunks.push(c.id);
        fields.extend(c.fields.into_iter().map(|f| (f.name, convert_value(f.value))));
    }
    Node { index: n.index, class: n.class_id, fields, chunks }
}

fn convert_value(v: gbx_archive::Value) -> Value {
    use gbx_archive::Value as G;
    match v {
        G::Null => Value::Null,
        G::U32(x) | G::Hex(x) => Value::U32(x),
        G::Bool(b) => Value::U32(b.into()),
        G::F32(x) => Value::F32(x),
        G::Str(x) => Value::Str(x),
        G::Floats(x) => Value::Floats(x),
        G::Node(r) => Value::Node(r.index().unwrap_or(u32::MAX)),
        G::Bytes { preview, .. } | G::Array { preview, .. } => Value::Bytes(preview),
        G::List(l) => Value::List(l.into_iter().map(convert_value).collect()),
        G::Struct(f) => Value::Struct(f.into_iter().map(|f| (f.name, convert_value(f.value))).collect()),
    }
}

/// (class, anchors as (id, class), external).
pub type ModelInfo = (u32, Vec<(Option<String>, u32)>, bool);

fn anchor_info(nodes: &BTreeMap<u32, Node>, a: u32) -> (Option<String>, u32) {
    let n = &nodes[&a];
    (n.str("id").map(str::to_string), n.class)
}

/// `InternalFindAnchorPoints`: containers below `index` whose children are not archived
/// (first bool of 07002005), depth first; nested instances only if `into_instances`.
pub fn anchors(nodes: &BTreeMap<u32, Node>, index: u32, into_instances: bool, out: &mut Vec<u32>) {
    let Some(n) = nodes.get(&index) else { return };
    if !classes::is_kind_of(n.class, classes::CCONTROL_CONTAINER) {
        return;
    }
    if n.u32("anchor") == Some(1) {
        out.push(index);
        return;
    }
    for c in children(nodes, index) {
        let inst = nodes.get(&c).is_some_and(|n| n.get("model").is_some());
        if into_instances || !inst {
            anchors(nodes, c, into_instances, out);
        }
    }
}

/// Archived children of a container node (an instance's come from its model).
pub fn children(nodes: &BTreeMap<u32, Node>, index: u32) -> Vec<u32> {
    let Some(n) = nodes.get(&index) else { return Vec::new() };
    if let Some(m) = n.node("model") {
        return children(nodes, m);
    }
    let mut out = Vec::new();
    if let Some(l) = n.get("childs").and_then(Value::as_list) {
        for c in l {
            if let Some(i) = c.field("node").and_then(Value::as_node)
                && i != u32::MAX
            {
                out.push(i);
            }
        }
    }
    out
}

/// Loads menu archives once and follows external refs (instance models, styles, fonts).
pub struct Library<'p> {
    pub packs: &'p PackSet,
    pub opts: Options,
    cache: HashMap<String, Arc<Archive>>,
    loading: Vec<String>,
}

impl<'p> Library<'p> {
    pub fn new(packs: &'p PackSet, opts: Options) -> Self {
        Self { packs, opts, cache: HashMap::new(), loading: Vec::new() }
    }

    pub fn get(&self, path: &str) -> Option<&Arc<Archive>> {
        self.cache.get(&path.to_ascii_lowercase())
    }

    pub fn loaded(&self) -> impl Iterator<Item = &Arc<Archive>> {
        self.cache.values()
    }

    pub fn load(&mut self, path: &str) -> R<Arc<Archive>> {
        let key = path.to_ascii_lowercase();
        if let Some(a) = self.cache.get(&key) {
            return Ok(a.clone());
        }
        if self.loading.contains(&key) || self.loading.len() > 16 {
            return Err(format!("recursive load of {path}"));
        }
        self.loading.push(key.clone());
        let packs = self.packs;
        let r = read_in(packs, path, Some(self));
        self.loading.pop();
        let a = Arc::new(r?);
        self.cache.insert(key, a.clone());
        Ok(a)
    }
}

/// Options for [`read`].
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Feedback value per class (replaces [`classes::feedback`], for probing).
    pub feedback: HashMap<u32, u32>,
    /// Extra feedback word after a class's own (probing only).
    pub extra_feedback: HashMap<u32, u32>,
    /// Print every feedback value with stream and cipher position (diagnosis).
    pub log_feedback: bool,
    /// Extra feedback word after the root node (probing only).
    pub end_feedback: Option<u32>,
}

/// Reads a menu GBX from the packs or GameData. Problems inside the file end up in
/// [`Archive::stop`].
pub fn read(packs: &PackSet, path: &str, opts: &Options) -> Result<Archive, String> {
    let mut lib = Library::new(packs, opts.clone());
    read_in(packs, path, Some(&mut lib))
}

fn read_in<'p>(packs: &'p PackSet, path: &str, lib: Option<&mut Library<'p>>) -> Result<Archive, String> {
    let opts = lib.as_ref().map(|l| l.opts.clone()).unwrap_or_default();
    let loc = locate(packs, path).ok_or_else(|| format!("not found: {path}"))?;
    match loc {
        tmf_pak::Located::Pak(r) => {
            let stream = packs.open_stream_ref(r).map_err(|e| e.to_string())?;
            Ok(read_stream(stream, path, &opts, lib))
        }
        tmf_pak::Located::Loose(p) => {
            let bytes = std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?;
            read_loose(&bytes, path, &opts, lib)
        }
    }
}

/// [`PackSet::locate`] (which also tries names hashed below `<Zone>\Media\`), plus a retry
/// below `<Zone>\Media\`: files known only by their hashed name resolve relative refs one folder
/// too high (`Menu\ControlStyle\..` for `Menu\Media\ControlStyle\..`).
pub fn locate(packs: &PackSet, path: &str) -> Option<tmf_pak::Located> {
    if let Some(l) = packs.locate(path) {
        return Some(l);
    }
    if path.contains(r"\Media\") {
        return None;
    }
    let (zone, rest) = path.split_once('\\')?;
    packs.locate(&format!(r"{zone}\Media\{rest}"))
}

pub fn read_loose<'a>(
    bytes: &[u8],
    path: &str,
    opts: &Options,
    lib: Option<&mut Library<'a>>,
) -> Result<Archive, String> {
    let (header, _, off) = read_header_and_refs(bytes).map_err(|e| e.to_string())?;
    let plain = if header.body_compressed() {
        let g = tmf_gbx::Gbx::parse(bytes).map_err(|e| e.to_string())?;
        let mut v = bytes[..off].to_vec();
        v.extend_from_slice(&g.body);
        v
    } else {
        bytes.to_vec()
    };
    Ok(read_stream(PayloadStream::decoded(plain), path, opts, lib))
}

pub fn read_stream<'a>(
    mut stream: PayloadStream<'a>,
    path: &str,
    opts: &Options,
    lib: Option<&mut Library<'a>>,
) -> Archive {
    let size = stream.len();
    let mut r = Reader {
        s: &mut stream,
        lib,
        st: State {
            feedback_overrides: opts.feedback.clone(),
            ..State::default()
        },
        paths: HashMap::new(),
        nodes: BTreeMap::new(),
        frames: Vec::new(),
        extra: opts.extra_feedback.clone(),
        log_feedback: opts.log_feedback,
        unknown_feedback: Vec::new(),
        mobils: HashMap::new(),
        skip_len: None,
        trace: Vec::new(),
    };
    let mut stop = None;
    let mut class = 0;
    let mut refs = RefTable::default();
    match read_root_header(&mut r) {
        Ok(c) => {
            class = c;
            if let Ok((_, t, _)) = read_header_and_refs(r.s.produced()) {
                refs = t;
            }
            for e in &refs.refs {
                let p = if e.is_resource() {
                    format!("resource:{}", e.resource_index)
                } else {
                    refs.resolve(path, e)
                        .unwrap_or_else(|| refs.declared_path(e).unwrap_or_default())
                };
                r.st.slots.insert(e.node_index, Slot::External);
                r.paths.insert(e.node_index, p);
            }
            r.st.slots.insert(0, Slot::Inline(c));
            let res = r.parse_node(0, c);
            if let Some(v) = opts.end_feedback {
                r.s.feedback_u32(v);
            }
            match res {
                Ok(()) if r.s.offset() != size => {
                    let msg = format!("root ends at {} of {size}", r.s.offset());
                    stop = Some(make_stop(&mut r, msg))
                }
                Ok(()) => {}
                Err(e) => stop = Some(make_stop(&mut r, e)),
            }
        }
        Err(e) => stop = Some(make_stop(&mut r, e)),
    }
    let parsed = r.s.offset();
    let _ = r.s.ensure((parsed + 256).min(size));
    if r.log_feedback {
        eprintln!("end @{parsed} (cipher {})", r.s.encrypted_bytes_read());
    }
    let data = r.s.produced().to_vec();
    let trace = std::mem::take(&mut r.trace);
    let external = std::mem::take(&mut r.paths);
    let nodes = std::mem::take(&mut r.nodes);
    let unknown_feedback = std::mem::take(&mut r.unknown_feedback);
    Archive {
        path: path.to_string(),
        class,
        refs,
        nodes,
        external,
        stop,
        size,
        parsed,
        unknown_feedback,
        data,
        trace,
    }
}

fn make_stop(r: &mut Reader, message: String) -> Stop {
    let offset = r.s.offset();
    let want = (offset + 96).min(r.s.len());
    let _ = r.s.ensure(want);
    let p = r.s.produced();
    let next = p[offset.min(p.len())..want.min(p.len())].to_vec();
    Stop {
        offset,
        message,
        path: r.frames.clone(),
        next,
    }
}

fn read_root_header(r: &mut Reader) -> R<u32> {
    let magic = r.bytes(3)?;
    if magic != b"GBX" {
        return Err("not a GBX file".into());
    }
    let v = r.bytes(2)?;
    let version = u16::from_le_bytes([v[0], v[1]]);
    r.skip(4)?;
    let class = r.u32()?;
    let header_size = r.u32()?;
    r.skip(header_size as usize)?;
    let num_nodes = r.u32()?;
    let ext = r.u32()?;
    if num_nodes > MAX_COUNT || ext > MAX_COUNT {
        return Err("reference table".into());
    }
    r.st.num_nodes = num_nodes;
    if ext > 0 {
        r.u32()?;
        skip_folders(r, 0)?;
        for _ in 0..ext {
            let flags = r.u32()?;
            if flags & 4 != 0 {
                r.u32()?;
            } else {
                r.string()?;
            }
            r.u32()?;
            if version >= 5 {
                r.u32()?;
            }
            if flags & 4 == 0 {
                r.u32()?;
            }
        }
    }
    Ok(class)
}

fn skip_folders(r: &mut Reader, depth: u32) -> R<()> {
    if depth > 32 {
        return Err("folders nested too deep".into());
    }
    let n = r.count()?;
    for _ in 0..n {
        r.string()?;
        skip_folders(r, depth + 1)?;
    }
    Ok(())
}
