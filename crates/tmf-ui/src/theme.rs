//! Global egui style. Almost everything is drawn by hand; only the text field and scroll bars are styled here.

use egui::{Color32, Context, Stroke};

pub fn apply(ctx: &Context) {
    ctx.all_styles_mut(|style| {
        let v = &mut style.visuals;
        v.dark_mode = true;
        v.override_text_color = None;
        v.panel_fill = Color32::TRANSPARENT;
        v.window_fill = Color32::from_rgb(12, 16, 26);
    v.extreme_bg_color = Color32::from_rgba_premultiplied(2, 6, 12, 230); // text field background
        v.selection.bg_fill = Color32::from_rgb(30, 110, 160);
        v.selection.stroke = Stroke::new(1.0, Color32::from_rgb(47, 190, 255));
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, Color32::from_white_alpha(40));
        v.widgets.hovered.bg_stroke = Stroke::new(1.5, Color32::from_rgb(47, 190, 255));
        v.widgets.active.bg_stroke = Stroke::new(1.5, Color32::from_rgb(47, 190, 255));
        v.text_cursor.stroke = Stroke::new(2.0, Color32::from_rgb(47, 190, 255));
        style.spacing.scroll.bar_width = 10.0;
        style.spacing.scroll.floating = true;
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.interaction.tooltip_delay = 10.0;
    });
}
