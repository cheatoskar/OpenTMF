//! Best times on 3D tracks, which there are none of.

use std::path::Path;

use tmf_scene::Simulation;

use crate::ghost::Ghost;

pub enum Keeper {}

pub fn watch(sim: Box<dyn Simulation>, _alone: bool, _: Option<&Path>) -> (Box<dyn Simulation>, Option<Keeper>) {
    (sim, None)
}

impl Keeper {
    pub fn best_ms(&self) -> Option<u32> {
        match *self {}
    }

    pub fn ghost(&self) -> Option<Ghost> {
        match *self {}
    }

    pub fn poll(&mut self) {
        match *self {}
    }

    pub fn renewed(&mut self) -> bool {
        match *self {}
    }
}
