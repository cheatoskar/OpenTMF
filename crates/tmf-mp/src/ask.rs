//! Asking servers whose address is known how they are doing: name, players, game, ping. Unlike [`crate::lan`] this goes
//! to single addresses anywhere; a server outside the own network only answers when its owner shows it publicly.
//! Question and answer are not signed: what comes back is for looking at, joining proves the key.

use crate::invite::Invite;
use crate::lan::cleaned;
use crate::msg::{GameInfo, Packet};
use crate::secure::Id;
use crate::udp::harmless;
use crate::wait::Patient;
use crate::{MAX_PACKET, PROTOCOL, crypto};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::{Duration, Instant};

/// Servers asked at once; more are left out.
pub const MAX_ASKED: usize = 200;
const ASK_AFTER: [Duration; 3] = [Duration::ZERO, Duration::from_millis(500), Duration::from_millis(1300)];
const WAIT: Duration = Duration::from_millis(2500);
/// Names of a slow name server included.
const LONGEST: Duration = Duration::from_secs(10);
/// Questions sent per round, so that a long list does not fill the line at once.
const BURST: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    /// Place in the list that was asked.
    pub index: usize,
    /// The server's key as it says.
    pub server: Id,
    /// `None`: another OpenTMF version.
    pub info: Option<GameInfo>,
    pub ping_ms: u32,
}

struct Target {
    index: usize,
    addr: SocketAddr,
    key: Option<Id>,
    since: Instant,
    /// Number and time of every question, so that the ping belongs to the right one.
    asked: Vec<(u64, Instant)>,
    done: bool,
}

/// Questions that are under way; ends by itself. Dropping it does not wait: a name server may take its time.
pub struct Asked {
    answers: Receiver<Answer>,
    stop: Arc<AtomicBool>,
    over: Arc<AtomicBool>,
}

impl Asked {
    pub fn start(list: Vec<Invite>) -> std::io::Result<Asked> {
        let (tx, answers) = sync_channel(MAX_ASKED);
        let (found, addresses) = sync_channel(MAX_ASKED);
        let (stop, over) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let quiet = stop.clone();
        std::thread::Builder::new().name("net-names".into()).spawn(move || {
            // Plain addresses first, they need nobody.
            let (plain, names): (Vec<_>, Vec<_>) = list.into_iter().take(MAX_ASKED).enumerate().partition(|(_, i)| i.host.parse::<std::net::IpAddr>().is_ok());
            for (index, i) in plain.into_iter().chain(names) {
                if quiet.load(Ordering::Relaxed) {
                    return;
                }
                if let Some(addr) = resolve(&i)
                    && found.send((index, addr, i.server)).is_err()
                {
                    return;
                }
            }
        })?;
        let v4 = Patient::new(UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?, Duration::from_millis(5))?;
        let v6 = UdpSocket::bind((Ipv6Addr::UNSPECIFIED, 0)).and_then(|s| Patient::new(s, Duration::ZERO)).ok();
        let (flag, end) = (stop.clone(), over.clone());
        std::thread::Builder::new().name("net-ask".into()).spawn(move || {
            run(&v4, v6.as_ref(), &addresses, &tx, &flag);
            end.store(true, Ordering::Release);
        })?;
        Ok(Asked { answers, stop, over })
    }

    pub fn poll(&self) -> Option<Answer> {
        self.answers.try_recv().ok()
    }

    pub fn running(&self) -> bool {
        !self.over.load(Ordering::Acquire)
    }
}

