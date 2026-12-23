//! Clients and server with a simulated line between them. The cars slide without a track: speed changes only by the
//! drivers' accelerations and the pushes.

use tmf_collide::Tuning;
use tmf_collide::net::{Bumper, Judgement, NetTuning, Outline, Push, Referee, State, Touch};
use tmf_collide::solver::{Car, Shape, apart, solve};
use tmf_scene::{CarBody, CarMotion, Ellipsoid};

const DT: f32 = 0.01;
const IDENTITY: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const LENGTH: f32 = 4.0;
const WIDTH: f32 = 2.4;
/// First tick, as on a server that runs for a while.
const T0: u64 = 5000;
const SEEDS: u64 = 20;

fn outline() -> Outline {
    let wheel = |x: f32, z: f32| Ellipsoid { center: [x, 0.35, z], radii: [0.35; 3], rotation: IDENTITY };
    let mut ellipsoids: Vec<Ellipsoid> = [(-0.85, 1.4), (0.85, 1.4), (0.85, -1.3), (-0.85, -1.3)].map(|(x, z)| wheel(x, z)).into();
    ellipsoids.push(Ellipsoid { center: [0.0, 0.6, 0.0], radii: [0.8, 0.4, LENGTH / 2.0], rotation: IDENTITY });
    let body = CarBody { mass: 800.0, inverse_inertia: [0.0009, 0.0008, 0.003], center_of_mass: [0.0, 0.4, 0.1], max_angular_speed: 100.0 };
    Outline { ellipsoids, body }
}

fn shape() -> Shape {
    outline().shape().unwrap()
}

fn at(position: [f32; 3], velocity: [f32; 3]) -> CarMotion {
    CarMotion { position, rotation: IDENTITY, velocity, angular_velocity: [0.0; 3] }
}

trait Turned {
    /// Nose towards -Z.
    fn turned(self) -> Self;
}

impl Turned for CarMotion {
    fn turned(self) -> CarMotion {
        CarMotion { rotation: [0.0, 1.0, 0.0, 0.0], ..self }
    }
}

/// Always the same numbers.
struct Dice(u64);

