//! The page on which the tracks of a split-screen cup are chosen before it starts: a cup as a whole
//! (`tmf_library::cups`, also made in the launcher), by hand in the order to drive, at random from a list, or one by one
//! after every race. Built like the page of a network game (`screens::network_lobby`). An addition.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use tmf_audio::UiSound;
use tmf_library::cups::{self, Cup, Folders};
use tmf_menu::screens::{self, Screen};
use tmf_mp::cup::PointRule;
use tmf_mp::flow::GridOrder;

use super::menu_net::{RACES, after, turn};
use super::{Catalog, MenuFront, PAGE, Request};

pub(super) const CUP_FRAME: &str = "FrameSplitCup";
/// Choice of the next track between two races.
pub(super) const NEXT_FRAME: &str = "FrameSplitCupNext";
/// Chosen tracks named under the lines of the page.
const NAMED: usize = 5;

#[derive(Clone, Debug, PartialEq)]
struct Track {
    path: PathBuf,
    title: String,
}

impl Track {
    fn is(&self, path: &Path) -> bool {
        self.path == path || cups::path_key(&self.path) == cups::path_key(path)
    }
}

/// How the tracks of a cup are chosen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Way {
    #[default]
    Hand,
    Random,
    /// The next one after every race.
    Each,
}

impl Way {
    fn text(self) -> &'static str {
        match self {
            Way::Hand => "by hand",
            Way::Random => "random",
            Way::Each => "after each race",
        }
    }
}

/// The choice that is open: the tracks driven so far in this cup, and its races.
#[derive(Default)]
struct Next {
    driven: Vec<PathBuf>,
    races: u32,
    page: usize,
    /// Card marked by the first click; the next one on it starts, as on the campaign pages.
    marked: Option<usize>,
    asking: bool,
}

#[derive(Default)]
pub(super) struct CupMenu {
    /// Name (shown as it is) and tracks.
    lists: Vec<(String, Vec<Track>)>,
    list: usize,
    page: usize,
    way: Way,
    next: Next,
    /// By hand, in the order to drive.
    chosen: Vec<Track>,
    cups: Vec<Cup>,
    /// The one in `chosen`; `None`: an own choice.
    cup: Option<usize>,
    /// Names of its tracks that cannot be driven here.
    missing: Vec<String>,
}

impl CupMenu {
    fn tracks(&self) -> &[Track] {
        self.lists.get(self.list).map_or(&[], |(_, t)| t)
    }

    fn pages(&self) -> usize {
        self.tracks().len().div_ceil(screens::PLAYER_PAGE).max(1)
    }

    /// Puts a track at the end of the chosen ones, or takes it out.
    fn choose(&mut self, index: usize) {
        let Some(t) = self.tracks().get(index).cloned() else { return };
        self.way = Way::Hand;
        self.no_cup();
        match self.chosen.iter().position(|c| c.is(&t.path)) {
            Some(i) => drop(self.chosen.remove(i)),
            None if self.chosen.len() < usize::from(tmf_mp::admin::MAX_RACES) => self.chosen.push(t),
            None => {}
        }
    }

    /// The chosen tracks stay, as an own choice.
    fn no_cup(&mut self) {
        self.cup = None;
        self.missing.clear();
    }

    /// The next cup, after the last one none. `find`: its track, if it can be driven here.
    fn next_cup(&mut self, find: impl Fn(&Cup, &cups::CupTrack) -> Option<Track>) {
        let next = Some(self.cup.map_or(0, |i| i + 1)).filter(|i| *i < self.cups.len());
        self.no_cup();
        (self.way, self.cup) = (Way::Hand, next);
        self.chosen.clear();
        let Some(c) = self.cup.map(|i| &self.cups[i]) else { return };
        for t in &c.tracks {
            match find(c, t) {
                Some(t) if self.chosen.iter().any(|o| o.is(&t.path)) => {}
                Some(t) => self.chosen.push(t),
                None => self.missing.push(if t.name.is_empty() { t.file.clone() } else { t.name.clone() }),
            }
        }
    }

    /// Instead of the laps set for the match.
    fn laps(&self) -> Option<u32> {
        self.cups.get(self.cup?)?.laps
    }

    /// The tracks to drive. `next`: random numbers.
    fn drawn(&self, races: usize, next: impl FnMut() -> u64) -> Vec<PathBuf> {
        let random = self.way == Way::Random;
        let from: Vec<PathBuf> = if random { self.tracks() } else { &self.chosen[..] }.iter().map(|t| t.path.clone()).collect();
        if random { draw(&from, races, next) } else { from }
    }
}

