//! Words and checks shared by the forms.

use tmf_modes::items::Item;
use tmf_modes::options::Options;
use tmf_modes::portals::MAX_DISTANCE;
use tmf_mp::MAX_RACERS;
use tmf_mp::admin::{Settings, TrackRow};
use tmf_mp::game::{Game, Modes, Needs, Obstacle, obstacle};

/// Largest number of points for a place.
pub const MAX_POINTS: u16 = 1000;

/// Name of a mode on the pages, those of the add-ons.
pub fn mode_name(mode: &str) -> &str {
    match mode {
        "items" => "Kart Items",
        "collision" => "Collisions",
        "portal" => "Portals",
        "coop" => "Co-op",
        m => m,
    }
}

/// As the menus of the game call them.
pub fn item_name(i: Item) -> &'static str {
    match i {
        Item::Boost => "Boost",
        Item::Clamp => "Brake trap",
        Item::Shield => "Shield",
        Item::Tracer => "Tracer",
        Item::Dart => "Dart",
        Item::Comet => "Comet",
        Item::Oil => "Oil slick",
        Item::Surge => "Surge",
        Item::Volley => "Volley",
        Item::Recoil => "Recoil",
        Item::Winch => "Winch",
        Item::Fence => "Fence",
    }
}

/// Word, name and whether it is in the game, for every item.
pub fn item_list(g: &Game) -> Vec<(&'static str, &'static str, bool)> {
    let set = g.race_options().items.item_set();
    Item::ALL.map(|i| (i.word(), item_name(i), set.has(i))).to_vec()
}

pub fn mode_mut<'a>(modes: &'a mut Modes, name: &str) -> Option<&'a mut bool> {
    Some(match name {
        "items" => &mut modes.items,
        "collision" => &mut modes.collision,
        "portal" => &mut modes.portal,
        "coop" => &mut modes.coop,
        _ => return None,
    })
}

/// One setting of an add-on, for the launcher and the web page.
pub struct Knob {
    /// Name of the mode and the field in [`Options`]; as in the JSON.
    pub mode: &'static str,
    pub key: &'static str,
    pub label: &'static str,
    pub hint: Option<&'static str>,
    /// `None`: on or off, as 1 and 0.
    pub range: Option<(u32, u32)>,
}

enum Field<'a> {
    Byte(&'a mut u8),
    Word(&'a mut u16),
    Switch(&'a mut bool),
}

/// The list of items has its own place on the pages. Limits as in [`Options::cleaned`].
pub const KNOBS: [Knob; 7] = [
    Knob { mode: "items", key: "box_seconds", label: "Seconds until a box is back", hint: None, range: Some((1, 60)) },
    Knob { mode: "items", key: "checkpoints", label: "Item boxes at every ... checkpoint", hint: None, range: Some((1, 20)) },
    Knob { mode: "collision", key: "bounce", label: "Bounce in percent", hint: None, range: Some((0, 100)) },
    Knob { mode: "collision", key: "spin", label: "Spin in percent", hint: None, range: Some((0, 100)) },
    Knob { mode: "portal", key: "distance", label: "How far portals can be placed (m)", hint: Some("0: no limit"), range: Some((0, MAX_DISTANCE as u32)) },
    Knob { mode: "portal", key: "own_only", label: "Everybody uses only the own portals", hint: None, range: None },
    Knob { mode: "coop", key: "help_after", label: "Respawns until a gate opens anyway", hint: Some("0: off"), range: Some((0, 100)) },
];

impl Knob {
    fn field<'a>(&self, o: &'a mut Options) -> Option<Field<'a>> {
        Some(match (self.mode, self.key) {
            ("items", "box_seconds") => Field::Byte(&mut o.items.box_seconds),
            ("items", "checkpoints") => Field::Byte(&mut o.items.checkpoints),
            ("collision", "bounce") => Field::Byte(&mut o.collision.bounce),
            ("collision", "spin") => Field::Byte(&mut o.collision.spin),
            ("portal", "distance") => Field::Word(&mut o.portal.distance),
            ("portal", "own_only") => Field::Switch(&mut o.portal.own_only),
            ("coop", "help_after") => Field::Byte(&mut o.coop.help_after),
            _ => return None,
        })
    }

    pub fn get(&self, o: &Options) -> u32 {
        match self.field(&mut o.clone()) {
            Some(Field::Byte(v)) => u32::from(*v),
            Some(Field::Word(v)) => u32::from(*v),
            Some(Field::Switch(v)) => u32::from(*v),
            None => 0,
        }
    }

    /// Kept within the limits.
    pub fn set(&self, o: &mut Options, v: u32) {
        let (least, most) = self.range.unwrap_or((0, 1));
        let v = v.clamp(least, most);
        match self.field(o) {
            Some(Field::Byte(f)) => *f = v as u8,
            Some(Field::Word(f)) => *f = v as u16,
            Some(Field::Switch(f)) => *f = v == 1,
            None => {}
        }
    }
}

