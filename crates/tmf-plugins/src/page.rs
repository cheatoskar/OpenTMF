//! The client's own page of the plugin menu: a tab before the plugins, and the only one without any. The client
//! describes its rows, the C++ half draws them like the menu's other pages and hands the clicks back.

use crate::{HOST, cstring, ffi};
use std::sync::atomic::Ordering;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Heading,
    Switch(bool),
    /// A value between two arrows.
    Choice(String),
    /// The text on the button.
    Button(String),
    /// A line of text, the label.
    Note,
    /// A switch as a large tile with a picture ([`picture`], 0 while it loads), beside its neighbours.
    Tile { on: bool, picture: u64 },
    /// A switch as a flat tile with the icon of this plugin. A click beside the switch has step [`OPEN`].
    Package { on: bool, id: String },
    /// Keys or combinations side by side, then buttons of a gamepad; nothing to click.
    Keys { keys: Vec<String>, pad: Vec<String> },
}

pub const OPEN: i32 = 2;

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub label: String,
    /// A dim line under the label.
    pub status: String,
    pub kind: Kind,
    pub enabled: bool,
    /// A setting of the row above.
    pub sub: bool,
    /// The controller is on it.
    pub focus: bool,
}

fn ui() -> bool {
    HOST.get().is_some_and(|h| h.ui())
}

/// Main thread, between frames.
pub fn set(name: &str, rows: &[Row]) {
    if !ui() {
        return;
    }
    let mut keep = Vec::new();
    let mut c = |s: &str| {
        let s = cstring(s);
        let p = s.as_ptr();
        keep.push(s);
        p
    };
    let name = c(name);
    let rows: Vec<ffi::OtmfUiHostRow> = rows
        .iter()
        .map(|r| {
            let keys = match &r.kind {
                Kind::Keys { keys, pad } => keys.iter().cloned().chain(pad.iter().map(|b| format!("\t{b}"))).collect::<Vec<_>>().join("\n"),
                _ => String::new(),
            };
            let (kind, on, value, picture) = match &r.kind {
                Kind::Heading => (0, false, "", 0),
                Kind::Switch(on) => (1, *on, "", 0),
                Kind::Choice(v) => (2, false, v.as_str(), 0),
                Kind::Button(v) => (3, false, v.as_str(), 0),
                Kind::Note => (4, false, "", 0),
                Kind::Tile { on, picture } => (5, *on, "", *picture),
                Kind::Package { on, id } => (6, *on, id.as_str(), 0),
                Kind::Keys { .. } => (7, false, keys.as_str(), 0),
            };
            ffi::OtmfUiHostRow {
                label: c(&r.label),
                value: c(value),
                status: c(&r.status),
                kind,
                on: i32::from(on),
                enabled: i32::from(r.enabled),
                sub: i32::from(r.sub),
                focus: i32::from(r.focus),
                picture,
            }
        })
        .collect();
    // SAFETY: the C++ half copies the strings, which live until the end of this function.
    unsafe { ffi::otmf_ui_set_host_page(name, rows.as_ptr(), rows.len() as u32) };
}

/// The player's words for the menu's own ones ([`WORDS`]).
pub fn set_words<'a>(words: impl IntoIterator<Item = (&'a str, String)>) {
    if ui() {
        for (id, text) in words {
            // SAFETY: the C++ half copies the strings.
            unsafe { ffi::otmf_ui_set_text(cstring(id).as_ptr(), cstring(&text).as_ptr()) };
        }
    }
}

/// What horizon-ui-core shows itself around the pages (its `tr`).
pub const WORDS: [&str; 29] = [
    "General", "Hotkeys", "Log", "About", "Menu", "Layout", "On", "Off", "Failed", "Restart", "Restart needed", "Safe mode", "No mods this start.",
    "Game: online", "Game: offline", "Solo-only modules pause online.", "Insert", "Ins", " or Esc", " closes", "Ctrl + wheel: text size ", "Close", "Back", "Ctrl",
    "+ Wheel  \u{b7}  text size ", "Online", "Offline",
    "This mod is off.", " on",
];

/// A picture for the tiles (RGBA8, sRGB, straight alpha); 0 without a menu. It stays for good.
pub fn picture(width: u32, height: u32, rgba: Vec<u8>) -> u64 {
    let Some(h) = HOST.get().filter(|h| h.ui()) else { return 0 };
    let id = h.next_texture.fetch_add(1, Ordering::Relaxed);
    crate::lock(&h.textures).push(crate::TextureOp::Upload { id, width, height, rgba });
    id
}

/// Goes to the page of a plugin.
pub fn open_plugin(id: &str) {
    if ui() {
        // SAFETY: the C++ half copies the id.
        unsafe { ffi::otmf_ui_open_page(cstring(id).as_ptr(), std::ptr::null()) };
    }
}

/// The next click: the row and its direction (-1 for the left arrow, [`OPEN`], else 1).
pub fn take_click() -> Option<(usize, i32)> {
    let (mut row, mut step) = (0, 0);
    // SAFETY: writes the two values when it returns 1.
    (ui() && unsafe { ffi::otmf_ui_take_host_click(&mut row, &mut step) } == 1).then_some((row as usize, step))
}

/// The open menu showed this page in the last frame.
pub fn shown() -> bool {
    HOST.get().is_some_and(|h| h.ui() && h.flags.load(Ordering::Relaxed) & ffi::UI_HOST_PAGE != 0)
}

/// The menu shows this page, now or when it opens.
pub fn show() {
    open("host");
}

/// One of the menu's pages by its name (`otmf_ui_show_page`).
pub fn open(page: &str) {
    if ui() {
        // SAFETY: the C++ half copies the name.
        unsafe { ffi::otmf_ui_show_page(cstring(page).as_ptr()) };
    }
}
