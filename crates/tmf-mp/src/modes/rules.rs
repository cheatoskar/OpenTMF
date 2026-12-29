//! Items and co-op: `tmf_modes::Game`, run by the server alone. Clients drive their own car, send its states and presses
//! of the item button, and carry out the effects they are told.
//!
//! The rules want all cars at the same tick, but states are under way for different times. So the game runs a little
//! behind the session clock, as far as the slowest line needs within [`MIN_LAG_MS`] and [`MAX_LAG_MS`]. A hit is decided
//! by where the cars really were at one common time; what comes later than that drives straight on for a moment
//! (`tmf_modes::remote`).

use super::{Out, ServerMode, Setup};
use crate::MAX_PLAYERS;
use crate::state::{Stamped, get_position, put_position};
use crate::wire::{Reader, Wire, WireError, Writer};
use std::collections::VecDeque;
use std::sync::Arc;
use tmf_modes::cubes::Placed;
use tmf_modes::objects::Spot;
use tmf_modes::football::{self, BallView, Feat, PlayerView, Score};
use tmf_modes::machines::Glide;
use tmf_modes::items::{BoxSpot, Flight, Item, ItemSet, Walls};
use tmf_modes::remote::Remote;
use tmf_modes::{CarView, Effect, End, Event, Game, Outcome, PlayerTick, View};
use tmf_scene::{CarMotion, TICK_MS};

pub const MIN_LAG_MS: u64 = 60;
pub const MAX_LAG_MS: u64 = 250;
/// Room for uneven arrival on top of the measured delay.
const LAG_ROOM_MS: u64 = 15;
/// The measured delay of a player shrinks by this share with every state, so that one late packet is forgotten.
const LAG_FADE: f32 = 0.995;
/// Ticks computed in one go; after a longer standstill the rest is left out.
const MAX_STEPS: u64 = 100;
const SHOT_MS: u64 = 33;
/// Numbers of a [`Flight`], in m and m/s.
const MAX_FAR: f32 = 100_000.0;
const MAX_FAST: f32 = 2000.0;
/// Shots and traps told to the clients, by the room in one message.
const MAX_SHOTS: usize = 48;
const MAX_TRAPS: usize = 96;
const MAX_FENCES: usize = 50;
const MAX_BOXES: usize = tmf_modes::objects::MAX_ITEM_BOXES;
const MAX_JOINS: usize = tmf_modes::objects::MAX_JOINS;
const MAX_PLATES: usize = tmf_modes::objects::MAX_PLATES;
/// A decided match stays so long before the race ends.
const RESULT_MS: u64 = 10_000;
const MAX_LIFTS: usize = tmf_modes::objects::MAX_LIFTS;
/// Steps of a [`Glide`]; what does not fit the lift is cut to it by the client.
const MAX_GLIDE: i32 = 10_000_000;

/// What the server says.
#[derive(Clone, Debug, PartialEq)]
pub enum News {
    /// For the player's own car: to `tmf_modes::drive::Drive`.
    Effect(Effect),
    Event(Event),
    Car(u8, CarView),
    Boxes(Vec<bool>),
    Traps(Vec<(Item, [f32; 3])>),
    /// From end to end.
    Fences(Vec<[[f32; 3]; 2]>),
    /// Who pulls at whom.
    Tows(Vec<(usize, usize)>),
    Switches { plates: Vec<bool>, joins: Vec<bool> },
    Over { end: End, team_ms: Option<u32> },
    /// May get lost, only the newest counts. `at_ms`: session time of the second place of each.
    Shots { at_ms: u64, shots: Vec<Shot> },
    /// As the shots: only the newest counts. With the tank of everybody in percent, and who has thrust.
    Ball { at_ms: u64, ball: BallView, tanks: Vec<(Option<u8>, bool)> },
    /// Football, of everybody.
    Scores(Vec<Score>),
    /// Who plays for whom, and who only watches by their own wish.
    Teams(Vec<(Option<u8>, bool)>),
    /// Channels that are on, and lifts called to the far end.
    Machines { on: u64, lifts: u64 },
    /// Only to the shooter, by a server that does not know the track's faces; the answer is a [`Wall`].
    Flight(Flight),
}

/// What a client says: its projectile meets a wall that many ticks after it was fired. A flight only gets shorter by it,
/// so a wrong answer never gives a hit that would not have been.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wall {
    pub id: u32,
    pub ticks: u8,
}

const WALL: u8 = 1;
/// No flight has this number: a server up to 0.4.1 leaves the answer alone, a newer one learns how many items the player's program
/// knows.
const KNOWN: u32 = u32::MAX;
/// Items up to 0.4.1.
const FIRST_ITEMS: usize = 12;

impl Wall {
    /// To be said once per race, before anything else.
    pub fn known_items() -> Wall {
        Wall { id: KNOWN, ticks: Item::ALL.len() as u8 }
    }

    pub fn write(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.u8(WALL).u32(self.id).u8(self.ticks);
        w.buf
    }

    pub fn read(data: &[u8]) -> Wire<Wall> {
        let mut r = Reader::new(data);
        if r.u8()? != WALL {
            return Err(WireError::Kind);
        }
        let wall = Wall { id: r.u32()?, ticks: r.u8()? };
        r.end()?;
        Ok(wall)
    }
}

const BURNED: u8 = 3;

/// Football: what a client says of its thrust, in ticks so far. May get lost; the next one says it all again.
pub fn burned(ticks: u32) -> Vec<u8> {
    let mut w = Writer::new();
    w.u8(BURNED).u32(ticks);
    w.buf
}

const ROWS: u8 = 2;
/// Boxes in one part: 6 + 12 bytes each.
const PART: usize = 80;
/// Two clients mean the same box up to this distance: one computes with other rounding than the other.
const SAME_BOX: f32 = 0.25;

/// What a client says of a track without boxes of its own, which the server does not know: where they stand
/// (`tmf_modes::rows`), in parts that follow each other. No box at all is an answer too.
#[derive(Clone, Debug, PartialEq)]
pub struct Rows {
    /// Of all parts.
    pub total: usize,
    pub first: usize,
    pub boxes: Vec<BoxSpot>,
}

impl Rows {
    /// All parts of a report.
    pub fn write(boxes: &[BoxSpot]) -> Vec<Vec<u8>> {
        let boxes = &boxes[..boxes.len().min(MAX_BOXES)];
        let part = |first: usize| {
            let some = &boxes[first..boxes.len().min(first + PART)];
            let mut w = Writer::new();
            w.u8(ROWS).u16(boxes.len() as u16).u16(first as u16).u8(some.len() as u8);
            for b in some {
                put_position(&mut w, b.ground);
                b.up.iter().for_each(|c| { w.u8((c * 127.0).round() as i8 as u8); });
            }
            w.buf
        };
        (0..boxes.len().max(1)).step_by(PART).map(part).collect()
    }

    pub fn read(data: &[u8]) -> Wire<Rows> {
        let mut r = Reader::new(data);
        if r.u8()? != ROWS {
            return Err(WireError::Kind);
        }
        let (total, first, n) = (usize::from(r.u16()?), usize::from(r.u16()?), usize::from(r.u8()?));
        // Every part but the last is full.
        if total > MAX_BOXES || first > total || n != PART.min(total - first) || (n == 0 && total > 0) {
            return Err(WireError::Range);
        }
        let boxes = (0..n).map(|_| {
            let ground = get_position(&mut r)?;
            let up = [r.u8()?, r.u8()?, r.u8()?].map(|c| f32::from(c as i8) / 127.0);
            let length = up.iter().map(|c| c * c).sum::<f32>().sqrt();
            if !(0.98..=1.02).contains(&length) {
                return Err(WireError::Range);
            }
            Ok(BoxSpot { ground, up: up.map(|c| c / length) })
        });
        let rows = Rows { total, first, boxes: boxes.collect::<Wire<_>>()? };
        r.end()?;
        Ok(rows)
    }
}

/// What the clients say about the boxes of a track without its own.
enum Reported {
    /// Nobody is asked.
    Closed,
    Nothing,
    /// The first report; every further one has to say the same.
    Boxes(Vec<BoxSpot>),
}

pub type Shot = (Item, [f32; 3], [f32; 3]);

const EFFECT: u8 = 1;
const EVENT: u8 = 2;
const CAR: u8 = 3;
const BOXES: u8 = 4;
const TRAPS: u8 = 5;
const SWITCHES: u8 = 6;
const OVER: u8 = 7;
const SHOTS: u8 = 8;
const FENCES: u8 = 9;
const TOWS: u8 = 10;
const FLIGHT: u8 = 11;
const BALL: u8 = 12;
const MACHINES: u8 = 13;
const SCORES: u8 = 14;
const TEAMS: u8 = 15;

/// In the byte of a tank, beside percent.
const BOOSTING: u8 = 0x80;
const NO_TANK: u8 = 0x7f;
/// Beside the team.
const SITS: u8 = 0x80;
const NO_TEAM: u8 = 2;

fn put_item(w: &mut Writer, i: Item) {
    w.u8(Item::ALL.iter().position(|x| *x == i).map_or(u8::MAX, |i| i as u8));
}

fn get_item(r: &mut Reader) -> Wire<Item> {
    Item::ALL.get(usize::from(r.u8()?)).copied().ok_or(WireError::Range)
}

