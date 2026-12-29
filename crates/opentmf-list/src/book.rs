//! Which servers are listed: the logic of the list without sockets and clocks. The wire format is in `tmf_mp::listing`.

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use tmf_mp::addresses;
use tmf_mp::crypto::{self, Hash};
use tmf_mp::limit::{Gate, Source};
use tmf_mp::listing::{self, Entry, FORGET_US, MAX_LISTED, Opened, Row, Standing, Talk};
use tmf_mp::secure::{Id, Identity};

pub type Outbox = Vec<(SocketAddr, Vec<u8>)>;

/// Servers from one address; a household or a machine with several games.
const PER_SOURCE: usize = 4;
/// Servers from one IPv6 network of [`NET_BITS`], as much as one customer gets.
const PER_NET: usize = 16;
const NET_BITS: u32 = 48;
/// How long the number of the address check is good for.
const COOKIE_US: u64 = 10_000_000;
const ASK_AGAIN_US: u64 = 2_000_000;
const PROBES: u8 = 3;

#[derive(Clone)]
struct Kept {
    addr: SocketAddr,
    entry: Entry,
    /// When it came.
    since: u64,
    seen: u64,
    /// The questions that are open: number of the last one, when it left, how many without an answer.
    probe: u64,
    probed: u64,
    probes: u8,
    /// When it last answered from the outside.
    reached: Option<u64>,
}

impl Kept {
    fn standing(&self, now: u64) -> Standing {
        match self.reached {
            Some(at) if now.saturating_sub(at) < FORGET_US => Standing::Listed,
            _ if self.probes >= PROBES => Standing::Unreachable,
            _ => Standing::Checking,
        }
    }
}

/// Keys and addresses the operator does not want in the list.
#[derive(Debug, Default, PartialEq)]
pub struct Blocked {
    keys: HashSet<Id>,
    sources: HashSet<Source>,
}

impl Blocked {
    /// One key or address per line, `#` starts a comment. `Err`: the number of the first line that is neither.
    pub fn parse(text: &str) -> Result<Blocked, usize> {
        let mut b = Blocked::default();
        for (n, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap_or_default().trim();
            if line.is_empty() {
                continue;
            }
            match (Id::parse(line), line.parse::<IpAddr>()) {
                (Some(k), _) => drop(b.keys.insert(k)),
                (_, Ok(ip)) => drop(b.sources.insert(Source::of((ip, 0).into()))),
                _ => return Err(n + 1),
            }
        }
        Ok(b)
    }

    fn has(&self, key: Id, from: SocketAddr) -> bool {
        self.keys.contains(&key) || self.sources.contains(&Source::of(from))
    }
}

pub struct Book {
    me: Identity,
    secret: Hash,
    gate: Gate,
    kept: HashMap<Id, Kept>,
    blocked: Blocked,
    /// Also takes servers of private networks, for tests and lists of an own network.
    local: bool,
    /// Address players reach this machine at, for the servers beside the list.
    here: Option<IpAddr>,
}

impl Book {
    pub fn new(me: Identity, local: bool) -> Book {
        Book { me, secret: crypto::random(), gate: Gate::new(), kept: HashMap::new(), blocked: Blocked::default(), local, here: None }
    }

    /// Servers on the machine of the list report over 127.0.0.1 and are listed at this address. Behind the address
    /// translation of a provider they cannot be seen from the outside: their packets to the own public address may not
    /// come back at all.
    pub fn here(mut self, address: Option<IpAddr>) -> Book {
        self.here = address;
        self
    }

    /// Where players find a server that reports from `from`; `None`: they cannot.
    fn public(&self, from: SocketAddr) -> Option<SocketAddr> {
        match self.here {
            Some(ip) if from.ip().to_canonical().is_loopback() => Some((ip, from.port()).into()),
            _ => (self.local || addresses::is_public(from.ip())).then_some(from),
        }
    }

    pub fn block(&mut self, b: Blocked) {
        self.kept.retain(|k, s| !b.has(*k, s.addr));
        self.blocked = b;
    }

