//! Session logic of a player, without sockets: packets and the time come in, packets and events go out. The server is
//! as little trusted as a player: everything it sends is bounded and only ever shown or compared.

use crate::admin::{MAX_JSON, MAX_UPLOAD, Reply, Request, Role};
use crate::clock::ClockSync;
use crate::crypto;
use crate::flow::RaceResult;
use crate::identity::password_key;
use crate::limit::Bucket;
use crate::modes::Tag;
use crate::msg::{Data, DataWriter, Login, MAX_MESSAGE, PROOF_CHUNK, Packet, PhaseInfo, PlayerInfo, Reason, ScoreRow, ToClient, ToServer, TrackOffer, Welcome};
use crate::name;
use crate::panel::{Board, Panel};
use crate::reliable::Channel;
use crate::secure::{Caller, Id, Identity, Session};
use crate::state::Stamped;
use crate::stream::{Kind, Stream};
use crate::wire::WireError;
use crate::{MAX_PLAYERS, PHYSICS, PROTOCOL};
use std::collections::VecDeque;

#[derive(Clone, Debug)]
pub struct ClientConfig {
    pub name: String,
    pub password: Option<String>,
    /// The own key.
    pub me: Identity,
    /// The server expected at this address, from an invitation or an earlier visit; any other one is refused.
    pub server: Option<Id>,
    /// Only administers the server ([`crate::udp::RemoteAdmin`]).
    pub desk: bool,
    /// Version of the physics library that is loaded.
    pub physics: u16,
}

impl Default for ClientConfig {
    fn default() -> Self {
        ClientConfig { name: String::new(), password: None, me: Identity::new(), server: None, desk: false, physics: PHYSICS }
    }
}

/// The server as it introduced itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Joined {
    pub player: u8,
    /// The name the player has on this server.
    pub name: String,
    pub role: Role,
    pub server: String,
    pub server_key: Id,
    pub state_hz: u8,
    /// Modes that may be played here.
    pub modes: Vec<Tag>,
    /// The session goes on after an interruption, nothing changed.
    pub resumed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ClientEvent {
    Connected(Joined),
    /// No answer for a while; the connection is being made again.
    Interrupted,
    /// The end: call it off and tell the player.
    Closed(Reason),
    Track(TrackOffer),
    /// The file asked for with [`ToServer::Fetch`]. Untrusted, not even compared with the offer yet.
    TrackFile { round_of: u16, bytes: Vec<u8> },
    Player(PlayerInfo),
    Left { id: u8 },
    Phase(PhaseInfo),
    Go { round: u16, go_ms: u64, place: Option<(u8, u8)> },
    Score(ScoreRow),
    Rejected { player: u8, time_ms: u32 },
    Result(RaceResult),
    /// Of a mode of the current track, by its number there; for [`crate::modes`].
    Mode { index: u8, data: Vec<u8> },
    /// Answers to [`Client::request`] in their order; the lobby also comes by itself.
    Reply(Reply),
    /// All panels of the server as they are now, inside the limits of [`crate::panel`].
    Panels(Vec<Panel>),
    States(Vec<(u8, Stamped)>),
    /// Round trips of the players, ms.
    Delays(Vec<(u8, u16)>),
}

impl ClientEvent {
    /// Replaced by a newer one soon; may be dropped.
    pub fn is_fleeting(&self) -> bool {
        matches!(self, ClientEvent::States(_) | ClientEvent::Delays(_))
    }
}

const HELLO_EVERY_US: u64 = 500_000;
/// First connection and each interruption.
const GIVE_UP_US: u64 = 30_000_000;
/// Renewed when the server does not answer the connection (its token has a limited life).
const TOKEN_TRIES: u32 = 6;
const SILENCE_US: u64 = 3_000_000;
const KEEPALIVE_US: u64 = 250_000;
/// The clock is found quickly at first, then only kept.
const FIRST_PINGS: u32 = 10;
const PING_FAST_US: u64 = 60_000;
const PING_US: u64 = 1_000_000;
/// Bounds the upload of inputs to about 100 kB/s.
const PACKET_GAP_US: u64 = 10_000;
/// Steps per second of an upload.
const STREAM_PER_S: f64 = 100.0;
/// A whole run's inputs and the messages around it.
const QUEUE: usize = 1024;
/// Runs whose inputs the server may still ask for.
const KEPT_RUNS: usize = 6;
const MAX_STRIKES: u32 = 50;
/// Messages of modes waiting for the next packet; what is older may get lost.
const MAX_LOOSE: usize = 8;