fn put_bits(w: &mut Writer, bits: &[bool]) {
    w.u16(bits.len() as u16);
    for b in bits.chunks(8) {
        w.u8(b.iter().enumerate().fold(0, |f, (i, on)| f | u8::from(*on) << i));
    }
}

fn get_bits(r: &mut Reader, most: usize) -> Wire<Vec<bool>> {
    let n = Some(usize::from(r.u16()?)).filter(|n| *n <= most).ok_or(WireError::Range)?;
    let b = r.bytes(n.div_ceil(8))?;
    Ok((0..n).map(|i| b[i / 8] >> (i % 8) & 1 == 1).collect())
}

fn put_f32(w: &mut Writer, v: f32) {
    w.u32(v.to_bits());
}

fn get_f32(r: &mut Reader, lo: f32, hi: f32) -> Wire<f32> {
    Some(f32::from_bits(r.u32()?)).filter(|v| (lo..=hi).contains(v)).ok_or(WireError::Range)
}

fn get_ticks(r: &mut Reader) -> Wire<u32> {
    Some(r.u32()?).filter(|t| *t <= 100_000).ok_or(WireError::Range)
}

fn put_effect(w: &mut Writer, e: &Effect) {
    match *e {
        Effect::Push { step, ticks, within } => {
            put_f32(w.u8(0), step);
            w.u32(ticks).u32(within);
        }
        Effect::Slow { step, ticks } => {
            put_f32(w.u8(1), step);
            w.u32(ticks);
        }
        Effect::SpinOut { lift, left } => { w.u8(2).flag(lift).flag(left); }
        Effect::Respawn => { w.u8(3); }
        Effect::Blocks(b) => { w.u8(4).u64(b); }
        Effect::Lift { lift, far, from } => {
            w.u8(6).u8(lift).flag(far).flag(from.is_some());
            if let Some(g) = from {
                w.u32(g.at as u32).u32(g.speed as u32);
            }
        }
        Effect::Place { spot, above } => {
            put_position(w.u8(5), spot.ground);
            put_f32(w, spot.heading);
            put_f32(w, above);
        }
        Effect::Fuel { ticks, anew } => { w.u8(7).u16(ticks).flag(anew); }
    }
}

fn get_effect(r: &mut Reader) -> Wire<Effect> {
    Ok(match r.u8()? {
        0 => Effect::Push { step: get_f32(r, 0.0, 10.0)?, ticks: get_ticks(r)?, within: get_ticks(r)? },
        1 => Effect::Slow { step: get_f32(r, 0.0, 1.0)?, ticks: get_ticks(r)? },
        2 => Effect::SpinOut { lift: r.flag()?, left: r.flag()? },
        3 => Effect::Respawn,
        4 => Effect::Blocks(r.u64()?),
        5 => Effect::Place { spot: Spot { ground: get_position(r)?, heading: get_f32(r, 0.0, 360.0)? }, above: get_f32(r, 0.0, 10.0)? },
        6 => Effect::Lift {
            lift: Some(r.u8()?).filter(|l| usize::from(*l) < MAX_LIFTS).ok_or(WireError::Range)?,
            far: r.flag()?,
            from: if r.flag()? { Some(Glide { at: get_steps(r)?, speed: get_steps(r)? }) } else { None },
        },
        7 => Effect::Fuel { ticks: Some(r.u16()?).filter(|t| *t <= football::feel::TANK).ok_or(WireError::Range)?, anew: r.flag()? },
        _ => return Err(WireError::Kind),
    })
}

fn get_steps(r: &mut Reader) -> Wire<i32> {
    Some(r.u32()? as i32).filter(|v| (-MAX_GLIDE..=MAX_GLIDE).contains(v)).ok_or(WireError::Range)
}

fn get_seat(r: &mut Reader) -> Wire<usize> {
    Some(usize::from(r.u8()?)).filter(|p| *p < MAX_PLAYERS).ok_or(WireError::Range)
}

/// `false`: not for the net (fire and water).
fn put_event(w: &mut Writer, e: &Event) -> bool {
    match *e {
        Event::Got { player, item } => put_item(w.u8(0).u8(player as u8), item),
        Event::Used { player, item } => put_item(w.u8(1).u8(player as u8), item),
        Event::NotNow { player } => { w.u8(2).u8(player as u8); }
        Event::Hit { player, by, item } => put_item(w.u8(3).u8(player as u8).u8(by as u8), item),
        Event::Blocked { player } => { w.u8(4).u8(player as u8); }
        Event::Together { join } => { w.u8(5).u8(join as u8); }
        Event::Freed { player } => { w.u8(6).u8(player as u8); }
        Event::Goal { team, by } => { w.u8(7).u8(team as u8).u8(by.map_or(u8::MAX, |k| k as u8)); }
        Event::Filled { player, big } => { w.u8(8).u8(player as u8).flag(big); }
        Event::Feat { player, feat } => { w.u8(9).u8(player as u8).u8(feat as u8); }
        Event::WrongField { .. } | Event::Over(_) | Event::Restarted => return false,
    }
    true
}

fn get_event(r: &mut Reader) -> Wire<Event> {
    Ok(match r.u8()? {
        0 => Event::Got { player: get_seat(r)?, item: get_item(r)? },
        1 => Event::Used { player: get_seat(r)?, item: get_item(r)? },
        2 => Event::NotNow { player: get_seat(r)? },
        3 => Event::Hit { player: get_seat(r)?, by: get_seat(r)?, item: get_item(r)? },
        4 => Event::Blocked { player: get_seat(r)? },
        5 => Event::Together { join: Some(usize::from(r.u8()?)).filter(|j| *j < MAX_JOINS).ok_or(WireError::Range)? },
        6 => Event::Freed { player: get_seat(r)? },
        7 => Event::Goal {
            team: Some(usize::from(r.u8()?)).filter(|t| *t < 2).ok_or(WireError::Range)?,
            by: match r.u8()? {
                u8::MAX => None,
                k => Some(usize::from(k)).filter(|k| *k < MAX_PLAYERS).ok_or(WireError::Range).map(Some)?,
            },
        },
        8 => Event::Filled { player: get_seat(r)?, big: r.flag()? },
        9 => Event::Feat { player: get_seat(r)?, feat: Feat::ALL.get(usize::from(r.u8()?)).copied().ok_or(WireError::Range)? },
        _ => return Err(WireError::Kind),
    })
}

impl News {
    fn write(&self) -> Option<Vec<u8>> {
        let mut w = Writer::new();
        match self {
            News::Effect(e) => put_effect(w.u8(EFFECT), e),
            News::Event(e) => {
                if !put_event(w.u8(EVENT), e) {
                    return None;
                }
            }
            News::Car(k, c) => {
                let flags = [c.shield, c.surge, c.spinning, c.at_gate, c.hand.is_some(), c.waits.is_some()];
                w.u8(CAR).u8(*k).u8(flags.iter().enumerate().fold(0, |f, (i, on)| f | u8::from(*on) << i));
                if let Some(i) = c.hand {
                    put_item(&mut w, i);
                }
                if let Some((here, of)) = c.waits {
                    w.u8(here).u8(of);
                }
                w.u64(c.closed);
            }
            News::Boxes(b) => put_bits(w.u8(BOXES), b),
            News::Traps(t) => {
                let t = &t[..t.len().min(MAX_TRAPS)];
                w.u8(TRAPS).u8(t.len() as u8);
                for (i, at) in t {
                    put_item(&mut w, *i);
                    put_position(&mut w, *at);
                }
            }
            News::Fences(f) => {
                let f = &f[..f.len().min(MAX_FENCES)];
                w.u8(FENCES).u8(f.len() as u8);
                f.iter().flatten().for_each(|p| put_position(&mut w, *p));
            }
            News::Tows(t) => {
                let t = &t[..t.len().min(MAX_PLAYERS)];
                w.u8(TOWS).u8(t.len() as u8);
                t.iter().for_each(|(a, b)| { w.u8(*a as u8).u8(*b as u8); });
            }
            News::Switches { plates, joins } => {
                put_bits(w.u8(SWITCHES), plates);
                put_bits(&mut w, joins);
            }
            News::Machines { on, lifts } => { w.u8(MACHINES).u64(*on).u64(*lifts); }
            News::Over { end, team_ms } => { w.u8(OVER).flag(*end == End::Finished).opt_u32(*team_ms); }
            News::Shots { at_ms, shots } => {
                let shots = &shots[..shots.len().min(MAX_SHOTS)];
                w.u8(SHOTS).time(*at_ms).u8(shots.len() as u8);
                for (i, a, b) in shots {
                    put_item(&mut w, *i);
                    put_position(&mut w, *a);
                    put_position(&mut w, *b);
                }
            }
            News::Ball { at_ms, ball: b, tanks } => {
                w.u8(BALL).time(*at_ms);
                put_position(&mut w, b.at);
                put_position(&mut w, b.before);
                b.velocity.iter().for_each(|v| put_f32(&mut w, *v));
                w.u8(b.goals[0]).u8(b.goals[1]).flag(b.golden).u32(b.clock_ms).u32(b.kickoff_ms).u32(b.pads);
                let tanks = &tanks[..tanks.len().min(MAX_PLAYERS)];
                w.u8(tanks.len() as u8);
                tanks.iter().for_each(|(t, on)| { w.u8(t.map_or(NO_TANK, |t| t.min(100)) | if *on { BOOSTING } else { 0 }); });
            }
            News::Scores(s) => {
                let s = &s[..s.len().min(MAX_PLAYERS)];
                w.u8(SCORES).u8(s.len() as u8);
                s.iter().flat_map(|s| s.0).for_each(|n| { w.u8(n); });
            }
            News::Teams(t) => {
                let t = &t[..t.len().min(MAX_PLAYERS)];
                w.u8(TEAMS).u8(t.len() as u8);
                t.iter().for_each(|(team, sits)| { w.u8(team.map_or(NO_TEAM, |t| t & 1) | if *sits { SITS } else { 0 }); });
            }
            News::Flight(f) => {
                w.u8(FLIGHT).u32(f.id).u8(f.owner as u8);
                f.at.iter().chain(&f.velocity).for_each(|v| put_f32(&mut w, *v));
            }
        }
        Some(w.buf)
    }

