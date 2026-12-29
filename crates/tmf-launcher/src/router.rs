//! Whether friends on the internet can reach the server at home: asks the router for its address outside, lets it open
//! the port when the player says so, and closes it again. NAT-PMP (RFC 6886) and UPnP (WANIPConnection), sent to the
//! standard gateway only and to nobody else. What it answers comes from a stranger: size and time are limited, and it
//! can only ever name itself.

use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddrV4, TcpStream, UdpSocket};
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tmf_mp::addresses::is_public;
use tmf_mp::wait::{Patient, Timed};

const MAX_BYTES: usize = 256 << 10;
const HTTP: Duration = Duration::from_secs(3);
const SEARCH: Duration = Duration::from_secs(2);
/// The port closes by itself after this time should the launcher vanish; it is asked for again at half of it.
const LEASE_S: u32 = 3600;
/// UPnP: "OnlyPermanentLeasesSupported" and "ConflictInMappingEntry".
const ONLY_PERMANENT: u16 = 725;
const CONFLICT: u16 = 718;
/// "NoSuchEntryInArray".
const NO_SUCH: u16 = 714;
/// After a port could not be asked for again.
const AGAIN: Duration = Duration::from_secs(60);
const SERVICES: [&str; 3] = ["urn:schemas-upnp-org:service:WANIPConnection:2", "urn:schemas-upnp-org:service:WANIPConnection:1", "urn:schemas-upnp-org:service:WANPPPConnection:1"];

#[derive(Clone, Copy, Debug)]
pub struct Gateway {
    pub ip: Ipv4Addr,
    /// This computer, as the router knows it.
    pub own: Ipv4Addr,
    pmp_port: u16,
    ssdp_port: u16,
}

impl Gateway {
    pub fn new(ip: Ipv4Addr, own: Ipv4Addr) -> Gateway {
        Gateway { ip, own, pmp_port: 5351, ssdp_port: 1900 }
    }
}

// ---------------------------------------------------------------------------------------- NAT-PMP

/// `Err`: its result code, or `None` without an answer.
fn pmp(g: &Gateway, request: &[u8], bytes: usize) -> Result<Vec<u8>, Option<u16>> {
    let socket = UdpSocket::bind((g.own, 0)).and_then(|s| s.connect((g.ip, g.pmp_port)).map(|()| s));
    let mut socket = socket.and_then(|s| Patient::new(s, HTTP)).map_err(|_| None)?;
    for wait in [250, 500, 1000, 2000] {
        if socket.send(request).is_err_and(|e| e.kind() != ErrorKind::WouldBlock) {
            return Err(None);
        }
        socket.set_wait(Duration::from_millis(wait)).map_err(|_| None)?;
        let mut b = [0u8; 64];
        let Ok(n) = socket.recv(&mut b) else { continue };
        if n < 8 || b[0] != 0 || b[1] != request[1] | 128 {
            continue;
        }
        return match u16::from_be_bytes([b[2], b[3]]) {
            0 if n >= bytes => Ok(b[..n].to_vec()),
            0 => Err(None),
            code => Err(Some(code)),
        };
    }
    Err(None)
}

/// `lease`: 0 closes it. Returns the port outside and for how long.
fn pmp_map(g: &Gateway, port: u16, lease: u32) -> Result<(u16, u32), Option<u16>> {
    let mut r = vec![0, 1, 0, 0];
    r.extend(port.to_be_bytes());
    r.extend(if lease == 0 { 0 } else { port }.to_be_bytes());
    r.extend(lease.to_be_bytes());
    let a = pmp(g, &r, 16)?;
    Ok((u16::from_be_bytes([a[10], a[11]]), u32::from_be_bytes([a[12], a[13], a[14], a[15]])))
}

// ---------------------------------------------------------------------------------------- UPnP

fn left(end: Instant) -> Option<Duration> {
    end.checked_duration_since(Instant::now()).filter(|d| !d.is_zero())
}

/// Status and body. No redirects, and never longer than [`HTTP`], also when it trickles in.
fn http(to: SocketAddrV4, request: &str) -> Option<(u16, String)> {
    let end = Instant::now() + HTTP;
    let mut s = Timed::new(TcpStream::connect_timeout(&to.into(), HTTP).ok()?, end, HTTP).ok()?;
    s.write_all(request.as_bytes()).ok()?;
    let (mut all, mut b) = (Vec::new(), [0u8; 4096]);
    loop {
        left(end)?;
        match s.read(&mut b) {
            Ok(0) => break,
            Ok(n) => all.extend_from_slice(&b[..n]),
            // What is there may be all of it.
            Err(_) if !all.is_empty() => break,
            Err(_) => return None,
        }
        if all.len() > MAX_BYTES {
            return None;
        }
        if is_whole(&all) {
            break;
        }
    }
    split_answer(&all)
}

