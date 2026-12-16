//! Small Windows tweaks for even frame and tick times; empty elsewhere.
//!
//! * Timer resolution: without `timeBeginPeriod(1)` a waiting thread wakes only in ~15.6 ms steps; the sim thread
//!   then ran 1 and 2 ticks alternately (measured 91-94 Hz instead of 100 Hz) and interpolation stuttered.
//! * Thread priority: the sim thread (100 Hz tick, sleeps almost all the time) runs time-critical and the render thread
//!   just above normal, so background processes (browser, builds, virus scanner) do not delay a tick or a frame.
//!   `TMF_PRIO=off` keeps both at normal priority for comparisons.

#[cfg(windows)]
mod imp {
    #[link(name = "winmm")]
    unsafe extern "system" {
        fn timeBeginPeriod(period_ms: u32) -> u32;
        fn timeEndPeriod(period_ms: u32) -> u32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> isize;
        fn SetThreadPriority(thread: isize, priority: i32) -> i32;
    }

    #[repr(C)]
    #[derive(Default)]
    struct SystemTime {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        millis: u16,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLocalTime(out: *mut SystemTime);
    }

    pub fn local_time() -> Option<[u32; 6]> {
        let mut t = SystemTime::default();
        // SAFETY: `t` is a valid, writable SYSTEMTIME with matching layout.
        unsafe { GetLocalTime(&mut t) };
        Some([t.year.into(), t.month.into(), t.day.into(), t.hour.into(), t.minute.into(), t.second.into()])
    }

    const THREAD_PRIORITY_ABOVE_NORMAL: i32 = 1;
    const THREAD_PRIORITY_TIME_CRITICAL: i32 = 15;

    pub fn begin_high_res_timer() -> bool {
        // SAFETY: plain Win32 calls without pointers; 1 ms is valid (TIMERR_NOERROR = 0).
        unsafe { timeBeginPeriod(1) == 0 }
    }

    pub fn end_high_res_timer() {
        // SAFETY: counterpart of `timeBeginPeriod(1)`.
        unsafe {
            timeEndPeriod(1);
        }
    }

    pub fn raise_current_thread_priority() -> bool {
        // SAFETY: `GetCurrentThread` returns a pseudo handle of the calling thread.
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL) != 0 }
    }

    pub fn time_critical_current_thread() -> bool {
        // SAFETY: as above.
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) != 0 }
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn begin_high_res_timer() -> bool {
        true
    }
    pub fn end_high_res_timer() {}
    pub fn raise_current_thread_priority() -> bool {
        true
    }
    pub fn time_critical_current_thread() -> bool {
        true
    }
    #[cfg(unix)]
    pub fn local_time() -> Option<[u32; 6]> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as libc::time_t;
        // SAFETY: `localtime_r` writes only into the zeroed `tm` we own; both pointers are valid.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        if unsafe { libc::localtime_r(&now, &mut tm) }.is_null() {
            return None;
        }
        let f = |v: libc::c_int| u32::try_from(v).ok();
        Some([f(tm.tm_year + 1900)?, f(tm.tm_mon + 1)?, f(tm.tm_mday)?, f(tm.tm_hour)?, f(tm.tm_min)?, f(tm.tm_sec)?])
    }
    #[cfg(not(unix))]
    pub fn local_time() -> Option<[u32; 6]> {
        None
    }
}

/// Local date and time (file names, menu clock); UTC where the platform offers no local time.
pub fn timestamp() -> [u32; 6] {
    imp::local_time().unwrap_or_else(|| {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        utc_from_unix(secs)
    })
}

/// Unix seconds -> (year, month, day, hour, minute, second), UTC (algorithm by H. Hinnant).
pub fn utc_from_unix(secs: u64) -> [u32; 6] {
    let days = (secs / 86_400) as i64;
    let rem = (secs % 86_400) as u32;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = (yoe + era * 400 + i64::from(m <= 2)) as u32;
    [y, m, d, rem / 3600, (rem % 3600) / 60, rem % 60]
}

pub struct HighResTimer(bool);

impl HighResTimer {
    pub fn begin() -> HighResTimer {
        HighResTimer(imp::begin_high_res_timer())
    }
}

impl Drop for HighResTimer {
    fn drop(&mut self) {
        if self.0 {
            imp::end_high_res_timer();
        }
    }
}

fn priority_tweaks_on() -> bool {
    std::env::var_os("TMF_PRIO").is_none_or(|v| v != "off")
}

pub fn raise_current_thread_priority() -> bool {
    priority_tweaks_on() && imp::raise_current_thread_priority()
}

/// For the sim thread: it wakes 100 times a second for a fraction of a millisecond and must not wait behind other work.
pub fn time_critical_current_thread() -> bool {
    priority_tweaks_on() && imp::time_critical_current_thread()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    use std::time::{Duration, Instant};

    #[test]
    fn unix_time_converts_to_calendar_date() {
        assert_eq!(utc_from_unix(0), [1970, 1, 1, 0, 0, 0]);
        assert_eq!(utc_from_unix(951_782_400), [2000, 2, 29, 0, 0, 0], "Schaltjahr");
        assert_eq!(utc_from_unix(1_796_508_345), [2026, 12, 5, 22, 5, 45]);
        let t = timestamp();
        assert!(t[0] >= 2024 && (1..=12).contains(&t[1]) && (1..=31).contains(&t[2]));
    }

    #[test]
    fn timer_guard_and_priority_do_not_panic() {
        let _t = HighResTimer::begin();
        let _ = raise_current_thread_priority();
    }

    // Windows only: the coarse 15.6 ms default tick exists there; shared CI VMs elsewhere just add scheduling noise.
    #[cfg(windows)]
    #[test]
    fn short_waits_are_accurate_with_high_res_timer() {
        let _t = HighResTimer::begin();
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let mut waits = Vec::new();
        for _ in 0..21 {
            let t0 = Instant::now();
            let _ = rx.recv_timeout(Duration::from_millis(3));
            waits.push(t0.elapsed());
        }
        drop(tx);
        waits.sort();
        // With 15.6 ms resolution this would be ~15 ms (median so one outlier does not matter).
        assert!(waits[10] < Duration::from_millis(8), "middle 3 ms wait {:?}", waits[10]);
    }
}
