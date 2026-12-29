//! The tracks to choose from: campaigns, the player's own and 3D tracks, with search and filters. Read on a thread; the
//! page only sees the finished list.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use tmf_library::cups::{Folders, path_key};
use tmf_library::search::fold_text;
use tmf_library::{Environment, FileMeta, Library, MapEntry, MapType, OpenOptions, Record, Thumbnail};

use crate::thumbs::Source;

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    /// A track file, or the folder of a 3D track.
    pub path: PathBuf,
    pub uid: String,
    pub title: String,
    /// `None`: a 3D track.
    pub environment: Option<Environment>,
    /// 0 or 1: no circuit.
    pub laps: u32,
    /// The author's time.
    pub length_ms: Option<u32>,
    pub picture: Option<Source>,
    /// Folded, for the search.
    words: String,
}

impl Track {
    fn of_map(path: &str, uid: &str, title: &str, author: &str, e: Environment, laps: u32, length_ms: Option<u32>, t: Option<Thumbnail>) -> Track {
        let path = PathBuf::from(path);
        let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        Track {
            uid: uid.into(),
            title: title.into(),
            environment: Some(e),
            laps,
            length_ms,
            picture: t.map(|t| Source::Track { path: path.clone(), offset: t.offset, len: t.len }),
            words: fold_text(&format!("{title} {author} {file} {}", e.name())),
            path,
        }
    }

    fn of_model(e: tmf_track3d::library::Entry) -> Track {
        let laps = tmf_track3d::library::load_draft(&e.dir).map_or(0, |d| d.settings.laps);
        Track {
            uid: String::new(),
            environment: None,
            laps,
            length_ms: None,
            picture: Source::of_model(&e.dir),
            words: fold_text(&format!("{} {} 3d", e.name, e.credit.unwrap_or_default())),
            title: e.name,
            path: e.dir,
        }
    }

    pub fn is_circuit(&self) -> bool {
        self.laps > 1
    }