fn head_end(all: &[u8]) -> Option<usize> {
    all.windows(4).position(|w| w == b"\r\n\r\n")
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().filter_map(|l| l.split_once(':')).find(|(n, _)| n.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim())
}

fn is_whole(all: &[u8]) -> bool {
    let Some(at) = head_end(all) else { return false };
    let head = String::from_utf8_lossy(&all[..at]);
    header(&head, "content-length").and_then(|v| v.parse::<usize>().ok()).is_some_and(|n| all.len() - at - 4 >= n)
}

fn split_answer(all: &[u8]) -> Option<(u16, String)> {
    let at = head_end(all)?;
    let head = String::from_utf8_lossy(&all[..at]);
    let status = head.strip_prefix("HTTP/1.")?.split_whitespace().nth(1)?.parse().ok()?;
    let body = &all[at + 4..];
    let chunked = header(&head, "transfer-encoding").is_some_and(|v| v.eq_ignore_ascii_case("chunked"));
    let body = if chunked { unchunk(body) } else { body.to_vec() };
    Some((status, String::from_utf8_lossy(&body).into_owned()))
}

/// As far as it is well-formed.
fn unchunk(mut b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(eol) = b.windows(2).position(|w| w == b"\r\n") {
        let line = String::from_utf8_lossy(&b[..eol]);
        let size = usize::from_str_radix(line.split(';').next().unwrap_or_default().trim(), 16).unwrap_or(0);
        let rest = &b[eol + 2..];
        if size == 0 {
            break;
        }
        out.extend_from_slice(&rest[..size.min(rest.len())]);
        let Some(next) = size.checked_add(2).and_then(|n| rest.get(n..)) else { break };
        b = next;
    }
    out
}

fn tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let from = xml.find(&format!("<{name}>"))? + name.len() + 2;
    let len = xml[from..].find(&format!("</{name}>"))?;
    Some(xml[from..from + len].trim())
}

/// Address and path of an `http://` link; only on the router itself, and nothing that could end a line of a request.
fn on_router(url: &str, g: &Gateway) -> Option<(SocketAddrV4, String)> {
    let rest = url.strip_prefix("http://")?;
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let (ip, port) = host.split_once(':').unwrap_or((host, "80"));
    let to = SocketAddrV4::new(ip.parse().ok()?, port.parse().ok()?);
    let path = if path.is_empty() { "/" } else { path };
    (*to.ip() == g.ip && is_path(path)).then(|| (to, path.to_string()))
}

fn is_path(p: &str) -> bool {
    p.starts_with('/') && p.len() <= 512 && p.bytes().all(|b| b.is_ascii_graphic())
}

#[derive(Clone, Debug, PartialEq)]
struct Upnp {
    at: SocketAddrV4,
    path: String,
    service: &'static str,
}

impl Upnp {
    /// Asks the gateway itself instead of the whole network.
    fn find(g: &Gateway) -> Option<Upnp> {
        let mut s = Patient::new(UdpSocket::bind((g.own, 0)).ok()?, SEARCH).ok()?;
        for v in ["1", "2"] {
            let ask = format!("M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 1\r\nST: urn:schemas-upnp-org:device:InternetGatewayDevice:{v}\r\n\r\n");
            if s.send_to(ask.as_bytes(), (g.ip, g.ssdp_port)).is_err_and(|e| e.kind() != ErrorKind::WouldBlock) {
                return None;
            }
        }
        let end = Instant::now() + SEARCH;
        let mut b = [0u8; 2048];
        while let Some(d) = left(end) {
            s.set_wait(d).ok()?;
            let (n, from) = match s.recv_from(&mut b) {
                Ok(r) => r,
                // Windows reports a closed port this way; the second question may still be answered.
                Err(e) if matches!(e.kind(), ErrorKind::ConnectionReset | ErrorKind::WouldBlock) => continue,
                Err(_) => return None,
            };
            if from.ip() != IpAddr::V4(g.ip) {
                continue;
            }
            let answer = String::from_utf8_lossy(&b[..n]);
            if let Some(found) = header(&answer, "location").and_then(|l| on_router(l, g)).and_then(|(at, path)| Upnp::describe(at, &path, g)) {
                return Some(found);
            }
        }
        None
    }

