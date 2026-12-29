//! The public list of servers: what a server tells it, and how a player reads it. The list itself is the program
//! `opentmf-list`; it keeps nothing but the servers of the last minutes.
//!
//! A server reports from its game port, in two steps: the list first sends a number back to the address the packet came
//! from, so that nobody can report another one's address, and no answer is ever longer than the question. The report is
//! a Noise handshake (IK), which proves the server's key, and to the server the list's. Then the list asks the server
//! from another port, as a player would: who cannot be reached is not listed.
//!
//! A player gets the list over TCP, inside a Noise channel (NK) that only the holder of the list's key can open: the
//! key is part of the list's address, so neither the way there nor another machine can change the list.

use crate::addresses::is_public;
use crate::crypto::{self, Hash};
use crate::flow::Mode;
use crate::game::Modes;
use crate::invite::Invite;
use crate::msg::{GameInfo, MAX_TITLE_BYTES, Packet};
use crate::name::{self, MAX_NAME_BYTES};
use crate::secure::{Id, Identity};
use crate::wait::Timed;
use crate::wire::{Reader, Wire, WireError, Writer};
use crate::{MAX_PLAYERS, PROTOCOL};
use snow::{Builder, HandshakeState};
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::mpsc::{Receiver, TryRecvError, channel, sync_channel};
use std::time::Duration;

/// The list asked unless another one is set, as "name#key". It comes from `OPENTMF_LIST` while building, so that it stands
/// in the released programs and not in the source code; without that there is none.
pub const DEFAULT_LIST: &str = match option_env!("OPENTMF_LIST") {
    Some(l) => l,
    None => "",
};
pub const DEFAULT_PORT: u16 = 23610;
/// Servers in the list.
pub const MAX_LISTED: usize = 1000;
/// The longest list.
const MAX_BODY: usize = 512 * 1024;

const MAGIC: [u8; 4] = *b"OTML";
const VERSION: u16 = 1;
/// Length of the first question; every answer is shorter.
pub const KNOCK_BYTES: usize = 320;
const IK: &str = "Noise_IK_25519_ChaChaPoly_SHA256";
const NK: &str = "Noise_NK_25519_ChaChaPoly_SHA256";
/// Key and tag of an empty first message (NK), and of its answer.
const NK_BYTES: usize = 48;
const NOISE_MAX: usize = 65_535;
const CHUNK: usize = 16 * 1024;

const SECOND: u64 = 1_000_000;
/// A server reports so often, and is forgotten after the longer time.
const REPORT_EVERY_US: u64 = 60 * SECOND;
pub const FORGET_US: u64 = 180 * SECOND;
/// The list has just asked back; the answer is known after this time.
const CHECK_AGAIN_US: u64 = 6 * SECOND;
const WAIT_US: u64 = 2 * SECOND;
const TRIES: u8 = 3;

/// What a server says about itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    /// [`PROTOCOL`] of the server.
    pub version: u16,
    pub info: GameInfo,
    /// Additions of the game that is played.
    pub modes: Modes,
}

impl Entry {
    fn write(&self, w: &mut Writer) {
        let bits = Modes::NAMES.iter().enumerate().fold(0, |b, (i, n)| b | u8::from(self.modes.has(n)) << i);
        let g = &self.info;
        w.u16(self.version).u16(g.physics).u8(g.players).u8(g.max_players).u8(g.mode as u8).flag(g.password).u8(bits);
        w.text(&g.server, MAX_NAME_BYTES).text(&g.title, MAX_TITLE_BYTES);
    }

    fn read(r: &mut Reader) -> Wire<Entry> {
        let (version, physics) = (r.u16()?, r.u16()?);
        let (players, max_players) = (r.u8()?, r.u8()?);
        if usize::from(max_players) > MAX_PLAYERS || players > max_players {
            return Err(WireError::Range);
        }
        let mode = Mode::from_code(r.u8()?).ok_or(WireError::Range)?;
        let password = r.flag()?;
        let bits = r.u8()?;
        if bits >> Modes::NAMES.len() != 0 {
            return Err(WireError::Range);
        }
        let names = Modes::NAMES.into_iter().enumerate().filter(|(i, _)| bits >> i & 1 == 1).map(|(_, n)| n);
        let modes = Modes::named(names).map_err(|_| WireError::Range)?;
        let (server, title) = (r.text(MAX_NAME_BYTES)?, r.text(MAX_TITLE_BYTES)?);
        let server = name::clean(&server).ok_or(WireError::Text)?;
        Ok(Entry { version, info: GameInfo { players, max_players, mode, password, server, title: name::clean_title(&title), physics }, modes })
    }
}

