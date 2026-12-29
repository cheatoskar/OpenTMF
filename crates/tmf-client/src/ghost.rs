//! Ghost car (best run of the track) and checkpoint splits against it.

use glam::{Quat, Vec3};
use std::path::{Path, PathBuf};
use tmf_ui::Split;

/// Tint of the player's own ghost (the best run): `Ghosts_UpdateAsync` sets the diffuse colour of the
/// ghost's replacement shader (no texture, every part of the car) to white with alpha 0.4, faded linearly to 0 as the
/// player's car comes closer than 5 m. The renderer draws those parts with `SceneRenderer::set_ghost_glass`.
pub fn own_ghost_tint(distance_to_player: f32) -> [f32; 4] {
    let a = if distance_to_player >= 5.0 { 0.4 } else { 0.4 * distance_to_player.max(0.0) / 5.0 };
    [1.0, 1.0, 1.0, a]
}

/// Opponent ghosts (medal ghosts) are drawn as a plain opaque car: `Ghosts_Restart` starts them without the
/// ghost look the best run gets (a video of the original shows the opponent car hiding the road behind it).
pub const OPPONENT_TINT: [f32; 4] = [1.0; 4];

/// Ghost slot of a medal (1 bronze .. 4 author) for its skin: 0 author .. 3 bronze (`skin::ghost_cars`).
pub fn ghost_slot(medal: u8) -> usize {
    usize::from(4 - medal.clamp(1, 4))
}

/// Medal msgids, bronze first (1 bronze .. 4 author).
pub const MEDAL_NAMES: [&str; 4] = ["Bronze Medal", "Silver Medal", "Gold Medal", "Author Medal"];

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

impl GhostSource {
    /// Entry in `Profile::chosen_opponents`: the replay path, a medal ghost with `|<nth>|<medal>` behind it.
    pub fn saved_key(&self) -> String {
        let p = self.path.to_string_lossy();
        match self.medal {
            Some(m) => format!("{p}|{}|{m}", self.nth),
            None => p.into_owned(),
        }
    }

