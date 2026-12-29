//! A cup in split screen: its tracks are chosen before the start (`menu_cup`), then it runs through by itself: race,
//! table, next race, and the podium at the end. Or every track is chosen after the table of the race before. Points, table and podium are those of a network cup.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use tmf_mp::cup::Table;
use tmf_render::{CarHandle, DynamicObject, SceneRenderer};

use crate::cup_table::{Area, Sheet};
use crate::mesh_gen;
use crate::podium::{self, Podium};
use crate::split::{Match, Setup};
use crate::split_mode::Mode;

/// How long the table stands between two races, and the podium alone before the result dialog covers it.
const TABLE: Duration = Duration::from_secs(9);
const PODIUM: Duration = Duration::from_secs(9);

/// What was started. Runs without the menu know only their one track, again and again.
struct Plan {
    setup: Setup,
    tracks: Vec<PathBuf>,
    /// `tracks` grows race by race.
    each: bool,
}

/// What comes after a race.
pub enum Step {
    Load(PathBuf, Setup),
    /// The players choose the next track, see [`SplitCup::next`]: those driven so far and the races of the cup.
    Choose(Vec<PathBuf>, u32),
    /// The result dialog, with the players in order.
    Board(Vec<(String, Option<String>)>),
}

#[derive(Default)]
pub struct SplitCup {
    table: Table,
    plan: Option<Plan>,
    podium: Option<Podium>,
    cube: Option<tmf_render::DynamicMeshId>,
    /// The next load is the cup's next race.
    goes_on: bool,
    /// When the next step is due.
    due: Option<Instant>,
    /// The race on screen is over and in the table; the dialog is open.
    entered: bool,
    board: bool,
}

impl SplitCup {
    /// A new cup over these tracks; the first of them. `each`: more of them are chosen on the way.
    pub fn plan(&mut self, setup: Setup, tracks: Vec<PathBuf>, each: bool) -> Option<(PathBuf, Setup)> {
        let first = tracks.first()?.clone();
        self.plan = Some(Plan { setup: setup.clone(), tracks, each });
        self.goes_on = false;
        Some((first, setup))
    }

    /// The track chosen for the next race of a cup that asks for each one.
    pub fn next(&mut self, track: PathBuf) -> Option<(PathBuf, Setup)> {
        let p = self.plan.as_mut().filter(|p| p.each)?;
        p.tracks.push(track.clone());
        self.goes_on = true;
        Some((track, p.setup.clone()))
    }

    /// Before a track is loaded: the next race of the cup, the first of a new one, or something else.
    pub fn begin(&mut self, setup: Option<&Setup>, track: Option<&Path>) {
        (self.podium, self.due, self.entered, self.board) = (None, None, false, false);
        let cup = setup.filter(|s| s.mode.mode == Mode::Cup);
        if !std::mem::take(&mut self.goes_on) || cup.is_none() {
            self.table = Table::default();
        }
        match cup {
            None => self.plan = None,
            Some(s) if self.plan.is_none() => self.plan = track.map(|t| Plan { setup: s.clone(), tracks: vec![t.to_path_buf()], each: false }),
            Some(_) => {}
        }
    }

    /// Who starts where in the race that is loaded, the first place first; `None`: no cup.
    pub fn grid(&self) -> Option<Vec<u8>> {
        let s = &self.plan.as_ref()?.setup;
        Some(self.table.grid(s.mode.order, (0..s.players() as u8).collect()))
    }

    /// "Revenge" after the podium: the same cup from its first race. `None`: no cup is over.
    pub fn again(&mut self) -> Option<(PathBuf, Setup)> {
        self.podium.as_ref()?;
        let p = self.plan.as_mut()?;
        if p.each {
            p.tracks.truncate(1);
        }
        self.goes_on = false;
        Some((p.tracks.first()?.clone(), p.setup.clone()))
    }

    /// The race on screen is over and the next step comes by itself.
    pub fn waiting(&self) -> bool {
        self.due.is_some()
    }

    /// The next step once its time has come.
    pub fn step(&mut self, now: Instant) -> Option<Step> {
        self.due.take_if(|t| now >= *t)?;
        let p = self.plan.as_ref()?;
        if self.podium.is_some() {
            self.board = true;
            let row = |k: u8| (p.setup.names.get(usize::from(k)).cloned().unwrap_or_default(), Some(self.table.total(k).to_string()));
            return Some(Step::Board(self.table.standings().into_iter().map(row).collect()));
        }
        if p.each {
            return Some(Step::Choose(p.tracks.clone(), p.setup.mode.races));
        }
        self.goes_on = true;
        Some(Step::Load(p.tracks.get(self.table.races() % p.tracks.len().max(1))?.clone(), p.setup.clone()))
    }

