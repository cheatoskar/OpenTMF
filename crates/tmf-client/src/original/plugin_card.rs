//! No card of the main page leads to plugins.

use tmf_menu::screens::Screen;

/// No control is called so.
pub const ID: &str = "-";

pub fn enabled() -> bool {
    false
}

pub fn add(_: &mut Screen) {}
