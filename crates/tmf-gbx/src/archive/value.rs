//! Parsed values and a JSON printer for them.

use std::fmt::Write as _;

/// A named value read from a chunk.
#[derive(Debug, Clone)]
pub struct Field {
    pub name: &'static str,
    pub value: Value,
}

impl Field {
    pub fn new(name: &'static str, value: Value) -> Self {
        Self { name, value }
    }
}

/// Target of a node reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeRef {
    Null,
    /// `0xfffffffe`.
    Deferred,
    /// External node (reference table).
    External(u32),
    /// Node defined right here (parsed, see `Archive::nodes`).
    Inline(u32),
    /// Node defined earlier in the stream.
    Backref(u32),
    /// Embedded node without index.
    Embedded(u32),
    /// Index of a node that is not defined at this place.
    Forward(u32),
}

impl NodeRef {
    pub fn index(&self) -> Option<u32> {
        match *self {
            NodeRef::External(i)
            | NodeRef::Inline(i)
            | NodeRef::Backref(i)
            | NodeRef::Embedded(i)
            | NodeRef::Forward(i) => Some(i),
            NodeRef::Null | NodeRef::Deferred => None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Value {
    Null,
    U32(u32),
    Hex(u32),
    F32(f32),
    Bool(bool),
    Str(String),
    Floats(Vec<f32>),
    Node(NodeRef),
    /// Skipped bytes with a short preview.
    Bytes { len: usize, preview: Vec<u8> },
    /// Skipped `count` records of `stride` bytes.
    Array { count: u32, stride: usize, preview: Vec<u8> },
    List(Vec<Value>),
    Struct(Vec<Field>),
}

impl Value {
    pub fn as_u32(&self) -> Option<u32> {
        match *self {
            Value::U32(v) | Value::Hex(v) => Some(v),
            Value::Bool(b) => Some(b.into()),
            _ => None,
        }
    }
    pub fn as_f32(&self) -> Option<f32> {
        match *self {
            Value::F32(v) => Some(v),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_floats(&self) -> Option<&[f32]> {
        match self {
            Value::Floats(v) => Some(v),
            _ => None,
        }
    }
    pub fn as_node(&self) -> Option<NodeRef> {
        match *self {
            Value::Node(n) => Some(n),
            _ => None,
        }
    }
    pub fn as_list(&self) -> Option<&[Value]> {
        match self {
            Value::List(v) => Some(v),
            _ => None,
        }
    }
    pub fn as_struct(&self) -> Option<&[Field]> {
        match self {
            Value::Struct(v) => Some(v),
            _ => None,
        }
    }
}

/// One chunk of a node.
#[derive(Debug, Clone)]
pub struct ChunkDump {
    pub id: u32,
    /// Offset of the chunk id in the decoded file.
    pub offset: usize,
    /// Size of the `SKIP` block, if the chunk had one.
    pub skippable: Option<u32>,
    pub fields: Vec<Field>,
    /// `false` if parsing stopped inside this chunk.
    pub ok: bool,
}

impl ChunkDump {
    pub fn field(&self, name: &str) -> Option<&Value> {
        find(&self.fields, name)
    }
}

pub(crate) fn find<'a>(fields: &'a [Field], name: &str) -> Option<&'a Value> {
    fields.iter().find(|f| f.name == name).map(|f| &f.value)
}

/// A parsed node.
#[derive(Debug, Clone)]
pub struct NodeDump {
    pub index: u32,
    pub class_id: u32,
    pub chunks: Vec<ChunkDump>,
}

impl NodeDump {
    pub fn chunk(&self, id: u32) -> Option<&ChunkDump> {
        self.chunks.iter().find(|c| c.id == id)
    }
    /// First field with this name in any chunk.
    pub fn field(&self, name: &str) -> Option<&Value> {
        self.chunks.iter().find_map(|c| c.field(name))
    }
}

pub(crate) fn json_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

pub(crate) fn json_f32(out: &mut String, v: f32) {
    if v.is_finite() {
        let _ = write!(out, "{v}");
    } else {
        json_str(out, &format!("{v}"));
    }
}

pub(crate) fn hex_bytes(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
