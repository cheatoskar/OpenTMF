//! Mods page: tiles of everything installed or on offer and of the built-in game modes, which gather into a list beside the
//! details of the one that was clicked (`mod_details.rs`); sources and ZIP behind "Manage" (`mod_manage.rs`).
//! docs/PLUGIN-API.md 11.3. Own feature of OpenTMF, no counterpart in the original.

use egui::{Align, Align2, Color32, Id, Layout, Pos2, Rect, Sense, Stroke, StrokeKind, TextureId, Ui, UiBuilder, pos2, vec2};
use tmf_update::Version;

use super::{addons, mod_details, mod_manage};
use crate::app::{LauncherState, notice_line};
use crate::mods::index::Offer;
use crate::mods::origin::Origin;
use crate::mods::{Confirm, IndexState, ModsState, Status, host_version};
use crate::strings::mods as S;
use crate::theme::{
    ACCENT, ACCENT_LIGHT, BAD, BORDER, CARD_GAP, GOOD, H_SMALL, INK, R_CONTROL, R_ROW, SURFACE_HOVER, SURFACE_ROW, TEXT, TEXT_DIM, TEXT_MUTED,
    WARN, ty,
};
use crate::widgets::{
    BtnSize, activated, alpha, banner, button, button_width, chip, draw_focus_ring, elided, font, r, semi, text, text_field, toggle,
};

