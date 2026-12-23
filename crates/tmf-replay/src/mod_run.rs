//! Replays of races with game modes. The modes act on the cars from outside, so the inputs alone do not give the run
//! again: the file carries the whole record of the race (`tmf_modes::run`) in a chunk of its own.
//!
//! To everybody else the file is a replay of an unfinished run without inputs: no time in the header, `validable="0"`,
//! no race time and no input in any ghost. No validation can succeed and no list takes it for a record. The header XML
//! names the modes, so that a file browser needs to read no more than the header.

use std::io::{Read as _, Write as _};

use crate::file::ReplayFile;
use crate::gbx::{FACADE, FormatError, Reader, Result, SKIP, err};

/// Skippable, of a class the game does not have.
pub const CHUNK: u32 = 0x4F54_5201;
const PACKING: u32 = 1;
/// Largest unpacked record.
const MAX_RECORD: u64 = 192 << 20;
const TAG: &str = "<opentmf ";

/// What the header says about the race.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModNote {
    /// Version of the client that wrote the file.
    pub client: String,
    /// Names of the modes with spaces between them.
    pub modes: String,
    /// Finish time of the first player; it is no record.
    pub time_ms: Option<u32>,
}

impl ModNote {
    #[cfg(feature = "physics")]
    pub(crate) fn to_xml(&self) -> String {
        let e = crate::writer::xml_escape;
        let time = self.time_ms.map(|t| format!(" time=\"{t}\"")).unwrap_or_default();
        format!("{TAG}version=\"{}\" mods=\"{}\"{time}/>", e(&self.client), e(&self.modes))
    }

    /// From the header XML of a replay; `None`: an ordinary one.
    pub fn of_xml(xml: &str) -> Option<ModNote> {
        let tag = &xml[xml.find(TAG)? + TAG.len()..];
        let tag = &tag[..tag.find('>')?];
        let attr = |name: &str| {
            let v = &tag[tag.find(&format!("{name}=\""))? + name.len() + 2..];
            Some(v[..v.find('"')?].chars().take(256).collect::<String>())
        };
        Some(ModNote { client: attr("version").unwrap_or_default(), modes: attr("mods").unwrap_or_default(), time_ms: attr("time").and_then(|t| t.parse().ok()) })
    }
}

/// Whether the file is the replay of a race with game modes, by its header or its content.
pub fn is_mod_run(file: &ReplayFile) -> bool {
    file.xml.as_deref().is_some_and(|x| x.contains(TAG)) || chunk(file).is_some()
}

/// The record in the file, unpacked; `None`: an ordinary replay.
pub fn record(file: &ReplayFile) -> Option<Result<Vec<u8>>> {
    chunk(file).map(unpack)
}

fn chunk(file: &ReplayFile) -> Option<&[u8]> {
    let mut r = Reader::new(&file.body_tail);
    // The end of the ghost list.
    r.take(8).ok()?;
    loop {
        match r.u32().ok()? {
            FACADE => return None,
            0x0309_3015 => {
                r.u32().ok()?;
            }
            id => {
                if r.u32().ok()? != SKIP {
                    return None;
                }
                let n = r.u32().ok()? as usize;
                let payload = r.take(n).ok()?;
                if id == CHUNK {
                    return Some(payload);
                }
            }
        }
    }
}

#[cfg_attr(not(feature = "physics"), allow(dead_code))]
pub(crate) fn pack(record: &[u8]) -> Result<Vec<u8>> {
    let broken = |e: std::io::Error| FormatError(format!("zlib: {e}"));
    if record.len() as u64 > MAX_RECORD {
        return err("the race is too long for a replay");
    }
    let mut z = flate2::write::ZlibEncoder::new(PACKING.to_le_bytes().to_vec(), flate2::Compression::new(4));
    z.write_all(record).map_err(broken)?;
    z.finish().map_err(broken)
}

fn unpack(payload: &[u8]) -> Result<Vec<u8>> {
    let mut r = Reader::new(payload);
    if r.u32()? != PACKING {
        return err("the replay needs a newer version of OpenTMF");
    }
    let mut out = Vec::new();
    // One byte more than allowed tells a file that is too large from one that just fits.
    let n = flate2::read::ZlibDecoder::new(r.rest()).take(MAX_RECORD + 1).read_to_end(&mut out);
    n.map_err(|e| FormatError(format!("zlib: {e}")))?;
    if out.len() as u64 > MAX_RECORD {
        return err("the record of the race is too large");
    }
    Ok(out)
}

#[cfg(all(test, feature = "physics"))]
mod tests {
    use super::*;
    use crate::ghost::GhostTick;
    use crate::gbx::{Container, Id, Ident};
    use crate::{MapInfo, Player, RunData, default_vehicle, write_replay};

