//! Shared drawing helpers and menu widgets (all usable with keyboard and gamepad).

use egui::epaint::text::TextWrapping;
use egui::text::{LayoutJob, TextFormat};
use egui::{Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, vec2};

use crate::colorcode::{self, Span};
use crate::input::{InputDevice, NavKey};

// ---------------------------------------------------------------- Colours

pub const ACCENT: Color32 = Color32::from_rgb(47, 190, 255);
pub const ACCENT_DIM: Color32 = Color32::from_rgb(30, 100, 140);
pub const TEXT: Color32 = Color32::from_rgb(236, 240, 246);
pub const TEXT_DIM: Color32 = Color32::from_rgb(150, 160, 175);
pub const PANEL: Color32 = Color32::from_rgba_premultiplied(8, 12, 20, 205);
pub const PANEL_LIGHT: Color32 = Color32::from_rgba_premultiplied(24, 32, 46, 215);
pub const GOOD: Color32 = Color32::from_rgb(70, 225, 110);
pub const BAD: Color32 = Color32::from_rgb(255, 80, 70);
pub const GOLD: Color32 = Color32::from_rgb(255, 205, 50);

pub fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

pub fn alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

pub fn radius(r: u8) -> CornerRadius {
    CornerRadius::same(r)
}

pub fn font(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}

// ---------------------------------------------------------------- Navigation

/// Result for an entry after `Nav::item`.
#[derive(Clone, Copy, Default)]
pub struct Item {
    pub focused: bool,
    pub clicked: bool,
    pub confirm: bool,
    pub left: bool,
    pub right: bool,
}

impl Item {
    pub fn activated(&self) -> bool {
        self.clicked || self.confirm
    }
}

/// Focus over a list of similar entries (up/down, mouse hover, confirm).
/// Entries register themselves frame by frame in order; the count of the previous frame bounds the focus.
#[derive(Default)]
pub struct Nav {
    pub focus: usize,
    count: usize,
    idx: usize,
    queue: Vec<NavKey>,
    pub pointer_moved: bool,
    /// The focus was moved by key/pad this frame (-> scroll into the visible area).
    pub moved_by_key: bool,
}

impl Nav {
    pub fn begin(&mut self, keys: &[NavKey], pointer_moved: bool, vertical: bool) {
        self.queue.clear();
        self.queue.extend_from_slice(keys);
        self.pointer_moved = pointer_moved;
        self.moved_by_key = false;
        self.idx = 0;
        if vertical && self.count > 0 {
            let n = self.count;
            let mut f = self.focus.min(n - 1);
            self.queue.retain(|k| match k {
                NavKey::Up => {
                    f = if f == 0 { n - 1 } else { f - 1 };
                    self.moved_by_key = true;
                    false
                }
                NavKey::Down => {
                    f = (f + 1) % n;
                    self.moved_by_key = true;
                    false
                }
                NavKey::Home => {
                    f = 0;
                    self.moved_by_key = true;
                    false
                }
                NavKey::End => {
                    f = n - 1;
                    self.moved_by_key = true;
                    false
                }
                _ => true,
            });
            self.focus = f;
        }
    }

    pub fn end(&mut self) {
        self.count = self.idx;
        if self.count > 0 {
            self.focus = self.focus.min(self.count - 1);
        }
    }

    pub fn reset(&mut self) {
        self.focus = 0;
        self.count = 0;
        self.idx = 0;
        self.queue.clear();
    }

    /// Consumes the first occurrence of the key.
    pub fn take(&mut self, k: NavKey) -> bool {
        if let Some(p) = self.queue.iter().position(|x| *x == k) {
            self.queue.remove(p);
            true
        } else {
            false
        }
    }

    /// All remaining keys (for screens with their own selection).
    pub fn keys(&self) -> &[NavKey] {
        &self.queue
    }

    pub fn item(&mut self, resp: &Response) -> Item {
        let i = self.idx;
        self.idx += 1;
        if resp.hovered() && self.pointer_moved {
            self.focus = i;
        }
        let focused = self.focus == i;
        let mut it = Item { focused, clicked: resp.clicked(), ..Item::default() };
        if focused {
            if resp.clicked() || resp.dragged() {
                // Click/drag on an entry confirms the focus.
            }
            it.confirm = self.take(NavKey::Confirm);
            it.left = self.take(NavKey::Left);
            it.right = self.take(NavKey::Right);
        }
        it
    }
}

