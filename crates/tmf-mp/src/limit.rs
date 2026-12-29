//! Limits against floods and password guessing. All tables have a fixed size.

use crate::secure::Id;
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

    /// The network an IPv6 address is in, by its first `bits` (at most 64): one customer often has a whole /56 or /48.
    /// An IPv4 address stands for itself.
    pub fn net(self, bits: u32) -> Source {
        if self.is_v4() {
            return self;
        }
        let keep = u64::MAX.checked_shl(64u32.saturating_sub(bits)).unwrap_or(0);
        Source((u64::from_be_bytes(self.0) & keep).to_be_bytes())
    }

    fn is_v4(self) -> bool {
        self.0[..4] == [0, 0, 0xff, 0xff]
    }
}

const TABLE: usize = 2048;
const PER_SOURCE: (f64, f64) = (5.0, 20.0);
/// Of all /64 in one IPv6 network of [`NET_BITS`], otherwise one customer uses up [`TOTAL`].
const PER_NET: (f64, f64) = (20.0, 60.0);
/// The largest network one customer usually gets.
pub const NET_BITS: u32 = 48;
const TOTAL: (f64, f64) = (300.0, 600.0);
/// First packets, whose senders may be made up: the answer costs a checksum and nothing is kept, so many are fine.
const FIRST: (f64, f64) = (20_000.0, 20_000.0);
const MAX_FAILS: u32 = 5;
const BLOCK_US: u64 = 60_000_000;

/// Guards the handshake, the only thing a stranger can reach.
#[derive(Debug)]
pub struct Gate {
    first: Bucket,
    sources: HashMap<Source, Bucket>,
    nets: HashMap<Source, Bucket>,
    total: Bucket,
    /// Wrong passwords and when the last one came.
    fails: HashMap<Source, (u32, u64)>,
}

impl Gate {
    pub fn new() -> Gate {
        Gate { first: Bucket::full(FIRST.1, 0), sources: HashMap::new(), nets: HashMap::new(), total: Bucket::full(TOTAL.1, 0), fails: HashMap::new() }
    }

    /// For what a sender without a proven address may ask. Not counted by address: it could be somebody else's.
    pub fn first(&mut self, now_us: u64) -> bool {
        self.first.take(FIRST.0, FIRST.1, now_us)
    }

