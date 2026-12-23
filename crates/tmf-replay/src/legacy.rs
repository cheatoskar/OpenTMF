//! Replays of early game versions that ForeverValidator does not read, rewritten into the shape it reads.
//!
//! Replays written by exever 0.1.7.x (class 0x2407E000, `version="TMr.4"`) differ from TMNF replays in ways
//! the game itself accepts:
//! - the embedded Challenge has empty user data (`ud_len` 0, no chunk count), FV wants the 4-byte count
//!   (`replay_invalid_embedded_challenge`);
//! - the Challenge carries skippable chunks FV does not skip before the blocks (0x03043016: `replay_invalid_map`);
//! - the ghost list is chunk 0x03093004 version 4 and the inputs live in replay chunk 0x0309300D, not in the
//!   ghost (`replay_missing_input_stream`).
//!
//! Current replays (`version="TMr.7"`), among them some of the game's own campaigns, can differ in two harmless ways:
//! - the last format byte of the container is `E` instead of `R` (`replay_invalid_container`);
//! - replay chunks 0x0309300E and 0x03093011 stand before the ghost list (`replay_missing_ghost_buffer`).
//!
//! [`fv_compatible`] returns such a file rewritten as a TMr.7-shaped replay (Challenge repaired, one ghost with
//! the inputs in chunk 0x03092011 and an input-only state chunk), or `None` when the file needs nothing.

use std::io::Write as _;

use crate::file::{CLASS_GHOST, CLASS_VEHICLE_CAR};
use crate::gbx::{Container, FACADE, FormatError, Id, IdReader, IdWriter, Ident, Reader, Result, SKIP, Writer, normalize_class};

/// Bytes FV can load, or `None` when `bytes` already has the expected shape (or is not a replay or Challenge this
/// handles). Challenge files of exever 0.1.7.x (TrackMania Nations ESWC) carry the same unread chunks as the tracks
/// embedded in its replays.
pub fn fv_compatible(bytes: &[u8]) -> Result<Option<Vec<u8>>> {
    let c = Container::parse(bytes)?;
    if normalize_class(c.class_id) == 0x0304_3000 {
        return repaired_challenge(bytes);
    }
    let mut r = Reader::new(&c.body);
    let id = r.u32()?;
    if normalize_class(id) != 0x0309_3002 {
        return Ok(None);
    }
    let len = r.u32()? as usize;
    let map = r.take(len)?;
    let rest = r.rest();
    let stripped = without_unread_chunks(rest);
    let reshaped = stripped.is_some() || c.format[3] != b'R';
    let rest = stripped.as_deref().unwrap_or(rest);
    let challenge = repaired_challenge(map)?;
    let old_ghosts = rest.len() >= 8
        && normalize_class(u32::from_le_bytes(rest[..4].try_into().unwrap())) == 0x0309_3004
        && u32::from_le_bytes(rest[4..8].try_into().unwrap()) < 6;
    if !old_ghosts {
        if challenge.is_none() && !reshaped {
            return Ok(None);
        }
        let challenge = challenge.unwrap_or_else(|| map.to_vec());
        let mut w = Writer::new();
        w.u32(id);
        w.u32(challenge.len() as u32);
        w.bytes(&challenge);
        w.bytes(rest);
        return Ok(Some(Container { body: w.out, ..c }.write()?));
    }
    let challenge = challenge.unwrap_or_else(|| map.to_vec());
    transcode_old(&c, &challenge, rest).map(Some)
}

/// Everything after the embedded Challenge without chunks 0x0E (one node reference) and 0x11 (empty) before the
/// ghost list, or `None` when there are none.
fn without_unread_chunks(rest: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut at = 0;
    loop {
        let id = normalize_class(u32_at(rest, at)?);
        let next = u32_at(rest, at + 4)?;
        let end = match id {
            0x0309_300E if next == u32::MAX => at + 8,
            0x0309_3011 => at + 4,
            0x0309_3004 | 0x0309_3014 => break,
            _ if next == SKIP => {
                let end = at + 12 + u32_at(rest, at + 8)? as usize;
                out.extend_from_slice(rest.get(at..end)?);
                end
            }
            _ => return None,
        };
        at = end;
    }
    if out.len() == at {
        return None;
    }
    out.extend_from_slice(&rest[at..]);
    Some(out)
}

