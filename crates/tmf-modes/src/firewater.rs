//! Fire and water: two cars, on the wrong half of a field a car slows down; both have to finish.

use std::collections::BTreeSet;

use crate::fields::Fields;
use crate::math;
use crate::race::Race;
use crate::ruleset::ModeRules;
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
/// No fault for this long after a respawn.
const REST: u32 = 150;
/// Speed kept per tick on the wrong half, whatever gas and turbo add: from 300 km/h to the floor of [`Effect::Slow`] in
/// about 1.2 s.
const KEEP: f32 = 0.99;

#[derive(Clone, Copy, Debug, Default)]
struct Car {
    wrong: u32,
    rest: u32,
    /// On the wrong half: no faster than this.
    top: f32,
}

#[derive(Clone, Debug)]
pub struct FireWater {
    fields: Fields,
    cars: Vec<Car>,
    /// Who has been told in which field.
    told: BTreeSet<(usize, usize)>,
}

impl ModeRules for FireWater {
    fn tick(&mut self, race: &Race, out: &mut Outcome) {
        self.tick(race, out);
    }
    fn view(&self, _: &Race, v: &mut View) {
        self.view(v);
    }
    fn restart(&mut self, k: usize) {
        self.restart(k);
    }
    fn reset(&mut self, _: u64) {
        self.reset();
    }
    fn least(&self, players: usize) -> usize {
        players
    }
    fn team(&self) -> bool {
        true
    }
    fn turn(&self) -> u8 {
        0
    }
    fn copy(&self) -> Box<dyn ModeRules> {
        Box::new(self.clone())
    }
}

impl FireWater {
    pub fn new(players: usize, fields: Fields) -> FireWater {
        FireWater { fields, cars: vec![Car::default(); players], told: BTreeSet::new() }
    }

    pub fn reset(&mut self) {
        self.cars.fill(Car::default());
        self.told.clear();
    }

    pub fn restart(&mut self, k: usize) {
        self.cars[k] = Car::default();
    }

    pub fn tick(&mut self, race: &Race, out: &mut Outcome) {
        for (k, (car, seat)) in self.cars.iter_mut().zip(&race.seats).enumerate() {
            let Some(p) = seat.now.filter(|_| seat.racing()) else { continue };
            if seat.respawned {
                car.rest = REST;
            }
            car.rest = car.rest.saturating_sub(1);
            let field = self.fields.at(p.motion.position).filter(|(t, across)| {
                p.wheels_down() >= 2 && across.abs() > TOLERANCE && t.element(*across) != Element::of(k)
            });
            let Some((tile, _)) = field.filter(|_| car.rest == 0) else {
                car.wrong = 0;
                continue;
            };
            car.wrong += 1;
            if car.wrong < GRACE {
                continue;
            }
            let speed = math::length(p.motion.velocity);
            car.top = if car.wrong == GRACE { speed } else { car.top.min(speed) } * KEEP;
            let step = if speed > 0.0 { (car.top / speed).min(KEEP) } else { KEEP };
            out.effects.push((k, Effect::Slow { step, ticks: 1 }));
            if self.told.insert((tile.field, k)) {
                out.events.push(Event::WrongField { player: k, field: tile.field });
            }
        }
    }

    pub fn view(&self, v: &mut View) {
        for (k, c) in v.cars.iter_mut().enumerate() {
            c.element = Some(Element::of(k));
        }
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

    const SLOW: Effect = Effect::Slow { step: KEEP, ticks: 1 };

    fn run(g: &mut Game, players: [Option<PlayerTick>; 2], ticks: u32) -> Outcome {
        let mut out = Outcome::default();
        for _ in 0..ticks {
            g.tick(&players, &mut out);
        }
        out
    }

    #[test]
    fn only_the_wrong_half_slows() {
        let mut g = Game::new(2, 0).with_fire_water(fields());
        let (fire, water) = (half(Element::Fire), half(Element::Water));
        assert_eq!(run(&mut g, [Some(on(fire)), Some(on(water))], 500), Outcome::default());
        let out = run(&mut g, [Some(on(water)), Some(on(fire))], GRACE);
        assert_eq!(out.effects, [(0, SLOW), (1, SLOW)], "both in the same tick");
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
    fn it_lasts_as_long_as_the_wrong_half_and_is_said_once() {
        let mut g = Game::new(2, 0).with_fire_water(fields());
        let (fire, water) = (half(Element::Fire), half(Element::Water));
        let mut said = 0;
        for _ in 0..3 {
            let out = run(&mut g, [Some(on(water)), None], GRACE + 99);
            assert_eq!(out.effects, [(0, SLOW); 100]);
            said += out.events.len();
            assert_eq!(run(&mut g, [Some(on(fire)), None], 50), Outcome::default(), "over at once");
        }
        assert_eq!(said, 1);
        g.reset();
        assert_eq!(run(&mut g, [Some(on(water)), None], GRACE).events, [Event::WrongField { player: 0, field: 0 }]);
    }

    /// Slower, but never stuck.
    #[test]
    fn the_car_keeps_rolling_on_the_wrong_half() {
        let mut g = Game::new(2, 0).with_fire_water(fields());
        let mut drive = crate::drive::Drive::default();
        let mut tick = on(half(Element::Water));
        tick.motion.velocity = [0.0, 0.0, 300.0 / 3.6];
        for _ in 0..200 {
            for (_, e) in run(&mut g, [Some(tick), None], 1).effects {
                drive.start(e);
            }
            tick.motion = drive.step(&tick.motion, true).unwrap_or(tick.motion);
        }
        assert!((tick.motion.velocity[2] - crate::drive::SLOW_FLOOR).abs() < 1e-3, "{:?}", tick.motion.velocity);
    }

    /// A turbo adds up to 0.6 m/s per tick, and there are fields on turbo blocks.
    #[test]
    fn gas_and_turbo_do_not_help_on_the_wrong_half() {
        let mut g = Game::new(2, 0).with_fire_water(fields());
        let mut drive = crate::drive::Drive::default();
        let mut tick = on(half(Element::Water));
        tick.motion.velocity = [0.0, 0.0, 300.0 / 3.6];
        for t in 0..200 {
            for (_, e) in run(&mut g, [Some(tick), None], 1).effects {
                drive.start(e);
            }
            tick.motion = drive.step(&tick.motion, true).unwrap_or(tick.motion);
            tick.motion.velocity[2] += 0.6;
            assert!(t < 150 || tick.motion.velocity[2] < 95.0 / 3.6, "tick {t}: {} km/h", tick.motion.velocity[2] * 3.6);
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
