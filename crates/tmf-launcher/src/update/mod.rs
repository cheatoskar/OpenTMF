//! Update check against the latest GitHub release and, on Windows, a verified in-place update of the release folder.
//! Own feature of OpenTMF (not from the original game). Network use: one anonymous GET of the latest release at start
//! (switchable), and the release assets only when the user presses "Update now". Version compare, pinned URLs,
//! downloads and checksums come from `tmf-update` (shared with the Android app); the install is launcher-only.

pub mod install;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use tmf_paths::Edition;
use tmf_update::net::Client;
use tmf_update::release::{self, SUMS_ASSET, ZIP_ASSET};
use tmf_update::{Release, Source, Version};


pub const USER_AGENT: &str = "OpenTMF-Launcher";
const WANTED: [&str; 2] = [ZIP_ASSET, SUMS_ASSET];
const MAX_SUMS: u64 = 64 << 10;
const MAX_ZIP: u64 = 1 << 30;

fn client() -> Client {
    Client { user_agent: USER_AGENT, source: Source::github() }
}

pub fn current_version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).expect("CARGO_PKG_VERSION is semver")
}

#[derive(Clone, Debug)]
pub enum CheckState {
    NotChecked,
    Checking,
    UpToDate(Version),
    Available(Box<Release>),
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Preparing,
    Downloading,
    Verifying,
    Installing,
}

#[derive(Clone, Debug)]
pub enum InstallState {
    Idle,
    Running { phase: Phase, done: u64, total: u64 },
    Failed(String),
    /// Installed; the launcher starts this program and exits.
    Restart(PathBuf),
}

enum Msg {
    Progress(Phase, u64, u64),
    Done(Result<PathBuf, String>),
}

/// The launcher's own settings (`launcher.toml` in the data folder); the game's settings files are not touched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prefs {
    pub check_on_start: bool,
    pub skipped: Option<String>,
    /// Mods page: update installed plugins and shader packs at start (`mods/auto.rs`).
    pub mods_auto_update: bool,
    /// The program to start (`crate::edition`); `None`: not chosen yet.
    pub edition: Option<Edition>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self { check_on_start: true, skipped: None, mods_auto_update: true, edition: None }
    }
}

impl Prefs {
    pub fn parse(text: &str) -> Self {
        let cfg = tmf_paths::Config::parse(text);
        Self {
            check_on_start: cfg.get("check_updates_on_start").is_none_or(|v| v != "false"),
            skipped: cfg.get("skipped_version").and_then(Version::parse).map(|v| v.to_string()),
            mods_auto_update: cfg.get("mods_auto_update").is_none_or(|v| v != "false"),
            edition: cfg.get("edition").and_then(crate::edition::from_word),
        }
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path).map(|t| Prefs::parse(&t)).unwrap_or_default()
    }

    pub fn to_text(&self) -> String {
        let mut out = String::from("# OpenTMF launcher\n");
        out.push_str(&format!("check_updates_on_start = {}\n", self.check_on_start));
        out.push_str(&format!("mods_auto_update = {}\n", self.mods_auto_update));
        if let Some(e) = self.edition {
            out.push_str(&format!("edition = \"{}\"\n", crate::edition::word(e)));
        }
        if let Some(v) = &self.skipped {
            out.push_str(&format!("skipped_version = \"{v}\"\n"));
        }
        out
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, self.to_text()).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
    }
}

pub fn prefs_file() -> Option<PathBuf> {
    tmf_paths::shared_dir().map(|d| d.join("launcher.toml"))
}

