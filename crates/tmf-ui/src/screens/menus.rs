//! Main menu and pause menu.

use egui::{Align2, Pos2, Rect, Ui, vec2};

use super::widgets::*;
use super::{Io, Menus, Purpose, child, dim_background};
use crate::colorcode;
use crate::input::NavKey;
use crate::model::{Screen, UiAction, UiState};

impl Menus {
    pub(super) fn main_menu(&mut self, ui: &mut Ui, rect: Rect, _st: &UiState, io: &mut Io, out: &mut Vec<UiAction>) {
        dim_background(ui, rect, 70);
        self.nav.begin(&io.keys, io.pointer_moved, true);

        let col_w = 440.0;
        let left = rect.left() + (rect.width() * 0.09).max(48.0);
        // Title
        let p = ui.painter();
        p.text(Pos2::new(left, rect.top() + rect.height() * 0.13), Align2::LEFT_TOP, "TMNF-Rust", font(84.0), TEXT);
        p.text(
            Pos2::new(left + 4.0, rect.top() + rect.height() * 0.13 + 92.0),
            Align2::LEFT_TOP,
            "TrackMania Nations Forever \u{2013} fast solo and replay client",
            font(22.0),
            TEXT_DIM,
        );

        let col = Rect::from_min_size(Pos2::new(left, rect.top() + rect.height() * 0.40), vec2(col_w, 4.0 * 78.0));
        let mut goto: Option<Screen> = None;
        let mut purpose = None;
        child(ui, col, |ui| {
            ui.spacing_mut().item_spacing.y = 16.0;
            let sz = vec2(col_w, BTN_H + 6.0);
            if menu_button(ui, &mut self.nav, "Play", sz) {
                goto = Some(Screen::TrackSelect);
                purpose = Some(Purpose::Play);
            }
            if menu_button(ui, &mut self.nav, "Replays", sz) {
                goto = Some(Screen::TrackSelect);
                purpose = Some(Purpose::Replays);
            }
            if menu_button(ui, &mut self.nav, "Quit", sz) {
                out.push(UiAction::Quit);
            }
        });
        if let Some(pu) = purpose {
            self.tracks.purpose = pu;
        }
        if let Some(s) = goto {
            self.push(s);
        }
        let hints = [hint("Up/Down", "D-Pad", "Select"), hint("Enter", "A", "Confirm")];
        let bar = Rect::from_min_size(Pos2::new(left, rect.bottom() - 52.0), vec2(rect.width() - left, 40.0));
        hint_bar(ui.painter(), bar, io.device, &hints);
        ui.painter().text(
            Pos2::new(rect.right() - 24.0, rect.bottom() - 32.0),
            Align2::RIGHT_CENTER,
            concat!("tmf-ui ", env!("CARGO_PKG_VERSION")),
            font(16.0),
            TEXT_DIM,
        );
        self.nav.end();
    }

    pub(super) fn pause(&mut self, ui: &mut Ui, rect: Rect, st: &UiState, io: &mut Io, out: &mut Vec<UiAction>) {
        dim_background(ui, rect, 150);
        self.nav.begin(&io.keys, io.pointer_moved, true);

        let w = 520.0;
        let panel_rect = Rect::from_center_size(rect.center(), vec2(w + 80.0, 4.0 * 76.0 + 190.0));
        panel(ui.painter(), panel_rect);
        let p = ui.painter();
        p.text(Pos2::new(panel_rect.center().x, panel_rect.top() + 30.0), Align2::CENTER_TOP, "PAUSE", font(52.0), TEXT);
        if !st.current_track_name.is_empty() {
            let spans = colorcode::parse(&st.current_track_name);
            let galley = p.layout_job(name_job(&spans, 22.0, TEXT_DIM, w));
            let x = panel_rect.center().x - galley.size().x / 2.0;
            p.galley(Pos2::new(x, panel_rect.top() + 100.0), galley, TEXT_DIM);
        }
        let col = Rect::from_min_size(Pos2::new(panel_rect.left() + 40.0, panel_rect.top() + 150.0), vec2(w, 4.0 * 76.0));
        child(ui, col, |ui| {
            ui.spacing_mut().item_spacing.y = 14.0;
            let sz = vec2(w, BTN_H);
            if menu_button(ui, &mut self.nav, "Resume", sz) {
                out.push(UiAction::Resume);
            }
            if menu_button(ui, &mut self.nav, "Restart", sz) {
                out.push(UiAction::Restart);
            }
            if menu_button(ui, &mut self.nav, "Back to menu", sz) {
                out.push(UiAction::LeaveTrack);
            }
        });
        if self.nav.take(NavKey::Back) || self.nav.take(NavKey::Pause) {
            out.push(UiAction::Resume);
        }
        let hints = [hint("Up/Down", "D-Pad", "Select"), hint("Enter", "A", "Confirm"), hint("Esc", "B", "Resume")];
        hint_bar(ui.painter(), Rect::from_min_size(Pos2::new(panel_rect.left() + 30.0, panel_rect.bottom() - 54.0), vec2(w, 40.0)), io.device, &hints);
        self.nav.end();
    }

    pub(super) fn loading(&mut self, ui: &mut Ui, rect: Rect, st: &UiState, io: &mut Io, out: &mut Vec<UiAction>) {
        dim_background(ui, rect, 170);
        self.nav.begin(&io.keys, io.pointer_moved, true);
        let info = st.loading.clone().unwrap_or_default();
        let w = 760.0;
        let panel_rect = Rect::from_center_size(rect.center(), vec2(w, 260.0));
        panel(ui.painter(), panel_rect);
        let p = ui.painter();
        let failed = info.error.is_some();
        let head = if failed { "Loading failed" } else { "Loading \u{2026}" };
        p.text(Pos2::new(panel_rect.center().x, panel_rect.top() + 28.0), Align2::CENTER_TOP, head, font(44.0), TEXT);
        if !info.track_name.is_empty() {
            let spans = colorcode::parse(&info.track_name);
            let galley = p.layout_job(name_job(&spans, 24.0, TEXT, w - 60.0));
            let x = panel_rect.center().x - galley.size().x / 2.0;
            p.galley(Pos2::new(x, panel_rect.top() + 96.0), galley, TEXT);
        }
        let detail = info.error.as_deref().unwrap_or(&info.detail);
        let galley = p.layout(detail.to_string(), font(18.0), TEXT_DIM, w - 60.0);
        let x = panel_rect.center().x - galley.size().x / 2.0;
        p.galley(Pos2::new(x, panel_rect.top() + 140.0), galley, TEXT_DIM);
        if self.nav.take(NavKey::Back) || self.nav.take(NavKey::Pause) || (failed && self.nav.take(NavKey::Confirm)) {
            out.push(UiAction::LeaveTrack);
        }
        let hints = [hint("Esc", "B", if failed { "Back" } else { "Cancel" })];
        let bar = Rect::from_min_size(Pos2::new(panel_rect.left() + 30.0, panel_rect.bottom() - 54.0), vec2(w - 60.0, 40.0));
        hint_bar(ui.painter(), bar, io.device, &hints);
        self.nav.end();
    }
}
