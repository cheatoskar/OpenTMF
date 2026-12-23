//! Our page of the plugin menu (Insert), "OpenTMF": the add-ons of the running race with their settings, improved
//! visuals and the shader packages. The rows of the modes are those of the checklist before a race (`menu_modes`).
//!
//! What only changes the picture works at once. A mode belongs to a race from its first tick (`experiment`), so those
//! changes are collected and then the race is loaded again, once: without modes it is the ordinary race, with records.

use crate::experiment;
use crate::input::PadNav;
use crate::menu::menu_modes::{self, Line, Picker, Purpose};
use crate::sim_factory::TrackRequest;
use crate::split::Setup;
use crate::{App, Phase, sicht, split_mode, track3d};
use std::path::PathBuf;
use tmf_menu::screens::CheckValue;
use tmf_modes::options::RaceModes;
use tmf_mp::game::{Play, clash};
use tmf_plugins::page::{self, Kind, Row};
use tmf_plugins::shader::Look;
use tmf_scene::Mode;
use tmf_ui::addons::Addons;
use winit::event::{ElementState, WindowEvent};
use winit::keyboard::{KeyCode, PhysicalKey};

pub const NAME: &str = "OpenTMF";
const SEAT: &str = "firstperson";

#[derive(Default)]
pub struct ModesPage {
    /// The changes since the race began, on top of what runs.
    picker: Option<Picker>,
    /// The match on screen as it was asked for: a mode can make another match of it (`modes::prepare`).
    asked: Option<Setup>,
    rows: Vec<Row>,
    acts: Vec<Act>,
    /// The row the controller is on.
    focus: Option<usize>,
}

impl ModesPage {
    pub fn asked(&mut self, setup: Option<&Setup>) {
        self.asked = setup.cloned();
    }

    /// The race is over, and with it what was not applied.
    pub fn forget(&mut self) {
        self.picker = None;
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Act {
    None,
    Line(Line),
    /// Out of the list of items.
    Done,
    Apply,
    Discard,
    Seat,
    Improved,
    /// A shader package and what its switch makes of it.
    Look(String, bool),
}

/// Who decides about the modes of the race on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Solo,
    Split(Play),
    Server,
    /// Nobody now; the text says why.
    Fixed(&'static str),
}

const NO_RACE: &str = "|Modes|What changes the race is chosen before the start, or here while driving.";
const CUP: &str = "|Modes|What changes the race stays as it is during a cup.";
const HOT_SEAT: &str = "|Modes|What changes the race cannot be chosen in hot seat.";

struct View<'a> {
    added: &'a Addons,
    place: Place,
    /// What runs now, as [`running`] says.
    base: &'a RaceModes,
    /// Modes the track brought.
    track: &'a [&'static str],
    seat: bool,
    improved: bool,
    looks: &'a [Look],
}

/// The player's part of what runs. The settings of what is off are those of the last time.
fn running(saved: &RaceModes, runs: RaceModes, track: &[&str]) -> RaceModes {
    let mine = |m: &String| (experiment::CHOICES.contains(&m.as_str()) || m == "firewater") && !track.contains(&m.as_str());
    let modes: Vec<String> = runs.modes.into_iter().filter(mine).collect();
    let options = if modes.is_empty() { saved.options.clone() } else { runs.options };
    RaceModes { modes, options }
}

/// Whether two choices make different races.
fn differ(added: &Addons, play: Play, a: &RaceModes, b: &RaceModes) -> bool {
    let picked = |c| experiment::picked(added, c, play);
    let (x, y) = (&a.options, &b.options);
    picked(a) != picked(b)
        || picked(a).iter().any(|m| match *m {
            "items" => x.items != y.items,
            "portal" => x.portal != y.portal,
            "coop" => x.coop != y.coop,
            "collision" => x.collision != y.collision,
            _ => false,
        })
}

fn picker_of(place: Place, base: &RaceModes, added: &Addons) -> Option<Picker> {
    let (purpose, play) = match place {
        Place::Solo => (Purpose::Solo(PathBuf::new()), Play::Alone),
        Place::Split(play) => (Purpose::Split, play),
        // What runs there goes together, or the server had refused it.
        Place::Server => (Purpose::Server, Play::Race),
        Place::Fixed(_) => return None,
    };
    Some(Picker::new(purpose, play, base.clone(), added))
}

