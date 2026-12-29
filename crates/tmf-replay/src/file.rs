//! Reader for `.Replay.Gbx` (CGameCtnReplayRecord, TMNF/TMUF) as written by TmForever 2.11.26
//! and read by ForeverValidator (`src/format/replay/replay_file_reader.cpp`).
//!
//! ```text
//! header: 0x03093000  u32 version (7), Ident(uid, collection, author), u32 time, nickname, login
//!         0x03093001  XML (<header type="replay" ...>)
//! body:   0x03093002  u32 len + complete Challenge.Gbx (embedded map)
//!         0x03093007  SKIP, u32 0xFFFFFFFF
//!         0x03093014  u32 10, u32 ghost count, per ghost: u32 node, u32 class 0x03092000,
//!                     ghost chunks ... FACADE;  then u32 0, u32 0
//!         0x03093015  u32 -1 (no clip)
//!         FACADE
//! ```
//!
//! Ghost chunks share one lookback table with the rest of the body:
//! 0x0303F005 samples (zlib), 0x03092005 race time, 0x03092008 respawns, 0x03092009 trail colour,
//! 0x0309200A stunt score, 0x0309200B checkpoint (time, stunts), 0x0309200C u32, 0x0309200E ghost uid,
//! 0x0309200F login, 0x03092010 id, 0x03092012 u32 + 16 bytes, 0x03092013/14 SKIP,
//! 0x03092015 nickname (id), 0x03092017 SKIP (skin file refs, nickname, avatar), 0x03092018 vehicle,
//! 0x03092019 input events (validation stream).

use std::io::Read;

use crate::gbx::{Container, FACADE, Id, IdReader, Ident, Reader, Result, SKIP, err, normalize_class};

pub const CLASS_REPLAY: u32 = 0x0309_3000;
pub const CLASS_CHALLENGE: u32 = 0x0304_3000;
pub const CLASS_GHOST: u32 = 0x0309_2000;
/// CSceneVehicleCar, the sample class of TMNF ghosts.
pub const CLASS_VEHICLE_CAR: u32 = 0x0A02_B000;

