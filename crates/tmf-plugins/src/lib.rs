//! OpenTMF's native plugin host (ABI v1, `docs/PLUGIN-API.md`, headers in `docs/plugin-api/`).
//!
//! The Rust half owns loading, the host table, game data, events, settings and the log; the C++ half
//! (`cpp/otmf_host`, built by `build.rs`) owns the Dear ImGui context with horizon-ui-core and the guarded calls into
//! plugins. All plugin callbacks run on the main thread. Without any installed package [`start`] returns false and
//! nothing else here does any work (no ImGui context, no input routing), so the client stays as it was;
//! [`start_without_packages`] is for the moment the player opens the menu then, which has the client's [`page`].
//!
//! Android: libraries load from executable copies in the app's private storage (spec 6.10, [`loader::bin_dir`]).

pub mod abi;
mod api;
mod ffi;
pub mod clips;
pub mod control;
pub mod gfx;
pub mod loader;
pub mod mods;
pub mod photo;
pub mod net;
pub mod packages;
pub mod page;
pub mod settings;
pub mod shader;

use abi::*;
use std::ffi::{c_char, c_void, CStr, CString};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::thread::ThreadId;
use std::time::Instant;

pub use ffi::OtmfDrawCmd as DrawCmd;

// ------------------------------------------------------------------------------------------------ configuration --

/// What the client knows about itself, given once to [`start`].
pub struct Config {
    /// `tmf_paths::data_dir()`; plugins live in `<data>/plugins`.
    pub data_dir: PathBuf,
    pub host_version: String,
    pub language: String,
    pub game_folder: String,
    pub user_folder: String,
    pub install_folder: String,
    pub variant: u32,
    /// `OtmfGameInfo.environments` bits (bit 0 Stadium .. bit 6 Snow).
    pub environments: u32,
    /// `--safe-mode`: list packages, load none.
    pub safe_mode: bool,
    /// Start time for the log name, e.g. `20261220-101500`.
    pub started_file: String,
    pub clipboard_get: fn() -> Option<String>,
    pub clipboard_set: fn(&str),
}

// ------------------------------------------------------------------------------------------------ game data ------

/// The running map (strings as the client has them; converted once per map).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MapData {
    pub path: String,
    pub uid: String,
    pub name: String,
    pub name_formatted: String,
    pub author: String,
    pub environment: String,
    pub mood: String,
    pub map_type: String,
    pub comments: String,
    pub author_time: i32,
    pub gold_time: i32,
    pub silver_time: i32,
    pub bronze_time: i32,
    pub author_score: i32,
    pub play_mode: u32,
    pub is_stunts: bool,
    pub laps: i32,
    pub checkpoint_count: i32,
}

#[derive(Clone, Debug, Default)]
pub struct GhostData {
    pub flags: u32,
    pub finish_ms: i32,
    pub name: String,
    pub source: String,
    pub checkpoints: Vec<i32>,
    /// Id of the plugin that added it with `OTMF_PLAY_ADD_GHOST` ("" otherwise).
    pub added_by: String,
}

/// Per-frame snapshot from the client (main thread).
#[derive(Clone, Debug, Default)]
pub struct GameView {
    pub state: u32,
    pub play_mode: u32,
    pub local_players: i32,
    /// Index into `cars` of the followed car.
    pub followed: i32,
    /// One per local player (index = seat); `size` is set by the host.
    pub cars: Vec<OtmfCarState>,
    pub checkpoint_times: Vec<Vec<i32>>,
    pub ghosts: Vec<GhostData>,
    /// The current run has begun (ghosts added now count from the next start).
    pub run_started: bool,
}

/// An event as the client reports it; the host adds map, state and play mode.
#[derive(Clone, Debug, Default)]
pub struct Event {
    pub kind: u32,
    pub player: i32,
    pub time_ms: i32,
    pub checkpoint_index: i32,
    pub lap: i32,
    pub respawns: i32,
    pub speed_kmh: f32,
    pub is_pb: bool,
    pub end_screen: u32,
    pub path: String,
    pub source: String,
}

struct MapC {
    info: OtmfMapInfo,
    _strings: Vec<CString>,
}
// SAFETY: the raw pointers point into `_strings`, owned by the same value.
unsafe impl Send for MapC {}

impl MapC {
    fn new(m: &MapData) -> Box<MapC> {
        let mut strings = Vec::new();
        let mut c = |s: &str| {
            let cs = cstring(s);
            let p = cs.as_ptr();
            strings.push(cs);
            p
        };
        let info = OtmfMapInfo {
            size: std::mem::size_of::<OtmfMapInfo>() as u32,
            path: c(&m.path),
            uid: c(&m.uid),
            name: c(&m.name),
            author: c(&m.author),
            environment: c(&m.environment),
            author_time: m.author_time,
            gold_time: m.gold_time,
            silver_time: m.silver_time,
            bronze_time: m.bronze_time,
            play_mode: m.play_mode,
            author_score: m.author_score,
            is_stunts: u32::from(m.is_stunts),
            name_formatted: c(&m.name_formatted),
            mood: c(&m.mood),
            map_type: c(&m.map_type),
            laps: m.laps,
            checkpoint_count: m.checkpoint_count,
            comments: c(&m.comments),
        };
        Box::new(MapC { info, _strings: strings })
    }
}

#[derive(Default)]
struct Game {
    view: GameView,
    map: Option<Box<MapC>>,
    state_sent: u32,
}

// ------------------------------------------------------------------------------------------------ plugins --------

const PERM_UI: u32 = 0x01;
const PERM_READ_GAME: u32 = 0x02;
const PERM_GAME_CONTROL: u32 = 0x04;
const PERM_NETWORK: u32 = 0x08;
const PERM_SHADER: u32 = 0x10;

fn perm_bits(names: &[String]) -> u32 {
    names.iter().fold(0, |m, n| {
        m | match n.as_str() {
            "ui" => PERM_UI,
            "read-game" => PERM_READ_GAME,
            "game-control" => PERM_GAME_CONTROL,
            "network" => PERM_NETWORK,
            "shader" => PERM_SHADER,
            _ => 0,
        }
    })
}

/// Rights a plugin gets: listed in `plugin.json` and backed by its `caps` (spec 6.7).
fn granted(perms: u32, caps: u32) -> u32 {
    let mut g = 0;
    if perms & PERM_UI != 0 && caps & (CAP_MENU | CAP_OVERLAY) != 0 {
        g |= PERM_UI;
    }
    if perms & PERM_READ_GAME != 0 && caps & CAP_GAME_EVENTS != 0 {
        g |= PERM_READ_GAME;
    }
    if perms & PERM_GAME_CONTROL != 0 && caps & CAP_GAME_CONTROL != 0 {
        g |= PERM_GAME_CONTROL;
    }
    if perms & PERM_NETWORK != 0 && caps & CAP_NETWORK != 0 {
        g |= PERM_NETWORK;
    }
    if perms & PERM_SHADER != 0 && caps & CAP_SHADER != 0 {
        g |= PERM_SHADER;
    }
    g
}

#[derive(Clone, Debug, PartialEq)]
enum Status {
    /// Installed, switched off in the profile.
    Off,
    On,
    /// Loaded with LIVE_TOGGLE and switched off at runtime.
    Paused,
    NeedsRestart(String),
    Failed(String),
}

pub(crate) struct Plugin {
    tag: u64,
    m: loader::Manifest,
    id_c: CString,
    perms: u32,
    granted: AtomicU32,
    info_flags: AtomicU32,
    status: Mutex<Status>,
    /// Set from any thread by `disable_self`; applied on the main thread.
    disable_request: Mutex<Option<String>>,
    running: AtomicBool,
    callbacks: Mutex<OtmfPluginCallbacks>,
    api: AtomicPtr<OtmfHostApi>,
    lib: Mutex<Option<libloading::Library>>,
    settings: Mutex<settings::SettingsFile>,
    data_folder: OnceLock<CString>,
    owner: AtomicPtr<c_void>,
    events: AtomicU64,
    all_players: AtomicBool,
    /// `capture_keyboard`; counts only while the plugin runs ([`keyboard_captured`]).
    capture_keys: AtomicBool,
    textures: Mutex<Vec<u64>>,
    scratch: Mutex<Vec<CString>>,
}

