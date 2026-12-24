//! Session logic of the server, without sockets: packets and the time come in, packets go out.
//!
//! A stranger can only reach the handshake: it keeps nothing and answers with less than it received until the address
//! has proven itself with a token. Only then the server computes a key exchange and remembers the half-open login, for
//! a few seconds and a fixed number of them. Everything after that belongs to a slot with fixed limits.
//!
//! What is played and who decides about it is in [`ops`].

mod ops;
mod talk;

pub use ops::line as log_line;

use crate::admin::{Forgetful, MAX_JSON, MAX_UPLOAD, Person, Reply, Request, Role, Settings, Store};
use crate::crypto::{self, Hash};
use crate::flow::{AutoStart, Flow, FlowEvent, FlowSettings, Mode, Phase};
use crate::game::Lobby;
use crate::identity::password_key;
use crate::inputs::{InputLog, MAX_PROOF_BYTES};
use crate::lan;
use crate::limit::{Bucket, Gate, Source};
use crate::modes::{self, Out, ServerMode, Setup, Tag};
use crate::msg::{Data, DataWriter, GameInfo, Login, Packet, PhaseInfo, PlayerInfo, Reason, ScoreRow, ToClient, ToServer, TrackOffer, Welcome};
use crate::pairing::Pairing;
use crate::people::People;
use crate::reliable::Channel;
use crate::secure::{Callee, Id, Identity, OPEN_BYTES, Session};
use crate::state::Stamped;
use crate::stream::{Kind, Stream};
use crate::track::Track;
use crate::verify::{Job, Verdict, Verifier};
use crate::walls::{Loader, Mesh, Scenes, Solid};
use crate::{MAX_PLAYERS, PROTOCOL};
use ops::Play;
use talk::Talk;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use tmf_modes::options::Options;

pub struct ServerConfig {
    pub settings: Settings,
    /// The server's key: what players recognise it by.
    pub me: Identity,
    /// Owner from the start: the player who runs the server from the own program.
    pub owner: Option<Id>,
    pub people: Vec<Person>,
    /// Players from one address (a household shares one).
    pub per_address: usize,
    /// States passed on per second; above 16 players two thirds of it.
    pub state_hz: u8,
    /// Waiting times; mode, limits and points come from the game.
    pub flow: FlowSettings,
    /// For the status page.
    pub port: u16,
    pub version: String,
}

impl Default for ServerConfig {
    fn default() -> Self {
        ServerConfig {
            settings: Settings::default(),
            me: Identity::new(),
            owner: None,
            people: Vec::new(),
            per_address: 8,
            state_hz: 30,
            flow: FlowSettings::default(),
            port: 0,
            version: env!("CARGO_PKG_VERSION").into(),
        }
    }
}

pub type Outbox = Vec<(SocketAddr, Vec<u8>)>;

#[derive(Clone, Debug, PartialEq)]
pub enum ServerEvent {
    Joined { player: u8, name: String, from: SocketAddr },
    Resumed { player: u8, name: String },
    /// Connection lost, the place is kept for [`HOLD_US`].
    Lost { player: u8, name: String },
    Left { player: u8, name: String, reason: Reason },
    Refused { from: SocketAddr, reason: Reason },
    Track { uid: String, title: String },
    Phase(PhaseInfo),
    Finished { name: String, time_ms: u32 },
    Rejected { name: String, time_ms: u32 },
    /// End of a round or a match, best first.
    Result(Vec<(String, ScoreRow)>),
    /// Something an admin did, or that went wrong. Without addresses.
    Note(String),
    /// The one-time code was the right one and is void now.
    CodeUsed,
    /// The owner wants the program to end.
    Stop,
}

const TOKEN_LIFE_US: u64 = 10_000_000;
const TIMEOUT_US: u64 = 5_000_000;
/// A lost player can come back to their score this long.
const HOLD_US: u64 = 60_000_000;
const KEEPALIVE_US: u64 = 250_000;
/// Half-open logins: life, all together, from one source.
const PENDING_US: u64 = 5_000_000;
const MAX_PENDING: usize = 64;
const PENDING_PER_SOURCE: usize = 4;
/// Packets per second and burst of one player.
const PACKETS: (f64, f64) = (250.0, 500.0);
/// Requests to the server and messages of modes, per second and burst of one player.
const REQUESTS: (f64, f64) = (5.0, 16.0);
const MODE_MESSAGES: (f64, f64) = (20.0, 60.0);
const MAX_STRIKES: u32 = 10;
const QUEUE: usize = 1024;
/// States older or newer than this are nonsense, ms.
const STATE_AGE_MS: u64 = 2000;
const STATE_AHEAD_MS: u64 = 500;
const PACKETS_PER_TICK: usize = 4;
/// Steps of a stream (1 kB each) per second for everybody together: between the races, and beside one.
const STREAM_IDLE: f64 = 800.0;
const STREAM_RACE: f64 = 100.0;
/// Finishes of one player whose inputs are on the way.
const MAX_PROOFS: usize = 4;
/// Numbers of the seats for people who only administer; they follow those of the players.
const DESKS: std::ops::Range<u8> = MAX_PLAYERS as u8..MAX_PLAYERS as u8 + 4;
/// Time to enter the pairing code at such a seat.
const PAIR_US: u64 = 60_000_000;
/// Unread events kept.
const MAX_EVENTS: usize = 1024;
const PING_US: u64 = 1_000_000;
const DELAYS_US: u64 = 2_000_000;
/// Names are stored at most this often.
const SAVE_US: u64 = 10_000_000;
/// A round trip above the owner's limit is suffered this long.
const SLOW_US: u64 = 10_000_000;

struct Pending {
    addr: SocketAddr,
    nonce: u64,
    ends_us: u64,
    callee: Callee,
    answer: Vec<u8>,
}

struct Proof {
    run: u16,
    time_ms: u32,
    bytes: Vec<u8>,
}

/// Everything that is new with each connection.
struct Line {
    conn: u64,
    nonce: u64,
    addr: SocketAddr,
    session: Session,
    /// Sent again when the client repeats its last handshake message.
    accept: Vec<u8>,
    last_seen_us: u64,
    last_sent_us: u64,
    pong: Option<u64>,
    next_ping_us: u64,
    ping_sent_us: Option<u64>,
}

