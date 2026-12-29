//! `/singleinst` (docs/PLUGIN-API.md 13.2): a second start with a file hands it to the running client and exits.
//! The running client listens on 127.0.0.1 (port chosen by the system) and announces port, process id and a random
//! token in `<data>/client.instance`; only a sender that read that file (same user) knows the token.

use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// What a second start hands over.
#[derive(Clone, Debug, PartialEq)]
pub struct Handoff {
    pub file: PathBuf,
    /// Drive the replay's track against it (`--race-against`) instead of watching it.
    pub live: bool,
}

pub fn instance_file(data_dir: &Path) -> PathBuf {
    data_dir.join("client.instance")
}

fn token() -> String {
    use std::hash::{BuildHasher, Hasher};
    // RandomState is seeded from the system's random source per instance.
    let mut parts = [0u64; 2];
    for (i, p) in parts.iter_mut().enumerate() {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(i as u64 ^ u64::from(std::process::id()));
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
        *p = h.finish();
    }
    format!("{:016x}{:016x}", parts[0], parts[1])
}

/// Sends `h` to a running client. `false` when none answers (then this start opens the file itself).
pub fn forward(data_dir: &Path, h: &Handoff) -> bool {
    let Ok(text) = std::fs::read_to_string(instance_file(data_dir)) else { return false };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { return false };
    let (Some(port), Some(tok)) = (v.get("port").and_then(|p| p.as_u64()), v.get("token").and_then(|t| t.as_str())) else {
        return false;
    };
    let Ok(port) = u16::try_from(port) else { return false };
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_millis(500)) else { return false };
    let msg = serde_json::json!({ "token": tok, "file": h.file.to_string_lossy(), "live": h.live });
    if writeln!(s, "{msg}").is_err() {
        return false;
    }
    line(&s, Duration::from_secs(3)).is_some_and(|answer| answer.trim() == "ok")
}

/// One line of at most 64 KiB, or what is there when the other side closes; `None` when it takes too long.
/// Not by a read timeout, see tmf-mp's `wait.rs`: on Windows that can write over the stack later.
fn line(mut s: &TcpStream, longest: Duration) -> Option<String> {
    s.set_nonblocking(true).ok()?;
    let end = Instant::now() + longest;
    let (mut all, mut b) = (Vec::new(), [0; 1024]);
    while !all.contains(&b'\n') && all.len() < 64 << 10 {
        match s.read(&mut b) {
            Ok(0) => break,
            Ok(n) => all.extend_from_slice(&b[..n]),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) if e.kind() == ErrorKind::WouldBlock && Instant::now() < end => std::thread::sleep(Duration::from_millis(2)),
            Err(_) => return None,
        }
    }
    s.set_nonblocking(false).ok()?;
    String::from_utf8(all).ok()
}

/// The running client's end.
pub struct Listener {
    listener: TcpListener,
    token: String,
    file: PathBuf,
}

impl Listener {
    /// Starts listening and writes `<data>/client.instance`. The last started client wins.
    pub fn start(data_dir: &Path) -> std::io::Result<Listener> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let token = token();
        let file = instance_file(data_dir);
        std::fs::create_dir_all(data_dir)?;
        let tmp = file.with_extension("instance.tmp");
        std::fs::write(&tmp, serde_json::json!({ "port": port, "pid": std::process::id(), "token": token }).to_string())?;
        std::fs::rename(&tmp, &file)?;
        Ok(Listener { listener, token, file })
    }

    /// Hand-overs that arrived since the last call (non-blocking).
    pub fn poll(&self) -> Vec<Handoff> {
        let mut out = Vec::new();
        while let Ok((s, peer)) = self.listener.accept() {
            if !peer.ip().is_loopback() {
                continue;
            }
            let Some(line) = line(&s, Duration::from_millis(500)) else { continue };
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
            if v.get("token").and_then(|t| t.as_str()) != Some(self.token.as_str()) {
                continue;
            }
            let Some(file) = v.get("file").and_then(|f| f.as_str()).filter(|f| !f.is_empty()) else { continue };
            out.push(Handoff { file: PathBuf::from(file), live: v.get("live").and_then(|l| l.as_bool()).unwrap_or(false) });
            let _ = (&s).write_all(b"ok\n");
        }
        out
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // Only our own announcement: a later client may have replaced it.
        if std::fs::read_to_string(&self.file).is_ok_and(|t| t.contains(&self.token)) {
            let _ = std::fs::remove_file(&self.file);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hands_a_file_to_the_running_instance() {
        let dir = std::env::temp_dir().join(format!("tmf-instance-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let l = Listener::start(&dir).unwrap();
        let h = Handoff { file: PathBuf::from("C:/Maps/A01.Challenge.Gbx"), live: false };
        let sender = {
            let dir = dir.clone();
            let h = h.clone();
            std::thread::spawn(move || forward(&dir, &h))
        };
        let mut got = Vec::new();
        for _ in 0..200 {
            got.extend(l.poll());
            if !got.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(sender.join().unwrap(), "sender saw ok");
        assert_eq!(got, vec![h]);
        // A wrong token is ignored.
        std::fs::write(instance_file(&dir), std::fs::read_to_string(instance_file(&dir)).unwrap().replace(&l.token, "bad")).unwrap();
        let t = std::thread::spawn({
            let dir = dir.clone();
            move || forward(&dir, &Handoff { file: "x".into(), live: false })
        });
        for _ in 0..50 {
            assert!(l.poll().is_empty());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!t.join().unwrap());
        drop(l);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
