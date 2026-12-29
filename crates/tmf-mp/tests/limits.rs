//! What one player, one network or strangers may take up of a server, and that ordinary play never meets these limits.
//! Everything runs in memory.

use std::collections::BTreeMap;
use std::net::{Ipv6Addr, SocketAddr};
use std::path::Path;
use tmf_mp::admin::{Forgetful, MAX_TRACKS, Person, Reply, Request, Role, Scan, Settings, Store};
use tmf_mp::client::{Client, ClientConfig, ClientEvent};
use tmf_mp::flow::{Mode, Phase};
use tmf_mp::game::{Choice, Game};
use tmf_mp::msg::{DataWriter, Login, Packet, Reason, ToServer, Welcome};
use tmf_mp::secure::{Caller, Identity, Session};
use tmf_mp::server::{Server, ServerConfig, ServerEvent, log_line};
use tmf_mp::track::Track;
use tmf_mp::MAX_PLAYERS;
use tmf_rules::match_rules::TrackInfo;

const STEP: u64 = 5000;
const SECOND: u64 = 200;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

struct Player {
    client: Client,
    addr: SocketAddr,
    from: u64,
    /// How long it took, µs.
    joined: Option<u64>,
    me: Option<u8>,
    closed: Option<Reason>,
    role: Option<Role>,
    phase: Option<Phase>,
    title: String,
    /// Who is ready, as this player sees it.
    ready: BTreeMap<u8, bool>,
    scores: usize,
    rejected: usize,
    replies: Vec<Reply>,
}

fn player(addr: SocketAddr, now: u64) -> Player {
    let client = Client::new(ClientConfig { name: "Ada".into(), ..Default::default() }, now);
    Player { client, addr, from: now, joined: None, me: None, closed: None, role: None, phase: None, title: String::new(), ready: BTreeMap::new(), scores: 0, rejected: 0, replies: Vec::new() }
}

fn players(n: usize, now: u64) -> Vec<Player> {
    (0..n).map(|i| player(SocketAddr::from(([81, 2, 3, i as u8], 4000)), now)).collect()
}

/// One step of the server and its players over a line without loss.
fn step(s: &mut Server, all: &mut [Player], now: u64) -> Vec<ServerEvent> {
    let mut out = Vec::new();
    for p in all.iter_mut() {
        let mut mine = Vec::new();
        p.client.tick(now, &mut mine);
        mine.iter().for_each(|b| s.receive(now, p.addr, b, &mut out));
    }
    s.tick(now, &mut out);
    let events = s.take_events();
    let by: BTreeMap<SocketAddr, usize> = all.iter().enumerate().map(|(i, p)| (p.addr, i)).collect();
    for (to, b) in out {
        if let Some(i) = by.get(&to) {
            all[*i].client.receive(now, &b);
        }
    }
    for p in all.iter_mut() {
        for e in p.client.take_events() {
            match e {
                ClientEvent::Connected(j) => {
                    p.joined.get_or_insert(now - p.from);
                    (p.me, p.role) = (Some(j.player), Some(j.role));
                }
                ClientEvent::Track(t) => {
                    p.client.send(&ToServer::Ready { round_of: t.round_of, digest: t.digest() });
                    p.title = t.title;
                }
                ClientEvent::Closed(r) => p.closed = Some(r),
                ClientEvent::Player(i) => {
                    if p.me == Some(i.id) {
                        p.role = Some(i.role);
                    }
                    p.ready.insert(i.id, i.ready);
                }
                ClientEvent::Phase(i) => p.phase = Some(i.phase),
                ClientEvent::Score(_) => p.scores += 1,
                ClientEvent::Rejected { .. } => p.rejected += 1,
                ClientEvent::Reply(r) => p.replies.push(r),
                _ => {}
            }
        }
    }
    events
}

fn run(s: &mut Server, all: &mut [Player], now: &mut u64, steps: u64) {
    for _ in 0..steps {
        *now += STEP;
        step(s, all, *now);
    }
}

fn thrown_out(all: &[Player]) -> usize {
    all.iter().filter(|p| p.closed.is_some()).count()
}

struct Folder;

/// A track whose removal fails with [`ODD`].
const NOT_REMOVED: &str = "stays";
/// Clears a console, and turns the direction of writing.
const ODD: &str = "\u{1b}[2Jno\u{202e} way\r\n";

