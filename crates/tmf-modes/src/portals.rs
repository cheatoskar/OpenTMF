//! The `portal` lines of a track (`objects::Course::portals`): fixed gates a builder placed, always two of a number.
//!
//! ```text
//! portal 1 528 12 200 0 0 -1 0 1 0     # number, x y z, direction off the surface, up on the surface
//! portal 1 640 12 80 1 0 0 0 1 0
//! portal on StadiumCircuit             # players place theirs only on surfaces of these materials (`surfaces`)
//! portal on everywhere                 # what the author chose, a word that is no material (`Places`); without one the
//!                                      # surfaces that are named are the only ones, and if there are none, all of them
//! portal look quiet                    # how these surfaces look (`Look`), without the line `panel`
//! portal area 528 9 200 0 32 1 8 dark  # and on every surface inside this box, whatever it is made of: middle of its
//!                                      # foot, heading, width, depth, height, look
//! ```
//! The point is the middle of the opening on the surface it hangs on or lies in. The two gates of a number lead to each
//! other. The text may come from anywhere: every number is checked and nothing here panics.
//!
//! [`Board`] holds the gates the players place during a race, on the server and on every client: two for each player.
//! All cars may use all of them, and shots go through them ([`SHOT_WAYS`]). A [`Change`] is what travels.

use crate::math::{self, V3};
use crate::objects::{Course, MAX_PORTALS, Spot};
use crate::options::PortalOptions;

pub const MAX_NUMBER: u16 = 999;
const MAX_COORDINATE: f32 = 100_000.0;
/// Half width and half height of the opening, an upright oval. Six metres fit on a wall one block high.
pub const HALF: [f32; 2] = [2.2, 3.0];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gate {
    pub center: V3,
    /// Off the surface; length 1.
    pub normal: V3,
    /// Along the surface, across `normal`; length 1.
    pub up: V3,
}

impl Gate {
    /// `normal` and `up` of any length; `up` only has to point away from `normal`.
    pub fn new(center: V3, normal: V3, up: V3) -> Result<Gate, String> {
        if !center.iter().all(|v| v.is_finite() && v.abs() <= MAX_COORDINATE) {
            return Err(format!("portal: position beyond {MAX_COORDINATE} m"));
        }
        let normal = unit(normal).ok_or("portal: the direction has no length")?;
        let up = unit(up).ok_or("portal: up has no length")?;
        let up = math::sub(up, math::scale(normal, math::dot(up, normal)));
        // Less than about 3 degrees apart: the rest is mostly rounding.
        let up = Some(up).filter(|u| math::length(*u) > 0.05).and_then(unit).ok_or("portal: up points along the direction")?;
        Ok(Gate { center: center.map(no_dust), normal, up })
    }
}

/// The most [`PortalOptions::distance`] can say (m).
pub const MAX_DISTANCE: u16 = 1000;
/// Room for the camera behind the car and for the way the car went since the request was sent.
const REACH_SLACK: f32 = 40.0;
/// Through so many portals a shot goes at most, as many as one sees behind each other.
pub const SHOT_WAYS: usize = 2;
pub const MAX_OWNERS: usize = 32;
/// Gates a player may place: at once, and per second in the long run.
const BURST: f32 = 6.0;
const PER_SECOND: f32 = 3.0;

impl Gate {
    pub fn right(&self) -> V3 {
        let ([ax, ay, az], [bx, by, bz]) = (self.up, self.normal);
        [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]
    }

    /// Both lie on the same surface and their openings meet.
    pub fn overlaps(&self, o: &Gate) -> bool {
        let d = math::sub(o.center, self.center);
        if math::dot(self.normal, o.normal) <= 0.5 || math::dot(d, self.normal).abs() >= 1.0 {
            return false;
        }
        let half = |g: &Gate, axis: V3| HALF[0] * math::dot(g.right(), axis).abs() + HALF[1] * math::dot(g.up, axis).abs();
        [self.right(), self.up, o.right(), o.up].into_iter().all(|a| math::dot(d, a).abs() < half(self, a) + half(o, a))
    }
}

/// What stands in a slot of a player from now on; `None`: nothing. The same type asks the server, tells everybody,
/// brings a late joiner up to date and takes back what was refused.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Change {
    /// Filled in by the server from the connection; a client's own value is not believed.
    pub owner: u8,
    /// 0 or 1.
    pub slot: u8,
    /// Counted by the owner, larger with every request, also across restarts. An answer repeats it.
    pub tick: u32,
    pub gate: Option<Gate>,
}

impl Change {
    pub const BYTES: usize = 43;

    pub fn to_bytes(&self) -> [u8; Self::BYTES] {
        let mut b = [0; Self::BYTES];
        (b[0], b[1], b[6]) = (self.owner, self.slot, u8::from(self.gate.is_some()));
        b[2..6].copy_from_slice(&self.tick.to_le_bytes());
        if let Some(g) = self.gate {
            for (to, v) in b[7..].chunks_exact_mut(4).zip([g.center, g.normal, g.up].concat()) {
                to.copy_from_slice(&v.to_le_bytes());
            }
        }
        b
    }

