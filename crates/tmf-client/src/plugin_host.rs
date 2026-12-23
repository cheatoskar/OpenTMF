//! The client's side of the native plugin host (`tmf-plugins`, docs/PLUGIN-API.md): starts it, feeds it the game
//! state and events once per frame, routes input to its Dear ImGui and hands its draw data to `plugin_gfx`.
//! Without an installed plugin package nothing starts and every call here returns at once, so the client looks and
//! runs as before, until the player opens the menu for our own page (`modes_page.rs`).

use crate::sim_thread::{PluginTick, PluginTickKind, StartPhase};
use crate::{App, Phase};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;
use tmf_plugins::abi::*;
use tmf_plugins::control::{Command, FileInfo, FileKind, Play};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{KeyCode, PhysicalKey};

/// Per-race bookkeeping for the events the host derives itself.
#[derive(Default)]
pub struct PluginHost {
    on: bool,
    /// No package is installed: what [`PluginHost::wake`] starts the host with.
    asleep: Option<(Option<PathBuf>, bool, bool)>,
    /// At least one package is installed.
    packages: bool,
    out: tmf_plugins::FrameOutput,
    last: Option<Instant>,
    /// Identity of the race whose MAP_LOADED went out (address of the boxed `Race`).
    race_key: usize,
    started_run: Option<u64>,
    ended_run: Option<u64>,
    /// FINISH waits until the main thread knows whether it is a record (at most `FINISH_WAIT` frames).
    pending_finish: Option<(PluginTick, i32, u32)>,
    in_menu: bool,
    /// The current race is a replay being watched (also a run played again on the result screen).
    watched: bool,
    /// Checkpoint times of player 0's running attempt.
    cp_times: Vec<i32>,
    ctrl: bool,
    shift: bool,
    alt: bool,
    eaten: Eaten,
    /// Ghosts plugins added (`OTMF_PLAY_ADD_GHOST`): replay path and plugin id, for `OTMF_GHOST_ADDED_BY_ME`.
    added_ghosts: Vec<(PathBuf, String)>,
    /// The map of the open editor as last given to the host.
    editor_map: Option<tmf_plugins::MapData>,
    /// Added during a run: they join at the next start (never a restart for them).
    ghosts_at_restart: Vec<crate::ghost::Ghost>,
    /// `TMF_PLUGIN_SCRIPT` step `focus`: the plugin UI acts as if the window had focus (automated runs open
    /// without it, and the top bar only slides in for a focused window).
    pub(crate) script_focus: bool,
}

const FINISH_WAIT: u32 = 30;

/// `<data>` for plugins: `TMF_PLUGIN_DATA` (tests and plugin developers: an own folder with `plugins/` and `logs/`
/// without touching the player's data), else `tmf_paths::data_dir()`. Automated runs load plugins only from
/// `TMF_PLUGIN_DATA`, so the player's installed plugins never change a measurement.
fn plugin_data_dir(automated: bool) -> Option<PathBuf> {
    match std::env::var_os("TMF_PLUGIN_DATA") {
        Some(d) => Some(PathBuf::from(d)),
        None if automated => None,
        None => tmf_paths::data_dir(),
    }
}

/// The game's list font (horizon-ui-core's game font, spec 5.3): a loose file of the install.
fn game_font(packs: Option<&Path>) -> Option<Vec<u8>> {
    let game = tmf_paths::game_dir_of(packs?);
    std::fs::read(tmf_paths::resolve_ci(&game, "GameData/Menu/Media/Font/United_Textures/United_00.dds")?).ok()
}

/// One bit per environment pack present, in `OtmfGameInfo.environments` order (Desert = Speed.pak, Snow = Alpine.pak).
fn environments_of(packs: Option<&Path>) -> u32 {
    let Some(packs) = packs else { return 0 };
    ["Stadium", "Island", "Bay", "Coast", "Speed", "Rally", "Alpine"]
        .iter()
        .enumerate()
        .filter(|(_, n)| tmf_paths::resolve_ci(packs, &format!("{n}.pak")).is_some())
        .fold(0, |m, (i, _)| m | 1 << i)
}

impl PluginHost {
    pub fn start(packs: Option<&Path>, safe_mode: bool, automated: bool) -> PluginHost {
        let host = PluginHost::start_with(tmf_plugins::start, packs, safe_mode, automated);
        if host.on || plugin_data_dir(automated).is_none() {
            return PluginHost { packages: host.on, ..host };
        }
        PluginHost { asleep: Some((packs.map(Path::to_path_buf), safe_mode, automated)), ..host }
    }

    /// The menu is wanted although no package is installed.
    fn wake(&mut self) {
        if let Some((packs, safe_mode, automated)) = self.asleep.take() {
            let keys = (self.ctrl, self.shift, self.alt);
            *self = PluginHost::start_with(tmf_plugins::start_without_packages, packs.as_deref(), safe_mode, automated);
            (self.ctrl, self.shift, self.alt) = keys;
        }
    }

