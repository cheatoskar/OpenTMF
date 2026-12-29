//! Collisions (`tmf_collide::net`): the client pushes its own car at once, the server settles every hit.
//!
//! From a client: the body of its car once, then with each state what it felt. From the server: the body that counts for
//! everybody, and its decisions for the two cars concerned.

use super::{Out, ServerMode, Setup};
use crate::MAX_PLAYERS;
use crate::state::Stamped;
use crate::wire::{Reader, Wire, WireError, Writer};
use tmf_collide::Tuning;
use tmf_collide::net::{Judgement, NetTuning, Outline, Push, Referee, State, Touch};
use tmf_modes::options::CollisionOptions;
use tmf_scene::{CarBody, CarMotion, Ellipsoid, TICK_MS};

/// Contacts reported at once; a car has no more neighbours.
pub const MAX_TOUCHES: usize = 8;
/// Contacts of the far future or past say nothing (ticks).
const NEAR: u64 = 500;

const OUTLINE: u8 = 1;
const TOUCHES: u8 = 2;
const JUDGEMENT: u8 = 3;

/// Both directions; the server never gets a judgement, a client never touches.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Outline(Outline),
    Touches(Vec<Touch>),
    Judgement(Judgement),
}

fn put(w: &mut Writer, v: &[f32]) {
    v.iter().for_each(|v| { w.u32(v.to_bits()); });
}

fn get<const N: usize>(r: &mut Reader) -> Wire<[f32; N]> {
    let mut v = [0.0; N];
    for x in &mut v {
        *x = Some(f32::from_bits(r.u32()?)).filter(|x| x.is_finite() && x.abs() < 1e6).ok_or(WireError::Range)?;
    }
    Ok(v)
}

fn car(r: &mut Reader) -> Wire<u8> {
    Some(r.u8()?).filter(|c| usize::from(*c) < MAX_PLAYERS).ok_or(WireError::Range)
}

fn put_push(w: &mut Writer, p: &Push) {
    put(w, &p.velocity);
    put(w, &p.spin);
}

fn get_push(r: &mut Reader) -> Wire<Push> {
    Ok(Push { velocity: get(r)?, spin: get(r)? })
}

impl Message {
    pub fn write(&self) -> Vec<u8> {
        let mut w = Writer::new();
        match self {
            Message::Outline(o) => {
                let parts = &o.ellipsoids[..o.ellipsoids.len().min(Outline::MAX_ELLIPSOIDS)];
                w.u8(OUTLINE).u8(parts.len() as u8);
                for e in parts {
                    put(&mut w, &e.center);
                    put(&mut w, &e.radii);
                    put(&mut w, &e.rotation);
                }
                put(&mut w, &[o.body.mass]);
                put(&mut w, &o.body.inverse_inertia);
                put(&mut w, &o.body.center_of_mass);
                put(&mut w, &[o.body.max_angular_speed]);
            }
            Message::Touches(t) => {
                let t = &t[..t.len().min(MAX_TOUCHES)];
                w.u8(TOUCHES).u8(t.len() as u8);
                for t in t {
                    w.u8(t.car).u8(t.other).bytes(&t.lives).time(t.start).flag(t.hit).time(t.at);
                    put(&mut w, &t.lean);
                }
            }
            Message::Judgement(j) => {
                w.u8(JUDGEMENT).u32(j.number).time(j.tick).bytes(&j.cars).bytes(&j.lives).flag(j.lean);
                j.pushes.iter().for_each(|p| put_push(&mut w, p));
            }
        }
        w.buf
    }

    pub fn read(data: &[u8]) -> Wire<Message> {
        let mut r = Reader::new(data);
        let m = match r.u8()? {
            OUTLINE => {
                let n = Some(usize::from(r.u8()?)).filter(|n| *n <= Outline::MAX_ELLIPSOIDS).ok_or(WireError::Range)?;
                let part = |r: &mut Reader| Ok(Ellipsoid { center: get(r)?, radii: get(r)?, rotation: get(r)? });
                let ellipsoids = (0..n).map(|_| part(&mut r)).collect::<Wire<Vec<_>>>()?;
                let ([mass], inverse_inertia, center_of_mass, [max_angular_speed]) = (get(&mut r)?, get(&mut r)?, get(&mut r)?, get(&mut r)?);
                Message::Outline(Outline { ellipsoids, body: CarBody { mass, inverse_inertia, center_of_mass, max_angular_speed } })
            }
            TOUCHES => {
                let n = Some(usize::from(r.u8()?)).filter(|n| *n <= MAX_TOUCHES).ok_or(WireError::Range)?;
                let one = |r: &mut Reader| Ok(Touch { car: car(r)?, other: car(r)?, lives: r.array()?, start: r.time()?, hit: r.flag()?, at: r.time()?, lean: get(r)? });
                Message::Touches((0..n).map(|_| one(&mut r)).collect::<Wire<_>>()?)
            }
            JUDGEMENT => {
                let (number, tick, cars, lives, lean) = (r.u32()?, r.time()?, [car(&mut r)?, car(&mut r)?], r.array()?, r.flag()?);
                Message::Judgement(Judgement { number, tick, cars, lives, lean, pushes: [get_push(&mut r)?, get_push(&mut r)?] })
            }
            _ => return Err(WireError::Kind),
        };
        r.end()?;
        Ok(m)
    }
}

