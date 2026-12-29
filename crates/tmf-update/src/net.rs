//! HTTPS requests of the updater: anonymous GETs with a fixed User-Agent, no cookies, no tokens, no other data.

use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

use super::release::{self, Release, Source};
use tmf_net::url::Url;

/// Hosts a redirect may lead to besides the host of the request itself and of the configured source.
const REDIRECT_HOSTS: [&str; 3] = ["github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com"];
const MAX_HOPS: usize = 5;

const MAX_JSON: u64 = 2 << 20;

fn agent(user_agent: &str, https_only: bool, global: Option<Duration>) -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .user_agent(user_agent)
        .https_only(https_only)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .timeout_global(global)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(20)))
        .timeout_per_read(Some(Duration::from_secs(30)))
        .tls_config(ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).build())
        .build();
    tmf_net::agent(config)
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

/// Checks a redirect target: https (unless the source allows plain http), host on the allowlist or one of `trusted`.
fn check_redirect(target: &str, https_only: bool, trusted: &[String]) -> Result<(), String> {
    let url = Url::parse(target).ok_or_else(|| "redirect to an invalid address refused".to_string())?;
    if https_only && url.scheme != "https" {
        return Err(format!("redirect to a non-https address refused ({})", url.host));
    }
    if !https_only && url.scheme != "https" && url.scheme != "http" {
        return Err(format!("redirect to an unsupported scheme refused ({})", url.scheme));
    }
    if REDIRECT_HOSTS.contains(&url.host.as_str()) || trusted.iter().any(|h| *h == url.host) {
        Ok(())
    } else {
        Err(format!("redirect to {} refused: host is not allowed", url.host))
    }
}

/// GET that follows redirects itself, only to allowed hosts (the request's own host, the source's, GitHub's).
fn get(agent: &ureq::Agent, source: &Source, url: &str, accept: Option<&str>) -> Result<ureq::http::Response<ureq::Body>, String> {
    let trusted: Vec<String> = [url, source.api.as_str(), source.page_prefix.as_str(), source.download_prefix.as_str()]
        .into_iter()
        .filter_map(|u| Url::parse(u).map(|u| u.host))
        .collect();
    let mut current = url.to_string();
    for _ in 0..=MAX_HOPS {
        let mut req = agent.get(&current);
        if let Some(a) = accept {
            req = req.header("Accept", a);
        }
        let resp = req.call().map_err(describe)?;
        if !resp.status().is_redirection() {
            return Ok(resp);
        }
        let location = resp.headers().get("location").and_then(|v| v.to_str().ok()).ok_or("redirect without a target")?;
        let base = Url::parse(&current).ok_or("invalid address")?;
        let next = base.join(location).ok_or("redirect to an invalid address refused")?;
        check_redirect(&next, source.https_only, &trusted)?;
        current = next;
    }
    Err("too many redirects".into())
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
        let mut resp = get(&agent, &self.source, &self.source.api, Some("application/vnd.github+json"))?;
        let body = resp.body_mut().with_config().limit(MAX_JSON).read_to_vec().map_err(describe)?;
        release::parse(&body, &self.source, wanted)
    }

    /// A small file (checksum list) into memory.
    pub fn fetch_small(&self, url: &str, max: u64) -> Result<Vec<u8>, String> {
        let agent = agent(self.user_agent, self.source.https_only, Some(Duration::from_secs(30)));
        let mut resp = get(&agent, &self.source, url, None)?;
        resp.body_mut().with_config().limit(max).read_to_vec().map_err(describe)
    }

    /// Streams `url` into the new file `dest`; never more than `max` bytes, and exactly `expected` if that is known.
    pub fn download(&self, url: &str, max: u64, expected: u64, dest: &Path, progress: &dyn Fn(u64, u64)) -> Result<(), String> {
        if expected > max {
            return Err("the download is larger than allowed".into());
        }
        let agent = agent(self.user_agent, self.source.https_only, None);
        let mut resp = get(&agent, &self.source, url, None)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn trusted() -> Vec<String> {
        vec!["plugins.example.net".into()]
    }

    #[test]
    fn github_hosts_and_index_host_are_allowed() {
        for u in [
            "https://github.com/a/b/releases/download/v1/x.zip",
            "https://objects.githubusercontent.com/x",
            "https://release-assets.githubusercontent.com/x?y=1",
            "https://plugins.example.net/index.json",
        ] {
            assert!(check_redirect(u, true, &trusted()).is_ok(), "{u}");
        }
    }

    #[test]
    fn other_hosts_schemes_and_lookalikes_are_refused() {
        for u in [
            "https://evil.example/x",
            "https://github.com.evil.example/x",
            "https://notgithub.com/x",
            "http://github.com/x",
            "ftp://github.com/x",
            "https://127.0.0.1/x",
            "not a url",
        ] {
            assert!(check_redirect(u, true, &trusted()).is_err(), "{u}");
        }
        assert!(check_redirect("https://evil.example/x", true, &trusted()).unwrap_err().contains("evil.example"));
    }

    #[test]
    fn loopback_sources_may_use_http_but_not_other_hosts() {
        let t = vec!["127.0.0.1".to_string()];
        assert!(check_redirect("http://127.0.0.1:9/x", false, &t).is_ok());
        assert!(check_redirect("http://evil.example/x", false, &t).is_err());
    }
}
