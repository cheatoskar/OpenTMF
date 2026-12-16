//! `skinsurvey <folder>..`: which blocks carry a skin (sign text, image) in real tracks, and what the skin holds.
use std::collections::BTreeMap;
use std::path::Path;

fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.to_string_lossy().to_ascii_lowercase().ends_with(".challenge.gbx") {
            out.push(p);
        }
    }
}

#[derive(Default)]
struct Stat {
    blocks: usize,
    with_text: usize,
    with_image: usize,
    null_skin: usize,
    example_text: String,
    example_image: String,
    chunks: BTreeMap<u32, usize>,
    folders: BTreeMap<String, usize>,
    total: usize,
}

fn main() {
    let mut files = Vec::new();
    for a in std::env::args().skip(1) {
        walk(Path::new(&a), &mut files);
    }
    let mut stats: BTreeMap<String, Stat> = BTreeMap::new();
    let mut totals: BTreeMap<String, usize> = BTreeMap::new();
    let (mut ok, mut bad, mut total_blocks, mut skinned) = (0, 0, 0usize, 0usize);
    for f in &files {
        let Ok(bytes) = std::fs::read(f) else { continue };
        let parsed = tmf_editor::challenge::challenge_bytes(&bytes).and_then(|b| tmf_editor::challenge::Challenge::parse(&b));
        let Ok(c) = parsed else {
            bad += 1;
            continue;
        };
        ok += 1;
        total_blocks += c.blocks.len();
        for b in &c.blocks {
            totals.entry(b.name.clone()).and_modify(|n| *n += 1).or_insert(1usize);
            let Some(s) = &b.skin else { continue };
            if std::env::var("SKIN_DUMP").is_ok_and(|n| n == b.name) && s.class_id != 0 {
                println!("{s:?}");
                std::process::exit(0);
            }
            skinned += 1;
            let st = stats.entry(b.name.clone()).or_default();
            st.blocks += 1;
            *st.chunks.entry(s.chunk).or_default() += 1;
            if s.class_id == 0 {
                st.null_skin += 1;
            }
            if !s.text.is_empty() {
                st.with_text += 1;
                st.example_text = s.text.clone();
            }
            if let Some(p) = &s.pack_desc
                && !p.path.is_empty()
            {
                st.with_image += 1;
                st.example_image = p.path.clone();
                let folder = p.path.rsplit_once('\\').map_or(p.path.as_str(), |x| x.0).to_string();
                *st.folders.entry(folder).or_default() += 1;
            }
        }
    }
    for (n, s) in stats.iter_mut() {
        s.total = totals.get(n).copied().unwrap_or(0);
    }
    println!("{ok} tracks read, {bad} not readable, {total_blocks} blocks, {skinned} with the skin flag");
    for (name, s) in &stats {
        println!(
            "{name}: {}/{} skinned ({} null, {} text, {} image) folders {:?} text {:?}",
            s.blocks, s.total, s.null_skin, s.with_text, s.with_image, s.folders, s.example_text
        );
    }
}