struct Slot {
    key: Id,
    resume: u64,
    name: String,
    line: Line,
    since_us: u64,
    channel: Channel,
    stream: Stream,
    lost_us: Option<u64>,
    budget: Bucket,
    requests: Bucket,
    mode_messages: Bucket,
    strikes: u32,
    /// Smoothed round trip, 0 = unknown.
    ping_ms: f32,
    slow_since_us: Option<u64>,
    state: Option<Stamped>,
    fresh: bool,
    /// Has the current track and its modes: gets their messages.
    loaded: bool,
    /// Finishes whose inputs are being fetched, oldest first.
    proofs: Vec<Proof>,
    /// Asked for the file of the current track.
    wants_file: bool,
    /// The lobby has changed since it was last sent.
    lobby_due: bool,
    /// Has asked for chat and ballots.
    listens: bool,
    /// The ballot has changed since it was last sent.
    ballot_due: bool,
    /// Set once the player has to go.
    kick: Option<Reason>,
}

impl Slot {
    fn online(&self) -> bool {
        self.lost_us.is_none()
    }

    fn send(&mut self, m: &[u8]) {
        if !self.channel.push(m.to_vec()) {
            self.kick.get_or_insert(Reason::Timeout);
        }
    }

    fn reply(&mut self, r: &Reply) {
        let mut json = r.to_json();
        if json.len() > MAX_JSON {
            json = Reply::error(crate::admin::Refusal::Limit, "the answer is too long").to_json();
        }
        if !self.stream.send(Kind::Reply, json.into()) {
            self.kick.get_or_insert(Reason::Protocol);
        }
    }
}

fn is_player(id: u8) -> bool {
    usize::from(id) < MAX_PLAYERS
}

struct Running {
    mode: Box<dyn ServerMode>,
    latest: Option<Vec<u8>>,
}

pub struct Server {
    cfg: ServerConfig,
    store: Box<dyn Store>,
    people: People,
    pairing: Pairing,
    log: VecDeque<String>,
    play: Play,
    /// The track that is on.
    current: Arc<Track>,
    /// Its modes, in the order of [`TrackOffer::modes`].
    tags: Vec<Tag>,
    options: Options,
    running: Vec<Running>,
    round_of: u16,
    /// The file as it is passed on, read when the first player asks for it.
    file: Option<(Hash, Arc<[u8]>)>,
    /// The same while it is being read, beside the server's thread.
    reading: Option<(Hash, Receiver<Result<Vec<u8>, String>>)>,
    /// Files from admins being read in full, and who sent them.
    uploads: Vec<(u8, Id, Receiver<(Result<Track, String>, Vec<u8>)>)>,
    /// Signs address tokens; new with every start.
    secret: Hash,
    /// Tells the games of a network apart; says nothing about the computer.
    id: u64,
    salt: [u8; 16],
    /// Without a password a key everybody knows: then anybody may join.
    psk: Hash,
    gate: Gate,
    pending: Vec<Pending>,
    slots: BTreeMap<u8, Slot>,
    conns: HashMap<u64, u8>,
    flow: Flow,
    verifier: Option<Box<dyn Verifier>>,
    /// Reads the faces of a track for the projectiles, from the first time that is needed.
    loader: Option<Loader>,
    scenes: Option<Scenes>,
    /// The last ones read.
    faces: Option<(Hash, Arc<Mesh>)>,
    jobs: HashMap<u64, (u8, u16)>,
    next_ticket: u64,
    next_states_us: u64,
    next_delays_us: u64,
    next_lobby_us: u64,
    /// Names and keys have changed since they were stored.
    people_due: bool,
    next_save_us: u64,
    lobby: Lobby,
    talk: Talk,
    stream_budget: Bucket,
    start_us: Option<u64>,
    from_outside: bool,
    events: Vec<ServerEvent>,
}

impl Server {
    /// `tracks`: the list tracks are taken from, see [`crate::game::Pick`]; may be empty.
    pub fn new(cfg: ServerConfig, tracks: Vec<Track>, verifier: Option<Box<dyn Verifier>>) -> Result<Server, String> {
        Server::with_store(cfg, tracks, verifier, Box::new(Forgetful))
    }

    pub fn with_store(mut cfg: ServerConfig, tracks: Vec<Track>, verifier: Option<Box<dyn Verifier>>, store: Box<dyn Store>) -> Result<Server, String> {
        cfg.settings.check()?;
        cfg.per_address = cfg.per_address.max(1);
        cfg.state_hz = cfg.state_hz.clamp(10, 60);
        let mut people = People::load(&cfg.people);
        if let Some(o) = cfg.owner {
            people.set_role(o, Role::Owner)?;
        }
        let (play, why) = Play::new(tracks, &cfg.settings);
        let current = play.current();
        let salt = crypto::random();
        let mut s = Server {
            flow: Flow::new(ops::flow_settings(&cfg.flow, &cfg.settings, &play.game), current.info, false),
            psk: psk_of(&cfg.settings, &salt),
            store,
            people,
            pairing: Pairing::new(0),
            log: VecDeque::new(),
            tags: Vec::new(),
            options: Options::default(),
            running: Vec::new(),
            round_of: 1,
            file: None,
            reading: None,
            uploads: Vec::new(),
            secret: crypto::random(),
            id: crypto::random_id(),
            salt,
            gate: Gate::new(),
            pending: Vec::new(),
            slots: BTreeMap::new(),
            conns: HashMap::new(),
            verifier,
            loader: None,
            scenes: None,
            faces: None,
            jobs: HashMap::new(),
            next_ticket: 1,
            next_states_us: 0,
            next_delays_us: 0,
            next_lobby_us: 0,
            people_due: false,
            next_save_us: 0,
            lobby: Lobby::default(),
            talk: Talk::default(),
            stream_budget: Bucket::full(10.0, 0),
            start_us: None,
            from_outside: false,
            events: Vec::new(),
            current,
            play,
            cfg,
        };
        s.announce_track(0);
        if let Some(why) = why {
            s.event(ServerEvent::Note(format!("waiting in the lobby: {why}")));
        }
        Ok(s)
    }

    /// For a server that has the game data: with it projectiles also know the walls of challenge files. Before the start.
    pub fn read_scenes(&mut self, scenes: Scenes) {
        (self.scenes, self.loader) = (Some(scenes), None);
        self.load_faces();
    }

    pub fn key(&self) -> Id {
        self.cfg.me.id()
    }

    pub fn take_events(&mut self) -> Vec<ServerEvent> {
        std::mem::take(&mut self.events)
    }

    pub fn players(&self) -> usize {
        self.seated().filter(|(_, s)| s.online()).count()
    }

    /// The players, without those who only administer.
    fn seated(&self) -> impl Iterator<Item = (u8, &Slot)> {
        self.slots.iter().map(|(id, s)| (*id, s)).filter(|(id, _)| is_player(*id))
    }

