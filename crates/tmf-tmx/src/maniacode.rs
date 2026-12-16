//! ManiaCode files (`tmtp://host/path.xml` -> `http://host/path.xml`).
//!
//! Action names are the ones the original knows (`play_track`,
//! `install_track`, `play_replay`, `view_replay`, `install_replay`, `install_track_pack`, `get_skin`,
//! `install_skin`, `join_server`, `add_favourite`, `add_buddy`, `invite_buddy`, `goto`, `show_message`,
//! attribute `noconfirmation`). The child elements `name`, `file`, `url` follow the public ManiaCode
//! description and the original's pack-description XML (`<name>`, `<file>`, `<url>`); they were not read from the
//! parser code. Only the offline-capable track and replay actions are carried out by this client.

use crate::cache::{Dirs, write_atomic};
use crate::http::{Http, is_public_http_url};
use crate::{Error, Result};

const MAX_XML: usize = 1 << 20;
const MAX_GBX: usize = 64 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    PlayTrack,
    InstallTrack,
    PlayReplay,
    ViewReplay,
    InstallReplay,
    /// Online, skin or server actions: recognised, not carried out.
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Action {
    pub kind: Kind,
    /// Element name as written, e.g. `install_track_pack`.
    pub element: String,
    pub name: String,
    pub file: String,
    pub url: String,
}

const KNOWN: [&str; 14] = [
    "play_track", "install_track", "play_replay", "view_replay", "install_replay", "install_track_pack", "get_skin",
    "install_skin", "join_server", "add_favourite", "add_buddy", "invite_buddy", "goto", "show_message",
];

fn kind_of(element: &str) -> Kind {
    match element {
        "play_track" => Kind::PlayTrack,
        "install_track" => Kind::InstallTrack,
        "play_replay" => Kind::PlayReplay,
        "view_replay" => Kind::ViewReplay,
        "install_replay" => Kind::InstallReplay,
        _ => Kind::Other,
    }
}

