//! The bytes of the own blocks inside a track, little-endian:
//!
//! ```text
//! "opentmf-blocks"  u16 version (1)
//! u16 models:  u8 kind (0 = GLB, 1 = a block of the game by its name, see `GameBlock`, 2 = one with openings, see `cut::Cut`, 3 = `cube::Cube`,
//!              4 = one with tunnels, 5 = the walls of a tunnel, see `tunnel::Bore`)  text name  text credit  u32 length  u32 packed length, deflated bytes
//! u32 pieces:  u16 model  3 f32 foot  4 f32 rotation (x y z w)  f32 scale  u8 ground
//! ```
//! A text is a u16 length and UTF-8. Ground: a surface of the physics, 254 = by the names of the materials, 255 = none.
//! Every model is deflated on its own, so that moving a piece packs none again.

use std::io::{Read, Write};
use std::sync::Arc;

use glam::{Quat, Vec3};

use super::*;
use crate::credit::Credit;

pub const MAGIC: &[u8] = b"opentmf-blocks";
const VERSION: u16 = 1;
/// Leaves room for the track itself below what a server takes (`tmf_mp::admin::MAX_UPLOAD`).
pub const MAX_BYTES: usize = 24 << 20;
/// Of all models of a track, unpacked.
const MAX_UNPACKED: usize = 96 << 20;
const MAX_TEXT: usize = 1200;
const GLB: u8 = 0;
const BLOCK: u8 = 1;
const CUT: u8 = 2;
const CUBE: u8 = 3;
/// Older versions know neither and say that the track is newer.
const BORED: u8 = 4;
const TUNNEL: u8 = 5;
const NAMED: u8 = 254;
const NONE: u8 = 255;

pub(super) fn deflate(data: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::new(6));
    // Writing into memory does not fail.
    let _ = e.write_all(data);
    e.finish().unwrap_or_default()
}

fn byte(m: &ModelFile) -> u8 {
    match m.kind() {
        Kind::Model => GLB,
        Kind::Block(_) => BLOCK,
        Kind::Cut(c) if c.ways.is_empty() => CUT,
        Kind::Cut(_) => BORED,
        Kind::Cube(_) => CUBE,
        Kind::Tunnel(_) => TUNNEL,
    }
}

/// Every block a tunnel goes through is a model of its own, so those count apart.
fn check_models(p: &Pieces) -> Result<(), Refusal> {
    let cuts: Vec<usize> = p.models.iter().map(|m| m.cuts()).collect();
    if cuts.iter().filter(|c| **c == 0).count() > MAX_MODELS {
        return Err(Refusal::with(TOO_MANY_MODELS, MAX_MODELS));
    }
    if cuts.iter().sum::<usize>() > MAX_CUTS {
        return Err(Refusal::with(TOO_MANY_OPENINGS, MAX_CUTS));
    }
    let bored = p.models.iter().filter_map(|m| m.bore()).flat_map(|b| b.blocks).map(|b| b.0);
    let blocks: std::collections::HashSet<GameBlock> = p.models.iter().filter_map(|m| m.block()).chain(bored).collect();
    if blocks.len() > MAX_GAME_BLOCKS { Err(Refusal::with(TOO_MANY_BLOCKS, MAX_GAME_BLOCKS)) } else { Ok(()) }
}