/// The lines of the window before a race, here with the settings of every ticked mode under it.
fn lines(p: &Picker, added: &Addons) -> Vec<Line> {
    let mut out = Vec::new();
    for l in menu_modes::lines(p, added) {
        match l {
            Line::Mode(m) => {
                out.push(l);
                if p.on(m) {
                    out.extend(menu_modes::settings(m, &p.purpose));
                }
            }
            Line::Preset | Line::Item(_) => out.push(l),
            _ => {}
        }
    }
    out
}

fn rows(v: &View, changed: Option<&Picker>, tr: &dyn Fn(&str) -> String) -> Vec<(Row, Act)> {
    let make = |label: String, kind: Kind, act: Act| (Row { label, status: String::new(), kind, enabled: true, sub: false, focus: false }, act);
    let note = |text: &str| make(tr(text), Kind::Note, Act::None);
    let heading = |text: &str| make(tr(text), Kind::Heading, Act::None);
    let now = picker_of(v.place, v.base, v.added);
    let picker = changed.or(now.as_ref());
    let mut out = Vec::new();

    if let Some(p) = picker.filter(|p| p.items.is_some()) {
        out.push(heading("|Modes|Which items"));
        for l in lines(p, v.added) {
            let r = menu_modes::row(p, l, v.added, tr);
            out.push(make(r.text, Kind::Switch(matches!(r.value, CheckValue::Lamp(true))), Act::Line(l)));
        }
        out.push(make(String::new(), Kind::Button(tr("|Modes|Done")), Act::Done));
        return out;
    }

    out.push(heading("|Modes|Add-ons (preview)"));
    if v.added.unlocks(SEAT) {
        out.push(make(tr("|Modes|First Person"), Kind::Switch(v.seat), Act::Seat));
    }
    if let Some(p) = picker {
        for l in lines(p, v.added) {
            let r = menu_modes::row(p, l, v.added, tr);
            let kind = match r.value {
                CheckValue::Lamp(on) => Kind::Switch(on),
                CheckValue::Text(t) if l == Line::Items => Kind::Button(t),
                CheckValue::Text(t) => Kind::Choice(t),
            };
            let (mut row, act) = make(r.text, kind, Act::Line(l));
            row.sub = !matches!(l, Line::Preset | Line::Mode(_));
            match l {
                Line::Mode(m) if v.track.contains(&m) => {
                    (row.kind, row.enabled) = (Kind::Switch(true), false);
                    row.status = tr("|Modes|The track has it");
                }
                // Only what runs: nobody here can add to it.
                Line::Mode(m) if v.place == Place::Server && !p.draft.has(m) => continue,
                Line::Mode(m) if v.place != Place::Server => {
                    let why = clash(p.play, m);
                    row.enabled = why.is_none();
                    row.status = tr(why.map_or("|Modes|Restarts the run", menu_modes::reason));
                }
                _ => {}
            }
            row.enabled &= v.place != Place::Server;
            out.push((row, act));
            if let Line::Mode(m) = l
                && p.on(m)
            {
                let (mut about, act) = make(menu_modes::about(m, p, tr), Kind::Note, Act::None);
                about.sub = true;
                out.push((about, act));
            }
        }
        if changed.is_some_and(|p| differ(v.added, p.play, &p.draft, v.base)) {
            out.push(make(tr("|Modes|Changed"), Kind::Button(tr("|Modes|Restart the run")), Act::Apply));
            out.push(make(String::new(), Kind::Button(tr("|Modes|Discard")), Act::Discard));
        }
    }
    let modes = !experiment::choices(v.added).is_empty();
    match v.place {
        _ if v.added.added.is_empty() && v.place != Place::Server => out.push(note("|Modes|Add-ons are added in the launcher.")),
        Place::Server => out.push(note("|Modes|These modes are set by the server.")),
        Place::Fixed(why) if modes => out.push(note(why)),
        _ => {}
    }

    out.push(heading("|Modes|Graphics"));
    let mut improved = make(tr("|Modes|Improved visuals"), Kind::Switch(v.improved), Act::Improved);
    if v.improved && v.looks.iter().any(|l| l.on && l.note.is_empty()) {
        improved.0.status = tr("|Modes|Paused while a shader pack is on");
    }
    out.push(improved);
    for l in v.looks {
        let mut r = make(l.name.clone(), Kind::Switch(l.on), Act::Look(l.id.clone(), !l.on));
        r.0.status.clone_from(&l.note);
        out.push(r);
    }
    out
}

