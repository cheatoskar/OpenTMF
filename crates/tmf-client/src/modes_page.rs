//! Our page of the menu on Insert, "Mods & Graphics": the add-ons of the running race with their settings, the installed
//! packages and improved visuals. The rows of the modes are those of the checklist before a race (`menu_modes`).
//!
//! What only changes the picture works at once and stays, as in the settings. A mode belongs to a race from its first tick
//! (`experiment`), so those changes are collected and then the race is loaded again, once: without modes it is the ordinary
//! race, with records.

use crate::experiment;
use crate::input::PadNav;
use crate::menu::menu_modes::{self, Line, Picker, Purpose};
use crate::sim_factory::TrackRequest;
use crate::split::Setup;
use crate::{App, Phase, key_page, sicht, split_mode, track3d};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use tmf_menu::screens::CheckValue;
use tmf_modes::options::RaceModes;
use tmf_mp::game::{Play, clash};
use tmf_plugins::packages::{self, All, Package, Rights};
use tmf_plugins::page::{self, Kind, Row};
use tmf_scene::Mode;
use tmf_ui::addons::Addons;
use winit::event::{ElementState, WindowEvent};
use winit::keyboard::{KeyCode, PhysicalKey};

const NAME: &str = "|Modes|Mods & Graphics";
/// Largest size of a tile's picture.
const PICTURE: [u32; 2] = [560, 315];
const SEAT: &str = "firstperson";

#[derive(Default)]
pub struct ModesPage {
    /// The changes since the race began, on top of what runs.
    picker: Option<Picker>,
    /// The match on screen as it was asked for: a mode can make another match of it (`modes::prepare`).
    asked: Option<Setup>,
    /// The list of all keys is open instead.
    keys: bool,
    /// The package whose rights are asked for instead.
    ask: Option<String>,
    rows: Vec<Row>,
    acts: Vec<Act>,
    /// The row the controller is on.
    focus: Option<usize>,
    /// The tiles' pictures by add-on.
    pictures: HashMap<&'static str, u64>,
    loading: Option<Receiver<(&'static str, tmf_menu::draw::Rgba)>>,
    /// The page's name the menu's words were last given with: another one, another language.
    named: String,
}

impl ModesPage {
    pub fn asked(&mut self, setup: Option<&Setup>) {
        self.asked = setup.cloned();
    }

    /// The race is over, and with it what was not applied.
    pub fn forget(&mut self) {
        self.picker = None;
    }