impl Plugin {
    fn handle(&'static self) -> Handle {
        self as *const Plugin as Handle
    }
    fn status(&self) -> Status {
        lock(&self.status).clone()
    }
    fn set_status(&self, s: Status) {
        self.running.store(s == Status::On, Ordering::Release);
        if s != Status::On {
            self.capture_keys.store(false, Ordering::Release);
        }
        *lock(&self.status) = s;
        host().rows_dirty.store(true, Ordering::Release);
    }
    fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }
    /// Its library or its shaders were in use at some time of this run; both stay until the end.
    fn was_loaded(&self) -> bool {
        lock(&self.lib).is_some() || self.granted.load(Ordering::Relaxed) != 0
    }
    fn has(&self, perm: u32) -> bool {
        self.granted.load(Ordering::Relaxed) & perm != 0
    }
    fn cb(&self) -> OtmfPluginCallbacks {
        *lock(&self.callbacks)
    }
    fn owner(&self) -> *mut c_void {
        self.owner.load(Ordering::Acquire)
    }
    /// Keeps a string alive until the next call that returns one (the contract: until the current call returns).
    fn keep(&self, s: &str) -> *const c_char {
        let c = cstring(s);
        let p = c.as_ptr();
        let mut k = lock(&self.scratch);
        if k.len() > 16 {
            k.drain(..8);
        }
        k.push(c);
        p
    }
}

struct Hotkey {
    plugin: &'static Plugin,
    handle: i32,
    action: String,
    text: String,
    combo: Option<Combo>,
    cb: unsafe extern "C" fn(*mut c_void),
    user: usize,
}

#[derive(Clone, Debug, PartialEq)]
struct Combo {
    ctrl: bool,
    shift: bool,
    alt: bool,
    key: String,
}

fn parse_combo(text: &str) -> Option<Combo> {
    let mut c = Combo { ctrl: false, shift: false, alt: false, key: String::new() };
    for part in text.split('+').map(str::trim).filter(|p| !p.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => c.ctrl = true,
            "shift" => c.shift = true,
            "alt" => c.alt = true,
            _ => c.key = part.to_string(),
        }
    }
    (!c.key.is_empty()).then_some(c)
}

pub enum TextureOp {
    Upload { id: u64, width: u32, height: u32, rgba: Vec<u8> },
    Release(u64),
}

struct Task {
    plugin: &'static Plugin,
    cb: unsafe extern "C" fn(*mut c_void),
    user: usize,
}

struct Host {
    cfg: Config,
    plugins_dir: PathBuf,
    main: ThreadId,
    started: Instant,
    ui: AtomicBool,
    log_file: Mutex<Option<std::fs::File>>,
    log_path: String,
    host_settings: Mutex<settings::SettingsFile>,
    profile: Mutex<loader::Profile>,
    plugins: Mutex<Vec<&'static Plugin>>,
    broken: Vec<(String, String)>,
    game: Mutex<Game>,
    events: Mutex<Vec<Event>>,
    tasks: Mutex<Vec<Task>>,
    toggles: Mutex<Vec<(u64, bool)>>,
    hotkeys: Mutex<Vec<Hotkey>>,
    next_hotkey: AtomicU32,
    /// Keys whose press the game did not get because of `capture_keyboard`; their release stays with ImGui too.
    captured_keys: Mutex<Vec<String>>,
    hud_rects: Mutex<Vec<OtmfHudRect>>,
    textures: Mutex<Vec<TextureOp>>,
    next_texture: AtomicU64,
    rows_dirty: AtomicBool,
    rows_keep: Mutex<Vec<CString>>,
    game_info: OnceLock<GameInfoC>,
    menu_key: String,
    frame_index: AtomicU64,
    flags: AtomicU32,
    /// No package was loaded at the start ([`packages::All`]).
    safe: AtomicBool,
    from_hub: Mutex<std::collections::HashSet<String>>,
    /// Versions for the next start by package id, and when the packages were last looked at ([`packages::look`]).
    waiting: Mutex<std::collections::BTreeMap<String, String>>,
    looked: Mutex<(Option<Instant>, Option<std::time::SystemTime>)>,
    /// Ids of packages that came while the game runs ([`packages::take_new`]).
    new: Mutex<Vec<String>>,
    _in_use: Option<std::fs::File>,
    /// [`packages::take_ask`].
    ask: Mutex<Option<String>>,
    /// [`packages::set_all`] since the last frame.
    all_wanted: Mutex<Option<bool>>,
}

struct GameInfoC {
    info: OtmfGameInfo,
    _strings: Vec<CString>,
}
// SAFETY: the pointers point into `_strings`; never changed after creation.
unsafe impl Send for GameInfoC {}
unsafe impl Sync for GameInfoC {}

static HOST: OnceLock<Host> = OnceLock::new();

impl Host {
    fn ui(&self) -> bool {
        self.ui.load(Ordering::Acquire)
    }
}

fn host() -> &'static Host {
    HOST.get().expect("plugin host not started")
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn cstring(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

/// # Safety
/// `p` is NULL or a NUL-terminated string.
unsafe fn str_of<'a>(p: *const c_char) -> &'a str {
    if p.is_null() {
        return "";
    }
    unsafe { CStr::from_ptr(p) }.to_str().unwrap_or("")
}

fn on_main() -> bool {
    HOST.get().is_some_and(|h| h.main == std::thread::current().id())
}

/// The plugin behind a handle, if it is one of ours.
fn plugin_of(h: Handle) -> Option<&'static Plugin> {
    let host = HOST.get()?;
    lock(&host.plugins).iter().copied().find(|p| std::ptr::eq(*p as *const Plugin as Handle, h))
}

fn plugin_by_tag(tag: u64) -> Option<&'static Plugin> {
    lock(&host().plugins).iter().copied().find(|p| p.tag == tag)
}

fn running_plugins() -> Vec<&'static Plugin> {
    HOST.get().map(|h| lock(&h.plugins).iter().copied().filter(|p| p.is_running()).collect()).unwrap_or_default()
}

/// A running plugin holds the keyboard (`capture_keyboard`, spec 5.2).
fn keyboard_captured() -> bool {
    HOST.get().is_some_and(|h| h.ui() && lock(&h.plugins).iter().any(|p| p.is_running() && p.capture_keys.load(Ordering::Acquire)))
}

// ------------------------------------------------------------------------------------------------ log ------------

fn level_name(l: i32) -> &'static str {
    match l {
        LOG_DEBUG => "debug",
        LOG_WARN => "warn",
        LOG_ERROR => "error",
        _ => "info",
    }
}

/// A line in the plugin log on behalf of `owner` (host side, e.g. a control command that could not be carried out).
pub fn log(level: i32, owner: &str, text: &str) {
    log_line(level, owner, text);
}

pub(crate) fn log_line(level: i32, owner: &str, text: &str) {
    let Some(h) = HOST.get() else { return };
    let text: String = text.chars().map(|c| if c == '\n' || c == '\r' { ' ' } else { c }).take(2000).collect();
    let t = h.started.elapsed().as_secs_f64();
    let line = format!("[{t:9.3}] {:5} [{owner}] {text}", level_name(level));
    if let Some(f) = lock(&h.log_file).as_mut() {
        let _ = writeln!(f, "{line}");
    }
    if h.ui() && on_main() {
        let c = cstring(&format!("[{owner}] {text}"));
        // SAFETY: plain C call with a valid string.
        unsafe { ffi::otmf_ui_log_line(level, c.as_ptr()) };
    }
    if level >= LOG_WARN {
        eprintln!("plugin {line}");
    }
}

// ------------------------------------------------------------------------------------------------ start ----------

