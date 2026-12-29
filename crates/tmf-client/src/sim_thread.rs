//! Sim thread: owns the `Simulation`, runs the fixed 100 Hz clock and publishes the last two snapshots to the
//! render thread. Physics depends only on the wall clock and the accumulator, never on the render rate
//! (replays stay 1:1).
//!
//! Start phase: the physics has no countdown (race time 0 = car ready). After start and after each restart
//! the sim thread therefore holds the simulation for `countdown`; inputs from that time are buffered and fed
//! in order at the start signal. The render thread reads the remaining time from an atomic (no lock).
//! While held, the car is shown at its tick-0 pose and settles after the start signal, as in the original.

use crate::timing::{TICK_NS, TickClock};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tmf_rules::{ChallengeRules, GameMode, MedalTargets, RaceEvent, RaceHud, RaceTracker, RunResult};
use tmf_scene::{CameraPose, Input, RaceCamera, SimSnapshot, Simulation, WheelState};

/// What the rules say about the current attempt; follows every published snapshot.
#[derive(Clone, Debug, Default)]
pub struct RaceStatus {
    pub hud: RaceHud,
    /// Set once the attempt is finished; `None` again after a restart.
    pub result: Option<Arc<RunResult>>,
}

/// Rules of a plain race without header data (mock runs, tracks whose header cannot be read).
pub fn fallback_rules() -> ChallengeRules {
    ChallengeRules {
        mode: GameMode::Race,
        header_laps: 0,
        medals: MedalTargets::from_header(GameMode::Race, [None; 3], None, None),
        time_limit_ms: None,
    }
}

fn observe(tracker: &mut RaceTracker, snap: &SimSnapshot, result: &mut Option<Arc<RunResult>>) {
    let events = tracker.observe(snap);
    PLUGIN_SINK.with(|s| {
        if let Some(sh) = s.borrow().as_ref().filter(|sh| sh.plugin_collect.load(Ordering::Relaxed)) {
            collect_plugin_events(sh, snap, &events);
        }
    });
    for e in events {
        match e {
            RaceEvent::Restarted => *result = None,
            RaceEvent::Finished(r) => *result = Some(Arc::new(r)),
            _ => {}
        }
    }
}

/// A race event for plugins, with the values of the tick that caused it (spec 6.3 of docs/PLUGIN-API.md).
#[derive(Clone, Debug)]
pub struct PluginTick {
    pub kind: PluginTickKind,
    pub race_time_ms: i32,
    pub checkpoint_index: i32,
    pub lap: i32,
    pub respawns: i32,
    pub speed_kmh: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginTickKind {
    Restart,
    Checkpoint,
    Respawn,
    Finish,
}

thread_local! {
    /// The sim thread's own `Shared`, for plugin events; unset in tests and other threads.
    static PLUGIN_SINK: std::cell::RefCell<Option<Arc<Shared>>> = const { std::cell::RefCell::new(None) };
}

fn collect_plugin_events(sh: &Shared, snap: &SimSnapshot, events: &[RaceEvent]) {
    let v = snap.car.linear_velocity;
    let speed = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(snap.car.signed_speed.abs()) * 3.6;
    let finish_ms = events.iter().find_map(|e| if let RaceEvent::Finished(r) = e { r.finish_time_ms } else { None });
    let mut out = sh.plugin_events.lock().unwrap_or_else(|e| e.into_inner());
    for e in events {
        let t = |kind, time: u32, cp: i32, lap: i32| PluginTick {
            kind,
            race_time_ms: time.min(i32::MAX as u32) as i32,
            checkpoint_index: cp,
            lap,
            respawns: snap.respawn_count as i32,
            speed_kmh: speed,
        };
        match e {
            RaceEvent::Restarted => out.push(t(PluginTickKind::Restart, 0, -1, 0)),
            // The finish line is reported as FINISH only, like Horizon.
            RaceEvent::Checkpoint(s) if Some(s.race_time_ms) != finish_ms => {
                out.push(t(PluginTickKind::Checkpoint, s.race_time_ms, s.index as i32, s.lap as i32))
            }
            RaceEvent::Respawned { .. } => out.push(t(PluginTickKind::Respawn, snap.race_time_ms.min(u64::from(u32::MAX)) as u32, -1, 0)),
            RaceEvent::Finished(r) => {
                let mut f = t(PluginTickKind::Finish, r.finish_time_ms.unwrap_or(0), -1, r.laps.len().saturating_sub(1) as i32);
                f.respawns = r.respawns as i32;
                out.push(f);
            }
            _ => {}
        }
    }
    if out.len() > 256 {
        let n = out.len() - 256;
        out.drain(..n);
    }
}

/// Snapshot plus the per-tick visuals (wheels, race cameras) that only the simulation can answer.
#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub snap: SimSnapshot,
    pub wheels: Option<[WheelState; 4]>,
    /// Surface id and sliding per wheel (particles).
    pub ground: Option<[(u16, bool); 4]>,
    /// Lateral slip per wheel (skid sound).
    pub slip: Option<[tmf_scene::WheelSlip; 4]>,
    /// Turbo state of the car (0 none, 1 turbo, 2 turbo2); turbo sound.
    pub turbo: Option<u8>,
    /// Feedback springs that tilt the body (`Simulation::body_tilt`).
    pub tilt: Option<tmf_scene::BodyTilt>,
    /// Indexed by [`cam_index`].
    pub cams: [Option<CameraPose>; 3],
    /// The car stands in a portal, partly on its other side (`Simulation::portal_inside`).
    pub in_portal: bool,
}

pub const RACE_CAMERAS: [RaceCamera; 3] = [RaceCamera::Close, RaceCamera::Far, RaceCamera::Cockpit];

pub fn cam_index(c: RaceCamera) -> usize {
    match c {
        RaceCamera::Close => 0,
        RaceCamera::Far => 1,
        RaceCamera::Cockpit => 2,
    }
}

impl Frame {
    /// Must be called right after the step that produced `snap`.
    pub fn capture(sim: &dyn Simulation, snap: SimSnapshot) -> Frame {
        Frame { snap, wheels: sim.wheel_states(), ground: sim.wheel_ground(), slip: sim.wheel_slip(), turbo: sim.turbo_type(), tilt: sim.body_tilt(), cams: RACE_CAMERAS.map(|c| sim.race_camera(c)), in_portal: sim.portal_inside().is_some() }
    }
}

/// Tick of the settled start pose: by 0.12 s the car has dropped onto the block (befund-shader-formeln 13.9).
#[cfg(all(test, feature = "fv"))]
const SETTLED_TICK: u32 = 12;

/// Resting pose at the start (measurements only): FV's tick-0 car floats ~19 cm above the start block and settles
/// in the first ticks of the race. Height, wheel contact and suspension come from a throwaway run of
/// [`SETTLED_TICK`] ticks that `restart()` undoes. The countdown does not show it (see `spawn_with_rules`).
#[cfg(all(test, feature = "fv"))]
pub(crate) fn rest_frame(sim: &mut dyn Simulation, start: &Frame) -> tmf_scene::SimResult<Frame> {
    let s = sim.step(SETTLED_TICK)?;
    let settled = Frame::capture(sim, s);
    sim.restart()?;
    Ok(rest_pose(start, &settled))
}

