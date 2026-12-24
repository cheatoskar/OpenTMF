//! Server and clients over a simulated line with loss, repetition, jitter and reordering. No sockets, no real time.

use std::collections::{BTreeMap, VecDeque};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tmf_collide::net::Outline;
use tmf_modes::items::BoxSpot;
use tmf_modes::objects::Course;
use tmf_mp::admin::{Person, Refusal, Reply, Request, Role, Settings, Store};
use tmf_mp::client::{Client, ClientConfig, ClientEvent};
use tmf_mp::flow::{FlowSettings, Mode, Phase, RaceResult};
use tmf_mp::game::{Choice, Game, Modes, clash};
use tmf_mp::inputs::InputLog;
use tmf_mp::modes::{collision, portal, rules};
use tmf_mp::msg::{HELLO_BYTES, Packet, Reason, ScoreRow, ToServer, TrackOffer};
use tmf_mp::secure::Identity;
use tmf_mp::server::{Server, ServerConfig, ServerEvent};
use tmf_mp::state::{CarPose, Stamped};
use tmf_mp::talk::{Ballot, Motion, Switches};
use tmf_mp::track::Track;
use tmf_mp::verify::{Job, Verdict, Verifier};
use tmf_mp::{MAX_PACKET, MAX_PLAYERS, PROTOCOL};
use tmf_rules::match_rules::TrackInfo;
use tmf_scene::{CarBody, Ellipsoid, Input, InputAction};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

#[derive(Clone, Copy)]
struct Line {
    loss_percent: u64,
    repeat_percent: u64,
    delay_us: u64,
    jitter_us: u64,
}

const GOOD: Line = Line { loss_percent: 0, repeat_percent: 0, delay_us: 10_000, jitter_us: 1000 };
const BAD: Line = Line { loss_percent: 15, repeat_percent: 5, delay_us: 40_000, jitter_us: 60_000 };

fn track(uid: &str) -> Track {
    let info = TrackInfo { is_lap_race: false, nb_laps: 0, author_time_ms: 6000 };
    Track { uid: uid.into(), sha256: [uid.as_bytes()[0]; 32], title: uid.into(), info, path: uid.into(), ..Track::none() }
}

/// A challenge file with a header and an empty body, which is not packed.
fn challenge(uid: &str) -> Vec<u8> {
    let xml = format!(
        r#"<header type="challenge"><ident uid="{uid}" name="{uid}" author="a"/><desc type="Race" nblaps="0"/><times bronze="3" silver="2" gold="1" authortime="6000" authorscore="0"/></header>"#
    );
    let mut b = b"GBX\x06\x00BUUR".to_vec();
    b.extend(0x0304_3000u32.to_le_bytes());
    b.extend((8 + 4 + xml.len() as u32 + 4).to_le_bytes());
    b.extend(1u32.to_le_bytes());
    b.extend(0x0304_3005u32.to_le_bytes());
    b.extend((xml.len() as u32 + 4).to_le_bytes());
    b.extend((xml.len() as u32).to_le_bytes());
    b.extend(xml.as_bytes());
    // One node, no external references, the end of the node.
    [1, 0, 0xFACA_DE01u32].iter().for_each(|v| b.extend(v.to_le_bytes()));
    b
}

fn outline() -> Vec<u8> {
    let part = Ellipsoid { center: [0.0, 0.5, 0.0], radii: [0.9, 0.5, 2.0], rotation: [0.0, 0.0, 0.0, 1.0] };
    let body = CarBody { mass: 800.0, inverse_inertia: [0.0009, 0.0008, 0.003], center_of_mass: [0.0; 3], max_angular_speed: 0.0 };
    collision::Message::Outline(Outline { ellipsoids: vec![part], body }).write()
}

/// What a player's program does: loads at once, drives every run in `time_ms`.
struct Player {
    client: Client,
    addr: SocketAddr,
    time_ms: u32,
    cheat: bool,
    run: u16,
    go: Option<u64>,
    finish_at: Option<u64>,
    started: u64,
    phase: Option<Phase>,
    scores: BTreeMap<u8, ScoreRow>,
    names: BTreeMap<u8, String>,
    states: usize,
    rejected: usize,
    connections: Vec<bool>,
    closed: Option<Reason>,
    unplugged: bool,
    me: Option<u8>,
    role: Option<Role>,
    /// Told when joining.
    switches: Switches,
    /// The track is not on this computer.
    lacks: bool,
    /// Says in the lobby that it can start.
    eager: bool,
    offer: Option<TrackOffer>,
    file: Option<Vec<u8>>,
    places: Vec<Option<(u8, u8)>>,
    cup: Vec<RaceResult>,
    news: BTreeMap<String, usize>,
    /// Boxes this player sees at the checkpoints, and how many the server has.
    rows: Vec<BoxSpot>,
    boxes: usize,
    replies: Vec<Reply>,
}

struct Net {
    server: Server,
    players: Vec<Player>,
    /// Arrival, sender, receiver, bytes; `None` = the server.
    wire: Vec<(u64, SocketAddr, Option<usize>, Vec<u8>)>,
    line: Line,
    rng: Rng,
    now: u64,
    log: Vec<ServerEvent>,
}

fn server_addr() -> SocketAddr {
    "10.0.0.1:23600".parse().unwrap()
}

impl Net {
    fn new(cfg: ServerConfig, line: Line, verifier: Option<Box<dyn Verifier>>) -> Net {
        Net::with(cfg, vec![track("A"), track("B")], line, verifier)
    }

    fn with(cfg: ServerConfig, tracks: Vec<Track>, line: Line, verifier: Option<Box<dyn Verifier>>) -> Net {
        let server = Server::new(cfg, tracks, verifier).unwrap();
        Net { server, players: Vec::new(), wire: Vec::new(), line, rng: Rng(0x9e37_79b9_7f4a_7c15), now: 5_000_000, log: Vec::new() }
    }

    fn join(&mut self, name: &str, password: Option<&str>, time_ms: u32) -> usize {
        self.join_as(name, password, time_ms, Identity::new())
    }

