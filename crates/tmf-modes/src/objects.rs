//! What a track says about the game modes: which ones it needs and the objects that stand on it. Text, one entry per
//! line, `#` starts a comment. It travels inside the track file (`tmf_editor::mode_chunk`), so whoever loads the track
//! can play it at once; for a track that is not saved yet it lies in a file of its own ([`load`], [`save`]).
//!
//! ```text
//! opentmf-mode 1
//! needs items coop collision
//! itembox 528 9.5 200
//! plate 528 9.5 230 0 8 4 1 hold       # x y z heading width depth channel hold|latch [cars]
//! gate 528 9.5 260 0 16 4 1            # x y z heading width height channel
//! join 528 9.5 300 0 16 10 2           # x y z heading width depth channel
//! gate 528 9.5 320 0 16 6 3 slide      # with the way it opens: slide, roll or iris
//! gate 528 9.5 320 0 8 8 0 iris in round 0 0 opens 16 60 20 all 2 cars 1 16   # `doorway`: fills an opening (form, pitch,
//!                                      # roll); own conditions in place of the channel (area across, before, behind)
//! switch 528 9.5 310 0 16 8 3 all 5 speed 200 1000 not on 2   # x y z heading width depth channel all|any
//!                                      # hold|latch|seconds, conditions (`rule`)
//! lift 528 9.5 340 0 12 12 0 8 0 5 on 4        # x y z heading width depth, way across up along, speed, on channel
//! lift 528 9.5 360 0 12 12 16 0 0 5 beat 4 6   # the same by the clock: seconds there, seconds back
//! cube 528 9.5 380 0 24 16 3           # x y z heading width depth of the level field it slides on, its edge
//! cube 640 9.5 380 0 12 12 3 empty     # a field without one of its own, for one that comes through a portal
//! tower 540 9.5 400 180 40 90 14 push off 5    # x y z heading range angle strength push|slow [off while channel 5 is on]
//! gravity 528 9.5 420 0 32 32 20 0.3 0  # x y z heading width depth height, times the usual, tilt towards the heading
//! gravity 528 9.5 420 0 all 0.17 0     # the same everywhere else on the track
//! grid 524 9.5 139 0                   # x y z heading, the first line is the first place
//! pitch 528 9.5 400 0 96 160            # x y z heading width length, of car football
//! pitch 1024 9.5 1024 0 176 256 bowl 8  # the same with walls to drive up, round at the foot with this radius
//! items-allowed boost dart oil         # only these come out of the boxes (words of `items::Item::word`)
//! ground open                          # no stadium around the track, only its ground (read by the physics as well)
//! ground open moon                     # the same on another ground (`tmf_scene::Ground`)
//! blocks own                           # 3D models of its own stand on the track, in a chunk beside this text
//! ```
//! Positions are ground points in metres in the world; heading in degrees, 0 = +Z, 90 = +X; width is across the heading,
//! depth along it. A plate or join switches its channel, a gate is open while its channel is on. A plate needs `cars`
//! cars at once (default 1), a join all of them; a switch switches its channel by a rule. Lines that start with `portal` belong to the portals, which read them
//! themselves ([`Course::portals`]).
//!
//! Gates that slide, roll or turn, switches, lifts, cubes ([`crate::cubes`]), towers ([`crate::towers`]) and places with
//! a gravity of their own ([`crate::pull`]) are the machines ([`crate::machines`]). They run for somebody who
//! drives alone too, and with them on a track its plates and gates are no longer a matter of co-op unless the track asks
//! for that ([`Course::gates_need_help`]).
//!
//! The text may come from anywhere (tracks are shared), so every number is checked and nothing here panics. Files with
//! other lines of their own (`.track3d`) call [`Object::parse_line`] for each line.

use std::io::Read;
use std::path::{Path, PathBuf};

use crate::doorway::{Fit, Opens};
use crate::items::ItemSet;
use crate::math::{self, V3};
use crate::rule::{self, Rule, Seconds};
use tmf_scene::Ground;

/// First line of the text, followed by [`VERSION`].
pub const HEADER: &str = "opentmf-mode";
pub const VERSION: u32 = 2;
/// Of a track without machines: programs before them can still read it.
const FIRST_VERSION: u32 = 1;
/// Modes a track can ask for, by their `TMF_EXPERIMENT` names.
pub const MODES: [&str; 8] = ["collision", "coop", "firewater", "firstperson", "football", "items", "machines", "portal"];
/// The same limit as `tmf_editor::mode_chunk::MAX_BYTES`.
pub const MAX_FILE_BYTES: u64 = 256 * 1024;
/// Per kind; gates are bits of a word.
pub const MAX_ITEM_BOXES: usize = 256;
pub const MAX_PLATES: usize = 64;
pub const MAX_GATES: usize = 64;
pub const MAX_JOINS: usize = 16;
pub const MAX_SWITCHES: usize = 64;
/// A bit of a word each; the physics looks at every one of them near a car.
pub const MAX_LIFTS: usize = 32;
pub const MAX_JUMPS: usize = 32;
/// Fields of cubes, with one or without.
pub const MAX_CUBES: usize = 4;
pub const MAX_TOWERS: usize = 16;
pub const MAX_GRAVITIES: usize = 16;
/// Lifts of a track that has cubes or towers: these use the last numbers of the lifts on the network.
pub const LIFTS_BESIDE: usize = 23;
/// Edge of a cube: every one fits through a portal.
pub const CUBE_SIZES: std::ops::RangeInclusive<f32> = 2.0..=4.0;
/// Around a cube its field has at least so much room altogether.
pub const CUBE_ROOM: f32 = 2.0;
pub const TOWER_RANGES: std::ops::RangeInclusive<f32> = 10.0..=120.0;
pub const TOWER_ANGLES: std::ops::RangeInclusive<f32> = 10.0..=360.0;
/// m/s.
pub const TOWER_STRENGTHS: std::ops::RangeInclusive<f32> = 1.0..=40.0;
/// Times the usual gravity.
pub const GRAVITIES: std::ops::RangeInclusive<f32> = 0.0..=3.0;
pub const TILTS: std::ops::RangeInclusive<f32> = 0.0..=180.0;
/// What a jump plate adds to the velocity of a car (m/s).
pub const JUMP_SPEEDS: std::ops::RangeInclusive<f32> = 1.0..=100.0;
pub const MAX_GRID: usize = 16;
pub const MAX_PORTALS: usize = 64;
/// Lines about surfaces for portals (`portals::is_surface`).
pub const MAX_SURFACES: usize = 256;
const MAX_PORTAL_LINE: usize = 200;
/// Channels are 0 to 63.
pub const MAX_CHANNEL: u8 = 63;
/// Most cars a plate can ask for; with fewer in the race it asks for all of them.
pub const MAX_CARS: u8 = 16;
const MAX_COORDINATE: f32 = 100_000.0;
pub const SIZES: std::ops::RangeInclusive<f32> = 0.5..=200.0;
/// Gates that move are made for cars; their parts are drawn and hit one by one.
pub const GATE_SIZES: std::ops::RangeInclusive<f32> = 3.0..=48.0;
pub const LIFT_SIZES: std::ops::RangeInclusive<f32> = 4.0..=64.0;
/// Farthest way of a lift along each axis, and its shortest altogether (m).
pub const MAX_WAY: f32 = 200.0;
pub const MIN_WAY: f32 = 0.5;
/// m/s.
pub const LIFT_SPEEDS: std::ops::RangeInclusive<f32> = 0.5..=20.0;
pub const PITCH_SIZES: std::ops::RangeInclusive<f32> = 32.0..=320.0;
/// Radius of the foot of its walls, and the smallest pitch that has room for them.
pub const BOWLS: std::ops::RangeInclusive<f32> = 4.0..=12.0;
pub const BOWL_PITCH: f32 = 96.0;

