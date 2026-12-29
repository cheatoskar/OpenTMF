//! The added game modes in a race at this computer, switched on as `experiment` says; they can run together. Own design, not
//! in the original; a draft.
//!
//! Every mode has a file or folder of its own in `modes/` and one line in the list below. Nothing else here knows any of them:
//! [`attach`] asks each one for its rules and its [`Face`], puts the simulations under the rules ([`car::ModeSim`]) and gives the render
//! thread its side, [`Modes`]: buttons in, shapes, sounds and race display out.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tmf_collide::{Block, Blocks};
use tmf_menu::screens::{PositionCard, RaceHudValues};
use tmf_modes::items::Flight;
use tmf_modes::objects::Course;
use tmf_modes::{Game, View, catalog};
use tmf_render::{DynamicObject, SceneRenderer};
use tmf_scene::{CarState, Mode, RaceTrigger, RenderScene, Simulation};
use winit::keyboard::KeyCode;

use crate::camera::Camera;
use crate::cup_table::{Area, Sheet};
use crate::input::{Controls, KeyMap, KeyState, Pad};
use crate::split::{Device, MAX_PLAYERS, Setup};
use crate::{course, experiment, split_mode};

mod car;
mod devices;
mod face;
mod fitted;
mod gate_look;
pub mod life;
pub mod models;
mod partlog;
pub(crate) mod keys;
pub mod registry;
mod rules;
mod start;
mod track;