    /// Inverse of [`GhostSource::saved_key`].
    pub fn from_saved(key: &str) -> GhostSource {
        let mut parts = key.rsplitn(3, '|');
        if let (Some(m), Some(n), Some(p)) = (parts.next(), parts.next(), parts.next())
            && let (Ok(medal), Ok(nth)) = (m.parse::<u8>(), n.parse::<usize>())
        {
            return GhostSource { path: PathBuf::from(p), nth, medal: Some(medal), own: false };
        }
        GhostSource::from(PathBuf::from(key))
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

/// The ghost whose checkpoint times the splits compare with: the first one, or with `prefer_own` the own best run.
pub fn split_ghost<G>(ghosts: impl Iterator<Item = G>, prefer_own: bool, own: impl Fn(&G) -> bool) -> Option<G> {
    let mut first = None;
    for g in ghosts {
        if !prefer_own || own(&g) {
            return Some(g);
        }
        first = first.or(Some(g));
    }
    first
}

/// "Hide Too Close" (analysis of the original executable): a car is not drawn while its origin is nearer to that of the
/// own car than a share of the own car's largest half extent. Once something is hidden the share is larger, so that
/// nothing flickers at the border.
#[derive(Clone, Copy, Debug, Default)]
pub struct TooClose {
    /// `None`: always visible.
    reach: Option<f32>,
    hidden: bool,
}

impl TooClose {
    /// Before the cars of a picture; `half_extent`: of the own car, m. The original has a second pair of shares, 3 and 4, for a case that has not been read.
    pub fn begin(&mut self, on: bool, half_extent: f32) {
        let share = if std::mem::take(&mut self.hidden) { 0.7 } else { 0.5 };
        self.reach = on.then_some(share * half_extent);
    }

    pub fn hides(&mut self, distance: f32) -> bool {
        let hide = self.reach.is_some_and(|r| distance < r);
        self.hidden |= hide;
        hide
    }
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
    /// Slot of its car (`skin::GhostCars`); `None` = the player's car.
    pub car_slot: Option<usize>,
    #[cfg(feature = "fv")]
    track: tmf_replay::GhostTrack,
    #[cfg(feature = "fv")]
    splits: tmf_replay::SplitComparer,
    /// A run with game modes: its poses and portals.
    #[cfg(feature = "fv")]
    past: Option<crate::mod_ghost::Past>,
    pub player: String,
    /// The replay file it comes from (plugin host: `get_ghost`).
    pub source: PathBuf,
}

#[cfg_attr(not(feature = "fv"), allow(dead_code))]
impl Ghost {
    /// From the replay's recorded samples (~1 ms, 100 ms resolution; enough for display and splits).
    #[cfg(feature = "fv")]
    pub fn load(src: &GhostSource) -> Result<Ghost, String> {
        let file = tmf_replay::ReplayFile::read_path(&src.path).ok();
        let modded = file.filter(tmf_replay::mod_run::is_mod_run);
        let past = modded.map(|f| crate::mod_ghost::load(&f, &src.path, &crate::experiment::asked())).transpose()?;
        let mut track = tmf_replay::GhostTrack::from_recorded_samples_nth(&src.path, src.nth).map_err(|e| e.to_string())?;
        if let Some(p) = &past {
            (track.checkpoint_ms, track.finish_ms) = (p.splits.clone(), p.finish_ms);
        }
        let splits = tmf_replay::SplitComparer::new(&track);
        Ok(Ghost { medal: src.medal, own: src.own, car_slot: src.medal.filter(|_| !src.own).map(ghost_slot), player: track.player.clone(), source: src.path.clone(), track, splits, past })
    }

    /// A run of this session, driven by `player` with the car of `car_slot`.
    #[cfg(feature = "fv")]
    pub fn from_replay(replay: &[u8], player: &str, car_slot: Option<usize>) -> Result<Ghost, String> {
        let file = tmf_replay::ReplayFile::parse(replay).map_err(|e| e.to_string())?;
        let track = tmf_replay::GhostTrack::from_file_ghost(&file, 0).map_err(|e| e.to_string())?;
        let splits = tmf_replay::SplitComparer::new(&track);
        Ok(Ghost { medal: None, own: false, car_slot, player: player.to_string(), source: PathBuf::new(), track, splits, past: None })
    }

    #[cfg(not(feature = "fv"))]
    pub fn from_replay(_replay: &[u8], _player: &str, _car_slot: Option<usize>) -> Result<Ghost, String> {
        Err("Ghosts need the feature `fv`".into())
    }

    #[cfg(not(feature = "fv"))]
    pub fn load(_src: &GhostSource) -> Result<Ghost, String> {
        Err("Ghosts need the feature `fv`".into())
    }

    /// The player's own best run where there is no replay file (3D tracks).
    #[cfg(feature = "fv")]
    pub fn of_own_run(track: tmf_replay::GhostTrack) -> Ghost {
        let splits = tmf_replay::SplitComparer::new(&track);
        Ghost { medal: None, own: true, car_slot: None, player: String::new(), source: PathBuf::new(), track, splits, past: None }
    }

    /// An opponent from a replay file that is no medal ghost: it drives with the skin stored there.
    pub fn has_recorded_skin(&self) -> bool {
        !self.own && self.car_slot.is_none() && !self.source.as_os_str().is_empty()
    }

    pub fn finish_ms(&self) -> Option<u32> {
        #[cfg(feature = "fv")]
        return self.track.finish_ms;
        #[cfg(not(feature = "fv"))]
        None
    }

    /// Race time of each checkpoint, the finish last when the run finished.
    pub fn checkpoint_ms(&self) -> &[u32] {
        #[cfg(feature = "fv")]
        return &self.track.checkpoint_ms;
        #[cfg(not(feature = "fv"))]
        &[]
    }

    /// Avatar picture stored in the replay, empty without one.
    pub fn avatar(&self) -> &str {
        #[cfg(feature = "fv")]
        return &self.track.avatar;
        #[cfg(not(feature = "fv"))]
        ""
    }

    /// Pose at a race time; `None` once the ghost has finished (the game hides it then).
    pub fn pose_at(&self, race_ms: f64) -> Option<(Vec3, Quat)> {
        #[cfg(feature = "fv")]
        {
            if let Some(p) = &self.past {
                return p.pose_at(race_ms);
            }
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

    /// The portals its driver had at a race time, of a run with game modes.
    pub fn portals_at(&self, race_ms: f64) -> Vec<crate::modes::portal::view::Door> {
        #[cfg(feature = "fv")]
        return self.past.as_ref().map(|p| p.doors_at(race_ms)).unwrap_or_default();
        #[cfg(not(feature = "fv"))]
        {
            let _ = race_ms;
            Vec::new()
        }
    }

    /// The attempt as the render thread sees it; returns a new split when a checkpoint was taken.
    pub fn observe(&mut self, h: &tmf_rules::RaceHud) -> Option<Split> {
        #[cfg(feature = "fv")]
        return self.splits.follow(h.splits as usize, h.split_ms).map(|d| Split { index: d.index, diff_ms: d.diff_ms, seq: d.seq });
        #[cfg(not(feature = "fv"))]
        {
            let _ = h;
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
    use super::{GhostSource, is_drawn, medal_index, own_ghost_tint};

    #[test]
    fn a_car_in_the_own_one_is_hidden_and_does_not_flicker_at_the_border() {
        let mut c = super::TooClose::default();
        let mut seen = |on: bool, far: f32| {
            c.begin(on, 2.2);
            !c.hides(far)
        };
        assert!(seen(true, 1.2) && !seen(true, 1.0) && !seen(true, 1.4), "once hidden it has to go further");
        assert!(seen(true, 1.6) && seen(true, 1.4));
        assert!(seen(false, 0.0), "always visible");
    }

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
    fn splits_follow_the_first_ghost_or_the_own_run() {
        let pick = |g: &[bool], prefer| super::split_ghost(g.iter().enumerate(), prefer, |(_, own)| **own).map(|(i, _)| i);
        assert_eq!((pick(&[false, false, true], false), pick(&[false, false, true], true)), (Some(0), Some(2)));
        assert_eq!((pick(&[false, false], true), pick(&[], true)), (Some(0), None), "without an own run the first one");
    }

    #[test]
    fn saved_keys_round_trip() {
        use std::path::PathBuf;
        let medal = GhostSource { path: PathBuf::from("C:/G/Campaigns/A01.Replay.Gbx"), nth: 1, medal: Some(3), own: false };
        assert_eq!(GhostSource::from_saved(&medal.saved_key()), medal);
        let plain = GhostSource::from(PathBuf::from("C:/Docs/Replays/a.Replay.Gbx"));
        assert_eq!(GhostSource::from_saved(&plain.saved_key()), plain);
    }

    #[test]
    fn own_ghost_fades_near_the_car() {
        assert_eq!(own_ghost_tint(20.0), [1.0, 1.0, 1.0, 0.4]);
        assert!((own_ghost_tint(2.5)[3] - 0.2).abs() < 1e-6);
        assert_eq!(own_ghost_tint(0.0)[3], 0.0);
    }

    #[test]
    fn ghost_options_filter_the_slots() {
        assert!((0..4).all(|i| is_drawn(i, true, true, 3)));
        assert!(!is_drawn(0, false, true, 3) && is_drawn(1, false, true, 3));
        assert!(is_drawn(0, true, false, 3) && !is_drawn(1, true, false, 3));
        assert_eq!((0..4).filter(|i| is_drawn(*i, true, true, 1)).count(), 2, "first ghost plus one opponent");
        assert_eq!((0..4).filter(|i| is_drawn(*i, true, true, 0)).count(), 1);
    }

    #[cfg(feature = "fv")]
    #[test]
    #[ignore = "needs testdata/C15-Speed_4869.Replay.Gbx"]
    fn ghost_of_a_run_of_this_session() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/C15-Speed_4869.Replay.Gbx");
        let path = std::env::var("TMF_TEST_REPLAY").unwrap_or_else(|_| path.into());
        let g = super::Ghost::from_replay(&std::fs::read(path).unwrap(), "Player 2", Some(0)).unwrap();
        assert_eq!((g.finish_ms(), g.player.as_str(), g.own), (Some(48_690), "Player 2", false));
        assert!(g.pose_at(10_000.0).is_some());
    }
}
