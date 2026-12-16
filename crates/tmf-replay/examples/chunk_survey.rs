//! `chunk_survey <list.txt | file...>`: one tab-separated line per replay with the ghost chunks whose
//! meaning is not fully known (0x03092012, 0x03092017, 0x03092019 tail, sample count), for comparing
//! many game replays. A `.txt` argument is a list of paths, one per line.

use std::path::PathBuf;

use tmf_replay::file::ReplayFile;

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn xml_attr<'a>(xml: &'a str, key: &str) -> &'a str {
    let k = format!("{key}=\"");
    xml.find(&k).map_or("", |i| {
        let rest = &xml[i + k.len()..];
        &rest[..rest.find('"').unwrap_or(0)]
    })
}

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
        let r = match ReplayFile::read_path(&p) {
            Ok(r) => r,
            Err(e) => {
                println!("{}\tERR\t{e}", p.display());
                continue;
            }
        };
        let g = &r.ghost;
        let xml = r.xml.clone().unwrap_or_default();
        let raw = |id: u32| g.raw_chunk(id).map(hex).unwrap_or_else(|| "-".into());
        let (n, period) = g.samples.as_ref().map_or((0, 0), |s| (s.count(), s.period_ms));
        let inp = g.inputs.as_ref();
        println!(
            "{}\texever={}\tmap={}\ttime={:?}\tcps={}\tstunt={:?}\tuid={}\tlogin={}\t2010={}\t2012={}\t200C={}\t2013={}\t2014={}\t2009={}\tsamples={}x{}\tpad={}\ttailA={:?}\ttailB={}\ttailC={:?}\tseed={:#x}\tver={}\t2017={}\tchunks={}",
            p.display(),
            xml_attr(&xml, "exever"),
            r.info.as_ref().map(|i| i.map.id.as_str().to_string()).unwrap_or_default(),
            g.race_time_ms,
            g.checkpoints.len(),
            g.stunt_score,
            g.map_uid,
            g.login,
            String::from_utf8_lossy(g.raw_chunk(0x0309_2010).unwrap_or(b"-")),
            raw(0x0309_2012),
            raw(0x0309_200C),
            raw(0x0309_2013),
            raw(0x0309_2014),
            raw(0x0309_2009),
            n,
            period,
            g.race_time_ms.map_or(-1, |t| (n as i64) * i64::from(period) - i64::from(t)),
            inp.map(|i| i.tail_string_a.as_str()).unwrap_or(""),
            inp.map(|i| hex(&i.tail_bytes)).unwrap_or_default(),
            inp.map(|i| i.tail_string_b.as_str()).unwrap_or(""),
            inp.map_or(0, |i| i.validation_seed),
            inp.map_or(0, |i| i.version),
            raw(0x0309_2017),
            g.chunk_ids.iter().map(|c| format!("{:03x}", c & 0xFFF)).collect::<Vec<_>>().join(","),
        );
    }
}