// ---------------------------------------------------------------- Text

pub fn shadow_text(p: &Painter, pos: Pos2, anchor: Align2, text: &str, font: FontId, color: Color32) -> Rect {
    shadow_text_c(p, pos, anchor, text, font, color, Color32::from_black_alpha(170))
}

/// Text with a shadow in a freely chosen shadow colour. One layout, painted twice (halves the layout work in the HUD).
pub fn shadow_text_c(p: &Painter, pos: Pos2, anchor: Align2, text: &str, font: FontId, color: Color32, shadow: Color32) -> Rect {
    let off = (font.size / 40.0).clamp(1.0, 3.0);
    let galley = p.layout_no_wrap(text.to_string(), font, color);
    let rect = anchor.anchor_size(pos, galley.size());
    p.galley_with_override_text_color(rect.min + vec2(off, off), galley.clone(), shadow);
    p.galley(rect.min, galley, color);
    rect
}

/// Layout job for a name with TM colour codes.
pub fn name_job(spans: &[Span], size: f32, default: Color32, max_width: f32) -> LayoutJob {
    let mut job = LayoutJob {
        wrap: TextWrapping { max_width, max_rows: 1, break_anywhere: true, overflow_character: Some('\u{2026}') },
        ..Default::default()
    };
    for s in spans {
        let color = s.color.map_or(default, |c| rgb(colorcode::readable(c)));
        let spacing = if s.wide {
            size * 0.12
        } else if s.narrow {
            -size * 0.05
        } else {
            0.0
        };
        job.append(
            &s.text,
            0.0,
            TextFormat { font_id: font(size), color, italics: s.italic, extra_letter_spacing: spacing, ..Default::default() },
        );
    }
    job
}

/// Draws a name left-aligned, vertically centred around `y_center`.
pub fn paint_name(p: &Painter, spans: &[Span], pos_left: f32, y_center: f32, size: f32, default: Color32, max_width: f32) {
    let galley = p.layout_job(name_job(spans, size, default, max_width));
    let h = galley.size().y;
    p.galley(Pos2::new(pos_left, y_center - h / 2.0), galley, default);
}

// ---------------------------------------------------------------- Shapes

pub fn panel(p: &Painter, rect: Rect) {
    p.rect_filled(rect, radius(10), PANEL);
    p.rect_stroke(rect, radius(10), Stroke::new(1.0, Color32::from_white_alpha(28)), StrokeKind::Inside);
}

#[derive(Clone, Copy)]
pub enum Dir {
    Up,
    Down,
    Left,
    Right,
}

/// Filled triangle (the bundled fonts have no arrow glyphs).
pub fn triangle(p: &Painter, c: Pos2, r: f32, dir: Dir, color: Color32) {
    let pts = match dir {
        Dir::Up => [c + vec2(0.0, -r), c + vec2(r, r * 0.8), c + vec2(-r, r * 0.8)],
        Dir::Down => [c + vec2(0.0, r), c + vec2(-r, -r * 0.8), c + vec2(r, -r * 0.8)],
        Dir::Left => [c + vec2(-r, 0.0), c + vec2(r * 0.8, -r), c + vec2(r * 0.8, r)],
        Dir::Right => [c + vec2(r, 0.0), c + vec2(-r * 0.8, r), c + vec2(-r * 0.8, -r)],
    };
    p.add(egui::Shape::convex_polygon(pts.to_vec(), color, Stroke::NONE));
}

pub fn medal_dot(p: &Painter, center: Pos2, r: f32, color: Color32, filled: bool) {
    if filled {
        p.circle_filled(center, r, color);
        p.circle_stroke(center, r, Stroke::new(1.0, Color32::from_black_alpha(120)));
    } else {
        p.circle_stroke(center, r, Stroke::new(1.5, alpha(color, 120)));
    }
}

// ---------------------------------------------------------------- Widgets

pub const BTN_H: f32 = 58.0;

