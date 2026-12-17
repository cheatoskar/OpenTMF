//! Screen kept on only while a race or replay runs (plain Rust, tested on the host).

#[path = "../src/screen.rs"]
mod screen;

use screen::{KeepOn, wanted};

#[test]
fn on_only_in_the_running_race_view() {
    assert!(wanted(true, false));
    assert!(!wanted(true, true));
    assert!(!wanted(false, false));
}

#[test]
fn android_is_told_only_on_changes() {
    let mut k = KeepOn::default();
    assert_eq!(k.change(false), Some(false));
    assert_eq!(k.change(false), None);
    assert_eq!(k.change(true), Some(true));
    assert_eq!(k.change(true), None);
    k.forget();
    assert_eq!(k.change(true), Some(true));
}