/// A server of the list.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub addr: SocketAddr,
    pub server: Id,
    pub entry: Entry,
}

impl Row {
    pub fn invite(&self) -> Invite {
        Invite { host: self.addr.ip().to_canonical().to_string(), port: self.addr.port(), server: Some(self.server) }
    }
}

pub fn write_rows<'a>(rows: impl Iterator<Item = &'a Row>) -> Vec<u8> {
    let mut all = Writer::new();
    let mut n = 0u16;
    for r in rows.take(MAX_LISTED) {
        n += 1;
        let mut w = Writer::new();
        match r.addr.ip().to_canonical() {
            IpAddr::V4(a) => w.u8(4).bytes(&a.octets()),
            IpAddr::V6(a) => w.u8(6).bytes(&a.octets()),
        };
        w.u16(r.addr.port()).bytes(&r.server.0);
        r.entry.write(&mut w);
        all.u16(w.buf.len() as u16).bytes(&w.buf);
    }
    [&n.to_le_bytes()[..], &all.buf].concat()
}

fn read_row(r: &mut Reader) -> Wire<Row> {
    let ip: IpAddr = match r.u8()? {
        4 => r.array::<4>()?.into(),
        6 => r.array::<16>()?.into(),
        _ => return Err(WireError::Kind),
    };
    Ok(Row { addr: (ip, r.u16()?).into(), server: Id(r.array()?), entry: Entry::read(r)? })
}

/// A row that cannot be read, of a newer version say, is left out: one server must not empty the list for everybody.
pub fn read_rows(buf: &[u8]) -> Wire<Vec<Row>> {
    let mut r = Reader::new(buf);
    let n = usize::from(r.u16()?);
    if n > MAX_LISTED {
        return Err(WireError::Range);
    }
    let mut rows = Vec::new();
    for _ in 0..n {
        let length = usize::from(r.u16()?);
        rows.extend(read_row(&mut Reader::new(r.bytes(length)?)).ok());
    }
    r.end()?;
    Ok(rows)
}

/// What the list says to a report.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Standing {
    /// Nothing is reported.
    #[default]
    Off,
    /// The list is finding out whether players can reach the server.
    Checking,
    Listed,
    /// Players cannot reach the server: its port is closed.
    Unreachable,
    /// Too many servers in the list or from one address, or shut out by whoever runs the list.
    Refused,
    /// Not the list's word: it does not answer.
    Silent,
}

impl Standing {
    pub const ALL: [Standing; 6] = [Standing::Off, Standing::Checking, Standing::Listed, Standing::Unreachable, Standing::Refused, Standing::Silent];

    fn from_code(c: u8) -> Option<Standing> {
        Standing::ALL.into_iter().find(|s| *s as u8 == c)
    }

    /// For [`crate::admin::Status::listed`].
    pub fn name(self) -> &'static str {
        ["off", "checking", "listed", "unreachable", "refused", "silent"][self as usize]
    }
}

fn prologue(nonce: u64, stamp: u64) -> Vec<u8> {
    let mut w = Writer::new();
    w.bytes(b"OpenTMF list").u16(VERSION).u64(nonce).u64(stamp);
    w.buf
}

fn noise<'a>(pattern: &str, prologue: &'a [u8]) -> Option<Builder<'a>> {
    Builder::new(pattern.parse().ok()?).prologue(prologue).ok()
}

fn step(h: &mut HandshakeState, message: &[u8]) -> Option<Vec<u8>> {
    let mut buf = vec![0; message.len()];
    let n = h.read_message(message, &mut buf).ok()?;
    buf.truncate(n);
    Some(buf)
}

fn say(h: &mut HandshakeState, payload: &[u8]) -> Option<Vec<u8>> {
    let mut buf = vec![0; payload.len() + 256];
    let n = h.write_message(payload, &mut buf).ok()?;
    buf.truncate(n);
    Some(buf)
}

