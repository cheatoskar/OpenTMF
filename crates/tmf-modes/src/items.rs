//! Items: driving through a box puts an item into an empty hand; the further behind, the more it helps to catch up. The
//! box is gone for a few seconds, also when the hand was full. On a track without boxes every checkpoint gives an item.
//!
//! Limits, so that nobody is thrown off the track: a hit never changes the direction of travel. What flies makes the car
//! spin out a little above the road until it stands, oil does so on the ground; a clamp only slows it. A car in the air,
//! on a wall or in a loop is only slowed, and once it drives upright again. After a hit or a respawn the car is safe for
//! some time.

use std::collections::VecDeque;
use std::sync::Arc;

use crate::math::{self, V3};
use crate::drive::spin_ticks;
use crate::lockstep::DELAY;
use crate::options::ItemOptions;
use crate::passage;
use crate::portals::Gate;
use crate::race::{Race, Seat};
use crate::{Effect, Event, Outcome, TICK_S, View, rng};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    /// 60 km/h more within 0.6 s.
    Boost,
    /// Stays on the track behind the car and slows the first one that drives over it.
    Clamp,
    /// Takes the next hit, for ten seconds.
    Shield,
    /// Follows the way of the car ahead.
    Tracer,
    /// Flies straight on along the road, bounces off walls and hits whom it meets.
    Dart,
    /// Follows the way of the leader and hits only them.
    Comet,
    /// Stays on the track behind the car and turns the first one that drives over it.
    Oil,
    /// For seven seconds faster and out of reach of everything, and whoever the car touches is hit. Only for the rear half.
    Surge,
    /// Three darts side by side, a little apart in direction, which end at the first wall.
    Volley,
    /// A dart to the rear, which pushes the car on by 30 km/h.
    Recoil,
    /// Pulls towards the car ahead for 1.5 s and slows that one by a fifth.
    Winch,
    /// Lies 14 m wide across the road behind the car and slows the first one that drives over it.
    Fence,
}

impl Item {
    pub const ALL: [Item; 12] = [
        Item::Boost,
        Item::Clamp,
        Item::Shield,
        Item::Tracer,
        Item::Dart,
        Item::Comet,
        Item::Oil,
        Item::Surge,
        Item::Volley,
        Item::Recoil,
        Item::Winch,
        Item::Fence,
    ];

    /// Word for the item in a track (`items-allowed`) and in the settings of a server.
    pub fn word(self) -> &'static str {
        match self {
            Item::Boost => "boost",
            Item::Clamp => "clamp",
            Item::Shield => "shield",
            Item::Tracer => "tracer",
            Item::Dart => "dart",
            Item::Comet => "comet",
            Item::Oil => "oil",
            Item::Surge => "surge",
            Item::Volley => "volley",
            Item::Recoil => "recoil",
            Item::Winch => "winch",
            Item::Fence => "fence",
        }
    }

    /// What a hit does. `left`: the way the car turns.
    fn hit(self, steady: bool, left: bool) -> Effect {
        match self {
            Item::Clamp | Item::Fence => Effect::Slow { step: CLAMP_STEP, ticks: SLOW_TICKS },
            Item::Winch => Effect::Slow { step: WINCH_DRAG, ticks: WINCH_TICKS },
            _ if !steady => Effect::Slow { step: AIR_STEP, ticks: SLOW_TICKS },
            _ => Effect::SpinOut { lift: self != Item::Oil, left },
        }
    }
}

/// Items that may be dealt; all of them unless someone says otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemSet(u32);

impl Default for ItemSet {
    fn default() -> ItemSet {
        ItemSet::ALL
    }
}

impl ItemSet {
    pub const ALL: ItemSet = ItemSet((1 << Item::ALL.len()) - 1);
    pub const NONE: ItemSet = ItemSet(0);

    /// Words as [`Item::word`] has them, with spaces between them; no word at all is the empty set.
    pub fn parse(text: &str) -> Result<ItemSet, String> {
        text.split_whitespace().try_fold(ItemSet::NONE, |set, w| {
            let item = Item::ALL.into_iter().find(|i| i.word() == w);
            item.map(|i| set.with(i)).ok_or_else(|| format!("the item `{}` is unknown", w.chars().take(20).collect::<String>()))
        })
    }

    #[must_use]
    pub fn with(self, item: Item) -> ItemSet {
        ItemSet(self.0 | 1 << item as u32)
    }

    /// What both allow.
    #[must_use]
    pub fn and(self, other: ItemSet) -> ItemSet {
        ItemSet(self.0 & other.0)
    }

    pub fn has(self, item: Item) -> bool {
        self.0 & 1 << item as u32 != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn iter(self) -> impl Iterator<Item = Item> {
        Item::ALL.into_iter().filter(move |i| self.has(*i))
    }
}

impl std::fmt::Display for ItemSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.iter().map(Item::word).collect::<Vec<_>>().join(" "))
    }
}

/// The faces of the track, as far as something flying needs them.
pub trait Walls: Send + Sync + std::fmt::Debug {
    /// The first face between two points: its share of the way (0 to 1) and its unit normal, on the side of `from`.
    fn face(&self, from: V3, to: V3) -> Option<(f32, V3)>;

    /// Whether that face is grass, as far as that is known.
    fn grass(&self, _from: V3, _to: V3) -> bool {
        false
    }

    /// The portals that are open now.
    fn portals(&self) -> Vec<[Gate; 2]> {
        Vec::new()
    }
}

/// A dart that flies without [`Walls`]: straight on, so its whole way is known from the start. Somebody who has the track
/// can say where it ends ([`first_wall`], [`Items::shorten`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Flight {
    pub id: u32,
    pub owner: usize,
    /// Where it was fired.
    pub at: V3,
    pub velocity: V3,
}

/// After how many ticks a flight ends at a wall; the road does not count.
pub fn first_wall(walls: &dyn Walls, f: &Flight) -> Option<u32> {
    let whole = DART_BLIND_TICKS as f32 * TICK_S;
    let to = math::add(f.at, math::scale(f.velocity, whole));
    let (mut at, mut done) = (f.at, 0.0);
    // Uneven road is met more than once.
    for _ in 0..32 {
        let (share, n) = walls.face(at, to)?;
        done += (1.0 - done) * share.clamp(0.0, 1.0);
        if n[1] <= ROAD_UP {
            return Some((done * DART_BLIND_TICKS as f32) as u32);
        }
        // Just behind the face.
        done += 1e-4;
        if done >= 1.0 {
            return None;
        }
        at = math::add(f.at, math::scale(f.velocity, whole * done));
    }
    None
}

/// Shares of [`Item::ALL`] for the leader and for the last; in between they are mixed.
const LEADER: [u32; 12] = [10, 18, 24, 0, 5, 0, 15, 0, 0, 14, 0, 14];
const LAST: [u32; 12] = [25, 3, 5, 15, 8, 12, 3, 9, 10, 0, 10, 0];

const BOOST_TICKS: u32 = 60;
const BOOST_STEP: f32 = 60.0 / 3.6 / BOOST_TICKS as f32;
/// A boost used in the air keeps this long.
const BOOST_WITHIN: u32 = 1000;
const SURGE_TICKS: u32 = 700;
/// 8 m/s² on top of the engine.
const SURGE_STEP: f32 = 0.08;
/// Half the way across and along the car, and in height, at which its middle and that of another touch.
const SURGE_REACH: V3 = [2.3, 2.0, 4.8];
const SHIELD_TICKS: u32 = 1000;
const SLOW_TICKS: u32 = 30;
/// 0.6 and 0.7 over [`SLOW_TICKS`] (30th roots; written out because `powf` differs between platforms).
const CLAMP_STEP: f32 = 0.983_117;
const AIR_STEP: f32 = 0.988_181;
const VOLLEY_SPREAD: f32 = 0.08;
/// Over the ground, whatever the owner's speed; the one behind drives into it.
const RECOIL_SPEED: f32 = 50.0;
const RECOIL_TICKS: u32 = 30;
const RECOIL_STEP: f32 = 30.0 / 3.6 / RECOIL_TICKS as f32;
const WINCH_TICKS: u32 = 150;
/// 65 km/h in all, and 0.8 of the speed of the other one.
const WINCH_STEP: f32 = 0.12;
const WINCH_DRAG: f32 = 0.998_513;
const WINCH_REACH: f32 = 150.0;
/// Half of the fence, seen as five round traps side by side.
const FENCE_HALF: f32 = 4.8;
const FENCE_LIFE_TICKS: u32 = 2000;

/// After a respawn or a hit on a shield, and after the end of a spin-out.
const SAFE_TICKS: u32 = 200;
const SAFE_AFTER_SPIN: u32 = 150;

