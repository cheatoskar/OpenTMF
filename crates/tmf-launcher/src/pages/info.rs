//! Info page: build metadata, system summary, Entscheidung 34 notes, and keyboard shortcuts.

use egui::{Align, Layout, Ui, vec2};

use crate::app::LauncherState;
use crate::branding::{self, APP_NAME};
use crate::strings::{info as S, play as SP};
use crate::theme::{TEXT, TEXT_DIM, ty};
use crate::widgets::{StatusKind, ellipsize_middle, font, row, section_card, status_badge, text};

pub fn show(ui: &mut Ui, st: &LauncherState) {
    section_card(ui, S::SEC_BUILD(), |ui| {
        kv_row(ui, S::PRODUCT(), APP_NAME, None);
        kv_row(ui, S::VERSION(), &branding::build_version(), None);
        kv_row(
            ui,
            S::PLATFORM(),
            &format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH),
            None,
        );
        let gpu = if st.gpu_name.is_empty() { S::DEFAULT_ADAPTER() } else { st.gpu_name.as_str() };
        kv_row(ui, S::GPU(), gpu, None);
        kv_row(
            ui,
            S::CLIENT_BIN(),
            &st.shown_path(&LauncherState::client_path()),
            Some(if st.client_exists { (StatusKind::Good, SP::READY()) } else { (StatusKind::Warn, SP::NOT_BUILT()) }),
        );
        let packs_txt = st.packs.as_deref().map_or_else(|| SP::MISSING().into(), |p| st.shown_path(p));
        kv_row(
            ui,
            S::PACKS_STATUS(),
            &packs_txt,
            Some(if st.packs.is_some() { (StatusKind::Good, SP::FOUND()) } else { (StatusKind::Bad, SP::MISSING()) }),
        );
        let shim_txt = st.shim.found_dir.as_deref().map_or_else(|| SP::MISSING().into(), |p| st.shown_path(p));
        kv_row(
            ui,
            S::PHYSICS_STATUS(),
            &shim_txt,
            Some(if st.shim.is_ok() { (StatusKind::Good, SP::FOUND()) } else { (StatusKind::Bad, SP::MISSING()) }),
        );
    });

    section_card(ui, S::SEC_SCOPE(), |ui| {
        for line in [S::SCOPE_1(), S::SCOPE_2(), S::SCOPE_3(), S::SCOPE_4(), S::SCOPE_5()] {
            text(ui, line, ty::CONTROL, TEXT);
            ui.add_space(4.0);
        }
    });

    section_card(ui, S::SEC_SHORTCUTS(), |ui| {
        for (key, desc) in S::shortcuts() {
            kv_row(ui, key, desc, None);
        }
    });
}

fn kv_row(ui: &mut Ui, key: &str, value: &str, badge: Option<(StatusKind, &str)>) {
    row(ui, |ui, inner_w| {
        let key_w = (inner_w * 0.26).clamp(110.0, 185.0);
        let right_w = (inner_w - key_w - 12.0).max(120.0);
        // Rows with and without a badge get the same height.
        ui.allocate_ui_with_layout(vec2(inner_w, 24.0), Layout::left_to_right(Align::Center), |ui| {
            ui.allocate_ui_with_layout(vec2(key_w, 24.0), Layout::left_to_right(Align::Center), |ui| {
                ui.set_width(key_w);
                text(ui, key, ty::BODY, TEXT);
            });
            ui.allocate_ui_with_layout(vec2(right_w, 24.0), Layout::right_to_left(Align::Center), |ui| {
                let badge_reserve = if badge.is_some() { 120.0 } else { 0.0 };
                let text_w = (right_w - badge_reserve).max(90.0);
                let max_chars = ((text_w / 7.0) as usize).clamp(20, 74);
                let is_path = value.contains('\\') || value.contains('/');
                let shown = if is_path { ellipsize_middle(value, max_chars) } else { value.to_string() };
                if let Some((kind, label)) = badge {
                    status_badge(ui, kind, label);
                    ui.add_space(8.0);
                }
                let resp = ui.add(
                    egui::Label::new(egui::RichText::new(&shown).font(font(ty::SMALL)).color(TEXT_DIM))
                        .sense(egui::Sense::hover()),
                );
                if shown != value {
                    resp.on_hover_text(value);
                }
            });
        });
    });
}