/// Input event times in files are race time + 100 000 ms (`SandboxInputTimeBaseMs` in FV).
pub const INPUT_TIME_BASE_MS: u32 = 100_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplayInfo {
    pub version: u32,
    pub map: Ident,
    /// `None` for 0xFFFFFFFF (not finished).
    pub time_ms: Option<u32>,
    pub nickname: String,
    pub login: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawInputEvent {
    /// Race time 0 = [`INPUT_TIME_BASE_MS`].
    pub time_ms: u32,
    pub action: u8,
    /// Switch: 0/1. Analog: signed 24 bit, negated relative to FV's value.
    pub value: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InputStream {
    pub duration_ms: u32,
    pub version: u32,
    pub actions: Vec<String>,
    pub capacity: u32,
    pub events: Vec<RawInputEvent>,
    /// Game files: exe version, 12 unknown bytes, race settings XML.
    pub tail_string_a: String,
    pub tail_bytes: [u8; 12],
    pub tail_string_b: String,
    pub validation_seed: u32,
}

impl InputStream {
    /// Race times (ms) at which the horn was pressed (action "Horn", value 1).
    pub fn horn_presses(&self) -> Vec<i64> {
        let Some(horn) = self.actions.iter().position(|a| a == "Horn") else { return Vec::new() };
        self.events
            .iter()
            .filter(|e| usize::from(e.action) == horn && e.value == 1)
            .map(|e| i64::from(e.time_ms) - i64::from(INPUT_TIME_BASE_MS))
            .collect()
    }
}

#[derive(Clone, Debug, Default)]
pub struct GhostSamples {
    pub class_id: u32,
    pub period_ms: u32,
    pub state_version: u32,
    pub sample_size: u32,
    /// `sample_size` bytes per sample; see `samples.rs` for layout and timing.
    pub data: Vec<u8>,
    /// Extra samples the game's buffer carried behind the run's (dropped, see `parse_samples`); 0 in nearly all files.
    pub trailing_samples: u32,
}

impl GhostSamples {
    pub fn count(&self) -> usize {
        if self.sample_size == 0 { 0 } else { self.data.len() / self.sample_size as usize }
    }
    pub fn sample(&self, i: usize) -> &[u8] {
        let n = self.sample_size as usize;
        &self.data[i * n..(i + 1) * n]
    }
}

/// First ghost of the replay.
#[derive(Clone, Debug, Default)]
pub struct GhostRecord {
    pub race_time_ms: Option<u32>,
    pub respawns: Option<u32>,
    pub stunt_score: Option<u32>,
    /// (race time, stunt score) per checkpoint including the finish.
    pub checkpoints: Vec<(u32, u32)>,
    pub map_uid: String,
    pub login: String,
    pub nickname: String,
    pub vehicle: Option<Ident>,
    /// Skin files of the car (chunk 0x03092017), e.g. `Skins\Vehicles\StadiumCar\ALG.zip`, relative
    /// to the user folder or `GameData`; empty for the default skin.
    pub skins: Vec<String>,
    /// Avatar file of the player (chunk 0x03092017), e.g. `Skins\Avatars\Flags\GER.dds`.
    pub avatar: String,
    pub samples: Option<GhostSamples>,
    pub inputs: Option<InputStream>,
    /// Chunk ids in file order (diagnostics: comparing our files with the game's).
    pub chunk_ids: Vec<u32>,
    /// Payloads of chunks not decoded above (skippable ones without the SKIP header), in file order.
    pub raw_chunks: Vec<(u32, Vec<u8>)>,
}

impl GhostRecord {
    pub fn raw_chunk(&self, id: u32) -> Option<&[u8]> {
        self.raw_chunks.iter().find(|(c, _)| *c == id).map(|(_, p)| p.as_slice())
    }
}

#[derive(Clone, Debug)]
pub struct ReplayFile {
    pub info: Option<ReplayInfo>,
    pub xml: Option<String>,
    pub embedded_map: Vec<u8>,
    /// First ghost (the only one in most replays).
    pub ghost: GhostRecord,
    /// Ghosts 2.. of the replay (campaign replays carry author, gold, silver and bronze ghosts).
    pub extra_ghosts: Vec<GhostRecord>,
    /// Header chunk ids and body chunk ids before the ghost list, in file order (diagnostics).
    pub header_chunk_ids: Vec<u32>,
    pub body_chunk_ids: Vec<u32>,
    /// Body bytes after the last ghost's end marker (rest of the ghost list, trailing chunks).
    pub body_tail: Vec<u8>,
}

impl ReplayFile {
    pub fn read_path(path: &std::path::Path) -> Result<ReplayFile> {
        let bytes = std::fs::read(path).map_err(|e| crate::gbx::FormatError(format!("{}: {e}", path.display())))?;
        Self::parse(&bytes)
    }

    /// Replays of early game versions are read through their rewritten form ([`crate::legacy`]).
    pub fn parse(bytes: &[u8]) -> Result<ReplayFile> {
        Self::parse_current(bytes).or_else(|e| match crate::legacy::fv_compatible(bytes) {
            Ok(Some(b)) => Self::parse_current(&b),
            _ => Err(e),
        })
    }

    pub(crate) fn parse_current(bytes: &[u8]) -> Result<ReplayFile> {
        let c = Container::parse(bytes)?;
        if normalize_class(c.class_id) != CLASS_REPLAY {
            return err(format!("not a replay file (class {:08x})", c.class_id));
        }
        let info = c.header_chunk(0x0309_3000).map(|h| parse_info(&h.data)).transpose()?;
        let xml = c.header_chunk(0x0309_3001).and_then(|h| Reader::new(&h.data).string().ok());

        let body = &c.body;
        let mut r = Reader::new(body);
        let mut embedded_map = None;
        let mut body_chunk_ids = Vec::new();
        loop {
            let id = normalize_class(r.u32()?);
            body_chunk_ids.push(id);
            if id == 0x0309_3002 {
                let n = r.u32()? as usize;
                embedded_map = Some(r.take(n)?.to_vec());
            } else if matches!(id, 0x0309_3004 | 0x0309_3014) {
                break;
            } else if matches!(id, 0x0309_300B | 0x0309_300C | 0x0309_300E | 0x0309_3010) {
                // Node references of old (2.11.4 and earlier) files; always null in the campaign replays.
                if r.u32()? != u32::MAX {
                    return err(format!("replay chunk {id:08x} with node instead of null"));
                }
            } else if id == 0x0309_3011 {
                // Empty, not skippable.
            } else if r.peek_u32()? == SKIP {
                r.u32()?;
                let n = r.u32()? as usize;
                r.take(n)?;
            } else {
                return err(format!("unexpected replay chunk {id:08x}"));
            }
        }
        let embedded_map = embedded_map.ok_or_else(|| crate::gbx::FormatError("no embedded track".into()))?;
        let version = r.u32()?;
        if body_chunk_ids.last() == Some(&0x0309_3004) {
            // `TMr.6`; the lists before version 6 hold no current ghosts (`crate::legacy`).
            if version < 6 {
                return err(format!("ghost list version {version}"));
            }
            r.u32()?;
        }
        let count = r.u32()?;
        if count == 0 {
            return err("replay without ghost");
        }
        let node = r.u32()?;
        let class = normalize_class(r.u32()?);
        if node != 1 || class != CLASS_GHOST {
            return err(format!("first ghost unexpected (node {node}, class {class:08x})"));
        }
        let mut ids = IdReader::default();
        let ghost = parse_ghost(&mut r, &mut ids)?;
        let mut extra_ghosts = Vec::new();
        for i in 1..count {
            let node = r.u32()?;
            let class = normalize_class(r.u32()?);
            if node != i + 1 || class != CLASS_GHOST {
                return err(format!("ghost {} unexpected (node {node}, class {class:08x})", i + 1));
            }
            extra_ghosts.push(parse_ghost(&mut r, &mut ids)?);
        }
        let header_chunk_ids = c.header_chunks.iter().map(|h| normalize_class(h.id)).collect();
        let body_tail = body[r.pos.min(body.len())..].to_vec();
        Ok(ReplayFile { info, xml, embedded_map, ghost, extra_ghosts, header_chunk_ids, body_chunk_ids, body_tail })
    }

    pub fn map_info(&self) -> Result<MapInfo> {
        MapInfo::from_challenge(&self.embedded_map)
    }

    /// Medal times of the embedded challenge (header XML `<times>`).
    pub fn medal_times(&self) -> Option<MedalTimes> {
        MedalTimes::from_challenge(&self.embedded_map)
    }

    /// Index of the ghost that stands for `medal` in a campaign replay: the four ghosts are stored author, gold,
    /// silver, bronze (ascending times: 310 of 311 four-ghost campaign replays, the exception is IslandA1 where the
    /// first two differ by 30 ms). `None` unless the file holds exactly four ghosts.
    pub fn medal_ghost(&self, medal: Medal) -> Option<usize> {
        (self.ghost_count() == 4).then_some(medal as usize)
    }

    pub fn ghost_count(&self) -> usize {
        1 + self.extra_ghosts.len()
    }

    /// Ghost `n` in file order (0 = first).
    pub fn ghost_at(&self, n: usize) -> Option<&GhostRecord> {
        if n == 0 { Some(&self.ghost) } else { self.extra_ghosts.get(n - 1) }
    }

    pub fn ghosts(&self) -> impl Iterator<Item = &GhostRecord> {
        std::iter::once(&self.ghost).chain(&self.extra_ghosts)
    }
}

fn parse_info(data: &[u8]) -> Result<ReplayInfo> {
    let mut r = Reader::new(data);
    let version = r.u32()?;
    if version < 2 {
        return err("replay header too old");
    }
    let mut ids = IdReader::default();
    let map = Ident::read(&mut ids, &mut r)?;
    let time = r.u32()?;
    let nickname = r.string()?;
    let login = if version >= 6 { r.string()? } else { String::new() };
    Ok(ReplayInfo { version, map, time_ms: (time != u32::MAX && time != 0).then_some(time), nickname, login })
}

fn skip_payload<'a>(r: &mut Reader<'a>) -> Result<&'a [u8]> {
    if r.u32()? != SKIP {
        return err("SKIP expected");
    }
    let n = r.u32()? as usize;
    r.take(n)
}