impl Store for Folder {
    fn save_settings(&mut self, _: &Settings) -> Result<(), String> {
        Ok(())
    }
    fn save_people(&mut self, _: &[Person]) -> Result<(), String> {
        Ok(())
    }
    fn add_track(&mut self, t: &Track, _: &[u8]) -> Result<Track, String> {
        Ok(t.clone())
    }
    fn remove_track(&mut self, t: &Track) -> Result<(), String> {
        if t.uid == NOT_REMOVED { Err(ODD.into()) } else { Ok(()) }
    }
    fn save_order(&mut self, _: &[Track]) -> Result<(), String> {
        Ok(())
    }
    fn scan(&self) -> Option<Scan> {
        None
    }
}

fn track(i: usize, size: u64) -> Track {
    let mut sha256 = [0; 32];
    sha256[..8].copy_from_slice(&(i as u64 + 1).to_le_bytes());
    let info = TrackInfo { is_lap_race: false, nb_laps: 0, author_time_ms: 2000 };
    Track { uid: format!("{i:027}"), sha256, title: format!("{i:030}"), info, size, ..Track::none() }
}

fn server_of(settings: Settings, tracks: Vec<Track>) -> Server {
    let settings = Settings { max_players: MAX_PLAYERS, ..settings };
    Server::with_store(ServerConfig { settings, ..Default::default() }, tracks, None, Box::new(Folder)).unwrap()
}

fn server() -> Server {
    server_of(Settings::default(), Vec::new())
}

/// The handshake without a [`Client`], up to the open login.
fn half_open(s: &mut Server, from: SocketAddr, nonce: u64, now: u64) -> Option<(Caller, Vec<u8>)> {
    let mut out = Vec::new();
    s.receive(now, from, &Packet::hello(nonce), &mut out);
    let (_, b) = out.pop()?;
    let Ok(Packet::Challenge { stamp, token, .. }) = Packet::read(&b) else { return None };
    let (caller, first) = Caller::open(&Identity::new(), &[0; 32], nonce, stamp)?;
    s.receive(now, from, &Packet::Open { nonce, stamp, token, first: first.try_into().ok()? }.write(), &mut out);
    out.pop().map(|(_, b)| (caller, b))
}

/// A player who writes packets by hand.
struct Raw {
    conn: u64,
    session: Session,
    from: SocketAddr,
    seq: u16,
}

impl Raw {
    fn join(s: &mut Server, from: SocketAddr, now: u64) -> Raw {
        Raw::login(s, from, now, false).expect("let in")
    }

    /// `None`: not let in.
    fn login(s: &mut Server, from: SocketAddr, now: u64, desk: bool) -> Option<Raw> {
        let (mut caller, answer) = half_open(s, from, 9, now)?;
        let Ok(Packet::Answer { second, .. }) = Packet::read(&answer) else { return None };
        caller.answered(second).unwrap();
        let (last, mut session) = caller.finish(&Login { name: "Eve".into(), resume: 0, desk, physics: tmf_mp::PHYSICS }.write()).unwrap();
        let mut out = Vec::new();
        s.receive(now, from, &Packet::Finish { nonce: 9, last: &last }.write(), &mut out);
        let accept = out.iter().find(|(_, b)| matches!(Packet::read(b), Ok(Packet::Accept { .. })))?.1.clone();
        let Ok(Packet::Accept { sealed, .. }) = Packet::read(&accept) else { panic!() };
        let conn = Welcome::read(&session.open(sealed).unwrap()).unwrap().conn;
        Some(Raw { conn, session, from, seq: 0 })
    }

    /// Packets filled with messages.
    fn send(&mut self, s: &mut Server, now: u64, packets: usize, message: fn(u16) -> ToServer) {
        for _ in 0..packets {
            let mut w = DataWriter::new(0);
            while w.message(self.seq, &message(self.seq).write()) {
                self.seq = self.seq.wrapping_add(1);
            }
            let p = Packet::Data { conn: self.conn, sealed: &self.session.seal(&w.finish()) }.write();
            s.receive(now, self.from, &p, &mut Vec::new());
        }
    }
}

const EVE: ([u8; 4], u16) = ([91, 1, 1, 1], 7);

