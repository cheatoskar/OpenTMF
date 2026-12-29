//! Play page: a large picture of the chosen half with the start button on it, below it the tracks driven last and the
//! latest replays in one row, and with mods a column with them and the servers. Without a found game its folder is asked for.

use std::path::{Path, PathBuf};

use egui::epaint::RectShape;
use egui::{Align, Align2, Color32, Id, Layout, Rect, Sense, Stroke, StrokeKind, TextureId, Ui, UiBuilder, pos2, vec2};

use super::mods::{self, Action, End};
use super::news_box::{self, Go, Item, cut};
use tmf_mp::favourites;
use tmf_mp::invite::Invite;

use crate::edition::Half;
use crate::app::{Key, LauncherState, Page, RecentTab, fmt_time, hints, margin, notice_line};
use crate::hero;
use crate::medals::Medals;
use crate::servers::Tab;
use crate::strings::{app as SA, mods as SM, play as S};
use crate::theme::{
    ACCENT, ACCENT_LIGHT, BORDER, H_REGULAR, R_ROW, SURFACE_ROW, TEXT, TEXT_DIM, TEXT_MUTED, WARN, ty,
};
use crate::widgets::{
    BtnSize, Icon, TAB_GAP, activated, alpha, button, button_in, button_width, draw_focus_ring, elided, elided_in, field, font, icon, link, link_at,
    paint_toggle, r, semi, tab, text,
};

pub const GAP: f32 = 18.0;
/// Height below the picture of a track, and the picture's shape (as `thumbs.rs` cuts it).
pub const TRACK_TEXT: f32 = 46.0;
pub const SHAPE: f32 = 1.5;
const MEDAL: f32 = 20.0;
pub const BUTTON: f32 = 64.0;
const R_BIG: u8 = 12;
const PLAY_LIGHT: Color32 = Color32::from_rgb(206, 192, 255);

#[derive(Default)]
pub struct PlayView {
    carousel: super::carousel::Carousel,
    /// Of the list of tracks.
    page: usize,
    pub news_open: bool,
    /// Typed while no game is found; `None`: nothing yet.
    folder: Option<String>,
    folder_wrong: bool,
    /// A plugin was installed from here: what went wrong is said here too.
    installs: bool,
}

enum Do {
    Page(Page),
    Servers(Tab),
    Launch(Option<PathBuf>),
    Join(String),
    Mod(Action),
    News(Go),
    CloseStatus,
    Folder(PathBuf),
}

/// Places of the parts in a window without its header.
struct Plan {
    small: bool,
    side: f32,
    picture: Rect,
    strip: Rect,
    /// Mods and servers.
    column: Option<Rect>,
    /// Height of the picture of a track.
    track: f32,
}

impl Plan {
    fn of(full: Rect, with_mods: bool) -> Plan {
        let small = full.width() < 1040.0 || full.height() < 628.0;
        let column_w = if !with_mods || full.width() < 760.0 { 0.0 } else if small { 300.0 } else { 348.0 };
        let main = Rect::from_min_max(full.min, pos2(full.right() - column_w, full.bottom()));
        let track = ((full.height() + crate::app::HEADER) * 0.118).clamp(76.0, 150.0).round();
        let y = main.bottom() - track - if small { 154.0 } else { 162.0 };
        Plan {
            small,
            side: margin(full.width()),
            picture: Rect::from_min_max(main.min, pos2(main.right(), y)),
            strip: Rect::from_min_max(pos2(main.left(), y), main.max),
            column: (column_w > 0.0).then(|| Rect::from_min_max(pos2(main.right(), full.top()), full.max)),
            track,
        }
    }

    /// How many tracks stand side by side, and the width of one.
    fn columns(&self) -> (usize, f32) {
        let w = self.strip.width() - 2.0 * self.side;
        let least = (self.track * 1.75).max(if self.small { 160.0 } else { 180.0 });
        let n = (((w + GAP) / (least + GAP)) as usize).max(1);
        (n, (w - GAP * (n - 1) as f32) / n as f32)
    }
}