    pub fn has_owner(&self) -> bool {
        self.people.has_owner()
    }

    /// The code that makes its sender the owner; valid until it is used or the server ends.
    pub fn first_code(&mut self) -> String {
        self.pairing.issue(None)
    }

    fn event(&mut self, e: ServerEvent) {
        if let Some(line) = ops::line(&e) {
            self.log.push_back(line);
            if self.log.len() > crate::admin::LOG_LINES {
                self.log.pop_front();
            }
        }
        if self.events.len() < MAX_EVENTS {
            self.events.push(e);
        }
    }

    // ---------------------------------------------------------------- packets in

    pub fn receive(&mut self, now_us: u64, from: SocketAddr, bytes: &[u8], out: &mut Outbox) {
        match Packet::read(bytes) {
            Ok(Packet::Hello { nonce, .. }) => {
                if self.gate.allow(Source::of(from), now_us) {
                    // The version is in the answer: a client of another version says so itself.
                    let token = self.token(from, nonce, now_us);
                    let password = self.cfg.settings.password.is_some();
                    out.push((from, Packet::Challenge { version: PROTOCOL, nonce, stamp: now_us, token, salt: self.salt, password }.write()));
                }
            }
            Ok(Packet::Open { nonce, stamp, token, first }) => {
                let known = crypto::same(&self.token(from, nonce, stamp), &token) && now_us.checked_sub(stamp).is_some_and(|age| age < TOKEN_LIFE_US);
                if known && self.gate.allow(Source::of(from), now_us) {
                    out.extend(self.open(now_us, from, nonce, stamp, &first).map(|p| (from, p)));
                }
            }
            Ok(Packet::Finish { nonce, last }) => {
                // The answer was lost: the same one again.
                if let Some(s) = self.slots.values().find(|s| s.line.addr == from && s.line.nonce == nonce && s.online()) {
                    if self.gate.allow(Source::of(from), now_us) {
                        out.push((from, s.line.accept.clone()));
                    }
                    return;
                }
                let Some(i) = self.pending.iter().position(|p| p.addr == from && p.nonce == nonce) else { return };
                let p = self.pending.swap_remove(i);
                let answer = match self.login(now_us, from, nonce, p.callee, last, out) {
                    Ok(accept) => accept,
                    Err(reason) => {
                        self.event(ServerEvent::Refused { from, reason });
                        Packet::Refuse { nonce, reason }.write()
                    }
                };
                out.push((from, answer));
            }
            Ok(Packet::Data { conn, sealed }) => self.data(now_us, from, conn, sealed),
            Ok(Packet::Query { nonce, .. }) => {
                if self.cfg.settings.visible_in_lan && lan::is_local(from.ip()) && self.gate.allow(Source::of(from), now_us) {
                    out.push((from, Packet::Game { version: PROTOCOL, nonce, id: self.id, server: self.key(), info: self.info() }.write()));
                }
            }
            Ok(Packet::Game { .. } | Packet::Challenge { .. } | Packet::Answer { .. } | Packet::Accept { .. } | Packet::Refuse { .. }) | Err(_) => {}
        }
    }

    fn info(&self) -> GameInfo {
        GameInfo {
            players: self.players() as u8,
            max_players: self.cfg.settings.max_players as u8,
            mode: self.play.game.session,
            password: self.cfg.settings.password.is_some(),
            server: self.cfg.settings.name.clone(),
            title: self.current.title.clone(),
        }
    }

    fn token(&self, addr: SocketAddr, nonce: u64, stamp: u64) -> [u8; 16] {
        let ip = match addr.ip().to_canonical() {
            std::net::IpAddr::V4(a) => a.to_ipv6_mapped().octets(),
            std::net::IpAddr::V6(a) => a.octets(),
        };
        let full = crypto::hmac(&self.secret, &[&ip, &addr.port().to_le_bytes(), &nonce.to_le_bytes(), &stamp.to_le_bytes()]);
        let mut t = [0u8; 16];
        t.copy_from_slice(&full[..16]);
        t
    }

    /// Only a connection from the address it was made for: a change of address goes through the handshake again,
    /// otherwise a player could direct the server's stream at a third party.
    fn slot_of(&self, conn: u64, from: SocketAddr) -> Option<u8> {
        let id = *self.conns.get(&conn)?;
        self.slots.get(&id).filter(|s| s.line.addr == from && s.online()).map(|_| id)
    }

    /// First half of a login: the server shows its key.
    fn open(&mut self, now_us: u64, from: SocketAddr, nonce: u64, stamp: u64, first: &[u8; OPEN_BYTES]) -> Option<Vec<u8>> {
        if let Some(p) = self.pending.iter().find(|p| p.addr == from && p.nonce == nonce) {
            return Some(p.answer.clone());
        }
        let source = Source::of(from);
        if self.gate.blocked(source, now_us) {
            return Some(Packet::Refuse { nonce, reason: Reason::Blocked }.write());
        }
        self.pending.retain(|p| p.ends_us > now_us);
        if self.pending.len() >= MAX_PENDING || self.pending.iter().filter(|p| Source::of(p.addr) == source).count() >= PENDING_PER_SOURCE {
            // The client asks again.
            return None;
        }
        let (callee, second) = Callee::answer(&self.cfg.me, &self.psk, nonce, stamp, first)?;
        let answer = Packet::Answer { nonce, second: &second }.write();
        self.pending.push(Pending { addr: from, nonce, ends_us: now_us + PENDING_US, callee, answer: answer.clone() });
        Some(answer)
    }