#[test]
fn a_busy_player_costs_nobody_else_the_place() {
    let kinds: [(&str, fn(u16) -> ToServer); 2] = [("ready", |i| ToServer::Mark { ready: i % 2 == 0 }), ("finish", |i| ToServer::Finish { run: i, time_ms: 1 })];
    let mut gone = Vec::new();
    for (what, message) in kinds {
        for packets in [4, 12, 40] {
            let (mut s, mut now) = (server(), 5_000_000);
            let mut all = players(8, now);
            run(&mut s, &mut all, &mut now, 3 * SECOND);
            let mut eve = Raw::join(&mut s, EVE.into(), now);
            now += STEP;
            eve.send(&mut s, now, packets, message);
            run(&mut s, &mut all, &mut now, SECOND);
            println!("{what}, {packets} packets, {} messages: {} of 8 thrown out, {} players left", eve.seq, thrown_out(&all), s.players());
            gone.push((thrown_out(&all), s.players()));
        }
    }
    assert!(gone.iter().all(|(others, left)| *others == 0 && *left == 8), "who sends too much goes alone: {gone:?}");
}

#[test]
fn a_time_that_does_not_count_is_the_drivers_business() {
    let (mut s, mut now) = (server(), 5_000_000);
    let mut all = players(3, now);
    run(&mut s, &mut all, &mut now, 3 * SECOND);
    all[0].client.send(&ToServer::Finish { run: 1, time_ms: 1 });
    run(&mut s, &mut all, &mut now, SECOND);
    assert_eq!(all.iter().map(|p| p.rejected).collect::<Vec<_>>(), [1, 0, 0]);
}

#[test]
fn the_last_word_about_ready_arrives() {
    let settings = Settings { choice: Choice::Host, ..Default::default() };
    let (mut s, mut now) = (server_of(settings, vec![track(0, 1)]), 5_000_000);
    let mut all = players(3, now);
    run(&mut s, &mut all, &mut now, 3 * SECOND);
    let me = *all[0].ready.keys().next().unwrap();
    for ready in [true, false, true, false, true] {
        all[0].client.send(&ToServer::Mark { ready });
        run(&mut s, &mut all, &mut now, 3);
    }
    run(&mut s, &mut all, &mut now, 2 * SECOND);
    assert_eq!(all.iter().map(|p| p.ready[&me]).collect::<Vec<_>>(), [true; 3]);
    all[0].client.send(&ToServer::Mark { ready: false });
    run(&mut s, &mut all, &mut now, 2 * SECOND);
    assert_eq!(all.iter().map(|p| p.ready[&me]).collect::<Vec<_>>(), [false; 3]);
}

/// More than a person can do: 32 players restart ten times a second and drive the runs in between to the end.
#[test]
fn a_full_server_with_busy_players_is_not_slowed() {
    let game = Game { session: Mode::TimeAttack, time_limit_minutes: 5, ..Default::default() };
    let (mut s, mut now) = (server_of(Settings { choice: Choice::Rotation, game, ..Default::default() }, vec![track(0, 1)]), 5_000_000);
    let mut all = players(MAX_PLAYERS, now);
    let mut at = 0;
    while !all.iter().all(|p| p.phase == Some(Phase::Race)) {
        run(&mut s, &mut all, &mut now, 1);
        at += 1;
        assert!(at < 120 * SECOND, "no race");
    }
    let start = now;
    let mut run_of = 0u16;
    let mut finishes = 0;
    while now < start + 20_000_000 {
        run_of += 1;
        let session = now / 1000;
        for p in &mut all {
            p.client.send(&ToServer::RunStart { run: run_of, start_ms: session });
        }
        if run_of % 20 == 0 {
            // A run of 1.2 s.
            run(&mut s, &mut all, &mut now, 240);
            for p in &mut all {
                p.client.finished(run_of, 1200, Vec::new());
            }
            finishes += 1;
        }
        run(&mut s, &mut all, &mut now, 20);
    }
    run(&mut s, &mut all, &mut now, SECOND);
    println!("{run_of} runs and {finishes} finishes of each of {MAX_PLAYERS} players: {} thrown out, {} refused times", thrown_out(&all), all.iter().map(|p| p.rejected).sum::<usize>());
    assert_eq!((thrown_out(&all), all.iter().map(|p| p.rejected).sum::<usize>()), (0, 0));
    assert!(all.iter().all(|p| p.scores >= finishes * MAX_PLAYERS), "everybody sees every finish");
}

