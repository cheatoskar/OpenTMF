//! The TMX v1 API (`/api/tracks`, `/api/replays`) and the file downloads (`/trackgbx/<id>`,
//! `/recordgbx/<id>`). Source: `trackmania-internals/tmx/api.md`.

use std::time::Duration;

use serde::Deserialize;

use crate::cache::{Dirs, fresh, url_hash, write_atomic};
use crate::http::{Http, Response};
use crate::site::{Site, TrackRef};
use crate::{Error, Result};

const TRACK_FIELDS: &str = "TrackId,TrackName,Uploader.Name,Environment,AuthorTime,UId,Tags,Difficulty,UploadedAt,HasThumbnail,WRReplay.ReplayId,WRReplay.ReplayTime";
const REPLAY_FIELDS: &str = "ReplayId,ReplayTime,Position,ReplayAt,User.Name";
const MAX_GBX: usize = 64 << 20;
const MAX_JSON: usize = 8 << 20;
const SEARCH_TTL: Duration = Duration::from_secs(10 * 60);
const INFO_TTL: Duration = Duration::from_secs(24 * 3600);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Environment {
    Snow,
    Desert,
    Rally,
    Island,
    Coast,
    Bay,
    Stadium,
}

impl Environment {
    /// Value of the `environment=` filter (0-based; the answers use 1-based numbers).
    pub fn filter_value(self) -> u32 {
        self as u32
    }

    pub fn from_name(s: &str) -> Option<Environment> {
        use Environment::*;
        [Snow, Desert, Rally, Island, Coast, Bay, Stadium].into_iter().find(|e| e.name().eq_ignore_ascii_case(s))
    }

