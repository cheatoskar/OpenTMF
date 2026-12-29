//! A car under the rules of the modes: [`ModeSim`] wraps the simulation of each player and runs on its thread. Before every
//! tick it reports the car to the common rules and applies what they answer.

use std::sync::Arc;

use glam::{Quat, Vec3};
use tmf_collide::Blocks;
use tmf_modes::drive::Drive;
use tmf_modes::{Effect, PlayerTick};
use tmf_scene::{
    BodyTilt, CameraPose, CarModel, CarMotion, CarState, Input, InputAction, Mode, RaceCamera, RenderScene, RenderSceneExtras, SimResult, SimSnapshot,
    Simulation, WheelSlip, WheelState,
};

use super::portal::Rigid;
use super::portal::sim::moved_pose;
use super::rules::{Buttons, Rules};
use crate::sim_thread::RACE_CAMERAS;

/// What a mode computes beside one simulation, on its thread and in its ticks. Only for what the effects of the rules
/// (`tmf_modes::Effect`) cannot say.
pub trait Beside: Send {
    /// What the driver does.
    fn input(&mut self, _: &Input) {}
    /// Before the rules see the car: what they have to know of it beside its state.
    fn report(&mut self, _: &Buttons, _: &mut PlayerTick) {}
    /// An effect of the rules on this car.
    fn start(&mut self, _: &Effect) {}
    /// Of the gates in `bits` those that are solid as a whole.
    fn whole(&self, bits: u64) -> u64 {
        bits
    }
    /// Right before a tick.
    fn step(&mut self, _: &mut dyn Simulation, _: &Blocks, _: &CarState) {}
    /// After this tick.
    fn note(&mut self, _tick: u64) {}
    /// What it does to this car as the rules do, from the next tick on.
    fn effect(&mut self) -> Option<Effect> {
        None
    }
    fn respawned(&mut self) {}
    fn restart(&mut self, _: &Blocks) {}
}

/// A player's simulation under the rules of a mode.
pub(super) struct ModeSim {
    inner: Box<dyn Simulation>,
    hub: Arc<dyn Rules>,
    gates: Arc<Blocks>,
    /// What the modes compute beside it.
    beside: Vec<Box<dyn Beside>>,
    player: usize,
    /// Of this computer, for the gates.
    seat: usize,
    pub(super) car: CarState,
    respawns: u32,
    finish_ms: Option<u32>,
    /// Checkpoints and laps of the last snapshot, and both counted together.
    seen: (u32, u32),
    progress: u32,
    presses: u32,
    /// Where the run began: the respawn place before the first checkpoint.
    start: CarMotion,
    effects: Vec<Effect>,
    pub(super) drive: Drive,
    /// Gas and brake as the player holds them; while the car spins out they do not reach it.
    pressed: [bool; 2],
    pub(super) locked: bool,
    pub(super) held: Option<Held>,
    refused: bool,
}

const PEDALS: [InputAction; 2] = [InputAction::Accelerate, InputAction::Brake];

/// The race cameras where a spin-out began, as poses for a car at the origin that does not turn. They stay so until it is
/// over and then go back to their own: these follow the way the car points.
pub(super) struct Held {
    cams: [(RaceCamera, Option<CameraPose>); 3],
    /// Ticks since the driver has the car back.
    age: u32,
}

/// Ticks over which the cameras go back.
pub(super) const CAMERA_BACK: u32 = 40;

pub(super) fn motion_of(sim: &dyn Simulation, car: &CarState) -> CarMotion {
    sim.motion().unwrap_or(CarMotion { position: car.position, rotation: car.rotation, velocity: car.linear_velocity, angular_velocity: car.angular_velocity })
}

/// A car that stands on `spot`, or falls onto it from `above`.
pub fn standing(spot: &tmf_modes::objects::Spot, above: f32) -> CarMotion {
    let half = 0.5 * spot.heading.to_radians();
    CarMotion { position: [spot.ground[0], spot.ground[1] + above, spot.ground[2]], rotation: [0.0, half.sin(), 0.0, half.cos()], ..Default::default() }
}

