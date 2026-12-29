//! Tables of game modes and cups, which there are none of.

use tmf_menu::draw::Quad;
use tmf_menu::scene::Assets;
use tmf_mp::cup::Table;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Area {
    #[default]
    Middle,
    Below,
    Board,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Sheet {}

impl Sheet {
    pub fn new(_: &Table, _order: &[u8], _own: impl Fn(u8) -> bool, _name: impl Fn(u8) -> String, _total: String, _: Area) -> Option<Sheet> {
        None
    }

    pub fn quads(&self, _: &Assets, _w: u32, _h: u32) -> Vec<Quad> {
        match *self {}
    }
}
