//! A server that runs for days, in a simulated time: players come and go all the time, by goodbye or by silence, and what
//! the server keeps must not grow. Ignored because it takes minutes; `TMF_SOAK_HOURS` (default 24) sets how long.
//!
//!   cargo test --release -p tmf-mp --test soak -- --ignored --nocapture --test-threads=1

use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicIsize, Ordering};
use tmf_modes::football::arena::Size;
use tmf_mp::admin::{Reply, Request};
use tmf_mp::client::{Client, ClientConfig, ClientEvent};
use tmf_mp::flow::{Mode, Phase};
use tmf_mp::game::{Choice, Game, Modes};
use tmf_mp::inputs::InputLog;
use tmf_mp::lineup::playing;
use tmf_mp::msg::ToServer;
use tmf_mp::secure::Identity;
use tmf_mp::server::{Server, ServerConfig, ServerEvent};
use tmf_mp::state::{CarPose, Stamped};
use tmf_mp::track::Track;
use tmf_rules::match_rules::TrackInfo;
use tmf_scene::Input;

/// Bytes in use.
struct Counted;

static USED: AtomicIsize = AtomicIsize::new(0);

// SAFETY: everything is passed on to the system's allocator.
unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        USED.fetch_add(l.size() as isize, Ordering::Relaxed);
        unsafe { System.alloc(l) }
    }

    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        USED.fetch_sub(l.size() as isize, Ordering::Relaxed);
        unsafe { System.dealloc(p, l) }
    }
}

#[global_allocator]
static ALLOCATOR: Counted = Counted;

const STEP_US: u64 = 10_000;
const HOUR_US: u64 = 3_600_000_000;

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

struct Visitor {
    client: Client,
    race_ms: u32,
    /// Has left the computer until the server says so.
    asleep: bool,
    /// Watches, as the server says.
    idle: bool,
    /// How long this computer takes for a track, µs.
    loads_us: u64,
    /// The track being loaded and when it is there; since when it is.
    loading: Option<(u16, u64, u64)>,
    loaded_us: Option<u64>,
    /// The start signal has to come before the race does.
    expects_go: bool,
    /// Starts that were due, races only watched because the track came too late, and races missed for no reason.
    due: u32,
    too_slow: u32,
    left_out: u32,
    /// At a start signal: is there for sure, or has the track only since a moment ago or may count as idle.
    counted: Option<(bool, bool)>,
    football: bool,
    run: u16,
    go: Option<u64>,
    finish_at: Option<u64>,
    leaves_us: u64,
    says_goodbye: bool,
}

impl Visitor {
    fn play(&mut self, now_us: u64) {
        for e in self.client.take_events() {
            match e {
                ClientEvent::Track(t) => {
                    self.football = t.modes.iter().any(|m| m.name == "football");
                    (self.loading, self.loaded_us, self.expects_go) = (Some((t.round_of, t.digest(), now_us + self.loads_us)), None, false);
                }
                ClientEvent::Go { go_ms, .. } => (self.go, self.expects_go) = (Some(go_ms), false),
                ClientEvent::Phase(i) if i.phase == Phase::Countdown => {
                    // What was sent within the last second may still be under way.
                    let there = !self.idle && self.loaded_us.is_some_and(|at| at + 1_000_000 < now_us);
                    self.expects_go = there && self.go.is_none();
                    self.due += u32::from(there);
                    let sure = there && !self.asleep;
                    // Not whoever has just come and is only told what is going on.
                    self.counted = self.loaded_us.map(|_| (sure, !sure));
                    self.too_slow += u32::from(self.loading.is_some());
                }
                ClientEvent::Phase(i) if i.phase == Phase::Race => self.left_out += u32::from(std::mem::take(&mut self.expects_go)),
                ClientEvent::Reply(Reply::Sits { idle: true, .. }) => {
                    (self.asleep, self.idle) = (false, true);
                    let _ = self.client.request(&Request::Sit { on: false });
                }
                ClientEvent::Reply(Reply::Sits { on: false, .. }) => self.idle = false,
                _ => {}
            }
        }
        if let Some((round_of, digest, _)) = self.loading.filter(|l| now_us >= l.2) {
            self.client.send(&ToServer::Ready { round_of, digest });
            (self.loading, self.loaded_us) = (None, Some(now_us));
        }
        let Some(now) = self.client.clock().session_us(now_us).map(|us| us / 1000) else { return };
        if let Some(go) = self.go.take() {
            self.run = self.run.wrapping_add(1);
            self.client.send(&ToServer::RunStart { run: self.run, start_ms: go });
            self.finish_at = Some(go + u64::from(self.race_ms)).filter(|_| !self.football);
        }
        if self.finish_at.is_some_and(|t| now >= t && !self.asleep) {
            self.finish_at = None;
            let mut log = InputLog::default();
            (0..900).for_each(|t| log.push(t, Input::Steer(t as f32 / 1e4)));
            self.client.finished(self.run, self.race_ms, log.encode().unwrap());
        }
        if now % 30 < 10 {
            let pose = CarPose { position: [0.0, 0.0, (now % 20_000) as f32 / 30.0], velocity: [0.0, 0.0, 30.0], ..Default::default() };
            self.client.set_state(Stamped { at_ms: now, run: self.run as u8, presses: if self.asleep { 0 } else { (now / 1000) as u8 }, pose, ..Default::default() });
        }
    }
}

