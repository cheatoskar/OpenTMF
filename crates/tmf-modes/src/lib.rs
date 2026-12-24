//! Rules of the added game modes. One [`Game`] takes the state of all players of the same tick and answers with events
//! and with effects on the cars; nothing here draws, reads a clock or knows the physics engine.
//!
//! Every tick is computed from one common snapshot, and nothing depends on the seat number except the element in fire
//! and water: exchanging two players exchanges their results. Randomness comes from the seed, the tick and the race
//! only, and the arithmetic is limited to `+ - * /` and `sqrt`, so another machine gets the same bits.

pub mod coop;
pub mod drive;
pub mod fields;
pub mod firewater;
pub mod items;
pub mod lockstep;
mod math;
pub mod objects;
pub mod options;
pub mod passage;
pub mod portals;
pub mod race;
pub mod remote;
pub mod rng;
pub mod rows;
pub mod run;

use std::sync::Arc;

use coop::Coop;
use fields::Fields;
use firewater::{Element, FireWater};
use items::{BoxSpot, Item, ItemSet, Items, Walls};
use objects::Objects;
use options::Options;
use race::Race;
use tmf_scene::CarMotion;

pub const TICK_S: f32 = tmf_scene::TICK_MS as f32 / 1000.0;

/// One player after a physics tick.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlayerTick {
    pub motion: CarMotion,
    /// Surface id per wheel, `None` = that wheel is in the air (`Simulation::wheel_ground` and the contact flags).
    pub ground: [Option<u16>; 4],
    /// Checkpoints and lap lines passed in this run.
    pub progress: u32,
    pub respawns: u32,
    pub finish_ms: Option<u32>,
    /// The item button went down since the last tick.
    pub button: bool,
}

impl PlayerTick {
    pub fn wheels_down(&self) -> usize {
        self.ground.iter().flatten().count()
    }

    /// Driving upright: only then the speed may be changed. Slowing a car in the air would end a jump short, in a loop
    /// or on a wall it would drop it.
    pub fn steady(&self) -> bool {
        self.wheels_down() >= 2 && math::up_y(self.motion.rotation) > 0.6
    }
}

/// What happens to a car. Sent once; [`drive::Drive`] carries it out tick by tick where the car is simulated.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effect {
    /// Faster by `step` m/s along the direction of travel, up to [`drive::PUSH_TOP`], on `ticks` ticks on which the car is
    /// steady; what is left after `within` ticks is dropped.
    Push { step: f32, ticks: u32, within: u32 },
    /// Speed times `step` on `ticks` steady ticks, not below [`drive::SLOW_FLOOR`].
    Slow { step: f32, ticks: u32 },
    /// The car turns about the axis of the road, stops, and only then takes gas again. `lift`: a little above the road.
    SpinOut { lift: bool, left: bool },
    /// Back to the last checkpoint.
    Respawn,
    /// From now on these gates are closed for the car, as bits of [`coop::gate_boxes`].
    Blocks(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// Everyone still in the race has finished.
    Finished,
    /// Fire and water without one of the two, a team of one, or nobody left.
    Abandoned,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    Got { player: usize, item: Item },
    Used { player: usize, item: Item },
    /// The item stays in hand: a trap in the air, or nobody ahead within reach.
    NotNow { player: usize },
    Hit { player: usize, by: usize, item: Item },
    Blocked { player: usize },
    /// Said once per field and player.
    WrongField { player: usize, field: usize },
    /// Everyone was at the join at once: it is open for good.
    Together { join: usize },
    /// Got lost too often: the gates are open for this player until the next checkpoint or gate.
    Freed { player: usize },
    Over(End),
    /// Everybody starts again: what is gone from the picture did not go off.
    Restarted,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    pub effects: Vec<(usize, Effect)>,
    pub events: Vec<Event>,
}

/// What the picture needs of one car.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CarView {
    pub hand: Option<Item>,
    pub shield: bool,
    /// Nothing can hurt it, and it hurts whom it touches.
    pub surge: bool,
    /// Turns and stands after a hit; a camera that is fixed to the car must not turn with it.
    pub spinning: bool,
    pub element: Option<Element>,
    /// Gates that are closed for this car, as bits of [`coop::gate_boxes`].
    pub closed: u64,
    /// Right in front of a closed gate.
    pub at_gate: bool,
    /// Stands on a plate or join that takes more cars: how many are there, and how many it takes.
    pub waits: Option<(u8, u8)>,
}

