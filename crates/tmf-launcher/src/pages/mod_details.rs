//! Details of one entry of the Mods page: a built-in add-on, an installed package or one the index offers.

use egui::{Align, Color32, Layout, Rect, Sense, Stroke, Ui, vec2};

use super::addons::{self, PICTURE, paint_picture, picture};
use super::mods::{Action, ModKey, button_hint, install_button, needs, paint_key, switch};
use crate::app::LauncherState;
use crate::example::{self, Example};
use crate::mods::index::Offer;
use crate::mods::install::NewRights;
use crate::mods::origin::Origin;
use crate::mods::package::{Manifest, Package};
use crate::mods::{Confirm, ModsState, Status, host_version};
use crate::strings::addon::{self as SD, Pairs};
use crate::strings::mods as S;
use crate::theme::{ACCENT, ACCENT_LIGHT, BAD, BORDER_STRONG, H_SMALL, R_CARD, R_ROW, ROW_PAD, TEXT, TEXT_DIM, WARN, ty};
use crate::widgets::{BtnSize, alpha, back_button, button, button_width, elided, ellipsize_middle, r, text, toggle};

const PAD: f32 = 18.0;
const HEAD: f32 = 48.0;

/// Fills the space of `ui` and scrolls below its header.
pub(super) fn show(ui: &mut Ui, st: &LauncherState, key: &ModKey, act: &mut Vec<Action>) {
    let area = ui.max_rect().shrink2(vec2(PAD, 12.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
        header(ui, st, key, act);
        ui.add_space(10.0);
        let mut scroll = egui::ScrollArea::vertical().id_salt(("mod-details", key)).auto_shrink([false, false]);
        if let Some(y) = st.shot_scroll {
            scroll = scroll.vertical_scroll_offset(y);
        }
        scroll.show(ui, |ui| {
            ui.set_width(ui.available_width() - 10.0);
            match key {
                ModKey::Addon(id) => addon(ui, st, *id, act),
                ModKey::Mod(id) => match st.mods.installed(id) {
                    Some(p) => package(ui, &st.mods, p, act),
                    None => _ = st.mods.offers.iter().find(|o| &o.id == id).map(|o| offer(ui, &st.mods, o)),
                },
            }
        });
    });
}

fn header(ui: &mut Ui, st: &LauncherState, key: &ModKey, act: &mut Vec<Action>) {
    let m = &st.mods;
    let (name, sub) = match key {
        ModKey::Addon(id) => (tmf_ui::addons::find(id).map_or("", |a| a.name), S::ADDON_SUB().to_string()),
        ModKey::Mod(id) => match (m.installed(id), m.offers.iter().find(|o| &o.id == id)) {
            (Some(p), _) => (p.name(), p.manifest.as_ref().map(|f| subtitle(&f.kind, &f.author, &f.version, "")).unwrap_or_default()),
            (None, Some(o)) => (o.name.as_str(), subtitle(&o.kind, &o.author, &o.version_text, &m.source_label(o))),
            _ => ("", String::new()),
        },
    };
    let full = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(full, HEAD), Sense::hover());
    let left = egui::UiBuilder::new().id_salt("back").max_rect(rect).layout(Layout::left_to_right(Align::Center));
    ui.scope_builder(left, |ui| {
        if back_button(ui, S::BACK_HINT()) {
            act.push(Action::Back);
        }
    });
    let face = Rect::from_min_size(rect.min + vec2(H_SMALL + 12.0, 2.0), vec2(44.0, 44.0));
    paint_key(ui, face, key, name, m);

    let right = egui::UiBuilder::new().id_salt("end").max_rect(rect).layout(Layout::right_to_left(Align::Center));
    let end = ui
        .scope_builder(right, |ui| {
            let on = match key {
                ModKey::Addon(id) => Some(st.settings.addons.has(id)),
                ModKey::Mod(id) => m.installed(id).filter(|p| p.manifest.is_ok()).map(|p| m.is_enabled(p)),
            };
            if let Some(was) = on {
                let mut on = was;
                if toggle(ui, &mut on) {
                    act.push(switch(key, on));
                }
                text(ui, if was { S::ENABLED() } else { S::DISABLED() }, ty::CONTROL, if was { TEXT } else { TEXT_DIM });
            } else if let ModKey::Mod(id) = key
                && let Some(o) = m.offers.iter().find(|o| &o.id == id).filter(|_| m.installed(id).is_none())
            {
                let host = host_version();
                if let Some(o) = install_button(ui, o.needs_host(&host).map_or(Ok(o), Err), S::BTN_INSTALL(), m) {
                    act.push(Action::Install(Box::new(o.clone())));
                }
            }
            ui.min_rect().left()
        })
        .inner;
    let x = face.right() + 12.0;
    let w = (end - 12.0 - x).max(40.0);
    let (name, sub) = (elided(ui, name, ty::TITLE, Color32::WHITE, w), elided(ui, &sub, ty::SMALL, TEXT_DIM, w));
    let top = rect.center().y - (name.size().y + sub.size().y) / 2.0;
    let at = egui::pos2(x, top + name.size().y);
    ui.painter().galley(egui::pos2(x, top), name, TEXT);
    ui.painter().galley(at, sub, TEXT_DIM);
}

