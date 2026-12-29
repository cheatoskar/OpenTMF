//! The list of all keys (`tmf_ui::key_list`) against the key handlers of the editors.

use std::collections::BTreeSet;

use tmf_ui::key_list::{Keys, SECTIONS};

/// Key names in `src` from `start` to the end of that function.
fn handled(src: &str, start: &str) -> BTreeSet<String> {
    let from = &src[src.find(start).expect(start)..];
    let body = &from[..from.find("\n    }\r\n").or_else(|| from.find("\n    }\n")).expect("its end")];
    let name = |s: &str| s.split(|c: char| !c.is_alphanumeric()).next().map(String::from);
    let mut out: BTreeSet<String> = body.split("KeyCode::").skip(1).filter_map(name).collect();
    if body.contains("digit(code)") {
        out.extend((1..=9).map(|n| format!("Digit{n}")));
    }
    out
}

fn listed(section: &str) -> BTreeSet<String> {
    let s = SECTIONS.iter().find(|s| s.id == section).expect(section);
    let keys = s.rows.iter().filter_map(|r| if let Keys::Fixed(k) = r.keys { Some(k) } else { None }).flatten();
    let mut out: BTreeSet<String> = keys.flat_map(|k| k.split('+')).filter(|k| !["Ctrl", "Shift", "Alt", "Wheel"].contains(k) && !k.starts_with("Mouse")).map(String::from).collect();
    if out.remove("#1-9") {
        out.extend((1..=9).map(|n| format!("Digit{n}")));
    }
    out
}

fn compare(section: &str, handled: BTreeSet<String>, not_shown: &[&str]) {
    let shown = listed(section);
    let missing: Vec<_> = handled.difference(&shown).filter(|k| !not_shown.contains(&k.as_str())).collect();
    let dead: Vec<_> = shown.difference(&handled).collect();
    assert!(missing.is_empty() && dead.is_empty(), "{section}: not in the list {missing:?}, without a use {dead:?}");
}

#[test]
fn the_list_has_every_key_of_the_editors() {
    let lib = include_str!("lib.rs");
    // The second key for the same, on keyboards without a number pad.
    let twins = ["Equal", "Minus", "NumpadEnter"];
    compare("editor", handled(lib, "if code == KeyCode::F2 {"), &twins);
    let mut area = handled(include_str!("region_run.rs"), "pub(crate) fn region_key(");
    let run = include_str!("region_run.rs");
    let acts = &run[run.find("KeyCode::KeyB if !ctrl").expect("key_act")..];
    let name = |s: &str| s.split(|c: char| !c.is_alphanumeric()).next().map(String::from);
    area.extend(acts[..acts.find("_ => return None").or_else(|| acts.find("\n}")).expect("its end")].split("KeyCode::").skip(1).filter_map(name));
    area.insert("KeyB".into());
    compare("area", area, &[]);
    let replay = include_str!("replay.rs");
    compare("mediatracker", handled(&replay[replay.find("pub fn on_key(").expect("on_key")..], "let step = if shift"), &[]);
    // Undo and redo on one key, the tools on 1 to 9, the way out and the ways to the other groups are in the editor's parts
    // of the list.
    let others = ["Equal", "Minus", "KeyU", "KeyR", "Backquote", "Digit1", "Digit2", "Digit3", "Digit4", "Digit5", "Digit6", "Digit7", "Digit8", "Digit9", "KeyB", "KeyO", "KeyP"];
    let resting = ["KeyS", "KeyG", "Comma", "F5", "Numpad2", "Numpad4", "Numpad6", "Numpad8"];
    compare("objects", handled(include_str!("placing_run.rs"), "pub(crate) fn placing_key("), &[&others[..], &resting[..]].concat());
    // The numbers choose a model from a table; the second keys and the resting ones as above.
    let more = ["Tab", "NumpadEnter", "Equal", "Minus", "KeyU", "KeyR", "Backquote", "KeyB", "KeyO", "KeyP"];
    compare("own", handled(include_str!("pieces_run.rs"), "pub(crate) fn pieces_key("), &[&more[..], &resting[..]].concat());
}
