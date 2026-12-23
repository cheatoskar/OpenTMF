//! Controls page: input devices, analog stick curve, editable key/pad bindings, and camera/race defaults.

use egui::{Align, Layout, Ui, vec2};
use tmf_ui::settings::{BindDevice, CameraView, MAX_OPPONENTS, key_label};

use crate::app::{CaptureTarget, LauncherState};
use crate::bindings::{self, BindRow, Group, RowInfo};
use crate::pages::Filter;
use crate::strings::controls as S;
use crate::theme::{H_SMALL, ROW_PAD, TEXT, TEXT_DIM, ty};
use crate::widgets::{
    BtnSize, StatusKind, button, chip, combo, control_text, keybind_slot, row, section_card, setting_row, slider_with_value, status_badge,
    text, toggle,
};

pub fn show(ui: &mut Ui, st: &mut LauncherState, f: &mut Filter) {
    // 1. Input devices & analog settings
    let mut probe = Filter::new(f.query);
    let v_det = probe.visible(S::DETECTED_PADS(), None);
    let v_pref = probe.visible(S::PREFERRED_PAD(), Some(S::PREFERRED_PAD_HINT()));
    let v_dz = probe.visible(S::DEAD_ZONE(), Some(S::DEAD_ZONE_HINT()));
    let v_sn = probe.visible(S::SENSITIVITY(), Some(S::SENSITIVITY_HINT()));
    let v_rm = probe.visible(S::RUMBLE(), Some(S::RUMBLE_HINT()));
    let v_fr = probe.visible(S::FREEZE_AXES(), Some(S::FREEZE_AXES_HINT()));
    if v_det || v_pref || v_dz || v_sn || v_rm || v_fr {
        f.matches += probe.matches;
        let mut refresh_pads = false;
        section_card(ui, S::SEC_DEVICES(), |ui| {
            let pad_names = st.pads.names.clone();
            if v_det {
                setting_row(ui, S::DETECTED_PADS(), None, false, |ui| {
                    if pad_names.is_empty() {
                        control_text(ui, S::NO_PAD_DETECTED(), TEXT_DIM);
                    } else {
                        for name in &pad_names {
                            status_badge(ui, StatusKind::Good, name);
                        }
                    }
                    if button(ui, S::REFRESH_PADS(), BtnSize::Small, false, true) {
                        refresh_pads = true;
                    }
                });
            }
            let c = &mut st.settings.controls;
            if v_pref {
                setting_row(ui, S::PREFERRED_PAD(), Some(S::PREFERRED_PAD_HINT()), false, |ui| {
                    let mut opts: Vec<(Option<String>, String)> = vec![(None, S::PAD_AUTO().to_string())];
                    for name in &pad_names {
                        opts.push((Some(name.clone()), name.clone()));
                    }
                    if let Some(cur) = &c.preferred_gamepad
                        && !pad_names.contains(cur)
                    {
                        opts.push((Some(cur.clone()), format!("{cur}{}", S::PAD_NOT_CONNECTED_SUFFIX())));
                    }
                    let selected = c.preferred_gamepad.as_deref().unwrap_or(S::PAD_AUTO()).to_string();
                    if combo(ui, "ctrl_pref_pad", &selected, 260.0, opts, &mut c.preferred_gamepad) {
                        f.changed = true;
                    }
                });
            }
            if v_dz {
                setting_row(ui, S::DEAD_ZONE(), Some(S::DEAD_ZONE_HINT()), false, |ui| {
                    f.changed |= slider_with_value(ui, &mut c.dead_zone, tmf_ui::settings::DEAD_ZONE_RANGE, 0.01, |v| {
                        format!("{:.0} %", v * 100.0)
                    });
                });
            }
            if v_sn {
                setting_row(ui, S::SENSITIVITY(), Some(S::SENSITIVITY_HINT()), false, |ui| {
                    f.changed |= slider_with_value(ui, &mut c.sensitivity, tmf_ui::settings::SENSITIVITY_RANGE, 0.5, |v| {
                        format!("{v:.1}")
                    });
                });
            }
            if v_rm {
                setting_row(ui, S::RUMBLE(), Some(S::RUMBLE_HINT()), false, |ui| {
                    f.changed |= toggle(ui, &mut c.rumble);
                });
            }
            if v_fr {
                setting_row(ui, S::FREEZE_AXES(), Some(S::FREEZE_AXES_HINT()), false, |ui| {
                    f.changed |= toggle(ui, &mut c.freeze_unused_axes);
                });
            }
        });
        if refresh_pads {
            st.pads.refresh();
        }
    }

    // 2. Key & gamepad bindings: every row of the original's inputs page, grouped.
    let generic = !f.query.is_empty() && "bindings keyboard gamepad keys".contains(f.query);
    let all_rows = bindings::rows();
    let mut first_card = true;
    for group in Group::ALL {
        let shown: Vec<RowInfo> = all_rows
            .iter()
            .filter(|r| r.group == group)
            .filter(|r| {
                let raw = match r.row {
                    BindRow::Page(n) => n,
                    BindRow::Client(_) => "",
                };
                f.query.is_empty() || generic || r.label.to_lowercase().contains(f.query) || raw.to_lowercase().contains(f.query)
            })
            .copied()
            .collect();
        if shown.is_empty() {
            continue;
        }
        f.matches += shown.len();
        if group == Group::Camera && f.query.is_empty() {
            st.camera_keys_y = Some(ui.cursor().min.y - ui.max_rect().top());
        }
        let note = std::mem::take(&mut first_card);
        section_card(ui, group.title(), |ui| {
            // Column headers share the row padding and column widths, so they sit exactly above the slots.
            let row_inner_w = (ui.available_width() - (ROW_PAD.leftf() + ROW_PAD.rightf()) - 2.0).max(280.0);
            let action_w = (row_inner_w * 0.32).clamp(150.0, 250.0);
            let slot_w = ((row_inner_w - action_w - 24.0) / 3.0).floor().clamp(96.0, 185.0);
            // +1: the row frames' stroke. Slot headers are centred over the slot, not its clear button.
            let header_margin = egui::Margin { left: ROW_PAD.left + 1, right: ROW_PAD.right + 1, top: 0, bottom: 0 };
            egui::Frame::new().inner_margin(header_margin).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(vec2(action_w, 18.0), Layout::left_to_right(Align::Center), |ui| {
                        ui.set_width(action_w);
                        text(ui, S::COL_ACTION(), ty::SMALL, TEXT_DIM);
                    });
                    for col in [S::COL_KEY1(), S::COL_KEY2(), S::COL_PAD()] {
                        let (rect, _) = ui.allocate_exact_size(vec2(slot_w, 18.0), egui::Sense::hover());
                        let center = egui::pos2(rect.left() + (slot_w - H_SMALL - 4.0) / 2.0, rect.center().y);
                        ui.painter().text(center, egui::Align2::CENTER_CENTER, col, crate::widgets::font(ty::SMALL), TEXT_DIM);
                    }
                });
            });
            ui.add_space(2.0);
            for info in shown {
                if binding_row(ui, st, info, action_w, slot_w) {
                    st.bindings_edited();
                }
            }
            if note {
                ui.add_space(4.0);
                text(ui, S::BIND_NOTE(), ty::SMALL, TEXT_DIM);
            }
        });
    }

    // 3. Camera & Race defaults
    let mut cprobe = Filter::new(f.query);
    let vc_view = cprobe.visible(S::CAM_VIEW(), None);
    let vc_seat = cprobe.visible(S::CAM3_SEAT(), Some(S::CAM3_SEAT_HINT()));
    let vc_fov = cprobe.visible(S::CAM_FOV(), None);
    let vc_dist = cprobe.visible(S::CAM_DISTANCE(), None);
    let vc_h = cprobe.visible(S::CAM_HEIGHT(), None);
    let vc_sm = cprobe.visible(S::CAM_SMOOTHING(), None);
    let vc_sh = cprobe.visible(S::CAM_SHAKE(), None);
    let vg_gh = cprobe.visible(S::SHOW_GHOSTS(), Some(S::SHOW_GHOSTS_HINT()));
    let vg_op = cprobe.visible(S::OPPONENTS(), Some(S::OPPONENTS_HINT()));
    let vg_max = cprobe.visible(S::MAX_OPPONENTS(), Some(S::MAX_OPPONENTS_HINT()));
    let vg_ask = cprobe.visible(S::ASK_OPPONENTS(), Some(S::ASK_OPPONENTS_HINT()));
    let vg_hlp = cprobe.visible(S::RACE_HELP(), Some(S::RACE_HELP_HINT()));
    if vc_view || vc_seat || vc_fov || vc_dist || vc_h || vc_sm || vc_sh || vg_gh || vg_op || vg_max || vg_ask || vg_hlp {
        section_card(ui, S::SEC_CAMERA(), |ui| {
            if vc_view {
                f.matches += 1;
                setting_row(ui, S::CAM_VIEW(), None, false, |ui| {
                    for v in CameraView::ALL {
                        if chip(ui, v.label(), st.settings.camera.default_view == v) {
                            st.settings.camera.default_view = v;
                            f.changed = true;
                        }
                    }
                });
            }
            // The same switch as the card on the Mods page.
            let mut seat = st.settings.addons.has("firstperson");
            f.toggle(ui, S::CAM3_SEAT(), Some(S::CAM3_SEAT_HINT()), false, &mut seat);
            st.settings.addons.set_if_changed("firstperson", seat);
            f.slider(ui, S::CAM_FOV(), None, false, &mut st.settings.camera.fov_deg, (40.0, 140.0), 1.0, |v| format!("{v:.0}°"));
            f.slider(ui, S::CAM_DISTANCE(), None, false, &mut st.settings.camera.distance, (2.0, 30.0), 0.5, |v| format!("{v:.1} m"));
            f.slider(ui, S::CAM_HEIGHT(), None, false, &mut st.settings.camera.height, (0.0, 10.0), 0.25, |v| format!("{v:.2} m"));
            f.slider(ui, S::CAM_SMOOTHING(), None, false, &mut st.settings.camera.smoothing, (0.0, 1.0), 0.05, |v| format!("{:.0} %", v * 100.0));
            f.toggle(ui, S::CAM_SHAKE(), None, false, &mut st.settings.camera.shake);
            f.toggle(ui, S::SHOW_GHOSTS(), Some(S::SHOW_GHOSTS_HINT()), false, &mut st.settings.profile.show_ghosts);
            f.toggle(ui, S::OPPONENTS(), Some(S::OPPONENTS_HINT()), false, &mut st.settings.game.opponents);
            if vg_max {
                f.matches += 1;
                setting_row(ui, S::MAX_OPPONENTS(), Some(S::MAX_OPPONENTS_HINT()), !st.settings.game.opponents, |ui| {
                    for n in 0..=MAX_OPPONENTS {
                        if chip(ui, &n.to_string(), st.settings.game.max_opponents == n) {
                            st.settings.game.max_opponents = n;
                            f.changed = true;
                        }
                    }
                });
            }
            f.toggle(ui, S::ASK_OPPONENTS(), Some(S::ASK_OPPONENTS_HINT()), false, &mut st.settings.profile.solo_opponents);
            f.toggle(ui, S::RACE_HELP(), Some(S::RACE_HELP_HINT()), false, &mut st.settings.profile.display_race_help);
        });
    }
}