impl Drop for Asked {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub(crate) fn resolve(i: &Invite) -> Option<SocketAddr> {
    let all: Vec<SocketAddr> = (i.host.as_str(), i.port).to_socket_addrs().ok()?.collect();
    all.iter().find(|a| a.is_ipv4()).or(all.first()).copied()
}

/// The question an answer belongs to; only the address that was asked may answer, and only the server that was meant.
/// `server`: `None` from another version, which does not say it.
fn take(targets: &mut [Target], from: SocketAddr, nonce: u64, server: Option<Id>, now: Instant) -> Option<(usize, u32)> {
    let t = targets.iter_mut().find(|t| !t.done && t.asked.iter().any(|(n, _)| *n == nonce))?;
    if t.addr != from || t.key.is_some_and(|k| server.is_some_and(|s| s != k)) {
        return None;
    }
    let at = t.asked.iter().find(|(n, _)| *n == nonce)?.1;
    t.done = true;
    Some((t.index, now.saturating_duration_since(at).as_millis().min(9999) as u32))
}

fn run(v4: &Patient, v6: Option<&Patient>, addresses: &Receiver<(usize, SocketAddr, Option<Id>)>, out: &SyncSender<Answer>, stop: &AtomicBool) {
    let start = Instant::now();
    let mut targets: Vec<Target> = Vec::new();
    let mut names_done = false;
    let mut buf = [0u8; MAX_PACKET + 1];
    while start.elapsed() < LONGEST && !stop.load(Ordering::Relaxed) {
        while !names_done {
            match addresses.try_recv() {
                Ok((index, addr, key)) => targets.push(Target { index, addr, key, since: Instant::now(), asked: Vec::new(), done: false }),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => names_done = true,
            }
        }
        if names_done && targets.iter().all(|t| t.done || t.since.elapsed() > WAIT) {
            return;
        }
        let due = |t: &&mut Target| !t.done && ASK_AFTER.get(t.asked.len()).is_some_and(|d| t.since.elapsed() >= *d);
        for t in targets.iter_mut().filter(due).take(BURST) {
            let nonce = crypto::random_id();
            t.asked.push((nonce, Instant::now()));
            let socket = if t.addr.is_ipv4() { Some(v4) } else { v6 };
            if let Some(s) = socket {
                let _ = s.send_to(&Packet::Query { version: PROTOCOL, nonce }.write(), t.addr);
            }
        }
        for s in std::iter::once(v4).chain(v6) {
            match s.recv_from(&mut buf) {
                Ok((n, from)) => {
                    let Ok(Packet::Game { version, nonce, server, info, .. }) = Packet::read(&buf[..n]) else { continue };
                    if let Some((index, ping_ms)) = take(&mut targets, from, nonce, (version == PROTOCOL).then_some(server), Instant::now()) {
                        let _ = out.try_send(Answer { index, server, info: (version == PROTOCOL).then(|| cleaned(info)), ping_ms });
                    }
                }
                Err(e) if harmless(&e) => {}
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_server_that_was_asked_can_answer() {
        let (good, other): (SocketAddr, SocketAddr) = ("192.0.2.1:5".parse().unwrap(), "192.0.2.2:5".parse().unwrap());
        let now = Instant::now();
        let mut t = vec![Target { index: 3, addr: good, key: Some(Id([1; 32])), since: now, asked: vec![(7, now), (8, now)], done: false }];
        let key = |n| Some(Id([n; 32]));
        assert_eq!(take(&mut t, good, 9, key(1), now), None, "never asked");
        assert_eq!(take(&mut t, other, 7, key(1), now), None, "another address");
        assert_eq!(take(&mut t, good, 7, key(2), now), None, "another server than the invitation says");
        assert_eq!(take(&mut t, good, 8, None, now + Duration::from_millis(30)), Some((3, 30)));
        assert_eq!(take(&mut t, good, 7, key(1), now), None, "one answer is enough");
    }

    /// Everything on this computer: one socket plays the server and also sends rubbish.
    #[test]
    fn asks_an_address_and_survives_rubbish() {
        let server = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        server.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let port = server.local_addr().unwrap().port();
        let silent = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let to = |port| Invite { host: "127.0.0.1".into(), port, server: None };
        let asked = Asked::start(vec![to(silent.local_addr().unwrap().port()), to(port)]).unwrap();
        let mut buf = [0u8; MAX_PACKET];
        let (n, from) = server.recv_from(&mut buf).unwrap();
        let Ok(Packet::Query { nonce, .. }) = Packet::read(&buf[..n]) else { panic!("no question") };
        for bad in [&[][..], &[9][..], &[255; 600][..], &buf[..n]] {
            server.send_to(bad, from).unwrap();
        }
        let info = GameInfo { players: 3, max_players: 8, server: "Test\u{202e}".into(), ..Default::default() };
        let answer = Packet::Game { version: PROTOCOL, nonce, id: 1, server: Id([5; 32]), info }.write();
        for cut in 0..answer.len() {
            server.send_to(&answer[..cut], from).unwrap();
        }
        server.send_to(&answer, from).unwrap();
        let start = Instant::now();
        let got = loop {
            if let Some(a) = asked.poll() {
                break a;
            }
            assert!(start.elapsed() < Duration::from_secs(5), "no answer");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!((got.index, got.server), (1, Id([5; 32])));
        assert_eq!(got.info.map(|i| (i.players, i.server)), Some((3, "Test".into())));
    }
}
