//! Input: default key bindings as data, keyboard state, gamepad (gilrs) and translation into
//! `tmf_scene::Input` events (changes only, so the channel to the sim thread stays quiet).

use std::collections::HashSet;

use gilrs::{Axis, Button, EventType, Gilrs};
use tmf_scene::{Input, InputAction};
use tmf_ui::settings::{BindDevice, Controls as UiControls, GameAction, GpButton};
use winit::keyboard::KeyCode;

use crate::camera::FreeMove;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Controls {
    pub gas: bool,
    pub brake: bool,
    pub left: bool,
    pub right: bool,
    pub respawn: bool,
    pub steer: Option<f32>,
}

/// The game's action table (`CTrackManiaRace`) plus the client's own extras.
/// Actions the client has no feature for yet stay in the table so the bindings are complete.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    Menu,
    GiveUp,
    Respawn,
    Accelerate,
    Brake,
    SteerLeft,
    SteerRight,
    Horn,
    Chat,
    VoteYes,
    VoteNo,
    Screenshot,
    SaveReplay,
    ToggleChat,
    ToggleGhost,
    ToggleOpponents,
    HeadTrack,
    ToggleScores,
    ToggleCarNames,
    CameraUp,
    CameraDown,
    CameraResetParams,
    SwitchInterface,
    CameraPanMode,
    DecreaseFov,
    IncreaseFov,
    SpectatorFollow,
    SpectatorFree,
    SpectatorReplay,
    SpectatorSavePreset,
    /// Camera key 1..=9; 10 is key 0.
    Camera(u8),
    PrevScorePage,
    NextScorePage,
    Analyzer,
    // Client extras (not in the original).
    CameraNext,
    FreeCamera,
    ToggleVsync,
    ToggleMouseGrab,
}

use Action::*;
use KeyCode::*;

/// Default keyboard bindings of the original. `winit::KeyCode` is positional like DirectInput, so
/// `Backquote`/`Minus` are the `^`/`ss` keys on a German layout.
pub const ORIGINAL_KEYS: &[(Action, &[KeyCode])] = &[
    (Menu, &[Escape]),
    (GiveUp, &[Delete, Backspace]),
    (Respawn, &[Enter, ControlRight]),
    (Accelerate, &[ArrowUp, ShiftRight]),
    (Brake, &[ArrowDown]),
    (SteerLeft, &[ArrowLeft]),
    (SteerRight, &[ArrowRight]),
    (Horn, &[Numpad0]),
    (Chat, &[Space]),
    (VoteYes, &[F1]),
    (VoteNo, &[F2]),
    (Screenshot, &[F10]),
    (SaveReplay, &[KeyS]),
    (ToggleChat, &[KeyC]),
    (ToggleGhost, &[KeyG]),
    (ToggleOpponents, &[KeyO]),
    (HeadTrack, &[KeyH]),
    (ToggleScores, &[Tab]),
    (ToggleCarNames, &[Backquote]),
    (CameraUp, &[PageUp]),
    (CameraDown, &[PageDown]),
    (CameraResetParams, &[NumpadDivide]),
    (SwitchInterface, &[NumpadMultiply]),
    (CameraPanMode, &[AltLeft]),
    (DecreaseFov, &[NumpadSubtract]),
    (IncreaseFov, &[NumpadAdd]),
    (SpectatorFollow, &[F5]),
    (SpectatorFree, &[F6]),
    (SpectatorReplay, &[F7]),
    (SpectatorSavePreset, &[ControlLeft]),
    (Camera(1), &[Digit1, Numpad1]),
    (Camera(2), &[Digit2, Numpad2]),
    (Camera(3), &[Digit3, Numpad3]),
    (Camera(4), &[Digit4, Numpad4]),
    (Camera(5), &[Digit5, Numpad5]),
    (Camera(6), &[Digit6, Numpad6]),
    (Camera(7), &[Digit7, Numpad7]),
    (Camera(8), &[Digit8, Numpad8]),
    (Camera(9), &[Digit9, Numpad9]),
    (Camera(10), &[Digit0]),
    (PrevScorePage, &[Home]),
    (NextScorePage, &[End]),
    (Analyzer, &[Minus]),
];

/// Client extras on top of the original table. Where a key is also bound in the original (`S` = save replay) the
/// extra wins: WASD is the common layout. `CameraNext` has no key: the original has no such action and its C is
/// "Open/close chat".
pub const EXTRA_KEYS: &[(Action, &[KeyCode])] = &[
    (Accelerate, &[KeyW]),
    (Brake, &[KeyS]),
    (SteerLeft, &[KeyA]),
    (SteerRight, &[KeyD]),
    (Respawn, &[NumpadEnter]),
    (GiveUp, &[KeyR]),
    (FreeCamera, &[KeyF]),
    (ToggleVsync, &[KeyV]),
    (ToggleMouseGrab, &[KeyM]),
    // H is the head-tracking key of the original table, which the client has no feature for; the horn gets it as an extra.
    // A rebinding of the horn in the settings drops this key.
    (Horn, &[KeyH]),
];

/// Movement actions of the free camera, forward/back/left/right. analysis of the original executable gives the
/// camera Accelerate, Brake, Steer left/right, CameraUp, CameraDown (analysis of the original executable) and Camera Key 8, 5, 4,
/// 6 (analysis of the original executable). While the player drives, `UnassignCamFreePrimaryActionKeys` takes
/// the four driving actions away again; a spectator gets them back (analysis of the original executable).
const FREE_CAM_SECONDARY: [Action; 4] = [Camera(8), Camera(5), Camera(4), Camera(6)];

/// Client extras: in the free camera WASD (the driving extras) fly like the numpad cross (Camera Key 8/5/4/6).
const FREE_CAM_EXTRAS: [(Action, KeyCode); 4] = [(Camera(8), KeyW), (Camera(5), KeyS), (Camera(4), KeyA), (Camera(6), KeyD)];

pub fn flies(a: Action) -> bool {
    FREE_CAM_SECONDARY.contains(&a) || matches!(a, CameraUp | CameraDown)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// Only the original table.
    Original,
    /// Original plus [`EXTRA_KEYS`].
    WithExtras,
}

impl Layout {
    /// `TMF_KEYS=original` switches the extras off.
    pub fn from_env() -> Layout {
        match std::env::var("TMF_KEYS").as_deref() {
            Ok("original") => Layout::Original,
            _ => Layout::WithExtras,
        }
    }
}

/// Client action behind a bindable action of the settings screen.
#[cfg(test)]
fn settings_action(a: GameAction) -> Action {
    match a {
        GameAction::Accelerate => Accelerate,
        GameAction::Brake => Brake,
        GameAction::SteerLeft => SteerLeft,
        GameAction::SteerRight => SteerRight,
        GameAction::Respawn => Respawn,
        GameAction::Restart => GiveUp,
        GameAction::CameraNext => CameraNext,
        GameAction::Horn => Horn,
    }
}

/// Client action of each action of the original's table (`tmf_ui::settings::INPUT_ACTIONS`, analog ones left out).
const ACTION_NAMES: [(Action, &str); 43] = [
    (Menu, "Menu"),
    (GiveUp, "Give up"),
    (Respawn, "Respawn"),
    (Accelerate, "Accelerate"),
    (Brake, "Brake"),
    (SteerLeft, "Steer left"),
    (SteerRight, "Steer right"),
    (Horn, "Horn"),
    (Chat, "Chat"),
    (VoteYes, "_Vote Yes"),
    (VoteNo, "_Vote No"),
    (Screenshot, "Do screenShot"),
    (SaveReplay, "Save replay"),
    (ToggleChat, "Open/close chat"),
    (ToggleGhost, "Show/hide ghost"),
    (ToggleOpponents, "Show/hide opponents"),
    (HeadTrack, "Enable head track"),
    (ToggleScores, "Show/hide scores"),
    (ToggleCarNames, "Show/hide car names"),
    (CameraUp, "CameraUp"),
    (CameraDown, "CameraDown"),
    (CameraResetParams, "CameraResetParams"),
    (SwitchInterface, "SwitchInterface"),
    (CameraPanMode, "CameraPanMode"),
    (DecreaseFov, "Decrease cam fov"),
    (IncreaseFov, "Increase cam fov"),
    (SpectatorFollow, "Spectator camera : Follow"),
    (SpectatorFree, "Spectator camera : Free"),
    (SpectatorReplay, "Spectator camera : Replay"),
    (SpectatorSavePreset, "Spectator camera free : Save preset"),
    (Camera(1), "Camera key 1"),
    (Camera(2), "Camera Key 2"),
    (Camera(3), "Camera Key 3"),
    (Camera(4), "Camera Key 4"),
    (Camera(5), "Camera Key 5"),
    (Camera(6), "Camera Key 6"),
    (Camera(7), "Camera Key 7"),
    (Camera(8), "Camera Key 8"),
    (Camera(9), "Camera Key 9"),
    (Camera(10), "Camera Key 0"),
    (PrevScorePage, "Prev score page "),
    (NextScorePage, "Next score page "),
    (Analyzer, "Analyzer"),
];