/// Ground point and direction.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spot {
    pub ground: V3,
    /// Degrees, 0 = +Z, 90 = +X.
    pub heading: f32,
}

impl Spot {
    pub fn forward(&self) -> V3 {
        // Through f64, so that the last bit of `sin` on a platform does not reach the f32.
        let (s, c) = f64::from(self.heading).to_radians().sin_cos();
        [s as f32, 0.0, c as f32]
    }

    /// `p` seen from the spot: across the heading, up, along the heading.
    pub fn local(&self, p: V3) -> V3 {
        let [s, _, c] = self.forward();
        let d = math::sub(p, self.ground);
        [d[0] * c - d[2] * s, d[1], d[0] * s + d[2] * c]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// On while the cars stand on it.
    Hold,
    /// Stays on.
    Latch,
}

/// How a gate opens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GateKind {
    /// Bars that are there or not, at once.
    #[default]
    Bars,
    /// Two leaves, to the sides.
    Slide,
    /// A shutter, upwards.
    Roll,
    /// Blades around a round opening.
    Iris,
}

impl GateKind {
    pub const ALL: [GateKind; 4] = [GateKind::Bars, GateKind::Slide, GateKind::Roll, GateKind::Iris];

    /// In the text; bars are not named.
    pub fn word(self) -> &'static str {
        match self {
            GateKind::Bars => "bars",
            GateKind::Slide => "slide",
            GateKind::Roll => "roll",
            GateKind::Iris => "iris",
        }
    }

    pub fn moves(self) -> bool {
        self != GateKind::Bars
    }
}

