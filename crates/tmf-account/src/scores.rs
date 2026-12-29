//! The original's score table of a profile (`Scores\<profile>.Scores.Gbx`, `CGamePlayerScore` 0x0308D000), read
//! only: per challenge the best time and the play statistics the profile's statistics page sums up.
//!
//! Layout of chunk 0x0308D004 (`CGamePlayerScore`): login, nickname, the profile's MwId (lookback
//! string), the score version and the scores. One score (version 18 in every
//! known file): the challenge ident (uid, collection, author as lookback strings), best time in ms (`u32::MAX`
//! none), the seconds spent editing, racing and online, resets and finishes (u16),
//! three u32, 16 bytes of league data, three u32, a byte, the challenge name, six u32,
//! and the second set of times and counters. Older versions are not read.

use crate::gbx::{Container, u32_le};
use std::path::{Path, PathBuf};

const CLASS_SCORES: u32 = 0x0308_D000;
const CHUNK_SCORES: u32 = 0x0308_D004;
const SCORE_VERSION: u32 = 18;

/// One challenge of the score table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChallengeScore {
    pub uid: String,
    pub collection: String,
    pub author: String,
    /// Challenge name as stored (with colour codes).
    pub name: String,
    pub best_time_ms: Option<u32>,
    pub edit_s: u32,
    pub race_s: u32,
    pub net_s: u32,
    pub resets: u16,
    pub finishes: u16,
}

impl ChallengeScore {
    /// Seconds spent on the challenge in all three ways (what "most played" ranks by).
    pub fn total_s(&self) -> u32 {
        self.edit_s.saturating_add(self.race_s).saturating_add(self.net_s)
    }
}

/// Totals, maxima and averages as the original builds them for its statistics page. Times in seconds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Edit, race, net, total seconds and resets, finishes.
    pub total: [u64; 6],
    pub max: [u64; 6],
    pub avg: [u64; 6],
    /// Index of the score with the most total, edit, race and net time (`None` when all are 0).
    pub most_played: Option<usize>,
    pub most_edited: Option<usize>,
    pub most_raced: Option<usize>,
    pub most_net: Option<usize>,
    /// Number of challenges in the table (`ChallengesCount`).
    pub challenges: usize,
}

pub const EDIT: usize = 0;
pub const RACE: usize = 1;
pub const NET: usize = 2;
pub const TOTAL: usize = 3;
pub const RESETS: usize = 4;
pub const FINISHES: usize = 5;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlayerScores {
    pub scores: Vec<ChallengeScore>,
}

impl PlayerScores {
    /// `<user dir>\Scores\<profile>.Scores.Gbx` of the first user dir that has it.
    pub fn file_for(user_dirs: &[PathBuf], profile: &str) -> Option<PathBuf> {
        let name = format!("{profile}.Scores.Gbx");
        user_dirs.iter().find_map(|d| {
            let dir = tmf_paths::resolve_ci(d, "Scores")?;
            tmf_paths::resolve_ci(&dir, &name)
        })
    }

    pub fn read(path: &Path) -> Option<PlayerScores> {
        parse(&std::fs::read(path).ok()?)
    }

    /// Best time by track UID.
    pub fn best_times(&self) -> std::collections::HashMap<String, u32> {
        self.scores.iter().filter_map(|c| Some((c.uid.clone(), c.best_time_ms?))).collect()
    }

    pub fn by_uid(&self, uid: &str) -> Option<&ChallengeScore> {
        self.scores.iter().find(|s| s.uid == uid)
    }

