//! Mods page: installed packages with their rights and switches, index entries to install or update, index sources
//! and the install from a ZIP file (docs/PLUGIN-API.md 11.3). Own feature of OpenTMF, no counterpart in the original.

use egui::{Align, Align2, Color32, Layout, Rect, Sense, TextureId, Ui, pos2, vec2};
use tmf_update::Version;

use crate::app::LauncherState;
use crate::mods::index::Offer;
use crate::mods::install::NewRights;
use crate::mods::package::{Manifest, Package};
use crate::mods::{Confirm, IndexState, ModsState, Status, host_version};
use crate::strings::mods as S;
use crate::theme::{ACCENT, ACCENT_LIGHT, BAD, GOOD, R_CONTROL, R_ROW, ROW_PAD, TEXT, TEXT_DIM, TEXT_MUTED, WARN, ty};
use crate::widgets::{
    BtnSize, StatusKind, alpha, banner, button, ellipsize_middle, font, r, row, section_card, setting_row,
    status_badge, text, text_field, toggle,
};

enum Action {
    Enable(String, bool),
    Network(String, bool),
    SafeMode(bool),
    AutoUpdate(bool),
    AskEnable(String),
    AskRemove(String),
    RemoveData(bool),
    ConfirmRemove(String),
    Cancel,
    Answer(String, bool),
    Install(Box<Offer>),
    RefreshIndex,
    Hub(bool),
    AddSource,
    RemoveSource(usize),
    #[cfg(not(target_os = "android"))]
    AskZip,
    #[cfg(not(target_os = "android"))]
    InstallZip,
    CloseMessage,
}

pub fn show(ui: &mut Ui, st: &mut LauncherState) {
    let own_child = st.child.is_some();
    st.mods.tick(own_child);
    st.mods.load_icons(ui.ctx());
    st.mods.load_covers(ui.ctx());
    st.mods.page_shown();
    st.mods.load_offer_icons(ui.ctx());
    let mut act: Vec<Action> = Vec::new();
    notices(ui, &st.mods, &mut act);
    let page = st.addon_open.is_some();
    st.dirty |= super::addons::show(ui, &mut st.settings.addons, &mut st.example, &mut st.addon_open);
    if page {
        act.into_iter().for_each(|a| apply(&mut st.mods, a));
        return;
    }

    if st.mods.plugins_dir().is_none() {
        section_card(ui, S::SEC_INSTALLED(), |ui| {
            text(ui, S::NO_DATA_DIR(), ty::CONTROL, TEXT_DIM);
        });
        return;
    }

    // TM Horizon manages the mods of an install it updates (install.json `updates`), so there is no switch then.
    let auto = (st.install_updates.as_deref() != Some("tm-horizon")).then_some(st.updater.prefs.mods_auto_update);
    installed_card(ui, &st.mods, auto, &mut act);
    available_card(ui, &st.mods, &mut act);
    sources_card(ui, &mut st.mods, &mut act);
    #[cfg(not(target_os = "android"))]
    zip_card(ui, &mut st.mods, &mut act);

    for a in act {
        match a {
            Action::AutoUpdate(on) => st.updater.set_mods_auto_update(on),
            a => apply(&mut st.mods, a),
        }
    }
}

fn apply(m: &mut ModsState, a: Action) {
    match a {
        Action::Enable(id, on) => {
            m.confirm = None;
            m.set_enabled(&id, on);
        }
        Action::Network(id, on) => m.set_network(&id, on),
        Action::SafeMode(on) => m.set_safe_mode(on),
        Action::AutoUpdate(_) => {}
        Action::AskEnable(id) => m.confirm = Some(Confirm::Enable(id)),
        Action::AskRemove(id) => {
            m.remove_data = false;
            m.confirm = Some(Confirm::Remove(id));
        }
        Action::RemoveData(v) => m.remove_data = v,
        Action::ConfirmRemove(id) => {
            let with_data = m.remove_data;
            m.confirm = None;
            m.uninstall(&id, with_data);
        }
        Action::Cancel => m.confirm = None,
        Action::Answer(id, yes) => m.answer(&id, yes),
        Action::Install(o) => m.install_offer(&o),
        Action::RefreshIndex => m.refresh_index(),
        Action::Hub(on) => m.set_hub(on),
        Action::AddSource => m.add_source(),
        Action::RemoveSource(i) => m.remove_source(i),
        #[cfg(not(target_os = "android"))]
        Action::AskZip => m.confirm = Some(Confirm::Zip),
        #[cfg(not(target_os = "android"))]
        Action::InstallZip => m.install_zip(),
        Action::CloseMessage => m.message = None,
    }
}

