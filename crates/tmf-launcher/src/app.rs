//! Launcher state, shell navigation, unified search, and page routing.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::mpsc::{self, Receiver};

use egui::{Align, Align2, Color32, Layout, Pos2, Rangef, Rect, Stroke, Ui, UiBuilder, pos2, vec2};
use tmf_ui::player_keys::{self, Owner, PadId, PlayerAction, Seat};
use tmf_ui::settings::{BindDevice, Graphics, Settings};

use crate::bindings::{self, BindRow};
use crate::branding::APP_NAME;
use crate::edition::{Edition, Half};
use crate::medals::Medals;
use crate::pages::mods::ModKey;
use crate::pages::{self, Filter};
use crate::recent::{self, Recent};
use crate::strings::{app as SA, edition as SE, graphics as SG, mods as SM, nav as SN, paths as SP_TXT, play as SP, servers as SV, update as SU};
use crate::system::{self, GamepadProbe, MonitorInfo, PathsDraft, ShimStatus};
use crate::theme::{
    ACCENT, ACCENT_LIGHT, BAD, BORDER, BORDER_STRONG, H_REGULAR, H_SMALL, INK, TEXT, TEXT_DIM, TEXT_MUTED, WARN, ty,
};
use crate::turning::{self, Turning};
use crate::update::{InstallState, Phase, Updater};
use crate::widgets::{self, BtnSize, button, button_width, font, link, r, semi, text, text_field};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Play,
    Tracks,
    Servers,
    Mods,
    Graphics,
    Audio,
    Controls,
    Racing,
    Agent,
    Paths,
    Info,
}

impl Page {
    pub const SETTINGS: [Page; 7] = [Page::Graphics, Page::Audio, Page::Controls, Page::Racing, Page::Agent, Page::Paths, Page::Info];

    pub fn label(self) -> &'static str {
        match self {
            Page::Play => SN::PLAY(),
            Page::Graphics => SN::GRAPHICS(),
            Page::Audio => SN::AUDIO(),
            Page::Controls => SN::CONTROLS(),
            Page::Racing => SN::RACING(),
            Page::Agent => SN::AGENT(),
            Page::Paths => SN::PATHS(),
            Page::Mods => SN::MODS(),
            Page::Servers => SN::SERVERS(),
            Page::Tracks => SN::TRACKS(),
            Page::Info => SN::INFO(),
        }
    }

    pub fn has_settings_reset(self) -> bool {
        matches!(self, Page::Graphics | Page::Audio | Page::Controls | Page::Racing)
    }
}

/// The words of the header, in the order of Alt and a number.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Menu {
    Play,
    Tracks,
    Servers,
    Mods,
    Settings,
}