    /// A packet on the port of the list. `probes`: what has to leave from another port.
    pub fn receive(&mut self, now: u64, from: SocketAddr, bytes: &[u8], out: &mut Outbox, probes: &mut Outbox) {
        let Ok(talk) = Talk::read(bytes) else { return };
        match talk {
            Talk::Knock { nonce } => {
                if !self.gate.first(now) {
                    return;
                }
                let token = listing::cookie(&self.secret, from, nonce, now);
                out.push((from, Talk::Cookie { nonce, stamp: now, token }.write()));
            }
            Talk::Report { nonce, stamp, token, sealed } => {
                let fresh = now.checked_sub(stamp).is_some_and(|age| age < COOKIE_US);
                if !fresh || !crypto::same(&listing::cookie(&self.secret, from, nonce, stamp), &token) {
                    return;
                }
                if !self.gate.allow(Source::of(from), now) {
                    return;
                }
                let Some(o) = Opened::read(&self.me, nonce, stamp, sealed) else { return };
                let standing = self.report(now, from, &o, probes);
                out.extend(o.answer(nonce, standing).map(|p| (from, p)));
            }
            Talk::Cookie { .. } | Talk::Receipt { .. } => {}
        }
    }

    fn report(&mut self, now: u64, from: SocketAddr, o: &Opened, probes: &mut Outbox) -> Standing {
        let Some(entry) = &o.entry else {
            self.kept.remove(&o.server);
            return Standing::Off;
        };
        let source = Source::of(from);
        let others = self.kept.iter().filter(|(k, _)| **k != o.server).map(|(_, s)| Source::of(s.addr));
        let count = |bits| others.clone().filter(|s| s.net(bits) == source.net(bits)).count();
        let crowded = count(64) >= PER_SOURCE || count(NET_BITS) >= PER_NET;
        if self.blocked.has(o.server, from) || crowded || self.public(from).is_none() || !self.make_room(now, &o.server, from) {
            self.kept.remove(&o.server);
            return Standing::Refused;
        }
        let new = || Kept { addr: from, entry: entry.clone(), since: now, seen: now, probe: 0, probed: 0, probes: 0, reached: None };
        let k = self.kept.entry(o.server).or_insert_with(new);
        if k.addr != from {
            *k = new();
        }
        (k.entry, k.seen) = (entry.clone(), now);
        let standing = k.standing(now);
        // A report that came twice asks once.
        if k.probe == 0 || now.saturating_sub(k.probed) >= ASK_AGAIN_US {
            // What was not answered since the last report counts, but a new try may still be good.
            k.probes = k.probes.min(PROBES - 1);
            ask(k, now, probes);
        }
        standing
    }

    /// In a full list the oldest server that players cannot reach goes; whoever is really there has answered long before
    /// its turn comes. For a server on this machine even one that is listed goes. `false`: there is no room.
    fn make_room(&mut self, now: u64, server: &Id, from: SocketAddr) -> bool {
        if self.kept.contains_key(server) || self.kept.len() < MAX_LISTED {
            return true;
        }
        let own = |s: &Kept| s.addr.ip().to_canonical().is_loopback();
        let beside = self.here.is_some() && from.ip().to_canonical().is_loopback();
        let listed = |s: &Kept| s.standing(now) == Standing::Listed;
        let goes = self.kept.iter().filter(|(_, s)| !own(s) && (beside || !listed(s))).min_by_key(|(_, s)| (listed(s), s.since)).map(|(k, _)| *k);
        goes.is_some_and(|k| self.kept.remove(&k).is_some())
    }

    /// A packet on the port the questions leave from.
    pub fn answered(&mut self, now: u64, from: SocketAddr, bytes: &[u8]) {
        let Some((nonce, says)) = listing::probe_answer(bytes) else { return };
        let asked = self.kept.iter_mut().find(|(_, s)| s.addr == from && s.probe == nonce && nonce != 0);
        if let Some((key, s)) = asked
            && says.is_none_or(|id| id == *key)
        {
            (s.reached, s.probes) = (Some(now), 0);
        }
    }

    pub fn tick(&mut self, now: u64, probes: &mut Outbox) {
        self.kept.retain(|_, s| now.saturating_sub(s.seen) < FORGET_US);
        for s in self.kept.values_mut() {
            if s.reached.is_none_or(|at| at < s.probed) && s.probes < PROBES && now.saturating_sub(s.probed) >= ASK_AGAIN_US {
                ask(s, now, probes);
            }
        }
    }

