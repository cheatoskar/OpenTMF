//! Matches of car football with one player who spoils them. Everything runs in memory.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use tmf_modes::football::Pitch;
use tmf_modes::football::arena::Size;
use tmf_mp::admin::{Request, Settings};
use tmf_mp::client::{Client, ClientConfig, ClientEvent};
use tmf_mp::flow::{Mode, Phase};
use tmf_mp::game::{Choice, Game, Modes};
use tmf_mp::msg::ToServer;
use tmf_mp::secure::Identity;
use tmf_mp::server::{Server, ServerConfig, ServerEvent};
use tmf_mp::state::{CarPose, Stamped};
use tmf_mp::track::Track;

const STEP: u64 = 10_000;
const SECOND: u64 = 1_000_000;
/// A match without a winner.
const LONGEST: u64 = 120;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Honest,
    /// Watches from a second after the start on, and wants to play again a second later.
    Sitter,
    /// Leaves after every start and comes back with another key.
    Runner,
    /// Vanishes without a word after every start and is there again ten seconds later.
    Dropper,
}

struct Player {
    client: Client,
    addr: SocketAddr,
    kind: Kind,
    /// Of the match that is on, in the time of the session.
    go: Option<u64>,
    place: Option<(u8, u8)>,
    run: u16,
    phase: Option<Phase>,
    asks: Vec<(u64, bool)>,
    silent_until: u64,
    /// µs in matches.
    played: u64,
}

fn client(now: u64) -> Client {
    Client::new(ClientConfig { name: "Ada".into(), me: Identity::new(), ..Default::default() }, now)
}

fn server() -> (Server, Pitch) {
    let mut game = Game { session: Mode::TimeAttack, modes: Modes { football: true, ..Default::default() }, ..Default::default() };
    game.options.football.minutes = 1;
    let mut settings = Settings { max_players: 16, choice: Choice::Rotation, start_after_seconds: 5, longest_race_minutes: (LONGEST / 60) as _, game, ..Default::default() };
    settings.modes.football = true;
    let tracks: Vec<Track> = Size::ALL.iter().map(|s| (*tmf_mp::arena::track(*s, &[]).unwrap()).clone()).collect();
    let pitch = Pitch::of(&tracks[0].course.objects).unwrap();
    (Server::new(ServerConfig { settings, ..Default::default() }, tracks, None).unwrap(), pitch)
}

