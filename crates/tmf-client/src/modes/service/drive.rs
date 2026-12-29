//! A drive by a plan, by the ways of a race: physics, start places, gates, the modes of the track, portals. The cars take
//! turns on one thread, a tick each: the rules answer a few ticks later (`tmf_modes::lockstep::DELAY`), so none of them waits.
//! The words of a plan and how it steers are those of the portal campaigns (`modes/portal_tracks.rs`).

use std::collections::HashSet;
use std::fmt::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use glam::{Mat4, Quat, Vec3};
use tmf_modes::View;
use tmf_modes::objects::{Course, Object};
use tmf_modes::options::{CoopOptions, Options, PortalOptions, RaceModes};
use tmf_mp::game::Play;
use tmf_scene::{Input, InputAction, Mode, RaceTrigger, RenderScene, SimSnapshot, Simulation};

use crate::modes::portal::run::{BEFORE, Deed, Run};
use crate::modes::portal::sim::Jumps;
use crate::modes::{self, Modes, Players, collision};
use crate::sicht::{Sicht, Sight};
use crate::sim_factory::{self, TrackRequest};
use crate::{course, experiment, packs, start_grid};

/// Ten minutes.
pub const MAX_TICKS: u32 = 60_000;
const MAX_STEPS: usize = 2000;
pub const MAX_CARS: usize = 4;
/// Lines of each part of a report.
const MAX_LINES: usize = 400;
/// Ticks a step may take that says nothing about it.
const PATIENCE: f32 = 20.0;
/// How far from a shut gate a car waits for it (m).
const AT_GATE: f32 = 25.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Verb {
    To { x: f32, z: f32, speed: f32, within: f32 },
    /// Until the car comes out of a portal.
    Through { x: f32, z: f32, speed: f32 },
    Wait(u32),
    Gas(bool),
    Brake(bool),
    Steer(f32),
    /// Until it stands.
    Stop,
    /// Until it is on its wheels for a moment.
    Land,
    Shoot(u8, Vec3),
    /// Shoots as soon as nothing is in the way.
    Aim(u8, Vec3),
    /// Words the drivers tell each other.
    Say,
    Await,
    /// Off the edge ahead until the car is that low, and back by the key.
    Fall(Option<f32>),
    Respawn,
    Item,
    /// All cars together from here on: a way that should not get to the next checkpoint.
    Try,
}

#[derive(Clone)]
struct Step {
    line: usize,
    text: String,
    /// The one of `say` and `await`.
    word: String,
    verb: Verb,
    /// Most ticks it may take.
    patience: u32,
}

fn number(w: Option<&&str>) -> Result<f32, String> {
    let w = w.ok_or("a number is missing")?;
    w.parse().ok().filter(|v: &f32| v.is_finite() && v.abs() < 1.0e5).ok_or_else(|| format!("`{w}` is no usable number"))
}

/// The steps of every car: `car 1` and `car 2` stand before theirs, nothing before those of a car alone. Every mistake
/// with its line.
fn read(plan: &str, cars: usize) -> Result<Vec<Vec<Step>>, String> {
    let (mut all, mut bad, mut whose, mut count, mut tries) = (vec![Vec::new(); cars], Vec::new(), 0, 0, 0);
    for (i, l) in plan.lines().enumerate() {
        let w: Vec<&str> = l.split('#').next().unwrap_or("").split_whitespace().collect();
        if w.is_empty() {
            continue;
        }
        let mut wrong = |e: String| bad.push(format!("line {} ({}): {e}", i + 1, w.join(" ")));
        if w[0] == "car" {
            match w.get(1).and_then(|n| n.parse::<usize>().ok()).filter(|n| (1..=cars).contains(n) && w.len() == 2) {
                Some(n) => whose = n - 1,
                None => wrong(format!("this drive has {cars} car(s)")),
            }
            continue;
        }
        match step(&w) {
            Ok((verb, patience)) => {
                count += 1;
                let step = Step { line: i + 1, text: w.join(" "), word: w.get(1).copied().unwrap_or("").into(), verb, patience };
                if verb == Verb::Try {
                    tries += 1;
                    if tries > 1 {
                        wrong("a plan has one `try`".into());
                    }
                    // What comes after it is a plan of its own.
                    whose = 0;
                    all.iter_mut().for_each(|p| p.push(step.clone()));
                } else {
                    all[whose].push(step);
                }
            }
            Err(e) => wrong(e),
        }
        if count > MAX_STEPS || bad.len() >= 20 {
            break;
        }
    }
    if count > MAX_STEPS {
        bad.push(format!("a plan has at most {MAX_STEPS} steps"));
    }
    if bad.is_empty() { Ok(all) } else { Err(format!("mistakes in the plan:\n{}", bad.join("\n"))) }
}