    fn describe(at: SocketAddrV4, path: &str, g: &Gateway) -> Option<Upnp> {
        let (200, xml) = http(at, &format!("GET {path} HTTP/1.1\r\nHost: {at}\r\nConnection: close\r\n\r\n"))? else { return None };
        let blocks: Vec<&str> = xml.split("<service>").skip(1).filter_map(|b| b.split("</service>").next()).collect();
        SERVICES.iter().find_map(|service| {
            let url = blocks.iter().find(|b| tag(b, "serviceType") == Some(service)).and_then(|b| tag(b, "controlURL"))?;
            let (at, path) = match on_router(url, g) {
                Some(r) => r,
                None if url.contains("://") => return None,
                None => (at, if url.starts_with('/') { url.to_string() } else { format!("/{url}") }),
            };
            is_path(&path).then_some(Upnp { at, path, service })
        })
    }

    /// `Err`: the router's error code, or `None` without a proper answer.
    fn call(&self, action: &str, args: &[(&str, String)]) -> Result<String, Option<u16>> {
        let args: String = args.iter().map(|(n, v)| format!("<{n}>{v}</{n}>")).collect();
        let body = format!(
            "<?xml version=\"1.0\"?>\r\n<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:{action} xmlns:u=\"{}\">{args}</u:{action}></s:Body></s:Envelope>\r\n",
            self.service
        );
        let head = format!(
            "POST {} HTTP/1.1\r\nHost: {}\r\nContent-Type: text/xml; charset=\"utf-8\"\r\nSOAPAction: \"{}#{action}\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            self.path,
            self.at,
            self.service,
            body.len()
        );
        match http(self.at, &(head + &body)) {
            Some((200, xml)) if xml.contains(&format!("{action}Response")) => Ok(xml),
            Some((_, xml)) => Err(tag(&xml, "errorCode").and_then(|c| c.parse().ok())),
            None => Err(None),
        }
    }

    fn outside(&self) -> Option<Ipv4Addr> {
        tag(&self.call("GetExternalIPAddress", &[]).ok()?, "NewExternalIPAddress")?.parse().ok()
    }

    fn open(&self, own: Ipv4Addr, port: u16, lease: u32) -> Result<(), Option<u16>> {
        let args = [
            ("NewRemoteHost", String::new()),
            ("NewExternalPort", port.to_string()),
            ("NewProtocol", "UDP".into()),
            ("NewInternalPort", port.to_string()),
            ("NewInternalClient", own.to_string()),
            ("NewEnabled", "1".into()),
            ("NewPortMappingDescription", "OpenTMF".into()),
            ("NewLeaseDuration", lease.to_string()),
        ];
        self.call("AddPortMapping", &args).map(|_| ())
    }

    /// To whom it sends what comes in on this port; `Err` as in [`Upnp::call`].
    fn target(&self, port: u16) -> Result<(Ipv4Addr, u16), Option<u16>> {
        let xml = self.call("GetSpecificPortMappingEntry", &[("NewRemoteHost", String::new()), ("NewExternalPort", port.to_string()), ("NewProtocol", "UDP".into())])?;
        let to = tag(&xml, "NewInternalClient").and_then(|v| v.parse().ok()).zip(tag(&xml, "NewInternalPort").and_then(|v| v.parse().ok()));
        to.ok_or(None)
    }

    fn close(&self, port: u16) -> bool {
        self.call("DeletePortMapping", &[("NewRemoteHost", String::new()), ("NewExternalPort", port.to_string()), ("NewProtocol", "UDP".into())]).is_ok()
    }
}

// ---------------------------------------------------------------------------------------- both

#[derive(Clone, Debug, PartialEq)]
enum Way {
    Pmp,
    Upnp(Upnp),
}

/// The ways it can be spoken to, and its address outside.
fn ask(g: &Gateway) -> (Vec<Way>, Option<Ipv4Addr>) {
    let (mut ways, mut outside) = (Vec::new(), None);
    if let Ok(a) = pmp(g, &[0, 0], 12) {
        ways.push(Way::Pmp);
        outside = Some(Ipv4Addr::new(a[8], a[9], a[10], a[11]));
    }
    if let Some(u) = Upnp::find(g) {
        outside = outside.filter(|ip| !ip.is_unspecified()).or_else(|| u.outside());
        ways.push(Way::Upnp(u));
    }
    (ways, outside.filter(|ip| !ip.is_unspecified()))
}

/// An open port, and for how long.
struct Opened {
    way: Way,
    lease: u32,
}

impl Way {
    fn open(&self, g: &Gateway, port: u16) -> Result<Opened, Option<u16>> {
        let lease = match self {
            Way::Pmp => {
                let (outside, lease) = pmp_map(g, port, LEASE_S)?;
                if outside != port {
                    // The invitation names the server's own port.
                    self.close(g, port, true);
                    return Err(Some(CONFLICT));
                }
                lease.clamp(60, LEASE_S)
            }
            Way::Upnp(u) => match u.open(g.own, port, LEASE_S) {
                Ok(()) => LEASE_S,
                Err(Some(ONLY_PERMANENT)) => u.open(g.own, port, 0).map(|()| 0)?,
                Err(e) => return Err(e),
            },
        };
        Ok(Opened { way: self.clone(), lease })
    }

