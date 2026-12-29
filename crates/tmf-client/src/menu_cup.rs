//! The page on which the tracks of a split-screen cup are chosen before it starts: a cup as a whole
//! (`tmf_library::cups`, also made in the launcher), by hand in the order to drive, at random from a list, or one by one
//! after every race. Built like the page of a network game (`screens::network_lobby`). An addition.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use tmf_audio::UiSound;
use tmf_library::MapEntry;
use tmf_library::cups::{self, Cup, Folders};
use tmf_menu::screens::{self, Screen};
use tmf_mp::cup::PointRule;
use tmf_mp::flow::GridOrder;

use super::menu_net::{RACES, after, turn};
use super::{Catalog, MenuFront, PAGE, Request};

pub(super) const CUP_FRAME: &str = "FrameSplitCup";
/// Choice of the next track between two races.
pub(super) const NEXT_FRAME: &str = "FrameSplitCupNext";
/// Folders of the track browser that are none on the disk, only while it chooses for a cup.
const MODELS: &str = "<3D tracks>";
const SERIES: &str = "<track lists>";
/// Tracks a cup has at most.
const MOST: usize = tmf_mp::admin::MAX_RACES as usize;
/// So many are not taken out at once without a question.
const ASK_FROM: usize = 3;

/// What the track browser chooses for a cup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pick {
    /// Tracks in the order to drive.
    Chosen,
    /// The track of the next race, which then starts.
    Next,
}

/// What one of its folders shows that the library does not have.
#[derive(Default)]
pub(super) struct Listing<'a> {
    pub path: String,
    pub up: Option<PathBuf>,
    /// With all tracks below them.
    pub folders: Vec<((String, PathBuf), Vec<&'a MapEntry>)>,
    pub maps: Vec<&'a MapEntry>,
}

/// The rows of the page.
#[derive(Clone, Copy, PartialEq)]
enum Row {
    Cup,
    Way,
    Order,
    Points,
    /// Where random tracks and those of the next race come from.
    List,
    Races,
}

const MODELS_TITLE: &str = "3D tracks";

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
    /// The one with its picture on the page.
    marked: usize,
    /// Asked whether all of them shall go.
    clearing: bool,
    cups: Vec<Cup>,
    /// The one in `chosen`; `None`: an own choice.
    cup: Option<usize>,
    /// Names of its tracks that cannot be driven here.
    missing: Vec<String>,
    /// Folder, flat view and page of the browser when it was last open.
    place: (Option<PathBuf>, bool, usize),
    /// The game's own tracks, read once.
    game: Vec<MapEntry>,
    /// The first of `lists` are 3D tracks.
    models: bool,
    /// The tracks of `lists`, without the player's own ones.
    series: Vec<(String, Vec<MapEntry>)>,
}

impl CupMenu {
    fn rows(&self) -> Vec<Row> {
        let mut rows = vec![Row::Cup, Row::Way, Row::Order, Row::Points];
        match self.way {
            Way::Hand => {}
            Way::Random | Way::Each => rows.extend([Row::List, Row::Races]),
        }
        rows
    }

    pub(super) fn has(&self, path: &Path) -> bool {
        self.chosen.iter().any(|c| c.is(path))
    }

    fn tracks(&self) -> &[Track] {
        self.lists.get(self.list).map_or(&[], |(_, t)| t)
    }

    fn pages(&self) -> usize {
        let rows = if self.way == Way::Hand { self.chosen.len() } else { self.tracks().len() };
        rows.div_ceil(screens::PLAYER_PAGE).max(1)
    }

    /// Puts a track at the end of the chosen ones, or takes it out. `false`: the cup is full.
    fn choose(&mut self, t: Track) -> bool {
        let at = self.chosen.iter().position(|c| c.is(&t.path));
        if at.is_none() && self.chosen.len() >= MOST {
            return false;
        }
        self.no_cup();
        match at {
            Some(i) => self.remove(i),
            None => {
                self.chosen.push(t);
                self.marked = self.chosen.len() - 1;
            }
        }
        true
    }

    fn clear(&mut self) {
        self.no_cup();
        self.chosen.clear();
        (self.marked, self.page) = (0, 0);
    }

    fn remove(&mut self, i: usize) {
        if i < self.chosen.len() {
            self.no_cup();
            self.chosen.remove(i);
            if self.marked > i || self.marked >= self.chosen.len() {
                self.marked = self.marked.saturating_sub(1);
            }
            self.page = self.page.min(self.pages() - 1);
        }
    }

