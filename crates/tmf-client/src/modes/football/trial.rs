//! Test hook `TMF_TRIAL_DRIVER=1`: in automated runs a simple driver plays car football at every seat of this computer, so
//! that they get goals, points and the end of a match. It drives, fetches pads and has thrust, but does not fly.

use std::time::{Duration, Instant};

use glam::{Quat, Vec3};
use tmf_modes::View;
use tmf_modes::football::Pitch;
use tmf_scene::{CarMotion, CarState};

use crate::input::Controls;

pub struct Trial {
    pitch: Pitch,
    drivers: Vec<Driver>,
}

#[derive(Default)]
struct Driver {
    /// On the last way to the ball.
    run: bool,
    keys: Controls,
    boost: bool,
    /// Since when it does not get on.
    stuck: Option<Instant>,
}

/// Two that meet head on push each other for good unless one backs off.
const PATIENCE: Duration = Duration::from_millis(1200);
const BACK: Duration = Duration::from_millis(1500);

impl Trial {
    pub fn wanted(pitch: Option<Pitch>) -> Option<Trial> {
        Some(Trial { pitch: pitch.filter(|_| std::env::var_os("TMF_TRIAL_DRIVER").is_some())?, drivers: Vec::new() })
    }

    pub fn look(&mut self, v: &View, cars: &[&CarState]) {
        self.drivers.resize_with(cars.len(), Driver::default);
        let Some(ball) = v.ball else { return };
        for (k, (d, car)) in self.drivers.iter_mut().zip(cars).enumerate() {
            let m = CarMotion { position: car.position, rotation: car.rotation, velocity: car.linear_velocity, angular_velocity: car.angular_velocity };
            let Some(own) = v.cars.get(k).and_then(|c| c.team) else { continue };
            let end = if own == 0 { 0.5 } else { -0.5 };
            let goal = Vec3::from_array(self.pitch.world([0.0, 0.0, end * self.pitch.length]));
            let tank = v.cars.get(k).and_then(|c| c.play.tank).unwrap_or(0);
            let (steer, gas, brake, thrust) = self::steer(&m, Vec3::from_array(ball.at), goal, &self.pitch, &mut d.run, tank, ball.pads);
            (d.keys, d.boost) = (Controls { gas, brake, steer: Some(steer), ..Controls::default() }, thrust);
            let now = Instant::now();
            let slow = Vec3::from_array(car.linear_velocity).length() < 2.0;
            let since = *d.stuck.get_or_insert(now);
            if now < since + PATIENCE {
                d.stuck = d.stuck.filter(|_| slow);
            } else if now < since + PATIENCE + BACK {
                (d.keys, d.boost) = (Controls { brake: true, steer: Some(if k % 2 == 0 { 1.0 } else { 0.3 }), ..Controls::default() }, false);
            } else {
                d.stuck = None;
            }
        }
    }

    pub fn keys(&self, k: usize) -> Option<(Controls, bool)> {
        self.drivers.get(k).map(|d| (d.keys, d.boost))
    }
}

/// Drives to a place behind the ball, seen from the goal of the others, and from there through the ball with thrust. `run`: on
/// the last way. With little in the tank (percent) the nearest loaded pad comes first. Steering, gas, brake, thrust.
pub fn steer(m: &CarMotion, ball: Vec3, goal: Vec3, pitch: &Pitch, run: &mut bool, tank: u8, loaded: u32) -> (f32, bool, bool, bool) {
    let (at, q) = (Vec3::from_array(m.position), Quat::from_array(m.rotation));
    let to_goal = (goal - ball).with_y(0.0).normalize_or_zero();
    let mut behind = pitch.spot.local((ball - to_goal * 26.0).to_array());
    let room = 6.0 + pitch.bowl;
    behind[0] = behind[0].clamp(-0.5 * pitch.width + room, 0.5 * pitch.width - room);
    behind[2] = behind[2].clamp(-0.5 * pitch.length + room, 0.5 * pitch.length - room);
    let behind = Vec3::from_array(pitch.world(behind));
    let to_ball = (ball - at).with_y(0.0);
    if (behind - at).with_y(0.0).length() < 9.0 {
        *run = true;
    } else if to_ball.length() > 45.0 || to_ball.normalize_or_zero().dot(to_goal) < 0.2 {
        *run = false;
    }
    let pads = pitch.pads();
    let pads = pads.iter().enumerate().filter(|(i, _)| loaded >> i & 1 == 1).map(|(_, p)| Vec3::from_array(pitch.world([p.at[0], 0.0, p.at[1]])));
    let pad = pads.min_by(|a, b| a.distance(at).total_cmp(&b.distance(at))).filter(|p| !*run && tank < 30 && p.distance(at) < 45.0);
    let local = q.inverse() * (if *run { ball - to_goal * 1.5 } else { pad.unwrap_or(behind) } - at);
    let angle = local.x.atan2(local.z);
    let speed = Vec3::from_array(m.velocity).length();
    let most = if angle.abs() > 0.5 { 9.0 } else if *run { 40.0 } else { 22.0 };
    ((-angle * 2.0).clamp(-1.0, 1.0), speed < most, speed > most + 4.0, *run && angle.abs() < 0.15 && speed < 35.0)
}
