//! Playback of races with game modes. A replay of one is shown as the ordinary replay that it also is.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use glam::Vec3;
use tmf_modes::options::RaceModes;
use tmf_render::{CarHandle, DynamicObject};
use tmf_scene::Simulation;

use crate::interp::InterpolatedCar;
use crate::mod_tape::Pedals;
use crate::modes::{Modes, Shown};
use crate::modes::items::fx::Puffs;
use crate::modes::portal::sim::{Jumps, Shared};
use crate::modes::portal::view::Cuts;

enum Never {}

/// Who drives.
pub struct Run {
    pub players: Vec<()>,
    pub course: String,
}

pub struct Show {
    pub run: Run,
    pub modes: RaceModes,
    pub jumps: Jumps,
    never: Never,
}

pub fn begin(_: Option<&Path>) -> Option<Arc<Show>> {
    None
}

pub fn current(_: Option<&Path>) -> Option<Arc<Show>> {
    None
}

impl Show {
    pub fn raced(&self) -> usize {
        match self.never {}
    }

    pub fn follow(&self) -> usize {
        match self.never {}
    }

    pub fn follow_next(&self) -> bool {
        match self.never {}
    }

    pub fn end_ms(&self) -> u64 {
        match self.never {}
    }

    pub fn horns(&self) -> Vec<i64> {
        match self.never {}
    }

    pub fn pedals(&self, _slot: u64) -> Pedals {
        match self.never {}
    }
}

pub struct Played {
    pub show: Arc<Show>,
    pub modes: Option<(Modes, Arc<Shown>)>,
    pub cars: Vec<InterpolatedCar>,
    never: Never,
}

impl Played {
    pub fn new(show: Arc<Show>, _: Option<(Modes, Arc<Shown>)>, _: Shared) -> Played {
        match show.never {}
    }

    pub fn name(&self, _k: usize, _word: &str, _anonymous: bool) -> String {
        match self.never {}
    }

    pub fn spinning(&self) -> bool {
        match self.never {}
    }

    pub fn update(&mut self, _before: u64, _at: u64, _alpha: f32, _: &InterpolatedCar) {
        match self.never {}
    }

    pub fn draw_cars<'a>(&'a self, _: impl Fn(usize) -> Option<&'a CarHandle>, _tilt: bool, _: &mut Vec<DynamicObject>, _: &mut Cuts) -> std::iter::Empty<(usize, Vec3)> {
        match self.never {}
    }

    pub fn puffs(&self) -> Option<&Puffs> {
        match self.never {}
    }

    pub fn draw_modes(&mut self, _: Instant, _alpha: f32, _: &mut Vec<DynamicObject>) {
        match self.never {}
    }
}

pub fn simulation(track: Box<dyn Simulation>, _: Arc<Show>) -> Box<dyn Simulation> {
    track
}
