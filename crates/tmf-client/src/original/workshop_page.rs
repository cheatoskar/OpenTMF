//! No card leads to the workshop.

use tmf_menu::screens::Screen as MenuPage;
use winit::event::WindowEvent;
use winit::event_loop::ActiveEventLoop;

use crate::App;
use crate::workshop::Workshop;

/// No control is called so.
pub const CARD: &str = "-";

pub fn add_card(_: &mut MenuPage) {}

impl App {
    pub(crate) fn start_workshop(&mut self) {}

    pub(crate) fn show_workshop(&mut self, w: Box<Workshop>) {
        match *w {}
    }

    pub(crate) fn workshop_event(&mut self, _: &ActiveEventLoop, _: &WindowEvent) {}

    pub(crate) fn redraw_workshop(&mut self) {}
}