/// What sends a lift to the far end of its way; without it the lift comes back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    Channel(u8),
    /// Ticks there and back, from the start of the race.
    Beat { on: u32, off: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Object {
    ItemBox { ground: V3 },
    Plate { spot: Spot, width: f32, depth: f32, channel: u8, press: Press, cars: u8 },
    /// `fit`: in an opening of a block; `opens`: by itself, the channel means nothing then.
    Gate { spot: Spot, width: f32, height: f32, channel: u8, kind: GateKind, fit: Option<Fit>, opens: Option<Opens> },
    Join { spot: Spot, width: f32, depth: f32, channel: u8 },
    /// Width and depth are those of the area some conditions look at.
    Switch { spot: Spot, width: f32, depth: f32, channel: u8, rule: Rule },
    /// A platform that carries cars. `way`: from its place to the far end, across the heading, up and along it (m).
    Lift { spot: Spot, width: f32, depth: f32, way: V3, speed: f32, call: Call },
    /// Throws cars: `push` is added to their velocity, across the heading, up and along it (m/s).
    Jump { spot: Spot, width: f32, depth: f32, push: V3 },
    /// A level field and the cube on it, `size` high; without `there` only the field.
    Cube { spot: Spot, width: f32, depth: f32, size: f32, there: bool },
    /// Pushes or slows down (`slows`) a car it sees, by `strength` m/s. `off`: not while this channel is on.
    Tower { spot: Spot, range: f32, angle: f32, strength: f32, slows: bool, off: Option<u8> },
    /// `zone`: width, depth and height over the spot; `None`: wherever there is no zone.
    Gravity { spot: Spot, zone: Option<V3>, strength: f32, tilt: f32 },
    Grid { spot: Spot },
    /// The middle of the pitch, `length` along the heading from goal to goal.
    /// `bowl`: radius of the foot of its walls, 0 without walls of its own.
    Pitch { spot: Spot, width: f32, length: f32, bowl: f32 },
}

impl Object {
    /// First word of the line.
    pub fn word(&self) -> &'static str {
        match self {
            Object::ItemBox { .. } => "itembox",
            Object::Plate { .. } => "plate",
            Object::Gate { .. } => "gate",
            Object::Join { .. } => "join",
            Object::Switch { .. } => "switch",
            Object::Lift { .. } => "lift",
            Object::Jump { .. } => "jump",
            Object::Cube { .. } => "cube",
            Object::Tower { .. } => "tower",
            Object::Gravity { .. } => "gravity",
            Object::Grid { .. } => "grid",
            Object::Pitch { .. } => "pitch",
        }
    }

    fn limit(&self) -> usize {
        match self {
            Object::ItemBox { .. } => MAX_ITEM_BOXES,
            Object::Plate { .. } => MAX_PLATES,
            Object::Gate { .. } => MAX_GATES,
            Object::Join { .. } => MAX_JOINS,
            Object::Switch { .. } => MAX_SWITCHES,
            Object::Lift { .. } => MAX_LIFTS,
            Object::Jump { .. } => MAX_JUMPS,
            Object::Cube { .. } => MAX_CUBES,
            Object::Tower { .. } => MAX_TOWERS,
            Object::Gravity { .. } => MAX_GRAVITIES,
            Object::Grid { .. } => MAX_GRID,
            Object::Pitch { .. } => 1,
        }
    }

    /// `None`: the line does not start with the word of an object (also empty and comment lines).
    pub fn parse_line(line: &str) -> Option<Result<Object, String>> {
        let mut words = line.split('#').next().unwrap_or("").split_whitespace();
        let word = words.next()?;
        if !["itembox", "plate", "gate", "join", "switch", "lift", "jump", "cube", "tower", "gravity", "grid", "pitch"].contains(&word) {
            return None;
        }
        Some(parse(word, &mut words).and_then(|o| words.next().map_or(Ok(o), |w| Err(format!("{word}: `{w}` is too much")))))
    }

    /// Whether every value is within its limits; the editor asks before it stores an object.
    pub fn check(&self) -> Result<(), String> {
        let spot = self.spot();
        if !spot.ground.iter().all(|v| v.is_finite() && v.abs() <= MAX_COORDINATE) {
            return Err(format!("{}: position beyond {MAX_COORDINATE} m", self.word()));
        }
        if !(0.0..360.0).contains(&spot.heading) {
            return Err(format!("{}: heading outside 0 to 360", self.word()));
        }
        let (sizes, channel, cars) = match *self {
            Object::ItemBox { .. } | Object::Grid { .. } => return Ok(()),
            Object::Pitch { width, length, bowl, .. } => {
                if bowl != 0.0 && !(BOWLS.contains(&bowl) && width.min(length) >= BOWL_PITCH) {
                    return Err(format!("pitch: a bowl is {} to {} m, on a pitch of at least {BOWL_PITCH} m", BOWLS.start(), BOWLS.end()));
                }
                let fits = [width, length].iter().all(|s| PITCH_SIZES.contains(s));
                return if fits { Ok(()) } else { Err(format!("pitch: sizes are {} to {} m", PITCH_SIZES.start(), PITCH_SIZES.end())) };
            }
            Object::Plate { width, depth, channel, cars, .. } => ([width, depth], channel, cars),
            Object::Gate { width, height, channel, kind, fit, opens, .. } => {
                if fit.is_some() && !kind.moves() {
                    return Err("gate: bars fill no opening".into());
                }
                fit.map_or(Ok(()), |f| f.check())?;
                opens.map_or(Ok(()), |o| o.check())?;
                if kind.moves() && ![width, height].iter().all(|s| GATE_SIZES.contains(s)) {
                    return Err(format!("gate: one that moves is {} to {} m wide and high", GATE_SIZES.start(), GATE_SIZES.end()));
                }
                ([width, height], channel, 1)
            }
            Object::Join { width, depth, channel, .. } => ([width, depth], channel, 1),
            Object::Switch { width, depth, channel, rule, .. } => {
                rule.check().map_err(|e| format!("switch: {e}"))?;
                ([width, depth], channel, 1)
            }
            Object::Cube { width, depth, size, .. } => {
                if !CUBE_SIZES.contains(&size) || ![width, depth].iter().all(|s| *s >= size + CUBE_ROOM) {
                    return Err(format!("cube: {} to {} m, on a field {CUBE_ROOM} m larger", CUBE_SIZES.start(), CUBE_SIZES.end()));
                }
                ([width, depth], 0, 1)
            }
            Object::Tower { range, angle, strength, off, .. } => {
                if !(TOWER_RANGES.contains(&range) && TOWER_ANGLES.contains(&angle) && TOWER_STRENGTHS.contains(&strength)) {
                    return Err("tower: range, angle or strength beyond its limits".into());
                }
                ([1.0; 2], off.unwrap_or(0), 1)
            }
            Object::Gravity { zone, strength, tilt, .. } => {
                if !(GRAVITIES.contains(&strength) && TILTS.contains(&tilt)) {
                    return Err(format!("gravity: {} to {} times the usual, tilted by {} to {} degrees", GRAVITIES.start(), GRAVITIES.end(), TILTS.start(), TILTS.end()));
                }
                let [width, depth, height] = zone.unwrap_or([1.0; 3]);
                if !SIZES.contains(&height) {
                    return Err(format!("gravity: {} to {} m high", SIZES.start(), SIZES.end()));
                }
                ([width, depth], 0, 1)
            }
            Object::Jump { width, depth, push, .. } => {
                // The length of anything that is no number is none within the limits.
                if !JUMP_SPEEDS.contains(&math::length(push)) {
                    return Err(format!("jump: {} to {} m/s altogether", JUMP_SPEEDS.start(), JUMP_SPEEDS.end()));
                }
                ([width, depth], 0, 1)
            }
            Object::Lift { width, depth, way, speed, call, .. } => {
                if ![width, depth].iter().all(|s| LIFT_SIZES.contains(s)) {
                    return Err(format!("lift: sizes are {} to {} m", LIFT_SIZES.start(), LIFT_SIZES.end()));
                }
                // Written so that NaN fails.
                if !(way.iter().all(|w| w.abs() <= MAX_WAY) && math::length(way) >= MIN_WAY) {
                    return Err(format!("lift: the way is {MIN_WAY} m to {MAX_WAY} m along each axis"));
                }
                if !LIFT_SPEEDS.contains(&speed) {
                    return Err(format!("lift: {} to {} m/s", LIFT_SPEEDS.start(), LIFT_SPEEDS.end()));
                }
                match call {
                    Call::Channel(c) => ([width, depth], c, 1),
                    Call::Beat { on, off } => return rule::beat(on, off).map_err(|e| format!("lift: {e}")),
                }
            }
        };
        if !sizes.iter().all(|s| SIZES.contains(s)) {
            return Err(format!("{}: sizes are {} to {} m", self.word(), SIZES.start(), SIZES.end()));
        }
        if channel > MAX_CHANNEL {
            return Err(format!("{}: channels are 0 to {MAX_CHANNEL}", self.word()));
        }
        if !(1..=MAX_CARS).contains(&cars) {
            return Err(format!("{}: 1 to {MAX_CARS} cars", self.word()));
        }
        Ok(())
    }

    pub fn spot(&self) -> Spot {
        match *self {
            Object::ItemBox { ground } => Spot { ground, heading: 0.0 },
            Object::Plate { spot, .. } | Object::Gate { spot, .. } | Object::Join { spot, .. } | Object::Grid { spot } | Object::Pitch { spot, .. } => spot,
            Object::Switch { spot, .. } | Object::Lift { spot, .. } | Object::Jump { spot, .. } => spot,
            Object::Cube { spot, .. } | Object::Tower { spot, .. } | Object::Gravity { spot, .. } => spot,
        }
    }

    /// The same object somewhere else (an item box has no heading).
    pub fn moved(mut self, to: Spot) -> Object {
        let to = Spot { heading: turn(to.heading), ..to };
        match &mut self {
            Object::ItemBox { ground } => *ground = to.ground,
            Object::Plate { spot, .. } | Object::Gate { spot, .. } | Object::Join { spot, .. } | Object::Grid { spot } | Object::Pitch { spot, .. } => *spot = to,
            Object::Switch { spot, .. } | Object::Lift { spot, .. } | Object::Jump { spot, .. } => *spot = to,
            Object::Cube { spot, .. } | Object::Tower { spot, .. } | Object::Gravity { spot, .. } => *spot = to,
        }
        self
    }
}

/// Into 0..360; a value that is no number stays one and fails [`Object::check`].
pub fn turn(degrees: f32) -> f32 {
    let t = degrees.rem_euclid(360.0);
    // Just below 0 the remainder rounds up to 360.
    if t >= 360.0 { 0.0 } else { t }
}