    /// `None` for anything that is no valid change.
    pub fn from_bytes(b: &[u8]) -> Option<Change> {
        let b: &[u8; Self::BYTES] = b.try_into().ok()?;
        let [owner, slot, t0, t1, t2, t3, there, ..] = *b;
        if usize::from(owner) >= MAX_OWNERS || slot > 1 || there > 1 {
            return None;
        }
        let v: [f32; 9] = std::array::from_fn(|i| f32::from_le_bytes([b[7 + 4 * i], b[8 + 4 * i], b[9 + 4 * i], b[10 + 4 * i]]));
        let gate = match there {
            0 => None,
            _ => Some(Gate::new([v[0], v[1], v[2]], [v[3], v[4], v[5]], [v[6], v[7], v[8]]).ok()?),
        };
        Some(Change { owner, slot, tick: u32::from_le_bytes([t0, t1, t2, t3]), gate })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// No such player or slot, no gate, or numbers that make none.
    Broken,
    /// The track has gates of its own; its builder decides where the ways go.
    Fixed,
    /// Older than what the player placed already.
    Old,
    /// The player's race has not begun.
    NotStarted,
    TooFast,
    TooFar,
    /// No surface there.
    Surface,
    /// It would lie on another gate, whoever owns that one. Everything stays as it was.
    Taken,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Answer {
    /// For everybody, the owner included.
    All(Change),
    /// For the owner only: what stands in the slot instead.
    Owner(Change, Refused),
}

#[derive(Clone, Debug, PartialEq)]
struct Owner {
    slots: [Option<(Gate, u32)>; 2],
    /// Tick of the newest request.
    newest: Option<u32>,
    /// Gates that may be placed right now, as of `at_ms`.
    left: f32,
    at_ms: u64,
    /// Waits for the start signal.
    held: bool,
}

impl Default for Owner {
    fn default() -> Self {
        Owner { slots: [None; 2], newest: None, left: BURST, at_ms: 0, held: false }
    }
}

/// All gates of a race. The server's word counts; a client keeps a copy, puts its own gate there at once with
/// [`Board::ask`] and lets every [`Change`] it receives overrule it with [`Board::apply`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Board {
    fixed: Vec<[Gate; 2]>,
    owners: Vec<Owner>,
    options: PortalOptions,
}

impl Board {
    /// `fixed`: the track's own pairs. With any of them the players place none.
    pub fn new(fixed: Vec<[Gate; 2]>) -> Board {
        Board { fixed, ..Board::default() }
    }

    pub fn with_options(mut self, o: &PortalOptions) -> Board {
        self.options = o.clone();
        self
    }

    /// Without anything the players placed, for the next race.
    pub fn clear(&mut self) {
        self.owners.iter_mut().for_each(|o| *o = Owner { held: o.held, ..Owner::default() });
    }

    /// The player starts anew: the own gates are gone, and none can be placed before [`Board::go`]. The changes are for
    /// the others. Requests from before stay old.
    pub fn restart(&mut self, owner: u8) -> Vec<Change> {
        let gone = self.gone(owner);
        self.hold(owner);
        if let Some(o) = self.owners.get_mut(usize::from(owner)) {
            o.slots = [None; 2];
        }
        gone
    }

    /// The player waits for the start signal.
    pub fn hold(&mut self, owner: u8) {
        if usize::from(owner) < MAX_OWNERS {
            self.owner(owner).held = true;
        }
    }

    /// The start signal of a player.
    pub fn go(&mut self, owner: u8) {
        if let Some(o) = self.owners.get_mut(usize::from(owner)) {
            o.held = false;
        }
    }

    /// The player's race has not begun: nothing can be placed.
    pub fn held(&self, owner: u8) -> bool {
        self.owners.get(usize::from(owner)).is_some_and(|o| o.held)
    }

    pub fn fixed(&self) -> &[[Gate; 2]] {
        &self.fixed
    }

    /// The gates of the players who have any.
    pub fn placed(&self) -> impl Iterator<Item = (u8, [Option<Gate>; 2])> {
        let all = self.owners.iter().enumerate().map(|(i, o)| (i as u8, o.slots.map(|s| s.map(|(g, _)| g))));
        all.filter(|(_, s)| s.iter().any(Option::is_some))
    }

    pub fn gates(&self) -> impl Iterator<Item = Gate> {
        self.placed().flat_map(|(_, s)| s).flatten().chain(self.fixed.iter().flatten().copied())
    }

    /// All pairs, whoever owns them.
    pub fn pairs(&self) -> impl Iterator<Item = [Gate; 2]> {
        self.pairs_of(None)
    }

    /// Pairs the car of player `driver` goes through.
    pub fn pairs_for(&self, driver: u8) -> impl Iterator<Item = [Gate; 2]> {
        self.pairs_of(self.options.own_only.then_some(driver))
    }

    fn pairs_of(&self, only: Option<u8>) -> impl Iterator<Item = [Gate; 2]> {
        let placed = self.placed().filter(move |(o, _)| only.is_none_or(|d| d == *o));
        placed.filter_map(|(_, [a, b])| Some([a?, b?])).chain(self.fixed.iter().copied())
    }

    /// Everything that stands, for a player who joins now.
    pub fn changes(&self) -> impl Iterator<Item = Change> {
        self.owners.iter().enumerate().flat_map(|(i, o)| {
            o.slots.iter().enumerate().filter_map(move |(k, s)| s.map(|(g, tick)| Change { owner: i as u8, slot: k as u8, tick, gate: Some(g) }))
        })
    }

    /// `g` would lie on a gate other than the one it replaces.
    pub fn taken(&self, owner: u8, slot: u8, g: &Gate) -> bool {
        self.changes().filter(|x| (x.owner, x.slot) != (owner, slot)).filter_map(|x| x.gate).any(|x| x.overlaps(g))
    }

