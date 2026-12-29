//! The view stays as the game has it: no driver's seat, no look around, no portals.

use std::time::Instant;

use glam::Mat4;
use tmf_menu::screens::Crosshair;
use tmf_modes::portals::Change;
use tmf_render::{DynamicObject, SceneRenderer};
use tmf_scene::{CameraPose, CarState, RenderScene, Simulation};
use winit::event::{DeviceEvent, WindowEvent};
use winit::keyboard::KeyCode;

use crate::App;
use crate::camera::Camera;
use crate::input::Pad;
use crate::interp::InterpolatedCar;
use crate::modes::portal::sim::{Jumps, Shared};
use crate::modes::portal::view::{Cuts, Door, PortalFrame};
use crate::sim_thread::SimView;
use crate::split::{Device, Match};

pub fn seat_on() -> bool {
    false
}

pub fn mouse_player(_: &[Device]) -> Option<usize> {
    None
}

#[derive(Default)]
pub struct Sight {
    pub input: (),
}

impl Sight {
    pub fn refreshed(&mut self, _: &mut SimView, _: &mut Camera) -> bool {
        false
    }

    pub fn jumps(&self) -> Jumps {
        Jumps
    }

    pub fn seat_pose(&mut self, _: &CarState, _: Mat4, _spinning: bool, _dt: f32) -> Option<CameraPose> {
        None
    }

    pub fn seated(&self, _: &Camera) -> bool {
        false
    }

    pub fn turn(&mut self, _: &mut Camera, _car: glam::Vec3, _dt: f32, _run: u64) {}
}

#[derive(Default)]
pub struct Sicht {
    pub me: Sight,
    /// The mouse turns the view.
    pub captured: bool,
    /// Always empty.
    pub past: Vec<Door>,
}

impl Sicht {
    pub fn track_portals(&mut self, _: &[String]) {}

    pub fn online(&mut self, _me: u8) {}

    pub fn clear_placed(&mut self) {}

    pub fn take_placed(&mut self) -> Vec<Change> {
        Vec::new()
    }

    pub fn received(&mut self, _: Change) {}

    pub fn crosshair(&self, _k: usize) -> Option<Crosshair> {
        None
    }

    pub fn shared(&self) -> Shared {
        Shared
    }

    pub fn begin(&mut self, _env: &'static str, _: &RenderScene, sim: Box<dyn Simulation>) -> Box<dyn Simulation> {
        sim
    }

    pub fn watch(&mut self, _env: &'static str, _: Jumps) {}

    pub fn player(&self, sim: Box<dyn Simulation>, _k: usize) -> (Box<dyn Simulation>, Sight) {
        (sim, Sight::default())
    }

    pub fn turn_main(&mut self, _: &mut Pad, _: Option<&Match>, _: &mut Camera, _car: [f32; 3], _dt: f32, _run: u64) {}

    pub fn input(&self, _: &mut Pad, _: Option<Device>, _has_mouse: bool) {}

    pub fn end_frame(&mut self) {}

    pub fn load_shapes(&mut self, _: &mut SceneRenderer) {}

    pub fn guns(&self, _: &[(&Camera, &CarState)], _viewer: usize, _: Instant, _: &mut Vec<DynamicObject>, _: &mut Cuts) {}

    pub fn recorded_guns<'a>(&self, _: impl Iterator<Item = &'a InterpolatedCar>, _skip: Option<usize>, _: &mut Vec<DynamicObject>, _: &mut Cuts) {}

    pub fn frame(&self, _shown: &[usize]) -> PortalFrame {
        PortalFrame
    }
}

impl App {
    pub(super) fn look_capture(&mut self, _menu: bool) {}

    pub(super) fn look_mouse(&mut self, _: &DeviceEvent) -> bool {
        false
    }

    pub(super) fn look_pointer(&mut self, _: &WindowEvent) -> bool {
        false
    }

    pub(super) fn portal_key(&mut self, _: KeyCode) {}

    pub(super) fn update_portals(&mut self) {}
}