fn action_named(name: &str) -> Option<Action> {
    ACTION_NAMES.iter().find(|(_, n)| *n == name).map(|(a, _)| *a)
}

fn name_of(a: Action) -> Option<&'static str> {
    ACTION_NAMES.iter().find(|(x, _)| *x == a).map(|(_, n)| *n)
}

/// Keys the settings can name (`tmf_ui::settings::key_name` is the `Debug` name of the `KeyCode`).
const BINDABLE_KEYS: &[KeyCode] = &[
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

#[derive(Clone, Debug)]
pub struct KeyMap {
    entries: Vec<(KeyCode, Action)>,
}

impl KeyMap {
    pub fn new(layout: Layout) -> KeyMap {
        let expand = |table: &[(Action, &[KeyCode])]| -> Vec<(KeyCode, Action)> {
            table.iter().flat_map(|(a, keys)| keys.iter().map(move |k| (*k, *a))).collect()
        };
        let mut entries = expand(ORIGINAL_KEYS);
        if layout == Layout::WithExtras {
            let extras = expand(EXTRA_KEYS);
            entries.retain(|(k, _)| !extras.iter().any(|(ek, _)| ek == k));
            entries.extend(extras);
            entries.extend(FREE_CAM_EXTRAS.iter().map(|(a, k)| (*k, *a)));
        }
        KeyMap { entries }
    }

    /// The settings' binding list (the original's inputs page) with the extras on top. An action whose keys are still
    /// the default keeps the extras (e.g. WASD; where an extra collides with a default key, the extra wins); a key the
    /// player bound on purpose stays with that action. The client's `CameraNext` comes from the settings map.
    pub fn with_settings(layout: Layout, c: &UiControls) -> KeyMap {
        let mut c = c.clone();
        c.sync_list();
        let default = UiControls::default();
        let sorted = |mut v: Vec<String>| {
            v.sort();
            v
        };
        let changed = |a: Action| {
            name_of(a).is_some_and(|n| sorted(c.inputs(n, BindDevice::Keyboard)) != sorted(default.inputs(n, BindDevice::Keyboard)))
        };
        let mut entries: Vec<(KeyCode, Action)> = c
            .bindings
            .iter()
            .filter(|b| b.device == BindDevice::Keyboard)
            .filter_map(|b| Some((parse_key(&b.input)?, action_named(&b.action)?)))
            .collect();
        let camera_changed = c.keys(GameAction::CameraNext) != default.keys(GameAction::CameraNext);
        if layout == Layout::WithExtras {
            for (a, keys) in EXTRA_KEYS {
                if changed(*a) || *a == CameraNext && camera_changed {
                    continue;
                }
                for k in *keys {
                    if entries.iter().any(|(ek, ea)| ek == k && changed(*ea)) {
                        continue;
                    }
                    entries.retain(|(ek, _)| ek != k);
                    entries.push((*k, *a));
                }
            }
            // Not over a key the player gave another action on purpose; a default the WASD extras displace anyway
            // (S = Save replay) does not count, also when the player's Brake keys skipped the S extra above.
            for (a, k) in FREE_CAM_EXTRAS {
                let free = entries.iter().filter(|(ek, _)| *ek == k).all(|(_, ea)| matches!(ea, Accelerate | Brake | SteerLeft | SteerRight) || !changed(*ea));
                if !changed(a) && free {
                    entries.push((k, a));
                }
            }
        }
        if camera_changed {
            let keys: Vec<KeyCode> = c.keys(GameAction::CameraNext).iter().filter_map(|n| parse_key(n)).collect();
            entries.retain(|(k, a)| *a != CameraNext && !keys.contains(k));
            entries.extend(keys.into_iter().map(|k| (k, CameraNext)));
        }
        KeyMap { entries }
    }

    pub fn actions(&self, code: KeyCode) -> impl Iterator<Item = Action> + '_ {
        self.entries.iter().filter(move |(k, _)| *k == code).map(|(_, a)| *a)
    }

    pub fn keys(&self, action: Action) -> impl Iterator<Item = KeyCode> + '_ {
        self.entries.iter().filter(move |(_, a)| *a == action).map(|(k, _)| *k)
    }
}

pub struct KeyState {
    map: KeyMap,
    held: HashSet<KeyCode>,
}

impl Default for KeyState {
    fn default() -> Self {
        KeyState::new(Layout::from_env())
    }
}

impl KeyState {
    pub fn new(layout: Layout) -> KeyState {
        KeyState { map: KeyMap::new(layout), held: HashSet::new() }
    }

    pub fn map(&self) -> &KeyMap {
        &self.map
    }

    pub fn set_map(&mut self, map: KeyMap) {
        self.map = map;
    }

    pub fn set(&mut self, code: KeyCode, pressed: bool) {
        if pressed {
            self.held.insert(code);
        } else {
            self.held.remove(&code);
        }
    }

    pub fn is_held(&self, code: KeyCode) -> bool {
        self.held.contains(&code)
    }

    pub fn release_all(&mut self) {
        self.held.clear();
    }

    fn down(&self, action: Action, free_cam: bool) -> bool {
        self.map.keys(action).any(|k| self.is_held(k) && !(free_cam && self.map.actions(k).any(flies)))
    }

    /// In the free camera the keys of its movement actions belong to the camera; the other bindings keep driving.
    pub fn controls(&self, free_cam: bool, pad: &PadState) -> Controls {
        Controls {
            gas: self.down(Accelerate, free_cam) || pad.gas,
            brake: self.down(Brake, free_cam) || pad.brake,
            left: self.down(SteerLeft, free_cam) || pad.left,
            right: self.down(SteerRight, free_cam) || pad.right,
            respawn: self.down(Respawn, free_cam) || pad.respawn,
            steer: pad.steer,
        }
    }

    /// Free camera keys ([`FREE_CAM_SECONDARY`]): forward/back/left/right on the bindings of Camera Key 8/5/4/6 and,
    /// for a spectator, the driving actions; up/down on CameraUp/CameraDown.
    pub fn free_move(&self, spectator: bool) -> FreeMove {
        self.free_move_with(spectator, |_| true)
    }

    /// [`Self::free_move`] on the keys `usable` lets through.
    pub fn free_move_with(&self, spectator: bool, usable: impl std::ops::Fn(KeyCode) -> bool) -> FreeMove {
        let held = |a: Action| self.map.keys(a).any(|k| self.is_held(k) && usable(k));
        let [f, b, l, r] = FREE_CAM_SECONDARY;
        let key = |secondary: Action, primary: Action| held(secondary) || (spectator && held(primary));
        let (fwd, back, left, right) = (key(f, Accelerate), key(b, Brake), key(l, SteerLeft), key(r, SteerRight));
        let (up, down) = (held(CameraUp), held(CameraDown));
        let ax = |p: bool, n: bool| f32::from(i8::from(p) - i8::from(n));
        FreeMove {
            forward: ax(fwd, back),
            right: ax(right, left),
            up: ax(up, down),
            held: fwd || back || left || right || up || down,
        }
    }
}

#[derive(Default)]
pub struct InputDiff {
    last: Controls,
    last_steer_sent: f32,
}

const STEER_EPS: f32 = 0.02;