    /// Only what leads to this computer. `sure`: the router has said that it is ours; without that it has to say so now.
    fn close(&self, g: &Gateway, port: u16, sure: bool) -> bool {
        match self {
            // RFC 6886, 3.4: a computer can only delete its own.
            Way::Pmp => pmp_map(g, port, 0).is_ok(),
            Way::Upnp(u) => match u.target(port) {
                Ok(to) if to != (g.own, port) => true,
                Err(Some(NO_SUCH)) => true,
                Err(_) if !sure => false,
                _ => u.close(port),
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Port {
    #[default]
    Asking,
    /// No gateway, or it does not talk about ports.
    Silent,
    /// It can be asked to open the port.
    Closed,
    Opening,
    Open,
    /// `taken`: another computer has this port.
    Refused { taken: bool },
    /// Asked to open it, it said nothing: it may be open or not.
    Unanswered,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct News {
    pub port: Port,
    pub outside: Option<Ipv4Addr>,
}

/// The router while a server runs. A thread speaks with it, not the page.
pub struct Router {
    pub news: News,
    /// `None`: closed for good.
    open: Option<Sender<()>>,
    from: Receiver<News>,
    thread: Option<JoinHandle<()>>,
}

impl Router {
    /// Only asks; nothing is opened before [`Router::open`].
    pub fn new(gateway: Option<Gateway>, port: u16) -> Router {
        let (open, orders) = channel();
        let (tx, from) = channel();
        let thread = gateway.map(|g| std::thread::spawn(move || work(&g, port, &orders, &tx)));
        let port = if thread.is_some() { Port::Asking } else { Port::Silent };
        Router { news: News { port, outside: None }, open: Some(open), from, thread }
    }

    pub fn poll(&mut self) {
        if let Some(n) = self.from.try_iter().last() {
            self.news = n;
        }
    }

    pub fn open(&mut self) {
        if matches!(self.news.port, Port::Closed | Port::Refused { .. } | Port::Unanswered) && self.open.as_ref().is_some_and(|o| o.send(()).is_ok()) {
            self.news.port = Port::Opening;
        }
    }

    /// Closes the port if it was opened here; the thread has done so when it ends.
    pub fn close(mut self) -> Option<JoinHandle<()>> {
        self.open = None;
        self.thread.take()
    }
}

fn work(g: &Gateway, port: u16, orders: &Receiver<()>, tx: &Sender<News>) {
    let (ways, outside) = ask(g);
    let say = |port| tx.send(News { port, outside });
    if ways.is_empty() {
        _ = say(Port::Silent);
        return;
    }
    _ = say(Port::Closed);
    let mut open: Option<Opened> = None;
    // The router did not answer these: they may have opened it.
    let mut perhaps: Vec<&Way> = Vec::new();
    let mut failed = false;
    loop {
        let wait = match &open {
            Some(_) if failed => AGAIN,
            Some(o) if o.lease > 0 => Duration::from_secs(u64::from(o.lease / 2)),
            _ => Duration::from_secs(86_400),
        };
        match orders.recv_timeout(wait) {
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) if open.is_none() => continue,
            // Asked to open it, or it has to be asked for again.
            _ => {}
        }
        let (mut why, mut silent, mut now) = (None, false, None);
        for w in &ways {
            let mut r = w.open(g, port);
            if matches!(r, Err(None)) {
                r = w.open(g, port);
            }
            match r {
                Ok(o) => {
                    now = Some(o);
                    break;
                }
                Err(None) => {
                    silent = true;
                    perhaps.push(w);
                }
                Err(e) => why = why.max(e),
            }
        }
        failed = now.is_none();
        _ = say(match now {
            Some(_) => Port::Open,
            None if silent => Port::Unanswered,
            None => Port::Refused { taken: why == Some(CONFLICT) },
        });
        // An older one may still be there although it could not be renewed.
        open = now.or(open);
    }
    // Each twice: the answer may have been lost, and nobody else will close it.
    if let Some(o) = &open {
        let _ = o.way.close(g, port, true) || o.way.close(g, port, true);
    }
    perhaps.retain(|w| open.as_ref().is_none_or(|o| o.way != **w));
    perhaps.dedup();
    for w in perhaps {
        let _ = w.close(g, port, false) || w.close(g, port, false);
    }
}

// ---------------------------------------------------------------------------------------- what it means

/// Whether friends on the internet get in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// Somebody has come from there.
    Proven,
    /// This computer has an address on the internet itself.
    Direct(Ipv4Addr),
    Asking,
    CanOpen,
    Opening,
    Open(Option<Ipv4Addr>),
    /// The router has no address of its own on the internet: opening the port there does not help.
    Shared(Ipv4Addr),
    ByHand { taken: bool },
    NoAnswer,
}

impl Reach {
    pub fn of(n: &News, own: Option<Ipv4Addr>, visited: bool) -> Reach {
        if visited {
            return Reach::Proven;
        }
        if let Some(ip) = own.filter(|ip| is_public((*ip).into())) {
            return Reach::Direct(ip);
        }
        if let Some(ip) = n.outside.filter(|ip| !is_public((*ip).into())) {
            return Reach::Shared(ip);
        }
        match n.port {
            Port::Asking => Reach::Asking,
            Port::Closed => Reach::CanOpen,
            Port::Opening => Reach::Opening,
            Port::Open => Reach::Open(n.outside),
            Port::Silent => Reach::ByHand { taken: false },
            Port::Refused { taken } => Reach::ByHand { taken },
            Port::Unanswered => Reach::NoAnswer,
        }
    }
}

// ---------------------------------------------------------------------------------------- the firewall of Windows

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Firewall {
    Allowed,
    /// In some kinds of networks only.
    Partly,
    Blocked,
    /// Windows asks, or keeps everybody out without a word.
    NoRule,
    /// Another system, or it could not be read.
    Unknown,
}

/// `rules`: as Windows keeps them, "v2.31|Action=Block|Active=TRUE|Dir=In|Protocol=17|App=C:\\...|".
fn judge<'a>(rules: impl Iterator<Item = &'a str>, exe: &str) -> Firewall {
    let (mut yes, mut no) = (false, false);
    for rule in rules {
        let field = |name: &str| rule.split('|').filter_map(|f| f.split_once('=')).find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v);
        let here = field("App").is_some_and(|a| a.to_lowercase() == exe.to_lowercase());
        let on = field("Active").is_some_and(|a| a.eq_ignore_ascii_case("true")) && field("Dir").is_some_and(|d| d.eq_ignore_ascii_case("in"));
        if !here || !on || !field("Protocol").is_none_or(|p| p == "17") {
            continue;
        }
        match field("Action") {
            Some(a) if a.eq_ignore_ascii_case("block") => no = true,
            Some(a) if a.eq_ignore_ascii_case("allow") => yes = true,
            _ => {}
        }
    }
    match (yes, no) {
        (true, true) => Firewall::Partly,
        (true, false) => Firewall::Allowed,
        (false, true) => Firewall::Blocked,
        (false, false) => Firewall::NoRule,
    }
}

/// Only reads the rules.
#[cfg(windows)]
pub fn firewall(exe: &Path) -> Firewall {
    use tmf_shell::registry::{Hive, Registry, Value, WinRegistry};
    let reg = WinRegistry::with_roots("", r"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy");
    match reg.read_tree(Hive::Machine, "FirewallRules") {
        Ok(Some(t)) => judge(t.values.values().filter_map(|v| if let Value::Str(s) = v { Some(s.as_str()) } else { None }), &exe.to_string_lossy()),
        _ => Firewall::Unknown,
    }
}

#[cfg(not(windows))]
pub fn firewall(_: &Path) -> Firewall {
    Firewall::Unknown
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use super::*;

    const HOME: Ipv4Addr = Ipv4Addr::LOCALHOST;
    const OUTSIDE: &str = "93.184.215.14";

    #[derive(Clone, Copy, PartialEq)]
    enum Mood {
        Good,
        Refuses,
        Taken,
        Permanent,
        Garbage,
        /// Opens the port, but its answer to that is lost.
        Mute,
        /// The same, but the port belongs to another computer.
        Foreign,
        /// Sends a byte now and then, for ever.
        Trickles,
    }

    /// A router on this computer; it notes what it was told.
    struct Fake {
        g: Gateway,
        notes: Arc<Mutex<Vec<String>>>,
        end: Arc<AtomicBool>,
        /// Bound and silent, so that no other test gets these ports.
        _nobody: [UdpSocket; 2],
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            self.end.store(true, Ordering::Relaxed);
        }
    }