/// What a program can repeat at will does not fill the log, and its player stays in the game.
#[test]
fn the_log_says_everything_once() {
    let game = Game { session: Mode::Cup, ..Default::default() };
    let (mut s, mut now) = (server_of(Settings { choice: Choice::Rotation, game, ..Default::default() }, vec![track(0, 1)]), 5_000_000);
    let mut all = players(3, now);
    let mut notes = Vec::new();
    for i in 0..60 * SECOND {
        now += STEP;
        if i > SECOND && i % 60 < 2 {
            for round_of in 1..3 {
                all[2].client.send(&if i % 60 == 0 { ToServer::NoTrack { round_of } } else { ToServer::Ready { round_of, digest: 1 } });
            }
        }
        notes.extend(step(&mut s, &mut all, now).into_iter().filter(|e| matches!(e, ServerEvent::Note(t) if t.contains("sits out"))));
    }
    assert!((1..=2).contains(&notes.len()), "{notes:?}");
    assert_eq!(thrown_out(&all), 0);
}

/// How often every kind of line was written in so many minutes.
fn log_of(s: &mut Server, all: &mut Vec<Player>, now: &mut u64, minutes: u64, mut before: impl FnMut(u64, &mut Vec<Player>, u64)) -> BTreeMap<String, usize> {
    let mut lines: BTreeMap<String, usize> = BTreeMap::new();
    for i in 0..minutes * 60 * SECOND {
        *now += STEP;
        before(i, all, *now);
        for e in step(s, all, *now) {
            let Some(line) = log_line(&e) else { continue };
            assert!(!line.contains("81."), "no address: {line}");
            let kind = if let ServerEvent::Again { from, .. } = e { format!("again {}", from.is_some()) } else { format!("{e:?}").split(' ').next().unwrap().into() };
            *lines.entry(kind).or_default() += 1;
        }
    }
    println!("{lines:?}");
    lines
}

/// The same key from a new program three times a second, and players a full server refuses, from one address and from many.
#[test]
fn whoever_knocks_again_and_again_does_not_fill_the_log() {
    let settings = Settings { max_players: 2, ..Default::default() };
    let (mut s, mut now) = (Server::new(ServerConfig { settings, ..Default::default() }, Vec::new(), None).unwrap(), 5_000_000);
    let me = Identity::new();
    let same = |now| Client::new(ClientConfig { name: "Same".into(), me: me.clone(), ..Default::default() }, now);
    let mut all = players(2, now);
    all[1].client = same(now);
    run(&mut s, &mut all, &mut now, SECOND);
    s.take_events();
    let lines = log_of(&mut s, &mut all, &mut now, 5, |i, all, now| {
        if i % 60 == 0 {
            all[1].client = same(now);
            all.truncate(2);
            let from = if i / 60 % 2 == 0 { [81, 9, 9, 9] } else { [82, 1, (i >> 13) as u8, (i >> 5) as u8] };
            all.push(player(SocketAddr::from((from, 4000)), now));
        }
    });
    // Ten addresses a minute, one line for all the others, and those who say how often.
    assert!(lines.values().sum::<usize>() <= 5 * 13 + 1, "{lines:?}");
    assert!(lines["Resumed"] == 1 && lines["again true"] >= 8 && lines["again false"] >= 4, "{lines:?}");
    assert_eq!((all[0].closed, s.players()), (None, 2));
}

#[test]
fn a_line_that_breaks_off_all_the_time_does_not_fill_the_log() {
    let (mut s, mut now) = (server(), 5_000_000);
    let mut all = players(1, now);
    run(&mut s, &mut all, &mut now, SECOND);
    s.take_events();
    let mut away = Vec::new();
    let lines = log_of(&mut s, &mut all, &mut now, 5, |i, all, _| match i % (8 * SECOND) {
        0 => away.append(all),
        x if x == 6 * SECOND => all.append(&mut away),
        _ => {}
    });
    assert!(lines["Lost"] == 1 && lines["Resumed"] == 1 && (6..=10).contains(&lines["again true"]) && lines.len() == 3, "{lines:?}");
}

#[test]
fn one_address_cannot_come_and_go_all_the_time() {
    let (mut s, mut now) = (server(), 5_000_000);
    let mut stays = players(1, now);
    run(&mut s, &mut stays, &mut now, SECOND);
    let (mut joined, mut closed) = (0, Vec::new());
    for _ in 0..60 {
        let mut all = vec![player("81.9.9.9:4000".parse().unwrap(), now)];
        run(&mut s, &mut all, &mut now, SECOND / 2);
        joined += usize::from(all[0].me.is_some());
        closed.extend(all[0].closed);
        if let Some(b) = all[0].client.leave() {
            s.receive(now, all[0].addr, &b, &mut Vec::new());
        }
    }
    assert!((10..=16).contains(&joined) && closed.iter().all(|r| *r == Reason::Blocked), "{joined} {closed:?}");
    // Somebody else is not concerned.
    let mut other = vec![player("81.9.9.8:4000".parse().unwrap(), now)];
    run(&mut s, &mut other, &mut now, SECOND);
    assert!(other[0].me.is_some());
}

