//! Campaigns in folders of their own, which only the program with mods reads. The game's and those of the player's
//! `Tracks\Campaigns` are elsewhere (`menu`).

use std::path::{Path, PathBuf};

use tmf_modes::options::RaceModes;

use crate::records::RecordStore;

pub struct Campaign {
    pub id: String,
    pub tracks: Vec<Track>,
    never: Never,
}

pub struct Track {
    pub difficulty: usize,
    pub file: PathBuf,
}

/// No race is one of such a campaign.
#[derive(Clone, Debug, PartialEq)]
pub struct Race {
    pub campaign: String,
    pub track: PathBuf,
    pub play: RaceModes,
    pub players: usize,
    pub last: bool,
    never: Never,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Never {}

impl Race {
    pub fn of(_: &Campaign, _track: &Path) -> Option<Race> {
        None
    }

    pub fn modes(&self) -> std::iter::Empty<&str> {
        match self.never {}
    }
}

pub fn records(own: &RecordStore, _id: &str) -> RecordStore {
    own.clone()
}

pub fn load(_: &tmf_ui::addons::Addons) -> Vec<Campaign> {
    Vec::new()
}