    impl Fake {
        fn notes(&self) -> Vec<String> {
            self.notes.lock().unwrap().clone()
        }

        fn udp(&self) -> Patient {
            Patient::new(UdpSocket::bind((HOME, 0)).unwrap(), Duration::from_millis(20)).unwrap()
        }

        /// Without `pmp` or `upnp` nobody answers on that port.
        fn new(pmp: Option<Mood>, upnp: Option<Mood>, outside: &str) -> Fake {
            let nobody = [(); 2].map(|()| UdpSocket::bind((HOME, 0)).unwrap());
            let [pmp_port, ssdp_port] = [0, 1].map(|i: usize| nobody[i].local_addr().unwrap().port());
            let mut f = Fake { g: Gateway { ip: HOME, own: HOME, pmp_port, ssdp_port }, notes: Arc::default(), end: Arc::default(), _nobody: nobody };
            if let Some(mood) = pmp {
                let s = f.udp();
                f.g.pmp_port = s.local_addr().unwrap().port();
                let (notes, end, ip) = (f.notes.clone(), f.end.clone(), outside.parse::<Ipv4Addr>().unwrap());
                std::thread::spawn(move || {
                    let mut b = [0u8; 64];
                    while !end.load(Ordering::Relaxed) {
                        let Ok((n, from)) = s.recv_from(&mut b) else { continue };
                        let mut a = vec![0, b[1] | 128, 0, 0, 0, 0, 0, 1];
                        match (mood, b[1]) {
                            (Mood::Garbage, _) => a = vec![7; 60],
                            (_, 0) => a.extend(ip.octets()),
                            _ => {
                                notes.lock().unwrap().push(format!("pmp {:?}", &b[4..n]));
                                if mood == Mood::Mute && b[8..12] != [0; 4] {
                                    continue;
                                }
                                if mood == Mood::Refuses {
                                    a[3] = 2;
                                }
                                let port = u16::from_be_bytes([b[4], b[5]]) + u16::from(mood == Mood::Taken);
                                a.extend(&b[4..6]);
                                a.extend(port.to_be_bytes());
                                a.extend(&b[8..12]);
                            }
                        }
                        let _ = s.send_to(&a, from);
                    }
                });
            }
            if let Some(mood) = upnp {
                let (s, web) = (f.udp(), TcpListener::bind((HOME, 0)).unwrap());
                f.g.ssdp_port = s.local_addr().unwrap().port();
                let at = web.local_addr().unwrap();
                let end = f.end.clone();
                std::thread::spawn(move || {
                    let mut b = [0u8; 1024];
                    while !end.load(Ordering::Relaxed) {
                        let Ok((_, from)) = s.recv_from(&mut b) else { continue };
                        let _ = s.send_to(format!("HTTP/1.1 200 OK\r\nLocation: http://{at}/desc.xml\r\n\r\n").as_bytes(), from);
                    }
                });
                let (notes, end, outside) = (f.notes.clone(), f.end.clone(), outside.to_string());
                web.set_nonblocking(true).unwrap();
                std::thread::spawn(move || {
                    while !end.load(Ordering::Relaxed) {
                        let Ok((mut c, _)) = web.accept() else {
                            std::thread::sleep(Duration::from_millis(5));
                            continue;
                        };
                        c.set_nonblocking(false).unwrap();
                        serve(&mut c, mood, &notes, &outside, &end);
                    }
                });
            }
            f
        }

