//! Custom painted UI building blocks. Every page draws its buttons, fields, sections and rows through these helpers so
//! sizes, spacing and hover/pressed/focus states stay identical (tokens in `theme`).

use egui::{
    Align, Align2, Color32, CornerRadius, EventFilter, FontFamily, FontId, Id, Key, Layout, Painter, Pos2, Rect, Response, Sense, Shape, Stroke,
    StrokeKind, Ui, UiBuilder, pos2, vec2,
};

use crate::theme::{
    ACCENT, ACCENT_HOVER, ACCENT_LIGHT, ACCENT_PRESSED, BAD, BORDER, BORDER_STRONG, CARD_GAP, GOOD, H_COMPACT, H_LARGE, H_REGULAR, H_ROW, H_SMALL,
    R_CONTROL, R_ROW, ROW_AIR, ROW_GAP, SEMI, SURFACE_HOVER, SURFACE_PRESSED, SURFACE_ROW, TEXT, TEXT_DIM, TEXT_MUTED, WARN, ty,
};

pub fn r(v: u8) -> CornerRadius {
    CornerRadius::same(v)
}

pub fn font(sz: f32) -> FontId {
    FontId::proportional(sz)
}

/// Headings, buttons, what is chosen.
pub fn semi(sz: f32) -> FontId {
    FontId::new(sz, FontFamily::Name(SEMI.into()))
}

pub fn alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

