//! Sockets and threads around [`Server`] and [`Client`].

use crate::admin::{Admin, MAX_UPLOAD, Refusal, Reply, Request, Role};
use crate::client::{Client, ClientConfig, ClientEvent};
use crate::inputs::InputLog;
use crate::msg::{Reason, ToServer};
use crate::secure::Id;
use crate::server::{Outbox, Server, ServerEvent};
use crate::state::Stamped;
use crate::track::Track;
use crate::wait::Patient;
use crate::{DEFAULT_PORT, MAX_PACKET};
use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, channel, sync_channel};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Received packets waiting for the server; more are dropped.
const INBOX: usize = 2048;
/// Events waiting for the game; a game that leaves so many unread has lost the session.
const EVENTS: usize = 4096;
/// Packets of car states waiting for the game; the rest is dropped (a minimised window reads none).
const STATES: usize = 64;
/// A server address without an answer for this long: try the name's next address.
const NEXT_ADDRESS: Duration = Duration::from_secs(3);

/// Errors that say nothing about this socket: an unreachable former player (Windows reports it on the next call), a
/// packet longer than the buffer.
pub(crate) fn harmless(e: &std::io::Error) -> bool {
    const WSAEMSGSIZE: i32 = 10040;
    matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::ConnectionReset | ErrorKind::ConnectionRefused | ErrorKind::Interrupted)
        || cfg!(windows) && e.raw_os_error() == Some(WSAEMSGSIZE)
}

/// IPv6 and IPv4 on one port. Windows needs a socket for each; elsewhere the IPv6 socket usually takes both.
pub fn bind(port: u16) -> std::io::Result<Vec<UdpSocket>> {
    let v6 = UdpSocket::bind((Ipv6Addr::UNSPECIFIED, port));
    let port = match &v6 {
        Ok(s) => s.local_addr()?.port(),
        Err(_) => port,
    };
    match (v6, UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port))) {
        (Ok(a), Ok(b)) => Ok(vec![a, b]),
        (Ok(a), Err(e)) if e.kind() == ErrorKind::AddrInUse && !cfg!(windows) => Ok(vec![a]),
        (Err(e), _) if e.kind() == ErrorKind::AddrInUse => Err(e),
        (Err(_), Ok(b)) => Ok(vec![b]),
        (_, Err(e)) => Err(e),
    }
}

/// How often is looked whether the public list has to hear something.
const REPORT_TICK_US: u64 = 250_000;
/// The longest wait for the server's thread, which answers within milliseconds unless it writes a file.
const ORDER_WAIT: Duration = Duration::from_secs(10);

enum Order {
    Ask { role: Role, request: Request, back: SyncSender<Reply> },
    Upload { role: Role, track: Result<Track, String>, bytes: Vec<u8>, back: SyncSender<Reply> },
    Code { code: String, back: SyncSender<bool> },
    TrackPath { sha256: String, back: SyncSender<Option<PathBuf>> },
}

/// Orders for the thread a server runs on; see [`desk`].
pub struct Orders(Receiver<Order>);

/// The [`Admin`] of a server on another thread of this program.
#[derive(Clone)]
pub struct Desk(Sender<Order>);

/// The two ends: one for whoever administers, one for [`run_server`].
pub fn desk() -> (Desk, Orders) {
    let (tx, rx) = channel();
    (Desk(tx), Orders(rx))
}

impl Desk {
    fn order<T>(&self, make: impl FnOnce(SyncSender<T>) -> Order) -> Option<T> {
        let (back, answer) = sync_channel(1);
        self.0.send(make(back)).ok()?;
        answer.recv_timeout(ORDER_WAIT).ok()
    }
}

fn gone() -> Reply {
    Reply::error(Refusal::Value, "the server does not run")
}

impl Admin for Desk {
    fn handle(&self, role: Role, request: Request) -> Reply {
        self.order(|back| Order::Ask { role, request, back }).unwrap_or_else(gone)
    }

    fn upload(&self, role: Role, _: &str, bytes: Vec<u8>) -> Reply {
        if role < Role::Admin {
            return Reply::error(Refusal::Role, "not allowed with this role");
        }
        if bytes.len() > MAX_UPLOAD {
            return Reply::error(Refusal::Limit, "too large for a track");
        }
        let track = Track::from_upload(&bytes);
        self.order(|back| Order::Upload { role, track, bytes, back }).unwrap_or_else(gone)
    }

    fn check_code(&self, code: &str) -> bool {
        self.order(|back| Order::Code { code: code.into(), back }).unwrap_or(false)
    }

