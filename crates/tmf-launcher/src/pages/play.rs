//! Play page: primary launch button, visible system readiness cards, and recent replays/tracks.

use std::path::PathBuf;

use egui::{Align, Color32, Layout, Ui, vec2};

use crate::app::{LauncherState, Page, RecentTab, fmt_time};
use crate::branding::{self, APP_NAME};
use crate::strings::{app as SA, play as S};
use crate::theme::{ACCENT_LIGHT, BAD, CARD_GAP, GOOD, H_LARGE, H_SMALL, TEXT, TEXT_DIM, WARN, ty};
use crate::widgets::{
    self, BtnSize, StatusKind, button, card, card_frame, chip, ellipsize_middle, ellipsize_right, font, play_button, row,
    status_badge, text,
};

pub fn show(ui: &mut Ui, st: &mut LauncherState) {
    let mut go_page: Option<Page> = None;
    let mut launch_target: Option<Option<PathBuf>> = None;

    card(ui, |ui, hero_w| {
        let g = &st.settings.graphics;
        let mode = if g.fullscreen { S::SUMMARY_FULLSCREEN() } else { S::SUMMARY_WINDOWED() };
        let fps = if g.vsync {
            S::SUMMARY_VSYNC().to_string()
        } else if g.fps_limit == 0 {
            S::SUMMARY_UNLIMITED().to_string()
        } else {
            format!("{} FPS", g.fps_limit)
        };
        let preset = crate::presets::detect(g).label();
        let summary = format!("{}×{} · {} · {} · {}", g.resolution[0], g.resolution[1], mode, preset, fps);
        let running = st.child.is_some();
        let btn_label = if running { S::BTN_RUNNING() } else { S::BTN_PLAY() };

        let title_block = |ui: &mut Ui, w: f32| {
            ui.allocate_ui_with_layout(vec2(w, 66.0), Layout::top_down(Align::LEFT), |ui| {
                ui.set_width(w);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(egui::RichText::new(APP_NAME).font(font(ty::HERO)).color(Color32::WHITE).strong());
                text(ui, SA::TAGLINE(), ty::CONTROL, TEXT_DIM);
                text(ui, &summary, ty::SMALL, ACCENT_LIGHT);
            });
        };
        let actions = |ui: &mut Ui, launch: &mut Option<Option<PathBuf>>, go: &mut Option<Page>| {
            if play_button(ui, btn_label, !running) {
                *launch = Some(None);
            }
            ui.add_space(8.0);
            if button(ui, S::BTN_GRAPHICS(), BtnSize::Large, false, true) {
                *go = Some(Page::Graphics);
            }
        };

        if hero_w >= 720.0 {
            ui.allocate_ui_with_layout(vec2(hero_w, 66.0), Layout::left_to_right(Align::Center), |ui| {
                let (lg_rect, _) = ui.allocate_exact_size(vec2(62.0, 62.0), egui::Sense::hover());
                widgets::logo(ui.painter(), lg_rect);
                ui.add_space(12.0);
                title_block(ui, (hero_w - 62.0 - 12.0 - 420.0).max(160.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| actions(ui, &mut launch_target, &mut go_page));
            });
        } else {
            ui.horizontal(|ui| {
                let (lg_rect, _) = ui.allocate_exact_size(vec2(56.0, 56.0), egui::Sense::hover());
                widgets::logo(ui.painter(), lg_rect);
                ui.add_space(10.0);
                title_block(ui, (hero_w - 74.0).max(160.0));
            });
            ui.add_space(10.0);
            ui.allocate_ui_with_layout(vec2(hero_w, H_LARGE), Layout::right_to_left(Align::Center), |ui| {
                actions(ui, &mut launch_target, &mut go_page)
            });
        }
    });

    // Three equal status cards: game data, physics DLL, build & client.
    let total_w = ui.available_width();
    let col_w = ((total_w - 2.0 * CARD_GAP) / 3.0).floor().max(180.0);
    let path_chars = (((col_w - 32.0) / 6.6) as usize).clamp(24, 42);
    ui.allocate_ui_with_layout(vec2(total_w, 0.0), Layout::left_to_right(Align::Min), |ui| {
        ui.spacing_mut().item_spacing.x = CARD_GAP;

        let packs_full = st.packs.as_deref().map(|p| st.shown_path(p));
        let packs_detail = packs_full
            .as_deref()
            .map(|p| ellipsize_middle(p, path_chars))
            .unwrap_or_else(|| S::PACKS_MISSING_HINT().to_string());
        status_tile(
            ui,
            col_w,
            S::STATUS_PACKS(),
            if st.packs.is_some() { StatusKind::Good } else { StatusKind::Bad },
            if st.packs.is_some() { S::FOUND() } else { S::MISSING() },
            packs_detail,
            packs_full,
            st.packs.is_none().then_some(S::BTN_PATHS()),
            || go_page = Some(Page::Paths),
        );

        let fv_full = st.shim.found_dir.as_deref().map(|p| st.shown_path(p));
        let fv_detail = fv_full
            .as_deref()
            .map(|p| ellipsize_middle(p, path_chars))
            .unwrap_or_else(|| S::PHYSICS_MISSING_HINT().to_string());
        status_tile(
            ui,
            col_w,
            S::STATUS_PHYSICS(),
            if st.shim.is_ok() { StatusKind::Good } else { StatusKind::Bad },
            if st.shim.is_ok() { S::FOUND() } else { S::MISSING() },
            fv_detail,
            fv_full,
            (!st.shim.is_ok()).then_some(S::BTN_PATHS()),
            || go_page = Some(Page::Paths),
        );

        let client_exe = LauncherState::client_path();
        let (client_detail, client_tip) = if st.client_exists {
            (
                format!("{}\n{}", branding::build_version(), S::CLIENT_READY_HINT()),
                Some(st.shown_path(&client_exe)),
            )
        } else {
            let expected_dir = client_exe
                .parent()
                .map(|d| st.shown_path(d))
                .unwrap_or_else(|| ".".into());
            let short_dir = ellipsize_middle(&expected_dir, path_chars.saturating_sub(12).max(18));
            (
                format!("{}\n{} {}", S::CLIENT_MISSING_TITLE(), S::CLIENT_ABSENT_DIR_PREFIX(), short_dir),
                Some(format!("{}\n{}: {}", S::CLIENT_MISSING_TITLE(), S::CLIENT_EXPECTED_DIR(), expected_dir)),
            )
        };
        status_tile(
            ui,
            col_w,
            S::STATUS_BUILD(),
            if st.client_exists { StatusKind::Good } else { StatusKind::Warn },
            if st.client_exists { S::READY() } else { S::NOT_BUILT() },
            client_detail,
            client_tip,
            None,
            || {},
        );
    });
    ui.add_space(CARD_GAP);

    if let Some((ok, msg)) = &st.launch_status {
        widgets::banner(ui, if *ok { GOOD } else { BAD }, if *ok { TEXT } else { WARN }, msg);
    }

    // Recent library card (fills the remaining height).
    card(ui, |ui, list_w| {
        let (nr, nm) = st.recent.as_ref().map_or((0, 0), |rc| (rc.replays.len(), rc.maps.len()));
        ui.horizontal(|ui| {
            if chip(ui, &format!("{}  {nr}", S::TAB_REPLAYS()), st.recent_tab == RecentTab::Replays) {
                st.recent_tab = RecentTab::Replays;
            }
            if chip(ui, &format!("{}  {nm}", S::TAB_MAPS()), st.recent_tab == RecentTab::Maps) {
                st.recent_tab = RecentTab::Maps;
            }
        });
        ui.add_space(8.0);

        let Some(rc) = &st.recent else {
            text(ui, S::LIB_LOADING(), ty::BODY, TEXT_DIM);
            return;
        };
        if nr == 0 && nm == 0 {
            text(ui, S::LIB_EMPTY(), ty::BODY, TEXT_DIM);
            return;
        }

        let avail_h = (ui.available_height() - CARD_GAP).max(110.0);
        egui::ScrollArea::vertical()
            .id_salt("play_recent_scroll")
            .max_height(avail_h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Gutter for the floating scroll bar.
                ui.set_width(list_w - 10.0);
                match st.recent_tab {
                    RecentTab::Replays => {
                        for e in &rc.replays {
                            let can_watch = st.shot || (st.client_exists && !e.path.as_os_str().is_empty());
                            recent_row(
                                ui,
                                &e.map,
                                &e.player,
                                &e.time_ms.map_or_else(|| "–".into(), fmt_time),
                                (S::ACTION_WATCH(), can_watch),
                                || launch_target = Some(Some(e.path.clone())),
                            );
                        }
                    }
                    RecentTab::Maps => {
                        for m in &rc.maps {
                            let can_drive = st.shot || (st.client_exists && !m.path.as_os_str().is_empty());
                            let sub = format!("{} · {}", m.env, m.author);
                            let right = m.author_ms.map_or_else(String::new, |t| format!("{} {}", S::AUTHOR_TIME(), fmt_time(t)));
                            recent_row(
                                ui,
                                &m.name,
                                &sub,
                                &right,
                                (S::ACTION_DRIVE(), can_drive),
                                || launch_target = Some(Some(m.path.clone())),
                            );
                        }
                    }
                }
            });
    });

    if let Some(p) = go_page {
        st.page = p;
    }
    if let Some(target) = launch_target {
        st.launch(target.as_deref());
    }
}