/// A packet between a server and the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Talk<'a> {
    Knock { nonce: u64 },
    Cookie { nonce: u64, stamp: u64, token: [u8; 16] },
    /// `sealed`: first handshake message with the [`Entry`], or with nothing to be taken off the list.
    Report { nonce: u64, stamp: u64, token: [u8; 16], sealed: &'a [u8] },
    Receipt { nonce: u64, sealed: &'a [u8] },
}

impl Talk<'_> {
    pub fn read(buf: &[u8]) -> Wire<Talk<'_>> {
        let mut r = Reader::new(buf);
        if r.array::<4>()? != MAGIC || r.u16()? != VERSION {
            return Err(WireError::Kind);
        }
        let t = match r.u8()? {
            1 if buf.len() == KNOCK_BYTES => {
                let nonce = r.u64()?;
                r.rest();
                Talk::Knock { nonce }
            }
            2 => Talk::Cookie { nonce: r.u64()?, stamp: r.u64()?, token: r.array()? },
            3 => Talk::Report { nonce: r.u64()?, stamp: r.u64()?, token: r.array()?, sealed: r.rest() },
            4 => Talk::Receipt { nonce: r.u64()?, sealed: r.rest() },
            _ => return Err(WireError::Kind),
        };
        r.end()?;
        Ok(t)
    }

    pub fn write(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.bytes(&MAGIC).u16(VERSION);
        match self {
            Talk::Knock { nonce } => {
                w.u8(1).u64(*nonce);
                w.buf.resize(KNOCK_BYTES, 0);
            }
            Talk::Cookie { nonce, stamp, token } => {
                w.u8(2).u64(*nonce).u64(*stamp).bytes(token);
            }
            Talk::Report { nonce, stamp, token, sealed } => {
                w.u8(3).u64(*nonce).u64(*stamp).bytes(token).bytes(sealed);
            }
            Talk::Receipt { nonce, sealed } => {
                w.u8(4).u64(*nonce).bytes(sealed);
            }
        }
        w.buf
    }
}

// ------------------------------------------------------------------------------------------------ the list's side

/// Opens a report: the server's key, now proven, and what it says; `None` in the entry: take me off.
pub struct Opened {
    pub server: Id,
    pub entry: Option<Entry>,
    hands: HandshakeState,
}

impl Opened {
    pub fn read(me: &Identity, nonce: u64, stamp: u64, sealed: &[u8]) -> Option<Opened> {
        let p = prologue(nonce, stamp);
        let mut hands = noise(IK, &p)?.local_private_key(&me.secret()[..]).ok()?.build_responder().ok()?;
        let payload = step(&mut hands, sealed)?;
        let server = Id(hands.get_remote_static()?.try_into().ok()?);
        let entry = if payload.is_empty() {
            None
        } else {
            let mut r = Reader::new(&payload);
            let e = Entry::read(&mut r).ok()?;
            r.end().ok()?;
            Some(e)
        };
        Some(Opened { server, entry, hands })
    }

    pub fn answer(mut self, nonce: u64, s: Standing) -> Option<Vec<u8>> {
        let sealed = say(&mut self.hands, &[s as u8])?;
        Some(Talk::Receipt { nonce, sealed: &sealed }.write())
    }
}

/// Number for the address check: only who gets packets at `addr` learns it.
pub fn cookie(secret: &Hash, addr: SocketAddr, nonce: u64, stamp: u64) -> [u8; 16] {
    let ip = match addr.ip().to_canonical() {
        IpAddr::V4(a) => a.to_ipv6_mapped().octets(),
        IpAddr::V6(a) => a.octets(),
    };
    let full = crypto::hmac(secret, &[&ip, &addr.port().to_le_bytes(), &nonce.to_le_bytes(), &stamp.to_le_bytes()]);
    let mut t = [0; 16];
    t.copy_from_slice(&full[..16]);
    t
}

/// Sends `body` ([`write_rows`]) to a player who has connected. `stream` needs its time limits set.
pub fn serve(stream: &mut (impl Read + Write), me: &Identity, body: &[u8]) -> Result<(), String> {
    let io = |e: std::io::Error| e.to_string();
    let mut first = [0; 6 + NK_BYTES];
    stream.read_exact(&mut first).map_err(io)?;
    if first[..4] != MAGIC || first[4..6] != VERSION.to_le_bytes() {
        return Err("not a question for the list".into());
    }
    let p = prologue(0, 0);
    let build = || noise(NK, &p)?.local_private_key(&me.secret()[..]).ok()?.build_responder().ok();
    let mut h = build().ok_or("no handshake")?;
    step(&mut h, &first[6..]).ok_or("damaged question")?;
    let length = u32::try_from(body.len()).map_err(|_| "list too long")?;
    let answer = say(&mut h, &length.to_le_bytes()).ok_or("no handshake")?;
    let mut t = h.into_transport_mode().map_err(|e| e.to_string())?;
    let mut out = answer;
    let mut buf = vec![0; CHUNK + 16];
    for part in body.chunks(CHUNK) {
        let n = t.write_message(part, &mut buf).map_err(|e| e.to_string())?;
        out.extend((n as u16).to_le_bytes());
        out.extend(&buf[..n]);
    }
    stream.write_all(&out).and_then(|()| stream.flush()).map_err(io)
}

