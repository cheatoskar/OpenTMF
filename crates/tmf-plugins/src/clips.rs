//! Instant replay for a plugin (`clips_get_state`, `clips_save`; docs/PLUGIN-API.md 8.6b): the client publishes the
//! recorder's state, takes the saves plugins asked for and answers each one.

use crate::abi::*;
use crate::{crashed, cstring, ffi, lock, on_main, Plugin};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;

/// The plugin settings the recorder reads (`Clips.Enabled` ...).
pub const PREFIX: &str = "Clips.";
/// How far ahead of the clock a save may end.
const AHEAD_MAX_S: f64 = 60.0;

#[derive(Clone, Debug, PartialEq)]
pub struct SaveRequest {
    pub id: u64,
    pub from_s: f64,
    pub to_s: f64,
    /// As the plugin gave it: not yet a safe file name.
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub path: PathBuf,
    pub seconds: f32,
    pub bytes: u64,
}

struct Open {
    id: u64,
    plugin: &'static Plugin,
    cb: Option<OtmfClipSavedCallback>,
    user: usize,
}

const OFF: OtmfClipsState = OtmfClipsState {
    size: 0,
    status: OTMF_CLIPS_OFF,
    width: 0,
    height: 0,
    now_s: 0.0,
    oldest_s: -1.0,
    buffer_seconds: 0,
    buffer_max: 0,
    buffer_bytes: 0,
    full_bytes: 0,
    saves: 0,
    sounds: 0,
    encoder: [0; 64],
    message: [0; 256],
    folder: [0; 512],
};
static STATE: Mutex<OtmfClipsState> = Mutex::new(OFF);
/// `now_s` as bits: written every frame, also while off.
static NOW: AtomicU64 = AtomicU64::new(0);
/// `None`: this build cannot record.
static FOLDER: Mutex<Option<PathBuf>> = Mutex::new(None);
static OPEN: Mutex<Vec<Open>> = Mutex::new(Vec::new());
static REQUESTS: Mutex<Vec<SaveRequest>> = Mutex::new(Vec::new());
static WAITING: AtomicU32 = AtomicU32::new(0);
static NEXT: AtomicU64 = AtomicU64::new(1);

impl Default for OtmfClipsState {
    fn default() -> Self {
        OFF
    }
}

/// A `char[N]` of the state: cut at a character, always with a NUL.
pub fn text<const N: usize>(s: &str) -> [u8; N] {
    let mut n = s.len().min(N - 1);
    while !s.is_char_boundary(n) {
        n -= 1;
    }
    let mut out = [0; N];
    out[..n].copy_from_slice(&s.as_bytes()[..n]);
    out
}

/// This build can record; the clips go to `folder`. Before [`crate::start`].
pub fn set_supported(folder: &Path) {
    *lock(&FOLDER) = Some(folder.to_path_buf());
}

/// The recorder's state; `now_s`, `saves` and `folder` are filled in here.
pub fn publish(state: OtmfClipsState) {
    *lock(&STATE) = state;
}

/// The time stamp a picture of the coming frame gets. Before [`crate::frame`].
pub fn set_now(seconds: f64) {
    NOW.store(seconds.to_bits(), Ordering::Release);
}

fn now() -> f64 {
    f64::from_bits(NOW.load(Ordering::Acquire))
}

pub(crate) fn state(p: &'static Plugin) -> Result<OtmfClipsState, OtmfResult> {
    let folder = lock(&FOLDER).clone().ok_or(ERR_NOT_SUPPORTED)?;
    let mut s = *lock(&STATE);
    s.now_s = now();
    s.saves = lock(&OPEN).iter().filter(|o| o.plugin.tag == p.tag).count() as u32;
    // Not at start: without a clips page nothing makes an empty folder.
    if !folder.is_dir() {
        let _ = std::fs::create_dir_all(&folder);
    }
    s.folder = text(&folder.to_string_lossy().replace('\\', "/"));
    Ok(s)
}

pub(crate) fn save(p: &'static Plugin, from_s: f64, to_s: f64, name: Option<&str>, cb: Option<OtmfClipSavedCallback>, user: *mut c_void) -> Result<(), OtmfResult> {
    if lock(&FOLDER).is_none() {
        return Err(ERR_NOT_SUPPORTED);
    }
    let name = name.map(str::trim).filter(|n| !n.is_empty()).ok_or(ERR_INVALID_ARG)?;
    if !from_s.is_finite() || !to_s.is_finite() || to_s <= from_s || to_s > now() + AHEAD_MAX_S {
        return Err(ERR_INVALID_ARG);
    }
    {
        let s = lock(&STATE);
        let oldest = if s.oldest_s >= 0.0 { s.oldest_s } else { now() };
        if !matches!(s.status, OTMF_CLIPS_RUNNING | OTMF_CLIPS_PAUSED) || to_s <= oldest {
            return Err(ERR_WRONG_STATE);
        }
    }
    let mut open = lock(&OPEN);
    if open.iter().filter(|o| o.plugin.tag == p.tag).count() >= OTMF_CLIPS_SAVES_MAX {
        return Err(ERR_BUSY);
    }
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    open.push(Open { id, plugin: p, cb, user: user as usize });
    lock(&REQUESTS).push(SaveRequest { id, from_s, to_s, name: name.to_string() });
    WAITING.fetch_add(1, Ordering::Release);
    Ok(())
}

/// The saves asked for since the last call; each needs one [`finish_save`].
pub fn take_saves() -> Vec<SaveRequest> {
    if WAITING.load(Ordering::Acquire) == 0 {
        return Vec::new();
    }
    let mut requests = lock(&REQUESTS);
    WAITING.store(0, Ordering::Release);
    std::mem::take(&mut *requests)
}

/// Tells the plugin its clip is complete, or why there is none. Main thread, outside any plugin call.
pub fn finish_save(id: u64, clip: Result<Saved, (OtmfResult, String)>) {
    debug_assert!(on_main());
    let o = {
        let mut open = lock(&OPEN);
        let Some(i) = open.iter().position(|o| o.id == id) else { return };
        open.remove(i)
    };
    let Some(cb) = o.cb.filter(|_| o.plugin.is_running()) else { return };
    let (result, path, message, seconds, bytes) = match clip {
        Ok(c) => (OK, c.path.to_string_lossy().replace('\\', "/"), String::new(), c.seconds, c.bytes),
        Err((e, why)) => (e, String::new(), why, 0.0, 0),
    };
    let (path, message) = (cstring(&path), cstring(&message));
    let size = std::mem::size_of::<OtmfClipSaved>() as u32;
    let clip = OtmfClipSaved { size, result, path: path.as_ptr(), message: message.as_ptr(), seconds, reserved: 0, bytes };
    // SAFETY: guarded call; `clip` and its texts live across it.
    if unsafe { ffi::otmf_call_clip_saved(o.plugin.id_c.as_ptr(), cb, o.user as *mut c_void, &clip) } == 0 {
        crashed(o.plugin, "a clips_save callback");
    }
}

/// The plugin went off: its saves are still written, its callbacks are not called.
pub(crate) fn cancel_plugin(tag: u64) {
    lock(&OPEN).retain(|o| o.plugin.tag != tag);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_cut_at_a_character() {
        let t: [u8; 6] = text("a\u{e4}\u{f6}\u{fc}");
        assert_eq!(&t, b"a\xc3\xa4\xc3\xb6\0");
        assert_eq!(text::<4>(""), [0; 4]);
    }
}
