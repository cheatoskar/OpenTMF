//! The own car in a network race, on its simulation thread: what the session needs of it is noted ([`Tap`]), and what the
//! server and the other cars do to it is carried out ([`Online`]).
//!
//! From the inside out: physics, [`TappedSim`], start place, gates, [`BumperSim`], `modes::ModeSim`, portals. So before
//! each tick an item acts first, then the contact with other cars (which so already knows the new speed), then the
//! tick is computed, and last a portal takes the car away.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tmf_mp::modes::collision::tuning;
use tmf_collide::net::{Bumper, Judgement, NetTuning, State, Touch};
use tmf_modes::{Effect, Event, PlayerTick, View};
use tmf_mp::inputs::InputLog;
use tmf_mp::modes::collision::{MAX_TOUCHES, Message};
use tmf_mp::modes::rules::News;
use tmf_mp::state::{CarPose, Stamped};
use tmf_scene::*;

use crate::modes::{Buttons, Rules, registry};

/// A session runs: only then simulations are wrapped.
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// Of the simulation created last.
static TAP: Mutex<Option<Shared>> = Mutex::new(None);

pub type Shared = Arc<Mutex<Tap>>;

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn set_active(on: bool) {
    ACTIVE.store(on, Ordering::Release);
    if !on {
        *lock(&TAP) = None;
    }
}

pub fn active() -> bool {
    ACTIVE.load(Ordering::Acquire)
}

pub fn tap() -> Option<Shared> {
    lock(&TAP).clone()
}

#[derive(Debug, Default)]
pub struct Tap {
    /// Counts restarts.
    pub attempt: u32,
    pub tick: u64,
    pub inputs: InputLog,
    /// Start signal of this attempt.
    pub started: Option<Instant>,
    pub finish: Option<(u32, InputLog)>,
    pub finished: bool,
    pub pose: CarPose,
    pub at: Option<Instant>,
    /// Counts respawns and every other time the car was put somewhere else (portals).
    pub life: u8,
    pub respawns: u8,
    /// Checkpoints and laps of this run together, and both as last seen.
    pub progress: u16,
    seen: (u32, u32, u32),
}

impl Tap {
    pub fn stamped(&self, at_ms: u64, presses: u32) -> Stamped {
        Stamped { at_ms, run: self.attempt as u8, life: self.life, presses: presses as u8, respawns: self.respawns, progress: self.progress, pose: self.pose }
    }

    fn note(&mut self, s: &SimSnapshot, sim: &dyn Simulation) {
        let c = &s.car;
        self.tick = s.tick;
        self.at = Some(Instant::now());
        self.pose = CarPose {
            position: c.position,
            rotation: c.rotation,
            velocity: c.linear_velocity,
            steer: sim.wheel_states().map_or(0.0, |w| w[0].steer),
            wheel_contact: c.wheel_contact,
            turbo: sim.turbo_type().unwrap_or(0).min(3),
        };
        let now = (s.checkpoints_collected, s.laps_completed, s.respawn_count);
        let seen = std::mem::replace(&mut self.seen, now);
        self.progress = self.progress.saturating_add((now.0.saturating_sub(seen.0) + now.1.saturating_sub(seen.1)).min(0xffff) as u16);
        if now.2 != seen.2 {
            self.respawns = self.respawns.wrapping_add(1);
            self.life = self.life.wrapping_add(1);
        }
    }
}

pub struct TappedSim {
    inner: Box<dyn Simulation>,
    tap: Shared,
}

/// Without a session the simulation comes back as it is.
pub fn tapped(sim: Box<dyn Simulation>) -> Box<dyn Simulation> {
    if !active() || sim.mode() != Mode::Live {
        return sim;
    }
    let sim = TappedSim::new(sim);
    *lock(&TAP) = Some(sim.tap.clone());
    Box::new(sim)
}

impl TappedSim {
    fn new(inner: Box<dyn Simulation>) -> TappedSim {
        let mut tap = Tap::default();
        if let Ok(s) = inner.snapshot() {
            tap.seen = (s.checkpoints_collected, s.laps_completed, s.respawn_count);
            tap.note(&s, &*inner);
        }
        TappedSim { inner, tap: Arc::new(Mutex::new(tap)) }
    }
}