enum Link {
    Hello { nonce: u64 },
    /// Asks for the server's key.
    Opening { nonce: u64, caller: Option<Caller>, packet: Vec<u8>, tries: u32 },
    /// Has shown its own.
    Finishing { nonce: u64, server: Id, session: Session, packet: Vec<u8>, tries: u32 },
    Online { conn: u64, session: Session },
    Closed,
}

pub struct Client {
    cfg: ClientConfig,
    link: Link,
    /// Start of the current attempt to connect.
    since_us: u64,
    next_try_us: u64,
    answered: bool,
    resume: u64,
    channel: Channel,
    stream: Stream,
    stream_budget: Bucket,
    clock: ClockSync,
    pings: u32,
    next_ping_us: u64,
    /// The server measures the round trip as well.
    pong: Option<u64>,
    last_seen_us: u64,
    last_sent_us: u64,
    state: Option<Stamped>,
    loose: VecDeque<(u8, Vec<u8>)>,
    strikes: u32,
    /// Encoded inputs of the last finished runs.
    runs: VecDeque<(u16, Vec<u8>)>,
    /// The current track, to which the numbers of the modes belong.
    round_of: u16,
    /// Files asked for, oldest first; the server may have moved on meanwhile.
    fetching: VecDeque<u16>,
    board: Board,
    events: Vec<ClientEvent>,
}

impl Client {
    pub fn new(cfg: ClientConfig, now_us: u64) -> Client {
        let cfg = ClientConfig { name: name::clean(&cfg.name).unwrap_or_else(|| "Player".into()), password: cfg.password.filter(|p| !p.is_empty()), ..cfg };
        Client {
            cfg,
            link: Link::Hello { nonce: crypto::random_id() },
            since_us: now_us,
            next_try_us: now_us,
            answered: false,
            resume: 0,
            channel: Channel::new(QUEUE),
            stream: Stream::default(),
            stream_budget: Bucket::full(1.0, now_us),
            clock: ClockSync::default(),
            pings: 0,
            next_ping_us: now_us,
            pong: None,
            last_seen_us: now_us,
            last_sent_us: 0,
            state: None,
            loose: VecDeque::new(),
            strikes: 0,
            runs: VecDeque::new(),
            round_of: 0,
            fetching: VecDeque::new(),
            board: Board::default(),
            events: Vec::new(),
        }
    }

    pub fn take_events(&mut self) -> Vec<ClientEvent> {
        std::mem::take(&mut self.events)
    }

    pub fn clock(&self) -> &ClockSync {
        &self.clock
    }

    pub fn is_closed(&self) -> bool {
        matches!(self.link, Link::Closed)
    }

    /// Something came back from the server at least once.
    pub fn answered(&self) -> bool {
        self.answered
    }

    /// Bytes of the track file so far, and all of them.
    pub fn fetched(&self) -> Option<(usize, usize)> {
        self.stream.coming().filter(|(k, ..)| *k == Kind::Track).map(|(_, got, all)| (got, all))
    }

    fn close(&mut self, reason: Reason) {
        if !self.is_closed() {
            self.link = Link::Closed;
            self.events.push(ClientEvent::Closed(reason));
        }
    }

    // ---------------------------------------------------------------- from the game

    pub fn send(&mut self, m: &ToServer) {
        if let ToServer::Fetch { round_of } = m {
            self.fetching.push_back(*round_of);
        }
        if !self.channel.push(m.write()) {
            self.close(Reason::Timeout);
        }
    }

    /// Only the newest state is worth sending.
    pub fn set_state(&mut self, s: Stamped) {
        self.state = Some(s);
    }

    /// A message of a mode that goes with the next packet and may get lost.
    pub fn send_loose(&mut self, index: u8, data: Vec<u8>) {
        if self.loose.len() >= MAX_LOOSE {
            self.loose.pop_front();
        }
        self.loose.push_back((index, data));
    }

    /// `false`: too much is waiting already.
    #[must_use]
    pub fn request(&mut self, r: &Request) -> bool {
        self.stream.send(Kind::Request, r.to_json().into())
    }

