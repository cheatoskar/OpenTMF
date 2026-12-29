//! Ghost tracks: one compact sample per physics tick, computed once by re-simulating a replay.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

#[cfg(feature = "physics")]
use std::{path::PathBuf, sync::Arc, thread::JoinHandle};

#[cfg(feature = "physics")]
use tmf_physics::ForeverSimulation;
#[cfg(feature = "physics")]
use tmf_scene::{Mode, Simulation, TICK_MS};
use tmf_scene::{SimError, SimResult, SimSnapshot};

use crate::file::ReplayFile;
use crate::samples::{VehicleBytes, VehicleInputs};

/// Car state of one tick. Rotation is quantized to i16 (error < 4e-5 per component);
/// position, speed and rpm are stored exactly.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GhostTick {
    pub position: [f32; 3],
    rotation: [i16; 4],
    pub velocity: [f32; 3],
    pub rpm: f32,
    pub gear: i8,
    /// Bit i = wheel i has ground contact (order as `tmf_scene::WHEEL_NAMES`).
    pub wheel_contact: u8,
    /// Vehicle state bytes of the game's ghost samples (wheels, steering, ...). From a snapshot only
    /// the parts it carries are set; [`crate::RunRecorder::observe_sim`] fills in the rest.
    pub vehicle: VehicleBytes,
}

impl GhostTick {
    pub fn new(position: [f32; 3], rotation: [f32; 4], velocity: [f32; 3]) -> GhostTick {
        GhostTick { position, rotation: quantize_quat(rotation), velocity, ..Default::default() }
    }

    pub fn from_snapshot(s: &SimSnapshot) -> GhostTick {
        GhostTick {
            position: s.car.position,
            rotation: quantize_quat(s.car.rotation),
            velocity: s.car.linear_velocity,
            rpm: s.car.rpm,
            gear: s.car.gear.clamp(i8::MIN as i32, i8::MAX as i32) as i8,
            wheel_contact: s.car.wheel_contact.iter().enumerate().fold(0, |m, (i, &c)| m | (u8::from(c) << i)),
            vehicle: VehicleBytes::encode(&vehicle_inputs(s)),
        }
    }

    pub fn rotation(&self) -> [f32; 4] {
        normalize(self.rotation.map(|v| f32::from(v) / 32767.0))
    }
}

/// The vehicle values a snapshot carries (no inputs, wheels or surfaces).
pub fn vehicle_inputs(s: &SimSnapshot) -> VehicleInputs {
    let local = rotate_inverse(s.car.rotation, s.car.linear_velocity);
    VehicleInputs {
        angular_velocity: s.car.angular_velocity,
        forward_speed: local[2],
        side_speed: local[0],
        rpm: s.car.rpm,
        contact: s.car.wheel_contact,
        ..Default::default()
    }
}

/// `v` in the frame of the unit quaternion `q` (`[x, y, z, w]`).
fn rotate_inverse(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let u = [-q[0], -q[1], -q[2]];
    let cross =
        |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let t = cross(u, v).map(|c| 2.0 * c);
    let ut = cross(u, t);
    std::array::from_fn(|i| v[i] + q[3] * t[i] + ut[i])
}

fn quantize_quat(q: [f32; 4]) -> [i16; 4] {
    let q = normalize(q);
    q.map(|v| (v.clamp(-1.0, 1.0) * 32767.0).round() as i16)
}

pub(crate) fn normalize(q: [f32; 4]) -> [f32; 4] {
    let n = q.iter().map(|v| v * v).sum::<f32>().sqrt();
    if n > 0.0 { q.map(|v| v / n) } else { [0.0, 0.0, 0.0, 1.0] }
}

/// Interpolated ghost pose for rendering.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GhostPose {
    pub race_time_ms: f64,
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub velocity: [f32; 3],
    /// Speed in m/s (length of `velocity`).
    pub speed: f32,
    pub rpm: f32,
    pub gear: i32,
    pub wheel_contact: [bool; 4],
}

/// Where a [`GhostTrack`] came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GhostSource {
    /// Re-simulated with ForeverValidator, one sample per 10 ms tick (exact).
    Simulation,
    /// Decoded from the replay's recorded ghost samples (every 100 ms, no physics run).
    RecordedSamples,
}

#[derive(Clone, Debug)]
pub struct GhostTrack {
    pub source: GhostSource,
    /// Sample spacing in ms (10 for simulation, usually 100 for recorded samples).
    pub period_ms: u32,
    /// `ticks[i]` (i > 0) is the state at race time `i * period_ms - lag_ms`; `ticks[0]` the start.
    pub lag_ms: u32,
    pub ticks: Vec<GhostTick>,
    /// Race time at which each checkpoint was taken; the last entry is the finish if `finish_ms` is set.
    pub checkpoint_ms: Vec<u32>,
    pub finish_ms: Option<u32>,
    pub checkpoints_total: u32,
    pub map_uid: String,
    pub player: String,
    /// The player's avatar picture as the replay names it (`Skins\Avatars\...`), empty without one.
    pub avatar: String,
}

