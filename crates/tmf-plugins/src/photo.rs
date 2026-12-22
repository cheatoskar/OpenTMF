//! TMVS photo mode for a plugin's panel (`photo_get_state`, `photo_set`; docs/PLUGIN-API.md 8.6a): the client publishes
//! the mode's state each frame and carries out what plugins asked for.

use crate::abi::*;
use crate::{cstring, lock, Plugin, HOST};
use std::sync::Mutex;
use tmf_shaderpack::Look;

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Zoom(f32),
    Aperture(f32),
    ClearFocus,
    Split(bool),
    SplitAt(f32),
    SplitSwap(bool),
    SplitLook(Option<OtherLook>),
}

/// A look for the compare split's other side.
#[derive(Clone, Debug, PartialEq)]
pub struct OtherLook {
    pub name: String,
    /// The player's own, handed over as text; `None`: the pack's look `name`.
    pub text: Option<Look>,
}

const OFF: OtmfPhotoState = OtmfPhotoState {
    size: 0,
    flags: 0,
    zoom: 1.0,
    aperture: 0.5,
    split_at: 0.5,
    view_x: 0.0,
    view_y: 0.0,
    view_w: 1.0,
    view_h: 1.0,
    tile: 0,
    tiles: 0,
    split_look: [0; 64],
};
static STATE: Mutex<OtmfPhotoState> = Mutex::new(OFF);
static COMMANDS: Mutex<Vec<Command>> = Mutex::new(Vec::new());

impl Default for OtmfPhotoState {
    fn default() -> Self {
        OFF
    }
}

/// `split_look`: at most 63 bytes, cut at a character.
pub fn look_name(name: &str) -> [u8; 64] {
    let mut n = name.len().min(63);
    while !name.is_char_boundary(n) {
        n -= 1;
    }
    let mut out = [0; 64];
    out[..n].copy_from_slice(&name.as_bytes()[..n]);
    out
}

pub fn publish(state: OtmfPhotoState) {
    *lock(&STATE) = state;
}

/// The mode's line at the top left of the window, drawn over everything and in no photo; "" none. Main thread.
pub fn set_status(text: &str) {
    static SHOWN: Mutex<String> = Mutex::new(String::new());
    let mut shown = lock(&SHOWN);
    if *shown == text || !HOST.get().is_some_and(|h| h.ui()) {
        return;
    }
    *shown = text.to_string();
    // SAFETY: copied by the callee; main thread as every UI call.
    unsafe { crate::ffi::otmf_ui_set_photo_status(cstring(text).as_ptr()) };
}

/// The host's widgets, windows, bar and toasts leave the screen while the mode is on. Main thread.
pub fn set_mode(on: bool) {
    static SHOWN: Mutex<bool> = Mutex::new(false);
    let mut shown = lock(&SHOWN);
    if *shown == on || !HOST.get().is_some_and(|h| h.ui()) {
        return;
    }
    *shown = on;
    // SAFETY: sets one flag; main thread as every UI call.
    unsafe { crate::ffi::otmf_ui_set_photo_mode(i32::from(on)) };
}

pub fn take_commands() -> Vec<Command> {
    std::mem::take(&mut *lock(&COMMANDS))
}

pub(crate) fn state() -> OtmfPhotoState {
    *lock(&STATE)
}

pub(crate) fn set(p: &Plugin, what: u32, value: f32, text: Option<&str>) -> Result<(), OtmfResult> {
    let mut st = lock(&STATE);
    if !value.is_finite() {
        return Err(ERR_INVALID_ARG);
    }
    let on = value != 0.0;
    let flag = |flags: u32, f: u32| if on { flags | f } else { flags & !f };
    let need = |f: u32| if st.flags & f == 0 { Err(ERR_WRONG_STATE) } else { Ok(()) };
    let busy = st.flags & OTMF_PHOTO_BUSY != 0;
    let mut new = *st;
    let cmd = match what {
        OTMF_PHOTO_SET_ZOOM => {
            need(OTMF_PHOTO_ACTIVE)?;
            new.zoom = value.clamp(1.0, 8.0);
            Command::Zoom(new.zoom)
        }
        OTMF_PHOTO_SET_APERTURE => {
            new.aperture = value.clamp(0.0, 1.0);
            Command::Aperture(new.aperture)
        }
        OTMF_PHOTO_SET_CLEAR_FOCUS => {
            need(OTMF_PHOTO_ACTIVE)?;
            new.flags &= !OTMF_PHOTO_FOCUS_SET;
            Command::ClearFocus
        }
        OTMF_PHOTO_SET_SPLIT => {
            if on {
                need(OTMF_PHOTO_ACTIVE | OTMF_PHOTO_AVAILABLE)?;
            }
            new.flags = flag(new.flags, OTMF_PHOTO_SPLIT);
            Command::Split(on)
        }
        OTMF_PHOTO_SET_SPLIT_AT => {
            new.split_at = value.clamp(0.0, 1.0);
            Command::SplitAt(new.split_at)
        }
        OTMF_PHOTO_SET_SPLIT_SWAP => {
            new.flags = flag(new.flags, OTMF_PHOTO_SWAP);
            Command::SplitSwap(on)
        }
        OTMF_PHOTO_SET_SPLIT_LOOK => {
            let look = text.filter(|t| !t.is_empty()).map(|t| crate::shader::other_look(p, t)).transpose()?;
            new.split_look = look_name(look.as_ref().map_or("", |l| &l.name));
            Command::SplitLook(look)
        }
        _ => return Err(ERR_INVALID_ARG),
    };
    if busy {
        return Err(ERR_BUSY);
    }
    *st = new;
    lock(&COMMANDS).push(cmd);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_names_are_cut_at_a_character() {
        let name = "é".repeat(40);
        let out = look_name(&name);
        assert_eq!(std::str::from_utf8(&out[..62]).unwrap(), "é".repeat(31));
        assert_eq!(out[62..], [0, 0]);
    }
}
