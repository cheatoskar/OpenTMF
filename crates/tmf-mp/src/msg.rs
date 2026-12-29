//! Packets and messages (docs/netzspiel.md, section 2). Handshake packets carry the protocol magic, data packets the
//! connection id and an encrypted body ([`crate::secure`]). Reliable messages travel inside data packets
//! ([`crate::reliable`]), large things in steps ([`crate::stream`]).

use crate::MAX_PLAYERS;
use crate::admin::Role;
use crate::crypto::{self, Hash};
use crate::cup::Placed;
use crate::details::{self, Details, ENVIRONMENTS, Limit, Page, TrackLine};
use crate::flow::{Mode, Phase, RaceResult};
use crate::modes::{self, MAX_MODES, Tag};
use crate::name::MAX_NAME_BYTES;
use crate::secure::{Id, OPEN_BYTES, SEAL_BYTES};
use crate::state::{STAMPED_BYTES, Stamped};
use crate::wire::{Reader, Wire, WireError, Writer};
use crate::{MAX_PACKET, PROTOCOL};
use std::cmp::Ordering;
use tmf_modes::items::{Item, ItemSet};
use tmf_modes::options::{CollisionOptions, CoopOptions, ItemOptions, Options, PortalOptions};

const MAGIC: [u8; 4] = *b"OTMF";
/// A hello or a query is longer than any answer to it, so a forged sender address gains nothing.
pub const HELLO_BYTES: usize = 320;
/// Room for [`Data`] in a packet.
pub const MAX_BODY: usize = MAX_PACKET - 9 - SEAL_BYTES;
/// A handshake message of the encryption.
const MAX_HANDSHAKE: usize = 512;
pub const MAX_UID_BYTES: usize = 64;
pub const MAX_TITLE_BYTES: usize = 120;
/// A server's comment; with eight names it has to fit into one packet.
pub const MAX_COMMENT_BYTES: usize = 360;
/// Reliable message, header not included.
pub const MAX_MESSAGE: usize = 1024;
/// Input bytes per [`ToServer::Proof`] message.
pub const PROOF_CHUNK: usize = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// The program that joins is older than the server.
    Older,
    Password,
    Full,
    Blocked,
    /// The player or the server left.
    Closed,
    Timeout,
    /// Broken packets or too many of them.
    Protocol,
    Banned,
    /// Only friends of the owner get in.
    NotInvited,
    /// The same player has joined from somewhere else.
    Replaced,
    /// Removed by the owner or an admin.
    Kicked,
    /// Found by the client itself: not the server it knows under this address, or was invited to.
    ServerKey,
    /// The round trip is longer than the owner allows.
    Delay,
    /// The server is older than the program that joins.
    Newer,
}

impl Reason {
    fn from_code(c: u8) -> Wire<Reason> {
        use Reason::*;
        let all = [Older, Password, Full, Blocked, Closed, Timeout, Protocol, Banned, NotInvited, Replaced, Kicked, ServerKey, Delay, Newer];
        all.into_iter().find(|r| *r as u8 == c).ok_or(WireError::Range)
    }