#[cfg(feature = "physics")]
impl GhostTrack {
    /// Re-simulates the replay (blocking). Opening the track dominates (~3 s); stepping is ~50 µs per tick.
    pub fn from_replay(packs: &Path, replay: &Path) -> SimResult<GhostTrack> {
        Self::from_replay_with(packs, replay, &Progress::default())
    }

    pub fn from_replay_with(packs: &Path, replay: &Path, progress: &Progress) -> SimResult<GhostTrack> {
        Self::from_replay_nth(packs, replay, 0, progress)
    }

    /// Like [`from_replay_with`](Self::from_replay_with) for ghost `n` of the replay (campaign replays hold four:
    /// author, gold, silver, bronze, see [`ReplayFile::medal_ghost`]). Ghost 0 of an ordinary file is simulated
    /// straight from the file; any other ghost, and files whose sample buffer needs repair, go through a temporary
    /// single-ghost copy ([`crate::extract`]).
    pub fn from_replay_nth(packs: &Path, replay: &Path, n: usize, progress: &Progress) -> SimResult<GhostTrack> {
        if let Ok(file) = ReplayFile::read_path(replay)
            && crate::legacy::recorded_only(&file)
        {
            return Self::from_file_ghost(&file, n);
        }
        let legacy_dir = std::env::temp_dir().join(format!("tmf-ghosts-{}", std::process::id()));
        let legacy = crate::legacy::write_fv_compatible(replay, &legacy_dir).ok().flatten();
        let replay = legacy.as_deref().unwrap_or(replay);
        let file = ReplayFile::read_path(replay).map_err(|e| SimError(e.to_string()))?;
        let ghost = file.ghost_at(n).ok_or_else(|| SimError(format!("replay has no ghost {n}")))?;
        let repair = ghost.samples.as_ref().is_some_and(|s| s.trailing_samples > 0);
        let mut temp = None;
        let open_path = if n == 0 && !repair {
            replay.to_path_buf()
        } else {
            let dir = std::env::temp_dir().join(format!("tmf-ghosts-{}", std::process::id()));
            let p = crate::extract::write_single_ghost(replay, n, &dir).map_err(|e| SimError(e.to_string()))?;
            temp = Some(p.clone());
            p
        };
        let opened = ForeverSimulation::open(packs, &open_path, Mode::Replay);
        for p in temp.iter().chain(&legacy) {
            let _ = std::fs::remove_file(p);
        }
        let mut sim = opened?;
        progress.total.store(sim.remaining_ticks(), Ordering::Relaxed);
        let mut track = GhostTrack {
            source: GhostSource::Simulation,
            period_ms: TICK_MS,
            lag_ms: 0,
            ticks: Vec::with_capacity(sim.remaining_ticks() as usize + 1),
            checkpoint_ms: Vec::new(),
            finish_ms: None,
            checkpoints_total: 0,
            map_uid: file.info.as_ref().map(|i| i.map.id.as_str().to_string()).unwrap_or_default(),
            player: ghost_player(&file, ghost),
            avatar: ghost.avatar.clone(),
        };
        let mut recorder = SplitRecorder::default();
        let mut snap = sim.snapshot()?;
        loop {
            track.ticks.push(GhostTick::from_snapshot(&snap));
            recorder.observe(&snap);
            progress.done.store(snap.tick, Ordering::Relaxed);
            if snap.race_completed || sim.remaining_ticks() == 0 {
                break;
            }
            if progress.cancel.load(Ordering::Relaxed) {
                return Err(SimError("ghost computation cancelled".into()));
            }
            snap = sim.step(1)?;
        }
        track.checkpoints_total = snap.checkpoints_total;
        track.checkpoint_ms = recorder.times;
        track.finish_ms = snap.finish_time_ms;
        progress.done.store(progress.total.load(Ordering::Relaxed), Ordering::Relaxed);
        Ok(track)
    }
}

impl GhostTrack {
    /// Ghost from the replay's recorded samples, without running the physics.
    ///
    /// Much faster to load (no pack loading, no simulation) but only 100 ms resolution,
    /// approximate rotation/speed (the game quantizes them) and no rpm/gear.
    /// Splits and finish come from the ghost's checkpoint chunk.
    pub fn from_recorded_samples(replay: &Path) -> SimResult<GhostTrack> {
        Self::from_recorded_samples_nth(replay, 0)
    }

