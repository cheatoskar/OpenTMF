//! Personal bests per challenge UID under `<data dir>/records`, one small text file per track.
//! Only what rating and comparing need is stored (score parts, lap times, best medal); splits are not.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use tmf_rules::{GameMode, Medal, PersonalBest, RunResult};

const VERSION: u32 = 1;

#[derive(Clone, Debug, Default)]
pub struct RecordStore {
    /// `None`: nothing is read or written (automated runs, no data directory).
    dir: Option<PathBuf>,
}

impl RecordStore {
    pub fn new(dir: Option<PathBuf>) -> RecordStore {
        RecordStore { dir }
    }

    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    /// Holds nothing.
    pub fn disabled() -> RecordStore {
        RecordStore { dir: None }
    }

    fn file(&self, uid: &str) -> Option<PathBuf> {
        let ok = !uid.is_empty() && uid.len() <= 64 && uid.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        ok.then(|| self.dir.as_ref().map(|d| d.join(format!("{uid}.rec")))).flatten()
    }

    pub fn load(&self, uid: &str) -> PersonalBest {
        self.file(uid).and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| parse(&t)).unwrap_or_default()
    }

    /// Only the files that exist; the track list asks once instead of once per track.
    pub fn scan(&self) -> HashMap<String, PersonalBest> {
        let mut out = HashMap::new();
        let Some(dir) = &self.dir else { return out };
        let Ok(rd) = std::fs::read_dir(dir) else { return out };
        for e in rd.flatten() {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("rec") {
                continue;
            }
            let Some(uid) = path.file_stem().and_then(|s| s.to_str()) else { continue };
            if let Some(pb) = std::fs::read_to_string(&path).ok().and_then(|t| parse(&t)) {
                out.insert(uid.to_owned(), pb);
            }
        }
        out
    }

    /// Writes next to the target and renames, so a crash never leaves a half-written record.
    pub fn save(&self, uid: &str, pb: &PersonalBest) -> Result<(), String> {
        let Some(file) = self.file(uid) else { return Ok(()) };
        let Some(dir) = file.parent() else { return Ok(()) };
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let tmp = file.with_extension("rec.tmp");
        std::fs::write(&tmp, render(pb)).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &file).map_err(|e| format!("{}: {e}", file.display()))
    }
}

fn medal_id(m: Medal) -> u8 {
    match m {
        Medal::None => 0,
        Medal::Bronze => 1,
        Medal::Silver => 2,
        Medal::Gold => 3,
        Medal::Author => 4,
    }
}

fn medal_from_id(v: u8) -> Medal {
    match v {
        1 => Medal::Bronze,
        2 => Medal::Silver,
        3 => Medal::Gold,
        4 => Medal::Author,
        _ => Medal::None,
    }
}

fn render(pb: &PersonalBest) -> String {
    use std::fmt::Write as _;
    let mut s = format!("version={VERSION}\nmedal={}\n", medal_id(pb.medal));
    if let Some(l) = pb.best_lap_ms {
        let _ = writeln!(s, "best_lap_ms={l}");
    }
    if let Some(r) = &pb.best {
        let _ = writeln!(s, "mode={}", r.mode.header_name());
        if let Some(t) = r.finish_time_ms {
            let _ = writeln!(s, "finish_ms={t}");
        }
        let _ = writeln!(s, "respawns={}", r.respawns);
        if let Some(p) = r.stunts_score {
            let _ = writeln!(s, "stunts={p}");
        }
        let laps: Vec<String> = r.laps.iter().map(u32::to_string).collect();
        let _ = writeln!(s, "laps={}", laps.join(","));
    }
    s
}

fn parse(text: &str) -> Option<PersonalBest> {
    let mut kv: HashMap<&str, &str> = HashMap::new();
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            kv.insert(k.trim(), v.trim());
        }
    }
    if kv.get("version")?.parse::<u32>().ok()? != VERSION {
        return None;
    }
    let num = |k: &str| kv.get(k).and_then(|v| v.parse::<u32>().ok());
    let best = match (kv.get("mode").and_then(|m| GameMode::from_header_name(m)), num("finish_ms")) {
        (Some(mode), Some(t)) => Some(RunResult {
            mode,
            finish_time_ms: Some(t),
            respawns: num("respawns").unwrap_or(0),
            stunts_score: num("stunts"),
            laps: kv.get("laps").map(|l| l.split(',').filter_map(|v| v.trim().parse().ok()).collect()).unwrap_or_default(),
            splits: Vec::new(),
        }),
        _ => None,
    };
    Some(PersonalBest {
        best,
        medal: medal_from_id(num("medal").unwrap_or(0).min(255) as u8),
        best_lap_ms: num("best_lap_ms"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(mode: GameMode, time: u32, respawns: u32, stunts: Option<u32>) -> RunResult {
        RunResult {
            mode,
            finish_time_ms: Some(time),
            respawns,
            stunts_score: stunts,
            laps: vec![31_000, 30_500, 30_100],
            splits: Vec::new(),
        }
    }

    #[test]
    fn text_roundtrip_keeps_score_laps_and_medal() {
        for r in [run(GameMode::Race, 91_600, 0, None), run(GameMode::Platform, 61_340, 2, None), run(GameMode::Stunts, 58_000, 0, Some(151))] {
            let pb = PersonalBest { best: Some(r), medal: Medal::Silver, best_lap_ms: Some(30_100) };
            assert_eq!(parse(&render(&pb)), Some(pb));
        }
        let empty = PersonalBest::default();
        assert_eq!(parse(&render(&empty)), Some(empty));
    }

    #[test]
    fn unknown_version_and_garbage_are_ignored() {
        assert_eq!(parse("version=9\nmedal=3\n"), None);
        assert_eq!(parse("nonsense"), None);
    }

    #[test]
    fn store_saves_loads_and_scans() {
        let dir = std::env::temp_dir().join(format!("tmf-records-test-{}", std::process::id()));
        let store = RecordStore::new(Some(dir.join("records")));
        let pb = PersonalBest { best: Some(run(GameMode::Race, 48_690, 0, None)), medal: Medal::Gold, best_lap_ms: None };
        store.save("AbC_-123", &pb).unwrap();
        assert_eq!(store.load("AbC_-123"), pb);
        assert_eq!(store.load("other"), PersonalBest::default());
        assert_eq!(store.scan().get("AbC_-123"), Some(&pb));
        assert!(!store.scan().contains_key("other"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unsafe_uids_never_reach_the_file_system() {
        let store = RecordStore::new(Some(std::env::temp_dir().join("tmf-records-unsafe")));
        assert!(store.file("../evil").is_none());
        assert!(store.file("a/b").is_none());
        assert!(store.file("").is_none());
        assert!(RecordStore::disabled().file("ok").is_none());
        assert!(store.save("../evil", &PersonalBest::default()).is_ok());
    }
}