fn subtitle(kind: &str, author: &str, version: &str, from: &str) -> String {
    let by = if author.is_empty() { String::new() } else { format!("{} {author}", S::BY()) };
    let version = if version.is_empty() { String::new() } else { format!("v{version}") };
    [S::kind(kind), &by, &version, from].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  ·  ")
}

/// Side by side where there is room for it, else one below the other.
fn halves(ui: &mut Ui, first: impl FnOnce(&mut Ui), second: impl FnOnce(&mut Ui)) {
    let full = ui.available_width();
    if full < 760.0 {
        first(ui);
        second(ui);
        return;
    }
    let gap = 28.0;
    let left = ((full - gap) * 0.54).min(PICTURE[0] as f32);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        ui.allocate_ui_with_layout(vec2(left, 0.0), Layout::top_down(Align::LEFT), |ui| {
            ui.set_width(left);
            first(ui);
        });
        let w = ui.available_width();
        ui.allocate_ui_with_layout(vec2(w, 0.0), Layout::top_down(Align::LEFT), |ui| {
            ui.set_width(w);
            second(ui);
        });
    });
}

/// 16:9 over the whole width, but no higher than leaves the text in sight.
fn paint_cover(ui: &mut Ui, tex: Option<egui::TextureId>, name: &str) {
    let w = ui.available_width().min(PICTURE[0] as f32);
    let (rect, _) = ui.allocate_exact_size(vec2(w, addons::picture_height(w)), Sense::hover());
    paint_picture(ui, rect, tex, name, r(R_ROW));
    ui.add_space(10.0);
}

fn heading(ui: &mut Ui, s: &str) {
    ui.add_space(10.0);
    text(ui, s, ty::CONTROL, ACCENT_LIGHT);
    ui.add_space(2.0);
}

fn pairs(ui: &mut Ui, title: &str, all: &Pairs, none: &str) {
    heading(ui, title);
    if all.is_empty() {
        text(ui, none, ty::CONTROL, TEXT_DIM);
    }
    let left = (ui.available_width() * 0.3).clamp(100.0, 150.0);
    for (name, about) in all {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            for (s, w, color) in [(name, left, TEXT_DIM), (about, ui.available_width() - left - 12.0, TEXT)] {
                ui.allocate_ui_with_layout(vec2(w, 0.0), Layout::top_down(Align::LEFT), |ui| {
                    ui.set_width(w);
                    text(ui, *s, ty::CONTROL, color);
                });
            }
        });
    }
}

