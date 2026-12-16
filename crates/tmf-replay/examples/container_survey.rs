//! `container_survey <list.txt | file...>`: one tab-separated line per replay with the container
//! level (GBX format bytes, header chunk table, header info version, node count, body chunk ids and
//! tail) and the header XML, for comparing our files with the game's. A `.txt` argument is a list
//! of paths, one per line.

use std::path::PathBuf;

use tmf_replay::file::ReplayFile;
use tmf_replay::gbx::Container;

fn main() {
    let mut paths = Vec::new();
    for a in std::env::args().skip(1) {
        if a.ends_with(".txt") {
            let list = std::fs::read_to_string(&a).unwrap();
            paths.extend(list.lines().filter(|l| !l.trim().is_empty()).map(|l| PathBuf::from(l.trim())));
        } else {
            paths.push(PathBuf::from(a));
        }
    }
    for p in paths {
        let Ok(bytes) = std::fs::read(&p) else {
            println!("{}\tERR\tread", p.display());
            continue;
        };
        let c = match Container::parse(&bytes) {
            Ok(c) => c,
            Err(e) => {
                println!("{}\tERR\t{e}", p.display());
                continue;
            }
        };
        let headers: Vec<String> = c
            .header_chunks
            .iter()
            .map(|h| format!("{:08x}{}", h.id, if h.heavy { "h" } else { "" }))
            .collect();
        let info_version = c.header_chunk(0x0309_3000).and_then(|h| h.data.get(..4)).map_or(0, |v| {
            u32::from_le_bytes(v.try_into().unwrap())
        });
        let (body, tail, xml, f001) = match ReplayFile::parse(&bytes) {
            Ok(r) => (
                r.body_chunk_ids.iter().map(|id| format!("{id:08x}")).collect::<Vec<_>>().join(","),
                r.body_tail.len(),
                r.xml.clone().unwrap_or_default(),
                r.ghost.raw_chunk(0x0304_F001).map_or_else(|| "-".into(), |p| p.iter().map(|b| format!("{b:02x}")).collect()),
            ),
            Err(e) => (format!("ERR {e}"), 0, String::new(), String::new()),
        };
        println!(
            "{}\tfmt={}\tclass={:08x}\theaders={}\tinfo_v={}\tnodes={}\tbody={}\ttail={}\tf001={}\txml={}",
            p.display(),
            String::from_utf8_lossy(&c.format),
            c.class_id,
            headers.join(","),
            info_version,
            c.num_nodes,
            body,
            tail,
            f001,
            xml.replace(['\t', '\n', '\r'], " ")
        );
    }
}