        /// Until the router's news are `want`.
        fn wait(r: &mut Router, want: fn(Port) -> bool) -> News {
            let t = Instant::now();
            while !want(r.news.port) {
                assert!(t.elapsed() < Duration::from_secs(20), "{:?}", r.news);
                r.poll();
                std::thread::sleep(Duration::from_millis(5));
            }
            r.news
        }
    }

    fn serve(c: &mut TcpStream, mood: Mood, notes: &Mutex<Vec<String>>, outside: &str, end: &AtomicBool) {
        c.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let (mut all, mut b) = (Vec::new(), [0u8; 4096]);
        while !(all.starts_with(b"GET") && head_end(&all).is_some() || is_whole(&all)) {
            match c.read(&mut b) {
                Ok(n) if n > 0 => all.extend_from_slice(&b[..n]),
                _ => return,
            }
        }
        let ask = String::from_utf8_lossy(&all).into_owned();
        let (mut status, mut body): (u16, String);
        if mood == Mood::Garbage {
            (status, body) = (200, "<service><serviceType>\u{0}<<<".repeat(50));
        } else if mood == Mood::Trickles {
            let _ = c.write_all(b"HTTP/1.1 200 OK\r\nX: ");
            while !end.load(Ordering::Relaxed) && c.write_all(b"a").is_ok() {
                std::thread::sleep(Duration::from_millis(50));
            }
            return;
        } else if ask.starts_with("GET") {
            status = 200;
            body = format!("<root><service><serviceType>urn:other</serviceType><controlURL>/no</controlURL></service><service><serviceType>{}</serviceType><controlURL>/ctl</controlURL></service></root>", SERVICES[1]);
        } else {
            let action = header(&ask, "soapaction").unwrap().trim_matches('"').split_once('#').unwrap().1.to_string();
            let v = |n: &str| tag(&ask, n).unwrap_or_default().to_string();
            if !action.starts_with("Get") {
                notes.lock().unwrap().push(format!("{action} {} {} {} {}", v("NewExternalPort"), v("NewProtocol"), v("NewInternalClient"), v("NewLeaseDuration")).trim().to_string());
            }
            if matches!(mood, Mood::Mute | Mood::Foreign) && action == "AddPortMapping" {
                return;
            }
            let open = notes.lock().unwrap().last().is_some_and(|n| n.starts_with("Add"));
            let code = match mood {
                _ if action == "GetSpecificPortMappingEntry" && !open => NO_SUCH,
                Mood::Refuses if action == "AddPortMapping" => 606,
                Mood::Taken if action == "AddPortMapping" => CONFLICT,
                Mood::Permanent if v("NewLeaseDuration") == "3600" => ONLY_PERMANENT,
                _ => 0,
            };
            let client = if mood == Mood::Foreign { "192.168.1.9" } else { "127.0.0.1" };
            status = 200;
            body = format!("<u:{action}Response><NewExternalIPAddress>{outside}</NewExternalIPAddress><NewInternalClient>{client}</NewInternalClient><NewInternalPort>23600</NewInternalPort></u:{action}Response>");
            if code != 0 {
                (status, body) = (500, format!("<UPnPError><errorCode>{code}</errorCode></UPnPError>"));
            }
        }
        // In pieces, as many routers do.
        let _ = c.write_all(format!("HTTP/1.1 {status} X\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n", body.len()).as_bytes());
    }

