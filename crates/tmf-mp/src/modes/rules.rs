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
    }
}

fn get_effect(r: &mut Reader) -> Wire<Effect> {
    Ok(match r.u8()? {
        0 => Effect::Push { step: get_f32(r, 0.0, 10.0)?, ticks: get_ticks(r)?, within: get_ticks(r)? },
        1 => Effect::Slow { step: get_f32(r, 0.0, 1.0)?, ticks: get_ticks(r)? },
        2 => Effect::SpinOut { lift: r.flag()?, left: r.flag()? },
        3 => Effect::Respawn,
        4 => Effect::Blocks(r.u64()?),
        _ => return Err(WireError::Kind),
    })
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
                News::Car(k, CarView { hand, waits, shield: on(0), surge: on(1), spinning: on(2), at_gate: on(3), element: None, closed: r.u64()? })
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
            OVER => News::Over { end: if r.flag()? { End::Finished } else { End::Abandoned }, team_ms: r.opt_u32()? },
            SHOTS => {
                let (at_ms, n) = (r.time()?, count(&mut r, MAX_SHOTS)?);
                News::Shots { at_ms, shots: (0..n).map(|_| Ok((get_item(&mut r)?, get_position(&mut r)?, get_position(&mut r)?))).collect::<Wire<_>>()? }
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
                v.cars[usize::from(k)] = c;
            }
            News::Boxes(b) => v.boxes = b,
            News::Traps(t) => v.traps = t,
            News::Fences(f) => v.fences = f,
            News::Tows(t) => v.tows = t,
            News::Switches { plates, joins } => (v.plates, v.joins) = (plates, joins),
            News::Over { end, team_ms } => (v.over, v.team_ms) = (Some(end), team_ms),
            News::Shots { shots, .. } => v.shots = shots,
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
    Rules::boxed(s, Game::new(MAX_PLAYERS, s.seed).with_options(&s.options).with_coop(&s.course.objects), Reported::Closed)
}

#[derive(Clone, Copy, Default)]
struct Seat {
    here: bool,
    last: Option<Stamped>,
    finish: Option<u32>,
    delay_ms: f32,
    /// Items the program of the player knows, if it said so.
    items: usize,
}

struct Rules {
    game: Game,
    remote: Remote,
    seats: [Seat; MAX_PLAYERS],
    start_ms: u64,
    /// Next tick of the game.
    next: u64,
    /// Runs that begin at a tick.
    restarts: VecDeque<(u64, usize)>,
    said: View,
    shots_ms: u64,
    /// The last flight the shooter was asked about.
    asked: u32,
    reported: Reported,
    /// The report of a player as far as it is here; `None`: complete.
    reports: Vec<Option<Vec<BoxSpot>>>,
}

impl Rules {
    fn boxed(s: &Setup, mut game: Game, reported: Reported) -> Box<dyn ServerMode> {
        (0..MAX_PLAYERS).for_each(|k| game.set_left(k, true));
        let said = game.view();
        Box::new(Rules {
            game,
            remote: Remote::new(MAX_PLAYERS),
            seats: [Seat::default(); MAX_PLAYERS],
            start_ms: s.start_ms,
            next: 0,
            restarts: VecDeque::new(),
            said,
            shots_ms: 0,
            asked: 0,
            reported,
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

    fn tick_of(&self, at_ms: u64) -> Option<u64> {
        Some(at_ms.checked_sub(self.start_ms)? / u64::from(TICK_MS))
    }

    /// Everything of the picture but the shots.
    fn picture(v: &View) -> Vec<News> {
        let mut n: Vec<News> = v.cars.iter().enumerate().map(|(k, c)| News::Car(k as u8, *c)).collect();
        n.extend([News::Boxes(v.boxes.clone()), News::Traps(v.traps.clone()), News::Fences(v.fences.clone()), News::Tows(v.tows.clone())]);
        n.extend([News::Switches { plates: v.plates.clone(), joins: v.joins.clone() }]);
        n.extend(v.over.map(|end| News::Over { end, team_ms: v.team_ms }));
        n
    }
}

impl ServerMode for Rules {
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
            self.game.restart(k);
            self.seats[k] = Seat::default();
            self.reports[k] = Some(Vec::new());
        }
        self.withhold();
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
            },
        );
    }

    /// Everything else is in the states. A flight that is over, or somebody else's, is left alone.
    fn message(&mut self, player: u8, data: &[u8], _: u64, _: &mut Out) -> Wire<()> {
        if data.first() == Some(&ROWS) {
            return self.rows(usize::from(player), Rows::read(data)?);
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
            let cars = self.remote.at(self.next);
            self.game.tick(&cars, &mut o);
            self.next += 1;
        }
        let bytes = |n: News| n.write();
        out.one.extend(o.effects.into_iter().filter_map(|(k, e)| Some((k as u8, bytes(News::Effect(e))?))));
        out.all.extend(o.events.into_iter().filter_map(|e| bytes(News::Event(e))));
        let asked = self.asked;
        for f in self.game.flights().into_iter().filter(|f| f.id > asked) {
            self.asked = f.id;
            out.one.extend(bytes(News::Flight(f)).map(|b| (f.owner as u8, b)));
        }
        let v = self.game.view();
        let before = Self::picture(&self.said);
        out.all.extend(Self::picture(&v).into_iter().filter(|n| !before.contains(n)).filter_map(bytes));
        // The last picture has to say that nothing flies any more; the next ones carry it again if it gets lost.
        let flying = !v.shots.is_empty() || !self.said.shots.is_empty();
        if flying && now_ms >= self.shots_ms + SHOT_MS {
            self.shots_ms = now_ms;
            out.latest = bytes(News::Shots { at_ms: self.start_ms + end * u64::from(TICK_MS), shots: v.shots.clone() });
            self.said = v;
        } else {
            let shots = std::mem::take(&mut self.said.shots);
            self.said = View { shots: if v.shots.is_empty() { shots } else { v.shots.clone() }, ..v };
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
        let mut m = items(&Setup { session: Mode::Cup, course: &course, options: only("boost"), start_ms: 1000, seed: 3, walls: None });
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
    fn a_bomb_is_only_dealt_when_every_program_knows_it() {
        let course = Course::parse("opentmf-mode 1\nitembox 0 0 20").unwrap();
        for (who, want) in [(&[0u8, 1][..], true), (&[0], false), (&[], false)] {
            let mut m = items(&Setup { session: Mode::Cup, course: &course, options: only("bomb"), start_ms: 1000, seed: 3, walls: None });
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
        let mut m = items(&Setup { session: Mode::Cup, course: &course, options: only("boost"), start_ms: 0, seed: 3, walls: None });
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
        let mut m = items(&Setup { session: Mode::Cup, course: &course, options: only("boost"), start_ms: 0, seed: 3, walls: None });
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
        let mut m = coop(&Setup { session: Mode::Coop, course: &course, options: Options::default(), start_ms: 0, seed: 3, walls: None });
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

    /// A dart fired at 1 s; for how long it is seen, the message about its flight, and whether it hits the shooter.
    fn flight(walls: Option<Arc<Solid>>, answer: Option<u8>) -> (u64, Vec<Flight>, bool) {
        let course = Course::parse("opentmf-mode 1\nitembox 0 0 5").unwrap();
        let mut m = items(&Setup { session: Mode::Cup, course: &course, options: only("dart"), start_ms: 0, seed: 3, walls });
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
