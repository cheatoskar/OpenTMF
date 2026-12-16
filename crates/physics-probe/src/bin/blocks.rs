//! `blocks <replay-or-challenge>`: dump the block list (chunk 0x0304301F).
//!
//! Heuristic: the lookback table is seeded from new strings before the chunk; skin and
//! waypoint nodes are skipped up to their 0xFACADE01.

use std::collections::BTreeMap;

use tmf_gbx::Gbx;

const FACADE: u32 = 0xFACA_DE01;

struct R<'a> {
    b: &'a [u8],
    p: usize,
    table: Vec<String>,
    seen: std::collections::HashSet<i32>,
}

impl R<'_> {
    fn u8(&mut self) -> Option<u8> {
        let v = *self.b.get(self.p)?;
        self.p += 1;
        Some(v)
    }
    fn u32(&mut self) -> Option<u32> {
        let s = self.b.get(self.p..self.p + 4)?;
        self.p += 4;
        Some(u32::from_le_bytes(s.try_into().ok()?))
    }
    fn string(&mut self) -> Option<String> {
        let n = self.u32()? as usize;
        if n > 1 << 20 {
            return None;
        }
        let s = self.b.get(self.p..self.p + n)?;
        self.p += n;
        Some(String::from_utf8_lossy(s).into_owned())
    }
    fn id(&mut self) -> Option<String> {
        let v = self.u32()?;
        if v == 0xFFFF_FFFF {
            return Some(String::new());
        }
        if v & 0xC000_0000 != 0 {
            let idx = v & 0x3FFF_FFFF;
            if idx == 0 {
                let s = self.string()?;
                self.table.push(s.clone());
                return Some(s);
            }
            return Some(self.table.get(idx as usize - 1).cloned().unwrap_or_else(|| format!("<lookback {idx}>")));
        }
        Some(format!("#{v}"))
    }
    fn skip_node(&mut self) -> Option<()> {
        let idx = self.u32()? as i32;
        if idx == -1 {
            return Some(());
        }
        if !self.seen.insert(idx) {
            return Some(());
        }
        let class = self.u32()?;
        let start = self.p;
        while self.u32()? != FACADE {
            self.p -= 3;
        }
        // New lookback strings inside the skipped node still extend the shared table.
        let body = &self.b[start..self.p - 4];
        let mut i = 0;
        while i + 8 <= body.len() {
            let v = u32::from_le_bytes(body[i..i + 4].try_into().ok()?);
            let n = u32::from_le_bytes(body[i + 4..i + 8].try_into().ok()?) as usize;
            if v == 0x4000_0000 && (1..200).contains(&n) && i + 8 + n <= body.len() {
                self.table.push(String::from_utf8_lossy(&body[i + 8..i + 8 + n]).into_owned());
                i += 8 + n;
            } else {
                i += 1;
            }
        }
        if std::env::var_os("BLOCKS_DEBUG").is_some() {
            println!("    node {class:#010x}: {} bytes, table {}", body.len(), self.table.len());
        }
        Some(())
    }
}

fn main() {
    let path = std::env::args().nth(1).expect("Usage: blocks <file>");
    let bytes = std::fs::read(&path).expect("read");
    let outer = Gbx::parse(&bytes).expect("GBX");
    let challenge = if outer.header.class_id == 0x0304_3000 || outer.header.class_id == 0x2400_3000 {
        outer.body.clone()
    } else {
        let at = outer.body.windows(5).position(|w| w == b"GBX\x06\x00").expect("no embedded track");
        Gbx::parse(&outer.body[at..]).expect("track").body
    };
    let b = &challenge[..];
    let pat = 0x0304_301Fu32.to_le_bytes();
    let at = b.windows(4).position(|w| w == pat).expect("chunk 0x0304301F missing");
    let mut table = Vec::new();
    let mut i = 0;
    while i + 8 <= at {
        let v = u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        if v == 0x4000_0000 || v == 0x8000_0000 {
            let n = u32::from_le_bytes(b[i + 4..i + 8].try_into().unwrap()) as usize;
            if (1..200).contains(&n) && i + 8 + n <= at && b[i + 8..i + 8 + n].iter().all(|c| (0x20..0x7f).contains(c)) {
                table.push(String::from_utf8_lossy(&b[i + 8..i + 8 + n]).into_owned());
                i += 8 + n;
                continue;
            }
        }
        i += 1;
    }
    println!("Lookback preset: {table:?}");
    let mut r = R { b, p: at + 4, table, seen: Default::default() };
    let uid = r.id().unwrap();
    let coll = r.id().unwrap();
    let author = r.id().unwrap();
    let name = r.string().unwrap();
    let deco = [r.id().unwrap(), r.id().unwrap(), r.id().unwrap()];
    let size = [r.u32().unwrap(), r.u32().unwrap(), r.u32().unwrap()];
    let need_unlock = r.u32().unwrap();
    let version = r.u32().unwrap();
    let n = r.u32().unwrap();
    println!("UID {uid}, collection {coll}, author {author}, name {name:?}, decoration {deco:?}");
    println!("Size {size:?}, needUnlock {need_unlock}, chunk version {version}, {n} blocks");
    let mut counts: BTreeMap<String, (usize, usize, usize)> = BTreeMap::new();
    let mut listed = 0;
    let mut k = 0;
    while k < n {
        let Some(bname) = r.id() else {
            println!("Abort at block {k}: end of data");
            break;
        };
        let dir = r.u8().unwrap();
        let (x, y, z) = (r.u8().unwrap(), r.u8().unwrap(), r.u8().unwrap());
        let flags = r.u32().unwrap();
        if flags == 0xFFFF_FFFF {
            if listed < 4000 {
                println!("  [frei] {bname} dir {dir} ({x},{y},{z})");
                listed += 1;
            }
            continue;
        }
        let e = counts.entry(bname.clone()).or_default();
        e.0 += 1;
        if flags & 0x8000 != 0 {
            e.1 += 1;
            let _ = r.id();
            r.skip_node();
        }
        if flags & 0x10_0000 != 0 {
            e.2 += 1;
            r.skip_node();
        }
        if listed < 4000 {
            println!("  {k:>4} {bname} dir {dir} ({x},{y},{z}) flags {flags:#x}");
            listed += 1;
        }
        k += 1;
    }
    println!("End at byte {} of {}", r.p, b.len());
    println!("Distinct names: {}", counts.len());
    for (name, (c, skin, wp)) in &counts {
        println!("  {name}: {c}x (skin {skin}, waypoint parameter {wp})");
    }
}
