//! There are no tracks made of 3D models here.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use tmf_rules::match_rules::TrackInfo;
use tmf_render::TextureSource;

use crate::args::Args;
use crate::session::Loaded;
use crate::sim_factory::{Created, TrackRequest};

pub enum Choice {
    File(PathBuf),
}

pub fn choose(_: Choice) -> Option<PathBuf> {
    None
}

pub fn file_for(track: &Path) -> Option<PathBuf> {
    Some(track.into())
}

pub fn begin_load(_: Option<&Path>) {}

pub fn prepare(_: &mut Args) {}

pub fn track_info(_: &Path) -> Option<TrackInfo> {
    None
}

pub fn title() -> Option<(String, Option<String>)> {
    None
}

pub fn race_info() -> Option<TrackInfo> {
    None
}

pub fn set_laps(_: Option<&Path>, _: Option<u32>) -> bool {
    false
}

pub fn running() -> bool {
    false
}

pub fn create(_: &TrackRequest) -> Option<tmf_scene::SimResult<Created>> {
    None
}

pub fn detach(loaded: Loaded, track_path: Option<PathBuf>) -> (Loaded, Option<PathBuf>, Option<u32>) {
    (loaded, track_path, None)
}

pub fn wrap(inner: Arc<dyn TextureSource>, _: Option<&Path>) -> Arc<dyn TextureSource> {
    inner
}