/// The next row a controller can use from `at`, round the ends.
fn step_focus(rows: &[Row], acts: &[Act], at: Option<usize>, down: bool) -> Option<usize> {
    let usable: Vec<usize> = (0..rows.len()).filter(|i| rows[*i].enabled && acts[*i] != Act::None).collect();
    let n = usable.len();
    let next = match at.and_then(|at| usable.iter().position(|i| *i == at)) {
        Some(i) if down => (i + 1) % n,
        Some(i) => (i + n - 1) % n,
        None => 0,
    };
    usable.get(next).copied()
}

impl App {
    fn modes_place(&self) -> Place {
        let Phase::Race(race) = &self.phase else { return Place::Fixed(NO_RACE) };
        if self.net.is_some() {
            Place::Server
        } else if self.hotseat.is_some() {
            Place::Fixed(HOT_SEAT)
        } else if race.mode != Mode::Live || race.watching || self.parked.is_some() {
            Place::Fixed(NO_RACE)
        } else if race.split.is_none() {
            Place::Solo
        } else if self.split_setup.as_ref().is_some_and(|s| s.mode.mode == split_mode::Mode::Cup) {
            Place::Fixed(CUP)
        } else {
            Place::Split(self.modes_page.asked.as_ref().map_or(Play::Race, |s| s.mode.mode.play()))
        }
    }

    fn modes_running(&self, place: Place) -> (RaceModes, Vec<&'static str>) {
        let track: Vec<_> = if place == Place::Server { Vec::new() } else { experiment::CHOICES.into_iter().filter(|m| experiment::of_the_track(m)).collect() };
        let saved = &self.ui.settings.race_modes;
        let saved = if matches!(place, Place::Split(_)) { &saved.split } else { &saved.solo };
        (running(saved, experiment::running(), &track), track)
    }

    /// Between frames: what was clicked, then the rows for the next frame.
    pub(crate) fn modes_page_frame(&mut self) {
        if !self.plugins.menu_takes_input() {
            self.modes_page.focus = None;
            return;
        }
        while let Some((row, step)) = page::take_click() {
            self.modes_page_act(row, step);
        }
        self.modes_page_show();
    }

    fn modes_page_show(&mut self) {
        let place = self.modes_place();
        let (base, track) = self.modes_running(place);
        let view = View {
            added: &self.ui.settings.addons,
            place,
            base: &base,
            track: &track,
            seat: sicht::seat_on(),
            improved: self.ui.settings.graphics.improved_look,
            looks: &tmf_plugins::shader::looks(),
        };
        let menu = self.menu.as_ref();
        let tr = |m: &str| menu.map_or_else(|| m.rsplit('|').next().unwrap_or(m).to_string(), |f| f.translate(m));
        let (mut rows, acts): (Vec<Row>, Vec<Act>) = rows(&view, self.modes_page.picker.as_ref(), &tr).into_iter().unzip();
        let p = &mut self.modes_page;
        if let Some(f) = p.focus {
            // Rows above came or went: the focus stays with what it was on.
            let same = p.acts.get(f).and_then(|a| acts.iter().position(|b| b == a));
            p.focus = same.or_else(|| step_focus(&rows, &acts, None, true));
            if let Some(r) = p.focus.and_then(|f| rows.get_mut(f)) {
                r.focus = true;
            }
        }
        p.acts = acts;
        if p.rows != rows {
            page::set(NAME, &rows);
            p.rows = rows;
        }
    }

    fn modes_page_act(&mut self, row: usize, step: i32) {
        let Some(act) = self.modes_page.acts.get(row).cloned().filter(|_| self.modes_page.rows.get(row).is_some_and(|r| r.enabled)) else { return };
        println!("OpenTMF page: {act:?}");
        match act {
            Act::None => {}
            Act::Line(line) => {
                let place = self.modes_place();
                if self.modes_page.picker.is_none() {
                    self.modes_page.picker = picker_of(place, &self.modes_running(place).0, &self.ui.settings.addons);
                }
                let Some(p) = self.modes_page.picker.as_mut() else { return };
                if step < 0 { menu_modes::turn_back(p, line, &self.ui.settings.addons) } else { menu_modes::turn(p, line, &self.ui.settings.addons) }
            }
            Act::Done => {
                if let Some(p) = self.modes_page.picker.as_mut() {
                    p.items = None;
                }
            }
            Act::Discard => self.modes_page.picker = None,
            Act::Apply => self.modes_page_apply(),
            Act::Seat => self.switch_seat(),
            Act::Improved => {
                let g = &mut self.ui.settings.graphics;
                g.improved_look = !g.improved_look;
                self.save_settings();
            }
            Act::Look(id, on) => tmf_plugins::set_plugin_enabled(&id, on),
        }
    }

