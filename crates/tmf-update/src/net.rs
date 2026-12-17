//! HTTPS requests of the updater: anonymous GETs with a fixed User-Agent, no cookies, no tokens, no other data.

use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

use super::release::{self, Release, Source};

const MAX_JSON: u64 = 2 << 20;

fn agent(user_agent: &str, https_only: bool, global: Option<Duration>) -> ureq::Agent {
    ureq::Agent::config_builder()
        .user_agent(user_agent)
        .https_only(https_only)
        .max_redirects(5)
        .timeout_global(global)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(20)))
        .timeout_per_read(Some(Duration::from_secs(30)))
        .tls_config(ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).build())
        .build()
        .into()
}

fn describe(e: ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(404) => "no published release found (HTTP 404)".into(),
        ureq::Error::StatusCode(403 | 429) => "GitHub rate limit reached, try again later".into(),
        ureq::Error::StatusCode(c) => format!("HTTP {c}"),
        ureq::Error::Timeout(_) => "the server did not answer in time".into(),
        ureq::Error::HostNotFound | ureq::Error::ConnectionFailed | ureq::Error::Io(_) => "no connection to GitHub".into(),
        ureq::Error::BodyExceedsLimit(_) => "the download is larger than allowed".into(),
        other => other.to_string(),
    }
}

/// A client of the updater: its User-Agent and the release source.
#[derive(Clone, Debug)]
pub struct Client {
    pub user_agent: &'static str,
    pub source: Source,
}

impl Client {
    /// The latest published release with the assets named in `wanted`.
    pub fn fetch_latest(&self, wanted: &[&str]) -> Result<Release, String> {
        let agent = agent(self.user_agent, self.source.https_only, Some(Duration::from_secs(10)));
        let mut resp = agent
            .get(&self.source.api)
            .header("Accept", "application/vnd.github+json")
            .call()
            .map_err(describe)?;
        let body = resp.body_mut().with_config().limit(MAX_JSON).read_to_vec().map_err(describe)?;
        release::parse(&body, &self.source, wanted)
    }

    /// A small file (checksum list) into memory.
    pub fn fetch_small(&self, url: &str, max: u64) -> Result<Vec<u8>, String> {
        let agent = agent(self.user_agent, self.source.https_only, Some(Duration::from_secs(30)));
        let mut resp = agent.get(url).call().map_err(describe)?;
        resp.body_mut().with_config().limit(max).read_to_vec().map_err(describe)
    }

    /// Streams `url` into the new file `dest`; never more than `max` bytes, and exactly `expected` if that is known.
    pub fn download(&self, url: &str, max: u64, expected: u64, dest: &Path, progress: &dyn Fn(u64, u64)) -> Result<(), String> {
        if expected > max {
            return Err("the download is larger than allowed".into());
        }
        let agent = agent(self.user_agent, self.source.https_only, None);
        let mut resp = agent.get(url).call().map_err(describe)?;
        let total = if expected > 0 { expected } else { resp.body().content_length().unwrap_or(0) };
        let mut reader = resp.body_mut().with_config().limit(max).reader();
        let mut out = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dest)
            .map_err(|e| format!("{}: {e}", dest.display()))?;
        let mut buf = vec![0u8; 256 * 1024];
        let mut done = 0u64;
        loop {
            let n = reader.read(&mut buf).map_err(|e| format!("download interrupted ({e})"))?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n]).map_err(|e| format!("{}: {e}", dest.display()))?;
            done += n as u64;
            progress(done, total);
        }
        out.sync_all().map_err(|e| format!("{}: {e}", dest.display()))?;
        if expected > 0 && done != expected {
            return Err(format!("incomplete download ({done} of {expected} bytes)"));
        }
        Ok(())
    }
}