    fn start_with(start: fn(tmf_plugins::Config) -> bool, packs: Option<&Path>, safe_mode: bool, automated: bool) -> PluginHost {
        let Some(data_dir) = plugin_data_dir(automated) else { return PluginHost::default() };
        let t = crate::platform::timestamp();
        let exe_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)).unwrap_or_default();
        let environments = environments_of(packs);
        // Before the start: a plugin may ask from its init.
        let user_dirs = tmf_paths::user_dirs_for(packs);
        tmf_plugins::mods::set_lister(move || {
            tmf_tmx::Dirs::system().map(|d| crate::resource_packs::list(&crate::resource_packs::roots(&user_dirs, &d))).unwrap_or_default()
        });
        let ok = start(tmf_plugins::Config {
            data_dir,
            host_version: env!("CARGO_PKG_VERSION").into(),
            language: "en".into(),
            // Header: game_folder = the OpenTMF install, install_folder = the TMNF/TMUF install whose packs we read.
            game_folder: exe_dir.to_string_lossy().into_owned(),
            user_folder: user_folder(&tmf_paths::user_dirs_for(packs), tmf_paths::data_dir().as_deref()).to_string_lossy().into_owned(),
            install_folder: packs.map(|p| tmf_paths::game_dir_of(p).to_string_lossy().into_owned()).unwrap_or_default(),
            variant: if environments & !1 != 0 { OTMF_VARIANT_UNITED } else { OTMF_VARIANT_NATIONS },
            environments,
            safe_mode,
            started_file: format!("{:04}{:02}{:02}-{:02}{:02}{:02}", t[0], t[1], t[2], t[3], t[4], t[5]),
            clipboard_get: tmf_shell::clipboard::text,
            clipboard_set: |s| {
                tmf_shell::clipboard::set_text(s);
            },
        });
        if !ok {
            return PluginHost::default();
        }
        if let Some(font) = game_font(packs) {
            tmf_plugins::set_game_font(&font);
        }
        for (id, file) in tmf_plugins::icon_files() {
            if let Some(p) = plugin_icon(&file) {
                tmf_plugins::set_icon(&id, p.width(), p.height(), p.into_raw());
            }
        }
        tmf_plugins::control::set_inspector(inspect_file);
        tmf_plugins::control::set_roots(control_roots(packs));
        tmf_plugins::page::set(crate::modes_page::NAME, &[]);
        println!("Plugin host: {}", tmf_plugins::log_path().unwrap_or_default());
        // Screenshots of the plugin menu without sending keys to the window.
        if automated && std::env::var_os("TMF_PLUGIN_MENU").is_some() {
            tmf_plugins::input::set_menu(true);
        }
        PluginHost { on: true, in_menu: true, ..Default::default() }
    }

    pub fn own_cursor(&self) -> bool {
        self.on && self.out.own_cursor
    }

    /// The plugin menu was open in the last plugin frame.
    pub fn menu_open(&self) -> bool {
        self.on && self.out.menu_open
    }

    /// The plugin menu is open now, also before its first frame: it takes the inputs.
    pub fn menu_takes_input(&self) -> bool {
        self.on && tmf_plugins::input::menu_open()
    }

    /// At least one package is installed: the phone's plugin button (spec OFFEN-1) and the card in the main menu are
    /// shown only then.
    pub fn can_open_menu(&self) -> bool {
        self.on && self.packages
    }

    /// Opens the plugin menu as the menu key (Insert) does.
    pub fn open_menu(&mut self) {
        self.wake();
        if self.on {
            tmf_plugins::input::set_menu(true);
        }
    }

    /// The phone's back key while the menu is open: Escape, which the menu answers like on the PC (back from a page
    /// of the narrow layout, else close).
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub fn menu_back(&self) {
        if self.on {
            tmf_plugins::input::key("Escape", true, false, false, false, false);
            tmf_plugins::input::key("Escape", false, false, false, false, false);
        }
    }

    /// Routes one window event (spec 5.2). `true`: the game must not use it.
    pub fn window_event(&mut self, event: &WindowEvent) -> bool {
        if self.asleep.is_some() && is_menu_key(event) && ![self.ctrl, self.shift, self.alt].contains(&true) {
            self.open_menu();
            return self.eaten.event(Held::Key(PhysicalKey::Code(KeyCode::Insert)), true, true);
        }
        if !self.on {
            if let WindowEvent::ModifiersChanged(m) = event {
                let s = m.state();
                (self.ctrl, self.shift, self.alt) = (s.control_key(), s.shift_key(), s.alt_key());
            }
            return false;
        }
        use tmf_plugins::input;
        match event {
            WindowEvent::CursorMoved { position, .. } => input::mouse_pos(position.x as f32, position.y as f32),
            WindowEvent::CursorLeft { .. } => {
                input::mouse_pos(-f32::MAX, -f32::MAX);
                false
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let b = match button {
                    MouseButton::Left => 0,
                    MouseButton::Right => 1,
                    MouseButton::Middle => 2,
                    _ => return false,
                };
                let down = *state == ElementState::Pressed;
                let eaten = input::mouse_button(b, down);
                self.eaten.event(Held::Button(b), down, eaten)
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let (x, y) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (*x, *y),
                    MouseScrollDelta::PixelDelta(p) => (p.x as f32 / 40.0, p.y as f32 / 40.0),
                };
                input::wheel(x, y)
            }
            WindowEvent::ModifiersChanged(m) => {
                let s = m.state();
                self.ctrl = s.control_key();
                self.shift = s.shift_key();
                self.alt = s.alt_key();
                input::modifiers(self.ctrl, self.shift, self.alt, s.super_key());
                false
            }
            WindowEvent::Focused(f) => {
                input::focus(*f);
                false
            }
            WindowEvent::KeyboardInput { event: k, .. } => {
                let mut eaten = false;
                if let PhysicalKey::Code(code) = k.physical_key
                    && let Some(name) = key_name(code)
                {
                    eaten = input::key(name, k.state == ElementState::Pressed, self.ctrl, self.shift, self.alt, k.repeat);
                }
                if k.state == ElementState::Pressed
                    && let Some(t) = k.text.as_ref()
                {
                    let printable: String = t.chars().filter(|c| !c.is_control()).collect();
                    if !printable.is_empty() {
                        eaten |= input::text(&printable);
                    }
                }
                self.eaten.event(Held::Key(k.physical_key), k.state == ElementState::Pressed, eaten)
            }
            WindowEvent::Ime(winit::event::Ime::Commit(s)) => input::text(s),
            _ => false,
        }
    }
}

/// The key that opens the menu as long as no package is installed.
fn is_menu_key(event: &WindowEvent) -> bool {
    matches!(event, WindowEvent::KeyboardInput { event: k, .. }
        if k.physical_key == PhysicalKey::Code(KeyCode::Insert) && k.state == ElementState::Pressed && !k.repeat)
}

/// winit key -> ImGui-style key name as `otmf_io_key` and hotkey texts use them.
fn key_name(code: KeyCode) -> Option<&'static str> {
    use KeyCode::*;
    Some(match code {
        KeyA => "A", KeyB => "B", KeyC => "C", KeyD => "D", KeyE => "E", KeyF => "F", KeyG => "G", KeyH => "H", KeyI => "I",
        KeyJ => "J", KeyK => "K", KeyL => "L", KeyM => "M", KeyN => "N", KeyO => "O", KeyP => "P", KeyQ => "Q", KeyR => "R",
        KeyS => "S", KeyT => "T", KeyU => "U", KeyV => "V", KeyW => "W", KeyX => "X", KeyY => "Y", KeyZ => "Z",
        Digit0 => "0", Digit1 => "1", Digit2 => "2", Digit3 => "3", Digit4 => "4", Digit5 => "5", Digit6 => "6", Digit7 => "7",
        Digit8 => "8", Digit9 => "9",
        F1 => "F1", F2 => "F2", F3 => "F3", F4 => "F4", F5 => "F5", F6 => "F6", F7 => "F7", F8 => "F8", F9 => "F9", F10 => "F10",
        F11 => "F11", F12 => "F12",
        Numpad0 => "Numpad0", Numpad1 => "Numpad1", Numpad2 => "Numpad2", Numpad3 => "Numpad3", Numpad4 => "Numpad4",
        Numpad5 => "Numpad5", Numpad6 => "Numpad6", Numpad7 => "Numpad7", Numpad8 => "Numpad8", Numpad9 => "Numpad9",
        NumpadEnter => "NumpadEnter",
        Tab => "Tab", ArrowLeft => "LeftArrow", ArrowRight => "RightArrow", ArrowUp => "UpArrow", ArrowDown => "DownArrow",
        PageUp => "PageUp", PageDown => "PageDown", Home => "Home", End => "End", Insert => "Insert", Delete => "Delete",
        Backspace => "Backspace", Space => "Space", Enter => "Enter", Escape => "Escape",
        ControlLeft => "LeftCtrl", ControlRight => "RightCtrl", ShiftLeft => "LeftShift", ShiftRight => "RightShift",
        AltLeft => "LeftAlt", AltRight => "RightAlt",
        Minus => "Minus", Equal => "Equal", Comma => "Comma", Period => "Period", Slash => "Slash", Semicolon => "Semicolon",
        Quote => "Apostrophe", BracketLeft => "LeftBracket", BracketRight => "RightBracket", Backslash => "Backslash",
        Backquote => "GraveAccent",
        _ => return None,
    })
}