/// 32 players join at random moments while strangers send first packets from everywhere.
#[test]
fn newcomers_get_in_while_strangers_knock() {
    for per_s in [1000u64, 10_000] {
        let (mut s, mut rng, mut now) = (server(), Rng(77), 5_000_000);
        let mut all = Vec::new();
        for i in 0..20 * 2000u64 {
            now += 500;
            if i == 3 * 2000 {
                all = (0..MAX_PLAYERS as u8).map(|n| player(SocketAddr::from(([81, 2, 3, n], 4000)), now + rng.next() % 5_000_000)).collect();
            }
            for _ in 0..(0..20).filter(|_| rng.next() % 40_000 < per_s).count() {
                let r = rng.next();
                let from = SocketAddr::from(([(r >> 8) as u8 % 200 + 11, (r >> 16) as u8, (r >> 24) as u8, (r >> 32) as u8], 1000));
                s.receive(now, from, &Packet::hello(r), &mut Vec::new());
            }
            step(&mut s, &mut all, now);
        }
        let inside = all.iter().filter(|p| p.joined.is_some()).count();
        let slowest = all.iter().filter_map(|p| p.joined).max().unwrap_or_default() / 1000;
        println!("{per_s} first packets/s: {inside} of {MAX_PLAYERS} in, the slowest after {slowest} ms");
        assert!(inside == MAX_PLAYERS && slowest <= 1000);
    }
}

/// An address that somebody else also sends from in its name still gets in.
#[test]
fn a_busy_address_gets_in_too() {
    let (mut s, mut now) = (server(), 5_000_000);
    let mut all = players(1, now + 2_000_000);
    for i in 0..7 * SECOND {
        now += STEP;
        (0..2).for_each(|n| s.receive(now, all[0].addr, &Packet::hello(1000 + i * 2 + n), &mut Vec::new()));
        step(&mut s, &mut all, now);
    }
    assert!(all[0].joined.is_some_and(|t| t <= 1_000_000), "{:?}", all[0].joined);
}

/// One network with many /64 leaves room for the logins of the others.
#[test]
fn one_network_does_not_hold_all_logins() {
    let (mut s, mut now) = (server(), 5_000_000);
    let taken = (0..64u16).filter(|i| {
        let from = SocketAddr::from((Ipv6Addr::new(0x2001, 0xdb8, 0, i % 16, 0, 0, 0, 1 + i / 16), 5000));
        half_open(&mut s, from, 100 + u64::from(*i), now).is_some()
    });
    let taken = taken.count();
    let mut all = players(8, now);
    run(&mut s, &mut all, &mut now, 10 * SECOND);
    let slowest = all.iter().map(|p| p.joined.unwrap_or(u64::MAX)).max().unwrap() / 1000;
    println!("{taken} logins of one network under way: the slowest of 8 others is in after {slowest} ms");
    assert!(taken <= 16 && slowest <= 1000);
}

/// The same for logins that begin again and again, from all the /64 one customer has.
#[test]
fn one_network_does_not_use_up_the_tries_of_the_others() {
    let (mut s, mut now) = (server(), 5_000_000);
    let from = |i: u16| SocketAddr::from((Ipv6Addr::new(0x2001, 0xdb8, 7, i, 0, 0, 0, 1), 5000));
    let mut all = players(8, now + 3_000_000);
    let mut i = 0;
    for _ in 0..8 * SECOND {
        now += STEP;
        for _ in 0..4 {
            i = (i + 1) % 512;
            let mut out = Vec::new();
            s.receive(now, from(i), &Packet::hello(1), &mut out);
            let Some((_, b)) = out.pop() else { continue };
            let Ok(Packet::Challenge { stamp, token, .. }) = Packet::read(&b) else { panic!() };
            // Not a real first message: only the number is right.
            s.receive(now, from(i), &Packet::Open { nonce: 1, stamp, token, first: [1; tmf_mp::secure::OPEN_BYTES] }.write(), &mut out);
        }
        step(&mut s, &mut all, now);
    }
    let slowest = all.iter().map(|p| p.joined.unwrap_or(u64::MAX)).max().unwrap() / 1000;
    println!("800 logins a second from one network: the slowest of 8 others is in after {slowest} ms");
    assert!(slowest <= 1000);
}

