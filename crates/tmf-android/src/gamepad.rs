//! Android gamepad input in the PC's terms (gilrs): key codes and axes of `android.view.KeyEvent`/`MotionEvent`
//! become pad buttons, stick axes (y up, as gilrs reports them) and analog triggers. Plain Rust, tested on the host;
//! the activity's input filter (app.rs) feeds it.

/// Android constants (`android.view.InputDevice`, `KeyEvent`, `MotionEvent`).
pub mod code {
    pub const SOURCE_CLASS_JOYSTICK: u32 = 0x10;
    pub const SOURCE_GAMEPAD: u32 = 0x401;
    pub const SOURCE_JOYSTICK: u32 = 0x0100_0010;

    pub const KEYCODE_DPAD_UP: u32 = 19;
    pub const KEYCODE_DPAD_DOWN: u32 = 20;
    pub const KEYCODE_DPAD_LEFT: u32 = 21;
    pub const KEYCODE_DPAD_RIGHT: u32 = 22;
    pub const KEYCODE_BUTTON_A: u32 = 96;
    pub const KEYCODE_BUTTON_B: u32 = 97;
    pub const KEYCODE_BUTTON_C: u32 = 98;
    pub const KEYCODE_BUTTON_X: u32 = 99;
    pub const KEYCODE_BUTTON_Y: u32 = 100;
    pub const KEYCODE_BUTTON_Z: u32 = 101;
    pub const KEYCODE_BUTTON_L1: u32 = 102;
    pub const KEYCODE_BUTTON_R1: u32 = 103;
    pub const KEYCODE_BUTTON_L2: u32 = 104;
    pub const KEYCODE_BUTTON_R2: u32 = 105;
    pub const KEYCODE_BUTTON_THUMBL: u32 = 106;
    pub const KEYCODE_BUTTON_THUMBR: u32 = 107;
    pub const KEYCODE_BUTTON_START: u32 = 108;
    pub const KEYCODE_BUTTON_SELECT: u32 = 109;
    pub const KEYCODE_BUTTON_MODE: u32 = 110;

    pub const AXIS_X: u32 = 0;
    pub const AXIS_Y: u32 = 1;
    pub const AXIS_Z: u32 = 11;
    pub const AXIS_RZ: u32 = 14;
    pub const AXIS_HAT_X: u32 = 15;
    pub const AXIS_HAT_Y: u32 = 16;
    pub const AXIS_LTRIGGER: u32 = 17;
    pub const AXIS_RTRIGGER: u32 = 18;
    pub const AXIS_GAS: u32 = 22;
    pub const AXIS_BRAKE: u32 = 23;

    /// Axes read from a joystick `MotionEvent`.
    pub const READ_AXES: [u32; 10] =
        [AXIS_X, AXIS_Y, AXIS_Z, AXIS_RZ, AXIS_HAT_X, AXIS_HAT_Y, AXIS_LTRIGGER, AXIS_RTRIGGER, AXIS_GAS, AXIS_BRAKE];
}

use code::*;

