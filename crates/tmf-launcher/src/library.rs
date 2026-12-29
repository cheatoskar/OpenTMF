//! All tracks on this computer with the player's best result and medal. Read on a thread; the page only sees the
//! finished list. What counts as a best result: `tmf_library::bests`.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};

use tmf_library::bests::{ActiveProfile, Bests, Limits, is_own_replay, own_times};
use tmf_library::records::RecordStore;
use tmf_library::search::fold_text;
use tmf_library::{Environment, Library, MapEntry, OpenOptions, Thumbnail, TrackRef};
use tmf_rules::{Medal, MedalTargets, Score};

use crate::fonts::Extra;
use crate::thumbs::Source;

#[derive(Clone, Debug)]
pub struct Entry {
    pub path: PathBuf,
    pub uid: String,
    pub name: String,
    pub author: String,
    pub environment: Environment,
    pub picture: Option<Source>,
    pub limits: MedalTargets,
    /// Times on it are no records.
    pub own_blocks: bool,
    pub best: Option<Score>,
    pub medal: Medal,
    /// When the newest own replay was saved, 0 without one.
    pub driven_at: i64,
    /// When its file came here, 0 for the tracks of the game.
    pub since: i64,
    /// Folded, for the search.
    words: String,
}

/// The fields a track has in the index and in a campaign.
macro_rules! entry {
    ($t:expr, $path:expr, $driven:expr) => {{
        let (t, path) = ($t, PathBuf::from($path));
        let limits = Limits::from(t);
        Entry {
            uid: t.uid.clone(),
            name: t.name_clean.clone(),
            author: t.author.clone(),
            environment: t.environment,
            picture: t.thumbnail.map(|p: Thumbnail| Source::Track { path: path.clone(), offset: p.offset, len: p.len }),
            limits: limits.medals,
            own_blocks: limits.own_blocks,
            best: $driven.bests.score(&t.uid, &limits),
            medal: $driven.bests.medal(&t.uid, &limits),
            driven_at: $driven.at.get(&t.uid).copied().unwrap_or(0),
            since: 0,
            words: fold_text(&format!("{} {} {}", t.name_clean, t.author, t.environment.name())),
            path,
        }
    }};
}

struct OwnRuns {
    bests: Bests,
    at: HashMap<String, i64>,
}

fn of_map(m: &MapEntry, own: &OwnRuns) -> Entry {
    Entry { since: m.file.mtime_ns, ..entry!(m, &m.file.path, own) }
}

