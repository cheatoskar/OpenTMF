//! Car football: two teams, one ball, two goals. The pitch is a flat rectangle that stands on the track as one object
//! ([`Object::Pitch`]); its walls and its ceiling are the rules' own; [`Pitch::walls`] are for the cars. So the ball needs nothing
//! from the physics engine or the files of the game, and rolls on every machine and on a server alike.
//!
//! What a car can do more than on the road is in [`flight`], every number that decides how it feels in [`feel`].

pub mod arena;
pub mod bowl;
pub mod feel;
pub mod flight;

use std::collections::VecDeque;

use crate::coop::GateBox;
use crate::math::{self, V3};
use crate::objects::{Object, Objects, Spot};
use crate::options::FootballOptions;
use crate::race::Race;
use crate::ruleset::ModeRules;
use crate::{Effect, End, Event, Outcome, TICK_S, View};

use feel::*;

pub const BALL_RADIUS: f32 = 2.2;

/// Ticks out of a bowl until a car is put back.
const AWAY_TICKS: u32 = 30;
/// Ticks without anybody in the other team until the match is over: a lost connection may come back.
const ALONE_TICKS: u32 = 500;
/// Farthest start from the middle, for the first row.
const KICKOFF_BACK: f32 = 62.0;
/// Nobody is put nearer to another car.
const CLEAR: f32 = 5.0;
/// Faster than this a car does not stand on its place.
const STILL: f32 = 12.0;

/// Below this speed towards the ground the ball stays on it.
const REST: f32 = 0.8;
/// The same towards a wall with a round foot, where the way turns a little with every tick.
const REST_ON_WALL: f32 = 4.0;

/// Half of the body, and its middle above the car's origin.
const CAR_HALF: V3 = [1.05, 0.55, 2.15];
const CAR_MIDDLE: f32 = 0.55;
/// Height of a car's origin above the ground it stands on.
pub const STANDS: f32 = 0.3;

/// The rectangle: `spot` is its middle, the heading points from the goal of team 0 to that of team 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pitch {
    pub spot: Spot,
    pub width: f32,
    pub length: f32,
    /// Radius of the foot of the walls ([`bowl`]); 0: upright walls that nobody drives up.
    pub bowl: f32,
}

impl Pitch {
    pub fn of(objects: &Objects) -> Option<Pitch> {
        objects.iter().find_map(|o| if let Object::Pitch { spot, width, length, bowl } = *o { Some(Pitch { spot, width, length, bowl }) } else { None })
    }

    /// A quarter of the width, in the size of cars.
    pub fn goal_width(&self) -> f32 {
        if self.bowl > 0.0 { (self.width * 0.17).clamp(18.0, 34.0) } else { (self.width * 0.28).clamp(9.0, 26.0) }
    }

    pub fn goal_height(&self) -> f32 {
        if self.bowl > 0.0 { self.bowl.max(8.0) + 1.0 } else { 7.0 }
    }

    /// Room behind the goal line.
    pub fn goal_depth(&self) -> f32 {
        if self.bowl > 0.0 { 9.0 } else { 6.0 }
    }

    /// The roof of a bowl, else an invisible ceiling.
    pub fn ceiling(&self) -> f32 {
        if self.bowl > 0.0 { 36.0 } else { 26.0 }
    }

    /// Radius of the way from the walls to the roof, less than that of the corners.
    pub fn brow(&self) -> f32 {
        if self.bowl > 0.0 { 12.0 } else { 0.0 }
    }

    /// Radius of the corners, seen from above: more than that of the foot of the walls.
    pub fn corner(&self) -> f32 {
        if self.bowl > 0.0 { self.bowl + 10.0 } else { 0.0 }
    }

    /// `p` in the world, from across, up and along.
    pub fn world(&self, p: V3) -> V3 {
        math::add(self.spot.ground, self.turned(p))
    }

    /// The same for a direction.
    pub fn turned(&self, d: V3) -> V3 {
        let [s, _, c] = self.spot.forward();
        [d[0] * c + d[2] * s, d[1], d[2] * c - d[0] * s]
    }

    pub fn local_direction(&self, d: V3) -> V3 {
        let [s, _, c] = self.spot.forward();
        [d[0] * c - d[2] * s, d[1], d[0] * s + d[2] * c]
    }

    /// Beyond everything a car can reach from within: behind the walls, over the roof or under the ground.
    fn is_far_out(&self, at: V3) -> bool {
        let p = self.spot.local(at);
        let deep = if self.in_opening(p) { self.goal_depth() } else { 0.0 };
        // Within the walls, but behind their foot or their brow.
        let behind = self.bowl > 0.0 && p[1] > 0.5 && !self.in_opening(p) && self.side(p).0 < -1.0;
        behind || p[0].abs() > self.width * 0.5 + 1.0 || p[2].abs() > self.length * 0.5 + deep + 1.0 || !(-2.0..self.ceiling() + 1.0).contains(&p[1])
    }

    /// What keeps the cars in: around the pitch, and around the inside of the goals. A bowl has walls of its own.
    pub fn walls(&self) -> Vec<GateBox> {
        if self.bowl > 0.0 {
            return Vec::new();
        }
        let (ceiling, goal_height, goal_depth) = (self.ceiling(), self.goal_height(), self.goal_depth());
        // Thicker than the way of a fast car in one tick.
        const THICK: f32 = 2.0;
        let (w, l, g) = (self.width * 0.5, self.length * 0.5, self.goal_width() * 0.5);
        let mut out = Vec::new();
        // From its lowest and highest corner, seen from the middle.
        let mut wall = |a: V3, b: V3| {
            let half = math::scale(math::sub(b, a), 0.5);
            out.push(GateBox { center: self.world(math::add(a, half)), forward: self.turned([0.0, 0.0, 1.0]), half });
        };
        for x in [-w - THICK, w] {
            wall([x, -1.0, -l - THICK], [x + THICK, ceiling, l + THICK]);
        }
        for near in [-l, l] {
            let z = |from: f32, to: f32| if near < 0.0 { (near - to, near - from) } else { (near + from, near + to) };
            let (front, back) = (z(0.0, THICK), z(goal_depth, goal_depth + THICK));
            let deep = z(0.0, goal_depth);
            wall([-w, -1.0, front.0], [-g, ceiling, front.1]);
            wall([g, -1.0, front.0], [w, ceiling, front.1]);
            wall([-g, goal_height, deep.0], [g, ceiling, deep.1]);
            wall([-g - THICK, -1.0, back.0], [g + THICK, goal_height, back.1]);
            for x in [-g - THICK, g] {
                wall([x, -1.0, deep.0], [x + THICK, goal_height, deep.1]);
            }
        }
        out
    }

    /// Where player number `n` of the `of` of a team starts: in its own half and looking at the ball. The outer ones stand
    /// in front of those farther inside; what one team has, the other one has too, turned around the middle.
    pub fn place(&self, team: usize, n: usize, of: usize) -> Spot {
        let (row, n) = (n / 5, n % 5);
        // To the side and back, in steps.
        let (x, z) = match (of.saturating_sub(5 * row).clamp(n + 1, 5), n) {
            (1, _) | (3, 2) => (0.0, 1.0),
            (2 | 3, _) => ([-1.2, 1.2][n], 0.0),
            (4, _) => [(-1.9, 0.0), (1.9, 0.0), (-0.7, 1.0), (0.7, 1.0)][n],
            _ => [(-2.0, 0.0), (2.0, 0.0), (-1.0, 1.0), (1.0, 1.0), (0.0, 2.0)][n],
        };
        let back = self.kickoff_line() + (z + 3.0 * row as f32) * self.kickoff_step();
        self.facing(team, [x * self.kickoff_side(), back.min(self.kickoff_end())])
    }

    /// Number `n` of the `of` of a team as one number out of how many there are in both teams: how a server tells a player
    /// where to start; [`Pitch::told`] reads it.
    pub fn word(team: usize, n: usize, of: usize) -> (u8, u8) {
        ((2 * n + team) as u8, 2 * of as u8)
    }

    /// Team, number and size of the team.
    pub fn told((at, of): (u8, u8)) -> (usize, usize, usize) {
        (usize::from(at % 2), usize::from(at / 2), usize::from(of / 2).max(1))
    }

    fn kickoff_line(&self) -> f32 {
        (0.30 * self.length).min(KICKOFF_BACK)
    }

    /// The last row before the goal line, on level ground.
    fn kickoff_end(&self) -> f32 {
        self.length * 0.5 - self.bowl - 4.0
    }

    fn kickoff_step(&self) -> f32 {
        ((self.kickoff_end() - self.kickoff_line()) * 0.5).min(10.0)
    }

    fn kickoff_side(&self) -> f32 {
        (self.width * 0.11).clamp(4.0, 9.0)
    }

    /// `at`: to the side and back from the middle, as `team` sees it.
    fn facing(&self, team: usize, at: [f32; 2]) -> Spot {
        let side = if team == 0 { -1.0 } else { 1.0 };
        let heading = f64::from(-at[0]).atan2(f64::from(at[1])).to_degrees() as f32 + if team == 0 { 0.0 } else { 180.0 };
        Spot { ground: self.world([-side * at[0], 0.0, side * at[1]]), heading: crate::objects::turn(self.spot.heading + heading) }
    }