    pub fn read(data: &[u8]) -> Wire<News> {
        let mut r = Reader::new(data);
        let count = |r: &mut Reader, most| Some(usize::from(r.u8()?)).filter(|n| *n <= most).ok_or(WireError::Range);
        let n = match r.u8()? {
            EFFECT => News::Effect(get_effect(&mut r)?),
            EVENT => News::Event(get_event(&mut r)?),
            CAR => {
                let (k, flags) = (get_seat(&mut r)? as u8, r.u8()?);
                if flags >> 6 != 0 {
                    return Err(WireError::Range);
                }
                let on = |i: u8| flags >> i & 1 == 1;
                let hand = on(4).then(|| get_item(&mut r)).transpose()?;
                let waits = on(5).then(|| Ok((r.u8()?, r.u8()?))).transpose()?;
                News::Car(k, CarView { hand, waits, shield: on(0), surge: on(1), spinning: on(2), at_gate: on(3), element: None, closed: r.u64()?, ..CarView::default() })
            }
            BOXES => News::Boxes(get_bits(&mut r, MAX_BOXES)?),
            TRAPS => {
                let n = count(&mut r, MAX_TRAPS)?;
                News::Traps((0..n).map(|_| Ok((get_item(&mut r)?, get_position(&mut r)?))).collect::<Wire<_>>()?)
            }
            FENCES => {
                let n = count(&mut r, MAX_FENCES)?;
                News::Fences((0..n).map(|_| Ok([get_position(&mut r)?, get_position(&mut r)?])).collect::<Wire<_>>()?)
            }
            TOWS => {
                let n = count(&mut r, MAX_PLAYERS)?;
                News::Tows((0..n).map(|_| Ok((get_seat(&mut r)?, get_seat(&mut r)?))).collect::<Wire<_>>()?)
            }
            SWITCHES => News::Switches { plates: get_bits(&mut r, MAX_PLATES)?, joins: get_bits(&mut r, MAX_JOINS)? },
            MACHINES => News::Machines { on: r.u64()?, lifts: r.u64()? },
            OVER => News::Over { end: if r.flag()? { End::Finished } else { End::Abandoned }, team_ms: r.opt_u32()? },
            SHOTS => {
                let (at_ms, n) = (r.time()?, count(&mut r, MAX_SHOTS)?);
                News::Shots { at_ms, shots: (0..n).map(|_| Ok((get_item(&mut r)?, get_position(&mut r)?, get_position(&mut r)?))).collect::<Wire<_>>()? }
            }
            BALL => {
                let (at_ms, at, before) = (r.time()?, get_position(&mut r)?, get_position(&mut r)?);
                let mut speed = || get_f32(&mut r, -MAX_FAST, MAX_FAST);
                let velocity = [speed()?, speed()?, speed()?];
                let (goals, golden, clock_ms, kickoff_ms, pads) = ([r.u8()?, r.u8()?], r.flag()?, r.u32()?, r.u32()?, r.u32()?);
                let n = count(&mut r, MAX_PLAYERS)?;
                let tank = |b: u8| match b & !BOOSTING {
                    NO_TANK => Ok((None, b & BOOSTING != 0)),
                    t if t <= 100 => Ok((Some(t), b & BOOSTING != 0)),
                    _ => Err(WireError::Range),
                };
                let tanks = (0..n).map(|_| tank(r.u8()?)).collect::<Wire<_>>()?;
                News::Ball { at_ms, ball: BallView { at, before, velocity, goals, clock_ms, golden, kickoff_ms, pads }, tanks }
            }
            SCORES => {
                let n = count(&mut r, MAX_PLAYERS)?;
                News::Scores((0..n).map(|_| Ok(Score([r.u8()?, r.u8()?, r.u8()?, r.u8()?]))).collect::<Wire<_>>()?)
            }
            TEAMS => {
                let n = count(&mut r, MAX_PLAYERS)?;
                let team = |b: u8| match b & !SITS {
                    NO_TEAM => Ok((None, b & SITS != 0)),
                    t if t < NO_TEAM => Ok((Some(t), b & SITS != 0)),
                    _ => Err(WireError::Range),
                };
                News::Teams((0..n).map(|_| team(r.u8()?)).collect::<Wire<_>>()?)
            }
            FLIGHT => {
                let (id, owner) = (r.u32()?, get_seat(&mut r)?);
                let mut three = |most: f32| -> Wire<[f32; 3]> { Ok([get_f32(&mut r, -most, most)?, get_f32(&mut r, -most, most)?, get_f32(&mut r, -most, most)?]) };
                News::Flight(Flight { id, owner, at: three(MAX_FAR)?, velocity: three(MAX_FAST)? })
            }
            _ => return Err(WireError::Kind),
        };
        r.end()?;
        Ok(n)
    }

    /// Into the picture a client keeps; effects and events change nothing in it.
    pub fn apply(self, v: &mut View) {
        match self {
            News::Effect(_) | News::Event(_) | News::Flight(_) => {}
            News::Car(k, c) => {
                if v.cars.len() < MAX_PLAYERS {
                    v.cars.resize(MAX_PLAYERS, CarView::default());
                }
                let own = &mut v.cars[usize::from(k)];
                *own = CarView { team: own.team, sits: own.sits, play: own.play, ..c };
            }
            News::Boxes(b) => v.boxes = b,
            News::Traps(t) => v.traps = t,
            News::Fences(f) => v.fences = f,
            News::Tows(t) => v.tows = t,
            News::Switches { plates, joins } => (v.plates, v.joins) = (plates, joins),
            News::Machines { on, lifts } => (v.on, v.lifts) = (on, lifts),
            News::Over { end, team_ms } => (v.over, v.team_ms) = (Some(end), team_ms),
            News::Shots { shots, .. } => v.shots = shots,
            News::Ball { ball, tanks, .. } => {
                v.ball = Some(ball);
                v.cars.resize(tanks.len(), CarView::default());
                for (car, (tank, boosting)) in v.cars.iter_mut().zip(tanks) {
                    (car.play.tank, car.play.boosting) = (tank, boosting);
                }
            }
            News::Teams(t) => {
                if v.cars.len() < t.len() {
                    v.cars.resize(t.len(), CarView::default());
                }
                v.cars.iter_mut().zip(t).for_each(|(c, (team, sits))| (c.team, c.sits) = (team, sits));
            }
            News::Scores(s) => {
                if v.cars.len() < s.len() {
                    v.cars.resize(s.len(), CarView::default());
                }
                v.cars.iter_mut().zip(s).for_each(|(c, s)| c.play.score = s);
            }
        }
    }
}

pub fn items(s: &Setup) -> Box<dyn ServerMode> {
    let game = Game::new(MAX_PLAYERS, s.seed).with_options_on(&s.options, &s.course);
    // Without the track's faces a dart flies straight on, and the shooter says where the first wall is.
    let walls = s.walls.clone().map(|w| w as Arc<dyn Walls>);
    let own: Vec<_> = s.course.objects.item_boxes().collect();
    let reported = if own.is_empty() { Reported::Nothing } else { Reported::Closed };
    Rules::boxed(s, game.with_items(own, walls), reported)
}

pub fn coop(s: &Setup) -> Box<dyn ServerMode> {
    let game = Game::new(MAX_PLAYERS, s.seed).with_options(&s.options).with_coop(&s.course.objects);
    if s.course.needs("machines") && !s.course.gates_need_help() {
        return Rules::boxed_as(s, game.without_gates(), Reported::Closed, Part::NoGates);
    }
    Rules::boxed(s, game, Reported::Closed)
}

/// The gates are those of co-op if the track needs that.
pub fn machines(s: &Setup) -> Box<dyn ServerMode> {
    let game = Game::new(MAX_PLAYERS, s.seed).with_options(&s.options).with_machines(&s.course.objects, !s.course.gates_need_help());
    Rules::boxed_as(s, game, Reported::Closed, Part::Machines)
}

pub fn football(s: &Setup) -> Box<dyn ServerMode> {
    Rules::boxed(s, Game::new(MAX_PLAYERS, s.seed).with_options(&s.options).with_football_teams(&s.course.objects, s.teams.as_ref().map(|t| &t.of[..])), Reported::Closed)
}

#[derive(Clone, Copy, Default)]
struct Seat {
    here: bool,
    last: Option<Stamped>,
    finish: Option<u32>,
    delay_ms: f32,
    /// Items the program of the player knows, if it said so.
    items: usize,
    /// Thrust as the player's program counts it.
    burned: u32,
}

/// What a game says of plates, gates and lifts, when several share a track.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    /// All but what only [`Part::Machines`] says; older programs do not know it.
    Whole,
    NoGates,
    Machines,
}