pub fn show(ui: &mut Ui, st: &mut LauncherState) {
    let mut act = Vec::new();
    let with_mods = st.edition.has_mods();
    st.servers.thumbs.begin(ui.ctx());
    let news = news_box::items(env!("CARGO_PKG_VERSION"), &st.mods, crate::mods::hub::now_secs(), with_mods);
    if with_mods {
        st.mods.tick(st.child.is_some());
        st.servers.look_at_favourites();
        if st.play.news_open {
            st.mods.load_offer_pictures(ui.ctx(), news_box::first_mod(&news));
        }
    }

    let full = ui.max_rect();
    let plan = Plan::of(full, with_mods);
    let ready = st.packs.is_some();
    // The picture runs out below the line where the row of tracks begins.
    let ground = plan.picture.with_max_y(plan.picture.bottom() + if plan.small { 34.0 } else { 52.0 });
    let below = Rect::from_min_max(plan.picture.left_top() + vec2(plan.side, 0.0), plan.picture.max - vec2(plan.side, if plan.small { 12.0 } else { 16.0 }));
    if with_mods && ready {
        let animate = !st.shot && crate::system::animations_on();
        act.extend(st.play.carousel.show(ui, ground, below, plan.small, animate).map(|key| Do::Mod(Action::Open(key))));
    } else {
        hero::large(ui.painter(), st.edition, ground, !ready);
    }

    let top = Rect::from_min_max(plan.picture.min + vec2(plan.side, 16.0), pos2((plan.picture.right() - plan.side).min(plan.picture.left() + plan.side + 820.0), plan.picture.bottom()));
    ui.scope_builder(UiBuilder::new().id_salt("play-notices").max_rect(top), |ui| {
        st.notices(ui);
        trouble(ui, st, &mut act);
    });
    if ready && !with_mods {
        names(ui, below, st, plan.small);
    }
    if ready {
        start(ui, below, st, plan.small, &mut act);
    } else {
        ui.scope_builder(UiBuilder::new().id_salt("play-folder").max_rect(below).layout(Layout::bottom_up(Align::LEFT)), |ui| find_game(ui, st, &mut act));
    }
    strip(ui, &plan, st, &news, &mut act);
    if let Some(rect) = plan.column {
        column(ui, rect, plan.small, st, &mut act);
    }

    let mut asked = Vec::new();
    if with_mods {
        super::mod_details::confirm(ui, &st.mods, &mut asked);
    }
    act.extend(asked.into_iter().map(Do::Mod));
    if st.play.news_open {
        let (go, stays) = news_box::show(ui, &news, &st.mods);
        st.play.news_open = stays;
        act.extend(go.map(Do::News));
    }
    // Enter starts the game as long as nothing else was chosen. Last, so that the key that led here does not count.
    let free = st.intro.is_none() && !st.play.news_open && st.mods.confirm.is_none();
    if ready && free && ui.memory(|m| m.focused().is_none()) {
        ui.memory_mut(|m| m.request_focus(start_id()));
    }
    for a in act {
        carry_out(st, a);
    }
}

fn carry_out(st: &mut LauncherState, a: Do) {
    match a {
        Do::Page(p) => st.go(p),
        Do::Servers(t) => {
            st.go(Page::Servers);
            st.servers.tab = t;
        }
        Do::Launch(file) => st.launch(file.as_deref()),
        Do::Join(address) => {
            st.join_server(&address, "");
            // What stands in the way is said there.
            if st.child.is_none() {
                st.go(Page::Servers);
                st.servers.tab = Tab::Join;
            }
        }
        Do::Mod(a) => {
            if let Action::Open(key) = a {
                st.go(Page::Mods);
                st.mods_view.jump(key);
            } else {
                st.play.installs = match a {
                    Action::Install(_) => true,
                    Action::CloseMessage => false,
                    _ => st.play.installs,
                };
                mods::apply(st, a);
            }
        }
        Do::News(Go::Mod(key)) => {
            st.go(Page::Mods);
            st.mods_view.jump(key);
        }
        Do::News(Go::Notes) => {
            let url = format!("https://github.com/cheatoskar/OpenTMF/releases/tag/v{}", crate::news::NEWS_OF);
            if let Err(e) = crate::update::open_release_page(&url) {
                st.launch_status = Some((false, e));
            }
        }
        Do::CloseStatus => st.launch_status = None,
        Do::Folder(given) => match packs_in(&given) {
            Some(p) => {
                st.paths_draft.packs = p.display().to_string();
                st.save_paths();
                st.play.folder = None;
            }
            None => st.play.folder_wrong = true,
        },
    }
}

/// The `Packs` folder in a folder of the game, or the folder itself.
fn packs_in(given: &Path) -> Option<PathBuf> {
    if tmf_paths::is_packs_dir(given) {
        return Some(given.to_path_buf());
    }
    tmf_paths::resolve_ci(given, "Packs").filter(|p| tmf_paths::is_packs_dir(p))
}

/// Everything besides the game's files that keeps it from starting, and how the last start went wrong.
fn trouble(ui: &mut Ui, st: &LauncherState, act: &mut Vec<Do>) {
    if !st.shim.is_ok() && !st.shot && notice_line(ui, WARN, S::PHYSICS_MISSING_HINT(), &[(S::BTN_PATHS(), false)], None).is_some() {
        act.push(Do::Page(Page::Paths));
    }
    if !st.client_exists && !st.shot {
        let exe = LauncherState::client_path(st.edition);
        let dir = exe.parent().map_or_else(|| ".".into(), |d| st.shown_path(d));
        notice_line(ui, WARN, &format!("{}. {} {dir}", st.client_missing(), S::CLIENT_ABSENT_DIR_PREFIX()), &[], None);
    }
    if let Some((false, msg)) = &st.launch_status
        && notice_line(ui, WARN, msg, &[(S::CLOSE(), false)], None).is_some()
    {
        act.push(Do::CloseStatus);
    }
    if st.play.installs
        && let Some((false, msg)) = &st.mods.message
        && notice_line(ui, WARN, msg, &[(S::CLOSE(), false)], None).is_some()
    {
        act.push(Do::Mod(Action::CloseMessage));
    }
}

fn start_id() -> Id {
    Id::unique("play-start")
}

