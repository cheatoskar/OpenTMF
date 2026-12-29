//! Re-encoding one ghost of a replay as a single-ghost replay.
//!
//! ForeverValidator simulates only the first ghost of a file and rejects ghost sample buffers with leftover
//! samples; the lookback table is shared by the whole body, so a ghost cannot be cut out byte-wise. The ghost is
//! written again from its parsed chunks with a fresh table (the result reads back to the same [`GhostRecord`]).

use std::io::Write as _;

use crate::file::{CLASS_GHOST, GhostRecord, GhostSamples, InputStream, ReplayFile};
use crate::gbx::{Container, FACADE, FormatError, HeaderChunk, Id, IdWriter, Result, Writer, normalize_class};

/// Bytes of a replay that holds only ghost `n` of `bytes` (same map, header time and name of that ghost).
/// For `n == 0` this also repairs files whose sample buffer carries leftover samples.
pub fn single_ghost_replay(bytes: &[u8], n: usize) -> Result<Vec<u8>> {
    let file = ReplayFile::parse(bytes)?;
    let ghost = file.ghost_at(n).ok_or_else(|| FormatError(format!("replay has no ghost {n}")))?;
    let c = Container::parse(bytes)?;

    let mut w = Writer::new();
    w.u32(0x0309_3002);
    w.u32(file.embedded_map.len() as u32);
    w.bytes(&file.embedded_map);
    w.skippable(0x0309_3007, &u32::MAX.to_le_bytes());
    w.u32(0x0309_3014);
    w.u32(10);
    w.u32(1);
    w.u32(1);
    w.u32(CLASS_GHOST);
    encode_ghost(ghost, &mut w, &mut IdWriter::default())?;
    w.u32(FACADE);
    w.u32(0);
    w.u32(0);
    w.u32(0x0309_3015);
    w.u32(u32::MAX);
    w.u32(FACADE);

    let header_chunks = c
        .header_chunks
        .iter()
        .map(|h| {
            let mut h = h.clone();
            if n != 0 && normalize_class(h.id) == 0x0309_3000 {
                h.data = header_with_time(&h.data, ghost.race_time_ms);
            }
            h
        })
        .collect::<Vec<HeaderChunk>>();
    Container { version: 6, format: *b"BUCR", class_id: 0x0309_3000, header_chunks, num_nodes: 2, body: w.out }.write()
}

/// Header chunk 0x03093000 with the finish time replaced (version, ident and the time field precede the names).
fn header_with_time(data: &[u8], time: Option<u32>) -> Vec<u8> {
    let mut r = crate::gbx::Reader::new(data);
    let mut ids = crate::gbx::IdReader::default();
    let ok = r.u32().is_ok() && crate::gbx::Ident::read(&mut ids, &mut r).is_ok();
    if !ok {
        return data.to_vec();
    }
    let at = r.pos;
    let mut out = data.to_vec();
    if out.len() >= at + 4 {
        out[at..at + 4].copy_from_slice(&time.unwrap_or(u32::MAX).to_le_bytes());
    }
    out
}

pub(crate) fn encode_ghost(g: &GhostRecord, w: &mut Writer, ids: &mut IdWriter) -> Result<()> {
    let nat = |v: Option<u32>| v.unwrap_or(u32::MAX).to_le_bytes();
    let name_id = |s: &str| if s.is_empty() { Id::Empty } else { Id::Name(s.to_string()) };
    for &id in &g.chunk_ids {
        match id {
            0x0303_F005 => {
                let s = g.samples.as_ref().ok_or_else(|| FormatError("ghost without samples".into()))?;
                let (uncompressed, z) = samples_archive(s)?;
                w.u32(id);
                w.u32(uncompressed);
                w.u32(z.len() as u32);
                w.bytes(&z);
            }
            0x0309_2005 => w.skippable(id, &nat(g.race_time_ms)),
            0x0309_2008 => w.skippable(id, &nat(g.respawns)),
            0x0309_200A => w.skippable(id, &nat(g.stunt_score)),
            0x0309_200B => {
                let mut p = Writer::new();
                p.u32(g.checkpoints.len() as u32);
                for &(t, s) in &g.checkpoints {
                    p.u32(t);
                    p.u32(s);
                }
                w.skippable(id, &p.out);
            }
            0x0309_200C | 0x0309_2012 => {
                w.u32(id);
                w.bytes(raw(g, id)?);
            }
            0x0309_200E => {
                w.u32(id);
                ids.write(w, &name_id(&g.map_uid));
            }
            0x0309_200F => {
                w.u32(id);
                w.string(&g.login);
            }
            0x0309_2010 => {
                w.u32(id);
                ids.write(w, &name_id(&String::from_utf8_lossy(raw(g, id)?)));
            }
            0x0309_2015 => {
                w.u32(id);
                ids.write(w, &name_id(&g.nickname));
            }
            0x0309_2018 => {
                w.u32(id);
                g.vehicle.as_ref().ok_or_else(|| FormatError("ghost without vehicle".into()))?.write(ids, w);
            }
            0x0309_2011 | 0x0309_2019 => {
                w.u32(id);
                let inputs = g.inputs.as_ref().ok_or_else(|| FormatError("ghost without inputs".into()))?;
                encode_inputs(inputs, ids, w, id == 0x0309_2019);
            }
            _ => w.skippable(id, raw(g, id)?),
        }
    }
    Ok(())
}

