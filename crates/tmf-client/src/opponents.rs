//! Opponent ghosts of a solo race: what the quick choice and the list dialog offer for a track.

use crate::ghost;
use std::path::{Path, PathBuf};
use tmf_ui::ReplayEntry;

/// Opponents driven against at once; the original has four (`TmMaxOpponents` and the first ghost).
pub const MAX_GHOSTS: usize = tmf_ui::settings::MAX_OPPONENTS as usize;

/// Replays of the opponent list per page (`tmf_menu::screens::GHOST_PAGE`).
pub use tmf_menu::screens::GHOST_PAGE as LIST_PAGE;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opponent {
    pub path: PathBuf,
    /// Player name with colour codes.
    pub name: String,
    pub time_ms: u32,
    pub own: bool,
}

/// A row of the opponent list (`FrameDialogChooseGhostOpponents`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListEntry {
    pub source: ghost::GhostSource,
    /// Medal msgid (shown untranslated, like the original's list) or the player name with colour codes.
    pub name: String,
    pub time_ms: u32,
}

impl ListEntry {
    /// Row of a replay from anywhere.
    pub fn of_file(path: &Path) -> Option<ListEntry> {
        let meta = tmf_library::FileMeta { path: path.to_string_lossy().into_owned(), size: 0, mtime_ns: 0 };
        match tmf_library::read_record(meta) {
            tmf_library::Record::Replay(r) => {
                let time_ms = crate::mod_ghost::time(&r, &crate::course::asked(path))?;
                Some(ListEntry { source: ghost::GhostSource::from(path.to_path_buf()), name: r.player_raw, time_ms })
            }
            _ => None,
        }
    }

    /// Whether `s` (a ghost in the race) is this row's ghost.
    pub fn is(&self, s: &ghost::GhostSource) -> bool {
        s.path == self.source.path && s.medal == self.source.medal
    }
}

/// What a track offers: the campaign's author ghost and every other replay, fastest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Opponents {
    /// The campaign replay with the medal ghosts.
    pub author: Option<Opponent>,
    /// Which medal ghosts (author, gold, silver, bronze) that replay holds.
    pub medals: [bool; 4],
    pub others: Vec<Opponent>,
}

impl Opponents {
    pub fn collect(replays: Vec<ReplayEntry>) -> Opponents {
        let mut all: Vec<Opponent> =
            replays.into_iter().map(|r| Opponent { path: r.path, name: r.player, time_ms: r.time_ms, own: r.own }).collect();
        all.sort_by_key(|o| o.time_ms);
        let author = all.iter().position(|o| !o.own && is_campaign_replay(&o.path)).map(|i| all.remove(i));
        let medals = author.as_ref().map_or([false; 4], |a| ghost::medal_ghosts(&a.path));
        Opponents { author, medals, others: all }
    }

    /// The medal ghost `medal` (0 author .. 3 bronze) as a ghost to drive against, if the replay holds it.
    pub fn medal_source(&self, medal: usize) -> Option<ghost::GhostSource> {
        let a = self.author.as_ref().filter(|_| self.medals[medal])?;
        Some(ghost::GhostSource { path: a.path.clone(), nth: ghost::medal_index(self.medals, medal), medal: Some(4 - medal as u8), own: false })
    }

    /// The list's rows: the medal ghosts the campaign replay holds (at their medal times `medal_times`, author first)
    /// and every other replay, slowest first as in the original's list (reference capture of the in-race dialog). The
    /// original leaves the author ghost out when `IsNadeoGhostAvailable` says no
    /// (analysis of the original executable); here a missing ghost or time leaves a medal out. The
    /// player's best run (`own_best`) is the race's own ghost and not listed, as there.
    pub fn list(&self, medal_times: [Option<u32>; 4], own_best: Option<&Path>) -> Vec<ListEntry> {
        let mut rows: Vec<ListEntry> = (0..4)
            .filter_map(|m| {
                let source = self.medal_source(m)?;
                let name = ghost::MEDAL_NAMES[3 - m].to_string();
                Some(ListEntry { source, name, time_ms: medal_times[m]? })
            })
            .chain(self.others.iter().filter(|o| Some(o.path.as_path()) != own_best).map(|o| ListEntry { source: ghost::GhostSource::from(o.path.clone()), name: o.name.clone(), time_ms: o.time_ms }))
            .collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.time_ms));
        rows
    }

    pub fn is_empty(&self) -> bool {
        self.author.is_none() && self.others.is_empty()
    }
}

/// Puts the ghosts that race now and are not in the list (replays from outside the library) in their place.
pub fn add_racing(rows: &mut Vec<ListEntry>, racing: &[ghost::GhostSource]) {
    let new: Vec<ListEntry> = racing.iter().filter(|s| !s.own && !rows.iter().any(|r| r.is(s))).filter_map(|s| ListEntry::of_file(&s.path)).collect();
    rows.extend(new);
    rows.sort_by_key(|r| std::cmp::Reverse(r.time_ms));
}

