//! Second step of the servers page: cups, the chosen order and all tracks, as tiles with their pictures. Own feature of
//! OpenTMF, no counterpart in the original.

use std::path::{Path, PathBuf};

use egui::epaint::CornerRadius;
use egui::text::{LayoutJob, TextWrapping};
use egui::{Align, Color32, CursorIcon, Id, Layout, Rect, Response, Sense, Stroke, StrokeKind, TextureId, Ui, pos2, vec2};

use super::addons::paint_picture;
use super::servers::number;
use crate::cups::{Cups, MAX_CUP_NAME};
use crate::servers::ServersState;
use crate::strings::servers as S;
use crate::theme::{ACCENT, ACCENT_LIGHT, BORDER, CARD_GAP, R_ROW, ROW_GAP, SURFACE_ROW, TEXT, TEXT_DIM, WARN, ty};
use crate::thumbs::{Source, Thumbs};
use crate::tracks::{Length, Tracks};
use crate::widgets::{BtnSize, activated, button, combo, draw_focus_ring, ellipsize_right, font, r, row, semi, text, text_field, tick};

const TILE_W: f32 = 170.0;
const TILE_TEXT: f32 = 50.0;
const PAD: f32 = 10.0;
const GAP: f32 = 16.0;
/// Rows of the list of all tracks; the cut one shows that there is more.
const ROWS_SEEN: f32 = 2.4;
/// Of a chosen track.
const CHOSEN_W: f32 = 150.0;

struct Grid {
    columns: usize,
    size: egui::Vec2,
}

impl Grid {
    fn of(width: f32) -> Grid {
        let columns = (((width + GAP) / (TILE_W + GAP)) as usize).max(1);
        let w = ((width - GAP * (columns - 1) as f32) / columns as f32).floor();
        Grid { columns, size: vec2(w, (w * 2.0 / 3.0).round() + TILE_TEXT) }
    }

    fn step(&self) -> f32 {
        self.size.y + GAP
    }

    fn rect(&self, from: egui::Pos2, i: usize) -> Rect {
        let at = vec2((i % self.columns) as f32 * (self.size.x + GAP), (i / self.columns) as f32 * self.step());
        Rect::from_min_size(from + at, self.size)
    }

    fn height(&self, n: usize) -> f32 {
        n.div_ceil(self.columns) as f32 * self.step()
    }
}

struct Look<'a> {
    title: &'a str,
    detail: &'a str,
    warn: bool,
    selected: bool,
    /// In the corner of the picture.
    badge: Option<String>,
}

fn line(ui: &Ui, s: &str, size: f32, color: Color32, width: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = LayoutJob::simple_singleline(s.to_string(), font(size), color);
    job.wrap = TextWrapping::truncate_at_width(width);
    ui.painter().layout_job(job)
}

/// In the corner of a picture.
fn badge(ui: &Ui, pic: Rect, s: String) {
    let p = ui.painter();
    let g = p.layout_no_wrap(s, font(ty::CONTROL), Color32::WHITE);
    let size = vec2((g.size().x + 14.0).max(24.0), 24.0);
    let at = Rect::from_min_size(pos2(pic.right() - size.x - 8.0, pic.top() + 8.0), size);
    p.rect_filled(at, r(12), ACCENT);
    p.galley(at.center() - g.size() / 2.0, g, Color32::WHITE);
}

