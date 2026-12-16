//! Folder tree over the indexed files: what the original's track and replay browsers show for one directory
//! (`CGameControlCardCtnChallengeInfo` cards: folder card `ClassicChallengeInfoDir`, track card
//! `ClassicChallengeInfo`; header buttons `ButtonUp`, `ButtonFlat`, `ButtonRefresh`; counter `EntryCount`).
//!
//! The index is built once per [`Library`] from the file paths in memory (no file system access), so a listing costs
//! a hash lookup plus a sort of one directory. Only `include_empty_folders` touches the disk (one `read_dir`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::library::Library;
use crate::model::{MapEntry, ReplayEntry};

/// Key of a directory: separators unified, no trailing separator, lower case (TM treats paths case-insensitively).
pub(crate) fn dir_key(p: &str) -> String {
    p.replace('\\', "/").trim_end_matches('/').to_lowercase()
}

#[derive(Default)]
pub(crate) struct DirNode {
    /// Last path component with the spelling of the first file seen.
    name: String,
    path: String,
    subdirs: Vec<String>,
    maps: Vec<u32>,
    replays: Vec<u32>,
}

#[derive(Default)]
pub(crate) struct DirIndex {
    nodes: HashMap<String, DirNode>,
}

impl DirIndex {
    pub(crate) fn build(maps: &[MapEntry], replays: &[ReplayEntry], other_paths: impl Iterator<Item = String>) -> DirIndex {
        let mut ix = DirIndex::default();
        for (i, m) in maps.iter().enumerate() {
            ix.node_of_file(&m.file.path).maps.push(i as u32);
        }
        for (i, r) in replays.iter().enumerate() {
            ix.node_of_file(&r.file.path).replays.push(i as u32);
        }
        for p in other_paths {
            ix.node_of_file(&p);
        }
        ix
    }

    fn node_of_file(&mut self, file: &str) -> &mut DirNode {
        let norm = file.replace('\\', "/");
        let dir = norm.rsplit_once('/').map_or("", |(d, _)| d).to_string();
        self.ensure(&dir)
    }

    /// Creates the node and its ancestors, linking each into its parent.
    fn ensure(&mut self, dir: &str) -> &mut DirNode {
        let key = dir_key(dir);
        if !self.nodes.contains_key(&key) {
            let norm = dir.replace('\\', "/");
            let trimmed = norm.trim_end_matches('/');
            let (parent, name) = trimmed.rsplit_once('/').map_or(("", trimmed), |(p, n)| (p, n));
            self.nodes.insert(key.clone(), DirNode { name: name.to_string(), path: trimmed.to_string(), ..Default::default() });
            if !parent.is_empty() {
                self.ensure(parent).subdirs.push(key.clone());
            }
        }
        self.nodes.get_mut(&key).expect("just inserted")
    }

    fn subtree_counts(&self, key: &str) -> (usize, usize) {
        let Some(n) = self.nodes.get(key) else { return (0, 0) };
        let mut c = (n.maps.len(), n.replays.len());
        for s in &n.subdirs {
            let d = self.subtree_counts(s);
            c.0 += d.0;
            c.1 += d.1;
        }
        c
    }

    fn collect(&self, key: &str, maps: &mut Vec<u32>, replays: &mut Vec<u32>) {
        let Some(n) = self.nodes.get(key) else { return };
        maps.extend(&n.maps);
        replays.extend(&n.replays);
        for s in &n.subdirs {
            self.collect(s, maps, replays);
        }
    }
}

/// One sub-folder card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderEntry {
    pub name: String,
    pub path: PathBuf,
    /// Tracks and replays below it, all levels (0 for an empty folder).
    pub maps: usize,
    pub replays: usize,
}

impl FolderEntry {
    /// The card text of the original: the name with a trailing backslash (`arthurs kacky\`).
    pub fn label(&self) -> String {
        format!("{}\\", self.name)
    }
}

/// One track card: the header data of the file plus the best own time found in the replays.
#[derive(Debug, Clone, Copy)]
pub struct MapRow<'a> {
    /// Environment (`map.environment`), author, thresholds, author time, thumbnail position: from the GBX header.
    pub map: &'a MapEntry,
    /// Fastest replay time of this track (UID) over all indexed replays; `None` without a finish.
    pub best_ms: Option<u32>,
}

impl MapRow<'_> {
    /// Copper cost for `EntryCopperString` (reads the header; call for the visible page only).
    pub fn price(&self, lib: &Library) -> Option<u32> {
        lib.price(self.map)
    }
}

pub struct ListOptions {
    /// `ButtonFlat`: every track below the directory in one list, no folder cards.
    pub flat: bool,
    /// Adds folders that exist on disk but hold no indexed file (one `read_dir` of the directory).
    pub include_empty_folders: bool,
    /// Autosave replays count for `best_ms` (the client's medal logic does the same).
    pub autosaves_count: bool,
    /// Top of the browser: `up` is `None` there.
    pub root: Option<PathBuf>,
}

