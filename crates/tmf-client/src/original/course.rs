//! What a track says about game modes is left unread, as in the game: it is an ordinary track.

use std::path::Path;
use std::sync::{Arc, LazyLock};

use tmf_modes::objects::Course;

pub fn watch(_: &str) -> Arc<Course> {
    current()
}

pub fn brings_modes(_: &Path) -> bool {
    false
}

pub fn asked(_: &Path) -> Vec<String> {
    Vec::new()
}

pub fn is_for_two(_: &Path) -> bool {
    false
}

pub fn shows_own_blocks(_: &tmf_scene::RenderScene) -> bool {
    false
}

pub fn loaded(_: &tmf_scene::RenderScene) {}

pub fn counts() -> bool {
    true
}

pub fn file_counts(_: &Path) -> bool {
    true
}

pub fn current() -> Arc<Course> {
    static NONE: LazyLock<Arc<Course>> = LazyLock::new(Arc::default);
    NONE.clone()
}
