//! Play page: the start button, what is missing, the mods as symbols, tracks with their pictures, servers, replays and
//! the news.

use std::path::PathBuf;

use egui::epaint::RectShape;
use egui::{Align, Align2, Color32, CornerRadius, Id, Layout, Rect, Sense, Stroke, StrokeKind, TextureId, Ui, UiBuilder, pos2, vec2};

use super::mods::{self, Action, End, Entry, paint_face};
use super::news_box::{self, Carousel, Go, cut};
use tmf_mp::favourites;
use tmf_mp::invite::Invite;

use crate::app::{LauncherState, Page, RecentTab, SCROLL_GUTTER, fmt_time};
use crate::branding::APP_NAME;
use crate::servers::Tab;
use crate::strings::{app as SA, mods as SM, play as S};
use crate::theme::{
    ACCENT, ACCENT_LIGHT, BAD, BORDER, CARD_GAP, GOOD, H_LARGE, H_SMALL, R_CARD, R_ROW, SURFACE_CARD, SURFACE_HOVER, SURFACE_ROW, TEXT,
    TEXT_DIM, TEXT_MUTED, WARN, ty,
};
use crate::thumbs::Thumbs;
use crate::widgets::{
    self, BtnSize, Icon, activated, alpha, banner, button, button_width, card, draw_focus_ring, elided, font, icon, play_button, r, tab, text,
};

const GAP: f32 = 10.0;
/// Narrowest track, height below its picture, and the picture's shape (as `thumbs.rs` cuts it).
const TRACK_W: f32 = 176.0;
const TRACK_TEXT: f32 = 46.0;
const SHAPE: f32 = 1.5;
/// More than one row of tracks only where this much is left for the boxes below.
const BOXES: f32 = 330.0;
const LEAST_BOXES: f32 = 236.0;
const SYMBOL: f32 = 32.0;

#[derive(Default)]
pub struct PlayView {
    /// Of the list of tracks.
    page: usize,
    carousel: Carousel,
}

enum Do {
    Page(Page),
    Servers(Tab),
    Launch(Option<PathBuf>),
    Join(String),
    Mod(Action),
    News(Go),
}

pub fn show(ui: &mut Ui, st: &mut LauncherState) {
    let mut act = Vec::new();
    let running = st.child.is_some();
    st.mods.tick(running);
    st.mods.load_icons(ui.ctx());
    st.servers.thumbs.begin(ui.ctx());
    st.servers.look_at_favourites();

    let body = ui.available_rect_before_wrap();
    let outer = Rect::from_min_max(body.min, body.max + vec2(SCROLL_GUTTER, 0.0));
    ui.scope_builder(UiBuilder::new().max_rect(outer), |ui| {
        let mut scroll = egui::ScrollArea::vertical().id_salt("play").auto_shrink([false, false]);
        if let Some(y) = st.shot_scroll {
            scroll = scroll.vertical_scroll_offset(y);
        }
        scroll.show(ui, |ui| {
            ui.set_width(body.width());
            let top = ui.cursor().top();
            hero(ui, st, &mut act);
            trouble(ui, st, &mut act);
            if let Some((ok, msg)) = &st.launch_status {
                banner(ui, if *ok { GOOD } else { BAD }, if *ok { TEXT } else { WARN }, msg);
            }
            ui.spacing_mut().item_spacing.y = 0.0;
            mods_line(ui, st, &mut act);
            let left = |ui: &Ui| body.height() - (ui.cursor().top() - top);
            let room = left(ui);
            tracks(ui, st, room, &mut act);
            let room = left(ui) - 2.0;
            boxes(ui, st, room.max(LEAST_BOXES), &mut act);
        });
    });
    let mut asked = Vec::new();
    super::mod_details::confirm(ui, &st.mods, &mut asked);
    act.extend(asked.into_iter().map(Do::Mod));
    for a in act {
        carry_out(st, a);
    }
}