/// The embedded Challenge with an empty header chunk table and without skippable chunks FV does not know, or
/// `None` when it needs neither.
fn repaired_challenge(map: &[u8]) -> Result<Option<Vec<u8>>> {
    if map.len() < 17 || &map[..3] != b"GBX" {
        return Ok(None);
    }
    let empty_user_data = map[13..17] == [0, 0, 0, 0];
    let Ok(mut challenge) = Container::parse(map) else {
        return Ok(None);
    };
    let dropped = drop_unknown_skippables(&mut challenge.body);
    if !empty_user_data && !dropped {
        return Ok(None);
    }
    Ok(Some(challenge.write()?))
}

/// Skippable Challenge chunks FV accepts between the decoration chunk and the blocks (`IsChallengeWrappedChunk`).
const FV_SKIPPABLE: [u32; 6] = [0x14, 0x17, 0x18, 0x19, 0x1C, 0x29];

fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    b.get(i..i + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// Removes skippable Challenge chunks outside [`FV_SKIPPABLE`] from the run of skippable chunks before the blocks
/// chunk 0x1F. The run starts at the first Challenge chunk id followed by `PIKS`.
fn drop_unknown_skippables(body: &mut Vec<u8>) -> bool {
    let challenge_chunk = |v: u32| match v & 0xFFFF_F000 {
        0x0304_3000 | 0x2400_3000 => Some(v & 0xFFF),
        _ => None,
    };
    let Some(mut at) = (0..body.len().saturating_sub(8))
        .find(|&i| u32_at(body, i).and_then(challenge_chunk).is_some() && u32_at(body, i + 4) == Some(SKIP))
    else {
        return false;
    };
    let mut dropped = false;
    while let Some(low) = u32_at(body, at).and_then(challenge_chunk) {
        if u32_at(body, at + 4) != Some(SKIP) {
            break;
        }
        let Some(size) = u32_at(body, at + 8) else { break };
        let end = at + 12 + size as usize;
        if end > body.len() {
            break;
        }
        if FV_SKIPPABLE.contains(&low) {
            at = end;
        } else {
            body.drain(at..end);
            dropped = true;
        }
    }
    dropped
}

fn ghost_chunk(id: u32) -> u32 {
    if id & 0xFFFF_F000 == 0x2401_B000 { 0x0309_2000 | (id & 0xFFF) } else { id }
}

/// Offsets of `id` (any of its spellings via `norm`) followed by `PIKS` in `b`, with the payload.
fn skippable<'a>(b: &'a [u8], norm: fn(u32) -> u32, id: u32) -> Option<&'a [u8]> {
    (0..b.len().saturating_sub(12)).find_map(|i| {
        if u32_at(b, i).map(norm) != Some(id) || u32_at(b, i + 4) != Some(SKIP) {
            return None;
        }
        let n = u32_at(b, i + 8)? as usize;
        b.get(i + 12..i + 12 + n)
    })
}

struct OldInputs {
    duration_ms: u32,
    version: u32,
    actions: Vec<String>,
    capacity: u32,
    /// (time, action, value), 9 bytes each in the file.
    events: Vec<(u32, u8, u32)>,
}

/// Replay chunk 0x0309300D: the run's inputs in the layout of ghost chunk 0x03092011 without its tail. Its
/// names are the first of the body's lookback table after the ghost's ids, so they are read as new names.
fn find_inputs(rest: &[u8]) -> Option<OldInputs> {
    (0..rest.len().saturating_sub(16)).find_map(|i| {
        if u32_at(rest, i).map(normalize_class) != Some(0x0309_300D) {
            return None;
        }
        parse_inputs(&rest[i + 4..]).ok()
    })
}

