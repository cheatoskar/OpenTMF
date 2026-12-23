//! Fire and water: two cars, each may only drive on its own half of a field; both have to finish.

use std::collections::{BTreeMap, BTreeSet};

use crate::fields::Fields;
use crate::options::CoopOptions;
use crate::race::Race;
use crate::{Effect, Event, Outcome, View};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Element {
    Fire,
    Water,
}

impl Element {
    /// Players 1 and 3 are fire, 2 and 4 water.
    pub fn of(player: usize) -> Element {
        if player % 2 == 0 { Element::Fire } else { Element::Water }
    }

    pub fn other(self) -> Element {
        match self {
            Element::Fire => Element::Water,
            Element::Water => Element::Fire,
        }
    }
}

/// How far the middle of the car may cross the centre line, in metres.
const TOLERANCE: f32 = 0.5;
/// Ticks on the wrong half before it counts: brushing it while changing lanes at a field's edge is no fault.
const GRACE: u32 = 12;
/// No fault for this long after a respawn (also until the respawn has taken effect).
const REST: u32 = 150;

#[derive(Clone, Copy, Debug, Default)]
struct Car {
    wrong: u32,
    rest: u32,
}

#[derive(Clone, Debug)]
pub struct FireWater {
    fields: Fields,
    cars: Vec<Car>,
    /// Throwbacks by (field, player).
    thrown: BTreeMap<(usize, usize), u32>,
    opened: BTreeSet<usize>,
    /// After this many throwbacks of one player a field is free, so no track becomes a dead end; `None` = never.
    help_after: Option<u32>,
}

impl FireWater {
    pub fn new(players: usize, fields: Fields, options: &CoopOptions) -> FireWater {
        FireWater { fields, cars: vec![Car::default(); players], thrown: BTreeMap::new(), opened: BTreeSet::new(), help_after: options.limit() }
    }

    pub fn reset(&mut self) {
        self.cars.fill(Car::default());
        self.thrown.clear();
        self.opened.clear();
    }

    pub fn restart(&mut self, k: usize) {
        self.cars[k] = Car::default();
    }

    pub fn tick(&mut self, race: &Race, out: &mut Outcome) {
        // Opened after the loop, so that both players are judged by the same fields in every tick.
        let mut open = Vec::new();
        for (k, (car, seat)) in self.cars.iter_mut().zip(&race.seats).enumerate() {
            let Some(p) = seat.now.filter(|_| seat.racing()) else { continue };
            if seat.respawned {
                car.rest = REST;
            }
            car.rest = car.rest.saturating_sub(1);
            let field = self.fields.at(p.motion.position).filter(|(t, across)| {
                p.wheels_down() >= 2 && across.abs() > TOLERANCE && t.element(*across) != Element::of(k) && !self.opened.contains(&t.field)
            });
            let Some((tile, _)) = field.filter(|_| car.rest == 0) else {
                car.wrong = 0;
                continue;
            };
            car.wrong += 1;
            if car.wrong < GRACE {
                continue;
            }
            *car = Car { wrong: 0, rest: REST };
            out.effects.push((k, Effect::Respawn));
            out.events.push(Event::WrongField { player: k, field: tile.field });
            let n = self.thrown.entry((tile.field, k)).or_default();
            *n += 1;
            if self.help_after.is_some_and(|most| *n >= most) {
                open.push(tile.field);
            }
        }
        for field in open {
            if self.opened.insert(field) {
                out.events.push(Event::Opened { field });
            }
        }
    }