/// Scans `<data>/plugins`, creates the ImGui context and loads the enabled plugins. Returns false (and does nothing)
/// when no package is installed or the platform has no host yet; then every other call here is a cheap no-op.
pub fn start(cfg: Config) -> bool {
    start_if(cfg, |packages| packages > 0)
}

/// [`start`] also with nothing installed.
pub fn start_without_packages(cfg: Config) -> bool {
    start_if(cfg, |_| true)
}

fn start_if(cfg: Config, wanted: fn(usize) -> bool) -> bool {
    if HOST.get().is_some() {
        return active();
    }
    let plugins_dir = cfg.data_dir.join("plugins");
    let swapped = tmf_update::packages::install_waiting(&plugins_dir);
    let in_use = tmf_update::packages::hold(&plugins_dir);
    let stamp = packages::stamp(&plugins_dir);
    let found = loader::scan(&plugins_dir);
    if !wanted(found.len()) {
        return false;
    }
    let _ = std::fs::create_dir_all(plugins_dir.join("settings"));
    let logs = cfg.data_dir.join("logs");
    let _ = std::fs::create_dir_all(&logs);
    let log_path = logs.join(format!("plugins-{}.log", cfg.started_file));
    let log_file = std::fs::OpenOptions::new().create(true).append(true).open(&log_path).ok();
    let profile = loader::Profile::load(&plugins_dir.join("profile.json"));
    let menu_key = profile.menu_key().unwrap_or_else(|| "Insert".into());
    let safe_mode = cfg.safe_mode || profile.safe_mode();

    let mut manifests = Vec::new();
    let mut broken = Vec::new();
    for r in found {
        match r {
            Ok(m) => manifests.push(m),
            Err(e) => broken.push(e),
        }
    }
    let host_settings = settings::SettingsFile::open(&plugins_dir.join("settings").join("host.json"));
    let h = Host {
        cfg,
        plugins_dir: plugins_dir.clone(),
        main: std::thread::current().id(),
        started: Instant::now(),
        ui: AtomicBool::new(false),
        log_file: Mutex::new(log_file),
        log_path: log_path.to_string_lossy().replace('\\', "/"),
        host_settings: Mutex::new(host_settings),
        profile: Mutex::new(profile),
        plugins: Mutex::new(Vec::new()),
        broken,
        game: Mutex::new(Game::default()),
        events: Mutex::new(Vec::new()),
        tasks: Mutex::new(Vec::new()),
        toggles: Mutex::new(Vec::new()),
        hotkeys: Mutex::new(Vec::new()),
        next_hotkey: AtomicU32::new(1),
        captured_keys: Mutex::new(Vec::new()),
        hud_rects: Mutex::default(),
        textures: Mutex::new(Vec::new()),
        next_texture: AtomicU64::new(0x100),
        rows_dirty: AtomicBool::new(true),
        rows_keep: Mutex::new(Vec::new()),
        game_info: OnceLock::new(),
        menu_key,
        frame_index: AtomicU64::new(0),
        flags: AtomicU32::new(0),
        safe: AtomicBool::new(safe_mode),
        from_hub: Mutex::new(packages::from_hub(&plugins_dir)),
        waiting: Mutex::new(tmf_update::packages::waiting(&plugins_dir)),
        looked: Mutex::new((None, stamp)),
        new: Mutex::default(),
        _in_use: in_use,
        ask: Mutex::default(),
        all_wanted: Mutex::new(None),
    };
    let _ = HOST.set(h);
    let h = host();
    // SAFETY: the hooks are plain functions that live for the whole process; the C++ half calls back into the host.
    let ui_ok = unsafe { ffi::otmf_ui_init(&api::HOOKS) } == 1;
    h.ui.store(ui_ok, Ordering::Release);
    log_line(LOG_INFO, "host", &format!("OpenTMF {} plugin host, ABI {OTMF_ABI}.{OTMF_ABI_MINOR}, {}", h.cfg.host_version, loader::platform_key()));
    if !ui_ok {
        log_line(LOG_ERROR, "host", "ImGui context not created: plugins run without UI");
    }
    set_info();
    for (name, why) in &h.broken {
        log_line(LOG_ERROR, "host", &format!("package \"{name}\" skipped: {why}"));
    }
    for (id, done) in swapped {
        match done {
            Ok(()) => log_line(LOG_INFO, &id, "the waiting update is installed"),
            Err(e) => log_line(LOG_WARN, &id, &format!("the update keeps waiting: {e}")),
        }
    }

    // A crash marker from the last run: that plugin stays off for this start (spec 6.6).
    let marker = plugins_dir.join(".crash");
    let crashed = std::fs::read_to_string(&marker).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let _ = std::fs::remove_file(&marker);
    let mc = cstring(&marker.to_string_lossy());
    // SAFETY: opens the descriptor the signal handler writes to.
    unsafe { ffi::otmf_crash_marker_open(mc.as_ptr()) };

    for m in manifests {
        let p = add(m);
        let wanted = packages::wanted(h, p);
        if crashed.as_deref() == Some(p.m.id.as_str()) {
            p.set_status(Status::Failed("crashed during the last start; off for this start".into()));
            log_line(LOG_ERROR, &p.m.id, "crashed during the last start: not loaded this time");
        } else if safe_mode {
            p.set_status(Status::Off);
        } else if wanted {
            load(p);
        }
    }
    sync_rows();
    true
}

/// Lists a package, switched off. Main thread.
fn add(m: loader::Manifest) -> &'static Plugin {
    static TAG: AtomicU64 = AtomicU64::new(1);
    let h = host();
    let p: &'static Plugin = Box::leak(Box::new(Plugin {
        tag: TAG.fetch_add(1, Ordering::Relaxed),
        perms: perm_bits(&m.permissions),
        id_c: cstring(&m.id),
        settings: Mutex::new(settings::SettingsFile::open(&h.plugins_dir.join("settings").join(format!("{}.json", m.id)))),
        m,
        granted: AtomicU32::new(0),
        info_flags: AtomicU32::new(0),
        status: Mutex::new(Status::Off),
        disable_request: Mutex::new(None),
        running: AtomicBool::new(false),
        callbacks: Mutex::new(OtmfPluginCallbacks::default()),
        api: AtomicPtr::new(std::ptr::null_mut()),
        lib: Mutex::new(None),
        data_folder: OnceLock::new(),
        owner: AtomicPtr::new(std::ptr::null_mut()),
        events: AtomicU64::new(0),
        all_players: AtomicBool::new(false),
        capture_keys: AtomicBool::new(false),
        textures: Mutex::new(Vec::new()),
        scratch: Mutex::new(Vec::new()),
    }));
    lock(&h.plugins).push(p);
    let name = cstring(&p.m.name);
    // SAFETY: the C++ half copies the strings.
    let owner = unsafe { ffi::otmf_owner_new(p.id_c.as_ptr(), name.as_ptr(), p.tag) };
    p.owner.store(owner, Ordering::Release);
    let [min_w, min_h, pref_w, pref_h] = p.m.ui_size;
    // SAFETY: as above.
    unsafe { ffi::otmf_owner_set_ui(owner, min_w, min_h, pref_w, pref_h) };
    h.rows_dirty.store(true, Ordering::Release);
    p
}

/// What the menu says about the host.
fn set_info() {
    let h = host();
    let (info, key, lp) = (cstring(&h.cfg.host_version), cstring(&h.menu_key), cstring(&h.log_path));
    // SAFETY: the C++ half copies the strings.
    unsafe { ffi::otmf_ui_set_info(info.as_ptr(), key.as_ptr(), lp.as_ptr(), i32::from(h.safe.load(Ordering::Relaxed))) };
}

pub fn active() -> bool {
    HOST.get().is_some()
}