    fn switch_seat(&mut self) {
        experiment::set_view(SEAT, !sicht::seat_on());
        let others = match &mut self.phase {
            Phase::Race(r) => r.split.as_deref_mut().map(|m| m.riders.iter_mut()),
            _ => None,
        };
        self.sicht.seats(self.load_env, others.into_iter().flatten().map(|r| &mut r.sight));
    }

    /// Loads the race on screen again with the changed modes, kept like the choice before a race.
    fn modes_page_apply(&mut self) {
        let place = self.modes_place();
        let Some((draft, play)) = self.modes_page.picker.take().map(|p| (p.draft, p.play)) else { return };
        let Phase::Race(race) = &self.phase else { return };
        let from_menu = race.from_menu;
        let split = match place {
            Place::Solo => None,
            Place::Split(_) => match self.modes_page.asked.clone() {
                Some(s) => Some(s),
                None => return,
            },
            _ => return,
        };
        let mut kept = self.ui.settings.race_modes.clone();
        *if split.is_some() { &mut kept.split } else { &mut kept.solo } = draft.clone();
        if self.ui.settings.race_modes != kept {
            self.ui.settings.race_modes = kept;
            self.save_settings();
        }
        let picked = experiment::picked(&self.ui.settings.addons, &draft, play);
        println!("OpenTMF page: the race starts again with {picked:?}");
        let extra = RaceModes { modes: picked.into_iter().map(String::from).collect(), options: draft.options };

        let request = TrackRequest {
            path: self.race_track.clone(),
            mode: Some(Mode::Live),
            packs: self.packs.clone(),
            mock: self.args.mock,
            autopilot: false,
            record: split.is_none() && !self.args.mock && !self.args.automated(),
            match_run: false,
        };
        track3d::again();
        tmf_plugins::input::set_menu(false);
        if let Some(m) = self.menu.as_mut() {
            m.close_race_menu();
        }
        match split {
            Some(setup) => {
                self.split_next = Some(Setup { extra, ..setup });
                self.start_load(request, None, from_menu);
            }
            None => {
                let ghosts = self.race_ghosts.clone();
                self.solo_extra = extra;
                self.load_with_ghosts(request, ghosts, from_menu);
            }
        }
        // The player is at the car already.
        self.load_ack = true;
    }

    /// Controller and arrow keys while the menu is open.
    pub(crate) fn modes_page_nav(&mut self, presses: &[PadNav]) {
        for nav in presses {
            let list = self.modes_page.picker.as_mut().filter(|p| p.items.is_some());
            match (nav, list) {
                (PadNav::Back, Some(p)) if page::shown() => p.items = None,
                (PadNav::Back, _) => {
                    tmf_plugins::input::set_menu(false);
                    return;
                }
                _ if !page::shown() => page::show(),
                (PadNav::Up | PadNav::Down, _) => {
                    let p = &mut self.modes_page;
                    p.focus = step_focus(&p.rows, &p.acts, p.focus, *nav == PadNav::Down);
                }
                (PadNav::Left | PadNav::Right | PadNav::Accept, _) => {
                    let Some(f) = self.modes_page.focus else { continue };
                    // Left and right are for values; a button wants the button.
                    let button = matches!(self.modes_page.rows.get(f), Some(Row { kind: Kind::Button(_), .. }));
                    if *nav == PadNav::Accept || !button {
                        self.modes_page_act(f, if *nav == PadNav::Left { -1 } else { 1 });
                    }
                }
            }
            self.modes_page_show();
        }
    }