    fn settled(p: Port) -> bool {
        !matches!(p, Port::Asking | Port::Opening)
    }

    #[test]
    fn the_port_is_opened_when_asked_to_and_closed_at_the_end() {
        for (pmp, upnp) in [(Some(Mood::Good), None), (None, Some(Mood::Good)), (None, Some(Mood::Permanent)), (Some(Mood::Refuses), Some(Mood::Good))] {
            let f = Fake::new(pmp, upnp, OUTSIDE);
            let mut r = Router::new(Some(f.g), 23600);
            let n = Fake::wait(&mut r, settled);
            assert_eq!(n, News { port: Port::Closed, outside: OUTSIDE.parse().ok() });
            assert!(f.notes().is_empty(), "nothing is opened without a click");
            r.open();
            let t = Instant::now();
            assert_eq!(Fake::wait(&mut r, settled).port, Port::Open, "NAT-PMP {}, UPnP {}, {:?}, {:?}", pmp.is_some(), upnp.is_some(), t.elapsed(), f.notes());
            r.close().unwrap().join().unwrap();
            let last = f.notes().pop().unwrap();
            if upnp.is_some() {
                assert!(f.notes().iter().any(|n| n.starts_with("AddPortMapping 23600 UDP 127.0.0.1")));
                assert_eq!(last, "DeletePortMapping 23600 UDP", "{:?}", f.notes());
            } else {
                assert_eq!(last, format!("pmp {:?}", [92u8, 48, 0, 0, 0, 0, 0, 0]), "port 23600, no time");
            }
        }
    }

    #[test]
    fn a_router_that_refuses_is_not_asked_to_close_anything() {
        for (mood, taken) in [(Mood::Refuses, false), (Mood::Taken, true)] {
            let f = Fake::new(None, Some(mood), OUTSIDE);
            let mut r = Router::new(Some(f.g), 23600);
            Fake::wait(&mut r, settled);
            r.open();
            assert_eq!(Fake::wait(&mut r, settled).port, Port::Refused { taken });
            r.close().unwrap().join().unwrap();
            assert!(!f.notes().iter().any(|n| n.starts_with("Delete")));
        }
        // Another port than the one in the invitation is of no use, and is given back.
        let f = Fake::new(Some(Mood::Taken), None, OUTSIDE);
        let mut r = Router::new(Some(f.g), 23600);
        Fake::wait(&mut r, settled);
        r.open();
        assert_eq!(Fake::wait(&mut r, settled).port, Port::Refused { taken: true }, "{:?}", f.notes());
        assert_eq!(f.notes().len(), 2, "{:?}", f.notes());
    }

    #[test]
    fn a_port_does_not_stay_open_because_an_answer_was_lost() {
        for (pmp, upnp, end) in [(None, Some(Mood::Mute), "DeletePortMapping 23600 UDP"), (Some(Mood::Mute), None, "pmp [92, 48, 0, 0, 0, 0, 0, 0]"), (None, Some(Mood::Foreign), "AddPortMapping 23600 UDP 127.0.0.1 3600")] {
            let f = Fake::new(pmp, upnp, OUTSIDE);
            let mut r = Router::new(Some(f.g), 23600);
            Fake::wait(&mut r, settled);
            r.open();
            let n = Fake::wait(&mut r, settled);
            assert_eq!((n.port, Reach::of(&n, None, false)), (Port::Unanswered, Reach::NoAnswer));
            r.close().unwrap().join().unwrap();
            assert_eq!(f.notes().last().unwrap(), end, "{:?}", f.notes());
        }
    }

