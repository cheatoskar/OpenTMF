//! The settings file next to the model: one `key = value` per line, `#` starts a comment.
//!
//! ```text
//! name = My track
//! credit = Title by Author, CC BY 4.0, https://...   # who made the model
//! laps = 3
//! scale = 1.0                 # model units to metres
//! rotate = 0 90 0             # degrees about x, y, z, applied in that order
//! offset = 0 0 0              # metres, after scale and rotation
//! material asphalt* = asphalt # first matching rule wins; see `surface::Treatment::parse`
//! object Lawn = grass sink 0.05     # 5 cm lower, for ground in the same plane as the road
//! object Tree_* = scenery     # matches the node or mesh name
//! default = concrete          # materials without a rule; without this line their names are guessed
//! start = 100 5 20 90         # point on the ground, heading in degrees (0 = +Z, 90 = +X)
//! checkpoint = 300 5 20 90 16 8 2   # ground point in the middle, heading, width, height, depth (last three optional)
//! finish = 110 5 20 90
//! fall_below = -20            # below this height the car is put back
//! grid 98 5 20 90             # start places, objects and modes, see `tmf_modes::objects` and `tmf_modes::portals`
//! itembox 200 5 20
//! needs collision
//! ```
//! Positions are in metres in the finished track, not in model units.

use tmf_modes::items::ItemSet;
use tmf_modes::objects::{Course, Object, turn};

use crate::surface::{Treatment, matches};

pub const MAX_FILE_BYTES: u64 = 1 << 20;
const MAX_CHECKPOINTS: usize = 200;
pub(crate) const MAX_RULES: usize = 2000;
const MAX_LAPS: u32 = 100;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    pub ground: [f32; 3],
    /// 0 up to 360, as the objects have it.
    pub heading_deg: f32,
}

/// Box standing on the ground point, turned by the heading.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gate {
    pub place: Place,
    pub width: f32,
    pub height: f32,
    pub depth: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Material,
    Object,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub target: Target,
    pub pattern: String,
    pub treatment: Treatment,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub name: String,
    /// Author, licence and source of the model, for display.
    pub credit: Option<String>,
    pub laps: u32,
    pub scale: f32,
    pub rotate_deg: [f32; 3],
    pub offset: [f32; 3],
    pub rules: Vec<Rule>,
    pub default: Option<Treatment>,
    pub start: Place,
    pub checkpoints: Vec<Gate>,
    pub finish: Gate,
    /// Line, posts and banner at the finish; off for a model that has its own.
    pub banner: bool,
    pub fall_below: Option<f32>,
    /// Lines without `=`, in the words of `tmf_modes::objects`.
    pub modes: Course,
}

/// Settings of a track that may still lack its start and finish; then those in `settings` mean nothing.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    pub settings: Settings,
    pub start: Option<Place>,
    pub finish: Option<Gate>,
}

impl Draft {
    pub fn complete(mut self) -> Result<Settings, String> {
        self.settings.start = self.start.ok_or("`start` missing")?;
        self.settings.finish = self.finish.ok_or("`finish` missing")?;
        Ok(self.settings)
    }
}

impl From<Settings> for Draft {
    fn from(settings: Settings) -> Draft {
        Draft { start: Some(settings.start), finish: Some(settings.finish), settings }
    }
}

impl std::fmt::Display for Draft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.settings.write(f, self.start.as_ref(), self.finish.as_ref())
    }
}

/// Text that survives as the value of one line.
pub fn value_text(text: &str, most: usize) -> String {
    let plain = |c: char| if c.is_control() || c == '#' { ' ' } else { c };
    text.trim().chars().map(plain).take(most).collect::<String>().trim().into()
}

impl Settings {
    pub fn parse(text: &str) -> Result<Settings, String> {
        Settings::parse_draft(text)?.complete()
    }

