//! Own start places for the cars of a split-screen race under a game mode, where they can hit or hinder each other.
//! Without a mode every car keeps the start of the track, as in the original. A cup always has them, as over the network.

use glam::Vec3;
use tmf_scene::{CarMotion, RenderScene, Simulation};
use tmf_modes::objects::Spot;
use tmf_track3d::grid::{Placed, Surroundings, listed, places};

use crate::{experiment, modes, track3d};

fn wanted() -> bool {
    modes::kind().is_some() || experiment::on("collision") || experiment::on("coop") || track3d::running()
}

fn find(sim: &dyn Simulation, scene: &RenderScene, named: &[Spot], count: usize) -> Option<Vec<CarMotion>> {
    if let Some(t) = track3d::current() {
        return t.start_places(count);
    }
    let s = sim.snapshot().ok()?;
    let start = CarMotion { position: s.car.position, rotation: s.car.rotation, ..Default::default() };
    let around = Surroundings::of_scene(scene, start.position);
    listed(&around, &start, named, count).or_else(|| places(&around, &start, count))
}

/// Start places for a network race, whose number of cars is not known when the track is loaded. Every computer finds the
/// same ones: only the track decides. Empty: no room, all start together.
pub fn online(sim: &dyn Simulation, scene: &RenderScene, named: &[Spot]) -> Vec<CarMotion> {
    let most = tmf_mp::MAX_RACERS;
    let own = Some(named.len().min(most)).filter(|n| *n > 1);
    let found = own.into_iter().chain([most, most / 2, most / 4, 2]).find_map(|count| find(sim, scene, named, count)).unwrap_or_default();
    println!("Start grid: {} places", found.len());
    found
}

/// `named`: start places an ordinary track brings along (`Objects::grid`); a 3D track knows its own.
///
/// The players on their places; also their simulations' restarts and respawns at the start lead there. `order`: that of
/// a cup, the player on the first place first; `None`: players 1..N.
pub fn line_up(first: Box<dyn Simulation>, others: Vec<Box<dyn Simulation>>, scene: &RenderScene, named: &[Spot], order: Option<Vec<u8>>) -> (Box<dyn Simulation>, Vec<Box<dyn Simulation>>) {
    if others.is_empty() || order.is_none() && !wanted() {
        return (first, others);
    }
    let count = others.len() + 1;
    let Some(found) = find(&*first, scene, named, count) else {
        println!("Start grid: no room for {count} cars, common start");
        return (first, others);
    };
    let offset = |p: &CarMotion| Vec3::from_array(p.position).distance(Vec3::from_array(found[0].position));
    println!("Start grid: {count} places, metres from the first: {}", found.iter().map(|p| format!("{:.1}", offset(p))).collect::<Vec<_>>().join(", "));
    let mut sims: Vec<Box<dyn Simulation>> = std::iter::once(first)
        .chain(others)
        .enumerate()
        .map(|(k, sim)| {
            let place = place_of(order.as_deref(), k);
            let (sim, error) = Placed::put(sim, found.get(place).copied().unwrap_or(found[0]));
            if let Some(e) = error {
                eprintln!("Start grid: player {} keeps the common start: {e}", k + 1);
            }
            sim
        })
        .collect();
    let first = sims.remove(0);
    (first, sims)
}

fn place_of(order: Option<&[u8]>, player: usize) -> usize {
    order.and_then(|o| o.iter().position(|p| usize::from(*p) == player)).unwrap_or(player)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_order_of_the_players_gives_each_one_a_place_of_their_own() {
        assert_eq!([0, 1, 2, 3].map(|k| place_of(None, k)), [0, 1, 2, 3]);
        assert_eq!([0, 1, 2, 3].map(|k| place_of(Some(&[2, 3, 0, 1]), k)), [2, 3, 0, 1]);
        assert_eq!([0, 1, 2].map(|k| place_of(Some(&[2, 0, 1]), k)), [1, 2, 0]);
    }
}