// ---------------------------------------------------------------------------------------------- the player's side

/// Reads the list. `list`: its address with its key.
pub fn fetch(stream: &mut (impl Read + Write), key: Id) -> Result<Vec<Row>, String> {
    let io = |e: std::io::Error| e.to_string();
    let p = prologue(0, 0);
    let build = || noise(NK, &p)?.remote_public_key(&key.0).ok()?.build_initiator().ok();
    let mut h = build().ok_or("the list's key is damaged")?;
    let hello = say(&mut h, &[]).ok_or("no handshake")?;
    let mut first = MAGIC.to_vec();
    first.extend(VERSION.to_le_bytes());
    first.extend(hello);
    stream.write_all(&first).and_then(|()| stream.flush()).map_err(io)?;
    let mut answer = [0; NK_BYTES + 4];
    stream.read_exact(&mut answer).map_err(io)?;
    let length = step(&mut h, &answer).and_then(|l| Some(u32::from_le_bytes(l.try_into().ok()?))).ok_or("this is not the list that was meant")? as usize;
    if length > MAX_BODY {
        return Err("the list is too long".into());
    }
    let mut t = h.into_transport_mode().map_err(|e| e.to_string())?;
    let mut body = Vec::new();
    let mut buf = vec![0; NOISE_MAX];
    while body.len() < length {
        let mut n = [0; 2];
        stream.read_exact(&mut n).map_err(io)?;
        let mut part = vec![0; usize::from(u16::from_le_bytes(n))];
        stream.read_exact(&mut part).map_err(io)?;
        let n = t.read_message(&part, &mut buf).map_err(|_| "the list was damaged on the way")?;
        if n == 0 {
            return Err("the list was damaged on the way".into());
        }
        body.extend(&buf[..n]);
    }
    if body.len() != length {
        return Err("the list was damaged on the way".into());
    }
    read_rows(&body).map_err(|_| "the list is not readable".into())
}

/// Limit for each step of the connection.
const STEP: Duration = Duration::from_secs(4);
/// Limit for all of it; whoever sends byte by byte does not hold the page up.
const LONGEST: Duration = Duration::from_secs(12);

/// [`serve`] or [`fetch`] over TCP with all time limits.
pub fn limited(stream: TcpStream) -> std::io::Result<Timed> {
    Timed::new(stream, std::time::Instant::now() + LONGEST, STEP)
}

/// Address of a list, "name#key" or "name:port#key"; `None` when it is empty.
pub fn parse_list(text: &str) -> Result<Option<Invite>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let mut list = Invite::parse(text)?;
    if list.server.is_none() {
        return Err("the address of the list lacks its key".into());
    }
    // Without a port: the one of the list, not of a game.
    if list.port == crate::DEFAULT_PORT {
        list.port = DEFAULT_PORT;
    }
    Ok(Some(list))
}

/// A question to the list that is under way.
pub struct Ask(Receiver<Result<Vec<Row>, String>>);

impl Ask {
    pub fn start(list: Invite) -> std::io::Result<Ask> {
        let (tx, rx) = sync_channel(1);
        // Not joined: a name server may take longer than the page is open.
        std::thread::Builder::new().name("net-list".into()).spawn(move || drop(tx.send(ask(&list))))?;
        Ok(Ask(rx))
    }

    /// `None`: not yet.
    pub fn poll(&self) -> Option<Result<Vec<Row>, String>> {
        match self.0.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("the question was lost".into())),
        }
    }
}

fn ask(list: &Invite) -> Result<Vec<Row>, String> {
    let key = list.server.ok_or("the address of the list lacks its key")?;
    let addresses = (list.host.as_str(), list.port).to_socket_addrs().map_err(|e| e.to_string())?;
    let mut last = "the list has no address".to_string();
    for a in addresses.take(4) {
        match TcpStream::connect_timeout(&a, STEP) {
            Ok(s) => {
                let mut rows = fetch(&mut limited(s).map_err(|e| e.to_string())?, key)?;
                // A list on the internet has no business naming machines of this network.
                rows.retain(|r| is_public(r.addr.ip()) || !is_public(a.ip()));
                return Ok(rows);
            }
            Err(e) => last = e.to_string(),
        }
    }
    Err(last)
}

// ---------------------------------------------------------------------------------------------- the server's side

enum Phase {
    /// Until then nothing is to be done.
    Rest { until: u64 },
    Knocked { nonce: u64, at: u64, tries: u8 },
    Reported { nonce: u64, packet: Vec<u8>, hands: Box<HandshakeState>, at: u64, tries: u8, gone: bool },
}

