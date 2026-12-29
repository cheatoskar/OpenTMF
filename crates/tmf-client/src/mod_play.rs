//! Shows the replay of a race with game modes from its record (`mod_tape`, `tmf_modes::run`): the followed car runs as a
//! simulation without physics, the other players' cars, the portals and what the modes draw follow its clock.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use glam::{Quat, Vec3};
use tmf_modes::options::RaceModes;

use tmf_modes::run::Run;
use tmf_render::{CarHandle, DynamicObject};
use tmf_scene::{
    BodyTilt, CameraPose, CarModel, Input, Mode, RaceCamera, RenderScene, RenderSceneExtras, SimResult, SimSnapshot, Simulation, TICK_MS, WheelSlip, WheelState,
};

use crate::interp::{self, InterpolatedCar};
use crate::mod_tape::{Pedals, motion_of, unpack};
use crate::modes::{Modes, Shown};
use crate::modes::portal::Rigid;
use crate::modes::portal::sim::{Jumps, Shared, lock, moved_frame};
use crate::modes::portal::view::{Cuts, draw_halves};
use crate::sim_thread::{Frame, cam_index};

/// A record that is watched.
pub struct Show {
    pub file: PathBuf,
    pub run: Run,
    pub modes: RaceModes,
    /// Player the cameras are with.
    follow: AtomicUsize,
    pub jumps: Jumps,
}

static CURRENT: Mutex<Option<Arc<Show>>> = Mutex::new(None);

/// The record of the race that is about to be loaded; `None`: no replay with a record. `file` is only looked into if it
/// is watched.
pub fn begin(file: Option<&Path>) -> Option<Arc<Show>> {
    let show = file.and_then(|f| {
        let run = read(f)?.inspect_err(|e| eprintln!("Replay with game modes: {e}; only its sampled path is shown")).ok()?;
        let modes = toml::from_str::<RaceModes>(&run.modes).unwrap_or_default().cleaned();
        // `TMF_REPLAY_PLAYER=<n>`: for automated runs.
        let follow = std::env::var("TMF_REPLAY_PLAYER").ok().and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).clamp(1, run.players.len()) - 1;
        println!("Replay with game modes: {} players, {:.1} s, {}", run.players.len(), f64::from(run.end() * TICK_MS) / 1000.0, modes.modes.join(" "));
        Some(Arc::new(Show { file: f.to_path_buf(), modes, follow: AtomicUsize::new(follow), ..Show::of(run) }))
    });
    *lock(&CURRENT) = show.clone();
    show
}

/// The record of `file`, if that is what [`begin`] was called with.
pub fn current(file: Option<&Path>) -> Option<Arc<Show>> {
    lock(&CURRENT).clone().filter(|s| Some(s.file.as_path()) == file)
}

#[cfg(feature = "fv")]
fn read(file: &Path) -> Option<Result<Run, String>> {
    record(&tmf_replay::ReplayFile::read_path(file).ok()?)
}

/// The record in a replay; `None`: an ordinary one.
#[cfg(feature = "fv")]
pub fn record(f: &tmf_replay::ReplayFile) -> Option<Result<Run, String>> {
    let record = tmf_replay::mod_run::record(f)?;
    Some(record.map_err(|e| e.to_string()).and_then(|b| Run::from_bytes(&b)).and_then(|r| {
        // Later versions may append words, never leave some out.
        if r.words < crate::mod_tape::MIN_WORDS { Err("the record of the race is damaged".into()) } else { Ok(r) }
    }))
}

#[cfg(not(feature = "fv"))]
fn read(_: &Path) -> Option<Result<Run, String>> {
    None
}

impl Show {
    pub fn of(run: Run) -> Show {
        Show { file: PathBuf::new(), run, modes: RaceModes::default(), follow: AtomicUsize::new(0), jumps: Jumps::default() }
    }

    /// Players the race had for its modes, also if only one was recorded.
    pub fn raced(&self) -> usize {
        crate::mod_tape::players_of(&self.run)
    }

    pub fn follow(&self) -> usize {
        self.follow.load(Ordering::Acquire)
    }

    /// Goes on to the next player; `false` with a single one.
    pub fn follow_next(&self) -> bool {
        self.follow.store((self.follow() + 1) % self.run.players.len(), Ordering::Release);
        self.run.players.len() > 1
    }

    pub fn end_ms(&self) -> u64 {
        u64::from(self.run.end().saturating_sub(1)) * u64::from(TICK_MS)
    }