/// Why `game` cannot be played on a server with these settings; the reason a card is grey.
pub fn why_not(settings: &Settings, game: &Game) -> Option<Obstacle> {
    obstacle(&settings.frame(), game.session, game.modes, Needs::default())
}

/// What a track needs and the server does not allow, by the names on the page.
pub fn missing(settings: &Settings, track: &TrackRow) -> Vec<String> {
    let mut all: Vec<_> = track.needs.without(settings.modes).names().map(|m| mode_name(m).to_string()).collect();
    if track.model && !settings.track3d {
        all.push("3D Tracks".into());
    }
    all
}

/// "10, 6 4" as points by place; none larger than the one before.
pub fn parse_points(text: &str) -> Result<Vec<u16>, String> {
    let words = text.split([',', ' ', ';']).filter(|w| !w.is_empty());
    let points = words.map(|w| w.parse().map_err(|_| "Points are whole numbers separated by commas.".to_string())).collect::<Result<Vec<u16>, _>>()?;
    if points.len() > MAX_RACERS || points.iter().any(|p| *p > MAX_POINTS) || points.windows(2).any(|w| w[0] < w[1]) {
        return Err(format!("Points: up to {MAX_RACERS} numbers from 0 to {MAX_POINTS}, none larger than the one before."));
    }
    Ok(points)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_mp::game::presets;

    #[test]
    fn every_mode_has_a_name_and_a_switch() {
        let mut m = Modes::default();
        for n in Modes::NAMES {
            assert_ne!(mode_name(n), n);
            *mode_mut(&mut m, n).unwrap() = true;
            assert!(m.has(n));
        }
        assert_eq!(m, Modes::ALL);
        assert!(mode_mut(&mut m, "later").is_none());
    }

    #[test]
    fn every_setting_of_an_add_on_is_on_the_pages_with_its_limits() {
        for k in KNOBS {
            let mut o = Options::default();
            let (least, most) = k.range.unwrap_or((0, 1));
            for (raw, want) in [(0, least), (255, most)] {
                match k.field(&mut o).unwrap() {
                    Field::Byte(v) => *v = raw,
                    Field::Word(v) => *v = if raw == 0 { 0 } else { u16::MAX },
                    Field::Switch(v) => *v = raw != 0,
                }
                o = o.cleaned();
                assert_eq!(k.get(&o), want, "{}.{}", k.mode, k.key);
                k.set(&mut o, if raw == 0 { 0 } else { u32::MAX });
                assert_eq!((k.get(&o), o.clone().cleaned()), (want, o.clone()));
            }
            assert!(Modes::NAMES.contains(&k.mode));
        }
        // None is forgotten: the names are those of the JSON.
        let json = serde_json::to_value(Options::default()).unwrap();
        let mut keys: Vec<String> = json.as_object().unwrap().iter().flat_map(|(m, v)| v.as_object().unwrap().keys().map(move |k| format!("{m}.{k}"))).collect();
        let mut known: Vec<String> = KNOBS.iter().map(|k| format!("{}.{}", k.mode, k.key)).collect();
        keys.sort();
        known.sort();
        assert_eq!(known, keys);
    }

    #[test]
    fn a_card_is_grey_for_a_reason() {
        let mut s = Settings::default();
        assert!(presets().iter().all(|p| why_not(&s, &p.game).is_none()));
        s.modes.items = false;
        let grey: Vec<_> = presets().into_iter().filter(|p| why_not(&s, &p.game).is_some()).map(|p| p.game.modes.items).collect();
        assert!(!grey.is_empty() && grey.iter().all(|items| *items));
    }

    #[test]
    fn a_track_says_what_it_lacks() {
        let s = Settings { modes: Modes { portal: true, ..Default::default() }, track3d: false, ..Default::default() };
        let t = TrackRow { needs: Modes { portal: true, coop: true, ..Default::default() }, model: true, ..Default::default() };
        assert_eq!(missing(&s, &t), ["Co-op", "3D Tracks"]);
        assert!(missing(&Settings::default(), &t).is_empty());
    }

    #[test]
    fn points_as_people_write_them() {
        assert_eq!(parse_points("10, 6 4;3"), Ok(vec![10, 6, 4, 3]));
        assert_eq!(parse_points(""), Ok(vec![]));
        for bad in ["10, x", "-1", "70000", "1001", "5, 6"] {
            assert!(parse_points(bad).is_err(), "{bad}");
        }
        assert!(parse_points(&"1 ".repeat(17)).is_err());
    }
}
