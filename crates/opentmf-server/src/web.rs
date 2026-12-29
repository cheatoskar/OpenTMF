//! A small page to manage the server from a browser, for servers without a launcher at hand (docs/SERVER.md). It only
//! speaks to [`Admin`]; what goes together and what does not is answered by `tmf_mp::game`, not by the page.
//!
//! Off by default. Switched on it listens on this computer only, reached through an SSH tunnel; on any other address it
//! refuses to start without a certificate. The login is the one-time code the server prints; there is no password.

mod http;
mod session;
#[cfg(feature = "tls")]
mod tls;

use http::{Answer, Head, Method, Refused};
use serde::{Deserialize, Serialize};
use session::Sessions;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tmf_admin::form;
use tmf_mp::admin::{Admin, MAX_JSON, MAX_UPLOAD, Refusal, Reply, Request, Role, Settings};
use tmf_mp::game::{Modes, presets};
use tmf_mp::limit::{NET_BITS, Source};
use tmf_mp::wait::Timed;

pub const DEFAULT_PORT: u16 = 23680;
/// Lower case, as [`Head`] keeps the names.
const TOKEN_HEADER: &str = "x-opentmf-token";
const MAX_CONNECTIONS: usize = 32;
const PER_ADDRESS: usize = 8;
/// For one read or write, for a request, and for a request with a track.
const IDLE: Duration = Duration::from_secs(10);
const REQUEST: Duration = Duration::from_secs(20);
const UPLOAD: Duration = Duration::from_secs(600);

const HTML: &str = "text/html; charset=utf-8";
const PAGE: &str = include_str!("web/page.html");
const SCRIPT: &str = include_str!("web/page.js");
const STYLE: &str = include_str!("web/page.css");

/// `[web]` in `server.toml`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WebConfig {
    pub enabled: bool,
    pub address: IpAddr,
    pub port: u16,
    pub certificate: PathBuf,
    pub key: PathBuf,
}

impl Default for WebConfig {
    fn default() -> Self {
        WebConfig { enabled: false, address: Ipv4Addr::LOCALHOST.into(), port: DEFAULT_PORT, certificate: PathBuf::new(), key: PathBuf::new() }
    }
}

impl WebConfig {
    fn has_certificate(&self) -> bool {
        !self.certificate.as_os_str().is_empty() || !self.key.as_os_str().is_empty()
    }

    pub fn check(&self) -> Result<(), String> {
        if self.enabled && !self.address.is_loopback() && !self.has_certificate() {
            return Err("web: an address other than 127.0.0.1 needs certificate and key; or leave it and use an SSH tunnel (docs/SERVER.md)".into());
        }
        Ok(())
    }
}

trait Conn: Read + Write {
    fn until(&mut self, t: Instant);
}

impl Conn for Timed {
    fn until(&mut self, t: Instant) {
        self.set_until(t);
    }
}

struct Site {
    admin: Arc<dyn Admin>,
    sessions: Sessions,
    /// Behind TLS, maybe reached from outside.
    secure: bool,
    uploading: Mutex<()>,
    started: Instant,
}

/// The fields of the page as they are filled in, before anything is saved.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Draft {
    settings: Settings,
    points: String,
}

#[derive(Serialize)]
struct Card {
    name: String,
    game: tmf_mp::game::Game,
    own: bool,
    why: Option<String>,
}

#[derive(Serialize)]
struct Knob {
    key: &'static str,
    label: &'static str,
    hint: Option<&'static str>,
    /// `None`: on or off.
    range: Option<(u32, u32)>,
    /// A name for each value, which is what the settings hold.
    words: &'static [&'static str],
    value: u32,
}

#[derive(Serialize)]
struct Addon {
    id: &'static str,
    on: bool,
    knobs: Vec<Knob>,
}