fn raw(g: &GhostRecord, id: u32) -> Result<&[u8]> {
    g.raw_chunk(id).ok_or_else(|| FormatError(format!("ghost chunk {id:08x} not preserved")))
}

fn encode_inputs(s: &InputStream, ids: &mut IdWriter, w: &mut Writer, seed: bool) {
    w.u32(s.duration_ms);
    if s.duration_ms == 0 {
        return;
    }
    w.u32(s.version);
    w.u32(s.actions.len() as u32);
    for a in &s.actions {
        ids.write(w, &Id::Name(a.clone()));
    }
    w.u32(s.events.len() as u32);
    w.u32(s.capacity);
    for e in &s.events {
        w.u32(e.time_ms);
        w.u8(e.action);
        w.u32(e.value);
    }
    w.string(&s.tail_string_a);
    w.bytes(&s.tail_bytes);
    w.string(&s.tail_string_b);
    if seed {
        w.u32(s.validation_seed);
    }
}

/// (uncompressed size, zlib data) of the sample archive, always with the canonical tail (`count, 0, size`).
fn samples_archive(s: &GhostSamples) -> Result<(u32, Vec<u8>)> {
    let mut a = Writer::new();
    a.u32(s.class_id);
    a.u32(1);
    a.u32(0);
    a.u32(s.period_ms);
    a.u32(s.state_version);
    a.u32(s.data.len() as u32);
    a.bytes(&s.data);
    a.u32(s.count() as u32);
    a.u32(0);
    a.u32(s.sample_size);
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    z.write_all(&a.out).map_err(|e| FormatError(format!("zlib: {e}")))?;
    let data = z.finish().map_err(|e| FormatError(format!("zlib: {e}")))?;
    Ok((a.out.len() as u32, data))
}

