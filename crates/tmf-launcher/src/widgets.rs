//! Custom painted UI building blocks. Every page draws its buttons, chips, fields, cards and rows through
//! these helpers so sizes, radii, spacing and hover/pressed/focus states stay identical (tokens in `theme`).

use egui::epaint::{Vertex, WHITE_UV};
use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Key, Layout, Mesh, Painter, Pos2, Rect, Response, Sense, Shape,
    Stroke, StrokeKind, Ui, vec2,
};

use crate::theme::{
    ACCENT, ACCENT_HOVER, ACCENT_LIGHT, ACCENT_PRESSED, BAD, BORDER, BORDER_STRONG, CARD_GAP, CARD_PAD, GOOD,
    H_COMPACT, H_LARGE, H_REGULAR, H_SMALL, R_CARD, R_CONTROL, R_ROW, ROW_GAP, ROW_PAD, SURFACE_CARD, SURFACE_FIELD,
    SURFACE_HOVER, SURFACE_PRESSED, SURFACE_ROW, TEXT, TEXT_DIM, TEXT_MUTED, WARN, ty,
};

pub fn r(v: u8) -> CornerRadius {
    CornerRadius::same(v)
}

pub fn font(sz: f32) -> FontId {
    FontId::proportional(sz)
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

fn quad(p: &Painter, rect: Rect, top: Color32, bottom: Color32) {
    let v = |pos, color| Vertex { pos, uv: WHITE_UV, color };
    let mut m = Mesh::default();
    m.vertices = vec![
        v(rect.left_top(), top),
        v(rect.right_top(), top),
        v(rect.right_bottom(), bottom),
        v(rect.left_bottom(), bottom),
    ];
    m.indices = vec![0, 1, 2, 0, 2, 3];
    p.add(Shape::mesh(m));
}

fn glow(p: &Painter, center: Pos2, radius: f32, color: Color32) {
    const STEPS: usize = 16;
    for i in 0..STEPS {
        let t = i as f32 / STEPS as f32;
        p.circle_filled(center, radius * (1.0 - t), alpha(color, 3));
    }
}

/// Calm dark slate-indigo background with subtle ambient glow.
pub fn background(p: &Painter, rect: Rect) {
    quad(p, rect, crate::theme::BG_TOP, crate::theme::BG_BOTTOM);
    glow(p, Pos2::new(rect.left() + 340.0, rect.top() + 140.0), 380.0, ACCENT);
    glow(p, Pos2::new(rect.right() - 220.0, rect.bottom() - 120.0), 320.0, Color32::from_rgb(95, 72, 190));
}

pub fn draw_focus_ring(p: &Painter, rect: Rect, radius: u8, focused: bool) {
    if focused {
        p.rect_stroke(rect.expand(1.5), r(radius.saturating_add(1)), Stroke::new(2.0, ACCENT_LIGHT), StrokeKind::Outside);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Icon {
    Play,
    Graphics,
    Audio,
    Controls,
    Paths,
    Mods,
    Servers,
    Info,
    Power,
    Search,
    Close,
    Back,
    Forward,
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
        Icon::Graphics => {
            for (y, x) in [(-0.55, -0.35), (0.0, 0.4), (0.55, -0.1)] {
                p.line_segment([pt(-0.9, y), pt(0.9, y)], st);
                p.circle_filled(pt(x, y), s * 0.22, color);
            }
        }
        Icon::Audio => {
            p.add(Shape::convex_polygon(
                vec![pt(-0.8, -0.3), pt(-0.35, -0.3), pt(0.15, -0.75), pt(0.15, 0.75), pt(-0.35, 0.3), pt(-0.8, 0.3)],
                color,
                Stroke::NONE,
            ));
            let arc = |r_scale: f32| {
                let pts: Vec<Pos2> = (-4..=4)
                    .map(|i| {
                        let a = (i as f32 / 4.0) * 0.9;
                        pt(0.2 + r_scale * a.cos(), r_scale * a.sin())
                    })
                    .collect();
                p.add(Shape::line(pts, st));
            };
            arc(0.45);
            arc(0.78);
        }
        Icon::Controls => {
            p.rect_stroke(Rect::from_min_max(pt(-0.95, -0.55), pt(0.95, 0.55)), r(4), st, StrokeKind::Inside);
            p.line_segment([pt(-0.55, -0.2), pt(-0.55, 0.2)], st);
            p.line_segment([pt(-0.75, 0.0), pt(-0.35, 0.0)], st);
            p.circle_filled(pt(0.42, -0.14), s * 0.14, color);
            p.circle_filled(pt(0.65, 0.14), s * 0.14, color);
        }
        Icon::Paths => {
            p.add(Shape::line(
                vec![pt(-0.9, 0.7), pt(-0.9, -0.65), pt(-0.2, -0.65), pt(0.05, -0.35), pt(0.9, -0.35), pt(0.9, 0.7), pt(-0.9, 0.7)],
                st,
            ));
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
        Icon::Info => {
            p.circle_stroke(c, s * 0.9, st);
            p.circle_filled(pt(0.0, -0.42), s * 0.12, color);
            p.line_segment([pt(0.0, -0.1), pt(0.0, 0.52)], st);
        }
        Icon::Power => {
            let pts: Vec<Pos2> = (0..=36)
                .map(|i| {
                    let a = (38.0 + 284.0 * i as f32 / 36.0).to_radians();
                    pt(0.82 * a.sin(), -0.82 * a.cos())
                })
                .collect();
            p.add(Shape::line(pts, st));
            p.line_segment([pt(0.0, -0.95), pt(0.0, -0.1)], st);
        }
        Icon::Search => {
            p.circle_stroke(pt(-0.18, -0.18), s * 0.55, st);
            p.line_segment([pt(0.24, 0.24), pt(0.85, 0.85)], st);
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

/// Custom geometric OpenTMF emblem (two forward speed chevrons).
pub fn logo(p: &Painter, rect: Rect) {
    let rad = (rect.width() * 0.24) as u8;
    p.rect_filled(rect, r(rad), Color32::from_rgb(28, 24, 58));
    p.rect_stroke(rect, r(rad), Stroke::new(1.5, ACCENT), StrokeKind::Inside);
    let c = rect.center();
    let u = rect.width() * 0.2;
    for (dx, col) in [(-0.5, ACCENT_LIGHT), (0.45, Color32::WHITE)] {
        let st = Stroke::new((rect.width() * 0.09).max(1.8), col);
        p.add(Shape::line(
            vec![
                Pos2::new(c.x + (dx - 0.45) * u, c.y - u),
                Pos2::new(c.x + (dx + 0.45) * u, c.y),
                Pos2::new(c.x + (dx - 0.45) * u, c.y + u),
            ],
            st,
        ));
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
        return (alpha(SURFACE_ROW, 140), BORDER, TEXT_MUTED);
    }
    if primary {
        let fill = if s.pressed {
            ACCENT_PRESSED
        } else if s.hovered {
            ACCENT_HOVER
        } else {
            ACCENT
        };
        (fill, alpha(ACCENT_LIGHT, 140), Color32::WHITE)
    } else {
        let fill = if s.pressed {
            SURFACE_PRESSED
        } else if s.hovered {
            SURFACE_HOVER
        } else {
            SURFACE_ROW
        };
        (fill, if s.hovered || s.pressed { BORDER_STRONG } else { BORDER }, TEXT)
    }
}

pub fn nav_item(ui: &mut Ui, kind: Icon, label: &str, shortcut: &str, selected: bool) -> bool {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 42.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let s = State::of(&resp, true);
    let p = ui.painter();

    let fill = if selected {
        alpha(ACCENT, 58)
    } else if s.pressed {
        SURFACE_PRESSED
    } else if s.hovered {
        SURFACE_HOVER
    } else {
        Color32::TRANSPARENT
    };
    let border = if selected {
        Stroke::new(1.0, alpha(ACCENT_LIGHT, 110))
    } else if s.hovered {
        Stroke::new(1.0, BORDER)
    } else {
        Stroke::NONE
    };
    p.rect_filled(rect, r(R_ROW), fill);
    if border != Stroke::NONE {
        p.rect_stroke(rect, r(R_ROW), border, StrokeKind::Inside);
    }
    if selected {
        let bar = Rect::from_min_size(Pos2::new(rect.left() + 4.0, rect.top() + 9.0), vec2(3.5, rect.height() - 18.0));
        p.rect_filled(bar, r(2), ACCENT_LIGHT);
    }
    draw_focus_ring(p, rect, R_ROW, resp.has_focus());

    let col = if selected { Color32::WHITE } else if s.hovered { TEXT } else { TEXT_DIM };
    icon(p, kind, Pos2::new(rect.left() + 24.0, rect.center().y), 8.5, col);
    p.text(Pos2::new(rect.left() + 44.0, rect.center().y), Align2::LEFT_CENTER, label, font(ty::NAV), col);
    if !shortcut.is_empty() {
        p.text(Pos2::new(rect.right() - 12.0, rect.center().y), Align2::RIGHT_CENTER, shortcut, font(ty::MICRO), TEXT_MUTED);
    }
    activated(ui, &resp)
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
            BtnSize::Compact => (H_COMPACT, ty::SMALL, 10.0, 0.0, R_CONTROL - 2),
            BtnSize::Small => (H_SMALL, ty::CONTROL, 14.0, 84.0, R_CONTROL),
            BtnSize::Regular => (H_REGULAR, ty::CONTROL, 16.0, 110.0, R_CONTROL),
            BtnSize::Large => (H_LARGE, ty::LARGE_BUTTON, 22.0, 150.0, R_ROW),
        }
    }
}

/// Width `button` takes for `label`.
pub fn button_width(ui: &Ui, label: &str, size: BtnSize) -> f32 {
    let (_, fs, pad, min_w, _) = size.metrics();
    let galley = ui.painter().layout_no_wrap(label.to_string(), font(fs), TEXT);
    (galley.size().x + 2.0 * pad).max(min_w)
}

/// Primary (accent) or secondary button.
pub fn button(ui: &mut Ui, label: &str, size: BtnSize, primary: bool, enabled: bool) -> bool {
    let (h, fs, pad, min_w, rad) = size.metrics();
    let galley = ui.painter().layout_no_wrap(label.to_string(), font(fs), TEXT);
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
    let mut job = egui::text::LayoutJob::simple_singleline(s.to_string(), font(size), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    ui.painter().layout_job(job)
}

/// The large primary "Play" button with its icon; same height and radius as `BtnSize::Large`.
pub fn play_button(ui: &mut Ui, label: &str, enabled: bool) -> bool {
    let galley = ui.painter().layout_no_wrap(label.to_string(), font(ty::PLAY), TEXT);
    let w = (galley.size().x + 86.0).max(190.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, H_LARGE), Sense::click());
    let resp = if enabled { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
    let (fill, stroke, tc) = control_colors(true, State::of(&resp, enabled));
    let fill = if enabled { fill } else { Color32::from_rgb(60, 56, 92) };
    let tc = if enabled { tc } else { TEXT_DIM };
    let p = ui.painter();
    p.rect_filled(rect, r(R_ROW), fill);
    p.rect_stroke(rect, r(R_ROW), Stroke::new(1.0, stroke), StrokeKind::Inside);
    draw_focus_ring(p, rect, R_ROW, resp.has_focus());
    let content_w = 20.0 + 14.0 + galley.size().x;
    let x0 = rect.center().x - content_w / 2.0;
    icon(p, Icon::Play, Pos2::new(x0 + 8.0, rect.center().y), 10.0, tc);
    p.galley(Pos2::new(x0 + 34.0, rect.center().y - galley.size().y / 2.0), galley, tc);
    enabled && activated(ui, &resp)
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
        (alpha(ACCENT, if s.pressed { 110 } else { 140 }), ACCENT_LIGHT, Color32::WHITE)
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

pub const H_TAB: f32 = H_REGULAR;

/// One of several views of a page: a word on a line, the chosen one underlined.
pub fn tab(ui: &mut Ui, label: &str, selected: bool) -> bool {
    let galley = ui.painter().layout_no_wrap(label.to_string(), font(ty::BODY), TEXT);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 20.0, H_TAB), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let p = ui.painter();
    let color = if selected { Color32::WHITE } else if resp.hovered() { TEXT } else { TEXT_DIM };
    let line = if selected { Stroke::new(2.0, ACCENT_LIGHT) } else { Stroke::new(1.0, BORDER) };
    p.hline(rect.x_range(), rect.bottom() - line.width / 2.0, line);
    draw_focus_ring(p, rect.shrink(2.0), R_CONTROL, resp.has_focus());
    p.galley(rect.center() - galley.size() / 2.0, galley, color);
    activated(ui, &resp) && !selected
}

pub fn toggle(ui: &mut Ui, value: &mut bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(50.0, 28.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let mut changed = false;
    if activated(ui, &resp) {
        *value = !*value;
        changed = true;
    }
    let s = State::of(&resp, true);
    let p = ui.painter();
    let fill = if *value {
        if s.pressed {
            ACCENT_PRESSED
        } else if s.hovered {
            ACCENT_HOVER
        } else {
            ACCENT
        }
    } else if s.hovered {
        Color32::from_white_alpha(52)
    } else {
        Color32::from_white_alpha(34)
    };
    p.rect_filled(rect, r(14), fill);
    p.rect_stroke(rect, r(14), Stroke::new(1.0, if *value { ACCENT_LIGHT } else { BORDER }), StrokeKind::Inside);
    draw_focus_ring(p, rect, 14, resp.has_focus());
    let x = if *value { rect.right() - 14.0 } else { rect.left() + 14.0 };
    p.circle_filled(Pos2::new(x, rect.center().y), 10.0, Color32::WHITE);
    changed
}

pub fn slider(ui: &mut Ui, value: &mut f32, range: (f32, f32), step: f32, width: f32) -> bool {
    let w = width.min(ui.available_width()).max(80.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, H_SMALL), Sense::click_and_drag());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let mut changed = false;
    let track = Rect::from_min_max(
        Pos2::new(rect.left() + 10.0, rect.center().y - 3.0),
        Pos2::new(rect.right() - 10.0, rect.center().y + 3.0),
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
    if resp.has_focus() {
        let dir = ui.input(|i| {
            if i.key_pressed(Key::ArrowRight) {
                1.0
            } else if i.key_pressed(Key::ArrowLeft) {
                -1.0
            } else {
                0.0
            }
        });
        if dir != 0.0 {
            let v = ((*value + dir * step) / step).round() * step;
            let v = v.clamp(range.0, range.1);
            if (v - *value).abs() > 1e-6 {
                *value = v;
                changed = true;
            }
        }
    }

    let t = ((*value - range.0) / (range.1 - range.0)).clamp(0.0, 1.0);
    let x = track.left() + t * track.width();
    let p = ui.painter();
    draw_focus_ring(p, rect.shrink2(vec2(2.0, 2.0)), R_CONTROL, resp.has_focus());
    p.rect_filled(track, r(3), Color32::from_white_alpha(38));
    p.rect_filled(Rect::from_min_max(track.min, Pos2::new(x, track.bottom())), r(3), ACCENT);
    let knob_r = if resp.hovered() || resp.dragged() || resp.has_focus() { 10.0 } else { 8.5 };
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

pub fn status_badge(ui: &mut Ui, kind: StatusKind, text: &str) {
    let col = kind.color();
    let galley = ui.painter().layout_no_wrap(text.to_string(), font(ty::SMALL), col);
    let size = vec2(galley.size().x + 26.0, 24.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, r(12), alpha(col, 26));
    p.rect_stroke(rect, r(12), Stroke::new(1.0, alpha(col, 100)), StrokeKind::Inside);
    p.circle_filled(Pos2::new(rect.left() + 11.0, rect.center().y), 3.5, col);
    p.galley(Pos2::new(rect.left() + 19.0, rect.center().y - galley.size().y / 2.0), galley, col);
}

/// Card frame followed by the card gap; `add` gets the inner width.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui, f32) -> R) -> R {
    let out = card_frame(ui, add);
    ui.add_space(CARD_GAP);
    out
}

/// Card frame without the trailing gap (cards placed side by side).
pub fn card_frame<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui, f32) -> R) -> R {
    let card_w = ui.available_width();
    let inner_w = (card_w - (CARD_PAD.leftf() + CARD_PAD.rightf()) - 2.0).max(120.0);
    egui::Frame::new()
        .fill(SURFACE_CARD)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(r(R_CARD))
        .inner_margin(CARD_PAD)
        .show(ui, |ui| {
            // Exactly the outer width; anything wider grows the parent for the next card.
            ui.set_width(inner_w);
            add(ui, inner_w)
        })
        .inner
}

pub fn section_card(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    card(ui, |ui, _| {
        ui.label(egui::RichText::new(title).font(font(ty::SMALL)).color(ACCENT_LIGHT).strong());
        ui.add_space(6.0);
        add(ui);
    });
}

/// Full-width coloured notice (save/launch results, unreadable settings file).
pub fn banner(ui: &mut Ui, tint: Color32, text_color: Color32, msg: &str) {
    let w = ui.available_width();
    egui::Frame::new()
        .fill(alpha(tint, 22))
        .stroke(Stroke::new(1.0, alpha(tint, 95)))
        .corner_radius(r(R_ROW))
        .inner_margin(ROW_PAD)
        .show(ui, |ui| {
            ui.set_width(w - (ROW_PAD.leftf() + ROW_PAD.rightf()) - 2.0);
            text(ui, msg, ty::CONTROL, text_color);
        });
    ui.add_space(CARD_GAP);
}

/// Row frame inside a card; `add` gets the inner width. Followed by the row gap.
pub fn row<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui, f32) -> R) -> R {
    let outer_w = ui.available_width();
    let inner_w = (outer_w - (ROW_PAD.leftf() + ROW_PAD.rightf()) - 2.0).max(120.0);
    let out = egui::Frame::new()
        .fill(SURFACE_ROW)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(r(R_ROW))
        .inner_margin(ROW_PAD)
        .show(ui, |ui| {
            ui.set_width(inner_w);
            add(ui, inner_w)
        })
        .inner;
    ui.add_space(ROW_GAP);
    out
}

/// Setting row: label + optional hint on the left, controls on the right, both vertically centred
/// (heights from the previous frame, so a one-line label sits level with a 32 px control).
pub fn setting_row(ui: &mut Ui, label: &str, hint: Option<&str>, dimmed: bool, add: impl FnOnce(&mut Ui)) {
    let col = if dimmed { TEXT_DIM } else { TEXT };
    let id = ui.scope_id().with(("setting_row", label));
    let (prev_l, prev_r): (f32, f32) = ui.data(|d| d.get_temp(id)).unwrap_or((0.0, 0.0));
    let h = prev_l.max(prev_r);
    let measured = row(ui, |ui, total_w| {
        let gap = 12.0;
        let left_w = (total_w * 0.42).clamp(160.0, 360.0).min((total_w - gap - 120.0).max(100.0));
        let right_w = (total_w - left_w - gap).max(100.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let l = ui
                .allocate_ui_with_layout(vec2(left_w, 0.0), Layout::top_down(Align::LEFT), |ui| {
                    ui.set_width(left_w);
                    ui.add_space(((h - prev_l) / 2.0).max(0.0));
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        text(ui, label, ty::BODY, col);
                        if let Some(hint) = hint {
                            text(ui, hint, ty::SMALL, TEXT_DIM);
                        }
                    })
                    .response
                    .rect
                    .height()
                })
                .inner;
            let r = ui
                .allocate_ui_with_layout(vec2(right_w, 0.0), Layout::top_down(Align::LEFT), |ui| {
                    ui.set_width(right_w);
                    ui.add_space(((h - prev_r) / 2.0).max(0.0));
                    ui.with_layout(Layout::left_to_right(Align::Center).with_main_wrap(true), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.set_width(right_w);
                        add(ui);
                    })
                    .response
                    .rect
                    .height()
                })
                .inner;
            (l, r)
        })
        .inner
    });
    if measured != (prev_l, prev_r) {
        ui.data_mut(|d| d.insert_temp(id, measured));
        ui.ctx().request_repaint();
    }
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
            alpha(SURFACE_FIELD, 120)
        } else if capturing {
            alpha(ACCENT, 130)
        } else if s.pressed {
            SURFACE_PRESSED
        } else if s.hovered {
            SURFACE_HOVER
        } else {
            SURFACE_FIELD
        };
        let border = if capturing { ACCENT_LIGHT } else if s.hovered { BORDER_STRONG } else { BORDER };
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
            } else {
                cp.rect_filled(crect, r(R_CONTROL), SURFACE_FIELD);
                cp.rect_stroke(crect, r(R_CONTROL), Stroke::new(1.0, BORDER), StrokeKind::Inside);
            }
            draw_focus_ring(cp, crect, R_CONTROL, cresp.has_focus());
            icon(cp, Icon::Close, crect.center(), 6.0, if cs.hovered { BAD } else { TEXT_DIM });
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
    let mut changed = false;
    let w = width.min(ui.available_width()).max(100.0);
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = H_SMALL;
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
    let resp = ui.add(
        egui::TextEdit::singleline(value)
            .id_salt(id)
            .hint_text(hint)
            .font(font(ty::CONTROL))
            .text_color(TEXT)
            .margin(egui::Margin::symmetric(10, 0))
            .align(Align2::LEFT_CENTER)
            .min_size(vec2(width, H_SMALL))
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
