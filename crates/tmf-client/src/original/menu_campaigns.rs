//! The campaign pages show the game's campaigns and those of the player's `Tracks\Campaigns` only.

use super::*;
use crate::campaigns::{Campaign, Race};
use tmf_modes::options::RaceModes;

impl MenuFront {
    pub(super) fn own_entries(&self) -> std::iter::Empty<screens::CampaignEntry> {
        std::iter::empty()
    }

    pub(super) fn campaign_total_before(&self, _: &Race, _track: Option<&Path>, _old: u8, _: &Catalog) -> u32 {
        0
    }

    pub(super) fn start_campaign_track(&mut self, _: Race, _: &Catalog) -> Vec<Request> {
        Vec::new()
    }

    /// The mode of the split screen page.
    pub(super) fn split_play(&self) -> (crate::split_mode::Settings, RaceModes) {
        (self.split_mode, RaceModes::default())
    }

    pub(super) fn split_extra(&self) -> Vec<&'static str> {
        Vec::new()
    }

    pub(super) fn start_split_track(&mut self) -> Option<Vec<Request>> {
        None
    }

    pub(super) fn next_in_campaign(&mut self) -> Option<Race> {
        None
    }

    pub fn set_campaign_race(&mut self, _: Option<Race>) {}

    pub(super) fn shows_campaign(&self, _id: &str) -> bool {
        false
    }

    pub(super) fn forget_own_campaigns(&mut self) {}

    pub(super) fn own_campaign(&self, _: &screens::CampaignEntry) -> Option<&Campaign> {
        None
    }

    pub(super) fn medals_of(&self, _: &screens::CampaignEntry, maps: &[&tmf_library::MapEntry], catalog: &Catalog) -> Vec<tmf_rules::Medal> {
        catalog.medals(maps)
    }
}
