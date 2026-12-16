//! The exchange sites and how tracks are named (id, link).

use crate::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Site {
    /// tmnf.exchange (Nations Forever, Stadium only)
    Tmnf,
    /// tmuf.exchange (United Forever, all environments)
    Tmuf,
    Nations,
    Sunrise,
    Original,
}

impl Site {
    pub const ALL: [Site; 5] = [Site::Tmnf, Site::Tmuf, Site::Nations, Site::Sunrise, Site::Original];

    pub fn host(self) -> &'static str {
        match self {
            Site::Tmnf => "tmnf.exchange",
            Site::Tmuf => "tmuf.exchange",
            Site::Nations => "nations.tm-exchange.com",
            Site::Sunrise => "sunrise.tm-exchange.com",
            Site::Original => "original.tm-exchange.com",
        }
    }

    /// Short name used in `tmx:download:<name>` links and cache folders.
    pub fn name(self) -> &'static str {
        match self {
            Site::Tmnf => "tmnf",
            Site::Tmuf => "tmuf",
            Site::Nations => "nations",
            Site::Sunrise => "sunrise",
            Site::Original => "original",
        }
    }

    pub fn from_name(s: &str) -> Option<Site> {
        Site::ALL.into_iter().find(|x| x.name().eq_ignore_ascii_case(s) || x.host().eq_ignore_ascii_case(s))
    }

    pub fn base(self) -> String {
        format!("https://{}", self.host())
    }
}

/// A track on one site.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TrackRef {
    pub site: Site,
    pub id: u32,
}

impl TrackRef {
    /// Accepts a bare id (`13809065`, uses `default_site`), `tmnf:13809065`, or a link such as
    /// `https://tmnf.exchange/trackshow/13809065` (also `/trackgbx/`, `/trackplay/`, `/tracks/<id>`).
    pub fn parse(input: &str, default_site: Site) -> Result<TrackRef> {
        let s = input.trim().trim_matches('"');
        let bad = || Error::BadInput(format!("not a TMX track: '{input}'"));
        if let Ok(id) = s.parse::<u32>() {
            return Ok(TrackRef { site: default_site, id });
        }
        if let Some((site, id)) = s.split_once(':').filter(|(a, b)| !a.contains('/') && !b.starts_with("//")) {
            let site = Site::from_name(site).ok_or_else(bad)?;
            return Ok(TrackRef { site, id: id.parse().map_err(|_| bad())? });
        }
        let rest = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://")).ok_or_else(bad)?;
        let (host, path) = rest.split_once('/').ok_or_else(bad)?;
        let host = host.strip_prefix("www.").unwrap_or(host);
        let site = Site::ALL.into_iter().find(|x| x.host().eq_ignore_ascii_case(host)).ok_or_else(bad)?;
        let mut parts = path.split(['/', '?', '#']).filter(|p| !p.is_empty());
        let kind = parts.next().ok_or_else(bad)?.to_ascii_lowercase();
        if !["trackshow", "trackgbx", "trackplay", "tracks", "track"].contains(&kind.as_str()) {
            return Err(bad());
        }
        let id = parts.next().and_then(|p| p.parse().ok()).ok_or_else(bad)?;
        Ok(TrackRef { site, id })
    }
}

/// What a TMX page address (as shared or copied from the browser) points at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageLink {
    /// `/trackshow/<id>`, `/trackgbx/<id>`, `/trackplay/<id>`, `/tracks/<id>`, old `main.aspx?action=trackshow&id=`.
    Track(TrackRef),
    /// `/recordgbx/<replay id>`: the replay file itself.
    Replay { site: Site, id: u32 },
    /// `/trackreplayshow/<track id>`: the replays of a track; the best one is meant.
    TrackReplays(TrackRef),
}