    fn check(&mut self, c: &Change, car: V3, now_ms: u64, on_surface: impl FnOnce(&Gate) -> bool) -> Result<Gate, Refused> {
        if usize::from(c.owner) >= MAX_OWNERS || c.slot > 1 {
            return Err(Refused::Broken);
        }
        let g = c.gate.and_then(|g| Gate::new(g.center, g.normal, g.up).ok()).ok_or(Refused::Broken)?;
        if !self.fixed.is_empty() {
            return Err(Refused::Fixed);
        }
        let o = self.owner(c.owner);
        if o.held {
            return Err(Refused::NotStarted);
        }
        if o.newest.is_some_and(|n| c.tick <= n) {
            return Err(Refused::Old);
        }
        o.newest = Some(c.tick);
        o.left = (o.left + now_ms.saturating_sub(o.at_ms) as f32 / 1000.0 * PER_SECOND).min(BURST);
        o.at_ms = now_ms.max(o.at_ms);
        if o.left < 1.0 {
            return Err(Refused::TooFast);
        }
        o.left -= 1.0;
        // Written so that a position that is no number is too far.
        if !self.reaches(c.owner, (car, None), g.center, self.options.reach() + REACH_SLACK, SHOT_WAYS) {
            return Err(Refused::TooFar);
        }
        if self.taken(c.owner, c.slot, &g) {
            return Err(Refused::Taken);
        }
        if on_surface(&g) { Ok(g) } else { Err(Refused::Surface) }
    }

    /// Whether a shot of `owner` gets from `from` to `to` on a way of `left` metres, `ways` portals at most in between. They
    /// stand as they did before the shot. Where in an opening it goes through is not known, so it counts as the nearest place.
    /// `out`: the way `from` faces if it is a portal.
    fn reaches(&self, owner: u8, (from, out): (V3, Option<V3>), to: V3, left: f32, ways: usize) -> bool {
        // Nothing behind a way out can be hit from there; a gate beside it may have its middle a little behind.
        let ahead = |p: V3| out.is_none_or(|n| math::dot(math::sub(p, from), n) > -HALF[1]);
        if ahead(to) && math::distance(from, to) <= left {
            return true;
        }
        ways > 0 && self.pairs_for(owner).flat_map(|[a, b]| [(a, b), (b, a)]).any(|(a, b)| {
            let left = left - math::distance(from, a.center) + 2.0 * HALF[1];
            left > 0.0 && ahead(a.center) && self.reaches(owner, (b.center, Some(b.normal)), to, left, ways - 1)
        })
    }

    /// A player wants to place a gate; it takes the place of the older one in the same slot. `car`: where the player's car
    /// is. `on_surface`: whether there is a wall, road or ceiling of the gate's size; who does not have the track's
    /// geometry says yes, and the clients check again before they show a stranger's gate.
    pub fn ask(&mut self, c: &Change, car: V3, now_ms: u64, on_surface: impl FnOnce(&Gate) -> bool) -> Answer {
        match self.check(c, car, now_ms, on_surface) {
            Ok(g) => {
                self.owner(c.owner).slots[usize::from(c.slot)] = Some((g, c.tick));
                Answer::All(Change { gate: Some(g), ..*c })
            }
            Err(why) => {
                let stands = self.owners.get(usize::from(c.owner)).and_then(|o| *o.slots.get(usize::from(c.slot))?);
                Answer::Owner(Change { gate: stands.map(|(g, _)| g), ..*c }, why)
            }
        }
    }

    /// What the server said. `me`: this client's player; an answer to an older request of theirs changes nothing, the
    /// answer to the newest one is on its way.
    pub fn apply(&mut self, c: &Change, me: Option<u8>) {
        if usize::from(c.owner) >= MAX_OWNERS || c.slot > 1 {
            return;
        }
        let o = self.owner(c.owner);
        let slot = usize::from(c.slot);
        if me == Some(c.owner) && o.slots[slot].is_some_and(|(_, tick)| c.tick < tick) {
            return;
        }
        o.newest = o.newest.max(Some(c.tick));
        o.slots[slot] = c.gate.map(|g| (g, c.tick));
    }

    fn gone(&self, owner: u8) -> Vec<Change> {
        self.changes().filter(|c| c.owner == owner).map(|c| Change { gate: None, ..c }).collect()
    }

    /// A player is gone and so are their gates. The changes are for the others.
    pub fn leave(&mut self, owner: u8) -> Vec<Change> {
        let gone = self.gone(owner);
        if let Some(o) = self.owners.get_mut(usize::from(owner)) {
            *o = Owner::default();
        }
        gone
    }

    /// `owner` is below [`MAX_OWNERS`].
    fn owner(&mut self, owner: u8) -> &mut Owner {
        let i = usize::from(owner);
        if self.owners.len() <= i {
            self.owners.resize_with(i + 1, Owner::default);
        }
        &mut self.owners[i]
    }
}

/// For the car states that travel: two bits that change with every way through a gate. Two states with different marks
/// must not be blended, however close they are; as it counts, a lost state does not hide a jump. `jumps`: how often the
/// car went through since the race was loaded.
pub fn jump_mark(jumps: u64) -> u8 {
    (jumps % 4) as u8
}

fn unit(v: V3) -> Option<V3> {
    let n = math::length(v);
    (n.is_finite() && n > 1e-3).then(|| math::scale(v, 1.0 / n).map(no_dust))
}

/// Rust writes 1e-20 with all its zeros; such values would make a line too long.
fn no_dust(v: f32) -> f32 {
    if v.abs() < 1e-6 { 0.0 } else { v }
}

fn parse_line(line: &str) -> Result<(u16, Gate), String> {
    let mut words = line.split_whitespace();
    if words.next() != Some("portal") {
        return Err("not a portal line".into());
    }
    let number = words.next().and_then(|w| w.parse().ok()).filter(|n| *n <= MAX_NUMBER);
    let number = number.ok_or_else(|| format!("portal: the first value is a number up to {MAX_NUMBER}"))?;
    let mut v = [0.0f32; 9];
    for x in &mut v {
        *x = words.next().and_then(|w| w.parse().ok()).ok_or("portal: nine values follow the number")?;
    }
    if words.next().is_some() {
        return Err("portal: too many values".into());
    }
    let [x, y, z, nx, ny, nz, ux, uy, uz] = v;
    Ok((number, Gate::new([x, y, z], [nx, ny, nz], [ux, uy, uz])?))
}

/// The words behind `portal <word>`.
fn after<'a>(line: &'a str, word: &str) -> Option<impl Iterator<Item = &'a str>> {
    let mut words = line.split_whitespace();
    (words.next() == Some("portal") && words.next() == Some(word)).then_some(words)
}