/// Everything a wrapper only passes on.
macro_rules! pass_on {
    () => {
        fn render_scene(&self) -> SimResult<RenderScene> {
            self.inner.render_scene()
        }
        fn mode(&self) -> Mode {
            self.inner.mode()
        }
        fn snapshot(&self) -> SimResult<SimSnapshot> {
            self.inner.snapshot()
        }
        fn car_model(&self) -> SimResult<Option<CarModel>> {
            self.inner.car_model()
        }
        fn wheel_states(&self) -> Option<[WheelState; 4]> {
            self.inner.wheel_states()
        }
        fn wheel_ground(&self) -> Option<[(u16, bool); 4]> {
            self.inner.wheel_ground()
        }
        fn wheel_slip(&self) -> Option<[WheelSlip; 4]> {
            self.inner.wheel_slip()
        }
        fn body_tilt(&self) -> Option<BodyTilt> {
            self.inner.body_tilt()
        }
        fn turbo_type(&self) -> Option<u8> {
            self.inner.turbo_type()
        }
        fn race_camera(&self, which: RaceCamera) -> Option<CameraPose> {
            self.inner.race_camera(which)
        }
        fn render_scene_extras(&self) -> SimResult<Option<RenderSceneExtras>> {
            self.inner.render_scene_extras()
        }
        fn instance_block_names(&self) -> SimResult<Option<Vec<String>>> {
            self.inner.instance_block_names()
        }
        fn motion(&self) -> Option<CarMotion> {
            self.inner.motion()
        }
        fn set_portals(&mut self, portals: &[tmf_scene::PortalHole]) -> bool {
            self.inner.set_portals(portals)
        }
        fn set_lifts(&mut self, lifts: &[tmf_scene::LiftBox]) -> bool {
            self.inner.set_lifts(lifts)
        }
        fn portal_inside(&self) -> Option<usize> {
            self.inner.portal_inside()
        }
        fn car_body(&self) -> Option<CarBody> {
            self.inner.car_body()
        }
    };
}
#[cfg(feature = "mods")]
pub(crate) use pass_on;

impl Simulation for TappedSim {
    fn step(&mut self, ticks: u32) -> SimResult<SimSnapshot> {
        let s = self.inner.step(ticks)?;
        let mut t = lock(&self.tap);
        if t.started.is_none() {
            t.started = Instant::now().checked_sub(Duration::from_millis(s.tick * u64::from(TICK_MS)));
        }
        t.note(&s, &*self.inner);
        if let Some(time) = s.finish_time_ms.filter(|_| s.race_completed && !t.finished) {
            t.finished = true;
            t.finish = Some((time, std::mem::take(&mut t.inputs)));
        }
        Ok(s)
    }
    fn push_input(&mut self, input: Input) -> SimResult<()> {
        self.inner.push_input(input)?;
        let mut t = lock(&self.tap);
        if !t.finished {
            let tick = t.tick as u32;
            t.inputs.push(tick, input);
        }
        Ok(())
    }
    fn restart(&mut self) -> SimResult<SimSnapshot> {
        let s = self.inner.restart()?;
        let mut t = lock(&self.tap);
        // A finish nobody has fetched yet stays: the restart may follow at once.
        *t = Tap { attempt: t.attempt.wrapping_add(1), finish: t.finish.take(), seen: (s.checkpoints_collected, s.laps_completed, s.respawn_count), ..Tap::default() };
        t.note(&s, &*self.inner);
        Ok(s)
    }
    /// A push changes the speed only; whoever changes the place takes the car out of one view and into another.
    fn set_motion(&mut self, motion: &CarMotion) -> SimResult<()> {
        let moved = self.inner.motion().is_none_or(|m| m.position != motion.position);
        self.inner.set_motion(motion)?;
        let mut t = lock(&self.tap);
        if moved {
            t.life = t.life.wrapping_add(1);
            (t.pose.position, t.pose.rotation) = (motion.position, motion.rotation);
        }
        t.pose.velocity = motion.velocity;
        Ok(())
    }
    pass_on!();
}

// -------------------------------------------------------------------- what comes from the server

