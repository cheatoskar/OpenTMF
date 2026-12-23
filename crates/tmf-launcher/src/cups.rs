//! The cups on the servers page (`tmf_library::cups`): which of their tracks are here, and the one being edited. Its
//! tracks are the page's own list.

use std::path::PathBuf;

use tmf_library::cups::{self, Broken, Cup, CupTrack, Folders, MAX_NAME};
use tmf_mp::admin::MAX_RACES;
use tmf_mp::flow::Mode;
use tmf_mp::game::{Game, Pick};

use crate::servers::Chosen;
use crate::strings::servers as S;
use crate::tracks::Tracks;

pub struct Listed {
    pub cup: Cup,
    /// Per track; `None`: it is not on this computer.
    pub files: Vec<Option<PathBuf>>,
}

impl Listed {
    pub fn missing(&self) -> usize {
        self.files.iter().filter(|f| f.is_none()).count()
    }

    /// "4 tracks · 5 laps"
    pub fn detail(&self) -> String {
        let n = self.cup.tracks.len();
        let tracks = format!("{n} {}", if n == 1 { S::TRACK_WORD() } else { S::TRACKS_WORD() });
        match self.cup.laps {
            Some(1) => format!("{tracks} · 1 {}", S::LAP_WORD()),
            Some(l) => format!("{tracks} · {l} {}", S::LAPS_WORD()),
            None => tracks,
        }
    }
}

/// The cup whose tracks are chosen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Open {
    pub cup: Cup,
    /// Being typed.
    pub name: String,
    /// Those that are not here; they stay in the cup until they are removed.
    pub missing: Vec<CupTrack>,
    pub asks_delete: bool,
}

#[derive(Default)]
pub struct Cups {
    root: Option<PathBuf>,
    pub folders: Folders,
    pub list: Vec<Listed>,
    pub broken: Vec<Broken>,
    pub open: Option<Open>,
}

impl Cups {
    pub fn new(root: Option<PathBuf>, folders: Folders) -> Cups {
        Cups { root, folders, ..Default::default() }
    }

    /// Reads the folder again and looks for the tracks.
    pub fn refresh(&mut self, tracks: &Tracks) {
        let (own, broken) = self.root.as_deref().map(cups::list).unwrap_or_default();
        self.broken = broken;
        let find = |c: &Cup, t: &CupTrack| {
            let file = self.folders.find(c, t, |uid| tracks.by_uid(uid).map(|t| t.path.clone()))?;
            // As the list of tracks writes it, so that both know it is the same one.
            Some(tracks.at(&file).map_or(file, |t| t.path.clone()))
        };
        self.list = cups::shipped().into_iter().chain(own).map(|cup| Listed { files: cup.tracks.iter().map(|t| find(&cup, t)).collect(), cup }).collect();
    }

    pub fn is_open(&self, l: &Listed) -> bool {
        self.open.as_ref().is_some_and(|o| o.cup.dir == l.cup.dir && o.cup.name == l.cup.name)
    }

    /// The tracks of a cup and what is wrong with the others.
    pub fn read(l: &Listed) -> (Vec<Chosen>, Vec<CupTrack>, Vec<String>) {
        let (mut chosen, mut missing, mut errors) = (Vec::<Chosen>::new(), Vec::new(), Vec::new());
        for (t, file) in l.cup.tracks.iter().zip(&l.files) {
            let name = if t.name.is_empty() { &t.file } else { &t.name };
            match file.as_deref().map(Chosen::read) {
                Some(Ok(c)) if chosen.iter().any(|o| o.is(&c.path)) => {}
                Some(Ok(c)) => chosen.push(c),
                Some(Err(e)) => {
                    errors.push(e);
                    missing.push(t.clone());
                }
                None => {
                    errors.push(format!("{} {name}", S::NOT_INSTALLED()));
                    missing.push(t.clone());
                }
            }
        }
        (chosen, missing, errors)
    }

    /// Saves these tracks as the open cup, or as a new one.
    pub fn save(&mut self, chosen: &[Chosen], laps: Option<u32>, as_new: bool, tracks: &Tracks) -> Result<String, String> {
        let root = self.root.clone().ok_or("There is no folder for cups.")?;
        let open = self.open.clone().unwrap_or_default();
        let mut cup = Cup { name: open.name, laps, tracks: Vec::new(), ..open.cup };
        if as_new {
            (cup.dir, cup.picture) = (None, None);
        }
        if open.missing.len() + chosen.len() > cups::MAX_TRACKS {
            return Err(format!("A cup has at most {} tracks.", cups::MAX_TRACKS));
        }
        for c in chosen {
            let (from, file) = self.folders.name(&cup, &c.path).ok_or_else(|| format!("\"{}\" is not in one of the game's track folders.", c.title))?;
            let uid = tracks.at(&c.path).map(|t| t.uid.clone()).unwrap_or_default();
            cup.tracks.push(CupTrack { from, file, uid, name: cups::clean_name(&c.title) });
        }
        cup.tracks.extend(open.missing.iter().cloned());
        cup.save(&root)?;
        let name = cup.name.clone();
        self.open = Some(Open { name: name.clone(), cup, missing: open.missing, asks_delete: false });
        self.refresh(tracks);
        Ok(name)
    }

    /// Deletes the open cup; its tracks stay chosen.
    pub fn delete(&mut self, tracks: &Tracks) -> Result<(), String> {
        let root = self.root.as_ref().ok_or("There is no folder for cups.")?;
        self.open.as_ref().ok_or("No cup is open.")?.cup.delete(root)?;
        self.open = None;
        self.refresh(tracks);
        Ok(())
    }

