//! Limits against floods and password guessing. All tables have a fixed size.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};

#[derive(Clone, Copy, Debug)]
pub struct Bucket {
    tokens: f64,
    last_us: u64,
}

impl Bucket {
    pub fn full(burst: f64, now_us: u64) -> Bucket {
        Bucket { tokens: burst, last_us: now_us }
    }

    pub fn take(&mut self, per_s: f64, burst: f64, now_us: u64) -> bool {
        self.tokens = (self.tokens + now_us.saturating_sub(self.last_us) as f64 / 1e6 * per_s).min(burst);
        self.last_us = now_us;
        let ok = self.tokens >= 1.0;
        if ok {
            self.tokens -= 1.0;
        }
        ok
    }
}

/// An IPv4 address, or the /64 network of an IPv6 address (one household or machine has that many addresses).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Source([u8; 8]);

impl Source {
    pub fn of(a: SocketAddr) -> Source {
        let mut key = [0u8; 8];
        match a.ip().to_canonical() {
            IpAddr::V4(v4) => {
                key[2..4].fill(0xff);
                key[4..].copy_from_slice(&v4.octets());
            }
            IpAddr::V6(v6) => key.copy_from_slice(&v6.octets()[..8]),
        }
        Source(key)
    }
}

const TABLE: usize = 2048;
const PER_SOURCE: (f64, f64) = (5.0, 20.0);
const TOTAL: (f64, f64) = (300.0, 600.0);
const MAX_FAILS: u32 = 5;
const BLOCK_US: u64 = 60_000_000;

/// Guards the handshake, the only thing a stranger can reach.
#[derive(Debug)]
pub struct Gate {
    sources: HashMap<Source, Bucket>,
    total: Bucket,
    /// Wrong passwords and when the last one came.
    fails: HashMap<Source, (u32, u64)>,
}

impl Gate {
    pub fn new() -> Gate {
        Gate { sources: HashMap::new(), total: Bucket::full(TOTAL.1, 0), fails: HashMap::new() }
    }

    pub fn allow(&mut self, s: Source, now_us: u64) -> bool {
        if !self.sources.contains_key(&s) && self.sources.len() >= TABLE {
            // A bucket that has filled up again says nothing any more.
            let full_after = (PER_SOURCE.1 / PER_SOURCE.0 * 1e6) as u64;
            self.sources.retain(|_, b| now_us.saturating_sub(b.last_us) < full_after);
            if self.sources.len() >= TABLE {
                return self.total.take(TOTAL.0, TOTAL.1, now_us);
            }
        }
        let own = self.sources.entry(s).or_insert_with(|| Bucket::full(PER_SOURCE.1, now_us));
        own.take(PER_SOURCE.0, PER_SOURCE.1, now_us) && self.total.take(TOTAL.0, TOTAL.1, now_us)
    }

    pub fn blocked(&self, s: Source, now_us: u64) -> bool {
        self.fails.get(&s).is_some_and(|(n, at)| *n >= MAX_FAILS && now_us.saturating_sub(*at) < BLOCK_US)
    }

    pub fn wrong_password(&mut self, s: Source, now_us: u64) {
        self.fails.retain(|_, (_, at)| now_us.saturating_sub(*at) < BLOCK_US);
        if self.fails.len() < TABLE || self.fails.contains_key(&s) {
            let f = self.fails.entry(s).or_insert((0, now_us));
            *f = (f.0 + 1, now_us);
        }
    }
}

impl Default for Gate {
    fn default() -> Self {
        Gate::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(s: &str) -> Source {
        Source::of(s.parse().unwrap())
    }

    #[test]
    fn mapped_and_neighbouring_addresses_are_one_source() {
        assert_eq!(src("1.2.3.4:5"), src("[::ffff:1.2.3.4]:9"));
        assert_eq!(src("[2001:db8:1:2::1]:5"), src("[2001:db8:1:2:ffff::9]:6"));
        assert_ne!(src("[2001:db8:1:2::1]:5"), src("[2001:db8:1:3::1]:5"));
    }

    #[test]
    fn a_flood_from_one_source_leaves_the_others_room() {
        let mut g = Gate::new();
        let n = (0..1000).filter(|_| g.allow(src("1.1.1.1:1"), 1)).count();
        assert_eq!(n, 20);
        assert!(g.allow(src("2.2.2.2:1"), 1));
        assert!(g.allow(src("1.1.1.1:1"), 1_000_000));
    }

    #[test]
    fn tables_stay_bounded() {
        let mut g = Gate::new();
        for i in 0..20_000u32 {
            let a = SocketAddr::from((i.to_be_bytes(), 1));
            g.allow(Source::of(a), 5);
            g.wrong_password(Source::of(a), 5);
        }
        assert!(g.sources.len() <= TABLE && g.fails.len() <= TABLE);
    }

    #[test]
    fn five_wrong_passwords_block_for_a_minute() {
        let mut g = Gate::new();
        let s = src("1.1.1.1:1");
        for _ in 0..5 {
            assert!(!g.blocked(s, 10));
            g.wrong_password(s, 10);
        }
        assert!(g.blocked(s, 11) && !g.blocked(s, 11 + BLOCK_US));
    }
}
