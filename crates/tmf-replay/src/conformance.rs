//! Structural checks of `.Replay.Gbx` files against what the game writes (FUNKTIONSUMFANG 7.11).
//!
//! We cannot run the game, so a written replay is held to two things instead:
//! - [`differences`]: the container shape equals a game replay of the same track (GBX format,
//!   header chunk table, header version, XML element/attribute shape, node count, body and ghost
//!   chunk order, sample layout, body tail). Values (times, names, ids) are not compared.
//! - [`consistency`]: the redundant fields inside one file agree (header, XML, ghost, checkpoints,
//!   input stream, samples, embedded map). Checked with `examples/conformance.rs` on the user's
//!   corpus: 8438 of 8440 game replays satisfy every rule; the two others are autosaves whose last
//!   checkpoint is not the finish (one named "Multilap bug").

use crate::file::{CLASS_VEHICLE_CAR, ReplayFile};
use crate::gbx::{Container, Reader, Result, SKIP, normalize_class};

/// Shape of one replay file, without its values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Structure {
    pub format: [u8; 4],
    pub class_id: u32,
    /// Header chunk ids with their "heavy" flag.
    pub header_chunks: Vec<(u32, bool)>,
    /// Version field of header chunk 0x03093000.
    pub info_version: u32,
    /// Header XML with every attribute value emptied.
    pub xml_shape: String,
    pub num_nodes: u32,
    pub body_chunks: Vec<u32>,
    /// Payloads of the skippable body chunks before the ghosts (0x03093007).
    pub body_skippable: Vec<(u32, Vec<u8>)>,
    /// Version and ghost count of 0x03093014.
    pub ghost_list: (u32, u32),
    pub ghost_chunks: Vec<u32>,
    /// (sample class, period ms, state version, sample size).
    pub sample_layout: Option<(u32, u32, u32, u32)>,
    pub body_tail: Vec<u8>,
}

pub fn structure(bytes: &[u8]) -> Result<Structure> {
    let c = Container::parse(bytes)?;
    let file = ReplayFile::parse(bytes)?;
    let info_version = c
        .header_chunk(0x0309_3000)
        .and_then(|h| h.data.get(..4))
        .map_or(0, |v| u32::from_le_bytes(v.try_into().unwrap()));
    let mut r = Reader::new(&c.body);
    let mut body_skippable = Vec::new();
    loop {
        let id = normalize_class(r.u32()?);
        if id == 0x0309_3002 {
            let n = r.u32()? as usize;
            r.take(n)?;
        } else if id == 0x0309_3014 {
            break;
        } else if r.peek_u32()? == SKIP {
            r.u32()?;
            let n = r.u32()? as usize;
            body_skippable.push((id, r.take(n)?.to_vec()));
        } else {
            break;
        }
    }
    let ghost_list = (r.u32()?, r.u32()?);
    Ok(Structure {
        format: c.format,
        class_id: normalize_class(c.class_id),
        header_chunks: c.header_chunks.iter().map(|h| (normalize_class(h.id), h.heavy)).collect(),
        info_version,
        xml_shape: xml_shape(file.xml.as_deref().unwrap_or("")),
        num_nodes: c.num_nodes,
        body_chunks: file.body_chunk_ids.clone(),
        body_skippable,
        ghost_list,
        ghost_chunks: file.ghost.chunk_ids.clone(),
        sample_layout: file.ghost.samples.as_ref().map(|s| (s.class_id, s.period_ms, s.state_version, s.sample_size)),
        body_tail: file.body_tail.clone(),
    })
}

/// The XML with attribute values removed (`a="x"` becomes `a=""`).
pub fn xml_shape(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut in_value = false;
    for c in xml.chars() {
        if c == '"' {
            in_value = !in_value;
            out.push(c);
        } else if !in_value {
            out.push(c);
        }
    }
    out
}

/// Where `ours` is shaped differently from `game` (empty: same shape).
pub fn differences(game: &Structure, ours: &Structure) -> Vec<String> {
    let mut d = Vec::new();
    let mut cmp = |what: &str, a: String, b: String| {
        if a != b {
            d.push(format!("{what}: game {a}, ours {b}"));
        }
    };
    cmp("GBX format", String::from_utf8_lossy(&game.format).into(), String::from_utf8_lossy(&ours.format).into());
    cmp("class", format!("{:08x}", game.class_id), format!("{:08x}", ours.class_id));
    cmp("header chunks", hex_flags(&game.header_chunks), hex_flags(&ours.header_chunks));
    cmp("header version", game.info_version.to_string(), ours.info_version.to_string());
    cmp("XML shape", game.xml_shape.clone(), ours.xml_shape.clone());
    cmp("nodes", game.num_nodes.to_string(), ours.num_nodes.to_string());
    cmp("body chunks", hex_list(&game.body_chunks), hex_list(&ours.body_chunks));
    cmp("body skippable chunks", format!("{:02x?}", game.body_skippable), format!("{:02x?}", ours.body_skippable));
    cmp("ghost list", format!("{:?}", game.ghost_list), format!("{:?}", ours.ghost_list));
    cmp("ghost chunks", hex_list(&game.ghost_chunks), hex_list(&ours.ghost_chunks));
    cmp("sample layout", format!("{:x?}", game.sample_layout), format!("{:x?}", ours.sample_layout));
    cmp("body tail", format!("{:02x?}", game.body_tail), format!("{:02x?}", ours.body_tail));
    d
}

