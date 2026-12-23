//! The real sockets and threads, on the loopback interface only.

use std::net::UdpSocket;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};
use tmf_mp::client::{ClientConfig, ClientEvent};
use tmf_mp::admin::{Admin, Reply, Request, Role, Settings};
use tmf_mp::flow::Phase;
use tmf_mp::game::Choice;
use tmf_mp::lan::Search;
use tmf_mp::msg::{Reason, ToServer};
use tmf_mp::secure::Identity;
use tmf_mp::server::{Server, ServerConfig, ServerEvent};
use tmf_mp::state::{CarPose, Stamped};
use tmf_mp::track::Track;
use tmf_mp::udp::{ClientHandle, ServerHandle};
use tmf_rules::match_rules::TrackInfo;

fn wait(c: &ClientHandle, what: &str, mut f: impl FnMut(ClientEvent) -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        match c.poll() {
            Some(e) => {
                if f(e) {
                    return;
                }
            }
            None => std::thread::sleep(Duration::from_millis(2)),
        }
    }
    panic!("{what} never came");
}

#[test]
fn two_players_over_loopback() {
    let info = TrackInfo { is_lap_race: false, nb_laps: 0, author_time_ms: 6000 };
    let track = Track { uid: "A".into(), sha256: [0; 32], title: "A".into(), info, path: "A".into(), ..Track::none() };
    let settings = Settings { choice: Choice::Rotation, ..Default::default() };
    let mut cfg = ServerConfig { settings, ..Default::default() };
    cfg.flow.lead_ms = 500;
    let (tx, log) = channel();
    // Never on the machine's other addresses. The second player comes over IPv6 where the machine has it.
    let mut sockets = vec![UdpSocket::bind("127.0.0.1:0").unwrap()];
    let port = sockets[0].local_addr().unwrap().port();
    sockets.extend(UdpSocket::bind(("::1", port)));
    let v6 = sockets.len() > 1;
    let server = Server::new(cfg, vec![track], None).unwrap();
    let key = server.key();
    let server = ServerHandle::spawn(server, sockets, move |e| drop(tx.send(e))).unwrap();
    let join_to = |host: &str, name: &str, expected| ClientHandle::connect(&format!("{host}:{}", server.port), ClientConfig { name: name.into(), password: None, me: Identity::new(), server: Some(expected), desk: false }).unwrap();
    let join = |host: &str, name: &str| join_to(host, name, key);
    let stranger = join_to("127.0.0.1", "Eve", Identity::new().id());
    wait(&stranger, "the refusal of another server", |e| e == ClientEvent::Closed(Reason::ServerKey));
    let a = join("127.0.0.1", "Ada");
    let b = join(if v6 { "[::1]" } else { "127.0.0.1" }, "Bob");
    for c in [&a, &b] {
        let mut offer = None;
        wait(c, "track", |e| {
            if let ClientEvent::Track(t) = e {
                offer = Some(t);
            }
            offer.is_some()
        });
        let t = offer.unwrap();
        c.send(ToServer::Ready { round_of: t.round_of, digest: t.digest() });
    }
    let search = Search::to(vec![([127, 0, 0, 1], server.port).into()]).unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    let game = loop {
        if let Some(g) = search.poll() {
            break g;
        }
        assert!(Instant::now() < end, "the game was not found");
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(game.address.port(), server.port);
    assert_eq!(game.info.map(|i| (i.players, i.title)), Some((2, "A".into())));
    drop(search);
    wait(&a, "race", |e| matches!(e, ClientEvent::Phase(p) if p.phase == Phase::Race));
    let now = a.session_ms(Instant::now()).expect("clock");
    let there = b.session_ms(Instant::now()).expect("clock");
    assert!((now - there).abs() < 20.0, "{now} {there}");
    let back = a.instant_of(now as u64 + 1000).unwrap().saturating_duration_since(Instant::now());
    assert!((900..=1001).contains(&back.as_millis()), "{back:?}");
    a.state(Stamped { at_ms: now as u64, run: 1, pose: CarPose { position: [5.0, 6.0, 7.0], ..Default::default() }, ..Default::default() });
    wait(&b, "Ada's car", |e| matches!(e, ClientEvent::States(s) if s[0].1.pose.position == [5.0, 6.0, 7.0]));
    let desk = server.desk();
    assert!(matches!(desk.handle(Role::Owner, Request::Status), Reply::Status(_)));
    assert!(matches!(desk.handle(Role::Player, Request::Status), Reply::Error { .. }));
    drop(a);
    wait(&b, "Ada leaving", |e| matches!(e, ClientEvent::Left { .. }));
    drop(desk);
    drop(server);
    wait(&b, "the server's goodbye", |e| e == ClientEvent::Closed(Reason::Closed));
    assert!(log.try_iter().any(|e| matches!(e, ServerEvent::Joined { .. })));
}