fn of_campaign(t: &TrackRef, own: &OwnRuns) -> Entry {
    entry!(t, &t.path, own)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Which {
    #[default]
    All,
    Driven,
    NotDriven,
    /// This medal and no better one; `None`: driven without a medal.
    Medal(Medal),
}

impl Which {
    pub const ALL: [Which; 8] = [
        Which::All,
        Which::Driven,
        Which::NotDriven,
        Which::Medal(Medal::Author),
        Which::Medal(Medal::Gold),
        Which::Medal(Medal::Silver),
        Which::Medal(Medal::Bronze),
        Which::Medal(Medal::None),
    ];

    fn has(self, e: &Entry) -> bool {
        match self {
            Which::All => true,
            Which::Driven => e.best.is_some(),
            Which::NotDriven => e.best.is_none(),
            Which::Medal(m) => e.best.is_some() && e.medal == m,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Order {
    #[default]
    Name,
    /// The last driven first.
    Driven,
    /// The best medal first.
    Medal,
    /// The shortest first, by the author's time.
    Length,
    /// The latest file first.
    Newest,
}

impl Order {
    pub const ALL: [Order; 5] = [Order::Name, Order::Newest, Order::Driven, Order::Medal, Order::Length];
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Choice {
    /// Every word has to be found.
    pub find: String,
    pub environment: Option<Environment>,
    pub which: Which,
    pub order: Order,
}

/// What the thread hands over.
struct Read {
    all: Vec<Entry>,
    fonts: Extra,
}

#[derive(Default)]
pub struct TrackLibrary {
    /// By name.
    all: Vec<Entry>,
    pub choice: Choice,
    shown: Vec<u32>,
    shown_for: Option<Choice>,
    loading: Option<Receiver<Read>>,
    asked: bool,
    /// Fonts for names the built-in ones cannot write, until the page takes them.
    pub fonts: Option<Extra>,
}

impl TrackLibrary {
    /// For the first look at the page.
    pub fn load_once(&mut self) {
        if !self.asked {
            self.load();
        }
    }

    /// After a game; nothing to do as long as nobody looked.
    pub fn renew(&mut self) {
        if self.asked {
            self.load();
        }
    }

    fn load(&mut self) {
        let (tx, rx) = channel();
        std::thread::spawn(move || _ = tx.send(read()));
        (self.asked, self.loading) = (true, Some(rx));
    }

    pub fn poll(&mut self) {
        let Some(rx) = &self.loading else { return };
        match rx.try_recv() {
            Ok(r) => {
                self.set(r.all);
                self.fonts = Some(r.fonts);
                self.loading = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(_) => self.loading = None,
        }
    }

    pub fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    fn set(&mut self, all: Vec<Entry>) {
        (self.all, self.shown_for) = (all, None);
    }

    pub fn sample() -> TrackLibrary {
        let mut t = TrackLibrary { asked: true, ..Default::default() };
        t.set(sample());
        t
    }

    /// Pictures of the pages only: names and pictures of these tracks for the made-up ones.
    pub fn dress(&mut self, with: &[(String, Source)]) {
        // These tracks are races.
        self.all = sample_of(|_| tmf_rules::GameMode::Race);
        for (e, (name, picture)) in self.all.iter_mut().zip(with) {
            (e.name, e.picture) = (name.clone(), Some(picture.clone()));
        }
    }

    /// Brings the shown ones in line with the choice; their number.
    pub fn look_up(&mut self) -> usize {
        if self.shown_for.as_ref() != Some(&self.choice) {
            self.shown = apply(&self.choice, &self.all);
            self.shown_for = Some(self.choice.clone());
        }
        self.shown.len()
    }

    pub fn shown(&self, i: usize) -> Option<&Entry> {
        self.shown.get(i).map(|i| &self.all[*i as usize])
    }

    /// Those there are tracks of.
    pub fn environments(&self) -> Vec<Environment> {
        Environment::ALL.into_iter().filter(|e| self.all.iter().any(|t| t.environment == *e)).collect()
    }

    /// All tracks, driven ones, and by medal from author to bronze.
    pub fn tally(&self) -> (usize, usize, [usize; 4]) {
        let of = |w: Which| self.all.iter().filter(|e| w.has(e)).count();
        (self.all.len(), of(Which::Driven), Medal::EARNABLE.map(|m| of(Which::Medal(m))))
    }
}

fn apply(c: &Choice, all: &[Entry]) -> Vec<u32> {
    let find = fold_text(&c.find);
    let words: Vec<&str> = find.split_whitespace().collect();
    let fits = |e: &Entry| c.which.has(e) && c.environment.is_none_or(|v| v == e.environment) && words.iter().all(|w| e.words.contains(w));
    let at = |i: &u32| &all[*i as usize];
    let mut out: Vec<u32> = (0..all.len() as u32).filter(|i| fits(at(i))).collect();
    // The sort is stable: equals stay in the order of their names.
    match c.order {
        Order::Name => {}
        Order::Newest => out.sort_by_key(|i| std::cmp::Reverse(at(i).since)),
        Order::Driven => out.sort_by_key(|i| std::cmp::Reverse(at(i).driven_at)),
        Order::Medal => out.sort_by_key(|i| std::cmp::Reverse((at(i).best.is_some(), at(i).medal))),
        Order::Length => out.sort_by_key(|i| at(i).limits.author_time_ms.unwrap_or(u32::MAX)),
    }
    out
}

/// The own best results of the profile last played with.
pub fn bests(lib: &Library) -> Bests {
    let profile = tmf_paths::data_dir().map(|d| ActiveProfile::read(&d)).unwrap_or_default();
    let scores = profile.original.as_deref().and_then(|name| tmf_account::scores::PlayerScores::file_for(&tmf_paths::user_dirs_for(None), name));
    let scores = scores.and_then(|f| tmf_account::scores::PlayerScores::read(&f));
    Bests {
        replays: own_times(lib.replays(), tmf_paths::own_replays_dir().as_deref()),
        original: scores.map(|s| s.best_times()).unwrap_or_default(),
        records: RecordStore::new(Some(profile.records).filter(|p| !p.as_os_str().is_empty())).scan(),
    }
}

/// When the newest own run on a track was saved.
fn driven_at(lib: &Library) -> HashMap<String, i64> {
    let root = tmf_paths::own_replays_dir();
    let mut at: HashMap<String, i64> = HashMap::new();
    for r in lib.replays().iter().filter(|r| is_own_replay(r.autosave, r.file.path(), root.as_deref())) {
        let newest = at.entry(r.map_uid.clone()).or_default();
        *newest = (*newest).max(r.file.mtime_ns);
    }
    at
}

/// The index of the game; before its first start one is made as the game does.
fn index() -> Library {
    let Some(cache) = tmf_paths::library_cache_file() else { return Library::default() };
    let lib = Library::load_cached(&cache);
    if !lib.maps().is_empty() || !lib.replays().is_empty() {
        return lib;
    }
    let roots: Vec<PathBuf> = tmf_paths::tracks_dirs().into_iter().chain(tmf_paths::own_replays_dir()).collect();
    Library::open_with(&roots, &cache, &OpenOptions::default())
}

fn read() -> Read {
    let lib = index();
    let own = OwnRuns { bests: bests(&lib), at: driven_at(&lib) };
    let dirs: Vec<PathBuf> = tmf_paths::campaigns_dir().into_iter().collect();
    let scan = tmf_library::campaigns_whole_in(&dirs, Some(&tmf_library::default_campaign_cache_path()));
    let campaigns = scan.campaigns.iter().flat_map(|c| c.tracks()).map(|t| of_campaign(t, &own));
    // The index may still name files that are gone.
    let mine = lib.maps().iter().filter(|m| m.file.path().is_file()).map(|m| of_map(m, &own));
    let mut all = once(campaigns.chain(mine).filter(|t| t.environment.can_be_raced()));
    let mut names: Vec<&mut String> = all.iter_mut().flat_map(|e| [&mut e.name, &mut e.author]).collect();
    let fonts = Extra::for_names(&mut names);
    Read { all, fonts }
}

/// By name, every track once: the first one stays.
fn once(tracks: impl Iterator<Item = Entry>) -> Vec<Entry> {
    let mut seen = HashSet::new();
    let mut all: Vec<Entry> = tracks.filter(|t| t.uid.is_empty() || seen.insert(t.uid.clone())).collect();
    all.sort_by_cached_key(|t| (fold_text(&t.name), t.path.clone()));
    all
}

/// Made-up tracks for pictures of the page and for tests.
fn sample() -> Vec<Entry> {
    use tmf_rules::GameMode::{Platform, Race, Stunts};
    sample_of(|i| [Race, Race, Race, Platform, Stunts][i as usize % 5])
}

fn sample_of(mode: impl Fn(u32) -> tmf_rules::GameMode) -> Vec<Entry> {
    use tmf_rules::GameMode;
    let entry = |i: u32| {
        let environment = [Environment::Stadium, Environment::Island, Environment::Coast][i as usize % 3];
        let mode = mode(i);
        let limits = match mode {
            GameMode::Platform => MedalTargets::from_header(mode, [Some(10), Some(3), Some(0)], Some(60_000), Some(0)),
            GameMode::Stunts => MedalTargets::from_header(mode, [Some(100), Some(200), Some(300)], Some(60_000), Some(400)),
            _ => MedalTargets::from_header(mode, [Some(60_000 + i), Some(50_000 + i), Some(45_000 + i)], Some(40_000 + i * 10), None),
        };
        let best = (i % 4 != 1).then(|| Score::for_mode(mode, 38_000 + i * 977, i % 12, i * 21));
        let name = format!("Sample track {i:02}");
        Entry {
            path: PathBuf::from(format!("{i:02}.Challenge.Gbx")),
            uid: i.to_string(),
            words: fold_text(&format!("{name} Author {}", environment.name())),
            name,
            author: "Author".into(),
            environment,
            picture: None,
            medal: best.map_or(Medal::None, |b| limits.medal(&b)),
            limits,
            own_blocks: false,
            best,
            driven_at: if best.is_some() { i64::from(i) } else { 0 },
            since: i64::from(i * 7 % 40),
        }
    };
    (0..40).map(entry).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(t: &mut TrackLibrary, c: Choice) -> Vec<String> {
        t.choice = c;
        (0..t.look_up()).map(|i| t.shown(i).unwrap().uid.clone()).collect()
    }

    #[test]
    fn choices_go_together_and_the_tally_adds_up() {
        let mut t = TrackLibrary::sample();
        let (all, driven, medals) = t.tally();
        assert_eq!(titles(&mut t, Choice::default()).len(), all);
        let count = |t: &mut TrackLibrary, which| titles(t, Choice { which, ..Default::default() }).len();
        assert_eq!(count(&mut t, Which::Driven) + count(&mut t, Which::NotDriven), all);
        assert_eq!(medals.iter().sum::<usize>() + count(&mut t, Which::Medal(Medal::None)), driven);
        assert_eq!(count(&mut t, Which::Medal(Medal::Gold)), medals[1]);
        let both = titles(&mut t, Choice { find: " SAMPLE  1".into(), environment: Some(Environment::Island), which: Which::Driven, ..Default::default() });
        assert!(!both.is_empty() && both.len() < 14, "{both:?}");
        assert!(titles(&mut t, Choice { find: "nowhere".into(), ..Default::default() }).is_empty());
    }

    #[test]
    fn orders_put_the_last_driven_the_best_and_the_shortest_first() {
        let mut t = TrackLibrary::sample();
        let first = |t: &mut TrackLibrary, order| {
            t.choice = Choice { order, ..Default::default() };
            t.look_up();
            t.shown(0).unwrap().clone()
        };
        assert_eq!(first(&mut t, Order::Name).name, "Sample track 00");
        assert_eq!(first(&mut t, Order::Driven).driven_at, 39);
        assert_eq!(first(&mut t, Order::Newest).since, 39);
        assert_eq!(first(&mut t, Order::Medal).medal, Medal::Author);
        assert_eq!(first(&mut t, Order::Length).limits.author_time_ms, Some(40_000));
    }

    #[test]
    fn a_track_is_listed_once() {
        let mut twice = sample();
        twice.extend(sample());
        assert_eq!(once(twice.into_iter()).len(), sample().len());
    }

    #[test]
    #[ignore = "reads the real library (read-only)"]
    fn real_library_has_bests_and_medals() {
        let start = std::time::Instant::now();
        let mut t = TrackLibrary::default();
        t.set(read().all);
        let (all, driven, medals) = t.tally();
        println!("{all} tracks, {driven} driven, medals {medals:?}, {:?}", start.elapsed());
        assert!(all > 0);
    }
}
