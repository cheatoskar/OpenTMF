//! Cups in split screen are an addition of the program with mods: no page leads here.

use std::path::{Path, PathBuf};

use tmf_library::MapEntry;
use tmf_menu::screens::Screen;

use super::{Catalog, MenuFront, Request};

pub(super) const CUP_FRAME: &str = "FrameSplitCup";
pub(super) const NEXT_FRAME: &str = "FrameSplitCupNext";

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Pick {
    Chosen,
    Next,
}

#[derive(Default)]
pub(super) struct Listing<'a> {
    pub path: String,
    pub up: Option<PathBuf>,
    pub folders: Vec<((String, PathBuf), Vec<&'a MapEntry>)>,
    pub maps: Vec<&'a MapEntry>,
}

#[derive(Default)]
pub(super) struct CupMenu;

impl CupMenu {
    pub(super) fn has(&self, _: &Path) -> bool {
        false
    }
}

impl MenuFront {
    pub(super) fn open_cup_page(&mut self, _: &Catalog) {}

    pub(super) fn cup_screen(&mut self) -> Option<Screen> {
        None
    }

    pub(super) fn cup_control(&mut self, _base: &str, _: Option<usize>, _: &Catalog) -> Vec<Request> {
        Vec::new()
    }

    /// The track browser is never open for a cup.
    pub(super) fn cup_pick(&self) -> Option<Pick> {
        None
    }

    pub(super) fn cup_drives(&self, _: &MapEntry) -> bool {
        false
    }

    pub(super) fn cup_lists(&self, _: &Path) -> bool {
        false
    }

    pub(super) fn cup_listing(&self, _: Option<&Path>) -> Listing<'_> {
        Listing::default()
    }

    pub(super) fn cup_browser(&mut self, _: &mut Screen, _: Pick, _: &[super::BrowseCard]) {}

    pub(super) fn cup_choose(&mut self, _: usize, _: &Catalog) {}

    pub(super) fn cup_start_next(&mut self, _: PathBuf, _: &Catalog) -> Vec<Request> {
        Vec::new()
    }

    pub fn open_next_track(&mut self, _driven: Vec<PathBuf>, _races: u32, _: &Catalog) {}

    pub(super) fn cup_next_screen(&mut self) -> Option<Screen> {
        None
    }

    pub(super) fn cup_next_control(&mut self, _base: &str, _: Option<usize>, _: &Catalog) -> Vec<Request> {
        Vec::new()
    }

    pub(super) fn ask_end_of_cup(&mut self) -> bool {
        false
    }
}