    fn run(name: &str) -> RunData {
        let map = MapInfo {
            ident: Ident { id: Id::Name("uid".into()), collection: Id::Name("Stadium".into()), author: Id::Name("a".into()) },
            name: "m".into(),
        };
        RunData {
            challenge: vec![1, 2, 3, 4],
            map,
            vehicle: default_vehicle("Stadium"),
            player: Player { nickname: name.into(), login: String::new(), ..Player::default() },
            events: Vec::new(),
            finish_ms: Some(48_690),
            end_ms: 48_690,
            checkpoints: vec![1000, 48_690],
            respawns: 1,
            stunt_score: 7,
            samples: vec![GhostTick::default(); 20],
        }
    }

    fn note() -> ModNote {
        ModNote { client: "0.4.0".into(), modes: "portal items".into(), time_ms: Some(48_690) }
    }

    #[test]
    fn a_mod_replay_keeps_its_record_and_looks_like_no_valid_run() {
        let record: Vec<u8> = (0..100_000u32).map(|i| (i / 7) as u8).collect();
        for players in 1..=4 {
            let runs: Vec<_> = (0..players).map(|k| run(&format!("P{k}"))).collect();
            let bytes = crate::writer::write_mod_replay(&runs, &note(), &record).unwrap();
            let f = ReplayFile::parse(&bytes).unwrap();
            assert!(is_mod_run(&f));
            assert_eq!(super::record(&f).unwrap().unwrap(), record);
            let xml = f.xml.as_deref().unwrap();
            assert_eq!(ModNote::of_xml(xml), Some(note()));
            assert!(xml.contains("best=\"-1\"") && xml.contains("validable=\"0\""), "{xml}");
            assert_eq!(f.info.as_ref().unwrap().time_ms, None);
            assert_eq!((f.ghost_count(), f.embedded_map.as_slice()), (players, &[1u8, 2, 3, 4][..]));
            for (k, g) in f.ghosts().enumerate() {
                assert_eq!((g.race_time_ms, g.checkpoints.len(), g.nickname.as_str()), (None, 0, format!("P{k}").as_str()));
                assert!(g.inputs.as_ref().is_none_or(|i| i.duration_ms == 0 && i.events.is_empty()));
                assert_eq!(g.samples.as_ref().unwrap().count(), 20);
            }
            // Clients that do not know the chunk show it from the samples.
            assert!(crate::legacy::recorded_only(&f));
        }
    }

    #[test]
    fn an_ordinary_replay_is_none() {
        let f = ReplayFile::parse(&write_replay(&run("P")).unwrap()).unwrap();
        assert!(!is_mod_run(&f) && record(&f).is_none());
        assert_eq!(ModNote::of_xml(f.xml.as_deref().unwrap()), None);
    }

    #[test]
    fn without_the_header_the_chunk_still_marks_it() {
        let bytes = crate::writer::write_mod_replay(&[run("P")], &note(), &[1, 2, 3]).unwrap();
        let mut c = Container::parse(&bytes).unwrap();
        c.header_chunks.truncate(1);
        let f = ReplayFile::parse(&c.write().unwrap()).unwrap();
        assert!(f.xml.is_none() && is_mod_run(&f));
    }

    #[test]
    fn a_bomb_and_a_cut_record_are_refused() {
        let zeros = vec![0u8; 1 << 20];
        let mut z = flate2::write::ZlibEncoder::new(PACKING.to_le_bytes().to_vec(), flate2::Compression::best());
        for _ in 0..(MAX_RECORD >> 20) + 1 {
            z.write_all(&zeros).unwrap();
        }
        let bomb = z.finish().unwrap();
        assert!(bomb.len() < 1 << 20);
        assert!(unpack(&bomb).unwrap_err().to_string().contains("too large"));
        let good = pack(&zeros).unwrap();
        assert_eq!(unpack(&good).unwrap().len(), zeros.len());
        assert!(unpack(&good[..good.len() / 2]).is_err());
        assert!(unpack(&[]).is_err() && unpack(&[9, 0, 0, 0]).unwrap_err().to_string().contains("newer"));
    }

    #[test]
    fn a_note_from_a_strange_file_is_harmless() {
        for xml in ["<opentmf ", "<opentmf >", "<opentmf mods=\"", "<opentmf mods=\"a\" time=\"x\"/>", "<opentmf ä=\"ü"] {
            assert!(ModNote::of_xml(xml).is_none_or(|n| n.time_ms.is_none()));
        }
        let long = format!("<opentmf mods=\"{}\"/>", "ä".repeat(5000));
        assert_eq!(ModNote::of_xml(&long).unwrap().modes.chars().count(), 256);
    }
}
