//! Track selection: search, environment filter, sorting, virtual list, detail area.

use std::cmp::Ordering;

use egui::{Align2, Color32, Id, Pos2, Rect, Sense, Stroke, StrokeKind, TextEdit, Ui, vec2};

use super::widgets::*;
use super::{Io, Menus, Purpose, VList, child, content_rect, dim_background, row_bg, row_rect, title};
use crate::colorcode::{self, Span};
use crate::input::NavKey;
use crate::model::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SortKey {
    Name,
    Environment,
    Author,
    AuthorTime,
    BestTime,
}

impl SortKey {
    const ALL: [SortKey; 5] = [SortKey::Name, SortKey::Environment, SortKey::Author, SortKey::AuthorTime, SortKey::BestTime];
    fn label(self) -> &'static str {
        match self {
            SortKey::Name => "Name",
            SortKey::Environment => "Environment",
            SortKey::Author => "Author",
            SortKey::AuthorTime => "Author time",
            SortKey::BestTime => "Best time",
        }
    }
}

/// Precomputed display/search data per track (once per `tracks_version`).
#[derive(Default)]
struct Index {
    version: Option<u64>,
    len: usize,
    plain_lower: Vec<String>,
    author_lower: Vec<String>,
    spans: Vec<Vec<Span>>,
}

pub struct TracksView {
    index: Index,
    pub purpose: Purpose,
    query: String,
    env: Option<Environment>,
    sort: SortKey,
    desc: bool,
    pub(super) filtered: Vec<u32>,
    dirty: bool,
    pub(super) list: VList,
    pub search_focus: bool,
    want_search_focus: bool,
    /// Last selected track (index into `st.tracks`), survives filter changes.
    selected_track: Option<u32>,
}

impl Default for TracksView {
    fn default() -> Self {
        TracksView {
            index: Index::default(),
            purpose: Purpose::Play,
            query: String::new(),
            env: None,
            sort: SortKey::Name,
            desc: false,
            filtered: Vec::new(),
            dirty: true,
            list: VList::default(),
            search_focus: false,
            want_search_focus: false,
            selected_track: None,
        }
    }
}

impl TracksView {
    /// For demo and measurements.
    pub fn set_query(&mut self, q: &str) {
        self.query = q.to_string();
        self.dirty = true;
    }
    pub fn set_env(&mut self, e: Option<Environment>) {
        self.env = e;
        self.dirty = true;
    }
    pub fn select_track(&mut self, idx: u32) {
        self.selected_track = Some(idx);
        self.dirty = true;
    }

    fn rebuild_index(&mut self, st: &UiState) {
        if self.index.version == Some(st.tracks_version) && self.index.len == st.tracks.len() {
            return;
        }
        self.index.version = Some(st.tracks_version);
        self.index.len = st.tracks.len();
        self.index.plain_lower = st.tracks.iter().map(|t| colorcode::strip(&t.name).to_lowercase()).collect();
        self.index.author_lower = st.tracks.iter().map(|t| colorcode::strip(&t.author).to_lowercase()).collect();
        self.index.spans = st.tracks.iter().map(|t| colorcode::parse(&t.name)).collect();
        self.dirty = true;
    }