impl InputDiff {
    /// After a restart the physics knows no held key: report everything held again on the next `diff`.
    pub fn resync(&mut self) {
        self.last = Controls::default();
        self.last_steer_sent = 0.0;
    }

    /// The controls last sent to the simulation.
    pub fn last(&self) -> Controls {
        self.last
    }

    /// The respawn input the simulation knows as held.
    pub fn respawn_held(&self) -> bool {
        self.last.respawn
    }

    pub fn diff(&mut self, now: Controls, out: &mut Vec<Input>) {
        let l = self.last;
        let mut sw = |action, was: bool, is: bool| {
            if was != is {
                out.push(Input::Switch { action, pressed: is });
            }
        };
        sw(InputAction::Accelerate, l.gas, now.gas);
        sw(InputAction::Brake, l.brake, now.brake);
        sw(InputAction::SteerLeft, l.left, now.left);
        sw(InputAction::SteerRight, l.right, now.right);
        sw(InputAction::Respawn, l.respawn, now.respawn);
        match (now.steer, l.steer) {
            (Some(v), _) if (v - self.last_steer_sent).abs() > STEER_EPS => {
                out.push(Input::Steer(v));
                self.last_steer_sent = v;
            }
            (None, Some(_)) if self.last_steer_sent != 0.0 => {
                out.push(Input::Steer(0.0));
                self.last_steer_sent = 0.0;
            }
            _ => {}
        }
        self.last = now;
    }
}

/// Original defaults of analysis of the original executable.
pub const DEFAULT_DEAD_ZONE: f32 = 0.1;
pub const DEFAULT_SENSITIVITY: f32 = 1.0;

/// Analog axis curve of the original's pad input, on a normalised deflection in [-1, 1].
/// Linear from the dead zone to the saturation point `d + (1 - d) / sensitivity`; results below 1 % are 0.
/// Settings are clamped as in the original (dead zone 0.01..0.9, sensitivity 1..10).
pub fn steer_curve(x: f32, dead_zone: f32, sensitivity: f32) -> f32 {
    let d = dead_zone.clamp(0.01, 0.9);
    let sat = d + (1.0 - d) / sensitivity.clamp(1.0, 10.0);
    let a = x.abs();
    let r = if a <= d {
        0.0
    } else if a > sat {
        1.0
    } else {
        (a - d) / (sat - d)
    };
    if r < 0.01 { 0.0 } else { r.copysign(x) }
}

#[derive(Default, Clone, Copy, Debug)]
pub struct PadState {
    pub steer: Option<f32>,
    pub gas: bool,
    pub brake: bool,
    pub respawn: bool,
    pub left: bool,
    pub right: bool,
    /// Raw right stick (x right, y up) unless it is bound to steering; experiments `firstperson` and `portal`.
    pub look: [f32; 2],
}

/// Menu navigation from the pad (original menus): d-pad or left stick, A accepts, B goes back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadNav {
    Up,
    Down,
    Left,
    Right,
    Accept,
    Back,
}

/// Stick deflection that counts as a direction press; it must fall below `STICK_RELEASE` before it
/// counts again.
const STICK_PRESS: f32 = 0.6;
const STICK_RELEASE: f32 = 0.3;

/// Pad events the client reacts to (gilrs events without their device codes, which tests cannot construct; on
/// Android built from the activity's input events, see tmf-android/src/gamepad.rs).
#[derive(Clone, Copy, Debug)]
pub(crate) enum PadEv {
    Pressed(Button),
    Released(Button),
    Value(Button, f32),
    Axis(Axis, f32),
    Connected,
    Disconnected,
}

/// How often a failed gilrs start is retried (a pad plugged in later still has to work).
const GILRS_RETRY: std::time::Duration = std::time::Duration::from_secs(2);

/// A pad button of the settings as the gilrs button.
fn gilrs_button(b: GpButton) -> Button {
    match b {
        GpButton::South => Button::South,
        GpButton::East => Button::East,
        GpButton::North => Button::North,
        GpButton::West => Button::West,
        GpButton::LeftTrigger => Button::LeftTrigger,
        GpButton::LeftTrigger2 => Button::LeftTrigger2,
        GpButton::RightTrigger => Button::RightTrigger,
        GpButton::RightTrigger2 => Button::RightTrigger2,
        GpButton::Select => Button::Select,
        GpButton::Start => Button::Start,
        GpButton::Mode => Button::Mode,
        GpButton::LeftThumb => Button::LeftThumb,
        GpButton::RightThumb => Button::RightThumb,
        GpButton::DPadUp => Button::DPadUp,
        GpButton::DPadDown => Button::DPadDown,
        GpButton::DPadLeft => Button::DPadLeft,
        GpButton::DPadRight => Button::DPadRight,
    }
}

/// Axis names of the binding list (gilrs `Axis` debug names).
const PAD_AXES: [Axis; 6] = [Axis::LeftStickX, Axis::LeftStickY, Axis::RightStickX, Axis::RightStickY, Axis::LeftZ, Axis::RightZ];

fn gilrs_axis(name: &str) -> Option<Axis> {
    PAD_AXES.into_iter().find(|a| format!("{a:?}") == name)
}

/// The settings' name of a gilrs button.
fn settings_button(b: Button) -> Option<GpButton> {
    GpButton::ALL.into_iter().find(|g| gilrs_button(*g) == b)
}

/// Pad buttons per driving action, from `controls.gamepad`, and the steering axes of the binding list. Menu
/// navigation (d-pad, left stick, A accepts, B back) is fixed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PadBindings {
    gas: Vec<Button>,
    brake: Vec<Button>,
    left: Vec<Button>,
    right: Vec<Button>,
    respawn: Vec<Button>,
    give_up: Vec<Button>,
    camera: Vec<Button>,
    horn: Vec<Button>,
    /// The item button (`modes`): the first shoulder button without another job, else Back.
    item: Option<Button>,
    /// Axes of "Steer (analog)" in the binding list (default the left stick X).
    steer: Vec<Axis>,
}

impl PadBindings {
    pub fn from_settings(c: &UiControls) -> PadBindings {
        let of = |a: GameAction| c.buttons(a).iter().map(|b| gilrs_button(*b)).collect::<Vec<_>>();
        let used: Vec<Button> = GameAction::ALL.iter().flat_map(|a| of(*a)).collect();
        PadBindings {
            item: [Button::LeftTrigger, Button::RightTrigger, Button::Select].into_iter().find(|b| !used.contains(b)),
            gas: of(GameAction::Accelerate),
            brake: of(GameAction::Brake),
            left: of(GameAction::SteerLeft),
            right: of(GameAction::SteerRight),
            respawn: of(GameAction::Respawn),
            give_up: of(GameAction::Restart),
            camera: of(GameAction::CameraNext),
            horn: of(GameAction::Horn),
            steer: c.inputs("Steer (analog)", BindDevice::Pad).iter().filter_map(|n| gilrs_axis(n)).collect(),
        }
    }

    /// Portal the shoulder button `b` places (experiment `portal`); none if the player gave it another job.
    fn portal(&self, b: Button) -> Option<usize> {
        let i = [Button::LeftTrigger, Button::RightTrigger].iter().position(|p| *p == b)?;
        let used = [&self.gas, &self.brake, &self.left, &self.right, &self.respawn, &self.give_up, &self.camera, &self.horn];
        (!used.iter().any(|v| v.contains(&b))).then_some(i)
    }
}

/// Index of a right stick axis in [`PadState::look`].
fn look_axis(a: Axis) -> Option<usize> {
    [Axis::RightStickX, Axis::RightStickY].iter().position(|l| *l == a)
}