    /// For what costs more. Only for senders whose address is proven, otherwise strangers use up the room of the others.
    pub fn allow(&mut self, s: Source, now_us: u64) -> bool {
        // The network first, so that one of them does not fill the table of the sources.
        (s.is_v4() || has_room(&mut self.nets, s.net(NET_BITS), PER_NET, now_us)) && has_room(&mut self.sources, s, PER_SOURCE, now_us) && self.total.take(TOTAL.0, TOTAL.1, now_us)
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

/// Takes from the bucket of `key`; with a full table only the limit for all together is left.
fn has_room(table: &mut HashMap<Source, Bucket>, key: Source, (per_s, burst): (f64, f64), now_us: u64) -> bool {
    if !table.contains_key(&key) && table.len() >= TABLE {
        // A bucket that has filled up again says nothing any more.
        let full_after = (burst / per_s * 1e6) as u64;
        table.retain(|_, b| now_us.saturating_sub(b.last_us) < full_after);
        if table.len() >= TABLE {
            return true;
        }
    }
    table.entry(key).or_insert_with(|| Bucket::full(burst, now_us)).take(per_s, burst, now_us)
}

/// New players from one household: enough for all of them at once, and for a program that is started again a few times.
const JOINS: (f64, f64) = (10.0 / 60.0, 10.0);

/// How often somebody new may take a seat, by where they come from. Whoever only comes back to their seat is not counted.
#[derive(Debug, Default)]
pub struct Joins(HashMap<Source, Bucket>);

impl Joins {
    pub fn allow(&mut self, s: Source, now_us: u64) -> bool {
        has_room(&mut self.0, s, JOINS, now_us)
    }
}

const QUIET_US: u64 = 60_000_000;
/// Sources with a line of their own at the same time; those above it are counted together.
const MAX_LOUD: usize = 10;

/// For lines of the log anybody can cause as often as they like: of every source the first one is said, and what comes in
/// the minute after it is only counted. So there are at most [`MAX_LOUD`] + 1 lines a minute, whoever writes from wherever.
#[derive(Debug)]
pub struct Quiet<T> {
    /// End of the minute, how many since the line, and what it was about.
    loud: HashMap<Source, (u64, u32, T)>,
    others: (u64, u32),
}

impl<T> Default for Quiet<T> {
    fn default() -> Self {
        Quiet { loud: HashMap::new(), others: (0, 0) }
    }
}

impl<T: Clone> Quiet<T> {
    /// `false`: only counted.
    pub fn says(&mut self, s: Source, now_us: u64, about: &T) -> bool {
        if let Some((_, n, last)) = self.loud.get_mut(&s) {
            (*n, *last) = (n.saturating_add(1), about.clone());
            return false;
        }
        if self.loud.len() < MAX_LOUD {
            self.loud.insert(s, (now_us + QUIET_US, 0, about.clone()));
            return true;
        }
        if self.others.1 == 0 {
            self.others.0 = now_us + QUIET_US;
        }
        self.others.1 = self.others.1.saturating_add(1);
        false
    }

    /// What was counted in the minutes that are over, with the last one of its source; `None`: of many sources.
    pub fn counted(&mut self, now_us: u64) -> Vec<(Option<T>, u32)> {
        let mut all = Vec::new();
        self.loud.retain(|_, (until, n, last)| {
            if now_us < *until {
                return true;
            }
            // The line about them is one too, so the next minute begins.
            *until = now_us + QUIET_US;
            let more = std::mem::take(n);
            if more > 0 {
                all.push((Some(last.clone()), more));
            }
            more > 0
        });
        if self.others.1 > 0 && now_us >= self.others.0 {
            all.push((None, std::mem::take(&mut self.others.1)));
        }
        all
    }
}

/// An hour, so that whoever gets the address of a banned player later is not kept out.
const BAR_US: u64 = 3_600_000_000;
const MAX_BARRED: usize = 256;

/// Where banned players came from. A new key is made in a moment, so keys the server has never seen do not get in from
/// there for a while; whoever else lives there and has played here before does.
#[derive(Debug, Default)]
pub struct Barred(Vec<(Source, Id, u64)>);

impl Barred {
    pub fn add(&mut self, s: Source, who: Id, now_us: u64) {
        self.0.retain(|(at, _, ends)| *at != s && *ends > now_us);
        if self.0.len() >= MAX_BARRED {
            self.0.remove(0);
        }
        self.0.push((s, who, now_us + BAR_US));
    }

    pub fn lift(&mut self, who: &Id) {
        self.0.retain(|(_, id, _)| id != who);
    }

    pub fn has(&self, s: Source, now_us: u64) -> bool {
        self.0.iter().any(|(at, _, ends)| *at == s && *ends > now_us)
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
    fn networks_are_cut_from_ipv6_only() {
        let [a, b] = ["[2001:db8:1:12ff::1]:5", "[2001:db8:1:1201::9]:6"].map(src);
        assert!(a.net(64) == a && a.net(56) == b.net(56) && a.net(56) != src("[2001:db8:1:1300::]:1").net(56));
        assert_eq!(a.net(48), src("[2001:db8:1::]:1"));
        assert_eq!(src("1.2.3.4:5").net(48), src("1.2.3.4:5"));
        assert_ne!(src("1.2.3.4:5").net(48), src("1.2.3.5:5").net(48));
    }

    #[test]
    fn first_packets_have_room_of_their_own() {
        let mut g = Gate::new();
        assert_eq!((0..30_000).filter(|_| g.first(1)).count(), FIRST.1 as usize);
        assert!(g.allow(src("1.1.1.1:1"), 1) && g.first(1_000));
        (0..2000u32).for_each(|i| drop(g.allow(Source::of(SocketAddr::from((i.to_be_bytes(), 1))), 1_000)));
        assert!(!g.allow(src("2.2.2.2:1"), 1_000) && g.first(1_000));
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
        (0..20_000u32).for_each(|i| drop(g.allow(src(&format!("[2001:{:x}:{:x}::1]:1", i >> 16, i & 0xffff)), 5)));
        assert!(g.nets.len() <= TABLE && g.sources.len() <= TABLE);
    }

    #[test]
    fn one_ipv6_network_leaves_the_others_room() {
        let mut g = Gate::new();
        let n = (0..5000u32).filter(|i| g.allow(src(&format!("[2001:db8:1:{:x}::1]:1", i % 1000)), 1)).count();
        assert_eq!((n, g.sources.len()), (PER_NET.1 as usize, PER_NET.1 as usize));
        assert!(g.allow(src("[2001:db8:2::1]:1"), 1) && g.allow(src("2.2.2.2:1"), 1));
    }

    #[test]
    fn a_bar_ends_and_there_are_only_so_many() {
        let (mut b, one) = (Barred::default(), src("1.1.1.1:1"));
        b.add(one, Id([1; 32]), 5);
        assert!(b.has(one, BAR_US) && !b.has(one, BAR_US + 5) && !b.has(src("2.2.2.2:1"), 5));
        b.lift(&Id([1; 32]));
        assert!(!b.has(one, 5));
        (0..1000u32).for_each(|i| b.add(Source::of(SocketAddr::from((i.to_be_bytes(), 1))), Id([2; 32]), 5));
        assert!(b.0.len() == MAX_BARRED && b.has(src("0.0.3.231:1"), 5));
    }

    #[test]
    fn a_household_joins_at_once_but_not_all_the_time() {
        let (mut j, one) = (Joins::default(), src("1.1.1.1:1"));
        assert_eq!((0..100).filter(|_| j.allow(one, 5)).count(), 10);
        assert!(j.allow(src("2.2.2.2:1"), 5));
        assert!((99..=100).contains(&(1..=600u64).filter(|s| j.allow(one, s * 1_000_000)).count()));
        (0..20_000u32).for_each(|i| drop(j.allow(Source::of(SocketAddr::from((i.to_be_bytes(), 1))), 5)));
        assert!(j.0.len() <= TABLE);
    }

    #[test]
    fn one_source_has_one_line_a_minute() {
        let (mut q, one) = (Quiet::default(), src("1.1.1.1:1"));
        let mut lines = Vec::new();
        for ms in 0..200_000u64 {
            if ms < 150_000 && q.says(one, ms * 1000, &ms) {
                lines.push((ms, 0));
            }
            lines.extend(q.counted(ms * 1000).into_iter().map(|(_, n)| (ms, n)));
        }
        assert_eq!(lines, [(0, 0), (60_000, 60_000), (120_000, 60_000), (180_000, 29_999)]);
        assert!(q.counted(240_000_000).is_empty() && q.loud.is_empty() && q.says(one, 240_000_001, &0));
    }

    #[test]
    fn many_sources_have_few_lines_and_no_big_table() {
        let mut q = Quiet::default();
        let (mut lines, mut counted) = (0, 0);
        for i in 0..600_000u32 {
            let now = u64::from(i) * 1000;
            lines += usize::from(q.says(Source::of(SocketAddr::from((i.to_be_bytes(), 1))), now, &i));
            for (_, n) in q.counted(now) {
                (lines, counted) = (lines + 1, counted + n);
            }
            assert!(q.loud.len() <= MAX_LOUD);
        }
        assert!(lines <= 10 * (MAX_LOUD + 1), "{lines} lines in ten minutes");
        assert!(counted > 500_000, "{counted}");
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