/// Duration of the change between tiles and details.
const SECONDS: f32 = 0.23;
const TILE: (f32, f32) = (222.0, 52.0);
const LIST_ROW: f32 = 44.0;
const TOGGLE: f32 = 42.0;
const EMPTY_LINE: f32 = 20.0;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ModKey {
    Addon(&'static str),
    /// Package folder, or the id of an index entry that is not installed.
    Mod(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shown {
    #[default]
    All,
    On,
    Off,
    Updates,
}

/// What the page shows; survives a change of the page.
#[derive(Default)]
pub struct ModsView {
    /// The one whose details are open; `None` shows the tiles.
    pub open: Option<ModKey>,
    pub manage: bool,
    query: String,
    shown: Shown,
    /// 0 = tiles, 1 = list and details.
    t: f32,
    /// Opened last: grows out of its tile and shrinks back into it.
    last: Option<ModKey>,
    /// Hand the keyboard focus to `last` once the change is over.
    focus: bool,
    grid_y: f32,
    list_y: f32,
    /// Bring the row of `last` into sight.
    find_row: bool,
    /// Screenshots only: holds the change at this point.
    pub shot_t: Option<f32>,
}

impl ModsView {
    pub fn open(&mut self, key: ModKey) {
        if self.open.is_none() {
            self.focus = true;
            self.find_row = true;
        }
        self.manage = false;
        self.last = Some(key.clone());
        self.open = Some(key);
    }

    /// From another page: its row is brought into sight even if the details of another mod were open.
    pub fn jump(&mut self, key: ModKey) {
        self.open = None;
        self.open(key);
    }

    /// One step back. Returns whether there was one.
    pub fn back(&mut self) -> bool {
        if self.manage {
            self.manage = false;
            return true;
        }
        self.focus |= self.open.is_some();
        self.open.take().is_some()
    }

    /// Moves towards the open view and asks for the next frame only while it moves.
    fn step(&mut self, ui: &Ui, animate: impl Fn() -> bool) {
        let goal = if self.open.is_some() { 1.0 } else { 0.0 };
        if let Some(t) = self.shot_t {
            self.t = t;
        } else if self.t != goal {
            let d = ui.input(|i| i.stable_dt) / SECONDS;
            self.t = if animate() { self.t + (goal - self.t).clamp(-d, d) } else { goal };
            ui.ctx().request_repaint();
        }
    }
}

pub(super) enum Action {
    Open(ModKey),
    Back,
    Manage,
    UpdateAll,
    Addon(&'static str, bool),
    GetExample,
    Enable(String, bool),
    Network(String, bool),
    SafeMode(bool),
    AutoUpdate(bool),
    GameMenu(bool),
    AskEnable(String),
    AskRemove(String),
    RemoveData(bool),
    ConfirmRemove(String),
    Cancel,
    Answer(String, bool),
    Install(Box<Offer>),
    RefreshIndex,
    /// Reads the package folders again.
    CheckAgain,
    Hub(bool),
    AddSource,
    RemoveSource(usize),
    #[cfg(not(target_os = "android"))]
    AskZip,
    #[cfg(not(target_os = "android"))]
    InstallZip,
    CloseMessage,
}

pub fn show(ui: &mut Ui, st: &mut LauncherState) {
    let own_child = st.child.is_some();
    st.mods.tick(own_child);
    st.mods.load_icons(ui.ctx());
    st.mods.load_covers(ui.ctx());
    st.mods.page_shown();
    let shown = match &st.mods_view.open {
        Some(ModKey::Mod(id)) => Some(id.clone()),
        _ => None,
    };
    st.mods.load_offer_pictures(ui.ctx(), shown.as_deref());

    let mut act: Vec<Action> = Vec::new();
    let mut v = std::mem::take(&mut st.mods_view);
    let known = match &v.open {
        Some(ModKey::Mod(id)) => st.mods.installed(id).is_some() || st.mods.offers.iter().any(|o| &o.id == id),
        _ => true,
    };
    if !known {
        v.back();
    }
    let shot = st.shot;
    v.step(ui, || !shot && crate::system::animations_on());

    notices(ui, &st.mods, &mut act);
    top_bar(ui, st, v.manage, &mut act);
    let body = ui.available_rect_before_wrap();
    if v.manage {
        let area = UiBuilder::new().max_rect(body);
        ui.scope_builder(area, |ui| mod_manage::show(ui, &mut st.mods, st.shot_scroll, &mut act));
    } else {
        views(ui, body, st, &mut v, &mut act);
    }
    mod_details::confirm(ui, &st.mods, &mut act);
    st.mods_view = v;
    for a in act {
        apply(st, a);
    }
}

pub(super) fn apply(st: &mut LauncherState, a: Action) {
    let m = &mut st.mods;
    match a {
        Action::Open(key) => st.mods_view.open(key),
        Action::Back => _ = st.mods_view.back(),
        Action::Manage => st.mods_view.manage = true,
        Action::UpdateAll => m.update_all(),
        Action::Addon(id, on) => {
            st.settings.addons.set(id, on);
            st.dirty = true;
        }
        Action::GetExample => st.example.get(),
        Action::Enable(id, on) => {
            m.confirm = None;
            m.set_enabled(&id, on);
        }
        Action::Network(id, on) => m.set_network(&id, on),
        Action::SafeMode(on) => m.set_safe_mode(on),
        Action::GameMenu(on) => st.settings.interface.mod_menu = on,
        Action::AutoUpdate(on) => st.updater.set_mods_auto_update(on),
        Action::AskEnable(id) => m.confirm = Some(Confirm::Enable(id)),
        Action::AskRemove(id) => {
            m.remove_data = false;
            m.confirm = Some(Confirm::Remove(id));
        }
        Action::RemoveData(v) => m.remove_data = v,
        Action::ConfirmRemove(id) => {
            let with_data = m.remove_data;
            m.confirm = None;
            m.uninstall(&id, with_data);
        }
        Action::Cancel => m.confirm = None,
        Action::Answer(id, yes) => m.answer(&id, yes),
        Action::Install(o) => m.install_offer(&o),
        Action::RefreshIndex => m.refresh_index(),
        Action::CheckAgain => m.refresh(),
        Action::Hub(on) => m.set_hub(on),
        Action::AddSource => m.add_source(),
        Action::RemoveSource(i) => m.remove_source(i),
        #[cfg(not(target_os = "android"))]
        Action::AskZip => m.confirm = Some(Confirm::Zip),
        #[cfg(not(target_os = "android"))]
        Action::InstallZip => m.install_zip(),
        Action::CloseMessage => m.message = None,
    }
}

/// For the start page. Plugins first: those that are on, the other installed ones, those the hub offers for this version.
/// Then the game modes: those that are on, those that were, the others.
pub(super) fn plugins_first(st: &LauncherState) -> Vec<Entry> {
    let [horizon, external, mut own] = entries(st, Shown::All, "");
    let hub = horizon.into_iter().filter(|e| !matches!(e.end, End::Install(Err(_))));
    let mut all: Vec<Entry> = hub.chain(external.into_iter().filter(|e| !matches!(e.end, End::Install(_)))).collect();
    all.sort_by_key(|e| match e.end {
        End::Install(_) => 2,
        _ => u8::from(!e.on() || e.held),
    });
    own.sort_by_key(|e| (!e.on(), !matches!(e.key, ModKey::Addon(id) if st.settings.addons.was_used(id))));
    all.extend(own);
    all
}

/// The names of what the next start of the game has.
pub fn names_on(st: &LauncherState) -> Vec<String> {
    entries(st, Shown::On, "").into_iter().flatten().filter(|e| !e.held).map(|e| e.name).collect()
}

fn notices(ui: &mut Ui, m: &ModsState, act: &mut Vec<Action>) {
    if m.running {
        banner(ui, WARN, TEXT, S::GAME_RUNNING());
    }
    if let Some(e) = &m.profile_err {
        banner(ui, BAD, TEXT, &format!("{}: {e}", S::PROFILE_ERR()));
    }
    if let Some((ok, msg)) = &m.message {
        if notice_line(ui, if *ok { GOOD } else { BAD }, msg, &[(S::BTN_CLOSE(), false)], None).is_some() {
            act.push(Action::CloseMessage);
        }
    }
}

/// The next start of the game has a mod, a game mode or First Person, and with it the menu on Insert
/// (`PluginHost::allow_menu`).
pub(super) fn any_on(st: &LauncherState) -> bool {
    st.settings.addons.in_menu() || !st.mods.profile.safe_mode() && st.mods.packages.iter().any(|p| st.mods.is_enabled(p))
}

/// The line above both views: what is new, the switch, "Update all" and "Manage".
fn top_bar(ui: &mut Ui, st: &LauncherState, managing: bool, act: &mut Vec<Action>) {
    let m = &st.mods;
    let n = m.updates().len();
    let (msg, color) = state_line(m, n);
    let full = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(full, H_SMALL), Sense::hover());
    let area = UiBuilder::new().id_salt("mods-top").max_rect(rect).layout(Layout::right_to_left(Align::Center));
    let left = ui
        .scope_builder(area, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            if button(ui, S::BTN_MANAGE(), BtnSize::Small, false, !managing) {
                act.push(Action::Manage);
            }
            let label = if n > 0 { format!("{} ({n})", S::BTN_UPDATE_ALL()) } else { S::BTN_UPDATE_ALL().to_string() };
            let can = n > 0 && m.can_install() && !m.busy();
            if button_hint(ui, &label, true, can, m.running.then(S::UPDATE_WAITS)) {
                act.push(Action::UpdateAll);
            }
            // TM Horizon manages the mods of an install it updates (install.json `updates`), so there is no switch then.
            if st.install_updates.as_deref() == Some("tm-horizon") {
                text(ui, S::AUTO_UPDATE_HORIZON(), ty::CONTROL, TEXT_DIM);
            } else {
                let mut on = st.updater.prefs.mods_auto_update;
                if toggle(ui, &mut on) {
                    act.push(Action::AutoUpdate(on));
                }
                text(ui, S::AUTO_UPDATE(), ty::CONTROL, TEXT_DIM).on_hover_text(S::AUTO_UPDATE_HINT());
            }
            let forced = any_on(st);
            if forced {
                // Nothing to switch, and the words say why.
                text(ui, S::MOD_MENU_ON(), ty::CONTROL, TEXT_DIM).on_hover_text(S::MOD_MENU_FORCED());
            } else {
                let mut on = st.settings.interface.mod_menu;
                if toggle(ui, &mut on) {
                    act.push(Action::GameMenu(on));
                }
                text(ui, S::MOD_MENU(), ty::CONTROL, TEXT_DIM).on_hover_text(S::MOD_MENU_HINT());
            }
            ui.min_rect().left()
        })
        .inner;
    let line = elided(ui, &msg, ty::CONTROL, color, (left - rect.left() - 16.0).max(40.0));
    ui.painter().galley(pos2(rect.left(), rect.center().y - line.size().y / 2.0), line, color);
    ui.add_space(14.0);
}

fn state_line(m: &ModsState, updates: usize) -> (String, Color32) {
    if let Some(name) = &m.job {
        let (done, total) = m.job_progress;
        let mb = |b: u64| b as f64 / (1024.0 * 1024.0);
        let size = match (done, total) {
            (0, 0) => String::new(),
            (_, 0) => format!(" {:.1} MB", mb(done)),
            _ => format!(" {:.1} / {:.1} MB", mb(done), mb(total)),
        };
        return (format!("{} {name}…{size}", S::WORKING()), TEXT);
    }
    match (&m.index_state, updates) {
        (IndexState::Loading, _) => (S::INDEX_LOADING().into(), TEXT_DIM),
        (_, 1) => (S::ONE_UPDATE().into(), TEXT),
        (_, 2..) => (format!("{updates} {}", S::MANY_UPDATES()), TEXT),
        _ if !m.asks.is_empty() => (S::ASK_WAITS().into(), WARN),
        (IndexState::NotLoaded, _) => (S::NOT_CHECKED().into(), TEXT_DIM),
        _ if !m.index_errors.is_empty() => (S::INDEX_FAILED().into(), WARN),
        _ => (S::ALL_CURRENT().into(), TEXT_DIM),
    }
}

/// Icon of an entry: the picture of a package, a drawn one, or the first letter.
pub(super) enum Face {
    Addon(&'static str),
    Picture(TextureId),
    Letter,
}

/// Right end of an entry.
pub(super) enum End {
    Switch(bool),
    /// Not installed; `None` when it needs a newer OpenTMF.
    Install(Result<Box<Offer>, Version>),
    Nothing,
}

pub(super) struct Entry {
    pub key: ModKey,
    pub name: String,
    pub face: Face,
    pub end: End,
    pub note: Option<(&'static str, Color32)>,
    /// `safe_mode` keeps the game from loading it; the switch still shows and changes the choice for this one.
    pub held: bool,
}

impl Entry {
    pub fn on(&self) -> bool {
        matches!(self.end, End::Switch(true))
    }
}

/// The three sections: from the TM Horizon hub, from anywhere else, the game modes of OpenTMF.
fn entries(st: &LauncherState, shown: Shown, query: &str) -> [Vec<Entry>; 3] {
    let m = &st.mods;
    let query = query.trim().to_lowercase();
    let fits = |e: &Entry| {
        let by_state = match shown {
            Shown::All => true,
            Shown::On => e.on(),
            Shown::Off => matches!(e.end, End::Switch(false)),
            Shown::Updates => matches!(&e.key, ModKey::Mod(id) if m.installed(id).is_some_and(|p| m.update_for(p).is_some())),
        };
        by_state && e.name.to_lowercase().contains(&query)
    };
    let own = tmf_ui::addons::modes().map(|a| Entry {
        key: ModKey::Addon(a.id),
        name: a.name.into(),
        face: Face::Addon(a.id),
        end: End::Switch(st.settings.addons.has(a.id)),
        note: None,
        held: false,
    });
    let installed = |hub: bool| m.packages.iter().filter(move |p| m.from_hub(&p.folder) == hub).map(|p| {
        let status = m.status(p);
        let note = match &status {
            Status::Failed(_) => Some((S::BADGE_FAILED(), BAD)),
            _ if m.asks.iter().any(|a| a.new.id == p.folder) => Some((S::NOTE_ASKS(), WARN)),
            Status::NeedsRestart => Some((S::BADGE_RESTART(), WARN)),
            _ if m.waiting.contains_key(&p.folder) => Some((S::NOTE_WAITS(), WARN)),
            _ => m.update_for(p).map(|_| (S::NOTE_UPDATE(), ACCENT_LIGHT)),
        };
        Entry {
            key: ModKey::Mod(p.folder.clone()),
            name: p.name().into(),
            face: m.icon_id(&p.folder).map_or(Face::Letter, Face::Picture),
            end: if matches!(status, Status::Failed(_)) { End::Nothing } else { End::Switch(m.is_enabled(p)) },
            note,
            held: m.profile.safe_mode(),
        }
    });
    let host = host_version();
    let offered = |hub: bool| m.available().into_iter().filter(move |o| m.offered_by_hub(o) == hub).map(|o| Entry {
        key: ModKey::Mod(o.id.clone()),
        name: o.name.clone(),
        face: m.offer_icon_id(o).map_or(Face::Letter, Face::Picture),
        end: End::Install(o.needs_host(&host).map_or_else(|| Ok(Box::new(o.clone())), |v| Err(v.clone()))),
        note: None,
        held: false,
    });
    let [horizon, external] = [true, false].map(|hub| installed(hub).chain(offered(hub)).filter(&fits).collect());
    [horizon, external, own.filter(&fits).collect()]
}

/// Places of the entries of all sections, of their headings and of the line that stands for an empty one, from the top left corner of the scrolled content.
struct Places {
    cells: Vec<Rect>,
    heads: [Option<f32>; 3],
    lines: [Option<f32>; 3],
    height: f32,
}

/// `line`: height of an empty section, 0 leaves it out.
fn places(counts: [usize; 3], w: f32, columns: usize, row: f32, gap: f32, head: f32, line: f32) -> Places {
    let cell = (w - gap * (columns - 1) as f32) / columns as f32;
    let (mut y, mut cells, mut heads, mut lines) = (0.0, Vec::new(), [None; 3], [None; 3]);
    for (s, n) in counts.into_iter().enumerate().filter(|(_, n)| *n > 0 || line > 0.0) {
        heads[s] = Some(y);
        y += head;
        if n == 0 {
            lines[s] = Some(y);
            y += line + 10.0;
            continue;
        }
        for i in 0..n {
            let (c, l) = ((i % columns) as f32, (i / columns) as f32);
            cells.push(Rect::from_min_size(pos2(c * (cell + gap), y + l * (row + gap)), vec2(cell, row)));
        }
        y += n.div_ceil(columns) as f32 * (row + gap) + 10.0;
    }
    Places { cells, heads, lines, height: y }
}

fn grid_places(counts: [usize; 3], w: f32, line: f32) -> Places {
    let columns = (((w + 8.0) / (TILE.0 + 8.0)) as usize).max(1);
    places(counts, w, columns, TILE.1, 8.0, 30.0, line)
}

fn list_places(counts: [usize; 3], w: f32) -> Places {
    places(counts, w, 1, LIST_ROW, 2.0, 26.0, 0.0)
}

/// Slow at both ends.
fn ease(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

fn lerp(a: Rect, b: Rect, t: f32) -> Rect {
    Rect::from_min_max(a.min + (b.min - a.min) * t, a.max + (b.max - a.max) * t)
}

fn views(ui: &mut Ui, body: Rect, st: &LauncherState, v: &mut ModsView, act: &mut Vec<Action>) {
    let list_w = if body.width() > 1500.0 { 420.0 } else if body.width() > 800.0 { 304.0 } else { 260.0 };
    let panel = Rect::from_min_size(body.min, vec2(list_w, body.height()));
    let details = Rect::from_min_max(pos2(panel.right() + CARD_GAP, body.top()), body.max);
    // The tools change their place at once; everything else travels.
    let grid_area = Rect::from_min_max(pos2(body.left(), body.top() + H_SMALL + 10.0), body.max);
    let list_area = Rect::from_min_max(pos2(panel.left(), panel.top() + 2.0 * H_SMALL + 16.0), panel.max);
    let open = v.open.is_some();
    if open {
        ui.painter().vline(panel.right() + CARD_GAP / 2.0, panel.y_range(), Stroke::new(1.0, BORDER));
        tools(ui, panel, v, true, st, act);
    } else {
        tools(ui, body, v, false, st, act);
    }

    let sections = entries(st, v.shown, &v.query);
    let counts = [0, 1, 2].map(|i: usize| sections[i].len());
    let all: Vec<&Entry> = sections.iter().flatten().collect();
    let gutter = crate::theme::ROW_GAP + 6.0;
    let unfiltered = v.shown == Shown::All && v.query.trim().is_empty();
    let grid = grid_places(counts, grid_area.width() - gutter, if unfiltered { EMPTY_LINE } else { 0.0 });
    let list = list_places(counts, list_area.width() - gutter);
    if v.find_row {
        v.find_row = false;
        if let Some(i) = all.iter().position(|e| v.last.as_ref() == Some(&e.key)) {
            v.list_y = (list.cells[i].center().y - list_area.height() / 2.0).clamp(0.0, (list.height - list_area.height()).max(0.0));
        }
    }

    if v.t > 0.0 && v.t < 1.0 {
        moving(ui, body, st, v, &all, (&grid, grid_area), (&list, list_area), details);
        crate::turning::hold(ui);
        return;
    }
    let (at, area, target_y, id) = if open { (&list, list_area, v.list_y, "mods-list") } else { (&grid, grid_area, v.grid_y, "mods-grid") };
    let focus = std::mem::take(&mut v.focus);
    let y = if open { target_y } else { st.shot_scroll.unwrap_or(target_y) };
    let out = ui
        .scope_builder(UiBuilder::new().max_rect(area), |ui| {
            let mut scroll = egui::ScrollArea::vertical().id_salt(id).auto_shrink([false, false]);
            if focus || st.shot {
                scroll = scroll.vertical_scroll_offset(y);
            }
            scroll.show(ui, |ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(area.width() - gutter, at.height), Sense::hover());
                heads(ui, rect.min, at, open, &st.mods);
                for (e, place) in all.iter().zip(&at.cells) {
                    let place = place.translate(rect.min.to_vec2());
                    cell(ui, place, e, v.open.as_ref() == Some(&e.key), if open { 1.0 } else { 0.0 }, &st.mods, act);
                    if focus && v.last.as_ref() == Some(&e.key) {
                        ui.memory_mut(|m| m.request_focus(cell_id(&e.key)));
                    }
                }
                if !open {
                    remarks(ui, &st.mods, all.is_empty(), v);
                } else if all.is_empty() {
                    text(ui, S::NO_MATCH(), ty::CONTROL, TEXT_DIM);
                }
            })
        })
        .inner;
    crate::turning::note(ui, &out);
    if open {
        v.list_y = out.state.clamped_offset().y;
        let area = UiBuilder::new().id_salt("mod-details").max_rect(details);
        if let Some(key) = &v.open {
            ui.scope_builder(area, |ui| mod_details::show(ui, st, key, act));
        }
    } else {
        v.grid_y = out.state.clamped_offset().y;
    }
}

/// One frame of the change. Nothing in it can be clicked; Escape and the other ways back still turn it around.
#[allow(clippy::too_many_arguments)]
fn moving(ui: &mut Ui, body: Rect, st: &LauncherState, v: &ModsView, all: &[&Entry], grid: (&Places, Rect), list: (&Places, Rect), details: Rect) {
    let t = ease(v.t);
    let mut dead = Vec::new();
    let mut ui = ui.new_child(UiBuilder::new().id_salt("mods-moving").max_rect(body).sense(Sense::hover()));
    ui.set_clip_rect(ui.clip_rect().intersect(body));
    let mut from = None;
    for (i, e) in all.iter().enumerate() {
        let a = grid.0.cells[i].translate(grid.1.min.to_vec2() - vec2(0.0, v.grid_y));
        let b = list.0.cells[i].translate(list.1.min.to_vec2() - vec2(0.0, v.list_y));
        if v.last.as_ref() == Some(&e.key) {
            from = Some(a);
        }
        // Rows below or above the list fade instead of ending on the page's edge.
        let hidden = !list.1.contains_rect(b);
        let mut one = ui.new_child(UiBuilder::new().id_salt(("moving", &e.key)).max_rect(body));
        if hidden {
            one.set_opacity(1.0 - t);
        }
        cell(&mut one, lerp(a, b, t), e, v.open.as_ref() == Some(&e.key), t, &st.mods, &mut dead);
    }
    let Some(key) = &v.last else { return };
    let from = from.unwrap_or(Rect::from_center_size(details.center(), vec2(TILE.0, TILE.1)));
    let rect = lerp(from, details, t);
    let mut inside = ui.new_child(UiBuilder::new().id_salt("mod-growing").max_rect(rect));
    inside.set_clip_rect(ui.clip_rect().intersect(rect));
    inside.set_opacity((v.t * 4.0).min(1.0));
    inside.painter().rect(rect, r(R_ROW), INK, Stroke::new(1.0, BORDER.gamma_multiply(1.0 - t)), StrokeKind::Inside);
    // Laid out at its full size from the start, so no line of text breaks anew on the way.
    let area = UiBuilder::new().id_salt("mod-details").max_rect(Rect::from_min_size(rect.min, details.size()));
    inside.multiply_opacity(((v.t - 0.35) / 0.65).clamp(0.0, 1.0));
    inside.scope_builder(area, |ui| mod_details::show(ui, st, key, &mut dead));
}

fn cell_id(key: &ModKey) -> Id {
    Id::unique(("mod-cell", key))
}

fn heads(ui: &Ui, min: Pos2, at: &Places, list: bool, m: &ModsState) {
    let p = ui.painter();
    let off = m.profile.safe_mode();
    let notes = [(S::HORIZON_SUB(), TEXT_DIM), (S::UNCHECKED(), TEXT_DIM), (S::ADDON_SUB(), ACCENT_LIGHT)];
    for (i, (y, name)) in at.heads.iter().zip([S::SEC_HORIZON(), S::SEC_EXTERNAL(), S::SEC_OWN()]).enumerate() {
        let Some(y) = y else { continue };
        let (look, color, x) = if list { (font(ty::SMALL), TEXT_MUTED, 8.0) } else { (semi(ty::BODY), TEXT, 0.0) };
        let pos = min + vec2(x, y + 4.0);
        let name = p.text(pos, Align2::LEFT_TOP, name, look, color);
        let (note, tint) = if off && i < 2 { (S::ALL_OFF(), WARN) } else { notes[i] };
        p.text(pos2(name.right() + 8.0, name.center().y), Align2::LEFT_CENTER, note, font(ty::SMALL), tint);
    }
    for (y, line) in at.lines.iter().zip([empty_hub(m), S::EMPTY_EXTERNAL(), ""]) {
        if let Some(y) = y {
            p.text(min + vec2(0.0, *y), Align2::LEFT_TOP, line, font(ty::CONTROL), TEXT_MUTED);
        }
    }
}

fn empty_hub(m: &ModsState) -> &'static str {
    match m.index_state {
        _ if m.plugins_dir().is_none() => S::NO_DATA_DIR(),
        _ if !m.hub_on => S::EMPTY_HUB_OFF(),
        IndexState::NotLoaded => S::INDEX_NOT_LOADED(),
        IndexState::Loading => S::INDEX_LOADING(),
        IndexState::Loaded if !m.index_errors.is_empty() => S::INDEX_FAILED(),
        IndexState::Loaded => S::EMPTY_HUB(),
    }
}

/// Search and filter, in one line above the tiles or in two above the list; above the tiles also the switch that keeps
/// the game from loading any package.
fn tools(ui: &mut Ui, area: Rect, v: &mut ModsView, list: bool, st: &LauncherState, act: &mut Vec<Action>) {
    if !list && !st.mods.packages.is_empty() {
        let line = Rect::from_min_size(area.min, vec2(area.width(), H_SMALL));
        let place = UiBuilder::new().id_salt("mods-all").max_rect(line).layout(Layout::right_to_left(Align::Center));
        ui.scope_builder(place, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let mut on = !st.mods.profile.safe_mode();
            if toggle(ui, &mut on) {
                act.push(Action::SafeMode(!on));
            }
            text(ui, S::ALL_SWITCH(), ty::CONTROL, if on { TEXT_DIM } else { WARN }).on_hover_text(S::ALL_HINT());
        });
    }
    let mut chips = vec![(Shown::All, S::SHOW_ALL()), (Shown::On, S::BADGE_ON()), (Shown::Off, S::BADGE_OFF())];
    if v.shown == Shown::Updates || st.mods.packages.iter().any(|p| st.mods.update_for(p).is_some()) {
        chips.push((Shown::Updates, S::SHOW_UPDATES()));
    }
    ui.scope_builder(UiBuilder::new().id_salt("mods-tools").max_rect(area), |ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        let row = |ui: &mut Ui, v: &mut ModsView| {
            for (what, label) in &chips {
                if chip(ui, label, v.shown == *what) {
                    v.shown = *what;
                }
            }
        };
        if list {
            text_field(ui, &mut v.query, "mods_search", S::SEARCH_HINT(), area.width());
            ui.horizontal(|ui| row(ui, v));
        } else {
            ui.horizontal(|ui| {
                // Room for the switch at the right end.
                text_field(ui, &mut v.query, "mods_search", S::SEARCH_HINT(), (area.width() - 480.0).clamp(120.0, 220.0));
                row(ui, v);
            });
        }
    });
}

