//! What this program takes of the machine, for the management page.

use serde::Serialize;

/// Totals; the page asks twice and shows the difference.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Load {
    pub cpu_ms: u64,
    /// Processors the program may use.
    pub cores: usize,
    /// Memory in use now, in bytes; 0 = unknown.
    pub memory: u64,
}

pub fn now() -> Load {
    let (cpu_ms, memory) = of_this_program();
    Load { cpu_ms, cores: std::thread::available_parallelism().map_or(1, usize::from), memory }
}

#[cfg(unix)]
fn of_this_program() -> (u64, u64) {
    // SAFETY: the structure is plain numbers and is only written to.
    let used = unsafe {
        let mut u: libc::rusage = std::mem::zeroed();
        if libc::getrusage(libc::RUSAGE_SELF, &mut u) != 0 {
            return (0, 0);
        }
        u
    };
    let ms = |t: libc::timeval| t.tv_sec as u64 * 1000 + t.tv_usec as u64 / 1000;
    (ms(used.ru_utime) + ms(used.ru_stime), memory(&used))
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn memory(_: &libc::rusage) -> u64 {
    // SAFETY: asks for a constant of the system.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(0) as u64;
    let pages = std::fs::read_to_string("/proc/self/statm").ok().and_then(|t| t.split_whitespace().nth(1)?.parse::<u64>().ok());
    pages.unwrap_or(0) * page
}

/// The most it ever took.
#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
fn memory(used: &libc::rusage) -> u64 {
    let unit = if cfg!(target_vendor = "apple") { 1 } else { 1024 };
    used.ru_maxrss.max(0) as u64 * unit
}

#[cfg(windows)]
fn of_this_program() -> (u64, u64) {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    // SAFETY: the structures are plain numbers, only written to, and their size is passed along.
    unsafe {
        let me = GetCurrentProcess();
        let mut t: [FILETIME; 4] = std::mem::zeroed();
        let [made, ended, kernel, user] = &mut t;
        let cpu = GetProcessTimes(me, made, ended, kernel, user) != 0;
        let ms = |t: &FILETIME| (u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime)) / 10_000;
        let mut m: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let memory = K32GetProcessMemoryInfo(me, &mut m, size) != 0;
        (if cpu { ms(&t[2]) + ms(&t[3]) } else { 0 }, if memory { m.WorkingSetSize as u64 } else { 0 })
    }
}

#[cfg(not(any(unix, windows)))]
fn of_this_program() -> (u64, u64) {
    (0, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_grows_with_the_work() {
        let a = now();
        assert!(a.cores > 0 && a.memory > 100_000, "{a:?}");
        let start = std::time::Instant::now();
        let mut n = 0u64;
        while start.elapsed().as_millis() < 200 {
            n = std::hint::black_box(n.wrapping_mul(31) + 1);
        }
        assert!(now().cpu_ms > a.cpu_ms);
    }
}