fn tile(ui: &Ui, rect: Rect, id: Id, look: &Look, picture: impl FnOnce(&Ui, Rect)) -> Response {
    let resp = ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    let p = ui.painter();
    let pic = Rect::from_min_size(rect.min, vec2(rect.width(), rect.height() - TILE_TEXT));
    picture(ui, pic);
    let (width, border) = match (look.selected, resp.hovered()) {
        (true, _) => (3.0, ACCENT_LIGHT),
        (_, true) => (1.0, TEXT_DIM),
        _ => (0.0, Color32::TRANSPARENT),
    };
    p.rect_stroke(pic, r(R_ROW), Stroke::new(width, border), StrokeKind::Outside);
    if let Some(b) = &look.badge {
        badge(ui, pic, b.clone());
    }
    let w = rect.width();
    p.galley(pos2(rect.left(), pic.bottom() + 6.0), line(ui, look.title, ty::BODY, TEXT, w), TEXT);
    let c = if look.warn { WARN } else { TEXT_DIM };
    p.galley(pos2(rect.left(), pic.bottom() + 27.0), line(ui, look.detail, ty::SMALL, c, w), c);
    draw_focus_ring(p, rect, R_ROW, resp.has_focus());
    if resp.gained_focus() {
        ui.scroll_to_rect(rect.expand(GAP), None);
    }
    resp
}

const TOP: CornerRadius = CornerRadius { nw: R_ROW, ne: R_ROW, sw: R_ROW, se: R_ROW };

/// The first four tracks, or the cup's own picture.
fn cup_picture(ui: &Ui, rect: Rect, own: Option<TextureId>, name: &str, four: &[(Option<TextureId>, &str)]) {
    if own.is_some() || four.is_empty() {
        return paint_picture(ui, rect, own, name, TOP);
    }
    let half = (rect.size() - vec2(1.0, 1.0)) / 2.0;
    for (i, (tex, name)) in four.iter().take(4).enumerate() {
        let (x, y) = ((i % 2) as f32, (i / 2) as f32);
        let at = Rect::from_min_size(rect.min + vec2(x * (half.x + 1.0), y * (half.y + 1.0)), half);
        let corners = CornerRadius { nw: if i == 0 { R_ROW } else { 0 }, ne: if i == 1 { R_ROW } else { 0 }, sw: 0, se: 0 };
        paint_picture(ui, at, *tex, name, corners);
    }
}

fn heading(ui: &mut Ui, title: &str, hint: &str) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(title).font(semi(ty::BODY)).color(TEXT));
        text(ui, hint, ty::SMALL, TEXT_DIM);
    });
    ui.add_space(4.0);
}

/// Tiles of all cups; returns the one that was chosen. `mark`: shows which one the order comes from.
pub fn cups(ui: &mut Ui, cups: &Cups, mark: bool, tracks: &Tracks, thumbs: &mut Thumbs) -> Option<usize> {
    let grid = Grid::of(ui.available_width());
    let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), grid.height(cups.list.len())), Sense::hover());
    let mut clicked = None;
    for (i, l) in cups.list.iter().enumerate() {
        let rect = grid.rect(all.min, i);
        let missing = l.missing();
        let detail = if missing > 0 { format!("{missing} {}", S::MISSING_TRACKS()) } else { l.detail() };
        let look = Look { title: &l.cup.name, detail: &detail, warn: missing > 0, selected: mark && cups.is_open(l), badge: None };
        let id = ui.scope_id().with(("cup", &l.cup.dir, &l.cup.name));
        let resp = tile(ui, rect, id, &look, |ui, at| {
            if !ui.is_rect_visible(at) {
                return;
            }
            let own = l.cup.picture_file().and_then(|p| thumbs.get(ui, &Source::File(p)));
            let four: Vec<(Option<TextureId>, &str)> = l
                .cup
                .tracks
                .iter()
                .zip(&l.files)
                .take(if own.is_some() { 0 } else { 4 })
                .map(|(t, f)| (picture_of(ui, tracks, thumbs, f.as_deref()), if t.name.is_empty() { "?" } else { t.name.as_str() }))
                .collect();
            cup_picture(ui, at, own, &l.cup.name, &four);
        });
        if activated(ui, &resp) {
            clicked = Some(i);
        }
    }
    clicked
}

fn picture_of(ui: &Ui, tracks: &Tracks, thumbs: &mut Thumbs, path: Option<&Path>) -> Option<TextureId> {
    let t = tracks.at(path?)?;
    thumbs.get(ui, t.picture.as_ref()?)
}