/// One mode's side of the news: items and co-op are judged apart and each only knows its own part of a car.
#[derive(Default)]
struct Told {
    /// What the server says of each mode, in the order of [`registry::ALL`].
    views: Vec<View>,
    events: Vec<Event>,
    effects: Vec<Effect>,
    /// When the last shots arrived.
    shots: Option<Instant>,
}

impl Told {
    fn view(&self) -> View {
        let mut v = View::default();
        for (m, new) in registry::ALL.iter().zip(&self.views) {
            if let Some(merge) = m.merge {
                merge(&mut v, new);
            }
        }
        v
    }
}

#[derive(Default)]
struct Contacts {
    /// The body that counts for everybody.
    body: Option<tmf_collide::solver::Shape>,
    states: Vec<State>,
    judgements: Vec<Judgement>,
    gone: Vec<u8>,
    touches: Vec<Touch>,
}

/// More is not waited for: a held simulation must not fill the memory.
const MAX_WAITING: usize = 512;
/// The server sends shots this often (`tmf_mp::modes::rules`).
const SHOT_S: f32 = 0.033;

/// The link between the session on the render thread and the own car.
pub struct Online {
    told: Mutex<Told>,
    contacts: Mutex<Contacts>,
    buttons: Buttons,
    /// Session time / 10 ms of the first tick of an attempt.
    base: Mutex<Option<(u32, u64)>>,
    racing: AtomicBool,
}

impl Online {
    pub fn new() -> Arc<Online> {
        Arc::new(Online { told: Mutex::default(), contacts: Mutex::default(), buttons: Buttons::default(), base: Mutex::new(None), racing: AtomicBool::new(false) })
    }

    pub fn presses(&self) -> u32 {
        self.buttons.presses()
    }

    /// Football: ticks of thrust so far.
    pub fn burned(&self) -> u32 {
        self.buttons.burned()
    }

    pub fn set_base(&self, attempt: u32, tick: u64) {
        *lock(&self.base) = Some((attempt, tick));
    }

    pub fn set_racing(&self, on: bool) {
        self.racing.store(on, Ordering::Release);
    }

    /// Before the next race on the same track. Returns how the match with a ball stood that ended.
    pub fn clear(&self) -> Option<View> {
        let told = std::mem::take(&mut *lock(&self.told));
        let mut c = lock(&self.contacts);
        *c = Contacts { body: c.body.take(), ..Contacts::default() };
        told.views.into_iter().find(|v| v.ball.is_some())
    }

    /// `mode`: whose message it is.
    pub fn news(&self, mode: &str, n: News) {
        let Some(at) = registry::ALL.iter().position(|m| m.name == mode) else { return };
        let mut t = lock(&self.told);
        match n {
            News::Effect(e) if t.effects.len() < MAX_WAITING => t.effects.push(e),
            News::Event(e) if t.events.len() < MAX_WAITING => t.events.push(e),
            News::Effect(_) | News::Event(_) => {}
            n => {
                if matches!(n, News::Shots { .. } | News::Ball { .. }) {
                    t.shots = Some(Instant::now());
                }
                if t.views.is_empty() {
                    t.views.resize_with(registry::ALL.len(), View::default);
                }
                n.apply(&mut t.views[at]);
            }
        }
    }

    /// `Err`: nothing a server says.
    pub fn collision(&self, m: Message) -> Result<(), ()> {
        let mut c = lock(&self.contacts);
        match m {
            Message::Outline(o) => c.body = Some(o.shape().ok_or(())?),
            Message::Judgement(j) if c.judgements.len() < MAX_WAITING => c.judgements.push(j),
            Message::Judgement(_) => {}
            Message::Touches(_) => return Err(()),
        }
        Ok(())
    }

    pub fn other(&self, s: State) {
        let mut c = lock(&self.contacts);
        if c.body.is_some() && c.states.len() < MAX_WAITING {
            c.states.push(s);
        }
    }

    pub fn gone(&self, player: u8) {
        let mut c = lock(&self.contacts);
        if c.gone.len() < MAX_WAITING {
            c.gone.push(player);
        }
    }

    pub fn touches(&self) -> Vec<Touch> {
        let mut t = lock(&self.contacts).touches.clone();
        t.truncate(MAX_TOUCHES);
        t
    }
}