    /// Race times of the horn.
    pub fn horns(&self) -> Vec<i64> {
        let on = |slot: &u32| self.run.row(0, *slot).is_some_and(|(_, row)| unpack(row, *slot, &self.run.players[0]).1.horn);
        (0..self.run.end()).filter(on).map(|s| i64::from(s) * i64::from(TICK_MS)).collect()
    }

    pub fn pedals(&self, slot: u64) -> Pedals {
        self.frame(self.follow(), slot as u32).1.1
    }

    /// Number of the part, the frame and the pedals.
    fn frame(&self, k: usize, slot: u32) -> (usize, (Frame, Pedals)) {
        let Some((part, row)) = self.run.row(k, slot) else { return Default::default() };
        (part, unpack(row, slot, &self.run.players[k]))
    }

    /// What takes the car of player `k` from the frame before `slot` to that of `slot`, if it does not drive there.
    fn jump(&self, k: usize, before: u32, slot: u32) -> Option<Rigid> {
        let ((p0, (a, _)), (p1, (b, _))) = (self.frame(k, before), self.frame(k, slot));
        if p0 != p1 {
            // Another run begins.
            let (a, b) = (a.snap.car, b.snap.car);
            let rot = Quat::from_array(b.rotation) * Quat::from_array(a.rotation).inverse();
            let rot = if rot.is_finite() && rot.length_squared() > 1e-6 { rot.normalize() } else { Quat::IDENTITY };
            return Some(Rigid { rot, from: Vec3::from_array(a.position), to: Vec3::from_array(b.position) });
        }
        self.run.jump(k, before, slot).map(|j| motion_of(&j.motion))
    }
}

/// Puts the portals of `slot` on the board. `stand`: number of changes that are on it, `None` if that is not known.
pub fn set_portals(all: &Shared, run: &Run, slot: u32, stand: &mut Option<usize>) {
    let n = run.gates.partition_point(|(s, _)| *s <= slot);
    if stand.replace(n) == Some(n) {
        return;
    }
    let mut board = lock(all);
    board.clear();
    for (_, c) in &run.gates[..n] {
        board.apply(c, None);
    }
}

/// The followed car. Its tick and its race time are the slot of the record: a race with several attempts has one clock.
struct PlayedSim {
    /// Answers what belongs to the track.
    track: Box<dyn Simulation>,
    show: Arc<Show>,
    slot: u32,
    last: Frame,
}

pub fn simulation(track: Box<dyn Simulation>, show: Arc<Show>) -> Box<dyn Simulation> {
    let mut sim = PlayedSim { track, show, slot: 0, last: Frame::default() };
    sim.go(0);
    Box::new(sim)
}

impl PlayedSim {
    fn go(&mut self, slot: u32) -> SimSnapshot {
        self.slot = slot.min(self.show.run.end().saturating_sub(1));
        self.last = self.show.frame(self.show.follow(), self.slot).1.0;
        self.last.snap.clone()
    }
}

impl Simulation for PlayedSim {
    fn step(&mut self, ticks: u32) -> SimResult<SimSnapshot> {
        for _ in 0..ticks {
            let before = self.slot;
            self.go(before + 1);
            if self.slot != before
                && let Some(m) = self.show.jump(self.show.follow(), before, self.slot)
            {
                self.show.jumps.push(u64::from(self.slot), m);
            }
        }
        Ok(self.last.snap.clone())
    }

    fn restart(&mut self) -> SimResult<SimSnapshot> {
        self.show.jumps.forget();
        Ok(self.go(0))
    }

    fn seek(&mut self, tick: u64) -> SimResult<Option<SimSnapshot>> {
        self.show.jumps.forget();
        Ok(Some(self.go(tick.min(u64::from(u32::MAX)) as u32)))
    }

    fn mode(&self) -> Mode {
        Mode::Replay
    }
    fn push_input(&mut self, _: Input) -> SimResult<()> {
        Ok(())
    }
    fn snapshot(&self) -> SimResult<SimSnapshot> {
        Ok(self.last.snap.clone())
    }
    fn wheel_states(&self) -> Option<[WheelState; 4]> {
        self.last.wheels
    }
    fn wheel_ground(&self) -> Option<[(u16, bool); 4]> {
        self.last.ground
    }
    fn wheel_slip(&self) -> Option<[WheelSlip; 4]> {
        self.last.slip
    }
    fn body_tilt(&self) -> Option<BodyTilt> {
        self.last.tilt
    }
    fn turbo_type(&self) -> Option<u8> {
        self.last.turbo
    }
    fn race_camera(&self, which: RaceCamera) -> Option<CameraPose> {
        self.last.cams[cam_index(which)]
    }
    fn render_scene(&self) -> SimResult<RenderScene> {
        self.track.render_scene()
    }
    fn car_model(&self) -> SimResult<Option<CarModel>> {
        self.track.car_model()
    }
    fn render_scene_extras(&self) -> SimResult<Option<RenderSceneExtras>> {
        self.track.render_scene_extras()
    }
    fn instance_block_names(&self) -> SimResult<Option<Vec<String>>> {
        self.track.instance_block_names()
    }
}

