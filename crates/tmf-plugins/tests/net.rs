//! http_* (spec 6.9) and the control functions (6.12, 6.12a) through a real plugin library (tests/plugins/nettest.c)
//! against a local HTTP server. Loopback is normally refused; `allow_loopback_for_tests` lets 127.0.0.1 through.
//! Own test binary: the host is a process-wide singleton.

use std::ffi::{c_char, CStr, CString};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tmf_plugins::abi::*;
use tmf_plugins::control::{Command, FileInfo, FileKind, Play};

fn lib_name(stem: &str) -> String {
    if cfg!(windows) { format!("{stem}.dll") } else if cfg!(target_os = "macos") { format!("lib{stem}.dylib") } else { format!("lib{stem}.so") }
}

type Log = Arc<Mutex<Vec<(String, Instant)>>>;

fn serve(listener: TcpListener, log: Log) {
    for s in listener.incoming().flatten() {
        let log = log.clone();
        std::thread::spawn(move || answer(s, log));
    }
}

fn answer(mut s: TcpStream, log: Log) {
    let mut buf = Vec::new();
    let mut b = [0u8; 4096];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        match s.read(&mut b) {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&b[..n]),
        }
    }
    let head = String::from_utf8_lossy(&buf).to_string();
    let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
    log.lock().unwrap().push((path.clone(), Instant::now()));
    let (status, extra, body): (&str, String, Vec<u8>) = match path.as_str() {
        "/ok" => ("200 OK", String::new(), b"hello".to_vec()),
        "/ua" => {
            let ua = head.lines().find(|l| l.to_ascii_lowercase().starts_with("user-agent:")).unwrap_or("").to_string();
            ("200 OK", String::new(), ua.into_bytes())
        }
        "/redir" => ("302 Found", "Location: /ok\r\n".into(), Vec::new()),
        "/out" => ("302 Found", "Location: https://example.org/x\r\n".into(), Vec::new()),
        "/slow" => {
            std::thread::sleep(Duration::from_secs(3));
            ("200 OK", String::new(), b"late".to_vec())
        }
        "/busy" => ("429 Too Many Requests", "Retry-After: 1\r\n".into(), Vec::new()),
        _ => ("404 Not Found", String::new(), Vec::new()),
    };
    let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n", body.len());
    let _ = s.write_all(&body);
}

fn sym<T: Copy>(name: &str) -> T {
    tmf_plugins::plugin_symbol::<T>("nettest", format!("{name}\0").as_bytes()).unwrap_or_else(|| panic!("{name}"))
}

fn input() -> tmf_plugins::FrameInput {
    tmf_plugins::FrameInput { width: 800.0, height: 600.0, monitor_height: 600.0, dpi_scale: 1.0, dt: 1.0 / 60.0, focused: true, ..Default::default() }
}

struct T {
    base: String,
    request: unsafe extern "C" fn(*const c_char, *const c_char, u32, i32, u32, *mut u64) -> i32,
    done: unsafe extern "C" fn(i32) -> i32,
    slot: unsafe extern "C" fn(i32) -> *const c_char,
}

impl T {
    fn req(&self, method: &str, path: &str, flags: u32, slot: i32) -> (i32, u64) {
        let m = CString::new(method).unwrap();
        let u = CString::new(format!("{}{path}", self.base)).unwrap();
        let mut id = 0;
        let r = unsafe { (self.request)(m.as_ptr(), u.as_ptr(), flags, slot, 0, &mut id) };
        (r, id)
    }
    /// Waits for the answer; main-thread answers need frames.
    fn wait(&self, slot: i32) -> String {
        let t = Instant::now();
        while unsafe { (self.done)(slot) } == 0 {
            assert!(t.elapsed() < Duration::from_secs(20), "slot {slot} never answered");
            tmf_plugins::frame(&input());
            std::thread::sleep(Duration::from_millis(5));
        }
        unsafe { CStr::from_ptr((self.slot)(slot)) }.to_string_lossy().into_owned()
    }
}