    pub fn view(&self, v: &mut View) {
        for (k, c) in v.cars.iter_mut().enumerate() {
            c.element = Some(Element::of(k));
        }
        v.opened = self.opened.iter().copied().collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fields::TrackBlock;
    use crate::{End, Game, PlayerTick};
    use tmf_scene::CarMotion;

    fn fields() -> Fields {
        Fields::from_blocks("Stadium", &[TrackBlock { name: "StadiumRoadMain".into(), cell: [5, 1, 4], dir: 0, flags: 3 }])
    }

    /// `across` of the half of `e` (or of the other one).
    fn half(e: Element) -> f32 {
        let f = fields();
        let t = *f.tiles().next().unwrap();
        if t.element(-6.0) == e { -6.0 } else { 6.0 }
    }

    fn on(across: f32) -> PlayerTick {
        let f = fields();
        let mut position = f.tiles().next().unwrap().point(16.0, across);
        position[1] += 1.7;
        PlayerTick { motion: CarMotion { position, rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() }, ground: [Some(16); 4], ..Default::default() }
    }

    fn run(g: &mut Game, players: [Option<PlayerTick>; 2], ticks: u32) -> Outcome {
        let mut out = Outcome::default();
        for _ in 0..ticks {
            g.tick(&players, &mut out);
        }
        out
    }

    #[test]
    fn only_the_wrong_half_throws_back() {
        let mut g = Game::new(2, 0).with_fire_water(fields());
        let (fire, water) = (half(Element::Fire), half(Element::Water));
        assert_eq!(run(&mut g, [Some(on(fire)), Some(on(water))], 500), Outcome::default());
        let out = run(&mut g, [Some(on(water)), Some(on(fire))], GRACE);
        assert_eq!(out.effects, [(0, Effect::Respawn), (1, Effect::Respawn)], "both in the same tick");
    }

    #[test]
    fn brushing_flying_and_the_centre_line_are_no_fault() {
        let mut g = Game::new(2, 0).with_fire_water(fields());
        let (fire, water) = (half(Element::Fire), half(Element::Water));
        for _ in 0..20 {
            assert!(run(&mut g, [Some(on(water)), None], GRACE - 1).effects.is_empty());
            assert!(run(&mut g, [Some(on(fire)), None], 1).effects.is_empty());
        }
        let flying = PlayerTick { ground: [None, None, None, Some(16)], ..on(water) };
        assert!(run(&mut g, [Some(flying), None], 100).effects.is_empty());
        assert!(run(&mut g, [Some(on(0.04 * water)), None], 100).effects.is_empty());
    }

    #[test]
    fn a_field_opens_after_three_throwbacks() {
        let mut g = Game::new(2, 0).with_fire_water(fields());
        let water = half(Element::Water);
        let mut thrown = 0;
        let mut respawns = 0;
        for _ in 0..2000 {
            let mut out = Outcome::default();
            g.tick(&[Some(PlayerTick { respawns, ..on(water) }), Some(on(water))], &mut out);
            thrown += out.effects.len();
            respawns += out.effects.len() as u32;
        }
        assert_eq!(thrown, 3);
        assert_eq!(g.view().opened, [0]);
        g.reset();
        assert!(g.view().opened.is_empty());
    }

    #[test]
    fn the_options_say_when_a_field_opens() {
        for (help_after, most) in [(1, 1), (5, 5), (0, 9)] {
            let o = crate::options::Options { coop: CoopOptions { help_after }, ..Default::default() };
            let mut g = Game::new(2, 0).with_options(&o).with_fire_water(fields());
            let water = half(Element::Water);
            let mut respawns = 0;
            while respawns < 9 && g.view().opened.is_empty() {
                let mut out = Outcome::default();
                g.tick(&[Some(PlayerTick { respawns, ..on(water) }), Some(on(water))], &mut out);
                respawns += out.effects.len() as u32;
            }
            assert_eq!((respawns, g.view().opened.is_empty()), (most, help_after == 0));
        }
    }

    #[test]
    fn both_must_finish_and_a_missing_partner_ends_it() {
        let done = |ms| Some(PlayerTick { finish_ms: Some(ms), ..on(half(Element::Fire)) });
        let driving = Some(on(half(Element::Water)));
        let mut g = Game::new(2, 0).with_fire_water(fields());
        assert!(run(&mut g, [done(40_000), driving], 10).events.is_empty());
        assert_eq!(run(&mut g, [done(40_000), done(45_000)], 5).events, [Event::Over(End::Finished)], "said once");
        g.reset();
        assert_eq!(g.over(), None);
        g.set_left(1, true);
        assert_eq!(run(&mut g, [driving, None], 5).events, [Event::Over(End::Abandoned)]);
        g.reset();
        g.set_left(1, false);
        run(&mut g, [None, done(45_000)], 1);
        g.set_left(1, true);
        assert_eq!(run(&mut g, [done(50_000), None], 1).events, [Event::Over(End::Finished)], "leaving after the finish is fine");
    }
}