#[derive(Serialize)]
struct Verdict {
    cards: Vec<Card>,
    modes: Vec<(&'static str, String)>,
    /// As they are set for the game.
    addons: Vec<Addon>,
    /// Word, name and whether it is in the game.
    items: Vec<(&'static str, &'static str, bool)>,
    points: Vec<u16>,
    /// The first thing wrong with the fields.
    problem: Option<String>,
    /// By checksum: what a track needs and these settings do not allow.
    missing: HashMap<String, Vec<String>>,
}

fn judge(d: Draft, admin: &dyn Admin) -> Verdict {
    let mut s = d.settings;
    let points = form::parse_points(&d.points);
    s.game.points = points.clone().unwrap_or_default();
    // A template also allows the add-ons it needs.
    let any_mode = Settings { modes: Modes::ALL, ..s.clone() };
    let built_in = presets().into_iter().map(|p| (p, false));
    let cards = built_in
        .chain(s.presets.iter().cloned().map(|p| (p, true)))
        .map(|(p, own)| Card { why: form::why_not(&any_mode, &p.game).map(|o| o.text()), name: p.name, game: p.game, own })
        .collect();
    let missing = match admin.handle(Role::Owner, Request::Tracks) {
        Reply::Tracks { tracks } => tracks.iter().map(|t| (t.sha256.clone(), form::missing(&s, t))).filter(|(_, m)| !m.is_empty()).collect(),
        _ => HashMap::new(),
    };
    let o = s.game.race_options();
    let knobs = |mode: &str| {
        let own = form::knobs().filter(|k| k.mode == mode);
        own.map(|k| Knob { key: k.key, label: k.label, hint: k.hint, range: k.range, words: k.unit.words(), value: k.get(&o) }).collect()
    };
    Verdict {
        addons: Modes::CHOICES.map(|m| Addon { id: m, on: s.game.modes.has(m), knobs: knobs(m) }).into(),
        items: form::item_list(&s.game),
        cards,
        modes: Modes::NAMES.map(|m| (m, form::mode_name(m).to_string())).to_vec(),
        problem: points.as_ref().err().cloned().or_else(|| s.check().err()).or_else(|| form::why_not(&s, &s.game).map(|o| o.text())),
        points: points.unwrap_or_default(),
        missing,
    }
}

fn is_this_computer(host: &str) -> bool {
    let name = match host.rsplit_once(':') {
        Some((n, port)) if port.bytes().all(|b| b.is_ascii_digit()) && !n.ends_with(':') => n,
        _ => host,
    };
    ["127.0.0.1", "localhost", "[::1]"].contains(&name)
}

impl Site {
    fn cookie_name(&self) -> &'static str {
        // The prefix makes browsers insist on Secure, on this host and on the whole path.
        if self.secure { "__Host-opentmf" } else { "opentmf" }
    }

    fn set_cookie(&self, value: &str, seconds: u32) -> String {
        let secure = if self.secure { "; Secure" } else { "" };
        format!("{}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={seconds}{secure}", self.cookie_name())
    }

    /// Only the page itself may speak to the server. On this computer the name has to be a local one: another page could
    /// otherwise point its own name here and read along.
    fn is_own(&self, h: &Head) -> bool {
        let Some(host) = h.header("host").filter(|x| !x.is_empty()) else { return false };
        if !self.secure && !is_this_computer(host) {
            return false;
        }
        let own = format!("{}://{host}", if self.secure { "https" } else { "http" });
        match h.header("origin") {
            Some(o) => o == own,
            None => h.method == Method::Get,
        }
    }

    /// The token of the session the request belongs to.
    fn session(&self, h: &Head) -> Option<String> {
        self.sessions.token(h.cookie(self.cookie_name())?, Instant::now())
    }

    /// Logged in, and sent by the page.
    fn is_allowed(&self, h: &Head) -> bool {
        let sent = h.header(TOKEN_HEADER).unwrap_or_default();
        self.session(h).is_some_and(|t| tmf_mp::crypto::same(t.as_bytes(), sent.as_bytes()))
    }

