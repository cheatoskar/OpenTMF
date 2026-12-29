//! Where the cars of car football are before the first tick, and what of the track nobody is to see.

use tmf_modes::football::{Pitch, STANDS, team};
use tmf_scene::{CarMotion, RenderScene};

use super::super::car::standing;

/// The pitch of the current race, if football is played on it.
pub fn pitch() -> Option<Pitch> {
    crate::experiment::on("football").then(|| Pitch::of(&crate::course::current().objects))?
}

/// Of `count` players at this computer, as the rules number them.
pub fn line_up(p: &Pitch, count: usize) -> Vec<CarMotion> {
    (0..count).map(|k| place(p, (team(k), k / 2, (count + 1 - team(k)) / 2), &[])).collect()
}

/// `number`: team, number in it and its size.
pub fn place(p: &Pitch, (team, n, of): (usize, usize, usize), others: &[[f32; 3]]) -> CarMotion {
    standing(&p.free_place(team, n, of, others), STANDS)
}

/// The physics does not load a track without a start. One that hangs in the air beside a pitch with walls, and a finish
/// there, nobody can get to, and they are not shown; one on the ground would leave a hole in the lawn. `names`:
/// `Simulation::instance_block_names`. Returns how many parts are gone.
pub fn hide_gates(p: &Pitch, scene: &mut RenderScene, names: &[String]) -> usize {
    let mut gone = 0;
    let level = |i: &tmf_scene::Instance| i.transform[3][1];
    let lowest = scene.instances.iter().zip(names).filter(|(_, n)| !n.is_empty()).map(|(i, _)| level(i)).fold(f32::INFINITY, f32::min);
    for (i, _) in scene.instances.iter_mut().zip(names).filter(|(i, name)| i.visible && is_gate(name)) {
        let at = p.spot.local([i.transform[3][0], i.transform[3][1], i.transform[3][2]]);
        i.visible = p.bowl <= 0.0 || level(i) < lowest + IN_THE_AIR || at[0].abs() <= p.width * 0.5 && at[2].abs() <= p.length * 0.5 + p.goal_depth();
        gone += usize::from(!i.visible);
    }
    gone
}

/// Above the lowest blocks; less than one level.
const IN_THE_AIR: f32 = 4.0;

fn is_gate(block: &str) -> bool {
    ["StartLine", "FinishLine"].iter().any(|w| block.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_modes::objects::Spot;

    #[test]
    fn everybody_at_one_computer_has_a_place_of_the_own_team() {
        let p = Pitch { spot: Spot { ground: [512.0, 9.0, 512.0], heading: 90.0 }, width: 160.0, length: 240.0, bowl: 8.0 };
        for count in 1..=4 {
            let all = line_up(&p, count);
            for (k, m) in all.iter().enumerate() {
                let at = p.spot.local(m.position);
                assert_eq!(at[2] < 0.0, k % 2 == 0, "{count}: {at:?}");
                let of = (0..count).filter(|j| j % 2 == k % 2).count();
                assert_eq!(*m, standing(&p.place(k % 2, k / 2, of), STANDS), "{count}: as the rules see it");
            }
        }
    }

    #[test]
    fn only_a_start_and_a_finish_in_the_air_outside_of_the_walls_are_hidden() {
        let p = Pitch { spot: Spot { ground: [512.0, 9.0, 512.0], heading: 90.0 }, width: 160.0, length: 240.0, bowl: 8.0 };
        let at = |x: f32, y: f32, z: f32| tmf_scene::Instance {
            mesh: 0,
            material: 0,
            transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, y, z, 1.0]],
            layer: tmf_scene::RenderLayer::World,
            visible: true,
            lod_level: 0,
            lod_far_distance: 0.0,
        };
        let scene = RenderScene { instances: vec![at(512.0, 17.0, 700.0), at(544.0, 17.0, 700.0), at(512.0, 17.0, 700.0), at(560.0, 17.0, 512.0), at(512.0, 9.0, 700.0)], ..Default::default() };
        let names = ["StadiumRoadMainStartLine", "StadiumRoadMainFinishLine", "StadiumCircuitBase", "StadiumRoadMainStartLine", "StadiumRoadMainStartLine"].map(String::from);
        let seen = |p: &Pitch| {
            let mut s = scene.clone();
            hide_gates(p, &mut s, &names);
            s.instances.iter().map(|i| i.visible).collect::<Vec<_>>()
        };
        assert_eq!(seen(&p), [false, false, true, true, true]);
        assert_eq!(seen(&Pitch { bowl: 0.0, ..p }), [true; 5], "no walls: a car may drive there");
    }
}