impl Menu {
    pub fn of(e: Edition) -> &'static [Menu] {
        match e {
            Edition::Original => &[Menu::Play, Menu::Tracks, Menu::Servers, Menu::Settings],
            Edition::Mods => &[Menu::Play, Menu::Tracks, Menu::Servers, Menu::Mods, Menu::Settings],
        }
    }

    pub fn of_page(p: Page) -> Menu {
        match p {
            Page::Play => Menu::Play,
            Page::Tracks => Menu::Tracks,
            Page::Servers => Menu::Servers,
            Page::Mods => Menu::Mods,
            _ => Menu::Settings,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Menu::Play => Page::Play.label(),
            Menu::Tracks => Page::Tracks.label(),
            Menu::Servers => Page::Servers.label(),
            Menu::Mods => Page::Mods.label(),
            Menu::Settings => SN::SETTINGS(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RecentTab {
    Driven,
    Replays,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CaptureTarget {
    Key(BindRow, usize),
    Pad(BindRow),
    /// An input of the player chosen on the Players tab.
    Player(PlayerAction, usize),
}

/// Views of the Inputs page.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum InputsTab {
    #[default]
    Settings,
    Players,
    AllKeys,
}

/// An input for a player that already does something else, until the question under its row is answered.
#[derive(Clone, PartialEq, Debug)]
pub struct Clash {
    pub action: PlayerAction,
    pub slot: usize,
    pub input: String,
    /// `None`: Shift, which opens the sticky keys of Windows.
    pub owner: Option<Owner>,
}

/// Height of the header, and of the line with the keys below a page.
pub const HEADER: f32 = 72.0;
const FOOT: f32 = 52.0;

/// Left and right of every page in a window this wide.
pub fn margin(window: f32) -> f32 {
    if window < 1040.0 { 32.0 } else { 48.0 }
}

pub fn fmt_time(ms: u32) -> String {
    format!("{}:{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000)
}

pub struct LauncherState {
    pub edition: Edition,
    pub page: Page,
    /// The settings page that was open last.
    settings_page: Page,
    pub medals: Medals,
    pub logo: crate::logo::Logo,
    pub recent_tab: RecentTab,
    pub settings: Settings,
    pub settings_path: PathBuf,
    /// [`Settings::stamp`] at the last look.
    seen: Option<std::time::SystemTime>,
    pub settings_err: Option<String>,
    pub dirty: bool,
    pub save_result: Option<Result<(), String>>,

    pub paths_file: PathBuf,
    pub paths_draft: PathsDraft,
    pub paths_dirty: bool,
    pub paths_status: Option<(bool, String)>,

    pub packs: Option<PathBuf>,
    pub shim: ShimStatus,
    pub client_exists: bool,
    pub gpu_name: String,
    pub monitors: Vec<MonitorInfo>,
    pub audio_devices: Vec<String>,
    audio_rx: Option<Receiver<Vec<String>>>,
    pub pads: GamepadProbe,
    pub capture: Option<CaptureTarget>,

    recent_rx: Option<Receiver<Recent>>,
    pub recent: Option<Recent>,
    pub child: Option<Child>,
    pub launch_status: Option<(bool, String)>,
    pub search: String,
    pub focus_search: bool,
    pub quit: bool,
    pub shot: bool,
    /// Screenshot runs only: scroll offset forced on the settings page, and where the camera keys start.
    pub shot_scroll: Option<f32>,
    pub camera_keys_y: Option<f32>,
    pub inputs_tab: InputsTab,
    /// Players tab: whose keys.
    pub seat: Seat,
    pub clash: Option<Clash>,
    pub key_search: String,
    pub updater: Updater,
    pub mods: crate::mods::ModsState,
    pub servers: crate::servers::ServersState,
    pub example: crate::example::Example,
    pub agent: pages::agent::Agent,
    pub mods_view: pages::mods::ModsView,
    pub play: pages::play::PlayView,
    pub library: crate::library::TrackLibrary,
    /// `install.json` `updates` at start: `"self"` lets this launcher update the mods (`mods/auto.rs`).
    pub install_updates: Option<String>,
    restarted: bool,
    pub intro: Option<crate::intro::Intro>,
    pub turning: Turning,
    /// Opened once the frame is drawn, so that no page is seen before its way begins; with the details of this mod.
    then: Option<(Page, Option<ModKey>)>,
}

fn load_settings(path: &Path, shot: bool) -> (Settings, Option<String>) {
    let fresh = || Settings { graphics: Graphics::maximum(), ..Settings::default() };
    if shot || !path.is_file() {
        return (fresh(), None);
    }
    match Settings::load(path) {
        Ok(s) => (s, None),
        Err(e) => (fresh(), Some(e)),
    }
}

fn spawn_recent() -> Receiver<Recent> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || _ = tx.send(recent::load()));
    rx
}

#[derive(Clone, Copy)]
enum BannerAction {
    Update,
    Notes,
    Later,
    Close,
}

impl LauncherState {
    pub fn new(shot: bool) -> Self {
        // `edition::begin` has set it. Pictures and tests touch nothing of the player and begin with the original.
        let edition = if shot { Edition::Original } else { tmf_paths::edition() };
        let settings_path = Settings::default_path();
        let (settings, settings_err) = load_settings(&settings_path, shot);
        let paths_file = tmf_paths::config_file().unwrap_or_else(|| PathBuf::from("paths.toml"));
        let paths_draft = if shot { PathsDraft::default() } else { PathsDraft::load_from(&paths_file) };
        let client_exe = Self::client_path(edition);
        let client_exists = client_exe.is_file();
        let packs = if shot { tmf_paths::find_packs(None) } else { paths_draft.effective_packs() };
        let shim = system::detect_fv_shim(paths_draft.fv_override().as_deref(), &client_exe);

        let (recent, recent_rx) = if shot {
            (Some(Recent::sample()), None)
        } else {
            (None, Some(spawn_recent()))
        };

        let (audio_devices, audio_rx) = if shot {
            (vec!["Speakers".into(), "Headphones".into()], None)
        } else {
            (Vec::new(), Some(system::spawn_audio_probe()))
        };

        let monitors = if shot {
            vec![MonitorInfo { name: "Monitor 1 (1920×1080)".into(), resolutions: vec![[1920, 1080], [2560, 1440]] }]
        } else {
            Vec::new()
        };

        let mut servers = crate::servers::ServersState::new(shot);
        servers.set_edition(edition);

        Self {
            edition,
            page: Page::Play,
            settings_page: Page::Graphics,
            medals: Medals::default(),
            logo: Default::default(),
            recent_tab: RecentTab::Driven,
            settings,
            seen: Settings::stamp(&settings_path),
            settings_path,
            settings_err,
            dirty: false,
            save_result: None,
            paths_file,
            paths_draft,
            paths_dirty: false,
            paths_status: None,
            packs,
            shim,
            client_exists,
            gpu_name: String::new(),
            monitors,
            audio_devices,
            audio_rx,
            pads: GamepadProbe::new(shot),
            capture: None,
            recent_rx,
            recent,
            child: None,
            launch_status: None,
            search: String::new(),
            focus_search: false,
            quit: false,
            shot,
            shot_scroll: None,
            camera_keys_y: None,
            inputs_tab: InputsTab::default(),
            seat: Seat::Left,
            clash: None,
            key_search: String::new(),
            updater: Updater::new(shot),
            mods: crate::mods::ModsState::new(shot),
            servers,
            example: crate::example::Example::new(shot),
            agent: pages::agent::Agent::new(shot),
            mods_view: Default::default(),
            play: Default::default(),
            library: if shot { crate::library::TrackLibrary::sample() } else { Default::default() },
            install_updates: if shot { None } else { tmf_paths::install_file().and_then(|f| crate::mods::auto::updates_value(&f)) },
            restarted: false,
            intro: if shot { None } else { crate::intro::Intro::new() },
            turning: Turning::default(),
            then: None,
        }
    }

    /// Opens a page as the menu does: nothing of the one before stays open.
    pub fn go(&mut self, page: Page) {
        self.page = page;
        if Menu::of_page(page) == Menu::Settings {
            self.settings_page = page;
        }
        self.search.clear();
        (self.capture, self.clash) = (None, None);
        while self.mods_view.back() {}
    }

    pub fn open_menu(&mut self, m: Menu) {
        self.go(match m {
            Menu::Play => Page::Play,
            Menu::Tracks => Page::Tracks,
            Menu::Servers => Page::Servers,
            Menu::Mods => Page::Mods,
            Menu::Settings => self.settings_page,
        });
    }

    /// Ctrl+F, from everywhere.
    pub fn open_search(&mut self) {
        if Menu::of_page(self.page) != Menu::Settings {
            self.open_menu(Menu::Settings);
        }
        self.focus_search = true;
    }

    /// The other half: its program, its settings and its records.
    pub fn set_edition(&mut self, e: Edition) {
        if e == self.edition {
            return;
        }
        self.flush_now();
        self.servers.save();
        self.updater.set_edition(e);
        self.edition = e;
        (self.capture, self.clash, self.launch_status, self.save_result) = (None, None, None, None);
        if !self.shot {
            crate::edition::activate(e);
            self.settings_path = Settings::default_path();
            self.seen = Settings::stamp(&self.settings_path);
            (self.settings, self.settings_err) = load_settings(&self.settings_path, false);
            (self.recent, self.recent_rx) = (None, Some(spawn_recent()));
            self.library.renew();
        }
        self.servers.set_edition(e);
        self.refresh_client();
        self.mods.confirm = None;
        self.mods_view = Default::default();
        self.play = Default::default();
        if self.page == Page::Mods {
            self.page = Page::Play;
        }
    }

    fn refresh_client(&mut self) {
        if !self.shot {
            self.client_exists = Self::client_path(self.edition).is_file();
        }
    }

    /// Escape: one thing after the other, at last back to the first page.
    pub fn escape(&mut self) {
        if self.capture.take().is_some() || self.clash.take().is_some() {
            return;
        }
        if !self.search.is_empty() {
            self.search.clear();
        } else if self.play.news_open {
            self.play.news_open = false;
        } else if self.page != Page::Mods || !(self.mods.confirm.take().is_some() || self.mods_view.back()) {
            self.page = Page::Play;
        }
    }

    /// The mouse's back button: one step back on the Mods page.
    pub fn mouse_back(&mut self) {
        if self.page == Page::Mods && self.search.is_empty() && self.mods.confirm.take().is_none() {
            self.mods_view.back();
        }
    }

    pub fn shown_path(&self, p: &Path) -> String {
        system::mask_user_path(p, self.shot)
    }

    /// The game program of a half, beside the launcher.
    pub fn client_path(e: Edition) -> PathBuf {
        crate::edition::program_path(e)
    }

    pub fn refresh_audio_devices(&mut self) {
        if !self.shot {
            self.audio_rx = Some(system::spawn_audio_probe());
        }
    }

    pub fn refresh_paths_status(&mut self) {
        let client_exe = Self::client_path(self.edition);
        self.client_exists = client_exe.is_file();
        self.packs = self.paths_draft.effective_packs();
        self.shim = system::detect_fv_shim(self.paths_draft.fv_override().as_deref(), &client_exe);
    }

    pub fn save_paths(&mut self) {
        if self.shot {
            return;
        }
        match self.paths_draft.save_to(&self.paths_file) {
            Ok(()) => {
                self.paths_dirty = false;
                self.refresh_paths_status();
                self.paths_status = Some((true, SP_TXT::SAVED_OK().to_string()));
            }
            Err(e) => {
                self.paths_status = Some((false, format!("{}: {e}", SP_TXT::SAVE_ERR())));
            }
        }
    }

    pub fn launch(&mut self, target: Option<&Path>) {
        self.launch_with(target.map(|r| ["--replay".into(), r.into()]).into_iter().flatten().collect(), None);
    }

    /// Starts the game on a server. `address`: an invitation or an address.
    pub fn join_server(&mut self, address: &str, password: &str) {
        if self.child.is_some() {
            self.servers.message = Some((false, SV::GAME_RUNS().into()));
            return;
        }
        self.servers.message = None;
        let Some(to) = self.servers.check(address, password) else { return };
        // With the server's key; the password goes a way no other program can read.
        let mut args: Vec<std::ffi::OsString> = vec!["--join".into(), to.to_string().into()];
        if !password.is_empty() {
            args.push("--net-password-stdin".into());
        }
        self.launch_with(args, Some(password).filter(|p| !p.is_empty()));
        self.servers.message = self.launch_status.clone();
        if self.child.is_some() {
            self.servers.last_joined = to.to_string();
            self.servers.save();
        }
    }

    /// `line`: for the game's standard input.
    fn launch_with(&mut self, args: Vec<std::ffi::OsString>, line: Option<&str>) {
        // A mod being swapped in while the game loads it would be half old, half new.
        if self.updater.busy() || self.mods.job.is_some() {
            self.launch_status = Some((false, SU::BLOCKED_BY_UPDATE().into()));
            return;
        }
        if !self.shot && (self.dirty || !self.settings_path.is_file()) {
            self.save();
        }
        let exe = Self::client_path(self.edition);
        if !exe.is_file() {
            let expected_dir = exe.parent().map(|d| self.shown_path(d)).unwrap_or_else(|| ".".into());
            self.launch_status = Some((
                false,
                format!("{}. {}: {expected_dir}", self.client_missing(), SP::CLIENT_EXPECTED_DIR()),
            ));
            return;
        }
        let mut cmd = Command::new(&exe);
        if let Some(packs) = self.paths_draft.effective_packs() {
            cmd.arg("--packs").arg(packs);
        }
        cmd.args(args);
        // For the page in the main menu; the game itself never asks the net.
        if let Some(r) = self.updater.banner_release() {
            cmd.env("TMF_UPDATE", r.version.to_string());
        }
        if let Some(fv_dir) = self.shim.found_dir.as_deref() {
            let mut joined = std::ffi::OsString::from(fv_dir.as_os_str());
            if let Some(cur) = std::env::var_os("PATH") {
                joined.push(if cfg!(windows) { ";" } else { ":" });
                joined.push(cur);
            }
            cmd.env("PATH", joined);
        }
        if let Some(d) = exe.parent() {
            cmd.current_dir(d);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        if line.is_some() {
            cmd.stdin(std::process::Stdio::piped());
        }
        match cmd.spawn() {
            Ok(mut c) => {
                if let (Some(line), Some(mut to)) = (line, c.stdin.take()) {
                    use std::io::Write;
                    // A game that has ended already says so itself.
                    let _ = to.write_all(format!("{line}\n").as_bytes());
                }
                self.child = Some(c);
                self.launch_status = Some((true, SP::CLIENT_STARTED().into()));
            }
            Err(e) => self.launch_status = Some((false, format!("{}: {e}", SP::CLIENT_SPAWN_ERR()))),
        }
    }

    pub fn client_missing(&self) -> String {
        SP::CLIENT_MISSING_TITLE().replace("{name}", &format!("{}{}", crate::edition::program(self.edition), std::env::consts::EXE_SUFFIX))
    }

    pub fn captures_keys(&self) -> bool {
        match self.capture {
            Some(CaptureTarget::Key(..)) => true,
            Some(CaptureTarget::Player(..)) => self.seat.device() == BindDevice::Keyboard,
            _ => false,
        }
    }

    pub fn handle_key_capture(&mut self, key_name: String) {
        match self.capture.take_if(|c| !matches!(c, CaptureTarget::Pad(_))) {
            Some(CaptureTarget::Key(row, slot)) => {
                bindings::set_slot(&mut self.settings.controls, row, BindDevice::Keyboard, slot, Some(&key_name));
                self.bindings_edited();
            }
            Some(CaptureTarget::Player(action, slot)) => self.player_input(action, slot, key_name),
            _ => {}
        }
    }

    fn handle_pad_capture(&mut self, button: String, pad: Option<PadId>) {
        match self.capture {
            Some(CaptureTarget::Pad(row)) => {
                bindings::set_slot(&mut self.settings.controls, row, BindDevice::Pad, 0, Some(&button));
                self.capture = None;
                self.bindings_edited();
            }
            // The keys of one controller are pressed on that controller.
            Some(CaptureTarget::Player(action, slot)) if !matches!(&self.seat, Seat::Pad(p) if pad.is_none_or(|q| q.id != p.id)) => {
                self.capture = None;
                self.player_input(action, slot, button);
            }
            _ => {}
        }
    }

    /// Gives the input to the player on the Players tab, or asks first.
    fn player_input(&mut self, action: PlayerAction, slot: usize, input: String) {
        let owner = self.settings.controls.player_owner(&self.seat, action, &input, false);
        if owner.is_some() || player_keys::opens_sticky_keys(&input) {
            self.clash = Some(Clash { action, slot, input, owner });
        } else {
            self.set_player_slot(action, slot, Some(input));
        }
    }

    pub fn set_player_slot(&mut self, action: PlayerAction, slot: usize, input: Option<String>) {
        let c = &mut self.settings.controls;
        let want = bindings::with_slot(c.player_inputs(&self.seat, action), slot, input.as_deref());
        c.set_player_inputs(&self.seat, action, want);
        self.player_edited();
    }

    pub fn player_edited(&mut self) {
        // Keys of a half or of one gamepad are not in the list the profile import replaces.
        if self.seat == Seat::Pads { self.bindings_edited() } else { self.dirty = true }
    }

    /// The game saves the same file, with keys chosen there. Every change here is saved at once, so the file is never older
    /// than what is in memory.
    fn reread(&mut self) {
        let stamp = Settings::stamp(&self.settings_path);
        if self.shot || self.dirty || stamp.is_none() || stamp == self.seen {
            return;
        }
        if let Ok(s) = Settings::load(&self.settings_path) {
            (self.settings, self.seen) = (s, stamp);
        }
    }

    /// After any binding edit: save soon and keep the client's profile import from replacing the edit.
    pub fn bindings_edited(&mut self) {
        self.dirty = true;
        if !self.shot {
            tmf_ui::settings::mark_bindings_own();
        }
    }

    pub fn reset_current_page(&mut self) {
        let d = Settings::default();
        match self.page {
            Page::Graphics => {
                self.settings.graphics = Graphics::maximum();
                self.settings.interface = d.interface;
            }
            Page::Audio => self.settings.audio = d.audio,
            Page::Controls => {
                self.settings.controls = d.controls;
                self.clash = None;
            }
            Page::Racing => {
                self.settings.camera = d.camera;
                self.settings.game = d.game;
                self.settings.profile.show_ghosts = d.profile.show_ghosts;
                self.settings.profile.solo_opponents = d.profile.solo_opponents;
                self.settings.profile.display_race_help = d.profile.display_race_help;
            }
            _ => return,
        }
        self.dirty = true;
    }

    fn poll(&mut self) {
        self.reread();
        if let Some(rx) = &self.recent_rx
            && let Ok(rc) = rx.try_recv()
        {
            self.recent = Some(rc);
            self.recent_rx = None;
        }
        if let Some(rx) = &self.audio_rx
            && let Ok(devs) = rx.try_recv()
        {
            self.audio_devices = devs;
            self.audio_rx = None;
        }
        if self.capture.is_some() && !self.captures_keys()
            && let Some((btn, pad)) = self.pads.poll_pressed_button()
        {
            self.handle_pad_capture(format!("{btn:?}"), pad);
        }
        if let Some(c) = &mut self.child
            && let Ok(Some(st)) = c.try_wait()
        {
            self.launch_status = Some((st.success(), format!("{} ({st}).", SP::CLIENT_EXITED())));
            self.child = None;
            self.library.renew();
        }
        self.library.poll();
        self.servers.poll();
        self.example.poll();
        self.updater.poll();
        if self.edition.has_mods() {
            if self.mods.auto != crate::mods::AutoState::Done {
                self.mods.tick(self.child.is_some());
            }
            self.mods.auto_update(self.updater.prefs.mods_auto_update, self.install_updates.as_deref());
        }
        self.mods.poll();
        if let InstallState::Restart(exe) = &self.updater.install
            && !self.restarted
        {
            self.restarted = true;
            let mut cmd = Command::new(exe);
            if let Some(d) = exe.parent() {
                cmd.current_dir(d);
            }
            match cmd.spawn() {
                Ok(_) => self.quit = true,
                Err(e) => self.updater.install = InstallState::Failed(format!("{} ({e}).", SU::RESTART_FAILED())),
            }
        }
    }

    fn update_notice(&mut self, ui: &mut Ui) {
        let mb = |b: u64| b as f64 / (1024.0 * 1024.0);
        let mut progress = None;
        let (msg, tint, actions): (String, Color32, Vec<(&str, bool, BannerAction)>) = match &self.updater.install {
            InstallState::Running { phase, done, total } => {
                let m = match phase {
                    Phase::Preparing => SU::PREPARING().to_string(),
                    Phase::Downloading if *total > 0 => {
                        progress = Some(*done as f32 / *total as f32);
                        format!("{} {:.1} / {:.1} MB", SU::DOWNLOADING(), mb(*done), mb(*total))
                    }
                    Phase::Downloading => format!("{} {:.1} MB", SU::DOWNLOADING(), mb(*done)),
                    Phase::Verifying => SU::VERIFYING().to_string(),
                    Phase::Installing => SU::INSTALLING().to_string(),
                };
                (m, ACCENT, Vec::new())
            }
            InstallState::Restart(_) => (SU::RESTARTING().to_string(), ACCENT, Vec::new()),
            InstallState::Failed(e) => (
                format!("{} {e}", SU::FAILED()),
                BAD,
                vec![(SU::BTN_DOWNLOAD_PAGE(), false, BannerAction::Notes), (SU::BTN_CLOSE(), false, BannerAction::Close)],
            ),
            InstallState::Idle => {
                let Some(rel) = self.updater.banner_release() else { return };
                let mut a = Vec::new();
                if self.updater.can_install(rel) {
                    a.push((SU::BTN_UPDATE(), true, BannerAction::Update));
                }
                a.push((SU::BTN_NOTES(), false, BannerAction::Notes));
                a.push((SU::BTN_LATER(), false, BannerAction::Later));
                (format!("{APP_NAME} v{} {}", rel.version, SU::BANNER_AVAILABLE()), ACCENT, a)
            }
        };
        let labels: Vec<(&str, bool)> = actions.iter().map(|(l, p, _)| (*l, *p)).collect();
        match notice_line(ui, tint, &msg, &labels, progress).map(|i| actions[i].2) {
            Some(BannerAction::Update) => self.updater.start_install(self.child.is_some()),
            Some(BannerAction::Notes) => {
                if let Err(e) = crate::update::open_release_page(&self.updater.release_page()) {
                    eprintln!("release page: {e}");
                }
            }
            Some(BannerAction::Later) => self.updater.later(),
            Some(BannerAction::Close) => self.updater.close_error(),
            None => {}
        }
    }

    /// A mod update waits for an answer, which its details take.
    fn rights_notice(&mut self, ui: &mut Ui) {
        let Some(key) = self.mods.asks.first().map(|a| ModKey::Mod(a.new.id.clone())) else { return };
        if self.page == Page::Mods && self.mods_view.open.as_ref() == Some(&key) {
            return;
        }
        if notice_line(ui, WARN, SM::ASK_BANNER(), &[(SM::BTN_SHOW(), true)], None).is_some() {
            self.then = Some((Page::Mods, Some(key)));
        }
    }

    /// What every page has to say above its content.
    pub fn notices(&mut self, ui: &mut Ui) {
        if let Some(e) = &self.settings_err {
            let msg = format!("{} ({e}). {}", SA::SETTINGS_CORRUPT_PREFIX(), SA::SETTINGS_CORRUPT_HINT());
            notice_line(ui, WARN, &msg, &[], None);
        }
        self.update_notice(ui);
        if self.edition.has_mods() {
            self.rights_notice(ui);
        }
    }

    fn save(&mut self) {
        if self.shot {
            return;
        }
        self.save_result = Some(self.settings.save(&self.settings_path));
        self.dirty = false;
        self.seen = Settings::stamp(&self.settings_path);
        if self.save_result.as_ref().is_some_and(Result::is_ok) {
            self.settings_err = None;
        }
    }

    pub fn flush(&mut self, ctx: &egui::Context) {
        if self.dirty && !ctx.input(|i| i.pointer.any_down()) {
            self.save();
        }
    }

    pub fn flush_now(&mut self) {
        if self.dirty {
            self.save();
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.poll();
        if let Some(rc) = &mut self.recent {
            std::mem::take(&mut rc.fonts).install(ui.ctx());
        }
        if let Some(f) = self.library.fonts.take() {
            f.install(ui.ctx());
        }
        self.medals.look(ui.ctx(), self.packs.as_deref());
        self.logo.look(ui.ctx(), self.packs.as_deref());
        let full = ui.max_rect();
        ui.painter().rect_filled(full, r(0), INK);
        let head = Rect::from_min_size(full.min, vec2(full.width(), HEADER));
        let words = self.draw_header(ui, head);
        let rest = Rect::from_min_max(head.left_bottom(), full.max);
        let shot = self.shot;
        self.turning.step(ui.ctx(), (self.edition, self.page), rest.height(), || !shot && system::animations_on());
        if let Some((_, word)) = words.into_iter().find(|w| w.0 == Menu::of_page(self.page)) {
            ui.painter().hline(self.turning.line(word), head.bottom() - 1.5, Stroke::new(3.0, ACCENT));
        }

        // A second pass of the same frame has the same input.
        let first = ui.ctx().current_pass_index() == 0;
        let now = ui.input(|i| i.time);
        let turns = if first { turning::turns(ui.ctx()) } else { Vec::new() };
        if first && self.turning.wheel.begin(now, &turns) {
            ui.input_mut(|i| i.smooth_scroll_delta = egui::Vec2::ZERO);
        }
        let to_scroll = ui.input(|i| i.smooth_scroll_delta.y);
        turning::forget_regions(ui.ctx());

        let (place, clip, start) = self.turning.draw(ui, rest, INK);
        if self.page == Page::Play {
            ui.scope_builder(UiBuilder::new().id_salt("play-page").max_rect(place), |ui| pages::play::show(ui, self));
        } else {
            self.draw_page(ui, place);
        }
        self.turning.drawn(ui, clip, start);

        if !turns.is_empty() {
            // A list that scrolls takes what it uses.
            let taken = to_scroll != 0.0 && ui.input(|i| i.smooth_scroll_delta.y) == 0.0;
            self.turn_page(ui.ctx(), now, &turns, taken);
        }
        if let Some((page, key)) = self.then.take() {
            self.go(page);
            if let Some(key) = key {
                self.mods_view.open(key);
            }
            ui.ctx().request_repaint();
        }
        crate::intro::show(&mut self.intro, ui.ctx(), self.shot);
    }

    /// The wheel at the end of a page: on to the next one, or back.
    fn turn_page(&mut self, ctx: &egui::Context, now: f64, turns: &[f32], taken: bool) {
        let menu = Menu::of(self.edition);
        let at = menu.iter().position(|m| *m == Menu::of_page(self.page)).unwrap_or(0);
        let to = |step: i32| at.checked_add_signed(step as isize).and_then(|i| menu.get(i)).copied();
        let busy = taken || self.wheel_is_busy(ctx);
        let pointer = ctx.pointer_latest_pos();
        let held = |turn: f32| busy || turning::has_room(ctx, pointer, turn) || turn != 0.0 && to(if turn < 0.0 { 1 } else { -1 }).is_none();
        let step = self.turning.wheel.end(now, turns, held);
        if let Some(m) = to(step).filter(|_| step != 0) {
            self.open_menu(m);
            ctx.request_repaint();
        }
    }

    /// A window, a list, a field or a key in the making is open, or the mouse holds something.
    fn wheel_is_busy(&self, ctx: &egui::Context) -> bool {
        let question = self.edition.has_mods() && self.mods.confirm.is_some() && matches!(self.page, Page::Play | Page::Mods);
        self.intro.is_some()
            || self.capture.is_some()
            || self.clash.is_some()
            || question
            || self.page == Page::Play && self.play.news_open
            || ctx.any_popup_open()
            || ctx.text_edit_focused()
            || ctx.input(|i| i.pointer.any_down())
    }

    /// The words of the pages and where they are.
    fn draw_header(&mut self, ui: &mut Ui, rect: Rect) -> Vec<(Menu, Rangef)> {
        let menu = Menu::of(self.edition);
        let side = margin(rect.width());
        let y = rect.center().y;
        let width = |ui: &Ui, s: &str, f: egui::FontId| ui.painter().layout_no_wrap(s.to_string(), f, TEXT).size().x;
        let word = width(ui, APP_NAME, semi(ty::SECTION));
        let small = usize::from(side < 40.0);
        // Long words of a translation: less space, then no name, then smaller letters.
        let tries = [(30.0, true, ty::NAV), (22.0, true, ty::NAV), (15.0, true, ty::NAV), (15.0, false, ty::NAV), (12.0, false, ty::CONTROL), (8.0, false, ty::MICRO)];
        let (mut quit_w, mut switch_w, mut chosen) = (0.0, [0.0; 2], tries[tries.len() - 1]);
        for t in &tries[small..] {
            let (gap, name, size) = *t;
            quit_w = width(ui, SA::QUIT(), font(size));
            switch_w = crate::edition::BOTH.map(|e| (width(ui, e.label(), semi(size - 1.0)) + 24.0 + if name { 34.0 } else { 20.0 }).max(if name { 102.0 } else { 80.0 }));
            let left = if name { 32.0 + word } else { 24.0 } + gap * 1.45;
            let words: f32 = menu.iter().map(|m| width(ui, m.label(), font(size)) + gap).sum();
            chosen = *t;
            if left + words + switch_w[0] + switch_w[1] + gap * 0.9 + quit_w <= rect.width() - 2.0 * side {
                break;
            }
        }
        let (gap, name, size) = chosen;

        widgets::logo(ui.painter(), pos2(rect.left() + side + 11.0, y), 22.0);
        let mut x = rect.left() + side + 24.0;
        if name {
            x = ui.painter().text(pos2(rect.left() + side + 32.0, y), Align2::LEFT_CENTER, APP_NAME, semi(ty::SECTION), Color32::WHITE).right();
        }
        x += gap * 1.45;
        let mut words = Vec::new();
        for (i, m) in menu.iter().enumerate() {
            let on = Menu::of_page(self.page) == *m;
            let (right, clicked) = nav_word(ui, pos2(x, y), m.label(), size, ("menu", i), on, Color32::WHITE);
            words.push((*m, Rangef::new(x, right)));
            if clicked {
                self.open_menu(*m);
            }
            x = right + gap;
        }
        let quit = rect.right() - side - quit_w;
        let left = quit - gap * 0.9 - switch_w[0] - switch_w[1];
        if let Some(e) = edition_switch(ui, pos2(left, y), switch_w, size - 1.0, self.edition) {
            self.set_edition(e);
        }
        if nav_word(ui, pos2(quit, y), SA::QUIT(), size, ("menu", 99), false, BAD).1 {
            self.quit = true;
        }
        words
    }

    /// "Original game", or how many mods are on; `room`: also which, if they are few and fit.
    pub fn half_line(&self, ui: &Ui, room: f32) -> String {
        if !self.edition.has_mods() {
            return SE::ORIGINAL_GAME().into();
        }
        let on = pages::mods::names_on(self);
        let short = match on.len() {
            0 => return SE::WITHOUT().into(),
            1 => SE::WITH_ONE().to_string(),
            n => SE::WITH_MANY().replace("{n}", &n.to_string()),
        };
        let long = format!("{short}: {}", on.join(", "));
        let fits = |w: f32| on.len() <= 5 && ui.painter().layout_no_wrap(long.clone(), font(ty::CONTROL), TEXT).size().x <= w;
        if fits(room) { long } else { short }
    }

    /// Every page but the first: a strip of the half's picture with the title, the content, a line with the keys.
    fn draw_page(&mut self, ui: &mut Ui, rect: Rect) {
        let side = margin(rect.width());
        let band = Rect::from_min_size(rect.min, vec2(rect.width(), if rect.height() < 600.0 { 78.0 } else { 92.0 }));
        crate::hero::strip(ui.painter(), self.edition, band);
        let title = match Menu::of_page(self.page) {
            Menu::Tracks => pages::library::title(self),
            m => m.label().to_string(),
        };
        let room = band.width() - 2.0 * side;
        let line = widgets::elided(ui, &self.half_line(ui, room * 0.6), ty::CONTROL, TEXT, room);
        let title = widgets::elided_in(ui, &title, semi(ty::TITLE), Color32::WHITE, room);
        let top = band.center().y - (line.size().y + title.size().y) / 2.0;
        ui.painter().galley(pos2(band.left() + side, top + line.size().y - 1.0), title, TEXT);
        ui.painter().galley(pos2(band.left() + side, top), line, TEXT);

        let body = Rect::from_min_max(pos2(rect.left() + side, band.bottom() + 20.0), pos2(rect.right() - side, rect.bottom() - FOOT));
        ui.scope_builder(UiBuilder::new().id_salt("page").max_rect(body), |ui| {
            self.notices(ui);
            let left = Rect::from_min_max(pos2(body.left(), ui.cursor().top().max(body.top())), body.max);
            match self.page {
                Page::Mods => _ = ui.scope_builder(UiBuilder::new().id_salt("mods").max_rect(left), |ui| pages::mods::show(ui, self)),
                Page::Tracks => pages::library::show(ui, self, left),
                Page::Servers => scrolled(ui, "servers", left, self.shot_scroll, |ui| pages::servers::show(ui, self)),
                _ => self.draw_settings(ui, left),
            }
        });
        self.draw_foot(ui, pos2(rect.left() + side, rect.bottom() - 26.0), rect.right() - side);
    }

    fn draw_settings(&mut self, ui: &mut Ui, rect: Rect) {
        let small = rect.width() < 1000.0;
        let nav_w = if small { 144.0 } else { 160.0 };
        for (i, page) in Page::SETTINGS.into_iter().enumerate() {
            let at = Rect::from_min_size(rect.min + vec2(0.0, i as f32 * 42.0), vec2(nav_w, 42.0));
            if side_word(ui, at, page.label(), i, self.page == page && self.search.trim().is_empty()) {
                self.then = Some((page, None));
            }
        }
        let below = Rect::from_min_max(rect.min + vec2(0.0, Page::SETTINGS.len() as f32 * 42.0 + 16.0), pos2(rect.left() + nav_w, rect.bottom()));
        ui.scope_builder(UiBuilder::new().id_salt("settings-search").max_rect(below), |ui| {
            let resp = text_field(ui, &mut self.search, "launcher_search_box", SA::SEARCH_HINT(), nav_w);
            if std::mem::take(&mut self.focus_search) {
                resp.request_focus();
            }
            if small && self.search.trim().is_empty() && self.page.has_settings_reset() {
                ui.add_space(14.0);
                if link(ui, SA::RESET_PAGE()) {
                    self.reset_current_page();
                }
            }
        });

        ui.multiply_opacity(self.turning.shown());
        let query = self.search.trim().to_lowercase();
        let x = rect.left() + nav_w + if small { 28.0 } else { 48.0 };
        let all = Rect::from_min_max(pos2(x, rect.top()), rect.max);
        let explains = !query.is_empty()
            || match self.page {
                Page::Controls => self.inputs_tab == InputsTab::Settings,
                p => p.has_settings_reset(),
            };
        let beside = explains && all.width() >= 780.0;
        let mut col = all;
        if beside {
            col.set_width(((all.width() - 48.0) * 0.676).min(760.0));
        } else {
            col.set_width(all.width().min(if explains { 700.0 } else { 900.0 }));
            if explains {
                col.max.y -= 44.0;
            }
        }
        widgets::begin_rows(ui, explains);
        let id = if query.is_empty() { self.page as u8 } else { u8::MAX };
        scrolled(ui, ("settings", id), col, self.shot_scroll, |ui| {
            let mut f = Filter::new(&query);
            f.beside = beside;
            if query.is_empty() {
                match self.page {
                    Page::Audio => pages::audio::show(ui, self, &mut f),
                    Page::Controls => pages::controls::show(ui, self, &mut f),
                    Page::Racing => pages::racing::show(ui, self, &mut f),
                    Page::Agent => pages::agent::show(ui, self, &mut f),
                    Page::Paths => pages::paths::show(ui, self, &mut f),
                    Page::Info => pages::info::show(ui, self),
                    _ => pages::graphics::show(ui, self, &mut f),
                }
            } else {
                pages::graphics::show(ui, self, &mut f);
                pages::audio::show(ui, self, &mut f);
                pages::controls::show(ui, self, &mut f);
                pages::racing::show(ui, self, &mut f);
                pages::agent::show(ui, self, &mut f);
                pages::paths::show(ui, self, &mut f);
                if f.matches == 0 {
                    text(ui, SA::SEARCH_EMPTY(), ty::BODY, TEXT_DIM);
                }
            }
            if f.changed {
                self.dirty = true;
            }
        });
        if !beside {
            if explains {
                widgets::explanation_line(ui, Rect::from_min_max(pos2(col.left(), col.bottom() + 6.0), pos2(all.right(), rect.bottom())));
            }
            return;
        }
        let right = Rect::from_min_max(pos2(col.right() + 48.0, all.top()), all.max);
        scroll_in(ui, "explanation", right, None, |ui| {
            widgets::explanation(ui);
            ui.add_space(20.0);
            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), egui::Sense::hover());
            ui.painter().hline(line.x_range(), line.center().y, Stroke::new(1.0, BORDER));
            ui.add_space(12.0);
            if self.page == Page::Graphics && query.is_empty() {
                text(ui, SG::GPU_LABEL(), ty::SMALL, TEXT_DIM);
                text(ui, if self.gpu_name.is_empty() { SG::GPU_UNKNOWN() } else { &self.gpu_name }, ty::CONTROL, TEXT);
                ui.add_space(12.0);
            }
            if query.is_empty() && button(ui, SA::RESET_PAGE(), BtnSize::Regular, false, true) {
                self.reset_current_page();
            }
        });
    }

    fn draw_foot(&self, ui: &mut Ui, at: Pos2, right: f32) {
        let pages = SA::KEY_PAGES().replace("{n}", &Menu::of(self.edition).len().to_string());
        let list: &[(Key, &str)] = match self.page {
            Page::Tracks => &[(Key::Word(SA::KEY_ENTER()), SA::DO_DRIVE()), (Key::Word(SA::KEY_ARROWS()), SA::DO_CHOOSE()), (Key::Word(&pages), SA::DO_PAGES())],
            Page::Servers => &[(Key::Word(SA::KEY_TAB()), SA::DO_NEXT()), (Key::Word(&pages), SA::DO_PAGES())],
            Page::Mods => &[(Key::Word(SA::KEY_TAB()), SA::DO_NEXT()), (Key::Word(SA::KEY_ESC()), SA::DO_BACK()), (Key::Word(&pages), SA::DO_PAGES())],
            _ => &[(Key::UpDown, SA::DO_SETTING()), (Key::LeftRight, SA::DO_CHANGE()), (Key::Word("Ctrl+F"), SA::DO_SEARCH())],
        };
        let x = hints(ui, at, list) + 30.0;
        let settings = Menu::of_page(self.page) == Menu::Settings;
        let (msg, color) = match &self.save_result {
            Some(Err(e)) => (format!("{}: {e}", SA::SAVE_FAILED()), WARN),
            _ if settings && !matches!(self.page, Page::Agent | Page::Paths | Page::Info) => (SA::AUTO_SAVE_IN().to_string(), TEXT_MUTED),
            _ => return,
        };
        let msg = widgets::elided(ui, &msg, ty::SMALL, color, (right - x).max(40.0));
        let place = Rect::from_min_size(pos2(right - msg.size().x, at.y - msg.size().y / 2.0), msg.size());
        ui.painter().galley(place.min, msg, color);
        ui.interact(place, egui::Id::unique("saved"), egui::Sense::hover()).on_hover_text(self.shown_path(&self.settings_path));
    }
}

/// A key of the line at the foot of a page.
pub enum Key<'a> {
    Word(&'a str),
    UpDown,
    LeftRight,
}

/// Keys and what they do, from `at` (left, middle) on; the right end.
pub fn hints(ui: &Ui, at: Pos2, list: &[(Key, &str)]) -> f32 {
    let p = ui.painter();
    let mut x = at.x;
    for (key, what) in list {
        x = match key {
            Key::Word(w) => p.text(pos2(x, at.y), Align2::LEFT_CENTER, *w, semi(ty::SMALL), TEXT).right(),
            Key::UpDown | Key::LeftRight => {
                let up = matches!(key, Key::UpDown);
                for (i, turned) in [-1.0f32, 1.0].into_iter().enumerate() {
                    let c = pos2(x + 5.5 + i as f32 * if up { 13.0 } else { 15.0 }, at.y + 0.5);
                    let to = |along: f32, across: f32| if up { c + vec2(across, along * turned) } else { c + vec2(along * turned, across) };
                    p.line_segment([to(-5.0, 0.0), to(5.0, 0.0)], Stroke::new(1.5, TEXT));
                    p.add(egui::Shape::line(vec![to(1.5, -3.5), to(5.0, 0.0), to(1.5, 3.5)], Stroke::new(1.5, TEXT)));
                }
                x + 26.0
            }
        };
        x = p.text(pos2(x + 5.0, at.y), Align2::LEFT_CENTER, *what, font(ty::SMALL), TEXT_DIM).right() + 24.0;
    }
    x - 24.0
}

/// The list a page consists of: scrolls in `rect`, and the page is turned only at its end.
pub fn scrolled(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, rect: Rect, to: Option<f32>, add: impl FnOnce(&mut Ui)) {
    let out = scroll_in(ui, id, rect, to, add);
    turning::note(ui, &out);
}

/// The bar, the ring of the focus and what stands out of a row have room on both sides.
fn scroll_in(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, rect: Rect, to: Option<f32>, add: impl FnOnce(&mut Ui)) -> egui::scroll_area::ScrollAreaOutput<()> {
    const AIR: f32 = 14.0;
    let outer = Rect::from_min_max(rect.min - vec2(AIR, 4.0), rect.max + vec2(AIR, 0.0));
    ui.scope_builder(UiBuilder::new().id_salt(("scrolled", &id)).max_rect(outer), |ui| {
        let mut scroll = egui::ScrollArea::vertical().id_salt(id).auto_shrink([false, false]);
        let end = ui.scope_id().with("end");
        if let Some(y) = to {
            // egui does not hold a given offset to the length of the content.
            scroll = scroll.vertical_scroll_offset(y.min(ui.data(|d| d.get_temp(end)).unwrap_or(0.0)));
        }
        let out = scroll.show(ui, |ui| {
            egui::Frame::new().inner_margin(egui::Margin { left: AIR as i8, right: AIR as i8, top: 4, bottom: 16 }).show(ui, |ui| {
                ui.set_width(rect.width());
                add(ui);
            });
        });
        ui.data_mut(|d| d.insert_temp(end, (out.content_size.y - out.inner_rect.height()).max(0.0)));
        out
    })
    .inner
}

/// A notice with its buttons on the right, or below the words where there is no room; which one was pressed.
pub fn notice_line(ui: &mut Ui, tint: Color32, msg: &str, buttons: &[(&str, bool)], progress: Option<f32>) -> Option<usize> {
    const GAP: f32 = 8.0;
    let mut clicked = None;
    widgets::notice(ui, tint, |ui, w| {
        ui.spacing_mut().item_spacing.x = GAP;
        let all: f32 = buttons.iter().map(|(l, _)| button_width(ui, l, BtnSize::Small) + GAP).sum();
        let beside = w - all >= 220.0;
        let words = if beside { w - all } else { w };
        let mut row = |ui: &mut Ui| {
            for (i, (label, primary)) in buttons.iter().enumerate() {
                if button(ui, label, BtnSize::Small, *primary, true) {
                    clicked = Some(i);
                }
            }
        };
        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(vec2(words, H_SMALL), Layout::left_to_right(Align::Center), |ui| {
                ui.set_width(words);
                ui.add(egui::Label::new(egui::RichText::new(msg).font(font(ty::CONTROL)).color(TEXT)).wrap());
            });
            if beside {
                row(ui);
            }
        });
        if !beside {
            ui.horizontal_wrapped(row);
        }
        if let Some(t) = progress {
            ui.add_space(6.0);
            let (bar, _) = ui.allocate_exact_size(vec2(w, 4.0), egui::Sense::hover());
            ui.painter().rect_filled(bar, r(2), BORDER);
            ui.painter().rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * t.clamp(0.0, 1.0), bar.height())), r(2), ACCENT_LIGHT);
        }
    });
    ui.add_space(12.0);
    clicked
}