#[test]
fn one_network_does_not_take_all_seats() {
    let (mut s, mut now) = (server(), 5_000_000);
    let mut taken = [0; 2];
    // One /56 with many /64, then the whole /48.
    for (n, taken) in taken.iter_mut().enumerate() {
        for i in 0..40u16 {
            now += 250_000;
            let from = SocketAddr::from((Ipv6Addr::new(0x2001, 0xdb8, 7, i << (8 * n), 0, 0, 0, 1 + n as u16), 5000));
            *taken += usize::from(Raw::login(&mut s, from, now, false).is_some());
        }
    }
    println!("seats of one /56: {}, more of its /48: {}", taken[0], taken[1]);
    assert!(taken[0] == 8 && taken[0] + taken[1] <= 16);
}

/// Before a server has an owner, everybody may knock at the desk to enter the code there.
#[test]
fn strangers_at_the_desk_do_not_keep_the_owner_out() {
    let (mut s, mut now) = (server(), 5_000_000);
    let code = s.first_code();
    let strangers: Vec<Raw> = (0..6u8).filter_map(|i| Raw::login(&mut s, SocketAddr::from(([91, 1, 1, i], 7)), now, true)).collect();
    assert!(strangers.len() >= 4);
    let mut all = players(1, now);
    all[0].client = Client::new(ClientConfig { name: "Ada".into(), desk: true, ..Default::default() }, now);
    run(&mut s, &mut all, &mut now, SECOND);
    assert_eq!(all[0].closed, None, "no place at the desk");
    assert!(all[0].client.request(&Request::Pair { code }));
    run(&mut s, &mut all, &mut now, SECOND);
    assert_eq!(all[0].replies.last(), Some(&Reply::Done));
    // Whoever has the right to be there is not pushed aside.
    let more = (10..30u8).filter_map(|i| Raw::login(&mut s, SocketAddr::from(([91, 1, 1, i], 7)), now, true)).count();
    run(&mut s, &mut all, &mut now, SECOND);
    assert!(more == 0 && all[0].closed.is_none());
}

fn listed(first: usize) -> Game {
    Game { pick: tmf_mp::game::Pick::Listed, tracks: (0..32).map(|i| track(first + i, 1).id()).collect(), races: 32, ..Default::default() }
}

/// Looking up tracks by their checksum must not hold up the race.
#[test]
fn a_long_list_of_tracks_costs_little_time() {
    let settings = Settings { choice: Choice::Vote, public: true, game: listed(MAX_TRACKS - 32), ..Default::default() };
    let mut s = server_of(settings, (0..MAX_TRACKS).map(|i| track(i, 1)).collect());
    let mut now = 5_000_000;
    let mut all = players(1, now);
    run(&mut s, &mut all, &mut now, 2 * SECOND);
    let start = std::time::Instant::now();
    for _ in 0..40 {
        assert_eq!(s.ask(Role::Player, Some(0), Request::Propose { game: listed(MAX_TRACKS - 32) }, now), Reply::Done);
    }
    let proposals = start.elapsed();
    let look = Packet::Look { version: tmf_mp::PROTOCOL, nonce: 1, page: tmf_mp::details::Page::Tracks(0) }.write();
    let start = std::time::Instant::now();
    let mut out = Vec::new();
    (0..200u8).for_each(|i| s.receive(now, SocketAddr::from(([11, 1, 1, i], 1)), &look, &mut out));
    println!("40 proposals: {proposals:?}, {} answers about the tracks: {:?}", out.len(), start.elapsed());
    assert!(out.len() == 200 && proposals.as_millis() < 1500 && start.elapsed().as_millis() < 1500);
}

