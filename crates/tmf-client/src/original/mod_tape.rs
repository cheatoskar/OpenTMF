//! Recordings of races with game modes, which there are none of.

use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;

use tmf_scene::Simulation;

use crate::modes::portal::sim::Jumps;

#[derive(Clone, Copy, Debug, Default)]
pub struct Pedals {
    pub gas: bool,
    pub brake: bool,
}

pub enum Tape {}

impl Tape {
    pub fn begin_new(&self) {
        match *self {}
    }

    pub fn close(self: &Arc<Self>) {
        match **self {}
    }

    pub fn save(self: &Arc<Self>, _: PathBuf, _name: &str) -> JoinHandle<()> {
        match **self {}
    }
}

pub fn wrap(tape: &Arc<Tape>, _k: usize, _: Box<dyn Simulation>, _: Jumps) -> Box<dyn Simulation> {
    match **tape {}
}
