//! Version index (docs/PLUGIN-API.md 11.2): the reader picks the newest loadable entry per product, and which download
//! links a source may point to.

use std::path::PathBuf;

use serde_json::Value;
use tmf_update::Version;

use super::package::ABI;

/// Hosts a download may come from when the index itself is on https (spec 11.2): the GitHub hosts and the
/// project's Pages host.
fn download_host(h: &str) -> bool {
    tmf_net::budget::is_github(h)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub id: String,
    pub name: String,
    pub author: String,
    pub kind: String,
    pub description: String,
    /// The version key without `+<platform>`; must equal `plugin.json` `version` after the download.
    pub version_text: String,
    pub version: Version,
    pub platform: String,
    pub url: String,
    pub sha256: String,
    pub changelog: String,
    /// `min_host` of the index entry, if any.
    pub min_host: Option<Version>,
    /// The index this entry came from; decides which links are allowed.
    pub source: String,
    /// `icon_link` of the product; loaded only for hub entries (`hub::icon_allowed`).
    pub icon_link: String,
    /// `banner_link` of the product, a 16:9 picture; empty when the index names none. Rules as for the icon.
    pub banner_link: String,
    /// `published` of the version, seconds since 1970.
    #[allow(dead_code, reason = "for the news on the start page")]
    pub published: Option<i64>,
}

impl Offer {
    /// `Some(v)`: the entry needs a newer OpenTMF than `host`.
    pub fn needs_host(&self, host: &Version) -> Option<&Version> {
        self.min_host.as_ref().filter(|m| !host.satisfies_min(m))
    }
}

fn text(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").chars().take(600).collect()
}

fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The newest loadable entry of every product of an index document: only entries of `platform` or `any` (our own wins
/// at equal version), only abi 1, sorted by the version before `+` with semver precedence, newest wins. Malformed
/// entries are skipped.
pub fn read_index(json: &[u8], source: &str, platform: &str) -> Result<Vec<Offer>, String> {
    let doc: Value = serde_json::from_slice(json).map_err(|e| format!("the index is not valid JSON ({e})"))?;
    read_index_doc(&doc, source, platform)
}

/// [`read_index`] of a parsed document (the `opentmf` block of the hub index).
pub fn read_index_doc(doc: &Value, source: &str, platform: &str) -> Result<Vec<Offer>, String> {
    if doc.get("api").and_then(Value::as_u64) != Some(1) || doc.get("game").and_then(Value::as_str) != Some("OpenTMF") {
        return Err("not an OpenTMF index (api 1, game \"OpenTMF\")".into());
    }
    let products = doc.get("products").and_then(Value::as_object).ok_or("the index has no products")?;
    let mut out = Vec::new();
    for (id, p) in products {
        if !super::package::valid_id(id) {
            continue;
        }
        let Some(versions) = p.get("versions").and_then(Value::as_object) else { continue };
        let mut best: Option<Offer> = None;
        for (key, e) in versions {
            let Some((version_text, suffix)) = key.split_once('+') else { continue };
            let entry_platform = e.get("platform").and_then(Value::as_str).unwrap_or("");
            if entry_platform != suffix || (entry_platform != platform && entry_platform != "any") {
                continue;
            }
            if e.get("abi").and_then(Value::as_u64) != Some(ABI) {
                continue;
            }
            let Some(version) = Version::parse(version_text).filter(|v| v.to_string() == version_text) else { continue };
            let url = text(e, "download_link");
            let sha256 = text(e, "hash_sha256").to_ascii_lowercase();
            if url.is_empty() || !is_sha256(&sha256) {
                continue;
            }
            let min_host = match e.get("min_host").and_then(Value::as_str) {
                None => None,
                Some(m) => match Version::parse(m) {
                    Some(v) => Some(v),
                    None => continue,
                },
            };
            let offer = Offer {
                id: id.clone(),
                name: Some(text(p, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| id.clone()),
                author: text(p, "author"),
                kind: text(p, "kind"),
                description: text(p, "description"),
                version_text: version_text.to_string(),
                version,
                platform: entry_platform.to_string(),
                url,
                sha256,
                changelog: text(e, "changelog"),
                min_host,
                source: source.to_string(),
                icon_link: text(p, "icon_link"),
                banner_link: text(p, "banner_link"),
                published: super::hub::parse_iso(&text(e, "published")),
            };
            if best.as_ref().is_none_or(|b| better(&offer, b, platform)) {
                best = Some(offer);
            }
        }
        out.extend(best);
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
    Ok(out)
}

/// `a` beats `b`: higher version, at equal version the entry of our own platform.
pub fn better(a: &Offer, b: &Offer, platform: &str) -> bool {
    a.version > b.version || (a.version == b.version && a.platform == platform && b.platform != platform)
}

/// The newest offer per id over several indexes (the first index wins at an exact tie).
pub fn merge(offers: Vec<Offer>, platform: &str) -> Vec<Offer> {
    let mut out: Vec<Offer> = Vec::new();
    for o in offers {
        match out.iter_mut().find(|x| x.id == o.id) {
            Some(x) => {
                if better(&o, x, platform) {
                    *x = o;
                }
            }
            None => out.push(o),
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
    out
}

pub fn is_file_url(u: &str) -> bool {
    u.len() >= 7 && u[..7].eq_ignore_ascii_case("file://")
}

pub fn is_https_url(u: &str) -> bool {
    u.len() >= 8 && u[..8].eq_ignore_ascii_case("https://")
}

/// Index URLs the launcher accepts: `https://` and, for local testing, `file://`.
pub fn valid_source(u: &str) -> Result<(), String> {
    if u.len() > 1024 || u.chars().any(|c| c.is_control() || c == ' ') {
        return Err("not a plain URL".into());
    }
    if is_https_url(u) {
        return host_of(u).map(|_| ()).ok_or_else(|| "not a valid https URL".into());
    }
    if is_file_url(u) {
        return file_url_path(u).map(|_| ()).ok_or_else(|| "not a valid file URL".into());
    }
    Err("only https:// and file:// URLs are accepted".into())
}

/// Host of an `https://` URL; `None` for user info, ports and anything that is not a plain host name.
pub fn host_of(u: &str) -> Option<String> {
    if !is_https_url(u) {
        return None;
    }
    let rest = &u[8..];
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = &rest[..end];
    let ok = !host.is_empty()
        && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        && !host.starts_with(['.', '-'])
        && !host.ends_with(['.', '-']);
    ok.then(|| host.to_ascii_lowercase())
}

/// Whether the index at `source` may link to `link`: from an https index only https links on the download hosts; a
/// `file://` index may also use `file://` links (local tests).
pub fn link_allowed(source: &str, link: &str) -> Result<(), String> {
    if link.len() > 1024 || link.chars().any(|c| c.is_control() || c == ' ') || link.contains("/../") {
        return Err("the download link is not a plain URL".into());
    }
    if is_file_url(link) {
        return if is_file_url(source) && file_url_path(link).is_some() {
            Ok(())
        } else {
            Err("file:// links are only allowed in a file:// index".into())
        };
    }
    match host_of(link) {
        Some(h) if download_host(&h) => Ok(()),
        Some(h) => Err(format!("downloads from {h} are not allowed")),
        None => Err("the download link must be an https:// link".into()),
    }
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(h, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Local path of a `file://` URL (`file:///C:/dir/x.json`, `file:///home/u/x.json`).
pub fn file_url_path(u: &str) -> Option<PathBuf> {
    if !is_file_url(u) {
        return None;
    }
    let rest = &u[7..];
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let path = percent_decode(rest)?;
    let b = path.as_bytes();
    let path = if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' { &path[1..] } else { &path[..] };
    (!path.is_empty() && path != "/" && !path.contains('\0')).then(|| PathBuf::from(path))
}

/// `file://` URL of a local path, for tests.
#[cfg(test)]
pub fn path_to_file_url(p: &std::path::Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let enc: String = s
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~/:".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }
        })
        .collect();
    if enc.starts_with('/') { format!("file://{enc}") } else { format!("file:///{enc}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

    fn entry(platform: &str, abi: u64, extra: &str) -> String {
        format!(
            r#"{{"platform":"{platform}","abi":{abi},"executable":"plugin.json","dependencies":[],
            "download_link":"https://github.com/x/y/releases/download/v1/p-{platform}.zip","hash_sha256":"{HASH}"{extra}}}"#
        )
    }

    fn doc(versions: &[(&str, String)]) -> Vec<u8> {
        let v: Vec<String> = versions.iter().map(|(k, e)| format!("\"{k}\":{e}")).collect();
        format!(
            r#"{{"api":1,"game":"OpenTMF","products":{{"wr-hunter":{{"name":"WR Hunter","author":"A","kind":"native",
            "versions":{{{}}}}}}}}}"#,
            v.join(",")
        )
        .into_bytes()
    }

    fn pick(versions: &[(&str, String)], platform: &str) -> Option<Offer> {
        read_index(&doc(versions), &format!("https://{}/i.json", tmf_net::budget::pages_host()), platform).unwrap().into_iter().next()
    }

    #[test]
    fn newest_of_our_platform_or_any_wins() {
        let v = [
            ("0.3.0+windows-x64", entry("windows-x64", 1, "")),
            ("0.3.0+linux-x64", entry("linux-x64", 1, "")),
            ("0.4.0+linux-x64", entry("linux-x64", 1, "")),
            ("0.3.5+android-arm64", entry("android-arm64", 1, "")),
        ];
        let o = pick(&v, "windows-x64").unwrap();
        assert_eq!((o.version_text.as_str(), o.platform.as_str()), ("0.3.0", "windows-x64"));
        assert_eq!(pick(&v, "linux-x64").unwrap().version_text, "0.4.0");
        assert!(pick(&v, "macos-arm64").is_none(), "nothing for a platform without entries");
    }

    #[test]
    fn plus_suffix_does_not_raise_the_version_and_own_platform_beats_any() {
        let v = [("0.3.0+any", entry("any", 1, "")), ("0.3.0+windows-x64", entry("windows-x64", 1, ""))];
        assert_eq!(pick(&v, "windows-x64").unwrap().platform, "windows-x64");
        assert_eq!(pick(&v, "linux-x64").unwrap().platform, "any");
        // "0.3.0+windows-x64" must not outrank "0.3.1+any" by its build metadata.
        let v = [("0.3.0+windows-x64", entry("windows-x64", 1, "")), ("0.3.1+any", entry("any", 1, ""))];
        assert_eq!(pick(&v, "windows-x64").unwrap().version_text, "0.3.1");
    }

    #[test]
    fn semver_precedence_with_pre_releases() {
        let v = [
            ("1.0.0-rc.1+any", entry("any", 1, "")),
            ("1.0.0+any", entry("any", 1, "")),
            ("0.9.9+any", entry("any", 1, "")),
        ];
        assert_eq!(pick(&v, "windows-x64").unwrap().version_text, "1.0.0");
        let v = [("1.0.0-beta.2+any", entry("any", 1, "")), ("1.0.0-beta.11+any", entry("any", 1, ""))];
        assert_eq!(pick(&v, "windows-x64").unwrap().version_text, "1.0.0-beta.11");
        let v = [("1.0.0-rc.1+any", entry("any", 1, "")), ("0.9.0+any", entry("any", 1, ""))];
        assert_eq!(pick(&v, "windows-x64").unwrap().version_text, "1.0.0-rc.1", "a pre-release still beats an older release");
        let v = [("0.10.0+any", entry("any", 1, "")), ("0.9.0+any", entry("any", 1, ""))];
        assert_eq!(pick(&v, "windows-x64").unwrap().version_text, "0.10.0", "numeric, not text order");
    }

    #[test]
    fn unloadable_abi_and_malformed_entries_are_skipped() {
        let v = [
            ("2.0.0+any", entry("any", 2, "")),
            ("1.5.0+any", entry("linux-x64", 1, "")),
            ("1.4.0", entry("any", 1, "")),
            ("1.3.0+any", entry("any", 1, "").replace(HASH, "abc")),
            ("1.2.0+any", entry("any", 1, "")),
        ];
        assert_eq!(pick(&v, "windows-x64").unwrap().version_text, "1.2.0");
        assert!(pick(&[("2.0.0+any", entry("any", 2, ""))], "windows-x64").is_none());
    }

    #[test]
    fn min_host_disables_the_entry() {
        let host = Version::parse("0.3.1").unwrap();
        let v = [("1.0.0+any", entry("any", 1, r#","min_host":"0.4.0""#))];
        let o = pick(&v, "windows-x64").unwrap();
        assert_eq!(o.needs_host(&host).unwrap().to_string(), "0.4.0");
        let v = [("1.0.0+any", entry("any", 1, r#","min_host":"0.3.1""#))];
        assert!(pick(&v, "windows-x64").unwrap().needs_host(&host).is_none());
        let dev = Version::parse("0.4.0-dev").unwrap();
        let v = [("1.0.0+any", entry("any", 1, r#","min_host":"0.4.0""#))];
        assert!(pick(&v, "windows-x64").unwrap().needs_host(&dev).is_none(), "a development build counts as its release");
    }

    #[test]
    fn foreign_documents_are_refused() {
        assert!(read_index(b"{}", "s", "any").is_err());
        assert!(read_index(br#"{"api":1,"game":"Horizon","products":{}}"#, "s", "any").is_err());
        assert!(read_index(b"nope", "s", "any").is_err());
    }

    #[test]
    fn merge_takes_the_newest_over_indexes() {
        let a = pick(&[("0.3.0+windows-x64", entry("windows-x64", 1, ""))], "windows-x64").unwrap();
        let mut b = pick(&[("0.4.0+any", entry("any", 1, ""))], "windows-x64").unwrap();
        b.source = "file:///other".into();
        let m = merge(vec![a, b], "windows-x64");
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].version_text, "0.4.0");
    }

    #[test]
    fn download_links_are_pinned_to_the_allowed_hosts() {
        let idx = format!("https://{}/i.json", tmf_net::budget::pages_host());
        for ok in [
            "https://github.com/a/b/releases/download/v1/x.zip",
            "https://release-assets.githubusercontent.com/x/y?z=1",
            "https://objects.githubusercontent.com/x",
            &format!("https://{}/p/x.zip", tmf_net::budget::pages_host()),
            "HTTPS://GitHub.com/a/b.zip",
        ] {
            assert!(link_allowed(&idx, ok).is_ok(), "{ok}");
        }
        for bad in [
            "http://github.com/a.zip",
            "https://evil.example/a.zip",
            "https://github.com.evil.example/a.zip",
            "https://github.com@evil.example/a.zip",
            "https://evil.example/github.com/a.zip",
            "https://github.com:444/a.zip",
            concat!("https://user", "@", "github.com/a.zip"),
            "https://github.com/a/../b.zip",
            "https://github.com/a b.zip",
            "ftp://github.com/a.zip",
            "file:///C:/x.zip",
            "https://",
        ] {
            assert!(link_allowed(&idx, bad).is_err(), "{bad}");
        }
        assert!(link_allowed("file:///C:/i/index.json", "file:///C:/i/x.zip").is_ok());
        assert!(link_allowed("file:///C:/i/index.json", "https://github.com/a.zip").is_ok());
        assert!(link_allowed("file:///C:/i/index.json", "https://evil.example/a.zip").is_err());
    }

    #[test]
    fn source_urls_and_file_urls() {
        assert!(valid_source(&format!("https://{}/plugins/index.json", tmf_net::budget::pages_host())).is_ok());
        assert!(valid_source("file:///C:/tmp/index.json").is_ok());
        for bad in ["http://x.example/i.json", "ftp://x/i", "x", "", "https://", "https://a b/i.json", "file://"] {
            assert!(valid_source(bad).is_err(), "{bad}");
        }
        assert_eq!(file_url_path("file:///C:/a%20b/i.json").unwrap(), PathBuf::from("C:/a b/i.json"));
        assert_eq!(file_url_path("file:///home/u/i.json").unwrap(), PathBuf::from("/home/u/i.json"));
        let p = std::path::Path::new("C:\\Temp\\a b\\i.json");
        assert_eq!(file_url_path(&path_to_file_url(p)).unwrap(), PathBuf::from("C:/Temp/a b/i.json"));
    }
}