/// What the picture needs of the whole game.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub cars: Vec<CarView>,
    /// Item boxes of the track that can be taken, in the order they were given.
    pub boxes: Vec<bool>,
    /// What lies on the track.
    pub traps: Vec<(Item, [f32; 3])>,
    /// Fences across the road, from end to end.
    pub fences: Vec<[[f32; 3]; 2]>,
    /// Who is pulling at whom with a winch.
    pub tows: Vec<(usize, usize)>,
    /// What flies, with its place before and after the last tick.
    pub shots: Vec<(Item, [f32; 3], [f32; 3])>,
    /// Plates whose channel is on and joins that are open, in the order of the track's objects.
    pub plates: Vec<bool>,
    pub joins: Vec<bool>,
    /// Fields that are free for everyone: only in runs recorded up to 0.4.1.
    pub opened: Vec<usize>,
    pub over: Option<End>,
    /// Finish time of the last one, once a team has arrived.
    pub team_ms: Option<u32>,
}

/// The rules of a race; every mode can be combined with the others.
#[derive(Clone, Debug)]
pub struct Game {
    race: Race,
    fire_water: Option<FireWater>,
    coop: Option<Coop>,
    items: Option<Items>,
    allowed: ItemSet,
    options: Options,
    seed: u64,
    over: Option<End>,
}

impl Game {
    /// A race without any mode.
    pub fn new(players: usize, seed: u64) -> Game {
        Game { race: Race::new(players), fire_water: None, coop: None, items: None, allowed: ItemSet::ALL, options: Options::default(), seed, over: None }
    }

    /// Before the modes are added.
    pub fn with_options(mut self, options: &Options) -> Game {
        self.options = options.clone().cleaned();
        self.allow_items(options.items.item_set())
    }

    /// The options together with the list of the track ([`options::ItemOptions::on_track`]).
    pub fn with_options_on(mut self, options: &Options, course: &objects::Course) -> Game {
        self.options = options.clone().cleaned();
        let set = self.options.items.on_track(course.items_allowed());
        self.allow_items(set)
    }

    pub fn with_fire_water(mut self, fields: Fields) -> Game {
        self.fire_water = Some(FireWater::new(self.players(), fields));
        self
    }

    pub fn with_coop(mut self, objects: &Objects) -> Game {
        self.coop = Some(Coop::new(self.players(), objects, &self.options.coop));
        self
    }

    /// `boxes`: ground points of the item boxes; without one, every checkpoint gives an item.
    pub fn with_items(mut self, boxes: Vec<[f32; 3]>, walls: Option<Arc<dyn Walls>>) -> Game {
        let mut items = Items::new(self.players(), self.seed, boxes, walls).with_options(&self.options.items);
        items.allow(self.allowed);
        self.items = Some(items);
        self
    }

    /// The same with boxes that may stand on a slope ([`rows`]).
    pub fn with_boxes(self, boxes: Vec<BoxSpot>, walls: Option<Arc<dyn Walls>>) -> Game {
        let mut game = self.with_items(Vec::new(), walls);
        game.set_boxes(boxes);
        game
    }

    /// Other boxes from now on; without one, every checkpoint gives an item.
    pub fn set_boxes(&mut self, boxes: Vec<BoxSpot>) {
        if let Some(i) = &mut self.items {
            i.set_boxes(boxes);
        }
    }

    /// Only these items are dealt. Called more than once (the track's list, the server's), what all allow counts; with
    /// nothing left there are no boxes. Before or after [`Self::with_items`].
    pub fn allow_items(mut self, set: ItemSet) -> Game {
        self.allowed = self.allowed.and(set);
        if let Some(i) = &mut self.items {
            i.allow(self.allowed);
        }
        self
    }

    /// How many have to arrive for a result.
    fn least(&self) -> usize {
        let n = self.players();
        if self.fire_water.is_some() {
            n
        } else if self.coop.is_some() {
            n.min(2)
        } else {
            1
        }
    }