/// Label text in one of the scale sizes.
pub fn text(ui: &mut Ui, s: impl Into<String>, size: f32, color: Color32) -> Response {
    ui.label(egui::RichText::new(s.into()).font(font(size)).color(color))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum StatusKind {
    Good,
    Warn,
    Bad,
    Neutral,
}

impl StatusKind {
    pub fn color(self) -> Color32 {
        match self {
            StatusKind::Good => GOOD,
            StatusKind::Warn => WARN,
            StatusKind::Bad => BAD,
            StatusKind::Neutral => ACCENT_LIGHT,
        }
    }
}

pub fn draw_focus_ring(p: &Painter, rect: Rect, radius: u8, focused: bool) {
    if focused {
        p.rect_stroke(rect.expand(1.5), r(radius.saturating_add(1)), Stroke::new(2.0, Color32::WHITE), StrokeKind::Outside);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Icon {
    Play,
    Mods,
    Servers,
    Close,
    Back,
    Forward,
    Down,
    Check,
    Track,
}

pub fn icon(p: &Painter, kind: Icon, c: Pos2, s: f32, color: Color32) {
    let st = Stroke::new(1.75, color);
    let pt = |x: f32, y: f32| Pos2::new(c.x + x * s, c.y + y * s);
    match kind {
        Icon::Play => {
            p.add(Shape::convex_polygon(vec![pt(-0.5, -0.75), pt(0.85, 0.0), pt(-0.5, 0.75)], color, Stroke::NONE));
        }
        Icon::Mods => {
            for (x, y) in [(-0.5, -0.5), (0.5, -0.5), (-0.5, 0.5)] {
                p.rect_stroke(Rect::from_center_size(pt(x, y), vec2(s * 0.8, s * 0.8)), r(2), st, StrokeKind::Inside);
            }
            p.circle_filled(pt(0.5, 0.5), s * 0.34, color);
        }
        Icon::Servers => {
            for y in [-0.45, 0.45] {
                p.rect_stroke(Rect::from_center_size(pt(0.0, y), vec2(s * 1.8, s * 0.7)), r(2), st, StrokeKind::Inside);
                p.circle_filled(pt(-0.55, y), s * 0.13, color);
            }
        }
        Icon::Close => {
            p.line_segment([pt(-0.55, -0.55), pt(0.55, 0.55)], st);
            p.line_segment([pt(0.55, -0.55), pt(-0.55, 0.55)], st);
        }
        Icon::Back => {
            p.add(Shape::line(vec![pt(0.3, -0.75), pt(-0.45, 0.0), pt(0.3, 0.75)], st));
        }
        Icon::Forward => {
            p.add(Shape::line(vec![pt(-0.3, -0.75), pt(0.45, 0.0), pt(-0.3, 0.75)], st));
        }
        Icon::Down => {
            p.add(Shape::line(vec![pt(-0.75, -0.35), pt(0.0, 0.4), pt(0.75, -0.35)], st));
        }
        Icon::Track => {
            let ends = [pt(-0.75, 0.7), pt(0.75, -0.7)];
            let bend = egui::epaint::CubicBezierShape::from_points_stroke([ends[0], pt(0.9, 0.7), pt(-0.9, -0.7), ends[1]], false, Color32::TRANSPARENT, st);
            p.add(bend);
            for c in ends {
                p.circle_filled(c, s * 0.2, color);
            }
        }
        Icon::Check => {
            p.add(Shape::line(vec![pt(-0.75, 0.05), pt(-0.2, 0.6), pt(0.8, -0.55)], st));
        }
    }
}

/// Two chevrons, the sign of OpenTMF, in a square of the side `s` around `c`.
pub fn logo(p: &Painter, c: Pos2, s: f32) {
    for (dx, color) in [(-0.24, Color32::from_rgb(141, 114, 255)), (0.24, Color32::WHITE)] {
        let at = |x: f32, y: f32| pos2(c.x + (dx + x) * s, c.y + y * s);
        p.add(Shape::line(vec![at(-0.2, -0.4), at(0.2, 0.0), at(-0.2, 0.4)], Stroke::new(s * 0.17, color)));
    }
}

pub fn activated(ui: &Ui, resp: &Response) -> bool {
    resp.clicked() || (resp.has_focus() && ui.input(|i| i.key_pressed(Key::Enter) || i.key_pressed(Key::Space)))
}

/// Interaction state shared by every clickable control.
#[derive(Clone, Copy)]
struct State {
    enabled: bool,
    hovered: bool,
    pressed: bool,
}

impl State {
    fn of(resp: &Response, enabled: bool) -> Self {
        Self {
            enabled,
            hovered: enabled && resp.hovered(),
            pressed: enabled && resp.is_pointer_button_down_on(),
        }
    }
}

/// Fill, border and text colour of a primary (accent) or secondary control.
fn control_colors(primary: bool, s: State) -> (Color32, Color32, Color32) {
    if !s.enabled {
        return (if primary { SURFACE_ROW } else { Color32::TRANSPARENT }, BORDER, TEXT_MUTED);
    }
    if primary {
        let fill = if s.pressed {
            ACCENT_PRESSED
        } else if s.hovered {
            ACCENT_HOVER
        } else {
            ACCENT
        };
        (fill, fill, Color32::WHITE)
    } else {
        let fill = if s.pressed {
            SURFACE_PRESSED
        } else if s.hovered {
            SURFACE_HOVER
        } else {
            Color32::TRANSPARENT
        };
        (fill, if s.hovered || s.pressed { TEXT_DIM } else { BORDER_STRONG }, TEXT)
    }
}

/// The four button sizes. Width follows the label (with a minimum), so translations never overflow.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BtnSize {
    /// Inside a text field (search "Clear").
    Compact,
    /// Inside setting rows, list rows and status cards.
    Small,
    /// Page-level actions (header, save/reset).
    Regular,
    /// Hero actions on the Play page.
    Large,
}

impl BtnSize {
    fn metrics(self) -> (f32, f32, f32, f32, u8) {
        // (height, font size, horizontal padding, min width, radius)
        match self {
            BtnSize::Compact => (H_COMPACT, ty::SMALL, 10.0, 0.0, R_CONTROL),
            BtnSize::Small => (H_SMALL, ty::CONTROL, 14.0, 64.0, R_CONTROL),
            BtnSize::Regular => (H_REGULAR, ty::CONTROL, 18.0, 96.0, R_CONTROL),
            BtnSize::Large => (H_LARGE, ty::LARGE_BUTTON, 24.0, 150.0, R_ROW),
        }
    }
}

/// Width `button` takes for `label`.
pub fn button_width(ui: &Ui, label: &str, size: BtnSize) -> f32 {
    let (_, fs, pad, min_w, _) = size.metrics();
    let galley = ui.painter().layout_no_wrap(label.to_string(), semi(fs), TEXT);
    (galley.size().x + 2.0 * pad).max(min_w)
}

/// Primary (accent) or secondary button.
pub fn button(ui: &mut Ui, label: &str, size: BtnSize, primary: bool, enabled: bool) -> bool {
    let (h, fs, pad, min_w, rad) = size.metrics();
    let galley = ui.painter().layout_no_wrap(label.to_string(), semi(fs), TEXT);
    let w = (galley.size().x + 2.0 * pad).max(min_w);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let resp = if enabled { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
    let (fill, stroke, tc) = control_colors(primary, State::of(&resp, enabled));
    let p = ui.painter();
    p.rect_filled(rect, r(rad), fill);
    p.rect_stroke(rect, r(rad), Stroke::new(1.0, stroke), StrokeKind::Inside);
    draw_focus_ring(p, rect, rad, resp.has_focus());
    p.galley(rect.center() - galley.size() / 2.0, galley, tc);
    enabled && activated(ui, &resp)
}

/// Secondary button that fills `rect`.
pub fn button_in(ui: &mut Ui, rect: Rect, label: &str, id: impl std::hash::Hash + std::fmt::Debug) -> bool {
    let resp = ui.interact(rect, Id::unique(("button", id)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    let (fill, stroke, tc) = control_colors(false, State::of(&resp, true));
    let word = elided_in(ui, label, semi(ty::CONTROL), tc, rect.width() - 16.0);
    let p = ui.painter();
    p.rect(rect, r(R_CONTROL), fill, Stroke::new(1.0, stroke), StrokeKind::Inside);
    draw_focus_ring(p, rect, R_CONTROL, resp.has_focus());
    p.galley(rect.center() - word.size() / 2.0, word, tc);
    activated(ui, &resp)
}

/// Square button with an arrow to the left.
pub fn back_button(ui: &mut Ui, hint: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(H_SMALL, H_SMALL), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(hint);
    let (fill, stroke, tc) = control_colors(false, State::of(&resp, true));
    let p = ui.painter();
    p.rect(rect, r(R_CONTROL), fill, Stroke::new(1.0, stroke), StrokeKind::Inside);
    draw_focus_ring(p, rect, R_CONTROL, resp.has_focus());
    icon(p, Icon::Back, rect.center(), 8.0, tc);
    activated(ui, &resp)
}

/// One line that ends in "…" where `width` does; `Galley::elided` tells whether it had to.
pub fn elided(ui: &Ui, s: &str, size: f32, color: Color32, width: f32) -> std::sync::Arc<egui::Galley> {
    elided_in(ui, s, font(size), color, width)
}

pub fn elided_in(ui: &Ui, s: &str, font: FontId, color: Color32, width: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(s.to_string(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    ui.painter().layout_job(job)
}

/// Selectable option of several; a selected chip uses the primary colours and cannot be chosen again.
pub fn chip(ui: &mut Ui, label: &str, selected: bool) -> bool {
    tick(ui, label, selected) && !selected
}

/// Looks like [`chip`], goes on and off by itself.
pub fn tick(ui: &mut Ui, label: &str, selected: bool) -> bool {
    let galley = ui.painter().layout_no_wrap(label.to_string(), font(ty::CONTROL), TEXT);
    let size = vec2(galley.size().x + 24.0, H_SMALL);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let s = State::of(&resp, true);
    let (fill, border, tc) = if selected {
        (if s.pressed { ACCENT_PRESSED } else { ACCENT }, ACCENT, Color32::WHITE)
    } else {
        control_colors(false, s)
    };
    let p = ui.painter();
    p.rect_filled(rect, r(R_CONTROL), fill);
    p.rect_stroke(rect, r(R_CONTROL), Stroke::new(1.0, border), StrokeKind::Inside);
    draw_focus_ring(p, rect, R_CONTROL, resp.has_focus());
    p.galley(rect.center() - galley.size() / 2.0, galley, tc);
    activated(ui, &resp)
}

pub const H_TAB: f32 = 30.0;

/// One of several views: a word, the chosen one on a line.
pub fn tab(ui: &mut Ui, label: &str, selected: bool) -> bool {
    let galley = ui.painter().layout_no_wrap(label.to_string(), semi(ty::BODY), TEXT);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x, H_TAB), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let p = ui.painter();
    let color = if selected { Color32::WHITE } else if resp.hovered() { TEXT } else { TEXT_DIM };
    if selected {
        p.hline(rect.x_range(), rect.bottom() - 1.0, Stroke::new(2.0, ACCENT));
    }
    draw_focus_ring(p, rect.expand2(vec2(5.0, 0.0)), R_CONTROL, resp.has_focus());
    p.galley(pos2(rect.left(), rect.top() + (H_TAB - 5.0 - galley.size().y) / 2.0), galley, color);
    activated(ui, &resp) && !selected
}

/// Space between the words of [`tab`].
pub const TAB_GAP: f32 = 26.0;

/// A word that leads somewhere, ending at `right`; its left end and whether it was chosen.
pub fn link_at(ui: &mut Ui, right: Pos2, label: &str, size: f32, id: impl std::hash::Hash + std::fmt::Debug, can: bool) -> (f32, bool) {
    let color = if can { ACCENT_LIGHT } else { TEXT_MUTED };
    let word = ui.painter().layout_no_wrap(label.to_string(), font(size), color);
    let rect = Rect::from_min_size(pos2(right.x - word.size().x, right.y - word.size().y / 2.0), word.size());
    let resp = ui.interact(rect.expand(5.0), Id::unique(("link", id)), if can { Sense::click() } else { Sense::hover() });
    let resp = if can { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
    ui.painter().galley(rect.min, word, color);
    if can && resp.hovered() {
        ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, color));
    }
    draw_focus_ring(ui.painter(), rect.expand(3.0), R_CONTROL, resp.has_focus());
    (rect.left(), can && activated(ui, &resp))
}

/// The same in the flow of a page.
pub fn link(ui: &mut Ui, label: &str) -> bool {
    let word = ui.painter().layout_no_wrap(label.to_string(), font(ty::CONTROL), ACCENT_LIGHT);
    let (rect, resp) = ui.allocate_exact_size(word.size(), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    ui.painter().galley(rect.min, word, ACCENT_LIGHT);
    if resp.hovered() {
        ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, ACCENT_LIGHT));
    }
    draw_focus_ring(ui.painter(), rect.expand(3.0), R_CONTROL, resp.has_focus());
    activated(ui, &resp)
}

pub const TOGGLE: egui::Vec2 = vec2(38.0, 22.0);

pub fn toggle(ui: &mut Ui, value: &mut bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(TOGGLE.x, H_SMALL), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let mut changed = activated(ui, &resp);
    if in_rows(ui, &resp) {
        let dir = keep_side_arrows(ui, &resp);
        changed |= dir != 0.0 && (dir > 0.0) != *value;
    }
    if changed {
        *value = !*value;
    }
    paint_toggle(ui.painter(), Rect::from_center_size(rect.center(), TOGGLE), *value, resp.hovered(), resp.has_focus());
    changed
}

pub fn paint_toggle(p: &Painter, rect: Rect, on: bool, hovered: bool, focused: bool) {
    let round = (rect.height() / 2.0) as u8;
    if on {
        p.rect_filled(rect, r(round), if hovered { ACCENT_HOVER } else { ACCENT });
    } else {
        p.rect_stroke(rect, r(round), Stroke::new(1.0, if hovered { TEXT } else { Color32::from_rgb(131, 134, 141) }), StrokeKind::Inside);
    }
    draw_focus_ring(p, rect, round, focused);
    let x = if on { rect.right() - rect.height() / 2.0 } else { rect.left() + rect.height() / 2.0 };
    p.circle_filled(pos2(x, rect.center().y), rect.height() / 2.0 - 4.0, if on { Color32::WHITE } else { TEXT_DIM });
}

/// On a page of setting rows; its first control takes the focus if an arrow asks for one.
fn in_rows(ui: &Ui, resp: &Response) -> bool {
    let rows: Rows = ui.data(|d| d.get_temp(rows_id())).unwrap_or_default();
    let here = rows.pass == ui.ctx().cumulative_pass_nr();
    if here && rows.wants {
        resp.request_focus();
        ui.data_mut(|d| d.insert_temp(rows_id(), Rows { wants: false, ..rows }));
    }
    here
}

/// Left and right belong to the widget with the focus instead of moving it on.
fn keep_side_arrows(ui: &Ui, resp: &Response) -> f32 {
    in_rows(ui, resp);
    if !resp.has_focus() {
        return 0.0;
    }
    ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, EventFilter { horizontal_arrows: true, ..Default::default() }));
    ui.input(|i| if i.key_pressed(Key::ArrowRight) { 1.0 } else if i.key_pressed(Key::ArrowLeft) { -1.0 } else { 0.0 })
}

pub fn slider(ui: &mut Ui, value: &mut f32, range: (f32, f32), step: f32, width: f32) -> bool {
    let w = width.min(ui.available_width()).max(80.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, H_SMALL), Sense::click_and_drag());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let mut changed = false;
    let track = Rect::from_min_max(
        Pos2::new(rect.left() + 10.0, rect.center().y - 2.0),
        Pos2::new(rect.right() - 10.0, rect.center().y + 2.0),
    );
    if (resp.dragged() || resp.clicked())
        && let Some(pos) = resp.interact_pointer_pos()
    {
        let t = ((pos.x - track.left()) / track.width()).clamp(0.0, 1.0);
        let raw = range.0 + t * (range.1 - range.0);
        let v = ((raw / step).round() * step).clamp(range.0, range.1);
        if (v - *value).abs() > 1e-6 {
            *value = v;
            changed = true;
        }
    }
    let dir = keep_side_arrows(ui, &resp);
    if dir != 0.0 {
        let v = (((*value + dir * step) / step).round() * step).clamp(range.0, range.1);
        if (v - *value).abs() > 1e-6 {
            *value = v;
            changed = true;
        }
    }

    let t = ((*value - range.0) / (range.1 - range.0)).clamp(0.0, 1.0);
    let x = track.left() + t * track.width();
    let p = ui.painter();
    draw_focus_ring(p, rect.shrink2(vec2(2.0, 2.0)), R_CONTROL, resp.has_focus());
    p.rect_filled(track, r(2), BORDER_STRONG);
    p.rect_filled(Rect::from_min_max(track.min, Pos2::new(x, track.bottom())), r(2), ACCENT);
    let knob_r = if resp.hovered() || resp.dragged() || resp.has_focus() { 8.0 } else { 7.0 };
    p.circle_filled(Pos2::new(x, rect.center().y), knob_r, Color32::WHITE);
    if resp.hovered() || resp.has_focus() {
        p.circle_stroke(Pos2::new(x, rect.center().y), knob_r + 1.0, Stroke::new(1.5, ACCENT_LIGHT));
    }
    changed
}

/// One line of control-sized text, as tall as a control so it centres next to buttons and chips.
pub fn control_text(ui: &mut Ui, s: &str, color: Color32) {
    let galley = ui.painter().layout_no_wrap(s.to_string(), font(ty::CONTROL), color);
    let (rect, _) = ui.allocate_exact_size(vec2(galley.size().x, H_SMALL), Sense::hover());
    ui.painter().galley(Pos2::new(rect.left(), rect.center().y - galley.size().y / 2.0), galley, color);
}

/// Slider with its value label in a fixed-width column, so every slider row lines up.
pub fn slider_with_value(ui: &mut Ui, value: &mut f32, range: (f32, f32), step: f32, shown: impl Fn(f32) -> String) -> bool {
    let slider_w = (ui.available_width() - 72.0).clamp(110.0, 230.0);
    let changed = slider(ui, value, range, step, slider_w);
    ui.allocate_ui_with_layout(vec2(60.0, H_SMALL), Layout::left_to_right(Align::Center), |ui| {
        ui.set_width(60.0);
        text(ui, shown(*value), ty::CONTROL, TEXT);
    });
    changed
}

/// A dot in the colour of the state and its word.
pub fn status_badge(ui: &mut Ui, kind: StatusKind, text: &str) {
    let galley = ui.painter().layout_no_wrap(text.to_string(), font(ty::SMALL), TEXT_DIM);
    let (rect, _) = ui.allocate_exact_size(vec2(galley.size().x + 15.0, 24.0), Sense::hover());
    let p = ui.painter();
    p.circle_filled(pos2(rect.left() + 4.0, rect.center().y), 4.0, kind.color());
    p.galley(pos2(rect.left() + 15.0, rect.center().y - galley.size().y / 2.0), galley, TEXT_DIM);
}

/// A part of a page followed by the gap; `add` gets the width.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui, f32) -> R) -> R {
    let out = card_frame(ui, add);
    ui.add_space(CARD_GAP);
    out
}

