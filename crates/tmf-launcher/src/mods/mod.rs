//! State of the Mods page: installed packages, `profile.json`, index sources and the background install job.
//! Own feature of OpenTMF (docs/PLUGIN-API.md 11.3), no counterpart in the original game.

pub mod auto;
pub mod hub;
pub mod index;
pub mod install;
pub mod origin;
pub mod package;
pub mod profile;
#[cfg(test)]
mod plugtest;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use serde_json::Value;
use tmf_update::Version;

use index::Offer;
use origin::Origin;
use package::{Package, platform_key};
use profile::Profile;

const MAX_SOURCES: usize = 8;
const MAX_ICON_FILE: u64 = 512 << 10;
const MAX_ICON_SIDE: u32 = 512;
const MAX_COVER_FILE: u64 = 2 << 20;
const MAX_COVER_SIDE: u32 = 2048;
const MAX_HUB_ICON_SIDE: u32 = 1024;
const HUB_ICON_SIDE: u32 = 96;

/// `<data>` for plugins, as the game host resolves it: `TMF_PLUGIN_DATA` (tests, plugin developers), else the data
/// folder. Screenshot runs read only from `TMF_PLUGIN_DATA`, so the player's real mods never appear in an image.
pub fn plugin_data_dir(shot: bool) -> Option<PathBuf> {
    match std::env::var_os("TMF_PLUGIN_DATA") {
        Some(d) => Some(PathBuf::from(d)),
        None if shot => None,
        None => tmf_paths::shared_dir(),
    }
}

pub fn host_version() -> Version {
    crate::update::current_version()
}