/// Loads, checks and initialises one plugin (spec 6.1). Main thread.
fn load(p: &'static Plugin) {
    let fail = |why: String| {
        log_line(LOG_ERROR, &p.m.id, &why);
        p.set_status(Status::Failed(why));
    };
    if let Some(why) = loader::host_too_old(p.m.min_host.as_deref(), &host().cfg.host_version) {
        return fail(why);
    }
    if p.m.kind == "shader" {
        return shader::load_pack(p);
    }
    if p.m.kind != "native" {
        p.set_status(Status::Failed(format!("kind \"{}\" is not supported yet", p.m.kind)));
        return;
    }
    if !p.m.games_ok {
        return fail("plugin.json games does not list \"opentmf\"".into());
    }
    if p.m.abi != OTMF_ABI {
        return fail(format!("built for ABI {}, this OpenTMF has ABI {OTMF_ABI}", p.m.abi));
    }
    let Some(bin) = &p.m.binary else {
        return fail(format!("no library for {}", loader::platform_key()));
    };
    let path = match loader::bin_dir() {
        Some(root) => match loader::executable_copy(&p.m.dir, &p.m.id, bin, &root) {
            Ok(copy) => copy,
            Err(e) => return fail(format!("{bin} not copied for loading: {e}")),
        },
        None => p.m.dir.join(bin),
    };
    let path = std::path::absolute(&path).unwrap_or(path);
    let lib = match loader::open_library(&path) {
        Ok(l) => l,
        Err(e) => return fail(format!("{bin} not loaded: {e}")),
    };
    // SAFETY: symbol types as in opentmf_plugin.h.
    let (info_fn, init_fn) = unsafe {
        let i = lib.get::<OtmfPluginInfoFn>(b"otmf_plugin_info\0").map(|s| *s);
        let n = lib.get::<OtmfPluginInitFn>(b"otmf_plugin_init\0").map(|s| *s);
        (i, n)
    };
    *lock(&p.lib) = Some(lib);
    let (Ok(info_fn), Ok(init_fn)) = (info_fn, init_fn) else {
        return fail("otmf_plugin_info/otmf_plugin_init not exported".into());
    };
    let mut info: *const OtmfPluginInfo = std::ptr::null();
    // SAFETY: guarded call into the plugin.
    if unsafe { ffi::otmf_call_info(p.id_c.as_ptr(), info_fn, &mut info) } == 0 || info.is_null() {
        return fail("otmf_plugin_info failed".into());
    }
    // SAFETY: the plugin's static info; fields read only inside its `size`.
    let info = unsafe { &*info };
    let sz = info.size;
    let field = |off: usize, n: usize| has(sz, off, n);
    use std::mem::{offset_of, size_of};
    if !field(offset_of!(OtmfPluginInfo, version), size_of::<*const c_char>()) || info.abi != OTMF_ABI {
        return fail(format!("ABI {} reported by the library, host has {OTMF_ABI}", if sz >= 8 { info.abi } else { 0 }));
    }
    // SAFETY: strings of the plugin's static info.
    let (id, version) = unsafe { (str_of(info.id), str_of(info.version)) };
    if id != p.m.id || version != p.m.version {
        return fail(format!("library says {id} {version}, plugin.json says {} {}", p.m.id, p.m.version));
    }
    let caps = if field(offset_of!(OtmfPluginInfo, caps), 4) { info.caps } else { 0 };
    let flags = if field(offset_of!(OtmfPluginInfo, flags), 4) { info.flags } else { 0 };
    p.granted.store(granted(p.perms, caps), Ordering::Relaxed);
    p.info_flags.store(flags, Ordering::Relaxed);
    let missing = caps & (CAP_MENU | CAP_OVERLAY | CAP_GAME_EVENTS) != 0 && granted(p.perms, caps) == 0;
    if missing {
        log_line(LOG_WARN, &p.m.id, "caps without matching permissions in plugin.json: those calls return PERMISSION");
    }

    let table = Box::leak(Box::new(api::table(p)));
    p.api.store(table, Ordering::Release);
    // Guard bytes behind the table catch a plugin that writes past the host's sizeof (size rule 2).
    #[repr(C)]
    struct Guarded {
        cbs: OtmfPluginCallbacks,
        guard: [u8; 64],
    }
    let mut g = Guarded {
        cbs: OtmfPluginCallbacks { size: std::mem::size_of::<OtmfPluginCallbacks>() as u32, ..Default::default() },
        guard: [0xA5; 64],
    };
    let marker = host().plugins_dir.join(".crash");
    set_marker(&marker, &p.m.id);
    let mut result = -1;
    p.running.store(true, Ordering::Release); // the plugin may call into the host during init
    // SAFETY: guarded call; the table lives for the process.
    let ok = unsafe { ffi::otmf_call_init(p.id_c.as_ptr(), init_fn, table, &mut g.cbs, &mut result) };
    p.running.store(false, Ordering::Release);
    clear_marker(&marker);
    if ok == 0 {
        return crashed(p, "init");
    }
    if result != 0 {
        return fail(format!("otmf_plugin_init returned {result}"));
    }
    if g.guard.iter().any(|b| *b != 0xA5) {
        return fail("wrote past the callback table (size rule): not used".into());
    }
    let cbs = g.cbs;
    // Size rule: only entries inside the size the plugin left count.
    let n = (cbs.size as usize).min(std::mem::size_of::<OtmfPluginCallbacks>());
    let mut clean = OtmfPluginCallbacks::default();
    // SAFETY: both are plain repr(C) structs; only the first `n` bytes are taken.
    unsafe { std::ptr::copy_nonoverlapping(&cbs as *const _ as *const u8, &mut clean as *mut _ as *mut u8, n) };
    clean.size = n as u32;
    *lock(&p.callbacks) = clean;
    if let Some(why) = lock(&p.disable_request).take() {
        return fail(format!("disabled itself during init: {why}"));
    }
    p.set_status(Status::On);
    // SAFETY: owner created in start.
    unsafe { ffi::otmf_owner_state(p.owner(), 1, 1) };
    log_line(LOG_INFO, &p.m.id, &format!("loaded {} {}", p.m.name, p.m.version));
    shader::attach_hybrid(p);
    // Right after init: GAME_STATE and, when a map runs, MAP_LOADED (spec 6.1).
    let (state, has_map) = {
        let g = lock(&host().game);
        (g.view.state, g.map.is_some())
    };
    deliver_to(p, &Event { kind: EVENT_GAME_STATE, ..Default::default() }, state);
    if has_map {
        deliver_to(p, &Event { kind: EVENT_MAP_LOADED, ..Default::default() }, state);
    }
}

/// Marks an init/shutdown call (spec 6.6). Unix leaves it to the signal handler, which writes the same id; a second
/// copy in the file would not match on the next start.
fn set_marker(marker: &Path, id: &str) {
    if cfg!(windows) {
        let _ = std::fs::write(marker, id);
    }
}

/// Ends an init/shutdown marker. Unix truncates instead of unlinking: the signal handler's descriptor (opened at
/// start with O_APPEND) must keep pointing at the file the next start reads.
fn clear_marker(marker: &Path) {
    if cfg!(windows) {
        let _ = std::fs::remove_file(marker);
    } else if let Ok(f) = std::fs::OpenOptions::new().write(true).open(marker) {
        let _ = f.set_len(0);
    }
}

/// A guarded call reported a crash: the plugin stays off until the next start (spec 6.6).
fn crashed(p: &'static Plugin, place: &str) {
    let why = format!("stopped after an error in {place}");
    log_line(LOG_ERROR, &p.m.id, &why);
    p.set_status(Status::Failed(why));
    net::cancel_plugin(p.tag);
    clips::cancel_plugin(p.tag);
    if host().ui() {
        // SAFETY: owner created in start.
        unsafe { ffi::otmf_owner_state(p.owner(), 0, 0) };
    }
    let title = cstring(&format!("{} stopped after an error", p.m.name));
    let text = cstring("Switched off until the next start. Details in the plugin log.");
    let t = OtmfToast {
        size: std::mem::size_of::<OtmfToast>() as u32,
        kind: TOAST_ERROR,
        title: title.as_ptr(),
        text: text.as_ptr(),
        icon: 0,
        duration_ms: 0,
        flags: TOAST_IMPORTANT,
    };
    // SAFETY: copied by the toast queue.
    unsafe { ffi::otmf_toast(c"OpenTMF".as_ptr(), &t, 0) };
}

