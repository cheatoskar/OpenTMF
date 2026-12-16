//! Ghost car (best run of the track) and checkpoint splits against it.

use glam::{Quat, Vec3};
use std::path::{Path, PathBuf};
use tmf_scene::SimSnapshot;
use tmf_ui::Split;

/// Tint of the ghost car: alpha < 1 makes the renderer blend the (opaque) car materials.
pub const GHOST_TINT: [f32; 4] = [0.85, 0.9, 1.0, 0.38];

/// Tints of the opponents in the order they were chosen; the first is the plain ghost's.
const TINTS: [[f32; 4]; 4] = [GHOST_TINT, [1.0, 0.85, 0.7, 0.38], [0.8, 1.0, 0.8, 0.38], [1.0, 0.8, 1.0, 0.38]];

pub fn ghost_tint(slot: usize) -> [f32; 4] {
    TINTS[slot % TINTS.len()]
}

/// Whether the ghost in slot `slot` is drawn: slot 0 is the player's ghost (`IsShowPlayerGhost`), the others are
/// opponents (`TmOpponents`, at most `max` of them, `TmMaxOpponents`).
pub fn is_drawn(slot: usize, show_first: bool, opponents: bool, max: u8) -> bool {
    match slot {
        0 => show_first,
        n => opponents && n <= usize::from(max),
    }
}

/// A ghost to drive against: ghost `nth` of a replay file (campaign replays hold the four medal ghosts).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhostSource {
    pub path: PathBuf,
    pub nth: usize,
    /// The medal it stands for (1 bronze .. 4 author), for a ghost taken from the medal quick choice.
    pub medal: Option<u8>,
    /// The player's own best run (the original's quick-load ghost), not a chosen opponent.
    pub own: bool,
}

impl From<PathBuf> for GhostSource {
    fn from(path: PathBuf) -> Self {
        GhostSource { path, nth: 0, medal: None, own: false }
    }
}

/// Puts the player's own best run behind the chosen opponents (the first source sets the splits, so an opponent
/// wins that role); a chosen opponent that is the own run only gets the own flag. Total ghosts: opponents + own.
pub fn with_own_best(mut list: Vec<GhostSource>, own: Option<PathBuf>) -> Vec<GhostSource> {
    if let Some(path) = own {
        match list.iter_mut().find(|s| s.path == path && s.nth == 0) {
            Some(s) => s.own = true,
            None => list.push(GhostSource { path, nth: 0, medal: None, own: true }),
        }
    }
    list
}

/// Whether a ghost is drawn: the own best run follows `IsShowPlayerGhost`, opponents `TmOpponents` and
/// `TmMaxOpponents` (the `k`-th opponent counted from 1).
pub fn is_drawn_ghost(own: bool, opponent_no: usize, show_own: bool, opponents: bool, max: u8) -> bool {
    if own { show_own } else { is_drawn(opponent_no, show_own, opponents, max) }
}

/// Which of the four medal ghosts (author, gold, silver, bronze) a campaign replay holds. A file that does not parse or
/// does not hold exactly four ghosts offers its first ghost as the author's, as the single-ghost reader did.
pub fn medal_ghosts(replay: &Path) -> [bool; 4] {
    #[cfg(feature = "fv")]
    if let Ok(f) = tmf_replay::ReplayFile::read_path(replay) {
        let has = |m| f.medal_ghost(m).is_some();
        return [has(tmf_replay::file::Medal::Author), has(tmf_replay::file::Medal::Gold), has(tmf_replay::file::Medal::Silver), has(tmf_replay::file::Medal::Bronze)];
    }
    let _ = replay;
    [true, false, false, false]
}

/// Index of the ghost standing for `medal` (0 author .. 3 bronze) in a replay with `available` medal ghosts.
pub fn medal_index(available: [bool; 4], medal: usize) -> usize {
    if available.iter().all(|a| *a) { medal } else { 0 }
}

#[cfg_attr(not(feature = "fv"), allow(dead_code))]
pub struct Ghost {
    pub medal: Option<u8>,
    pub own: bool,
    #[cfg(feature = "fv")]
    track: tmf_replay::GhostTrack,
    #[cfg(feature = "fv")]
    splits: tmf_replay::SplitComparer,
    pub player: String,
}

#[cfg_attr(not(feature = "fv"), allow(dead_code))]
impl Ghost {
    /// From the replay's recorded samples (~1 ms, 100 ms resolution; enough for display and splits).
    #[cfg(feature = "fv")]
    pub fn load(src: &GhostSource) -> Result<Ghost, String> {
        let track = tmf_replay::GhostTrack::from_recorded_samples_nth(&src.path, src.nth).map_err(|e| e.to_string())?;
        let splits = tmf_replay::SplitComparer::new(&track);
        Ok(Ghost { medal: src.medal, own: src.own, player: track.player.clone(), track, splits })
    }