    pub fn players(&self) -> usize {
        self.race.seats.len()
    }

    /// One tick; `players[k] = None` while player `k` is not simulated (paused, own countdown).
    pub fn tick(&mut self, players: &[Option<PlayerTick>], out: &mut Outcome) {
        self.race.observe(players);
        if let Some(f) = &mut self.fire_water {
            f.tick(&self.race, out);
        }
        if let Some(c) = &mut self.coop {
            c.tick(&self.race, out);
        }
        if let Some(i) = &mut self.items {
            i.tick(&self.race, out);
        }
        if self.over.is_none() {
            self.over = self.race.end(self.least());
            out.events.extend(self.over.map(Event::Over));
        }
        self.race.tick += 1;
    }

    /// Player `k` starts its run again while the others go on.
    pub fn restart(&mut self, k: usize) {
        self.race.restart(k);
        if let Some(f) = &mut self.fire_water {
            f.restart(k);
        }
        if let Some(c) = &mut self.coop {
            c.restart(k);
        }
        if let Some(i) = &mut self.items {
            i.restart(k);
        }
    }

    /// Player `k` is gone (`true`) or back: a race no longer waits for them.
    pub fn set_left(&mut self, k: usize, left: bool) {
        if let Some(s) = self.race.seats.get_mut(k) {
            s.left = left;
        }
    }

    /// Items: see [`Items::flights`] and [`Items::shorten`].
    pub fn flights(&self) -> Vec<items::Flight> {
        self.items.as_ref().map(|i| i.flights().collect()).unwrap_or_default()
    }

    /// See [`items::Items::give`].
    pub fn give(&mut self, k: usize, item: Item) {
        if let Some(i) = &mut self.items {
            i.give(k, item);
        }
    }

    /// See [`items::Items::withhold`].
    pub fn withhold(&mut self, set: items::ItemSet) {
        if let Some(i) = &mut self.items {
            i.withhold(set);
        }
    }

    pub fn shorten_flight(&mut self, owner: usize, id: u32, ticks: u32) {
        if let Some(i) = &mut self.items {
            i.shorten(owner, id, ticks);
        }
    }

    /// The same match again for everyone, with other random numbers.
    pub fn reset(&mut self) {
        let n = self.players();
        self.seed = rng::mix(self.seed, 1);
        let left: Vec<bool> = self.race.seats.iter().map(|s| s.left).collect();
        self.race = Race::new(n);
        for (s, l) in self.race.seats.iter_mut().zip(left) {
            s.left = l;
        }
        self.over = None;
        if let Some(f) = &mut self.fire_water {
            f.reset();
        }
        if let Some(c) = &mut self.coop {
            c.reset();
        }
        if let Some(i) = &mut self.items {
            i.reset(self.seed);
        }
    }

    pub fn left(&self, k: usize) -> bool {
        self.race.seats.get(k).is_some_and(|s| s.left)
    }

    pub fn over(&self) -> Option<End> {
        self.over
    }

