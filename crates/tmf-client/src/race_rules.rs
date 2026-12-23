//! Rules of the loaded track on the render thread: header rules, personal best and the finish screen data.
//! The attempt itself is followed by the `RaceTracker` on the sim thread (`sim_thread::RaceStatus`).

use crate::match_rules::TrackInfo;
use crate::records::RecordStore;
use std::path::Path;
use tmf_rules::{ChallengeRules, GameMode, Improvement, Medal, PersonalBest, RunResult, Score};
use tmf_ui::FinishInfo;

pub struct RaceRules {
    pub rules: ChallengeRules,
    /// Key of the record file; `None` for tracks without a readable header (mock runs).
    pub uid: Option<String>,
    store: RecordStore,
    /// What is on disk; only real runs of this client end up here.
    stored: PersonalBest,
    /// Stored record plus the best time the library or ghost already knows: what "new record" compares with.
    reference: PersonalBest,
    handled: bool,
    pub finish: Option<FinishInfo>,
}

impl RaceRules {
    /// `known_best_ms`: fastest time known before this attempt (library replay or ghost); only used for
    /// Race/Puzzle, where a time alone is a complete result.
    pub fn track_info(&self) -> TrackInfo {
        info(&self.rules)
    }

    /// A race over another number of laps than the track's: its times are none of the track's records or medals.
    pub fn force_laps(&mut self, laps: u32) {
        self.rules.header_laps = laps;
        self.rules.medals = tmf_rules::MedalTargets::from_header(self.rules.mode, [None; 3], None, None);
        self.uid = None;
        (self.stored, self.reference) = Default::default();
    }

    /// A best time that is kept elsewhere ([`crate::kart_time`]): what "new record" compares with.
    pub fn know(&mut self, best_ms: u32) {
        self.reference.best = Some(RunResult { mode: self.rules.mode, finish_time_ms: Some(best_ms), respawns: 0, stunts_score: None, laps: Vec::new(), splits: Vec::new() });
    }

    pub fn load(track: Option<&Path>, store: RecordStore, known_best_ms: Option<u32>) -> RaceRules {
        let (rules, uid) = match track.map(read_rules) {
            Some(Ok((r, uid))) => (r, uid),
            Some(Err(e)) => {
                eprintln!("track rules unreadable ({e}): race without medals and records");
                (crate::sim_thread::fallback_rules(), None)
            }
            None => (crate::sim_thread::fallback_rules(), None),
        };
        let stored = uid.as_deref().map(|u| store.load(u)).unwrap_or_default();
        let mut reference = stored.clone();
        if let (GameMode::Race | GameMode::Puzzle, Some(ms)) = (rules.mode, known_best_ms) {
            let seed = Score::Time { time_ms: ms };
            if reference.score().is_none_or(|s| seed.is_better_than(&s)) {
                reference.best = Some(RunResult {
                    mode: rules.mode,
                    finish_time_ms: Some(ms),
                    respawns: 0,
                    stunts_score: None,
                    laps: Vec::new(),
                    splits: Vec::new(),
                });
                reference.medal = reference.medal.max(rules.medals.medal(&seed));
            }
        }
        RaceRules { rules, uid, store, stored, reference, handled: false, finish: None }
    }

    /// Best result and medal known for the track, including a driven run already handled.
    pub fn best(&self) -> (Option<Score>, Medal) {
        (self.reference.score(), self.reference.medal)
    }

    pub fn on_restart(&mut self) {
        self.handled = false;
        self.finish = None;
    }

    /// Takes the finished run of the attempt once. `live`: only driven runs set records; watching a replay
    /// still shows its medal. Returns `true` when a record file changed.
    pub fn handle_result(&mut self, result: Option<&RunResult>, live: bool) -> bool {
        let Some(run) = result else { return false };
        if self.handled {
            return false;
        }
        self.handled = true;
        let Some(time_ms) = run.finish_time_ms else { return false };
        let medal = run.medal(&self.rules);
        let mut changed = false;
        let imp = if live {
            let imp = self.reference.submit(run, &self.rules);
            let before = (self.stored.score(), self.stored.medal, self.stored.best_lap_ms);
            self.stored.submit(run, &self.rules);
            changed = self.uid.is_some() && before != (self.stored.score(), self.stored.medal, self.stored.best_lap_ms);
            if changed
                && let Some(uid) = &self.uid
                && let Err(e) = self.store.save(uid, &self.stored)
            {
                eprintln!("record not saved: {e}");
            }
            imp
        } else {
            Improvement { new_best: false, new_medal: None, delta: None }
        };
        let best_medal: Medal = self.reference.medal.max(medal);
        self.finish = Some(FinishInfo {
            mode: run.mode,
            time_ms,
            respawns: run.respawns,
            stunts_score: run.stunts_score,
            medal: medal.into(),
            new_record: imp.new_best,
            new_medal: imp.new_medal.is_some(),
            delta: imp.delta,
            next_medal: self.rules.medals.next_target(best_medal).map(|(m, t)| (m.into(), t)),
            best_lap_ms: (self.rules.is_multilap()).then(|| run.best_lap_ms()).flatten(),
        });
        changed
    }