/// The lobby is sent whole. Who changes it all the time must not fill the way to the others.
#[test]
fn a_busy_vote_leaves_room_for_the_others() {
    let settings = Settings { choice: Choice::Vote, vote_seconds: 600, ..Default::default() };
    let (mut s, mut now) = (server_of(settings, (0..64).map(|i| track(i, 1)).collect()), 5_000_000);
    let mut all = players(16, now);
    run(&mut s, &mut all, &mut now, 2 * SECOND);
    assert_eq!(s.ask(Role::Owner, None, Request::Start, now), Reply::Done);
    run(&mut s, &mut all, &mut now, 20 * SECOND);
    assert!(all.iter().all(|p| p.phase == Some(Phase::Race)));
    for p in &mut all[8..] {
        assert!(p.client.request(&Request::Listen));
    }
    run(&mut s, &mut all, &mut now, 2 * SECOND);
    let mut slowest = 0;
    let mut lines = 0;
    for round in 0..60 {
        for p in &mut all[..4] {
            let _ = p.client.request(&Request::Propose { game: listed(round % 2) });
        }
        if round % 20 == 0 {
            lines += 1;
            assert!(all[8].client.request(&Request::Chat { text: format!("line {lines}") }));
        }
        if round == 40 {
            let before = all[9].replies.iter().filter(|r| matches!(r, Reply::Tracks { .. })).count();
            assert!(all[9].client.request(&Request::Tracks));
            while all[9].replies.iter().filter(|r| matches!(r, Reply::Tracks { .. })).count() == before && slowest < 60 * SECOND {
                run(&mut s, &mut all, &mut now, 1);
                slowest += 1;
            }
        }
        run(&mut s, &mut all, &mut now, SECOND / 4);
    }
    run(&mut s, &mut all, &mut now, 10 * SECOND);
    let heard: Vec<usize> = all[8..].iter().map(|p| p.replies.iter().filter(|r| matches!(r, Reply::Chat { .. })).count()).collect();
    println!("the list of tracks came after {} ms, lines of {lines} heard: {heard:?}", slowest * STEP / 1000);
    assert_eq!(all.iter().map(|p| p.closed).collect::<Vec<_>>(), vec![None; all.len()]);
    assert!(slowest * STEP < 6_000_000 && heard.iter().all(|n| *n == lines));
    // The newest lobby is there in the end.
    let Reply::Lobby { lobby } = s.ask(Role::Owner, None, Request::Lobby, now) else { panic!() };
    for p in &all {
        let last = p.replies.iter().rev().find_map(|r| if let Reply::Lobby { lobby } = r { Some(lobby) } else { None });
        assert_eq!(last, Some(&lobby));
    }
}

/// Wrong codes of a player, and right ones of the owner: `page` = on the web page.
fn right_code_after_wrong_ones(page: bool) {
    let (mut s, mut now) = (server(), 5_000_000);
    let code = s.first_code();
    let mut all = players(2, now);
    run(&mut s, &mut all, &mut now, 2 * SECOND);
    for _ in 0..60 {
        let _ = all[0].client.request(&Request::Pair { code: "aaaa-aaaa-aaaa".into() });
        run(&mut s, &mut all, &mut now, SECOND / 2);
    }
    assert!(all[0].closed.is_none());
    if page {
        assert!(s.check_code(&code, now), "the page refuses the right code");
    } else {
        // Nor do wrong ones on the page count here.
        (0..1000).for_each(|_| assert!(!s.check_code("aaaa-aaaa-aaaa", now)));
        let _ = all[1].client.request(&Request::Pair { code });
        run(&mut s, &mut all, &mut now, SECOND);
        assert_eq!(all[1].role, Some(Role::Owner), "the game refuses the right code");
    }
    assert_eq!(all[0].role, Some(Role::Player));
}

#[test]
fn the_right_code_works_in_the_game_whatever_others_type() {
    right_code_after_wrong_ones(false);
}

#[test]
fn the_right_code_works_on_the_page_whatever_others_type() {
    right_code_after_wrong_ones(true);
}

#[test]
fn guessing_a_code_stays_slow() {
    let (mut s, now) = (server(), 5_000_000);
    let code = s.first_code();
    assert_eq!((0..100_000).filter(|_| s.check_code("aaaa-aaaa-aaaa", now)).count(), 0);
    assert!(!s.check_code(&code, now), "the page has a limit of its own");
    assert!(s.check_code(&code, now + 60_000_000));
}

/// What a server says goes to the console of a player: titles and refusals steer nothing there.
#[test]
fn words_of_the_server_are_plain_text() {
    let odd = Track { title: "\u{1b}]0;x\u{7}Speed".into(), ..track(0, 1) };
    let (mut s, mut now) = (server_of(Settings::default(), vec![odd]), 5_000_000);
    let mut all = players(1, now);
    run(&mut s, &mut all, &mut now, 2 * SECOND);
    assert_eq!(all[0].title, "]0;xSpeed");
}