/// Large menu button. Returns `true` on activation.
pub fn menu_button(ui: &mut Ui, nav: &mut Nav, label: &str, size: Vec2) -> bool {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let it = nav.item(&resp);
    let p = ui.painter();
    let (fill, text) = if it.focused { (ACCENT, Color32::from_rgb(4, 16, 28)) } else { (PANEL_LIGHT, TEXT) };
    p.rect_filled(rect, radius(8), fill);
    if it.focused {
        p.rect_stroke(rect.expand(3.0), radius(10), Stroke::new(2.0, alpha(ACCENT, 110)), StrokeKind::Outside);
    }
    p.text(rect.center(), Align2::CENTER_CENTER, label, font(26.0), text);
    if it.focused && nav.moved_by_key {
        ui.scroll_to_rect(rect, None);
    }
    it.activated()
}

/// Small button (chips, sorting). `selected` highlights it.
pub fn chip(ui: &mut Ui, label: &str, selected: bool, color: Color32, height: f32) -> Response {
    let galley = ui.painter().layout_no_wrap(label.to_string(), font(height * 0.45), TEXT);
    let size = vec2(galley.size().x + height * 0.9, height);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let p = ui.painter();
    let hover = resp.hovered();
    let fill = if selected { alpha(color, 70) } else if hover { Color32::from_white_alpha(22) } else { Color32::from_white_alpha(10) };
    p.rect_filled(rect, radius((height / 2.0) as u8), fill);
    p.rect_stroke(
        rect,
        radius((height / 2.0) as u8),
        Stroke::new(1.5, if selected { color } else { Color32::from_white_alpha(30) }),
        StrokeKind::Inside,
    );
    p.galley(rect.center() - galley.size() / 2.0, galley, TEXT);
    resp
}

/// Row for settings: label on the left, value area on the right. Returns rectangle, response and item.
fn setting_row(ui: &mut Ui, nav: &mut Nav, label: &str) -> (Rect, Rect, Response, Item) {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 50.0), Sense::click_and_drag());
    let it = nav.item(&resp);
    let p = ui.painter();
    if it.focused {
        p.rect_filled(rect, radius(8), alpha(ACCENT, 38));
        p.rect_stroke(rect, radius(8), Stroke::new(1.5, alpha(ACCENT, 160)), StrokeKind::Inside);
    } else {
        p.rect_filled(rect, radius(8), Color32::from_white_alpha(8));
    }
    p.text(rect.left_center() + vec2(18.0, 0.0), Align2::LEFT_CENTER, label, font(22.0), TEXT);
    let value = Rect::from_min_max(Pos2::new(rect.left() + rect.width() * 0.46, rect.top()), Pos2::new(rect.right() - 14.0, rect.bottom()));
    if it.focused && nav.moved_by_key {
        ui.scroll_to_rect(rect, None);
    }
    (rect, value, resp, it)
}

/// Selection row with arrows. Returns -1 (back), 0, +1 (forward).
pub fn select_row(ui: &mut Ui, nav: &mut Nav, label: &str, value_text: &str, note: Option<&str>) -> i32 {
    let (_, value, resp, it) = setting_row(ui, nav, label);
    let p = ui.painter();
    let c = value.center();
    p.text(c, Align2::CENTER_CENTER, value_text, font(22.0), if it.focused { Color32::WHITE } else { TEXT });
    let arrow = if it.focused { ACCENT } else { TEXT_DIM };
    triangle(p, Pos2::new(value.left() + 14.0, c.y), 7.0, Dir::Left, arrow);
    triangle(p, Pos2::new(value.right() - 14.0, c.y), 7.0, Dir::Right, arrow);
    if let Some(n) = note {
        p.text(Pos2::new(value.left() - 12.0, c.y), Align2::RIGHT_CENTER, n, font(15.0), TEXT_DIM);
    }
    let mut d = 0;
    if it.left {
        d = -1;
    } else if it.right || it.confirm {
        d = 1;
    }
    if resp.clicked()
        && let Some(pos) = resp.interact_pointer_pos() {
            d = if pos.x < value.center().x { -1 } else { 1 };
        }
    d
}