    fn join_as(&mut self, name: &str, password: Option<&str>, time_ms: u32, me: Identity) -> usize {
        let i = self.players.len();
        self.players.push(Player {
            // Local clocks have nothing to do with each other.
            client: Client::new(ClientConfig { name: name.into(), password: password.map(Into::into), me, server: None, desk: false }, self.now + offset(i)),
            addr: SocketAddr::from(([10, 0, 1, i as u8], 4000)),
            time_ms,
            cheat: false,
            run: 0,
            go: None,
            finish_at: None,
            started: 0,
            phase: None,
            scores: BTreeMap::new(),
            names: BTreeMap::new(),
            states: 0,
            rejected: 0,
            connections: Vec::new(),
            closed: None,
            unplugged: false,
            me: None,
            role: None,
            switches: Switches::default(),
            lacks: false,
            eager: false,
            rows: Vec::new(),
            boxes: 0,
            offer: None,
            file: None,
            places: Vec::new(),
            cup: Vec::new(),
            news: BTreeMap::new(),
            replies: Vec::new(),
        });
        i
    }

    fn post(&mut self, from: SocketAddr, to: Option<usize>, bytes: Vec<u8>) {
        assert!(bytes.len() <= MAX_PACKET);
        let copies = 1 + usize::from(self.rng.below(100) < self.line.repeat_percent);
        for _ in 0..copies {
            if self.rng.below(100) >= self.line.loss_percent {
                let at = self.now + self.line.delay_us + self.rng.below(self.line.jitter_us + 1);
                self.wire.push((at, from, to, bytes.clone()));
            }
        }
    }

    fn step(&mut self) {
        self.now += 5000;
        let now = self.now;
        let (mut due, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.wire).into_iter().partition(|p| p.0 <= now);
        self.wire = rest;
        due.sort_by_key(|p| p.0);
        let mut out = Vec::new();
        for (_, from, to, bytes) in due {
            match to {
                None => self.server.receive(now, from, &bytes, &mut out),
                Some(i) if !self.players[i].unplugged => self.players[i].client.receive(now + offset(i), &bytes),
                Some(_) => {}
            }
        }
        self.server.tick(now, &mut out);
        self.log.extend(self.server.take_events());
        for (to, bytes) in out {
            let i = self.players.iter().position(|p| p.addr == to).expect("answer to a stranger");
            self.post(server_addr(), Some(i), bytes);
        }
        for i in 0..self.players.len() {
            let mut out = Vec::new();
            self.players[i].play(now + offset(i));
            self.players[i].client.tick(now + offset(i), &mut out);
            if !self.players[i].unplugged {
                let from = self.players[i].addr;
                out.into_iter().for_each(|b| self.post(from, None, b));
            }
        }
    }

    fn run(&mut self, seconds: u64) {
        (0..seconds * 200).for_each(|_| self.step());
    }

    fn until(&mut self, seconds: u64, what: &str, mut done: impl FnMut(&Net) -> bool) {
        for _ in 0..seconds * 200 {
            if done(self) {
                return;
            }
            self.step();
        }
        panic!("{what}: not within {seconds} s");
    }

    fn ask(&mut self, r: Request) -> Reply {
        self.server.ask(Role::Owner, None, r, self.now)
    }

    fn results(&self) -> Vec<&Vec<(String, ScoreRow)>> {
        self.log.iter().filter_map(|e| if let ServerEvent::Result(r) = e { Some(r) } else { None }).collect()
    }
}

fn offset(i: usize) -> u64 {
    7_777_777 * (i as u64 + 1)
}

impl Player {
    fn play(&mut self, local_us: u64) {
        for e in self.client.take_events() {
            match e {
                ClientEvent::Connected(j) => {
                    self.connections.push(j.resumed);
                    (self.me, self.role, self.switches) = (Some(j.player), Some(j.role), Switches::of(&j.modes));
                }
                ClientEvent::Track(t) => {
                    let round_of = t.round_of;
                    if self.lacks || t.uid.is_empty() {
                        self.client.send(&ToServer::NoTrack { round_of });
                        if t.size.is_some() {
                            self.client.send(&ToServer::Fetch { round_of });
                        }
                    } else {
                        self.client.send(&ToServer::Ready { round_of, digest: t.digest() });
                    }
                    self.offer = Some(t);
                }
                ClientEvent::TrackFile { round_of, bytes } => {
                    let t = self.offer.as_ref().filter(|t| t.round_of == round_of).expect("the file of the track that is on");
                    self.client.send(&ToServer::Ready { round_of, digest: t.digest() });
                    self.file = Some(bytes);
                }
                ClientEvent::Phase(p) => {
                    if p.phase == Phase::Lobby && self.eager && self.phase != Some(Phase::Lobby) {
                        self.client.send(&ToServer::Mark { ready: true });
                    }
                    self.phase = Some(p.phase);
                }
                ClientEvent::Go { go_ms, place, .. } => {
                    self.go = Some(go_ms);
                    self.places.push(place);
                    let o = self.offer.as_ref().expect("a start on a track");
                    if let Some(i) = o.modes.iter().position(|t| t.name == "collision") {
                        self.client.send(&ToServer::Mode { round_of: o.round_of, index: i as u8, data: outline() });
                    }
                    if let Some(i) = o.modes.iter().position(|t| t.name == "items").filter(|_| !self.rows.is_empty()) {
                        for data in rules::Rows::write(&self.rows) {
                            self.client.send(&ToServer::Mode { round_of: o.round_of, index: i as u8, data });
                        }
                    }
                }
                ClientEvent::Result(r) => self.cup.push(r),
                ClientEvent::Mode { index, data } => {
                    let name = self.offer.as_ref().expect("a track").modes[usize::from(index)].name.clone();
                    match name.as_str() {
                        "items" | "coop" => {
                            if let rules::News::Boxes(b) = rules::News::read(&data).expect("readable") {
                                self.boxes = b.len();
                            }
                        }
                        "portal" => drop(portal::read(&data).expect("readable")),
                        _ => drop(collision::Message::read(&data).expect("readable")),
                    }
                    *self.news.entry(name).or_default() += 1;
                }
                ClientEvent::Reply(r) => self.replies.push(r),
                ClientEvent::Delays(_) => {}
                ClientEvent::Score(s) => {
                    self.scores.insert(s.player, s);
                }
                ClientEvent::Player(p) => {
                    if Some(p.id) == self.me {
                        self.role = Some(p.role);
                    }
                    self.names.insert(p.id, p.name);
                }
                ClientEvent::Left { id } => {
                    self.names.remove(&id);
                    self.scores.remove(&id);
                }
                ClientEvent::States(s) => self.states += s.len(),
                ClientEvent::Rejected { .. } => self.rejected += 1,
                ClientEvent::Closed(r) => self.closed = Some(r),
                ClientEvent::Interrupted => {}
            }
        }
        let Some(now) = self.client.clock().session_us(local_us).map(|us| us / 1000) else { return };
        if let Some(go) = self.go.take() {
            self.run += 1;
            self.client.send(&ToServer::RunStart { run: self.run, start_ms: go });
            self.started = go;
            self.finish_at = Some(go + u64::from(self.time_ms));
        }
        if self.finish_at.is_some_and(|t| now >= t) {
            self.finish_at = None;
            let mut log = InputLog::default();
            log.push(0, Input::Switch { action: InputAction::Accelerate, pressed: true });
            // Long enough for several packets.
            (1..900).for_each(|t| log.push(t, Input::Steer(self.time_ms as f32 / 1e6)));
            if self.cheat {
                log = InputLog::default();
            }
            self.client.finished(self.run, self.time_ms, log.encode().unwrap());
        }
        if now % 33 < 5 {
            // Straight on at 30 m/s, the players side by side; the item button once a second.
            let driven = now.saturating_sub(self.started).min(u64::from(self.time_ms)) as f32 / 1000.0;
            let position = [f32::from(self.me.unwrap_or(0)) * 3.0, 0.0, driven * 30.0];
            let pose = CarPose { position, velocity: [0.0, 0.0, 30.0], ..Default::default() };
            self.client.set_state(Stamped { at_ms: now, run: self.run as u8, presses: (now / 1000) as u8, pose, ..Default::default() });
        }
    }
}