    /// The open menu keeps every key press from the car and the menus under it; the screenshot key stays.
    pub(crate) fn modes_page_key(&mut self, event: &WindowEvent) -> bool {
        let WindowEvent::KeyboardInput { event: k, .. } = event else { return false };
        let PhysicalKey::Code(code) = k.physical_key else { return false };
        if k.state != ElementState::Pressed || !self.plugins.menu_takes_input() || self.keys.map().actions(code).any(|a| a == crate::Action::Screenshot) {
            return false;
        }
        let nav = match code {
            KeyCode::ArrowUp => PadNav::Up,
            KeyCode::ArrowDown => PadNav::Down,
            KeyCode::ArrowLeft => PadNav::Left,
            KeyCode::ArrowRight => PadNav::Right,
            KeyCode::Enter | KeyCode::NumpadEnter if !k.repeat => PadNav::Accept,
            _ => return true,
        };
        if page::shown() {
            self.modes_page_nav(&[nav]);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn added(ids: &[&str]) -> Addons {
        Addons { added: ids.iter().map(|s| s.to_string()).collect() }
    }

    fn all() -> Addons {
        added(&["kart", "portal", "coop", "collision", "firstperson", "track3d"])
    }

    fn view<'a>(added: &'a Addons, place: Place, base: &'a RaceModes) -> View<'a> {
        View { added, place, base, track: &[], seat: true, improved: false, looks: &[] }
    }

    fn shown(v: &View, p: Option<&Picker>) -> Vec<(Row, Act)> {
        rows(v, p, &|m| m.rsplit('|').next().unwrap_or(m).to_string())
    }

    fn acts(v: &View, p: Option<&Picker>) -> Vec<Act> {
        shown(v, p).into_iter().filter(|(r, a)| r.enabled && *a != Act::None).map(|(_, a)| a).collect()
    }

    #[test]
    fn every_change_of_the_race_is_announced_and_collected() {
        let (a, base) = (all(), RaceModes::default());
        let v = view(&a, Place::Split(Play::Laps), &base);
        for (r, act) in shown(&v, None) {
            assert_eq!(r.status == "Restarts the run", matches!(act, Act::Line(Line::Mode(_))), "{r:?}");
        }
        assert!(!acts(&v, None).contains(&Act::Apply));
        let mut p = picker_of(Place::Split(Play::Laps), &base, &a).unwrap();
        for m in ["portal", "collision", "coop"] {
            menu_modes::turn(&mut p, Line::Mode(m), &a);
        }
        let now = acts(&v, Some(&p));
        assert_eq!(now.iter().filter(|x| **x == Act::Apply).count(), 1, "one restart for all of them");
        assert!(now.contains(&Act::Line(Line::Reach)) && now.contains(&Act::Line(Line::Bounce)));
        for m in ["portal", "collision", "coop"] {
            menu_modes::turn(&mut p, Line::Mode(m), &a);
        }
        assert!(!acts(&v, Some(&p)).contains(&Act::Apply), "back to what runs");
    }

    #[test]
    fn a_setting_counts_only_with_its_mode() {
        let a = all();
        let mut c = RaceModes::default();
        c.options.portal.distance = 50;
        assert!(!differ(&a, Play::Alone, &c, &RaceModes::default()));
        let mut with = RaceModes::default();
        with.set("portal", true);
        c.set("portal", true);
        assert!(differ(&a, Play::Alone, &c, &with) && differ(&a, Play::Alone, &c, &RaceModes::default()));
        c.set("collision", true);
        c.options.portal.distance = with.options.portal.distance;
        assert!(!differ(&a, Play::Alone, &c, &with) && differ(&a, Play::Race, &c, &with), "alone there is nobody to hit");
    }

    #[test]
    fn alone_there_is_what_works_alone() {
        let (a, base) = (all(), RaceModes::default());
        let v = view(&a, Place::Solo, &base);
        let modes = ["items", "portal"].map(|m| Act::Line(Line::Mode(m)));
        assert_eq!(acts(&v, None), [Act::Seat].into_iter().chain(modes).chain([Act::Improved]).collect::<Vec<_>>());
        let none = added(&[]);
        assert_eq!(acts(&view(&none, Place::Solo, &base), None), [Act::Improved]);
    }

    #[test]
    fn what_does_not_go_with_the_race_is_grey_and_says_why() {
        let a = all();
        let mut base = RaceModes::default();
        base.set("coop", true);
        for play in Play::ALL {
            let place = if play == Play::Alone { Place::Solo } else { Place::Split(play) };
            for (r, act) in shown(&view(&a, place, &base), None) {
                let Act::Line(Line::Mode(m)) = act else { continue };
                let why = clash(play, m).map(|c| menu_modes::reason(c).trim_start_matches("|Modes|"));
                assert_eq!((r.enabled, r.status.as_str()), (why.is_none(), why.unwrap_or("Restarts the run")), "{play:?} {m}");
                assert_eq!(r.kind, Kind::Switch(m == "coop" && why.is_none()));
            }
        }
        let common = |play| shown(&view(&a, Place::Split(play), &base), None).iter().any(|(r, _)| r.label.contains("starts together"));
        assert!(common(Play::Race) && !common(Play::Laps), "only a time attack becomes another race");
    }

    #[test]
    fn a_server_only_shows_what_runs() {
        let a = all();
        let mut base = RaceModes::default();
        base.set("portal", true);
        let v = view(&a, Place::Server, &base);
        assert_eq!(acts(&v, None), [Act::Seat, Act::Improved]);
        let modes: Vec<_> = shown(&v, None).into_iter().filter(|(_, x)| matches!(x, Act::Line(Line::Mode(_)))).collect();
        assert_eq!((modes.len(), &modes[0].0.kind), (1, &Kind::Switch(true)));
        for why in [NO_RACE, CUP, HOT_SEAT] {
            assert_eq!(acts(&view(&a, Place::Fixed(why), &base), None), [Act::Seat, Act::Improved]);
        }
    }

    #[test]
    fn what_the_track_brought_stays() {
        let (a, saved) = (all(), RaceModes::default());
        let mut runs = RaceModes::default();
        runs.set("portal", true);
        runs.set("collision", true);
        runs.set("track3d", true);
        runs.options.collision.bounce = 60;
        let base = running(&saved, runs, &["portal"]);
        assert_eq!((base.modes.as_slice(), base.options.collision.bounce), (&["collision".to_string()][..], 60));
        let v = View { track: &["portal"], ..view(&a, Place::Split(Play::Race), &base) };
        let (row, _) = shown(&v, None).into_iter().find(|(_, x)| *x == Act::Line(Line::Mode("portal"))).unwrap();
        assert!(!row.enabled && row.kind == Kind::Switch(true));
    }

    #[test]
    fn the_controller_walks_over_what_can_be_used() {
        let (a, base) = (added(&["portal", "firstperson"]), RaceModes::default());
        let (rows, acts): (Vec<_>, Vec<_>) = shown(&view(&a, Place::Solo, &base), None).into_iter().unzip();
        let mut at = None;
        let mut seen = Vec::new();
        for _ in 0..4 {
            at = step_focus(&rows, &acts, at, true);
            seen.push(acts[at.unwrap()].clone());
        }
        assert_eq!(seen, [Act::Seat, Act::Line(Line::Mode("portal")), Act::Improved, Act::Seat]);
        at = step_focus(&rows, &acts, at, false);
        assert_eq!(acts[at.unwrap()], Act::Improved);
        assert_eq!(step_focus(&[], &[], None, true), None);
    }

    #[test]
    fn every_text_is_there_in_german() {
        let asked = RefCell::new(Vec::new());
        let tr = |m: &str| {
            asked.borrow_mut().push(m.to_string());
            m.to_string()
        };
        let base = RaceModes::default();
        let looks = [Look { id: "x".into(), name: "X".into(), on: true, note: String::new() }];
        for a in [all(), added(&[])] {
            for place in [Place::Solo, Place::Split(Play::Race), Place::Split(Play::Rounds), Place::Server, Place::Fixed(NO_RACE), Place::Fixed(CUP), Place::Fixed(HOT_SEAT)] {
                let v = View { track: &["collision"], improved: true, looks: &looks, ..view(&a, place, &base) };
                rows(&v, None, &tr);
                if let Some(mut p) = picker_of(place, &base, &a) {
                    menu_modes::turn(&mut p, Line::Mode("portal"), &a);
                    rows(&v, Some(&p), &tr);
                    menu_modes::turn(&mut p, Line::Items, &a);
                    rows(&v, Some(&p), &tr);
                }
            }
        }
        for m in asked.into_inner() {
            assert!(tmf_menu::screens::has_own_text("de", &m), "{m}");
        }
    }
}