impl ModeSim {
    pub fn new(inner: Box<dyn Simulation>, hub: Arc<dyn Rules>, gates: Arc<Blocks>, player: usize, seat: usize) -> ModeSim {
        // A simulation without a state fails again when its thread starts, and is reported there.
        let car = inner.snapshot().map(|s| s.car).unwrap_or_default();
        let start = motion_of(&*inner, &car);
        let presses = hub.presses(player);
        ModeSim { inner, hub, gates, beside: Vec::new(), player, seat, car, respawns: 0, finish_ms: None, seen: (0, 0), progress: 0, presses, start, effects: Vec::new(), drive: Drive::default(), pressed: [false; 2], locked: false, held: None, refused: false }
    }

    #[cfg(all(test, feature = "fv"))]
    pub(super) fn give(&mut self, e: &Effect) {
        self.beside.iter_mut().for_each(|b| b.start(e));
    }

    pub fn with(mut self, beside: Vec<Box<dyn Beside>>) -> ModeSim {
        self.beside = beside;
        self
    }

    fn state(&mut self) -> PlayerTick {
        let presses = self.hub.presses(self.player);
        let button = std::mem::replace(&mut self.presses, presses) != presses;
        let surface = self.inner.wheel_ground();
        let ground = std::array::from_fn(|i| {
            let id = surface.map_or(0, |s| s[i].0);
            (self.car.wheel_contact[i] && id != u16::MAX).then_some(id)
        });
        let mut p = PlayerTick { motion: motion_of(&*self.inner, &self.car), ground, progress: self.progress, respawns: self.respawns, finish_ms: self.finish_ms, button, burned: 0 };
        if let Some(b) = self.hub.buttons(self.player) {
            self.beside.iter_mut().for_each(|m| m.report(b, &mut p));
        }
        p
    }

    fn move_car(&mut self, m: &CarMotion) {
        if let Err(e) = self.inner.set_motion(m)
            && !std::mem::replace(&mut self.refused, true)
        {
            eprintln!("Game mode: the car of player {} cannot be moved: {e}", self.player + 1);
        }
    }

    /// Takes the pedals from the driver when the car spins out, and gives them back.
    fn hands(&mut self) -> SimResult<()> {
        let locked = self.drive.spinning();
        if locked == self.locked {
            return Ok(());
        }
        self.locked = locked;
        if locked {
            let home = Rigid { rot: Quat::IDENTITY, from: Vec3::from_array(self.car.position), to: Vec3::ZERO };
            self.held = Some(Held { cams: RACE_CAMERAS.map(|c| (c, self.race_camera(c).map(|p| moved_pose(&p, &home)))), age: 0 });
        }
        for (action, _) in PEDALS.into_iter().zip(self.pressed).filter(|(_, p)| *p) {
            self.inner.push_input(Input::Switch { action, pressed: !locked })?;
        }
        Ok(())
    }

    fn apply_effects(&mut self, steady: bool) -> SimResult<()> {
        let effects = std::mem::take(&mut self.effects);
        for e in &effects {
            self.drive.start(*e);
            self.beside.iter_mut().for_each(|b| b.start(e));
            if let Effect::Blocks(b) = e {
                // On this simulation's thread, right before its tick.
                self.gates.set(self.seat, self.beside.iter().fold(*b, |bits, m| m.whole(bits)));
            }
        }
        let place = effects.iter().rev().find_map(|e| if let Effect::Place { spot, above } = e { Some((*spot, *above)) } else { None });
        if let Some((spot, above)) = place {
            self.move_car(&standing(&spot, above));
        } else if effects.contains(&Effect::Respawn) {
            if self.progress == 0 {
                let start = self.start;
                self.move_car(&start);
            } else {
                for pressed in [true, false] {
                    self.inner.push_input(Input::Switch { action: InputAction::Respawn, pressed })?;
                }
            }
        } else if let Some(m) = self.drive.step(&motion_of(&*self.inner, &self.car), steady) {
            self.move_car(&m);
        }
        self.hands()?;
        self.effects = effects;
        self.effects.clear();
        Ok(())
    }