    fn picture(&self, sha256: &str) -> Option<Vec<u8>> {
        // Read here, not on the server's thread.
        Track::picture(&self.order(|back| Order::TrackPath { sha256: sha256.into(), back })??)
    }
}

/// Runs the server until `stop`; `on_event` is called from this thread.
pub fn run_server(mut server: Server, sockets: Vec<UdpSocket>, stop: &AtomicBool, orders: &Orders, mut on_event: impl FnMut(&Server, ServerEvent)) {
    let (tx, rx) = sync_channel::<(SocketAddr, Vec<u8>)>(INBOX);
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let (tx, done_ref) = (&tx, &done);
        for s in &sockets {
            scope.spawn(move || read_socket(s, tx, done_ref));
        }
        let epoch = Instant::now();
        let mut out: Outbox = Vec::new();
        let mut reporter = server.reporter();
        let mut next_report = 0;
        let (mut received, mut sent) = (0u64, 0u64);
        while !stop.load(Ordering::Relaxed) {
            // A packet ends the wait; an empty server has nothing else to be in time for.
            let mut next = match rx.recv_timeout(Duration::from_millis(if server.is_deserted() { 50 } else { 5 })) {
                Ok(p) => Some(p),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            let now = epoch.elapsed().as_micros() as u64;
            // Not endlessly: a flood must not keep the clock from ticking.
            let mut receive = |(from, bytes): (SocketAddr, Vec<u8>)| match &mut reporter {
                Some(r) if r.is_list(from, &bytes) => r.receive(now, &bytes, server.entry().as_ref(), &mut out),
                _ => server.receive(now, from, &bytes, &mut out),
            };
            for _ in 0..256 {
                let Some(packet) = next else { break };
                received += packet.1.len() as u64;
                receive(packet);
                next = rx.try_recv().ok();
            }
            if let Some(packet) = next {
                received += packet.1.len() as u64;
                receive(packet);
            }
            server.note_traffic(received, sent);
            if let Some(r) = reporter.as_mut().filter(|_| now >= next_report) {
                next_report = now + REPORT_TICK_US;
                r.tick_with(now, server.entry().as_ref(), &sockets, &mut out);
                server.note_standing(r.standing);
            }
            while let Ok(o) = orders.0.try_recv() {
                // Nobody waiting any more is no reason to stop.
                match o {
                    Order::Ask { role, request, back } => drop(back.try_send(server.ask(role, None, request, now))),
                    Order::Upload { role, track, bytes, back } => drop(back.try_send(server.take_upload(role, track, &bytes, now))),
                    Order::Code { code, back } => drop(back.try_send(server.check_code(&code, now))),
                    Order::TrackPath { sha256, back } => drop(back.try_send(server.track_path(&sha256))),
                }
            }
            server.tick(epoch.elapsed().as_micros() as u64, &mut out);
            sent += out.iter().map(|(_, bytes)| bytes.len() as u64).sum::<u64>();
            flush(&sockets, &mut out);
            for e in server.take_events() {
                on_event(&server, e);
            }
        }
        server.shutdown(&mut out);
        flush(&sockets, &mut out);
        done.store(true, Ordering::Relaxed);
    });
}