impl Rules for Online {
    fn buttons(&self, _: usize) -> Option<&Buttons> {
        Some(&self.buttons)
    }

    /// The report goes with the car states; what the server decided meanwhile acts on this tick.
    fn exchange(&self, _: usize, _: PlayerTick, out: &mut Vec<Effect>) {
        out.append(&mut lock(&self.told).effects);
    }

    fn restart(&self, _: usize) {
        lock(&self.told).effects.clear();
    }

    fn close(&self, _: usize) {}

    fn set_left(&self, _: usize, _: bool) {}

    fn look(&self) -> (View, Vec<Event>) {
        let mut t = lock(&self.told);
        (t.view(), std::mem::take(&mut t.events))
    }

    fn picture(&self) -> Option<View> {
        Some(lock(&self.told).view())
    }

    fn shot_alpha(&self, _: f32) -> f32 {
        lock(&self.told).shots.map_or(1.0, |t| t.elapsed().as_secs_f32() / SHOT_S)
    }
}

// -------------------------------------------------------------------- collisions

/// Pushes the own car against the others, tick by tick.
pub struct BumperSim {
    inner: Box<dyn Simulation>,
    online: Arc<Online>,
    tap: Shared,
    me: u8,
    bumper: Option<Bumper>,
    refused: bool,
}

impl BumperSim {
    pub fn new(inner: Box<dyn Simulation>, online: Arc<Online>, tap: Shared, me: u8) -> BumperSim {
        BumperSim { inner, online, tap, me, bumper: None, refused: false }
    }

    fn meet(&mut self) {
        let Some(motion) = self.inner.motion().filter(|_| !self.refused) else { return };
        let (attempt, tick, stamped, finished) = {
            let t = lock(&self.tap);
            (t.attempt, t.tick, t.stamped(0, 0), t.finished)
        };
        let Some(base) = lock(&self.online.base).filter(|(a, _)| *a == attempt).map(|(_, b)| b) else { return };
        let now = base + tick;
        let racing = self.online.racing.load(Ordering::Acquire) && !finished;
        let out = {
            let mut c = lock(&self.online.contacts);
            if self.bumper.is_none() {
                self.bumper = c.body.clone().map(|shape| Bumper::new(self.me, shape, tuning(&crate::experiment::options().collision), NetTuning::default()));
            }
            let Some(b) = &mut self.bumper else { return };
            c.gone.drain(..).for_each(|p| b.remove(p));
            c.states.drain(..).for_each(|s| b.state(now, s));
            c.judgements.drain(..).for_each(|j| b.judgement(now, &j));
            c.touches = b.touches(now);
            // The same numbers the server makes of the state of this tick.
            let seen = tmf_mp::modes::collision::state(self.me, &stamped, racing);
            b.step(&State { tick: now, motion, ..seen })
        };
        if out != motion
            && let Err(e) = self.inner.set_motion(&out)
        {
            eprintln!("Collisions: the car cannot be moved: {e}");
            self.refused = true;
        }
    }
}

impl Simulation for BumperSim {
    fn step(&mut self, ticks: u32) -> SimResult<SimSnapshot> {
        let mut last = None;
        for _ in 0..ticks {
            self.meet();
            last = Some(self.inner.step(1)?);
        }
        last.map_or_else(|| self.inner.snapshot(), Ok)
    }
    fn push_input(&mut self, input: Input) -> SimResult<()> {
        self.inner.push_input(input)
    }
    fn restart(&mut self) -> SimResult<SimSnapshot> {
        self.inner.restart()
    }
    fn set_motion(&mut self, motion: &CarMotion) -> SimResult<()> {
        self.inner.set_motion(motion)
    }
    pass_on!();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::MockSimulation;
    #[cfg(feature = "mods")]
    use tmf_modes::{CarView, items::Item};

    #[test]
    #[cfg(feature = "fv")]
    #[ignore = "needs the installed game"]
    fn the_server_knows_the_car() {
        let packs = tmf_paths::find_packs(None).expect("the installed game");
        let arena = tmf_mp::arena::track(tmf_modes::football::arena::Size::Small, &[]).unwrap();
        assert_eq!(arena.environment, Some(0));
        let sim = tmf_physics::ForeverSimulation::open(&packs, &arena.path, Mode::Live).unwrap();
        let o = tmf_collide::outline(&sim).unwrap();
        assert!(o.is_stadium_car(), "{o:?}");
    }

