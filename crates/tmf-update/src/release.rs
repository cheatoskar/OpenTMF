//! The GitHub "latest release" answer, reduced to what an updater needs, with every URL pinned to the repository.

use serde::Deserialize;

use super::semver::Version;

pub const API_LATEST: &str = "https://api.github.com/repos/cheatoskar/OpenTMF/releases/latest";
pub const RELEASES_PAGE: &str = "https://github.com/cheatoskar/OpenTMF/releases/latest";
pub const PAGE_PREFIX: &str = "https://github.com/cheatoskar/OpenTMF/releases/";
pub const DOWNLOAD_PREFIX: &str = "https://github.com/cheatoskar/OpenTMF/releases/download/";

pub const ZIP_ASSET: &str = "opentmf-windows-x64.zip";
pub const APK_ASSET: &str = "opentmf.apk";
pub const SUMS_ASSET: &str = "SHA256SUMS.txt";

/// Where the release comes from. Only [`Source::github`] in builds for players; [`Source::loopback`] serves a fake
/// release from the developer's own machine (Android: `adb reverse`) and never leaves the device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub api: String,
    pub page_prefix: String,
    pub download_prefix: String,
    pub https_only: bool,
}

impl Source {
    pub fn github() -> Source {
        Source {
            api: API_LATEST.into(),
            page_prefix: PAGE_PREFIX.into(),
            download_prefix: DOWNLOAD_PREFIX.into(),
            https_only: true,
        }
    }

    /// `http://127.0.0.1:<port>/latest.json`, assets below `http://127.0.0.1:<port>/download/`.
    pub fn loopback(port: u16) -> Source {
        let base = format!("http://127.0.0.1:{port}/");
        Source {
            api: format!("{base}latest.json"),
            page_prefix: base.clone(),
            download_prefix: format!("{base}download/"),
            https_only: false,
        }
    }
}

#[derive(Deserialize)]
struct ApiRelease {
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<ApiAsset>,
}

#[derive(Deserialize)]
struct ApiAsset {
    name: String,
    #[serde(default)]
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub url: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    /// Release page (notes and manual download).
    pub page_url: String,
    /// The asset of each wanted name, `None` if missing, listed twice or outside the repository.
    pub assets: Vec<(String, Option<Asset>)>,
}

impl Release {
    pub fn asset(&self, name: &str) -> Option<&Asset> {
        self.assets.iter().find(|(n, _)| n == name).and_then(|(_, a)| a.as_ref())
    }
}

/// Plain URL characters only, so a URL handed to a browser or installer can never carry quotes, spaces or controls.
fn plain_url(u: &str) -> bool {
    u.len() <= 512 && u.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~/:%?=&+#".contains(&b))
}

/// `u` if it lies below `prefix` (which pins scheme, host and repository).
pub fn pinned(u: &str, prefix: &str) -> Option<String> {
    (u.starts_with(prefix) && u.len() > prefix.len() && plain_url(u) && !u.contains("/../")).then(|| u.to_string())
}