#[derive(Default)]
struct Seen {
    due: u32,
    too_slow: u32,
    left_out: u32,
    joined: u32,
    tracks: u32,
    results: u32,
}

/// `most` at once, a new one every 20 to 200 seconds.
fn soak(name: &str, mut cfg: ServerConfig, tracks: Vec<Track>, most: usize) -> Seen {
    let hours: u64 = std::env::var("TMF_SOAK_HOURS").ok().and_then(|h| h.parse().ok()).unwrap_or(24);
    cfg.settings.choice = Choice::Rotation;
    let teams = cfg.settings.game.modes.football;
    let mut started: Option<(u64, usize, usize)> = None;
    // When somebody went without a word; the server takes them for present for 10 s more.
    let mut silent: Vec<u64> = Vec::new();
    let mut last = std::collections::VecDeque::new();
    let mut server = Server::new(cfg, tracks, None).unwrap();
    let (mut rng, mut now, mut next_us) = (Rng(0x9e37_79b9_7f4a_7c15), 5_000_000, 0);
    let mut here: BTreeMap<SocketAddr, Visitor> = BTreeMap::new();
    // Every third one has been here before.
    let mut known: Vec<[u8; 32]> = Vec::new();
    let (mut came, mut seen) = (0u32, Seen::default());
    let mut used = Vec::new();
    for hour in 0..hours {
        let end = now + HOUR_US;
        // Nobody comes any more in the last minutes, so that the server is measured alone.
        let last_call = end - HOUR_US / 6;
        while now < end {
            now += STEP_US;
            let mut out = Vec::new();
            if now >= next_us && now < last_call && here.len() < most {
                next_us = now + 20_000_000 + rng.below(180_000_000);
                came += 1;
                let me = if came % 3 == 0 && !known.is_empty() {
                    Identity::from_secret(known[rng.below(known.len() as u64) as usize].into())
                } else {
                    let secret = std::array::from_fn(|_| rng.below(256) as u8);
                    if known.len() < 50 {
                        known.push(secret);
                    }
                    Identity::from_secret(secret.into())
                };
                let addr = SocketAddr::from(([10, 1 + (came >> 16) as u8, (came >> 8) as u8, came as u8], 4000));
                let client = Client::new(ClientConfig { name: format!("P{came}"), me, ..Default::default() }, now);
                let stays = 30_000_000 + rng.below(1_200_000_000);
                let race_ms = 20_000 + rng.below(60_000) as u32;
                // Most are quick, some need up to a minute.
                let loads_us = if came % 4 == 0 { rng.below(60_000_000) } else { rng.below(8_000_000) };
                here.insert(addr, Visitor { client, race_ms, asleep: came % 5 == 0, idle: false, loads_us, loading: None, loaded_us: None, expects_go: false, due: 0, too_slow: 0, left_out: 0, counted: None, football: false, run: 0, go: None, finish_at: None, leaves_us: (now + stays).min(last_call), says_goodbye: rng.below(2) == 0 });
            }
            let mut gone = Vec::new();
            let mut counted = Vec::new();
            for (addr, v) in &mut here {
                v.play(now);
                counted.extend(v.counted.take());
                let mut mine = Vec::new();
                v.client.tick(now, &mut mine);
                if now >= v.leaves_us || v.client.is_closed() {
                    mine.extend(v.client.leave().filter(|_| v.says_goodbye));
                    gone.push(*addr);
                }
                mine.iter().for_each(|b| server.receive(now, *addr, b, &mut out));
            }
            for v in gone.iter().filter_map(|a| here.remove(a)) {
                silent.extend((!v.says_goodbye).then_some(now));
                (seen.due, seen.too_slow, seen.left_out) = (seen.due + v.due, seen.too_slow + v.too_slow, seen.left_out + v.left_out);
            }
            if !counted.is_empty() {
                let sure = counted.iter().filter(|c| c.0).count();
                // Two teams of the same size, and the rest waits for the next match; in a cup nobody does.
                silent.retain(|at| at + 12_000_000 > now);
                let may = (sure..=sure + counted.iter().filter(|c| c.1).count() + silent.len()).map(|n| if teams { n - playing(n) } else { 0 }).max().unwrap();
                started = Some((now + 100_000, sure, may));
            }
            if let Some((_, sure, may)) = started.take_if(|s| now >= s.0) {
                let left = here.values().filter(|v| v.expects_go).count();
                let who = || here.values().map(|v| format!("{:?}", (v.expects_go, v.asleep, v.idle, v.loaded_us.map(|at| (now - at) / 1000), v.go, v.leaves_us.saturating_sub(now) / 1000))).collect::<Vec<_>>();
                assert!(left <= may, "{name}: {left} of {sure} are left out, not {may}; {:?}, silent {silent:?} at {now}, {last:?}", who());
            }
            server.tick(now, &mut out);
            for (to, bytes) in out {
                if let Some(v) = here.get_mut(&to) {
                    v.client.receive(now, &bytes);
                }
            }
            for e in server.take_events() {
                last.push_back((now, format!("{e:?}")));
                last.drain(..last.len().saturating_sub(12));
                match e {
                    ServerEvent::Joined { .. } => seen.joined += 1,
                    ServerEvent::Track { .. } => seen.tracks += 1,
                    ServerEvent::Result(_) => seen.results += 1,
                    _ => {}
                }
            }
        }
        assert!(here.is_empty());
        used.push(USED.load(Ordering::Relaxed) / 1024);
        if hour % 6 == 0 || hour + 1 == hours {
            println!("{name}: {:3} h, {} joined, {} tracks, {} results, {} KB in use; {} starts due, {} times too slow, {} left out", hour + 1, seen.joined, seen.tracks, seen.results, used.last().unwrap(), seen.due, seen.too_slow, seen.left_out);
        }
    }
    // The log and the table of known people have to fill up first.
    let (early, late) = (used[used.len() / 4], *used.last().unwrap());
    assert!(late - early < 1024, "{name}: from {early} KB to {late} KB");
    seen
}

