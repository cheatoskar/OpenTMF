//! The built-in add-ons: game modes that are part of the client but stay out of sight until the player adds them in the
//! launcher. An add-on only unlocks tools and menu entries; a track that needs a mode switches it on by itself.

use serde::{Deserialize, Serialize};
use tmf_modes::options::RaceModes;

#[derive(Debug, PartialEq, Eq)]
pub struct Addon {
    /// Name in the settings and of the launcher's picture (`assets/addons/<id>.jpg`).
    pub id: &'static str,
    pub name: &'static str,
    pub text: &'static str,
    /// Names of the modes it unlocks, as in `TMF_EXPERIMENT`; the first one is the one a player chooses.
    pub modes: &'static [&'static str],
    /// Changes only what is seen, never the run: on in every race once added, and records count.
    pub view_only: bool,
}

pub static ALL: [Addon; 8] = [
    Addon {
        id: "kart",
        name: "Kart Items",
        text: "Item boxes on the track: drive through one and use what you get. On every track with checkpoints, alone, in split screen and online.",
        modes: &["items"],
        view_only: false,
    },
    Addon {
        id: "portal",
        name: "Portals",
        text: "Place two linked gates on road or walls and drive in at one and out at the other, at full speed.",
        modes: &["portal"],
        view_only: false,
    },
    Addon {
        id: "coop",
        name: "Co-op",
        text: "Tracks for two: some ways only open when both players do their part.",
        modes: &["coop", "firewater"],
        view_only: false,
    },
    Addon {
        id: "machines",
        name: "Moving Parts",
        text: "Gates that slide, platforms that carry the car, jump plates and switches. On tracks that have them, alone, in split screen and online.",
        modes: &["machines"],
        view_only: false,
    },
    Addon {
        id: "firstperson",
        name: "First Person",
        text: "Replaces camera 3 with the view from the driver's seat. Look around with the right stick or the mouse.",
        modes: &["firstperson"],
        view_only: true,
    },
    Addon {
        id: "track3d",
        name: "3D Tracks",
        text: "Drive on your own 3D models (.glb) instead of tracks made of blocks.",
        modes: &["track3d"],
        view_only: false,
    },
    Addon {
        id: "collision",
        name: "Collisions",
        text: "Cars in split screen touch and push each other. They only start to collide once they have driven apart.",
        modes: &["collision"],
        view_only: false,
    },
    Addon {
        id: "football",
        name: "Car Football",
        text: "Two teams, one big ball, two goals. On tracks with a pitch, alone for practice, in split screen and online.",
        modes: &["football"],
        view_only: false,
    },
];

pub fn find(id: &str) -> Option<&'static Addon> {
    ALL.iter().find(|a| a.id == id)
}

/// The add-on that unlocks a mode.
pub fn of_mode(mode: &str) -> Option<&'static Addon> {
    ALL.iter().find(|a| a.modes.contains(&mode))
}

/// The player's choice. Ids this version does not know are kept for the one that does.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Addons {
    pub added: Vec<String>,
    /// Were on at some time; the launcher shows only these on its first page.
    pub used: Vec<String>,
}

impl Addons {
    pub fn has(&self, id: &str) -> bool {
        self.added.iter().any(|a| a == id)
    }

    pub fn set(&mut self, id: &str, on: bool) {
        self.added.retain(|a| a != id);
        if on {
            self.added.push(id.to_string());
            if !self.used.iter().any(|a| a == id) {
                self.used.push(id.to_string());
            }
        }
    }

    /// On now or at some time before.
    pub fn was_used(&self, id: &str) -> bool {
        self.has(id) || self.used.iter().any(|a| a == id)
    }

    /// [`Self::set`] that leaves the order alone when nothing changes.
    pub fn set_if_changed(&mut self, id: &str, on: bool) {
        if self.has(id) != on {
            self.set(id, on);
        }
    }

    pub fn unlocks(&self, mode: &str) -> bool {
        of_mode(mode).is_some_and(|a| self.has(a.id))
    }
}

