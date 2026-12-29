//! The window in which a player ticks the add-ons of a race and sets how each plays: from the split-screen page, before
//! a track is started alone, and for a game on a server.

use super::*;
use crate::experiment;
use crate::split::Device;
use tmf_menu::screens::{CheckRow, CheckValue, Checklist, Picks};
use tmf_modes::catalog::{self, Unit};
use tmf_modes::items::{Item, ItemSet};
use tmf_mp::game::{Clash, Play, clash};
use tmf_modes::options::RaceModes;
use tmf_ui::addons::{self, Addons, Kind};

/// Longest text the field on the split-screen page has room for.
const FIELD_CHARS: usize = 22;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Purpose {
    Split,
    /// The track to start.
    Solo(PathBuf),
    /// The game being put together for a server.
    Server,
}

pub(crate) struct Picker {
    pub purpose: Purpose,
    /// The race it is for. In split screen [`Play::Race`] is a time attack.
    pub play: Play,
    pub draft: RaceModes,
    /// The mode the right side of the window is about.
    pub chosen: &'static str,
    /// The list of items is open, with the choice it was opened with.
    pub items: Option<ItemSet>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Line {
    Preset,
    Mode(&'static str),
    Items,
    FireWater,
    /// A setting by its mode and key ([`catalog::knob`]).
    Knob(&'static str, &'static str),
    Item(Item),
    /// All the extra items at once.
    Extras,
}

impl Purpose {
    /// The modes in the list. What a server allows says the server. Alone a part that needs others is left out: nobody added it.
    fn offers(&self, added: &Addons) -> Vec<&'static str> {
        let own = |m: &&str| addons::of_mode(m).is_some_and(|a| a.kind != Kind::Part) || clash(Play::Alone, m).is_none();
        match self {
            Purpose::Split => experiment::choices(added),
            Purpose::Solo(_) => experiment::choices(added).into_iter().filter(own).collect(),
            Purpose::Server => experiment::CHOICES.to_vec(),
        }
    }
}

impl Picker {
    pub fn new(purpose: Purpose, play: Play, draft: RaceModes, added: &Addons) -> Picker {
        let mut p = Picker { purpose, play, draft, chosen: "", items: None };
        let offers = p.purpose.offers(added);
        let first = offers.iter().find(|m| p.on(m)).or_else(|| offers.iter().find(|m| clash(play, m).is_none())).or(offers.first());
        p.chosen = first.copied().unwrap_or_default();
        p
    }

    /// A tick of another kind of race stays in the draft.
    pub fn on(&self, mode: &str) -> bool {
        self.draft.has(mode) && clash(self.play, mode).is_none()
    }

    fn goes(&self, l: Line) -> bool {
        !matches!(l, Line::Mode(m) if clash(self.play, m).is_some())
    }
}

pub(crate) fn reason(c: Clash) -> &'static str {
    match c {
        Clash::NeedsOthers => screens::NEEDS_OTHERS,
        Clash::NotTogether => screens::NOT_TOGETHER,
        Clash::NotForPoints => screens::NOT_FOR_POINTS,
    }
}

/// The settings of a mode; only what changes something in this race.
pub(crate) fn settings(mode: &str, purpose: &Purpose) -> Vec<Line> {
    let mut out = match (mode, purpose) {
        ("items", _) => vec![Line::Items],
        // Fire and water has no way over the network yet.
        ("coop", Purpose::Split | Purpose::Solo(_)) => vec![Line::FireWater],
        _ => Vec::new(),
    };
    let knobs = catalog::info(mode).map_or(&[][..], |i| i.knobs);
    let goes = |k: &&catalog::Knob| match purpose {
        Purpose::Server => true,
        Purpose::Split => k.unit != Unit::Arena,
        Purpose::Solo(_) => !k.others,
    };
    out.extend(knobs.iter().filter(goes).map(|k| Line::Knob(k.mode, k.key)));
    out
}