    /// Finish times driven outside the race loop (the puzzle editor's race), each scored as one attempt.
    /// Returns `true` when the record file changed.
    pub fn submit_finishes(&mut self, finishes: &[u32], live: bool) -> bool {
        let mut changed = false;
        for &ms in finishes {
            let run = RunResult {
                mode: self.rules.mode,
                finish_time_ms: Some(ms),
                respawns: 0,
                stunts_score: None,
                laps: Vec::new(),
                splits: Vec::new(),
            };
            self.on_restart();
            changed |= self.handle_result(Some(&run), live);
        }
        changed
    }
}

/// What the match rules need from a track, read from its file.
pub fn track_info(path: &Path) -> Option<TrackInfo> {
    read_rules(path).ok().map(|(r, _)| info(&r))
}

fn info(r: &ChallengeRules) -> TrackInfo {
    TrackInfo { is_lap_race: r.header_laps > 0, nb_laps: r.header_laps, author_time_ms: r.medals.author.unwrap_or(0) }
}

fn read_rules(path: &Path) -> Result<(ChallengeRules, Option<String>), String> {
    let raw = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let bytes = challenge_bytes(raw)?;
    let xml = tmf_rules::challenge_header_xml(&bytes).map_err(|e| e.to_string())?;
    // The whole file: Stunts' time limit lives in a body chunk, not in the header XML.
    let rules = ChallengeRules::from_challenge_gbx(&bytes).map_err(|e| e.to_string())?;
    Ok((rules, tmf_rules::header_uid(&xml)))
}

/// Name shown for a track: the index's name, else the name in the challenge header (a replay's
/// embedded challenge), else a challenge's file name. Never a replay's file name: autosaves are
/// called `<login>_<track>`.
pub fn track_display_name(path: Option<&Path>, known: Option<String>) -> String {
    if let Some(n) = known.filter(|n| !n.is_empty()) {
        return n;
    }
    let Some(path) = path else { return "Test track".into() };
    if let Some(n) = map_name(path) {
        return n;
    }
    let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match file.to_ascii_lowercase().find(".challenge.") {
        Some(i) if i > 0 => file[..i].to_string(),
        _ => "Track".into(),
    }
}

/// `<ident name=…>` of the challenge header (of a challenge or of the challenge a replay carries).
pub fn map_name(path: &Path) -> Option<String> {
    let bytes = challenge_bytes(std::fs::read(path).ok()?).ok()?;
    tmf_library::challenge_name(&bytes).or_else(|| header_name(&tmf_rules::challenge_header_xml(&bytes).ok()?))
}

/// The author's comments of a track or of the track a replay carries; empty when there are none.
pub fn map_comments(path: &Path) -> String {
    #[cfg(feature = "fv")]
    if let Some(c) = std::fs::read(path).ok().and_then(|raw| challenge_bytes(raw).ok()).and_then(|b| tmf_gbx::challenge_comments(&b).ok()) {
        return c;
    }
    let _ = path;
    String::new()
}

/// Header name; old headers (`TMc.1`..`TMc.5`, e.g. TMX downloads) store it URL-encoded.
fn header_name(xml: &str) -> Option<String> {
    let name = ident_attr(xml, "name").filter(|n| !n.is_empty())?;
    let old = ident_attr_of(xml, "<header", "version")
        .and_then(|v| v.strip_prefix("TMc.").and_then(|n| n.parse::<u32>().ok()))
        .is_some_and(|n| n < 6);
    Some(if old { tmf_library::url_decode(&name) } else { name })
}

fn ident_attr_of(xml: &str, tag: &str, key: &str) -> Option<String> {
    let t = &xml[xml.find(tag)?..];
    let t = &t[..t.find('>')?];
    let pat = format!(" {key}=\"");
    let start = t.find(&pat)? + pat.len();
    Some(t[start..start + t[start..].find('"')?].to_string())
}

fn ident_attr(xml: &str, key: &str) -> Option<String> {
    let tag = &xml[xml.find("<ident")?..];
    let tag = &tag[..tag.find('>')?];
    let pat = format!(" {key}=\"");
    let start = tag.find(&pat)? + pat.len();
    let v = &tag[start..start + tag[start..].find('"')?];
    Some(v.replace("&quot;", "\"").replace("&apos;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&"))
}