pub fn toggle_row(ui: &mut Ui, nav: &mut Nav, label: &str, value: &mut bool, note: Option<&str>) {
    let (_, value_rect, resp, it) = setting_row(ui, nav, label);
    if it.left || it.right || it.confirm || resp.clicked() {
        *value = !*value;
    }
    let p = ui.painter();
    let pill = Rect::from_center_size(Pos2::new(value_rect.right() - 40.0, value_rect.center().y), vec2(70.0, 30.0));
    p.rect_filled(pill, radius(15), if *value { alpha(GOOD, 200) } else { Color32::from_white_alpha(30) });
    let knob_x = if *value { pill.right() - 15.0 } else { pill.left() + 15.0 };
    p.circle_filled(Pos2::new(knob_x, pill.center().y), 11.0, Color32::WHITE);
    p.text(
        Pos2::new(pill.left() - 14.0, pill.center().y),
        Align2::RIGHT_CENTER,
        if *value { "On" } else { "Off" },
        font(20.0),
        TEXT,
    );
    if let Some(n) = note {
        p.text(Pos2::new(value_rect.left(), value_rect.center().y), Align2::LEFT_CENTER, n, font(15.0), TEXT_DIM);
    }
}

/// Slider: `step` for keys/pad; dragging with the mouse also snaps to `step`.
pub fn slider_row(ui: &mut Ui, nav: &mut Nav, label: &str, value: &mut f32, range: (f32, f32), step: f32, fmt: impl Fn(f32) -> String) {
    let (_, value_rect, resp, it) = setting_row(ui, nav, label);
    if it.left {
        *value -= step;
    }
    if it.right {
        *value += step;
    }
    let track = Rect::from_min_max(
        Pos2::new(value_rect.left() + 10.0, value_rect.center().y - 4.0),
        Pos2::new(value_rect.right() - 110.0, value_rect.center().y + 4.0),
    );
    if (resp.dragged() || resp.clicked())
        && let Some(pos) = resp.interact_pointer_pos() {
            let t = ((pos.x - track.left()) / track.width()).clamp(0.0, 1.0);
            let v = range.0 + t * (range.1 - range.0);
            *value = (v / step).round() * step;
        }
    *value = value.clamp(range.0, range.1);
    // Remove floating-point noise (0.30000001 -> 0.3).
    *value = (*value / step).round() * step;
    let t = ((*value - range.0) / (range.1 - range.0)).clamp(0.0, 1.0);
    let p = ui.painter();
    p.rect_filled(track, radius(4), Color32::from_white_alpha(30));
    let fill = Rect::from_min_max(track.min, Pos2::new(track.left() + track.width() * t, track.bottom()));
    p.rect_filled(fill, radius(4), if it.focused { ACCENT } else { ACCENT_DIM });
    p.circle_filled(Pos2::new(fill.right(), track.center().y), 10.0, Color32::WHITE);
    p.text(Pos2::new(value_rect.right(), value_rect.center().y), Align2::RIGHT_CENTER, fmt(*value), font(22.0), TEXT);
}

// ---------------------------------------------------------------- Hinweisleiste

pub struct Hint {
    pub keyboard: &'static str,
    pub pad: &'static str,
    pub text: &'static str,
}

pub fn hint(keyboard: &'static str, pad: &'static str, text: &'static str) -> Hint {
    Hint { keyboard, pad, text }
}

/// Draws the key hints at the bottom edge and returns the free rectangle above it.
pub fn hint_bar(p: &Painter, rect: Rect, device: InputDevice, hints: &[Hint]) {
    let y = rect.center().y;
    let mut x = rect.left() + 8.0;
    for h in hints {
        let key = if device == InputDevice::Gamepad { h.pad } else { h.keyboard };
        if key.is_empty() {
            continue;
        }
        let kg = p.layout_no_wrap(key.to_string(), font(17.0), Color32::from_rgb(4, 16, 28));
        let box_w = kg.size().x + 16.0;
        let box_rect = Rect::from_min_size(Pos2::new(x, y - 13.0), vec2(box_w, 26.0));
        p.rect_filled(box_rect, radius(6), TEXT_DIM);
        p.galley(box_rect.center() - kg.size() / 2.0, kg, TEXT);
        x += box_w + 8.0;
        let r = p.text(Pos2::new(x, y), Align2::LEFT_CENTER, h.text, font(18.0), TEXT_DIM);
        x = r.right() + 28.0;
    }
}
