//! Controls page: input devices, analog stick curve, editable key/pad bindings and the keys of each player in split screen.

use egui::{Align, Layout, Ui, vec2};
use tmf_ui::key_list::{self, Keys};
use tmf_ui::player_keys::{Job, Owner, PadId, PlayerAction, Seat};
use tmf_ui::settings::BindDevice;

use crate::edition::Half;
use crate::app::{CaptureTarget, Clash, InputsTab, LauncherState};
use crate::bindings::{self, BindRow, Group, RowInfo};
use crate::pages::Filter;
use crate::strings::controls as S;
use crate::theme::{BORDER, H_SMALL, TEXT, TEXT_DIM, WARN, ty};
use crate::widgets::{
    BtnSize, StatusKind, TAB_GAP, button, chip, control_text, keybind_slot, row, section_card, setting_row, status_badge, tab, text, text_field,
};

pub fn show(ui: &mut Ui, st: &mut LauncherState, f: &mut Filter) {
    if f.query.is_empty() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = TAB_GAP;
            for (name, view) in [(S::TAB_SETTINGS(), InputsTab::Settings), (S::TAB_PLAYERS(), InputsTab::Players), (S::TAB_ALL_KEYS(), InputsTab::AllKeys)] {
                if tab(ui, name, st.inputs_tab == view) {
                    st.inputs_tab = view;
                    (st.capture, st.clash) = (None, None);
                }
            }
        });
        ui.add_space(14.0);
        if st.inputs_tab == InputsTab::Players {
            players(ui, st);
            return;
        }
        if st.inputs_tab == InputsTab::AllKeys {
            text_field(ui, &mut st.key_search, "key_search", S::KEYS_SEARCH(), 320.0);
            ui.add_space(4.0);
            text(ui, S::KEYS_NOTE(), ty::SMALL, TEXT_DIM);
            ui.add_space(14.0);
            let query = st.key_search.trim().to_lowercase();
            if all_keys(ui, st, &query, true) == 0 {
                text(ui, S::KEYS_NONE(), ty::BODY, TEXT_DIM);
            }
            return;
        }
    }
    settings(ui, st, f);
    if !f.query.is_empty() {
        f.matches += all_keys(ui, st, f.query, false);
    }
}

/// Sections of the list for what the original game does not have.
const OF_MODS: [&str; 6] = ["items", "football", "portal", "photo", "objects", "own"];

/// The list of all keys. `bound`: also the rows whose keys the settings above show. Returns how many rows matched.
fn all_keys(ui: &mut Ui, st: &LauncherState, query: &str, bound: bool) -> usize {
    let c = &st.settings.controls;
    let with_mods = st.edition.has_mods();
    let mut count = 0;
    for section in key_list::SECTIONS.iter().filter(|s| with_mods || !OF_MODS.contains(&s.id)) {
        let whole = section.title.to_lowercase().contains(query);
        let rows: Vec<_> = section
            .rows
            .iter()
            .filter(|r| bound || !matches!(r.keys, Keys::Bound(_)))
            .map(|r| (r.label, r.shown(c), r.shown_pad(c)))
            .filter(|(label, keys, pad)| whole || label.to_lowercase().contains(query) || keys.iter().chain(pad).any(|k| k.to_lowercase().contains(query)))
            .collect();
        if rows.is_empty() {
            continue;
        }
        count += rows.len();
        section_card(ui, section.title, |ui| {
            if !section.note.is_empty() {
                text(ui, section.note, ty::SMALL, TEXT_DIM);
                ui.add_space(4.0);
            }
            for (label, keys, pad) in rows {
                key_row(ui, label, &keys, &pad);
            }
        });
    }
    count
}

/// What it does on the left, then a box for each key and each gamepad button.
fn key_row(ui: &mut Ui, label: &str, keys: &[String], pad: &[String]) {
    let w = ui.available_width();
    let (label_w, keys_w) = ((w * 0.40).floor(), (w * 0.40).floor());
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (part, width) in [(None, label_w), (Some(keys), keys_w), (Some(pad), w - label_w - keys_w)] {
            ui.allocate_ui_with_layout(vec2(width, H_SMALL), Layout::left_to_right(Align::Center).with_main_wrap(part.is_some()), |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                match part {
                    None => drop(text(ui, label, ty::BODY, TEXT)),
                    Some(caps) => caps.iter().for_each(|k| key_cap(ui, k)),
                }
            });
        }
    });
    let y = ui.cursor().min.y;
    ui.painter().hline(ui.max_rect().x_range(), y, egui::Stroke::new(1.0, BORDER));
    ui.add_space(3.0);
}

