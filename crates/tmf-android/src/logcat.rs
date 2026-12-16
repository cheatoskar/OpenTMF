//! stdout/stderr into logcat (tag `tmf`): an Android app has no console, and the client reports through `eprintln!`.

use std::ffi::CString;
use std::io::{BufRead, BufReader};
use std::os::fd::FromRawFd;

#[link(name = "log")]
unsafe extern "C" {
    fn __android_log_write(prio: i32, tag: *const std::ffi::c_char, text: *const std::ffi::c_char) -> i32;
}

const ANDROID_LOG_INFO: i32 = 4;

pub fn write(line: &str) {
    let tag = c"tmf";
    let text = CString::new(line.replace('\0', " ")).unwrap_or_default();
    // SAFETY: both pointers are valid NUL-terminated strings for the duration of the call.
    unsafe { __android_log_write(ANDROID_LOG_INFO, tag.as_ptr(), text.as_ptr()) };
}

pub fn redirect_stdio() {
    let mut fds = [0i32; 2];
    // SAFETY: plain POSIX calls on a fresh pipe; fds 1 and 2 are replaced by its write end, the read end is owned
    // by the File below and read on a thread of its own.
    unsafe {
        if libc::pipe(fds.as_mut_ptr()) != 0 {
            return;
        }
        libc::dup2(fds[1], 1);
        libc::dup2(fds[1], 2);
        libc::close(fds[1]);
        let read = std::fs::File::from_raw_fd(fds[0]);
        let _ = std::thread::Builder::new().name("logcat".into()).spawn(move || {
            for line in BufReader::new(read).lines().map_while(Result::ok) {
                write(&line);
            }
        });
    }
}