/// Who asked for the replay being saved: a plugin's `save_replay`, else the player.
static SAVE_SOURCE: Mutex<Option<String>> = Mutex::new(None);

/// A replay was saved (REPLAY_SAVED): `source` is the plugin id for `save_replay`, else "opentmf".
pub fn replay_saved(path: &Path) {
    if tmf_plugins::active() {
        let source = SAVE_SOURCE.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_else(|| "opentmf".into());
        tmf_plugins::push_event(tmf_plugins::Event {
            kind: EVENT_REPLAY_SAVED,
            path: path.to_string_lossy().replace('\\', "/"),
            source,
            ..Default::default()
        });
    }
}

// ---------------------------------------------------------------------------------------------- control functions --
// docs/PLUGIN-API.md 6.12, 6.12a: tmf-plugins checks a call against the frame's state and queues it; the client runs
// the queue at the end of the frame (`about_to_wait`).

/// Kind, map UID and environment from the file's header (`play_map_file`).
fn inspect_file(path: &Path) -> Option<FileInfo> {
    let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    let bytes = std::fs::read(path).ok()?;
    let track = tmf_mood::ident::map_ident(&bytes).ok();
    let kind = match (&track, name.contains(".replay")) {
        (Some(_), false) => FileKind::Track,
        (None, _) | (Some(_), true) => FileKind::Replay,
    };
    let ident = match track {
        Some(t) if kind == FileKind::Track => t,
        _ => tmf_mood::ident::ident_of_file(&bytes).ok()?,
    };
    Some(FileInfo { kind, map_uid: ident.uid, environment: ident.environment })
}

/// Shrunk to about its drawn size (30 units): the plugin textures have no mip levels.
fn plugin_icon(file: &Path) -> Option<image::RgbaImage> {
    const SIDE: u32 = 64;
    const MAX_BYTES: u64 = 8 << 20;
    if std::fs::metadata(file).ok()?.len() > MAX_BYTES {
        return None;
    }
    let mut r = image::ImageReader::open(file).ok()?.with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    r.limits(limits);
    let p = r.decode().ok()?;
    Some(if p.width().max(p.height()) > SIDE { p.resize(SIDE, SIDE, image::imageops::FilterType::Lanczos3) } else { p }.to_rgba8())
}

/// The user folder plugins see: the player's TrackMania folder, without one (original never started, Linux and Android
/// without its folder) our download folder, laid out alike. With an empty one plugins save below the OpenTMF install,
/// where `play_map_file` refuses the file.
fn user_folder(user_dirs: &[PathBuf], data_dir: Option<&Path>) -> PathBuf {
    let own = || data_dir.map(|d| tmf_tmx::Dirs::at(d).downloads_root());
    user_dirs.iter().find(|d| d.is_dir()).cloned().or_else(own).unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Held {
    Key(PhysicalKey),
    Button(i32),
}

/// Keys and buttons whose press a plugin took. The game gets the release of everything it saw pressed, also when a text
/// field or the plugin menu took over in between; a key held for driving would stay down otherwise.
#[derive(Default)]
struct Eaten(Vec<Held>);

impl Eaten {
    /// Whether the event stays with the plugins; `wanted`: they ask for it.
    fn event(&mut self, held: Held, down: bool, wanted: bool) -> bool {
        let known = self.0.iter().position(|h| *h == held);
        match (down, known) {
            (true, None) if wanted => self.0.push(held),
            (true, Some(i)) if !wanted => {
                self.0.swap_remove(i);
            }
            (true, _) => {}
            (false, Some(i)) => {
                self.0.swap_remove(i);
                return true;
            }
            (false, None) => return false,
        }
        wanted
    }
}

/// What `play_map_file` may read besides the plugin's own data folder: the player's `Tracks` (challenges and
/// replays), our TMX downloads and our own replays.
fn control_roots(packs: Option<&Path>) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = tmf_paths::user_dirs_for(packs).into_iter().map(|u| u.join("Tracks")).collect();
    if let Some(d) = tmf_paths::data_dir() {
        roots.push(tmf_tmx::Dirs::at(&d).downloads_root());
    }
    roots.extend(tmf_paths::own_replays_dir());
    roots
}

impl App {
    /// Carries out what plugins queued this frame.
    pub(crate) fn poll_plugin_controls(&mut self, el: &ActiveEventLoop) {
        if !self.plugins.on {
            return;
        }
        if let Some(gfx) = self.gfx.as_mut() {
            gfx.deliver_plugin_views();
        }
        for c in tmf_plugins::control::take() {
            match c {
                Command::ReturnToMenu { plugin } => {
                    if matches!(self.phase, Phase::Race(_) | Phase::Loading { .. }) {
                        println!("Plugin {plugin}: back to the menu");
                        self.handle_actions(el, vec![tmf_ui::UiAction::LeaveTrack]);
                    }
                }
                Command::SaveReplay { plugin, name } => {
                    let Some(dir) = tmf_paths::own_replays_dir() else { continue };
                    *SAVE_SOURCE.lock().unwrap_or_else(|e| e.into_inner()) = Some(plugin.clone());
                    if self.save_mod_run(&dir, &name) {
                        continue;
                    }
                    match self.write_run_replay(Some((&dir, &name))) {
                        Some(p) => println!("Plugin {plugin}: replay saved: {}", p.display()),
                        None => {
                            SAVE_SOURCE.lock().unwrap_or_else(|e| e.into_inner()).take();
                            tmf_plugins::log(LOG_WARN, &plugin, &format!("save_replay \"{name}\": this run has no replay to save"));
                        }
                    }
                }
                Command::Play { plugin, path, play } => self.plugin_play(el, &plugin, path, play),
                Command::SetMapComments { plugin, comments } => match &mut self.phase {
                    Phase::Editor(ed) if ed.edited_map().is_some() => {
                        println!("Plugin {plugin}: map comments set");
                        ed.set_comments(comments);
                    }
                    _ => tmf_plugins::log(LOG_WARN, &plugin, "set_map_comments: the editor was closed"),
                },
            }
        }
    }