    pub fn name(self) -> &'static str {
        ["Snow", "Desert", "Rally", "Island", "Coast", "Bay", "Stadium"][self as usize]
    }

    /// From the 1-based number in an answer.
    pub fn from_answer(n: u32) -> Option<Environment> {
        use Environment::*;
        [Snow, Desert, Rally, Island, Coast, Bay, Stadium].get((n as usize).checked_sub(1)?).copied()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct TrackInfo {
    pub track_id: u32,
    #[serde(default)]
    pub track_name: String,
    #[serde(default)]
    pub uploader: Option<UserName>,
    /// 1-based, see [`Environment::from_answer`].
    #[serde(default)]
    pub environment: u32,
    /// Author time in ms.
    #[serde(default)]
    pub author_time: u32,
    #[serde(default, rename = "UId")]
    pub uid: Option<String>,
    #[serde(default)]
    pub tags: Vec<u32>,
    /// 0 Beginner .. 3 Lunatic
    #[serde(default)]
    pub difficulty: u32,
    #[serde(default)]
    pub uploaded_at: String,
    #[serde(default)]
    pub has_thumbnail: bool,
    #[serde(default, rename = "WRReplay")]
    pub wr_replay: Option<WrReplay>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct UserName {
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct WrReplay {
    pub replay_id: u32,
    #[serde(default)]
    pub replay_time: u32,
}

impl TrackInfo {
    pub fn author(&self) -> &str {
        self.uploader.as_ref().map_or("", |u| u.name.as_str())
    }
    pub fn environment(&self) -> Option<Environment> {
        Environment::from_answer(self.environment)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ReplayInfo {
    pub replay_id: u32,
    pub replay_time: u32,
    /// Zero-based rank.
    #[serde(default)]
    pub position: u32,
    #[serde(default)]
    pub replay_at: String,
    #[serde(default)]
    pub user: Option<UserName>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub results: Vec<TrackInfo>,
    /// More results behind this page; continue with `after = last id`.
    pub more: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Envelope<T> {
    #[serde(default)]
    more: bool,
    results: Vec<T>,
}

/// Track search. All text filters are substring matches on the server.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Search {
    pub name: Option<String>,
    pub author: Option<String>,
    pub environment: Option<Environment>,
    /// 1..=100 (default 20).
    pub count: Option<u32>,
    /// Id of the last row of the previous page.
    pub after: Option<u32>,
    /// Newest uploads first when `None`.
    pub order: Option<Order>,
}

/// `order1=` values seen in use (`api.md`: 2 uploaded newest, 10 activity newest, 26 awarded most recently).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    UploadedNewest = 2,
    ActivityNewest = 10,
    AwardedRecently = 26,
}

fn enc(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

impl Search {
    fn query(&self) -> String {
        let mut q = vec![format!("fields={TRACK_FIELDS}")];
        if let Some(n) = self.name.as_deref().filter(|s| !s.is_empty()) {
            q.push(format!("name={}", enc(n)));
        }
        if let Some(a) = self.author.as_deref().filter(|s| !s.is_empty()) {
            q.push(format!("author={}", enc(a)));
        }
        if let Some(e) = self.environment {
            q.push(format!("environment={}", e.filter_value()));
        }
        q.push(format!("count={}", self.count.unwrap_or(20).clamp(1, 100)));
        q.push(format!("order1={}", self.order.unwrap_or(Order::UploadedNewest) as u32));
        if let Some(a) = self.after {
            q.push(format!("after={a}"));
        }
        q.join("&")
    }
}

pub struct Tmx<H> {
    pub site: Site,
    http: H,
    dirs: Dirs,
}

impl<H: Http> Tmx<H> {
    pub fn new(site: Site, http: H, dirs: Dirs) -> Self {
        Tmx { site, http, dirs }
    }

    pub fn dirs(&self) -> &Dirs {
        &self.dirs
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.site.base())
    }

    fn ok(&self, url: &str, max: usize) -> Result<Response> {
        let r = self.http.get(url, max)?;
        match r.status {
            200 => Ok(r),
            404 => Err(Error::NotFound(format!("not found on TMX: {url}"))),
            s => Err(Error::Protocol(format!("{url}: HTTP {s}"))),
        }
    }

    /// JSON answer, from the cache while fresh.
    fn json<T: for<'de> Deserialize<'de>>(&self, path: &str, ttl: Duration) -> Result<T> {
        let url = self.url(path);
        let file = self.dirs.api_dir().join(format!("{}.json", url_hash(&url)));
        if fresh(&file, ttl) {
            if let Ok(t) = std::fs::read(&file).map_err(Error::from).and_then(|b| parse_json(&b)) {
                return Ok(t);
            }
        }
        let r = self.ok(&url, MAX_JSON)?;
        let parsed = parse_json(&r.body)?;
        let _ = write_atomic(&file, &r.body);
        Ok(parsed)
    }

    pub fn search(&self, s: &Search) -> Result<Page> {
        let env: Envelope<TrackInfo> = self.json(&format!("/api/tracks?{}", s.query()), SEARCH_TTL)?;
        Ok(Page { results: env.results, more: env.more })
    }

    pub fn info(&self, id: u32) -> Result<TrackInfo> {
        let env: Envelope<TrackInfo> = self.json(&format!("/api/tracks?fields={TRACK_FIELDS}&id={id}"), INFO_TTL)?;
        env.results.into_iter().next().ok_or_else(|| Error::NotFound(format!("Track {id} does not exist on {}", self.site.host())))
    }

    /// Best replays of a track, best first (`count` 1..=100).
    pub fn replays(&self, track_id: u32, count: u32) -> Result<Vec<ReplayInfo>> {
        let env: Envelope<ReplayInfo> = self.json(
            &format!("/api/replays?trackid={track_id}&best=1&count={}&fields={REPLAY_FIELDS}", count.clamp(1, 100)),
            SEARCH_TTL,
        )?;
        Ok(env.results)
    }

    /// Downloads a track file into our downloads folder (or returns the file already there).
    pub fn download_track(&self, id: u32) -> Result<std::path::PathBuf> {
        let file = self.dirs.track_file(self.site, id);
        if std::fs::read(&file).ok().is_some_and(|b| check_gbx(&b, TRACK_CLASS).is_ok()) {
            return Ok(file);
        }
        let r = self.ok(&self.url(&format!("/trackgbx/{id}")), MAX_GBX)?;
        check_gbx(&r.body, TRACK_CLASS)?;
        write_atomic(&file, &r.body)?;
        Ok(file)
    }

    /// Downloads a replay (`replay_id` from [`Tmx::replays`]).
    pub fn download_replay(&self, replay_id: u32) -> Result<std::path::PathBuf> {
        let file = self.dirs.replay_file(self.site, replay_id);
        if std::fs::read(&file).ok().is_some_and(|b| check_gbx(&b, REPLAY_CLASS).is_ok()) {
            return Ok(file);
        }
        let r = self.ok(&self.url(&format!("/recordgbx/{replay_id}")), MAX_GBX)?;
        check_gbx(&r.body, REPLAY_CLASS)?;
        write_atomic(&file, &r.body)?;
        Ok(file)
    }

    pub fn track_ref(&self, id: u32) -> TrackRef {
        TrackRef { site: self.site, id }
    }
}

/// `CGameCtnChallenge` (also the legacy `0x24003000`) and `CGameCtnReplayRecord` class ids.
const TRACK_CLASS: [u32; 2] = [0x0304_3000, 0x2400_3000];
const REPLAY_CLASS: [u32; 2] = [0x0309_3000, 0x2407_E000];

/// A download is only kept if it is a GBX of the expected class: the sites answer errors with HTML.
fn check_gbx(bytes: &[u8], classes: [u32; 2]) -> Result<()> {
    if bytes.get(..3) != Some(b"GBX") {
        return Err(Error::Protocol("response is not a GBX file".into()));
    }
    let g = tmf_gbx::Gbx::parse(bytes).map_err(|e| Error::Protocol(format!("GBX unreadable: {e}")))?;
    if !classes.contains(&g.header.class_id) {
        return Err(Error::Protocol(format!("GBX has unexpected class {:08x}", g.header.class_id)));
    }
    Ok(())
}

fn parse_json<T: for<'de> Deserialize<'de>>(b: &[u8]) -> Result<T> {
    serde_json::from_slice(b).map_err(|e| Error::Protocol(format!("TMX response unreadable: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::temp_root;
    use crate::http::fake::Fake;
    use crate::http::Polite;

    // Answer of `/api/tracks?...&count=3` from tmnf.exchange, 07.12.2026 (shortened to two rows).
    const LIST: &str = r#"{"More":true,"Results":[{"TrackId":13809065,"TrackName":"Karj Short 160","Uploader":{"Name":"KarjeN"},"Environment":7,"AuthorTime":21830,"Length":0,"UId":"CiEEbEcFxfbIqlV11ILIVD7G8of","Tags":[7],"Difficulty":1,"UploadedAt":"2026-12-07T16:59:09","HasThumbnail":true},{"TrackId":13809052,"TrackName":"Op//SL!D_25\"","Uploader":{"Name":"Shiyaku"},"Environment":7,"AuthorTime":8710,"Length":0,"UId":"_0qm8vDlwk5P8rs3cCSWSgK5ate","Tags":[6],"Difficulty":3,"UploadedAt":"2026-12-07T16:41:41","HasThumbnail":true,"WRReplay":{"ReplayId":77,"ReplayTime":8800}}]}"#;

    fn tmx(f: Fake, name: &str) -> (Tmx<Polite<Fake>>, std::path::PathBuf) {
        let root = temp_root(name);
        (Tmx::new(Site::Tmnf, Polite::new(f).without_pauses(), Dirs::at(&root)), root)
    }

    #[test]
    fn search_url_and_parse() {
        let f = Fake::default();
        f.push(200, &[], LIST);
        let (t, _) = tmx(f, "search");
        let page = t
            .search(&Search { name: Some("Short 160".into()), author: Some("Karj&N".into()), environment: Some(Environment::Stadium), count: Some(500), after: Some(9), order: None })
            .unwrap();
        let url = t.http.inner.requests.borrow()[0].clone();
        assert!(url.starts_with("https://tmnf.exchange/api/tracks?fields=TrackId,"), "{url}");
        assert!(url.contains("&name=Short%20160&author=Karj%26N&environment=6&count=100&order1=2&after=9"), "{url}");
        assert!(page.more && page.results.len() == 2);
        let r = &page.results[0];
        assert_eq!((r.track_id, r.author(), r.author_time, r.environment()), (13809065, "KarjeN", 21830, Some(Environment::Stadium)));
        assert_eq!(page.results[1].wr_replay.as_ref().unwrap().replay_id, 77);
        assert_eq!(page.results[1].track_name, "Op//SL!D_25\"");
    }

    #[test]
    fn second_identical_search_comes_from_the_cache() {
        let f = Fake::default();
        f.push(200, &[], LIST);
        let (t, _) = tmx(f, "cached");
        let s = Search { name: Some("x".into()), ..Default::default() };
        t.search(&s).unwrap();
        t.search(&s).unwrap();
        assert_eq!(t.http.inner.requests.borrow().len(), 1);
    }

    #[test]
    fn info_of_unknown_track() {
        let f = Fake::default();
        f.push(200, &[], r#"{"More":false,"Results":[]}"#);
        let (t, _) = tmx(f, "info");
        assert!(t.info(1).unwrap_err().to_string().contains("does not exist"));
    }

    #[test]
    fn html_instead_of_a_track_is_rejected_and_not_kept() {
        let f = Fake::default();
        f.push(200, &[], "<html>error</html>");
        let (t, root) = tmx(f, "html");
        assert!(t.download_track(5).is_err());
        assert!(!t.dirs().track_file(Site::Tmnf, 5).exists());
        assert!(!root.join("data").join("downloads").join("Tracks").join("Challenges").join("Downloaded").join("TMX-tmnf").join("5.Challenge.Gbx").exists());
    }

    #[test]
    fn not_found_message() {
        let f = Fake::default();
        f.push(404, &[], "");
        let (t, _) = tmx(f, "404");
        assert!(t.download_track(5).unwrap_err().to_string().contains("not found"));
    }

    #[test]
    fn replays_parse() {
        let f = Fake::default();
        f.push(200, &[], r#"{"More":false,"Results":[{"ReplayId":9,"ReplayTime":21000,"Position":0,"ReplayAt":"2026-12-01T10:00:00","User":{"Name":"Someone"}}]}"#);
        let (t, _) = tmx(f, "replays");
        let r = t.replays(13809065, 5).unwrap();
        assert_eq!((r[0].replay_id, r[0].replay_time, r[0].position), (9, 21000, 0));
        assert!(t.http.inner.requests.borrow()[0].contains("/api/replays?trackid=13809065&best=1&count=5&fields="));
    }
}
