//! JSON view of an [`Archive`]: inline nodes are nested where they are referenced, external
//! references show their declared path.

use std::collections::HashSet;
use std::fmt::Write as _;

use super::value::{hex_bytes, json_f32, json_str};
use super::{Archive, Field, NodeDump, NodeRef, Value, classes};

pub fn to_json(a: &Archive) -> String {
    let mut out = String::new();
    let mut w = Json {
        a,
        out: &mut out,
        printed: HashSet::new(),
    };
    w.archive();
    out
}

struct Json<'a, 'o> {
    a: &'a Archive,
    out: &'o mut String,
    printed: HashSet<u32>,
}

impl Json<'_, '_> {
    fn indent(&mut self, d: usize) {
        self.out.push('\n');
        for _ in 0..d {
            self.out.push_str("  ");
        }
    }

    fn key(&mut self, d: usize, k: &str, first: &mut bool) {
        if !*first {
            self.out.push(',');
        }
        *first = false;
        self.indent(d);
        json_str(self.out, k);
        self.out.push_str(": ");
    }

    fn archive(&mut self) {
        let a = self.a;
        let mut first = true;
        self.out.push('{');
        self.key(1, "class", &mut first);
        json_str(self.out, &classes::label(a.class_id()));
        self.key(1, "class_id", &mut first);
        json_str(self.out, &format!("{:08x}", a.class_id()));
        self.key(1, "size", &mut first);
        let _ = write!(self.out, "{}", a.size);
        self.key(1, "parsed", &mut first);
        let _ = write!(self.out, "{}", a.parsed);
        self.key(1, "complete", &mut first);
        let _ = write!(self.out, "{}", a.complete);
        self.key(1, "encrypted", &mut first);
        let _ = write!(self.out, "{}", a.encrypted);
        self.key(1, "feedback_values", &mut first);
        let _ = write!(self.out, "{}", a.feedback_count);
        if !a.unknown_feedback.is_empty() {
            self.key(1, "unknown_feedback_classes", &mut first);
            let v: Vec<String> = a.unknown_feedback.iter().map(|c| classes::label(*c)).collect();
            json_str(self.out, &v.join(", "));
        }
        if !a.skipped_chunks.is_empty() {
            self.key(1, "skipped_unknown_chunks", &mut first);
            let v: Vec<String> = a
                .skipped_chunks
                .iter()
                .map(|(c, k)| format!("{}:{k:08x}", classes::label(*c)))
                .collect();
            json_str(self.out, &v.join(", "));
        }
        self.key(1, "references", &mut first);
        self.out.push('[');
        for (i, r) in a.refs.refs.iter().enumerate() {
            if i > 0 {
                self.out.push(',');
            }
            self.indent(2);
            let _ = write!(self.out, "{{\"node\": {}, ", r.node_index);
            if r.is_resource() {
                let _ = write!(self.out, "\"resource\": {}}}", r.resource_index);
            } else {
                self.out.push_str("\"path\": ");
                json_str(self.out, &a.refs.declared_path(r).unwrap_or_default());
                self.out.push('}');
            }
        }
        self.out.push(']');
        if let Some(s) = &a.stop {
            self.key(1, "stop", &mut first);
            let mut f2 = true;
            self.out.push('{');
            self.key(2, "offset", &mut f2);
            let _ = write!(self.out, "{}", s.offset);
            self.key(2, "message", &mut f2);
            json_str(self.out, &s.message);
            self.key(2, "path", &mut f2);
            let p: Vec<String> = s
                .path
                .iter()
                .map(|(i, c, k)| match k {
                    Some(k) => format!("#{i} {} chunk {k:08x}", classes::label(*c)),
                    None => format!("#{i} {}", classes::label(*c)),
                })
                .collect();
            json_str(self.out, &p.join(" > "));
            self.key(2, "next_bytes", &mut f2);
            json_str(self.out, &hex_bytes(&s.next_bytes));
            self.indent(1);
            self.out.push('}');
        }
        if a.root().is_some() {
            self.key(1, "root", &mut first);
            self.node(0, 1);
        }
        // Nodes not reached from the root: those whose reference was being read at a stop.
        let rest: Vec<u32> = a.nodes.keys().copied().filter(|i| !self.printed.contains(i)).collect();
        if !rest.is_empty() {
            self.key(1, "unattached_nodes", &mut first);
            self.out.push('[');
            for (k, i) in rest.into_iter().enumerate() {
                if k > 0 {
                    self.out.push(',');
                }
                self.indent(2);
                self.node(i, 2);
            }
            self.out.push(']');
        }
        self.out.push_str("\n}\n");
    }