    fn plugin_play(&mut self, el: &ActiveEventLoop, plugin: &str, path: PathBuf, play: Play) {
        println!("Plugin {plugin}: {play:?} {}", path.display());
        if let Play::AddGhost { at_restart } = play {
            let Phase::Race(r) = &mut self.phase else { return };
            match crate::ghost::Ghost::load(&crate::ghost::GhostSource::from(path.clone())) {
                Ok(g) => {
                    self.plugins.added_ghosts.push((path, plugin.to_string()));
                    if at_restart {
                        self.plugins.ghosts_at_restart.push(g);
                    } else {
                        r.extra_ghosts.push(g);
                    }
                }
                Err(e) => tmf_plugins::log(LOG_WARN, plugin, &format!("ghost not loaded: {e}")),
            }
            return;
        }
        if matches!(self.phase, Phase::Race(_)) {
            self.handle_actions(el, vec![tmf_ui::UiAction::LeaveTrack]);
        }
        self.hotseat = None;
        match play {
            Play::Track => self.handle_actions(el, vec![tmf_ui::UiAction::PlayTrack { path }]),
            Play::Watch => self.handle_actions(el, vec![tmf_ui::UiAction::WatchReplay { path }]),
            Play::Against => {
                let req = crate::sim_factory::TrackRequest {
                    path: Some(path.clone()),
                    mode: Some(tmf_scene::Mode::Live),
                    packs: self.packs.clone(),
                    mock: self.args.mock,
                    autopilot: false,
                    record: !self.args.mock && !self.args.automated(),
                    match_run: false,
                };
                self.start_load(req, Some(crate::ghost::GhostSource::from(path)), true);
            }
            Play::AddGhost { .. } => {}
        }
    }
}

// ---------------------------------------------------------------------------------------------- replay inputs --
// get_car_state while watching: steer/gas/brake from the replay's input list (read once when its simulation opens).

struct ReplayInputs {
    path: PathBuf,
    /// (race time ms, FV action, switch state, analog value), sorted by time.
    events: Vec<(i32, u8, u8, i32)>,
}

static REPLAY_INPUTS: Mutex<Option<ReplayInputs>> = Mutex::new(None);

/// The input list of the replay whose simulation just opened (`sim_factory`, loader thread). Kept whether or not
/// the plugin host runs yet: a replay given on the command line opens while the host is still starting.
pub fn remember_replay_inputs(path: &Path, events: impl IntoIterator<Item = (i32, u8, u8, i32)>) {
    let mut events: Vec<_> = events.into_iter().collect();
    events.sort_by_key(|e| e.0);
    *REPLAY_INPUTS.lock().unwrap_or_else(|e| e.into_inner()) = Some(ReplayInputs { path: path.to_path_buf(), events });
}

/// (steer -1..1, gas 0..1, brake 0..1) at race time `t_ms` of the replay at `path`.
fn replay_controls(path: &Path, t_ms: u64) -> Option<(f32, f32, f32)> {
    let g = REPLAY_INPUTS.lock().unwrap_or_else(|e| e.into_inner());
    let ri = g.as_ref().filter(|ri| ri.path == path)?;
    Some(controls_at(&ri.events, t_ms))
}

/// Inputs of the live run played again on the result screen (`Cmd::PlayRun`), in the shape of
/// [`remember_replay_inputs`]: from the run's replay when it was recorded (everything the physics got, also inputs
/// a wrapper fed), else from the sim thread's log of the player's inputs.
static RUN_INPUTS: Mutex<Vec<(i32, u8, u8, i32)>> = Mutex::new(Vec::new());
static RUN_REPLAY_INPUTS: Mutex<Option<Vec<(i32, u8, u8, i32)>>> = Mutex::new(None);

/// The sim thread's input log of the run it is about to play again: (tick the input was fed at, input).
pub fn remember_run_inputs(log: &[(u64, tmf_scene::Input)]) {
    *RUN_INPUTS.lock().unwrap_or_else(|e| e.into_inner()) = run_events(log);
}

/// The replay of the run about to be played again (main thread, before `Cmd::PlayRun`); `None` without recording.
pub fn remember_run_replay(replay: Option<&[u8]>) {
    *RUN_REPLAY_INPUTS.lock().unwrap_or_else(|e| e.into_inner()) = replay.and_then(replay_events);
}

/// The input list of a replay file as FV reads it (action ids FV_ACTION_*, analog values negated back).
#[cfg(feature = "fv")]
fn replay_events(bytes: &[u8]) -> Option<Vec<(i32, u8, u8, i32)>> {
    let file = tmf_replay::ReplayFile::parse(bytes).ok()?;
    let inputs = file.ghost.inputs?;
    let ids: Vec<Option<u8>> = inputs
        .actions
        .iter()
        .map(|a| match a.as_str() {
            "Accelerate" => Some(1),
            "Gas" => Some(2),
            "Brake" => Some(3),
            "Steer" => Some(4),
            "SteerLeft" => Some(5),
            "SteerRight" => Some(6),
            _ => None,
        })
        .collect();
    let base = tmf_replay::file::INPUT_TIME_BASE_MS as i64;
    let mut out: Vec<_> = inputs
        .events
        .iter()
        .filter_map(|e| {
            let action = (*ids.get(usize::from(e.action))?)?;
            let t = i32::try_from(i64::from(e.time_ms) - base).ok()?;
            Some(match action {
                2 | 4 => (t, action, 0, -(((e.value << 8) as i32) >> 8)),
                _ => (t, action, u8::from(e.value == 1), 0),
            })
        })
        .collect();
    out.sort_by_key(|e| e.0);
    Some(out)
}

#[cfg(not(feature = "fv"))]
fn replay_events(_bytes: &[u8]) -> Option<Vec<(i32, u8, u8, i32)>> {
    None
}

fn run_events(log: &[(u64, tmf_scene::Input)]) -> Vec<(i32, u8, u8, i32)> {
    log.iter().filter_map(|&(tick, i)| run_event(tick, i)).collect()
}

/// An input fed at `tick` acts on the step to `tick + 1`, so it is stamped with that tick's end like FV's events.
fn run_event(tick: u64, input: tmf_scene::Input) -> Option<(i32, u8, u8, i32)> {
    use tmf_scene::{Input, InputAction};
    let t = i32::try_from((tick + 1) * 10).ok()?;
    Some(match input {
        Input::Switch { action, pressed } => {
            let a = match action {
                InputAction::Accelerate => 1,
                InputAction::Brake => 3,
                InputAction::SteerLeft => 5,
                InputAction::SteerRight => 6,
                InputAction::Respawn => return None,
            };
            (t, a, u8::from(pressed), 0)
        }
        Input::Steer(v) => (t, 4, 0, (v.clamp(-1.0, 1.0) * 65536.0) as i32),
    })
}