#[allow(clippy::too_many_arguments)]
fn status_tile(
    ui: &mut Ui,
    width: f32,
    title: &str,
    kind: StatusKind,
    badge: &str,
    detail: String,
    tooltip: Option<String>,
    action: Option<&str>,
    on_action: impl FnOnce(),
) {
    ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::LEFT), |ui| {
        ui.set_width(width);
        card_frame(ui, |ui, inner_w| {
            // Room for the header, two detail lines and an action button, so all three cards are equally tall.
            ui.set_min_height(24.0 + 6.0 + 2.0 * 17.0 + 8.0 + H_SMALL + 4.0);
            let title_w = ui.painter().layout_no_wrap(title.to_string(), font(ty::BODY), TEXT).size().x;
            let badge_w = ui.painter().layout_no_wrap(badge.to_string(), font(ty::SMALL), TEXT).size().x + 26.0;
            if title_w + badge_w + 8.0 <= inner_w {
                ui.horizontal(|ui| {
                    ui.set_width(inner_w);
                    text(ui, title, ty::BODY, TEXT);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| status_badge(ui, kind, badge));
                });
            } else {
                // Narrow window: the badge goes under the title instead of overlapping it.
                text(ui, title, ty::BODY, TEXT);
                ui.horizontal(|ui| status_badge(ui, kind, badge));
            }
            ui.add_space(6.0);
            let resp = ui.add(
                egui::Label::new(egui::RichText::new(detail).font(font(ty::SMALL)).color(TEXT_DIM)).sense(egui::Sense::hover()),
            );
            if let Some(tt) = tooltip {
                resp.on_hover_text(tt);
            }
            if let Some(lbl) = action {
                ui.add_space(8.0);
                if button(ui, lbl, BtnSize::Small, false, true) {
                    on_action();
                }
            }
        });
    });
}

fn recent_row(ui: &mut Ui, title: &str, sub: &str, right: &str, action: (&str, bool), on_click: impl FnOnce()) {
    let clicked = row(ui, |ui, inner_w| {
        let mut clicked = false;
        ui.allocate_ui_with_layout(vec2(inner_w, H_SMALL + 4.0), Layout::left_to_right(Align::Center), |ui| {
            let left_w = (inner_w - 260.0).max(120.0);
            ui.allocate_ui_with_layout(vec2(left_w, H_SMALL + 4.0), Layout::top_down(Align::LEFT), |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                text(ui, ellipsize_right(title, 52), ty::BODY, TEXT);
                text(ui, ellipsize_right(sub, 60), ty::SMALL, TEXT_DIM);
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (lbl, enabled) = action;
                if button(ui, lbl, BtnSize::Small, false, enabled) {
                    clicked = true;
                }
                ui.add_space(8.0);
                if !right.is_empty() {
                    text(ui, right, ty::CONTROL, TEXT);
                }
            });
        });
        clicked
    });
    if clicked {
        on_click();
    }
}