/// How many cars a plan is for.
pub fn cars_of(plan: &str) -> usize {
    let of = |l: &str| l.split('#').next()?.trim().strip_prefix("car ")?.trim().parse::<usize>().ok();
    plan.lines().filter_map(of).max().unwrap_or(1).clamp(1, MAX_CARS)
}

fn step(w: &[&str]) -> Result<(Verb, u32), String> {
    // What a word is followed by, options come after these.
    let own = match w[0] {
        "to" | "through" => 2,
        "wait" | "gas" | "brake" | "steer" | "say" | "await" => 1,
        "shoot" | "aim" => 4,
        "fall" => usize::from(w.get(1).is_some_and(|w| w.parse::<f32>().is_ok())),
        _ => 0,
    };
    let allowed: &[&str] = match w[0] {
        "to" => &["speed", "within", "for"],
        "through" => &["speed", "for"],
        "stop" | "land" | "fall" | "aim" | "await" => &["for"],
        _ => &[],
    };
    let mut set = [None; 3];
    for pair in w.get(own + 1..).unwrap_or_default().chunks(2) {
        let i = ["speed", "within", "for"].iter().position(|n| *n == pair[0] && allowed.contains(n)).ok_or_else(|| format!("`{}` is unknown here", pair[0]))?;
        set[i] = Some(number(pair.get(1)).ok().filter(|v| *v > 0.0).ok_or_else(|| format!("after `{}` comes a number above 0", pair[0]))?);
    }
    let [speed, within, patience] = set;
    let n = |i: usize| number(w.get(i));
    let slot = || ["1", "2"].iter().position(|s| w.get(1) == Some(s)).map(|s| s as u8).ok_or("the first word is 1 or 2, which of the two portals");
    let on = || match w.get(1) {
        Some(&"1") => Ok(true),
        Some(&"0") => Ok(false),
        _ => Err("0 or 1 is missing".to_string()),
    };
    let verb = match w[0] {
        "to" => Verb::To { x: n(1)?, z: n(2)?, speed: speed.unwrap_or(999.0), within: within.unwrap_or(4.0) },
        "through" => Verb::Through { x: n(1)?, z: n(2)?, speed: speed.unwrap_or(999.0) },
        "wait" => Verb::Wait((n(1)?.clamp(0.0, 600.0) * 100.0) as u32),
        "gas" => Verb::Gas(on()?),
        "brake" => Verb::Brake(on()?),
        "steer" => Verb::Steer(n(1)?),
        "stop" => Verb::Stop,
        "land" => Verb::Land,
        "shoot" => Verb::Shoot(slot()?, Vec3::new(n(2)?, n(3)?, n(4)?)),
        "aim" => Verb::Aim(slot()?, Vec3::new(n(2)?, n(3)?, n(4)?)),
        "say" | "await" if w.len() < 2 => return Err("a word is missing".into()),
        "say" => Verb::Say,
        "await" => Verb::Await,
        "fall" => Verb::Fall(if own == 1 { Some(n(1)?) } else { None }),
        "respawn" => Verb::Respawn,
        "item" => Verb::Item,
        "try" => Verb::Try,
        other => return Err(format!("`{other}` is unknown")),
    };
    let patience = match verb {
        Verb::Wait(t) => t,
        Verb::Try => MAX_TICKS,
        _ => (patience.unwrap_or(PATIENCE).min(600.0) * 100.0) as u32,
    };
    Ok((verb, patience))
}

