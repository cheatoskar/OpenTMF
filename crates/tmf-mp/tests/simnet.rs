//! Server and clients over a simulated line with loss, repetition, jitter and reordering. No sockets, no real time.

use std::collections::{BTreeMap, VecDeque};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tmf_collide::net::Outline;
use tmf_modes::items::BoxSpot;
use tmf_modes::View;
use tmf_modes::football::arena::Size;
use tmf_modes::objects::Course;
use tmf_modes::portals::{Change, Gate};
use tmf_mp::admin::{Panels, Person, PlayerNames, Refusal, Reply, Request, Role, Scan, Settings, Store};
use tmf_mp::client::{Client, ClientConfig, ClientEvent};
use tmf_mp::flow::{FlowSettings, Mode, Phase, RaceResult};
use tmf_mp::game::{Choice, Game, Modes, clash};
use tmf_mp::inputs::InputLog;
use tmf_mp::modes::{collision, portal, rules};
use tmf_mp::msg::{HELLO_BYTES, Packet, Reason, ScoreRow, ToServer, TrackOffer};
use tmf_mp::panel::{self, Item, Panel};
use tmf_mp::records::Records;
use tmf_mp::secure::Identity;
use tmf_mp::server::{Server, ServerConfig, ServerEvent, log_line};
use tmf_mp::state::{CarPose, Stamped};
use tmf_mp::talk::{Ballot, JUST_ENDED, Motion, Switches};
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
    /// Touches nothing.
    asleep: bool,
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
    panels: Vec<Panel>,
    panel_news: usize,
    /// The match of two teams as it is shown.
    seen: View,
    /// What each of the other modes says of this race, and the portals that stand.
    views: BTreeMap<String, View>,
    portals: BTreeMap<(u8, u8), Change>,
    /// Goes no further than this.
    halt: f32,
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
            client: Client::new(ClientConfig { name: name.into(), password: password.map(Into::into), me, ..Default::default() }, self.now + offset(i)),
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
            asleep: false,
            eager: false,
            rows: Vec::new(),
            boxes: 0,
            offer: None,
            file: None,
            places: Vec::new(),
            cup: Vec::new(),
            news: BTreeMap::new(),
            replies: Vec::new(),
            panels: Vec::new(),
            panel_news: 0,
            seen: View::default(),
            views: BTreeMap::new(),
            portals: BTreeMap::new(),
            halt: f32::MAX,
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
                    if p.phase == Phase::Countdown {
                        self.seen = View::default();
                        self.views.clear();
                        self.portals.clear();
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
                        "items" | "coop" | "football" | "machines" => {
                            let news = rules::News::read(&data).expect("readable");
                            if let rules::News::Boxes(b) = &news {
                                self.boxes = b.len();
                            }
                            if name == "football" {
                                news.apply(&mut self.seen);
                            } else {
                                news.apply(self.views.entry(name.clone()).or_default());
                            }
                        }
                        "portal" => {
                            let c = portal::read(&data).expect("readable");
                            self.portals.insert((c.owner, c.slot), c);
                        }
                        _ => drop(collision::Message::read(&data).expect("readable")),
                    }
                    *self.news.entry(name).or_default() += 1;
                }
                ClientEvent::Reply(r) => self.replies.push(r),
                ClientEvent::Panels(p) => {
                    self.panels = p;
                    self.panel_news += 1;
                }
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
            let position = [f32::from(self.me.unwrap_or(0)) * 3.0, 0.0, (driven * 30.0).min(self.halt)];
            let velocity = [0.0, 0.0, if position[2] < self.halt { 30.0 } else { 0.0 }];
            let pose = CarPose { position, velocity, wheel_contact: [true; 4], ..Default::default() };
            self.client.set_state(Stamped { at_ms: now, run: self.run as u8, presses: if self.asleep { 0 } else { (now / 1000) as u8 }, pose, ..Default::default() });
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
    // The sender may be made up, so all questions share one limit; an answer is never longer than its question.
    let answers = (0..50_000).filter(|_| !ask("192.168.0.9:5000").is_empty()).count();
    assert!(answers <= 20_000, "{answers} answers to a flood");
}

