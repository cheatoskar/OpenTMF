//! The main page starts as the game's: no news before it.

use tmf_menu::interact::Input;

use super::{Catalog, MenuFront, Request, screens};

#[derive(Default)]
pub(super) struct StartPages;

impl MenuFront {
    pub(super) fn add_start_page(&mut self, _: &mut screens::Screen) {}

    pub(super) fn start_page_input(&mut self, _: Input) {}

    pub(super) fn start_page_control(&mut self, _base: &str, _: &Catalog) -> Vec<Request> {
        Vec::new()
    }

    pub(super) fn start_page_asks(&self) -> bool {
        false
    }

    pub(super) fn start_page_answer(&mut self, _yes: bool, _: &Catalog) -> Vec<Request> {
        Vec::new()
    }
}