    fn refilter(&mut self, st: &UiState) {
        let keep = self.filtered.get(self.list.sel).copied().or(self.selected_track);
        let q = self.query.trim().to_lowercase();
        let terms: Vec<&str> = q.split_whitespace().collect();
        self.filtered.clear();
        for (i, t) in st.tracks.iter().enumerate() {
            if self.env.is_some_and(|e| e != t.environment) {
                continue;
            }
            if !terms.is_empty() {
                let name = &self.index.plain_lower[i];
                let auth = &self.index.author_lower[i];
                let env = t.environment.label();
                let hit = terms.iter().all(|term| name.contains(term) || auth.contains(term) || env.to_lowercase().contains(term));
                if !hit {
                    continue;
                }
            }
            self.filtered.push(i as u32);
        }
        let (sort, desc) = (self.sort, self.desc);
        let idx = &self.index;
        self.filtered.sort_by(|&a, &b| {
            let (ta, tb) = (&st.tracks[a as usize], &st.tracks[b as usize]);
            let by_name = || idx.plain_lower[a as usize].cmp(&idx.plain_lower[b as usize]);
            let ord = match sort {
                SortKey::Name => by_name(),
                SortKey::Environment => (ta.environment as u8).cmp(&(tb.environment as u8)).then_with(by_name),
                SortKey::Author => idx.author_lower[a as usize].cmp(&idx.author_lower[b as usize]).then_with(by_name),
                SortKey::AuthorTime => ta.author_time_ms.cmp(&tb.author_time_ms).then_with(by_name),
                SortKey::BestTime => {
                    // Tracks never driven always come last.
                    return match (ta.best_time_ms, tb.best_time_ms) {
                        (None, None) => by_name(),
                        (None, Some(_)) => Ordering::Greater,
                        (Some(_), None) => Ordering::Less,
                        (Some(x), Some(y)) => {
                            let o = x.cmp(&y);
                            if desc { o.reverse() } else { o }
                        }
                    };
                }
            };
            if desc { ord.reverse() } else { ord }
        });
        self.list.sel = keep.and_then(|k| self.filtered.iter().position(|&x| x == k)).unwrap_or(0);
        self.list.scroll_to = true;
        self.dirty = false;
    }

    fn cycle_env(&mut self, d: i32) {
        // Order: All, Stadium, ..., Bay
        let cur = self.env.map_or(0, |e| Environment::ALL.iter().position(|x| *x == e).unwrap_or(0) + 1) as i32;
        let n = Environment::ALL.len() as i32 + 1;
        let next = (cur + d).rem_euclid(n);
        self.env = if next == 0 { None } else { Some(Environment::ALL[(next - 1) as usize]) };
        self.dirty = true;
    }

    fn set_sort(&mut self, k: SortKey) {
        if self.sort == k {
            self.desc = !self.desc;
        } else {
            self.sort = k;
            self.desc = false;
        }
        self.dirty = true;
    }

    fn selected<'a>(&self, st: &'a UiState) -> Option<(usize, &'a TrackEntry)> {
        let &i = self.filtered.get(self.list.sel)?;
        st.tracks.get(i as usize).map(|t| (i as usize, t))
    }
}

const ROW_H: f32 = 40.0;
const SEARCH_ID: &str = "tmf-ui-track-search";