struct Rules {
    game: Game,
    part: Part,
    remote: Remote,
    seats: [Seat; MAX_PLAYERS],
    start_ms: u64,
    /// Next tick of the game.
    next: u64,
    /// Runs that begin at a tick.
    restarts: VecDeque<(u64, usize)>,
    said: View,
    /// Who plays for whom and where the ball hangs is out, before the start.
    told: bool,
    shots_ms: u64,
    /// The last flight the shooter was asked about.
    asked: u32,
    /// When the match was decided.
    decided_ms: Option<u64>,
    reported: Reported,
    sits: [bool; MAX_PLAYERS],
    /// The report of a player as far as it is here; `None`: complete.
    reports: Vec<Option<Vec<BoxSpot>>>,
}

impl Part {
    fn of(self, v: View) -> View {
        // Joins and the end of the race are the business of co-op.
        if self == Part::Machines { View { joins: Vec::new(), over: None, team_ms: None, ..v } } else { View { on: 0, lifts: 0, ..v } }
    }
}

impl Rules {
    fn boxed(s: &Setup, game: Game, reported: Reported) -> Box<dyn ServerMode> {
        Rules::boxed_as(s, game, reported, Part::Whole)
    }

    fn boxed_as(s: &Setup, mut game: Game, reported: Reported, part: Part) -> Box<dyn ServerMode> {
        (0..MAX_PLAYERS).for_each(|k| game.set_left(k, true));
        let mut said = part.of(game.view());
        // Told before the first tick.
        said.cars.iter_mut().for_each(|c| c.team = None);
        Box::new(Rules {
            game,
            part,
            remote: Remote::new(MAX_PLAYERS),
            seats: [Seat::default(); MAX_PLAYERS],
            start_ms: s.start_ms,
            next: 0,
            restarts: VecDeque::new(),
            said,
            told: false,
            shots_ms: 0,
            asked: 0,
            decided_ms: None,
            reported,
            sits: s.teams.map_or([false; MAX_PLAYERS], |t| t.sits),
            reports: vec![Some(Vec::new()); MAX_PLAYERS],
        })
    }

    /// Nobody is dealt or hit by something that others cannot see.
    fn withhold(&mut self) {
        let least = self.seats.iter().filter(|s| s.here).map(|s| s.items.max(FIRST_ITEMS)).min().unwrap_or(FIRST_ITEMS);
        self.game.withhold(Item::ALL.into_iter().skip(least).fold(ItemSet::NONE, ItemSet::with));
    }

    fn lag_ms(&self) -> u64 {
        let slowest = self.seats.iter().filter(|s| s.here && s.finish.is_none()).map(|s| s.delay_ms).fold(0.0, f32::max);
        (slowest as u64 + LAG_ROOM_MS).clamp(MIN_LAG_MS, MAX_LAG_MS)
    }

    /// The first who has the track says where the boxes are. With the first who sees it otherwise they go for the rest of
    /// the race, and the checkpoints give the items: nobody can know who is right.
    fn rows(&mut self, k: usize, part: Rows) -> Wire<()> {
        if matches!(self.reported, Reported::Closed) {
            return Ok(());
        }
        let Some(have) = self.reports.get_mut(k).ok_or(WireError::Range)? else { return Ok(()) };
        if part.first != have.len() {
            return Err(WireError::Range);
        }
        have.extend(part.boxes);
        if have.len() < part.total {
            return Ok(());
        }
        let all = self.reports[k].take().unwrap_or_default();
        let same = |a: &BoxSpot, b: &BoxSpot| a.middle().iter().zip(b.middle()).all(|(a, b)| (a - b).abs() <= SAME_BOX);
        match &self.reported {
            Reported::Boxes(first) if first.len() == all.len() && first.iter().zip(&all).all(|(a, b)| same(a, b)) => {}
            Reported::Nothing if !all.is_empty() => {
                self.game.set_boxes(all.clone());
                self.reported = Reported::Boxes(all);
            }
            _ => {
                self.game.set_boxes(Vec::new());
                self.reported = Reported::Closed;
            }
        }
        Ok(())
    }

    /// Everybody sees the teams and the ball during the countdown already.
    fn tell_match(&mut self, out: &mut Out) {
        let mut v = self.part.of(self.game.view());
        let Some(ball) = v.ball else { return };
        v.cars.iter_mut().zip(self.sits).for_each(|(c, sits)| c.sits = sits);
        let tanks = v.cars.iter().map(|c| (c.play.tank, c.play.boosting)).collect();
        let teams = News::Teams(v.cars.iter().map(|c| (c.team, c.sits)).collect());
        out.all.extend([teams, News::Ball { at_ms: self.start_ms, ball, tanks }].iter().filter_map(News::write));
        self.said = v;
    }

    fn tick_of(&self, at_ms: u64) -> Option<u64> {
        Some(at_ms.checked_sub(self.start_ms)? / u64::from(TICK_MS))
    }

    /// Everything of the picture but the shots.
    fn picture(v: &View) -> Vec<News> {
        // Football has news of its own for these.
        let car = |c: &CarView| CarView { team: None, sits: false, play: PlayerView::default(), ..*c };
        let mut n: Vec<News> = v.cars.iter().enumerate().map(|(k, c)| News::Car(k as u8, car(c))).collect();
        n.extend([News::Boxes(v.boxes.clone()), News::Traps(v.traps.clone()), News::Fences(v.fences.clone()), News::Tows(v.tows.clone())]);
        n.extend([News::Switches { plates: v.plates.clone(), joins: v.joins.clone() }]);
        n.push(News::Machines { on: v.on, lifts: v.lifts });
        n.push(News::Teams(v.cars.iter().map(|c| (c.team, c.sits)).collect()));
        n.push(News::Scores(v.cars.iter().map(|c| c.play.score).collect()));
        n.extend(v.over.map(|end| News::Over { end, team_ms: v.team_ms }));
        n
    }
}

impl ServerMode for Rules {
    fn set_board(&mut self, b: &Placed) {
        self.game.set_portals(b);
    }

    fn enter(&mut self, player: u8, _: &mut Out) {
        let k = usize::from(player);
        self.seats[k].here = true;
        self.game.set_left(k, false);
        self.withhold();
    }

    fn leave(&mut self, player: u8, gone: bool, _: &mut Out) {
        let k = usize::from(player);
        self.game.set_left(k, true);
        self.remote.clear(k);
        self.seats[k].here = false;
        if gone {
            // Somebody else may get the seat.
            self.game.vacate(k);
            self.seats[k] = Seat::default();
            self.reports[k] = Some(Vec::new());
        }
        self.withhold();
    }

    fn is_over(&mut self, now_ms: u64) -> bool {
        self.game.decided() && now_ms >= *self.decided_ms.get_or_insert(now_ms) + RESULT_MS
    }

    fn sits(&mut self, player: u8, sits: bool) {
        self.sits[usize::from(player)] = sits;
        if sits {
            self.game.vacate(usize::from(player));
        }
    }

    fn result(&self) -> Option<(Option<u8>, [u32; MAX_PLAYERS])> {
        let v = self.game.view();
        let points = std::array::from_fn(|k| v.cars.get(k).map_or(0, |c| c.play.score.points()));
        self.game.decided().then(|| (self.game.winner().map(|t| t as u8), points))
    }

    fn finished(&mut self, player: u8, time_ms: u32) {
        self.seats[usize::from(player)].finish = Some(time_ms);
    }

    fn state(&mut self, player: u8, s: &Stamped, now_ms: u64) {
        let k = usize::from(player);
        let Some(tick) = self.tick_of(s.at_ms) else { return };
        let seat = &mut self.seats[k];
        if !seat.here {
            return;
        }
        seat.delay_ms = (now_ms.saturating_sub(s.at_ms) as f32).max(seat.delay_ms * LAG_FADE);
        let last = seat.last.replace(*s);
        if last.is_some_and(|l| l.run != s.run) {
            seat.finish = None;
            self.restarts.push_back((tick, k));
        }
        let p = &s.pose;
        self.remote.push(
            k,
            tick,
            PlayerTick {
                motion: CarMotion { position: p.position, rotation: p.rotation, velocity: p.velocity, ..Default::default() },
                // Which surface it is only matters for fire and water.
                ground: p.wheel_contact.map(|c| c.then_some(0)),
                progress: u32::from(s.progress),
                respawns: u32::from(s.run) << 8 | u32::from(s.respawns),
                finish_ms: self.seats[k].finish,
                button: last.is_some_and(|l| l.presses != s.presses),
                // Comes apart from the states.
                burned: 0,
            },
        );
    }

    /// Everything else is in the states. A flight that is over, or somebody else's, is left alone.
    fn message(&mut self, player: u8, data: &[u8], _: u64, _: &mut Out) -> Wire<()> {
        if data.first() == Some(&ROWS) {
            return self.rows(usize::from(player), Rows::read(data)?);
        }
        if data.first() == Some(&BURNED) {
            let mut r = Reader::new(&data[1..]);
            let ticks = r.u32()?;
            r.end()?;
            // They may arrive in another order.
            let own = &mut self.seats[usize::from(player)].burned;
            *own = ticks.max(*own);
            return Ok(());
        }
        let w = Wall::read(data)?;
        if w.id == KNOWN {
            self.seats[usize::from(player)].items = usize::from(w.ticks);
            self.withhold();
            return Ok(());
        }
        self.game.shorten_flight(usize::from(player), w.id, u32::from(w.ticks));
        Ok(())
    }

