//! Finding games in the own network: a question to the network's broadcast address, answered by every open game.
//! Broadcasts are not routed, and both sides ignore everything that does not come from a local address.

use crate::msg::{GameInfo, Packet};
use crate::name;
use crate::secure::Id;
use crate::udp::harmless;
use crate::wait::Patient;
use crate::{DEFAULT_PORT, MAX_PACKET, PROTOCOL, crypto};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Games shown at most; answers beyond that are dropped.
pub const MAX_FOUND: usize = 64;
const ASK_AT_MS: [u64; 3] = [0, 400, 1000];
const LISTEN: Duration = Duration::from_millis(2500);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub address: SocketAddr,
    /// The server's key as it says; proven only by joining.
    pub server: Id,
    /// `None`: a game of another OpenTMF version.
    pub info: Option<GameInfo>,
    pub ping_ms: u32,
}

/// Addresses that only exist inside one network: private, link-local, loopback.
pub fn is_local(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(a) => a.is_private() || a.is_link_local() || a.is_loopback(),
        IpAddr::V6(a) => a.is_loopback() || a.segments()[0] & 0xffc0 == 0xfe80 || a.segments()[0] & 0xfe00 == 0xfc00,
    }
}

/// Takes an answer into the list; `false` = nothing new. A game reachable by two ways is listed once.
fn note(list: &mut Vec<(u64, Found)>, from: SocketAddr, server: Id, info: Option<GameInfo>, id: u64, ping_ms: u32) -> bool {
    if !is_local(from.ip()) || list.len() >= MAX_FOUND || list.iter().any(|(i, f)| *i == id || f.address == from) {
        return false;
    }
    list.push((id, Found { address: from, server, info, ping_ms }));
    true
}

pub(crate) fn cleaned(mut g: GameInfo) -> GameInfo {
    g.server = name::clean(&g.server).unwrap_or_else(|| "OpenTMF".into());
    g.title = name::clean_title(&g.title);
    g
}

/// A search that is under way; ends by itself or with this value.
pub struct Search {
    found: Receiver<Found>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Search {
    /// Asks this computer and the network it is in.
    pub fn network() -> std::io::Result<Search> {
        Search::to(vec![(Ipv4Addr::LOCALHOST, DEFAULT_PORT).into(), (Ipv4Addr::BROADCAST, DEFAULT_PORT).into()])
    }

    /// Asks this computer only.
    pub fn here() -> std::io::Result<Search> {
        Search::to(vec![(Ipv4Addr::LOCALHOST, DEFAULT_PORT).into()])
    }

    pub fn to(targets: Vec<SocketAddr>) -> std::io::Result<Search> {
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
        socket.set_broadcast(true)?;
        let socket = Patient::new(socket, Duration::from_millis(50))?;
        let (tx, found) = sync_channel(MAX_FOUND);
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread = std::thread::Builder::new().name("net-search".into()).spawn(move || search(&socket, &targets, &tx, &flag))?;
        Ok(Search { found, stop, thread: Some(thread) })
    }

    pub fn poll(&self) -> Option<Found> {
        self.found.try_recv().ok()
    }

    pub fn running(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn search(socket: &Patient, targets: &[SocketAddr], out: &SyncSender<Found>, stop: &AtomicBool) {
    let nonce = crypto::random_id();
    let question = Packet::Query { version: PROTOCOL, nonce }.write();
    let start = Instant::now();
    let mut asked: Vec<Instant> = Vec::new();
    let mut list = Vec::new();
    let mut buf = [0u8; MAX_PACKET + 1];
    while start.elapsed() < LISTEN && !stop.load(Ordering::Relaxed) {
        if ASK_AT_MS.get(asked.len()).is_some_and(|at| start.elapsed() >= Duration::from_millis(*at)) {
            asked.push(Instant::now());
            for t in targets {
                let _ = socket.send_to(&question, t);
            }
        }
        match socket.recv_from(&mut buf) {
            Ok((n, from)) => {
                let Ok(Packet::Game { version, nonce: echo, id, server, info }) = Packet::read(&buf[..n]) else { continue };
                if echo != nonce {
                    continue;
                }
                // Which of the questions was answered is not known: the last one.
                let ping = asked.last().map_or(0, |t| t.elapsed().as_millis() as u32);
                let info = (version == PROTOCOL).then(|| cleaned(info));
                if note(&mut list, from, server, info, id, ping)
                    && let Some((_, f)) = list.last()
                {
                    let _ = out.try_send(f.clone());
                }
            }
            Err(e) if harmless(&e) => {}
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    #[test]
    fn only_addresses_of_the_own_network_are_local() {
        for ip in ["10.1.2.3", "172.16.0.1", "192.168.178.20", "169.254.3.4", "127.0.0.1", "::1", "fe80::1", "fd00::5", "::ffff:192.168.0.1"] {
            assert!(is_local(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["192.0.2.1", "172.32.0.1", "203.0.113.9", "2001:db8::1", "::ffff:203.0.113.9"] {
            assert!(!is_local(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn a_game_is_listed_once_and_strangers_never() {
        let mut l = Vec::new();
        assert!(note(&mut l, at("127.0.0.1:23600"), Id::default(), None, 7, 1));
        assert!(!note(&mut l, at("192.168.0.5:23600"), Id::default(), None, 7, 1), "same game by another way");
        assert!(!note(&mut l, at("127.0.0.1:23600"), Id::default(), None, 8, 1), "one address, one game");
        assert!(!note(&mut l, at("203.0.113.9:23600"), Id::default(), None, 9, 1));
        for i in 0..1000u16 {
            note(&mut l, at(&format!("10.0.{}.{}:1", i / 200, i % 200 + 1)), Id::default(), None, 100 + u64::from(i), 1);
        }
        assert_eq!(l.len(), MAX_FOUND);
    }

    #[test]
    fn received_texts_are_cleaned() {
        let g = cleaned(GameInfo { server: "\u{202e}".into(), title: "A\u{200b}01  Race".into(), ..Default::default() });
        assert_eq!((g.server.as_str(), g.title.as_str()), ("OpenTMF", "A01 Race"));
    }
}