#[test]
fn a_refusal_of_the_server_is_plain_text() {
    let stays = Track { uid: NOT_REMOVED.into(), ..track(1, 1) };
    let id = stays.id();
    let (mut s, mut now) = (server_of(Settings::default(), vec![track(0, 1), stays]), 5_000_000);
    let mut all = players(1, now);
    run(&mut s, &mut all, &mut now, 2 * SECOND);
    // Another track is on, so that this one may go.
    let game = Game { pick: tmf_mp::game::Pick::Listed, tracks: vec![track(0, 1).id()], races: 1, ..Default::default() };
    assert_eq!(s.ask(Role::Owner, None, Request::Choose { game }, now), Reply::Done);
    let Reply::Status(st) = s.ask(Role::Owner, None, Request::Status, now) else { panic!() };
    assert_eq!(s.ask(Role::Owner, None, Request::SetRole { id: st.players[0].id.clone(), role: Role::Admin }, now), Reply::Done);
    assert!(all[0].client.request(&Request::RemoveTrack { sha256: id }));
    run(&mut s, &mut all, &mut now, SECOND);
    let said: Vec<&str> = all[0].replies.iter().filter_map(|r| if let Reply::Error { text, .. } = r { Some(text.as_str()) } else { None }).collect();
    assert_eq!(said, ["[2Jno way  "]);
}

#[test]
fn a_banned_role_ends_the_connection() {
    let (mut s, mut now) = (server(), 5_000_000);
    let mut all = players(2, now);
    run(&mut s, &mut all, &mut now, 3 * SECOND);
    let Reply::Status(st) = s.ask(Role::Owner, None, Request::Status, now) else { panic!() };
    assert_eq!(s.ask(Role::Owner, None, Request::SetRole { id: st.players[0].id.clone(), role: Role::Banned }, now), Reply::Done);
    run(&mut s, &mut all, &mut now, SECOND);
    assert_eq!((all[0].closed, all[1].closed, s.players()), (Some(Reason::Banned), None, 1));
}

/// Every request is answered; the long answer only now and then.
#[test]
fn the_list_of_tracks_is_told_now_and_then() {
    let cfg = ServerConfig { settings: Settings { max_players: MAX_PLAYERS, ..Default::default() }, ..Default::default() };
    let mut s = Server::with_store(cfg, (0..MAX_TRACKS).map(|i| track(i, 1)).collect(), None, Box::new(Forgetful)).unwrap();
    let mut now = 5_000_000;
    let mut all = players(1, now);
    run(&mut s, &mut all, &mut now, 2 * SECOND);
    let before = all[0].replies.len();
    for _ in 0..40 {
        assert!(all[0].client.request(&Request::Tracks));
        run(&mut s, &mut all, &mut now, SECOND / 4);
    }
    run(&mut s, &mut all, &mut now, 20 * SECOND);
    let lists = all[0].replies[before..].iter().filter(|r| matches!(r, Reply::Tracks { .. })).count();
    let errors = all[0].replies[before..].iter().filter(|r| matches!(r, Reply::Error { .. })).count();
    println!("40 questions in 10 s: {lists} lists, {errors} refusals, closed: {:?}", all[0].closed);
    assert!((8..=14).contains(&lists) && lists + errors == 40 && all[0].closed.is_none());
    // A change is in the next one.
    assert_eq!(s.ask(Role::Owner, None, Request::RemoveTrack { sha256: track(400, 1).id() }, now), Reply::Done);
    assert!(all[0].client.request(&Request::Tracks));
    run(&mut s, &mut all, &mut now, 5 * SECOND);
    assert!(matches!(all[0].replies.last(), Some(Reply::Tracks { tracks }) if tracks.len() == MAX_TRACKS - 1));
    // Who administers looks more often.
    assert!((0..50).all(|_| matches!(s.ask(Role::Admin, None, Request::Tracks, now), Reply::Tracks { .. })));
}

#[test]
fn uploads_end_at_a_total_size() {
    let mut s = server_of(Settings::default(), Vec::new());
    let taken = (0..200).filter(|i| s.take_upload(Role::Owner, Ok(track(*i, 32 << 20)), b"x", 5_000_000) == Reply::Done).count();
    println!("{taken} tracks of 32 MB taken");
    assert_eq!(taken, 64);
    // One that is there already is no new one.
    assert_eq!(s.take_upload(Role::Owner, Ok(track(0, 32 << 20)), b"x", 5_000_000), Reply::Done);
    let small = s.take_upload(Role::Owner, Track::from_bytes(b"GBX", Path::new("")), b"x", 5_000_000);
    assert!(matches!(small, Reply::Error { .. }));
}