/// How far a car is in the step of its plan.
#[derive(Clone, Copy, Debug, Default)]
struct Progress {
    part: u8,
    ticks: u32,
    /// Tick at which something ends, or ticks something lasts already.
    mark: u32,
    jumps: u64,
}

pub struct Car {
    pub sim: Box<dyn Simulation>,
    pub jumps: Jumps,
    pub now: SimSnapshot,
    plan: Vec<Step>,
    next: usize,
    progress: Progress,
    steer: f32,
    held: [bool; 2],
    /// The height of the last checkpoint, or of the start.
    back: f32,
    done: Vec<(u32, Deed)>,
    pub failed: Option<String>,
    /// Checkpoints when the word `try` was read.
    pub tried: Option<u32>,
    pub falls: u32,
    items: u32,
    trace: Vec<String>,
}

impl Car {
    pub fn at(&self) -> Vec3 {
        self.now.car.position.into()
    }

    fn velocity(&self) -> Vec3 {
        self.now.car.linear_velocity.into()
    }

    fn rotation(&self) -> Quat {
        Quat::from_array(self.now.car.rotation).normalize()
    }

    pub fn has_plan(&self) -> bool {
        !self.plan.is_empty()
    }

    pub fn is_done(&self) -> bool {
        self.failed.is_some() || self.now.finish_time_ms.is_some() || self.next >= self.plan.len()
    }

    /// One line about where it is and how it moves.
    fn state(&self) -> String {
        let (p, v, r) = (self.at(), self.velocity(), self.rotation());
        format!(
            "{:6.2} s  at {:.1} {:.1} {:.1}  speed {:.1} m/s, {:.1} up  nose {:.2} {:.2} {:.2}  roof up {:.2}  wheels down {}  checkpoints {}",
            self.now.race_time_ms as f32 / 1000.0, p.x, p.y, p.z, v.length(), v.y, (r * Vec3::Z).x, (r * Vec3::Z).y, (r * Vec3::Z).z, (r * Vec3::Y).y,
            self.now.car.wheel_contact.iter().filter(|w| **w).count(), self.now.checkpoints_collected,
        )
    }

    pub fn run(&self) -> String {
        Run(self.done.clone()).to_string()
    }

    pub fn trace(&self) -> String {
        self.trace.join("\n")
    }

    fn act(&mut self, tick: u32, deed: Deed) -> Result<(), String> {
        self.done.push((tick, deed));
        let input = match deed {
            Deed::Switch(action, pressed) => Input::Switch { action, pressed },
            Deed::Steer(v) => Input::Steer(v),
            Deed::Shot(..) => return Ok(()),
        };
        self.sim.push_input(input).map_err(|e| e.to_string())
    }

    fn hold(&mut self, tick: u32, i: usize, on: bool) -> Result<(), String> {
        if std::mem::replace(&mut self.held[i], on) == on { Ok(()) } else { self.act(tick, Deed::Switch([InputAction::Accelerate, InputAction::Brake][i], on)) }
    }

    fn turn(&mut self, tick: u32, v: f32) -> Result<(), String> {
        let v = (v.clamp(-1.0, 1.0) * 20.0).round() / 20.0;
        if std::mem::replace(&mut self.steer, v) == v { Ok(()) } else { self.act(tick, Deed::Steer(v)) }
    }

    /// Steers for a point on the ground plan and holds the speed. Whether it is there or has passed it.
    fn head_for(&mut self, tick: u32, x: f32, z: f32, speed: f32, within: f32) -> Result<bool, String> {
        let way = Vec3::new(x, 0.0, z) - self.at().with_y(0.0);
        let r = self.rotation();
        let (ahead, right) = ((r * Vec3::Z).with_y(0.0).normalize_or_zero(), (r * Vec3::NEG_X).with_y(0.0).normalize_or_zero());
        let (f, s) = (way.dot(ahead), way.dot(right));
        if way.length() < within || f < 0.0 && way.length() < 3.0 * within {
            return Ok(true);
        }
        self.turn(tick, s.atan2(f) * 2.5)?;
        let v = self.velocity().dot(r * Vec3::Z);
        self.hold(tick, 0, v < speed)?;
        self.hold(tick, 1, v > speed + 4.0)?;
        Ok(false)
    }
}