fn config(game: Game) -> ServerConfig {
    let mut c = ServerConfig::default();
    c.settings.game = game;
    (c.settings.start_after_seconds, c.settings.start_min_players, c.settings.longest_race_minutes) = (15, 2, 8);
    c.settings.idle_minutes = 3;
    c
}

#[test]
#[ignore = "takes minutes"]
fn matches_of_football_for_days() {
    let mut cfg = config(Game { session: Mode::TimeAttack, modes: Modes { football: true, ..Default::default() }, ..Default::default() });
    cfg.settings.modes.football = true;
    (cfg.settings.max_players, cfg.settings.start_min_players, cfg.settings.longest_race_minutes) = (16, 0, 6);
    cfg.settings.idle_minutes = 3;
    let arenas = Size::ALL.map(|s| (*tmf_mp::arena::track(s, &[]).unwrap()).clone()).to_vec();
    let seen = soak("football", cfg, arenas, 14);
    assert!(seen.joined > 100 && seen.tracks > 50);
}

#[test]
#[ignore = "takes minutes"]
fn cups_for_days() {
    let track = |i: u8| Track {
        uid: format!("T{i}"),
        sha256: [i; 32],
        title: format!("T{i}"),
        info: TrackInfo { is_lap_race: i % 5 == 0, nb_laps: 3 * u32::from(i % 5 == 0), author_time_ms: 40_000 },
        path: format!("T{i}").into(),
        ..Track::none()
    };
    let mut cfg = config(Game { session: Mode::Cup, modes: Modes { items: true, ..Default::default() }, races: 4, ..Default::default() });
    cfg.settings.max_players = 12;
    let seen = soak("cups", cfg, (1..=15).map(track).collect(), 10);
    assert!(seen.joined > 100 && seen.results > 100 && seen.tracks > 100);
    // Never more are here than may drive, so whoever has the track drives, after every change of it.
    assert!(seen.due > 1000 && seen.left_out == 0, "{} starts due, {} left out", seen.due, seen.left_out);
}
