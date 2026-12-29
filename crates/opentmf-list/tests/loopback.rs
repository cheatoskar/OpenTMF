//! List, server and player over real sockets, all on this computer.

use opentmf_list::{Options, Ports, run};
use std::net::{Ipv4Addr, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};
use tmf_mp::admin::{Admin, Reply, Request, Role, Settings, Status};
use tmf_mp::ask::Asked;
use tmf_mp::invite::Invite;
use tmf_mp::listing::{Ask, Row};
use tmf_mp::secure::{Id, Identity};
use tmf_mp::server::{Server, ServerConfig};
use tmf_mp::udp::{self, ServerHandle};

const HERE: Ipv4Addr = Ipv4Addr::LOCALHOST;

/// Between two readings of the list: it hangs up on an address that asks more than five times a second for long.
const PAUSE: Duration = Duration::from_millis(400);

fn until<T>(what: &str, f: impl FnMut() -> Option<T>) -> T {
    every(Duration::from_millis(30), what, f)
}

fn every<T>(pause: Duration, what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(40);
    loop {
        if let Some(t) = f() {
            return t;
        }
        assert!(Instant::now() < end, "waited in vain for {what}");
        std::thread::sleep(pause);
    }
}

fn list(at: &Invite) -> Result<Vec<Row>, String> {
    let ask = Ask::start(at.clone()).unwrap();
    until("the list", || ask.poll())
}

fn status(s: &ServerHandle) -> Status {
    let Reply::Status(s) = s.desk().handle(Role::Owner, Request::Status) else { panic!() };
    s
}

fn show(s: &ServerHandle, name: &str, public: bool) {
    let settings = Settings { name: name.into(), public, visible_in_lan: false, ..Default::default() };
    assert_eq!(s.desk().handle(Role::Owner, Request::ChangeSettings { settings }), Reply::Done);
}

/// As the programs open them: outside Windows one socket often takes IPv4 and IPv6. On Windows only on the computer itself,
/// or its firewall asks.
fn sockets() -> Vec<UdpSocket> {
    if cfg!(unix) { udp::bind(0).unwrap() } else { vec![UdpSocket::bind((HERE, 0)).unwrap()] }
}

#[test]
fn a_server_is_found_only_while_it_wants_to_be() {
    let me = Identity::new();
    let o = Options { me: me.clone(), address: (!cfg!(unix)).then_some(HERE.into()), port: 0, local: true, here: None, blocked: None };
    // Any free UDP port; the system may keep the same number for itself in TCP.
    let ports = (0..50).find_map(|_| Ports::open(&o).ok()).unwrap();
    let at = Invite { host: HERE.to_string(), port: ports.port, server: Some(me.id()) };
    let stop: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
    let (ended, end) = channel();
    std::thread::spawn(move || {
        run(o, ports, stop, |_| {});
        let _ = ended.send(());
    });

    let cfg = ServerConfig { settings: Settings { name: "Sample".into(), visible_in_lan: false, ..Default::default() }, list: Some(at.clone()), ..Default::default() };
    let key = cfg.me.id();
    let server = ServerHandle::spawn(Server::new(cfg, Vec::new(), None).unwrap(), sockets(), |_| {}).unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(list(&at), Ok(vec![]), "off by default");
    assert_eq!(status(&server).listed, "");

    show(&server, "Sample 2", true);
    let row = every(PAUSE, "the server in the list", || list(&at).unwrap().pop());
    assert_eq!((row.server, row.addr.port(), row.entry.info.server.as_str()), (key, server.port, "Sample 2"));
    until("the word of the list", || (status(&server).listed == "listed").then_some(()));
    let asked = Asked::start(vec![row.invite()]).unwrap();
    let a = until("the server itself", || asked.poll());
    assert_eq!((a.server, a.info.map(|i| i.server)), (key, Some("Sample 2".into())));

    assert!(list(&Invite { server: Some(Id([9; 32])), ..at.clone() }).is_err(), "a list with another key is not believed");
    // Readers who say nothing do not keep the others out.
    let idle: Vec<_> = (0..6).filter_map(|_| TcpStream::connect((HERE, at.port)).ok()).collect();
    assert_eq!(list(&at).map(|l| l.len()), Ok(1));
    drop(idle);

    show(&server, "Sample 2", false);
    every(PAUSE, "the server gone", || list(&at).unwrap().is_empty().then_some(()));
    until("the word of the list", || status(&server).listed.is_empty().then_some(()));

    // Whoever asks without end is hung up on, and heard again a little later.
    let asks_often = |_| {
        (0..40).for_each(|_| drop(TcpStream::connect((HERE, at.port))));
        list(&at).is_err()
    };
    assert!((0..20).any(asks_often), "a busy computer may need more than one go");
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(list(&at), Ok(vec![]));

    stop.store(true, Ordering::Relaxed);
    end.recv_timeout(Duration::from_secs(10)).expect("the list ends");
    drop(server);
}