    /// Hands a track to the server; for admins. The answer is a [`Reply`].
    #[must_use]
    pub fn upload(&mut self, bytes: Vec<u8>) -> bool {
        self.stream.send(Kind::Track, bytes.into())
    }

    /// `inputs`: `InputLog::encode`; empty when they could not be kept.
    pub fn finished(&mut self, run: u16, time_ms: u32, inputs: Vec<u8>) {
        if self.runs.len() >= KEPT_RUNS {
            self.runs.pop_front();
        }
        self.runs.push_back((run, inputs));
        self.send(&ToServer::Finish { run, time_ms });
    }

    /// Packet that ends the session.
    pub fn leave(&mut self) -> Option<Vec<u8>> {
        let bye = match &mut self.link {
            Link::Online { conn, session } => {
                let mut w = DataWriter::new(self.channel.ack());
                w.bye(Reason::Closed);
                Some(Packet::Data { conn: *conn, sealed: &session.seal(&w.finish()) }.write())
            }
            _ => None,
        };
        self.link = Link::Closed;
        bye
    }

    // ---------------------------------------------------------------- packets in

    pub fn receive(&mut self, now_us: u64, bytes: &[u8]) {
        let Ok(p) = Packet::read(bytes) else { return };
        match p {
            Packet::Challenge { version, nonce, stamp, token, salt, password, physics } if matches!(self.link, Link::Hello { nonce: own } if own == nonce) => {
                self.answered = true;
                // Whoever only administers drives nothing.
                let theirs = physics.filter(|_| !self.cfg.desk).unwrap_or(self.cfg.physics);
                if let Some(why) = Reason::of_versions((PROTOCOL, self.cfg.physics), (version, theirs)) {
                    return self.close(why);
                }
                let psk = match &self.cfg.password {
                    Some(p) if password => password_key(p, &salt),
                    None if password => return self.close(Reason::Password),
                    _ => [0; 32],
                };
                let Some((caller, first)) = Caller::open(&self.cfg.me, &psk, nonce, stamp) else { return self.close(Reason::Protocol) };
                let Ok(first) = first.try_into() else { return self.close(Reason::Protocol) };
                let packet = Packet::Open { nonce, stamp, token, first }.write();
                self.link = Link::Opening { nonce, caller: Some(caller), packet, tries: 0 };
                self.next_try_us = now_us;
            }
            Packet::Answer { nonce, second } => self.answer(now_us, nonce, second),
            Packet::Accept { nonce, sealed } => self.accepted(now_us, nonce, sealed),
            Packet::Refuse { nonce, reason } => {
                if matches!(self.link, Link::Opening { nonce: own, .. } | Link::Finishing { nonce: own, .. } if own == nonce) {
                    self.close(reason);
                }
            }
            Packet::Data { conn, sealed } => {
                let Link::Online { conn: own, session } = &mut self.link else { return };
                if conn == *own
                    && let Some(body) = session.open(sealed)
                {
                    self.data(now_us, &body);
                }
            }
            _ => {}
        }
    }

    fn answer(&mut self, now_us: u64, nonce: u64, second: &[u8]) {
        let Link::Opening { nonce: own, caller, .. } = &mut self.link else { return };
        if *own != nonce {
            return;
        }
        // Not genuine: the right one may still come.
        let Some(server) = caller.as_mut().and_then(|c| c.answered(second)) else { return };
        if self.cfg.server.is_some_and(|known| known != server) {
            // Nothing about the player has been said yet, and nothing will be.
            return self.close(Reason::ServerKey);
        }
        let login = Login { name: self.cfg.name.clone(), resume: self.resume, desk: self.cfg.desk, physics: self.cfg.physics }.write();
        let Some((last, session)) = caller.take().and_then(|c| c.finish(&login)) else { return self.close(Reason::Protocol) };
        let packet = Packet::Finish { nonce, last: &last }.write();
        self.link = Link::Finishing { nonce, server, session, packet, tries: 0 };
        self.next_try_us = now_us;
    }