    /// "Stadium · 3 laps · 1:04"
    pub fn detail(&self) -> String {
        use crate::strings::servers as S;
        let mut words = vec![self.environment.map_or(S::TRACK_3D(), Environment::name).to_string()];
        if self.is_circuit() {
            words.push(format!("{} {}", self.laps, S::LAPS_WORD()));
        }
        words.extend(self.length_ms.map(|ms| format!("{}:{:02}", ms / 60_000, ms / 1000 % 60)));
        words.join(" · ")
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Length {
    #[default]
    Any,
    /// Under a minute.
    Short,
    Medium,
    /// Over three minutes.
    Long,
}

impl Length {
    pub const ALL: [Length; 4] = [Length::Any, Length::Short, Length::Medium, Length::Long];

    fn has(self, ms: Option<u32>) -> bool {
        match (self, ms) {
            (Length::Any, _) => true,
            (_, None) => false,
            (Length::Short, Some(t)) => t < 60_000,
            (Length::Medium, Some(t)) => (60_000..=180_000).contains(&t),
            (Length::Long, Some(t)) => t > 180_000,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    /// Every word has to be found.
    pub find: String,
    pub circuits: bool,
    pub models: bool,
    /// No 3D tracks at all.
    pub plain: bool,
    pub environment: Option<Environment>,
    pub length: Length,
}

impl Filter {
    fn apply(&self, all: &[Track]) -> Vec<u32> {
        let find = fold_text(&self.find);
        let words: Vec<&str> = find.split_whitespace().collect();
        let fits = |t: &Track| {
            (!self.circuits || t.is_circuit())
                && (!self.models || t.environment.is_none())
                && (!self.plain || t.environment.is_some())
                && (self.environment.is_none() || t.environment == self.environment)
                && self.length.has(t.length_ms)
                && words.iter().all(|w| t.words.contains(w))
        };
        (0..all.len() as u32).filter(|i| fits(&all[*i as usize])).collect()
    }
}

#[derive(Default)]
pub struct Tracks {
    all: Vec<Track>,
    /// By [`path_key`].
    by_path: HashMap<String, u32>,
    by_uid: HashMap<String, u32>,
    pub filter: Filter,
    shown: Vec<u32>,
    shown_for: Option<Filter>,
    loading: Option<Receiver<Vec<Track>>>,
}

impl Tracks {
    /// Lists them anew; until then the old list stays. `cups`: folder of the cups, which may bring tracks along.
    pub fn load(&mut self, folders: Folders, cups: Option<PathBuf>) {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let (mut found, listed) = read(&folders);
            found.extend(cups.iter().flat_map(|d| in_cups(d)));
            if tx.send(found.clone()).is_ok() && !listed {
                // The game has not listed the player's tracks yet.
                found.extend(first_look(&folders));
                let _ = tx.send(found);
            }
        });
        self.loading = Some(rx);
    }

    pub fn of(all: Vec<Track>) -> Tracks {
        let mut t = Tracks::default();
        t.set(all);
        t
    }

    /// `true`: there is a new list.
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.loading else { return false };
        match rx.try_recv() {
            Ok(all) => {
                self.set(all);
                true
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => false,
            Err(_) => {
                self.loading = None;
                false
            }
        }
    }

    fn set(&mut self, mut all: Vec<Track>) {
        // The same track may lie in the campaign and among the player's own; the first one stays.
        let mut seen = HashSet::new();
        all.retain(|t| t.uid.is_empty() || seen.insert(t.uid.clone()));
        all.sort_by_cached_key(|t| (fold_text(&t.title), t.path.clone()));
        let numbered = || all.iter().zip(0u32..);
        self.by_path = numbered().map(|(t, i)| (path_key(&t.path), i)).collect();
        self.by_uid = numbered().filter(|(t, _)| !t.uid.is_empty()).map(|(t, i)| (t.uid.clone(), i)).collect();
        self.all = all;
        self.shown_for = None;
    }

    pub fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    /// Brings the shown ones in line with the filter; their number.
    pub fn look_up(&mut self) -> usize {
        if self.shown_for.as_ref() != Some(&self.filter) {
            self.shown = self.filter.apply(&self.all);
            self.shown_for = Some(self.filter.clone());
        }
        self.shown.len()
    }

    pub fn shown(&self, i: usize) -> Option<&Track> {
        self.shown.get(i).map(|i| &self.all[*i as usize])
    }

    /// Those behind the filter, after [`Tracks::look_up`].
    pub fn all_shown(&self) -> impl Iterator<Item = &Track> {
        self.shown.iter().map(|i| &self.all[*i as usize])
    }

    pub fn at(&self, path: &Path) -> Option<&Track> {
        self.by_path.get(&path_key(path)).map(|i| &self.all[*i as usize])
    }

    pub fn by_uid(&self, uid: &str) -> Option<&Track> {
        self.by_uid.get(uid).map(|i| &self.all[*i as usize])
    }

    /// Those there are tracks of.
    pub fn environments(&self) -> Vec<Environment> {
        Environment::ALL.into_iter().filter(|e| self.all.iter().any(|t| t.environment == Some(*e))).collect()
    }
}

const MAX_IN_CUPS: usize = 1000;

/// Only these are ranked by time and can be played with others.
fn is_playable(t: MapType, e: Environment) -> bool {
    e.can_be_raced() && !matches!(t, MapType::Platform | MapType::Stunts)
}

fn own(maps: &[MapEntry]) -> impl Iterator<Item = Track> + '_ {
    maps.iter().filter(|m| is_playable(m.map_type, m.environment)).map(|m| Track::of_map(&m.file.path, &m.uid, &m.name_clean, &m.author, m.environment, m.laps, m.author_ms, m.thumbnail))
}

/// `false`: without the player's own tracks, there is no list of them yet.
fn read(f: &Folders) -> (Vec<Track>, bool) {
    let mut out: Vec<Track> = f.models.iter().flat_map(|d| tmf_track3d::library::list(d)).filter(|e| e.finished).map(Track::of_model).collect();
    let dirs: Vec<PathBuf> = f.game.iter().cloned().collect();
    let scan = tmf_library::campaigns_whole_in(&dirs, Some(&tmf_library::default_campaign_cache_path()));
    let campaign = scan.campaigns.iter().flat_map(|c| c.tracks()).filter(|t| is_playable(t.map_type, t.environment));
    out.extend(campaign.map(|t| Track::of_map(&t.path, &t.uid, &t.name_clean, &t.author, t.environment, t.laps, t.author_ms, t.thumbnail)));
    if f.tracks.is_empty() {
        return (out, true);
    }
    let lib = tmf_paths::library_cache_file().map(|c| Library::load_cached(&c)).unwrap_or_default();
    out.extend(own(lib.maps()));
    (out, !lib.maps().is_empty())
}

/// Track files that lie in the folders of cups.
fn in_cups(root: &Path) -> Vec<Track> {
    let inside = |d: &Path| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path());
    let files = inside(root).filter(|d| d.is_dir()).flat_map(|d| inside(&d).collect::<Vec<_>>());
    let files = files.filter(|p| p.to_string_lossy().to_ascii_lowercase().ends_with(".challenge.gbx")).take(MAX_IN_CUPS);
    let maps: Vec<MapEntry> = files
        .filter_map(|p| match tmf_library::read_record(FileMeta { path: p.into_os_string().into_string().ok()?, size: 0, mtime_ns: 0 }) {
            Record::Map(m) => Some(m),
            _ => None,
        })
        .collect();
    own(&maps).collect()
}