fn run_controls(t_ms: u64) -> (f32, f32, f32) {
    if let Some(ev) = RUN_REPLAY_INPUTS.lock().unwrap_or_else(|e| e.into_inner()).as_deref() {
        return controls_at(ev, t_ms);
    }
    controls_at(&RUN_INPUTS.lock().unwrap_or_else(|e| e.into_inner()), t_ms)
}

/// Folds the events up to `t_ms` (an event stamped T acts on the tick ending at T). Actions as FV_ACTION_* of
/// tmf-physics-sys: 1 accelerate, 2 gas (analog), 3 brake, 4 steer (analog), 5/6 steer left/right.
fn controls_at(events: &[(i32, u8, u8, i32)], t_ms: u64) -> (f32, f32, f32) {
    let (mut accel, mut brake, mut left, mut right) = (false, false, false, false);
    let (mut gas_analog, mut steer_analog): (f32, Option<f32>) = (0.0, None);
    let unit = |v: i32| (v as f32 / 65536.0).clamp(-1.0, 1.0);
    for &(t, action, sw, analog) in events {
        if i64::from(t) > t_ms as i64 + 10 {
            break;
        }
        let on = sw == 1;
        match action {
            1 => accel = on,
            2 => gas_analog = unit(analog),
            3 => brake = on,
            4 => steer_analog = Some(unit(analog)),
            5 => {
                left = on;
                steer_analog = None;
            }
            6 => {
                right = on;
                steer_analog = None;
            }
            _ => {}
        }
    }
    let steer = steer_analog.unwrap_or(f32::from(i8::from(right) - i8::from(left)));
    let gas = if accel { 1.0 } else { gas_analog.max(0.0) };
    let brake = if brake { 1.0 } else { (-gas_analog).max(0.0) };
    (steer, gas, brake)
}

/// Run events (RACE_START, CHECKPOINT, RESPAWN, FINISH, RACE_END) belong to driven runs only: as in Horizon,
/// watching a replay sends none of them, so plugins do not count it as an attempt.
fn is_run_event(kind: u32) -> bool {
    matches!(kind, EVENT_RACE_START | EVENT_CHECKPOINT | EVENT_RESPAWN | EVENT_FINISH | EVENT_RACE_END)
}

fn push_run_event(replay: bool, e: tmf_plugins::Event) {
    if !(replay && is_run_event(e.kind)) {
        tmf_plugins::push_event(e);
    }
}

fn tick_event(t: &PluginTick, player: i32) -> tmf_plugins::Event {
    tmf_plugins::Event {
        kind: match t.kind {
            PluginTickKind::Checkpoint => EVENT_CHECKPOINT,
            PluginTickKind::Respawn => EVENT_RESPAWN,
            PluginTickKind::Finish => EVENT_FINISH,
            PluginTickKind::Restart => EVENT_RACE_START,
        },
        player,
        time_ms: t.race_time_ms,
        checkpoint_index: t.checkpoint_index,
        lap: t.lap,
        respawns: t.respawns,
        speed_kmh: t.speed_kmh,
        ..Default::default()
    }
}

impl App {
    /// One frame of the plugin host: game state and events in, ImGui frame, draw data to the painter. Before the
    /// renderer encodes the frame.
    pub(crate) fn plugin_frame(&mut self, now: Instant) {
        if !self.plugins.on {
            return;
        }
        let dt = self.plugins.last.map_or(1.0 / 60.0, |t| now.duration_since(t).as_secs_f32().clamp(1e-4, 0.25));
        self.plugins.last = Some(now);
        self.plugin_game(now);
        let Some(gfx) = self.gfx.as_mut() else { return };
        let (w, h) = gfx.size();
        let monitor_h = gfx.window.current_monitor().map_or(h as f32, |m| m.size().height as f32);
        let driving = matches!(&self.phase, Phase::Race(r) if r.sim.shared.start_phase(now) == StartPhase::Running && !r.view.curr.snap.race_completed && r.mode == tmf_scene::Mode::Live);
        let mut input = tmf_plugins::FrameInput {
            width: w as f32,
            height: h as f32,
            monitor_height: monitor_h,
            dpi_scale: gfx.window.scale_factor() as f32,
            dt,
            focused: self.focused || self.plugins.script_focus,
            touch: cfg!(target_os = "android"),
            driving,
            cpu_frame_ms: f64::from(self.title_stats.1 as f32),
            ..Default::default()
        };
        if let Phase::Race(r) = &self.phase
            && let Some(sm) = r.split.as_deref()
        {
            for (k, c) in crate::split::cells(sm.players(), sm.setup.layout, (w, h)).iter().take(4).enumerate() {
                input.views[k] = [c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32];
                input.view_count = k as i32 + 1;
            }
        }
        gfx.plugin_view();
        let blur = crate::plugin_view::blur_size((w, h));
        tmf_plugins::gfx::set_menu_blur(blur.0, blur.1);
        let viewer = self.menu.as_ref().map_or(&[][..], |m| m.viewer_rects()).iter().map(|r| (tmf_plugins::abi::OTMF_HUD_REPLAY, *r));
        #[cfg(target_os = "android")]
        let viewer = viewer.chain(crate::android::touch_rects().into_iter().map(|r| (tmf_plugins::abi::OTMF_HUD_TOUCH, r)));
        tmf_plugins::set_hud_rects([w as f32, h as f32], viewer);
        self.plugins.out = tmf_plugins::frame(&input);
        let drawn = self.plugins.out.drawn;
        if drawn || gfx.plugins.is_some() {
            gfx.plugin_painter().prepare(drawn, (w, h));
        }
    }