/// `count` of `all` in random order. None comes again before all had their turn.
fn draw(all: &[PathBuf], count: usize, mut next: impl FnMut() -> u64) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut left: Vec<&PathBuf> = Vec::new();
    while out.len() < count && !all.is_empty() {
        if left.is_empty() {
            left.extend(all);
        }
        let i = (next() % left.len() as u64) as usize;
        out.push(left.swap_remove(i).clone());
    }
    out
}

/// "A01-Race" for `A01-Race.Challenge.Gbx`.
fn file_title(p: &Path) -> String {
    let name = p.file_name().unwrap_or_default().to_string_lossy();
    name.split_once('.').map_or(name.as_ref(), |(n, _)| n).to_string()
}

fn order_text(o: GridOrder) -> &'static str {
    match o {
        GridOrder::Reverse => "last one first",
        GridOrder::Standings => "leader first",
        GridOrder::Joined => "by player number",
    }
}

impl MenuFront {
    pub(super) fn open_cup_page(&mut self, catalog: &Catalog) {
        self.nav.stack.push(CUP_FRAME.into());
        self.load_playlists(catalog);
        let names: HashMap<&Path, &str> = catalog.library().maps().iter().map(|m| (Path::new(&m.file.path), m.name_clean.as_str())).collect();
        let named = |p: &PathBuf| Track { path: p.clone(), title: names.get(p.as_path()).map_or_else(|| file_title(p), |n| n.to_string()) };
        let mut lists: Vec<(String, Vec<Track>)> = Vec::new();
        if !self.anonymous {
            let drives = |m: &&tmf_library::MapEntry| m.map_type == tmf_library::MapType::Race && self.entitlement.allows_environment(m.environment.name());
            let mut own: Vec<Track> = catalog.library().maps().iter().filter(drives).map(|m| Track { path: PathBuf::from(&m.file.path), title: m.name_clean.clone() }).collect();
            own.sort_by_cached_key(|t| t.title.to_lowercase());
            lists.push((self.translate("My tracks"), own));
        }
        if self.addons.has("track3d") {
            let models = tmf_paths::tracks3d_dir().map(|d| tmf_track3d::library::list(&d)).unwrap_or_default();
            lists.insert(0, (self.translate("3D tracks"), models.into_iter().filter(|e| e.finished).map(|e| Track { path: e.file(), title: e.name }).collect()));
        }
        lists.extend(self.playlists.iter().map(|p| (p.name.clone(), p.tracks.iter().map(&named).collect())));
        lists.retain(|(_, t)| !t.is_empty());
        // The list and the choice of the last cup stay, without the tracks that are gone.
        let last = self.cup.lists.get(self.cup.list).map(|(n, _)| n.clone());
        self.cup.list = last.and_then(|n| lists.iter().position(|(l, _)| *l == n)).unwrap_or(0);
        self.cup.lists = lists;
        self.cup.chosen.retain(|t| t.path.is_file());
        let own = tmf_paths::cups_dir().filter(|_| !self.anonymous).map(|d| cups::list(&d).0).unwrap_or_default();
        let last = self.cup.cup.and_then(|i| self.cup.cups.get(i).cloned());
        self.cup.cups = cups::shipped().into_iter().chain(own).collect();
        // One that was changed meanwhile is only an own choice.
        self.cup.cup = last.and_then(|c| self.cup.cups.iter().position(|o| *o == c));
        if self.cup.cup.is_none() {
            self.cup.missing.clear();
        }
        self.cup.page = self.cup.page.min(self.cup.pages() - 1);
        self.build(catalog);
    }

    /// The track of a cup, if it is here and this player can drive it.
    fn cup_track(&self, folders: &Folders, catalog: &Catalog, c: &Cup, t: &cups::CupTrack) -> Option<Track> {
        let path = folders.find(c, t, |uid| catalog.track_by_uid(uid))?;
        if path.is_dir() {
            let d = tmf_track3d::library::load_draft(&path).ok().filter(|d| d.start.is_some() && d.finish.is_some())?;
            let e = tmf_track3d::library::Entry { dir: path, name: d.settings.name, credit: None, finished: true };
            return self.addons.has("track3d").then(|| Track { path: e.file(), title: e.name });
        }
        let meta = tmf_library::FileMeta { path: path.to_str()?.into(), size: 0, mtime_ns: 0 };
        let tmf_library::Record::Map(m) = tmf_library::read_record(meta) else { return None };
        let drives = m.map_type == tmf_library::MapType::Race && self.entitlement.allows_environment(m.environment.name());
        drives.then_some(Track { path, title: m.name_clean })
    }