/// The same without the gap (parts placed side by side).
pub fn card_frame<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui, f32) -> R) -> R {
    let w = ui.available_width().max(120.0);
    ui.vertical(|ui| {
        // Exactly this width; anything wider grows the parent for the next part.
        ui.set_width(w);
        add(ui, w)
    })
    .inner
}

pub fn heading(ui: &mut Ui, title: &str) {
    ui.label(egui::RichText::new(title).font(semi(ty::SECTION)).color(TEXT));
}

pub fn section_card(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    card(ui, |ui, _| {
        heading(ui, title);
        ui.add_space(4.0);
        add(ui);
    });
}

/// Full-width notice (save/launch results, unreadable settings file).
pub fn banner(ui: &mut Ui, tint: Color32, text_color: Color32, msg: &str) {
    notice(ui, tint, |ui, _| _ = text(ui, msg, ty::CONTROL, text_color));
    ui.add_space(12.0);
}

/// Ground of a notice, with a bar in its colour; `add` gets the width inside.
pub fn notice<R>(ui: &mut Ui, tint: Color32, add: impl FnOnce(&mut Ui, f32) -> R) -> R {
    let inner = (ui.available_width() - 30.0).max(120.0);
    let out = egui::Frame::new().fill(SURFACE_ROW).inner_margin(egui::Margin { left: 16, right: 14, top: 10, bottom: 10 }).show(ui, |ui| {
        ui.set_width(inner);
        add(ui, inner)
    });
    let rect = out.response.rect;
    ui.painter().rect_filled(Rect::from_min_size(rect.min, vec2(3.0, rect.height())), CornerRadius::ZERO, tint);
    out.inner
}