/// A race for a tool: up to two cars that drive by plans.
pub struct Race {
    pub cars: Vec<Car>,
    pub modes: Option<Modes>,
    pub sicht: Sicht,
    /// A race for a tool runs faster than the clock; see [`Race::moment`].
    pub began: Instant,
    /// Since the plans began.
    pub tick: u32,
    seen: View,
    said: HashSet<String>,
    /// Cars that wait at `try` for the others.
    ready: usize,
    /// What happened to the parts of the track.
    pub log: Vec<String>,
    /// A line of the course every so many ticks.
    every: u32,
}

fn note(all: &mut Vec<String>, line: impl FnOnce() -> String) {
    match all.len() {
        n if n < MAX_LINES => all.push(line()),
        MAX_LINES => all.push("... more is left out".into()),
        _ => {}
    }
}

/// Reads what the track asks for, as before the loading of a race.
pub fn begin(track: &Path, players: usize, reach: u16) -> Vec<String> {
    let (wanted, lines) = experiment::of_track(Some(track));
    // Gates that open for whoever fails too often would make the proof of a track worthless.
    let options = Options { portal: PortalOptions { distance: reach, own_only: false }, coop: CoopOptions { help_after: 0 }, ..Default::default() };
    let play = if players > 1 { Play::Race } else { Play::Alone };
    experiment::begin_race(&Default::default(), &wanted, &RaceModes { modes: Vec::new(), options }, play);
    lines
}

/// The simulations of the players and the scene, without what only a picture needs.
pub fn simulations(track: &Path, packs: &Path, players: usize) -> Result<(Vec<Box<dyn Simulation>>, RenderScene, Vec<RaceTrigger>), String> {
    let req = TrackRequest { path: Some(track.into()), mode: Some(Mode::Live), packs: Some(packs.into()), ..Default::default() };
    let sims: Vec<_> = (0..players.max(1)).map(|_| sim_factory::create(&req).map(|c| c.sim)).collect::<Result<_, _>>().map_err(|e| format!("the physics cannot load the track: {e}"))?;
    let scene = crate::session::scene_of(&*sims[0])?;
    let triggers = sims[0].render_scene_extras().ok().flatten().map(|e| e.triggers).unwrap_or_default();
    Ok((sims, scene, triggers))
}

impl Race {
    /// After [`begin`], as `App::begin_race` does it.
    pub fn new(track: &Path, portals: &[String], sims: Vec<Box<dyn Simulation>>, scene: &RenderScene, triggers: &[RaceTrigger], plan: &str, every: u32) -> Result<Race, String> {
        let plans = read(plan, sims.len())?;
        if sims.len() > 1 && collision::on() {
            // They would wait for each other at every tick.
            return Err("the cars of this track hit each other (`needs collision` or football); only one car can drive here by a plan".into());
        }
        let mut sims = sims.into_iter();
        let first = sims.next().ok_or("no car")?;
        let named: Vec<_> = course::current().objects.grid().collect();
        let (first, others) = start_grid::line_up(first, sims.collect(), scene, &named, None);
        let gates = modes::gates(others.len() + 1);
        let (first, others) = collision::join(first, others, &gates);
        let who = if others.is_empty() { Players::One } else { Players::Several };
        let (first, others, mut modes) = modes::attach(first, others, &gates, who, Some(track), scene, triggers, true);
        course::loaded(scene);
        let mut sicht = Sicht::default();
        sicht.track_portals(portals);
        let env = packs::track_environment(track).unwrap_or("Stadium");
        let first = sicht.begin(env, scene, first);
        let mut all = vec![(first, std::mem::take(&mut sicht.me))];
        all.extend(others.into_iter().enumerate().map(|(k, sim)| sicht.player(sim, k + 1)));
        if let Some(m) = &mut modes {
            m.set_portals(&sicht.shared());
        }
        let mut plans = plans.into_iter();
        let mut cars: Vec<Car> = all.into_iter().map(|(sim, sight): (_, Sight)| Car {
            sim,
            jumps: sight.jumps(),
            now: SimSnapshot::default(),
            plan: plans.next().unwrap_or_default(),
            next: 0,
            progress: Progress::default(),
            steer: 0.0,
            held: [false; 2],
            back: 0.0,
            done: Vec::new(),
            failed: None,
            tried: None,
            falls: 0,
            items: 0,
            trace: Vec::new(),
        }).collect();
        for _ in 0..BEFORE {
            for c in &mut cars {
                c.now = c.sim.step(1).map_err(|e| e.to_string())?;
            }
        }
        for c in &mut cars {
            c.back = c.at().y;
            c.trace.push(format!("start: {}", c.state()));
        }
        let seen = modes.as_ref().and_then(|m| m.rules().picture()).unwrap_or_default();
        Ok(Race { cars, modes, sicht, began: Instant::now(), tick: 0, seen, said: HashSet::new(), ready: 0, log: Vec::new(), every })
    }