/// A word of the header, its middle at `at.y`, in `lit` on a field of it under the pointer; its right end and whether it
/// was chosen.
fn nav_word(ui: &mut Ui, at: Pos2, label: &str, size: f32, id: (&str, usize), on: bool, lit: Color32) -> (f32, bool) {
    let galley = ui.painter().layout_no_wrap(label.to_string(), font(size), Color32::PLACEHOLDER);
    let rect = Rect::from_min_size(pos2(at.x, at.y - 18.0), vec2(galley.size().x, 36.0));
    let resp = ui.interact(rect.expand2(vec2(6.0, 0.0)), egui::Id::unique(id), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, label));
    let color = if on { Color32::WHITE } else if resp.hovered() { lit } else { TEXT };
    if resp.hovered() && !on {
        ui.painter().rect_filled(Rect::from_center_size(rect.center(), vec2(rect.width() + 12.0, 30.0)), r(4), lit.gamma_multiply(0.14));
    }
    ui.painter().galley(pos2(at.x, at.y - galley.size().y / 2.0), galley, color);
    widgets::draw_focus_ring(ui.painter(), rect.expand2(vec2(5.0, 0.0)), 4, resp.has_focus());
    (rect.right(), widgets::activated(ui, &resp))
}

/// One of the settings pages, at the left.
fn side_word(ui: &mut Ui, rect: Rect, label: &str, i: usize, on: bool) -> bool {
    let resp = ui.interact(rect, egui::Id::unique(("settings-page", i)), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, label));
    let color = if on { Color32::WHITE } else if resp.hovered() { TEXT } else { TEXT_DIM };
    let word = widgets::elided(ui, label, ty::BODY, color, rect.width() - 18.0);
    if on {
        ui.painter().rect_filled(Rect::from_min_size(rect.min, vec2(3.0, rect.height())), r(0), ACCENT);
    }
    ui.painter().galley(pos2(rect.left() + 18.0, rect.center().y - word.size().y / 2.0), word, color);
    widgets::draw_focus_ring(ui.painter(), rect.shrink(3.0), 4, resp.has_focus());
    widgets::activated(ui, &resp)
}