fn read_socket(s: &UdpSocket, tx: &SyncSender<(SocketAddr, Vec<u8>)>, done: &AtomicBool) {
    let Ok(s) = Patient::new(s, Duration::from_millis(200)) else { return };
    // One byte more than allowed shows a packet that is too long.
    let mut buf = [0u8; MAX_PACKET + 1];
    while !done.load(Ordering::Relaxed) {
        match s.recv_from(&mut buf) {
            Ok((n, from)) => {
                let _ = tx.try_send((from, buf[..n].to_vec()));
            }
            Err(e) if harmless(&e) => {}
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

/// A packet that cannot be sent is a lost packet.
fn flush(sockets: &[UdpSocket], out: &mut Outbox) {
    for (to, bytes) in out.drain(..) {
        let fits = |s: &&UdpSocket| s.local_addr().is_ok_and(|a| a.is_ipv6() == to.is_ipv6());
        if let Some(s) = sockets.iter().find(fits).or(sockets.first()) {
            let _ = s.send_to(&bytes, to);
        }
    }
}

/// A server inside another program (`--host`, the menu); ends with this value.
pub struct ServerHandle {
    stop: Arc<AtomicBool>,
    desk: Desk,
    thread: Option<JoinHandle<()>>,
    pub port: u16,
}

impl ServerHandle {
    /// `sockets`: see [`bind`].
    pub fn spawn(server: Server, sockets: Vec<UdpSocket>, mut on_event: impl FnMut(ServerEvent) + Send + 'static) -> Result<ServerHandle, String> {
        let port = sockets.first().ok_or("no socket")?.local_addr().map_err(|e| e.to_string())?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let (desk, orders) = desk();
        let thread = std::thread::Builder::new()
            .name("net-server".into())
            .spawn(move || run_server(server, sockets, &flag, &orders, |_, e| on_event(e)))
            .map_err(|e| e.to_string())?;
        Ok(ServerHandle { stop, desk, thread: Some(thread), port })
    }

    /// Whoever holds one has to pass the right role: the program itself is the owner.
    pub fn desk(&self) -> Desk {
        self.desk.clone()
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// "host", "host:port", "1.2.3.4:5", "2001:db8::1", "[2001:db8::1]:5"; the port may be left out.
pub fn split_address(text: &str) -> Result<(String, u16), String> {
    let text = text.trim();
    let bad = || format!("'{text}' is no address (host, host:port, [IPv6]:port)");
    let port = |p: &str| p.parse::<u16>().ok().filter(|p| *p != 0).ok_or_else(bad);
    let (host, port) = if let Some(rest) = text.strip_prefix('[') {
        let (host, tail) = rest.split_once(']').ok_or_else(bad)?;
        host.parse::<Ipv6Addr>().map_err(|_| bad())?;
        (host, if tail.is_empty() { DEFAULT_PORT } else { port(tail.strip_prefix(':').ok_or_else(bad)?)? })
    } else if text.parse::<Ipv6Addr>().is_ok() {
        (text, DEFAULT_PORT)
    } else {
        match text.split_once(':') {
            Some((h, p)) => (h, port(p)?),
            None => (text, DEFAULT_PORT),
        }
    };
    let name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':');
    if host.is_empty() || host.len() > 253 || !host.chars().all(name) {
        return Err(bad());
    }
    Ok((host.to_string(), port))
}

enum Cmd {
    State(Stamped),
    Send(ToServer),
    Loose { index: u8, data: Vec<u8> },
    Request(Request),
    Upload(Vec<u8>),
    Finished { run: u16, time_ms: u32, inputs: InputLog },
}

/// Session clock for other threads.
struct SharedClock {
    epoch: Instant,
    /// `i64::MIN` = not known yet.
    offset_us: AtomicI64,
    round_trip_us: AtomicU64,
    /// Bytes here and bytes in all, 32 bits each.
    fetched: AtomicU64,
}

/// A running connection; ends (with a goodbye) with this value.
pub struct ClientHandle {
    cmds: Option<Sender<Cmd>>,
    events: Receiver<ClientEvent>,
    states: Receiver<ClientEvent>,
    clock: Arc<SharedClock>,
    thread: Option<JoinHandle<()>>,
}

impl ClientHandle {
    pub fn connect(address: &str, cfg: ClientConfig) -> Result<ClientHandle, String> {
        let (host, port) = split_address(address)?;
        let clock = Arc::new(SharedClock { epoch: Instant::now(), offset_us: AtomicI64::new(i64::MIN), round_trip_us: AtomicU64::new(0), fetched: AtomicU64::new(0) });
        let (cmds, todo) = channel();
        let (out, events) = sync_channel(EVENTS);
        let (out_states, states) = sync_channel(STATES);
        let shared = clock.clone();
        let thread = std::thread::Builder::new()
            .name("net-client".into())
            .spawn(move || run_client(&host, port, cfg, &shared, &todo, (&out, &out_states)))
            .map_err(|e| e.to_string())?;
        Ok(ClientHandle { cmds: Some(cmds), events, states, clock, thread: Some(thread) })
    }

    fn cmd(&self, c: Cmd) {
        if let Some(tx) = &self.cmds {
            let _ = tx.send(c);
        }
    }

    pub fn state(&self, s: Stamped) {
        self.cmd(Cmd::State(s));
    }

    pub fn send(&self, m: ToServer) {
        self.cmd(Cmd::Send(m));
    }

    /// A message of a mode that may get lost.
    pub fn send_loose(&self, index: u8, data: Vec<u8>) {
        self.cmd(Cmd::Loose { index, data });
    }

    /// Answered by [`ClientEvent::Reply`], in order.
    pub fn request(&self, r: Request) {
        self.cmd(Cmd::Request(r));
    }

    /// A track for the server; answered like a request.
    pub fn upload(&self, bytes: Vec<u8>) {
        self.cmd(Cmd::Upload(bytes));
    }

    /// How much of a track file has arrived, `None` = none is coming.
    pub fn fetched(&self) -> Option<(u32, u32)> {
        let v = self.clock.fetched.load(Ordering::Relaxed);
        (v != 0).then_some(((v >> 32) as u32, v as u32))
    }

    pub fn finished(&self, run: u16, time_ms: u32, inputs: InputLog) {
        self.cmd(Cmd::Finished { run, time_ms, inputs });
    }

    pub fn poll(&self) -> Option<ClientEvent> {
        self.events.try_recv().or_else(|_| self.states.try_recv()).ok()
    }

    /// The next event but states, `None` at `end` or when the connection is over and all is read.
    fn wait(&self, end: Instant) -> Option<ClientEvent> {
        self.events.recv_timeout(end.saturating_duration_since(Instant::now())).ok()
    }

    /// Session time in ms at `t`; `None` until the clock is known.
    pub fn session_ms(&self, t: Instant) -> Option<f64> {
        let offset = Some(self.clock.offset_us.load(Ordering::Relaxed)).filter(|o| *o != i64::MIN)?;
        let local = t.saturating_duration_since(self.clock.epoch).as_micros() as i64;
        Some((local + offset).max(0) as f64 / 1000.0)
    }

    pub fn instant_of(&self, session_ms: u64) -> Option<Instant> {
        let offset = Some(self.clock.offset_us.load(Ordering::Relaxed)).filter(|o| *o != i64::MIN)?;
        let local = i64::try_from(session_ms).ok()?.checked_mul(1000)?.checked_sub(offset)?;
        self.clock.epoch.checked_add(Duration::from_micros(u64::try_from(local).ok()?))
    }

    pub fn round_trip(&self) -> Duration {
        Duration::from_micros(self.clock.round_trip_us.load(Ordering::Relaxed))
    }
}

impl Drop for ClientHandle {
    fn drop(&mut self) {
        self.cmds = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The way to a server somewhere else for whoever administers it: the launcher and the command line. Takes no place
/// among the players.
pub struct RemoteAdmin {
    link: ClientHandle,
    pub server: Id,
    pub role: Role,
}

/// Longer than an attempt to connect lasts.
const CONNECT_WAIT: Duration = Duration::from_secs(35);
const ANSWER_WAIT: Duration = Duration::from_secs(15);
/// Without any progress.
const UPLOAD_WAIT: Duration = Duration::from_secs(300);

impl RemoteAdmin {
    /// `code`: the one-time code of a server that has no owner yet, or that its owner made for this. Keep
    /// [`RemoteAdmin::server`] and pass it as [`ClientConfig::server`] next time.
    pub fn connect(address: &str, cfg: ClientConfig, code: Option<&str>) -> Result<RemoteAdmin, String> {
        let link = ClientHandle::connect(address, ClientConfig { desk: true, ..cfg })?;
        let end = Instant::now() + CONNECT_WAIT;
        let joined = loop {
            match link.wait(end) {
                Some(ClientEvent::Connected(j)) => break j,
                Some(ClientEvent::Closed(r)) => return Err(r.text().into()),
                Some(_) => {}
                None => return Err(Reason::Timeout.text().into()),
            }
        };
        let mut admin = RemoteAdmin { link, server: joined.server_key, role: joined.role };
        if let Some(code) = code {
            match admin.call(&Request::Pair { code: code.into() })? {
                Reply::Done => admin.role = Role::Owner,
                Reply::Error { text, .. } => return Err(text),
                _ => return Err("unexpected answer".into()),
            }
        }
        if admin.role < Role::Admin { Err("this key may not administer the server".into()) } else { Ok(admin) }
    }

    /// `Err`: the connection; a refusal of the server is a [`Reply::Error`].
    pub fn call(&self, r: &Request) -> Result<Reply, String> {
        self.link.request(r.clone());
        self.answer(matches!(r, Request::Lobby), ANSWER_WAIT)
    }

    pub fn upload(&self, bytes: Vec<u8>) -> Result<Reply, String> {
        self.link.upload(bytes);
        self.answer(false, UPLOAD_WAIT)
    }

    fn answer(&self, lobby: bool, wait: Duration) -> Result<Reply, String> {
        let end = Instant::now() + wait;
        loop {
            match self.link.wait(end) {
                // The lobby also comes by itself.
                Some(ClientEvent::Reply(Reply::Lobby { .. })) if !lobby => {}
                Some(ClientEvent::Reply(r)) => return Ok(r),
                Some(ClientEvent::Closed(r)) => return Err(r.text().into()),
                Some(_) => {}
                None => return Err(Reason::Timeout.text().into()),
            }
        }
    }
}

fn open_socket(to: SocketAddr) -> std::io::Result<Patient> {
    let any: IpAddr = if to.is_ipv6() { Ipv6Addr::UNSPECIFIED.into() } else { Ipv4Addr::UNSPECIFIED.into() };
    let s = UdpSocket::bind((any, 0))?;
    // The system then only hands on packets of this server.
    s.connect(to)?;
    Patient::new(s, Duration::from_millis(4))
}

fn run_client(host: &str, port: u16, cfg: ClientConfig, clock: &SharedClock, todo: &Receiver<Cmd>, (events, states): (&SyncSender<ClientEvent>, &SyncSender<ClientEvent>)) {
    let now = || clock.epoch.elapsed().as_micros() as u64;
    let addresses: Vec<SocketAddr> = (host, port).to_socket_addrs().map(|a| a.take(8).collect()).unwrap_or_default();
    let mut sockets = addresses.into_iter().filter_map(|a| open_socket(a).ok()).collect::<Vec<_>>().into_iter();
    let Some(mut socket) = sockets.next() else {
        let _ = events.try_send(ClientEvent::Closed(Reason::Timeout));
        return;
    };
    let mut client = Client::new(cfg, now());
    let mut tried = Instant::now();
    let mut buf = [0u8; MAX_PACKET + 1];
    let mut out = Vec::new();
    let mut refused = false;
    loop {
        match socket.recv(&mut buf) {
            Ok(n) => client.receive(now(), &buf[..n]),
            Err(e) if e.kind() == ErrorKind::ConnectionReset || e.kind() == ErrorKind::ConnectionRefused => std::thread::sleep(Duration::from_millis(4)),
            Err(e) if harmless(&e) => {}
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
        loop {
            match todo.try_recv() {
                Ok(Cmd::State(s)) => client.set_state(s),
                Ok(Cmd::Send(m)) => client.send(&m),
                Ok(Cmd::Loose { index, data }) => client.send_loose(index, data),
                Ok(Cmd::Request(r)) => refused |= !client.request(&r),
                Ok(Cmd::Upload(b)) => refused |= !client.upload(b),
                Ok(Cmd::Finished { run, time_ms, inputs }) => client.finished(run, time_ms, inputs.encode().unwrap_or_default()),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    if let Some(bye) = client.leave() {
                        let _ = socket.send(&bye);
                    }
                    return;
                }
            }
        }
        if !client.answered()
            && tried.elapsed() > NEXT_ADDRESS
            && let Some(s) = sockets.next()
        {
            (socket, tried) = (s, Instant::now());
        }
        client.tick(now(), &mut out);
        for p in out.drain(..) {
            let _ = socket.send(&p);
        }
        clock.offset_us.store(client.clock().offset_us().unwrap_or(i64::MIN), Ordering::Relaxed);
        clock.round_trip_us.store(client.clock().round_trip_us().unwrap_or(0), Ordering::Relaxed);
        clock.fetched.store(client.fetched().map_or(0, |(got, all)| (got as u64) << 32 | all as u64), Ordering::Relaxed);
        if std::mem::take(&mut refused) && events.try_send(ClientEvent::Reply(Reply::error(Refusal::Limit, "too many requests"))).is_err() {
            return;
        }
        for e in client.take_events() {
            // Replaced by newer ones; anything else must not get lost.
            if e.is_fleeting() {
                let _ = states.try_send(e);
            } else if events.try_send(e).is_err() {
                return;
            }
        }
        if client.is_closed() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_with_and_without_port() {
        let ok = |s: &str| split_address(s).unwrap();
        assert_eq!(ok("192.168.1.5"), ("192.168.1.5".into(), DEFAULT_PORT));
        assert_eq!(ok("my-pc.local:4000"), ("my-pc.local".into(), 4000));
        assert_eq!(ok("2001:db8::1"), ("2001:db8::1".into(), DEFAULT_PORT));
        assert_eq!(ok(" [::1]:99 "), ("::1".into(), 99));
        for bad in ["", ":5", "a:0", "a:b", "a:70000", "[::1", "[::1]5", "[x]:5", "a b", "http://x"] {
            assert!(split_address(bad).is_err(), "{bad}");
        }
    }
}
