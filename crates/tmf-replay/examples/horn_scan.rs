//! `horn_scan <list.txt> [max]`: replays (one path per line) whose input stream has the action "Horn", with the
//! horn events (race time ms, value) and the names of all actions.

use tmf_replay::ReplayFile;
use tmf_replay::file::INPUT_TIME_BASE_MS;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let max: usize = a.get(1).map_or(5, |s| s.parse().unwrap());
    let list = std::fs::read_to_string(&a[0]).unwrap();
    let (mut seen, mut hits) = (0, 0);
    for path in list.lines().filter(|l| !l.trim().is_empty()) {
        seen += 1;
        let Ok(file) = ReplayFile::read_path(path.as_ref()) else { continue };
        let Some(inputs) = file.ghost.inputs else { continue };
        let Some(horn) = inputs.actions.iter().position(|n| n == "Horn") else { continue };
        let events: Vec<(i64, u32)> = inputs
            .events
            .iter()
            .filter(|e| usize::from(e.action) == horn)
            .map(|e| (i64::from(e.time_ms) - i64::from(INPUT_TIME_BASE_MS), e.value))
            .collect();
        println!("{path}\n  actions {:?}\n  horn {:?}", inputs.actions, events);
        hits += 1;
        if hits >= max {
            break;
        }
    }
    println!("checked {seen}, with horn {hits}");
}
