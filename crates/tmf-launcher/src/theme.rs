//! Calm dark visual theme for the launcher, plus the shared shape, spacing and type scale of every page.

use egui::{Color32, Context, CornerRadius, Margin, Stroke};

pub const fn rgba_premul(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    let pr = ((r as u16 * a as u16 + 127) / 255) as u8;
    let pg = ((g as u16 * a as u16 + 127) / 255) as u8;
    let pb = ((b as u16 * a as u16 + 127) / 255) as u8;
    Color32::from_rgba_premultiplied(pr, pg, pb, a)
}

pub const BG_TOP: Color32 = Color32::from_rgb(13, 15, 25);
pub const BG_BOTTOM: Color32 = Color32::from_rgb(20, 22, 38);
pub const SURFACE_SIDEBAR: Color32 = rgba_premul(16, 19, 32, 232);
pub const SURFACE_CARD: Color32 = rgba_premul(22, 26, 44, 215);
pub const SURFACE_ROW: Color32 = rgba_premul(28, 33, 55, 195);
pub const SURFACE_HOVER: Color32 = rgba_premul(40, 47, 78, 220);
pub const SURFACE_PRESSED: Color32 = rgba_premul(22, 26, 46, 235);
pub const SURFACE_FIELD: Color32 = Color32::from_rgb(14, 17, 30);

pub const BORDER: Color32 = rgba_premul(255, 255, 255, 24);
pub const BORDER_STRONG: Color32 = rgba_premul(255, 255, 255, 48);

pub const ACCENT: Color32 = Color32::from_rgb(112, 86, 240);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(132, 108, 252);
pub const ACCENT_PRESSED: Color32 = Color32::from_rgb(92, 68, 214);
pub const ACCENT_LIGHT: Color32 = Color32::from_rgb(168, 150, 255);

pub const TEXT: Color32 = Color32::from_rgb(240, 243, 250);
pub const TEXT_DIM: Color32 = Color32::from_rgb(162, 171, 198);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(132, 141, 170);

pub const GOOD: Color32 = Color32::from_rgb(74, 222, 128);
pub const WARN: Color32 = Color32::from_rgb(251, 191, 36);
pub const BAD: Color32 = Color32::from_rgb(248, 113, 113);

/// Corner radii: cards, rows (setting rows, nav items, list rows), controls (buttons, chips, fields, slots).
pub const R_CARD: u8 = 14;
pub const R_ROW: u8 = 10;
pub const R_CONTROL: u8 = 8;

/// Inner padding of every card and every row.
pub const CARD_PAD: Margin = Margin::symmetric(16, 14);
pub const ROW_PAD: Margin = Margin::symmetric(12, 8);
/// Vertical gap between cards and between rows.
pub const CARD_GAP: f32 = 10.0;
pub const ROW_GAP: f32 = 4.0;

/// Control heights: compact (inside a field), small (inside rows/cards), regular (page actions), large (hero).
pub const H_COMPACT: f32 = 22.0;
pub const H_SMALL: f32 = 32.0;
pub const H_REGULAR: f32 = 36.0;
pub const H_LARGE: f32 = 50.0;

/// Type scale.
pub mod ty {
    pub const MICRO: f32 = 11.0;
    pub const SMALL: f32 = 11.5;
    pub const CONTROL: f32 = 13.5;
    pub const BODY: f32 = 14.0;
    pub const NAV: f32 = 15.0;
    pub const LARGE_BUTTON: f32 = 16.0;
    pub const PLAY: f32 = 20.0;
    pub const TITLE: f32 = 23.0;
    pub const HERO: f32 = 30.0;
}

pub fn apply(ctx: &Context) {
    ctx.all_styles_mut(|style| {
        let v = &mut style.visuals;
        v.dark_mode = true;
        v.panel_fill = Color32::TRANSPARENT;
        v.window_fill = Color32::from_rgb(22, 26, 44);
        v.window_corner_radius = CornerRadius::same(R_CONTROL);
        v.menu_corner_radius = CornerRadius::same(R_CONTROL);
        v.extreme_bg_color = SURFACE_FIELD;
        v.faint_bg_color = Color32::from_rgba_unmultiplied(255, 255, 255, 10);
        v.window_stroke = Stroke::new(1.0, BORDER_STRONG);
        v.selection.bg_fill = ACCENT;
        v.selection.stroke = Stroke::new(1.5, ACCENT_LIGHT);
        v.widgets.noninteractive.bg_fill = SURFACE_CARD;
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        v.widgets.inactive.bg_fill = SURFACE_ROW;
        v.widgets.inactive.weak_bg_fill = SURFACE_ROW;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
        v.widgets.hovered.bg_fill = SURFACE_HOVER;
        v.widgets.hovered.weak_bg_fill = SURFACE_HOVER;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
        v.widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        v.widgets.hovered.expansion = 0.0;
        v.widgets.active.bg_fill = SURFACE_PRESSED;
        v.widgets.active.weak_bg_fill = SURFACE_PRESSED;
        v.widgets.active.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
        v.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        v.widgets.active.expansion = 0.0;
        v.widgets.open.weak_bg_fill = SURFACE_HOVER;
        v.widgets.open.bg_stroke = Stroke::new(1.0, ACCENT_LIGHT);
        for w in [
            &mut v.widgets.noninteractive,
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
            &mut v.widgets.open,
        ] {
            w.corner_radius = CornerRadius::same(R_CONTROL);
        }
        v.text_cursor.stroke = Stroke::new(2.0, ACCENT_LIGHT);
        style.spacing.scroll.floating = true;
        style.spacing.scroll.bar_width = 6.0;
        style.spacing.scroll.dormant_background_opacity = 0.0;
        style.spacing.scroll.dormant_handle_opacity = 0.22;
        style.spacing.scroll.active_handle_opacity = 0.65;
        style.spacing.item_spacing = egui::vec2(8.0, 5.0);
        style.spacing.button_padding = egui::vec2(10.0, 6.0);
    });
}