impl Menus {
    pub(super) fn track_select(&mut self, ui: &mut Ui, rect: Rect, st: &UiState, io: &mut Io, out: &mut Vec<UiAction>) {
        dim_background(ui, rect, 110);
        let search_id = Id::unique(SEARCH_ID);
        self.tracks.rebuild_index(st);
        if self.tracks.dirty {
            self.tracks.refilter(st);
        }

        // ---------------------------------------------------------- Keys
        let tv = &mut self.tracks;
        let mut keys = io.keys.clone();
        let mut go_back = false;
        let mut activate = false;
        if tv.search_focus {
            // The text field has focus: Esc/Enter/Up/Down hand it back, egui does the rest.
            for k in &keys {
                match k {
                    NavKey::Back | NavKey::Confirm => {
                        ui.memory_mut(|m| m.surrender_focus(search_id));
                    }
                    NavKey::Down | NavKey::Up => {
                        ui.memory_mut(|m| m.surrender_focus(search_id));
                    }
                    _ => {}
                }
            }
            keys.clear();
        }
        let mut list_nav = std::mem::take(&mut self.nav);
        list_nav.begin(&keys, io.pointer_moved, false);
        for k in list_nav.keys().to_vec() {
            match k {
                NavKey::Left | NavKey::PrevTab => {
                    tv.cycle_env(-1);
                }
                NavKey::Right | NavKey::NextTab => {
                    tv.cycle_env(1);
                }
                NavKey::Tertiary => {
                    let i = SortKey::ALL.iter().position(|s| *s == tv.sort).unwrap_or(0);
                    tv.set_sort(SortKey::ALL[(i + 1) % SortKey::ALL.len()]);
                }
                NavKey::Secondary => {
                    tv.query.clear();
                    tv.env = None;
                    tv.dirty = true;
                }
                NavKey::Clear => {
                    if tv.query.pop().is_some() {
                        tv.dirty = true;
                    }
                }
                NavKey::Char(c) => {
                    tv.query.push(c);
                    tv.want_search_focus = true;
                    tv.dirty = true;
                }
                NavKey::Confirm => activate = true,
                NavKey::Back => go_back = true,
                _ => {}
            }
        }
        let n = tv.filtered.len();
        if tv.list.keys(&mut list_nav, n) {
            tv.selected_track = tv.filtered.get(tv.list.sel).copied();
        }
        self.nav = list_nav;

        // ---------------------------------------------------------- Layout
        let area = content_rect(rect, 1500.0, 940.0);
        title(
            ui,
            area.left_top(),
            if tv.purpose == Purpose::Play { "Select track" } else { "Replays: select track" },
            &format!("{} of {} tracks", tv.filtered.len(), st.tracks.len()),
        );
        let body = Rect::from_min_max(Pos2::new(area.left(), area.top() + 72.0), Pos2::new(area.right(), area.bottom() - 52.0));
        let gap = 18.0;
        let left_w = (body.width() - gap) * 0.64;
        let list_rect = Rect::from_min_size(body.min, vec2(left_w, body.height()));
        let detail_rect = Rect::from_min_max(Pos2::new(list_rect.right() + gap, body.top()), body.max);
        panel(ui.painter(), list_rect);
        panel(ui.painter(), detail_rect);

        // Header on the left: search + environment chips
        let inner = list_rect.shrink(14.0);
        let mut want_sort: Option<SortKey> = None;
        let mut want_env: Option<Option<Environment>> = None;
        let mut clicked_row = None;
        child(ui, inner, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let te = TextEdit::singleline(&mut tv.query)
                    .id(search_id)
                    .hint_text(egui::RichText::new("Search by name, author or environment \u{2026}").size(20.0).color(TEXT_DIM))
                    .font(font(21.0))
                    .desired_width(inner.width() - 4.0)
                    .margin(vec2(10.0, 7.0));
                if tv.want_search_focus {
                    ui.memory_mut(|m| m.request_focus(search_id));
                    tv.want_search_focus = false;
                }
                let r = ui.add(te);
                if r.changed() {
                    tv.dirty = true;
                }
                tv.search_focus = r.has_focus();
            });
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                if chip(ui, "All", tv.env.is_none(), ACCENT, 34.0).clicked() {
                    want_env = Some(None);
                }
                for e in Environment::ALL {
                    if chip(ui, e.label(), tv.env == Some(e), rgb(e.color()), 34.0).clicked() {
                        want_env = Some(Some(e));
                    }
                }
            });
            ui.add_space(10.0);

            // Column headers (clickable = sort)
            let w = ui.available_width();
            let (hdr, _) = ui.allocate_exact_size(vec2(w, 30.0), Sense::hover());
            let cols = columns(hdr.width());
            let titles: [(SortKey, f32); 5] = [
                (SortKey::Name, cols[0]),
                (SortKey::Environment, cols[1]),
                (SortKey::Author, cols[2]),
                (SortKey::AuthorTime, cols[3]),
                (SortKey::BestTime, cols[4]),
            ];
            for (i, (k, x)) in titles.iter().enumerate() {
                let x1 = if i + 1 < titles.len() { titles[i + 1].1 } else { hdr.width() };
                let cell = Rect::from_min_max(Pos2::new(hdr.left() + x, hdr.top()), Pos2::new(hdr.left() + x1, hdr.bottom()));
                let id = ui.scope_id().with(("hdr", i));
                let resp = ui.interact(cell, id, Sense::click());
                if resp.clicked() {
                    want_sort = Some(*k);
                }
                let active = tv.sort == *k;
                let color = if active { ACCENT } else if resp.hovered() { TEXT } else { TEXT_DIM };
                let r = ui.painter().text(cell.left_center() + vec2(2.0, 0.0), Align2::LEFT_CENTER, k.label(), font(17.0), color);
                if active {
                    triangle(ui.painter(), Pos2::new(r.right() + 12.0, r.center().y), 5.0, if tv.desc { Dir::Down } else { Dir::Up }, ACCENT);
                }
            }
            ui.painter().line_segment(
                [Pos2::new(hdr.left(), hdr.bottom()), Pos2::new(hdr.right(), hdr.bottom())],
                Stroke::new(1.0, Color32::from_white_alpha(30)),
            );

            // List
            let avail = ui.available_rect_before_wrap();
            let list_ui_rect = Rect::from_min_max(avail.min + vec2(0.0, 4.0), avail.max);
            let filtered = &tv.filtered;
            let idx = &tv.index;
            child(ui, list_ui_rect, |ui| {
                if filtered.is_empty() {
                    ui.painter().text(
                        list_ui_rect.center_top() + vec2(0.0, 60.0),
                        Align2::CENTER_TOP,
                        "No track matches the search and filter.",
                        font(22.0),
                        TEXT_DIM,
                    );
                    return;
                }
                tv.list.show(ui, "track-list", filtered.len(), ROW_H, |ui, i, selected| {
                    let t_idx = filtered[i] as usize;
                    let t = &st.tracks[t_idx];
                    let (rr, resp) = row_rect(ui, ROW_H);
                    row_bg(ui, rr, selected, resp.hovered(), i % 2 == 1);
                    let cols = columns(rr.width());
                    let p = ui.painter();
                    let cy = rr.center().y;
                    let m = t.medal();
                    medal_dot(p, Pos2::new(rr.left() + 18.0, cy), 7.0, rgb(m.color()), m != Medal::None);
                    paint_name(p, &idx.spans[t_idx], rr.left() + cols[0] + 34.0, cy, 20.0, TEXT, cols[1] - cols[0] - 44.0);
                    let ec = rgb(t.environment.color());
                    p.circle_filled(Pos2::new(rr.left() + cols[1] + 6.0, cy), 5.0, ec);
                    p.text(Pos2::new(rr.left() + cols[1] + 18.0, cy), Align2::LEFT_CENTER, t.environment.label(), font(18.0), TEXT);
                    let aspans = colorcode::parse(&t.author);
                    paint_name(p, &aspans, rr.left() + cols[2], cy, 18.0, TEXT_DIM, cols[3] - cols[2] - 10.0);
                    p.text(Pos2::new(rr.left() + cols[3], cy), Align2::LEFT_CENTER, author_cell(t), mono(17.0), TEXT_DIM);
                    match t.best() {
                        Some(b) => {
                            p.text(Pos2::new(rr.left() + cols[4], cy), Align2::LEFT_CENTER, score_cell(&b), mono(17.0), rgb(m.color()))
                        }
                        None => p.text(Pos2::new(rr.left() + cols[4], cy), Align2::LEFT_CENTER, "\u{2013}", mono(17.0), TEXT_DIM),
                    };
                    resp
                });
                clicked_row = tv.list.activated;
            });
        });
        if let Some(k) = want_sort {
            tv.set_sort(k);
        }
        if let Some(e) = want_env {
            tv.env = e;
            tv.dirty = true;
        }
        if tv.list.activated.is_some() || clicked_row.is_some() {
            activate = true;
        }
        let new_sel = tv.filtered.get(tv.list.sel).copied();
        if new_sel.is_some() {
            tv.selected_track = new_sel;
        }

        // Detailbereich
        let mut play_clicked = false;
        let selected = self.tracks.selected(st);
        if let Some((tidx, t)) = selected {
            let spans = &self.tracks.index.spans[tidx];
            play_clicked = detail(ui, detail_rect, t, spans, self.tracks.purpose);
        } else {
            ui.painter().text(detail_rect.center(), Align2::CENTER_CENTER, "No track selected", font(22.0), TEXT_DIM);
        }

        // ---------------------------------------------------------- Actions
        if (activate || play_clicked) && !self.tracks.search_focus
            && let Some((_, t)) = self.tracks.selected(st) {
                match self.tracks.purpose {
                    Purpose::Play => out.push(UiAction::PlayTrack { path: t.path.clone() }),
                    Purpose::Replays => {
                        out.push(UiAction::RequestReplays { track: t.path.clone() });
                        self.replays_for = Some(t.path.clone());
                        self.push(crate::model::Screen::Replays);
                    }
                }
            }
        if go_back {
            self.back(crate::model::Screen::MainMenu);
        }

        let hints = [
            hint("Up/Down", "D-Pad", "Select"),
            hint("Left/Right", "LB RB", "Environment"),
            hint("F2", "Y", "Sort"),
            hint("Type", "", "Search"),
            hint("Enter", "A", if self.tracks.purpose == Purpose::Play { "Play" } else { "Show replays" }),
            hint("Esc", "B", "Back"),
            hint("", "X", "Clear filter"),
        ];
        hint_bar(ui.painter(), Rect::from_min_size(Pos2::new(area.left(), area.bottom() - 40.0), vec2(area.width(), 36.0)), io.device, &hints);
    }
}

