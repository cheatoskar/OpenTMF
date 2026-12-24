//! Launcher state, shell navigation, unified search, and page routing.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::mpsc::{self, Receiver};

use egui::{Align, Color32, Layout, Pos2, Rect, Stroke, Ui, UiBuilder, vec2};
use tmf_ui::settings::{BindDevice, Graphics, Settings};

use crate::bindings::{self, BindRow};
use crate::branding::{self, APP_NAME, CLIENT_EXE};
use crate::pages::mods::ModKey;
use crate::pages::{self, Filter};
use crate::recent::{self, Recent};
use crate::strings::{app as SA, mods as SM, nav as SN, paths as SP_TXT, play as SP, servers as SV, update as SU};
use crate::system::{self, GamepadProbe, MonitorInfo, PathsDraft, ShimStatus};
use crate::theme::{
    ACCENT, ACCENT_LIGHT, BAD, BORDER, CARD_GAP, H_REGULAR, H_SMALL, R_CARD, R_CONTROL, R_ROW, ROW_PAD,
    SURFACE_SIDEBAR, TEXT, TEXT_DIM, TEXT_MUTED, WARN, ty,
};
use crate::update::{InstallState, Phase, Updater};
use crate::widgets::{self, BtnSize, Icon, alpha, button, button_width, font, nav_item, r};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Play,
    Graphics,
    Audio,
    Controls,
    Paths,
    Mods,
    Servers,
    Info,
}

