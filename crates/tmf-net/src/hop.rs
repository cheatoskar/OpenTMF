//! One HTTP exchange without following redirects: a 3xx comes back with its `Location`.

use std::sync::OnceLock;
use std::time::Duration;

pub struct HopRequest<'a> {
    pub method: &'a str,
    pub url: &'a str,
    /// Extra request headers (names as given).
    pub headers: &'a [(String, String)],
    pub body: &'a [u8],
    pub user_agent: &'a str,
    /// For the whole exchange including the body.
    pub timeout: Duration,
    pub max_body: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Hop {
    pub status: u16,
    /// Names in lower case, in the order the server sent them.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Hop {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HopError {
    Timeout,
    TooLarge,
    Tls(String),
    Network(String),
}

impl std::fmt::Display for HopError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HopError::Timeout => f.write_str("timed out"),
            HopError::TooLarge => f.write_str("answer too large"),
            HopError::Tls(s) => write!(f, "TLS: {s}"),
            HopError::Network(s) => f.write_str(s),
        }
    }
}

fn agent() -> &'static ureq::Agent {
    static A: OnceLock<ureq::Agent> = OnceLock::new();
    A.get_or_init(|| {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .tls_config(ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).root_certs(roots()).build())
            .build();
        crate::agent(config)
    })
}

/// Windows and macOS: the system store. Schannel builds the chain to a system root and then insists that root is one
/// of the user-specified ones; Google's chain ends in a cross-signed root outside Mozilla's list, so bundled roots
/// fail there. Linux and Android (static OpenSSL, no usable system store on Android): the bundled Mozilla roots.
fn roots() -> ureq::tls::RootCerts {
    if cfg!(any(windows, target_os = "macos")) { ureq::tls::RootCerts::PlatformVerifier } else { ureq::tls::RootCerts::WebPki }
}

fn map_err(e: ureq::Error) -> HopError {
    match e {
        ureq::Error::Timeout(_) => HopError::Timeout,
        ureq::Error::BodyExceedsLimit(_) => HopError::TooLarge,
        ureq::Error::Tls(s) => HopError::Tls(s.to_string()),
        ureq::Error::NativeTls(e) => HopError::Tls(e.to_string()),
        ureq::Error::Io(e) if e.kind() == std::io::ErrorKind::TimedOut => HopError::Timeout,
        e => HopError::Network(e.to_string()),
    }
}

/// Sends one request. Statuses are answers, not errors; the body is cut off with [`HopError::TooLarge`].
pub fn send(r: &HopRequest) -> Result<Hop, HopError> {
    let mut b = ureq::http::Request::builder().method(r.method).uri(r.url);
    for (k, v) in r.headers {
        b = b.header(k.as_str(), v.as_str());
    }
    let a = agent();
    let bad = |e: ureq::http::Error| HopError::Network(format!("bad request: {e}"));
    let mut resp = if r.body.is_empty() {
        // No body at all: a GET must not carry `Content-Length: 0`.
        let req = b.body(()).map_err(bad)?;
        a.run(a.configure_request(req).user_agent(r.user_agent).timeout_global(Some(r.timeout)).build())
    } else {
        let req = b.body(r.body.to_vec()).map_err(bad)?;
        a.run(a.configure_request(req).user_agent(r.user_agent).timeout_global(Some(r.timeout)).build())
    }
    .map_err(map_err)?;
    let status = resp.status().as_u16();
    let headers = resp
        .headers()
        .iter()
        .filter_map(|(k, v)| Some((k.as_str().to_ascii_lowercase(), v.to_str().ok()?.to_string())))
        .collect();
    let body = if r.method.eq_ignore_ascii_case("HEAD") {
        Vec::new()
    } else {
        resp.body_mut().with_config().limit(r.max_body).read_to_vec().map_err(map_err)?
    };
    Ok(Hop { status, headers, body })
}