fn addon(ui: &mut Ui, st: &LauncherState, id: &'static str, act: &mut Vec<Action>) {
    let (Some(a), Some(page)) = (tmf_ui::addons::find(id), SD::page(id)) else { return };
    halves(
        ui,
        |ui| {
            let tex = picture(ui, id);
            paint_cover(ui, tex, a.name);
            for t in &page.does {
                text(ui, *t, ty::CONTROL, TEXT);
                ui.add_space(2.0);
            }
            text(ui, S::ADDONS_HINT(), ty::SMALL, TEXT_DIM);
            if st.example.is_shown() && example::CARDS.contains(&id) {
                example_line(ui, &st.example, act);
            }
        },
        |ui| {
            pairs(ui, SD::TURN_ON(), &page.turn_on, "");
            pairs(ui, SD::KEYS(), &page.keys, SD::NO_KEYS());
            pairs(ui, SD::PLACES(), &page.places, "");
            pairs(ui, SD::SETTINGS(), &page.settings, SD::NO_SETTINGS());
        },
    );
}

fn example_line(ui: &mut Ui, track: &Example, act: &mut Vec<Action>) {
    heading(ui, S::EXAMPLE_TRACK());
    ui.horizontal(|ui| {
        text(ui, example::NAME, ty::CONTROL, TEXT);
        match track {
            Example::Offered | Example::Failed(_) => {
                if button(ui, S::EXAMPLE_GET(), BtnSize::Small, false, true) {
                    act.push(Action::GetExample);
                }
            }
            Example::Loading(_) => _ = text(ui, S::EXAMPLE_LOADING(), ty::SMALL, TEXT_DIM),
            Example::Here => _ = text(ui, S::EXAMPLE_HERE(), ty::SMALL, ACCENT_LIGHT),
            Example::Hidden => {}
        }
    });
    if let Example::Failed(e) = track {
        text(ui, format!("{}: {e}", S::EXAMPLE_FAILED()), ty::SMALL, WARN);
    }
    text(ui, example::CREDIT, ty::SMALL, TEXT_DIM);
}

fn offer(ui: &mut Ui, m: &ModsState, o: &Offer) {
    if let Some(v) = o.needs_host(&host_version()) {
        text(ui, needs(v), ty::CONTROL, WARN);
    }
    if let Some(banner) = m.offer_banner_id(o) {
        paint_cover(ui, Some(banner), &o.name);
    }
    if !o.description.is_empty() {
        text(ui, &o.description, ty::BODY, TEXT);
    }
    ui.add_space(6.0);
    let index = Origin::Index(o.source.clone());
    source(ui, Some(if m.offered_by_hub(o) { &Origin::Hub } else { &index }), false);
    text(ui, S::INSTALL_NOTE(), ty::CONTROL, TEXT_DIM);
    if !o.changelog.is_empty() {
        heading(ui, S::CHANGES());
        text(ui, &o.changelog, ty::CONTROL, TEXT);
    }
    if m.running {
        ui.add_space(6.0);
        text(ui, S::ONLY_GAME_CLOSED(), ty::SMALL, WARN);
    }
}