/// A row under a hairline; `add` gets the width.
pub fn row<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui, f32) -> R) -> R {
    let w = ui.available_width().max(120.0);
    let out = egui::Frame::new().inner_margin(ROW_AIR).show(ui, |ui| {
        ui.set_width(w);
        add(ui, w)
    });
    ui.painter().hline(out.response.rect.x_range(), out.response.rect.top(), Stroke::new(1.0, BORDER));
    ui.add_space(ROW_GAP);
    out.inner
}

// ---------------------------------------------------------------------------------------- setting rows

/// The row whose explanation and options stand beside the settings.
#[derive(Clone)]
struct Current {
    row: Id,
    title: String,
    text: String,
    options: Vec<String>,
    at: Option<usize>,
    /// Pass in which its row was last drawn.
    pass: u64,
}

/// For the rows of this frame.
#[derive(Clone, Copy, Default)]
struct Rows {
    /// There is a place for the explanations.
    explained: bool,
    /// Where the keyboard focus has just gone.
    focus: Option<Rect>,
    focused: Option<Id>,
    picked: Option<(Id, usize)>,
    /// An arrow was pressed while nothing had the focus: the first control takes it.
    wants: bool,
    pass: u64,
}

fn current_id() -> Id {
    Id::unique("setting-current")
}