/// Keeps a server in the list as long as it wants to be there. Sends from the game port, so that the list sees the
/// address players have to use. No sockets, no clock.
pub struct Reporter {
    me: Identity,
    list: Invite,
    addr: Option<SocketAddr>,
    names: Option<Receiver<Option<SocketAddr>>>,
    ask_name_at: u64,
    phase: Phase,
    /// The list knows this server, it has to be told when that ends.
    known: bool,
    pub standing: Standing,
}

/// A server may move to another address.
const NAME_EVERY_US: u64 = 600 * SECOND;

/// Which kinds of address the sockets of a server can send to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Reach {
    v4: bool,
    v6: bool,
    /// No socket for IPv4, but the one for IPv6 takes it too ([`crate::udp::bind`]); such addresses are written as IPv6 ones.
    both: bool,
}

impl Reach {
    fn of(own: &[SocketAddr], one_for_both: bool) -> Reach {
        let v4 = own.iter().any(|a| a.is_ipv4());
        Reach { v4, v6: own.iter().any(|a| a.is_ipv6()), both: one_for_both && !v4 && own.iter().any(|a| a.is_ipv6() && a.ip().is_unspecified()) }
    }

    fn pick(self, all: &[SocketAddr]) -> Option<SocketAddr> {
        let a = *all.iter().filter(|a| if a.is_ipv4() { self.v4 || self.both } else { self.v6 }).min_by_key(|a| a.is_ipv6())?;
        Some(match a.ip() {
            IpAddr::V4(ip) if !self.v4 => (ip.to_ipv6_mapped(), a.port()).into(),
            _ => a,
        })
    }
}

impl Reporter {
    pub fn new(me: Identity, list: Invite) -> Reporter {
        Reporter { me, list, addr: None, names: None, ask_name_at: 0, phase: Phase::Rest { until: 0 }, known: false, standing: Standing::Off }
    }

    fn resolve(&mut self, now: u64, reach: Reach) {
        if let Some(rx) = &self.names {
            match rx.try_recv() {
                Ok(a) => {
                    self.addr = a.or(self.addr);
                    self.names = None;
                }
                Err(TryRecvError::Disconnected) => self.names = None,
                Err(TryRecvError::Empty) => {}
            }
        } else if now >= self.ask_name_at {
            self.ask_name_at = now + if self.addr.is_some() { NAME_EVERY_US } else { REPORT_EVERY_US };
            let (tx, rx) = channel();
            let (host, port) = (self.list.host.clone(), self.list.port);
            let started = std::thread::Builder::new().name("net-names".into()).spawn(move || {
                let all: Vec<SocketAddr> = (host.as_str(), port).to_socket_addrs().map(Iterator::collect).unwrap_or_default();
                let _ = tx.send(reach.pick(&all));
            });
            self.names = started.is_ok().then_some(rx);
        }
    }

    pub fn tick_with(&mut self, now: u64, entry: Option<&Entry>, sockets: &[UdpSocket], out: &mut Vec<(SocketAddr, Vec<u8>)>) {
        if entry.is_some() {
            let own: Vec<SocketAddr> = sockets.iter().filter_map(|s| s.local_addr().ok()).collect();
            self.resolve(now, Reach::of(&own, !cfg!(windows)));
        }
        self.tick(now, entry, out);
    }

    /// `entry`: `None` while the owner does not want the server to be listed.
    pub fn tick(&mut self, now: u64, entry: Option<&Entry>, out: &mut Vec<(SocketAddr, Vec<u8>)>) {
        if entry.is_none() && !self.known {
            (self.phase, self.standing) = (Phase::Rest { until: 0 }, Standing::Off);
            return;
        }
        if entry.is_some() && self.standing == Standing::Off {
            self.standing = Standing::Checking;
        }
        let Some(to) = self.addr else {
            if self.ask_name_at > 0 && self.names.is_none() {
                self.standing = Standing::Silent;
            }
            return;
        };
        match &mut self.phase {
            // Switched off: told at once.
            Phase::Rest { until } if now < *until && entry.is_some() => {}
            Phase::Rest { .. } => {
                let nonce = crypto::random_id();
                out.push((to, Talk::Knock { nonce }.write()));
                self.phase = Phase::Knocked { nonce, at: now, tries: 1 };
            }
            Phase::Knocked { at, tries, .. } | Phase::Reported { at, tries, .. } if now >= *at + WAIT_US && *tries >= TRIES => {
                self.phase = Phase::Rest { until: now + REPORT_EVERY_US };
                self.standing = if entry.is_some() { Standing::Silent } else { Standing::Off };
                self.known &= entry.is_some();
            }
            Phase::Knocked { nonce, at, tries } if now >= *at + WAIT_US => {
                (*at, *tries) = (now, *tries + 1);
                out.push((to, Talk::Knock { nonce: *nonce }.write()));
            }
            Phase::Reported { packet, at, tries, .. } if now >= *at + WAIT_US => {
                (*at, *tries) = (now, *tries + 1);
                out.push((to, packet.clone()));
            }
            _ => {}
        }
    }