fn parse<'a>(word: &str, words: &mut impl Iterator<Item = &'a str>) -> Result<Object, String> {
    fn next<'a, T: std::str::FromStr>(word: &str, what: &str, words: &mut impl Iterator<Item = &'a str>) -> Result<T, String> {
        let w = words.next().ok_or_else(|| format!("{word}: {what} missing"))?;
        w.parse().map_err(|_| format!("{word}: `{}` is no {what}", short(w)))
    }
    let mut number = |what: &str| next::<f32>(word, what, words);
    let ground = [number("x")?, number("y")?, number("z")?];
    if word == "itembox" {
        let o = Object::ItemBox { ground };
        return o.check().map(|()| o);
    }
    let spot = Spot { ground, heading: turn(number("heading")?) };
    if word == "grid" {
        let o = Object::Grid { spot };
        return o.check().map(|()| o);
    }
    if word == "tower" {
        let (range, angle, strength) = (number("range")?, number("angle")?, number("strength")?);
        let slows = match words.next() {
            Some("push") => false,
            Some("slow") => true,
            _ => return Err("tower: `push` or `slow` expected".into()),
        };
        let off = match words.next() {
            None => None,
            Some("off") => Some(next(word, "channel", words)?),
            Some(w) => return Err(format!("tower: `{}` is unknown", short(w))),
        };
        let o = Object::Tower { spot, range, angle, strength, slows, off };
        return o.check().map(|()| o);
    }
    if word == "gravity" {
        let first = words.next().ok_or("gravity: width missing")?;
        let mut number = |what: &str| next::<f32>(word, what, words);
        let zone = if first == "all" { None } else { Some([first.parse().map_err(|_| "gravity: no width".to_string())?, number("depth")?, number("height")?]) };
        let o = Object::Gravity { spot, zone, strength: number("strength")?, tilt: number("tilt")? };
        return o.check().map(|()| o);
    }
    let width = number("width")?;
    if word == "pitch" {
        let length = number("length")?;
        let bowl = match words.next() {
            None => 0.0,
            Some("bowl") => next::<f32>(word, "bowl", words)?,
            Some(w) => return Err(format!("{word}: `{}` is no bowl", short(w))),
        };
        let o = Object::Pitch { spot, width, length, bowl };
        return o.check().map(|()| o);
    }
    let second = number(if word == "gate" { "height" } else { "depth" })?;
    if word == "cube" {
        let size = number("size")?;
        let there = match words.next() {
            None => true,
            Some("empty") => false,
            Some(w) => return Err(format!("cube: `{}` is unknown", short(w))),
        };
        let o = Object::Cube { spot, width, depth: second, size, there };
        return o.check().map(|()| o);
    }
    if word == "jump" {
        let o = Object::Jump { spot, width, depth: second, push: [number("push across")?, number("push up")?, number("push along")?] };
        return o.check().map(|()| o);
    }
    if word == "lift" {
        let way = [number("way across")?, number("way up")?, number("way along")?];
        let speed = number("speed")?;
        let call = match words.next() {
            Some("on") => Call::Channel(next(word, "channel", words)?),
            Some("beat") => {
                let mut part = || words.next().ok_or("seconds missing".to_string()).and_then(rule::ticks).map_err(|e| format!("lift: {e}"));
                Call::Beat { on: part()?, off: part()? }
            }
            _ => return Err("lift: `on` or `beat` expected".into()),
        };
        let o = Object::Lift { spot, width, depth: second, way, speed, call };
        return o.check().map(|()| o);
    }
    let channel = next::<u8>(word, "channel", words)?;
    let o = match word {
        "gate" => {
            let kind = match words.next() {
                None => GateKind::Bars,
                Some(w) => GateKind::ALL.into_iter().find(|k| k.word() == w).ok_or_else(|| format!("gate: `{}` is no way to open", short(w)))?,
            };
            let mut tail = words.next();
            let fit = if tail == Some("in") { Some(Fit::parse(words)?) } else { None };
            if fit.is_some() {
                tail = words.next();
            }
            let opens = match tail {
                None => None,
                Some("opens") => Some(Opens::parse(words)?),
                Some(w) => return Err(format!("gate: `{}` is unknown", short(w))),
            };
            Object::Gate { spot, width, height: second, channel, kind, fit, opens }
        }
        "switch" => Object::Switch { spot, width, depth: second, channel, rule: Rule::parse(words).map_err(|e| format!("switch: {e}"))? },
        "join" => Object::Join { spot, width, depth: second, channel },
        _ => {
            let press = match words.next() {
                Some("hold") => Press::Hold,
                Some("latch") => Press::Latch,
                _ => return Err(format!("{word}: `hold` or `latch` expected")),
            };
            let cars = match words.next() {
                Some(w) => w.parse().map_err(|_| format!("{word}: 1 to {MAX_CARS} cars"))?,
                None => 1,
            };
            Object::Plate { spot, width, depth: second, channel, press, cars }
        }
    };
    o.check().map(|()| o)
}

impl std::fmt::Display for Object {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [x, y, z] = self.spot().ground;
        write!(f, "{} {x} {y} {z}", self.word())?;
        if !matches!(self, Object::ItemBox { .. }) {
            write!(f, " {}", self.spot().heading)?;
        }
        match *self {
            Object::ItemBox { .. } | Object::Grid { .. } => Ok(()),
            Object::Gate { width, height, channel, kind, fit, opens, .. } => {
                write!(f, " {width} {height} {channel}")?;
                if kind.moves() || opens.is_some() {
                    write!(f, " {}", kind.word())?;
                }
                fit.map_or(Ok(()), |x| write!(f, " {x}"))?;
                opens.map_or(Ok(()), |o| write!(f, " {o}"))
            }
            Object::Switch { width, depth, channel, rule, .. } => write!(f, " {width} {depth} {channel} {rule}"),
            Object::Lift { width, depth, way: [x, y, z], speed, call, .. } => {
                write!(f, " {width} {depth} {x} {y} {z} {speed}")?;
                match call {
                    Call::Channel(c) => write!(f, " on {c}"),
                    Call::Beat { on, off } => write!(f, " beat {} {}", Seconds(on), Seconds(off)),
                }
            }
            Object::Cube { width, depth, size, there, .. } => write!(f, " {width} {depth} {size}{}", if there { "" } else { " empty" }),
            Object::Tower { range, angle, strength, slows, off, .. } => {
                write!(f, " {range} {angle} {strength} {}", if slows { "slow" } else { "push" })?;
                off.map_or(Ok(()), |c| write!(f, " off {c}"))
            }
            Object::Gravity { zone, strength, tilt, .. } => {
                match zone {
                    Some([x, z, y]) => write!(f, " {x} {z} {y}")?,
                    None => write!(f, " all")?,
                }
                write!(f, " {strength} {tilt}")
            }
            Object::Jump { width, depth, push: [x, y, z], .. } => write!(f, " {width} {depth} {x} {y} {z}"),
            Object::Join { width, depth, channel, .. } => write!(f, " {width} {depth} {channel}"),
            Object::Pitch { width, length, bowl, .. } => {
                write!(f, " {width} {length}")?;
                if bowl > 0.0 { write!(f, " bowl {bowl}") } else { Ok(()) }
            }
            Object::Plate { width, depth, channel, press, cars, .. } => {
                write!(f, " {width} {depth} {channel} {}", if press == Press::Hold { "hold" } else { "latch" })?;
                if cars > 1 { write!(f, " {cars}") } else { Ok(()) }
            }
        }
    }
}

/// All objects of a track in the order of the file. Changed only through the methods, which keep the limits.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Objects {
    list: Vec<Object>,
    /// The `portal` lines ([`Course::portals`]): the rules of what slides through them only get the objects.
    portals: Vec<String>,
}

