//! What every page has to know of a mode, in one table: names, the races it goes with, and its settings. The menus, the
//! launcher, a server and its web page draw their rows from it, so a new mode or setting is an entry here and a field in
//! [`Options`]. Its rules, its picture and the server's half are registered elsewhere (`tmf_mp::modes::DEFS`).

use crate::options::Options;
use crate::portals::MAX_DISTANCE;

pub struct Info {
    /// As in track files ([`crate::objects::MODES`]), in the settings and on the network.
    pub name: &'static str,
    pub title: &'static str,
    /// One sentence for those who meet it on a server.
    pub about: &'static str,
    /// It is about other cars.
    pub needs_others: bool,
    /// Its ways open only for cars that drive at the same time and help each other.
    pub needs_help: bool,
    /// The list of items has its own place on the pages.
    pub knobs: &'static [Knob],
}

/// One setting.
pub struct Knob {
    /// The mode and the field in [`Options`], as in the JSON.
    pub mode: &'static str,
    pub key: &'static str,
    /// On the pages of a server.
    pub label: &'static str,
    pub hint: Option<&'static str>,
    /// `None`: on or off, as 1 and 0. As in [`Options::cleaned`].
    pub range: Option<(u32, u32)>,
    /// In the menus of the game, where a click goes on to the next of `steps`.
    pub short: &'static str,
    pub steps: &'static [u32],
    pub unit: Unit,
    /// Changes nothing for somebody who drives alone.
    pub others: bool,
    field: for<'a> fn(&'a mut Options) -> Field<'a>,
}

/// How a menu shows a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Switch,
    Seconds,
    /// 0: no limit.
    Metres,
    /// 0: no limit.
    Minutes,
    /// 0: no limit.
    Goals,
    /// Every checkpoint, every second one …
    Checkpoints,
    /// 0: never.
    Respawns,
    /// The steps are none, normal and strong; other values in percent.
    Strength,
    /// One of [`Unit::words`]. Only a server asks for it: everybody else picks the track.
    Arena,
}

impl Unit {
    /// For values that have a name each: how files spell them.
    pub fn words(self) -> &'static [&'static str] {
        if self == Unit::Arena { &crate::football::arena::WORDS } else { &[] }
    }
}

pub enum Field<'a> {
    Byte(&'a mut u8),
    Word(&'a mut u16),
    Switch(&'a mut bool),
}

impl Knob {
    pub fn field<'a>(&self, o: &'a mut Options) -> Field<'a> {
        (self.field)(o)
    }

    pub fn get(&self, o: &Options) -> u32 {
        match self.field(&mut o.clone()) {
            Field::Byte(v) => u32::from(*v),
            Field::Word(v) => u32::from(*v),
            Field::Switch(v) => u32::from(*v),
        }
    }

    /// Kept within the limits.
    pub fn set(&self, o: &mut Options, v: u32) {
        let (least, most) = self.range.unwrap_or((0, 1));
        let v = v.clamp(least, most);
        match self.field(o) {
            Field::Byte(f) => *f = v as u8,
            Field::Word(f) => *f = v as u16,
            Field::Switch(f) => *f = v == 1,
        }
    }

    /// The next of the steps; from a value between them the first.
    pub fn step(&self, o: &mut Options) {
        let at = self.steps.iter().position(|s| *s == self.get(o));
        self.set(o, self.steps[at.map_or(0, |i| (i + 1) % self.steps.len())]);
    }
}

/// Switches, moving gates and lifts: only a track brings them, nobody has to choose them.
static MACHINES: Info = Info { name: "machines", title: "Moving Parts", about: "Gates and platforms of the track move.", needs_others: false, needs_help: false, knobs: &[] };