/// Client decision for XInput pads (the original's DirectInput button indices suit 2006 pads): the buttons of
/// the driving actions come from [`PadBindings`] (defaults: gas A or RT, brake X or LT, respawn Y, give up B,
/// horn Start, camera R3), steering is the left stick X axis. Start (menu) is handled by the UI layer.
pub struct Pad {
    gilrs: Option<Gilrs>,
    pub state: PadState,
    pub dead_zone: f32,
    pub sensitivity: f32,
    bindings: PadBindings,
    held: HashSet<Button>,
    give_up: bool,
    horn: bool,
    camera: bool,
    portal: [bool; 2],
    /// Any button went down since the last [`Pad::take_any_press`] (the loading screen's "press any key").
    any_press: bool,
    nav: Vec<PadNav>,
    /// Stick direction currently held (x, y) for edge detection.
    stick: [i8; 2],
    /// Next try to start gilrs while it is not running.
    retry_at: Option<std::time::Instant>,
    /// Pads reported as connected since the start (hot-plug included).
    connects: u32,
    /// Raw presses for the binding prompt of the inputs page: button names, and axis names when an axis passes
    /// 0.75 (the threshold of the original's binding prompt).
    raw: Vec<(String, bool)>,
    axis_held: HashSet<Axis>,
    /// Each pad on its own (split screen), keyed by gilrs id in the order they were first seen.
    devices: Vec<(usize, DevicePad)>,
}

/// One pad's driving state and edge presses, apart from the merged [`Pad::state`] (split screen: one pad per player).
#[derive(Default, Clone, Debug)]
pub struct DevicePad {
    pub state: PadState,
    held: HashSet<Button>,
    give_up: bool,
    camera: bool,
    item: bool,
    portal: [bool; 2],
    any: bool,
}

impl DevicePad {
    pub fn take_give_up(&mut self) -> bool {
        std::mem::take(&mut self.give_up)
    }
    pub fn take_camera(&mut self) -> bool {
        std::mem::take(&mut self.camera)
    }
    pub fn take_item(&mut self) -> bool {
        std::mem::take(&mut self.item)
    }
    /// Any button since the last call (joining a split-screen slot).
    pub fn take_any(&mut self) -> bool {
        std::mem::take(&mut self.any)
    }
}

impl Pad {
    pub fn new() -> Pad {
        // gilrs has no Android backend; the activity's events come through `crate::android::take_pad_events`.
        if cfg!(target_os = "android") {
            return Pad::with_gilrs(None);
        }
        let gilrs = match Gilrs::new() {
            Ok(g) => Some(g),
            Err(e) => {
                eprintln!("gamepad support unavailable: {e}");
                None
            }
        };
        Pad::with_gilrs(gilrs)
    }

    fn with_gilrs(gilrs: Option<Gilrs>) -> Pad {
        Pad {
            gilrs,
            state: PadState::default(),
            dead_zone: DEFAULT_DEAD_ZONE,
            sensitivity: DEFAULT_SENSITIVITY,
            bindings: PadBindings::from_settings(&UiControls::default()),
            held: HashSet::new(),
            give_up: false,
            horn: false,
            camera: false,
            portal: [false; 2],
            any_press: false,
            nav: Vec::new(),
            stick: [0; 2],
            retry_at: None,
            connects: 0,
            raw: Vec::new(),
            axis_held: HashSet::new(),
            devices: Vec::new(),
        }
    }

    /// Connected pads (gilrs ids) in the order they were seen; also those that sent nothing yet.
    pub fn device_ids(&mut self) -> Vec<usize> {
        #[cfg(not(target_os = "android"))]
        if let Some(g) = self.gilrs.as_ref() {
            for (id, gp) in g.gamepads() {
                let id = usize::from(id);
                if gp.is_connected() && !self.devices.iter().any(|(d, _)| *d == id) {
                    self.devices.push((id, DevicePad::default()));
                }
            }
        }
        self.devices.iter().map(|(id, _)| *id).collect()
    }

    /// The pad `id` on its own; `None` if it never connected.
    pub fn device(&mut self, id: usize) -> Option<&mut DevicePad> {
        self.devices.iter_mut().find(|(d, _)| *d == id).map(|(_, p)| p)
    }

    fn device_entry(&mut self, id: usize) -> &mut DevicePad {
        if let Some(i) = self.devices.iter().position(|(d, _)| *d == id) {
            return &mut self.devices[i].1;
        }
        self.devices.push((id, DevicePad::default()));
        &mut self.devices.last_mut().expect("just pushed").1
    }

    /// The per-pad copy of [`Pad::handle`]: driving buttons, steering axis and the edges a player needs.
    pub(crate) fn handle_device(&mut self, id: usize, ev: PadEv) {
        if matches!(ev, PadEv::Disconnected) {
            self.devices.retain(|(d, _)| *d != id);
            return;
        }
        let (dead_zone, sensitivity) = (self.dead_zone, self.sensitivity);
        let b = self.bindings.clone();
        let d = self.device_entry(id);
        let set = |d: &mut DevicePad, btn: Button, down: bool| {
            if !down {
                d.held.remove(&btn);
            } else if d.held.insert(btn) {
                d.any = true;
                d.give_up |= b.give_up.contains(&btn);
                d.camera |= b.camera.contains(&btn);
                d.item |= b.item == Some(btn);
                if let Some(i) = b.portal(btn) {
                    d.portal[i] = true;
                }
            }
        };
        match ev {
            PadEv::Axis(a, v) if b.steer.contains(&a) => {
                let v = steer_curve(v.clamp(-1.0, 1.0), dead_zone, sensitivity);
                d.state.steer = (v != 0.0).then_some(v);
            }
            PadEv::Axis(a, v) => {
                if let Some(i) = look_axis(a) {
                    d.state.look[i] = v;
                }
            }
            PadEv::Value(btn @ (Button::RightTrigger2 | Button::LeftTrigger2), v) => set(d, btn, v > 0.1),
            PadEv::Pressed(Button::RightTrigger2 | Button::LeftTrigger2) | PadEv::Released(Button::RightTrigger2 | Button::LeftTrigger2) => {}
            PadEv::Pressed(btn) => set(d, btn, true),
            PadEv::Released(btn) => set(d, btn, false),
            PadEv::Connected => *d = DevicePad::default(),
            _ => {}
        }
        let any = |v: &[Button]| v.iter().any(|x| d.held.contains(x));
        d.state.gas = any(&b.gas);
        d.state.brake = any(&b.brake);
        d.state.respawn = any(&b.respawn);
        d.state.left = any(&b.left);
        d.state.right = any(&b.right);
    }

    /// Number of `Connected` events seen (start-up devices and pads plugged in later).
    #[cfg(test)]
    pub fn connects(&self) -> u32 {
        self.connects
    }

    pub fn set_bindings(&mut self, b: PadBindings) {
        self.bindings = b;
        self.refresh();
    }

    pub fn poll(&mut self) {
        #[cfg(target_os = "android")]
        {
            for ev in crate::android::take_pad_events() {
                self.handle(ev);
            }
            self.refresh();
        }
        #[cfg(not(target_os = "android"))]
        self.poll_at(std::time::Instant::now(), || Gilrs::new().ok());
    }

    /// [`Pad::poll`] with the clock and the gilrs start injected: without gilrs the start is retried every
    /// [`GILRS_RETRY`], so a pad connected after a failed start is found as well.
    fn poll_at(&mut self, now: std::time::Instant, start: impl FnOnce() -> Option<Gilrs>) {
        if self.gilrs.is_none() {
            if self.retry_at.is_some_and(|t| now < t) {
                return;
            }
            self.retry_at = Some(now + GILRS_RETRY);
            self.gilrs = start();
        }
        let Some(g) = self.gilrs.as_mut() else { return };
        let mut events = Vec::new();
        while let Some(ev) = g.next_event() {
            events.push((usize::from(ev.id), ev.event));
        }
        for (id, e) in events {
            let ev = match e {
                EventType::ButtonPressed(b, _) => PadEv::Pressed(b),
                EventType::ButtonReleased(b, _) => PadEv::Released(b),
                EventType::ButtonChanged(b, v, _) => PadEv::Value(b, v),
                EventType::AxisChanged(a, v, _) => PadEv::Axis(a, v),
                EventType::Connected => PadEv::Connected,
                EventType::Disconnected => PadEv::Disconnected,
                _ => continue,
            };
            self.handle_device(id, ev);
            self.handle(ev);
        }
        self.refresh();
    }