    fn accepted(&mut self, now_us: u64, nonce: u64, sealed: &[u8]) {
        let Link::Finishing { nonce: own, server, session, .. } = &mut self.link else { return };
        if *own != nonce {
            return;
        }
        let Some(Ok(w)) = session.open(sealed).map(|b| Welcome::read(&b)) else { return };
        let server_key = *server;
        let resumed = w.resumed && self.resume != 0;
        if !resumed {
            // A new place: nothing of an old session counts any more.
            self.channel = Channel::new(QUEUE);
            self.stream = Stream::default();
            self.clock = ClockSync::default();
            self.runs.clear();
            self.fetching.clear();
            self.loose.clear();
            self.board = Board::default();
        }
        // From now on it has to stay this one.
        self.cfg.server = Some(server_key);
        self.resume = w.resume;
        (self.pings, self.next_ping_us, self.last_seen_us, self.pong) = (0, now_us, now_us, None);
        if let Link::Finishing { session, .. } = std::mem::replace(&mut self.link, Link::Closed) {
            self.link = Link::Online { conn: w.conn, session };
        }
        self.events.push(ClientEvent::Connected(Joined {
            player: w.player,
            name: name::clean(&w.name).unwrap_or_default(),
            role: w.role,
            server: name::clean(&w.server).unwrap_or_else(|| "OpenTMF".into()),
            server_key,
            state_hz: w.state_hz,
            modes: w.modes,
            resumed,
        }));
    }

    fn data(&mut self, now_us: u64, body: &[u8]) {
        let Ok(d) = Data::read(body) else {
            self.strikes += 1;
            if self.strikes >= MAX_STRIKES {
                self.close(Reason::Protocol);
            }
            return;
        };
        self.last_seen_us = now_us;
        self.channel.acked(d.ack);
        if let Some(ack) = d.stream_ack {
            self.stream.acked(ack);
        }
        if let Some((ping, server_us)) = d.pong {
            self.clock.pong(ping, server_us, now_us);
        }
        self.pong = d.ping.or(self.pong);
        for (seq, m) in d.messages {
            for m in self.channel.receive(seq, m) {
                match ToClient::read(&m) {
                    Ok(m) => self.message(m),
                    // From a newer server; what this program has to know comes with another protocol number.
                    Err(WireError::Kind) => {}
                    Err(_) => return self.close(Reason::Protocol),
                }
            }
        }
        for (seq, step) in d.stream {
            let track = if self.fetching.is_empty() { 0 } else { MAX_UPLOAD };
            let done = self.stream.receive(seq, step, |k| match k {
                Kind::Track => track,
                Kind::Reply => MAX_JSON,
                Kind::Request => 0,
            });
            let Ok(done) = done else { return self.close(Reason::Protocol) };
            for (kind, bytes) in done {
                match kind {
                    Kind::Track => {
                        // Files called off by the server never come; the newest request is the one that does.
                        let round_of = self.fetching.pop_back().unwrap_or(self.round_of);
                        self.fetching.clear();
                        self.events.push(ClientEvent::TrackFile { round_of, bytes });
                    }
                    Kind::Reply => match Reply::from_json(&bytes) {
                        Ok(Reply::Error { why, text }) => self.events.push(ClientEvent::Reply(Reply::Error { why, text: name::plain(&text) })),
                        Ok(Reply::Panels { whole, set, gone }) => {
                            let news = self.board.take(whole, set, &gone, bytes.len(), now_us);
                            self.events.extend(news.map(ClientEvent::Panels));
                        }
                        Ok(r) => self.events.push(ClientEvent::Reply(r)),
                        // One this program does not know is from a newer server.
                        Err(_) => {}
                    },
                    Kind::Request => {}
                }
            }
        }
        if !d.states.is_empty() {
            self.events.push(ClientEvent::States(d.states));
        }
        if !d.delays.is_empty() {
            self.events.push(ClientEvent::Delays(d.delays));
        }
        self.events.extend(d.modes.into_iter().map(|(index, data)| ClientEvent::Mode { index, data: data.to_vec() }));
        if let Some(reason) = d.bye {
            self.close(reason);
        }
    }

