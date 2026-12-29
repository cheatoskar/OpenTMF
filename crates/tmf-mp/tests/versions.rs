//! Who may join with which protocol and which physics, and that both sides are told who is older. Everything runs in memory.

use std::net::SocketAddr;
use tmf_mp::client::{Client, ClientConfig, ClientEvent};
use tmf_mp::msg::{Login, Packet, Reason};
use tmf_mp::secure::{Caller, Identity};
use tmf_mp::server::{Server, ServerConfig, ServerEvent, log_line};
use tmf_mp::{PHYSICS, PROTOCOL};

const START: u64 = 5_000_000;

fn at() -> SocketAddr {
    "192.168.0.7:4000".parse().unwrap()
}

fn server(physics: u16) -> Server {
    Server::new(ServerConfig { physics, ..Default::default() }, Vec::new(), None).unwrap()
}

/// A second of both; the kinds of packets the client has sent, and how it ended.
fn meet(s: &mut Server, cfg: ClientConfig) -> (Vec<u8>, Option<Result<(), Reason>>) {
    let mut c = Client::new(cfg, START);
    let (mut sent, mut end) = (Vec::new(), None);
    for i in 0..200 {
        let now = START + i * 5000;
        let (mut mine, mut theirs) = (Vec::new(), Vec::new());
        c.tick(now, &mut mine);
        sent.extend(mine.iter().map(|b| b[0]));
        mine.iter().for_each(|b| s.receive(now, at(), b, &mut theirs));
        s.tick(now, &mut theirs);
        theirs.iter().for_each(|(_, b)| c.receive(now, b));
        for e in c.take_events() {
            match e {
                ClientEvent::Connected(_) => end = Some(Ok(())),
                ClientEvent::Closed(r) => end = Some(Err(r)),
                _ => {}
            }
        }
    }
    (sent, end)
}

fn hello(s: &mut Server, version: u16) -> Vec<u8> {
    let mut out = Vec::new();
    s.receive(START, at(), &Packet::Hello { version, nonce: 9 }.write(), &mut out);
    assert_eq!(out.len(), 1);
    out.remove(0).1
}

#[test]
fn only_the_same_physics_drives_together() {
    for (own, theirs, expected) in [(18, 18, Ok(())), (17, 18, Err(Reason::Older)), (18, 17, Err(Reason::Newer))] {
        let mut s = server(theirs);
        let (sent, end) = meet(&mut s, ClientConfig { name: "Ada".into(), physics: own, ..Default::default() });
        assert_eq!((end, s.players()), (Some(expected), usize::from(expected.is_ok())), "{own} at {theirs}");
        // Whoever does not fit says nothing about themselves and does not go on asking.
        assert!(expected.is_ok() || sent == [1], "{sent:?}");
    }
    assert_eq!((ClientConfig::default().physics, ServerConfig::default().physics), (PHYSICS, PHYSICS));
}

#[test]
fn whoever_only_administers_needs_no_physics() {
    let mut s = server(18);
    let owner = Identity::new();
    let mut cfg = ServerConfig { owner: Some(owner.id()), physics: 18, ..Default::default() };
    cfg.settings.name = "Sample".into();
    let mut owned = Server::new(cfg, Vec::new(), None).unwrap();
    assert_eq!(meet(&mut owned, ClientConfig { me: owner, desk: true, physics: 3, ..Default::default() }).1, Some(Ok(())));
    assert_eq!(meet(&mut s, ClientConfig { desk: true, physics: 3, ..Default::default() }).1, Some(Err(Reason::NotInvited)), "as before");
}

/// A program that does not look at the challenge is refused by the server.
#[test]
fn the_server_does_not_rely_on_the_program_to_go_away() {
    for (physics, why) in [(17, Some(Reason::Older)), (19, Some(Reason::Newer)), (18, None)] {
        let mut s = server(18);
        let Ok(Packet::Challenge { stamp, token, .. }) = Packet::read(&hello(&mut s, PROTOCOL)) else { panic!() };
        let (mut caller, first) = Caller::open(&Identity::new(), &[0; 32], 9, stamp).unwrap();
        let mut out = Vec::new();
        s.receive(START, at(), &Packet::Open { nonce: 9, stamp, token, first: first.try_into().unwrap() }.write(), &mut out);
        let b = out.pop().unwrap().1;
        let Ok(Packet::Answer { second, .. }) = Packet::read(&b) else { panic!() };
        caller.answered(second).unwrap();
        let (last, _) = caller.finish(&Login { name: "Eve".into(), resume: 0, desk: false, physics }.write()).unwrap();
        s.receive(START, at(), &Packet::Finish { nonce: 9, last: &last }.write(), &mut out);
        let answer = out.iter().find_map(|(_, b)| if let Ok(Packet::Refuse { reason, .. }) = Packet::read(b) { Some(reason) } else { None });
        assert_eq!((answer, s.players()), (why, usize::from(why.is_none())));
        let said = s.take_events().iter().any(|e| matches!(e, ServerEvent::Refused { .. }) && log_line(e).unwrap().contains("older"));
        assert_eq!(said, why.is_some(), "the owner sees why");
    }
}

/// Up to 0.4.2 (protocol 3) a challenge is read to its last byte: one more, and that game would only say "no answer".
#[test]
fn a_game_up_to_0_4_2_is_told_that_the_version_does_not_fit() {
    let mut s = server(18);
    let b = hello(&mut s, 3);
    assert_eq!((b.len(), b[0], &b[1..5], u16::from_le_bytes([b[5], b[6]])), (56, 2, &b"OTMF"[..], PROTOCOL));
    assert_eq!(u64::from_le_bytes(b[7..15].try_into().unwrap()), 9, "its own number");
    assert!(b[55] <= 1, "the password's flag comes last");
    // Its search shows a game of another version, which cannot be picked: kind, magic, version, number.
    let mut out = Vec::new();
    s.receive(START, at(), &Packet::Query { version: 3, nonce: 7 }.write(), &mut out);
    let b = &out[0].1;
    assert_eq!((b[0], &b[1..5], u16::from_le_bytes([b[5], b[6]]), u64::from_le_bytes(b[7..15].try_into().unwrap())), (9, &b"OTMF"[..], PROTOCOL, 7));
}

#[test]
fn a_server_up_to_0_4_2_is_recognised_as_the_older_side() {
    let mut c = Client::new(ClientConfig::default(), START);
    let mut mine = Vec::new();
    c.tick(START, &mut mine);
    let Ok(Packet::Hello { nonce, .. }) = Packet::read(&mine[0]) else { panic!() };
    c.receive(START, &Packet::Challenge { version: 3, nonce, stamp: 1, token: [1; 16], salt: [2; 16], password: true, physics: None }.write());
    assert_eq!(c.take_events(), [ClientEvent::Closed(Reason::Newer)], "before the missing password");
}