pub fn written_by() -> String {
    format!("OpenTMF Launcher {}", env!("CARGO_PKG_VERSION"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Confirm {
    /// Turn a package on; its rights are shown first.
    Enable(String),
    Remove(String),
    #[cfg(not(target_os = "android"))]
    Zip,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    On,
    Off,
    Failed(String),
    NeedsRestart,
}

/// The automatic update of this launcher start (`auto.rs`).
#[derive(Clone, Debug, PartialEq)]
pub enum AutoState {
    /// Not decided yet (the launcher calls [`ModsState::auto_update`] every frame).
    Pending,
    /// Reading the index sources.
    Index,
    /// Installing these entries one after the other.
    Installing(Vec<Offer>),
    Done,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IndexState {
    NotLoaded,
    Loading,
    Loaded,
}

enum Msg {
    Index(Vec<Offer>, Vec<String>),
    Progress(u64, u64),
    Done(Result<Finished, String>),
}

enum Finished {
    /// Package id, where it came from, and the line for the player.
    Installed(String, Origin, String),
    Ask(Box<Ask>),
}

/// What to install again once the player agrees.
#[derive(Clone, Debug)]
pub enum Again {
    Offer(Box<Offer>),
    #[cfg(not(target_os = "android"))]
    Zip(PathBuf),
}

/// An update that waits for the player's yes to its new rights.
#[derive(Clone, Debug)]
pub struct Ask {
    pub new: install::NewRights,
    pub again: Again,
}

pub struct ModsState {
    shot: bool,
    plugins_dir: Option<PathBuf>,
    pub packages: Vec<Package>,
    /// Installed updates the game uses from its next start: package id to version.
    pub waiting: BTreeMap<String, String>,
    pub profile: Profile,
    pub profile_err: Option<String>,
    pub sources: Vec<String>,
    /// The built-in TM Horizon hub source is on (`sources.json` `hub`, default on).
    pub hub_on: bool,
    pub(crate) hub: hub::HubSource,
    /// The page has read the index once at this start (the automatic update may have done it before).
    page_loaded: bool,
    pub new_source: String,
    pub source_err: Option<String>,
    pub offers: Vec<Offer>,
    pub index_state: IndexState,
    pub index_errors: Vec<String>,
    pub confirm: Option<Confirm>,
    pub remove_data: bool,
    pub zip_path: String,
    /// Result of the last action: `(ok, text)`.
    pub message: Option<(bool, String)>,
    /// Packages switched while the game runs; they change at the next start.
    pub pending_restart: BTreeSet<String>,
    pub job: Option<String>,
    pub job_progress: (u64, u64),
    rx: Option<Receiver<Msg>>,
    pub running: bool,
    running_checked: Option<Instant>,
    icons: HashMap<String, Option<egui::TextureHandle>>,
    covers: HashMap<String, Option<egui::TextureHandle>>,
    /// Icons and banners of hub entries by link; `None` = not usable.
    offer_icons: HashMap<String, Option<egui::TextureHandle>>,
    icons_requested: BTreeSet<String>,
    icon_rx: Option<Receiver<(String, Option<egui::ColorImage>)>>,
    pub auto: AutoState,
    /// The running job was started by the automatic update.
    auto_job: bool,
    /// The running queue is the player's "Update all".
    by_hand: bool,
    /// Results of the automatic update: `(ok, text)`, shown together when it ends.
    auto_report: Vec<(bool, String)>,
    /// Updates that want more rights than the installed version, one per package.
    pub asks: Vec<Ask>,
    /// `sources.json` `declined_updates`: package id to the version whose new rights were refused; the automatic
    /// update leaves it alone.
    declined: serde_json::Map<String, Value>,
    /// `sources.json` `installed`: where each package came from. Packages from before it was kept have no entry.
    pub origins: BTreeMap<String, Origin>,
    /// Ids the hub offers (or offered last).
    hub_ids: Vec<String>,
}

impl ModsState {
    pub fn new(shot: bool) -> Self {
        Self::with_data(plugin_data_dir(shot), shot)
    }

    pub fn with_data(data: Option<PathBuf>, shot: bool) -> Self {
        let mut s = Self {
            shot,
            plugins_dir: data.map(|d| d.join("plugins")),
            packages: Vec::new(),
            waiting: BTreeMap::new(),
            profile: Profile::default(),
            profile_err: None,
            sources: Vec::new(),
            hub_on: true,
            hub: hub::HubSource::production(),
            page_loaded: false,
            new_source: String::new(),
            source_err: None,
            offers: Vec::new(),
            index_state: IndexState::NotLoaded,
            index_errors: Vec::new(),
            confirm: None,
            remove_data: false,
            zip_path: String::new(),
            message: None,
            pending_restart: BTreeSet::new(),
            job: None,
            job_progress: (0, 0),
            rx: None,
            running: false,
            running_checked: None,
            icons: HashMap::new(),
            covers: HashMap::new(),
            offer_icons: HashMap::new(),
            icons_requested: BTreeSet::new(),
            icon_rx: None,
            auto: AutoState::Pending,
            auto_job: false,
            by_hand: false,
            auto_report: Vec::new(),
            asks: Vec::new(),
            declined: Default::default(),
            origins: BTreeMap::new(),
            hub_ids: Vec::new(),
        };
        let doc = s.sources_doc();
        s.declined = doc.get("declined_updates").and_then(Value::as_object).cloned().unwrap_or_default();
        s.sources = load_sources(&doc);
        s.origins = origin::load(&doc);
        s.read_hub_ids();
        // Unit tests never reach the real hub; they set a test source with `with_hub`.
        s.hub_on = hub_on_from(&doc) && !cfg!(test);
        s.refresh();
        s
    }

    #[cfg(test)]
    pub(crate) fn with_hub(data: Option<PathBuf>, src: hub::HubSource) -> Self {
        let mut s = Self::with_data(data, false);
        s.hub = src;
        s.hub_on = hub_on_from(&s.sources_doc());
        s
    }

    pub fn shot_mode(&self) -> bool {
        self.shot
    }

    pub fn plugins_dir(&self) -> Option<&Path> {
        self.plugins_dir.as_deref()
    }

    fn profile_path(&self) -> Option<PathBuf> {
        self.plugins_dir.as_ref().map(|d| d.join("profile.json"))
    }

    fn sources_path(&self) -> Option<PathBuf> {
        self.plugins_dir.as_ref().map(|d| d.join("sources.json"))
    }

    /// Reads the package folders and `profile.json` again.
    pub fn refresh(&mut self) {
        self.packages = self.plugins_dir.as_deref().map(package::scan).unwrap_or_default();
        self.waiting = self.plugins_dir.as_deref().map(tmf_update::packages::waiting).unwrap_or_default();
        match self.profile_path().map(|p| Profile::load(&p)) {
            Some(Ok(p)) => {
                self.profile = p;
                self.profile_err = None;
            }
            Some(Err(e)) => {
                self.profile = Profile::default();
                self.profile_err = Some(e);
            }
            None => {}
        }
        self.icons.retain(|id, _| self.packages.iter().any(|p| &p.folder == id));
        self.covers.retain(|id, _| self.packages.iter().any(|p| &p.folder == id));
    }

    /// Whether the game runs: a client this launcher started, or a program or library of the install folder held
    /// open by a process. Checked every two seconds at most.
    pub fn tick(&mut self, own_child_running: bool) {
        if self.shot {
            return;
        }
        let due = self.running_checked.is_none_or(|t| t.elapsed() >= Duration::from_secs(2));
        if own_child_running {
            self.running = true;
        } else if due {
            self.running_checked = Some(Instant::now());
            self.running = crate::app::LauncherState::client_path(crate::edition::Edition::Mods).parent().is_some_and(|dir| {
                !crate::update::install::in_use(dir, &crate::update::install::BLOCKING).is_empty()
            });
            self.install_waiting();
        }
        if !self.running {
            self.pending_restart.clear();
        }
    }

    /// The game does it at its start too, for the player who opens it without the launcher.
    fn install_waiting(&mut self) {
        let Some(dir) = self.plugins_dir.as_deref().filter(|_| !self.running && self.job.is_none() && !self.waiting.is_empty()) else { return };
        for (id, done) in tmf_update::packages::install_waiting(dir) {
            if let Err(e) = done {
                auto_log(&format!("{id}: the update keeps waiting: {e}"));
            }
        }
        self.refresh();
    }

    pub fn busy(&self) -> bool {
        self.job.is_some() || self.index_state == IndexState::Loading
    }

    /// Install and update, also while the game runs: it finds new packages, and updates wait for its next start.
    pub fn can_install(&self) -> bool {
        self.job.is_none() && self.plugins_dir.is_some()
    }

    /// Remove only with the game closed (spec 11.3).
    pub fn can_change_files(&self) -> bool {
        !self.running && self.can_install()
    }

    pub fn is_enabled(&self, pkg: &Package) -> bool {
        let default = pkg.manifest.as_ref().is_ok_and(|m| m.enabled_by_default);
        self.profile.enabled(&pkg.folder).unwrap_or(default)
    }

    pub fn status(&self, pkg: &Package) -> Status {
        if let Some(why) = pkg.failure(&host_version()) {
            return Status::Failed(why);
        }
        if self.pending_restart.contains(&pkg.folder) {
            return Status::NeedsRestart;
        }
        if self.is_enabled(pkg) { Status::On } else { Status::Off }
    }

    pub fn installed(&self, id: &str) -> Option<&Package> {
        self.packages.iter().find(|p| p.folder == id)
    }

    /// The index entry newer than the installed version of `pkg`.
    pub fn update_for(&self, pkg: &Package) -> Option<&Offer> {
        let m = pkg.manifest.as_ref().ok()?;
        let have = Version::parse(&m.version)?;
        self.offers.iter().find(|o| o.id == m.id && o.version > have && !self.has_waiting(o))
    }

    fn has_waiting(&self, o: &Offer) -> bool {
        self.waiting.get(&o.id).and_then(|v| Version::parse(v)).is_some_and(|v| v >= o.version)
    }

    /// What "Update all" installs: newer versions that fit this OpenTMF and do not wait for an answer.
    pub fn updates(&self) -> Vec<Offer> {
        let mut due = auto::due(&self.packages, &self.offers, &host_version());
        due.retain(|o| !self.asks.iter().any(|a| a.new.id == o.id) && !self.has_waiting(o));
        due
    }

    /// Installs all of [`Self::updates`], one after the other, on the player's click. New rights are asked for as ever.
    pub fn update_all(&mut self) {
        if self.shot || self.busy() || !self.can_install() {
            return;
        }
        self.by_hand = true;
        self.auto = AutoState::Installing(self.updates());
    }

    /// Entries of the index whose package is not installed.
    pub fn available(&self) -> Vec<&Offer> {
        self.offers.iter().filter(|o| !self.packages.iter().any(|p| p.folder == o.id && p.manifest.is_ok())).collect()
    }

    fn set_message(&mut self, ok: bool, text: impl Into<String>) {
        self.message = Some((ok, text.into()));
    }

    /// Writes a change of `profile.json` from a fresh read, so entries of other writers are not lost.
    fn edit_profile(&mut self, f: impl FnOnce(&mut Profile)) -> Result<(), String> {
        if self.shot {
            return Ok(());
        }
        let path = self.profile_path().ok_or("no data folder")?;
        let mut p = Profile::load(&path)?;
        f(&mut p);
        p.save(&path, &written_by()).map_err(|e| format!("{}: {e}", path.display()))?;
        self.profile = p;
        self.profile_err = None;
        Ok(())
    }

    pub fn set_enabled(&mut self, id: &str, on: bool) {
        let Some(version) = self.installed(id).and_then(|p| p.manifest.as_ref().ok()).map(|m| m.version.clone()) else {
            return;
        };
        match self.edit_profile(|p| p.set_enabled(id, &version, on)) {
            Ok(()) => {
                // One that is switched on goes on in the running game with its mod menu (`tmf_plugins::packages::look`).
                self.pending_restart.remove(id);
                if self.running && !on {
                    self.pending_restart.insert(id.to_string());
                }
            }
            Err(e) => {
                self.refresh();
                self.set_message(false, format!("profile.json was not changed: {e}"));
            }
        }
    }

    pub fn set_network(&mut self, id: &str, on: bool) {
        let Some(pkg) = self.installed(id) else { return };
        let Ok(m) = &pkg.manifest else { return };
        let (version, enabled_now) = (m.version.clone(), self.is_enabled(pkg));
        match self.edit_profile(|p| p.set_network(id, &version, enabled_now, on)) {
            Ok(()) => {
                if self.running {
                    self.pending_restart.insert(id.to_string());
                }
            }
            Err(e) => {
                self.refresh();
                self.set_message(false, format!("profile.json was not changed: {e}"));
            }
        }
    }

    pub fn set_safe_mode(&mut self, on: bool) {
        if let Err(e) = self.edit_profile(|p| p.set_safe_mode(on)) {
            self.refresh();
            self.set_message(false, format!("profile.json was not changed: {e}"));
        }
    }

    pub fn uninstall(&mut self, id: &str, with_data: bool) {
        if self.shot || !self.can_change_files() {
            return;
        }
        let Some(dir) = self.plugins_dir.clone() else { return };
        self.asks.retain(|a| a.new.id != id);
        match install::uninstall(&dir, id, with_data) {
            Ok(()) => {
                self.set_message(true, format!("{id} was removed."));
                if self.origins.remove(id).is_some() {
                    self.save_sources();
                }
            }
            Err(e) => self.set_message(false, e),
        }
        self.refresh();
    }

    fn read_hub_ids(&mut self) {
        self.hub_ids = self.plugins_dir.as_ref().map(|d| hub::HubState::load(&d.join(hub::STATE_FILE)).ids).unwrap_or_default();
    }

    /// Whether an installed package came from the TM Horizon hub. Without a record its id decides, which is all there is
    /// to go by for what an older launcher or the TM Horizon launcher installed.
    pub fn from_hub(&self, id: &str) -> bool {
        match self.origins.get(id) {
            Some(o) => *o == Origin::Hub,
            None => self.hub_ids.iter().any(|h| h == id),
        }
    }

    pub fn offered_by_hub(&self, o: &Offer) -> bool {
        o.source == self.hub.url
    }

    /// A ZIP picked by hand that is the very file the hub offers under this id counts as the hub's.
    fn settle_origins(&mut self) -> bool {
        let same = |id: &str, sha: &str| self.offers.iter().any(|o| o.id == id && o.source == self.hub.url && o.sha256 == sha);
        let found: Vec<String> =
            self.origins.iter().filter(|(id, o)| matches!(o, Origin::Zip(sha) if same(id, sha))).map(|(id, _)| id.clone()).collect();
        for id in &found {
            self.origins.insert(id.clone(), Origin::Hub);
        }
        !found.is_empty()
    }

    fn sources_doc(&self) -> serde_json::Map<String, Value> {
        self.sources_path()
            .and_then(|p| package::read_capped(&p, 1 << 20).ok())
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| if let Value::Object(m) = v { Some(m) } else { None })
            .unwrap_or_default()
    }

    fn save_sources(&mut self) {
        if self.shot {
            return;
        }
        let Some(path) = self.sources_path() else { return };
        let mut doc = self.sources_doc();
        doc.insert("index_urls".into(), Value::from(self.sources.clone()));
        doc.insert("hub".into(), Value::Bool(self.hub_on));
        if self.declined.is_empty() {
            doc.remove("declined_updates");
        } else {
            doc.insert("declined_updates".into(), Value::Object(self.declined.clone()));
        }
        origin::save(&self.origins, &mut doc);
        let text = serde_json::to_string_pretty(&Value::Object(doc)).unwrap_or_default();
        self.source_err = profile::write_atomic(&path, text.as_bytes()).err().map(|e| format!("{}: {e}", path.display()));
    }

    pub fn add_source(&mut self) {
        let url = self.new_source.trim().to_string();
        if url.is_empty() {
            return;
        }
        if self.sources.len() >= MAX_SOURCES {
            self.source_err = Some(format!("at most {MAX_SOURCES} index URLs"));
            return;
        }
        match index::valid_source(&url) {
            Err(e) => self.source_err = Some(e),
            Ok(()) if is_hub_url(&url) => self.source_err = Some(S_HUB_BUILT_IN.into()),
            Ok(()) if self.sources.contains(&url) => self.source_err = Some("already in the list".into()),
            Ok(()) => {
                self.sources.push(url);
                self.new_source.clear();
                self.source_err = None;
                self.save_sources();
            }
        }
    }

    pub fn remove_source(&mut self, i: usize) {
        if i < self.sources.len() {
            self.sources.remove(i);
            self.save_sources();
        }
    }

    /// The hub or at least one extra index is set up.
    pub fn has_source(&self) -> bool {
        self.hub_on || !self.sources.is_empty()
    }

    /// Switches the built-in hub source; switching it on reads the indexes again.
    pub fn set_hub(&mut self, on: bool) {
        if on == self.hub_on {
            return;
        }
        self.hub_on = on;
        self.save_sources();
        if on {
            self.refresh_index();
        } else {
            let url = self.hub.url.clone();
            self.offers.retain(|o| o.source != url);
            self.index_errors.retain(|e| !e.starts_with(hub::HUB_NAME));
        }
    }

    /// Loads all index sources in the background; besides installs and hub icons the only network use of this page.
    pub fn refresh_index(&mut self) {
        if self.busy() || self.shot || !self.has_source() {
            return;
        }
        self.index_state = IndexState::Loading;
        let urls = self.sources.clone();
        let hub = self.hub_on.then(|| self.hub.clone());
        let state = self.plugins_dir.as_ref().map(|d| d.join(hub::STATE_FILE));
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let (offers, errors) = install::load_indexes(hub.as_ref().map(|h| (h, state.as_deref())), &urls, platform_key());
            let _ = tx.send(Msg::Index(offers, errors));
        });
        self.rx = Some(rx);
    }

    /// The Mods page is shown: with the hub on, the index is read once per start if the automatic update did not.
    pub fn page_shown(&mut self) {
        if !self.page_loaded && self.hub_on && self.index_state == IndexState::NotLoaded && !self.busy() && !self.shot {
            self.page_loaded = true;
            self.refresh_index();
        }
    }

    fn start_job(&mut self, label: String, run: impl FnOnce(&dyn Fn(u64, u64)) -> Result<Finished, String> + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        self.job = Some(label);
        self.job_progress = (0, 0);
        self.confirm = None;
        std::thread::spawn(move || {
            let tx2 = tx.clone();
            let res = run(&move |done, total| {
                let _ = tx2.send(Msg::Progress(done, total));
            });
            let _ = tx.send(Msg::Done(res));
        });
        self.rx = Some(rx);
    }

    pub fn install_offer(&mut self, offer: &Offer) {
        self.install_offer_with(offer, Vec::new());
    }

    fn install_offer_with(&mut self, offer: &Offer, accepted: Vec<String>) {
        if self.shot || !self.can_install() || self.busy() {
            return;
        }
        let game_runs = self.running;
        let (Some(plugins), Some(profile)) = (self.plugins_dir.clone(), self.profile_path()) else { return };
        let offer = offer.clone();
        let origin = if self.offered_by_hub(&offer) { Origin::Hub } else { Origin::Index(offer.source.clone()) };
        self.start_job(offer.name.clone(), move |progress| {
            install::install_offer(&plugins, &offer, &host_version(), &profile, &written_by(), &accepted, game_runs, progress)
                .map(|o| finished(o, origin, Some(&offer.name), || Again::Offer(Box::new(offer.clone()))))
        });
    }

    /// Installs a ZIP picked by hand (spec OFFEN-19): same checks as an index package, except the hash.
    #[cfg(not(target_os = "android"))]
    pub fn install_zip(&mut self) {
        let path = PathBuf::from(self.zip_path.trim().trim_matches('"'));
        if self.shot || !self.can_install() || self.busy() || !path.is_file() {
            self.set_message(false, "The ZIP file was not found.");
            return;
        }
        self.install_zip_with(path, Vec::new());
    }

    #[cfg(not(target_os = "android"))]
    fn install_zip_with(&mut self, path: PathBuf, accepted: Vec<String>) {
        let (Some(plugins), Some(profile)) = (self.plugins_dir.clone(), self.profile_path()) else { return };
        let game_runs = self.running;
        self.start_job(path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned()), move |_| {
            let sha = tmf_update::sums::sha256_file(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let origin = Origin::Zip(tmf_update::sums::hex(&sha));
            install::install_zip(&plugins, &path, None, &host_version(), &profile, &written_by(), &accepted, game_runs)
                .map(|o| finished(o, origin, None, || Again::Zip(path.clone())))
        });
    }

    /// The answer to [`Self::asks`]: install with the new rights, or stay on the installed version.
    pub fn answer(&mut self, id: &str, yes: bool) {
        let Some(i) = self.asks.iter().position(|a| a.new.id == id) else { return };
        if !yes {
            let a = self.asks.remove(i);
            self.declined.insert(a.new.id, Value::from(a.new.version));
            self.save_sources();
            return;
        }
        if self.shot || !self.can_install() || self.busy() {
            return;
        }
        let a = self.asks.remove(i);
        match a.again {
            Again::Offer(o) => self.install_offer_with(&o, a.new.rights),
            #[cfg(not(target_os = "android"))]
            Again::Zip(p) => self.install_zip_with(p, a.new.rights),
        }
    }

    /// The automatic update of this start (`auto.rs`), at most once: called every frame after [`Self::tick`].
    /// `switch_on`: the launcher setting; `updates`: `install.json` `updates`.
    pub fn auto_update(&mut self, switch_on: bool, updates: Option<&str>) {
        if self.auto != AutoState::Pending || self.busy() {
            return;
        }
        let gate = auto::Gate {
            offline: self.shot,
            switch_on,
            updates,
            game_running: self.running,
            sources: self.sources.len() + usize::from(self.hub_on),
            packages: self.packages.iter().filter(|p| p.manifest.is_ok()).count(),
        };
        match auto::gate(&gate) {
            Ok(()) => {
                self.refresh_index();
                self.auto = AutoState::Index;
            }
            Err(why) => {
                self.auto = AutoState::Done;
                if matches!(why, auto::Skip::GameRunning) {
                    auto_log("the game is running; next start");
                }
            }
        }
    }

    fn auto_step(&mut self) {
        let AutoState::Installing(queue) = &self.auto else { return };
        if self.job.is_some() {
            return;
        }
        let left = queue.len();
        if left == 0 || self.running && !self.by_hand {
            if left > 0 {
                auto_log("stopped, the game was started; next start");
            }
            self.auto = AutoState::Done;
            if !self.auto_report.is_empty() {
                let ok = self.auto_report.iter().all(|(ok, _)| *ok);
                let text = std::iter::once(if self.by_hand { S_ALL_DONE } else { S_AUTO_DONE }.to_string())
                    .chain(self.auto_report.drain(..).map(|(_, t)| t))
                    .collect::<Vec<_>>()
                    .join("\n");
                self.set_message(ok, text);
            }
            return;
        }
        let AutoState::Installing(queue) = &mut self.auto else { return };
        let offer = queue.remove(0);
        self.install_offer(&offer);
        self.auto_job = self.job.is_some();
    }

    pub fn poll(&mut self) {
        self.poll_jobs();
        self.auto_step();
    }

    fn poll_jobs(&mut self) {
        let Some(rx) = &self.rx else { return };
        let mut finished = false;
        let mut done_ok = false;
        let mut msgs = Vec::new();
        while let Ok(m) = rx.try_recv() {
            msgs.push(m);
        }
        for m in msgs {
            match m {
                Msg::Index(offers, errors) => {
                    if self.auto == AutoState::Index {
                        for e in &errors {
                            auto_log(e);
                        }
                        let mut due = auto::due(&self.packages, &offers, &host_version());
                        due.retain(|o| self.declined.get(&o.id).and_then(Value::as_str) != Some(o.version_text.as_str()));
                        self.auto = AutoState::Installing(due);
                    }
                    self.offers = offers;
                    self.read_hub_ids();
                    if self.settle_origins() {
                        self.save_sources();
                    }
                    self.index_errors = errors;
                    self.index_state = IndexState::Loaded;
                    finished = true;
                }
                Msg::Progress(d, t) => self.job_progress = (d, t),
                Msg::Done(Ok(Finished::Ask(a))) => {
                    done_ok = true;
                    if std::mem::take(&mut self.auto_job) {
                        auto_log(&format!("{} {} asks for new rights: {}", a.new.id, a.new.version, a.new.rights.join(", ")));
                    }
                    self.asks.retain(|b| b.new.id != a.new.id);
                    self.asks.push(*a);
                    self.job = None;
                    finished = true;
                }
                Msg::Done(res) => {
                    let res = res.map(|f| match f {
                        Finished::Installed(id, origin, t) => {
                            self.origins.insert(id, origin);
                            self.settle_origins();
                            self.save_sources();
                            t
                        }
                        Finished::Ask(_) => unreachable!("handled above"),
                    });
                    done_ok = res.is_ok();
                    if std::mem::take(&mut self.auto_job) {
                        let line = match &res {
                            Ok(t) => t.clone(),
                            Err(e) => format!("{}: {e}", self.job.as_deref().unwrap_or_default()),
                        };
                        auto_log(&line);
                        self.auto_report.push((res.is_ok(), line));
                    } else {
                        match res {
                            Ok(t) => self.set_message(true, t),
                            Err(e) => self.set_message(false, e),
                        }
                    }
                    self.job = None;
                    finished = true;
                }
            }
        }
        if finished {
            self.rx = None;
            if done_ok {
                self.zip_path.clear();
            }
            self.refresh();
        }
    }

    /// Loads the icon textures of packages that have one; a package without a usable PNG gets none.
    pub fn load_icons(&mut self, ctx: &egui::Context) {
        for i in 0..self.packages.len() {
            let folder = &self.packages[i].folder;
            if self.icons.contains_key(folder) {
                continue;
            }
            // A package whose manifest names none may still bring the usual file.
            let file = self.packages[i].manifest.as_ref().ok().map(|m| m.icon.clone().unwrap_or_else(|| "icon.png".into()));
            let tex = file
                .and_then(|f| load_icon(&self.packages[i].dir.join(f)))
                .map(|img| ctx.load_texture(format!("mod-icon-{folder}"), img, egui::TextureOptions::LINEAR));
            self.icons.insert(folder.clone(), tex);
        }
    }

    /// Loads the pictures of packages whose manifest names a `cover`.
    pub fn load_covers(&mut self, ctx: &egui::Context) {
        for pkg in &self.packages {
            if self.covers.contains_key(&pkg.folder) {
                continue;
            }
            let file = pkg.manifest.as_ref().ok().and_then(|m| m.cover.as_ref());
            let tex = file
                .and_then(|f| package::read_capped(&pkg.dir.join(f), MAX_COVER_FILE).ok())
                .and_then(|b| decode_picture(&b, MAX_COVER_SIDE, crate::pages::addons::PICTURE))
                .map(|img| ctx.load_texture(format!("mod-cover-{}", pkg.folder), img, egui::TextureOptions::LINEAR));
            self.covers.insert(pkg.folder.clone(), tex);
        }
    }

    pub fn cover_id(&self, folder: &str) -> Option<egui::TextureId> {
        self.covers.get(folder)?.as_ref().map(egui::TextureHandle::id)
    }

    pub fn icon_id(&self, folder: &str) -> Option<egui::TextureId> {
        self.icons.get(folder)?.as_ref().map(egui::TextureHandle::id)
    }

    /// Fetches the icons of hub entries not loaded yet, and the banner of `shown` when the index names one (one
    /// background thread, the shared budget's media lane), and turns finished ones into textures.
    pub fn load_offer_pictures(&mut self, ctx: &egui::Context, shown: Option<&str>) {
        if let Some(rx) = &self.icon_rx {
            let mut done = false;
            loop {
                match rx.try_recv() {
                    Ok((url, img)) => {
                        let tex = img.map(|i| ctx.load_texture(format!("mod-offer-icon-{url}"), i, egui::TextureOptions::LINEAR));
                        self.offer_icons.insert(url, tex);
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        done = true;
                        break;
                    }
                }
            }
            if done {
                self.icon_rx = None;
            }
        }
        if self.shot || self.icon_rx.is_some() || self.index_state != IndexState::Loaded {
            return;
        }
        let banner = self.offers.iter().filter(|o| Some(o.id.as_str()) == shown && hub::banner_allowed(o, &self.hub.url)).map(|o| (&o.banner_link, true));
        let icons = self.offers.iter().filter(|o| hub::icon_allowed(o, &self.hub.url)).map(|o| (&o.icon_link, false));
        let mut seen = BTreeSet::new();
        let new = banner.chain(icons).filter(|(l, _)| !self.icons_requested.contains(*l) && seen.insert(*l));
        let want: Vec<(String, bool)> = new.map(|(l, banner)| (l.clone(), banner)).collect();
        if want.is_empty() {
            return;
        }
        self.icons_requested.extend(want.iter().map(|(l, _)| l.clone()));
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for (url, banner) in want {
                let max = if banner { MAX_COVER_FILE } else { install::MAX_ICON };
                let decode = |b: Vec<u8>| if banner { decode_picture(&b, MAX_COVER_SIDE, crate::pages::addons::PICTURE) } else { decode_hub_icon(&b) };
                let img = install::fetch_picture(&url, max).ok().and_then(decode);
                if tx.send((url, img)).is_err() {
                    return;
                }
            }
        });
        self.icon_rx = Some(rx);
    }

    /// Which source an entry came from, as the page shows it: the hub by name, an extra index by its host (or "local
    /// file"). Taken from the URL the entry was read from, never from the index content.
    pub fn source_label(&self, o: &Offer) -> String {
        if o.source == self.hub.url {
            hub::HUB_NAME.into()
        } else if index::is_file_url(&o.source) {
            S_LOCAL_INDEX.into()
        } else {
            index::host_of(&o.source).unwrap_or_default()
        }
    }

    pub fn offer_icon_id(&self, o: &Offer) -> Option<egui::TextureId> {
        self.offer_icons.get(&o.icon_link)?.as_ref().map(egui::TextureHandle::id)
    }

    pub fn offer_banner_id(&self, o: &Offer) -> Option<egui::TextureId> {
        self.offer_icons.get(&o.banner_link)?.as_ref().map(egui::TextureHandle::id)
    }
}