    fn answer(&self, h: &mut Head, conn: &mut dyn Conn, from: SocketAddr) -> Result<Answer, Refused> {
        if !self.is_own(h) {
            return Err((403, "Forbidden"));
        }
        let mut conn = conn;
        match (h.method, h.path.as_str()) {
            (Method::Get, "/") => Ok(Answer::new(HTML, PAGE)),
            (Method::Get, "/page.js") => Ok(Answer::new("text/javascript; charset=utf-8", SCRIPT)),
            (Method::Get, "/page.css") => Ok(Answer::new("text/css; charset=utf-8", STYLE)),
            (Method::Get, "/session") => Ok(Answer::json(serde_json::json!({ "token": self.session(h) }).to_string())),
            // Loaded by an image, which cannot send the token; it only shows something.
            (Method::Get, "/picture") => {
                self.session(h).ok_or((401, "Unauthorized"))?;
                let track = h.query("track").filter(|t| t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit())).ok_or((400, "Bad Request"))?;
                self.admin.picture(&track).map(|p| Answer::new("image/jpeg", p)).ok_or((404, "Not Found"))
            }
            (Method::Post, "/login") => {
                let code = h.body(&mut conn, 256)?;
                if !self.sessions.may_try(from, self.started.elapsed().as_micros() as u64) {
                    return Err((429, "Too Many Requests"));
                }
                if !std::str::from_utf8(&code).is_ok_and(|c| self.admin.check_code(c)) {
                    return Err((401, "Unauthorized"));
                }
                let new = self.sessions.open(Instant::now());
                let cookie = Some(self.set_cookie(&new.cookie, 12 * 3600));
                Ok(Answer { cookie, ..Answer::json(serde_json::json!({ "token": new.token }).to_string()) })
            }
            (Method::Post, _) if !self.is_allowed(h) => Err((401, "Unauthorized")),
            (Method::Post, "/logout") => {
                self.sessions.close(h.cookie(self.cookie_name()).unwrap_or_default());
                Ok(Answer { cookie: Some(self.set_cookie("", 0)), ..Answer::json("{}") })
            }
            (Method::Post, "/api") => {
                let reply = match Request::from_json(&h.body(&mut conn, MAX_JSON)?) {
                    Ok(Request::Pair { .. }) => Reply::error(Refusal::Request, "a player pairs in the game"),
                    Ok(r) => self.admin.handle(Role::Owner, r),
                    Err(e) => Reply::error(Refusal::Request, e),
                };
                Ok(Answer::json(reply.to_json()))
            }
            (Method::Post, "/load") => Ok(Answer::json(serde_json::to_vec(&crate::load::now()).unwrap_or_default())),
            (Method::Post, "/check") => {
                let draft: Draft = serde_json::from_slice(&h.body(&mut conn, MAX_JSON)?).map_err(|_| (400, "Bad Request"))?;
                Ok(Answer::json(serde_json::to_vec(&judge(draft, &*self.admin)).unwrap_or_default()))
            }
            (Method::Post, "/upload") => {
                // One track at a time: that many are in memory at most.
                let _one = self.uploading.try_lock().map_err(|_| (503, "Service Unavailable"))?;
                let name = h.query("name").filter(|n| n.len() <= 255).ok_or((400, "Bad Request"))?;
                conn.until(Instant::now() + UPLOAD);
                let bytes = h.body(&mut conn, MAX_UPLOAD)?;
                Ok(Answer::json(self.admin.upload(Role::Owner, &name, bytes).to_json()))
            }
            _ => Err((404, "Not Found")),
        }
    }

    fn serve(&self, conn: &mut dyn Conn, from: SocketAddr) {
        let mut c = conn;
        let answer = match Head::read(&mut c) {
            Ok(None) => return,
            Ok(Some(mut h)) => self.answer(&mut h, c, from).unwrap_or_else(Answer::refused),
            Err(e) => Answer::refused(e),
        };
        c.until(Instant::now() + REQUEST);
        let _ = answer.write(&mut c, self.secure);
    }
}

/// Open connections by where they come from.
#[derive(Default)]
struct Doors(Mutex<HashMap<Source, usize>>);

struct Inside(Arc<Doors>, Source);

impl Doors {
    fn enter(self: &Arc<Self>, from: SocketAddr) -> Option<Inside> {
        let source = Source::of(from).net(NET_BITS);
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if all.values().sum::<usize>() >= MAX_CONNECTIONS || all.get(&source).is_some_and(|n| *n >= PER_ADDRESS) {
            return None;
        }
        *all.entry(source).or_default() += 1;
        Some(Inside(self.clone(), source))
    }
}