fn key_cap(ui: &mut Ui, key: &str) {
    let galley = ui.painter().layout_no_wrap(key.to_string(), crate::widgets::font(ty::SMALL), TEXT);
    let (rect, _) = ui.allocate_exact_size(vec2((galley.size().x + 14.0).max(24.0), 22.0), egui::Sense::hover());
    ui.painter().rect(rect, 4.0, crate::theme::SURFACE_ROW, egui::Stroke::new(1.0, BORDER), egui::StrokeKind::Inside);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, TEXT);
}

/// Column of the actions, and of each input.
fn columns(ui: &Ui, inputs: usize) -> (f32, f32) {
    let row_inner_w = ui.available_width().max(280.0);
    let action_w = (row_inner_w * 0.36).clamp(150.0, 250.0);
    (action_w, ((row_inner_w - action_w - 24.0) / inputs.max(3) as f32).floor().clamp(96.0, 185.0))
}

/// Column headers share the widths of the columns, so they sit exactly above the slots.
fn header(ui: &mut Ui, (action_w, slot_w): (f32, f32), names: &[&str]) {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(vec2(action_w, 18.0), Layout::left_to_right(Align::Center), |ui| {
            ui.set_width(action_w);
            text(ui, S::COL_ACTION(), ty::SMALL, TEXT_DIM);
        });
        for col in names {
            let (rect, _) = ui.allocate_exact_size(vec2(slot_w, 18.0), egui::Sense::hover());
            // Over the slot, not over its clear button.
            let center = egui::pos2(rect.left() + (slot_w - H_SMALL - 4.0) / 2.0, rect.center().y);
            ui.painter().text(center, egui::Align2::CENTER_CENTER, *col, crate::widgets::font(ty::SMALL), TEXT_DIM);
        }
    });
    ui.add_space(2.0);
}

fn input_text(device: BindDevice, input: &str) -> String {
    match device {
        BindDevice::Keyboard => key_list::combination(input),
        BindDevice::Pad => bindings::pad_text(input),
    }
}

fn job_text(o: &Owner) -> &'static str {
    match o.job {
        Job::Listed(name) => crate::strings::bindings::label(name),
        _ => o.label(),
    }
}

/// The keys of one player: a half of the keyboard, all gamepads or one of them.
fn players(ui: &mut Ui, st: &mut LauncherState) {
    text(ui, S::PLAYERS_NOTE(), ty::SMALL, TEXT_DIM);
    ui.add_space(8.0);
    let mut seats = vec![(Seat::Left, S::LEFT_HALF().to_string()), (Seat::Right, S::RIGHT_HALF().to_string()), (Seat::Pads, S::ALL_PADS().to_string())];
    seats.extend(st.pads.pads.iter().map(|(_, p)| (Seat::Pad(p.clone()), p.name.clone())));
    for (id, c) in &st.settings.controls.players.controllers {
        if !st.pads.pads.iter().any(|(_, p)| p.id == *id) {
            let seat = Seat::Pad(PadId { id: id.clone(), name: c.name.clone() });
            seats.push((seat, format!("{}{}", c.name, S::PAD_NOT_CONNECTED_SUFFIX())));
        }
    }
    if !seats.iter().any(|(s, _)| *s == st.seat) {
        (st.seat, st.capture, st.clash) = (Seat::Left, None, None);
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for (seat, name) in &seats {
            if chip(ui, name, st.seat == *seat) {
                (st.seat, st.capture, st.clash) = (seat.clone(), None, None);
            }
        }
        if st.seat.device() == BindDevice::Pad && button(ui, S::REFRESH_PADS(), BtnSize::Small, false, true) {
            st.pads.refresh();
        }
    });
    ui.add_space(16.0);
    let title = seats.iter().find(|(s, _)| *s == st.seat).map_or_else(String::new, |(_, n)| n.clone());
    section_card(ui, &title, |ui| {
        let slots = st.seat.slots();
        let names = match st.seat.device() {
            BindDevice::Keyboard => [S::COL_KEY1(), S::COL_KEY2(), S::COL_KEY3()],
            BindDevice::Pad => [S::COL_BUTTON1(), S::COL_BUTTON2(), S::COL_BUTTON3()],
        };
        let widths = columns(ui, slots);
        header(ui, widths, &names[..slots]);
        let with_mods = st.edition.has_mods();
        for a in PlayerAction::ALL.into_iter().filter(|a| with_mods || !PlayerAction::MODES.contains(a)) {
            player_row(ui, st, a, slots, widths);
        }
        if st.settings.controls.player_changed(&st.seat) {
            ui.add_space(6.0);
            if button(ui, S::PLAYER_RESET(), BtnSize::Small, false, true) {
                let seat = st.seat.clone();
                st.settings.controls.reset_player(&seat);
                (st.capture, st.clash) = (None, None);
                st.player_edited();
            }
        }
    });
}