/// Extra index URLs from `sources.json`; the hub's own host is never one (it is the built-in source).
fn load_sources(doc: &serde_json::Map<String, Value>) -> Vec<String> {
    doc.get("index_urls")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .filter(|u| index::valid_source(u).is_ok() && !is_hub_url(u))
                .take(MAX_SOURCES)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// `sources.json` `hub`: the built-in hub source is on unless switched off.
fn hub_on_from(doc: &serde_json::Map<String, Value>) -> bool {
    doc.get("hub").and_then(Value::as_bool).unwrap_or(true)
}

fn is_hub_url(u: &str) -> bool {
    index::host_of(u).is_some_and(|h| tmf_net::budget::is_hub(&h))
}

const S_LOCAL_INDEX: &str = "local index";
const S_HUB_BUILT_IN: &str = "The TM Horizon hub is built in; use its switch above.";

/// A hub icon, scaled down for the 40 px tile.
fn decode_hub_icon(bytes: &[u8]) -> Option<egui::ColorImage> {
    decode_picture(bytes, MAX_HUB_ICON_SIDE, [HUB_ICON_SIDE; 2])
}

/// PNG or JPEG only (by signature), at most `max_side` px a side.
pub(crate) fn decode_limited(bytes: &[u8], max_side: u32) -> Option<image::DynamicImage> {
    let format = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        image::ImageFormat::Png
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        image::ImageFormat::Jpeg
    } else {
        return None;
    };
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(max_side);
    limits.max_image_height = Some(max_side);
    limits.max_alloc = Some(16 << 20);
    reader.limits(limits);
    reader.decode().ok()
}

