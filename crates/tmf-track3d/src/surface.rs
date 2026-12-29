//! Surface materials of the physics by name.

/// `EPlugSurfaceMaterialId` of the physics. Left out: Test, NotCollidable and the golf surfaces (no use on a track) and
/// Water (a solid water surface behaves unlike the game's water volumes).
const SURFACES: &[(&str, u8)] = &[
    ("concrete", 0),
    ("pavement", 1),
    ("grass", 2),
    ("ice", 3),
    ("metal", 4),
    ("sand", 5),
    ("dirt", 6),
    ("turbo", 7),
    ("dirtroad", 8),
    ("rubber", 9),
    ("slidingrubber", 10),
    ("rock", 12),
    ("wood", 14),
    ("danger", 15),
    ("asphalt", 16),
    ("wetdirtroad", 17),
    ("wetasphalt", 18),
    ("wetpavement", 19),
    ("wetgrass", 20),
    ("snow", 21),
    ("resonantmetal", 22),
    ("turbo2", 26),
    ("bumper", 27),
    ("freewheeling", 29),
    ("turboroulette", 30),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Surface(pub u8);

impl Surface {
    pub const CONCRETE: Surface = Surface(0);
    pub const GRASS: Surface = Surface(2);
    pub const SAND: Surface = Surface(5);
    pub const DIRT: Surface = Surface(6);
    pub const TURBO: Surface = Surface(7);
    pub const ASPHALT: Surface = Surface(16);

    pub fn from_name(name: &str) -> Option<Surface> {
        let n = name.to_ascii_lowercase();
        SURFACES.iter().find(|(s, _)| *s == n).map(|&(_, id)| Surface(id))
    }

    /// `None`: a number that may not lie on a track.
    pub fn known(self) -> Option<Surface> {
        SURFACES.iter().any(|(_, id)| *id == self.0).then_some(self)
    }

    pub fn name(self) -> &'static str {
        SURFACES.iter().find(|&&(_, id)| id == self.0).map_or("?", |(n, _)| n)
    }
}

/// Which faces of a triangle the car touches. Contacts of the physics are one-sided.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sides {
    /// Front faces as in the file; both for materials the file marks as double-sided.
    #[default]
    File,
    Both,
    /// Triangles facing down are turned over (models with reversed faces).
    Up,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Treatment {
    /// `None`: scenery the car drives through.
    pub surface: Option<Surface>,
    pub sides: Sides,
    pub visible: bool,
    /// Lowered by this many millimetres: ground that lies in the same plane as the road on it.
    pub sink_mm: u16,
}

impl Treatment {
    pub const SCENERY: Treatment = Treatment { surface: None, sides: Sides::File, visible: true, sink_mm: 0 };

    pub fn solid(surface: Surface) -> Treatment {
        Treatment { surface: Some(surface), ..Treatment::SCENERY }
    }

    /// `asphalt`, `road`, `wall`, `scenery`, `none`, plus `both`, `up`, `hidden` and `sink <metres>`.
    pub fn parse(text: &str) -> Result<Treatment, String> {
        let mut words = text.split_whitespace();
        let first = words.next().ok_or("surface missing")?;
        let mut t = match first.to_ascii_lowercase().as_str() {
            "road" => Treatment::solid(Surface::ASPHALT),
            "wall" => Treatment { sides: Sides::Both, ..Treatment::solid(Surface::CONCRETE) },
            "scenery" => Treatment::SCENERY,
            "none" => Treatment { visible: false, ..Treatment::SCENERY },
            other => Treatment::solid(Surface::from_name(other).ok_or_else(|| format!("unknown surface `{first}`"))?),
        };
        while let Some(w) = words.next() {
            match w.to_ascii_lowercase().as_str() {
                "both" => t.sides = Sides::Both,
                "up" => t.sides = Sides::Up,
                "hidden" => t.visible = false,
                "sink" => {
                    let m = words.next().and_then(|v| v.parse::<f32>().ok()).filter(|m| (0.0..=10.0).contains(m));
                    t.sink_mm = (m.ok_or("sink: 0 to 10 metres")? * 1000.0).round() as u16;
                }
                _ => return Err(format!("unknown word `{w}`")),
            }
        }
        Ok(t)
    }
}