fn apply_disable_requests() {
    let list = lock(&host().plugins).clone();
    for p in list {
        if let Some(why) = lock(&p.disable_request).take() {
            // disable_self has already cleared `running`, so the status decides.
            if matches!(p.status(), Status::On | Status::Paused) {
                log_line(LOG_WARN, &p.m.id, &format!("disabled itself: {why}"));
                p.set_status(Status::Failed(why));
                net::cancel_plugin(p.tag);
                clips::cancel_plugin(p.tag);
                // SAFETY: owner created in start.
                unsafe { ffi::otmf_owner_state(p.owner(), 0, 0) };
            }
        }
    }
}

fn change_profile(change: impl FnOnce(&mut loader::Profile)) {
    let h = host();
    let path = h.plugins_dir.join("profile.json");
    let mut profile = lock(&h.profile);
    profile.refresh(&path);
    change(&mut profile);
    if let Err(e) = profile.save(&path, &format!("OpenTMF {}", h.cfg.host_version)) {
        log_line(LOG_WARN, "host", &format!("profile.json not written: {e}"));
    }
}

fn apply_toggles() {
    packages::apply_all();
    let toggles: Vec<(u64, bool)> = std::mem::take(&mut *lock(&host().toggles));
    for (tag, on) in toggles {
        let Some(p) = plugin_by_tag(tag) else { continue };
        {
            change_profile(|prof| prof.set_enabled(&p.m.id, &p.m.version, on));
        }
        if host().safe.load(Ordering::Relaxed) && p.status() == Status::Off {
            host().rows_dirty.store(true, Ordering::Release);
            continue;
        }
        let live = p.info_flags.load(Ordering::Relaxed) & FLAG_LIVE_TOGGLE != 0;
        let loaded = p.api.load(Ordering::Acquire) != std::ptr::null_mut();
        match (p.status(), on) {
            (Status::Off, true) => load(p),
            (Status::On, false) if live => {
                if let Some(f) = p.cb().set_enabled.filter(|_| has_cb(p, 2)) {
                    // SAFETY: guarded call.
                    if unsafe { ffi::otmf_call_i32(p.id_c.as_ptr(), f, 0) } == 0 {
                        crashed(p, "set_enabled");
                        continue;
                    }
                }
                p.set_status(Status::Paused);
                net::cancel_plugin(p.tag);
                clips::cancel_plugin(p.tag);
                // SAFETY: owner created in start.
                unsafe { ffi::otmf_owner_state(p.owner(), 1, 0) };
            }
            (Status::Paused, true) => {
                p.set_status(Status::On);
                // SAFETY: owner created in start.
                unsafe { ffi::otmf_owner_state(p.owner(), 1, 1) };
                if let Some(f) = p.cb().set_enabled.filter(|_| has_cb(p, 2)) {
                    // SAFETY: guarded call.
                    if unsafe { ffi::otmf_call_i32(p.id_c.as_ptr(), f, 1) } == 0 {
                        crashed(p, "set_enabled");
                    }
                }
            }
            (Status::On, false) => {
                p.set_status(Status::NeedsRestart("switched off: takes effect at the next start".into()));
                net::cancel_plugin(p.tag);
                clips::cancel_plugin(p.tag);
            }
            (Status::NeedsRestart(_), true) if loaded => p.set_status(Status::On),
            (Status::NeedsRestart(_), false) => {}
            (Status::Failed(_), _) | (Status::NeedsRestart(_), true) => {
                p.set_status(Status::NeedsRestart(if on { "switched on: takes effect at the next start" } else { "switched off" }.into()))
            }
            _ => {}
        }
    }
}

/// Whether callback number `i` (0 = shutdown .. 5 = on_frame) lies inside the size the plugin left.
fn has_cb(p: &Plugin, i: usize) -> bool {
    let size = lock(&p.callbacks).size as usize;
    size >= 8 + (i + 1) * std::mem::size_of::<usize>()
}

fn sync_rows() {
    let h = host();
    if !h.rows_dirty.swap(false, Ordering::AcqRel) {
        return;
    }
    let mut keep = Vec::new();
    let mut c = |s: &str| {
        let cs = cstring(s);
        let p = cs.as_ptr();
        keep.push(cs);
        p
    };
    let mut rows = Vec::new();
    for p in lock(&h.plugins).iter() {
        let st = p.status();
        let (status, text, enabled) = match &st {
            Status::On => (ffi::STATUS_ON, String::new(), true),
            Status::Off => (ffi::STATUS_OFF, String::new(), h.safe.load(Ordering::Relaxed) && packages::wanted(h, p)),
            Status::Paused => (ffi::STATUS_OFF, String::new(), false),
            Status::NeedsRestart(w) => (ffi::STATUS_NEEDS_RESTART, w.clone(), lock(&h.profile).enabled(&p.m.id).unwrap_or(p.m.enabled_by_default)),
            Status::Failed(w) => (ffi::STATUS_FAILED, w.clone(), false),
        };
        rows.push(ffi::OtmfUiPluginRow {
            tag: p.tag,
            id: c(&p.m.id),
            name: c(&p.m.name),
            version: c(&p.m.version),
            author: c(&p.m.author),
            description: c(&p.m.description),
            status_text: c(&text),
            status,
            enabled: i32::from(enabled),
            has_menu: i32::from(p.cb().draw_menu.is_some() && has_cb(p, 3)),
            live_toggle: i32::from(p.info_flags.load(Ordering::Relaxed) & FLAG_LIVE_TOGGLE != 0),
        });
    }
    // SAFETY: the C++ half copies the rows.
    unsafe { ffi::otmf_ui_set_plugins(rows.as_ptr(), rows.len() as u32) };
    *lock(&h.rows_keep) = keep;
}

// ------------------------------------------------------------------------------------------------ game data ------

/// The map that runs now (`None` in menus). Main thread, between frames.
pub fn set_map(map: Option<&MapData>) {
    let Some(h) = HOST.get() else { return };
    lock(&h.game).map = map.map(MapC::new);
}

/// The client's per-frame game snapshot. A state change queues GAME_STATE.
pub fn set_game(view: GameView) {
    let Some(h) = HOST.get() else { return };
    let mut g = lock(&h.game);
    let changed = g.state_sent != view.state;
    g.view = view;
    for c in &mut g.view.cars {
        c.size = std::mem::size_of::<OtmfCarState>() as u32;
    }
    if changed {
        g.state_sent = g.view.state;
        drop(g);
        lock(&h.events).push(Event { kind: EVENT_GAME_STATE, ..Default::default() });
    }
}

/// The areas our own display additions cover this frame, for `get_hud_rects` (spec 5.6): `OTMF_HUD_*` and the edges x0, y0,
/// x1, y1 in window pixels. Main thread, before [`frame`].
pub fn set_hud_rects(window: [f32; 2], rects: impl IntoIterator<Item = (u32, [f32; 4])>) {
    let Some(h) = HOST.get() else { return };
    let mut out = lock(&h.hud_rects);
    out.clear();
    for (kind, r) in rects {
        let (x0, y0) = (r[0].max(0.0), r[1].max(0.0));
        let (w, h) = (r[2].min(window[0]) - x0, r[3].min(window[1]) - y0);
        if w > 0.0 && h > 0.0 {
            out.push(OtmfHudRect { x: x0, y: y0, w, h, kind, reserved: 0 });
        }
    }
}

/// Queues an event; delivered on the main thread at the start of the next [`frame`].
pub fn push_event(e: Event) {
    let Some(h) = HOST.get() else { return };
    lock(&h.events).push(e);
}

/// True when any running plugin listens to `kind` (lets the client skip work).
pub fn wants_event(kind: u32) -> bool {
    running_plugins().iter().any(|p| p.events.load(Ordering::Relaxed) & (1u64 << kind) != 0)
}