    /// The table while it is up. `word`: the game's word for "Player".
    pub fn sheet(&self, setup: &Setup, word: &str, total: String) -> Option<Sheet> {
        let area = match (&self.podium, self.board) {
            (Some(_), true) => Area::Board,
            (Some(_), false) => Area::Below,
            (None, _) => Area::Middle,
        };
        let name = |k: u8| setup.name(word, usize::from(k));
        self.entered.then(|| Sheet::new(&self.table, &self.table.standings(), |_| false, name, total, area))?
    }

    pub fn load_shapes(&mut self, on: bool, scene: &mut SceneRenderer) {
        self.cube = on.then(|| podium::block_mesh(scene, &mesh_gen::cube()));
    }

    /// Enters the race that is over; the table shows from now on.
    pub fn race(&mut self, times: &[(u8, Option<u32>)], races: u32, now: Instant) {
        // Items a single track brings along do not change the points in the middle of a cup.
        let rule = self.plan.as_ref().map(|p| p.setup.mode.points).unwrap_or_default();
        self.table.race(times, &rule.table(false));
        self.entered = true;
        let totals: Vec<String> = self.table.standings().into_iter().map(|k| format!("player {} {}", k + 1, self.table.total(k))).collect();
        println!("Split screen cup, race {} of {races}: {}", self.table.races(), totals.join(", "));
        let last = self.table.races() >= races as usize;
        if last {
            self.podium = Some(Podium::new(self.table.standings().into_iter().take(3).collect()));
        }
        self.due = Some(now + if last { PODIUM } else { TABLE });
    }