/// Column starts (relative to the row width): Name | Environment | Author | Author time | Best time.
fn columns(w: f32) -> [f32; 5] {
    [0.0, w * 0.40, w * 0.545, w * 0.745, w * 0.875]
}

/// Author column: time on Race/Platform/Puzzle, points on Stunts (the time is only the author's run there).
fn author_cell(t: &TrackEntry) -> String {
    match (t.mode, t.medals.author) {
        (GameMode::Stunts, Some(points)) => format!("{points} Pkt."),
        _ => format_time(t.author_time_ms),
    }
}

fn score_cell(s: &Score) -> String {
    match *s {
        Score::Time { time_ms } => format_time(time_ms),
        Score::Platform { respawns, .. } => format!("{respawns} Resp."),
        Score::Stunts { points, .. } => format!("{points} Pkt."),
    }
}

fn score_detail(s: &Score) -> String {
    match *s {
        Score::Time { time_ms } => format_time(time_ms),
        Score::Platform { respawns, time_ms } => format!("{respawns} Respawns, {}", format_time(time_ms)),
        Score::Stunts { points, time_ms } => format!("{points} points, {}", format_time(time_ms)),
    }
}

fn detail(ui: &mut Ui, rect: Rect, t: &TrackEntry, spans: &[Span], purpose: Purpose) -> bool {
    let inner = rect.shrink(22.0);
    let p = ui.painter();
    let mut y = inner.top();
    let galley = p.layout_job({
        let mut j = name_job(spans, 32.0, TEXT, inner.width());
        j.wrap.max_rows = 2;
        j
    });
    let h = galley.size().y;
    p.galley(Pos2::new(inner.left(), y), galley, TEXT);
    y += h + 12.0;

    // Environment
    let ec = rgb(t.environment.color());
    p.circle_filled(Pos2::new(inner.left() + 7.0, y + 12.0), 7.0, ec);
    p.text(Pos2::new(inner.left() + 22.0, y + 12.0), Align2::LEFT_CENTER, t.environment.label(), font(22.0), TEXT);
    let mut tags = Vec::new();
    if t.mode != GameMode::Race {
        tags.push(mode_label(t.mode).to_string());
    }
    if t.laps > 1 {
        tags.push(format!("{} laps", t.laps));
    }
    if !tags.is_empty() {
        p.text(Pos2::new(inner.right(), y + 12.0), Align2::RIGHT_CENTER, tags.join(" \u{00B7} "), font(20.0), TEXT_DIM);
    }
    y += 40.0;

    let label = |p: &egui::Painter, y: f32, k: &str, v: &str, c: Color32| {
        p.text(Pos2::new(inner.left(), y), Align2::LEFT_TOP, k, font(18.0), TEXT_DIM);
        p.text(Pos2::new(inner.left() + 130.0, y - 1.0), Align2::LEFT_TOP, v, font(21.0), c);
    };
    let aspans = colorcode::parse(&t.author);
    p.text(Pos2::new(inner.left(), y), Align2::LEFT_TOP, "Author", font(18.0), TEXT_DIM);
    paint_name(p, &aspans, inner.left() + 130.0, y + 11.0, 21.0, TEXT, inner.width() - 130.0);
    y += 36.0;

    let best_medal = t.medal();
    p.text(Pos2::new(inner.left(), y), Align2::LEFT_TOP, "Medals", font(18.0), TEXT_DIM);
    y += 30.0;
    let rows = [
        (Medal::Author, tmf_rules::Medal::Author),
        (Medal::Gold, tmf_rules::Medal::Gold),
        (Medal::Silver, tmf_rules::Medal::Silver),
        (Medal::Bronze, tmf_rules::Medal::Bronze),
    ];
    for (m, rm) in rows {
        let Some(target) = t.medals.target(rm) else { continue };
        let got = best_medal >= m && best_medal != Medal::None;
        medal_dot(p, Pos2::new(inner.left() + 12.0, y + 13.0), 9.0, rgb(m.color()), got);
        p.text(Pos2::new(inner.left() + 34.0, y + 13.0), Align2::LEFT_CENTER, m.label(), font(20.0), if got { TEXT } else { TEXT_DIM });
        p.text(Pos2::new(inner.right(), y + 13.0), Align2::RIGHT_CENTER, format_target(t.mode, target), mono(20.0), if got { TEXT } else { TEXT_DIM });
        y += 32.0;
    }
    y += 10.0;
    p.line_segment([Pos2::new(inner.left(), y), Pos2::new(inner.right(), y)], Stroke::new(1.0, Color32::from_white_alpha(30)));
    y += 12.0;
    match t.best() {
        Some(b) => {
            label(p, y, "Best score", &score_detail(&b), rgb(best_medal.color()));
            y += 34.0;
            if let (Score::Time { time_ms }, true) = (b, t.author_time_ms > 0) {
                let diff = i64::from(time_ms) - i64::from(t.author_time_ms);
                let (txt, c) = if diff <= 0 { (format!("{:.3} s under author time", -(diff as f64) / 1000.0), GOOD) } else { (format!("{:.3} s over author time", diff as f64 / 1000.0), TEXT_DIM) };
                p.text(Pos2::new(inner.left(), y), Align2::LEFT_TOP, txt, font(17.0), c);
            } else if let Some((m, target)) = t.medals.next_target(tmf_rules::Medal::from(best_medal)) {
                let txt = format!("Next medal: {} ({})", Medal::from(m).label(), format_target(t.mode, target));
                p.text(Pos2::new(inner.left(), y), Align2::LEFT_TOP, txt, font(17.0), TEXT_DIM);
            }
        }
        None => label(p, y, "Best score", "not driven yet", TEXT_DIM),
    }

    // Path at the bottom, the play button above it
    let path = t.path.display().to_string();
    let pg = p.layout(path, font(14.0), TEXT_DIM, inner.width());
    let path_h = pg.size().y.min(44.0);
    p.galley(Pos2::new(inner.left(), inner.bottom() - path_h), pg, TEXT_DIM);

    let btn = Rect::from_min_size(Pos2::new(inner.left(), inner.bottom() - path_h - 14.0 - 54.0), vec2(inner.width(), 54.0));
    let resp = ui.interact(btn, ui.scope_id().with("play-btn"), Sense::click());
    let p = ui.painter();
    p.rect_filled(btn, radius(8), if resp.hovered() { ACCENT } else { widgets_accent_dim() });
    p.rect_stroke(btn, radius(8), Stroke::new(1.5, ACCENT), StrokeKind::Inside);
    p.text(btn.center(), Align2::CENTER_CENTER, if purpose == Purpose::Play { "Play" } else { "Show replays" }, font(24.0), Color32::WHITE);
    resp.clicked()
}

fn widgets_accent_dim() -> Color32 {
    alpha(ACCENT, 140)
}