impl Drop for Inside {
    fn drop(&mut self) {
        let mut all = self.0.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = all.get_mut(&self.1) {
            *n -= 1;
            if *n == 0 {
                all.remove(&self.1);
            }
        }
    }
}

#[cfg(feature = "tls")]
type Certificate = tls::Certificate;
#[cfg(not(feature = "tls"))]
type Certificate = std::convert::Infallible;

#[cfg(feature = "tls")]
fn certificate(cfg: &WebConfig) -> Result<Certificate, String> {
    tls::Certificate::load(&cfg.certificate, &cfg.key)
}

#[cfg(not(feature = "tls"))]
fn certificate(_: &WebConfig) -> Result<Certificate, String> {
    Err("web: this server was built without TLS (feature tls)".into())
}

/// Starts the page; it runs until the program ends. Returns its address for the log.
pub fn start(cfg: &WebConfig, admin: Arc<dyn Admin>) -> Result<String, String> {
    cfg.check()?;
    let certificate = if cfg.has_certificate() { Some(Arc::new(certificate(cfg)?)) } else { None };
    let listener = TcpListener::bind((cfg.address, cfg.port)).map_err(|e| format!("web: TCP port {}: {e}", cfg.port))?;
    let at = listener.local_addr().map_err(|e| e.to_string())?;
    let site = Arc::new(Site { admin, sessions: Sessions::default(), secure: certificate.is_some(), uploading: Mutex::new(()), started: Instant::now() });
    let address = format!("{}://{at}", if site.secure { "https" } else { "http" });
    std::thread::Builder::new().name("web".into()).spawn(move || listen(&listener, &site, certificate.as_ref())).map_err(|e| e.to_string())?;
    Ok(address)
}

