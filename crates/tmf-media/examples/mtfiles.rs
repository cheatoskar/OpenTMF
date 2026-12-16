//! Lists the image and sound files that the clips of challenges name, and where they are found
//! ([`tmf_media::files::locate`]): `mtfiles <folder or file>... [--packs <Packs>]`. Without folders: the user's Tracks.

use std::path::{Path, PathBuf};

use tmf_gbx::mediatracker::Block;

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.to_string_lossy().to_ascii_lowercase().ends_with(".gbx") {
            out.push(p);
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut inputs, mut packs) = (Vec::new(), None);
    while let Some(a) = args.next() {
        if a == "--packs" {
            packs = args.next().map(PathBuf::from);
        } else {
            inputs.push(PathBuf::from(a));
        }
    }
    let packs = tmf_paths::find_packs(packs.as_deref());
    let user = tmf_paths::user_dirs_for(packs.as_deref());
    let roots = tmf_media::files::roots(&user, packs.as_deref().map(tmf_paths::game_dir_of).as_deref());
    if inputs.is_empty() {
        inputs = tmf_paths::tracks_dirs_for(packs.as_deref());
    }
    let mut files = Vec::new();
    for i in &inputs {
        if i.is_dir() { walk(i, &mut files) } else { files.push(i.clone()) }
    }
    let (mut refs, mut found) = (0, 0);
    for f in &files {
        let Ok(bytes) = std::fs::read(f) else { continue };
        let Ok(m) = tmf_gbx::media_clips(&bytes) else { continue };
        let singles = [&m.intro, &m.podium, &m.root, &m.replay].into_iter().flatten();
        let grouped = [&m.in_game, &m.end_race].into_iter().flatten().flat_map(|g| &g.clips);
        for c in singles.chain(grouped) {
            for b in c.tracks.iter().flat_map(|t| &t.blocks) {
                let (kind, path, url) = match b {
                    Block::Image { image, .. } => ("image", image.path.as_str(), image.locator_url.as_str()),
                    Block::Sound(s) => ("sound", s.path(), ""),
                    _ => continue,
                };
                refs += 1;
                let at = tmf_media::files::locate(path, &roots);
                found += usize::from(at.is_some());
                println!(
                    "{} | {kind} {path} | url {url} | {}",
                    f.display(),
                    at.map_or("NOT FOUND".to_string(), |p| p.display().to_string())
                );
            }
        }
    }
    println!("{} files, {refs} file references, {found} found", files.len());
}