fn game(session: Mode, modes: Modes) -> Game {
    Game { session, modes, time_limit_minutes: 1, points_limit: 30, races: 2, ..Default::default() }
}

/// Goes on by itself, without a host.
fn config(mode: Mode) -> ServerConfig {
    let settings = Settings { game: game(mode, Modes::default()), choice: Choice::Rotation, max_players: MAX_PLAYERS, ..Default::default() };
    ServerConfig { settings, flow: FlowSettings::default(), ..Default::default() }
}

#[test]
fn a_rounds_match_over_a_bad_line() {
    let mut n = Net::new(config(Mode::Rounds), BAD, None);
    for (name, time) in [("Ada", 6000), ("Bob", 6500), ("Cleo", 7000)] {
        n.join(name, None, time);
    }
    n.until(120, "end of the match", |n| n.players.iter().all(|p| p.phase == Some(Phase::MatchOver)));
    // Everyone may miss the first start, so only the final order is fixed.
    let last = n.results().pop().unwrap().clone();
    assert_eq!(last.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["Ada", "Bob", "Cleo"]);
    assert!(last[0].1.points >= 30, "{last:?}");
    n.run(3);
    let first = &n.players[0].scores;
    assert!(n.players.iter().all(|p| &p.scores == first && p.names.len() == 3), "everyone sees the same table");
    assert!(n.players.iter().all(|p| p.states > 500 && p.closed.is_none()));
    n.until(30, "next track", |n| n.log.iter().any(|e| matches!(e, ServerEvent::Track { uid, .. } if uid == "B")));
    n.until(30, "next match", |n| n.players.iter().all(|p| p.phase == Some(Phase::Race)));
}

#[test]
fn time_attack_with_a_late_player() {
    let mut n = Net::new(config(Mode::TimeAttack), BAD, None);
    n.join("Ada", None, 6000);
    n.until(30, "race", |n| n.players[0].phase == Some(Phase::Race));
    n.join("Bob", None, 5000);
    n.until(100, "end", |n| n.players.iter().all(|p| p.phase == Some(Phase::MatchOver)));
    let r = n.results()[0].clone();
    assert_eq!(r.iter().map(|(n, s)| (n.as_str(), s.best_ms)).collect::<Vec<_>>(), [("Bob", Some(5000)), ("Ada", Some(6000))]);
}

#[test]
fn the_host_decides_when_it_starts_and_what_comes_next() {
    let mut cfg = config(Mode::TimeAttack);
    cfg.settings.choice = Choice::Host;
    let mut n = Net::new(cfg, GOOD, None);
    n.join("Ada", None, 6000);
    n.join("Bob", None, 7000);
    n.run(20);
    assert!(n.players.iter().all(|p| p.phase == Some(Phase::Lobby) && p.names.len() == 2), "everyone waits in the lobby");
    assert_eq!(n.ask(Request::Next), Reply::Done);
    n.run(10);
    assert!(n.log.iter().any(|e| matches!(e, ServerEvent::Track { uid, .. } if uid == "B")));
    assert!(n.players.iter().all(|p| p.phase == Some(Phase::Lobby)), "another track is no start");
    assert_eq!(n.ask(Request::Start), Reply::Done);
    n.until(30, "race", |n| n.players.iter().all(|p| p.phase == Some(Phase::Race)));
    assert_eq!(n.ask(Request::Next), Reply::Done);
    n.until(2, "loading", |n| n.players.iter().all(|p| p.phase == Some(Phase::Loading)));
    n.until(30, "race on the next track", |n| n.players.iter().all(|p| p.phase == Some(Phase::Race)));
}

#[test]
fn a_search_is_answered_in_the_own_network_only() {
    let mut cfg = config(Mode::Rounds);
    (cfg.settings.password, cfg.settings.name) = (Some("geheim".into()), "Wohnzimmer".into());
    let mut n = Net::new(cfg, GOOD, None);
    n.join("Ada", Some("geheim"), 6000);
    n.run(2);
    let question = Packet::Query { version: PROTOCOL, nonce: 77 }.write();
    let mut ask = |from: &str| {
        let mut out = Vec::new();
        n.server.receive(n.now, from.parse().unwrap(), &question, &mut out);
        out
    };
    let out = ask("192.168.0.9:5000");
    assert_eq!(out.len(), 1);
    assert!(out[0].1.len() < question.len());
    let Ok(Packet::Game { nonce: 77, info, .. }) = Packet::read(&out[0].1) else { panic!() };
    assert_eq!((info.server.as_str(), info.players, info.max_players, info.password, info.mode), ("Wohnzimmer", 1, MAX_PLAYERS as u8, true, Mode::Rounds));
    assert!(ask("203.0.113.9:5000").is_empty(), "nobody outside the network");
    let answers = (0..200).filter(|_| !ask("192.168.0.9:5000").is_empty()).count();
    assert!(answers < 25, "{answers} answers to a flood");
}