pub fn show(ui: &mut Ui, s: &mut ServersState) {
    heading(ui, S::ORDER_CHOSEN(), if s.chosen.is_empty() { S::NO_TRACK() } else { "" });
    if !s.chosen.is_empty() {
        order(ui, s);
    }
    ui.horizontal_wrapped(|ui| {
        if button(ui, S::DRAW_TRACKS(), BtnSize::Small, s.chosen.is_empty(), !s.tracks.is_loading()) {
            s.draw_tracks();
        }
        text(ui, S::DRAW_TRACKS_HINT(), ty::SMALL, TEXT_DIM);
    });
    if s.form.plain {
        ui.add_space(CARD_GAP);
        return all(ui, s);
    }
    if !s.chosen.is_empty() {
        ui.add_space(ROW_GAP);
        egui::CollapsingHeader::new(egui::RichText::new(S::KEEP_CUP()).font(font(ty::CONTROL)).color(TEXT_DIM)).id_salt("keep-cup").show_unindented(ui, |ui| edit(ui, s));
    }
    ui.add_space(CARD_GAP);
    heading(ui, S::CUPS(), S::CUPS_HINT());
    if let Some(i) = cups(ui, &s.cups, true, &s.tracks, &mut s.thumbs) {
        s.load_cup(i);
    }
    for b in &s.cups.broken {
        text(ui, format!("cups/{}: {}", b.folder, b.why), ty::SMALL, WARN);
    }
    all(ui, s);
}

fn all(ui: &mut Ui, s: &mut ServersState) {
    heading(ui, S::ALL_TRACKS(), S::ALL_TRACKS_HINT());
    filters(ui, &mut s.tracks);
    if let Some(p) = library(ui, s) {
        s.toggle(&p);
    }
}

/// The chosen ones side by side, each with buttons to move and remove it.
fn order(ui: &mut Ui, s: &mut ServersState) {
    let (mut swap, mut gone) = (None, None);
    let last = s.chosen.len().saturating_sub(1);
    let size = vec2(CHOSEN_W, CHOSEN_W * 2.0 / 3.0 + 60.0);
    egui::ScrollArea::horizontal().id_salt("chosen-tracks").auto_shrink([false, true]).show(ui, |ui| {
        let step = size.x + GAP;
        // Room for the scroll bar below.
        let (all, _) = ui.allocate_exact_size(vec2(step * s.chosen.len() as f32, size.y + 12.0), Sense::hover());
        for (i, c) in s.chosen.iter().enumerate() {
            let rect = Rect::from_min_size(all.min + vec2(i as f32 * step, 0.0), size);
            if !ui.is_rect_visible(rect) {
                continue;
            }
            let p = ui.painter().clone();
            p.rect_filled(rect, r(R_ROW), SURFACE_ROW);
            let pic = Rect::from_min_size(rect.min, vec2(size.x, size.y - 60.0));
            let tex = s.tracks.at(&c.path).and_then(|t| t.picture.as_ref()).and_then(|p| s.thumbs.get(ui, p));
            paint_picture(ui, pic, tex, &c.title, TOP);
            let border = if c.why_not(&s.form.settings).is_some() { WARN } else { BORDER };
            p.rect_stroke(rect, r(R_ROW), Stroke::new(1.0, border), StrokeKind::Inside);
            badge(ui, pic, (i + 1).to_string());
            p.galley(pos2(rect.left() + PAD, pic.bottom() + 6.0), line(ui, &c.title, ty::CONTROL, TEXT, size.x - 2.0 * PAD), TEXT);
            let at = Rect::from_min_max(pos2(rect.left() + PAD, rect.bottom() - 30.0), rect.max - vec2(PAD, 6.0));
            ui.scope_builder(egui::UiBuilder::new().id_salt(("chosen", &c.path)).max_rect(at).layout(Layout::left_to_right(Align::Center)), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if button(ui, "‹", BtnSize::Compact, false, i > 0) {
                    swap = Some((i, i - 1));
                }
                if button(ui, "›", BtnSize::Compact, false, i < last) {
                    swap = Some((i, i + 1));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, "×", BtnSize::Compact, false, true) {
                        gone = Some(i);
                    }
                });
            });
        }
    });
    for c in &s.chosen {
        if let Some(why) = c.why_not(&s.form.settings) {
            text(ui, format!("{}: {}: {why}", ellipsize_right(&c.title, 44), S::NOT_POSSIBLE()), ty::SMALL, WARN);
        }
    }
    if let Some((a, b)) = swap {
        s.chosen.swap(a, b);
    }
    if let Some(i) = gone {
        s.remove(i);
    }
    let Some(o) = &mut s.cups.open else { return };
    let mut gone = None;
    for (i, t) in o.missing.iter().enumerate() {
        row(ui, |ui, _| {
            ui.horizontal(|ui| {
                let name = if t.name.is_empty() { &t.file } else { &t.name };
                text(ui, format!("{} {}", S::NOT_INSTALLED(), ellipsize_right(name, 60)), ty::BODY, WARN);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, S::REMOVE(), BtnSize::Small, false, true) {
                        gone = Some(i);
                    }
                });
            });
        });
    }
    if let Some(i) = gone {
        o.missing.remove(i);
    }
}

