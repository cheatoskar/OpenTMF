//! The ONE place where the simulation is created. The rest of the client only knows the trait
//! `tmf_scene::Simulation`.

use crate::args::Args;
use crate::mock::MockSimulation;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tmf_scene::{Mode, SimResult, Simulation};

/// What to load: a replay (watch or drive its track) or a Challenge (always live).
#[derive(Clone, Debug, Default)]
pub struct TrackRequest {
    pub path: Option<PathBuf>,
    pub mode: Option<Mode>,
    pub packs: Option<PathBuf>,
    pub mock: bool,
    pub autopilot: bool,
    /// Live runs are recorded; a finish replaces the autosave if it is faster.
    #[cfg_attr(not(feature = "fv"), allow(dead_code))]
    pub record: bool,
    /// Recorded only for the ghosts of a hot seat match: no autosave.
    #[cfg_attr(not(feature = "fv"), allow(dead_code))]
    pub match_run: bool,
}

/// Result of a finished live run, written by the sim thread.
#[derive(Clone, Debug, PartialEq)]
pub struct RunOutcome {
    pub finish_ms: u32,
    pub previous_best_ms: Option<u32>,
    pub autosaved: Option<PathBuf>,
    /// The complete replay file of this run (watched or saved from the result screen).
    pub replay: Arc<Vec<u8>>,
}

/// Set while the result screen plays the driven run again on the same simulation: that playback must not be
/// recorded as a new attempt (autosave, records). Cleared by the next real restart.
#[cfg_attr(not(feature = "fv"), allow(dead_code))]
/// How many attempts of a track are kept as replays of their own (`tmf_replay::tries`); 0: none.
pub static KEEP_TRIES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub static RECORDING_MUTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Horn presses of the player so far and whether the horn key is still held (main thread); the recorder writes
/// press and release into the run like the game (`Horn` 1 at key down, 0 at key up).
pub static HORN_PRESSES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub static HORN_HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub type OutcomeSlot = Arc<Mutex<Option<Result<RunOutcome, String>>>>;

pub struct Created {
    pub sim: Box<dyn Simulation>,
    pub outcome: Option<OutcomeSlot>,
    /// Car model or camera problems that do not stop the run.
    pub warnings: Vec<String>,
}

pub fn is_challenge(p: &Path) -> bool {
    p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.to_ascii_lowercase().contains(".challenge"))
}

/// A Challenge has no inputs to play back, so it is always driven live.
pub fn effective_mode(req: &TrackRequest) -> Mode {
    match (&req.path, req.mode) {
        (Some(p), _) if is_challenge(p) => Mode::Live,
        (None, _) => Mode::Live,
        (Some(_), Some(m)) => m,
        (Some(_), None) => Mode::Replay,
    }
}

impl TrackRequest {
    pub fn from_args(args: &Args, packs: Option<PathBuf>) -> TrackRequest {
        TrackRequest {
            path: args.replay.clone(),
            mode: Some(if args.live { Mode::Live } else { Mode::Replay }),
            packs,
            mock: args.mock,
            autopilot: args.autopilot,
            record: record_automated_run(args) || !args.automated() && !args.mock && args.split.is_none(),
            match_run: false,
        }
    }
}

/// Test hook `TMF_RECORD=1`: an automated live run is recorded like a played one (autosave, result-screen replay,
/// `save_replay`). Only with `TMF_DATA_DIR`, so the run never writes into the player's own data.
pub fn record_automated_run(args: &Args) -> bool {
    args.automated()
        && args.live
        && !args.mock
        && std::env::var_os("TMF_RECORD").is_some()
        && std::env::var_os("TMF_DATA_DIR").is_some()
}

