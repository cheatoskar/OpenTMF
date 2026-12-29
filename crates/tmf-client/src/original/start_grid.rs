//! Every car starts at the start of the track, as in the game.

use tmf_modes::objects::Spot;
use tmf_scene::{CarMotion, RenderScene, Simulation};

pub fn online(_: &dyn Simulation, _: &RenderScene, _: &[Spot]) -> Vec<CarMotion> {
    Vec::new()
}

pub fn line_up(first: Box<dyn Simulation>, others: Vec<Box<dyn Simulation>>, _: &RenderScene, _: &[Spot], _: Option<Vec<u8>>) -> (Box<dyn Simulation>, Vec<Box<dyn Simulation>>) {
    (first, others)
}

pub fn from_spot(sim: Box<dyn Simulation>, _: &RenderScene, _: &Spot) -> Box<dyn Simulation> {
    sim
}
