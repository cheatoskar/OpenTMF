//! Console handling of the GUI-subsystem binaries: no console window on a double click, but output where a
//! console (or a redirect) is present.

/// Call first in `main`. The binaries are linked for the Windows GUI subsystem, so a double click opens no console
/// window. Handles the parent passed in (`> log 2>&1`, pipes of scripts) are used as they are; only a missing
/// stdout/stderr is connected to the parent's console, so a run from a terminal still prints there.
#[cfg(windows)]
pub fn attach_parent_console() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(id: u32) -> isize;
        fn SetStdHandle(id: u32, handle: isize) -> i32;
        fn AttachConsole(pid: u32) -> i32;
        fn CreateFileW(name: *const u16, access: u32, share: u32, security: *const u8, disposition: u32, flags: u32, template: isize) -> isize;
    }
    const STD_OUTPUT: u32 = -11i32 as u32;
    const STD_ERROR: u32 = -12i32 as u32;
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    const GENERIC_READ_WRITE: u32 = 0xC000_0000;
    const SHARE_READ_WRITE: u32 = 3;
    const OPEN_EXISTING: u32 = 3;
    let usable = |h: isize| h != 0 && h != -1;
    // SAFETY: plain Win32 calls on this process's own handles.
    unsafe {
        let missing: Vec<u32> = [STD_OUTPUT, STD_ERROR].into_iter().filter(|&id| !usable(GetStdHandle(id))).collect();
        if missing.is_empty() || AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            return;
        }
        let name: Vec<u16> = "CONOUT$\0".encode_utf16().collect();
        let con = CreateFileW(name.as_ptr(), GENERIC_READ_WRITE, SHARE_READ_WRITE, std::ptr::null(), OPEN_EXISTING, 0, 0);
        if usable(con) {
            for id in missing {
                SetStdHandle(id, con);
            }
        }
    }
}

#[cfg(not(windows))]
pub fn attach_parent_console() {}