    pub fn seat(track: &Path) -> Vec3 {
        crate::look::seat(packs::track_environment(track).unwrap_or("Stadium"))
    }

    /// Now, by the ticks.
    pub fn moment(&self) -> Instant {
        self.began + Duration::from_millis(10 * u64::from(self.tick))
    }

    pub fn is_over(&self) -> bool {
        self.tick >= MAX_TICKS || self.cars.iter().any(|c| c.failed.is_some()) || self.cars.iter().all(Car::is_done)
    }

    /// For one car after the other what its driver does, and a tick.
    pub fn step(&mut self, seat: Vec3) -> Result<(), String> {
        for k in 0..self.cars.len() {
            self.think(k, seat);
            let c = &mut self.cars[k];
            let (before, finished) = (c.now.checkpoints_collected, c.now.finish_time_ms);
            c.now = c.sim.step(1).map_err(|e| format!("the physics stopped: {e}"))?;
            if c.now.checkpoints_collected > before {
                c.back = c.at().y;
                let line = format!("checkpoint {} after {:.2} s", c.now.checkpoints_collected, c.now.race_time_ms as f32 / 1000.0);
                note(&mut c.trace, || line);
            }
            if let (None, Some(ms)) = (finished, c.now.finish_time_ms) {
                note(&mut c.trace, || format!("finish after {ms} ms"));
            }
            if self.every > 0 && (self.tick + 1).is_multiple_of(self.every) && c.now.finish_time_ms.is_none() && c.velocity().length() > 0.6 {
                let line = c.state();
                note(&mut c.trace, || line);
            }
        }
        self.tick += 1;
        self.watch();
        Ok(())
    }

    /// Notes what gates, lifts, channels and boxes did.
    fn watch(&mut self) {
        let Some(new) = self.modes.as_ref().and_then(|m| m.rules().picture()) else { return };
        if new == self.seen {
            return;
        }
        let (was, time) = (std::mem::replace(&mut self.seen, new), self.tick as f32 / 100.0);
        let (new, log) = (&self.seen, &mut self.log);
        let several = new.cars.len() > 1;
        let mut say = |t: String| note(log, || format!("{time:6.2} s  {t}"));
        for c in 0..64u32 {
            if (was.on ^ new.on) >> c & 1 != 0 {
                say(format!("channel {c} is {}", if new.on >> c & 1 != 0 { "on" } else { "off" }));
            }
            if (was.lifts ^ new.lifts) >> c & 1 != 0 {
                say(format!("lift {} is called {}", c + 1, if new.lifts >> c & 1 != 0 { "to its far end" } else { "back" }));
            }
        }
        for (k, (a, b)) in was.cars.iter().zip(&new.cars).enumerate() {
            let whose = if several { format!(" for car {}", k + 1) } else { String::new() };
            for g in 0..64u32 {
                if (a.closed ^ b.closed) >> g & 1 != 0 {
                    say(format!("gate {} {}{whose}", g + 1, if b.closed >> g & 1 != 0 { "shuts" } else { "opens" }));
                }
            }
            if let Some(i) = b.hand.filter(|i| a.hand != Some(*i)) {
                say(format!("car {} has the item {}", k + 1, i.word()));
            }
            if !a.spinning && b.spinning {
                say(format!("car {} is hit and spins", k + 1));
            }
        }
        if let (None, Some(ms)) = (was.team_ms, new.team_ms) {
            say(format!("the team is in after {ms} ms"));
        }
    }

