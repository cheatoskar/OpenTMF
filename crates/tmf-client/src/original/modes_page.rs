//! The page of the game modes in the menu on Insert, which this program does not have.

use winit::event::WindowEvent;

use crate::App;
use crate::input::PadNav;
use crate::split::Setup;

#[derive(Default)]
pub struct ModesPage;

impl ModesPage {
    pub fn asked(&mut self, _: Option<&Setup>) {}

    pub fn forget(&mut self) {}
}

impl App {
    pub(crate) fn modes_page_frame(&mut self) {}

    pub(crate) fn modes_page_nav(&mut self, _: &[PadNav]) {}

    pub(crate) fn modes_page_key(&mut self, _: &WindowEvent) -> bool {
        false
    }
}