/// Below the tiles: why nothing (more) is there.
fn remarks(ui: &mut Ui, m: &ModsState, empty: bool, v: &mut ModsView) {
    if empty {
        text(ui, S::NO_MATCH(), ty::CONTROL, TEXT_DIM);
        if button(ui, S::BTN_SHOW_ALL(), BtnSize::Small, false, true) {
            (v.query, v.shown) = (String::new(), Shown::All);
        }
        return;
    }
    if v.shown != Shown::All || !v.query.trim().is_empty() {
        return;
    }
    for e in &m.index_errors {
        text(ui, e, ty::SMALL, BAD);
    }
}

/// A tile (`list` 0), a row of the list (1) or something between them.
fn cell(ui: &mut Ui, rect: Rect, e: &Entry, selected: bool, list: f32, m: &ModsState, act: &mut Vec<Action>) {
    if !ui.is_rect_visible(rect) {
        // Still there for the Tab key.
        ui.interact(rect, cell_id(&e.key), Sense::click());
        return;
    }
    let resp = ui.interact(rect, cell_id(&e.key), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    if activated(ui, &resp) {
        act.push(Action::Open(e.key.clone()));
    }
    let on = e.on();
    let radius = if list > 0.5 { R_CONTROL } else { R_ROW };
    let p = ui.painter();
    p.rect_filled(rect, r(radius), SURFACE_ROW.gamma_multiply(1.0 - list));
    if selected {
        p.rect_filled(rect, r(radius), alpha(ACCENT, (72.0 * list) as u8));
    } else if resp.hovered() {
        p.rect_filled(rect, r(radius), SURFACE_HOVER);
    }
    draw_focus_ring(p, rect, radius, resp.has_focus());

    let side = 32.0 - 4.0 * list;
    let face = Rect::from_center_size(pos2(rect.left() + 10.0 + side / 2.0, rect.center().y), vec2(side, side));
    let dim = if (on || matches!(e.end, End::Nothing)) && !e.held { 1.0 } else { 0.55 };
    paint_face(ui, face, &e.face, &e.name, dim);

    // In the list only the details install, so the names have the room.
    let end_w = match &e.end {
        End::Switch(_) => TOGGLE,
        End::Install(_) if list < 0.5 => button_width(ui, S::BTN_INSTALL(), BtnSize::Small),
        _ => 0.0,
    };
    let x = face.right() + 10.0;
    let color = if dim < 1.0 && !selected { TEXT_DIM } else { TEXT };
    let name = elided(ui, &e.name, ty::BODY, color, (rect.right() - 16.0 - end_w - x).max(20.0));
    let p = ui.painter();
    if name.elided {
        resp.on_hover_text(&e.name);
    }
    match &e.note {
        Some((note, tint)) => {
            p.galley(pos2(x, rect.center().y - name.size().y), name, color);
            p.text(pos2(x, rect.center().y + 1.0), Align2::LEFT_TOP, note, font(ty::SMALL), *tint);
        }
        None => _ = p.galley(pos2(x, rect.center().y - name.size().y / 2.0), name, color),
    }
    if end_w == 0.0 {
        return;
    }
    let end = Rect::from_min_max(pos2(rect.right() - 8.0 - end_w, rect.top()), pos2(rect.right() - 8.0, rect.bottom()));
    let area = UiBuilder::new().id_salt(("mod-end", &e.key)).max_rect(end).layout(Layout::left_to_right(Align::Center));
    ui.scope_builder(area, |ui| match (&e.end, &e.key) {
        (End::Switch(on), key) => {
            let mut on = *on;
            if e.held {
                ui.multiply_opacity(0.5);
            }
            if toggle(ui, &mut on) {
                act.push(switch(key, on));
            }
        }
        (End::Install(offer), _) => {
            if let Some(o) = install_button(ui, offer.as_ref().map(|o| &**o), S::BTN_INSTALL(), m) {
                act.push(Action::Install(Box::new(o.clone())));
            }
        }
        _ => {}
    });
}

/// A package of somebody else shows its rights before it goes on.
pub(super) fn switch(key: &ModKey, on: bool) -> Action {
    match key {
        ModKey::Addon(id) => Action::Addon(*id, on),
        ModKey::Mod(id) if on => Action::AskEnable(id.clone()),
        ModKey::Mod(id) => Action::Enable(id.clone(), false),
    }
}

/// Installs or updates to `offer`; `Err` names the OpenTMF it needs.
pub(super) fn install_button<'a>(ui: &mut Ui, offer: Result<&'a Offer, &Version>, label: &str, m: &ModsState) -> Option<&'a Offer> {
    let hint = match &offer {
        Err(v) => Some(needs(v)),
        Ok(o) => (m.running && m.installed(&o.id).is_some()).then(|| S::UPDATE_WAITS().to_string()),
    };
    let can = offer.is_ok() && m.can_install() && !m.busy();
    let clicked = button_hint(ui, label, true, can, hint.as_deref());
    offer.ok().filter(|_| clicked)
}