    /// A name for a cup that has none yet.
    pub fn name(&mut self) -> &mut String {
        &mut self.open.get_or_insert_default().name
    }
}

pub const MAX_CUP_NAME: usize = MAX_NAME;

/// Makes the game a cup over so many tracks; points, add-ons and the start order stay.
pub fn set_game(g: &mut Game, tracks: usize, laps: Option<u32>) {
    g.session = Mode::Cup;
    g.races = tracks.clamp(1, usize::from(MAX_RACES)) as u8;
    g.laps = laps;
    (g.pick, g.tracks) = (Pick::InTurn, Vec::new());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    struct Dir(PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn setup(tag: &str) -> (Dir, Cups) {
        let d = Dir(std::env::temp_dir().join(format!("tmf-launcher-cups-{tag}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&d.0);
        std::fs::create_dir_all(d.0.join("docs")).unwrap();
        for n in ["A", "B", "C"] {
            std::fs::write(d.0.join(format!("docs/{n}.Challenge.Gbx")), "x").unwrap();
        }
        let folders = Folders { tracks: vec![d.0.join("docs")], ..Default::default() };
        let c = Cups::new(Some(d.0.join("cups")), folders);
        (d, c)
    }

    fn chosen(d: &Dir, names: &[&str]) -> Vec<Chosen> {
        names.iter().map(|n| Chosen { path: d.0.join(format!("docs/{n}.Challenge.Gbx")), title: n.to_string(), ..Default::default() }).collect()
    }

    fn names(l: &Listed) -> Vec<&str> {
        l.cup.tracks.iter().map(|t| t.name.as_str()).collect()
    }

    #[test]
    fn a_cup_is_made_sorted_renamed_and_deleted() {
        let (d, mut c) = setup("edit");
        let none = Tracks::default();
        c.refresh(&none);
        let shipped = c.list.len();
        assert!(c.list.iter().all(|l| l.missing() == 4), "no game here");
        assert!(c.save(&chosen(&d, &["A"]), None, true, &none).is_err(), "without a name");
        *c.name() = "Mine".into();
        c.save(&chosen(&d, &["A", "B", "C"]), Some(3), true, &none).unwrap();
        assert_eq!((c.list.len(), names(&c.list[shipped])), (shipped + 1, vec!["A", "B", "C"]));
        assert!(c.is_open(&c.list[shipped]) && c.list[shipped].missing() == 0);
        assert_eq!(c.list[shipped].detail(), "3 tracks · 3 laps");

        *c.name() = "Yours".into();
        c.save(&chosen(&d, &["C", "A"]), None, false, &none).unwrap();
        let l = &c.list[shipped];
        assert_eq!((c.list.len(), l.cup.name.as_str(), names(l), l.cup.laps), (shipped + 1, "Yours", vec!["C", "A"], None));
        assert_eq!(l.cup.dir, Some(d.0.join("cups").join("Mine")), "the folder keeps its name");

        c.save(&chosen(&d, &["C"]), None, true, &none).unwrap();
        assert_eq!(c.list.len(), shipped + 2);
        c.delete(&none).unwrap();
        assert!(c.list.len() == shipped + 1 && c.open.is_none() && c.delete(&none).is_err());
        assert!(d.0.join("docs/C.Challenge.Gbx").is_file());
    }

    #[test]
    fn a_missing_track_stays_in_the_cup() {
        let (d, mut c) = setup("missing");
        let none = Tracks::default();
        *c.name() = "Mine".into();
        c.save(&chosen(&d, &["A", "B"]), None, true, &none).unwrap();
        std::fs::remove_file(d.0.join("docs/A.Challenge.Gbx")).unwrap();
        c.refresh(&none);
        let l = c.list.last().unwrap();
        assert_eq!((l.missing(), l.files[0].is_none()), (1, true));
        // "B" is no real track either: both are named.
        let (read, missing, errors) = Cups::read(l);
        assert_eq!((read.len(), missing.len(), errors.len()), (0, 2, 2));
        c.open = Some(Open { name: l.cup.name.clone(), cup: l.cup.clone(), missing: missing[..1].to_vec(), asks_delete: false });
        c.save(&chosen(&d, &["B"]), None, false, &none).unwrap();
        assert_eq!(names(c.list.last().unwrap()), ["B", "A"]);
    }

    #[test]
    fn tracks_from_elsewhere_are_refused() {
        let (d, mut c) = setup("foreign");
        *c.name() = "Mine".into();
        let foreign = [Chosen { path: d.0.join("X.Challenge.Gbx"), title: "X".into(), ..Default::default() }];
        assert!(c.save(&foreign, None, true, &Tracks::default()).unwrap_err().contains("\"X\""));
        assert!(!Path::new(&d.0.join("cups")).exists());
        let many = chosen(&d, &["A"; cups::MAX_TRACKS + 1]);
        assert!(c.save(&many, None, true, &Tracks::default()).is_err());
    }

    #[test]
    fn a_cup_sets_races_and_laps_and_keeps_the_rest() {
        let mut g = Game { points: vec![5, 3], pick: Pick::Listed, tracks: vec!["a".repeat(64)], ..Default::default() };
        g.modes.items = true;
        set_game(&mut g, 4, Some(5));
        assert_eq!((g.session, g.races, g.laps, g.pick, g.tracks.len()), (Mode::Cup, 4, Some(5), Pick::InTurn, 0));
        assert!(g.modes.items && g.points == [5, 3] && g.check().is_ok());
        set_game(&mut g, 200, None);
        assert_eq!((g.races, g.laps), (MAX_RACES, None));
        set_game(&mut g, 0, None);
        assert!(g.races == 1 && g.check().is_ok());
    }
}