    /// Everybody has items in this cup.
    fn cup_items(&self) -> bool {
        crate::experiment::picked(&self.addons, &self.race_modes.split, tmf_mp::game::Play::Cup).contains(&"items")
    }

    pub(super) fn cup_screen(&self) -> Option<Screen> {
        let c = &self.cup;
        let first = c.page * screens::PLAYER_PAGE;
        let hand = c.way == Way::Hand;
        let number = |t: &Track| c.chosen.iter().position(|o| o.is(&t.path)).filter(|_| hand);
        let mut rows = vec![
            ("Cup:", c.cup.and_then(|i| c.cups.get(i)).map_or_else(|| self.translate("own choice"), |o| if o.dir.is_none() { self.translate(&o.name) } else { o.name.clone() })),
            ("List:", c.lists.get(c.list).map_or_else(|| self.translate("none"), |(n, _)| n.clone())),
            ("Tracks:", self.translate(c.way.text())),
        ];
        rows.push(("Start order:", self.translate(order_text(self.split_mode.order))));
        let points = self.split_mode.points.meant(self.cup_items());
        rows.push(("Points:", self.translate(if points == PointRule::Kart { "Kart (15, 12, 10 ...)" } else { "as in the game (10, 6, 4 ...)" })));
        if !hand {
            rows.push(("Races:", self.split_mode.races.to_string()));
        }
        let mut notes: Vec<String> = if !hand { Vec::new() } else { c.chosen.iter().take(NAMED).enumerate().map(|(i, t)| format!("{}. {}", i + 1, t.title)).collect() };
        if hand && c.chosen.len() > NAMED {
            notes.push(format!("... ({})", c.chosen.len()));
        }
        if let Some(n) = c.laps() {
            notes.push(format!("{} {n}", self.translate("Laps:")));
        }
        if !c.missing.is_empty() {
            let more = if c.missing.len() > 2 { format!(", ... ({})", c.missing.len()) } else { String::new() };
            notes.push(format!("{} {}{more}", self.translate("Not here:"), c.missing.iter().take(2).cloned().collect::<Vec<_>>().join(", ")));
        }
        let v = screens::LobbyValues {
            title: "Split screen",
            list: "Choose the tracks",
            server: self.translate("Tracks of the cup"),
            targets: ((0..rows.len()).collect(), Vec::new(), true),
            rows,
            notes,
            players: c.tracks().iter().skip(first).take(screens::PLAYER_PAGE).map(|t| number(t).map_or_else(|| t.title.clone(), |i| format!("{}. {}", i + 1, t.title))).collect(),
            total: c.tracks().len(),
            page: (c.page as u32 + 1, c.pages() as u32),
            cards: [Some(("Start", "Launch")), None],
            more: Vec::new(),
            back: "Back",
        };
        let mut s = screens::network_lobby(&self.data.as_ref()?.set, &v)?;
        screens::mode_header(&mut s, "Split screen", "Inputs");
        s.runtime.set("/LabelTitle", "Cup");
        Some(s)
    }