#[cfg(test)]
fn rest_pose(start: &Frame, settled: &Frame) -> Frame {
    let mut f = start.clone();
    let dy = settled.snap.car.position[1] - start.snap.car.position[1];
    let car = &mut f.snap.car;
    car.position[1] += dy;
    car.linear_velocity = [0.0; 3];
    car.angular_velocity = [0.0; 3];
    car.wheel_contact = settled.snap.car.wheel_contact;
    for e in &mut f.snap.car_ellipsoids {
        e.center[1] += dy;
    }
    if let (Some(w), Some(sw)) = (f.wheels.as_mut(), settled.wheels) {
        for (w, sw) in w.iter_mut().zip(sw) {
            w.suspension = sw.suspension;
        }
    }
    // The race cameras were reset onto the floating car; keep their framing relative to the car.
    for c in f.cams.iter_mut().flatten() {
        c.position[1] += dy;
    }
    f
}

#[derive(Debug, Clone, Copy)]
pub enum Cmd {
    Input(Input),
    Restart,
    /// A new attempt whose start signal is given at this moment (network play: the same for all players).
    StartAt(Instant),
    /// Plays the inputs of the run just driven again from the start, without countdown; live input is
    /// ignored until the next `Restart`.
    PlayRun,
    Begin,
    /// Freezes the clock (pause menu); a restart also unpauses.
    Pause(bool),
    /// Playback speed (replays): scales the wall clock, the ticks stay 10 ms of game time.
    Speed(f32),
    /// Shows a recorded race from this tick on, also while paused (`Simulation::seek`).
    Seek(u64),
    Quit,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SimConfig {
    pub countdown: Duration,
    /// Wait for `Cmd::Begin` instead of starting by itself, so window and pipeline setup do not eat the countdown.
    pub wait_for_begin: bool,
    /// Viewed replays loop: once the race time reaches this (ms), the run starts again from tick 0 with the
    /// countdown of `countdown` (zero for replays). The original's clip viewer resets the clip time at the clip end
    /// (the default of the viewer the replay view creates).
    pub loop_at_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartPhase {
    Waiting,
    Counting(Duration),
    Running,
}

impl StartPhase {
    /// Lens of the start arch: red for "3" and "2", yellow for "1", green from the start signal. The
    /// material only holds a three-step glow atlas (green, yellow, red) and no step times, so this split
    /// is the usual traffic-light order, not yet checked against a capture of the original countdown.
    pub fn lights(self) -> tmf_render::StartLights {
        use tmf_render::StartLights;
        match self {
            StartPhase::Waiting => StartLights::Red,
            StartPhase::Counting(d) if d > Duration::from_secs(1) => StartLights::Red,
            StartPhase::Counting(_) => StartLights::Yellow,
            StartPhase::Running => StartLights::Green,
        }
    }
}

const GO_RUNNING: u64 = 0;
const GO_WAITING: u64 = u64::MAX;
const MAX_BUFFERED_INPUTS: usize = 512;

struct SnapPair {
    prev: Arc<Frame>,
    curr: Arc<Frame>,
    /// Wall-clock time at which `curr` was due.
    curr_time: Instant,
    error: Option<String>,
    race: RaceStatus,
    /// Counts restarts so the render thread can reset state tied to an attempt.
    run_id: u64,
}

/// Shared between sim and render thread. The lock is held only briefly for two `Arc` clones/assignments;
/// the render thread checks an atomic counter first.
pub struct Shared {
    pair: Mutex<SnapPair>,
    seq: AtomicU64,
    pub ticks: AtomicU64,
    quit: AtomicBool,
    epoch: Instant,
    /// Start signal in ns since `epoch`; `GO_RUNNING` = running, `GO_WAITING` = waiting for `Begin`.
    go_ns: AtomicU64,
    /// Playback speed in thousandths (1000 = real time), for the interpolation.
    speed_milli: AtomicU64,
    /// Every published finish in order; a played run shows its finish for a single tick, which a poll can miss.
    #[cfg(test)]
    finishes: Mutex<Vec<Arc<RunResult>>>,
    /// Set by the main thread while a plugin listens; only then the sim thread collects [`PluginTick`]s.
    pub plugin_collect: AtomicBool,
    plugin_events: Mutex<Vec<PluginTick>>,
}

impl Shared {
    pub fn start_phase(&self, now: Instant) -> StartPhase {
        match self.go_ns.load(Ordering::Acquire) {
            GO_RUNNING => StartPhase::Running,
            GO_WAITING => StartPhase::Waiting,
            go => {
                let at = self.epoch + Duration::from_nanos(go);
                match at.checked_duration_since(now) {
                    Some(d) if !d.is_zero() => StartPhase::Counting(d),
                    _ => StartPhase::Running,
                }
            }
        }
    }

    /// Plugin events since the last call, oldest first.
    pub fn take_plugin_events(&self) -> Vec<PluginTick> {
        std::mem::take(&mut *self.plugin_events.lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn set_go(&self, at: Option<Instant>) {
        let v = at.map_or(GO_RUNNING, |t| {
            // 0 and MAX are reserved.
            (t.saturating_duration_since(self.epoch).as_nanos() as u64).clamp(1, GO_WAITING - 1)
        });
        self.go_ns.store(v, Ordering::Release);
    }
}

#[derive(Debug, Clone, Default)]
pub struct SimStats {
    /// Duration of each `step(1)` in us (includes the control-plan rebuild after live inputs).
    pub step_us: Vec<u32>,
    pub input_us: Vec<u32>,
    /// How late a due tick was processed (us after its scheduled time).
    pub late_us: Vec<u32>,
    /// Wakes that caught up more than one tick at once.
    pub catch_up_wakes: u32,
    /// Wakes with at least one due tick.
    pub wakes: u32,
    /// Time the race was running (excluding waiting and countdown).
    pub running: Duration,
}

pub struct SimThread {
    pub shared: Arc<Shared>,
    tx: Sender<Cmd>,
    handle: Option<JoinHandle<SimStats>>,
    pub stats: Option<SimStats>,
}

/// Backlog the sim thread catches up at most.
const MAX_LAG_NS: u64 = 250_000_000;

impl SimThread {
    #[cfg(test)]
    pub fn spawn(sim: Box<dyn Simulation>) -> Result<SimThread, String> {
        Self::spawn_with(sim, SimConfig::default())
    }

    #[cfg(test)]
    pub fn spawn_with(sim: Box<dyn Simulation>, cfg: SimConfig) -> Result<SimThread, String> {
        Self::spawn_with_rules(sim, cfg, fallback_rules())
    }

    pub fn spawn_with_rules(mut sim: Box<dyn Simulation>, cfg: SimConfig, rules: ChallengeRules) -> Result<SimThread, String> {
        let snap = sim.snapshot().map_err(|e| format!("Start-Snapshot: {e}"))?;
        let start = Frame::capture(&*sim, snap);
        // The countdown shows tick 0. A video of the original (StadiumA1, frames around "Go") shows the car still during
        // the countdown and dropping onto the block smoothly over the first ~0.13 s after the start signal, the race
        // camera following; a lowered rest pose during the countdown made the car and camera jump up at "Go".
        let rest: Option<Arc<Frame>> = None;
        let first = Arc::new(start);
        let epoch = Instant::now();
        let shared = Arc::new(Shared {
            pair: Mutex::new(SnapPair {
                prev: first.clone(),
                curr: first,
                curr_time: epoch,
                error: None,
                race: RaceStatus { hud: RaceTracker::new(rules.clone()).hud(), result: None },
                run_id: 0,
            }),
            seq: AtomicU64::new(1),
            ticks: AtomicU64::new(0),
            quit: AtomicBool::new(false),
            epoch,
            // Until the thread has started its countdown: "waiting", never "running" with a held simulation.
            go_ns: AtomicU64::new(if cfg.countdown.is_zero() && !cfg.wait_for_begin { GO_RUNNING } else { GO_WAITING }),
            speed_milli: AtomicU64::new(1000),
            #[cfg(test)]
            finishes: Mutex::new(Vec::new()),
            plugin_collect: AtomicBool::new(false),
            plugin_events: Mutex::new(Vec::new()),
        });
        let (tx, rx) = mpsc::channel::<Cmd>();
        let sh = shared.clone();
        let handle = std::thread::Builder::new()
            .name("sim".into())
            .spawn(move || {
                crate::platform::time_critical_current_thread();
                PLUGIN_SINK.with(|s| *s.borrow_mut() = Some(sh.clone()));
                run(&mut *sim, &sh, &rx, cfg, rules, rest)
            })
            .map_err(|e| format!("Sim-Thread: {e}"))?;
        Ok(SimThread { shared, tx, handle: Some(handle), stats: None })
    }

    pub fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }

    pub fn stop(&mut self) {
        self.shared.quit.store(true, Ordering::Relaxed);
        let _ = self.tx.send(Cmd::Quit);
        if let Some(h) = self.handle.take() {
            self.stats = h.join().ok();
        }
    }
}

impl Drop for SimThread {
    fn drop(&mut self) {
        self.stop();
    }
}

fn publish(sh: &Shared, prev: Arc<Frame>, curr: Arc<Frame>, curr_time: Instant, race: RaceStatus) {
    let mut g = sh.pair.lock().unwrap_or_else(|e| e.into_inner());
    g.prev = prev;
    g.curr = curr;
    g.curr_time = curr_time;
    g.race = race;
    drop(g);
    sh.seq.fetch_add(1, Ordering::Release);
}

fn publish_restart(sh: &Shared, s: Arc<Frame>, now: Instant, race: RaceStatus) {
    let mut g = sh.pair.lock().unwrap_or_else(|e| e.into_inner());
    g.prev = s.clone();
    g.curr = s;
    g.curr_time = now;
    g.race = race;
    g.run_id += 1;
    drop(g);
    sh.seq.fetch_add(1, Ordering::Release);
}

fn fail(sh: &Shared, msg: String) {
    eprintln!("Simulation: {msg}");
    let mut g = sh.pair.lock().unwrap_or_else(|e| e.into_inner());
    g.error = Some(msg);
    drop(g);
    sh.seq.fetch_add(1, Ordering::Release);
}

/// Advances `ticks` (>= 1) one tick at a time, feeding the tracker every snapshot; returns the last one.
#[cfg(test)]
fn step_observed(
    sim: &mut dyn Simulation,
    tracker: &mut RaceTracker,
    result: &mut Option<Arc<RunResult>>,
    ticks: u32,
) -> tmf_scene::SimResult<SimSnapshot> {
    step_playing(sim, tracker, result, ticks, 0, None)
}

/// Inputs of a driven run with the tick (ticks done when they were given) they act on, replayed on a restart.
#[derive(Default)]
struct Playback {
    inputs: Vec<(u64, Input)>,
    next: usize,
}

/// [`step_observed`] that first feeds the playback inputs due at the tick the simulation stands at (`tick`).
fn step_playing(
    sim: &mut dyn Simulation,
    tracker: &mut RaceTracker,
    result: &mut Option<Arc<RunResult>>,
    ticks: u32,
    mut tick: u64,
    mut play: Option<&mut Playback>,
) -> tmf_scene::SimResult<SimSnapshot> {
    let mut last = None;
    for _ in 0..ticks.max(1) {
        if let Some(p) = play.as_deref_mut() {
            while let Some(&(_, i)) = p.inputs.get(p.next).filter(|(t, _)| *t <= tick) {
                if let Err(e) = sim.push_input(i) {
                    eprintln!("input rejected: {e}");
                }
                p.next += 1;
            }
        }
        let s = sim.step(1)?;
        tick = s.tick;
        observe(tracker, &s, result);
        last = Some(s);
    }
    Ok(last.expect("at least one tick"))
}

/// Last stretch before a tick that is spun instead of slept: a sleep overshoots by 0.3 to 1 ms and every
/// millisecond of lateness is a millisecond the car stands still on screen.
const SPIN_BEFORE_TICK: Duration = Duration::from_micros(400);

/// Waits for the next tick (or command poll): sleeps while it is far, spins the last `SPIN_BEFORE_TICK`.
fn wait_for_tick(wait: Duration, running: bool) {
    if running && wait <= SPIN_BEFORE_TICK {
        let end = Instant::now() + wait;
        while Instant::now() < end {
            std::hint::spin_loop();
        }
    } else if running {
        std::thread::sleep(poll_sleep(wait - SPIN_BEFORE_TICK));
    } else {
        std::thread::sleep(poll_sleep(wait));
    }
}

/// Longest uninterrupted sleep before checking for commands again: short enough for responsive input and punctual ticks.
pub fn poll_sleep(wait: Duration) -> Duration {
    wait.min(Duration::from_millis(1))
}

fn feed_one(sim: &mut dyn Simulation, i: Input, stats: &mut SimStats) {
    let t = Instant::now();
    if let Err(e) = sim.push_input(i) {
        eprintln!("input rejected: {e}");
    }
    stats.input_us.push(t.elapsed().as_micros().min(u128::from(u32::MAX)) as u32);
}

fn feed_all(sim: &mut dyn Simulation, inputs: &mut Vec<Input>, stats: &mut SimStats) {
    for i in inputs.drain(..) {
        feed_one(sim, i, stats);
    }
}

/// `rest`: shown instead of the tick-0 frame while the start is held (see [`rest_frame`]).
fn run(
    sim: &mut dyn Simulation,
    sh: &Shared,
    rx: &mpsc::Receiver<Cmd>,
    cfg: SimConfig,
    rules: ChallengeRules,
    rest: Option<Arc<Frame>>,
) -> SimStats {
    let mut stats = SimStats::default();
    let mut clock = TickClock::new(MAX_LAG_NS);
    let mut last = Instant::now();
    let mut curr: Arc<Frame> = match sim.snapshot() {
        Ok(s) => Arc::new(Frame::capture(sim, s)),
        Err(e) => {
            fail(sh, e.to_string());
            return stats;
        }
    };
    let mut tracker = RaceTracker::new(rules.clone());
    let mut result: Option<Arc<RunResult>> = None;
    observe(&mut tracker, &curr.snap, &mut result);

    let mut waiting = cfg.wait_for_begin;
    let mut go_at: Option<Instant> = None;
    let mut running = false;
    let mut buffered: Vec<Input> = Vec::new();
    // Inputs of the live run (tick given at) for `Cmd::PlayRun`; `replaying` = that playback is on.
    let mut run_log: Vec<(u64, Input)> = Vec::new();
    let mut replaying = false;
    let mut playback: Option<Playback> = None;
    // The played run reached its finish: start it again (the original loops the end-of-race clip).
    let mut loop_run = false;
    // The viewed replay reached `cfg.loop_at_ms`.
    let mut loop_replay = false;
    let mut paused = false;
    let mut speed = 1.0f64;
    // Countdown left when pausing during the countdown.
    let mut pause_left: Option<Duration> = None;
    let begin_countdown = |go_at: &mut Option<Instant>, running: &mut bool| {
        if cfg.countdown.is_zero() {
            *running = true;
            *go_at = None;
            sh.set_go(None);
        } else {
            let at = Instant::now() + cfg.countdown;
            *go_at = Some(at);
            *running = false;
            sh.set_go(Some(at));
        }
    };
    if waiting {
        sh.go_ns.store(GO_WAITING, Ordering::Release);
    } else {
        begin_countdown(&mut go_at, &mut running);
    }
    if !running && let Some(r) = &rest {
        curr = r.clone();
    }

    'outer: loop {
        let wait = if running {
            Duration::from_nanos(clock.until_next_ns())
        } else if let Some(at) = go_at {
            at.saturating_duration_since(Instant::now())
        } else {
            Duration::from_millis(100)
        };
        // No `recv_timeout`: its wait depends on the system timer resolution (measured: median tick lateness 5 ms; Windows
        // ignores `timeBeginPeriod` for an occluded window). `thread::sleep` uses a high-resolution timer on Windows.
        let first = match rx.try_recv() {
            Ok(c) => Some(c),
            // Paused (pause menu, app in the background): nothing is due, so block instead of waking every millisecond.
            Err(TryRecvError::Empty) if paused => match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(c) => Some(c),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            },
            Err(TryRecvError::Empty) => {
                wait_for_tick(wait, running);
                None
            }
            Err(TryRecvError::Disconnected) => break,
        };
        let mut restart = false;
        let mut start_at: Option<Instant> = None;
        let mut play_run = false;
        let mut begin = false;
        let mut pause: Option<bool> = None;
        let mut seek: Option<u64> = None;
        if std::mem::take(&mut loop_run) {
            restart = true;
            play_run = true;
            replaying = true;
            buffered.clear();
        }
        if std::mem::take(&mut loop_replay) {
            restart = true;
            buffered.clear();
        }
        let mut handle =|c: Cmd, sim: &mut dyn Simulation, stats: &mut SimStats| -> bool {
            match c {
                Cmd::Quit => return false,
                Cmd::Restart | Cmd::StartAt(_) => {
                    start_at = if let Cmd::StartAt(at) = c { Some(at) } else { None };
                    restart = true;
                    buffered.clear();
                    run_log.clear();
                    replaying = false;
                    play_run = false;
                }
                Cmd::PlayRun => {
                    restart = true;
                    buffered.clear();
                    replaying = true;
                    play_run = true;
                }
                Cmd::Begin => begin = true,
                Cmd::Pause(p) => pause = Some(p),
                Cmd::Seek(t) => seek = Some(t),
                Cmd::Speed(s) => {
                    let s = if s.is_finite() { s.clamp(0.1, 8.0) } else { 1.0 };
                    speed = f64::from(s);
                    sh.speed_milli.store((speed * 1000.0) as u64, Ordering::Release);
                }
                Cmd::Input(i) => {
                    if replaying {
                        return true;
                    }
                    // Not the tick of a restart in this batch: it is the new attempt's tick 0.
                    run_log.push((if restart { 0 } else { curr.snap.tick }, i));
                    // After a restart in the same batch, inputs belong to the new attempt: feeding them before `restart()`
                    // would let the restart wipe them.
                    if running && !restart && !paused {
                        feed_one(sim, i, stats);
                    } else if buffered.len() < MAX_BUFFERED_INPUTS {
                        buffered.push(i);
                    }
                }
            }
            true
        };
        if let Some(c) = first
            && !handle(c, sim, &mut stats)
        {
            break;
        }
        while let Ok(c) = rx.try_recv() {
            if !handle(c, sim, &mut stats) {
                break 'outer;
            }
        }
        if sh.quit.load(Ordering::Relaxed) {
            break;
        }

        match pause {
            Some(true) if !paused => {
                paused = true;
                if let Some(at) = go_at.take() {
                    pause_left = Some(at.saturating_duration_since(Instant::now()));
                    sh.go_ns.store(GO_WAITING, Ordering::Release);
                }
            }
            Some(false) if paused => {
                paused = false;
                if let Some(left) = pause_left.take() {
                    let at = Instant::now() + left;
                    go_at = Some(at);
                    sh.set_go(Some(at));
                } else if running {
                    feed_all(sim, &mut buffered, &mut stats);
                }
                clock.reset();
                last = crate::modes::collision::clock_start(Instant::now());
            }
            _ => {}
        }

        if begin && waiting {
            waiting = false;
            begin_countdown(&mut go_at, &mut running);
            if running {
                clock.reset();
                last = crate::modes::collision::clock_start(Instant::now());
            }
        }

        if restart {
            paused = false;
            pause_left = None;
            match sim.restart() {
                Ok(s) => {
                    curr = Arc::new(Frame::capture(sim, s));
                    // The same tracker: it reports the restart to the plugins and starts over by itself.
                    result = None;
                    observe(&mut tracker, &curr.snap, &mut result);
                    clock.reset();
                    waiting = false;
                    playback = play_run.then(|| Playback { inputs: run_log.clone(), next: 0 });
                    if play_run {
                        crate::plugin_host::remember_run_inputs(&run_log);
                        running = true;
                        go_at = None;
                        sh.set_go(None);
                    } else if start_at.is_some() {
                        (go_at, running) = (start_at, false);
                        sh.set_go(start_at);
                    } else {
                        begin_countdown(&mut go_at, &mut running);
                    }
                    if running {
                        feed_all(sim, &mut buffered, &mut stats);
                    } else if let Some(r) = &rest {
                        // Same start state every attempt, so the same resting pose.
                        curr = r.clone();
                    }
                    last = crate::modes::collision::clock_start(Instant::now());
                    publish_restart(sh, curr.clone(), last, RaceStatus { hud: tracker.hud(), result: None });
                }
                Err(e) => {
                    fail(sh, e.to_string());
                    return stats;
                }
            }
            continue;
        }

        if let Some(t) = seek {
            match sim.seek(t) {
                Ok(Some(s)) => {
                    curr = Arc::new(Frame::capture(sim, s));
                    tracker = RaceTracker::new(rules.clone());
                    result = None;
                    observe(&mut tracker, &curr.snap, &mut result);
                    clock.reset();
                    last = Instant::now();
                    publish_restart(sh, curr.clone(), last, RaceStatus { hud: tracker.hud(), result: result.clone() });
                }
                Ok(None) => {}
                Err(e) => {
                    fail(sh, e.to_string());
                    return stats;
                }
            }
        }

        if paused {
            continue;
        }
        if !running && !waiting && go_at.is_some_and(|at| Instant::now() >= at) {
            running = true;
            go_at = None;
            sh.set_go(None);
            feed_all(sim, &mut buffered, &mut stats);
            clock.reset();
            last = crate::modes::collision::clock_start(Instant::now());
            continue;
        }
        if !running {
            continue;
        }

        let now = Instant::now();
        if let Some(at) = crate::modes::collision::clock_restart(last, now, MAX_LAG_NS) {
            clock.reset();
            last = at;
        }
        let dt = (now.duration_since(last).as_nanos() as f64 * speed).min(u64::MAX as f64) as u64;
        last = now;
        stats.running += Duration::from_nanos(dt);
        let n = clock.advance(dt);
        if n == 0 {
            continue;
        }
        stats.wakes += 1;
        stats.late_us.push((clock.leftover_ns() / 1000).min(u64::from(u32::MAX)) as u32);
        if n >= 2 {
            stats.catch_up_wakes += 1;
        }
        crate::modes::collision::announce_ticks(now, clock.leftover_ns(), n);

        let time_before = curr.snap.race_time_ms;
        // At most two snapshots are published: the second to last (only if n >= 2) and the last. Every tick is
        // still stepped and observed one by one, so checkpoints get the time of their own tick.
        let prev = if n >= 2 {
            match step_playing(sim, &mut tracker, &mut result, n - 1, curr.snap.tick, playback.as_mut()) {
                Ok(s) => Arc::new(Frame::capture(sim, s)),
                Err(e) => {
                    fail(sh, e.to_string());
                    return stats;
                }
            }
        } else {
            curr.clone()
        };
        let t = Instant::now();
        match step_playing(sim, &mut tracker, &mut result, 1, prev.snap.tick, playback.as_mut()) {
            Ok(s) => curr = Arc::new(Frame::capture(sim, s)),
            Err(e) => {
                fail(sh, e.to_string());
                return stats;
            }
        }
        stats.step_us.push(t.elapsed().as_micros().min(u128::from(u32::MAX)) as u32);
        sh.ticks.fetch_add(u64::from(n), Ordering::Relaxed);
        let due = due_time(now, clock.leftover_ns(), speed);
        publish(sh, prev, curr.clone(), due, RaceStatus { hud: tracker.hud(), result: result.clone() });
        #[cfg(test)]
        if let Some(r) = &result {
            let mut f = sh.finishes.lock().unwrap_or_else(|e| e.into_inner());
            if !f.last().is_some_and(|l| Arc::ptr_eq(l, r)) {
                f.push(r.clone());
            }
        }
        loop_run = playback.is_some() && result.as_ref().is_some_and(|r| r.finish_time_ms.is_some());
        // The replay's timeline can end before the clip does (FV stops at its input duration): loop there too.
        loop_replay = cfg.loop_at_ms.is_some_and(|end| curr.snap.race_time_ms >= end || (curr.snap.race_time_ms == time_before && time_before > 0));
    }
    stats
}

/// Wall time the last tick was due: `leftover_ns` is game time, which runs `speed` times as
/// fast as the wall clock.
fn due_time(now: Instant, leftover_ns: u64, speed: f64) -> Instant {
    let wall = leftover_ns.min(TICK_NS) as f64 / speed.max(1e-3);
    now.checked_sub(Duration::from_nanos(wall as u64)).unwrap_or(now)
}

/// Render-side view of the snapshots: fetches new data on demand and returns the interpolation factor.
pub struct SimView {
    seen: u64,
    pub prev: Arc<Frame>,
    pub curr: Arc<Frame>,
    curr_time: Instant,
    pub error: Option<String>,
    /// Increments with every new snapshot.
    pub generation: u64,
    pub race: RaceStatus,
    pub run_id: u64,
    speed: f32,
    /// Longest time `refresh` waited for the lock (for `--profile`).
    pub max_lock_wait: Duration,
}

impl SimView {
    pub fn new(shared: &Shared) -> SimView {
        let g = shared.pair.lock().unwrap_or_else(|e| e.into_inner());
        SimView {
            seen: shared.seq.load(Ordering::Acquire),
            prev: g.prev.clone(),
            curr: g.curr.clone(),
            curr_time: g.curr_time,
            error: g.error.clone(),
            generation: 0,
            race: g.race.clone(),
            run_id: g.run_id,
            speed: 1.0,
            max_lock_wait: Duration::ZERO,
        }
    }

