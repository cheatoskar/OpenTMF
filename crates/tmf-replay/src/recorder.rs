//! Recording live runs, saving them as replays and keeping the best run per track as autosave.

use std::path::{Path, PathBuf};

use tmf_physics::ForeverSimulation;
use tmf_physics::sandbox::FvInputEvent;
use tmf_physics::stunts::FvStuntTracker;
use tmf_scene::{SimSnapshot, Simulation, TICK_MS};
use tmf_physics_sys as sys;

use crate::file::{MapInfo, ReplayFile, challenge_bytes, collection_name};
use crate::gbx::{Container, Ident, Reader, normalize_class};
use crate::records::{RecordStore, RecordUpdate, RunRecord, now_unix_ms};
use crate::ghost::{GhostSource, GhostTick, GhostTrack, SplitRecorder, vehicle_inputs};
use crate::samples::{SAMPLE_LAG_MS, VehicleBytes};
use crate::tries::{self, Try};
use crate::writer::{
    Player, RunData, SAMPLE_PERIOD_MS, WriteOptions, default_vehicle,
    write_replay_with_checkpoint_stunts,
};

/// The game keeps recording ghost samples for up to this long after the finish (game files: the
/// last sample lies 0.1 to 3.0 s after the finish, depending on when the player moves on).
pub const POST_FINISH_MS: u32 = 3000;

/// Suspension value the game stores for a wheel that has been in the air for a while (q8 140).
const SUSPENSION_IN_AIR: f32 = 0.2;
/// Ticks until an airborne wheel reaches [`SUSPENSION_IN_AIR`] (game samples take about 0.3 s).
const SUSPENSION_EXTEND_TICKS: f32 = 30.0;

#[derive(Debug)]
pub struct RecorderError(pub String);

impl std::fmt::Display for RecorderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for RecorderError {}

impl From<crate::gbx::FormatError> for RecorderError {
    fn from(e: crate::gbx::FormatError) -> Self {
        RecorderError(e.0)
    }
}
impl From<tmf_scene::SimError> for RecorderError {
    fn from(e: tmf_scene::SimError) -> Self {
        RecorderError(e.0)
    }
}
impl From<std::io::Error> for RecorderError {
    fn from(e: std::io::Error) -> Self {
        RecorderError(e.to_string())
    }
}

/// Folder for our own replays. Never the game's `Documents\TrackMania`: whether our files may go
/// there (leaderboards) is the user's decision.
#[derive(Clone, Debug)]
pub struct ReplayStore {
    root: PathBuf,
    /// The autosaves have a folder for each track; else they lie side by side.
    by_track: bool,
}

/// Of [`ReplayStore::open_default`]: the player's choice (`tmf_library::autosaves` moves the files between the two).
pub static BY_TRACK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

impl ReplayStore {
    /// `%LOCALAPPDATA%\tmnf-rust\replays` (`tmf_paths::own_replays_dir`).
    pub fn default_root() -> Option<PathBuf> {
        tmf_paths::own_replays_dir()
    }

    pub fn open_default() -> Result<ReplayStore, RecorderError> {
        Self::default_root()
            .map(|root| ReplayStore { root, by_track: BY_TRACK.load(std::sync::atomic::Ordering::Acquire) })
            .ok_or_else(|| RecorderError("no data folder (LOCALAPPDATA or HOME not set)".into()))
    }