    /// Edit and net times over 200000 s count as 0 (see below); the averages divide by the challenges
    /// with any time (total), with edit or race time (edit, race, resets, finishes) and with net time (net, which
    /// the original fills with the race time of those challenges).
    pub fn stats(&self) -> Stats {
        let mut st = Stats { challenges: self.scores.len(), ..Default::default() };
        let (mut n_total, mut n_play, mut n_net) = (0u64, 0u64, 0u64);
        let mut best = [0u64; 4];
        for (i, s) in self.scores.iter().enumerate() {
            // An edit time over the limit clears edit, race, resets and finishes; a net time over it only itself.
            let broken = s.edit_s > 200_000;
            let keep = |v: u64| if broken { 0 } else { v };
            let (edit, race) = (keep(u64::from(s.edit_s)), keep(u64::from(s.race_s)));
            let (resets, finishes) = (keep(u64::from(s.resets)), keep(u64::from(s.finishes)));
            let net = if s.net_s > 200_000 { 0 } else { u64::from(s.net_s) };
            let total = edit + race + net;
            let v = [edit, race, net, total, resets, finishes];
            for k in 0..6 {
                st.total[k] += v[k];
                st.max[k] = st.max[k].max(v[k]);
            }
            for (slot, (value, most)) in [
                (total, &mut st.most_played),
                (edit, &mut st.most_edited),
                (race, &mut st.most_raced),
                (net, &mut st.most_net),
            ]
            .into_iter()
            .enumerate()
            {
                if value > best[slot] {
                    best[slot] = value;
                    *most = Some(i);
                }
            }
            if total != 0 {
                n_total += 1;
                st.avg[TOTAL] += total;
            }
            if edit + race != 0 {
                n_play += 1;
                st.avg[EDIT] += edit;
                st.avg[RACE] += race;
                st.avg[RESETS] += resets;
                st.avg[FINISHES] += finishes;
            }
            if net != 0 {
                n_net += 1;
                st.avg[NET] += race;
            }
        }
        let div = |v: &mut u64, n: u64| *v = if n > 0 { *v / n } else { 0 };
        div(&mut st.avg[TOTAL], n_total);
        for k in [EDIT, RACE, RESETS, FINISHES] {
            div(&mut st.avg[k], n_play);
        }
        div(&mut st.avg[NET], n_net);
        st
    }
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
    seen: Vec<String>,
    lookback_version: bool,
}

impl Reader<'_> {
    fn u32(&mut self) -> Option<u32> {
        let v = u32_le(self.b, self.at)?;
        self.at += 4;
        Some(v)
    }

    fn u16(&mut self) -> Option<u16> {
        let v = u16::from_le_bytes(self.b.get(self.at..self.at + 2)?.try_into().ok()?);
        self.at += 2;
        Some(v)
    }

    fn skip(&mut self, n: usize) -> Option<()> {
        self.b.get(self.at..self.at + n)?;
        self.at += n;
        Some(())
    }

    fn string(&mut self) -> Option<String> {
        let n = self.u32()? as usize;
        if n > 0x10000 {
            return None;
        }
        let s = self.b.get(self.at..self.at + n)?;
        self.at += n;
        Some(String::from_utf8_lossy(s).into_owned())
    }

    /// A lookback string: the first one carries the version (3); new strings have bit 30 or 31 set and index 0,
    /// repeats the 1-based index of an earlier one.
    fn lookback(&mut self) -> Option<String> {
        if !self.lookback_version {
            self.u32()?;
            self.lookback_version = true;
        }
        let v = self.u32()?;
        if v == u32::MAX {
            return Some(String::new());
        }
        if v & 0xC000_0000 == 0 {
            return Some(v.to_string());
        }
        match (v & 0x3FFF_FFFF) as usize {
            0 => {
                let s = self.string()?;
                self.seen.push(s.clone());
                Some(s)
            }
            i => self.seen.get(i - 1).cloned(),
        }
    }
}