/// The server and every client compute with the same.
pub fn tuning(o: &CollisionOptions) -> Tuning {
    let (t, share) = (Tuning::default(), |v: u8| f64::from(v) / 100.0);
    let spin = share(o.spin);
    Tuning { restitution: share(o.bounce), spin_yaw: spin, spin_tilt: t.spin_tilt * (spin / t.spin_yaw), ..t }
}

/// A received car state as the collisions want it. `racing`: on the track and not finished.
pub fn state(player: u8, s: &Stamped, racing: bool) -> State {
    let p = &s.pose;
    State {
        car: player,
        tick: s.at_ms / u64::from(TICK_MS),
        // A restart counts like every other jump.
        life: s.life.wrapping_add(s.run.wrapping_mul(31)),
        motion: CarMotion { position: p.position, rotation: p.rotation, velocity: p.velocity, ..Default::default() },
        grounded: p.wheel_contact.iter().filter(|c| **c).count() >= 3,
        racing,
    }
}

pub fn numbers() -> String {
    format!("{:?} {:?}", Tuning::default(), NetTuning::default())
}

pub fn start(s: &Setup) -> Box<dyn ServerMode> {
    Box::new(Collisions { tuning: tuning(&s.options.collision), stadium: s.stadium, body: None, referee: None, racing: [false; MAX_PLAYERS] })
}

struct Collisions {
    stadium: bool,
    /// Of the first player who sent a possible one, the same for all.
    body: Option<Vec<u8>>,
    referee: Option<Referee>,
    tuning: Tuning,
    racing: [bool; MAX_PLAYERS],
}

impl ServerMode for Collisions {
    fn enter(&mut self, player: u8, _: &mut Out) {
        self.racing[usize::from(player)] = true;
    }

    fn leave(&mut self, player: u8, _: bool, _: &mut Out) {
        self.racing[usize::from(player)] = false;
        if let Some(r) = &mut self.referee {
            r.remove(player);
        }
    }

    fn finished(&mut self, player: u8, _: u32) {
        self.racing[usize::from(player)] = false;
    }

    fn state(&mut self, player: u8, s: &Stamped, now_ms: u64) {
        let racing = self.racing[usize::from(player)];
        if let Some(r) = &mut self.referee {
            r.state(now_ms / u64::from(TICK_MS), state(player, s, racing));
        }
    }

    fn message(&mut self, player: u8, data: &[u8], now_ms: u64, out: &mut Out) -> Wire<()> {
        let now = now_ms / u64::from(TICK_MS);
        match Message::read(data)? {
            Message::Outline(o) => {
                let shape = o.shape().ok_or(WireError::Range)?;
                if self.referee.is_none() && (!self.stadium || o.is_stadium_car()) {
                    self.referee = Some(Referee::new(shape, self.tuning, NetTuning::default()));
                    self.body = Some(data.to_vec());
                    out.all.push(data.to_vec());
                }
            }
            Message::Touches(t) => {
                let Some(r) = &mut self.referee else { return Ok(()) };
                for t in t {
                    let near = |tick: u64| tick.abs_diff(now) <= NEAR;
                    if t.car != player || t.other == player {
                        return Err(WireError::Range);
                    }
                    if near(t.at) && near(t.start) {
                        r.touch(now, t);
                    }
                }
            }
            Message::Judgement(_) => return Err(WireError::Kind),
        }
        Ok(())
    }

    fn tick(&mut self, now_ms: u64, out: &mut Out) {
        let Some(r) = &mut self.referee else { return };
        for j in r.judge(now_ms / u64::from(TICK_MS)) {
            let bytes = Message::Judgement(j).write();
            out.one.extend(j.cars.map(|c| (c, bytes.clone())));
        }
    }