    pub fn team_ms(&self) -> Option<u32> {
        self.seen.team_ms
    }

    fn think(&mut self, k: usize, seat: Vec3) {
        while !self.cars[k].is_done() {
            let c = &mut self.cars[k];
            let (verb, patience) = (c.plan[c.next].verb, c.plan[c.next].patience);
            let end = match self.follow(k, verb, seat) {
                Ok(true) => {
                    let c = &mut self.cars[k];
                    (c.next, c.progress) = (c.next + 1, Progress::default());
                    continue;
                }
                Ok(false) if self.cars[k].progress.ticks >= patience => "this takes too long".to_string(),
                Ok(false) => {
                    self.cars[k].progress.ticks += 1;
                    return;
                }
                Err(e) => e,
            };
            let why = self.reasons(k);
            let c = &mut self.cars[k];
            let s = &c.plan[c.next];
            c.failed = Some(format!("line {} ({}): {end}\n{}{why}", s.line, s.text, c.state()));
        }
    }

    /// `true`: this step is done and the next one begins in the same tick.
    fn follow(&mut self, k: usize, verb: Verb, seat: Vec3) -> Result<bool, String> {
        let tick = self.tick;
        let c = &mut self.cars[k];
        let begins = c.progress.part == 0;
        c.progress.part = c.progress.part.max(1);
        Ok(match verb {
            Verb::To { x, z, speed, within } => c.head_for(tick, x, z, speed, within)?,
            Verb::Through { x, z, speed } => {
                if begins {
                    c.progress.jumps = c.jumps.count();
                }
                c.head_for(tick, x, z, speed, 0.0)?;
                let out = c.jumps.count() > c.progress.jumps;
                if out {
                    c.turn(tick, 0.0)?;
                }
                out
            }
            Verb::Wait(ticks) => c.progress.ticks >= ticks,
            Verb::Gas(on) => c.hold(tick, 0, on).map(|()| true)?,
            Verb::Brake(on) => c.hold(tick, 1, on).map(|()| true)?,
            Verb::Steer(v) => c.turn(tick, v).map(|()| true)?,
            Verb::Stop => {
                if begins {
                    c.turn(tick, 0.0)?;
                    c.hold(tick, 0, false)?;
                }
                let v = c.velocity().dot(c.rotation() * Vec3::Z);
                c.hold(tick, 1, v > 0.5)?;
                let stands = c.velocity().length() < 0.5;
                if stands {
                    c.hold(tick, 1, false)?;
                }
                stands
            }
            Verb::Land => {
                c.progress.mark = if c.now.car.wheel_contact == [true; 4] { c.progress.mark + 1 } else { 0 };
                c.progress.mark > 10
            }
            Verb::Shoot(slot, at) => {
                self.shoot(k, slot, at, seat)?;
                true
            }
            Verb::Aim(slot, at) => {
                let eye = self.eye(k, seat);
                let clear = self.sicht.would_place(k, eye, at - eye).is_some_and(|s| s.portal.center.distance(at) < 8.0 && s.is_clear(|a, b| self.hides(k, a, b)));
                if clear {
                    self.shoot(k, slot, at, seat)?;
                }
                clear
            }
            Verb::Say => {
                let word = c.plan[c.next].word.clone();
                note(&mut c.trace, || format!("{:6.2} s  says {word}", tick as f32 / 100.0));
                self.said.insert(word);
                true
            }
            Verb::Await => {
                if begins {
                    c.turn(tick, 0.0)?;
                }
                self.said.contains(&c.plan[c.next].word)
            }
            Verb::Fall(low) => match c.progress.part {
                1 => {
                    if begins {
                        c.turn(tick, 0.0)?;
                        c.hold(tick, 0, true)?;
                    }
                    if c.at().y < low.unwrap_or((c.back - 15.0).max(5.0)) {
                        c.hold(tick, 0, false)?;
                        (c.progress.part, c.progress.mark) = (2, tick + 100);
                    }
                    false
                }
                2 if tick < c.progress.mark => false,
                // The height to come back to is that of now: a checkpoint in the fall counts.
                2 => c.press_respawn(tick, true)?,
                3 => c.press_respawn(tick, false)?,
                _ => {
                    let (off, speed) = ((c.at().y - c.back).abs(), c.velocity().length());
                    if off > 4.0 || speed > 5.0 {
                        return Err(format!("the respawn key does not bring it back to the last checkpoint: {off:.1} m off in height, {speed:.1} m/s"));
                    }
                    c.falls += 1;
                    true
                }
            },
            Verb::Respawn => match c.progress.part {
                1 => c.press_respawn(tick, true)?,
                3 => c.press_respawn(tick, false)?,
                _ => {
                    c.falls += 1;
                    true
                }
            },
            Verb::Item => {
                self.cars[k].items += 1;
                self.modes.as_ref().ok_or("this track has no items")?.rules().press(k);
                true
            }
            Verb::Try => {
                self.ready += usize::from(begins);
                let all = self.ready == self.cars.len();
                if all {
                    let c = &mut self.cars[k];
                    c.tried = Some(c.now.checkpoints_collected);
                }
                all
            }
        })
    }

