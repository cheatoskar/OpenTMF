//! As much of HTTP/1.1 as the page needs: one request per connection, fixed limits, nothing guessed. What does not fit
//! is refused, so there is no second way to read a request.

use std::io::{ErrorKind, Read, Write};

const MAX_HEAD: usize = 16 << 10;
const MAX_HEADERS: usize = 64;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Method {
    Get,
    Post,
}

/// Status line of a refusal.
pub type Refused = (u16, &'static str);

#[derive(Debug)]
pub struct Head {
    pub method: Method,
    pub path: String,
    pub query: String,
    headers: Vec<(String, String)>,
    /// Start of the body, read together with the head.
    rest: Vec<u8>,
}

impl Head {
    /// `Ok(None)`: the other side closed or said nothing in time.
    pub fn read(from: &mut impl Read) -> Result<Option<Head>, Refused> {
        let mut buf = Vec::new();
        let mut part = [0u8; 2048];
        let end = loop {
            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break i;
            }
            if buf.len() > MAX_HEAD {
                return Err((431, "Request Header Fields Too Large"));
            }
            match from.read(&mut part) {
                Ok(0) => return Ok(None),
                Ok(n) => buf.extend_from_slice(&part[..n]),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => return Ok(None),
            }
        };
        let rest = buf.split_off(end + 4);
        buf.truncate(end);
        Head::parse(&buf, rest).map(Some).ok_or((400, "Bad Request"))
    }

    fn parse(head: &[u8], rest: Vec<u8>) -> Option<Head> {
        let text = std::str::from_utf8(head).ok()?;
        if text.bytes().any(|b| b == 0) || text.replace("\r\n", "").contains(['\r', '\n']) {
            return None;
        }
        let mut lines = text.split("\r\n");
        let mut first = lines.next()?.split(' ');
        let method = match first.next()? {
            "GET" => Method::Get,
            "POST" => Method::Post,
            _ => return None,
        };
        let target = first.next()?;
        if !matches!(first.next()?, "HTTP/1.1" | "HTTP/1.0") || first.next().is_some() || !target.starts_with('/') || !target.is_ascii() {
            return None;
        }
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let mut headers: Vec<(String, String)> = Vec::new();
        for l in lines {
            let (name, value) = l.split_once(':')?;
            if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') || headers.len() >= MAX_HEADERS {
                return None;
            }
            let name = name.to_ascii_lowercase();
            // Twice the same of these would let two readers disagree.
            if ["host", "content-length", "origin", "cookie", super::TOKEN_HEADER].contains(&name.as_str()) && headers.iter().any(|(n, _)| *n == name) {
                return None;
            }
            headers.push((name, value.trim().to_string()));
        }
        Some(Head { method, path: path.into(), query: query.into(), headers, rest })
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    pub fn cookie(&self, name: &str) -> Option<&str> {
        self.header("cookie")?.split(';').filter_map(|c| c.trim().split_once('=')).find(|(n, _)| *n == name).map(|(_, v)| v)
    }

    /// A value of the query with %XX and + undone.
    pub fn query(&self, name: &str) -> Option<String> {
        let raw = self.query.split('&').filter_map(|p| p.split_once('=')).find(|(n, _)| *n == name)?.1;
        let mut out = Vec::new();
        let mut bytes = raw.bytes();
        while let Some(b) = bytes.next() {
            out.push(match b {
                b'+' => b' ',
                b'%' => {
                    let hex = [bytes.next()?, bytes.next()?];
                    u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?
                }
                b => b,
            });
        }
        String::from_utf8(out).ok()
    }

    /// The body, which has to say its length and stay below `most`.
    pub fn body(&mut self, from: &mut impl Read, most: usize) -> Result<Vec<u8>, Refused> {
        if self.header("transfer-encoding").is_some() {
            return Err((411, "Length Required"));
        }
        let digits = self.header("content-length").filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()));
        let size: usize = digits.ok_or((411, "Length Required"))?.parse().map_err(|_| (413, "Content Too Large"))?;
        if size > most {
            return Err((413, "Content Too Large"));
        }
        let mut body = std::mem::take(&mut self.rest);
        body.truncate(size);
        let missing = (size - body.len()) as u64;
        match from.take(missing).read_to_end(&mut body) {
            Ok(_) if body.len() == size => Ok(body),
            _ => Err((408, "Request Timeout")),
        }
    }
}

pub struct Answer {
    pub status: (u16, &'static str),
    pub kind: &'static str,
    pub body: Vec<u8>,
    pub cookie: Option<String>,
}

impl Answer {
    pub fn new(kind: &'static str, body: impl Into<Vec<u8>>) -> Answer {
        Answer { status: (200, "OK"), kind, body: body.into(), cookie: None }
    }