    fn tick(&mut self, now_ms: u64, out: &mut Out) {
        if !std::mem::replace(&mut self.told, true) {
            self.tell_match(out);
        }
        let Some(end) = now_ms.checked_sub(self.lag_ms()).and_then(|t| self.tick_of(t)) else { return };
        if self.next > end {
            return;
        }
        self.next = self.next.max((end + 1).saturating_sub(MAX_STEPS));
        let mut o = Outcome::default();
        while self.next <= end {
            // In the order they came; a player's runs follow each other.
            while let Some((_, k)) = self.restarts.pop_front_if(|(t, _)| *t <= self.next) {
                self.game.restart(k);
            }
            let mut cars = self.remote.at(self.next);
            cars.iter_mut().zip(&self.seats).for_each(|(c, s)| if let Some(c) = c { c.burned = s.burned });
            self.game.tick(&cars, &mut o);
            self.next += 1;
        }
        let bytes = |n: News| n.write();
        match self.part {
            Part::Whole => {}
            Part::NoGates => o.effects.retain(|(_, e)| !matches!(e, Effect::Blocks(_))),
            Part::Machines => o.events.retain(|e| !matches!(e, Event::Together { .. })),
        }
        out.one.extend(o.effects.into_iter().filter_map(|(k, e)| Some((k as u8, bytes(News::Effect(e))?))));
        out.all.extend(o.events.into_iter().filter_map(|e| bytes(News::Event(e))));
        let asked = self.asked;
        for f in self.game.flights().into_iter().filter(|f| f.id > asked) {
            self.asked = f.id;
            out.one.extend(bytes(News::Flight(f)).map(|b| (f.owner as u8, b)));
        }
        let mut v = self.part.of(self.game.view());
        v.cars.iter_mut().zip(self.sits).for_each(|(c, sits)| c.sits = sits);
        let before = Self::picture(&self.said);
        out.all.extend(Self::picture(&v).into_iter().filter(|n| !before.contains(n)).filter_map(bytes));
        if let Some(ball) = v.ball.filter(|_| now_ms >= self.shots_ms + SHOT_MS) {
            self.shots_ms = now_ms;
            // From where the ball was in the last one, so that it runs on without a gap.
            let last = self.said.ball.map_or(ball.before, |b| b.at);
            let far = (0..3).any(|i| (last[i] - ball.at[i]).abs() > 5.0);
            let before = if far { ball.before } else { last };
            let tanks = v.cars.iter().map(|c| (c.play.tank, c.play.boosting)).collect();
            out.latest = bytes(News::Ball { at_ms: self.start_ms + end * u64::from(TICK_MS), ball: BallView { before, ..ball }, tanks });
            self.said = v;
            return;
        }
        // The last picture has to say that nothing flies any more; the next ones carry it again if it gets lost.
        let flying = !v.shots.is_empty() || !self.said.shots.is_empty();
        if flying && now_ms >= self.shots_ms + SHOT_MS {
            self.shots_ms = now_ms;
            out.latest = bytes(News::Shots { at_ms: self.start_ms + end * u64::from(TICK_MS), shots: v.shots.clone() });
            self.said = v;
        } else {
            let shots = std::mem::take(&mut self.said.shots);
            let ball = self.said.ball;
            self.said = View { shots: if v.shots.is_empty() { shots } else { v.shots.clone() }, ball, ..v };
        }
    }