/// Saves the order as a cup, renames or deletes the open one.
fn edit(ui: &mut Ui, s: &mut ServersState) {
    let own = s.cups.open.as_ref().is_some_and(|o| o.cup.dir.is_some());
    if own && s.cups.open.as_ref().is_some_and(|o| o.asks_delete) {
        let (mut yes, mut no) = (false, false);
        ui.horizontal(|ui| {
            text(ui, format!("{} {}", S::DELETE_CUP_ASK(), S::DELETE_CUP_HINT()), ty::CONTROL, WARN);
            no = button(ui, S::STRANGER_CANCEL(), BtnSize::Small, true, true);
            yes = button(ui, S::DELETE_CUP(), BtnSize::Small, false, true);
        });
        if yes {
            s.delete_cup();
        } else if let (true, Some(o)) = (no, &mut s.cups.open) {
            o.asks_delete = false;
        }
        return;
    }
    let mut save = None;
    ui.horizontal_wrapped(|ui| {
        let name = s.cups.name();
        text_field(ui, name, "cup-name", S::CUP_NAME(), 200.0);
        if name.chars().count() > MAX_CUP_NAME {
            *name = name.chars().take(MAX_CUP_NAME).collect();
        }
        let named = !name.trim().is_empty();
        text(ui, S::LAPS(), ty::CONTROL, TEXT_DIM);
        let g = &mut s.form.settings.game;
        let mut n = g.laps.unwrap_or(0);
        if number(ui, &mut n, 0, 100) {
            g.laps = Some(n).filter(|n| *n > 0);
        }
        text(ui, S::LAPS_HINT(), ty::SMALL, TEXT_DIM);
        if own && button(ui, S::SAVE_CUP(), BtnSize::Small, false, named) {
            save = Some(false);
        }
        if button(ui, S::SAVE_CUP_NEW(), BtnSize::Small, false, named) {
            save = Some(true);
        }
        if own && button(ui, S::DELETE_CUP(), BtnSize::Small, false, true)
            && let Some(o) = &mut s.cups.open
        {
            o.asks_delete = true;
        }
    });
    if let Some(as_new) = save {
        s.save_cup(as_new);
    }
}