    /// Edge flags fire when a bound button goes down; a button held before a rebinding does not fire.
    fn set_button(&mut self, b: Button, down: bool) {
        if !down {
            self.held.remove(&b);
        } else if self.held.insert(b) {
            self.any_press = true;
            if let Some(g) = settings_button(b) {
                self.raw.push((format!("{g:?}"), false));
            }
            if self.bindings.give_up.contains(&b) {
                self.give_up = true;
            }
            if self.bindings.horn.contains(&b) {
                self.horn = true;
            }
            if self.bindings.camera.contains(&b) {
                self.camera = true;
            }
            if let Some(i) = self.bindings.portal(b) {
                self.portal[i] = true;
            }
        }
    }

    fn handle(&mut self, ev: PadEv) {
        // Nobody may read the raw presses for a while (no menu): keep only the latest.
        if self.raw.len() > 16 {
            self.raw.drain(..8);
        }
        if let PadEv::Axis(a, v) = ev {
            if v.abs() < BIND_AXIS_THRESHOLD {
                self.axis_held.remove(&a);
            } else if self.axis_held.insert(a) {
                self.raw.push((format!("{a:?}"), true));
            }
            if self.bindings.steer.contains(&a) {
                let v = steer_curve(v.clamp(-1.0, 1.0), self.dead_zone, self.sensitivity);
                self.state.steer = (v != 0.0).then_some(v);
            } else if let Some(i) = look_axis(a) {
                self.state.look[i] = v;
            }
        }
        match ev {
            PadEv::Axis(Axis::LeftStickX, v) => {
                stick_edge(&mut self.stick[0], v, [PadNav::Left, PadNav::Right], &mut self.nav);
            }
            PadEv::Axis(Axis::LeftStickY, v) => {
                stick_edge(&mut self.stick[1], v, [PadNav::Down, PadNav::Up], &mut self.nav);
            }
            // Triggers are analog: only the value events count (the threshold events of gilrs would release too early).
            PadEv::Value(b @ (Button::RightTrigger2 | Button::LeftTrigger2), v) => self.set_button(b, v > 0.1),
            PadEv::Pressed(Button::RightTrigger2 | Button::LeftTrigger2) | PadEv::Released(Button::RightTrigger2 | Button::LeftTrigger2) => {}
            PadEv::Pressed(b) => {
                match b {
                    Button::DPadUp => self.nav.push(PadNav::Up),
                    Button::DPadDown => self.nav.push(PadNav::Down),
                    Button::DPadLeft => self.nav.push(PadNav::Left),
                    Button::DPadRight => self.nav.push(PadNav::Right),
                    Button::South => self.nav.push(PadNav::Accept),
                    Button::East => self.nav.push(PadNav::Back),
                    _ => {}
                }
                self.set_button(b, true);
            }
            PadEv::Released(b) => self.set_button(b, false),
            PadEv::Connected => {
                self.connects += 1;
                self.held.clear();
                self.stick = [0; 2];
                self.state = PadState::default();
            }
            PadEv::Disconnected => {
                self.held.clear();
                self.stick = [0; 2];
                self.state = PadState::default();
            }
            _ => {}
        }
    }

    fn refresh(&mut self) {
        let any = |v: &[Button]| v.iter().any(|b| self.held.contains(b));
        self.state.gas = any(&self.bindings.gas);
        self.state.brake = any(&self.bindings.brake);
        self.state.respawn = any(&self.bindings.respawn);
        self.state.left = any(&self.bindings.left);
        self.state.right = any(&self.bindings.right);
    }

    /// Stick curve of the settings; out-of-range values are clamped like the original.
    pub fn set_curve(&mut self, dead_zone: f32, sensitivity: f32) {
        self.dead_zone = dead_zone.clamp(0.01, 0.9);
        self.sensitivity = sensitivity.clamp(1.0, 10.0);
    }

    /// Forgets held buttons, stick and pending presses when the window loses focus: the releases may not reach
    /// a window without focus, and a button left "held" would never fire its edge again.
    pub fn release_all(&mut self) {
        self.held.clear();
        self.stick = [0; 2];
        self.state = PadState::default();
        for (_, d) in &mut self.devices {
            *d = DevicePad::default();
        }
        self.nav.clear();
        self.any_press = false;
        self.portal = [false; 2];
    }

    /// Menu presses since the last call (dropped by the caller outside the original menus).
    pub fn take_nav(&mut self) -> Vec<PadNav> {
        std::mem::take(&mut self.nav)
    }

    /// True once after any button (triggers included) went down.
    pub fn take_any_press(&mut self) -> bool {
        std::mem::take(&mut self.any_press)
    }

    /// True once per press of the horn button.
    pub fn take_horn(&mut self) -> bool {
        std::mem::take(&mut self.horn)
    }

    /// True once per press of the camera button.
    pub fn take_camera(&mut self) -> bool {
        std::mem::take(&mut self.camera)
    }

    /// Right stick of pad `id`, or of all pads together.
    pub fn look(&mut self, id: Option<usize>) -> [f32; 2] {
        match id {
            Some(id) => self.device(id).map_or([0.0; 2], |d| d.state.look),
            None => self.state.look,
        }
    }

    /// Portal buttons pressed since the last call on pad `id`, or on any pad.
    pub fn take_portal(&mut self, id: Option<usize>) -> [bool; 2] {
        match id {
            Some(id) => self.device(id).map(|d| std::mem::take(&mut d.portal)).unwrap_or_default(),
            None => std::mem::take(&mut self.portal),
        }
    }

    /// What the item button of pad `id`, or of any pad, is called.
    pub fn item_label(&self, id: Option<usize>) -> Option<&'static str> {
        id.map_or(!self.devices.is_empty(), |id| self.devices.iter().any(|(i, _)| *i == id)).then_some(())?;
        GpButton::ALL.into_iter().find(|b| Some(gilrs_button(*b)) == self.bindings.item).map(GpButton::label)
    }

    /// Item button pressed since the last call on any pad.
    pub fn take_item(&mut self) -> bool {
        self.devices.iter_mut().fold(false, |any, (_, p)| p.take_item() || any)
    }

    /// True once per press of the give-up button.
    pub fn take_give_up(&mut self) -> bool {
        std::mem::take(&mut self.give_up)
    }

    /// Presses since the last call for the binding prompt: (input name, is an axis).
    pub fn take_raw(&mut self) -> Vec<(String, bool)> {
        std::mem::take(&mut self.raw)
    }

    /// A pad is connected (the inputs page lists pad bindings only then).
    pub fn present(&self) -> bool {
        #[cfg(target_os = "android")]
        return crate::android::pad_present();
        #[cfg(not(target_os = "android"))]
        self.gilrs.as_ref().is_some_and(|g| g.gamepads().next().is_some())
    }
}

/// Axis deflection that binds an axis on the inputs page (0.75 in the original).
const BIND_AXIS_THRESHOLD: f32 = 0.75;

/// Pushes `dirs[0]` (negative) or `dirs[1]` (positive) when the axis crosses `STICK_PRESS`.
fn stick_edge(held: &mut i8, v: f32, dirs: [PadNav; 2], out: &mut Vec<PadNav>) {
    if v.abs() < STICK_RELEASE {
        *held = 0;
    } else if v.abs() >= STICK_PRESS {
        let d: i8 = if v < 0.0 { -1 } else { 1 };
        if *held != d {
            *held = d;
            out.push(dirs[usize::from(d > 0)]);
        }
    }
}

impl Default for Pad {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stick_counts_once_per_deflection() {
        let mut held = 0;
        let mut out = Vec::new();
        let dirs = [PadNav::Down, PadNav::Up];
        for v in [0.2, 0.7, 0.9, 0.5, 0.8, 0.1, 0.65, -0.7] {
            stick_edge(&mut held, v, dirs, &mut out);
        }
        assert_eq!(out, [PadNav::Up, PadNav::Up, PadNav::Down]);
    }

    fn press(a: InputAction, p: bool) -> Input {
        Input::Switch { action: a, pressed: p }
    }

    fn keys_of(layout: Layout, a: Action) -> Vec<KeyCode> {
        KeyMap::new(layout).keys(a).collect()
    }