/// Of the middle of a box above its ground point, and how near the middle of a car has to come.
pub(crate) const BOX_HEIGHT: f32 = 0.7;
pub(crate) const BOX_RADIUS: f32 = 2.4;
const TICKS_PER_S: u32 = 1000 / tmf_scene::TICK_MS;

/// Clamps and oil. Behind the car's middle, clear of its own wheels.
const TRAP_BEHIND: f32 = 4.0;
const TRAP_RADIUS: f32 = 2.2;
const TRAP_ARM_TICKS: u32 = 30;
const TRAP_LIFE_TICKS: u32 = 6000;
const TRAPS_PER_PLAYER: usize = 3;

const TRACER_RADIUS: f32 = 2.5;
const TRACER_LIFE_TICKS: u32 = 800;
/// Faster than its owner at the start, and than its target, by this many m/s.
const TRACER_LAUNCH: f32 = 25.0;
const TRACER_CLOSING: f32 = 12.0;
const TRACER_SLOWEST: f32 = 40.0;
/// The same for the comet, which has a long way to go.
const COMET_LIFE_TICKS: u32 = 3000;
const COMET_LAUNCH: f32 = 40.0;
const COMET_CLOSING: f32 = 30.0;

const DART_RADIUS: f32 = 2.2;
const DART_LAUNCH: f32 = 30.0;
const DART_SLOWEST: f32 = 60.0;
const DART_BOUNCES: u32 = 3;
const DART_LIFE_TICKS: u32 = 400;
/// Without [`Walls`] it would fly through them: it ends early instead.
const DART_BLIND_TICKS: u32 = 150;
/// Until it bounced or this much time has passed it does not hit its owner.
const DART_ARM_TICKS: u32 = 50;
/// Flies this high over the road, looks for it from above to below, and falls where there is none.
const DART_HEIGHT: f32 = 0.7;
const DART_ABOVE: f32 = 1.5;
const DART_BELOW: f32 = 3.0;
const DART_FALL: f32 = 9.81;
/// Faces that look up less than this are walls.
const ROAD_UP: f32 = 0.6;

/// How close to the owner the car ahead must have driven.
const TRACER_REACH: f32 = 30.0;

/// Distance between two points of a way in metres, and how many are kept (4 km).
const WAY_SPACING: f32 = 2.0;
const WAY_POINTS: usize = 2048;

/// Where a car has driven. Projectiles follow it: it is the track as far as the rules know it, jumps and loops included.
#[derive(Clone, Debug, Default)]
struct Way {
    /// `true`: the car came here through a portal, there is no way from the point before.
    points: VecDeque<(V3, bool)>,
    /// Number of the oldest kept point; numbers stay valid while old points are dropped.
    first: u64,
    /// Counts breaks (respawn, gap): a projectile does not cross them.
    part: u32,
}

impl Way {
    fn record(&mut self, p: V3, seat: &Seat) {
        if seat.jumped && !seat.ported {
            self.first += self.points.len() as u64;
            self.points.clear();
            self.part += 1;
        }
        if seat.ported || self.points.back().is_none_or(|(b, _)| math::distance(*b, p) >= WAY_SPACING) {
            self.points.push_back((p, seat.ported));
        }
        if self.points.len() > WAY_POINTS {
            self.points.pop_front();
            self.first += 1;
        }
    }

    fn end(&self) -> u64 {
        self.first + self.points.len() as u64
    }

    fn get(&self, i: u64) -> Option<(V3, bool)> {
        self.points.get(usize::try_from(i.checked_sub(self.first)?).ok()?).copied()
    }

    /// The point nearest to `p` in the car's latest passage within `radius`.
    fn passage(&self, p: V3, radius: f32) -> Option<u64> {
        let mut best: Option<(f32, u64)> = None;
        for (i, (q, _)) in self.points.iter().enumerate().rev() {
            let d = math::distance(*q, p);
            if d > radius {
                if best.is_some() {
                    break;
                }
            } else if best.is_none_or(|(b, _)| d < b) {
                best = Some((d, self.first + i as u64));
            }
        }
        best.map(|(_, i)| i)
    }
}

#[derive(Clone, Debug, Default)]
struct Car {
    hand: Option<Item>,
    shield: u32,
    surge: u32,
    /// Ticks until the driver has the car back after a hit.
    spun: u32,
    safe: u32,
    way: Way,
}

/// Where a box stands: on the road, or in the air above a point where a road would be.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxSpot {
    pub ground: V3,
    /// Unit normal of the road.
    pub up: V3,
}

impl BoxSpot {
    pub fn middle(&self) -> V3 {
        math::add(self.ground, math::scale(self.up, BOX_HEIGHT))
    }
}

impl From<V3> for BoxSpot {
    fn from(ground: V3) -> BoxSpot {
        BoxSpot { ground, up: [0.0, 1.0, 0.0] }
    }
}

#[derive(Clone, Copy, Debug)]
struct ItemBox {
    at: V3,
    /// Ticks until it is there again.
    away: u32,
}

#[derive(Clone, Copy, Debug)]
struct Trap {
    item: Item,
    owner: usize,
    at: V3,
    /// From the middle to the outermost point of a fence; 0 for the others.
    across: V3,
    age: u32,
}

/// Flies along the way of its target: a tracer or a comet.
#[derive(Clone, Copy, Debug)]
struct Seeker {
    item: Item,
    owner: usize,
    target: usize,
    before: V3,
    at: V3,
    speed: f32,
    /// Next point of the target's way.
    next: u64,
    part: u32,
    age: u32,
}

#[derive(Clone, Copy, Debug)]
struct Dart {
    id: u32,
    item: Item,
    owner: usize,
    before: V3,
    at: V3,
    velocity: V3,
    bounces: u32,
    age: u32,
    /// Ticks it flies at most without walls.
    most: u32,
}

impl Dart {
    /// One tick; `false`: it is gone.
    fn fly(&mut self, walls: Option<&dyn Walls>, portals: &[[Gate; 2]]) -> bool {
        self.age += 1;
        self.before = self.at;
        let Some(walls) = walls else {
            self.at = math::add(self.at, math::scale(self.velocity, TICK_S));
            return self.age <= self.most;
        };
        let mut left = 1.0;
        // Two walls or portals at most in one tick: a corner.
        for _ in 0..3 {
            let to = math::add(self.at, math::scale(self.velocity, TICK_S * left));
            let face = walls.face(self.at, to);
            if let Some(o) = passage::pass(portals, self.at, to, self.velocity).filter(|o| face.is_none_or(|(s, _)| o.share <= s)) {
                (self.before, self.at, self.velocity) = (o.at, o.at, o.velocity);
                left *= 1.0 - o.share;
                continue;
            }
            let Some((share, n)) = face else {
                self.at = to;
                break;
            };
            let share = share.clamp(0.0, 1.0);
            // Just in front of the face, so that the next look does not start behind it.
            let hit = math::add(self.at, math::scale(math::sub(to, self.at), share));
            self.at = math::add(hit, math::scale(n, 0.05));
            left *= 1.0 - share;
            if n[1] > ROAD_UP {
                // Uphill or landing: on over the road.
                self.velocity[1] = 0.0;
                self.at[1] += DART_HEIGHT;
                break;
            }
            self.bounces += 1;
            if self.bounces > if self.item == Item::Volley { 0 } else { DART_BOUNCES } {
                return false;
            }
            let flat = [n[0], 0.0, n[2]];
            let l = math::length(flat);
            if l < 0.1 {
                return false;
            }
            let flat = math::scale(flat, 1.0 / l);
            self.velocity = math::sub(self.velocity, math::scale(flat, 2.0 * math::dot(self.velocity, flat)));
        }
        let look = |y: f32| [self.at[0], self.at[1] + y, self.at[2]];
        match walls.face(look(DART_ABOVE), look(-DART_BELOW)).filter(|(_, n)| n[1] > ROAD_UP) {
            Some((share, _)) => {
                let road = self.at[1] + DART_ABOVE - share * (DART_ABOVE + DART_BELOW);
                (self.at[1], self.velocity[1]) = (road + DART_HEIGHT, 0.0);
            }
            None => self.velocity[1] -= DART_FALL * TICK_S,
        }
        self.age <= DART_LIFE_TICKS
    }
}

/// A contact found in this tick; all are judged together afterwards.
#[derive(Clone, Copy, Debug)]
struct Contact {
    moment: f32,
    player: usize,
    by: usize,
    item: Item,
    /// The middle was on the right (-1) or left (1) of the car: that way oil turns it.
    side: f32,
}