    /// How a program fits a server; each is (protocol, physics).
    pub(crate) fn of_versions(program: (u16, u16), server: (u16, u16)) -> Option<Reason> {
        match program.cmp(&server) {
            Ordering::Less => Some(Reason::Older),
            Ordering::Equal => None,
            Ordering::Greater => Some(Reason::Newer),
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            Reason::Older => "OpenTMF of the player is older than the server",
            Reason::Newer => "the server is older than OpenTMF of the player",
            Reason::Password => "wrong or missing password",
            Reason::Full => "server full",
            Reason::Blocked => "too many attempts, wait a minute",
            Reason::Closed => "closed",
            Reason::Timeout => "no answer",
            Reason::Protocol => "broken packets",
            Reason::Banned => "banned from this server",
            Reason::NotInvited => "this server is for invited players only",
            Reason::Replaced => "joined again from somewhere else",
            Reason::Kicked => "removed by the server",
            Reason::ServerKey => "this is not the server it was before",
            Reason::Delay => "the connection is too slow for this server",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Packet<'a> {
    Hello { version: u16, nonce: u64 },
    /// `physics` only between programs of the same protocol: up to 3 the packet must end before it to be understood.
    Challenge { version: u16, nonce: u64, stamp: u64, token: [u8; 16], salt: [u8; 16], password: bool, physics: Option<u16> },
    /// First message of the encryption.
    Open { nonce: u64, stamp: u64, token: [u8; 16], first: [u8; OPEN_BYTES] },
    /// The second one: the server proves its key.
    Answer { nonce: u64, second: &'a [u8] },
    /// The third one: the player's key and a [`Login`].
    Finish { nonce: u64, last: &'a [u8] },
    /// The first encrypted packet: a [`Welcome`].
    Accept { nonce: u64, sealed: &'a [u8] },
    Refuse { nonce: u64, reason: Reason },
    /// Encrypted body for [`Data::read`].
    Data { conn: u64, sealed: &'a [u8] },
    /// "Which games are there?", to a whole network.
    Query { version: u16, nonce: u64 },
    /// Answer to a query; `id` tells the games of a network apart.
    Game { version: u16, nonce: u64, id: u64, server: Id, info: GameInfo },
    /// "What is it like there?", to one server; as long as the longest answer.
    Look { version: u16, nonce: u64, page: Page },
    Details { version: u16, nonce: u64, server: Id, details: Details },
}

/// What a game tells about itself before anybody has joined.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GameInfo {
    pub players: u8,
    pub max_players: u8,
    pub mode: Mode,
    pub password: bool,
    pub server: String,
    pub title: String,
    /// [`crate::PHYSICS`] of the server.
    pub physics: u16,
}

impl GameInfo {
    /// Whether a program with this physics can join.
    pub fn fits(&self, physics: u16) -> bool {
        self.physics == physics
    }
}

impl Packet<'_> {
    pub fn read(buf: &[u8]) -> Wire<Packet<'_>> {
        if buf.len() > MAX_PACKET {
            return Err(WireError::Range);
        }
        let mut r = Reader::new(buf);
        let kind = r.u8()?;
        if kind != 6 && r.array::<4>()? != MAGIC {
            return Err(WireError::Kind);
        }
        let p = match kind {
            1 | 8 => {
                if buf.len() != HELLO_BYTES {
                    return Err(WireError::Range);
                }
                let (version, nonce) = (r.u16()?, r.u64()?);
                r.rest();
                if kind == 1 { Packet::Hello { version, nonce } } else { Packet::Query { version, nonce } }
            }
            2 => {
                let (version, nonce, stamp, token, salt, password) = (r.u16()?, r.u64()?, r.u64()?, r.array()?, r.array()?, r.flag()?);
                let physics = if version == PROTOCOL {
                    Some(r.u16()?)
                } else {
                    r.rest();
                    None
                };
                Packet::Challenge { version, nonce, stamp, token, salt, password, physics }
            }
            3 => Packet::Open { nonce: r.u64()?, stamp: r.u64()?, token: r.array()?, first: r.array()? },
            4 => Packet::Answer { nonce: r.u64()?, second: handshake(&mut r)? },
            5 => Packet::Refuse { nonce: r.u64()?, reason: Reason::from_code(r.u8()?)? },
            6 => Packet::Data { conn: r.u64()?, sealed: r.rest() },
            7 => Packet::Finish { nonce: r.u64()?, last: handshake(&mut r)? },
            10 => Packet::Accept { nonce: r.u64()?, sealed: handshake(&mut r)? },
            9 => {
                let (version, nonce, id) = (r.u16()?, r.u64()?, r.u64()?);
                // Of another version only that much is understood.
                if version != PROTOCOL {
                    r.rest();
                    return Ok(Packet::Game { version, nonce, id, server: Id::default(), info: GameInfo::default() });
                }
                let server = Id(r.array()?);
                let info = GameInfo {
                    players: r.u8()?,
                    max_players: r.u8()?,
                    mode: Mode::from_code(r.u8()?).ok_or(WireError::Range)?,
                    password: r.flag()?,
                    server: r.text(MAX_NAME_BYTES)?,
                    title: r.text(MAX_TITLE_BYTES)?,
                    physics: r.u16()?,
                };
                Packet::Game { version, nonce, id, server, info }
            }
            11 => {
                if buf.len() != MAX_PACKET {
                    return Err(WireError::Range);
                }
                let (version, nonce, tracks, from) = (r.u16()?, r.u64()?, r.flag()?, r.u16()?);
                r.rest();
                Packet::Look { version, nonce, page: if tracks { Page::Tracks(from) } else { Page::Players(from) } }
            }
            12 => Packet::Details { version: r.u16()?, nonce: r.u64()?, server: Id(r.array()?), details: get_details(&mut r)? },
            _ => return Err(WireError::Kind),
        };
        r.end()?;
        Ok(p)
    }

    pub fn write(&self) -> Vec<u8> {
        let mut w = Writer::new();
        match self {
            Packet::Hello { version, nonce } => {
                w.u8(1).bytes(&MAGIC).u16(*version).u64(*nonce);
                w.buf.resize(HELLO_BYTES, 0);
            }
            Packet::Challenge { version, nonce, stamp, token, salt, password, physics } => {
                w.u8(2).bytes(&MAGIC).u16(*version).u64(*nonce).u64(*stamp).bytes(token).bytes(salt).flag(*password);
                if let Some(p) = physics {
                    w.u16(*p);
                }
            }
            Packet::Open { nonce, stamp, token, first } => {
                w.u8(3).bytes(&MAGIC).u64(*nonce).u64(*stamp).bytes(token).bytes(first);
            }
            Packet::Answer { nonce, second } => {
                w.u8(4).bytes(&MAGIC).u64(*nonce).u16(second.len() as u16).bytes(second);
            }
            Packet::Finish { nonce, last } => {
                w.u8(7).bytes(&MAGIC).u64(*nonce).u16(last.len() as u16).bytes(last);
            }
            Packet::Accept { nonce, sealed } => {
                w.u8(10).bytes(&MAGIC).u64(*nonce).u16(sealed.len() as u16).bytes(sealed);
            }
            Packet::Refuse { nonce, reason } => {
                w.u8(5).bytes(&MAGIC).u64(*nonce).u8(*reason as u8);
            }
            Packet::Data { conn, sealed } => {
                w.u8(6).u64(*conn).bytes(sealed);
            }
            Packet::Query { version, nonce } => {
                w.u8(8).bytes(&MAGIC).u16(*version).u64(*nonce);
                w.buf.resize(HELLO_BYTES, 0);
            }
            Packet::Game { version, nonce, id, server, info: g } => {
                w.u8(9).bytes(&MAGIC).u16(*version).u64(*nonce).u64(*id).bytes(&server.0);
                w.u8(g.players).u8(g.max_players).u8(g.mode as u8).flag(g.password).text(&g.server, MAX_NAME_BYTES).text(&g.title, MAX_TITLE_BYTES).u16(g.physics);
            }
            Packet::Look { version, nonce, page } => {
                let (tracks, from) = match page {
                    Page::Players(n) => (false, n),
                    Page::Tracks(n) => (true, n),
                };
                w.u8(11).bytes(&MAGIC).u16(*version).u64(*nonce).flag(tracks).u16(*from);
                w.buf.resize(MAX_PACKET, 0);
            }
            Packet::Details { version, nonce, server, details } => {
                w.u8(12).bytes(&MAGIC).u16(*version).u64(*nonce).bytes(&server.0);
                put_details(&mut w, details);
            }
        }
        w.buf
    }

    pub fn hello(nonce: u64) -> Vec<u8> {
        Packet::Hello { version: PROTOCOL, nonce }.write()
    }
}

/// At most `max` lines, each read by `one`.
fn lines<T>(r: &mut Reader, max: usize, one: impl Fn(&mut Reader) -> Wire<T>) -> Wire<Vec<T>> {
    let n = Some(usize::from(r.u8()?)).filter(|n| *n <= max).ok_or(WireError::Range)?;
    (0..n).map(|_| one(r)).collect()
}

fn get_details(r: &mut Reader) -> Wire<Details> {
    if r.flag()? {
        let total = r.u16()?;
        let tracks = lines(r, details::TRACKS, |r| {
            let title = r.text(details::TITLE_BYTES)?;
            let (gold_ms, environment) = (r.opt_u32()?, r.u8()?);
            // A newer version may know more of them.
            Ok(TrackLine { title, gold_ms, environment: (usize::from(environment) < ENVIRONMENTS.len()).then_some(environment) })
        })?;
        return Ok(Details::Tracks { total, tracks });
    }
    let n = Some(usize::from(r.u16()?)).filter(|n| *n <= MAX_COMMENT_BYTES).ok_or(WireError::Text)?;
    let comment = std::str::from_utf8(r.bytes(n)?).map_err(|_| WireError::Text)?.to_string();
    let limit = match (r.u8()?, r.u32()?) {
        (0, 0) => Limit::None,
        (1, m) => Limit::Minutes(u16::try_from(m).map_err(|_| WireError::Range)?),
        (2, p) => Limit::Points(p),
        _ => return Err(WireError::Range),
    };
    let named = Some(r.u8()?).filter(|n| usize::from(*n) <= MAX_PLAYERS).ok_or(WireError::Range)?;
    Ok(Details::Players { comment, limit, named, names: lines(r, details::PLAYERS, |r| r.text(MAX_NAME_BYTES))? })
}

fn put_details(w: &mut Writer, d: &Details) {
    match d {
        Details::Tracks { total, tracks } => {
            let tracks = &tracks[..tracks.len().min(details::TRACKS)];
            w.flag(true).u16(*total).u8(tracks.len() as u8);
            for t in tracks {
                w.text(&t.title, details::TITLE_BYTES).opt_u32(t.gold_ms).u8(t.environment.unwrap_or(u8::MAX));
            }
        }
        Details::Players { comment, limit, named, names } => {
            let end = (0..=comment.len().min(MAX_COMMENT_BYTES)).rev().find(|i| comment.is_char_boundary(*i)).unwrap_or(0);
            let (kind, value) = match *limit {
                Limit::None => (0, 0),
                Limit::Minutes(m) => (1, u32::from(m)),
                Limit::Points(p) => (2, p),
            };
            let names = &names[..names.len().min(details::PLAYERS)];
            w.flag(false).u16(end as u16).bytes(&comment.as_bytes()[..end]).u8(kind).u32(value).u8(*named).u8(names.len() as u8);
            names.iter().for_each(|n| {
                w.text(n, MAX_NAME_BYTES);
            });
        }
    }
}

fn handshake<'a>(r: &mut Reader<'a>) -> Wire<&'a [u8]> {
    let n = Some(usize::from(r.u16()?)).filter(|n| (1..=MAX_HANDSHAKE).contains(n)).ok_or(WireError::Range)?;
    r.bytes(n)
}

/// What a player says about themselves, only to the server that has proven its key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Login {
    pub name: String,
    /// [`Welcome::resume`] of the connection that broke off, 0 = a new one.
    pub resume: u64,
    /// Only administers the server: takes no place among the players.
    pub desk: bool,
    /// [`crate::client::ClientConfig::physics`].
    pub physics: u16,
}

