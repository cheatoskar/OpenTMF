//! Cups in split screen are an addition of the program with mods.

use std::path::{Path, PathBuf};
use std::time::Instant;

use tmf_render::{CarHandle, SceneRenderer};

use crate::camera::Camera;
use crate::cup_table::Sheet;
use crate::split::{Match, Setup};

/// What comes after a race of a cup.
pub enum Step {}

#[derive(Default)]
pub struct SplitCup;

impl SplitCup {
    pub fn begin(&mut self, _: Option<&Setup>, _: Option<&Path>) {}

    pub fn grid(&self) -> Option<Vec<u8>> {
        None
    }

    pub fn plan(&mut self, _: Setup, _: Vec<PathBuf>, _each: bool) -> Option<(PathBuf, Setup)> {
        None
    }

    pub fn next(&mut self, _: PathBuf) -> Option<(PathBuf, Setup)> {
        None
    }

    pub fn again(&mut self) -> Option<(PathBuf, Setup)> {
        None
    }

    pub fn waiting(&self) -> bool {
        false
    }

    pub fn step(&mut self, _: Instant) -> Option<Step> {
        None
    }

    pub fn sheet(&self, _: &Setup, _word: &str, _total: String) -> Option<Sheet> {
        None
    }

    pub fn load_shapes(&mut self, _on: bool, _: &mut SceneRenderer) {}

    pub fn race(&mut self, _: &[(u8, Option<u32>)], _races: u32, _: Instant) {}

    pub fn show(&mut self, _: &mut Match, _: &mut Camera, _: glam::Vec3, _: Option<&CarHandle>, _: Instant) {}
}
