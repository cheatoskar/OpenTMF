//! The series of the hot seat mode: the match settings files (`<playlist>` XML) below `Tracks\MatchSettings`, as
//! `CTrackManiaMatchSettings` reads them (analysis of the original executable).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Position of a file without `<sort_index>` (analysis of the original executable).
const DEFAULT_SORT: u32 = 1000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Playlist {
    /// File name without its extension.
    pub name: String,
    sort: u32,
    /// The tracks of the series this installation has.
    pub tracks: Vec<PathBuf>,
    /// Some tracks of the file are missing.
    pub incomplete: bool,
}

/// The tracks of a match and the one being played.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Series {
    tracks: Vec<PathBuf>,
    at: usize,
}

impl Series {
    pub fn new(tracks: Vec<PathBuf>) -> Series {
        Series { tracks, at: 0 }
    }

    /// "Next" on the result board: the following track, after the last one the first again (`ChallengeMainLoop`
    /// analysis of the original executable).
    pub fn advance(&mut self) -> Option<&PathBuf> {
        self.at = if self.at + 1 < self.tracks.len() { self.at + 1 } else { 0 };
        self.tracks.get(self.at)
    }
}

/// Text of the first `<tag>` in `xml` and what follows its end.
fn element<'a>(xml: &'a str, tag: &str) -> Option<(&'a str, &'a str)> {
    let (_, rest) = xml.split_once(&format!("<{tag}>"))?;
    rest.split_once(&format!("</{tag}>"))
}

fn unescape(s: &str) -> String {
    s.trim().replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// Order and tracks (file relative to `Tracks`, UID) of a match settings file; `None` if it is none.
fn parse(xml: &str) -> Option<(u32, Vec<(String, String)>)> {
    let (_, body) = xml.split_once("<playlist")?;
    let sort = element(body, "sort_index").and_then(|(v, _)| v.trim().parse().ok()).unwrap_or(DEFAULT_SORT);
    let mut files = Vec::new();
    let mut rest = body;
    while let Some((challenge, after)) = element(rest, "challenge") {
        let value = |tag| element(challenge, tag).map(|(f, _)| unescape(f)).unwrap_or_default();
        files.push((value("file"), value("ident")));
        rest = after;
    }
    Some((sort, files))
}

/// `rel` below the first of `roots` that has it. Names that lead out of the folder are refused.
fn find_track(rel: &str, roots: &[PathBuf]) -> Option<PathBuf> {
    let parts: Vec<&str> = rel.split(['\\', '/']).collect();
    if parts.iter().any(|p| p.is_empty() || *p == ".." || p.contains(':')) {
        return None;
    }
    roots.iter().map(|r| parts.iter().fold(r.clone(), |d, p| tmf_paths::child_ci(&d, p))).find(|p| p.is_file())
}

/// The installed campaign tracks by UID.
pub fn campaign_tracks(packs: &Path) -> HashMap<String, PathBuf> {
    tmf_library::campaigns(packs).iter().flat_map(|c| c.tracks()).map(|t| (t.uid.clone(), PathBuf::from(&t.path))).collect()
}

fn collect(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    entries.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_uppercase()));
    let (dirs, files): (Vec<_>, Vec<_>) = entries.into_iter().partition(|p| p.is_dir());
    out.extend(files.into_iter().filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("txt"))));
    for d in dirs.iter().filter(|_| depth > 0) {
        collect(d, depth - 1, out);
    }
}