/// Both halves by name, the one that is on filled and with a mark. The other one if it was chosen.
fn edition_switch(ui: &mut Ui, left: Pos2, widths: [f32; 2], size: f32, now: Edition) -> Option<Edition> {
    let whole = Rect::from_min_size(pos2(left.x, left.y - H_REGULAR / 2.0), vec2(widths[0] + widths[1], H_REGULAR));
    ui.painter().rect_stroke(whole, r(4), Stroke::new(1.0, BORDER_STRONG), egui::StrokeKind::Inside);
    let (mut to, mut x) = (None, whole.left());
    for (e, w) in crate::edition::BOTH.into_iter().zip(widths) {
        let rect = Rect::from_min_size(pos2(x, whole.top()), vec2(w, whole.height()));
        x += w;
        let on = e == now;
        let resp = ui.interact(rect, egui::Id::unique(("edition", crate::edition::word(e))), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, e.label()));
        let p = ui.painter();
        let color = if on { INK } else if resp.hovered() { Color32::WHITE } else { TEXT_DIM };
        let word = p.layout_no_wrap(e.label().to_string(), if on { semi(size) } else { font(size) }, color);
        let mark = if on { 20.0 } else { 0.0 };
        let start = rect.center().x - (word.size().x + mark) / 2.0;
        if on {
            p.rect_filled(rect, r(4), TEXT);
            widgets::icon(p, widgets::Icon::Check, pos2(start + 6.0, rect.center().y), 6.5, INK);
        }
        p.galley(pos2(start + mark, rect.center().y - word.size().y / 2.0), word, color);
        widgets::draw_focus_ring(p, rect, 4, resp.has_focus());
        if widgets::activated(ui, &resp) && !on {
            to = Some(e);
        }
    }
    to
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_closes_the_page_of_an_addon_first() {
        let mut st = LauncherState::new(true);
        st.set_edition(Edition::Mods);
        (st.page, st.search) = (Page::Mods, "x".into());
        st.mods_view.open(ModKey::Addon("portal"));
        st.mods.confirm = Some(crate::mods::Confirm::Remove("clock".into()));
        st.escape();
        assert!(st.search.is_empty() && st.mods.confirm.is_some());
        st.escape();
        assert!(st.mods.confirm.is_none() && st.mods_view.open.is_some());
        st.escape();
        assert!(st.page == Page::Mods && st.mods_view.open.is_none());
        st.mods_view.open(ModKey::Addon("portal"));
        st.mouse_back();
        st.mouse_back();
        assert!(st.page == Page::Mods && st.mods_view.open.is_none(), "the mouse never leaves the page");
        st.escape();
        assert!(st.page == Page::Play);
    }

    #[test]
    fn a_key_with_another_job_is_asked_for_first() {
        let mut st = LauncherState::new(true);
        let press = |st: &mut LauncherState, a, slot, key: &str| {
            st.capture = Some(CaptureTarget::Player(a, slot));
            assert!(st.captures_keys());
            st.handle_key_capture(key.into());
            assert!(st.capture.is_none());
        };
        let shown = |st: &LauncherState, s: &Seat, a| st.settings.controls.player_inputs(s, a);
        press(&mut st, PlayerAction::Item, 0, "KeyT");
        assert_eq!((shown(&st, &Seat::Left, PlayerAction::Item), st.clash.is_none(), st.dirty), (vec!["KeyT".to_string()], true, true));
        press(&mut st, PlayerAction::Item, 1, "Enter");
        let c = st.clash.take().unwrap();
        assert_eq!(c.owner.as_ref().and_then(|o| o.player.clone()), Some(Seat::Right));
        assert_eq!(shown(&st, &Seat::Left, PlayerAction::Item), ["KeyT"], "nothing changes before the answer");
        st.set_player_slot(c.action, c.slot, Some(c.input));
        assert_eq!(shown(&st, &Seat::Left, PlayerAction::Item), ["KeyT", "Enter"]);
        assert_eq!(shown(&st, &Seat::Right, PlayerAction::Respawn), ["NumpadEnter", "ControlRight"]);
        press(&mut st, PlayerAction::Jump, 0, "Escape");
        assert!(st.clash.take().unwrap().owner.unwrap().reserved);
        if cfg!(windows) {
            press(&mut st, PlayerAction::Jump, 0, "ShiftLeft");
            assert!(st.clash.take().unwrap().owner.is_none());
        }
    }

    #[test]
    fn only_the_chosen_controller_sets_its_keys() {
        let mut st = LauncherState::new(true);
        let pad = |id: &str| PadId { id: id.into(), name: id.into() };
        st.seat = Seat::Pad(pad("a"));
        st.capture = Some(CaptureTarget::Player(PlayerAction::Jump, 0));
        assert!(!st.captures_keys());
        st.handle_pad_capture("Select".into(), Some(pad("b")));
        assert!(st.capture.is_some());
        st.handle_pad_capture("Select".into(), Some(pad("a")));
        assert!(st.capture.is_none());
        assert_eq!(st.settings.controls.player_inputs(&st.seat, PlayerAction::Jump), ["Select"]);
        assert_eq!(st.settings.controls.player_inputs(&Seat::Pad(pad("b")), PlayerAction::Jump), ["RightTrigger"]);
    }

    #[test]
    fn keys_chosen_in_the_game_are_not_overwritten() {
        let dir = std::env::temp_dir().join(format!("tmf-launcher-keys-{}", std::process::id()));
        let mut st = LauncherState::new(true);
        (st.shot, st.settings_path) = (false, dir.join("settings.toml"));
        st.save();
        let mut game = Settings::load(&st.settings_path).unwrap();
        game.controls.set_player_inputs(&Seat::Right, PlayerAction::Jump, vec!["KeyL".into()]);
        std::thread::sleep(std::time::Duration::from_millis(30));
        game.save(&st.settings_path).unwrap();
        st.reread();
        st.settings.audio.music = 0.25;
        st.save();
        let now = Settings::load(&st.settings_path).unwrap();
        assert_eq!((now.controls.player_inputs(&Seat::Right, PlayerAction::Jump), now.audio.music), (vec!["KeyL".to_string()], 0.25));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn each_half_has_its_menu_and_the_original_nothing_of_mods() {
        let mut st = LauncherState::new(true);
        assert_eq!(st.edition, Edition::Original);
        assert!(!Menu::of(Edition::Original).contains(&Menu::Mods) && Menu::of(Edition::Mods).contains(&Menu::Mods));
        for e in crate::edition::BOTH {
            assert!(Menu::of(e).starts_with(&[Menu::Play, Menu::Tracks, Menu::Servers]) && Menu::of(e).ends_with(&[Menu::Settings]));
        }
        st.set_edition(Edition::Mods);
        st.open_menu(Menu::Mods);
        assert!(st.page == Page::Mods && !st.servers.form.plain);
        st.set_edition(Edition::Original);
        assert!(st.page == Page::Play && st.servers.form.plain);
        st.go(Page::Racing);
        st.go(Page::Tracks);
        st.open_menu(Menu::Settings);
        assert_eq!(st.page, Page::Racing, "the settings open where they were left");
        assert_ne!(LauncherState::client_path(Edition::Original), LauncherState::client_path(Edition::Mods));
    }

    /// One frame at `time` with the pointer at `at` and these turns of the wheel.
    fn wheel(ctx: &egui::Context, st: &mut LauncherState, time: f64, at: Pos2, turns: &[f32]) {
        let mut events = vec![egui::Event::PointerMoved(at)];
        events.extend(turns.iter().map(|y| egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0.0, *y),
            modifiers: Default::default(),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        }));
        let raw = egui::RawInput { time: Some(time), events, screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1240.0, 780.0))), ..Default::default() };
        ctx.run_ui(raw, |ui| st.ui(ui)).textures_delta.clear();
    }

    #[test]
    fn the_wheel_leads_through_the_pages_and_stops_at_both_ends() {
        let (ctx, mut st) = (crate::theme::context(), LauncherState::new(true));
        st.set_edition(Edition::Mods);
        let (mut time, at) = (0.0, pos2(620.0, 80.0));
        let mut turn = |st: &mut LauncherState, y: f32| {
            for i in 0..40 {
                time += 0.016;
                wheel(&ctx, st, time, at, &[y][..usize::from(i == 20)]);
            }
            st.page
        };
        assert_eq!(turn(&mut st, 1.0), Page::Play, "nothing above the first");
        assert_eq!(turn(&mut st, -1.0), Page::Tracks);
        // Beside the list, too, the page is turned only once the list is at its end.
        assert_eq!((turn(&mut st, -1.0), turn(&mut st, 1.0)), (Page::Tracks, Page::Play));
        st.go(Page::Mods);
        assert_eq!(turn(&mut st, -1.0), Page::Graphics, "a page that fits the window has nothing to scroll");
        st.go(Page::Info);
        assert_eq!(turn(&mut st, -100.0), Page::Info);
        assert_eq!(turn(&mut st, -1.0), Page::Info, "nothing below the last, and not round to the first");
    }

    #[test]
    fn a_list_scrolls_to_its_end_before_the_page_is_turned() {
        let (ctx, mut st) = (crate::theme::context(), LauncherState::new(true));
        st.go(Page::Tracks);
        let (mut time, at) = (0.0, pos2(620.0, 500.0));
        let mut frames = |st: &mut LauncherState, n: usize, y: &[f32]| {
            for _ in 0..n {
                time += 0.016;
                wheel(&ctx, st, time, at, y);
            }
        };
        frames(&mut st, 5, &[]);
        // One movement, far longer than the list.
        frames(&mut st, 120, &[-3.0]);
        assert_eq!(st.page, Page::Tracks);
        frames(&mut st, 40, &[]);
        assert!(!turning::has_room(&ctx, Some(at), -1.0) && turning::has_room(&ctx, Some(at), 1.0), "at the end");
        frames(&mut st, 1, &[-1.0]);
        assert_eq!(st.page, Page::Servers);
        frames(&mut st, 30, &[-1.0]);
        assert_eq!(st.page, Page::Servers, "one page for one movement");
        assert!(!turning::has_room(&ctx, Some(at), 1.0), "and the new one has not scrolled with it");
    }

    #[test]
    fn nothing_turns_the_page_while_something_is_open() {
        type Set = fn(&mut LauncherState);
        let cases: [(&str, Set); 5] = [
            ("intro", |st| st.intro = Some(crate::intro::Intro::at(0.0))),
            ("news", |st| st.play.news_open = true),
            ("question", |st| st.mods.confirm = Some(crate::mods::Confirm::Enable("random".into()))),
            ("key", |st| st.capture = Some(CaptureTarget::Player(PlayerAction::Jump, 0))),
            ("nothing", |_| ()),
        ];
        for (name, set) in cases {
            let (ctx, mut st) = (crate::theme::context(), LauncherState::new(true));
            st.set_edition(Edition::Mods);
            pages::mods::sample(&mut st.mods);
            set(&mut st);
            for i in 0..30 {
                wheel(&ctx, &mut st, f64::from(i) * 0.016, pos2(620.0, 80.0), if i == 20 { &[-1.0] } else { &[] });
            }
            assert_eq!(st.page, if name == "nothing" { Page::Tracks } else { Page::Play }, "{name}");
        }
    }

    #[test]
    fn a_field_and_a_held_button_keep_the_wheel() {
        let (ctx, mut st) = (crate::theme::context(), LauncherState::new(true));
        st.set_edition(Edition::Mods);
        st.go(Page::Mods);
        let at = pos2(620.0, 700.0);
        (0..5).for_each(|i| wheel(&ctx, &mut st, f64::from(i) * 0.016, at, &[]));
        assert!(!st.wheel_is_busy(&ctx));
        let button = |ctx: &egui::Context, st: &mut LauncherState, time, pos, pressed| {
            let e = egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            let raw = egui::RawInput { time: Some(time), events: vec![egui::Event::PointerMoved(pos), e], screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1240.0, 780.0))), ..Default::default() };
            ctx.run_ui(raw, |ui| st.ui(ui)).textures_delta.clear();
        };
        button(&ctx, &mut st, 0.1, at, true);
        assert!(st.wheel_is_busy(&ctx), "held");
        button(&ctx, &mut st, 0.2, at, false);
        assert!(!st.wheel_is_busy(&ctx));
        // Down the left side to the search field.
        let mut time = 1.0;
        let found = (180..340).step_by(8).any(|y| {
            for pressed in [true, false] {
                time += 0.1;
                button(&ctx, &mut st, time, pos2(110.0, y as f32), pressed);
            }
            ctx.text_edit_focused()
        });
        assert!(found && st.page == Page::Mods);
        wheel(&ctx, &mut st, time + 1.0, at, &[-1.0]);
        assert_eq!(st.page, Page::Mods, "the field has the focus");
    }

    #[test]
    fn a_page_on_its_way_can_be_drawn_at_every_point() {
        let (ctx, mut st) = (crate::theme::context(), LauncherState::new(true));
        st.set_edition(Edition::Mods);
        st.turning.shot_t = Some(0.3);
        for (i, page) in [Page::Play, Page::Mods, Page::Tracks, Page::Racing, Page::Audio, Page::Play].into_iter().enumerate() {
            st.go(page);
            (0..3).for_each(|n| wheel(&ctx, &mut st, i as f64 + f64::from(n) * 0.016, pos2(5.0, 5.0), &[]));
            assert_eq!(st.turning.moves(), i > 0);
        }
        st.set_edition(Edition::Original);
        wheel(&ctx, &mut st, 9.0, pos2(5.0, 5.0), &[]);
        assert!(!st.turning.moves(), "the other half is there at once");
    }

    #[test]
    fn the_keys_begin_at_the_first_track_from_wherever_the_page_came() {
        for from in [Page::Play, Page::Servers] {
            let (ctx, mut st) = (crate::theme::context(), LauncherState::new(true));
            let mut time = 0.0;
            let mut frames = |st: &mut LauncherState| {
                for _ in 0..4 {
                    time += 0.016;
                    wheel(&ctx, st, time, pos2(620.0, 500.0), &[]);
                }
            };
            st.go(from);
            frames(&mut st);
            st.go(Page::Tracks);
            for t in [0.0, 0.2, 0.6] {
                st.turning.shot_t = Some(t);
                frames(&mut st);
                assert!(ctx.memory(|m| m.focused().is_none()), "{from:?} {t}");
            }
            st.turning.shot_t = Some(1.0);
            frames(&mut st);
            assert!(ctx.memory(|m| m.focused().is_some()) && !turning::has_room(&ctx, Some(pos2(620.0, 500.0)), 1.0), "{from:?}: not scrolled");
        }
    }

    #[test]
    fn every_page_draws_in_every_size_with_long_words() {
        let ctx = crate::theme::context();
        let mut st = LauncherState::new(true);
        for e in crate::edition::BOTH {
            st.set_edition(e);
            for page in Page::SETTINGS.into_iter().chain([Page::Play, Page::Tracks, Page::Servers]).chain(e.has_mods().then_some(Page::Mods)) {
                st.go(page);
                for size in [vec2(640.0, 480.0), vec2(920.0, 620.0), vec2(1240.0, 780.0), vec2(2560.0, 1440.0)] {
                    for _ in 0..3 {
                        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)), ..Default::default() };
                        let mut out = ctx.run_ui(raw, |ui| st.ui(ui));
                        out.textures_delta.clear();
                    }
                }
            }
        }
    }

    #[test]
    fn screenshot_state_is_clean() {
        let mut st = LauncherState::new(true);
        assert!(st.shot);
        assert_eq!(st.page, Page::Play);
        st.settings.graphics.msaa = 2;
        st.page = Page::Graphics;
        st.reset_current_page();
        assert_eq!(st.settings.graphics.msaa, Graphics::maximum().msaa);
        assert!(st.dirty);

        assert_eq!(crate::presets::detect(&LauncherState::new(true).settings.graphics), crate::presets::OpticPreset::Maximum);
        let exe_dir = std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
        assert_eq!(LauncherState::client_path(Edition::Original).parent().unwrap(), exe_dir.as_path());
    }
}