    /// [`Pitch::place`], or the nearest free one that is nobody's if a car stands there. `taken`: where the others are.
    pub fn free_place(&self, team: usize, n: usize, of: usize, taken: &[V3]) -> Spot {
        let free = |s: &Spot, others: &[V3]| others.iter().all(|o| math::distance(*o, s.ground) > CLEAR);
        let own = self.place(team, n, of);
        if free(&own, taken) {
            return own;
        }
        let of_others: Vec<V3> = (0..of).map(|i| self.place(team, i, of).ground).collect();
        let (from, to) = (self.kickoff_line(), self.kickoff_end());
        let all = (0..=8).flat_map(|i| (-3..=3).map(move |k| (i, k)));
        let all = all.map(|(i, k)| self.facing(team, [k as f32 * self.kickoff_side(), from + (to - from) * i as f32 / 8.0]));
        let far = |s: &Spot| math::distance(s.ground, own.ground);
        all.filter(|s| free(s, taken) && free(s, &of_others)).min_by(|a, b| far(a).total_cmp(&far(b))).unwrap_or(own)
    }

    /// `at` is where `team` may stand at a kickoff.
    fn is_start(&self, team: usize, at: V3) -> bool {
        const LOOSE: f32 = 3.0;
        let p = self.spot.local(at);
        let back = if team == 0 { -p[2] } else { p[2] };
        (self.kickoff_line() - LOOSE..self.kickoff_end() + LOOSE).contains(&back) && p[0].abs() < 3.0 * self.kickoff_side() + LOOSE && p[1].abs() < 1.5
    }
}

/// A pad on the ground that fills the tank.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pad {
    /// Across and along, from the middle of the pitch.
    pub at: [f32; 2],
    pub big: bool,
}

impl Pad {
    pub fn reach(&self) -> f32 {
        if self.big { BIG_PAD_REACH } else { SMALL_PAD_REACH }
    }
}

/// Most pads of a pitch: they are bits of a word.
pub const MAX_PADS: usize = 32;
/// Area (m²) from which on a bowl is one for more than three a team.
const LARGE_BOWL: f32 = 52_000.0;

impl Pitch {
    /// 6 large ones along the sides and 12 small ones between them; 8 on a bowl for up to three a team, 16 on a larger one.
    /// The same for both teams and both sides, on a pitch of any size.
    pub fn pads(&self) -> Vec<Pad> {
        let (w, l) = (self.width * 0.5, self.length * 0.5);
        // Off the walls, but never over the middle on a small pitch.
        let (side, corner) = if self.bowl > 0.0 {
            // Before the foot of the walls, which is round in the corners.
            let c = self.corner() - 4.0;
            ([w - c, w - self.bowl - 5.0], l - c)
        } else {
            ([(w - 6.0).max(w * 0.7); 2], (l - 9.0).max(l * 0.75))
        };
        let mut out = Vec::with_capacity(MAX_PADS);
        let mut add = |at: [f32; 2], big: bool| out.push(Pad { at, big });
        for x in [-1.0f32, 1.0] {
            for (z, i) in [(-corner, 0), (0.0, 1), (corner, 0)] {
                add([x * side[i], z], true);
            }
        }
        // Of a half: beside the middle line and in pairs.
        let (middle, pairs): (&[f32], &[[f32; 2]]) = match self.bowl > 0.0 {
            false => (&[0.30, 0.74], &[[0.48, 0.20], [0.42, 0.55]]),
            true if self.width * self.length < LARGE_BOWL => (&[0.26, 0.74], &[[0.45, 0.42]]),
            true => (&[0.30, 0.74], &[[0.48, 0.20], [0.42, 0.55], [0.80, 0.42]]),
        };
        for end in [-1.0f32, 1.0] {
            middle.iter().for_each(|z| add([0.0, end * z * l], false));
            pairs.iter().flat_map(|p| [-1.0, 1.0].map(|x| [x * p[0] * w, end * p[1] * l])).for_each(|at| add(at, false));
        }
        out
    }
}

/// Who plays for whom unless it is said ([`Football::with_teams`]): players with an even number against the others.
pub fn team(player: usize) -> usize {
    player % 2
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Kickoff(u32),
    Play,
    Goal(u32),
}

/// What a player gets points for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feat {
    Goal,
    /// The pass before a goal.
    Assist,
    /// Took a ball that was on its way into the own goal.
    Save,
    /// Would be in the goal if nobody took it.
    Shot,
}

impl Feat {
    pub const ALL: [Feat; 4] = [Feat::Goal, Feat::Assist, Feat::Save, Feat::Shot];
}

/// How often a player did each, in the order of [`Feat::ALL`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Score(pub [u8; 4]);

impl Score {
    pub fn points(&self) -> u32 {
        Feat::ALL.iter().zip(self.0).map(|(f, n)| points(*f) * u32::from(n)).sum()
    }

    pub fn of(&self, f: Feat) -> u8 {
        self.0[f as usize]
    }
}

/// What the picture needs of a player.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlayerView {
    /// What is left in the tank, in percent; `None`: there is no thrust in this match.
    pub tank: Option<u8>,
    /// Has thrust right now.
    pub boosting: bool,
    pub score: Score,
}

/// In percent; the last drop still counts.
pub fn percent(tank: u16) -> u8 {
    (u32::from(tank) * 100).div_ceil(u32::from(TANK)).min(100) as u8
}

/// What the picture needs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BallView {
    /// Middle of the ball after and before the last tick.
    pub at: V3,
    pub before: V3,
    pub velocity: V3,
    pub goals: [u8; 2],
    /// Time that is left, 0 once the next goal wins.
    pub clock_ms: u32,
    pub golden: bool,
    /// Milliseconds until the ball drops.
    pub kickoff_ms: u32,
    /// Pads that are loaded, as bits in the order of [`Pitch::pads`].
    pub pads: u32,
}

#[derive(Clone, Copy, Debug, Default)]
struct Car {
    placed: bool,
    /// Its own computer has put it on its place, at the start of a run; only looked at once.
    came: bool,
    /// Ticks out of the bowl.
    away: u32,
    tank: u16,
    /// [`crate::PlayerTick::burned`] as last seen.
    burned: u32,
    /// Ticks for which others still see its thrust: on a server the count only comes with every state.
    flame: u8,
    score: Score,
    /// Tick of the last shot and the last save.
    feats: [Option<u64>; 2],
}

/// In the pitch: across, up, along; from its middle.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Ball {
    at: V3,
    before: V3,
    speed: V3,
}

#[derive(Clone, Debug)]
pub struct Football {
    pitch: Pitch,
    options: FootballOptions,
    ball: Ball,
    phase: Phase,
    goals: [u8; 2],
    left: u32,
    cars: Vec<Car>,
    /// Who touched the ball and when last, the latest at the end; nobody twice in a row.
    touches: VecDeque<(usize, u64)>,
    pads: Vec<Pad>,
    /// Ticks until each is loaded.
    empty: Vec<u32>,
    over: bool,
    /// Who plays for whom; `None`: not at all.
    teams: Vec<Option<u8>>,
    /// Ticks for which a team has had nobody left, while the other one plays.
    alone: u32,
    /// Whether anybody of each team is on the pitch.
    here: [bool; 2],
    /// The teams were drawn, and there were two: a match without opponents ends.
    gives_up: bool,
    drawn: bool,
    /// It has ended that way, with this team left on the pitch.
    left_over: Option<Option<usize>>,
}

const KEPT_TOUCHES: usize = 8;
const FLAME: u8 = 12;

impl ModeRules for Football {
    fn tick(&mut self, race: &Race, out: &mut Outcome) {
        self.tick(race, out, race.items);
    }
    fn view(&self, race: &Race, v: &mut View) {
        self.view(v, race.items);
    }
    fn restart(&mut self, k: usize) {
        self.restart(k);
    }
    fn vacate(&mut self, k: usize) {
        if let Some(c) = self.cars.get_mut(k) {
            *c = Car { came: true, tank: TANK_AT_KICKOFF, ..Car::default() };
        }
        self.touches.retain(|(j, _)| *j != k);
        if let Some(t) = self.teams.get_mut(k).filter(|_| self.drawn) {
            *t = None;
        }
    }
    fn reset(&mut self, _: u64) {
        self.reset();
    }
    fn over(&self) -> Option<End> {
        self.over()
    }
    fn winner(&self) -> Option<usize> {
        self.winner()
    }
    fn ends_itself(&self) -> bool {
        true
    }
    fn turn(&self) -> u8 {
        3
    }
    fn copy(&self) -> Box<dyn ModeRules> {
        Box::new(self.clone())
    }
}

impl Football {
    pub fn new(players: usize, pitch: Pitch, options: &FootballOptions) -> Football {
        let mut f = Football {
            pitch,
            options: options.clone(),
            ball: Ball::default(),
            phase: Phase::Play,
            goals: [0; 2],
            left: 0,
            cars: vec![Car::default(); players],
            touches: VecDeque::new(),
            pads: pitch.pads(),
            empty: Vec::new(),
            over: false,
            teams: (0..players).map(|k| Some(team(k) as u8)).collect(),
            alone: 0,
            here: [false; 2],
            gives_up: false,
            drawn: false,
            left_over: None,
        };
        f.reset();
        f
    }