impl Dice {
    /// 0 to 1.
    fn roll(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// One way between a player and the server (ms).
#[derive(Clone, Copy)]
struct Line {
    delay: f64,
    /// Up to this much more, for each packet anew.
    jitter: f64,
    loss: f64,
}

impl Line {
    /// Both players together have `ms` between them, a tenth of it more at times, and 2 % loss.
    fn between(ms: f64) -> Line {
        Line { delay: ms / 2.0, jitter: ms / 10.0 + 3.0, loss: 0.02 }
    }
}

enum Packet {
    ToServer(State, Vec<Touch>),
    State(usize, State),
    Judgement(usize, Judgement),
}

struct Player {
    bumper: Bumper,
    line: Line,
    motion: CarMotion,
    life: u8,
    racing: bool,
    drive: fn(u64) -> [f32; 3],
    /// Spin about the up axis from all pushes; the sliding cars do not turn by it.
    spin: f32,
}

struct World {
    tick: u64,
    players: Vec<Player>,
    referee: Referee,
    packets: Vec<(f64, Packet)>,
    dice: Dice,
    judged: Vec<Judgement>,
    /// Motions of all players at the start of every tick.
    log: Vec<Vec<CarMotion>>,
}

fn coast(_: u64) -> [f32; 3] {
    [0.0; 3]
}

impl World {
    fn new(cars: &[(CarMotion, fn(u64) -> [f32; 3], Line)]) -> World {
        let (t, n) = (Tuning::default(), NetTuning::default());
        let player = |(i, (motion, drive, line)): (usize, &(CarMotion, fn(u64) -> [f32; 3], Line))| Player {
            bumper: Bumper::new(i as u8, shape(), t, n),
            line: *line,
            motion: *motion,
            life: 0,
            racing: true,
            drive: *drive,
            spin: 0.0,
        };
        World {
            tick: T0,
            players: cars.iter().enumerate().map(player).collect(),
            referee: Referee::new(shape(), t, n),
            packets: Vec::new(),
            dice: Dice(0x9e37_79b9_7f4a_7c15),
            judged: Vec::new(),
            log: Vec::new(),
        }
    }

    /// Other losses and delays on the same line.
    fn seed(mut self, k: u64) -> World {
        self.dice.0 = self.dice.0.wrapping_add(k.wrapping_mul(0x5851_f42d_4c95_7f2d));
        self
    }

    fn arrival(&mut self, line: Line) -> Option<f64> {
        let (lost, more) = (self.dice.roll() < line.loss, self.dice.roll() * line.jitter);
        (!lost).then_some(self.tick as f64 * 10.0 + line.delay + more)
    }

    fn deliver(&mut self) {
        let now = self.tick as f64 * 10.0;
        let (mut due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.packets).into_iter().partition(|(t, _)| *t <= now);
        self.packets = later;
        due.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, p) in due {
            match p {
                Packet::ToServer(s, touches) => {
                    self.referee.state(self.tick, s);
                    for t in touches {
                        self.referee.touch(self.tick, t);
                    }
                    for i in (0..self.players.len()).filter(|i| *i != s.car as usize) {
                        if let Some(at) = self.arrival(self.players[i].line) {
                            self.packets.push((at, Packet::State(i, s)));
                        }
                    }
                }
                Packet::State(i, s) => self.players[i].bumper.state(self.tick, s),
                Packet::Judgement(i, j) => self.players[i].bumper.judgement(self.tick, &j),
            }
        }
    }

    fn step(&mut self) {
        self.deliver();
        let tick = self.tick;
        self.log.push(self.players.iter().map(|p| p.motion).collect());
        for i in 0..self.players.len() {
            let p = &mut self.players[i];
            let own = State { car: i as u8, tick, life: p.life, motion: p.motion, grounded: true, racing: p.racing };
            if (tick + i as u64).is_multiple_of(3) {
                let packet = Packet::ToServer(own, p.bumper.touches(tick));
                if let Some(at) = self.arrival(self.players[i].line) {
                    self.packets.push((at, packet));
                }
            }
            let p = &mut self.players[i];
            let pushed = p.bumper.step(&own);
            assert_eq!((pushed.position, pushed.rotation), (own.motion.position, own.motion.rotation), "only the speed changes");
            p.spin += pushed.angular_velocity[1] - own.motion.angular_velocity[1];
            let a = (p.drive)(tick - T0);
            p.motion.velocity = std::array::from_fn(|k| pushed.velocity[k] + a[k] * DT);
            p.motion.position = std::array::from_fn(|k| pushed.position[k] + p.motion.velocity[k] * DT);
        }
        for j in self.referee.judge(tick) {
            self.judged.push(j);
            for i in j.cars.map(usize::from) {
                // The reliable channel sends a lost one again.
                let line = self.players[i].line;
                let at = self.arrival(line).unwrap_or(tick as f64 * 10.0 + 200.0 + 3.0 * line.delay);
                self.packets.push((at, Packet::Judgement(i, j)));
            }
        }
        self.tick += 1;
    }

    fn run(&mut self, ticks: u32) {
        for _ in 0..ticks {
            self.step();
        }
    }

    fn v(&self, i: usize) -> [f32; 3] {
        self.players[i].motion.velocity
    }

    fn sum(&self, axis: usize) -> f32 {
        self.players.iter().map(|p| p.motion.velocity[axis]).sum()
    }

    fn hits(&self) -> usize {
        self.judged.iter().filter(|j| !j.lean && j.pushes[0].velocity != [0.0; 3]).count()
    }
}

/// The same hit on one computer.
fn ideal(a: CarMotion, b: CarMotion) -> [f32; 2] {
    let s = shape();
    let mut m = [a, b];
    for _ in 0..200 {
        let cars = m.map(|motion| Car { shape: &s, motion, grounded: true });
        let out = solve(&cars, &[(0, 1)], DT, &Tuning::default());
        for (m, o) in m.iter_mut().zip(out) {
            *m = CarMotion { position: std::array::from_fn(|k| o.position[k] + o.velocity[k] * DT), rotation: IDENTITY, angular_velocity: [0.0; 3], ..o };
        }
    }
    m.map(|m| m.velocity[2])
}

#[test]
fn a_hit_ends_alike_on_every_line() {
    for (name, va, vb) in [("head-on", 30.0, -30.0), ("rear-end", 50.0, 30.0), ("fast rear-end", 120.0, 60.0)] {
        // Both on the way for 0.5 s before they meet.
        let gap = LENGTH + (va - vb) * 0.5;
        let (a, b) = (at([0.05, 0.0, 0.0], [0.0, 0.0, va]), at([0.0, 0.0, gap], [0.0, 0.0, vb]));
        let want = ideal(a, b);
        for (ms, seed) in [0.0, 30.0, 60.0, 100.0].into_iter().flat_map(|ms| (0..SEEDS).map(move |k| (ms, k))) {
            let mut w = World::new(&[(a, coast, Line::between(ms)), (b, coast, Line::between(ms))]).seed(seed);
            w.run(200);
            let got = [w.v(0)[2], w.v(1)[2]];
            assert_eq!(w.hits(), 1, "{name}, {ms} ms: {:?}", w.judged);
            let bound = 0.05 * (va - vb);
            assert!(((got[1] - got[0]) - (want[1] - want[0])).abs() < bound, "{name}, {ms} ms: {got:?}, on one computer {want:?}");
            assert!((w.sum(2) - va - vb).abs() < bound, "{name}, {ms} ms: momentum {got:?}");
        }
    }
}

#[test]
fn a_long_line_weakens_the_hit_and_keeps_the_momentum() {
    let (a, b) = (at([0.05, 0.0, 0.0], [0.0, 0.0, 50.0]), at([0.0, 0.0, 14.0], [0.0, 0.0, 30.0]));
    let mut w = World::new(&[(a, coast, Line::between(150.0)), (b, coast, Line::between(150.0))]);
    w.run(300);
    assert!((w.sum(2) - 80.0).abs() < 2.0, "{:?} {:?}", w.v(0), w.v(1));
    assert!(w.v(1)[2] > 33.0, "still felt: {:?}", w.v(1));

    // Where the pushes fade, a hard hit is not stopped by the hit alone.
    for (ms, seed) in [130.0, 150.0, 170.0].into_iter().flat_map(|ms| (0..SEEDS).map(move |k| (ms, k))) {
        let (a, b) = (at([0.05, 0.0, 0.0], [0.0, 0.0, 83.0]), at([0.0, 0.0, 87.0], [0.0, 0.0, -83.0]));
        let mut w = World::new(&[(a, coast, Line::between(ms)), (b, coast, Line::between(ms))]).seed(seed);
        w.run(400);
        assert!(w.sum(2).abs() < 3.0, "{ms} ms, {seed}: {:?} {:?}", w.v(0), w.v(1));
    }

    let mut w = World::new(&[(a, coast, Line::between(300.0)), (b, coast, Line::between(300.0))]);
    w.run(300);
    assert_eq!((w.v(0)[2], w.v(1)[2]), (50.0, 30.0), "off: they drive through each other");
}

/// The one in front brakes right before the hit, which the one behind learns too late.
#[test]
fn a_wrong_guess_is_corrected() {
    fn brakes(t: u64) -> [f32; 3] {
        [0.0, 0.0, if (42..62).contains(&t) { -20.0 } else { 0.0 }]
    }
    for (ms, seed) in [30.0, 60.0, 100.0].into_iter().flat_map(|ms| (0..SEEDS).map(move |k| (ms, k))) {
        let (a, b) = (at([0.05, 0.0, 0.0], [0.0, 0.0, 50.0]), at([0.0, 0.0, LENGTH + 10.0], [0.0, 0.0, 30.0]));
        let mut w = World::new(&[(a, coast, Line::between(ms)), (b, brakes, Line::between(ms))]).seed(seed);
        w.run(200);
        assert!((w.sum(2) - 76.0).abs() < 1.5, "{ms} ms: {:?} {:?}", w.v(0), w.v(1));
        assert!(w.v(1)[2] > w.v(0)[2], "{ms} ms: apart again {:?} {:?}", w.v(0), w.v(1));
    }
}

#[test]
fn pushing_sideways_for_a_second_moves_both_and_stays_quiet() {
    fn steers(t: u64) -> [f32; 3] {
        [if (50..150).contains(&t) { 8.0 } else { 0.0 }, 0.0, 0.0]
    }
    for (ms, seed) in [0.0, 30.0, 60.0, 100.0].into_iter().flat_map(|ms| (0..SEEDS).map(move |k| (ms, k))) {
        let (a, b) = (at([0.0; 3], [0.0, 0.0, 40.0]), at([WIDTH + 0.2, 0.0, 0.0], [0.0, 0.0, 40.0]));
        let mut w = World::new(&[(a, steers, Line::between(ms)), (b, coast, Line::between(ms))]).seed(seed);
        w.run(150);
        assert!(w.v(1)[0] > 1.0, "{ms} ms: the push is felt, {:?}", w.v(1));
        // From 0.3 s after the first touch on: no shaking, no sinking in.
        for m in &w.log[100..] {
            let (gap, speed) = (m[1].position[0] - m[0].position[0], m[1].velocity[0] - m[0].velocity[0]);
            assert!(gap > WIDTH - 0.35, "{ms} ms: {gap} m between the middles");
            assert!(speed.abs() < 2.0, "{ms} ms: {speed} m/s against each other");
        }
        let turns = w.log[100..].windows(3).filter(|m| {
            let a = |k: usize| m[k + 1][1].velocity[0] - m[k][1].velocity[0];
            a(0) * a(1) < -1e-3
        });
        assert!(turns.count() < 5, "{ms} ms: shaking");
        w.run(150);
        // 8 m/s for one second, shared by two cars.
        assert!((w.sum(0) - 8.0).abs() < 1.0, "{ms} ms: momentum {:?} {:?}", w.v(0), w.v(1));
        assert!(w.v(1)[0] >= w.v(0)[0] - 0.3, "{ms} ms: {:?} {:?}", w.v(0), w.v(1));
    }
}

#[test]
fn a_push_goes_through_three_cars_in_a_row() {
    for (ms, seed) in [0.0, 30.0, 60.0, 100.0].into_iter().flat_map(|ms| (0..SEEDS).map(move |k| (ms, k))) {
        let row = [(0.0, 40.0), (LENGTH + 10.0, 20.0), (2.0 * LENGTH + 10.5, 20.0)];
        let cars = row.map(|(z, v)| (at([0.0, 0.0, z], [0.0, 0.0, v]), coast as fn(u64) -> [f32; 3], Line::between(ms)));
        let mut w = World::new(&cars).seed(seed);
        w.run(300);
        let v = [w.v(0)[2], w.v(1)[2], w.v(2)[2]];
        assert!((w.sum(2) - 80.0).abs() < 3.0, "{ms} ms: momentum {v:?}");
        assert!(v[2] > 26.0, "{ms} ms: the first one is pushed, {v:?}");
        assert!(v[0] <= v[1] + 0.5 && v[1] <= v[2] + 0.5, "{ms} ms: nobody drives into the next, {v:?}");
    }
}

/// States of a rear-end hit, as both clients would send them if nobody pushed.
fn rear_end(from: u64) -> Vec<State> {
    let state = |car: u8, tick: u64, z: f32, v: f32| State {
        car,
        tick,
        life: 0,
        motion: at([0.0, 0.0, z + v * (tick - from) as f32 * DT], [0.0, 0.0, v]),
        grounded: true,
        racing: true,
    };
    (0..20).flat_map(|k| [state(0, from + 3 * k, 0.0, 50.0), state(1, from + 3 * k + 1, LENGTH + 6.0, 30.0)]).collect()
}

fn decide(states: &[(u64, State)], until: u64) -> Vec<Judgement> {
    let mut r = Referee::new(shape(), Tuning::default(), NetTuning::default());
    let mut out = Vec::new();
    for now in T0..until {
        for (_, s) in states.iter().filter(|(at, _)| *at == now) {
            r.state(now, *s);
        }
        out.extend(r.judge(now));
    }
    out
}

#[test]
fn late_missing_repeated_and_mixed_up_states_give_the_same_decision() {
    let states = rear_end(T0);
    let plain: Vec<_> = states.iter().map(|s| (s.tick, *s)).collect();
    let want = decide(&plain, T0 + 90);
    assert_eq!(want.len(), 1, "{want:?}");
    let push = want[0].pushes.map(|p| p.velocity[2]);
    assert!(push[1] > 10.0 && (push[0] + push[1]).abs() < 1e-3, "{want:?}");

    let mut twice = plain.clone();
    twice.extend(plain.iter().map(|(t, s)| (t + 4, *s)));
    assert_eq!(decide(&twice, T0 + 90), want);
    // Every pair of states of a player swapped.
    let mixed: Vec<_> = plain.iter().enumerate().map(|(i, (t, s))| (if i / 2 % 2 == 0 { t + 4 } else { *t }, *s)).collect();
    let gappy: Vec<_> = plain.iter().enumerate().filter(|(i, _)| i % 5 != 0).map(|(_, s)| *s).collect();
    for (name, states) in [("mixed", mixed), ("gaps", gappy)] {
        let got = decide(&states, T0 + 90);
        assert_eq!(got.len(), 1, "{name}: {got:?}");
        assert!(got[0].tick.abs_diff(want[0].tick) <= 1, "{name}: {got:?}");
        assert!((got[0].pushes[1].velocity[2] - push[1]).abs() < 0.5, "{name}: {got:?}");
    }
}

#[test]
fn the_slower_line_has_no_advantage() {
    let push = |late: [u64; 2]| {
        let states: Vec<_> = rear_end(T0).iter().map(|s| (s.tick + late[s.car as usize], *s)).collect();
        let out = decide(&states, T0 + 90);
        assert_eq!(out.len(), 1, "{late:?}: {out:?}");
        out[0].pushes
    };
    assert_eq!(push([1, 8]), push([8, 1]));
}

#[test]
fn a_claim_alone_moves_nobody() {
    let mut r = Referee::new(shape(), Tuning::default(), NetTuning::default());
    let mut out = Vec::new();
    for tick in T0..T0 + 100 {
        for car in 0..2u8 {
            // Side by side, 3 m of room.
            let motion = at([f32::from(car) * (WIDTH + 3.0), 0.0, 0.0], [0.0; 3]);
            r.state(tick, State { car, tick, life: 0, motion, grounded: true, racing: true });
        }
        r.touch(tick, Touch { car: 0, other: 1, lives: [0, 0], start: T0 + 30.min(tick - T0), hit: tick >= T0 + 30, at: tick, lean: [-50.0, 0.0, 0.0] });
        out.extend(r.judge(tick));
    }
    assert!(!out.is_empty(), "the claim gets its answer");
    assert!(out.iter().all(|j| j.pushes == [Push::default(); 2]), "{out:?}");
}

#[test]
fn a_made_up_speed_does_not_hit_harder() {
    let lie = |s: &State| {
        let mut s = *s;
        if s.car == 0 {
            s.motion.velocity[2] = 270.0;
        }
        s
    };
    let states: Vec<_> = rear_end(T0).iter().map(|s| (s.tick, lie(s))).collect();
    for j in decide(&states, T0 + 90) {
        // Its way shows 50 m/s against 30.
        assert!(j.pushes.iter().all(|p| p.velocity[2].abs() < 14.0), "{j:?}");
    }
}

#[test]
fn a_decision_counts_once_and_only_for_its_life() {
    let own = State { car: 0, tick: T0, life: 3, motion: at([0.0; 3], [0.0; 3]), grounded: true, racing: true };
    let push = Push { velocity: [0.0, 0.0, 6.0], spin: [0.0; 3] };
    let back = Push { velocity: [0.0, 0.0, -6.0], spin: [0.0; 3] };
    let j = Judgement { number: 7, tick: T0, cars: [0, 1], lives: [3, 0], pushes: [push, back], lean: false };
    let end = |js: &[Judgement]| {
        let mut b = Bumper::new(0, shape(), Tuning::default(), NetTuning::default());
        let mut s = own;
        for tick in T0..T0 + 60 {
            s.tick = tick;
            s.motion = b.step(&s);
            if tick == T0 + 2 {
                js.iter().for_each(|j| b.judgement(tick, j));
            }
        }
        s.motion.velocity[2]
    };
    assert!((end(&[j]) - 6.0).abs() < 1e-4);
    assert!((end(&[j, j, Judgement { number: 8, tick: T0 + 3, ..j }]) - 6.0).abs() < 1e-4, "the same contact twice");
    assert_eq!(end(&[Judgement { lives: [2, 0], ..j }]), 0.0);
    let wild = Push { velocity: [f32::NAN, 0.0, 0.0], ..push };
    assert_eq!(end(&[Judgement { pushes: [wild, back], ..j }]), 0.0);
}

#[test]
fn cars_put_onto_each_other_are_no_obstacle_until_they_were_apart() {
    fn off(t: u64) -> [f32; 3] {
        [0.0, 0.0, if t < 100 { 10.0 } else { 0.0 }]
    }
    // The same start place.
    let still = at([0.0; 3], [0.0; 3]);
    let mut w = World::new(&[(still, off, Line::between(60.0)), (still, coast, Line::between(60.0))]);
    w.run(150);
    assert_eq!(w.v(1), [0.0; 3]);
    assert!(w.judged.is_empty(), "{:?}", w.judged);

    // Respawned onto a car it was clear of.
    let mut w = World::new(&[(at([0.0, 0.0, -20.0], [0.0; 3]), coast, Line::between(60.0)), (still, coast, Line::between(60.0))]);
    w.run(50);
    w.players[0].motion = at([0.3, 0.0, 0.5], [0.0; 3]);
    w.players[0].life += 1;
    w.run(100);
    assert_eq!((w.v(0), w.v(1)), ([0.0; 3], [0.0; 3]));
    // Away and back again: solid.
    w.players[0].motion = at([0.0, 0.0, -10.0], [0.0, 0.0, 20.0]);
    w.players[0].life += 1;
    w.run(100);
    assert!(w.v(1)[2] > 5.0, "{:?}", w.v(1));
}

#[test]
fn a_finished_car_is_no_obstacle() {
    let (a, b) = (at([0.0; 3], [0.0, 0.0, 50.0]), at([0.0, 0.0, 30.0], [0.0; 3]));
    let mut w = World::new(&[(a, coast, Line::between(60.0)), (b, coast, Line::between(60.0))]);
    w.run(10);
    w.players[1].racing = false;
    w.run(150);
    assert_eq!((w.v(0)[2], w.v(1)[2]), (50.0, 0.0));
}

#[test]
fn passing_close_by_changes_nothing() {
    let (a, b) = (at([0.0; 3], [0.0, 0.0, 80.0]), at([WIDTH + 0.5, 0.0, 60.0], [0.0, 0.0, -80.0]));
    let mut w = World::new(&[(a, coast, Line::between(100.0)), (b, coast, Line::between(100.0))]);
    w.run(200);
    assert_eq!((w.v(0)[2], w.v(1)[2]), (80.0, -80.0));
    assert!(w.judged.is_empty(), "{:?}", w.judged);
}

#[test]
fn strength_falls_with_the_delay() {
    let n = NetTuning::default();
    assert_eq!([0.0, 130.0, 165.0, 200.0, 900.0].map(|ms| n.strength(ms)), [1.0, 1.0, 0.5, 0.0, 0.0]);
}

#[test]
fn an_outline_from_the_net_is_checked() {
    let o = outline();
    assert!(o.shape().is_some());
    assert!(Outline { ellipsoids: Vec::new(), ..o.clone() }.shape().is_none());
    assert!(Outline { ellipsoids: vec![o.ellipsoids[0]; 17], ..o.clone() }.shape().is_none());
    assert!(Outline { body: CarBody { mass: 0.0, ..o.body }, ..o.clone() }.shape().is_none());
    let mut big = o;
    big.ellipsoids[0].radii[1] = f32::NAN;
    assert!(big.shape().is_none());
}

#[test]
fn the_test_cars_have_the_size_the_tests_assume() {
    let s = shape();
    let car = |p: [f32; 3]| Car { shape: &s, motion: at(p, [0.0; 3]), grounded: true };
    for (p, clear) in [([WIDTH + 0.05, 0.0, 0.0], true), ([WIDTH - 0.05, 0.0, 0.0], false), ([0.0, 0.0, LENGTH + 0.05], true), ([0.0, 0.0, LENGTH - 0.05], false)] {
        assert_eq!(apart(&car([0.0; 3]), &car(p), 0.0), clear, "{p:?}");
    }
}

/// What the drivers feel, to read: `cargo test -p tmf-collide --release --test net -- --ignored --nocapture table`.
/// The other car does something in the last 0.15 s before the hit that is not known yet on the far side.
#[test]
#[ignore = "prints a table"]
fn table() {
    type Drive = fn(u64) -> [f32; 3];
    fn brakes(t: u64) -> [f32; 3] {
        [0.0, 0.0, if (35..50).contains(&t) { -20.0 } else { 0.0 }]
    }
    fn steers(t: u64) -> [f32; 3] {
        [if (35..50).contains(&t) { 15.0 } else { 0.0 }, 0.0, 0.0]
    }
    println!("TAB case, km/h | line | pushing car forward, sideways, turn | pushed car forward, sideways, turn (km/h, degrees/s) | largest correction, runs without a hit");
    for kmh in [100.0f32, 300.0, 500.0] {
        let v = kmh / 3.6;
        let slow = 0.8 * v;
        let front = |closing: f32| LENGTH + 0.5 * closing;
        let side = 0.0872 * v;
        let cases: [(&str, CarMotion, CarMotion, Drive); 6] = [
            ("frontal, half offset", at([0.8, 0.0, 0.0], [0.0, 0.0, v]), at([0.0, 0.0, front(2.0 * v)], [0.0, 0.0, -v]).turned(), coast),
            ("frontal, other steers", at([0.4, 0.0, 0.0], [0.0, 0.0, v]), at([0.0, 0.0, front(2.0 * v)], [0.0, 0.0, -v]).turned(), steers),
            ("rear, 20 % faster", at([0.3, 0.0, 0.0], [0.0, 0.0, v]), at([0.0, 0.0, front(v - slow)], [0.0, 0.0, slow]), coast),
            ("rear, other brakes", at([0.3, 0.0, 0.0], [0.0, 0.0, v]), at([0.0, 0.0, front(v - slow)], [0.0, 0.0, slow]), brakes),
            ("side, 5 degrees", at([0.0; 3], [side, 0.0, v]), at([WIDTH + 0.5 * side, 0.0, 0.0], [0.0, 0.0, v]), coast),
            ("side, other steers off", at([0.0; 3], [side, 0.0, v]), at([WIDTH + 0.5 * side, 0.0, 0.0], [0.0, 0.0, v]), steers),
        ];
        for (name, a, b, drive) in cases {
            let own = |axis: usize| (0..200).map(|t| drive(t)[axis] * DT).sum::<f32>();
            let line = |v: [[f32; 3]; 2], turn: [f32; 2]| {
                let d = [(0, &a, 0.0), (1, &b, 1.0)].map(|(k, from, drives)| {
                    format!("{:.1} {:.1} {:.0}", (v[k][2] - from.velocity[2] - drives * own(2)) * 3.6, (v[k][0] - from.velocity[0] - drives * own(0)) * 3.6, turn[k].to_degrees())
                });
                d.join(" | ")
            };
            let s = shape();
            let (mut m, mut turn) = ([a, b], [0.0; 2]);
            for t in 0..200 {
                let out = solve(&m.map(|motion| Car { shape: &s, motion, grounded: true }), &[(0, 1)], DT, &Tuning::default());
                for (k, (m, o)) in m.iter_mut().zip(out).enumerate() {
                    turn[k] += o.angular_velocity[1];
                    let push = if k == 1 { drive(t) } else { [0.0; 3] };
                    let velocity = std::array::from_fn(|x| o.velocity[x] + push[x] * DT);
                    *m = CarMotion { position: std::array::from_fn(|x| o.position[x] + velocity[x] * DT), rotation: m.rotation, velocity, angular_velocity: [0.0; 3] };
                }
            }
            println!("TAB {name}, {kmh} | one computer | {} |", line(m.map(|m| m.velocity), turn));
            for ms in [30.0, 60.0, 100.0] {
                let (mut mean, mut spin, mut worst, mut none) = ([[0.0f32; 3]; 2], [0.0f32; 2], 0.0f32, 0);
                for seed in 0..SEEDS {
                    let mut w = World::new(&[(a, coast, Line::between(ms)), (b, drive, Line::between(ms))]).seed(seed);
                    w.run(250);
                    none += u32::from(w.hits() == 0);
                    for k in 0..2 {
                        for x in 0..3 {
                            mean[k][x] += w.v(k)[x] / SEEDS as f32;
                        }
                        spin[k] += w.players[k].spin / SEEDS as f32;
                        // What still changed after the guess.
                        let Some(first) = w.judged.iter().find(|j| !j.lean).map(|j| (j.tick - T0) as usize) else { continue };
                        let after = (first + 8).max(52);
                        let change = (0..3).map(|x| (w.v(k)[x] - w.log[after][k].velocity[x]).powi(2)).sum::<f32>().sqrt();
                        worst = worst.max(change * 3.6);
                    }
                }
                println!("TAB {name}, {kmh} | {ms} ms | {} | {worst:.1}, {none}", line(mean, spin));
            }
        }
    }
}