    /// Game state, map, cars, ghosts and the events of the frame.
    fn plugin_game(&mut self, now: Instant) {
        let state;
        let mut mode = MODE_UNKNOWN;
        let mut view = tmf_plugins::GameView { local_players: 1, ..Default::default() };
        match &mut self.phase {
            Phase::Menu => state = STATE_MAIN_MENU,
            Phase::Loading { .. } => state = STATE_LOADING,
            Phase::Editor(_) | Phase::Workshop(_) => state = STATE_EDITOR,
            Phase::Race(r) => {
                let replay = r.mode == tmf_scene::Mode::Replay || r.watching;
                state = if replay {
                    STATE_REPLAY
                } else if r.finished_at.is_some() {
                    STATE_END_RACE
                } else {
                    STATE_SOLO_RACE
                };
                mode = if self.hotseat.is_some() {
                    MODE_HOT_SEAT
                } else if r.split.is_some() {
                    MODE_SPLIT_SCREEN
                } else if replay {
                    MODE_REPLAY
                } else {
                    MODE_SOLO
                };
            }
        }
        view.state = state;
        view.play_mode = mode;

        let key = match &self.phase {
            Phase::Race(r) => &**r as *const crate::Race as usize,
            _ => 0,
        };
        // Left a race: RACE_END (if the run did not end on its result screen), then MENU_ENTERED in the menus.
        if key != self.plugins.race_key {
            if self.plugins.race_key != 0 {
                if self.plugins.ended_run.is_none() {
                    push_run_event(self.plugins.watched, tmf_plugins::Event { kind: EVENT_RACE_END, ..Default::default() });
                }
                tmf_plugins::set_map(None);
            }
            self.plugins.race_key = key;
            self.plugins.started_run = None;
            self.plugins.ended_run = None;
            self.plugins.pending_finish = None;
            self.plugins.cp_times.clear();
            self.plugins.ghosts_at_restart.clear();
            self.plugins.added_ghosts.clear();
            if let Phase::Race(r) = &self.phase {
                tmf_plugins::set_map(Some(&map_data(r, self.load_env)));
                tmf_plugins::push_event(tmf_plugins::Event { kind: EVENT_MAP_LOADED, ..Default::default() });
            }
        }
        // The editor's map, without events; replaced only when a value changed, so that its strings stay valid.
        let edited = match &self.phase {
            Phase::Editor(ed) => ed.edited_map().map(editor_map_data),
            _ => None,
        };
        if edited != self.plugins.editor_map {
            if edited.is_some() || key == 0 {
                tmf_plugins::set_map(edited.as_ref());
            }
            self.plugins.editor_map = edited;
        }
        let in_menu = matches!(self.phase, Phase::Menu);
        if in_menu && !self.plugins.in_menu {
            tmf_plugins::push_event(tmf_plugins::Event { kind: EVENT_MENU_ENTERED, ..Default::default() });
        }
        self.plugins.in_menu = in_menu;

        if let Phase::Race(r) = &mut self.phase {
            // Always on with the host: get_checkpoint_times needs the times even without a subscriber.
            let listen = true;
            r.sim.shared.plugin_collect.store(listen, std::sync::atomic::Ordering::Relaxed);
            let replay = r.mode == tmf_scene::Mode::Replay || r.watching;
            self.plugins.watched = replay;
            let run = r.view.run_id;
            if r.sim.shared.start_phase(now) == StartPhase::Running && self.plugins.started_run != Some(run) {
                self.plugins.started_run = Some(run);
                self.plugins.ended_run = None;
                push_run_event(replay, tmf_plugins::Event { kind: EVENT_RACE_START, ..Default::default() });
            }
            for t in r.sim.shared.take_plugin_events() {
                match t.kind {
                    // A restart is a new run: RACE_START follows when its countdown ends (above).
                    PluginTickKind::Restart => {
                        self.plugins.pending_finish = None;
                        self.plugins.cp_times.clear();
                        r.extra_ghosts.append(&mut self.plugins.ghosts_at_restart);
                    }
                    PluginTickKind::Finish => {
                        self.plugins.cp_times.push(t.race_time_ms);
                        self.plugins.pending_finish = Some((t, 0, 0));
                    }
                    PluginTickKind::Checkpoint => {
                        self.plugins.cp_times.push(t.race_time_ms);
                        push_run_event(replay, tick_event(&t, 0));
                    }
                    PluginTickKind::Respawn => push_run_event(replay, tick_event(&t, 0)),
                }
            }
            if let Some(sm) = r.split.as_deref() {
                for (k, rd) in sm.riders.iter().enumerate() {
                    rd.sim.shared.plugin_collect.store(listen, std::sync::atomic::Ordering::Relaxed);
                    for t in rd.sim.shared.take_plugin_events() {
                        if t.kind != PluginTickKind::Restart {
                            tmf_plugins::push_event(tick_event(&t, k as i32 + 1));
                        }
                    }
                }
            }
            if let Some((t, player, waited)) = self.plugins.pending_finish.take() {
                match &r.rules.finish {
                    Some(f) => {
                        let mut e = tick_event(&t, player);
                        e.is_pb = f.new_record;
                        push_run_event(replay, e);
                    }
                    None if waited >= FINISH_WAIT => push_run_event(replay, tick_event(&t, player)),
                    None => self.plugins.pending_finish = Some((t, player, waited + 1)),
                }
            }
            if r.finished_at.is_some() && self.plugins.ended_run.is_none() && self.plugins.pending_finish.is_none() {
                self.plugins.ended_run = Some(run);
                push_run_event(replay, tmf_plugins::Event { kind: EVENT_RACE_END, end_screen: 1, ..Default::default() });
            }

            // Cars: player 0, then the split-screen riders.
            let snap = &r.view.curr.snap;
            let c = self.diff.last();
            let steer = c.steer.unwrap_or(f32::from(i8::from(c.right) - i8::from(c.left)));
            let mut car = car_state(snap, &self.interp.car, r.view.race.hud.lap, replay, 0);
            if !replay {
                car.steer = steer;
                car.gas = f32::from(u8::from(c.gas));
                car.brake = f32::from(u8::from(c.brake));
            } else if r.watching {
                (car.steer, car.gas, car.brake) = run_controls(snap.race_time_ms);
            } else if let Some((s, g, b)) = r.track_path.as_deref().and_then(|p| replay_controls(p, snap.race_time_ms)) {
                (car.steer, car.gas, car.brake) = (s, g, b);
            }
            view.cars.push(car);
            view.checkpoint_times.push(self.plugins.cp_times.clone());
            if let Some(sm) = r.split.as_deref() {
                for (k, rd) in sm.riders.iter().enumerate() {
                    view.cars.push(car_state(&rd.view.curr.snap, &rd.interp.car, rd.hud.lap, false, k as i32 + 1));
                    view.checkpoint_times.push(rd.view.race.result.as_ref().map_or_else(Vec::new, |res| res.splits.iter().map(|s| s.race_time_ms as i32).collect()));
                }
                view.local_players = sm.players() as i32;
            }
            view.followed = 0;
            view.run_started = r.begin_sent && self.plugins.started_run == Some(run);
            // With those that join at the next start: a plugin that just added one would take it for gone.
            for g in r.ghost.iter().chain(&r.extra_ghosts).chain(&self.plugins.ghosts_at_restart) {
                let added_by = self.plugins.added_ghosts.iter().find(|(p, _)| *p == g.source && !g.own).map(|(_, id)| id.clone()).unwrap_or_default();
                view.ghosts.push(tmf_plugins::GhostData {
                    flags: if g.own { GHOST_PERSONAL } else { 0 },
                    finish_ms: g.finish_ms().map_or(-1, |v| v as i32),
                    name: g.player.clone(),
                    source: g.source.to_string_lossy().into_owned(),
                    checkpoints: g.checkpoint_ms().iter().map(|v| *v as i32).collect(),
                    added_by,
                });
            }
        }
        tmf_plugins::set_game(view);
    }
}