pub(super) fn needs(v: &Version) -> String {
    format!("{} {v} {}", S::NEEDS_HOST(), S::NEEDS_HOST_SUFFIX())
}

pub(super) fn button_hint(ui: &mut Ui, label: &str, primary: bool, enabled: bool, hint: Option<&str>) -> bool {
    let w = button_width(ui, label, BtnSize::Small);
    let (rect, _) = ui.allocate_exact_size(vec2(w, H_SMALL), Sense::hover());
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect));
    let clicked = button(&mut child, label, BtnSize::Small, primary, enabled);
    if let Some(h) = hint {
        ui.interact(rect, ui.scope_id().with(("hint", label, rect.min.x as i32, rect.min.y as i32)), Sense::hover()).on_hover_text(h);
    }
    clicked
}

pub(super) fn paint_face(ui: &Ui, rect: Rect, face: &Face, name: &str, opacity: f32) {
    let p = ui.painter();
    let radius = r((rect.width() * 0.22) as u8);
    match face {
        Face::Addon(id) => addons::paint_icon(p, id, rect, opacity),
        Face::Picture(id) => {
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            p.add(egui::epaint::RectShape::filled(rect, radius, Color32::WHITE.gamma_multiply(opacity)).with_texture(*id, uv));
        }
        Face::Letter => {
            p.rect(rect, radius, alpha(ACCENT, 46), Stroke::new(1.0, alpha(ACCENT_LIGHT, 90)), StrokeKind::Inside);
            let initial = name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
            p.text(rect.center(), Align2::CENTER_CENTER, initial, font(rect.width() * 0.45), ACCENT_LIGHT.gamma_multiply(opacity));
        }
    }
}