/// The quick choice, the modes, the settings of the chosen one.
pub(crate) fn lines(p: &Picker, added: &Addons) -> Vec<Line> {
    if p.items.is_some() {
        return ItemSet::USUAL.iter().map(Line::Item).chain([Line::Extras]).chain(ItemSet::EXTRA.iter().map(Line::Item)).collect();
    }
    let offers = p.purpose.offers(added);
    let presets = p.purpose == Purpose::Split && !experiment::presets(added, p.play).is_empty();
    let mut out: Vec<Line> = presets.then_some(Line::Preset).into_iter().collect();
    out.extend(offers.into_iter().map(Line::Mode));
    if p.on(p.chosen) {
        out.extend(settings(p.chosen, &p.purpose));
    }
    out
}

pub(crate) fn turn(p: &mut Picker, line: Line, added: &Addons) {
    if !p.goes(line) {
        return;
    }
    let play = p.play;
    let d = &mut p.draft;
    let o = &mut d.options;
    match line {
        Line::Preset => next_preset(d, added, play),
        Line::Mode(m) => d.set(m, !d.has(m)),
        Line::Items => p.items = Some(o.items.item_set()),
        Line::FireWater => d.set("firewater", !d.has("firewater")),
        Line::Knob(m, k) => catalog::knob(m, k).into_iter().for_each(|k| k.step(o)),
        Line::Extras => {
            let set = o.items.item_set();
            let on = set.and(ItemSet::EXTRA) == ItemSet::EXTRA;
            o.items.allow(if on { set.without(ItemSet::EXTRA) } else { set.or(ItemSet::EXTRA) });
        }
        Line::Item(i) => {
            let set = o.items.item_set();
            let all = Item::ALL.into_iter().filter(|x| set.has(*x) != (*x == i));
            o.items.allow(all.fold(ItemSet::NONE, ItemSet::with));
        }
    }
}

/// [`turn`] the other way round. From a value outside the round there is only forward.
pub(crate) fn turn_back(p: &mut Picker, line: Line, added: &Addons) {
    let start = p.draft.clone();
    turn(p, line, added);
    let first = p.draft.clone();
    for _ in 0..20 {
        let before = p.draft.clone();
        turn(p, line, added);
        if p.draft == start {
            p.draft = before;
            return;
        }
    }
    p.draft = first;
}

/// The ticked modes without fire and water, which is a setting.
fn ticked(d: &RaceModes, added: &Addons, play: Play) -> Vec<&'static str> {
    experiment::picked(added, d, play).into_iter().filter(|m| *m != "firewater").collect()
}

/// None, then one after the other; only the ticks change.
fn next_preset(d: &mut RaceModes, added: &Addons, play: Play) {
    let all = experiment::presets(added, play);
    let now = ticked(d, added, play);
    let next = match experiment::preset_of(added, play, &now) {
        None if now.is_empty() => Some(0),
        None => None,
        Some(name) => all.iter().position(|(n, _)| *n == name).map(|i| i + 1),
    };
    let next: &[&str] = next.and_then(|i| all.get(i)).map_or(&[][..], |(_, m)| m.as_slice());
    for m in experiment::CHOICES.into_iter().filter(|m| clash(play, m).is_none()) {
        d.set(m, next.contains(&m));
    }
}