/// The file ForeverValidator is opened with: replays and tracks of early game versions it cannot read go through a rewritten
/// copy in our cache (`tmf_replay::legacy`); everything else is used as is.
#[cfg(feature = "fv")]
pub fn fv_path(path: &Path) -> PathBuf {
    let dir = tmf_paths::cache_dir().unwrap_or_else(std::env::temp_dir).join("fv-compat");
    if !is_challenge(path)
        && let Ok(file) = tmf_replay::ReplayFile::read_path(path)
        && tmf_replay::legacy::recorded_only(&file)
        && let Ok(track) = tmf_replay::legacy::write_challenge(&file, &dir)
    {
        return track;
    }
    match tmf_replay::legacy::write_fv_compatible(path, &dir) {
        Ok(Some(p)) => p,
        _ => path.to_path_buf(),
    }
}

/// A track without a run on it: for the walls and the replays a network server checks.
#[cfg(feature = "fv")]
pub fn open_track(packs: &Path, track: &Path) -> SimResult<Box<dyn Simulation>> {
    Ok(Box::new(tmf_physics::ForeverSimulation::open(packs, track, Mode::Live)?))
}

pub fn create(req: &TrackRequest) -> SimResult<Created> {
    create_with(req, None, None)
}

/// A player of a race with others whose attempts are kept ("Save every attempt"). With mods `mod_tape` does it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Attempts {
    /// In split screen, from 0.
    pub seat: Option<usize>,
    /// Empty: the player of the game's profile, or of a further seat nobody known.
    pub name: String,
}