    pub fn rows(&self, now: u64) -> Vec<Row> {
        let mut rows: Vec<Row> = self.kept.iter().filter(|(_, s)| s.standing(now) == Standing::Listed).filter_map(|(k, s)| Some(Row { addr: self.public(s.addr)?, server: *k, entry: s.entry.clone() })).collect();
        rows.sort_by_key(|r| (std::cmp::Reverse(r.entry.info.players), r.server));
        rows
    }
}

fn ask(k: &mut Kept, now: u64, probes: &mut Outbox) {
    (k.probe, k.probed, k.probes) = (crypto::random_id(), now, k.probes + 1);
    probes.push((k.addr, listing::probe(k.probe)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use tmf_mp::PROTOCOL;
    use tmf_mp::invite::Invite;
    use tmf_mp::listing::Reporter;
    use tmf_mp::msg::{GameInfo, Packet};

    const S: u64 = 1_000_000;

    fn entry(name: &str) -> Entry {
        Entry { version: PROTOCOL, info: GameInfo { players: 1, max_players: 8, server: name.into(), ..Default::default() }, ..Default::default() }
    }

    struct Player {
        me: Identity,
        addr: SocketAddr,
        r: Reporter,
    }

    fn player(b: &Book, addr: &str) -> Player {
        let me = Identity::new();
        let list = Invite { host: "x".into(), port: 1, server: Some(b.me.id()) };
        Player { r: Reporter::new(me.clone(), list).at("9.9.9.9:1".parse().unwrap()), me, addr: addr.parse().unwrap() }
    }

    /// One report from the first question to the receipt; the questions of the list are returned.
    fn report(b: &mut Book, p: &mut Player, now: u64, e: Option<&Entry>) -> Outbox {
        let (mut mine, mut theirs, mut probes) = (Vec::new(), Vec::new(), Vec::new());
        p.r.tick(now, e, &mut mine);
        while let Some((_, bytes)) = mine.pop() {
            b.receive(now, p.addr, &bytes, &mut theirs, &mut probes);
            for (to, bytes) in theirs.drain(..) {
                assert_eq!(to, p.addr);
                p.r.receive(now, &bytes, e, &mut mine);
            }
        }
        probes
    }

    fn answer(b: &mut Book, p: &Player, now: u64, probes: &Outbox) {
        for (to, bytes) in probes {
            assert_eq!(*to, p.addr);
            let Ok(Packet::Query { nonce, .. }) = Packet::read(bytes) else { panic!() };
            b.answered(now, p.addr, &Packet::Game { version: PROTOCOL, nonce, id: 1, server: p.me.id(), info: GameInfo::default() }.write());
        }
    }

    #[test]
    fn listed_only_after_players_can_reach_it() {
        let mut b = Book::new(Identity::new(), false);
        let mut p = player(&b, "8.8.4.4:5");
        let e = entry("A");
        let probes = report(&mut b, &mut p, S, Some(&e));
        assert_eq!((p.r.standing, probes.len(), b.rows(S).len()), (Standing::Checking, 1, 0));
        // Somebody else answers, or the wrong number.
        let Ok(Packet::Query { nonce, .. }) = Packet::read(&probes[0].1) else { panic!() };
        let game = |nonce, id: Id| Packet::Game { version: PROTOCOL, nonce, id: 1, server: id, info: GameInfo::default() }.write();
        b.answered(S, "8.8.8.8:5".parse().unwrap(), &game(nonce, p.me.id()));
        b.answered(S, p.addr, &game(nonce ^ 1, p.me.id()));
        b.answered(S, p.addr, &game(nonce, Identity::new().id()));
        assert!(b.rows(S).is_empty());
        answer(&mut b, &p, S, &probes);
        assert_eq!(b.rows(S), [Row { addr: p.addr, server: p.me.id(), entry: e.clone() }]);
        report(&mut b, &mut p, 8 * S, Some(&e));
        assert_eq!(p.r.standing, Standing::Listed);
        // Silent for three minutes: forgotten.
        b.tick(8 * S + FORGET_US, &mut Vec::new());
        assert!(b.kept.is_empty());
    }

    #[test]
    fn a_closed_port_is_said_and_asked_a_few_times_only() {
        let mut b = Book::new(Identity::new(), false);
        let mut p = player(&b, "8.8.4.4:5");
        let e = entry("A");
        let mut probes = report(&mut b, &mut p, S, Some(&e));
        (2..60).for_each(|s| b.tick(s * S, &mut probes));
        assert_eq!(probes.len(), usize::from(PROBES));
        let more = report(&mut b, &mut p, 61 * S, Some(&e));
        assert_eq!((p.r.standing, more.len(), b.rows(61 * S).len()), (Standing::Unreachable, 1, 0));
        answer(&mut b, &p, 61 * S, &more);
        assert_eq!(b.rows(61 * S).len(), 1, "the port was opened");
    }

    #[test]
    fn taken_off_when_the_owner_wants_it() {
        let mut b = Book::new(Identity::new(), false);
        let mut p = player(&b, "8.8.4.4:5");
        let probes = report(&mut b, &mut p, S, Some(&entry("A")));
        answer(&mut b, &p, S, &probes);
        report(&mut b, &mut p, 2 * S, None);
        assert_eq!((p.r.standing, b.kept.len()), (Standing::Off, 0));
    }

    #[test]
    fn a_report_needs_the_number_sent_to_its_address() {
        let mut b = Book::new(Identity::new(), false);
        let mut p = player(&b, "8.8.4.4:5");
        let (mut mine, mut out, mut probes) = (Vec::new(), Vec::new(), Vec::new());
        p.r.tick(S, Some(&entry("A")), &mut mine);
        b.receive(S, p.addr, &mine[0].1, &mut out, &mut probes);
        p.r.receive(S, &out[0].1, Some(&entry("A")), &mut mine);
        let packet = &mine[1].1;
        out.clear();
        b.receive(S, "8.8.8.8:5".parse().unwrap(), packet, &mut out, &mut probes);
        b.receive(S, "8.8.4.4:6".parse().unwrap(), packet, &mut out, &mut probes);
        b.receive(S + COOKIE_US, p.addr, packet, &mut out, &mut probes);
        for i in 0..packet.len() {
            let mut bad = packet.clone();
            bad[i] ^= 1;
            b.receive(S + i as u64 * S / 100, p.addr, &bad, &mut out, &mut probes);
        }
        assert!(out.is_empty() && probes.is_empty() && b.kept.is_empty());
        b.receive(5 * S, p.addr, packet, &mut out, &mut probes);
        assert_eq!((out.len(), probes.len(), b.kept.len()), (1, 1, 1));
        assert!(out[0].1.len() < packet.len(), "no answer is longer than the question");
    }

    #[test]
    fn limits_and_the_operators_list() {
        let mut b = Book::new(Identity::new(), false);
        let e = entry("A");
        let standing = |b: &mut Book, addr: &str, now: u64| {
            let mut p = player(b, addr);
            report(b, &mut p, now, Some(&e));
            p.r.standing
        };
        for port in 1..=PER_SOURCE {
            assert_eq!(standing(&mut b, &format!("8.8.4.4:{port}"), port as u64 * 10 * S), Standing::Checking);
        }
        assert_eq!(standing(&mut b, "8.8.4.4:99", 60 * S), Standing::Refused);
        assert_eq!(standing(&mut b, "10.0.0.1:1", 60 * S), Standing::Refused, "a private address");
        let p = player(&b, "8.8.8.8:1");
        b.block(Blocked::parse(&format!("# closed\n8.8.4.4 # comment\n\n{}\n", p.me.id().text())).unwrap());
        assert!(b.kept.is_empty());
        assert_eq!(standing(&mut b, "8.8.4.4:1", 70 * S), Standing::Refused);
        let mut p = p;
        report(&mut b, &mut p, 70 * S, Some(&e));
        assert_eq!(p.r.standing, Standing::Refused);
        assert_eq!(Blocked::parse("1.2.3.4\nnonsense"), Err(2));
    }

    #[test]
    fn a_server_beside_the_list_gets_the_address_of_the_machine() {
        let own = |port| SocketAddr::from(([8, 8, 4, 4], port));
        for (here, from, listed) in [(true, "127.0.0.1:7", Some(own(7))), (true, "[::ffff:127.0.0.1]:7", Some(own(7))), (true, "10.0.0.1:7", None), (false, "127.0.0.1:7", None)] {
            let mut b = Book::new(Identity::new(), false).here(here.then_some(own(1).ip()));
            let mut p = player(&b, from);
            let probes = report(&mut b, &mut p, S, Some(&entry("A")));
            // Asked where it reports from, for the packet would not come back from the address outside.
            answer(&mut b, &p, S, &probes);
            assert_eq!(b.rows(S).first().map(|r| r.addr), listed, "{from}");
            assert_eq!(p.r.standing, if listed.is_some() { Standing::Checking } else { Standing::Refused });
        }
    }

    #[test]
    fn the_book_is_never_longer_than_allowed() {
        let mut b = Book::new(Identity::new(), false);
        let e = entry("A");
        let mut p = player(&b, "8.8.4.4:5");
        report(&mut b, &mut p, S, Some(&e));
        let first = b.kept[&p.me.id()].clone();
        // Copies, for a real report takes a while in a test build.
        for i in 1..MAX_LISTED as u32 {
            let addr = SocketAddr::from((std::net::Ipv4Addr::from(0x0b00_0000 + i), 5));
            b.kept.insert(Id(crypto::sha256(&i.to_le_bytes())), Kept { addr, ..first.clone() });
        }
        b.kept.values_mut().for_each(|k| k.reached = Some(S));
        let mut late = player(&b, "8.8.8.8:5");
        report(&mut b, &mut late, 2 * S, Some(&e));
        assert_eq!((b.kept.len(), late.r.standing), (MAX_LISTED, Standing::Refused));
        report(&mut b, &mut p, 8 * S, Some(&e));
        assert_eq!(p.r.standing, Standing::Listed, "who is in stays in");
    }

    #[test]
    fn servers_nobody_can_reach_make_room() {
        let mut b = Book::new(Identity::new(), false).here(Some("8.8.4.4".parse().unwrap()));
        let e = entry("A");
        let mut first = player(&b, "8.8.8.8:5");
        let probes = report(&mut b, &mut first, S, Some(&e));
        let kept = b.kept[&first.me.id()].clone();
        answer(&mut b, &first, S, &probes);
        for i in 1..2 * MAX_LISTED as u64 {
            let addr = SocketAddr::from((std::net::Ipv4Addr::from(0x0b00_0000 + i as u32), 5));
            let (key, now) = (Id(crypto::sha256(&i.to_le_bytes())), S + i);
            assert!(b.make_room(now, &key, addr));
            b.kept.insert(key, Kept { addr, since: now, seen: now, ..kept.clone() });
            assert!(b.kept.len() <= MAX_LISTED);
        }
        let mut late = player(&b, "8.8.8.9:5");
        let probes = report(&mut b, &mut late, 2 * S, Some(&e));
        answer(&mut b, &late, 2 * S, &probes);
        assert_eq!(b.rows(2 * S).len(), 2, "both that answer");
        // Full of servers that are really there: only the one on this machine still gets in.
        b.kept.values_mut().for_each(|k| k.reached = Some(2 * S));
        let mut other = player(&b, "8.8.8.10:5");
        report(&mut b, &mut other, 3 * S, Some(&e));
        assert_eq!(other.r.standing, Standing::Refused);
        let mut own = player(&b, "127.0.0.1:5");
        let probes = report(&mut b, &mut own, 4 * S, Some(&e));
        answer(&mut b, &own, 4 * S, &probes);
        assert_eq!((b.kept.len(), b.rows(4 * S).iter().filter(|r| r.server == own.me.id()).count()), (MAX_LISTED, 1));
    }

    #[test]
    fn rubbish_is_not_answered() {
        let mut b = Book::new(Identity::new(), true);
        let mut out = Vec::new();
        let from = "127.0.0.1:5".parse().unwrap();
        for len in 0..600 {
            b.receive(S * len as u64, from, &vec![0x4f; len], &mut out, &mut Vec::new());
            b.answered(S, from, &vec![9; len]);
        }
        assert!(out.is_empty());
    }
}