fn car_state(snap: &tmf_scene::SimSnapshot, shown: &tmf_scene::CarState, lap: u32, replay: bool, player: i32) -> OtmfCarState {
    let v = shown.linear_velocity;
    let speed = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(shown.signed_speed.abs()) * 3.6;
    let mut flags = CAR_VALID;
    if replay {
        flags |= CAR_REPLAY;
    }
    if snap.race_completed || snap.finish_time_ms.is_some() {
        flags |= CAR_FINISHED;
    } else {
        flags |= CAR_RUNNING;
    }
    OtmfCarState {
        size: 0,
        flags,
        player_index: player,
        race_time_ms: snap.race_time_ms.min(i32::MAX as u64) as i32,
        steer: 0.0,
        gas: 0.0,
        brake: 0.0,
        speed_kmh: speed,
        gear: shown.gear,
        rpm: shown.rpm,
        checkpoints_passed: snap.checkpoints_collected as i32,
        respawns: snap.respawn_count as i32,
        lap: lap.saturating_sub(1) as i32,
        stunt_score: snap.stunts_score.map_or(0, |v| v as i32),
    }
}

/// `OtmfMapInfo.mood` from a decoration id; old tracks store `30x30Night` instead of `Night`.
fn mood_name(decoration: &str) -> String {
    tmf_mood::Mood::from_decoration(decoration).map(|m| m.name().to_string()).unwrap_or_default()
}

/// The mood of a track, or of the track inside a replay.
fn mood_of_file(path: &Path) -> String {
    let ident = std::fs::read(path).ok().and_then(|b| tmf_mood::ident::ident_of_file(&b).ok());
    ident.map(|i| mood_name(&i.decoration)).unwrap_or_default()
}

fn map_data(r: &crate::Race, env: &str) -> tmf_plugins::MapData {
    let m = &r.rules.rules.medals;
    let t = |v: Option<u32>| v.map_or(-1, |x| x as i32);
    let stunts = r.rules.rules.mode == tmf_rules::GameMode::Stunts;
    let snap = &r.view.curr.snap;
    tmf_plugins::MapData {
        path: r.track_path.as_deref().map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default(),
        uid: r.rules.uid.clone().unwrap_or_default(),
        name: r.stat_track.clone(),
        name_formatted: r.stat_track.clone(),
        author: r.author.clone(),
        environment: env.to_string(),
        mood: r.track_path.as_deref().map(mood_of_file).unwrap_or_default(),
        map_type: format!("{:?}", r.rules.rules.mode),
        comments: r.track_path.as_deref().map(crate::race_rules::map_comments).unwrap_or_default(),
        author_time: if stunts { -1 } else { t(m.author_time_ms.or(m.author)) },
        gold_time: if stunts { -1 } else { t(m.gold) },
        silver_time: if stunts { -1 } else { t(m.silver) },
        bronze_time: if stunts { -1 } else { t(m.bronze) },
        author_score: if stunts { t(m.author) } else { -1 },
        play_mode: MODE_SOLO,
        is_stunts: stunts,
        laps: snap.laps_total as i32,
        checkpoint_count: snap.checkpoints_total as i32,
    }
}

fn editor_map_data(m: tmf_editor_app::OpenMap) -> tmf_plugins::MapData {
    let stunts = m.map_type == "Stunts";
    let time = |i: usize| if stunts { -1 } else { m.medals[i] };
    tmf_plugins::MapData {
        path: m.path.as_deref().map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default(),
        author_time: time(0),
        gold_time: time(1),
        silver_time: time(2),
        bronze_time: time(3),
        author_score: if stunts { m.author_score } else { -1 },
        play_mode: MODE_UNKNOWN,
        is_stunts: stunts,
        laps: m.laps as i32,
        // Not counted while editing.
        checkpoint_count: -1,
        uid: m.uid,
        name: tmf_ui::colorcode::strip(&m.name),
        name_formatted: m.name,
        author: m.author,
        environment: m.environment,
        mood: mood_name(&m.mood),
        map_type: m.map_type,
        comments: m.comments,
    }
}

// ---------------------------------------------------------------------------------------------- launch contract --
// docs/PLUGIN-API.md 12 and 13.2: install.json for the TM Horizon launcher and the `/singleinst` hand-over.

/// Writes `install.json` when started from a real install without it (the launcher keeps it current). Never for
/// automated runs or build folders. `--managed-by tm-horizon` marks the install and rewrites the file.
pub fn write_install_json(args: &crate::args::Args) {
    if args.automated() {
        return;
    }
    let (Some(dir), Some(data_dir), Some(file)) =
        (tmf_shell::install::install_dir_of_current_exe(), tmf_paths::data_dir(), tmf_paths::install_file())
    else {
        return;
    };
    let managed = args.managed_by.as_deref().is_some_and(|m| m.eq_ignore_ascii_case("tm-horizon"));
    let info = tmf_shell::install::InstallInfo {
        version: env!("CARGO_PKG_VERSION").into(),
        dir,
        data_dir,
        packs: crate::packs::find(args.packs.as_deref()),
        managed_by_horizon: managed,
    };
    if let Err(e) = tmf_shell::install::refresh(&file, &info, !managed) {
        eprintln!("install.json not written: {e}");
    }
}

/// `/singleinst` with a file and a client already running: hand it over. `true` = this start is done.
pub fn hand_over(args: &crate::args::Args) -> bool {
    if args.automated() || !args.shell.single_instance {
        return false;
    }
    let (Some(file), Some(data)) = (args.replay.clone(), tmf_paths::data_dir()) else { return false };
    let file = std::path::absolute(&file).unwrap_or(file);
    let ok = tmf_shell::instance::forward(&data, &tmf_shell::instance::Handoff { file, live: args.live });
    if ok {
        println!("Handed to the running OpenTMF.");
    }
    ok
}

/// The running client's end of `/singleinst`; `None` for automated runs.
pub fn listen(args: &crate::args::Args) -> Option<tmf_shell::instance::Listener> {
    if args.automated() {
        return None;
    }
    let data = tmf_paths::data_dir()?;
    tmf_shell::instance::Listener::start(&data).map_err(|e| eprintln!("single instance: {e}")).ok()
}

