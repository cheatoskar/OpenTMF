//! The launcher writes requests to the server's standard input and reads one reply for each from its standard output,
//! JSON, one per line. A track follows its line `{"upload": name, "size": n}` as n plain bytes. The server's log goes to
//! standard error.

use crate::Link;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, Read, Write};
use tmf_mp::admin::{Admin, MAX_JSON, MAX_UPLOAD, Refusal, Reply, Request, Role};

const PART: usize = 64 << 10;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Upload {
    upload: String,
    size: usize,
}

/// `None` at the end of the stream.
fn read_line(from: &mut impl BufRead) -> Result<Option<Vec<u8>>, String> {
    let mut line = Vec::new();
    from.by_ref().take(MAX_JSON as u64 + 1).read_until(b'\n', &mut line).map_err(|e| e.to_string())?;
    match line.last() {
        None => Ok(None),
        Some(b'\n') => {
            line.pop();
            Ok(Some(line))
        }
        Some(_) if line.len() > MAX_JSON => Err("the line is too long".into()),
        Some(_) => Err("the line has no end".into()),
    }
}

fn write_line(to: &mut impl Write, line: &[u8]) -> std::io::Result<()> {
    to.write_all(line)?;
    to.write_all(b"\n")?;
    to.flush()
}

/// Serves the parent process, which is the owner, until it closes the stream, asks for the stop or breaks the format.
/// The server has to end in every case: nobody else could stop it.
pub fn serve(mut from: impl BufRead, mut to: impl Write, admin: &dyn Admin) {
    while let Ok(Some(line)) = read_line(&mut from) {
        let mut stop = false;
        let reply = if let Ok(u) = serde_json::from_slice::<Upload>(&line) {
            if u.size > MAX_UPLOAD {
                return;
            }
            let mut bytes = Vec::new();
            match from.by_ref().take(u.size as u64).read_to_end(&mut bytes) {
                Ok(n) if n == u.size => admin.upload(Role::Owner, &u.upload, bytes),
                _ => return,
            }
        } else {
            match Request::from_json(&line) {
                Ok(r) => {
                    stop = r == Request::Stop;
                    admin.handle(Role::Owner, r)
                }
                Err(e) => Reply::error(Refusal::Request, e),
            }
        };
        if write_line(&mut to, &reply.to_json()).is_err() || stop {
            return;
        }
    }
}

/// The launcher's end.
pub struct Lines<R, W> {
    from: R,
    to: W,
}

impl<R: BufRead + Send, W: Write + Send> Lines<R, W> {
    pub fn new(from: R, to: W) -> Self {
        Lines { from, to }
    }

    fn reply(&mut self) -> Result<Reply, String> {
        let line = read_line(&mut self.from)?.ok_or("the server has ended")?;
        Reply::from_json(&line).map_err(|e| format!("reply not understood: {e}"))
    }
}

impl<R: BufRead + Send, W: Write + Send> Link for Lines<R, W> {
    fn call(&mut self, request: &Request) -> Result<Reply, String> {
        write_line(&mut self.to, &request.to_json()).map_err(|e| e.to_string())?;
        self.reply()
    }

    fn upload(&mut self, name: &str, bytes: &[u8], step: &mut dyn FnMut(usize)) -> Result<Reply, String> {
        if bytes.len() > MAX_UPLOAD {
            return Ok(Reply::error(Refusal::Limit, format!("larger than {} MB", MAX_UPLOAD >> 20)));
        }
        let head = serde_json::to_vec(&Upload { upload: name.into(), size: bytes.len() }).map_err(|e| e.to_string())?;
        write_line(&mut self.to, &head).map_err(|e| e.to_string())?;
        let mut sent = 0;
        for part in bytes.chunks(PART) {
            self.to.write_all(part).map_err(|e| e.to_string())?;
            sent += part.len();
            step(sent);
        }
        self.to.flush().map_err(|e| e.to_string())?;
        self.reply()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufReader;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Echo(Mutex<Vec<(String, Vec<u8>)>>);

    impl Admin for Echo {
        fn handle(&self, role: Role, r: Request) -> Reply {
            assert_eq!(role, Role::Owner);
            if r == Request::Next { Reply::error(Refusal::Value, "a\nb") } else { Reply::Done }
        }
        fn upload(&self, _: Role, name: &str, bytes: Vec<u8>) -> Reply {
            self.0.lock().unwrap().push((name.into(), bytes));
            Reply::Done
        }
        fn check_code(&self, _: &str) -> bool {
            false
        }
    }

    fn talk(input: &[u8]) -> Vec<Reply> {
        let mut out = Vec::new();
        serve(BufReader::new(input), &mut out, &Echo::default());
        out.split(|b| *b == b'\n').filter(|l| !l.is_empty()).map(|l| Reply::from_json(l).unwrap()).collect()
    }

    #[test]
    fn one_reply_for_each_line_until_the_stop() {
        let a = talk(b"{\"do\":\"status\"}\nnonsense\n{\"do\":\"next\"}\n{\"do\":\"stop\"}\n{\"do\":\"status\"}\n");
        assert_eq!((a.len(), &a[0], &a[2]), (4, &Reply::Done, &Reply::error(Refusal::Value, "a\nb")));
        assert!(matches!(&a[1], Reply::Error { why: Refusal::Request, .. }));
    }

    #[test]
    fn it_ends_when_the_launcher_is_gone_or_floods_it() {
        assert!(talk(b"").is_empty());
        assert!(talk(b"{\"do\":\"status\"}").is_empty(), "half a line");
        assert!(talk(&vec![b'x'; MAX_JSON + 5]).is_empty());
        assert!(talk(b"{\"upload\":\"a\",\"size\":99999999999}\n").is_empty());
        assert!(talk(b"{\"upload\":\"a\",\"size\":5}\nabc").is_empty(), "half a track");
    }

    #[test]
    fn a_track_travels_whole_and_the_next_line_is_read_again() {
        let track: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let (mut sent, mut steps) = (Vec::new(), Vec::new());
        let mut l = Lines::new(BufReader::new(&b"{\"is\":\"done\"}\n{\"is\":\"done\"}\n"[..]), &mut sent);
        assert_eq!(l.upload("t.Challenge.Gbx", &track, &mut |n| steps.push(n)), Ok(Reply::Done));
        assert_eq!(l.call(&Request::Next), Ok(Reply::Done));
        assert!(l.call(&Request::Next).unwrap_err().contains("ended"));
        assert_eq!(steps.last(), Some(&track.len()));
        let echo = Echo::default();
        let mut out = Vec::new();
        serve(BufReader::new(&sent[..]), &mut out, &echo);
        assert_eq!(*echo.0.lock().unwrap(), [("t.Challenge.Gbx".to_string(), track)]);
        assert_eq!(out.iter().filter(|b| **b == b'\n').count(), 3);
    }
}
