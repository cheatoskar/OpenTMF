//! Ctrl+C, `kill` and closing the console end the server in an orderly way.

use std::sync::atomic::{AtomicBool, Ordering};

pub static STOP: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
pub fn listen() {
    extern "C" fn stop(_: libc::c_int) {
        STOP.store(true, Ordering::Relaxed);
    }
    let handler = stop as extern "C" fn(libc::c_int);
    for signal in [libc::SIGINT, libc::SIGTERM] {
        // SAFETY: the handler only stores to an atomic, which is allowed in a signal handler.
        unsafe { libc::signal(signal, handler as libc::sighandler_t) };
    }
}

#[cfg(windows)]
pub fn listen() {
    use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, SetConsoleCtrlHandler};
    unsafe extern "system" fn stop(event: u32) -> windows_sys::core::BOOL {
        STOP.store(true, Ordering::Relaxed);
        if event != CTRL_C_EVENT && event != CTRL_BREAK_EVENT {
            // Closing the console ends the process as soon as this returns: time for the goodbyes.
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        1
    }
    // SAFETY: the handler lives as long as the program and touches only an atomic.
    unsafe { SetConsoleCtrlHandler(Some(stop), 1) };
}

#[cfg(not(any(unix, windows)))]
pub fn listen() {}