    fn news(&self) -> Vec<Vec<u8>> {
        self.body.iter().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flow::Mode;
    use crate::modes::MAX_BYTES;
    use tmf_modes::objects::Course;

    #[test]
    fn the_options_are_the_numbers_of_the_collisions() {
        assert_eq!(tuning(&CollisionOptions::default()), Tuning::default());
        let t = tuning(&CollisionOptions { bounce: 60, spin: 0 });
        assert_eq!((t.restitution, t.spin_yaw, t.spin_tilt), (0.6, 0.0, 0.0));
        assert!(tuning(&CollisionOptions { bounce: 0, spin: 70 }).spin_tilt > 0.19);
    }

    fn outline(parts: usize) -> Outline {
        let e = Ellipsoid { center: [0.0, 0.5, 0.0], radii: [1.0, 0.6, 2.0], rotation: [0.0, 0.0, 0.0, 1.0] };
        Outline { ellipsoids: vec![e; parts], body: CarBody { mass: 1.0, inverse_inertia: [0.5; 3], center_of_mass: [0.0, 0.2, 0.0], max_angular_speed: 25.0 } }
    }

    #[test]
    fn everything_round_trips() {
        let touch = Touch { car: 1, other: 2, lives: [3, 4], start: 500, hit: true, at: 520, lean: [0.5, 0.0, -0.25] };
        let push = Push { velocity: [1.0, 2.0, 3.0], spin: [0.0, -1.0, 0.0] };
        let all = [
            Message::Outline(outline(Outline::MAX_ELLIPSOIDS)),
            Message::Touches(vec![touch; MAX_TOUCHES]),
            Message::Judgement(Judgement { number: 7, tick: 1 << 33, cars: [1, 2], lives: [3, 4], pushes: [push, Push::default()], lean: false }),
        ];
        for m in all {
            let b = m.write();
            assert!(b.len() <= MAX_BYTES);
            assert!((0..b.len()).all(|n| Message::read(&b[..n]).is_err()));
            assert_eq!(Message::read(&b), Ok(m));
        }
    }

    #[test]
    fn nobody_makes_the_cars_larger_than_they_are() {
        let e = |center, radii| Ellipsoid { center, radii, rotation: [0.0, 0.0, 0.0, 1.0] };
        let body = CarBody { mass: 1.0, inverse_inertia: [0.48, 0.48, 1.2], center_of_mass: [0.0, 0.44, 0.29], max_angular_speed: 100.0 };
        // Of the car's size, without being a drawing of it.
        let car = Outline { ellipsoids: vec![e([0.0, 0.58, 0.108], [1.07, 0.59, 2.04]), e([0.0, 0.58, 0.0], [0.7, 0.5, 0.977])], body };
        let huge = Outline { ellipsoids: vec![e([4.0, 0.5, 0.0], [4.0, 0.6, 4.0]), e([-4.0, 0.5, 0.0], [4.0, 0.6, 4.0])], body };
        let hollow = Outline { ellipsoids: vec![e([0.0, 0.58, 0.108], [1.07, 0.05, 2.04]), e([0.0, 0.58, 0.0], [0.05, 0.59, 0.05])], body };
        // Pushes of two cars that pass each other with twelve metres between them.
        let pushes = |stadium: bool, all: &[&Outline]| {
            let mut m = start(&Setup { session: Mode::Cup, course: &Course::default(), options: Default::default(), start_ms: 0, seed: 1, stadium, walls: None, teams: None });
            let mut out = Out::default();
            (0..2).for_each(|p| m.enter(p, &mut out));
            all.iter().for_each(|o| m.message(0, &Message::Outline((*o).clone()).write(), 0, &mut out).unwrap());
            for ms in (0..4000u64).step_by(10) {
                for p in 0..2u8 {
                    let way = if p == 0 { 1.0 } else { -1.0 };
                    let mut s = Stamped { at_ms: ms, ..Default::default() };
                    s.pose.position = [6.0 * way, 0.0, way * (ms as f32 / 1000.0 - 2.0) * 30.0];
                    s.pose.velocity = [0.0, 0.0, 30.0 * way];
                    s.pose.rotation = [0.0, 0.0, 0.0, 1.0];
                    s.pose.wheel_contact = [true; 4];
                    m.state(p, &s, ms + 20);
                }
                m.tick(ms + 20, &mut out);
            }
            (out.one.len(), m.news())
        };
        let own = vec![Message::Outline(car.clone()).write()];
        assert_eq!(pushes(true, &[&huge, &hollow, &car]), (0, own), "the first one that can be true");
        assert!(pushes(true, &[&huge, &hollow]).1.is_empty());
        assert!(pushes(false, &[&huge]).0 > 0, "what it would do");
    }

    #[test]
    fn one_body_for_all_and_nobody_speaks_for_another() {
        let mut m = start(&Setup { session: Mode::Cup, course: &Course::default(), options: Default::default(), start_ms: 0, seed: 1, stadium: false, walls: None, teams: None });
        let mut out = Out::default();
        let mut huge = outline(1);
        huge.body.mass = 1e6;
        assert!(m.message(0, &Message::Outline(huge).write(), 5, &mut out).is_err());
        let first = Message::Outline(outline(1)).write();
        m.message(0, &first, 5, &mut out).unwrap();
        m.message(1, &Message::Outline(outline(2)).write(), 5, &mut out).unwrap();
        assert_eq!((out.all, m.news()), (vec![first.clone()], vec![first]));
        let t = Touch { car: 1, other: 2, lives: [0; 2], start: 0, hit: true, at: 0, lean: [0.0; 3] };
        assert!(m.message(0, &Message::Touches(vec![t]).write(), 5, &mut Out::default()).is_err());
        assert!(m.message(1, &Message::Touches(vec![t]).write(), 5, &mut Out::default()).is_ok());
    }
}
