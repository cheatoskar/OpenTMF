//! Channels of the track: 64 switches between what cars do and what moves. Plates and joins turn theirs on in the tick a
//! car is there; a `switch` works its channel out of conditions ([`crate::rule`]).
//!
//! All switches look at the same channels: those plates and joins have on now and those the switches had on a tick ago. So
//! their order in the track does not matter, and switches that ask for each other in a circle just take turns.

use crate::math::{self, V3};
use crate::doorway::{Frame, Opens};
use crate::objects::{Call, Object, Objects, Press, Spot};
use crate::coop::Coop;
use crate::cubes::Cubes;
use crate::machines::Lifts;
use crate::race::{Race, Seat};
use crate::ruleset::ModeRules;
use crate::towers::Watched;
use crate::rule::{Rule, Stay, What};
use crate::{Event, Outcome, View};

/// Heights of the car's middle above a plate at which it stands on it.
pub(crate) const ON_PLATE: [f32; 2] = [-1.0, 3.0];
/// Heights over the area of a switch that count: cars that fly over it have a speed too.
const OVER_SWITCH: [f32; 2] = [-1.0, 8.0];

#[derive(Clone, Copy, Debug)]
pub(crate) struct Area {
    pub spot: Spot,
    /// Across the heading and along it.
    pub size: [f32; 2],
    pub channel: u8,
}

impl Area {
    /// The car's way in this tick touches the area; a fast car presses a plate for one tick.
    pub fn touched(&self, seat: &Seat) -> bool {
        seat.now.is_some_and(|p| p.wheels_down() > 0) && self.crossed(seat, ON_PLATE)
    }

    fn holds(&self, foot: V3) -> bool {
        let l = self.spot.local(foot);
        l[0].abs() <= 0.5 * self.size[0] && l[2].abs() <= 0.5 * self.size[1] && l[1].abs() <= 1.0
    }

    fn crossed(&self, seat: &Seat, heights: [f32; 2]) -> bool {
        let Some(p) = seat.now.filter(|_| seat.racing()) else { return false };
        let half = [0.5 * self.size[0], 0.5 * self.size[1]];
        crosses(self.spot.local(seat.before), self.spot.local(p.motion.position), [-half[0], heights[0], -half[1]], [half[0], heights[1], half[1]])
    }
}

/// The area of a gate that opens by itself.
#[derive(Clone, Copy, Debug)]
struct Doorstep {
    frame: Frame,
    low: V3,
    high: V3,
}

/// Below the foot of a gate, for a road that rises to it, and over its top.
const AROUND_GATE: f32 = 4.0;

impl Doorstep {
    fn new(frame: Frame, height: f32, [across, before, behind]: V3) -> Doorstep {
        let high = (height + AROUND_GATE).max(OVER_SWITCH[1]);
        Doorstep { frame, low: [-0.5 * across, -AROUND_GATE, -before], high: [0.5 * across, high, behind] }
    }

    fn crossed(&self, seat: &Seat) -> bool {
        let Some(p) = seat.now.filter(|_| seat.racing()) else { return false };
        crosses(self.frame.local(seat.before), self.frame.local(p.motion.position), self.low, self.high)
    }
}

