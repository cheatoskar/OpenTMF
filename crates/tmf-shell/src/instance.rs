//! `/singleinst` (docs/PLUGIN-API.md 13.2): a second start with a file hands it to the running client and exits.
//! The running client listens on 127.0.0.1 (port chosen by the system) and announces port, process id and a random
//! token in `<data>/client.instance`; only a sender that read that file (same user) knows the token.

use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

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
    let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
    let msg = serde_json::json!({ "token": tok, "file": h.file.to_string_lossy(), "live": h.live });
    if writeln!(s, "{msg}").is_err() {
        return false;
    }
    let mut answer = String::new();
    BufReader::new(&s).read_line(&mut answer).is_ok() && answer.trim() == "ok"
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
            let _ = s.set_nonblocking(false);
            let _ = s.set_read_timeout(Some(Duration::from_millis(500)));
            let mut line = String::new();
            if BufReader::new(&s).take_line(&mut line).is_err() {
                continue;
            }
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

trait TakeLine {
    fn take_line(&mut self, out: &mut String) -> std::io::Result<usize>;
}

impl<R: std::io::Read> TakeLine for BufReader<R> {
    /// One line of at most 64 KiB.
    fn take_line(&mut self, out: &mut String) -> std::io::Result<usize> {
        use std::io::Read;
        self.by_ref().take(64 << 10).read_line(out)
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