/// Pad buttons, named like gilrs (`Button`) so the client maps them one to one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadButton {
    South,
    East,
    West,
    North,
    LeftTrigger,
    RightTrigger,
    Select,
    Start,
    Mode,
    LeftThumb,
    RightThumb,
    DPadUp,
    DPadDown,
    DPadLeft,
    DPadRight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadAxis {
    LeftStickX,
    LeftStickY,
    RightStickX,
    RightStickY,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PadIn {
    Button(PadButton, bool),
    /// Trigger value 0..1 (gilrs: `ButtonChanged` of `LeftTrigger2`/`RightTrigger2`).
    Trigger(Trigger, f32),
    /// Stick axis -1..1, y positive up.
    Axis(PadAxis, f32),
}

impl PadIn {
    /// The player is using the pad (not the drift of a resting stick): hides the touch driving buttons.
    pub fn is_use(&self) -> bool {
        match *self {
            PadIn::Button(_, down) => down,
            PadIn::Trigger(_, v) => v > 0.1,
            PadIn::Axis(_, v) => v.abs() > 0.5,
        }
    }
}

/// Key events of these sources come from a gamepad (Android sends d-pad keys of TV remotes as `SOURCE_DPAD`, which
/// stay keyboard keys).
pub fn is_pad_source(source: u32) -> bool {
    source & SOURCE_GAMEPAD == SOURCE_GAMEPAD || source & SOURCE_CLASS_JOYSTICK != 0
}

/// Motion events of this source carry joystick axes (winit would turn them into touches).
pub fn is_joystick_motion(source: u32) -> bool {
    source & SOURCE_CLASS_JOYSTICK != 0
}

fn button_of(keycode: u32) -> Option<PadButton> {
    Some(match keycode {
        KEYCODE_BUTTON_A => PadButton::South,
        KEYCODE_BUTTON_B => PadButton::East,
        KEYCODE_BUTTON_X => PadButton::West,
        KEYCODE_BUTTON_Y => PadButton::North,
        KEYCODE_BUTTON_L1 => PadButton::LeftTrigger,
        KEYCODE_BUTTON_R1 => PadButton::RightTrigger,
        KEYCODE_BUTTON_THUMBL => PadButton::LeftThumb,
        KEYCODE_BUTTON_THUMBR => PadButton::RightThumb,
        KEYCODE_BUTTON_START => PadButton::Start,
        KEYCODE_BUTTON_SELECT => PadButton::Select,
        KEYCODE_BUTTON_MODE => PadButton::Mode,
        KEYCODE_DPAD_UP => PadButton::DPadUp,
        KEYCODE_DPAD_DOWN => PadButton::DPadDown,
        KEYCODE_DPAD_LEFT => PadButton::DPadLeft,
        KEYCODE_DPAD_RIGHT => PadButton::DPadRight,
        _ => return None,
    })
}

/// State between events: last axis values (only changes are reported, like gilrs) and the hat as a d-pad.
#[derive(Default, Debug)]
pub struct Mapper {
    sticks: [f32; 4],
    triggers: [f32; 2],
    hat: [i8; 2],
    /// The pad reports analog trigger axes; its L2/R2 keys (sent as well by some pads) are ignored then.
    trigger_axes: bool,
}

impl Mapper {
    /// A key event of a pad source; `None` if the key is no pad key (it stays with the keyboard path).
    pub fn key(&mut self, keycode: u32, down: bool, repeat: bool) -> Option<Vec<PadIn>> {
        let trigger = match keycode {
            KEYCODE_BUTTON_L2 => Some(Trigger::Left),
            KEYCODE_BUTTON_R2 => Some(Trigger::Right),
            _ => None,
        };
        if let Some(t) = trigger {
            if repeat || self.trigger_axes {
                return Some(Vec::new());
            }
            let v = if down { 1.0 } else { 0.0 };
            self.triggers[t as usize] = v;
            return Some(vec![PadIn::Trigger(t, v)]);
        }
        if matches!(keycode, KEYCODE_BUTTON_C | KEYCODE_BUTTON_Z) {
            return Some(Vec::new());
        }
        let b = button_of(keycode)?;
        Some(if repeat { Vec::new() } else { vec![PadIn::Button(b, down)] })
    }

    /// A joystick motion event: `axis(code)` reads `MotionEvent.getAxisValue` of the first pointer.
    pub fn motion(&mut self, axis: impl Fn(u32) -> f32) -> Vec<PadIn> {
        let mut out = Vec::new();
        let sticks = [
            (PadAxis::LeftStickX, axis(AXIS_X)),
            (PadAxis::LeftStickY, -axis(AXIS_Y)),
            (PadAxis::RightStickX, axis(AXIS_Z)),
            (PadAxis::RightStickY, -axis(AXIS_RZ)),
        ];
        for (i, (a, v)) in sticks.into_iter().enumerate() {
            let v = if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 };
            if v != self.sticks[i] {
                self.sticks[i] = v;
                out.push(PadIn::Axis(a, v));
            }
        }
        // Pads report a trigger as LTRIGGER/RTRIGGER, BRAKE/GAS or both.
        let triggers = [axis(AXIS_LTRIGGER).max(axis(AXIS_BRAKE)), axis(AXIS_RTRIGGER).max(axis(AXIS_GAS))];
        for (i, v) in triggers.into_iter().enumerate() {
            let v = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
            if v > 0.0 {
                self.trigger_axes = true;
            }
            if self.trigger_axes && v != self.triggers[i] {
                self.triggers[i] = v;
                out.push(PadIn::Trigger(if i == 0 { Trigger::Left } else { Trigger::Right }, v));
            }
        }
        // The hat is the d-pad of most pads (gilrs on Linux reports it as d-pad buttons too).
        let hat = [axis(AXIS_HAT_X), axis(AXIS_HAT_Y)];
        for (i, v) in hat.into_iter().enumerate() {
            let d: i8 = if v < -0.5 {
                -1
            } else if v > 0.5 {
                1
            } else {
                0
            };
            let old = self.hat[i];
            if d == old {
                continue;
            }
            let dirs = if i == 0 { [PadButton::DPadLeft, PadButton::DPadRight] } else { [PadButton::DPadUp, PadButton::DPadDown] };
            if old != 0 {
                out.push(PadIn::Button(dirs[usize::from(old > 0)], false));
            }
            if d != 0 {
                out.push(PadIn::Button(dirs[usize::from(d > 0)], true));
            }
            self.hat[i] = d;
        }
        out
    }

    /// The pad is gone (the client releases what it held).
    pub fn reset(&mut self) {
        *self = Mapper::default();
    }
}

/// Device sources (`InputDevice.getSources`) of a gamepad or joystick.
pub fn is_gamepad_device(sources: u32) -> bool {
    sources & SOURCE_GAMEPAD == SOURCE_GAMEPAD || sources & SOURCE_JOYSTICK == SOURCE_JOYSTICK
}