fn carry_out(st: &mut LauncherState, a: Do) {
    match a {
        Do::Page(p) => st.page = p,
        Do::Servers(t) => {
            st.servers.tab = t;
            st.page = Page::Servers;
        }
        Do::Launch(file) => st.launch(file.as_deref()),
        Do::Join(address) => {
            st.join_server(&address, "");
            // What stands in the way is said there.
            if st.child.is_none() {
                st.servers.tab = Tab::Join;
                st.page = Page::Servers;
            }
        }
        Do::Mod(a) => {
            if let Action::Open(key) = a {
                st.page = Page::Mods;
                st.mods_view.jump(key);
            } else {
                mods::apply(st, a);
            }
        }
        Do::News(Go::Mod(key)) => {
            st.page = Page::Mods;
            st.mods_view.jump(key);
        }
        Do::News(Go::Notes) => {
            let url = format!("https://github.com/cheatoskar/OpenTMF/releases/tag/v{}", crate::news::NEWS_OF);
            if let Err(e) = crate::update::open_release_page(&url) {
                st.launch_status = Some((false, e));
            }
        }
    }
}

fn hero(ui: &mut Ui, st: &LauncherState, act: &mut Vec<Do>) {
    card(ui, |ui, hero_w| {
        let g = &st.settings.graphics;
        let mode = if g.fullscreen { S::SUMMARY_FULLSCREEN() } else { S::SUMMARY_WINDOWED() };
        let fps = if g.vsync {
            S::SUMMARY_VSYNC().to_string()
        } else if g.fps_limit == 0 {
            S::SUMMARY_UNLIMITED().to_string()
        } else {
            format!("{} FPS", g.fps_limit)
        };
        let preset = crate::presets::detect(g).label();
        let summary = format!("{}×{} · {} · {} · {}", g.resolution[0], g.resolution[1], mode, preset, fps);
        let running = st.child.is_some();
        let title_block = |ui: &mut Ui, w: f32| {
            ui.allocate_ui_with_layout(vec2(w, 66.0), Layout::top_down(Align::LEFT), |ui| {
                ui.set_width(w);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(egui::RichText::new(APP_NAME).font(font(ty::HERO)).color(Color32::WHITE).strong());
                text(ui, SA::TAGLINE(), ty::CONTROL, TEXT_DIM);
                text(ui, &summary, ty::SMALL, ACCENT_LIGHT);
            });
        };
        let mut actions = |ui: &mut Ui| {
            if play_button(ui, if running { S::BTN_RUNNING() } else { S::BTN_PLAY() }, !running) {
                act.push(Do::Launch(None));
            }
            ui.add_space(8.0);
            if button(ui, S::BTN_GRAPHICS(), BtnSize::Large, false, true) {
                act.push(Do::Page(Page::Graphics));
            }
        };
        if hero_w >= 720.0 {
            ui.allocate_ui_with_layout(vec2(hero_w, 66.0), Layout::left_to_right(Align::Center), |ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(62.0, 62.0), Sense::hover());
                widgets::logo(ui.painter(), rect);
                ui.add_space(12.0);
                title_block(ui, (hero_w - 62.0 - 12.0 - 420.0).max(160.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| actions(ui));
            });
        } else {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
                widgets::logo(ui.painter(), rect);
                ui.add_space(10.0);
                title_block(ui, (hero_w - 74.0).max(160.0));
            });
            ui.add_space(10.0);
            ui.allocate_ui_with_layout(vec2(hero_w, H_LARGE), Layout::right_to_left(Align::Center), |ui| actions(ui));
        }
    });
}

/// What the game needs: name, whether it is there, where it is or what to do about it.
pub fn needs(st: &LauncherState) -> [(&'static str, bool, String); 3] {
    let place = |p: Option<&std::path::Path>, hint: &str| p.map_or_else(|| hint.to_string(), |p| st.shown_path(p));
    let exe = LauncherState::client_path();
    let client = if st.client_exists {
        st.shown_path(&exe)
    } else {
        let dir = exe.parent().map_or_else(|| ".".into(), |d| st.shown_path(d));
        format!("{}. {} {dir}", S::CLIENT_MISSING_TITLE(), S::CLIENT_ABSENT_DIR_PREFIX())
    };
    [
        (S::STATUS_PACKS(), st.packs.is_some(), place(st.packs.as_deref(), S::PACKS_MISSING_HINT())),
        (S::STATUS_PHYSICS(), st.shim.is_ok(), place(st.shim.found_dir.as_deref().filter(|_| st.shim.is_ok()), S::PHYSICS_MISSING_HINT())),
        (S::STATUS_BUILD(), st.client_exists, client),
    ]
}

/// A line for everything that keeps the game from starting; the rest is a dot in the footer.
fn trouble(ui: &mut Ui, st: &LauncherState, act: &mut Vec<Do>) {
    for (i, (name, ok, hint)) in needs(st).into_iter().enumerate() {
        if ok {
            continue;
        }
        super::mod_details::panel(ui, WARN, |ui| {
            let w = (ui.available_width() - button_width(ui, S::BTN_PATHS(), BtnSize::Small) - 12.0).max(120.0);
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(vec2(w, H_SMALL), Layout::top_down(Align::LEFT), |ui| {
                    ui.set_width(w);
                    text(ui, format!("{name}: {}", S::MISSING()), ty::BODY, TEXT);
                    text(ui, hint, ty::SMALL, TEXT_DIM);
                });
                // The game program has no path to set.
                if i < 2 && button(ui, S::BTN_PATHS(), BtnSize::Small, false, true) {
                    act.push(Do::Page(Page::Paths));
                }
            });
        });
        ui.add_space(CARD_GAP - 8.0);
    }
}

