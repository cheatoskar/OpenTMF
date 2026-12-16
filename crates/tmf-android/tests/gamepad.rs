//! Android gamepad codes in the PC's terms (plain Rust, tested on the host).

#[path = "../src/gamepad.rs"]
#[allow(dead_code)]
mod gamepad;

use gamepad::code::*;
use gamepad::{Mapper, PadAxis, PadButton, PadIn, Trigger, is_joystick_motion, is_pad_source};

fn axes(values: &[(u32, f32)]) -> impl Fn(u32) -> f32 + '_ {
    move |a| values.iter().find(|(c, _)| *c == a).map_or(0.0, |(_, v)| *v)
}

#[test]
fn sources() {
    assert!(is_pad_source(SOURCE_GAMEPAD));
    assert!(is_pad_source(SOURCE_GAMEPAD | 0x101));
    assert!(is_pad_source(SOURCE_JOYSTICK));
    assert!(!is_pad_source(0x101), "keyboard");
    assert!(!is_pad_source(0x201), "d-pad of a TV remote");
    assert!(is_joystick_motion(SOURCE_JOYSTICK));
    assert!(!is_joystick_motion(0x1002), "touchscreen");
}

#[test]
fn buttons_map_like_gilrs() {
    let mut m = Mapper::default();
    assert_eq!(m.key(KEYCODE_BUTTON_A, true, false), Some(vec![PadIn::Button(PadButton::South, true)]));
    assert_eq!(m.key(KEYCODE_BUTTON_B, false, false), Some(vec![PadIn::Button(PadButton::East, false)]));
    assert_eq!(m.key(KEYCODE_BUTTON_X, true, false), Some(vec![PadIn::Button(PadButton::West, true)]));
    assert_eq!(m.key(KEYCODE_BUTTON_Y, true, false), Some(vec![PadIn::Button(PadButton::North, true)]));
    assert_eq!(m.key(KEYCODE_BUTTON_START, true, false), Some(vec![PadIn::Button(PadButton::Start, true)]));
    assert_eq!(m.key(KEYCODE_DPAD_LEFT, true, false), Some(vec![PadIn::Button(PadButton::DPadLeft, true)]));
    assert_eq!(m.key(KEYCODE_BUTTON_A, true, true), Some(vec![]), "repeats are swallowed");
    assert_eq!(m.key(4, true, false), None, "BACK stays a key");
}

#[test]
fn digital_triggers_until_the_pad_shows_axes() {
    let mut m = Mapper::default();
    assert_eq!(m.key(KEYCODE_BUTTON_R2, true, false), Some(vec![PadIn::Trigger(Trigger::Right, 1.0)]));
    assert_eq!(m.key(KEYCODE_BUTTON_R2, false, false), Some(vec![PadIn::Trigger(Trigger::Right, 0.0)]));
    assert_eq!(m.motion(axes(&[(AXIS_GAS, 0.4)])), vec![PadIn::Trigger(Trigger::Right, 0.4)]);
    assert_eq!(m.key(KEYCODE_BUTTON_R2, true, false), Some(vec![]), "the axis rules now");
    let out = m.motion(axes(&[(AXIS_RTRIGGER, 0.7), (AXIS_GAS, 0.7), (AXIS_BRAKE, 0.2)]));
    assert_eq!(out, vec![PadIn::Trigger(Trigger::Left, 0.2), PadIn::Trigger(Trigger::Right, 0.7)]);
}

#[test]
fn sticks_report_changes_with_y_up() {
    let mut m = Mapper::default();
    let out = m.motion(axes(&[(AXIS_X, -0.8), (AXIS_Y, 0.5), (AXIS_RZ, -1.0)]));
    assert_eq!(
        out,
        vec![
            PadIn::Axis(PadAxis::LeftStickX, -0.8),
            PadIn::Axis(PadAxis::LeftStickY, -0.5),
            PadIn::Axis(PadAxis::RightStickY, 1.0)
        ]
    );
    assert!(m.motion(axes(&[(AXIS_X, -0.8), (AXIS_Y, 0.5), (AXIS_RZ, -1.0)])).is_empty());
    assert_eq!(m.motion(axes(&[(AXIS_X, 3.0)])).first(), Some(&PadIn::Axis(PadAxis::LeftStickX, 1.0)));
}

#[test]
fn hat_is_the_d_pad() {
    let mut m = Mapper::default();
    assert_eq!(m.motion(axes(&[(AXIS_HAT_X, -1.0)])), vec![PadIn::Button(PadButton::DPadLeft, true)]);
    assert_eq!(
        m.motion(axes(&[(AXIS_HAT_X, 1.0)])),
        vec![PadIn::Button(PadButton::DPadLeft, false), PadIn::Button(PadButton::DPadRight, true)]
    );
    assert_eq!(
        m.motion(axes(&[(AXIS_HAT_Y, -1.0)])),
        vec![PadIn::Button(PadButton::DPadRight, false), PadIn::Button(PadButton::DPadUp, true)]
    );
    assert_eq!(m.motion(axes(&[])), vec![PadIn::Button(PadButton::DPadUp, false)]);
}

#[test]
fn use_needs_a_real_input() {
    assert!(PadIn::Button(PadButton::South, true).is_use());
    assert!(!PadIn::Button(PadButton::South, false).is_use());
    assert!(!PadIn::Axis(PadAxis::LeftStickX, 0.2).is_use(), "stick drift");
    assert!(PadIn::Axis(PadAxis::LeftStickX, -0.7).is_use());
    assert!(PadIn::Trigger(Trigger::Right, 0.3).is_use());
}
