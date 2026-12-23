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
}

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
            let (kind, on, value) = match &r.kind {
                Kind::Heading => (0, false, ""),
                Kind::Switch(on) => (1, *on, ""),
                Kind::Choice(v) => (2, false, v.as_str()),
                Kind::Button(v) => (3, false, v.as_str()),
                Kind::Note => (4, false, ""),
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
            }
        })
        .collect();
    // SAFETY: the C++ half copies the strings, which live until the end of this function.
    unsafe { ffi::otmf_ui_set_host_page(name, rows.as_ptr(), rows.len() as u32) };
}

/// The next click: the row and its direction (-1 for the left arrow, else 1).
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
    if ui() {
        // SAFETY: plain setter.
        unsafe { ffi::otmf_ui_show_host_page() };
    }
}