fn parse_inputs(b: &[u8]) -> Result<OldInputs> {
    let mut r = Reader::new(b);
    let duration_ms = r.u32()?;
    let version = r.u32()?;
    let n = r.u32()? as usize;
    if duration_ms == 0 || n == 0 || n > 64 {
        return Err(FormatError("no inputs".into()));
    }
    let mut actions = Vec::with_capacity(n);
    for _ in 0..n {
        let raw = r.u32()?;
        if raw & 0xC000_0000 == 0 || raw & 0x3FFF_FFFF != 0 {
            return Err(FormatError("input action is not a new name".into()));
        }
        actions.push(r.string()?);
    }
    let count = r.u32()? as usize;
    let capacity = r.u32()?;
    if count.checked_mul(9).is_none_or(|need| need > r.remaining()) {
        return Err(FormatError("input events exceed the chunk".into()));
    }
    let mut events = Vec::with_capacity(count);
    for _ in 0..count {
        let t = r.u32()?;
        let a = r.u8()?;
        let v = r.u32()?;
        if usize::from(a) >= actions.len() {
            return Err(FormatError("input event with unknown action".into()));
        }
        events.push((t, a, v));
    }
    Ok(OldInputs { duration_ms, version, actions, capacity, events })
}

/// Old ghost chunk 0x03092006: vehicle ident, skin path, 4 bytes, nickname; the body's lookback table starts here.
fn old_identity(rest: &[u8]) -> Option<(Ident, String)> {
    (0..rest.len().saturating_sub(8)).find_map(|i| {
        if u32_at(rest, i).map(ghost_chunk) != Some(0x0309_2006) || u32_at(rest, i + 4) != Some(3) {
            return None;
        }
        let mut r = Reader::new(&rest[i + 4..]);
        let mut ids = IdReader::default();
        let vehicle = Ident::read(&mut ids, &mut r).ok()?;
        r.string().ok()?;
        r.take(4).ok()?;
        let nick = r.string().ok()?;
        Some((vehicle, nick))
    })
}

fn header_map_uid(c: &Container) -> String {
    let Some(h) = c.header_chunks.iter().find(|h| normalize_class(h.id) == 0x0309_3000) else { return String::new() };
    let mut r = Reader::new(&h.data);
    let mut ids = IdReader::default();
    if r.u32().is_err() {
        return String::new();
    }
    match ids.read(&mut r) {
        Ok(Id::Name(s)) => s,
        _ => String::new(),
    }
}

fn transcode_old(c: &Container, challenge: &[u8], rest: &[u8]) -> Result<Vec<u8>> {
    let inputs = find_inputs(rest).ok_or_else(|| FormatError("old replay without readable inputs (0x0309300D)".into()))?;
    let nat = |v: Option<&[u8]>| v.filter(|p| p.len() == 4).map(|p| p.to_vec());
    let race_time = nat(skippable(rest, ghost_chunk, 0x0309_2005)).unwrap_or_else(|| inputs.duration_ms.to_le_bytes().to_vec());
    let respawns = nat(skippable(rest, ghost_chunk, 0x0309_2008)).unwrap_or_else(|| 0u32.to_le_bytes().to_vec());
    let stunts = nat(skippable(rest, ghost_chunk, 0x0309_200A));
    let checkpoints = skippable(rest, ghost_chunk, 0x0309_200B);
    let (vehicle, nickname) = old_identity(rest).unwrap_or_else(|| {
        let n = |s: &str| Id::Name(s.into());
        (Ident { id: n("StadiumCar"), collection: n("Vehicles"), author: n("Nadeo") }, String::new())
    });

    let mut g = Writer::new();
    let mut ids = IdWriter::default();
    let state = input_only_state()?;
    g.u32(0x0303_F005);
    g.u32(INPUT_ONLY_STATE_LEN);
    g.u32(state.len() as u32);
    g.bytes(&state);
    g.skippable(0x0309_2005, &race_time);
    g.skippable(0x0309_2008, &respawns);
    if let Some(s) = &stunts {
        g.skippable(0x0309_200A, s);
    }
    if let Some(cp) = checkpoints {
        g.skippable(0x0309_200B, cp);
    }
    g.u32(0x0309_200E);
    ids.write(&mut g, &Id::Name(header_map_uid(c)));
    g.u32(0x0309_200F);
    g.string(&nickname);
    g.u32(0x0309_2015);
    ids.write(&mut g, &if nickname.is_empty() { Id::Empty } else { Id::Name(nickname.clone()) });
    g.u32(0x0309_2018);
    vehicle.write(&mut ids, &mut g);
    g.u32(0x0309_2011);
    g.u32(inputs.duration_ms);
    g.u32(inputs.version);
    g.u32(inputs.actions.len() as u32);
    for a in &inputs.actions {
        ids.write(&mut g, &Id::Name(a.clone()));
    }
    g.u32(inputs.events.len() as u32);
    g.u32(inputs.capacity);
    for &(t, a, v) in &inputs.events {
        g.u32(t);
        g.u8(a);
        g.u32(v);
    }
    g.string("");
    g.bytes(&[0; 12]);
    g.string("");

    let mut w = Writer::new();
    w.u32(0x0309_3002);
    w.u32(challenge.len() as u32);
    w.bytes(challenge);
    w.u32(0x0309_3014);
    w.u32(10);
    w.u32(1);
    w.u32(1);
    w.u32(CLASS_GHOST);
    w.bytes(&g.out);
    w.u32(FACADE);
    w.u32(0);
    w.u32(0);
    w.u32(0x0309_3015);
    w.u32(u32::MAX);
    w.u32(FACADE);

    let header_chunks = c
        .header_chunks
        .iter()
        .map(|h| crate::gbx::HeaderChunk { id: normalize_class(h.id), ..h.clone() })
        .collect();
    Container { version: 6, format: *b"BUCR", class_id: 0x0309_3000, header_chunks, num_nodes: 2, body: w.out }.write()
}