fn deliver_to(p: &'static Plugin, e: &Event, state: u32) {
    if !p.is_running() || !p.has(PERM_READ_GAME) || p.events.load(Ordering::Relaxed) & (1u64 << e.kind) == 0 {
        return;
    }
    if e.player != 0 && !p.all_players.load(Ordering::Relaxed) {
        return;
    }
    let Some(f) = p.cb().on_event.filter(|_| has_cb(p, 2)) else { return };
    let path = cstring(&e.path);
    let source = cstring(&e.source);
    let (map_ptr, mode) = {
        let g = lock(&host().game);
        (g.map.as_ref().map_or(std::ptr::null(), |m| &m.info as *const OtmfMapInfo), g.view.play_mode)
    };
    let ev = OtmfEvent {
        size: std::mem::size_of::<OtmfEvent>() as u32,
        type_: e.kind,
        play_mode: mode,
        time_ms: e.time_ms,
        checkpoint_index: e.checkpoint_index,
        respawns: e.respawns,
        is_local_player: 1,
        is_pb: u32::from(e.is_pb),
        end_screen: e.end_screen,
        is_online: 0,
        game_state: state,
        map: map_ptr,
        path: path.as_ptr(),
        source: source.as_ptr(),
        player_index: e.player,
        lap: e.lap,
        speed_kmh: e.speed_kmh,
    };
    // SAFETY: guarded call; `ev` and its strings live across it.
    if unsafe { ffi::otmf_call_event(p.id_c.as_ptr(), f, &ev) } == 0 {
        crashed(p, "on_event");
    }
}

// ------------------------------------------------------------------------------------------------ frame ----------

/// Window and timing data for one frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameInput {
    pub width: f32,
    pub height: f32,
    pub monitor_height: f32,
    pub dpi_scale: f32,
    pub dt: f32,
    pub focused: bool,
    pub touch: bool,
    /// A race runs and the player drives (toasts wait).
    pub driving: bool,
    /// Split-screen view rectangles (x, y, w, h), empty = whole window.
    pub views: [[f32; 4]; 4],
    pub view_count: i32,
    pub cpu_frame_ms: f64,
}

/// Result of [`frame`].
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameOutput {
    /// Draw data has triangles: the client must draw it ([`for_each_draw_list`]).
    pub drawn: bool,
    pub menu_open: bool,
    /// ImGui draws its own cursor: hide the window's.
    pub own_cursor: bool,
    pub wants_mouse: bool,
    pub wants_keys: bool,
    pub wants_text: bool,
}

/// One frame of the plugin host on the main thread: queued state changes, events, the ImGui frame with every
/// plugin's overlay, panels, bar, menu and toasts, then `on_frame`, queued tasks and the settings files.
pub fn frame(input: &FrameInput) -> FrameOutput {
    let Some(h) = HOST.get() else { return FrameOutput::default() };
    if h.flags.load(Ordering::Relaxed) & ffi::UI_MENU != 0 {
        packages::look(false);
    }
    apply_disable_requests();
    apply_toggles();
    sync_rows();

    let events: Vec<Event> = std::mem::take(&mut *lock(&h.events));
    if !events.is_empty() {
        let plugins = running_plugins();
        let state = lock(&h.game).view.state;
        for e in &events {
            for p in &plugins {
                deliver_to(p, e, state);
            }
        }
    }

    let mut out = FrameOutput::default();
    if h.ui() {
        let overlays: Vec<&'static Plugin> = running_plugins()
            .into_iter()
            .filter(|p| p.has(PERM_UI) && p.cb().draw_overlay.is_some() && has_cb(p, 4))
            .collect();
        let fin = ffi::OtmfUiFrameIn {
            display_w: input.width,
            display_h: input.height,
            monitor_h: input.monitor_height,
            dpi_scale: if input.dpi_scale > 0.0 { input.dpi_scale } else { 1.0 },
            dt: input.dt,
            focused: i32::from(input.focused),
            touch: i32::from(input.touch),
            driving: i32::from(input.driving),
            overlays: i32::from(!overlays.is_empty()),
            capture_keys: i32::from(keyboard_captured()),
            view_count: input.view_count,
            views: input.views,
        };
        // SAFETY: ImGui frame on the main thread; plugin calls are guarded.
        unsafe {
            if ffi::otmf_ui_frame_begin(&fin) == 1 {
                for p in &overlays {
                    if let Some(f) = p.cb().draw_overlay {
                        if p.is_running() && ffi::otmf_call_draw(p.id_c.as_ptr(), f) == 0 {
                            crashed(p, "draw_overlay");
                        }
                    }
                }
                {
                    let r = lock(&h.hud_rects);
                    ffi::otmf_ui_set_hud_rects(r.as_ptr(), r.len() as i32);
                }
                ffi::otmf_ui_frame_end();
            }
        }
        // SAFETY: plain read.
        let f = unsafe { ffi::otmf_ui_flags() };
        h.flags.store(f, Ordering::Relaxed);
        out = FrameOutput {
            drawn: f & ffi::UI_DRAWN != 0,
            menu_open: f & ffi::UI_MENU != 0,
            own_cursor: f & ffi::UI_OWN_CURSOR != 0,
            wants_mouse: f & (ffi::UI_WANT_MOUSE | ffi::UI_MENU) != 0,
            wants_keys: f & ffi::UI_WANT_KEYS != 0,
            wants_text: f & ffi::UI_WANT_TEXT != 0,
        };
        // One line per change of the plugin menu, and the first drawn frame: device tests read them from the log.
        static LAST: AtomicU32 = AtomicU32::new(0);
        let seen = u32::from(out.menu_open) | u32::from(out.drawn) << 1;
        let before = LAST.fetch_or(seen & 2, Ordering::Relaxed);
        if out.drawn && before & 2 == 0 {
            log_line(LOG_INFO, "host", &format!("first ImGui frame drawn, {}x{}, touch {}", input.width, input.height, input.touch));
        }
        if (before & 1) != u32::from(out.menu_open) {
            LAST.fetch_xor(1, Ordering::Relaxed);
            log_line(LOG_INFO, "host", if out.menu_open { "plugin menu opened" } else { "plugin menu closed" });
        }
    }
    apply_toggles();

    let idx = h.frame_index.fetch_add(1, Ordering::Relaxed);
    let fi = OtmfFrameInfo {
        size: std::mem::size_of::<OtmfFrameInfo>() as u32,
        flags: if idx == 0 { FRAME_FIRST } else { 0 } | if input.focused { 0 } else { FRAME_BACKGROUND },
        frame_index: idx,
        cpu_frame_ms: input.cpu_frame_ms,
        gpu_frame_ms: -1.0,
        present_ms: 0.0,
        present_interval_ms: f64::from(input.dt) * 1000.0,
        limiter_wait_ms: 0.0,
        width: input.width as u32,
        height: input.height as u32,
    };
    for p in running_plugins() {
        if p.info_caps_frame() {
            if let Some(f) = p.cb().on_frame.filter(|_| has_cb(p, 5)) {
                // SAFETY: guarded call.
                if unsafe { ffi::otmf_call_frame(p.id_c.as_ptr(), f, &fi) } == 0 {
                    crashed(p, "on_frame");
                }
            }
        }
    }

    let tasks: Vec<Task> = std::mem::take(&mut *lock(&h.tasks));
    for t in tasks {
        if t.plugin.is_running() {
            // SAFETY: guarded call with the plugin's own pointer.
            if unsafe { ffi::otmf_call_cb(t.plugin.id_c.as_ptr(), t.cb, t.user as *mut c_void) } == 0 {
                crashed(t.plugin, "a queued task");
            }
        }
    }
    net::deliver_main();
    save_settings(false);
    out
}

impl Plugin {
    fn info_caps_frame(&self) -> bool {
        // CAP_FRAME needs no permission; it is only a promise to be cheap.
        self.cb().on_frame.is_some()
    }
}