    /// The end of the cup in every view, instead of the race.
    pub fn show(&mut self, m: &mut Match, own: &mut crate::camera::Camera, car_at: glam::Vec3, car: Option<&CarHandle>, now: Instant) {
        let (Some(p), Some(cube)) = (self.podium.as_mut(), self.cube) else { return };
        p.stand(car_at, now);
        let (eye, target) = p.camera(now);
        own.look_at(eye, target);
        m.riders.iter_mut().for_each(|r| r.camera.look_at(eye, target));
        let mut scene: Vec<DynamicObject> = Vec::new();
        for (place, k) in p.cars() {
            let own_car = usize::from(k).checked_sub(1).and_then(|j| m.riders.get(j)?.car.as_ref());
            if let Some(c) = own_car.or(car) {
                c.objects(&p.car(place).1, None, [1.0; 4], &mut scene);
            }
        }
        p.draw(cube, &mut scene);
        for v in &mut m.views {
            v.clone_from(&scene);
        }
        m.cuts.iter_mut().for_each(Vec::clear);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::split::Layout;
    use crate::split_mode::Settings;
    use tmf_mp::cup::PointRule;
    use tmf_mp::flow::GridOrder;

    fn setup(mode: Mode) -> Setup {
        let mode = Settings { mode, races: 2, ..Default::default() };
        Setup { layout: Layout::default(), devices: vec![crate::split::Device::Scripted; 2], names: vec!["A".into(), "B".into()], mode, extra: Default::default(), stagger_ms: 0 }
    }

    #[test]
    fn a_cup_runs_through_its_tracks_and_ends_on_the_podium() {
        let now = Instant::now();
        let mut c = SplitCup::default();
        let (first, s) = c.plan(setup(Mode::Cup), vec!["a".into(), "b".into()], false).unwrap();
        assert_eq!(first, Path::new("a"));
        c.begin(Some(&s), Some(&first));
        assert_eq!(c.grid(), Some(vec![0, 1]), "by number at first");
        assert!(!c.waiting() && c.step(now).is_none() && c.sheet(&s, "Player", "Total".into()).is_none());
        c.race(&[(0, Some(50_000)), (1, Some(40_000))], 2, now);
        assert!(c.waiting() && c.again().is_none() && c.step(now).is_none(), "the table stands for a while");
        assert!(c.sheet(&s, "Player", "Total".into()).is_some());
        let Some(Step::Load(next, s)) = c.step(now + TABLE) else { panic!("the next race") };
        assert_eq!(next, Path::new("b"));
        c.begin(Some(&s), Some(&next));
        assert_eq!(c.table.races(), 1, "the points stay");
        assert_eq!(c.grid(), Some(vec![0, 1]), "the last one starts first");
        c.race(&[(0, None), (1, Some(40_000))], 2, now);
        let Some(Step::Board(rows)) = c.step(now + PODIUM) else { panic!("the result") };
        assert_eq!(rows[0].0, "B");
        assert!(c.step(now + PODIUM * 9).is_none());
        let (first, s) = c.again().unwrap();
        c.begin(Some(&s), Some(&first));
        assert_eq!((first.as_path(), c.table.races(), c.grid()), (Path::new("a"), 0, Some(vec![0, 1])));
    }

    #[test]
    fn the_order_of_the_grid_is_a_setting() {
        let after = |order: GridOrder| {
            let mut s = setup(Mode::Cup);
            (s.mode.order, s.names) = (order, ["A", "B", "C", "D"].map(String::from).to_vec());
            s.devices = vec![crate::split::Device::Scripted; 4];
            let mut c = SplitCup::default();
            let (first, s) = c.plan(s, vec!["a".into(), "b".into()], false).unwrap();
            c.begin(Some(&s), Some(&first));
            c.race(&[(0, Some(3)), (1, Some(1)), (2, None), (3, Some(2))], 2, Instant::now());
            c.grid().unwrap()
        };
        assert_eq!(after(GridOrder::Reverse), [2, 0, 3, 1]);
        assert_eq!(after(GridOrder::Standings), [1, 3, 0, 2]);
        assert_eq!(after(GridOrder::Joined), [0, 1, 2, 3]);
    }

    #[test]
    fn every_track_can_be_chosen_after_the_race_before() {
        let now = Instant::now();
        let mut c = SplitCup::default();
        let mut s = setup(Mode::Cup);
        s.mode.races = 3;
        let (first, s) = c.plan(s, vec!["a".into()], true).unwrap();
        c.begin(Some(&s), Some(&first));
        for (n, next) in ["b", "a"].into_iter().enumerate() {
            c.race(&[(0, Some(2)), (1, Some(1))], 3, now);
            let Some(Step::Choose(driven, 3)) = c.step(now + TABLE) else { panic!("the choice") };
            assert_eq!((driven.len(), c.waiting(), c.step(now + TABLE * 9).is_none()), (n + 1, false, true), "it waits for the players");
            let (track, s) = c.next(next.into()).unwrap();
            c.begin(Some(&s), Some(&track));
            assert_eq!((track.as_path(), c.table.races(), c.grid()), (Path::new(next), n + 1, Some(vec![0, 1])));
        }
        c.race(&[(0, Some(2)), (1, Some(1))], 3, now);
        assert!(matches!(c.step(now + PODIUM), Some(Step::Board(_))));
        let (first, s) = c.again().unwrap();
        c.begin(Some(&s), Some(&first));
        c.race(&[(0, Some(2)), (1, Some(1))], 3, now);
        let Some(Step::Choose(driven, _)) = c.step(now + TABLE) else { panic!("the choice") };
        assert_eq!(driven, [PathBuf::from("a")]);
        // Something else is driven instead: the cup is over.
        c.begin(None, None);
        assert!(c.next("b".into()).is_none());
    }

    #[test]
    fn a_kart_cup_gives_more_points() {
        let mut s = setup(Mode::Cup);
        s.mode.points = PointRule::Kart;
        let mut c = SplitCup::default();
        let (first, s) = c.plan(s, vec!["a".into()], false).unwrap();
        c.begin(Some(&s), Some(&first));
        c.race(&[(0, Some(2)), (1, Some(1))], 2, Instant::now());
        assert_eq!((c.table.total(0), c.table.total(1)), (12, 15));
    }

    #[test]
    fn anything_else_ends_the_cup() {
        let now = Instant::now();
        let mut c = SplitCup::default();
        let (first, s) = c.plan(setup(Mode::Cup), vec!["a".into(), "b".into()], false).unwrap();
        c.begin(Some(&s), Some(&first));
        c.race(&[(0, Some(1)), (1, Some(2))], 2, now);
        c.begin(None, Some(&first));
        assert!(!c.waiting() && c.grid().is_none() && c.table.races() == 0);
        // Without the menu there is one track.
        let s = setup(Mode::Cup);
        c.begin(Some(&s), Some(&first));
        c.race(&[(0, Some(1)), (1, Some(2))], 2, now);
        assert!(matches!(c.step(now + TABLE), Some(Step::Load(p, _)) if p == first));
    }
}