    /// One place forward or back; the page goes with it. Its new place.
    fn shift(&mut self, i: usize, back: bool) -> usize {
        let to = if back { i + 1 } else { i.wrapping_sub(1) };
        if i >= self.chosen.len() || to >= self.chosen.len() {
            return i;
        }
        self.no_cup();
        self.chosen.swap(i, to);
        (self.marked, self.page) = (to, to / screens::PLAYER_PAGE);
        to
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
        (self.marked, self.page) = (0, 0);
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

/// A 3D track as an entry of the browser.
fn model_entry(t: &Track) -> MapEntry {
    MapEntry {
        file: tmf_library::FileMeta { path: t.path.to_string_lossy().into_owned(), size: 0, mtime_ns: 0 },
        uid: String::new(),
        name_raw: t.title.replace('$', "$$"),
        name_clean: t.title.clone(),
        environment: tmf_library::Environment::Unknown,
        author: String::new(),
        map_type: tmf_library::MapType::Race,
        laps: 0,
        bronze_ms: None,
        silver_ms: None,
        gold_ms: None,
        author_ms: None,
        author_score: None,
        thumbnail: None,
        own_blocks: false,
    }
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
        if self.addons.unlocks("track3d") {
            let models = tmf_paths::tracks3d_dir().map(|d| tmf_track3d::library::list(&d)).unwrap_or_default();
            lists.insert(0, (self.translate(MODELS_TITLE), models.into_iter().filter(|e| e.finished).map(|e| Track { path: e.file(), title: e.name }).collect()));
        }
        lists.extend(self.playlists.iter().map(|p| (p.name.clone(), p.tracks.iter().map(&named).collect())));
        lists.retain(|(_, t)| !t.is_empty());
        self.cup.models = lists.first().is_some_and(|(n, _)| *n == self.translate(MODELS_TITLE));
        self.cup.series.clear();
        // The list and the choice of the last cup stay, without the tracks that are gone.
        let last = self.cup.lists.get(self.cup.list).map(|(n, _)| n.clone());
        self.cup.list = last.and_then(|n| lists.iter().position(|(l, _)| *l == n)).unwrap_or(0);
        self.cup.lists = lists;
        self.cup.chosen.retain(|t| t.path.is_file());
        self.cup.marked = self.cup.marked.min(self.cup.chosen.len().saturating_sub(1));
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
            return self.addons.unlocks("track3d").then(|| Track { path: e.file(), title: e.name });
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

    pub(super) fn cup_screen(&mut self) -> Option<Screen> {
        self.cup.clearing = false;
        let picture = self.cup.chosen.get(self.cup.marked).filter(|_| self.cup.way == Way::Hand).map(|t| t.path.clone()).and_then(|p| self.thumbnail(&p));
        let c = &self.cup;
        let first = c.page * screens::PLAYER_PAGE;
        let hand = c.way == Way::Hand;
        let points = self.split_mode.points.meant(self.cup_items());
        let rows: Vec<_> = c
            .rows()
            .into_iter()
            .map(|r| match r {
                Row::Cup => ("Cup:", c.cup.and_then(|i| c.cups.get(i)).map_or_else(|| self.translate("own choice"), |o| if o.dir.is_none() { self.translate(&o.name) } else { o.name.clone() })),
                Row::Way => ("Tracks:", self.translate(c.way.text())),
                Row::Order => ("Start order:", self.translate(order_text(self.split_mode.order))),
                Row::Points => ("Points:", self.translate(if points == PointRule::Kart { "Kart (15, 12, 10 ...)" } else { "as in the game (10, 6, 4 ...)" })),
                Row::List => ("List:", c.lists.get(c.list).map_or_else(|| self.translate("none"), |(n, _)| n.clone())),
                Row::Races => ("Races:", self.split_mode.races.to_string()),
            })
            .collect();
        let mut notes = Vec::new();
        if hand && c.chosen.is_empty() {
            notes.push(self.translate("|Cup|No tracks yet."));
        }
        if let Some(n) = c.laps() {
            notes.push(format!("{} {n}", self.translate("Laps:")));
        }
        if !c.missing.is_empty() {
            let more = if c.missing.len() > 2 { format!(", ... ({})", c.missing.len()) } else { String::new() };
            notes.push(format!("{} {}{more}", self.translate("Not here:"), c.missing.iter().take(2).cloned().collect::<Vec<_>>().join(", ")));
        }
        let from = if hand { &c.chosen[..] } else { c.tracks() };
        let title = |(i, t): (usize, &Track)| if hand { format!("{}. {}", i + 1, t.title) } else { t.title.clone() };
        let players: Vec<String> = from.iter().enumerate().skip(first).take(screens::PLAYER_PAGE).map(title).collect();
        let shown = players.len();
        let v = screens::LobbyValues {
            title: "Split screen",
            list: "Tracks",
            server: self.translate("Tracks of the cup"),
            targets: ((0..rows.len()).collect(), Vec::new(), hand),
            rows,
            notes,
            players,
            total: from.len(),
            page: (c.page as u32 + 1, c.pages() as u32),
            cards: [Some(("Start", "Launch")), hand.then_some((screens::CUP_CHOOSE, "Browse"))],
            more: Vec::new(),
            back: "Back",
        };
        let set = &self.data.as_ref()?.set;
        let mut s = screens::network_lobby(set, &v)?;
        screens::mode_header(&mut s, "Split screen", "Inputs");
        s.runtime.set("/LabelTitle", "Cup");
        if hand {
            screens::cup_order(&mut s, set, (first, shown, c.chosen.len()), MOST, Some(c.marked), picture);
        }
        Some(s)
    }

    pub(super) fn cup_control(&mut self, base: &str, index: Option<usize>, catalog: &Catalog) -> Vec<Request> {
        let at = index.map(|i| self.cup.page * screens::PLAYER_PAGE + i);
        let row = base.strip_prefix("EntryLobby").and_then(|n| n.parse::<usize>().ok()).and_then(|n| self.cup.rows().get(n).copied());
        let mut focus = None;
        if self.cup.clearing {
            if base != "ButtonYes" {
                self.build(catalog);
                return Vec::new();
            }
            self.cup.clear();
            self.net_rebuild(catalog);
            self.state.focus_id("CardCreate");
            return Vec::new();
        }
        match (base, row, at) {
            (_, Some(Row::Cup), _) => {
                let folders = Folders::of(self.packs_dir.as_deref());
                let mut cup = std::mem::take(&mut self.cup);
                cup.next_cup(|c, t| self.cup_track(&folders, catalog, c, t));
                self.cup = cup;
            }
            (_, Some(Row::Way), _) => {
                self.cup.way = after(&[Way::Hand, Way::Random, Way::Each], self.cup.way);
                self.cup.page = 0;
                self.cup.no_cup();
            }
            (_, Some(Row::Order), _) => self.split_mode.order = after(&[GridOrder::Reverse, GridOrder::Standings, GridOrder::Joined], self.split_mode.order),
            (_, Some(Row::Points), _) => self.split_mode.points = self.split_mode.points.other(self.cup_items()),
            (_, Some(Row::List), _) if !self.cup.lists.is_empty() => (self.cup.list, self.cup.page) = ((self.cup.list + 1) % self.cup.lists.len(), 0),
            (_, Some(Row::Races), _) => self.split_mode.races = u32::from(after(&RACES, u8::try_from(self.split_mode.races).unwrap_or(0))),
            ("GridPlayers", _, Some(i)) => self.cup.marked = i.min(self.cup.chosen.len().saturating_sub(1)),
            (screens::CUP_UP | screens::CUP_DOWN, _, Some(i)) => {
                let i = self.cup.shift(i, base == screens::CUP_DOWN);
                // At an end of the list only the other way is left.
                let button = match i {
                    0 => screens::CUP_DOWN,
                    _ if i + 1 == self.cup.chosen.len() => screens::CUP_UP,
                    _ => base,
                };
                focus = Some(format!("GridPlayers#{}/{button}", i % screens::PLAYER_PAGE));
            }
            (screens::CUP_REMOVE, _, Some(i)) => {
                self.cup.remove(i);
                let left = self.cup.chosen.len();
                focus = Some(match left {
                    0 => "CardCreate".into(),
                    _ => format!("GridPlayers#{}/{base}", i.min(left - 1) % screens::PLAYER_PAGE),
                });
            }
            (screens::CUP_CLEAR_CARD, ..) => {
                if self.cup.chosen.len() >= ASK_FROM && self.ask_clear() {
                    return Vec::new();
                }
                self.cup.clear();
                focus = Some("CardCreate".into());
            }
            ("CardCreate", ..) => {
                self.open_cup_browser(catalog);
                return Vec::new();
            }
            (b, ..) if b.ends_with("Page") => self.cup.page = turn(self.cup.page, self.cup.pages(), b),
            ("CardRefresh", ..) if self.cup.way == Way::Each => {
                if self.cup.tracks().is_empty() {
                    self.show_note("There are no tracks to choose from.", catalog);
                } else {
                    self.open_next_track(Vec::new(), self.split_mode.races, catalog);
                }
                return Vec::new();
            }
            ("CardRefresh", ..) => {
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
        if let Some(f) = focus {
            self.state.focus_id(&f);
        }
        Vec::new()
    }

    /// Set while the track browser is open for a cup.
    pub(super) fn cup_pick(&self) -> Option<Pick> {
        match &self.nav.stack[..] {
            [.., under, top] if top == "FramePlayChallenge2" && under == CUP_FRAME => Some(Pick::Chosen),
            [.., under, top] if top == "FramePlayChallenge2" && under == NEXT_FRAME => Some(Pick::Next),
            _ => None,
        }
    }

    /// The track browser, where it was left last.
    fn open_cup_browser(&mut self, catalog: &Catalog) {
        self.nav.stack.push("FramePlayChallenge2".into());
        if self.cup.game.is_empty() {
            self.cup.game = self.cup_game_tracks();
        }
        if self.cup.series.is_empty() {
            self.cup.series = self.cup_series(catalog);
        }
        (self.browse_dir, self.browse_flat, self.browse_page) = self.cup.place.clone();
        // A folder that is gone since.
        self.browse_dir.take_if(|d| !d.is_dir() && !d.starts_with(MODELS) && !d.starts_with(SERIES));
        self.browse_focus = None;
        self.build(catalog);
    }

    /// This player can drive a race on it.
    pub(super) fn cup_drives(&self, m: &MapEntry) -> bool {
        m.map_type == tmf_library::MapType::Race && self.entitlement.allows_environment(m.environment.name())
    }

    fn cup_campaigns(&self) -> Option<PathBuf> {
        self.game_tracks().map(|g| tmf_paths::child_ci(&g, "Campaigns"))
    }

    fn cup_game_tracks(&self) -> Vec<MapEntry> {
        fn below(dir: &Path, out: &mut Vec<PathBuf>) {
            let mut entries: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
            entries.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
            for p in entries {
                if p.is_dir() {
                    below(&p, out);
                } else if p.to_string_lossy().to_ascii_lowercase().ends_with(".challenge.gbx") {
                    out.push(p);
                }
            }
        }
        let Some(root) = self.cup_campaigns() else { return Vec::new() };
        let mut files = Vec::new();
        below(&root, &mut files);
        let playable = |p: &PathBuf| {
            let campaign = p.strip_prefix(&root).ok().and_then(|r| r.components().next()).map(|c| c.as_os_str().to_string_lossy().into_owned());
            // The empty tracks of the simple editor have no start.
            campaign.is_none_or(|c| super::playable_campaign(&self.entitlement, &c) && !c.eq_ignore_ascii_case("BaseEditorSimple"))
        };
        files.iter().filter(|p| playable(p)).filter_map(|p| super::menu_series::read_map(p)).filter(|m| self.cup_drives(m)).collect()
    }

    /// 3D tracks and the series as the browser shows them.
    fn cup_series(&self, catalog: &Catalog) -> Vec<(String, Vec<MapEntry>)> {
        let known: HashMap<String, &MapEntry> = self.cup.game.iter().chain(catalog.library().maps()).map(|m| (cups::path_key(m.file.path()), m)).collect();
        let own = self.translate("My tracks");
        let entry = |t: &Track| {
            if self.cup.models && t.path.extension().is_some_and(|e| e.eq_ignore_ascii_case("glb")) {
                return Some(model_entry(t));
            }
            known.get(&cups::path_key(&t.path)).map(|m| (*m).clone()).or_else(|| super::menu_series::read_map(&t.path)).filter(|m| self.cup_drives(m))
        };
        let lists = self.cup.lists.iter().filter(|(n, _)| *n != own);
        lists.map(|(n, tracks)| (n.clone(), tracks.iter().filter_map(entry).collect())).collect()
    }

    /// Whether [`Self::cup_listing`] has what is in this folder.
    pub(super) fn cup_lists(&self, dir: &Path) -> bool {
        dir.starts_with(MODELS) || dir.starts_with(SERIES) || self.cup_campaigns().is_some_and(|c| dir.starts_with(c))
    }

    /// The game's tracks, the 3D tracks and the series in a folder; `None`: at the top.
    pub(super) fn cup_listing(&self, dir: Option<&Path>) -> Listing<'_> {
        let c = &self.cup;
        let models = c.series.first().filter(|_| c.models);
        let series = || c.series.iter().skip(usize::from(c.models)).enumerate();
        let campaigns = self.cup_campaigns().unwrap_or_default();
        let game = self.translate("Official Tracks");
        let mut l = Listing::default();
        match dir {
            None if self.browse_flat => l.maps = c.game.iter().chain(models.iter().flat_map(|(_, m)| m)).collect(),
            None => {
                l.folders.push(((game, campaigns), c.game.iter().collect()));
                l.folders.push(((self.translate("|Cup|Track lists"), SERIES.into()), series().flat_map(|(_, (_, m))| m).collect()));
                l.folders.extend(models.map(|(n, m)| ((n.clone(), MODELS.into()), m.iter().collect())));
            }
            Some(d) if d.starts_with(MODELS) => {
                l.path = format!("{}\\", self.translate(MODELS_TITLE));
                l.maps = models.iter().flat_map(|(_, m)| m).collect();
            }
            Some(d) if d.starts_with(SERIES) => {
                l.path = format!("{}\\", self.translate("|Cup|Track lists"));
                match d.strip_prefix(SERIES).ok().and_then(|n| n.to_str()?.parse::<usize>().ok()).and_then(|n| series().nth(n)) {
                    Some((_, (name, maps))) => {
                        l.path = format!("{}{name}\\", l.path);
                        l.up = Some(SERIES.into());
                        l.maps = maps.iter().collect();
                    }
                    None => l.folders = series().map(|(i, (n, m))| ((n.clone(), Path::new(SERIES).join(i.to_string())), m.iter().collect())).collect(),
                }
            }
            Some(d) => {
                let below = tmf_library::display_path(&campaigns, d).unwrap_or_default();
                l.path = format!("{game}\\{below}");
                l.up = d.parent().filter(|_| d != campaigns).map(Path::to_path_buf);
                for m in c.game.iter() {
                    let Ok(rest) = m.file.path().strip_prefix(d) else { continue };
                    let mut parts = rest.components();
                    match (parts.next(), parts.next()) {
                        (Some(folder), Some(_)) if !self.browse_flat => {
                            let path = d.join(folder);
                            match l.folders.iter_mut().find(|((_, p), _)| *p == path) {
                                Some((_, below)) => below.push(m),
                                None => l.folders.push(((folder.as_os_str().to_string_lossy().into_owned(), path), vec![m])),
                            }
                        }
                        _ => l.maps.push(m),
                    }
                }
            }
        }
        l.folders.retain(|(_, below)| !below.is_empty());
        l
    }

    /// The header and the marks of the browser while it chooses for a cup.
    pub(super) fn cup_browser(&mut self, s: &mut Screen, pick: Pick, cards: &[super::BrowseCard]) {
        self.cup.place = (self.browse_dir.clone(), self.browse_flat, self.browse_page);
        if pick == Pick::Next {
            screens::mode_header(s, "Choose the next track", "Inputs");
            let n = &self.cup.next;
            s.runtime.set_literal("CardHeader/EntryStrInt2", &format!("{} {} / {}", self.translate("|Net|Race"), n.driven.len() + 1, n.races));
            return;
        }
        let number = |p: &Path| self.cup.chosen.iter().position(|c| c.is(p)).map(|n| n + 1);
        let files = cards.iter().enumerate().filter_map(|(i, c)| Some((i, c.file.as_ref()?)));
        let names: Vec<_> = files.filter_map(|(i, f)| Some((i, number(&f.path)?, f.name.clone()))).collect();
        if let Some(d) = self.data.as_ref() {
            screens::cup_browser(s, &d.set, &names, (self.cup.chosen.len(), MOST));
        }
    }

    /// Row `index` of the browser into the cup, or out of it.
    pub(super) fn cup_choose(&mut self, index: usize, catalog: &Catalog) {
        let Some(f) = self.browse_cards.get(index).and_then(|c| c.file.clone()) else { return };
        if !self.cup.choose(Track { path: f.path, title: f.name }) {
            let full = self.translate("%1 tracks are the most").replace("%1", &MOST.to_string());
            self.show_note(&full, catalog);
            return;
        }
        self.net_rebuild(catalog);
        self.browse_select(index);
    }

    /// `track` is the one of the next race.
    pub(super) fn cup_start_next(&mut self, track: PathBuf, catalog: &Catalog) -> Vec<Request> {
        self.nav.stack.pop();
        let first = self.cup.next.driven.is_empty();
        self.build(catalog);
        let setup = self.cup_setup();
        vec![if first { Request::SplitCup { tracks: vec![track], setup, each: true } } else { Request::SplitCupNext(track) }]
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
            screens::CUP_SEARCH_CARD => {
                self.open_cup_browser(catalog);
                return Vec::new();
            }
            screens::CUP_LIST_CARD => (self.cup.list, self.cup.next.page) = ((self.cup.list + 1) % self.cup.lists.len().max(1), 0),
            "ButtonPrev" => self.cup.next.page = self.cup.next.page.saturating_sub(1),
            "ButtonNext" => self.cup.next.page += 1,
            "GridChallenges" => {
                let Some((i, t)) = index.and_then(|i| Some((i, self.cup.tracks().get(self.cup.next.page * PAGE + i)?.path.clone()))) else { return Vec::new() };
                let old = self.cup.next.marked.replace(i);
                if old == Some(i) {
                    return self.cup_start_next(t, catalog);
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

    fn ask_clear(&mut self) -> bool {
        let ask = self.data.as_ref().and_then(|d| screens::ask_yes_no(&d.set, screens::CUP_ASK_CLEAR));
        let (Some(mut s), Some(ask)) = (self.screen.clone(), ask) else { return false };
        s.overlay_screen(ask);
        self.show(s);
        self.cup.clearing = true;
        self.sounds.push(UiSound::DialogShown);
        true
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
    use super::super::tests::{run, started};
    use super::*;

    fn menu(n: usize) -> CupMenu {
        let tracks = (0..n).map(|i| Track { path: PathBuf::from(format!("{i}.gbx")), title: i.to_string() }).collect();
        CupMenu { lists: vec![("list".into(), tracks)], ..Default::default() }
    }

    #[test]
    fn tracks_chosen_by_hand_are_driven_in_that_order() {
        let mut c = menu(50);
        for i in [3, 1, 3, 4, 3] {
            assert!(c.choose(c.tracks()[i].clone()));
        }
        assert_eq!(c.drawn(8, || 0), ["1.gbx", "4.gbx", "3.gbx"].map(PathBuf::from), "a second time takes a track out");
        for i in 5..50 {
            let fits = c.chosen.len() < MOST;
            assert_eq!(c.choose(c.tracks()[i].clone()), fits, "no more than a cup can have");
        }
        assert_eq!(c.chosen.len(), MOST);
        assert!(c.choose(c.chosen[0].clone()), "out of a full cup");
        assert_eq!(c.chosen.len(), MOST - 1);
    }

    #[test]
    fn chosen_tracks_move_and_go() {
        let mut c = menu(20);
        (0..14).for_each(|i| assert!(c.choose(c.tracks()[i].clone())));
        let order = |c: &CupMenu| c.chosen.iter().map(|t| t.title.clone()).collect::<Vec<_>>().join(" ");
        assert_eq!((c.shift(0, false), c.shift(13, true)), (0, 13), "nothing beyond the ends");
        assert_eq!(c.shift(1, false), 0);
        assert!(order(&c).starts_with("1 0 2 ") && c.marked == 0);
        assert_eq!((c.shift(11, true), c.page, c.marked), (12, 1, 12), "the page goes with it");
        assert!(order(&c).ends_with(" 10 12 11 13"));
        c.remove(13);
        assert_eq!((c.pages(), c.page, c.marked), (2, 1, 12));
        c.remove(12);
        assert_eq!((c.pages(), c.page, c.marked), (1, 0, 11), "the empty page is gone");
        c.remove(0);
        assert_eq!((order(&c).as_str(), c.marked), ("0 2 3 4 5 6 7 8 9 10 12", 10));
        c.remove(99);
        (0..11).for_each(|_| c.remove(0));
        assert!(c.chosen.is_empty() && c.marked == 0 && c.pages() == 1);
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
        c.choose(c.tracks()[2].clone());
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

    /// With `TMF_SHOTS=<folder>`: the page as the game draws it, search bar included.
    fn shot(m: &mut MenuFront, name: &str) {
        let Some(dir) = std::env::var_os("TMF_SHOTS") else { return };
        m.dirty = true;
        let (mut list, textures) = m.draw().unwrap();
        list.textures = textures.to_vec();
        let img = tmf_menu::render::render(&tmf_menu::render::offscreen_gpu().unwrap(), &list).unwrap();
        tmf_menu::render::save_png(&img, &Path::new(&dir).join(name)).unwrap();
    }

    /// Tracks are looked up in the browser of "Load Track", folder by folder or with its search, and put in order.
    #[test]
    #[ignore = "needs the game's packs"]
    fn a_cup_is_put_together_in_the_track_browser() {
        let catalog = Catalog::empty();
        let mut m = started(&catalog);
        m.open_cup_page(&catalog);
        run(&mut m, "go:CardCreate", &catalog);
        assert_eq!((m.nav.current(), m.cup_pick()), ("FramePlayChallenge2", Some(Pick::Chosen)));
        let row = |m: &MenuFront, dir: bool| m.browse_cards.iter().position(|c| c.dir.is_some() == dir).expect("a row");
        while m.browse_cards.iter().all(|c| c.file.is_none()) {
            let step = format!("go:GridChallenges#{}", row(&m, true));
            run(&mut m, &step, &catalog);
        }
        assert!(!m.cup.game.is_empty() && m.cup.game.iter().all(|t| !t.file.path().to_string_lossy().contains("BaseEditorSimple")));
        let deep = m.browse_dir.clone();
        assert!(deep.is_some() && m.browse_cards.len() >= 3);
        let text = |m: &MenuFront, id: &str| m.screen.as_ref().unwrap().runtime.texts.get(id).cloned().unwrap_or_default();
        // The first click shows the track, the second one takes it; the button does the same.
        run(&mut m, "go:GridChallenges#1", &catalog);
        assert!(m.cup.chosen.is_empty() && m.screen.as_ref().unwrap().runtime.images.contains_key("SelectedChallengeCard/LabelThumbnail"));
        assert_eq!(text(&m, "ButtonOk/EntryStrInt1"), screens::CUP_ADD);
        run(&mut m, "go:GridChallenges#1,go:GridChallenges#0,go:ButtonOk,go:GridChallenges#2,go:GridChallenges#2", &catalog);
        assert_eq!(m.cup.chosen.len(), 3);
        assert!(text(&m, "GridChallenges#1/EntryName").starts_with("1. ") && text(&m, "GridChallenges#0/EntryName").starts_with("2. "));
        assert_eq!(text(&m, "ButtonOk/EntryStrInt1"), screens::CUP_TAKE_OUT);
        assert!(text(&m, "CardHeader/EntryStrInt2").ends_with(" 3"));
        let page = m.nav.stack.clone();
        m.resize(1920, 1080);
        shot(&mut m, "browse.png");
        run(&mut m, "go:CardBack,go:CardCupClear", &catalog);
        assert!(m.screen.as_ref().unwrap().runtime.modal.is_some(), "asks first");
        shot(&mut m, "ask.png");
        run(&mut m, "back", &catalog);
        shot(&mut m, "cup.png");
        assert_eq!((m.cup.chosen.len(), m.nav.current(), m.cup.clearing), (3, CUP_FRAME, false));
        run(&mut m, "go:CardCreate", &catalog);
        assert_eq!(m.nav.stack, page);
        run(&mut m, "go:GridChallenges#0,go:ButtonOk", &catalog);
        let names = |m: &MenuFront| m.cup.chosen.iter().map(|t| t.title.clone()).collect::<Vec<_>>();
        let two = names(&m);
        assert_eq!(two.len(), 2);
        // Escape goes up, the card leads back to the cup.
        run(&mut m, "back", &catalog);
        assert!(m.browse_dir != deep && m.cup_pick().is_some());
        run(&mut m, "go:GridChallenges#0,go:CardBack", &catalog);
        assert_eq!(m.nav.current(), CUP_FRAME);
        run(&mut m, "go:GridPlayers#1/ButtonCupUp", &catalog);
        assert_eq!(names(&m), [two[1].clone(), two[0].clone()]);
        assert_eq!(m.state.focused().map(|t| t.id.as_str()), Some("GridPlayers#0/ButtonCupDown"), "the focus goes with the track");
        // Only with the arrow keys: from the row to its buttons; the first one cannot go up.
        run(&mut m, "focus:GridPlayers#0,right,activate", &catalog);
        assert_eq!(names(&m), two);
        run(&mut m, "go:CardCreate", &catalog);
        assert_eq!(m.browse_dir.is_some(), deep.is_some(), "where it was left");
        // Up through the folders, as deep as they are.
        for _ in 0..9 {
            if m.nav.current() != CUP_FRAME {
                run(&mut m, "back", &catalog);
            }
        }
        assert_eq!(m.nav.current(), CUP_FRAME);
        m.browse_flat = false;
        run(&mut m, "go:CardCreate,go:ButtonFlat", &catalog);
        assert!(m.browse_cards.iter().all(|c| c.file.is_some()) && m.browse_cards.len() == screens::BROWSE_PAGE);
        let all = m.browse_view(&catalog).tracks;
        // The bar lies over the list as on "Load a track": drawn, taken with a key, its order buttons with the mouse.
        assert!(m.draw().is_some() && m.search.shown() && m.search.focus(), "the search bar is on the page");
        m.type_text("A01");
        m.search.enter_key();
        m.poll(&catalog);
        let found = m.browse_view(&catalog).tracks;
        assert!(found > 0 && found < all, "{found} of {all}");
        shot(&mut m, "browse-search.png");
        m.dirty = true;
        assert!(m.draw().is_some());
        let order = m.search.tracks.order;
        let (w, h) = m.size;
        let places = (0..h / 3).step_by(6).flat_map(|y| (0..w).step_by(6).map(move |x| [x as f32, y as f32]));
        let clicked = places.into_iter().any(|p| m.search.pointer(p, true, false).1.is_some() || m.search.pointer(p, false, true).1.is_some());
        assert!(clicked && m.search.tracks.order != order, "a click changes the order");
        run(&mut m, "go:CardBack", &catalog);
        let req = run(&mut m, "go:CardRefresh", &catalog);
        assert!(matches!(&req[..], [Request::SplitCup { tracks, each: false, .. }] if tracks.len() == 2), "{req:?}");
        run(&mut m, "go:GridPlayers#0/ButtonCupRemove,go:CardCupClear", &catalog);
        assert!(m.cup.chosen.is_empty());
    }

    /// Every item has its picture and its sentence in the choice of items.
    #[test]
    #[ignore = "needs the game's packs"]
    fn the_items_are_chosen_from_a_list_with_pictures() {
        let catalog = Catalog::empty();
        let mut m = started(&catalog);
        m.resize(1920, 1080);
        m.open_cup_page(&catalog);
        assert!(m.open_picker(super::super::menu_modes::Purpose::Server, &catalog));
        let mut p = m.picker.take().unwrap();
        p.items = Some(p.draft.options.items.item_set());
        assert!(m.show_picker(p, "CheckRow#0", &catalog));
        let r = &m.screen.as_ref().unwrap().runtime;
        assert_eq!(r.images.keys().filter(|k| k.contains("LabelPicture#")).count(), tmf_modes::items::Item::ALL.len());
        shot(&mut m, "items-auswahl.png");
    }

    /// OK of a message leads back to the page it lies over, also on pages that take all controls of their frame.
    #[test]
    #[ignore = "needs the game's packs"]
    fn a_message_closes_with_ok_on_every_page() {
        let catalog = Catalog::empty();
        let mut m = started(&catalog);
        let run = |m: &mut MenuFront, steps: &str| drop(run(m, steps, &catalog));
        let modal = |m: &MenuFront| m.screen.as_ref().is_some_and(|s| s.runtime.modal.is_some());
        m.open_cup_page(&catalog);
        run(&mut m, "go:CardRefresh");
        assert!(modal(&m), "a cup without tracks does not start");
        run(&mut m, "go:ButtonOk");
        assert!(!modal(&m) && m.nav.current() == CUP_FRAME, "{}", m.nav.current());
        let main = m.nav.stack.clone();
        for frame in [CUP_FRAME, NEXT_FRAME, super::super::SPLIT_FRAME, "FrameMultiLocal", "FrameConfigureInputs", "FrameSoloCampaign", "FrameEditors", "FrameProfile2", "FrameViewReplay2", screens::ONLINE_FRAME] {
            m.nav.stack.clone_from(&main);
            m.nav.stack.push(frame.into());
            m.show_note("Choose at least one track.", &catalog);
            assert!(modal(&m), "{frame}");
            run(&mut m, "go:ButtonOk");
            assert!(!modal(&m) && m.nav.current() == frame, "{frame}: {}", m.nav.current());
        }
        // The track list for the editor: the message outlives a finished scan, and the list still chooses for the editor.
        m.nav.stack.clone_from(&main);
        m.nav.stack.push("FramePlayChallenge2".into());
        m.choose_for_editor(false, true);
        m.show_note(super::super::not_loaded(false), &catalog);
        let mut later = Catalog::empty();
        later.version = catalog.version + 1;
        m.catalog_changed(&later);
        assert!(modal(&m) && m.browse_edit);
        run(&mut m, "go:ButtonOk");
        assert!(!modal(&m) && m.browse_edit && m.take_own_editor());
        m.resize(1920, 1080);
        for (replay, frame, german) in [(true, "FrameViewReplay2", "Laden des Replays gescheitert!"), (false, "FrameEditors", "Challenge konnte nicht geladen werden!")] {
            let msg = super::super::not_loaded(replay);
            assert_eq!(m.data.as_ref().unwrap().set.assets.catalog.tr(msg), german);
            m.nav.stack.clone_from(&main);
            m.nav.stack.push(frame.into());
            m.show_note(msg, &catalog);
            shot(&mut m, &format!("{frame}.png"));
        }
    }
}
