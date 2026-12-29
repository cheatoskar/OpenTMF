//! Shortcuts with Ctrl go by what is written on the key, all other keys by their place on the keyboard as in the game.

use winit::keyboard::KeyCode;

use crate::panel::Kit;

/// The key a shortcut means: on a German keyboard Z and Y have changed places. Keyboards without Latin letters keep the
/// place.
pub fn shortcut(place: KeyCode, label: &winit::keyboard::Key, ctrl: bool) -> KeyCode {
    let winit::keyboard::Key::Character(c) = label else { return place };
    let mut chars = c.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else { return place };
    if ctrl { letter(c.to_ascii_uppercase()).unwrap_or(place) } else { place }
}

fn letter(c: char) -> Option<KeyCode> {
    use KeyCode::*;
    const ALL: [KeyCode; 26] =
        [KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM, KeyN, KeyO, KeyP, KeyQ, KeyR, KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ];
    c.is_ascii_uppercase().then(|| ALL[(c as u8 - b'A') as usize])
}

/// A key on a button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    ctrl: bool,
    shift: bool,
    code: KeyCode,
}

impl Key {
    pub const fn of(code: KeyCode) -> Key {
        Key { ctrl: false, shift: false, code }
    }

    pub const fn ctrl(code: KeyCode) -> Key {
        Key { ctrl: true, shift: false, code }
    }

    pub const fn shift(code: KeyCode) -> Key {
        Key { ctrl: false, shift: true, code }
    }

    /// As it is printed on the keyboard in use.
    pub fn shown(self, kit: &Kit) -> String {
        let name = match self.code {
            KeyCode::Delete => kit.t("|Key|Del"),
            KeyCode::PageUp => kit.t("|Key|Pg up"),
            KeyCode::PageDown => kit.t("|Key|Pg dn"),
            KeyCode::ControlRight => kit.t("|Key|R Ctrl"),
            KeyCode::NumpadAdd => "+".into(),
            KeyCode::NumpadSubtract => "-".into(),
            // With Ctrl the letter counts, not the place.
            c if self.ctrl => tmf_ui::settings::key_label(&tmf_ui::settings::key_name(c)),
            c => printed(c),
        };
        let mut out = String::new();
        if self.ctrl {
            out += &(kit.t("|Key|Ctrl") + "+");
        }
        if self.shift {
            out += &(kit.t("|Key|Shift") + "+");
        }
        out + &name
    }
}

pub(crate) const GERMAN: &[(&str, &str)] =
    &[("|Key|Ctrl", "Strg"), ("|Key|Shift", "Umsch"), ("|Key|Del", "Entf"), ("|Key|Pg up", "Bild auf"), ("|Key|Pg dn", "Bild ab"), ("|Key|R Ctrl", "Strg re.")];

/// A key as the keyboard layout in use has it.
fn printed(code: KeyCode) -> String {
    let name = tmf_ui::settings::key_name(code);
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VK_TO_CHAR, MAPVK_VSC_TO_VK, MapVirtualKeyW};
        use winit::platform::scancode::PhysicalKeyExtScancode;
        if let Some(scan) = winit::keyboard::PhysicalKey::Code(code).to_scancode() {
            // SAFETY: plain values in and out. The top bit marks a dead key.
            let c = unsafe { MapVirtualKeyW(MapVirtualKeyW(scan, MAPVK_VSC_TO_VK), MAPVK_VK_TO_CHAR) } & 0xffff;
            if let Some(c) = char::from_u32(c).filter(|c| !c.is_control() && !c.is_whitespace()) {
                return c.to_uppercase().to_string();
            }
        }
    }
    tmf_ui::settings::key_label(&name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::Key;

    #[test]
    fn shortcuts_go_by_the_label() {
        let key = |s: &str| Key::Character(s.into());
        assert_eq!(shortcut(KeyCode::KeyY, &key("z"), true), KeyCode::KeyZ);
        assert_eq!(shortcut(KeyCode::KeyZ, &key("Y"), true), KeyCode::KeyY, "with shift");
        assert_eq!(shortcut(KeyCode::Semicolon, &key("m"), true), KeyCode::KeyM);
        assert_eq!(shortcut(KeyCode::KeyY, &key("z"), false), KeyCode::KeyY, "the game goes by the place");
        assert_eq!(shortcut(KeyCode::KeyZ, &key("я"), true), KeyCode::KeyZ);
        assert_eq!(shortcut(KeyCode::Semicolon, &key("ö"), true), KeyCode::Semicolon);
        assert_eq!(shortcut(KeyCode::Delete, &Key::Named(winit::keyboard::NamedKey::Delete), true), KeyCode::Delete);
    }
}
