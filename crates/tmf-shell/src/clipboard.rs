//! Reading text from the system clipboard, without a clipboard crate: Win32 on Windows, the usual command line
//! tools elsewhere (`pbpaste`, `wl-paste`, `xclip`, `xsel`). `None` when there is no text or no way to read it
//! (Android has no clipboard access in the background; links arrive as intents there). [`set_text`] writes text
//! (the plugin host's Dear ImGui copies through it).

/// Longest text taken from the clipboard (a link is far shorter; a pasted novel is not read).
const MAX_BYTES: usize = 64 << 10;

pub fn text() -> Option<String> {
    let t = read()?;
    let t = t.trim();
    (!t.is_empty() && t.len() <= MAX_BYTES).then(|| t.to_string())
}

#[cfg(windows)]
fn read() -> Option<String> {
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard};
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    // CF_UNICODETEXT (winuser.h); the constant lives in a feature of its own.
    const CF_UNICODETEXT: u32 = 13;
    // Another program may hold the clipboard for a moment.
    let opened = (0..10).any(|i| {
        // SAFETY: a null owner window is allowed; paired with CloseClipboard below.
        let ok = unsafe { OpenClipboard(std::ptr::null_mut()) } != 0;
        if !ok && i < 9 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        ok
    });
    if !opened {
        return None;
    }
    let mut out = None;
    // SAFETY: the clipboard is open; the handle belongs to the clipboard and is only read while it is locked; the
    // UTF-16 slice is bounded by the allocation size and copied before the lock is released.
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT) != 0 {
            let h = GetClipboardData(CF_UNICODETEXT);
            if !h.is_null() {
                let size = GlobalSize(h);
                let p = GlobalLock(h) as *const u16;
                if !p.is_null() {
                    let units = (size / 2).min(MAX_BYTES);
                    let all = std::slice::from_raw_parts(p, units);
                    let end = all.iter().position(|&c| c == 0).unwrap_or(units);
                    out = Some(String::from_utf16_lossy(&all[..end]));
                    GlobalUnlock(h);
                }
            }
        }
        CloseClipboard();
    }
    out
}

#[cfg(all(not(windows), not(target_os = "android")))]
fn read() -> Option<String> {
    use std::process::{Command, Stdio};
    let tools: &[(&str, &[&str])] = if cfg!(target_os = "macos") {
        &[("pbpaste", &[])]
    } else {
        &[("wl-paste", &["--no-newline"]), ("xclip", &["-selection", "clipboard", "-o"]), ("xsel", &["--clipboard", "--output"])]
    };
    tools.iter().find_map(|(tool, args)| {
        let out = Command::new(tool).args(*args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    })
}

#[cfg(target_os = "android")]
fn read() -> Option<String> {
    None
}

/// Puts text on the system clipboard; `false` when that is not possible.
pub fn set_text(text: &str) -> bool {
    write(text)
}

#[cfg(windows)]
fn write(text: &str) -> bool {
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    const CF_UNICODETEXT: u32 = 13;
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: the clipboard is opened and closed in pairs; the global block is filled while locked and owned by the
    // clipboard after a successful SetClipboardData (freed here only when that fails).
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return false;
        }
        EmptyClipboard();
        let h = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2);
        let mut ok = false;
        if !h.is_null() {
            let p = GlobalLock(h) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
                GlobalUnlock(h);
                ok = !SetClipboardData(CF_UNICODETEXT, h).is_null();
            }
            if !ok {
                GlobalFree(h);
            }
        }
        CloseClipboard();
        ok
    }
}

#[cfg(all(not(windows), not(target_os = "android")))]
fn write(text: &str) -> bool {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let tools: &[(&str, &[&str])] = if cfg!(target_os = "macos") {
        &[("pbcopy", &[])]
    } else {
        &[("wl-copy", &[]), ("xclip", &["-selection", "clipboard"]), ("xsel", &["--clipboard", "--input"])]
    };
    tools.iter().any(|(tool, args)| {
        let Ok(mut child) = Command::new(tool).args(*args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else {
            return false;
        };
        let wrote = child.stdin.take().is_some_and(|mut i| i.write_all(text.as_bytes()).is_ok());
        child.wait().is_ok_and(|s| s.success()) && wrote
    })
}

#[cfg(target_os = "android")]
fn write(_text: &str) -> bool {
    // TODO(plugins, Android): ClipboardManager over JNI (docs/PLUGIN-API.md 5.2).
    false
}