pub(crate) fn row(p: &Picker, line: Line, added: &Addons, tr: &dyn Fn(&str) -> String) -> CheckRow {
    let d = &p.draft;
    let o = &d.options;
    let count = |n: u32, one: &str, more: &str| if n == 1 { tr(one) } else { tr(more).replace("%1", &n.to_string()) };
    let text = CheckValue::Text;
    let (label, value) = match line {
        Line::Preset => {
            let now = ticked(d, added, p.play);
            let none = if now.is_empty() { "|Modes|None" } else { "|Modes|Own choice" };
            ("|Modes|Quick choice", text(tr(&experiment::preset_of(added, p.play, &now).unwrap_or_else(|| none.into()))))
        }
        Line::Mode(m) => (tmf_ui::addons::of_mode(m).map_or(m, |a| a.name), CheckValue::Lamp(p.on(m))),
        Line::Items => {
            let n = o.items.item_set().iter().count();
            let all = Item::ALL.len();
            let t = if n == all { tr("|Modes|All") } else { tr("|Modes|%1 of %2").replace("%1", &n.to_string()).replace("%2", &all.to_string()) };
            ("|Modes|Which items", text(t))
        }
        Line::FireWater => ("|Modes|Fire and water", CheckValue::Lamp(d.has("firewater"))),
        Line::Knob(m, k) => {
            let Some(k) = catalog::knob(m, k) else { return CheckRow { text: String::new(), value: text(String::new()) } };
            let v = k.get(o);
            let value = match (k.unit, v) {
                (Unit::Switch, _) => CheckValue::Lamp(v == 1),
                (Unit::Seconds, _) => text(format!("{v} s")),
                (Unit::Metres, 0) => text(tr("|Modes|Unlimited")),
                (Unit::Metres, _) => text(format!("{v} m")),
                (Unit::Minutes | Unit::Goals, 0) => text(tr("|Modes|Unlimited")),
                (Unit::Minutes, _) => text(format!("{v} min")),
                (Unit::Goals, _) => text(v.to_string()),
                (Unit::Checkpoints, _) => text(count(v, "|Modes|every checkpoint", "|Modes|every %1. checkpoint")),
                (Unit::Respawns, 0) => text(tr("|Modes|Never")),
                (Unit::Respawns, _) => text(count(v, "|Modes|1 respawn", "|Modes|%1 respawns")),
                (Unit::Arena, _) => text(tr(["|Modes|By the number of players", "|Modes|Small arena", "|Modes|Large arena"][(v as usize).min(2)])),
                (Unit::Strength, _) => text(match k.steps.iter().position(|s| *s == v) {
                    Some(i) => tr(["|Modes|None", "|Modes|Normal", "|Modes|Strong"][i]),
                    None => format!("{v} %"),
                }),
            };
            (k.short, value)
        }
        Line::Extras => ("|Modes|Extra items", CheckValue::Lamp(o.items.item_set().and(ItemSet::EXTRA) == ItemSet::EXTRA)),
        Line::Item(i) => (i.name(), CheckValue::Lamp(o.items.item_set().has(i))),
    };
    CheckRow { text: tr(label), value }
}

/// What a mode does, in the launcher's words, and what it makes of this race.
pub(crate) fn about(mode: &str, p: &Picker, tr: &dyn Fn(&str) -> String) -> String {
    let mut text = tmf_ui::addons::of_mode(mode).map(|a| tr(a.text)).unwrap_or_default();
    if p.purpose == Purpose::Split && p.play == Play::Race && crate::modes::COMMON_START.contains(&mode) {
        text = format!("{text}\n{}", tr(screens::ONE_RACE));
    }
    text
}

fn items_window(p: &Picker, added: &Addons, tr: &dyn Fn(&str) -> String) -> Checklist {
    let rows = lines(p, added).into_iter().map(|l| row(p, l, added, tr)).collect();
    Checklist { title: "|Modes|Which items", rows, buttons: ["Ok", "Cancel"] }
}

fn window(p: &Picker, added: &Addons, tr: &dyn Fn(&str) -> String) -> Picks {
    let (mut quick, mut picks, mut settings) = (None, Vec::new(), Vec::new());
    for l in lines(p, added) {
        let r = row(p, l, added, tr);
        match l {
            Line::Preset => quick = Some(r),
            Line::Mode(m) => {
                let why = clash(p.play, m).map(|c| tr(reason(c)));
                picks.push(screens::Pick { text: r.text, on: p.on(m), chosen: m == p.chosen, why });
            }
            _ => settings.push(r),
        }
    }
    let buttons = if matches!(p.purpose, Purpose::Solo(_)) { ["Start", "Back"] } else { ["Ok", "Cancel"] };
    Picks { title: "|Modes|Add-ons (preview)", quick, picks, about: about(p.chosen, p, tr), settings, buttons }
}

/// The line a key leads to from line `before`, where the nearest one is `near`; `None` leaves the focus where it is.
fn step(all: &[Line], chosen: &str, key: Key, before: Option<usize>, near: Option<usize>) -> Option<usize> {
    let own = || all.iter().position(|l| matches!(l, Line::Mode(m) if *m == chosen));
    match (key, before.map(|n| (n, all[n]))) {
        (Key::Right, Some((n, Line::Mode(_)))) => Some(all.iter().rposition(|l| matches!(l, Line::Mode(_))).map_or(n, |l| if l + 1 < all.len() { l + 1 } else { n })),
        (Key::Down, Some((_, Line::Preset))) => own(),
        (Key::Left, Some((n, Line::Preset | Line::Mode(_)))) | (Key::Right, Some((n, _))) => Some(n),
        (Key::Left, Some(_)) => own(),
        _ => near,
    }
}