fn natural(p: &[u8]) -> Option<u32> {
    (p.len() == 4).then(|| u32::from_le_bytes(p.try_into().unwrap())).filter(|&v| v != u32::MAX)
}

pub(crate) fn parse_ghost(r: &mut Reader<'_>, ids: &mut IdReader) -> Result<GhostRecord> {
    let mut g = GhostRecord::default();
    for _ in 0..128 {
        let raw = r.u32()?;
        if raw == FACADE {
            return Ok(g);
        }
        let id = normalize_class(raw);
        g.chunk_ids.push(id);
        match id {
            0x0303_F005 => {
                let _uncompressed = r.u32()?;
                let n = r.u32()? as usize;
                let z = r.take(n)?;
                g.samples = Some(parse_samples(z)?);
            }
            0x0303_F006 | 0x0303_F007 | 0x0304_F001 => {
                let p = skip_payload(r)?;
                g.raw_chunks.push((id, p.to_vec()));
            }
            0x0309_2005 | 0x0309_2008 | 0x0309_200A => {
                let p = skip_payload(r)?;
                let v = natural(p);
                match id {
                    0x0309_2005 => g.race_time_ms = v,
                    0x0309_2008 => g.respawns = v,
                    _ => g.stunt_score = v,
                }
            }
            0x0309_200B => {
                let p = skip_payload(r)?;
                let mut c = Reader::new(p);
                let n = c.u32()?;
                for _ in 0..n {
                    let t = c.u32()?;
                    let s = c.u32()?;
                    g.checkpoints.push((t, s));
                }
            }
            0x0309_2017 => {
                let p = skip_payload(r)?;
                g.raw_chunks.push((id, p.to_vec()));
                if let Ok((skins, avatar)) = parse_skin_chunk(p) {
                    g.skins = skins;
                    g.avatar = avatar;
                }
            }
            0x0309_2004 | 0x0309_2009 | 0x0309_2013 | 0x0309_2014 | 0x0309_2016 | 0x0309_201A => {
                let p = skip_payload(r)?;
                g.raw_chunks.push((id, p.to_vec()));
            }
            0x0309_200D => {
                g.vehicle = Some(Ident::read(ids, r)?);
                let skin = r.string()?;
                r.take(16)?; // checksum of the skin file
                g.nickname = r.string()?;
                g.skins.extend(Some(skin).filter(|s| !s.is_empty()));
            }
            0x0309_200C => {
                g.raw_chunks.push((id, r.take(4)?.to_vec()));
            }
            0x0309_200E => g.map_uid = ids.read(r)?.as_str().to_string(),
            0x0309_200F => g.login = r.string()?,
            0x0309_2010 => {
                let v = ids.read(r)?;
                g.raw_chunks.push((id, v.as_str().as_bytes().to_vec()));
            }
            0x0309_2012 => {
                g.raw_chunks.push((id, r.take(20)?.to_vec()));
            }
            0x0309_2015 => g.nickname = ids.read(r)?.as_str().to_string(),
            0x0309_2018 => g.vehicle = Some(Ident::read(ids, r)?),
            0x0309_2011 | 0x0309_2019 => g.inputs = Some(parse_inputs(r, ids, id == 0x0309_2019)?),
            other => return err(format!("unknown ghost chunk {other:08x} at offset {}", r.pos - 4)),
        }
    }
    err("ghost without end")
}

