//! The program around [`book::Book`]: UDP for the servers, TCP for the players. Nothing about anybody is written to
//! disk or to the log.

pub mod book;

use book::{Blocked, Book, Outbox};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use tmf_mp::limit::{Gate, NET_BITS, Source};
use tmf_mp::listing;
use tmf_mp::secure::Identity;
use tmf_mp::wait::Patient;
use tmf_mp::{MAX_PACKET, udp};

const INBOX: usize = 2048;
/// Players who read the list at the same moment.
const MAX_READERS: usize = 256;
/// Of these from one address or IPv6 network, so that nobody holds all places alone.
const PER_SOURCE: usize = 8;
const TICK: Duration = Duration::from_millis(500);
const READ_BLOCKED: Duration = Duration::from_secs(10);
const MAX_BLOCKED: u64 = 1024 * 1024;
const TELL: Duration = Duration::from_secs(3600);

pub struct Options {
    pub me: Identity,
    /// `None`: all addresses of this machine.
    pub address: Option<IpAddr>,
    /// The same number for UDP and TCP; 0 = any, for tests.
    pub port: u16,
    /// Takes servers with private addresses.
    pub local: bool,
    /// See [`Book::here`].
    pub here: Option<IpAddr>,
    /// The operator's list of keys and addresses to keep out; read again when it changes.
    pub blocked: Option<PathBuf>,
}

/// The open ports of a list, before it runs.
pub struct Ports {
    udp: Vec<UdpSocket>,
    /// Questions to the servers leave from here, so that they come from a stranger.
    probe: Vec<UdpSocket>,
    tcp: Vec<TcpListener>,
    pub port: u16,
}

impl Ports {
    pub fn open(o: &Options) -> std::io::Result<Ports> {
        let udp = match o.address {
            Some(a) => vec![UdpSocket::bind((a, o.port))?],
            None => udp::bind(o.port)?,
        };
        let port = udp.first().map_or(Ok(o.port), |s| s.local_addr().map(|a| a.port()))?;
        let tcp = match o.address {
            Some(a) => vec![TcpListener::bind((a, port))?],
            None => {
                let v6 = TcpListener::bind((Ipv6Addr::UNSPECIFIED, port));
                // Where the first one takes both kinds, the second one finds the port in use.
                let v4 = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port));
                match (v6, v4) {
                    (Err(e), Err(_)) => return Err(e),
                    (a, b) => a.into_iter().chain(b).collect(),
                }
            }
        };
        let probe = match o.address {
            Some(a) => vec![UdpSocket::bind((a, 0))?],
            None => udp::bind(0)?,
        };
        Ok(Ports { udp, probe, tcp, port })
    }
}

enum From {
    Server,
    Probe,
}