    #[test]
    fn sends_only_changes() {
        let mut d = InputDiff::default();
        let mut out = Vec::new();
        let mut c = Controls::default();
        d.diff(c, &mut out);
        assert!(out.is_empty());
        c.gas = true;
        d.diff(c, &mut out);
        assert_eq!(out, vec![press(InputAction::Accelerate, true)]);
        out.clear();
        d.diff(c, &mut out);
        assert!(out.is_empty(), "unchanged -> send nothing");
        c.gas = false;
        c.left = true;
        d.diff(c, &mut out);
        assert_eq!(out, vec![press(InputAction::Accelerate, false), press(InputAction::SteerLeft, true)]);
    }

    #[test]
    fn key_repeat_and_double_binding_send_nothing_extra() {
        let mut keys = KeyState::new(Layout::WithExtras);
        let mut d = InputDiff::default();
        let pad = PadState::default();
        let mut sent = 0;
        let mut out = Vec::new();
        // Windows repeats held keys constantly: 50 repeats, ArrowUp and W together.
        keys.set(ArrowUp, true);
        keys.set(KeyW, true);
        for _ in 0..50 {
            keys.set(ArrowUp, true);
            out.clear();
            d.diff(keys.controls(false, &pad), &mut out);
            sent += out.len();
        }
        assert_eq!(sent, 1, "only the first press is a change");
        // Release one of the two keys: throttle stays on, nothing is sent.
        keys.set(KeyW, false);
        out.clear();
        d.diff(keys.controls(false, &pad), &mut out);
        assert!(out.is_empty());
        keys.set(ArrowUp, false);
        d.diff(keys.controls(false, &pad), &mut out);
        assert_eq!(out, vec![press(InputAction::Accelerate, false)]);
    }

    #[test]
    fn resync_resends_held_keys_after_restart() {
        let mut d = InputDiff::default();
        let mut out = Vec::new();
        let c = Controls { gas: true, left: true, ..Default::default() };
        d.diff(c, &mut out);
        out.clear();
        d.resync();
        d.diff(c, &mut out);
        assert_eq!(out, vec![press(InputAction::Accelerate, true), press(InputAction::SteerLeft, true)]);
    }