/// All mods as symbols that switch, in the three groups of the Mods page.
fn mods_line(ui: &mut Ui, st: &LauncherState, act: &mut Vec<Do>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::hover());
    ui.add_space(CARD_GAP);
    ui.painter().rect(rect, r(R_CARD), SURFACE_CARD, Stroke::new(1.0, BORDER), StrokeKind::Inside);
    let y = rect.center().y;
    let end = link(ui, pos2(rect.right() - 16.0, y), S::ALL_MODS(), "all-mods", || act.push(Do::Page(Page::Mods))) - 16.0;
    let held = st.mods.profile.safe_mode();
    let groups = mods::installed(st);
    let word = |ui: &Ui, x: f32, s: &str, size: f32, color: Color32| ui.painter().text(pos2(x, y), Align2::LEFT_CENTER, s, font(size), color).right();
    let mut x = rect.left() + 16.0;
    for (i, name) in [SM::SEC_OWN(), SM::SEC_HORIZON(), SM::SEC_EXTERNAL()].into_iter().enumerate() {
        let list = &groups[i];
        if i == 2 && list.is_empty() {
            break;
        }
        if i > 0 {
            ui.painter().vline(x + 6.0, y - 13.0..=y + 13.0, Stroke::new(1.0, BORDER));
            x += 22.0;
        }
        x = word(ui, x, name, ty::CONTROL, TEXT) + 8.0;
        let note = [(SM::PREVIEW(), ACCENT_LIGHT), (SM::ALL_OFF(), WARN), (SM::ALL_OFF(), WARN)][i];
        if i == 0 || held {
            x = word(ui, x, note.0, ty::SMALL, note.1) + 8.0;
        }
        if list.is_empty() {
            x = word(ui, x, S::NO_MODS(), ty::CONTROL, TEXT_DIM) + 8.0;
        }
        // Later groups keep room for their name and one symbol.
        let later = groups[i + 1..].iter().filter(|g| !g.is_empty()).count() as f32 * 130.0;
        for (k, e) in list.iter().enumerate() {
            if x + SYMBOL + 30.0 > end - later {
                x = word(ui, x, &format!("+{}", list.len() - k), ty::CONTROL, TEXT_DIM) + 8.0;
                break;
            }
            symbol(ui, Rect::from_min_size(pos2(x, y - SYMBOL / 2.0), vec2(SYMBOL, SYMBOL)), e, act);
            x += SYMBOL + 7.0;
        }
    }
}