const FOLLOW: u32 = 0x01;
const ANY_THREAD: u32 = 0x02;

fn inspect(p: &Path) -> Option<FileInfo> {
    let n = p.file_name()?.to_string_lossy().to_ascii_lowercase();
    let kind = if n.ends_with(".challenge.gbx") { FileKind::Track } else if n.ends_with(".replay.gbx") { FileKind::Replay } else { return None };
    let environment = if n.starts_with("snow") { "Snow" } else { "Stadium" };
    Some(FileInfo { kind, map_uid: "uidA".into(), environment: environment.into() })
}

#[test]
fn http_and_control_through_a_real_plugin() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let log: Log = Arc::default();
    {
        let log = log.clone();
        std::thread::spawn(move || serve(listener, log));
    }

    let data = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("otmf-net-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    let dir = data.join("plugins").join("nettest");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(PathBuf::from(env!("OTMF_TEST_PLUGINS")).join(lib_name("otmf_nettest")), dir.join(lib_name("otmf_nettest"))).unwrap();
    std::fs::write(
        dir.join("plugin.json"),
        r#"{"id":"nettest","name":"Net test","version":"1.0.0","kind":"native","abi":1,"games":["opentmf"],
            "binaries":{"windows-x64":"otmf_nettest.dll","linux-x64":"libotmf_nettest.so","macos":"libotmf_nettest.dylib"},
            "permissions":["read-game","game-control","network"],"network":{"hosts":["127.0.0.1"]}}"#,
    )
    .unwrap();
    assert!(tmf_plugins::start(tmf_plugins::Config {
        data_dir: data.clone(),
        host_version: "0.0.0-test".into(),
        language: "en".into(),
        game_folder: String::new(),
        user_folder: String::new(),
        install_folder: String::new(),
        variant: OTMF_VARIANT_NATIONS,
        environments: 0x01,
        safe_mode: false,
        started_file: "test".into(),
        clipboard_get: || None,
        clipboard_set: |_| {},
    }));
    assert_eq!(tmf_plugins::plugin_states()[0].1, "On");
    let t = T { base: format!("http://127.0.0.1:{port}"), request: sym("otmf_test_request"), done: sym("otmf_test_done"), slot: sym("otmf_test_slot") };

    // Loopback is refused unless a test allows it: the answer is NOT_ALLOWED, not a connection.
    let (r, _) = t.req("GET", "/ok", 0, 0);
    assert_eq!(r, OK);
    assert!(t.wait(0).starts_with("-6 "), "{}", t.wait(0));
    assert!(log.lock().unwrap().is_empty(), "nothing reached the server");
    tmf_plugins::net::allow_loopback_for_tests(true);

    // A plain GET, answered on the main thread; our own User-Agent.
    t.req("GET", "/ok", 0, 1);
    assert!(t.wait(1).starts_with("200 5 ") && t.wait(1).contains("|hello|"), "{}", t.wait(1));
    t.req("GET", "/ua", ANY_THREAD, 2);
    assert!(t.wait(2).contains("OpenTMF/0.0.0-test (nettest)"), "{}", t.wait(2));

    // Budget for an "other" host: one start every >= 500 ms, shared by all requests of the process.
    log.lock().unwrap().clear();
    for s in 3..6 {
        t.req("GET", "/ok", ANY_THREAD, s);
    }
    let waited: Vec<String> = (3..6).map(|s| t.wait(s)).collect();
    assert_eq!(log.lock().unwrap().len(), 3);
    // The reported queue waits, not the arrivals: those also carry each request's connection setup, which varies with load.
    let mut waits: Vec<u32> = waited.iter().map(|w| w.split(' ').nth(2).unwrap().parse().unwrap()).collect();
    waits.sort_unstable();
    assert!(waits.windows(2).all(|w| w[1] - w[0] >= 480), "starts {waits:?}");

    // Redirects: returned with Location, followed only on request, never to a host outside the list.
    t.req("GET", "/redir", ANY_THREAD, 6);
    let s = t.wait(6);
    assert!(s.starts_with("302 ") && s.ends_with("|/ok"), "{s}");
    t.req("GET", "/redir", ANY_THREAD | FOLLOW, 7);
    let s = t.wait(7);
    assert!(s.starts_with("200 5 ") && s.contains(" 1 http://127.0.0.1"), "{s}");
    t.req("GET", "/out", ANY_THREAD | FOLLOW, 8);
    assert!(t.wait(8).starts_with("-6 "), "{}", t.wait(8));
    t.req("GET", "/x", 0, 9);
    let u = CString::new("https://example.org/").unwrap();
    let m = CString::new("GET").unwrap();
    let mut id = 0;
    assert_eq!(unsafe { (t.request)(m.as_ptr(), u.as_ptr(), 0, 10, 0, &mut id) }, OK);
    assert!(t.wait(10).starts_with("-6 "), "host not in plugin.json");
    assert!(t.wait(9).starts_with("404 "));
    let bad: unsafe extern "C" fn(*const c_char) -> i32 = sym("otmf_test_bad_header");
    assert_eq!(unsafe { bad(u.as_ptr()) }, ERR_INVALID_ARG, "User-Agent may not be set");

    // Cancel: the answer comes at once, exactly once.
    let (_, id) = t.req("GET", "/slow", ANY_THREAD, 11);
    std::thread::sleep(Duration::from_millis(600));
    let cancel: unsafe extern "C" fn(u64) = sym("otmf_test_cancel");
    let c0 = Instant::now();
    unsafe { cancel(id) };
    assert!(t.wait(11).starts_with("-5 "), "{}", t.wait(11));
    assert!(c0.elapsed() < Duration::from_secs(1));

    // Sync: not on the main thread; on a worker it blocks until the answer.
    let sync: unsafe extern "C" fn(*const c_char, i32) -> i32 = sym("otmf_test_sync");
    let url = CString::new(format!("{}/ok", t.base)).unwrap();
    assert_eq!(unsafe { sync(url.as_ptr(), 12) }, -1000 + ERR_WRONG_THREAD);
    let url2 = url.clone();
    let st = std::thread::spawn(move || unsafe { sync(url2.as_ptr(), 13) }).join().unwrap();
    assert_eq!(st, 200);

    // 429 with Retry-After pauses the lane for everybody.
    t.req("GET", "/busy", ANY_THREAD, 14);
    assert!(t.wait(14).starts_with("429 "));
    let p0 = Instant::now();
    t.req("GET", "/ok", ANY_THREAD, 15);
    let s = t.wait(15);
    assert!(p0.elapsed() >= Duration::from_millis(900), "{s}");

    // Control functions.
    let play: unsafe extern "C" fn(*const c_char, u32) -> i32 = sym("otmf_test_play");
    let ret: unsafe extern "C" fn() -> i32 = sym("otmf_test_return");
    let save: unsafe extern "C" fn(*const c_char) -> i32 = sym("otmf_test_save");
    let allowed: unsafe extern "C" fn() -> i32 = sym("otmf_test_allowed");
    let folder: unsafe extern "C" fn() -> *const c_char = sym("otmf_test_data");
    let own = PathBuf::from(unsafe { CStr::from_ptr(folder()) }.to_string_lossy().into_owned());
    let tracks = data.join("Tracks");
    std::fs::create_dir_all(&tracks).unwrap();
    std::fs::write(own.join("a.Challenge.Gbx"), b"x").unwrap();
    std::fs::write(own.join("snow.Challenge.Gbx"), b"x").unwrap();
    std::fs::write(tracks.join("r.Replay.Gbx"), b"x").unwrap();
    std::fs::write(data.join("elsewhere.Challenge.Gbx"), b"x").unwrap();
    tmf_plugins::control::set_inspector(inspect);
    tmf_plugins::control::set_roots(vec![tracks.clone()]);
    let c = |p: &Path| CString::new(p.to_string_lossy().into_owned()).unwrap();
    let game = |state: u32, started: bool| {
        tmf_plugins::set_game(tmf_plugins::GameView { state, play_mode: MODE_SOLO, local_players: 1, run_started: started, ..Default::default() });
    };
    game(STATE_MAIN_MENU, false);
    assert_eq!(unsafe { allowed() }, 1);
    assert_eq!(unsafe { play(c(&own.join("a.Challenge.Gbx")).as_ptr(), 0) }, OK);
    assert_eq!(unsafe { play(c(&own.join("a.Challenge.Gbx")).as_ptr(), 0) }, -6, "BUSY: a load is queued");
    let cmds = tmf_plugins::control::take();
    assert!(matches!(&cmds[..], [Command::Play { play: Play::Track, plugin, .. }] if plugin == "nettest"), "{cmds:?}");
    assert_eq!(unsafe { play(c(&data.join("elsewhere.Challenge.Gbx")).as_ptr(), 0) }, ERR_PERMISSION);
    assert_eq!(unsafe { play(c(&own.join("missing.Challenge.Gbx")).as_ptr(), 0) }, ERR_INVALID_ARG);
    assert_eq!(unsafe { play(c(&own.join("snow.Challenge.Gbx")).as_ptr(), 0) }, ERR_NOT_SUPPORTED, "Snow not in the install");
    assert_eq!(unsafe { play(c(&tracks.join("r.Replay.Gbx")).as_ptr(), 0x02) }, OK, "AGAINST from the player's folder");
    assert!(matches!(&tmf_plugins::control::take()[..], [Command::Play { play: Play::Against, .. }]));
    assert_eq!(unsafe { ret() }, OK);
    assert!(tmf_plugins::control::take().is_empty(), "nothing to do in the menu");
    game(STATE_LOADING, false);
    assert_eq!(unsafe { play(c(&own.join("a.Challenge.Gbx")).as_ptr(), 0) }, -6);
    assert_eq!(unsafe { ret() }, -6);
    game(STATE_SOLO_RACE, true);
    tmf_plugins::set_map(Some(&tmf_plugins::MapData { uid: "uidA".into(), ..Default::default() }));
    assert_eq!(unsafe { play(c(&own.join("a.Challenge.Gbx")).as_ptr(), 0) }, ERR_WRONG_STATE);
    assert_eq!(unsafe { play(c(&tracks.join("r.Replay.Gbx")).as_ptr(), 0x01) }, 1, "OK_GHOST_AT_RESTART");
    assert_eq!(unsafe { ret() }, OK);
    let cmds = tmf_plugins::control::take();
    assert!(matches!(&cmds[..], [Command::Play { play: Play::AddGhost { at_restart: true }, .. }, Command::ReturnToMenu { .. }]), "{cmds:?}");
    assert_eq!(unsafe { save(c(Path::new("goal")).as_ptr()) }, ERR_WRONG_STATE);
    game(STATE_END_RACE, true);
    assert_eq!(unsafe { save(c(Path::new("../goal")).as_ptr()) }, ERR_INVALID_ARG);
    assert_eq!(unsafe { save(c(Path::new("goal 1")).as_ptr()) }, OK);
    assert!(matches!(&tmf_plugins::control::take()[..], [Command::SaveReplay { name, .. }] if name == "goal 1"));
    tmf_plugins::set_game(tmf_plugins::GameView { state: STATE_SOLO_RACE, play_mode: MODE_SPLIT_SCREEN, ..Default::default() });
    assert_eq!(unsafe { allowed() }, 0);
    assert_eq!(unsafe { ret() }, ERR_WRONG_STATE);

    // Switched off: open requests end (no call into a plugin that is off).
    t.req("GET", "/slow", 0, 16);
    std::thread::sleep(Duration::from_millis(100));
    tmf_plugins::set_plugin_enabled("nettest", false);
    tmf_plugins::frame(&input());
    assert_eq!(tmf_plugins::net::open_requests(), 0);
    tmf_plugins::shutdown();
    let plog = std::fs::read_to_string(data.join("logs").join("plugins-test.log")).unwrap();
    println!("{plog}");
    assert!(plog.contains("[nettest] http #"), "requests are logged");
}
