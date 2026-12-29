//! The keys of every player at one computer: the whole keyboard, its two halves in split screen, and each controller. Own
//! design; the original has one binding list and no split screen.
//!
//! `[controls.players]` in `settings.toml` holds only what the player changed. The launcher and the game resolve, show and
//! change the keys through the functions here and nowhere else.
//!
//! What a player set wins over what is only a default: a default input that another action of the same player was given
//! counts for that action alone.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use winit::keyboard::KeyCode;
use winit::keyboard::KeyCode::*;

use crate::key_list::{ITEM_BUTTONS, ITEM_KEYS, JUMP_BUTTONS, JUMP_KEYS, keys_of};
use crate::settings::{BindDevice, Controls, GameAction, GpButton, INPUT_ACTIONS};

/// Keys a player can choose, by the names in the settings (the `Debug` name of the `KeyCode`).
pub const BINDABLE_KEYS: &[KeyCode] = &[
    Backquote, Backslash, BracketLeft, BracketRight, Comma, Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7,
    Digit8, Digit9, Equal, IntlBackslash, KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM, KeyN,
    KeyO, KeyP, KeyQ, KeyR, KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ, Minus, Period, Quote, Semicolon, Slash, AltLeft,
    AltRight, Backspace, CapsLock, ControlLeft, ControlRight, Enter, ShiftLeft, ShiftRight, Space, Tab, Delete, End, Home,
    Insert, PageDown, PageUp, ArrowDown, ArrowLeft, ArrowRight, ArrowUp, NumLock, Numpad0, Numpad1, Numpad2, Numpad3, Numpad4,
    Numpad5, Numpad6, Numpad7, Numpad8, Numpad9, NumpadAdd, NumpadComma, NumpadDecimal, NumpadDivide, NumpadEnter,
    NumpadEqual, NumpadMultiply, NumpadSubtract, Escape, Pause, PrintScreen, ScrollLock, F1, F2, F3, F4, F5, F6, F7, F8, F9,
    F10, F11, F12,
];

pub fn parse_key(name: &str) -> Option<KeyCode> {
    BINDABLE_KEYS.iter().copied().find(|k| format!("{k:?}") == name)
}

/// What a player at a shared computer does with a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayerAction {
    Accelerate,
    Brake,
    SteerLeft,
    SteerRight,
    Respawn,
    Restart,
    CameraNext,
    Camera1,
    Camera2,
    Camera3,
    /// Uses an item; held it is the boost of Car Football.
    Item,
    Jump,
    Portal1,
    Portal2,
}

use PlayerAction::*;

impl PlayerAction {
    pub const ALL: [PlayerAction; 14] =
        [Accelerate, Brake, SteerLeft, SteerRight, Respawn, Restart, CameraNext, Camera1, Camera2, Camera3, Item, Jump, Portal1, Portal2];
    /// The actions the original does not have; the added modes need them.
    pub const MODES: [PlayerAction; 4] = [Item, Jump, Portal1, Portal2];

    /// English; the game translates it with `|Keys|` before it.
    pub fn label(self) -> &'static str {
        match self {
            Accelerate => "Accelerate",
            Brake => "Brake",
            SteerLeft => "Steer left",
            SteerRight => "Steer right",
            Respawn => "Back to the last checkpoint",
            Restart => "Start again",
            CameraNext => "Next camera",
            Camera1 => "Camera 1",
            Camera2 => "Camera 2",
            Camera3 => "Camera 3",
            Item => "Use an item, boost",
            Jump => "Jump",
            Portal1 => "First portal",
            Portal2 => "Second portal",
        }
    }

    pub fn of_modes(self) -> bool {
        PlayerAction::MODES.contains(&self)
    }

    /// Its name in the original's list ([`INPUT_ACTIONS`]).
    pub fn listed(self) -> Option<&'static str> {
        match self {
            Camera1 => Some("Camera key 1"),
            Camera2 => Some("Camera Key 2"),
            Camera3 => Some("Camera Key 3"),
            a => a.driving().and_then(GameAction::original_name),
        }
    }

    fn driving(self) -> Option<GameAction> {
        Some(match self {
            Accelerate => GameAction::Accelerate,
            Brake => GameAction::Brake,
            SteerLeft => GameAction::SteerLeft,
            SteerRight => GameAction::SteerRight,
            Respawn => GameAction::Respawn,
            Restart => GameAction::Restart,
            CameraNext => GameAction::CameraNext,
            _ => return None,
        })
    }

    fn from_name(name: &str) -> Option<PlayerAction> {
        PlayerAction::ALL.into_iter().find(|a| serde_name(*a) == name)
    }
}