/// Whether the line is about surfaces for the portals of players and no gate of the track.
pub fn is_surface(line: &str) -> bool {
    ["on", "look", "area"].iter().any(|w| after(line, w).is_some())
}

/// How a surface that takes portals looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Look {
    /// Pale plates.
    #[default]
    Panel,
    /// The block as it is, with a thin oval on it.
    Quiet,
    /// Dark plates with a bright oval.
    Dark,
}

impl Look {
    pub const ALL: [Look; 3] = [Look::Panel, Look::Quiet, Look::Dark];

    pub fn word(self) -> &'static str {
        match self {
            Look::Panel => "panel",
            Look::Quiet => "quiet",
            Look::Dark => "dark",
        }
    }

    fn read(word: &str) -> Result<Look, String> {
        Look::ALL.into_iter().find(|l| l.word() == word).ok_or_else(|| "portal: the look is panel, quiet or dark".into())
    }
}

/// Edge of a box, from a thin one around a single face up to a large hall (m).
pub const AREA_SIZES: std::ops::RangeInclusive<f32> = 0.5..=512.0;
/// A face on the border of its box belongs to it, also after rounding (m).
const AREA_EDGE: f32 = 0.1;

/// A box whose surfaces take portals.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    /// The middle of its foot.
    pub spot: Spot,
    /// Across the heading, along it, up.
    pub size: V3,
    pub look: Look,
}

impl Area {
    pub fn check(&self) -> Result<(), String> {
        let Spot { ground, heading } = self.spot;
        let placed = ground.iter().all(|v| v.is_finite() && v.abs() <= MAX_COORDINATE) && (0.0..360.0).contains(&heading);
        if !placed || !self.size.iter().all(|s| AREA_SIZES.contains(s)) {
            return Err(format!("portal area: a heading of 0 to 360, edges of {} to {} m", AREA_SIZES.start(), AREA_SIZES.end()));
        }
        Ok(())
    }

    pub fn holds(&self, p: V3) -> bool {
        let ([x, y, z], [width, depth, height]) = (self.spot.local(p), self.size);
        x.abs() <= width / 2.0 + AREA_EDGE && z.abs() <= depth / 2.0 + AREA_EDGE && (-AREA_EDGE..=height + AREA_EDGE).contains(&y)
    }

    /// Its line in the text of the track.
    pub fn line(&self) -> String {
        let (Spot { ground: [x, y, z], heading }, [width, depth, height]) = (self.spot, self.size);
        format!("portal area {x} {y} {z} {heading} {width} {depth} {height} {}", self.look.word())
    }

    /// `None`: another line.
    pub fn parse(line: &str) -> Option<Result<Area, String>> {
        let mut words = after(line, "area")?;
        let mut read = || {
            let mut v = [0.0f32; 7];
            for x in &mut v {
                *x = words.next().and_then(|w| w.parse().ok()).ok_or("portal area: seven values follow")?;
            }
            let look = words.next().map_or(Ok(Look::default()), Look::read)?;
            if words.next().is_some() {
                return Err("portal area: too many values".into());
            }
            let [x, y, z, heading, width, depth, height] = v;
            let area = Area { spot: Spot { ground: [x, y, z], heading }, size: [width, depth, height], look };
            area.check().map(|()| area)
        };
        Some(read())
    }
}

/// What the author of a track chose. Programs that do not know the words take them for materials that no track has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Places {
    /// Areas then only have their look.
    Everywhere,
    /// On chosen blocks (their areas) and materials.
    Blocks,
    /// Only in the areas.
    Surfaces,
}

impl Places {
    pub const ALL: [Places; 3] = [Places::Everywhere, Places::Blocks, Places::Surfaces];

    pub fn word(self) -> &'static str {
        match self {
            Places::Everywhere => "everywhere",
            Places::Blocks => "blocks",
            Places::Surfaces => "surfaces",
        }
    }

    pub fn read(word: &str) -> Option<Places> {
        Places::ALL.into_iter().find(|p| p.word().eq_ignore_ascii_case(word))
    }
}

/// Where players may place portals.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Surfaces {
    /// Names as in the game's data, without folder and ending, in lower case.
    pub materials: Vec<String>,
    /// Of the materials; an area has its own.
    pub look: Look,
    pub areas: Vec<Area>,
}

impl Surfaces {
    pub fn places(&self) -> Places {
        let chosen = self.materials.iter().rev().find_map(|m| Places::read(m));
        chosen.unwrap_or(match (self.materials.is_empty(), self.areas.is_empty()) {
            (true, true) => Places::Everywhere,
            (false, _) => Places::Blocks,
            (true, false) => Places::Surfaces,
        })
    }

    /// Every surface takes portals.
    pub fn everywhere(&self) -> bool {
        self.places() == Places::Everywhere
    }