impl Objects {
    pub fn iter(&self) -> impl Iterator<Item = &Object> {
        self.list.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn get(&self, i: usize) -> Option<&Object> {
        self.list.get(i)
    }

    /// Returns the object's number; it holds until an object before it is removed.
    pub fn add(&mut self, o: Object) -> Result<usize, String> {
        o.check()?;
        if self.list.iter().filter(|p| p.word() == o.word()).count() >= o.limit() {
            return Err(format!("more than {} times {}", o.limit(), o.word()));
        }
        let numbered = |o: &Object| matches!(o, Object::Cube { .. } | Object::Tower { .. });
        let lifts = self.list.iter().chain([&o]).filter(|p| matches!(p, Object::Lift { .. })).count();
        if lifts > LIFTS_BESIDE && self.list.iter().chain([&o]).any(numbered) {
            return Err(format!("more than {LIFTS_BESIDE} times lift beside cubes and towers"));
        }
        self.list.push(o);
        Ok(self.list.len() - 1)
    }

    /// Puts another object of the same kind in its place (moved, other size or channel).
    pub fn replace(&mut self, i: usize, o: Object) -> Result<(), String> {
        o.check()?;
        match self.list.get_mut(i) {
            Some(old) if old.word() == o.word() => *old = o,
            Some(old) => return Err(format!("{} is no {}", o.word(), old.word())),
            None => return Err("no such object".into()),
        }
        Ok(())
    }

    pub fn move_to(&mut self, i: usize, to: Spot) -> Result<(), String> {
        let o = self.get(i).ok_or("no such object")?.moved(to);
        self.replace(i, o)
    }

    pub fn remove(&mut self, i: usize) -> Option<Object> {
        (i < self.list.len()).then(|| self.list.remove(i))
    }

    /// The object whose ground point is nearest to `p`, at most `radius` away.
    pub fn nearest(&self, p: V3, radius: f32) -> Option<usize> {
        let far = |o: &Object| math::distance(o.spot().ground, p);
        let near = self.list.iter().enumerate().map(|(i, o)| (i, far(o))).filter(|(_, d)| *d <= radius);
        near.min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
    }

    pub fn item_boxes(&self) -> impl Iterator<Item = V3> {
        self.list.iter().filter_map(|o| if let Object::ItemBox { ground } = o { Some(*ground) } else { None })
    }

    pub fn portals(&self) -> &[String] {
        &self.portals
    }

    /// Start places in their order.
    pub fn grid(&self) -> impl Iterator<Item = Spot> {
        self.list.iter().filter_map(|o| if let Object::Grid { spot } = o { Some(*spot) } else { None })
    }
}

impl std::fmt::Display for Objects {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.list.iter().try_for_each(|o| writeln!(f, "{o}"))
    }
}

/// What the physics takes for space.
const SPACE: [char; 3] = [' ', '\t', '\r'];

/// `ground open [name]`
fn open_ground(line: &str) -> Option<Ground> {
    let mut words = line.split(SPACE).filter(|w| !w.is_empty());
    if (words.next(), words.next()) != (Some("ground"), Some("open")) {
        return None;
    }
    let ground = Ground::from_name(words.next().unwrap_or(""))?;
    words.next().is_none().then_some(ground)
}

/// Everything a track says about the game modes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Course {
    /// Bits of [`MODES`] from the `needs` line.
    needs: u32,
    pub objects: Objects,
    items: ItemSet,
    /// The track lies on open ground, without the stadium. No mode: the race itself stays an ordinary one.
    /// ForeverValidator reads the same line (`cpp/fv_patches/zworld-open-ground.patch`).
    pub open_ground: bool,
    /// What it lies on there.
    pub ground: Ground,
    /// The track carries own blocks (`tmf_track3d::pieces`). They come by themselves; the line keeps versions that do not
    /// know them from racing on a track with holes, and such races never count.
    pub own_blocks: bool,
}

impl Course {
    pub fn parse(text: &str) -> Result<Course, String> {
        let mut lines = text.trim_start_matches('\u{feff}').lines().map(|l| l.split('#').next().unwrap_or("").trim_matches(SPACE)).enumerate();
        let mut first = lines.next().map_or("", |(_, l)| l).split_whitespace();
        if first.next() != Some(HEADER) {
            return Err(format!("the first line is not `{HEADER} {VERSION}`"));
        }
        match first.next().and_then(|v| v.parse::<u32>().ok()) {
            Some(FIRST_VERSION..=VERSION) if first.next().is_none() => {}
            Some(v) if v > VERSION => return Err(format!("written by a newer version (format {v}, this one reads {VERSION})")),
            _ => return Err("the format version is damaged".into()),
        }
        let mut out = Course::default();
        for (i, line) in lines.filter(|(_, l)| !l.is_empty()) {
            out.line(line).map_err(|e| format!("line {}: {e}", i + 1))?;
        }
        Ok(out)
    }

    fn line(&mut self, line: &str) -> Result<(), String> {
        if let Some(o) = Object::parse_line(line) {
            return self.objects.add(o?).map(|_| ());
        }
        let mut words = line.split_whitespace();
        match words.next() {
            Some("needs") => words.try_for_each(|w| self.need(w)),
            Some("portal") => self.add_portal(line),
            Some("items-allowed") => ItemSet::parse(&line["items-allowed".len()..]).map(|s| self.items = s),
            Some("ground") => {
                let ground = open_ground(line).ok_or("ground: `open` and one of the known grounds expected")?;
                // The first line counts, as in the physics.
                if !std::mem::replace(&mut self.open_ground, true) {
                    self.ground = ground;
                }
                Ok(())
            }
            Some("blocks") => match (words.next(), words.next()) {
                (Some("own"), None) => {
                    self.own_blocks = true;
                    Ok(())
                }
                _ => Err("blocks: `own` expected".into()),
            },
            w => Err(format!("`{}` is unknown", short(w.unwrap_or("")))),
        }
    }

    /// A mode the objects do not show by themselves (`collision`, `firewater`).
    pub fn need(&mut self, mode: &str) -> Result<(), String> {
        let i = MODES.iter().position(|m| *m == mode).ok_or_else(|| format!("the mode `{}` is unknown", short(mode)))?;
        self.needs |= 1 << i;
        Ok(())
    }

    /// Takes a mode back; one the objects need stays.
    pub fn need_not(&mut self, mode: &str) {
        if let Some(i) = MODES.iter().position(|m| *m == mode) {
            self.needs &= !(1 << i);
        }
    }

    pub fn needs(&self, mode: &str) -> bool {
        MODES.iter().position(|m| *m == mode).is_some_and(|i| self.needs & 1 << i != 0) || self.shows(mode)
    }

    /// Whether the objects need the mode.
    fn shows(&self, mode: &str) -> bool {
        match mode {
            "items" => self.objects.item_boxes().next().is_some(),
            "coop" => {
                let machines = self.shows("machines");
                self.objects.iter().any(|o| match o {
                    Object::Join { .. } => true,
                    Object::Plate { cars, .. } => *cars > 1 || !machines,
                    Object::Gate { .. } => !machines,
                    _ => false,
                })
            }
            "machines" => self.objects.iter().any(|o| matches!(o, Object::Switch { .. } | Object::Lift { .. } | Object::Jump { .. } | Object::Cube { .. } | Object::Tower { .. } | Object::Gravity { .. }) || matches!(o, Object::Gate { kind, opens, .. } if kind.moves() || opens.is_some())),
            "portal" => !self.objects.portals.is_empty(),
            "football" => self.objects.iter().any(|o| matches!(o, Object::Pitch { .. })),
            _ => false,
        }
    }

    /// The gates follow the rules of co-op: open for somebody alone, and for who is left behind. Otherwise they are
    /// machines like the others.
    pub fn gates_need_help(&self) -> bool {
        self.needs("coop")
    }

    /// Forgets the names of modes the objects show anyway. The writer names every mode; whoever changes the objects
    /// afterwards must not keep a mode only because it was written down.
    pub fn forget_shown(&mut self) {
        for (i, m) in MODES.iter().enumerate() {
            if self.shows(m) {
                self.needs &= !(1 << i);
            }
        }
    }

