//! Request budget per host and lane (spec 6.9). The five TMX host names share one group; every other host has its
//! own. A lane allows `max_active` requests at once and one start every `gap`; `429`/`503` with `Retry-After`
//! pauses the lane for everybody.

use std::collections::HashMap;
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// TMX: one budget group for exactly these names (the TMX Browser's allow list).
pub const TMX_HOSTS: [&str; 5] =
    ["tmnf.exchange", "tmuf.exchange", "nations.tm-exchange.com", "sunrise.tm-exchange.com", "original.tm-exchange.com"];

pub const GITHUB_HOSTS: [&str; 3] = ["github.com", "release-assets.githubusercontent.com", "objects.githubusercontent.com"];

/// The project's own repository; its GitHub Pages host is trusted like the GitHub hosts.
pub const PROJECT_REPO: &str = "https://github.com/cheatoskar/OpenTMF";

/// `<owner>.github.io` of [`PROJECT_REPO`].
pub fn pages_host() -> String {
    let owner = PROJECT_REPO.trim_start_matches("https://github.com/").split('/').next().unwrap_or_default();
    format!("{owner}.github.io")
}

/// The TM Horizon hub: its signed index is the launcher's built-in plugin source, icons of its entries come from
/// `/files/` (docs/PLUGIN-API.md 11.2).
pub const HUB_HOST: &str = "hub.tm-horizon.com";

/// Longest pause a `Retry-After` can put on a lane.
pub const MAX_PAUSE: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lane {
    Api,
    /// Images and thumbnails (`OTMF_HTTP_LANE_MEDIA`).
    Media,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rule {
    pub max_active: u32,
    pub gap: Duration,
}

pub fn is_tmx(host: &str) -> bool {
    TMX_HOSTS.iter().any(|h| h.eq_ignore_ascii_case(host))
}

pub fn is_hub(host: &str) -> bool {
    HUB_HOST.eq_ignore_ascii_case(host)
}

pub fn is_github(host: &str) -> bool {
    GITHUB_HOSTS.iter().any(|h| h.eq_ignore_ascii_case(host)) || pages_host().eq_ignore_ascii_case(host)
}

/// The lane that really applies and its rule (GitHub hosts have no media lane).
pub fn rule(host: &str, lane: Lane) -> (Lane, Rule) {
    let ms = Duration::from_millis;
    if is_tmx(host) {
        match lane {
            // One start a second in all; three slots so that a request the server leaves hanging holds nobody else up
            // (a plugin gets one of them, tmf-plugins `net.rs`).
            Lane::Api => (Lane::Api, Rule { max_active: 3, gap: ms(1000) }),
            Lane::Media => (Lane::Media, Rule { max_active: 3, gap: ms(250) }),
        }
    } else if is_github(host) {
        (Lane::Api, Rule { max_active: 2, gap: ms(250) })
    } else if is_hub(host) {
        // The index is read once per launcher start or on "Refresh list"; icons are a few small files.
        match lane {
            Lane::Api => (Lane::Api, Rule { max_active: 1, gap: ms(5000) }),
            Lane::Media => (Lane::Media, Rule { max_active: 2, gap: ms(250) }),
        }
    } else {
        match lane {
            Lane::Api => (Lane::Api, Rule { max_active: 2, gap: ms(500) }),
            Lane::Media => (Lane::Media, Rule { max_active: 2, gap: ms(250) }),
        }
    }
}

fn group(host: &str) -> String {
    if is_tmx(host) { "tmx".into() } else { host.to_ascii_lowercase() }
}

#[derive(Default)]
struct LaneState {
    active: u32,
    last_start: Option<Instant>,
    paused_until: Option<Instant>,
}

type Key = (String, Lane);

pub struct Budget {
    lanes: Mutex<HashMap<Key, LaneState>>,
    cv: Condvar,
}

impl Default for Budget {
    fn default() -> Self {
        Budget { lanes: Mutex::new(HashMap::new()), cv: Condvar::new() }
    }
}

/// One started request; dropping it frees the slot.
pub struct Permit<'a> {
    budget: &'a Budget,
    key: Key,
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        let mut lanes = self.budget.lock();
        if let Some(s) = lanes.get_mut(&self.key) {
            s.active = s.active.saturating_sub(1);
        }
        drop(lanes);
        self.budget.cv.notify_all();
    }
}

