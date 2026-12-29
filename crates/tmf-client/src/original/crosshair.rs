//! The crosshair of the portals; no race asks for one.

use tmf_menu::draw::{Quad, Rgba};
use tmf_menu::screens::Crosshair;

pub fn textures(_: &mut Vec<Rgba>) -> [usize; 2] {
    [0; 2]
}

pub fn quads(_: &Crosshair, _: [usize; 2], _view: [f32; 4]) -> Vec<Quad> {
    Vec::new()
}