    /// [`from_recorded_samples`](Self::from_recorded_samples) for ghost `n` of the replay.
    pub fn from_recorded_samples_nth(replay: &Path, n: usize) -> SimResult<GhostTrack> {
        let file = ReplayFile::read_path(replay).map_err(|e| SimError(e.to_string()))?;
        Self::from_file_ghost(&file, n)
    }

    /// Ghost `n` of an already parsed replay, from its recorded samples.
    pub fn from_file_ghost(file: &ReplayFile, n: usize) -> SimResult<GhostTrack> {
        let ghost = file.ghost_at(n).ok_or_else(|| SimError(format!("replay has no ghost {n}")))?;
        let samples = ghost.samples.as_ref().filter(|s| s.count() > 0).ok_or_else(|| {
            SimError("replay contains no ghost samples".into())
        })?;
        let ticks = (0..samples.count())
            .map(|i| crate::samples::decode(samples.sample(i)))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| SimError(e.to_string()))?;
        // Files with trailing samples describe a different attempt in the time fields; the checkpoints belong to the run.
        let from_checkpoints = if samples.trailing_samples > 0 { ghost.checkpoints.last().map(|c| c.0) } else { None };
        let finish_ms = from_checkpoints
            .or(ghost.race_time_ms)
            .or(file.info.as_ref().filter(|_| n == 0).and_then(|i| i.time_ms));
        Ok(GhostTrack {
            source: GhostSource::RecordedSamples,
            period_ms: samples.period_ms,
            lag_ms: crate::samples::SAMPLE_LAG_MS,
            ticks,
            checkpoint_ms: ghost.checkpoints.iter().map(|c| c.0).collect(),
            finish_ms,
            checkpoints_total: ghost.checkpoints.len() as u32,
            map_uid: file.info.as_ref().map(|i| i.map.id.as_str().to_string()).unwrap_or(ghost.map_uid.clone()),
            player: ghost_player(file, ghost),
            avatar: ghost.avatar.clone(),
        })
    }

    /// Race time of the last sample.
    pub fn duration_ms(&self) -> u32 {
        ((self.ticks.len().saturating_sub(1) as u32) * self.period_ms).saturating_sub(self.lag_ms)
    }

    /// Pose at `race_time_ms`, linearly interpolated (rotation: shortest-path nlerp).
    /// Clamped to the first/last sample; `None` only for an empty track.
    pub fn pose_at(&self, race_time_ms: f64) -> Option<GhostPose> {
        let last = self.ticks.len().checked_sub(1)?;
        let shifted = if race_time_ms > 0.0 { race_time_ms + f64::from(self.lag_ms) } else { race_time_ms };
        let t = (shifted / f64::from(self.period_ms)).clamp(0.0, last as f64);
        let i = (t.floor() as usize).min(last);
        let f = (t - i as f64) as f32;
        let a = &self.ticks[i];
        let b = &self.ticks[(i + 1).min(last)];
        let (a_rot, mut b_rot) = (a.rotation(), b.rotation());
        if dot4(a_rot, b_rot) < 0.0 {
            b_rot = b_rot.map(|v| -v);
        }
        let rotation = if f == 0.0 { a_rot } else { normalize(lerp4(a_rot, b_rot, f)) };
        let velocity = if f == 0.0 { a.velocity } else { lerp3(a.velocity, b.velocity, f) };
        let near = if f < 0.5 { a } else { b };
        if self.source == GhostSource::RecordedSamples && crate::samples::torn(a, b, self.period_ms) {
            let s = (f - f.round()) * self.period_ms as f32 / 1000.0;
            return Some(GhostPose {
                race_time_ms,
                position: std::array::from_fn(|k| near.position[k] + near.velocity[k] * s),
                rotation: near.rotation(),
                velocity: near.velocity,
                speed: near.velocity.iter().map(|v| v * v).sum::<f32>().sqrt(),
                rpm: near.rpm,
                gear: i32::from(near.gear),
                wheel_contact: std::array::from_fn(|w| near.wheel_contact >> w & 1 != 0),
            });
        }
        Some(GhostPose {
            race_time_ms: race_time_ms.clamp(0.0, f64::from(self.duration_ms())),
            position: if f == 0.0 { a.position } else { lerp3(a.position, b.position, f) },
            rotation,
            velocity,
            speed: velocity.iter().map(|v| v * v).sum::<f32>().sqrt(),
            rpm: a.rpm + (b.rpm - a.rpm) * f,
            gear: i32::from(near.gear),
            wheel_contact: std::array::from_fn(|w| near.wheel_contact >> w & 1 != 0),
        })
    }

    /// Approximate memory use of the samples in bytes.
    pub fn sample_bytes(&self) -> usize {
        self.ticks.len() * std::mem::size_of::<GhostTick>()
    }
}