    pub fn new(root: PathBuf) -> ReplayStore {
        ReplayStore { root, by_track: true }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn autosave_dir(&self) -> PathBuf {
        self.root.join("Autosaves")
    }

    /// One autosave per track, the best run: `<map name>_<uid>.Replay.Gbx`, in a folder with that name or without.
    pub fn autosave_path(&self, map: &MapInfo) -> PathBuf {
        let (dir, name) = (self.autosave_dir(), track_name(map));
        let file = format!("{name}.Replay.Gbx");
        if self.by_track { dir.join(name).join(file) } else { dir.join(file) }
    }

    /// Folder of the attempts on a track, and what their names begin with there.
    pub(crate) fn tries(&self, map: &MapInfo) -> (PathBuf, String) {
        let (dir, name) = (self.autosave_dir(), track_name(map));
        if self.by_track { (dir.join(name).join(tries::FOLDER), String::new()) } else { (dir, format!("{name} ")) }
    }

    pub(crate) fn tries_in_both(&self, map: &MapInfo) -> [(PathBuf, String); 2] {
        [true, false].map(|by_track| ReplayStore { by_track, ..self.clone() }.tries(map))
    }

    /// Puts the autosave of `map` where it belongs, from the other order or from before 0.5 (names were not cut).
    pub fn sort_autosave(&self, map: &MapInfo) {
        let (dir, new) = (self.autosave_dir(), self.autosave_path(map));
        let old = [old_track_name(map), track_name(map)].map(|n| dir.join(format!("{n}.Replay.Gbx")));
        let other = ReplayStore { by_track: !self.by_track, ..self.clone() }.autosave_path(map);
        let Some(old) = old.into_iter().chain([other]).find(|p| *p != new && p.is_file()).filter(|_| !new.exists()) else { return };
        if let Err(e) = std::fs::create_dir_all(new.parent().unwrap_or(&dir)).and_then(|()| std::fs::rename(&old, &new)) {
            eprintln!("Autosave not moved: {e}");
        }
    }

    /// Finish time stored in the header of the current autosave for `map`.
    pub fn autosave_time(&self, map: &MapInfo) -> Option<u32> {
        header_time(&self.autosave_path(map))
    }

    /// Writes `bytes` under `replays\<name>.Replay.Gbx` (never overwrites: adds ` (2)`, ` (3)`, ...).
    pub fn save(&self, name: &str, bytes: &[u8]) -> Result<PathBuf, RecorderError> {
        std::fs::create_dir_all(&self.root)?;
        let base = file_safe(name);
        let mut path = self.root.join(format!("{base}.Replay.Gbx"));
        let mut n = 2;
        while path.exists() {
            path = self.root.join(format!("{base} ({n}).Replay.Gbx"));
            n += 1;
        }
        write_atomic(&path, bytes)?;
        Ok(path)
    }
}

fn header_time(path: &Path) -> Option<u32> {
    let bytes = std::fs::read(path).ok()?;
    let c = Container::parse(&bytes).ok()?;
    if normalize_class(c.class_id) != crate::file::CLASS_REPLAY {
        return None;
    }
    let data = &c.header_chunk(0x0309_3000)?.data;
    let mut r = Reader::new(data);
    r.u32().ok()?;
    let mut ids = crate::gbx::IdReader::default();
    Ident::read(&mut ids, &mut r).ok()?;
    r.u32().ok().filter(|&t| t != 0 && t != u32::MAX)
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

fn old_track_name(map: &MapInfo) -> String {
    format!("{}_{}", file_safe(&strip_codes(&map.name)), file_safe(map.uid()))
}

/// Used twice in a path, which Windows limits to 260 characters.
const NAME_LENGTH: usize = 40;

fn track_name(map: &MapInfo) -> String {
    let short: String = strip_codes(&map.name).chars().take(NAME_LENGTH).collect();
    format!("{}_{}", file_safe(&short), file_safe(map.uid()))
}

fn file_safe(s: &str) -> String {
    let cleaned: String =
        s.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c }).collect();
    let trimmed = cleaned.trim().trim_end_matches('.').to_string();
    if trimmed.is_empty() { "replay".into() } else { trimmed }
}