impl Default for ListOptions {
    fn default() -> Self {
        ListOptions { flat: false, include_empty_folders: false, autosaves_count: true, root: None }
    }
}

/// The content of one directory, in the original's order: folders first (name, case-insensitive), then tracks
/// (raw name with its formatting codes, case-insensitive), replays by file name (case-insensitive).
pub struct DirListing<'a> {
    pub dir: PathBuf,
    /// Target of `ButtonUp`; `None` at the root.
    pub up: Option<PathBuf>,
    pub folders: Vec<FolderEntry>,
    pub maps: Vec<MapRow<'a>>,
    pub replays: Vec<&'a ReplayEntry>,
}

impl DirListing<'_> {
    /// `EntryCount` of the track browser ("Challenges available"): tracks only. The reference shot of
    /// `Challenges\My Challenges\` reads 151, which is the number of tracks there (plus 4 folder cards).
    pub fn count(&self) -> usize {
        self.maps.len()
    }

    /// Cards in the grid: folder cards, then track cards.
    pub fn cards(&self) -> usize {
        self.folders.len() + self.maps.len()
    }

    /// Number of pages with `per_page` cards (the browser's grid has 12 rows; the reference shows 13 pages for
    /// 4 folders + 151 tracks).
    pub fn pages(&self, per_page: usize) -> usize {
        self.cards().div_ceil(per_page.max(1)).max(1)
    }
}

impl Library {
    /// Content of `dir` (absolute path as indexed). See [`ListOptions`] and [`DirListing`].
    pub fn list_dir(&self, dir: &Path, opts: &ListOptions) -> DirListing<'_> {
        let ix = self.dir_index();
        let key = dir_key(&dir.to_string_lossy());
        let mut map_ids = Vec::new();
        let mut replay_ids = Vec::new();
        let mut folders: Vec<FolderEntry> = Vec::new();
        if opts.flat {
            ix.collect(&key, &mut map_ids, &mut replay_ids);
        } else if let Some(n) = ix.nodes.get(&key) {
            map_ids.extend(&n.maps);
            replay_ids.extend(&n.replays);
            for s in &n.subdirs {
                let sub = &ix.nodes[s];
                let (maps, replays) = ix.subtree_counts(s);
                folders.push(FolderEntry { name: sub.name.clone(), path: PathBuf::from(&sub.path), maps, replays });
            }
        }
        if opts.include_empty_folders
            && !opts.flat
            && let Ok(rd) = std::fs::read_dir(dir)
        {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if e.file_type().is_ok_and(|t| t.is_dir()) && !folders.iter().any(|f| f.name.eq_ignore_ascii_case(&name)) {
                    folders.push(FolderEntry { name, path: e.path(), maps: 0, replays: 0 });
                }
            }
        }
        folders.sort_by_key(|f| f.name.to_lowercase());

        let best = self.best_times(opts.autosaves_count);
        let mut maps: Vec<MapRow<'_>> = map_ids
            .into_iter()
            .map(|i| &self.maps()[i as usize])
            .map(|m| MapRow { map: m, best_ms: best.get(m.uid.as_str()).copied() })
            .collect();
        maps.sort_by_cached_key(|r| (r.map.name_raw.to_lowercase(), r.map.file.file_name().to_lowercase()));
        let mut replays: Vec<&ReplayEntry> = replay_ids.into_iter().map(|i| &self.replays()[i as usize]).collect();
        replays.sort_by_cached_key(|r| r.file.file_name().to_lowercase());

        let at_root = opts.root.as_ref().is_some_and(|r| dir_key(&r.to_string_lossy()) == key);
        let up = if at_root { None } else { dir.parent().map(Path::to_path_buf) };
        DirListing { dir: dir.to_path_buf(), up, folders, maps, replays }
    }

    fn dir_index(&self) -> &DirIndex {
        self.dir_index.get_or_init(|| {
            DirIndex::build(&self.maps, &self.replays, self.others.iter().map(|o| o.file.path.clone()))
        })
    }

    fn best_times(&self, autosaves: bool) -> &HashMap<String, u32> {
        let cell = if autosaves { &self.best_with_autosaves } else { &self.best_without_autosaves };
        cell.get_or_init(|| self.best_replays(autosaves).into_iter().filter_map(|(k, r)| Some((k.to_string(), r.time_ms?))).collect())
    }
}