#[test]
fn what_a_server_is_like_is_told_page_by_page() {
    use tmf_mp::details::{Details, Limit, PLAYERS, Page, TRACKS};
    let mut cfg = config(Mode::Rounds);
    cfg.settings.comment = "$f00Welcome".into();
    let uids: Vec<String> = (b'A'..b'A' + 20).map(|c| char::from(c).to_string()).collect();
    let list = uids.iter().map(|u| Track { gold_ms: Some(25_000), environment: Some(1), ..track(u) }).collect();
    cfg.per_address = 99;
    let mut n = Net::with(cfg, list, GOOD, None);
    for _ in 0..PLAYERS + 2 {
        n.join("Ada", None, 6000);
    }
    n.run(2);
    fn ask(n: &mut Net, from: &str, page: Page) -> Option<Details> {
        let question = Packet::Look { version: PROTOCOL, nonce: 7, page }.write();
        let mut out = Vec::new();
        // The brake is not what is tested here.
        n.now += 1_000_000;
        n.server.receive(n.now, from.parse().unwrap(), &question[..question.len() - 1], &mut out);
        assert!(out.is_empty(), "a short question gets no answer");
        n.server.receive(n.now, from.parse().unwrap(), &question, &mut out);
        let (to, answer) = out.pop()?;
        assert!(to == from.parse().unwrap() && out.is_empty() && answer.len() <= question.len());
        match Packet::read(&answer) {
            Ok(Packet::Details { nonce: 7, details, .. }) => Some(details),
            other => panic!("{other:?}"),
        }
    }
    let players = |d: Option<Details>| match d {
        Some(Details::Players { comment, limit, named, names }) => (comment, limit, named, names.len()),
        other => panic!("{other:?}"),
    };
    let tracks = |d: Option<Details>| match d {
        Some(Details::Tracks { total, tracks }) => (total, tracks.len()),
        other => panic!("{other:?}"),
    };
    let (home, away) = ("192.168.0.9:5000", "203.0.113.9:5000");
    assert_eq!(ask(&mut n, away, Page::Players(0)), None, "a server for the own network");
    let limit = match n.ask(Request::Lobby) {
        Reply::Lobby { lobby } => Limit::Points(lobby.game.points_limit),
        other => panic!("{other:?}"),
    };
    assert_eq!(players(ask(&mut n, home, Page::Players(0))), ("$f00Welcome".into(), limit, 10, PLAYERS));
    assert_eq!(players(ask(&mut n, home, Page::Players(8))).3, 2);
    assert_eq!(tracks(ask(&mut n, home, Page::Tracks(0))), (20, TRACKS));
    assert_eq!(tracks(ask(&mut n, home, Page::Tracks(12))), (20, 8));
    for nonsense in [Page::Players(u16::MAX), Page::Players(10), Page::Tracks(20), Page::Tracks(u16::MAX)] {
        match ask(&mut n, home, nonsense) {
            Some(Details::Players { names, .. }) => assert!(names.is_empty()),
            Some(Details::Tracks { tracks, .. }) => assert!(tracks.is_empty()),
            None => panic!("{nonsense:?}"),
        }
    }
    for (player_names, at_home, outside) in [(PlayerNames::Lan, 10, 0), (PlayerNames::Everybody, 10, 10), (PlayerNames::Nobody, 0, 0)] {
        let Reply::Settings { settings } = n.ask(Request::Settings) else { panic!() };
        assert_eq!(n.ask(Request::ChangeSettings { settings: Settings { public: true, player_names, has_password: false, ..settings } }), Reply::Done);
        for (from, named) in [(home, at_home), (away, outside)] {
            let p = players(ask(&mut n, from, Page::Players(0)));
            assert_eq!((usize::from(p.2), p.3), (named, named.min(PLAYERS)), "{player_names:?} {from}");
        }
    }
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
    assert!(n.players[cheat].rejected > 0 && n.players[0].rejected == 0, "only the driver hears of it");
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
                assert_eq!(on, modes.with_brought().names().collect::<Vec<_>>(), "{what}");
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

/// As `scripts/server/portal-coop.toml` sets it, on a track with everything the campaign for two has: one holds a plate and a
/// gate opens for the other, everybody sees the portals of everybody, a third comes in the middle, and one goes.
#[test]
fn portals_in_co_op_with_somebody_who_comes_and_somebody_who_goes() {
    let course = "opentmf-mode 2\nneeds portal coop machines\nplate 0 0 40 0 60 10 1 hold\ngate 0 0 100 0 48 8 1 slide in square 0 0\njoin 0 0 160 0 60 30 2\ngate 0 0 200 0 48 8 2 slide in square 0 0\ncube 40 0 60 0 12 12 3";
    let tracks = ["A", "B"].map(|u| Track { course: Course::parse(course).unwrap(), ..track(u) }).to_vec();
    let mut cfg = config(Mode::Coop);
    cfg.settings.game = game(Mode::Coop, Modes { portal: true, coop: true, ..Modes::default() });
    (cfg.settings.start_after_seconds, cfg.settings.start_min_players, cfg.settings.max_players) = (5, 2, 4);
    let mut n = Net::with(cfg, tracks, BAD, None);
    let ada = n.join("Ada", None, 40_000);
    n.run(30);
    assert_eq!(n.players[ada].phase, Some(Phase::Lobby), "one alone waits");
    let bob = n.join("Bob", None, 40_000);
    // On the plate, and before the gate.
    (n.players[ada].halt, n.players[bob].halt) = (40.0, 85.0);
    n.until(40, "race", |n| n.players.iter().all(|p| p.phase == Some(Phase::Race)));
    let on: Vec<&str> = n.players[ada].offer.as_ref().unwrap().modes.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(on, ["portal", "coop", "machines"]);
    // The gate and the meeting point as player `i` has them, and whether both are shut for that player.
    fn of(p: &Player) -> (Vec<bool>, u64) {
        let v = &p.views["coop"];
        (v.plates.iter().chain(&v.joins).copied().collect(), v.cars[usize::from(p.me.unwrap())].closed)
    }
    n.until(4, "the gate opens for both", |n| n.players.iter().all(|p| p.views.contains_key("coop") && of(p) == (vec![true, false], 2)));
    n.run(3);
    let index = n.players[ada].offer.as_ref().unwrap().modes.iter().position(|m| m.name == "portal").unwrap() as u8;
    let round_of = n.players[ada].offer.as_ref().unwrap().round_of;
    for (i, x) in [(ada, 0.0), (bob, 30.0)] {
        for slot in 0..2 {
            let gate = Gate::new([x + 12.0 * f32::from(slot), 3.0, 95.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]).unwrap();
            // Whose it is says the server.
            let c = Change { owner: 7, slot, tick: u32::from(slot) + 1, gate: Some(gate) };
            n.players[i].client.send(&ToServer::Mode { round_of, index, data: c.to_bytes().to_vec() });
        }
    }
    fn standing(p: &Player) -> Vec<(u8, u8)> {
        p.portals.iter().filter(|(_, c)| c.gate.is_some()).map(|(k, _)| *k).collect()
    }
    n.until(3, "both see the portals of both", |n| n.players.iter().all(|p| standing(p).len() == 4));

    // Who comes late watches, and is told all that stands.
    let cleo = n.join("Cleo", None, 40_000);
    n.until(10, "the late one is up to date", |n| {
        let p = &n.players[cleo];
        standing(p).len() == 4 && p.views.get("coop").is_some_and(|v| v.plates == [true] && v.joins == [false])
    });
    assert!(n.players[cleo].places.is_empty(), "drives from the next race on");
    let same = |n: &Net, a: usize, b: usize| {
        let [a, b] = [a, b].map(|i| &n.players[i]);
        a.portals == b.portals && ["coop", "machines"].iter().all(|m| (&a.views[*m].plates, &a.views[*m].joins, a.views[*m].on, a.views[*m].lifts) == (&b.views[*m].plates, &b.views[*m].joins, b.views[*m].on, b.views[*m].lifts))
    };
    assert!(same(&n, ada, bob) && same(&n, bob, cleo));

    // Nobody is on the plate any more, but one car alone cannot be helped: all is open for it.
    // Said once and maybe lost: then the server finds out by itself.
    let (from, bye) = (n.players[ada].addr, n.players[ada].client.leave());
    bye.into_iter().for_each(|b| n.post(from, None, b));
    n.players[ada].unplugged = true;
    n.until(90, "the portals go with their owner", |n| [bob, cleo].iter().all(|i| standing(&n.players[*i]).len() == 2 && !n.players[*i].names.values().any(|n| n == "Ada")));
    n.until(3, "open for who is left", |n| of(&n.players[bob]) == (vec![false, false], 0));
    assert!(same(&n, bob, cleo));
    n.players[bob].halt = f32::MAX;
    n.until(60, "result", |n| [bob, cleo].iter().all(|i| n.players[*i].cup.len() == 1));
    assert_eq!((n.players[bob].cup[0].rows.len(), n.players[bob].cup[0].team_ms), (1, Some(40_000)));

    // The next race has three and then four: the meeting point waits for the last of them.
    let dan = n.join("Dan", None, 40_000);
    n.players[dan].halt = 60.0;
    n.until(60, "next race", |n| n.players[dan].phase == Some(Phase::Race) && n.players[dan].places.len() == 1);
    assert_eq!(n.players[dan].places[0].unwrap().1, 3, "three start");
    assert!([bob, cleo, dan].iter().all(|i| standing(&n.players[*i]).is_empty()), "no portals of the race before");
    (n.players[bob].halt, n.players[cleo].halt) = (160.0, 160.0);
    n.run(10);
    assert!([bob, cleo, dan].iter().all(|i| !of(&n.players[*i]).0[1]), "two of three are there");
    n.players[dan].halt = 160.0;
    n.until(4, "all are there", |n| [bob, cleo, dan].iter().all(|i| of(&n.players[*i]).0[1] && of(&n.players[*i]).1 & 2 == 0));
}

#[test]
fn a_restart_takes_the_portals_for_everybody() {
    let mut cfg = config(Mode::TimeAttack);
    cfg.settings.game = game(Mode::TimeAttack, Modes { portal: true, ..Modes::default() });
    let mut n = Net::new(cfg, BAD, None);
    let (ada, bob) = (n.join("Ada", None, 50_000), n.join("Bob", None, 50_000));
    let index = |n: &Net| n.players[ada].offer.as_ref().and_then(|o| o.modes.iter().position(|m| m.name == "portal")).map(|i| i as u8);
    let session = |n: &Net| n.players[ada].client.clock().session_us(n.now + offset(ada)).unwrap() / 1000;
    let shoot = |n: &mut Net, tick: u32| {
        let (index, round_of) = (index(n).unwrap(), n.players[ada].offer.as_ref().unwrap().round_of);
        let gate = Gate::new([20.0 * tick as f32, 3.0, 95.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]).ok();
        let c = Change { owner: 0, slot: tick as u8 % 2, tick, gate };
        n.players[ada].client.send(&ToServer::Mode { round_of, index, data: c.to_bytes().to_vec() });
    };
    let stand = |p: &Player| p.portals.values().filter(|c| c.gate.is_some()).count();
    n.until(60, "the countdown", |n| n.players.iter().all(|p| p.phase == Some(Phase::Countdown)) && index(n).is_some());
    shoot(&mut n, 1);
    n.until(60, "race", |n| n.players.iter().all(|p| p.phase == Some(Phase::Race) && p.started > 0));
    n.run(1);
    assert!(n.players.iter().all(|p| stand(p) == 0), "too early");
    shoot(&mut n, 2);
    shoot(&mut n, 3);
    n.until(5, "both see them", |n| n.players.iter().all(|p| stand(p) == 2));

    // Starts again: the word of it is there at once here, the clock runs two seconds later.
    n.players[ada].go = Some(session(&n) + 2000);
    n.step();
    shoot(&mut n, 4);
    n.until(1, "nobody sees them", |n| n.players.iter().all(|p| stand(p) == 0));
    n.run(3);
    assert!(n.players.iter().all(|p| stand(p) == 0), "the one of the countdown was refused");
    shoot(&mut n, 5);
    n.until(5, "of the new run", |n| n.players.iter().all(|p| stand(p) == 1));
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

/// Nobody runs it: cup after cup on tracks of its own, as `scripts/server/kart-cup.toml` sets it.
#[test]
fn a_server_alone_plays_cup_after_cup_once_two_are_there() {
    let mut cfg = config(Mode::Cup);
    cfg.settings.game = Game { races: 4, ..game(Mode::Cup, Modes { items: true, ..Default::default() }) };
    (cfg.settings.start_after_seconds, cfg.settings.start_min_players) = (15, 2);
    let mut n = Net::with(cfg, ["A", "B", "C", "D", "E", "F"].map(track).to_vec(), BAD, None);
    n.join("Ada", None, 6000);
    n.run(120);
    assert_eq!(n.players[0].phase, Some(Phase::Lobby), "one alone waits");
    n.join("Bob", None, 7000);
    n.run(10);
    assert!(n.players.iter().all(|p| p.phase == Some(Phase::Lobby)));
    n.until(60, "first race", |n| n.players.iter().all(|p| p.phase == Some(Phase::Race)));
    let late = n.join("Cleo", None, 5000);
    n.until(200, "end of the first cup", |n| n.players.iter().all(|p| p.phase == Some(Phase::MatchOver)));
    let starters = |n: &Net| n.players[0].cup.iter().map(|r| r.rows.len()).collect::<Vec<_>>();
    assert_eq!(starters(&n), [2, 3, 3, 3], "who comes late drives from the next race on");
    let three_wins = n.players[late].me.map(|me| n.players[0].scores[&me].points);
    assert_eq!(three_wins, Some(3 * 15), "and has no points for the one before");
    n.until(60, "back in the lobby", |n| n.players.iter().all(|p| p.phase == Some(Phase::Lobby)));
    n.until(300, "end of the second cup", |n| n.players.iter().all(|p| p.phase == Some(Phase::MatchOver)));
    assert_eq!(starters(&n)[4..], [3, 3, 3, 3]);
    let mut tracks: Vec<&str> = n.log.iter().filter_map(|e| if let ServerEvent::Track { title, .. } = e { Some(title.as_str()) } else { None }).collect();
    tracks.dedup();
    assert_eq!(tracks, ["A", "B", "C", "D", "E", "F", "A", "B"]);
}

fn idle(mode: Mode, modes: Modes, track: fn(&str) -> Track) -> Net {
    let mut cfg = config(mode);
    cfg.settings.game = Game { races: 4, ..game(mode, modes) };
    cfg.settings.idle_minutes = 1;
    Net::with(cfg, ["A", "B"].map(track).to_vec(), GOOD, None)
}

fn is_told(n: &Net, i: usize) -> bool {
    n.players[i].replies.contains(&Reply::Sits { on: true, idle: true })
}

#[test]
fn an_idle_player_who_touches_something_in_time_drives_on() {
    let mut n = idle(Mode::Cup, Modes::default(), track);
    n.join("Ada", None, 100_000);
    let bob = n.join("Bob", None, 95_000);
    n.players[bob].asleep = true;
    n.until(60, "race", |n| n.players.iter().all(|p| p.phase == Some(Phase::Race)));
    n.run(50);
    assert!(!is_told(&n, bob));
    n.run(20);
    assert!(is_told(&n, bob) && !is_told(&n, 0), "who drives is not idle");
    n.players[bob].asleep = false;
    n.run(2);
    assert_eq!(n.players[bob].replies.last(), Some(&Reply::Sits { on: false, idle: false }));
    n.until(60, "result", |n| !n.players[0].cup.is_empty());
    assert!(n.players[0].cup[0].rows.iter().all(|(_, r)| r.time_ms.is_some()));
}

#[test]
fn nobody_waits_for_idle_players_and_they_come_back_when_they_like() {
    let mut n = idle(Mode::Cup, Modes::default(), track);
    for name in ["Ada", "Bob"] {
        let i = n.join(name, None, 50_000_000);
        n.players[i].asleep = true;
    }
    n.until(60, "race", |n| n.players.iter().all(|p| p.phase == Some(Phase::Race)));
    n.until(70, "end of a race nobody drives", |n| n.players[0].cup.len() == 1);
    n.run(120);
    assert!((0..2).all(|i| is_told(&n, i)) && n.players[0].phase == Some(Phase::Loading), "nobody is there for the next one");
    // The program says it: this car is not on the track.
    n.players[1].time_ms = 5000;
    n.players[1].asleep = false;
    assert_eq!(n.say(1, Request::Sit { on: false }), Reply::Sits { on: false, idle: false });
    n.until(60, "second race", |n| n.players[0].cup.len() == 2);
    assert_eq!(n.players[0].cup[1].rows.iter().map(|(id, _)| *id).collect::<Vec<_>>(), [n.players[1].me.unwrap()]);
    assert_eq!(why(&n.say(1, Request::Sit { on: true })), Some(Refusal::Value), "only for teams");
}

#[test]
fn idle_footballers_make_room() {
    let mut n = idle(Mode::TimeAttack, Modes { football: true, ..Default::default() }, own_pitch);
    for i in 0..3 {
        let i = n.join(&format!("Player {i}"), None, 6000);
        n.players[i].asleep = true;
    }
    n.kicked_off();
    let out = n.teams().iter().position(Option::is_none).unwrap();
    n.players[out].asleep = false;
    n.until(100, "a match without them", |n| n.teams()[out].is_some());
    assert!((0..3).all(|i| is_told(&n, i) == (i != out)), "who only watches is not idle");
    assert_eq!(n.teams().iter().flatten().count(), 1);
    let back = (out + 1) % 3;
    n.players[back].asleep = false;
    assert_eq!(n.say(back, Request::Sit { on: false }), Reply::Sits { on: false, idle: false });
    n.until(60, "a match of two", |n| n.sizes() == [1, 1]);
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

#[test]
fn the_log_says_why_a_track_is_not_passed_on() {
    for (share, credit) in [(true, None), (true, Some("Ann, CC0".to_string())), (false, None)] {
        let mut cfg = config(Mode::Rounds);
        cfg.settings.share_tracks = share;
        let mut track = Track::from_bytes(&challenge("One"), std::path::Path::new("one")).unwrap();
        (track.course.own_blocks, track.credit) = (true, credit.clone());
        let mut n = Net::with(cfg, vec![track], BAD, None);
        let ada = n.join("Ada", None, 6000);
        n.run(30);
        assert_eq!(n.players[ada].offer.as_ref().unwrap().size.is_some(), share && credit.is_some());
        let said = n.log.iter().any(|e| log_line(e).is_some_and(|l| l == "not passed on: a model names no author"));
        assert_eq!(said, share && credit.is_none());
    }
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
    fn scan(&self) -> Option<Scan> {
        let found = ["Two", "One"].map(|u| Track::from_bytes(&challenge(u), std::path::Path::new("")).unwrap());
        Some(Box::new(move || Ok((found.into(), vec!["bad.Challenge.Gbx: no track".into()]))))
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

    assert_eq!(n.ask(Request::ReadTracks), Reply::Done);
    for _ in 0..10 {
        n.run(1);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let Reply::Tracks { tracks } = n.ask(Request::Tracks) else { panic!() };
    assert_eq!(tracks.iter().map(|t| t.uid.as_str()).collect::<Vec<_>>(), ["One", "Two"], "known tracks keep their place");
    let notes = |n: &Net, w: &str| n.log.iter().any(|e| matches!(e, ServerEvent::Note(t) if t.contains(w)));
    assert!(notes(&n, "1 new, 0 gone") && notes(&n, "left out: bad"));
}

/// Version 0.4 reads the list of the tracks only without names of modes that came later.
#[test]
fn a_track_with_a_later_mode_leaves_the_list_readable() {
    let mut pitch = track("P");
    pitch.course = Course::parse("opentmf-mode 2\nneeds items\nneeds football").unwrap();
    let mut n = Net::with(config(Mode::TimeAttack), vec![track("A"), pitch], GOOD, None);
    let r = n.ask(Request::Tracks);
    let json = serde_json::to_value(&r).unwrap();
    let row = json.pointer("/tracks/1").unwrap_or_else(|| panic!("{json}"));
    let known = ["items", "collision", "portal", "coop"];
    assert!(row["needs"].as_object().unwrap().keys().all(|k| known.contains(&k.as_str())), "{row}");
    let Reply::Tracks { tracks } = r else { panic!() };
    assert_eq!(tracks[1].needed(), Modes { items: true, football: true, ..Modes::default() });
}

#[test]
fn a_race_starts_again_on_the_same_track() {
    let mut cfg = config(Mode::Cup);
    cfg.settings.choice = Choice::Host;
    let mut n = Net::new(cfg, GOOD, None);
    n.join("Ada", None, 60_000);
    n.join("Bob", None, 60_000);
    n.run(5);
    assert!(matches!(n.ask(Request::Restart), Reply::Error { .. }), "there is no race in the lobby");
    assert_eq!(n.ask(Request::Start), Reply::Done);
    n.until(30, "race", |n| n.players.iter().all(|p| p.phase == Some(Phase::Race)));
    let status = |n: &mut Net| if let Reply::Status(s) = n.ask(Request::Status) { s } else { panic!() };
    n.run(3);
    let before = status(&mut n);
    assert!(before.race_ms.is_some_and(|t| t > 1000) && before.race == 1);
    assert_eq!(n.ask(Request::Restart), Reply::Done);
    n.until(5, "loading", |n| n.players.iter().all(|p| p.phase == Some(Phase::Loading)));
    n.until(30, "countdown", |n| n.players.iter().all(|p| p.phase == Some(Phase::Countdown)));
    assert!(status(&mut n).left_ms.is_some_and(|t| t > 0 && t < 10_000));
    n.until(30, "race", |n| n.players.iter().all(|p| p.phase == Some(Phase::Race)));
    let after = status(&mut n);
    assert_eq!((after.track, after.race), (before.track, 1));
}

#[test]
fn a_new_key_takes_over_from_a_lost_one() {
    let mut n = Net::new(config(Mode::TimeAttack), GOOD, None);
    n.join("Ada", None, 6000);
    n.join("Ada", None, 6000);
    n.run(3);
    let people = |n: &mut Net| if let Reply::People { people } = n.ask(Request::People) { people } else { panic!() };
    let Reply::Status(s) = n.ask(Request::Status) else { panic!() };
    let key = |own: bool| s.players.iter().find(|p| (p.name == "Ada") == own).unwrap().id.clone();
    let (old, new) = (key(true), key(false));
    let stranger = Identity::new().id().text();
    assert!(matches!(n.ask(Request::Transfer { from: old.clone(), to: stranger }), Reply::Error { .. }));
    assert_eq!(n.ask(Request::Transfer { from: old.clone(), to: new.clone() }), Reply::Done);
    let all = people(&mut n);
    assert!(all.iter().any(|p| p.id == new && p.name == "Ada") && all.iter().all(|p| p.id != old));
    n.run(1);
    assert!(n.log.iter().any(|e| matches!(e, ServerEvent::Note(t) if t.starts_with("Ada: everything"))));
    assert!(matches!(n.ask(Request::Transfer { from: old, to: new }), Reply::Error { .. }));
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
    // Nor with a new key from the same place, unlike somebody who was here before.
    let (seat, elsewhere) = (n.players[twice].addr.ip(), n.players[thief].addr.ip());
    let from = |n: &mut Net, ip, me: Identity| {
        let p = n.join_as("New", None, 6000, me);
        n.players[p].addr.set_ip(ip);
        n.players[p].addr.set_port(5000);
        n.run(3);
        n.players[p].closed
    };
    assert_eq!(from(&mut n, seat, Identity::new()), Some(Reason::Banned));
    let known = Identity::new();
    assert_eq!(from(&mut n, elsewhere, Identity::from_secret(known.secret().to_owned().into())), None);
    assert_eq!(from(&mut n, seat, known), None);
    assert_eq!(n.ask(Request::Unban { id: key.id().text() }), Reply::Done);
    assert_eq!(from(&mut n, seat, Identity::new()), None);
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
        let own = |r: &&Reply| matches!(r, Reply::Done | Reply::Error { .. } | Reply::Listening { .. } | Reply::Sits { .. });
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
    assert_eq!(n.players[0].switches, Switches { chat: true, ballots: true, panels: false });
    let Reply::Settings { settings } = n.ask(Request::Settings) else { panic!() };
    assert_eq!(n.ask(Request::ChangeSettings { settings: Settings { chat: false, ballots: false, ..settings } }), Reply::Done);
    n.run(1);
    assert!(n.players.iter().all(|p| p.replies.contains(&Reply::Listening { chat: false, ballots: false, panels: false })), "told at once");
    assert_eq!(why(&n.chat(0, "Hallo")), Some(Refusal::Value));
    assert_eq!(why(&n.say(0, Request::Call { what: Motion::Next })), Some(Refusal::Value));
    // As with a server from before there was a chat.
    let late = n.join("Cleo", None, 60_000);
    n.run(3);
    assert!(!n.players[late].switches.any());
}

/// Both share a list of eight, no longer one for older programs.
#[test]
fn the_switches_are_told_with_every_mode_allowed() {
    let n = talking(|s| (s.modes, s.panels) = (Modes::ALL, Panels { live: true, ..Default::default() }), &["Ada"]);
    assert_eq!(n.players[0].switches, Switches { chat: true, ballots: true, panels: true });
}

/// Version 0.4.1 ends the connection at a reply it does not know, and refuses settings with a new field.
#[test]
fn an_older_program_gets_nothing_new() {
    // Even with panels on: only their tag is told, in a list the old program looks through for what it knows.
    let all = Panels { live: true, track: true, vote: true, own: true, records: true, ..Default::default() };
    let mut n = talking(|s| s.panels = all.clone(), &["Ada", "Bob"]);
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
    assert!(n.players[old].panel_news == 0 && n.players[old].closed.is_none());
    let Reply::Settings { settings } = n.ask(Request::Settings) else { panic!() };
    let v = serde_json::to_value(Settings { panels: Panels::default(), ..settings }).unwrap();
    assert!(v.get("chat").is_none() && v.get("ballots").is_none() && v.get("panels").is_none());
}

fn own_panel(id: &str, text: &str) -> Panel {
    let json = format!(r#"[{{"id":"{id}","at":"left","size":[0.1,0.1],"items":[{{"kind":"text","area":[0,0,1,0.5],"text":"{text}"}},{{"kind":"button","area":[0,0.5,1,0.5],"text":"Go","action":7}}]}}]"#);
    panel::parse(json.as_bytes()).unwrap().remove(0)
}

impl Net {
    fn shown(&self, i: usize) -> Vec<&str> {
        self.players[i].panels.iter().map(|p| p.id.as_str()).collect()
    }

    /// The rows of a table of the server's.
    fn table(&self, i: usize, id: &str) -> Option<(&Vec<Vec<String>>, &Vec<u8>)> {
        let p = self.players[i].panels.iter().find(|p| p.id == id)?;
        p.items.iter().find_map(|i| if let Item::Table { rows, players, .. } = i { Some((rows, players)) } else { None })
    }

    fn put(&mut self, from: &str, panels: Vec<Panel>) -> Reply {
        self.ask(Request::SetPanels { from: from.into(), panels, seconds: None })
    }
}

#[test]
fn panels_go_to_who_asks_and_only_what_is_new() {
    let on = Panels { live: true, track: true, vote: true, own: true, ..Default::default() };
    let mut n = talking(|s| s.panels = on.clone(), &["Ada", "Bob"]);
    assert!(n.players[0].switches.panels);
    assert_eq!(n.put("file", vec![own_panel("a", "one"), own_panel("b", "two")]), Reply::Done);
    n.run(2);
    assert_eq!((n.players[0].panel_news, n.players[1].panel_news), (0, 0), "nobody has asked");
    assert_eq!(n.say(0, Request::Watch), Reply::Done);
    n.run(2);
    assert_eq!(n.shown(0), ["server:track", "server:vote", "file:a", "file:b"]);
    let (rows, _) = n.table(0, "server:track").unwrap();
    assert_eq!(rows[0], [panel::TRACK, "A"]);
    assert_eq!((rows[1].as_slice(), rows[2][0].as_str()), (&[panel::AUTHOR.to_string(), "0:06.00".into()][..], panel::NEXT));
    assert_eq!((n.players[0].panel_news, n.players[1].panel_news), (1, 0));
    // As long as nothing changes nothing is sent.
    n.run(5);
    assert_eq!(n.players[0].panel_news, 1);
    let sent = n.players[0].panels.clone();
    n.put("file", vec![own_panel("a", "one"), own_panel("b", "three")]);
    n.run(2);
    assert_eq!(n.players[0].panel_news, 2);
    let changed: Vec<&Panel> = n.players[0].panels.iter().filter(|p| !sent.contains(p)).collect();
    assert!(matches!(changed[..], [p] if p.id == "file:b"));
    n.put("file", Vec::new());
    n.run(2);
    assert_eq!(n.shown(0), ["server:track", "server:vote"]);
    // Off again: they go, and it stays quiet.
    let Reply::Settings { settings } = n.ask(Request::Settings) else { panic!() };
    n.ask(Request::ChangeSettings { settings: Settings { panels: Panels::default(), ..settings } });
    n.run(2);
    let news = n.players[0].panel_news;
    assert!(n.shown(0).is_empty());
    n.run(5);
    assert_eq!(n.players[0].panel_news, news);
    assert!(n.players[0].replies.contains(&Reply::Listening { chat: true, ballots: true, panels: false }));
}

/// Everything again for who asks again, but not as often as they like: the line is everybody's.
#[test]
fn asking_again_and_again_brings_no_flood() {
    let mut n = talking(|s| s.panels.own = true, &["Ada"]);
    let long = |i: usize| Panel { size: [0.02, 0.02], items: vec![own_panel("a", &"x".repeat(panel::MAX_TEXT)).items.remove(0); 20], ..own_panel(&format!("p{i}"), "x") };
    assert_eq!(n.put("file", (0..8).map(long).collect()), Reply::Done);
    let whole = |n: &Net| n.players[0].panel_news;
    n.say(0, Request::Watch);
    n.run(3);
    let before = whole(&n);
    for _ in 0..20 {
        assert!(n.players[0].client.request(&Request::Watch));
        n.run(1);
    }
    let news = whole(&n) - before;
    assert!((2..=11).contains(&news), "{news} times 20 kB in 20 s");
}

/// Without panels the server sends the same as before there were any.
#[test]
fn while_all_is_off_nothing_is_said_about_panels() {
    let mut n = talking(|_| (), &["Ada"]);
    assert!(!n.players[0].switches.panels);
    assert_eq!(Reply::Listening { chat: true, ballots: true, panels: false }.to_json(), br#"{"is":"listening","chat":true,"ballots":true}"#);
    n.put("file", vec![own_panel("a", "one")]);
    n.run(3);
    assert_eq!(n.players[0].panel_news, 0);
}

#[test]
fn a_click_reaches_the_program_that_set_the_panel() {
    let mut n = talking(|s| s.panels.own = true, &["Ada", "Bob"]);
    n.put("helper", vec![own_panel("a", "one")]);
    let press = |action| Request::Press { panel: "helper:a".into(), action };
    assert_eq!(why(&n.say(0, press(7))), Some(Refusal::Unknown), "she does not see it");
    n.say(0, Request::Watch);
    n.run(2);
    assert_eq!(n.say(0, press(7)), Reply::Done);
    assert_eq!(why(&n.say(0, press(8))), Some(Refusal::Unknown), "no such button");
    assert_eq!(why(&n.say(0, Request::Press { panel: "server:vote".into(), action: 1 })), Some(Refusal::Unknown), "not shown");
    let Reply::Clicks { clicks } = n.ask(Request::TakeClicks { from: "helper".into() }) else { panic!() };
    assert_eq!(clicks.iter().map(|c| (c.panel.as_str(), c.action, c.name.as_str())).collect::<Vec<_>>(), [("a", 7, "Ada")]);
    assert_eq!(n.ask(Request::TakeClicks { from: "helper".into() }), Reply::Clicks { clicks: Vec::new() }, "each one once");
    assert_eq!(why(&n.ask(Request::TakeClicks { from: "file".into() })), Some(Refusal::Unknown));
    // Players neither set panels nor read clicks.
    assert_eq!(why(&n.say(1, Request::SetPanels { from: "helper".into(), panels: Vec::new(), seconds: None })), Some(Refusal::Role));
    assert_eq!(why(&n.say(1, Request::TakeClicks { from: "helper".into() })), Some(Refusal::Role));
}

#[test]
fn clicks_are_braked_for_each_player() {
    let mut n = talking(|s| s.panels.own = true, &["Ada", "Bob"]);
    n.put("helper", vec![own_panel("a", "one")]);
    n.say(0, Request::Watch);
    n.say(1, Request::Watch);
    n.run(5);
    let press = || Request::Press { panel: "helper:a".into(), action: 7 };
    let before = n.players[0].replies.len();
    (0..12).for_each(|_| assert!(n.players[0].client.request(&press())));
    n.run(1);
    let refused = n.players[0].replies[before..].iter().filter(|r| why(r) == Some(Refusal::Limit)).count();
    assert!(refused >= 4, "{refused}");
    assert_eq!(n.say(1, press()), Reply::Done, "Bob has done nothing");
    let Reply::Clicks { clicks } = n.ask(Request::TakeClicks { from: "helper".into() }) else { panic!() };
    assert!(clicks.iter().filter(|c| c.name == "Ada").count() <= 8);
}

#[test]
fn the_button_for_the_next_track_calls_a_vote() {
    let mut n = talking(|s| s.panels.vote = true, &["Ada", "Bob"]);
    n.say(0, Request::Watch);
    n.run(2);
    assert_eq!(n.shown(0), ["server:vote"]);
    let press = || Request::Press { panel: "server:vote".into(), action: 1 };
    assert_eq!(n.say(0, press()), Reply::Done);
    n.run(2);
    assert_eq!(n.ballot(1).map(|b| b.what), Some(Motion::Next));
    assert!(n.shown(0).is_empty(), "one vote at a time");
    let before = n.tracks();
    n.say(1, Request::Ballot { yes: true });
    n.run(2);
    assert_eq!(n.tracks(), before + 1);
    let Reply::Settings { settings } = n.ask(Request::Settings) else { panic!() };
    n.ask(Request::ChangeSettings { settings: Settings { ballots: false, ..settings } });
    n.run(70);
    assert!(n.shown(0).is_empty(), "votes are off");
}

#[test]
fn what_an_owner_sets_is_checked() {
    let mut n = talking(|s| s.panels.own = true, &["Ada"]);
    let a = || own_panel("a", "one");
    for (from, panels) in [
        ("server", vec![a()]),
        ("My Tool", vec![a()]),
        ("x", vec![Panel { size: [1.0, 1.0], ..a() }]),
        ("x", vec![a(), a()]),
        ("x", (0..panel::MAX_PANELS + 1).map(|i| Panel { size: [0.02, 0.02], ..own_panel(&format!("p{i}"), "x") }).collect()),
    ] {
        assert_eq!(why(&n.put(from, panels)), Some(Refusal::Value), "{from}");
    }
    for i in 0..4 {
        assert_eq!(n.put(&format!("s{i}"), (0..4).map(|k| Panel { size: [0.2, 0.15], ..own_panel(&format!("p{k}"), "x") }).collect()), Reply::Done);
    }
    assert_eq!(why(&n.put("s4", vec![a()])), Some(Refusal::Value), "too many sources");
    // Each alone is small enough, but there is only one screen.
    n.say(0, Request::Watch);
    n.run(2);
    let p = &n.players[0].panels;
    assert!(!p.is_empty() && p.iter().map(|p| p.size[0] * p.size[1]).sum::<f32>() <= panel::MAX_AREA);
}

#[test]
fn panels_go_when_their_program_is_gone() {
    let mut n = talking(|s| s.panels.own = true, &["Ada"]);
    n.say(0, Request::Watch);
    let set = |n: &mut Net| n.ask(Request::SetPanels { from: "helper".into(), panels: vec![own_panel("a", "one")], seconds: Some(10) });
    set(&mut n);
    n.run(6);
    set(&mut n);
    n.run(6);
    assert_eq!(n.shown(0), ["helper:a"], "renewed in time");
    n.run(6);
    assert!(n.shown(0).is_empty());
}

/// The welcome is for who has just come, and only for a while.
#[test]
fn a_welcome_passes() {
    let mut n = talking(|s| (s.panels.welcome, s.panels.welcome_text) = (true, "Hi\nHave fun".into()), &["Ada", "Bob"]);
    n.say(0, Request::Watch);
    n.run(10);
    n.say(1, Request::Watch);
    n.run(10);
    assert_eq!((n.shown(0), n.shown(1)), (vec!["server:welcome"], vec!["server:welcome"]));
    assert_eq!(n.table(0, "server:welcome").unwrap().0.len(), 2);
    n.run(15);
    assert_eq!((n.shown(0).len(), n.shown(1).len()), (0, 1));
}

#[test]
fn the_ranking_and_the_records_show_checked_times() {
    let check = FakeCheck { done: VecDeque::new(), asked: Arc::default() };
    let mut cfg = config(Mode::TimeAttack);
    cfg.settings.panels = Panels { live: true, records: true, ..Default::default() };
    let mut n = Net::new(cfg, GOOD, Some(Box::new(check)));
    n.join("Ada", None, 7000);
    n.join("Bob", None, 6500);
    let cheat = n.join("Mallory", None, 5000);
    n.players[cheat].cheat = true;
    n.until(60, "race", |n| n.players.iter().all(|p| p.phase == Some(Phase::Race)));
    n.say(0, Request::Watch);
    n.run(15);
    let (rows, players) = n.table(0, "server:live").unwrap();
    assert_eq!(rows.iter().map(|r| r.join(" ")).collect::<Vec<_>>(), ["1. Bob 0:06.50", "2. Ada +0:00.50"]);
    assert_eq!(players, &[n.players[1].me.unwrap(), n.players[0].me.unwrap()]);
    let (rows, _) = n.table(0, "server:records").unwrap();
    assert_eq!(rows.iter().map(|r| r.join(" ")).collect::<Vec<_>>(), ["1. Bob 0:06.50", "2. Ada 0:07.00"], "nothing of Mallory's");
}

#[test]
fn a_time_on_own_blocks_is_no_record() {
    let check = FakeCheck { done: VecDeque::new(), asked: Arc::default() };
    let mut cfg = config(Mode::TimeAttack);
    cfg.settings.panels = Panels { live: true, records: true, ..Default::default() };
    let mut own = track("A");
    own.course.own_blocks = true;
    let mut n = Net::with(cfg, vec![own], GOOD, Some(Box::new(check)));
    n.join("Ada", None, 7000);
    n.until(60, "race", |n| n.players[0].phase == Some(Phase::Race));
    n.say(0, Request::Watch);
    n.run(15);
    assert_eq!(n.table(0, "server:live").unwrap().0.len(), 1);
    assert!(n.table(0, "server:records").is_none_or(|(rows, _)| rows.is_empty()));
}

/// A server that cannot drive a time again keeps none.
#[test]
fn an_unchecked_time_is_no_record() {
    let mut cfg = config(Mode::TimeAttack);
    let a = track("A").id();
    cfg.settings.panels = Panels { records: true, ..Default::default() };
    cfg.records = serde_json::from_str::<Records>(&format!(r#"{{"{a}":[{{"id":"k","name":"Eve","time_ms":6100}}]}}"#)).unwrap();
    let mut n = Net::new(cfg, GOOD, None);
    n.join("Ada", None, 6000);
    n.until(60, "race", |n| n.players[0].phase == Some(Phase::Race));
    n.say(0, Request::Watch);
    n.run(12);
    assert!(n.players[0].scores.values().any(|s| s.best_ms == Some(6000)));
    let (rows, players) = n.table(0, "server:records").unwrap();
    assert_eq!((rows.len(), rows[0].join(" ").as_str(), players[0]), (1, "1. Eve 0:06.10", panel::NOBODY));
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
    assert_eq!(n.say(1, next()), Reply::error(Refusal::Limit, JUST_ENDED), "a pause for everybody");
    n.run(61);
    assert_eq!(n.say(1, next()), Reply::Done);
    n.say(2, Request::Ballot { yes: true });
    n.run(5);
    assert_eq!(n.tracks(), before, "Ada may still vote");
    n.run(27);
    assert_eq!((n.tracks(), n.ballot(0)), (before + 1, None), "the time is over");
}

#[test]
fn nobody_decides_alone_for_the_others() {
    for others in [1, 3] {
        let names = ["Ada", "Bob", "Cleo", "Dan"];
        let mut n = talking(|_| (), &names[..1]);
        // Programs that know no votes.
        (0..others).for_each(|k| drop(n.join(names[k + 1], None, 60_000)));
        n.run(3);
        let before = n.tracks();
        assert_eq!(n.say(0, Request::Call { what: Motion::Next }), Reply::Done);
        n.run(35);
        assert_eq!((n.tracks(), n.ballot(0)), (before, None), "{others} others");
    }
    let mut n = talking(|_| (), &["Ada", "Bob"]);
    for k in 0..5 {
        n.join(&format!("Old {k}"), None, 60_000);
    }
    n.run(3);
    let before = n.tracks();
    n.say(0, Request::Call { what: Motion::Next });
    n.say(1, Request::Ballot { yes: true });
    n.run(3);
    assert_eq!(n.tracks(), before, "two of seven are too few");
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

fn own_pitch(uid: &str) -> Track {
    let course = Course::parse("opentmf-mode 1\nneeds football\npitch 0 0 0 0 176 256 bowl 8").unwrap();
    Track { course, ..track(uid) }
}

/// Car football with so many players, in the first match.
fn football(players: usize, line: Line) -> Net {
    football_on(["A", "B"].map(own_pitch).to_vec(), 0, players, line)
}

/// `arena`: the setting for the pitches that come with the game.
fn football_on(tracks: Vec<Track>, arena: u8, players: usize, line: Line) -> Net {
    let mut cfg = config(Mode::TimeAttack);
    cfg.settings.game = game(Mode::TimeAttack, Modes { football: true, ..Default::default() });
    cfg.settings.game.options.football.arena = arena;
    let mut n = Net::with(cfg, tracks, line, None);
    for i in 0..players {
        n.join(&format!("Player {i}"), None, 6000);
    }
    n.kicked_off();
    n
}

impl Net {
    /// Until the next match is on and everybody has heard who is in it.
    fn kicked_off(&mut self) {
        self.until(60, "a match", |n| n.players.iter().filter(|p| p.closed.is_none()).all(|p| p.phase == Some(Phase::Race)));
        self.run(3);
    }

    /// The host ends the match, and the next one begins.
    fn next_match(&mut self) {
        assert_eq!(self.ask(Request::End), Reply::Done);
        self.until(60, "the end", |n| n.players.iter().filter(|p| p.closed.is_none()).all(|p| p.phase != Some(Phase::Race)));
        self.kicked_off();
    }

    /// Of every player, as all of them see it.
    fn teams(&self) -> Vec<Option<u8>> {
        let there: Vec<&Player> = self.players.iter().filter(|p| p.closed.is_none() && !p.lacks).collect();
        let of = |p: &Player| self.players.iter().map(|q| p.seen.cars.get(usize::from(q.me.unwrap())).and_then(|c| c.team)).collect::<Vec<_>>();
        let first = of(there[0]);
        assert!(there.iter().all(|p| of(p) == first), "everybody is told the same");
        first
    }

    /// The track everybody is on.
    fn title(&self) -> String {
        let all: Vec<&str> = self.players.iter().filter(|p| p.closed.is_none()).map(|p| p.offer.as_ref().unwrap().title.as_str()).collect();
        assert!(all.iter().all(|t| *t == all[0]), "{all:?}");
        all[0].into()
    }

    fn sizes(&self) -> [usize; 2] {
        let t = self.teams();
        [0, 1].map(|k| t.iter().filter(|t| **t == Some(k)).count())
    }
}

#[test]
fn a_server_draws_equal_teams_from_any_number_of_players() {
    for (players, each) in [(1, [1, 0]), (2, [1, 1]), (3, [1, 1]), (4, [2, 2]), (5, [2, 2]), (10, [5, 5]), (11, [5, 5])] {
        let n = football(players, GOOD);
        assert_eq!(n.sizes(), each, "{players} players");
        for (p, team) in n.players.iter().zip(n.teams()) {
            // Only who is in it gets a start signal, and only their cars are on the pitch.
            assert_eq!(!p.places.is_empty(), team.is_some());
            assert!(p.states > 0 || each[1] == 0, "who waits sees the others");
        }
    }
}

#[test]
fn who_comes_during_a_match_waits_for_the_next_one_over_a_bad_line_too() {
    for line in [GOOD, BAD] {
        let mut n = football(2, line);
        n.join("Late", None, 6000);
        n.join("Later", None, 6000);
        n.run(20);
        assert_eq!(n.teams()[2..], [None, None]);
        assert!(n.players[2].places.is_empty() && n.players[2].phase == Some(Phase::Race));
        assert!(n.players[2].seen.ball.is_some(), "sees the match");
        n.next_match();
        assert_eq!(n.sizes(), [2, 2]);
    }
}

#[test]
fn of_three_players_everybody_gets_a_turn() {
    let mut n = football(3, GOOD);
    let mut out = [0; 3];
    for _ in 0..6 {
        let t = n.teams();
        let waits = t.iter().position(Option::is_none).unwrap();
        out[waits] += 1;
        n.next_match();
        assert!(n.teams()[waits].is_some(), "first in the queue");
    }
    assert_eq!(out, [2, 2, 2]);
}

#[test]
fn whoever_only_wants_to_watch_is_not_drawn() {
    let mut n = football(4, GOOD);
    (0..4).for_each(|i| drop(n.say(i, Request::Listen)));
    assert_eq!(n.chat(1, "/afk"), Reply::Sits { on: true, idle: false });
    n.run(1);
    assert_eq!((n.teams()[1], n.sizes().iter().sum::<usize>()), (None, 3), "out at once, the others play on");
    assert!(n.players[0].seen.cars[usize::from(n.players[1].me.unwrap())].sits);
    assert!((0..4).all(|i| n.heard(i).is_empty()), "no line for the others");
    n.run(10);
    assert_eq!(n.players[0].phase, Some(Phase::Race));
    n.next_match();
    assert_eq!((n.teams()[1], n.sizes()), (None, [1, 1]));
    // The button says what it wants; the line goes in turn.
    assert_eq!(n.say(1, Request::Sit { on: true }), Reply::Sits { on: true, idle: false });
    assert_eq!(n.chat(1, " /AFK "), Reply::Sits { on: false, idle: false });
    n.run(1);
    assert_eq!(n.teams()[1], None, "from the next match on");
    n.next_match();
    assert_eq!((n.sizes(), n.teams()[1].is_some()), ([2, 2], true));
    // Elsewhere it is a line like any other, and nobody is drawn.
    let mut n = talking(|_| (), &["Ada", "Bob"]);
    assert_eq!(n.chat(0, "/afk"), Reply::Done);
    n.run(1);
    assert_eq!(n.heard(1), ["/afk"]);
    assert_eq!(why(&n.say(0, Request::Sit { on: true })), Some(Refusal::Value));
}

#[test]
fn a_match_goes_on_when_somebody_leaves_and_ends_without_a_team() {
    let mut n = football(4, GOOD);
    let t = n.teams();
    let mates: Vec<usize> = (0..4).filter(|i| t[*i] == t[0]).collect();
    let leave = |n: &mut Net, i: usize| {
        let id = n.players[i].me.unwrap();
        assert_eq!(n.ask(Request::Kick { player: id }), Reply::Done);
    };
    leave(&mut n, mates[0]);
    n.run(15);
    assert!(n.players.iter().filter(|p| p.closed.is_none()).all(|p| p.phase == Some(Phase::Race)));
    leave(&mut n, mates[1]);
    let there = |n: &Net, phase| n.players.iter().filter(|p| p.closed.is_none()).all(|p| p.phase == Some(phase));
    n.until(30, "the end of a match without a team", |n| there(n, Phase::MatchOver));
    n.kicked_off();
    assert_eq!(n.sizes(), [1, 1], "those who are left play each other");
}

#[test]
fn a_short_interruption_keeps_the_place_in_the_team() {
    let mut n = football(5, GOOD);
    let before = n.teams();
    let gone = before.iter().position(Option::is_some).unwrap();
    n.players[gone].unplugged = true;
    n.run(12);
    n.players[gone].unplugged = false;
    n.run(8);
    assert_eq!(n.teams(), before);
}

#[test]
fn somebody_alone_practises_until_the_second_one_comes() {
    let mut n = football(1, GOOD);
    n.run(60);
    assert_eq!((n.players[0].phase, n.sizes()), (Some(Phase::Race), [1, 0]), "the time of the track does not end it");
    n.join("Second", None, 6000);
    n.until(10, "a new start", |n| n.players[0].places.len() == 2 && n.players[1].places.len() == 1);
    n.kicked_off();
    assert_eq!(n.sizes(), [1, 1]);
}

/// Another program than this one has another version of the mode and reports that it cannot play.
#[test]
fn a_program_that_does_not_know_the_match_is_not_drawn() {
    let mut n = football(2, GOOD);
    let old = n.join("Old", None, 6000);
    n.players[old].lacks = true;
    n.run(5);
    n.next_match();
    assert_eq!((n.sizes(), n.teams()[old]), ([1, 1], None));
    assert_eq!((n.players[old].closed, n.players[old].places.len()), (None, 0));
}

fn arena(size: Size) -> Track {
    (*tmf_mp::arena::track(size, &[]).unwrap()).clone()
}

const SMALL: &str = "OpenTMF Arena 3v3";
const LARGE: &str = "OpenTMF Arena 5v5";

/// The server has only one of the two, whichever: the other one comes from the program.
#[test]
fn the_arena_grows_and_shrinks_with_the_players_between_two_matches() {
    for has in Size::ALL {
        let mut n = football_on(vec![arena(has)], 0, 6, GOOD);
        assert_eq!((n.title().as_str(), n.sizes()), (SMALL, [3, 3]));
        for (players, title, sizes) in [(7, SMALL, [3, 3]), (8, LARGE, [4, 4]), (10, LARGE, [5, 5])] {
            let (before, playing) = (n.title(), n.sizes());
            while n.players.len() < players {
                n.join(&format!("Late {}", n.players.len()), None, 6000);
            }
            n.run(20);
            assert_eq!((n.title(), n.sizes()), (before, playing), "never during a match");
            n.next_match();
            assert_eq!((n.title().as_str(), n.sizes()), (title, sizes), "{players}");
        }
        for i in 7..10 {
            let player = n.players[i].me.unwrap();
            assert_eq!(n.ask(Request::Kick { player }), Reply::Done);
        }
        n.run(20);
        assert_eq!(n.title(), LARGE, "seven are left, and the match goes on");
        n.next_match();
        assert_eq!((n.title().as_str(), n.sizes()), (SMALL, [3, 3]));
    }
}

/// Nobody was there when the track was chosen.
#[test]
fn eight_who_come_at_once_start_on_the_large_arena() {
    let mut n = football_on(vec![arena(Size::Small)], 0, 8, GOOD);
    assert_eq!((n.title().as_str(), n.sizes()), (LARGE, [4, 4]));
    let mut n = football_on(vec![arena(Size::Small)], 0, 1, GOOD);
    assert_eq!(n.title(), SMALL);
    (0..9).for_each(|i| drop(n.join(&format!("Next {i}"), None, 6000)));
    // The first two begin; who loads longer watches that match.
    n.run(20);
    assert_eq!(n.title(), SMALL);
    n.next_match();
    assert_eq!((n.title().as_str(), n.sizes()), (LARGE, [5, 5]));
}

#[test]
fn an_arena_that_is_set_stays() {
    for (setting, title) in [(1, SMALL), (2, LARGE)] {
        let mut n = football_on(vec![arena(Size::Small)], setting, 2, GOOD);
        assert_eq!((n.title().as_str(), n.sizes()), (title, [1, 1]));
        (0..8).for_each(|i| drop(n.join(&format!("Late {i}"), None, 6000)));
        n.run(5);
        n.next_match();
        assert_eq!((n.title().as_str(), n.sizes()), (title, [5, 5]), "whoever sets it means it for everybody");
    }
}

#[test]
fn own_football_tracks_keep_their_turn() {
    let mut n = football_on(vec![own_pitch("A"), arena(Size::Small), own_pitch("B")], 0, 8, GOOD);
    let mut seen = vec![n.title()];
    for _ in 0..4 {
        n.next_match();
        seen.push(n.title());
        assert_eq!(n.sizes(), [4, 4]);
    }
    assert_eq!(seen, ["A", LARGE, "B", "A", LARGE]);
}