/// One binding row: two key slots and the first pad input. Returns whether a binding was cleared
/// (captures are finished in `LauncherState`).
fn binding_row(ui: &mut Ui, st: &mut LauncherState, info: RowInfo, action_w: f32, slot_w: f32) -> bool {
    let keys = bindings::keys(&st.settings.controls, info.row);
    let pads = bindings::pads(&st.settings.controls, info.row);
    let mut edit: Option<(BindDevice, usize)> = None;
    row(ui, |ui, inner_w| {
        ui.allocate_ui_with_layout(vec2(inner_w, H_SMALL), Layout::left_to_right(Align::Center), |ui| {
            ui.allocate_ui_with_layout(vec2(action_w, H_SMALL), Layout::left_to_right(Align::Center), |ui| {
                ui.set_width(action_w);
                text(ui, info.label, ty::BODY, TEXT);
            });
            for slot in 0..2 {
                let cap = st.capture == Some(CaptureTarget::Key(info.row, slot));
                let shown = if cap { S::BIND_PRESS_KEY().to_string() } else { keys.get(slot).map_or_else(|| "–".into(), |k| key_label(k)) };
                let (click, clear) = keybind_slot(ui, &shown, cap, keys.get(slot).is_none(), !info.analog, slot_w);
                if click {
                    st.capture = Some(CaptureTarget::Key(info.row, slot));
                } else if clear {
                    edit = Some((BindDevice::Keyboard, slot));
                }
            }
            let cap = st.capture == Some(CaptureTarget::Pad(info.row));
            let shown = if cap {
                S::BIND_PRESS_PAD().to_string()
            } else {
                match pads.as_slice() {
                    [] => "–".into(),
                    [one] => bindings::pad_text(one),
                    [first, rest @ ..] => format!("{} +{}", bindings::pad_text(first), rest.len()),
                }
            };
            let (click, clear) = keybind_slot(ui, &shown, cap, pads.is_empty(), !info.analog, slot_w);
            if click {
                st.capture = Some(CaptureTarget::Pad(info.row));
            } else if clear {
                edit = Some((BindDevice::Pad, 0));
            }
        });
    });
    if let Some((device, slot)) = edit {
        bindings::set_slot(&mut st.settings.controls, info.row, device, slot, None);
        return true;
    }
    false
}