/// Whether the way from `a` to `b` touches the box.
pub(crate) fn crosses(a: V3, b: V3, low: V3, high: V3) -> bool {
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

#[derive(Clone, Copy, Debug)]
struct Switch {
    area: Area,
    judge: Judge,
}

/// Whether a rule holds, and for how long after that.
#[derive(Clone, Copy, Debug)]
struct Judge {
    rule: Rule,
    /// Ticks it stays on when its conditions no longer hold.
    left: u32,
}

impl Judge {
    /// `inside`: the car is where cars count.
    fn tick(&mut self, race: &Race, on: u64, inside: impl Fn(&Seat) -> bool) -> bool {
        let left = self.left;
        self.left = match self.rule.stay {
            _ if !self.holds(race, on, inside) => left.saturating_sub(1),
            Stay::For(t) => t + 1,
            Stay::Always => u32::MAX,
        };
        // What stays on for good never counts down.
        if self.rule.stay == Stay::Always && left == u32::MAX {
            self.left = left;
        }
        self.left > 0
    }

    fn holds(&self, race: &Race, on: u64, inside: impl Fn(&Seat) -> bool) -> bool {
        let mut each = self.rule.conditions().iter().map(|c| what_holds(c.what, race, on, &inside) != c.not);
        if self.rule.any { each.any(|h| h) } else { each.all(|h| h) }
    }
}

fn what_holds(what: What, race: &Race, on: u64, inside: impl Fn(&Seat) -> bool) -> bool {
    let here = || race.seats.iter().filter(|s| inside(s));
    match what {
        What::On(c) => on & 1 << c != 0,
        What::Speed { least, most } => here().any(|s| {
            let v = s.now.map_or(0.0, |p| 3.6 * math::length(p.motion.velocity));
            v >= f32::from(least) && v <= f32::from(most)
        }),
        What::Cars { least, most } => {
            // Never more than still drive, as with a plate.
            let least = if least == 0 { 0 } else { needed(least, racing(race)) };
            (usize::from(least)..=usize::from(most.max(least))).contains(&here().count())
        }
        What::After(t) => race.tick >= u64::from(t),
        What::Before(t) => race.tick < u64::from(t),
        What::Beat { on, off } => beats(race.tick, on, off),
        What::Checkpoint(n) => race.seats.iter().any(|s| !s.left && s.progress >= u32::from(n)),
    }
}

fn beats(tick: u64, on: u32, off: u32) -> bool {
    tick % (u64::from(on) + u64::from(off)).max(1) < u64::from(on)
}

/// Cars in the race.
pub(crate) fn racing(race: &Race) -> u8 {
    race.seats.iter().filter(|s| s.racing()).count() as u8
}

/// A plate never asks for more cars than still drive.
fn needed(cars: u8, racing: u8) -> u8 {
    cars.min(racing).max(1)
}

#[derive(Clone, Debug)]
pub struct Signals {
    plates: Vec<Plate>,
    joins: Vec<Join>,
    switches: Vec<Switch>,
    /// By the bits of the gates; `None`: it asks its channel.
    doors: Vec<Option<(Doorstep, Judge)>>,
    opened: u64,
    on: u64,
    /// By switches alone.
    switched: u64,
    racing: u8,
}

impl Signals {
    pub fn new(objects: &Objects) -> Signals {
        let mut s = Signals { plates: Vec::new(), joins: Vec::new(), switches: Vec::new(), doors: Vec::new(), opened: 0, on: 0, switched: 0, racing: 0 };
        for o in objects.iter() {
            match *o {
                Object::Plate { spot, width, depth, channel, press, cars } => {
                    s.plates.push(Plate { area: Area { spot, size: [width, depth], channel }, press, cars, latched: false, here: 0 });
                }
                Object::Join { spot, width, depth, channel } => {
                    s.joins.push(Join { area: Area { spot, size: [width, depth], channel }, here: 0, done: false });
                }
                Object::Switch { spot, width, depth, channel, rule } => {
                    s.switches.push(Switch { area: Area { spot, size: [width, depth], channel }, judge: Judge { rule, left: 0 } });
                }
                Object::Gate { spot, height, fit, opens, .. } => {
                    let own = |Opens { area, rule }| (Doorstep::new(Frame::of(&spot, fit), height, area), Judge { rule, left: 0 });
                    s.doors.push(opens.map(own));
                }
                _ => {}
            }
        }
        s
    }

    pub fn reset(&mut self) {
        self.plates.iter_mut().for_each(|p| (p.latched, p.here) = (false, 0));
        self.joins.iter_mut().for_each(|j| (j.done, j.here) = (false, 0));
        self.switches.iter_mut().for_each(|s| s.judge.left = 0);
        self.doors.iter_mut().flatten().for_each(|(_, j)| j.left = 0);
        (self.on, self.switched, self.opened) = (0, 0, 0);
    }

    pub fn is_on(&self, channel: u8) -> bool {
        self.on & 1 << channel != 0
    }

    /// Whether gate number `i` is to be open; `channel`: the one it has.
    pub fn opens(&self, i: usize, channel: u8) -> bool {
        match self.doors.get(i) {
            Some(Some(_)) => self.opened & 1 << i != 0,
            _ => self.is_on(channel),
        }
    }

    /// Whether a lift with this call is to be at the far end.
    pub fn calls(&self, call: Call, race: &Race) -> bool {
        match call {
            Call::Channel(c) => self.is_on(c),
            Call::Beat { on, off } => beats(race.tick, on, off),
        }
    }

    pub fn tick(&mut self, race: &Race, out: &mut Outcome) {
        self.tick_with(race, &[], out);
    }

    /// `cubes`: the middles of their feet; on a plate one counts as a car.
    pub fn tick_with(&mut self, race: &Race, cubes: &[V3], out: &mut Outcome) {
        self.racing = racing(race);
        let racing = self.racing;
        let count = |a: &Area| race.seats.iter().filter(|s| a.touched(s)).count() as u8;
        let mut on = 0;
        for p in &mut self.plates {
            p.here = count(&p.area) + cubes.iter().filter(|c| p.area.holds(**c)).count() as u8;
            let pressed = p.here >= needed(p.cars, racing);
            p.latched |= pressed && p.press == Press::Latch;
            if pressed || p.latched {
                on |= 1 << p.area.channel;
            }
        }
        for (i, j) in self.joins.iter_mut().enumerate() {
            j.here = count(&j.area);
            if !j.done && racing > 0 && j.here >= racing {
                j.done = true;
                out.events.push(Event::Together { join: i });
            }
            if j.done {
                on |= 1 << j.area.channel;
            }
        }
        let seen = on | self.switched;
        self.switched = 0;
        for s in &mut self.switches {
            let area = s.area;
            if s.judge.tick(race, seen, |seat| area.crossed(seat, OVER_SWITCH)) {
                self.switched |= 1 << s.area.channel;
            }
        }
        self.on = on | self.switched;
        self.opened = 0;
        for (i, (step, judge)) in self.doors.iter_mut().enumerate().filter_map(|(i, d)| Some((i, d.as_mut()?))) {
            if judge.tick(race, self.on, |seat| step.crossed(seat)) {
                self.opened |= 1 << i;
            }
        }
    }

    pub fn view(&self, race: &Race, v: &mut View) {
        v.on = self.on;
        v.plates = self.plates.iter().map(|p| self.is_on(p.area.channel)).collect();
        v.joins = self.joins.iter().map(|j| j.done).collect();
        for (c, seat) in v.cars.iter_mut().zip(&race.seats) {
            // Where it waits for others: how many are there, and how many it takes.
            let waits = |a: &Area, here: u8, needed: u8| (here < needed && a.touched(seat)).then_some((here, needed));
            let plate = self.plates.iter().filter(|p| !p.latched).find_map(|p| waits(&p.area, p.here, needed(p.cars, self.racing)));
            c.waits = plate.or_else(|| self.joins.iter().filter(|j| !j.done).find_map(|j| waits(&j.area, j.here, self.racing)));
        }
    }
}

/// The switches of a track and what listens to them: these three are computed one after the other in the same tick.
#[derive(Clone, Debug)]
pub struct Parts {
    pub signals: Signals,
    /// The gates, whether or not they are about co-op.
    pub coop: Option<Coop>,
    pub lifts: Option<Lifts>,
    pub cubes: Option<Cubes>,
    pub towers: Option<Watched>,
}

impl ModeRules for Parts {
    fn tick(&mut self, race: &Race, out: &mut Outcome) {
        // Only the game that has the lifts tells about cubes; the others need them for their plates.
        let tells = self.lifts.is_some();
        let feet = self.cubes.as_mut().map(|c| c.tick(race, tells, out)).unwrap_or_default();
        self.signals.tick_with(race, &feet, out);
        if let Some(t) = &mut self.towers {
            t.tick(race, &self.signals, out);
        }
        if let Some(c) = &mut self.coop {
            c.tick(race, &self.signals, out);
        }
        if let Some(l) = &mut self.lifts {
            l.tick(race, &self.signals, out);
        }
    }
    fn view(&self, race: &Race, v: &mut View) {
        self.signals.view(race, v);
        // Only switches show it, and replays without machines keep the bytes that older versions read.
        if self.lifts.is_none() {
            v.on = 0;
        }
        if let Some(c) = &self.coop {
            c.view(race, v);
        }
        if let Some(l) = &self.lifts {
            l.view(v);
        }
    }
    fn restart(&mut self, k: usize) {
        self.coop.iter_mut().for_each(|c| c.restart(k));
        self.lifts.iter_mut().for_each(|l| l.restart(k));
        self.cubes.iter_mut().for_each(|c| c.restart(k));
        self.towers.iter_mut().for_each(|t| t.restart(k));
    }
    fn reset(&mut self, _: u64) {
        self.signals.reset();
        self.coop.iter_mut().for_each(Coop::reset);
        self.lifts.iter_mut().for_each(Lifts::reset);
        self.cubes.iter_mut().for_each(Cubes::reset);
        self.towers.iter_mut().for_each(Watched::reset);
    }
    fn least(&self, players: usize) -> usize {
        if self.team() { players.min(2) } else { 1 }
    }
    fn team(&self) -> bool {
        self.coop.as_ref().is_some_and(Coop::together)
    }
    fn turn(&self) -> u8 {
        1
    }
    fn copy(&self) -> Box<dyn ModeRules> {
        Box::new(self.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PlayerTick;
    use crate::objects::Course;
    use tmf_scene::CarMotion;

    fn at(x: f32, z: f32, v: f32) -> PlayerTick {
        let motion = CarMotion { position: [x, 0.5, z], rotation: [0.0, 0.0, 0.0, 1.0], velocity: [0.0, 0.0, v], ..Default::default() };
        PlayerTick { motion, ground: [Some(16); 4], ..Default::default() }
    }

    struct Board {
        signals: Signals,
        race: Race,
    }

    impl Board {
        fn new(cars: usize, text: &str) -> Board {
            Board { signals: Signals::new(&Course::parse(&format!("opentmf-mode 2\n{text}")).unwrap().objects), race: Race::new(cars) }
        }

        fn tick(&mut self, cars: &[PlayerTick]) -> u64 {
            self.race.observe(&cars.iter().copied().map(Some).collect::<Vec<_>>());
            self.signals.tick(&self.race, &mut Outcome::default());
            self.race.tick += 1;
            self.signals.on
        }

        fn at_tick(&mut self, t: u64, cars: &[PlayerTick]) -> bool {
            self.race.tick = t;
            self.tick(cars) != 0
        }
    }

    const AWAY: f32 = 500.0;

    #[test]
    fn every_condition_and_its_opposite() {
        let slow = |t: f32| at(0.0, t, 10.0);
        // Condition, a state for which it holds, one for which it does not.
        type Case = (&'static str, (u64, PlayerTick), (u64, PlayerTick));
        let cases: [Case; 8] = [
            ("speed 100 1000", (0, at(0.0, 0.0, 28.0)), (0, at(0.0, 0.0, 27.0))),
            ("speed 0 50", (0, slow(0.0)), (0, at(0.0, 0.0, 20.0))),
            ("speed 0 50", (0, slow(0.0)), (0, slow(AWAY))),
            ("cars 1 16", (0, slow(4.9)), (0, slow(5.1))),
            ("after 30", (3000, slow(0.0)), (2999, slow(0.0))),
            ("before 30", (2999, slow(0.0)), (3000, slow(0.0))),
            ("beat 2 3", (1199, slow(0.0)), (1200, slow(0.0))),
            ("checkpoint 2", (0, PlayerTick { progress: 2, ..slow(0.0) }), (0, PlayerTick { progress: 1, ..slow(0.0) })),
        ];
        for (text, yes, no) in cases {
            for not in [false, true] {
                let rule = format!("switch 0 0 0 0 10 10 7 all hold {}{text}", if not { "not " } else { "" });
                assert_eq!(Board::new(1, &rule).at_tick(yes.0, &[yes.1]), !not, "{rule}");
                assert_eq!(Board::new(1, &rule).at_tick(no.0, &[no.1]), not, "{rule}");
            }
        }
        // The lap goes on: 2 s yes, 3 s no.
        let mut b = Board::new(1, "switch 0 0 0 0 10 10 7 all hold beat 2 3");
        let on = (0..1500).filter(|t| b.at_tick(*t, &[slow(0.0)])).count();
        assert_eq!(on, 600);
    }

    /// The same rule at a gate opens it in the same tick as the switch turns its channel on.
    #[test]
    fn a_gate_asks_its_own_conditions_as_a_switch_does() {
        let cars = [at(0.0, -30.0, 10.0), at(0.0, -30.0, 60.0), at(0.0, 12.0, 0.0), at(0.0, -45.0, 60.0), at(7.0, -30.0, 60.0), PlayerTick { progress: 2, ..at(0.0, AWAY, 0.0) }];
        for rule in ["all hold speed 100 1000", "all 2 cars 1 16", "any latch cars 1 16 checkpoint 2", "all hold not on 5 cars 2 16", "all hold beat 1 1", "all hold after 1.5 before 3 on 5"] {
            // The area of the gate is 12 m wide and from 40 m in front of it to 10 m behind it.
            let text = format!("switch 0 0 -15 0 12 50 7 {rule}\ngate 0 0 0 0 12 5 1 slide\ngate 0 0 0 0 12 5 9 iris in round 0 0 opens 12 40 10 {rule}\nplate 0 0 {AWAY} 0 4 4 5 hold");
            let mut b = Board::new(2, &text);
            for t in 0..600usize {
                let on = b.tick(&[cars[t / 40 % cars.len()], cars[t / 70 % cars.len()]]);
                assert_eq!(b.signals.opens(1, 9), on & 1 << 7 != 0, "{rule} at {t}");
                assert!(!b.signals.opens(0, 1));
            }
            b.signals.reset();
            assert!(!b.signals.opens(1, 9));
        }
    }

    #[test]
    fn the_area_of_a_gate_leans_with_it() {
        // Down into a roof: in front of it is above it.
        let mut b = Board::new(1, "gate 0 20 0 0 8 8 0 iris in round 90 0 opens 8 30 5 all hold cars 1 16");
        let mut open = |y: f32, z: f32| {
            let mut c = at(0.0, z, 0.0);
            c.motion.position[1] = y;
            (0..3).for_each(|_| _ = b.tick(&[c]));
            b.signals.opens(0, 0)
        };
        assert!(open(45.0, 4.0) && open(16.0, 4.0) && !open(51.0, 4.0) && !open(14.0, 4.0) && !open(45.0, 20.0));
    }

    #[test]
    fn conditions_are_joined_by_and_or_or() {
        let on = |word: &str, z: f32, t: u64| Board::new(1, &format!("switch 0 0 0 0 10 10 7 {word} hold cars 1 16 after 1")).at_tick(t, &[at(0.0, z, 0.0)]);
        assert_eq!([on("all", 0.0, 100), on("all", 0.0, 0), on("all", AWAY, 100), on("all", AWAY, 0)], [true, false, false, false]);
        assert_eq!([on("any", 0.0, 100), on("any", 0.0, 0), on("any", AWAY, 100), on("any", AWAY, 0)], [true, true, true, false]);
    }

    #[test]
    fn a_switch_stays_on_as_long_as_it_says() {
        for (stay, ticks) in [("hold", 1), ("0.05", 6), ("latch", 100)] {
            let mut b = Board::new(1, &format!("switch 0 0 0 0 10 10 7 all {stay} speed 300 1000"));
            assert_eq!(b.tick(&[at(0.0, 0.0, 50.0)]), 0);
            let on = (0..100).filter(|i| b.tick(&[at(0.0, 0.0, if *i == 0 { 90.0 } else { 50.0 })]) != 0).count();
            assert_eq!(on, ticks, "{stay}");
            b.signals.reset();
            assert_eq!(b.tick(&[at(0.0, 0.0, 50.0)]), 0, "a new match");
        }
    }

    #[test]
    fn switches_ask_plates_at_once_and_each_other_a_tick_later() {
        let text = |order: [usize; 3]| {
            let lines = ["plate 0 0 0 0 4 4 1 hold", "switch 0 0 0 0 1 1 2 all hold on 1", "switch 0 0 0 0 1 1 3 all hold on 2"];
            order.map(|i| lines[i]).join("\n")
        };
        for order in [[0, 1, 2], [2, 1, 0]] {
            let mut b = Board::new(1, &text(order));
            assert_eq!(b.tick(&[at(0.0, 0.0, 0.0)]), 0b0110);
            assert_eq!(b.tick(&[at(0.0, 0.0, 0.0)]), 0b1110);
        }
        // Each wants the other to be off: they take turns and hang nothing.
        let mut b = Board::new(1, "switch 0 0 0 0 1 1 2 all hold not on 3\nswitch 0 0 0 0 1 1 3 all hold not on 2");
        let seen: Vec<_> = (0..4).map(|_| b.tick(&[at(0.0, 0.0, 0.0)])).collect();
        assert_eq!(seen, [0b1100, 0, 0b1100, 0]);
    }

    #[test]
    fn cars_are_counted_but_never_more_asked_for_than_drive() {
        let text = "switch 0 0 0 0 10 10 7 all hold cars 2 16";
        let (here, away) = (at(0.0, 0.0, 0.0), at(0.0, AWAY, 0.0));
        assert_eq!(Board::new(2, text).tick(&[here, away]), 0);
        assert_ne!(Board::new(2, text).tick(&[here, here]), 0);
        assert_ne!(Board::new(1, text).tick(&[here]), 0, "alone one is enough");
        assert_ne!(Board::new(2, text).tick(&[here, PlayerTick { finish_ms: Some(1), ..away }]), 0);
        let nobody = "switch 0 0 0 0 10 10 7 all hold cars 0 0";
        assert_eq!((Board::new(1, nobody).tick(&[here]), Board::new(1, nobody).tick(&[away])), (0, 1 << 7));
        // Over the area in the air: a plate would not notice.
        let mut air = at(0.0, 0.0, 30.0);
        (air.ground, air.motion.position[1]) = ([None; 4], 5.0);
        assert_ne!(Board::new(1, "switch 0 0 0 0 10 10 7 all hold speed 100 200").tick(&[air]), 0);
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
    fn the_seat_gives_no_advantage() {
        let text = "switch 0 0 0 0 10 10 1 all 1 speed 100 1000\nswitch 0 0 50 0 10 10 2 any hold cars 2 2 checkpoint 1\nplate 0 0 80 0 9 9 3 hold 2";
        let cars = |t: u32| [at(0.0, 0.3 * t as f32 - 20.0, 30.0), at(1.0, 0.2 * t as f32 - 9.0, 20.0), PlayerTick { progress: t / 300, ..at(2.0, 80.0, 0.0) }];
        let run = |order: [usize; 3]| {
            let mut b = Board::new(3, text);
            (0..600).map(|t| b.tick(&order.map(|i| cars(t)[i]))).collect::<Vec<_>>()
        };
        let a = run([0, 1, 2]);
        assert!(a.iter().fold(0, |x, y| x | y) == 0b1110);
        assert_eq!(a, run([2, 0, 1]));
    }
}