    #[test]
    #[cfg(feature = "mods")]
    fn the_goals_outlive_the_match() {
        let online = Online::new();
        assert!(online.clear().is_none());
        let ball = tmf_modes::football::BallView { goals: [1, 3], ..Default::default() };
        online.news("football", News::Ball { at_ms: 0, ball, tanks: vec![] });
        online.news("football", News::Scores(vec![Default::default(), tmf_modes::football::Score([3, 0, 1, 4])]));
        let ended = online.clear().unwrap();
        assert_eq!((ended.ball.unwrap().goals, ended.cars[1].play.score.points()), ([1, 3], 43));
        assert!(online.clear().is_none(), "only once");
    }

    /// An own server without rules of the mods; what an older one tells of them changes nothing.
    #[test]
    #[cfg(not(feature = "mods"))]
    fn news_of_the_mods_change_nothing() {
        let (o, mut out) = (Online::new(), Vec::new());
        o.news("items", News::Effect(Effect::Respawn));
        o.news("machines", News::Machines { on: 4, lifts: 2 });
        o.exchange(0, PlayerTick::default(), &mut out);
        assert!(out.is_empty() && o.look().0 == Default::default());
    }

    #[test]
    fn the_wrapper_notes_inputs_start_and_restart() {
        let mut sim = TappedSim::new(Box::new(MockSimulation::new(false)));
        let tap = sim.tap.clone();
        let gas = Input::Switch { action: InputAction::Accelerate, pressed: true };
        sim.push_input(gas).unwrap();
        assert!(lock(&tap).started.is_none());
        sim.step(1).unwrap();
        sim.step(4).unwrap();
        sim.push_input(gas).unwrap();
        {
            let t = lock(&tap);
            let mut expected = InputLog::default();
            expected.push(0, gas);
            expected.push(5, gas);
            assert_eq!((&t.inputs, t.tick, t.attempt), (&expected, 5, 0));
            assert!(t.started.is_some());
        }
        sim.restart().unwrap();
        let t = lock(&tap);
        assert!(t.inputs.is_empty() && t.started.is_none() && t.attempt == 1);
    }

    #[test]
    #[cfg(feature = "mods")]
    fn items_and_gates_do_not_overwrite_each_other() {
        let o = Online::new();
        o.news("items", News::Car(3, CarView { hand: Some(Item::Boost), ..Default::default() }));
        o.news("coop", News::Car(3, CarView { closed: 5, at_gate: true, ..Default::default() }));
        o.news("items", News::Car(4, CarView { shield: true, ..Default::default() }));
        let (v, _) = o.look();
        assert_eq!((v.cars[3].hand, v.cars[3].closed, v.cars[3].at_gate, v.cars[4].shield), (Some(Item::Boost), 5, true, true));
    }

    #[test]
    #[cfg(feature = "mods")]
    fn machines_are_added_to_the_rest_of_the_picture() {
        let o = Online::new();
        o.news("items", News::Car(3, CarView { hand: Some(Item::Boost), ..Default::default() }));
        o.news("machines", News::Car(3, CarView { closed: 6, ..Default::default() }));
        o.news("machines", News::Machines { on: 4, lifts: 2 });
        o.news("machines", News::Switches { plates: vec![true], joins: vec![] });
        let (v, _) = o.look();
        assert_eq!((v.cars[3].hand, v.cars[3].closed, v.on, v.lifts, v.plates), (Some(Item::Boost), 6, 4, 2, vec![true]));
    }

    #[test]
    #[cfg(feature = "mods")]
    fn an_effect_acts_once_and_not_on_the_next_run() {
        let (o, mut out) = (Online::new(), Vec::new());
        o.news("items", News::Effect(Effect::Respawn));
        o.exchange(0, PlayerTick::default(), &mut out);
        o.exchange(0, PlayerTick::default(), &mut out);
        assert_eq!(out, [Effect::Respawn]);
        o.news("items", News::Effect(Effect::Respawn));
        o.restart(0);
        out.clear();
        o.exchange(0, PlayerTick::default(), &mut out);
        assert!(out.is_empty());
    }
}