fn package(ui: &mut Ui, m: &ModsState, pkg: &Package, act: &mut Vec<Action>) {
    let id = pkg.folder.as_str();
    if m.profile.safe_mode() {
        text(ui, S::ALL_OFF_HINT(), ty::CONTROL, WARN);
    }
    match m.status(pkg) {
        Status::Failed(why) => {
            // The reasons are written to follow a colon.
            let mut c = why.chars();
            let first = c.next().filter(|_| !why.starts_with("plugin.json")).map(|f| f.to_uppercase().collect::<String>());
            text(ui, first.map_or(why.clone(), |f| f + c.as_str()), ty::CONTROL, BAD);
            text(ui, S::FAILED_HINT(), ty::CONTROL, TEXT_DIM);
            if button(ui, S::BTN_AGAIN(), BtnSize::Small, false, true) {
                act.push(Action::CheckAgain);
            }
        }
        Status::NeedsRestart => _ = text(ui, S::RESTART_HINT(), ty::CONTROL, WARN),
        _ => {}
    }
    if let Some(a) = m.asks.iter().find(|a| a.new.id == id) {
        ask_rights(ui, m, &a.new, act);
    } else if let Some(o) = m.update_for(pkg) {
        update(ui, m, o, act);
    }
    let mf = pkg.manifest.as_ref().ok();
    let about = |ui: &mut Ui| {
        if let Some(cover) = m.cover_id(id) {
            paint_cover(ui, Some(cover), pkg.name());
        }
        if let Some(f) = mf.filter(|f| !f.description.is_empty()) {
            text(ui, &f.description, ty::BODY, TEXT);
        }
    };
    let mut more = |ui: &mut Ui| {
        if let Some(f) = mf {
            heading(ui, S::RIGHTS());
            rights(ui, f);
            if f.wants_network() {
                ui.horizontal(|ui| {
                    let mut net = m.profile.network(id);
                    if toggle(ui, &mut net) {
                        act.push(Action::Network(id.to_string(), net));
                    }
                    text(ui, S::NETWORK(), ty::CONTROL, TEXT);
                });
            }
        }
        ui.add_space(8.0);
        source(ui, m.origins.get(id), m.from_hub(id));
        ui.add_space(6.0);
        let can = m.can_change_files();
        if button_hint(ui, S::BTN_REMOVE(), false, can, (!can).then(S::ONLY_GAME_CLOSED)) {
            act.push(Action::AskRemove(id.to_string()));
        }
    };
    if m.cover_id(id).is_some() {
        halves(ui, about, more);
    } else {
        about(ui);
        more(ui);
    }
}

fn update(ui: &mut Ui, m: &ModsState, o: &Offer, act: &mut Vec<Action>) {
    panel(ui, ACCENT, |ui| {
        let host = host_version();
        let offer = o.needs_host(&host).map_or(Ok(o), Err);
        let label = format!("{} {}", S::BTN_UPDATE(), o.version_text);
        let w = (ui.available_width() - button_width(ui, &label, BtnSize::Small) - 12.0).max(80.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.allocate_ui_with_layout(vec2(w, H_SMALL), Layout::top_down(Align::LEFT), |ui| {
                ui.set_width(w);
                match &offer {
                    Err(v) => _ = text(ui, needs(v), ty::CONTROL, WARN),
                    Ok(o) if !o.changelog.is_empty() => _ = text(ui, &o.changelog, ty::CONTROL, TEXT),
                    Ok(_) => _ = text(ui, S::NOTE_UPDATE(), ty::CONTROL, TEXT),
                }
            });
            if let Some(o) = install_button(ui, offer, &label, m) {
                act.push(Action::Install(Box::new(o.clone())));
            }
        });
    });
}

/// One line on where a mod is from; `known` when nothing was recorded but the hub has its id.
fn source(ui: &mut Ui, from: Option<&Origin>, known: bool) {
    match from {
        Some(Origin::Hub) => text(ui, S::FROM_HUB(), ty::SMALL, TEXT_DIM),
        Some(Origin::Zip(_)) => text(ui, S::FROM_ZIP(), ty::SMALL, WARN),
        Some(Origin::Index(url)) => text(ui, format!("{} {}", S::FROM_INDEX(), ellipsize_middle(url, 60)), ty::SMALL, WARN),
        None => text(ui, if known { S::FROM_UNKNOWN_HUB() } else { S::FROM_UNKNOWN() }, ty::SMALL, TEXT_DIM),
    };
}