fn notices(ui: &mut Ui, m: &ModsState, act: &mut Vec<Action>) {
    if m.running {
        banner(ui, WARN, TEXT, S::GAME_RUNNING());
    }
    if m.profile.safe_mode() {
        banner(ui, WARN, TEXT, S::SAFE_MODE_ON());
    }
    if let Some(e) = &m.profile_err {
        banner(ui, BAD, TEXT, &format!("{}: {e}", S::PROFILE_ERR()));
    }
    if let Some(name) = &m.job {
        let (done, total) = m.job_progress;
        let mb = |b: u64| b as f64 / (1024.0 * 1024.0);
        let msg = if total > 0 {
            format!("{} {name}… {:.1} / {:.1} MB", S::WORKING(), mb(done), mb(total))
        } else if done > 0 {
            format!("{} {name}… {:.1} MB", S::WORKING(), mb(done))
        } else {
            format!("{} {name}…", S::WORKING())
        };
        banner(ui, ACCENT, TEXT, &msg);
    }
    if let Some((ok, msg)) = &m.message {
        let tint = if *ok { GOOD } else { BAD };
        egui::Frame::new()
            .fill(alpha(tint, 22))
            .stroke(egui::Stroke::new(1.0, alpha(tint, 95)))
            .corner_radius(r(R_ROW))
            .inner_margin(ROW_PAD)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 96.0).max(160.0);
                    ui.allocate_ui_with_layout(vec2(w, 0.0), Layout::top_down(Align::LEFT), |ui| {
                        ui.set_width(w);
                        text(ui, msg, ty::CONTROL, TEXT);
                    });
                    if button(ui, S::BTN_CLOSE(), BtnSize::Small, false, true) {
                        act.push(Action::CloseMessage);
                    }
                });
            });
        ui.add_space(crate::theme::CARD_GAP);
    }
}

fn installed_card(ui: &mut Ui, m: &ModsState, auto: Option<bool>, act: &mut Vec<Action>) {
    section_card(ui, S::SEC_INSTALLED(), |ui| {
        setting_row(ui, S::SAFE_MODE(), Some(S::SAFE_MODE_HINT()), false, |ui| {
            let mut v = m.profile.safe_mode();
            if toggle(ui, &mut v) {
                act.push(Action::SafeMode(v));
            }
        });
        match auto {
            Some(on) => setting_row(ui, S::AUTO_UPDATE(), Some(S::AUTO_UPDATE_HINT()), false, |ui| {
                let mut v = on;
                if toggle(ui, &mut v) {
                    act.push(Action::AutoUpdate(v));
                }
            }),
            None => {
                ui.add_space(4.0);
                text(ui, S::AUTO_UPDATE_HORIZON(), ty::CONTROL, TEXT_DIM);
            }
        }
        if m.packages.is_empty() {
            ui.add_space(4.0);
            text(ui, S::EMPTY(), ty::CONTROL, TEXT_DIM);
        }
        for pkg in &m.packages {
            package_row(ui, m, pkg, act);
        }
    });
}

fn status_parts(s: &Status) -> (StatusKind, &'static str) {
    match s {
        Status::On => (StatusKind::Good, S::BADGE_ON()),
        Status::Off => (StatusKind::Neutral, S::BADGE_OFF()),
        Status::Failed(_) => (StatusKind::Bad, S::BADGE_FAILED()),
        Status::NeedsRestart => (StatusKind::Warn, S::BADGE_RESTART()),
    }
}