/// `list<FileRef>` (u8 version, checksum from v3, path, locator URL), nickname, avatar file.
/// Skin paths only, empty ones dropped.
fn parse_skin_chunk(p: &[u8]) -> Result<(Vec<String>, String)> {
    let mut r = Reader::new(p);
    let n = r.u32()?;
    if n > 64 {
        return err("too many skin references");
    }
    let mut out = Vec::new();
    for _ in 0..n {
        let version = r.u8()?;
        if version >= 3 {
            r.take(32)?;
        }
        let path = r.string()?;
        if (!path.is_empty() && version >= 1) || version >= 3 {
            r.string()?;
        }
        if !path.is_empty() {
            out.push(path);
        }
    }
    let _nickname = r.string()?;
    let avatar = r.string()?;
    Ok((out, avatar))
}

fn parse_inputs(r: &mut Reader<'_>, ids: &mut IdReader, seed: bool) -> Result<InputStream> {
    let mut s = InputStream { duration_ms: r.u32()?, ..Default::default() };
    if s.duration_ms == 0 {
        return Ok(s);
    }
    s.version = r.u32()?;
    let n = r.u32()?;
    if n > 256 {
        return err("too many input actions");
    }
    for _ in 0..n {
        s.actions.push(ids.read(r)?.as_str().to_string());
    }
    let count = r.u32()?;
    s.capacity = r.u32()?;
    if count as usize > r.remaining() / 9 {
        return err("input events truncated");
    }
    for _ in 0..count {
        let time_ms = r.u32()?;
        let action = r.u8()?;
        let value = r.u32()?;
        s.events.push(RawInputEvent { time_ms, action, value });
    }
    s.tail_string_a = r.string()?;
    s.tail_bytes.copy_from_slice(r.take(12)?);
    s.tail_string_b = r.string()?;
    if seed {
        s.validation_seed = r.u32()?;
    }
    Ok(s)
}