/// What the field on the split-screen page says: the names, or how many there are if they do not fit.
pub(super) fn field_text(modes: &[&'static str], tr: &dyn Fn(&str) -> String) -> String {
    let names: Vec<String> = experiment::names(modes).into_iter().map(tr).collect();
    let all = names.join(", ");
    match names.len() {
        0 => tr("|Modes|None"),
        n if all.chars().count() > FIELD_CHARS => tr("|Modes|%1 active").replace("%1", &n.to_string()),
        _ => all,
    }
}

/// What two players on one keyboard should know before the start; the mouse goes to `sicht::mouse_player`.
pub(super) fn mouse_note(seats: &[Option<Device>], added: &Addons, modes: &[&'static str], tr: &dyn Fn(&str) -> String) -> Option<String> {
    let seat_of = |d| seats.iter().position(|s| *s == Some(d));
    let (wasd, arrows) = (seat_of(Device::Wasd)?, seat_of(Device::Arrows)?);
    let text = if modes.contains(&"portal") {
        screens::SPLIT_NOTE_AIM
    } else if added.unlocks("firstperson") {
        screens::SPLIT_NOTE_LOOK
    } else {
        return None;
    };
    let seat = [wasd, arrows][crate::sicht::mouse_player(&[Device::Wasd, Device::Arrows])?];
    Some(tr(text).replace("%1", &(seat + 1).to_string()))
}

/// The part of a game the window changes.
pub(super) fn of_game(g: &tmf_mp::game::Game) -> RaceModes {
    RaceModes { modes: g.modes.names().map(String::from).collect(), options: g.race_options() }
}

fn into_game(d: &RaceModes, g: &mut tmf_mp::game::Game) {
    let known = d.modes.iter().map(String::as_str).filter(|m| experiment::CHOICES.contains(m));
    g.modes = tmf_mp::game::Modes::named(known).unwrap_or_default();
    g.set_race_options(&d.options);
}

impl MenuFront {
    fn picker_screen(&mut self, p: &Picker) -> Option<Screen> {
        let d = self.data.as_mut()?;
        let art = p.items.map(|_| *self.item_art.get_or_insert_with(|| crate::modes::items::hud::textures(&mut d.set.textures)));
        let tr = |m: &str| d.set.assets.catalog.tr(m).to_string();
        match p.items {
            Some(_) => {
                let detail = |l: Line| if let (Line::Item(i), Some((_, first))) = (l, art) { Some((first + i as usize, tr(i.about()))) } else { None };
                let details: Vec<_> = lines(p, &self.addons).into_iter().map(detail).collect();
                screens::checklist(&d.set, &items_window(p, &self.addons, &tr), &details)
            }
            None => screens::picks(&d.set, &window(p, &self.addons, &tr)),
        }
    }

    /// Opens the window; `false`: it cannot be shown.
    pub(super) fn open_picker(&mut self, purpose: Purpose, catalog: &Catalog) -> bool {
        let (play, draft) = match &purpose {
            Purpose::Split => (self.split_mode.mode.play(), self.race_modes.split.clone()),
            Purpose::Solo(_) => (Play::Alone, self.race_modes.solo.clone()),
            Purpose::Server => (self.net.draft.session.into(), of_game(&self.net.draft)),
        };
        let p = Picker::new(purpose, play, draft, &self.addons);
        // Alone the choice of last time is one key away.
        let first = lines(&p, &self.addons).into_iter().position(|l| p.goes(l)).filter(|_| !matches!(p.purpose, Purpose::Solo(_)));
        let focus = first.map_or("ButtonOk".into(), |n| format!("CheckRow#{n}"));
        let shown = self.show_picker(p, &focus, catalog);
        if shown {
            self.sounds.push(UiSound::DialogShown);
        }
        shown
    }

    pub(super) fn show_picker(&mut self, p: Picker, focus: &str, catalog: &Catalog) -> bool {
        self.build(catalog);
        let (Some(mut s), Some(d)) = (self.screen.clone(), self.picker_screen(&p)) else { return false };
        s.overlay_screen(d);
        self.show(s);
        self.state.focus_id(focus);
        self.picker = Some(p);
        true
    }

    /// Escape: out of the list of items, else out of the window. Nothing is kept.
    pub(super) fn picker_back(&mut self, catalog: &Catalog) {
        self.picker_control("ButtonCancel", None, catalog);
    }

    pub(super) fn picker_control(&mut self, base: &str, index: Option<usize>, catalog: &Catalog) -> Vec<Request> {
        let Some(mut p) = self.picker.take() else { return Vec::new() };
        let mut focus = self.state.focused().map(|t| t.id.clone()).unwrap_or_default();
        match (base, p.items) {
            ("CheckRow" | "LabelRow", _) => {
                let line = index.and_then(|i| lines(&p, &self.addons).get(i).copied());
                if let Some(l) = line {
                    match l {
                        // Its name first opens it on the right, then ticks it; the lamp does both.
                        Line::Mode(m) if m != p.chosen => {
                            p.chosen = m;
                            if base == "CheckRow" {
                                turn(&mut p, l, &self.addons);
                            }
                        }
                        l => turn(&mut p, l, &self.addons),
                    }
                    focus = if l == Line::Items { "CheckRow#0".into() } else { format!("CheckRow#{}", index.unwrap_or(0)) };
                }
            }
            ("ButtonOk", Some(_)) => {
                p.items = None;
                focus = self.items_row(&p);
            }
            ("ButtonCancel", Some(before)) => {
                p.draft.options.items.allow(before);
                p.items = None;
                focus = self.items_row(&p);
            }
            ("ButtonOk", None) => return self.picked(p, catalog),
            ("ButtonCancel", None) => {
                self.build(catalog);
                self.sounds.push(UiSound::DialogHidden);
                return Vec::new();
            }
            _ => {}
        }
        self.show_picker(p, &focus, catalog);
        Vec::new()
    }

    /// After an arrow key or the stick: the right side follows the mode in focus, and the two sides are one step apart.
    pub(super) fn picker_moved(&mut self, key: Key, before: Option<&str>, catalog: &Catalog) {
        let Some(p) = self.picker.as_ref().filter(|p| p.items.is_none()) else { return };
        let all = lines(p, &self.addons);
        let at = |id: &str| id.strip_prefix("CheckRow#")?.parse::<usize>().ok().filter(|n| *n < all.len());
        let now = self.state.focused().and_then(|t| at(&t.id));
        let to = step(&all, p.chosen, key, before.and_then(at), now);
        let Some(to) = to else { return };
        let id = format!("CheckRow#{to}");
        match all[to] {
            Line::Mode(m) if m != p.chosen => {
                let Some(mut p) = self.picker.take() else { return };
                p.chosen = m;
                self.show_picker(p, &id, catalog);
            }
            _ => drop(self.state.focus_id(&id)),
        }
    }

    fn items_row(&self, p: &Picker) -> String {
        format!("CheckRow#{}", lines(p, &self.addons).iter().position(|l| *l == Line::Items).unwrap_or(0))
    }

    fn picked(&mut self, p: Picker, catalog: &Catalog) -> Vec<Request> {
        self.sounds.push(UiSound::DialogHidden);
        let mut out = Vec::new();
        match p.purpose {
            Purpose::Server => into_game(&p.draft, &mut self.net.draft),
            Purpose::Split => self.race_modes.split = p.draft,
            Purpose::Solo(path) => {
                self.race_modes.solo = p.draft;
                out.push(Request::RaceModes(self.race_modes.clone()));
                out.push(Request::Extra(self.solo_modes()));
                self.build(catalog);
                out.extend(self.start_track_now(path, catalog));
                return out;
            }
        }
        out.push(Request::RaceModes(self.race_modes.clone()));
        self.build(catalog);
        out
    }

    /// The choice for driving alone, as far as it works alone.
    fn solo_modes(&self) -> RaceModes {
        let modes = experiment::picked(&self.addons, &self.race_modes.solo, Play::Alone);
        RaceModes { modes: modes.into_iter().map(String::from).collect(), options: self.race_modes.solo.options.clone() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn added(ids: &[&str]) -> Addons {
        Addons { added: ids.iter().map(|s| s.to_string()).collect(), ..Default::default() }
    }

    fn all() -> Addons {
        added(&["kart", "portal", "coop", "collision", "football", "firstperson", "track3d"])
    }

    fn picker(purpose: Purpose) -> Picker {
        let play = if matches!(purpose, Purpose::Solo(_)) { Play::Alone } else { Play::Race };
        Picker::new(purpose, play, RaceModes::default(), &all())
    }

    /// Clicks on the line until it is back at its first value; returns what was seen.
    fn round(p: &mut Picker, line: Line, a: &Addons) -> Vec<RaceModes> {
        let mut seen = vec![p.draft.clone()];
        loop {
            turn(p, line, a);
            if p.draft == seen[0] {
                return seen;
            }
            assert!(seen.len() < 20 && !seen.contains(&p.draft), "{line:?} never comes back");
            seen.push(p.draft.clone());
        }
    }

    #[test]
    fn the_right_side_has_the_settings_of_the_chosen_one() {
        let a = all();
        let mut p = picker(Purpose::Split);
        let left = [Line::Preset, Line::Mode("items"), Line::Mode("portal"), Line::Mode("coop"), Line::Mode("collision"), Line::Mode("football")];
        assert_eq!((lines(&p, &a), p.chosen), (left.to_vec(), "items"));
        for m in ["portal", "coop", "collision"] {
            turn(&mut p, Line::Mode(m), &a);
        }
        assert_eq!(experiment::picked(&a, &p.draft, p.play), ["portal", "coop", "collision"], "any combination");
        assert_eq!(lines(&p, &a), left, "items are not ticked");
        p.chosen = "portal";
        assert_eq!(lines(&p, &a)[left.len()..], [Line::Knob("portal", "distance"), Line::Knob("portal", "own_only")]);
        p.chosen = "coop";
        assert_eq!(lines(&p, &a)[left.len()..], [Line::FireWater, Line::Knob("coop", "help_after")]);
        assert_eq!(Picker::new(Purpose::Split, Play::Cup, p.draft.clone(), &a).chosen, "portal", "opens on what is on");
        assert_eq!(lines(&picker(Purpose::Split), &added(&["portal"])), [Line::Preset, Line::Mode("portal"), Line::Mode("collision")]);
        assert_eq!(lines(&picker(Purpose::Solo(PathBuf::new())), &added(&["portal"])), [Line::Mode("portal")]);
    }

    #[test]
    fn with_nothing_added_split_screen_offers_collisions_which_are_off() {
        let none = added(&[]);
        let mut p = Picker::new(Purpose::Split, Play::Race, RaceModes::default(), &none);
        assert_eq!((lines(&p, &none), p.chosen, p.on("collision")), (vec![Line::Preset, Line::Mode("collision")], "collision", false));
        turn(&mut p, Line::Mode("collision"), &none);
        assert_eq!(experiment::picked(&none, &p.draft, Play::Race), ["collision"]);
        assert!(lines(&p, &none).contains(&Line::Knob("collision", "bounce")));
    }

    #[test]
    fn every_pair_of_race_and_mode_is_open_or_grey_with_a_reason() {
        let (a, tr) = (all(), |m: &str| m.to_string());
        for play in Play::ALL {
            for purpose in [Purpose::Split, Purpose::Solo(PathBuf::new()), Purpose::Server] {
                let mut p = Picker::new(purpose, play, RaceModes::default(), &a);
                assert!(clash(play, p.chosen).is_none());
                for m in experiment::CHOICES {
                    p.draft.set(m, true);
                }
                let w = window(&p, &a, &tr);
                let offers = p.purpose.offers(&a);
                let hidden: Vec<_> = experiment::CHOICES.into_iter().filter(|m| !offers.contains(m)).collect();
                assert_eq!(hidden, if matches!(p.purpose, Purpose::Solo(_)) { &["collision"][..] } else { &[] });
                assert_eq!(w.picks.len(), offers.len());
                for (m, shown) in offers.into_iter().zip(&w.picks) {
                    let why = clash(play, m).map(|c| reason(c).to_string());
                    assert_eq!((shown.on, &shown.why), (why.is_none(), &why), "{play:?} {m}");
                    turn(&mut p, Line::Mode(m), &a);
                    assert_eq!(p.draft.has(m), why.is_some(), "{play:?} {m}: a grey tick stays for other races");
                }
                let common = w.about.contains(screens::ONE_RACE);
                assert_eq!(common, p.purpose == Purpose::Split && play == Play::Race, "{play:?}: items are chosen");
            }
        }
    }

    #[test]
    fn the_descriptions_are_the_launchers() {
        let list = include_str!("../../tmf-launcher/assets/addons/addons.json");
        let german = |m: &str| screens::own_texts("de").iter().find(|(id, _)| *id == m).map(|(_, t)| *t);
        for m in experiment::CHOICES {
            let a = tmf_ui::addons::of_mode(m).unwrap();
            for (lang, text) in [("en", a.text), ("de", german(a.text).unwrap())] {
                // The list has only what a launcher switches on.
                assert_eq!(list.contains(&format!("\"{lang}\": \"{text}\"")), a.kind == Kind::Mode, "{m} {lang}");
            }
        }
    }

    #[test]
    fn keys_go_from_side_to_side() {
        let a = all();
        let mut p = picker(Purpose::Split);
        p.draft.set("portal", true);
        p.chosen = "portal";
        let l = lines(&p, &a);
        let go = |key, from: usize, near: usize| step(&l, p.chosen, key, Some(from), Some(near));
        // The template, the modes, then the settings.
        let first = 1 + experiment::CHOICES.len();
        assert_eq!(go(Key::Right, 2, first + 1), Some(first), "the first setting");
        assert_eq!(go(Key::Left, first + 1, 3), Some(2), "back to the chosen one");
        assert_eq!(go(Key::Down, 0, first), Some(2));
        assert_eq!(go(Key::Down, 2, 3), Some(3));
        p.draft.set("portal", false);
        let l = lines(&p, &a);
        assert_eq!(step(&l, p.chosen, Key::Right, Some(2), None), Some(2), "nothing to set");
    }

    #[test]
    fn two_on_one_keyboard_are_told_who_has_the_mouse() {
        let mut d = RaceModes::default();
        let halves = [Some(Device::Pad(0)), Some(Device::Arrows), Some(Device::Wasd)];
        let note = |seats: &[Option<Device>], a: &Addons, d: &RaceModes| mouse_note(seats, a, &experiment::picked(a, d, Play::Race), &|m| m.to_string());
        let (portal, seat) = (added(&["portal", "kart"]), added(&["firstperson"]));
        assert_eq!(note(&halves, &portal, &d), None, "portals are not ticked");
        assert!(note(&halves, &seat, &d).unwrap().contains("player 3"));
        d.set("portal", true);
        assert_eq!(note(&halves, &portal, &d), Some(screens::SPLIT_NOTE_AIM.replace("%1", "3")));
        assert_eq!(note(&halves, &added(&["kart"]), &d), None, "the add-on is gone");
        for alone in [[Some(Device::Keyboard), Some(Device::Pad(0))], [Some(Device::Wasd), None]] {
            assert_eq!(note(&alone, &portal, &d), None);
        }
    }

    #[test]
    fn every_setting_goes_round_through_its_default_and_stays_within_its_limits() {
        let a = all();
        let mut p = picker(Purpose::Split);
        for m in experiment::CHOICES {
            p.draft.set(m, true);
        }
        for line in experiment::CHOICES.into_iter().flat_map(|m| settings(m, &Purpose::Split)).filter(|l| *l != Line::Items) {
            for d in round(&mut p, line, &a) {
                assert_eq!(d.clone().cleaned(), d, "{line:?}");
            }
        }
        assert!(p.draft.options.is_default());
    }

    #[test]
    fn back_undoes_forward() {
        let a = all();
        let mut p = picker(Purpose::Split);
        for line in [Line::Preset].into_iter().chain(catalog::knobs().map(|k| Line::Knob(k.mode, k.key))) {
            for _ in 0..3 {
                let before = p.draft.clone();
                turn(&mut p, line, &a);
                let after = p.draft.clone();
                turn_back(&mut p, line, &a);
                assert_eq!(p.draft, before, "{line:?}");
                turn(&mut p, line, &a);
                assert_eq!(p.draft, after);
            }
        }
        p.draft.set("portal", true);
        p.draft.set("collision", true);
        p.draft.set("items", false);
        turn_back(&mut p, Line::Preset, &a);
        assert!(ticked(&p.draft, &a, p.play).is_empty(), "an own choice is no preset");
    }

    #[test]
    fn items_can_be_taken_out_one_by_one() {
        let a = all();
        let mut p = picker(Purpose::Split);
        turn(&mut p, Line::Items, &a);
        assert_eq!(lines(&p, &a).len(), Item::ALL.len() + 1);
        turn(&mut p, Line::Item(Item::Oil), &a);
        turn(&mut p, Line::Item(Item::Dart), &a);
        let set = p.draft.options.items.item_set();
        assert!(!set.has(Item::Oil) && !set.has(Item::Dart) && set.iter().count() == ItemSet::USUAL.iter().count() - 2);
        turn(&mut p, Line::Item(Item::Oil), &a);
        turn(&mut p, Line::Item(Item::Dart), &a);
        assert!(p.draft.options.is_default());
        turn(&mut p, Line::Item(Item::Shield), &a);
        turn(&mut p, Line::Extras, &a);
        assert_eq!(p.draft.options.items.item_set(), ItemSet::ALL, "one switch for all of them");
        turn(&mut p, Line::Extras, &a);
        assert!(p.draft.options.is_default());
    }

    #[test]
    fn presets_set_the_ticks_and_nothing_else() {
        let a = all();
        let mut p = picker(Purpose::Split);
        p.draft.options.portal.distance = 50;
        let n = experiment::presets(&a, p.play).len();
        for _ in 0..n {
            turn(&mut p, Line::Preset, &a);
            assert!(experiment::preset_of(&a, p.play, &ticked(&p.draft, &a, p.play)).is_some());
        }
        turn(&mut p, Line::Preset, &a);
        assert!(ticked(&p.draft, &a, p.play).is_empty() && p.draft.options.portal.distance == 50);
        p.draft.set("portal", true);
        p.draft.set("collision", true);
        assert_eq!(experiment::preset_of(&a, p.play, &ticked(&p.draft, &a, p.play)), None);
        turn(&mut p, Line::Preset, &a);
        assert!(ticked(&p.draft, &a, p.play).is_empty(), "from an own choice first to none");
    }

    #[test]
    fn every_text_is_there_in_german() {
        let a = all();
        let asked = RefCell::new(Vec::new());
        let tr = |m: &str| {
            asked.borrow_mut().push(m.to_string());
            m.to_string()
        };
        for purpose in [Purpose::Split, Purpose::Solo(PathBuf::new()), Purpose::Server] {
            let mut p = picker(purpose);
            for m in experiment::CHOICES {
                p.chosen = m;
                p.draft.set(m, true);
                for l in lines(&p, &a) {
                    for _ in 0..12 {
                        turn(&mut p, l, &a);
                        if p.items.is_some() { tr(items_window(&p, &a, &tr).title) } else { tr(window(&p, &a, &tr).title) };
                    }
                    p.items = None;
                    p.draft.set(m, true);
                }
            }
        }
        for c in [Clash::NeedsOthers, Clash::NotTogether, Clash::NotForPoints] {
            tr(reason(c));
        }
        tr(screens::SPLIT_NOTE_LOOK);
        tr(screens::SPLIT_NOTE_AIM);
        field_text(&[], &tr);
        field_text(&experiment::CHOICES, &tr);
        for m in asked.into_inner() {
            assert!(screens::has_own_text("de", &m), "{m}");
        }
    }

    #[test]
    fn the_field_names_what_is_on() {
        let tr = |m: &str| m.trim_start_matches("|Modes|").to_string();
        assert_eq!(field_text(&[], &tr), "None");
        assert_eq!(field_text(&["portal"], &tr), "Portals");
        assert_eq!(field_text(&["portal", "coop", "firewater"], &tr), "Portals, Co-op");
        assert_eq!(field_text(&["items", "portal", "collision"], &tr), "3 active");
    }

    #[test]
    fn a_game_for_a_server_takes_the_choice() {
        let mut g = tmf_mp::game::Game { items: Some("dart".into()), ..Default::default() };
        let mut d = of_game(&g);
        assert_eq!(d.options.items.item_set().iter().count(), 1);
        d.set("portal", true);
        d.set("firewater", true);
        d.options.portal.own_only = true;
        into_game(&d, &mut g);
        assert_eq!((g.modes.names().collect::<Vec<_>>(), g.items.as_deref(), g.options.portal.own_only, g.check()), (vec!["portal"], Some("dart"), true, Ok(())));
    }
}