    /// Second half: who is it, and may they come in?
    fn login(&mut self, now_us: u64, from: SocketAddr, nonce: u64, callee: Callee, last: &[u8], out: &mut Outbox) -> Result<Vec<u8>, Reason> {
        let source = Source::of(from);
        let Some((key, payload, session)) = callee.finish(last) else {
            if self.cfg.settings.password.is_none() {
                return Err(Reason::Protocol);
            }
            self.gate.wrong_password(source, now_us);
            return Err(Reason::Password);
        };
        let login = Login::read(&payload).map_err(|_| Reason::Protocol)?;
        let role = self.people.role(&key);
        // Before there is an owner, whoever has the one-time code must be able to come in.
        let open = self.pairing.is_open(now_us);
        let founding = open && !self.people.has_owner();
        if role == Role::Banned {
            return Err(Reason::Banned);
        }
        if login.desk && role < Role::Admin && !open || !login.desk && self.cfg.settings.friends_only && !self.people.is_invited(&key) && !founding {
            return Err(Reason::NotInvited);
        }
        self.from_outside |= crate::addresses::is_public(from.ip());
        let line = Line { conn: crypto::random_id(), nonce, addr: from, session, accept: Vec::new(), last_seen_us: now_us, last_sent_us: 0, pong: None, next_ping_us: now_us, ping_sent_us: None };
        // One seat per key, and one to administer from.
        if let Some(id) = self.slots.iter().find(|(id, s)| s.key == key && is_player(**id) != login.desk).map(|(id, _)| *id) {
            let goes_on = login.resume != 0 && self.slots[&id].resume == login.resume;
            self.take_seat_again(id, line, goes_on, now_us, out);
            return Ok(self.accept(id, goes_on));
        }
        if self.slots.values().filter(|s| s.online() && Source::of(s.line.addr) == source).count() >= self.cfg.per_address {
            return Err(Reason::Full);
        }
        if !login.desk && self.seated().count() >= self.cfg.settings.max_players {
            // A place kept for somebody who is gone goes to whoever is here.
            let gone = self.seated().filter_map(|(id, s)| Some((s.lost_us?, id))).min();
            match gone {
                Some((_, id)) => self.remove(id, Reason::Timeout),
                None => return Err(Reason::Full),
            }
        }
        let mut seats = if login.desk { DESKS } else { 0..MAX_PLAYERS as u8 };
        let id = seats.find(|i| !self.slots.contains_key(i)).ok_or(Reason::Full)?;
        let name = if login.desk {
            crate::name::clean(&login.name).unwrap_or_default()
        } else {
            // Two keys may show the same mark behind a name.
            crate::name::unique(&self.people.name_for(key, &login.name), self.slots.values().map(|s| s.name.as_str()))
        };
        self.conns.insert(line.conn, id);
        let slot = Slot {
            key,
            resume: crypto::random_id(),
            name: name.clone(),
            line,
            since_us: now_us,
            channel: Channel::new(QUEUE),
            stream: Stream::default(),
            lost_us: None,
            budget: Bucket::full(PACKETS.1, now_us),
            requests: Bucket::full(REQUESTS.1, now_us),
            mode_messages: Bucket::full(MODE_MESSAGES.1, now_us),
            strikes: 0,
            ping_ms: 0.0,
            slow_since_us: None,
            state: None,
            fresh: false,
            loaded: false,
            proofs: Vec::new(),
            wants_file: false,
            lobby_due: true,
            listens: false,
            ballot_due: false,
            kick: None,
        };
        self.slots.insert(id, slot);
        if login.desk {
            return Ok(self.accept(id, false));
        }
        self.flow.join(id);
        self.welcome(id);
        let news = self.player(id);
        self.broadcast_but(id, &ToClient::Player(news));
        self.people_due = true;
        self.event(ServerEvent::Joined { player: id, name, from });
        Ok(self.accept(id, false))
    }

    fn accept(&mut self, id: u8, resumed: bool) -> Vec<u8> {
        let state_hz = self.state_hz();
        let modes = self.cfg.settings.modes.names().filter_map(modes::def).map(Tag::of).chain(self.switches().tags()).collect();
        let server = self.cfg.settings.name.clone();
        let Some(s) = self.slots.get_mut(&id) else { return Vec::new() };
        let w = Welcome { conn: s.line.conn, player: if is_player(id) { id } else { 0 }, resume: s.resume, resumed, state_hz, role: self.people.role(&s.key), server, name: s.name.clone(), modes };
        s.line.accept = Packet::Accept { nonce: s.line.nonce, sealed: &s.line.session.seal(&w.write()) }.write();
        s.line.accept.clone()
    }

    /// The same player, from a new address or connection. `goes_on`: the same program after an interruption, the message
    /// queues of both sides go on where they were; otherwise it knows nothing yet.
    fn take_seat_again(&mut self, id: u8, line: Line, goes_on: bool, now_us: u64, out: &mut Outbox) {
        self.conns.insert(line.conn, id);
        let Some(s) = self.slots.get_mut(&id) else { return };
        self.conns.remove(&s.line.conn);
        if !goes_on {
            if s.online() {
                out.push((s.line.addr, goodbye(s, Reason::Replaced)));
            }
            s.resume = crypto::random_id();
            (s.channel, s.stream) = (Channel::new(QUEUE), Stream::default());
            (s.state, s.fresh, s.loaded, s.wants_file, s.listens) = (None, false, false, false, false);
            s.proofs.clear();
            s.kick = None;
        }
        s.line = line;
        (s.lobby_due, s.ballot_due) = (true, s.listens);
        s.slow_since_us = None;
        let (name, was_lost) = (s.name.clone(), s.lost_us.take().is_some());
        if !is_player(id) {
            return;
        }
        if !goes_on {
            self.flow.restarted(id);
            self.each_mode(|m, out| m.leave(id, false, out));
            self.welcome(id);
        }
        if was_lost {
            self.flow.set_online(id, true, now_us / 1000);
            self.ballot_news();
            if goes_on && self.flow.is_racing(id) {
                self.each_mode(|m, out| m.enter(id, out));
            }
        }
        if was_lost || !goes_on {
            let news = self.player(id);
            self.broadcast(&ToClient::Player(news));
            self.event(ServerEvent::Resumed { player: id, name });
        }
    }

    fn player(&self, id: u8) -> PlayerInfo {
        self.slots.get(&id).map_or_else(PlayerInfo::default, |s| PlayerInfo { id, online: s.online(), role: self.people.role(&s.key), ready: self.flow.is_marked(id), key: s.key, name: s.name.clone() })
    }

    /// Everything a new player has to know.
    fn welcome(&mut self, id: u8) {
        let mut all = vec![ToClient::Track(self.offer())];
        for (other, _) in self.seated() {
            all.push(ToClient::Player(self.player(other)));
            all.extend(self.flow.score(other).map(ToClient::Score));
        }
        all.extend(self.flow.results().iter().cloned().map(ToClient::Result));
        all.push(ToClient::Phase(self.flow.info()));
        if let Some(s) = self.slots.get_mut(&id) {
            all.iter().for_each(|m| s.send(&m.write()));
        }
    }

    fn offer(&self) -> TrackOffer {
        let t = &self.current;
        TrackOffer {
            round_of: self.round_of,
            uid: t.uid.clone(),
            sha256: t.sha256,
            title: t.title.clone(),
            mode: self.flow.settings.mode,
            laps: Flow::forced_laps(&self.flow.settings, &t.info),
            races: self.play.races(),
            model: t.model,
            size: self.shares().then_some(t.size as u32),
            modes: self.tags.clone(),
            options: self.options.clone(),
        }
    }