/// Modes a player can switch on, in the order of the menus.
pub static MODES: [Info; 5] = [
    Info {
        name: "items",
        title: "Kart Items",
        about: "Boxes on the track give items for and against the others.",
        needs_others: false,
        needs_help: false,
        knobs: &[
            Knob {
                mode: "items",
                key: "box_seconds",
                label: "Seconds until a box is back",
                hint: None,
                range: Some((1, 60)),
                short: "|Modes|Box returns after",
                steps: &[2, 5, 10, 20, 30],
                unit: Unit::Seconds,
                others: false,
                field: |o| Field::Byte(&mut o.items.box_seconds),
            },
            Knob {
                mode: "items",
                key: "checkpoints",
                label: "Item boxes at every ... checkpoint",
                hint: None,
                range: Some((1, 20)),
                short: "|Modes|Item boxes at",
                steps: &[1, 2, 3],
                unit: Unit::Checkpoints,
                others: false,
                field: |o| Field::Byte(&mut o.items.checkpoints),
            },
        ],
    },
    Info {
        name: "portal",
        title: "Portals",
        about: "In at one portal, out at the other at full speed.",
        needs_others: false,
        needs_help: false,
        knobs: &[
            Knob {
                mode: "portal",
                key: "distance",
                label: "How far portals can be placed (m)",
                hint: Some("0: no limit"),
                range: Some((0, MAX_DISTANCE as u32)),
                short: "|Modes|Reach",
                steps: &[0, 50, 100, 200],
                unit: Unit::Metres,
                others: false,
                field: |o| Field::Word(&mut o.portal.distance),
            },
            Knob {
                mode: "portal",
                key: "own_only",
                label: "Everybody uses only the own portals",
                hint: None,
                range: None,
                short: "|Modes|Only own portals",
                steps: &[0, 1],
                unit: Unit::Switch,
                others: true,
                field: |o| Field::Switch(&mut o.portal.own_only),
            },
        ],
    },
    Info {
        name: "coop",
        title: "Co-op",
        about: "Some ways only open when all help.",
        needs_others: true,
        needs_help: true,
        knobs: &[Knob {
            mode: "coop",
            key: "help_after",
            label: "Respawns until a gate opens anyway",
            hint: Some("0: off"),
            range: Some((0, 100)),
            short: "|Modes|Way opens after",
            steps: &[1, 3, 5, 10, 0],
            unit: Unit::Respawns,
            others: false,
            field: |o| Field::Byte(&mut o.coop.help_after),
        }],
    },
    Info {
        name: "collision",
        title: "Collisions",
        about: "Cars touch and push each other.",
        needs_others: true,
        needs_help: false,
        knobs: &[
            Knob {
                mode: "collision",
                key: "bounce",
                label: "Bounce in percent",
                hint: None,
                range: Some((0, 100)),
                short: "|Modes|Bounce",
                steps: &[0, 25, 60],
                unit: Unit::Strength,
                others: false,
                field: |o| Field::Byte(&mut o.collision.bounce),
            },
            Knob {
                mode: "collision",
                key: "spin",
                label: "Spin in percent",
                hint: None,
                range: Some((0, 100)),
                short: "|Modes|Spin",
                steps: &[0, 35, 70],
                unit: Unit::Strength,
                others: false,
                field: |o| Field::Byte(&mut o.collision.spin),
            },
        ],
    },
    Info {
        name: "football",
        title: "Car Football",
        about: "Push the big ball into the goal of the others.",
        needs_others: false,
        needs_help: false,
        knobs: &[
            Knob {
                mode: "football",
                key: "minutes",
                label: "Length of a match (minutes)",
                hint: Some("0: no limit"),
                range: Some((0, 60)),
                short: "|Modes|Match lasts",
                steps: &[3, 5, 10, 0],
                unit: Unit::Minutes,
                others: false,
                field: |o| Field::Byte(&mut o.football.minutes),
            },
            Knob {
                mode: "football",
                key: "goals",
                label: "Goals that win at once",
                hint: Some("0: off"),
                range: Some((0, 50)),
                short: "|Modes|Goals to win",
                steps: &[0, 1, 3, 5, 10],
                unit: Unit::Goals,
                others: false,
                field: |o| Field::Byte(&mut o.football.goals),
            },
            Knob {
                mode: "football",
                key: "arena",
                label: "Arena",
                hint: Some("Of the two that come with the game. Auto: small up to 3 against 3, large from 4 against 4"),
                range: Some((0, 2)),
                short: "|Modes|Arena",
                steps: &[0, 1, 2],
                unit: Unit::Arena,
                others: true,
                field: |o| Field::Byte(&mut o.football.arena),
            },
        ],
    },
];

/// Fire and water is a setting of co-op with a name of its own.
pub fn info(name: &str) -> Option<&'static Info> {
    let name = if name == "firewater" { "coop" } else { name };
    MODES.iter().chain([&MACHINES]).find(|m| m.name == name)
}

pub fn knobs() -> impl Iterator<Item = &'static Knob> {
    MODES.iter().flat_map(|m| m.knobs)
}

pub fn knob(mode: &str, key: &str) -> Option<&'static Knob> {
    knobs().find(|k| (k.mode, k.key) == (mode, key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_entry_is_complete() {
        for m in &MODES {
            assert!(crate::objects::MODES.contains(&m.name) && !m.title.is_empty() && !m.about.is_empty(), "{}", m.name);
            assert!(m.needs_others || !m.needs_help, "{}: help comes from others", m.name);
            for k in m.knobs {
                assert_eq!(k.mode, m.name, "{}", k.key);
                assert!(k.short.starts_with("|Modes|") && k.steps.len() > 1, "{}", k.key);
                assert_eq!(k.unit == Unit::Switch, k.range.is_none(), "{}", k.key);
                assert!(k.unit != Unit::Strength || k.steps.len() == 3, "{}", k.key);
                let (least, most) = k.range.unwrap_or((0, 1));
                assert!(k.steps.iter().all(|s| (least..=most).contains(s)), "{}", k.key);
                assert!(k.steps.contains(&k.get(&Options::default())), "{}: what nobody set is one of the steps", k.key);
            }
        }
    }

    #[test]
    fn a_knob_goes_round_and_changes_nothing_else() {
        for k in knobs() {
            let start = Options::default();
            let mut o = start.clone();
            let seen: Vec<u32> = k.steps.iter().map(|_| { k.step(&mut o); k.get(&o) }).collect();
            assert_eq!(o, start, "{}.{}", k.mode, k.key);
            let mut sorted = (seen, k.steps.to_vec());
            sorted.0.sort_unstable();
            sorted.1.sort_unstable();
            assert_eq!(sorted.0, sorted.1, "{}.{}", k.mode, k.key);
        }
        let k = knob("portal", "distance").unwrap();
        let mut o = Options::default();
        k.set(&mut o, 77);
        k.step(&mut o);
        assert_eq!(k.get(&o), 0, "from between the steps to the first");
    }
}