fn symbol(ui: &mut Ui, rect: Rect, e: &Entry, act: &mut Vec<Do>) {
    let on = e.on();
    let resp = ui.interact(rect, Id::unique(("play-mod", &e.key)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, true, on, &e.name));
    let dim = match (on && !e.held, resp.hovered()) {
        (true, _) => 1.0,
        (false, true) => 0.6,
        (false, false) => 0.4,
    };
    paint_face(ui, rect, &e.face, &e.name, dim);
    if on && !e.held {
        ui.painter().rect_stroke(rect.expand(1.0), r(8), Stroke::new(2.0, GOOD), StrokeKind::Outside);
    }
    if let Some((_, tint)) = e.note {
        // A sign and no dot, which would read as "on".
        let at = rect.right_top() + vec2(-2.0, 2.0);
        ui.painter().circle(at, 7.5, crate::theme::BG_BOTTOM, Stroke::new(1.0, tint));
        if tint == ACCENT_LIGHT {
            let stem = Stroke::new(1.5, tint);
            ui.painter().line_segment([at + vec2(0.0, 3.5), at - vec2(0.0, 3.5)], stem);
            ui.painter().line_segment([at + vec2(-3.0, -0.5), at - vec2(0.0, 3.5)], stem);
            ui.painter().line_segment([at + vec2(3.0, -0.5), at - vec2(0.0, 3.5)], stem);
        } else {
            ui.painter().text(at, Align2::CENTER_CENTER, "!", font(ty::SMALL), tint);
        }
    }
    draw_focus_ring(ui.painter(), rect, 7, resp.has_focus());
    if activated(ui, &resp) {
        act.push(Do::Mod(if matches!(e.end, End::Switch(_)) { mods::switch(&e.key, !on) } else { Action::Open(e.key.clone()) }));
    }
    let state = match (&e.end, on) {
        (End::Switch(_), true) => S::CLICK_OFF(),
        (End::Switch(_), false) => S::CLICK_ON(),
        _ => S::CLICK_DETAILS(),
    };
    let held = e.held.then(SM::ALL_OFF_HINT);
    resp.on_hover_text([Some(e.name.as_str()), e.note.map(|n| n.0), Some(state), held].into_iter().flatten().collect::<Vec<_>>().join("\n"));
}

/// A word that leads to another page, ending at `right`; its left end.
fn link(ui: &mut Ui, right: egui::Pos2, label: &str, id: &str, go: impl FnOnce()) -> f32 {
    let word = ui.painter().layout_no_wrap(label.to_string(), font(ty::CONTROL), ACCENT_LIGHT);
    let rect = Rect::from_min_size(pos2(right.x - word.size().x, right.y - word.size().y / 2.0), word.size());
    let resp = ui.interact(rect.expand(5.0), Id::unique(("play-link", id)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    ui.painter().galley(rect.min, word, ACCENT_LIGHT);
    if resp.hovered() {
        ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, ACCENT_LIGHT));
    }
    draw_focus_ring(ui.painter(), rect.expand(3.0), 4, resp.has_focus());
    if activated(ui, &resp) {
        go();
    }
    rect.left()
}

// ---------------------------------------------------------------------------------------- tracks

/// Columns and rows of the tracks in `w` × `room`, and the size of one.
fn layout(w: f32, room: f32) -> (usize, usize, egui::Vec2) {
    let columns = (((w + GAP) / (TRACK_W + GAP)) as usize).clamp(3, 10);
    let one = (w - GAP * (columns - 1) as f32) / columns as f32;
    let size = vec2(one, (one / SHAPE).round() + TRACK_TEXT);
    let rows = ((room - widgets::H_TAB - 8.0 - BOXES) / (size.y + GAP)) as usize;
    (columns, rows.clamp(1, 3), size)
}