    /// `teams`: of every player, instead of [`team`]. Who has none is not on the pitch.
    pub fn with_teams(mut self, teams: &[Option<u8>]) -> Football {
        self.teams.iter_mut().enumerate().for_each(|(k, t)| *t = teams.get(k).copied().flatten().map(|t| t & 1));
        self.gives_up = [0, 1].iter().all(|t| self.teams.contains(&Some(*t)));
        self.drawn = true;
        self
    }

    fn team(&self, k: usize) -> Option<usize> {
        self.teams.get(k).copied().flatten().map(usize::from)
    }

    /// Of a match that is over: the team with more goals, or the one that is left.
    pub fn winner(&self) -> Option<usize> {
        if let Some(left) = self.left_over.filter(|_| self.over) {
            return left;
        }
        (self.over && self.goals[0] != self.goals[1]).then(|| usize::from(self.goals[1] > self.goals[0]))
    }

    pub fn reset(&mut self) {
        (self.goals, self.over, self.alone, self.left_over) = ([0; 2], false, 0, None);
        self.left = u32::from(self.options.minutes) * 60 * 100;
        self.cars.iter_mut().for_each(|c| *c = Car { burned: c.burned, ..Car::default() });
        self.kickoff();
        self.cars.iter_mut().for_each(|c| c.came = true);
    }

    /// Without a kickoff: the ball is on its way from the first tick, in the axes of the pitch. For trials.
    pub fn with_ball(mut self, at: V3, speed: V3) -> Football {
        (self.phase, self.ball) = (Phase::Play, Ball { at, before: at, speed });
        self
    }

    /// Back to the own half, with no more in the tank than at a kickoff.
    pub fn restart(&mut self, k: usize) {
        if let Some(c) = self.cars.get_mut(k) {
            (c.placed, c.came, c.tank) = (false, true, c.tank.min(TANK_AT_KICKOFF));
        }
    }

    pub fn over(&self) -> Option<End> {
        self.over.then_some(End::Finished)
    }

    fn kickoff(&mut self) {
        let middle = [0.0, KICKOFF_HEIGHT, 0.0];
        self.ball = Ball { at: middle, before: middle, speed: [0.0; 3] };
        self.touches.clear();
        self.empty = vec![0; self.pads.len()];
        self.phase = Phase::Kickoff(KICKOFF_TICKS);
        self.cars.iter_mut().for_each(|c| (c.placed, c.came, c.tank) = (false, false, TANK_AT_KICKOFF));
    }

    fn golden(&self) -> bool {
        self.options.minutes > 0 && self.left == 0
    }

    /// Number of a player in the own team, and how many it has.
    fn number(&self, k: usize, race: &Race) -> (usize, usize) {
        let own = self.teams[k];
        // Who was drawn keeps the place while the connection is lost.
        let of: Vec<usize> = (0..self.teams.len()).filter(|j| self.teams[*j] == own && (self.drawn || !race.seats[*j].left)).collect();
        (of.iter().position(|j| *j == k).unwrap_or(0), of.len())
    }

    /// `items`: the button uses an item, and there is no thrust.
    pub fn tick(&mut self, race: &Race, out: &mut Outcome, items: bool) {
        self.here = [0, 1].map(|t| (0..race.seats.len()).any(|k| !race.seats[k].left && self.team(k) == Some(t)));
        // Everybody who is not about to be put somewhere.
        let mut stand: Vec<(usize, V3)> =
            (0..race.seats.len()).filter(|k| self.cars[*k].placed && !race.seats[*k].left && self.teams[*k].is_some()).filter_map(|k| Some((k, race.seats[k].position()?))).collect();
        for (k, s) in race.seats.iter().enumerate().filter(|(_, s)| !s.left) {
            let Some(own) = self.team(k) else { continue };
            let (n, of) = self.number(k, race);
            let (c, Some(now)) = (&mut self.cars[k], &s.now) else { continue };
            // Counted on by the car; less than before is somebody else's count.
            let spent = now.burned.checked_sub(c.burned).unwrap_or(0);
            (c.burned, c.flame) = (now.burned, if spent > 0 { FLAME } else { c.flame.saturating_sub(1) });
            let anew = !c.placed;
            // Thrust from before the kickoff came out of the tank from before it.
            if !anew {
                c.tank = c.tank.saturating_sub(spent.min(u32::from(TANK)) as u16);
            }
            // Nobody gets out of a bowl; whoever does all the same is put back.
            let lost = self.pitch.bowl > 0.0 && self.pitch.is_far_out(now.motion.position);
            c.away = if lost && !anew { c.away + 1 } else { 0 };
            if s.respawned || anew || c.away == AWAY_TICKS {
                stand.retain(|(j, _)| *j != k);
                let others: Vec<V3> = stand.iter().map(|(_, at)| *at).collect();
                let m = &now.motion;
                // Put again it would jump back on a server, which sees it a little later.
                let right = (s.respawned || c.came) && c.away < AWAY_TICKS && self.pitch.is_start(own, m.position) && math::length(m.velocity) < STILL && others.iter().all(|o| math::distance(*o, m.position) > CLEAR);
                (c.placed, c.came, c.away) = (true, false, 0);
                let spot = self.pitch.free_place(own, n, of, &others);
                stand.push((k, if right { m.position } else { spot.ground }));
                if !right {
                    out.effects.push((k, Effect::Place { spot, above: STANDS }));
                }
            }
            if anew && !items {
                out.effects.push((k, Effect::Fuel { ticks: c.tank, anew }));
            }
        }
        if !items {
            self.fill(race, out);
        }
        if self.over {
            return;
        }
        if self.is_given_up() {
            self.over = true;
            self.left_over = Some((0..2).find(|t| self.here[*t]));
            return;
        }
        match &mut self.phase {
            Phase::Kickoff(t) => {
                *t -= 1;
                if *t == 0 {
                    self.phase = Phase::Play;
                }
            }
            Phase::Goal(t) => {
                *t -= 1;
                if *t > 0 {
                    self.ball.fly();
                    self.ball.fence(&self.pitch);
                    return;
                }
                let most = self.options.goals;
                if self.goals[0] != self.goals[1] && self.golden() || most > 0 && self.goals.iter().any(|g| *g >= most) {
                    self.over = true;
                    return;
                }
                self.kickoff();
            }
            Phase::Play => {
                let was = self.ball;
                self.ball.fly();
                let mut hits = Vec::new();
                for (k, s) in race.seats.iter().enumerate().filter(|(k, s)| !s.left && self.teams[*k].is_some()) {
                    if s.now.is_some_and(|p| self.ball.hit(&self.pitch, &p.motion)) {
                        hits.push(k);
                    }
                }
                self.ball.fence(&self.pitch);
                if !hits.is_empty() {
                    self.touched(&was, &hits, race.tick, out);
                }
                if let Some(scored) = self.ball.in_goal(&self.pitch) {
                    self.goals[scored] = self.goals[scored].saturating_add(1);
                    let by = self.scorer(scored, race.tick);
                    out.events.push(Event::Goal { team: scored, by: by.map(|(k, _)| k) });
                    if let Some((k, at)) = by {
                        self.praise(k, Feat::Goal, out);
                        let pass = self.touches.iter().rev().find(|(j, t)| *j != k && self.team(*j) == Some(scored) && *t <= at && at - t <= ASSIST);
                        if let Some(j) = pass.map(|(j, _)| *j) {
                            self.praise(j, Feat::Assist, out);
                        }
                    }
                    self.phase = Phase::Goal(CHEER_TICKS);
                    return;
                }
                if self.options.minutes > 0 && self.left > 0 {
                    self.left -= 1;
                    self.over = self.left == 0 && self.goals[0] != self.goals[1];
                }
            }
        }
    }

    /// The match has two teams, and one of them has been gone for a while.
    fn is_given_up(&mut self) -> bool {
        self.alone = if self.gives_up && self.here != [true; 2] { self.alone + 1 } else { 0 };
        self.alone >= ALONE_TICKS
    }

    /// Pads load again and fill the tank of the nearest car that has room in it.
    fn fill(&mut self, race: &Race, out: &mut Outcome) {
        for (pad, empty) in self.pads.iter().zip(&mut self.empty) {
            if *empty > 0 {
                *empty -= 1;
                continue;
            }
            let near = |k: usize, tank: u16| -> Option<f32> {
                let at = self.pitch.spot.local(race.seats[k].position().filter(|_| tank < TANK && !race.seats[k].left && self.teams[k].is_some())?);
                let d = [at[0] - pad.at[0], at[2] - pad.at[1]];
                let d = (d[0] * d[0] + d[1] * d[1]).sqrt();
                (d < pad.reach() && (-PAD_REACH_UP..PAD_REACH_UP).contains(&at[1])).then_some(d)
            };
            let all: Vec<(usize, f32)> = self.cars.iter().enumerate().filter_map(|(k, c)| Some((k, near(k, c.tank)?))).collect();
            let Some(best) = all.iter().map(|(_, d)| *d).reduce(f32::min) else { continue };
            for (k, _) in all.into_iter().filter(|(_, d)| *d == best) {
                let c = &mut self.cars[k];
                let ticks = (if pad.big { TANK } else { SMALL_PAD }).min(TANK - c.tank);
                c.tank += ticks;
                out.effects.push((k, Effect::Fuel { ticks, anew: false }));
                out.events.push(Event::Filled { player: k, big: pad.big });
            }
            *empty = if pad.big { BIG_PAD_BACK } else { SMALL_PAD_BACK };
        }
    }