impl App {
    /// Opens files handed over by later starts: a track is driven, a replay watched (`live`: driven against).
    pub(crate) fn poll_hand_over(&mut self) {
        let Some(l) = self.instance.as_ref() else { return };
        let handoffs = l.poll();
        for h in handoffs {
            if matches!(self.phase, Phase::Editor(_) | Phase::Workshop(_)) {
                eprintln!("{}: not opened while the editor runs", h.file.display());
                continue;
            }
            let challenge = crate::sim_factory::is_challenge(&h.file);
            let live = challenge || h.live;
            let req = crate::sim_factory::TrackRequest {
                path: Some(h.file.clone()),
                mode: Some(if live { tmf_scene::Mode::Live } else { tmf_scene::Mode::Replay }),
                packs: self.packs.clone(),
                mock: false,
                autopilot: false,
                record: live,
                match_run: false,
            };
            let ghost = (!challenge && h.live).then(|| crate::ghost::GhostSource::from(h.file.clone()));
            self.hotseat = None;
            self.start_load(req, ghost, false);
            if let Some(g) = self.gfx.as_ref() {
                g.window.focus_window();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugins_get_one_of_the_four_moods() {
        for (id, want) in [("Night", "Night"), ("30x30Sunset", "Sunset"), ("20x60", "Day"), ("AlpineDay", "Day"), ("30x30sunrise", "Sunrise"), ("?", "")] {
            assert_eq!(mood_name(id), want, "{id}");
        }
        assert_eq!(mood_of_file(Path::new("no such file")), "");
    }

    #[test]
    #[ignore = "needs testdata/C15-Speed_4869.Replay.Gbx"]
    fn a_replay_has_the_mood_of_its_track() {
        assert_eq!(mood_of_file(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/C15-Speed_4869.Replay.Gbx")), "Sunset");
    }

    #[test]
    fn replay_inputs_are_kept_before_the_plugin_host_starts() {
        // The loader thread can open a command-line replay before `tmf_plugins::start` ran.
        assert!(!tmf_plugins::active());
        let path = Path::new("C:/Replays/a.Replay.Gbx");
        remember_replay_inputs(path, [(0, 1, 1, 0), (100, 4, 0, -65536)]);
        assert_eq!(replay_controls(path, 200), Some((-1.0, 1.0, 0.0)));
        assert_eq!(replay_controls(Path::new("C:/Replays/b.Replay.Gbx"), 200), None);
    }

    #[test]
    fn watching_a_replay_sends_no_run_events() {
        for k in [EVENT_RACE_START, EVENT_CHECKPOINT, EVENT_RESPAWN, EVENT_FINISH, EVENT_RACE_END] {
            assert!(is_run_event(k));
        }
        for k in [EVENT_MAP_LOADED, EVENT_MENU_ENTERED, EVENT_REPLAY_SAVED] {
            assert!(!is_run_event(k));
        }
    }

    #[test]
    fn replay_controls_fold_up_to_the_race_time() {
        // accelerate on at 0, steer analog half right at 100, brake on at 500, steer left key at 900.
        let ev = [(0, 1, 1, 0), (100, 4, 0, 32768), (500, 3, 1, 0), (900, 5, 1, 0)];
        assert_eq!(controls_at(&ev, 50), (0.0, 1.0, 0.0));
        assert_eq!(controls_at(&ev, 200), (0.5, 1.0, 0.0));
        assert_eq!(controls_at(&ev, 600), (0.5, 1.0, 1.0));
        assert_eq!(controls_at(&ev, 1000), (-1.0, 1.0, 1.0));
    }

    #[test]
    fn watching_the_run_again_reports_its_inputs() {
        use tmf_scene::{Input, InputAction};
        let sw = |action, pressed| Input::Switch { action, pressed };
        // Gas from tick 0, steer half left at tick 20, brake held from tick 50 to 70, a respawn at 80.
        let log = [
            (0, sw(InputAction::Accelerate, true)),
            (20, Input::Steer(-0.5)),
            (50, sw(InputAction::Brake, true)),
            (70, sw(InputAction::Brake, false)),
            (80, sw(InputAction::Respawn, true)),
        ];
        let ev = run_events(&log);
        assert_eq!(ev.len(), 4, "respawn is not a control");
        assert_eq!(controls_at(&ev, 0), (0.0, 1.0, 0.0));
        assert_eq!(controls_at(&ev, 200), (-0.5, 1.0, 0.0));
        assert_eq!(controls_at(&ev, 600), (-0.5, 1.0, 1.0));
        assert_eq!(controls_at(&ev, 900), (-0.5, 1.0, 0.0));
        assert_eq!(controls_at(&run_events(&[]), 900), (0.0, 0.0, 0.0));
    }

    /// The run's replay gives the same input list as FV reading that file (what replays use).
    #[cfg(feature = "fv")]
    #[test]
    #[ignore = "needs packs and testdata/C15-Speed_4869.Replay.Gbx"]
    fn run_replay_inputs_match_fv() {
        let replay = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/C15-Speed_4869.Replay.Gbx");
        let packs = tmf_paths::find_packs(None).expect("packs");
        let sim = tmf_physics::ForeverSimulation::open(&packs, &replay, tmf_scene::Mode::Replay).unwrap();
        let mut fv: Vec<_> = sim.inputs().unwrap().iter().filter(|e| (1..=6).contains(&e.action)).map(|e| (e.time_ms, e.action, e.switch_state, e.analog)).collect();
        fv.sort_by_key(|e| e.0);
        let ours = replay_events(&std::fs::read(&replay).unwrap()).unwrap();
        assert!(!ours.is_empty());
        assert_eq!(ours, fv);
    }
}

#[cfg(test)]
mod folder_tests {
    use super::*;

    #[test]
    fn a_release_goes_where_the_press_went() {
        let up = Held::Key(PhysicalKey::Code(KeyCode::ArrowUp));
        let mut e = Eaten::default();
        assert!(!e.event(up, true, false), "driving");
        assert!(!e.event(up, false, true), "released over a text field: the car stops accelerating");
        assert!(e.event(up, true, true), "typed");
        assert!(e.event(up, false, false), "the menu closed before the release");
        assert!(!e.event(up, false, true));
        let left = Held::Button(0);
        assert!(!e.event(left, true, false));
        assert!(!e.event(left, false, true), "a drag in the editor ends though the plugin menu opened");
    }

    /// The TMX Browser saves to `<user folder>\Tracks\Challenges\Downloaded\_Horizon\` and plays the file from there.
    #[test]
    fn without_a_trackmania_folder_downloads_are_playable() {
        let base = std::env::temp_dir().join(format!("tmf-plugin-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (data, documents) = (base.join("data"), base.join("TrackMania"));
        let saved_below = |folder: &Path| {
            let dir = folder.join("Tracks").join("Challenges").join("Downloaded").join("_Horizon");
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("Some Map (1).Challenge.Gbx");
            std::fs::write(&file, b"x").unwrap();
            file.to_string_lossy().into_owned()
        };
        for dirs in [vec![], vec![documents.clone()]] {
            let folder = user_folder(&dirs, Some(&data));
            assert!(folder.starts_with(&data), "{}", folder.display());
            let roots = [tmf_tmx::Dirs::at(&data).downloads_root()];
            assert!(tmf_plugins::control::check_path(&saved_below(&folder), &roots).is_ok());
        }
        assert!(!documents.exists(), "nothing is made in the player's documents");
        std::fs::create_dir_all(&documents).unwrap();
        assert_eq!(user_folder(&[documents.clone()], Some(&data)), documents);
        let _ = std::fs::remove_dir_all(&base);
    }
}