    /// The look of the area at a point; where two lie over each other, the later one counts.
    pub fn area_at(&self, p: V3) -> Option<Look> {
        self.areas.iter().rev().find(|a| a.holds(p)).map(|a| a.look)
    }
}

/// What the `portal` lines say about surfaces. Lines that cannot be read are left out; [`parse`] names them.
pub fn surfaces<S: AsRef<str>>(lines: &[S]) -> Surfaces {
    let lines = || lines.iter().map(AsRef::as_ref);
    Surfaces {
        materials: lines().filter_map(|l| after(l, "on")).flatten().map(str::to_ascii_lowercase).collect(),
        look: lines().filter_map(|l| after(l, "look")?.next()).filter_map(|w| Look::read(w).ok()).last().unwrap_or_default(),
        areas: lines().filter_map(Area::parse).filter_map(Result::ok).collect(),
    }
}

/// The pairs in the order of their first lines; every number must be there exactly twice.
pub fn parse<S: AsRef<str>>(lines: &[S]) -> Result<Vec<[Gate; 2]>, String> {
    let gates = || lines.iter().map(AsRef::as_ref).filter(|l| !is_surface(l));
    if gates().count() > MAX_PORTALS {
        return Err(format!("more than {MAX_PORTALS} times portal"));
    }
    for l in lines.iter().map(AsRef::as_ref) {
        Area::parse(l).transpose()?;
        after(l, "look").map(|mut w| Look::read(w.next().unwrap_or_default())).transpose()?;
    }
    let mut found: Vec<(u16, Gate, Option<Gate>)> = Vec::new();
    for l in gates() {
        let (n, gate) = parse_line(l)?;
        match found.iter_mut().find(|(m, ..)| *m == n) {
            None => found.push((n, gate, None)),
            Some((_, _, second @ None)) => *second = Some(gate),
            Some(_) => return Err(format!("portal: number {n} is there more than twice")),
        }
    }
    found.into_iter().map(|(n, a, b)| b.map(|b| [a, b]).ok_or_else(|| format!("portal: number {n} has no partner"))).collect()
}