    pub(super) fn cup_control(&mut self, base: &str, index: Option<usize>, catalog: &Catalog) -> Vec<Request> {
        let first = self.cup.page * screens::PLAYER_PAGE;
        match base {
            "EntryLobby0" => {
                let folders = Folders::of(self.packs_dir.as_deref());
                let mut cup = std::mem::take(&mut self.cup);
                cup.next_cup(|c, t| self.cup_track(&folders, catalog, c, t));
                self.cup = cup;
            }
            "EntryLobby1" if !self.cup.lists.is_empty() => (self.cup.list, self.cup.page) = ((self.cup.list + 1) % self.cup.lists.len(), 0),
            "EntryLobby2" => {
                self.cup.way = after(&[Way::Hand, Way::Random, Way::Each], self.cup.way);
                self.cup.no_cup();
            }
            "EntryLobby3" => self.split_mode.order = after(&[GridOrder::Reverse, GridOrder::Standings, GridOrder::Joined], self.split_mode.order),
            "EntryLobby4" => self.split_mode.points = self.split_mode.points.other(self.cup_items()),
            "EntryLobby5" => self.split_mode.races = u32::from(after(&RACES, u8::try_from(self.split_mode.races).unwrap_or(0))),
            "GridPlayers" => {
                if let Some(i) = index {
                    self.cup.choose(first + i);
                }
            }
            b if b.ends_with("Page") => self.cup.page = turn(self.cup.page, self.cup.pages(), b),
            "CardRefresh" if self.cup.way == Way::Each => {
                if self.cup.tracks().is_empty() {
                    self.show_note("There are no tracks to choose from.", catalog);
                } else {
                    self.open_next_track(Vec::new(), self.split_mode.races, catalog);
                }
                return Vec::new();
            }
            "CardRefresh" => {
                let tracks = self.cup.drawn(self.split_mode.races as usize, tmf_mp::crypto::random_id);
                if tracks.is_empty() {
                    let none = self.cup.way == Way::Random || self.cup.lists.is_empty();
                    self.show_note(if none { "There are no tracks to choose from." } else { "Choose at least one track." }, catalog);
                    return Vec::new();
                }
                let mut setup = self.cup_setup();
                setup.mode.races = tracks.len() as u32;
                if let Some(n) = self.cup.laps() {
                    setup.mode.rules.rounds_forced_laps = n;
                }
                return vec![Request::SplitCup { tracks, setup, each: false }];
            }
            _ => return Vec::new(),
        }
        self.net_rebuild(catalog);
        Vec::new()
    }

    /// The match as it is set up, for a cup that starts now.
    fn cup_setup(&mut self) -> crate::split::Setup {
        self.save_party();
        self.raced = true;
        self.sounds.push(UiSound::StartChallenge);
        let mut setup = self.split_setup();
        setup.mode.points = setup.mode.points.meant(self.cup_items());
        setup
    }

    /// The choice of the next track, before the first race and after the table of every one but the last.
    pub fn open_next_track(&mut self, driven: Vec<PathBuf>, races: u32, catalog: &Catalog) {
        if let Some(k) = self.nav.stack.iter().position(|f| f == CUP_FRAME) {
            self.nav.stack.truncate(k + 1);
        }
        self.cup.next = Next { driven, races, page: self.cup.next.page, ..Default::default() };
        self.nav.stack.push(NEXT_FRAME.into());
        self.build(catalog);
    }

    pub(super) fn cup_next_screen(&mut self) -> Option<Screen> {
        self.cup.next.asking = false;
        self.cup.next.marked = None;
        let pages = self.cup.tracks().len().div_ceil(PAGE).max(1);
        self.cup.next.page = self.cup.next.page.min(pages - 1);
        let shown: Vec<Track> = self.cup.tracks().iter().skip(self.cup.next.page * PAGE).take(PAGE).cloned().collect();
        let driven = &self.cup.next.driven;
        let title = |t: &Track| driven.iter().position(|d| t.is(d)).map_or_else(|| t.title.clone(), |i| format!("{}. {}", i + 1, t.title));
        let titles: Vec<String> = shown.iter().map(title).collect();
        let tracks: Vec<screens::TrackEntry> =
            shown.iter().zip(titles).map(|(t, name)| screens::TrackEntry { name, thumbnail: self.thumbnail(&t.path), ..Default::default() }).collect();
        let n = &self.cup.next;
        let list = self.cup.lists.get(self.cup.list).map_or("", |(n, _)| n.as_str());
        let race = format!("{} {} / {}", self.translate("|Net|Race"), n.driven.len() + 1, n.races);
        screens::cup_next(&self.data.as_ref()?.set, &race, list, &tracks, (n.page + 1, pages))
    }

    pub(super) fn cup_next_control(&mut self, base: &str, index: Option<usize>, catalog: &Catalog) -> Vec<Request> {
        if self.cup.next.asking {
            if base == "ButtonYes" {
                self.nav.stack.pop();
            }
            self.build(catalog);
            return Vec::new();
        }
        match base {
            screens::CUP_LIST_CARD => (self.cup.list, self.cup.next.page) = ((self.cup.list + 1) % self.cup.lists.len().max(1), 0),
            "ButtonPrev" => self.cup.next.page = self.cup.next.page.saturating_sub(1),
            "ButtonNext" => self.cup.next.page += 1,
            "GridChallenges" => {
                let Some((i, t)) = index.and_then(|i| Some((i, self.cup.tracks().get(self.cup.next.page * PAGE + i)?.path.clone()))) else { return Vec::new() };
                let old = self.cup.next.marked.replace(i);
                if old == Some(i) {
                    self.nav.stack.pop();
                    let first = self.cup.next.driven.is_empty();
                    self.build(catalog);
                    let setup = self.cup_setup();
                    return vec![if first { Request::SplitCup { tracks: vec![t], setup, each: true } } else { Request::SplitCupNext(t) }];
                }
                if let Some(s) = self.screen.as_mut() {
                    if let Some(o) = old {
                        s.runtime.selected.remove(&format!("GridChallenges#{o}"));
                    }
                    s.runtime.selected.insert(format!("GridChallenges#{i}"));
                    self.dirty = true;
                }
                return Vec::new();
            }
            _ => return Vec::new(),
        }
        self.net_rebuild(catalog);
        Vec::new()
    }

