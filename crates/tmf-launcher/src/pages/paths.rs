//! Paths page: editable `paths.toml` configuration with live validation and read-only user data overview.

use std::path::Path;

use egui::{Align, Layout, Ui, vec2};

use crate::app::LauncherState;
use crate::pages::Filter;
use crate::strings::paths as S;
use crate::system;
use crate::theme::{BAD, GOOD, TEXT, TEXT_DIM, WARN, ty};
use crate::widgets::{BtnSize, StatusKind, button, chip, ellipsize_middle, row, section_card, status_badge, text, text_field};

pub fn show(ui: &mut Ui, st: &mut LauncherState, f: &mut Filter) {
    let mut probe = Filter::new(f.query);
    let v_packs = probe.visible(S::PACKS_LABEL(), Some(S::PACKS_HINT()));
    let v_fv = probe.visible(S::FV_LABEL(), Some(S::FV_HINT()));
    let v_lm = probe.visible(S::LIGHTMAP_LABEL(), Some(S::LIGHTMAP_HINT()));
    let v_cache = probe.visible(S::CACHE_LABEL(), Some(S::CACHE_HINT()));
    let v_ff = probe.visible(S::FFMPEG_LABEL(), Some(S::FFMPEG_HINT()));
    if v_packs || v_fv || v_lm || v_cache || v_ff {
        f.matches += probe.matches;
        section_card(ui, S::SEC_CONFIG(), |ui| {
            let client_exe = crate::app::LauncherState::client_path(st.edition);
            let packs_err = st.paths_draft.packs_error();
            let fv_err = st.paths_draft.fv_error(&client_exe);
            let ff_err = st.paths_draft.ffmpeg_error();

            if v_packs {
                let effective = st.paths_draft.effective_packs().map(|p| st.shown_path(&p));
                // The registry, the usual folders and Steam often name the same one.
                let mut seen = std::collections::HashSet::new();
                let candidates: Vec<String> = tmf_paths::packs_candidates()
                    .into_iter()
                    .filter(|p| tmf_paths::is_packs_dir(p) && p.canonicalize().is_ok_and(|c| seen.insert(c)))
                    .take(3)
                    .map(|p| st.shown_path(&p))
                    .collect();
                let mut val = st.paths_draft.packs.clone();
                if path_row(
                    ui,
                    "packs",
                    S::PACKS_LABEL(),
                    S::PACKS_HINT(),
                    &mut val,
                    if packs_err.is_none() { StatusKind::Good } else { StatusKind::Bad },
                    if packs_err.is_none() { S::BADGE_FOUND() } else { S::BADGE_MISSING() },
                    effective.as_deref(),
                    packs_err.as_deref(),
                    &candidates,
                ) {
                    st.paths_draft.packs = val;
                    st.paths_dirty = true;
                }
            }

            if v_fv {
                let fv_ov = st.paths_draft.fv_override();
                let shim = system::detect_fv_shim(fv_ov.as_deref(), &client_exe);
                let effective = shim.found_dir.as_deref().map(|p| st.shown_path(p));
                let fv_detail_err = fv_err.as_ref().map(|e| {
                    if shim.searched.is_empty() {
                        e.clone()
                    } else {
                        let dirs: Vec<String> = shim.searched.iter().take(2).map(|p| st.shown_path(p)).collect();
                        format!("{e} (missing: {}; checked: {})", shim.missing_files.join(", "), dirs.join("; "))
                    }
                });
                let candidates: Vec<String> = tmf_paths::fv_dist_dirs()
                    .into_iter()
                    .filter(|d| system::validate_fv_dir(d).is_ok())
                    .take(3)
                    .map(|p| st.shown_path(&p))
                    .collect();
                let mut val = st.paths_draft.fv_dist.clone();
                if path_row(
                    ui,
                    "fv_dist",
                    S::FV_LABEL(),
                    S::FV_HINT(),
                    &mut val,
                    if fv_err.is_none() { StatusKind::Good } else { StatusKind::Bad },
                    if fv_err.is_none() { S::BADGE_FOUND() } else { S::BADGE_MISSING() },
                    effective.as_deref(),
                    fv_detail_err.as_deref(),
                    &candidates,
                ) {
                    st.paths_draft.fv_dist = val;
                    st.paths_dirty = true;
                }
            }

            if v_lm {
                let mut val = st.paths_draft.lightmap_cache.clone();
                let trimmed = val.trim().to_string();
                let is_empty = trimmed.is_empty();
                let missing = !is_empty && !Path::new(&trimmed).is_dir();
                let kind = if is_empty || !missing { StatusKind::Neutral } else { StatusKind::Warn };
                let badge = if is_empty { S::BADGE_AUTO() } else { S::BADGE_SET() };
                if path_row(
                    ui,
                    "lightmap",
                    S::LIGHTMAP_LABEL(),
                    S::LIGHTMAP_HINT(),
                    &mut val,
                    kind,
                    badge,
                    None,
                    missing.then_some(S::FOLDER_NOT_YET()),
                    &[],
                ) {
                    st.paths_draft.lightmap_cache = val;
                    st.paths_dirty = true;
                }
            }

            if v_cache {
                let effective = tmf_paths::cache_dir().map(|p| st.shown_path(&p));
                let mut val = st.paths_draft.cache_dir.clone();
                let badge = if val.trim().is_empty() { S::BADGE_DEFAULT() } else { S::BADGE_OWN() };
                if path_row(
                    ui,
                    "cache",
                    S::CACHE_LABEL(),
                    S::CACHE_HINT(),
                    &mut val,
                    StatusKind::Neutral,
                    badge,
                    effective.as_deref(),
                    None,
                    &[],
                ) {
                    st.paths_draft.cache_dir = val;
                    st.paths_dirty = true;
                }
            }

            if v_ff {
                let mut val = st.paths_draft.ffmpeg.clone();
                let found_auto = tmf_paths::ffmpeg_candidates().into_iter().find(|p| p.is_file());
                let eff = found_auto.as_deref().map(|p| st.shown_path(p));
                let badge = if !val.trim().is_empty() {
                    if ff_err.is_none() { S::BADGE_FOUND() } else { S::BADGE_MISSING() }
                } else if eff.is_some() {
                    S::BADGE_FOUND()
                } else {
                    S::BADGE_OPTIONAL()
                };
                let kind = if ff_err.is_some() {
                    StatusKind::Warn
                } else if eff.is_some() || !val.trim().is_empty() {
                    StatusKind::Good
                } else {
                    StatusKind::Neutral
                };
                if path_row(
                    ui,
                    "ffmpeg",
                    S::FFMPEG_LABEL(),
                    S::FFMPEG_HINT(),
                    &mut val,
                    kind,
                    badge,
                    eff.as_deref(),
                    ff_err.as_deref(),
                    &[],
                ) {
                    st.paths_draft.ffmpeg = val;
                    st.paths_dirty = true;
                }
            }

            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if button(ui, S::BTN_SAVE(), BtnSize::Regular, true, !st.shot && st.paths_dirty) {
                    st.save_paths();
                }
                if button(ui, S::BTN_RESET(), BtnSize::Regular, false, !st.shot) {
                    st.paths_draft = Default::default();
                    st.save_paths();
                }
                if let Some((ok, msg)) = &st.paths_status {
                    text(ui, msg, ty::CONTROL, if *ok { GOOD } else { BAD });
                }
            });
        });
    }

    if f.query.is_empty() || "folders data settings library documents".contains(f.query) {
        f.matches += 1;
        section_card(ui, S::SEC_OWN(), |ui| {
            let data_dir = tmf_paths::data_dir().map_or_else(|| S::NOT_DETECTED().into(), |p| st.shown_path(&p));
            readonly_row(ui, S::DATA_DIR(), &data_dir);
            readonly_row(ui, S::SETTINGS_FILE(), &st.shown_path(&st.settings_path));
            readonly_row(ui, S::PATHS_FILE(), &st.shown_path(&st.paths_file));
            let cache = tmf_paths::library_cache_file().map_or_else(|| S::NOT_DETECTED().into(), |p| st.shown_path(&p));
            readonly_row(ui, S::LIB_CACHE(), &cache);

            let user_dirs = tmf_paths::user_dirs();
            let user_txt = if user_dirs.is_empty() {
                S::NOT_DETECTED().to_string()
            } else {
                user_dirs.iter().map(|p| st.shown_path(p)).collect::<Vec<_>>().join("  ·  ")
            };
            readonly_row(ui, S::USER_DIRS(), &user_txt);
            ui.add_space(4.0);
            text(ui, S::USER_DIRS_NOTE(), ty::SMALL, TEXT_DIM);
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn path_row(
    ui: &mut Ui,
    id: &str,
    label: &str,
    hint: &str,
    value: &mut String,
    kind: StatusKind,
    badge: &str,
    effective: Option<&str>,
    error: Option<&str>,
    candidates: &[String],
) -> bool {
    row(ui, |ui, inner_w| {
        let mut changed = false;
        ui.horizontal(|ui| {
            let title_w = (inner_w - 118.0).max(160.0);
            ui.allocate_ui_with_layout(vec2(title_w, 0.0), Layout::top_down(Align::LEFT), |ui| {
                ui.set_width(title_w);
                ui.spacing_mut().item_spacing.y = 2.0;
                text(ui, label, ty::BODY, TEXT);
                text(ui, hint, ty::SMALL, TEXT_DIM);
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| status_badge(ui, kind, badge));
        });
        ui.add_space(4.0);
        changed |= text_field(ui, value, ("path_edit", id), S::AUTO_PLACEHOLDER(), inner_w).changed();
        if let Some(eff) = effective
            && value.trim().is_empty()
        {
            text(ui, format!("{} {eff}", S::EFFECTIVE_PREFIX()), ty::SMALL, TEXT_DIM);
        }
        if !candidates.is_empty() {
            ui.horizontal_wrapped(|ui| {
                text(ui, S::CANDIDATES_LABEL(), ty::SMALL, TEXT_DIM);
                let max_chip_chars = ((inner_w / 7.5) as usize).clamp(32, 62);
                for c in candidates {
                    let shown = ellipsize_middle(c, max_chip_chars);
                    if chip(ui, &shown, value.trim() == c) {
                        *value = c.clone();
                        changed = true;
                    }
                }
            });
        }
        if let Some(err) = error {
            text(ui, err, ty::SMALL, WARN);
        }
        changed
    })
}

fn readonly_row(ui: &mut Ui, key: &str, value: &str) {
    row(ui, |ui, inner_w| {
        let max_val_chars = ((inner_w * 0.58 / 6.6) as usize).clamp(28, 72);
        let shown = ellipsize_middle(value, max_val_chars);
        ui.horizontal(|ui| {
            text(ui, key, ty::BODY, TEXT);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let resp = ui.add(
                    egui::Label::new(egui::RichText::new(&shown).font(crate::widgets::font(ty::SMALL)).color(TEXT_DIM))
                        .sense(egui::Sense::hover()),
                );
                if shown != value {
                    resp.on_hover_text(value);
                }
            });
        });
    });
}
