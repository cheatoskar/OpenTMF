//! TrackMania Forever has no additional game modes: none is ever on, whatever a track, a setting or a variable says.

use std::path::Path;

use tmf_modes::options::{Options, RaceModes};
use tmf_mp::game::Play;
use tmf_ui::addons::Addons;

pub fn begin_race<S: AsRef<str>>(_: &Addons, _: &[S], _: &RaceModes, _: Play) {}

pub fn of_track(_: Option<&Path>) -> (Vec<&'static str>, Vec<String>) {
    Default::default()
}

pub fn options() -> Options {
    Options::default()
}

pub fn choices(_: &Addons) -> Vec<&'static str> {
    Vec::new()
}

pub fn unlocks(_: &Addons, _mode: &str) -> bool {
    false
}

pub fn asks_alone(_: &Addons) -> bool {
    false
}

pub fn on(_: &str) -> bool {
    false
}

pub fn asked() -> Vec<&'static str> {
    Vec::new()
}

pub fn any() -> bool {
    false
}