fn save_settings(force: bool) {
    let h = host();
    for p in lock(&h.plugins).iter() {
        let mut s = lock(&p.settings);
        if s.is_dirty() {
            if let Err(e) = s.save(force) {
                log_line(LOG_WARN, &p.m.id, &format!("settings not written: {e}"));
            }
        }
    }
    let mut s = lock(&h.host_settings);
    if s.is_dirty() {
        let _ = s.save(force);
    }
}

/// Visits the draw lists of the last [`frame`]: vertices are `ImDrawVert` (20 bytes: pos f32x2, uv f32x2, col
/// RGBA8 sRGB), indices `u16`. Commands with `elem_count == 0` are skipped by the caller.
pub fn for_each_draw_list(mut f: impl FnMut(&[u8], &[u16], &[DrawCmd])) {
    let Some(h) = HOST.get() else { return };
    if !h.ui() {
        return;
    }
    // SAFETY: the draw data stays valid until the next frame; read on the main thread.
    unsafe {
        let n = ffi::otmf_draw_list_count();
        let mut cmds = Vec::new();
        for l in 0..n {
            let (mut vtx, mut vc, mut idx, mut ic, mut cc) = (std::ptr::null(), 0u32, std::ptr::null(), 0u32, 0u32);
            ffi::otmf_draw_list(l, &mut vtx, &mut vc, &mut idx, &mut ic, &mut cc);
            if vtx.is_null() || idx.is_null() || vc == 0 || ic == 0 {
                continue;
            }
            cmds.clear();
            for c in 0..cc {
                let mut d = DrawCmd::default();
                ffi::otmf_draw_cmd(l, c, &mut d);
                cmds.push(d);
            }
            let v = std::slice::from_raw_parts(vtx as *const u8, vc as usize * 20);
            let i = std::slice::from_raw_parts(idx, ic as usize);
            f(v, i, &cmds);
        }
    }
}

/// Id and `icon.png` of every installed plugin that has one.
pub fn icon_files() -> Vec<(String, PathBuf)> {
    let Some(h) = HOST.get() else { return Vec::new() };
    lock(&h.plugins).iter().map(|p| (p.m.id.clone(), p.m.dir.join("icon.png"))).filter(|(_, f)| f.is_file()).collect()
}

/// The picture of a plugin in the plugin menu (RGBA8, sRGB, straight alpha); without one the menu shows its initials.
pub fn set_icon(id: &str, width: u32, height: u32, rgba: Vec<u8>) {
    let Some(h) = HOST.get().filter(|h| h.ui()) else { return };
    if width == 0 || height == 0 || rgba.len() != width as usize * height as usize * 4 {
        return;
    }
    let tex = h.next_texture.fetch_add(1, Ordering::Relaxed);
    lock(&h.textures).push(TextureOp::Upload { id: tex, width, height, rgba });
    // SAFETY: the id is copied by the call.
    unsafe { ffi::otmf_ui_set_icon(cstring(id).as_ptr(), tex) };
}

/// Texture uploads and releases since the last call: the font atlases (ids 1 and 2) after a (re)build, and plugin
/// textures.
pub fn take_texture_ops() -> Vec<TextureOp> {
    let Some(h) = HOST.get() else { return Vec::new() };
    let mut ops = Vec::new();
    if h.ui() {
        for id in [ffi::TEX_ATLAS, ffi::TEX_GAME_FONT] {
            let (mut px, mut w, mut hh) = (std::ptr::null(), 0, 0);
            // SAFETY: the pixels stay valid until the next atlas build; copied right away.
            if unsafe { ffi::otmf_take_texture(id, &mut px, &mut w, &mut hh) } == 1 && !px.is_null() && w > 0 && hh > 0 {
                let rgba = unsafe { std::slice::from_raw_parts(px, w as usize * hh as usize * 4) }.to_vec();
                ops.push(TextureOp::Upload { id, width: w as u32, height: hh as u32, rgba });
            }
        }
    }
    ops.extend(std::mem::take(&mut *lock(&h.textures)));
    ops
}

/// The game's font (`United_00.dds` style DDS) for horizon-ui-core's game-font atlas (spec 5.3).
pub fn set_game_font(dds: &[u8]) {
    let Some(h) = HOST.get() else { return };
    if !h.ui() {
        return;
    }
    let mut why: *const c_char = std::ptr::null();
    // SAFETY: the C++ half copies what it needs.
    if unsafe { ffi::otmf_ui_set_game_font(dds.as_ptr() as *const c_void, dds.len() as u32, &mut why) } == 0 {
        // SAFETY: static text from the C++ half.
        log_line(LOG_WARN, "host", &format!("game font not used: {}", unsafe { str_of(why) }));
    }
}

// ------------------------------------------------------------------------------------------------ input ----------

pub mod input {
    //! Input routing (spec 5.2): ImGui sees the mouse always (hover, the bar), keys and text only while the menu is
    //! open, a text field has the focus or a plugin holds `capture_keyboard`. Returned `true` = the game must not use the event.
    use super::*;

    fn flags() -> u32 {
        HOST.get().map_or(0, |h| h.flags.load(Ordering::Relaxed))
    }

    fn ui() -> bool {
        HOST.get().is_some_and(|h| h.ui())
    }

    pub fn mouse_pos(x: f32, y: f32) -> bool {
        if !ui() {
            return false;
        }
        // SAFETY: queues an ImGui IO event.
        unsafe { ffi::otmf_io_mouse_pos(x, y) };
        flags() & (ffi::UI_WANT_MOUSE | ffi::UI_MENU) != 0
    }

    /// `button`: 0 left, 1 right, 2 middle.
    pub fn mouse_button(button: i32, down: bool) -> bool {
        if !ui() {
            return false;
        }
        // SAFETY: as above.
        unsafe { ffi::otmf_io_mouse_button(button, i32::from(down)) };
        flags() & (ffi::UI_WANT_MOUSE | ffi::UI_MENU) != 0
    }

    pub fn wheel(x: f32, y: f32) -> bool {
        if !ui() {
            return false;
        }
        let want = flags() & (ffi::UI_WANT_MOUSE | ffi::UI_MENU) != 0;
        if want {
            // SAFETY: as above.
            unsafe { ffi::otmf_io_wheel(x, y) };
        }
        want
    }

    pub fn modifiers(ctrl: bool, shift: bool, alt: bool, logo: bool) {
        if ui() {
            // SAFETY: as above.
            unsafe { ffi::otmf_io_mods(i32::from(ctrl), i32::from(shift), i32::from(alt), i32::from(logo)) };
        }
    }

    pub fn focus(focused: bool) {
        if ui() {
            // SAFETY: as above.
            unsafe { ffi::otmf_io_focus(i32::from(focused)) };
        }
        if let Some(h) = HOST.get().filter(|_| !focused) {
            lock(&h.captured_keys).clear();
        }
    }

    /// A key by ImGui-style name (`"A"`, `"F5"`, `"Insert"`, `"Escape"`, ...). Handles the menu key and plugin
    /// hotkeys. `true` when the game must not see it.
    pub fn key(name: &str, down: bool, ctrl: bool, shift: bool, alt: bool, repeat: bool) -> bool {
        let Some(h) = HOST.get() else { return false };
        let f = flags();
        let text = f & ffi::UI_WANT_TEXT != 0;
        let menu = f & ffi::UI_MENU != 0;
        let captured = super::keyboard_captured();
        let held = lock(&h.captured_keys).iter().position(|k| k == name);
        if let Some(i) = held {
            if !down {
                lock(&h.captured_keys).swap_remove(i);
            }
            if !down || repeat {
                io_key(name, down);
                return true;
            }
        }
        if captured {
            // As TMVS overlay.cpp:479-538: hotkeys, then ImGui, then the game.
            let esc = name == "Escape";
            if !esc && (!text || is_f_key(name)) && hotkey(h, name, down, ctrl, shift, alt, repeat) {
                return true;
            }
            io_key(name, down);
            let taken = esc || down && f & (ffi::UI_WANT_KEYS | ffi::UI_WANT_TEXT) != 0;
            if down && taken {
                let mut keys = lock(&h.captured_keys);
                if !keys.iter().any(|k| k == name) {
                    keys.push(name.to_string());
                }
            }
            return taken;
        }
        // A release always: ImGui may have seen the press before the menu or the capture ended.
        if text || menu || !down {
            io_key(name, down);
        }
        text || hotkey(h, name, down, ctrl, shift, alt, repeat)
    }

