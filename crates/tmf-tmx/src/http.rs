//! HTTP access behind a small trait (tests use canned answers), on the request budget per host that OpenTMF's
//! plugins share (`tmf-net`, docs/PLUGIN-API.md 6.9: TMX one request at a time, one start per second), with retries.

use std::time::Duration;
use tmf_net::{Budget, Lane};

pub use tmf_net::url::is_public_http_url;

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
            .timeout_connect(Some(Duration::from_secs(8)))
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

/// Waits for the shared budget of the URL's host before each request (process-wide, so the plugins' TMX requests
/// count too) and retries 429/5xx and network errors with growing pauses (`backoff` is the first pause, doubled each
/// time, at most `attempts` tries). `Retry-After` pauses the host's lane for everybody.
pub struct Polite<H> {
    pub inner: H,
    /// `None`: no waiting (tests).
    pub budget: Option<&'static Budget>,
    pub backoff: Duration,
    pub attempts: u32,
}

impl<H: Http> Polite<H> {
    pub fn new(inner: H) -> Self {
        Polite { inner, budget: Some(Budget::global()), backoff: Duration::from_secs(1), attempts: 3 }
    }

    pub fn without_pauses(mut self) -> Self {
        self.budget = None;
        self.backoff = Duration::ZERO;
        self
    }
}

impl<H: Http> Http for Polite<H> {
    fn get(&self, url: &str, max_bytes: usize) -> Result<Response, HttpError> {
        let mut pause = self.backoff;
        let mut last_err = HttpError(format!("{url}: no attempt"));
        let host = tmf_net::url::Url::parse(url).map(|u| u.host).unwrap_or_default();
        for attempt in 0..self.attempts.max(1) {
            let permit = self.budget.and_then(|b| b.acquire(&host, Lane::Api, None, &|| false));
            let r = self.inner.get(url, max_bytes);
            drop(permit);
            match r {
                Ok(r) if r.status == 429 || r.status >= 500 => {
                    if let (Some(b), Some(ra), true) = (self.budget, r.header("retry-after"), r.status == 429 || r.status == 503) {
                        b.pause(&host, Lane::Api, tmf_net::budget::retry_after(ra));
                    }
                    last_err = HttpError(format!("{url}: HTTP {}", r.status));
                }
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