pub(super) fn paint_key(ui: &Ui, rect: Rect, key: &ModKey, name: &str, m: &ModsState) {
    let face = match key {
        ModKey::Addon(id) => Face::Addon(*id),
        ModKey::Mod(id) => {
            let tex = m.icon_id(id).or_else(|| m.offers.iter().find(|o| &o.id == id).and_then(|o| m.offer_icon_id(o)));
            tex.map_or(Face::Letter, Face::Picture)
        }
    };
    paint_face(ui, rect, &face, name, 1.0);
}

/// Invented mods for `--screenshot`: on, off, with an update, failed, with a long name and not installed.
pub fn sample(m: &mut ModsState) {
    let json = |id: &str, name: &str, kind: &str, version: &str, rights: &str, net: &str| {
        format!(
            r#"{{"id":"{id}","name":"{name}","version":"{version}","kind":"{kind}","abi":1,"games":["opentmf"],"author":"Sample",
            "description":"A sample that shows how the page looks.","permissions":[{rights}]{net}}}"#
        )
    };
    let net = r#","network":{"hosts":["tracks.example"],"why":"Loads random tracks and their pictures."}"#;
    let list = [
        json("input-view", "Input View", "script", "0.3.2", r#""ui","settings","read-game""#, ""),
        json("splits", "Checkpoint Splits and Best Times", "script", "1.1.0", r#""ui","settings","read-game""#, ""),
        json("random", "Random Tracks", "script", "0.4.1", r#""ui","read-game","game-control","network""#, net),
        json("evening", "Evening Look", "shader", "2.3.0", r#""shader""#, ""),
        json("old", "Old Plugin", "script", "0.1.0", "", r#","min_host":"99.0.0""#),
    ];
    m.packages = list
        .iter()
        .map(|t| crate::mods::package::parse_manifest(None, t).expect("sample"))
        .map(|f| crate::mods::package::Package { folder: f.id.clone(), dir: Default::default(), manifest: Ok(f) })
        .collect();
    for (id, on) in [("input-view", true), ("splits", true), ("random", false), ("evening", true)] {
        m.profile.set_enabled(id, "1.0.0", on);
    }
    for (id, from) in [("input-view", Origin::Hub), ("splits", Origin::Hub), ("evening", Origin::Hub), ("random", Origin::Zip(String::new())), ("old", Origin::Zip(String::new()))] {
        m.origins.insert(id.into(), from);
    }
    let hub = m.hub.url.clone();
    let offer = |id: &str, name: &str, version: &str| Offer {
        id: id.into(),
        name: name.into(),
        author: "Sample".into(),
        kind: "script".into(),
        description: "A sample that is not installed.".into(),
        version_text: version.into(),
        version: Version::parse(version).expect("sample"),
        platform: "any".into(),
        url: String::new(),
        sha256: String::new(),
        changelog: "The display can be moved.".into(),
        min_host: None,
        source: if id == "wet" { "https://mods.example/index.json".into() } else { hub.clone() },
        icon_link: String::new(),
        banner_link: String::new(),
        published: None,
    };
    m.offers = vec![offer("input-view", "Input View", "0.4.0"), offer("map", "Track Map", "0.6.0"), offer("wet", "Wet Road", "1.0.1")];
    m.offers.push(offer("splits", "Checkpoint Splits and Best Times", "1.2.0"));
    m.index_state = IndexState::Loaded;
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton};

    struct Page {
        ctx: egui::Context,
        st: LauncherState,
        now: f64,
    }

    impl Page {
        fn new() -> Page {
            let mut st = LauncherState::new(true);
            sample(&mut st.mods);
            st.set_edition(crate::edition::Edition::Mods);
            let mut p = Page { ctx: crate::theme::context(), st, now: 0.0 };
            p.frames(3);
            p
        }

        fn frame(&mut self, events: Vec<Event>) -> std::time::Duration {
            self.now += 0.016;
            let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(980.0, 640.0)));
            let raw = egui::RawInput { screen_rect, events, time: Some(self.now), ..Default::default() };
            let st = &mut self.st;
            let mut out = self.ctx.run_ui(raw, |ui| show(ui, st));
            out.textures_delta.clear();
            out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
        }

        fn frames(&mut self, n: usize) {
            (0..n).for_each(|_| _ = self.frame(Vec::new()));
        }

        fn click(&mut self, pos: Pos2) {
            let press = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
            self.frame(vec![Event::PointerMoved(pos)]);
            self.frame(vec![press(true)]);
            self.frame(vec![press(false)]);
        }

        fn place(&self, key: &ModKey) -> Rect {
            self.ctx.read_response(cell_id(key)).expect("shown").rect
        }
    }

    #[test]
    fn tiles_have_one_size_and_lie_apart_in_every_width() {
        for w in [230.0, 600.0, 948.0, 2200.0] {
            for at in [grid_places([6, 8, 3], w, 0.0), list_places([6, 8, 3], w)] {
                assert_eq!(at.cells.len(), 17);
                for (i, a) in at.cells.iter().enumerate() {
                    assert!((a.size() - at.cells[0].size()).length() < 0.01 && a.left() >= 0.0 && a.right() <= w + 0.01 && a.bottom() <= at.height, "{w}");
                    assert!(at.cells[..i].iter().all(|b| !a.shrink(0.1).intersects(*b)), "{w}: {i} covers another one");
                }
            }
        }
        assert_eq!(grid_places([0, 2, 0], 600.0, 0.0).heads, [None, Some(0.0), None], "no heading without entries");
        let at = grid_places([6, 0, 0], 600.0, EMPTY_LINE);
        assert!(at.heads.iter().all(Option::is_some) && at.lines[0].is_none() && at.lines[2].is_some_and(|y| y + EMPTY_LINE <= at.height));
    }

    #[test]
    fn a_click_on_a_tile_opens_it_and_the_way_back_ends_on_the_tile() {
        let mut p = Page::new();
        let key = ModKey::Addon("portal");
        let tile = p.place(&key);
        p.click(tile.left_center() + vec2(60.0, 0.0));
        assert_eq!(p.st.mods_view.open, Some(key.clone()));
        p.frames(3);
        assert!(p.st.mods_view.back() && !p.st.mods_view.back());
        p.frames(3);
        assert_eq!(p.place(&key), tile);
        assert!(p.ctx.memory(|m| m.has_focus(cell_id(&key))));
    }

    #[test]
    fn the_switch_of_a_tile_does_not_open_it() {
        let mut p = Page::new();
        let tile = p.place(&ModKey::Addon("kart"));
        p.click(tile.right_center() - vec2(30.0, 0.0));
        assert!(p.st.settings.addons.has("kart") && p.st.mods_view.open.is_none());
        // Somebody else's mod shows its rights first.
        let tile = p.place(&ModKey::Mod("random".into()));
        p.click(tile.right_center() - vec2(30.0, 0.0));
        assert!(p.st.mods_view.open.is_none());
        assert_eq!(p.st.mods.confirm, Some(Confirm::Enable("random".into())));
    }

    #[test]
    fn the_change_takes_its_time_can_be_turned_around_and_then_rests() {
        let ctx = crate::theme::context();
        let mut v = ModsView::default();
        let mut now = 0.0;
        let mut frame = |v: &mut ModsView, animate: bool| {
            now += 0.016;
            let raw = egui::RawInput { time: Some(now), ..Default::default() };
            let mut out = ctx.run_ui(raw, |ui| v.step(ui, || animate));
            out.textures_delta.clear();
            (v.t, out.viewport_output[&egui::ViewportId::ROOT].repaint_delay)
        };
        for _ in 0..3 {
            frame(&mut v, true);
        }
        v.open(ModKey::Addon("kart"));
        let half: Vec<f32> = (0..7).map(|_| frame(&mut v, true).0).collect();
        assert!(half.windows(2).all(|w| w[0] < w[1]) && half[6] < 1.0, "{half:?}");
        assert!(frame(&mut v, true).1.is_zero(), "the next frame at once while it moves");
        assert!(v.back());
        assert!(frame(&mut v, true).0 < half[6] + 0.08, "turns around where it is");
        let n = (0..60).take_while(|_| frame(&mut v, true).0 > 0.0).count();
        assert!((3..20).contains(&n), "{n} frames back");
        for _ in 0..3 {
            frame(&mut v, true);
        }
        assert!(!frame(&mut v, true).1.is_zero(), "no more frames afterwards");
        v.open(ModKey::Addon("kart"));
        assert_eq!(frame(&mut v, false).0, 1.0, "at once without animations");
    }

    #[test]
    fn search_and_filter_keep_the_sections_and_their_order() {
        let mut st = LauncherState::new(true);
        sample(&mut st.mods);
        let names = |st: &LauncherState, shown, q: &str| entries(st, shown, q).map(|s| s.into_iter().map(|e| e.name).collect::<Vec<_>>());
        let [horizon, external, own] = names(&st, Shown::All, "");
        assert_eq!(own, ["Kart Items", "Portals", "Co-op", "Car Football"]);
        assert_eq!(horizon, ["Input View", "Checkpoint Splits and Best Times", "Evening Look", "Track Map"], "not installed ones last");
        assert_eq!(external, ["Random Tracks", "Old Plugin", "Wet Road"]);
        assert_eq!(names(&st, Shown::Updates, ""), [vec!["Input View".to_string(), "Checkpoint Splits and Best Times".into()], vec![], vec![]]);
        assert_eq!(names(&st, Shown::All, " track "), [vec!["Track Map".to_string()], vec!["Random Tracks".into()], vec![]]);
        assert_eq!(names(&st, Shown::All, "portal")[2], ["Portals"]);
        st.settings.addons.set("coop", true);
        assert_eq!(names(&st, Shown::On, "")[2], ["Co-op"]);
        assert_eq!(names(&st, Shown::Off, "")[1], ["Random Tracks"]);
        // Switched off together they keep their choices; the built-in ones go on.
        let choices = |st: &LauncherState| entries(st, Shown::On, "").map(|s| s.into_iter().map(|e| (e.name, e.held)).collect::<Vec<_>>());
        let before = choices(&st);
        st.mods.profile.set_safe_mode(true);
        let after = choices(&st);
        assert_eq!(after[2], before[2]);
        assert_eq!(after[0], before[0].iter().map(|(name, _)| (name.clone(), true)).collect::<Vec<_>>());
    }

    #[test]
    fn the_start_page_has_plugins_first_and_only_modes_after_them() {
        let mut st = LauncherState::new(true);
        let names = |st: &LauncherState| plugins_first(st).into_iter().map(|e| e.name).collect::<Vec<_>>();
        assert_eq!(names(&st), ["Kart Items", "Portals", "Co-op", "Car Football"], "no plugins at all");
        st.settings.addons.set("portal", true);
        st.settings.addons.set("portal", false);
        st.settings.addons.set("football", true);
        let modes = ["Car Football", "Portals", "Kart Items", "Co-op"];
        assert_eq!(names(&st), modes);
        sample(&mut st.mods);
        let plugins = ["Input View", "Checkpoint Splits and Best Times", "Evening Look", "Random Tracks", "Old Plugin", "Track Map"];
        assert_eq!(names(&st), [&plugins[..], &modes].concat(), "on, off or failed, then what only the hub has");
        st.mods.offers.iter_mut().for_each(|o| o.min_host = Version::parse("99.0.0"));
        assert!(!names(&st).iter().any(|n| n == "Track Map"), "nothing that needs a newer OpenTMF");
        st.mods.packages.clear();
        assert_eq!(names(&st), modes);
    }

    #[test]
    fn only_mods_and_game_modes_are_counted() {
        let mut st = LauncherState::new(true);
        for id in ["machines", "track3d", "collision", "firstperson"] {
            st.settings.addons.set(id, true);
        }
        assert!(names_on(&st).is_empty());
        st.settings.addons.set("kart", true);
        sample(&mut st.mods);
        assert_eq!(names_on(&st), ["Input View", "Checkpoint Splits and Best Times", "Evening Look", "Kart Items"]);
    }

    #[test]
    fn the_menu_in_the_game_comes_with_the_first_mod() {
        let mut st = LauncherState::new(true);
        assert!(!any_on(&st) && !st.settings.interface.mod_menu, "plain by default");
        st.settings.addons.set("kart", true);
        assert!(any_on(&st));
        st.settings.addons.set("kart", false);
        assert!(!any_on(&st), "used once is not on");
        sample(&mut st.mods);
        assert!(any_on(&st));
        st.mods.profile.set_safe_mode(true);
        assert!(!any_on(&st), "all switched off above the tiles");
    }

    #[test]
    fn a_mod_that_failed_has_its_switch_in_the_details() {
        let mut p = Page::new();
        p.st.mods.profile.set_enabled("old", "0.1.0", false);
        p.st.mods_view.open(ModKey::Mod("old".into()));
        p.frames(30);
        // The switch stands at the right end of the header, below the line about updates.
        for y in (50..130).step_by(10) {
            if p.st.mods.confirm.is_none() {
                p.click(egui::pos2(980.0 - 24.0, y as f32));
            }
        }
        assert_eq!(p.st.mods.confirm, Some(Confirm::Enable("old".into())));
    }

    #[test]
    fn every_entry_has_details() {
        let mut p = Page::new();
        let keys: Vec<ModKey> = entries(&p.st, Shown::All, "").into_iter().flatten().map(|e| e.key).collect();
        for key in keys {
            p.st.mods_view.open(key);
            p.frames(2);
        }
        p.st.mods_view.open(ModKey::Mod("old".into()));
        p.frames(2);
        assert!(p.st.mods_view.open.is_some());
        p.st.mods.packages.clear();
        p.st.mods.offers.clear();
        p.frames(2);
        assert_eq!(p.st.mods_view.open, None, "a removed mod closes its details");
    }
}