/// Header nickname for the first ghost, the ghost's own nickname for the others.
fn ghost_player(file: &ReplayFile, ghost: &crate::file::GhostRecord) -> String {
    let own = file.info.as_ref().map(|i| i.nickname.clone()).filter(|_| std::ptr::eq(ghost, &file.ghost));
    own.unwrap_or_else(|| ghost.nickname.clone())
}

pub(crate) fn lerp3(a: [f32; 3], b: [f32; 3], f: f32) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * f)
}
pub(crate) fn lerp4(a: [f32; 4], b: [f32; 4], f: f32) -> [f32; 4] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * f)
}
pub(crate) fn dot4(a: [f32; 4], b: [f32; 4]) -> f32 {
    (0..4).map(|i| a[i] * b[i]).sum()
}

/// Collects checkpoint times from consecutive snapshots of one run.
#[derive(Clone, Debug, Default)]
pub struct SplitRecorder {
    pub times: Vec<u32>,
    collected: u32,
    laps: u32,
}

impl SplitRecorder {
    /// Returns the index of a checkpoint taken in this snapshot. Lap lines of multi-lap tracks count as
    /// checkpoints, like in the game's ghost checkpoint list (`checkpoints_collected` does not count
    /// them, `laps_completed` does).
    pub fn observe(&mut self, s: &SimSnapshot) -> Option<usize> {
        self.observe_laps(s, s.laps_completed)
    }

    /// [`observe`](Self::observe) with the lap count from elsewhere (e.g. `ForeverSimulation::raw_state()`);
    /// the larger of both counts wins.
    pub fn observe_laps(&mut self, s: &SimSnapshot, completed_laps: u32) -> Option<usize> {
        if s.tick == 0 {
            self.times.clear();
            self.collected = 0;
            self.laps = 0;
        }
        let mut new = None;
        while self.collected < s.checkpoints_collected {
            self.collected += 1;
            self.times.push(s.race_time_ms as u32);
            new = Some(self.times.len() - 1);
        }
        if let Some(f) = s.finish_time_ms {
            // The finish may be registered without a checkpoint count change.
            if s.race_completed && self.times.last() != Some(&f) {
                self.times.push(f);
                new = Some(self.times.len() - 1);
            }
        }
        if !s.race_completed {
            while self.laps < completed_laps.max(s.laps_completed) {
                self.laps += 1;
                self.times.push(s.race_time_ms as u32);
                new = Some(self.times.len() - 1);
            }
        }
        new
    }
}

/// Shared progress of a background ghost computation.
#[derive(Debug, Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub cancel: AtomicBool,
}

impl Progress {
    /// 0.0 ..= 1.0 (0 until the replay is loaded).
    pub fn fraction(&self) -> f32 {
        let total = self.total.load(Ordering::Relaxed);
        if total == 0 { 0.0 } else { (self.done.load(Ordering::Relaxed) as f32 / total as f32).min(1.0) }
    }
}

/// Computes a [`GhostTrack`] on its own thread.
#[cfg(feature = "physics")]
pub struct GhostLoader {
    progress: Arc<Progress>,
    handle: Option<JoinHandle<SimResult<GhostTrack>>>,
    pub replay: PathBuf,
}

#[cfg(feature = "physics")]
impl GhostLoader {
    pub fn spawn(packs: PathBuf, replay: PathBuf) -> GhostLoader {
        Self::spawn_nth(packs, replay, 0)
    }

    /// Loader for ghost `n` of the replay.
    pub fn spawn_nth(packs: PathBuf, replay: PathBuf, n: usize) -> GhostLoader {
        let progress = Arc::new(Progress::default());
        let p = progress.clone();
        let r = replay.clone();
        let handle = std::thread::Builder::new()
            .name("ghost-loader".into())
            .spawn(move || GhostTrack::from_replay_nth(&packs, &r, n, &p))
            .expect("spawn ghost thread");
        GhostLoader { progress, handle: Some(handle), replay }
    }

    pub fn progress(&self) -> f32 {
        self.progress.fraction()
    }

    pub fn is_finished(&self) -> bool {
        self.handle.as_ref().is_none_or(|h| h.is_finished())
    }

    /// Result once finished; `None` while running or after it was taken.
    pub fn try_take(&mut self) -> Option<SimResult<GhostTrack>> {
        if !self.handle.as_ref()?.is_finished() {
            return None;
        }
        Some(join(self.handle.take()?))
    }

    pub fn wait(mut self) -> SimResult<GhostTrack> {
        join(self.handle.take().expect("result already taken"))
    }

    pub fn cancel(&self) {
        self.progress.cancel.store(true, Ordering::Relaxed);
    }
}

#[cfg(feature = "physics")]
impl Drop for GhostLoader {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(feature = "physics")]
fn join(h: JoinHandle<SimResult<GhostTrack>>) -> SimResult<GhostTrack> {
    h.join().unwrap_or_else(|_| Err(SimError("ghost thread crashed".into())))
}