const INPUT_ONLY_STATE_LEN: u32 = 28;

/// Sample archive without samples (FV `IsVehicleInputOnlyGhostState`): the ghost is re-simulated from its inputs.
fn input_only_state() -> Result<Vec<u8>> {
    let mut a = Writer::new();
    a.u32(CLASS_VEHICLE_CAR);
    a.u32(1);
    a.u32(0);
    a.u32(100);
    a.u32(9);
    a.u32(0);
    a.u32(0);
    debug_assert_eq!(a.out.len() as u32, INPUT_ONLY_STATE_LEN);
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    z.write_all(&a.out).map_err(|e| FormatError(format!("zlib: {e}")))?;
    z.finish().map_err(|e| FormatError(format!("zlib: {e}")))
}

/// Writes [`fv_compatible`] bytes of the replay or Challenge `replay` into `dir` (created) and returns that path, or
/// `None` when the file needs no rewrite. The name is derived from the content, so the same file reuses its copy.
pub fn write_fv_compatible(replay: &std::path::Path, dir: &std::path::Path) -> Result<Option<std::path::PathBuf>> {
    let bytes = std::fs::read(replay).map_err(|e| FormatError(format!("{}: {e}", replay.display())))?;
    let Some(out) = fv_compatible(&bytes)? else { return Ok(None) };
    let challenge = Container::parse(&bytes).is_ok_and(|c| normalize_class(c.class_id) == 0x0304_3000);
    write_named(&bytes, &out, dir, if challenge { "Challenge" } else { "Replay" }).map(Some)
}

/// `out` in `dir` under a name derived from `key`.
fn write_named(key: &[u8], out: &[u8], dir: &std::path::Path, kind: &str) -> Result<std::path::PathBuf> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut h);
    let path = dir.join(format!("{:016x}.{kind}.Gbx", h.finish()));
    if std::fs::read(&path).ok().as_deref() != Some(out) {
        std::fs::create_dir_all(dir).map_err(|e| FormatError(format!("{}: {e}", dir.display())))?;
        std::fs::write(&path, out).map_err(|e| FormatError(format!("{}: {e}", path.display())))?;
    }
    Ok(path)
}

/// Whether the run can only be shown from its recorded samples. The game does not simulate replays of another physics
/// version either ("Replay version: TMr.6 is not compatible with current game version: TMr.7"), and a few of its own
/// replays carry no inputs.
pub fn recorded_only(file: &crate::ReplayFile) -> bool {
    let ghost = &file.ghost;
    let version = file.xml.as_deref().and_then(|x| x.split("version=\"TMr.").nth(1)).and_then(|v| v.split('"').next());
    ghost.samples.as_ref().is_some_and(|s| s.count() > 0)
        && (version.is_some_and(|v| v != "7") || ghost.inputs.as_ref().is_none_or(|i| i.duration_ms == 0))
}

