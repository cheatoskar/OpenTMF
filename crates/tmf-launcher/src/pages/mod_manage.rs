//! "Manage" on the Mods page: the index sources and the install from a ZIP file.

use egui::{Align, Layout, Ui};

use super::mod_details::panel;
use super::mods::{Action, button_hint};
use crate::mods::{Confirm, ModsState};
use crate::strings::mods as S;
use crate::theme::{CARD_GAP, TEXT, TEXT_DIM, WARN, ty};
use crate::widgets::{BtnSize, back_button, button, ellipsize_middle, heading, row, section_card, setting_row, text, text_field, toggle};

pub(super) fn show(ui: &mut Ui, m: &mut ModsState, shot_scroll: Option<f32>, act: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        if back_button(ui, S::BACK_HINT()) {
            act.push(Action::Back);
        }
        heading(ui, S::BTN_MANAGE());
    });
    ui.add_space(CARD_GAP);
    let mut scroll = egui::ScrollArea::vertical().id_salt("mods-manage").auto_shrink([false, false]);
    if let Some(y) = shot_scroll {
        scroll = scroll.vertical_scroll_offset(y);
    }
    let out = scroll.show(ui, |ui| {
        ui.set_width(ui.available_width() - 10.0);
        sources_card(ui, m, act);
        #[cfg(not(target_os = "android"))]
        zip_card(ui, m, act);
    });
    crate::turning::note(ui, &out);
}

fn sources_card(ui: &mut Ui, m: &mut ModsState, act: &mut Vec<Action>) {
    section_card(ui, S::SEC_SOURCES(), |ui| {
        text(ui, S::SOURCES_HINT(), ty::SMALL, TEXT_DIM);
        ui.add_space(6.0);
        setting_row(ui, S::HUB_NAME(), Some(S::HUB_NOTE()), false, |ui| {
            let mut v = m.hub_on;
            if toggle(ui, &mut v) {
                act.push(Action::Hub(v));
            }
        });
        if m.sources.is_empty() {
            text(ui, S::SOURCES_EMPTY(), ty::CONTROL, TEXT_DIM);
        }
        for (i, url) in m.sources.iter().enumerate() {
            row(ui, |ui, w| {
                ui.horizontal(|ui| {
                    text(ui, ellipsize_middle(url, ((w - 120.0) / 7.0).max(24.0) as usize), ty::CONTROL, TEXT);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button(ui, S::BTN_REMOVE_SOURCE(), BtnSize::Small, false, true) {
                            act.push(Action::RemoveSource(i));
                        }
                    });
                });
            });
        }
        ui.add_space(4.0);
        let w = ui.available_width();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let resp = text_field(ui, &mut m.new_source, "mods_new_source", S::SOURCE_PLACEHOLDER(), (w - 100.0).max(200.0));
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if button(ui, S::BTN_ADD(), BtnSize::Small, false, !m.new_source.trim().is_empty()) || enter {
                act.push(Action::AddSource);
            }
        });
        if let Some(e) = &m.source_err {
            ui.add_space(4.0);
            text(ui, e, ty::SMALL, WARN);
        }
        ui.add_space(6.0);
        let can = m.has_source() && !m.busy() && !m.shot_mode();
        if button(ui, S::BTN_REFRESH(), BtnSize::Small, false, can) {
            act.push(Action::RefreshIndex);
        }
    });
}

#[cfg(not(target_os = "android"))]
fn zip_card(ui: &mut Ui, m: &mut ModsState, act: &mut Vec<Action>) {
    section_card(ui, S::SEC_ZIP(), |ui| {
        text(ui, S::ZIP_WARNING(), ty::CONTROL, WARN);
        ui.add_space(6.0);
        let w = ui.available_width();
        text_field(ui, &mut m.zip_path, "mods_zip_path", S::ZIP_PLACEHOLDER(), w);
        ui.add_space(2.0);
        text(ui, S::ZIP_HINT(), ty::SMALL, TEXT_DIM);
        ui.add_space(6.0);
        let can = m.can_install() && !m.zip_path.trim().is_empty();
        ui.horizontal(|ui| {
            let hint = (!m.can_change_files()).then(S::ONLY_GAME_CLOSED);
            if button_hint(ui, S::BTN_ZIP(), false, can, hint) {
                act.push(Action::AskZip);
            }
        });
        if m.confirm == Some(Confirm::Zip) {
            panel(ui, WARN, |ui| {
                text(ui, S::ZIP_WARNING(), ty::CONTROL, TEXT);
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if button(ui, S::BTN_ZIP_CONFIRM(), BtnSize::Small, true, can) {
                        act.push(Action::InstallZip);
                    }
                    if button(ui, S::BTN_CANCEL(), BtnSize::Small, false, true) {
                        act.push(Action::Cancel);
                    }
                });
            });
        }
    });
}