/// How long every match was, and what part of the time the honest ones played, in seconds.
fn matches(kinds: &[Kind], seconds: u64) -> (Vec<u64>, Vec<u64>) {
    let (mut s, pitch) = server();
    let mut now = 5 * SECOND;
    let mut all: Vec<Player> = kinds
        .iter()
        .enumerate()
        .map(|(i, k)| Player { client: client(now), addr: SocketAddr::from(([81, 2, i as u8, 1], 4000)), kind: *k, go: None, place: None, run: 0, phase: None, asks: Vec::new(), silent_until: 0, played: 0 })
        .collect();
    let by: BTreeMap<SocketAddr, usize> = all.iter().enumerate().map(|(i, p)| (p.addr, i)).collect();
    let (mut lengths, mut began) = (Vec::new(), None);
    let end = now + seconds * SECOND;
    while now < end {
        now += STEP;
        let mut out = Vec::new();
        for p in &mut all {
            let mut leaves = false;
            for e in p.client.take_events() {
                match e {
                    ClientEvent::Track(t) => p.client.send(&ToServer::Ready { round_of: t.round_of, digest: t.digest() }),
                    ClientEvent::Go { go_ms, place, .. } => {
                        p.run += 1;
                        (p.go, p.place) = (Some(go_ms), place);
                        p.client.send(&ToServer::RunStart { run: p.run, start_ms: go_ms });
                        match p.kind {
                            Kind::Honest => {}
                            Kind::Sitter => p.asks = vec![(go_ms + 1000, true), (go_ms + 2000, false)],
                            Kind::Runner => leaves = true,
                            Kind::Dropper => p.silent_until = now + 14 * SECOND,
                        }
                    }
                    ClientEvent::Phase(i) => {
                        p.phase = Some(i.phase);
                        if !matches!(i.phase, Phase::Race | Phase::Countdown) {
                            p.go = None;
                        }
                    }
                    _ => {}
                }
            }
            if let Some(ms) = p.client.clock().session_us(now).map(|u| u / 1000) {
                while p.asks.first().is_some_and(|(at, _)| ms >= *at) {
                    let (_, on) = p.asks.remove(0);
                    let _ = p.client.request(&Request::Sit { on });
                }
                if let Some(go) = p.go.filter(|_| p.phase == Some(Phase::Race)) {
                    p.played += if ms >= go { STEP } else { 0 };
                    if now % 50_000 < STEP {
                        let position = p.place.map_or([0.0; 3], |w| {
                            let (team, n, of) = Pitch::told(w);
                            pitch.place(team, n, of).ground
                        });
                        let pose = CarPose { position, wheel_contact: [true; 4], ..Default::default() };
                        p.client.set_state(Stamped { at_ms: ms, run: p.run as u8, pose, ..Default::default() });
                    }
                }
            }
            if leaves {
                if let Some(b) = p.client.leave() {
                    s.receive(now, p.addr, &b, &mut out);
                }
                (p.client, p.go, p.phase) = (client(now), None, None);
            }
            // The last words after the start signal still go out.
            let gone = |p: &Player| p.silent_until > now && p.silent_until < now + 13 * SECOND;
            if !gone(p) {
                let mut mine = Vec::new();
                p.client.tick(now, &mut mine);
                mine.iter().for_each(|b| s.receive(now, p.addr, b, &mut out));
            }
        }
        s.tick(now, &mut out);
        for e in s.take_events() {
            if let ServerEvent::Phase(i) = e {
                if i.phase == Phase::Race {
                    began.get_or_insert(now);
                } else if let Some(at) = began.take() {
                    lengths.push((now - at) / SECOND);
                }
            }
        }
        for (to, b) in out {
            if let Some(p) = by.get(&to).map(|i| &mut all[*i]).filter(|p| !(p.silent_until > now && p.silent_until < now + 13 * SECOND)) {
                p.client.receive(now, &b);
            }
        }
    }
    let honest = all.iter().filter(|p| p.kind == Kind::Honest).map(|p| p.played / SECOND).collect();
    println!("{kinds:?}: matches of {lengths:?} s, the honest ones played {honest:?} of {seconds} s");
    (lengths, honest)
}

/// Whoever ends every match at once does not keep two others from playing against each other.
fn two_and_a_spoiler(spoiler: Kind) {
    let (lengths, honest) = matches(&[Kind::Honest, Kind::Honest, spoiler], 900);
    let short = |s: &u64| *s < LONGEST / 2;
    assert!(lengths.iter().filter(|s| !short(s)).count() >= 4, "{lengths:?}");
    assert!(lengths.windows(2).all(|w| !w.iter().all(short)), "one after the other: {lengths:?}");
    assert!(honest.iter().all(|s| *s > 500), "{honest:?}");
}

#[test]
fn whoever_watches_for_a_moment_does_not_spoil_every_match() {
    two_and_a_spoiler(Kind::Sitter);
}

#[test]
fn whoever_comes_back_as_somebody_else_does_not_spoil_every_match() {
    two_and_a_spoiler(Kind::Runner);
}

#[test]
fn whoever_loses_the_connection_does_not_spoil_every_match() {
    two_and_a_spoiler(Kind::Dropper);
}

#[test]
fn three_honest_players_take_turns() {
    let (lengths, honest) = matches(&[Kind::Honest; 3], 900);
    assert!(lengths.iter().all(|s| *s >= LONGEST) && honest.iter().all(|s| *s > 450), "{lengths:?} {honest:?}");
}