    /// Whether a packet comes from the list and not from a player.
    pub fn is_list(&self, from: SocketAddr, bytes: &[u8]) -> bool {
        self.addr == Some(from) && bytes.starts_with(&MAGIC)
    }

    /// A packet of the list ([`Reporter::is_list`]).
    pub fn receive(&mut self, now: u64, bytes: &[u8], entry: Option<&Entry>, out: &mut Vec<(SocketAddr, Vec<u8>)>) {
        let Some(from) = self.addr else { return };
        match (Talk::read(bytes), std::mem::replace(&mut self.phase, Phase::Rest { until: 0 })) {
            (Ok(Talk::Cookie { nonce, stamp, token }), Phase::Knocked { nonce: mine, .. }) if nonce == mine => {
                self.phase = match self.report(nonce, stamp, token, entry) {
                    Some((packet, hands)) => {
                        out.push((from, packet.clone()));
                        self.known = true;
                        Phase::Reported { nonce, packet, hands, at: now, tries: 1, gone: entry.is_none() }
                    }
                    None => Phase::Rest { until: now + REPORT_EVERY_US },
                };
            }
            (Ok(Talk::Receipt { nonce, sealed }), Phase::Reported { nonce: mine, packet, mut hands, at, tries, gone }) if nonce == mine => {
                match step(&mut hands, sealed).filter(|p| p.len() == 1).and_then(|p| Standing::from_code(p[0])) {
                    Some(s) => {
                        self.standing = s;
                        self.known = !gone;
                        self.phase = Phase::Rest { until: now + if s == Standing::Checking { CHECK_AGAIN_US } else { REPORT_EVERY_US } };
                    }
                    // A forged one: the handshake may be spoiled, but the right answer can still come to the next report.
                    None => self.phase = Phase::Reported { nonce, packet, hands, at, tries, gone },
                }
            }
            (_, old) => self.phase = old,
        }
    }

    fn report(&self, nonce: u64, stamp: u64, token: [u8; 16], entry: Option<&Entry>) -> Option<(Vec<u8>, Box<HandshakeState>)> {
        let p = prologue(nonce, stamp);
        let mut h = noise(IK, &p)?.local_private_key(&self.me.secret()[..]).ok()?.remote_public_key(&self.list.server?.0).ok()?.build_initiator().ok()?;
        let mut w = Writer::new();
        if let Some(e) = entry {
            e.write(&mut w);
        }
        let sealed = say(&mut h, &w.buf)?;
        Some((Talk::Report { nonce, stamp, token, sealed: &sealed }.write(), Box::new(h)))
    }

    /// For tests and lists given as an address.
    pub fn at(mut self, addr: SocketAddr) -> Reporter {
        (self.addr, self.ask_name_at) = (Some(addr), u64::MAX);
        self
    }
}

/// The question the list asks a server from another port, as a player does.
pub fn probe(nonce: u64) -> Vec<u8> {
    Packet::Query { version: PROTOCOL, nonce }.write()
}