fn rows_id() -> Id {
    Id::unique("setting-rows")
}

/// Before the rows of a page. `explained`: [`explanation`] is drawn after them, else their hints appear under the pointer.
pub fn begin_rows(ui: &Ui, explained: bool) {
    let was: Rows = ui.data(|d| d.get_temp(rows_id())).unwrap_or_default();
    let focused = ui.memory(|m| m.focused());
    // Options of an open menu have the focus in a layer of their own.
    let at = focused.filter(|f| Some(*f) != was.focused).and_then(|f| ui.ctx().read_response(f)).filter(|r| r.layer_id == ui.layer_id());
    let pass = ui.ctx().cumulative_pass_nr();
    let wants = focused.is_none() && ui.input(|i| i.key_pressed(Key::ArrowDown) || i.key_pressed(Key::ArrowUp));
    ui.data_mut(|d| {
        d.insert_temp(rows_id(), Rows { wants, pass, explained, focus: at.map(|r| r.rect), focused, picked: was.picked.filter(|_| explained) });
        if d.get_temp::<Current>(current_id()).is_some_and(|c| c.pass + 3 < pass) {
            d.remove::<Current>(current_id());
        }
    });
}

fn setting(ui: &mut Ui, label: &str, hint: Option<&str>, dimmed: bool, options: (&[String], Option<usize>), add: impl FnOnce(&mut Ui)) -> Option<usize> {
    let id = ui.scope_id().with(("setting_row", label));
    let mut rows: Rows = ui.data(|d| d.get_temp(rows_id())).unwrap_or_default();
    let before: egui::Vec2 = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let w = ui.available_width();
    let most = (w * 0.64).max(120.0);
    let room = (w - before.x - 20.0).max(w * 0.34);
    let name = ui.painter().layout(label.to_string(), font(ty::BODY), if dimmed { TEXT_MUTED } else { TEXT }, room);
    let (rect, _) = ui.allocate_exact_size(vec2(w, H_ROW.max(name.size().y + 14.0).max(before.y + 6.0)), Sense::hover());
    // No stop for the keyboard: that is the control.
    let resp = ui.interact(rect, id.with("row"), Sense::CLICK);
    let pass = ui.ctx().cumulative_pass_nr();
    if rows.explained {
        let now: Option<Id> = ui.data(|d| d.get_temp::<Current>(current_id())).map(|c| c.row);
        let focus = rows.focus.is_some_and(|f| rect.contains(f.center()));
        let over = ui.rect_contains_pointer(rect);
        // Passing over other rows on the way to the options changes nothing.
        let rests = over && now != Some(id) && ui.input(|i| i.pointer.velocity().length() < 30.0 && i.pointer.delta() == egui::Vec2::ZERO);
        if over && now != Some(id) {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));
        }
        let pressed = over && ui.input(|i| i.pointer.any_pressed());
        if now.is_none() || now == Some(id) || focus || pressed || rests {
            let c = Current { row: id, title: label.into(), text: hint.unwrap_or_default().into(), options: options.0.to_vec(), at: options.1, pass };
            ui.data_mut(|d| d.insert_temp(current_id(), c));
            let bar = rect.expand2(vec2(12.0, 0.0));
            ui.painter().rect_filled(bar, CornerRadius::ZERO, SURFACE_HOVER);
            ui.painter().rect_filled(Rect::from_min_size(bar.min, vec2(3.0, bar.height())), CornerRadius::ZERO, ACCENT_LIGHT);
        }
        if focus {
            ui.scroll_to_rect(rect, None);
        }
    } else if let Some(hint) = hint {
        resp.on_hover_text(hint);
    }
    ui.painter().hline(rect.x_range(), rect.top(), Stroke::new(1.0, BORDER));
    ui.painter().galley(pos2(rect.left(), rect.center().y - name.size().y / 2.0), name, TEXT);
    // Right-aligned with the size of the frame before.
    let min = pos2(rect.right() - if before.x > 0.0 { before.x.min(most) } else { most }, rect.center().y - before.y / 2.0);
    let layout = Layout::left_to_right(Align::Center).with_main_wrap(true);
    let mut inner = ui.new_child(UiBuilder::new().id_salt(("setting", label)).max_rect(Rect::from_min_size(min, vec2(most, before.y.min(H_SMALL)))).layout(layout));
    inner.spacing_mut().item_spacing = vec2(8.0, 6.0);
    add(&mut inner);
    let size = inner.min_size();
    if (size - before).abs().max_elem() > 0.5 {
        ui.data_mut(|d| d.insert_temp(id, size));
        ui.ctx().request_repaint();
    }
    let picked = rows.picked.filter(|(row, _)| *row == id).map(|(_, i)| i);
    if picked.is_some() {
        rows.picked = None;
        ui.data_mut(|d| d.insert_temp(rows_id(), rows));
    }
    picked
}

