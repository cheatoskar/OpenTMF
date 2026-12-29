//! Every key of the game, the added modes and the editors in one list, for the overviews in the launcher and in the game.
//! Race keys come from the player's settings, the others are fixed in the code; tests beside that code compare both
//! (`tmf-client` `input.rs`, `tmf-editor-app` `key_overview.rs`).

use std::sync::LazyLock;

use crate::player_keys::{PlayerAction, Seat};
use crate::settings::{BindDevice, Controls, GpButton, key_label};

/// How a row knows its keys.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Keys {
    /// An action of the inputs page (`settings::INPUT_ACTIONS`).
    Bound(&'static str),
    /// Alternatives, each `Ctrl+KeyZ`: key names as in the settings, or `Mouse…`, `Wheel`; `#` before plain words.
    Fixed(&'static [&'static str]),
    /// A key of the added modes, for the whole keyboard and every controller.
    Mode(PlayerAction),
    /// The same with a mouse button that always does it.
    Click(PlayerAction, &'static str),
    /// A half of the keyboard in split screen.
    Left(&'static [PlayerAction]),
    Right(&'static [PlayerAction]),
}

#[derive(Clone, Copy, Debug)]
pub struct Row {
    pub label: &'static str,
    pub keys: Keys,
    pub pad: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub struct Section {
    pub id: &'static str,
    pub title: &'static str,
    /// When these keys count.
    pub note: &'static str,
    pub rows: &'static [Row],
}

/// Where nobody chose a key for an item: the first of these without another job.
pub const ITEM_KEYS: [&str; 3] = ["KeyQ", "KeyX", "Slash"];
pub const ITEM_BUTTONS: [GpButton; 4] = [GpButton::LeftTrigger, GpButton::RightTrigger, GpButton::Select, GpButton::RightTrigger2];
/// The same for the jump, after the item's. Not the space bar: it opens the chat.
pub const JUMP_KEYS: [&str; 4] = ["KeyE", "KeyX", "Period", "Slash"];
pub const JUMP_BUTTONS: [GpButton; 5] = [GpButton::RightTrigger, GpButton::LeftTrigger, GpButton::LeftThumb, GpButton::Select, GpButton::LeftTrigger2];

/// Keys the client adds to the original's while the action has its default keys; they win over other defaults.
pub const EXTRA_KEYS: [(&str, &str); 8] = [
    ("Accelerate", "KeyW"),
    ("Brake", "KeyS"),
    ("Steer left", "KeyA"),
    ("Steer right", "KeyD"),
    ("Respawn", "NumpadEnter"),
    ("Give up", "KeyR"),
    ("Horn", "KeyH"),
    (FREE_CAMERA, "KeyF"),
];

/// The key 7 may change, F stays the free camera unless it gets another job.
const FREE_CAMERA: &str = "Camera Key 7";

/// The same for flying, beside what the key does in a race.
const FLY_KEYS: [(&str, &str); 4] = [("Camera Key 8", "KeyW"), ("Camera Key 5", "KeyS"), ("Camera Key 4", "KeyA"), ("Camera Key 6", "KeyD")];

const fn bound(label: &'static str, action: &'static str) -> Row {
    Row { label, keys: Keys::Bound(action), pad: "" }
}

const fn fixed(label: &'static str, keys: &'static [&'static str]) -> Row {
    Row { label, keys: Keys::Fixed(keys), pad: "" }
}

const fn left(label: &'static str, does: &'static [PlayerAction]) -> Row {
    Row { label, keys: Keys::Left(does), pad: "" }
}

const fn right(label: &'static str, does: &'static [PlayerAction]) -> Row {
    Row { label, keys: Keys::Right(does), pad: "" }
}

const DRIVE: &[PlayerAction] = &[PlayerAction::Accelerate, PlayerAction::Brake, PlayerAction::SteerLeft, PlayerAction::SteerRight];
const VIEWS: &[PlayerAction] = &[PlayerAction::Camera1, PlayerAction::Camera2, PlayerAction::Camera3];

const fn padded(label: &'static str, keys: &'static [&'static str], pad: &'static str) -> Row {
    Row { label, keys: Keys::Fixed(keys), pad }
}

pub const SECTIONS: [Section; 14] = [
    Section {
        id: "race",
        title: "Race",
        note: "",
        rows: &[
            bound("Accelerate", "Accelerate"),
            bound("Brake", "Brake"),
            bound("Steer left", "Steer left"),
            bound("Steer right", "Steer right"),
            bound("Steer with the stick", "Steer (analog)"),
            bound("Back to the last checkpoint", "Respawn"),
            bound("Start again", "Give up"),
            bound("Horn", "Horn"),
            bound("Camera 1", "Camera key 1"),
            bound("Camera 2", "Camera Key 2"),
            bound("Camera 3", "Camera Key 3"),
            bound("Free camera", "Camera Key 7"),
            bound("Show or hide the ghost", "Show/hide ghost"),
            bound("Show or hide the opponents", "Show/hide opponents"),
            bound("Show or hide the car names", "Show/hide car names"),
            bound("Scores", "Show/hide scores"),
            bound("Screenshot", "Do screenShot"),
            bound("Menu", "Menu"),
            fixed("OpenTMF menu: mods, look, settings", &["Insert"]),
            fixed("V-Sync on or off", &["KeyV"]),
            fixed("Mouse free or held in the window", &["KeyM"]),
        ],
    },
    Section {
        id: "free",
        title: "Free camera",
        note: "Look around with the mouse.",
        rows: &[
            bound("Forward", "Camera Key 8"),
            bound("Back", "Camera Key 5"),
            bound("Left", "Camera Key 4"),
            bound("Right", "Camera Key 6"),
            bound("Up", "CameraUp"),
            bound("Down", "CameraDown"),
        ],
    },
    Section {
        id: "split",
        title: "Split screen",
        note: "Two players at one keyboard. Further players use a gamepad each.",
        rows: &[
            left("Left half: drive", DRIVE),
            left("Left half: last checkpoint", &[PlayerAction::Respawn]),
            left("Left half: start again", &[PlayerAction::Restart]),
            left("Left half: next camera", &[PlayerAction::CameraNext]),
            left("Left half: cameras 1 to 3", VIEWS),
            left("Left half: use an item", &[PlayerAction::Item]),
            left("Left half: jump (Car Football)", &[PlayerAction::Jump]),
            left("Left half: first and second portal", &[PlayerAction::Portal1, PlayerAction::Portal2]),
            right("Right half: drive", DRIVE),
            right("Right half: last checkpoint", &[PlayerAction::Respawn]),
            right("Right half: start again", &[PlayerAction::Restart]),
            right("Right half: next camera", &[PlayerAction::CameraNext]),
            right("Right half: cameras 1 to 3", VIEWS),
            right("Right half: use an item", &[PlayerAction::Item]),
            right("Right half: jump (Car Football)", &[PlayerAction::Jump]),
            right("Right half: first and second portal", &[PlayerAction::Portal1, PlayerAction::Portal2]),
        ],
    },
    Section {
        id: "items",
        title: "Items",
        note: "Races with item boxes. The key is also shown beside the item.",
        rows: &[Row { label: "Use the item", keys: Keys::Mode(PlayerAction::Item), pad: "" }],
    },
    Section {
        id: "football",
        title: "Car Football",
        note: "On tracks with a pitch. In the air the pedals tilt the nose and steering turns the car; with the jump key held after the second jump it rolls.",
        rows: &[
            Row { label: "Boost while held", keys: Keys::Mode(PlayerAction::Item), pad: "" },
            Row { label: "Jump, again in the air", keys: Keys::Mode(PlayerAction::Jump), pad: "" },
            padded("Nose up or down in the air", &["#Brake", "#Accelerate"], "Left stick"),
        ],
    },
    Section {
        id: "portal",
        title: "Portals",
        note: "With the portal mod.",
        rows: &[
            Row { label: "First portal", keys: Keys::Click(PlayerAction::Portal1, "MouseLeft"), pad: "" },
            Row { label: "Second portal", keys: Keys::Click(PlayerAction::Portal2, "MouseRight"), pad: "" },
            padded("Aim", &["Mouse"], "Right stick"),
            fixed("Look closer while held", &["KeyC"]),
        ],
    },
    Section {
        id: "photo",
        title: "Photo mode",
        note: "In a race with the TMVS look, not in split screen.",
        rows: &[
            fixed("Photo mode on or off", &["F6"]),
            fixed("Compare with and without the look", &["Shift+F6"]),
            fixed("Take the picture", &["F12"]),
            fixed("Focus on this point", &["MouseMiddle"]),
            fixed("Focus off", &["Ctrl+MouseMiddle"]),
            fixed("Blur of the background", &["Ctrl+Wheel"]),
            fixed("Zoom", &["Shift+Wheel"]),
            fixed("Zoom off", &["Shift+MouseMiddle"]),
            fixed("Move the dividing line", &["Ctrl+Shift+Wheel"]),
            fixed("Leave", &["Escape"]),
        ],
    },
    Section {
        id: "server",
        title: "On a server",
        note: "",
        rows: &[
            bound("Write", "Chat"),
            fixed("Send", &["Enter"]),
            fixed("Stop writing", &["Escape"]),
            bound("Show or hide the chat", "Open/close chat"),
            bound("Vote yes", "_Vote Yes"),
            bound("Vote no", "_Vote No"),
            fixed("Show or hide the server's panels", &["KeyP"]),
        ],
    },
    Section {
        id: "replay",
        title: "Watching a replay",
        note: "",
        rows: &[fixed("5 seconds back", &["Comma"]), fixed("5 seconds forward", &["Period"])],
    },
    Section {
        id: "editor",
        title: "Track editor",
        note: "",
        rows: &[
            fixed("Move the cursor", &["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"]),
            fixed("Higher and lower", &["Wheel", "PageUp", "PageDown"]),
            fixed("Place the block", &["Space", "MouseLeft"]),
            fixed("Turn the block", &["ControlRight", "MouseRight"]),
            fixed("Remove the block", &["Delete"]),
            fixed("Eraser on or off", &["KeyX"]),
            fixed("Take the block under the cursor", &["KeyI"]),
            fixed("Block or folder in the bar", &["#1-9"]),
            fixed("Next or previous block", &["Tab", "Shift+Tab"]),
            fixed("One folder up", &["Backquote"]),
            fixed("Copy: first and second corner", &["KeyC"]),
            fixed("Paste the copy", &["KeyV"]),
            fixed("Undo", &["KeyU", "Ctrl+KeyZ"]),
            fixed("Redo", &["KeyR", "Ctrl+KeyY", "Ctrl+Shift+KeyZ"]),
            fixed("Turn the view", &["Numpad4", "Numpad6"]),
            fixed("Tilt the view", &["Numpad8", "Numpad2"]),
            fixed("Closer and farther", &["NumpadAdd", "NumpadSubtract", "Alt+Wheel"]),
            fixed("Camera controls on or off", &["F2"]),
            fixed("Grid on or off", &["KeyG"]),
            fixed("Underground view", &["KeyW"]),
            fixed("Place the car and test", &["Enter"]),
            fixed("Test from the start", &["F5"]),
            fixed("Remove all blocks", &["Backspace"]),
            fixed("Save", &["KeyS"]),
            fixed("Help", &["Comma"]),
            fixed("Menu", &["Escape"]),
        ],
    },
    Section {
        id: "area",
        title: "Track editor: areas",
        note: "In the OpenTMF editor.",
        rows: &[
            fixed("Mark an area", &["KeyB"]),
            fixed("Set a corner, or paste here", &["Space"]),
            fixed("Area higher and lower", &["Shift+PageUp", "Shift+PageDown"]),
            fixed("Copy", &["Ctrl+KeyC"]),
            fixed("Cut", &["Ctrl+KeyX"]),
            fixed("Paste", &["Ctrl+KeyV"]),
            fixed("Fill", &["KeyL"]),
            fixed("Replace blocks", &["KeyH"]),
            fixed("Move", &["KeyM"]),
            fixed("Turn", &["KeyT"]),
            fixed("Mirror", &["KeyN"]),
            fixed("Empty", &["Delete"]),
            fixed("Blocks may overlap", &["KeyF"]),
            fixed("Put the area away", &["Escape"]),
            fixed("Own blocks, on and off", &["KeyO"]),
            fixed("Objects, on and off", &["KeyP"]),
        ],
    },
    Section {
        id: "objects",
        title: "Placing objects",
        note: "Item boxes, walls and other objects, in the editor and in the workshop.",
        rows: &[
            fixed("Turn by 5 degrees", &["KeyQ", "KeyE"]),
            fixed("Turn by 45 degrees", &["Shift+KeyQ", "Shift+KeyE"]),
            fixed("Wider and narrower", &["NumpadAdd", "NumpadSubtract"]),
            fixed("Earlier or later in the order", &["PageUp", "PageDown"]),
            fixed("Remove", &["Delete"]),
            fixed("Undo", &["Ctrl+KeyZ"]),
            fixed("Redo", &["Ctrl+KeyY", "Ctrl+Shift+KeyZ"]),
            fixed("Cancel", &["Escape"]),
        ],
    },
    Section {
        id: "own",
        title: "Placing own blocks",
        note: "3D models, in the OpenTMF editor. With Shift in small steps.",
        rows: &[
            fixed("Turn", &["KeyQ", "KeyE", "MouseRight", "Shift+Wheel"]),
            fixed("Tilt", &["KeyI", "KeyK"]),
            fixed("Roll", &["KeyJ", "KeyL"]),
            fixed("Higher and lower", &["Wheel", "PageUp", "PageDown"]),
            fixed("Larger and smaller", &["NumpadAdd", "NumpadSubtract"]),
            fixed("Lean on the surface", &["KeyN"]),
            fixed("Raster", &["KeyH"]),
            fixed("Opening in a block", &["KeyT"]),
            fixed("Cut the opening out", &["Enter"]),
            fixed("Copy", &["Ctrl+KeyC"]),
            fixed("Cut", &["Ctrl+KeyX"]),
            fixed("Paste", &["Ctrl+KeyV"]),
            fixed("Remove", &["Delete"]),
            fixed("Undo", &["Ctrl+KeyZ"]),
            fixed("Redo", &["Ctrl+KeyY", "Ctrl+Shift+KeyZ"]),
            fixed("Choose a model", &["#1-9"]),
            fixed("Cancel", &["Escape"]),
        ],
    },
    Section {
        id: "mediatracker",
        title: "Replay editor",
        note: "",
        rows: &[
            fixed("Play or pause", &["Space"]),
            fixed("Back and forward", &["ArrowLeft", "ArrowRight"]),
            fixed("To the beginning or end", &["Home", "End"]),
            fixed("Remove the marked part", &["Delete"]),
            fixed("Undo", &["Ctrl+KeyZ"]),
            fixed("Redo", &["Ctrl+KeyY", "Ctrl+Shift+KeyZ"]),
            fixed("Save", &["Ctrl+KeyS"]),
            fixed("Leave", &["Escape"]),
        ],
    },
];

/// Keys that do `action` in a race, by their names in the settings: the player's, and [`EXTRA_KEYS`].
pub fn keys_of(c: &Controls, action: &str) -> Vec<String> {
    static DEFAULT: LazyLock<Controls> = LazyLock::new(Controls::default);
    let changed = |a: &str| {
        let sorted = |c: &Controls| {
            let mut v = c.inputs(a, BindDevice::Keyboard);
            v.sort();
            v
        };
        sorted(c) != sorted(&DEFAULT)
    };
    // An extra counts unless its action has other keys now, or the player gave the key to another action.
    let extra = |a: &str, k: &str| {
        (a == FREE_CAMERA || !changed(a)) && !c.bindings.iter().any(|b| b.device == BindDevice::Keyboard && b.input == k && b.action != a && changed(&b.action))
    };
    let mut out: Vec<String> = c
        .inputs(action, BindDevice::Keyboard)
        .into_iter()
        .filter(|k| !EXTRA_KEYS.iter().any(|(a, e)| e == k && *a != action && extra(a, e)))
        .collect();
    for (a, k) in EXTRA_KEYS {
        if a == action && extra(a, k) && !out.iter().any(|o| o == k) {
            out.push(k.into());
        }
    }
    for (a, k) in FLY_KEYS {
        let drives = |a: &str| ["Accelerate", "Brake", "Steer left", "Steer right"].contains(&a);
        let free = || c.bindings.iter().filter(|b| b.device == BindDevice::Keyboard && b.input == k).all(|b| drives(&b.action) || !changed(&b.action));
        if a == action && !out.iter().any(|o| o == k) && !changed(a) && free() {
            out.push(k.into());
        }
    }
    // A key the player gave to the added modes does nothing else.
    out.retain(|k| !c.players.keyboard.values().flatten().any(|m| m == k));
    out
}

/// What is printed on the keys of a combination (`Ctrl+KeyZ` -> `Ctrl + Z`).
pub fn combination(keys: &str) -> String {
    if let Some(words) = keys.strip_prefix('#') {
        return words.into();
    }
    let one = |k: &str| match k {
        "Mouse" => "Mouse".into(),
        "MouseLeft" => "Left click".into(),
        "MouseRight" => "Right click".into(),
        "MouseMiddle" => "Middle click".into(),
        "Wheel" => "Mouse wheel".into(),
        "Escape" => "Esc".into(),
        "NumpadAdd" => "Num +".into(),
        "NumpadSubtract" => "Num -".into(),
        "NumpadDivide" => "Num /".into(),
        "NumpadMultiply" => "Num *".into(),
        "NumpadEnter" => "Num Enter".into(),
        "Comma" => ",".into(),
        "Period" => ".".into(),
        "Slash" => "Key left of right Shift".into(),
        k => key_label(k),
    };
    keys.split('+').map(one).collect::<Vec<_>>().join(" + ")
}

impl Row {
    /// Keys and mouse, one text per alternative.
    pub fn shown(&self, c: &Controls) -> Vec<String> {
        let of = |seat: Seat, does: &[PlayerAction]| does.iter().flat_map(|a| c.player_inputs(&seat, *a)).map(|k| combination(&k)).collect::<Vec<_>>();
        match self.keys {
            Keys::Bound(a) => keys_of(c, a).iter().map(|k| combination(k)).collect(),
            Keys::Fixed(k) => k.iter().map(|k| combination(k)).collect(),
            Keys::Mode(a) => of(Seat::Keyboard, &[a]),
            Keys::Click(a, mouse) => [combination(mouse)].into_iter().chain(of(Seat::Keyboard, &[a])).collect(),
            Keys::Left(does) => of(Seat::Left, does),
            Keys::Right(does) => of(Seat::Right, does),
        }
    }

    pub fn shown_pad(&self, c: &Controls) -> Vec<String> {
        match self.keys {
            Keys::Bound(a) => c.inputs(a, BindDevice::Pad).iter().map(|b| pad_label(b)).collect(),
            Keys::Mode(a) | Keys::Click(a, _) => c.player_inputs(&Seat::Pads, a).iter().map(|b| pad_label(b)).collect(),
            _ if self.pad.is_empty() => Vec::new(),
            _ => vec![self.pad.into()],
        }
    }
}

fn pad_label(name: &str) -> String {
    match name {
        "LeftStickX" | "LeftStickY" => "Left stick".into(),
        "RightStickX" | "RightStickY" => "Right stick".into(),
        n => GpButton::from_name(n).map_or_else(|| n.to_string(), |b| b.label().into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::INPUT_ACTIONS;

    fn row(section: &str, label: &str) -> Row {
        let s = SECTIONS.iter().find(|s| s.id == section).expect(section);
        *s.rows.iter().find(|r| r.label == label).expect(label)
    }

    #[test]
    fn every_row_shows_something_and_every_action_exists() {
        let c = Controls::default();
        for s in SECTIONS {
            let mut labels: Vec<_> = s.rows.iter().map(|r| r.label).collect();
            labels.sort_unstable();
            labels.dedup();
            assert_eq!(labels.len(), s.rows.len(), "{}", s.title);
            for r in s.rows {
                if let Keys::Bound(a) = r.keys {
                    assert!(INPUT_ACTIONS.iter().any(|(n, _)| *n == a), "{a}");
                }
                // Nobody on a half of the keyboard has keys for portals before choosing some.
                let chosen = r.label.ends_with("half: first and second portal");
                assert!(chosen || !r.shown(&c).is_empty() || !r.shown_pad(&c).is_empty(), "{}: {}", s.title, r.label);
            }
        }
        for (a, _) in EXTRA_KEYS {
            assert!(INPUT_ACTIONS.iter().any(|(n, _)| *n == a), "{a}");
        }
    }

    #[test]
    fn a_changed_key_shows_at_once() {
        let mut c = Controls::default();
        assert_eq!(row("race", "Accelerate").shown(&c), ["Arrow up", "Right Shift", "W"]);
        assert_eq!(row("race", "Accelerate").shown_pad(&c), ["RT", "A"]);
        assert_eq!(row("items", "Use the item").shown(&c), ["Q"]);
        assert_eq!(row("items", "Use the item").shown_pad(&c), ["LB"]);
        let jump = row("football", "Jump, again in the air");
        assert_eq!((jump.shown(&c), jump.shown_pad(&c)), (vec!["E".to_string()], vec!["RB".to_string()]));
        c.assign("Accelerate", BindDevice::Keyboard, "KeyQ");
        let now = row("race", "Accelerate").shown(&c);
        assert!(now.contains(&"Q".to_string()) && !now.contains(&"W".to_string()), "{now:?}");
        assert_eq!(row("items", "Use the item").shown(&c), ["X"], "Q has another job now");
        c.set_player_inputs(&Seat::Left, PlayerAction::Accelerate, vec!["KeyI".into()]);
        assert_eq!(row("split", "Left half: drive").shown(&c), ["I", "S", "A", "D"]);
        c.set_player_inputs(&Seat::Pads, PlayerAction::Portal1, vec!["DPadUp".into()]);
        assert_eq!((row("portal", "First portal").shown(&c), row("portal", "First portal").shown_pad(&c)), (vec!["Left click".to_string()], vec!["Pad up".to_string()]));
        assert_eq!(row("split", "Right half: use an item").shown(&c), ["Num 1", "Key left of right Shift"]);
    }

    #[test]
    fn combinations_read_as_on_the_keyboard() {
        assert_eq!(combination("Ctrl+Shift+KeyZ"), "Ctrl + Shift + Z");
        assert_eq!(combination("Ctrl+Wheel"), "Ctrl + Mouse wheel");
        assert_eq!(combination("#1-9"), "1-9");
        assert_eq!(combination("NumpadAdd"), "Num +");
    }
}
