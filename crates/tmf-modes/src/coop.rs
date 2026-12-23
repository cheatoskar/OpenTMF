//! Co-op: plates switch channels, gates are open while their channel is on, and a join waits until everyone is there.
//! The race counts when all have finished.
//!
//! Nobody is locked in for good, and no gate closes on a car:
//! * a gate is closed for each car on its own, and only once the car is clear of it;
//! * who has driven through a gate need not do it again after a respawn, up to the next checkpoint;
//! * after three respawns ([`CoopOptions::help_after`]) without getting on, the gates are open for that player until the
//!   next checkpoint or gate;
//! * with fewer than two cars in the race every gate is open.

use crate::math::{self, V3};
use crate::objects::{Object, Objects, Press, Spot};
use crate::options::CoopOptions;
use crate::race::{Race, Seat};
use crate::{Effect, Event, Outcome, TICK_S, View};

/// Heights of the car's middle above a plate at which it stands on it.
const ON_PLATE: [f32; 2] = [-1.0, 3.0];
/// Depth of a gate; it goes this far into the ground as well, so that no gap is left on uneven road.
pub const GATE_DEPTH: f32 = 1.0;
/// Room between the middle of a car and a gate that closes, and how far ahead of the car it is looked for. The effect
/// comes [`crate::lockstep::DELAY`] ticks later.
const CLEAR: f32 = 4.0;
const CLEAR_S: f32 = 0.4;
/// The same for a car that was put there: a checkpoint may be close to a gate.
const CLEAR_PLACED: f32 = 3.0;

#[derive(Clone, Copy, Debug)]
struct Area {
    spot: Spot,
    /// Across the heading and along it.
    size: [f32; 2],
    channel: u8,
}

impl Area {
    /// The car's way in this tick touches the area; a fast car presses a plate for one tick.
    fn touched(&self, seat: &Seat) -> bool {
        let Some(p) = seat.now.filter(|p| seat.racing() && p.wheels_down() > 0) else { return false };
        let half = [0.5 * self.size[0], 0.5 * self.size[1]];
        crosses(self.spot.local(seat.before), self.spot.local(p.motion.position), [-half[0], ON_PLATE[0], -half[1]], [half[0], ON_PLATE[1], half[1]])
    }
}

/// Whether the way from `a` to `b` touches the box.
fn crosses(a: V3, b: V3, low: V3, high: V3) -> bool {
    let (mut from, mut to) = (0.0f32, 1.0f32);
    for i in 0..3 {
        let way = b[i] - a[i];
        if way == 0.0 {
            if a[i] < low[i] || a[i] > high[i] {
                return false;
            }
            continue;
        }
        let (x, y) = ((low[i] - a[i]) / way, (high[i] - a[i]) / way);
        from = from.max(x.min(y));
        to = to.min(x.max(y));
    }
    from <= to
}

#[derive(Clone, Copy, Debug)]
struct Plate {
    area: Area,
    press: Press,
    cars: u8,
    latched: bool,
    here: u8,
}

#[derive(Clone, Copy, Debug)]
struct Join {
    area: Area,
    here: u8,
    done: bool,
}

/// A gate as a box in the world: middle, horizontal direction, half of width, height and depth.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GateBox {
    pub center: V3,
    pub forward: V3,
    pub half: V3,
}

#[derive(Clone, Copy, Debug)]
struct Gate {
    spot: Spot,
    width: f32,
    height: f32,
    channel: u8,
}

impl Gate {
    fn shape(&self) -> GateBox {
        let half = 0.5 * (self.height + GATE_DEPTH);
        let mut center = self.spot.ground;
        center[1] += half - GATE_DEPTH;
        GateBox { center, forward: self.spot.forward(), half: [0.5 * self.width, half, 0.5 * GATE_DEPTH] }
    }

