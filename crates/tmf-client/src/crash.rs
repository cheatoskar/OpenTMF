//! What a crash leaves behind: `crash.log` in the data folder, on this computer only. Without it the game just ends
//! and nobody can say where. Names of modules without their folders, which may name the user.

use std::fmt::{self, Write as _};
use std::fs::File;
use std::io::Write as _;
use std::sync::OnceLock;
use std::time::SystemTime;

/// Opened at the start: a program that just broke may not be able to allocate any more.
static LOG: OnceLock<File> = OnceLock::new();
/// A longer file starts anew.
const LONGEST: u64 = 256 << 10;

/// Text on the stack; what does not fit is cut off.
struct Text {
    bytes: [u8; 4096],
    len: usize,
}

impl Text {
    fn new() -> Text {
        Text { bytes: [0; 4096], len: 0 }
    }

    fn keep(&self) {
        let text = &self.bytes[..self.len];
        let _ = std::io::stderr().write_all(text);
        if let Some(mut f) = LOG.get() {
            let _ = f.write_all(text);
        }
    }
}

impl fmt::Write for Text {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let n = s.len().min(self.bytes.len() - self.len);
        self.bytes[self.len..self.len + n].copy_from_slice(&s.as_bytes()[..n]);
        self.len += n;
        Ok(())
    }
}

fn head(out: &mut Text) {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let [y, mo, d, h, mi, s] = crate::platform::utc_from_unix(now);
    let _ = write!(out, "\n{y}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02} UTC, version {}\n", env!("CARGO_PKG_VERSION"));
}

pub fn install() {
    let Some(dir) = tmf_paths::data_dir() else { return };
    let path = dir.join("crash.log");
    let _ = std::fs::create_dir_all(&dir);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > LONGEST) {
        let _ = std::fs::remove_file(&path);
    }
    let Ok(file) = File::options().create(true).append(true).open(path) else { return };
    if LOG.set(file).is_err() {
        return;
    }
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        before(info);
        if let Some(mut f) = LOG.get() {
            let mut t = Text::new();
            head(&mut t);
            let _ = writeln!(t, "thread {}: {info}", std::thread::current().name().unwrap_or("?"));
            let _ = f.write_all(&t.bytes[..t.len]);
        }
    }));
    #[cfg(windows)]
    windows::install();
}

#[cfg(windows)]
mod windows {
    use std::ffi::c_void;
    use std::fmt::Write as _;
    use std::sync::atomic::{AtomicBool, Ordering};

    use windows_sys::Win32::System::Diagnostics::Debug::{EXCEPTION_POINTERS, RtlCaptureStackBackTrace, SetUnhandledExceptionFilter};
    use windows_sys::Win32::System::LibraryLoader::{GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW};

    use super::{Text, head};

    pub fn install() {
        // SAFETY: the filter lives as long as the program.
        unsafe { SetUnhandledExceptionFilter(Some(filter)) };
    }

    /// `tmf-client.exe+0x1234`: the offset fits the symbol file of that build.
    fn place(out: &mut Text, at: *const c_void) {
        let mut module = std::ptr::null_mut();
        let mut name = [0u16; 512];
        let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
        // SAFETY: with FROM_ADDRESS the name is any address; the buffer has the length given.
        let len = unsafe {
            if GetModuleHandleExW(flags, at.cast(), &mut module) == 0 {
                let _ = writeln!(out, "  {at:p}");
                return;
            }
            GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) as usize
        };
        let name = &name[..len.min(name.len())];
        let file = name.rsplit(|c| *c == u16::from(b'\\')).next().unwrap_or(name);
        let _ = write!(out, "  ");
        for c in char::decode_utf16(file.iter().copied()) {
            let _ = out.write_char(c.unwrap_or('?'));
        }
        let _ = writeln!(out, "+{:#x}", at as usize - module as usize);
    }

    unsafe extern "system" fn filter(info: *const EXCEPTION_POINTERS) -> i32 {
        const CONTINUE_SEARCH: i32 = 0;
        static ONCE: AtomicBool = AtomicBool::new(false);
        if ONCE.swap(true, Ordering::Relaxed) {
            return CONTINUE_SEARCH;
        }
        let mut t = Text::new();
        head(&mut t);
        // SAFETY: Windows hands over valid records.
        if let Some(r) = unsafe { info.as_ref().and_then(|i| i.ExceptionRecord.as_ref()) } {
            let _ = write!(t, "exception {:#010x}", r.ExceptionCode as u32);
            if r.NumberParameters >= 2 {
                let _ = write!(t, ", {} {:#x}", ["reading", "writing"].get(r.ExceptionInformation[0]).unwrap_or(&"running"), r.ExceptionInformation[1]);
            }
            let _ = writeln!(t, " at");
            place(&mut t, r.ExceptionAddress);
            let _ = writeln!(t, "stack");
        }
        let mut stack = [std::ptr::null_mut::<c_void>(); 48];
        // SAFETY: the buffer has the length given.
        let n = unsafe { RtlCaptureStackBackTrace(1, stack.len() as u32, stack.as_mut_ptr(), std::ptr::null_mut()) };
        for at in &stack[..usize::from(n)] {
            place(&mut t, *at);
        }
        t.keep();
        CONTINUE_SEARCH
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs in a program of its own, see below.
    #[test]
    #[ignore = "crashes on purpose"]
    fn break_down() {
        let Some(how) = std::env::var_os("TMF_CRASH_TEST") else { return };
        install();
        if how == "panic" {
            panic!("on purpose");
        }
        // SAFETY: none, that is the point.
        unsafe { std::ptr::write_volatile(std::hint::black_box(8 as *mut u32), 1) };
    }

    #[test]
    fn a_crash_says_where() {
        let dir = std::env::temp_dir().join(format!("tmf-crash-{}", std::process::id()));
        let run = |how: &str| {
            let _ = std::fs::remove_dir_all(&dir);
            let me = std::env::current_exe().unwrap();
            let out = std::process::Command::new(me).args(["crash::tests::break_down", "--exact", "--ignored"]).env("TMF_CRASH_TEST", how).env("TMF_DATA_DIR", &dir).output().unwrap();
            assert!(!out.status.success());
            std::fs::read_to_string(dir.join("crash.log")).unwrap()
        };
        let text = run("panic");
        assert!(text.contains("on purpose") && text.contains("crash.rs"), "{text}");
        if cfg!(windows) {
            let text = run("write");
            assert!(text.contains("exception 0xc0000005, writing 0x8 at") && text.contains(".exe+0x"), "{text}");
            assert!(text.lines().count() > 6 && !text.contains('\\'), "{text}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