    fn node(&mut self, index: u32, d: usize) {
        let Some(n) = self.a.nodes.get(&index) else {
            self.out.push_str("null");
            return;
        };
        self.printed.insert(index);
        let n: &NodeDump = n;
        let mut first = true;
        self.out.push('{');
        self.key(d + 1, "node", &mut first);
        let _ = write!(self.out, "{index}");
        self.key(d + 1, "class", &mut first);
        json_str(self.out, &classes::label(n.class_id));
        self.key(d + 1, "chunks", &mut first);
        self.out.push('[');
        for (i, c) in n.chunks.iter().enumerate() {
            if i > 0 {
                self.out.push(',');
            }
            self.indent(d + 2);
            let mut f2 = true;
            self.out.push('{');
            self.key(d + 3, "id", &mut f2);
            json_str(self.out, &format!("{:08x}", c.id));
            self.key(d + 3, "offset", &mut f2);
            let _ = write!(self.out, "{}", c.offset);
            if let Some(s) = c.skippable {
                self.key(d + 3, "skip", &mut f2);
                let _ = write!(self.out, "{s}");
            }
            if !c.ok {
                self.key(d + 3, "incomplete", &mut f2);
                self.out.push_str("true");
            }
            if !c.fields.is_empty() {
                self.key(d + 3, "fields", &mut f2);
                self.fields(&c.fields, d + 3);
            }
            self.indent(d + 2);
            self.out.push('}');
        }
        self.out.push(']');
        self.indent(d);
        self.out.push('}');
    }

    fn fields(&mut self, fields: &[Field], d: usize) {
        let mut first = true;
        let mut seen: Vec<&str> = Vec::new();
        self.out.push('{');
        for fl in fields {
            let dup = seen.iter().filter(|s| **s == fl.name).count();
            seen.push(fl.name);
            let name = if dup == 0 {
                fl.name.to_string()
            } else {
                format!("{}#{}", fl.name, dup + 1)
            };
            self.key(d + 1, &name, &mut first);
            self.value(&fl.value, d + 1);
        }
        self.indent(d);
        self.out.push('}');
    }

    fn value(&mut self, v: &Value, d: usize) {
        match v {
            Value::Null => self.out.push_str("null"),
            Value::U32(x) => {
                let _ = write!(self.out, "{x}");
            }
            Value::Hex(x) => json_str(self.out, &format!("0x{x:08x}")),
            Value::F32(x) => json_f32(self.out, *x),
            Value::Bool(b) => {
                let _ = write!(self.out, "{b}");
            }
            Value::Str(s) => json_str(self.out, s),
            Value::Floats(xs) => {
                self.out.push('[');
                for (i, x) in xs.iter().enumerate() {
                    if i > 0 {
                        self.out.push_str(", ");
                    }
                    json_f32(self.out, *x);
                }
                self.out.push(']');
            }
            Value::Node(r) => self.node_ref(*r, d),
            Value::Bytes { len, preview } => {
                let _ = write!(self.out, "{{\"bytes\": {len}, \"head\": ");
                json_str(self.out, &hex_bytes(preview));
                self.out.push('}');
            }
            Value::Array {
                count,
                stride,
                preview,
            } => {
                let _ = write!(
                    self.out,
                    "{{\"count\": {count}, \"stride\": {stride}, \"head\": "
                );
                json_str(self.out, &hex_bytes(preview));
                self.out.push('}');
            }
            Value::List(items) => {
                self.out.push('[');
                for (i, it) in items.iter().enumerate() {
                    if i > 0 {
                        self.out.push(',');
                    }
                    self.indent(d + 1);
                    self.value(it, d + 1);
                }
                if !items.is_empty() {
                    self.indent(d);
                }
                self.out.push(']');
            }
            Value::Struct(fields) => self.fields(fields, d),
        }
    }

    fn node_ref(&mut self, r: NodeRef, d: usize) {
        match r {
            NodeRef::Null => self.out.push_str("null"),
            NodeRef::Deferred => json_str(self.out, "deferred"),
            NodeRef::External(i) => {
                let _ = write!(self.out, "{{\"external\": {i}, \"path\": ");
                json_str(self.out, &self.a.external_path(i).unwrap_or_default());
                self.out.push('}');
            }
            NodeRef::Inline(i) | NodeRef::Embedded(i) if !self.printed.contains(&i) => {
                self.node(i, d)
            }
            NodeRef::Inline(i) | NodeRef::Embedded(i) | NodeRef::Backref(i) => {
                let _ = write!(self.out, "{{\"ref\": {i}}}");
            }
            NodeRef::Forward(i) => {
                let _ = write!(self.out, "{{\"forward\": {i}}}");
            }
        }
    }
}