    fn news(&self) -> Vec<Vec<u8>> {
        let nothing = Self::picture(&View { cars: vec![CarView::default(); MAX_PLAYERS], ..Default::default() });
        Self::picture(&self.said).into_iter().filter(|n| !nothing.contains(n)).filter_map(|n| n.write()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flow::Mode;
    use crate::modes::Teams;
    use crate::state::CarPose;
    use crate::walls::Solid;
    use tmf_modes::items::ItemSet;
    use tmf_modes::objects::Course;
    use tmf_modes::options::Options;

    fn only(items: &str) -> Options {
        let mut o = Options::default();
        o.items.allow(ItemSet::parse(items).unwrap());
        o
    }

    #[test]
    fn everything_round_trips_and_nothing_shorter_is_read() {
        let car = CarView { hand: Some(Item::Oil), shield: true, spinning: true, closed: 1 << 63, waits: Some((1, 2)), ..Default::default() };
        let shot = (Item::Dart, [1.0, 2.0, 3.0], [4.0, 5.0, 6.0]);
        let all = [
            News::Effect(Effect::Push { step: 0.25, ticks: 60, within: 1000 }),
            News::Effect(Effect::Slow { step: 0.98, ticks: 30 }),
            News::Effect(Effect::SpinOut { lift: true, left: false }),
            News::Effect(Effect::Respawn),
            News::Effect(Effect::Blocks(u64::MAX)),
            News::Effect(Effect::Lift { lift: 31, far: true, from: None }),
            News::Effect(Effect::Lift { lift: 0, far: false, from: Some(Glide { at: 1599, speed: -20 }) }),
            News::Machines { on: 1 << 63, lifts: 5 },
            News::Effect(Effect::Fuel { ticks: football::feel::TANK, anew: true }),
            News::Event(Event::Filled { player: 31, big: true }),
            News::Event(Event::Feat { player: 3, feat: Feat::Shot }),
            News::Scores(vec![Score([1, 2, 3, 255]); MAX_PLAYERS]),
            News::Teams(vec![(None, true), (Some(1), false), (Some(0), true), (None, false)]),
            News::Ball { at_ms: 1234, ball: BallView { golden: true, pads: 0x3_ffff, ..BallView::default() }, tanks: vec![(None, false), (Some(100), true), (Some(0), false)] },
            News::Event(Event::Hit { player: 31, by: 0, item: Item::Comet }),
            News::Event(Event::Together { join: 15 }),
            News::Car(7, car),
            News::Boxes((0..MAX_BOXES).map(|i| i % 3 == 0).collect()),
            News::Traps(vec![(Item::Oil, [1.0, 2.0, -3.0]); MAX_TRAPS]),
            News::Fences(vec![[[1.0, 2.0, 3.0], [-1.0, 2.0, 3.5]]; MAX_FENCES]),
            News::Tows(vec![(1, 2), (3, 1)]),
            News::Switches { plates: vec![true; 9], joins: vec![false, true] },
            News::Over { end: End::Finished, team_ms: Some(65_430) },
            News::Shots { at_ms: 1 << 35, shots: vec![shot; MAX_SHOTS] },
            News::Flight(Flight { id: 7, owner: 31, at: [1.0, -2.0, 3.0], velocity: [0.0, 0.5, -90.0] }),
        ];
        for n in all {
            let b = n.write().unwrap();
            assert!(b.len() <= crate::modes::MAX_BYTES, "{n:?}");
            assert!((0..b.len()).all(|i| News::read(&b[..i]).is_err()), "{n:?}");
            assert_eq!(News::read(&b), Ok(n));
        }
        assert_eq!(News::Event(Event::WrongField { player: 1, field: 1 }).write(), None);
        assert!(News::read(&[CAR, 32, 0, 0, 0, 0, 0, 0, 0, 0, 0]).is_err(), "no such player");
        assert!(News::read(&[EFFECT, 6, 32, 1, 0]).is_err() && News::read(&[EFFECT, 6, 31, 1, 0]).is_ok(), "no such lift");
        assert!(News::read(&[EFFECT, 6, 1, 1, 1, 255, 255, 255, 127, 0, 0, 0, 0]).is_err(), "far out of its way");
    }

    fn state(at_ms: u64, z: f32, v: f32) -> Stamped {
        let pose = CarPose { position: [0.0, 0.5, z], velocity: [0.0, 0.0, v], wheel_contact: [true; 4], ..Default::default() };
        Stamped { at_ms, pose, ..Default::default() }
    }

    fn read(out: &Out) -> Vec<News> {
        out.all.iter().chain(out.one.iter().map(|(_, b)| b)).map(|b| News::read(b).unwrap()).collect()
    }

    #[test]
    fn a_box_is_taken_once_and_a_late_one_sees_that_it_is_gone() {
        let course = Course::parse("opentmf-mode 1\nitembox 0 0 20").unwrap();
        let mut m = items(&Setup { session: Mode::Cup, course: &course, options: only("boost"), start_ms: 1000, seed: 3, stadium: false, walls: None, teams: None });
        let mut out = Out::default();
        (0..2).for_each(|p| m.enter(p, &mut out));
        for now in (1000..3000).step_by(10) {
            // 50 ms under way, 30 a second; the second car stands aside.
            if now % 30 == 10 && now >= 1050 {
                let at = now - 50;
                m.state(0, &state(at, (at - 1000) as f32 * 0.02, 20.0), now);
                m.state(1, &Stamped { pose: CarPose { position: [50.0, 0.5, 0.0], ..Default::default() }, at_ms: at, ..Default::default() }, now);
            }
            m.tick(now, &mut out);
        }
        let got = read(&out);
        assert_eq!(got.iter().filter(|n| matches!(n, News::Event(Event::Got { player: 0, item: Item::Boost }))).count(), 1, "{got:?}");
        let mut late = View::default();
        m.news().iter().for_each(|b| News::read(b).unwrap().apply(&mut late));
        assert_eq!((late.boxes.as_slice(), late.cars[0].hand), (&[false][..], Some(Item::Boost)));

        // The press is a counter in the states and gives the effect to that car only.
        out = Out::default();
        for now in (3000..3300).step_by(10) {
            m.state(0, &Stamped { presses: 1, ..state(now - 50, 60.0, 20.0) }, now);
            m.tick(now, &mut out);
        }
        assert_eq!(out.one.iter().map(|(p, _)| *p).collect::<Vec<_>>(), [0]);
        assert!(matches!(News::read(&out.one[0].1), Ok(News::Effect(Effect::Push { .. }))));
    }

    #[test]
    fn the_ball_is_the_same_for_everybody() {
        let course = Course::parse("opentmf-mode 1\npitch 0 0 0 0 64 100").unwrap();
        let mut m = football(&Setup { session: Mode::TimeAttack, course: &course, options: Options::default(), start_ms: 1000, seed: 3, stadium: false, walls: None, teams: None });
        let mut out = Out::default();
        (0..2).for_each(|p| m.enter(p, &mut out));
        let mut view = View::default();
        let (mut placed, mut scored, mut last) = (Vec::new(), None, None::<BallView>);
        // The same with one goal to win.
        let mut options = Options::default();
        options.football.goals = 1;
        let mut short = football(&Setup { session: Mode::TimeAttack, course: &course, options, start_ms: 1000, seed: 3, stadium: false, walls: None, teams: None });
        (0..2).for_each(|p| short.enter(p, &mut out));
        // Player 1 drives through the middle once the ball has come to rest.
        for now in (1000..18_000u64).step_by(10) {
            let z = (now as f32 / 1000.0 - 13.0) * 40.0 - 20.0;
            if now % 30 == 0 {
                m.state(0, &state(now - 50, z.clamp(-20.0, 48.0), if (-20.0..48.0).contains(&z) { 40.0 } else { 0.0 }), now);
                m.state(1, &state(now - 50, -90.0, 0.0), now);
                short.state(0, &state(now - 50, z.clamp(-20.0, 48.0), if (-20.0..48.0).contains(&z) { 40.0 } else { 0.0 }), now);
                short.state(1, &state(now - 50, -90.0, 0.0), now);
            }
            short.tick(now, &mut Out::default());
            assert!(!short.is_over(now) && !m.is_over(now), "the goal is cheered first");
            out = Out::default();
            m.tick(now, &mut out);
            placed.extend(out.one.iter().filter(|(_, b)| matches!(News::read(b), Ok(News::Effect(Effect::Place { .. })))).map(|(k, _)| *k));
            for b in out.all.iter().chain(&out.latest) {
                assert!(b.len() <= super::super::MAX_BYTES);
                let n = News::read(b).unwrap();
                if let News::Event(Event::Goal { team, by }) = n {
                    scored = Some((team, by));
                }
                n.apply(&mut view);
            }
            if let (Some(a), Some(b)) = (last, view.ball) {
                assert!((0..3).all(|i| (a.at[i] - b.at[i]).abs() < 5.0) || b.kickoff_ms > 0, "no gaps: {a:?} {b:?}");
            }
            last = view.ball;
        }
        let ends = (18_000..32_000u64).step_by(10).find(|now| {
            short.tick(*now, &mut Out::default());
            assert!(!m.is_over(*now));
            short.is_over(*now)
        });
        assert!(ends.is_some_and(|t| t > 24_000), "{ends:?}");
        assert_eq!(scored, Some((0, Some(0))));
        assert_eq!((view.cars[0].play.score.of(Feat::Goal), view.cars[1].play.score), (1, Score::default()));
        // Who joins now sees the points too, and whoever gets the seat of the scorer begins with nothing.
        let mut late = View::default();
        m.news().iter().for_each(|b| News::read(b).unwrap().apply(&mut late));
        assert_eq!(late.cars[0].play.score, view.cars[0].play.score);
        out = Out::default();
        m.leave(0, true, &mut out);
        m.tick(18_000, &mut out);
        read(&out).into_iter().for_each(|n| n.apply(&mut view));
        assert_eq!(view.cars[0].play.score, Score::default());
        assert_eq!((view.ball.unwrap().goals, view.cars[0].team, view.cars[1].team), ([1, 0], Some(0), Some(1)));
        assert!(placed.starts_with(&[0, 1]) && placed.len() == 4, "at the start and after the goal: {placed:?}");
    }

    #[test]
    fn the_teams_and_the_ball_are_known_before_the_start_and_who_stands_right_stays_there() {
        let course = Course::parse("opentmf-mode 1\npitch 0 0 0 90 160 240 bowl 8").unwrap();
        let pitch = football::Pitch::of(&course.objects).unwrap();
        let (mut of, mut sits) = ([None; MAX_PLAYERS], [false; MAX_PLAYERS]);
        (of[0], of[1], of[2], of[4], sits[3]) = (Some(1), Some(0), Some(0), Some(1), true);
        let mut m = football(&Setup { session: Mode::TimeAttack, course: &course, options: Options::default(), start_ms: 5000, seed: 3, stadium: false, walls: None, teams: Some(Teams { of, sits }) });
        let mut out = Out::default();
        [0u8, 1, 2, 4].iter().for_each(|p| m.enter(*p, &mut out));
        m.tick(1000, &mut out);
        let mut view = View::default();
        read(&out).into_iter().for_each(|n| n.apply(&mut view));
        assert_eq!(view.cars.iter().map(|c| c.team).collect::<Vec<_>>(), of);
        assert!(view.cars[3].sits && view.cars[0].play.tank == Some(34));
        assert_eq!(view.ball.map(|b| (b.at, b.kickoff_ms)), Some((pitch.world([0.0, football::feel::KICKOFF_HEIGHT, 0.0]), 2000)));
        out = Out::default();
        m.tick(1010, &mut out);
        assert!(out.all.is_empty() && out.one.is_empty() && out.latest.is_none(), "only once: {out:?}");
        // 0, 1 and 4 are on their places when they start; 2 is somewhere else.
        let on = |team: usize, n: usize| {
            let s = pitch.place(team, n, 2);
            Stamped { pose: CarPose { position: [s.ground[0], s.ground[1] + football::STANDS, s.ground[2]], ..state(0, 0.0, 0.0).pose }, ..state(0, 0.0, 0.0) }
        };
        let cars = [(0u8, on(1, 0)), (1, on(0, 0)), (2, state(0, 0.0, 0.0)), (4, on(1, 1))];
        let mut put = Vec::new();
        for now in (5000..5600u64).step_by(10) {
            out = Out::default();
            cars.iter().for_each(|(p, s)| m.state(*p, &Stamped { at_ms: now, ..*s }, now + 40));
            m.tick(now + 40, &mut out);
            put.extend(out.one.iter().filter_map(|(k, b)| if let Ok(News::Effect(Effect::Place { spot, .. })) = News::read(b) { Some((*k, spot)) } else { None }));
        }
        assert_eq!(put.iter().map(|(k, _)| *k).collect::<Vec<_>>(), [2]);
        let (want, got) = (pitch.place(0, 1, 2).ground, put[0].1.ground);
        assert!((0..3).all(|i| (want[i] - got[i]).abs() < 0.1), "{want:?} {got:?}");
    }

    #[test]
    fn the_server_keeps_the_tank() {
        let course = Course::parse("opentmf-mode 1\npitch 0 0 0 0 64 100").unwrap();
        let mut m = football(&Setup { session: Mode::TimeAttack, course: &course, options: Options::default(), start_ms: 1000, seed: 3, stadium: false, walls: None, teams: None });
        let pitch = football::Pitch::of(&course.objects).unwrap();
        let pad = pitch.pads().into_iter().find(|p| p.big).unwrap().at;
        let mut out = Out::default();
        m.enter(0, &mut out);
        let (mut view, mut got) = (View::default(), Vec::new());
        for now in (1000..6000u64).step_by(10) {
            if now % 30 == 0 {
                // First somewhere with thrust, told twice and in the wrong order, then on a large pad.
                let used = (now.saturating_sub(1500) / 20).min(60) as u32;
                let mut s = state(now - 50, 20.0, 0.0);
                if now > 4000 {
                    (s.pose.position[0], s.pose.position[2]) = (pad[0], pad[1]);
                }
                m.state(0, &s, now);
                for n in [used, used.saturating_sub(3)] {
                    m.message(0, &burned(n), now, &mut out).unwrap();
                }
            }
            out = Out::default();
            m.tick(now, &mut out);
            for n in read(&out).into_iter().chain(out.latest.iter().map(|b| News::read(b).unwrap())) {
                if let News::Effect(e @ Effect::Fuel { .. }) = n {
                    got.push(e);
                }
                n.apply(&mut view);
            }
            if now == 3900 {
                assert_eq!(view.cars[0].play.tank, Some(football::percent(football::feel::TANK_AT_KICKOFF - 60)));
            }
        }
        let start = football::feel::TANK_AT_KICKOFF;
        assert_eq!(got, [Effect::Fuel { ticks: start, anew: true }, Effect::Fuel { ticks: football::feel::TANK - (start - 60), anew: false }]);
        assert_eq!(view.cars[0].play.tank, Some(100));
        assert!(m.message(0, &[BURNED, 1, 2], 0, &mut out).is_err() && m.message(0, &[burned(1), vec![0]].concat(), 0, &mut out).is_err());
    }

    #[test]
    fn a_bomb_is_only_dealt_when_every_program_knows_it() {
        let course = Course::parse("opentmf-mode 1\nitembox 0 0 20").unwrap();
        for (who, want) in [(&[0u8, 1][..], true), (&[0], false), (&[], false)] {
            let mut m = items(&Setup { session: Mode::Cup, course: &course, options: only("bomb"), start_ms: 1000, seed: 3, stadium: false, walls: None, teams: None });
            let mut out = Out::default();
            (0..2).for_each(|p| m.enter(p, &mut out));
            who.iter().for_each(|p| m.message(*p, &Wall::known_items().write(), 0, &mut out).unwrap());
            for now in (1000..3000).step_by(10) {
                if now % 30 == 0 {
                    m.state(0, &state(now - 50, (now - 1000) as f32 * 0.03, 30.0), now);
                    m.state(1, &state(now - 50, -90.0, 0.0), now);
                }
                m.tick(now, &mut out);
            }
            assert_eq!(read(&out).iter().any(|n| matches!(n, News::Event(Event::Got { item: Item::Bomb, .. }))), want, "{who:?}");
        }
    }

    fn spots(n: usize, x: f32) -> Vec<BoxSpot> {
        (0..n).map(|i| BoxSpot { ground: [x, 0.0, 20.0 * (i + 1) as f32], up: if i % 2 == 0 { [0.0, 1.0, 0.0] } else { [0.6, 0.8, 0.0] } }).collect()
    }

    #[test]
    fn a_report_is_read_back_and_a_strange_one_is_refused() {
        for n in [0, 1, PART, PART + 1, MAX_BOXES] {
            let (all, parts) = (spots(n, 1.0), Rows::write(&spots(n, 1.0)));
            assert!(parts.iter().all(|p| p.len() <= crate::modes::MAX_BYTES && (0..p.len()).all(|i| Rows::read(&p[..i]).is_err())), "{n}");
            let back: Vec<_> = parts.iter().flat_map(|p| Rows::read(p).unwrap().boxes).collect();
            assert!(back.len() == n && back.iter().zip(&all).all(|(a, b)| (0..3).all(|i| (a.ground[i] - b.ground[i]).abs() < 0.01 && (a.up[i] - b.up[i]).abs() < 0.01)), "{n}");
        }
        let one = Rows::write(&spots(1, 1.0)).remove(0);
        let with = |i: usize, v: u8| {
            let mut b = one.clone();
            b[i] = v;
            Rows::read(&b)
        };
        assert!(with(2, 2).is_err(), "more than any track has");
        assert!(with(1, 2).is_err() && with(3, 1).is_err() && with(5, 0).is_err(), "parts that do not fit");
        assert!(with(16, 0).is_err() && with(15, 127).is_err(), "no direction");
        assert!(Rows::read(&[one, vec![0]].concat()).is_err());
    }

    /// Reports in turn, by players 0, 1, ...; the boxes the clients see after each.
    fn agree(course: &str, reports: &[Vec<BoxSpot>]) -> Vec<usize> {
        let course = Course::parse(course).unwrap();
        let mut m = items(&Setup { session: Mode::Cup, course: &course, options: only("boost"), start_ms: 0, seed: 3, stadium: false, walls: None, teams: None });
        let (mut seen, mut now) = (View::default(), 100);
        m.news().iter().for_each(|b| News::read(b).unwrap().apply(&mut seen));
        reports.iter().enumerate().map(|(k, r)| {
            m.enter(k as u8, &mut Out::default());
            for p in Rows::write(r) {
                m.message(k as u8, &p, now, &mut Out::default()).unwrap();
            }
            now += 100;
            let mut out = Out::default();
            m.tick(now, &mut out);
            read(&out).into_iter().for_each(|n| n.apply(&mut seen));
            let mut late = View::default();
            m.news().iter().for_each(|b| News::read(b).unwrap().apply(&mut late));
            assert_eq!(late.boxes, seen.boxes);
            seen.boxes.len()
        }).collect()
    }

    #[test]
    fn all_have_to_see_the_same_boxes() {
        let none = "opentmf-mode 1\nneeds items";
        assert_eq!(agree(none, &[spots(200, 0.0), spots(200, 0.1), spots(200, 0.0)]), [200, 200, 200]);
        assert_eq!(agree(none, &[spots(6, 0.0), spots(6, 1.0), spots(6, 0.0)]), [6, 0, 0], "for good");
        assert_eq!(agree(none, &[spots(6, 0.0), spots(5, 0.0)]), [6, 0]);
        assert_eq!(agree(none, &[spots(6, 0.0), vec![]]), [6, 0], "somebody who cannot know them");
        assert_eq!(agree(none, &[vec![], spots(6, 0.0)]), [0, 0]);
        assert_eq!(agree("opentmf-mode 1\nitembox 0 0 20", &[spots(6, 0.0), vec![]]), [1, 1], "the track's own stay");
    }

    #[test]
    fn a_report_only_counts_once_and_in_order() {
        let course = Course::default();
        let mut m = items(&Setup { session: Mode::Cup, course: &course, options: only("boost"), start_ms: 0, seed: 3, stadium: false, walls: None, teams: None });
        let parts = Rows::write(&spots(100, 0.0));
        let say = |m: &mut Box<dyn ServerMode>, k: u8, p: &[u8]| m.message(k, p, 0, &mut Out::default());
        assert!(say(&mut m, 0, &parts[1]).is_err(), "the end first");
        assert!(say(&mut m, 0, &parts[0]).is_ok() && say(&mut m, 0, &parts[0]).is_err(), "twice the beginning");
        assert!(say(&mut m, 0, &parts[1]).is_ok());
        // A second report by the same player changes nothing.
        assert!(say(&mut m, 0, &Rows::write(&spots(3, 9.0))[0]).is_ok());
        let boxes = |m: &mut Box<dyn ServerMode>, now: u64| {
            m.tick(now, &mut Out::default());
            m.news().iter().find_map(|b| match News::read(b) { Ok(News::Boxes(b)) => Some(b.len()), _ => None })
        };
        assert_eq!(boxes(&mut m, 100), Some(100));
        // Whoever gets the seat of somebody who left says it again.
        m.leave(0, true, &mut Out::default());
        assert!(say(&mut m, 0, &Rows::write(&spots(3, 9.0))[0]).is_ok());
        assert_eq!(boxes(&mut m, 200), None);
    }

    #[test]
    fn a_plate_opens_the_gate_and_a_new_run_starts_clean() {
        let course = Course::parse("opentmf-mode 1\nplate 50 0 0 0 8 8 1 hold\ngate 0 0 100 0 16 5 1").unwrap();
        let mut m = coop(&Setup { session: Mode::Coop, course: &course, options: Options::default(), start_ms: 0, seed: 3, stadium: false, walls: None, teams: None });
        let mut out = Out::default();
        (0..2).for_each(|p| m.enter(p, &mut out));
        let mut blocks = |m: &mut Box<dyn ServerMode>, from: u64, x: f32, run: u8| {
            let mut out = Out::default();
            for now in (from..from + 500).step_by(10) {
                let mut other = state(now - 40, 0.0, 0.0);
                other.pose.position[0] = x;
                m.state(0, &Stamped { run, ..state(now - 40, 20.0, 0.0) }, now);
                m.state(1, &other, now);
                m.tick(now, &mut out);
            }
            out.one.iter().filter(|(p, _)| *p == 0).filter_map(|(_, b)| match News::read(b) { Ok(News::Effect(Effect::Blocks(b))) => Some(b), _ => None }).last()
        };
        assert_eq!(blocks(&mut m, 100, 0.0, 0), Some(1), "closed");
        assert_eq!(blocks(&mut m, 600, 50.0, 0), Some(0), "the other stands on the plate");
        assert_eq!(blocks(&mut m, 1100, 50.0, 1), Some(0), "said again to a new run");
        m.leave(1, true, &mut out);
        assert!(m.message(0, &[1], 0, &mut out).is_err());
    }

    /// Two cars: one presses the plate and stays, the other passes the switch at speed. What a split screen does with it,
    /// and what the clients of a server make of its news, must be the same.
    #[test]
    fn a_server_and_a_split_screen_move_the_same_parts() {
        use tmf_modes::machines::Shop;
        const YARD: &str = "opentmf-mode 2\nplate 50 0 0 0 8 8 1 hold\ngate 50 0 60 0 12 5 1 slide\nswitch 0 0 60 0 12 8 2 all 2 speed 60 200\n\
            gate 0 0 160 0 12 5 2 roll\nlift 50 0 100 0 12 12 0 8 0 6 on 1\nlift 50 0 140 0 12 12 0 8 0 6 beat 1 1.5\ngate 50 0 300 0 12 5 3";
        let course = Course::parse(YARD).unwrap();
        assert!(!course.gates_need_help());
        let place = |k: usize, t: u64| -> (f32, f32, f32) {
            if k == 0 { (0.0, 0.2 * t as f32 - 30.0, 20.0) } else { (50.0, if t < 200 || t > 500 { -30.0 } else { 0.0 }, 0.0) }
        };
        let mut split = (Game::new(2, 3).with_machines(&course.objects, true), vec![Shop::new(&course.objects, true); 2]);
        let mut moved: Vec<Vec<Vec<i32>>> = vec![Vec::new(); 2];
        let all = |s: &Shop| s.doors.iter().flatten().map(|(_, g)| g.at).chain(s.lifts.iter().map(|(_, g)| g.at)).collect::<Vec<_>>();
        for t in 0..900u64 {
            let mut o = Outcome::default();
            let cars: Vec<_> = (0..2).map(|k| {
                let (x, z, v) = place(k, t);
                let motion = CarMotion { position: [x, 0.5, z], rotation: [0.0, 0.0, 0.0, 1.0], velocity: [0.0, 0.0, v], ..Default::default() };
                Some(PlayerTick { motion, ground: [Some(0); 4], ..Default::default() })
            }).collect();
            split.0.tick(&cars, &mut o);
            o.effects.iter().for_each(|(k, e)| split.1[*k].start(e));
            for (s, m) in split.1.iter_mut().zip(&mut moved) {
                s.step();
                m.push(all(s));
            }
        }
        // The server, with a state for every tick.
        let mut m = machines(&Setup { session: Mode::Cup, course: &course, options: Options::default(), start_ms: 0, seed: 3, stadium: false, walls: None, teams: None });
        let mut out = Out::default();
        (0..2).for_each(|p| m.enter(p, &mut out));
        let mut shops = vec![Shop::new(&course.objects, true); 2];
        let mut seen: Vec<Vec<Vec<i32>>> = vec![Vec::new(); 2];
        let mut view = View::default();
        for t in 0..900u64 {
            for k in 0..2u8 {
                let (x, z, v) = place(usize::from(k), t);
                let mut s = state(t * 10, z, v);
                s.pose.position[0] = x;
                m.state(k, &s, t * 10 + 5);
            }
            let mut out = Out::default();
            m.tick(t * 10 + 5, &mut out);
            for (k, b) in &out.one {
                if let News::Effect(e) = News::read(b).unwrap() {
                    shops[usize::from(*k)].start(&e);
                }
            }
            out.all.iter().for_each(|b| News::read(b).unwrap().apply(&mut view));
            for (s, m) in shops.iter_mut().zip(&mut seen) {
                s.step();
                m.push(all(s));
            }
        }
        assert_eq!(view.on & 0b110, split.0.view().on & 0b110);
        for k in 0..2 {
            // The server is behind by the same number of ticks all the time.
            let late = (0..30).find(|l| seen[k][*l + 100..] == moved[k][100..900 - l]);
            assert!(late.is_some_and(|l| l > 0), "player {k}");
            let went = |i: usize| moved[k].iter().any(|m| m[i] == 0) && moved[k].iter().any(|m| m[i] > 100);
            assert!((0..4).all(went), "everything moves in this test");
        }
    }

    /// The board of the portals reaches the rules of the cubes: one car pushes, the other one has the portals. The clients
    /// hear of it by the same news as of every cube.
    #[test]
    fn a_cube_goes_through_the_portals_of_a_player_on_the_server() {
        use tmf_modes::portals::{Change, Gate};
        let course = Course::parse("opentmf-mode 2\ncube 0 0 40 0 20 20 3\ncube 210 0 0 0 20 12 3 empty\nplate 210 0 0 0 20 12 1 hold").unwrap();
        let pressed = |own_only: bool| {
            let mut options = Options::default();
            options.portal.own_only = own_only;
            let setup = Setup { session: Mode::Cup, course: &course, options, start_ms: 0, seed: 3, stadium: false, walls: None, teams: None };
            let mut all = [machines(&setup), crate::modes::portal::start(&setup)];
            crate::modes::share_board(all.iter_mut());
            let mut out = Out::default();
            all.iter_mut().for_each(|m| (0..2).for_each(|p| m.enter(p, &mut out)));
            all[1].run_started(1, 0, 0, &mut out);
            let up = [0.0, 1.0, 0.0];
            let pair = [Gate::new([0.0, 3.0, 50.0], [0.0, 0.0, -1.0], up).unwrap(), Gate::new([200.0, 3.0, 0.0], [1.0, 0.0, 0.0], up).unwrap()];
            let mut view = View::default();
            for t in 0..600u64 {
                let z = (0.2 * t as f32).min(46.0);
                let v = if z < 46.0 { 20.0 } else { 0.0 };
                for m in &mut all {
                    m.state(0, &state(t * 10, z, v), t * 10 + 5);
                    m.state(1, &state(t * 10, -20.0, 0.0), t * 10 + 5);
                }
                if t == 20 {
                    for (slot, g) in pair.iter().enumerate() {
                        let c = Change { owner: 0, slot: slot as u8, tick: slot as u32 + 1, gate: Some(*g) };
                        all[1].message(1, &c.to_bytes(), t * 10, &mut out).unwrap();
                    }
                }
                let mut out = Out::default();
                all[0].tick(t * 10 + 5, &mut out);
                out.all.iter().for_each(|b| News::read(b).unwrap().apply(&mut view));
            }
            view.on & 2 != 0
        };
        assert!(pressed(false), "all may use them");
        assert!(!pressed(true), "who pushes has none");
    }

    #[test]
    fn co_op_leaves_the_gates_to_the_machines() {
        let news = |text: &str| {
            let course = Course::parse(&format!("opentmf-mode 2\n{text}")).unwrap();
            let setup = Setup { session: Mode::Coop, course: &course, options: Options::default(), start_ms: 0, seed: 3, stadium: false, walls: None, teams: None };
            [coop(&setup), machines(&setup)].map(|mut m| {
                let mut out = Out::default();
                (0..2).for_each(|p| m.enter(p, &mut out));
                for now in (0..500).step_by(10) {
                    (0..2).for_each(|p| m.state(p, &state(now, 0.0, 0.0), now));
                    m.tick(now, &mut out);
                }
                let all = read(&out);
                (all.iter().filter(|n| matches!(n, News::Effect(Effect::Blocks(_)))).count(), all.iter().filter(|n| matches!(n, News::Machines { .. })).count(), all.iter().filter(|n| matches!(n, News::Event(Event::Together { .. }))).count())
            })
        };
        let alone = "plate 0 0 0 0 8 8 1 hold\ngate 0 0 90 0 8 4 1 slide";
        assert_eq!(news(alone), [(0, 0, 0), (2, 1, 0)]);
        let together = "join 0 0 0 0 8 8 1\ngate 0 0 90 0 8 4 1 slide";
        assert_eq!(news(together), [(2, 0, 1), (0, 1, 0)]);
    }

    /// A dart fired at 1 s; for how long it is seen, the message about its flight, and whether it hits the shooter.
    fn flight(walls: Option<Arc<Solid>>, answer: Option<u8>) -> (u64, Vec<Flight>, bool) {
        let course = Course::parse("opentmf-mode 1\nitembox 0 0 5").unwrap();
        let mut m = items(&Setup { session: Mode::Cup, course: &course, options: only("dart"), start_ms: 0, seed: 3, stadium: false, walls, teams: None });
        m.enter(0, &mut Out::default());
        let (mut seen, mut flights, mut hit) = (0, Vec::new(), false);
        for now in (50..5000).step_by(10) {
            let mut out = Out::default();
            m.state(0, &Stamped { presses: u8::from(now > 1000), ..state(now - 50, 5.0, 0.0) }, now);
            m.tick(now, &mut out);
            for n in out.one.iter().map(|(_, b)| News::read(b).unwrap()) {
                if let News::Flight(f) = n {
                    flights.push(f);
                    for w in answer.map(|ticks| Wall { id: f.id, ticks }) {
                        m.message(0, &w.write(), now, &mut Out::default()).unwrap();
                    }
                }
            }
            hit |= out.all.iter().any(|b| matches!(News::read(b), Ok(News::Event(Event::Hit { player: 0, by: 0, item: Item::Dart }))));
            if let Some(News::Shots { shots, .. }) = out.latest.map(|b| News::read(&b).unwrap()) {
                seen += u64::from(!shots.is_empty()) * SHOT_MS;
            }
        }
        (seen, flights, hit)
    }

    #[test]
    fn the_shooter_shortens_a_flight_and_with_walls_nobody_is_asked() {
        let (whole, asked, hit) = flight(None, None);
        assert!(whole > 1200 && asked.len() == 1 && !hit, "{whole} {asked:?}");
        let (short, _, hit) = flight(None, Some(40));
        assert!((200..600).contains(&short) && !hit, "{short}");
        let (longer, _, hit) = flight(None, Some(u8::MAX));
        assert!(longer == whole && !hit);
        // Closed in: 10 m to the wall and 7.8 m back to the shooter at 60 m/s, so 0.3 s.
        use tmf_track3d::glam::Vec3;
        let p = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
        let floor = [[p(-50.0, 0.0, -50.0), p(50.0, 0.0, -50.0), p(50.0, 0.0, 50.0)], [p(-50.0, 0.0, -50.0), p(50.0, 0.0, 50.0), p(-50.0, 0.0, 50.0)]];
        let wall = |z: f32| [[p(-50.0, 0.0, z), p(50.0, 0.0, z), p(50.0, 20.0, z)], [p(-50.0, 0.0, z), p(50.0, 20.0, z), p(-50.0, 20.0, z)]];
        let mesh = crate::walls::Mesh::new(floor.into_iter().chain(wall(15.0)).chain(wall(-5.0))).unwrap();
        let (between, asked, hit) = flight(Some(Arc::new(Solid::new(Arc::new(mesh)))), None);
        assert!(asked.is_empty() && hit && (230..=330).contains(&between), "{between} {hit}");
    }
}