/// Setting row: name on the left, controls on the right, both centred. The hint goes to [`explanation`].
pub fn setting_row(ui: &mut Ui, label: &str, hint: Option<&str>, dimmed: bool, add: impl FnOnce(&mut Ui)) {
    setting(ui, label, hint, dimmed, (&[], None), add);
}

/// One of several values: in the row as a list that opens, beside the settings all at once.
pub fn choice_row<T: PartialEq + Clone>(ui: &mut Ui, label: &str, hint: Option<&str>, dimmed: bool, items: &[(T, String)], current: &mut T, other: &str) -> bool {
    let at = items.iter().position(|(v, _)| v == current);
    let names: Vec<String> = items.iter().map(|(_, n)| n.clone()).collect();
    let mut to = None;
    let beside = setting(ui, label, hint, dimmed, (&names, at), |ui| to = choice(ui, label, &names, at, other));
    let Some(i) = to.or(beside).filter(|i| Some(*i) != at && *i < items.len()) else { return false };
    *current = items[i].0.clone();
    true
}

/// The chosen value and an arrow; opens the list. `other`: shown when it is none of them. Left and right take the next one.
fn choice(ui: &mut Ui, id: &str, names: &[String], at: Option<usize>, other: &str) -> Option<usize> {
    let shown = elided_in(ui, at.map_or(other, |i| &names[i]), semi(ty::CONTROL), TEXT, (ui.available_width() - 34.0).max(60.0));
    let (rect, _) = ui.allocate_exact_size(vec2(shown.size().x + 34.0, H_SMALL), Sense::hover());
    let resp = ui.interact(rect, ui.scope_id().with(("choice", id)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let value = at.map_or_else(|| other.to_string(), |i| names[i].clone());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, format!("{id}: {value}")));
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, r(R_CONTROL), SURFACE_PRESSED);
    }
    let y = rect.center().y;
    p.galley(pos2(rect.left() + 8.0, y - shown.size().y / 2.0), shown, TEXT);
    icon(p, Icon::Down, pos2(rect.right() - 11.0, y), 5.5, TEXT_DIM);
    draw_focus_ring(p, rect, R_CONTROL, resp.has_focus());

    let mut to = None;
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    let dir = if open { 0.0 } else { keep_side_arrows(ui, &resp) };
    if dir != 0.0 && !names.is_empty() {
        to = Some(match at {
            Some(i) => i.saturating_add_signed(dir as isize).min(names.len() - 1),
            None => 0,
        });
    }
    egui::Popup::menu(&resp).show(|ui| {
        egui::ScrollArea::vertical().max_height(330.0).show(ui, |ui| {
            for (i, n) in names.iter().enumerate() {
                if ui.selectable_label(at == Some(i), egui::RichText::new(n).font(font(ty::CONTROL))).clicked() {
                    to = Some(i);
                }
            }
        });
    });
    to
}

