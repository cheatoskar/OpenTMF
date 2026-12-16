//! Medals from the challenge's `<times bronze silver gold authortime authorscore>`.
//!
//! Units per mode, read from the 2008 United campaign headers (21 Platform, 21 Stunts, 21 Puzzle,
//! 147 Race maps): Race/Puzzle thresholds are ms; Platform bronze/silver/gold are respawn counts
//! (always 10/3/0) with `authorscore` 0 respawns plus `authortime`; Stunts thresholds are points
//! (bronze < silver < gold < authorscore) and `authortime` is only the author's run time.

use crate::challenge::GameMode;
use crate::score::Score;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Medal {
    #[default]
    None,
    Bronze,
    Silver,
    Gold,
    Author,
}

impl Medal {
    pub const EARNABLE: [Medal; 4] = [Medal::Author, Medal::Gold, Medal::Silver, Medal::Bronze];
}

/// Thresholds in the unit of the mode (ms, respawns or points). `None` = not set in the header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MedalTargets {
    pub mode: GameMode,
    pub bronze: Option<u32>,
    pub silver: Option<u32>,
    pub gold: Option<u32>,
    /// Race/Puzzle: author time; Platform: author respawns; Stunts: author points.
    pub author: Option<u32>,
    /// Author's run time; Platform's tie-break against the author.
    pub author_time_ms: Option<u32>,
}

impl MedalTargets {
    pub fn from_header(
        mode: GameMode,
        [bronze, silver, gold]: [Option<u32>; 3],
        author_time: Option<u32>,
        author_score: Option<u32>,
    ) -> MedalTargets {
        let author_time_ms = author_time.filter(|&t| t != 0);
        // 0 is a real Platform threshold (no respawn); elsewhere it means "unset".
        let keep = |v: Option<u32>| if mode == GameMode::Platform { v } else { v.filter(|&x| x != 0) };
        let author = match mode {
            GameMode::Race | GameMode::Puzzle => author_time_ms,
            GameMode::Platform => author_score,
            GameMode::Stunts => author_score.filter(|&x| x != 0),
        };
        MedalTargets { mode, bronze: keep(bronze), silver: keep(silver), gold: keep(gold), author, author_time_ms }
    }

    pub fn target(&self, medal: Medal) -> Option<u32> {
        match medal {
            Medal::None => None,
            Medal::Bronze => self.bronze,
            Medal::Silver => self.silver,
            Medal::Gold => self.gold,
            Medal::Author => self.author,
        }
    }

    /// Best medal the finished run earns. A score of another mode earns nothing.
    /// Reaching a threshold exactly counts (`<=` for time/respawns, `>=` for points); the game's tie
    /// rule is not verified.
    pub fn medal(&self, score: &Score) -> Medal {
        Medal::EARNABLE.into_iter().find(|&m| self.reaches(score, m)).unwrap_or(Medal::None)
    }

    fn reaches(&self, score: &Score, medal: Medal) -> bool {
        let Some(target) = self.target(medal) else { return false };
        match (self.mode, *score) {
            (GameMode::Race | GameMode::Puzzle, Score::Time { time_ms }) => time_ms <= target,
            (GameMode::Platform, Score::Platform { respawns, time_ms }) => {
                if medal == Medal::Author {
                    respawns < target
                        || (respawns == target && self.author_time_ms.is_none_or(|at| time_ms <= at))
                } else {
                    respawns <= target
                }
            }
            (GameMode::Stunts, Score::Stunts { points, .. }) => points >= target,
            _ => false,
        }
    }

    /// Next medal above `current` and its target, for "x to gold" displays.
    pub fn next_target(&self, current: Medal) -> Option<(Medal, u32)> {
        Medal::EARNABLE.into_iter().rev().filter(|&m| m > current).find_map(|m| self.target(m).map(|t| (m, t)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn race() -> MedalTargets {
        MedalTargets::from_header(GameMode::Race, [Some(41000), Some(33000), Some(29000)], Some(27030), Some(12))
    }

    #[test]
    fn race_medals_with_inclusive_thresholds() {
        let m = race();
        let t = |ms| m.medal(&Score::Time { time_ms: ms });
        assert_eq!(t(27030), Medal::Author);
        assert_eq!(t(27040), Medal::Gold);
        assert_eq!(t(29000), Medal::Gold);
        assert_eq!(t(33000), Medal::Silver);
        assert_eq!(t(41000), Medal::Bronze);
        assert_eq!(t(41010), Medal::None);
        assert_eq!(m.medal(&Score::Platform { respawns: 0, time_ms: 1 }), Medal::None, "wrong mode");
        assert_eq!(m.next_target(Medal::Silver), Some((Medal::Gold, 29000)));
        assert_eq!(m.next_target(Medal::Author), None);
    }

    #[test]
    fn platform_counts_respawns_and_author_needs_time() {
        let m = MedalTargets::from_header(GameMode::Platform, [Some(10), Some(3), Some(0)], Some(23330), Some(0));
        let p = |r, ms| m.medal(&Score::Platform { respawns: r, time_ms: ms });
        assert_eq!(p(0, 23330), Medal::Author);
        assert_eq!(p(0, 23340), Medal::Gold);
        assert_eq!(p(1, 10000), Medal::Silver);
        assert_eq!(p(3, 10000), Medal::Silver);
        assert_eq!(p(4, 10000), Medal::Bronze);
        assert_eq!(p(10, 10000), Medal::Bronze);
        assert_eq!(p(11, 10000), Medal::None);
    }

    #[test]
    fn stunts_counts_points_upwards() {
        let m = MedalTargets::from_header(GameMode::Stunts, [Some(80), Some(140), Some(200)], Some(17160), Some(235));
        let s = |pts| m.medal(&Score::Stunts { points: pts, time_ms: 60_000 });
        assert_eq!(s(235), Medal::Author);
        assert_eq!(s(234), Medal::Gold);
        assert_eq!(s(140), Medal::Silver);
        assert_eq!(s(80), Medal::Bronze);
        assert_eq!(s(79), Medal::None);
        assert_eq!(s(0), Medal::None);
    }

    #[test]
    fn unset_thresholds_award_nothing() {
        let m = MedalTargets::from_header(GameMode::Race, [None, Some(0), None], Some(0), None);
        assert_eq!(m.medal(&Score::Time { time_ms: 1 }), Medal::None);
        assert_eq!(m.next_target(Medal::None), None);
    }
}