pub fn parse(bytes: &[u8]) -> Option<PlayerScores> {
    let c = Container::parse(bytes)?;
    if c.class_id != CLASS_SCORES {
        return None;
    }
    let body = c.body()?;
    let mut r = Reader { b: &body, at: 0, seen: Vec::new(), lookback_version: false };
    if r.u32()? != CHUNK_SCORES {
        return None;
    }
    r.string()?;
    r.string()?;
    r.lookback()?;
    if r.u32()? != SCORE_VERSION {
        return None;
    }
    let n = r.u32()? as usize;
    let mut scores = Vec::with_capacity(n.min(4096));
    for _ in 0..n {
        let uid = r.lookback()?;
        let collection = r.lookback()?;
        let author = r.lookback()?;
        let best = r.u32()?;
        let (edit_s, race_s, net_s) = (r.u32()?, r.u32()?, r.u32()?);
        let (resets, finishes) = (r.u16()?, r.u16()?);
        // Three u32, league data, three u32, a byte.
        r.skip(12 + 16 + 12 + 1)?;
        let name = r.string()?;
        r.skip(24 + 16)?;
        scores.push(ChallengeScore {
            uid,
            collection,
            author,
            name,
            best_time_ms: (best != u32::MAX).then_some(best),
            edit_s,
            race_s,
            net_s,
            resets,
            finishes,
        });
    }
    Some(PlayerScores { scores })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gbx::testing::{file, lp};

    fn score(uid_new: bool, uid: &str, best: u32, race: u32, resets: u16, finishes: u16, name: &str) -> Vec<u8> {
        let mut v = Vec::new();
        if uid_new {
            v.extend(0x8000_0000u32.to_le_bytes());
            v.extend(lp(uid));
        }
        v.extend(0x4000_0000u32.to_le_bytes());
        v.extend(lp("Stadium"));
        v.extend(0x4000_0000u32.to_le_bytes());
        v.extend(lp("Nadeo"));
        for x in [best, 0, race, 0] {
            v.extend(x.to_le_bytes());
        }
        v.extend(resets.to_le_bytes());
        v.extend(finishes.to_le_bytes());
        v.extend([0u8; 41]);
        v.extend(lp(name));
        v.extend([0xffu8; 24]);
        v.extend([0u8; 16]);
        v
    }

    fn sample() -> Vec<u8> {
        let mut body = CHUNK_SCORES.to_le_bytes().to_vec();
        body.extend(lp("p"));
        body.extend(lp("p"));
        body.extend(3u32.to_le_bytes());
        body.extend(0x8000_0000u32.to_le_bytes());
        body.extend(lp("id"));
        body.extend(SCORE_VERSION.to_le_bytes());
        body.extend(2u32.to_le_bytes());
        body.extend(score(true, "U1", 27_880, 22_425, 575, 345, "A06-Obstacle"));
        body.extend(score(true, "U2", u32::MAX, 0, 0, 0, "B12-Race"));
        file(CLASS_SCORES, &[], &body)
    }

    #[test]
    fn reads_best_times_and_counters() {
        let s = parse(&sample()).unwrap();
        assert_eq!(s.scores.len(), 2);
        let a = s.by_uid("U1").unwrap();
        assert_eq!((a.best_time_ms, a.race_s, a.resets, a.finishes, a.name.as_str()), (Some(27_880), 22_425, 575, 345, "A06-Obstacle"));
        assert_eq!((a.collection.as_str(), a.author.as_str()), ("Stadium", "Nadeo"));
        assert_eq!(s.by_uid("U2").unwrap().best_time_ms, None);
    }

    #[test]
    fn stats_follow_compute_stats() {
        let s = parse(&sample()).unwrap();
        let st = s.stats();
        assert_eq!(st.challenges, 2);
        assert_eq!((st.total[RACE], st.total[TOTAL], st.total[RESETS]), (22_425, 22_425, 575));
        assert_eq!((st.avg[RACE], st.avg[FINISHES]), (22_425, 345), "the challenge without time is not averaged");
        assert_eq!((st.most_raced, st.most_played, st.most_edited), (Some(0), Some(0), None));
    }

    #[test]
    fn other_files_are_none() {
        assert!(parse(b"GBX").is_none());
        assert!(parse(&file(0x0308_C000, &[], b"")).is_none());
    }

    /// A copy of a user folder (`TMF_REFERENCE_USER_DIR`, never the live one) against the values its statistics page
    /// shows in the original, given as `TMF_REFERENCE_STATS=challenges,resets,finishes,race_seconds,most_raced`.
    #[test]
    #[ignore = "needs a reference profile copy: TMF_REFERENCE_USER_DIR, TMF_REFERENCE_STATS"]
    fn reference_profile_matches_the_statistics_page() {
        let dir = Path::new(&std::env::var("TMF_REFERENCE_USER_DIR").expect("TMF_REFERENCE_USER_DIR")).join("Scores");
        let expected = std::env::var("TMF_REFERENCE_STATS").expect("TMF_REFERENCE_STATS");
        let e: Vec<&str> = expected.split(',').collect();
        let num = |i: usize| e[i].trim().parse::<u64>().expect("TMF_REFERENCE_STATS number");
        let file = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).find(|p| p.to_string_lossy().ends_with(".Scores.Gbx")).unwrap();
        let s = PlayerScores::read(&file).expect("parse");
        let st = s.stats();
        assert_eq!(st.challenges as u64, num(0));
        assert_eq!((st.total[RESETS] as u64, st.total[FINISHES] as u64), (num(1), num(2)));
        assert_eq!(st.total[RACE] as u64, num(3));
        assert_eq!(s.scores[st.most_raced.unwrap()].name, e[4].trim());
    }
}