/// What the current row does and its options, beside the settings.
pub fn explanation(ui: &mut Ui) {
    let Some(c) = ui.data(|d| d.get_temp::<Current>(current_id())) else { return };
    ui.label(egui::RichText::new(&c.title).font(semi(ty::SECTION + 1.0)).color(TEXT));
    if !c.text.is_empty() {
        ui.add_space(4.0);
        text(ui, &c.text, ty::CONTROL, TEXT_DIM);
    }
    // A long list is better read in its menu.
    if !(2..=9).contains(&c.options.len()) {
        return;
    }
    ui.add_space(10.0);
    ui.spacing_mut().item_spacing.y = 0.0;
    for (i, name) in c.options.iter().enumerate() {
        let on = c.at == Some(i);
        let w = ui.available_width();
        let galley = ui.painter().layout(name.clone(), if on { semi(ty::BODY) } else { font(ty::BODY) }, TEXT, w - 30.0);
        let (rect, resp) = ui.allocate_exact_size(vec2(w, 40.0f32.max(galley.size().y + 12.0)), Sense::click());
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, name));
        let at = pos2(rect.left() + 9.0, rect.center().y);
        let p = ui.painter();
        if on {
            p.circle_filled(at, 8.0, ACCENT_LIGHT);
            p.circle_filled(at, 3.0, Color32::BLACK);
        } else {
            p.circle_stroke(at, 7.5, Stroke::new(1.0, if resp.hovered() { TEXT } else { Color32::from_rgb(131, 134, 141) }));
        }
        p.galley(pos2(rect.left() + 30.0, rect.center().y - galley.size().y / 2.0), galley, TEXT);
        draw_focus_ring(p, rect, R_CONTROL, resp.has_focus());
        if activated(ui, &resp) && !on {
            ui.data_mut(|d| {
                let mut rows: Rows = d.get_temp(rows_id()).unwrap_or_default();
                rows.picked = Some((c.row, i));
                d.insert_temp(rows_id(), rows);
            });
            ui.ctx().request_repaint();
        }
    }
}

/// The same in a small window: only the words, in one or two lines.
pub fn explanation_line(ui: &mut Ui, rect: Rect) {
    let Some(c) = ui.data(|d| d.get_temp::<Current>(current_id())).filter(|c| !c.text.is_empty()) else { return };
    let mut job = egui::text::LayoutJob::simple(c.text, font(ty::SMALL), TEXT_DIM, rect.width());
    job.wrap.max_rows = 2;
    let words = ui.painter().layout_job(job);
    ui.painter().galley(pos2(rect.left(), rect.center().y - words.size().y / 2.0), words, TEXT_DIM);
}

/// Binding slot with optional clear button. Returns `(clicked_slot, clicked_clear)`. A slot that is not
/// `editable` (an analogue axis) only shows its input.
pub fn keybind_slot(ui: &mut Ui, label: &str, capturing: bool, empty: bool, editable: bool, width: f32) -> (bool, bool) {
    // The clear button's place stays reserved when there is nothing to clear, so all slots line up.
    let total_w = width;
    let show_clear = editable && !empty && !capturing;
    let slot_w = (total_w - H_SMALL - 4.0).max(60.0);

    let mut bind_clicked = false;
    let mut clear_clicked = false;
    ui.allocate_ui_with_layout(vec2(total_w, H_SMALL), Layout::left_to_right(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let sense = if editable { Sense::click() } else { Sense::hover() };
        let (rect, resp) = ui.allocate_exact_size(vec2(slot_w, H_SMALL), sense);
        let resp = if editable { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
        let s = State::of(&resp, editable);
        let p = ui.painter();
        let fill = if !editable {
            Color32::TRANSPARENT
        } else if capturing {
            ACCENT
        } else if s.pressed {
            SURFACE_PRESSED
        } else if s.hovered {
            SURFACE_HOVER
        } else {
            SURFACE_ROW
        };
        let border = if capturing { ACCENT_LIGHT } else if s.hovered { BORDER_STRONG } else { fill };
        p.rect_filled(rect, r(R_CONTROL), fill);
        p.rect_stroke(rect, r(R_CONTROL), Stroke::new(1.0, border), StrokeKind::Inside);
        draw_focus_ring(p, rect, R_CONTROL, resp.has_focus());
        let tc = if capturing {
            Color32::WHITE
        } else if empty || !editable {
            TEXT_MUTED
        } else {
            TEXT
        };
        p.text(rect.center(), Align2::CENTER_CENTER, label, font(ty::CONTROL), tc);
        bind_clicked = editable && activated(ui, &resp);

        if show_clear {
            let (crect, cresp) = ui.allocate_exact_size(vec2(H_SMALL, H_SMALL), Sense::click());
            let cresp = cresp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(crate::strings::controls::CLEAR_BINDING());
            let cs = State::of(&cresp, true);
            let cp = ui.painter();
            if cs.hovered || cs.pressed {
                cp.rect_filled(crect, r(R_CONTROL), alpha(BAD, if cs.pressed { 64 } else { 40 }));
                cp.rect_stroke(crect, r(R_CONTROL), Stroke::new(1.0, alpha(BAD, 130)), StrokeKind::Inside);
            }
            draw_focus_ring(cp, crect, R_CONTROL, cresp.has_focus());
            icon(cp, Icon::Close, crect.center(), 6.0, if cs.hovered { BAD } else { TEXT_MUTED });
            clear_clicked = activated(ui, &cresp);
        } else {
            ui.add_space(H_SMALL);
        }
    });
    (bind_clicked, clear_clicked)
}

/// Dark ComboBox with the same height, radius and text size as the other controls.
pub fn combo<T: PartialEq>(
    ui: &mut Ui,
    id: &str,
    selected_text: &str,
    width: f32,
    items: impl IntoIterator<Item = (T, String)>,
    current: &mut T,
) -> bool {
    combo_high(ui, id, selected_text, (width, H_SMALL), items, current)
}

pub fn combo_high<T: PartialEq>(
    ui: &mut Ui,
    id: &str,
    selected_text: &str,
    (width, height): (f32, f32),
    items: impl IntoIterator<Item = (T, String)>,
    current: &mut T,
) -> bool {
    let mut changed = false;
    let w = width.min(ui.available_width()).max(100.0);
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = height;
        ui.spacing_mut().button_padding = vec2(12.0, 6.0);
        let r = egui::ComboBox::from_id_salt(id)
            .width(w)
            .selected_text(egui::RichText::new(selected_text).font(font(ty::CONTROL)).color(TEXT))
            .show_ui(ui, |ui| {
                for (val, label) in items {
                    let sel = *current == val;
                    if ui.selectable_label(sel, egui::RichText::new(label).font(font(ty::CONTROL))).clicked() && !sel {
                        *current = val;
                        changed = true;
                    }
                }
            });
        draw_focus_ring(ui.painter(), r.response.rect, R_CONTROL, r.response.has_focus());
    });
    changed
}

