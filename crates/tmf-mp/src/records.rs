//! The best times of a server on each of its tracks. Only finishes the server has driven again itself get in.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const PER_TRACK: usize = 10;
/// More than a server can have at once; tracks come and go.
const TRACKS: usize = 4 * crate::admin::MAX_TRACKS;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// The player's key as text: one row for each.
    pub id: String,
    pub name: String,
    pub time_ms: u32,
}

/// By the checksum of the track as text, the best first.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Records(BTreeMap<String, Vec<Record>>);

impl Records {
    pub fn of(&self, track: &str) -> &[Record] {
        self.0.get(track).map_or(&[], Vec::as_slice)
    }

    /// `false`: not among the best, or the player was as fast before.
    pub fn add(&mut self, track: &str, new: Record) -> bool {
        if self.0.len() >= TRACKS && !self.0.contains_key(track) {
            return false;
        }
        let all = self.0.entry(track.into()).or_default();
        if all.iter().any(|r| r.id == new.id && r.time_ms <= new.time_ms) {
            return false;
        }
        all.retain(|r| r.id != new.id);
        // Who was there first stays in front.
        let at = all.partition_point(|r| r.time_ms <= new.time_ms);
        all.insert(at, new);
        all.truncate(PER_TRACK);
        at < PER_TRACK
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_best_ten_and_everybody_once() {
        let mut r = Records::default();
        let time = |id: &str, time_ms: u32| Record { id: id.into(), name: id.to_uppercase(), time_ms };
        for i in 0..12 {
            assert_eq!(r.add("t", time(&format!("p{i:02}"), 5000 + i * 10)), i < 10);
        }
        assert!(!r.add("t", time("p03", 5030)) && r.add("t", time("p03", 4000)) && r.add("t", time("late", 5000)));
        let names: Vec<&str> = r.of("t").iter().map(|r| r.id.as_str()).collect();
        assert_eq!(names, ["p03", "p00", "late", "p01", "p02", "p04", "p05", "p06", "p07", "p08"]);
        assert!(r.of("other").is_empty());
        let text = serde_json::to_string(&r).unwrap();
        assert_eq!(serde_json::from_str::<Records>(&text).unwrap(), r);
    }
}