/// Parses the API answer; `wanted` are the asset names the caller needs.
pub fn parse(json: &[u8], source: &Source, wanted: &[&str]) -> Result<Release, String> {
    let r: ApiRelease = serde_json::from_slice(json).map_err(|e| format!("unexpected answer from GitHub ({e})"))?;
    if r.draft || r.prerelease {
        return Err("no stable release published".into());
    }
    let version = Version::parse(&r.tag_name).ok_or_else(|| "the latest release tag is not a version".to_string())?;
    let page_url = pinned(&r.html_url, &source.page_prefix).unwrap_or_else(|| RELEASES_PAGE.to_string());
    let asset = |name: &str| {
        let mut hits = r.assets.iter().filter(|a| a.name == name);
        let a = hits.next()?;
        if hits.next().is_some() {
            return None;
        }
        Some(Asset { url: pinned(&a.browser_download_url, &source.download_prefix)?, size: a.size })
    };
    let assets = wanted.iter().map(|n| (n.to_string(), asset(n))).collect();
    Ok(Release { version, page_url, assets })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
        "tag_name": "v0.2.0",
        "html_url": "https://github.com/cheatoskar/OpenTMF/releases/tag/v0.2.0",
        "draft": false, "prerelease": false, "body": "notes",
        "assets": [
            {"name": "opentmf-windows-x64.zip", "size": 123,
             "browser_download_url": "https://github.com/cheatoskar/OpenTMF/releases/download/v0.2.0/opentmf-windows-x64.zip"},
            {"name": "SHA256SUMS.txt", "size": 90,
             "browser_download_url": "https://github.com/cheatoskar/OpenTMF/releases/download/v0.2.0/SHA256SUMS.txt"},
            {"name": "opentmf.apk", "size": 5,
             "browser_download_url": "https://github.com/cheatoskar/OpenTMF/releases/download/v0.2.0/opentmf.apk"}
        ]
    }"#;

    const WANTED: [&str; 3] = [ZIP_ASSET, APK_ASSET, SUMS_ASSET];

    #[test]
    fn parses_release_and_assets() {
        let r = parse(SAMPLE.as_bytes(), &Source::github(), &WANTED).unwrap();
        assert_eq!(r.version.to_string(), "0.2.0");
        assert_eq!(r.page_url, "https://github.com/cheatoskar/OpenTMF/releases/tag/v0.2.0");
        assert_eq!(r.asset(ZIP_ASSET).unwrap().size, 123);
        assert_eq!(r.asset(APK_ASSET).unwrap().size, 5);
        assert!(r.asset(SUMS_ASSET).unwrap().url.ends_with("/SHA256SUMS.txt"));
        assert!(r.asset("other.bin").is_none());
    }

    #[test]
    fn foreign_or_odd_urls_are_dropped() {
        let evil = SAMPLE
            .replace("https://github.com/cheatoskar/OpenTMF/releases/download/v0.2.0/opentmf-windows-x64.zip", "http://github.com/cheatoskar/OpenTMF/releases/download/v0.2.0/opentmf-windows-x64.zip")
            .replace("https://github.com/cheatoskar/OpenTMF/releases/download/v0.2.0/opentmf.apk", "https://evil.example/cheatoskar/OpenTMF/releases/download/opentmf.apk")
            .replace("https://github.com/cheatoskar/OpenTMF/releases/tag/v0.2.0", "https://github.com/cheatoskar/OpenTMF/releases/tag/a b^&calc");
        let r = parse(evil.as_bytes(), &Source::github(), &WANTED).unwrap();
        assert!(r.asset(ZIP_ASSET).is_none());
        assert!(r.asset(APK_ASSET).is_none());
        assert!(r.asset(SUMS_ASSET).is_some());
        assert_eq!(r.page_url, RELEASES_PAGE);
        assert!(pinned("https://github.com/cheatoskar/OpenTMF/releases/download/../../x", DOWNLOAD_PREFIX).is_none());
        assert!(pinned("https://github.com/cheatoskar/OpenTMF.evil/releases/download/x", DOWNLOAD_PREFIX).is_none());
    }

    #[test]
    fn loopback_source_pins_to_itself() {
        let src = Source::loopback(8765);
        let json = SAMPLE.replace("https://github.com/cheatoskar/OpenTMF/releases/download/", "http://127.0.0.1:8765/download/");
        let r = parse(json.as_bytes(), &src, &WANTED).unwrap();
        assert_eq!(r.asset(APK_ASSET).unwrap().url, "http://127.0.0.1:8765/download/v0.2.0/opentmf.apk");
        assert!(parse(SAMPLE.as_bytes(), &src, &WANTED).unwrap().asset(APK_ASSET).is_none(), "GitHub URLs are not loopback");
        assert!(parse(json.as_bytes(), &Source::github(), &WANTED).unwrap().asset(APK_ASSET).is_none(), "and the reverse");
    }

    #[test]
    fn rejects_drafts_bad_tags_and_garbage() {
        let g = Source::github();
        assert!(parse(SAMPLE.replace("\"prerelease\": false", "\"prerelease\": true").as_bytes(), &g, &WANTED).is_err());
        assert!(parse(SAMPLE.replace("v0.2.0\",\n        \"html_url", "nightly\",\n        \"html_url").as_bytes(), &g, &WANTED).is_err());
        assert!(parse(b"<html>rate limited</html>", &g, &WANTED).is_err());
        let dup = SAMPLE.replace("\"opentmf.apk\"", "\"SHA256SUMS.txt\"");
        assert!(parse(dup.as_bytes(), &g, &WANTED).unwrap().asset(SUMS_ASSET).is_none());
    }
}
