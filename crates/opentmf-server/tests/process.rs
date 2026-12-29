//! The program itself, as the launcher starts it, with two players of its own; on the loopback interface only.

use std::io::{BufRead, BufReader};
use std::net::UdpSocket;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};
use tmf_admin::Link;
use tmf_admin::lines::Lines;
use tmf_mp::admin::{Reply, Request};
use tmf_mp::client::{ClientConfig, ClientEvent};
use tmf_mp::msg::{Reason, ToServer};
use tmf_mp::secure::{Id, Identity};
use tmf_mp::state::{CarPose, Stamped};
use tmf_mp::udp::ClientHandle;

const WAIT: Duration = Duration::from_secs(40);

/// A challenge file with a header and an empty body.
fn challenge(uid: &str) -> Vec<u8> {
    let xml = format!(
        r#"<header type="challenge"><ident uid="{uid}" name="{uid}" author="a"/><desc type="Race" nblaps="0"/><times bronze="3" silver="2" gold="1" authortime="3000" authorscore="0"/></header>"#
    );
    let mut b = b"GBX\x06\x00BUUR".to_vec();
    b.extend(0x0304_3000u32.to_le_bytes());
    b.extend((8 + 4 + xml.len() as u32 + 4).to_le_bytes());
    for v in [1, 0x0304_3005, xml.len() as u32 + 4, xml.len() as u32] {
        b.extend(v.to_le_bytes());
    }
    b.extend(xml.as_bytes());
    // One node, no external references, the end of the node.
    [1, 0, 0xFACA_DE01u32].iter().for_each(|v| b.extend(v.to_le_bytes()));
    b
}

/// Ends the program and removes its folder whatever happens.
struct Running {
    child: Child,
    dir: PathBuf,
    log: Receiver<String>,
    seen: Vec<String>,
}

impl Running {
    /// The rest of the line behind `mark`.
    fn line(&mut self, mark: &str) -> String {
        let end = Instant::now() + WAIT;
        while let Ok(l) = self.log.recv_timeout(end.saturating_duration_since(Instant::now())) {
            self.seen.push(l.clone());
            if let Some((_, rest)) = l.split_once(mark) {
                return rest.to_string();
            }
        }
        panic!("no line with {mark:?} in {:#?}", self.seen);
    }

    fn ended(&mut self) -> bool {
        let end = Instant::now() + WAIT;
        while Instant::now() < end {
            if let Some(s) = self.child.try_wait().unwrap() {
                return s.success();
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn start(port: u16) -> (Running, Lines<BufReader<ChildStdout>, ChildStdin>) {
    let dir = std::env::temp_dir().join(format!("opentmf-process-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("tracks")).unwrap();
    std::fs::write(dir.join("tracks/one.Challenge.Gbx"), challenge("One")).unwrap();
    let config = dir.join("server.toml");
    std::fs::write(&config, format!("address = \"127.0.0.1\"\nport = {port}\npassword = \"a test word\"\nchoice = \"rotation\"\nvisible_in_lan = false\n")).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_opentmf-server"))
        .arg("--stdio")
        .arg(&config)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let (tx, log) = channel();
    let err = child.stderr.take().unwrap();
    std::thread::spawn(move || BufReader::new(err).lines().map_while(Result::ok).all(|l| tx.send(l).is_ok()));
    let link = Lines::new(BufReader::new(child.stdout.take().unwrap()), child.stdin.take().unwrap());
    (Running { child, dir, log, seen: Vec::new() }, link)
}

/// Waits for what `f` picks.
fn wait<T>(c: &ClientHandle, what: &str, mut f: impl FnMut(ClientEvent) -> Option<T>) -> T {
    let end = Instant::now() + WAIT;
    while Instant::now() < end {
        match c.poll() {
            Some(ClientEvent::Closed(r)) => match f(ClientEvent::Closed(r)) {
                Some(t) => return t,
                None => panic!("{what}: closed, {r:?}"),
            },
            Some(e) => {
                if let Some(t) = f(e) {
                    return t;
                }
            }
            None => std::thread::sleep(Duration::from_millis(2)),
        }
    }
    panic!("{what} never came");
}

#[test]
fn two_players_race_on_a_server_of_its_own() {
    let port = UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let (mut server, mut link) = start(port);
    let key = Id::parse(&server.line("key of the server: ")).unwrap();
    let join = |name: &str, password: &str| {
        let cfg = ClientConfig { name: name.into(), password: Some(password.into()), me: Identity::new(), server: Some(key), ..Default::default() };
        ClientHandle::connect(&format!("127.0.0.1:{port}"), cfg).unwrap()
    };
    let eve = join("Eve", "a wrong word");
    wait(&eve, "the refusal", |e| (e == ClientEvent::Closed(Reason::Password)).then_some(()));

    let (a, b) = (join("Ada", "a test word"), join("Bob", "a test word"));
    for c in [&a, &b] {
        let t = wait(c, "the track", |e| if let ClientEvent::Track(t) = e { Some(t) } else { None });
        assert_eq!(t.uid, "One");
        c.send(ToServer::Ready { round_of: t.round_of, digest: t.digest() });
    }
    let go = wait(&a, "the start signal", |e| if let ClientEvent::Go { go_ms, .. } = e { Some(go_ms) } else { None });
    a.send(ToServer::RunStart { run: 1, start_ms: go });
    let finish = a.instant_of(go + 1500).unwrap();
    while Instant::now() < finish {
        let now = a.session_ms(Instant::now()).unwrap() as u64;
        a.state(Stamped { at_ms: now, run: 1, pose: CarPose { position: [5.0, 6.0, 7.0], ..Default::default() }, ..Default::default() });
        std::thread::sleep(Duration::from_millis(20));
    }
    a.send(ToServer::Finish { run: 1, time_ms: 1500 });
    let mut car = false;
    let best = wait(&b, "Ada's time", |e| {
        car |= matches!(&e, ClientEvent::States(s) if s[0].1.pose.position == [5.0, 6.0, 7.0]);
        if let ClientEvent::Score(s) = e { s.best_ms } else { None }
    });
    assert!(best == 1500 && car, "{best} {car}");

    let Ok(Reply::Status(s)) = link.call(&Request::Status) else { panic!("no status") };
    let mut names: Vec<&str> = s.players.iter().map(|p| p.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!((names, s.port, s.phase.as_str()), (vec!["Ada", "Bob"], port, "race"));

    assert_eq!(link.call(&Request::Stop), Ok(Reply::Done));
    wait(&b, "the goodbye", |e| (e == ClientEvent::Closed(Reason::Closed)).then_some(()));
    assert!(server.ended());
    server.line("stopped");
    let secret = |l: &String| l.contains("a test word") || l.contains("127.0.0.1");
    assert!(!server.seen.iter().any(secret), "{:#?}", server.seen);
}
