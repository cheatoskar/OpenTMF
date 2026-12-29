//! Whether public servers can be played on from here, as a game sees them: finds the list by its name, tries both of its
//! ports (games read it over TCP, servers report over UDP), asks every server in it directly, and lets two players join one of them for a few seconds. They touch nothing and leave before a cup starts.
//!
//!   outside <name#key of the list> [--servers <n expected, 2>] [--join <part of a name, Kart>] [--stay <seconds, 8>]
//!
//! Says "ok" or "FAILED" for each step, without addresses; ends badly if one failed.

use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::process::ExitCode;
use std::time::{Duration, Instant};
use tmf_mp::ask::{Answer, Asked};
use tmf_mp::client::{ClientConfig, ClientEvent};
use tmf_mp::listing::{Ask, Row, Talk, parse_list};
use tmf_mp::secure::Identity;
use tmf_mp::udp::ClientHandle;
use tmf_mp::wait::Patient;
use tmf_mp::{PHYSICS, PROTOCOL, crypto};

struct Args {
    list: String,
    servers: usize,
    join: String,
    stay: Duration,
}

fn args() -> Option<Args> {
    let mut it = std::env::args().skip(1);
    let mut a = Args { list: it.next()?, servers: 2, join: "Kart".into(), stay: Duration::from_secs(8) };
    while let Some(x) = it.next() {
        match x.as_str() {
            "--servers" => a.servers = it.next()?.parse().ok()?,
            "--join" => a.join = it.next()?,
            "--stay" => a.stay = Duration::from_secs(it.next()?.parse().ok()?),
            _ => return None,
        }
    }
    Some(a)
}

#[derive(Default)]
struct Steps {
    failed: usize,
}

impl Steps {
    fn say(&mut self, good: bool, text: &str) -> bool {
        self.failed += usize::from(!good);
        println!("{:6}  {text}", if good { "ok" } else { "FAILED" });
        good
    }
}