    /// Every mode the track needs, named or shown by its objects.
    pub fn modes(&self) -> impl Iterator<Item = &'static str> {
        MODES.into_iter().filter(|m| self.needs(m))
    }

    /// Items the track allows; all without an `items-allowed` line.
    pub fn items_allowed(&self) -> ItemSet {
        self.items
    }

    pub fn allow_items(&mut self, set: ItemSet) {
        self.items = set;
    }

    /// The `portal` lines as they stand in the text, without comments.
    pub fn portals(&self) -> &[String] {
        self.objects.portals()
    }

    /// A line of the portals; its first word is `portal`.
    pub fn add_portal(&mut self, line: &str) -> Result<(), String> {
        let line = line.trim();
        if line.split_whitespace().next() != Some("portal") || line.len() > MAX_PORTAL_LINE || line.contains(['\n', '\r', '#']) {
            return Err("not a portal line".into());
        }
        let surface = crate::portals::is_surface(line);
        let most = if surface { MAX_SURFACES } else { MAX_PORTALS };
        if self.objects.portals.iter().filter(|l| crate::portals::is_surface(l) == surface).count() >= most {
            return Err(format!("more than {most} times portal"));
        }
        self.objects.portals.push(line.into());
        Ok(())
    }

    pub fn clear_portals(&mut self) {
        self.objects.portals.clear();
    }
}

fn short(word: &str) -> String {
    word.chars().take(20).collect()
}

impl std::fmt::Display for Course {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "{HEADER} {}", if self.needs("machines") { VERSION } else { FIRST_VERSION })?;
        let modes: Vec<_> = self.modes().collect();
        if !modes.is_empty() {
            writeln!(f, "needs {}", modes.join(" "))?;
        }
        if self.items != ItemSet::ALL {
            writeln!(f, "{}", format!("items-allowed {}", self.items).trim_end())?;
        }
        if self.open_ground {
            writeln!(f, "{}", format!("ground open {}", self.ground.name()).trim_end())?;
        }
        if self.own_blocks {
            writeln!(f, "blocks own")?;
        }
        write!(f, "{}", self.objects)?;
        self.objects.portals.iter().try_for_each(|p| writeln!(f, "{p}"))
    }
}

/// Name of the file of the track `uid`. The uid comes out of the track file: anything that could be a path is refused,
/// and so is what is too short for a uid (Windows reserves names like `CON`).
pub fn file_name(uid: &str) -> Option<String> {
    let plain = uid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    (plain && (8..=64).contains(&uid.len())).then(|| format!("{uid}.txt"))
}

fn file(dir: &Path, uid: &str) -> Result<PathBuf, String> {
    file_name(uid).map(|n| dir.join(n)).ok_or_else(|| "this track has no usable id".into())
}

/// The text of the track `uid` in `dir` (the client passes `tmf_paths::modes_dir`); `Ok(None)` without a file.
pub fn load(dir: &Path, uid: &str) -> Result<Option<Course>, String> {
    let f = match std::fs::File::open(file(dir, uid)?) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let mut text = String::new();
    f.take(MAX_FILE_BYTES + 1).read_to_string(&mut text).map_err(|e| e.to_string())?;
    if text.len() as u64 > MAX_FILE_BYTES {
        return Err(format!("larger than {} KiB", MAX_FILE_BYTES / 1024));
    }
    Course::parse(&text).map(Some)
}