    fn message(&mut self, m: ToClient) {
        self.events.push(match m {
            ToClient::Track(mut t) => {
                t.title = name::plain(&t.title);
                self.round_of = t.round_of;
                self.loose.clear();
                ClientEvent::Track(t)
            }
            // The server cleans names too, but nobody has to believe that.
            ToClient::Player(p) => ClientEvent::Player(PlayerInfo { name: name::clean(&p.name).unwrap_or_else(|| format!("Player {}", p.id)), ..p }),
            ToClient::Left { id } => ClientEvent::Left { id },
            ToClient::Phase(p) => ClientEvent::Phase(p),
            ToClient::Go { round, go_ms, place } => ClientEvent::Go { round, go_ms, place },
            ToClient::Score(s) => ClientEvent::Score(s),
            ToClient::Rejected { player, time_ms } => ClientEvent::Rejected { player, time_ms },
            ToClient::Result(r) => ClientEvent::Result(r),
            ToClient::Mode { round_of, index, data } if round_of == self.round_of => ClientEvent::Mode { index, data },
            ToClient::Mode { .. } => return,
            ToClient::WantProof { run } => return self.prove(run),
        });
    }

    /// Each run is sent once.
    fn prove(&mut self, run: u16) {
        let inputs = match self.runs.iter().position(|(r, _)| *r == run) {
            Some(i) => self.runs.remove(i).map(|(_, b)| b).unwrap_or_default(),
            None => Vec::new(),
        };
        let mut chunks = inputs.chunks(PROOF_CHUNK).peekable();
        if chunks.peek().is_none() {
            return self.send(&ToServer::Proof { run, last: true, bytes: Vec::new() });
        }
        while let Some(c) = chunks.next() {
            self.send(&ToServer::Proof { run, last: chunks.peek().is_none(), bytes: c.to_vec() });
        }
    }

    // ---------------------------------------------------------------- time

    pub fn tick(&mut self, now_us: u64, out: &mut Vec<Vec<u8>>) {
        let connecting = !matches!(self.link, Link::Online { .. } | Link::Closed);
        if connecting && now_us.saturating_sub(self.since_us) > GIVE_UP_US {
            return self.close(Reason::Timeout);
        }
        match &mut self.link {
            Link::Closed => {}
            Link::Hello { nonce } => {
                if now_us >= self.next_try_us {
                    self.next_try_us = now_us + HELLO_EVERY_US;
                    out.push(Packet::hello(*nonce));
                }
            }
            Link::Opening { packet, tries, .. } | Link::Finishing { packet, tries, .. } => {
                if now_us >= self.next_try_us {
                    if *tries >= TOKEN_TRIES {
                        self.link = Link::Hello { nonce: crypto::random_id() };
                        return;
                    }
                    *tries += 1;
                    self.next_try_us = now_us + HELLO_EVERY_US;
                    out.push(packet.clone());
                }
            }
            Link::Online { .. } => {
                if now_us.saturating_sub(self.last_seen_us) > SILENCE_US {
                    self.link = Link::Hello { nonce: crypto::random_id() };
                    (self.since_us, self.next_try_us) = (now_us, now_us);
                    self.events.push(ClientEvent::Interrupted);
                    return;
                }
                self.online(now_us, out);
            }
        }
    }

    fn online(&mut self, now_us: u64, out: &mut Vec<Vec<u8>>) {
        let quiet = now_us.saturating_sub(self.last_sent_us);
        let ping = now_us >= self.next_ping_us;
        let due = self.channel.due(now_us) || self.stream.due(now_us);
        let hurry = ping || self.state.is_some() || self.pong.is_some() || !self.loose.is_empty();
        if !hurry && quiet < KEEPALIVE_US && (quiet < PACKET_GAP_US || !due) {
            return;
        }
        let Link::Online { conn, session } = &mut self.link else { return };
        let mut w = DataWriter::new(self.channel.ack());
        if let Some(s) = self.state.take() {
            w.states(&[(0, s)]);
        }
        if ping {
            self.pings = self.pings.saturating_add(1);
            self.next_ping_us = now_us + if self.pings < FIRST_PINGS { PING_FAST_US } else { PING_US };
            self.clock.ping_sent(now_us);
            w.ping(now_us);
        }
        if let Some(p) = self.pong.take() {
            w.pong(p, now_us);
        }
        for (index, data) in self.loose.drain(..) {
            w.mode(index, &data);
        }
        self.channel.fill(now_us, &mut w);
        self.stream.fill(now_us, &mut w, &mut self.stream_budget, STREAM_PER_S);
        out.push(Packet::Data { conn: *conn, sealed: &session.seal(&w.finish()) }.write());
        self.last_sent_us = now_us;
    }
}

const _: () = assert!(PROOF_CHUNK + 8 <= MAX_MESSAGE && MAX_PLAYERS <= 32);