fn listen(listener: &TcpListener, site: &Arc<Site>, certificate: Option<&Arc<Certificate>>) {
    let doors = Arc::new(Doors::default());
    loop {
        let Ok((tcp, from)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        site.sessions.tidy(site.started.elapsed().as_micros() as u64);
        let Some(inside) = doors.enter(from) else { continue };
        let (site, certificate) = (site.clone(), certificate.cloned());
        let _ = std::thread::Builder::new().name("web-request".into()).stack_size(512 << 10).spawn(move || {
            let _inside = inside;
            let Ok(mut conn) = Timed::new(tcp, Instant::now() + REQUEST, IDLE) else { return };
            match certificate {
                None => site.serve(&mut conn, from),
                Some(c) => over_tls(&c, conn, &site, from),
            }
        });
    }
}

#[cfg(feature = "tls")]
fn over_tls(c: &Certificate, conn: Timed, site: &Site, from: SocketAddr) {
    if let Some(mut conn) = c.accept(conn) {
        site.serve(&mut conn, from);
        conn.close();
    }
}

#[cfg(not(feature = "tls"))]
fn over_tls(c: &Certificate, _: Timed, _: &Site, _: SocketAddr) {
    match *c {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpStream;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tmf_mp::admin::TrackRow;

    const CODE: &str = "abcd-efgh-jkmn";

    #[derive(Default)]
    struct Fake {
        used: AtomicBool,
        got: Mutex<Vec<Request>>,
        files: Mutex<Vec<(String, usize)>>,
    }

    impl Admin for Fake {
        fn handle(&self, _: Role, r: Request) -> Reply {
            if r == Request::Tracks {
                let needs = Modes { coop: true, ..Default::default() };
                return Reply::Tracks { tracks: vec![TrackRow { sha256: "ab".into(), title: "<b>x</b>".into(), needs, ..Default::default() }] };
            }
            self.got.lock().unwrap().push(r);
            Reply::Done
        }
        fn upload(&self, _: Role, name: &str, bytes: Vec<u8>) -> Reply {
            self.files.lock().unwrap().push((name.into(), bytes.len()));
            Reply::Done
        }
        fn check_code(&self, code: &str) -> bool {
            code == CODE && !self.used.swap(true, Ordering::Relaxed)
        }
        fn picture(&self, sha256: &str) -> Option<Vec<u8>> {
            sha256.starts_with('a').then(|| vec![0xFF, 0xD8, 0xFF])
        }
    }

    struct Wire(std::io::Cursor<Vec<u8>>, Vec<u8>);
    impl Read for Wire {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            self.0.read(b)
        }
    }
    impl Write for Wire {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.1.write(b)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl Conn for Wire {
        fn until(&mut self, _: Instant) {}
    }

    fn site(secure: bool) -> (Site, Arc<Fake>) {
        let fake = Arc::new(Fake::default());
        (Site { admin: fake.clone(), sessions: Sessions::default(), secure, uploading: Mutex::new(()), started: Instant::now() }, fake)
    }

    fn ask(s: &Site, text: String) -> (u16, String) {
        let mut w = Wire(std::io::Cursor::new(text.into_bytes()), Vec::new());
        s.serve(&mut w, "127.0.0.1:9".parse().unwrap());
        let t = String::from_utf8(w.1).unwrap();
        (t[9..12].parse().unwrap(), t)
    }

    const LOCAL: &str = "Host: 127.0.0.1:23680\r\nOrigin: http://127.0.0.1:23680\r\n";

    fn post(s: &Site, path: &str, headers: &str, body: &str) -> (u16, String) {
        ask(s, format!("POST {path} HTTP/1.1\r\n{headers}Content-Length: {}\r\n\r\n{body}", body.len()))
    }

    /// Headers of a logged-in page.
    fn login(s: &Site) -> String {
        let (status, t) = post(s, "/login", LOCAL, CODE);
        assert_eq!(status, 200);
        let cookie = t.split("Set-Cookie: ").nth(1).unwrap().split(';').next().unwrap();
        let token = t.split("\"token\":\"").nth(1).unwrap().split('"').next().unwrap();
        assert!(t.contains("HttpOnly; SameSite=Strict"));
        format!("{LOCAL}Cookie: {cookie}\r\nX-OpenTMF-Token: {token}\r\n")
    }

    #[test]
    fn nothing_works_without_the_login() {
        let (s, fake) = site(false);
        for path in ["/api", "/check", "/upload?name=a", "/load", "/logout"] {
            assert_eq!(post(&s, path, LOCAL, "{\"do\":\"stop\"}").0, 401, "{path}");
        }
        assert_eq!(post(&s, "/login", LOCAL, "wrong").0, 401);
        assert!(fake.got.lock().unwrap().is_empty());
        let headers = login(&s);
        assert_eq!(post(&s, "/login", LOCAL, CODE).0, 401, "a code works once");
        assert_eq!(post(&s, "/login", LOCAL, CODE).0, 429);
        assert_eq!(post(&s, "/api", &headers, "{\"do\":\"next\"}").0, 200);
        assert_eq!(*fake.got.lock().unwrap(), [Request::Next]);
        assert_eq!(post(&s, "/logout", &headers, "").0, 200);
        assert_eq!(post(&s, "/api", &headers, "{\"do\":\"next\"}").0, 401);
    }

    #[test]
    fn other_pages_cannot_use_the_session() {
        let (s, fake) = site(false);
        let headers = login(&s);
        let without = headers.lines().filter(|l| !l.starts_with("X-OpenTMF")).map(|l| format!("{l}\r\n")).collect::<String>();
        assert_eq!(post(&s, "/api", &without, "{\"do\":\"stop\"}").0, 401);
        let foreign = headers.replace("Origin: http://127.0.0.1:23680", "Origin: http://evil.example");
        assert_eq!(post(&s, "/api", &foreign, "{\"do\":\"stop\"}").0, 403);
        assert_eq!(post(&s, "/api", &headers.replace("Origin: http://127.0.0.1:23680\r\n", ""), "{\"do\":\"stop\"}").0, 403);
        let rebound = headers.replace("127.0.0.1:23680", "evil.example");
        assert_eq!(post(&s, "/api", &rebound, "{\"do\":\"stop\"}").0, 403);
        assert_eq!(ask(&s, "GET / HTTP/1.1\r\nHost: evil.example\r\n\r\n".into()).0, 403);
        assert!(fake.got.lock().unwrap().is_empty());
    }

    #[test]
    fn pictures_are_for_who_is_logged_in() {
        let (s, _) = site(false);
        let headers = login(&s);
        let cookie = headers.lines().find(|l| l.starts_with("Cookie: ")).unwrap().to_string();
        let get = |path: &str, more: &str| {
            let mut w = Wire(std::io::Cursor::new(format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n{more}\r\n\r\n").into_bytes()), Vec::new());
            s.serve(&mut w, "127.0.0.1:9".parse().unwrap());
            (String::from_utf8_lossy(&w.1[9..12]).parse::<u16>().unwrap(), w.1)
        };
        let path = format!("/picture?track={}", "a".repeat(64));
        assert_eq!(get(&path, "X: 1").0, 401);
        let (status, all) = get(&path, &cookie);
        assert!(status == 200 && all.ends_with(&[0xFF, 0xD8, 0xFF]) && String::from_utf8_lossy(&all).contains("Content-Type: image/jpeg"));
        assert_eq!(get(&format!("/picture?track={}", "b".repeat(64)), &cookie).0, 404);
        for bad in ["/picture", "/picture?track=..%2f..%2fserver.toml", "/picture?track=a"] {
            assert_eq!(get(bad, &cookie).0, 400, "{bad}");
        }
        assert_eq!(post(&s, "/load", &headers, "").0, 200);
    }

    #[test]
    fn local_names() {
        for h in ["127.0.0.1", "127.0.0.1:23680", "localhost:8080", "[::1]", "[::1]:23680"] {
            assert!(is_this_computer(h), "{h}");
        }
        for h in ["", "example.org", "127.0.0.1.example.org", "localhost.example.org:80", "127.0.0.1:x"] {
            assert!(!is_this_computer(h), "{h}");
        }
    }

    #[test]
    fn a_track_arrives_whole_and_not_too_large() {
        let (s, fake) = site(false);
        let headers = login(&s);
        assert_eq!(post(&s, "/upload?name=My%20Track.Challenge.Gbx", &headers, &"x".repeat(5000)).0, 200);
        assert_eq!(*fake.files.lock().unwrap(), [("My Track.Challenge.Gbx".to_string(), 5000)]);
        let (status, _) = ask(&s, format!("POST /upload?name=a HTTP/1.1\r\n{headers}Content-Length: {}\r\n\r\n", MAX_UPLOAD + 1));
        assert_eq!(status, 413);
    }

    #[test]
    fn the_check_answers_what_the_page_shows() {
        let (s, _) = site(false);
        let headers = login(&s);
        let (status, t) = post(&s, "/check", &headers, r#"{"settings":{"modes":{"items":true},"sessions":{"rounds":false}},"points":"5, 6"}"#);
        assert_eq!(status, 200);
        let v: serde_json::Value = serde_json::from_str(t.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(v["cards"].as_array().unwrap().len(), presets().len());
        assert!(v["cards"].as_array().unwrap().iter().any(|c| c["why"].is_string()) && v["cards"].as_array().unwrap().iter().any(|c| c["why"].is_null()));
        assert_eq!(v["missing"]["ab"][0], "Co-op");
        assert!(v["problem"].as_str().unwrap().starts_with("Points"));
    }

    #[test]
    fn the_add_ons_and_their_settings_come_from_one_table() {
        let (s, _) = site(false);
        let headers = login(&s);
        let check = |game: &str| {
            let (status, t) = post(&s, "/check", &headers, &format!(r#"{{"settings":{{"game":{game}}},"points":""}}"#));
            (status, serde_json::from_str::<serde_json::Value>(t.split("\r\n\r\n").nth(1).unwrap_or("")).unwrap_or_default())
        };
        let (_, v) = check(r#"{"session":"cup","modes":{"collision":true},"items":"boost oil","options":{"collision":{"bounce":60}}}"#);
        assert!(v["problem"].is_null(), "{v}");
        let all = v["addons"].as_array().unwrap();
        assert_eq!(all.iter().map(|a| a["knobs"].as_array().unwrap().len()).sum::<usize>(), form::knobs().count());
        let hits = all.iter().find(|a| a["id"] == "collision").unwrap();
        assert!(hits["on"] == true && hits["knobs"][0]["value"] == 60 && hits["knobs"][0]["range"][1] == 100);
        assert_eq!(v["items"].as_array().unwrap().iter().filter(|i| i[2] == true).count(), 2);
        let (_, v) = check(r#"{"options":{"football":{"arena":"large"}}}"#);
        let arena = v["addons"].as_array().unwrap().iter().flat_map(|a| a["knobs"].as_array().unwrap()).find(|k| k["key"] == "arena").unwrap();
        assert_eq!((arena["value"].as_u64(), arena["words"][2].as_str()), (Some(2), Some("large")));
        // Whatever a browser sends: the server looks at it again.
        for bad in [r#"{"options":{"collision":{"bounce":101}}}"#, r#"{"options":{"portal":{"distance":5000}}}"#, r#"{"items":"anvil"}"#] {
            assert!(check(bad).1["problem"].is_string(), "{bad}");
        }
        assert_eq!(check(r#"{"options":{"collision":{"bounce":-1}}}"#).0, 400);
    }

    #[test]
    fn behind_tls_the_cookie_is_tied_to_the_host() {
        let (s, _) = site(true);
        let (status, t) = post(&s, "/login", "Host: my.example\r\nOrigin: https://my.example\r\n", CODE);
        assert_eq!(status, 200);
        assert!(t.contains("Set-Cookie: __Host-opentmf=") && t.contains("; Secure") && t.contains("Path=/;"));
        assert_eq!(post(&s, "/login", "Host: my.example\r\nOrigin: http://my.example\r\n", CODE).0, 403);
    }

    #[test]
    fn the_page_loads_nothing_from_elsewhere_and_puts_no_text_in_as_html() {
        for t in [PAGE, SCRIPT, STYLE] {
            assert!(!t.contains("http:") && !t.contains("https:") && !t.contains("//cdn"));
        }
        for bad in ["innerHTML", "outerHTML", "insertAdjacentHTML", "document.write", "eval("] {
            assert!(!SCRIPT.contains(bad), "{bad}");
        }
        assert!(!PAGE.contains("<style") && !PAGE.contains("style=") && !PAGE.contains("onclick"), "the policy forbids it");
    }

    #[test]
    fn outside_only_with_a_certificate() {
        let on = WebConfig { enabled: true, ..Default::default() };
        assert_eq!(on.check(), Ok(()));
        let open = WebConfig { address: Ipv4Addr::UNSPECIFIED.into(), ..on };
        assert!(open.check().is_err());
        assert!(start(&open, Arc::new(Fake::default())).is_err());
        assert!(WebConfig { certificate: "a.pem".into(), key: "b.pem".into(), ..open }.check().is_ok());
    }

    #[test]
    fn a_crowd_is_kept_outside() {
        let d = Arc::new(Doors::default());
        let at = |i: u8| SocketAddr::from(([10, 0, 0, i], 1));
        let one: Vec<_> = (0..20).filter_map(|_| d.enter(at(1))).collect();
        assert_eq!(one.len(), PER_ADDRESS);
        let many: Vec<_> = (2..100).filter_map(|i| d.enter(at(i))).collect();
        assert_eq!(one.len() + many.len(), MAX_CONNECTIONS);
        drop((one, many));
        assert!(d.0.lock().unwrap().is_empty() && d.enter(at(1)).is_some());
        let nets: Vec<_> = (0..50).filter_map(|i| d.enter((std::net::Ipv6Addr::new(0x2001, 0xdb8, 1, i, 0, 0, 0, 1), 1).into())).collect();
        assert_eq!(nets.len(), PER_ADDRESS);
    }

    #[test]
    fn over_a_real_connection() {
        let cfg = WebConfig { enabled: true, port: 0, ..Default::default() };
        let address = start(&cfg, Arc::new(Fake::default())).unwrap();
        let host = address.strip_prefix("http://").unwrap();
        let mut c = TcpStream::connect(host).unwrap();
        write!(c, "GET / HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
        let mut t = String::new();
        c.read_to_string(&mut t).unwrap();
        assert!(t.starts_with("HTTP/1.1 200 OK") && t.contains("Content-Security-Policy") && t.trim_end().ends_with("</html>"));
    }
}