    fn distance(&self, p: V3) -> f32 {
        let l = self.spot.local(p);
        let out = |v: f32, low: f32, high: f32| (low - v).max(v - high).max(0.0);
        let w = 0.5 * self.width;
        math::length([out(l[0], -w, w), out(l[1], -GATE_DEPTH, self.height), out(l[2], -0.5 * GATE_DEPTH, 0.5 * GATE_DEPTH)])
    }

    fn passed(&self, seat: &Seat, at: V3) -> bool {
        let (a, b) = (self.spot.local(seat.before), self.spot.local(at));
        let w = 0.5 * self.width + 1.0;
        a[2] * b[2] <= 0.0 && a[2] != b[2] && crosses(a, b, [-w, -GATE_DEPTH, -0.01], [w, self.height + 1.0, 0.01])
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Car {
    /// Gates that are closed for this car.
    solid: u64,
    /// What its simulation was told last.
    sent: Option<u64>,
    /// Gates it went through since its last checkpoint.
    passed: u64,
    /// Respawns since it last got on.
    lost: u32,
}

#[derive(Clone, Debug)]
pub struct Coop {
    plates: Vec<Plate>,
    joins: Vec<Join>,
    gates: Vec<Gate>,
    cars: Vec<Car>,
    /// Channels that are on.
    on: u64,
    /// Cars in the race.
    racing: u8,
    /// Respawns until the gates open for a player, `None` = never.
    help_after: Option<u32>,
}

/// The gates of a track in the order of their bits.
pub fn gate_boxes(objects: &Objects) -> Vec<GateBox> {
    gates(objects).map(|g| g.shape()).collect()
}

fn gates(objects: &Objects) -> impl Iterator<Item = Gate> {
    objects.iter().filter_map(|o| match *o {
        Object::Gate { spot, width, height, channel } => Some(Gate { spot, width, height, channel }),
        _ => None,
    })
}

impl Coop {
    pub fn new(players: usize, objects: &Objects, options: &CoopOptions) -> Coop {
        let (mut plates, mut joins) = (Vec::new(), Vec::new());
        for o in objects.iter() {
            match *o {
                Object::Plate { spot, width, depth, channel, press, cars } => {
                    plates.push(Plate { area: Area { spot, size: [width, depth], channel }, press, cars, latched: false, here: 0 });
                }
                Object::Join { spot, width, depth, channel } => {
                    joins.push(Join { area: Area { spot, size: [width, depth], channel }, here: 0, done: false });
                }
                _ => {}
            }
        }
        Coop { plates, joins, gates: gates(objects).collect(), cars: vec![Car::default(); players], on: 0, racing: 0, help_after: options.limit() }
    }

    pub fn reset(&mut self) {
        self.cars.fill(Car::default());
        self.plates.iter_mut().for_each(|p| (p.latched, p.here) = (false, 0));
        self.joins.iter_mut().for_each(|j| (j.done, j.here) = (false, 0));
        self.on = 0;
    }

    pub fn restart(&mut self, k: usize) {
        self.cars[k] = Car::default();
    }

    /// Channels first, from all cars; then the gates of each car.
    pub fn tick(&mut self, race: &Race, out: &mut Outcome) {
        self.racing = race.seats.iter().filter(|s| s.racing()).count() as u8;
        let racing = self.racing;
        let count = |a: &Area| race.seats.iter().filter(|s| a.touched(s)).count() as u8;
        self.on = 0;
        for p in &mut self.plates {
            p.here = count(&p.area);
            let pressed = p.here >= needed(p.cars, racing);
            p.latched |= pressed && p.press == Press::Latch;
            if pressed || p.latched {
                self.on |= 1 << p.area.channel;
            }
        }
        for (i, j) in self.joins.iter_mut().enumerate() {
            j.here = count(&j.area);
            if !j.done && racing > 0 && j.here >= racing {
                j.done = true;
                out.events.push(Event::Together { join: i });
            }
            if j.done {
                self.on |= 1 << j.area.channel;
            }
        }
        for (k, (car, seat)) in self.cars.iter_mut().zip(&race.seats).enumerate() {
            let Some(p) = seat.now else { continue };
            let at = p.motion.position;
            if seat.passed {
                (car.passed, car.lost) = (0, 0);
            }
            if seat.respawned {
                car.lost += 1;
                if Some(car.lost) == self.help_after {
                    out.events.push(Event::Freed { player: k });
                }
            }
            let ahead = math::add(at, math::scale(p.motion.velocity, CLEAR_S));
            let mut solid = 0;
            let free = !seat.racing() || racing < 2 || self.help_after.is_some_and(|n| car.lost >= n);
            for (i, g) in self.gates.iter().enumerate() {
                let bit = 1 << i;
                if !seat.jumped && g.passed(seat, at) {
                    car.passed |= bit;
                    car.lost = 0;
                }
                if free || self.on & 1 << g.channel != 0 || car.passed & bit != 0 {
                    continue;
                }
                let stays = car.solid & bit != 0 && !(seat.jumped && g.distance(at) < CLEAR_PLACED);
                // The way ahead in steps of at most half the room, so that none is between two looks.
                let steps = (math::distance(at, ahead) / (0.5 * CLEAR)).ceil().min(64.0) as u32;
                let clear = || (0..=steps).all(|s| {
                    let share = s as f32 / steps.max(1) as f32;
                    g.distance(math::add(at, math::scale(math::sub(ahead, at), share))) >= CLEAR
                });
                let placed = seat.jumped && g.distance(at) >= CLEAR_PLACED;
                if stays || placed || clear() {
                    solid |= bit;
                }
            }
            car.solid = solid;
            if car.sent != Some(solid) {
                car.sent = Some(solid);
                out.effects.push((k, Effect::Blocks(solid)));
            }
        }
    }

    pub fn view(&self, race: &Race, v: &mut View) {
        v.plates = self.plates.iter().map(|p| self.on & 1 << p.area.channel != 0).collect();
        v.joins = self.joins.iter().map(|j| j.done).collect();
        for (k, c) in v.cars.iter_mut().enumerate() {
            c.closed = self.cars[k].solid;
            // Where it waits for others: how many are there, and how many it takes.
            let waits = |a: &Area, here: u8, needed: u8| (here < needed && a.touched(&race.seats[k])).then_some((here, needed));
            let plate = self.plates.iter().filter(|p| !p.latched).find_map(|p| waits(&p.area, p.here, needed(p.cars, self.racing)));
            c.waits = plate.or_else(|| self.joins.iter().filter(|j| !j.done).find_map(|j| waits(&j.area, j.here, self.racing)));
            // Right in front of a closed gate.
            let at = race.seats[k].position();
            c.at_gate = at.is_some_and(|p| self.gates.iter().enumerate().any(|(i, g)| c.closed & 1 << i != 0 && g.distance(p) < AT_GATE));
        }
    }
}

/// So close to a closed gate the player is told.
const AT_GATE: f32 = 25.0;

/// A plate never asks for more cars than still drive.
fn needed(cars: u8, racing: u8) -> u8 {
    cars.min(racing).max(1)
}

const _: () = assert!(CLEAR_S > 10.0 * crate::lockstep::DELAY as f32 * TICK_S);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::Course;
    use crate::{End, Game, PlayerTick};
    use tmf_scene::CarMotion;

    /// A plate at z = 50 for the gate at z = 100, a plate behind it at z = 130, a join at z = 200 for the gate at z = 230.
    const SECTION: &str = "opentmf-mode 1\nplate 10 0 50 0 6 6 1 hold\ngate 0 0 100 0 16 4 1\nplate 0 0 130 0 6 6 1 hold\n\
        join 0 0 200 0 16 12 2\ngate 0 0 230 0 16 4 2\nplate 0 0 300 0 8 8 3 latch 2\ngate 0 0 340 0 16 4 3\n";

    /// The example of, on nine `StadiumRoadMain` of B01-Race.
    const B01: &str = "opentmf-mode 1\n\
        needs coop collision\n\
        # B01-Race, finish straight, driven towards -Z\n\
        plate 948 33.34 352 180 5 6 1 hold\n\
        gate 944 33.34 304 180 21 5 1\n\
        plate 940 33.34 272 180 5 6 1 hold\n\
        join 944 33.34 208 180 21 16 2\n\
        gate 944 33.34 176 180 21 5 2";

    #[test]
    fn the_example_can_only_be_passed_by_two() {
        let objects = Course::parse(B01).unwrap().objects;
        let mut game = Game::new(2, 1).with_coop(&objects);
        let mut closed = |cars: [(f32, f32); 2]| {
            let cars = cars.map(|(x, z)| {
                let motion = CarMotion { position: [x, 33.8, z], rotation: [0.0, 1.0, 0.0, 0.0], ..Default::default() };
                Some(PlayerTick { motion, ground: [Some(16); 4], ..Default::default() })
            });
            // Standing still, the second tick sees no jump.
            game.tick(&cars, &mut Outcome::default());
            game.tick(&cars, &mut Outcome::default());
            [game.view().cars[0].closed, game.view().cars[1].closed]
        };
        assert_eq!(closed([(944.0, 400.0), (944.0, 390.0)]), [3, 3]);
        assert_eq!(closed([(948.0, 352.0), (944.0, 320.0)]), [2, 2], "one holds it open for the other");
        assert_eq!(closed([(944.0, 330.0), (940.0, 272.0)]), [2, 2], "and the other from behind it");
        assert_eq!(closed([(941.0, 208.0), (944.0, 240.0)])[0] & 2, 2);
        assert_eq!(closed([(941.0, 208.0), (947.0, 210.0)]).map(|c| c & 2), [0, 0]);
    }

    fn at(x: f32, z: f32, v: f32) -> PlayerTick {
        let motion = CarMotion { position: [x, 0.5, z], rotation: [0.0, 0.0, 0.0, 1.0], velocity: [0.0, 0.0, v], ..Default::default() };
        PlayerTick { motion, ground: [Some(16); 4], ..Default::default() }
    }

    struct Track {
        game: Game,
        cars: Vec<PlayerTick>,
        solid: Vec<u64>,
        events: Vec<Event>,
    }

    impl Track {
        fn new(cars: &[PlayerTick]) -> Track {
            let objects = Course::parse(SECTION).unwrap().objects;
            Track { game: Game::new(cars.len(), 1).with_coop(&objects), cars: cars.to_vec(), solid: vec![0; cars.len()], events: Vec::new() }
        }

        /// Cars roll on; a closed gate is told, not obeyed.
        fn run(&mut self, ticks: u32) {
            for _ in 0..ticks {
                let mut out = Outcome::default();
                self.game.tick(&self.cars.iter().copied().map(Some).collect::<Vec<_>>(), &mut out);
                for (k, e) in out.effects {
                    if let Effect::Blocks(b) = e {
                        self.solid[k] = b;
                    }
                }
                self.events.extend(out.events);
                for c in &mut self.cars {
                    c.motion.position[2] += c.motion.velocity[2] * TICK_S;
                }
            }
        }

        fn put(&mut self, k: usize, x: f32, z: f32) {
            self.cars[k].motion.position = [x, 0.5, z];
        }

        fn respawn(&mut self, k: usize, z: f32) {
            self.put(k, 0.0, z);
            self.cars[k].respawns += 1;
            self.run(1);
        }
    }

    #[test]
    fn one_holds_the_plate_for_the_other_and_is_let_in_from_behind() {
        let mut t = Track::new(&[at(10.0, 0.0, 0.0), at(0.0, 60.0, 0.0)]);
        t.run(1);
        assert_eq!(t.solid, [0b111, 0b111], "all closed for both");
        t.put(0, 10.0, 50.0);
        t.run(2);
        assert_eq!(t.solid, [0b110, 0b110], "the plate opens the gate");
        t.cars[1].motion.velocity[2] = 50.0;
        t.run(120);
        assert!(t.cars[1].motion.position[2] > 110.0);
        t.cars[1].motion.velocity[2] = 0.0;
        t.put(0, 10.0, 60.0);
        t.run(2);
        assert_eq!(t.solid, [0b111, 0b110], "closed again, but not for the one who is through");
        t.put(1, 0.0, 130.0);
        t.run(2);
        assert_eq!(t.solid[0], 0b110, "the second plate lets the other in");
    }

    #[test]
    fn a_gate_never_closes_on_a_car() {
        // Closing at every moment of a drive through at 400 km/h and at walking speed.
        for v in [2.0, 111.0] {
            for leave in 0..60 {
                let z = 100.0 - v * 0.01 * (leave as f32 + 5.0);
                let mut t = Track::new(&[at(10.0, 50.0, 0.0), at(0.0, z - 8.0, v)]);
                t.put(1, 0.0, z);
                t.run(leave + 1);
                t.put(0, 10.0, 70.0);
                for _ in 0..400 {
                    t.run(1);
                    let p = t.cars[1].motion.position[2];
                    if (p - 100.0).abs() < 3.0 {
                        assert_eq!(t.solid[1] & 1, 0, "{v} m/s, closed at {p}");
                    }
                }
            }
        }
    }

    #[test]
    fn everyone_together_opens_the_join_for_good() {
        let mut t = Track::new(&[at(0.0, 200.0, 0.0), at(0.0, 150.0, 0.0)]);
        t.run(2);
        assert_eq!(t.solid[0] & 0b10, 0b10);
        assert_eq!(t.game.view().cars[0].waits, Some((1, 2)));
        t.put(1, 3.0, 203.0);
        t.run(2);
        assert_eq!(t.solid[0] & 0b10, 0);
        assert!(t.events.contains(&Event::Together { join: 0 }));
        t.put(0, 0.0, 150.0);
        t.put(1, 0.0, 150.0);
        t.run(2);
        assert_eq!([t.solid[0] & 0b10, t.solid[1] & 0b10], [0, 0]);
    }

    #[test]
    fn a_latch_for_two_needs_both_at_once_and_stays() {
        let mut t = Track::new(&[at(0.0, 300.0, 0.0), at(0.0, 280.0, 0.0)]);
        t.run(2);
        assert_eq!(t.solid[0] & 0b100, 0b100);
        t.put(1, 2.0, 298.0);
        t.run(1);
        t.put(1, 2.0, 280.0);
        t.run(3);
        assert_eq!(t.solid[0] & 0b100, 0);
    }

    #[test]
    fn a_car_at_full_speed_still_presses_a_plate() {
        // 277 m/s: 2.8 m per tick, so a 0.5 m deep plate lies between two of them.
        let a = Area { spot: Spot { ground: [0.0, 0.0, 1.0], heading: 0.0 }, size: [4.0, 0.5], channel: 0 };
        let seat = Seat { now: Some(at(0.0, 2.8, 277.0)), before: [0.0, 0.5, 0.0], ..Seat::default() };
        assert!(a.touched(&seat));
        assert!(!a.touched(&Seat { before: [9.0, 0.5, 0.0], now: Some(at(9.0, 2.8, 277.0)), ..Seat::default() }), "beside it");
        let mut air = at(0.0, 2.8, 277.0);
        air.ground = [None; 4];
        assert!(!a.touched(&Seat { now: Some(air), ..seat }), "in the air");
    }

    #[test]
    fn who_is_left_behind_gets_free() {
        let mut t = Track::new(&[at(0.0, 60.0, 0.0), at(0.0, 150.0, 0.0)]);
        t.run(1);
        for n in 0..3 {
            assert_eq!(t.solid[0] & 1, 1, "after {n} respawns");
            t.respawn(0, 60.0);
        }
        assert_eq!(t.solid[0], 0);
        assert_ne!(t.solid[1], 0, "only for this player");
        assert!(t.events.contains(&Event::Freed { player: 0 }));
        t.cars[0].motion.velocity[2] = 50.0;
        t.run(110);
        assert_eq!(t.solid[0] & 0b11, 0b10, "through the gate it counts anew, and the gate behind stays open");
        t.cars[0].progress = 1;
        t.run(100);
        assert_eq!(t.solid[0] & 1, 1, "a checkpoint forgets the gates");
    }

    #[test]
    fn the_options_say_when_a_player_gets_free() {
        let open_after = |help_after: u8| {
            let mut t = Track::new(&[at(0.0, 60.0, 0.0), at(0.0, 150.0, 0.0)]);
            let o = crate::options::Options { coop: CoopOptions { help_after }, ..Default::default() };
            t.game = Game::new(2, 1).with_options(&o).with_coop(&Course::parse(SECTION).unwrap().objects);
            t.run(1);
            (1..=20).find(|_| {
                t.respawn(0, 60.0);
                t.solid[0] == 0
            })
        };
        assert_eq!([open_after(1), open_after(3), open_after(5), open_after(0)], [Some(1), Some(3), Some(5), None]);
    }

    #[test]
    fn alone_every_gate_is_open_and_the_team_is_over() {
        let mut t = Track::new(&[at(0.0, 60.0, 0.0), at(0.0, 60.0, 0.0)]);
        t.run(1);
        t.game.set_left(1, true);
        t.run(1);
        assert_eq!(t.solid[0], 0);
        assert_eq!(t.events.last(), Some(&Event::Over(End::Abandoned)));
        let mut t = Track::new(&[at(0.0, 60.0, 0.0), at(0.0, 60.0, 0.0)]);
        t.cars[1].finish_ms = Some(40_000);
        t.run(1);
        assert_eq!(t.solid, [0, 0], "nobody could help any more");
        assert_eq!(t.game.view().team_ms, None);
        t.cars[0].finish_ms = Some(41_230);
        t.run(1);
        assert_eq!(t.events, [Event::Over(End::Finished)]);
        assert_eq!(t.game.view().team_ms, Some(41_230), "the last one's time");
    }

    #[test]
    fn a_respawn_inside_a_gate_frees_the_car() {
        let mut t = Track::new(&[at(0.0, 60.0, 0.0), at(0.0, 60.0, 0.0)]);
        t.run(1);
        t.respawn(0, 100.0);
        assert_eq!(t.solid[0] & 1, 0);
        t.respawn(1, 96.0);
        assert_eq!(t.solid[1] & 1, 1, "in front of it there is no way around the plate");
    }

    #[test]
    fn a_restart_tells_the_gates_again() {
        let mut t = Track::new(&[at(0.0, 0.0, 0.0), at(0.0, 0.0, 0.0)]);
        t.run(5);
        t.solid = vec![0; 2];
        t.run(5);
        assert_eq!(t.solid, [0, 0], "told once");
        t.game.restart(0);
        t.run(2);
        assert_eq!(t.solid, [0b111, 0]);
    }

    #[test]
    fn the_seat_gives_no_advantage() {
        let cars = [at(10.0, 20.0, 9.0), at(0.0, 40.0, 14.0), at(2.0, 10.0, 30.0)];
        let run = |order: [usize; 3]| {
            let mut t = Track::new(&order.map(|i| cars[i]));
            let mut log = Vec::new();
            for _ in 0..2000 {
                t.run(1);
                let mut s = [0; 3];
                order.iter().zip(&t.solid).for_each(|(i, b)| s[*i] = *b);
                log.push(s);
            }
            log
        };
        let a = run([0, 1, 2]);
        assert!(a.iter().any(|s| s != &a[0]), "gates open and close");
        for order in [[2, 1, 0], [1, 2, 0]] {
            assert_eq!(run(order), a);
        }
    }

    #[test]
    fn a_gate_stands_in_the_ground() {
        let b = gate_boxes(&Course::parse("opentmf-mode 1\ngate 5 9 100 90 16 4 1").unwrap().objects);
        assert_eq!((b[0].center, b[0].half), ([5.0, 10.5, 100.0], [8.0, 2.5, 0.5]));
        assert!((b[0].forward[0] - 1.0).abs() < 1e-6);
    }
}