fn icon_box(ui: &mut Ui, tex: Option<TextureId>, name: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
    let p = ui.painter();
    match tex {
        Some(id) => {
            p.image(id, rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
        None => {
            p.rect_filled(rect, r(R_CONTROL), alpha(ACCENT, 46));
            p.rect_stroke(rect, r(R_CONTROL), egui::Stroke::new(1.0, alpha(ACCENT_LIGHT, 90)), egui::StrokeKind::Inside);
            let initial = name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
            p.text(rect.center(), Align2::CENTER_CENTER, initial, font(ty::NAV), ACCENT_LIGHT);
        }
    }
}

fn title_block(ui: &mut Ui, name: &str, version: &str, kind: &str, author: &str, from: &str) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            text(ui, name, ty::BODY, TEXT);
            if !version.is_empty() {
                text(ui, format!("v{version}"), ty::SMALL, TEXT_DIM);
            }
        });
        let mut sub = S::kind(kind).to_string();
        if !author.is_empty() {
            sub = format!("{sub}  ·  {} {author}", S::BY());
        }
        if !from.is_empty() {
            sub = format!("{sub}  ·  {from}");
        }
        text(ui, sub, ty::SMALL, TEXT_DIM);
    });
}

fn rights(ui: &mut Ui, mf: &Manifest) {
    if mf.permissions.is_empty() {
        text(ui, S::NO_RIGHTS(), ty::SMALL, TEXT_DIM);
    } else {
        text(ui, S::RIGHTS(), ty::SMALL, TEXT_MUTED);
        for p in &mf.permissions {
            text(ui, format!("•  {}", S::perm(p).unwrap_or(p)), ty::SMALL, TEXT);
        }
    }
    if !mf.net_hosts.is_empty() {
        text(ui, format!("{} {}", S::NET_HOSTS(), mf.net_hosts.join(", ")), ty::SMALL, TEXT);
    }
    if !mf.net_why.is_empty() {
        text(ui, format!("{} {}", S::NET_WHY(), mf.net_why), ty::SMALL, TEXT);
    }
}