impl Budget {
    /// The process-wide budget every caller shares.
    pub fn global() -> &'static Budget {
        static B: OnceLock<Budget> = OnceLock::new();
        B.get_or_init(Budget::default)
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<Key, LaneState>> {
        self.lanes.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Starts a request now if the lane allows it; otherwise the time to look again.
    pub fn try_acquire(&self, host: &str, lane: Lane, now: Instant) -> Result<Permit<'_>, Instant> {
        let (lane, rule) = rule(host, lane);
        let key = (group(host), lane);
        let mut lanes = self.lock();
        let s = lanes.entry(key.clone()).or_default();
        if let Some(t) = s.paused_until {
            if t > now {
                return Err(t);
            }
            s.paused_until = None;
        }
        if s.active >= rule.max_active {
            return Err(now + Duration::from_millis(25));
        }
        if let Some(t) = s.last_start {
            let ready = t + rule.gap;
            if ready > now {
                return Err(ready);
            }
        }
        s.active += 1;
        s.last_start = Some(now);
        drop(lanes);
        Ok(Permit { budget: self, key })
    }

    /// Waits for the lane; `None` when `stop` says so or `deadline` passes first. Also returns the time waited.
    pub fn acquire(&self, host: &str, lane: Lane, deadline: Option<Instant>, stop: &dyn Fn() -> bool) -> Option<(Permit<'_>, Duration)> {
        let t0 = Instant::now();
        loop {
            let now = Instant::now();
            match self.try_acquire(host, lane, now) {
                Ok(p) => return Some((p, now - t0)),
                Err(at) => {
                    if stop() || deadline.is_some_and(|d| d <= now) {
                        return None;
                    }
                    let mut until = at.min(now + Duration::from_millis(100));
                    if let Some(d) = deadline {
                        until = until.min(d);
                    }
                    let wait = until.saturating_duration_since(now).max(Duration::from_millis(1));
                    let g = self.lock();
                    let _ = self.cv.wait_timeout(g, wait);
                }
            }
        }
    }

    /// `Retry-After` from a 429/503: the lane of this host pauses for everybody (at most [`MAX_PAUSE`]).
    pub fn pause(&self, host: &str, lane: Lane, d: Duration) {
        let (lane, _) = rule(host, lane);
        let until = Instant::now() + d.min(MAX_PAUSE);
        let mut lanes = self.lock();
        let s = lanes.entry((group(host), lane)).or_default();
        s.paused_until = Some(s.paused_until.map_or(until, |t| t.max(until)));
    }

    /// Notifies waiters (a caller that queues outside the budget, e.g. after a cancel).
    pub fn notify(&self) {
        self.cv.notify_all();
    }
}

/// `Retry-After`: delay seconds or an HTTP date. Unparsable values count as 10 s.
pub fn retry_after(value: &str) -> Duration {
    let v = value.trim();
    if let Ok(s) = v.parse::<u64>() {
        return Duration::from_secs(s).min(MAX_PAUSE);
    }
    http_date_delay(v).unwrap_or(Duration::from_secs(10)).min(MAX_PAUSE)
}