fn hex_list(ids: &[u32]) -> String {
    ids.iter().map(|i| format!("{i:08x}")).collect::<Vec<_>>().join(",")
}

fn hex_flags(ids: &[(u32, bool)]) -> String {
    ids.iter().map(|(i, h)| format!("{i:08x}{}", if *h { "h" } else { "" })).collect::<Vec<_>>().join(",")
}

fn xml_attr<'a>(xml: &'a str, key: &str) -> Option<&'a str> {
    let k = format!(" {key}=\"");
    let i = xml.find(&k)? + k.len();
    let rest = &xml[i..];
    Some(&rest[..rest.find('"')?])
}

/// Contradictions between the redundant fields of one file (empty: consistent). Unfinished runs
/// (no finish time) are only checked for what they carry.
pub fn consistency(bytes: &[u8]) -> Result<Vec<String>> {
    let f = ReplayFile::parse(bytes)?;
    let mut p = Vec::new();
    let g = &f.ghost;
    let xml = f.xml.as_deref().unwrap_or("");
    let info = f.info.as_ref();
    let map = f.map_info()?;

    let header_time = info.and_then(|i| i.time_ms);
    if header_time != g.race_time_ms {
        p.push(format!("header time {header_time:?} != ghost time {:?}", g.race_time_ms));
    }
    let xml_best = xml_attr(xml, "best").and_then(|v| v.parse::<i64>().ok());
    let expected_best = g.race_time_ms.map_or(-1, i64::from);
    if xml_best != Some(expected_best) && !(xml_best == Some(-1) && g.race_time_ms.is_none()) {
        p.push(format!("XML best {xml_best:?} != ghost time {:?}", g.race_time_ms));
    }
    if let Some(i) = info
        && i.map.id.as_str() != map.uid()
    {
        p.push(format!("header map {} != embedded map {}", i.map.id.as_str(), map.uid()));
    }
    if xml_attr(xml, "uid") != Some(map.uid()) {
        p.push(format!("XML challenge {:?} != embedded map {}", xml_attr(xml, "uid"), map.uid()));
    }
    let xml_respawns = xml_attr(xml, "respawns").and_then(|v| v.parse::<u32>().ok());
    if xml_respawns != g.respawns.or(Some(0)) {
        p.push(format!("XML respawns {xml_respawns:?} != ghost {:?}", g.respawns));
    }
    // No rule for the stunt score: in 14 author replays of Nadeo's StarTracks and a community
    // campaign the XML value is higher than the ghost's.
    if xml_attr(xml, "stuntscore").and_then(|v| v.parse::<u32>().ok()).is_none() {
        p.push("XML stuntscore missing".into());
    }
    // 0 in the author replays shipped with some campaigns.
    if !matches!(xml_attr(xml, "validable"), Some("0" | "1")) {
        p.push(format!("XML validable {:?}", xml_attr(xml, "validable")));
    }
    if let Some(i) = info
        && i.login != g.login
    {
        p.push(format!("header login {:?} != ghost login {:?}", i.login, g.login));
    }

    // The game stores u32::MAX for some checkpoints (seen on stunt, platform and kacky tracks).
    let cps: Vec<u32> = g.checkpoints.iter().map(|c| c.0).filter(|&t| t != u32::MAX).collect();
    if cps.windows(2).any(|w| w[0] > w[1]) {
        p.push(format!("checkpoints not ascending: {cps:?}"));
    }
    if let Some(t) = g.race_time_ms
        && !cps.is_empty()
        && cps.last() != Some(&t)
    {
        p.push(format!("last checkpoint {:?} != finish {t}", cps.last()));
    }

    if let Some(inp) = &g.inputs {
        if let Some(t) = g.race_time_ms
            && inp.duration_ms != t
        {
            p.push(format!("input duration {} != finish {t}", inp.duration_ms));
        }
        if inp.events.windows(2).any(|w| w[0].time_ms > w[1].time_ms) {
            p.push("input events not in time order".into());
        }
        if let Some(e) = inp.events.iter().find(|e| e.action as usize >= inp.actions.len()) {
            p.push(format!("input event names action {} of {}", e.action, inp.actions.len()));
        }
    } else {
        p.push("no input stream (0x03092019)".into());
    }

    match &g.samples {
        None => p.push("no ghost samples (0x0303F005)".into()),
        Some(s) => {
            if s.class_id != CLASS_VEHICLE_CAR {
                p.push(format!("sample class {:08x}", s.class_id));
            }
            if s.period_ms == 0 {
                p.push("sample period 0".into());
            } else if let Some(t) = g.race_time_ms
                && (s.count() as u64) * u64::from(s.period_ms) < u64::from(t)
            {
                p.push(format!("{} samples x {} ms end before the finish {t}", s.count(), s.period_ms));
            }
        }
    }
    if g.vehicle.is_none() {
        p.push("no vehicle (0x03092018)".into());
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_shape_drops_values() {
        assert_eq!(
            xml_shape(r#"<header type="replay" version="TMr.7"><times best="1" respawns="0"/></header>"#),
            r#"<header type="" version=""><times best="" respawns=""/></header>"#
        );
        assert_eq!(xml_attr(r#"<times best="48690" respawns="2"/>"#, "respawns"), Some("2"));
    }
}