/// A replay carries its map; without the `fv` feature the replay parser is not linked and the
/// header read fails with "not a challenge", which falls back to plain rules.
#[cfg(feature = "fv")]
pub fn challenge_bytes(raw: Vec<u8>) -> Result<Vec<u8>, String> {
    tmf_replay::file::challenge_bytes(&raw).map_err(|e| e.to_string())
}

#[cfg(not(feature = "fv"))]
pub fn challenge_bytes(raw: Vec<u8>) -> Result<Vec<u8>, String> {
    Ok(raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_rules::MedalTargets;

    #[test]
    fn shown_names_never_use_a_replay_file_name() {
        let dir = std::env::temp_dir().join(format!("tmf-names-{}", std::process::id()));
        // Unreadable replay (missing file): no index name, no header -> neutral name, not the login.
        let n = track_display_name(Some(&dir.join("someLogin_StadiumA1.Replay.Gbx")), None);
        assert!(!n.contains("someLogin"), "{n}");
        assert_eq!(track_display_name(Some(&dir.join("My Track.Challenge.Gbx")), None), "My Track");
        assert_eq!(track_display_name(Some(&dir.join("x_A1.Replay.Gbx")), Some("$f00A1".into())), "$f00A1");
        assert_eq!(track_display_name(None, None), "Test track");
        let xml = r#"<header type="challenge"><ident uid="U1" name="C15 &amp; co" author="someLogin"/><desc/></header>"#;
        assert_eq!(ident_attr(xml, "name").as_deref(), Some("C15 & co"));
        assert_eq!(ident_attr(xml, "uid").as_deref(), Some("U1"));
        let old = r#"<header type="challenge" version="TMc.5"><ident uid="U1" name="%24f50%24iBonus+A-0" author="x"/></header>"#;
        assert_eq!(header_name(old).as_deref(), Some("$f50$iBonus A-0"));
        let new = r#"<header type="challenge" version="TMc.6"><ident uid="U1" name="A+B%" author="x"/></header>"#;
        assert_eq!(header_name(new).as_deref(), Some("A+B%"));
    }

    fn rules(mode: GameMode, medals: MedalTargets) -> RaceRules {
        let r = ChallengeRules { mode, header_laps: 0, medals, time_limit_ms: None };
        RaceRules {
            rules: r,
            uid: Some("T".into()),
            store: RecordStore::disabled(),
            stored: PersonalBest::default(),
            reference: PersonalBest::default(),
            handled: false,
            finish: None,
        }
    }

    fn run(mode: GameMode, time: u32, respawns: u32, stunts: Option<u32>) -> RunResult {
        RunResult {
            mode,
            finish_time_ms: Some(time),
            respawns,
            stunts_score: stunts,
            laps: vec![time],
            splits: Vec::new(),
        }
    }

    fn race_medals() -> MedalTargets {
        MedalTargets::from_header(GameMode::Race, [Some(60_000), Some(54_000), Some(50_000)], Some(48_000), None)
    }

    #[test]
    fn first_finish_is_a_record_and_second_compares_with_it() {
        let mut r = rules(GameMode::Race, race_medals());
        assert!(r.handle_result(Some(&run(GameMode::Race, 52_000, 0, None)), true));
        let f = r.finish.unwrap();
        assert!(f.new_record && f.new_medal);
        assert_eq!((f.medal, f.delta), (tmf_ui::Medal::Silver, None));
        assert_eq!(f.next_medal, Some((tmf_ui::Medal::Gold, 50_000)));
        r.on_restart();
        assert!(!r.handle_result(Some(&run(GameMode::Race, 53_500, 0, None)), true), "slower: no record change");
        let f = r.finish.unwrap();
        assert!(!f.new_record && !f.new_medal);
        assert_eq!(f.delta, Some(1_500));
    }

    #[test]
    fn result_is_handled_once_per_attempt() {
        let mut r = rules(GameMode::Race, race_medals());
        let res = run(GameMode::Race, 52_000, 0, None);
        assert!(r.handle_result(Some(&res), true));
        assert!(!r.handle_result(Some(&res), true));
        r.on_restart();
        assert!(r.finish.is_none());
        assert!(!r.handle_result(None, true));
    }

    #[test]
    fn replays_show_the_medal_but_set_no_record() {
        let mut r = rules(GameMode::Race, race_medals());
        assert!(!r.handle_result(Some(&run(GameMode::Race, 49_000, 0, None)), false));
        let f = r.finish.unwrap();
        assert!(!f.new_record);
        assert_eq!(f.medal, tmf_ui::Medal::Gold);
        assert_eq!(r.stored.score(), None);
    }

    #[test]
    fn platform_is_rated_by_respawns_not_time() {
        let medals = MedalTargets::from_header(GameMode::Platform, [Some(10), Some(3), Some(0)], Some(23_330), Some(0));
        let mut r = rules(GameMode::Platform, medals);
        r.handle_result(Some(&run(GameMode::Platform, 5_000, 2, None)), true);
        let f = r.finish.unwrap();
        assert_eq!(f.medal, tmf_ui::Medal::Silver, "a fast run with 2 respawns is no gold");
        assert_eq!((f.respawns, f.next_medal), (2, Some((tmf_ui::Medal::Gold, 0))));
        r.on_restart();
        r.handle_result(Some(&run(GameMode::Platform, 90_000, 1, None)), true);
        let f = r.finish.unwrap();
        assert!(f.new_record, "fewer respawns beat the faster run");
        assert_eq!(f.delta, Some(-1));
    }

    #[test]
    fn stunts_points_count_upwards() {
        let medals = MedalTargets::from_header(GameMode::Stunts, [Some(80), Some(140), Some(200)], Some(17_160), Some(235));
        let mut r = rules(GameMode::Stunts, medals);
        r.handle_result(Some(&run(GameMode::Stunts, 58_000, 0, Some(100))), true);
        r.on_restart();
        r.handle_result(Some(&run(GameMode::Stunts, 58_000, 0, Some(150))), true);
        let f = r.finish.unwrap();
        assert!(f.new_record && f.new_medal);
        assert_eq!((f.medal, f.delta), (tmf_ui::Medal::Silver, Some(50)));
        assert_eq!(f.stunts_score, Some(150));
    }

    #[test]
    fn known_library_time_is_the_reference_for_race() {
        let mut r = rules(GameMode::Race, race_medals());
        r.reference.best = Some(run(GameMode::Race, 49_000, 0, None));
        r.reference.medal = Medal::Gold;
        r.handle_result(Some(&run(GameMode::Race, 49_500, 0, None)), true);
        let f = r.finish.unwrap();
        assert!(!f.new_record);
        assert_eq!(f.delta, Some(500));
        assert!(!f.new_medal, "gold was already known");
    }

    #[test]
    fn tracks_without_header_times_rate_nothing() {
        let mut r = rules(GameMode::Race, MedalTargets::from_header(GameMode::Race, [None; 3], None, None));
        r.handle_result(Some(&run(GameMode::Race, 1_000, 0, None)), true);
        let f = r.finish.unwrap();
        assert_eq!((f.medal, f.next_medal), (tmf_ui::Medal::None, None));
    }

    #[test]
    fn puzzle_finishes_are_stored_like_race_records() {
        let dir = std::env::temp_dir().join(format!("tmf-puzzle-rec-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let medals = MedalTargets::from_header(GameMode::Puzzle, [Some(10_000), Some(8_500), Some(7_500)], Some(7_070), None);
        let mut r = rules(GameMode::Puzzle, medals);
        r.store = RecordStore::new(Some(dir.clone()));
        assert!(r.submit_finishes(&[9_000, 8_000], true), "first finish sets the record");
        let pb = RecordStore::new(Some(dir.clone())).load("T");
        assert_eq!(pb.score(), Some(Score::Time { time_ms: 8_000 }));
        assert_eq!(pb.medal, Medal::Silver);
        assert!(!r.submit_finishes(&[8_100], true), "slower run keeps the record");
        assert!(!r.submit_finishes(&[7_000], false), "automated runs write nothing");
        assert_eq!(RecordStore::new(Some(dir.clone())).load("T").score(), Some(Score::Time { time_ms: 8_000 }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "needs game data"]
    fn united_puzzle_track_has_puzzle_rules_and_uid() {
        let p = tmf_paths::campaigns_dir().expect("campaigns folder").join("United/Puzzle/White/PuzzleA1.Challenge.Gbx");
        let r = RaceRules::load(Some(&p), RecordStore::disabled(), None);
        assert_eq!(r.rules.mode, GameMode::Puzzle);
        assert!(r.uid.as_deref().is_some_and(|u| !u.is_empty()));
        assert_eq!(r.rules.medals.medal(&Score::Time { time_ms: 7_070 }), Medal::Author);
    }

    #[test]
    fn challenge_header_gives_mode_laps_and_uid() {
        let xml = r#"<header type="challenge"><ident uid="UID_x-1" name="n" author="a"/><desc envir="Stadium" type="Race" nblaps="3"/><times bronze="3" silver="2" gold="1" authortime="1" authorscore="0"/></header>"#;
        let r = ChallengeRules::from_header_xml(xml).unwrap();
        assert!(r.is_multilap());
        assert_eq!(tmf_rules::header_uid(xml).as_deref(), Some("UID_x-1"));
    }
}