/// The name of the original game above the start button, and small in the other corner whose engine it is.
fn names(ui: &Ui, area: Rect, st: &LauncherState, small: bool) {
    let p = ui.painter();
    let bottom = area.bottom() - BUTTON - if small { 22.0 } else { 30.0 };
    let own = |size: f32, right: Option<f32>, bottom: f32, color: Color32| {
        let word = p.layout_no_wrap(crate::branding::APP_NAME.into(), semi(size), color);
        let w = size * 1.35 + word.size().x;
        let left = right.map_or(area.left(), |r| r - w);
        let mid = bottom - word.size().y / 2.0;
        crate::widgets::logo(p, pos2(left + size * 0.45, mid), size * 0.95);
        p.galley(pos2(left + size * 1.35, bottom - word.size().y), word, color);
    };
    let w = (area.width() * 0.42).min((area.height() - BUTTON) * 1.5).clamp(200.0, 720.0);
    match st.logo.sized(w) {
        Some((tex, size)) => {
            p.image(tex.id(), Rect::from_min_size(pos2(area.left(), bottom - size.y), size), crate::logo::WHOLE, Color32::WHITE);
            own(if small { 17.0 } else { 20.0 }, Some(area.right()), area.bottom() - 6.0, Color32::from_white_alpha(220));
        }
        None => own(if small { 44.0 } else { 58.0 }, None, bottom, Color32::WHITE),
    }
}