/// `Camera1` -> `camera1`, `SteerLeft` -> `steer_left`, as serde writes it.
fn serde_name(a: PlayerAction) -> String {
    let mut out = String::new();
    for c in format!("{a:?}").chars() {
        if c.is_ascii_uppercase() && !out.is_empty() {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

/// Action -> key names or button names; an action with an empty list has none on purpose.
pub type Inputs = BTreeMap<PlayerAction, Vec<String>>;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Players {
    /// What the original's list has no place for ([`PlayerAction::MODES`]), for the whole keyboard and for every controller.
    #[serde(deserialize_with = "keys", skip_serializing_if = "BTreeMap::is_empty")]
    pub keyboard: Inputs,
    #[serde(deserialize_with = "buttons", skip_serializing_if = "BTreeMap::is_empty")]
    pub pads: Inputs,
    /// The halves of a keyboard two players share.
    #[serde(deserialize_with = "keys", skip_serializing_if = "BTreeMap::is_empty")]
    pub left: Inputs,
    #[serde(deserialize_with = "keys", skip_serializing_if = "BTreeMap::is_empty")]
    pub right: Inputs,
    /// Controllers with keys of their own, by [`pad_id`].
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub controllers: BTreeMap<String, Controller>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Controller {
    pub name: String,
    #[serde(deserialize_with = "buttons")]
    pub keys: Inputs,
}

/// Whose keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Seat {
    /// The whole keyboard.
    Keyboard,
    /// Every controller without keys of its own.
    Pads,
    Left,
    Right,
    Pad(PadId),
}

/// A controller as the settings know it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PadId {
    pub id: String,
    pub name: String,
}

impl PadId {
    /// By model, because no system tells two controllers of one model apart: the second one connected gets `#2`. `known`: the
    /// ids given out before.
    pub fn new(uuid: [u8; 16], name: &str, known: &[&str]) -> PadId {
        let name = name.trim();
        let base = if uuid == [0; 16] {
            name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect()
        } else {
            uuid.iter().map(|b| format!("{b:02x}")).collect::<String>()
        };
        let nth = |n: usize| if n == 1 { base.clone() } else { format!("{base}#{n}") };
        let n = (1..).find(|n| !known.contains(&nth(*n).as_str())).unwrap_or(1);
        PadId { id: nth(n), name: if n == 1 { name.into() } else { format!("{name} ({n})") } }
    }
}

impl Seat {
    pub fn device(&self) -> BindDevice {
        if matches!(self, Seat::Pads | Seat::Pad(_)) { BindDevice::Pad } else { BindDevice::Keyboard }
    }

    /// Whether the original's list keeps the keys of `a`.
    fn in_list(&self, a: PlayerAction) -> bool {
        matches!(self, Seat::Keyboard | Seat::Pads) && !a.of_modes()
    }

    /// Inputs one action can have.
    pub fn slots(&self) -> usize {
        if matches!(self, Seat::Keyboard | Seat::Pads) { 2 } else { 3 }
    }

    fn other_half(&self) -> Option<Seat> {
        match self {
            Seat::Left => Some(Seat::Right),
            Seat::Right => Some(Seat::Left),
            _ => None,
        }
    }
}

/// The halves without changes. Shift would be nearer to the arrows, but five presses open the sticky keys of Windows. The
/// second item and jump key of the arrows is for keyboards without a number pad.
const HALVES: [(PlayerAction, &[&str], &[&str]); 12] = [
    (Accelerate, &["KeyW"], &["ArrowUp"]),
    (Brake, &["KeyS"], &["ArrowDown"]),
    (SteerLeft, &["KeyA"], &["ArrowLeft"]),
    (SteerRight, &["KeyD"], &["ArrowRight"]),
    (Respawn, &["KeyE"], &["Enter", "NumpadEnter", "ControlRight"]),
    (Restart, &["KeyR"], &["Backspace", "Delete"]),
    (CameraNext, &["KeyC"], &["End", "Numpad0"]),
    (Camera1, &["Digit1"], &["Digit8"]),
    (Camera2, &["Digit2"], &["Digit9"]),
    (Camera3, &["Digit3"], &["Digit0"]),
    (Item, &["KeyQ"], &["Numpad1", "Slash"]),
    (Jump, &["Space"], &["Numpad2", "Period"]),
];

/// Keys with a fixed job in a race: what it is ([`crate::key_list`]), and whether a player cannot have the key at all.
const FIXED: [(&str, &str, bool); 6] = [
    ("Escape", "Menu", true),
    ("Insert", "OpenTMF menu: mods, look, settings", true),
    ("F12", "Take the picture", false),
    ("KeyV", "V-Sync on or off", false),
    ("KeyM", "Mouse free or held in the window", false),
    ("KeyP", "Show or hide the server's panels", false),
];

/// Actions of the original's list that also work while the halves are in use.
const BESIDE_HALVES: [&str; 2] = ["Camera Key 7", "SwitchInterface"];
/// Handled before any player's key.
const SCREENSHOT: &str = "Do screenShot";

/// What an input does already.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    Player(PlayerAction),
    /// An action of [`INPUT_ACTIONS`].
    Listed(&'static str),
    /// A row of the list of all keys.
    Fixed(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owner {
    /// Another player at the same keyboard.
    pub player: Option<Seat>,
    pub job: Job,
    /// The input cannot be taken from it.
    pub reserved: bool,
}

impl Owner {
    /// English; the game translates it, see [`Job`].
    pub fn label(&self) -> &'static str {
        match self.job {
            Job::Player(a) => a.label(),
            Job::Listed(n) | Job::Fixed(n) => n,
        }
    }
}

/// Windows opens its sticky keys after five presses in a row.
pub fn opens_sticky_keys(input: &str) -> bool {
    cfg!(windows) && ["ShiftLeft", "ShiftRight"].contains(&input)
}

impl Players {
    fn of(&self, seat: &Seat) -> Option<&Inputs> {
        match seat {
            Seat::Keyboard => Some(&self.keyboard),
            Seat::Pads => Some(&self.pads),
            Seat::Left => Some(&self.left),
            Seat::Right => Some(&self.right),
            Seat::Pad(p) => self.controllers.get(&p.id).map(|c| &c.keys),
        }
    }

    fn of_mut(&mut self, seat: &Seat) -> &mut Inputs {
        match seat {
            Seat::Keyboard => &mut self.keyboard,
            Seat::Pads => &mut self.pads,
            Seat::Left => &mut self.left,
            Seat::Right => &mut self.right,
            Seat::Pad(p) => {
                let c = self.controllers.entry(p.id.clone()).or_default();
                c.name.clone_from(&p.name);
                &mut c.keys
            }
        }
    }

    /// `input` was given to an action of the original's list.
    pub(crate) fn take(&mut self, device: BindDevice, input: &str) {
        lose(if device == BindDevice::Keyboard { &mut self.keyboard } else { &mut self.pads }, None, input);
    }
}

/// A key of the added modes that has lost its last input is chosen automatically again; the halves have no such choice.
fn lose(set: &mut Inputs, but: Option<PlayerAction>, input: &str) {
    set.retain(|a, v| {
        let had = v.len();
        if Some(*a) != but {
            v.retain(|i| i != input);
        }
        !v.is_empty() || v.len() == had
    });
}

fn has(set: Option<&Inputs>, input: &str) -> bool {
    set.is_some_and(|m| m.values().any(|v| v.iter().any(|i| i == input)))
}

impl Controls {
    /// The inputs of `a` for this player: key names, or button names.
    pub fn player_inputs(&self, seat: &Seat, a: PlayerAction) -> Vec<String> {
        let own = self.players.of(seat);
        if let Some(v) = self.chosen(seat, a) {
            return v.clone();
        }
        if a.of_modes() && !matches!(seat, Seat::Left | Seat::Right) {
            return self.automatic(seat, a).into_iter().collect();
        }
        let mut v: Vec<String> = match (seat, a.listed()) {
            (Seat::Left | Seat::Right, _) => {
                let row = HALVES.iter().find(|(x, ..)| *x == a);
                row.map_or(&[][..], |(_, l, r)| if *seat == Seat::Left { *l } else { *r }).iter().map(|k| k.to_string()).collect()
            }
            (Seat::Keyboard, Some(name)) => keys_of(self, name),
            (Seat::Keyboard, None) => self.keys(GameAction::CameraNext).to_vec(),
            (_, name) => match (a.driving(), name) {
                (Some(g), _) => self.buttons(g).iter().map(|b| format!("{b:?}")).collect(),
                (None, Some(name)) => self.inputs(name, BindDevice::Pad).into_iter().filter(|i| GpButton::from_name(i).is_some()).collect(),
                (None, None) => Vec::new(),
            },
        };
        v.retain(|i| !has(own, i));
        v
    }

    /// The horn of a controller, which is not among a player's actions: without buttons the player gave another job.
    pub fn player_horn(&self, seat: &Seat) -> Vec<GpButton> {
        let used = |b: &GpButton| has(self.players.of(seat), &format!("{b:?}")) || has(Some(&self.players.pads), &format!("{b:?}"));
        self.buttons(GameAction::Horn).iter().copied().filter(|b| !used(b)).collect()
    }

    /// What the player set, or for a controller what is set for all of them.
    fn chosen(&self, seat: &Seat, a: PlayerAction) -> Option<&Vec<String>> {
        let own = self.players.of(seat);
        own.and_then(|m| m.get(&a)).or_else(|| {
            let shared = self.players.pads.get(&a).filter(|_| matches!(seat, Seat::Pad(_)))?;
            shared.iter().all(|i| !has(own, i)).then_some(shared)
        })
    }

    /// A key of the added modes nobody chose: the first without another job.
    fn automatic(&self, seat: &Seat, a: PlayerAction) -> Option<String> {
        let free = |i: &String| {
            PlayerAction::ALL.into_iter().filter(|b| *b != a).all(|b| {
                let has = if b.of_modes() { self.chosen(seat, b).cloned().unwrap_or_default() } else { self.player_inputs(seat, b) };
                !has.contains(i)
            }) && match seat.device() {
                BindDevice::Pad => self.pad_list_owner(i).is_none(),
                BindDevice::Keyboard => self.list_owner(i).is_none(),
            }
        };
        let names: Vec<String> = match (seat.device(), a) {
            (BindDevice::Keyboard, Item) => ITEM_KEYS.iter().map(|k| k.to_string()).collect(),
            (BindDevice::Keyboard, Jump) => JUMP_KEYS.iter().map(|k| k.to_string()).collect(),
            (BindDevice::Pad, Item) => ITEM_BUTTONS.iter().map(|b| format!("{b:?}")).collect(),
            (BindDevice::Pad, Jump) => JUMP_BUTTONS.iter().map(|b| format!("{b:?}")).collect(),
            (BindDevice::Pad, Portal1) => vec!["LeftTrigger".into(), "LeftTrigger2".into()],
            (BindDevice::Pad, Portal2) => vec!["RightTrigger".into(), "RightTrigger2".into()],
            // The mouse places them.
            _ => Vec::new(),
        };
        let item = if a == Jump { self.player_inputs(seat, Item) } else { Vec::new() };
        names.into_iter().filter(|i| !item.contains(i)).find(free)
    }

    /// The action of the original's list a key does, the client's additions to it included.
    fn list_owner(&self, key: &str) -> Option<&'static str> {
        INPUT_ACTIONS.iter().map(|(n, _)| *n).find(|n| keys_of(self, n).iter().any(|k| k == key))
    }

    /// The action of the original's list a button does beside those of a player.
    fn pad_list_owner(&self, button: &str) -> Option<&'static str> {
        if self.buttons(GameAction::Horn).iter().any(|b| format!("{b:?}") == button) {
            return Some("Horn");
        }
        let name = self.binding_owner(BindDevice::Pad, button)?;
        INPUT_ACTIONS.iter().map(|(n, _)| *n).find(|n| *n == name).filter(|n| *n != "Horn" && !PlayerAction::ALL.iter().any(|a| a.listed() == Some(n)))
    }

    /// What else `input` does for this player, or for the other one at the same keyboard. A key of the added modes that
    /// nobody chose gives way by itself and is not named unless `all`.
    pub fn player_owner(&self, seat: &Seat, a: PlayerAction, input: &str, all: bool) -> Option<Owner> {
        let same = |job| Owner { player: None, job, reserved: false };
        let fixed = || FIXED.iter().find(|(k, ..)| *k == input && seat.device() == BindDevice::Keyboard);
        if let Some((_, what, true)) = fixed() {
            return Some(Owner { reserved: true, ..same(Job::Fixed(what)) });
        }
        let does = |seat: &Seat, b: PlayerAction| self.player_inputs(seat, b).iter().any(|i| i == input);
        let gives_way = |b: PlayerAction| matches!(b, Item | Jump) && matches!(seat, Seat::Keyboard | Seat::Pads | Seat::Pad(_)) && self.chosen(seat, b).is_none();
        if let Some(b) = PlayerAction::ALL.into_iter().find(|b| *b != a && does(seat, *b) && (all || !gives_way(*b))) {
            return Some(same(Job::Player(b)));
        }
        if let Some(other) = seat.other_half() {
            if let Some(b) = PlayerAction::ALL.into_iter().find(|b| does(&other, *b)) {
                return Some(Owner { player: Some(other), ..same(Job::Player(b)) });
            }
            let listed = |n: &str| keys_of(self, n).iter().any(|k| k == input);
            if listed(SCREENSHOT) {
                return Some(Owner { reserved: true, ..same(Job::Listed(SCREENSHOT)) });
            }
            if let Some(n) = BESIDE_HALVES.into_iter().find(|n| listed(n)) {
                return Some(same(Job::Listed(n)));
            }
            return fixed().filter(|(k, ..)| *k == "KeyV").map(|(_, what, _)| same(Job::Fixed(what)));
        }
        let own = a.listed();
        let job = match seat {
            Seat::Keyboard => self.list_owner(input).filter(|n| Some(*n) != own),
            _ => self.pad_list_owner(input),
        };
        match job {
            Some(n) => Some(Owner { reserved: n.starts_with('_'), ..same(Job::Listed(n)) }),
            None => fixed().map(|(_, what, _)| same(Job::Fixed(what))),
        }
    }

    /// `inputs` were given to something else on the whole keyboard or on every controller.
    pub fn take_from_modes(&mut self, device: BindDevice, inputs: &[String]) {
        inputs.iter().for_each(|i| self.players.take(device, i));
    }

    /// The key of the added modes somebody chose `input` for, on the whole keyboard or on every controller.
    pub fn chosen_owner(&self, device: BindDevice, input: &str) -> Option<PlayerAction> {
        let set = if device == BindDevice::Keyboard { &self.players.keyboard } else { &self.players.pads };
        set.iter().find(|(_, v)| v.iter().any(|i| i == input)).map(|(a, _)| *a)
    }

    /// `a` gets the inputs `want`; whoever had one of them at this keyboard or controller loses it.
    pub fn set_player_inputs(&mut self, seat: &Seat, a: PlayerAction, mut want: Vec<String>) {
        want.truncate(seat.slots());
        for i in &want {
            if let Some(other) = seat.other_half() {
                self.players.of_mut(seat).iter_mut().filter(|(b, _)| **b != a).for_each(|(_, v)| v.retain(|x| x != i));
                for b in PlayerAction::ALL {
                    let mut has = self.player_inputs(&other, b);
                    if has.contains(i) {
                        has.retain(|x| x != i);
                        self.players.of_mut(&other).insert(b, has);
                    }
                }
            } else if self.players.of(seat).is_some() {
                lose(self.players.of_mut(seat), Some(a), i);
            }
            if matches!(seat, Seat::Keyboard | Seat::Pads) {
                let device = seat.device();
                self.bindings.retain(|b| b.device != device || b.input != *i || a.listed() == Some(b.action.as_str()));
                match device {
                    BindDevice::Keyboard => self.keyboard.entry(GameAction::CameraNext).or_default().retain(|k| k != i),
                    BindDevice::Pad => self.gamepad.entry(GameAction::CameraNext).or_default().retain(|b| format!("{b:?}") != *i),
                }
                self.sync_maps();
            }
        }
        if !seat.in_list(a) {
            self.players.of_mut(seat).insert(a, want);
        } else if let Some(name) = a.listed() {
            self.clear(name, seat.device());
            // `assign` puts the new input first and keeps the first old one.
            want.iter().rev().for_each(|i| self.assign(name, seat.device(), i));
        } else if seat.device() == BindDevice::Keyboard {
            self.keyboard.insert(GameAction::CameraNext, want);
        } else {
            self.gamepad.insert(GameAction::CameraNext, want.iter().filter_map(|n| GpButton::from_name(n)).collect());
        }
    }

    /// As the original's page assigns: the new input, and the first of the old ones ([`Controls::assign`]).
    pub fn assign_player(&mut self, seat: &Seat, a: PlayerAction, input: &str) {
        let old = self.player_inputs(seat, a);
        let mut want = vec![input.to_string()];
        let automatic = a.of_modes() && seat.other_half().is_none() && self.chosen(seat, a).is_none();
        if !automatic && !old.iter().any(|o| o == input) {
            want.extend(old.into_iter().take(1));
        }
        self.set_player_inputs(seat, a, want);
    }

    /// The player has the usual keys again. The original's list is not touched.
    pub fn reset_player(&mut self, seat: &Seat) {
        if let Seat::Pad(p) = seat {
            self.players.controllers.remove(&p.id);
        } else {
            self.players.of_mut(seat).clear();
        }
    }

    pub fn player_changed(&self, seat: &Seat) -> bool {
        self.players.of(seat).is_some_and(|m| !m.is_empty())
    }
}

fn keys<'de, D: Deserializer<'de>>(d: D) -> Result<Inputs, D::Error> {
    lenient(d, |n| parse_key(n).is_some())
}

fn buttons<'de, D: Deserializer<'de>>(d: D) -> Result<Inputs, D::Error> {
    lenient(d, |n| GpButton::from_name(n).is_some())
}

/// Unknown names, of another version or typed by hand, leave the action at its default instead of spoiling the file.
fn lenient<'de, D: Deserializer<'de>>(d: D, known: fn(&str) -> bool) -> Result<Inputs, D::Error> {
    let toml::Value::Table(t) = toml::Value::deserialize(d)? else { return Ok(Inputs::new()) };
    let read = |(name, v): (String, toml::Value)| {
        let a = PlayerAction::from_name(&name)?;
        let all: Vec<String> = v.as_array()?.iter().filter_map(|i| Some(i.as_str()?.to_string())).collect();
        let good: Vec<String> = all.iter().filter(|i| known(i)).cloned().collect();
        (all.is_empty() && v.as_array()?.is_empty() || !good.is_empty()).then_some((a, good))
    };
    Ok(t.into_iter().filter_map(read).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    fn pad(id: &str) -> Seat {
        Seat::Pad(PadId { id: id.into(), name: id.into() })
    }

    fn all(c: &Controls, s: &Seat) -> Vec<(PlayerAction, Vec<String>)> {
        PlayerAction::ALL.into_iter().map(|a| (a, c.player_inputs(s, a))).collect()
    }

    #[test]
    fn buttons_of_the_binding_list_are_not_given_to_the_modes() {
        let mut c = Controls::default();
        assert_eq!(c.player_inputs(&Seat::Pads, Item), ["LeftTrigger"]);
        for (a, b) in [("Camera key 1", "LeftTrigger"), ("Give up", "RightTrigger"), ("Menu", "Select"), ("Save replay", "LeftThumb"), ("Accelerate", "South"), ("Brake", "East")] {
            c.clear(a, BindDevice::Pad);
            c.assign(a, BindDevice::Pad, b);
        }
        assert_eq!(c.player_inputs(&Seat::Pads, Item), ["RightTrigger2"]);
        assert_eq!(c.player_inputs(&Seat::Pads, Jump), ["LeftTrigger2"]);
        assert_eq!(c.player_owner(&Seat::Pads, Item, "Select", true).map(|o| o.job), Some(Job::Listed("Menu")));
    }

    #[test]
    fn names_are_those_of_the_file() {
        for a in PlayerAction::ALL {
            assert_eq!(toml::Value::try_from(a).unwrap().as_str(), Some(serde_name(a).as_str()));
            assert_eq!(PlayerAction::from_name(&serde_name(a)), Some(a));
        }
    }

    #[test]
    fn without_changes_everybody_has_the_usual_keys() {
        let c = Controls::default();
        assert_eq!(c.player_inputs(&Seat::Left, Accelerate), ["KeyW"]);
        assert_eq!(c.player_inputs(&Seat::Right, Respawn), ["Enter", "NumpadEnter", "ControlRight"]);
        assert_eq!(c.player_inputs(&Seat::Right, Item), ["Numpad1", "Slash"]);
        assert!(c.player_inputs(&Seat::Left, Portal1).is_empty());
        assert_eq!([Item, Jump].map(|a| c.player_inputs(&Seat::Keyboard, a)), [["KeyQ"], ["KeyE"]]);
        assert_eq!([Item, Jump, Portal1, Portal2].map(|a| c.player_inputs(&Seat::Pads, a)), [["LeftTrigger"], ["RightTrigger"], ["LeftTrigger"], ["RightTrigger"]]);
        assert_eq!(all(&c, &pad("x")), all(&c, &Seat::Pads), "a controller without keys of its own has those of all");
        for s in [Seat::Keyboard, Seat::Left, Seat::Right] {
            for (a, inputs) in all(&c, &s) {
                for i in inputs {
                    assert_eq!(c.player_owner(&s, a, &i, true), None, "{s:?} {a:?} {i}");
                    assert!(parse_key(&i).is_some());
                }
            }
        }
        let shared = c.player_owner(&Seat::Pads, Item, "LeftTrigger", true).unwrap();
        assert_eq!(shared.job, Job::Player(Portal1), "items and portals share a button until one of them gets another");
    }

    #[test]
    fn a_file_without_players_stays_as_it_is() {
        let s = Settings::from_toml("[controls]\ndead_zone = 0.2\n").unwrap();
        assert_eq!(s.controls.players, Players::default());
        assert!(!s.to_toml().unwrap().contains("[controls.players."), "nothing changed, nothing written");
    }

    #[test]
    fn changes_survive_the_file() {
        let mut s = Settings::default();
        s.controls.set_player_inputs(&Seat::Left, Item, vec!["KeyT".into()]);
        s.controls.set_player_inputs(&Seat::Right, Portal1, vec!["KeyL".into()]);
        s.controls.set_player_inputs(&Seat::Keyboard, Jump, vec!["KeyJ".into()]);
        s.controls.set_player_inputs(&pad("030000005e04#2"), Jump, vec!["South".into()]);
        s.controls.set_player_inputs(&Seat::Left, CameraNext, Vec::new());
        let back = Settings::from_toml(&s.to_toml().unwrap()).unwrap();
        assert_eq!(back, s);
        assert!(back.controls.player_inputs(&Seat::Left, CameraNext).is_empty(), "taken away on purpose");
    }

    #[test]
    fn unknown_names_fall_back_to_the_usual_key() {
        let s = Settings::from_toml(
            "[controls]\ndead_zone = 0.3\n[controls.players.left]\nitem = [\"KeyNew\"]\njump = [\"KeyNew\", \"KeyJ\"]\nfly = [\"KeyK\"]\nbrake = 7\n\
             [controls.players.controllers.x]\nname = \"X\"\n[controls.players.controllers.x.keys]\njump = [\"Paddle1\"]\nitem = [\"North\"]\n",
        )
        .unwrap();
        let c = &s.controls;
        assert_eq!(c.dead_zone, 0.3, "the rest of the file counts");
        assert_eq!([Item, Jump, Brake].map(|a| c.player_inputs(&Seat::Left, a)), [["KeyQ"], ["KeyJ"], ["KeyS"]]);
        assert_eq!([Item, Jump].map(|a| c.player_inputs(&pad("x"), a)), [["North"], ["RightTrigger"]]);
        assert!(c.player_inputs(&pad("x"), Respawn).is_empty(), "Y uses the item now");
    }

    #[test]
    fn a_key_moves_and_comes_back() {
        let mut c = Controls::default();
        assert_eq!(c.player_owner(&Seat::Left, Item, "KeyE", false).unwrap().job, Job::Player(Respawn));
        c.assign_player(&Seat::Left, Item, "KeyE");
        assert_eq!(c.player_inputs(&Seat::Left, Item), ["KeyE", "KeyQ"]);
        assert!(c.player_inputs(&Seat::Left, Respawn).is_empty());
        c.set_player_inputs(&Seat::Left, Respawn, vec!["KeyE".into()]);
        assert_eq!((c.player_inputs(&Seat::Left, Item), c.player_inputs(&Seat::Left, Respawn)), (vec!["KeyQ".to_string()], vec!["KeyE".to_string()]));
        c.reset_player(&Seat::Left);
        assert_eq!(all(&c, &Seat::Left), all(&Controls::default(), &Seat::Left));
    }

    #[test]
    fn the_other_player_at_the_keyboard_is_asked_first() {
        let mut c = Controls::default();
        let o = c.player_owner(&Seat::Left, Jump, "Enter", false).unwrap();
        assert_eq!((o.player, o.job, o.reserved), (Some(Seat::Right), Job::Player(Respawn), false));
        c.assign_player(&Seat::Left, Jump, "Enter");
        assert_eq!(c.player_inputs(&Seat::Right, Respawn), ["NumpadEnter", "ControlRight"]);
        assert_eq!(c.player_inputs(&Seat::Left, Jump), ["Enter", "Space"]);
    }

    #[test]
    fn keys_with_another_job_are_named() {
        let c = Controls::default();
        let job = |s: Seat, k: &str| c.player_owner(&s, Item, k, false).map(|o| (o.job, o.reserved));
        assert_eq!(job(Seat::Left, "Escape"), Some((Job::Fixed("Menu"), true)));
        assert_eq!(job(Seat::Left, "F10"), Some((Job::Listed("Do screenShot"), true)));
        assert_eq!(job(Seat::Right, "KeyF"), Some((Job::Listed("Camera Key 7"), false)));
        assert_eq!(job(Seat::Right, "KeyV"), Some((Job::Fixed("V-Sync on or off"), false)));
        assert_eq!(job(Seat::Left, "KeyG"), None, "the ghost key does nothing in split screen");
        assert_eq!(job(Seat::Keyboard, "KeyG"), Some((Job::Listed("Show/hide ghost"), false)));
        assert_eq!(job(Seat::Keyboard, "F1"), Some((Job::Listed("_Vote Yes"), true)));
        assert_eq!(job(Seat::Pads, "Start"), Some((Job::Listed("Horn"), false)));
        assert_eq!(job(Seat::Pads, "RightTrigger"), Some((Job::Player(Portal2), false)));
        assert_eq!(c.player_owner(&Seat::Pads, Portal1, "RightTrigger", false).map(|o| o.job), Some(Job::Player(Portal2)));
        assert_eq!(c.player_owner(&Seat::Keyboard, Portal1, "KeyQ", false), None, "nobody chose Q for the items, they take the next key");
    }

    #[test]
    fn items_and_portals_get_buttons_of_their_own() {
        let mut c = Controls::default();
        c.assign_player(&Seat::Pads, Item, "DPadUp");
        c.set_player_inputs(&Seat::Pads, Jump, vec!["DPadDown".into()]);
        for p in [Seat::Pads, pad("a")] {
            assert_eq!([Item, Jump].map(|a| c.player_inputs(&p, a)[0].clone()), ["DPadUp", "DPadDown"]);
            assert_eq!(c.player_inputs(&p, Portal2), ["RightTrigger"]);
            assert_eq!(c.player_owner(&p, Portal2, "RightTrigger", true), None);
        }
    }

    #[test]
    fn a_controller_keeps_its_own_keys() {
        let mut c = Controls::default();
        let (a, b) = (pad("a"), pad("b"));
        c.set_player_inputs(&a, Jump, vec!["South".into()]);
        assert_eq!(c.player_inputs(&a, Accelerate), ["RightTrigger2"], "A jumps now");
        assert_eq!(c.player_inputs(&b, Accelerate), ["RightTrigger2", "South"]);
        c.set_player_inputs(&a, Accelerate, vec!["LeftTrigger".into()]);
        assert_eq!(c.player_inputs(&a, Item), ["RightTrigger"], "the first shoulder button drives");
        assert!(c.player_inputs(&a, Portal1).is_empty());
        assert_eq!(c.players.controllers["a"].name, "a");
        // Set for all: only where nothing is set for the one.
        c.set_player_inputs(&Seat::Pads, Jump, vec!["West".into()]);
        assert_eq!((c.player_inputs(&a, Jump), c.player_inputs(&b, Jump)), (vec!["South".to_string()], vec!["West".to_string()]));
        assert_eq!(c.buttons(GameAction::Brake), [GpButton::LeftTrigger2], "taken from the original's list");
    }

    #[test]
    fn the_original_list_and_the_added_keys_share_no_key() {
        let mut c = Controls::default();
        c.assign_player(&Seat::Keyboard, Jump, "Space");
        assert!(c.inputs("Chat", BindDevice::Keyboard).is_empty());
        assert_eq!(c.player_inputs(&Seat::Keyboard, Jump), ["Space"]);
        c.assign("Chat", BindDevice::Keyboard, "Space");
        assert_eq!(c.player_inputs(&Seat::Keyboard, Jump), ["KeyE"], "chosen automatically again");
        // W is an addition of the client to the list, not an entry.
        c.set_player_inputs(&Seat::Keyboard, Item, vec!["KeyW".into()]);
        assert_eq!(c.player_inputs(&Seat::Keyboard, Accelerate), ["ArrowUp", "ShiftRight"]);
        c.set_player_inputs(&Seat::Keyboard, Camera1, vec!["KeyB".into(), "KeyN".into()]);
        assert_eq!(c.inputs("Camera key 1", BindDevice::Keyboard), ["KeyB", "KeyN"]);
        c.set_player_inputs(&Seat::Pads, Camera2, vec!["DPadLeft".into()]);
        assert_eq!(c.player_inputs(&pad("z"), Camera2), ["DPadLeft"]);
    }

    #[test]
    fn twins_get_a_number() {
        let u = [3, 0, 0, 0, 0x5e, 4, 0, 0, 0x8e, 2, 0, 0, 0, 0, 0, 0];
        let a = PadId::new(u, "Xbox Controller ", &[]);
        assert_eq!((a.id.as_str(), a.name.as_str()), ("030000005e0400008e02000000000000", "Xbox Controller"));
        let b = PadId::new(u, "Xbox Controller", &[&a.id]);
        assert_eq!((b.id, b.name.as_str()), (format!("{}#2", a.id), "Xbox Controller (2)"));
        assert_eq!(PadId::new([0; 16], "My Pad", &[]).id, "my-pad");
    }
}