fn read(s: &UdpSocket, tx: &SyncSender<(From, SocketAddr, Vec<u8>)>, stop: &AtomicBool, kind: fn() -> From) {
    let Ok(s) = Patient::new(s, Duration::from_millis(200)) else { return };
    let mut buf = [0u8; MAX_PACKET + 1];
    while !stop.load(Ordering::Relaxed) {
        match s.recv_from(&mut buf) {
            Ok((n, from)) => drop(tx.try_send((kind(), from, buf[..n].to_vec()))),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}

fn send(sockets: &[UdpSocket], out: &mut Outbox) {
    for (to, bytes) in out.drain(..) {
        let fits = |s: &&UdpSocket| s.local_addr().is_ok_and(|a| a.is_ipv6() == to.is_ipv6());
        if let Some(s) = sockets.iter().find(fits).or(sockets.first()) {
            let _ = s.send_to(&bytes, to);
        }
    }
}

/// The readers of the moment by where they come from.
#[derive(Default)]
struct Readers(Mutex<HashMap<Source, usize>>);

/// One reader; the place is free again when it is dropped.
struct Place(Arc<Readers>, Source);

impl Readers {
    fn enter(self: &Arc<Self>, source: Source) -> Option<Place> {
        let source = source.net(NET_BITS);
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if all.values().sum::<usize>() >= MAX_READERS || all.get(&source).is_some_and(|n| *n >= PER_SOURCE) {
            return None;
        }
        *all.entry(source).or_default() += 1;
        Some(Place(self.clone(), source))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut all = self.0.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = all.get_mut(&self.1) {
            *n -= 1;
            if *n == 0 {
                all.remove(&self.1);
            }
        }
    }
}

type Body = Arc<Mutex<Arc<Vec<u8>>>>;

fn accept(l: &TcpListener, me: &Identity, body: &Body, readers: &Arc<Readers>, gate: &Mutex<Gate>, start: Instant, stop: &AtomicBool) {
    let _ = l.set_nonblocking(true);
    while !stop.load(Ordering::Relaxed) {
        let Ok((stream, from)) = l.accept() else {
            std::thread::sleep(Duration::from_millis(20));
            continue;
        };
        let source = Source::of(from);
        if !gate.lock().is_ok_and(|mut g| g.allow(source, start.elapsed().as_micros() as u64)) {
            continue;
        }
        let Some(place) = readers.enter(source) else { continue };
        let (me, body) = (me.clone(), body.lock().map(|b| b.clone()).unwrap_or_default());
        let _ = std::thread::Builder::new().name("reader".into()).spawn(move || {
            let _place = place;
            serve(stream, &me, &body);
        });
    }
}

fn serve(stream: TcpStream, me: &Identity, body: &[u8]) {
    let Ok(mut stream) = listing::limited(stream) else { return };
    // Whoever does not understand the list is a scanner; that is not worth a line.
    let _ = listing::serve(&mut stream, me, body);
}

/// The operator's file; a mistake in it leaves the list as it was.
fn blocked(path: &std::path::Path, seen: &mut Option<SystemTime>, log: &impl Fn(&str)) -> Option<Blocked> {
    let m = std::fs::metadata(path).ok();
    let changed = m.as_ref().and_then(|m| m.modified().ok());
    if changed == *seen {
        return None;
    }
    *seen = changed;
    if m.is_some_and(|m| m.len() > MAX_BLOCKED) {
        log("the file of the blocked ones is too large and was not read");
        return None;
    }
    let text = std::fs::read_to_string(path).unwrap_or_default();
    match Blocked::parse(&text) {
        Ok(b) => {
            log("read the file of the blocked ones");
            Some(b)
        }
        Err(n) => {
            log(&format!("the file of the blocked ones was not read: line {n} is neither a key nor an address"));
            None
        }
    }
}

/// Runs the list until `stop`.
pub fn run(o: Options, ports: Ports, stop: &AtomicBool, log: impl Fn(&str)) {
    let start = Instant::now();
    let body: Body = Arc::new(Mutex::new(Arc::new(listing::write_rows([].iter()))));
    let readers = Arc::new(Readers::default());
    let gate = Mutex::new(Gate::new());
    let mut book = Book::new(o.me.clone(), o.local).here(o.here);
    let (tx, rx) = sync_channel(INBOX);
    std::thread::scope(|scope| {
        for s in &ports.udp {
            let tx = &tx;
            scope.spawn(move || read(s, tx, stop, || From::Server));
        }
        for s in &ports.probe {
            let tx = &tx;
            scope.spawn(move || read(s, tx, stop, || From::Probe));
        }
        for l in &ports.tcp {
            let (me, body, readers, gate) = (&o.me, &body, &readers, &gate);
            scope.spawn(move || accept(l, me, body, readers, gate, start, stop));
        }
        let (mut out, mut probes) = (Vec::new(), Vec::new());
        let (mut next_tick, mut next_blocked, mut next_word) = (start, start, start + TELL);
        let mut seen = None;
        while !stop.load(Ordering::Relaxed) {
            let mut next = rx.recv_timeout(Duration::from_millis(50)).ok();
            let us = start.elapsed().as_micros() as u64;
            for _ in 0..256 {
                let Some((kind, from, bytes)) = next else { break };
                match kind {
                    From::Server => book.receive(us, from, &bytes, &mut out, &mut probes),
                    From::Probe => book.answered(us, from, &bytes),
                }
                next = rx.try_recv().ok();
            }
            let now = Instant::now();
            if now >= next_blocked {
                next_blocked = now + READ_BLOCKED;
                if let Some(b) = o.blocked.as_deref().and_then(|p| blocked(p, &mut seen, &log)) {
                    book.block(b);
                }
            }
            if now >= next_tick {
                next_tick = now + TICK;
                book.tick(us, &mut probes);
                let rows = book.rows(us);
                if let Ok(mut b) = body.lock() {
                    *b = Arc::new(listing::write_rows(rows.iter()));
                }
                if now >= next_word {
                    next_word = now + TELL;
                    log(&format!("{} servers listed", rows.len()));
                }
            }
            send(&ports.udp, &mut out);
            send(&ports.probe, &mut probes);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_address_cannot_take_all_places() {
        let readers = Arc::new(Readers::default());
        let source = |n: u32| Source::of((Ipv4Addr::from(0x0808_0000 + n), 1).into());
        let mut held: Vec<Place> = (0..MAX_READERS).filter_map(|_| readers.enter(source(1))).collect();
        assert_eq!(held.len(), PER_SOURCE);
        held.extend((2..1000).filter_map(|n| readers.enter(source(n))));
        assert_eq!(held.len(), MAX_READERS);
        held.remove(0);
        assert!(readers.enter(source(1)).is_some());
        held.clear();
        assert!(readers.0.lock().unwrap().is_empty());
        let nets: Vec<Place> = (0..100).filter_map(|n| readers.enter(Source::of((Ipv6Addr::new(0x2001, 0xdb8, 1, n, 0, 0, 0, 1), 1).into()))).collect();
        assert_eq!(nets.len(), PER_SOURCE);
    }
}