    pub fn parse_draft(text: &str) -> Result<Draft, String> {
        let mut s = Settings {
            name: "3D track".into(),
            credit: None,
            laps: 1,
            scale: 1.0,
            rotate_deg: [0.0; 3],
            offset: [0.0; 3],
            rules: Vec::new(),
            default: None,
            start: Place::default(),
            checkpoints: Vec::new(),
            finish: Gate { place: Place::default(), width: 0.0, height: 0.0, depth: 0.0 },
            banner: true,
            fall_below: None,
            modes: Course::default(),
        };
        let (mut start, mut finish) = (None, None);
        for (i, raw) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let at = |e: String| format!("line {}: {e}", i + 1);
            if let Some(o) = Object::parse_line(line) {
                o.and_then(|o| s.modes.objects.add(o)).map_err(at)?;
                continue;
            }
            match line.split_whitespace().next() {
                Some("portal") => {
                    s.modes.add_portal(line).map_err(at)?;
                    continue;
                }
                Some(w @ "items-allowed") => {
                    s.modes.allow_items(ItemSet::parse(&line[w.len()..]).map_err(at)?);
                    continue;
                }
                Some("needs") => {
                    line.split_whitespace().skip(1).try_for_each(|w| s.modes.need(w)).map_err(at)?;
                    continue;
                }
                _ => {}
            }
            let (key, value) = line.split_once('=').ok_or_else(|| at("`=` missing".into()))?;
            let (key, value) = (key.trim(), value.trim());
            let (word, pattern) = key.split_once(char::is_whitespace).map_or((key, None), |(w, p)| (w, Some(p.trim())));
            let target = match word.to_ascii_lowercase().as_str() {
                "material" => Some(Target::Material),
                "object" => Some(Target::Object),
                _ => None,
            };
            if let Some(target) = target {
                let pattern = pattern.ok_or_else(|| at(format!("name missing after `{word}`")))?.trim_matches('"');
                if s.rules.len() >= MAX_RULES {
                    return Err(at(format!("more than {MAX_RULES} rules")));
                }
                s.rules.push(Rule { target, pattern: pattern.into(), treatment: Treatment::parse(value).map_err(at)? });
                continue;
            }
            match key.to_ascii_lowercase().as_str() {
                "name" => s.name = value.chars().filter(|c| !c.is_control()).take(60).collect(),
                "credit" => s.credit = Some(value.chars().filter(|c| !c.is_control()).take(300).collect()),
                "laps" => {
                    s.laps = value.parse().ok().filter(|n| (1..=MAX_LAPS).contains(n)).ok_or_else(|| at(format!("laps: 1 to {MAX_LAPS}")))?
                }
                "scale" => {
                    let [v] = numbers(value).map_err(at)?;
                    if !(1e-6..=1e6).contains(&v) {
                        return Err(at("scale: 0.000001 to 1000000".into()));
                    }
                    s.scale = v;
                }
                "rotate" => s.rotate_deg = numbers(value).map_err(at)?,
                "offset" => s.offset = numbers(value).map_err(at)?,
                "default" => s.default = Some(Treatment::parse(value).map_err(at)?),
                "start" => {
                    let [x, y, z, h] = numbers(value).map_err(at)?;
                    start = Some(Place { ground: [x, y, z], heading_deg: turn(h) });
                }
                "checkpoint" => {
                    if s.checkpoints.len() >= MAX_CHECKPOINTS {
                        return Err(at(format!("more than {MAX_CHECKPOINTS} checkpoints")));
                    }
                    s.checkpoints.push(gate(value).map_err(at)?);
                }
                "finish" => finish = Some(gate(value).map_err(at)?),
                "banner" => {
                    s.banner = match value {
                        "on" => true,
                        "off" => false,
                        _ => return Err(at("banner: on or off".into())),
                    }
                }
                "fall_below" => {
                    let [v] = numbers(value).map_err(at)?;
                    s.fall_below = Some(v);
                }
                _ => return Err(at(format!("unknown key `{key}`"))),
            }
        }
        tmf_modes::portals::parse(s.modes.portals())?;
        s.modes.forget_shown();
        Ok(Draft { settings: s, start, finish })
    }

    /// `None`: no rule and no `default` line matches.
    pub fn treatment(&self, material: &str, node: &str, mesh: &str) -> Option<Treatment> {
        self.rules
            .iter()
            .find(|r| match r.target {
                Target::Material => matches(&r.pattern, material),
                // A missing name is one only where both are missing: `object ""` means things without any name.
                Target::Object if node.is_empty() || mesh.is_empty() => matches(&r.pattern, if node.is_empty() { mesh } else { node }),
                Target::Object => matches(&r.pattern, node) || matches(&r.pattern, mesh),
            })
            .map(|r| r.treatment)
            .or(self.default)
    }
}

impl std::fmt::Display for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.write(f, Some(&self.start), Some(&self.finish))
    }
}

