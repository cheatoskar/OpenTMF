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
//! grid 524 9.5 139 0                   # x y z heading, the first line is the first place
//! items-allowed boost dart oil         # only these come out of the boxes (words of `items::Item::word`)
//! ```
//! Positions are ground points in metres in the world; heading in degrees, 0 = +Z, 90 = +X; width is across the heading,
//! depth along it. A plate or join switches its channel, a gate is open while its channel is on. A plate needs `cars`
//! cars at once (default 1), a join all of them. Lines that start with `portal` belong to the portals, which read them
//! themselves ([`Course::portals`]).
//!
//! The text may come from anywhere (tracks are shared), so every number is checked and nothing here panics. Files with
//! other lines of their own (`.track3d`) call [`Object::parse_line`] for each line.

use std::io::Read;
use std::path::{Path, PathBuf};

use crate::items::ItemSet;
use crate::math::{self, V3};

/// First line of the text, followed by [`VERSION`].
pub const HEADER: &str = "opentmf-mode";
pub const VERSION: u32 = 1;
/// Modes a track can ask for, by their `TMF_EXPERIMENT` names.
pub const MODES: [&str; 6] = ["collision", "coop", "firewater", "firstperson", "items", "portal"];
/// The same limit as `tmf_editor::mode_chunk::MAX_BYTES`.
pub const MAX_FILE_BYTES: u64 = 256 * 1024;
/// Per kind; gates are bits of a word.
pub const MAX_ITEM_BOXES: usize = 256;
pub const MAX_PLATES: usize = 64;
pub const MAX_GATES: usize = 64;
pub const MAX_JOINS: usize = 16;
pub const MAX_GRID: usize = 16;
pub const MAX_PORTALS: usize = 64;
const MAX_PORTAL_LINE: usize = 200;
/// Channels are 0 to 63.
pub const MAX_CHANNEL: u8 = 63;
/// Most cars a plate can ask for; with fewer in the race it asks for all of them.
pub const MAX_CARS: u8 = 16;
const MAX_COORDINATE: f32 = 100_000.0;
const SIZES: std::ops::RangeInclusive<f32> = 0.5..=200.0;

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

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Object {
    ItemBox { ground: V3 },
    Plate { spot: Spot, width: f32, depth: f32, channel: u8, press: Press, cars: u8 },
    Gate { spot: Spot, width: f32, height: f32, channel: u8 },
    Join { spot: Spot, width: f32, depth: f32, channel: u8 },
    Grid { spot: Spot },
}

