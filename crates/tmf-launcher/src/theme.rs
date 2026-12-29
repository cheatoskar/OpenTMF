//! Calm dark look of the launcher: colours, spacing, type scale and fonts of every page.

use std::sync::Arc;

use egui::{Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, Margin, Stroke};

/// Ground of the whole window.
pub const INK: Color32 = Color32::from_rgb(17, 18, 20);
pub const SURFACE_ROW: Color32 = Color32::from_rgb(28, 30, 34);
pub const SURFACE_HOVER: Color32 = Color32::from_rgb(36, 38, 43);
pub const SURFACE_PRESSED: Color32 = Color32::from_rgb(24, 25, 29);
pub const SURFACE_FIELD: Color32 = Color32::from_rgb(17, 18, 20);
pub const SURFACE_POPUP: Color32 = Color32::from_rgb(28, 30, 34);

/// Hairlines between rows and around pictures.
pub const BORDER: Color32 = Color32::from_rgb(42, 44, 48);
/// Around controls.
pub const BORDER_STRONG: Color32 = Color32::from_rgb(107, 110, 117);

pub const ACCENT: Color32 = Color32::from_rgb(108, 76, 241);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(125, 96, 246);
pub const ACCENT_PRESSED: Color32 = Color32::from_rgb(90, 60, 214);
pub const ACCENT_LIGHT: Color32 = Color32::from_rgb(169, 150, 255);

pub const TEXT: Color32 = Color32::from_rgb(243, 243, 241);
pub const TEXT_DIM: Color32 = Color32::from_rgb(176, 178, 182);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(139, 142, 149);

pub const GOOD: Color32 = Color32::from_rgb(94, 201, 122);
pub const WARN: Color32 = Color32::from_rgb(242, 184, 75);
pub const BAD: Color32 = Color32::from_rgb(242, 116, 106);

/// Corner radii: pictures and tiles, rows, controls.
pub const R_CARD: u8 = 4;
pub const R_ROW: u8 = 4;
pub const R_CONTROL: u8 = 4;

/// Above and below the content of a row.
pub const ROW_AIR: Margin = Margin::symmetric(0, 6);
/// Vertical gap between sections and between rows.
pub const CARD_GAP: f32 = 26.0;
pub const ROW_GAP: f32 = 0.0;
/// Least height of a row.
pub const H_ROW: f32 = 40.0;

/// Control heights: inside a field, inside a row, page actions, large.
pub const H_COMPACT: f32 = 24.0;
pub const H_SMALL: f32 = 32.0;
pub const H_REGULAR: f32 = 38.0;
pub const H_LARGE: f32 = 48.0;

/// Type scale.
pub mod ty {
    pub const MICRO: f32 = 12.5;
    pub const SMALL: f32 = 14.0;
    pub const CONTROL: f32 = 15.0;
    pub const BODY: f32 = 16.0;
    pub const NAV: f32 = 16.5;
    pub const LARGE_BUTTON: f32 = 17.0;
    pub const SECTION: f32 = 20.0;
    pub const PLAY: f32 = 24.0;
    pub const TITLE: f32 = 29.0;
    pub const HERO: f32 = 40.0;
}

/// Family of headings and buttons.
pub const SEMI: &str = "semi";

/// Barlow (OFL, docs/release/public/LICENSES/fonts), before the fonts egui brings.
pub fn fonts() -> FontDefinitions {
    let mut f = FontDefinitions::default();
    let behind = f.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let files: [(&str, &'static [u8]); 2] = [
        ("Barlow-Medium", include_bytes!("../../../cpp/horizon-ui-core/fonts/Barlow-Medium.ttf")),
        ("Barlow-SemiBold", include_bytes!("../../../cpp/horizon-ui-core/fonts/Barlow-SemiBold.ttf")),
    ];
    for ((name, bytes), family) in files.into_iter().zip([FontFamily::Proportional, FontFamily::Name(SEMI.into())]) {
        f.font_data.insert(name.into(), Arc::new(FontData::from_static(bytes)));
        f.families.insert(family, std::iter::once(name.to_string()).chain(behind.iter().cloned()).collect());
    }
    f
}

#[cfg(test)]
pub fn context() -> Context {
    let ctx = Context::default();
    apply(&ctx);
    ctx
}

pub fn apply(ctx: &Context) {
    ctx.set_fonts(fonts());
    ctx.all_styles_mut(|style| {
        let v = &mut style.visuals;
        v.dark_mode = true;
        v.panel_fill = Color32::TRANSPARENT;
        v.window_fill = SURFACE_POPUP;
        v.window_corner_radius = CornerRadius::same(R_CONTROL);
        v.menu_corner_radius = CornerRadius::same(R_CONTROL);
        v.extreme_bg_color = SURFACE_FIELD;
        v.faint_bg_color = SURFACE_ROW;
        v.window_stroke = Stroke::new(1.0, BORDER_STRONG);
        v.selection.bg_fill = ACCENT;
        v.selection.stroke = Stroke::new(1.5, Color32::WHITE);
        v.weak_text_color = Some(TEXT_MUTED);
        v.widgets.noninteractive.bg_fill = INK;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        v.widgets.inactive.bg_fill = Color32::TRANSPARENT;
        v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
        v.widgets.hovered.bg_fill = SURFACE_HOVER;
        v.widgets.hovered.weak_bg_fill = SURFACE_HOVER;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, TEXT_DIM);
        v.widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        v.widgets.hovered.expansion = 0.0;
        v.widgets.active.bg_fill = SURFACE_PRESSED;
        v.widgets.active.weak_bg_fill = SURFACE_PRESSED;
        v.widgets.active.bg_stroke = Stroke::new(1.0, TEXT_DIM);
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
        style.spacing.scroll.dormant_handle_opacity = 0.3;
        style.spacing.scroll.active_handle_opacity = 0.65;
        style.spacing.item_spacing = egui::vec2(8.0, 5.0);
        style.spacing.button_padding = egui::vec2(10.0, 6.0);
    });
}
