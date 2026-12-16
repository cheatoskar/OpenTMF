//! Plain names for hashed pak files.
//!
//! Many files are stored in the pak only under an MD5 name. External references in GBX files are
//! given relative to the *plain path* of the referring file, though. The catalog determines the
//! plain paths by walking the reference tables starting from all files with plain names
//! (breadth-first search). It reads only the header and reference table of each file.

use std::collections::{HashMap, VecDeque};

use tmf_pak::{FileRef, PackSet};

use crate::feedback::decode_prefix;
use crate::gbx::read_header_and_refs;

/// Whether a file name is a pak hash (2 characters length + 32 characters MD5, upper-case hex).
pub fn is_hashed_name(name: &str) -> bool {
    name.len() == 34
        && name
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b))
}

/// Mapping pak file -> plain path.
#[derive(Debug, Default, Clone)]
pub struct PathCatalog {
    plain: HashMap<FileRef, String>,
}

impl PathCatalog {
    /// Builds the catalog over all paks.
    pub fn build(set: &PackSet) -> Self {
        let mut plain: HashMap<FileRef, String> = HashMap::new();
        let mut queue: VecDeque<FileRef> = VecDeque::new();
        for (pi, pack) in set.packs().iter().enumerate() {
            for (fi, f) in pack.files.iter().enumerate() {
                if !is_hashed_name(&f.name) {
                    let r = FileRef {
                        pack: pi,
                        index: fi,
                    };
                    plain.insert(r, f.path.clone());
                    queue.push_back(r);
                }
            }
        }
        while let Some(r) = queue.pop_front() {
            let source = plain[&r].clone();
            let Ok(stream) = set.open_stream_ref(r) else {
                continue;
            };
            let Ok(prefix) = decode_prefix(stream) else {
                continue;
            };
            let Ok((_, refs, _)) = read_header_and_refs(&prefix) else {
                continue;
            };
            for ext in &refs.refs {
                let Some(target) = refs.resolve(&source, ext) else {
                    continue;
                };
                let found = set.packs()[r.pack]
                    .find(&target)
                    .map(|index| FileRef {
                        pack: r.pack,
                        index,
                    })
                    .or_else(|| set.resolve(&target));
                if let Some(t) = found
                    && !plain.contains_key(&t)
                {
                    plain.insert(t, target);
                    queue.push_back(t);
                }
            }
        }
        Self { plain }
    }

    /// Plain path of a file, if known.
    pub fn plain_path(&self, r: FileRef) -> Option<&str> {
        self.plain.get(&r).map(String::as_str)
    }

    /// Number of known plain paths.
    pub fn len(&self) -> usize {
        self.plain.len()
    }

    pub fn is_empty(&self) -> bool {
        self.plain.is_empty()
    }
}