    /// Whether the current track goes to players who lack it.
    fn shares(&self) -> bool {
        self.cfg.settings.share_tracks && !self.play.is_empty() && self.current.may_be_shared()
    }

    fn broadcast(&mut self, m: &ToClient) {
        let bytes = m.write();
        self.slots.range_mut(..DESKS.start).for_each(|(_, s)| s.send(&bytes));
    }

    fn broadcast_but(&mut self, but: u8, m: &ToClient) {
        let bytes = m.write();
        self.slots.range_mut(..DESKS.start).filter(|(id, _)| **id != but).for_each(|(_, s)| s.send(&bytes));
    }

    fn send_to(&mut self, id: u8, m: &ToClient) {
        if let Some(s) = self.slots.get_mut(&id) {
            s.send(&m.write());
        }
    }

    fn remove(&mut self, id: u8, reason: Reason) {
        let Some(s) = self.slots.remove(&id) else { return };
        self.conns.remove(&s.line.conn);
        if !is_player(id) {
            return;
        }
        self.jobs.retain(|_, (p, _)| *p != id);
        self.flow.leave(id);
        self.play.forget(id);
        self.vote_left(id);
        self.each_mode(|m, out| m.leave(id, true, out));
        self.broadcast(&ToClient::Left { id });
        self.event(ServerEvent::Left { player: id, name: s.name, reason });
    }

    fn strike(&mut self, id: u8) {
        if let Some(s) = self.slots.get_mut(&id) {
            s.strikes += 1;
            if s.strikes >= MAX_STRIKES {
                s.kick.get_or_insert(Reason::Protocol);
            }
        }
    }

    fn break_off(&mut self, id: u8) {
        if let Some(s) = self.slots.get_mut(&id) {
            s.kick.get_or_insert(Reason::Protocol);
        }
    }

    fn data(&mut self, now_us: u64, from: SocketAddr, conn: u64, sealed: &[u8]) {
        let Some(id) = self.slot_of(conn, from) else { return };
        let Some(s) = self.slots.get_mut(&id) else { return };
        if !s.budget.take(PACKETS.0, PACKETS.1, now_us) {
            return;
        }
        // Not from this player: forged, damaged or repeated on the way. They cannot help it.
        let Some(body) = s.line.session.open(sealed) else { return };
        let Ok(d) = Data::read(&body) else { return self.strike(id) };
        let now_ms = now_us / 1000;
        s.line.last_seen_us = now_us;
        s.line.pong = d.ping.or(s.line.pong);
        if let Some((sent, _)) = d.pong
            && s.line.ping_sent_us == Some(sent)
        {
            s.line.ping_sent_us = None;
            let trip = now_us.saturating_sub(sent) as f32 / 1000.0;
            s.ping_ms = if s.ping_ms == 0.0 { trip } else { s.ping_ms + (trip - s.ping_ms) * 0.2 };
        }
        s.channel.acked(d.ack);
        if let Some(ack) = d.stream_ack {
            s.stream.acked(ack);
        }
        let mut news = None;
        for (_, state) in d.states.into_iter().take(usize::from(is_player(id))) {
            let sane = state.at_ms + STATE_AGE_MS >= now_ms && state.at_ms <= now_ms + STATE_AHEAD_MS;
            if sane && s.state.is_none_or(|o| state.at_ms > o.at_ms) {
                (s.state, s.fresh) = (Some(state), true);
                news = Some(state);
            }
        }
        let admin = self.people.role(&s.key) >= Role::Admin;
        let mut things = Vec::new();
        for (seq, step) in d.stream {
            let most = |k| match k {
                Kind::Request => MAX_JSON,
                Kind::Track if admin => MAX_UPLOAD,
                Kind::Track | Kind::Reply => 0,
            };
            match s.stream.receive(seq, step, most) {
                Ok(t) => things.extend(t),
                Err(_) => return self.break_off(id),
            }
        }
        let messages: Vec<Vec<u8>> = d.messages.into_iter().flat_map(|(seq, m)| s.channel.receive(seq, m)).collect();
        let bye = d.bye.is_some();
        if let Some(state) = news.filter(|_| self.flow.is_racing(id)) {
            self.each_mode(|m, _| m.state(id, &state, now_ms));
        }
        for (index, data) in d.modes.iter().filter(|_| is_player(id)) {
            // Not worth a strike: it may belong to the track before.
            let _ = self.mode_message(id, *index, data, now_us);
        }
        for m in messages {
            match ToServer::read(&m) {
                Ok(_) if !is_player(id) => {}
                Ok(m) => self.message(id, m, now_us),
                Err(_) => return self.break_off(id),
            }
        }
        for (kind, bytes) in things {
            self.request(id, kind, bytes, now_us);
        }
        if bye {
            self.remove(id, Reason::Closed);
        }
    }

    fn request(&mut self, id: u8, kind: Kind, bytes: Vec<u8>, now_us: u64) {
        let Some(s) = self.slots.get_mut(&id) else { return };
        if !s.requests.take(REQUESTS.0, REQUESTS.1, now_us) {
            return s.reply(&Reply::error(crate::admin::Refusal::Limit, "too many requests"));
        }
        let key = s.key;
        if kind == Kind::Track {
            // Reading a large model takes longer than the race can wait.
            let (tx, rx) = channel();
            self.uploads.push((id, key, rx));
            std::thread::spawn(move || drop(tx.send((Track::from_bytes(&bytes, Path::new("")), bytes))));
            return;
        }
        let reply = match Request::from_json(&bytes) {
            Ok(r) => self.ask(self.people.role(&key), Some(id), r, now_us),
            Err(e) => Reply::error(crate::admin::Refusal::Request, e),
        };
        if let Some(s) = self.slots.get_mut(&id) {
            s.reply(&reply);
        }
    }