/// The start button in the lower left corner of `area`, and beside it how the game will look.
fn start(ui: &mut Ui, area: Rect, st: &LauncherState, small: bool, act: &mut Vec<Do>) {
    let running = st.child.is_some();
    let ink = if running { TEXT_DIM } else { Color32::WHITE };
    let label = if running { S::BTN_RUNNING() } else { S::BTN_PLAY() };
    let word = ui.painter().layout_no_wrap(label.into(), semi(ty::PLAY + 2.0), ink);
    let w = (word.size().x + 34.0 + 72.0).max(if small { 176.0 } else { 204.0 });
    let rect = Rect::from_min_size(pos2(area.left(), area.bottom() - BUTTON), vec2(w, BUTTON));
    let resp = ui.interact(rect, start_id(), if running { Sense::hover() } else { Sense::click() });
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, !running, S::BTN_PLAY()));
    let resp = if running { resp } else { resp.on_hover_cursor(egui::CursorIcon::PointingHand) };
    let p = ui.painter();
    let down = resp.is_pointer_button_down_on();
    // It starts with the focus; so that alone glows less than the pointer.
    let glow = if running { 0.0 } else if resp.hovered() { 1.0 } else if resp.has_focus() { 0.5 } else { 0.0 };
    for i in 1..=7 {
        let far = i as f32 * 2.2;
        p.rect_stroke(rect.expand(far), r(R_BIG + far as u8), Stroke::new(2.4, alpha(ACCENT, (glow * 62.0 * (1.0 - i as f32 / 8.0)) as u8)), StrokeKind::Middle);
    }
    p.rect_filled(rect, r(R_BIG), Color32::from_rgba_unmultiplied(16, 14, 26, 205));
    if glow > 0.0 {
        p.rect_filled(rect, r(R_BIG), alpha(ACCENT, if down { 110 } else { (glow * 70.0) as u8 }));
    }
    let edge = if running { BORDER } else if glow > 0.0 { ACCENT_LIGHT } else { ACCENT };
    p.rect_stroke(rect, r(R_BIG), Stroke::new(2.0, edge), StrokeKind::Inside);
    let x = rect.center().x - (word.size().x + 34.0) / 2.0;
    icon(p, Icon::Play, pos2(x + 9.0, rect.center().y), 12.0, if running { TEXT_DIM } else { PLAY_LIGHT });
    p.galley(pos2(x + 34.0, rect.center().y - word.size().y / 2.0), word, ink);
    if !running && activated(ui, &resp) {
        act.push(Do::Launch(None));
    }

    let g = &st.settings.graphics;
    let line = format!("{} × {}  ·  {}", g.resolution[0], g.resolution[1], crate::presets::detect(g).label());
    let line = ui.painter().layout_no_wrap(line, font(ty::BODY), TEXT);
    // The other corner belongs to the name of the engine or to the steps of the pictures.
    if line.size().x > area.right() - rect.right() - 22.0 - if st.edition.has_mods() { 230.0 } else { 150.0 } {
        return;
    }
    let words = Rect::from_min_size(pos2(rect.right() + 22.0, rect.center().y - line.size().y / 2.0), line.size());
    let resp = ui.interact(words.expand(6.0), Id::unique("play-summary"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    ui.painter().galley(words.min, line, TEXT);
    draw_focus_ring(ui.painter(), words.expand(5.0), R_ROW, resp.has_focus());
    if activated(ui, &resp) {
        act.push(Do::Page(Page::Graphics));
    }
}

/// In place of the start button while the files of the game are missing. Laid out from the bottom up.
fn find_game(ui: &mut Ui, st: &mut LauncherState, act: &mut Vec<Do>) {
    let w = ui.available_width().min(640.0);
    let v = &mut st.play;
    let known = tmf_paths::find_packs(None).filter(|_| !st.shot);
    if v.folder_wrong {
        text(ui, S::FIND_WRONG(), ty::CONTROL, WARN);
        ui.add_space(4.0);
    }
    if let Some(p) = known {
        ui.horizontal(|ui| {
            text(ui, S::FIND_SEEN(), ty::CONTROL, TEXT_DIM);
            let shown = crate::system::mask_user_path(&p, st.shot);
            if link(ui, &shown) {
                act.push(Do::Folder(p));
            }
        });
        ui.add_space(4.0);
    }
    let typed = v.folder.get_or_insert_with(|| st.paths_draft.packs.clone());
    ui.allocate_ui_with_layout(vec2(w, H_REGULAR), Layout::left_to_right(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let room = w - button_width(ui, S::FIND_USE(), BtnSize::Regular) - 10.0;
        let resp = field(ui, typed, "play-folder", S::FIND_HINT(), room.max(120.0), H_REGULAR);
        if resp.changed() {
            v.folder_wrong = false;
        }
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let some = !typed.trim().is_empty();
        if button(ui, S::FIND_USE(), BtnSize::Regular, true, some) || enter && some {
            act.push(Do::Folder(PathBuf::from(typed.trim().trim_matches('"'))));
        }
    });
    ui.add_space(10.0);
    let words = ui.painter().layout(S::FIND_TEXT().into(), font(ty::BODY), TEXT, w);
    let (rect, _) = ui.allocate_exact_size(words.size(), Sense::hover());
    ui.painter().galley(rect.min, words, TEXT);
    ui.add_space(2.0);
    let title = ui.painter().layout(S::FIND_TITLE().into(), semi(ty::TITLE), Color32::WHITE, w);
    let (rect, _) = ui.allocate_exact_size(title.size(), Sense::hover());
    ui.painter().galley(rect.min, title, TEXT);
}

// ---------------------------------------------------------------------------------------- tracks and replays

fn strip(ui: &mut Ui, plan: &Plan, st: &mut LauncherState, news: &[Item], act: &mut Vec<Do>) {
    let rect = Rect::from_min_max(plan.strip.min + vec2(plan.side, 14.0), plan.strip.max - vec2(plan.side, 0.0));
    let (columns, one) = plan.columns();
    let n = st.recent.as_ref().map_or(0, |rc| if st.recent_tab == RecentTab::Driven { rc.driven.len() } else { rc.replays.len() });
    let last = n.saturating_sub(1) / columns;
    st.play.page = st.play.page.min(last);

    let head = Rect::from_min_size(rect.min, vec2(rect.width(), crate::widgets::H_TAB));
    let mut chosen = None;
    ui.scope_builder(UiBuilder::new().id_salt("play-tabs").max_rect(head).layout(Layout::left_to_right(Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = TAB_GAP;
        for (which, name) in [(RecentTab::Driven, S::TAB_DRIVEN()), (RecentTab::Replays, S::TAB_REPLAYS())] {
            if tab(ui, name, st.recent_tab == which) {
                chosen = Some(which);
            }
        }
    });
    let y = head.center().y - 2.0;
    let (left, all) = link_at(ui, pos2(rect.right(), y), S::ALL_TRACKS(), ty::CONTROL, "all-tracks", true);
    if all {
        act.push(Do::Page(Page::Tracks));
    }
    if last > 0 {
        let page = st.play.page;
        for (i, (kind, to)) in [(Icon::Back, page.checked_sub(1)), (Icon::Forward, (page < last).then_some(page + 1))].into_iter().enumerate() {
            let at = Rect::from_center_size(pos2(left - 24.0 - 26.0 * (1 - i) as f32, y), vec2(24.0, 26.0));
            let resp = ui.interact(at, Id::unique(("play-page", i)), if to.is_some() { Sense::click() } else { Sense::hover() });
            let color = if to.is_none() { TEXT_MUTED.gamma_multiply(0.5) } else if resp.hovered() { TEXT } else { TEXT_DIM };
            icon(ui.painter(), kind, at.center(), 6.0, color);
            draw_focus_ring(ui.painter(), at, R_ROW, resp.has_focus());
            if let Some(to) = to
                && activated(ui, &resp)
            {
                st.play.page = to;
            }
        }
    }

    let min = pos2(rect.left(), head.bottom() + 10.0);
    let can = st.child.is_none() && (st.shot || st.client_exists) && st.packs.is_some();
    let (shot, driven) = (st.shot, st.recent_tab == RecentTab::Driven);
    let (thumbs, medals, from) = (&mut st.servers.thumbs, &st.medals, st.play.page * columns);
    if n == 0 {
        let line = match &st.recent {
            None => S::LIB_LOADING(),
            Some(_) if driven => S::NOTHING_DRIVEN(),
            Some(_) => S::NO_REPLAYS(),
        };
        let line = ui.painter().layout(line.into(), font(ty::BODY), TEXT_DIM, rect.width().min(560.0));
        ui.painter().galley(min + vec2(0.0, 10.0), line, TEXT_DIM);
    } else if let Some(rc) = &st.recent {
        for i in 0..columns.min(n - from) {
            let at = Rect::from_min_size(min + vec2(i as f32 * (one + GAP), 0.0), vec2(one, plan.track + TRACK_TEXT));
            let k = from + i;
            let (tile, picture, path) = if driven {
                let d = &rc.driven[k];
                let time = d.best_ms.map(fmt_time).unwrap_or_default();
                (Tile { name: &d.name, sub: time, medal: d.medal, end: None, about: d.name.clone() }, &d.picture, &d.path)
            } else {
                let e = &rc.replays[k];
                let time = e.time_ms.map_or_else(|| "–".into(), fmt_time);
                let about = format!("{}\n{}  ·  {time}", e.map, e.player);
                (Tile { name: &e.map, sub: format!("{time}  {}", e.player), medal: 0, end: Some((S::ACTION_WATCH().into(), ACCENT_LIGHT)), about }, &e.picture, &e.path)
            };
            let tex = picture.as_ref().and_then(|s| thumbs.get(ui, s));
            if track(ui, at, ("play", i), &tile, tex, medals, can && (shot || !path.as_os_str().is_empty())) {
                act.push(Do::Launch(Some(path.clone())));
            }
        }
    }
    if let Some(t) = chosen {
        (st.recent_tab, st.play.page) = (t, 0);
    }
    foot(ui, plan, st, news);
}

/// The keys on the left, what is new on the right.
fn foot(ui: &mut Ui, plan: &Plan, st: &mut LauncherState, news: &[Item]) {
    let y = plan.strip.bottom() - 26.0;
    let pages = SA::KEY_PAGES().replace("{n}", &crate::app::Menu::of(st.edition).len().to_string());
    let mut keys = Vec::new();
    if st.packs.is_some() {
        keys.push((Key::Word(SA::KEY_ENTER()), SA::DO_PLAY()));
    }
    if !plan.small && plan.column.is_none() {
        keys.push((Key::Word(SA::KEY_TAB()), SA::DO_NEXT()));
    }
    keys.push((Key::Word(&pages), SA::DO_PAGES()));
    let end = hints(ui, pos2(plan.strip.left() + plan.side, y), &keys) + 24.0;
    if news.is_empty() {
        return;
    }
    let (left, open) = link_at(ui, pos2(plan.strip.right() - plan.side, y), S::WHATS_NEW(), ty::SMALL, "whats-new", true);
    if open {
        st.play.news_open = true;
    }
    // As much as there is room for: the version, then one or two of the points.
    let version = ui.painter().layout_no_wrap(S::NEW_IN().replace("{version}", crate::news::NEWS_OF), semi(ty::SMALL), TEXT);
    let mut room = left - 8.0 - end - version.size().x;
    if room < 0.0 {
        return;
    }
    let titles = (1..=2.min(news.len())).rev().map(|n| news_box::in_a_row(&news[..n]));
    let mut fitting = titles.map(|t| ui.painter().layout_no_wrap(t, font(ty::SMALL), TEXT_DIM)).filter(|g| g.size().x + 8.0 <= room);
    let mut x = left - 8.0;
    if let Some(g) = fitting.next() {
        x -= g.size().x;
        room -= g.size().x;
        debug_assert!(room >= 0.0);
        ui.painter().galley(pos2(x, y - g.size().y / 2.0), g, TEXT_DIM);
        x -= 8.0;
    }
    ui.painter().galley(pos2(x - version.size().x, y - version.size().y / 2.0), version, TEXT);
}

pub struct Tile<'a> {
    pub name: &'a str,
    pub sub: String,
    /// 0 none, 1 bronze to 4 author.
    pub medal: u8,
    /// At the right end of the second line, if it fits.
    pub end: Option<(String, Color32)>,
    pub about: String,
}

pub fn track_id(id: (&str, usize)) -> Id {
    Id::unique(("track", id))
}

/// One track: its picture, below it the name and the result. A click or Enter starts it.
pub fn track(ui: &mut Ui, rect: Rect, id: (&str, usize), t: &Tile, tex: Option<TextureId>, medals: &Medals, can: bool) -> bool {
    let resp = ui.interact(rect, track_id(id), if can { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, can, t.name));
    let pic = Rect::from_min_max(rect.min, pos2(rect.right(), rect.bottom() - TRACK_TEXT));
    let p = ui.painter();
    if let Some(id) = tex {
        p.add(RectShape::filled(pic, r(R_ROW), Color32::WHITE).with_texture(id, cut(SHAPE, pic.size())));
    } else {
        p.rect_filled(pic, r(R_ROW), SURFACE_ROW);
        icon(p, Icon::Track, pic.center(), (pic.height() * 0.2).min(20.0), TEXT_MUTED);
    }
    if can && (resp.hovered() || resp.has_focus()) {
        p.rect_stroke(pic, r(R_ROW), Stroke::new(3.0, ACCENT_LIGHT), StrokeKind::Outside);
    }
    let name = elided_in(ui, t.name, semi(ty::CONTROL), TEXT, rect.width());
    p.galley(pos2(rect.left(), pic.bottom() + 5.0), name, TEXT);
    let (mut x, y) = (rect.left(), rect.bottom() - 11.0);
    let mut sub = t.sub.clone();
    if t.medal > 0 {
        if medals.paint(ui, t.medal, Rect::from_min_size(pos2(x, y - MEDAL / 2.0), vec2(MEDAL, MEDAL))) {
            x += MEDAL + 7.0;
        } else {
            sub = format!("{}  {sub}", super::library::medal_word(t.medal));
        }
    }
    let end = t.end.as_ref().map(|(s, color)| (p.layout_no_wrap(s.clone(), font(ty::SMALL), *color), *color));
    let mut room = rect.right() - x;
    let whole = p.layout_no_wrap(sub.clone(), font(ty::SMALL), TEXT_DIM).size().x;
    // The word that says what a click does stays; other additions give way to the result.
    if let Some((g, color)) = end.filter(|(g, color)| *color == ACCENT_LIGHT || whole + g.size().x + 10.0 <= room) {
        room -= g.size().x + 10.0;
        p.galley(pos2(rect.right() - g.size().x, y - g.size().y / 2.0), g, color);
    }
    let sub = elided(ui, &sub, ty::SMALL, TEXT_DIM, room.max(20.0));
    p.galley(pos2(x, y - sub.size().y / 2.0), sub, TEXT_DIM);
    let resp = if can { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
    let clicked = can && activated(ui, &resp);
    resp.on_hover_text(&t.about);
    clicked
}

// ---------------------------------------------------------------------------------------- mods and servers

fn column(ui: &mut Ui, rect: Rect, small: bool, st: &LauncherState, act: &mut Vec<Do>) {
    ui.painter().vline(rect.left(), rect.y_range(), Stroke::new(1.0, BORDER));
    let (x, y) = if small { (24.0, 18.0) } else { (32.0, 26.0) };
    let area = Rect::from_min_max(rect.min + vec2(x, y), rect.max - vec2(x, if small { 20.0 } else { 32.0 }));
    // From the bottom: two buttons, then the servers get what the mods leave.
    let labels = [(S::BTN_HOST(), Tab::Host), (S::BTN_JOIN(), Tab::Join)];
    let foot = area.bottom() - 2.0 * H_REGULAR - 8.0;

    let y = mods_list(ui, area, small, st, act) + if small { 24.0 } else { 36.0 };
    servers(ui, Rect::from_min_max(pos2(area.left(), y), pos2(area.right(), foot - 12.0)), small, st, act);
    for (i, (label, tab)) in labels.into_iter().enumerate() {
        let at = Rect::from_min_size(pos2(area.left(), foot + i as f32 * (H_REGULAR + 8.0)), vec2(area.width(), H_REGULAR));
        if button_in(ui, at, label, ("play-server", i)) {
            act.push(Do::Servers(tab));
        }
    }
}

/// Heading with a word that leads on; the y where the rows begin.
fn head(ui: &mut Ui, area: Rect, title: &str, more: Option<(&str, &str)>) -> (f32, bool) {
    let y = area.top() + 14.0;
    ui.painter().text(pos2(area.left(), y), Align2::LEFT_CENTER, title, semi(ty::SECTION), TEXT);
    let clicked = more.is_some_and(|(word, id)| link_at(ui, pos2(area.right(), y), word, ty::CONTROL, id, true).1);
    (area.top() + 40.0, clicked)
}

/// Plugins, then game modes, with their switches or "Install" ([`mods::plugins_first`]); the y of its end.
fn mods_list(ui: &mut Ui, area: Rect, small: bool, st: &LauncherState, act: &mut Vec<Do>) -> f32 {
    let (mut y, all) = head(ui, area, S::MODS(), Some((S::ALL_MODS(), "all-mods")));
    if all {
        act.push(Do::Page(Page::Mods));
    }
    if st.mods.profile.safe_mode() {
        let g = ui.painter().layout(S::OFF_FOR_NOW().into(), font(ty::SMALL), WARN, area.width());
        y += g.size().y + 6.0;
        ui.painter().galley(pos2(area.left(), y - g.size().y - 6.0), g, WARN);
    }
    let list = mods::plugins_first(st);
    let (line, most) = if small { (40.0, 3) } else { (45.0, 5) };
    for e in list.iter().take(most) {
        let rect = Rect::from_min_size(pos2(area.left(), y), vec2(area.width(), line));
        y += line;
        ui.painter().hline(rect.x_range(), rect.top(), Stroke::new(1.0, BORDER));
        let resp = ui.interact(rect, Id::unique(("play-mod", &e.key)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let switches = matches!(e.end, End::Switch(_));
        resp.widget_info(|| match switches {
            true => egui::WidgetInfo::selected(egui::Role::Switch, true, e.on(), &e.name),
            false => egui::WidgetInfo::labeled(egui::Role::Button, true, &e.name),
        });
        let place = Rect::from_center_size(pos2(rect.right() - crate::widgets::TOGGLE.x / 2.0, rect.center().y), crate::widgets::TOGGLE);
        let mut end = rect.right();
        if switches {
            paint_toggle(ui.painter(), place, e.on() && !e.held, resp.hovered(), false);
            end = place.left() - 10.0;
        }
        let mut note = e.note;
        if let End::Install(Ok(offer)) = &e.end {
            let can = st.mods.can_install() && !st.mods.busy();
            let (left, install) = link_at(ui, rect.right_center(), SM::BTN_INSTALL(), ty::CONTROL, ("play-install", &e.key), can);
            if install {
                act.push(Do::Mod(Action::Install(offer.clone())));
            }
            end = left - 10.0;
            if st.mods.job.as_ref() == Some(&e.name) {
                note = Some((S::INSTALLING(), ACCENT_LIGHT));
            }
        }
        let room = (end - rect.left()).max(30.0);
        let color = if e.held { TEXT_DIM } else { TEXT };
        let name = elided(ui, &e.name, if note.is_some() { ty::CONTROL } else { ty::BODY }, color, room);
        let note = note.map(|(s, tint)| (elided(ui, s, ty::MICRO, tint, room), tint));
        let mut top = rect.center().y - (name.size().y + note.as_ref().map_or(0.0, |(g, _)| g.size().y)) / 2.0;
        let h = name.size().y;
        ui.painter().galley(pos2(rect.left(), top), name, color);
        top += h;
        if let Some((g, tint)) = note {
            ui.painter().galley(pos2(rect.left(), top), g, tint);
        }
        draw_focus_ring(ui.painter(), rect.shrink2(vec2(-4.0, 3.0)), R_ROW, resp.has_focus());
        if activated(ui, &resp) {
            act.push(Do::Mod(if switches { mods::switch(&e.key, !e.on()) } else { Action::Open(e.key.clone()) }));
        }
    }
    ui.painter().hline(area.x_range(), y, Stroke::new(1.0, BORDER));
    if list.len() > most {
        let more = S::MORE().replace("{n}", &(list.len() - most).to_string());
        let w = ui.painter().layout_no_wrap(more.clone(), font(ty::SMALL), TEXT).size().x;
        if link_at(ui, pos2(area.left() + w, y + 15.0), &more, ty::SMALL, "more-mods", true).1 {
            act.push(Do::Page(Page::Mods));
        }
        y += 22.0;
    }
    y
}

/// The own one, the last one and the favourites, as many as there is room for.
fn servers(ui: &mut Ui, area: Rect, small: bool, st: &LauncherState, act: &mut Vec<Do>) {
    if area.height() < 70.0 {
        return;
    }
    let s = &st.servers;
    let mut list = Vec::new();
    if s.home.is_some() || !s.chosen.is_empty() {
        let sub = if s.home.is_some() { S::SERVER_RUNS().to_string() } else { format!("{}, {} {}", S::YOUR_SERVER(), s.chosen.len(), S::TRACKS()) };
        list.push((s.form.settings.name.clone(), sub, None));
    }
    list.extend(s.favourites.iter().map(|f| (f.name.clone(), place_of(&f.address), Some(&f.address))));
    if !s.last_joined.is_empty() && !s.favourites.iter().any(|f| favourites::same(&f.address, &s.last_joined)) {
        let at = list.len().min(2);
        list.insert(at, (S::LAST_JOINED().to_string(), place_of(&s.last_joined), Some(&s.last_joined)));
    }
    let (mut y, _) = head(ui, area, S::BOX_SERVERS(), None);
    if list.is_empty() {
        let g = ui.painter().layout(S::NO_SERVERS().into(), font(ty::CONTROL), TEXT_DIM, area.width());
        ui.painter().galley(pos2(area.left(), y), g, TEXT_DIM);
        return;
    }
    let line = if small { 48.0 } else { 54.0 };
    let fits = ((area.bottom() - y) / line).max(1.0) as usize;
    for (i, (name, sub, join)) in list.iter().take(fits).enumerate() {
        let rect = Rect::from_min_size(pos2(area.left(), y), vec2(area.width(), line));
        y += line;
        ui.painter().hline(rect.x_range(), rect.top(), Stroke::new(1.0, BORDER));
        let (label, can) = if join.is_some() { (S::BTN_JOIN_ONE(), st.child.is_none() && st.packs.is_some()) } else { (S::OPEN(), true) };
        let (left, clicked) = link_at(ui, rect.right_center(), label, ty::CONTROL, ("play-join", i), can);
        if clicked {
            act.push(join.map_or(Do::Servers(Tab::Host), |a| Do::Join(a.clone())));
        }
        let room = (left - 12.0 - rect.left()).max(30.0);
        let (name, sub) = (elided(ui, name, ty::CONTROL, TEXT, room), elided(ui, sub, ty::MICRO, TEXT_DIM, room));
        let top = rect.center().y - (name.size().y + sub.size().y) / 2.0;
        ui.painter().galley(pos2(rect.left(), top + name.size().y), sub, TEXT_DIM);
        ui.painter().galley(pos2(rect.left(), top), name, TEXT);
    }
}

/// Host and port of an invitation, without its key.
fn place_of(address: &str) -> String {
    Invite::parse(address).map_or_else(|_| address.to_string(), |i| format!("{}:{}", i.host, i.port))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edition::Edition;

    #[test]
    fn the_row_of_tracks_fills_its_width_under_a_large_picture() {
        for (w, h, with_mods, columns) in [(1240.0, 708.0, false, 5), (1240.0, 708.0, true, 4), (900.0, 548.0, false, 4), (900.0, 548.0, true, 3)] {
            let plan = Plan::of(Rect::from_min_size(pos2(0.0, 72.0), vec2(w, h)), with_mods);
            let (n, one) = plan.columns();
            assert_eq!(n, columns, "{w} {with_mods}");
            assert!((n as f32 * (one + GAP) - GAP - (plan.strip.width() - 2.0 * plan.side)).abs() < 0.01);
            assert!(plan.picture.height() > h * 0.55 && plan.column.is_some() == with_mods);
        }
    }

    fn frame_of(ctx: &egui::Context, st: &mut LauncherState, size: egui::Vec2, events: Vec<egui::Event>) -> Vec<String> {
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)), events, ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| show(ui, st));
        out.textures_delta.clear();
        fn walk(s: &egui::Shape, out: &mut Vec<String>) {
            match s {
                egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut words = Vec::new();
        out.shapes.iter().for_each(|s| walk(&s.shape, &mut words));
        words
    }

    fn half(e: Edition) -> (egui::Context, LauncherState) {
        let mut st = LauncherState::new(true);
        st.packs.get_or_insert_with(|| PathBuf::from("Packs"));
        st.set_edition(e);
        (crate::theme::context(), st)
    }

    #[test]
    fn every_state_draws_in_every_size() {
        for size in [vec2(640.0, 408.0), vec2(900.0, 548.0), vec2(1240.0, 708.0), vec2(2560.0, 1368.0)] {
            for (e, state) in crate::edition::BOTH.into_iter().flat_map(|e| (0..5).map(move |s| (e, s))) {
                let (ctx, mut st) = half(e);
                match state {
                    0 => {}
                    1 => mods::sample(&mut st.mods),
                    2 => st.recent = None,
                    3 => st.packs = None,
                    _ => st.recent = Some(Default::default()),
                }
                for tab in [RecentTab::Driven, RecentTab::Replays] {
                    st.recent_tab = tab;
                    st.play.news_open = tab == RecentTab::Replays;
                    (0..3).for_each(|_| _ = frame_of(&ctx, &mut st, size, Vec::new()));
                }
            }
        }
    }

    #[test]
    fn the_original_shows_nothing_of_mods() {
        let (ctx, mut st) = half(Edition::Original);
        mods::sample(&mut st.mods);
        st.settings.addons.set("kart", true);
        (0..2).for_each(|_| _ = frame_of(&ctx, &mut st, vec2(1300.0, 800.0), Vec::new()));
        let words = frame_of(&ctx, &mut st, vec2(1300.0, 800.0), Vec::new());
        assert!(words.iter().any(|w| w == S::BTN_PLAY()) && words.iter().any(|w| w == S::ALL_TRACKS()));
        assert!(!words.iter().any(|w| w.to_lowercase().contains("mod") || w == "Kart Items"), "{words:?}");
    }

    #[test]
    fn without_the_game_its_folder_is_asked_for() {
        let (ctx, mut st) = half(Edition::Original);
        st.packs = None;
        frame_of(&ctx, &mut st, vec2(900.0, 548.0), Vec::new());
        let words = frame_of(&ctx, &mut st, vec2(900.0, 548.0), Vec::new());
        assert!(words.iter().any(|w| w == S::FIND_USE()) && !words.iter().any(|w| w == S::BTN_PLAY()));
        let dir = std::env::temp_dir().join(format!("tmf-launcher-folder-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Packs")).unwrap();
        assert_eq!(packs_in(&dir), None);
        std::fs::write(dir.join("Packs").join("packlist.dat"), b"").unwrap();
        for given in [dir.clone(), dir.join("Packs")] {
            assert_eq!(packs_in(&given).map(|p| tmf_paths::is_packs_dir(&p)), Some(true), "the folder of the game or the one inside");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn enter_belongs_to_the_start_button_until_something_else_is_chosen() {
        let (ctx, mut st) = half(Edition::Original);
        (0..2).for_each(|_| _ = frame_of(&ctx, &mut st, vec2(1240.0, 708.0), Vec::new()));
        assert_eq!(ctx.memory(|m| m.focused()), Some(start_id()));
        let tab = egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        frame_of(&ctx, &mut st, vec2(1240.0, 708.0), vec![tab]);
        frame_of(&ctx, &mut st, vec2(1240.0, 708.0), Vec::new());
        assert!(ctx.memory(|m| m.focused()).is_some_and(|f| f != start_id()));
    }

    #[test]
    fn a_switch_turns_its_mod_and_a_foreign_one_shows_its_rights_first() {
        let (ctx, mut st) = half(Edition::Mods);
        st.settings.addons.set("kart", true);
        st.settings.addons.set("kart", false);
        mods::sample(&mut st.mods);
        // So few that the one without rights so far is among those shown.
        st.mods.packages.retain(|p| ["random", "splits"].contains(&p.folder.as_str()));
        let size = vec2(1300.0, 800.0);
        let click = |st: &mut LauncherState, key: mods::ModKey| {
            (0..2).for_each(|_| _ = frame_of(&ctx, st, size, Vec::new()));
            let pos = ctx.read_response(Id::unique(("play-mod", &key))).expect("shown").rect.center();
            let press = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            for e in [egui::Event::PointerMoved(pos), press(true), press(false)] {
                frame_of(&ctx, st, size, vec![e]);
            }
        };
        click(&mut st, mods::ModKey::Addon("kart"));
        assert!(st.settings.addons.has("kart") && st.page == Page::Play);
        click(&mut st, mods::ModKey::Mod("random".into()));
        assert_eq!(st.mods.confirm, Some(crate::mods::Confirm::Enable("random".into())));
    }

    #[test]
    fn a_plugin_of_the_hub_has_install_and_opens_its_details() {
        let (ctx, mut st) = half(Edition::Mods);
        mods::sample(&mut st.mods);
        st.mods.packages.clear();
        let size = vec2(1300.0, 800.0);
        (0..2).for_each(|_| _ = frame_of(&ctx, &mut st, size, Vec::new()));
        let words = frame_of(&ctx, &mut st, size, Vec::new());
        // "Input View", the splits and the map; that of another index is only on the page of the mods.
        assert_eq!(words.iter().filter(|w| *w == SM::BTN_INSTALL()).count(), 3, "{words:?}");
        let at = |name: &str| words.iter().rposition(|w| w == name).unwrap_or_else(|| panic!("{name}: {words:?}"));
        assert!(at("Track Map") < at("Portals") && !words.iter().any(|w| w == "Wet Road" || w == "Collisions" || w == "First Person"));
        let pos = ctx.read_response(Id::unique(("play-mod", &mods::ModKey::Mod("map".into())))).expect("shown").rect.left_center() + vec2(20.0, 0.0);
        let press = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        for e in [egui::Event::PointerMoved(pos), press(true), press(false)] {
            frame_of(&ctx, &mut st, size, vec![e]);
        }
        assert_eq!((st.page, &st.mods_view.open), (Page::Mods, &Some(mods::ModKey::Mod("map".into()))));
    }
}