#[test]
fn a_full_server_works() {
    let mut n = Net::new(ServerConfig { per_address: 99, ..config(Mode::Rounds) }, GOOD, None);
    for i in 0..MAX_PLAYERS {
        n.join("Same", None, 6000 + i as u32 * 10);
    }
    n.run(2);
    let late = n.join("Late", None, 6000);
    n.until(60, "result", |n| !n.results().is_empty());
    let r = n.results()[0].clone();
    assert_eq!(r.iter().filter(|(_, s)| s.last_ms.is_some()).count(), MAX_PLAYERS);
    assert_eq!(n.players[late].closed, Some(Reason::Full));
    let mut names: Vec<_> = n.players[0].names.values().collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), MAX_PLAYERS, "no two players with one name");
}

#[test]
fn a_lost_connection_comes_back_with_score_and_finish() {
    let mut n = Net::new(config(Mode::Rounds), GOOD, None);
    n.join("Ada", None, 9000);
    n.join("Bob", None, 9500);
    n.until(30, "race", |n| n.players.iter().all(|p| p.phase == Some(Phase::Race)));
    n.run(3);
    n.players[0].unplugged = true;
    n.run(7);
    assert!(n.log.iter().any(|e| matches!(e, ServerEvent::Lost { .. })));
    // The network came back with another address.
    n.players[0].addr = "[2001:db8::7]:9999".parse().unwrap();
    n.players[0].unplugged = false;
    n.run(4);
    assert_eq!(n.players[0].connections, [false, true]);
    assert!(n.log.iter().any(|e| matches!(e, ServerEvent::Resumed { .. })));
    assert!(n.players[0].closed.is_none() && n.players[0].names.len() == 2);
    n.until(60, "a round of both", |n| n.players[1].scores.values().filter(|s| s.last_ms.is_some()).count() == 2);
}

#[test]
fn passwords() {
    let mut cfg = config(Mode::Rounds);
    cfg.settings.password = Some("geheim".into());
    let mut n = Net::new(cfg, GOOD, None);
    let right = n.join("Ada", Some("geheim"), 6000);
    let wrong = n.join("Bob", Some("geheim2"), 6000);
    let none = n.join("Cleo", None, 6000);
    n.run(3);
    assert_eq!(n.players[right].connections, [false]);
    assert_eq!((n.players[wrong].closed, n.players[none].closed), (Some(Reason::Password), Some(Reason::Password)));
    let ip = n.players[wrong].addr.ip();
    let again: Vec<_> = (0..5)
        .map(|k| {
            let i = n.join("Bob", Some("x"), 6000);
            n.players[i].addr = SocketAddr::new(ip, 5000 + k);
            n.run(5);
            n.players[i].closed.unwrap()
        })
        .collect();
    assert_eq!(again, [Reason::Password, Reason::Password, Reason::Password, Reason::Password, Reason::Blocked]);
}

/// Finds every time right whose inputs arrived whole.
struct FakeCheck {
    done: VecDeque<(u64, Verdict)>,
    asked: Arc<AtomicUsize>,
}

impl Verifier for FakeCheck {
    fn submit(&mut self, job: Job) -> bool {
        self.asked.fetch_add(1, Ordering::Relaxed);
        assert_eq!(job.inputs.len(), 900);
        self.done.push_back((job.ticket, Verdict::Right));
        true
    }
    fn poll(&mut self) -> Option<(u64, Verdict)> {
        self.done.pop_front()
    }
}

#[test]
fn finishes_are_proven_and_a_time_without_inputs_does_not_count() {
    let asked = Arc::new(AtomicUsize::new(0));
    let check = FakeCheck { done: VecDeque::new(), asked: asked.clone() };
    let mut n = Net::new(config(Mode::Rounds), BAD, Some(Box::new(check)));
    n.join("Ada", None, 7000);
    let cheat = n.join("Mallory", None, 5000);
    n.players[cheat].cheat = true;
    n.until(90, "end", |n| n.players[0].phase == Some(Phase::MatchOver));
    let last = n.results().pop().unwrap().clone();
    assert_eq!((last[0].0.as_str(), last[1].1.points), ("Ada", 0));
    assert!(last[0].1.verified && asked.load(Ordering::Relaxed) >= 3);
    assert!(n.players[0].rejected > 0);
}

/// Nothing a stranger or a player sends may stop the server or make it answer more than it got.
#[test]
fn garbage_and_forged_packets() {
    let mut n = Net::new(config(Mode::TimeAttack), GOOD, None);
    n.join("Ada", None, 6000);
    n.run(5);
    let mut real: Vec<Vec<u8>> = vec![Packet::Hello { version: PROTOCOL, nonce: 5 }.write()];
    let mut rng = Rng(42);
    for round in 0..60_000u64 {
        n.now += 50;
        if round % 100 == 0 {
            n.step();
            real.extend(n.wire.iter().take(3).map(|p| p.3.clone()));
            if real.len() > 200 {
                real.drain(..100);
            }
        }
        let mut b = if rng.below(4) == 0 {
            (0..rng.below(1400)).map(|_| rng.next() as u8).collect()
        } else {
            real[rng.below(real.len() as u64) as usize].clone()
        };
        for _ in 0..rng.below(4) {
            if !b.is_empty() {
                let at = rng.below(b.len() as u64) as usize;
                match rng.below(3) {
                    0 => b[at] = rng.next() as u8,
                    1 => b.truncate(at),
                    _ => b.insert(at, rng.next() as u8),
                }
            }
        }
        let stranger = SocketAddr::from(([172, 16, rng.below(4) as u8, rng.below(250) as u8], 5));
        let mut out = Vec::new();
        n.server.receive(n.now, stranger, &b, &mut out);
        assert!(out.iter().map(|(_, a)| a.len()).sum::<usize>() < b.len().max(1), "answer longer than the question");
        assert!(out.is_empty() || b.len() == HELLO_BYTES);
        // The same from the player's own address and against the client.
        let own = n.players[0].addr;
        n.server.receive(n.now, own, &b, &mut Vec::new());
        n.players[0].client.receive(n.now + offset(0), &b);
    }
    assert!(n.server.players() <= 1);
    // A newcomer still gets in.
    n.wire.clear();
    n.run(2);
    let i = n.join("Bob", None, 6000);
    n.run(5);
    assert_eq!(n.players[i].connections, [false]);
}