impl std::fmt::Display for Treatment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (self.surface, self.visible) {
            (None, true) => f.write_str("scenery")?,
            (None, false) => return f.write_str("none"),
            (Some(s), _) => f.write_str(s.name())?,
        }
        match self.sides {
            Sides::File => {}
            Sides::Both => f.write_str(" both")?,
            Sides::Up => f.write_str(" up")?,
        }
        if !self.visible {
            f.write_str(" hidden")?;
        }
        if self.sink_mm > 0 { write!(f, " sink {}", f32::from(self.sink_mm) / 1000.0) } else { Ok(()) }
    }
}

/// `*` stands for any number of characters, `?` for one; upper and lower case are the same.
pub fn matches(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().flat_map(char::to_lowercase).collect();
    let n: Vec<char> = name.chars().flat_map(char::to_lowercase).collect();
    let (mut i, mut j) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while j < n.len() {
        if i < p.len() && p[i] == '*' {
            star = Some((i, j));
            i += 1;
        } else if i < p.len() && (p[i] == '?' || p[i] == n[j]) {
            i += 1;
            j += 1;
        } else if let Some((si, sj)) = star {
            star = Some((si, sj + 1));
            i = si + 1;
            j = sj + 1;
        } else {
            return false;
        }
    }
    p[i..].iter().all(|&c| c == '*')
}

/// For names no rule of the settings file matches.
pub fn guess(material: &str) -> Option<Treatment> {
    let n = material.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| n.contains(w));
    if has(&["sky", "cloud", "backdrop"]) {
        Some(Treatment::SCENERY)
    } else if has(&["turbo", "boost"]) {
        Some(Treatment::solid(Surface::TURBO))
    } else if has(&["wall", "barrier", "fence", "guard"]) {
        Some(Treatment { sides: Sides::Both, ..Treatment::solid(Surface::CONCRETE) })
    } else if has(&["grass"]) {
        Some(Treatment::solid(Surface::GRASS))
    } else if has(&["sand", "gravel"]) {
        Some(Treatment::solid(Surface::SAND))
    } else if has(&["dirt", "mud", "soil"]) {
        Some(Treatment::solid(Surface::DIRT))
    } else if has(&["road", "asphalt", "tarmac", "track"]) {
        Some(Treatment::solid(Surface::ASPHALT))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards() {
        for (p, n, want) in [
            ("asphalt*", "Asphalt_road", true),
            ("*kerb*", "left_KERB_01", true),
            ("wall?", "wall1", true),
            ("wall?", "wall", false),
            ("a*b*c", "aXXbYYbZc", true),
            ("a*b*c", "aXXbYY", false),
            ("", "", true),
            ("", "x", false),
            ("*", "", true),
            ("straße*", "STRASSE", false),
            ("ÄB*", "äbc", true),
        ] {
            assert_eq!(matches(p, n), want, "{p} on {n}");
        }
        // No exponential backtracking.
        assert!(!matches(&"*a".repeat(200), &"b".repeat(20_000)));
    }

    #[test]
    fn treatments_read_and_write() {
        assert_eq!(Treatment::parse("road").unwrap().surface, Some(Surface::ASPHALT));
        let w = Treatment::parse("wall").unwrap();
        assert_eq!((w.surface, w.sides), (Some(Surface::CONCRETE), Sides::Both));
        let t = Treatment::parse("Turbo2 up hidden").unwrap();
        assert_eq!((t.surface, t.sides, t.visible), (Some(Surface(26)), Sides::Up, false));
        assert_eq!(Treatment::parse("scenery").unwrap(), Treatment::SCENERY);
        let t = Treatment::parse("grass up sink 0.05").unwrap();
        assert_eq!((t.sink_mm, Treatment::parse(&t.to_string())), (50, Ok(t)));
        for bad in ["grass sink", "grass sink -1", "grass sink NaN", "", "lava", "grass sideways", "test", "water"] {
            assert!(Treatment::parse(bad).is_err(), "{bad}");
        }
        for (name, id) in SURFACES {
            let t = Treatment::parse(&format!("{name} both")).unwrap();
            assert_eq!(t.surface, Some(Surface(*id)));
            assert_eq!(Treatment::parse(&t.to_string()), Ok(t));
        }
    }

    #[test]
    fn names_without_a_rule_are_guessed() {
        let s = |n| guess(n).and_then(|t| t.surface);
        assert_eq!(s("Main_Road"), Some(Surface::ASPHALT));
        assert_eq!(s("roadside_grass"), Some(Surface::GRASS));
        assert_eq!(s("TurboPad"), Some(Surface::TURBO));
        assert_eq!(guess("SkyDome"), Some(Treatment::SCENERY));
        assert_eq!(guess("Material.001"), None);
    }
}