impl Object {
    /// First word of the line.
    pub fn word(&self) -> &'static str {
        match self {
            Object::ItemBox { .. } => "itembox",
            Object::Plate { .. } => "plate",
            Object::Gate { .. } => "gate",
            Object::Join { .. } => "join",
            Object::Grid { .. } => "grid",
        }
    }

    fn limit(&self) -> usize {
        match self {
            Object::ItemBox { .. } => MAX_ITEM_BOXES,
            Object::Plate { .. } => MAX_PLATES,
            Object::Gate { .. } => MAX_GATES,
            Object::Join { .. } => MAX_JOINS,
            Object::Grid { .. } => MAX_GRID,
        }
    }

    /// `None`: the line does not start with the word of an object (also empty and comment lines).
    pub fn parse_line(line: &str) -> Option<Result<Object, String>> {
        let mut words = line.split('#').next().unwrap_or("").split_whitespace();
        let word = words.next()?;
        if !["itembox", "plate", "gate", "join", "grid"].contains(&word) {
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
            Object::Plate { width, depth, channel, cars, .. } => ([width, depth], channel, cars),
            Object::Gate { width, height, channel, .. } => ([width, height], channel, 1),
            Object::Join { width, depth, channel, .. } => ([width, depth], channel, 1),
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
            Object::Plate { spot, .. } | Object::Gate { spot, .. } | Object::Join { spot, .. } | Object::Grid { spot } => spot,
        }
    }

    /// The same object somewhere else (an item box has no heading).
    pub fn moved(mut self, to: Spot) -> Object {
        let to = Spot { heading: turn(to.heading), ..to };
        match &mut self {
            Object::ItemBox { ground } => *ground = to.ground,
            Object::Plate { spot, .. } | Object::Gate { spot, .. } | Object::Join { spot, .. } | Object::Grid { spot } => *spot = to,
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
    let width = number("width")?;
    let second = number(if word == "gate" { "height" } else { "depth" })?;
    let channel = next::<u8>(word, "channel", words)?;
    let o = match word {
        "gate" => Object::Gate { spot, width, height: second, channel },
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
            Object::Gate { width, height, channel, .. } => write!(f, " {width} {height} {channel}"),
            Object::Join { width, depth, channel, .. } => write!(f, " {width} {depth} {channel}"),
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

/// Everything a track says about the game modes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Course {
    /// Bits of [`MODES`] from the `needs` line.
    needs: u8,
    pub objects: Objects,
    portals: Vec<String>,
    items: ItemSet,
}

impl Course {
    pub fn parse(text: &str) -> Result<Course, String> {
        let mut lines = text.trim_start_matches('\u{feff}').lines().map(|l| l.split('#').next().unwrap_or("").trim()).enumerate();
        let mut first = lines.next().map_or("", |(_, l)| l).split_whitespace();
        if first.next() != Some(HEADER) {
            return Err(format!("the first line is not `{HEADER} {VERSION}`"));
        }
        match first.next().and_then(|v| v.parse::<u32>().ok()) {
            Some(VERSION) if first.next().is_none() => {}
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
            "coop" => self.objects.iter().any(|o| matches!(o, Object::Plate { .. } | Object::Gate { .. } | Object::Join { .. })),
            "portal" => !self.portals.is_empty(),
            _ => false,
        }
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
        &self.portals
    }

    /// A line of the portals; its first word is `portal`.
    pub fn add_portal(&mut self, line: &str) -> Result<(), String> {
        let line = line.trim();
        if line.split_whitespace().next() != Some("portal") || line.len() > MAX_PORTAL_LINE || line.contains(['\n', '\r', '#']) {
            return Err("not a portal line".into());
        }
        if self.portals.len() >= MAX_PORTALS {
            return Err(format!("more than {MAX_PORTALS} times portal"));
        }
        self.portals.push(line.into());
        Ok(())
    }

    pub fn clear_portals(&mut self) {
        self.portals.clear();
    }
}

fn short(word: &str) -> String {
    word.chars().take(20).collect()
}

impl std::fmt::Display for Course {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "{HEADER} {VERSION}")?;
        let modes: Vec<_> = self.modes().collect();
        if !modes.is_empty() {
            writeln!(f, "needs {}", modes.join(" "))?;
        }
        if self.items != ItemSet::ALL {
            writeln!(f, "{}", format!("items-allowed {}", self.items).trim_end())?;
        }
        write!(f, "{}", self.objects)?;
        self.portals.iter().try_for_each(|p| writeln!(f, "{p}"))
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
    fn every_kind_is_read_and_written_back() {
        let course = Course::parse(TEXT).unwrap();
        assert_eq!(Course::parse(&course.to_string()), Ok(Course { needs: 0b01_0011, ..course.clone() }), "the writer names every mode");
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

    #[test]
    fn other_versions_are_named() {
        assert!(Course::parse("opentmf-mode 2\nwhatever 1").unwrap_err().contains("newer version"));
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
    }

    #[test]
    fn bad_lines_are_errors_with_their_number() {
        for bad in [
            "itembox 1 2", "itembox 1 2 nan", "itembox 1 inf 3", "itembox 1 2 1e9", "itembox 1 2 3 4", "itembox a b c", "plate 1 2 3 0 8 4 1",
            "plate 1 2 3 0 8 4 1 press", "plate 1 2 3 0 8 4 64 hold", "plate 1 2 3 0 8 4 -1 hold", "plate 1 2 3 0 8 4 1 hold 0",
            "plate 1 2 3 0 0 4 1 hold", "gate 1 2 3 0 1e30 4 1", "gate 1 2 3 nan 8 4 1", "gate 1 2 3 0 8 4", "join 1 2 3 0 8 4 1 2",
            "grid 1 2 3", "tree 1 2 3", "Gate", "\u{0}",
        ] {
            let e = Course::parse(&format!("opentmf-mode 1\n{bad}")).expect_err(bad);
            assert!(e.starts_with("line 2: "), "{bad}: {e}");
        }
    }

    #[test]
    fn any_bytes_are_survived() {
        let mut x = 1u64;
        let words = ["plate", "gate", "itembox", "1", "-0", "hold", "1e38", "-1e-45", "#", "\n", " ", "\u{feff}", "é", "255", "NaN", "\r", "needs", "items", "portal"];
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
                assert_eq!((&again.objects, &again.portals), (&c.objects, &c.portals));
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
        let gate = Object::Gate { spot: Spot::default(), width: 8.0, height: 4.0, channel: 0 };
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