fn parse_samples(z: &[u8]) -> Result<GhostSamples> {
    let mut data = Vec::new();
    flate2::read::ZlibDecoder::new(z)
        .read_to_end(&mut data)
        .map_err(|e| crate::gbx::FormatError(format!("Ghost-Samples (zlib): {e}")))?;
    let mut r = Reader::new(&data);
    let class_id = r.u32()?;
    let _fixed = r.u32()?;
    let _encoding = r.u32()?;
    let period_ms = r.u32()?;
    let state_version = r.u32()?;
    let n = r.u32()? as usize;
    let mut states = r.take(n)?.to_vec();
    let (count, first, sample_size) = if n == 0 {
        (r.u32()?, 0, 0)
    } else {
        let count = r.u32()?;
        let first = r.u32()?;
        (count, first, r.u32()?)
    };
    let size = sample_size as usize;
    // Some game autosaves (written from a session with a shorter attempt) end with `count` extra samples behind the
    // run's own: `first` is the byte length of the run's samples, which match the input and checkpoint chunks (the
    // header time and `count` describe the other attempt). The extra samples are dropped.
    if size != 0 && first != 0 && (first as usize).is_multiple_of(size) && first as usize + count as usize * size == states.len() {
        states.truncate(first as usize);
        return Ok(GhostSamples { class_id, period_ms, state_version, sample_size, data: states, trailing_samples: count });
    }
    if sample_size != 0 && count as usize * sample_size as usize != states.len() {
        return err(format!(
            "Ghost samples: sizes do not match (class {class_id:08x}, version {state_version}, {} bytes, {count} x {sample_size}, first {first})",
            states.len()
        ));
    }
    Ok(GhostSamples { class_id, period_ms, state_version, sample_size, data: states, trailing_samples: 0 })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapInfo {
    pub ident: Ident,
    pub name: String,
}

impl MapInfo {
    pub fn uid(&self) -> &str {
        self.ident.id.as_str()
    }

    /// From header chunk 0x03043003: u8 version, Ident, name.
    pub fn from_challenge(bytes: &[u8]) -> Result<MapInfo> {
        let c = Container::parse(bytes)?;
        if normalize_class(c.class_id) != CLASS_CHALLENGE {
            return err(format!("not a track (class {:08x})", c.class_id));
        }
        let h = c
            .header_chunks
            .iter()
            .find(|h| normalize_class(h.id) == 0x0304_3003)
            .ok_or_else(|| crate::gbx::FormatError("track without header chunk 0x03043003".into()))?;
        let mut r = Reader::new(&h.data);
        let _version = r.u8()?;
        let mut ids = IdReader::default();
        let ident = Ident::read(&mut ids, &mut r)?;
        let name = r.string()?;
        Ok(MapInfo { ident, name })
    }
}

/// Medal tiers in the order of the ghosts of a campaign replay (see [`ReplayFile::medal_ghost`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Medal {
    Author = 0,
    Gold = 1,
    Silver = 2,
    Bronze = 3,
}