/// Lists the player's tracks as the game does at its start.
fn first_look(f: &Folders) -> Vec<Track> {
    let Some(cache) = tmf_paths::library_cache_file() else { return Vec::new() };
    let roots: Vec<PathBuf> = f.tracks.iter().cloned().chain(tmf_paths::own_replays_dir()).collect();
    own(Library::open_with(&roots, &cache, &OpenOptions::default()).maps()).collect()
}

/// Every third one is a circuit.
#[cfg(test)]
pub fn made_up(n: u32) -> Vec<Track> {
    (0..n).map(|i| Track::of_map(&format!("x/{i:02}.Challenge.Gbx"), &i.to_string(), &format!("Track {i:02}"), "Ann", Environment::Stadium, if i % 3 == 0 { 3 } else { 0 }, Some(50_000), None)).collect()
}

/// Only what the install brings along, for pictures of the page.
pub fn installed(game: Option<PathBuf>) -> Vec<Track> {
    read(&Folders { game, ..Default::default() }).0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(title: &str, e: Environment, laps: u32, length_ms: u32) -> Track {
        Track::of_map(&format!("x/{title}.Challenge.Gbx"), title, title, "Ann", e, laps, Some(length_ms), None)
    }

    fn some() -> Tracks {
        let model = Track { environment: None, length_ms: None, uid: String::new(), path: "ring".into(), ..track("Ring", Environment::Unknown, 3, 0) };
        Tracks::of(vec![track("Zebra", Environment::Rally, 0, 30_000), track("Élan 2", Environment::Stadium, 5, 60_000), track("alpha", Environment::Stadium, 1, 200_000), model])
    }

    fn titles(t: &mut Tracks, f: Filter) -> Vec<String> {
        t.filter = f;
        (0..t.look_up()).map(|i| t.shown(i).unwrap().title.clone()).collect()
    }

    #[test]
    fn filters_go_together() {
        let mut t = some();
        let all = Filter::default;
        assert_eq!(titles(&mut t, all()), ["alpha", "Élan 2", "Ring", "Zebra"]);
        assert_eq!(titles(&mut t, Filter { circuits: true, ..all() }), ["Élan 2", "Ring"], "one lap is no circuit");
        assert_eq!(titles(&mut t, Filter { models: true, ..all() }), ["Ring"]);
        assert_eq!(titles(&mut t, Filter { circuits: true, environment: Some(Environment::Stadium), ..all() }), ["Élan 2"]);
        assert_eq!(titles(&mut t, Filter { find: " ELAN  ann".into(), ..all() }), ["Élan 2"]);
        assert_eq!(titles(&mut t, Filter { find: "stadium".into(), ..all() }), ["alpha", "Élan 2"]);
        assert!(titles(&mut t, Filter { find: "elan zebra".into(), ..all() }).is_empty());
        let by_length = Length::ALL.map(|length| titles(&mut t, Filter { length, ..all() }).len());
        assert_eq!(by_length, [4, 1, 1, 1], "a track without a time only without this filter");
        assert_eq!(t.environments(), [Environment::Stadium, Environment::Rally]);
    }

    #[test]
    fn a_track_is_listed_once_and_found_by_path_and_uid() {
        let twice = Track { path: "own/copy.Challenge.Gbx".into(), ..track("A", Environment::Stadium, 0, 1) };
        let t = Tracks::of(vec![track("A", Environment::Stadium, 0, 1), twice.clone()]);
        assert_eq!(t.all.len(), 1);
        assert!(t.at(&twice.path).is_none() && t.at(Path::new("x/A.Challenge.Gbx")).is_some());
        assert!(t.at(Path::new("X\\a.challenge.gbx")).is_some(), "however it is written");
        assert_eq!(t.by_uid("A").unwrap().path, Path::new("x/A.Challenge.Gbx"));
        assert!(t.by_uid("").is_none());
    }

    #[test]
    fn many_tracks_are_filtered_at_once() {
        let mut t = Tracks::of((0..20_000).map(|i| track(&format!("Track {i}"), Environment::Stadium, i % 4, i * 10)).collect());
        let start = std::time::Instant::now();
        assert_eq!(titles(&mut t, Filter { find: "track 1999".into(), ..Default::default() }).len(), 12);
        assert!(start.elapsed() < std::time::Duration::from_millis(500), "{:?}", start.elapsed());
    }

    #[test]
    fn the_line_under_the_name() {
        assert_eq!(track("a", Environment::Bay, 3, 64_480).detail(), "Bay · 3 laps · 1:04");
        assert_eq!(track("a", Environment::Bay, 0, 5_000).detail(), "Bay · 0:05");
    }
}