/// Path as the original's header shows it: relative to the `Tracks` folder, backslashes, trailing backslash
/// (`Challenges\My Challenges\`); empty at the Tracks folder itself. `None` when `dir` is not below `tracks`.
pub fn display_path(tracks: &Path, dir: &Path) -> Option<String> {
    let rel = dir.strip_prefix(tracks).ok()?;
    let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    Some(if parts.is_empty() { String::new() } else { format!("{}\\", parts.join("\\")) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gbx::testutil::{map_file, replay_file};
    use std::fs;

    fn fixture(tag: &str) -> (PathBuf, Library) {
        let dir = std::env::temp_dir().join(format!("tmf-library-test-{}-tree-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for d in ["Challenges/My Challenges/Kacky", "Challenges/Downloaded", "Challenges/Empty", "Replays"] {
            fs::create_dir_all(dir.join(d)).unwrap();
        }
        let put = |rel: &str, b: Vec<u8>| fs::write(dir.join(rel), b).unwrap();
        put("Challenges/My Challenges/#This.Challenge.Gbx", map_file("U1", "#This", "Stadium", 60000, None));
        put("Challenges/My Challenges/2_ways.Challenge.Gbx", map_file("U2", "2 ways", "Stadium", 45000, None));
        put("Challenges/My Challenges/b.Challenge.Gbx", map_file("U3", "$fffFirst", "Rally", 39000, None));
        put("Challenges/My Challenges/Kacky/k1.Challenge.Gbx", map_file("U4", "Kacky 1", "Coast", 1000, None));
        put("Challenges/Downloaded/d.Challenge.Gbx", map_file("U5", "Down", "Bay", 5000, None));
        put("Replays/r.Replay.Gbx", replay_file("U2", 46000));
        put("Replays/r2.Replay.Gbx", replay_file("U2", 45500));
        let lib = Library::open_with(&[dir.clone()], &dir.join("cache.bin"), &crate::OpenOptions { threads: Some(2), no_save: true });
        (dir, lib)
    }

    #[test]
    fn listing_has_folders_first_and_tracks_in_raw_name_order() {
        let (dir, lib) = fixture("order");
        let l = lib.list_dir(&dir.join("Challenges").join("My Challenges"), &ListOptions::default());
        assert_eq!(l.folders.iter().map(|f| f.label()).collect::<Vec<_>>(), ["Kacky\\"]);
        assert_eq!((l.folders[0].maps, l.count(), l.cards(), l.pages(12)), (1, 3, 4, 1));
        // '#' < '$' < '2' as in the original's list, not by the clean name.
        assert_eq!(l.maps.iter().map(|r| r.map.name_raw.as_str()).collect::<Vec<_>>(), ["#This", "$fffFirst", "2 ways"]);
        assert_eq!(l.maps[2].best_ms, Some(45500));
        assert_eq!(l.maps[0].best_ms, None);
        assert_eq!(l.maps[0].price(&lib), Some(1), "price of the fixture header");
        assert_eq!(l.maps[1].map.environment, crate::Environment::Rally);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn flat_lists_everything_below_and_up_stops_at_the_root() {
        let (dir, lib) = fixture("flat");
        let root = dir.join("Challenges");
        let flat = lib.list_dir(&root, &ListOptions { flat: true, ..Default::default() });
        assert_eq!((flat.folders.len(), flat.maps.len()), (0, 5));
        let top = lib.list_dir(&root, &ListOptions { root: Some(root.clone()), ..Default::default() });
        assert_eq!(top.up, None);
        assert_eq!(top.folders.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Downloaded", "My Challenges"]);
        let sub = lib.list_dir(&root.join("Downloaded"), &ListOptions { root: Some(root.clone()), ..Default::default() });
        assert_eq!(sub.up, Some(root.clone()));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn empty_folders_only_with_the_option_and_case_is_ignored() {
        let (dir, lib) = fixture("empty");
        let root = dir.join("Challenges");
        assert_eq!(lib.list_dir(&root, &ListOptions::default()).folders.len(), 2);
        let l = lib.list_dir(&root, &ListOptions { include_empty_folders: true, ..Default::default() });
        assert_eq!(l.folders.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Downloaded", "Empty", "My Challenges"]);
        let upper = PathBuf::from(root.to_string_lossy().to_uppercase());
        assert_eq!(lib.list_dir(&upper, &ListOptions::default()).folders.len(), 2);
        let r = lib.list_dir(&dir.join("Replays"), &ListOptions::default());
        assert_eq!(r.replays.iter().map(|x| x.file.file_name()).collect::<Vec<_>>(), ["r.Replay.Gbx", "r2.Replay.Gbx"]);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn header_path_is_relative_to_tracks() {
        let t = Path::new("C:/Docs/Tracks");
        assert_eq!(display_path(t, &t.join("Challenges").join("My Challenges")).as_deref(), Some("Challenges\\My Challenges\\"));
        assert_eq!(display_path(t, t).as_deref(), Some(""));
        assert_eq!(display_path(t, Path::new("D:/x")), None);
    }
}
