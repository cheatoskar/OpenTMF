//! Replays of attempts are written beside the race.

use std::sync::Mutex;
use std::thread::JoinHandle;

/// Attempts that are being written.
static WRITING: Mutex<Vec<JoinHandle<()>>> = Mutex::new(Vec::new());

#[cfg(feature = "fv")]
pub fn in_background(write: impl FnOnce() + Send + 'static) {
    let mut all = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|h| !h.is_finished());
    all.push(std::thread::spawn(write));
}

/// Before the program ends.
pub fn finish_writing() {
    let all = std::mem::take(&mut *WRITING.lock().unwrap_or_else(|e| e.into_inner()));
    all.into_iter().for_each(|h| drop(h.join()));
}
