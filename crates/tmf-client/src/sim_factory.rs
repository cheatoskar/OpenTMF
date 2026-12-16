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
            record: false,
        }
    }
}

pub fn create(req: &TrackRequest) -> SimResult<Created> {
    #[cfg(feature = "fv")]
    if !req.mock {
        use tmf_scene::SimError;
        let packs = req.packs.as_deref().ok_or_else(|| {
            SimError("game data (Packs) not found; pass --packs <path>".to_string())
        })?;
        let path = req.path.as_deref().ok_or_else(|| SimError("no track given".to_string()))?;
        let mode = effective_mode(req);
        let sim = tmf_physics::ForeverSimulation::open(packs, path, mode)?;
        let warnings = sim.visual_errors().to_vec();
        let drive = if mode == Mode::Live { std::env::var_os("TMF_DRIVE").map(PathBuf::from) } else { None };
        let wrap = |s: Box<dyn Simulation>| -> SimResult<Box<dyn Simulation>> {
            match &drive {
                Some(p) => {
                    let replay = tmf_physics::ForeverSimulation::open(packs, p, Mode::Replay)?;
                    Ok(Box::new(crate::scripted::ScriptedSim::new(s, &replay)?))
                }
                None => Ok(s),
            }
        };
        if mode == Mode::Live && req.record {
            let player = crate::player::current(packs, path);
            match crate::recording::RecordingSim::new(sim, path, player) {
                Ok((rec, slot)) => return Ok(Created { sim: wrap(Box::new(rec))?, outcome: Some(slot), warnings }),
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
    Ok(Created { sim: Box::new(MockSimulation::new(req.autopilot)), outcome: None, warnings: Vec::new() })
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
        assert!(!r.record);
    }
}
