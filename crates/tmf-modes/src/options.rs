//! What a race is set to: the modes that are on and the options of each. One structure for the menus, the settings
//! file, a replay and a server. The default of every option is how the mode plays when nobody sets anything.
//!
//! May come from a file or from the network: use [`Options::cleaned`] before anything computes with it.

use serde::{Deserialize, Serialize};

use crate::items::ItemSet;
use crate::portals::MAX_DISTANCE;

/// Longest list of item words that is looked at.
const MAX_WORDS: usize = 256;
const MAX_MODES: usize = 16;
const MAX_MODE_NAME: usize = 32;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RaceModes {
    /// Names as in track files (`objects::MODES`) and `TMF_EXPERIMENT`. Ones this version does not know are kept.
    pub modes: Vec<String>,
    pub options: Options,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub items: ItemOptions,
    pub portal: PortalOptions,
    pub coop: CoopOptions,
    pub collision: CollisionOptions,
    /// Left out while nobody set anything: versions before it know no such field.
    #[serde(skip_serializing_if = "FootballOptions::is_default")]
    pub football: FootballOptions,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FootballOptions {
    /// Length of a match, 0: without end. A draw goes on until the next goal.
    pub minutes: u8,
    /// So many goals win at once; 0: only the time counts.
    pub goals: u8,
    /// On a server, which of the two pitches that come with the game ([`crate::football::arena::WORDS`]).
    #[serde(with = "crate::football::arena::word")]
    pub arena: u8,
}

impl Default for FootballOptions {
    fn default() -> Self {
        FootballOptions { minutes: 5, goals: 0, arena: 0 }
    }
}

impl FootballOptions {
    fn is_default(&self) -> bool {
        *self == FootballOptions::default()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ItemOptions {
    /// Words of [`ItemSet`] with spaces between them; `None` = [`ItemSet::USUAL`]. See [`ItemOptions::on_track`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowed: Option<String>,
    /// Seconds until a box that was taken is there again.
    pub box_seconds: u8,
    /// On a track without boxes every such checkpoint gives an item.
    pub checkpoints: u8,
}

impl Default for ItemOptions {
    fn default() -> Self {
        ItemOptions { allowed: None, box_seconds: 5, checkpoints: 1 }
    }
}

impl ItemOptions {
    fn listed(&self) -> Option<ItemSet> {
        self.allowed.as_deref().filter(|w| w.len() <= MAX_WORDS).and_then(|w| ItemSet::parse(w).ok())
    }

    /// The usual items if the list cannot be read.
    pub fn item_set(&self) -> ItemSet {
        self.listed().unwrap_or(ItemSet::USUAL)
    }

    pub fn allow(&mut self, set: ItemSet) {
        self.allowed = (set != ItemSet::USUAL).then(|| set.to_string());
    }

    /// What is dealt on a track with this list of its own. Nobody chose: the track decides.
    pub fn on_track(&self, track: ItemSet) -> ItemSet {
        match self.listed() {
            Some(chosen) => chosen.and(track),
            None if track == ItemSet::ALL => ItemSet::USUAL,
            None => track,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PortalOptions {
    /// How far away a player can place a portal (m), 0: as far as they see.
    pub distance: u16,
    /// Cars only go through the portals of their own player and those of the track.
    pub own_only: bool,
}

impl PortalOptions {
    pub fn reach(&self) -> f32 {
        if self.distance == 0 { f32::INFINITY } else { f32::from(self.distance) }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CoopOptions {
    /// After so many respawns without getting on, gates open for a player and fields for everyone; 0 = never.
    pub help_after: u8,
}

impl Default for CoopOptions {
    fn default() -> Self {
        CoopOptions { help_after: 3 }
    }
}

/// In percent, see `tmf_collide::Tuning`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CollisionOptions {
    /// Share of the closing speed the cars bounce back with.
    pub bounce: u8,
    /// How much of the real spin a hit gives.
    pub spin: u8,
}

impl Default for CollisionOptions {
    fn default() -> Self {
        CollisionOptions { bounce: 25, spin: 35 }
    }
}

impl CoopOptions {
    /// `None` = never.
    pub fn limit(&self) -> Option<u32> {
        (self.help_after > 0).then_some(u32::from(self.help_after))
    }
}

impl Options {
    /// Every value within its limits.
    #[must_use]
    pub fn cleaned(mut self) -> Options {
        // A list that names the usual ones stays a list: the checksum of a race goes over the words.
        self.items.allowed = self.items.listed().map(|s| s.to_string());
        self.items.box_seconds = self.items.box_seconds.clamp(1, 60);
        self.items.checkpoints = self.items.checkpoints.clamp(1, 20);
        self.portal.distance = self.portal.distance.min(MAX_DISTANCE);
        self.coop.help_after = self.coop.help_after.min(100);
        self.collision.bounce = self.collision.bounce.min(100);
        self.collision.spin = self.collision.spin.min(100);
        self.football.minutes = self.football.minutes.min(60);
        self.football.goals = self.football.goals.min(50);
        self.football.arena = self.football.arena.min(2);
        self
    }

    pub fn is_default(&self) -> bool {
        *self == Options::default()
    }
}

impl RaceModes {
    pub fn has(&self, mode: &str) -> bool {
        self.modes.iter().any(|m| m == mode)
    }

    pub fn set(&mut self, mode: &str, on: bool) {
        self.modes.retain(|m| m != mode);
        if on {
            self.modes.push(mode.to_string());
        }
    }

    /// Of a file or a stranger: every value within its limits.
    #[must_use]
    pub fn cleaned(mut self) -> RaceModes {
        self.modes.retain(|m| (1..=MAX_MODE_NAME).contains(&m.len()));
        self.modes.truncate(MAX_MODES);
        RaceModes { modes: self.modes, options: self.options.cleaned() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::items::Item;

    #[test]
    fn values_out_of_their_limits_are_pulled_in() {
        let o = Options {
            items: ItemOptions { allowed: Some("anvil".into()), box_seconds: 0, checkpoints: 0 },
            portal: PortalOptions { distance: 60_000, own_only: true },
            coop: CoopOptions { help_after: 255 },
            collision: CollisionOptions { bounce: 200, spin: 101 },
            football: FootballOptions { minutes: 255, goals: 255, arena: 255 },
        }
        .cleaned();
        assert_eq!((o.items.allowed, o.items.box_seconds, o.items.checkpoints), (None, 1, 1));
        assert_eq!((o.portal.distance, o.portal.own_only, o.coop.help_after), (1000, true, 100));
        assert_eq!((o.collision.bounce, o.collision.spin), (100, 100));
        assert_eq!((o.football.minutes, o.football.goals, o.football.arena), (60, 50, 2));
        assert!(Options::default().cleaned().is_default());
        let many = RaceModes { modes: vec!["x".into(); 99], ..Default::default() };
        assert_eq!(many.cleaned().modes.len(), MAX_MODES);
    }

    #[test]
    fn the_list_of_items_goes_there_and_back() {
        let mut i = ItemOptions::default();
        assert_eq!(i.item_set(), ItemSet::USUAL);
        i.allow(ItemSet::NONE.with(Item::Oil).with(Item::Boost));
        assert_eq!(i.allowed.as_deref(), Some("boost oil"));
        assert!(i.item_set().has(Item::Oil) && !i.item_set().has(Item::Dart));
        i.allow(ItemSet::NONE);
        assert!(i.item_set().is_empty(), "none at all is a choice too");
        i.allow(ItemSet::ALL);
        assert_eq!(i.item_set(), ItemSet::ALL);
        i.allow(ItemSet::USUAL);
        assert_eq!(i, ItemOptions::default());
    }

    #[test]
    fn a_track_that_asks_for_rare_items_gets_them() {
        let track = ItemSet::NONE.with(Item::Winch).with(Item::Oil);
        let mut i = ItemOptions::default();
        assert_eq!((i.on_track(ItemSet::ALL), i.on_track(track)), (ItemSet::USUAL, track));
        i.allow(ItemSet::NONE.with(Item::Oil).with(Item::Boost));
        assert_eq!(i.on_track(track), ItemSet::NONE.with(Item::Oil), "a choice cuts the list of the track");
    }

    #[test]
    fn a_list_of_the_usual_items_is_kept_word_for_word() {
        let words = ItemSet::USUAL.to_string();
        let o = Options { items: ItemOptions { allowed: Some(words.clone()), ..Default::default() }, ..Default::default() };
        assert_eq!(o.cleaned().items.allowed, Some(words));
    }
}