/// `physics_file`: opened by the physics in place of the track (`laps::track_with_laps`).
#[cfg_attr(not(feature = "fv"), allow(unused_variables))]
pub fn create_with(req: &TrackRequest, physics_file: Option<&Path>, attempts: Option<&Attempts>) -> SimResult<Created> {
    #[cfg(feature = "fv")]
    if !req.mock {
        use tmf_scene::SimError;
        if let Some(created) = crate::track3d::create(req) {
            return created;
        }
        let packs = req.packs.as_deref().ok_or_else(|| {
            SimError("game data (Packs) not found; pass --packs <path>".to_string())
        })?;
        let path = req.path.as_deref().ok_or_else(|| SimError("no track given".to_string()))?;
        let mode = effective_mode(req);
        let fv = fv_path(physics_file.unwrap_or(path));
        if let Some(show) = crate::mod_play::current(Some(path)).filter(|_| mode == Mode::Replay) {
            let track = tmf_physics::ForeverSimulation::open(packs, &fv, Mode::Live)?;
            let warnings = track.visual_errors().to_vec();
            return Ok(Created { sim: crate::mod_play::simulation(Box::new(track), show), outcome: None, warnings });
        }
        let file = (mode == Mode::Replay).then(|| tmf_replay::ReplayFile::read_path(path).ok()).flatten();
        if let Some(file) = file.as_ref().filter(|f| tmf_replay::legacy::recorded_only(f)) {
            let sim = tmf_replay::recorded::RecordedRun::open(packs, &fv, file)?;
            let warnings = sim.visual_errors().to_vec();
            return Ok(Created { sim: Box::new(sim), outcome: None, warnings });
        }
        let sim = tmf_physics::ForeverSimulation::open(packs, &fv, mode)?;
        if mode == Mode::Replay
            && let Ok(events) = sim.inputs()
        {
            crate::plugin_host::remember_replay_inputs(path, events.iter().map(|e| (e.time_ms, e.action, e.switch_state, e.analog)));
        }
        let warnings = sim.visual_errors().to_vec();
        let sim = match file {
            Some(file) => match tmf_replay::recorded::RecordedRun::guard(sim, &file) {
                Ok(run) => return Ok(Created { sim: Box::new(run), outcome: None, warnings }),
                Err(sim) => *sim,
            },
            None => sim,
        };
        let drive = if mode == Mode::Live { std::env::var("TMF_DRIVE").ok().filter(|d| !d.starts_with("run ")) } else { None };
        let wrap = |s: Box<dyn Simulation>| -> SimResult<Box<dyn Simulation>> {
            let s = crate::net_sim::tapped(s);
            match &drive {
                Some(p) => {
                    if let Some(times) = crate::scripted::ScriptedSim::gas_times(p) {
                        return Ok(Box::new(crate::scripted::ScriptedSim::gas(s, times)));
                    }
                    let open = |f: &str| tmf_physics::ForeverSimulation::open(packs, &fv_path(Path::new(f)), Mode::Replay);
                    let replays = p.split(';').map(open).collect::<Result<Vec<_>, _>>()?;
                    Ok(Box::new(crate::scripted::ScriptedSim::new(s, &replays)?))
                }
                None => Ok(s),
            }
        };
        // A file with another lap count is another race than the track's.
        let attempts = attempts.filter(|_| !req.record && physics_file.is_none());
        if mode == Mode::Live && (req.record || attempts.is_some()) && !crate::experiment::any() {
            let mut player = crate::player::current(packs, path);
            if let Some(a) = attempts {
                let guest = a.seat.unwrap_or(0) > 0;
                if guest {
                    player = tmf_replay::Player { nickname: format!("P{}", a.seat.unwrap_or(0) + 1), ..Default::default() };
                }
                if !a.name.is_empty() {
                    player.nickname = a.name.clone();
                }
            }
            match crate::recording::RecordingSim::new(sim, &fv, player) {
                Ok((mut rec, slot)) => {
                    rec.set_autosave(!req.match_run);
                    if let Some(a) = attempts {
                        rec.set_attempts_only(a.seat);
                    }
                    return Ok(Created { sim: wrap(Box::new(rec))?, outcome: attempts.is_none().then_some(slot), warnings });
                }
                Err((sim, e)) => {
                    let mut warnings = warnings;
                    warnings.push(format!("run is not recorded: {e}"));
                    return Ok(Created { sim: wrap(Box::new(sim))?, outcome: None, warnings });
                }
            }
        }
        return Ok(Created { sim: wrap(Box::new(sim))?, outcome: None, warnings });
    }

    #[cfg(not(feature = "fv"))]
    if !req.mock && (req.path.is_some() || req.packs.is_some()) {
        eprintln!(
            "Note: this build lacks the feature `fv` (real physics); the MockSimulation runs instead."
        );
    }
    Ok(Created { sim: crate::net_sim::tapped(Box::new(MockSimulation::new(req.autopilot))), outcome: None, warnings: Vec::new() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mock_is_created_and_mode_follows_request() {
        let r = TrackRequest { mock: true, ..Default::default() };
        assert_eq!(create(&r).unwrap().sim.mode(), Mode::Live);
        let r = TrackRequest { mock: true, autopilot: true, ..Default::default() };
        assert_eq!(create(&r).unwrap().sim.mode(), Mode::Replay);
    }

    #[test]
    fn challenges_are_always_live() {
        let rq = |p: &str, m: Option<Mode>| TrackRequest { path: Some(p.into()), mode: m, ..Default::default() };
        assert_eq!(effective_mode(&rq("a.Replay.Gbx", None)), Mode::Replay);
        assert_eq!(effective_mode(&rq("a.Replay.Gbx", Some(Mode::Live))), Mode::Live);
        assert_eq!(effective_mode(&rq("C15-Speed.Challenge.Gbx", Some(Mode::Replay))), Mode::Live);
        assert_eq!(effective_mode(&rq("Random Track.Challenge (1).Gbx", None)), Mode::Live);
        assert!(is_challenge(Path::new("x/C15.CHALLENGE.GBX")));
        assert!(!is_challenge(Path::new("x/C15.Replay.Gbx")));
    }

    #[test]
    fn args_map_to_request() {
        let a = Args { replay: Some("r.Replay.Gbx".into()), live: true, ..Default::default() };
        let r = TrackRequest::from_args(&a, None);
        assert_eq!(effective_mode(&r), Mode::Live);
        assert!(r.record, "a track started from outside is a race like any other");
        let automated = Args { frames: Some(1), ..a };
        assert!(!TrackRequest::from_args(&automated, None).record);
    }
}
