//! Round trip check of the replay writer: original replay -> re-simulate -> write with [`RunRecorder`]
//! (the path the client takes after a live run) -> read back -> re-simulate -> compare.

use std::path::{Path, PathBuf};

use tmf_physics::ForeverSimulation;
use tmf_physics::sandbox::FvInputEvent;
use tmf_physics_sys as sys;
use tmf_scene::{Input, InputAction, Mode, SimSnapshot, Simulation};

use crate::file::{ReplayFile, collection_name};
use crate::ghost::SplitRecorder;
use crate::recorder::{RecorderError, ReplayStore, RunRecorder};
use crate::writer::Player;

/// Where the written run's inputs come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drive {
    /// The original's inputs are replayed (Replay mode) and recorded as they are.
    Replay,
    /// The original's inputs are pushed into a Live simulation tick by tick, like a player would.
    Live,
}

/// What a simulation of a replay file produced.
#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    pub finish_ms: Option<u32>,
    /// Checkpoint times including the finish (see [`SplitRecorder`]).
    pub checkpoints: Vec<u32>,
    pub respawns: u32,
    /// Stunt score if FV tracks one for the map.
    pub stunts: Option<u32>,
    pub end_tick: u64,
    pub end_ms: u64,
    pub car: sys::FvCarState,
}

/// Runs a replay file to its end (finish or end of the recorded inputs).
pub fn simulate(packs: &Path, replay: &Path) -> Result<Outcome, RecorderError> {
    let mut sim = ForeverSimulation::open(packs, replay, Mode::Replay)?;
    let mut splits = SplitRecorder::default();
    let mut snap = sim.snapshot()?;
    splits.observe_laps(&snap, sim.raw_state().completed_laps);
    while !snap.race_completed && sim.remaining_ticks() > 0 {
        snap = sim.step(1)?;
        splits.observe_laps(&snap, sim.raw_state().completed_laps);
    }
    Ok(outcome(&sim, &snap, splits))
}

fn outcome(sim: &ForeverSimulation, snap: &SimSnapshot, splits: SplitRecorder) -> Outcome {
    let raw = sim.raw_state();
    Outcome {
        finish_ms: snap.finish_time_ms.filter(|_| snap.race_completed),
        checkpoints: splits.times,
        respawns: raw.respawn_count,
        stunts: (raw.has_stunts_score != 0).then_some(raw.stunts_score),
        end_tick: raw.tick,
        end_ms: raw.time_ms,
        car: raw.car,
    }
}

/// Pushes the recorded events into a Live simulation (an event stamped T acts on the tick ending at T).
/// Pushes recorded `events` into a Live simulation tick by tick, like a player, until the finish
/// or `end_ms`; `each` sees every snapshot.
pub fn drive_live(
    live: &mut ForeverSimulation,
    events: &[FvInputEvent],
    end_ms: u64,
    mut each: impl FnMut(&ForeverSimulation, &SimSnapshot),
) -> Result<SimSnapshot, RecorderError> {
    let mut snap = live.restart()?;
    each(live, &snap);
    let mut next = 0;
    while !snap.race_completed && snap.race_time_ms < end_ms {
        // A respawn pushed before another input of the same tick re-issues the stale held state at
        // tick + 1 (ForeverSimulation::push_input), so respawns go last within a tick.
        let mut respawn = None;
        while next < events.len() && i64::from(events[next].time_ms) <= snap.race_time_ms as i64 + 10 {
            let e = events[next];
            next += 1;
            let input = match e.action {
                sys::FV_ACTION_RACE_RUNNING | sys::FV_ACTION_FINISH_LINE => continue,
                sys::FV_ACTION_STEER => Input::Steer(e.analog as f32 / sys::FV_ANALOG_SCALE as f32),
                sys::FV_ACTION_ACCELERATE
                | sys::FV_ACTION_BRAKE
                | sys::FV_ACTION_STEER_LEFT
                | sys::FV_ACTION_STEER_RIGHT
                | sys::FV_ACTION_RESPAWN => {
                    let action = match e.action {
                        sys::FV_ACTION_ACCELERATE => InputAction::Accelerate,
                        sys::FV_ACTION_BRAKE => InputAction::Brake,
                        sys::FV_ACTION_STEER_LEFT => InputAction::SteerLeft,
                        sys::FV_ACTION_STEER_RIGHT => InputAction::SteerRight,
                        _ => InputAction::Respawn,
                    };
                    Input::Switch { action, pressed: e.switch_state == sys::FV_SWITCH_PRESSED }
                }
                other => return Err(RecorderError(format!("action {other} cannot be played back live"))),
            };
            // Events before the first tick (countdown) or between ticks act on the next tick, as a player's would.
            if matches!(input, Input::Switch { action: InputAction::Respawn, .. }) {
                respawn = Some(input);
            } else {
                live.push_input(input)?;
            }
        }
        if let Some(input) = respawn {
            live.push_input(input)?;
        }
        snap = live.step(1)?;
        each(live, &snap);
    }
    Ok(snap)
}

