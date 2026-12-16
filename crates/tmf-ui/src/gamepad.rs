//! gilrs -> `UiLayer` (feature `gamepad`). The client can use `map_button` with its own `Gilrs`
//! or use `GamepadPump` if it has no pad polling of its own.

use gilrs::{Axis, Button, EventType, Gilrs};

use crate::UiLayer;
use crate::settings::GpButton;

pub fn map_button(b: Button) -> Option<GpButton> {
    Some(match b {
        Button::South => GpButton::South,
        Button::East => GpButton::East,
        Button::North => GpButton::North,
        Button::West => GpButton::West,
        Button::LeftTrigger => GpButton::LeftTrigger,
        Button::LeftTrigger2 => GpButton::LeftTrigger2,
        Button::RightTrigger => GpButton::RightTrigger,
        Button::RightTrigger2 => GpButton::RightTrigger2,
        Button::Select => GpButton::Select,
        Button::Start => GpButton::Start,
        Button::Mode => GpButton::Mode,
        Button::LeftThumb => GpButton::LeftThumb,
        Button::RightThumb => GpButton::RightThumb,
        Button::DPadUp => GpButton::DPadUp,
        Button::DPadDown => GpButton::DPadDown,
        Button::DPadLeft => GpButton::DPadLeft,
        Button::DPadRight => GpButton::DPadRight,
        _ => return None,
    })
}

/// Own gilrs polling for the demo (the client already has one in `input.rs`).
pub struct GamepadPump {
    gilrs: Option<Gilrs>,
    lx: f32,
    ly: f32,
}

impl GamepadPump {
    pub fn new() -> GamepadPump {
        GamepadPump { gilrs: Gilrs::new().ok(), lx: 0.0, ly: 0.0 }
    }

    pub fn connected(&self) -> bool {
        self.gilrs.as_ref().is_some_and(|g| g.gamepads().next().is_some())
    }

    /// Drains the event queue into the UI.
    pub fn poll(&mut self, ui: &mut UiLayer) {
        let Some(g) = self.gilrs.as_mut() else { return };
        let mut axes_changed = false;
        while let Some(ev) = g.next_event() {
            match ev.event {
                EventType::ButtonPressed(b, _) => {
                    if let Some(m) = map_button(b) {
                        ui.gamepad_button(m, true);
                    }
                }
                EventType::ButtonReleased(b, _) => {
                    if let Some(m) = map_button(b) {
                        ui.gamepad_button(m, false);
                    }
                }
                EventType::AxisChanged(Axis::LeftStickX, v, _) => {
                    self.lx = v;
                    axes_changed = true;
                }
                EventType::AxisChanged(Axis::LeftStickY, v, _) => {
                    self.ly = v;
                    axes_changed = true;
                }
                _ => {}
            }
        }
        if axes_changed {
            ui.gamepad_axes(self.lx, self.ly);
        }
    }
}

impl Default for GamepadPump {
    fn default() -> Self {
        Self::new()
    }
}