#[derive(Clone, Debug)]
pub struct Items {
    seed: u64,
    allowed: ItemSet,
    cars: Vec<Car>,
    boxes: Vec<ItemBox>,
    traps: Vec<Trap>,
    seekers: Vec<Seeker>,
    darts: Vec<Dart>,
    /// Darts fired so far.
    fired: u32,
    /// Who pulls at whom, and for how many ticks more; only for the picture.
    tows: Vec<(usize, usize, u32)>,
    walls: Option<Arc<dyn Walls>>,
    /// Ticks until a box is there again.
    box_away: u32,
    /// Every such checkpoint gives an item.
    checkpoints: u32,
}

/// Shares of [`Item::ALL`] at a place among `players`.
fn shares(place: usize, players: usize) -> [u32; Item::ALL.len()] {
    let last = players.saturating_sub(1).max(1) as u32;
    let behind = (place.saturating_sub(1) as u32).min(last);
    std::array::from_fn(|i| match Item::ALL[i] {
        Item::Surge if 2 * behind <= last => 0,
        _ => LEADER[i] * (last - behind) + LAST[i] * behind,
    })
}

impl Items {
    /// `boxes`: ground points.
    pub fn new(players: usize, seed: u64, boxes: Vec<V3>, walls: Option<Arc<dyn Walls>>) -> Items {
        let mut new = Items {
            seed,
            allowed: ItemSet::ALL,
            cars: vec![Car::default(); players],
            boxes: Vec::new(),
            traps: Vec::new(),
            seekers: Vec::new(),
            darts: Vec::new(),
            fired: 0,
            tows: Vec::new(),
            walls,
            box_away: 0,
            checkpoints: 1,
        };
        new.set_boxes(boxes.into_iter().map(BoxSpot::from));
        new.with_options(&ItemOptions::default())
    }

    /// Other boxes from now on, all of them there.
    pub fn set_boxes(&mut self, boxes: impl IntoIterator<Item = BoxSpot>) {
        self.boxes = boxes.into_iter().filter(|_| !self.allowed.is_empty()).map(|b| ItemBox { at: b.middle(), away: 0 }).collect();
    }

    /// Which items are dealt says [`Self::allow`].
    pub fn with_options(mut self, o: &ItemOptions) -> Items {
        self.box_away = u32::from(o.box_seconds.max(1)) * TICKS_PER_S;
        self.checkpoints = u32::from(o.checkpoints.max(1));
        self
    }

    /// Only these are dealt from now on; with none of them there are no boxes either.
    pub fn allow(&mut self, set: ItemSet) {
        self.allowed = set;
        if set.is_empty() {
            self.boxes.clear();
        }
    }

    pub fn reset(&mut self, seed: u64) {
        self.seed = seed;
        self.cars.fill(Car::default());
        self.boxes.iter_mut().for_each(|b| b.away = 0);
        self.traps.clear();
        self.seekers.clear();
        self.darts.clear();
        self.tows.clear();
    }

    pub fn restart(&mut self, k: usize) {
        self.cars[k] = Car::default();
        self.seekers.retain(|t| t.target != k);
        self.tows.retain(|(a, b, _)| *a != k && *b != k);
    }

