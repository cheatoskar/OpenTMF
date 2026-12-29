//! Jumps and thrust of the own car, on the thread of its simulation (`tmf_modes::football::flight`).

use tmf_collide::Blocks;
use tmf_modes::football::flight::{Flight, Stick};
use tmf_modes::football::{Pitch, percent};
use tmf_modes::{Effect, PlayerTick};
use tmf_scene::{CarState, Input, InputAction, Simulation};

use super::super::car::Beside;
use super::super::rules::Buttons;

#[derive(Default)]
pub struct Wings {
    flight: Flight,
    pitch: Option<Pitch>,
    /// What the driving keys say.
    drives: Stick,
    sides: [bool; 2],
    analog: f32,
    now: Stick,
    refused: bool,
}

impl Wings {
    pub fn on(p: Pitch) -> Wings {
        Wings { pitch: Some(p), ..Wings::default() }
    }
}

impl Beside for Wings {
    fn input(&mut self, i: &Input) {
        match *i {
            Input::Steer(v) => self.analog = v,
            Input::Switch { action, pressed } => match action {
                InputAction::Accelerate => self.drives.gas = pressed,
                InputAction::Brake => self.drives.brake = pressed,
                InputAction::SteerLeft => self.sides[0] = pressed,
                InputAction::SteerRight => self.sides[1] = pressed,
                InputAction::Respawn => {}
            },
        }
        let keys = f32::from(u8::from(self.sides[1])) - f32::from(u8::from(self.sides[0]));
        self.drives.steer = if keys != 0.0 { keys } else { self.analog };
    }

    fn report(&mut self, b: &Buttons, p: &mut PlayerTick) {
        self.now = Stick { gas: self.drives.gas, brake: self.drives.brake, steer: self.drives.steer, ..b.stick() };
        p.burned = self.flight.burn(&self.now);
        b.report(percent(self.flight.tank()), p.burned);
    }

    fn start(&mut self, e: &Effect) {
        self.flight.start(e);
    }

    fn step(&mut self, sim: &mut dyn Simulation, _: &Blocks, car: &CarState) {
        let Some(m) = sim.motion() else { return };
        let wheels = car.wheel_contact.iter().filter(|c| **c).count();
        if let Some(m) = self.flight.step(&m, wheels, &self.now, self.pitch.as_ref())
            && let Err(e) = sim.set_motion(&m)
            && !std::mem::replace(&mut self.refused, true)
        {
            eprintln!("Game mode: the car cannot fly: {e}");
        }
    }

    fn restart(&mut self, _: &Blocks) {
        self.flight.stop();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gilrs::{Axis, Button};
    use glam::{Quat, Vec3};
    use tmf_modes::Game;
    use tmf_modes::football::feel;
    use tmf_modes::objects::Course;
    use tmf_ui::player_keys::{PlayerAction, Seat};
    use winit::keyboard::KeyCode;

    use super::super::super::car::ModeSim;
    use super::super::super::rules::{Hub, Rules};
    use super::super::super::tests::Fake;
    use super::super::super::Modes;
    use super::*;
    use crate::input::{InputDiff, KeyMap, KeyState, Layout, Pad, PadEv};
    use crate::net_sim::Online;
    use crate::split::{self, Device};

    /// What a player holds on a device: jump, then brake or the stick pulled back, and thrust.
    fn hold(d: Device, keys: &mut KeyState, pad: &mut Pad, modes: &Modes, seat: &[Device]) {
        if let Device::Pad(id) = d {
            pad.handle_device(id, PadEv::Pressed(Button::South));
            pad.handle_device(id, PadEv::Pressed(Button::East));
            pad.handle_device(id, PadEv::Axis(Axis::LeftStickY, -1.0));
            return;
        }
        let s = d.seat().unwrap();
        // Who has the whole keyboard drives with the keys of the profile.
        let key = |a| if (d, a) == (Device::Keyboard, PlayerAction::Brake) { KeyCode::ArrowDown } else { keys.map().player_keys(&s, a).next().expect("a key") };
        let all: Vec<KeyCode> = [PlayerAction::Jump, PlayerAction::Item, PlayerAction::Brake].map(key).into();
        for k in all {
            modes.key(k, seat, keys.map());
            keys.set(k, true);
        }
    }

    /// From the key or button to the car, at this computer, in split screen with keys of their own, and on a server.
    #[test]
    fn jump_brake_and_thrust_reach_the_car_from_every_device() {
        let mut c = tmf_ui::settings::Controls::default();
        for (seat, keys) in [(Seat::Left, ["KeyR", "KeyT", "KeyF"]), (Seat::Right, ["KeyU", "KeyI", "KeyJ"])] {
            for (a, k) in [PlayerAction::Jump, PlayerAction::Item, PlayerAction::Brake].into_iter().zip(keys) {
                c.set_player_inputs(&seat, a, vec![k.into()]);
            }
        }
        c.set_player_inputs(&Seat::Pads, PlayerAction::Jump, vec!["South".into()]);
        c.set_player_inputs(&Seat::Pads, PlayerAction::Item, vec!["East".into()]);
        let map = || KeyMap::with_settings(Layout::WithExtras, &c);
        for (devices, server) in [(vec![Device::Keyboard], false), (vec![Device::Pad(0)], false), (vec![Device::Keyboard], true), (vec![Device::Pad(0)], true), (vec![Device::Wasd, Device::Arrows], false), (vec![Device::Arrows, Device::Pad(1)], false)] {
            for (k, d) in devices.iter().enumerate() {
                let mut keys = KeyState::new(Layout::WithExtras);
                keys.set_map(map());
                let mut pad = Pad::new();
                pad.set_bindings(crate::input::PadBindings::from_settings(&c));
                let (rules, me): (Arc<dyn Rules>, usize) = if server { (Online::new(), 3) } else { (Hub::new(Game::new(devices.len(), 1)), k) };
                (0..devices.len()).filter(|o| !server && *o != k).for_each(|o| rules.close(o));
                let mut modes = Modes::new(vec![(&super::super::MODE, super::super::face(&Course::default()))], rules.clone(), if server { 3 } else { 0 }, devices.len(), &Arc::default(), false);
                modes.away = vec![None; devices.len()];
                let (sim, moved) = Fake::new(0.0, 0.0, 1e9);
                let mut wings = Wings::default();
                wings.start(&Effect::Fuel { ticks: feel::TANK, anew: true });
                let mut sim = ModeSim::new(sim, rules, Arc::default(), me, 0).with(vec![Box::new(wings)]);
                hold(*d, &mut keys, &mut pad, &modes, &devices);
                // As `App` does it for one player and for several.
                if devices.len() == 1 {
                    modes.solo_pad(&keys, &mut pad, false);
                } else {
                    modes.pads(&devices, &keys, &mut pad, false);
                }
                let mut out = Vec::new();
                InputDiff::default().diff(split::controls(*d, &keys, &mut pad, false), &mut out);
                out.into_iter().for_each(|i| sim.push_input(i).unwrap());
                (0..12).for_each(|_| drop(sim.step(1).unwrap()));
                let m = moved.lock().unwrap().last().expect("something happens").1;
                let nose = (Quat::from_array(m.rotation) * Vec3::Z).y;
                assert!(m.velocity[1] > feel::JUMP && m.velocity[2] > 3.0 && nose > 0.1, "{d:?} of {devices:?}, server {server}: {:?}, nose {nose}", m.velocity);
            }
        }
    }
}