/// Of dropped or marked replays (UID of the track, time) those on `uid`, the fastest first: that one sets the splits.
pub fn on_track(files: Vec<(PathBuf, Option<(String, Option<u32>)>)>, uid: &str) -> Vec<PathBuf> {
    let mut fit: Vec<(Option<u32>, PathBuf)> = files.into_iter().filter_map(|(p, r)| r.filter(|r| r.0 == uid).map(|r| (r.1, p))).collect();
    fit.sort_by_key(|(t, _)| t.unwrap_or(u32::MAX));
    fit.truncate(MAX_GHOSTS);
    fit.into_iter().map(|(_, p)| p).collect()
}

/// Pages of a list of `n` rows.
pub fn pages(n: usize) -> usize {
    n.div_ceil(LIST_PAGE).max(1)
}

/// The replays that ship with the campaigns hold the medal ghosts (author first).
fn is_campaign_replay(p: &Path) -> bool {
    let mut parts = p.components().map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase());
    parts.any(|c| c == "campaigns")
}

/// Toggles `i` in the picked list; a full list refuses new entries.
pub fn toggle(picked: &mut Vec<usize>, i: usize, limit: usize) {
    match picked.iter().position(|&p| p == i) {
        Some(at) => {
            picked.remove(at);
        }
        None if picked.len() < limit => picked.push(i),
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, time_ms: u32, own: bool) -> ReplayEntry {
        ReplayEntry { player: "P".into(), time_ms, date: String::new(), path: PathBuf::from(path), own }
    }

    #[test]
    fn author_ghost_comes_from_the_campaign_folder() {
        let o = Opponents::collect(vec![
            entry("C:/Docs/Replays/a.Replay.Gbx", 50_000, true),
            entry("C:/Game/GameData/Tracks/Campaigns/Nations/White/A01.Replay.gbx", 45_000, false),
            entry("C:/Docs/Replays/b.Replay.Gbx", 47_000, false),
        ]);
        assert_eq!(o.author.as_ref().map(|a| a.time_ms), Some(45_000));
        assert_eq!(o.others.iter().map(|r| r.time_ms).collect::<Vec<_>>(), [47_000, 50_000]);
        assert_eq!(pages(o.others.len()), 1);
    }

    #[test]
    fn marked_replays_of_other_tracks_stay_out_and_the_fastest_leads() {
        let f = |n: &str, uid: &str, t: Option<u32>| (PathBuf::from(n), Some((uid.to_string(), t)));
        let files = vec![f("slow", "U", Some(9)), f("other", "V", Some(1)), f("open", "U", None), f("fast", "U", Some(3)), (PathBuf::from("junk"), None)];
        assert_eq!(on_track(files, "U"), ["fast", "slow", "open"].map(PathBuf::from));
        let many = (0..20).map(|i| f(&i.to_string(), "U", Some(i))).collect();
        assert_eq!(on_track(many, "U").len(), MAX_GHOSTS);
    }

    #[test]
    fn own_replay_in_a_campaign_named_folder_is_not_the_author() {
        let o = Opponents::collect(vec![entry("C:/Docs/Campaigns/a.Replay.Gbx", 50_000, true)]);
        assert!(o.author.is_none());
        assert_eq!(o.others.len(), 1);
    }

    #[test]
    fn list_holds_medals_and_replays_slowest_first() {
        let mut o = Opponents::collect(vec![entry("C:/Docs/Replays/a.Replay.Gbx", 31_180, false), entry("C:/Docs/Replays/b.Replay.Gbx", 24_390, true)]);
        o.author = Some(Opponent { path: PathBuf::from("C:/Game/Campaigns/A01.Replay.Gbx"), name: "Nadeo".into(), time_ms: 24_540, own: false });
        o.medals = [true; 4];
        let rows = o.list([Some(24_540), Some(25_870), Some(29_190), Some(38_030)], None);
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Bronze Medal", "P", "Silver Medal", "Gold Medal", "Author Medal", "P"]);
        assert_eq!(rows[3].source.medal, Some(3));
        assert!(rows[3].is(&o.medal_source(1).unwrap()));
        assert!(!rows[1].is(&o.medal_source(1).unwrap()));
        let no_author = Opponents { medals: [false, true, true, true], ..o.clone() };
        assert!(!no_author.list([Some(1), Some(2), Some(3), Some(4)], None).iter().any(|r| r.name == "Author Medal"));
        let own = Path::new("C:/Docs/Replays/b.Replay.Gbx");
        assert_eq!(o.list([None; 4], Some(own)).len(), 1, "the own best run is the race's ghost, not an opponent");
    }

    #[test]
    fn toggling_respects_the_limit() {
        let mut p = Vec::new();
        for i in 0..6 {
            toggle(&mut p, i, 3);
        }
        assert_eq!(p, [0, 1, 2]);
        toggle(&mut p, 1, 3);
        toggle(&mut p, 4, 3);
        assert_eq!(p, [0, 2, 4]);
    }
}