    #[test]
    fn silence_garbage_and_endless_answers_end_in_time() {
        for (pmp, upnp) in [(None, None), (Some(Mood::Garbage), Some(Mood::Garbage)), (None, Some(Mood::Trickles))] {
            let f = Fake::new(pmp, upnp, OUTSIDE);
            let t = Instant::now();
            let mut r = Router::new(Some(f.g), 23600);
            assert_eq!(Fake::wait(&mut r, settled), News { port: Port::Silent, outside: None });
            assert!(t.elapsed() < Duration::from_secs(15), "{:?}", t.elapsed());
        }
        assert_eq!(Router::new(None, 1).news.port, Port::Silent);
    }

    #[test]
    fn a_router_behind_the_providers_router_is_told_apart() {
        for outside in ["100.72.1.2", "192.168.0.5", "10.1.1.1"] {
            let f = Fake::new(Some(Mood::Good), None, outside);
            let mut r = Router::new(Some(f.g), 23600);
            let n = Fake::wait(&mut r, settled);
            assert_eq!(Reach::of(&n, Some(Ipv4Addr::new(192, 168, 1, 2)), false), Reach::Shared(outside.parse().unwrap()));
        }
    }

    #[test]
    fn only_a_visitor_from_outside_proves_it() {
        let home = Some(Ipv4Addr::new(192, 168, 1, 2));
        let (public, n) = (OUTSIDE.parse().ok(), |port, outside| News { port, outside });
        assert_eq!(Reach::of(&n(Port::Open, public), home, false), Reach::Open(public));
        assert_eq!(Reach::of(&n(Port::Silent, None), home, true), Reach::Proven);
        assert_eq!(Reach::of(&n(Port::Closed, public), home, false), Reach::CanOpen);
        assert_eq!(Reach::of(&n(Port::Refused { taken: true }, public), home, false), Reach::ByHand { taken: true });
        assert_eq!(Reach::of(&n(Port::Asking, None), public, false), Reach::Direct(public.unwrap()));
    }

    #[test]
    fn a_router_cannot_send_the_launcher_elsewhere() {
        let g = Gateway::new(Ipv4Addr::new(192, 168, 1, 1), Ipv4Addr::new(192, 168, 1, 2));
        assert_eq!(on_router("http://192.168.1.1:49000/igd.xml", &g).unwrap().1, "/igd.xml");
        assert_eq!(on_router("http://192.168.1.1", &g).unwrap().0.port(), 80);
        for bad in ["http://192.168.1.2/x", "http://example.org/x", "https://192.168.1.1/x", "http://192.168.1.1@example.org/", "http://192.168.1.1/a b", "http://192.168.1.1/a\r\nX: y", "http://192.168.1.1:99999/", "ftp://192.168.1.1/"] {
            assert_eq!(on_router(bad, &g), None, "{bad}");
        }
    }

    #[test]
    fn broken_pieces_do_no_harm() {
        assert_eq!(unchunk(b"3\r\nabc\r\n2;x=1\r\nde\r\n0\r\n\r\n"), b"abcde");
        assert_eq!(unchunk(b"ffffffffffffffff\r\nabc"), b"abc");
        assert_eq!(unchunk(b"zz\r\nabc"), b"");
        assert_eq!(split_answer(b"HTTP/1.1 \r\n\r\n"), None);
        assert_eq!(split_answer(b"nonsense"), None);
    }

    #[test]
    fn rules_of_the_firewall() {
        let exe = r"C:\Games\OpenTMF\opentmf-server.exe";
        let rule = |action: &str, more: &str| format!(r"v2.31|Action={action}|Active=TRUE|Dir=In|Protocol=17|Profile=Public|App=c:\games\opentmf\OPENTMF-SERVER.exe|Name=x|{more}");
        let judge = |r: &[String]| judge(r.iter().map(String::as_str), exe);
        assert_eq!(judge(&[]), Firewall::NoRule);
        assert_eq!(judge(&[rule("Block", "")]), Firewall::Blocked);
        assert_eq!(judge(&[rule("Allow", "")]), Firewall::Allowed);
        assert_eq!(judge(&[rule("Allow", ""), rule("Block", "")]), Firewall::Partly);
        let not = [("Active=TRUE", "Active=FALSE"), ("Dir=In", "Dir=Out"), ("Protocol=17", "Protocol=6"), ("SERVER", "client")];
        for (a, b) in not {
            assert_eq!(judge(&[rule("Block", "").replace(a, b)]), Firewall::NoRule, "{b}");
        }
    }
}