fn package_row(ui: &mut Ui, m: &ModsState, pkg: &Package, act: &mut Vec<Action>) {
    let status = m.status(pkg);
    let (kind, badge) = status_parts(&status);
    let id = pkg.folder.as_str();
    let mf = pkg.manifest.as_ref().ok();
    let can_files = m.can_change_files();
    let update = m.update_for(pkg);
    row(ui, |ui, w| {
        if let Some(cover) = m.cover_id(id) {
            let cw = w.min(480.0);
            let (rect, _) = ui.allocate_exact_size(vec2(cw, (cw * 9.0 / 16.0).round()), Sense::hover());
            super::addons::paint_picture(ui, rect, Some(cover), pkg.name(), r(R_CONTROL));
            ui.add_space(6.0);
        }
        ui.horizontal(|ui| {
            let left_w = (w - 150.0).max(200.0);
            ui.allocate_ui_with_layout(vec2(left_w, 0.0), Layout::left_to_right(Align::Min), |ui| {
                ui.set_width(left_w);
                icon_box(ui, m.icon_id(id), pkg.name());
                match mf {
                    Some(mf) => title_block(ui, &mf.name, &mf.version, &mf.kind, &mf.author, ""),
                    None => title_block(ui, id, "", "", "", ""),
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| status_badge(ui, kind, badge));
        });
        if let Status::Failed(why) = &status {
            ui.add_space(4.0);
            text(ui, why, ty::SMALL, BAD);
        } else if status == Status::NeedsRestart {
            ui.add_space(4.0);
            text(ui, S::RESTART_HINT(), ty::SMALL, WARN);
        }
        if let Some(mf) = mf {
            if !mf.description.is_empty() {
                ui.add_space(4.0);
                text(ui, &mf.description, ty::SMALL, TEXT_DIM);
            }
            ui.add_space(4.0);
            rights(ui, mf);
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if let (Some(mf), Status::On | Status::Off | Status::NeedsRestart) = (mf, &status) {
                let enabled = m.is_enabled(pkg);
                let mut on = enabled;
                if toggle(ui, &mut on) {
                    act.push(if on { Action::AskEnable(id.to_string()) } else { Action::Enable(id.to_string(), false) });
                }
                text(ui, if enabled { S::ENABLED() } else { S::DISABLED() }, ty::CONTROL, TEXT);
                if mf.wants_network() {
                    ui.add_space(10.0);
                    let mut net = m.profile.network(id);
                    if toggle(ui, &mut net) {
                        act.push(Action::Network(id.to_string(), net));
                    }
                    text(ui, S::NETWORK(), ty::CONTROL, TEXT);
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let hint = (!can_files).then(S::ONLY_GAME_CLOSED);
                let resp_remove = button_hint(ui, S::BTN_REMOVE(), false, can_files, hint);
                if resp_remove {
                    act.push(Action::AskRemove(id.to_string()));
                }
                if let Some(o) = update {
                    match o.needs_host(&host_version()) {
                        Some(v) => text_needs_host(ui, v),
                        None => {
                            let label = format!("{} {}", S::BTN_UPDATE(), o.version_text);
                            if button_hint(ui, &label, true, can_files, hint) {
                                act.push(Action::Install(Box::new(o.clone())));
                            }
                        }
                    }
                }
            });
        });
        if let Some(a) = m.asks.iter().find(|a| a.new.id == id) {
            ask_rights(ui, m, &a.new, act);
        }
        match &m.confirm {
            Some(Confirm::Enable(c)) if c == id => {
                if let Some(mf) = mf {
                    confirm_enable(ui, mf, id, act);
                }
            }
            Some(Confirm::Remove(c)) if c == id => confirm_remove(ui, m, id, act),
            _ => {}
        }
    });
}

fn button_hint(ui: &mut Ui, label: &str, primary: bool, enabled: bool, hint: Option<&str>) -> bool {
    let w = crate::widgets::button_width(ui, label, BtnSize::Small);
    let (rect, _) = ui.allocate_exact_size(vec2(w, crate::theme::H_SMALL), Sense::hover());
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    let clicked = button(&mut child, label, BtnSize::Small, primary, enabled);
    if let Some(h) = hint {
        ui.interact(rect, ui.scope_id().with(("hint", label, rect.min.x as i32, rect.min.y as i32)), Sense::hover()).on_hover_text(h);
    }
    clicked
}

fn text_needs_host(ui: &mut Ui, v: &Version) {
    text(ui, format!("{} {v} {}", S::NEEDS_HOST(), S::NEEDS_HOST_SUFFIX()), ty::SMALL, WARN);
}

fn panel<R>(ui: &mut Ui, tint: Color32, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.add_space(8.0);
    let w = ui.available_width() - (ROW_PAD.leftf() + ROW_PAD.rightf()) - 2.0;
    egui::Frame::new()
        .fill(alpha(tint, 22))
        .stroke(egui::Stroke::new(1.0, alpha(tint, 95)))
        .corner_radius(r(R_ROW))
        .inner_margin(ROW_PAD)
        .show(ui, |ui| {
            ui.set_width(w);
            ui.spacing_mut().item_spacing.y = 4.0;
            add(ui)
        })
        .inner
}

fn confirm_enable(ui: &mut Ui, mf: &Manifest, id: &str, act: &mut Vec<Action>) {
    panel(ui, WARN, |ui| {
        text(ui, S::CONFIRM_ENABLE(), ty::CONTROL, TEXT);
        rights(ui, mf);
        if mf.kind == "native" {
            text(ui, S::CONFIRM_ENABLE_NATIVE(), ty::SMALL, WARN);
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if button(ui, S::BTN_TURN_ON(), BtnSize::Small, true, true) {
                act.push(Action::Enable(id.to_string(), true));
            }
            if button(ui, S::BTN_CANCEL(), BtnSize::Small, false, true) {
                act.push(Action::Cancel);
            }
        });
    });
}