    fn eye(&self, k: usize, seat: Vec3) -> Vec3 {
        crate::look::seat_pose(&self.cars[k].now.car, seat, Mat4::IDENTITY).position.into()
    }

    /// Whether a gate, a lift, a cube or a tower is between two points, where they are now and not where the last picture showed them.
    fn hides(&mut self, k: usize, from: Vec3, to: Vec3) -> bool {
        self.modes.as_mut().is_some_and(|m| {
            m.set_ticks(k, u64::MAX, u64::MAX, 0.0);
            m.hides(k, from, to)
        })
    }

    fn shoot(&mut self, k: usize, slot: u8, at: Vec3, seat: Vec3) -> Result<(), String> {
        let eye = self.eye(k, seat);
        let c = &self.cars[k];
        let dir = (at - eye).try_normalize().ok_or("it aims at the driver")?;
        if (c.rotation().inverse() * dir).y.asin().abs() > 1.2 {
            return Err("the driver cannot look that steeply".into());
        }
        let car = c.now.car.position;
        let hidden = self.sicht.would_place(k, eye, dir).is_some_and(|s| !s.is_clear(|a, b| self.hides(k, a, b)));
        let p = self.sicht.shoot(k, slot, [eye, dir], car, u64::from(self.tick) * 10, hidden).map_err(|e| format!("{e}, from the seat at {eye:.1} towards {at:.1}"))?;
        let c = &mut self.cars[k];
        c.done.push((self.tick, Deed::Shot(slot, dir)));
        let line = format!("{:6.2} s  portal {} at {:.1}, it faces {:.2}, {:.0} m away", self.tick as f32 / 100.0, slot + 1, p.center, p.normal, p.center.distance(c.at()));
        note(&mut c.trace, || line);
        Ok(())
    }