/// Network first and in colour, then the rest.
fn rights(ui: &mut Ui, mf: &Manifest) {
    if mf.permissions.is_empty() {
        text(ui, S::NO_RIGHTS(), ty::CONTROL, TEXT_DIM);
    }
    if mf.wants_network() || !mf.net_hosts.is_empty() {
        text(ui, format!("•  {}", S::PERM_NETWORK()), ty::CONTROL, WARN);
        if !mf.net_hosts.is_empty() {
            text(ui, format!("{} {}", S::NET_HOSTS(), mf.net_hosts.join(", ")), ty::SMALL, TEXT);
        }
        if !mf.net_why.is_empty() {
            text(ui, format!("{} {}", S::NET_WHY(), mf.net_why), ty::SMALL, TEXT);
        }
    }
    for p in mf.permissions.iter().filter(|p| *p != "network") {
        text(ui, format!("•  {}", S::perm(p).unwrap_or(p)), ty::CONTROL, TEXT);
    }
}

pub(super) fn panel<R>(ui: &mut Ui, tint: Color32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let w = ui.available_width() - (ROW_PAD.leftf() + ROW_PAD.rightf()) - 2.0;
    let out = egui::Frame::new()
        .fill(alpha(tint, 22))
        .stroke(Stroke::new(1.0, alpha(tint, 95)))
        .corner_radius(r(R_ROW))
        .inner_margin(ROW_PAD)
        .show(ui, |ui| {
            ui.set_width(w);
            ui.spacing_mut().item_spacing.y = 4.0;
            add(ui)
        })
        .inner;
    ui.add_space(8.0);
    out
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

/// The question before a package goes on or away, above the page.
pub(super) fn confirm(ui: &mut Ui, m: &ModsState, act: &mut Vec<Action>) {
    let (Some(Confirm::Enable(id)) | Some(Confirm::Remove(id))) = &m.confirm else { return };
    let Some(pkg) = m.installed(id) else {
        act.push(Action::Cancel);
        return;
    };
    let enable = matches!(m.confirm, Some(Confirm::Enable(_)));
    let frame = egui::Frame::new()
        .fill(Color32::from_rgb(22, 26, 44))
        .stroke(Stroke::new(1.0, BORDER_STRONG))
        .corner_radius(r(R_CARD))
        .inner_margin(20.0);
    let modal = egui::Modal::new(egui::Id::unique("mod-confirm")).frame(frame).backdrop_color(Color32::from_black_alpha(160));
    let out = modal.show(ui.ctx(), |ui| {
        ui.set_width(440.0);
        ui.spacing_mut().item_spacing.y = 5.0;
        let title = elided(ui, pkg.name(), ty::PLAY, Color32::WHITE, 440.0);
        let (rect, _) = ui.allocate_exact_size(title.size(), Sense::hover());
        ui.painter().galley(rect.min, title, TEXT);
        text(ui, if enable { S::CONFIRM_ENABLE() } else { S::CONFIRM_REMOVE() }, ty::CONTROL, TEXT);
        if let Some(f) = pkg.manifest.as_ref().ok().filter(|_| enable) {
            ui.add_space(4.0);
            rights(ui, f);
            if f.kind == "native" {
                ui.add_space(4.0);
                text(ui, S::CONFIRM_ENABLE_NATIVE(), ty::SMALL, WARN);
            }
        }
        if !enable {
            ui.horizontal(|ui| {
                let mut v = m.remove_data;
                if toggle(ui, &mut v) {
                    act.push(Action::RemoveData(v));
                }
                text(ui, S::ALSO_DELETE_DATA(), ty::CONTROL, TEXT);
            });
        }
        ui.add_space(12.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let (label, can) = if enable { (S::BTN_TURN_ON(), true) } else { (S::BTN_REMOVE_CONFIRM(), m.can_change_files()) };
            if button(ui, label, BtnSize::Small, true, can) {
                act.push(if enable { Action::Enable(id.clone(), true) } else { Action::ConfirmRemove(id.clone()) });
            }
            if button(ui, S::BTN_CANCEL(), BtnSize::Small, false, true) {
                act.push(Action::Cancel);
            }
        });
    });
    if out.backdrop_response.clicked() {
        act.push(Action::Cancel);
    }
}