fn ask_rights(ui: &mut Ui, m: &ModsState, a: &NewRights, act: &mut Vec<Action>) {
    panel(ui, WARN, |ui| {
        text(ui, format!("{} {}?", S::ASK_RIGHTS(), a.version), ty::CONTROL, TEXT);
        for p in &a.rights {
            let line = match p.strip_prefix("host:") {
                Some(h) => format!("•  {} {h}", S::PERM_HOST()),
                None => format!("•  {}", S::perm(p).unwrap_or(p)),
            };
            text(ui, line, ty::SMALL, TEXT);
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if button(ui, S::BTN_ALLOW(), BtnSize::Small, true, m.can_change_files() && !m.busy()) {
                act.push(Action::Answer(a.id.clone(), true));
            }
            if button(ui, S::BTN_KEEP(), BtnSize::Small, false, true) {
                act.push(Action::Answer(a.id.clone(), false));
            }
        });
    });
}

fn confirm_remove(ui: &mut Ui, m: &ModsState, id: &str, act: &mut Vec<Action>) {
    panel(ui, BAD, |ui| {
        text(ui, S::CONFIRM_REMOVE(), ty::CONTROL, TEXT);
        ui.horizontal(|ui| {
            let mut v = m.remove_data;
            if toggle(ui, &mut v) {
                act.push(Action::RemoveData(v));
            }
            text(ui, S::ALSO_DELETE_DATA(), ty::CONTROL, TEXT);
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if button(ui, S::BTN_REMOVE_CONFIRM(), BtnSize::Small, true, m.can_change_files()) {
                act.push(Action::ConfirmRemove(id.to_string()));
            }
            if button(ui, S::BTN_CANCEL(), BtnSize::Small, false, true) {
                act.push(Action::Cancel);
            }
        });
    });
}

fn available_card(ui: &mut Ui, m: &ModsState, act: &mut Vec<Action>) {
    section_card(ui, S::SEC_AVAILABLE(), |ui| {
        let host = host_version();
        let can_files = m.can_change_files();
        let offers = m.available();
        if m.has_source() || !offers.is_empty() {
            text(ui, S::INSTALL_NOTE(), ty::SMALL, TEXT_DIM);
            ui.add_space(4.0);
        }
        match m.index_state {
            _ if !m.has_source() => {
                text(ui, S::NO_SOURCE_YET(), ty::CONTROL, TEXT_DIM);
            }
            IndexState::NotLoaded => {
                text(ui, S::INDEX_NOT_LOADED(), ty::CONTROL, TEXT_DIM);
            }
            IndexState::Loading => {
                text(ui, S::INDEX_LOADING(), ty::CONTROL, TEXT_DIM);
            }
            IndexState::Loaded if offers.is_empty() && m.index_errors.is_empty() => {
                text(ui, S::NOTHING_AVAILABLE(), ty::CONTROL, TEXT_DIM);
            }
            _ => {}
        }
        for e in &m.index_errors {
            text(ui, e, ty::SMALL, BAD);
        }
        for o in offers {
            row(ui, |ui, w| {
                ui.horizontal(|ui| {
                    let left_w = (w - 150.0).max(200.0);
                    ui.allocate_ui_with_layout(vec2(left_w, 0.0), Layout::left_to_right(Align::Min), |ui| {
                        ui.set_width(left_w);
                        icon_box(ui, m.offer_icon_id(o), &o.name);
                        title_block(ui, &o.name, &o.version_text, &o.kind, &o.author, &m.source_label(o));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| match o.needs_host(&host) {
                        Some(v) => text_needs_host(ui, v),
                        None => {
                            let hint = (!can_files).then(S::ONLY_GAME_CLOSED);
                            if button_hint(ui, S::BTN_INSTALL(), true, can_files, hint) {
                                act.push(Action::Install(Box::new(o.clone())));
                            }
                        }
                    });
                });
                if !o.description.is_empty() {
                    ui.add_space(4.0);
                    text(ui, &o.description, ty::SMALL, TEXT_DIM);
                }
            });
        }
    });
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
        let can = m.can_change_files() && !m.zip_path.trim().is_empty();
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