    /// After the hits of a tick, `was` the ball before them: shots, saves, and who had it.
    fn touched(&mut self, was: &Ball, hits: &[usize], now: u64, out: &mut Outcome) {
        let (danger, after) = (was.target(&self.pitch), self.ball.target(&self.pitch));
        let from = self.touches.back().and_then(|(k, _)| self.team(*k));
        for &k in hits {
            let Some(own) = self.team(k) else { continue };
            let saved = danger == Some(1 - own) && after != danger && from == Some(1 - own);
            let shot = after == Some(own) && danger != after;
            for (i, feat) in [(shot, Feat::Shot), (saved, Feat::Save)].into_iter().enumerate().filter_map(|(i, (yes, f))| yes.then_some((i, f))) {
                let last = &mut self.cars[k].feats[i];
                if last.is_none_or(|t| now >= t + FEAT_AGAIN) {
                    *last = Some(now);
                    self.praise(k, feat, out);
                }
            }
            match self.touches.back_mut().filter(|(j, _)| *j == k) {
                Some(t) => t.1 = now,
                None => self.touches.push_back((k, now)),
            }
        }
        while self.touches.len() > KEPT_TOUCHES {
            self.touches.pop_front();
        }
    }

    /// Whose goal it is and when they touched the ball: the last one, or the last attacker if a defender got in the way.
    /// Else an own goal is nobody's.
    fn scorer(&self, scored: usize, now: u64) -> Option<(usize, u64)> {
        let last = *self.touches.back()?;
        if self.team(last.0) == Some(scored) {
            return Some(last);
        }
        self.touches.iter().rev().find(|(k, t)| self.team(*k) == Some(scored) && now - t <= DEFLECTED).copied()
    }

    fn praise(&mut self, k: usize, feat: Feat, out: &mut Outcome) {
        let n = &mut self.cars[k].score.0[feat as usize];
        *n = n.saturating_add(1);
        out.events.push(Event::Feat { player: k, feat });
    }

    pub fn view(&self, v: &mut View, items: bool) {
        for (k, c) in v.cars.iter_mut().enumerate() {
            let own = &self.cars[k];
            c.team = self.teams[k];
            c.play = PlayerView { tank: (!items).then(|| percent(own.tank)), boosting: own.flame > 0, score: own.score };
        }
        v.ball = Some(BallView {
            at: self.pitch.world(self.ball.at),
            before: self.pitch.world(self.ball.before),
            velocity: self.pitch.turned(if matches!(self.phase, Phase::Kickoff(_)) { [0.0; 3] } else { self.ball.speed }),
            goals: self.goals,
            clock_ms: self.left * tmf_scene::TICK_MS as u32,
            golden: self.golden() && !self.over,
            kickoff_ms: if let Phase::Kickoff(t) = self.phase { t * tmf_scene::TICK_MS as u32 } else { 0 },
            pads: if items { 0 } else { self.empty.iter().enumerate().fold(0, |b, (i, t)| b | u32::from(*t == 0) << i) },
        });
    }
}

impl Ball {
    fn fly(&mut self) {
        self.before = self.at;
        self.speed[1] -= BALL_GRAVITY * TICK_S;
        self.speed = math::scale(self.speed, AIR);
        let fast = math::length(self.speed);
        if fast > BALL_TOP_SPEED {
            self.speed = math::scale(self.speed, BALL_TOP_SPEED / fast);
        }
        self.at = math::add(self.at, math::scale(self.speed, TICK_S));
    }

    /// The team that scores with it if nobody touches it any more.
    fn target(&self, pitch: &Pitch) -> Option<usize> {
        if math::length(self.speed) < SHOT_SPEED {
            return None;
        }
        let mut b = *self;
        (0..SHOT_TICKS).find_map(|_| {
            b.fly();
            b.fence(pitch);
            b.in_goal(pitch)
        })
    }

    /// Ground, ceiling, sides, the end walls with their goals and the inside of the goals.
    fn fence(&mut self, pitch: &Pitch) {
        let r = BALL_RADIUS;
        if self.at[1] < r {
            self.at[1] = r;
            if self.speed[1] < 0.0 {
                self.speed[1] = if self.speed[1] > -REST { 0.0 } else { -self.speed[1] * GROUND_BOUNCE };
            }
            self.speed[0] *= ROLLING;
            self.speed[2] *= ROLLING;
        }
        self.keep(1, pitch.ceiling() - r);
        if pitch.bowl > 0.0 {
            return self.fence_bowl(pitch);
        }
        let goal_height = pitch.goal_height();
        let (half_w, half_l, half_g) = (pitch.width * 0.5, pitch.length * 0.5, pitch.goal_width() * 0.5);
        self.keep(0, half_w - r);
        let side = if self.at[2] < 0.0 { -1.0 } else { 1.0 };
        let past = side * self.at[2] - half_l;
        if past < -r {
            return;
        }
        if past > 0.0 && self.at[0].abs() < half_g && self.at[1] < goal_height {
            self.keep(0, half_g - r);
            self.keep(1, goal_height - r);
            self.keep(2, half_l + pitch.goal_depth() - r);
            return;
        }
        // The nearest point of the wall, which has a hole.
        let [x, y, _] = self.at;
        let inside = [half_g - x.abs(), goal_height - y];
        let (nx, ny) = match inside {
            [a, b] if a <= 0.0 || b <= 0.0 => (x, y),
            [a, b] if a < b => (if x < 0.0 { -half_g } else { half_g }, y),
            _ => (x, goal_height),
        };
        let from = [x - nx, y - ny, self.at[2] - side * half_l];
        let d = math::length(from);
        if d >= r {
            return;
        }
        // Behind the wall beside the goal there is no way to the front but straight.
        let n = if past > 0.0 || d < 1e-3 { [0.0, 0.0, -side] } else { math::scale(from, 1.0 / d) };
        let out = if past > 0.0 { past + r } else { r - d };
        self.at = math::add(self.at, math::scale(n, out));
        self.bounce(n, WALL_BOUNCE);
    }

    /// The walls of a bowl; the ground and the ceiling are done.
    fn fence_bowl(&mut self, pitch: &Pitch) {
        let r = BALL_RADIUS;
        let line = pitch.length * 0.5;
        if self.at[2].abs() > line && pitch.in_opening(self.at) {
            self.keep(0, pitch.goal_width() * 0.5 - r);
            self.keep(1, pitch.goal_height() - r);
            self.keep(2, line + pitch.goal_depth() - r);
            return;
        }
        let (gap, n) = pitch.wall(self.at);
        if gap >= r {
            return;
        }
        self.at = math::add(self.at, math::scale(n, r - gap));
        // It rolls up the foot of the wall and comes back down; only what meets it hard bounces off.
        let into = math::dot(self.speed, n);
        self.bounce(n, if into > -REST_ON_WALL { 0.0 } else { WALL_BOUNCE });
    }

    fn keep(&mut self, axis: usize, most: f32) {
        if self.at[axis].abs() > most {
            let s = if self.at[axis] < 0.0 { -1.0 } else { 1.0 };
            self.at[axis] = s * most;
            let mut n = [0.0; 3];
            n[axis] = -s;
            self.bounce(n, WALL_BOUNCE);
        }
    }

    fn bounce(&mut self, n: V3, share: f32) {
        let v = math::dot(self.speed, n);
        if v < 0.0 {
            self.speed = math::sub(self.speed, math::scale(n, (1.0 + share) * v));
        }
    }

    /// `true`: the car struck it.
    fn hit(&mut self, p: &Pitch, m: &tmf_scene::CarMotion) -> bool {
        let ball = p.world(self.at);
        let middle = math::add(m.position, math::scale(math::up(m.rotation), CAR_MIDDLE));
        let at = math::rotate_back(m.rotation, math::sub(ball, middle));
        let near: V3 = std::array::from_fn(|i| at[i].clamp(-CAR_HALF[i], CAR_HALF[i]));
        let off = math::sub(at, near);
        let d = math::length(off);
        if d >= BALL_RADIUS {
            return false;
        }
        // The middle of the ball inside the car: up, a car never comes from below through the ground.
        let n = if d > 1e-3 { math::rotate(m.rotation, math::scale(off, 1.0 / d)) } else { [0.0, 1.0, 0.0] };
        let arm = math::sub(math::add(middle, math::rotate(m.rotation, near)), m.position);
        let car = math::add(m.velocity, math::cross(m.angular_velocity, arm));
        let (n, car) = (p.local_direction(n), p.local_direction(car));
        self.at = math::add(self.at, math::scale(n, BALL_RADIUS - d));
        let v = math::dot(math::sub(self.speed, car), n);
        if v < 0.0 {
            let push = [n[0], n[1] * FLAT, n[2]];
            let push = math::scale(push, 1.0 / math::length(push).max(1e-3));
            self.speed = math::sub(self.speed, math::scale(push, (1.0 + CAR_BOUNCE) * v));
            self.speed[1] -= LIFT * v;
        }
        v < 0.0
    }

