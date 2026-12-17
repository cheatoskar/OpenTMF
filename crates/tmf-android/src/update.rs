//! Update notice of the app (own feature, not in the original; same rules as the PC launcher): one anonymous request for
//! the latest GitHub release at start, and only after "Update" the download of `opentmf.apk`, checked against
//! `SHA256SUMS.txt` of the same release, for the system's package installer (the player confirms there). Every
//! failure only goes to the log. Plain Rust, tested on the host; the installer is opened by `intent::install_apk`.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use tmf_update::net::Client;
use tmf_update::release::{APK_ASSET, SUMS_ASSET};
use tmf_update::{Release, Source, Version, sums};

const USER_AGENT: &str = "OpenTMF-Android";
const MAX_SUMS: u64 = 64 << 10;
const MAX_APK: u64 = 512 << 20;
/// File name of the verified download; `ApkProvider` (java/) serves exactly this file of `update/`.
pub const APK_FILE: &str = "opentmf.apk";

pub enum Msg {
    /// A newer release with an APK and checksums.
    Found(Release),
    /// The verified APK.
    Ready(PathBuf),
    Failed(String),
}

pub fn client() -> Client {
    // Developer hook (`env.txt`): a fake release served by the PC through `adb reverse tcp:<port> tcp:<port>`.
    let source = std::env::var("TMF_UPDATE_TEST_PORT").ok().and_then(|p| p.trim().parse().ok()).map_or_else(Source::github, Source::loopback);
    Client { user_agent: USER_AGENT, source }
}

pub fn current() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Version { major: 0, minor: 0, patch: 0, pre: Vec::new() })
}

/// The release is offered: newer than the app, not skipped with "Later", with both assets.
pub fn offered(r: &Release, current: &Version, skipped: Option<&str>) -> bool {
    let skipped = skipped.and_then(Version::parse).is_some_and(|s| s == r.version);
    r.version > *current && !skipped && r.asset(APK_ASSET).is_some() && r.asset(SUMS_ASSET).is_some()
}

/// Folder of the download inside the app's private storage (`<internal>/update`).
pub fn dir(internal: &Path) -> PathBuf {
    internal.join("update")
}

pub fn start_check(client: Client, skipped: Option<String>) -> Receiver<Msg> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let msg = match client.fetch_latest(&[APK_ASSET, SUMS_ASSET]) {
            Ok(r) if offered(&r, &current(), skipped.as_deref()) => Msg::Found(r),
            Ok(r) => Msg::Failed(format!("latest release {} not offered (app {})", r.version, current())),
            Err(e) => Msg::Failed(e),
        };
        let _ = tx.send(msg);
    });
    rx
}

pub fn start_download(client: Client, release: Release, dir: PathBuf) -> Receiver<Msg> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(match download(&client, &release, &dir) {
            Ok(p) => Msg::Ready(p),
            Err(e) => Msg::Failed(e),
        });
    });
    rx
}

/// Downloads the APK into `dir` and keeps it only if its SHA-256 is the one the release lists.
pub fn download(client: &Client, r: &Release, dir: &Path) -> Result<PathBuf, String> {
    let (Some(apk), Some(sums)) = (r.asset(APK_ASSET), r.asset(SUMS_ASSET)) else {
        return Err(format!("the release has no {APK_ASSET} with {SUMS_ASSET}"));
    };
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let sums_text = String::from_utf8(client.fetch_small(&sums.url, MAX_SUMS)?).map_err(|_| format!("{SUMS_ASSET} is not text"))?;
    let part = dir.join(format!("{APK_FILE}.part"));
    client.download(&apk.url, MAX_APK, apk.size, &part, &|_, _| {})?;
    let checked = finish(&part, &sums_text, &dir.join(APK_FILE));
    if checked.is_err() {
        let _ = std::fs::remove_dir_all(dir);
    }
    checked
}

/// Checks the downloaded `part` against the checksum list and moves it to `dest`.
pub fn finish(part: &Path, sums_text: &str, dest: &Path) -> Result<PathBuf, String> {
    sums::verify(part, sums_text, APK_ASSET)?;
    std::fs::rename(part, dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    Ok(dest.to_path_buf())
}
