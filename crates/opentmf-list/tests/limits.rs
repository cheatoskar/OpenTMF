//! What strangers and single networks may take up of the list. Everything runs in memory.

use opentmf_list::book::Book;
use std::net::{Ipv6Addr, SocketAddr};
use tmf_mp::PROTOCOL;
use tmf_mp::invite::Invite;
use tmf_mp::listing::{Entry, MAX_LISTED, Reporter, Standing, Talk};
use tmf_mp::msg::GameInfo;
use tmf_mp::secure::Identity;

fn entry() -> Entry {
    Entry { version: PROTOCOL, info: GameInfo { players: 1, max_players: 8, server: "A".into(), ..Default::default() }, ..Default::default() }
}

fn reporter(list: &Identity) -> Reporter {
    let at = Invite { host: "x".into(), port: 1, server: Some(list.id()) };
    Reporter::new(Identity::new(), at).at("9.9.9.9:1".parse().unwrap())
}

/// What the reporter has to say, and the answers. `true`: the list has taken a report and asks back.
fn talk(b: &mut Book, r: &mut Reporter, from: SocketAddr, now: u64) -> bool {
    let e = entry();
    let (mut mine, mut theirs, mut probes) = (Vec::new(), Vec::new(), Vec::new());
    r.tick(now, Some(&e), &mut mine);
    while let Some((_, bytes)) = mine.pop() {
        b.receive(now, from, &bytes, &mut theirs, &mut probes);
        for (_, bytes) in theirs.drain(..) {
            r.receive(now, &bytes, Some(&e), &mut mine);
        }
    }
    !probes.is_empty()
}

#[test]
fn one_network_leaves_room_for_the_others() {
    let list = Identity::new();
    let mut b = Book::new(list.clone(), false);
    let (mut now, mut n) = (1_000_000u64, 0);
    for i in 0..MAX_LISTED as u16 {
        now += 100_000;
        let mut r = reporter(&list);
        let from = SocketAddr::from((Ipv6Addr::new(0x2a02, 0x8070, 1, i % 256, 0, 0, 0, 1 + i / 256), 23600));
        n += usize::from(talk(&mut b, &mut r, from, now));
    }
    let mut honest = reporter(&list);
    talk(&mut b, &mut honest, "8.8.4.4:23600".parse().unwrap(), now);
    println!("{n} places for one /48; another server is then: {:?}", honest.standing);
    assert!(n <= 16 && honest.standing == Standing::Checking);
}

/// 20 servers report at random moments while strangers send first packets from everywhere.
#[test]
fn servers_are_heard_while_strangers_knock() {
    for per_s in [1000u64, 10_000] {
        let list = Identity::new();
        let mut b = Book::new(list.clone(), false);
        let mut all: Vec<(SocketAddr, Reporter, Option<u64>)> = (0..20u8).map(|i| (SocketAddr::from(([81, 2, 3, i], 23600)), reporter(&list), None)).collect();
        let (mut now, mut r) = (1_000_000u64, 1u64);
        for _ in 0..30_000 {
            now += 1000;
            for _ in 0..20 {
                r = r.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                if (r >> 33) % 20_000 < per_s {
                    let x = r >> 24;
                    let from = SocketAddr::from(([(x >> 8) as u8 % 200 + 11, (x >> 16) as u8, (x >> 24) as u8, (x >> 32) as u8], 1000));
                    b.receive(now, from, &Talk::Knock { nonce: r }.write(), &mut Vec::new(), &mut Vec::new());
                }
            }
            for (i, (from, rep, heard)) in all.iter_mut().enumerate() {
                let start = 1_000_000 + (i as u64 * 7919 % 5000) * 1000;
                if now >= start && talk(&mut b, rep, *from, now) {
                    heard.get_or_insert(now - start);
                }
            }
        }
        let heard = all.iter().filter(|a| a.2.is_some()).count();
        let slowest = all.iter().filter_map(|a| a.2).max().unwrap_or_default() / 1000;
        println!("{per_s} first packets/s: {heard} of 20 servers heard, the slowest after {slowest} ms");
        assert!(heard == 20 && slowest <= 1000);
    }
}
