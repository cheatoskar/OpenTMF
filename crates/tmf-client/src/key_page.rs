//! All keys as a list in the menu on Insert, behind a button of our page (`modes_page`), from the same table as the
//! launcher's overview. The keys of a race are the player's own.

#[cfg(feature = "mods")]
use tmf_plugins::page::{Kind, Row};
#[cfg(feature = "mods")]
use tmf_ui::key_list::SECTIONS;
#[cfg(feature = "mods")]
use tmf_ui::settings::Controls;

/// Names of keys that are words; the others stay as they are printed.
const WORDS: [&str; 35] = ["Accelerate", "Brake", 
    "Mouse", "Left click", "Right click", "Middle click", "Mouse wheel", "Arrow up", "Arrow down", "Arrow left", "Arrow right", "Space",
    "Enter", "Num Enter", "Left Shift", "Right Shift", "Left Ctrl", "Right Ctrl", "Left Alt", "Right Alt", "Shift", "Ctrl", "Backspace", "Del",
    "Ins", "Page up", "Page down", "Home", "End", "Key left of right Shift", "Right stick", "Left stick", "Pad up", "Pad down", "None",
];

/// What is printed on a key, in the language of the game.
pub fn word(t: &str, tr: &dyn Fn(&str) -> String) -> String {
    if WORDS.contains(&t) { tr(&format!("|Keys|{t}")) } else { t.to_string() }
}

/// `true` for what a button closes the list with, else a line of it.
#[cfg(feature = "mods")]
pub fn rows(c: &Controls, tr: &dyn Fn(&str) -> String) -> Vec<(Row, bool)> {
    let own = |t: &str| tr(&format!("|Keys|{t}"));
    let word = |t: &str| word(t, tr);
    let keys = |t: &String| t.split(" + ").map(word).collect::<Vec<_>>().join(" + ");
    let make = |label: String, kind: Kind| Row { label, status: String::new(), kind, enabled: true, sub: false, focus: false };
    let back = || (make(String::new(), Kind::Button(tr("|Menu|Back"))), true);
    let mut out = vec![(make(own("All keys"), Kind::Heading), false), (make(own("Round: gamepad. Set your own in the profile, under inputs."), Kind::Note), false), back()];
    for s in &SECTIONS {
        out.push((make(own(s.title), Kind::Heading), false));
        if !s.note.is_empty() {
            out.push((make(own(s.note), Kind::Note), false));
        }
        for r in s.rows {
            let mut on_keys: Vec<String> = r.shown(c).iter().map(keys).collect();
            let pad: Vec<String> = r.shown_pad(c).iter().map(keys).collect();
            if on_keys.is_empty() && pad.is_empty() {
                on_keys.push(own("None"));
            }
            out.push((make(own(r.label), Kind::Keys { keys: on_keys, pad }), false));
        }
    }
    out.push(back());
    out
}

#[cfg(all(test, feature = "mods"))]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn the_list_has_every_key_and_every_word_in_german() {
        let asked = RefCell::new(Vec::new());
        let tr = |m: &str| {
            asked.borrow_mut().push(m.to_string());
            m.to_string()
        };
        let mut c = Controls::default();
        let list = rows(&c, &tr);
        let lines = |l: &[(Row, bool)]| l.iter().filter(|(r, _)| matches!(r.kind, Kind::Keys { .. })).count();
        assert_eq!(lines(&list), SECTIONS.iter().map(|s| s.rows.len()).sum::<usize>());
        c.bindings.clear();
        let bare = rows(&c, &tr);
        assert_eq!(lines(&bare), lines(&list), "an action without a key is still listed");
        for w in WORDS {
            tr(&format!("|Keys|{w}"));
        }
        for m in asked.into_inner() {
            assert!(tmf_menu::screens::has_own_text("de", &m), "{m}");
        }
        // Every word on a key is translated or a name that is the same everywhere.
        let same = ["Esc", "Tab", "Start", "Back", "Guide", "Num", "Left", "Right"];
        for s in &SECTIONS {
            for k in s.rows.iter().flat_map(|r| r.shown(&Controls::default())) {
                for part in k.split(" + ") {
                    let first = part.split(' ').next().unwrap();
                    assert!(WORDS.contains(&part) || part.len() <= 3 || same.contains(&first), "{part}");
                }
            }
        }
    }
}