    pub fn view(&self) -> View {
        let mut v = View { cars: vec![CarView::default(); self.players()], over: self.over, ..View::default() };
        if let Some(f) = &self.fire_water {
            f.view(&mut v);
        }
        if let Some(c) = &self.coop {
            c.view(&self.race, &mut v);
        }
        if let Some(i) = &self.items {
            i.view(&mut v);
        }
        if self.over == Some(End::Finished) && (self.fire_water.is_some() || self.coop.is_some()) {
            v.team_ms = self.race.seats.iter().filter_map(|s| s.finish).max();
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_run_together() {
        let course = objects::Course::parse("opentmf-mode 1\ngate 0 0 90 0 8 4 1\nitembox 0 0 0").unwrap();
        let mut g = Game::new(2, 1).with_coop(&course.objects).with_items(course.objects.item_boxes().collect(), None);
        let car = |x: f32| {
            let motion = CarMotion { position: [x, 0.5, 0.0], rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() };
            Some(PlayerTick { motion, ground: [Some(16); 4], ..Default::default() })
        };
        let mut out = Outcome::default();
        g.tick(&[car(0.0), car(30.0)], &mut out);
        assert!(matches!(out.events[..], [Event::Got { player: 0, .. }]), "{:?}", out.events);
        assert_eq!(out.effects, [(0, Effect::Blocks(1)), (1, Effect::Blocks(1))]);
        let v = g.view();
        assert_eq!((v.boxes, v.cars[1].closed), (vec![false], 1));
    }

    #[test]
    fn the_lists_of_track_and_server_are_cut() {
        let track = objects::Course::parse("opentmf-mode 1\nitembox 0 0 0\nitems-allowed oil dart").unwrap();
        let boxes = |server: &str| {
            let g = Game::new(1, 1).allow_items(track.items_allowed()).with_items(track.objects.item_boxes().collect(), None);
            g.allow_items(ItemSet::parse(server).unwrap()).view().boxes
        };
        assert_eq!(boxes("dart boost"), [true]);
        assert!(boxes("boost shield").is_empty(), "nothing is left: no boxes");
    }

    /// Two halls without a road between them. The portal in the first leads onto the plate in the second; it opens the gate
    /// in the first, and the way on from the second is the other pair.
    const HALLS: &str = "opentmf-mode 1\nneeds portal\nportal 1 0 2.5 60 0 0 -1 0 1 0\nportal 1 500 2.5 0 0 0 1 0 1 0\n\
        portal 2 500 2.5 60 0 0 -1 0 1 0\nportal 2 0 2.5 200 0 0 1 0 1 0\nplate 500 0 12 0 8 8 1 hold\ngate 0 0 100 0 16 5 1\n\
        join 0 0 230 0 16 20 2\ngate 0 0 260 0 16 5 2\nitembox 500 0 30\n";

    #[test]
    fn a_plate_behind_a_portal_opens_the_gate_of_the_other() {
        let course = objects::Course::parse(HALLS).unwrap();
        assert_eq!(course.modes().collect::<Vec<_>>(), ["coop", "items", "portal"]);
        assert_eq!(portals::parse(course.portals()).unwrap().len(), 2);
        let mut g = Game::new(2, 1).with_coop(&course.objects).with_items(course.objects.item_boxes().collect(), None);
        let car = |x: f32, z: f32, v: f32| {
            let motion = CarMotion { position: [x, 0.5, z], rotation: [0.0, 0.0, 0.0, 1.0], velocity: [0.0, 0.0, v], ..Default::default() };
            Some(PlayerTick { motion, ground: [Some(16); 4], ..Default::default() })
        };
        let mut solid = [0; 2];
        let mut play = |cars: [Option<PlayerTick>; 2]| {
            let mut out = Outcome::default();
            g.tick(&cars, &mut out);
            for (k, e) in out.effects {
                if let Effect::Blocks(b) = e {
                    solid[k] = b;
                }
            }
            (solid, g.view(), out.events)
        };
        assert_eq!(play([car(0.0, 57.0, 20.0), car(4.0, 85.0, 0.0)]).0, [3, 3]);
        // Out of the portal, 500 m away in the same tick, and onto the plate.
        assert_eq!(play([car(500.0, 3.0, 20.0), car(4.0, 85.0, 0.0)]).0, [3, 3], "not on the plate yet");
        let (solid, view, _) = play([car(500.0, 9.0, 20.0), car(4.0, 85.0, 0.0)]);
        assert_eq!((solid, view.plates), ([2, 2], vec![true]));
        for z in 0..40 {
            play([car(500.0, 9.0, 0.0), car(4.0, 85.0 + z as f32, 50.0)]);
        }
        // Off the plate, over the item box and through the second portal, to the one who waits at the join.
        let mut events = Vec::new();
        for z in 9..58 {
            events.extend(play([car(500.0, z as f32, 50.0), car(4.0, 230.0, 0.0)]).2);
        }
        assert!(matches!(events[..], [Event::Got { player: 0, .. }]), "{events:?}");
        play([car(0.0, 203.0, 50.0), car(4.0, 230.0, 0.0)]);
        let (solid, _, events) = play([car(0.0, 222.0, 0.0), car(4.0, 230.0, 0.0)]);
        assert_eq!((solid, events), ([1, 0], vec![Event::Together { join: 0 }]), "player 2 has been through the first gate");
    }
}