    fn message(&mut self, id: u8, m: ToServer, now_us: u64) {
        let now_ms = now_us / 1000;
        match m {
            ToServer::Ready { round_of, digest } if round_of == self.round_of => {
                // Somebody who computes with other numbers than the rest would only spoil the race.
                let same = digest == self.offer().digest();
                self.flow.ready(id, same);
                if same && let Some(s) = self.slots.get_mut(&id).filter(|s| !s.loaded) {
                    s.loaded = true;
                    self.tell_modes(id);
                }
            }
            ToServer::NoTrack { round_of } if round_of == self.round_of => {
                self.flow.ready(id, false);
                if let Some(s) = self.slots.get_mut(&id) {
                    s.loaded = false;
                }
            }
            ToServer::Fetch { round_of } if round_of == self.round_of => {
                if let Some(s) = self.slots.get_mut(&id) {
                    s.wants_file = !s.stream.sends(Kind::Track);
                }
            }
            ToServer::Ready { .. } | ToServer::NoTrack { .. } | ToServer::Fetch { .. } => {}
            ToServer::Mark { ready } => {
                if self.flow.mark(id, ready) {
                    let p = self.player(id);
                    self.broadcast(&ToClient::Player(p));
                }
            }
            ToServer::Mode { round_of, index, data } => {
                if round_of == self.round_of && self.mode_message(id, index, &data, now_us).is_none() {
                    self.strike(id);
                }
            }
            ToServer::RunStart { run, start_ms } => self.flow.run_started(id, run, start_ms, now_ms),
            ToServer::GiveUp { round } => {
                self.flow.give_up(id, round);
                if self.flow.settings.mode.together() {
                    self.each_mode(|m, out| m.leave(id, false, out));
                }
            }
            ToServer::Finish { run, time_ms } => {
                if self.flow.finished(id, run, time_ms, now_ms) {
                    self.each_mode(|m, _| m.finished(id, time_ms));
                    let name = self.slots.get(&id).map(|s| s.name.clone()).unwrap_or_default();
                    self.event(ServerEvent::Finished { name, time_ms });
                }
            }
            ToServer::Proof { run, last, bytes } => {
                let Some(s) = self.slots.get_mut(&id) else { return };
                let Some(i) = s.proofs.iter().position(|p| p.run == run) else { return };
                s.proofs[i].bytes.extend_from_slice(&bytes);
                if s.proofs[i].bytes.len() > MAX_PROOF_BYTES {
                    s.proofs.remove(i);
                    self.flow.checked(id, run, Some(false));
                } else if last {
                    let p = s.proofs.remove(i);
                    self.check(id, p);
                }
            }
        }
    }

    /// Files on their way in and out; reading them happens beside this thread.
    fn read_files(&mut self, now_us: u64) {
        let mut ready = Vec::new();
        self.uploads.retain(|(id, key, rx)| match rx.try_recv() {
            Ok((track, bytes)) => {
                ready.push((*id, *key, track, bytes));
                false
            }
            Err(e) => e == TryRecvError::Empty,
        });
        for (id, key, track, bytes) in ready {
            let reply = self.take_upload(self.people.role(&key), track, &bytes, now_us);
            // Somebody else may have the seat by now.
            if let Some(s) = self.slots.get_mut(&id).filter(|s| s.key == key) {
                s.reply(&reply);
            }
        }
        if !self.slots.values().any(|s| s.wants_file) {
            return;
        }
        let want = self.current.sha256;
        if !self.shares() {
            self.slots.values_mut().for_each(|s| s.wants_file = false);
        } else if let Some((_, bytes)) = self.file.as_ref().filter(|(h, _)| *h == want) {
            for s in self.slots.values_mut().filter(|s| s.wants_file) {
                s.wants_file = !s.stream.send(Kind::Track, bytes.clone());
            }
        } else if let Some((hash, rx)) = &self.reading {
            let hash = *hash;
            match rx.try_recv() {
                Err(TryRecvError::Empty) => return,
                Ok(Ok(b)) => self.file = Some((hash, b.into())),
                failed => {
                    if hash == want {
                        self.slots.values_mut().for_each(|s| s.wants_file = false);
                        let why = failed.map(|r| r.err().unwrap_or_default()).unwrap_or_default();
                        self.event(ServerEvent::Note(format!("the track could not be read: {why}")));
                    }
                }
            }
            self.reading = None;
        } else {
            let (tx, rx) = channel();
            let track = self.current.clone();
            self.reading = Some((want, rx));
            std::thread::spawn(move || drop(tx.send(track.bytes())));
        }
    }

    fn check(&mut self, id: u8, p: Proof) {
        // Nobody finishes without inputs; a client that could not keep them all sends none.
        let Some(inputs) = InputLog::decode(&p.bytes).ok().filter(|l| !l.is_empty()) else {
            return self.flow.checked(id, p.run, Some(false));
        };
        let ticket = self.next_ticket;
        self.next_ticket += 1;
        let job = Job { ticket, track: self.current.path.clone(), time_ms: p.time_ms, inputs };
        if self.verifier.as_mut().is_some_and(|v| v.submit(job)) {
            self.jobs.insert(ticket, (id, p.run));
        } else {
            self.flow.checked(id, p.run, None);
        }
    }

    // ---------------------------------------------------------------- modes

    fn deliver(&mut self, index: usize, out: Out) {
        let (round_of, index8) = (self.round_of, index as u8);
        let packed = |data| ToClient::Mode { round_of, index: index8, data }.write();
        for data in out.all {
            let bytes = packed(data);
            self.slots.values_mut().filter(|s| s.loaded).for_each(|s| s.send(&bytes));
        }
        for (id, data) in out.one {
            if let Some(s) = self.slots.get_mut(&id).filter(|s| s.loaded) {
                s.send(&packed(data));
            }
        }
        if let (Some(l), Some(r)) = (out.latest, self.running.get_mut(index)) {
            r.latest = Some(l);
        }
    }

    fn each_mode(&mut self, mut f: impl FnMut(&mut dyn ServerMode, &mut Out)) {
        for i in 0..self.running.len() {
            let mut out = Out::default();
            f(self.running[i].mode.as_mut(), &mut out);
            self.deliver(i, out);
        }
    }

    /// `None`: against the rules.
    fn mode_message(&mut self, id: u8, index: u8, data: &[u8], now_us: u64) -> Option<()> {
        let i = usize::from(index);
        // Between the races there is nobody to read it.
        if self.running.is_empty() && i < self.tags.len() {
            return Some(());
        }
        let r = self.running.get_mut(i)?;
        if !self.slots.get_mut(&id)?.mode_messages.take(MODE_MESSAGES.0 * f64::from(self.cfg.state_hz) / 10.0, MODE_MESSAGES.1, now_us) {
            return Some(());
        }
        let mut out = Out::default();
        let ok = r.mode.message(id, data, now_us / 1000, &mut out);
        self.deliver(i, out);
        ok.ok()
    }

    /// What has happened so far, for a player who has just loaded the track.
    fn tell_modes(&mut self, id: u8) {
        let round_of = self.round_of;
        let all: Vec<Vec<u8>> = self.running.iter().enumerate().flat_map(|(i, r)| r.mode.news().into_iter().map(move |data| ToClient::Mode { round_of, index: i as u8, data }.write())).collect();
        if let Some(s) = self.slots.get_mut(&id) {
            all.iter().for_each(|m| s.send(m));
        }
    }