    /// Going back between two races ends the cup: asks first. `false`: nothing to lose.
    pub(super) fn ask_end_of_cup(&mut self) -> bool {
        if self.cup.next.driven.is_empty() || self.cup.next.asking {
            return false;
        }
        let ask = self.data.as_ref().and_then(|d| screens::ask_yes_no(&d.set, "End the cup?"));
        let (Some(mut s), Some(ask)) = (self.screen.clone(), ask) else { return false };
        s.overlay_screen(ask);
        self.show(s);
        self.cup.next.asking = true;
        self.sounds.push(UiSound::DialogShown);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu(n: usize) -> CupMenu {
        let tracks = (0..n).map(|i| Track { path: PathBuf::from(format!("{i}.gbx")), title: i.to_string() }).collect();
        CupMenu { lists: vec![("list".into(), tracks)], ..Default::default() }
    }

    #[test]
    fn tracks_chosen_by_hand_are_driven_in_that_order() {
        let mut c = menu(5);
        for i in [3, 1, 3, 4, 9, 3] {
            c.choose(i);
        }
        assert_eq!(c.drawn(8, || 0), ["1.gbx", "4.gbx", "3.gbx"].map(PathBuf::from));
        (0..100).for_each(|_| c.chosen.push(c.chosen[0].clone()));
        let full = c.chosen.len();
        c.choose(0);
        assert_eq!(c.chosen.len(), full, "no more than a cup can have");
    }

    #[test]
    fn random_tracks_come_once_before_any_comes_again() {
        let mut c = menu(4);
        c.way = Way::Random;
        let mut n = 7u64;
        let mut next = || {
            n = n.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            n >> 33
        };
        let d = c.drawn(10, &mut next);
        assert_eq!(d.len(), 10);
        for part in d.chunks(4) {
            let mut p = part.to_vec();
            p.sort();
            p.dedup();
            assert_eq!(p.len(), part.len());
        }
        assert!(menu(0).drawn(3, || 0).is_empty());
        assert_eq!(c.drawn(2, &mut next).len(), 2);
    }

    #[test]
    fn a_cup_is_chosen_as_a_whole() {
        let mut c = menu(5);
        c.way = Way::Random;
        c.cups = cups::shipped();
        c.cups[0].laps = Some(3);
        let find = |_: &Cup, t: &cups::CupTrack| (!t.file.contains("C05")).then(|| Track { path: PathBuf::from(&t.file), title: t.name.clone() });
        c.next_cup(find);
        assert_eq!((c.cup, c.way, c.laps(), c.drawn(9, || 0).len()), (Some(0), Way::Hand, Some(3), 3), "one race for every track that is here");
        assert_eq!(c.missing, ["C05-Endurance"]);
        // Another track makes it an own choice, with the laps of the match.
        c.choose(2);
        assert_eq!((c.cup, c.laps(), c.chosen.len(), c.missing.len()), (None, None, 4, 0));
        for i in 0..c.cups.len() {
            c.next_cup(find);
            assert_eq!(c.cup, Some(i));
        }
        c.next_cup(find);
        assert!(c.cup.is_none() && c.chosen.is_empty());
        c.next_cup(find);
        assert_eq!(c.cup, Some(0));
    }

    #[test]
    fn a_track_of_a_cup_is_the_one_in_the_list_however_it_is_written() {
        let t = |p: &str| Track { path: PathBuf::from(p), title: String::new() };
        assert!(t("x/Red/D01-endurance.Challenge.Gbx").is(Path::new("x\\Red\\D01-Endurance.Challenge.Gbx")));
        assert!(!t("x/Red/D01-endurance.Challenge.Gbx").is(Path::new("x/Red/D02-Race.Challenge.Gbx")));
    }

    #[test]
    fn titles_of_files() {
        assert_eq!(file_title(Path::new("x/A01-Race.Challenge.Gbx")), "A01-Race");
    }
}
