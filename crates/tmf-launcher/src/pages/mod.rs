//! Launcher pages and shared setting-filtering helper.

pub mod addons;
pub mod audio;
pub mod controls;
pub mod graphics;
pub mod info;
pub mod mod_details;
pub mod mod_manage;
pub mod mods;
pub mod news_box;
pub mod paths;
pub mod play;
pub mod servers;
pub mod tracks;

use egui::Ui;

pub struct Filter<'a> {
    pub query: &'a str,
    pub changed: bool,
    pub matches: usize,
}

impl<'a> Filter<'a> {
    pub fn new(query: &'a str) -> Self {
        Self { query, changed: false, matches: 0 }
    }

    pub fn visible(&mut self, label: &str, hint: Option<&str>) -> bool {
        if self.query.is_empty() {
            self.matches += 1;
            return true;
        }
        let hit = label.to_lowercase().contains(self.query)
            || hint.is_some_and(|h| h.to_lowercase().contains(self.query));
        if hit {
            self.matches += 1;
        }
        hit
    }

    pub fn toggle(&mut self, ui: &mut Ui, label: &str, hint: Option<&str>, dimmed: bool, v: &mut bool) {
        if !self.visible(label, hint) {
            return;
        }
        crate::widgets::setting_row(ui, label, hint, dimmed, |ui| {
            self.changed |= crate::widgets::toggle(ui, v);
        });
    }

    pub fn slider(
        &mut self,
        ui: &mut Ui,
        label: &str,
        hint: Option<&str>,
        dimmed: bool,
        v: &mut f32,
        range: (f32, f32),
        step: f32,
        fmt: impl Fn(f32) -> String,
    ) {
        if !self.visible(label, hint) {
            return;
        }
        crate::widgets::setting_row(ui, label, hint, dimmed, |ui| {
            self.changed |= crate::widgets::slider_with_value(ui, v, range, step, &fmt);
        });
    }
}