/// The render thread's side.
pub struct Played {
    pub show: Arc<Show>,
    /// None if only portals or collisions ran.
    pub modes: Option<(Modes, Arc<Shown>)>,
    pub portals: Shared,
    stand: Option<usize>,
    /// Slot of the last picture.
    at: u32,
    /// All players as shown, the followed one too.
    pub cars: Vec<InterpolatedCar>,
}

impl Played {
    pub fn new(show: Arc<Show>, modes: Option<(Modes, Arc<Shown>)>, portals: Shared) -> Played {
        let cars = show.run.players.iter().map(|_| InterpolatedCar::default()).collect();
        Played { show, modes, portals, stand: None, at: 0, cars }
    }

    /// Name of player `k`; `word`: the game's for "Player".
    pub fn name(&self, k: usize, word: &str, anonymous: bool) -> String {
        let name = tmf_ui::colorcode::strip(&self.show.run.players[k].name);
        if anonymous || name.trim().is_empty() { crate::split::player_name(word, k) } else { name }
    }

    pub fn spinning(&self) -> bool {
        self.modes.as_ref().is_some_and(|(m, _)| m.spinning(self.show.follow()))
    }

    /// Moves everything to `alpha` between the slots `before` and `at`; `main` is the followed car as shown.
    pub fn update(&mut self, before: u64, at: u64, alpha: f32, main: &InterpolatedCar) {
        let (before, at) = (before.min(at) as u32, at as u32);
        set_portals(&self.portals, &self.show.run, at, &mut self.stand);
        let was = std::mem::replace(&mut self.at, at);
        if let Some((m, shown)) = &mut self.modes {
            // Half a second in one picture is a jump, also for a slow computer.
            if at < was || at > was + 50 {
                m.forget();
            }
            shown.set(self.show.run.view(at));
        }
        let follow = self.show.follow();
        for (k, car) in self.cars.iter_mut().enumerate() {
            if k == follow {
                car.clone_from(main);
                continue;
            }
            let (mut a, b) = (self.show.frame(k, before).1.0, self.show.frame(k, at).1.0);
            if let Some(m) = self.show.jump(k, before, at) {
                a = moved_frame(&a, &m);
            }
            interp::interpolate(&a, &b, alpha, car);
        }
    }

    /// The cars that are not followed, with their players. `cars`: model of each player.
    pub fn draw_cars<'a>(&'a self, model: impl Fn(usize) -> Option<&'a CarHandle>, tilt: bool, out: &mut Vec<DynamicObject>, cuts: &mut Cuts) -> impl Iterator<Item = (usize, Vec3)> + 'a {
        let follow = self.show.follow();
        for (k, car) in self.cars.iter().enumerate().filter(|(k, _)| *k != follow) {
            let first = out.len();
            crate::split::push_car(model(k), car, tilt, out);
            if car.in_portal {
                draw_halves(&self.portals, &car.car, first, out, cuts);
            }
        }
        self.cars.iter().enumerate().filter(move |(k, _)| *k != follow).map(|(k, c)| (k, Vec3::from_array(c.car.position)))
    }

    /// Fire, smoke and sparks of the last [`Played::draw_modes`].
    pub fn puffs(&self) -> Option<&crate::modes::items::fx::Puffs> {
        self.modes.as_ref()?.0.puffs()
    }

    /// Boxes, traps, gates and the like.
    pub fn draw_modes(&mut self, now: Instant, alpha: f32, out: &mut Vec<DynamicObject>) {
        if let Some((m, _)) = &mut self.modes {
            m.follow(self.show.follow());
            m.set_slot(&self.show.run, self.at);
            let cars: Vec<_> = self.cars.iter().map(|c| &c.car).collect();
            m.frame(now, alpha, &cars, std::slice::from_mut(out));
        }
    }
}
