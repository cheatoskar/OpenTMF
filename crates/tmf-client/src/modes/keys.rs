//! The keys of the modes: the item button and the jump key of every player, and what the loading picture says of them. Which
//! key it is stands in `tmf_ui::player_keys`.

use tmf_ui::player_keys::PlayerAction;
use winit::keyboard::KeyCode;

use super::registry;
use crate::input::{KeyMap, Pad};
use crate::split::Device;

/// Which of the two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    /// Uses an item, or whatever the mode has for it.
    Item,
    Jump,
}

impl From<Job> for PlayerAction {
    fn from(j: Job) -> PlayerAction {
        match j {
            Job::Item => PlayerAction::Item,
            Job::Jump => PlayerAction::Jump,
        }
    }
}

/// Every key of a mode is asked for here.
pub fn keys(a: impl Into<PlayerAction>, d: Device, map: &KeyMap) -> Vec<KeyCode> {
    d.seat().map(|s| map.player_keys(&s, a.into()).collect()).unwrap_or_default()
}

/// One of the players has this key for a mode of this race, whatever else it does in a race for one.
pub fn is_mode_key(code: KeyCode, devices: &[Device], map: &KeyMap) -> bool {
    let wanted = |a| match a {
        PlayerAction::Item => registry::with_rules().next().is_some(),
        PlayerAction::Jump => registry::running().any(|m| m.jump.is_some()),
        PlayerAction::Portal1 | PlayerAction::Portal2 => super::portal::on(),
        _ => false,
    };
    devices.iter().filter_map(|d| d.seat()).any(|s| map.player_actions(&s, code).any(wanted))
}

/// What is printed on the keys or the button of `d`; `None`: the only player, who has every device.
pub fn label(a: impl Into<PlayerAction>, d: Option<Device>, map: &KeyMap, pad: &Pad) -> String {
    let a = a.into();
    let buttons = match d {
        Some(Device::Pad(id)) => pad.button_labels(a, Some(id)),
        None => pad.button_labels(a, None),
        _ => Vec::new(),
    };
    let keys = keys(a, d.unwrap_or(Device::Keyboard), map).into_iter().map(printed);
    keys.chain(buttons.into_iter().map(String::from)).collect::<Vec<_>>().join(BETWEEN)
}

/// Between keys for the same thing.
const BETWEEN: &str = " / ";
/// Between keys for several things.
const ALL: &str = "\n";

/// The keys of a [`label`] one by one, in the language of the game.
pub fn caps(label: &str, tr: &dyn Fn(&str) -> String) -> Vec<String> {
    let word = |k: &str| if k.starts_with('|') { tr(k) } else { crate::key_page::word(k, tr) };
    let words = |k: &str| {
        let all: Vec<String> = k.split(ALL).map(word).collect();
        all.join(if all.iter().all(|w| w.chars().count() == 1) { " " } else { ", " })
    };
    label.split(BETWEEN).filter(|k| !k.is_empty()).map(words).collect()
}

/// The driving keys of a half of the keyboard as a [`label`].
pub fn driving(d: Device, map: &KeyMap) -> String {
    const ACTIONS: [PlayerAction; 4] = [PlayerAction::Accelerate, PlayerAction::SteerLeft, PlayerAction::Brake, PlayerAction::SteerRight];
    let first: Vec<KeyCode> = ACTIONS.iter().filter_map(|a| keys(*a, d, map).first().copied()).collect();
    match first[..] {
        [KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD] => "W A S D".into(),
        [KeyCode::ArrowUp, KeyCode::ArrowLeft, KeyCode::ArrowDown, KeyCode::ArrowRight] => "|Keys|Arrow keys".into(),
        _ => first.into_iter().map(printed).collect::<Vec<_>>().join(ALL),
    }
}

/// The same for a line of text, where a stroke between two keys would look like a key.
pub fn in_words(label: &str, tr: &dyn Fn(&str) -> String) -> String {
    caps(label, tr).join(&format!(" {} ", tr("|Keys|or")))
}

/// Keys the loading picture of the game knows nothing of: what they do and what is printed on them. `devices`: of the
/// players in split screen, empty for one player.
pub fn keys_to_show(devices: &[Device], map: &KeyMap, pad: &Pad) -> Vec<(&'static str, String)> {
    let jobs = [(Job::Item, registry::running().find_map(|m| m.button)), (Job::Jump, registry::running().find_map(|m| m.jump))];
    let mut out: Vec<(&'static str, String)> = Vec::new();
    let item = |out: &mut Vec<_>, d: Option<Device>| {
        for (job, what) in jobs.iter().filter_map(|(j, w)| Some((*j, (*w)?))) {
            let label = label(job, d, map, pad);
            if !label.is_empty() && !out.iter().any(|(w, l)| *w == what && *l == label) {
                out.push((what, label));
            }
        }
    };
    if devices.is_empty() {
        item(&mut out, None);
        for (what, click, a) in registry::running().flat_map(|m| m.keys) {
            let chosen = keys(*a, Device::Keyboard, map).into_iter().map(printed);
            out.push((*what, [click.to_string()].into_iter().chain(chosen).collect::<Vec<_>>().join(BETWEEN)));
        }
    }
    for d in devices {
        if matches!(d, Device::Wasd | Device::Arrows) {
            out.push(("DRIVE", driving(*d, map)));
        }
        item(&mut out, Some(*d));
    }
    out
}

/// A key as the keyboard layout in use has it.
pub fn printed(code: KeyCode) -> String {
    let name = tmf_ui::settings::key_name(code);
    #[cfg(windows)]
    if !name.starts_with("Numpad") {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VK_TO_CHAR, MAPVK_VSC_TO_VK, MapVirtualKeyW};
        use winit::platform::scancode::PhysicalKeyExtScancode;
        if let Some(scan) = winit::keyboard::PhysicalKey::Code(code).to_scancode() {
            // SAFETY: plain values in and out. The top bit marks a dead key.
            let c = unsafe { MapVirtualKeyW(MapVirtualKeyW(scan, MAPVK_VSC_TO_VK), MAPVK_VK_TO_CHAR) } & 0xffff;
            if let Some(c) = char::from_u32(c).filter(|c| !c.is_control() && !c.is_whitespace()) {
                // "ß" has no single capital letter.
                let big = c.to_uppercase();
                return if big.len() == 1 { big.to_string() } else { c.to_string() };
            }
        }
    }
    us_sign(code).map_or_else(|| tmf_ui::settings::key_label(&name), String::from)
}

/// What a US keyboard has on its punctuation keys, for systems that are not asked for the layout.
fn us_sign(code: KeyCode) -> Option<&'static str> {
    Some(match code {
        KeyCode::Slash => "/",
        KeyCode::Backslash => "\\",
        KeyCode::Minus => "-",
        KeyCode::Equal => "=",
        KeyCode::Comma => ",",
        KeyCode::Period => ".",
        KeyCode::Semicolon => ";",
        KeyCode::Quote => "'",
        KeyCode::BracketLeft => "[",
        KeyCode::BracketRight => "]",
        KeyCode::Backquote => "`",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn punctuation_keys_show_a_sign_on_every_system() {
        use KeyCode::*;
        for c in [Slash, Backslash, Minus, Equal, Comma, Period, Semicolon, Quote, BracketLeft, BracketRight, Backquote] {
            assert!(us_sign(c).is_some_and(|s| s.len() == 1), "{c:?}");
            assert_eq!(printed(c).chars().count(), 1, "{c:?}");
        }
        assert_eq!((us_sign(Slash), us_sign(KeyQ), us_sign(Numpad1)), (Some("/"), None, None));
    }
}