    #[test]
    fn analog_steer_with_hysteresis_and_centering() {
        let mut d = InputDiff::default();
        let mut out = Vec::new();
        let mut c = Controls { steer: Some(0.5), ..Default::default() };
        d.diff(c, &mut out);
        assert_eq!(out, vec![Input::Steer(0.5)]);
        out.clear();
        c.steer = Some(0.505);
        d.diff(c, &mut out);
        assert!(out.is_empty());
        c.steer = None;
        d.diff(c, &mut out);
        assert_eq!(out, vec![Input::Steer(0.0)]);
        out.clear();
        d.diff(c, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn numpad_flies_the_free_camera_while_driving() {
        let mut k = KeyState::new(Layout::Original);
        let pad = PadState::default();
        k.set(Numpad8, true);
        assert_eq!(k.free_move(false).forward, 1.0);
        assert!(k.free_move(false).held);
        assert!(!k.controls(true, &pad).gas);
        k.set(ArrowUp, true);
        assert!(k.controls(true, &pad).gas);
        k.set(Numpad8, false);
        assert!(!k.free_move(false).held);
        assert_eq!(k.free_move(true).forward, 1.0);
        k.set(PageDown, true);
        assert_eq!(k.free_move(false).up, -1.0);
    }

    #[test]
    fn wasd_flies_the_free_camera_instead_of_driving() {
        let pad = PadState::default();
        let mut k = KeyState::new(Layout::WithExtras);
        k.set(KeyW, true);
        assert!(k.controls(false, &pad).gas, "W drives outside the free camera");
        assert!(!k.controls(true, &pad).gas, "W belongs to the free camera");
        assert_eq!(k.free_move(false).forward, 1.0);
        k.set(KeyW, false);
        k.set(KeyA, true);
        assert_eq!(k.free_move(false).right, -1.0);
        assert!(!k.controls(true, &pad).left);
        k.set(ArrowUp, true);
        assert!(k.controls(true, &pad).gas, "the arrows keep driving");
        assert_eq!(k.free_move(false).forward, 0.0);
    }

    #[test]
    fn s_flies_back_when_the_brake_keys_are_the_players_and_s_is_still_save_replay() {
        // A list adopted from a profile with Brake on Down + left Shift and the original's S = Save replay: the S extra
        // of Brake is skipped, but the free camera keeps all four WASD directions.
        let mut c = UiControls::default();
        c.keyboard.insert(GameAction::Brake, vec!["ArrowDown".into(), "ShiftLeft".into()]);
        c.sync_list();
        let mut k = KeyState::new(Layout::WithExtras);
        k.set_map(KeyMap::with_settings(Layout::WithExtras, &c));
        let pad = PadState::default();
        for (key, fwd, right) in [(KeyW, 1.0, 0.0), (KeyS, -1.0, 0.0), (KeyA, 0.0, -1.0), (KeyD, 0.0, 1.0)] {
            k.set(key, true);
            let m = k.free_move(false);
            assert_eq!((m.forward, m.right), (fwd, right), "{key:?}");
            assert!(!k.controls(true, &pad).brake);
            k.set(key, false);
        }
        assert!(k.map().actions(KeyS).any(|a| a == SaveReplay), "outside the free camera S still saves");
        assert!(k.map().actions(KeyS).all(|a| a != Brake));
    }

    #[test]
    fn free_camera_follows_the_bindings_of_the_camera_keys() {
        let mut c = UiControls::default();
        // A typical changed profile: Camera Key 8/4/5/6 on W/A/S/D, CameraUp/Down moved to E/Q.
        for (action, key) in [("Camera Key 8", "KeyW"), ("Camera Key 4", "KeyA"), ("Camera Key 5", "KeyS"), ("Camera Key 6", "KeyD"), ("CameraUp", "KeyE"), ("CameraDown", "KeyQ")] {
            c.assign(action, BindDevice::Keyboard, key);
        }
        for layout in [Layout::Original, Layout::WithExtras] {
            let mut k = KeyState::new(layout);
            k.set_map(KeyMap::with_settings(layout, &c));
            let pad = PadState::default();
            k.set(KeyS, true);
            assert_eq!(k.free_move(false).forward, -1.0, "{layout:?}");
            assert!(!k.controls(true, &pad).brake);
            k.set(KeyS, false);
            k.set(KeyE, true);
            assert_eq!(k.free_move(false).up, 1.0);
            k.set(KeyE, false);
            k.set(Numpad8, true);
            assert!(!k.free_move(false).held, "Numpad8 is no longer Camera Key 8");
        }
    }

    #[test]
    fn original_table_matches_the_game() {
        let o = Layout::Original;
        assert_eq!(keys_of(o, Accelerate), [ArrowUp, ShiftRight]);
        assert_eq!(keys_of(o, Brake), [ArrowDown]);
        assert_eq!(keys_of(o, SteerLeft), [ArrowLeft]);
        assert_eq!(keys_of(o, SteerRight), [ArrowRight]);
        assert_eq!(keys_of(o, Respawn), [Enter, ControlRight]);
        assert_eq!(keys_of(o, GiveUp), [Delete, Backspace]);
        assert_eq!(keys_of(o, Menu), [Escape]);
        assert_eq!(keys_of(o, Horn), [Numpad0]);
        assert_eq!(keys_of(o, Camera(1)), [Digit1, Numpad1]);
        assert_eq!(keys_of(o, Camera(9)), [Digit9, Numpad9]);
        assert_eq!(keys_of(o, Camera(10)), [Digit0]);
        assert_eq!(keys_of(o, SaveReplay), [KeyS]);
        assert_eq!(keys_of(o, ToggleScores), [Tab]);
        let map = KeyMap::new(o);
        assert_eq!(map.actions(KeyW).count(), 0, "the original has no WASD");
        assert_eq!(map.actions(Numpad0).collect::<Vec<_>>(), [Horn]);
    }

    #[test]
    fn original_keys_are_unique() {
        let mut seen = HashSet::new();
        for (a, keys) in ORIGINAL_KEYS {
            for k in *keys {
                assert!(seen.insert(*k), "{k:?} doppelt belegt (zuletzt {a:?})");
            }
        }
        assert_eq!(ORIGINAL_KEYS.len(), 43);
    }

    #[test]
    fn extras_only_clash_on_save_replay_and_head_track() {
        let original = KeyMap::new(Layout::Original);
        let mut clashes: Vec<KeyCode> = EXTRA_KEYS
            .iter()
            .flat_map(|(_, ks)| ks.iter().copied())
            .filter(|k| original.actions(*k).next().is_some())
            .collect();
        clashes.sort_by_key(|k| format!("{k:?}"));
        assert_eq!(clashes, [KeyH, KeyS]);
        let map = KeyMap::new(Layout::WithExtras);
        assert_eq!(map.actions(KeyS).collect::<Vec<_>>(), [Brake, Camera(5)]);
        assert_eq!(map.actions(KeyC).collect::<Vec<_>>(), [ToggleChat], "C stays the original's chat key");
        assert_eq!(map.actions(KeyH).collect::<Vec<_>>(), [Horn], "H is the horn extra, the original's head-tracking key has no feature");
        assert_eq!(map.actions(Numpad0).collect::<Vec<_>>(), [Horn]);
        assert_eq!(map.actions(ArrowUp).collect::<Vec<_>>(), [Accelerate]);
    }

    #[test]
    fn original_layout_ignores_wasd() {
        let mut k = KeyState::new(Layout::Original);
        let pad = PadState::default();
        k.set(KeyW, true);
        assert!(!k.controls(false, &pad).gas);
        k.set(ShiftRight, true);
        assert!(k.controls(false, &pad).gas);
        k.set(ControlRight, true);
        assert!(k.controls(false, &pad).respawn);
    }

    fn settings_with(f: impl FnOnce(&mut UiControls)) -> UiControls {
        let mut c = UiControls::default();
        f(&mut c);
        c
    }

    #[test]
    fn settings_defaults_are_the_original_table() {
        let c = UiControls::default();
        for ga in GameAction::ALL {
            let action = settings_action(ga);
            let original: Vec<String> = ORIGINAL_KEYS
                .iter()
                .filter(|(a, _)| *a == action)
                .flat_map(|(_, ks)| ks.iter().map(|k| format!("{k:?}")))
                .collect();
            let expected = match ga {
                GameAction::CameraNext => Vec::new(),
                _ => original,
            };
            assert_eq!(c.keys(ga), expected.as_slice(), "{ga:?}");
        }
        for (_, ks) in ORIGINAL_KEYS.iter().chain(EXTRA_KEYS) {
            assert!(ks.iter().all(|k| parse_key(&format!("{k:?}")) == Some(*k)), "{ks:?} bindable by name");
        }
    }

    #[test]
    fn unchanged_settings_keep_original_table_and_extras() {
        let map = KeyMap::with_settings(Layout::WithExtras, &UiControls::default());
        let plain = KeyMap::new(Layout::WithExtras);
        for k in [ArrowUp, ShiftRight, KeyW, Enter, NumpadEnter, ControlRight, Delete, KeyR, KeyC] {
            assert_eq!(map.actions(k).collect::<Vec<_>>(), plain.actions(k).collect::<Vec<_>>(), "{k:?}");
        }
    }

    #[test]
    fn user_binding_replaces_the_action_and_wins_over_other_actions() {
        let c = settings_with(|c| {
            c.bind_key(GameAction::Accelerate, 0, "KeyX");
            c.bind_key(GameAction::Accelerate, 1, "Space");
        });
        let map = KeyMap::with_settings(Layout::WithExtras, &c);
        assert_eq!(map.keys(Accelerate).collect::<Vec<_>>(), [KeyX, Space]);
        assert_eq!(map.actions(ArrowUp).count(), 0, "old keys of the action are gone");
        assert!(!map.actions(KeyW).any(|a| a == Accelerate), "WASD extra of the action is gone too");
        assert_eq!(map.actions(Space).collect::<Vec<_>>(), [Accelerate], "taken from Chat");
        assert_eq!(map.keys(Brake).collect::<Vec<_>>(), [ArrowDown, KeyS], "other actions keep their keys");
    }

    #[test]
    fn user_key_beats_an_extra_binding_and_cleared_actions_stay_unbound() {
        let c = settings_with(|c| {
            c.bind_key(GameAction::Respawn, 0, "KeyW");
            c.clear_key(GameAction::Respawn, 1);
            c.keyboard.insert(GameAction::CameraNext, Vec::new());
        });
        let map = KeyMap::with_settings(Layout::WithExtras, &c);
        assert_eq!(map.actions(KeyW).collect::<Vec<_>>(), [Respawn]);
        assert_eq!(map.keys(Respawn).collect::<Vec<_>>(), [KeyW]);
        assert_eq!(map.keys(CameraNext).count(), 0);
        let mut keys = KeyState::new(Layout::WithExtras);
        keys.set_map(map);
        keys.set(KeyW, true);
        let ctl = keys.controls(false, &PadState::default());
        assert!(ctl.respawn && !ctl.gas);
    }

    #[test]
    fn unknown_key_names_are_ignored() {
        let c = settings_with(|c| {
            c.keyboard.insert(GameAction::Brake, vec!["KeyNeu".into(), "KeyB".into()]);
        });
        let map = KeyMap::with_settings(Layout::Original, &c);
        assert_eq!(map.keys(Brake).collect::<Vec<_>>(), [KeyB]);
    }

    #[test]
    fn pad_curve_settings_are_clamped() {
        let mut p = Pad::with_gilrs(None);
        p.set_curve(5.0, 0.0);
        assert_eq!((p.dead_zone, p.sensitivity), (0.9, 1.0));
        p.set_curve(0.0, 99.0);
        assert_eq!((p.dead_zone, p.sensitivity), (0.01, 10.0));
    }

    #[test]
    fn steer_curve_is_linear_between_dead_zone_and_saturation() {
        let (d, s) = (DEFAULT_DEAD_ZONE, DEFAULT_SENSITIVITY);
        assert_eq!(steer_curve(0.0, d, s), 0.0);
        assert_eq!(steer_curve(0.1, d, s), 0.0);
        assert_eq!(steer_curve(-0.1, d, s), 0.0);
        assert_eq!(steer_curve(0.105, d, s), 0.0, "below 1 % after rescaling");
        assert!((steer_curve(0.55, d, s) - 0.5).abs() < 1e-6);
        assert!((steer_curve(-0.55, d, s) + 0.5).abs() < 1e-6);
        assert_eq!(steer_curve(1.0, d, s), 1.0);
        assert_eq!(steer_curve(-1.0, d, s), -1.0);
        // Sensitivity shortens the way to full lock: saturation at 0.1 + 0.9 / 2 = 0.55.
        assert!((steer_curve(0.325, d, 2.0) - 0.5).abs() < 1e-6);
        assert_eq!(steer_curve(0.56, d, 2.0), 1.0);
        // Settings are clamped like the original (dead zone 0.01..0.9, sensitivity 1..10).
        assert_eq!(steer_curve(0.5, 0.0, 1.0), steer_curve(0.5, 0.01, 1.0));
        assert_eq!(steer_curve(0.5, 0.1, 0.1), steer_curve(0.5, 0.1, 1.0));
        assert_eq!(steer_curve(0.85, 5.0, 1.0), 0.0);
    }

    #[test]
    fn default_binding_list_is_the_original_table() {
        let c = UiControls::default();
        for (a, keys) in ORIGINAL_KEYS {
            let name = name_of(*a).unwrap();
            let want: Vec<String> = keys.iter().map(|k| format!("{k:?}")).collect();
            assert_eq!(c.inputs(name, BindDevice::Keyboard), want, "{name}");
        }
        let mut from_list: Vec<(KeyCode, Action)> = KeyMap::with_settings(Layout::Original, &c).entries;
        let mut table: Vec<(KeyCode, Action)> = KeyMap::new(Layout::Original).entries;
        from_list.sort_by_key(|(k, _)| format!("{k:?}"));
        table.sort_by_key(|(k, _)| format!("{k:?}"));
        assert_eq!(from_list, table);
        let extras = KeyMap::with_settings(Layout::WithExtras, &c);
        assert_eq!(extras.actions(KeyS).collect::<Vec<_>>(), [Brake, Camera(5)]);
        assert_eq!(extras.actions(KeyW).collect::<Vec<_>>(), [Accelerate, Camera(8)]);
    }

    #[test]
    fn page_bindings_of_other_actions_reach_the_key_map() {
        let mut c = UiControls::default();
        c.assign("Show/hide ghost", BindDevice::Keyboard, "KeyK");
        c.assign("Save replay", BindDevice::Keyboard, "KeyB");
        let map = KeyMap::with_settings(Layout::WithExtras, &c);
        let mut ghost: Vec<KeyCode> = map.keys(ToggleGhost).collect();
        ghost.sort_by_key(|k| format!("{k:?}"));
        assert_eq!(ghost, [KeyG, KeyK]);
        assert_eq!(map.actions(KeyB).collect::<Vec<_>>(), [SaveReplay]);
        // A key taken from an extra stays with the player's action.
        c.assign("Show/hide car names", BindDevice::Keyboard, "KeyW");
        let map = KeyMap::with_settings(Layout::WithExtras, &c);
        assert_eq!(map.actions(KeyW).collect::<Vec<_>>(), [ToggleCarNames]);
        assert!(map.keys(Accelerate).any(|k| k == ArrowUp));
    }

    #[test]
    fn horn_is_bindable_without_breaking_the_original_table() {
        let default = KeyMap::with_settings(Layout::WithExtras, &UiControls::default());
        let mut keys: Vec<KeyCode> = default.keys(Horn).collect();
        keys.sort_by_key(|k| format!("{k:?}"));
        assert_eq!(keys, [KeyH, Numpad0], "default: Num 0 of the original plus the H extra");
        let c = settings_with(|c| c.bind_key(GameAction::Horn, 0, "KeyJ"));
        let map = KeyMap::with_settings(Layout::WithExtras, &c);
        assert_eq!(map.keys(Horn).collect::<Vec<_>>(), [KeyJ]);
        assert_eq!(map.actions(KeyH).collect::<Vec<_>>(), [HeadTrack], "a changed binding drops the extras");
        let stolen = settings_with(|c| c.bind_key(GameAction::Horn, 0, "KeyC"));
        let map = KeyMap::with_settings(Layout::WithExtras, &stolen);
        assert_eq!(map.actions(KeyC).collect::<Vec<_>>(), [Horn]);
        assert_eq!(map.keys(CameraNext).count(), 0);
    }

    fn pad_with(f: impl FnOnce(&mut UiControls)) -> Pad {
        let mut p = Pad::with_gilrs(None);
        let mut c = UiControls::default();
        f(&mut c);
        p.set_bindings(PadBindings::from_settings(&c));
        p
    }

    fn feed(p: &mut Pad, evs: &[PadEv]) {
        for e in evs {
            p.handle(*e);
        }
        p.refresh();
    }

    #[test]
    fn default_pad_table_drives_like_before() {
        let mut p = pad_with(|_| {});
        feed(&mut p, &[PadEv::Pressed(Button::South)]);
        assert!(p.state.gas && !p.state.brake);
        assert_eq!(p.take_nav(), [PadNav::Accept]);
        feed(&mut p, &[PadEv::Released(Button::South), PadEv::Value(Button::LeftTrigger2, 0.5)]);
        assert!(!p.state.gas && p.state.brake);
        feed(&mut p, &[PadEv::Value(Button::LeftTrigger2, 0.0), PadEv::Pressed(Button::North)]);
        assert!(!p.state.brake && p.state.respawn);
        feed(&mut p, &[PadEv::Pressed(Button::Start), PadEv::Pressed(Button::East)]);
        assert!(p.take_horn() && p.take_give_up());
        assert!(!p.take_horn() && !p.take_give_up(), "edges fire once");
        feed(&mut p, &[PadEv::Pressed(Button::RightThumb)]);
        assert!(p.take_camera());
    }

    #[test]
    fn pad_works_again_after_focus_loss() {
        let mut p = pad_with(|_| {});
        feed(&mut p, &[PadEv::Pressed(Button::South), PadEv::Axis(Axis::LeftStickX, 0.9), PadEv::Pressed(Button::DPadUp)]);
        p.take_nav();
        // Focus lost while held; the releases never arrive.
        p.release_all();
        assert!(!p.state.gas && p.state.steer.is_none());
        // Focus back: the same button and the D-pad work at once.
        feed(&mut p, &[PadEv::Pressed(Button::South), PadEv::Pressed(Button::DPadUp), PadEv::Axis(Axis::LeftStickX, 0.9)]);
        assert!(p.state.gas && p.state.steer.is_some());
        assert_eq!(p.take_nav(), [PadNav::Accept, PadNav::Up, PadNav::Right]);
    }

    #[test]
    fn a_pad_connected_later_drives_and_navigates() {
        let mut p = pad_with(|_| {});
        assert_eq!(p.connects(), 0);
        feed(&mut p, &[PadEv::Connected]);
        assert_eq!(p.connects(), 1);
        feed(&mut p, &[PadEv::Pressed(Button::South), PadEv::Axis(Axis::LeftStickX, -0.8)]);
        assert!(p.state.gas && p.state.steer.is_some());
        assert_eq!(p.take_nav(), [PadNav::Accept, PadNav::Left], "menu navigation works at once");
        assert!(p.take_any_press(), "so does the loading screen's press any key");
        feed(&mut p, &[PadEv::Disconnected, PadEv::Connected]);
        assert!(!p.state.gas && p.state.steer.is_none(), "a re-plugged pad starts clean");
        feed(&mut p, &[PadEv::Axis(Axis::LeftStickX, -0.8)]);
        assert_eq!(p.take_nav(), [PadNav::Left], "the stick edge is detected again after re-plugging");
    }

    #[test]
    fn a_failed_gilrs_start_is_retried() {
        let mut p = pad_with(|_| {});
        let t0 = std::time::Instant::now();
        let mut tries = 0;
        p.poll_at(t0, || {
            tries += 1;
            None
        });
        p.poll_at(t0 + GILRS_RETRY / 2, || {
            tries += 1;
            None
        });
        assert_eq!(tries, 1, "no second try before the interval has passed");
        p.poll_at(t0 + GILRS_RETRY, || {
            tries += 1;
            None
        });
        assert_eq!(tries, 2);
    }

    #[test]
    fn any_button_or_trigger_counts_as_a_press() {
        let mut p = pad_with(|_| {});
        assert!(!p.take_any_press());
        feed(&mut p, &[PadEv::Pressed(Button::Select)]);
        assert!(p.take_any_press() && !p.take_any_press());
        feed(&mut p, &[PadEv::Value(Button::RightTrigger2, 0.8)]);
        assert!(p.take_any_press());
        feed(&mut p, &[PadEv::Released(Button::Select), PadEv::Axis(Axis::LeftStickX, 0.9)]);
        assert!(!p.take_any_press(), "release and stick are no press");
    }

    #[test]
    fn pad_bindings_follow_the_settings() {
        let mut p = pad_with(|c| {
            c.bind_button(GameAction::Accelerate, GpButton::West);
            c.bind_button(GameAction::Horn, GpButton::LeftThumb);
            c.bind_button(GameAction::SteerLeft, GpButton::DPadLeft);
        });
        feed(&mut p, &[PadEv::Pressed(Button::South)]);
        assert!(!p.state.gas, "A no longer drives once gas is rebound");
        feed(&mut p, &[PadEv::Pressed(Button::West), PadEv::Pressed(Button::DPadLeft)]);
        assert!(p.state.gas && p.state.left && !p.state.right);
        feed(&mut p, &[PadEv::Pressed(Button::LeftThumb), PadEv::Pressed(Button::Start)]);
        assert!(p.take_horn());
        let mut keys = KeyState::new(Layout::Original);
        keys.set(ArrowDown, false);
        assert!(keys.controls(false, &p.state).left, "the pad's d-pad steers");
        feed(&mut p, &[PadEv::Disconnected]);
        assert!(!p.state.gas && !p.state.left);
    }
}