macro_rules! modes {
    ($($(#[$when:meta])* $see:vis $mode:ident,)+) => {
        $($(#[$when])* $see mod $mode;)+
        /// Every mode of this program. Where two have something for the same place the first one goes before: the item button,
        /// the line on the race display. What a server says of the items is the ground the others add to.
        pub static ALL: &[&registry::ModeEntry] = &[$($(#[$when])* &$mode::MODE,)+];
    };
}

modes! {
    pub items,
    coop,
    machines,
    firewater,
    pub football,
    pub portal,
    pub collision,
    #[cfg(test)] tailwind,
}

use car::{Beside, ModeSim};
pub use face::{Face, Noise};
use face::{Hud, Moment, Out};
use items::fx::Puffs;
pub use keys::{Job, is_mode_key, keys_to_show, label};
use registry::ModeEntry;
use rules::Hub;
pub use rules::{Buttons, Rules, Shown};
use start::{Place, Scene, Start};
#[cfg(test)]
pub use track::Faces;

/// Who drives at this computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Players {
    /// Split screen: all modes.
    Several,
    /// Only the modes that do not need somebody else.
    One,
    /// Replays, hot seat: none.
    Other,
}

/// The gates of the track for a race of `players`, all open; none if they do not work in it. The walls of a mode stand for
/// everybody.
pub fn gates(players: usize) -> Arc<Blocks> {
    let course = course::current();
    let modes: Vec<_> = registry::with_rules().collect();
    let list = if modes.iter().any(|m| (m.gates_work)(&course, players)) { tmf_modes::coop::gate_boxes(&course.objects) } else { Vec::new() };
    let walls = modes.iter().flat_map(|m| (m.walls)(&course)).collect();
    let blocks = |l: Vec<tmf_modes::coop::GateBox>| l.into_iter().map(|g| Block { center: g.center, forward: g.forward, up: [0.0, 1.0, 0.0], half: g.half }).collect();
    Arc::new(Blocks::with_walls(blocks(list), blocks(walls), players))
}

/// Modes a player can tick that make one race of a time attack, see [`prepare`].
pub const COMMON_START: [&str; 2] = ["items", "coop"];

/// Rules need a common start: a time attack, where everyone starts again when they like, becomes a single race.
pub fn prepare(setup: &mut Option<Setup>) {
    if let Some(s) = setup.as_mut().filter(|_| registry::with_rules().next().is_some()) {
        s.stagger_ms = 0;
        if s.mode.mode == split_mode::Mode::TimeAttack {
            s.mode.mode = split_mode::Mode::Race;
        }
    }
}

/// A player whose gamepad is gone for this long has left the race.
const AWAY: Duration = Duration::from_secs(10);
/// How long a message stays on the HUD card, and the names of the modes a track switched on.
const NOTE: Duration = Duration::from_secs(2);
const MODES_NOTE: Duration = Duration::from_secs(8);

/// The render side of a recorded race on `track` (a track or a replay of it). `players` of the `raced` who drove in it
/// were recorded.
pub fn watch(players: usize, raced: usize, track: Option<&Path>, scene: &RenderScene) -> Option<(Modes, Arc<Shown>)> {
    let modes: Vec<_> = registry::with_rules().collect();
    if modes.is_empty() {
        return None;
    }
    let course = course::current();
    let faces = begin(&mut Start {
        place: Place::Recording,
        modes: &modes,
        course: &course,
        options: &experiment::options(),
        players,
        triggers: &[],
        gates_work: modes.iter().any(|m| (m.gates_work)(&course, raced)),
        gates: &Blocks::default(),
        beside: Vec::new(),
        game: None,
        track,
        scene: Scene::Loaded(scene),
    });
    let shown = Arc::new(Shown::default());
    Some((Modes::new(faces, shown.clone(), 0, players, &course, false), shown))
}

type Faced = (&'static ModeEntry, Box<dyn Face>);

fn begin(s: &mut Start) -> Vec<Faced> {
    s.modes.iter().filter_map(|m| Some((*m, (m.begin?)(s)))).collect()
}

/// The render thread's side of the modes of a race.
pub struct Modes {
    faces: Vec<Faced>,
    hub: Arc<dyn Rules>,
    /// The player of the first view.
    first: usize,
    course: Arc<Course>,
    view: View,
    out: Out,
    /// Players of this computer, from `first` on.
    seats: usize,
    /// Where the view of each seat lies: -1 left to 1 right.
    columns: [f32; MAX_PLAYERS],
    /// Modes the track switched on, named at the start.
    switched_on: Vec<&'static str>,
    /// Since when a player's gamepad is missing.
    away: Vec<Option<Instant>>,
    ended: Option<Instant>,
    began: Instant,
    log: bool,
    /// Drives instead of a player in automated runs.
    trial: Option<football::trial::Trial>,
    chases: [football::view::Chase; MAX_PLAYERS],
    /// [`Modes::show`]: whether the channels are on, whatever the rules say.
    shown: Option<bool>,
    /// Of all modes, when more than one has any now.
    puffs: Puffs,
}

type Sims = (Box<dyn Simulation>, Vec<Box<dyn Simulation>>, Option<Modes>);

/// Puts the simulations of a race at this computer under the rules of the active modes. Without one they come back
/// untouched.
#[allow(clippy::too_many_arguments)]
pub fn attach(first: Box<dyn Simulation>, others: Vec<Box<dyn Simulation>>, gates: &Arc<Blocks>, who: Players, track: Option<&Path>, scene: &RenderScene, triggers: &[RaceTrigger], automated: bool) -> Sims {
    let modes: Vec<_> = match who {
        Players::Several => registry::with_rules().collect(),
        Players::One => registry::with_rules().filter(|m| !catalog::info(m.name).is_some_and(|i| i.needs_others)).collect(),
        Players::Other => Vec::new(),
    };
    attach_modes(&modes, first, others, gates, track, scene, triggers, automated)
}

#[allow(clippy::too_many_arguments)]
fn attach_modes(modes: &[&'static ModeEntry], first: Box<dyn Simulation>, others: Vec<Box<dyn Simulation>>, gates: &Arc<Blocks>, track: Option<&Path>, scene: &RenderScene, triggers: &[RaceTrigger], automated: bool) -> Sims {
    if modes.is_empty() {
        return (first, others, None);
    }
    let course = course::current();
    let players = (others.len() + 1).min(MAX_PLAYERS);
    let clock = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
    let options = experiment::options();
    let mut start = Start {
        place: Place::Here,
        modes,
        course: &course,
        options: &options,
        players,
        triggers,
        gates_work: modes.iter().any(|m| (m.gates_work)(&course, players)),
        gates,
        beside: (0..players).map(|_| Vec::new()).collect(),
        game: Some(Game::new(players, if automated { 1 } else { clock }).with_options_on(&options, &course)),
        track,
        scene: Scene::Loaded(scene),
    };
    let faces = begin(&mut start);
    let hub = Hub::new(start.game.take().unwrap_or_else(|| Game::new(players, 1)));
    let mut beside = std::mem::take(&mut start.beside).into_iter();
    // Never more than the seats of the setup page; a further one would drive without the modes.
    let mut sims = std::iter::once(first).chain(others).enumerate().map(|(k, sim)| match beside.next() {
        Some(b) => Box::new(ModeSim::new(sim, hub.clone(), gates.clone(), k, k).with(b)) as Box<dyn Simulation>,
        None => sim,
    });
    let first = sims.next().expect("the first simulation");
    let others = sims.collect();
    let modes = Modes { away: vec![None; players], ..Modes::new(faces, hub, 0, players, &course, automated) };
    (first, others, Some(modes))
}

/// The same for the one car of this computer in a network race, which drives as player `me` under the rules of the server.
pub fn attach_online(sim: Box<dyn Simulation>, rules: Arc<dyn Rules>, me: usize, gates: &Arc<Blocks>, track: Option<&Path>, triggers: &[RaceTrigger], automated: bool) -> (Box<dyn Simulation>, Option<Modes>) {
    let modes: Vec<_> = registry::with_rules().filter(|_| sim.mode() == Mode::Live).collect();
    attach_online_modes(&modes, sim, rules, me, gates, track, triggers, automated)
}

#[allow(clippy::too_many_arguments)]
fn attach_online_modes(modes: &[&'static ModeEntry], sim: Box<dyn Simulation>, rules: Arc<dyn Rules>, me: usize, gates: &Arc<Blocks>, track: Option<&Path>, triggers: &[RaceTrigger], automated: bool) -> (Box<dyn Simulation>, Option<Modes>) {
    if modes.is_empty() {
        return (sim, None);
    }
    let course = course::current();
    let players = tmf_mp::MAX_PLAYERS;
    let mut start = Start {
        place: Place::Server,
        modes,
        course: &course,
        options: &experiment::options(),
        players,
        triggers,
        gates_work: modes.iter().any(|m| (m.gates_work)(&course, players)),
        gates,
        beside: vec![Vec::new()],
        game: None,
        track,
        scene: Scene::Of(&*sim),
    };
    let faces = begin(&mut start);
    let beside: Vec<Box<dyn Beside>> = start.beside.drain(..).flatten().collect();
    let sim = Box::new(ModeSim::new(sim, rules.clone(), gates.clone(), me, 0).with(beside));
    (sim, Some(Modes::new(faces, rules, me, players, &course, automated)))
}

impl Modes {
    fn new(faces: Vec<Faced>, hub: Arc<dyn Rules>, first: usize, players: usize, course: &Arc<Course>, log: bool) -> Modes {
        Modes {
            faces,
            hub,
            first,
            switched_on: course.modes().collect(),
            course: course.clone(),
            view: View::default(),
            out: Out { noises: Vec::new(), notes: vec![None; players] },
            seats: 1,
            columns: [0.0; MAX_PLAYERS],
            away: Vec::new(),
            ended: None,
            began: Instant::now(),
            log,
            trial: tmf_modes::football::Pitch::of(&course.objects).filter(|_| log).and_then(|p| football::trial::Trial::wanted(Some(p))),
            chases: Default::default(),
            shown: None,
            puffs: Puffs::default(),
        }
    }

    pub fn rules(&self) -> Arc<dyn Rules> {
        self.hub.clone()
    }

    /// The only view is that of player `k`.
    pub fn follow(&mut self, k: usize) {
        self.first = k;
    }

    /// Item button of everybody at this computer.
    pub fn press_all(&self) {
        (0..self.seats).for_each(|k| self.hub.press(self.first + k));
    }

    /// Buttons of the only player at this computer, who has every device.
    pub fn solo_key(&self, code: KeyCode, map: &KeyMap) {
        self.key(code, &[Device::Keyboard], map);
    }

    pub fn solo_pad(&self, keys: &KeyState, pad: &mut Pad, blocked: bool) {
        let (item, jump) = pad.take_mode();
        self.pressed(self.first, item && !blocked, jump && !blocked);
        self.hold(self.first, &[Some(Device::Keyboard), None], keys, pad, blocked);
    }

    pub fn key(&self, code: KeyCode, devices: &[Device], map: &KeyMap) {
        for (k, d) in devices.iter().enumerate() {
            let [item, jump] = [Job::Item, Job::Jump].map(|j| keys::keys(j, *d, map).contains(&code));
            self.pressed(self.first + k, item, jump);
        }
    }

    fn pressed(&self, k: usize, item: bool, jump: bool) {
        if item {
            self.hub.press(k);
        }
        if let Some(b) = self.hub.buttons(k).filter(|_| jump) {
            b.jump();
        }
    }

    /// What player `k` holds on these devices; `None`: every pad.
    fn hold(&self, k: usize, devices: &[Option<Device>], keys: &KeyState, pad: &mut Pad, blocked: bool) {
        let Some(b) = self.hub.buttons(k) else { return };
        if blocked {
            return b.hold(false, false, 0.0);
        }
        let (mut item, mut jump, mut tilt) = (false, false, 0.0);
        for d in devices {
            let (i, j, t) = match d {
                Some(Device::Pad(id)) => pad.mode_held(Some(*id)),
                None => pad.mode_held(None),
                Some(d) => {
                    let [i, j] = [Job::Item, Job::Jump].map(|job| keys::keys(job, *d, keys.map()).iter().any(|c| keys.is_held(*c)));
                    (i, j, 0.0)
                }
            };
            (item, jump) = (item || i, jump || j);
            tilt = if t != 0.0 { t } else { tilt };
        }
        let trial = self.trial.as_ref().and_then(|t| t.keys(k)).is_some_and(|(_, boost)| boost);
        b.hold(item || trial, jump, tilt);
    }

    /// `c`, or what the driver of an automated run does at this seat.
    pub fn driven(&self, seat: usize, c: Controls) -> Controls {
        self.trial.as_ref().and_then(|t| t.keys(self.first + seat)).map_or(c, |(own, _)| own)
    }

    /// Buttons of the players in split screen, and who has left: a pad that stays unplugged.
    pub fn pads(&mut self, devices: &[Device], keys: &KeyState, pad: &mut Pad, blocked: bool) {
        for (k, d) in devices.iter().enumerate() {
            self.hold(k, &[Some(*d)], keys, pad, blocked);
        }
        let now = Instant::now();
        for (k, away) in self.away.iter_mut().enumerate() {
            let Some(&Device::Pad(id)) = devices.get(k) else { continue };
            let pressed = pad.device(id).map(|p| p.take_mode());
            if let (Some((_, true)), Some(b), false) = (pressed, self.hub.buttons(k), blocked) {
                b.jump();
            }
            let pressed = pressed.map(|(item, jump)| item || jump && !blocked && { *away = None; false });
            let was = away.is_some_and(|t| now >= t + AWAY);
            match pressed {
                Some(true) if !blocked => {
                    self.hub.press(k);
                    *away = None;
                }
                Some(_) => *away = None,
                None => {
                    away.get_or_insert(now);
                }
            }
            let is = away.is_some_and(|t| now >= t + AWAY);
            if is != was {
                self.hub.set_left(k, is);
            }
        }
    }

    /// Players who have left the race.
    pub fn gone(&self) -> impl Iterator<Item = usize> + '_ {
        let now = Instant::now();
        self.away.iter().enumerate().filter(move |(_, t)| t.is_some_and(|t| now >= t + AWAY)).map(|(k, _)| k)
    }

    /// The portals of the race, which are there after the modes.
    pub fn set_portals(&mut self, all: &portal::sim::Shared) {
        self.hub.portals(all);
        self.faces.iter_mut().for_each(|(_, f)| f.portals(all));
    }

    /// Whether a gate or something else solid of a mode stands between two points, as player `seat` sees it.
    pub fn hides(&self, seat: usize, from: glam::Vec3, to: glam::Vec3) -> bool {
        self.faces.iter().any(|(_, f)| f.hides(seat, from, to))
    }

    /// For a picture without a drive: gates and lifts stand so far open (0 to 1); open at all, every channel is on.
    #[cfg(feature = "fv")]
    pub fn show(&mut self, open: f32) {
        self.shown = Some(open > 0.0);
        self.faces.iter_mut().for_each(|(_, f)| f.show(open));
    }

    /// What the modes tell their halves on the server before the start, with their names.
    pub fn tell(&self) -> impl Iterator<Item = (&'static str, Vec<u8>)> + '_ {
        self.faces.iter().flat_map(|(m, f)| f.tell().into_iter().map(|t| (m.name, t)))
    }

    /// After how many ticks a projectile meets a wall.
    pub fn first_wall(&self, f: &Flight) -> Option<u32> {
        self.faces.iter().find_map(|(_, face)| face.first_wall(f))
    }

    /// The car of player `k` turns after a hit.
    pub fn spinning(&self, k: usize) -> bool {
        self.view.cars.get(k).is_some_and(|c| c.spinning)
    }

    /// The goals of both teams once the match is over.
    pub fn match_result(&self, tr: impl Fn(&str) -> String) -> Option<Vec<(String, Option<String>)>> {
        let goals = self.view.over.and(self.view.ball)?.goals;
        let mut teams = [0, 1].map(|t| (tr(football::TEAMS[t]), goals[t]));
        teams.sort_by_key(|(_, g)| std::cmp::Reverse(*g));
        Some(teams.map(|(t, g)| (t, Some(g.to_string()))).into())
    }

    /// Time of the team once all are in: that of the last one.
    pub fn team_ms(&self) -> Option<u32> {
        self.view.team_ms
    }

    /// When the rules ended the race.
    pub fn ended(&self) -> Option<Instant> {
        self.ended
    }

    /// Creates the shapes in the renderer, after every load of the track.
    /// The cars are there already.
    pub fn load_shapes(&mut self, scene: &mut SceneRenderer) {
        self.faces.iter_mut().for_each(|(_, f)| f.load(scene));
    }

    /// The pitch and where the ball is, while a match is on.
    pub fn match_seen(&self) -> Option<(tmf_modes::football::Pitch, glam::Vec3)> {
        let pitch = tmf_modes::football::Pitch::of(&self.course.objects)?;
        // Before the server has said anything it hangs over the middle.
        let ball = self.view.ball.map_or(pitch.world([0.0, tmf_modes::football::feel::KICKOFF_HEIGHT, 0.0]), |b| b.at);
        Some((pitch, glam::Vec3::from_array(ball)))
    }

    /// The race camera of `seat`, before the player looks around: on walls and under a roof it goes along with the car.
    pub fn follow_car(&mut self, seat: usize, cam: &mut Camera, car: &CarState, dt: f32) {
        let film = self.faces.iter().find_map(|(_, f)| f.film());
        if let (Some(f), Some(c)) = (film, self.chases.get_mut(seat)) {
            f.follow(c, cam, car, dt);
        }
    }

    /// After it: the camera stays within the walls, and shows what everybody should see.
    pub fn film(&self, cam: &mut Camera, now: Instant) {
        if let Some(f) = self.faces.iter().find_map(|(_, f)| f.film()) {
            f.show(cam, now);
        }
    }

    /// Before [`Modes::frame`]: the ticks of the simulation of `seat` that the picture is between, and how far.
    pub fn set_ticks(&mut self, seat: usize, before: u64, now: u64, alpha: f32) {
        self.faces.iter_mut().for_each(|(_, f)| f.ticks(seat, [before, now], alpha));
    }

    /// The same for a recorded race.
    pub fn set_slot(&mut self, run: &tmf_modes::run::Run, slot: u32) {
        self.faces.iter_mut().for_each(|(_, f)| f.replay(&self.course, run, self.first, slot));
    }

    /// Takes the state of the rules and adds the shapes to every view. `cars`: each player's car as shown; `alpha`: how far the
    /// frame is between the last two ticks.
    pub fn frame(&mut self, now: Instant, alpha: f32, cars: &[&CarState], views: &mut [Vec<DynamicObject>]) {
        self.seats = views.len();
        let (mut view, events) = self.hub.look();
        // The own simulation knows its tank first.
        for (k, c) in view.cars.iter_mut().enumerate().skip(self.first).take(self.seats).filter(|(_, c)| c.play.tank.is_some()) {
            let Some((b, tank)) = self.hub.buttons(k).and_then(|b| Some((b, b.tank()?))) else { continue };
            (c.play.tank, c.play.boosting) = (Some(tank), tank > 0 && b.stick().boost);
        }
        if let Some(on) = self.shown {
            let bits = if on { !0 } else { 0 };
            (view.on, view.lifts) = (bits, bits);
            view.cars.iter_mut().for_each(|c| c.closed = !bits);
            view.plates.iter_mut().chain(&mut view.joins).for_each(|p| *p = on);
        }
        let was = std::mem::replace(&mut self.view, view);
        if let Some(t) = &mut self.trial {
            t.look(&self.view, cars);
        }
        let time = now.duration_since(self.began).as_secs_f32();
        let m = Moment { now, time, view: &self.view, was: &was, alpha, flight: self.hub.shot_alpha(alpha), cars, first: self.first, seats: self.seats, columns: &self.columns };
        self.faces.iter_mut().for_each(|(_, f)| f.look(&m, &events, &mut self.out));
        for e in &events {
            if self.log {
                println!("Game mode: {e:?}");
            }
            self.faces.iter_mut().for_each(|(_, f)| f.event(e, &m, &mut self.out));
        }
        self.ended = self.view.over.map(|_| self.ended.unwrap_or(now));
        self.faces.iter_mut().for_each(|(_, f)| f.draw(&m, views, &mut self.out));
        self.puffs.clear();
        let some = || self.faces.iter().filter_map(|(_, f)| f.puffs()).filter(|p| !p.is_empty());
        if some().nth(1).is_some() {
            some().for_each(|p| self.puffs.add(p));
        }
    }

    /// Fire, smoke and sparks of the last [`Modes::frame`]; `None` if no mode has any.
    pub fn puffs(&self) -> Option<&Puffs> {
        let one = || self.faces.iter().filter_map(|(_, f)| f.puffs()).find(|p| !p.is_empty());
        Some(&self.puffs).filter(|p| !p.is_empty()).or_else(one)
    }

    /// Where the views of the players lie across the screen, for the side their warnings come from.
    pub fn set_columns(&mut self, rects: impl Iterator<Item = [u32; 4]>, width: u32) {
        for (c, r) in self.columns.iter_mut().zip(rects) {
            *c = (2 * r[0] + r[2]) as f32 / width.max(1) as f32 - 1.0;
        }
    }

    /// A recorded race jumps to another place.
    pub fn forget(&mut self) {
        self.view = View::default();
        self.faces.iter_mut().for_each(|(_, f)| f.forget());
    }

    /// What is to be heard since the last call.
    pub fn noises(&mut self) -> impl Iterator<Item = Noise> {
        std::mem::take(&mut self.out.noises).into_iter()
    }

    /// The table of a match that is over. `name`: `None` leaves a player out.
    pub fn sheet(&self, area: Area, tr: impl Fn(&str) -> String, own: impl Fn(usize) -> bool, name: impl Fn(usize) -> Option<String>) -> Option<Sheet> {
        self.view.over?;
        self.sheet_of(&self.view, area, tr, own, name)
    }

    /// Of a match that ended while its state is gone already.
    pub fn sheet_of(&self, view: &View, area: Area, tr: impl Fn(&str) -> String, own: impl Fn(usize) -> bool, name: impl Fn(usize) -> Option<String>) -> Option<Sheet> {
        let b = self.faces.iter().find_map(|(_, f)| f.board(view, &tr))?;
        let rows = b.rows.into_iter().filter_map(|(k, code, cells)| Some((format!("{code}{}", name(k)?), own(k), cells))).collect();
        Sheet::plain(b.heads, rows, area)
    }

    /// Cards under the player's: what the modes have to say, and the item in hand. `key`: [`label`] of the player.
    pub fn hud(&self, k: usize, v: &mut RaceHudValues, now: Instant, tr: impl Fn(&str) -> String, key: impl Fn(Job) -> String) {
        let mut card = |name: String, score: String| v.positions.push(PositionCard { name, score, active: false, medal: None, icon: None });
        if now < self.began + MODES_NOTE
            && let Some(names) = experiment::choice_title(&self.switched_on)
        {
            // Nobody chose such a mode, the track has it: with nothing else the player's add-on is no news.
            let alone = if let [one] = self.switched_on[..] { registry::find(one).and_then(|m| m.alone) } else { None };
            card(alone.map_or_else(|| names.split(" + ").map(&tr).collect::<Vec<_>>().join(" + "), &tr), String::new());
        }
        let car = self.view.cars.get(k).copied().unwrap_or_default();
        let note = self.out.notes.get(k).copied().flatten().filter(|(_, t)| now < *t + NOTE).map(|(n, _)| (n, String::new()));
        if let Some((text, number)) = note.or_else(|| self.faces.iter().find_map(|(_, f)| f.status(&car))) {
            card(tr(text), number);
        }
        (v.item, v.football, v.life) = (None, None, None);
        let h = Hud { player: k, now, began: self.began, view: &self.view, tr: &tr, key: &key };
        self.faces.iter().for_each(|(_, f)| f.hud(&h, v));
    }

    #[cfg(test)]
    fn face<T: Face>(&mut self) -> &mut T {
        self.faces.iter_mut().find_map(|(_, f)| (&mut **f as &mut dyn std::any::Any).downcast_mut()).expect("a face of this kind")
    }
}

#[cfg(feature = "fv")]
pub mod service;

#[cfg(all(test, feature = "fv"))]
mod rides;
#[cfg(all(test, feature = "fv"))]
mod shots;
#[cfg(all(test, feature = "fv"))]
mod kickabout;
#[cfg(all(test, feature = "fv"))]
mod air;
#[cfg(all(test, feature = "fv"))]
mod portal_tracks;
#[cfg(all(test, feature = "fv"))]
mod machine_shots;
#[cfg(all(test, feature = "fv"))]
mod readme_shots;
#[cfg(all(test, feature = "fv"))]
mod bar_shots;
#[cfg(all(test, feature = "fv"))]
mod arena;
#[cfg(all(test, feature = "fv"))]
mod yard;
#[cfg(all(test, feature = "fv"))]
mod doorways;

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use glam::{Mat4, Quat, Vec3};
    use tmf_audio::kart::KartSound;
    use tmf_modes::fields::{Fields, TrackBlock};
    use tmf_modes::items::{Item, Walls};
    use tmf_modes::{Effect, Event, PlayerTick};
    use tmf_scene::{CameraPose, CarMotion, Input, InputAction, RaceCamera, RenderLayer, SimResult, SimSnapshot};

    use super::car::CAMERA_BACK;
    use super::firewater::paint;
    use super::items::{Items, danger};
    use super::keys::printed;
    use super::rules::MAX_WAIT;
    use super::*;
    use crate::mesh_gen;

    /// A car that rolls along +Z; a checkpoint every 100 m, a finish at `finish`.
    pub(super) struct Fake {
        gas: bool,
        tick: u64,
        car: CarState,
        finish: f32,
        moved: Arc<Mutex<Vec<(u64, CarMotion)>>>,
    }

    impl Fake {
        pub(in crate::modes) fn new(lane: f32, speed: f32, finish: f32) -> (Box<dyn Simulation>, Arc<Mutex<Vec<(u64, CarMotion)>>>) {
            let moved = Arc::new(Mutex::new(Vec::new()));
            let car = CarState { position: [lane, 10.0, 0.0], rotation: [0.0, 0.0, 0.0, 1.0], linear_velocity: [0.0, 0.0, speed], wheel_contact: [true; 4], ..Default::default() };
            (Box::new(Fake { gas: false, tick: 0, car, finish, moved: moved.clone() }), moved)
        }
    }

    impl Simulation for Fake {
        fn render_scene(&self) -> SimResult<RenderScene> {
            Ok(RenderScene::default())
        }
        fn mode(&self) -> Mode {
            Mode::Live
        }
        fn step(&mut self, ticks: u32) -> SimResult<SimSnapshot> {
            for _ in 0..ticks {
                self.tick += 1;
                self.car.linear_velocity[2] += if self.gas { 1.0 } else { 0.0 };
                self.car.position[2] += self.car.linear_velocity[2] * 0.01;
                let turn = Quat::from_scaled_axis(Vec3::from_array(self.car.angular_velocity) * 0.01);
                self.car.rotation = (turn * Quat::from_array(self.car.rotation)).normalize().to_array();
            }
            self.snapshot()
        }
        fn snapshot(&self) -> SimResult<SimSnapshot> {
            let done = self.car.position[2] >= self.finish;
            Ok(SimSnapshot {
                tick: self.tick,
                race_time_ms: self.tick * 10,
                car: self.car,
                checkpoints_collected: (self.car.position[2] / 100.0) as u32,
                race_completed: done,
                finish_time_ms: done.then_some((self.finish / self.car.linear_velocity[2] * 1000.0) as u32),
                ..Default::default()
            })
        }
        fn push_input(&mut self, i: Input) -> SimResult<()> {
            if let Input::Switch { action: InputAction::Accelerate, pressed } = i {
                self.gas = pressed;
            }
            Ok(())
        }
        /// Behind the car the way it points.
        fn race_camera(&self, _: RaceCamera) -> Option<CameraPose> {
            let q = Quat::from_array(self.car.rotation);
            let position = (Vec3::from_array(self.car.position) + q * Vec3::new(0.0, 2.0, -5.0)).to_array();
            Some(CameraPose { position, rotation: self.car.rotation, forward: (q * Vec3::Z).to_array(), up: [0.0, 1.0, 0.0], ..Default::default() })
        }
        fn restart(&mut self) -> SimResult<SimSnapshot> {
            self.tick = 0;
            self.car.position[2] = 0.0;
            self.snapshot()
        }
        fn motion(&self) -> Option<CarMotion> {
            Some(CarMotion { position: self.car.position, rotation: self.car.rotation, velocity: self.car.linear_velocity, angular_velocity: self.car.angular_velocity })
        }
        fn set_motion(&mut self, m: &CarMotion) -> SimResult<()> {
            self.car.position = m.position;
            self.car.linear_velocity = m.velocity;
            self.car.angular_velocity = m.angular_velocity;
            self.moved.lock().unwrap().push((self.tick, *m));
            Ok(())
        }
    }

    /// Two cars, each on its own thread and at its own pace; both press the item button all the time.
    fn race(pause: impl Fn(usize, u32) + Send + Copy + 'static) -> Vec<Vec<(u64, CarMotion)>> {
        let hub = Hub::new(Game::new(2, 3).with_items(Vec::new(), None));
        let (threads, logs): (Vec<_>, Vec<_>) = (0..2)
            .map(|k| {
                let (sim, moved) = Fake::new(k as f32, 50.0 + 10.0 * k as f32, 1e9);
                let (hub, mut sim) = (hub.clone(), ModeSim::new(sim, hub.clone(), Arc::default(), k, k));
                let run = move || {
                    for i in 0..1500u32 {
                        if i % 40 == 0 {
                            hub.press(k);
                        }
                        pause(k, i);
                        sim.step(1).unwrap();
                    }
                    sim
                };
                (std::thread::spawn(run), moved)
            })
            .unzip();
        // Kept until both are through: a simulation that ends counts as a player who left.
        let _sims: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
        logs.iter().map(|l| l.lock().unwrap().clone()).collect()
    }

    #[test]
    fn threads_do_not_change_the_race() {
        let calm = race(|_, _| {});
        assert!(calm.iter().any(|l| !l.is_empty()), "the items act on the cars");
        let jumpy = race(|k, i| {
            if i % (97 + 14 * k as u32) == 0 {
                std::thread::sleep(Duration::from_millis(3));
            }
        });
        assert_eq!(calm, jumpy);
    }

    #[test]
    fn a_simulation_that_ends_does_not_block_the_other() {
        let hub = Hub::new(Game::new(2, 1).with_items(Vec::new(), None));
        let mut a = ModeSim::new(Fake::new(0.0, 50.0, 20.0).0, hub.clone(), Arc::default(), 0, 0);
        let b = ModeSim::new(Fake::new(1.0, 50.0, 20.0).0, hub.clone(), Arc::default(), 1, 1);
        drop(b);
        let t = Instant::now();
        for _ in 0..100 {
            a.step(1).unwrap();
        }
        assert!(t.elapsed() < MAX_WAIT, "no tick waited");
        assert!(hub.lock().view().over.is_some(), "and the race ends without it");
        a.restart().unwrap();
        assert!(hub.lock().view().over.is_none());
    }

    #[test]
    fn a_silent_simulation_costs_one_wait() {
        let hub = Hub::new(Game::new(2, 1).with_items(Vec::new(), None));
        let mut a = ModeSim::new(Fake::new(0.0, 50.0, 1e9).0, hub.clone(), Arc::default(), 0, 0);
        let _b = ModeSim::new(Fake::new(1.0, 50.0, 1e9).0, hub, Arc::default(), 1, 1);
        let t = Instant::now();
        for _ in 0..200 {
            a.step(1).unwrap();
        }
        let waited = t.elapsed();
        assert!(waited >= MAX_WAIT && waited < 5 * MAX_WAIT, "{waited:?}");
    }

    #[test]
    fn a_spin_out_takes_the_gas_and_holds_the_cameras() {
        let hub = Hub::new(Game::new(1, 1).with_items(Vec::new(), None));
        let mut s = ModeSim::new(Fake::new(0.0, 60.0, 1e9).0, hub, Arc::default(), 0, 0);
        s.push_input(Input::Switch { action: InputAction::Accelerate, pressed: true }).unwrap();
        s.step(1).unwrap();
        s.drive.start(Effect::SpinOut { lift: true, left: true });
        let behind = |s: &ModeSim| {
            let p = Vec3::from_array(s.race_camera(RaceCamera::Close).unwrap().position) - Vec3::from_array(s.car.position);
            p.distance(Vec3::new(0.0, 2.0, -5.0))
        };
        let (mut ticks, mut turned) = (0, false);
        while { s.step(1).unwrap(); s.locked } {
            turned |= (Quat::from_array(s.car.rotation) * Vec3::Z).z < -0.9;
            assert!(behind(&s) < 1e-3, "the camera does not follow the car's turn");
            ticks += 1;
        }
        assert!(turned);
        assert_eq!(ticks, tmf_modes::drive::spin_ticks(true));
        let v = s.car.linear_velocity[2];
        assert!(v < 3.0, "it stood: {v}");
        s.step(CAMERA_BACK + 10).unwrap();
        assert!(s.car.linear_velocity[2] > v + 40.0, "gas again");
        assert!(s.held.is_none());
        s.drive.start(Effect::SpinOut { lift: true, left: true });
        s.step(5).unwrap();
        s.restart().unwrap();
        assert!(!s.locked && s.held.is_none());
    }

    #[test]
    fn the_gates_follow_the_rules_until_a_restart() {
        let course = Course::parse("opentmf-mode 1\ngate 0 9 500 0 16 4 1").unwrap();
        let hub = Hub::new(Game::new(2, 1).with_coop(&course.objects));
        let gates = Arc::new(Blocks::new(vec![Block { center: [0.0, 10.5, 500.0], forward: [0.0, 0.0, 1.0], up: [0.0, 1.0, 0.0], half: [8.0, 2.5, 0.5] }], 2));
        let mut sims: Vec<_> = (0..2).map(|k| ModeSim::new(Fake::new(3.0 * k as f32, 20.0, 1e9).0, hub.clone(), gates.clone(), k, k)).collect();
        for _ in 0..10 {
            for s in &mut sims {
                s.step(1).unwrap();
            }
        }
        assert_eq!([gates.solid(0), gates.solid(1)], [1, 1]);
        sims[0].restart().unwrap();
        assert_eq!([gates.solid(0), gates.solid(1)], [0, 1], "until the rules speak again");
    }

    #[test]
    fn what_comes_at_a_car_is_seen_on_its_side() {
        let see = |s: &[_]| danger(s, Vec3::ZERO, Quat::IDENTITY, &mut None);
        let (_, side, near) = see(&[(Item::Tracer, [-30.0, 0.0, -41.0], [-29.7, 0.0, -40.5])]).unwrap();
        assert!(side > 0.5 && (0.5..0.7).contains(&near), "from the right rear: {side} {near}");
        assert!(see(&[(Item::Tracer, [0.0, 0.0, 3.0], [0.0, 0.0, 4.0])]).is_none(), "moves away");
        assert!(see(&[(Item::Tracer, [0.0, 0.0, -300.0], [0.0, 0.0, -299.0])]).is_none(), "far away");
        let two = [(Item::Tracer, [0.0, 0.0, -90.0], [0.0, 0.0, -89.0]), (Item::Comet, [0.0, 0.0, -20.0], [0.0, 0.0, -19.0])];
        assert_eq!(see(&two).unwrap().0, Item::Comet, "the nearest one");
    }

    #[test]
    fn a_warning_lasts_through_a_loop() {
        // Straight at the car, once round a loop 12 m in radius, and on to the car.
        let way = |s: f32| match s {
            s if s < 60.0 => Vec3::new(0.0, 0.0, s - 110.0),
            s if s < 60.0 + 24.0 * std::f32::consts::PI => {
                let a = (s - 60.0) / 12.0;
                Vec3::new(0.0, 12.0 - 12.0 * a.cos(), -50.0 + 12.0 * a.sin())
            }
            s => Vec3::new(0.0, 0.0, -50.0 + s - 60.0 - 24.0 * std::f32::consts::PI),
        };
        for (item, held) in [(Item::Tracer, true), (Item::Dart, false)] {
            let mut stalk = None;
            let seen = (1..180).map(|i| danger(&[(item, way(i as f32 - 1.0).to_array(), way(i as f32).to_array())], Vec3::ZERO, Quat::IDENTITY, &mut stalk).is_some());
            assert_eq!(seen.filter(|s| !s).count() == 0, held, "{item:?}");
        }
        // One that goes for somebody else is let go once it is far enough past.
        let mut stalk = None;
        let past = (-60..100).map(|z| danger(&[(Item::Comet, [2.0, 0.0, z as f32 - 1.0], [2.0, 0.0, z as f32])], Vec3::ZERO, Quat::IDENTITY, &mut stalk).is_some());
        assert_eq!(past.filter(|s| *s).count(), 60 + 32);
    }

    #[cfg(feature = "fv")]
    pub(super) fn fake() -> Box<dyn Simulation> {
        Fake::new(0.0, 50.0, 1e9).0
    }

    /// Shows what it was given.
    pub(super) struct Still(pub(super) Mutex<View>);

    impl Rules for Still {
        fn exchange(&self, _: usize, _: PlayerTick, _: &mut Vec<Effect>) {}
        fn restart(&self, _: usize) {}
        fn close(&self, _: usize) {}
        fn set_left(&self, _: usize, _: bool) {}
        fn look(&self) -> (View, Vec<Event>) {
            (self.0.lock().unwrap().clone(), Vec::new())
        }
    }

    fn players(n: usize) -> (Modes, Arc<Still>) {
        let hub = Arc::new(Still(Mutex::new(View { cars: vec![Default::default(); n], ..Default::default() })));
        (Modes::new(vec![(&items::MODE, Box::new(Items::new(None, n)))], hub.clone(), 0, n, &Arc::default(), false), hub)
    }

    #[test]
    fn the_beeps_get_faster_and_each_player_has_their_own() {
        let (mut m, hub) = players(4);
        m.set_columns(crate::split::cells(4, crate::split::Layout::SideBySide, (1600, 900)).into_iter(), 1600);
        let cars: Vec<CarState> = (0..4).map(|k| CarState { position: [1000.0 * k as f32, 0.0, 0.0], rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() }).collect();
        let start = Instant::now();
        let mut heard: Vec<(usize, f32, Noise)> = Vec::new();
        // Something comes at the second player from 110 m, later also at the fourth, both at 40 m/s.
        for i in 0..400 {
            let t = i as f32 * 0.01;
            let mut v = hub.0.lock().unwrap();
            v.shots = [(1000.0, 110.0 - 40.0 * t, Item::Tracer), (3000.0, 150.0 - 40.0 * t, Item::Comet)].into_iter().filter(|s| s.1 > 2.0).map(|(x, z, i)| (i, [x, 0.0, -z - 0.4], [x, 0.0, -z])).collect();
            drop(v);
            m.frame(start + Duration::from_millis(10 * i), 1.0, &cars.iter().collect::<Vec<_>>(), &mut vec![Vec::new(); 4]);
            heard.extend(m.noises().map(|n| (n.seat.unwrap(), t, n)));
        }
        for (seat, end, sound) in [(1, 2.7, KartSound::Warn), (3, 3.7, KartSound::WarnFirst)] {
            let own: Vec<_> = heard.iter().filter(|h| h.0 == seat).collect();
            let gaps: Vec<f32> = own.windows(2).map(|w| w[1].1 - w[0].1).collect();
            assert!(gaps.len() > 8 && gaps.windows(2).all(|g| g[1] <= g[0] + 0.011), "ever faster: {gaps:?}");
            assert!(gaps[0] > 0.35 && *gaps.last().unwrap() < 0.16, "{gaps:?}");
            assert!((own.last().unwrap().1 - end).abs() < 0.2, "silent when it is over");
            // Both sit on the right side of the screen.
            assert!(own.iter().all(|h| h.2.sound == sound && h.2.pan > 0.5));
        }
        assert!(heard.iter().all(|h| h.0 == 1 || h.0 == 3), "the others hear nothing of their own");
        let pitch = |seat: usize| heard.iter().find(|h| h.0 == seat).unwrap().2.pitch;
        assert!((pitch(1) - pitch(3)).abs() > 0.1, "to be told apart: {} {}", pitch(1), pitch(3));
    }

    /// A recorded race has no events, only the picture.
    #[test]
    fn a_blow_and_a_blast_show_without_an_event() {
        let (mut m, hub) = players(2);
        let cars = [CarState { rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() }; 2];
        let start = Instant::now();
        let mut step = |i: u64, change: &dyn Fn(&mut View)| {
            change(&mut hub.0.lock().unwrap());
            m.frame(start + Duration::from_millis(i), 1.0, &[&cars[0], &cars[1]], &mut [Vec::new()]);
            (m.face::<Items>().knocks.clone(), m.face::<Items>().blasts.len(), m.noises().map(|n| n.sound).collect::<Vec<_>>())
        };
        assert_eq!(step(0, &|v| v.shots = vec![(Item::Bomb, [0.0; 3], [0.0, 0.0, 50.0])]), (vec![], 0, vec![]));
        let (knocks, blasts, sounds) = step(10, &|v| {
            v.shots.clear();
            v.cars[1].spinning = true;
        });
        assert_eq!((knocks[0].0, knocks.len(), blasts), (1, 1, 1));
        assert_eq!(sounds, [KartSound::Boom, KartSound::Hit]);
        assert_eq!(step(500, &|_| ()).2, [], "said once");
        assert_eq!(step(3000, &|v| v.cars[1].spinning = false), (vec![], 0, vec![]), "and over");
        step(3010, &|v| v.shots = vec![(Item::Bomb, [0.0; 3], [0.0, 0.0, 50.0])]);
        m.forget();
        hub.0.lock().unwrap().shots.clear();
        m.frame(start + Duration::from_millis(3020), 1.0, &[&cars[0], &cars[1]], &mut [Vec::new()]);
        assert!(m.face::<Items>().blasts.is_empty(), "a jump in a replay is no explosion");
    }

    #[test]
    fn a_new_start_with_a_bomb_on_its_way_is_no_explosion() {
        let hub = Hub::new(Game::new(1, 1).with_items(Vec::new(), None));
        let mut m = Modes::new(vec![(&items::MODE, Box::new(Items::new(None, 1)))], hub.clone(), 0, 1, &Arc::default(), false);
        let car = CarState { rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() };
        let start = Instant::now();
        // As if the last picture still had it.
        m.view.shots = vec![(Item::Bomb, [0.0; 3], [0.0, 0.0, 50.0])];
        hub.lock().restart(0);
        m.frame(start, 1.0, &[&car], &mut [Vec::new()]);
        assert_eq!((m.face::<Items>().blasts.len(), m.noises().count()), (0, 0));
        // Without a new start it goes off.
        m.view.shots = vec![(Item::Bomb, [0.0; 3], [0.0, 0.0, 50.0])];
        m.frame(start, 1.0, &[&car], &mut [Vec::new()]);
        assert_eq!((m.face::<Items>().blasts.len(), m.noises().count()), (1, 1));
    }

    /// Through the mode as it is registered: whatever wraps its face has to pass the question on.
    #[test]
    fn a_shut_gate_of_the_machines_hides_the_wall_behind_it() {
        let text = "opentmf-mode 2\ngate 0 0 50 0 16 8 1 slide";
        // A line this version does not know yet leaves the track out.
        let more = ["", "\ncube 300 0 300 0 20 60 3"].map(|l| Course::parse(&format!("{text}{l}")));
        assert!(more[0].is_ok());
        for course in more.into_iter().flatten() {
            let (gates, scene, modes) = (Arc::default(), RenderScene::default(), [registry::find("machines").unwrap()]);
            let mut start = Start {
                place: Place::Here,
                modes: &modes,
                course: &course,
                options: &Default::default(),
                players: 1,
                triggers: &[],
                gates_work: true,
                gates: &gates,
                beside: vec![Vec::new()],
                game: Some(Game::new(1, 1)),
                track: None,
                scene: Scene::Loaded(&scene),
            };
            let faces = begin(&mut start);
            let hub = Hub::new(start.game.take().unwrap());
            let modes = Modes::new(faces, hub, 0, 1, &Arc::new(course.clone()), true);
            let (car, wall) = (Vec3::new(0.0, 1.5, 0.0), Vec3::new(0.0, 3.0, 100.0));
            assert!(modes.hides(0, car, wall), "the gate is between them");
            assert!(!modes.hides(0, car, car.lerp(wall, 0.4)), "nothing is before it");
        }
    }

    #[test]
    fn faces_give_the_share_of_the_way() {
        let f = Faces::of(&RenderScene {
            meshes: vec![mesh_gen::plane()],
            instances: vec![tmf_scene::Instance {
                mesh: 0,
                material: 0,
                transform: Mat4::from_scale_rotation_translation(Vec3::new(40.0, 1.0, 40.0), Quat::IDENTITY, Vec3::Y * 9.0).to_cols_array_2d(),
                layer: RenderLayer::World,
                visible: true,
                lod_level: 0,
                lod_far_distance: 0.0,
            }],
            ..Default::default()
        });
        let (share, n) = f.face([1.0, 11.0, 2.0], [1.0, 7.0, 2.0]).unwrap();
        assert!((share - 0.5).abs() < 1e-4 && n[1] > 0.99, "{share} {n:?}");
        assert_eq!(f.face([1.0, 11.0, 2.0], [1.0, 9.5, 2.0]), None);
        assert_eq!(f.face([1.0, 11.0, 2.0], [1.0, 11.0, 2.0]), None, "no way at all");
    }

    #[test]
    fn fields_are_painted_on_the_road_only() {
        let block = |cell: [u8; 3]| TrackBlock { name: "StadiumRoadMain".into(), cell, dir: 0, flags: 3 };
        let mut fields = Fields::from_blocks("Stadium", &[block([2, 1, 2]), block([9, 1, 9])]);
        assert_eq!(fields.len(), 2);
        // A road 24 m wide in the first block, nothing in the second.
        let scene = RenderScene {
            meshes: vec![mesh_gen::plane()],
            instances: vec![tmf_scene::Instance {
                mesh: 0,
                material: 0,
                transform: Mat4::from_scale_rotation_translation(Vec3::new(24.0, 1.0, 32.0), Quat::IDENTITY, Vec3::new(80.0, 9.5, 80.0)).to_cols_array_2d(),
                layer: RenderLayer::World,
                visible: true,
                lod_level: 0,
                lod_far_distance: 0.0,
            }],
            ..Default::default()
        };
        let marks = paint(&mut fields, &scene);
        assert_eq!(fields.tiles().map(|t| t.cell).collect::<Vec<_>>(), [[2, 1, 2]], "an invisible field does not count");
        let m = &marks[fields.tiles().next().unwrap().field];
        for (mesh, corners) in [(&m.fire, 3), (&m.water, 4)] {
            assert_eq!(mesh.vertices.len(), 8 * 3 * corners, "three of four columns lie on the road");
            assert!(mesh.vertices.iter().all(|v| (v.position[1] - 9.54).abs() < 1e-3 && (v.position[0] - 80.0).abs() < 12.0));
        }
    }

    #[test]
    fn every_keyboard_player_has_free_keys_for_the_modes() {
        let map = KeyMap::new(crate::input::Layout::WithExtras);
        assert_eq!([Job::Item, Job::Jump].map(|j| keys::keys(j, Device::Keyboard, &map)), [[KeyCode::KeyQ], [KeyCode::KeyE]]);
        let mut seen = Vec::new();
        for (d, job) in [Device::Wasd, Device::Arrows].into_iter().flat_map(|d| [(d, Job::Item), (d, Job::Jump)]) {
            let keys = keys::keys(job, d, &map);
            assert!(!keys.is_empty());
            for key in keys {
                assert!(!crate::split::half_key(&[Device::Wasd, Device::Arrows], key, &map), "{key:?} already drives");
                assert!(!printed(key).is_empty() && printed(key) != "Slash", "{key:?}");
                assert!(!seen.contains(&key), "{key:?} has two jobs");
                seen.push(key);
            }
        }
        assert_eq!(printed(KeyCode::Numpad1), "Num 1");
    }

    #[test]
    fn a_key_with_another_job_does_not_jump() {
        let mut c = tmf_ui::settings::Controls::default();
        c.assign("Horn", tmf_ui::settings::BindDevice::Keyboard, "KeyE");
        c.assign("Brake", tmf_ui::settings::BindDevice::Keyboard, "KeyQ");
        let map = KeyMap::with_settings(crate::input::Layout::WithExtras, &c);
        let [item, jump] = [Job::Item, Job::Jump].map(|j| keys::keys(j, Device::Keyboard, &map));
        assert!(item.len() == 1 && jump.len() == 1 && item != jump, "{item:?} {jump:?}");
        assert!(![KeyCode::KeyE, KeyCode::KeyQ].contains(&item[0]) && jump[0] != KeyCode::KeyE);
    }

    /// A stroke between two keys would look like a third one, and one of them is the stroke itself.
    #[test]
    fn two_keys_for_one_thing_stand_apart_in_words() {
        let tr = |t: &str| match t {
            "|Keys|or" => "oder".to_string(),
            "|Keys|Space" => "Leertaste".to_string(),
            t => t.to_string(),
        };
        let (map, pad) = (KeyMap::new(crate::input::Layout::WithExtras), Pad::without_devices());
        assert_eq!(keys::caps("Num 1 / /", &tr), ["Num 1", "/"]);
        assert_eq!(keys::in_words("Num 1 / /", &tr), "Num 1 oder /");
        assert_eq!(keys::in_words(&keys::label(Job::Jump, Some(Device::Wasd), &map, &pad), &tr), "Leertaste");
        assert!(keys::in_words("", &tr).is_empty());
    }

    /// Nothing for a race without added modes: the loading picture stays as it is.
    #[test]
    fn the_loading_picture_only_gets_keys_the_game_does_not_know() {
        let (map, pad) = (KeyMap::new(crate::input::Layout::WithExtras), Pad::without_devices());
        assert!(keys_to_show(&[], &map, &pad).is_empty());
        assert!(keys_to_show(&[Device::Keyboard, Device::Pad(0)], &map, &pad).is_empty());
        let two = keys_to_show(&[Device::Wasd, Device::Arrows], &map, &pad);
        assert_eq!(two, [("DRIVE", "W A S D".to_string()), ("DRIVE", "|Keys|Arrow keys".to_string())]);
    }
}
