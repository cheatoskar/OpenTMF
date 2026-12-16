//! Real campaign tracks (read-only). Run with `--ignored`; folder from `TMF_CAMPAIGNS_DIR`.

use tmf_rules::{ChallengeRules, GameMode};

fn files(mode: &str) -> Vec<std::path::PathBuf> {
    let root = tmf_paths::campaigns_dir().expect("campaigns folder: set TMF_CAMPAIGNS_DIR or TMF_PACKS");
    let mut out = Vec::new();
    let mut stack = vec![std::path::Path::new(&root).join("United").join(mode)];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.to_string_lossy().to_ascii_lowercase().ends_with(".challenge.gbx") {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

#[test]
#[ignore = "needs game data"]
fn stunts_get_a_time_limit_and_other_modes_do_not() {
    for mode in ["Stunts", "Platform", "Race", "Puzzle"] {
        let paths = files(mode);
        assert!(!paths.is_empty(), "{mode}");
        for p in paths {
            let r = ChallengeRules::from_challenge_gbx(&std::fs::read(&p).unwrap()).unwrap();
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            eprintln!("{:?} {name} limit={:?} medals={:?}", r.mode, r.time_limit_ms, r.medals);
            if r.mode == GameMode::Stunts {
                let ms = r.time_limit_ms.unwrap_or_else(|| panic!("{name}: no limit"));
                assert!((20_000..=120_000).contains(&ms) && ms.is_multiple_of(5000), "{name}: {ms}");
            } else {
                assert_eq!(r.time_limit_ms, None, "{name}");
            }
            if r.mode == GameMode::Platform {
                assert_eq!((r.medals.gold, r.medals.author), (Some(0), Some(0)), "{name}");
            }
        }
    }
}
