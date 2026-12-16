//! Real campaign tracks (read-only). Run with `--ignored`; folder from `TMF_CAMPAIGNS_DIR`.

use tmf_gbx::challenge_parameters;

fn campaigns() -> std::path::PathBuf {
    tmf_paths::campaigns_dir().expect("campaigns folder: set TMF_CAMPAIGNS_DIR or TMF_PACKS")
}

fn header_attr(bytes: &[u8], key: &str) -> Option<u32> {
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(256 * 1024)]).into_owned();
    let at = text.find(&format!("{key}=\""))? + key.len() + 2;
    text[at..].split('"').next()?.parse().ok()
}

fn challenge_files(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let path = e.path();
        if path.is_dir() {
            out.extend(challenge_files(&path));
        } else if path.to_string_lossy().to_ascii_lowercase().ends_with(".challenge.gbx") {
            out.push(path);
        }
    }
    out.sort();
    out
}

#[test]
#[ignore = "needs game data"]
fn campaign_parameters_match_the_header() {
    let mut checked = 0;
    for mode in ["Platform", "Stunts", "Race", "Puzzle"] {
        let dir = campaigns().join("United").join(mode);
        for path in challenge_files(&dir) {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let bytes = std::fs::read(&path).unwrap();
            let p = challenge_parameters(&bytes).unwrap().unwrap_or_else(|| panic!("{name}: no parameters"));
            eprintln!("{mode:9} {name:28} time_limit={:>7} author_score={}", p.time_limit_ms, p.author_score);
            assert_eq!(Some(p.author_score), header_attr(&bytes, "authorscore"), "{name}");
            checked += 1;
        }
    }
    assert!(checked >= 80, "{checked} tracks");
}