fn tracks(ui: &mut Ui, st: &mut LauncherState, room: f32, act: &mut Vec<Do>) {
    let w = ui.available_width();
    let (columns, rows, size) = layout(w, room);
    let driven = st.recent_tab == RecentTab::Driven;
    let list: Vec<_> = match &st.recent {
        None => Vec::new(),
        Some(rc) if driven => rc.driven.iter().map(|d| (&d.name, &d.path, &d.picture, d.best_ms.map(fmt_time).unwrap_or_default(), d.medal, d.name.clone())).collect(),
        Some(rc) => {
            let time = |t: Option<u32>| t.map_or_else(String::new, |t| format!("{} {}", S::AUTHOR_TIME(), fmt_time(t)));
            rc.maps.iter().map(|m| (&m.name, &m.path, &m.picture, time(m.author_ms), 0, format!("{}  ·  {}  ·  {}", m.name, m.env, m.author))).collect()
        }
    };
    let shown = columns * rows;
    let last = list.len().saturating_sub(1) / shown;
    let v = &mut st.play;
    v.page = v.page.min(last);

    let (head, _) = ui.allocate_exact_size(vec2(w, widgets::H_TAB), Sense::hover());
    let mut chosen = None;
    ui.scope_builder(UiBuilder::new().id_salt("play-tabs").max_rect(head).layout(Layout::left_to_right(Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (which, name) in [(RecentTab::Driven, S::TAB_DRIVEN()), (RecentTab::Maps, S::TAB_MAPS())] {
            if tab(ui, name, st.recent_tab == which) {
                chosen = Some(which);
            }
        }
    });
    if last > 0 {
        for (i, (kind, to)) in [(Icon::Back, v.page.checked_sub(1)), (Icon::Forward, (v.page < last).then_some(v.page + 1))].into_iter().enumerate() {
            let at = Rect::from_center_size(pos2(head.right() - 14.0 - 32.0 * (1 - i) as f32, head.center().y), vec2(28.0, 28.0));
            let resp = ui.interact(at, Id::unique(("play-page", i)), if to.is_some() { Sense::click() } else { Sense::hover() });
            let color = if to.is_none() { TEXT_MUTED.gamma_multiply(0.5) } else if resp.hovered() { TEXT } else { TEXT_DIM };
            icon(ui.painter(), kind, at.center(), 7.0, color);
            draw_focus_ring(ui.painter(), at, 6, resp.has_focus());
            if let Some(to) = to
                && activated(ui, &resp)
            {
                v.page = to;
            }
        }
    }

    ui.add_space(8.0);
    let place = |min: egui::Pos2, i: usize| {
        Rect::from_min_size(min + vec2((i % columns) as f32 * (size.x + GAP), (i / columns) as f32 * (size.y + GAP)), size)
    };
    if list.is_empty() {
        let (area, _) = ui.allocate_exact_size(vec2(w, size.y), Sense::hover());
        for i in 0..columns {
            let at = place(area.min, i);
            ui.painter().rect(at, r(R_ROW), alpha(SURFACE_CARD, 90), Stroke::new(1.0, BORDER), StrokeKind::Inside);
            icon(ui.painter(), Icon::Track, at.center(), 15.0, TEXT_MUTED.gamma_multiply(0.6));
        }
        let line = match &st.recent {
            None => S::LIB_LOADING(),
            Some(rc) if driven && !rc.maps.is_empty() => S::NOTHING_DRIVEN(),
            Some(rc) if rc.replays.is_empty() && !driven => S::LIB_EMPTY(),
            Some(_) => S::NOTHING_DRIVEN(),
        };
        let line = elided(ui, line, ty::CONTROL, TEXT, w - 60.0);
        let at = Rect::from_center_size(area.center(), line.size() + vec2(36.0, 22.0));
        ui.painter().rect(at, r(R_ROW), crate::theme::BG_BOTTOM, Stroke::new(1.0, BORDER), StrokeKind::Inside);
        ui.painter().galley(at.min + vec2(18.0, 11.0), line, TEXT);
    } else {
        let part = &list[v.page * shown..(v.page * shown + shown).min(list.len())];
        let lines = if last > 0 { rows } else { part.len().div_ceil(columns) };
        let (area, _) = ui.allocate_exact_size(vec2(w, lines as f32 * (size.y + GAP) - GAP), Sense::hover());
        let can = st.child.is_none() && (st.shot || st.client_exists);
        for (i, (name, path, source, sub, medal, about)) in part.iter().enumerate() {
            let tex = source.as_ref().and_then(|s| st.servers.thumbs.get(ui, s));
            if track(ui, place(area.min, i), i, (name, sub, *medal, about), tex, can && (st.shot || !path.as_os_str().is_empty())) {
                act.push(Do::Launch(Some(path.to_path_buf())));
            }
        }
    }
    ui.add_space(CARD_GAP);
    if let Some(t) = chosen {
        (st.recent_tab, st.play.page) = (t, 0);
    }
}

/// One track; a click starts it.
fn track(ui: &mut Ui, rect: Rect, i: usize, (name, sub, medal, about): (&str, &str, u8, &str), tex: Option<TextureId>, can: bool) -> bool {
    let resp = ui.interact(rect, Id::unique(("play-track", i)), if can { Sense::click() } else { Sense::hover() });
    let hot = can && resp.hovered();
    let pic = Rect::from_min_max(rect.min, pos2(rect.right(), rect.bottom() - TRACK_TEXT));
    let p = ui.painter();
    p.rect_filled(rect, r(R_ROW), SURFACE_ROW);
    if hot {
        p.rect_filled(rect, r(R_ROW), SURFACE_HOVER);
    }
    paint_track(ui, pic, CornerRadius { nw: R_ROW, ne: R_ROW, sw: 0, se: 0 }, tex);
    p.rect_stroke(rect, r(R_ROW), Stroke::new(1.0, if hot { ACCENT_LIGHT } else { BORDER }), StrokeKind::Inside);
    if hot {
        p.circle_filled(pic.center(), 19.0, ACCENT);
        icon(p, Icon::Play, pic.center(), 8.0, Color32::WHITE);
    }
    draw_focus_ring(p, rect, R_ROW, resp.has_focus());
    let title = elided(ui, name, ty::CONTROL, TEXT, rect.width() - 20.0);
    p.galley(pos2(rect.left() + 10.0, pic.bottom() + 5.0), title, TEXT);
    let (mut x, y) = (rect.left() + 10.0, rect.bottom() - 13.0);
    if let Some(c) = medal_color(medal) {
        p.circle_filled(pos2(x + 5.0, y), 5.0, c);
        x += 16.0;
    }
    p.text(pos2(x, y), Align2::LEFT_CENTER, sub, font(ty::SMALL), TEXT_DIM);
    let resp = if can { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
    let clicked = can && activated(ui, &resp);
    resp.on_hover_text(about);
    clicked
}

/// Bronze, silver, gold, author.
fn medal_color(medal: u8) -> Option<Color32> {
    let [r, g, b] = [[196, 118, 62], [190, 198, 210], [240, 180, 41], [52, 199, 105]].get(usize::from(medal).checked_sub(1)?).copied()?;
    Some(Color32::from_rgb(r, g, b))
}

fn paint_track(ui: &Ui, rect: Rect, corners: CornerRadius, tex: Option<TextureId>) {
    let p = ui.painter();
    if let Some(id) = tex {
        p.add(RectShape::filled(rect, corners, Color32::WHITE).with_texture(id, cut(SHAPE, rect.size())));
    } else {
        p.rect_filled(rect, corners, alpha(ACCENT, 34));
        icon(p, Icon::Track, rect.center(), (rect.height() * 0.24).min(20.0), alpha(ACCENT_LIGHT, 130));
    }
}

// ---------------------------------------------------------------------------------------- boxes

fn boxes(ui: &mut Ui, st: &mut LauncherState, h: f32, act: &mut Vec<Do>) {
    let w = ui.available_width();
    let news = news_box::items(env!("CARGO_PKG_VERSION"), &st.mods, crate::mods::hub::now_secs());
    st.mods.load_offer_pictures(ui.ctx(), st.play.carousel.shown_mod(&news));
    // Three side by side; in a narrow window the news go below.
    let beside = !news.is_empty() && w >= 860.0;
    let n = if beside { 3.0 } else { 2.0 };
    let one = (w - CARD_GAP * (n - 1.0)) / n;
    let (area, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let place = |i: f32| Rect::from_min_size(area.min + vec2(i * (one + CARD_GAP), 0.0), vec2(one, h));
    // Before anything is drawn: a scope puts the cursor back to its own end.
    let at = if beside || news.is_empty() {
        place(2.0)
    } else {
        ui.add_space(CARD_GAP);
        ui.allocate_exact_size(vec2(w, 200.0), Sense::hover()).0
    };
    servers(ui, place(0.0), st, act);
    replays(ui, place(1.0), st, act);
    if news.is_empty() {
        return;
    }
    let animate = !st.shot && crate::system::animations_on();
    act.extend(st.play.carousel.show(ui, at, &news, &st.mods, animate).map(Do::News));
}

/// Frame and heading of a box; what is left inside.
fn frame(ui: &Ui, rect: Rect, title: &str) -> Rect {
    ui.painter().rect(rect, r(R_CARD), SURFACE_CARD, Stroke::new(1.0, BORDER), StrokeKind::Inside);
    ui.painter().text(rect.min + vec2(16.0, 21.0), Align2::LEFT_CENTER, title, font(ty::CONTROL), ACCENT_LIGHT);
    Rect::from_min_max(rect.min + vec2(16.0, 38.0), rect.max - vec2(16.0, 12.0))
}

fn servers(ui: &mut Ui, rect: Rect, st: &LauncherState, act: &mut Vec<Do>) {
    let s = &st.servers;
    let inside = frame(ui, rect, S::BOX_SERVERS());
    let mut to = None;
    // The own one, the last one and the favourites.
    let mut list = Vec::new();
    if s.home.is_some() || !s.chosen.is_empty() {
        let sub = if s.home.is_some() { S::SERVER_RUNS().to_string() } else { format!("{} · {} {}", S::YOUR_SERVER(), s.chosen.len(), S::TRACKS()) };
        list.push((s.form.settings.name.clone(), sub, None));
    }
    if !s.last_joined.is_empty() && !s.favourites.iter().any(|f| favourites::same(&f.address, &s.last_joined)) {
        list.push((S::LAST_JOINED().to_string(), place_of(&s.last_joined), Some(&s.last_joined)));
    }
    list.extend(s.favourites.iter().map(|f| (f.name.clone(), place_of(&f.address), Some(&f.address))));
    if !list.is_empty() {
        let tab = if s.home.is_some() { Tab::Host } else { Tab::Join };
        link(ui, pos2(rect.right() - 16.0, rect.top() + 21.0), S::OPEN(), "servers", || to = Some(tab));
    }
    let labels = [(S::BTN_HOST(), Tab::Host), (S::BTN_JOIN(), Tab::Join)];
    let widths = labels.map(|(l, _)| button_width(ui, l, BtnSize::Small));
    let lines = if widths[0] + widths[1] + 8.0 <= inside.width() { 1.0 } else { 2.0 };
    let foot = lines * H_SMALL + (lines - 1.0) * 8.0;
    let (above, below) = inside.split_top_bottom_at_y(inside.bottom() - foot);
    ui.scope_builder(UiBuilder::new().id_salt("play-servers-foot").max_rect(below).layout(Layout::left_to_right(Align::Min).with_main_wrap(true)), |ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for (label, tab) in labels {
            if button(ui, label, BtnSize::Small, false, true) {
                to = Some(tab);
            }
        }
    });
    let above = Rect::from_min_max(above.min, above.max - vec2(0.0, 8.0));
    ui.scope_builder(UiBuilder::new().id_salt("play-servers").max_rect(above), |ui| {
        if list.is_empty() {
            let at = Rect::from_min_size(ui.cursor().min, vec2(44.0, 44.0));
            if above.height() > 110.0 {
                ui.allocate_exact_size(vec2(44.0, 54.0), Sense::hover());
                ui.painter().rect_filled(at, r(R_ROW), alpha(ACCENT, 50));
                icon(ui.painter(), Icon::Servers, at.center(), 11.0, ACCENT_LIGHT);
            }
            text(ui, S::NO_SERVERS(), ty::CONTROL, TEXT);
            return;
        }
        rows(ui, "play-favourites", list.len(), |ui, line, i| {
            let (name, sub, join) = &list[i];
            let (label, can) = if join.is_some() { (S::BTN_JOIN_ONE(), st.child.is_none()) } else { (S::OPEN(), true) };
            if entry(ui, line, line.left(), (name, sub), label, can) {
                act.push(join.map_or(Do::Servers(Tab::Host), |a| Do::Join(a.clone())));
            }
        });
    });
    act.extend(to.map(Do::Servers));
}

/// Host and port of an invitation, without its key.
fn place_of(address: &str) -> String {
    Invite::parse(address).map_or_else(|_| address.to_string(), |i| format!("{}:{}", i.host, i.port))
}

fn replays(ui: &mut Ui, rect: Rect, st: &mut LauncherState, act: &mut Vec<Do>) {
    let inside = frame(ui, rect, S::BOX_REPLAYS());
    let can = st.child.is_none() && (st.shot || st.client_exists);
    let (shot, thumbs): (bool, &mut Thumbs) = (st.shot, &mut st.servers.thumbs);
    ui.scope_builder(UiBuilder::new().id_salt("play-replays").max_rect(inside), |ui| {
        let list = match &st.recent {
            None => {
                text(ui, S::LIB_LOADING(), ty::CONTROL, TEXT_DIM);
                return;
            }
            Some(rc) if rc.replays.is_empty() => {
                text(ui, S::NO_REPLAYS(), ty::CONTROL, TEXT_DIM);
                return;
            }
            Some(rc) => &rc.replays,
        };
        rows(ui, "play-replays", list.len(), |ui, line, i| {
            let e = &list[i];
            let mut x = line.left();
            if line.width() > 220.0 {
                let pic = Rect::from_min_size(pos2(x, line.center().y - 16.0), vec2(48.0, 32.0));
                let tex = e.picture.as_ref().and_then(|s| thumbs.get(ui, s));
                paint_track(ui, pic, r(5), tex);
                x = pic.right() + 10.0;
            }
            let sub = format!("{} · {}", e.time_ms.map_or_else(|| "–".into(), fmt_time), e.player);
            if entry(ui, line, x, (&e.map, &sub), S::ACTION_WATCH(), can && (shot || !e.path.as_os_str().is_empty())) {
                act.push(Do::Launch(Some(e.path.clone())));
            }
        });
    });
}

const LINE: f32 = 46.0;

/// A list that scrolls; draws only what is in sight.
fn rows(ui: &mut Ui, id: &str, n: usize, mut draw: impl FnMut(&mut Ui, Rect, usize)) {
    egui::ScrollArea::vertical().id_salt(id).auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let w = ui.available_width() - 8.0;
        for i in 0..n {
            let (line, _) = ui.allocate_exact_size(vec2(w, LINE), Sense::hover());
            if !ui.is_rect_visible(line) {
                continue;
            }
            if i > 0 {
                ui.painter().hline(line.x_range(), line.top(), Stroke::new(1.0, BORDER));
            }
            ui.push_id(i, |ui| draw(ui, line, i));
        }
    });
}