impl Page {
    pub const ALL: [Page; 8] = [
        Page::Play,
        Page::Graphics,
        Page::Audio,
        Page::Controls,
        Page::Paths,
        Page::Mods,
        Page::Servers,
        Page::Info,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Page::Play => SN::PLAY(),
            Page::Graphics => SN::GRAPHICS(),
            Page::Audio => SN::AUDIO(),
            Page::Controls => SN::CONTROLS(),
            Page::Paths => SN::PATHS(),
            Page::Mods => SN::MODS(),
            Page::Servers => SN::SERVERS(),
            Page::Info => SN::INFO(),
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Page::Play => SN::PLAY_SUB(),
            Page::Graphics => SN::GRAPHICS_SUB(),
            Page::Audio => SN::AUDIO_SUB(),
            Page::Controls => SN::CONTROLS_SUB(),
            Page::Paths => SN::PATHS_SUB(),
            Page::Mods => SN::MODS_SUB(),
            Page::Servers => SN::SERVERS_SUB(),
            Page::Info => SN::INFO_SUB(),
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Page::Play => Icon::Play,
            Page::Graphics => Icon::Graphics,
            Page::Audio => Icon::Audio,
            Page::Controls => Icon::Controls,
            Page::Paths => Icon::Paths,
            Page::Mods => Icon::Mods,
            Page::Servers => Icon::Servers,
            Page::Info => Icon::Info,
        }
    }

    pub fn shortcut(self) -> &'static str {
        match self {
            Page::Play => "Alt+1",
            Page::Graphics => "Alt+2",
            Page::Audio => "Alt+3",
            Page::Controls => "Alt+4",
            Page::Paths => "Alt+5",
            Page::Mods => "Alt+6",
            Page::Servers => "Alt+7",
            Page::Info => "Alt+8",
        }
    }

    pub fn has_settings_reset(self) -> bool {
        matches!(self, Page::Graphics | Page::Audio | Page::Controls)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RecentTab {
    Driven,
    Maps,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CaptureTarget {
    Key(BindRow, usize),
    Pad(BindRow),
}

pub const SCROLL_GUTTER: f32 = 12.0;

pub fn fmt_time(ms: u32) -> String {
    format!("{}:{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000)
}

pub struct LauncherState {
    pub page: Page,
    pub recent_tab: RecentTab,
    pub settings: Settings,
    pub settings_path: PathBuf,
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
    pub updater: Updater,
    pub mods: crate::mods::ModsState,
    pub servers: crate::servers::ServersState,
    pub example: crate::example::Example,
    pub mods_view: pages::mods::ModsView,
    pub play: pages::play::PlayView,
    /// `install.json` `updates` at start: `"self"` lets this launcher update the mods (`mods/auto.rs`).
    pub install_updates: Option<String>,
    restarted: bool,
    pub intro: Option<crate::intro::Intro>,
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
        let settings_path = Settings::default_path();
        let fresh_settings = || Settings { graphics: Graphics::maximum(), ..Settings::default() };
        let (settings, settings_err) = if shot {
            (fresh_settings(), None)
        } else if !settings_path.is_file() {
            (fresh_settings(), None)
        } else {
            match Settings::load(&settings_path) {
                Ok(s) => (s, None),
                Err(e) => (fresh_settings(), Some(e)),
            }
        };
        let paths_file = tmf_paths::config_file().unwrap_or_else(|| PathBuf::from("paths.toml"));
        let paths_draft = if shot { PathsDraft::default() } else { PathsDraft::load_from(&paths_file) };
        let client_exe = Self::client_path();
        let client_exists = client_exe.is_file();
        let packs = if shot { tmf_paths::find_packs(None) } else { paths_draft.effective_packs() };
        let shim = system::detect_fv_shim(paths_draft.fv_override().as_deref(), &client_exe);

        let (recent, recent_rx) = if shot {
            (Some(Recent::sample()), None)
        } else {
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(recent::load());
            });
            (None, Some(rx))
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

        Self {
            page: Page::Play,
            recent_tab: RecentTab::Driven,
            settings,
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
            updater: Updater::new(shot),
            mods: crate::mods::ModsState::new(shot),
            servers: crate::servers::ServersState::new(shot),
            example: crate::example::Example::new(shot),
            mods_view: Default::default(),
            play: Default::default(),
            install_updates: if shot { None } else { tmf_paths::install_file().and_then(|f| crate::mods::auto::updates_value(&f)) },
            restarted: false,
            intro: if shot { None } else { crate::intro::Intro::new() },
        }
    }

    /// Escape: one thing after the other, at last back to the first page.
    pub fn escape(&mut self) {
        if self.capture.take().is_some() {
            return;
        }
        if !self.search.is_empty() {
            self.search.clear();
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

    pub fn client_path() -> PathBuf {
        let name = format!("{CLIENT_EXE}{}", std::env::consts::EXE_SUFFIX);
        std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(|d| d.join(&name)))
            .unwrap_or_else(|| PathBuf::from(name))
    }

    pub fn refresh_audio_devices(&mut self) {
        if !self.shot {
            self.audio_rx = Some(system::spawn_audio_probe());
        }
    }

    pub fn refresh_paths_status(&mut self) {
        let client_exe = Self::client_path();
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
        let exe = Self::client_path();
        if !exe.is_file() {
            let expected_dir = exe.parent().map(|d| self.shown_path(d)).unwrap_or_else(|| ".".into());
            self.launch_status = Some((
                false,
                format!("{}. {}: {expected_dir}", SP::CLIENT_MISSING_TITLE(), SP::CLIENT_EXPECTED_DIR()),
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

    pub fn handle_key_capture(&mut self, key_name: String) {
        if let Some(CaptureTarget::Key(row, slot)) = self.capture {
            bindings::set_slot(&mut self.settings.controls, row, BindDevice::Keyboard, slot, Some(&key_name));
            self.capture = None;
            self.bindings_edited();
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
                self.settings.camera = d.camera;
                self.settings.game = d.game;
                self.settings.profile.show_ghosts = d.profile.show_ghosts;
                self.settings.profile.solo_opponents = d.profile.solo_opponents;
                self.settings.profile.display_race_help = d.profile.display_race_help;
            }
            Page::Play | Page::Paths | Page::Mods | Page::Servers | Page::Info => return,
        }
        self.dirty = true;
    }

    fn poll(&mut self) {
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
        if let Some(CaptureTarget::Pad(row)) = self.capture
            && let Some(btn) = self.pads.poll_pressed_button()
        {
            bindings::set_slot(&mut self.settings.controls, row, BindDevice::Pad, 0, Some(&format!("{btn:?}")));
            self.capture = None;
            self.bindings_edited();
        }
        if let Some(c) = &mut self.child
            && let Ok(Some(st)) = c.try_wait()
        {
            self.launch_status = Some((st.success(), format!("{} ({st}).", SP::CLIENT_EXITED())));
            self.child = None;
        }
        self.servers.poll();
        self.example.poll();
        self.updater.poll();
        if self.mods.auto != crate::mods::AutoState::Done {
            self.mods.tick(self.child.is_some());
        }
        self.mods.auto_update(self.updater.prefs.mods_auto_update, self.install_updates.as_deref());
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

    fn draw_update_banner(&mut self, ui: &mut Ui) {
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

        let gap = 8.0;
        // Same right edge as the cards, which keep a gutter for the scroll bar.
        let w = ui.available_width() - SCROLL_GUTTER;
        let mut clicked = None;
        egui::Frame::new()
            .fill(alpha(tint, 22))
            .stroke(Stroke::new(1.0, alpha(tint, 95)))
            .corner_radius(r(R_ROW))
            .inner_margin(ROW_PAD)
            .show(ui, |ui| {
                let inner = w - (ROW_PAD.leftf() + ROW_PAD.rightf()) - 2.0;
                ui.set_width(inner);
                let btns_w: f32 = actions.iter().map(|(l, _, _)| button_width(ui, l, BtnSize::Small) + gap).sum();
                let text_w = (inner - btns_w).max(160.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    ui.allocate_ui_with_layout(vec2(text_w, H_SMALL), Layout::left_to_right(Align::Center), |ui| {
                        ui.set_width(text_w);
                        ui.add(egui::Label::new(egui::RichText::new(&msg).font(font(ty::CONTROL)).color(TEXT)).wrap());
                    });
                    for (label, primary, act) in &actions {
                        if button(ui, label, BtnSize::Small, *primary, true) {
                            clicked = Some(*act);
                        }
                    }
                });
                if let Some(t) = progress {
                    ui.add_space(6.0);
                    let (bar, _) = ui.allocate_exact_size(vec2(inner, 4.0), egui::Sense::hover());
                    ui.painter().rect_filled(bar, r(2), Color32::from_white_alpha(30));
                    let mut fill = bar;
                    fill.set_width(bar.width() * t.clamp(0.0, 1.0));
                    ui.painter().rect_filled(fill, r(2), ACCENT_LIGHT);
                }
            });
        ui.add_space(CARD_GAP);

        match clicked {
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
    fn draw_rights_banner(&mut self, ui: &mut Ui) {
        let Some(key) = self.mods.asks.first().map(|a| ModKey::Mod(a.new.id.clone())) else { return };
        if self.page == Page::Mods && self.mods_view.open.as_ref() == Some(&key) {
            return;
        }
        let inner = ui.available_width() - SCROLL_GUTTER - (ROW_PAD.leftf() + ROW_PAD.rightf()) - 2.0;
        egui::Frame::new()
            .fill(alpha(WARN, 22))
            .stroke(Stroke::new(1.0, alpha(WARN, 95)))
            .corner_radius(r(R_ROW))
            .inner_margin(ROW_PAD)
            .show(ui, |ui| {
                ui.set_width(inner);
                ui.horizontal(|ui| {
                    let text_w = (inner - button_width(ui, SM::BTN_SHOW(), BtnSize::Small) - 8.0).max(160.0);
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.allocate_ui_with_layout(vec2(text_w, H_SMALL), Layout::left_to_right(Align::Center), |ui| {
                        ui.set_width(text_w);
                        ui.add(egui::Label::new(egui::RichText::new(SM::ASK_BANNER()).font(font(ty::CONTROL)).color(TEXT)).wrap());
                    });
                    if button(ui, SM::BTN_SHOW(), BtnSize::Small, true, true) {
                        self.page = Page::Mods;
                        self.search.clear();
                        self.mods_view.open(key);
                    }
                });
            });
        ui.add_space(CARD_GAP);
    }

    fn save(&mut self) {
        if self.shot {
            return;
        }
        self.save_result = Some(self.settings.save(&self.settings_path));
        self.dirty = false;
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
        let full = ui.max_rect();
        widgets::background(ui.painter(), full);

        let sidebar_w = 224.0;
        let sidebar = Rect::from_min_size(full.min + vec2(14.0, 14.0), vec2(sidebar_w, full.height() - 28.0));
        self.draw_sidebar(ui, sidebar);

        let main_left = sidebar.right() + 18.0;
        let main_right = full.right() - 18.0;

        let header_h = if full.width() < 1040.0 { 68.0 } else { 60.0 };
        let header = Rect::from_min_max(Pos2::new(main_left, full.top() + 14.0), Pos2::new(main_right, full.top() + 14.0 + header_h));
        self.draw_header(ui, header);

        let footer_h = 26.0;
        let content = Rect::from_min_max(
            Pos2::new(main_left, header.bottom() + 12.0),
            Pos2::new(main_right, full.bottom() - footer_h - 10.0),
        );
        self.draw_content(ui, content);

        let footer = Rect::from_min_max(
            Pos2::new(main_left, full.bottom() - footer_h - 4.0),
            Pos2::new(main_right, full.bottom() - 6.0),
        );
        self.draw_footer(ui, footer);
        crate::intro::show(&mut self.intro, ui.ctx(), self.shot);
    }

    fn draw_sidebar(&mut self, ui: &mut Ui, rect: Rect) {
        let p = ui.painter();
        p.rect_filled(rect, r(R_CARD), SURFACE_SIDEBAR);
        p.rect_stroke(rect, r(R_CARD), Stroke::new(1.0, BORDER), egui::StrokeKind::Inside);

        let inner = rect.shrink2(vec2(12.0, 14.0));
        ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
            // Brand header
            ui.horizontal(|ui| {
                let (lg_rect, _) = ui.allocate_exact_size(vec2(38.0, 38.0), egui::Sense::hover());
                widgets::logo(ui.painter(), lg_rect);
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new(APP_NAME).font(font(ty::NAV)).color(Color32::WHITE).strong());
                    ui.label(egui::RichText::new(branding::build_version()).font(font(ty::MICRO)).color(TEXT_MUTED));
                });
            });

            ui.add_space(16.0);
            ui.painter().line_segment(
                [Pos2::new(inner.left() + 4.0, ui.cursor().min.y), Pos2::new(inner.right() - 4.0, ui.cursor().min.y)],
                Stroke::new(1.0, BORDER),
            );
            ui.add_space(12.0);

            for page in Page::ALL {
                let sel = self.page == page && self.search.trim().is_empty();
                if nav_item(ui, page.icon(), page.label(), page.shortcut(), sel) {
                    self.page = page;
                    self.search.clear();
                    self.capture = None;
                    while self.mods_view.back() {}
                }
                ui.add_space(3.0);
            }

            ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                if nav_item(ui, Icon::Power, SA::QUIT(), "", false) {
                    self.quit = true;
                }
            });
        });
    }

    fn draw_header(&mut self, ui: &mut Ui, rect: Rect) {
        let searching = !self.search.trim().is_empty();
        ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
            let avail_w = rect.width();
            let search_box_w = if !self.search.is_empty() {
                if avail_w < 760.0 { 244.0 } else { 276.0 }
            } else if avail_w < 760.0 {
                228.0
            } else {
                256.0
            };
            let reset_w = if !searching && self.page.has_settings_reset() { 150.0 } else { 0.0 };
            let left_w = (avail_w - search_box_w - reset_w - 16.0).max(180.0);

            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(vec2(left_w, rect.height()), Layout::top_down(Align::LEFT), |ui| {
                    ui.set_width(left_w);
                    let title = if searching { SA::SEARCH_TITLE() } else { self.page.label() };
                    let sub = if searching {
                        format!("“{}”", self.search.trim())
                    } else {
                        self.page.subtitle().to_string()
                    };
                    ui.label(egui::RichText::new(title).font(font(ty::TITLE)).color(Color32::WHITE).strong());
                    ui.label(egui::RichText::new(sub).font(font(ty::CONTROL)).color(TEXT_DIM));
                });

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let search_id = ui.make_persistent_id("launcher_search_box");
                    let search_focused = ui.memory(|m| m.has_focus(search_id));
                    let stroke = if search_focused {
                        Stroke::new(1.5, ACCENT_LIGHT)
                    } else {
                        Stroke::new(1.0, BORDER)
                    };
                    egui::Frame::new()
                        .fill(crate::theme::SURFACE_CARD)
                        .stroke(stroke)
                        .corner_radius(r(R_CONTROL))
                        .inner_margin(egui::Margin::symmetric(10, ((H_REGULAR - 22.0 - 2.0) / 2.0) as i8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (ic_rect, _) = ui.allocate_exact_size(vec2(18.0, 20.0), egui::Sense::hover());
                                widgets::icon(ui.painter(), Icon::Search, ic_rect.center(), 6.5, TEXT_DIM);
                                let edit_w = if !self.search.is_empty() {
                                    (search_box_w - 108.0).max(100.0)
                                } else {
                                    (search_box_w - 46.0).max(130.0)
                                };
                                let resp = ui.add_sized(
                                    vec2(edit_w, crate::theme::H_COMPACT),
                                    egui::TextEdit::singleline(&mut self.search)
                                        .id(search_id)
                                        .hint_text(SA::SEARCH_HINT())
                                        .frame(egui::Frame::NONE)
                                        .align(egui::Align2::LEFT_CENTER)
                                        .min_size(vec2(edit_w, crate::theme::H_COMPACT))
                                        .font(font(ty::CONTROL))
                                        .text_color(TEXT),
                                );
                                if self.focus_search {
                                    resp.request_focus();
                                    self.focus_search = false;
                                }
                                if !self.search.is_empty() && button(ui, SA::SEARCH_CLEAR(), BtnSize::Compact, false, true) {
                                    self.search.clear();
                                }
                            });
                        });

                    if !searching && self.page.has_settings_reset() {
                        ui.add_space(6.0);
                        if button(ui, SA::RESET_PAGE(), BtnSize::Regular, false, true) {
                            self.reset_current_page();
                        }
                    }
                });
            });
        });
    }

    fn draw_content(&mut self, ui: &mut Ui, rect: Rect) {
        let q = self.search.trim().to_lowercase();
        ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
            if let Some(e) = &self.settings_err {
                let msg = format!("{} ({e}). {}", SA::SETTINGS_CORRUPT_PREFIX(), SA::SETTINGS_CORRUPT_HINT());
                widgets::banner(ui, WARN, WARN, &msg);
            }
            self.draw_update_banner(ui);
            self.draw_rights_banner(ui);

            if !q.is_empty() {
                egui::ScrollArea::vertical()
                    .id_salt("search_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width() - SCROLL_GUTTER);
                        let mut f = Filter::new(&q);
                        pages::graphics::show(ui, self, &mut f);
                        pages::audio::show(ui, self, &mut f);
                        pages::controls::show(ui, self, &mut f);
                        pages::paths::show(ui, self, &mut f);
                        if f.changed {
                            self.dirty = true;
                        }
                        if f.matches == 0 {
                            ui.add_space(16.0);
                            ui.label(egui::RichText::new(SA::SEARCH_EMPTY()).font(font(ty::BODY)).color(TEXT_DIM));
                        }
                        ui.add_space(CARD_GAP);
                    });
                return;
            }

            if matches!(self.page, Page::Play | Page::Mods) {
                // Same right edge as the scrolling pages, which keep a gutter for the scroll bar.
                // Below any banner above. The Mods page scrolls its own parts.
                let mut body = ui.available_rect_before_wrap();
                body.max.x -= SCROLL_GUTTER;
                ui.scope_builder(UiBuilder::new().max_rect(body), |ui| match self.page {
                    Page::Mods => pages::mods::show(ui, self),
                    _ => pages::play::show(ui, self),
                });
                return;
            }

            let mut scroll = egui::ScrollArea::vertical().id_salt(("page_scroll", self.page as u8)).auto_shrink([false, false]);
            if let Some(y) = self.shot_scroll {
                scroll = scroll.vertical_scroll_offset(y);
            }
            scroll.show(ui, |ui| {
                    ui.set_width(ui.available_width() - SCROLL_GUTTER);
                    let mut f = Filter::new("");
                    match self.page {
                        Page::Play | Page::Mods => {}
                        Page::Graphics => pages::graphics::show(ui, self, &mut f),
                        Page::Audio => pages::audio::show(ui, self, &mut f),
                        Page::Controls => pages::controls::show(ui, self, &mut f),
                        Page::Paths => pages::paths::show(ui, self, &mut f),
                        Page::Servers => pages::servers::show(ui, self),
                        Page::Info => pages::info::show(ui, self),
                    }
                    if f.changed {
                        self.dirty = true;
                    }
                    ui.add_space(CARD_GAP);
                });
        });
    }

    fn draw_footer(&self, ui: &mut Ui, rect: Rect) {
        let (msg, col) = match (&self.save_result, self.shot) {
            (_, true) => (SA::SHOT_NOTICE().to_string(), TEXT_DIM),
            (Some(Err(e)), _) => (format!("{}: {e}", SA::SAVE_FAILED()), WARN),
            (Some(Ok(())), _) => (format!("{} {}", SA::SAVED_IN(), self.shown_path(&self.settings_path)), TEXT_DIM),
            (None, _) => (format!("{} {}", SA::AUTO_SAVE_IN(), self.shown_path(&self.settings_path)), TEXT_MUTED),
        };
        let y = rect.center().y;
        if self.page != Page::Play || !self.search.trim().is_empty() {
            ui.painter().text(Pos2::new(rect.left() + 2.0, y), egui::Align2::LEFT_CENTER, msg, font(ty::SMALL), col);
            return;
        }
        let mut x = rect.left() + 2.0;
        for (i, (name, ok, place)) in pages::play::needs(self).into_iter().enumerate() {
            ui.painter().circle_filled(Pos2::new(x + 4.0, y), 4.0, if ok { crate::theme::GOOD } else { crate::theme::BAD });
            let word = if ok { name.to_string() } else { format!("{name}: {}", SP::MISSING()) };
            let word = ui.painter().text(Pos2::new(x + 14.0, y), egui::Align2::LEFT_CENTER, word, font(ty::SMALL), TEXT_DIM);
            ui.interact(word.expand(4.0), egui::Id::unique(("play-need", i)), egui::Sense::hover()).on_hover_text(place);
            x = word.right() + 18.0;
        }
        let msg = widgets::elided(ui, &msg, ty::SMALL, col, (rect.right() - SCROLL_GUTTER - x).max(40.0));
        ui.painter().galley(Pos2::new(rect.right() - SCROLL_GUTTER - msg.size().x, y - msg.size().y / 2.0), msg, col);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_closes_the_page_of_an_addon_first() {
        let mut st = LauncherState::new(true);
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
    fn eight_pages_and_screenshot_state_are_clean() {
        assert_eq!(Page::ALL.len(), 8);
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
        assert_eq!(LauncherState::client_path().parent().unwrap(), exe_dir.as_path());
    }
}