    /// What flies without walls.
    pub fn flights(&self) -> impl Iterator<Item = Flight> + '_ {
        let blind = self.walls.is_none();
        self.darts.iter().filter(move |_| blind).map(|d| Flight { id: d.id, owner: d.owner, at: math::sub(d.at, math::scale(d.velocity, d.age as f32 * TICK_S)), velocity: d.velocity })
    }

    /// The flight ends this many ticks after it began, if it is one of `owner`; never later than before.
    pub fn shorten(&mut self, owner: usize, id: u32, ticks: u32) {
        if let Some(d) = self.darts.iter_mut().find(|d| (d.owner, d.id) == (owner, id)) {
            d.most = d.most.min(ticks);
        }
    }

    pub fn view(&self, v: &mut View) {
        for (c, car) in v.cars.iter_mut().zip(&self.cars) {
            (c.hand, c.shield, c.surge, c.spinning) = (car.hand, car.shield > 0, car.surge > 0, car.spun > 0);
        }
        v.boxes = self.boxes.iter().map(|b| b.away == 0).collect();
        v.traps = self.traps.iter().filter(|t| t.item != Item::Fence).map(|t| (t.item, t.at)).collect();
        v.fences = self.traps.iter().filter(|t| t.item == Item::Fence).map(|t| [math::sub(t.at, t.across), math::add(t.at, t.across)]).collect();
        v.tows = self.tows.iter().map(|(a, b, _)| (*a, *b)).collect();
        v.shots = self.seekers.iter().map(|t| (t.item, t.before, t.at)).chain(self.darts.iter().map(|d| (d.item, d.before, d.at))).collect();
    }

    /// The steps run for all players one after the other: ways, pick-up, use, movement, contacts, effects. No step
    /// reads what the same step wrote for another player.
    pub fn tick(&mut self, race: &Race, out: &mut Outcome) {
        for (car, seat) in self.cars.iter_mut().zip(&race.seats) {
            let Some(p) = seat.now else { continue };
            car.way.record(p.motion.position, seat);
            for left in [&mut car.shield, &mut car.surge, &mut car.spun, &mut car.safe] {
                *left = left.saturating_sub(1);
            }
            if seat.respawned {
                (car.safe, car.surge, car.spun) = (SAFE_TICKS, 0, 0);
            }
        }
        if self.boxes.is_empty() {
            self.pick_up_at_checkpoints(race, out);
        } else {
            self.pick_up_boxes(race, out);
        }
        self.tows.retain_mut(|(a, b, left)| {
            *left -= 1;
            *left > 0 && [*a, *b].iter().all(|k| race.seats[*k].racing() && !race.seats[*k].jumped)
        });
        self.use_items(race, out);
        self.move_seekers(race);
        if !self.darts.is_empty() {
            let walls = self.walls.clone();
            let portals = walls.as_ref().map(|w| w.portals()).unwrap_or_default();
            self.darts.retain_mut(|d| d.fly(walls.as_deref(), &portals));
        }
        self.contacts(race, out);
    }

    fn pick_up_at_checkpoints(&mut self, race: &Race, out: &mut Outcome) {
        for (k, seat) in race.seats.iter().enumerate() {
            if seat.passed && seat.racing() && seat.progress % self.checkpoints == 0 {
                self.deal(race, k, u64::from(seat.progress), out);
            }
        }
    }

    /// The first car takes a box; exactly level ones both do.
    fn pick_up_boxes(&mut self, race: &Race, out: &mut Outcome) {
        for i in 0..self.boxes.len() {
            let b = &mut self.boxes[i];
            if b.away > 0 {
                b.away -= 1;
                continue;
            }
            let at = b.at;
            let reach = |seat: &Seat| seat.position().filter(|_| seat.racing()).and_then(|p| math::meet(seat.before, p, at, at, BOX_RADIUS));
            let moments: Vec<Option<f32>> = race.seats.iter().map(reach).collect();
            let Some(first) = moments.iter().flatten().copied().min_by(f32::total_cmp) else { continue };
            b.away = self.box_away;
            for k in (0..moments.len()).filter(|k| moments[*k] == Some(first)) {
                self.deal(race, k, i as u64, out);
            }
        }
    }

    /// An item into an empty hand. Not from a running generator: two players level at the same checkpoint or box draw
    /// the same item.
    fn deal(&mut self, race: &Race, k: usize, source: u64, out: &mut Outcome) {
        if self.cars[k].hand.is_some() {
            return;
        }
        let random = rng::mix(rng::mix(self.seed, race.tick), source);
        let mut shares = shares(race.place(k), race.present());
        for (s, _) in shares.iter_mut().zip(Item::ALL).filter(|(_, i)| !self.allowed.has(*i)) {
            *s = 0;
        }
        self.cars[k].hand = rng::choose(random, &shares).map(|i| Item::ALL[i]);
        out.events.extend(self.cars[k].hand.map(|item| Event::Got { player: k, item }));
    }

    fn use_items(&mut self, race: &Race, out: &mut Outcome) {
        // As it was before anybody used something in this tick.
        let open: Vec<bool> = self.cars.iter().map(|c| c.safe == 0 && c.surge == 0).collect();
        let mut pulls = Vec::new();
        for (k, seat) in race.seats.iter().enumerate() {
            let Some(p) = seat.now.filter(|p| p.button && seat.racing()) else { continue };
            let Some(item) = self.cars[k].hand else { continue };
            let done = match item {
                _ if self.cars[k].spun > 0 => false,
                Item::Boost => {
                    out.effects.push((k, Effect::Push { step: BOOST_STEP, ticks: BOOST_TICKS, within: BOOST_WITHIN }));
                    true
                }
                Item::Surge => {
                    self.cars[k].surge = SURGE_TICKS;
                    out.effects.push((k, Effect::Push { step: SURGE_STEP, ticks: SURGE_TICKS, within: SURGE_TICKS }));
                    true
                }
                Item::Shield => {
                    self.cars[k].shield = SHIELD_TICKS;
                    true
                }
                Item::Clamp | Item::Oil | Item::Fence => p.steady() && {
                    let q = p.motion.rotation;
                    let across = if item == Item::Fence { math::rotate(q, [FENCE_HALF, 0.0, 0.0]) } else { [0.0; 3] };
                    self.drop_trap(item, k, math::sub(p.motion.position, math::scale(math::forward(q), TRAP_BEHIND)), across);
                    true
                },
                Item::Winch => match self.car_ahead(race, k, p.motion.position, false) {
                    Some((j, _)) if open[j] && race.seats[j].position().is_some_and(|q| math::distance(q, p.motion.position) < WINCH_REACH) => {
                        pulls.push((k, j));
                        true
                    }
                    _ => false,
                },
                Item::Tracer | Item::Comet => match self.car_ahead(race, k, p.motion.position, item == Item::Comet) {
                    Some((target, next)) => {
                        let (at, speed) = (p.motion.position, math::length(p.motion.velocity));
                        let launch = if item == Item::Comet { COMET_LAUNCH } else { TRACER_LAUNCH };
                        let speed = (speed + launch).max(TRACER_SLOWEST);
                        self.seekers.push(Seeker { item, owner: k, target, before: at, at, speed, next, part: self.cars[target].way.part, age: 0 });
                        true
                    }
                    None => false,
                },
                Item::Dart | Item::Volley | Item::Recoil => p.steady() && {
                    let q = p.motion.rotation;
                    let fast = (math::length(p.motion.velocity) + DART_LAUNCH).max(DART_SLOWEST);
                    let at = p.motion.position;
                    let mut shoot = |x: f32, speed: f32| {
                        let velocity = math::rotate(q, [x * speed, 0.0, speed]);
                        self.fired = self.fired.wrapping_add(1);
                        self.darts.push(Dart { id: self.fired, item, owner: k, before: at, at, velocity, bounces: 0, age: 0, most: DART_BLIND_TICKS });
                    };
                    match item {
                        Item::Volley => [-VOLLEY_SPREAD, 0.0, VOLLEY_SPREAD].into_iter().for_each(|x| shoot(x, fast)),
                        Item::Recoil => {
                            shoot(0.0, -RECOIL_SPEED);
                            out.effects.push((k, Effect::Push { step: RECOIL_STEP, ticks: RECOIL_TICKS, within: BOOST_WITHIN }));
                        }
                        _ => shoot(0.0, fast),
                    }
                    true
                },
            };
            if done {
                self.cars[k].hand = None;
                out.events.push(Event::Used { player: k, item });
            } else {
                out.events.push(Event::NotNow { player: k });
            }
        }
        self.tow(race, &pulls, out);
    }

    /// All winches of a tick together: two at one car both pull, and it is slowed once.
    fn tow(&mut self, race: &Race, pulls: &[(usize, usize)], out: &mut Outcome) {
        let mut held: Vec<usize> = pulls.iter().map(|(_, j)| *j).collect();
        held.sort_unstable();
        held.dedup();
        held.retain(|&j| {
            let other = &mut self.cars[j];
            other.safe = SAFE_TICKS;
            let shield = std::mem::take(&mut other.shield) > 0;
            if shield {
                out.events.push(Event::Blocked { player: j });
            } else {
                let steady = race.seats[j].now.is_some_and(|p| p.steady());
                out.effects.push((j, Item::Winch.hit(steady, false)));
            }
            !shield
        });
        // Pushes after all slowdowns: one ends the other, and the order of the seats must not decide which.
        for &(k, j) in pulls.iter().filter(|(_, j)| held.contains(j)) {
            out.effects.push((k, Effect::Push { step: WINCH_STEP, ticks: WINCH_TICKS, within: WINCH_TICKS }));
            out.events.push(Event::Hit { player: j, by: k, item: Item::Winch });
            self.tows.push((k, j, WINCH_TICKS));
        }
    }

    fn drop_trap(&mut self, item: Item, owner: usize, at: V3, across: V3) {
        if self.traps.iter().filter(|c| c.owner == owner).count() >= TRAPS_PER_PLAYER
            && let Some(oldest) = self.traps.iter().position(|c| c.owner == owner)
        {
            self.traps.remove(oldest);
        }
        self.traps.push(Trap { item, owner, at, across, age: 0 });
    }

    /// The nearest car that drove past here before and is not behind in the race, or with `leader` only the first of
    /// those still driving: (player, point of its way to follow).
    fn car_ahead(&self, race: &Race, k: usize, from: V3, leader: bool) -> Option<(usize, u64)> {
        let first = (0..race.seats.len()).filter(|j| race.seats[*j].racing()).map(|j| race.place(j)).min()?;
        if leader && race.place(k) == first {
            return None;
        }
        let mut best: Option<(u64, f32, usize, u64)> = None;
        for (j, seat) in race.seats.iter().enumerate() {
            let Some(p) = seat.position().filter(|_| j != k && seat.racing() && seat.progress >= race.seats[k].progress) else { continue };
            if leader && race.place(j) != first {
                continue;
            }
            let way = &self.cars[j].way;
            let Some(i) = way.passage(from, TRACER_REACH) else { continue };
            // Beside or behind: its way ends here.
            let lead = way.end() - i;
            if lead < 4 {
                continue;
            }
            let d = math::distance(p, from);
            if best.is_none_or(|(l, b, ..)| lead < l || lead == l && d < b) {
                best = Some((lead, d, j, i + 1));
            }
        }
        best.map(|(_, _, j, i)| (j, i))
    }

    fn move_seekers(&mut self, race: &Race) {
        let cars = &self.cars;
        self.seekers.retain_mut(|t| {
            let seat = &race.seats[t.target];
            let (life, closing) = if t.item == Item::Comet { (COMET_LIFE_TICKS, COMET_CLOSING) } else { (TRACER_LIFE_TICKS, TRACER_CLOSING) };
            t.age += 1;
            if t.age > life || !seat.racing() {
                return false;
            }
            t.before = t.at;
            // The target's simulation pauses: so does the projectile.
            let Some(p) = seat.now else { return true };
            let way = &cars[t.target].way;
            if way.part != t.part {
                return false;
            }
            t.next = t.next.max(way.first);
            let mut left = t.speed.max(math::length(p.motion.velocity) + closing) * TICK_S;
            loop {
                let point = way.get(t.next);
                if let Some((p, true)) = point {
                    (t.before, t.at) = (p, p);
                    t.next += 1;
                    continue;
                }
                let goal = point.map_or(p.motion.position, |(p, _)| p);
                let d = math::distance(goal, t.at);
                if d > left {
                    t.at = math::add(t.at, math::scale(math::sub(goal, t.at), left / d));
                    return true;
                }
                t.at = goal;
                left -= d;
                if point.is_none() {
                    return true;
                }
                t.next += 1;
            }
        });
    }

    fn contacts(&mut self, race: &Race, out: &mut Outcome) {
        let mut found: Vec<Contact> = Vec::new();
        self.seekers.retain(|t| {
            let seat = &race.seats[t.target];
            let Some(at) = seat.position() else { return true };
            let hit = math::meet(t.before, t.at, seat.before, at, TRACER_RADIUS);
            found.extend(hit.map(|moment| Contact { moment, player: t.target, by: t.owner, item: t.item, side: 1.0 }));
            hit.is_none()
        });
        let cars = &self.cars;
        // The first car takes it; cars that are safe are passed. Exactly level ones are both hit.
        let mut first_of = |item: Item, by: usize, spare: Option<usize>, before: V3, at: V3, across: V3, radius: f32| -> bool {
            let mut first: Option<f32> = None;
            let start = found.len();
            for (k, seat) in race.seats.iter().enumerate() {
                let Some(p) = seat.position().filter(|_| seat.racing() && cars[k].safe == 0 && spare != Some(k)) else { continue };
                let parts: &[f32] = if across == [0.0; 3] { &[0.0] } else { &[-1.0, -0.5, 0.0, 0.5, 1.0] };
                let meet = |s: &f32| {
                    let off = math::scale(across, *s);
                    math::meet(seat.before, p, math::add(before, off), math::add(at, off), radius)
                };
                let Some(moment) = parts.iter().filter_map(meet).min_by(f32::total_cmp) else { continue };
                if first.is_none_or(|f| moment < f) {
                    first = Some(moment);
                    found.truncate(start);
                }
                if first == Some(moment) {
                    let ahead = seat.now.map_or([0.0; 3], |n| math::forward(n.motion.rotation));
                    let off = math::sub(at, p);
                    // Positive: the trap lies left of the car.
                    let left = ahead[2] * off[0] - ahead[0] * off[2];
                    found.push(Contact { moment, player: k, by, item, side: if left < 0.0 { -1.0 } else { 1.0 } });
                }
            }
            first.is_some()
        };
        self.darts.retain(|d| {
            let spare = (d.bounces == 0 && d.age <= DART_ARM_TICKS).then_some(d.owner);
            !first_of(d.item, d.owner, spare, d.before, d.at, [0.0; 3], DART_RADIUS)
        });
        self.traps.retain_mut(|t| {
            t.age += 1;
            let life = if t.item == Item::Fence { FENCE_LIFE_TICKS } else { TRAP_LIFE_TICKS };
            t.age <= TRAP_ARM_TICKS || !first_of(t.item, t.owner, None, t.at, t.at, t.across, TRAP_RADIUS) && t.age < life
        });
        for (by, seat) in race.seats.iter().enumerate().filter(|(j, s)| cars[*j].surge > 0 && s.racing()) {
            let Some(me) = seat.now else { continue };
            for (k, other) in race.seats.iter().enumerate() {
                let Some(p) = other.position().filter(|_| k != by && other.racing() && cars[k].surge == 0) else { continue };
                let d = math::rotate_back(me.motion.rotation, math::sub(p, me.motion.position));
                if (0..3).all(|i| d[i].abs() < SURGE_REACH[i]) {
                    // Turned away from the one who comes past.
                    found.push(Contact { moment: 1.0, player: k, by, item: Item::Surge, side: if d[0] < 0.0 { -1.0 } else { 1.0 } });
                }
            }
        }
        // One result per car and tick, whatever was found first.
        for (k, car) in self.cars.iter_mut().enumerate() {
            let earliest = found.iter().filter(|c| c.player == k).min_by(|a, b| a.moment.total_cmp(&b.moment));
            let Some(c) = earliest.filter(|_| car.safe == 0) else { continue };
            if car.surge > 0 {
                out.events.push(Event::Blocked { player: k });
                continue;
            }
            car.safe = SAFE_TICKS;
            if car.shield > 0 {
                car.shield = 0;
                out.events.push(Event::Blocked { player: k });
                continue;
            }
            let hit = c.item.hit(race.seats[k].now.is_some_and(|p| p.steady()), c.side > 0.0);
            if let Effect::SpinOut { lift, .. } = hit {
                car.spun = spin_ticks(lift) + DELAY as u32;
                car.safe = car.spun + SAFE_AFTER_SPIN;
            }
            out.effects.push((k, hit));
            out.events.push(Event::Hit { player: k, by: c.by, item: c.item });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::Drive;
    use crate::{End, Game, PlayerTick};
    use tmf_scene::CarMotion;

    /// 400 km/h.
    const FAST: f32 = 400.0 / 3.6;

    /// Cars on a straight road along +Z that do what the effects say.
    #[derive(Clone)]
    struct Road {
        game: Items,
        race: Race,
        cars: Vec<PlayerTick>,
        acts: Vec<Drive>,
        out: Outcome,
    }

    impl Road {
        fn new(cars: &[(f32, f32, f32)]) -> Road {
            let car = |&(x, z, v): &(f32, f32, f32)| PlayerTick {
                motion: CarMotion { position: [x, 10.0, z], rotation: [0.0, 0.0, 0.0, 1.0], velocity: [0.0, 0.0, v], angular_velocity: [0.0; 3] },
                ground: [Some(16); 4],
                ..Default::default()
            };
            Road { game: Items::new(cars.len(), 1, Vec::new(), None), race: Race::new(cars.len()), cars: cars.iter().map(car).collect(), acts: vec![Drive::default(); cars.len()], out: Outcome::default() }
        }

        fn tick(&mut self) -> Vec<Event> {
            self.out = Outcome::default();
            let all: Vec<_> = self.cars.iter().copied().map(Some).collect();
            self.race.observe(&all);
            self.game.tick(&self.race, &mut self.out);
            self.race.tick += 1;
            for c in &mut self.cars {
                c.button = false;
            }
            for (k, e) in &self.out.effects {
                self.acts[*k].start(*e);
            }
            for (c, d) in self.cars.iter_mut().zip(&mut self.acts) {
                c.motion = d.step(&c.motion, c.steady()).unwrap_or(c.motion);
                let (p, v) = (&mut c.motion.position, &mut c.motion.velocity);
                *p = math::add(*p, math::scale(*v, TICK_S));
                // The road.
                v[1] -= 0.25;
                if p[1] <= 10.0 {
                    (p[1], v[1]) = (10.0, 0.0);
                }
            }
            self.out.events.clone()
        }

        fn run(&mut self, ticks: u32) -> Vec<Event> {
            (0..ticks).flat_map(|_| self.tick()).collect()
        }

        fn press(&mut self, k: usize, item: Item) {
            self.game.cars[k].hand = Some(item);
            self.cars[k].button = true;
        }

        fn speed(&self, k: usize) -> f32 {
            math::length(self.cars[k].motion.velocity)
        }
    }

    #[test]
    fn a_checkpoint_fills_an_empty_hand_once() {
        let mut r = Road::new(&[(0.0, 0.0, 50.0), (3.0, 0.0, 50.0)]);
        assert!(r.run(5).is_empty());
        r.cars[0].progress = 1;
        let ev = r.tick();
        assert!(matches!(ev[..], [Event::Got { player: 0, .. }]), "{ev:?}");
        let hand = r.game.cars[0].hand;
        r.cars[0].progress = 2;
        assert!(r.run(10).is_empty(), "one item in hand");
        assert_eq!(r.game.cars[0].hand, hand);
    }

    #[test]
    fn the_place_decides_what_comes() {
        let surge = |p, n| shares(p, n)[7] > 0;
        assert_eq!([surge(1, 2), surge(2, 2), surge(2, 4), surge(3, 4), surge(4, 4)], [false, true, false, true, true]);
        assert_eq!(shares(1, 4), LEADER.map(|w| 3 * w));
        assert_eq!(shares(4, 4), LAST.map(|w| 3 * w));
        assert_eq!(shares(1, 1), LEADER);
        for n in 2..=4 {
            assert_eq!((shares(1, n)[3], shares(1, n)[5]), (0, 0), "the leader has nobody to follow");
            for p in 1..n {
                assert!(shares(p, n)[0] < shares(p + 1, n)[0], "more boost further behind");
            }
        }
    }

    #[test]
    fn boost_adds_60_kmh_and_waits_in_the_air() {
        let mut r = Road::new(&[(0.0, 0.0, 50.0)]);
        r.press(0, Item::Boost);
        r.cars[0].ground = [None; 4];
        assert_eq!(r.tick(), [Event::Used { player: 0, item: Item::Boost }]);
        r.run(20);
        assert_eq!(r.speed(0), 50.0, "nothing happens in the air");
        r.cars[0].ground = [Some(16); 4];
        r.run(100);
        assert!((r.speed(0) - 50.0 - 60.0 / 3.6).abs() < 0.01, "{}", r.speed(0));
    }

    #[test]
    fn a_clamp_catches_a_car_at_400_kmh() {
        // Every start offset within one tick's way, so that no phase slips through.
        for i in 0..20 {
            let mut r = Road::new(&[(0.0, 100.0, 60.0), (1.5, -30.0 - 0.1 * i as f32, FAST)]);
            r.press(0, Item::Clamp);
            let ev = r.run(200);
            assert!(ev.contains(&Event::Hit { player: 1, by: 0, item: Item::Clamp }), "offset {i}: {ev:?}");
            assert!((r.speed(1) / FAST - 0.6).abs() < 0.01, "40 % slower: {}", r.speed(1) / FAST);
            assert_eq!(r.cars[1].motion.velocity[0], 0.0, "straight on");
            assert!(r.game.traps.is_empty(), "used up");
            assert_eq!(r.speed(0), 60.0);
        }
        let mut r = Road::new(&[(0.0, 100.0, 60.0), (5.0, -30.0, FAST)]);
        r.press(0, Item::Clamp);
        assert_eq!(r.run(200).len(), 1, "5 m beside it nothing happens");
    }

    #[test]
    fn a_clamp_needs_ground_and_three_are_the_limit() {
        let mut r = Road::new(&[(0.0, 0.0, 60.0)]);
        r.press(0, Item::Clamp);
        r.cars[0].ground = [None; 4];
        assert_eq!(r.tick(), [Event::NotNow { player: 0 }]);
        assert_eq!(r.game.cars[0].hand, Some(Item::Clamp), "it stays in hand");
        r.cars[0].ground = [Some(16); 4];
        for _ in 0..5 {
            r.press(0, Item::Clamp);
            r.run(20);
        }
        assert_eq!(r.game.traps.len(), TRAPS_PER_PLAYER);
        r.run(TRAP_LIFE_TICKS);
        assert!(r.game.traps.is_empty(), "they do not stay for ever");
    }

    #[test]
    fn a_tracer_follows_the_way_and_hits_at_400_kmh() {
        let mut r = Road::new(&[(0.0, 0.0, FAST), (4.0, 60.0, FAST)]);
        // Player 2 drives a wide curve: the straight line to it leaves the road.
        for i in 0..200u32 {
            let bend = if i < 100 { 0.5 } else { -0.5 };
            r.cars[1].motion.velocity[0] += bend;
            r.tick();
        }
        r.cars[0].motion.position = r.game.cars[1].way.points[60].0;
        r.tick();
        r.press(0, Item::Tracer);
        assert_eq!(r.tick(), [Event::Used { player: 0, item: Item::Tracer }]);
        let mut hit = false;
        for _ in 0..TRACER_LIFE_TICKS {
            let ev = r.tick();
            if let Some(t) = r.game.seekers.first() {
                let near = r.game.cars[1].way.points.iter().map(|(p, _)| math::distance(*p, t.at)).fold(f32::MAX, f32::min);
                assert!(near < 2.0, "off the way by {near} m");
            }
            if ev.contains(&Event::Hit { player: 1, by: 0, item: Item::Tracer }) {
                hit = true;
                break;
            }
        }
        assert!(hit);
        assert!(r.game.seekers.is_empty());
    }

    #[test]
    fn a_tracer_needs_someone_ahead_and_a_respawn_shakes_it_off() {
        let mut r = Road::new(&[(0.0, 0.0, 50.0), (3.0, 100.0, 50.0)]);
        r.run(20);
        r.press(1, Item::Tracer);
        assert_eq!(r.tick(), [Event::NotNow { player: 1 }], "the leader");
        r.press(0, Item::Tracer);
        assert_eq!(r.tick(), [Event::NotNow { player: 0 }], "player 2 has not driven past here");
        r.run(300);
        r.cars[0].button = true;
        assert_eq!(r.tick(), [Event::Used { player: 0, item: Item::Tracer }]);
        r.cars[1].motion.position[2] += 300.0;
        r.cars[1].respawns += 1;
        r.tick();
        assert!(r.game.seekers.is_empty());
    }

    #[test]
    fn the_shield_takes_one_hit() {
        let mut r = Road::new(&[(0.0, 100.0, 60.0), (0.0, 0.0, FAST)]);
        r.press(0, Item::Clamp);
        r.press(1, Item::Shield);
        let ev = r.run(200);
        assert!(ev.contains(&Event::Blocked { player: 1 }), "{ev:?}");
        assert!(!ev.iter().any(|e| matches!(e, Event::Hit { .. })));
        assert_eq!(r.speed(1), FAST);
        assert_eq!(r.game.cars[1].shield, 0, "gone with the hit");
        r.press(1, Item::Shield);
        r.run(SHIELD_TICKS + 1);
        assert_eq!(r.game.cars[1].shield, 0, "and after ten seconds");
    }

    #[test]
    fn a_hit_in_the_air_waits_for_the_ground() {
        let mut r = Road::new(&[(0.0, 100.0, 60.0), (0.0, 0.0, FAST)]);
        r.press(0, Item::Clamp);
        while !r.tick().iter().any(|e| matches!(e, Event::Hit { .. })) {
            r.cars[1].ground = [None; 4];
        }
        r.cars[1].ground = [None; 4];
        let v = r.speed(1);
        r.run(50);
        assert_eq!(r.speed(1), v, "a jump is not cut short");
        r.cars[1].ground = [Some(16); 4];
        r.run(50);
        assert!((r.speed(1) / FAST - 0.6).abs() < 0.01);
    }

    /// Effects and events of each tick.
    type Log = Vec<(Vec<(usize, Effect)>, Vec<String>)>;

    /// A race with everything in it, players in the seats `order`; per tick the outcome with the players' own numbers.
    fn scenario(order: &[usize], seed: u64) -> Log {
        let n = order.len();
        let start = |p: usize| (p as f32, -7.0 * p as f32, 45.0 + 9.0 * p as f32);
        let mut r = Road::new(&order.iter().map(|&p| start(p)).collect::<Vec<_>>());
        r.game = Items::new(n, seed, Vec::new(), None);
        let mut log = Vec::new();
        for t in 0..3000u32 {
            for (seat, &p) in order.iter().enumerate() {
                let c = &mut r.cars[seat];
                c.progress = (c.motion.position[2].max(0.0) / 150.0) as u32;
                c.button = (t + 37 * p as u32) % 90 == 0;
                c.ground = if (t + 11 * p as u32) % 70 < 9 { [None; 4] } else { [Some(16); 4] };
            }
            r.tick();
            // The engine brings a car back to its speed.
            for (seat, &p) in order.iter().enumerate() {
                if !r.acts[seat].spinning() && r.speed(seat) < start(p).2 {
                    r.cars[seat].motion.velocity[2] += 0.3;
                }
            }
            let mut effects: Vec<_> = r.out.effects.iter().map(|(s, e)| (order[*s], *e)).collect();
            effects.sort_by_key(|(p, _)| *p);
            let mut events: Vec<String> = r
                .out
                .events
                .iter()
                .map(|e| match *e {
                    Event::Got { player, item } => format!("{} got {item:?}", order[player]),
                    Event::Used { player, item } => format!("{} used {item:?}", order[player]),
                    Event::NotNow { player } => format!("{} not now", order[player]),
                    Event::Hit { player, by, item } => format!("{} hit by {} {item:?}", order[player], order[by]),
                    Event::Blocked { player } => format!("{} blocked", order[player]),
                    _ => String::new(),
                })
                .collect();
            events.sort();
            log.push((effects, events));
        }
        log
    }

    #[test]
    fn the_same_race_twice_is_the_same() {
        let a = scenario(&[0, 1, 2, 3], 5);
        assert_eq!(a, scenario(&[0, 1, 2, 3], 5));
        assert_ne!(a, scenario(&[0, 1, 2, 3], 6), "the seed matters");
        let several = (5..11).flat_map(|seed| scenario(&[0, 1, 2, 3], seed)).flat_map(|(_, e)| e);
        let events = several.collect::<Vec<_>>().join("\n");
        for word in ["Boost", "Clamp", "Shield", "Tracer", "Dart", "Comet", "Oil", "Surge", "Volley", "Recoil", "Winch", "Fence", "hit by"] {
            assert!(events.contains(word), "the scenario has no {word}");
        }
    }

    #[test]
    fn the_seat_gives_no_advantage() {
        let a = scenario(&[0, 1, 2, 3], 5);
        for order in [[3, 2, 1, 0], [1, 0, 3, 2], [2, 3, 0, 1]] {
            assert_eq!(a, scenario(&order, 5), "seats {order:?}");
        }
    }

    #[test]
    fn two_cars_on_one_clamp_at_the_same_moment_are_both_caught() {
        let mut r = Road::new(&[(-1.0, 0.0, 60.0), (1.0, 0.0, 60.0), (0.0, 200.0, 60.0)]);
        r.press(2, Item::Clamp);
        let ev = r.run(400);
        assert_eq!(ev.iter().filter(|e| matches!(e, Event::Hit { by: 2, .. })).count(), 2, "{ev:?}");
    }

    #[test]
    fn the_race_ends_without_a_missing_player() {
        let car = |finish_ms| Some(PlayerTick { finish_ms, ..Road::new(&[(0.0, 0.0, 50.0)]).cars[0] });
        let mut g = Game::new(3, 1).with_items(Vec::new(), None);
        let mut out = Outcome::default();
        g.tick(&[car(Some(50_000)), car(None), car(None)], &mut out);
        g.set_left(2, true);
        g.tick(&[car(Some(50_000)), car(None), None], &mut out);
        assert!(out.events.is_empty(), "player 2 is still driving");
        g.tick(&[car(Some(50_000)), car(Some(52_000)), None], &mut out);
        assert_eq!(out.events, [Event::Over(End::Finished)]);
        let mut g = Game::new(2, 1).with_items(Vec::new(), None);
        g.set_left(0, true);
        g.set_left(1, true);
        let mut out = Outcome::default();
        g.tick(&[None, None], &mut out);
        assert_eq!(out.events, [Event::Over(End::Abandoned)]);
    }

    #[test]
    fn a_box_comes_back_when_the_options_say() {
        for seconds in [2, 5, 20] {
            let mut r = Road::new(&[(0.0, 20.0, 0.0)]);
            let o = ItemOptions { box_seconds: seconds, ..Default::default() };
            r.game = Items::new(1, 1, vec![[0.0, 10.0, 20.0]], None).with_options(&o);
            r.tick();
            let there = |r: &Road| r.game.boxes[0].away == 0;
            r.cars[0].motion.position[2] = 60.0;
            r.run(u32::from(seconds) * TICKS_PER_S - 1);
            assert!(!there(&r), "{seconds} s");
            r.run(1);
            assert!(there(&r), "{seconds} s");
        }
    }

    #[test]
    fn every_so_many_checkpoints_give_an_item() {
        let items = |every: u8| {
            let mut r = Road::new(&[(0.0, 0.0, 10.0)]);
            r.game = Items::new(1, 1, Vec::new(), None).with_options(&ItemOptions { checkpoints: every, ..Default::default() });
            (1..=6)
                .filter(|n| {
                    r.cars[0].progress = *n;
                    r.game.cars[0].hand = None;
                    r.tick().iter().any(|e| matches!(e, Event::Got { .. }))
                })
                .collect::<Vec<u32>>()
        };
        assert_eq!(items(1), [1, 2, 3, 4, 5, 6]);
        assert_eq!(items(2), [2, 4, 6]);
        assert_eq!(items(3), [3, 6]);
    }

    #[test]
    fn only_allowed_items_are_dealt() {
        let set = ItemSet::parse("dart  boost").unwrap();
        assert_eq!((set.to_string().as_str(), ItemSet::parse(&ItemSet::ALL.to_string())), ("boost dart", Ok(ItemSet::ALL)));
        assert!(ItemSet::parse("dart star").is_err() && ItemSet::parse("").unwrap().is_empty());
        assert_eq!(set.and(ItemSet::parse("oil dart").unwrap()), ItemSet::NONE.with(Item::Dart));
        let deal = |set: ItemSet, seed| {
            let mut r = Road::new(&[(0.0, 0.0, 60.0), (30.0, 50.0, 60.0)]);
            r.game = Items::new(2, seed, vec![[0.0, 10.0, 20.0]], None);
            r.game.allow(set);
            r.run(60);
            r.game.cars[0].hand
        };
        let got: Vec<_> = (0..50).filter_map(|seed| deal(set, seed)).collect();
        assert!(got.len() == 50 && got.contains(&Item::Dart) && got.contains(&Item::Boost) && got.iter().all(|i| set.has(*i)), "{got:?}");
        assert_eq!(deal(ItemSet::NONE, 1), None);
    }

    #[test]
    fn a_box_is_taken_by_driving_through_and_comes_back() {
        for v in [5.0, FAST] {
            let mut r = Road::new(&[(1.0, 0.0, v), (30.0, 0.0, v)]);
            r.game = Items::new(2, 1, vec![[0.0, 10.0, 20.0]], None);
            r.cars[0].progress = 1;
            let ev = r.run((25.0 / v / TICK_S) as u32);
            assert!(matches!(ev[..], [Event::Got { player: 0, .. }]), "once, and not for the checkpoint: {ev:?}");
            assert_ne!(r.game.boxes[0].away, 0);
            r.cars[0].motion.velocity[2] = 0.0;
            r.run(5 * TICKS_PER_S);
            assert_eq!(r.game.boxes[0].away, 0, "there again");
            // A full hand takes it as well.
            let hand = r.game.cars[0].hand;
            r.cars[0].motion.position = [0.0, 10.0, 20.0];
            assert!(r.run(2).is_empty());
            assert!(r.game.boxes[0].away > 0);
            assert_eq!(r.game.cars[0].hand, hand);
        }
    }

    #[test]
    fn level_cars_draw_the_same_from_one_box() {
        let mut r = Road::new(&[(-1.0, 0.0, 60.0), (1.0, 0.0, 60.0), (0.5, -3.0, 60.0)]);
        r.game = Items::new(3, 4, vec![[0.0, 10.0, 20.0]], None);
        let ev = r.run(60);
        let got: Vec<_> = ev.iter().filter_map(|e| if let Event::Got { player, item } = e { Some((*player, *item)) } else { None }).collect();
        assert_eq!(got.len(), 2, "the third comes too late: {got:?}");
        assert_eq!((got[0].0, got[1].0, got[0].1), (0, 1, got[1].1));
    }

    #[test]
    fn oil_turns_the_car_towards_it_on_the_ground() {
        for (x, left) in [(1.0, false), (-1.0, true)] {
            let mut r = Road::new(&[(0.0, 100.0, 60.0), (x, 0.0, FAST)]);
            r.press(0, Item::Oil);
            let mut effects = Vec::new();
            for _ in 0..200 {
                r.tick();
                effects.extend(r.out.effects.clone());
                assert_eq!(r.cars[1].motion.position[1], 10.0);
            }
            assert_eq!(effects, [(1, Effect::SpinOut { lift: false, left })]);
        }
    }

    #[test]
    fn a_hit_car_is_out_of_action_and_then_safe() {
        let mut r = Road::new(&[(0.0, 0.0, 60.0), (0.5, 40.0, 60.0)]);
        r.press(0, Item::Dart);
        while !r.tick().iter().any(|e| matches!(e, Event::Hit { player: 1, .. })) {}
        assert!(r.game.cars[1].spun > 0);
        r.press(1, Item::Boost);
        assert_eq!(r.tick(), [Event::NotNow { player: 1 }]);
        let mut ticks = 0;
        while r.acts[1].spinning() {
            r.tick();
            ticks += 1;
        }
        assert!((100..=150).contains(&ticks), "{ticks}");
        assert!(r.speed(1) < 1.0 && r.cars[1].motion.position[1] == 10.0, "{:?}", r.cars[1].motion);
        // Another one right away does nothing.
        r.cars[0].motion.position = math::sub(r.cars[1].motion.position, [0.0, 0.0, 20.0]);
        r.press(0, Item::Dart);
        assert_eq!(r.run(100), [Event::Used { player: 0, item: Item::Dart }]);
    }

    #[test]
    fn in_the_air_a_hit_only_slows_after_the_landing() {
        let mut r = Road::new(&[(0.0, 0.0, 60.0), (0.5, 40.0, 60.0)]);
        r.press(0, Item::Dart);
        r.cars[1].ground = [None; 4];
        let ev = r.run(150);
        assert!(ev.contains(&Event::Hit { player: 1, by: 0, item: Item::Dart }), "{ev:?}");
        assert_eq!(r.speed(1), 60.0, "the jump is not cut short");
        r.cars[1].ground = [Some(16); 4];
        r.run(50);
        assert!((r.speed(1) - 42.0).abs() < 0.1, "{}", r.speed(1));
    }

    #[test]
    fn a_surge_is_faster_out_of_reach_and_hits_whom_it_touches() {
        let mut r = Road::new(&[(0.0, 0.0, 60.0), (1.5, 30.0, 50.0), (12.0, 30.0, 50.0), (-1.0, 60.0, 50.0)]);
        r.press(0, Item::Surge);
        r.press(3, Item::Clamp);
        let ev = r.run(300);
        assert!(ev.contains(&Event::Blocked { player: 0 }), "{ev:?}");
        assert!(ev.contains(&Event::Hit { player: 1, by: 0, item: Item::Surge }), "{ev:?}");
        assert!(!ev.iter().any(|e| matches!(e, Event::Hit { player: 0 | 2, .. })), "{ev:?}");
        assert!(r.speed(0) > 75.0, "{}", r.speed(0));
        r.run(SURGE_TICKS);
        assert_eq!(r.game.cars[0].surge, 0);
    }

    #[test]
    fn a_volley_reaches_to_both_sides_and_ends_at_a_wall() {
        for x in [-4.0, 0.0, 4.0] {
            let mut r = Road::new(&[(0.0, 0.0, 0.0), (x, 40.0, 0.0)]);
            r.press(0, Item::Volley);
            let ev = r.run(DART_LIFE_TICKS);
            assert_eq!(ev, [Event::Used { player: 0, item: Item::Volley }, Event::Hit { player: 1, by: 0, item: Item::Volley }], "{x}");
        }
        let mut r = Road::new(&[(0.0, 0.0, 0.0)]);
        r.game.walls = Some(Arc::new(Hall(false)));
        r.press(0, Item::Volley);
        r.tick();
        assert_eq!(r.game.darts.len(), 3);
        r.run(50);
        assert!(r.game.darts.is_empty());
    }

    #[test]
    fn a_recoil_hits_the_one_behind_and_pushes_on() {
        let mut r = Road::new(&[(0.0, 60.0, 60.0), (0.5, 0.0, FAST), (0.0, 100.0, 60.0)]);
        r.press(0, Item::Recoil);
        let ev = r.run(100);
        assert_eq!(ev, [Event::Used { player: 0, item: Item::Recoil }, Event::Hit { player: 1, by: 0, item: Item::Recoil }]);
        assert!((r.speed(0) - 60.0 - 30.0 / 3.6).abs() < 0.01, "{}", r.speed(0));
    }

    #[test]
    fn a_winch_pulls_one_and_holds_the_other() {
        let mut r = Road::new(&[(0.0, 0.0, 60.0), (2.0, 50.0, 60.0)]);
        r.press(1, Item::Winch);
        assert_eq!(r.tick(), [Event::NotNow { player: 1 }], "nobody ahead");
        r.run(100);
        r.press(0, Item::Winch);
        let ev = r.tick();
        assert_eq!(ev, [Event::Used { player: 0, item: Item::Winch }, Event::Hit { player: 1, by: 0, item: Item::Winch }]);
        assert_eq!(r.game.tows.len(), 1);
        r.run(WINCH_TICKS);
        assert!((r.speed(0) - 78.0).abs() < 0.1 && (r.speed(1) - 48.0).abs() < 0.1, "{} {}", r.speed(0), r.speed(1));
        assert!(r.game.tows.is_empty());
        let mut r = Road::new(&[(0.0, 0.0, 60.0), (2.0, 50.0, 60.0)]);
        r.run(100);
        r.game.cars[1].shield = 100;
        r.press(0, Item::Winch);
        assert_eq!(r.tick(), [Event::Used { player: 0, item: Item::Winch }, Event::Blocked { player: 1 }]);
        r.run(10);
        assert_eq!([r.speed(0), r.speed(1)], [60.0; 2]);
    }

    #[test]
    fn a_fence_lies_across_the_road() {
        for (x, hit) in [(-6.5, true), (-3.6, true), (0.0, true), (6.5, true), (7.5, false)] {
            let mut r = Road::new(&[(0.0, 100.0, 60.0), (x, 0.0, FAST)]);
            r.press(0, Item::Fence);
            let ev = r.run(200);
            assert_eq!(ev.contains(&Event::Hit { player: 1, by: 0, item: Item::Fence }), hit, "{x}: {ev:?}");
        }
    }

    #[test]
    fn a_tracer_follows_through_a_portal() {
        let mut r = Road::new(&[(0.0, 0.0, 50.0), (0.0, 40.0, 50.0)]);
        r.run(120);
        r.cars[1].motion.position = [700.0, 10.0, 0.0];
        r.run(20);
        r.press(0, Item::Tracer);
        let ev = r.run(TRACER_LIFE_TICKS);
        assert!(ev.contains(&Event::Hit { player: 1, by: 0, item: Item::Tracer }), "{ev:?}");
    }

    #[test]
    fn the_comet_goes_for_the_leader_past_the_others() {
        let mut r = Road::new(&[(0.0, 0.0, 50.0), (0.0, 40.0, 50.0), (0.0, 90.0, 55.0)]);
        r.run(300);
        for (k, p) in [(1, 1), (2, 2)] {
            r.cars[k].progress = p;
        }
        r.tick();
        r.game.cars.iter_mut().for_each(|c| c.hand = None);
        r.press(2, Item::Comet);
        assert_eq!(r.tick(), [Event::NotNow { player: 2 }], "the leader has nobody ahead");
        r.press(0, Item::Comet);
        let ev = r.run(COMET_LIFE_TICKS);
        assert_eq!(ev, [Event::Used { player: 0, item: Item::Comet }, Event::Hit { player: 2, by: 0, item: Item::Comet }]);
    }

    /// Flat ground at y = 9.3 and walls across at z = 20 and z = -20; in the wall ahead may be a portal, which leads out
    /// of the wall behind, 100 m to the side.
    #[derive(Debug)]
    struct Hall(bool);

    impl Walls for Hall {
        fn face(&self, a: V3, b: V3) -> Option<(f32, V3)> {
            let plane = |axis: usize, at: f32| {
                let (x, y) = (a[axis] - at, b[axis] - at);
                let mut n = [0.0; 3];
                n[axis] = if x > 0.0 { 1.0 } else { -1.0 };
                (x * y < 0.0).then(|| (x / (x - y), n))
            };
            [plane(1, 9.3), plane(2, 20.0), plane(2, -20.0)].into_iter().flatten().min_by(|p, q| p.0.total_cmp(&q.0))
        }

        fn portals(&self) -> Vec<[Gate; 2]> {
            let gate = |x, z, n| Gate::new([x, 11.0, z], [0.0, 0.0, n], [0.0, 1.0, 0.0]).unwrap();
            if self.0 { vec![[gate(0.0, 20.0, -1.0), gate(100.0, -20.0, 1.0)]] } else { Vec::new() }
        }
    }

    #[test]
    fn a_dart_bounces_between_walls_and_then_ends() {
        let mut r = Road::new(&[(0.0, 0.0, 0.0)]);
        r.game.walls = Some(Arc::new(Hall(false)));
        r.press(0, Item::Dart);
        r.tick();
        let mut turns = 0;
        for _ in 0..DART_LIFE_TICKS + 10 {
            r.cars[0].motion.position = [50.0, 10.0, 0.0];
            let was = r.game.darts.first().map(|d| d.velocity[2]);
            r.tick();
            let Some(d) = r.game.darts.first() else { break };
            assert!((-20.0..=20.0).contains(&d.at[2]) && (d.at[1] - 10.0).abs() < 0.1, "{d:?}");
            turns += u32::from(was != Some(d.velocity[2]));
        }
        assert_eq!((turns, r.game.darts.len()), (DART_BOUNCES, 0));
    }

    #[test]
    fn a_dart_flies_through_a_portal() {
        let mut r = Road::new(&[(0.0, 0.0, 0.0), (100.0, 0.0, 0.0)]);
        r.game.walls = Some(Arc::new(Hall(true)));
        r.press(0, Item::Dart);
        let ev = r.run(100);
        assert!(ev.contains(&Event::Hit { player: 1, by: 0, item: Item::Dart }), "{ev:?}");
    }

    #[test]
    fn a_dart_hits_the_car_ahead_and_not_its_owner() {
        let mut r = Road::new(&[(0.0, 0.0, 60.0), (0.5, 40.0, 60.0)]);
        r.press(0, Item::Dart);
        let ev = r.run(DART_LIFE_TICKS);
        assert_eq!(ev, [Event::Used { player: 0, item: Item::Dart }, Event::Hit { player: 1, by: 0, item: Item::Dart }]);
        let mut r = Road::new(&[(0.0, 0.0, 60.0), (9.0, 40.0, 60.0)]);
        r.press(0, Item::Dart);
        assert_eq!(r.run(DART_LIFE_TICKS).len(), 1);
        assert!(r.game.darts.is_empty(), "without walls it ends by itself");
    }

    #[test]
    fn a_blind_flight_can_only_be_shortened_and_only_for_its_owner() {
        let mut r = Road::new(&[(0.0, 0.0, 0.0), (50.0, 0.0, 0.0)]);
        r.press(0, Item::Dart);
        r.run(5);
        let f = r.game.flights().next().unwrap();
        assert!(f.owner == 0 && math::length(math::sub(f.at, [0.0, 10.0, 0.0])) < 1e-2, "{f:?}");
        // The wall of the hall is 20 m away.
        let ticks = first_wall(&Hall(false), &f).unwrap();
        assert!((20.0 / f.velocity[2] / TICK_S - ticks as f32).abs() < 1.5, "{ticks}");
        r.game.shorten(1, f.id, 0);
        r.game.shorten(0, f.id, 10_000);
        assert_eq!(r.game.darts[0].most, DART_BLIND_TICKS);
        r.game.shorten(0, f.id, ticks);
        r.run(ticks - 5);
        assert_eq!(r.game.darts.len(), 1);
        r.run(1);
        assert!(r.game.darts.is_empty());
        r.game.walls = Some(Arc::new(Hall(false)));
        r.press(0, Item::Dart);
        r.run(2);
        assert_eq!((r.game.darts.len(), r.game.flights().count()), (1, 0));
    }

    #[test]
    fn the_road_does_not_end_a_flight() {
        // Falls through the floor of the hall at 9.3 m and then meets the wall.
        let f = Flight { id: 1, owner: 0, at: [0.0, 10.0, 0.0], velocity: [0.0, -10.0, 60.0] };
        let ticks = first_wall(&Hall(false), &f).unwrap();
        assert!((ticks as i32 - 33).abs() <= 1, "{ticks}");
        assert_eq!(first_wall(&Hall(false), &Flight { velocity: [0.0, 0.0, 10.0], ..f }), None, "too slow to get there");
    }
}