/// Result of one round trip.
#[derive(Debug)]
pub struct RoundTrip {
    pub original: Outcome,
    pub written: Outcome,
    /// The file we wrote.
    pub path: PathBuf,
    pub original_file: ReplayFile,
    pub written_file: ReplayFile,
    pub written_bytes: usize,
}

impl RoundTrip {
    pub fn time_equal(&self) -> bool {
        self.original.finish_ms == self.written.finish_ms
    }
    pub fn checkpoints_equal(&self) -> bool {
        self.original.checkpoints == self.written.checkpoints
    }
    pub fn state_equal(&self) -> bool {
        self.original.car == self.written.car
            && self.original.end_tick == self.written.end_tick
            && self.original.respawns == self.written.respawns
    }

    /// Differences that matter: the written file against the original header (map, player, vehicle) and
    /// against what the written file simulates (empty = equal). The ghost uid is random on purpose.
    pub fn header_differences(&self) -> Vec<String> {
        let (a, b) = (&self.original_file, &self.written_file);
        let (w, o) = (&self.written, &self.original);
        let d = std::cell::RefCell::new(Vec::new());
        let cmp = |name: &str, x: String, y: String| {
            if x != y {
                d.borrow_mut().push(format!("{name}: {x} != {y}"));
            }
        };
        match (&a.info, &b.info) {
            (Some(x), Some(y)) => {
                cmp("uid", x.map.id.as_str().into(), y.map.id.as_str().into());
                cmp("collection", collection_name(&x.map.collection), collection_name(&y.map.collection));
                cmp("map author", format!("{:?}", x.map.author), format!("{:?}", y.map.author));
                cmp("header time", format!("{:?}", o.finish_ms), format!("{:?}", y.time_ms));
                cmp("nickname", x.nickname.clone(), y.nickname.clone());
                cmp("login", x.login.clone(), y.login.clone());
                cmp("header time vs sim", format!("{:?}", y.time_ms), format!("{:?}", w.finish_ms));
            }
            _ => d.borrow_mut().push("header chunk 0x03093000 missing".into()),
        }
        if a.embedded_map != b.embedded_map {
            d.borrow_mut().push("embedded map bytes differ".into());
        }
        let (ga, gb) = (&a.ghost, &b.ghost);
        cmp("ghost uid present", (!gb.map_uid.is_empty()).to_string(), "true".into());
        let (login, nick) = b.info.as_ref().map_or((String::new(), String::new()), |i| (i.login.clone(), i.nickname.clone()));
        cmp("ghost login", gb.login.clone(), login);
        cmp("ghost nickname", gb.nickname.clone(), nick.trim_start_matches('\u{feff}').to_string());
        cmp("vehicle", format!("{:?}", ga.vehicle), format!("{:?}", gb.vehicle));
        cmp("ghost time", format!("{:?}", gb.race_time_ms), format!("{:?}", w.finish_ms));
        cmp("ghost respawns", format!("{:?}", gb.respawns), format!("{:?}", Some(w.respawns)));
        cmp(
            "ghost checkpoint times",
            format!("{:?}", gb.checkpoints.iter().map(|c| c.0).collect::<Vec<_>>()),
            format!("{:?}", w.checkpoints),
        );
        d.into_inner()
    }

