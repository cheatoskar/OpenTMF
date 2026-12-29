//! A race with game modes is no opponent.

#[cfg(feature = "fv")]
use std::path::Path;

use glam::{Quat, Vec3};

use crate::modes::portal::view::Door;

pub fn fits<'a, S: AsRef<str>>(_ran: impl IntoIterator<Item = &'a str>, _asked: &[S]) -> bool {
    false
}

pub fn time<S: AsRef<str>>(r: &tmf_library::ReplayEntry, _asked: &[S]) -> Option<u32> {
    r.time_ms
}

enum Never {}

pub struct Past {
    pub splits: Vec<u32>,
    pub finish_ms: Option<u32>,
    never: Never,
}

impl Past {
    pub fn pose_at(&self, _race_ms: f64) -> Option<(Vec3, Quat)> {
        match self.never {}
    }

    pub fn doors_at(&self, _race_ms: f64) -> Vec<Door> {
        match self.never {}
    }
}

#[cfg(feature = "fv")]
pub fn load(_: &tmf_replay::ReplayFile, _: &Path, _: &[&str]) -> Result<Past, String> {
    Err("a run with game modes is no opponent".into())
}