    #[cfg(not(feature = "fv"))]
    pub fn load(_src: &GhostSource) -> Result<Ghost, String> {
        Err("Ghosts brauchen das Feature `fv`".into())
    }

    pub fn finish_ms(&self) -> Option<u32> {
        #[cfg(feature = "fv")]
        return self.track.finish_ms;
        #[cfg(not(feature = "fv"))]
        None
    }

    /// Pose at a race time; `None` once the ghost has finished (the game hides it then).
    pub fn pose_at(&self, race_ms: f64) -> Option<(Vec3, Quat)> {
        #[cfg(feature = "fv")]
        {
            if race_ms > f64::from(self.track.duration_ms()) {
                return None;
            }
            let p = self.track.pose_at(race_ms)?;
            Some((Vec3::from_array(p.position), Quat::from_array(p.rotation).normalize()))
        }
        #[cfg(not(feature = "fv"))]
        {
            let _ = race_ms;
            None
        }
    }

    /// Feed every snapshot the render thread sees; returns a new split when a checkpoint was taken.
    pub fn observe(&mut self, s: &SimSnapshot) -> Option<Split> {
        #[cfg(feature = "fv")]
        return self.splits.observe(s).map(|d| Split { index: d.index, diff_ms: d.diff_ms, seq: d.seq });
        #[cfg(not(feature = "fv"))]
        {
            let _ = s;
            None
        }
    }

    /// New attempt: splits start over.
    pub fn reset_run(&mut self) {
        #[cfg(feature = "fv")]
        {
            self.splits = tmf_replay::SplitComparer::new(&self.track);
        }
    }

    pub fn last_split(&self) -> Option<Split> {
        #[cfg(feature = "fv")]
        return self.splits.last().map(|d| Split { index: d.index, diff_ms: d.diff_ms, seq: d.seq });
        #[cfg(not(feature = "fv"))]
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{is_drawn, medal_index};

    #[test]
    fn medal_ghost_index_follows_the_file_order_only_with_four_ghosts() {
        assert_eq!([0, 1, 2, 3].map(|m| medal_index([true; 4], m)), [0, 1, 2, 3]);
        assert_eq!(medal_index([true, false, false, false], 0), 0);
    }

    #[cfg(feature = "fv")]
    #[test]
    #[ignore = "needs the game install"]
    fn campaign_replay_offers_four_ordered_medal_ghosts() {
        let p = std::path::Path::new("C:/Program Files (x86)/TmUnitedForever/GameData/Tracks/Campaigns/Nations/White/A01-Race.Replay.gbx");
        assert_eq!(super::medal_ghosts(p), [true; 4]);
        let t: Vec<u32> = (0..4).map(|n| super::Ghost::load(&super::GhostSource { path: p.into(), nth: n, medal: None, own: false }).unwrap().finish_ms().unwrap()).collect();
        assert!(t.windows(2).all(|w| w[0] <= w[1]), "author, gold, silver, bronze ascend: {t:?}");
    }

    #[test]
    fn own_best_run_follows_the_opponents_and_is_not_doubled() {
        use super::{GhostSource, with_own_best};
        use std::path::PathBuf;
        let opp = GhostSource::from(PathBuf::from("a.Replay.Gbx"));
        let l = with_own_best(vec![opp.clone()], Some(PathBuf::from("own.Replay.Gbx")));
        assert_eq!(l.len(), 2);
        assert!(!l[0].own && l[1].own, "an opponent sets the splits, the own run comes last");
        let same = with_own_best(vec![GhostSource::from(PathBuf::from("own.Replay.Gbx"))], Some(PathBuf::from("own.Replay.Gbx")));
        assert_eq!(same.len(), 1);
        assert!(same[0].own);
        assert!(with_own_best(Vec::new(), None).is_empty());
        assert!(super::is_drawn_ghost(true, 0, true, false, 0), "own run ignores the opponent options");
        assert!(!super::is_drawn_ghost(true, 0, false, true, 3));
        assert!(!super::is_drawn_ghost(false, 1, true, false, 3));
    }

    #[test]
    fn ghost_options_filter_the_slots() {
        assert!((0..4).all(|i| is_drawn(i, true, true, 3)));
        assert!(!is_drawn(0, false, true, 3) && is_drawn(1, false, true, 3));
        assert!(is_drawn(0, true, false, 3) && !is_drawn(1, true, false, 3));
        assert_eq!((0..4).filter(|i| is_drawn(*i, true, true, 1)).count(), 2, "first ghost plus one opponent");
        assert_eq!((0..4).filter(|i| is_drawn(*i, true, true, 0)).count(), 1);
    }
}