/// The match settings below the `Tracks` folders `roots` (the game's, then the player's), in the order of the page.
/// `by_uid` finds a track that is not at its path (analysis of the original executable): most of the installed series still
/// name the older `Campaigns\Nadeo`.
pub fn load(roots: &[PathBuf], by_uid: impl Fn(&str) -> Option<PathBuf>) -> Vec<Playlist> {
    let mut files = Vec::new();
    for r in roots {
        collect(&tmf_paths::child_ci(r, "MatchSettings"), 12, &mut files);
    }
    let mut list: Vec<Playlist> = files
        .iter()
        .filter_map(|f| {
            let text = String::from_utf8_lossy(&std::fs::read(f).ok()?).into_owned();
            let (sort, names) = parse(&text)?;
            let tracks: Vec<PathBuf> = names.iter().filter_map(|(file, uid)| find_track(file, roots).or_else(|| by_uid(uid))).collect();
            Some(Playlist { name: f.file_stem()?.to_string_lossy().into_owned(), sort, incomplete: tracks.len() < names.len(), tracks })
        })
        .collect();
    list.sort_by_key(|p| p.sort);
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xml(sort: Option<u32>, files: &[&str]) -> String {
        let sort = sort.map(|s| format!("<filter><sort_index>{s}</sort_index></filter>")).unwrap_or_default();
        let c: String = files.iter().map(|f| format!("<challenge>\n<file>{f}</file>\n<ident>{f}</ident></challenge>\n")).collect();
        format!("<?xml version=\"1.0\" encoding=\"utf-8\" ?>\n<playlist>{sort}<startindex>0</startindex>{c}</playlist>")
    }

    #[test]
    fn series_are_sorted_and_know_their_tracks() {
        let dir = std::env::temp_dir().join(format!("tmf-playlists-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (game, user) = (dir.join("game"), dir.join("user"));
        std::fs::create_dir_all(game.join("Campaigns").join("A & B")).unwrap();
        std::fs::write(game.join("Campaigns").join("A & B").join("T1.Challenge.Gbx"), b"x").unwrap();
        std::fs::create_dir_all(game.join("MatchSettings").join("United")).unwrap();
        std::fs::create_dir_all(user.join("MatchSettings")).unwrap();
        let ms = game.join("MatchSettings");
        std::fs::write(ms.join("United").join("Second.txt"), xml(Some(8), &[r"Campaigns\A &amp; B\T1.Challenge.Gbx", r"Campaigns\Gone.Challenge.Gbx"])).unwrap();
        std::fs::write(ms.join("United").join("First.txt"), xml(Some(0), &[r"Campaigns\A &amp; B\T1.Challenge.Gbx"])).unwrap();
        std::fs::write(user.join("MatchSettings").join("Mine.txt"), xml(None, &[r"..\outside.Challenge.Gbx"])).unwrap();
        std::fs::write(user.join("MatchSettings").join("notes.txt"), "no match settings").unwrap();
        let moved = |uid: &str| (uid == "moved").then(|| PathBuf::from("elsewhere"));
        std::fs::write(user.join("MatchSettings").join("Moved.txt"), xml(Some(9), &["moved"])).unwrap();
        let list = load(&[game, user], moved);
        let _ = std::fs::remove_dir_all(&dir);
        let shown: Vec<(&str, usize, bool)> = list.iter().map(|p| (p.name.as_str(), p.tracks.len(), p.incomplete)).collect();
        assert_eq!(shown, [("First", 1, false), ("Second", 1, true), ("Moved", 1, false), ("Mine", 0, true)]);
    }

    #[test]
    fn after_the_last_track_the_first_comes_again() {
        let t = |n: &str| PathBuf::from(n);
        let mut s = Series::new(vec![t("a"), t("b")]);
        assert_eq!(s.advance(), Some(&t("b")));
        assert_eq!(s.advance(), Some(&t("a")));
        assert_eq!(Series::new(vec![t("a")]).advance(), Some(&t("a")));
        assert_eq!(Series::default().advance(), None);
    }

    /// The installed game's series: reference `nacht-2212/hs-04` shows 32, "Stadium White" first, "Nations White" eighth.
    #[test]
    #[ignore = "needs the installed game"]
    fn installed_series_match_the_reference() {
        let packs = crate::packs::find(None).expect("game");
        let root = tmf_paths::resolve_ci(&tmf_paths::game_dir_of(&packs), "GameData/Tracks").expect("tracks");
        let uids = campaign_tracks(&packs);
        let list = load(&[root], |u| uids.get(u).cloned());
        assert_eq!(list.len(), 32);
        let names: Vec<&str> = list.iter().map(|p| p.name.as_str()).take(12).collect();
        assert_eq!(
            names,
            [
                "Stadium White", "Island White", "Desert White", "Rally White", "Bay White", "Coast White", "Snow White", "Nations White",
                "Stadium Green", "Island Green", "Desert Green", "Rally Green"
            ]
        );
        assert_eq!((list[0].tracks.len(), list[7].tracks.len()), (5, 12));
        assert!(list.iter().all(|p| !p.incomplete));
    }
}