impl Settings {
    fn write(&self, f: &mut std::fmt::Formatter<'_>, start: Option<&Place>, finish: Option<&Gate>) -> std::fmt::Result {
        let v = |a: [f32; 3]| format!("{} {} {}", a[0], a[1], a[2]);
        let gate = |g: &Gate| format!("{} {} {} {} {}", v(g.place.ground), g.place.heading_deg, g.width, g.height, g.depth);
        writeln!(f, "name = {}\nlaps = {}\nscale = {}", value_text(&self.name, 60), self.laps, self.scale)?;
        if let Some(c) = &self.credit {
            writeln!(f, "credit = {}", value_text(c, 300))?;
        }
        writeln!(f, "rotate = {}\noffset = {}", v(self.rotate_deg), v(self.offset))?;
        for r in &self.rules {
            let word = if r.target == Target::Material { "material" } else { "object" };
            // A name can be empty.
            let quote = if r.pattern.is_empty() { "\"\"" } else { "" };
            writeln!(f, "{word} {quote}{} = {}", r.pattern, r.treatment)?;
        }
        if let Some(d) = self.default {
            writeln!(f, "default = {d}")?;
        }
        if let Some(s) = start {
            writeln!(f, "start = {} {}", v(s.ground), s.heading_deg)?;
        }
        for c in &self.checkpoints {
            writeln!(f, "checkpoint = {}", gate(c))?;
        }
        if let Some(g) = finish {
            writeln!(f, "finish = {}", gate(g))?;
        }
        if !self.banner {
            writeln!(f, "banner = off")?;
        }
        if let Some(y) = self.fall_below {
            writeln!(f, "fall_below = {y}")?;
        }
        // Without the header, which belongs to the text inside track files.
        self.modes.to_string().lines().skip(1).try_for_each(|l| writeln!(f, "{l}"))
    }
}

fn list(text: &str) -> Result<Vec<f32>, String> {
    text.split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty())
        .map(|w| w.parse::<f32>().ok().filter(|v| v.is_finite() && v.abs() <= 1e6).ok_or_else(|| format!("`{w}` is not a usable number")))
        .collect()
}

fn numbers<const N: usize>(text: &str) -> Result<[f32; N], String> {
    let v = list(text)?;
    let n = v.len();
    v.try_into().map_err(|_| format!("{N} numbers expected, {n} found"))
}

