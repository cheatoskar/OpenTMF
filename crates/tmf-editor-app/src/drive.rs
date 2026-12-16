//! Test drive: the map's live ForeverValidator simulation, stepped in real time, keyboard input
//! as in tmf-client (arrows/WASD), the game's "behind" race camera.

use std::time::Instant;

use glam::{Quat, Vec3};
use tmf_render::{Camera, CarHandle, DynamicObject};
use tmf_scene::{CameraPose, Input, InputAction, RaceCamera, SimSnapshot, Simulation, TICK_MS, WheelState};
use winit::keyboard::KeyCode;

/// tmf-client's camera 1 ("Behind") is `RaceCamera::Close` in tmf-scene's older naming.
const BEHIND: RaceCamera = RaceCamera::Close;
/// Most ticks computed per frame; a stall slows the race down instead of jumping.
const MAX_TICKS_PER_FRAME: u64 = 25;

pub struct Drive {
    sim: Box<dyn Simulation>,
    started: Instant,
    ticks: u64,
    snap: SimSnapshot,
    pose: Option<CameraPose>,
    wheels: Option<[WheelState; 4]>,
    best: Option<u32>,
    /// Set while the race menu is open: the clock stands still.
    paused_at: Option<Instant>,
}

fn action(code: KeyCode) -> Option<InputAction> {
    Some(match code {
        KeyCode::ArrowUp | KeyCode::KeyW => InputAction::Accelerate,
        KeyCode::ArrowDown | KeyCode::KeyS => InputAction::Brake,
        KeyCode::ArrowLeft | KeyCode::KeyA => InputAction::SteerLeft,
        KeyCode::ArrowRight | KeyCode::KeyD => InputAction::SteerRight,
        KeyCode::Enter | KeyCode::NumpadEnter => InputAction::Respawn,
        _ => return None,
    })
}

impl Drive {
    pub fn new(mut sim: Box<dyn Simulation>) -> Result<Drive, String> {
        let snap = sim.restart().map_err(|e| e.to_string())?;
        let pose = sim.race_camera(BEHIND);
        let wheels = sim.wheel_states();
        Ok(Drive { sim, started: Instant::now(), ticks: 0, snap, pose, wheels, best: None, paused_at: None })
    }

    pub fn key(&mut self, code: KeyCode, pressed: bool, repeat: bool) {
        if repeat {
            return;
        }
        if code == KeyCode::Backspace && pressed {
            self.restart();
            return;
        }
        if let Some(a) = action(code) {
            let _ = self.sim.push_input(Input::Switch { action: a, pressed });
        }
    }

    pub fn restart(&mut self) {
        if let Ok(s) = self.sim.restart() {
            self.snap = s;
            self.ticks = 0;
            self.started = Instant::now();
            self.paused_at = None;
            self.after_step();
        }
    }

    pub fn push(&mut self, input: Input) -> Result<(), String> {
        self.sim.push_input(input).map_err(|e| e.to_string())
    }

    fn after_step(&mut self) {
        self.pose = self.sim.race_camera(BEHIND);
        self.wheels = self.sim.wheel_states();
        if let Some(f) = self.snap.finish_time_ms {
            self.best = Some(self.best.map_or(f, |b| b.min(f)));
        }
    }

    pub fn step(&mut self, ticks: u32) -> Result<(), String> {
        self.snap = self.sim.step(ticks).map_err(|e| e.to_string())?;
        self.ticks += u64::from(ticks);
        self.after_step();
        Ok(())
    }

    pub fn pause(&mut self) {
        self.paused_at.get_or_insert_with(Instant::now);
    }

    pub fn resume(&mut self) {
        if let Some(at) = self.paused_at.take() {
            self.started += at.elapsed();
        }
    }

    pub fn paused(&self) -> bool {
        self.paused_at.is_some()
    }

    pub fn advance_realtime(&mut self) {
        if self.paused_at.is_some() {
            return;
        }
        let due = self.started.elapsed().as_millis() as u64 / u64::from(TICK_MS);
        let n = due.saturating_sub(self.ticks).min(MAX_TICKS_PER_FRAME);
        if n > 0 && self.step(n as u32).is_err() {
            self.ticks = due;
        }
        if due > self.ticks + MAX_TICKS_PER_FRAME {
            // Behind real time: let the clock slip instead of catching up in a burst.
            self.started += std::time::Duration::from_millis((due - self.ticks) * u64::from(TICK_MS));
        }
    }

    pub fn snapshot(&self) -> &SimSnapshot {
        &self.snap
    }

    pub fn hud(&self, track: &str, medals: Option<[i32; 4]>) -> crate::racehud::DriveHud {
        let s = &self.snap;
        crate::racehud::DriveHud {
            time_ms: u32::try_from(s.race_time_ms).unwrap_or(u32::MAX),
            checkpoints: s.checkpoints_collected,
            speed_kmh: s.car.signed_speed.abs() * 3.6,
            finish_ms: s.finish_time_ms,
            track: track.to_string(),
            medals,
        }
    }

    pub fn camera(&self, aspect: f32) -> Camera {
        let (pos, fwd, up, fov) = match &self.pose {
            Some(p) => (
                Vec3::from_array(p.position),
                Vec3::from_array(p.forward).normalize_or(Vec3::Z),
                Vec3::from_array(p.up).normalize_or(Vec3::Y),
                if p.fov_deg > 1.0 && p.fov_deg < 170.0 { p.fov_deg } else { 75.0 },
            ),
            None => {
                let rot = Quat::from_array(self.snap.car.rotation).normalize();
                let car = Vec3::from_array(self.snap.car.position);
                let f = rot * Vec3::Z;
                let eye = car - f * 7.0 + Vec3::Y * 2.4;
                (eye, (car + Vec3::Y - eye).normalize(), Vec3::Y, 75.0)
            }
        };
        Camera {
            view: glam::camera::rh::view::look_to_mat4(pos, fwd, up),
            proj: glam::camera::rh::proj::directx::perspective(fov.to_radians(), aspect, 0.2, 6000.0),
            position: pos,
        }
    }

    pub fn car_objects(&self, car: &CarHandle, out: &mut Vec<DynamicObject>) {
        car.objects(&self.snap.car, self.wheels, [1.0; 4], out);
    }

    /// Best finish time and the simulation (back at the start) for the next test drive.
    pub fn finish(mut self) -> (Option<u32>, Option<Box<dyn Simulation>>) {
        let sim = self.sim.restart().ok().map(|_| self.sim);
        (self.best, sim)
    }

    /// Scripted validation: full throttle, no steering, as fast as the CPU allows.
    pub fn full_throttle(&mut self, max_ms: u32) -> Result<Option<u32>, String> {
        self.push(Input::Switch { action: InputAction::Accelerate, pressed: true })?;
        let steps = max_ms / TICK_MS;
        for _ in 0..steps {
            self.step(1)?;
            if let Some(t) = self.snap.finish_time_ms {
                return Ok(Some(t));
            }
        }
        Ok(None)
    }
}
