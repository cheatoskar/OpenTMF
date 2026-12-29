//! Who is logged in on the page, and how often a stranger may try.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tmf_mp::crypto::{self, Hash};
use tmf_mp::limit::{Bucket, Source};

const LIFE: Duration = Duration::from_secs(12 * 3600);
const MAX_SESSIONS: usize = 16;
/// Codes one address may try: at once, and per second in the long run. The page has a limit for all together as well;
/// this one is much lower, so that a stranger does not use that up for the owner.
const TRIES: (f64, f64) = (3.0, 1.0 / 60.0);
/// Of an IPv6 address: whoever has one usually has the whole network.
const NET_BITS: u32 = 48;
const MAX_ADDRESSES: usize = 1024;

fn secret() -> String {
    crypto::random::<32>().iter().map(|b| format!("{b:02x}")).collect()
}

struct Session {
    /// The cookie itself is kept nowhere.
    cookie: Hash,
    token: String,
    ends: Instant,
}

#[derive(Default)]
pub struct Sessions {
    open: Mutex<Vec<Session>>,
    tries: Mutex<HashMap<Source, Bucket>>,
}

/// What the browser gets after the login.
pub struct Opened {
    pub cookie: String,
    /// Against requests other pages make the browser send: it goes in a header no other page can set.
    pub token: String,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Sessions {
    pub fn open(&self, now: Instant) -> Opened {
        let new = Opened { cookie: secret(), token: secret() };
        let mut open = lock(&self.open);
        open.retain(|s| s.ends > now);
        if open.len() >= MAX_SESSIONS {
            open.remove(0);
        }
        open.push(Session { cookie: crypto::sha256(new.cookie.as_bytes()), token: new.token.clone(), ends: now + LIFE });
        new
    }

    /// The token that belongs to a cookie.
    pub fn token(&self, cookie: &str, now: Instant) -> Option<String> {
        let hash = crypto::sha256(cookie.as_bytes());
        lock(&self.open).iter().find(|s| s.ends > now && crypto::same(&s.cookie, &hash)).map(|s| s.token.clone())
    }

    pub fn close(&self, cookie: &str) {
        let hash = crypto::sha256(cookie.as_bytes());
        lock(&self.open).retain(|s| s.cookie != hash);
    }

    pub fn may_try(&self, from: SocketAddr, now_us: u64) -> bool {
        let source = Source::of(from).net(NET_BITS);
        let mut tries = lock(&self.tries);
        if tries.len() >= MAX_ADDRESSES && !tries.contains_key(&source) {
            return false;
        }
        tries.entry(source).or_insert_with(|| Bucket::full(TRIES.0, now_us)).take(TRIES.1, TRIES.0, now_us)
    }

    /// Now and then: forgets addresses that have all their tries again.
    pub fn tidy(&self, now_us: u64) {
        lock(&self.tries).retain(|_, b| {
            let mut later = *b;
            // Three tries in a row only work with a full bucket.
            !(0..TRIES.0 as u32).all(|_| later.take(TRIES.1, TRIES.0, now_us))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_ends_by_itself_or_by_logout() {
        let s = Sessions::default();
        let t = Instant::now();
        let a = s.open(t);
        assert_eq!((a.cookie.len(), a.cookie != a.token), (64, true));
        assert_eq!(s.token(&a.cookie, t), Some(a.token.clone()));
        assert_eq!((s.token(&a.token, t), s.token("", t)), (None, None));
        assert_eq!(s.token(&a.cookie, t + LIFE), None);
        s.close(&a.cookie);
        assert_eq!(s.token(&a.cookie, t), None);
    }

    #[test]
    fn only_so_many_at_once() {
        let s = Sessions::default();
        let t = Instant::now();
        let all: Vec<_> = (0..=MAX_SESSIONS).map(|_| s.open(t).cookie).collect();
        assert_eq!((s.token(&all[0], t), s.token(&all[1], t).is_some()), (None, true));
    }

    #[test]
    fn guessing_is_slow_for_each_address() {
        let s = Sessions::default();
        let [a, b]: [SocketAddr; 2] = ["1.1.1.1:5".parse().unwrap(), "2.2.2.2:5".parse().unwrap()];
        assert_eq!((0..50).filter(|_| s.may_try(a, 0)).count(), 3);
        let one = Sessions::default();
        let nets = (0..50u16).filter(|i| one.may_try((std::net::Ipv6Addr::new(0x2001, 0xdb8, 1, *i, 0, 0, 0, 1), 5).into(), 0));
        assert_eq!(nets.count(), 3, "one customer");
        assert!(s.may_try(b, 0) && !s.may_try(a, 30_000_000) && s.may_try(a, 95_000_000));
        s.tidy(95_000_000);
        assert_eq!(lock(&s.tries).len(), 1, "the second address has all its tries again");
    }
}
