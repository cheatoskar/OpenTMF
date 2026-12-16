//! Local play statistics for the profile's statistics page (`FrameStatistics`), kept in
//! `<data dir>/stats.txt` as `key=value` lines and `track=<ms>\t<runs>\t<name>` lines.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayStats {
    /// Live races started (track loads).
    pub races: u32,
    /// Runs ended without a finish (restart or leaving).
    pub resets: u32,
    pub finishes: u32,
    /// Driven time over all runs.
    pub racing_ms: u64,
    /// Longest single run.
    pub longest_run_ms: u64,
    pub runs: u32,
    /// Time with the client open.
    pub play_ms: u64,
    pub longest_session_ms: u64,
    pub sessions: u32,
    /// Track name -> (driven ms, runs).
    pub tracks: BTreeMap<String, (u64, u32)>,
}

impl PlayStats {
    pub fn parse(text: &str) -> PlayStats {
        let mut s = PlayStats::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let n = || v.trim().parse::<u64>().unwrap_or(0);
            match k.trim() {
                "races" => s.races = n() as u32,
                "resets" => s.resets = n() as u32,
                "finishes" => s.finishes = n() as u32,
                "racing_ms" => s.racing_ms = n(),
                "longest_run_ms" => s.longest_run_ms = n(),
                "runs" => s.runs = n() as u32,
                "play_ms" => s.play_ms = n(),
                "longest_session_ms" => s.longest_session_ms = n(),
                "sessions" => s.sessions = n() as u32,
                "track" => {
                    let mut f = v.splitn(3, '\t');
                    if let (Some(ms), Some(runs), Some(name)) = (f.next(), f.next(), f.next()) {
                        s.tracks.insert(name.to_string(), (ms.parse().unwrap_or(0), runs.parse().unwrap_or(0)));
                    }
                }
                _ => {}
            }
        }
        s
    }

    pub fn to_text(&self) -> String {
        let mut out = format!(
            "races={}\nresets={}\nfinishes={}\nracing_ms={}\nlongest_run_ms={}\nruns={}\nplay_ms={}\nlongest_session_ms={}\nsessions={}\n",
            self.races,
            self.resets,
            self.finishes,
            self.racing_ms,
            self.longest_run_ms,
            self.runs,
            self.play_ms,
            self.longest_session_ms,
            self.sessions
        );
        for (name, (ms, runs)) in &self.tracks {
            out.push_str(&format!("track={ms}\t{runs}\t{}\n", name.replace(['\n', '\t'], " ")));
        }
        out
    }

    /// The track driven longest.
    pub fn most_raced(&self) -> Option<&str> {
        self.tracks.iter().max_by_key(|(_, (ms, _))| *ms).map(|(n, _)| n.as_str())
    }
}

/// The statistics plus where they live; `path == None` (automated runs) never writes.
pub struct StatsStore {
    path: Option<PathBuf>,
    pub stats: PlayStats,
    session_start: Instant,
    /// Play time already added for this session.
    session_counted_ms: u64,
}

impl StatsStore {
    pub fn open(path: Option<PathBuf>) -> StatsStore {
        let mut stats = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| PlayStats::parse(&t)).unwrap_or_default();
        stats.sessions += 1;
        StatsStore { path, stats, session_start: Instant::now(), session_counted_ms: 0 }
    }

    pub fn race_started(&mut self) {
        self.stats.races += 1;
    }

    /// One run ended after `ms` of driving on `track`.
    pub fn run_ended(&mut self, track: &str, ms: u64, finished: bool) {
        if ms == 0 && !finished {
            return;
        }
        let s = &mut self.stats;
        s.runs += 1;
        s.racing_ms += ms;
        s.longest_run_ms = s.longest_run_ms.max(ms);
        if finished {
            s.finishes += 1;
        } else {
            s.resets += 1;
        }
        let t = s.tracks.entry(track.to_string()).or_default();
        t.0 += ms;
        t.1 += 1;
    }

    /// Adds this session's play time so far and writes the file.
    pub fn save(&mut self) {
        let session = self.session_start.elapsed().as_millis() as u64;
        self.stats.play_ms += session - self.session_counted_ms;
        self.session_counted_ms = session;
        self.stats.longest_session_ms = self.stats.longest_session_ms.max(session);
        let Some(p) = &self.path else { return };
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = std::fs::write(p, self.stats.to_text()) {
            eprintln!("statistics not saved: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_roundtrip_and_run_tally() {
        let mut st = StatsStore::open(None);
        st.race_started();
        st.run_ended("A01", 12_000, false);
        st.run_ended("A01", 30_000, true);
        st.run_ended("B02", 0, false);
        st.run_ended("B02", 5_000, true);
        let s = &st.stats;
        assert_eq!((s.races, s.runs, s.resets, s.finishes), (1, 3, 1, 2));
        assert_eq!((s.racing_ms, s.longest_run_ms), (47_000, 30_000));
        assert_eq!(s.most_raced(), Some("A01"));
        assert_eq!(PlayStats::parse(&s.to_text()), *s);
    }
}
