//! URL pieces the checks need, without a URL crate: scheme, host, port, joining a redirect target.

use std::net::{IpAddr, ToSocketAddrs};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Url {
    pub scheme: String,
    /// Lower case, IPv6 without brackets.
    pub host: String,
    pub port: Option<u16>,
    /// Path, query and fragment as given (`/` when empty).
    pub rest: String,
}

impl Url {
    pub fn parse(url: &str) -> Option<Url> {
        let (scheme, after) = url.split_once("://")?;
        let scheme = scheme.to_ascii_lowercase();
        if scheme.is_empty() || !scheme.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'-' || b == b'.') {
            return None;
        }
        let end = after.find(['/', '?', '#']).unwrap_or(after.len());
        let (authority, rest) = after.split_at(end);
        if authority.contains('@') || authority.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return None;
        }
        let (host, port) = if let Some(h) = authority.strip_prefix('[') {
            let (h, tail) = h.split_once(']')?;
            let port = match tail.strip_prefix(':') {
                Some(p) => Some(p.parse().ok()?),
                None if tail.is_empty() => None,
                None => return None,
            };
            (h.to_string(), port)
        } else {
            match authority.rsplit_once(':') {
                Some((h, p)) => (h.to_string(), Some(p.parse().ok()?)),
                None => (authority.to_string(), None),
            }
        };
        if host.is_empty() {
            return None;
        }
        Some(Url { scheme, host: host.to_ascii_lowercase(), port, rest: if rest.is_empty() { "/".into() } else { rest.to_string() } })
    }

    pub fn port_or_default(&self) -> u16 {
        self.port.unwrap_or(if self.scheme == "https" { 443 } else { 80 })
    }

    /// `host/path` without scheme, port or query, for prefix lists like `network.media` (`tmnf.exchange/trackshow/`).
    pub fn host_path(&self) -> String {
        let path = self.rest.split(['?', '#']).next().unwrap_or("/");
        format!("{}{}", self.host, path)
    }

    /// The target of a `Location` header (absolute, scheme-relative, absolute path or relative path).
    pub fn join(&self, location: &str) -> Option<String> {
        let loc = location.trim();
        if loc.is_empty() {
            return None;
        }
        if loc.contains("://") && Url::parse(loc).is_some() {
            return Some(loc.to_string());
        }
        let origin = match self.port {
            Some(p) if self.host.contains(':') => format!("{}://[{}]:{p}", self.scheme, self.host),
            Some(p) => format!("{}://{}:{p}", self.scheme, self.host),
            None if self.host.contains(':') => format!("{}://[{}]", self.scheme, self.host),
            None => format!("{}://{}", self.scheme, self.host),
        };
        if let Some(r) = loc.strip_prefix("//") {
            return Some(format!("{}://{r}", self.scheme));
        }
        if loc.starts_with('/') {
            return Some(format!("{origin}{loc}"));
        }
        let path = self.rest.split(['?', '#']).next().unwrap_or("/");
        let dir = &path[..path.rfind('/').map_or(0, |i| i + 1)];
        Some(format!("{origin}{}{loc}", if dir.is_empty() { "/" } else { dir }))
    }
}

pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            !(v.is_loopback()
                || v.is_private()
                || v.is_link_local()
                || v.is_unspecified()
                || v.is_broadcast()
                || v.is_multicast()
                || o[0] == 0
                || (o[0] == 100 && (o[1] & 0xc0) == 64))
        }
        IpAddr::V6(v) => {
            if let Some(v4) = v.to_ipv4_mapped() {
                return is_public_ip(IpAddr::V4(v4));
            }
            let s = v.segments()[0];
            !(v.is_loopback() || v.is_unspecified() || v.is_multicast() || (s & 0xfe00) == 0xfc00 || (s & 0xffc0) == 0xfe80)
        }
    }
}

/// A host name that is not local by its name or a private/loopback address literal.
pub fn is_public_host(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    if host.is_empty() || host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") || host.ends_with(".internal") {
        return false;
    }
    match host.parse::<IpAddr>() {
        Ok(ip) => is_public_ip(ip),
        Err(_) => true,
    }
}

/// Whether every address the host resolves to is public (a public name pointing at 127.0.0.1 or the LAN is refused).
pub fn resolves_public(host: &str, port: u16) -> Result<bool, String> {
    if !is_public_host(host) {
        return Ok(false);
    }
    let addrs: Vec<_> = (host, port).to_socket_addrs().map_err(|e| format!("{host}: {e}"))?.collect();
    Ok(!addrs.is_empty() && addrs.iter().all(|a| is_public_ip(a.ip())))
}

/// Whether a URL taken from a downloaded track (mod pack, music) may be fetched: `http`/`https` only, and no host
/// that is local or a private/loopback address literal.
pub fn is_public_http_url(url: &str) -> bool {
    match Url::parse(url) {
        Some(u) => (u.scheme == "http" || u.scheme == "https") && is_public_host(&u.host),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_join() {
        let u = Url::parse("https://TMNF.exchange/trackshow/5/image/1?x=1").unwrap();
        assert_eq!(u.host, "tmnf.exchange");
        assert_eq!(u.port_or_default(), 443);
        assert_eq!(u.host_path(), "tmnf.exchange/trackshow/5/image/1");
        assert_eq!(u.join("/trackshow/9").unwrap(), "https://tmnf.exchange/trackshow/9");
        assert_eq!(u.join("2").unwrap(), "https://tmnf.exchange/trackshow/5/image/2");
        assert_eq!(u.join("//github.com/a").unwrap(), "https://github.com/a");
        assert_eq!(u.join("https://example.org/b").unwrap(), "https://example.org/b");
        let v6 = Url::parse("https://[::1]:8443/a").unwrap();
        assert_eq!((v6.host.as_str(), v6.port), ("::1", Some(8443)));
        assert!(Url::parse("https://user@host/").is_none());
        assert!(Url::parse("nonsense").is_none());
        assert!(Url::parse("https://:80/").is_none());
    }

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
            "http://[::ffff:127.0.0.1]/a",
            "http://100.64.0.1/a",
            "http://user:pw@example.org/a",
            "http:///a",
            "http://nas.local/a",
        ] {
            assert!(!is_public_http_url(bad), "{bad}");
        }
        assert_eq!(resolves_public("localhost", 80), Ok(false));
        assert_eq!(resolves_public("127.0.0.1", 80), Ok(false));
    }
}