    pub fn json(body: impl Into<Vec<u8>>) -> Answer {
        Answer::new("application/json", body)
    }

    pub fn refused(status: Refused) -> Answer {
        Answer { status, ..Answer::new("text/plain; charset=utf-8", status.1) }
    }

    pub fn write(&self, to: &mut impl Write, secure: bool) -> std::io::Result<()> {
        let mut head = format!("HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n", self.status.0, self.status.1, self.kind, self.body.len());
        head.push_str(
            "Connection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\n\
             Referrer-Policy: no-referrer\r\nCross-Origin-Opener-Policy: same-origin\r\nCross-Origin-Resource-Policy: same-origin\r\n\
             Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self'; \
             base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n",
        );
        if secure {
            head.push_str("Strict-Transport-Security: max-age=31536000\r\n");
        }
        if let Some(c) = &self.cookie {
            head.push_str(&format!("Set-Cookie: {c}\r\n"));
        }
        head.push_str("\r\n");
        to.write_all(head.as_bytes())?;
        to.write_all(&self.body)?;
        to.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<Option<Head>, Refused> {
        Head::read(&mut text.as_bytes())
    }

    #[test]
    fn a_request_is_read_once_and_the_body_by_its_length() {
        let text = "POST /upload?name=a%20b%C3%A9+c&x=1 HTTP/1.1\r\nHost: localhost:1\r\nCookie: a=1; b=2=3\r\nContent-Length: 4\r\n\r\nabcdEXTRA";
        let mut h = read(text).unwrap().unwrap();
        assert_eq!((h.method, h.path.as_str(), h.query("name").as_deref()), (Method::Post, "/upload", Some("a bé c")));
        assert_eq!((h.header("host"), h.cookie("b"), h.cookie("c")), (Some("localhost:1"), Some("2=3"), None));
        assert_eq!(h.body(&mut &b""[..], 10).unwrap(), b"abcd");
    }

    #[test]
    fn the_body_has_limits() {
        let with = |l: &str| read(&format!("POST / HTTP/1.1\r\n{l}\r\n\r\nab")).unwrap().unwrap();
        assert_eq!(with("Content-Length: 11").body(&mut &b""[..], 10).unwrap_err().0, 413);
        assert_eq!(with("Content-Length: 99999999999999999999999").body(&mut &b""[..], 10).unwrap_err().0, 413);
        assert_eq!(with("Content-Length: +2").body(&mut &b""[..], 10).unwrap_err().0, 411);
        assert_eq!(with("X: 1").body(&mut &b""[..], 10).unwrap_err().0, 411);
        assert_eq!(with("Transfer-Encoding: chunked").body(&mut &b""[..], 10).unwrap_err().0, 411);
        assert_eq!(with("Content-Length: 5").body(&mut &b"c"[..], 10).unwrap_err().0, 408);
        assert_eq!(with("Content-Length: 4").body(&mut &b"cd"[..], 10).unwrap(), b"abcd");
    }

    #[test]
    fn what_is_not_clear_is_refused() {
        let bad = [
            "PUT / HTTP/1.1\r\n\r\n",
            "GET http://x/ HTTP/1.1\r\n\r\n",
            "GET / HTTP/2\r\n\r\n",
            "GET /  HTTP/1.1\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: a\r\nHost: b\r\n\r\n",
            "GET / HTTP/1.1\r\nContent-Length: 1\r\ncontent-length: 2\r\n\r\n",
            "GET / HTTP/1.1\r\nHost : a\r\n\r\n",
            "GET / HTTP/1.1\r\n folded\r\n\r\n",
            "GET / HTTP/1.1\r\nA: b\nC: d\r\n\r\n",
        ];
        for b in bad {
            assert_eq!(read(b).unwrap_err().0, 400, "{b:?}");
        }
        assert!(read("GET / HTTP/1.1\r\n").unwrap().is_none(), "closed too early");
        assert_eq!(read(&"x".repeat(MAX_HEAD * 2)).unwrap_err().0, 431);
        assert!(read("GET /?name=%zz HTTP/1.1\r\n\r\n").unwrap().unwrap().query("name").is_none());
    }

    #[test]
    fn every_answer_carries_the_protections() {
        let mut out = Vec::new();
        Answer { cookie: Some("a=b".into()), ..Answer::json("{}") }.write(&mut out, true).unwrap();
        let t = String::from_utf8(out).unwrap();
        for h in ["default-src 'none'", "X-Frame-Options: DENY", "nosniff", "no-store", "Strict-Transport-Security", "Set-Cookie: a=b\r\n", "Content-Length: 2\r\n"] {
            assert!(t.contains(h), "{h}");
        }
        assert!(t.ends_with("\r\n\r\n{}"));
    }
}