fn player_row(ui: &mut Ui, st: &mut LauncherState, a: PlayerAction, slots: usize, (action_w, slot_w): (f32, f32)) {
    let device = st.seat.device();
    let inputs = st.settings.controls.player_inputs(&st.seat, a);
    let mut clear = None;
    row(ui, |ui, inner_w| {
        ui.vertical(|ui| {
            ui.allocate_ui_with_layout(vec2(inner_w, H_SMALL), Layout::left_to_right(Align::Center), |ui| {
                ui.allocate_ui_with_layout(vec2(action_w, H_SMALL), Layout::left_to_right(Align::Center), |ui| {
                    ui.set_width(action_w);
                    text(ui, a.label(), ty::BODY, TEXT);
                });
                for slot in 0..slots {
                    let target = CaptureTarget::Player(a, slot);
                    let cap = st.capture == Some(target);
                    let shown = match (cap, inputs.get(slot)) {
                        (true, _) if device == BindDevice::Pad => S::BIND_PRESS_PAD().to_string(),
                        (true, _) => S::BIND_PRESS_KEY().to_string(),
                        (_, Some(i)) => input_text(device, i),
                        _ => "–".into(),
                    };
                    let (click, x) = keybind_slot(ui, &shown, cap, inputs.get(slot).is_none(), true, slot_w);
                    if click {
                        (st.capture, st.clash) = (Some(target), None);
                    } else if x {
                        clear = Some(slot);
                    }
                }
            });
            if let Some(c) = st.clash.clone().filter(|c| c.action == a) {
                clash_line(ui, st, c);
                return;
            }
            for i in &inputs {
                if let Some(o) = st.settings.controls.player_owner(&st.seat, a, i, true) {
                    text(ui, S::ALSO().replace("%1", &input_text(device, i)).replace("%2", job_text(&o)), ty::SMALL, WARN);
                }
            }
        });
    });
    if let Some(slot) = clear {
        st.clash = None;
        st.set_player_slot(a, slot, None);
    }
}

/// The question before an input changes hands.
fn clash_line(ui: &mut Ui, st: &mut LauncherState, c: Clash) {
    let message = match &c.owner {
        None => S::CLASH_STICKY(),
        Some(o) if o.reserved => S::CLASH_RESERVED(),
        Some(Owner { player: Some(Seat::Left), .. }) => S::CLASH_USED_LEFT(),
        Some(Owner { player: Some(_), .. }) => S::CLASH_USED_RIGHT(),
        Some(_) => S::CLASH_USED(),
    };
    let what = c.owner.as_ref().map_or("", job_text);
    let message = message.replace("%1", &input_text(st.seat.device(), &c.input)).replace("%2", what);
    let reserved = c.owner.as_ref().is_some_and(|o| o.reserved);
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        control_text(ui, &message, WARN);
        if !reserved && button(ui, S::CLASH_TAKE(), BtnSize::Small, true, true) {
            st.clash = None;
            st.set_player_slot(c.action, c.slot, Some(c.input));
        } else if button(ui, if reserved { S::CLASH_OK() } else { S::CLASH_KEEP() }, BtnSize::Small, false, true) {
            st.clash = None;
        }
    });
}

/// For the pictures: an invented gamepad, and a key that has another job.
pub fn sample(st: &mut LauncherState) {
    let pad = PadId { id: "sample".into(), name: "Xbox Controller".into() };
    st.pads.pads = vec![(0, pad.clone())];
    let c = &mut st.settings.controls;
    c.set_player_inputs(&Seat::Pad(pad), PlayerAction::Item, vec!["DPadUp".into()]);
    c.set_player_inputs(&Seat::Left, PlayerAction::Item, vec!["KeyT".into()]);
    st.seat = Seat::Left;
    let owner = c.player_owner(&st.seat, PlayerAction::Camera1, "KeyE", false);
    st.clash = Some(Clash { action: PlayerAction::Camera1, slot: 1, input: "KeyE".into(), owner });
}