    /// Decodes beside the race, from the first time the menu is open.
    fn load_pictures(&mut self) {
        let rx = self.loading.get_or_insert_with(|| {
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                for (id, file) in crate::menu::start_pages::PICTURES {
                    if let Some(img) = tmf_menu::screens::front_picture(file, PICTURE)
                        && tx.send((id, img)).is_err()
                    {
                        return;
                    }
                }
            });
            rx
        });
        while let Ok((id, img)) = rx.try_recv() {
            self.pictures.insert(id, page::picture(img.width, img.height, img.pixels));
        }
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
    SaveTries,
    /// All packages together.
    All,
    Package(String),
    /// The answer to the question with its rights.
    Allow(String, bool),
    /// The own page of a package.
    Open(String),
    /// Opens and closes the list of all keys.
    Keys(bool),
    /// A line of it, where a controller stops to scroll.
    Key(usize),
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
    save_tries: bool,
    packages: &'a [Package],
    all: All,
    /// The package that waits for a yes to its rights.
    ask: Option<(&'a Package, &'a Rights)>,
    pictures: &'a HashMap<&'static str, u64>,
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
        || picked(a).iter().any(|m| {
            *m == "items" && x.items != y.items || tmf_modes::catalog::info(m).is_some_and(|i| i.knobs.iter().any(|k| k.get(x) != k.get(y)))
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

    if let Some((p, r)) = v.ask {
        // The question of the launcher (`mod_details::confirm`).
        out.push(make(format!("{} {}", p.name, p.version), Kind::Heading, Act::None));
        out.push(note("|Modes|Turn this mod on? It runs inside the game with these rights:"));
        let known = [
            ("network", "|Modes|Connects to the internet, only to the hosts named here"),
            ("ui", "|Modes|Draws its own windows and overlays in the game"),
            ("settings", "|Modes|Keeps its own settings"),
            ("read-game", "|Modes|Reads what happens in the game (race, times, cars)"),
            ("game-control", "|Modes|Steers the game (starts tracks, replays and similar)"),
            ("shader", "|Modes|Changes the picture with shader passes"),
            ("menu", "|Modes|Adds menu entries (reserved, no effect yet)"),
        ];
        let line = |s: String| make(format!("\u{b7} {s}"), Kind::Note, Act::None);
        for (id, about) in known {
            if r.permissions.iter().any(|p| p == id) {
                out.push(line(tr(about)));
            }
            if id == "network" && !r.hosts.is_empty() {
                out.push(line(format!("{} {}", tr("|Modes|Connects to:"), r.hosts.join(", "))));
            }
        }
        out.extend(r.permissions.iter().filter(|p| !known.iter().any(|(id, _)| id == p)).map(|p| line(p.clone())));
        if r.permissions.is_empty() {
            out.push(note("|Modes|No special rights."));
        }
        if r.native {
            out.push(note("|Modes|A native plugin is program code from its author and runs with the rights of the game. Rights are a promise of the plugin, not a lock."));
        }
        out.push(make(String::new(), Kind::Button(tr("|Modes|Turn on")), Act::Allow(p.id.clone(), true)));
        out.push(make(String::new(), Kind::Button(tr("|Modes|Cancel")), Act::Allow(p.id.clone(), false)));
        return out;
    }

    out.push(heading("|Modes|OpenTMF (preview)"));
    let tile = |mode: &str, on: bool| {
        let picture = tmf_ui::addons::of_mode(mode).and_then(|a| v.pictures.get(a.id)).copied().unwrap_or(0);
        Kind::Tile { on, picture }
    };
    let (mut tiles, mut settings) = (Vec::new(), Vec::new());
    tiles.push(make(tr("|Modes|First Person"), tile(SEAT, v.seat), Act::Seat));
    if let Place::Fixed(_) = v.place {
        for m in experiment::choices(v.added) {
            let mut t = make(tr(tmf_ui::addons::of_mode(m).map_or(m, |a| a.name)), tile(m, false), Act::None);
            t.0.enabled = false;
            tiles.push(t);
        }
    }
    if let Some(p) = picker {
        for l in lines(p, v.added) {
            let r = menu_modes::row(p, l, v.added, tr);
            let kind = match r.value {
                CheckValue::Lamp(on) if let Line::Mode(m) = l => tile(m, on),
                CheckValue::Lamp(on) => Kind::Switch(on),
                CheckValue::Text(t) if l == Line::Items => Kind::Button(t),
                CheckValue::Text(t) => Kind::Choice(t),
            };
            let (mut row, act) = make(r.text, kind, Act::Line(l));
            row.sub = !matches!(l, Line::Preset | Line::Mode(_));
            match l {
                Line::Mode(m) if v.track.contains(&m) => {
                    (row.kind, row.enabled) = (tile(m, true), false);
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
            match l {
                Line::Preset => out.push((row, act)),
                Line::Mode(m) => {
                    if p.on(m) {
                        settings.push(make(row.label.clone(), Kind::Heading, Act::None));
                        settings.push(make(menu_modes::about(m, p, tr), Kind::Note, Act::None));
                    }
                    tiles.push((row, act));
                }
                _ => settings.push((row, act)),
            }
        }
    }
    out.append(&mut tiles);
    out.append(&mut settings);
    if let Some(p) = picker {
        if changed.is_some_and(|p| differ(v.added, p.play, &p.draft, v.base)) {
            out.push(make(tr("|Modes|Changed"), Kind::Button(tr("|Modes|Restart the run")), Act::Apply));
            out.push(make(String::new(), Kind::Button(tr("|Modes|Discard")), Act::Discard));
        }
    }
    match v.place {
        _ if !v.added.any() && v.place != Place::Server => out.push(note("|Modes|Add-ons are added in the launcher.")),
        Place::Server => out.push(note("|Modes|These modes are set by the server.")),
        Place::Fixed(why) => out.push(note(why)),
        _ => {}
    }

    if !v.packages.is_empty() {
        let mut all = make(tr("|Modes|Horizon and external mods"), Kind::Switch(v.all.on), Act::All);
        all.0.status = tr("|Modes|TM Vibrant Shaders is one of them. Your choices are kept.");
        let why = if v.all.forced_off { Some("|Modes|This start is without mods (--safe-mode).") } else { v.all.still_running.then_some("|Modes|Off from the next start.") };
        if let Some(why) = why {
            all.0.status = format!("{} {}", tr(why), all.0.status);
        }
        out.push(all);
    }
    for (title, hub) in [("Horizon".to_string(), true), (tr("|Modes|External mods"), false)] {
        let mut some = v.packages.iter().filter(|p| p.hub == hub).peekable();
        if some.peek().is_some() {
            out.push(make(title, Kind::Heading, Act::None));
        }
        for p in some {
            let mut t = make(p.name.clone(), Kind::Package { on: p.on, id: p.id.clone() }, Act::Package(p.id.clone()));
            t.0.status = match p.note.as_str() {
                _ if p.restart => tr("|Modes|From the next start"),
                "" if !p.waiting.is_empty() => tr("|Modes|%1 from the next start").replace("%1", &p.waiting),
                "" => p.version.clone(),
                why => why.to_string(),
            };
            out.push(t);
        }
    }

    out.push(heading("|Modes|Graphics"));
    let shaders = || v.packages.iter().filter(|p| p.shader && p.on && !p.restart && p.note.is_empty());
    let mut improved = make(tr("|Modes|Improved visuals"), Kind::Switch(v.improved), Act::Improved);
    if v.improved && shaders().next().is_some() && (v.all.on || v.all.still_running) && !v.all.forced_off {
        improved.0.status = tr("|Modes|Paused while a shader pack is on");
    }
    out.push(improved);
    for p in shaders().filter(|p| p.page) {
        out.push(make(p.name.clone(), Kind::Button(tr("|Modes|Open")), Act::Open(p.id.clone())));
    }
    out.push(heading("|Modes|Replays"));
    out.push(make(tr("Save every attempt"), Kind::Switch(v.save_tries), Act::SaveTries));
    out.push(heading("|Menu|Hotkeys"));
    out.push(make(tr("|Keys|All keys"), Kind::Button(tr("|Keys|Show all")), Act::Keys(true)));
    out
}

fn key_rows(c: &tmf_ui::settings::Controls, tr: &dyn Fn(&str) -> String) -> Vec<(Row, Act)> {
    let act = |(i, (row, back)): (usize, (Row, bool))| {
        let act = match row.kind {
            _ if back => Act::Keys(false),
            Kind::Keys { .. } => Act::Key(i),
            _ => Act::None,
        };
        (row, act)
    };
    key_page::rows(c, tr).into_iter().enumerate().map(act).collect()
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

/// The words around the pages. Ids of ours, so that the game's own translations of the same English word stay out.
fn words(tr: &dyn Fn(&str) -> String) -> Vec<(&'static str, String)> {
    page::WORDS.iter().map(|w| (*w, tr(&format!("|Menu|{w}")))).collect()
}

fn is_tile(r: &Row) -> bool {
    matches!(r.kind, Kind::Tile { .. } | Kind::Package { .. })
}

/// Up and down leave a group of tiles; left and right walk through it.
fn step_line(rows: &[Row], acts: &[Act], at: Option<usize>, down: bool) -> Option<usize> {
    let edge = at.filter(|at| rows.get(*at).is_some_and(is_tile)).map(|at| {
        let usable = |i: &usize| rows[*i].enabled && acts[*i] != Act::None;
        if down { (at..rows.len()).take_while(|i| is_tile(&rows[*i])).filter(usable).last() } else { (0..=at).rev().take_while(|i| is_tile(&rows[*i])).filter(usable).last() }
    });
    step_focus(rows, acts, edge.unwrap_or(at), down)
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
            (self.modes_page.focus, self.modes_page.keys, self.modes_page.ask) = (None, false, None);
            return;
        }
        if let Some(id) = packages::take_ask() {
            (self.modes_page.ask, self.modes_page.keys) = (Some(id), false);
            page::show();
        }
        while let Some((row, step)) = page::take_click() {
            self.modes_page_act(row, step);
        }
        self.modes_page.load_pictures();
        self.modes_page_show();
    }

    fn modes_page_show(&mut self) {
        let place = self.modes_place();
        let (base, track) = self.modes_running(place);
        let installed = packages::installed();
        let ask = self.modes_page.ask.as_ref().and_then(|id| Some((installed.iter().find(|p| p.id == *id)?, packages::rights(id)?)));
        let view = View {
            added: &self.ui.settings.addons,
            place,
            base: &base,
            track: &track,
            seat: sicht::seat_on(),
            improved: self.ui.settings.graphics.improved_look,
            save_tries: self.ui.settings.game.save_tries,
            packages: &installed,
            all: packages::all(),
            ask: ask.as_ref().map(|(p, r)| (*p, r)),
            pictures: &self.modes_page.pictures,
        };
        let menu = self.menu.as_ref();
        let tr = |m: &str| menu.map_or_else(|| m.rsplit('|').next().unwrap_or(m).to_string(), |f| f.translate(m));
        let list = if self.modes_page.keys { key_rows(&self.ui.settings.controls, &tr) } else { rows(&view, self.modes_page.picker.as_ref(), &tr) };
        let (mut rows, acts): (Vec<Row>, Vec<Act>) = list.into_iter().unzip();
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
            let name = tr(NAME);
            if p.named != name {
                page::set_words(words(&tr));
                p.named.clone_from(&name);
            }
            page::set(&name, &rows);
            p.rows = rows;
        }
    }

    fn modes_page_act(&mut self, row: usize, step: i32) {
        let Some(act) = self.modes_page.acts.get(row).cloned().filter(|_| self.modes_page.rows.get(row).is_some_and(|r| r.enabled)) else { return };
        println!("OpenTMF page: {act:?}");
        match act {
            Act::None | Act::Key(_) => {}
            Act::Keys(open) => self.modes_page.keys = open,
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
            Act::SaveTries => self.switch_tries(),
            Act::All => packages::set_all(!packages::all().on),
            Act::Package(id) => match packages::installed().into_iter().find(|p| p.id == id) {
                Some(p) if step != page::OPEN && !p.on && p.ask => self.modes_page.ask = Some(id),
                Some(p) if step != page::OPEN => tmf_plugins::set_plugin_enabled(&id, !p.on),
                Some(p) if p.page => page::open_plugin(&id),
                _ => {}
            },
            Act::Allow(id, yes) => {
                self.modes_page.ask = None;
                if yes {
                    tmf_plugins::set_plugin_enabled(&id, true);
                }
            }
            Act::Open(id) => page::open_plugin(&id),
        }
    }

    fn switch_seat(&mut self) {
        let on = !sicht::seat_on();
        experiment::set_view(SEAT, on);
        self.ui.settings.addons.set_if_changed(SEAT, on);
        self.save_settings();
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
                (PadNav::Back, _) if self.modes_page.ask.is_some() && page::shown() => self.modes_page.ask = None,
                (PadNav::Back, _) if self.modes_page.keys && page::shown() => self.modes_page.keys = false,
                (PadNav::Back, Some(p)) if page::shown() => p.items = None,
                (PadNav::Back, _) => {
                    tmf_plugins::input::set_menu(false);
                    return;
                }
                _ if !page::shown() => page::show(),
                (PadNav::Up | PadNav::Down, _) => {
                    let p = &mut self.modes_page;
                    p.focus = step_line(&p.rows, &p.acts, p.focus, *nav == PadNav::Down);
                }
                (PadNav::Left | PadNav::Right | PadNav::Accept, _) => {
                    let p = &mut self.modes_page;
                    let Some(f) = p.focus else { continue };
                    if *nav != PadNav::Accept && p.rows.get(f).is_some_and(is_tile) {
                        let next = step_focus(&p.rows, &p.acts, Some(f), *nav == PadNav::Right);
                        p.focus = next.filter(|n| is_tile(&p.rows[*n])).or(Some(f));
                        self.modes_page_show();
                        continue;
                    }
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
    use crate::plugin_gfx::ImGuiPainter;
    use std::cell::RefCell;
    use std::path::Path;

    fn added(ids: &[&str]) -> Addons {
        Addons { added: ids.iter().map(|s| s.to_string()).collect(), ..Default::default() }
    }

    fn all() -> Addons {
        added(&["kart", "portal", "coop", "collision", "firstperson", "track3d"])
    }

    fn view<'a>(added: &'a Addons, place: Place, base: &'a RaceModes) -> View<'a> {
        static NONE: std::sync::LazyLock<HashMap<&str, u64>> = std::sync::LazyLock::new(HashMap::new);
        let all = All { on: true, ..Default::default() };
        View { added, place, base, track: &[], seat: true, improved: false, save_tries: false, packages: &[], all, ask: None, pictures: &NONE }
    }

    fn package(id: &str, hub: bool, shader: bool) -> Package {
        Package { id: id.into(), name: id.to_uppercase(), version: "1.2".into(), on: true, note: String::new(), restart: id == "y", hub, shader, page: true, waiting: String::new(), ask: false }
    }

    fn on(r: &Row) -> bool {
        matches!(r.kind, Kind::Switch(true) | Kind::Tile { on: true, .. } | Kind::Package { on: true, .. })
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
        assert!(now.contains(&Act::Line(Line::Knob("portal", "distance"))) && now.contains(&Act::Line(Line::Knob("collision", "bounce"))));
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
        assert_eq!(acts(&v, None), [Act::Seat].into_iter().chain(modes).chain([Act::Improved, Act::SaveTries, Act::Keys(true)]).collect::<Vec<_>>());
        let none = added(&[]);
        assert_eq!(acts(&view(&none, Place::Solo, &base), None), [Act::Seat, Act::Improved, Act::SaveTries, Act::Keys(true)]);
    }

    #[test]
    fn with_nothing_added_there_are_the_camera_and_collisions() {
        let (none, base) = (added(&[]), RaceModes::default());
        let split = view(&none, Place::Split(Play::Laps), &base);
        let first = [Act::Seat, Act::Line(Line::Mode("collision"))];
        assert!(first.iter().all(|a| acts(&split, None).contains(a)));
        assert!(!shown(&split, None).iter().any(|(r, a)| *a == first[1] && on(r)), "off by itself");
        assert!(shown(&split, None).iter().any(|(r, _)| r.label == "Add-ons are added in the launcher."));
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
                assert_eq!(on(&r), m == "coop" && why.is_none());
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
        assert_eq!(acts(&v, None), [Act::Seat, Act::Improved, Act::SaveTries, Act::Keys(true)]);
        let modes: Vec<_> = shown(&v, None).into_iter().filter(|(_, x)| matches!(x, Act::Line(Line::Mode(_)))).collect();
        assert!(modes.len() == 1 && on(&modes[0].0));
        for why in [NO_RACE, CUP, HOT_SEAT] {
            assert_eq!(acts(&view(&a, Place::Fixed(why), &base), None), [Act::Seat, Act::Improved, Act::SaveTries, Act::Keys(true)]);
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
        assert!(!row.enabled && on(&row));
    }

    #[test]
    fn the_controller_walks_over_what_can_be_used() {
        let (a, base) = (added(&["portal", "firstperson"]), RaceModes::default());
        let (rows, acts): (Vec<_>, Vec<_>) = shown(&view(&a, Place::Solo, &base), None).into_iter().unzip();
        let mut at = None;
        let mut seen = Vec::new();
        for _ in 0..6 {
            at = step_focus(&rows, &acts, at, true);
            seen.push(acts[at.unwrap()].clone());
        }
        assert_eq!(seen, [Act::Seat, Act::Line(Line::Mode("portal")), Act::Improved, Act::SaveTries, Act::Keys(true), Act::Seat]);
        at = step_focus(&rows, &acts, at, false);
        assert_eq!(acts[at.unwrap()], Act::Keys(true));
        assert_eq!(step_focus(&[], &[], None, true), None);
    }

    #[test]
    fn packages_stand_under_where_they_come_from() {
        let (a, base) = (added(&[]), RaceModes::default());
        let packages = [package("look", true, true), package("own", false, false), package("hub", true, false)];
        let v = View { packages: &packages, improved: true, ..view(&a, Place::Solo, &base) };
        let shown = shown(&v, None);
        let labels: Vec<&str> = shown.iter().skip_while(|(_, x)| *x != Act::All).map(|(r, _)| r.label.as_str()).collect();
        assert_eq!(labels, ["Horizon and external mods", "Horizon", "LOOK", "HUB", "External mods", "OWN", "Graphics", "Improved visuals", "LOOK", "Replays", "Save every attempt", "Hotkeys", "All keys"]);
        assert!(shown.iter().any(|(_, x)| *x == Act::Open("look".into())));
        let paused = |v: &View| rows(v, None, &|m| m.into()).iter().any(|(r, x)| *x == Act::Improved && !r.status.is_empty());
        let off = All { on: false, ..Default::default() };
        assert!(paused(&v) && !paused(&View { all: off, ..v }), "without packages no shader pack is on");
        // An update for the next start, and the question before a mod goes on for the first time.
        let new = [Package { waiting: "1.3".into(), ..package("w", true, false) }];
        let base = RaceModes::default();
        let v = View { packages: &new, ..view(&a, Place::Solo, &base) };
        assert!(rows(&v, None, &|m| m.to_string()).iter().any(|(r, _)| r.status == "|Modes|1.3 from the next start"));
        let rights = Rights { permissions: vec!["ui".into(), "network".into(), "odd".into()], hosts: vec!["a.example".into()], native: true };
        let asked = rows(&View { ask: Some((&new[0], &rights)), ..v }, None, &|m| m.rsplit('|').next().unwrap().to_string());
        let notes: Vec<&str> = asked.iter().filter(|(r, _)| r.kind == Kind::Note).map(|(r, _)| r.label.as_str()).collect();
        assert!(notes[1].contains("internet") && notes[2].contains("a.example") && notes[3].contains("windows") && notes[4].contains("odd"), "{notes:?}");
        assert!(notes[5].starts_with("A native plugin"));
        assert_eq!(asked.iter().filter(|(_, a)| *a != Act::None).map(|(_, a)| a.clone()).collect::<Vec<_>>(), [Act::Allow("w".into(), true), Act::Allow("w".into(), false)]);
        assert!(!acts(&view(&a, Place::Solo, &base), None).contains(&Act::All), "nothing installed: nothing to switch");
    }

    #[test]
    fn up_and_down_leave_the_tiles() {
        let (a, base) = (added(&["portal", "kart", "firstperson"]), RaceModes::default());
        let (rows, acts): (Vec<_>, Vec<_>) = shown(&view(&a, Place::Solo, &base), None).into_iter().unzip();
        let first = step_line(&rows, &acts, None, true);
        assert_eq!(acts[first.unwrap()], Act::Seat);
        let below = step_line(&rows, &acts, first, true);
        assert_eq!(acts[below.unwrap()], Act::Improved);
        let last = step_line(&rows, &acts, below, false);
        assert!(matches!(acts[last.unwrap()], Act::Line(Line::Mode(_))));
        assert_eq!(acts[step_line(&rows, &acts, last, false).unwrap()], Act::Keys(true), "round the end");
    }

    /// Pictures of the menu without a window: `TMF_MENU_SHOTS` is a file of steps, one per line, `TMF_PLUGIN_DATA` a data
    /// folder with packages. Steps: `size W H`, `lang de`, `rows race|menu`, `menu on|off`, `page NAME`, `plugin ID`,
    /// `move X Y`, `click X Y`, `wheel N`, `frames N`, `shot FILE`.
    #[test]
    #[ignore = "a tool: needs a GPU, TMF_MENU_SHOTS and TMF_PLUGIN_DATA"]
    fn menu_shots() {
        let steps = std::fs::read_to_string(std::env::var("TMF_MENU_SHOTS").unwrap()).unwrap();
        let data = PathBuf::from(std::env::var_os("TMF_PLUGIN_DATA").unwrap());
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let mut painter = ImGuiPainter::new(&device, &queue, format);
        let config = tmf_plugins::Config {
            data_dir: data,
            host_version: env!("CARGO_PKG_VERSION").into(),
            language: "en".into(),
            game_folder: String::new(),
            user_folder: String::new(),
            install_folder: String::new(),
            variant: tmf_plugins::abi::OTMF_VARIANT_UNITED,
            environments: 0x7f,
            safe_mode: false,
            started_file: "shots".into(),
            clipboard_get: || None,
            clipboard_set: |_| {},
        };
        assert!(tmf_plugins::start_without_packages(config));
        for (id, file) in tmf_plugins::icon_files() {
            let img = image::open(file).unwrap().to_rgba8();
            tmf_plugins::set_icon(&id, img.width(), img.height(), img.into_raw());
        }
        let map = tmf_plugins::MapData { name: "A01-Race".into(), environment: "Stadium".into(), author_time: 24000, laps: 1, checkpoint_count: 3, ..Default::default() };
        tmf_plugins::set_map(Some(&map));
        let mut game = tmf_plugins::GameView { state: tmf_plugins::abi::STATE_SOLO_RACE, local_players: 1, ..Default::default() };
        game.cars.push(Default::default());
        tmf_plugins::set_game(game);

        let (a, mut base) = (all(), RaceModes::default());
        let (mut place, mut german, mut size, mut keys) = (Place::Solo, false, (1920u32, 1080u32), false);
        let mut pictures = HashMap::new();
        for (id, file) in crate::menu::start_pages::PICTURES {
            let img = tmf_menu::screens::front_picture(file, PICTURE).unwrap();
            pictures.insert(id, page::picture(img.width, img.height, img.pixels));
        }
        let texture = |size: (u32, u32), usage| {
            let extent = wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 };
            let desc = wgpu::TextureDescriptor { label: None, size: extent, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format, usage, view_formats: &[], texture_binding_view_dimension: None };
            device.create_texture(&desc)
        };
        let mut ground: Option<image::RgbaImage> = None;
        let write = |t: &wgpu::Texture, rgba: &[u8]| {
            let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * t.width()), rows_per_image: None };
            queue.write_texture(t.as_image_copy(), rgba, layout, t.size());
        };
        use image::imageops::{FilterType, blur, resize};
        use wgpu::TextureUsages as U;
        let game = image::load_from_memory(crate::menu::start_pages::PICTURES[0].1).unwrap().to_rgba8();
        let glass = blur(&resize(&game, 480, 270, FilterType::Triangle), 6.0);
        let blurred = texture(glass.dimensions(), U::TEXTURE_BINDING | U::COPY_DST);
        write(&blurred, &glass);
        painter.set_view(tmf_plugins::gfx::MENU_BLUR_TEXTURE, &blurred.create_view(&Default::default()));

        let frames = |n: usize, painter: &mut ImGuiPainter, v: &View, (german, keys): (bool, bool), size: (u32, u32)| {
            let tr = |m: &str| {
                let own = tmf_menu::screens::own_text("de", m).filter(|_| german);
                own.unwrap_or_else(|| m.rsplit('|').next().unwrap()).to_string()
            };
            for _ in 0..n {
                let packages = packages::installed();
                let list = if keys { key_rows(&Default::default(), &tr) } else { rows(&View { packages: &packages, all: packages::all(), ..*v }, None, &tr) };
                let rows: Vec<Row> = list.into_iter().map(|(r, _)| r).collect();
                page::set_words(words(&tr));
                page::set(&tr(NAME), &rows);
                tmf_plugins::gfx::set_menu_blur(480, 270);
                let i = tmf_plugins::FrameInput { width: size.0 as f32, height: size.1 as f32, monitor_height: size.1 as f32, dpi_scale: 1.0, dt: 1.0 / 60.0, focused: true, ..Default::default() };
                let drawn = tmf_plugins::frame(&i).drawn;
                painter.prepare(drawn, size);
            }
        };
        for line in steps.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let words: Vec<&str> = line.split_whitespace().collect();
            let num = |i: usize| words[i].parse::<f32>().unwrap();
            let v = View { pictures: &pictures, ..view(&a, place, &base) };
            match words[0] {
                "size" => size = (num(1) as u32, num(2) as u32),
                "lang" => german = words[1] == "de",
                "keys" => keys = words[1] == "on",
                "rows" => {
                    place = if words[1] == "race" { Place::Solo } else { Place::Fixed(NO_RACE) };
                    base = RaceModes::default();
                    base.set("items", words[1] == "race");
                }
                "menu" => tmf_plugins::input::set_menu(words[1] == "on"),
                "page" => page::open(words[1]),
                "plugin" => page::open_plugin(words[1]),
                "move" => {
                    tmf_plugins::input::mouse_pos(num(1), num(2));
                }
                "click" => {
                    tmf_plugins::input::mouse_pos(num(1), num(2));
                    frames(2, &mut painter, &v, (german, keys), size);
                    for down in [true, false] {
                        tmf_plugins::input::mouse_button(0, down);
                        frames(2, &mut painter, &v, (german, keys), size);
                    }
                }
                "wheel" => {
                    tmf_plugins::input::wheel(0.0, num(1));
                }
                "frames" => frames(num(1) as usize, &mut painter, &v, (german, keys), size),
                "shot" => {
                    frames(1, &mut painter, &v, (german, keys), size);
                    let target = texture(size, U::RENDER_ATTACHMENT | U::COPY_SRC | U::COPY_DST);
                    if ground.as_ref().is_none_or(|g| g.dimensions() != size) {
                        ground = Some(resize(&game, size.0, size.1, FilterType::Triangle));
                    }
                    write(&target, ground.as_ref().unwrap());
                    let mut enc = device.create_command_encoder(&Default::default());
                    painter.render(&mut enc, &target.create_view(&Default::default()));
                    let rgba = tmf_render::read_back(&device, &queue, enc, &target, format).unwrap();
                    image::save_buffer(Path::new(words[1]), &rgba, size.0, size.1, image::ColorType::Rgba8).unwrap();
                }
                w => panic!("unknown step {w}"),
            }
        }
        tmf_plugins::shutdown();
    }

    #[test]
    fn every_text_is_there_in_german() {
        let asked = RefCell::new(Vec::new());
        let tr = |m: &str| {
            asked.borrow_mut().push(m.to_string());
            m.to_string()
        };
        let base = RaceModes::default();
        let packages = [package("x", true, true), package("y", false, false)];
        let alls = [All { on: true, ..Default::default() }, All { still_running: true, ..Default::default() }, All { forced_off: true, ..Default::default() }];
        tr(NAME);
        words(&tr);
        for a in [all(), added(&[])] {
            for place in [Place::Solo, Place::Split(Play::Race), Place::Split(Play::Rounds), Place::Server, Place::Fixed(NO_RACE), Place::Fixed(CUP), Place::Fixed(HOT_SEAT)] {
                for all in alls {
                    rows(&View { improved: true, packages: &packages, all, ..view(&a, place, &base) }, None, &tr);
                }
                let v = View { track: &["collision"], ..view(&a, place, &base) };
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
