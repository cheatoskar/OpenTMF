//! What the program knows of a mode before a race begins: [`ModeEntry`]. The list itself is at the top of `modes.rs`. How to
//! add one: `docs/MODES.md` in the public tree.

use tmf_modes::View;
use tmf_modes::coop::GateBox;
use tmf_modes::objects::Course;
use tmf_ui::player_keys::PlayerAction;

use super::face::Face;
use super::start::Start;
pub use super::ALL;
use crate::experiment;

/// Title and settings of the mode are in `tmf_modes::catalog`, the server's half is in `tmf_mp::modes::DEFS`.
pub struct ModeEntry {
    /// As in track files, in the settings and on the network.
    pub name: &'static str,
    /// Adds the rules of the mode to the race and gives its picture. Such a mode needs a common start. `None`: it acts
    /// elsewhere, around the simulations.
    pub begin: Option<fn(&mut Start) -> Box<dyn Face>>,
    /// The cars begin on places of their own, because they can hit or hinder each other.
    pub places: bool,
    /// Whether the gates of the track work because of it, in a race of so many players.
    pub gates_work: fn(&Course, usize) -> bool,
    /// What it puts up on the track that stops every car.
    pub walls: fn(&Course) -> Vec<GateBox>,
    /// Network race: takes over what the server says of this mode (`tmf_mp::modes::rules::News`) into the picture.
    pub merge: Option<fn(&mut View, &View)>,
    /// What the item button and the jump key do, for the loading picture.
    pub button: Option<&'static str>,
    pub jump: Option<&'static str>,
    /// Further keys of somebody who drives alone: what they do, the mouse button for it, and the action of the settings.
    pub keys: &'static [(&'static str, &'static str, PlayerAction)],
    /// Said at the start instead of the add-on's name when the track brings nothing but this mode.
    pub alone: Option<&'static str>,
    /// Not in the game.
    #[cfg(test)]
    pub example: bool,
}

impl ModeEntry {
    pub const fn named(name: &'static str) -> ModeEntry {
        ModeEntry {
            name,
            begin: None,
            places: true,
            gates_work: |_, _| false,
            walls: |_| Vec::new(),
            merge: None,
            button: None,
            jump: None,
            keys: &[],
            alone: None,
            #[cfg(test)]
            example: false,
        }
    }
}

pub fn find(name: &str) -> Option<&'static ModeEntry> {
    ALL.iter().copied().find(|m| m.name == name)
}

/// Those of the current race.
pub fn running() -> impl Iterator<Item = &'static ModeEntry> {
    ALL.iter().copied().filter(|m| experiment::on(m.name))
}

/// Of these the ones with rules of their own.
pub fn with_rules() -> impl Iterator<Item = &'static ModeEntry> {
    running().filter(|m| m.begin.is_some())
}