/// [`decode_limited`], scaled down to fit into `fit`.
pub(crate) fn decode_picture(bytes: &[u8], max_side: u32, fit: [u32; 2]) -> Option<egui::ColorImage> {
    let img = decode_limited(bytes, max_side)?;
    let img = if img.width() > fit[0] || img.height() > fit[1] {
        img.resize(fit[0], fit[1], image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw()))
}

const S_AUTO_DONE: &str = "Mods updated automatically:";
const S_ALL_DONE: &str = "Update of all mods:";

/// A line of the automatic update in the launcher's log (stderr; the Mods page shows the result).
fn auto_log(text: &str) {
    eprintln!("mods auto-update: {text}");
}

fn finished(o: install::Outcome, origin: Origin, name: Option<&str>, again: impl FnOnce() -> Again) -> Finished {
    match o {
        install::Outcome::Installed(d) => {
            let line = done_text(name.unwrap_or(&d.id), &d);
            Finished::Installed(d.id, origin, line)
        }
        install::Outcome::Ask(new) => Finished::Ask(Box::new(Ask { new, again: again() })),
    }
}

fn done_text(name: &str, d: &install::Installed) -> String {
    match &d.replaced {
        Some(old) if d.waits => format!("{name} {} is installed. The running game keeps {old}; the new version is used from its next start.", d.version),
        Some(old) => format!("{name} was updated from {old} to {}.", d.version),
        None => format!("{name} {} was installed. It is off until you turn it on.", d.version),
    }
}