#[test]
fn a_connection_is_bound_to_its_address() {
    let mut n = Net::new(config(Mode::TimeAttack), GOOD, None);
    n.join("Ada", None, 6000);
    n.run(3);
    n.until(5, "a packet under way", |n| n.wire.iter().any(|p| p.2.is_none()));
    let packet = n.wire.iter().find(|p| p.2.is_none()).unwrap().3.clone();
    let Ok(Packet::Data { conn, .. }) = Packet::read(&packet) else { panic!("no data packet") };
    let thief: SocketAddr = "10.0.7.7:1".parse().unwrap();
    let mut out = Vec::new();
    n.server.receive(n.now, thief, &Packet::Data { conn, sealed: &[0; 40] }.write(), &mut out);
    n.server.receive(n.now, thief, &packet, &mut out);
    n.server.tick(n.now, &mut out);
    assert_eq!(n.server.players(), 1);
    assert!(out.iter().all(|(to, _)| *to == n.players[0].addr));
}

/// One game from start to end with every choice of up to two modes, and with all of them.
fn every_choice_of_modes(session: Mode) {
    let single = Modes::NAMES.map(|n| Modes::named([n]).unwrap());
    let mut choices = vec![Modes::default(), Modes::ALL.without(Modes { coop: true, ..Modes::default() }), Modes::ALL];
    for (i, a) in single.iter().enumerate() {
        choices.extend(single[i..].iter().map(|b| a.and(*b)));
    }
    for modes in choices {
        for players in [2, 4] {
            let what = format!("{session:?} {modes:?} {players}");
            let mut course = String::from("opentmf-mode 1\n");
            if modes.items {
                (0..4).for_each(|x| course += &format!("itembox {} 0.5 60\n", x * 3));
            }
            if modes.coop {
                course += "plate 0 0 30 0 8 4 1 hold\ngate 0 0 90 0 8 4 1\n";
            }
            let tracks = ["A", "B"].map(|u| Track { course: Course::parse(&course).unwrap(), ..track(u) }).to_vec();
            let mut cfg = config(session);
            cfg.settings.game = game(session, modes);
            cfg.settings.start_when_ready = players as u8;
            if modes.names().any(|m| clash(session.into(), m).is_some()) {
                assert!(Server::new(cfg, tracks, None).is_err(), "{what}");
                continue;
            }
            let mut n = Net::with(cfg, tracks, GOOD, None);
            for i in 0..players {
                let p = n.join(["Ada", "Bob", "Cleo", "Dan"][i], None, 6000 + i as u32 * 500);
                n.players[p].eager = true;
            }
            if session == Mode::Coop {
                // It has no last track: on with the next one after every result.
                n.until(150, &what, |n| n.players.iter().all(|p| p.cup.len() == 2));
                let slowest = 6000 + (players as u32 - 1) * 500;
                assert!(n.players.iter().all(|p| p.cup.iter().all(|r| r.team_ms == Some(slowest))), "{what}");
            } else {
                n.until(150, &what, |n| n.players.iter().all(|p| p.phase == Some(Phase::MatchOver)));
            }
            for p in &n.players {
                assert_eq!(p.closed, None, "{what}");
                let on: Vec<&str> = p.offer.as_ref().unwrap().modes.iter().map(|t| t.name.as_str()).collect();
                assert_eq!(on, modes.names().collect::<Vec<_>>(), "{what}");
                assert!(!modes.items || p.news.contains_key("items"), "{what}: no news of the items");
                assert!(p.states > 100, "{what}");
            }
            if session == Mode::Cup {
                let first = &n.players[0].cup;
                assert_eq!((first.len(), first[0].rows.len()), (2, players), "{what}");
                assert!(n.players.iter().all(|p| p.cup == *first), "{what}: one result for all");
                assert_eq!(n.results().last().unwrap()[0].0, "Ada", "{what}");
            }
        }
    }
}

#[test]
fn time_attack_with_every_choice_of_modes() {
    every_choice_of_modes(Mode::TimeAttack);
}

#[test]
fn rounds_with_every_choice_of_modes() {
    every_choice_of_modes(Mode::Rounds);
}

#[test]
fn a_cup_with_every_choice_of_modes() {
    every_choice_of_modes(Mode::Cup);
}

#[test]
fn coop_with_every_choice_of_modes() {
    every_choice_of_modes(Mode::Coop);
}

#[test]
fn who_comes_during_a_cup_waits_for_the_next_race() {
    let mut cfg = config(Mode::Cup);
    cfg.settings.choice = Choice::Host;
    let mut n = Net::new(cfg, BAD, None);
    n.join("Ada", None, 6000);
    n.join("Bob", None, 7000);
    n.run(15);
    assert!(n.players.iter().all(|p| p.phase == Some(Phase::Lobby)), "nobody is thrown into a race");
    assert_eq!(n.ask(Request::Start), Reply::Done);
    n.until(60, "first race", |n| n.players.iter().all(|p| p.phase == Some(Phase::Race)));
    let late = n.join("Cleo", None, 5000);
    n.until(60, "first result", |n| !n.players[0].cup.is_empty());
    assert!(n.players[late].places.is_empty() && n.players[0].cup[0].rows.len() == 2);
    n.until(90, "end of the cup", |n| n.players.iter().all(|p| p.phase == Some(Phase::MatchOver)));
    let second = &n.players[0].cup[1];
    assert_eq!(second.rows.len(), 3);
    let place = |p: usize| second.rows.iter().find(|(id, _)| Some(*id) == n.players[p].me).and_then(|(_, r)| r.place);
    assert_eq!((place(late), place(0)), (Some(0), Some(1)));
    let places: Vec<u8> = n.players.iter().map(|p| p.places.last().unwrap().unwrap().0).collect();
    let mut sorted = places.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, [0, 1, 2], "everybody has a start place of their own");
    n.until(60, "back in the lobby", |n| n.players.iter().all(|p| p.phase == Some(Phase::Lobby)));
}