impl Login {
    pub fn write(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.u64(self.resume).flag(self.desk).u16(self.physics).text(&self.name, MAX_NAME_BYTES);
        w.buf
    }

    pub fn read(buf: &[u8]) -> Wire<Login> {
        let mut r = Reader::new(buf);
        let l = Login { resume: r.u64()?, desk: r.flag()?, physics: r.u16()?, name: r.text(MAX_NAME_BYTES)? };
        r.end()?;
        Ok(l)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Welcome {
    pub conn: u64,
    pub player: u8,
    pub resume: u64,
    /// The session goes on where it was.
    pub resumed: bool,
    pub state_hz: u8,
    pub role: Role,
    pub server: String,
    /// The name the player has here.
    pub name: String,
    /// Modes that may be played here.
    pub modes: Vec<Tag>,
}

impl Welcome {
    pub fn write(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.u64(self.conn).u8(self.player).u64(self.resume).flag(self.resumed).u8(self.state_hz).u8(self.role as u8);
        w.text(&self.server, MAX_NAME_BYTES).text(&self.name, MAX_NAME_BYTES);
        put_tags(&mut w, &self.modes);
        w.buf
    }

    pub fn read(buf: &[u8]) -> Wire<Welcome> {
        let mut r = Reader::new(buf);
        let w = Welcome {
            conn: r.u64()?,
            player: player_id(&mut r)?,
            resume: r.u64()?,
            resumed: r.flag()?,
            state_hz: Some(r.u8()?).filter(|hz| (5..=60).contains(hz)).ok_or(WireError::Range)?,
            role: role(&mut r)?,
            server: r.text(MAX_NAME_BYTES)?,
            name: r.text(MAX_NAME_BYTES)?,
            modes: get_tags(&mut r)?,
        };
        r.end()?;
        Ok(w)
    }
}

fn role(r: &mut Reader) -> Wire<Role> {
    let c = r.u8()?;
    [Role::Banned, Role::Player, Role::Admin, Role::Owner].into_iter().find(|x| *x as u8 == c).ok_or(WireError::Range)
}

fn put_tags(w: &mut Writer, t: &[Tag]) {
    let t = &t[..t.len().min(MAX_MODES)];
    w.u8(t.len() as u8);
    t.iter().for_each(|t| t.write(w));
}

fn get_tags(r: &mut Reader) -> Wire<Vec<Tag>> {
    let n = Some(usize::from(r.u8()?)).filter(|n| *n <= MAX_MODES).ok_or(WireError::Range)?;
    (0..n).map(|_| Tag::read(r)).collect()
}

fn player_id(r: &mut Reader) -> Wire<u8> {
    Some(r.u8()?).filter(|p| usize::from(*p) < MAX_PLAYERS).ok_or(WireError::Range)
}

const ITEM_MESSAGE: u8 = 1;
const ITEM_STATES: u8 = 2;
const ITEM_PING: u8 = 3;
const ITEM_PONG: u8 = 4;
const ITEM_STREAM: u8 = 5;
const ITEM_STREAM_ACK: u8 = 6;
const ITEM_MODE: u8 = 7;
const ITEM_BYE: u8 = 8;
const ITEM_DELAYS: u8 = 9;

/// Body of a data packet, the same in both directions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Data<'a> {
    /// Sequence number of the next reliable message expected from the other side.
    pub ack: u16,
    pub messages: Vec<(u16, &'a [u8])>,
    /// Player and state; a client sends only its own (the id is ignored).
    pub states: Vec<(u8, Stamped)>,
    /// Sender's clock in us.
    pub ping: Option<u64>,
    /// The ping answered and the clock of the answering side in us.
    pub pong: Option<(u64, u64)>,
    /// Steps for [`crate::stream::Stream::receive`].
    pub stream: Vec<(u16, &'a [u8])>,
    pub stream_ack: Option<u16>,
    /// Number of the mode in [`TrackOffer::modes`] and its message; may get lost.
    pub modes: Vec<(u8, &'a [u8])>,
    /// The other side leaves, or ends the connection.
    pub bye: Option<Reason>,
    /// Round trips of the players in ms, for display.
    pub delays: Vec<(u8, u16)>,
}

fn part<'a>(r: &mut Reader<'a>, most: usize) -> Wire<&'a [u8]> {
    let len = Some(usize::from(r.u16()?)).filter(|n| (1..=most).contains(n)).ok_or(WireError::Range)?;
    r.bytes(len)
}

fn mode_index(r: &mut Reader) -> Wire<u8> {
    Some(r.u8()?).filter(|i| usize::from(*i) < MAX_MODES).ok_or(WireError::Range)
}

impl<'a> Data<'a> {
    pub fn read(body: &'a [u8]) -> Wire<Data<'a>> {
        let mut r = Reader::new(body);
        let mut d = Data { ack: r.u16()?, ..Default::default() };
        while !r.is_empty() {
            match r.u8()? {
                ITEM_MESSAGE => d.messages.push((r.u16()?, part(&mut r, MAX_MESSAGE)?)),
                ITEM_STREAM => d.stream.push((r.u16()?, part(&mut r, MAX_MESSAGE)?)),
                ITEM_STREAM_ACK => d.stream_ack = Some(r.u16()?),
                ITEM_MODE => d.modes.push((mode_index(&mut r)?, part(&mut r, modes::MAX_BYTES)?)),
                ITEM_BYE => d.bye = Some(Reason::from_code(r.u8()?)?),
                ITEM_DELAYS => {
                    let n = Some(usize::from(r.u8()?)).filter(|n| *n <= MAX_PLAYERS).ok_or(WireError::Range)?;
                    d.delays = (0..n).map(|_| Ok((player_id(&mut r)?, r.u16()?))).collect::<Wire<_>>()?;
                }
                ITEM_STATES => {
                    let n = usize::from(r.u8()?);
                    if n > MAX_PLAYERS || !d.states.is_empty() {
                        return Err(WireError::Range);
                    }
                    for _ in 0..n {
                        d.states.push((player_id(&mut r)?, Stamped::read(&mut r)?));
                    }
                }
                ITEM_PING => d.ping = Some(r.u64()?),
                ITEM_PONG => d.pong = Some((r.u64()?, r.u64()?)),
                _ => return Err(WireError::Kind),
            }
        }
        Ok(d)
    }
}

/// Body of a data packet being filled up to [`MAX_BODY`].
pub struct DataWriter {
    w: Writer,
    empty: bool,
}

impl DataWriter {
    pub fn new(ack: u16) -> DataWriter {
        let mut w = Writer::new();
        w.u16(ack);
        DataWriter { w, empty: true }
    }

    fn fits(&mut self, bytes: usize) -> bool {
        let ok = self.w.buf.len() + bytes <= MAX_BODY;
        self.empty &= !ok;
        ok
    }

    pub fn message(&mut self, seq: u16, data: &[u8]) -> bool {
        let ok = self.fits(5 + data.len());
        if ok {
            self.w.u8(ITEM_MESSAGE).u16(seq).u16(data.len() as u16).bytes(data);
        }
        ok
    }

    pub fn stream(&mut self, seq: u16, data: &[u8]) -> bool {
        let ok = self.fits(5 + data.len());
        if ok {
            self.w.u8(ITEM_STREAM).u16(seq).u16(data.len() as u16).bytes(data);
        }
        ok
    }

    pub fn stream_ack(&mut self, ack: u16) {
        if self.fits(3) {
            self.w.u8(ITEM_STREAM_ACK).u16(ack);
        }
    }

    pub fn mode(&mut self, index: u8, data: &[u8]) -> bool {
        let ok = !data.is_empty() && data.len() <= modes::MAX_BYTES && self.fits(4 + data.len());
        if ok {
            self.w.u8(ITEM_MODE).u8(index).u16(data.len() as u16).bytes(data);
        }
        ok
    }

    pub fn bye(&mut self, reason: Reason) {
        if self.fits(2) {
            self.w.u8(ITEM_BYE).u8(reason as u8);
        }
    }

    pub fn delays(&mut self, d: &[(u8, u16)]) {
        let d = &d[..d.len().min(MAX_PLAYERS)];
        if !d.is_empty() && self.fits(2 + 3 * d.len()) {
            self.w.u8(ITEM_DELAYS).u8(d.len() as u8);
            for (id, ms) in d {
                self.w.u8(*id).u16(*ms);
            }
        }
    }

    pub fn states(&mut self, states: &[(u8, Stamped)]) -> bool {
        let states = &states[..states.len().min(MAX_PLAYERS)];
        let ok = !states.is_empty() && self.fits(2 + states.len() * (1 + STAMPED_BYTES));
        if ok {
            self.w.u8(ITEM_STATES).u8(states.len() as u8);
            for (id, s) in states {
                self.w.u8(*id);
                s.write(&mut self.w);
            }
        }
        ok
    }

    pub fn ping(&mut self, sent_us: u64) {
        if self.fits(9) {
            self.w.u8(ITEM_PING).u64(sent_us);
        }
    }

    pub fn pong(&mut self, ping_us: u64, now_us: u64) {
        if self.fits(17) {
            self.w.u8(ITEM_PONG).u64(ping_us).u64(now_us);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.empty
    }

    pub fn finish(self) -> Vec<u8> {
        self.w.buf
    }
}

/// The track the server plays, and what is played on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackOffer {
    /// Counts the tracks of this server run; answers name it.
    pub round_of: u16,
    /// Empty: the server has no track to play yet, everybody waits in the lobby.
    pub uid: String,
    /// SHA-256 of the challenge file.
    pub sha256: Hash,
    /// For display only.
    pub title: String,
    pub mode: Mode,
    /// Laps to drive when they differ from the track's own.
    pub laps: Option<u32>,
    /// Races of the game; 0 = goes on without an end.
    pub races: u8,
    /// Made of a 3D model.
    pub model: bool,
    /// Bytes to fetch if it is missing, `None` = the server does not pass it on.
    pub size: Option<u32>,
    /// What is switched on, the track's own needs included.
    pub modes: Vec<Tag>,
    pub options: Options,
}

impl TrackOffer {
    /// What this program cannot do, by name.
    pub fn unknown_modes(&self) -> Vec<&str> {
        self.modes.iter().filter(|t| !t.is_known()).map(|t| t.name.as_str()).collect()
    }

    pub fn digest(&self) -> u64 {
        digest(&self.sha256, self.laps, &self.options, self.modes.iter().map(|t| t.name.as_str()))
    }
}

fn put_options(w: &mut Writer, o: &Options, sent: bool) {
    // What football is set to stays with the server, whose picture of the match says all a client needs.
    let Options { items: i, portal: p, coop: c, collision: k, football: _ } = o;
    // Up to 0.4.1 there is no bomb, a list with an unknown word is no list at all, and in the checksum of the race all items are
    // written as no list. So the word is left out; in what is sent a space before the first word says that it belongs there.
    let bomb = ItemSet::NONE.with(Item::Bomb);
    let old = i.item_set().without(bomb);
    let list = i.allowed.as_ref().filter(|_| sent || old != ItemSet::ALL.without(bomb)).map(|_| {
        let mark = if sent && i.item_set().has(Item::Bomb) { " " } else { "" };
        format!("{mark}{old}")
    });
    w.flag(list.is_some()).text(list.as_deref().unwrap_or(""), 255).u8(i.box_seconds).u8(i.checkpoints);
    w.u16(p.distance).flag(p.own_only).u8(c.help_after).u8(k.bounce).u8(k.spin);
}

fn get_options(r: &mut Reader) -> Wire<Options> {
    let (some, mut words) = (r.flag()?, r.text(255)?);
    if words.starts_with(' ') {
        words = format!("{} {}", words.trim_start(), Item::Bomb.word());
    }
    let items = ItemOptions { allowed: some.then_some(words), box_seconds: r.u8()?, checkpoints: r.u8()? };
    let portal = PortalOptions { distance: r.u16()?, own_only: r.flag()? };
    let (coop, collision) = (CoopOptions { help_after: r.u8()? }, CollisionOptions { bounce: r.u8()?, spin: r.u8()? });
    Ok(Options { items, portal, coop, collision, ..Options::default() }.cleaned())
}

/// Names what is about to be played: file, laps, modes, their options and their numbers. A client computes it from what it has really
/// loaded and switched on; only who has the same as the server starts.
pub fn digest<'a>(sha256: &Hash, laps: Option<u32>, options: &Options, names: impl Iterator<Item = &'a str>) -> u64 {
    let mut names: Vec<&str> = names.collect();
    names.sort_unstable();
    let mut w = Writer::new();
    w.bytes(sha256).opt_u32(laps);
    put_options(&mut w, options, false);
    for n in names {
        let d = modes::def(n);
        w.text(n, modes::MAX_NAME).u8(d.map_or(0, |d| d.version)).bytes(&crypto::sha256(d.map(|d| (d.numbers)()).unwrap_or_default().as_bytes()));
    }
    let [a, b, c, d, e, f, g, h, ..] = crypto::sha256(&w.buf);
    u64::from_le_bytes([a, b, c, d, e, f, g, h])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PhaseInfo {
    pub phase: Phase,
    pub round: u16,
    /// Session time of the start signal; 0 before the first one.
    pub go_ms: u64,
    /// Session time at which the phase ends, if that is known.
    pub end_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScoreRow {
    pub player: u8,
    pub points: u32,
    pub last_points: u32,
    pub last_ms: Option<u32>,
    pub best_ms: Option<u32>,
    /// The best time was re-simulated by the server.
    pub verified: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToClient {
    Track(TrackOffer),
    Player(PlayerInfo),
    Left { id: u8 },
    Phase(PhaseInfo),
    /// Personal start signal; players who only watch the round get none.
    /// `place`: start place from 0 and how many cars start.
    Go { round: u16, go_ms: u64, place: Option<(u8, u8)> },
    Score(ScoreRow),
    WantProof { run: u16 },
    /// A finish that does not count (any more).
    Rejected { player: u8, time_ms: u32 },
    /// A race of a cup or a co-op track is decided.
    Result(RaceResult),
    /// Of a mode, by its number in [`TrackOffer::modes`]. Only [`crate::modes`] knows what is inside.
    Mode { round_of: u16, index: u8, data: Vec<u8> },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlayerInfo {
    pub id: u8,
    pub online: bool,
    pub role: Role,
    /// Can start, says the player in the lobby.
    pub ready: bool,
    pub key: Id,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToServer {
    /// Track and modes are loaded, see [`digest`].
    Ready { round_of: u16, digest: u64 },
    NoTrack { round_of: u16 },
    /// Asks for the file of the track.
    Fetch { round_of: u16 },
    /// Ready, or not any more, in the lobby.
    Mark { ready: bool },
    Mode { round_of: u16, index: u8, data: Vec<u8> },
    /// The low byte of `run` is [`crate::state::Stamped::run`].
    RunStart { run: u16, start_ms: u64 },
    Finish { run: u16, time_ms: u32 },
    GiveUp { round: u16 },
    /// Part of the run's inputs, in order; `last` closes it.
    Proof { run: u16, last: bool, bytes: Vec<u8> },
}

fn mode_data(r: &mut Reader) -> Wire<Vec<u8>> {
    let d = r.rest();
    if d.is_empty() || d.len() > modes::MAX_BYTES { Err(WireError::Range) } else { Ok(d.to_vec()) }
}

impl ToClient {
    pub fn write(&self) -> Vec<u8> {
        let mut w = Writer::new();
        match self {
            ToClient::Track(t) => {
                w.u8(1).u16(t.round_of).text(&t.uid, MAX_UID_BYTES).bytes(&t.sha256).text(&t.title, MAX_TITLE_BYTES).u8(t.mode as u8).opt_u32(t.laps);
                w.u8(t.races).flag(t.model).opt_u32(t.size);
                put_tags(&mut w, &t.modes);
                put_options(&mut w, &t.options, true);
            }
            ToClient::Player(p) => {
                w.u8(2).u8(p.id).flag(p.online).u8(p.role as u8).flag(p.ready).bytes(&p.key.0).text(&p.name, MAX_NAME_BYTES);
            }
            ToClient::Left { id } => {
                w.u8(3).u8(*id);
            }
            ToClient::Phase(p) => {
                w.u8(4).u8(p.phase as u8).u16(p.round).time(p.go_ms).flag(p.end_ms.is_some()).time(p.end_ms.unwrap_or(0));
            }
            ToClient::Go { round, go_ms, place } => {
                let (at, of) = place.unwrap_or((0, 0));
                w.u8(5).u16(*round).time(*go_ms).u8(at).u8(of);
            }
            ToClient::Score(s) => {
                w.u8(6).u8(s.player).u32(s.points).u32(s.last_points).opt_u32(s.last_ms).opt_u32(s.best_ms).flag(s.verified);
            }
            ToClient::WantProof { run } => {
                w.u8(7).u16(*run);
            }
            ToClient::Rejected { player, time_ms } => {
                w.u8(8).u8(*player).u32(*time_ms);
            }
            ToClient::Result(x) => {
                let rows = &x.rows[..x.rows.len().min(MAX_PLAYERS)];
                w.u8(9).u16(x.round).opt_u32(x.team_ms).u8(rows.len() as u8);
                for (id, p) in rows {
                    // From 1; 0 = did not finish.
                    w.u8(*id).u8(p.place.map_or(0, |p| p.saturating_add(1))).u16(p.points).opt_u32(p.time_ms);
                }
            }
            ToClient::Mode { round_of, index, data } => {
                w.u8(10).u16(*round_of).u8(*index).bytes(data);
            }
        }
        w.buf
    }

    pub fn read(buf: &[u8]) -> Wire<ToClient> {
        let mut r = Reader::new(buf);
        let m = match r.u8()? {
            1 => ToClient::Track(TrackOffer {
                round_of: r.u16()?,
                uid: r.text(MAX_UID_BYTES)?,
                sha256: r.array()?,
                title: r.text(MAX_TITLE_BYTES)?,
                mode: Mode::from_code(r.u8()?).ok_or(WireError::Range)?,
                laps: match r.opt_u32()? {
                    Some(n) if !(1..=999).contains(&n) => return Err(WireError::Range),
                    n => n,
                },
                races: r.u8()?,
                model: r.flag()?,
                size: r.opt_u32()?,
                modes: get_tags(&mut r)?,
                options: get_options(&mut r)?,
            }),
            2 => ToClient::Player(PlayerInfo { id: player_id(&mut r)?, online: r.flag()?, role: role(&mut r)?, ready: r.flag()?, key: Id(r.array()?), name: r.text(MAX_NAME_BYTES)? }),
            3 => ToClient::Left { id: player_id(&mut r)? },
            4 => {
                let phase = Phase::from_code(r.u8()?).ok_or(WireError::Range)?;
                let (round, go_ms, ends, end) = (r.u16()?, r.time()?, r.flag()?, r.time()?);
                ToClient::Phase(PhaseInfo { phase, round, go_ms, end_ms: ends.then_some(end) })
            }
            5 => {
                let (round, go_ms, at, of) = (r.u16()?, r.time()?, r.u8()?, r.u8()?);
                if usize::from(of) > MAX_PLAYERS || at > 0 && at >= of {
                    return Err(WireError::Range);
                }
                ToClient::Go { round, go_ms, place: (of > 0).then_some((at, of)) }
            }
            6 => ToClient::Score(ScoreRow {
                player: player_id(&mut r)?,
                points: r.u32()?,
                last_points: r.u32()?,
                last_ms: r.opt_u32()?,
                best_ms: r.opt_u32()?,
                verified: r.flag()?,
            }),
            7 => ToClient::WantProof { run: r.u16()? },
            8 => ToClient::Rejected { player: player_id(&mut r)?, time_ms: r.u32()? },
            9 => {
                let (round, team_ms, n) = (r.u16()?, r.opt_u32()?, usize::from(r.u8()?));
                if n > MAX_PLAYERS {
                    return Err(WireError::Range);
                }
                let row = |r: &mut Reader| Ok((player_id(r)?, Placed { place: r.u8()?.checked_sub(1), points: r.u16()?, time_ms: r.opt_u32()? }));
                ToClient::Result(RaceResult { round, team_ms, rows: (0..n).map(|_| row(&mut r)).collect::<Wire<_>>()? })
            }
            10 => ToClient::Mode { round_of: r.u16()?, index: mode_index(&mut r)?, data: mode_data(&mut r)? },
            _ => return Err(WireError::Kind),
        };
        r.end()?;
        Ok(m)
    }
}

impl ToServer {
    pub fn write(&self) -> Vec<u8> {
        let mut w = Writer::new();
        match self {
            ToServer::Ready { round_of, digest } => w.u8(1).u16(*round_of).u64(*digest),
            ToServer::NoTrack { round_of } => w.u8(2).u16(*round_of),
            ToServer::RunStart { run, start_ms } => w.u8(3).u16(*run).time(*start_ms),
            ToServer::Finish { run, time_ms } => w.u8(4).u16(*run).u32(*time_ms),
            ToServer::GiveUp { round } => w.u8(5).u16(*round),
            ToServer::Proof { run, last, bytes } => w.u8(6).u16(*run).flag(*last).bytes(&bytes[..bytes.len().min(PROOF_CHUNK)]),
            ToServer::Fetch { round_of } => w.u8(7).u16(*round_of),
            ToServer::Mark { ready } => w.u8(8).flag(*ready),
            ToServer::Mode { round_of, index, data } => w.u8(9).u16(*round_of).u8(*index).bytes(data),
        };
        w.buf
    }

    pub fn read(buf: &[u8]) -> Wire<ToServer> {
        let mut r = Reader::new(buf);
        let m = match r.u8()? {
            1 => ToServer::Ready { round_of: r.u16()?, digest: r.u64()? },
            2 => ToServer::NoTrack { round_of: r.u16()? },
            3 => ToServer::RunStart { run: r.u16()?, start_ms: r.time()? },
            4 => ToServer::Finish { run: r.u16()?, time_ms: r.u32()? },
            5 => ToServer::GiveUp { round: r.u16()? },
            6 => {
                let (run, last, bytes) = (r.u16()?, r.flag()?, r.rest());
                if bytes.len() > PROOF_CHUNK {
                    return Err(WireError::Range);
                }
                ToServer::Proof { run, last, bytes: bytes.to_vec() }
            }
            7 => ToServer::Fetch { round_of: r.u16()? },
            8 => ToServer::Mark { ready: r.flag()? },
            9 => ToServer::Mode { round_of: r.u16()?, index: mode_index(&mut r)?, data: mode_data(&mut r)? },
            _ => return Err(WireError::Kind),
        };
        r.end()?;
        Ok(m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::CarPose;

    fn packets() -> Vec<Packet<'static>> {
        vec![
            Packet::Hello { version: 1, nonce: 5 },
            Packet::Challenge { version: PROTOCOL, nonce: 5, stamp: 9, token: [3; 16], salt: [4; 16], password: true, physics: Some(18) },
            Packet::Open { nonce: 5, stamp: 9, token: [3; 16], first: [8; OPEN_BYTES] },
            Packet::Answer { nonce: 5, second: &[7; 96] },
            Packet::Finish { nonce: 5, last: &[6; 80] },
            Packet::Accept { nonce: 5, sealed: &[9; 300] },
            Packet::Refuse { nonce: 5, reason: Reason::Password },
            Packet::Data { conn: 77, sealed: &[0, 0] },
            Packet::Query { version: PROTOCOL, nonce: 5 },
            Packet::Game {
                version: PROTOCOL,
                nonce: 5,
                id: 6,
                server: Id([4; 32]),
                info: GameInfo { players: 2, max_players: 32, mode: Mode::Rounds, password: true, server: "s".repeat(MAX_NAME_BYTES), title: "t".repeat(MAX_TITLE_BYTES), physics: crate::PHYSICS },
            },
        ]
    }

    fn offer() -> TrackOffer {
        TrackOffer {
            round_of: 3,
            uid: "u".repeat(MAX_UID_BYTES),
            sha256: [7; 32],
            title: "t".repeat(MAX_TITLE_BYTES),
            mode: Mode::Rounds,
            laps: Some(5),
            races: 4,
            model: true,
            size: Some(1 << 20),
            modes: modes::DEFS.iter().map(Tag::of).collect(),
            options: Options {
                items: ItemOptions { allowed: Some("boost oil".into()), box_seconds: 10, checkpoints: 2 },
                portal: PortalOptions { distance: 100, own_only: true },
                coop: CoopOptions { help_after: 0 },
                collision: CollisionOptions { bounce: 60, spin: 70 },
                ..Options::default()
            },
        }
    }

    fn to_client() -> Vec<ToClient> {
        let row = |i: u8| (i, Placed { place: (i % 2 == 0).then_some(i), points: 10, time_ms: (i % 2 == 0).then_some(48_690) });
        vec![
            ToClient::Track(offer()),
            ToClient::Player(PlayerInfo { id: 4, online: true, role: Role::Owner, ready: true, key: Id([9; 32]), name: "A".into() }),
            ToClient::Result(RaceResult { round: 2, rows: (0..MAX_PLAYERS as u8).map(row).collect(), team_ms: Some(7) }),
            ToClient::Go { round: 2, go_ms: 99_000, place: Some((3, 4)) },
            ToClient::Left { id: 4 },
            ToClient::Phase(PhaseInfo { phase: Phase::Race, round: 2, go_ms: 1 << 33, end_ms: Some(1 << 34) }),
            ToClient::Go { round: 2, go_ms: 99_000, place: None },
            ToClient::Score(ScoreRow { player: 1, points: 10, last_points: 10, last_ms: Some(48_690), best_ms: None, verified: true }),
            ToClient::WantProof { run: 700 },
            ToClient::Rejected { player: 1, time_ms: 10 },
        ]
    }

    fn to_server() -> Vec<ToServer> {
        vec![
            ToServer::Ready { round_of: 1, digest: u64::MAX },
            ToServer::Fetch { round_of: 1 },
            ToServer::Mark { ready: true },
            ToServer::Mode { round_of: 1, index: 7, data: vec![1; modes::MAX_BYTES] },
            ToServer::NoTrack { round_of: 1 },
            ToServer::RunStart { run: 8, start_ms: 123 },
            ToServer::Finish { run: 8, time_ms: 48_690 },
            ToServer::GiveUp { round: 4 },
            ToServer::Proof { run: 8, last: true, bytes: vec![1; PROOF_CHUNK] },
        ]
    }

    #[test]
    fn everything_round_trips() {
        for p in packets() {
            assert_eq!(Packet::read(&p.write()), Ok(p.clone()));
        }
        for m in to_client() {
            assert!(m.write().len() <= MAX_MESSAGE);
            assert_eq!(ToClient::read(&m.write()), Ok(m));
        }
        for m in to_server() {
            assert!(m.write().len() <= MAX_MESSAGE);
            assert_eq!(ToServer::read(&m.write()), Ok(m));
        }
    }

    #[test]
    fn cut_and_extended_packets_are_refused() {
        for p in packets().into_iter().filter(|p| !matches!(p, Packet::Data { .. })) {
            let b = p.write();
            for n in 0..b.len() {
                assert!(Packet::read(&b[..n]).is_err(), "{p:?} cut to {n}");
            }
            assert!(Packet::read(&[&b[..], &[0]].concat()).is_err(), "{p:?} extended");
        }
        let messages = to_client().iter().map(ToClient::write).collect::<Vec<_>>();
        for b in messages {
            assert!((0..b.len()).all(|n| ToClient::read(&b[..n]).is_err()));
            assert!(ToClient::read(&[&b[..], &[0]].concat()).is_err());
        }
    }

    #[test]
    fn answers_to_unverified_addresses_are_shorter_than_the_question() {
        let all = packets();
        assert_eq!(all[0].write().len(), HELLO_BYTES);
        assert!(all[1].write().len() < HELLO_BYTES / 3 && all[6].write().len() < HELLO_BYTES / 3);
        assert_eq!(all[8].write().len(), HELLO_BYTES);
        assert!(all[9].write().len() < HELLO_BYTES, "the longest name and title");
    }

    #[test]
    fn a_game_of_another_version_is_recognised() {
        let mut b = Packet::Game { version: PROTOCOL + 1, nonce: 5, id: 6, server: Id::default(), info: GameInfo::default() }.write();
        b.extend([0xff; 9]);
        assert!(matches!(Packet::read(&b), Ok(Packet::Game { nonce: 5, id: 6, version, .. }) if version != PROTOCOL));
    }

    #[test]
    fn a_challenge_for_another_version_ends_where_it_did_in_the_first_one() {
        let c = |version, physics| Packet::Challenge { version, nonce: 5, stamp: 9, token: [3; 16], salt: [4; 16], password: true, physics };
        // Up to 0.4.2: magic, version, number, time, token, salt, password, and not a byte more.
        let b = c(PROTOCOL, None).write();
        assert_eq!((b.len(), u16::from_le_bytes([b[5], b[6]])), (1 + 4 + 2 + 8 + 8 + 16 + 16 + 1, PROTOCOL));
        assert_eq!(Packet::read(&b), Err(WireError::Truncated), "of the own version it has to be there");
        assert_eq!(Packet::read(&c(3, None).write()), Ok(c(3, None)));
        assert_eq!(Packet::read(&c(PROTOCOL + 1, Some(7)).write()), Ok(c(PROTOCOL + 1, None)), "whatever a newer one adds");
    }

    #[test]
    fn who_is_older_is_said_by_the_protocol_first() {
        assert_eq!(Reason::of_versions((4, 18), (4, 18)), None);
        for (program, server, why) in [((4, 17), (4, 18), Reason::Older), ((4, 19), (4, 18), Reason::Newer), ((4, 17), (5, 16), Reason::Older), ((4, 18), (3, 18), Reason::Newer)] {
            assert_eq!(Reason::of_versions(program, server), Some(why));
        }
    }

    /// Servers without a physics library only know the number in `lib.rs`; it must go along with the library.
    #[test]
    fn the_physics_asked_for_is_the_one_that_is_built() {
        let header = concat!(env!("CARGO_MANIFEST_DIR"), "/../../cpp/fv_shim/fv_shim.h");
        let text = std::fs::read_to_string(header).unwrap();
        let built = text.lines().find_map(|l| l.strip_prefix("#define FV_SHIM_ABI_VERSION ")).unwrap().trim().trim_end_matches('u').parse::<u16>().unwrap();
        assert!(built == crate::PHYSICS, "the library has version {built}: set PHYSICS in crates/tmf-mp/src/lib.rs to it");
    }

    #[test]
    fn a_full_server_fits_one_packet() {
        let states: Vec<_> = (0..MAX_PLAYERS as u8 - 1).map(|i| (i, Stamped { at_ms: 1000, run: 1, pose: CarPose::default(), ..Default::default() })).collect();
        let mut w = DataWriter::new(3);
        assert!(w.is_empty());
        assert!(w.states(&states) && w.message(65_535, &[1, 2, 3]) && !w.is_empty());
        w.ping(5);
        w.pong(6, 7);
        let b = w.finish();
        assert!(b.len() <= MAX_BODY, "{}", b.len());
        assert_eq!(Packet::Data { conn: 9, sealed: &[0; MAX_BODY + SEAL_BYTES] }.write().len(), MAX_PACKET);
        let d = Data::read(&b).unwrap();
        assert_eq!((d.ack, d.states.len(), d.ping, d.pong), (3, 31, Some(5), Some((6, 7))));
        assert_eq!(d.messages, [(65_535, &[1u8, 2, 3][..])]);
        assert!(!DataWriter::new(0).message(0, &[0; MAX_PACKET]));
    }

    #[test]
    fn everything_else_in_a_body_round_trips() {
        let mut w = DataWriter::new(1);
        assert!(w.stream(8, &[1, 2]) && w.mode(2, &[3]) && !w.mode(2, &[]));
        w.stream_ack(7);
        w.delays(&[(1, 40), (2, 250)]);
        w.bye(Reason::Kicked);
        let b = w.finish();
        let d = Data::read(&b).unwrap();
        assert_eq!((d.stream, d.modes, d.stream_ack), (vec![(8, &[1u8, 2][..])], vec![(2, &[3u8][..])], Some(7)));
        assert_eq!((d.delays, d.bye), (vec![(1, 40), (2, 250)], Some(Reason::Kicked)));
        assert!(DataWriter::new(0).stream(0, &[0; crate::stream::PART + 1]), "a whole step fits");
    }

    #[test]
    fn login_and_welcome_round_trip_and_fit() {
        let l = Login { name: "n".repeat(MAX_NAME_BYTES), resume: 5, desk: true, physics: 18 };
        assert_eq!(Login::read(&l.write()), Ok(l.clone()));
        let long = "s".repeat(MAX_NAME_BYTES);
        let w = Welcome { conn: 1, player: 2, resume: 3, resumed: true, state_hz: 30, role: Role::Admin, server: long.clone(), name: long, modes: offer().modes };
        assert_eq!(Welcome::read(&w.write()), Ok(w.clone()));
        // The key, two tags and the counter come on top.
        assert!(l.write().len() + 80 <= MAX_HANDSHAKE && w.write().len() + SEAL_BYTES <= MAX_HANDSHAKE);
    }

    #[test]
    fn a_bomb_in_the_list_does_not_lock_out_who_does_not_know_it() {
        let offer = |words: &str| {
            let mut o = Options::default();
            o.items.allow(ItemSet::parse(words).unwrap());
            TrackOffer { options: o, ..offer() }
        };
        let (with, without) = (offer("dart bomb"), offer("dart"));
        assert_eq!(with.digest(), without.digest());
        for t in [&with, &without, &offer("bomb"), &offer(&ItemSet::ALL.to_string())] {
            let b = ToClient::Track(t.clone()).write();
            assert_eq!(ToClient::read(&b), Ok(ToClient::Track(t.clone())));
        }
        // As 0.4.1 reads it: only words, whatever is around them.
        let mut w = Writer::new();
        put_options(&mut w, &with.options, true);
        assert_eq!(&w.buf[..7], b"\x01\x05 dart", "{:?}", w.buf);
    }

    #[test]
    fn a_digest_tells_what_is_different() {
        let o = offer();
        let mut turned = o.clone();
        turned.modes.reverse();
        assert_eq!(o.digest(), turned.digest(), "the order says nothing");
        let less = TrackOffer { modes: o.modes[1..].to_vec(), ..o.clone() };
        assert!([TrackOffer { laps: None, ..o.clone() }, TrackOffer { sha256: [8; 32], ..o.clone() }, TrackOffer { options: Options::default(), ..o.clone() }, less].iter().all(|x| x.digest() != o.digest()));
        assert!(o.unknown_modes().is_empty());
    }

    #[test]
    fn out_of_range_values_are_refused() {
        let hello = Packet::hello(1);
        assert!(Packet::read(&hello[..60]).is_err(), "a short hello could be amplified");
        assert!(ToClient::read(&ToClient::Left { id: 32 }.write()).is_err());
        assert!(ToClient::read(&[4, 99, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]).is_err());
        assert!(Data::read(&[0, 0, ITEM_STATES, 33]).is_err());
        assert!(Data::read(&[0, 0, ITEM_MESSAGE, 0, 0, 0xff, 0xff]).is_err());
        assert!(Data::read(&[0, 0, 99]).is_err() && Data::read(&[0, 0, ITEM_MODE, 8, 1, 0, 0]).is_err());
        assert!(ToClient::read(&ToClient::Go { round: 1, go_ms: 1, place: Some((4, 4)) }.write()).is_err());
    }
}