    /// The team that scored: all of the ball is behind the line.
    fn in_goal(&self, pitch: &Pitch) -> Option<usize> {
        let past = self.at[2].abs() - pitch.length * 0.5;
        (past > BALL_RADIUS).then_some(usize::from(self.at[2] < 0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Game, PlayerTick};
    use tmf_scene::CarMotion;

    fn pitch(heading: f32) -> Pitch {
        Pitch { spot: Spot { ground: [500.0, 9.0, 300.0], heading }, width: 64.0, length: 100.0, bowl: 0.0 }
    }

    fn game(heading: f32, players: usize, options: FootballOptions) -> Football {
        Football::new(players, pitch(heading), &options)
    }

    fn still(at: V3) -> PlayerTick {
        PlayerTick { motion: CarMotion { position: at, rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() }, ground: [Some(16); 4], ..Default::default() }
    }

    /// Plays `ticks` with cars that stand far away unless they are given.
    fn run(f: &mut Football, race: &mut Race, cars: &[Option<PlayerTick>], ticks: u32) -> Outcome {
        let mut out = Outcome::default();
        for _ in 0..ticks {
            race.observe(cars);
            f.tick(race, &mut out, false);
            race.tick += 1;
        }
        out
    }

    fn away(n: usize) -> Vec<Option<PlayerTick>> {
        (0..n).map(|k| Some(still([k as f32 * 10.0, 9.0, 0.0]))).collect()
    }

    #[test]
    fn everyone_starts_in_the_own_half_and_looks_at_the_ball() {
        for heading in [0.0, 90.0, 37.0] {
            let p = pitch(heading);
            let mut seen: Vec<V3> = Vec::new();
            for k in 0..8 {
                let s = p.place(team(k), k / 2, 4);
                let at = p.spot.local(s.ground);
                assert!(if team(k) == 0 { at[2] < 0.0 } else { at[2] > 0.0 } && at[0].abs() < p.width / 2.0, "{k}: {at:?}");
                let to_middle = math::sub(p.spot.ground, s.ground);
                assert!(math::dot(s.forward(), to_middle) > 0.9999 * math::length(to_middle), "{k}");
                assert!(seen.iter().all(|o| math::distance(*o, s.ground) > 5.0), "{k}: two cars in one place");
                seen.push(s.ground);
            }
        }
        let (mut f, mut r) = (game(0.0, 3, FootballOptions::default()), Race::new(3));
        let out = run(&mut f, &mut r, &away(3), 5);
        assert_eq!(out.effects.iter().filter(|(_, e)| matches!(e, Effect::Place { .. })).count(), 3, "once each");
        assert_eq!(out.effects.iter().filter(|(_, e)| *e == Effect::Fuel { ticks: TANK_AT_KICKOFF, anew: true }).count(), 3);
    }

    #[test]
    fn the_line_up_goes_by_how_many_a_team_has() {
        for p in [bowl(160.0, 240.0), bowl(208.0, 304.0), pitch(37.0), Pitch { width: 32.0, length: 32.0, ..pitch(0.0) }] {
            for of in 1..=5 {
                // To the side and back, as the team sees it.
                let of_team = |t: usize| -> Vec<[f32; 2]> {
                    let s = if t == 0 { 1.0 } else { -1.0 };
                    (0..of).map(|n| p.spot.local(p.place(t, n, of).ground)).map(|a| [s * a[0], -s * a[2]]).collect()
                };
                let (a, b) = (of_team(0), of_team(1));
                let near = |a: &[f32; 2], b: &[f32; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
                assert!(a.iter().zip(&b).all(|(a, b)| near(a, b) < 1e-2), "{of}: the same for both teams, {a:?} {b:?}");
                assert!(a.iter().all(|x| a.iter().any(|y| near(&[-x[0], x[1]], y) < 1e-2)), "{of}: the same on both sides, {a:?}");
                assert!(a.iter().enumerate().all(|(i, x)| a[..i].iter().all(|y| near(x, y) > if p.length > 32.0 { 6.5 } else { 3.0 })), "{of}: {a:?}");
                // Who stands farther outside is never behind one farther inside.
                assert!(a.iter().all(|x| a.iter().all(|y| x[0].abs() <= y[0].abs() + 1e-2 || x[1] < y[1] - 1.0 || (x[0].abs() - y[0].abs()).abs() < 1e-2)), "{of}: {a:?}");
                assert_eq!(a.iter().filter(|x| x[0].abs() < 1e-2).count(), of % 2, "{of}: one in the middle of an odd number");
                for (t, n) in (0..2).flat_map(|t| (0..of).map(move |n| (t, n))) {
                    let s = p.place(t, n, of);
                    let to_ball = math::sub(p.spot.ground, s.ground);
                    assert!(math::dot(s.forward(), to_ball) > 0.9999 * math::length(to_ball), "{of}: {n} of team {t} looks at the ball");
                }
            }
        }
    }

    fn places(out: &Outcome) -> Vec<(usize, V3)> {
        out.effects.iter().filter_map(|(k, e)| if let Effect::Place { spot, .. } = e { Some((*k, spot.ground)) } else { None }).collect()
    }

    #[test]
    fn who_stands_on_the_own_place_already_is_not_put_there_again() {
        let p = bowl(160.0, 240.0);
        let (mut f, mut r) = (Football::new(4, p, &FootballOptions::default()), Race::new(4));
        let on = |t: usize, n: usize| Some(still(math::add(p.place(t, n, 2).ground, [0.0, STANDS, 0.0])));
        let mut cars = [on(0, 0), on(1, 0), on(0, 1), on(1, 1)];
        let out = run(&mut f, &mut r, &cars, 5);
        assert_eq!(places(&out), []);
        assert_eq!(out.effects.iter().filter(|(_, e)| *e == Effect::Fuel { ticks: TANK_AT_KICKOFF, anew: true }).count(), 4);
        // At the next kickoff everybody is put, wherever they are.
        f.kickoff();
        assert_eq!(places(&run(&mut f, &mut r, &cars, 5)).len(), 4);
        // Whoever starts anew comes back by themselves, but not from anywhere else.
        f.restart(0);
        assert_eq!(places(&run(&mut f, &mut r, &cars, 5)), []);
        cars[0] = Some(still(p.world([0.0, STANDS, -20.0])));
        f.restart(0);
        assert_eq!(places(&run(&mut f, &mut r, &cars, 5)), [(0, p.place(0, 0, 2).ground)]);
    }

    #[test]
    fn nobody_is_put_into_another_car_in_the_middle_of_a_match() {
        let p = bowl(160.0, 240.0);
        let (mut f, mut r) = (Football::new(6, p, &FootballOptions::default()), Race::new(6));
        let mut cars = away(6);
        run(&mut f, &mut r, &cars, 5);
        // Somebody of the other team stands where 0 and 2 start; both start anew.
        cars[1] = Some(still(p.place(0, 0, 3).ground));
        cars[3] = Some(still(p.place(0, 1, 3).ground));
        f.restart(0);
        f.restart(2);
        let out = places(&run(&mut f, &mut r, &cars, 1));
        assert_eq!(out.iter().map(|(k, _)| *k).collect::<Vec<_>>(), [0, 2]);
        let others = [p.place(0, 0, 3).ground, p.place(0, 1, 3).ground, p.place(0, 2, 3).ground];
        for (i, (_, at)) in out.iter().enumerate() {
            assert!(others.iter().chain(out[..i].iter().map(|(_, o)| o)).all(|o| math::distance(*o, *at) > CLEAR), "{out:?}");
            assert!(p.spot.local(*at)[2] < 0.0 && p.wall(math::sub(p.spot.local(*at), [0.0, -0.6, 0.0])).0 > 4.0);
        }
    }

    #[test]
    fn the_ball_drops_bounces_lower_each_time_and_comes_to_rest() {
        let (mut f, mut r) = (game(0.0, 1, FootballOptions::default()), Race::new(1));
        run(&mut f, &mut r, &away(1), KICKOFF_TICKS);
        assert_eq!(f.ball.at, [0.0, KICKOFF_HEIGHT, 0.0], "it hangs until then");
        let mut tops = vec![KICKOFF_HEIGHT];
        let mut rising = false;
        for _ in 0..1500 {
            run(&mut f, &mut r, &away(1), 1);
            let up = f.ball.speed[1] > 0.0;
            if rising && !up {
                tops.push(f.ball.at[1]);
            }
            rising = up;
        }
        assert!(tops.len() >= 4 && tops.windows(2).all(|w| w[1] < w[0]), "{tops:?}");
        assert!((f.ball.at[1] - BALL_RADIUS).abs() < 0.02 && math::length(f.ball.speed) < 0.2, "{:?}", f.ball);
    }

    #[test]
    fn a_car_drives_the_ball_into_the_goal_of_the_others() {
        for heading in [0.0, 90.0, 210.0] {
            let options = FootballOptions { minutes: 5, goals: 1, ..Default::default() };
            let (mut f, mut r) = (game(heading, 2, options), Race::new(2));
            let p = f.pitch;
            run(&mut f, &mut r, &away(2), KICKOFF_TICKS + 900);
            // Player 1 (team 0) at 40 m/s along the pitch.
            let q = quarter(p.spot.heading);
            let (mut z, mut goal) = (-40.0f32, None);
            for t in 0..400 {
                z = (z + 0.4).min(45.0);
                let m = CarMotion { position: p.world([0.0, STANDS, z]), rotation: q, velocity: p.turned([0.0, 0.0, 40.0]), ..Default::default() };
                let out = run(&mut f, &mut r, &[Some(PlayerTick { motion: m, ground: [Some(16); 4], ..Default::default() }), None], 1);
                goal = goal.or(out.events.iter().find_map(|e| if let Event::Goal { team, by } = e { Some((t, *team, *by)) } else { None }));
            }
            let (t, team, by) = goal.expect("a goal");
            assert_eq!((team, by), (0, Some(0)), "after {t} ticks");
            assert_eq!(f.goals, [1, 0]);
            run(&mut f, &mut r, &away(2), CHEER_TICKS);
            assert_eq!(f.over(), Some(End::Finished), "one goal was asked for");
        }
    }

    #[test]
    fn the_walls_leave_the_pitch_and_the_goals_free_and_nothing_else() {
        for heading in [0.0, 37.0, 270.0] {
            let p = game(heading, 2, FootballOptions::default()).pitch;
            let walls = p.walls();
            let hit = |at: V3| {
                let at = p.world(at);
                walls.iter().any(|b| {
                    let d = math::sub(at, b.center);
                    let across = [b.forward[2], 0.0, -b.forward[0]];
                    math::dot(d, across).abs() < b.half[0] && d[1].abs() < b.half[1] && math::dot(d, b.forward).abs() < b.half[2]
                })
            };
            let (w, l, g) = (p.width * 0.5, p.length * 0.5, p.goal_width() * 0.5);
            for side in [-1.0f32, 1.0] {
                assert!(!hit([side * (w - 0.1), 0.5, side * (l - 0.1)]) && !hit([side * (g - 0.1), 0.5, side * (l + p.goal_depth() - 0.1)]));
                assert!(hit([side * (w + 0.1), 0.5, 3.0]) && hit([side * (g + 0.3), 0.5, side * (l + 0.1)]) && hit([side * (w - 0.3), 20.0, side * (l + 0.1)]));
                assert!(hit([0.0, 0.5, side * (l + p.goal_depth() + 0.1)]) && hit([0.0, p.goal_height() + 0.1, side * (l + 1.0)]), "behind and over the goal");
            }
            assert!(!hit([0.0; 3]) && walls.len() == 14);
        }
    }

    fn bowl(width: f32, length: f32) -> Pitch {
        Pitch { spot: Spot { ground: [500.0, 9.0, 300.0], heading: 90.0 }, width, length, bowl: 8.0 }
    }

    #[test]
    fn ten_cars_and_all_pads_have_room_in_a_bowl() {
        for (p, small) in [(bowl(144.0, 208.0), 8), (bowl(160.0, 240.0), 8), (bowl(176.0, 256.0), 8), (bowl(208.0, 304.0), 16)] {
            let spots: Vec<V3> = (0..10).map(|k| p.spot.local(p.place(k % 2, k / 2, 5).ground)).collect();
            for (i, a) in spots.iter().enumerate() {
                assert!(spots[..i].iter().all(|b| math::distance(*a, *b) > 5.0), "{spots:?}");
                assert!(p.wall([a[0], 0.6, a[2]]).0 > 6.0, "{a:?} stands on level ground");
            }
            let pads = p.pads();
            assert_eq!([true, false].map(|big| pads.iter().filter(|p| p.big == big).count()), [6, small]);
            for (i, a) in pads.iter().enumerate() {
                assert!(p.wall([a.at[0], p.bowl, a.at[1]]).0 > p.bowl + 2.0, "{a:?} reaches the foot of the wall");
                assert!(pads.iter().any(|b| b.at == [-a.at[0], a.at[1]] && b.big == a.big) && pads.iter().any(|b| b.at == [a.at[0], -a.at[1]] && b.big == a.big), "{a:?} has no partner");
                assert!(pads[..i].iter().all(|b| (a.at[0] - b.at[0]).hypot(a.at[1] - b.at[1]) > 12.0), "{a:?} is too near to another");
            }
        }
    }

    #[test]
    fn the_ball_stays_in_a_bowl_and_never_jumps() {
        let mut f = Football::new(1, bowl(176.0, 256.0), &FootballOptions { minutes: 0, goals: 0, ..Default::default() });
        let mut r = Race::new(1);
        let (mut goals, mut most, mut rested) = (0, 0.0f32, 0);
        for shot in 0..400u64 {
            f.phase = Phase::Play;
            let from = |i: u64, wide: f32| ((crate::rng::mix(shot, 7 + i) % 1000) as f32 / 500.0 - 1.0) * wide;
            f.ball.at = [from(0, 60.0), 5.0, from(1, 100.0)];
            f.ball.speed = std::array::from_fn(|i| (crate::rng::mix(shot, i as u64) % 1500) as f32 / 10.0 - 75.0);
            for _ in 0..900 {
                let was = f.ball.at;
                goals += run(&mut f, &mut r, &[None], 1).events.len();
                most = most.max(math::distance(was, f.ball.at));
                if !matches!(f.phase, Phase::Play) {
                    break;
                }
                let (gap, _) = f.pitch.wall(f.ball.at);
                assert!(f.ball.at[1] >= BALL_RADIUS - 1e-3 && f.ball.at[1] <= f.pitch.ceiling(), "shot {shot}: {:?}", f.ball);
                assert!(gap >= BALL_RADIUS - 0.02, "shot {shot}: {gap} m from the wall, {:?}", f.ball);
            }
            rested += u32::from(f.ball.at[1] < BALL_RADIUS + 0.05);
        }
        assert!(goals > 5 && most < 2.0, "{goals} goals, {most} m in one tick at most");
        assert!(rested > 100, "it comes down from the walls again: {rested}");
    }

    #[test]
    fn the_ball_rolls_up_the_foot_of_the_wall_and_back() {
        let mut f = Football::new(1, bowl(176.0, 256.0), &FootballOptions { minutes: 0, goals: 0, ..Default::default() });
        let mut r = Race::new(1);
        f.phase = Phase::Play;
        (f.ball.at, f.ball.speed) = ([60.0, BALL_RADIUS, 10.0], [24.0, 0.0, 0.0]);
        let (mut high, mut lost) = (0.0f32, 0.0f32);
        for _ in 0..600 {
            let was = math::length(f.ball.speed);
            run(&mut f, &mut r, &[None], 1);
            high = high.max(f.ball.at[1]);
            // Energy goes slowly, not in one bump at the foot.
            lost = lost.max(was - math::length(f.ball.speed));
        }
        assert!((6.0..20.0).contains(&high), "{high} m up");
        assert!(lost < 3.0, "{lost} m/s in one tick");
        assert!(f.ball.speed[0] < -4.0 && f.ball.at[0] < 60.0 && f.ball.at[1] < BALL_RADIUS + 0.5, "back on the ground: {:?}", f.ball);
    }

    #[test]
    fn the_ball_goes_over_the_brow_without_a_bump() {
        let mut f = Football::new(1, bowl(160.0, 240.0), &FootballOptions { minutes: 0, goals: 0, ..Default::default() });
        let mut r = Race::new(1);
        f.phase = Phase::Play;
        // Up a side, and up the wall over a goal.
        for (at, speed) in [([80.0 - BALL_RADIUS, 12.0, 10.0], [0.0, 60.0, 0.0]), ([3.0, 14.0, 120.0 - BALL_RADIUS], [0.0, 60.0, 0.0])] {
            (f.ball.at, f.ball.speed) = (at, speed);
            let (mut lost, mut high) = (0.0f32, 0.0f32);
            for _ in 0..70 {
                let was = math::length(f.ball.speed);
                run(&mut f, &mut r, &[None], 1);
                high = high.max(f.ball.at[1]);
                lost = lost.max(was - math::length(f.ball.speed));
                assert!(f.pitch.face(f.ball.at).is_some_and(|(gap, _)| gap > BALL_RADIUS - 0.02), "{:?}", f.ball);
            }
            let over = [at[0].abs() - f.ball.at[0].abs(), at[2].abs() - f.ball.at[2].abs()];
            assert!(high > 33.0 && over[0].max(over[1]) > 10.0, "along the roof: {high}, {:?}", f.ball);
            assert!(lost < 3.0, "{lost} m/s in one tick");
        }
    }

    #[test]
    fn whoever_gets_out_of_a_bowl_is_put_back() {
        let p = bowl(176.0, 256.0);
        let (mut f, mut r) = (Football::new(2, p, &FootballOptions::default()), Race::new(2));
        let at = |a: V3, b: V3| [a, b].map(|v| Some(still(p.world(v))));
        run(&mut f, &mut r, &at([0.0, 0.3, -40.0], [0.0, 0.3, 40.0]), 200);
        let out = run(&mut f, &mut r, &at([87.0, 20.0, -40.0], [10.0, 3.0, 134.0]), 200);
        assert!(out.effects.iter().all(|(_, e)| !matches!(e, Effect::Place { .. })), "on the wall and in the goal is within");
        // Beside the wall, over the roof, and under the round ways between them.
        for away in [[92.0, 2.0, -40.0], [0.0, 38.0, -40.0], [86.5, 34.5, -40.0], [86.5, 1.5, -40.0]] {
            let (mut f, mut r) = (f.clone(), r.clone());
            let out = run(&mut f, &mut r, &at(away, [10.0, 3.0, 100.0]), AWAY_TICKS);
            let put: Vec<usize> = out.effects.iter().filter(|(_, e)| matches!(e, Effect::Place { .. })).map(|(k, _)| *k).collect();
            assert_eq!(put, [0], "{away:?}");
        }
    }

    #[test]
    fn drawn_teams_play_and_a_team_that_is_gone_ends_the_match() {
        let teams = [Some(1), None, Some(1), Some(0)];
        let (mut f, mut r) = (game(0.0, 4, FootballOptions::default()).with_teams(&teams), Race::new(4));
        r.seats[1].left = true;
        let out = run(&mut f, &mut r, &away(4), 5);
        let placed: Vec<(usize, bool)> = out.effects.iter().filter_map(|(k, e)| if let Effect::Place { spot, .. } = e { Some((*k, f.pitch.spot.local(spot.ground)[2] > 0.0)) } else { None }).collect();
        assert_eq!(placed, [(0, true), (2, true), (3, false)], "everybody in the half of the own team");
        let mut v = View { cars: vec![Default::default(); 4], ..View::default() };
        f.view(&mut v, false);
        assert_eq!(v.cars.iter().map(|c| c.team).collect::<Vec<_>>(), teams);
        // One of two goes: it goes on. The only one of a team: over, and the others have won whatever the score is.
        r.seats[0].left = true;
        run(&mut f, &mut r, &away(4), 2 * ALONE_TICKS);
        assert_eq!(f.over(), None);
        f.goals = [0, 3];
        r.seats[2].left = true;
        run(&mut f, &mut r, &away(4), ALONE_TICKS - 1);
        assert_eq!(f.over(), None, "a lost connection may come back");
        run(&mut f, &mut r, &away(4), 1);
        assert_eq!((f.over(), f.winner()), (Some(End::Finished), Some(0)));
    }

    fn quarter(degrees: f32) -> [f32; 4] {
        let h = degrees.to_radians() * 0.5;
        [0.0, h.sin(), 0.0, h.cos()]
    }

    #[test]
    fn the_ball_stays_in_the_pitch_and_out_of_the_walls() {
        let mut f = game(0.0, 1, FootballOptions { minutes: 0, goals: 0, ..Default::default() });
        let mut r = Race::new(1);
        let (mut goals, mut most) = (0, 0.0f32);
        for shot in 0..300 {
            f.phase = Phase::Play;
            f.ball.at = [0.0, 5.0, 0.0];
            f.ball.speed = std::array::from_fn(|i| (crate::rng::mix(shot, i as u64) % 1500) as f32 / 10.0 - 75.0);
            for _ in 0..600 {
                let was = f.ball.at;
                let out = run(&mut f, &mut r, &[None], 1);
                goals += out.events.len();
                most = most.max(math::distance(was, f.ball.at));
                let [x, y, z] = f.ball.at;
                let g = f.pitch.goal_width() / 2.0;
                assert!(y >= BALL_RADIUS - 1e-3 && y <= f.pitch.ceiling() && x.abs() <= 32.0 - BALL_RADIUS + 1e-3, "shot {shot}: {:?}", f.ball);
                assert!(z.abs() <= 50.0 - BALL_RADIUS + 0.01 || x.abs() < g && y < f.pitch.goal_height(), "shot {shot}: in the end wall {:?}", f.ball);
                assert!(z.abs() <= 50.0 + f.pitch.goal_depth(), "shot {shot}: behind the net {z}");
                if !matches!(f.phase, Phase::Play) {
                    break;
                }
            }
        }
        assert!(goals > 5, "some go in: {goals}");
        assert!(most < 2.0, "no jumps: {most}");
    }

    #[test]
    fn a_draw_goes_on_until_the_next_goal() {
        let (mut f, mut r) = (game(0.0, 2, FootballOptions { minutes: 1, goals: 0, ..Default::default() }), Race::new(2));
        run(&mut f, &mut r, &away(2), KICKOFF_TICKS + 6000);
        let mut v = View { cars: vec![Default::default(); 2], ..View::default() };
        f.view(&mut v, false);
        let b = v.ball.unwrap();
        assert!(b.golden && b.clock_ms == 0 && f.over().is_none());
        (f.ball.at, f.ball.speed) = ([0.0, 3.0, -49.0], [0.0, 0.0, -40.0]);
        let out = run(&mut f, &mut r, &away(2), 30);
        assert_eq!(out.events, [Event::Goal { team: 1, by: None }]);
        run(&mut f, &mut r, &away(2), CHEER_TICKS);
        assert_eq!(f.over(), Some(End::Finished));
        // Ahead when the time is up: over at once.
        let (mut f, mut r) = (game(0.0, 2, FootballOptions { minutes: 1, goals: 0, ..Default::default() }), Race::new(2));
        f.goals = [2, 1];
        run(&mut f, &mut r, &away(2), KICKOFF_TICKS + 6000);
        assert_eq!(f.over(), Some(End::Finished));
    }

    /// Standing on `at` of the pitch, with so many ticks of thrust behind it.
    fn on(p: &Pitch, at: [f32; 2], burned: u32) -> Option<PlayerTick> {
        Some(PlayerTick { burned, ..still(p.world([at[0], STANDS, at[1]])) })
    }

    #[test]
    fn thrust_empties_the_tank_and_only_pads_fill_it() {
        let (mut f, mut r) = (game(0.0, 1, FootballOptions::default()), Race::new(1));
        let p = f.pitch;
        run(&mut f, &mut r, &[on(&p, [3.0, 40.0], 0)], 1);
        for t in 1..=40 {
            run(&mut f, &mut r, &[on(&p, [3.0, 40.0], t)], 1);
        }
        assert_eq!(f.cars[0].tank, TANK_AT_KICKOFF - 40);
        assert!(f.cars[0].flame > 0);
        let mut again = f.clone();
        again.kickoff();
        run(&mut again, &mut r.clone(), &[on(&p, [3.0, 40.0], 55)], 1);
        assert_eq!(again.cars[0].tank, TANK_AT_KICKOFF, "what burned before the kickoff is not taken from the new tank");
        run(&mut f, &mut r, &[on(&p, [3.0, 40.0], 40)], 3000);
        assert_eq!((f.cars[0].tank, f.cars[0].flame), (TANK_AT_KICKOFF - 40, 0), "nothing comes back by itself");
        let small = f.pads.iter().find(|p| !p.big).unwrap().at;
        let out = run(&mut f, &mut r, &[on(&p, small, 40)], 100);
        assert_eq!((out.effects, out.events), (vec![(0, Effect::Fuel { ticks: SMALL_PAD, anew: false })], vec![Event::Filled { player: 0, big: false }]));
        run(&mut f, &mut r, &[on(&p, small, 40)], SMALL_PAD_BACK);
        assert_eq!(f.cars[0].tank, TANK_AT_KICKOFF - 40 + 2 * SMALL_PAD, "there again after its time");
        let big = f.pads.iter().find(|p| p.big).unwrap().at;
        let out = run(&mut f, &mut r, &[on(&p, big, 40)], 5);
        assert_eq!(out.effects, [(0, Effect::Fuel { ticks: TANK - (TANK_AT_KICKOFF - 40 + 2 * SMALL_PAD), anew: false })], "no more than there is room for");
        run(&mut f, &mut r, &[on(&p, [3.0, 40.0], 40)], BIG_PAD_BACK);
        assert!(run(&mut f, &mut r, &[on(&p, big, 40)], 5).effects.is_empty(), "a full car leaves it to others");
        // Over it, not on it.
        let up = still(p.world([small[0], 4.0, small[1]]));
        run(&mut f, &mut r, &[Some(PlayerTick { burned: 90, ..up })], 5);
        assert_eq!(f.cars[0].tank, TANK - 50);
        // Whoever claims more than is there has nothing, and a count that starts again is no thrust.
        run(&mut f, &mut r, &[on(&p, [3.0, 40.0], 90_000)], 1);
        assert_eq!(f.cars[0].tank, 0);
        run(&mut f, &mut r, &[on(&p, small, 0)], 1);
        assert_eq!(f.cars[0].tank, SMALL_PAD);
        // With items the button is theirs.
        let mut out = Outcome::default();
        f.empty.fill(0);
        r.observe(&[on(&p, big, 0)]);
        f.tick(&r, &mut out, true);
        assert!(out.effects.is_empty());
    }

    #[test]
    fn the_pads_are_the_same_for_both_teams_on_every_pitch() {
        for (width, length) in [(32.0, 32.0), (64.0, 100.0), (96.0, 160.0), (320.0, 60.0), (320.0, 320.0)] {
            let p = Pitch { width, length, ..pitch(37.0) };
            let pads = p.pads();
            assert_eq!((pads.len(), pads.iter().filter(|p| p.big).count()), (18, 6));
            for a in &pads {
                for [x, z] in [[-1.0, 1.0], [1.0, -1.0]] {
                    let twin = pads.iter().any(|b| b.big == a.big && (b.at[0] - x * a.at[0]).abs() < 1e-3 && (b.at[1] - z * a.at[1]).abs() < 1e-3);
                    assert!(twin, "{width} x {length}: {a:?} has no twin");
                }
                assert!(a.at[0].abs() < width * 0.5 - 2.0 && a.at[1].abs() < length * 0.5 - 2.0, "{width} x {length}: {a:?} in the wall");
                assert!(pads.iter().all(|b| b == a || math::distance([a.at[0], a.at[1], 0.0], [b.at[0], b.at[1], 0.0]) > 4.0), "{width} x {length}: {a:?} on another");
            }
        }
    }

    #[test]
    fn the_nearest_car_gets_the_pad() {
        let (mut f, mut r) = (game(0.0, 2, FootballOptions::default()), Race::new(2));
        let (p, at) = (f.pitch, f.pads.iter().find(|p| !p.big).unwrap().at);
        run(&mut f, &mut r, &away(2), 1);
        let out = run(&mut f, &mut r, &[on(&p, [at[0] + 1.0, at[1]], 0), on(&p, [at[0], at[1] + 0.5], 0)], 1);
        assert_eq!(out.effects, [(1, Effect::Fuel { ticks: SMALL_PAD, anew: false })]);
        let mut v = View { cars: vec![Default::default(); 2], ..View::default() };
        f.view(&mut v, false);
        assert_eq!(v.ball.unwrap().pads.count_ones() as usize, f.pads.len() - 1);
        assert_eq!((v.cars[0].play.tank, v.cars[1].play.tank), (Some(34), Some(46)));
    }

    /// Lets the ball roll or fly on its own until something happens or `ticks` are over.
    fn shoot(f: &mut Football, r: &mut Race, k: usize, at: V3, speed: V3, cars: usize) -> Vec<Event> {
        // Struck by a car right behind it that is as fast as the ball is to be.
        f.phase = Phase::Play;
        f.ball = Ball { at, before: at, speed: [0.0; 3] };
        let p = f.pitch;
        let mut players = away(cars);
        let q = quarter(p.spot.heading + if speed[2] < 0.0 { 180.0 } else { 0.0 });
        let motion = CarMotion { position: p.world([at[0], at[1] - 0.6, at[2] - speed[2].signum() * 4.2]), rotation: q, velocity: p.turned(speed), ..Default::default() };
        players[k] = Some(PlayerTick { motion, ..Default::default() });
        run(f, r, &players, 1).events
    }

    #[test]
    fn shots_passes_goals_and_saves_give_points() {
        let shot = |player| Event::Feat { player, feat: Feat::Shot };
        let feat = |player, feat| Event::Feat { player, feat };
        let (mut f, mut r) = (game(0.0, 4, FootballOptions::default()), Race::new(4));
        run(&mut f, &mut r, &away(4), KICKOFF_TICKS + 5);
        // A pass that goes nowhere near a goal, then a shot of the other of the team, and the goal.
        assert_eq!(shoot(&mut f, &mut r, 0, [20.0, 3.0, -20.0], [0.0, 0.0, 14.0], 4), []);
        run(&mut f, &mut r, &away(4), 50);
        assert_eq!(shoot(&mut f, &mut r, 2, [0.0, 3.0, 20.0], [0.0, 0.0, 30.0], 4), [shot(2)]);
        let out = run(&mut f, &mut r, &away(4), 200);
        assert_eq!(out.events, [Event::Goal { team: 0, by: Some(2) }, feat(2, Feat::Goal), feat(0, Feat::Assist)]);
        assert_eq!((f.cars[2].score.points(), f.cars[0].score.points()), (points(Feat::Goal) + points(Feat::Shot), points(Feat::Assist)));
        // A shot that a defender sends back.
        assert_eq!(shoot(&mut f, &mut r, 1, [0.0, 3.0, -10.0], [0.0, 0.0, -30.0], 4), [shot(1)]);
        let (at, speed) = (f.ball.at, f.ball.speed);
        assert!(speed[2] < -20.0);
        f.ball.at = [at[0], at[1], at[2] - 10.0];
        let p = f.pitch;
        let motion = CarMotion { position: p.world([f.ball.at[0], f.ball.at[1] - 0.6, f.ball.at[2] - 4.2]), rotation: quarter(0.0), velocity: [25.0, 0.0, 10.0], ..Default::default() };
        let mut cars = away(4);
        cars[0] = Some(PlayerTick { motion, ..Default::default() });
        let out = run(&mut f, &mut r, &cars, 1);
        assert_eq!(out.events, [feat(0, Feat::Shot), feat(0, Feat::Save)], "back at the other goal: {:?}", f.ball);
        // Of its own: the last attacker's if he touched it a moment ago, else nobody's.
        for (late, by) in [(20, Some(1)), (DEFLECTED as u32 + 50, None)] {
            f.phase = Phase::Play;
            f.touches = VecDeque::from([(1, r.tick), (0, r.tick + 1)]);
            f.ball = Ball { at: [0.0, 20.0, 0.0], ..Ball::default() };
            for _ in 0..late {
                f.ball = Ball { at: [0.0, 20.0, 0.0], ..Ball::default() };
                run(&mut f, &mut r, &away(4), 1);
            }
            (f.ball.at, f.ball.speed) = ([0.0, 3.0, -49.0], [0.0, 0.0, -40.0]);
            let out = run(&mut f, &mut r, &away(4), 30);
            assert_eq!(out.events[0], Event::Goal { team: 1, by });
        }
        f.vacate(2);
        assert_eq!(f.cars[2].score, Score::default(), "the next one begins with nothing");
        let points = f.cars[0].score;
        f.restart(0);
        assert_eq!(f.cars[0].score, points, "who starts again keeps the points");
    }

    #[test]
    fn the_clock_stands_from_a_goal_to_the_kickoff() {
        let (mut f, mut r) = (game(0.0, 2, FootballOptions::default()), Race::new(2));
        run(&mut f, &mut r, &away(2), KICKOFF_TICKS);
        let left = f.left;
        run(&mut f, &mut r, &away(2), 100);
        assert_eq!(f.left, left - 100);
        (f.ball.at, f.ball.speed) = ([0.0, 3.0, 49.0], [0.0, 0.0, 60.0]);
        while f.phase == Phase::Play {
            run(&mut f, &mut r, &away(2), 1);
        }
        let left = f.left;
        run(&mut f, &mut r, &away(2), CHEER_TICKS + KICKOFF_TICKS - 1);
        assert_eq!((f.left, f.phase), (left, Phase::Kickoff(1)));
        run(&mut f, &mut r, &away(2), 11);
        assert_eq!(f.left, left - 10);
        assert!(f.cars.iter().all(|c| c.tank == TANK_AT_KICKOFF));
    }

    #[test]
    fn exchanging_the_ends_exchanges_the_result() {
        let hit = |heading: f32| {
            let (mut f, mut r) = (game(heading, 1, FootballOptions::default()), Race::new(1));
            run(&mut f, &mut r, &away(1), KICKOFF_TICKS + 900);
            let at = f.pitch.world([1.0, STANDS, -3.9]);
            let m = CarMotion { position: at, rotation: quarter(heading), velocity: f.pitch.turned([0.0, 0.0, 30.0]), ..Default::default() };
            run(&mut f, &mut r, &[Some(PlayerTick { motion: m, ..Default::default() })], 60);
            (f.ball.at, f.ball.speed)
        };
        let ((a, u), (b, v)) = (hit(0.0), hit(180.0));
        assert!(math::distance(a, b) < 0.02 && math::distance(u, v) < 0.05, "{a:?} {b:?}");
        assert!(u[2] > 5.0, "it is on its way: {u:?}");
    }

    #[test]
    fn the_track_brings_the_mode() {
        let course = crate::objects::Course::parse("opentmf-mode 1\npitch 500 9 300 90 64 100\n").unwrap();
        assert_eq!(course.modes().collect::<Vec<_>>(), ["football"]);
        let mut g = Game::new(2, 1).with_football(&course.objects);
        let mut out = Outcome::default();
        g.tick(&away(2), &mut out);
        assert_eq!(out.effects.iter().filter(|(_, e)| matches!(e, Effect::Place { .. })).count(), 2, "both are put on their places");
        let v = g.view();
        assert_eq!((v.cars[0].team, v.cars[1].team, v.ball.unwrap().goals), (Some(0), Some(1), [0, 0]));
        assert!(g.over().is_none(), "nobody has to finish");
        (0..2).for_each(|k| g.set_left(k, true));
        g.tick(&[None, None], &mut out);
        assert!(g.over().is_none() && !g.decided(), "an empty pitch waits for the next");
    }
}