    fn observe(&mut self, s: &SimSnapshot) {
        let now = (s.checkpoints_collected, s.laps_completed);
        self.progress += now.0.saturating_sub(self.seen.0) + now.1.saturating_sub(self.seen.1);
        self.seen = now;
        self.car = s.car;
        if std::mem::replace(&mut self.respawns, s.respawn_count) != s.respawn_count {
            self.drive.stop();
            self.held = None;
            self.beside.iter_mut().for_each(|b| b.respawned());
        }
        if let Some(h) = self.held.as_mut().filter(|_| !self.locked) {
            h.age += 1;
            if h.age >= CAMERA_BACK {
                self.held = None;
            }
        }
        self.finish_ms = s.race_completed.then(|| s.finish_time_ms.unwrap_or(s.race_time_ms as u32));
    }
}

impl Drop for ModeSim {
    fn drop(&mut self) {
        self.hub.close(self.player);
    }
}

impl Simulation for ModeSim {
    fn step(&mut self, ticks: u32) -> SimResult<SimSnapshot> {
        let mut last = None;
        for _ in 0..ticks {
            let state = self.state();
            self.hub.exchange(self.player, state, &mut self.effects);
            self.effects.extend(self.beside.iter_mut().filter_map(|b| b.effect()).filter(|_| self.finish_ms.is_none()));
            self.apply_effects(state.steady())?;
            for b in &mut self.beside {
                b.step(&mut *self.inner, &self.gates, &self.car);
            }
            let s = self.inner.step(1)?;
            self.beside.iter_mut().for_each(|b| b.note(s.tick));
            self.observe(&s);
            last = Some(s);
        }
        last.map_or_else(|| self.inner.snapshot(), Ok)
    }

    fn restart(&mut self) -> SimResult<SimSnapshot> {
        self.drive.stop();
        self.hands()?;
        self.held = None;
        let s = self.inner.restart()?;
        (self.seen, self.progress) = ((0, 0), 0);
        self.observe(&s);
        self.presses = self.hub.presses(self.player);
        self.effects.clear();
        self.gates.set(self.seat, 0);
        self.beside.iter_mut().for_each(|b| b.restart(&self.gates));
        self.hub.restart(self.player);
        Ok(s)
    }

    fn render_scene(&self) -> SimResult<RenderScene> {
        self.inner.render_scene()
    }
    fn mode(&self) -> Mode {
        self.inner.mode()
    }
    fn snapshot(&self) -> SimResult<SimSnapshot> {
        self.inner.snapshot()
    }
    fn push_input(&mut self, input: Input) -> SimResult<()> {
        self.beside.iter_mut().for_each(|b| b.input(&input));
        if let Input::Switch { action, pressed } = input
            && let Some(i) = PEDALS.iter().position(|p| *p == action)
        {
            self.pressed[i] = pressed;
            if self.locked {
                return Ok(());
            }
        }
        self.inner.push_input(input)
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
        let own = self.inner.race_camera(which);
        let Some(h) = &self.held else { return own };
        let Some(kept) = h.cams.iter().find(|(w, _)| *w == which).and_then(|(_, p)| *p) else { return own };
        let kept = moved_pose(&kept, &Rigid { rot: Quat::IDENTITY, from: Vec3::ZERO, to: Vec3::from_array(self.car.position) });
        match own {
            Some(own) if h.age > 0 => {
                let t = h.age as f32 / CAMERA_BACK as f32;
                Some(crate::interp::lerp_camera(&kept, &own, t * t * (3.0 - 2.0 * t)))
            }
            _ => Some(kept),
        }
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
    /// A portal, which lies around this simulation: what is kept of a spin-out goes along.
    fn set_motion(&mut self, motion: &CarMotion) -> SimResult<()> {
        let before = motion_of(&*self.inner, &self.car);
        self.inner.set_motion(motion)?;
        self.drive.moved(before.rotation, motion.rotation);
        if let Some(h) = &mut self.held {
            let rot = (Quat::from_array(motion.rotation) * Quat::from_array(before.rotation).inverse()).normalize();
            for p in h.cams.iter_mut().filter_map(|(_, p)| p.as_mut()) {
                *p = moved_pose(p, &Rigid { rot, from: Vec3::ZERO, to: Vec3::ZERO });
            }
        }
        (self.car.position, self.car.rotation) = (motion.position, motion.rotation);
        Ok(())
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
    fn car_body(&self) -> Option<tmf_scene::CarBody> {
        self.inner.car_body()
    }
}