/// Writes the replay's embedded Challenge, repaired for FV, into `dir` (created) and returns that path.
pub fn write_challenge(file: &crate::ReplayFile, dir: &std::path::Path) -> Result<std::path::PathBuf> {
    let map = &file.embedded_map;
    let map = repaired_challenge(map)?.unwrap_or_else(|| map.clone());
    write_named(&map, &map, dir, "Challenge")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ReplayFile;

    fn name(w: &mut Writer, s: &str) {
        w.u32(0x4000_0000);
        w.string(s);
    }

    /// Embedded Challenge as exever 0.1.7.x writes it: empty user data, skippable 0x16 before the blocks.
    fn old_challenge() -> Vec<u8> {
        let mut b = Writer::new();
        b.u32(0x2400_300D);
        b.u32(3);
        b.bytes(&[0xFF; 12]);
        b.skippable(0x2400_3014, &[0; 8]);
        b.skippable(0x2400_3016, &1234u32.to_le_bytes());
        b.skippable(0x2400_3018, &[0, 0, 0, 0, 3, 0, 0, 0]);
        b.u32(0x2400_301F);
        b.bytes(&[0xAB; 20]);
        b.u32(FACADE);
        let mut c = Container { version: 6, format: *b"BUCR", class_id: 0x2400_3000, header_chunks: Vec::new(), num_nodes: 8, body: b.out }
            .write()
            .unwrap();
        c[13..17].copy_from_slice(&0u32.to_le_bytes());
        c.drain(17..21);
        c
    }

    #[test]
    fn old_challenge_file_is_repaired_once() {
        let out = fv_compatible(&old_challenge()).unwrap().expect("needs a rewrite");
        let c = Container::parse(&out).unwrap();
        assert!(!c.body.windows(4).any(|w| w == 0x2400_3016u32.to_le_bytes()));
        assert!(c.body.windows(4).any(|w| w == 0x2400_3018u32.to_le_bytes()));
        assert_eq!(fv_compatible(&out).unwrap(), None);
    }

    fn old_replay() -> Vec<u8> {
        let map = old_challenge();
        let mut w = Writer::new();
        w.u32(0x2403_F002);
        w.u32(map.len() as u32);
        w.bytes(&map);
        w.u32(0x2403_F004);
        w.u32(4);
        w.u32(10);
        w.u32(1);
        w.u32(1);
        w.u32(0x2401_B000);
        w.u32(0x0303_F003);
        w.bytes(&[1, 2, 3, 4]);
        w.skippable(0x2401_B005, &8650u32.to_le_bytes());
        w.u32(0x2401_B006);
        w.u32(3);
        name(&mut w, "StadiumCar");
        name(&mut w, "Vehicles");
        name(&mut w, "Nadeo");
        w.string("Vehicles\\StadiumCar\\CZE.zip");
        w.u32(0);
        w.string("Player");
        w.skippable(0x2401_B00A, &26u32.to_le_bytes());
        w.skippable(0x2401_B00B, &[1, 0, 0, 0, 0xCA, 0x21, 0, 0, 26, 0, 0, 0]);
        w.u32(FACADE);
        w.u32(0x2403_F00D);
        w.u32(8650);
        w.u32(0);
        w.u32(2);
        name(&mut w, "Accelerate");
        name(&mut w, "Steer");
        w.u32(3);
        w.u32(0);
        for (t, a, v) in [(99_306u32, 0u8, 1u32), (100_500, 1, 0x4E1), (108_000, 0, 0)] {
            w.u32(t);
            w.u8(a);
            w.u32(v);
        }
        w.u32(0x2403_F011);
        w.u32(FACADE);
        let mut h = Writer::new();
        h.u32(4);
        h.u32(3);
        name(&mut h, "uid123");
        name(&mut h, "Stadium");
        name(&mut h, "Nadeo");
        h.u32(8650);
        h.string("Player");
        let header = vec![crate::gbx::HeaderChunk { id: 0x2403_F000, heavy: false, data: h.out }];
        Container { version: 6, format: *b"BUCR", class_id: 0x2407_E000, header_chunks: header, num_nodes: 3, body: w.out }.write().unwrap()
    }

    #[test]
    fn old_replay_becomes_single_ghost_with_inputs() {
        let out = fv_compatible(&old_replay()).unwrap().expect("rewritten");
        let file = ReplayFile::parse(&out).unwrap();
        let map = &file.embedded_map;
        assert_eq!(u32::from_le_bytes(map[13..17].try_into().unwrap()), 4, "user data holds the chunk count");
        let body = Container::parse(map).unwrap().body;
        assert!(u32_at(&body, 0) == Some(0x2400_300D));
        let ids: Vec<u32> = (0..body.len() - 4).filter_map(|i| u32_at(&body, i)).collect();
        assert!(!ids.contains(&0x2400_3016), "unknown skippable chunk dropped");
        assert!(ids.contains(&0x2400_3018) && ids.contains(&0x2400_301F));

        let g = &file.ghost;
        assert_eq!(g.race_time_ms, Some(8650));
        assert_eq!(g.stunt_score, Some(26));
        assert_eq!(g.checkpoints, vec![(8650, 26)]);
        assert_eq!(g.nickname, "Player");
        assert_eq!(g.map_uid, "uid123");
        let inputs = g.inputs.as_ref().unwrap();
        assert_eq!(inputs.duration_ms, 8650);
        assert_eq!(inputs.actions, ["Accelerate", "Steer"]);
        let ev: Vec<_> = inputs.events.iter().map(|e| (e.time_ms, e.action, e.value)).collect();
        assert_eq!(ev, [(99_306, 0, 1), (100_500, 1, 0x4E1), (108_000, 0, 0)]);
        assert!(g.samples.as_ref().is_none_or(|s| s.data.is_empty()));
    }

    #[test]
    fn current_replays_are_left_alone() {
        let mut w = Writer::new();
        let map = Container { version: 6, format: *b"BUCR", class_id: 0x0304_3000, header_chunks: Vec::new(), num_nodes: 1, body: vec![1, 2, 3, 4] }
            .write()
            .unwrap();
        w.u32(0x0309_3002);
        w.u32(map.len() as u32);
        w.bytes(&map);
        w.u32(0x0309_3014);
        w.u32(10);
        w.u32(0);
        let bytes = Container { version: 6, format: *b"BUCR", class_id: 0x0309_3000, header_chunks: Vec::new(), num_nodes: 1, body: w.out }
            .write()
            .unwrap();
        assert!(fv_compatible(&bytes).unwrap().is_none());
    }

    #[test]
    fn unread_chunks_and_the_format_byte_are_normalised() {
        let map = Container { version: 6, format: *b"BUCR", class_id: 0x0304_3000, header_chunks: Vec::new(), num_nodes: 1, body: vec![1, 2, 3, 4] }
            .write()
            .unwrap();
        let replay = |extra: bool| {
            let mut w = Writer::new();
            w.u32(0x0309_3002);
            w.u32(map.len() as u32);
            w.bytes(&map);
            w.skippable(0x0309_3007, &[0; 4]);
            if extra {
                w.u32(0x0309_300E);
                w.u32(u32::MAX);
                w.u32(0x0309_3011);
            }
            w.u32(0x0309_3014);
            w.u32(10);
            w.u32(0);
            Container { version: 6, format: *b"BUCR", class_id: 0x0309_3000, header_chunks: Vec::new(), num_nodes: 1, body: w.out }
                .write()
                .unwrap()
        };
        let plain = replay(false);
        assert!(fv_compatible(&plain).unwrap().is_none());
        assert_eq!(fv_compatible(&replay(true)).unwrap().unwrap(), plain);
        let mut e = plain.clone();
        e[8] = b'E';
        assert_eq!(fv_compatible(&e).unwrap().unwrap(), plain);
    }

    #[test]
    fn only_the_empty_user_data_is_repaired_when_ghosts_are_current() {
        let map = old_challenge();
        let mut w = Writer::new();
        w.u32(0x0309_3002);
        w.u32(map.len() as u32);
        w.bytes(&map);
        w.u32(0x0309_3014);
        w.u32(10);
        w.u32(0);
        let tail = w.out[8 + map.len()..].to_vec();
        let bytes = Container { version: 6, format: *b"BUCR", class_id: 0x0309_3000, header_chunks: Vec::new(), num_nodes: 1, body: w.out }
            .write()
            .unwrap();
        let out = Container::parse(&fv_compatible(&bytes).unwrap().unwrap()).unwrap();
        let n = u32::from_le_bytes(out.body[4..8].try_into().unwrap()) as usize;
        assert_eq!(&out.body[8 + n..], tail.as_slice(), "everything after the Challenge unchanged");
        assert_eq!(u32::from_le_bytes(out.body[8 + 13..8 + 17].try_into().unwrap()), 4);
    }
}