/// Single-line text field with the control height, field colour and centred text.
pub fn text_field(ui: &mut Ui, value: &mut String, id: impl std::hash::Hash + std::fmt::Debug, hint: &str, width: f32) -> Response {
    field(ui, value, id, hint, width, H_SMALL)
}

pub fn field(ui: &mut Ui, value: &mut String, id: impl std::hash::Hash + std::fmt::Debug, hint: &str, width: f32, height: f32) -> Response {
    let resp = ui.add(
        egui::TextEdit::singleline(value)
            .id_salt(id)
            .hint_text(hint)
            .font(font(ty::CONTROL))
            .text_color(TEXT)
            .margin(egui::Margin::symmetric(10, 0))
            .align(Align2::LEFT_CENTER)
            .min_size(vec2(width, height))
            .desired_width(width - 20.0),
    );
    draw_focus_ring(ui.painter(), resp.rect, R_CONTROL, resp.has_focus());
    resp
}

/// Truncates long paths in the middle while preserving prefix and final path segment.
pub fn ellipsize_middle(s: &str, max: usize) -> String {
    let len = s.chars().count();
    if len <= max || max < 5 {
        return s.to_string();
    }
    if let Some(sep_byte) = s.rfind(['\\', '/']) {
        let tail = &s[sep_byte..];
        let tail_len = tail.chars().count();
        if tail_len >= 2 && tail_len + 4 <= max {
            let head_budget = max - tail_len - 1;
            let mut head: String = s.chars().take(head_budget).collect();
            if let Some(prev_sep) = head.rfind(['\\', '/'])
                && head[..=prev_sep].chars().count() >= head_budget / 2
            {
                head.truncate(prev_sep + 1);
            }
            return format!("{head}…{tail}");
        }
    }
    let head_len = (max - 1) / 2;
    let tail_len = max - 1 - head_len;
    let head: String = s.chars().take(head_len).collect();
    let tail: String = s.chars().rev().take(tail_len).collect::<Vec<_>>().into_iter().rev().collect();
    format!("{head}…{tail}")
}

/// Truncates long titles from the right.
pub fn ellipsize_right(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let head: String = s.chars().take(max.saturating_sub(1)).collect();
    format!("{head}…")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_with_several_controls_keeps_its_height() {
        let ctx = crate::theme::context();
        let mut heights = Vec::new();
        for _ in 0..12 {
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(420.0, 600.0))), ..Default::default() };
            let mut out = ctx.run_ui(raw, |ui| {
                begin_rows(ui, true);
                let top = ui.cursor().top();
                setting_row(ui, "Connected gamepads", None, false, |ui| {
                    for name in ["First controller", "Second controller"] {
                        status_badge(ui, StatusKind::Good, name);
                    }
                    button(ui, "Search again", BtnSize::Small, false, true);
                });
                heights.push(ui.cursor().top() - top);
            });
            out.textures_delta.clear();
        }
        assert!(heights[11] < 130.0 && (heights[11] - heights[6]).abs() < 0.5, "{heights:?}");
    }

    #[test]
    fn ellipsize_middle_keeps_start_and_tail_segment() {
        let p = r"C:\Program Files (x86)\TmUnitedForever\Packs";
        assert_eq!(ellipsize_middle(p, 60), p);
        let short = ellipsize_middle(p, 36);
        assert!(short.starts_with(r"C:\Program Files (x86)\"), "{short}");
        assert!(short.ends_with(r"\Packs"), "{short}");
        assert!(short.chars().count() <= 36, "{short}");
    }

    #[test]
    fn button_sizes_grow_with_height_and_share_radii() {
        let h: Vec<f32> = [BtnSize::Compact, BtnSize::Small, BtnSize::Regular, BtnSize::Large]
            .iter()
            .map(|s| s.metrics().0)
            .collect();
        assert!(h.windows(2).all(|w| w[0] < w[1]), "{h:?}");
        assert_eq!(BtnSize::Small.metrics().4, BtnSize::Regular.metrics().4);
    }
}
