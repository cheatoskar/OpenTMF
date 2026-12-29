//! Nothing asks for game modes before a race.

use std::path::PathBuf;

use tmf_menu::interact::Key;
use tmf_mp::game::Clash;
use tmf_ui::addons::Addons;

use super::{Catalog, MenuFront, Request};
use crate::split::Device;

pub(crate) enum Purpose {
    Split,
    Solo(PathBuf),
    Server,
}

pub(crate) enum Picker {}

/// Asked only for a mode.
pub(crate) fn reason(_: Clash) -> &'static str {
    ""
}

/// Asked only when there are modes to choose from.
pub(super) fn field_text(_: &[&'static str], _: &dyn Fn(&str) -> String) -> String {
    String::new()
}

pub(super) fn mouse_note(_: &[Option<Device>], _: &Addons, _modes: &[&'static str], _: &dyn Fn(&str) -> String) -> Option<String> {
    None
}

impl MenuFront {
    pub(super) fn open_picker(&mut self, _: Purpose, _: &Catalog) -> bool {
        false
    }

    pub(super) fn picker_back(&mut self, _: &Catalog) {}

    pub(super) fn picker_control(&mut self, _base: &str, _: Option<usize>, _: &Catalog) -> Vec<Request> {
        Vec::new()
    }

    pub(super) fn picker_moved(&mut self, _: Key, _before: Option<&str>, _: &Catalog) {}
}