    /// Read ahead, as soon as a track with items is announced.
    fn load_faces(&mut self) {
        if !self.tags.iter().any(|t| t.name == "items") || self.play.is_empty() {
            self.faces = None;
            return;
        }
        if self.faces.as_ref().is_some_and(|(of, _)| *of == self.current.sha256) {
            return;
        }
        self.faces = None;
        if self.loader.is_none() {
            self.loader = Loader::new(self.scenes.take()).ok();
        }
        if let Some(l) = &self.loader {
            l.load(self.current.sha256, &self.current.path, self.current.model);
        }
    }

    fn take_faces(&mut self) {
        let Some((of, mesh)) = self.loader.as_ref().and_then(|l| l.poll()) else { return };
        if of != self.current.sha256 {
            return;
        }
        match mesh {
            Ok(m) => self.faces = Some((of, Arc::new(m))),
            Err(e) => self.event(ServerEvent::Note(format!("the walls of the track are not known, the players' programs tell where a projectile ends: {e}"))),
        }
    }

    /// New ones for every race.
    fn start_modes(&mut self, start_ms: u64) {
        let walls = self.faces.as_ref().filter(|(of, _)| *of == self.current.sha256).map(|(_, m)| Arc::new(Solid::new(m.clone())));
        let setup = Setup { session: self.flow.settings.mode, course: &self.current.course, options: self.options.clone(), start_ms, seed: crypto::random_id(), walls };
        self.running = self.tags.iter().filter_map(|t| modes::def(&t.name)).map(|d| Running { mode: (d.start)(&setup), latest: None }).collect();
    }

    // ---------------------------------------------------------------- time

    pub fn tick(&mut self, now_us: u64, out: &mut Outbox) {
        self.start_us.get_or_insert(now_us);
        self.drop_lost(now_us, out);
        self.take_faces();
        while let Some((ticket, verdict)) = self.verifier.as_mut().and_then(|v| v.poll()) {
            if let Some((id, run)) = self.jobs.remove(&ticket) {
                let right = match verdict {
                    Verdict::Right => Some(true),
                    Verdict::Wrong => Some(false),
                    Verdict::Unknown => None,
                };
                self.flow.checked(id, run, right);
            }
        }
        self.read_files(now_us);
        let now_ms = now_us / 1000;
        self.count_votes(now_ms);
        self.count_ballot(now_ms);
        self.flow.tick(now_ms);
        self.flow_events(now_ms);
        self.each_mode(|m, out| m.tick(now_ms, out));
        if now_us >= self.next_lobby_us {
            self.next_lobby_us = now_us + 100_000;
            self.tell_lobby();
            self.tell_talk();
        }
        if self.people_due && now_us >= self.next_save_us {
            self.next_save_us = now_us + SAVE_US;
            self.save_people();
        }
        self.send(now_us, out);
    }

    fn drop_lost(&mut self, now_us: u64, out: &mut Outbox) {
        let mut gone = Vec::new();
        let mut lost = Vec::new();
        let most_ms = self.cfg.settings.max_ping_ms as f32;
        for (id, s) in &mut self.slots {
            if most_ms > 0.0 && s.ping_ms > most_ms {
                if now_us > *s.slow_since_us.get_or_insert(now_us) + SLOW_US {
                    s.kick.get_or_insert(Reason::Delay);
                }
            } else {
                s.slow_since_us = None;
            }
            if !is_player(*id) && now_us > s.since_us + PAIR_US && self.people.role(&s.key) < Role::Admin {
                s.kick.get_or_insert(Reason::NotInvited);
            }
            if let Some(reason) = s.kick {
                if s.online() {
                    out.push((s.line.addr, goodbye(s, reason)));
                }
                gone.push((*id, reason));
            } else if let Some(at) = s.lost_us {
                if now_us.saturating_sub(at) > HOLD_US {
                    gone.push((*id, Reason::Timeout));
                }
            } else if now_us.saturating_sub(s.line.last_seen_us) > TIMEOUT_US && !is_player(*id) {
                gone.push((*id, Reason::Timeout));
            } else if now_us.saturating_sub(s.line.last_seen_us) > TIMEOUT_US {
                s.lost_us = Some(now_us);
                (s.state, s.fresh, s.ping_ms) = (None, false, 0.0);
                lost.push((*id, s.name.clone()));
            }
        }
        for (id, reason) in gone {
            self.remove(id, reason);
        }
        for (id, name) in lost {
            self.flow.set_online(id, false, now_us / 1000);
            self.ballot_news();
            self.each_mode(|m, out| m.leave(id, false, out));
            let p = self.player(id);
            self.broadcast(&ToClient::Player(p));
            self.event(ServerEvent::Lost { player: id, name });
        }
    }

    fn flow_events(&mut self, now_ms: u64) {
        // `NextTrack` causes further events.
        for _ in 0..2 {
            for e in self.flow.take_events() {
                match e {
                    FlowEvent::PhaseChanged => {
                        let info = self.flow.info();
                        self.broadcast(&ToClient::Phase(info));
                        match info.phase {
                            // After the phase, so that a client clears the old race first.
                            Phase::Countdown => self.start_modes(info.go_ms),
                            Phase::Race => {}
                            _ => self.running.clear(),
                        }
                        self.event(ServerEvent::Phase(info));
                        if matches!(info.phase, Phase::Results | Phase::MatchOver) {
                            let table = self.flow.standings().iter().filter_map(|p| Some((self.slots.get(p)?.name.clone(), self.flow.score(*p)?))).collect();
                            self.event(ServerEvent::Result(table));
                        }
                    }
                    FlowEvent::Go { player, go_ms, place } => {
                        let round = self.flow.info().round;
                        self.send_to(player, &ToClient::Go { round, go_ms, place });
                        self.each_mode(|m, out| m.enter(player, out));
                    }
                    FlowEvent::ScoreChanged { player } => {
                        if let Some(row) = self.flow.score(player) {
                            self.broadcast(&ToClient::Score(row));
                        }
                    }
                    FlowEvent::WantProof { player, run, time_ms } => {
                        self.send_to(player, &ToClient::WantProof { run });
                        let Some(s) = self.slots.get_mut(&player) else { continue };
                        s.proofs.push(Proof { run, time_ms, bytes: Vec::new() });
                        if s.proofs.len() > MAX_PROOFS {
                            let old = s.proofs.remove(0);
                            self.flow.checked(player, old.run, Some(false));
                        }
                    }
                    FlowEvent::Rejected { player, time_ms } => {
                        self.broadcast(&ToClient::Rejected { player, time_ms });
                        if let Some(name) = self.slots.get(&player).map(|s| s.name.clone()) {
                            self.event(ServerEvent::Rejected { name, time_ms });
                        }
                    }
                    FlowEvent::RaceOver { .. } => {
                        if let Some(r) = self.flow.results().last().cloned() {
                            self.broadcast(&ToClient::Result(r));
                        }
                    }
                    FlowEvent::NextTrack => self.next_track(false, now_ms),
                }
            }
        }
    }

