//! Lookback strings (MwId) with an inspectable table, plus file references.
//!
//! `tmf_replay::gbx` has the same encoding; the editor needs the table contents to decide whether a
//! preserved raw tail (MediaTracker) still matches the strings written before it.

use tmf_replay::gbx::{Id, Reader, Writer};

use crate::{Error, Result};

/// Lookback table. An entry is a string plus its kind: new strings flagged with bit 30 are ids
/// (`Stadium`, block names), bit 31 marks plain strings (map uid, player logins). The game keeps
/// both kinds apart, so the same text can be in the table twice.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IdTable {
    pub started: bool,
    pub entries: Vec<(String, bool)>,
}

impl IdTable {
    /// Returns the id and whether its table entry is a plain string.
    pub fn read(&mut self, c: &mut Reader<'_>) -> Result<(Id, bool)> {
        if !self.started {
            let v = c.u32()?;
            if v != 3 {
                return Err(Error::Format(format!("lookback version {v} instead of 3")));
            }
            self.started = true;
        }
        let v = c.u32()?;
        if v == 0xFFFF_FFFF {
            return Ok((Id::Empty, false));
        }
        if v & 0xC000_0000 == 0 {
            return Ok((Id::Number(v), false));
        }
        let index = v & 0x3FFF_FFFF;
        if index == 0 {
            let s = c.string()?;
            let plain = v & 0x8000_0000 != 0;
            self.entries.push((s.clone(), plain));
            return Ok((Id::Name(s), plain));
        }
        self.entries
            .get(index as usize - 1)
            .map(|(s, p)| (Id::Name(s.clone()), *p))
            .ok_or_else(|| Error::Format(format!("lookback index {index} unknown")))
    }

    pub fn read_id(&mut self, c: &mut Reader<'_>) -> Result<Id> {
        Ok(self.read(c)?.0)
    }

    pub fn write(&mut self, w: &mut Writer, id: &Id, plain: bool) {
        if !self.started {
            w.u32(3);
            self.started = true;
        }
        match id {
            Id::Empty => w.u32(0xFFFF_FFFF),
            Id::Number(n) => w.u32(*n),
            Id::Name(s) => {
                if let Some(i) = self.entries.iter().position(|(n, p)| n == s && *p == plain) {
                    w.u32(0x4000_0000 | (i as u32 + 1));
                } else {
                    w.u32(if plain { 0x8000_0000 } else { 0x4000_0000 });
                    w.string(s);
                    self.entries.push((s.clone(), plain));
                }
            }
        }
    }
}

/// `(id, collection, author)` triple (map, decoration, vehicle, block model).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ident {
    pub id: Id,
    pub collection: Id,
    pub author: Id,
    /// Per field: stored as plain string instead of id (see [`IdTable`]).
    pub plain: [bool; 3],
}

impl Ident {
    pub fn named(id: &str, collection: &str, author: &str) -> Self {
        let n = |s: &str| if s.is_empty() { Id::Empty } else { Id::Name(s.to_string()) };
        Ident { id: n(id), collection: n(collection), author: n(author), plain: [false; 3] }
    }
    pub fn read(t: &mut IdTable, c: &mut Reader<'_>) -> Result<Self> {
        let (id, p0) = t.read(c)?;
        let (collection, p1) = t.read(c)?;
        let (author, p2) = t.read(c)?;
        Ok(Ident { id, collection, author, plain: [p0, p1, p2] })
    }
    pub fn write(&self, t: &mut IdTable, w: &mut Writer) {
        t.write(w, &self.id, self.plain[0]);
        t.write(w, &self.collection, self.plain[1]);
        t.write(w, &self.author, self.plain[2]);
    }
}

/// Collection ids stored as numbers in some files.
pub fn collection_name(id: &Id) -> String {
    match id {
        Id::Name(s) => s.clone(),
        Id::Number(26) => "Stadium".into(),
        Id::Number(n) => format!("#{n}"),
        Id::Empty => String::new(),
    }
}

/// `CSystemPackDesc` reference stored inline (custom music, mod pack, block skins).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct FileRef {
    pub version: u8,
    pub checksum: Option<[u8; 32]>,
    pub path: String,
    pub locator: Option<String>,
}

impl FileRef {
    pub fn read(c: &mut Reader<'_>) -> Result<Self> {
        let version = c.u8()?;
        let checksum = if version >= 3 { Some(c.take(32)?.try_into().unwrap()) } else { None };
        let path = c.string()?;
        let locator = if (!path.is_empty() && version >= 1) || version >= 3 { Some(c.string()?) } else { None };
        Ok(FileRef { version, checksum, path, locator })
    }
    pub fn write(&self, w: &mut Writer) {
        w.u8(self.version);
        if self.version >= 3 {
            w.bytes(&self.checksum.unwrap_or([0; 32]));
        }
        w.string(&self.path);
        if (!self.path.is_empty() && self.version >= 1) || self.version >= 3 {
            w.string(self.locator.as_deref().unwrap_or(""));
        }
    }
}