#[test]
fn a_vote_decides_the_game() {
    let mut cfg = config(Mode::Rounds);
    cfg.settings.choice = Choice::Vote;
    let mut n = Net::new(cfg, GOOD, None);
    for name in ["Ada", "Bob", "Cleo"] {
        n.join(name, None, 6000);
    }
    n.run(3);
    let kart = game(Mode::Cup, Modes { items: true, ..Default::default() });
    assert!(n.players[0].client.request(&Request::Propose { game: game(Mode::TimeAttack, Modes::default()) }));
    n.run(1);
    assert!(n.players[1].client.request(&Request::Propose { game: kart }));
    n.run(1);
    assert!(n.players[2].client.request(&Request::Vote { proposal: 1 }));
    n.until(40, "race", |n| n.players.iter().all(|p| p.phase == Some(Phase::Race)));
    assert!(n.players.iter().all(|p| p.offer.as_ref().is_some_and(|o| o.mode == Mode::Cup && o.modes[0].name == "items")));
}

#[test]
fn the_boxes_of_a_track_the_server_does_not_know_come_from_the_players() {
    let spots = |n: usize, x: f32| (0..n).map(|i| BoxSpot::from([x, 0.0, 900.0 + 6.0 * i as f32])).collect::<Vec<_>>();
    for (second, boxes) in [(spots(200, 0.0), 200), (spots(200, 2.0), 0)] {
        let mut cfg = config(Mode::Cup);
        cfg.settings.game = game(Mode::Cup, Modes { items: true, ..Default::default() });
        cfg.settings.start_when_ready = 2;
        let mut n = Net::with(cfg, vec![track("A")], BAD, None);
        for (name, rows) in [("Ada", spots(200, 0.0)), ("Bob", second)] {
            let p = n.join(name, None, 20_000);
            (n.players[p].eager, n.players[p].rows) = (true, rows);
        }
        n.until(60, "race", |n| n.players.iter().all(|p| p.phase == Some(Phase::Race)));
        n.run(5);
        assert!(n.players.iter().all(|p| p.boxes == boxes && p.closed.is_none()), "{boxes}");
    }
}