fn gate(text: &str) -> Result<Gate, String> {
    let v = list(text)?;
    if !(4..=7).contains(&v.len()) {
        return Err(format!("4 to 7 numbers expected, {} found", v.len()));
    }
    let size = |i: usize, default: f32| v.get(i).copied().unwrap_or(default);
    let g = Gate {
        place: Place { ground: [v[0], v[1], v[2]], heading_deg: turn(v[3]) },
        width: size(4, 16.0),
        height: size(5, 8.0),
        depth: size(6, 2.0),
    };
    if [g.width, g.height, g.depth].iter().any(|s| !(0.1..=2000.0).contains(s)) {
        return Err("width, height and depth: 0.1 to 2000 m".into());
    }
    Ok(g)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface::Surface;

    const SMALL: &str = "start = 1 2 3 90\nfinish = 10 2 3 90\n";

    #[test]
    fn a_full_file_round_trips() {
        let text = "\u{feff}# comment\r\nname = Test  # trailing\r\nlaps = 2\nscale = 0.01\nrotate = -90 0 0\noffset = 1,2,3\n\
            material asphalt* = road\nmaterial \"Old Wall\" = wall\nobject Tree_* = scenery\ndefault = grass up\n\
            start = 1 2 3 90\ncheckpoint = 5 2 3 90 20 6 1\ncheckpoint = 7 2 3 90\nfinish = 10 2 3 90\nfall_below = -4.5\n\
            credit = Track by A, CC BY 4.0, https://example.org/a\n\
            grid 1 2 3 90 # pole\ngrid 1 2 7 90\nitembox 5 2 3\ngate 7 2 3 90 16 4 1\n\
            items-allowed boost oil\nneeds collision\nportal 1 0 2 0 0 0 1 0 1 0\nportal 1 9 2 0 0 0 1 0 1 0\n";
        let s = Settings::parse(text).unwrap();
        assert_eq!((s.name.as_str(), s.laps, s.scale, s.offset), ("Test", 2, 0.01, [1.0, 2.0, 3.0]));
        assert_eq!((s.checkpoints.len(), s.checkpoints[0].width, s.checkpoints[1].depth), (2, 20.0, 2.0));
        assert_eq!(s.fall_below, Some(-4.5));
        assert_eq!(s.credit.as_deref(), Some("Track by A, CC BY 4.0, https://example.org/a"));
        let o = &s.modes.objects;
        assert_eq!((o.len(), o.grid().count(), o.item_boxes().next()), (4, 2, Some([5.0, 2.0, 3.0])));
        assert_eq!(s.modes.modes().collect::<Vec<_>>(), ["collision", "coop", "items", "portal"]);
        assert_eq!(s.modes.items_allowed().to_string(), "boost oil");
        assert_eq!(Settings::parse(&s.to_string()).unwrap(), s);
    }

    #[test]
    fn a_track_read_again_loses_the_mode_with_its_last_object() {
        let mut s = Settings::parse(&Settings::parse(&format!("itembox 5 2 3\nneeds collision\n{SMALL}")).unwrap().to_string()).unwrap();
        s.modes.objects.remove(0);
        assert_eq!(s.modes.modes().collect::<Vec<_>>(), ["collision"]);
    }

    #[test]
    fn headings_have_one_way_to_be_written() {
        let s = Settings::parse("start = 1 2 3 -90\nfinish = 1 2 3 630\n").unwrap();
        assert_eq!((s.start.heading_deg, s.finish.place.heading_deg), (270.0, 270.0));
    }

    #[test]
    fn an_unfinished_track_is_kept() {
        let d = Settings::parse_draft("name = Half\nmaterial \"\" = wall\ncheckpoint = 5 2 3 90 20 6 1\n").unwrap();
        assert_eq!((d.start, d.finish, d.settings.checkpoints.len()), (None, None, 1));
        assert_eq!(Settings::parse_draft(&d.to_string()).unwrap(), d);
        assert!(d.settings.treatment("", "x", "y").is_some() && d.settings.treatment("a", "x", "y").is_none());
        assert!(d.complete().is_err());
        assert_eq!(value_text(" a#b\nstart = 1 ", 60), "a b start = 1");
    }

    #[test]
    fn the_first_matching_rule_wins() {
        let s = Settings::parse(&format!("material road_wet* = wetasphalt\nmaterial road* = road\nobject arch = scenery\n{SMALL}")).unwrap();
        let of = |m: &str, n: &str| s.treatment(m, n, "mesh").and_then(|t| t.surface);
        assert_eq!(of("Road_Wet_2", ""), Some(Surface(18)));
        assert_eq!(of("road2", ""), Some(Surface::ASPHALT));
        assert_eq!(s.treatment("paint", "Arch", "mesh"), Some(Treatment::SCENERY));
        assert_eq!(s.treatment("paint", "other", "mesh"), None);
        let d = Settings::parse(&format!("default = ice\n{SMALL}")).unwrap();
        assert_eq!(d.treatment("paint", "", "").and_then(|t| t.surface), Some(Surface(3)));
    }

    #[test]
    fn mistakes_name_the_line() {
        for (text, want) in [
            ("start = 1 2 3 90\nlaps", "line 2"),
            ("start = 1 2 3", "4 numbers"),
            ("start = 1 2 nan 0", "nan"),
            ("start = 1 2 inf 0", "inf"),
            ("laps = 0", "laps"),
            ("laps = -1", "laps"),
            ("scale = 0", "scale"),
            ("material = road", "name missing"),
            ("material x = lava", "lava"),
            ("colour = red", "unknown key"),
            ("laps = 1\ngrid 1 2", "line 2"),
            ("grid = 1 2 3 0", "grid"),
            ("needs wings", "line 1"),
            ("portal 1 0 2 0 0 0 1 0 1 0\nstart = 0 0 0 0\nfinish = 0 0 9 0", "no partner"),
            ("checkpoint = 1 2 3 0 0 5", "0.1"),
            ("finish = 1 2 3 0", "`start` missing"),
            ("start = 1 2 3 0", "`finish` missing"),
        ] {
            let e = Settings::parse(text).unwrap_err();
            assert!(e.contains(want), "{text:?}: {e}");
        }
        let many = "checkpoint = 1 2 3 0\n".repeat(MAX_CHECKPOINTS + 1);
        assert!(Settings::parse(&many).is_err());
    }
}