/// The answer to it: number of the question, and the server's key as it says; another version does not say it.
pub fn probe_answer(bytes: &[u8]) -> Option<(u64, Option<Id>)> {
    match Packet::read(bytes) {
        Ok(Packet::Game { version, nonce, server, .. }) => Some((nonce, (version == PROTOCOL).then_some(server))),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry() -> Entry {
        let info = GameInfo { players: 3, max_players: 16, mode: Mode::Cup, password: true, server: "Sample".into(), title: "A01".into(), physics: crate::PHYSICS };
        Entry { version: PROTOCOL, info, modes: Modes { items: true, coop: true, ..Default::default() } }
    }

    fn rows() -> Vec<Row> {
        ["8.8.4.4:23600", "[2606:4700::1]:5"].iter().map(|a| Row { addr: a.parse().unwrap(), server: Id([4; 32]), entry: entry() }).collect()
    }

    /// Both ends of a connection in memory.
    struct Pipe<'a> {
        input: &'a [u8],
        output: Vec<u8>,
    }

    impl Read for Pipe<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.input.read(buf)
        }
    }

    impl Write for Pipe<'_> {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.output.write(buf)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Linux has one socket for both kinds: a list with an IPv4 address was never asked there.
    #[test]
    fn the_list_is_reached_with_the_sockets_there_are() {
        let a = |s: &str| s.parse::<SocketAddr>().unwrap();
        let all = [a("[2001:db8::1]:9"), a("8.8.4.4:9")];
        let of = |own: &[&str], both| Reach::of(&own.iter().map(|s| a(s)).collect::<Vec<_>>(), both).pick(&all);
        assert_eq!(of(&["[::]:5"], true), Some(a("[::ffff:8.8.4.4]:9")));
        assert_eq!(of(&["[::]:5"], false), Some(all[0]));
        assert_eq!(of(&["[2001:db8::2]:5"], true), Some(all[0]));
        assert_eq!((of(&["[::]:5", "0.0.0.0:5"], true), of(&["0.0.0.0:5"], true)), (Some(all[1]), Some(all[1])));
        assert_eq!(Reach::of(&[a("0.0.0.0:5")], true).pick(&all[..1]), None);
    }

    #[test]
    fn rows_round_trip_and_damaged_ones_are_refused() {
        let all = write_rows(rows().iter());
        assert_eq!(read_rows(&all), Ok(rows()));
        assert_eq!(read_rows(&write_rows([].iter())), Ok(vec![]));
        for cut in 0..all.len() {
            assert!(read_rows(&all[..cut]).is_err(), "{cut}");
        }
        for i in 0..all.len() {
            for bit in 0..8 {
                let mut bad = all.clone();
                bad[i] ^= 1 << bit;
                let _ = read_rows(&bad);
            }
        }
        let mut long = all.clone();
        long.push(0);
        assert!(read_rows(&long).is_err());
        assert!(read_rows(&u16::MAX.to_le_bytes()).is_err());
    }

    #[test]
    fn a_row_nobody_can_read_does_not_hide_the_others() {
        let mut all = write_rows(rows().iter());
        // Number of rows, length of the first one, then the kind of its address.
        all[4] = 9;
        assert_eq!(read_rows(&all), Ok(rows()[1..].to_vec()));
    }

    #[test]
    fn the_longest_list_fits() {
        let mut e = entry();
        e.info.server = "ä".repeat(MAX_NAME_BYTES / 2);
        e.info.title = "ä".repeat(MAX_TITLE_BYTES / 2);
        let r = Row { addr: "[2606:4700::1]:5".parse().unwrap(), server: Id([4; 32]), entry: e };
        assert!(write_rows(std::iter::repeat_n(&r, MAX_LISTED + 5)).len() < MAX_BODY);
    }

    #[test]
    fn names_from_strangers_are_cleaned() {
        let mut e = entry();
        (e.info.server, e.info.title) = ("A\u{202e}B".into(), "x\u{200b}y".into());
        let mut w = Writer::new();
        e.write(&mut w);
        let e = Entry::read(&mut Reader::new(&w.buf)).unwrap();
        assert_eq!((e.info.server.as_str(), e.info.title.as_str()), ("AB", "xy"));
        let mut w = Writer::new();
        Entry { info: GameInfo { server: "\u{202e}".into(), ..entry().info }, ..entry() }.write(&mut w);
        assert!(Entry::read(&mut Reader::new(&w.buf)).is_err(), "nothing readable is left");
    }

    #[test]
    fn packets_round_trip_and_answers_are_shorter() {
        let all = [Talk::Knock { nonce: 1 }, Talk::Cookie { nonce: 1, stamp: 2, token: [3; 16] }, Talk::Report { nonce: 1, stamp: 2, token: [3; 16], sealed: &[4; 96] }, Talk::Receipt { nonce: 1, sealed: &[5; 49] }];
        for t in &all {
            let b = t.write();
            assert_eq!(Talk::read(&b).as_ref(), Ok(t));
            for cut in 0..b.len() {
                let _ = Talk::read(&b[..cut]);
            }
        }
        assert!(all[1].write().len() < all[0].write().len() && all[3].write().len() < all[2].write().len());
        assert!(Talk::read(&all[0].write()[..40]).is_err(), "a short question would get a longer answer");
    }

    /// A list on the other end of a wire, for what the server's side does.
    #[test]
    fn a_report_proves_the_key_and_a_wrong_list_learns_nothing() {
        let (me, list) = (Identity::new(), Identity::new());
        let to: SocketAddr = "8.8.4.4:9".parse().unwrap();
        let address = |k: Id| Invite { host: "x".into(), port: 9, server: Some(k) };
        for (meant, good) in [(list.id(), true), (Identity::new().id(), false)] {
            let mut r = Reporter::new(me.clone(), address(meant)).at(to);
            let mut out = Vec::new();
            r.tick(1, Some(&entry()), &mut out);
            let Ok(Talk::Knock { nonce }) = Talk::read(&out[0].1) else { panic!() };
            let cookie = Talk::Cookie { nonce, stamp: 7, token: [9; 16] }.write();
            assert!(!r.is_list("8.8.8.8:9".parse().unwrap(), &cookie) && r.is_list(to, &cookie) && !r.is_list(to, &probe(1)));
            r.receive(2, &cookie, Some(&entry()), &mut out);
            let Ok(Talk::Report { nonce, stamp, token, sealed }) = Talk::read(&out[1].1) else { panic!() };
            assert_eq!((stamp, token), (7, [9; 16]));
            assert!(Opened::read(&list, nonce, stamp + 1, sealed).is_none(), "bound to its number");
            let opened = Opened::read(&list, nonce, stamp, sealed);
            assert_eq!(opened.is_some(), good);
            let Some(o) = opened else { continue };
            assert_eq!((o.server, o.entry.as_ref()), (me.id(), Some(&entry())));
            let receipt = o.answer(nonce, Standing::Listed).unwrap();
            let mut forged = receipt.clone();
            *forged.last_mut().unwrap() ^= 1;
            r.receive(3, &forged, Some(&entry()), &mut Vec::new());
            assert_eq!(r.standing, Standing::Checking);
            r.receive(3, &receipt, Some(&entry()), &mut Vec::new());
            assert_eq!(r.standing, Standing::Listed, "a forged answer before it does no harm");
            let mut out = Vec::new();
            r.tick(4, Some(&entry()), &mut out);
            assert!(out.is_empty(), "rests until the next report");
            r.tick(5, None, &mut out);
            assert!(matches!(Talk::read(&out[0].1), Ok(Talk::Knock { .. })), "tells that it wants to go");
        }
    }

    #[test]
    fn a_silent_list_is_not_asked_all_the_time() {
        let mut r = Reporter::new(Identity::new(), Invite { host: "x".into(), port: 9, server: Some(Id([1; 32])) }).at("8.8.4.4:9".parse().unwrap());
        let mut out = Vec::new();
        for s in 0..600 {
            r.tick(s * SECOND, Some(&entry()), &mut out);
        }
        assert!(out.len() <= 30, "{}", out.len());
        assert_eq!(r.standing, Standing::Silent);
        r.tick(601 * SECOND, None, &mut out);
        assert_eq!(r.standing, Standing::Off);
        let before = out.len();
        (602..900).for_each(|s| r.tick(s * SECOND, None, &mut out));
        assert_eq!(out.len(), before, "nothing leaves a server that does not want to be listed");
    }

    #[test]
    fn a_player_reads_only_the_list_that_was_meant() {
        let list = Identity::new();
        let body = write_rows(rows().iter().cycle().take(600));
        // Every connection has fresh keys: nothing recorded works, both ends have to talk.
        let talk = |key: Id, spoil: bool| {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let a = l.local_addr().unwrap();
            let (list, body) = (list.clone(), body.clone());
            let t = std::thread::spawn(move || {
                let (s, _) = l.accept().unwrap();
                if spoil {
                    let mut p = Pipe { input: &[], output: Vec::new() };
                    let _ = serve(&mut p, &list, &body);
                    let _ = (&s).write_all(&[7; 5000]);
                    return;
                }
                let _ = serve(&mut limited(s).unwrap(), &list, &body);
            });
            let r = fetch(&mut limited(TcpStream::connect(a).unwrap()).unwrap(), key);
            t.join().unwrap();
            r
        };
        assert_eq!(talk(list.id(), false).unwrap().len(), 600);
        assert!(talk(Identity::new().id(), false).is_err());
        assert!(talk(list.id(), true).is_err());
        for junk in [&[][..], b"GET / HTTP/1.1\r\n\r\n....................................................", &[0; 54]] {
            assert!(serve(&mut Pipe { input: junk, output: Vec::new() }, &list, &body).is_err());
        }
    }

    #[test]
    fn the_address_of_a_list_has_its_key() {
        let key = Id([1; 32]).text();
        assert_eq!(parse_list("  "), Ok(None));
        assert_eq!(parse_list(&format!("list.example.org#{key}")).unwrap().unwrap().port, DEFAULT_PORT);
        assert_eq!(parse_list(&format!("list.example.org:5#{key}")).unwrap().unwrap().port, 5);
        assert!(parse_list("list.example.org").is_err() && parse_list("a b#c").is_err());
        assert!(parse_list(DEFAULT_LIST).is_ok());
    }
}
