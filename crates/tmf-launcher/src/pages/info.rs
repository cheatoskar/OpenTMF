//! Info page: build metadata, system summary, updates, Entscheidung 34 notes, and keyboard shortcuts.

use egui::{Align, Color32, Layout, Ui, vec2};

use crate::edition::Half;
use crate::app::LauncherState;
use crate::branding::{self, APP_NAME};
use crate::strings::{info as S, play as SP, update as SU};
use crate::theme::{TEXT, TEXT_DIM, TEXT_MUTED, WARN, ty};
use crate::update::CheckState;
use crate::widgets::{
    BtnSize, StatusKind, button, ellipsize_middle, ellipsize_right, font, row, section_card, setting_row, status_badge,
    text, toggle,
};

pub fn show(ui: &mut Ui, st: &mut LauncherState) {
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
            &st.shown_path(&LauncherState::client_path(st.edition)),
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

    updates_card(ui, st);

    section_card(ui, S::SEC_SCOPE(), |ui| {
        let online = if st.edition.has_mods() { S::SCOPE_3() } else { S::SCOPE_3_ORIGINAL() };
        for line in [S::SCOPE_1(), S::SCOPE_2(), online, S::SCOPE_4(), S::SCOPE_5()] {
            text(ui, line, ty::CONTROL, TEXT);
            ui.add_space(4.0);
        }
    });

    section_card(ui, S::SEC_SHORTCUTS(), |ui| {
        let n = crate::app::Menu::of(st.edition).len().to_string();
        for (key, desc) in S::shortcuts() {
            kv_row(ui, &key.replace("{n}", &n), desc, None);
        }
    });
}

fn updates_card(ui: &mut Ui, st: &mut LauncherState) {
    let u = &mut st.updater;
    let mut check_now = false;
    let mut on_start = None;
    section_card(ui, SU::SEC(), |ui| {
        kv_row(ui, SU::INSTALLED(), &format!("v{}", env!("CARGO_PKG_VERSION")), None);
        let (value, badge, color) = match &u.check {
            CheckState::NotChecked => (SU::NOT_CHECKED().to_string(), None, TEXT_MUTED),
            CheckState::Checking => (SU::CHECKING().to_string(), None, TEXT_DIM),
            CheckState::UpToDate(v) => (format!("v{v}"), Some((StatusKind::Good, SU::UP_TO_DATE())), TEXT_DIM),
            CheckState::Available(r) => {
                (format!("v{}", r.version), Some((StatusKind::Neutral, SU::AVAILABLE_BADGE())), TEXT_DIM)
            }
            CheckState::Failed(e) => (format!("{} {e}", SU::FAILED_PREFIX()), None, TEXT_MUTED),
        };
        kv_row_colored(ui, SU::LATEST(), &value, badge, color);
        setting_row(ui, SU::ON_START(), Some(SU::ON_START_HINT()), false, |ui| {
            let mut v = u.prefs.check_on_start;
            if toggle(ui, &mut v) {
                on_start = Some(v);
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let idle = !matches!(u.check, CheckState::Checking) && !u.busy();
            if button(ui, SU::BTN_CHECK(), BtnSize::Small, false, idle) {
                check_now = true;
            }
            if let Some(note) = u.direct_note() {
                text(ui, note, ty::SMALL, TEXT_MUTED);
            }
        });
        if let Some(e) = &u.prefs_err {
            ui.add_space(4.0);
            text(ui, format!("{}: {e}", SU::PREFS_ERR()), ty::SMALL, WARN);
        }
    });
    if let Some(v) = on_start {
        u.set_check_on_start(v);
    }
    if check_now {
        u.start_check(true);
    }
}

fn kv_row(ui: &mut Ui, key: &str, value: &str, badge: Option<(StatusKind, &str)>) {
    kv_row_colored(ui, key, value, badge, TEXT_DIM);
}

fn kv_row_colored(ui: &mut Ui, key: &str, value: &str, badge: Option<(StatusKind, &str)>, color: Color32) {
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
                let shown =
                    if is_path { ellipsize_middle(value, max_chars) } else { ellipsize_right(value, max_chars) };
                if let Some((kind, label)) = badge {
                    status_badge(ui, kind, label);
                    ui.add_space(8.0);
                }
                let resp = ui.add(
                    egui::Label::new(egui::RichText::new(&shown).font(font(ty::SMALL)).color(color))
                        .sense(egui::Sense::hover()),
                );
                if shown != value {
                    resp.on_hover_text(value);
                }
            });
        });
    });
}