/// `Sun, 06 Nov 1994 08:49:37 GMT` relative to now.
fn http_date_delay(v: &str) -> Option<Duration> {
    let parts: Vec<&str> = v.split_whitespace().collect();
    if parts.len() != 6 {
        return None;
    }
    let day: i64 = parts[1].parse().ok()?;
    let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"].iter().position(|m| *m == parts[2])? as i64 + 1;
    let year: i64 = parts[3].parse().ok()?;
    let hms: Vec<i64> = parts[4].split(':').filter_map(|x| x.parse().ok()).collect();
    if hms.len() != 3 {
        return None;
    }
    // Days from civil (Howard Hinnant).
    let (y, m) = if month <= 2 { (year - 1, month + 9) } else { (year, month - 3) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let at = days * 86400 + hms[0] * 3600 + hms[1] * 60 + hms[2];
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
    Some(Duration::from_secs((at - now).max(0) as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tmx_api_lane_one_start_a_second_past_a_hanging_request() {
        let b = Budget::default();
        let t = Instant::now();
        let s = Duration::from_secs;
        let hanging = b.try_acquire("tmnf.exchange", Lane::Api, t).unwrap();
        // Same group under another TMX name: the second counts for all of them.
        assert_eq!(b.try_acquire("tmuf.exchange", Lane::Api, t + Duration::from_millis(10)).err(), Some(t + s(1)));
        let second = b.try_acquire("nations.tm-exchange.com", Lane::Api, t + s(1)).unwrap();
        drop(second);
        assert_eq!(b.try_acquire("tmnf.exchange", Lane::Api, t + Duration::from_millis(1500)).err(), Some(t + s(2)));
        let c = b.try_acquire("tmnf.exchange", Lane::Api, t + s(2)).unwrap();
        let d = b.try_acquire("tmnf.exchange", Lane::Api, t + s(3)).unwrap();
        assert!(b.try_acquire("tmnf.exchange", Lane::Api, t + s(4)).is_err(), "fourth at once");
        drop((hanging, c, d));
    }

    #[test]
    fn tmx_media_lane_three_at_once_250_ms_apart() {
        let b = Budget::default();
        let t = Instant::now();
        let ms = Duration::from_millis;
        let a = b.try_acquire("tmnf.exchange", Lane::Media, t).unwrap();
        assert_eq!(b.try_acquire("tmuf.exchange", Lane::Media, t + ms(100)).err(), Some(t + ms(250)));
        let c = b.try_acquire("tmuf.exchange", Lane::Media, t + ms(250)).unwrap();
        let d = b.try_acquire("tmnf.exchange", Lane::Media, t + ms(500)).unwrap();
        assert!(b.try_acquire("tmnf.exchange", Lane::Media, t + ms(750)).is_err(), "fourth at once");
        // The API lane is independent of the media lane.
        assert!(b.try_acquire("tmnf.exchange", Lane::Api, t + ms(750)).is_ok());
        drop((a, c, d));
    }

    #[test]
    fn github_and_other_hosts() {
        let b = Budget::default();
        let t = Instant::now();
        let ms = Duration::from_millis;
        let _a = b.try_acquire("github.com", Lane::Media, t).unwrap();
        let _c = b.try_acquire("github.com", Lane::Api, t + ms(250)).unwrap();
        assert!(b.try_acquire("github.com", Lane::Api, t + ms(600)).is_err(), "two at once");
        // Another GitHub host has its own budget.
        assert!(b.try_acquire("release-assets.githubusercontent.com", Lane::Api, t).is_ok());
        let _o = b.try_acquire("plugins.example.org", Lane::Api, t).unwrap();
        assert_eq!(b.try_acquire("plugins.example.org", Lane::Api, t + ms(100)).err(), Some(t + ms(500)));
    }

    #[test]
    fn hub_index_one_at_a_time_five_seconds_apart() {
        let b = Budget::default();
        let t = Instant::now();
        let ms = Duration::from_millis;
        let p = b.try_acquire("Hub.TM-Horizon.com", Lane::Api, t).unwrap();
        assert!(b.try_acquire(HUB_HOST, Lane::Api, t + ms(10)).is_err(), "one at once");
        drop(p);
        assert_eq!(b.try_acquire(HUB_HOST, Lane::Api, t + ms(100)).err(), Some(t + ms(5000)));
        assert!(b.try_acquire(HUB_HOST, Lane::Api, t + ms(5000)).is_ok());
        let _i = b.try_acquire(HUB_HOST, Lane::Media, t).unwrap();
        assert!(b.try_acquire(HUB_HOST, Lane::Media, t + ms(250)).is_ok(), "icons on their own lane");
        assert!(!is_github(HUB_HOST) && !is_tmx(HUB_HOST));
    }

    #[test]
    fn retry_after_pauses_the_lane() {
        let b = Budget::default();
        b.pause("tmuf.exchange", Lane::Api, Duration::from_secs(5));
        let now = Instant::now();
        let at = b.try_acquire("tmnf.exchange", Lane::Api, now).err().unwrap();
        assert!(at >= now + Duration::from_secs(4));
        assert!(b.try_acquire("tmnf.exchange", Lane::Media, now).is_ok(), "only that lane");
        assert_eq!(retry_after("7"), Duration::from_secs(7));
        assert_eq!(retry_after("3600"), MAX_PAUSE);
        assert_eq!(retry_after("Sun, 06 Nov 1994 08:49:37 GMT"), Duration::ZERO);
        assert_eq!(retry_after("soon"), Duration::from_secs(10));
    }

    #[test]
    fn acquire_waits_and_stops() {
        let b = Budget::default();
        let (p, _) = b.acquire("plugins.example.org", Lane::Api, None, &|| false).unwrap();
        drop(p);
        let t = Instant::now();
        let (_p, waited) = b.acquire("plugins.example.org", Lane::Api, None, &|| false).unwrap();
        assert!(waited >= Duration::from_millis(450), "{waited:?}");
        assert!(t.elapsed() >= Duration::from_millis(450));
        assert!(b.acquire("plugins.example.org", Lane::Api, None, &|| true).is_none());
        let d = Instant::now() + Duration::from_millis(50);
        assert!(b.acquire("plugins.example.org", Lane::Api, Some(d), &|| false).is_none());
    }
}
