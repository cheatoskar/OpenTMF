//! Input: winit events -> egui events and menu navigation (`NavKey`).

use egui::{Event, Modifiers, PointerButton, Pos2};
use winit::event::{ElementState, MouseButton, MouseScrollDelta};
use winit::keyboard::{KeyCode, ModifiersState};

/// Abstract menu input, the same for keyboard and gamepad.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NavKey {
    Up,
    Down,
    Left,
    Right,
    /// Enter / Pad A.
    Confirm,
    /// Esc / Pad B.
    Back,
    /// Pad X: reset search/filter.
    Secondary,
    /// F2 / Pad Y: change sorting.
    Tertiary,
    /// Shift+Tab / pad LB.
    PrevTab,
    /// Tab / Pad RB.
    NextTab,
    PageUp,
    PageDown,
    Home,
    End,
    /// Del/Backspace: clear binding.
    Clear,
    /// Esc or Start while racing.
    Pause,
    /// F3.
    ToggleFps,
    /// Printable character without a focused text field (starts the search).
    Char(char),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputDevice {
    Keyboard,
    Gamepad,
}

pub fn nav_for_key(code: KeyCode, shift: bool) -> Option<NavKey> {
    Some(match code {
        KeyCode::ArrowUp => NavKey::Up,
        KeyCode::ArrowDown => NavKey::Down,
        KeyCode::ArrowLeft => NavKey::Left,
        KeyCode::ArrowRight => NavKey::Right,
        KeyCode::Enter | KeyCode::NumpadEnter => NavKey::Confirm,
        KeyCode::Escape => NavKey::Back,
        KeyCode::PageUp => NavKey::PageUp,
        KeyCode::PageDown => NavKey::PageDown,
        KeyCode::Home => NavKey::Home,
        KeyCode::End => NavKey::End,
        KeyCode::Delete | KeyCode::Backspace => NavKey::Clear,
        KeyCode::Tab => {
            if shift {
                NavKey::PrevTab
            } else {
                NavKey::NextTab
            }
        }
        KeyCode::F2 => NavKey::Tertiary,
        KeyCode::F3 => NavKey::ToggleFps,
        _ => return None,
    })
}

pub fn egui_key(code: KeyCode) -> Option<egui::Key> {
    use egui::Key as K;
    Some(match code {
        KeyCode::ArrowUp => K::ArrowUp,
        KeyCode::ArrowDown => K::ArrowDown,
        KeyCode::ArrowLeft => K::ArrowLeft,
        KeyCode::ArrowRight => K::ArrowRight,
        KeyCode::Escape => K::Escape,
        KeyCode::Tab => K::Tab,
        KeyCode::Backspace => K::Backspace,
        KeyCode::Enter | KeyCode::NumpadEnter => K::Enter,
        KeyCode::Space => K::Space,
        KeyCode::Delete => K::Delete,
        KeyCode::Home => K::Home,
        KeyCode::End => K::End,
        KeyCode::PageUp => K::PageUp,
        KeyCode::PageDown => K::PageDown,
        KeyCode::KeyA => K::A,
        KeyCode::KeyC => K::C,
        KeyCode::KeyV => K::V,
        KeyCode::KeyX => K::X,
        _ => return None,
    })
}

pub fn egui_modifiers(m: ModifiersState) -> Modifiers {
    Modifiers {
        alt: m.alt_key(),
        ctrl: m.control_key(),
        shift: m.shift_key(),
        mac_cmd: false,
        command: m.control_key(),
    }
}

pub fn pointer_button(b: MouseButton) -> Option<PointerButton> {
    match b {
        MouseButton::Left => Some(PointerButton::Primary),
        MouseButton::Right => Some(PointerButton::Secondary),
        MouseButton::Middle => Some(PointerButton::Middle),
        _ => None,
    }
}

pub fn pointer_event(pos: Pos2, b: PointerButton, state: ElementState, mods: Modifiers) -> Event {
    Event::PointerButton { pos, button: b, pressed: state == ElementState::Pressed, modifiers: mods }
}

pub fn wheel_event(delta: MouseScrollDelta, ppp: f32, mods: Modifiers) -> Event {
    match delta {
        MouseScrollDelta::LineDelta(x, y) => {
            Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: egui::vec2(x, y), modifiers: mods, phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown }
        }
        MouseScrollDelta::PixelDelta(p) => Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(p.x as f32, p.y as f32) / ppp,
            modifiers: mods,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        },
    }
}

/// Printable text of a key press (control characters and shortcuts excluded).
pub fn printable(text: &str, ctrl: bool) -> Option<&str> {
    if ctrl || text.is_empty() || text.chars().any(|c| c.is_control()) {
        None
    } else {
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printable_filters_control_and_shortcuts() {
        assert_eq!(printable("a", false), Some("a"));
        assert_eq!(printable("ä", false), Some("ä"));
        assert_eq!(printable("\r", false), None);
        assert_eq!(printable("a", true), None);
        assert_eq!(printable("", false), None);
    }

    #[test]
    fn tab_direction_follows_shift() {
        assert_eq!(nav_for_key(KeyCode::Tab, false), Some(NavKey::NextTab));
        assert_eq!(nav_for_key(KeyCode::Tab, true), Some(NavKey::PrevTab));
        assert_eq!(nav_for_key(KeyCode::KeyQ, false), None);
    }
}