#[test]
fn a_missing_track_is_passed_on_only_if_the_owner_wants_it() {
    let dir = std::env::temp_dir().join(format!("opentmf-simnet-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("one.Challenge.Gbx");
    std::fs::write(&path, challenge("One")).unwrap();
    for share in [false, true] {
        let mut cfg = config(Mode::Rounds);
        cfg.settings.share_tracks = share;
        let mut n = Net::with(cfg, vec![Track::read(&path).unwrap()], BAD, None);
        n.join("Ada", None, 6000);
        let lacks = n.join("Bob", None, 7000);
        n.players[lacks].lacks = true;
        // The file is read beside the server's thread, in real time.
        for _ in 0..30 {
            n.run(1);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(n.players[lacks].file, share.then(|| challenge("One")));
        assert_eq!(n.players[lacks].offer.as_ref().unwrap().size.is_some(), share);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A folder that takes every track.
struct Folder;

impl Store for Folder {
    fn save_settings(&mut self, _: &Settings) -> Result<(), String> {
        Ok(())
    }
    fn save_people(&mut self, _: &[Person]) -> Result<(), String> {
        Ok(())
    }
    fn add_track(&mut self, track: &Track, _: &[u8]) -> Result<Track, String> {
        Ok(track.clone())
    }
    fn remove_track(&mut self, _: &Track) -> Result<(), String> {
        Ok(())
    }
    fn save_order(&mut self, _: &[Track]) -> Result<(), String> {
        Ok(())
    }
}

#[test]
fn an_empty_server_waits_for_tracks_and_an_owner() {
    let mut cfg = config(Mode::Rounds);
    cfg.settings.choice = Choice::Host;
    let mut n = Net::new(config(Mode::Rounds), GOOD, None);
    n.server = Server::with_store(cfg, Vec::new(), None, Box::new(Folder)).unwrap();
    let ada = n.join("Ada", None, 6000);
    let bob = n.join("Bob", None, 6000);
    n.run(3);
    assert!(n.players.iter().all(|p| p.phase == Some(Phase::Lobby) && p.offer.as_ref().is_some_and(|o| o.uid.is_empty())));
    assert_eq!(n.players[ada].role, Some(Role::Player));
    assert!(n.players[bob].client.request(&Request::Pair { code: "00000000".into() }));
    n.run(1);
    let code = n.server.first_code();
    assert!(n.players[ada].client.request(&Request::Pair { code }));
    n.run(2);
    assert_eq!((n.players[ada].role, n.players[bob].role), (Some(Role::Owner), Some(Role::Player)));
    assert!(n.players[bob].client.request(&Request::Start));
    n.run(1);
    assert!(matches!(n.players[bob].replies.last(), Some(Reply::Error { .. })), "a player starts nothing");
    let _ = n.players[bob].client.upload(challenge("Evil"));
    n.run(2);
    assert!(n.ask(Request::Tracks) == Reply::Tracks { tracks: Vec::new() }, "a player uploads nothing");
    assert!(n.players[ada].client.upload(challenge("One")));
    // The file is read on a thread in real time, which a busy computer delays.
    let known = |n: &Net| n.players.iter().all(|p| p.closed.is_some() || p.offer.as_ref().is_some_and(|o| o.uid == "One"));
    for _ in 0..200 {
        if known(&n) {
            break;
        }
        n.run(1);
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(known(&n));
    assert!(n.players[ada].client.request(&Request::Start));
    n.until(30, "race", |n| n.players[ada].phase == Some(Phase::Race));
}

#[test]
fn a_player_manages_nothing() {
    let mut n = Net::new(config(Mode::TimeAttack), GOOD, None);
    let ada = n.join("Ada", None, 6000);
    let bob = n.join_as("Bob", None, 6000, Identity::new());
    n.until(30, "race", |n| n.players[ada].phase == Some(Phase::Race));
    let Reply::Status(before) = n.ask(Request::Status) else { panic!() };
    let other = before.players.iter().find(|p| p.name == "Ada").unwrap();
    let Reply::Settings { settings } = n.ask(Request::Settings) else { panic!() };
    let orders = [
        Request::Next,
        Request::End,
        Request::Kick { player: other.player },
        Request::Ban { id: other.id.clone() },
        Request::Unban { id: other.id.clone() },
        Request::Settings,
        Request::ChangeSettings { settings: Settings { max_players: 1, ..settings.clone() } },
        Request::Choose { game: settings.game.clone() },
        Request::Start,
        Request::SetRole { id: other.id.clone(), role: Role::Admin },
        Request::CancelBallot,
        Request::Stop,
    ];
    for r in orders {
        n.players[bob].replies.clear();
        assert!(n.players[bob].client.request(&r));
        n.run(1);
        assert!(matches!(n.players[bob].replies.last(), Some(Reply::Error { why: Refusal::Role, .. })), "{r:?}: {:?}", n.players[bob].replies);
    }
    let Reply::Status(after) = n.ask(Request::Status) else { panic!() };
    assert_eq!((after.phase, after.track, after.players.len()), (before.phase, before.track, 2));
    assert_eq!(n.ask(Request::Settings), Reply::Settings { settings });
    assert!(n.players.iter().all(|p| p.closed.is_none()));
}

#[test]
fn banned_players_stay_out_and_the_same_key_plays_once() {
    let mut n = Net::new(config(Mode::Rounds), GOOD, None);
    let key = Identity::new();
    let again = || Identity::from_secret(key.secret().to_owned().into());
    let bob = n.join_as("Bob", None, 6000, again());
    n.join("Ada", None, 6000);
    n.run(3);
    let twice = n.join_as("Bob", None, 6000, again());
    n.run(3);
    assert_eq!((n.players[bob].closed, n.players[twice].closed, n.server.players()), (Some(Reason::Replaced), None, 2));
    let thief = n.join("Bob", None, 6000);
    n.run(3);
    let name = |p: usize| n.players[1].names.get(&n.players[p].me.unwrap()).cloned().unwrap();
    assert!(name(twice) == "Bob" && name(thief) != "Bob", "the name belongs to the first key");
    assert_eq!(n.ask(Request::Ban { id: key.id().text() }), Reply::Done);
    n.run(2);
    assert_eq!(n.players[twice].closed, Some(Reason::Banned));
    let back = n.join_as("Someone", None, 6000, again());
    n.run(3);
    assert_eq!(n.players[back].closed, Some(Reason::Banned));
}

/// A race with players who listen, each under the number of the place in `players`.
fn talking(change: impl Fn(&mut Settings), names: &[&str]) -> Net {
    let mut cfg = config(Mode::TimeAttack);
    change(&mut cfg.settings);
    let mut n = Net::new(cfg, GOOD, None);
    for name in names {
        n.join(name, None, 60_000);
    }
    n.until(60, "race", |n| n.players.iter().all(|p| p.phase == Some(Phase::Race)));
    for i in 0..names.len() {
        n.say(i, Request::Listen);
    }
    n
}

impl Net {
    /// The answer to a request of a player.
    fn say(&mut self, i: usize, r: Request) -> Reply {
        let before = self.players[i].replies.len();
        assert!(self.players[i].client.request(&r));
        let own = |r: &&Reply| matches!(r, Reply::Done | Reply::Error { .. } | Reply::Listening { .. });
        self.until(5, "answer", |n| n.players[i].replies[before..].iter().any(|r| own(&r)));
        self.players[i].replies[before..].iter().find(own).cloned().unwrap()
    }

    fn chat(&mut self, i: usize, text: &str) -> Reply {
        self.say(i, Request::Chat { text: text.into() })
    }

    fn heard(&self, i: usize) -> Vec<&str> {
        self.players[i].replies.iter().filter_map(|r| if let Reply::Chat { text, .. } = r { Some(text.as_str()) } else { None }).collect()
    }

    fn ballot(&self, i: usize) -> Option<Ballot> {
        self.players[i].replies.iter().rev().find_map(|r| if let Reply::Ballot { ballot, .. } = r { Some(ballot.clone()) } else { None }).flatten()
    }

    /// Tracks the server has started with.
    fn tracks(&self) -> usize {
        self.log.iter().filter(|e| matches!(e, ServerEvent::Track { .. })).count()
    }
}

fn why(r: &Reply) -> Option<Refusal> {
    if let Reply::Error { why, .. } = r { Some(*why) } else { None }
}

#[test]
fn a_line_reaches_everybody_who_listens_and_no_log() {
    let mut n = talking(|_| (), &["Ada", "Bob"]);
    let old = n.join("Cleo", None, 60_000);
    n.run(3);
    assert_eq!(why(&n.chat(old, "me too")), Some(Refusal::Request), "only who has asked to listen");
    assert_eq!(n.chat(0, "Hal\u{202e}lo\n $f00Bob\u{200b} "), Reply::Done);
    n.run(1);
    assert!((0..2).all(|i| n.heard(i) == ["Hallo $f00Bob"]) && n.heard(old).is_empty());
    let from = n.players[1].replies.iter().find_map(|r| if let Reply::Chat { player, .. } = r { Some(*player) } else { None });
    assert_eq!(from, n.players[0].me);
    let Reply::Status(s) = n.ask(Request::Status) else { panic!() };
    assert!(!format!("{:?}{:?}", n.log, s).contains("Hallo"));
}

#[test]
fn lines_are_checked_and_braked() {
    let mut n = talking(|_| (), &["Ada", "Bob"]);
    for bad in ["", " \u{200b}\n", &"x".repeat(121), &format!("$f00{}", "x".repeat(117))] {
        assert_eq!(why(&n.chat(0, bad)), Some(Refusal::Value), "{bad:?}");
    }
    assert_eq!(n.chat(0, &format!("$f00{}", "x".repeat(116))), Reply::Done, "120 with the code");
    let all: Vec<Reply> = (0..4).map(|i| n.chat(0, &format!("line {i}"))).collect();
    assert!(all[..2].iter().all(|r| *r == Reply::Done) && all[2..].iter().all(|r| why(r) == Some(Refusal::Limit)), "{all:?}");
    assert_eq!(n.chat(1, "I still may"), Reply::Done);
    n.run(4);
    assert_eq!(n.chat(0, "again"), Reply::Done);
}

#[test]
fn who_is_removed_or_banned_says_nothing_more() {
    let mut n = talking(|_| (), &["Ada", "Bob"]);
    let (bob, now) = (n.players[1].me.unwrap(), n.now);
    let line = || Request::Chat { text: "and another thing".into() };
    assert_eq!(why(&n.server.ask(Role::Banned, Some(bob), line(), now)), Some(Refusal::Role));
    assert_eq!(n.ask(Request::Kick { player: bob }), Reply::Done);
    assert_eq!(why(&n.server.ask(Role::Player, Some(bob), line(), now)), Some(Refusal::Role));
    n.run(1);
    assert!(n.heard(0).is_empty());
}

#[test]
fn chat_and_ballots_can_be_switched_off() {
    let mut n = talking(|_| (), &["Ada", "Bob"]);
    assert_eq!(n.players[0].switches, Switches { chat: true, ballots: true });
    let Reply::Settings { settings } = n.ask(Request::Settings) else { panic!() };
    assert_eq!(n.ask(Request::ChangeSettings { settings: Settings { chat: false, ballots: false, ..settings } }), Reply::Done);
    n.run(1);
    assert!(n.players.iter().all(|p| p.replies.contains(&Reply::Listening { chat: false, ballots: false })), "told at once");
    assert_eq!(why(&n.chat(0, "Hallo")), Some(Refusal::Value));
    assert_eq!(why(&n.say(0, Request::Call { what: Motion::Next })), Some(Refusal::Value));
    // As with a server from before there was a chat.
    let late = n.join("Cleo", None, 60_000);
    n.run(3);
    assert!(!n.players[late].switches.any());
}

/// Version 0.4.1 ends the connection at a reply it does not know, and refuses settings with a new field.
#[test]
fn an_older_program_gets_nothing_new() {
    let mut n = talking(|_| (), &["Ada", "Bob"]);
    let old = n.join("Cleo", None, 60_000);
    n.run(3);
    for r in [Request::Lobby, Request::Tracks, Request::Settings] {
        assert!(n.players[old].client.request(&r));
    }
    n.chat(0, "Hallo");
    n.say(1, Request::Call { what: Motion::Next });
    n.run(2);
    assert!(n.ballot(0).is_some());
    let known = ["done", "error", "status", "people", "tracks", "settings", "code", "lobby"];
    assert!(n.players[old].replies.len() >= 3);
    for r in &n.players[old].replies {
        let v: serde_json::Value = serde_json::from_slice(&r.to_json()).unwrap();
        assert!(known.contains(&v["is"].as_str().unwrap()), "{v}");
    }
    let Reply::Settings { settings } = n.ask(Request::Settings) else { panic!() };
    let v = serde_json::to_value(&settings).unwrap();
    assert!(v.get("chat").is_none() && v.get("ballots").is_none());
}

#[test]
fn unknown_settings_are_the_servers_own() {
    let mut n = Net::new(config(Mode::TimeAttack), GOOD, None);
    let Reply::Settings { mut settings } = n.ask(Request::Settings) else { panic!() };
    settings.other.insert("owner".into(), "me".into());
    assert_eq!(n.ask(Request::ChangeSettings { settings }), Reply::Done);
    assert!(matches!(n.ask(Request::Settings), Reply::Settings { settings } if settings.other.is_empty()));
}

#[test]
fn a_ballot_goes_by_the_votes_cast() {
    let mut n = talking(|_| (), &["Ada", "Bob", "Cleo"]);
    let next = || Request::Call { what: Motion::Next };
    let before = n.tracks();
    assert_eq!(n.say(0, next()), Reply::Done);
    assert_eq!(why(&n.say(1, next())), Some(Refusal::Value), "one at a time");
    n.say(1, Request::Ballot { yes: true });
    n.say(1, Request::Ballot { yes: false });
    n.run(1);
    let b = n.ballot(2).unwrap();
    assert_eq!((b.what, b.by, b.yes, b.no), (Motion::Next, n.players[0].me, 1, 1), "a vote may be changed");
    n.say(2, Request::Ballot { yes: false });
    n.run(1);
    assert!(n.players.iter().enumerate().all(|(i, _)| n.ballot(i).is_none()) && n.tracks() == before, "voted down");
    assert!(n.players[1].replies.contains(&Reply::Ballot { ballot: None, passed: Some(false) }));
    assert_eq!(why(&n.say(0, next())), Some(Refusal::Limit), "not again so soon");
    assert_eq!(n.say(1, next()), Reply::Done);
    n.say(2, Request::Ballot { yes: true });
    n.run(5);
    assert_eq!(n.tracks(), before, "Ada may still vote");
    n.run(27);
    assert_eq!((n.tracks(), n.ballot(0)), (before + 1, None), "the time is over");
}

#[test]
fn the_vote_of_somebody_who_leaves_does_not_count() {
    let mut n = talking(|_| (), &["Ada", "Bob", "Cleo"]);
    let before = n.tracks();
    n.say(0, Request::Call { what: Motion::Next });
    let ada = n.players[0].me.unwrap();
    assert_eq!(n.ask(Request::Kick { player: ada }), Reply::Done);
    n.run(1);
    let b = n.ballot(1).unwrap();
    assert_eq!((b.by, b.yes, b.no), (None, 0, 0));
    n.say(1, Request::Ballot { yes: false });
    n.say(2, Request::Ballot { yes: true });
    n.run(1);
    assert_eq!((n.ballot(1), n.tracks()), (None, before), "one to one is no majority");
}

#[test]
fn whoever_runs_the_server_calls_a_ballot_off() {
    let mut n = talking(|_| (), &["Ada", "Bob"]);
    let before = n.tracks();
    assert_eq!(why(&n.ask(Request::CancelBallot)), Some(Refusal::Value));
    n.say(0, Request::Call { what: Motion::Next });
    assert_eq!(n.ask(Request::CancelBallot), Reply::Done);
    n.run(1);
    assert_eq!((n.ballot(1), n.tracks()), (None, before));
    assert_eq!(why(&n.say(1, Request::Ballot { yes: true })), Some(Refusal::Value));
}

#[test]
fn alone_the_wish_is_enough() {
    let mut n = talking(|_| (), &["Ada"]);
    let before = n.tracks();
    assert_eq!(n.say(0, Request::Call { what: Motion::Next }), Reply::Done);
    n.run(1);
    assert_eq!(n.tracks(), before + 1);
}

#[test]
fn a_ballot_for_a_game_stays_inside_what_is_allowed() {
    let cup = || Request::Call { what: Motion::Game(game(Mode::Cup, Modes::default())) };
    let mut n = talking(|_| (), &["Ada"]);
    assert_eq!(why(&n.say(0, cup())), Some(Refusal::Value), "the server plays its own game");
    let open = |s: &mut Settings| (s.choice, s.start_after_seconds) = (Choice::Vote, 1);
    let mut n = talking(|s| { open(s); s.sessions.cup = false; }, &["Ada"]);
    assert_eq!(why(&n.say(0, cup())), Some(Refusal::Value), "no cups here");
    let mut n = talking(open, &["Ada"]);
    assert_eq!(n.say(0, cup()), Reply::Done);
}