/// Removes TrackMania format codes (`$o`, `$fff`, `$$`).
fn strip_codes(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '$' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('$') => out.push('$'),
            Some(h) if h.is_ascii_hexdigit() => {
                for _ in 0..2 {
                    if it.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
                        it.next();
                    }
                }
            }
            Some('l' | 'L' | 'h' | 'H') if it.peek() == Some(&'[') => {
                for c in it.by_ref() {
                    if c == ']' {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// Result of a finished run.
#[derive(Clone, Debug)]
pub struct FinishedRun {
    pub finish_ms: u32,
    /// The complete replay file.
    pub replay: Vec<u8>,
    /// Autosave time before this run (`None`: there was none).
    pub previous_best_ms: Option<u32>,
    /// Set when this run replaced (or created) the track's autosave.
    pub autosaved: Option<PathBuf>,
    /// The run itself as a ghost (exact, every tick).
    pub ghost: GhostTrack,
    /// Entry in the local best times ([`RunRecorder::set_records`]); `None` without a records
    /// store or when writing it failed.
    pub record: Option<RecordUpdate>,
}

/// Records live runs on one track.
///
/// The client calls [`observe`](Self::observe) with every simulated snapshot (sim thread, cheap)
/// and [`finish`](Self::finish) once a snapshot reports `race_completed`. A restart is detected
/// at tick 0. File writing happens in `finish` (a few ms; LZO + zlib of < 100 KB).
pub struct RunRecorder {
    store: ReplayStore,
    player: Player,
    challenge: Vec<u8>,
    map: MapInfo,
    vehicle: Ident,
    ticks: Vec<GhostTick>,
    splits: SplitRecorder,
    last: Option<SimSnapshot>,
    finished: Option<FinishedRun>,
    autosave: bool,
    /// Set by [`RunRecorder::set_attempts_only`]: what the files say about the seat.
    attempts_only: Option<String>,
    options: WriteOptions,
    /// Run data at the finish, kept to rewrite the file with the post-finish samples.
    finished_data: Option<RunData>,
    finished_cp_stunts: Vec<u32>,
    tail_written: bool,
    /// Ticks each wheel has been in the air (suspension estimate).
    air_ticks: [u32; 4],
    stunts_time_limit_ms: u32,
    stunts: FvStuntTracker,
    checkpoint_stunts: Vec<u32>,
    records: Option<RecordStore>,
    /// Horn presses and releases of the attempt (race time), written with the inputs as action "Horn".
    horns: Vec<FvInputEvent>,
}

impl RunRecorder {
    /// `scenario`: the Challenge.Gbx or Replay.Gbx the live simulation was opened with.
    pub fn new(store: ReplayStore, player: Player, scenario: &Path) -> Result<RunRecorder, RecorderError> {
        let bytes = std::fs::read(scenario).map_err(|e| RecorderError(format!("{}: {e}", scenario.display())))?;
        let challenge = challenge_bytes(&bytes)?;
        let map = MapInfo::from_challenge(&challenge)?;
        store.sort_autosave(&map);
        let vehicle = ReplayFile::parse(&bytes)
            .ok()
            .and_then(|r| r.ghost.vehicle)
            .unwrap_or_else(|| default_vehicle(&collection_name(&map.ident.collection)));
        let stunts_time_limit_ms = tmf_gbx::challenge_parameters(&challenge)
            .ok()
            .flatten()
            .map(|p| p.time_limit_ms)
            .unwrap_or(60_000);
        let options = WriteOptions { context: play_context(scenario), ..Default::default() };
        Ok(RunRecorder {
            store,
            player,
            challenge,
            map,
            vehicle,
            ticks: Vec::new(),
            splits: SplitRecorder::default(),
            last: None,
            finished: None,
            autosave: true,
            attempts_only: None,
            options,
            finished_data: None,
            finished_cp_stunts: Vec::new(),
            tail_written: false,
            air_ticks: [0; 4],
            stunts_time_limit_ms,
            stunts: FvStuntTracker::new(),
            checkpoint_stunts: Vec::new(),
            records: None,
            horns: Vec::new(),
        })
    }

    /// Race context written with the inputs (laps, play context, OS/CPU kind).
    pub fn set_write_options(&mut self, options: WriteOptions) {
        self.options = options;
    }

    pub fn write_options(&self) -> &WriteOptions {
        &self.options
    }

    /// What the race shows; only Stunts tracks have that. In the other modes the game counts too, unseen, and writes it
    /// into the file, which FV does not do: there our own count.
    pub fn stunt_score(&self) -> u32 {
        self.last.as_ref().and_then(|s| s.stunts_score).unwrap_or_else(|| self.stunts.score())
    }

    pub fn checkpoint_stunts(&self) -> &[u32] {
        &self.checkpoint_stunts
    }

    /// Local best times: every finished run is entered there (off by default).
    pub fn set_records(&mut self, records: Option<RecordStore>) {
        self.records = records;
    }

    pub fn records(&self) -> Option<&RecordStore> {
        self.records.as_ref()
    }

    /// Autosave on/off (default on).
    pub fn set_autosave(&mut self, on: bool) {
        self.autosave = on;
    }

    /// A race with others: no autosave, only [`Self::take_try`]. `seat` in split screen, from 0.
    pub fn set_attempts_only(&mut self, seat: Option<usize>) {
        self.autosave = false;
        self.attempts_only = Some(tries::seat_mark(seat));
    }

    pub fn map(&self) -> &MapInfo {
        &self.map
    }

    pub fn store(&self) -> &ReplayStore {
        &self.store
    }

    /// Feed every snapshot of the attempt in order. Returns the index of a checkpoint taken now
    /// (lap lines included, from `SimSnapshot::laps_completed`).
    pub fn observe(&mut self, s: &SimSnapshot) -> Option<usize> {
        let cp = self.observe_with_laps(s, None);
        self.finish_tail_if_due(s);
        cp
    }

    /// Like [`observe`](Self::observe), and records the full vehicle state of the ghost samples
    /// (inputs, wheel rotation and steering, surfaces), which a snapshot alone does not carry.
    /// Lap lines come from the simulation.
    pub fn observe_sim(&mut self, s: &SimSnapshot, sim: &ForeverSimulation) -> Option<usize> {
        let raw = sim.raw_state();
        let laps = raw.completed_laps;
        let fresh = s.tick == 0 || self.last.as_ref().is_none_or(|l| l.tick != s.tick);
        if s.tick == 0 {
            self.stunts.reset();
            self.checkpoint_stunts.clear();
        }
        if fresh {
            self.stunts.step_view(raw, self.stunts_time_limit_ms);
        }
        let cp = self.observe_with_laps(s, Some(laps));
        while self.checkpoint_stunts.len() < self.splits.times.len() {
            self.checkpoint_stunts.push(self.stunt_score());
        }
        if fresh && let Some(t) = self.ticks.last_mut() {
            t.vehicle = VehicleBytes::encode(&sim_vehicle(s, sim, &mut self.air_ticks));
        }
        if raw.total_laps > 0 {
            self.options.laps = raw.total_laps;
        }
        self.finish_tail_if_due(s);
        cp
    }

    fn observe_with_laps(&mut self, s: &SimSnapshot, laps: Option<u32>) -> Option<usize> {
        if s.tick == 0 {
            // Restart: the previous attempt's post-finish samples end here.
            if let Err(e) = self.finish_tail() {
                eprintln!("Replay tail not written: {e}");
            }
            self.ticks.clear();
            self.horns.clear();
            self.finished = None;
            self.finished_data = None;
            self.finished_cp_stunts.clear();
            self.tail_written = false;
            self.air_ticks = [0; 4];
        } else if self.last.as_ref().is_some_and(|l| l.tick == s.tick) {
            return None;
        }
        let expected = self.ticks.len() as u64;
        if s.tick > expected {
            // Missed snapshots: repeat the last state so indices stay tick-aligned.
            let fill = self.ticks.last().copied().unwrap_or_else(|| GhostTick::from_snapshot(s));
            self.ticks.resize(s.tick as usize, fill);
        }
        self.ticks.truncate(s.tick as usize);
        self.ticks.push(GhostTick::from_snapshot(s));
        self.last = Some(s.clone());
        match laps {
            Some(l) => self.splits.observe_laps(s, l),
            None => self.splits.observe(s),
        }
    }

    fn finish_tail_if_due(&mut self, s: &SimSnapshot) {
        let due = self
            .finished_data
            .as_ref()
            .and_then(|d| d.finish_ms)
            .is_some_and(|f| s.race_time_ms >= u64::from(f + POST_FINISH_MS));
        if due && let Err(e) = self.finish_tail() {
            eprintln!("Replay tail not written: {e}");
        }
    }

    /// Rewrites the finished run with the samples recorded after the finish (up to
    /// [`POST_FINISH_MS`]), like the game's ghosts, and replaces the autosave if this run made it.
    /// Called automatically once that time has passed or on a restart; call it yourself before
    /// leaving the track. Returns the updated run (`None`: no finished run, or already done).
    pub fn finish_tail(&mut self) -> Result<Option<FinishedRun>, RecorderError> {
        if self.tail_written {
            return Ok(None);
        }
        let (Some(mut data), Some(mut run)) = (self.finished_data.clone(), self.finished.clone()) else {
            return Ok(None);
        };
        self.tail_written = true;
        let last_ms = (self.ticks.len().saturating_sub(1) as u32) * TICK_MS;
        let end = last_ms.min(run.finish_ms + POST_FINISH_MS);
        if end <= run.finish_ms {
            return Ok(None);
        }
        data.samples = self.file_samples(end);
        run.replay = write_replay_with_checkpoint_stunts(&data, &self.finished_cp_stunts, &self.options)?;
        if let Some(path) = &run.autosaved {
            write_atomic(path, &run.replay)?;
        }
        self.finished = Some(run.clone());
        Ok(Some(run))
    }

    /// The horn key went down or up at the race time of the last snapshot. The game stores it with the
    /// inputs (`s_InputVehicleHorn`, action "Horn"); ForeverValidator has no horn, so it is kept here.
    /// Ignored before the start and after the finish.
    pub fn horn(&mut self, pressed: bool) {
        let Some(last) = &self.last else { return };
        if last.race_time_ms == 0 || self.finished.is_some() {
            return;
        }
        self.horns.push(FvInputEvent {
            time_ms: last.race_time_ms as i32,
            action: crate::writer::ACTION_HORN,
            kind: sys::FV_VALUE_SWITCH,
            switch_state: if pressed { sys::FV_SWITCH_PRESSED } else { sys::FV_SWITCH_RELEASED },
            reserved: 0,
            analog: 0,
        });
    }

    /// The run as replay data (finished or not) from the simulation's input list.
    pub fn run_data(&self, sim: &ForeverSimulation) -> Result<RunData, RecorderError> {
        let last = self.last.as_ref().ok_or_else(|| RecorderError("no state recorded yet".into()))?;
        let finish_ms = last.finish_time_ms.filter(|_| last.race_completed);
        let end_ms = finish_ms.unwrap_or(last.race_time_ms as u32);
        Ok(RunData {
            challenge: self.challenge.clone(),
            map: self.map.clone(),
            vehicle: self.vehicle.clone(),
            player: self.player.clone(),
            events: {
                let mut events = sim.inputs()?;
                events.extend(self.horns.iter().copied());
                events.sort_by_key(|e| e.time_ms);
                events
            },
            finish_ms,
            end_ms,
            checkpoints: self.splits.times.clone(),
            respawns: sim.raw_state().respawn_count,
            stunt_score: self.stunt_score(),
            samples: self.file_samples(end_ms),
        })
    }

    /// Ghost samples on the game's 100 ms grid (sample i = tick 10*i - 1), up to race time `end_ms`.
    fn file_samples(&self, end_ms: u32) -> Vec<GhostTick> {
        let per = (SAMPLE_PERIOD_MS / TICK_MS) as usize;
        let lag = (SAMPLE_LAG_MS / TICK_MS) as usize;
        let last_tick = ((end_ms / TICK_MS) as usize).min(self.ticks.len().saturating_sub(1));
        let mut out = Vec::new();
        for i in 0.. {
            let tick = if i == 0 { 0 } else { i * per - lag };
            if tick > last_tick {
                break;
            }
            let mut t = self.ticks[tick];
            if i == 0 {
                // The game's first sample is the car at rest before the start.
                t.velocity = [0.0; 3];
                t.vehicle = VehicleBytes::default();
            }
            out.push(t);
        }
        out
    }

    /// The attempt so far as a ghost (every tick).
    pub fn ghost(&self) -> GhostTrack {
        let last = self.last.as_ref();
        GhostTrack {
            source: GhostSource::Simulation,
            period_ms: TICK_MS,
            lag_ms: 0,
            ticks: self.ticks.clone(),
            checkpoint_ms: self.splits.times.clone(),
            finish_ms: last.and_then(|l| l.finish_time_ms.filter(|_| l.race_completed)),
            checkpoints_total: last.map_or(0, |l| l.checkpoints_total),
            map_uid: self.map.uid().to_string(),
            player: self.player.nickname.clone(),
            avatar: self.player.avatar.clone(),
        }
    }

    /// Finishes the attempt: builds the replay and replaces the track's autosave if the run is
    /// faster than it (or there is none). Returns `None` if the last snapshot is not a finish.
    pub fn finish(&mut self, sim: &ForeverSimulation) -> Result<Option<FinishedRun>, RecorderError> {
        let Some(finish_ms) = self.last.as_ref().and_then(|l| l.finish_time_ms.filter(|_| l.race_completed)) else {
            return Ok(None);
        };
        if let Some(done) = &self.finished {
            return Ok(Some(done.clone()));
        }
        let data = self.run_data(sim)?;
        let cp_stunts = self.checkpoint_stunts.clone();
        let replay = write_replay_with_checkpoint_stunts(&data, &cp_stunts, &self.options)?;
        self.finished_data = Some(data);
        self.finished_cp_stunts = cp_stunts;
        self.tail_written = false;
        let previous_best_ms = self.store.autosave_time(&self.map);
        if let Some(records) = &self.records
            && previous_best_ms.is_some()
        {
            import_autosave(records, &self.store.autosave_path(&self.map));
        }
        let mut autosaved = None;
        if self.autosave && previous_best_ms.is_none_or(|best| finish_ms < best) {
            let path = self.store.autosave_path(&self.map);
            std::fs::create_dir_all(self.store.autosave_path(&self.map).parent().unwrap_or(self.store.root()))?;
            write_atomic(&path, &replay)?;
            autosaved = Some(path);
        }
        let record = self.records.as_ref().and_then(|store| {
            let entry = RunRecord {
                map_uid: self.map.uid().to_string(),
                map_name: self.map.name.clone(),
                finish_ms,
                unix_ms: now_unix_ms(),
                login: self.player.login.clone(),
                nickname: self.player.nickname.clone(),
                respawns: self.finished_data.as_ref().map_or(0, |d| d.respawns),
                checkpoints: self.splits.times.clone(),
                replay: autosaved.clone(),
            };
            store.submit(entry).map_err(|e| eprintln!("Best time not saved: {e}")).ok()
        });
        let run = FinishedRun { finish_ms, replay, previous_best_ms, autosaved, ghost: self.ghost(), record };
        self.finished = Some(run.clone());
        Ok(Some(run))
    }

    /// The attempt as a file of its own, taken when it is over: before the restart or on leaving the track. `None`: too
    /// short, or autosaves are off.
    pub fn take_try(&mut self, sim: &ForeverSimulation) -> Result<Option<Try>, RecorderError> {
        let Some(last) = self.last.as_ref().filter(|l| (self.autosave || self.attempts_only.is_some()) && l.race_time_ms >= u64::from(tries::SHORTEST_MS)) else { return Ok(None) };
        let end_ms = last.race_time_ms as u32;
        self.finish_tail()?;
        let content = match &self.finished {
            Some(f) => tries::Content::Written(f.replay.clone()),
            None => tries::Content::Data {
                data: Box::new(self.run_data(sim)?),
                checkpoint_stunts: self.checkpoint_stunts.clone(),
                options: self.options.clone(),
            },
        };
        let mut label = tries::label(self.finished.as_ref().map(|f| f.finish_ms), end_ms, self.splits.times.len());
        label.push_str(self.attempts_only.as_deref().unwrap_or_default());
        let (dir, prefix) = self.store.tries(&self.map);
        Ok(Some(Try { dir, prefix, label, content }))
    }

    /// Saves the current attempt (finished or not) under `replays\<name>.Replay.Gbx`.
    pub fn save_as(&self, sim: &ForeverSimulation, name: &str) -> Result<PathBuf, RecorderError> {
        let bytes = match &self.finished {
            Some(f) => f.replay.clone(),
            None => write_replay_with_checkpoint_stunts(
                &self.run_data(sim)?,
                &self.checkpoint_stunts,
                &self.options,
            )?,
        };
        self.store.save(name, &bytes)
    }

    /// Default file name like the game's: `<login>_<map>_<time>`.
    pub fn default_name(&self) -> String {
        let time = self.finished.as_ref().map_or_else(|| "DNF".to_string(), |f| format_time(f.finish_ms));
        format!("{}_{}_{}", self.player.login, strip_codes(&self.map.name), time)
    }
}

/// Enters an autosave written before the records existed, so that its time counts as the best.
fn import_autosave(records: &RecordStore, path: &Path) {
    let Ok(file) = ReplayFile::read_path(path) else { return };
    let Some(entry) = RunRecord::from_replay(&file, path) else { return };
    if matches!(records.best(&entry.map_uid), Ok(None))
        && let Err(e) = records.submit(entry)
    {
        eprintln!("Autosave not added to the best times: {e}");
    }
}

/// Vehicle state of the current tick from the simulation (`air_ticks` carries the suspension estimate).
fn sim_vehicle(s: &SimSnapshot, sim: &ForeverSimulation, air_ticks: &mut [u32; 4]) -> crate::samples::VehicleInputs {
    let st = sim.raw_state();
    let c = &st.car;
    let mut v = vehicle_inputs(s);
    v.steer = st.steering;
    v.gas = st.accelerate;
    v.brake = st.brake;
    v.wheel_turns = sim.wheel_turns().unwrap_or_default();
    v.wheel_steer = sim.wheel_states().map_or(0.0, |w| w[0].steer);
    v.surface = c.wheel_surface;
    v.contact = c.wheel_contact.map(|x| x != 0);
    v.sliding = c.wheel_sliding.map(|x| x != 0);
    v.burnout = c.burning != 0;
    v.turbo = c.turbo > 0.0;
    // FV does not export the suspension travel: on the ground the game mostly stores the rest value,
    // in the air the wheel extends to about SUSPENSION_IN_AIR.
    for (k, air) in air_ticks.iter_mut().enumerate() {
        *air = if v.contact[k] { 0 } else { air.saturating_add(1) };
        v.suspension[k] = SUSPENSION_IN_AIR * (*air as f32 / SUSPENSION_EXTEND_TICKS).min(1.0);
    }
    v
}

/// `<ct>` of the race settings: 1 for tracks of a campaign folder, else 3 (see [`WriteOptions::context`]).
fn play_context(scenario: &Path) -> u32 {
    let campaign = scenario.components().any(|c| c.as_os_str().eq_ignore_ascii_case("Campaigns"));
    if campaign { 1 } else { 3 }
}

fn format_time(ms: u32) -> String {
    format!("{}'{:02}''{:02}", ms / 60_000, ms / 1000 % 60, ms % 1000 / 10)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_file_safe() {
        assert_eq!(strip_codes("$o$09fAb$fffc12$09f!$z A$$B"), "Abc12! A$B");
        assert_eq!(file_safe("a/b:c*?"), "a_b_c__");
        assert_eq!(file_safe("  "), "replay");
        assert_eq!(format_time(48_690), "0'48''69");
    }
}
