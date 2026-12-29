//! Rows of the binding editor on the Inputs page: every action of the original's inputs page
//! (`tmf_ui::settings::page_actions`) plus the client's own extras, edited through the list API of `Controls`
//! (`inputs`/`assign`/`clear`), so the client sees exactly what the original's inputs page would store.

use tmf_ui::player_keys::{PlayerAction, Seat};
use tmf_ui::settings::{BindDevice, Controls, FREE_CAMERA_ACTIONS, GameAction, GpButton, page_actions};

use crate::strings::bindings as S;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BindRow {
    /// An action of the original's list, by its table name.
    Page(&'static str),
    /// A client extra without an entry in the original's list (kept in the `keyboard`/`gamepad` maps only).
    Client(GameAction),
    /// A key of the added modes, on the whole keyboard and on all gamepads (`tmf_ui::player_keys`).
    Mode(PlayerAction),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group {
    Driving,
    Camera,
    Modes,
    Other,
}

impl Group {
    pub const ALL: [Group; 4] = [Group::Driving, Group::Camera, Group::Modes, Group::Other];

    pub fn title(self) -> &'static str {
        match self {
            Group::Driving => S::SEC_DRIVING(),
            Group::Camera => S::SEC_CAMERA(),
            Group::Modes => S::SEC_MODES(),
            Group::Other => S::SEC_OTHER(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct RowInfo {
    pub row: BindRow,
    pub label: &'static str,
    /// Analogue actions are bound to a stick axis, which the launcher cannot capture.
    pub analog: bool,
    pub group: Group,
}

const DRIVING: [&str; 9] = [
    "Give up",
    "Respawn",
    "Accelerate",
    "Brake",
    "Accelerate (analog)",
    "Steer left",
    "Steer right",
    "Steer (analog)",
    "Horn",
];

fn group_of(name: &str) -> Group {
    let n = name.to_lowercase();
    if DRIVING.contains(&name) {
        Group::Driving
    } else if n.contains("camera") || n.contains("cam ") || n.contains("head track") {
        Group::Camera
    } else {
        Group::Other
    }
}

/// All rows in display order: groups in `Group::ALL` order, the original's table order inside a group, except that
/// the free-camera keys lead the camera group (forward, back, left, right, up, down).
pub fn rows() -> Vec<RowInfo> {
    let mut v: Vec<RowInfo> = page_actions()
        .map(|(name, analog)| RowInfo { row: BindRow::Page(name), label: S::label(name), analog, group: group_of(name) })
        .collect();
    v.extend(
        GameAction::ALL
            .into_iter()
            .filter(|a| a.original_name().is_none())
            .map(|a| RowInfo { row: BindRow::Client(a), label: a.label(), analog: false, group: Group::Camera }),
    );
    v.extend(PlayerAction::MODES.map(|a| RowInfo { row: BindRow::Mode(a), label: a.label(), analog: false, group: Group::Modes }));
    let rank = |r: &RowInfo| {
        let free = match r.row {
            BindRow::Page(n) => FREE_CAMERA_ACTIONS.iter().position(|f| *f == n),
            BindRow::Client(_) | BindRow::Mode(_) => None,
        };
        (Group::ALL.iter().position(|g| *g == r.group), free.unwrap_or(FREE_CAMERA_ACTIONS.len()))
    };
    v.sort_by_key(rank);
    v
}

pub fn keys(c: &Controls, row: BindRow) -> Vec<String> {
    match row {
        BindRow::Page(n) => c.inputs(n, BindDevice::Keyboard),
        BindRow::Client(a) => c.keys(a).to_vec(),
        BindRow::Mode(a) => c.player_inputs(&Seat::Keyboard, a),
    }
}

/// Pad inputs as stored in the list (`GpButton` debug names or axis names).
pub fn pads(c: &Controls, row: BindRow) -> Vec<String> {
    match row {
        BindRow::Page(n) => c.inputs(n, BindDevice::Pad),
        BindRow::Client(a) => c.buttons(a).iter().map(|b| format!("{b:?}")).collect(),
        BindRow::Mode(a) => c.player_inputs(&Seat::Pads, a),
    }
}

/// `RightTrigger2` -> `RT`; axes as words (`LeftStickX` -> `Left stick X`).
pub fn pad_text(name: &str) -> String {
    if let Some(b) = GpButton::from_name(name) {
        return b.label().to_string();
    }
    let mut words: Vec<String> = Vec::new();
    for ch in name.chars() {
        match words.last_mut() {
            Some(w) if !ch.is_ascii_uppercase() => w.push(ch),
            _ => words.push(ch.to_string()),
        }
    }
    let lower = |(i, w): (usize, String)| if i > 0 && w.len() > 1 { w.to_lowercase() } else { w };
    words.into_iter().enumerate().map(lower).collect::<Vec<_>>().join(" ")
}

/// Replaces slot `slot` of the row's inputs on `device` (or appends), or removes it with `input = None`.
/// The keyboard has two slots; the pad shows its first input, further pad inputs stay.
pub fn set_slot(c: &mut Controls, row: BindRow, device: BindDevice, slot: usize, input: Option<&str>) {
    let old = match device {
        BindDevice::Keyboard => keys(c, row),
        BindDevice::Pad => pads(c, row),
    };
    let mut want = with_slot(old, slot, input);
    if device == BindDevice::Keyboard {
        want.truncate(2);
    }
    set_inputs(c, row, device, &want);
}

/// `have` with `input` in this slot, or behind the others; `None` empties it.
pub fn with_slot(mut have: Vec<String>, slot: usize, input: Option<&str>) -> Vec<String> {
    match input {
        Some(i) => {
            have.retain(|w| w != i);
            if slot < have.len() {
                have[slot] = i.to_string();
            } else {
                have.push(i.to_string());
            }
        }
        None if slot < have.len() => {
            have.remove(slot);
        }
        None => {}
    }
    have
}

fn set_inputs(c: &mut Controls, row: BindRow, device: BindDevice, want: &[String]) {
    if let BindRow::Mode(a) = row {
        let seat = if device == BindDevice::Keyboard { Seat::Keyboard } else { Seat::Pads };
        return c.set_player_inputs(&seat, a, want.to_vec());
    }
    // An input belongs to one action: take it from the client extras' maps first (the list API handles the list).
    for a in GameAction::ALL.into_iter().filter(|a| a.original_name().is_none() && row != BindRow::Client(*a)) {
        match device {
            BindDevice::Keyboard => {
                if let Some(v) = c.keyboard.get_mut(&a) {
                    v.retain(|k| !want.contains(k));
                }
            }
            BindDevice::Pad => {
                if let Some(v) = c.gamepad.get_mut(&a) {
                    v.retain(|b| !want.contains(&format!("{b:?}")));
                }
            }
        }
    }
    match row {
        BindRow::Page(n) => {
            c.clear(n, device);
            // `assign` puts the new input first and keeps the first old one, so assigning in reverse gives `want`.
            for i in want.iter().rev() {
                c.assign(n, device, i);
            }
        }
        BindRow::Mode(_) => {}
        BindRow::Client(a) => {
            c.bindings.retain(|b| b.device != device || !want.contains(&b.input));
            c.sync_maps();
            c.take_from_modes(device, want);
            match device {
                BindDevice::Keyboard => {
                    c.keyboard.insert(a, want.to_vec());
                }
                BindDevice::Pad => {
                    c.gamepad.insert(a, want.iter().filter_map(|n| GpButton::from_name(n)).collect());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_action_has_a_row_and_a_readable_label() {
        let rows = rows();
        assert_eq!(rows.iter().filter(|r| matches!(r.row, BindRow::Page(_))).count(), page_actions().count());
        assert!(rows.iter().any(|r| r.row == BindRow::Client(GameAction::CameraNext)));
        // Raw table names give themselves away: "CameraUp", "Camera Key 2", "Spectator camera : Free", "Next score page ".
        for r in &rows {
            let l = r.label;
            let camel = !l.contains(' ') && l.chars().skip(1).any(|c| c.is_ascii_uppercase());
            assert!(!camel && !l.contains(" Key ") && !l.contains(" : ") && l == l.trim(), "raw label {l:?}");
        }
        let cam: Vec<_> = rows.iter().filter(|r| r.group == Group::Camera).take(6).map(|r| r.row).collect();
        assert_eq!(cam, FREE_CAMERA_ACTIONS.map(BindRow::Page));
        assert_eq!(rows.first().map(|r| r.group), Some(Group::Driving));
    }

    #[test]
    fn slots_edit_the_list_and_keep_the_driving_maps_in_step() {
        let mut c = Controls::default();
        let fwd = BindRow::Page("Camera Key 8");
        assert_eq!(keys(&c, fwd), ["Digit8", "Numpad8"]);
        set_slot(&mut c, fwd, BindDevice::Keyboard, 1, Some("KeyI"));
        assert_eq!(keys(&c, fwd), ["Digit8", "KeyI"]);
        set_slot(&mut c, fwd, BindDevice::Keyboard, 0, None);
        assert_eq!(keys(&c, fwd), ["KeyI"]);

        // Taking a driving key moves it, and the client's map follows.
        set_slot(&mut c, fwd, BindDevice::Keyboard, 0, Some("ArrowUp"));
        assert_eq!(keys(&c, fwd)[0], "ArrowUp");
        assert_eq!(c.keys(GameAction::Accelerate), ["ShiftRight"]);

        let accel = BindRow::Page("Accelerate");
        set_slot(&mut c, accel, BindDevice::Pad, 0, Some("North"));
        assert_eq!(pads(&c, accel), ["North", "South"]);
        assert_eq!(c.buttons(GameAction::Accelerate), [GpButton::North, GpButton::South]);
        assert!(pads(&c, BindRow::Page("Respawn")).is_empty());

        // Client extra: its key leaves the list, and a list action takes it back from the map.
        let next = BindRow::Client(GameAction::CameraNext);
        set_slot(&mut c, next, BindDevice::Keyboard, 0, Some("KeyS"));
        assert!(keys(&c, BindRow::Page("Save replay")).is_empty());
        set_slot(&mut c, BindRow::Page("Save replay"), BindDevice::Keyboard, 0, Some("KeyS"));
        assert!(keys(&c, next).is_empty());
        // A key of the added modes, which the other two take back too.
        let jump = BindRow::Mode(PlayerAction::Jump);
        for (row, key) in [(BindRow::Page("Save replay"), "KeyS"), (next, "KeyK")] {
            set_slot(&mut c, jump, BindDevice::Keyboard, 0, Some(key));
            assert_eq!((keys(&c, jump), keys(&c, BindRow::Page("Save replay")).len()), (vec![key.to_string()], usize::from(key != "KeyS")));
            set_slot(&mut c, row, BindDevice::Keyboard, 0, Some(key));
            assert_eq!(keys(&c, jump), ["KeyE"]);
        }
    }

    #[test]
    fn pad_inputs_read_well() {
        assert_eq!(pad_text("RightTrigger2"), "RT");
        assert_eq!(pad_text("LeftStickX"), "Left stick X");
    }
}