/// `Ok(None)` without own blocks: such a track carries no chunk at all.
pub fn write(p: &Pieces) -> Result<Option<Vec<u8>>, Refusal> {
    let p = p.used();
    if p.is_empty() {
        return Ok(None);
    }
    if p.list.len() > MAX_PIECES {
        return Err(Refusal::with(TOO_MANY_PIECES, MAX_PIECES));
    }
    check_models(&p)?;
    let mut out = MAGIC.to_vec();
    out.extend(VERSION.to_le_bytes());
    out.extend((p.models.len() as u16).to_le_bytes());
    for m in &p.models {
        out.push(byte(m));
        for t in [m.name.as_str(), m.credit.as_deref().unwrap_or("")] {
            out.extend((t.len() as u16).to_le_bytes());
            out.extend(t.as_bytes());
        }
        out.extend((m.glb.len() as u32).to_le_bytes());
        out.extend((m.packed.len() as u32).to_le_bytes());
        out.extend(&m.packed);
    }
    out.extend((p.list.len() as u32).to_le_bytes());
    for i in &p.list {
        out.extend((i.model as u16).to_le_bytes());
        let (v, q) = (i.pose.position.to_array(), i.pose.rotation.to_array());
        v.iter().chain(&q).chain([&i.pose.scale]).for_each(|f| out.extend(f.to_le_bytes()));
        out.push(match i.ground {
            Ground::All(s) => s.0,
            Ground::Named => NAMED,
            Ground::Scenery => NONE,
        });
    }
    let unpacked: usize = p.models.iter().map(|m| m.glb.len()).sum();
    if out.len() > MAX_BYTES || unpacked > MAX_UNPACKED {
        return Err(Refusal::with(TOO_MANY_BYTES, MAX_BYTES >> 20));
    }
    Ok(Some(out))
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Refusal> {
        let (a, b) = self.0.split_at_checked(n).ok_or(Refusal::with(DAMAGED, "cut off"))?;
        self.0 = b;
        Ok(a)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Refusal> {
        self.take(N).map(|b| std::array::from_fn(|i| b[i]))
    }

    fn u16(&mut self) -> Result<usize, Refusal> {
        self.array().map(|b| usize::from(u16::from_le_bytes(b)))
    }

    fn u32(&mut self) -> Result<usize, Refusal> {
        self.array().map(|b| u32::from_le_bytes(b) as usize)
    }

    fn floats<const N: usize>(&mut self) -> Result<[f32; N], Refusal> {
        let mut out = [0.0; N];
        for f in &mut out {
            *f = f32::from_le_bytes(self.array()?);
        }
        Ok(out)
    }

    fn text(&mut self) -> Result<String, Refusal> {
        let n = self.u16()?;
        let raw = self.take(n)?;
        if n > MAX_TEXT {
            return Err(Refusal::with(DAMAGED, "text too long"));
        }
        std::str::from_utf8(raw).map(|t| value_text(t, 300)).map_err(|_| Refusal::with(DAMAGED, "text"))
    }
}

pub fn read(data: &[u8]) -> Result<Pieces, Refusal> {
    let damaged = |what: &str| Refusal::with(DAMAGED, what);
    let mut r = Reader(data.strip_prefix(MAGIC).ok_or_else(|| damaged("start"))?);
    if data.len() > MAX_BYTES {
        return Err(Refusal::with(TOO_MANY_BYTES, MAX_BYTES >> 20));
    }
    match r.u16()? as u16 {
        VERSION => {}
        v if v > VERSION => return Err(Refusal::new(NEWER)),
        _ => return Err(damaged("version")),
    }
    let mut out = Pieces::default();
    let count = r.u16()?;
    if count > MAX_MODELS + MAX_CUTS {
        return Err(Refusal::with(TOO_MANY_MODELS, MAX_MODELS));
    }
    let mut left = MAX_UNPACKED;
    for _ in 0..count {
        let [kind] = r.array::<1>()?;
        if kind > TUNNEL {
            return Err(Refusal::new(NEWER));
        }
        let (name, credit) = (r.text()?, r.text()?);
        let (length, packed) = (r.u32()?, r.u32()?);
        if length > MAX_MODEL_BYTES || length > left {
            return Err(Refusal::with(TOO_LARGE_FILE, MAX_MODEL_BYTES >> 20));
        }
        left -= length;
        let packed = r.take(packed)?.to_vec();
        let mut glb = Vec::new();
        // What comes out counts, not what is stated.
        flate2::read::DeflateDecoder::new(&packed[..]).take(length as u64 + 1).read_to_end(&mut glb).map_err(|_| damaged("model"))?;
        if glb.len() != length {
            return Err(damaged("model length"));
        }
        // The file inside names its author itself; the stored line is for those that say nothing.
        let credit = Credit::of(&glb).line().or(Some(credit).filter(|c| !c.is_empty()));
        let m = ModelFile { name: value_text(&name, 60), credit, id: checksum(&glb), glb, packed };
        if byte(&m) != kind {
            return Err(damaged("block name"));
        }
        out.models.push(Arc::new(m));
    }
    check_models(&out)?;
    let count = r.u32()?;
    if count > MAX_PIECES {
        return Err(Refusal::with(TOO_MANY_PIECES, MAX_PIECES));
    }
    for _ in 0..count {
        let model = r.u16()?;
        if model >= out.models.len() {
            return Err(damaged("model number"));
        }
        let (v, q, [scale]) = (r.floats::<3>()?, r.floats::<4>()?, r.floats::<1>()?);
        let pose = Pose { position: Vec3::from_array(v), rotation: Quat::from_array(q), scale };
        let ground = match r.array::<1>()?[0] {
            NAMED => Ground::Named,
            NONE => Ground::Scenery,
            s => Ground::All(Surface(s).known().ok_or_else(|| damaged("ground"))?),
        };
        out.list.push(Piece { model, pose: pose.cleaned().ok_or_else(|| damaged("place"))?, ground });
    }
    if !r.0.is_empty() {
        return Err(damaged("length"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pieces::tests::{block, file};

    fn some() -> Pieces {
        let models = vec![file("Rampe Ä", block("road", [0.0; 3], [8.0; 3])), file("Klotz", block("wood", [0.0; 3], [1.0; 3]))];
        let pose = |x: f32| Pose { position: Vec3::new(x, 9.0, 3.25), rotation: from_angles([x, 20.0, -7.0]), scale: 0.5 + x / 100.0 };
        let grounds = [Ground::Named, Ground::All(Surface::DIRT), Ground::Scenery];
        let list = (0..30).map(|i| Piece { model: i % 2, pose: pose(i as f32), ground: grounds[i % 3] }).collect();
        Pieces { models, list }
    }

    #[test]
    fn everything_comes_back_and_every_model_is_stored_once() {
        let p = some();
        let bytes = write(&p).unwrap().unwrap();
        let back = read(&bytes).unwrap();
        assert_eq!(back, p);
        assert_eq!((back.models[0].name.as_str(), back.models[0].packed == p.models[0].packed), ("Rampe Ä", true));
        assert_eq!(write(&back).unwrap().unwrap(), bytes);
        let mut more = p.clone();
        more.list.extend(p.list.iter().copied());
        assert_eq!(write(&more).unwrap().unwrap().len() - bytes.len(), 30 * 35, "35 bytes for a piece");
        assert_eq!(write(&Pieces::default()), Ok(None));
        assert_eq!(write(&Pieces { list: Vec::new(), ..p }), Ok(None), "models nothing stands for stay out");
    }

    #[test]
    fn the_limits_of_a_track() {
        let mut p = some();
        p.list = vec![p.list[0]; MAX_PIECES + 1];
        assert_eq!(write(&p).unwrap_err().msgid, TOO_MANY_PIECES);
        p.list.truncate(MAX_PIECES);
        assert!(write(&p).is_ok());
        let models: Vec<_> = (0..=MAX_MODELS).map(|i| file("m", block("x", [0.0; 3], [1.0 + i as f32; 3]))).collect();
        let list = (0..models.len()).map(|model| Piece { model, ..p.list[0] }).collect();
        assert_eq!(write(&Pieces { models, list }).unwrap_err().msgid, TOO_MANY_MODELS);
        // Bytes that do not get smaller.
        let mut x = 1u64;
        let noise = |x: &mut u64| {
            *x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (*x >> 40) as u8
        };
        let models: Vec<_> = (0..2).map(|_| file("n", (0..13 << 20).map(|_| noise(&mut x)).collect())).collect();
        let list = (0..2).map(|model| Piece { model, ..p.list[0] }).collect();
        assert_eq!(write(&Pieces { models, list }).unwrap_err().msgid, TOO_MANY_BYTES);
    }

    #[test]
    fn a_block_with_openings_comes_back_and_their_number_is_limited() {
        use crate::pieces::{cut::{Cut, Opening}, GameBlock};
        let cut = |n: u32, openings: usize| {
            let block = GameBlock { environment: "Stadium".into(), name: "Tower".into(), variant: n, ground: true };
            Arc::new(ModelFile::of_cut(&Cut { block, openings: vec![Opening::default(); openings], ways: Vec::new() }))
        };
        let with = |models: Vec<Arc<ModelFile>>| Pieces { list: (0..models.len()).map(|model| Piece { model, ..some().list[0] }).collect(), models };
        let p = with(vec![cut(0, 8), cut(1, 2)]);
        let back = read(&write(&p).unwrap().unwrap()).unwrap();
        assert_eq!(back, p);
        assert_eq!((back.models[1].openings().len(), back.models[1].block().unwrap().variant), (2, 1));
        assert!(write(&with((0..16).map(|n| cut(n, 8)).collect())).is_ok());
        assert_eq!(write(&with((0..17).map(|n| cut(n, 8)).collect())).unwrap_err().msgid, TOO_MANY_OPENINGS);
    }

    #[test]
    fn the_blocks_of_all_tunnels_together_are_limited() {
        use crate::pieces::tunnel::{Bore, Node, Way};
        let pose = some().list[0].pose;
        let node = |z: f32| Node { at: Vec3::new(0.0, 0.0, z), turn: 0.0, tilt: 0.0, roll: 0.0 };
        let track = |tunnels: u32, apart: u32| {
            let tunnel = |n: u32| {
                let block = |k: u32| GameBlock { environment: "Stadium".into(), name: "Tower".into(), variant: n * apart + k, ground: true };
                let way = Way { nodes: vec![node(0.0), node(40.0 + n as f32)], ..Way::default() };
                Arc::new(ModelFile::of_bore(&Bore { way, gates: [None; 2], blocks: (0..40).map(|k| (block(k), pose)).collect(), ways: Vec::new() }))
            };
            let models: Vec<_> = (0..tunnels).map(tunnel).collect();
            Pieces { list: (0..models.len()).map(|model| Piece { model, ..some().list[0] }).collect(), models }
        };
        assert!(write(&track(10, 40)).is_ok());
        assert!(write(&track(100, 0)).is_ok(), "the same blocks again and again");
        assert_eq!(write(&track(11, 40)).unwrap_err().msgid, TOO_MANY_BLOCKS);
    }

    #[test]
    fn damage_is_an_error_and_never_a_panic() {
        let good = write(&some()).unwrap().unwrap();
        for n in 0..good.len() {
            assert!(read(&good[..n]).is_err(), "{n}");
        }
        assert!(read(&[&good[..], &[0]].concat()).is_err());
        let mut x = 3u64;
        for _ in 0..4000 {
            let mut bad = good.clone();
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let at = (x >> 33) as usize % bad.len();
            bad[at] ^= (x >> 25) as u8 | 1;
            if let Ok(p) = read(&bad) {
                assert!(p.list.iter().all(|i| i.model < p.models.len() && i.pose.position.is_finite()));
            }
        }
        let mut newer = good.clone();
        newer[MAGIC.len()] = 2;
        assert_eq!(read(&newer).unwrap_err().msgid, NEWER);
    }

    #[test]
    fn a_bomb_stops_at_its_stated_length() {
        let packed = deflate(&vec![0; 40 << 20]);
        assert!(packed.len() < 100_000);
        for stated in [1000u32, (MAX_MODEL_BYTES + 1) as u32, u32::MAX] {
            let mut b = MAGIC.to_vec();
            b.extend([1, 0, 1, 0, GLB, 0, 0, 0, 0]);
            b.extend(stated.to_le_bytes());
            b.extend((packed.len() as u32).to_le_bytes());
            b.extend(&packed);
            b.extend(0u32.to_le_bytes());
            assert!(read(&b).is_err());
        }
    }
}