    fn io_key(name: &str, down: bool) {
        if ui() {
            let c = cstring(name);
            // SAFETY: queues an ImGui IO event.
            unsafe { ffi::otmf_io_key(c.as_ptr(), i32::from(down)) };
        }
    }

    fn is_f_key(name: &str) -> bool {
        name.strip_prefix('F').is_some_and(|n| n.parse::<u8>().is_ok())
    }

    /// The menu key and plugin hotkeys, on a press.
    fn hotkey(h: &'static Host, name: &str, down: bool, ctrl: bool, shift: bool, alt: bool, repeat: bool) -> bool {
        if !down || repeat {
            return false;
        }
        let f = flags();
        let may = MENU_ALLOWED.load(Ordering::Relaxed) || f & ffi::UI_MENU != 0;
        if may && h.ui() && !ctrl && !alt && !shift && name.eq_ignore_ascii_case(&h.menu_key) {
            // SAFETY: plain setter on the main thread.
            unsafe { ffi::otmf_ui_set_menu(i32::from(f & ffi::UI_MENU == 0)) };
            h.flags.store(f ^ ffi::UI_MENU, Ordering::Relaxed);
            return true;
        }
        let combo = Combo { ctrl, shift, alt, key: name.to_string() };
        let hits: Vec<(&'static Plugin, unsafe extern "C" fn(*mut c_void), usize)> = lock(&h.hotkeys)
            .iter()
            .filter(|k| k.combo.as_ref().is_some_and(|c| c.ctrl == combo.ctrl && c.shift == combo.shift && c.alt == combo.alt && c.key.eq_ignore_ascii_case(&combo.key)))
            .map(|k| (k.plugin, k.cb, k.user))
            .collect();
        let mut any = false;
        for (p, cb, user) in hits {
            if p.is_running() {
                any = true;
                // SAFETY: guarded call with the plugin's own pointer.
                if unsafe { ffi::otmf_call_cb(p.id_c.as_ptr(), cb, user as *mut c_void) } == 0 {
                    crashed(p, "a hotkey");
                }
            }
        }
        any
    }

    /// Typed text (only while a text field has the focus or a plugin holds the keyboard).
    pub fn text(s: &str) -> bool {
        let f = flags();
        let typing = f & ffi::UI_WANT_TEXT != 0;
        if !ui() || !typing && !super::keyboard_captured() {
            return false;
        }
        for c in s.chars() {
            // SAFETY: queues an ImGui IO event.
            unsafe { ffi::otmf_io_char(c as u32) };
        }
        typing || f & ffi::UI_WANT_KEYS != 0
    }

    static MENU_ALLOWED: AtomicBool = AtomicBool::new(true);

    /// `false`: neither the menu key nor the bar opens the menu; one that is open can still be closed.
    pub fn allow_menu(on: bool) {
        MENU_ALLOWED.store(on, Ordering::Relaxed);
        // SAFETY: plain setter.
        unsafe { ffi::otmf_ui_allow_menu(i32::from(on)) };
    }

    pub fn set_menu(open: bool) {
        if ui() {
            // SAFETY: plain setter.
            unsafe { ffi::otmf_ui_set_menu(i32::from(open)) };
            let h = host();
            let f = h.flags.load(Ordering::Relaxed) & !ffi::UI_MENU;
            h.flags.store(f | if open { ffi::UI_MENU } else { 0 }, Ordering::Relaxed);
        }
    }

    /// An ImGui text field has the focus (last frame): phones show the on-screen keyboard (spec 5.2).
    pub fn wants_text() -> bool {
        flags() & ffi::UI_WANT_TEXT != 0
    }

    /// A plugin holds the keyboard (`capture_keyboard`): Escape goes to ImGui, also the phone's back key.
    pub fn captured() -> bool {
        super::keyboard_captured()
    }

    /// The plugin menu is open (last frame).
    pub fn menu_open() -> bool {
        ui() && flags() & ffi::UI_MENU != 0
    }
}

// ------------------------------------------------------------------------------------------------ shutdown -------

/// Calls `shutdown` of every loaded plugin (also paused ones) and writes the settings files. Main thread, once.
pub fn shutdown() {
    let Some(h) = HOST.get() else { return };
    static DONE: AtomicBool = AtomicBool::new(false);
    if DONE.swap(true, Ordering::AcqRel) {
        return;
    }
    let marker = h.plugins_dir.join(".crash");
    let list = lock(&h.plugins).clone();
    for p in list {
        let st = p.status();
        if !(st == Status::On || st == Status::Paused || matches!(st, Status::NeedsRestart(_)) && !p.api.load(Ordering::Acquire).is_null()) {
            continue;
        }
        if let Some(f) = p.cb().shutdown.filter(|_| has_cb(p, 0)) {
            set_marker(&marker, &p.m.id);
            // SAFETY: guarded call.
            if unsafe { ffi::otmf_call_void(p.id_c.as_ptr(), f) } == 0 {
                log_line(LOG_ERROR, &p.m.id, "crashed in shutdown");
            }
            clear_marker(&marker);
        }
        p.running.store(false, Ordering::Release);
    }
    save_settings(true);
    if h.ui() {
        // SAFETY: writes host.json through the hooks.
        unsafe { ffi::otmf_ui_save_all() };
        save_settings(true);
    }
    log_line(LOG_INFO, "host", "shutdown");
}

/// Path of this session's plugin log.
pub fn log_path() -> Option<String> {
    HOST.get().map(|h| h.log_path.clone())
}

/// Lines `otmf_abi_layout` reports from the C compiler, for the layout test.
pub fn c_layout() -> Vec<u32> {
    let mut v = vec![0u32; 128];
    // SAFETY: writes at most 128 values.
    let n = unsafe { ffi::otmf_abi_layout(v.as_mut_ptr(), 128) } as usize;
    v.truncate(n.min(128));
    v
}

/// `(id, status text)` of every package, for tests and the log.
pub fn plugin_states() -> Vec<(String, String)> {
    let Some(h) = HOST.get() else { return Vec::new() };
    lock(&h.plugins).iter().map(|p| (p.m.id.clone(), format!("{:?}", p.status()))).collect()
}

/// Settings whose names start with `prefix` (cut off) of the running plugin with the `shader` permission that has any
/// (the first in load order); `None` without one.
pub fn shader_plugin_settings(prefix: &str) -> Option<Vec<(String, String)>> {
    let h = HOST.get()?;
    let plugins = lock(&h.plugins).clone();
    plugins
        .iter()
        .filter(|p| p.is_running() && p.perms & PERM_SHADER != 0)
        .map(|p| lock(&p.settings).with_prefix(prefix))
        .find(|v| !v.is_empty())
}

/// Looks up an exported test function of a loaded plugin (tests only).
#[doc(hidden)]
pub fn plugin_symbol<T: Copy>(id: &str, name: &[u8]) -> Option<T> {
    let h = HOST.get()?;
    let p = lock(&h.plugins).iter().copied().find(|p| p.m.id == id)?;
    let lib = lock(&p.lib);
    // SAFETY: the caller names the right type; the library stays loaded for the process.
    unsafe { lib.as_ref()?.get::<T>(name).ok().map(|s| *s) }
}

/// Requests the plugin switch the menu's switch would (tests and the client's own UI).
pub fn set_plugin_enabled(id: &str, on: bool) {
    let Some(h) = HOST.get() else { return };
    if let Some(p) = lock(&h.plugins).iter().find(|p| p.m.id == id) {
        lock(&h.toggles).push((p.tag, on));
    }
}

pub(crate) fn plugins_dir() -> &'static Path {
    &host().plugins_dir
}