fn settings(ui: &mut Ui, st: &mut LauncherState, f: &mut Filter) {
    // 1. Input devices & analog settings
    let rows = [
        (S::DETECTED_PADS(), None),
        (S::PREFERRED_PAD(), Some(S::PREFERRED_PAD_HINT())),
        (S::DEAD_ZONE(), Some(S::DEAD_ZONE_HINT())),
        (S::SENSITIVITY(), Some(S::SENSITIVITY_HINT())),
        (S::RUMBLE(), Some(S::RUMBLE_HINT())),
        (S::FREEZE_AXES(), Some(S::FREEZE_AXES_HINT())),
    ];
    if f.any(&rows) {
        let mut refresh_pads = false;
        section_card(ui, S::SEC_DEVICES(), |ui| {
            let pads = &st.pads.names;
            if f.visible(S::DETECTED_PADS(), None) {
                setting_row(ui, S::DETECTED_PADS(), None, false, |ui| {
                    if pads.is_empty() {
                        control_text(ui, S::NO_PAD_DETECTED(), TEXT_DIM);
                    } else {
                        for name in pads {
                            status_badge(ui, StatusKind::Good, name);
                        }
                    }
                    refresh_pads = button(ui, S::REFRESH_PADS(), BtnSize::Small, false, true);
                });
            }
            let c = &mut st.settings.controls;
            let mut all: Vec<(Option<String>, String)> = vec![(None, S::PAD_AUTO().to_string())];
            all.extend(pads.iter().map(|n| (Some(n.clone()), n.clone())));
            if let Some(cur) = c.preferred_gamepad.as_ref().filter(|cur| !pads.contains(cur)) {
                all.push((Some(cur.clone()), format!("{cur}{}", S::PAD_NOT_CONNECTED_SUFFIX())));
            }
            f.choice(ui, S::PREFERRED_PAD(), Some(S::PREFERRED_PAD_HINT()), false, &all, &mut c.preferred_gamepad);
            f.slider(ui, S::DEAD_ZONE(), Some(S::DEAD_ZONE_HINT()), false, &mut c.dead_zone, tmf_ui::settings::DEAD_ZONE_RANGE, 0.01, |v| format!("{:.0} %", v * 100.0));
            f.slider(ui, S::SENSITIVITY(), Some(S::SENSITIVITY_HINT()), false, &mut c.sensitivity, tmf_ui::settings::SENSITIVITY_RANGE, 0.5, |v| format!("{v:.1}"));
            f.toggle(ui, S::RUMBLE(), Some(S::RUMBLE_HINT()), false, &mut c.rumble);
            f.toggle(ui, S::FREEZE_AXES(), Some(S::FREEZE_AXES_HINT()), false, &mut c.freeze_unused_axes);
        });
        if refresh_pads {
            st.pads.refresh();
        }
    }

    // 2. Key & gamepad bindings: every row of the original's inputs page, grouped.
    let generic = !f.query.is_empty() && "bindings keyboard gamepad keys".contains(f.query);
    let all_rows = bindings::rows();
    let mut first_card = true;
    let with_mods = st.edition.has_mods();
    for group in Group::ALL.into_iter().filter(|g| with_mods || *g != Group::Modes) {
        let shown: Vec<RowInfo> = all_rows
            .iter()
            .filter(|r| r.group == group)
            .filter(|r| {
                let raw = match r.row {
                    BindRow::Page(n) => n,
                    BindRow::Client(_) | BindRow::Mode(_) => "",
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
            let (action_w, slot_w) = columns(ui, 3);
            header(ui, (action_w, slot_w), &[S::COL_KEY1(), S::COL_KEY2(), S::COL_PAD()]);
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
                let name = crate::widgets::elided(ui, info.label, ty::BODY, TEXT, action_w - 8.0);
                let cut = name.elided;
                let resp = ui.label(name);
                if cut {
                    resp.on_hover_text(info.label);
                }
            });
            for slot in 0..2 {
                let cap = st.capture == Some(CaptureTarget::Key(info.row, slot));
                let shown = if cap { S::BIND_PRESS_KEY().to_string() } else { keys.get(slot).map_or_else(|| "–".into(), |k| tmf_ui::settings::key_label(k)) };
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