/// Writes ghost `n` of `replay` as a single-ghost replay into `dir` (created) and returns its path; the file name
/// is derived from the source name and `n`. Used to hand a later ghost of a campaign replay to ForeverValidator.
pub fn write_single_ghost(replay: &std::path::Path, n: usize, dir: &std::path::Path) -> Result<std::path::PathBuf> {
    let bytes = std::fs::read(replay).map_err(|e| FormatError(format!("{}: {e}", replay.display())))?;
    let out = single_ghost_replay(&bytes, n)?;
    std::fs::create_dir_all(dir).map_err(|e| FormatError(format!("{}: {e}", dir.display())))?;
    let name = replay.file_name().map_or_else(|| "replay".into(), |s| s.to_string_lossy().into_owned());
    let stem = if name.to_ascii_lowercase().ends_with(".replay.gbx") { &name[..name.len() - 11] } else { &name };
    let path = dir.join(format!("{stem}.ghost{n}.Replay.Gbx"));
    std::fs::write(&path, out).map_err(|e| FormatError(format!("{}: {e}", path.display())))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file::GhostSamples;

    fn ghost(time: u32, uid: &str) -> GhostRecord {
        GhostRecord {
            race_time_ms: Some(time),
            respawns: Some(0),
            stunt_score: Some(0),
            checkpoints: vec![(time, 0)],
            map_uid: uid.into(),
            login: "login".into(),
            nickname: "Nick".into(),
            vehicle: Some(crate::gbx::Ident {
                id: Id::Name("StadiumCar".into()),
                collection: Id::Name("Vehicles".into()),
                author: Id::Name("Nadeo".into()),
            }),
            samples: Some(GhostSamples {
                class_id: crate::file::CLASS_VEHICLE_CAR,
                period_ms: 100,
                state_version: 9,
                sample_size: 61,
                data: vec![7; 61 * 3],
                trailing_samples: 0,
            }),
            inputs: Some(InputStream { duration_ms: time, version: 0, actions: vec!["Accelerate".into()], ..Default::default() }),
            chunk_ids: vec![0x0303_F005, 0x0309_2005, 0x0309_200B, 0x0309_200E, 0x0309_200F, 0x0309_2015, 0x0309_2018, 0x0309_2019],
            ..Default::default()
        }
    }

    /// A replay with several ghosts sharing one lookback table, like the campaign files, plus the empty/null chunks
    /// of old game versions before the ghost list.
    fn campaign_like(times: &[u32]) -> Vec<u8> {
        let mut w = Writer::new();
        w.u32(0x0309_3002);
        w.u32(3);
        w.bytes(&[1, 2, 3]);
        w.skippable(0x0309_3007, &u32::MAX.to_le_bytes());
        w.u32(0x0309_300E);
        w.u32(u32::MAX);
        w.u32(0x0309_3011);
        w.u32(0x0309_3014);
        w.u32(10);
        w.u32(times.len() as u32);
        let mut ids = IdWriter::default();
        for (i, &t) in times.iter().enumerate() {
            w.u32(i as u32 + 1);
            w.u32(CLASS_GHOST);
            encode_ghost(&ghost(t, "uid"), &mut w, &mut ids).unwrap();
            w.u32(FACADE);
        }
        w.u32(0);
        w.u32(0);
        w.u32(0x0309_3015);
        w.u32(u32::MAX);
        w.u32(FACADE);
        Container { version: 6, format: *b"BUCR", class_id: 0x0309_3000, header_chunks: Vec::new(), num_nodes: 5, body: w.out }
            .write()
            .unwrap()
    }

    #[test]
    fn reads_every_ghost_and_extracts_one() {
        let bytes = campaign_like(&[1000, 1500, 2000, 3000]);
        let file = ReplayFile::parse(&bytes).unwrap();
        assert_eq!(file.ghost_count(), 4);
        let times: Vec<_> = file.ghosts().map(|g| g.race_time_ms.unwrap()).collect();
        assert_eq!(times, [1000, 1500, 2000, 3000]);
        assert_eq!(file.medal_ghost(crate::file::Medal::Bronze), Some(3));
        assert!(file.ghost_at(4).is_none());
        for (n, &time) in times.iter().enumerate() {
            let one = ReplayFile::parse(&single_ghost_replay(&bytes, n).unwrap()).unwrap();
            assert_eq!(one.ghost_count(), 1);
            assert_eq!(one.ghost.race_time_ms, Some(time));
            assert_eq!(one.ghost.nickname, "Nick");
            assert_eq!(one.ghost.samples.as_ref().unwrap().count(), 3);
            assert_eq!(one.ghost.inputs.as_ref().unwrap().duration_ms, time);
        }
    }

    #[test]
    fn sample_buffer_with_trailing_samples_is_cut_to_the_run() {
        // 5 samples of the run, then 2 of another attempt: `count` 2, `first` = 5 * 61 bytes.
        let mut a = Writer::new();
        a.u32(crate::file::CLASS_VEHICLE_CAR);
        a.u32(1);
        a.u32(0);
        a.u32(100);
        a.u32(9);
        a.u32(7 * 61);
        a.bytes(&vec![1u8; 7 * 61]);
        a.u32(2);
        a.u32(5 * 61);
        a.u32(61);
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&a.out).unwrap();
        let z = z.finish().unwrap();
        let mut g = Writer::new();
        g.u32(0x0303_F005);
        g.u32(a.out.len() as u32);
        g.u32(z.len() as u32);
        g.bytes(&z);
        g.u32(FACADE);
        let mut r = crate::gbx::Reader::new(&g.out);
        let mut ids = crate::gbx::IdReader::default();
        let rec = crate::file::parse_ghost(&mut r, &mut ids).unwrap();
        let s = rec.samples.unwrap();
        assert_eq!((s.count(), s.trailing_samples), (5, 2));
    }
}