/// Writes next to the file first, so that a crash never leaves half of one.
pub fn save(dir: &Path, uid: &str, course: &Course) -> Result<(), String> {
    let path = file(dir, uid)?;
    let part = path.with_extension("part");
    std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&part, course.to_string()))
        .and_then(|()| std::fs::rename(&part, &path))
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "\u{feff}opentmf-mode 1 # a section\n\nneeds collision\nitembox 528 9.5 200\r\nplate 528 9.5 230 0 8 4 1 hold\nplate 1 2 3 90 8 4 2 latch 2 # both\n\
        gate 528 9.5 260 450 16 4 1\njoin -5.25 9.5 300 -90 16 10 2\ngrid 524 9.5 139 0\ngrid 532 9.5 139 0\n";

    #[test]
    fn the_item_list_survives() {
        for (line, words) in [("items-allowed oil  boost", "boost oil"), ("items-allowed", "")] {
            let c = Course::parse(&format!("{HEADER} 1\n{line}\n")).unwrap();
            assert_eq!(c.items_allowed().to_string(), words);
            assert_eq!(Course::parse(&c.to_string()).unwrap(), c);
            assert_eq!(c.modes().count(), 0, "the list alone asks for nothing");
        }
        assert!(Course::parse(&format!("{HEADER} 1\nitems-allowed sun")).is_err());
        assert!(!Course::default().to_string().contains("items"));
    }

    #[test]
    fn open_ground_is_no_mode_and_survives() {
        let c = Course::parse(&format!("{HEADER} 1\nground  open # no stadium\n")).unwrap();
        assert!(c.open_ground && c.modes().count() == 0 && c != Course::default());
        assert_eq!(c.to_string(), "opentmf-mode 1\nground open\n");
        assert_eq!(Course::parse(&c.to_string()).unwrap(), c);
        assert!(!Course::parse(TEXT).unwrap().open_ground);
        for g in Ground::ALL {
            let c = Course { open_ground: true, ground: g, ..Course::default() };
            assert_eq!(Course::parse(&c.to_string()), Ok(c.clone()));
        }
        let twice = Course::parse(&format!("{HEADER} 1\nground open moon\nground open sand")).unwrap();
        assert_eq!(twice.ground, Ground::Moon);
        for bad in ["ground", "ground dirt", "ground open 1", "ground open Moon", "ground open moon 1", "ground moon", "blocks", "blocks some", "blocks own 1"] {
            assert!(Course::parse(&format!("{HEADER} 1\n{bad}")).is_err(), "{bad}");
        }
    }

    #[test]
    fn own_blocks_are_no_mode_and_survive() {
        let c = Course::parse(&format!("{HEADER} 1\nblocks own\n")).unwrap();
        assert!(c.own_blocks && c.modes().count() == 0 && c != Course::default());
        assert_eq!(c.to_string(), "opentmf-mode 1\nblocks own\n");
    }

    #[test]
    fn every_kind_is_read_and_written_back() {
        let course = Course::parse(TEXT).unwrap();
        assert_eq!(Course::parse(&course.to_string()), Ok(Course { needs: 0b10_0011, ..course.clone() }), "the writer names every mode");
        let o = course.objects;
        assert_eq!(o.len(), 7);
        assert_eq!(o.item_boxes().collect::<Vec<_>>(), [[528.0, 9.5, 200.0]]);
        assert_eq!(o.grid().map(|s| s.ground[0]).collect::<Vec<_>>(), [524.0, 532.0]);
        assert_eq!(
            o.get(2),
            Some(&Object::Plate { spot: Spot { ground: [1.0, 2.0, 3.0], heading: 90.0 }, width: 8.0, depth: 4.0, channel: 2, press: Press::Latch, cars: 2 })
        );
        assert_eq!((o.get(3).unwrap().spot().heading, o.get(4).unwrap().spot().heading), (90.0, 270.0));
    }

    #[test]
    fn a_track_names_its_modes() {
        let modes = |t: &str| Course::parse(&format!("opentmf-mode 1\n{t}")).map(|c| c.modes().collect::<Vec<_>>());
        assert_eq!(modes(""), Ok(vec![]));
        assert_eq!(modes("needs items coop portal collision"), Ok(vec!["collision", "coop", "items", "portal"]));
        assert_eq!(modes("itembox 1 2 3\nportal a b c"), Ok(vec!["items", "portal"]), "shown by the objects");
        assert_eq!(modes("grid 1 2 3 0"), Ok(vec![]), "a start grid is no mode");
        assert!(modes("needs items time-travel").unwrap_err().contains("time-travel"));
        let mut c = Course::parse(TEXT).unwrap();
        c.need_not("collision");
        c.need_not("items");
        assert_eq!(c.modes().collect::<Vec<_>>(), ["coop", "items"], "its boxes still need the items");
        let mut c = Course::parse("opentmf-mode 1\nneeds items collision portal\nitembox 1 2 3").unwrap();
        c.forget_shown();
        assert_eq!(c.modes().collect::<Vec<_>>(), ["collision", "items", "portal"]);
        c.objects.remove(0);
        assert_eq!(c.modes().collect::<Vec<_>>(), ["collision", "portal"], "without its box no items");
    }

    const MACHINES: &str = "opentmf-mode 2\nneeds machines\nplate 1 2 3 90 8 4 2 latch\ngate 528 9.5 260 0 16 6 1 slide\ngate 528 9.5 280 0 16 6 1 roll\ngate 528 9.5 280 0 16 6 1 iris\n\
        gate 528 9.5 280 0 16 6 1\nswitch 528 9.5 300 0 16 8 3 any 2.5 speed 200 1000 not on 2 beat 3 4.5\nlift 528 9.5 320 90 12 10 -4 8.5 0 5 on 4\nlift 528 9.5 340 0 12 10 0 0 30 7.5 beat 4 6.25\njump 528 9.5 360 0 8 4 0 14 -2.5\n";

    #[test]
    fn machines_are_read_and_written_back() {
        let c = Course::parse(MACHINES).unwrap();
        assert_eq!(c.to_string(), MACHINES);
        assert_eq!(c.modes().collect::<Vec<_>>(), ["machines"], "plates and gates between machines are no co-op");
        assert!(!c.gates_need_help());
        for more in ["join 1 2 3 0 8 8 1", "plate 1 2 3 0 8 8 1 hold 2", "needs coop"] {
            assert_eq!(Course::parse(&format!("{MACHINES}{more}")).unwrap().modes().collect::<Vec<_>>(), ["coop", "machines"], "{more}");
        }
        let old = Course::parse(TEXT).unwrap();
        assert!(old.to_string().starts_with("opentmf-mode 1\n") && !old.needs("machines"), "older programs read what has none");
    }

    #[test]
    fn other_versions_are_named() {
        assert!(Course::parse("opentmf-mode 3\nwhatever 1").unwrap_err().contains("newer version"));
        for bad in ["", "\n", "itembox 1 2 3", "opentmf-mode", "opentmf-mode x", "opentmf-mode 0", "opentmf-mode 1 1", "opentmf-mode 99999999999"] {
            assert!(Course::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn portal_lines_are_kept_for_the_portals() {
        let mut c = Course::parse("opentmf-mode 1\nportal 1 2 3 # blue\n").unwrap();
        assert_eq!(c.portals(), ["portal 1 2 3"]);
        assert_eq!(Course::parse(&c.to_string()).unwrap().portals(), c.portals());
        for bad in ["gate 1", "portal 1\ngate 2", "portal #", &format!("portal {}", "1".repeat(200))] {
            assert!(c.add_portal(bad).is_err(), "{bad}");
        }
        (1..MAX_PORTALS).for_each(|_| c.add_portal("portal").unwrap());
        assert!(c.add_portal("portal").is_err());
        (0..MAX_SURFACES).for_each(|_| c.add_portal("portal on wall").unwrap());
        assert!(c.add_portal("portal on wall").is_err());
    }

    #[test]
    fn bad_lines_are_errors_with_their_number() {
        for bad in [
            "itembox 1 2", "itembox 1 2 nan", "itembox 1 inf 3", "itembox 1 2 1e9", "itembox 1 2 3 4", "itembox a b c", "plate 1 2 3 0 8 4 1",
            "plate 1 2 3 0 8 4 1 press", "plate 1 2 3 0 8 4 64 hold", "plate 1 2 3 0 8 4 -1 hold", "plate 1 2 3 0 8 4 1 hold 0",
            "plate 1 2 3 0 0 4 1 hold", "gate 1 2 3 0 1e30 4 1", "gate 1 2 3 nan 8 4 1", "gate 1 2 3 0 8 4", "join 1 2 3 0 8 4 1 2",
            "grid 1 2 3", "tree 1 2 3", "Gate", "\u{0}", "gate 1 2 3 0 8 4 1 swing", "gate 1 2 3 0 8 4 1 slide 1", "gate 1 2 3 0 60 4 1 roll", "gate 1 2 3 0 8 2 1 iris",
            "switch 1 2 3 0 8 4 1", "switch 1 2 3 0 8 4 64 all hold on 1", "switch 1 2 3 0 0 4 1 all hold on 1", "switch 1 2 3 0 8 4 1 all hold on 64",
            "lift 1 2 3 0 8 8 0 5 0 4", "lift 1 2 3 0 8 8 0 0 0 4 on 1", "lift 1 2 3 0 8 8 0 201 0 4 on 1", "lift 1 2 3 0 8 8 0 nan 0 4 on 1", "lift 1 2 3 0 2 8 0 5 0 4 on 1",
            "lift 1 2 3 0 8 8 0 5 0 21 on 1", "lift 1 2 3 0 8 8 0 5 0 4 on 64", "lift 1 2 3 0 8 8 0 5 0 4 beat 0 1", "lift 1 2 3 0 8 8 0 5 0 4 beat 1", "jump 1 2 3 0 8 8 0 0 0", "jump 1 2 3 0 8 8 0 101 0", "jump 1 2 3 0 8 8 0 nan 0", "jump 1 2 3 0 8 8 0 9", "jump 1 2 3 0 0 8 0 9 0", "lift 1 2 3 0 8 8 0 5 0 4 on 1 2",
            "cube 1 2 3 0 9 9", "cube 1 2 3 0 9 4 3", "cube 1 2 3 0 900 9 3", "cube 1 2 3 0 9 9 5", "cube 1 2 3 0 9 9 nan", "cube 1 2 3 0 9 9 3 full", "cube 1 2 3 0 9 9 3 empty 1",
            "tower 1 2 3 0 40 90 9", "tower 1 2 3 0 400 90 9 push", "tower 1 2 3 0 40 0 9 push", "tower 1 2 3 0 40 90 nan slow", "tower 1 2 3 0 40 90 9 push off 64", "tower 1 2 3 0 40 90 9 push on 3", "tower 1 2 3 0 40 90 9 push off",
            "gravity 1 2 3 0 9 9 9 4 0", "gravity 1 2 3 0 9 9 9 1 181", "gravity 1 2 3 0 all 1", "gravity 1 2 3 0 9 9 0 1 0", "gravity 1 2 3 0 9 all 9 1 0", "gravity 1 2 3 0 nan 9 9 1 0", "gravity 1 2 3 0 all nan 0",
        ] {
            let e = Course::parse(&format!("opentmf-mode 1\n{bad}")).expect_err(bad);
            assert!(e.starts_with("line 2: "), "{bad}: {e}");
        }
    }

    #[test]
    fn any_bytes_are_survived() {
        let mut x = 1u64;
        let words = ["plate", "gate", "itembox", "1", "-0", "hold", "1e38", "-1e-45", "#", "\n", " ", "\u{feff}", "é", "255", "NaN", "\r", "needs", "items", "portal", "switch", "lift", "jump", "cube", "tower", "gravity", "push", "off", "empty", "3", "all", "any", "latch", "on", "not", "beat", "speed", "slide", "8", "8", "8"];
        for _ in 0..5000 {
            let mut text = String::from("opentmf-mode 1\n");
            for _ in 0..24 {
                x = crate::rng::mix(x, 1);
                text.push_str(words[(x % words.len() as u64) as usize]);
                text.push(if x & 0x100 == 0 { ' ' } else { '\n' });
            }
            let _ = Course::parse(&text[(x % 16) as usize..].replace('\u{feff}', "?"));
            if let Ok(c) = Course::parse(&text) {
                let again = Course::parse(&c.to_string()).unwrap();
                assert_eq!(again.objects, c.objects, "with the portals");
            }
        }
    }

    #[test]
    fn other_lines_are_left_to_their_reader() {
        assert_eq!(Object::parse_line("laps = 3"), None);
        assert_eq!(Object::parse_line("  # gate 1 2 3"), None);
        assert_eq!(Object::parse_line(" grid 1 2 3 90 # pole"), Some(Ok(Object::Grid { spot: Spot { ground: [1.0, 2.0, 3.0], heading: 90.0 } })));
        assert!(Object::parse_line("grid = 1 2 3 90").unwrap().is_err());
    }

    #[test]
    fn cubes_towers_and_gravity_are_read_and_written_back() {
        let lines = ["cube 1 2 3 90 24 16 3", "cube 1 2 3 0 5 5 2.5 empty", "tower 1 2 3 180 40 90 14 push off 5", "tower 1 2 3 0 10 360 1 slow", "gravity 1 2 3 0 32 30 20 0.3 45", "gravity 1 2 3 0 all 0.17 0"];
        for l in lines {
            let c = Course::parse(&format!("opentmf-mode 2\n{l}")).unwrap();
            assert_eq!(c.objects.to_string().trim(), l);
            assert_eq!(c.modes().collect::<Vec<_>>(), ["machines"], "{l}: such a race never counts as an ordinary one");
            assert_eq!(c.objects.get(0).unwrap().moved(Spot { ground: [7.0; 3], heading: 10.0 }).spot().ground, [7.0; 3]);
        }
        let all = |n: usize, l: &str| Course::parse(&format!("opentmf-mode 2\n{}", format!("{l}\n").repeat(n)));
        assert!(all(MAX_CUBES, lines[0]).is_ok() && all(MAX_CUBES + 1, lines[0]).is_err());
        assert!(all(MAX_TOWERS, lines[2]).is_ok() && all(MAX_TOWERS + 1, lines[2]).is_err());
        // The last numbers of the lifts belong to the cubes and towers.
        let lifts = "lift 1 2 3 0 8 8 0 5 0 4 on 1\n";
        assert!(all(1, &format!("{}{}", lifts.repeat(LIFTS_BESIDE), lines[0])).is_ok());
        assert!(all(1, &format!("{}{}", lifts.repeat(LIFTS_BESIDE + 1), lines[0])).is_err());
        assert!(all(1, &format!("{}\n{}", lines[2], lifts.repeat(LIFTS_BESIDE + 1))).is_err());
        assert!(all(1, &format!("{}\n{}", lines[4], lifts.repeat(MAX_LIFTS))).is_ok());
    }

    #[test]
    fn single_objects_can_be_changed_within_the_limits() {
        let mut o = Course::parse(TEXT).unwrap().objects;
        let i = o.nearest([527.0, 9.5, 259.0], 5.0).unwrap();
        assert_eq!(o.get(i).unwrap().word(), "gate");
        assert_eq!(o.nearest([0.0, 500.0, 0.0], 5.0), None);
        o.move_to(i, Spot { ground: [1.0, 2.0, 3.0], heading: -90.0 }).unwrap();
        assert_eq!(o.get(i).unwrap().spot(), Spot { ground: [1.0, 2.0, 3.0], heading: 270.0 });
        assert!(o.move_to(i, Spot { ground: [f32::NAN, 0.0, 0.0], heading: 0.0 }).is_err());
        assert!(o.replace(i, Object::ItemBox { ground: [0.0; 3] }).is_err());
        assert_eq!((o.remove(i).unwrap().word(), o.len(), o.remove(99)), ("gate", 6, None));
        let gate = Object::Gate { spot: Spot::default(), width: 8.0, height: 4.0, channel: 0, kind: GateKind::Bars, fit: None, opens: None };
        for _ in 0..MAX_GATES {
            o.add(gate).unwrap();
        }
        assert!(o.add(gate).is_err());
        assert!(o.add(Object::ItemBox { ground: [0.0; 3] }).is_ok(), "each kind has its own limit");
    }

    #[test]
    fn the_heading_turns_from_z_to_x() {
        let s = Spot { ground: [10.0, 1.0, 20.0], heading: 90.0 };
        assert!(math::distance(s.forward(), [1.0, 0.0, 0.0]) < 1e-6);
        assert!(math::distance(s.local([15.0, 3.0, 18.0]), [2.0, 2.0, 5.0]) < 1e-5);
        assert_eq!(Spot::default().local([1.0, 2.0, 3.0]), [1.0, 2.0, 3.0]);
        assert_eq!(turn(-1e-9), 0.0);
    }

    #[test]
    fn files_are_named_by_the_uid_only() {
        assert_eq!(file_name("aBc_-0123456789").as_deref(), Some("aBc_-0123456789.txt"));
        for bad in ["", "CON", "..\\..\\evil", "../../../evil", "C:12345678", "uid with space", "ünicodeuid"] {
            assert_eq!(file_name(bad), None, "{bad}");
        }
        assert_eq!(file_name(&"a".repeat(65)), None);
    }

    #[test]
    fn a_file_comes_back_as_it_was_saved() {
        let dir = std::env::temp_dir().join(format!("tmf-modes-{}", std::process::id()));
        let o = Course::parse(&Course::parse(TEXT).unwrap().to_string()).unwrap();
        assert_eq!(load(&dir, "test-track-uid"), Ok(None));
        save(&dir, "test-track-uid", &o).unwrap();
        assert_eq!(load(&dir, "test-track-uid"), Ok(Some(o.clone())));
        save(&dir, "test-track-uid", &Course::default()).unwrap();
        assert_eq!(load(&dir, "test-track-uid"), Ok(Some(Course::default())), "written over");
        std::fs::write(dir.join("test-track-uid.txt"), vec![b'#'; MAX_FILE_BYTES as usize + 1]).unwrap();
        assert!(load(&dir, "test-track-uid").is_err());
        assert!(save(&dir, "../x", &o).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
