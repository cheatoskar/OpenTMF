//! Shortcuts with Ctrl go by what is written on the key, all other keys by their place on the keyboard as in the game.

use winit::keyboard::{Key, KeyCode};

/// The key a shortcut means: on a German keyboard Z and Y have changed places. Keyboards without Latin letters keep the
/// place.
pub fn shortcut(place: KeyCode, label: &Key, ctrl: bool) -> KeyCode {
    let Key::Character(c) = label else { return place };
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

#[cfg(test)]
mod tests {
    use super::*;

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
