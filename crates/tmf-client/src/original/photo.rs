//! Photo mode belongs to the program with mods.

use std::time::Instant;

use winit::event::WindowEvent;

use crate::App;
use crate::gfx::{Gfx, SceneView, Screenshot};

#[derive(Default)]
pub struct Photo;

impl Photo {
    pub fn active(&self) -> bool {
        false
    }

    pub fn hides_hud(&self) -> bool {
        false
    }

    pub fn hides_cars(&self) -> bool {
        false
    }

    pub fn after_render(&mut self, _: &mut Gfx, _: &SceneView) -> Option<Screenshot> {
        None
    }

    pub fn project(&self, proj: glam::Mat4) -> glam::Mat4 {
        proj
    }

    pub fn observe(&mut self, _: &WindowEvent) {}
}

impl App {
    pub(crate) fn save_photo(&mut self, _: Screenshot) {}

    pub(crate) fn photo_frame(&mut self, _: Instant) {}

    pub(crate) fn photo_leave(&mut self) -> bool {
        false
    }

    pub(crate) fn photo_event(&mut self, _: &WindowEvent) -> bool {
        false
    }
}