    #[cfg(any(test, feature = "fv"))]
    pub(crate) fn still(frame: Arc<Frame>) -> SimView {
        SimView { seen: 0, prev: frame.clone(), curr: frame, curr_time: Instant::now(), error: None, generation: 0, race: RaceStatus::default(), run_id: 0, speed: 1.0, max_lock_wait: Duration::ZERO }
    }

    pub fn refresh(&mut self, shared: &Shared) -> bool {
        let seq = shared.seq.load(Ordering::Acquire);
        if seq == self.seen {
            return false;
        }
        let t = Instant::now();
        let g = shared.pair.lock().unwrap_or_else(|e| e.into_inner());
        self.max_lock_wait = self.max_lock_wait.max(t.elapsed());
        self.prev = g.prev.clone();
        self.curr = g.curr.clone();
        self.curr_time = g.curr_time;
        self.error = g.error.clone();
        self.race = g.race.clone();
        self.run_id = g.run_id;
        drop(g);
        self.speed = shared.speed_milli.load(Ordering::Acquire) as f32 / 1000.0;
        self.seen = seq;
        self.generation += 1;
        true
    }

    /// Displays the time `now - 1 tick`: `curr` is valid from `curr_time`, `prev` one tick earlier.
    pub fn alpha(&self, now: Instant) -> f32 {
        let since = now.saturating_duration_since(self.curr_time).mul_f32(self.speed.max(0.0));
        alpha_for(self.curr_time, self.curr_time + since)
    }
}

/// How far past `curr` the display may extrapolate (in ticks) while the next tick is late.
pub const MAX_EXTRAPOLATION: f32 = 0.5;

impl SimView {
    /// Like [`SimView::alpha`] but continues past 1 (up to `1 + MAX_EXTRAPOLATION`): a tick that arrives a
    /// millisecond late no longer freezes the car for that millisecond and then catches up (judder at 100 Hz).
    pub fn alpha_extrapolating(&self, now: Instant) -> f32 {
        let since = now.saturating_duration_since(self.curr_time).mul_f32(self.speed.max(0.0)).as_nanos() as f64;
        (since / TICK_NS as f64).clamp(0.0, f64::from(1.0 + MAX_EXTRAPOLATION)) as f32
    }
}

pub fn alpha_for(curr_time: Instant, now: Instant) -> f32 {
    let since = now.saturating_duration_since(curr_time).as_nanos() as f64;
    (since / TICK_NS as f64).clamp(0.0, 1.0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::MockSimulation;

    #[test]
    fn due_time_converts_game_leftover_to_wall_time() {
        let now = Instant::now() + Duration::from_secs(1);
        assert_eq!(now - due_time(now, 4_000_000, 1.0), Duration::from_millis(4));
        assert_eq!(now - due_time(now, 4_000_000, 4.0), Duration::from_millis(1));
        assert_eq!(now - due_time(now, 4_000_000, 0.5), Duration::from_millis(8));
    }

    #[test]
    fn alpha_is_clamped_and_linear() {
        let t0 = Instant::now();
        assert_eq!(alpha_for(t0, t0), 0.0);
        let half = t0 + Duration::from_millis(5);
        assert!((alpha_for(t0, half) - 0.5).abs() < 1e-4);
        assert_eq!(alpha_for(t0, t0 + Duration::from_millis(50)), 1.0);
        // "Now" before curr_time gives 0, no underflow.
        assert_eq!(alpha_for(half, t0), 0.0);
    }

    #[test]
    fn sim_thread_runs_at_wall_clock_100hz() {
        let mut st = SimThread::spawn(Box::new(MockSimulation::new(true))).unwrap();
        let t0 = Instant::now();
        std::thread::sleep(Duration::from_millis(1500));
        let ticks = st.shared.ticks.load(Ordering::Relaxed);
        let secs = t0.elapsed().as_secs_f64();
        st.stop();
        let hz = ticks as f64 / secs;
        assert!((70.0..=101.0).contains(&hz), "Tickrate {hz}");
    }

    #[test]
    fn view_sees_new_snapshots() {
        let mut st = SimThread::spawn(Box::new(MockSimulation::new(true))).unwrap();
        let mut v = SimView::new(&st.shared);
        // The thread may start late on a busy machine: wait up to 5 s.
        let deadline = Instant::now() + Duration::from_secs(5);
        while v.curr.snap.tick < 2 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
            v.refresh(&st.shared);
        }
        st.stop();
        assert!(v.curr.snap.tick > 0);
        assert_eq!(v.curr.snap.tick, v.prev.snap.tick + 1);
    }

    fn wait_until(mut f: impl FnMut() -> bool, secs: u64) -> bool {
        let deadline = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < deadline {
            if f() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        f()
    }

    /// Waits for `f` by game progress instead of wall time, so a slow machine only makes the wait longer: fails
    /// after `max_ticks` sim ticks without `f`, or when the sim thread makes no tick for 10 s.
    fn wait_ticks(sh: &Shared, max_ticks: u64, mut f: impl FnMut() -> bool) -> bool {
        let start = sh.ticks.load(Ordering::Relaxed);
        let (mut seen, mut moved) = (start, Instant::now());
        loop {
            if f() {
                return true;
            }
            let t = sh.ticks.load(Ordering::Relaxed);
            if t != seen {
                (seen, moved) = (t, Instant::now());
            }
            if t - start > max_ticks || moved.elapsed() > Duration::from_secs(10) {
                return f();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The mock run reaches the finish after ~850 ticks; generous margin.
    const MOCK_RUN_TICKS: u64 = 3_000;

    #[test]
    fn countdown_holds_the_simulation_then_runs() {
        // Long countdown so a loaded machine cannot overrun it before the first check.
        let cfg = SimConfig { countdown: Duration::from_millis(1500), wait_for_begin: false, loop_at_ms: None };
        let mut st = SimThread::spawn_with(Box::new(MockSimulation::new(true)), cfg).unwrap();
        assert_ne!(st.shared.start_phase(Instant::now()), StartPhase::Running, "held before the thread runs");
        assert!(wait_until(|| matches!(st.shared.start_phase(Instant::now()), StartPhase::Counting(_)), 5));
        assert_eq!(st.shared.ticks.load(Ordering::Relaxed), 0, "no tick during the countdown");
        assert!(wait_until(|| st.shared.ticks.load(Ordering::Relaxed) > 5, 10));
        assert_eq!(st.shared.start_phase(Instant::now()), StartPhase::Running);
        st.stop();
        assert!(st.stats.is_some());
    }

    #[test]
    fn waits_for_begin_and_buffers_inputs_until_go() {
        use tmf_scene::InputAction;
        let cfg = SimConfig { countdown: Duration::from_millis(300), wait_for_begin: true, loop_at_ms: None };
        let mut st = SimThread::spawn_with(Box::new(MockSimulation::new(false)), cfg).unwrap();
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(st.shared.start_phase(Instant::now()), StartPhase::Waiting);
        assert_eq!(st.shared.ticks.load(Ordering::Relaxed), 0);
        st.send(Cmd::Input(Input::Switch { action: InputAction::Accelerate, pressed: true }));
        st.send(Cmd::Begin);
        assert!(wait_until(|| matches!(st.shared.start_phase(Instant::now()), StartPhase::Counting(_)), 5));
        assert_eq!(st.shared.ticks.load(Ordering::Relaxed), 0);
        let mut v = SimView::new(&st.shared);
        // After the start signal the car moves because the buffered throttle input was fed.
        let z0 = v.curr.snap.car.position[2];
        assert!(
            wait_until(
                || {
                    v.refresh(&st.shared);
                    v.curr.snap.car.position[2] > z0 + 0.5
                },
                10
            ),
            "car does not move"
        );
        st.stop();
    }

    #[test]
    fn a_given_start_signal_replaces_begin_and_countdown() {
        let cfg = SimConfig { countdown: Duration::from_secs(60), wait_for_begin: true, loop_at_ms: None };
        let mut st = SimThread::spawn_with(Box::new(MockSimulation::new(true)), cfg).unwrap();
        let at = Instant::now() + Duration::from_millis(400);
        st.send(Cmd::StartAt(at));
        assert!(wait_until(|| st.shared.ticks.load(Ordering::Relaxed) > 0, 10));
        assert!(Instant::now() >= at);
        // Too late for the common start: at once.
        st.send(Cmd::StartAt(at));
        let run = |st: &SimThread| (SimView::new(&st.shared).run_id, st.shared.start_phase(Instant::now()));
        assert!(wait_until(|| run(&st) == (1 + 1, StartPhase::Running), 10));
        st.stop();
    }

    #[test]
    fn restart_counts_down_again_and_resets_the_race_status() {
        let cfg = SimConfig { countdown: Duration::from_millis(250), wait_for_begin: false, loop_at_ms: None };
        let mut st = SimThread::spawn_with(Box::new(MockSimulation::new(true)), cfg).unwrap();
        assert!(wait_until(|| st.shared.ticks.load(Ordering::Relaxed) > 3, 10));
        let mut v = SimView::new(&st.shared);
        let run0 = v.run_id;
        st.send(Cmd::Restart);
        assert!(wait_until(|| matches!(st.shared.start_phase(Instant::now()), StartPhase::Counting(_)), 5));
        assert!(wait_until(
            || {
                v.refresh(&st.shared);
                v.run_id > run0
            },
            5
        ));
        assert!(v.race.result.is_none());
        assert_eq!(v.race.hud.checkpoints_in_lap, 0);
        assert_eq!(v.curr.snap.tick, 0);
        st.stop();
    }

    #[test]
    fn restart_reaches_the_plugins() {
        let cfg = SimConfig { countdown: Duration::from_millis(50), wait_for_begin: false, loop_at_ms: None };
        let mut st = SimThread::spawn_with(Box::new(MockSimulation::new(true)), cfg).unwrap();
        st.shared.plugin_collect.store(true, Ordering::Relaxed);
        assert!(wait_until(|| st.shared.ticks.load(Ordering::Relaxed) > 3, 10));
        st.shared.take_plugin_events();
        st.send(Cmd::Restart);
        assert!(wait_until(|| st.shared.take_plugin_events().iter().any(|e| matches!(e.kind, PluginTickKind::Restart)), 5));
        st.stop();
    }

    #[test]
    fn pause_freezes_ticks_and_resume_continues() {
        let mut st = SimThread::spawn(Box::new(MockSimulation::new(true))).unwrap();
        assert!(wait_until(|| st.shared.ticks.load(Ordering::Relaxed) > 3, 10));
        st.send(Cmd::Pause(true));
        std::thread::sleep(Duration::from_millis(100));
        let frozen = st.shared.ticks.load(Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(st.shared.ticks.load(Ordering::Relaxed), frozen, "no ticks while paused");
        st.send(Cmd::Pause(false));
        assert!(wait_until(|| st.shared.ticks.load(Ordering::Relaxed) > frozen + 5, 10));
        st.stop();
    }

    #[test]
    fn pause_during_countdown_keeps_the_remaining_time() {
        let cfg = SimConfig { countdown: Duration::from_millis(400), wait_for_begin: false, loop_at_ms: None };
        let mut st = SimThread::spawn_with(Box::new(MockSimulation::new(true)), cfg).unwrap();
        st.send(Cmd::Pause(true));
        assert!(wait_until(|| st.shared.start_phase(Instant::now()) == StartPhase::Waiting, 5));
        std::thread::sleep(Duration::from_millis(600));
        assert_eq!(st.shared.ticks.load(Ordering::Relaxed), 0);
        st.send(Cmd::Pause(false));
        assert!(wait_until(|| matches!(st.shared.start_phase(Instant::now()), StartPhase::Counting(_)), 5));
        assert!(wait_until(|| st.shared.ticks.load(Ordering::Relaxed) > 3, 10));
        st.stop();
    }

    #[test]
    fn rest_pose_takes_height_and_suspension_from_the_settled_frame() {
        let mut start = Frame::default();
        start.snap.car.position = [1.0, 10.2, 3.0];
        start.snap.car.rotation = [0.0, 0.1, 0.0, 0.995];
        start.snap.car.linear_velocity = [0.0, -1.0, 0.0];
        start.snap.car_ellipsoids = vec![tmf_scene::Ellipsoid { center: [1.0, 10.5, 3.0], ..Default::default() }];
        start.wheels = Some([WheelState { spin: 0.5, steer: 0.0, suspension: 0.0 }; 4]);
        start.cams[0] = Some(CameraPose { position: [1.0, 12.0, -2.0], ..Default::default() });
        let mut settled = start.clone();
        settled.snap.tick = 12;
        settled.snap.race_time_ms = 120;
        settled.snap.car.position = [1.0, 10.0, 3.4];
        settled.snap.car.rotation = [0.0, 0.1, 0.02, 0.995];
        settled.snap.car.wheel_contact = [true; 4];
        settled.wheels = Some([WheelState { spin: 2.0, steer: 0.1, suspension: 0.03 }; 4]);
        let r = rest_pose(&start, &settled);
        assert_eq!((r.snap.tick, r.snap.race_time_ms), (0, 0));
        let p = r.snap.car.position;
        assert!(p[0] == 1.0 && (p[1] - 10.0).abs() < 1e-6 && p[2] == 3.0, "{p:?}");
        assert_eq!(r.snap.car.rotation, start.snap.car.rotation);
        assert_eq!((r.snap.car.linear_velocity, r.snap.car.wheel_contact), ([0.0; 3], [true; 4]));
        assert!((r.snap.car_ellipsoids[0].center[1] - 10.3).abs() < 1e-5);
        let w = r.wheels.unwrap()[0];
        assert_eq!((w.spin, w.steer, w.suspension), (0.5, 0.0, 0.03));
        assert!((r.cams[0].unwrap().position[1] - 11.8).abs() < 1e-5);
    }

    #[test]
    fn countdown_shows_tick_zero_and_the_race_starts_from_it() {
        let cfg = SimConfig { countdown: Duration::from_millis(1500), wait_for_begin: false, loop_at_ms: None };
        let mut st = SimThread::spawn_with(Box::new(MockSimulation::new(true)), cfg).unwrap();
        let mut v = SimView::new(&st.shared);
        assert_eq!(v.curr.snap.tick, 0);
        let start = MockSimulation::new(true).snapshot().unwrap();
        assert_eq!(v.curr.snap.car.position, start.car.position, "held at the tick-0 pose");
        assert!(wait_until(
            || {
                v.refresh(&st.shared);
                v.curr.snap.tick > 0
            },
            10
        ));
        let stepped = st.shared.ticks.load(Ordering::Relaxed);
        st.stop();
        assert!(v.curr.snap.tick <= stepped, "the pre-roll was undone: tick {} after {stepped} race ticks", v.curr.snap.tick);
    }

    /// The countdown's throwaway pre-roll must not change the race: C15 still finishes in 48690 ms, and the
    /// resting car sits ~19 cm below FV's tick-0 pose.
    #[cfg(feature = "fv")]
    #[test]
    #[ignore = "needs the packs and testdata/C15-Speed_4869.Replay.Gbx"]
    fn c15_rest_pose_preroll_keeps_the_finish_time() {
        use tmf_physics::ForeverSimulation;
        let packs = tmf_paths::find_packs(None).expect("packs");
        let replay = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/C15-Speed_4869.Replay.Gbx");
        let mut sim = ForeverSimulation::open(&packs, &replay, tmf_scene::Mode::Replay).unwrap();
        let start = Frame::capture(&sim, sim.snapshot().unwrap());
        let rest = rest_frame(&mut sim, &start).unwrap();
        let dy = start.snap.car.position[1] - rest.snap.car.position[1];
        eprintln!("start y {} rest y {} (dy {dy})", start.snap.car.position[1], rest.snap.car.position[1]);
        assert!((0.1..0.3).contains(&dy), "dy {dy}");
        let s0 = sim.snapshot().unwrap();
        assert_eq!((s0.tick, s0.car.position), (0, start.snap.car.position));
        let mut s = s0;
        while !s.race_completed && s.race_time_ms < 60_000 {
            s = sim.step(100).unwrap();
        }
        assert_eq!(s.finish_time_ms, Some(48_690));
    }

    #[test]
    fn frames_carry_no_visuals_for_the_mock() {
        let sim = MockSimulation::new(true);
        let f = Frame::capture(&sim, sim.snapshot().unwrap());
        assert!(f.wheels.is_none() && f.cams.iter().all(Option::is_none));
        assert_eq!(RACE_CAMERAS.map(cam_index), [0, 1, 2]);
    }

    #[test]
    fn sim_thread_ticks_are_punctual_and_stats_track_running_time() {
        let mut st = SimThread::spawn(Box::new(MockSimulation::new(true))).unwrap();
        std::thread::sleep(Duration::from_millis(1200));
        st.stop();
        let stats = st.stats.clone().unwrap();
        let mut late = stats.late_us.clone();
        late.sort_unstable();
        // With recv_timeout and the 15.6 ms timer the median was ~5 ms; generous limit so a busy machine does not fail the test.
        assert!(late[late.len() / 2] < 4_000, "median tick delay {} us", late[late.len() / 2]);
        assert!(stats.running > Duration::from_millis(900));
        assert_eq!(poll_sleep(Duration::from_secs(1)), Duration::from_millis(1));
        assert_eq!(poll_sleep(Duration::from_micros(30)), Duration::from_micros(30));
    }

    #[test]
    fn tracker_follows_the_snapshots_and_delivers_the_result_once() {
        let mut tracker = RaceTracker::new(fallback_rules());
        let mut result = None;
        let mut s = SimSnapshot { checkpoints_total: 2, ..Default::default() };
        observe(&mut tracker, &s, &mut result);
        s.tick = 120;
        s.race_time_ms = 1200;
        s.checkpoints_collected = 1;
        observe(&mut tracker, &s, &mut result);
        assert!(result.is_none());
        assert_eq!(tracker.hud().checkpoints_in_lap, 1);
        s.tick = 300;
        s.race_time_ms = 3000;
        s.race_completed = true;
        s.finish_time_ms = Some(3000);
        observe(&mut tracker, &s, &mut result);
        let r = result.clone().expect("finished");
        assert_eq!(r.finish_time_ms, Some(3000));
        assert_eq!(r.splits.iter().map(|x| x.race_time_ms).collect::<Vec<_>>(), [1200, 3000]);
        s.tick = 301;
        observe(&mut tracker, &s, &mut result);
        assert!(Arc::ptr_eq(&r, result.as_ref().unwrap()), "the result is not rebuilt");
        s.tick = 0;
        s.race_completed = false;
        s.finish_time_ms = None;
        observe(&mut tracker, &s, &mut result);
        assert!(result.is_none(), "a restart clears the result");
    }

    #[test]
    fn catch_up_steps_give_checkpoints_the_time_of_their_own_tick() {
        use tmf_scene::InputAction;
        let run = |chunk: u32| {
            let mut sim = MockSimulation::new(false);
            sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed: true }).unwrap();
            let mut tracker = RaceTracker::new(fallback_rules());
            let mut result = None;
            observe(&mut tracker, &sim.snapshot().unwrap(), &mut result);
            while result.is_none() {
                step_observed(&mut sim, &mut tracker, &mut result, chunk).unwrap();
            }
            tracker.splits().iter().map(|s| s.race_time_ms).collect::<Vec<_>>()
        };
        let single = run(1);
        assert_eq!(single.len(), 3);
        assert_eq!(run(7), single, "a 7-tick catch-up step must not delay the splits");
        assert_eq!(run(50), single);
    }

    #[test]
    fn sim_thread_publishes_the_finish_of_the_mock_run() {
        use tmf_scene::InputAction;
        let mut st = SimThread::spawn(Box::new(MockSimulation::new(false))).unwrap();
        st.send(Cmd::Speed(8.0));
        st.send(Cmd::Input(Input::Switch { action: InputAction::Accelerate, pressed: true }));
        let mut v = SimView::new(&st.shared);
        let sh = st.shared.clone();
        let ok = wait_ticks(&sh, MOCK_RUN_TICKS, || {
            v.refresh(&sh);
            v.race.result.is_some()
        });
        st.stop();
        assert!(ok, "driving straight reaches the finish of the mock track");
        let r = v.race.result.as_ref().unwrap();
        assert!(v.race.hud.finished);
        assert_eq!(r.finish_time_ms, v.curr.snap.finish_time_ms);
        assert_eq!(r.splits.len(), 3, "two checkpoints and the finish");
        assert_eq!(r.finish_time_ms, Some(r.splits[2].race_time_ms));
    }

    #[test]
    fn play_run_repeats_the_driven_run_and_ignores_live_input() {
        use tmf_scene::InputAction;
        let mut st = SimThread::spawn(Box::new(MockSimulation::new(false))).unwrap();
        // The played run loops and shows its finish for one tick only: read the finishes from the log, not a poll.
        st.send(Cmd::Speed(8.0));
        st.send(Cmd::Input(Input::Switch { action: InputAction::Accelerate, pressed: true }));
        let mut v = SimView::new(&st.shared);
        let sh = st.shared.clone();
        assert!(wait_ticks(&sh, MOCK_RUN_TICKS, || { v.refresh(&sh); v.race.result.is_some() }));
        let first = v.race.result.as_ref().unwrap().finish_time_ms;
        let run = v.run_id;
        // Letting go now must not change the replayed run.
        st.send(Cmd::Speed(8.0));
        st.send(Cmd::Input(Input::Switch { action: InputAction::Accelerate, pressed: false }));
        st.send(Cmd::PlayRun);
        assert!(wait_ticks(&sh, MOCK_RUN_TICKS, || { v.refresh(&sh); v.run_id != run && v.race.result.is_none() }));
        st.send(Cmd::Input(Input::Switch { action: InputAction::Brake, pressed: true }));
        let done = sh.finishes.lock().unwrap().len();
        assert!(wait_ticks(&sh, MOCK_RUN_TICKS, || sh.finishes.lock().unwrap().len() > done));
        st.stop();
        assert_eq!(sh.finishes.lock().unwrap()[done].finish_time_ms, first);
    }

    #[test]
    fn played_run_starts_again_when_it_reaches_the_finish() {
        use tmf_scene::InputAction;
        let mut st = SimThread::spawn(Box::new(MockSimulation::new(false))).unwrap();
        st.send(Cmd::Speed(8.0));
        st.send(Cmd::Input(Input::Switch { action: InputAction::Accelerate, pressed: true }));
        let mut v = SimView::new(&st.shared);
        let sh = st.shared.clone();
        assert!(wait_ticks(&sh, MOCK_RUN_TICKS, || { v.refresh(&sh); v.race.result.is_some() }));
        let first = v.race.result.as_ref().unwrap().finish_time_ms;
        st.send(Cmd::Speed(8.0));
        st.send(Cmd::PlayRun);
        let done = sh.finishes.lock().unwrap().len();
        assert!(wait_ticks(&sh, 3 * MOCK_RUN_TICKS, || sh.finishes.lock().unwrap().len() >= done + 2));
        st.stop();
        assert!(sh.finishes.lock().unwrap()[done..].iter().all(|r| r.finish_time_ms == first));
    }

    #[test]
    fn start_lights_follow_the_countdown() {
        use tmf_render::StartLights as L;
        let c = |ms| StartPhase::Counting(Duration::from_millis(ms));
        assert_eq!(StartPhase::Waiting.lights(), L::Red);
        assert_eq!((c(2900).lights(), c(1100).lights()), (L::Red, L::Red));
        assert_eq!((c(900).lights(), c(10).lights()), (L::Yellow, L::Yellow));
        assert_eq!(StartPhase::Running.lights(), L::Green);
    }
}