/// The modes the player picked last, with their options. They stay in the file when the add-on is taken off; who reads
/// them asks [`Addons::unlocks`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RaceChoice {
    pub split: RaceModes,
    pub solo: RaceModes,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    #[test]
    fn the_choice_goes_into_the_file_and_back() {
        let old: Settings = toml::from_str("[addons]\nadded = [\"portal\"]\n").unwrap();
        assert_eq!(old.race_modes, RaceChoice::default());
        let mut s = old;
        s.race_modes.split.set("items", true);
        s.race_modes.split.set("later", true);
        s.race_modes.split.options.items.box_seconds = 10;
        s.race_modes.solo.options.portal.distance = 50;
        let again: Settings = toml::from_str(&toml::to_string(&s).unwrap()).unwrap();
        assert_eq!(again.race_modes, s.race_modes);
        let part: Settings = toml::from_str("[race_modes.split]\nmodes = [\"collision\"]\n[race_modes.split.options.collision]\nbounce = 60\n").unwrap();
        let c = &part.race_modes.split;
        assert!(c.has("collision") && c.options.collision.bounce == 60 && c.options.collision.spin == 35);
    }

    #[test]
    fn ids_and_modes_are_unique() {
        let mut ids: Vec<_> = ALL.iter().map(|a| a.id).collect();
        let mut modes: Vec<_> = ALL.iter().flat_map(|a| a.modes).collect();
        let n = (ids.len(), modes.len());
        ids.sort_unstable();
        ids.dedup();
        modes.sort_unstable();
        modes.dedup();
        assert_eq!((ids.len(), modes.len()), n);
        assert!(ALL.iter().all(|a| !a.modes.is_empty() && !a.name.is_empty() && !a.text.is_empty()));
        assert!(ALL.iter().all(|a| a.id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())), "ids are file names");
    }

    #[test]
    fn everything_is_off_until_added() {
        let mut a = Settings::default().addons;
        assert!(ALL.iter().all(|x| !a.has(x.id) && x.modes.iter().all(|m| !a.unlocks(m))));
        a.set("coop", true);
        a.set("coop", true);
        assert_eq!(a.added, ["coop"]);
        assert!(a.unlocks("firewater") && a.unlocks("coop") && !a.unlocks("items") && !a.unlocks("unknown"));
        assert!(!a.unlocks("machines"));
        assert!(a.was_used("coop") && !a.was_used("kart"));
        a.set("coop", false);
        assert!(a.added.is_empty() && a.used == ["coop"] && a.was_used("coop"));
    }

    #[test]
    fn moving_parts_have_their_own_card_and_co_op_of_an_old_file_stays() {
        let mut s: Settings = toml::from_str("[addons]\nadded = [\"coop\"]\n[race_modes.split]\nmodes = [\"coop\", \"firewater\"]\n").unwrap();
        assert!(s.addons.unlocks("coop") && s.addons.unlocks("firewater") && s.race_modes.split.has("firewater"));
        assert_eq!((of_mode("machines").unwrap().id, of_mode("firewater").unwrap().id), ("machines", "coop"));
        s.addons.set("coop", false);
        s.addons.set("machines", true);
        assert!(s.addons.unlocks("machines") && !s.addons.unlocks("coop"));
    }

    #[test]
    fn settings_files_without_or_with_unknown_addons_load() {
        let old: Settings = toml::from_str("").unwrap();
        assert!(old.addons.added.is_empty());
        let new: Settings = toml::from_str("[addons]\nadded = [\"kart\", \"later\"]\n").unwrap();
        assert!(new.addons.has("kart"));
        let again: Settings = toml::from_str(&toml::to_string(&new).unwrap()).unwrap();
        assert_eq!(again.addons.added, ["kart", "later"]);
        assert!(again.addons.was_used("kart") && !again.addons.was_used("coop"), "a file from before knows only what is on");
    }
}