    /// What may have kept a car from going on, for whoever cannot see it.
    fn reasons(&self, k: usize) -> String {
        let c = &self.cars[k];
        let mut out = String::new();
        let shut = |i: usize| self.seen.cars.get(k).is_some_and(|v| v.closed >> i.min(63) & 1 != 0);
        let gates = course_gates(&course::current());
        let near = gates.iter().enumerate().map(|(i, g)| (i, g, g.0.distance(c.at()))).filter(|(i, _, far)| shut(*i) && *far < AT_GATE).min_by(|a, b| a.2.total_cmp(&b.2));
        if let Some((i, (at, what), far)) = near {
            let _ = write!(out, "\n  gate {} is shut {far:.0} m away, at {at:.1}: {what}", i + 1);
        }
        if (c.rotation() * Vec3::Y).y < 0.3 {
            out += "\n  the car lies on its side or roof";
        }
        let low = c.back - c.at().y;
        if low > 12.0 {
            let _ = write!(out, "\n  it is {low:.0} m below the last checkpoint: it has probably fallen off the track");
        }
        if c.velocity().length() < 0.5 && c.held[0] {
            out += "\n  it stands still at full throttle: something is in its way";
        }
        out
    }

    /// What the drive depended on that no recorded run knows.
    pub fn used_items(&self) -> bool {
        self.cars.iter().any(|c| c.items > 0)
    }
}

impl Car {
    /// Half of a press: the key goes down or up, and a tick passes.
    fn press_respawn(&mut self, tick: u32, down: bool) -> Result<bool, String> {
        self.act(tick, Deed::Switch(InputAction::Respawn, down))?;
        self.progress.part = if down { 3 } else { 4 };
        Ok(false)
    }
}

/// Place and line of every gate, by their bits.
fn course_gates(c: &Course) -> Vec<(Vec3, String)> {
    c.objects.iter().filter(|o| matches!(o, Object::Gate { .. })).map(|o| (o.spot().ground.into(), o.to_string())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mistakes_in_a_plan_are_told_with_their_lines() {
        let read = |plan: &str| super::read(plan, 1).map(|mut p| p.remove(0));
        let good = "to 1 2 speed 20 within 6 for 30\nthrough 3 4\nwait 1.5 # a while\n\ngas 1\nbrake 0\nsteer -1\nstop\nland\nshoot 2 1 2 3\nfall\nfall 12 for 30\nrespawn\nitem\ntry";
        let steps = read(good).unwrap();
        assert_eq!((steps.len(), steps[0].verb, steps[0].patience), (14, Verb::To { x: 1.0, z: 2.0, speed: 20.0, within: 6.0 }, 3000));
        assert_eq!((steps[2].patience, steps[10].verb, steps[11].verb), (150, Verb::Fall(Some(12.0)), Verb::Respawn));
        for bad in ["to 1", "to x 1", "to 1 2 speed", "to 1 2 speed fast", "to 1 2 speed 0", "to 1 2 3", "gas", "gas 2", "shoot 3 1 1 1", "shoot 1 1 1", "steer nan", "wait 1 for 3", "fly", "stop 1"] {
            let e = read(&format!("land\n{bad}")).err().unwrap_or_else(|| panic!("{bad}"));
            assert!(e.contains("line 2"), "{e}");
        }
        assert!(read(&"land\n".repeat(MAX_STEPS + 1)).is_err());
    }

    #[test]
    fn a_plan_for_two_has_a_part_for_each() {
        let plan = "car 1\nsay a\ncar 2 # the other one\nawait a for 60\naim 1 1 2 3\ntry\ngas 1\ncar 2\ngas 0";
        assert_eq!((cars_of(plan), cars_of("gas 1"), cars_of("car 99"), cars_of("car x")), (2, 1, MAX_CARS, 1));
        let parts = super::read(plan, 2).unwrap();
        let of = |k: usize| parts[k].iter().map(|s| (s.line, s.verb)).collect::<Vec<_>>();
        assert_eq!(of(0), [(2, Verb::Say), (6, Verb::Try), (7, Verb::Gas(true))]);
        assert_eq!(of(1), [(4, Verb::Await), (5, Verb::Aim(0, Vec3::new(1.0, 2.0, 3.0))), (6, Verb::Try), (9, Verb::Gas(false))]);
        assert_eq!((parts[1][0].word.as_str(), parts[1][0].patience), ("a", 6000));
        for bad in ["car 3", "car", "car 0", "say", "await", "try\ntry"] {
            assert!(super::read(bad, 2).is_err(), "{bad}");
        }
    }
}