fn load_icon(path: &Path) -> Option<egui::ColorImage> {
    let bytes = package::read_capped(path, MAX_ICON_FILE).ok()?;
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut reader = dec.read_info().ok()?;
    let (w, h) = reader.info().size();
    if w == 0 || h == 0 || w > MAX_ICON_SIDE || h > MAX_ICON_SIDE {
        return None;
    }
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    let data = &buf[..info.buffer_size()];
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => (0..data.len() / 3).flat_map(|i| [data[3 * i], data[3 * i + 1], data[3 * i + 2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => (0..data.len() / 2).flat_map(|i| [data[2 * i]; 3].into_iter().chain([data[2 * i + 1]])).collect(),
        png::ColorType::Grayscale => data.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return None,
    };
    Some(egui::ColorImage::from_rgba_unmultiplied([info.width as usize, info.height as usize], &rgba))
}

#[cfg(test)]
mod tests {
    use super::*;
    use install::tests::{Temp, make_zip, manifest_json};

    fn state(t: &Temp) -> ModsState {
        ModsState::with_data(Some(t.0.clone()), false)
    }

    fn put(t: &Temp, id: &str, json: &str) {
        let d = t.0.join("plugins").join(id);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("plugin.json"), json).unwrap();
    }

    #[test]
    fn profile_round_trip_keeps_foreign_fields() {
        let t = Temp::new("prof");
        put(&t, "clock", &manifest_json("clock", "0.4.0"));
        let path = t.0.join("plugins/profile.json");
        std::fs::write(
            &path,
            r#"{"format":1,"game":"opentmf","profile":"Mine","menu_key":"F10","safe_mode":false,
            "plugins":[{"id":"clock","version":"0.4.0","enabled":true,"horizon_only":{"x":1}},{"id":"gone","enabled":false}]}"#,
        )
        .unwrap();
        let mut s = state(&t);
        assert_eq!(s.status(s.installed("clock").unwrap()), Status::On);
        s.set_enabled("clock", false);
        s.set_network("clock", false);
        s.set_safe_mode(true);
        let v: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(v["profile"], "Mine");
        assert_eq!(v["menu_key"], "F10");
        assert_eq!(v["safe_mode"], true);
        assert_eq!(v["written_by"], written_by().as_str());
        assert_eq!(v["plugins"][0]["horizon_only"]["x"], 1);
        assert_eq!(v["plugins"][0]["enabled"], false);
        assert_eq!(v["plugins"][0]["network"], false);
        assert_eq!(v["plugins"][1]["id"], "gone");
        assert!(!t.0.join("plugins/profile.json.tmp").exists(), "temp file renamed away");
        s.refresh();
        assert_eq!(s.status(s.installed("clock").unwrap()), Status::Off);
        assert!(!s.profile.network("clock"));
        assert!(s.profile.network("other"), "missing network = true");
    }

    #[test]
    fn profile_defaults_and_creation() {
        let t = Temp::new("def");
        put(&t, "a", &manifest_json("a", "1.0.0"));
        put(&t, "b", &manifest_json("b", "1.0.0").replace("\"permissions\"", "\"enabled_by_default\":false,\"permissions\""));
        put(&t, "c", &manifest_json("c", "1.0.0").replace("\"permissions\"", "\"enabled_by_default\":\"paired\",\"permissions\""));
        let mut s = state(&t);
        assert_eq!(s.status(s.installed("a").unwrap()), Status::On, "missing = enabled_by_default true");
        assert_eq!(s.status(s.installed("b").unwrap()), Status::Off);
        assert_eq!(s.status(s.installed("c").unwrap()), Status::Off, "paired counts as off");
        assert!(!t.0.join("plugins/profile.json").exists(), "reading never creates the file");
        s.set_network("b", true);
        let v: Value = serde_json::from_slice(&std::fs::read(t.0.join("plugins/profile.json")).unwrap()).unwrap();
        assert_eq!(v["format"], 1);
        assert_eq!(v["game"], "opentmf");
        assert_eq!(v["plugins"][0]["enabled"], false, "a network switch must not turn the package on");
        s.set_enabled("a", false);
        assert_eq!(s.status(s.installed("a").unwrap()), Status::Off);
    }

    #[test]
    fn unreadable_profile_is_never_overwritten() {
        let t = Temp::new("bad");
        put(&t, "a", &manifest_json("a", "1.0.0"));
        let path = t.0.join("plugins/profile.json");
        std::fs::write(&path, "{ not json").unwrap();
        let mut s = state(&t);
        assert!(s.profile_err.is_some());
        s.set_enabled("a", false);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ not json");
        assert!(s.message.as_ref().is_some_and(|(ok, _)| !ok));
    }

    #[test]
    fn failed_packages_show_the_reason() {
        let t = Temp::new("fail");
        put(&t, "good", &manifest_json("good", "1.0.0"));
        put(&t, "broken", "{ nope");
        put(&t, "foreign", &manifest_json("foreign", "1.0.0").replace("opentmf", "forever"));
        put(&t, "newabi", &manifest_json("newabi", "1.0.0").replace("\"abi\":1", "\"abi\":2"));
        put(&t, "nolib", &manifest_json("nolib", "1.0.0").replace("script", "native"));
        put(&t, "futur", &manifest_json("futur", "1.0.0").replace("\"permissions\"", "\"min_host\":\"99.0.0\",\"permissions\""));
        put(&t, "wrongid", &manifest_json("other", "1.0.0"));
        std::fs::create_dir_all(t.0.join("plugins/settings")).unwrap();
        std::fs::create_dir_all(t.0.join("plugins/data/x")).unwrap();
        std::fs::create_dir_all(t.0.join("plugins/.previous-good")).unwrap();
        std::fs::write(t.0.join("plugins/.previous-good/plugin.json"), manifest_json("good", "0.9.0")).unwrap();
        let s = state(&t);
        let why = |id: &str| match s.status(s.installed(id).unwrap()) {
            Status::Failed(w) => w,
            other => panic!("{id}: {other:?}"),
        };
        assert_eq!(s.status(s.installed("good").unwrap()), Status::On);
        assert!(why("broken").contains("plugin.json"));
        assert!(why("foreign").contains("not for OpenTMF"));
        assert!(why("newabi").contains("plugin API 2"));
        assert!(why("nolib").contains("no library for"));
        assert!(why("futur").contains("99.0.0"));
        assert!(why("wrongid").contains("differs from the folder"));
        assert_eq!(s.packages.len(), 7, "settings, data and dot folders are skipped");
    }

    #[test]
    fn a_native_package_needs_its_library_file() {
        let t = Temp::new("lib");
        let key = platform_key();
        let json = format!(
            r#"{{"id":"nat","name":"N","version":"1.0.0","kind":"native","abi":1,"games":["all"],"binaries":{{"{key}":"nat.bin"}}}}"#
        );
        put(&t, "nat", &json);
        let s = state(&t);
        assert!(matches!(s.status(s.installed("nat").unwrap()), Status::Failed(w) if w.contains("nat.bin is missing")));
        std::fs::write(t.0.join("plugins/nat/nat.bin"), "x").unwrap();
        let s = state(&t);
        assert_eq!(s.status(s.installed("nat").unwrap()), Status::On);
    }

    #[test]
    fn changes_while_the_game_runs_need_a_restart_and_file_changes_are_blocked() {
        let t = Temp::new("run");
        put(&t, "a", &manifest_json("a", "1.0.0"));
        let mut s = state(&t);
        s.running = true;
        assert!(!s.can_change_files());
        s.set_enabled("a", false);
        assert_eq!(s.status(s.installed("a").unwrap()), Status::NeedsRestart);
        s.set_enabled("a", true);
        assert_eq!(s.status(s.installed("a").unwrap()), Status::On, "the game takes it over");
        s.set_enabled("a", false);
        s.uninstall("a", false);
        assert!(t.0.join("plugins/a").exists(), "no removal while the game runs");
        s.running = false;
        // Checked just now: a game that happens to run on this computer does not count here.
        s.running_checked = Some(Instant::now());
        s.tick(false);
        assert_eq!(s.status(s.installed("a").unwrap()), Status::Off);
        assert!(s.can_change_files());
    }

    #[test]
    fn sources_are_saved_next_to_the_profile_and_checked() {
        let t = Temp::new("src");
        let mut s = state(&t);
        assert!(s.sources.is_empty(), "no index by default");
        s.new_source = "http://insecure.example/i.json".into();
        s.add_source();
        assert!(s.source_err.is_some() && s.sources.is_empty());
        s.new_source = "file:///C:/tmp/index.json".into();
        s.add_source();
        s.new_source = format!("https://{}/plugins/index.json", tmf_net::budget::pages_host()).into();
        s.add_source();
        assert_eq!(s.sources.len(), 2);
        std::fs::write(t.0.join("plugins/sources.json"), {
            let mut v: Value = serde_json::from_slice(&std::fs::read(t.0.join("plugins/sources.json")).unwrap()).unwrap();
            v["note"] = "kept".into();
            v.to_string()
        })
        .unwrap();
        s.remove_source(0);
        let v: Value = serde_json::from_slice(&std::fs::read(t.0.join("plugins/sources.json")).unwrap()).unwrap();
        assert_eq!(v["note"], "kept");
        assert_eq!(v["index_urls"].as_array().unwrap().len(), 1);
        assert_eq!(state(&t).sources, [format!("https://{}/plugins/index.json", tmf_net::budget::pages_host())]);
    }

    #[test]
    fn index_and_install_end_to_end_over_file_urls() {
        let t = Temp::new("e2e");
        let zip = t.0.join("clock-0.4.0-script.zip");
        make_zip(&zip, &[("plugin.json", manifest_json("clock", "0.4.0").as_bytes()), ("main.as", b"x")]);
        let hash = tmf_update::sums::hex(&tmf_update::sums::sha256_file(&zip).unwrap());
        let index_path = t.0.join("index.json");
        let index_json = format!(
            r#"{{"api":1,"game":"OpenTMF","products":{{"clock":{{"name":"Clock","author":"TM Horizon authors","kind":"script",
            "description":"Real time.","versions":{{"0.4.0+any":{{"platform":"any","abi":1,"executable":"plugin.json",
            "dependencies":[],"download_link":"{}","hash_sha256":"{hash}","changelog":"c"}}}}}}}}}}"#,
            index::path_to_file_url(&zip)
        );
        std::fs::write(&index_path, index_json).unwrap();
        let data = t.0.join("data");
        let mut s = ModsState::with_data(Some(data.clone()), false);
        s.new_source = index::path_to_file_url(&index_path);
        s.add_source();
        s.refresh_index();
        wait(&mut s);
        assert_eq!(s.index_state, IndexState::Loaded);
        assert!(s.index_errors.is_empty(), "{:?}", s.index_errors);
        assert_eq!(s.available().len(), 1);
        let offer = s.available()[0].clone();
        s.install_offer(&offer);
        wait(&mut s);
        assert!(s.message.as_ref().is_some_and(|(ok, m)| *ok && m.contains("was installed")), "{:?}", s.message);
        assert!(data.join("plugins/clock/main.as").is_file());
        assert_eq!(s.status(s.installed("clock").unwrap()), Status::Off, "new installs start off");
        assert!(s.available().is_empty());
        s.set_enabled("clock", true);
        assert_eq!(s.status(s.installed("clock").unwrap()), Status::On);
        assert!(s.update_for(s.installed("clock").unwrap()).is_none());
    }

    fn wait(s: &mut ModsState) {
        for _ in 0..400 {
            s.poll();
            if !s.busy() {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("job did not finish");
    }

    #[test]
    fn bad_hash_from_the_page_leaves_nothing_behind() {
        let t = Temp::new("e2ebad");
        let zip = t.0.join("c.zip");
        make_zip(&zip, &[("plugin.json", manifest_json("clock", "0.4.0").as_bytes())]);
        let index_path = t.0.join("index.json");
        let index_json = format!(
            r#"{{"api":1,"game":"OpenTMF","products":{{"clock":{{"name":"Clock","kind":"script","versions":{{"0.4.0+any":
            {{"platform":"any","abi":1,"download_link":"{}","hash_sha256":"{}"}}}}}}}}}}"#,
            index::path_to_file_url(&zip),
            "ab".repeat(32)
        );
        std::fs::write(&index_path, index_json).unwrap();
        let mut s = ModsState::with_data(Some(t.0.join("data")), false);
        s.new_source = index::path_to_file_url(&index_path);
        s.add_source();
        s.refresh_index();
        wait(&mut s);
        let offer = s.available()[0].clone();
        s.install_offer(&offer);
        wait(&mut s);
        assert!(s.message.as_ref().is_some_and(|(ok, m)| !*ok && m.contains("checksum mismatch")), "{:?}", s.message);
        assert!(s.installed("clock").is_none());
    }

    #[test]
    fn manual_zip_install_and_update_offer() {
        let t = Temp::new("manualpage");
        let zip = t.0.join("m.zip");
        make_zip(&zip, &[("plugin.json", manifest_json("clock", "0.4.0").as_bytes())]);
        let mut s = ModsState::with_data(Some(t.0.join("data")), false);
        s.zip_path = format!("\"{}\"", zip.display());
        s.install_zip();
        wait(&mut s);
        assert!(s.installed("clock").is_some(), "{:?}", s.message);
        assert!(s.zip_path.is_empty());
        let mut o = Offer {
            id: "clock".into(),
            name: "Clock".into(),
            author: String::new(),
            kind: "script".into(),
            description: String::new(),
            version_text: "0.5.0".into(),
            version: Version::parse("0.5.0").unwrap(),
            platform: "any".into(),
            url: String::new(),
            sha256: "0".repeat(64),
            changelog: String::new(),
            min_host: None,
            icon_link: String::new(),
            banner_link: String::new(),
            published: None,
            source: String::new(),
        };
        s.offers = vec![o.clone()];
        assert_eq!(s.update_for(s.installed("clock").unwrap()).map(|o| o.version_text.as_str()), Some("0.5.0"));
        o.version = Version::parse("0.4.0").unwrap();
        s.offers = vec![o];
        assert!(s.update_for(s.installed("clock").unwrap()).is_none());
    }

    /// Installed `clock` and `off` 0.4.0 (`off` switched off), and an index source offering 0.5.0 of both.
    fn auto_setup(t: &Temp, hash_override: Option<&str>) -> ModsState {
        let mut products = Vec::new();
        for id in ["clock", "off"] {
            let zip = t.0.join(format!("{id}-0.5.0.zip"));
            make_zip(&zip, &[("plugin.json", manifest_json(id, "0.5.0").as_bytes()), ("v.txt", b"new")]);
            let hash = hash_override.map_or_else(|| tmf_update::sums::hex(&tmf_update::sums::sha256_file(&zip).unwrap()), str::to_string);
            products.push(format!(
                r#""{id}":{{"name":"{id}","kind":"script","versions":{{"0.5.0+any":{{"platform":"any","abi":1,
                "download_link":"{}","hash_sha256":"{hash}"}}}}}}"#,
                index::path_to_file_url(&zip)
            ));
        }
        let index_path = t.0.join("index.json");
        std::fs::write(&index_path, format!(r#"{{"api":1,"game":"OpenTMF","products":{{{}}}}}"#, products.join(","))).unwrap();
        for id in ["clock", "off"] {
            put(t, id, &manifest_json(id, "0.4.0"));
            std::fs::write(t.0.join("plugins").join(id).join("v.txt"), "old").unwrap();
        }
        let mut s = state(t);
        s.new_source = index::path_to_file_url(&index_path);
        s.add_source();
        s.set_enabled("off", false);
        s
    }

    fn wait_auto(s: &mut ModsState) {
        for _ in 0..400 {
            s.poll();
            if s.auto == AutoState::Done {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("automatic update did not finish: {:?}", s.auto);
    }

    fn version_of(t: &Temp, id: &str) -> String {
        let text = std::fs::read_to_string(t.0.join("plugins").join(id).join("plugin.json")).unwrap();
        package::parse_manifest(Some(id), &text).unwrap().version
    }

    #[test]
    fn auto_update_installs_newer_versions_and_keeps_the_switches() {
        let t = Temp::new("autoe2e");
        let mut s = auto_setup(&t, None);
        s.auto_update(true, Some("self"));
        assert_eq!(s.auto, AutoState::Index);
        wait_auto(&mut s);
        assert_eq!(version_of(&t, "clock"), "0.5.0");
        assert_eq!(std::fs::read_to_string(t.0.join("plugins/clock/v.txt")).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(t.0.join("plugins").join(install::previous_name("clock")).join("v.txt")).unwrap(), "old");
        assert_eq!(s.status(s.installed("clock").unwrap()), Status::On, "an update keeps the switch");
        assert_eq!(version_of(&t, "off"), "0.5.0", "a package that is off is updated too");
        assert_eq!(s.status(s.installed("off").unwrap()), Status::Off, "and stays off");
        assert!(
            s.message.as_ref().is_some_and(|(ok, m)| *ok && m.contains("clock was updated from 0.4.0 to 0.5.0") && m.contains("off was updated")),
            "{:?}",
            s.message
        );
        assert!(!t.0.join("plugins/.staging-clock").exists() && !t.0.join("plugins/.staging-dl-clock").exists());

        // Once per start: no second look at the index.
        s.index_state = IndexState::NotLoaded;
        s.auto_update(true, Some("self"));
        assert_eq!(s.index_state, IndexState::NotLoaded);
        assert_eq!(s.auto, AutoState::Done);
    }

    #[test]
    fn update_all_installs_every_update_with_the_switch_off() {
        let t = Temp::new("updateall");
        let mut s = auto_setup(&t, None);
        s.auto_update(false, Some("self"));
        assert_eq!((s.auto.clone(), s.updates().len()), (AutoState::Done, 0), "nothing known before the index is read");
        s.refresh_index();
        wait(&mut s);
        assert_eq!(s.updates().iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["clock", "off"]);
        s.running = true;
        s.update_all();
        wait_auto(&mut s);
        assert_eq!((version_of(&t, "clock"), version_of(&t, "off")), ("0.4.0".into(), "0.4.0".into()), "not under a running game");
        assert_eq!(s.waiting.values().collect::<Vec<_>>(), ["0.5.0", "0.5.0"]);
        assert!(s.updates().is_empty() && s.update_for(s.installed("clock").unwrap()).is_none(), "not offered again");
        s.running = false;
        s.install_waiting();
        assert_eq!((version_of(&t, "clock"), version_of(&t, "off"), s.waiting.len()), ("0.5.0".into(), "0.5.0".into(), 0));
        assert_eq!(s.status(s.installed("off").unwrap()), Status::Off);
        assert!(s.updates().is_empty());
        assert!(s.message.as_ref().is_some_and(|(ok, m)| *ok && m.starts_with(S_ALL_DONE)), "{:?}", s.message);
    }

    #[test]
    fn update_all_asks_for_new_rights_and_goes_on() {
        let t = Temp::new("updateallask");
        let mut s = auto_setup(&t, None);
        put(&t, "clock", &manifest_json("clock", "0.4.0").replace("[\"ui\"]", "[]"));
        s.refresh();
        s.auto_update(false, Some("self"));
        s.refresh_index();
        wait(&mut s);
        s.update_all();
        wait_auto(&mut s);
        assert_eq!((version_of(&t, "clock"), version_of(&t, "off")), ("0.4.0".into(), "0.5.0".into()));
        assert_eq!(s.asks.len(), 1);
        assert!(s.updates().is_empty(), "the one that waits for an answer is not counted");
    }

    #[test]
    fn an_update_never_turns_a_package_on_by_its_default() {
        let t = Temp::new("autodefault");
        let mut s = auto_setup(&t, None);
        put(&t, "clock", &manifest_json("clock", "0.4.0").replacen('{', "{\"enabled_by_default\":false,", 1));
        s.refresh();
        assert_eq!(s.status(s.installed("clock").unwrap()), Status::Off);
        s.auto_update(true, Some("self"));
        wait_auto(&mut s);
        assert_eq!(version_of(&t, "clock"), "0.5.0");
        assert_eq!(s.status(s.installed("clock").unwrap()), Status::Off);
    }

    /// A yes or no to the new rights of `clock` 0.5.0.
    fn asked(t: &Temp) -> ModsState {
        let mut s = auto_setup(t, None);
        put(t, "clock", &manifest_json("clock", "0.4.0").replace("[\"ui\"]", "[]"));
        s.refresh();
        s.auto_update(true, Some("self"));
        wait_auto(&mut s);
        assert_eq!(version_of(t, "clock"), "0.4.0", "nothing installed before the answer");
        assert_eq!(s.asks.len(), 1);
        assert_eq!((s.asks[0].new.id.as_str(), s.asks[0].new.rights.as_slice()), ("clock", ["ui".to_string()].as_slice()));
        s
    }

    #[test]
    fn auto_update_with_new_rights_waits_for_the_yes() {
        let t = Temp::new("autorightsyes");
        let mut s = asked(&t);
        s.answer("clock", true);
        wait(&mut s);
        assert_eq!(version_of(&t, "clock"), "0.5.0");
        assert!(s.asks.is_empty());
        assert_eq!(s.status(s.installed("clock").unwrap()), Status::On);
    }

    #[test]
    fn refused_rights_are_not_asked_for_again() {
        let t = Temp::new("autorightsno");
        let mut s = asked(&t);
        s.answer("clock", false);
        assert!(s.asks.is_empty());
        let mut next = state(&t);
        next.auto_update(true, Some("self"));
        wait_auto(&mut next);
        assert!(next.asks.is_empty());
        assert_eq!(version_of(&t, "clock"), "0.4.0");
        assert_eq!(next.update_for(next.installed("clock").unwrap()).map(|o| o.version_text.as_str()), Some("0.5.0"), "by hand it stays possible");
    }

    #[test]
    fn auto_update_leaves_installs_of_tm_horizon_and_a_running_game_alone() {
        for (updates, running, switch_on) in
            [(Some("tm-horizon"), false, true), (None, false, true), (Some("self"), true, true), (Some("self"), false, false)]
        {
            let t = Temp::new("autoskip");
            let mut s = auto_setup(&t, None);
            s.running = running;
            s.auto_update(switch_on, updates);
            assert_eq!(s.auto, AutoState::Done, "{updates:?} {running} {switch_on}");
            assert_eq!(s.index_state, IndexState::NotLoaded, "no request: {updates:?} {running} {switch_on}");
            wait_auto(&mut s);
            assert_eq!(version_of(&t, "clock"), "0.4.0");
            assert!(s.message.is_none());
        }
    }

    #[test]
    fn auto_update_stops_when_the_game_starts() {
        let t = Temp::new("autostop");
        let mut s = auto_setup(&t, None);
        s.set_enabled("off", true);
        s.auto_update(true, Some("self"));
        // The index arrives, then the game is started before the first install.
        for _ in 0..400 {
            s.poll_jobs();
            if matches!(s.auto, AutoState::Installing(_)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(matches!(&s.auto, AutoState::Installing(q) if q.len() == 2), "{:?}", s.auto);
        s.running = true;
        wait_auto(&mut s);
        assert_eq!(version_of(&t, "clock"), "0.4.0");
        assert_eq!(version_of(&t, "off"), "0.4.0");
    }

    #[test]
    fn auto_update_with_a_bad_checksum_keeps_the_installed_version() {
        let t = Temp::new("autobad");
        let mut s = auto_setup(&t, Some(&"ab".repeat(32)));
        s.auto_update(true, Some("self"));
        wait_auto(&mut s);
        assert_eq!(version_of(&t, "clock"), "0.4.0");
        assert_eq!(std::fs::read_to_string(t.0.join("plugins/clock/v.txt")).unwrap(), "old");
        assert!(
            s.message.as_ref().is_some_and(|(ok, m)| !*ok && m.contains("clock: checksum mismatch")),
            "{:?}",
            s.message
        );
        assert_eq!(s.status(s.installed("clock").unwrap()), Status::On);
    }

    #[test]
    fn auto_update_reports_a_failed_index_only_on_the_page() {
        let t = Temp::new("autoidx");
        let mut s = auto_setup(&t, None);
        std::fs::remove_file(t.0.join("index.json")).unwrap();
        s.auto_update(true, Some("self"));
        wait_auto(&mut s);
        assert_eq!(s.index_errors.len(), 1, "shown in the index card");
        assert!(s.message.is_none(), "no banner for an index that could not be read");
        assert_eq!(version_of(&t, "clock"), "0.4.0");
    }

    use hub::tests::{envelope, payload, source_for, test_key};
    use serde_json::json;

    /// `opentmf` block in the hub's shape (`HubOpentmfIndex`, packages/shared/src/hub.ts) for the given ZIPs.
    fn hub_block(entries: &[(&str, &str, &Path)]) -> Value {
        let mut products = serde_json::Map::new();
        for (id, version, zip) in entries {
            let hash = tmf_update::sums::hex(&tmf_update::sums::sha256_file(zip).unwrap());
            let p = products.entry(id.to_string()).or_insert_with(|| {
                json!({ "name": format!("Test {id}"), "author": "A", "type": "modification", "kind": "script", "description": "d",
                        "icon_link": "https://hub.tm-horizon.com/files/images/x.png", "homepage": "https://github.com/a/b",
                        "source": "a/b", "versions": {} })
            });
            p["versions"][format!("{version}+any")] = json!({
                "platform": "any", "abi": 1, "executable": "plugin.json", "dependencies": [],
                "download_link": index::path_to_file_url(zip), "hash_sha256": hash, "size": std::fs::metadata(zip).unwrap().len(),
                "changelog": "c", "tag": format!("v{version}"), "published": "2026-12-20T10:00:00.000Z",
            });
        }
        json!({ "api": 1, "game": "OpenTMF", "products": products })
    }

    fn write_hub(path: &Path, seq: u64, block: Option<Value>) {
        // Expires a day after the real clock, so the test does not depend on today's date.
        let expires = hub::now_secs() + 86400;
        std::fs::write(path, envelope(&test_key(3), &payload(seq, expires, block))).unwrap();
    }

    fn zip_of(t: &Temp, id: &str, v: &str) -> PathBuf {
        let zip = t.0.join(format!("{id}-{v}.zip"));
        make_zip(&zip, &[("plugin.json", manifest_json(id, v).as_bytes()), ("v.txt", v.as_bytes())]);
        zip
    }

    #[test]
    fn hub_is_the_default_source_and_cannot_be_added_by_hand() {
        assert!(hub_on_from(&serde_json::Map::new()), "on by default");
        let t = Temp::new("hubdef");
        let src = source_for(&test_key(3), &index::path_to_file_url(&t.0.join("hub.json")));
        let mut s = ModsState::with_hub(Some(t.0.clone()), src.clone());
        assert!(s.hub_on && s.has_source());
        for url in [hub::HUB_INDEX_URL, "https://HUB.tm-horizon.com/other/index.json"] {
            s.new_source = url.into();
            s.add_source();
            assert!(s.source_err.as_deref() == Some(S_HUB_BUILT_IN), "{url}: {:?}", s.source_err);
        }
        assert!(s.sources.is_empty());
        s.set_hub(false);
        assert!(!s.has_source());
        let v: Value = serde_json::from_slice(&std::fs::read(t.0.join("plugins/sources.json")).unwrap()).unwrap();
        assert_eq!(v["hub"], false);
        assert!(!ModsState::with_hub(Some(t.0.clone()), src.clone()).hub_on, "the switch is kept");
        // A hand-edited sources.json cannot list the hub host as an unsigned extra index.
        std::fs::write(t.0.join("plugins/sources.json"), format!(r#"{{"index_urls":["{}","file:///C:/x/i.json"]}}"#, hub::HUB_INDEX_URL)).unwrap();
        assert_eq!(ModsState::with_hub(Some(t.0.clone()), src).sources, ["file:///C:/x/i.json"]);
    }

    #[test]
    fn hub_without_opentmf_block_means_no_mods() {
        let t = Temp::new("hubnone");
        let hub_path = t.0.join("hub.json");
        write_hub(&hub_path, 4, None);
        let mut s = ModsState::with_hub(Some(t.0.join("data")), source_for(&test_key(3), &index::path_to_file_url(&hub_path)));
        s.refresh_index();
        wait(&mut s);
        assert_eq!(s.index_state, IndexState::Loaded);
        assert!(s.index_errors.is_empty(), "{:?}", s.index_errors);
        assert!(s.offers.is_empty());
    }

    #[test]
    fn hub_index_install_update_and_no_impersonation() {
        let t = Temp::new("hube2e");
        let hub_path = t.0.join("hub.json");
        let hub_url = index::path_to_file_url(&hub_path);
        let clock4 = zip_of(&t, "clock", "0.4.0");
        write_hub(&hub_path, 7, Some(hub_block(&[("clock", "0.4.0", &clock4)])));
        // An unsigned extra index that offers the hub's package in a higher version, and a package of its own.
        let evil = zip_of(&t, "clock", "9.9.9");
        let other = zip_of(&t, "other", "1.0.0");
        let foreign = t.0.join("foreign.json");
        std::fs::write(&foreign, serde_json::to_vec(&hub_block(&[("clock", "9.9.9", &evil), ("other", "1.0.0", &other)])).unwrap()).unwrap();

        let data = t.0.join("data");
        let src = source_for(&test_key(3), &hub_url);
        let mut s = ModsState::with_hub(Some(data.clone()), src.clone());
        s.new_source = index::path_to_file_url(&foreign);
        s.add_source();
        s.page_shown();
        assert_eq!(s.index_state, IndexState::Loading, "the page reads the index once");
        wait(&mut s);
        assert!(s.index_errors.is_empty(), "{:?}", s.index_errors);
        let clock = s.offers.iter().find(|o| o.id == "clock").unwrap().clone();
        assert_eq!((clock.version_text.as_str(), clock.source.as_str()), ("0.4.0", hub_url.as_str()), "the hub's entry, not 9.9.9");
        assert_eq!(s.source_label(&clock), hub::HUB_NAME);
        assert!(hub::icon_allowed(&clock, &hub_url));
        let o = s.offers.iter().find(|o| o.id == "other").unwrap();
        assert_eq!(s.source_label(o), S_LOCAL_INDEX);
        assert!(!hub::icon_allowed(o, &hub_url));

        s.install_offer(&clock);
        wait(&mut s);
        assert!(s.message.as_ref().is_some_and(|(ok, _)| *ok), "{:?}", s.message);
        s.set_enabled("clock", true);
        assert_eq!(version_of_in(&data, "clock"), "0.4.0");
        s.page_shown();
        assert_eq!(s.index_state, IndexState::Loaded, "only once per start");

        // Next start: newer hub index with 0.5.0; the automatic update installs it through the hub path.
        let clock5 = zip_of(&t, "clock", "0.5.0");
        write_hub(&hub_path, 8, Some(hub_block(&[("clock", "0.4.0", &clock4), ("clock", "0.5.0", &clock5)])));
        let mut s = ModsState::with_hub(Some(data.clone()), src.clone());
        s.auto_update(true, Some("self"));
        assert_eq!(s.auto, AutoState::Index);
        wait_auto(&mut s);
        assert_eq!(version_of_in(&data, "clock"), "0.5.0");
        assert_eq!(s.status(s.installed("clock").unwrap()), Status::On);
        assert_eq!(hub::HubState::load(&data.join("plugins").join(hub::STATE_FILE)).seq, 8);

        // An older hub index is refused; the extra index still cannot offer the hub's ids.
        write_hub(&hub_path, 6, Some(hub_block(&[("clock", "0.4.0", &clock4)])));
        let mut s = ModsState::with_hub(Some(data.clone()), src);
        s.refresh_index();
        wait(&mut s);
        assert!(s.index_errors.iter().any(|e| e.starts_with(hub::HUB_NAME) && e.contains("seq 6 < 8")), "{:?}", s.index_errors);
        assert!(s.offers.iter().all(|o| o.id != "clock"), "{:?}", s.offers);
        assert!(s.offers.iter().any(|o| o.id == "other"));
    }

    #[test]
    fn packages_are_sorted_by_where_they_came_from() {
        let t = Temp::new("origin");
        let (hub_path, foreign, data) = (t.0.join("hub.json"), t.0.join("foreign.json"), t.0.join("data"));
        let [clock, gate, other, own] = ["clock", "gate", "other", "own"].map(|id| zip_of(&t, id, "1.0.0"));
        write_hub(&hub_path, 1, Some(hub_block(&[("clock", "1.0.0", &clock), ("gate", "1.0.0", &gate)])));
        std::fs::write(&foreign, serde_json::to_vec(&hub_block(&[("other", "1.0.0", &other)])).unwrap()).unwrap();
        let hub_url = index::path_to_file_url(&hub_path);
        let start = || ModsState::with_hub(Some(data.clone()), source_for(&test_key(3), &hub_url));
        let zip = |s: &mut ModsState, path: &Path| {
            s.zip_path = path.display().to_string();
            s.install_zip();
            wait(s);
            assert!(s.message.as_ref().is_some_and(|(ok, _)| *ok), "{:?}", s.message);
        };
        let mut s = start();
        s.new_source = index::path_to_file_url(&foreign);
        s.add_source();
        // Before the index is read nobody knows that this ZIP is the hub's.
        zip(&mut s, &gate);
        assert!(!s.from_hub("gate"));
        s.refresh_index();
        wait(&mut s);
        assert!(s.from_hub("gate"), "same id and checksum");
        for id in ["clock", "other"] {
            let o = s.offers.iter().find(|o| o.id == id).unwrap().clone();
            s.install_offer(&o);
            wait(&mut s);
        }
        zip(&mut s, &own);
        let hub = |s: &ModsState| ["clock", "gate", "other", "own"].map(|id| s.from_hub(id));
        assert_eq!(hub(&s), [true, true, false, false]);
        assert_eq!(s.origins["other"], Origin::Index(index::path_to_file_url(&foreign)));
        assert_eq!(hub(&start()), hub(&s), "kept for the next start");

        // Another file under an id of the hub is not the hub's.
        let changed = t.0.join("changed.zip");
        make_zip(&changed, &[("plugin.json", manifest_json("clock", "1.0.0").as_bytes()), ("v.txt", b"changed")]);
        zip(&mut s, &changed);
        assert!(!s.from_hub("clock") && !start().from_hub("clock"));

        // Installed before the origin was kept: the ids of the hub decide.
        s.origins.clear();
        s.save_sources();
        assert_eq!(hub(&start()), [true, true, false, false]);
        s.origins.insert("own".into(), Origin::Hub);
        s.uninstall("own", false);
        assert!(!s.origins.contains_key("own"));
    }

    fn encoded(w: u32, h: u32, format: image::ImageFormat) -> Vec<u8> {
        let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(w, h, image::Rgb([200, 40, 10])));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    #[test]
    fn hub_icons_png_and_jpeg_only_and_size_capped() {
        let png = decode_hub_icon(&encoded(256, 256, image::ImageFormat::Png)).unwrap();
        assert_eq!(png.resolution(), [HUB_ICON_SIDE as usize; 2], "scaled down for the tile");
        let jpg = decode_hub_icon(&encoded(64, 32, image::ImageFormat::Jpeg)).unwrap();
        assert_eq!(jpg.resolution(), [64, 32], "small icons stay as they are");
        assert!(decode_hub_icon(&encoded(1025, 8, image::ImageFormat::Png)).is_none(), "wider than 1024");
        assert!(decode_hub_icon(b"GIF89a....").is_none());
        assert!(decode_hub_icon(b"<svg xmlns=...>").is_none());
        let mut broken = encoded(64, 64, image::ImageFormat::Png);
        broken.truncate(40);
        assert!(decode_hub_icon(&broken).is_none());
        assert!(install::MAX_ICON == 256 << 10);
    }

    #[test]
    fn covers_come_from_the_package_folder_only() {
        let t = Temp::new("cover");
        let with = |id: &str, cover: &str| format!(r#"{{"id": "{id}", "name": "{id}", "kind": "script", "cover": "{cover}"}}"#);
        put(&t, "good", &with("good", "cover.jpg"));
        put(&t, "away", &with("away", "../good/cover.jpg"));
        put(&t, "none", r#"{"id": "none", "name": "none", "kind": "script"}"#);
        std::fs::write(t.0.join("plugins/good/cover.jpg"), encoded(1280, 720, image::ImageFormat::Jpeg)).unwrap();
        let mut s = state(&t);
        s.load_covers(&egui::Context::default());
        assert!(s.cover_id("good").is_some());
        assert!(s.cover_id("away").is_none() && s.cover_id("none").is_none());
        let scaled = decode_picture(&encoded(1280, 720, image::ImageFormat::Jpeg), MAX_COVER_SIDE, [960, 540]).unwrap();
        assert_eq!(scaled.resolution(), [960, 540]);
        assert!(decode_picture(&encoded(2049, 8, image::ImageFormat::Png), MAX_COVER_SIDE, [960, 540]).is_none());
    }

    fn version_of_in(data: &Path, id: &str) -> String {
        let text = std::fs::read_to_string(data.join("plugins").join(id).join("plugin.json")).unwrap();
        package::parse_manifest(Some(id), &text).unwrap().version
    }
}