impl PageLink {
    /// One `http(s)://` address of one of our sites. Whatever is not a track or replay page is `BadInput`.
    pub fn parse(url: &str) -> Result<PageLink> {
        let bad = || Error::BadInput(format!("not a TMX page: '{url}'"));
        let s = url.trim();
        let rest = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://")).ok_or_else(bad)?;
        let (host, path) = rest.split_once('/').ok_or_else(bad)?;
        let host = host.strip_prefix("www.").unwrap_or(host);
        let site = Site::ALL.into_iter().find(|x| x.host().eq_ignore_ascii_case(host)).ok_or_else(bad)?;
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        let mut parts = path.split(['/', '#']).filter(|p| !p.is_empty());
        let kind = parts.next().ok_or_else(bad)?.to_ascii_lowercase();
        let mut id = || parts.next().and_then(|p| p.split('#').next()?.parse::<u32>().ok());
        let (kind, id) = if kind == "main.aspx" {
            let q = |key: &str| query.split('&').find_map(|kv| kv.strip_prefix(key)?.strip_prefix('='));
            (q("action").ok_or_else(bad)?.to_ascii_lowercase(), q("id").and_then(|v| v.parse().ok()))
        } else {
            (kind, id())
        };
        let id = id.ok_or_else(bad)?;
        match kind.as_str() {
            "trackshow" | "trackgbx" | "trackplay" | "tracks" | "track" => Ok(PageLink::Track(TrackRef { site, id })),
            "recordgbx" => Ok(PageLink::Replay { site, id }),
            "trackreplayshow" => Ok(PageLink::TrackReplays(TrackRef { site, id })),
            _ => Err(bad()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_links() {
        let p = |s| PageLink::parse(s);
        let tr = |site, id| TrackRef { site, id };
        assert_eq!(p("https://tmnf.exchange/trackshow/13809065").unwrap(), PageLink::Track(tr(Site::Tmnf, 13809065)));
        assert_eq!(p("https://tmuf.exchange/trackgbx/5?x=1#y").unwrap(), PageLink::Track(tr(Site::Tmuf, 5)));
        assert_eq!(p("http://www.tmnf.exchange/trackplay/9").unwrap(), PageLink::Track(tr(Site::Tmnf, 9)));
        assert_eq!(p("https://tmnf.exchange/recordgbx/77").unwrap(), PageLink::Replay { site: Site::Tmnf, id: 77 });
        assert_eq!(p("https://tmnf.exchange/trackreplayshow/12").unwrap(), PageLink::TrackReplays(tr(Site::Tmnf, 12)));
        assert_eq!(p("https://tmnf.exchange/main.aspx?action=trackshow&id=31").unwrap(), PageLink::Track(tr(Site::Tmnf, 31)));
        for bad in [
            "",
            "13809065",
            "tmnf:5",
            "https://tmnf.exchange/",
            "https://tmnf.exchange/tracksearch/classic",
            "https://tmnf.exchange/trackshow/",
            "https://tmnf.exchange/trackshow/abc",
            "https://tmnf.exchange/replayupload/3",
            "https://example.org/trackshow/1",
            "https://tmnf.exchange.evil.org/trackshow/1",
            "tmtp:///:tmx:download:tmnf?token=a",
        ] {
            assert!(PageLink::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn parses_ids_and_links() {
        let t = |s| TrackRef::parse(s, Site::Tmnf).unwrap();
        assert_eq!(t("13809065"), TrackRef { site: Site::Tmnf, id: 13809065 });
        assert_eq!(t("tmuf:42"), TrackRef { site: Site::Tmuf, id: 42 });
        assert_eq!(t("https://tmuf.exchange/trackshow/77#x"), TrackRef { site: Site::Tmuf, id: 77 });
        assert_eq!(t("https://www.tmnf.exchange/trackgbx/5?a=1"), TrackRef { site: Site::Tmnf, id: 5 });
        assert_eq!(t("http://nations.tm-exchange.com/trackplay/9").site, Site::Nations);
        for bad in ["", "abc", "https://example.org/trackshow/1", "https://tmnf.exchange/forum/1", "https://tmnf.exchange/trackshow/x", "nope:1"] {
            assert!(TrackRef::parse(bad, Site::Tmnf).is_err(), "{bad}");
        }
    }
}