/// Puts `pairs` into the track in place of its gates, numbered from 1. On an error the track stays as it was.
pub fn store(course: &mut Course, pairs: &[[Gate; 2]]) -> Result<(), String> {
    let mut out = course.clone();
    out.clear_portals();
    for line in course.portals().iter().filter(|l| is_surface(l)) {
        out.add_portal(line)?;
    }
    for (i, pair) in pairs.iter().enumerate() {
        for g in pair {
            let Gate { center: [x, y, z], normal: [nx, ny, nz], up: [ux, uy, uz] } = Gate::new(g.center, g.normal, g.up)?;
            out.add_portal(&format!("portal {} {x} {y} {z} {nx} {ny} {nz} {ux} {uy} {uz}", i + 1))?;
        }
    }
    *course = out;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "portal 7 528 12 200 0 0 -2 0 1 0";
    const B: &str = "portal 7 640 12.5 80 1 0 0 0.5 1 0";

    #[test]
    fn two_lines_of_a_number_make_a_pair() {
        let c = "portal 2 0 0 0 0 1 0 0 0 1";
        let d = "portal 2 9 0 0 0 1 0 0 0 1";
        let pairs = parse(&[A, c, B, d]).unwrap();
        assert_eq!(pairs.len(), 2);
        let [a, b] = pairs[0];
        assert_eq!((a.center, a.normal, a.up), ([528.0, 12.0, 200.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]));
        assert_eq!((b.normal, b.up), ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]), "up lies in the surface");
        assert_eq!(pairs[1][1].center, [9.0, 0.0, 0.0]);
        assert_eq!(parse::<&str>(&[]), Ok(vec![]));
    }

    #[test]
    fn numbers_need_exactly_two_gates() {
        assert!(parse(&[A]).unwrap_err().contains("no partner"));
        assert!(parse(&[A, B, A]).unwrap_err().contains("more than twice"));
        assert!(parse(&vec![A; MAX_PORTALS + 1]).is_err());
    }

    #[test]
    fn bad_lines_are_errors() {
        for bad in [
            "", "portal", "portal x", "portal -1 0 0 0 0 1 0 0 0 1", "portal 1000 0 0 0 0 1 0 0 0 1", "portal 1 0 0 0 0 1 0 0 0",
            "portal 1 0 0 0 0 1 0 0 0 1 5", "portal 1 nan 0 0 0 1 0 0 0 1", "portal 1 0 1e9 0 0 1 0 0 0 1", "portal 1 0 0 0 0 0 0 0 0 1",
            "portal 1 0 0 0 inf 1 0 0 0 1", "portal 1 0 0 0 0 1e30 0 0 0 1", "portal 1 0 0 0 0 1 0 0 1 0", "portal 1 0 0 0 0 1 0 0 1 0.01", "gate 1 2 3",
        ] {
            assert!(parse(&[bad, bad]).is_err(), "{bad}");
        }
    }

    fn gate(x: f32, z: f32) -> Gate {
        Gate::new([x, 0.0, z], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]).unwrap()
    }

    fn want(owner: u8, slot: u8, tick: u32, g: Gate) -> Change {
        Change { owner, slot, tick, gate: Some(g) }
    }

    const CAR: V3 = [0.0; 3];

    #[test]
    fn everybody_has_a_pair_and_all_may_use_it() {
        let mut b = Board::default();
        let all = [want(0, 0, 1, gate(0.0, 0.0)), want(0, 1, 2, gate(20.0, 0.0)), want(5, 0, 1, gate(40.0, 0.0)), want(5, 1, 2, gate(60.0, 0.0))];
        for c in &all {
            assert_eq!(b.ask(c, CAR, 0, |_| true), Answer::All(*c));
        }
        assert_eq!((b.pairs().count(), b.gates().count()), (2, 4));
        let moved = want(0, 0, 3, gate(0.0, 30.0));
        assert_eq!(b.ask(&moved, CAR, 0, |_| true), Answer::All(moved));
        assert_eq!(b.changes().collect::<Vec<_>>(), [moved, all[1], all[2], all[3]], "only the own older one is gone");
        // A player who joins late has the same board.
        let mut late = Board::default();
        b.changes().for_each(|c| late.apply(&Change::from_bytes(&c.to_bytes()).unwrap(), None));
        assert!(late.gates().eq(b.gates()));
        assert_eq!(b.leave(5).iter().map(|c| (c.owner, c.slot, c.gate)).collect::<Vec<_>>(), [(5, 0, None), (5, 1, None)]);
        assert_eq!((b.pairs().count(), b.leave(5).len(), b.leave(200).len()), (1, 0, 0));
    }

    #[test]
    fn a_restart_takes_the_own_gates_and_none_comes_before_the_start() {
        let mut b = Board::new(Vec::new());
        assert!(!b.held(3) && b.restart(200).is_empty());
        for c in [want(3, 0, 4, gate(0.0, 0.0)), want(3, 1, 5, gate(20.0, 0.0)), want(1, 0, 9, gate(40.0, 0.0))] {
            assert_eq!(b.ask(&c, CAR, 0, |_| true), Answer::All(c));
        }
        let mut others = b.clone();
        let gone = b.restart(3);
        assert_eq!(gone.iter().map(|c| (c.owner, c.slot, c.gate)).collect::<Vec<_>>(), [(3, 0, None), (3, 1, None)]);
        gone.iter().for_each(|c| others.apply(c, None));
        assert_eq!(b.changes().map(|c| c.owner).collect::<Vec<_>>(), [1], "strangers keep theirs");
        assert!(others.gates().eq(b.gates()));
        let early = want(3, 0, 6, gate(0.0, 0.0));
        assert_eq!(b.ask(&early, CAR, 0, |_| true), Answer::Owner(Change { gate: None, ..early }, Refused::NotStarted));
        b.clear();
        assert!(b.held(3), "the next race waits as well");
        b.go(3);
        assert_eq!(b.ask(&early, CAR, 0, |_| true), Answer::All(early));
        // The owner has a newer one by the time the server's word of the restart arrives.
        b.apply(&gone[0], Some(3));
        assert_eq!(b.changes().next(), Some(early));
        b.restart(3);
        b.go(3);
        assert!(matches!(b.ask(&early, CAR, 0, |_| true), Answer::Owner(_, Refused::Old)), "a request from before the restart");
        // Those of the track are nobody's.
        let mut fixed = Board::new(vec![[gate(0.0, 0.0), gate(20.0, 0.0)]]);
        assert!(fixed.restart(0).is_empty() && fixed.pairs().count() == 1);
    }

    #[test]
    fn a_refused_gate_leaves_the_old_one() {
        let mut b = Board::default();
        let first = want(0, 0, 1, gate(0.0, 0.0));
        b.ask(&first, CAR, 0, |_| true);
        b.ask(&want(1, 0, 1, gate(20.0, 0.0)), CAR, 0, |_| true);
        let mut now = 0;
        let mut refused = |c: Change, car: V3, solid: bool| {
            now += 1000;
            match b.ask(&c, car, now, |_| solid) {
                Answer::Owner(stands, why) => (stands.gate, why),
                Answer::All(_) => panic!("{c:?} went through"),
            }
        };
        assert_eq!(refused(want(0, 0, 2, gate(21.0, 1.0)), CAR, true), (first.gate, Refused::Taken), "a stranger's gate");
        assert_eq!(refused(want(0, 1, 3, gate(1.0, 0.0)), CAR, true), (None, Refused::Taken), "the own other one");
        assert_eq!(refused(want(0, 0, 4, gate(9.0, 9.0)), CAR, false).1, Refused::Surface);
        assert_eq!(refused(want(0, 0, 5, gate(9.0, 9.0)), [f32::NAN; 3], true).1, Refused::TooFar);
        assert_eq!(refused(want(0, 0, 5, gate(9.0, 9.0)), CAR, true).1, Refused::Old);
        assert_eq!(refused(want(200, 0, 9, gate(9.0, 9.0)), CAR, true).1, Refused::Broken);
        assert_eq!(refused(want(0, 2, 9, gate(9.0, 9.0)), CAR, true).1, Refused::Broken);
        assert_eq!(refused(Change { gate: None, ..first }, CAR, true).1, Refused::Broken);
        let near = want(0, 0, 7, gate(0.5, 0.5));
        assert_eq!(b.ask(&near, CAR, 20_000, |_| true), Answer::All(near), "on top of the one it replaces");
        let mut own = Board::new(vec![[gate(0.0, 0.0), gate(20.0, 0.0)]]);
        assert!(matches!(own.ask(&want(0, 0, 1, gate(50.0, 0.0)), CAR, 0, |_| true), Answer::Owner(_, Refused::Fixed)));
        assert_eq!((own.pairs().count(), own.gates().count()), (1, 2));
    }

    #[test]
    fn the_options_say_how_far_and_for_whom() {
        let at = |distance: u16, z: f32| {
            let mut b = Board::default().with_options(&PortalOptions { distance, ..Default::default() });
            matches!(b.ask(&want(0, 0, 1, gate(0.0, z)), CAR, 0, |_| true), Answer::All(_))
        };
        assert_eq!([at(50, 80.0), at(50, 100.0), at(100, 100.0), at(100, 200.0), at(300, 200.0), at(0, 9000.0)], [true, false, true, false, true, true]);
        for (own_only, seen) in [(false, [3, 3, 3]), (true, [2, 2, 1])] {
            let mut b = Board::new(vec![[gate(900.0, 0.0), gate(950.0, 0.0)]]).with_options(&PortalOptions { own_only, ..Default::default() });
            for (owner, slot) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                b.apply(&want(owner, slot, 1, gate(f32::from(owner) * 200.0 + f32::from(slot) * 20.0, 0.0)), None);
            }
            assert_eq!([0, 1, 2].map(|d| b.pairs_for(d).count()), seen, "the track's own pair is for everybody");
            assert_eq!(b.pairs().count(), 3);
            b.clear();
            assert_eq!((b.pairs().count(), b.pairs_for(0).count()), (1, 1));
        }
    }

    #[test]
    fn a_shot_through_a_portal_goes_as_far_as_any_other() {
        // A pair of the first player: from beside the car to 1000 m away, where it looks along +Z.
        let far = Gate::new([1000.0, 3.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]).unwrap();
        let ask = |own_only: bool, owner: u8, pair: usize, at: V3| {
            let mut b = Board::default().with_options(&PortalOptions { distance: 50, own_only });
            for c in [want(0, 0, 1, gate(20.0, 0.0)), want(0, 1, 2, far)].iter().take(pair) {
                b.apply(c, None);
            }
            match b.ask(&Change { owner, slot: 0, tick: 9, gate: Some(Gate { center: at, ..gate(0.0, 0.0) }) }, CAR, 0, |_| true) {
                Answer::All(_) => None,
                Answer::Owner(_, why) => Some(why),
            }
        };
        assert_eq!(ask(false, 1, 2, [1000.0, 0.0, 40.0]), None, "through the pair of the other player");
        assert_eq!(ask(false, 0, 2, [1000.0, 0.0, 40.0]), None, "through the portal it takes the place of");
        assert_eq!(ask(false, 1, 2, [1000.0, 0.0, 90.0]), Some(Refused::TooFar), "the way before the portal counts");
        assert_eq!(ask(false, 1, 2, [1000.0, 0.0, -20.0]), Some(Refused::TooFar), "behind the way out");
        assert_eq!(ask(false, 1, 1, [1000.0, 0.0, 40.0]), Some(Refused::TooFar), "a portal without a partner leads nowhere");
        assert_eq!(ask(true, 1, 2, [1000.0, 0.0, 40.0]), Some(Refused::TooFar), "everybody uses only the own ones");
    }

    #[test]
    fn nobody_floods_the_others() {
        let mut b = Board::default();
        let mut through = |from: u32, now: u64| (from..from + 20).filter(|t| matches!(b.ask(&want(0, 0, *t, gate(*t as f32, 0.0)), CAR, now, |_| true), Answer::All(_))).count();
        assert_eq!(through(1, 0), BURST as usize);
        assert_eq!(through(30, 1000), PER_SECOND as usize);
        assert_eq!(through(60, 500), 0, "a clock that goes back gives nothing");
    }

    #[test]
    fn a_client_corrects_only_what_the_server_has_seen() {
        let mut mine = Board::default();
        let (a, b, other) = (want(3, 0, 1, gate(0.0, 0.0)), want(3, 0, 2, gate(20.0, 0.0)), want(3, 1, 3, gate(40.0, 0.0)));
        for c in [&a, &b, &other] {
            mine.ask(c, CAR, 0, |_| true);
        }
        mine.apply(&Change { gate: None, ..a }, Some(3));
        assert_eq!(mine.changes().next(), Some(b), "the first was refused, the second is still open");
        mine.apply(&Change { gate: None, ..b }, Some(3));
        assert_eq!(mine.changes().collect::<Vec<_>>(), [other], "a newer request for the other slot does not matter");
        mine.apply(&want(4, 1, 1, gate(5.0, 0.0)), Some(3));
        mine.apply(&want(99, 1, 1, gate(5.0, 0.0)), Some(3));
        assert_eq!(mine.changes().count(), 2);
    }

    #[test]
    fn bytes_that_are_no_change_are_refused() {
        let c = want(7, 1, 0x0102_0304, parse(&[A, B]).unwrap()[0][1]);
        let good = c.to_bytes();
        let back = Change::from_bytes(&good).unwrap();
        assert_eq!((back.owner, back.slot, back.tick, back.gate.unwrap().center), (7, 1, 0x0102_0304, c.gate.unwrap().center));
        let none = Change { gate: None, ..c };
        assert_eq!(Change::from_bytes(&none.to_bytes()), Some(none));
        let with = |at: usize, v: &[u8]| {
            let mut b = good;
            b[at..at + v.len()].copy_from_slice(v);
            Change::from_bytes(&b)
        };
        assert_eq!(with(0, &[32]), None);
        assert_eq!(with(1, &[2]), None);
        assert_eq!(with(6, &[2]), None);
        for v in [f32::NAN, f32::INFINITY, 1e9] {
            assert_eq!(with(7, &v.to_le_bytes()), None);
        }
        assert_eq!(with(19, &[0; 12]), None, "a direction without length");
        assert_eq!(Change::from_bytes(&good[1..]), None);
        assert_eq!(Change::from_bytes(&[]), None);
    }

    #[test]
    fn openings_meet_or_not() {
        let a = gate(0.0, 0.0);
        let [w, h] = HALF;
        assert!(a.overlaps(&gate(2.0 * w - 0.1, 0.0)) && !a.overlaps(&gate(2.0 * w + 0.1, 0.0)));
        assert!(a.overlaps(&gate(0.0, 2.0 * h - 0.1)) && !a.overlaps(&gate(0.0, 2.0 * h + 0.1)));
        let turned = |x: f32| Gate::new([x, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]).unwrap();
        assert!(a.overlaps(&turned(w + h - 0.1)) && !a.overlaps(&turned(w + h + 0.1)));
        let other_side = Gate::new([1.0, 0.0, 1.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]).unwrap();
        assert!(!a.overlaps(&other_side));
        assert!(!a.overlaps(&Gate { center: [0.0, 1.5, 0.0], ..a }), "the floor above");
    }

    #[test]
    fn a_track_says_where_portals_go() {
        const AREA: &str = "portal area 0 0 0 0 32 32 8";
        let places = |lines: &[&str]| surfaces(lines).places();
        assert_eq!([places(&[]), places(&[A]), places(&["portal on StadiumCircuit", AREA]), places(&[AREA])], [Places::Everywhere, Places::Everywhere, Places::Blocks, Places::Surfaces], "without the word");
        for p in Places::ALL {
            let line = format!("portal on {}", p.word());
            assert_eq!((places(&[&line, AREA]), places(&[&line]), Places::read(p.word())), (p, p, Some(p)));
            assert_eq!(surfaces(&[&line, AREA]).everywhere(), p == Places::Everywhere);
            assert!(is_surface(&line) && parse(&[&line]).is_ok());
        }
    }

    #[test]
    fn a_track_names_the_surfaces_for_portals() {
        let lines = ["portal on StadiumCircuit Other", A, B, "portal on third"];
        assert_eq!(surfaces(&lines).materials, ["stadiumcircuit", "other", "third"]);
        assert_eq!(parse(&lines).unwrap(), parse(&[A, B]).unwrap());
        assert!(surfaces(&[A, "portal", "portal on", "portal look dark"]).everywhere());
        // New gates leave them alone.
        let mut c = Course::default();
        lines.iter().for_each(|l| c.add_portal(l).unwrap());
        store(&mut c, &[]).unwrap();
        assert_eq!(c.portals(), [lines[0], lines[3]]);
    }

    #[test]
    fn a_box_makes_surfaces_for_portals() {
        // A wall that looks along +X, 32 m wide and one block high.
        let wall = Area { spot: Spot { ground: [100.0, 9.0, 200.0], heading: 90.0 }, size: [32.0, 1.0, 8.0], look: Look::Dark };
        assert_eq!(wall.line(), "portal area 100 9 200 90 32 1 8 dark");
        assert!(wall.holds([100.5, 9.0, 216.0]) && wall.holds([99.5, 17.0, 184.0]));
        assert!(!wall.holds([102.0, 12.0, 200.0]) && !wall.holds([100.0, 12.0, 217.0]) && !wall.holds([100.0, 18.0, 200.0]));
        let (all, floor) = (wall.line(), "portal area 100 9 200 0 8 8 1");
        let lines = ["portal look quiet", all.as_str(), "portal on x", floor, A, B];
        let s = surfaces(&lines);
        assert_eq!((s.look, s.areas.len(), s.everywhere()), (Look::Quiet, 2, false));
        assert_eq!([[100.0, 9.5, 200.0], [100.0, 12.0, 200.0], [0.0; 3]].map(|p| s.area_at(p)), [Some(Look::Panel), Some(Look::Dark), None]);
        assert_eq!(parse(&lines).unwrap().len(), 1);
        for bad in ["portal area", "portal area 1 2 3 0 8 8", "portal area 1 2 3 0 8 8 0.1", "portal area 1 2 3 360 8 8 8", "portal area 1 NaN 3 0 8 8 8", "portal area 1 2 3 0 8 8 8 pink", "portal area 1 2 3 0 8 8 8 dark 1", "portal look", "portal look pink"] {
            assert!(parse(&[bad]).is_err() && surfaces(&[bad]).everywhere(), "{bad}");
        }
        let mut c = Course::default();
        lines.iter().for_each(|l| c.add_portal(l).unwrap());
        store(&mut c, &[]).unwrap();
        assert!(c.portals().iter().eq(&lines[..4]));
        assert_eq!(surfaces(Course::parse(&c.to_string()).unwrap().portals()), s);
    }

    #[test]
    fn gates_survive_the_text_of_the_track() {
        let slanted = Gate::new([-5.25, 9.0, 1e4], [1.0, 2.0, 3.0], [0.0, 1.0, 0.0]).unwrap();
        let pairs = [parse(&[A, B]).unwrap()[0], [slanted, Gate { center: [0.1, 0.2, 0.3], ..slanted }]];
        let mut c = Course::default();
        store(&mut c, &pairs).unwrap();
        store(&mut c, &pairs).unwrap();
        assert!(c.needs("portal") && c.portals().len() == 4);
        let back = parse(Course::parse(&c.to_string()).unwrap().portals()).unwrap();
        for (x, y) in pairs.iter().flatten().zip(back.iter().flatten()) {
            assert_eq!(x.center, y.center);
            assert!(math::distance(x.normal, y.normal) < 1e-6 && math::distance(x.up, y.up) < 1e-6);
        }
        let dusty = Gate { center: [-99_999.99, 1e-30, 1.0 / 3.0], normal: [1e-30, -1.0, 1e-20], up: [1.0, 1e-25, 1.0 / 3.0] };
        store(&mut c, &[[dusty; 2]]).unwrap();
        let before = c.clone();
        assert!(store(&mut c, &vec![pairs[0]; MAX_PORTALS / 2 + 1]).is_err());
        assert_eq!(c, before);
    }
}