/// Medal limits of a challenge in milliseconds (header XML `<times bronze silver gold authortime>`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MedalTimes {
    pub bronze: Option<u32>,
    pub silver: Option<u32>,
    pub gold: Option<u32>,
    pub author: Option<u32>,
}

impl MedalTimes {
    pub fn from_challenge(bytes: &[u8]) -> Option<MedalTimes> {
        let c = Container::parse(bytes).ok()?;
        let h = c.header_chunk(0x0304_3005)?;
        let xml = Reader::new(&h.data).string().ok()?;
        let at = xml.find("<times")?;
        let tag = &xml[at..at + xml[at..].find('>')?];
        let attr = |key: &str| -> Option<u32> {
            let k = format!(" {key}=\"");
            let i = tag.find(&k)? + k.len();
            tag[i..i + tag[i..].find('"')?].parse().ok()
        };
        Some(MedalTimes { bronze: attr("bronze"), silver: attr("silver"), gold: attr("gold"), author: attr("authortime") })
    }
}

/// Challenge.Gbx bytes of a scenario: the file itself for a map, the embedded map for a replay.
pub fn challenge_bytes(scenario: &[u8]) -> Result<Vec<u8>> {
    let c = Container::parse(scenario)?;
    match normalize_class(c.class_id) {
        CLASS_CHALLENGE => Ok(scenario.to_vec()),
        CLASS_REPLAY => Ok(ReplayFile::parse(scenario)?.embedded_map),
        other => err(format!("neither track nor replay (class {other:08x})")),
    }
}

/// Collection as a name (old files store numbers).
pub fn collection_name(id: &Id) -> String {
    match id {
        Id::Name(s) => s.clone(),
        Id::Number(26) => "Stadium".into(),
        Id::Number(n) => n.to_string(),
        Id::Empty => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skin_refs_and_avatar_from_chunk_payload() {
        let mut p = Vec::new();
        p.extend(2u32.to_le_bytes());
        p.push(2);
        let path = br"Skins\Vehicles\StadiumCar\ALG.zip";
        p.extend((path.len() as u32).to_le_bytes());
        p.extend(path);
        p.extend(0u32.to_le_bytes());
        p.push(3);
        p.extend([0u8; 32]);
        p.extend(0u32.to_le_bytes());
        p.extend(0u32.to_le_bytes());
        p.extend(2u32.to_le_bytes());
        p.extend(b"me");
        let avatar = br"Skins\Avatars\Flags\ALG.dds";
        p.extend((avatar.len() as u32).to_le_bytes());
        p.extend(avatar);
        let (skins, a) = parse_skin_chunk(&p).unwrap();
        assert_eq!(skins, vec![r"Skins\Vehicles\StadiumCar\ALG.zip".to_string()]);
        assert_eq!(a, r"Skins\Avatars\Flags\ALG.dds");
    }
}