fn rows(list: &tmf_mp::invite::Invite) -> Result<Vec<Row>, String> {
    let ask = Ask::start(list.clone()).map_err(|e| e.to_string())?;
    let end = Instant::now() + Duration::from_secs(30);
    while Instant::now() < end {
        if let Some(r) = ask.poll() {
            return r;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err("no answer".into())
}

/// The first packet of a server that reports, and the list's answer to it. Nothing gets into the list by that.
fn knock(to: SocketAddr) -> std::io::Result<Option<Duration>> {
    let any = if to.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" };
    let socket = Patient::new(UdpSocket::bind(any)?, Duration::from_millis(100))?;
    let mut buf = [0u8; tmf_mp::MAX_PACKET];
    for _ in 0..4 {
        let (nonce, asked) = (crypto::random_id(), Instant::now());
        socket.send_to(&Talk::Knock { nonce }.write(), to)?;
        while asked.elapsed() < Duration::from_secs(1) {
            let Ok((n, from)) = socket.recv_from(&mut buf) else { continue };
            if from == to && matches!(Talk::read(&buf[..n]), Ok(Talk::Cookie { nonce: echo, .. }) if echo == nonce) {
                return Ok(Some(asked.elapsed()));
            }
        }
    }
    Ok(None)
}

/// What the servers say themselves, over UDP and without the list.
fn answers(rows: &[Row]) -> Vec<Answer> {
    let Ok(asked) = Asked::start(rows.iter().map(Row::invite).collect()) else { return Vec::new() };
    let mut all = Vec::new();
    loop {
        let over = !asked.running();
        all.extend(std::iter::from_fn(|| asked.poll()));
        if over {
            return all;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

struct Guest {
    name: &'static str,
    link: ClientHandle,
    joined: Option<Duration>,
    interrupted: usize,
    end: Option<&'static str>,
}

impl Guest {
    fn new(name: &'static str, row: &Row) -> Result<Guest, String> {
        let to = row.invite();
        let cfg = ClientConfig { name: name.into(), me: Identity::new(), server: to.server, ..Default::default() };
        Ok(Guest { name, link: ClientHandle::connect(&row.addr.to_string(), cfg)?, joined: None, interrupted: 0, end: None })
    }

    fn poll(&mut self, start: Instant) {
        while let Some(e) = self.link.poll() {
            match e {
                ClientEvent::Connected(_) => _ = self.joined.get_or_insert(start.elapsed()),
                ClientEvent::Interrupted => self.interrupted += 1,
                ClientEvent::Closed(r) => self.end = Some(r.text()),
                _ => {}
            }
        }
    }
}

fn check(a: &Args, s: &mut Steps) -> Result<(), String> {
    println!("        network protocol {PROTOCOL}, physics {PHYSICS}");
    let list = parse_list(&a.list)?.ok_or("no list")?;
    let found: Vec<SocketAddr> = (list.host.as_str(), list.port).to_socket_addrs().map_or(Vec::new(), Iterator::collect);
    if !s.say(!found.is_empty(), &format!("the name of the list leads to {} address(es)", found.len())) {
        return Ok(());
    }
    for (i, a) in found.iter().enumerate() {
        let what = format!("the list over UDP {}, address {}", list.port, i + 1);
        match knock(*a) {
            Ok(Some(t)) => s.say(true, &format!("{what}: answers after {} ms, servers elsewhere can report", t.as_millis())),
            Ok(None) => s.say(false, &format!("{what}: no answer")),
            Err(e) => s.say(false, &format!("{what}: {e}")),
        };
    }
    let rows = match rows(&list) {
        Ok(r) => r,
        Err(e) => {
            s.say(false, &format!("the list does not answer (TCP {}): {e}", list.port));
            return Ok(());
        }
    };
    s.say(rows.len() >= a.servers, &format!("the list over TCP has the right key and names {} server(s), {} expected", rows.len(), a.servers));
    let direct = answers(&rows);
    for (i, r) in rows.iter().enumerate() {
        let (e, g) = (&r.entry, &r.entry.info);
        let what = format!("\"{}\" (UDP {}, {:?}, {} of {} players)", g.server, r.addr.port(), g.mode, g.players, g.max_players);
        if !s.say(e.version == PROTOCOL && g.fits(PHYSICS), &format!("{what}: network protocol {}, physics {}", e.version, g.physics)) {
            continue;
        }
        match direct.iter().find(|d| d.index == i) {
            Some(d) => s.say(d.server == r.server, &format!("{what}: answers here itself, ping {} ms", d.ping_ms)),
            None => s.say(false, &format!("{what}: does not answer here")),
        };
    }
    let Some((at, row)) = rows.iter().enumerate().find(|(_, r)| r.entry.info.server.contains(&a.join)) else {
        s.say(false, &format!("no server with \"{}\" in its name", a.join));
        return Ok(());
    };
    let count = |all: &[Answer], i: usize| all.iter().find(|d| d.index == i).and_then(|d| Some(d.info.as_ref()?.players));
    let before = count(&direct, at);

    let start = Instant::now();
    let mut guests = [Guest::new("Test 1", row)?, Guest::new("Test 2", row)?];
    while guests.iter().any(|g| g.joined.is_none() && g.end.is_none()) && start.elapsed() < Duration::from_secs(32) {
        guests.iter_mut().for_each(|g| g.poll(start));
        std::thread::sleep(Duration::from_millis(10));
    }
    let here = Instant::now();
    while here.elapsed() < a.stay && guests.iter().any(|g| g.end.is_none()) {
        guests.iter_mut().for_each(|g| g.poll(start));
        std::thread::sleep(Duration::from_millis(10));
    }
    let during = count(&answers(std::slice::from_ref(row)), 0);
    guests.iter_mut().for_each(|g| g.poll(start));
    for g in &guests {
        let text = match (g.joined, g.end) {
            (Some(t), None) => format!("joined after {} ms and stayed {} s, round trip {} ms, {} interruption(s)", t.as_millis(), here.elapsed().as_secs(), g.link.round_trip().as_millis(), g.interrupted),
            (Some(_), Some(why)) => format!("joined, then: {why}"),
            (None, why) => format!("could not join: {}", why.unwrap_or("no answer")),
        };
        s.say(g.joined.is_some() && g.end.is_none() && g.interrupted == 0, &format!("{}: {text}", g.name));
    }
    let shown = |n: Option<u8>| n.map_or("?".into(), |n| n.to_string());
    s.say(during >= before.map(|b| b + 2), &format!("the server counted {} player(s) before and {} with them", shown(before), shown(during)));
    // Says goodbye and waits until that is sent.
    drop(guests);
    std::thread::sleep(Duration::from_secs(1));
    let after = count(&answers(std::slice::from_ref(row)), 0);
    s.say(after.is_some() && after < during, &format!("both have left, the server counts {} player(s)", shown(after)));
    Ok(())
}

fn main() -> ExitCode {
    let Some(a) = args() else {
        eprintln!("outside <name#key of the list> [--servers <n>] [--join <part of a name>] [--stay <seconds>]");
        return ExitCode::from(2);
    };
    let mut s = Steps::default();
    if let Err(e) = check(&a, &mut s) {
        s.say(false, &e);
    }
    println!("{}", if s.failed == 0 { "Everything works from here.".into() } else { format!("{} step(s) failed.", s.failed) });
    if s.failed == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