fn filters(ui: &mut Ui, tracks: &mut Tracks) {
    let environments = tracks.environments();
    let f = &mut tracks.filter;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
        text_field(ui, &mut f.find, "server-find", S::FIND(), 230.0);
        let kinds = if f.plain { 1 } else { 2 };
        for (name, on) in [(S::CIRCUITS(), &mut f.circuits), (S::TRACKS_3D(), &mut f.models)].into_iter().take(kinds) {
            if tick(ui, name, *on) {
                *on = !*on;
            }
        }
        if environments.len() > 1 {
            let names = std::iter::once((None, S::ANY_ENVIRONMENT().to_string())).chain(environments.iter().map(|e| (Some(*e), e.name().to_string())));
            combo(ui, "server-environment", f.environment.map_or(S::ANY_ENVIRONMENT(), |e| e.name()), 150.0, names, &mut f.environment);
        }
        let names = [S::ANY_LENGTH(), S::SHORT(), S::MEDIUM(), S::LONG()];
        let shown = Length::ALL.iter().position(|l| *l == f.length).map_or("", |i| names[i]);
        combo(ui, "server-length", shown, 150.0, Length::ALL.into_iter().zip(names.map(String::from)), &mut f.length);
    });
    ui.add_space(6.0);
}

/// All tracks behind the filter. Only the rows in view are laid out, and only their pictures are loaded.
fn library(ui: &mut Ui, s: &mut ServersState) -> Option<PathBuf> {
    let n = s.tracks.look_up();
    if n == 0 {
        text(ui, if s.tracks.is_loading() { S::LISTING() } else { S::NOTHING_FOUND() }, ty::CONTROL, TEXT_DIM);
        return None;
    }
    let ServersState { tracks, thumbs, chosen, .. } = s;
    let grid = Grid::of(ui.available_width() - 14.0);
    let mut clicked = None;
    let seen = (grid.step() * ROWS_SEEN).min(grid.height(n));
    egui::ScrollArea::vertical().id_salt("all-tracks").max_height(seen).min_scrolled_height(seen).auto_shrink([false, true]).show_viewport(ui, |ui, view| {
        let (all, _) = ui.allocate_exact_size(vec2(ui.available_width() - 14.0, grid.height(n)), Sense::hover());
        // One more on both sides: the focus has to have somewhere to go.
        let first = ((view.top() / grid.step()).floor().max(1.0) as usize - 1) * grid.columns;
        let last = (((view.bottom() / grid.step()).ceil().max(0.0) as usize + 1) * grid.columns).min(n);
        for i in first..last {
            let Some(t) = tracks.shown(i) else { continue };
            let at = chosen.iter().position(|c| c.is(&t.path));
            let look = Look { title: &t.title, detail: &t.detail(), warn: false, selected: at.is_some(), badge: at.map(|n| (n + 1).to_string()) };
            let resp = tile(ui, grid.rect(all.min, i), Id::unique(("track", &t.path)), &look, |ui, rect| {
                let tex = t.picture.as_ref().filter(|_| ui.is_rect_visible(rect)).and_then(|p| thumbs.get(ui, p));
                paint_picture(ui, rect, tex, &t.title, TOP);
            });
            if activated(ui, &resp) {
                clicked = Some(t.path.clone());
            }
        }
    });
    ui.add_space(ROW_GAP);
    text(ui, format!("{n} {}", if n == 1 { S::TRACK_WORD() } else { S::TRACKS_WORD() }), ty::SMALL, TEXT_DIM);
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_fill_the_width_and_never_vanish() {
        for w in [100.0, 360.0, 700.0, 940.0, 1900.0] {
            let g = Grid::of(w);
            assert!(g.columns >= 1 && g.columns as f32 * (g.size.x + GAP) <= w + GAP + 0.5, "{w}");
            assert_eq!((g.height(0), g.height(1), g.height(g.columns + 1)), (0.0, g.step(), 2.0 * g.step()));
        }
        let g = Grid::of(940.0);
        assert_eq!(g.columns, 5);
        assert_eq!(g.rect(pos2(0.0, 0.0), 6).min, pos2(g.size.x + GAP, g.step()));
    }
}
