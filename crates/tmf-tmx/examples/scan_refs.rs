//! Lists the tracks below a folder that carry a mod pack or custom music reference (read only).
//! `cargo run --release -p tmf-tmx --example scan_refs -- <folder>`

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

fn main() {
    let root = std::env::args().nth(1).expect("folder");
    let mut files = Vec::new();
    walk(Path::new(&root), &mut files);
    let (mut n, mut packs, mut music_url, mut music) = (0, 0, 0, 0);
    for f in &files {
        let Ok(bytes) = std::fs::read(f) else { continue };
        n += 1;
        if let Ok(Some(m)) = tmf_tmx::mod_pack_ref(&bytes) {
            packs += 1;
            println!("MODPACK {} | path={} | url={} | checksum={}", f.display(), m.path, m.url, m.checksum.is_some());
        }
        if let Ok(Some(m)) = tmf_gbx::custom_music(&bytes) {
            music += 1;
            if !m.url.is_empty() {
                music_url += 1;
                println!("MUSIC {} | path={} | url={}", f.display(), m.path, m.url);
            }
        }
    }
    println!("{n} tracks, {packs} with mod pack, {music} with music, {music_url} with music URL");
}
