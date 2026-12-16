//! Reads every pack file and counts the ones that fail, per class, in two passes:
//! 1. without feedback (`PackSet::read_ref`): encrypted GBX files whose class needs parser feedback fail here by design;
//! 2. for those, with the feedback of the generic node reader (`tmf_gbx::archive::decode_file`, Adler-32 of the zlib
//!    stream verified, so a wrong or missing feedback value cannot pass). Files whose node classes the reader has no
//!    chunk parser for stop early and stay in the list; menu classes are read by `tmf-menu` (`menu-dump --all`).
use std::collections::BTreeMap;

fn main() {
    let dir = std::env::args().nth(1).map(std::path::PathBuf::from).or_else(|| tmf_paths::find_packs(None)).expect("packs dir");
    let set = tmf_pak::PackSet::open(&dir).unwrap();
    let (mut total, mut bad, mut encrypted, mut rescued) = (0usize, 0usize, 0usize, 0usize);
    let mut per_class: BTreeMap<u32, (usize, usize, String)> = BTreeMap::new();
    let mut still: BTreeMap<u32, (usize, usize, String, String)> = BTreeMap::new();
    for e in set.list() {
        total += 1;
        encrypted += usize::from(e.desc.is_encrypted());
        let ok = set.read_ref(e.file_ref).is_ok();
        let c = per_class.entry(e.class_id).or_insert((0, 0, e.path.to_string()));
        c.0 += 1;
        if ok {
            continue;
        }
        bad += 1;
        c.1 += 1;
        let r = set.open_stream_ref(e.file_ref).map_err(|e| e.to_string()).and_then(|s| tmf_gbx::archive::decode_file(s).map_err(|e| e.to_string()));
        match r {
            Ok(_) => rescued += 1,
            Err(why) => {
                let s = still.entry(e.class_id).or_insert((0, 0, e.path.to_string(), why));
                s.0 += 1;
            }
        }
    }
    println!("files {total}, encrypted {encrypted}, failing without feedback {bad}");
    for (class, (n, f, example)) in per_class.iter().filter(|(_, v)| v.1 > 0) {
        println!("  {class:08x} {} of {n} fail, e.g. {example}", f);
    }
    println!("readable with the feedback reader (checksum verified): {rescued} of {bad}; still failing {}", bad - rescued);
    for (class, (n, _, example, why)) in &still {
        println!("  {class:08x} {n}x, e.g. {example}: {why:.100}");
    }
}