    /// Announces the track that [`Play`] has on, with what is played on it.
    fn change_track(&mut self, now_ms: u64) {
        self.current = self.play.current();
        self.round_of = self.round_of.wrapping_add(1);
        self.jobs.clear();
        self.running.clear();
        for s in self.slots.values_mut() {
            s.proofs.clear();
            (s.loaded, s.wants_file) = (false, false);
            s.stream.cancel(Kind::Track);
        }
        self.track_changed();
        self.announce_track(now_ms);
        let offer = self.offer();
        self.broadcast(&ToClient::Track(offer));
    }

    fn announce_track(&mut self, now_ms: u64) {
        self.flow.settings = ops::flow_settings(&self.cfg.flow, &self.cfg.settings, &self.play.game);
        if self.play.is_empty() {
            self.flow.hold();
            self.flow.settings.auto_start = AutoStart::default();
        }
        let info = self.current.info;
        self.tags = self.play.game.modes.and(self.current.needed_modes()).names().filter_map(modes::def).map(Tag::of).collect();
        self.options = self.play.game.race_options();
        let check = self.checks_times();
        self.flow.start_track(info, check, now_ms);
        if !self.play.is_empty() {
            let (uid, title) = (self.current.uid.clone(), self.current.title.clone());
            self.event(ServerEvent::Track { uid, title });
        }
        self.load_faces();
    }

    /// Driving a finish again needs the track as it is in the file and a car that only its driver has moved.
    fn checks_times(&self) -> bool {
        let moved = self.tags.iter().filter_map(|t| modes::def(&t.name)).any(|d| d.moves_cars);
        let alone = matches!(self.flow.settings.mode, Mode::TimeAttack | Mode::Rounds);
        self.verifier.is_some() && !moved && alone && !self.current.model && Flow::forced_laps(&self.flow.settings, &self.current.info).is_none()
    }

    fn state_hz(&self) -> u8 {
        if self.seated().count() > 16 { (self.cfg.state_hz / 3 * 2).max(10) } else { self.cfg.state_hz }
    }

    fn send(&mut self, now_us: u64, out: &mut Outbox) {
        let states: Vec<(u8, Stamped)> = if now_us >= self.next_states_us {
            self.next_states_us = (self.next_states_us + 1_000_000 / u64::from(self.state_hz())).max(now_us);
            self.slots.iter_mut().filter_map(|(id, s)| if std::mem::take(&mut s.fresh) { Some((*id, s.state?)) } else { None }).collect()
        } else {
            Vec::new()
        };
        let delays: Vec<(u8, u16)> = if now_us >= self.next_delays_us {
            self.next_delays_us = now_us + DELAYS_US;
            self.seated().filter(|(_, s)| s.ping_ms > 0.0).map(|(id, s)| (id, s.ping_ms.round() as u16)).collect()
        } else {
            Vec::new()
        };
        let latest: Vec<(u8, Vec<u8>)> = self.running.iter_mut().enumerate().filter_map(|(i, r)| Some((i as u8, r.latest.take()?))).collect();
        let per_s = if matches!(self.flow.info().phase, Phase::Countdown | Phase::Race) { STREAM_RACE } else { STREAM_IDLE };
        // Somebody else first each time, so that all downloads get their share.
        let turn = (now_us / 5000) as usize % self.slots.len().max(1);
        let ids: Vec<u8> = self.slots.keys().copied().cycle().skip(turn).take(self.slots.len()).collect();
        for id in ids {
            let Some(s) = self.slots.get_mut(&id).filter(|s| s.online()) else { continue };
            let others: Vec<(u8, Stamped)> = states.iter().filter(|(o, _)| *o != id).copied().collect();
            let ping = now_us >= s.line.next_ping_us;
            let loose = s.loaded && !latest.is_empty();
            let quiet = now_us.saturating_sub(s.line.last_sent_us) >= KEEPALIVE_US;
            let mut extra = !others.is_empty() || s.line.pong.is_some() || ping || loose || !delays.is_empty() || quiet;
            for n in 0..PACKETS_PER_TICK {
                if !extra && !s.channel.due(now_us) && !s.stream.due(now_us) {
                    break;
                }
                let mut w = DataWriter::new(s.channel.ack());
                if n == 0 {
                    w.states(&others);
                    if let Some(ping) = s.line.pong.take() {
                        w.pong(ping, now_us);
                    }
                    if ping {
                        (s.line.next_ping_us, s.line.ping_sent_us) = (now_us + PING_US, Some(now_us));
                        w.ping(now_us);
                    }
                    w.delays(&delays);
                }
                if n == 1 && loose || n == 0 && loose && others.len() < 8 {
                    latest.iter().for_each(|(i, d)| { w.mode(*i, d); });
                }
                s.channel.fill(now_us, &mut w);
                s.stream.fill(now_us, &mut w, &mut self.stream_budget, per_s);
                if n > 0 && w.is_empty() {
                    break;
                }
                out.push((s.line.addr, Packet::Data { conn: s.line.conn, sealed: &s.line.session.seal(&w.finish()) }.write()));
                s.line.last_sent_us = now_us;
                // With many cars the picture of the modes needs a packet of its own.
                extra = n == 0 && loose && others.len() >= 8;
            }
        }
    }

    /// Says goodbye to everybody.
    pub fn shutdown(&mut self, out: &mut Outbox) {
        for s in self.slots.values_mut().filter(|s| s.online()) {
            out.push((s.line.addr, goodbye(s, Reason::Closed)));
        }
        self.slots.clear();
        self.conns.clear();
        if self.people_due {
            self.save_people();
        }
    }
}

fn psk_of(s: &Settings, salt: &[u8; 16]) -> Hash {
    s.password.as_deref().filter(|p| !p.is_empty()).map_or([0; 32], |p| password_key(p, salt))
}

fn goodbye(s: &mut Slot, reason: Reason) -> Vec<u8> {
    let mut w = DataWriter::new(s.channel.ack());
    w.bye(reason);
    Packet::Data { conn: s.line.conn, sealed: &s.line.session.seal(&w.finish()) }.write()
}