/// The folder a direct update may replace: the launcher must run as `OpenTMF.exe` next to `tmf-client.exe`
/// (the release ZIP layout), never from a build tree or the data folder.
pub fn install_dir() -> Result<PathBuf, String> {
    if !cfg!(windows) {
        return Err("Direct update is only available on Windows.".into());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let not_release = || "Direct update works only in the OpenTMF folder from the release ZIP.".to_string();
    let name = exe.file_name().and_then(|n| n.to_str()).ok_or_else(not_release)?;
    let dir = exe.parent().ok_or_else(not_release)?.to_path_buf();
    if !name.eq_ignore_ascii_case(install::LAUNCHER_EXE) || !dir.join("tmf-client.exe").is_file() {
        return Err(not_release());
    }
    if tmf_paths::shared_dir().is_some_and(|d| dir.starts_with(d)) {
        return Err(not_release());
    }
    Ok(dir)
}

/// Shows a text file that came with OpenTMF.
pub fn open_text(file: &Path) -> Result<(), String> {
    // Markdown has no program of its own on most Windows systems.
    #[cfg(windows)]
    let program = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from).join(r"System32\notepad.exe");
    #[cfg(target_os = "macos")]
    let program = "/usr/bin/open";
    #[cfg(not(any(windows, target_os = "macos")))]
    let program = "xdg-open";
    std::process::Command::new(program).arg(file).spawn().map(drop).map_err(|e| e.to_string())
}

/// Opens a release page of the repository in the default browser; other URLs are refused.
pub fn open_release_page(url: &str) -> Result<(), String> {
    let url = release::pinned(url, "https://github.com/cheatoskar/OpenTMF/").ok_or("refused URL")?;
    #[cfg(windows)]
    let mut cmd = {
        let sys = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let mut c = std::process::Command::new(sys.join(r"System32\rundll32.exe"));
        c.arg("url.dll,FileProtocolHandler").arg(&url);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("/usr/bin/open");
        c.arg(&url);
        c
    };
    #[cfg(not(any(windows, target_os = "macos")))]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(&url);
        c
    };
    cmd.spawn().map(|_| ()).map_err(|e| e.to_string())
}

pub struct Updater {
    pub prefs: Prefs,
    prefs_path: Option<PathBuf>,
    pub prefs_err: Option<String>,
    pub check: CheckState,
    check_rx: Option<Receiver<Result<Release, String>>>,
    /// A manual check shows a newer release even if "Later" skipped it.
    manual: bool,
    pub dismissed: bool,
    pub install: InstallState,
    install_rx: Option<Receiver<Msg>>,
    pub direct: Result<PathBuf, String>,
    offline: bool,
    /// `install.json` says `updates = "tm-horizon"`: that launcher updates this install, we never look (spec 12).
    managed: bool,
}

pub const MANAGED_NOTE: &str = "This install is updated by TM Horizon.";

impl Updater {
    /// `offline` (screenshot and automated runs): no file access, no network.
    pub fn new(offline: bool) -> Self {
        let prefs_path = if offline { None } else { prefs_file() };
        let prefs = prefs_path.as_deref().map(Prefs::load).unwrap_or_default();
        let managed = !offline
            && tmf_paths::install_file().and_then(|f| crate::mods::auto::updates_value(&f)).as_deref() == Some("tm-horizon");
        let direct = if offline {
            Err(String::new())
        } else if managed {
            Err(MANAGED_NOTE.to_string())
        } else {
            install_dir()
        };
        if let Ok(dir) = &direct {
            let dir = dir.clone();
            std::thread::spawn(move || {
                // The previous launcher may still be exiting after a restart.
                for _ in 0..30 {
                    if install::cleanup(&dir) == 0 {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(500));
                }
            });
        }
        let mut u = Self {
            prefs,
            prefs_path,
            prefs_err: None,
            check: CheckState::NotChecked,
            check_rx: None,
            manual: false,
            dismissed: false,
            install: InstallState::Idle,
            install_rx: None,
            direct,
            offline,
            managed,
        };
        if !offline && u.prefs.check_on_start {
            u.start_check(false);
        }
        u
    }