/// Two lines of text from `x` and a button at the right end.
fn entry(ui: &mut Ui, line: Rect, x: f32, (title, sub): (&str, &str), label: &str, can: bool) -> bool {
    let w = button_width(ui, label, BtnSize::Small);
    let at = Rect::from_min_size(pos2(line.right() - w, line.center().y - H_SMALL / 2.0), vec2(w, H_SMALL));
    let room = (at.left() - 10.0 - x).max(20.0);
    let title = elided(ui, title, ty::CONTROL, TEXT, room);
    let sub = elided(ui, sub, ty::SMALL, TEXT_DIM, room);
    ui.painter().galley(pos2(x, line.center().y - title.size().y - 0.5), title, TEXT);
    ui.painter().galley(pos2(x, line.center().y + 1.5), sub, TEXT_DIM);
    ui.scope_builder(UiBuilder::new().id_salt("go").max_rect(at), |ui| button(ui, label, BtnSize::Small, false, can)).inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_fill_the_width_and_leave_room_for_the_boxes() {
        for (w, room) in [(622.0, 260.0), (942.0, 475.0), (1600.0, 800.0), (2240.0, 1060.0)] {
            let (columns, rows, size) = layout(w, room);
            assert!((columns as f32 * (size.x + GAP) - GAP - w).abs() < 0.01, "{w}");
            let used = widgets::H_TAB + 8.0 + rows as f32 * (size.y + GAP);
            assert!(rows == 1 || room - used >= BOXES - 1.0, "{w}: {rows} rows");
        }
        assert_eq!(layout(942.0, 475.0).0, 5);
        assert!(layout(2240.0, 1060.0).1 > 1);
    }

    fn frame_of(ctx: &egui::Context, st: &mut LauncherState, size: egui::Vec2, events: Vec<egui::Event>) {
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)), events, ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| show(ui, st));
        out.textures_delta.clear();
    }

    #[test]
    fn every_state_draws_in_every_size() {
        for size in [vec2(600.0, 420.0), vec2(954.0, 640.0), vec2(2254.0, 1230.0)] {
            for state in 0..4 {
                let (ctx, mut st) = (egui::Context::default(), LauncherState::new(true));
                match state {
                    0 => {}
                    1 => mods::sample(&mut st.mods),
                    2 => st.recent = None,
                    _ => st.recent = Some(Default::default()),
                }
                for tab in [RecentTab::Driven, RecentTab::Maps] {
                    st.recent_tab = tab;
                    (0..3).for_each(|_| frame_of(&ctx, &mut st, size, Vec::new()));
                }
            }
        }
    }

    #[test]
    fn a_symbol_switches_its_mod_and_a_foreign_one_shows_its_rights_first() {
        let (ctx, mut st) = (egui::Context::default(), LauncherState::new(true));
        mods::sample(&mut st.mods);
        let size = vec2(1300.0, 800.0);
        let click = |st: &mut LauncherState, key: mods::ModKey| {
            (0..2).for_each(|_| frame_of(&ctx, st, size, Vec::new()));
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
}