/// Every mode is tried here as soon as it is in the list.
#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use tmf_menu::screens::RaceHudValues;
    use tmf_scene::{CarMotion, CarState, RenderScene, Simulation};

    use super::super::tests::Fake;
    use super::super::{Modes, Shown, attach_modes, attach_online_modes};
    use super::*;

    #[test]
    fn every_mode_is_known_everywhere() {
        for (i, m) in ALL.iter().enumerate() {
            let n = m.name;
            assert!(ALL[..i].iter().all(|o| o.name != n), "{n} is there twice");
            if m.example {
                continue;
            }
            assert!(tmf_modes::catalog::info(n).is_some(), "{n}: title and settings are missing in tmf_modes::catalog");
            assert!(tmf_modes::objects::MODES.contains(&n), "{n}: tracks cannot ask for it, see tmf_modes::objects::MODES");
            assert!(tmf_ui::addons::of_mode(n).is_some(), "{n}: no add-on switches it on, see tmf_ui::addons::ALL");
            assert_eq!(m.merge.is_some() || m.begin.is_none(), tmf_mp::modes::def(n).is_some(), "{n}: the server's half (tmf_mp::modes::DEFS) and `merge` go together");
        }
        for n in tmf_mp::game::Modes::NAMES.into_iter().chain(tmf_modes::catalog::MODES.iter().map(|m| m.name)) {
            assert!(find(n).is_some(), "{n} has no line in crates/tmf-client/src/modes.rs");
        }
    }

    /// Looks at the race as the render thread does, without a window.
    fn look(modes: &mut Modes, sims: usize) {
        let cars = vec![CarState { rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() }; sims];
        for i in 0..3 {
            modes.set_ticks(0, i, i + 1, 0.5);
            modes.frame(Instant::now(), 0.5, &cars.iter().collect::<Vec<_>>(), &mut vec![Vec::new(); sims]);
            (0..sims).for_each(|k| modes.hud(k, &mut RaceHudValues::default(), Instant::now(), |t| t.into(), |_| "Q".into()));
        }
        modes.forget();
        modes.noises().for_each(drop);
    }

    type Way = Vec<(u64, CarMotion)>;

    /// Two cars on their own threads for 10 s, `late` ones wait now and then. Both press the item button all the time.
    fn race(m: &'static ModeEntry, late: bool) -> [Way; 2] {
        let ((a, way_a), (b, way_b)) = (Fake::new(0.0, 50.0, 1e9), Fake::new(3.0, 58.0, 1e9));
        let (a, mut others, modes) = attach_modes(&[m], a, vec![b], &Arc::default(), None, &RenderScene::default(), &[], true);
        let mut modes = modes.expect("rules");
        let rules = modes.rules();
        let mut sims = [a, others.remove(0)];
        std::thread::scope(|s| {
            for (k, sim) in sims.iter_mut().enumerate() {
                let rules = rules.clone();
                s.spawn(move || {
                    for i in 0..1000usize {
                        if i % 40 == 0 {
                            rules.press(k);
                        }
                        if late && i % (97 + 14 * k) == 0 {
                            // Once for longer than the wait of the game.
                            std::thread::sleep(Duration::from_millis(if i == 97 * 5 { 150 } else { 3 }));
                        }
                        sim.step(1).unwrap();
                    }
                });
            }
        });
        look(&mut modes, 2);
        for sim in &mut sims {
            sim.restart().unwrap();
        }
        look(&mut modes, 2);
        [way_a, way_b].map(|w| w.lock().unwrap().clone())
    }

    #[test]
    fn every_mode_computes_the_same_race_twice() {
        for m in ALL.iter().filter(|m| m.begin.is_some()) {
            println!("{}", m.name);
            assert_eq!(race(m, false), race(m, true), "{}: the threads change the race", m.name);
        }
    }

    #[test]
    fn every_mode_runs_under_the_rules_of_a_server() {
        for m in ALL.iter().filter(|m| m.begin.is_some()) {
            let (sim, modes) = attach_online_modes(&[m], Fake::new(0.0, 50.0, 1e9).0, Arc::new(Shown::default()), 3, &Arc::default(), None, &[], true);
            let (mut sim, mut modes): (Box<dyn Simulation>, _) = (sim, modes.expect("a picture"));
            sim.step(50).unwrap();
            look(&mut modes, 1);
            assert!(modes.tell().all(|(n, data)| n == m.name && !data.is_empty() && data.len() <= tmf_mp::modes::MAX_BYTES));
        }
    }

    #[test]
    fn without_a_mode_nothing_is_added() {
        let (sim, modes) = attach_online_modes(&[], Fake::new(0.0, 50.0, 1e9).0, Arc::new(Shown::default()), 0, &Arc::default(), None, &[], true);
        assert!(modes.is_none() && sim.snapshot().is_ok());
        assert!(attach_modes(&[], sim, Vec::new(), &Arc::default(), None, &RenderScene::default(), &[], true).2.is_none());
    }
}