    pub fn start_check(&mut self, manual: bool) {
        if self.offline || self.managed || self.check_rx.is_some() {
            return;
        }
        self.manual = manual;
        if manual {
            self.dismissed = false;
        }
        self.check = CheckState::Checking;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(client().fetch_latest(&WANTED));
        });
        self.check_rx = Some(rx);
    }

    pub fn poll(&mut self) {
        if let Some(rx) = &self.check_rx
            && let Ok(res) = rx.try_recv()
        {
            self.check_rx = None;
            let cur = current_version();
            self.check = match res {
                Ok(r) if r.version > cur => CheckState::Available(Box::new(r)),
                Ok(r) => CheckState::UpToDate(r.version),
                Err(e) => CheckState::Failed(e),
            };
        }
        if let Some(rx) = &self.install_rx {
            while let Ok(m) = rx.try_recv() {
                match m {
                    Msg::Progress(phase, done, total) => self.install = InstallState::Running { phase, done, total },
                    Msg::Done(Ok(exe)) => self.install = InstallState::Restart(exe),
                    Msg::Done(Err(e)) => self.install = InstallState::Failed(e),
                }
            }
            if !matches!(self.install, InstallState::Running { .. }) {
                self.install_rx = None;
            }
        }
    }

    pub fn available(&self) -> Option<&Release> {
        match &self.check {
            CheckState::Available(r) => Some(r),
            _ => None,
        }
    }

    /// The release the banner offers, unless hidden with "Later".
    pub fn banner_release(&self) -> Option<&Release> {
        let r = self.available()?;
        let skipped = !self.manual && self.prefs.skipped.as_deref() == Some(r.version.to_string().as_str());
        (!self.dismissed && !skipped).then_some(r)
    }

    /// "Update now" is offered: release folder, and the release carries the ZIP and its checksum list.
    pub fn can_install(&self, r: &Release) -> bool {
        self.direct.is_ok() && r.asset(ZIP_ASSET).is_some() && r.asset(SUMS_ASSET).is_some()
    }

    /// Why "Update now" is not offered here (outside screenshot runs).
    pub fn direct_note(&self) -> Option<&str> {
        match &self.direct {
            Err(e) if !self.offline => Some(e),
            _ => None,
        }
    }

    pub fn release_page(&self) -> String {
        self.available().map_or_else(|| release::RELEASES_PAGE.to_string(), |r| r.page_url.clone())
    }

    /// Hides an install error for this session without skipping the release.
    pub fn close_error(&mut self) {
        if matches!(self.install, InstallState::Failed(_)) {
            self.install = InstallState::Idle;
            self.dismissed = true;
        }
    }

    pub fn busy(&self) -> bool {
        matches!(self.install, InstallState::Running { .. } | InstallState::Restart(_))
    }

    pub fn later(&mut self) {
        self.dismissed = true;
        self.install = InstallState::Idle;
        if let Some(v) = self.available().map(|r| r.version.to_string()) {
            self.prefs.skipped = Some(v);
            self.save_prefs();
        }
    }

    pub fn set_check_on_start(&mut self, on: bool) {
        self.prefs.check_on_start = on;
        self.save_prefs();
    }

    pub fn set_mods_auto_update(&mut self, on: bool) {
        self.prefs.mods_auto_update = on;
        self.save_prefs();
    }

    pub fn set_edition(&mut self, e: Edition) {
        self.prefs.edition = Some(e);
        self.save_prefs();
    }

    fn save_prefs(&mut self) {
        if let Some(p) = &self.prefs_path {
            self.prefs_err = self.prefs.save(p).err();
        }
    }

    /// Starts download, verification and install of the offered release. `game_running`: a client started by this
    /// launcher is still open.
    pub fn start_install(&mut self, game_running: bool) {
        if self.busy() {
            return;
        }
        let Some(rel) = self.available().cloned() else { return };
        let dir = match &self.direct {
            Ok(d) => d.clone(),
            Err(e) => {
                self.install = InstallState::Failed(e.clone());
                return;
            }
        };
        if game_running {
            self.install = InstallState::Failed("The game is running; close it and try again.".into());
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.install = InstallState::Running { phase: Phase::Preparing, done: 0, total: 0 };
        std::thread::spawn(move || {
            let res = run_install(&client(), &rel, &dir, &tx);
            let _ = tx.send(Msg::Done(res));
        });
        self.install_rx = Some(rx);
    }
}

