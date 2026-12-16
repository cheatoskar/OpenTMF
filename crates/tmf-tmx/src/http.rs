//! HTTP access behind a small trait (tests use canned answers), with a pause between requests and retries.

use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpError(pub String);

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

pub trait Http {
    /// GET `url`, following redirects; the body is cut off with an error beyond `max_bytes`.
    fn get(&self, url: &str, max_bytes: usize) -> Result<Response, HttpError>;
}

/// Neutral client identification: product and version only.
pub fn user_agent() -> String {
    format!("tmnf-rust/{}", env!("CARGO_PKG_VERSION"))
}

pub struct UreqHttp {
    agent: ureq::Agent,
}

impl Default for UreqHttp {
    fn default() -> Self {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .user_agent(user_agent())
            .timeout_global(Some(Duration::from_secs(60)))
            .http_status_as_error(false)
            .max_redirects(5)
            .tls_config(ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).build())
            .build()
            .into();
        UreqHttp { agent }
    }
}

impl Http for UreqHttp {
    fn get(&self, url: &str, max_bytes: usize) -> Result<Response, HttpError> {
        let mut resp = self.agent.get(url).call().map_err(|e| HttpError(format!("{url}: {e}")))?;
        let status = resp.status().as_u16();
        let headers = resp
            .headers()
            .iter()
            .filter_map(|(k, v)| Some((k.as_str().to_string(), v.to_str().ok()?.to_string())))
            .collect();
        let body = resp
            .body_mut()
            .with_config()
            .limit(max_bytes as u64)
            .read_to_vec()
            .map_err(|e| HttpError(format!("{url}: {e}")))?;
        Ok(Response { status, headers, body })
    }
}

/// Keeps at least `gap` between two requests of the same client and retries 429/5xx and network errors with
/// growing pauses (`backoff` is the first pause, doubled each time, at most `attempts` tries).
pub struct Polite<H> {
    pub inner: H,
    pub gap: Duration,
    pub backoff: Duration,
    pub attempts: u32,
    last: Mutex<Option<Instant>>,
}

impl<H: Http> Polite<H> {
    pub fn new(inner: H) -> Self {
        Polite { inner, gap: Duration::from_millis(250), backoff: Duration::from_secs(1), attempts: 3, last: Mutex::new(None) }
    }

    pub fn without_pauses(mut self) -> Self {
        self.gap = Duration::ZERO;
        self.backoff = Duration::ZERO;
        self
    }

    fn wait_turn(&self) {
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = *last {
            let since = t.elapsed();
            if since < self.gap {
                std::thread::sleep(self.gap - since);
            }
        }
        *last = Some(Instant::now());
    }
}

impl<H: Http> Http for Polite<H> {
    fn get(&self, url: &str, max_bytes: usize) -> Result<Response, HttpError> {
        let mut pause = self.backoff;
        let mut last_err = HttpError(format!("{url}: no attempt"));
        for attempt in 0..self.attempts.max(1) {
            self.wait_turn();
            match self.inner.get(url, max_bytes) {
                Ok(r) if r.status == 429 || r.status >= 500 => last_err = HttpError(format!("{url}: HTTP {}", r.status)),
                Ok(r) => return Ok(r),
                Err(e) => last_err = e,
            }
            if attempt + 1 < self.attempts {
                std::thread::sleep(pause);
                pause = (pause * 2).min(Duration::from_secs(30));
            }
        }
        Err(last_err)
    }
}

/// Whether a URL taken from a downloaded track (mod pack, music) may be fetched: `http`/`https` only, and no
/// host that is local or a private/loopback address literal.
pub fn is_public_http_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")) else { return false };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') {
        return false;
    }
    let host = if let Some(h) = authority.strip_prefix('[') {
        h.split(']').next().unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    };
    let host = host.to_ascii_lowercase();
    if host.is_empty() || host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") || host.ends_with(".internal") {
        return false;
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v) => {
                !(v.is_loopback() || v.is_private() || v.is_link_local() || v.is_unspecified() || v.is_broadcast() || v.octets()[0] == 0)
            }
            std::net::IpAddr::V6(v) => !(v.is_loopback() || v.is_unspecified() || (v.segments()[0] & 0xfe00) == 0xfc00 || (v.segments()[0] & 0xffc0) == 0xfe80),
        };
    }
    true
}

#[cfg(test)]
pub mod fake {
    use super::*;
    use std::cell::RefCell;
    use std::collections::VecDeque;

    /// Canned answers in order; records the requested URLs.
    #[derive(Default)]
    pub struct Fake {
        pub answers: RefCell<VecDeque<Result<Response, HttpError>>>,
        pub requests: RefCell<Vec<String>>,
    }

    impl Fake {
        pub fn push(&self, status: u16, headers: &[(&str, &str)], body: impl Into<Vec<u8>>) {
            self.answers.borrow_mut().push_back(Ok(Response {
                status,
                headers: headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
                body: body.into(),
            }));
        }
    }

    impl Http for Fake {
        fn get(&self, url: &str, max: usize) -> Result<Response, HttpError> {
            self.requests.borrow_mut().push(url.to_string());
            let r = self.answers.borrow_mut().pop_front().unwrap_or_else(|| Err(HttpError(format!("{url}: no canned answer"))))?;
            if r.body.len() > max {
                return Err(HttpError(format!("{url}: too large")));
            }
            Ok(r)
        }
    }

    #[test]
    fn retries_server_errors_then_gives_up() {
        let f = Fake::default();
        f.push(503, &[], "");
        f.push(200, &[], "ok");
        let p = Polite::new(f).without_pauses();
        assert_eq!(p.get("http://x/", 10).unwrap().body, b"ok");
        assert_eq!(p.inner.requests.borrow().len(), 2);
        let f = Fake::default();
        for _ in 0..3 {
            f.push(429, &[], "");
        }
        let p = Polite::new(f).without_pauses();
        assert!(p.get("http://x/", 10).is_err());
    }

    #[test]
    fn not_found_is_returned_not_retried() {
        let f = Fake::default();
        f.push(404, &[], "");
        let p = Polite::new(f).without_pauses();
        assert_eq!(p.get("http://x/", 10).unwrap().status, 404);
        assert_eq!(p.inner.requests.borrow().len(), 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_urls_only() {
        assert!(is_public_http_url("http://example.org/a.zip"));
        assert!(is_public_http_url("https://cdn.example.org:8443/a.zip?x=1"));
        for bad in [
            "ftp://example.org/a.zip",
            "file:///C:/x",
            "http://localhost/a",
            "http://127.0.0.1/a",
            "http://192.168.1.2/a",
            "http://10.0.0.1/a",
            "http://169.254.1.1/a",
            "http://[::1]/a",
            "http://user:pw@example.org/a",
            "http:///a",
            "http://nas.local/a",
        ] {
            assert!(!is_public_http_url(bad), "{bad}");
        }
    }
}