    /// Where the original file's own metadata disagrees with what FV simulates from its inputs
    /// (typical for replays written by TAS tools). Not an error of the writer.
    pub fn original_notes(&self) -> Vec<String> {
        let (a, o) = (&self.original_file, &self.original);
        let mut n = Vec::new();
        let header_time = a.info.as_ref().and_then(|i| i.time_ms);
        if header_time != o.finish_ms {
            n.push(format!("original header time {header_time:?}, FV finishes at {:?}", o.finish_ms));
        }
        if a.ghost.race_time_ms != o.finish_ms {
            n.push(format!("original ghost time {:?}, FV {:?}", a.ghost.race_time_ms, o.finish_ms));
        }
        let stored: Vec<u32> = a.ghost.checkpoints.iter().map(|c| c.0).collect();
        if stored != o.checkpoints {
            n.push(format!("original ghost checkpoints {stored:?}, FV {:?}", o.checkpoints));
        }
        if a.ghost.respawns.unwrap_or(0) != o.respawns {
            n.push(format!("original respawns {:?}, FV {}", a.ghost.respawns, o.respawns));
        }
        n
    }
}

/// Round trip of `original`: simulate, write via [`RunRecorder`] into `out_dir`, read back and simulate again.
/// The player of the original is kept so that the header can be compared.
pub fn roundtrip(
    packs: &Path,
    original: &Path,
    out_dir: &Path,
    name: &str,
    drive: Drive,
) -> Result<RoundTrip, RecorderError> {
    let original_file = ReplayFile::read_path(original)?;
    let player = original_file
        .info
        .as_ref()
        .map(|i| Player::from_replay(&original_file, i))
        .unwrap_or_default();
    let store = ReplayStore::new(out_dir.to_path_buf());
    let mut rec = RunRecorder::new(store, player, original)?;
    rec.set_autosave(false);

    let mut replay_sim = ForeverSimulation::open(packs, original, Mode::Replay)?;
    let events = replay_sim.inputs()?;
    let mut splits = SplitRecorder::default();
    let mut snap = replay_sim.snapshot()?;
    splits.observe_laps(&snap, replay_sim.raw_state().completed_laps);
    if drive == Drive::Replay {
        rec.observe_sim(&snap, &replay_sim);
    }
    while !snap.race_completed && replay_sim.remaining_ticks() > 0 {
        snap = replay_sim.step(1)?;
        splits.observe_laps(&snap, replay_sim.raw_state().completed_laps);
        if drive == Drive::Replay {
            rec.observe_sim(&snap, &replay_sim);
        }
    }
    let original_outcome = outcome(&replay_sim, &snap, splits);

    let path = match drive {
        Drive::Replay => {
            if original_outcome.finish_ms.is_some() {
                rec.finish(&replay_sim)?;
            }
            rec.save_as(&replay_sim, name)?
        }
        Drive::Live => {
            let mut live = ForeverSimulation::open(packs, original, Mode::Live)?;
            drive_live(&mut live, &events, original_outcome.end_ms, |sim, s| {
                rec.observe_sim(s, sim);
            })?;
            rec.finish(&live)?;
            rec.save_as(&live, name)?
        }
    };

    let written = simulate(packs, &path)?;
    let written_bytes = std::fs::metadata(&path)?.len() as usize;
    let written_file = ReplayFile::read_path(&path)?;
    Ok(RoundTrip { original: original_outcome, written, path, original_file, written_file, written_bytes })
}