fn text_of(body: &str, tag: &str) -> String {
    let open = format!("<{tag}>");
    let Some(a) = body.find(&open) else { return String::new() };
    let rest = &body[a + open.len()..];
    let end = rest.find(&format!("</{tag}>")).unwrap_or(rest.len());
    unescape(rest[..end].trim().trim_start_matches("<![CDATA[").trim_end_matches("]]>").trim())
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// Actions of a ManiaCode document in file order.
pub fn parse(xml: &str) -> Result<Vec<Action>> {
    let Some(start) = xml.find("<maniacode") else { return Err(Error::Protocol("not a ManiaCode (<maniacode> missing)".into())) };
    let mut out = Vec::new();
    let mut pos = start;
    while let Some(i) = xml[pos..].find('<') {
        let at = pos + i + 1;
        let tag: String = xml[at..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
        pos = at + tag.len().max(1);
        if !KNOWN.contains(&tag.as_str()) {
            continue;
        }
        let close = format!("</{tag}>");
        let Some(end) = xml[pos..].find(&close) else { continue };
        let body = &xml[pos..pos + end];
        out.push(Action {
            kind: kind_of(&tag),
            element: tag.clone(),
            name: text_of(body, "name"),
            file: text_of(body, "file"),
            url: text_of(body, "url"),
        });
        pos += end + close.len();
    }
    Ok(out)
}

pub fn fetch(http: &dyn Http, url: &str) -> Result<Vec<Action>> {
    if !is_public_http_url(url) {
        return Err(Error::BadInput(format!("ManiaCode address not allowed: {url}")));
    }
    let r = http.get(url, MAX_XML)?;
    if r.status != 200 {
        return Err(Error::Protocol(format!("{url}: HTTP {}", r.status)));
    }
    parse(&String::from_utf8_lossy(&r.body))
}

fn safe_name(s: &str) -> String {
    let base = s.rsplit(['/', '\\']).next().unwrap_or(s);
    let stem = base.split('.').next().unwrap_or(base);
    let clean: String = stem.chars().map(|c| if c.is_alphanumeric() || " -_()#".contains(c) { c } else { '_' }).collect();
    let clean = clean.trim().trim_matches('.').to_string();
    if clean.is_empty() { "ManiaCode".into() } else { clean.chars().take(80).collect() }
}

/// Downloads the file of a track or replay action into our downloads folder; returns its path.
pub fn download(http: &dyn Http, dirs: &Dirs, a: &Action) -> Result<std::path::PathBuf> {
    let replay = matches!(a.kind, Kind::PlayReplay | Kind::ViewReplay | Kind::InstallReplay);
    if !replay && !matches!(a.kind, Kind::PlayTrack | Kind::InstallTrack) {
        return Err(Error::BadInput(format!("Action '{}' is not executed by this client", a.element)));
    }
    if !is_public_http_url(&a.url) {
        return Err(Error::BadInput(format!("Address not allowed: '{}'", a.url)));
    }
    let r = http.get(&a.url, MAX_GBX)?;
    if r.status != 200 || r.body.get(..3) != Some(b"GBX") {
        return Err(Error::Protocol(format!("{}: not a GBX file (HTTP {})", a.url, r.status)));
    }
    let class = tmf_gbx::Gbx::parse(&r.body).map_err(|e| Error::Protocol(format!("GBX unreadable: {e}")))?.header.class_id;
    let ok = if replay { class == 0x0309_3000 || class == 0x2407_E000 } else { class == 0x0304_3000 || class == 0x2400_3000 };
    if !ok {
        return Err(Error::Protocol(format!("{}: GBX of the wrong kind ({class:08x})", a.url)));
    }
    let stem = safe_name(if a.name.is_empty() { &a.file } else { &a.name });
    let dir = if replay { dirs.downloads_root().join("Tracks").join("Replays").join("Downloaded").join("ManiaCode") } else { dirs.downloads_root().join("Tracks").join("Challenges").join("Downloaded").join("ManiaCode") };
    let path = dir.join(format!("{stem}.{}.Gbx", if replay { "Replay" } else { "Challenge" }));
    write_atomic(&path, &r.body)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_actions_in_order() {
        let xml = r#"<?xml version="1.0"?>
<maniacode noconfirmation="1">
  <show_message><message>Hallo</message></show_message>
  <play_track><name>My &amp; Track</name><file>Downloaded\x.Challenge.Gbx</file><url>http://example.org/x.Challenge.Gbx</url></play_track>
  <install_replay><name>R</name><url><![CDATA[http://example.org/r?a=1&b=2]]></url></install_replay>
  <join_server><login>srv</login></join_server>
</maniacode>"#;
        let a = parse(xml).unwrap();
        assert_eq!(a.iter().map(|x| x.element.as_str()).collect::<Vec<_>>(), ["show_message", "play_track", "install_replay", "join_server"]);
        assert_eq!((a[1].name.as_str(), a[1].kind), ("My & Track", Kind::PlayTrack));
        assert_eq!(a[1].url, "http://example.org/x.Challenge.Gbx");
        assert_eq!(a[2].url, "http://example.org/r?a=1&b=2");
        assert_eq!(a[3].kind, Kind::Other);
        assert!(parse("<html/>").is_err());
    }

    #[test]
    fn download_rejects_wrong_kinds_and_hosts() {
        let dirs = Dirs::at(&crate::cache::temp_root("mc"));
        let f = crate::http::fake::Fake::default();
        let a = |kind, url: &str| Action { kind, element: "x".into(), name: "n".into(), file: String::new(), url: url.into() };
        assert!(download(&f, &dirs, &a(Kind::Other, "http://example.org/a")).is_err());
        assert!(download(&f, &dirs, &a(Kind::PlayTrack, "http://10.0.0.1/a")).is_err());
        f.push(200, &[], "<html>");
        assert!(download(&f, &dirs, &a(Kind::PlayTrack, "http://example.org/a")).is_err());
    }

    #[test]
    fn file_names_are_sanitised() {
        assert_eq!(safe_name("..\\..\\evil/../a b#1.Challenge.Gbx"), "a b#1");
        assert_eq!(safe_name(""), "ManiaCode");
    }
}