fn run_install(client: &Client, rel: &Release, dir: &Path, tx: &Sender<Msg>) -> Result<PathBuf, String> {
    let (Some(zip), Some(sums)) = (rel.asset(ZIP_ASSET), rel.asset(SUMS_ASSET)) else {
        return Err(format!("the release has no {ZIP_ASSET} with {SUMS_ASSET}"));
    };
    let busy = install::in_use(dir, &install::BLOCKING);
    if !busy.is_empty() {
        return Err(format!("{} is in use; close the game and try again", busy.join(", ")));
    }
    let staging = dir.join(format!("{}{}", install::STAGING_PREFIX, std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir(&staging).map_err(|e| format!("the OpenTMF folder is not writable ({e})"))?;
    let res = (|| {
        let sums_text = String::from_utf8(client.fetch_small(&sums.url, MAX_SUMS)?)
            .map_err(|_| format!("{SUMS_ASSET} is not text"))?;
        let zip_path = staging.join(ZIP_ASSET);
        let progress = |done, total| {
            let _ = tx.send(Msg::Progress(Phase::Downloading, done, total));
        };
        progress(0, zip.size);
        client.download(&zip.url, MAX_ZIP, zip.size, &zip_path, &progress)?;
        let _ = tx.send(Msg::Progress(Phase::Verifying, 0, 0));
        install::install_zip(&zip_path, &sums_text, dir, &staging, &|| {
            let _ = tx.send(Msg::Progress(Phase::Installing, 0, 0));
        })
    })();
    let _ = std::fs::remove_dir_all(&staging);
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(s: &str) -> Release {
        Release { version: Version::parse(s).unwrap(), page_url: release::RELEASES_PAGE.into(), assets: Vec::new() }
    }

    #[test]
    fn prefs_roundtrip_and_defaults() {
        assert_eq!(Prefs::parse(""), Prefs::default());
        assert!(Prefs::default().check_on_start);
        assert!(Prefs::default().mods_auto_update, "mods update by themselves unless turned off");
        let p = Prefs { check_on_start: false, skipped: Some("0.3.1".into()), mods_auto_update: false, edition: Some(Edition::Mods) };
        assert_eq!(Prefs::parse(&p.to_text()), p);
        assert_eq!(Prefs::parse("edition = \"something else\"\n").edition, None);
        assert!(!Prefs::parse("mods_auto_update = false\n").mods_auto_update, "a switch turned off stays off");
        assert_eq!(Prefs::parse("skipped_version = \"not a version\"\n").skipped, None);
        assert!(current_version() >= Version::parse("0.0.1").unwrap());
    }

    #[test]
    fn offline_updater_makes_no_request() {
        let u = Updater::new(true);
        assert!(matches!(u.check, CheckState::NotChecked));
        assert!(u.check_rx.is_none());
        assert!(u.banner_release().is_none());
        assert!(u.direct_note().is_none());
    }

    #[test]
    fn later_hides_only_that_version() {
        let mut u = Updater::new(true);
        u.check = CheckState::Available(Box::new(rel("99.0.0")));
        assert!(u.banner_release().is_some());
        u.later();
        assert!(u.banner_release().is_none());
        assert_eq!(u.prefs.skipped.as_deref(), Some("99.0.0"));
        u.dismissed = false;
        assert!(u.banner_release().is_none(), "skipped on the next start too");
        u.manual = true;
        assert!(u.banner_release().is_some(), "a manual check shows it again");
        u.manual = false;
        u.check = CheckState::Available(Box::new(rel("99.0.1")));
        assert!(u.banner_release().is_some(), "a newer release shows again");
    }

    #[test]
    fn release_page_is_pinned() {
        assert!(open_release_page("https://evil.example/").is_err());
        assert!(open_release_page("https://github.com/cheatoskar/OpenTMF/releases/tag/v1 & calc").is_err());
    }

    /// Full flow over a fake release server on 127.0.0.1 (no internet): latest.json, SHA256SUMS.txt and the ZIP,
    /// then install into a fake OpenTMF folder. Run with `cargo test -p tmf-launcher -- --ignored loopback`.
    #[test]
    #[ignore]
    fn loopback_end_to_end_update() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        let root = std::env::temp_dir().join(format!("tmf-launcher-e2e-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let install_dir = root.join("OpenTMF");
        std::fs::create_dir_all(&install_dir).unwrap();
        for (n, d) in [(install::LAUNCHER_EXE, "old launcher"), ("tmf-client.exe", "old client"), ("notes.txt", "mine")] {
            std::fs::write(install_dir.join(n), d).unwrap();
        }
        let zip_path = root.join(ZIP_ASSET);
        {
            let mut w = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
            let opt = zip::write::SimpleFileOptions::default();
            for (n, d) in [(install::LAUNCHER_EXE, "new launcher"), ("tmf-client.exe", "new client"), ("docs/images/a.png", "png")] {
                w.start_file(n, opt).unwrap();
                w.write_all(d.as_bytes()).unwrap();
            }
            w.finish().unwrap();
        }
        let zip_bytes = std::fs::read(&zip_path).unwrap();
        let sums = format!("{}  {ZIP_ASSET}\n", tmf_update::sums::hex(&tmf_update::sums::sha256_file(&zip_path).unwrap()));

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let base = format!("http://127.0.0.1:{port}/");
        let json = format!(
            r#"{{"tag_name":"v99.0.0","html_url":"{base}tag/v99.0.0","assets":[
                {{"name":"{ZIP_ASSET}","size":{},"browser_download_url":"{base}download/v99.0.0/{ZIP_ASSET}"}},
                {{"name":"{SUMS_ASSET}","size":{},"browser_download_url":"{base}download/v99.0.0/{SUMS_ASSET}"}}]}}"#,
            zip_bytes.len(),
            sums.len()
        );
        let server = std::thread::spawn(move || {
            for _ in 0..3 {
                let (mut s, _) = listener.accept().unwrap();
                let mut line = String::new();
                BufReader::new(&s).read_line(&mut line).unwrap();
                let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                let body: Vec<u8> = if path == "/latest.json" {
                    json.clone().into_bytes()
                } else if path.ends_with(SUMS_ASSET) {
                    sums.clone().into_bytes()
                } else if path.ends_with(ZIP_ASSET) {
                    zip_bytes.clone()
                } else {
                    Vec::new()
                };
                let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                s.write_all(head.as_bytes()).unwrap();
                s.write_all(&body).unwrap();
            }
        });

        let client = Client { user_agent: USER_AGENT, source: Source::loopback(port) };
        let r = client.fetch_latest(&WANTED).unwrap();
        assert!(r.version > current_version());
        let (tx, rx) = mpsc::channel();
        let exe = run_install(&client, &r, &install_dir, &tx).unwrap();
        server.join().unwrap();
        assert_eq!(exe, install_dir.join(install::LAUNCHER_EXE));
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "new launcher");
        assert_eq!(std::fs::read_to_string(install_dir.join("tmf-client.exe")).unwrap(), "new client");
        assert_eq!(std::fs::read_to_string(install_dir.join("docs/images/a.png")).unwrap(), "png");
        assert_eq!(std::fs::read_to_string(install_dir.join("notes.txt")).unwrap(), "mine");
        let phases: Vec<Phase> = rx.try_iter().filter_map(|m| if let Msg::Progress(p, ..) = m { Some(p) } else { None }).collect();
        assert!(phases.contains(&Phase::Downloading) && phases.contains(&Phase::Installing));
        let leftovers: Vec<_> = std::fs::read_dir(&install_dir).unwrap().flatten().map(|e| e.file_name()).collect();
        assert!(!leftovers.iter().any(|n| n.to_string_lossy().starts_with(install::STAGING_PREFIX)), "{leftovers:?}");
        let _ = std::fs::remove_dir_all(&root);
    }
}

