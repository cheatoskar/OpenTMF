//! tmf-client: window, menus, render loop, input and cameras of the Rust client.
//!
//! * Main thread = render thread: winit event loop, tmf-render scene renderer, tmf-ui menus/HUD, cameras, input.
//! * Loader thread (`session`): opens a track (FV, 3-4 s) while the loading screen keeps drawing.
//! * Sim thread (`sim_thread`): owns the `Simulation`, fixed 100 Hz clock, publishes the last two frames.
//! * The simulation is only created in `sim_factory::create`.
//! * Two programs: without the feature `mods` (`tmf-client`) TrackMania Forever as it is, with it (`tmf-client-mods`)
//!   game modes, plugins and shader packs too. What stands for those modules without it is in `original/`
//!   (docs/TRENNUNG.md).

#![cfg_attr(windows, windows_subsystem = "windows")]
// Also the crate root of tmf-android (Android shared library); that crate is empty on other targets.
#![cfg(not(tmf_android_stub))]
#![cfg_attr(target_os = "android", allow(dead_code))]
// What only the mods ask for stays in the shared modules.
#![cfg_attr(not(feature = "mods"), allow(dead_code, unreachable_code, unused_variables, unused_mut, clippy::needless_pass_by_ref_mut))]

#[cfg(target_os = "android")]
#[path = "../../tmf-android/src/app.rs"]
mod android;
mod args;
mod browser_search;
mod camera;
#[cfg_attr(not(feature = "mods"), path = "original/campaigns.rs")]
mod campaigns;
mod catalog;
#[cfg_attr(not(feature = "mods"), path = "original/course.rs")]
mod course;
#[cfg_attr(not(feature = "mods"), path = "original/crosshair.rs")]
mod crosshair;
#[cfg(not(target_os = "android"))]
mod cursor;
mod einbindung;
#[cfg_attr(not(feature = "mods"), path = "original/experiment.rs")]
mod experiment;
mod gfx;
mod fx;
mod look;
#[cfg_attr(not(feature = "mods"), path = "original/sicht.rs")]
mod sicht;
mod ghost;
mod handover;
mod hotseat;
mod hotseat_race;
mod input;
mod interp;
mod livelog;
mod menu;
mod menu_gfx;
mod mesh_gen;
mod media;
mod mock;
#[cfg_attr(not(feature = "mods"), path = "original/mod_ghost.rs")]
mod mod_ghost;
#[cfg_attr(not(feature = "mods"), path = "original/mod_play.rs")]
mod mod_play;
#[cfg_attr(not(feature = "mods"), path = "original/mod_tape.rs")]
mod mod_tape;
#[cfg_attr(not(feature = "mods"), path = "original/modes.rs")]
mod modes;
#[cfg(all(test, feature = "fv", feature = "mods"))]
mod campaign_rows;
mod opponents;
#[cfg(all(test, not(feature = "mods")))]
#[path = "original/checks.rs"]
mod original_checks;
mod original_options;
mod vehicle_icon;
mod name_tag;
mod net_play;
mod net_rules;
mod net_sim;
mod net_talk;
mod net_track;
mod podium;
mod race_meshes;
#[cfg_attr(not(feature = "mods"), path = "original/split_cup.rs")]
mod split_cup;
mod crash;
#[cfg_attr(not(feature = "mods"), path = "original/cup_table.rs")]
mod cup_table;
#[cfg_attr(not(feature = "mods"), path = "original/kart_time.rs")]
mod kart_time;
mod progress;
#[cfg(all(test, feature = "fv"))]
mod motion_probe;
#[cfg(all(test, feature = "fv"))]
mod skid_check;
mod bake;
mod lightmap;
mod mood;
mod packs;
mod palette;
#[cfg_attr(not(feature = "mods"), path = "original/photo.rs")]
mod photo;
#[cfg(feature = "mods")]
mod photo_labels;
mod platform;
mod race_hud;
mod race_rules;
mod play_stats;
mod profiles;
mod profile_vehicles;
#[cfg(feature = "fv")]
mod player;
#[cfg(feature = "fv")]
mod profile_keys;
mod system_bar;
#[cfg(feature = "fv")]
mod recording;
mod records;
mod screenshot;
mod server_panels;
#[cfg(feature = "fv")]
mod scripted;
mod session;
mod sim_factory;
mod sim_thread;
mod split;
mod laps;
mod split_mode;
#[cfg(feature = "mods")]
mod plugin_gfx;
#[cfg_attr(not(feature = "mods"), path = "original/plugin_card.rs")]
mod plugin_card;
#[cfg_attr(not(feature = "mods"), path = "original/plugin_host.rs")]
mod plugin_host;
#[cfg(feature = "mods")]
mod plugin_times;
#[cfg(feature = "mods")]
mod plugin_view;
#[cfg_attr(not(feature = "mods"), path = "original/plugin_script.rs")]
mod plugin_script;
#[cfg_attr(not(feature = "mods"), path = "original/modes_page.rs")]
mod modes_page;
mod key_page;
mod playlists;
#[cfg_attr(not(feature = "mods"), path = "original/shader_packs.rs")]
mod shader_packs;
#[cfg(feature = "fv")]
mod modpack;
#[cfg(feature = "mods")]
mod resource_packs;
#[cfg(feature = "fv")]
mod garage;
#[cfg(feature = "fv")]
mod skin;
mod skin_files;
mod sound;
#[cfg_attr(not(feature = "mods"), path = "original/start_grid.rs")]
mod start_grid;
mod stats;
mod timing;
mod tmxlink;
#[cfg_attr(not(feature = "mods"), path = "original/track3d.rs")]
mod track3d;
#[cfg_attr(not(feature = "mods"), path = "original/workshop.rs")]
mod workshop;
mod workshop_run;
#[cfg_attr(not(feature = "mods"), path = "original/workshop_page.rs")]
mod workshop_page;
mod writing;
#[cfg(feature = "mods")]
mod workshop_text;
#[cfg(feature = "mods")]
mod workshop_ui;
mod water;

use args::Args;
use camera::{CamMode, Camera};
use catalog::Catalog;
use gfx::{FrameResult, Gfx, GfxOptions, SceneView, TrackGpu};
use ghost::{Ghost, GhostSource};
use glam::{Mat4, Quat, Vec3};
use input::{Action, InputDiff, KeyState, Pad};
use interp::InterpolatedCar;
use modes::collision;
use modes::portal::view as portal_view;
use session::{LoadRequest, Loaded, Loader, SharedPacks, SharedTextures};
use sim_factory::{OutcomeSlot, RunOutcome, TrackRequest};
use race_rules::RaceRules;
use profiles::ProfileBackend;
use records::RecordStore;
use sim_thread::{Cmd, SimConfig, SimThread, SimView, StartPhase, cam_index};
use sound::Sound;
use stats::{FpsWindow, FrameLog, FrameProfile, FrameSample};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tmf_render::{DynamicObject, DrawMode};
use tmf_rules::match_rules;
use tmf_scene::{Mode, RaceCamera};
use tmf_ui::player_keys::PlayerAction;
use tmf_ui::settings::{CameraView, Graphics};
use tmf_ui::{FinishInfo, LoadingInfo, RaceHud, RacePhase, Screen, Settings, UiAction, UiState, VideoCaps};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::{DeviceEvent, DeviceId, ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Fullscreen, Window, WindowId};

/// Scene blur behind the race menu, yes/no dialogs and race results (`Bgs1`, `BackgroundLayerBlur`).
/// The original's strength is not documented; full blur is an approximation.
const BACKDROP_BLUR: f32 = 1.0;
/// Bar heights of the result screen as fractions of the window height (measured on reference 140339).
const FINISH_BAR_TOP: f32 = 0.124;
const FINISH_BAR_BOTTOM: f32 = 0.123;

/// Body and driver's head move against the car as in the game; `TMF_TILT=0` turns it off.
fn body_tilt_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("TMF_TILT").is_none_or(|v| v != "0"))
}

/// The sound file of the profile's horn (`Skins\Horns\hornA1.wav`, relative to `GameData`).
/// Horn presses recorded in a replay (action "Horn"), as race times.
#[cfg(feature = "fv")]
fn replay_horns(path: &Path) -> Vec<i64> {
    tmf_replay::ReplayFile::read_path(path).ok().and_then(|f| f.ghost.inputs).map(|i| i.horn_presses()).unwrap_or_default()
}

#[cfg(not(feature = "fv"))]
fn replay_horns(_: &Path) -> Vec<i64> {
    Vec::new()
}

/// Race time (ms) at which a viewed replay starts again: the end of the clip the original builds from the replay's
/// ghosts, i.e. the first ghost's duration (samples x sample period);
/// the ghost's race time when it carries no samples.
#[cfg(feature = "fv")]
fn replay_loop_end_ms(path: &Path) -> Option<u64> {
    let ghost = tmf_replay::ReplayFile::read_path(path).ok()?.ghost;
    let samples = ghost.samples.as_ref().map(|s| s.count() as u64 * u64::from(s.period_ms)).filter(|&d| d > 0);
    samples.or(ghost.race_time_ms.map(u64::from))
}

#[cfg(not(feature = "fv"))]
fn replay_loop_end_ms(_: &Path) -> Option<u64> {
    None
}

fn horn_path(game: &Path, rel: &str) -> Option<PathBuf> {
    tmf_paths::resolve_ci(game, &format!("GameData/{}", rel.replace('\\', "/")))
}

fn horn_bytes(game: &Path, rel: &str) -> Option<Vec<u8>> {
    std::fs::read(horn_path(game, rel)?).ok()
}

/// `render-bench` arguments for the values of the video dialog (`FrameDialogShootVideo`). The motion blur check only
/// exists with Video HQ and a sample size above 2 (`VideoHqSetVisible`); its n x n time steps replace the sub-pixel
/// samples, in the order of the game. `prefs` are the rows added from TMVS (format, quality, encoder, shutter).
fn video_args(p: &menu::VideoParams, prefs: &tmf_video::VideoPrefs, secs: f32) -> Vec<String> {
    let samples = if p.hq { p.samples } else { 1 };
    let mut a = vec![
        "--video-size".into(),
        format!("{}x{}", p.width, p.height),
        "--video-fps".into(),
        p.fps.to_string(),
        "--video-secs".into(),
        format!("{secs:.2}"),
        "--video-ss".into(),
        samples.to_string(),
    ];
    if p.blends_sub_frames() {
        a.extend(["--video-mb".into(), (samples * samples).to_string()]);
        a.extend(["--video-shutter".into(), prefs.shutter_deg.to_string()]);
    }
    if p.audio {
        a.push("--video-audio".into());
    }
    a.extend(["--video-codec".into(), tmf_video::VideoPrefs::codec_key(prefs.codec).into()]);
    if prefs.bitrate_mbps > 0.0 {
        a.extend(["--video-bitrate".into(), prefs.bitrate_mbps.to_string()]);
    } else {
        a.extend(["--video-quality".into(), prefs.quality.to_string()]);
    }
    if prefs.ten_bit && prefs.ten_bit_possible() {
        a.push("--video-10bit".into());
    }
    a.extend(["--video-encoder".into(), if prefs.hardware { "hw" } else { "sw" }.into()]);
    if prefs.hdr_blend {
        a.push("--video-linear".into());
    }
    a
}

/// The export settings of a running shader pack that brings TMVS' video page (`tmvs.VideoCodec`), in place of `video.cfg`.
#[cfg(feature = "mods")]
fn pack_video() -> Option<tmf_video::PackVideo> {
    let v = tmf_plugins::shader::tmvs_values()?;
    v.has("VideoCodec").then(|| tmf_video::PackVideo::from_keys(|k| v.get(k)))
}

#[cfg(not(feature = "mods"))]
fn pack_video() -> Option<tmf_video::PackVideo> {
    None
}

/// A partial export: the MP4, or the PNG folder written without ffmpeg.
fn remove_video_output(out: &Path) {
    if out.is_dir() {
        let _ = std::fs::remove_dir_all(out);
    } else {
        let _ = std::fs::remove_file(out);
    }
}

/// The game's graphics options as `render-bench` arguments: the video shows the look the player plays with.
fn graphics_args(g: &tmf_ui::settings::Graphics) -> Vec<String> {
    use tmf_ui::settings::Quality as Q;
    let shader = match g.shader_quality {
        Q::Off => "off",
        Q::Low => "low",
        Q::Medium => "medium",
        Q::High => "high",
    };
    let improved = if g.improved_look && cfg!(feature = "mods") { tmf_render::IMPROVED_ALL } else { 0 };
    let mut a = vec![
        "--msaa".into(),
        g.msaa.max(1).to_string(),
        "--aniso".into(),
        g.anisotropy.max(1).to_string(),
        "--shader".into(),
        shader.into(),
        "--improved".into(),
        improved.to_string(),
    ];
    if g.post_fx {
        a.push("--postfx".into());
    }
    a
}

/// Fullscreen is never applied in automated runs: they must stay on the right-hand monitor.
fn fullscreen_mode(wanted: bool, agent_run: bool) -> Option<Fullscreen> {
    (wanted && !agent_run).then_some(Fullscreen::Borderless(None))
}

fn start_view(args: &Args, settings: &Settings) -> CamMode {
    match args.camera.as_deref() {
        Some("close") => CamMode::Race(RaceCamera::Close),
        Some("far") => CamMode::Race(RaceCamera::Far),
        Some("cockpit") => CamMode::Race(RaceCamera::Cockpit),
        Some(_) => CamMode::Chase,
        None => match settings.camera.default_view {
            CameraView::Chase => CamMode::Race(RaceCamera::Close),
            CameraView::Far => CamMode::Race(RaceCamera::Far),
            CameraView::Cockpit => CamMode::Race(RaceCamera::Cockpit),
        },
    }
}

fn profile_rows(p: &dyn profiles::ProfileBackend) -> Vec<menu::ProfileRow> {
    p.list().into_iter().map(|e| menu::ProfileRow { avatar: p.load(&e.id).map(|x| x.avatar).unwrap_or_default(), name: e.name }).collect()
}

/// Garage choices for a race: the settings' profile, completed by the active stored profile (a direct start
/// does not pass through the menu that copies the garage choice into the settings).
fn chosen_skins(current: &tmf_ui::settings::Profile, stored: Option<tmf_ui::settings::Profile>) -> std::collections::BTreeMap<String, String> {
    let mut skins = current.skins.clone();
    for (folder, file) in stored.map(|p| p.skins).unwrap_or_default() {
        skins.entry(folder).or_insert(file);
    }
    skins
}

fn profile_index(p: &dyn profiles::ProfileBackend) -> usize {
    let a = p.active();
    p.list().iter().position(|e| e.id == a).unwrap_or(0)
}

fn menu_screen(name: Option<&str>) -> Screen {
    match name {
        Some("tracks") | Some("replays") => Screen::TrackSelect,
        _ => Screen::MainMenu,
    }
}

fn result_medal(m: tmf_rules::Medal) -> Option<tmf_audio::ResultMedal> {
    use tmf_audio::ResultMedal;
    match m {
        tmf_rules::Medal::None => None,
        tmf_rules::Medal::Bronze => Some(ResultMedal::Bronze),
        tmf_rules::Medal::Silver => Some(ResultMedal::Silver),
        tmf_rules::Medal::Gold => Some(ResultMedal::Gold),
        tmf_rules::Medal::Author => Some(ResultMedal::Author),
    }
}


/// The track's own music file (`ChallengeMusics\...`), if its header names one.
#[cfg(feature = "fv")]
fn track_music(track: &std::path::Path) -> Option<String> {
    let bytes = std::fs::read(track).ok()?;
    tmf_gbx::custom_music(&bytes).ok().flatten().map(|m| m.path)
}

#[cfg(not(feature = "fv"))]
fn track_music(_track: &std::path::Path) -> Option<String> {
    None
}

/// Stable per track, so the same track always gets the same race title.
fn music_seed(path: Option<&std::path::Path>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    h.finish()
}

/// One loaded track with its simulation.
struct Race {
    sim: SimThread,
    view: SimView,
    mode: Mode,
    gpu: TrackGpu,
    ghost: Option<Ghost>,
    /// Further opponents (drawn only; the first ghost sets splits and the HUD line).
    extra_ghosts: Vec<Ghost>,
    /// Autosave of a new best run of this session, loaded as the own ghost at the next restart.
    new_own: Option<PathBuf>,
    /// 3D track driven alone.
    kart: Option<kart_time::Keeper>,
    sound: Option<Sound>,
    outcome: Option<OutcomeSlot>,
    /// Fastest known time before this session (library or ghost), for the finish screen.
    best_before: Option<u32>,
    rules: RaceRules,
    run_outcome: Option<RunOutcome>,
    run_id: u64,
    frames: u64,
    begin_sent: bool,
    go_flash_until: Option<Instant>,
    was_counting: bool,
    paused: bool,
    from_menu: bool,
    /// Author shown by the original HUD (from the track index).
    author: String,
    hud_feed: race_hud::HudFeed,
    /// When the shown run finished (the result dialog follows after `RESULT_DELAY`).
    finished_at: Option<Instant>,
    /// The result screen plays the driven run again (not a new attempt: no records, no statistics).
    watching: bool,
    /// The end of a network cup is on screen instead of the race.
    podium: bool,
    /// Tyre smoke, dust and skid marks (off with detail "Off").
    fx: Option<fx::ClientFx>,
    /// Replay playback speed (1 = real time).
    speed: f32,
    /// Background lightmap bake and what reloading the track with its result needs.
    bake: Option<Box<PendingBake>>,
    /// Statistics of the current run: track name, driven ms, already counted.
    stat_track: String,
    /// Track UID of a race that counts as a record; its attempts are counted.
    tries_uid: Option<String>,
    track_info: match_rules::TrackInfo,
    stat_ms: u64,
    stat_done: bool,
    /// Track file, the medal on it when the race loaded, and the run whose rewards were already shown.
    track_path: Option<PathBuf>,
    medal_start: u8,
    rewarded_run: Option<u64>,
    /// MediaTracker clips of the track (intro, zones, end of race) or of the replay.
    media: Option<media::MediaRun>,
    /// Replays: race times of the recorded horn presses, and the race time the horn was last checked at.
    horns: Vec<i64>,
    horn_checked_ms: i64,
    /// The recording of a race with game modes, and such a recording that is watched.
    tape: Option<Arc<mod_tape::Tape>>,
    /// For the attempts of each player of this computer in a race with others.
    tries: Vec<Arc<mod_tape::Tape>>,
    played: Option<Box<mod_play::Played>>,
    /// Medal ghost cars with their skins, uploaded into `gpu.ghost_cars` when a medal ghost is drawn.
    ghost_models: [Option<tmf_scene::CarModel>; skin_files::CAR_SLOTS],
    /// The car without the player's skin, for ghosts of ordinary replays (`skin::replay_ghost_car`).
    #[cfg_attr(not(feature = "fv"), allow(dead_code))]
    stock_car: Option<tmf_scene::CarModel>,
    /// Set while pictures still arrive after the GPU upload; the loading screen stays up.
    settle: Option<Settle>,
    /// Which lightmap atlas is shown (for the session performance log).
    lightmap_info: String,
    /// Local split screen: players 2..N and the views; `None` with one player.
    split: Option<Box<split::Match>>,
    /// Items in a race driven alone; those of the split screen are in `split`.
    modes: Option<modes::Modes>,
}

/// Wait between "track handed to the GPU" and the countdown: textures stream in on loader threads
/// and a missing lightmap is baked in the background; both would pop into the running race.
struct Settle {
    started: Instant,
    frames: u32,
    /// Consecutive frames with nothing outstanding.
    quiet: u32,
    pending_max: usize,
    map_name: String,
}

/// Frames in a row with nothing outstanding before the loading screen goes (pipelines of the
/// first scene frames compile meanwhile).
const SETTLE_QUIET_FRAMES: u32 = 4;
/// Longest wait for the textures; the lightmap bake gets [`SETTLE_BAKE_LIMIT`].
const SETTLE_TEXTURE_LIMIT: Duration = Duration::from_secs(30);
const SETTLE_BAKE_LIMIT: Duration = Duration::from_secs(60);
/// A call that blocks the frame loop for longer than this counts as a wait in the performance log.
const LIVE_SLOW_CALL: Duration = Duration::from_micros(150);
/// Menu and loading screen need no more frames than this per second.
const MENU_FPS_LIMIT: u32 = 144;
/// Loading screen that only waits for the lightmap bake: the GPU belongs to the bake.
const BAKE_FPS_LIMIT: u32 = 30;

struct PendingBake {
    job: bake::BakeJob,
    /// The bake is done and its atlas uploads.
    upload: Option<bake::Upload>,
    scene: tmf_scene::RenderScene,
    extras: Option<tmf_scene::RenderSceneExtras>,
    mood: Option<tmf_mood::MoodParams>,
    textures: Arc<dyn tmf_render::TextureSource>,
    car: Option<tmf_scene::CarModel>,
    skins: Option<Arc<tmf_bink::MapSkins>>,
}

enum Phase {
    Menu,
    Loading { loader: Loader, from_menu: bool, track_path: Option<PathBuf>, replay: bool },
    Race(Box<Race>),
    /// The track editor inside this window (`tmf_editor_app` as a library); no menu, no race.
    Editor(Box<tmf_editor_app::App>),
    /// Making tracks out of 3D models (`workshop.rs`), in this window like the editor.
    Workshop(Box<workshop::Workshop>),
}

/// A video export in its own process (`render-bench`, built on `tmf-video`): the progress comes from its output.
struct VideoJob {
    child: std::process::Child,
    lines: Receiver<String>,
    out: PathBuf,
    log: PathBuf,
    progress: f32,
    abort: bool,
    /// The exporter's stdin: a line `cancel` (or closing it) makes it stop and remove its partial file.
    stdin: Option<std::process::ChildStdin>,
    cancel_sent: Option<Instant>,
}

impl Drop for VideoJob {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
            remove_video_output(&self.out);
        }
    }
}

struct App {
    args: Args,
    packs: Option<PathBuf>,
    pack_set: SharedPacks,
    textures: SharedTextures,
    catalog: Catalog,
    gfx: Option<Gfx>,
    #[cfg(feature = "fv")]
    garage: Option<garage::Garage>,
    phase: Phase,
    ui: UiState,
    settings_path: Option<PathBuf>,
    /// The settings as last read or saved.
    settings_base: Settings,
    /// [`Settings::stamp`] at the last look.
    settings_seen: Option<std::time::SystemTime>,
    /// Options of the original pages without an effect yet (rumble); not read or written in automated runs.
    original_options: original_options::OriginalOptions,
    applied: Option<Graphics>,
    camera: Camera,
    preferred_cam: CamMode,
    keys: KeyState,
    applied_controls: Option<tmf_ui::settings::Controls>,
    records: RecordStore,
    play_stats: play_stats::StatsStore,
    profiles: Box<dyn profiles::ProfileBackend>,
    pad: Pad,
    ui_pad: tmf_ui::gamepad::GamepadPump,
    sicht: sicht::Sicht,
    diff: InputDiff,
    /// A respawn press restarted the run (no checkpoint yet): the held input must not respawn the new attempt.
    respawn_latched: bool,
    grabbed: bool,
    /// Right mouse button held: the free camera turns only then (analysis of the original executable reads
    /// the mouse only while the action at +0x204, the right button by ResetToDefaultKeysAction, is down).
    free_look: bool,
    grab_state: camera::GrabState,
    /// Last attempt to restore a cursor capture that the grab state wants.
    grab_retry: Option<Instant>,
    focused: bool,
    interp: InterpolatedCar,
    dynamic: Vec<DynamicObject>,
    /// Opponents drawn this frame that carry a name tag: tag anchor (car lifted by 1 m) and the name or medal msgid.
    tag_sources: Vec<name_tag::Source>,
    /// Entries of `dynamic` that form the own best-run ghost (`SceneRenderer::set_ghost_glass`).
    ghost_glass: std::ops::Range<usize>,
    too_close: ghost::TooClose,
    /// Entries of `dynamic` that belong to any ghost car (`SceneRenderer::set_ghost_cars`).
    ghost_cars: std::ops::Range<usize>,
    /// Entries of `dynamic` that are half a car in a portal.
    cuts: portal_view::Cuts,
    cmd_scratch: Vec<tmf_scene::Input>,
    title_last: (String, Instant),
    shot_request: Option<PathBuf>,
    shot_jobs: Vec<JoinHandle<Result<PathBuf, String>>>,
    /// Replays of races with game modes that are being written.
    mod_saves: Vec<JoinHandle<()>>,
    time_shot_done: bool,
    /// Since when a table of a cup or a match is up.
    table_since: Option<Instant>,
    /// The player just got points for something.
    praised: bool,
    /// Next half second of the default intro to shoot (`TMF_INTROSHOT`).
    intro_shot_next: u32,
    profile: FrameProfile,
    last_end: Instant,
    fps_window: FpsWindow,
    frame_log: FrameLog,
    /// Race frames only: from the menu `frame_log` also holds menu frames (144 FPS cap) and loading frames.
    race_log: FrameLog,
    /// `TMF_FRAMELOG=<file>`: per-frame CSV (time, phases, tick, alpha) written at the end of the run.
    frame_log_path: Option<PathBuf>,
    /// Longest frame since a finished bake began to be swapped in, and whether it is in; not in the frame log, which
    /// leaves out the loading screen.
    swap_worst: Option<(Duration, bool)>,
    last_frame: Instant,
    started: Option<Instant>,
    frames: u64,
    title_stats: (f64, f64),
    last_sim: Option<SimThread>,
    cursor_visible: Option<bool>,
    /// Original menus (`--ui original`, default); `None` = egui menus only.
    menu: Option<menu::MenuFront>,
    /// An egui page opened from the original menus is shown (until egui returns to its main menu).
    menu_fallback: bool,
    /// Menu sounds; opened once the menus are loaded, never in automated runs.
    ui_sounds: Option<tmf_audio::UiSounds>,
    ui_sounds_tried: bool,
    /// Device `ui_sounds` was opened on; a change in the settings reopens the stream.
    ui_sounds_device: Option<String>,
    menu_music: Option<tmf_audio::MusicSource>,
    /// Music of the current race: environment pack and seed (hash of the track), chosen once.
    race_music_for: Option<(&'static str, u64)>,
    /// Track file of the race being loaded (its own music reference is read from it).
    race_track: Option<PathBuf>,
    /// The output device list was read for the open settings page.
    devices_read: bool,
    race_music: Option<Option<tmf_audio::MusicSource>>,
    /// The player's own race songs.
    own_music: tmf_audio::music::OwnMusic,
    /// The running hot seat match (its race is the current race).
    hotseat: Option<hotseat::HotSeat>,
    /// The network session.
    net: Option<net_play::NetPlay>,
    /// Opponents beyond the first for the race being loaded.
    pending_ghosts: Vec<GhostSource>,
    /// Every ghost the loading race starts with (the opponent list marks them).
    race_ghosts: Vec<GhostSource>,
    /// Files dropped on the window since the last pass of the loop.
    dropped: Vec<PathBuf>,
    /// Line in the middle of the race display, for a few seconds.
    hud_message: Option<(&'static str, Instant)>,
    /// A TMX page link being downloaded (`tmxlink.rs`).
    link_job: Option<tmxlink::LinkJob>,
    /// Why a link failed before the menus were up; shown once they are.
    link_note: Option<tmxlink::Failure>,
    /// Control is held (Ctrl+V in the menu).
    ctrl_held: bool,
    /// The interface key hides the race HUD.
    hud_hidden: bool,
    replay_after_finish: bool,
    /// The medal screen is up first; the end-race replay starts when the result bar opens behind it (`DialogChallengeResult`
    /// switches to the replay when it opens).
    replay_with_result: bool,
    /// Race camera of the replay controls' camera switch (1..=3, as the number keys).
    replay_cam: u8,
    /// The running track editor; the client window is hidden meanwhile.
    editor: Option<std::process::Child>,
    /// Workshop or track editor while one of its tracks is driven.
    parked: Option<workshop_run::Parked>,
    /// Solo > Puzzle in the embedded editor: the puzzle's rules and record, fed with the editor's finishes.
    puzzle_rules: Option<RaceRules>,
    /// The running video export (`render-bench --video`); the menu shows its progress.
    video: Option<VideoJob>,
    /// Presented frames after the menus were ready and `--menu-script` was done (`--frames`).
    menu_frames: u64,
    menu_cursor: [f32; 2],
    /// On the panels of a server.
    clicks: server_panels::Clicks,
    exit: bool,
    error_reported: bool,
    failed: bool,
    /// Pack name of the loading track's environment (picks the loading picture).
    load_env: &'static str,
    /// Shown fill of the loading bar, 0..=1.
    load_bar: f32,
    /// The loading screen is done and waits for a key ("Press any key"); `load_ack` = it came.
    load_ready: bool,
    load_ack: bool,
    /// Start of the current load, for the time to the countdown.
    load_started: Option<Instant>,
    /// Countdown start, until the last texture is in (log only).
    late_check: Option<Instant>,
    /// Always-on performance record of the running race (`livelog`), its identity, start and pending marks.
    live: Option<livelog::LiveLog>,
    live_key: usize,
    live_t0: Instant,
    live_marks: u32,
    /// The player was told that a new look is being prepared.
    look_told: bool,
    live_menu_state: u8,
    /// Microseconds the previous frame spent after presenting (see `FrameSample::tail`).
    last_tail: u32,
    /// Take the swapchain image before sampling the frame's state (`TMF_ACQUIRE=late` restores the old order).
    early_acquire: bool,
    /// Split screen for the next load (`--split`, the split screen setup page) and for the race being loaded/driven.
    split_next: Option<split::Setup>,
    /// Modes picked for the next race of a single player.
    solo_extra: tmf_modes::options::RaceModes,
    /// The race about to load is one of a campaign, and so is the running one.
    campaign_next: Option<campaigns::Race>,
    campaign: Option<campaigns::Race>,
    split_setup: Option<split::Setup>,
    modes_page: modes_page::ModesPage,
    split_cup: split_cup::SplitCup,
    /// Lap count set by the split screen's game mode for the race being loaded.
    split_laps: Option<u32>,
    /// Native plugins (`plugin_host.rs`); inert without installed packages.
    plugins: plugin_host::PluginHost,
    plugin_script: Option<plugin_script::PluginScript>,
    photo: photo::Photo,
    /// Files handed over by later `/singleinst` starts.
    instance: Option<tmf_shell::instance::Listener>,
}

impl App {
    fn new(args: Args, settings: Settings, settings_path: Option<PathBuf>) -> App {
        let t_app0 = Instant::now();
        let automated = args.automated();
        let packs = packs::find(args.packs.as_deref());
        let pack_set = session::start_packs(packs.clone().filter(|_| !args.mock));
        let textures = session::start_textures(packs.clone().filter(|_| !args.mock));
        session::start_lightmap_index(packs.as_deref().filter(|_| !args.mock));
        let settings_base = settings.clone();
        let mut ui = UiState { settings, ..Default::default() };
        ui.screen = menu_screen(args.menu.as_deref());
        // Automated runs never touch the user's records (as with the settings).
        let mut profiles = profiles::OfflineProfiles::open(
            tmf_paths::data_dir().filter(|_| !args.automated() || profiles::scratch_profiles()).map(|d| d.join("profiles")),
            tmf_paths::data_dir(),
            &tmf_ui::colorcode::strip(&ui.settings.profile.nickname),
        );
        if !args.automated() && profiles.load(&profiles.active()).is_none() {
            if profiles.is_fresh() && ui.settings.profile.skins.is_empty() {
                ui.settings.profile.skins = profile_vehicles::random_skins(packs.as_deref(), true);
            }
            let _ = profiles.save(&profiles.active(), &ui.settings.profile);
        }
        let records = RecordStore::new(profiles.records_dir(&profiles.active()));
        #[cfg(feature = "mods")]
        catalog::give_tracks(&ui.settings.addons, tmf_paths::data_dir().filter(|_| !args.automated() || ui.settings.addons.any()).as_deref());
        let mut catalog = Catalog::start(packs.clone(), records.clone());
        let original_scores = active_original_scores(&profiles);
        catalog.set_original_scores(original_scores.as_ref());
        ui.tracks = catalog.tracks.clone();
        ui.tracks_version = catalog.version;
        let preferred_cam = start_view(&args, &ui.settings);
        let mut camera = Camera::new();
        camera.set_mode(preferred_cam);
        // Direct runs (`--replay`, `--track`) load the original menus too: race HUD, race menu and result come
        // from them. Only `--ui modern` (developer switch) keeps the egui pages.
        let play_stats = play_stats::StatsStore::open(profiles.stats_file(&profiles.active()));
        let menu = args.original_menus().then(|| {
            let lang = tmf_ui::lang::selected(packs.as_deref().map(tmf_paths::game_dir_of).as_deref());
            let mut m = menu::MenuFront::start(packs.clone(), lang, args.menu_script.as_deref(), args.automated());
            m.play_stats = play_stats.stats.clone();
            m.original_scores = original_scores.clone();
            m.set_profiles(profile_rows(&profiles), profile_index(&profiles));
            let direct = args.replay.is_some() || args.live || args.menu_script.is_some() || args.menu.is_some();
            // With a single profile the original takes it without a list (docs/referenz-original.md section 4).
            if std::env::var_os("TMF_PROFILE_CHOICE").is_some() || !args.automated() && !direct && profiles.list().len() > 1 {
                m.ask_profile_first();
            }
            let (edition, accounts) = profiles::original_accounts(packs.as_deref(), &profiles.list());
            // `TMF_FORCE_NATIONS=1` only ever lowers the edition (layout checks of the Nations menus).
            let edition = if std::env::var_os("TMF_FORCE_NATIONS").is_some() {
                tmf_account::Entitlement::from_parts(tmf_account::InstallKind::Free, None)
            } else {
                edition
            };
            m.set_entitlement(edition);
            m.set_rumble(original_options::OriginalOptions::path().filter(|_| !args.automated()).map_or(1.0, |p| original_options::OriginalOptions::load(&p).rumble));
            if !args.automated() {
                m.set_profile_suggestions(profiles::import_suggestions(&tmf_paths::user_dirs_for(packs.as_deref()), &profiles.list()));
                m.set_accounts(profiles::account_logins(&accounts));
            }
            m
        });
        let app = App {
            packs,
            pack_set,
            textures,
            catalog,
            gfx: None,
            #[cfg(feature = "fv")]
            garage: None,
            phase: Phase::Menu,
            ui,
            original_options: original_options::OriginalOptions::path().filter(|_| !automated).map(|p| original_options::OriginalOptions::load(&p)).unwrap_or_default(),
            settings_seen: settings_path.as_deref().and_then(Settings::stamp),
            settings_path,
            settings_base,
            applied: None,
            camera,
            preferred_cam,
            keys: KeyState::default(),
            applied_controls: None,
            records,
            play_stats,
            profiles: Box::new(profiles),
            pad: Pad::new(),
            ui_pad: tmf_ui::gamepad::GamepadPump::new(),
            sicht: sicht::Sicht::default(),
            diff: InputDiff::default(),
            respawn_latched: false,
            grabbed: false,
            free_look: false,
            grab_state: camera::GrabState::new(true),
            grab_retry: None,
            focused: true,
            interp: InterpolatedCar::default(),
            dynamic: Vec::new(),
            tag_sources: Vec::new(),
            ghost_glass: 0..0,
            too_close: Default::default(),
            ghost_cars: 0..0,
            cuts: Vec::new(),
            cmd_scratch: Vec::new(),
            title_last: (String::new(), Instant::now()),
            shot_request: None,
            shot_jobs: Vec::new(),
            mod_saves: Vec::new(),
            time_shot_done: false,
            table_since: None,
            praised: false,
            intro_shot_next: 0,
            profile: FrameProfile::default(),
            last_end: Instant::now(),
            fps_window: FpsWindow::new(Duration::from_millis(500)),
            frame_log: FrameLog::default(),
            race_log: FrameLog::default(),
            frame_log_path: std::env::var_os("TMF_FRAMELOG").map(PathBuf::from),
            swap_worst: None,
            last_frame: Instant::now(),
            started: None,
            frames: 0,
            title_stats: (0.0, 0.0),
            last_sim: None,
            cursor_visible: None,
            menu,
            menu_fallback: false,
            ui_sounds: None,
            ui_sounds_tried: false,
            ui_sounds_device: None,
            menu_music: None,
            race_music_for: None,
            race_track: None,
            devices_read: false,
            race_music: None,
            own_music: tmf_audio::music::OwnMusic::new(tmf_paths::shared_dir().map(|d| d.join("Music"))),
            editor: None,
            parked: None,
            puzzle_rules: None,
            video: None,
            replay_cam: 1,
            hotseat: None,
            net: None,
            pending_ghosts: Vec::new(),
            race_ghosts: Vec::new(),
            dropped: Vec::new(),
            hud_message: None,
            link_job: None,
            link_note: None,
            ctrl_held: false,
            hud_hidden: false,
            replay_after_finish: false,
            replay_with_result: false,
            menu_frames: 0,
            menu_cursor: [-1.0, -1.0],
            clicks: server_panels::Clicks::default(),
            exit: false,
            error_reported: false,
            failed: false,
            load_env: "Stadium",
            load_bar: 0.0,
            load_ready: false,
            load_ack: false,
            load_started: None,
            late_check: None,
            live: None,
            live_key: 0,
            live_t0: Instant::now(),
            live_marks: 0,
            look_told: false,
            live_menu_state: 0,
            last_tail: 0,
            early_acquire: !std::env::var("TMF_ACQUIRE").is_ok_and(|v| v == "late"),
            split_next: None,
            solo_extra: Default::default(),
            campaign_next: None,
            campaign: None,
            split_setup: None,
            modes_page: Default::default(),
            split_cup: split_cup::SplitCup::default(),
            split_laps: None,
            plugins: plugin_host::PluginHost::default(),
            plugin_script: None,
            photo: photo::Photo::default(),
            instance: None,
            args,
        };
        if session::load_timing_enabled() {
            println!("[load-timing] App::new: {:.1} ms", t_app0.elapsed().as_secs_f64() * 1e3);
        }
        app
    }

    // ------------------------------------------------------------------ loading

    /// Starts a menu race with these ghosts: the first is loaded with the track, the others once it is running
    /// (opponents and the own best run, up to `MAX_GHOSTS + 1`).
    fn start_with_ghosts(&mut self, track: TrackRequest, ghosts: Vec<GhostSource>) {
        self.load_with_ghosts(track, ghosts, true);
    }

    /// `ghost` and, where the race is recorded, the own best run: a track started from outside is a race like any other.
    fn with_own_run(&self, req: &TrackRequest, ghost: Option<GhostSource>) -> Vec<GhostSource> {
        let solo = req.record && self.hotseat.is_none() && sim_factory::effective_mode(req) == Mode::Live;
        let own = req.path.as_deref().filter(|p| solo && sim_factory::is_challenge(p)).and_then(|p| self.catalog.own_best_for(p));
        ghost::with_own_best(ghost.into_iter().collect(), own)
    }

    fn load_with_ghosts(&mut self, track: TrackRequest, ghosts: Vec<GhostSource>, from_menu: bool) {
        let mut ghosts = ghosts.into_iter();
        let first = ghosts.next();
        self.start_load(track, first, from_menu);
        self.pending_ghosts = ghosts.take(opponents::MAX_GHOSTS).collect();
        self.race_ghosts.extend(self.pending_ghosts.iter().cloned());
    }

    /// Swaps the opponents of the running race and starts it over; the own best run stays (it is not an opponent).
    fn swap_ghosts(&mut self, el: &ActiveEventLoop, list: &[GhostSource]) {
        let own_path = match &self.phase {
            Phase::Race(r) => r.track_path.as_deref().and_then(|p| self.catalog.own_best_for(p)),
            _ => None,
        };
        let opponents: Vec<Ghost> = list
            .iter()
            .filter(|s| !s.own && !(s.nth == 0 && own_path.as_ref() == Some(&s.path)))
            .take(opponents::MAX_GHOSTS)
            .filter_map(|s| Ghost::load(s).inspect_err(|e| eprintln!("Ghost not loaded: {e}")).ok())
            .collect();
        let started = if let Phase::Race(race) = &mut self.phase {
            let old = race.ghost.take().into_iter().chain(std::mem::take(&mut race.extra_ghosts));
            let own = old.into_iter().find(|g| g.own);
            let mut all = opponents.into_iter().chain(own);
            race.ghost = all.next();
            race.extra_ghosts = all.collect();
            race.begin_sent
        } else {
            false
        };
        // The race menu is gone and takes its pause screen with it (the original
        // hands over to the main loop): without this the egui pause page showed up behind the closed dialog.
        self.handle_actions(el, vec![UiAction::Resume]);
        // A race under way starts over so that the ghosts begin with the car.
        if started {
            self.restart_race();
        }
    }

    /// Races on a replay's track against it and those of `paths` driven on the same one.
    fn play_against(&mut self, paths: Vec<PathBuf>) {
        let files: Vec<_> = paths.iter().map(|p| (p.clone(), self.catalog.replay_info(p))).collect();
        let mut fit = match files.iter().find_map(|(_, r)| r.clone()) {
            Some((uid, _)) => opponents::on_track(files, &uid),
            None => Vec::new(),
        };
        if fit.is_empty() {
            // The loader says what is wrong with it.
            fit.extend(paths.into_iter().take(1));
        }
        let Some(first) = fit.first().cloned() else { return };
        println!("Racing against {} replays", fit.len());
        // Against one replay only that one runs along, as in the original.
        let own = if fit.len() > 1 || self.ui.settings.game.own_splits { self.catalog.own_best_for(&first) } else { None };
        let ghosts = ghost::with_own_best(fit.into_iter().map(GhostSource::from).collect(), own);
        self.hotseat = None;
        let req = TrackRequest {
            path: Some(first),
            mode: Some(Mode::Live),
            packs: self.packs.clone(),
            mock: self.args.mock,
            autopilot: false,
            record: !self.args.mock && !self.args.automated(),
            match_run: false,
        };
        self.start_with_ghosts(req, ghosts);
    }

    /// Replays dropped on the window: more opponents of the running solo race, else a race against them.
    fn take_dropped(&mut self, el: &ActiveEventLoop) {
        let files: Vec<PathBuf> = std::mem::take(&mut self.dropped).into_iter().filter(|p| is_replay(p)).collect();
        if files.is_empty() || self.net.is_some() || self.hotseat.is_some() {
            return;
        }
        if self.original_menu_active() {
            self.play_against(files);
            return;
        }
        let track = match &self.phase {
            Phase::Race(r) if r.mode == Mode::Live && r.split.is_none() && r.kart.is_none() && !r.watching => r.track_path.clone(),
            _ => None,
        };
        let Some(uid) = track.and_then(|p| self.catalog.uid_of(&p)) else { return };
        let files = files.into_iter().map(|p| (p.clone(), self.catalog.replay_info(&p))).collect();
        let new = opponents::on_track(files, &uid);
        if new.is_empty() {
            self.hud_message = Some(("This replay belongs to another track.", Instant::now()));
            return;
        }
        let running = self.menu.as_ref().map(|m| m.active_ghosts().to_vec()).unwrap_or_default();
        // The new ones first: they are wanted when the field is full.
        let mut list: Vec<GhostSource> = new.into_iter().map(GhostSource::from).collect();
        for g in running {
            if !g.own && !list.contains(&g) {
                list.push(g);
            }
        }
        list.truncate(opponents::MAX_GHOSTS);
        println!("Racing against {} ghosts", list.len());
        if let Some(m) = self.menu.as_mut() {
            m.set_active_ghosts(list.clone());
        }
        self.swap_ghosts(el, &list);
    }

    fn start_load(&mut self, mut track: TrackRequest, ghost: Option<GhostSource>, from_menu: bool) {
        // Any track but the session's ends the session.
        if self.net.as_mut().is_some_and(|n| !n.loads(track.path.as_deref())) {
            self.net = None;
        }
        // Loaded again out of the race itself (other opponents) it stays one of the campaign.
        let again = matches!(self.phase, Phase::Race(_)) && sim_factory::effective_mode(&track) == Mode::Live;
        let again = self.campaign.take().filter(|c| again && track.path.as_ref() == Some(&c.track));
        self.leave_race();
        track3d::begin_load(track.path.as_deref());
        let solo = std::mem::take(&mut self.solo_extra);
        let mut chosen = self.split_next.as_ref().map_or(solo, |s| s.extra.clone());
        let play = self.split_next.as_ref().map_or(tmf_mp::game::Play::Alone, |s| s.mode.mode.play());
        self.campaign = self.campaign_next.take().or(again);
        if let Some(m) = self.menu.as_mut() {
            m.set_campaign_race(self.campaign.clone());
        }
        let (mut wanted, mut gates) = experiment::of_track(track.path.as_deref());
        if let Some(c) = &self.campaign {
            wanted.extend(c.modes().filter_map(|m| tmf_modes::objects::MODES.into_iter().find(|n| *n == m)));
            chosen = c.play.clone();
        }
        let show = mod_play::begin(track.path.as_deref().filter(|_| sim_factory::effective_mode(&track) == Mode::Replay));
        if let Some(s) = &show {
            gates = course::watch(&s.run.course).portals().to_vec();
            wanted = s.modes.modes.iter().map(String::as_str).collect();
            chosen = tmf_modes::options::RaceModes { options: s.modes.options.clone(), ..Default::default() };
        }
        // A server decides for everybody, with what the track needs already in it.
        let announced = self.net.as_ref().map(net_play::NetPlay::announced_modes);
        let (wanted, chosen): (Vec<&str>, _) = match &announced {
            Some(a) => {
                let track = wanted.into_iter().filter(|m| !tmf_mp::game::Modes::NAMES.contains(m));
                (a.modes.iter().map(String::as_str).chain(track).collect(), tmf_modes::options::RaceModes { options: a.options.clone(), ..Default::default() })
            }
            None => (wanted, chosen),
        };
        experiment::begin_race(&self.ui.settings.addons, &wanted, &chosen, play);
        let keys = match sim_factory::effective_mode(&track) {
            Mode::Live => modes::keys_to_show(self.split_next.as_ref().map_or(&[], |s| &s.devices), self.keys.map(), &self.pad),
            Mode::Replay => Vec::new(),
        };
        if let Some(m) = self.menu.as_mut() {
            m.load_keys = keys;
        }
        self.sicht.track_portals(&gates);
        track.record &= !experiment::any() && self.campaign.is_none();
        self.pending_ghosts.clear();
        self.race_ghosts = ghost.iter().cloned().collect();
        sim_factory::RECORDING_MUTED.store(false, Ordering::Release);
        self.apply_tries();
        let path = track.path.clone();
        let name = track3d::title().map(|(name, _)| name);
        let name = name.unwrap_or_else(|| race_rules::track_display_name(path.as_deref(), path.as_deref().and_then(|p| self.catalog.track_name(p))));
        let env = path.as_deref().and_then(|p| self.catalog.environment(p)).unwrap_or(tmf_ui::Environment::Stadium);
        let sound_env = sound::wanted(&self.ui.settings.audio, tmf_devwin::is_agent_run(), self.args.no_audio || self.args.automated())
            .then(|| packs::pack_name(env));
        let detail = match (&ghost, sim_factory::effective_mode(&track)) {
            (_, Mode::Replay) => "Loading replay (track, car model, cameras)".to_string(),
            // Not the ghost's file name: autosaves carry the login.
            (Some(_), Mode::Live) => "Loading track (with ghost)".to_string(),
            (None, Mode::Live) => "Loading track (car model, cameras)".to_string(),
        };
        self.ui.loading = Some(LoadingInfo { track_name: name.clone(), detail, error: None });
        self.ui.current_track_name = name;
        self.load_env = path.as_deref().and_then(packs::track_environment).unwrap_or_else(|| packs::pack_name(env));
        self.load_bar = 0.0;
        self.load_started = Some(Instant::now());
        self.ui.screen = Screen::Loading;
        // Automated runs stay reproducible: no bake unless TMF_BAKE opts in.
        let bake = !self.args.automated() || std::env::var_os("TMF_BAKE").is_some();
        self.race_music_for = Some((packs::pack_name(env), music_seed(path.as_deref())));
        self.race_track = path.clone();
        self.race_music = None;
        let sound_device = self.ui.settings.audio.device.clone();
        let mut skins = chosen_skins(&self.ui.settings.profile, self.profiles.load(&self.profiles.active()));
        let mut custom_car_models = self.ui.settings.profile.custom_car_models;
        let fx_quality = (!self.args.mock).then(|| match self.ui.settings.graphics.car_particles {
            tmf_ui::settings::Quality::Off => None,
            tmf_ui::settings::Quality::Low => Some(tmf_fx::Quality::Low),
            tmf_ui::settings::Quality::Medium => Some(tmf_fx::Quality::Medium),
            tmf_ui::settings::Quality::High => Some(tmf_fx::Quality::High),
        }).flatten();
        self.split_setup = self.split_next.take().filter(|_| sim_factory::effective_mode(&track) == Mode::Live);
        self.modes_page.asked(self.split_setup.as_ref());
        modes::prepare(&mut self.split_setup);
        self.split_cup.begin(self.split_setup.as_ref(), track.path.as_deref());
        let extra_players = self.split_setup.as_ref().map_or(0, |s| s.players() - 1);
        // Split screen: every player drives the car choice of their seat's profile, player 1 included.
        let automated = self.args.automated();
        let mut split_cars = self.split_setup.as_ref().map(|s| split::match_cars(&s.names, self.profiles.as_ref(), &self.ui.settings.profile, automated)).unwrap_or_default();
        // Hot seat: the original changes to the profile of the player whose turn it is (references `nacht-2212/hs-16a`).
        if let Some(h) = self.hotseat.as_ref().filter(|_| extra_players == 0) {
            split_cars = split::match_cars(&h.players, self.profiles.as_ref(), &self.ui.settings.profile, automated);
        }
        if !split_cars.is_empty() {
            let p1 = split_cars.remove(0);
            (skins, custom_car_models) = (p1.skins, p1.custom_car_models);
        }
        // A game mode may set another lap count than the track's: the simulations open a copy of the file with it.
        self.split_laps = None;
        let mut physics_file = None;
        let mode_laps = match &self.split_setup {
            Some(s) => track.path.as_deref().and_then(|p| track3d::track_info(p).or_else(|| race_rules::track_info(p))).and_then(|t| s.mode.forced_laps(&t)),
            None => self.net.as_ref().and_then(|n| n.laps),
        };
        if !track3d::set_laps(track.path.as_deref(), mode_laps)
            && let (Some(n), Some(p)) = (mode_laps, track.path.as_deref())
        {
            match laps::track_with_laps(p, n) {
                Ok(f) => {
                    self.split_laps = Some(n);
                    physics_file = Some(f);
                    // Another race than the track's: no autosave.
                    track.record = false;
                }
                Err(e) => eprintln!("The track keeps its own lap count: {e}"),
            }
        }
        let replay = sim_factory::effective_mode(&track) == Mode::Replay;
        let loader = Loader::spawn(LoadRequest {
            attempts: self.kept_attempts(&track),
            extra_players,
            physics_file,
            split_cars,
            track,
            ghost,
            sound_env,
            sound_device,
            textures: self.textures.clone(),
            packs: self.pack_set.clone(),
            skins,
            custom_car_models,
            bake,
            fx_quality,
        });
        self.phase = Phase::Loading { loader, from_menu, track_path: path, replay };
    }

    /// Whose attempts are kept in the race with others that is loaded.
    fn kept_attempts(&self, track: &TrackRequest) -> Vec<sim_factory::Attempts> {
        let kept = !self.args.automated() || sim_factory::record_automated_run(&self.args);
        if cfg!(feature = "mods") || !kept || track.record || track.mock || self.parked.is_some() || sim_factory::effective_mode(track) != Mode::Live {
            return Vec::new();
        }
        match &self.split_setup {
            Some(s) => (0..s.players()).map(|k| sim_factory::Attempts { seat: Some(k), name: s.names.get(k).cloned().unwrap_or_default() }).collect(),
            None if self.net.is_some() => vec![Default::default()],
            None => Vec::new(),
        }
    }

    fn poll_loading(&mut self) {
        let Phase::Loading { loader, from_menu, track_path, replay } = &mut self.phase else { return };
        let Some(result) = loader.try_take() else { return };
        let (from_menu, track_path, replay) = (*from_menu, track_path.clone(), *replay);
        match result {
            Ok(loaded) => self.begin_race(loaded, from_menu, track_path),
            Err(e) => {
                eprintln!("Track could not be loaded: {e}");
                if self.args.direct() && self.args.automated() {
                    self.failed = true;
                    self.exit = true;
                }
                self.load_ack = false;
                // The original has one message for every reason; what is wrong with own blocks stays on our page.
                if !tmf_track3d::pieces::tells_of_own_blocks(&e) && !self.menu_fallback && self.parked.is_none() && self.menu.as_ref().is_some_and(|m| m.raced) {
                    self.leave_track();
                    self.tell_not_loaded(replay);
                    return;
                }
                if let Some(l) = self.ui.loading.as_mut() {
                    l.error = Some(e);
                }
                self.phase = Phase::Menu;
                self.ui.screen = Screen::Loading;
            }
        }
    }

    fn tell_not_loaded(&mut self, replay: bool) {
        if let (Phase::Menu, Some(m)) = (&self.phase, self.menu.as_mut()) {
            m.show_note(menu::not_loaded(replay), &self.catalog);
        }
    }

    /// The loading screen goes and the race screen takes over.
    fn show_race(&mut self, map_name: String) {
        if self.ui.loading.as_ref().is_some_and(|l| !l.track_name.is_empty()) {
            self.ui.current_track_name = self.ui.loading.take().map(|l| l.track_name).unwrap_or_default();
        } else {
            self.ui.current_track_name = map_name;
        }
        self.ui.loading = None;
        self.ui.screen = Screen::Race;
    }

    /// Ends the wait after the GPU upload once everything that belongs to the picture is in
    /// (textures, lightmap), or the limit is over.
    fn update_settle(&mut self) {
        if let (Some(t), Some(gfx)) = (self.late_check, self.gfx.as_ref())
            && (gfx.scene.textures_pending() == 0 || !matches!(self.phase, Phase::Race(_)))
        {
            println!("Textures complete {:.2} s after the countdown start", t.elapsed().as_secs_f64());
            self.late_check = None;
        }
        let bar_full = self.load_bar >= 0.985;
        let (Phase::Race(race), Some(gfx))= (&mut self.phase, self.gfx.as_ref()) else { return };
        let Some(s) = race.settle.as_mut() else { return };
        let pending = gfx.scene.textures_pending();
        s.pending_max = s.pending_max.max(pending);
        // An upgrade bake (higher quality than the game's atlas) runs behind the shown picture: nobody waits for it.
        let baking = race.bake.as_ref().is_some_and(|b| !b.job.upgrade);
        // The bar fills before the screen goes, so it never flashes by half empty.
        s.quiet = if pending == 0 && !baking && bar_full && !gfx.scene.look_pending() { s.quiet + 1 } else { 0 };
        let limit = if baking { SETTLE_BAKE_LIMIT } else { SETTLE_TEXTURE_LIMIT };
        // Once settled, the wait for "press a key" is not a timeout.
        let settled = s.quiet >= SETTLE_QUIET_FRAMES;
        let timed_out = !settled && s.started.elapsed() > limit;
        if !settled && !timed_out {
            return;
        }
        if timed_out && !self.load_ready {
            eprintln!("Note: loading aborted after {:.0} s ({pending} textures pending, lightmap bake {})", s.started.elapsed().as_secs_f64(), if baking { "running" } else { "done" });
        }
        if self.load_wait_key() && !self.load_ack {
            self.load_ready = true;
            return;
        }
        self.load_ready = false;
        self.load_ack = false;
        let Phase::Race(race) = &mut self.phase else { return };
        let Some(s) = race.settle.take() else { return };
        println!(
            "Loading screen: {:.2} s after the GPU upload ({} textures loaded later, {} frames)",
            s.started.elapsed().as_secs_f64(),
            s.pending_max,
            s.frames
        );
        self.show_race(s.map_name);
    }

    fn begin_race(&mut self, loaded: Loaded, from_menu: bool, track_path: Option<PathBuf>) {
        let t_begin0 = Instant::now();
        let (loaded, track_path, track3d_laps) = track3d::detach(loaded, track_path);
        if track3d_laps.is_some() {
            self.split_laps = track3d_laps;
            self.pending_ghosts.clear();
        }
        let named: Vec<_> = course::current().objects.grid().collect();
        let split_on = self.split_setup.is_some() && !loaded.extra_sims.is_empty();
        let from_editor = self.editor_drive();
        let triggers = loaded.extras.as_ref().map_or(&[][..], |e| &e.triggers);
        let (first_sim, extra_sims, mut game_mode) = if let Some(n) = self.net.as_mut() {
            let (sim, m) = n.wrap(loaded.sim, &loaded.scene, triggers, track_path.as_deref());
            n.set_modes(m);
            (sim, Vec::new(), None)
        } else {
            let first = match from_editor.and_then(|d| d.from) {
                Some(spot) => start_grid::from_spot(loaded.sim, &loaded.scene, &spot),
                None => loaded.sim,
            };
            let (first_sim, extra_sims) = start_grid::line_up(first, loaded.extra_sims, &loaded.scene, &named, self.split_cup.grid());
            let gates = modes::gates(extra_sims.len() + 1);
            let (first_sim, extra_sims) = collision::join(first_sim, extra_sims, &gates);
            // The best times on a 3D track driven alone are without items.
            let who = if split_on {
                modes::Players::Several
            } else if self.hotseat.is_none() && loaded.mode == Mode::Live && !track3d::running() {
                modes::Players::One
            } else {
                modes::Players::Other
            };
            modes::attach(first_sim, extra_sims, &gates, who, track_path.as_deref(), &loaded.scene, triggers, self.args.automated())
        };
        let alone = self.net.is_none() && self.hotseat.is_none() && !split_on && from_editor.is_none();
        let (first_sim, kart) = kart_time::watch(first_sim, alone, self.records.dir());
        self.live_marks |= livelog::mark::LOADING;
        let Some(gfx) = self.gfx.as_mut() else { return };
        for w in &loaded.warnings {
            eprintln!("Note: {w}");
        }
        let mode = loaded.mode;
        course::loaded(&loaded.scene);
        let t = Instant::now();
        gfx.scene.set_block_skins(loaded.skins.clone());
        gfx.planned_uvs = loaded.bake.as_ref().and_then(|b| b.uvs.clone());
        let (gpu, lightmap_error) = gfx.load_track(
            &loaded.scene,
            loaded.extras.as_ref(),
            loaded.lightmap.as_ref(),
            loaded.mood.as_ref(),
            loaded.textures.clone(),
            loaded.car.as_ref(),
        );
        let t_gpu_load = t.elapsed();
        self.camera.water = Arc::new(gfx.scene.water().clone());
        println!("{}", loaded.mood_note);
        let t_fx0 = Instant::now();
        let mut fx = loaded.fx;
        if let Some(f) = fx.as_mut() {
            f.preload(&mut gfx.scene);
            println!("Particles: emitter table {}", if f.from_file { "from the game" } else { "built in" });
        }
        let t_fx = t_fx0.elapsed();
        match lightmap_error {
            Some(e) => eprintln!("Lightmap not uploaded ({e}), neutral light"),
            None => println!("{}", loaded.lightmap_note),
        }
        println!("{}", loaded.lightmap_info);
        println!(
            "Track '{}': {} instances ({} triangles) | car model {} | ghost {} | {} | {:?} | MSAA {}x | loading {:.2} s ({}) + GPU {:.0} ms",
            loaded.scene.map_name,
            gfx.scene.scene_instances,
            gfx.scene.scene_triangles,
            gpu.car.as_ref().map_or_else(|| "missing (ellipsoids)".to_string(), |c| format!("{} parts", c.part_count())),
            // Automated runs' logs never carry player names.
            loaded.ghost.as_ref().filter(|_| mode == Mode::Live).map_or("off", |g| if self.args.automated() { "on" } else { g.player.as_str() }),
            gfx.adapter_info,
            gfx.present_mode(),
            gfx.msaa_samples(),
            loaded.load_time.as_secs_f64(),
            loaded.steps.iter().map(|(n, d)| format!("{n} {:.2}", d.as_secs_f64())).collect::<Vec<_>>().join(", "),
            t.elapsed().as_secs_f64() * 1e3,
        );
        println!("{}", gfx.effective_note());
        let best_before = track_path
            .as_deref()
            .and_then(|p| self.catalog.track_entry(p))
            .and_then(|t| t.best_time_ms)
            .or_else(|| own_ghost_time(loaded.ghost.as_ref().map(|g| (g.own, g.finish_ms()))))
            .or_else(|| kart.as_ref()?.best_ms());
        // A viewed replay has no countdown (the original skips it in replay game modes) and loops.
        let cfg = if mode == Mode::Replay {
            let end = mod_play::current(track_path.as_deref()).map(|s| s.end_ms());
            SimConfig { countdown: Duration::ZERO, wait_for_begin: true, loop_at_ms: end.or_else(|| track_path.as_deref().and_then(replay_loop_end_ms)) }
        } else {
            let at_once = from_editor.is_some_and(|d| !d.validate);
            SimConfig { countdown: if at_once { Duration::ZERO } else { self.args.countdown_duration() }, wait_for_begin: true, loop_at_ms: None }
        };
        // Only what was driven in the campaign counts there.
        let mut rules = match &self.campaign {
            // Of a track that is being built nothing is kept.
            _ if from_editor.is_some() => RaceRules::load(track_path.as_deref(), RecordStore::disabled(), None),
            Some(c) => RaceRules::load(track_path.as_deref(), campaigns::records(&self.records, &c.campaign), None),
            None => RaceRules::load(track_path.as_deref(), self.records.clone(), best_before),
        };
        let track_info = track3d::race_info().unwrap_or_else(|| rules.track_info());
        if let Some(n) = self.split_laps.take() {
            rules.force_laps(n);
        }
        if let Some(ms) = kart.as_ref().and_then(kart_time::Keeper::best_ms) {
            rules.know(ms);
        }
        let medal_start = tmf_ui::Medal::from(rules.best().1) as u8;
        // Clips change what automated runs show: they play there only on request (`TMF_MEDIA`).
        let media_on = if self.args.automated() { std::env::var_os("TMF_MEDIA").is_some() } else { std::env::var_os("TMF_NO_MEDIA").is_none() };
        let t_media0 = Instant::now();
        let media = track_path
            .as_deref()
            .filter(|_| media_on && !self.args.mock)
            .and_then(|p| media::MediaRun::load(p, match mode {
                Mode::Replay => media::Scope::Replay,
                Mode::Live if split_on => media::Scope::View,
                Mode::Live if self.net.is_some() => media::Scope::Server,
                Mode::Live => media::Scope::Race,
            }));
        let media = media.map(|mut m| {
            if from_editor.is_none_or(|d| d.validate) {
                m.start();
            }
            m
        });
        let t_media = t_media0.elapsed();
        let horn = self.ui.settings.profile.horn.clone();
        let t_audio0 = Instant::now();
        let audio = loaded.audio.map(|mut e| {
            if let (Some(m), Some(p)) = (&media, self.packs.as_deref()) {
                m.prepare_audio(&mut e, p);
            }
            if let Some(p) = self.packs.as_deref().filter(|_| !horn.is_empty()) {
                match horn_bytes(&tmf_paths::game_dir_of(p), &horn).map(|b| e.set_custom_horn(&b)) {
                    Some(Ok(())) => {}
                    Some(Err(err)) => eprintln!("Horn {horn}: {err}"),
                    None => eprintln!("Horn {horn}: file not found"),
                }
            }
            e
        });
        let t_audio = t_audio0.elapsed();
        let t_sim0 = Instant::now();
        let show = mod_play::current(track_path.as_deref()).filter(|_| mode == Mode::Replay);
        let sim = match &show {
            Some(s) => {
                self.sicht.watch(self.load_env, s.jumps.clone());
                first_sim
            }
            None => self.sicht.begin(self.load_env, &loaded.scene, first_sim),
        };
        if let Some(n) = &self.net {
            self.sicht.online(n.me());
        }
        if let Some(g) = &mut game_mode {
            g.set_portals(&self.sicht.shared());
        }
        let played = show.map(|s| {
            let modes = modes::watch(s.run.players.len(), s.raced(), track_path.as_deref(), &loaded.scene);
            Box::new(mod_play::Played::new(s, modes, self.sicht.shared()))
        });
        #[cfg(feature = "mods")]
        let (tape, tries) = {
            let taped = experiment::any() && mode == Mode::Live && self.net.is_none() && self.hotseat.is_none() && !track3d::running() && !self.args.mock;
            let names: Vec<String> = self.split_setup.as_ref().filter(|_| split_on).map_or_else(|| vec![String::new()], |s| (0..s.players()).map(|k| s.names.get(k).cloned().unwrap_or_default()).collect());
            // Football is no race, and of a track that is being built nothing is kept.
            let kept = (!self.args.automated() || sim_factory::record_automated_run(&self.args)) && from_editor.is_none() && !experiment::on("football");
            let rules_now = self.net.as_ref().map_or(game_mode.as_ref(), |n| n.modes.as_ref()).map(modes::Modes::rules);
            let tape_of = |names: Vec<String>, single: Option<mod_tape::Single>| {
                let about = mod_tape::About {
                    names,
                    modes: experiment::running(),
                    course: course::current().to_string(),
                    track: track_path.clone(),
                    packs: self.packs.clone(),
                    tries: kept.then(mod_tape::Keep::default),
                    single,
                };
                mod_tape::Tape::new(about, modes::portal::on().then(|| self.sicht.shared()), rules_now.clone())
            };
            let tape = taped.then(|| tape_of(names.clone(), None));
            let others = (split_on || self.net.is_some()) && kept && mode == Mode::Live && !track3d::running() && !self.args.mock;
            let tries: Vec<_> = match &self.net {
                _ if !others => Vec::new(),
                Some(n) => vec![tape_of(names, Some(mod_tape::Single { player: n.me().into(), seat: None }))],
                None => names.into_iter().enumerate().map(|(k, name)| tape_of(vec![name], Some(mod_tape::Single { player: k, seat: Some(k) }))).collect(),
            };
            (tape, tries)
        };
        #[cfg(not(feature = "mods"))]
        let (tape, tries): (Option<Arc<mod_tape::Tape>>, Vec<Arc<mod_tape::Tape>>) = Default::default();
        let sim = tape.iter().chain(tries.first()).fold(sim, |sim, t| mod_tape::wrap(t, 0, sim, self.sicht.me.jumps()));
        let sim = match SimThread::spawn_with_rules(sim, cfg, rules.rules.clone()) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("{e}");
                self.failed = true;
                self.ui.loading = Some(LoadingInfo { error: Some(e), ..self.ui.loading.clone().unwrap_or_default() });
                self.phase = Phase::Menu;
                return;
            }
        };
        let view = SimView::new(&sim.shared);
        let ghost = loaded.ghost.filter(|_| mode == Mode::Live).or_else(|| kart.as_ref()?.ghost());
        let extra_ghosts: Vec<Ghost> = std::mem::take(&mut self.pending_ghosts)
            .iter()
            .filter(|_| mode == Mode::Live)
            .filter_map(|p| Ghost::load(p).inspect_err(|e| eprintln!("Ghost not loaded: {e}")).ok())
            .collect();
        if !extra_ghosts.is_empty() {
            println!("More ghosts: {}", extra_ghosts.len());
        }
        #[cfg(feature = "fv")]
        let own_login = self.packs.as_deref().and_then(player::login);
        #[cfg(not(feature = "fv"))]
        let own_login: Option<String> = None;
        let author = track_path.as_deref().map(|p| race_hud::track_author(p, own_login.as_deref())).unwrap_or_default();
        let map_name = loaded.scene.map_name.clone();
        let bake = loaded.bake.map(|job| {
            println!("Lightmap: own bake runs in the background");
            Box::new(PendingBake {
                job,
                upload: None,
                scene: loaded.scene,
                extras: loaded.extras,
                mood: loaded.mood,
                textures: loaded.textures,
                car: loaded.car,
                skins: loaded.skins,
            })
        });
        if let Some(m) = self.menu.as_mut() {
            let solo = (mode == Mode::Live && self.hotseat.is_none()).then_some(track_path.as_deref()).flatten();
            m.set_race_track(solo, &self.catalog);
            m.for_editor = from_editor.is_some();
            m.set_active_ghosts(self.race_ghosts.clone());
            m.mod_run = tape.as_ref().map(|_| tmf_ui::colorcode::strip(&map_name));
        }
        let horns = match &played {
            Some(p) => p.show.horns(),
            None => track_path.as_deref().filter(|_| mode == Mode::Replay).map(replay_horns).unwrap_or_default(),
        };
        let normal = mode == Mode::Live && self.net.is_none() && self.hotseat.is_none() && self.campaign.is_none() && !split_on && !track3d::running() && from_editor.is_none() && course::counts();
        let tries_uid = rules.uid.clone().filter(|_| normal && !self.args.mock);
        self.phase = Phase::Race(Box::new(Race {
            sim,
            view,
            mode,
            gpu,
            ghost,
            extra_ghosts,
            new_own: None,
            kart,
            sound: audio.map(Sound::new),
            outcome: loaded.outcome,
            best_before,
            rules,
            run_outcome: None,
            run_id: 0,
            frames: 0,
            begin_sent: false,
            go_flash_until: None,
            author,
            hud_feed: race_hud::HudFeed::default(),
            finished_at: None,
            watching: false,
            podium: false,
            fx,
            speed: 1.0,
            bake,
            was_counting: false,
            paused: false,
            from_menu,
            stat_track: tmf_ui::colorcode::strip(&map_name),
            tries_uid,
            track_info,
            stat_ms: 0,
            // The statistics are of solo play.
            stat_done: mode != Mode::Live || track3d::running() || self.net.is_some() || from_editor.is_some(),
            medal_start,
            track_path: track_path.clone(),
            rewarded_run: None,
            media,
            horns,
            horn_checked_ms: 0,
            tape,
            tries,
            played,
            ghost_models: loaded.ghost_cars,
            stock_car: loaded.stock_car,
            settle: std::env::var_os("TMF_SETTLE")
                .is_none_or(|v| v != "0")
                .then(|| Settle { started: Instant::now(), frames: 0, quiet: 0, pending_max: 0, map_name: map_name.clone() }),
            lightmap_info: loaded.lightmap_info,
            split: None,
            modes: None,
        }));
        if split_on && let Some(setup) = self.split_setup.clone() {
            self.start_split(setup, extra_sims, cfg);
            if let Phase::Race(r) = &mut self.phase && let Some(m) = r.split.as_mut() {
                m.modes = game_mode;
            }
        } else if let Phase::Race(r) = &mut self.phase {
            r.modes = game_mode;
        }
        self.register_meshes();
        if mode == Mode::Live && !track3d::running() && self.net.is_none() && from_editor.is_none() {
            self.play_stats.race_started();
        }
        if matches!(&self.phase, Phase::Race(r) if r.settle.is_none()) {
            self.show_race(map_name);
        }
        self.ui.race = RaceHud::default();
        self.keys.release_all();
        self.diff.resync();
        self.camera.replay_view = None;
        self.replay_cam = 1;
        self.camera.set_mode(self.preferred_cam);
        self.camera.reset_free_camera();
        self.camera.snap_chase();
        // The intro clip of the track replaces the default drive; replays and automated runs show neither.
        let track_intro = matches!(&self.phase, Phase::Race(r) if r.media.as_ref().is_some_and(media::MediaRun::intro_active));
        let intro_on = if self.args.automated() { std::env::var_os("TMF_INTRO").is_some() } else { std::env::var_os("TMF_NO_INTRO").is_none() };
        if mode == Mode::Live && intro_on && !track_intro && from_editor.is_none_or(|d| d.validate) && self.hotseat.is_none() && self.net.is_none() && !split_on && !self.args.mock {
            self.camera.arm_default_intro();
        } else {
            self.camera.cancel_default_intro();
        }
        if let Some(pos) = self.args.camera_at {
            let pos = Vec3::from_array(pos);
            let target = self.args.look.map_or(pos + Vec3::Z, Vec3::from_array);
            self.camera.look_at(pos, target);
        }
        if session::load_timing_enabled() {
            println!(
                "[load-timing] begin_race: total {:.1} ms | gfx.load_track {:.1} ms | fx {:.1} ms | media {:.1} ms | audio_prep {:.1} ms | sim_thread {:.1} ms",
                t_begin0.elapsed().as_secs_f64() * 1e3,
                t_gpu_load.as_secs_f64() * 1e3,
                t_fx.as_secs_f64() * 1e3,
                t_media.as_secs_f64() * 1e3,
                t_audio.as_secs_f64() * 1e3,
                t_sim0.elapsed().as_secs_f64() * 1e3,
            );
        }
        self.time_shot_done = false;
        self.intro_shot_next = 0;
    }

    /// Brings back what `Gfx::load_track` dropped, see [`race_meshes`].
    fn register_meshes(&mut self) {
        let (Phase::Race(race), Some(gfx)) = (&mut self.phase, self.gfx.as_mut()) else { return };
        let slot_players = self.hotseat.is_some() || race.played.is_some();
        let holders = race_meshes::Holders {
            gpu: &mut race.gpu,
            models: &race.ghost_models,
            slot_players,
            modes: race.modes.as_mut(),
            split: race.split.as_deref_mut(),
            played: race.played.as_deref_mut(),
            net: self.net.as_mut(),
            split_cup: &mut self.split_cup,
            sicht: &mut self.sicht,
        };
        race_meshes::register(holders, &mut gfx.scene);
    }

    /// Players 2..N of a split-screen race: their simulations start with player 1's countdown (`Cmd::Begin`).
    fn start_split(&mut self, setup: split::Setup, sims: Vec<Box<dyn tmf_scene::Simulation>>, cfg: SimConfig) {
        let (Phase::Race(race), Some(gfx)) = (&mut self.phase, self.gfx.as_mut()) else { return };
        if !gfx.enable_split() {
            eprintln!("Split screen: the window surface cannot take copies here; one player only");
            return;
        }
        let preferred = if self.preferred_cam == CamMode::Free { CamMode::Chase } else { self.preferred_cam };
        let mut riders = Vec::new();
        for (k, sim) in sims.into_iter().enumerate() {
            let device = setup.devices.get(k + 1).copied().unwrap_or(split::Device::Keyboard);
            let model = race.ghost_models.get(k).and_then(Option::as_ref).filter(|m| split::has_body(m));
            let fx = race.fx.as_ref().map(|f| f.sibling(0x7f4a_7c15 ^ (k as u64 + 1), model));
            let (sim, sight) = self.sicht.player(sim, k + 1);
            let sim = match &race.tape {
                Some(t) => mod_tape::wrap(t, k + 1, sim, sight.jumps()),
                None => sim,
            };
            let sim = match race.tries.get(k + 1) {
                Some(t) => mod_tape::wrap(t, 0, sim, sight.jumps()),
                None => sim,
            };
            match SimThread::spawn_with_rules(sim, cfg, race.rules.rules.clone()) {
                Ok(st) => {
                    let mut r = split::Rider::new(device, st, None, preferred, fx);
                    r.camera.water = self.camera.water.clone();
                    r.sight = sight;
                    r.clips = race.media.clone();
                    riders.push(r);
                }
                Err(e) => eprintln!("Split screen player {}: {e}", k + 2),
            }
        }
        let pads = self.pad.device_ids();
        println!(
            "Split screen: {} players, {:?}, input {}",
            riders.len() + 1,
            setup.layout,
            setup.devices.iter().map(|d| d.label(&pads)).collect::<Vec<_>>().join(", ")
        );
        race.split = Some(Box::new(split::Match::new(setup, riders, race.track_info)));
    }

    fn split_active(&self) -> bool {
        matches!(&self.phase, Phase::Race(r) if r.split.is_some())
    }

    /// The free camera of a split-screen race while it is on screen.
    fn split_spectator(&mut self) -> Option<&mut Camera> {
        match &mut self.phase {
            Phase::Race(r) => r.split.as_mut().filter(|m| m.spectator_shown()).map(|m| &mut m.spectator),
            _ => None,
        }
    }

    /// The free camera the mouse turns and zooms.
    fn flown_camera(&mut self) -> Option<&mut Camera> {
        if self.camera.mode == CamMode::Free { Some(&mut self.camera) } else { self.split_spectator() }
    }

    /// Split screen: sends players 2..N their inputs and returns player 1's (controls, give-up press, camera press as of
    /// `split::pad_edges`).
    fn split_inputs(&mut self) -> Option<(input::Controls, bool, Option<Option<CamMode>>)> {
        let blocked = self.driving_blocked();
        if let Some(n) = &self.net {
            n.item_pad(&self.keys, &mut self.pad, blocked);
        }
        let Phase::Race(race) = &mut self.phase else { return None };
        if let Some(m) = &race.modes {
            m.solo_pad(&self.keys, &mut self.pad, blocked);
        }
        let m = race.split.as_mut()?;
        let live = race.mode == Mode::Live && !race.watching;
        m.mode_inputs(&self.keys, &mut self.pad, blocked);
        for k in 1..=m.riders.len() {
            let (give_up, cam) = split::pad_edges(m.riders[k - 1].device, &mut self.pad);
            if give_up && !blocked {
                m.give_up(k);
            }
            let out = m.mode.out(k);
            let r = &mut m.riders[k - 1];
            if let Some(view) = cam.filter(|_| !blocked && !std::mem::take(&mut m.spectator_full)) {
                match view {
                    Some(v) => r.set_cam(v),
                    None => r.camera_next(),
                }
            }
            let c = if blocked || out { input::Controls::default() } else { split::controls(r.device, &self.keys, &mut self.pad, m.spectator_full) };
            let c = m.modes.as_ref().map_or(c, |g| g.driven(k, c));
            if r.send_controls(c, live) {
                m.give_up(k);
            }
        }
        let d = m.setup.devices.first().copied().unwrap_or(split::Device::Keyboard);
        let (give_up, cam) = split::pad_edges(d, &mut self.pad);
        let give_up = give_up && !blocked && m.give_up(0);
        let cam = cam.filter(|_| !blocked && !std::mem::take(&mut m.spectator_full));
        let c = if blocked || m.mode.out(0) { input::Controls::default() } else { split::controls(d, &self.keys, &mut self.pad, m.spectator_full) };
        let c = m.modes.as_ref().map_or(c, |g| g.driven(0, c));
        Some((c, give_up, cam))
    }

    /// Split screen: a key of a keyboard player acts for that player only; `false` without split screen.
    fn split_key(&mut self, code: KeyCode, pressed: bool, repeat: bool) -> bool {
        let Phase::Race(race) = &mut self.phase else { return false };
        let Some(m) = race.split.as_mut() else { return false };
        let devices = m.setup.devices.clone();
        if let Some(g) = m.modes.as_ref().filter(|_| pressed && !repeat) {
            g.key(code, &devices, self.keys.map());
        }
        let mut restart_p1 = false;
        let mut cam_p1: Option<Option<CamMode>> = None;
        // Camera 7 fills the frame with the free camera; any other camera key brings the players' views back.
        let view = |a| match a {
            Action::Camera(n) => camera::view_for_key(n),
            Action::FreeCamera => Some(CamMode::Free),
            _ => None,
        };
        let taken = split::half_key(&devices, code, self.keys.map()) || modes::is_mode_key(code, &devices, self.keys.map());
        let view = self.keys.map().actions(code).find_map(view).filter(|_| !taken);
        let camera_key = |a: PlayerAction| a == PlayerAction::CameraNext || split::view_of(a).is_some();
        let next = devices.iter().any(|d| split::key_role(*d, code, self.keys.map()).is_some_and(camera_key))
            || devices.contains(&split::Device::Keyboard) && self.keys.map().actions(code).any(|a| a == Action::CameraNext);
        let leaves = m.spectator_full && (next || view.is_some_and(|v| v != CamMode::Free));
        if pressed && !repeat && (leaves || view == Some(CamMode::Free)) {
            m.spectator_full = !leaves;
        } else if pressed && !repeat {
            let full = devices.iter().position(|d| *d == split::Device::Keyboard).filter(|_| !split::half_key(&devices, code, self.keys.map()));
            for (k, d) in devices.iter().enumerate() {
                let role = split::key_role(*d, code, self.keys.map()).or_else(|| {
                    (full == Some(k))
                        .then(|| {
                            self.keys.map().actions(code).find_map(|a| match a {
                                Action::GiveUp => Some(PlayerAction::Restart),
                                Action::CameraNext => Some(PlayerAction::CameraNext),
                                _ => None,
                            })
                        })
                        .flatten()
                });
                let numbered = (full == Some(k))
                    .then(|| self.keys.map().actions(code).find_map(|a| if let Action::Camera(n) = a { camera::view_for_key(n) } else { None }))
                    .flatten()
                    .filter(|v| *v != CamMode::Free)
                    .or_else(|| role.and_then(split::view_of).and_then(camera::view_for_key));
                match (k, role) {
                    (0, Some(PlayerAction::Restart)) => restart_p1 = m.give_up(0),
                    (0, Some(PlayerAction::CameraNext)) => cam_p1 = Some(None),
                    (0, _) if numbered.is_some() => cam_p1 = Some(numbered),
                    (_, Some(PlayerAction::Restart)) => {
                        m.give_up(k);
                    }
                    (_, Some(PlayerAction::CameraNext)) => m.riders[k - 1].camera_next(),
                    (_, _) => {
                        if let Some(v) = numbered {
                            m.riders[k - 1].set_cam(v);
                        }
                    }
                }
            }
            if !taken {
                for a in self.keys.map().actions(code).collect::<Vec<_>>() {
                    match a {
                        Action::SwitchInterface => self.hud_hidden = !self.hud_hidden,
                        Action::ToggleVsync => {
                            let mut st = self.ui.settings.clone();
                            st.graphics.vsync = !st.graphics.vsync;
                            self.ui.settings = st;
                        }
                        _ => {}
                    }
                }
            }
        }
        if restart_p1 {
            self.restart_race();
        }
        match cam_p1 {
            Some(Some(v)) => self.set_cam_mode(v),
            Some(None) => {
                let next = camera::next_view(self.camera.mode, |c| self.race_cam_available(c));
                self.set_cam_mode(next);
            }
            None => {}
        }
        self.send_inputs();
        true
    }

    /// Split screen: all players start again together (pause menu "Restart", scoreboard "Revenge").
    fn restart_split(&mut self) {
        // A race that is in the table of a cup is not driven again.
        if let Phase::Race(race) = &mut self.phase
            && let Some(m) = race.split.as_mut().filter(|_| !self.split_cup.waiting())
        {
            if let Some(t) = &race.tape {
                t.begin_new();
            }
            m.restart_all();
            race.finished_at = None;
        }
    }

    /// Loads a track for a split-screen match started from the menu.
    fn load_split(&mut self, path: &Path, setup: split::Setup) {
        self.hotseat = None;
        let Some(path) = track3d::file_for(path) else {
            eprintln!("Split screen: the game's track that gives a 3D track its sky and car is missing");
            self.campaign_next = None;
            return;
        };
        let req = TrackRequest { path: Some(path), mode: Some(Mode::Live), packs: self.packs.clone(), mock: self.args.mock, autopilot: false, record: false, match_run: false };
        self.split_next = Some(setup);
        self.start_load(req, None, true);
    }

    /// Counts the run under way: leaving the race or the game ends it.
    fn count_open_run(&mut self) {
        if let Phase::Race(race) = &mut self.phase
            && !std::mem::replace(&mut race.stat_done, true)
        {
            self.play_stats.run_ended(&race.stat_track, race.tries_uid.as_deref(), race.stat_ms, false);
        }
    }

    fn leave_race(&mut self) {
        self.modes_page.forget();
        self.count_open_run();
        let old = std::mem::replace(&mut self.phase, Phase::Menu);
        if let Phase::Race(mut race) = old {
            if let Some(m) = race.split.as_mut() {
                m.stop();
            }
            self.save_play_stats();
            if race.run_outcome.as_ref().is_some_and(|o| o.autosaved.is_some()) {
                self.catalog.rescan();
            }
            race.sim.stop();
            self.last_sim = Some(race.sim);
            if let Some(m) = self.menu.as_mut() {
                m.race_left(&self.catalog);
            }
        }
        if let Some(g) = self.gfx.as_mut() {
            fx::ClientFx::clear(&mut g.scene);
            g.unload_track();
        }
        self.want_grab(false);
    }

    // ------------------------------------------------------------------ input

    /// Sets what the active camera asks of the cursor and applies it for the current window focus.
    fn want_grab(&mut self, wanted: bool) {
        self.grab_state.set_wanted(wanted);
        self.apply_grab();
    }

    fn apply_grab(&mut self) {
        let grab = self.grab_state.active();
        self.set_grab(grab);
    }

    fn set_grab(&mut self, grab: bool) {
        let Some(w) = self.gfx.as_ref().map(|g| g.window.clone()) else { return };
        if grab {
            let ok = w.set_cursor_grab(CursorGrabMode::Confined).is_ok() || w.set_cursor_grab(CursorGrabMode::Locked).is_ok();
            self.grabbed = ok;
            // The game's pointer stays visible in the free camera, also while it turns with the right button
            // (observed in the original; which state of the exe's `ShowCursor` analysis of the original executable the camera uses is
            // not decoded).
            w.set_cursor_visible(!self.sicht.captured);
        } else {
            let _ = w.set_cursor_grab(CursorGrabMode::None);
            w.set_cursor_visible(true);
            self.grabbed = false;
        }
        self.cursor_visible = None;
    }

    fn race_cam_available(&self, c: RaceCamera) -> bool {
        c == camera::CAM3_INTERNAL || self.interp.cams[cam_index(c)].is_some()
    }

    fn set_cam_mode(&mut self, mode: CamMode) {
        let mode = match mode {
            CamMode::Race(c) if !self.race_cam_available(c) => CamMode::Chase,
            m => m,
        };
        if mode != CamMode::Free {
            self.preferred_cam = mode;
        }
        self.camera.set_mode(mode);
        if mode == CamMode::Chase {
            self.camera.snap_chase();
        }
        self.want_grab(mode == CamMode::Free);
    }

    fn on_race_key(&mut self, code: KeyCode, pressed: bool, repeat: bool) {
        self.keys.set(code, pressed);
        if pressed && !repeat && self.ui.screen == Screen::Race && !self.race_menu_active() {
            if let Some(n) = &self.net {
                n.item_key(code, self.keys.map());
            }
            if let Phase::Race(r) = &self.phase
                && let Some(m) = &r.modes
            {
                m.solo_key(code, self.keys.map());
            }
            self.portal_key(code);
        }
        if self.split_key(code, pressed, repeat) {
            return;
        }
        if !pressed && self.keys.map().actions(code).any(|a| a == Action::Horn) {
            sim_factory::HORN_HELD.store(false, Ordering::Release);
        }
        // Send driving input immediately: waiting for the next frame costs 16 ms with vsync.
        self.send_inputs();
        if !pressed || repeat {
            return;
        }
        let actions: Vec<Action> = self.keys.map().actions(code).collect();
        if actions.is_empty() && matches!(code, KeyCode::Comma | KeyCode::Period) {
            self.seek_replay(if code == KeyCode::Comma { -5 } else { 5 });
        }
        // A key the free camera flies with is the camera's (its analysis of the original executable reports it handled), so its
        // other actions (e.g. S = Save replay next to the WASD flight) stay quiet.
        let camera_key = self.camera.mode == CamMode::Free && actions.iter().any(|a| input::flies(*a));
        for action in actions {
            if !camera_key || input::flies(action) {
                self.race_action(action);
            }
        }
    }

    fn race_action(&mut self, action: Action) {
        match action {
            Action::Screenshot => self.shot_request = Some(screenshot::key_path()),
            Action::Horn => self.honk(),
            Action::GiveUp => self.restart_race(),
            Action::SaveReplay => {
                if let Some(m) = self.menu.as_mut().filter(|m| m.ready() && m.error.is_none()) {
                    m.key_save_replay();
                }
            }
            Action::Camera(n) => {
                if let Some(view) = camera::view_for_key(n) {
                    self.set_cam_mode(view);
                }
            }
            Action::CameraNext => self.camera_next(),
            Action::ToggleGhost => {
                let p = &mut self.ui.settings.profile;
                p.show_ghosts = !p.show_ghosts;
                self.save_active_profile();
            }
            Action::ToggleOpponents => {
                let g = &mut self.ui.settings.game;
                g.opponents = !g.opponents;
                self.save_settings();
            }
            Action::Chat | Action::ToggleChat | Action::VoteYes | Action::VoteNo => self.talk_key(action),
            Action::SwitchInterface => self.hud_hidden = !self.hud_hidden,
            Action::TogglePanels if self.net.is_some() => self.toggle_server_panels(),
            Action::FreeCamera => self.set_cam_mode(CamMode::Free),
            Action::ToggleVsync => {
                let mut s = self.ui.settings.clone();
                s.graphics.vsync = !s.graphics.vsync;
                self.ui.settings = s;
            }
            Action::ToggleMouseGrab => {
                let g = !self.grab_state.wanted();
                self.want_grab(g);
            }
            _ => {}
        }
    }

    fn camera_next(&mut self) {
        let next = camera::next_view(self.camera.mode, |c| self.race_cam_available(c));
        self.set_cam_mode(next);
    }

    /// Horn: only while driving, on the key-down edge.
    fn honk(&mut self) {
        if let Phase::Race(race) = &mut self.phase
            && race.mode == Mode::Live
            && !race.watching
            && let Some(s) = race.sound.as_mut()
        {
            s.horn();
            sim_factory::HORN_HELD.store(true, Ordering::Release);
            sim_factory::HORN_PRESSES.fetch_add(1, Ordering::AcqRel);
        }
    }

    /// Result screen: plays the run just driven again on the running simulation (its inputs, no countdown).
    fn play_run_again(&mut self) {
        let Phase::Race(race) = &mut self.phase else { return };
        race.watching = true;
        plugin_host::remember_run_replay(race.run_outcome.as_ref().map(|o| o.replay.as_slice()));
        sim_factory::RECORDING_MUTED.store(true, Ordering::Release);
        race.paused = false;
        race.sim.send(Cmd::PlayRun);
        if let Some(f) = race.fx.as_mut() {
            f.reset();
        }
        self.diff.resync();
        self.camera.snap_chase();
    }

    /// The player's restart (key, menu, plugin).
    fn restart_race(&mut self) {
        if self.hotseat_allows_restart() && self.net_allows_restart() {
            self.restart_run();
        }
    }

    fn restart_run(&mut self) {
        self.restart_with(Cmd::Restart);
    }

    /// `cmd`: `Restart` or `StartAt`.
    fn restart_with(&mut self, cmd: Cmd) {
        let Phase::Race(race) = &mut self.phase else { return };
        race.watching = false;
        sim_factory::RECORDING_MUTED.store(false, Ordering::Release);
        race.sim.send(cmd);
        race.paused = false;
        if let Some(f) = race.fx.as_mut() {
            f.reset();
        }
        self.diff.resync();
        self.camera.snap_chase();
        self.camera.cancel_default_intro();
        self.send_inputs();
    }

    /// Sends only changes (no key repeat); `true` if anything was sent.
    fn send_inputs(&mut self) -> bool {
        self.pad.poll();
        if let Some(n) = self.net.as_mut().filter(|n| n.is_idle())
            && self.pad.any_down()
        {
            n.touched();
        }
        // Split screen: each player only from its own device; the merged pad's presses are dropped.
        let split = self.split_inputs();
        let (give_up, camera_press) = match split {
            Some((_, g, c)) => {
                let _ = (self.pad.take_give_up(), self.pad.take_camera(), self.pad.take_view(), self.pad.take_horn());
                (g, c)
            }
            None => {
                let view = self.pad.take_view().and_then(camera::view_for_key);
                (self.pad.take_give_up(), self.pad.take_camera().then_some(None).or(view.map(Some)))
            }
        };
        // A dialog over the race (result, medals) takes the inputs: the original passes on no restart.
        if give_up && !self.driving_blocked() {
            self.restart_race();
        }
        let plugin_menu = self.plugins.menu_takes_input();
        if self.pad.take_horn() && !plugin_menu {
            self.honk();
            // Pad buttons only report the press: the release is recorded one tick later.
            sim_factory::HORN_HELD.store(false, Ordering::Release);
        }
        if let Some(view) = camera_press.filter(|_| !plugin_menu && self.ui.screen == Screen::Race && matches!(self.phase, Phase::Race(_))) {
            match view {
                Some(v) => self.set_cam_mode(v),
                None => self.camera_next(),
            }
        }
        self.keys.set_pad_flight(self.pad.flight());
        for action in self.pad.take_listed() {
            let shared = split.is_none() || matches!(action, Action::SwitchInterface | Action::Screenshot);
            if shared && !self.driving_blocked() && matches!(self.phase, Phase::Race(_)) {
                self.race_action(action);
            }
        }
        let Phase::Race(race) = &self.phase else { return false };
        let free = self.camera.mode == CamMode::Free;
        // After the finish the car rolls on without input, as in the original.
        let mut controls = if race.mode == Mode::Live && race.view.curr.snap.race_completed {
            input::Controls::default()
        } else if let Some((c, _, _)) = split {
            c
        } else if plugin_menu {
            input::Controls::default()
        } else {
            let c = self.keys.controls(free, &self.pad.state);
            self.net.as_ref().and_then(|n| n.modes.as_ref()).or(race.modes.as_ref()).map_or(c, |g| g.driven(0, c))
        };
        if self.respawn_latched {
            self.respawn_latched = controls.respawn;
            controls.respawn = false;
        } else if controls.respawn
            && !self.diff.respawn_held()
            && race.mode == Mode::Live
            && !race.watching
            && race.view.race.hud.respawn_restarts()
        {
            self.respawn_latched = true;
            // In a split-screen mode with a single run the player is out instead.
            let again = match &mut self.phase {
                Phase::Race(r) => r.split.as_mut().is_none_or(|m| m.give_up(0)),
                _ => true,
            };
            if again {
                self.restart_race();
            }
            return true;
        }
        self.cmd_scratch.clear();
        self.diff.diff(controls, &mut self.cmd_scratch);
        let sent = !self.cmd_scratch.is_empty();
        for i in self.cmd_scratch.drain(..) {
            race.sim.send(Cmd::Input(i));
        }
        sent
    }

    fn release_driving(&mut self) {
        self.keys.release_all();
        self.send_inputs();
    }

    // ------------------------------------------------------------------ UI

    fn handle_actions(&mut self, el: &ActiveEventLoop, actions: Vec<UiAction>) {
        for a in actions {
            match a {
                UiAction::PlayTrack { path } => {
                    self.hotseat = None;
                    let ghosts = ghost::with_own_best(Vec::new(), self.catalog.own_best_for(&path));
                    let req = TrackRequest {
                        path: Some(path),
                        mode: Some(Mode::Live),
                        packs: self.packs.clone(),
                        mock: self.args.mock,
                        autopilot: false,
                        // Automated runs write no autosaves (like records and settings).
                        record: !self.args.mock && !self.args.automated(),
                        match_run: false,
                    };
                    self.start_with_ghosts(req, ghosts);
                }
                UiAction::WatchReplay { path } => {
                    self.hotseat = None;
                    let req = TrackRequest {
                        path: Some(path),
                        mode: Some(Mode::Replay),
                        packs: self.packs.clone(),
                        mock: self.args.mock,
                        autopilot: self.args.mock,
                        record: false,
                        match_run: false,
                    };
                    self.start_load(req, None, true);
                }
                UiAction::RequestReplays { track } => {
                    self.ui.replays = self.catalog.replays_for(&track);
                    if self.args.automated() {
                        for (i, r) in self.ui.replays.iter_mut().enumerate() {
                            r.player = format!("Player {}", i + 1);
                        }
                    }
                    self.ui.replays_track = Some(track);
                }
                UiAction::ApplySettings(s) => {
                    self.ui.settings = *s;
                    self.apply_controls();
                }
                UiAction::SaveSettings => self.save_settings(),
                UiAction::OpenPause if self.photo_leave() => {}
                // Manual of the editor: "press 'Esc' to return to the construction menu"; only a real race has the menu.
                UiAction::OpenPause if self.editor_drive().is_some_and(|d| !d.validate) => self.leave_track(),
                UiAction::OpenPause => {
                    // A network race goes on behind the menu.
                    if let Phase::Race(race) = &mut self.phase
                        && self.net.is_none()
                    {
                        race.sim.send(Cmd::Pause(true));
                        race.paused = true;
                        if let Some(m) = &race.split {
                            m.send_all(|| Cmd::Pause(true));
                        }
                    }
                    self.release_driving();
                    self.set_grab(false);
                    self.ui.screen = Screen::Pause;
                    if let Some(m) = self.menu.as_mut().filter(|m| m.ready() && m.error.is_none()) {
                        if self.hotseat.is_some() {
                            m.open_hotseat_menu();
                        } else if let Some(n) = &self.net {
                            m.open_net_menu(n.race_menu());
                        } else {
                            m.open_race_menu(self.ui.settings.game.save_tries);
                        }
                    }
                }
                UiAction::Resume => {
                    if let Phase::Race(race) = &mut self.phase
                        && self.net.is_none()
                    {
                        race.sim.send(Cmd::Pause(false));
                        race.paused = false;
                        if let Some(m) = &race.split {
                            m.send_all(|| Cmd::Pause(false));
                        }
                    }
                    self.ui.screen = Screen::Race;
                }
                UiAction::Restart => {
                    // First: it begins a new recording, which every player's restart belongs to.
                    self.restart_split();
                    self.restart_race();
                    self.ui.screen = Screen::Race;
                }
                UiAction::LeaveTrack => self.leave_track(),
                UiAction::Quit => self.finish(el),
            }
        }
    }

    /// Back from a race to the page it was started from.
    fn leave_track(&mut self) {
        let back = match &self.phase {
            Phase::Race(r) => r.from_menu,
            Phase::Loading { from_menu, .. } => *from_menu,
            Phase::Menu | Phase::Editor(_) | Phase::Workshop(_) => true,
        };
        self.leave_race();
        self.hotseat = None;
        // A session of the menu goes on in its lobby.
        if self.net.as_mut().is_some_and(|n| !n.sit()) {
            self.net = None;
        }
        if let Some(m) = self.menu.as_mut() {
            m.close_race_menu();
        }
        self.ui.loading = None;
        let original = self.menu.as_mut().is_some_and(|m| std::mem::take(&mut m.raced)) && !self.menu_fallback;
        self.ui.screen = if back && !original { Screen::TrackSelect } else { Screen::MainMenu };
        self.back_to_parked();
    }

    // ------------------------------------------------------------------ original menus

    /// The original menus own the window (no track, no egui page open over them).
    /// The original loading screen while a track loads from the original menus (errors stay on
    /// the egui loading page).
    /// The original waits for a key after loading; scripted and automated runs never do
    /// (`TMF_LOADWAIT=0` switches it off).
    fn load_wait_key(&self) -> bool {
        !self.args.automated()
            && self.net.is_none()
            && self.editor_drive().is_none()
            && self.args.menu_script.is_none()
            && self.menu.as_ref().is_some_and(|m| m.error.is_none() && !self.menu_fallback)
            && std::env::var_os("TMF_LOADWAIT").is_none_or(|v| v != "0")
    }

    fn update_loading_menu(&mut self) -> bool {
        let want = self.loading_active()
            && !self.menu_fallback
            && self.ui.loading.as_ref().is_none_or(|l| l.error.is_none());
        let (env, bar) = (self.load_env, self.load_bar);
        let ready = self.load_ready;
        self.menu.as_mut().filter(|m| m.error.is_none()).is_some_and(|m| m.set_loading(want, env, bar, ready))
    }

    /// A track is loading: the loader thread runs or the scene still settles on the GPU.
    fn loading_active(&self) -> bool {
        match &self.phase {
            Phase::Loading { .. } => true,
            Phase::Race(r) => r.settle.is_some(),
            Phase::Menu | Phase::Editor(_) | Phase::Workshop(_) => false,
        }
    }

    /// Where the loading bar should be (0..=1): loader steps, GPU upload, textures, lightmap bake.
    fn load_target(&self) -> f32 {
        const LOADER: f32 = session::LOADER_PERMILLE as f32 / 1000.0;
        const UPLOAD: f32 = 0.1;
        match &self.phase {
            Phase::Loading { loader, .. } => LOADER * loader.progress(),
            Phase::Race(r) => match (&r.settle, &r.bake, self.gfx.as_ref()) {
                (Some(s), bake, Some(gfx)) => {
                    let done = if s.pending_max == 0 { 1.0 } else { 1.0 - gfx.scene.textures_pending() as f32 / s.pending_max as f32 };
                    let base = LOADER + UPLOAD;
                    match bake {
                        // The bake has no steps: its share fills the longer it runs.
                        Some(b) if !b.job.upgrade => {
                            let t = b.job.elapsed_secs() as f32;
                            base + 0.1 * done + 0.2 * t / (t + 12.0)
                        }
                        _ => base + (1.0 - base) * done,
                    }
                }
                _ => 1.0,
            },
            Phase::Menu | Phase::Editor(_) | Phase::Workshop(_) => 0.0,
        }
    }

    /// Eases the shown bar toward [`Self::load_target`]; inside a long loader step it creeps on
    /// so the bar does not look frozen (the physics step has no sub-steps).
    fn update_load_bar(&mut self, dt: f32) {
        if !self.loading_active() {
            return;
        }
        let target = self.load_target();
        let creep = if matches!(self.phase, Phase::Loading { .. }) { 0.12 } else { 0.0 };
        let goal = (target + creep).min(1.0);
        let rate = if self.load_bar < target { 10.0 } else { 0.25 };
        self.load_bar = (self.load_bar + (goal - self.load_bar) * (1.0 - (-rate * dt).exp())).clamp(0.0, 1.0);
    }

    /// The quick opponent choice after loading is open: the screen behind it stays black and the intro waits
    /// (as in the original: black background, the camera drive starts after closing).
    fn start_held(&self) -> bool {
        self.menu.as_ref().is_some_and(menu::MenuFront::holds_start)
    }

    fn original_menu_active(&self) -> bool {
        self.menu.as_ref().is_some_and(|m| m.error.is_none())
            && !self.menu_fallback
            && matches!(self.phase, Phase::Menu)
            && self.ui.screen == Screen::MainMenu
    }

    /// The original race menu or race result is open over the race (it replaces the egui pause
    /// page and finish panel).
    /// The settings about autosaves, for the recorder.
    fn apply_tries(&self) {
        let game = &self.ui.settings.game;
        sim_factory::KEEP_TRIES.store(if game.save_tries { game.keep_tries } else { 0 }, Ordering::Release);
        #[cfg(feature = "fv")]
        tmf_replay::recorder::BY_TRACK.store(game.sort_autosaves, Ordering::Release);
    }

    fn switch_tries(&mut self) {
        self.ui.settings.game.save_tries ^= true;
        self.apply_tries();
        self.save_settings();
    }

    fn race_menu_active(&self) -> bool {
        let Some(m) = self.menu.as_ref().filter(|m| m.error.is_none() && m.race_menu_open()) else { return false };
        race_dialog_takes_input(matches!(self.phase, Phase::Race(_)), self.ui.screen, m.race_overlay_open())
    }

    /// A menu has the inputs, none reaches a car.
    fn driving_blocked(&self) -> bool {
        self.ui.screen != Screen::Race || self.race_menu_active() || self.plugins.menu_takes_input()
    }

    /// Loads the menus in the background, runs the script, hands egui back to the original menus.
    fn poll_menu(&mut self, el: &ActiveEventLoop) {
        let mut pad = self.pad.take_nav();
        if self.plugins.menu_takes_input() {
            self.modes_page_nav(&std::mem::take(&mut pad));
        }
        if self.photo.hides_hud() {
            pad.clear();
        }
        let raw = self.pad.take_raw();
        let pad_present = self.pad.present();
        // Split screen setup: connected gamepads appear on the seats, a press on one without a seat joins it.
        let pads = self.pad.device_ids();
        let named = pads.iter().filter_map(|id| Some((*id, self.pad.pad_id(*id)?.clone()))).collect();
        let Some(m) = self.menu.as_mut() else { return };
        m.set_key_pads(named, &self.catalog);
        m.split_sync_pads(&pads, &self.catalog);
        let setup_open = m.split_setup_open();
        for id in pads {
            let pressed = self.pad.device(id).is_some_and(input::DevicePad::take_any);
            if pressed && setup_open && m.split_join(id, &self.catalog) {
                pad.clear();
            }
        }
        m.set_settings(&self.ui.settings);
        m.set_pad_present(pad_present);
        m.set_plugin_card(self.plugins.can_open_menu(), &self.catalog);
        // Without a game mode the main menu is the original's.
        #[cfg(feature = "mods")]
        let pages = self.ui.settings.interface.start_pages && self.ui.settings.addons.any();
        #[cfg(feature = "mods")]
        m.set_start_pages(pages, &self.catalog);
        if m.capturing_input() {
            pad.clear();
            for p in raw {
                let id = p.pad.and_then(|id| self.pad.pad_id(id)).map(|p| p.id.clone());
                let Some(m) = self.menu.as_mut().filter(|m| m.capturing_input()) else { break };
                let reqs = m.capture_input(tmf_ui::settings::BindDevice::Pad, id.as_deref(), &p.input, p.axis, &self.catalog);
                self.menu_requests(el, reqs);
            }
        }
        let Some(m) = self.menu.as_mut() else { return };
        let t = platform::timestamp();
        m.set_clock(&format!("{:02}:{:02}:{:02}", t[3], t[4], t[5]));
        m.poll(&self.catalog);
        m.tick();
        #[cfg(feature = "mods")]
        m.tick_start_pages(&self.catalog);
        if let Some(e) = m.error.take() {
            eprintln!("Original menus unavailable ({e}), egui menus");
            self.menu = None;
            return;
        }
        if m.script_failed {
            self.failed = true;
            self.exit = true;
        }
        if self.ui_sounds.is_some() && self.ui.settings.audio.device != self.ui_sounds_device {
            self.ui_sounds = None;
            self.ui_sounds_tried = false;
        }
        if !self.ui_sounds_tried && m.ready() {
            self.ui_sounds_tried = true;
            let off = self.args.no_audio || self.args.automated();
            if sound::wanted(&self.ui.settings.audio, tmf_devwin::is_agent_run(), off)
                && let Some(p) = m.packs()
            {
                let device = self.ui.settings.audio.device.clone();
                match tmf_audio::UiSounds::open_on(p, device.as_deref()) {
                    Ok(s) => {
                        // No logo/zoom jingles (`SonIntro1/2`) here: 94 to 99 % of their energy lies below 150 Hz and
                        // played alone, without the logo animation they belong to, they are a deep rumble under the music.
                        self.ui_sounds = Some(s);
                        self.ui_sounds_device = device;
                        self.menu_music = tmf_audio::music::menu_music(p);
                    }
                    Err(e) => eprintln!("Menu sounds: {e}"),
                }
            }
        }
        let sounds = m.take_sounds();
        let settings_open = self.ui.screen == Screen::Settings;
        if settings_open && !self.devices_read {
            self.ui.audio_devices = tmf_audio::output_devices();
        }
        self.devices_read = settings_open;
        // The loading screen stays up while the race settles; it keeps the menu music.
        let in_race = matches!(&self.phase, Phase::Race(r) if r.settle.is_none());
        let audible = self.focused && !self.gfx.as_ref().and_then(|g| g.window.is_minimized()).unwrap_or(false);
        if let Some(u) = self.ui_sounds.as_mut() {
            sound::apply_ui_volumes(u, &self.ui.settings.audio, audible);
            for s in sounds {
                u.play(s);
            }
            if let Some(set) = m.packs() {
                if in_race
                    && let Some(Some(playing)) = &self.race_music
                    && self.own_music.advance(playing, u.music())
                {
                    self.race_music = None;
                }
                // The pause keeps the race music; menus and loading screens use the menu music.
                let want = if in_race {
                    if self.race_music.is_none()
                        && let Some((env, seed)) = self.race_music_for
                    {
                        let custom = self.race_track.as_deref().and_then(track_music);
                        self.race_music = Some(sound::race_music(set, env, custom.as_deref(), &mut self.own_music, seed));
                    }
                    self.race_music.clone().flatten()
                } else {
                    self.menu_music.clone()
                };
                if let Some(src) = want
                    && let Err(e) = u.play_music(set, &src, if in_race { 1.0 } else { 1.5 })
                {
                    eprintln!("Music: {e}");
                }
            }
        }
        let racing = matches!(self.phase, Phase::Race(_)) && self.ui.screen == Screen::Race;
        if self.original_menu_active() || self.race_menu_active() || racing {
            let t_step = Instant::now();
            let reqs = self.menu.as_mut().map(|m| m.step_script(&self.catalog, racing)).unwrap_or_default();
            if session::load_timing_enabled() && t_step.elapsed() > Duration::from_millis(4) {
                println!("[load-timing] menu script step: {:.1} ms", t_step.elapsed().as_secs_f64() * 1e3);
            }
            self.menu_requests(el, reqs);
        }
        if self.original_menu_active() || self.race_menu_active() {
            for n in pad {
                use tmf_menu::interact::{Input, Key};
                let key = match n {
                    input::PadNav::Up => Key::Up,
                    input::PadNav::Down => Key::Down,
                    input::PadNav::Left => Key::Left,
                    input::PadNav::Right => Key::Right,
                    input::PadNav::Accept => Key::Activate,
                    input::PadNav::Back => Key::Back,
                };
                if !self.original_menu_active() && !self.race_menu_active() {
                    break;
                }
                let reqs = self.menu.as_mut().map(|m| m.input(Input::Key(key), &self.catalog)).unwrap_or_default();
                self.menu_requests(el, reqs);
            }
        }
    }

    /// Writes the replay of the run just finished: under `name` into the user's own replays, or
    /// (`None`) to a scratch file for watching it.
    #[cfg(feature = "fv")]
    fn write_run_replay(&self, name: Option<(&Path, &str)>) -> Option<PathBuf> {
        let Phase::Race(race) = &self.phase else { return None };
        // `None`: by `save_mod_run`.
        let bytes = race.run_outcome.as_ref()?.replay.clone();
        let store = tmf_replay::ReplayStore::open_default().ok()?;
        match name {
            // The folder chosen in the save dialog, never outside our replay folder.
            Some((dir, n)) => {
                let dir = if dir.starts_with(store.root()) { dir } else { store.root() };
                let saved = tmf_replay::ReplayStore::new(dir.to_path_buf()).save(n, &bytes).ok();
                if let Some(p) = &saved {
                    plugin_host::replay_saved(p);
                }
                saved
            }
            None => {
                let path = store.root().join("Temp").join("last-run.Replay.Gbx");
                std::fs::create_dir_all(path.parent()?).ok()?;
                std::fs::write(&path, bytes.as_slice()).ok()?;
                Some(path)
            }
        }
    }

    #[cfg(not(feature = "fv"))]
    fn write_run_replay(&self, _name: Option<(&Path, &str)>) -> Option<PathBuf> {
        None
    }

    /// Saves a race with game modes (`mod_tape`) in our replay folder; `false`: the race is none.
    pub(crate) fn save_mod_run(&mut self, dir: &Path, name: &str) -> bool {
        let Phase::Race(race) = &self.phase else { return false };
        let (Some(t), Some(root)) = (&race.tape, tmf_paths::own_replays_dir()) else { return false };
        let dir = if dir.starts_with(&root) { dir.to_path_buf() } else { root };
        self.mod_saves.push(t.save(dir, name));
        true
    }

    /// Shows a recorded race `seconds` later or earlier; other replays cannot do that.
    fn seek_replay(&mut self, seconds: i64) {
        let Phase::Race(race) = &mut self.phase else { return };
        if race.played.is_some() {
            let to = race.view.curr.snap.tick as i64 + seconds * 1000 / i64::from(tmf_scene::TICK_MS);
            race.sim.send(Cmd::Seek(to.max(0) as u64));
            // What was skipped is not heard.
            race.horn_checked_ms = i64::MAX;
            if let Some(f) = race.fx.as_mut() {
                f.reset();
            }
        }
    }

    fn menu_requests(&mut self, el: &ActiveEventLoop, reqs: Vec<menu::Request>) {
        for r in reqs {
            match r {
                menu::Request::Extra(modes) => self.solo_extra = modes,
                menu::Request::RaceModes(c) => {
                    if self.ui.settings.race_modes != c {
                        self.ui.settings.race_modes = c;
                        self.save_settings();
                    }
                }
                menu::Request::Play(path) => self.handle_actions(el, vec![UiAction::PlayTrack { path }]),
                menu::Request::PlayCampaign(race) => {
                    self.hotseat = None;
                    let req = TrackRequest {
                        path: Some(race.track.clone()),
                        mode: Some(Mode::Live),
                        packs: self.packs.clone(),
                        mock: self.args.mock,
                        autopilot: false,
                        record: false,
                        match_run: false,
                    };
                    // On an ordinary track the best run may be one the campaign's rules do not allow.
                    let own = Some(&race.track).filter(|t| race.players < 2 && course::brings_modes(t)).and_then(|t| self.catalog.own_best_for(t));
                    self.campaign_next = Some(race);
                    self.start_with_ghosts(req, ghost::with_own_best(Vec::new(), own));
                }
                menu::Request::SetGhosts(list) => self.swap_ghosts(el, &list),
                menu::Request::PlayGhosts(path, ghosts) => {
                    self.hotseat = None;
                    let ghosts = ghost::with_own_best(ghosts, self.catalog.own_best_for(&path));
                    let req = TrackRequest {
                        path: Some(path),
                        mode: Some(Mode::Live),
                        packs: self.packs.clone(),
                        mock: self.args.mock,
                        autopilot: false,
                        record: !self.args.mock && !self.args.automated(),
                        match_run: false,
                    };
                    self.start_with_ghosts(req, ghosts);
                }
                menu::Request::Replay(path) => self.handle_actions(el, vec![UiAction::WatchReplay { path }]),
                menu::Request::WatchRun => self.play_run_again(),
                menu::Request::SaveRunAs(dir, name) if self.save_mod_run(&dir, &name) => {}
                menu::Request::SaveRunAs(dir, name) => {
                    match self.write_run_replay(Some((&dir, &name))) {
                        Some(p) => println!("Replay saved: {}", p.display()),
                        None => eprintln!("Replay not saved"),
                    }
                }
                menu::Request::Editor(start) => self.start_editor(&start),
                menu::Request::Workshop => self.start_workshop(),
                menu::Request::Quit => self.finish(el),
                menu::Request::PluginMenu => self.plugins.open_menu(),
                #[cfg(feature = "mods")]
                menu::Request::AddAddon(id) => {
                    self.ui.settings.addons.set_if_changed(id, true);
                    if catalog::give_tracks(&self.ui.settings.addons, tmf_paths::data_dir().as_deref()) {
                        self.catalog.rescan();
                    }
                    self.save_settings();
                }
                #[cfg(target_os = "android")]
                menu::Request::UpdateNow => self.android_update_now(),
                menu::Request::UpdateLater(version) => {
                    self.ui.settings.updates.skipped_version = Some(version);
                    self.save_settings();
                }
                #[cfg(not(target_os = "android"))]
                menu::Request::UpdateNow => {}
                menu::Request::Pause if matches!(self.phase, Phase::Race(_)) => self.handle_actions(el, vec![UiAction::OpenPause]),
                menu::Request::Pause => {}
                menu::Request::Item => {
                    if let Phase::Race(r) = &self.phase {
                        for m in [r.modes.as_ref(), r.split.as_ref().and_then(|m| m.modes.as_ref()), self.net.as_ref().and_then(|n| n.modes.as_ref())].into_iter().flatten() {
                            m.press_all();
                        }
                    }
                }
                menu::Request::Pointer(at, click) => {
                    let Some(w) = self.gfx.as_ref().map(|g| g.window.clone()) else { continue };
                    let size = w.inner_size();
                    // SAFETY: only this program's own handlers see the id.
                    let device_id = unsafe { winit::event::DeviceId::dummy() };
                    let position = winit::dpi::PhysicalPosition::new(f64::from(at[0] * size.width as f32), f64::from(at[1] * size.height as f32));
                    let button = |state| WindowEvent::MouseInput { device_id, state, button: winit::event::MouseButton::Left };
                    if let Some(m) = self.menu.as_mut() {
                        m.show_pointer();
                    }
                    self.window_event(el, w.id(), WindowEvent::CursorMoved { device_id, position });
                    if click {
                        self.window_event(el, w.id(), button(ElementState::Pressed));
                        self.window_event(el, w.id(), button(ElementState::Released));
                    }
                }
                menu::Request::Shot(path) => self.shot_request = Some(path),
                menu::Request::Resume => self.handle_actions(el, vec![UiAction::Resume]),
                menu::Request::Restart => self.handle_actions(el, vec![UiAction::Restart]),
                menu::Request::LeaveRace => self.handle_actions(el, vec![UiAction::LeaveTrack]),
                menu::Request::SaveTries => {
                    self.switch_tries();
                    let on = self.ui.settings.game.save_tries;
                    if let Some(m) = self.menu.as_mut() {
                        m.show_save_tries(on);
                    }
                }
                menu::Request::ReplayPause | menu::Request::ReplayPlay => {
                    let Phase::Race(race) = &mut self.phase else { continue };
                    let play = r == menu::Request::ReplayPlay;
                    if play && race.mode == Mode::Live && !race.watching && !race.paused {
                        // The car still rolls on after the finish: play starts the run again.
                        self.play_run_again();
                        continue;
                    }
                    if play && !race.paused {
                        // Play while playing steps the speed, as fast-forward on a player.
                        race.speed = match race.speed {
                            s if s < 1.0 => 1.0,
                            s if s < 2.0 => 2.0,
                            s if s < 4.0 => 4.0,
                            _ => 0.5,
                        };
                        race.sim.send(Cmd::Speed(race.speed));
                    } else {
                        race.paused = !play;
                        race.sim.send(Cmd::Pause(race.paused));
                    }
                }
                menu::Request::Net(r) => self.net_request(r),
                menu::Request::HotSeat { tracks, players, setup } => {
                    let first = tracks.first().cloned();
                    let mut h = hotseat::HotSeat::new(players, setup);
                    h.series = playlists::Series::new(tracks);
                    self.hotseat = Some(h);
                    self.hotseat_load(first);
                }
                menu::Request::HotSeatNext => {
                    let next = self.hotseat.as_mut().and_then(|h| h.series.advance().cloned());
                    if next.is_some() {
                        self.hotseat_revenge();
                        self.hotseat_load(next);
                    } else {
                        self.handle_actions(el, vec![UiAction::LeaveTrack]);
                    }
                }
                menu::Request::SplitScreen { path, setup } => self.load_split(&path, setup),
                menu::Request::SplitCampaign { race, setup } => {
                    let path = race.track.clone();
                    self.campaign_next = Some(race);
                    self.load_split(&path, setup);
                }
                menu::Request::SplitCup { tracks, setup, each } => {
                    if let Some((path, setup)) = self.split_cup.plan(setup, tracks, each) {
                        self.load_split(&path, setup);
                    }
                }
                menu::Request::SplitCupNext(track) => {
                    if let Some((path, setup)) = self.split_cup.next(track) {
                        self.load_split(&path, setup);
                    }
                }
                // Leaving the race returns to the track list the race was started from; "Back to menu" goes on to
                // the party play page.
                menu::Request::SplitChangeTrack | menu::Request::SplitBackToMenu => {
                    self.handle_actions(el, vec![UiAction::LeaveTrack]);
                    if r == menu::Request::SplitBackToMenu
                        && let Some(m) = self.menu.as_mut()
                    {
                        m.back_to_frame("FrameMultiLocal", &self.catalog);
                    }
                }
                menu::Request::HotSeatGiveUp => {
                    if let Some(h) = self.hotseat.as_mut() {
                        h.give_up();
                    }
                    self.handle_actions(el, vec![UiAction::Resume]);
                }
                menu::Request::HotSeatConfirm => self.hotseat_confirm(),
                menu::Request::HotSeatRevenge if self.split_active() => {
                    if let Some((path, setup)) = self.split_cup.again() {
                        self.load_split(&path, setup);
                    } else {
                        self.restart_split();
                        self.restart_race();
                        self.ui.screen = Screen::Race;
                    }
                }
                menu::Request::HotSeatRevenge => {
                    self.hotseat_revenge();
                    self.ui.screen = Screen::Race;
                }
                menu::Request::ReplayCamera => {
                    // After the last camera the next player of a recorded race.
                    if self.replay_cam == camera::REPLAY_CAMERA_SLOTS
                        && let Phase::Race(race) = &self.phase
                        && race.played.as_ref().is_some_and(|p| p.show.follow_next())
                    {
                        self.seek_replay(0);
                    }
                    self.replay_cam = self.replay_cam % camera::REPLAY_CAMERA_SLOTS + 1;
                    match camera::replay_camera_slot(self.replay_cam) {
                        (mode, None) => self.set_cam_mode(mode),
                        (_, Some(view)) => {
                            // Not via set_cam_mode: a replay view must not become the preferred race camera.
                            self.camera.set_replay_view(Some(view));
                            self.want_grab(false);
                            println!("Replay camera: {}", view.label());
                        }
                    }
                }
                menu::Request::PlayAgainst(paths) => self.play_against(paths),
                menu::Request::Profile(p) => {
                    self.ui.settings.profile = p;
                    self.save_settings();
                    self.save_active_profile();
                }
                menu::Request::SelectProfile(i) => {
                    if let Some(id) = self.profiles.list().get(i).map(|e| e.id.clone()) {
                        self.switch_profile(&id);
                    }
                }
                menu::Request::CreateProfile(name) => match self.profiles.create(&name) {
                    Ok(info) => {
                        let skins = profile_vehicles::random_skins(self.packs.as_deref(), !self.args.automated());
                        let fresh = tmf_ui::settings::Profile { nickname: info.name.clone(), skins, ..Default::default() };
                        if let Err(e) = self.profiles.save(&info.id, &fresh) {
                            eprintln!("Profile not saved: {e}");
                        }
                        self.switch_profile(&info.id);
                    }
                    Err(e) => eprintln!("Profile: {e}"),
                },
                menu::Request::AddProfile(name) => match self.profiles.create(&name) {
                    Ok(info) => {
                        let skins = profile_vehicles::random_skins(self.packs.as_deref(), !self.args.automated());
                        let fresh = tmf_ui::settings::Profile { nickname: info.name.clone(), skins, ..Default::default() };
                        if let Err(e) = self.profiles.save(&info.id, &fresh) {
                            eprintln!("Profile not saved: {e}");
                        }
                        self.sync_profile_menu();
                    }
                    Err(e) => eprintln!("Profile: {e}"),
                },
                menu::Request::RenameProfile(i, name) => {
                    if let Some(id) = self.profiles.list().get(i).map(|e| e.id.clone()) {
                        match self.profiles.rename(&id, &name) {
                            Ok(()) if id == self.profiles.active() => {
                                self.ui.settings.profile.nickname = name;
                                self.save_settings();
                                self.save_active_profile();
                                self.sync_profile_menu();
                            }
                            Ok(()) => self.sync_profile_menu(),
                            Err(e) => eprintln!("Profile: {e}"),
                        }
                    }
                }
                menu::Request::Display { resolution, msaa, anisotropy } => {
                    let g = &mut self.ui.settings.graphics;
                    (g.resolution, g.msaa, g.anisotropy) = (resolution, msaa, anisotropy);
                    self.apply_graphics();
                    self.save_settings();
                    if let Some(m) = self.menu.as_mut() {
                        m.set_settings(&self.ui.settings);
                    }
                }
                menu::Request::RemoveProfile(i) => {
                    if let Some(id) = self.profiles.list().get(i).map(|e| e.id.clone()) {
                        match self.profiles.remove(&id) {
                            Ok(()) => self.sync_profile_menu(),
                            Err(e) => eprintln!("Profile: {e}"),
                        }
                    }
                }
                menu::Request::Volumes { sound, music } => {
                    let a = &mut self.ui.settings.audio;
                    (a.effects, a.engine, a.music) = (sound, 0.9 * sound, music);
                    self.save_settings();
                }
                menu::Request::ToggleFullscreen => {
                    let g = &mut self.ui.settings.graphics;
                    g.fullscreen = !g.fullscreen;
                    self.apply_graphics();
                    self.save_settings();
                }
                menu::Request::Bindings(c) => {
                    let s = &mut self.ui.settings.controls;
                    let _list = s.bindings != c.bindings;
                    (s.bindings, s.keyboard, s.gamepad, s.players) = (c.bindings, c.keyboard, c.gamepad, c.players);
                    // Automated runs keep the settings in memory only, so the marker stays as it is too.
                    #[cfg(feature = "fv")]
                    if _list && self.settings_path.is_some() {
                        tmf_ui::settings::mark_bindings_own();
                    }
                    self.apply_controls();
                    self.save_settings();
                }
                menu::Request::Controls { sensitivity, dead_zone } => {
                    self.ui.settings.controls.sensitivity = sensitivity;
                    self.ui.settings.controls.dead_zone = dead_zone;
                    self.apply_controls();
                    self.save_settings();
                }
                menu::Request::ShootVideo { replay, params, prefs, secs } => self.shoot_video(&replay, params, &prefs, secs),
                menu::Request::AbortVideo => {
                    if let Some(j) = self.video.as_mut() {
                        j.abort = true;
                    }
                }
                menu::Request::Rumble(r) => {
                    self.original_options.rumble = r;
                    self.save_original_options();
                }
            }
        }
    }

    /// Video export of a replay by the render-bench tool next to the client (it renders with `tmf-video`; the
    /// export loop is not part of this window). The file goes to the video folder of `tmf_video::ExportSettings`;
    /// the menu shows the progress ([`App::poll_video`]).
    fn shoot_video(&mut self, replay: &Path, p: menu::VideoParams, prefs: &tmf_video::VideoPrefs, secs: f32) {
        use std::io::BufRead;
        if self.video.is_some() {
            return;
        }
        let exe = std::env::current_exe().map(|e| e.with_file_name(format!("render-bench{}", std::env::consts::EXE_SUFFIX)));
        let Some(exe) = exe.ok().filter(|e| e.is_file()) else {
            eprintln!("render-bench not found (build it next to tmf-client: cargo build --release -p tmf-render --features video,fv)");
            self.video_failed();
            return;
        };
        let stem = replay.file_name().map(|n| n.to_string_lossy().replace(".Replay.Gbx", "")).unwrap_or_default();
        let dir = tmf_paths::video_dir().unwrap_or_else(|| PathBuf::from("."));
        let _ = std::fs::create_dir_all(&dir);
        // Without ffmpeg the exporter writes a folder of PNG files and audio.wav.
        let ext = if tmf_video::FfmpegInfo::locate(None).is_ok() { ".mp4" } else { "" };
        let out = tmf_video::free_output(&dir, &stem, ext);
        let mut cmd = std::process::Command::new(&exe);
        let Some(packs) = self.packs.clone().or_else(|| tmf_paths::find_packs(None)) else {
            eprintln!("Video export: no game data (Packs) found");
            self.video_failed();
            return;
        };
        // The replay's own car skin; the exporter would show the default car otherwise.
        #[cfg(feature = "fv")]
        if let Ok(Some((zip, _))) = skin::find(replay, Mode::Replay, &tmf_paths::user_dirs_for(Some(&packs)), &tmf_paths::game_dir_of(&packs)) {
            cmd.arg("--car-skin").arg(zip);
        }
        cmd.arg("--packs").arg(&packs);
        // Offscreen render without the benchmark run that precedes the video by default.
        cmd.arg("--frames").arg("10").arg("--warmup").arg("0");
        cmd.arg("--fv").arg("--replay").arg(replay).arg("--video").arg(&out);
        let pack = pack_video();
        match &pack {
            Some(pack) => cmd.args(video_args(&p, &pack.prefs, secs)).args(pack.args()),
            None => cmd.args(video_args(&p, prefs, secs)),
        };
        let mut g = self.applied.clone().unwrap_or_else(|| self.ui.settings.graphics.clone());
        let order_only = cfg!(feature = "mods") && g.improved_look && self.gfx.as_ref().is_some_and(|g| g.scene.hdr_pack());
        g.improved_look &= !order_only;
        cmd.args(graphics_args(&g));
        if order_only {
            cmd.arg("--improved").arg(tmf_render::IMPROVED_DEPTH_ORDER.to_string());
        }
        if p.audio {
            let a = &self.ui.settings.audio;
            cmd.arg("--video-vol").arg(format!("{},{},{},{}", a.master, a.engine, a.effects, a.music));
            let horn = self.ui.settings.profile.horn.clone();
            if let Some(f) = Some(&horn).filter(|h| !h.is_empty()).and_then(|h| horn_path(&tmf_paths::game_dir_of(&packs), h)) {
                cmd.arg("--video-horn").arg(f);
            }
        }
        #[cfg(feature = "mods")]
        let values = pack.map(|v| v.tmvs_overrides(p.hq && p.samples > 1, p.blends_sub_frames())).unwrap_or_default();
        #[cfg(feature = "mods")]
        if let Some(profile) = tmf_plugins::shader::export_profile(&values) {
            let file = std::env::temp_dir().join(format!("opentmf-video-packs-{}.json", std::process::id()));
            match std::fs::write(&file, profile) {
                Ok(()) => {
                    cmd.arg("--shader-packs").arg(&file);
                }
                Err(e) => eprintln!("Video export without shader packs: {}: {e}", file.display()),
            }
        }
        cmd.arg("--video-stdin-cancel");
        cmd.stdin(std::process::Stdio::piped());
        cmd.stdout(std::process::Stdio::piped());
        // The exporter's errors (e.g. no ffmpeg) go to a log next to the videos; the menu only says "Videoshoot aborted".
        let log = dir.join("export.log");
        if let Ok(f) = std::fs::File::create(&log) {
            cmd.stderr(f);
        }
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                eprintln!("{}: {e}", exe.display());
                self.video_failed();
                return;
            }
        };
        let Some(stdout) = child.stdout.take() else { return };
        let stdin = child.stdin.take();
        let (tx, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for l in std::io::BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(l).is_err() {
                    break;
                }
            }
        });
        println!("Video export started: {}", out.display());
        self.video = Some(VideoJob { child, lines, out, log, progress: 0.0, abort: false, stdin, cancel_sent: None });
        if let Some(m) = self.menu.as_mut() {
            m.video_progress(Some(0.0), false, &self.catalog);
        }
    }

    /// An export that could not start ends like a failed one: the original's only message for a video that was
    /// not written is "Videoshoot aborted" (no message of its own for a missing tool is known).
    fn video_failed(&mut self) {
        if let Some(m) = self.menu.as_mut() {
            m.video_progress(None, true, &self.catalog);
        }
    }

    /// Progress, end and abort of the running export; the menu follows.
    fn poll_video(&mut self) {
        let Some(job) = self.video.as_mut() else { return };
        let mut progress = job.progress;
        loop {
            match job.lines.try_recv() {
                Ok(l) => {
                    if let Some(rest) = l.trim().strip_prefix("Video ")
                        && let Some((frame, tail)) = rest.split_once('/')
                        && let (Ok(done), Some(total)) = (frame.trim().parse::<f32>(), tail.split_whitespace().next().and_then(|t| t.parse::<f32>().ok()))
                        && total > 0.0
                    {
                        progress = (done / total).clamp(0.0, 1.0);
                    }
                }
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }
        let exited = job.child.try_wait().ok().flatten();
        let finished = if job.abort {
            // Ask the exporter to stop so ffmpeg and the partial file are closed properly; kill it if it does not answer.
            let sent = *job.cancel_sent.get_or_insert_with(|| {
                use std::io::Write;
                if let Some(mut i) = job.stdin.take() {
                    let _ = writeln!(i, "cancel");
                }
                Instant::now()
            });
            if exited.is_some() || sent.elapsed() > Duration::from_secs(20) {
                if exited.is_none() {
                    let _ = job.child.kill();
                }
                let _ = job.child.wait();
                remove_video_output(&job.out);
                Some(true)
            } else {
                None
            }
        } else {
            exited.map(|st| {
                if st.success() {
                    println!("Video fertig: {}", job.out.display());
                    false
                } else {
                    eprintln!("Video export failed ({st}); file removed, cause in {}", job.log.display());
                    remove_video_output(&job.out);
                    true
                }
            })
        };
        let changed = (progress - job.progress).abs() >= 0.004;
        job.progress = progress;
        match finished {
            Some(aborted) => {
                self.video = None;
                if let Some(m) = self.menu.as_mut() {
                    m.video_progress(None, aborted, &self.catalog);
                }
            }
            None if changed => {
                if let Some(m) = self.menu.as_mut() {
                    m.video_progress(Some(progress), false, &self.catalog);
                }
            }
            None => {}
        }
    }

    /// Starts the editor in this window; `TMF_EDITOR=process` (or a failed GPU hand-over) uses the
    /// separate program ([`App::launch_editor`]) instead. Automated runs only start it with a script.
    fn start_editor(&mut self, start: &menu::EditorStart) {
        let script = std::env::var_os("TMF_EDITOR_SCRIPT").map(PathBuf::from);
        if self.args.automated() && script.is_none() {
            println!("Editor start skipped (automated run)");
            return;
        }
        if std::env::var("TMF_EDITOR").is_ok_and(|v| v == "process") || self.gfx.is_none() {
            self.launch_editor(start);
            return;
        }
        // The editor lays out for the window: full size while it runs (the next menu frame scales again).
        if let Some(g) = self.gfx.as_mut() {
            g.set_render_scaling(false);
        }
        let own = self.menu.as_mut().is_some_and(menu::MenuFront::take_own_editor) && matches!(start, menu::EditorStart::New(..) | menu::EditorStart::Open(_));
        let Some(gfx) = self.gfx.as_ref() else { return };
        let mut args = tmf_editor_app::Args {
            packs: self.packs.clone(),
            script,
            msaa: u32::from(self.ui.settings.graphics.msaa).clamp(1, u32::from(gfx.max_msaa())),
            anisotropy: u16::from(self.ui.settings.graphics.anisotropy),
            quality: gfx::render_quality(&self.ui.settings.graphics),
            post_fx: self.ui.settings.graphics.post_fx,
            improved: self.ui.settings.graphics.improved_look,
            author: self.profile_name(),
            lang: tmf_ui::lang::selected(self.packs.as_deref().map(tmf_paths::game_dir_of).as_deref()),
            objects: if own { tmf_editor_app::placing::Tools::unlocked(|m| experiment::unlocks(&self.ui.settings.addons, m)) } else { Default::default() },
            host_drives: true,
            volumes: sound::effective_volumes(&self.ui.settings.audio, false, true),
            horn: self.packs.as_deref().and_then(|p| horn_path(&tmf_paths::game_dir_of(p), &self.ui.settings.profile.horn)).filter(|h| h.is_file()),
            ..Default::default()
        };
        match start {
            menu::EditorStart::New(env, mood) => match tmf_editor_app::environment_id(env) {
                Some(id) => {
                    args.new_env = Some(id);
                    args.decoration = mood.clone();
                    args.mod_pack = self.menu.as_mut().and_then(|m| m.take_new_track_mod());
                    args.open_ground = self.menu.as_mut().and_then(menu::MenuFront::take_new_track_ground).filter(|_| own);
                }
                None => {
                    eprintln!("Editor: unknown environment {env}");
                    return;
                }
            },
            menu::EditorStart::Open(p) => args.open = Some(p.clone()),
            menu::EditorStart::NewSimple(env) => match tmf_editor_app::environment_id(env) {
                Some(id) => {
                    args.new_env = Some(id);
                    args.simple = true;
                }
                None => {
                    eprintln!("Editor: unknown environment {env}");
                    return;
                }
            },
            menu::EditorStart::OpenSimple(p) => {
                args.open = Some(p.clone());
                args.simple = true;
            }
            menu::EditorStart::Replay(p) => args.replay = Some(p.clone()),
            menu::EditorStart::Puzzle(p) => {
                args.open = Some(p.clone());
                args.solo_puzzle = true;
                #[cfg(feature = "fv")]
                if !self.args.automated()
                    && let Some(packs) = self.packs.clone()
                {
                    args.solution = recording::autosave_of(p);
                    args.recorder = Some(recording::puzzle_recorder(packs, p.clone()));
                }
            }
            menu::EditorStart::Painter(env, skin) => match tmf_editor_app::environment_id(env) {
                Some(id) => {
                    args.painter = Some(id);
                    args.painter_skin = skin.clone();
                }
                None => {
                    eprintln!("Editor: unknown environment {env}");
                    return;
                }
            },
        }
        let t = Instant::now();
        let mut ed = match tmf_editor_app::App::new(args) {
            Ok(a) => Box::new(a),
            Err(e) => {
                eprintln!("Editor: {e}");
                if let (menu::EditorStart::Open(_) | menu::EditorStart::OpenSimple(_), Some(m)) = (start, self.menu.as_mut()) {
                    m.choose_for_editor(matches!(start, menu::EditorStart::OpenSimple(_)), own);
                }
                match start {
                    menu::EditorStart::Replay(_) => self.tell_not_loaded(true),
                    menu::EditorStart::Open(_) | menu::EditorStart::OpenSimple(_) | menu::EditorStart::Puzzle(_) => self.tell_not_loaded(false),
                    menu::EditorStart::New(..) | menu::EditorStart::NewSimple(_) | menu::EditorStart::Painter(..) => {}
                }
                return;
            }
        };
        gfx.attach_editor(&mut ed);
        #[cfg(feature = "mods")]
        ed.set_models(Box::new(modes::models::Models));
        println!("Editor started in the game window ({:.0} ms)", t.elapsed().as_secs_f64() * 1e3);
        self.puzzle_rules = match start {
            menu::EditorStart::Puzzle(p) => {
                // Still set when the last race was left while its run was shown again.
                sim_factory::RECORDING_MUTED.store(false, Ordering::Release);
                let store = if course::file_counts(p) { self.records.clone() } else { RecordStore::disabled() };
                Some(RaceRules::load(Some(p), store, None))
            }
            _ => None,
        };
        gfx.window.set_cursor_visible(true);
        self.cursor_visible = Some(true);
        self.release_driving();
        self.phase = Phase::Editor(ed);
    }

    /// Back from the embedded editor: the menu, with the track index read again (new tracks).
    fn leave_editor(&mut self) {
        if let Phase::Editor(mut ed) = std::mem::replace(&mut self.phase, Phase::Menu) {
            self.score_puzzle_finishes(&mut ed);
            self.puzzle_rules = None;
            let code = ed.exit_code;
            if code != 0 {
                eprintln!("Editor: script finished with errors (exit {code})");
                if self.args.automated() {
                    self.failed = true;
                }
            }
        }
        self.catalog.rescan();
        if let Some(g) = &self.gfx {
            g.window.request_redraw();
        }
    }

    fn redraw_editor(&mut self) {
        let t_start = Instant::now();
        self.last_frame = t_start;
        let (Phase::Editor(ed), Some(_)) = (&mut self.phase, &self.gfx) else { return };
        if ed.frame() == tmf_editor_app::Status::Exit {
            self.leave_editor();
            return;
        }
        if let Some(ask) = ed.take_drive_ask()
            && self.drive_editor(ask)
        {
            return;
        }
        let Phase::Editor(ed) = &mut self.phase else { return };
        let finishes = ed.take_finishes();
        self.plugin_frame(t_start);
        let (Phase::Editor(ed), Some(gfx)) = (&mut self.phase, self.gfx.as_mut()) else { return };
        let want_cursor = !(self.plugins.own_cursor() && self.focused);
        if self.cursor_visible != Some(want_cursor) {
            gfx.window.set_cursor_visible(want_cursor);
            self.cursor_visible = Some(want_cursor);
        }
        if gfx.render_editor(ed.as_mut()) == FrameResult::Presented {
            self.frames += 1;
        }
        let shot = self.shot_request.take().map(|p| (p, gfx.capture_editor(ed.as_mut())));
        match shot {
            Some((path, Ok(img))) => self.queue_shot(path, img),
            Some((_, Err(e))) => eprintln!("Screenshot not possible: {e}"),
            None => {}
        }
        self.score_finishes(&finishes);
        self.apply_graphics();
        if let Some(g) = &self.gfx {
            g.window.request_redraw();
        }
        self.limit_fps(t_start);
        self.last_end = Instant::now();
    }

    /// Solo > Puzzle: each finish in the puzzle editor's race counts like a race of the puzzle track (record and
    /// medal under its UID, analysis of the original executable -> `GetOrAddScore`).
    fn score_finishes(&mut self, finishes: &[u32]) {
        let Some(rules) = self.puzzle_rules.as_mut() else { return };
        if finishes.is_empty() {
            return;
        }
        // Driven runs, as in a race; automated runs have no record folder, so nothing is written there.
        let changed = rules.submit_finishes(finishes, self.net.is_none());
        println!("Puzzle finish {:?}: medal {:?}, record changed {changed}", finishes, rules.best().1);
        if changed {
            self.catalog.refresh_records();
            self.ui.tracks = self.catalog.tracks.clone();
            self.ui.tracks_version = self.catalog.version;
            if let Some(m) = self.menu.as_mut() {
                m.catalog_changed(&self.catalog);
            }
        }
    }

    fn score_puzzle_finishes(&mut self, ed: &mut tmf_editor_app::App) {
        let finishes = ed.take_finishes();
        self.score_finishes(&finishes);
    }

    /// The track editor as its own program next to ours (fallback); the client window hides while
    /// it runs ([`App::poll_editor`]).
    fn launch_editor(&mut self, start: &menu::EditorStart) {
        // Checks of the hand-over pass an editor script; then automated runs start it too.
        let script = std::env::var_os("TMF_EDITOR_SCRIPT").map(PathBuf::from);
        if self.args.automated() && script.is_none() {
            println!("Editor start skipped (automated run)");
            return;
        }
        let exe = std::env::current_exe().map(|e| e.with_file_name(format!("tmf-editor-app{}", std::env::consts::EXE_SUFFIX)));
        let Some(exe) = exe.ok().filter(|e| e.is_file()) else {
            eprintln!("tmf-editor-app not found (build it next to tmf-client: cargo build --release -p tmf-editor-app)");
            return;
        };
        let mut cmd = std::process::Command::new(&exe);
        cmd.env("TMF_LANG", tmf_ui::lang::selected(self.packs.as_deref().map(tmf_paths::game_dir_of).as_deref()));
        if let Some(p) = &self.packs {
            cmd.arg("--packs").arg(p);
        }
        if self.menu.as_mut().is_some_and(menu::MenuFront::take_own_editor) {
            let added = &self.ui.settings.addons;
            let modes: Vec<&str> = tmf_ui::addons::ALL.iter().flat_map(|a| a.modes).copied().filter(|m| experiment::unlocks(added, m)).collect();
            cmd.arg("--opentmf-with").arg(modes.join(","));
        }
        match start {
            menu::EditorStart::New(env, mood) => {
                cmd.arg("--new").arg(env);
                if let Some(m) = mood {
                    cmd.arg("--decoration").arg(m);
                }
                if let Some(m) = self.menu.as_mut().and_then(|m| m.take_new_track_mod()) {
                    cmd.arg("--mod").arg(m);
                }
                if let Some(n) = self.menu.as_mut().and_then(menu::MenuFront::take_new_track_ground) {
                    cmd.arg("--open-ground").arg(tmf_editor_app::open_ground_arg(n));
                }
                &mut cmd
            }
            menu::EditorStart::Open(p) => cmd.arg("--open").arg(p),
            menu::EditorStart::NewSimple(env) => cmd.arg("--simple").arg("--new").arg(env),
            menu::EditorStart::OpenSimple(p) => cmd.arg("--simple").arg("--open").arg(p),
            menu::EditorStart::Painter(env, skin) => {
                cmd.arg("--painter").arg(env);
                if let Some(z) = skin {
                    cmd.arg("--painter-skin").arg(z);
                }
                &mut cmd
            }
            menu::EditorStart::Replay(p) => cmd.arg("--replay").arg(p),
            menu::EditorStart::Puzzle(p) => cmd.arg("--solo-puzzle").arg("--open").arg(p),
        };
        if let Some(f) = &script {
            cmd.arg("--script").arg(f);
        }
        if let Some(a) = self.profile_name() {
            cmd.arg("--author").arg(a);
        }
        match cmd.spawn() {
            Ok(child) => {
                if let Some(g) = &self.gfx {
                    g.window.set_visible(false);
                }
                self.editor = Some(child);
            }
            Err(e) => eprintln!("{}: {e}", exe.display()),
        }
    }

    /// While the editor runs: `true` (no frames). On its exit the window comes back and the
    /// track index is read again (new tracks in the editor's folder).
    fn poll_editor(&mut self) -> bool {
        let Some(child) = self.editor.as_mut() else { return false };
        let status = match child.try_wait() {
            Ok(None) => return true,
            Ok(Some(s)) => s.code(),
            Err(e) => {
                eprintln!("tmf-editor-app: {e}");
                None
            }
        };
        self.editor = None;
        match status {
            Some(0) => {}
            Some(2) => eprintln!("tmf-editor-app: wrong arguments (exit 2)"),
            Some(c) => eprintln!("tmf-editor-app: error on start (exit {c})"),
            None => eprintln!("tmf-editor-app: ended without an exit code"),
        }
        if let Some(g) = &self.gfx {
            g.window.set_visible(true);
            g.window.focus_window();
        }
        self.catalog.rescan();
        false
    }

    /// Window input for the original menus; `true` if it was theirs.
    fn menu_window_event(&mut self, el: &ActiveEventLoop, event: &WindowEvent) -> bool {
        use tmf_menu::interact::{Input, Key};
        if let WindowEvent::KeyboardInput { event, .. } = event
            && event.state == ElementState::Pressed
            && !event.repeat
            && event.physical_key == PhysicalKey::Code(KeyCode::KeyV)
            && self.ctrl_held
            && self.original_menu_active()
            && self.menu.as_ref().is_some_and(|m| !m.capturing_input() && !m.text_entry_open())
        {
            self.paste_link(el);
            return true;
        }
        // An invitation copied by the host, a password, the words of a key.
        if let WindowEvent::KeyboardInput { event, .. } = event
            && event.state == ElementState::Pressed
            && event.physical_key == PhysicalKey::Code(KeyCode::KeyV)
            && self.ctrl_held
            && let Some(m) = self.menu.as_mut().filter(|m| m.net_typing_open())
        {
            if let Some(text) = tmf_shell::clipboard::text() {
                m.net_type(text.trim());
            }
            return true;
        }
        let Some(m) = self.menu.as_mut() else { return false };
        if m.capturing_input() {
            // "Press new key" of the inputs page takes every key (the original switches to raw input).
            if let WindowEvent::KeyboardInput { event, .. } = event {
                if event.state == ElementState::Pressed
                    && !event.repeat
                    && let PhysicalKey::Code(k) = event.physical_key
                {
                    let reqs = m.capture_input(tmf_ui::settings::BindDevice::Keyboard, None, &tmf_ui::settings::key_name(k), false, &self.catalog);
                    self.menu_requests(el, reqs);
                }
                return true;
            }
        }
        let input = match event {
            WindowEvent::CursorMoved { position, .. } if m.takes_pointer() => Input::PointerMove([position.x as f32, position.y as f32]),
            WindowEvent::MouseInput { state, button: winit::event::MouseButton::Left, .. } if m.takes_pointer() => {
                let p = self.menu_cursor;
                if *state == ElementState::Pressed { Input::PointerDown(p) } else { Input::PointerUp(p) }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed && m.text_entry_open() => {
                match event.physical_key {
                    PhysicalKey::Code(KeyCode::Backspace) => m.backspace(),
                    PhysicalKey::Code(k @ (KeyCode::ArrowUp | KeyCode::ArrowDown)) => {
                        let reqs = m.input(Input::Key(if k == KeyCode::ArrowUp { Key::Up } else { Key::Down }), &self.catalog);
                        self.menu_requests(el, reqs);
                    }
                    PhysicalKey::Code(KeyCode::Enter | KeyCode::NumpadEnter) if !event.repeat => {
                        let reqs = m.confirm_text(&self.catalog);
                        self.menu_requests(el, reqs);
                    }
                    // The screenshot key stays global while a name is typed.
                    PhysicalKey::Code(KeyCode::F10) => return false,
                    PhysicalKey::Code(KeyCode::Escape) if !event.repeat => {
                        let reqs = m.input(Input::Key(Key::Back), &self.catalog);
                        self.menu_requests(el, reqs);
                    }
                    _ => {
                        if let Some(t) = &event.text {
                            m.type_text(t);
                        }
                    }
                }
                return true;
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => match event.physical_key {
                PhysicalKey::Code(KeyCode::ArrowUp) => Input::Key(Key::Up),
                PhysicalKey::Code(KeyCode::ArrowDown) => Input::Key(Key::Down),
                PhysicalKey::Code(KeyCode::ArrowLeft) => Input::Key(Key::Left),
                PhysicalKey::Code(KeyCode::ArrowRight) => Input::Key(Key::Right),
                PhysicalKey::Code(KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space) if !event.repeat => Input::Key(Key::Activate),
                PhysicalKey::Code(KeyCode::Escape | KeyCode::Backspace) if !event.repeat => Input::Key(Key::Back),
                // '/' (any key that types it) puts the cursor into a list's search field.
                _ if !event.repeat && event.text.as_deref() == Some("/") && m.search_slash() => return true,
                _ => return false,
            },
            _ => return false,
        };
        if let Input::PointerMove(p) = input {
            self.menu_cursor = p;
        }
        let reqs = m.input(input, &self.catalog);
        self.menu_requests(el, reqs);
        true
    }

    /// Name of the profile in use (the editor writes it as the author of a new track).
    fn profile_name(&self) -> Option<String> {
        let id = self.profiles.active();
        self.profiles.list().into_iter().find(|e| e.id == id).map(|e| e.name).filter(|n| !n.is_empty())
    }

    /// The settings' profile data into the active profile's own file.
    fn save_active_profile(&mut self) {
        let id = self.profiles.active();
        if let Err(e) = self.profiles.save(&id, &self.ui.settings.profile) {
            eprintln!("Profile not saved: {e}");
        }
    }

    fn sync_profile_menu(&mut self) {
        let (rows, active) = (profile_rows(self.profiles.as_ref()), profile_index(self.profiles.as_ref()));
        if let Some(m) = self.menu.as_mut() {
            m.set_profiles(rows, active);
            m.set_settings(&self.ui.settings);
            m.rebuild_page(&self.catalog);
        }
    }

    /// Makes `id` the profile in use: its player settings, personal bests and statistics replace the current ones.
    fn switch_profile(&mut self, id: &str) {
        if id == self.profiles.active() {
            self.sync_profile_menu();
            return;
        }
        self.save_active_profile();
        self.play_stats.save();
        if let Err(e) = self.profiles.set_active(id) {
            eprintln!("Profile: {e}");
            return;
        }
        let name = self.profiles.list().into_iter().find(|e| e.id == id).map(|e| e.name).unwrap_or_default();
        let loaded = self.profiles.load(id).unwrap_or_else(|| tmf_ui::settings::Profile { nickname: name, ..Default::default() });
        self.ui.settings.profile = loaded;
        self.save_settings();
        self.records = RecordStore::new(self.profiles.records_dir(id));
        self.catalog.set_records(self.records.clone());
        let original_scores = active_original_scores(self.profiles.as_ref());
        self.catalog.set_original_scores(original_scores.as_ref());
        self.play_stats = play_stats::StatsStore::open(self.profiles.stats_file(id));
        if let Some(m) = self.menu.as_mut() {
            m.play_stats = self.play_stats.stats.clone();
            m.original_scores = original_scores;
        }
        self.sync_profile_menu();
    }

    /// Writes the play statistics and hands them to the menu's statistics page.
    fn save_play_stats(&mut self) {
        self.play_stats.save();
        if let Some(m) = self.menu.as_mut() {
            m.play_stats = self.play_stats.stats.clone();
        }
    }

    fn save_original_options(&mut self) {
        if self.args.automated() {
            return;
        }
        if let Some(p) = original_options::OriginalOptions::path()
            && let Err(e) = self.original_options.save(&p)
        {
            eprintln!("Options not saved: {e}");
        }
    }

    fn save_settings(&mut self) {
        let Some(path) = &self.settings_path else { return };
        match self.ui.settings.save_changes(&self.settings_base, path) {
            Ok(()) => self.settings_base = self.ui.settings.clone(),
            Err(e) => eprintln!("Settings not saved: {e}"),
        }
        self.settings_seen = Settings::stamp(path);
    }

    /// Back in the window: takes over the keys chosen in the launcher meanwhile.
    fn reread_controls(&mut self) {
        let Some(path) = &self.settings_path else { return };
        let stamp = Settings::stamp(path);
        if stamp.is_none() || stamp == self.settings_seen {
            return;
        }
        if let Ok(s) = Settings::load(path) {
            self.settings_seen = stamp;
            self.settings_base.controls = s.controls.clone();
            self.ui.settings.controls = s.controls;
            self.apply_controls();
            if let Some(m) = self.menu.as_mut() {
                m.keys_changed(&self.ui.settings, &self.catalog);
            }
        }
    }

    /// Key map and stick curve from the settings; the key map is rebuilt only when the bindings changed.
    fn apply_controls(&mut self) {
        let c = &self.ui.settings.controls;
        self.pad.set_curve(c.dead_zone, c.sensitivity);
        if self.applied_controls.as_ref() != Some(c) {
            self.keys.set_map(input::KeyMap::with_settings(input::Layout::from_env(), c));
            self.pad.set_bindings(input::PadBindings::from_settings(c));
            self.applied_controls = Some(c.clone());
        }
    }

    /// Applies only what changed since the last call.
    fn apply_graphics(&mut self) {
        let mut g = self.ui.settings.graphics.clone();
        if self.args.vsync {
            g.vsync = true;
        }
        if self.args.no_msaa {
            g.msaa = 1;
        }
        if self.applied.as_ref() == Some(&g) {
            return;
        }
        let prev = self.applied.replace(g.clone());
        let Some(gfx) = self.gfx.as_mut() else { return };
        gfx.set_vsync(g.vsync);
        gfx.set_quality(u32::from(g.msaa), u16::from(g.anisotropy));
        gfx.set_extras(gfx::texture_quality(g.texture_detail), g.post_fx);
        gfx.set_improved(g.improved_look);
        gfx.scene.set_quality(gfx::render_quality(&g));
        // The phone has one screen mode: the chosen resolution sizes the frame instead of the window.
        #[cfg(target_os = "android")]
        gfx.set_render_resolution(Some(g.resolution));
        let agent = tmf_devwin::is_agent_run() || self.args.automated();
        if prev.as_ref().is_none_or(|p| p.fullscreen != g.fullscreen) {
            let fs = fullscreen_mode(g.fullscreen, agent);
            if prev.is_some() || fs.is_some() {
                gfx.window.set_fullscreen(fs);
            }
        }
        if !g.fullscreen && !agent && prev.as_ref().is_some_and(|p| p.resolution != g.resolution) {
            let _ = gfx.window.request_inner_size(PhysicalSize::new(g.resolution[0], g.resolution[1]));
        }
    }

    /// Split screen: the match clock and scoring of the game mode, the restarts after a finish and the scoreboard.
    fn update_split_mode(&mut self, now: Instant) {
        let open = self.ui.screen == Screen::Race && !self.start_held() && !self.race_menu_active();
        let step = if open && self.split_active() { self.split_cup.step(now) } else { None };
        match step {
            #[cfg(feature = "mods")]
            Some(split_cup::Step::Load(path, setup)) => return self.load_split(&path, setup),
            #[cfg(feature = "mods")]
            Some(split_cup::Step::Choose(driven, races)) => {
                self.leave_track();
                if let Some(m) = self.menu.as_mut() {
                    m.open_next_track(driven, races, &self.catalog);
                }
                return;
            }
            #[cfg(feature = "mods")]
            Some(split_cup::Step::Board(ranking)) => {
                self.show_cup_table();
                if let Some(m) = self.menu.as_mut().filter(|m| m.error.is_none() && m.ready()) {
                    m.open_split_result(&ranking, false);
                }
                return;
            }
            None => {}
        }
        let Phase::Race(race) = &mut self.phase else { return };
        let Some(sm) = race.split.as_mut().filter(|_| !self.split_cup.waiting()) else { return };
        let live = open && !race.paused;
        let event = sm.update_mode(&race.view, race.sim.shared.start_phase(now), now, live);
        if event == split_mode::Event::RoundOver && self.args.automated() {
            println!("Split screen round: {:?}", sm.mode.ranking());
        }
        if event == split_mode::Event::NextRound {
            sm.restart_riders();
            self.restart_race();
            return;
        }
        if event == split_mode::Event::MatchOver && !sm.result_shown {
            sm.result_shown = true;
            if sm.mode.settings.mode == split_mode::Mode::Cup {
                self.split_cup.race(&sm.mode.race_times(), sm.setup.mode.races, now);
                return;
            }
            let tr = |t: &str| self.menu.as_ref().map_or_else(|| t.to_string(), |m| m.translate(t));
            let (ranking, open) = (sm.standings(tr), sm.mode.draw());
            println!(
                "Split screen result ({}): {}",
                sm.setup.mode.mode.title(),
                ranking.iter().map(|(n, t)| format!("{n} {}", t.as_deref().unwrap_or("--"))).collect::<Vec<_>>().join(", ")
            );
            if let Some(m) = self.menu.as_mut().filter(|m| m.error.is_none() && m.ready()) {
                m.open_split_result(&ranking, open);
            }
            return;
        }
        let again = if live { sm.mode.restarts(now, race_hud::RESULT_DELAY) } else { Vec::new() };
        for k in again.iter().filter(|k| **k > 0) {
            sm.riders[k - 1].restart();
        }
        if again.contains(&0) {
            self.restart_race();
        }
    }

    /// The table of a cup, on the network or in split screen.
    fn show_cup_table(&mut self) {
        let Some(m) = self.menu.as_mut() else { return };
        let (split, alone) = match &self.phase {
            Phase::Race(r) => (r.split.as_ref(), r.modes.as_ref().filter(|_| !r.watching)),
            _ => (None, None),
        };
        let total = m.translate("|Net|Total");
        let tr = |t: &str| m.translate(t);
        let nickname = if self.args.automated() { "" } else { self.ui.settings.profile.nickname.as_str() };
        let sheet = match (&self.net, split) {
            (Some(n), _) => n.sheet(total).or_else(|| n.match_sheet(tr)),
            (None, Some(s)) => {
                let word = m.translate("Player");
                let area = if s.result_shown { cup_table::Area::Board } else { cup_table::Area::Middle };
                let name = |k: usize| (k < s.hud.len()).then(|| s.setup.name(&word, k));
                self.split_cup.sheet(&s.setup, &word, total).or_else(|| s.modes.as_ref()?.sheet(area, tr, |_| false, name))
            }
            (None, None) => alone.and_then(|g| g.sheet(cup_table::Area::Middle, tr, |_| false, |k| (k == 0).then(|| if nickname.is_empty() { m.translate("Player") } else { nickname.to_string() }))),
        };
        self.table_since = sheet.as_ref().map(|_| self.table_since.unwrap_or_else(Instant::now));
        m.set_cup_table(sheet);
    }

    fn update_hud(&mut self, now: Instant, alpha: f32) {
        self.show_cup_table();
        self.show_server_panels();
        if std::mem::take(&mut self.replay_after_finish) {
            self.play_run_again();
        }
        if self.replay_with_result && self.menu.as_ref().is_some_and(menu::MenuFront::result_bar_open) {
            self.replay_with_result = false;
            self.play_run_again();
        }
        if !matches!(self.phase, Phase::Race(_)) {
            if let Some(m) = self.menu.as_mut() {
                m.set_hud(None);
            }
            self.ui.original_hud = false;
            return;
        }
        let held = self.start_held();
        // With the original interface loaded the egui race HUD (and its own finish panel) never shows.
        self.ui.hud_hidden = self.hud_hidden || self.menu.as_ref().is_some_and(|m| m.error.is_none());
        let Phase::Race(race) = &mut self.phase else { return };
        let s = &race.view.curr.snap;
        let p = &race.view.prev.snap;
        let race_ms = if s.race_time_ms >= p.race_time_ms {
            p.race_time_ms + ((s.race_time_ms - p.race_time_ms) as f32 * alpha) as u64
        } else {
            s.race_time_ms
        };
        let start = race.sim.shared.start_phase(now);
        let finished = s.race_completed.then(|| s.finish_time_ms.unwrap_or(s.race_time_ms as u32));
        let phase = match (finished, start) {
            (Some(t), _) => RacePhase::Finished(race.rules.finish.unwrap_or_else(|| FinishInfo::race(t, tmf_ui::Medal::None, false, None))),
            (None, StartPhase::Counting(d)) => RacePhase::Countdown(countdown_digit(self.args.countdown_duration(), d)),
            (None, StartPhase::Waiting) if race.mode != Mode::Replay && !self.args.countdown_duration().is_zero() => RacePhase::Countdown(3),
            _ if race.go_flash_until.is_some_and(|t| now < t) => RacePhase::Go,
            _ => RacePhase::Running,
        };
        let speed = Vec3::from_array(self.interp.car.linear_velocity).length().max(self.interp.car.signed_speed.abs());
        let rh = race.view.race.hud;
        // The tracker saw the newest snapshot; the shown time is interpolated a little ahead of it.
        let ahead_ms = if rh.finished { 0 } else { u32::try_from(race_ms.saturating_sub(u64::from(rh.race_time_ms))).unwrap_or(0) };
        self.ui.race = RaceHud {
            phase,
            speed_kmh: speed * 3.6,
            // Negative while the countdown runs: the clock shows the time left to the start.
            time_ms: match start {
                StartPhase::Counting(d) if finished.is_none() => -i32::try_from(d.as_millis()).unwrap_or(0),
                StartPhase::Waiting if finished.is_none() && race.mode != Mode::Replay => -i32::try_from(self.args.countdown_duration().as_millis()).unwrap_or(0),
                _ => i32::try_from(race_ms).unwrap_or(i32::MAX),
            },
            // The lap line resets the count; after the finish the full lap is shown.
            checkpoint: u16::try_from(if rh.finished { rh.checkpoints_per_lap } else { rh.checkpoints_in_lap }).unwrap_or(u16::MAX),
            checkpoints_total: u16::try_from(rh.checkpoints_per_lap).unwrap_or(u16::MAX),
            split: race.split.as_ref().and_then(|m| m.p1_split).or_else(|| ghost::split_ghost(race.ghost.iter().chain(&race.extra_ghosts), self.ui.settings.game.own_splits, |g| g.own).and_then(Ghost::last_split)),
            best_time_ms: race.best_before,
            mode: race.rules.rules.mode,
            lap: rh.lap,
            laps_total: rh.laps_total,
            show_laps: rh.show_laps,
            lap_time_ms: rh.current_lap_time_ms.saturating_add(ahead_ms),
            respawns: rh.respawns,
            show_respawns: rh.show_respawns,
            stunts_score: rh.stunts_score,
            stunts_time_left_ms: rh.stunts_time_left_ms.map(|l| l - i64::from(ahead_ms)),
        };
        // Original HUD over the scene while driving (not under the race menu or egui pages). The intro shows no HUD:
        // a video of the original (StadiumA1) has none until the countdown "3" after the camera drive.
        let intro = self.camera.intro_active() || race.media.as_ref().is_some_and(media::MediaRun::intro_active);
        let clear = !self.hud_hidden && !held && !intro;
        let want = clear && hud_on_screen(self.ui.screen, race.split.is_some(), race.mode == Mode::Replay);
        let name = tmf_ui::colorcode::strip(&self.ui.current_track_name);
        // Automated runs never show player names.
        // The chosen opponents get a card each (medal ghosts with their medal); the own best run is the player's card.
        let ghosts: Vec<race_hud::GhostCard> = race
            .ghost
            .iter()
            .chain(&race.extra_ghosts)
            .filter(|g| !g.own)
            .filter_map(|g| {
                let name = match g.medal {
                    Some(m) => ["Bronze Medal", "Silver Medal", "Gold Medal", "Author Medal"][usize::from(m.clamp(1, 4)) - 1].to_string(),
                    None if self.args.automated() => "Ghost".to_string(),
                    None => tmf_ui::colorcode::strip(&g.player),
                };
                Some(race_hud::GhostCard { name, time_ms: g.finish_ms()?, medal: g.medal })
            })
            .collect();
        let player_name = if self.args.automated() || self.ui.settings.profile.nickname.is_empty() {
            "Player".to_string()
        } else {
            self.ui.settings.profile.nickname.clone()
        };
        let tracker = race_hud::Tracker {
            splits: rh.splits,
            split_ms: rh.split_ms,
            split_lap_ms: rh.split_lap_ms,
            lap: rh.lap,
            run_id: race.run_id,
            cards: race_hud::ranking_cards(&race.rules.rules, race.rules.best(), &player_name, &ghosts),
        };
        // Split screen: the HUD names each view's player instead of the author.
        let player_word = self.menu.as_ref().map_or_else(|| "Player".to_string(), |m| m.translate("Player"));
        let author = match &race.split {
            Some(m) => m.setup.name(&player_word, 0),
            None => race.author.clone(),
        };
        race.hud_feed.waiting = start == StartPhase::Waiting;
        race.hud_feed.solo = race.split.is_none() && self.net.is_none();
        let mut values = race.hud_feed.values(&self.ui.race, &tracker, speed, (&name, &author), now);
        if let Some(uid) = race.tries_uid.as_deref().filter(|_| self.ui.settings.game.count_tries) {
            let (now, all) = self.play_stats.tries(uid, !race.stat_done);
            values.tries = Some(if all > now { format!("{now} ({all})") } else { now.to_string() });
        }
        self.hud_message = self.hud_message.filter(|(_, since)| now.duration_since(*since) < MESSAGE_SHOW);
        let notice = race.view.curr.snap.notice.filter(|_| race.split.is_none() && race.mode != Mode::Replay);
        let notice = race.hud_feed.notice(notice, now, |t| self.menu.as_ref().map_or_else(|| t.to_string(), |m| m.translate(t)));
        values.message = self.hud_message.map(|(m, _)| m.to_string()).or(notice);
        if let Some(h) = &self.hotseat {
            values.positions.clear();
            (values.best, values.previous) = (None, None);
            values.hotseat = hotseat_race::cards(h);
        }
        if let Some(n) = &self.net {
            n.hud(&mut values, now, self.ui.settings.profile.chat, |t| self.menu.as_ref().map_or_else(|| t.to_string(), |m| m.translate(t)), |j| modes::label(j, None, self.keys.map(), &self.pad));
        }
        if let Some(g) = race.modes.as_ref().filter(|_| !race.watching) {
            g.hud(0, &mut values, now, |t| self.menu.as_ref().map_or_else(|| t.to_string(), |m| m.translate(t)), |j| modes::label(j, None, self.keys.map(), &self.pad));
        }
        self.praised = values.football.as_ref().is_some_and(|f| !f.praise.is_empty());
        values.crosshair = self.sicht.crosshair(0);
        // Replays show the replay controls instead of the HUD.
        let replay = race.mode == Mode::Replay;
        if let Some(m) = race.split.as_mut() {
            let show = want && !replay;
            m.hud[0] = show.then(|| split::view_values(values.clone(), &m.setup.name(&player_word, 0)));
            for (j, r) in m.riders.iter_mut().enumerate() {
                let tracker = split::tracker_of(&r.view, r.run_id);
                r.hud_feed.waiting = r.sim.shared.start_phase(now) == StartPhase::Waiting;
                let player = m.setup.name(&player_word, j + 1);
                let v = r.hud_feed.values(&r.hud, &tracker, r.hud.speed_kmh / 3.6, (&name, ""), now);
                m.hud[j + 1] = show.then(|| split::view_values(v, &player));
            }
            let names: Vec<String> = (0..m.hud.len()).map(|k| m.setup.name(&player_word, k)).collect();
            for (k, v) in m.hud.iter_mut().enumerate() {
                if let Some(v) = v {
                    split::mode_values(v, &m.mode, &names, k);
                    v.crosshair = self.sicht.crosshair(k);
                    if let Some(g) = &m.modes {
                        let device = m.setup.devices.get(k).copied().or(Some(split::Device::Scripted));
                        g.hud(k, v, now, |t| self.menu.as_ref().map_or_else(|| t.to_string(), |m| m.translate(t)), |j| modes::label(j, device, self.keys.map(), &self.pad));
                    }
                }
            }
            m.title = (name.clone(), race.author.clone());
        }
        self.ui.original_hud = match self.menu.as_mut().filter(|m| m.error.is_none()) {
            Some(m) => m.set_hud((want && !replay).then_some(&values)),
            None => false,
        };
        // Original race result once the finish camera had its moment; gone again on restart.
        let run_id = race.view.run_id;
        // A viewed replay never opens the result: the clip viewer starts it again at its end.
        let finish = match self.ui.race.phase {
            RacePhase::Finished(_) if replay => None,
            RacePhase::Finished(f) if self.hotseat.as_mut().is_none_or(|h| h.run_counts(run_id)) => Some(f),
            _ => None,
        };
        race.finished_at = finish.map(|_| race.finished_at.unwrap_or(now));
        if finish.is_none() {
            self.replay_with_result = false;
        }
        if let Some(m) = self.menu.as_mut().filter(|m| m.error.is_none() && m.ready()) {
            // Not over the race menu.
            let due = clear && self.ui.screen == Screen::Race && race.finished_at.is_some_and(|t| now >= t + race_hud::RESULT_DELAY) && self.camera.finish_clip_done();
            if race.split.as_ref().is_some_and(|sm| sm.setup.mode.mode != split_mode::Mode::Race) {
                // `update_split_mode` ends the match.
            } else if let Some(sm) = race.split.as_mut() {
                // Split screen: the hot seat scoreboard once every player has finished and the last finish camera had its time.
                let mut times = vec![finish.map(|f| f.time_ms)];
                times.extend(sm.riders.iter().map(split::Rider::finish_ms));
                let ends: Option<Vec<Instant>> = sm.riders.iter().map(|r| r.finished_at).chain([race.finished_at]).collect();
                match ends.and_then(|v| v.into_iter().max()).or_else(|| sm.modes.as_ref()?.ended()) {
                    Some(t) if want && !sm.result_shown && now >= t + race_hud::RESULT_DELAY => {
                        sm.result_shown = true;
                        let ranking = split::ranking(&sm.setup, &player_word, &times);
                        println!(
                            "Split screen result: {}",
                            ranking.iter().map(|(n, t)| format!("{n} {}", t.map_or_else(|| "--".into(), |t| t.to_string()))).collect::<Vec<_>>().join(", ")
                        );
                        let mut ranking: Vec<_> = ranking.into_iter().map(|(n, t)| (n, t.map(tmf_menu::screens::race_clock))).collect();
                        if let Some(table) = sm.modes.as_ref().and_then(|g| g.match_result(|t| m.translate(t))) {
                            ranking = table;
                        }
                        if let Some(t) = sm.modes.as_ref().and_then(modes::Modes::team_ms) {
                            // In a campaign for several the time of all is what counts there.
                            if self.campaign.is_some() {
                                let own = race.rules.finish;
                                race.rules.submit_finishes(&[t], true);
                                race.rules.finish = own;
                            }
                            ranking.insert(0, (m.translate("|Modes|Team"), Some(tmf_menu::screens::race_clock(t))));
                        }
                        m.open_split_result(&ranking, false);
                    }
                    None => sm.result_shown = false,
                    _ => {}
                }
            } else {
            match (finish, m.finish_open()) {
                // `hotseat_frame` decides what follows.
                _ if self.hotseat.is_some() || self.net.is_some() => {}
                (Some(f), false) if due => {
                    let mut v = race_hud::result_values(&f, race.rules.best(), (&name, &race.author));
                    // Layout checks of the result with fewer medals than the replay earns.
                    let forced = std::env::var("TMF_RESULT_MEDALS").ok().and_then(|s| s.parse::<u8>().ok());
                    if let Some(n) = forced {
                        v.medals = n;
                    }
                    let jingle = tmf_audio::UiSound::for_result(result_medal(f.medal.into()), f.new_record);
                    // A better medal than the track had: the medal screen comes before the result (`DialogEndRaceSummary`).
                    let counts = race.mode == Mode::Live && !race.watching && course::counts() && self.campaign.is_none() && self.parked.is_none();
                    let gain = ((counts || self.campaign.is_some() && !race.watching) && forced.is_none() && f.medal as u8 > race.medal_start).then_some((race.medal_start, f.medal as u8));
                    let live = race.mode == Mode::Live && !race.watching;
                    // The result opens over the run played again from the start, not over the car lying still; behind
                    // the medal screen that comes first the scene stays as the finish camera left it.
                    if gain.is_some_and(|g| m.open_medal_reward(&v, jingle, g, race.track_path.as_deref(), &self.catalog)) {
                        self.replay_with_result = live;
                    } else {
                        m.open_finish(&v, jingle);
                        self.replay_after_finish = live;
                    }
                    if counts && race.rewarded_run != Some(run_id) {
                        race.rewarded_run = Some(run_id);
                        if let Some(p) = race.track_path.as_deref()
                            && let Some(profile) = m.run_rewards(p, f.medal as u8, race.medal_start, &self.catalog)
                        {
                            self.ui.settings.profile = profile;
                            if let Err(e) = self.profiles.save(&self.profiles.active(), &self.ui.settings.profile) {
                                eprintln!("Profile not saved: {e}");
                            }
                        }
                    }
                }
                (None, true) if !race.watching => m.close_race_menu(),
                _ => {}
            }
            }
            if replay {
                let v = tmf_menu::screens::ReplayViewValues {
                    time: tmf_menu::screens::race_clock(u32::try_from(race_ms).unwrap_or(u32::MAX)),
                    speed: format!("{}x", race.speed),
                    paused: race.paused,
                    track: name.clone(),
                    author: match race.played.as_ref().filter(|p| p.show.run.players.len() > 1) {
                        Some(p) => p.name(p.show.follow(), &player_word, self.args.automated()),
                        None => race.author.clone(),
                    },
                };
                self.ui.original_hud |= m.set_viewer(want.then_some(&v));
            }
        }
    }

    fn update_title(&mut self, now: Instant) {
        if now.duration_since(self.title_last.1) < Duration::from_millis(100) {
            return;
        }
        let Some(g) = &self.gfx else { return };
        let what = match &self.phase {
            Phase::Race(r) => format!("{:?} {:?}", r.mode, self.camera.mode),
            Phase::Loading { .. } => "loading".into(),
            Phase::Menu => "Menu".into(),
            Phase::Editor(_) => "Editor".into(),
            Phase::Workshop(_) => "3D tracks".into(),
        };
        let title = format!(
            "OpenTMF | {:.0} FPS | {:.2} ms | {:?} MSAA {}x | {what}",
            self.title_stats.0,
            self.title_stats.1,
            g.present_mode(),
            g.msaa_samples()
        );
        if title != self.title_last.0 {
            g.window.set_title(&title);
            self.title_last.0 = title;
        }
        self.title_last.1 = now;
    }

    // ------------------------------------------------------------------ frame

    pub(crate) fn finish(&mut self, el: &ActiveEventLoop) {
        // `TMF_RECORD=1` (`sim_factory::record_automated_run`): what was driven so far.
        if sim_factory::record_automated_run(&self.args)
            && let Some(root) = tmf_paths::own_replays_dir()
        {
            self.save_mod_run(&root, "Automated run");
        }
        #[cfg(feature = "mods")]
        tmf_plugins::shutdown();
        self.count_open_run();
        self.play_stats.save();
        self.live_close("Programmende");
        self.report();
        el.exit();
    }

    pub(crate) fn queue_shot(&mut self, path: PathBuf, shot: gfx::Screenshot) {
        println!("Screenshot {}x{} -> {}", shot.width, shot.height, path.display());
        self.shot_jobs.push(screenshot::save_async(path, shot));
    }

    fn join_shots(&mut self) {
        for job in self.mod_saves.drain(..) {
            let _ = job.join();
        }
        writing::finish_writing();
        for job in self.shot_jobs.drain(..) {
            match job.join() {
                Ok(Ok(_)) => {}
                Ok(Err(e)) => {
                    eprintln!("Screenshot failed: {e}");
                    self.failed = true;
                }
                Err(_) => {
                    eprintln!("Screenshot-Thread abgestuerzt");
                    self.failed = true;
                }
            }
        }
    }

    /// Starts, feeds and ends the performance record of the race (`livelog`): one record per loaded race, frames
    /// from the end of the loading screen on.
    fn live_frame(&mut self, s: &FrameSample, t_frame: Instant, t_present: Instant) {
        // Time from the end of the previous frame to here: without the wait of the fps limit, which is wanted.
        let total = s.gap + s.tail + us(t_frame.elapsed());
        let (key, aside) = match &self.phase {
            Phase::Race(r) if r.settle.is_none() => (&**r as *const Race as usize, r.paused || !(self.focused || self.args.automated())),
            _ => (0, false),
        };
        if key != self.live_key {
            self.live_close(if key == 0 { "race left (menu or loading)" } else { "another race loaded" });
        }
        if key == 0 {
            return;
        }
        if self.live.is_none() {
            self.live = Some(livelog::LiveLog::new(self.live_meta()));
            self.live_key = key;
            self.live_t0 = t_frame;
            self.live_marks = 0;
        }
        let mut flags = std::mem::take(&mut self.live_marks);
        if aside {
            flags |= livelog::mark::ASIDE;
        }
        let (dom, dom_us) = s.dominant_index();
        if let Some(l) = self.live.as_mut() {
            l.push(livelog::FrameInfo {
                total_us: total,
                flags,
                dom: dom as u8,
                dom_us,
                race_ms: s.race_ms,
                t_us: t_present.saturating_duration_since(self.live_t0).as_micros() as u64,
                shown_sim_us: s.shown_sim_us,
                new_segment: s.new_segment,
            });
        }
    }

    fn live_meta(&self) -> livelog::Meta {
        let g = &self.ui.settings.graphics;
        let [y, mo, d, h, mi, se] = platform::timestamp();
        let (resolution, present_mode, gpu) = self.gfx.as_ref().map_or(([0, 0], String::new(), String::new()), |gfx| {
            let (w, h) = gfx.size();
            ([w, h], format!("{:?}", gfx.present_mode()), gfx.adapter_info.clone())
        });
        let lightmap = match &self.phase {
            Phase::Race(r) => r.lightmap_info.clone(),
            _ => String::new(),
        };
        livelog::Meta {
            lightmap,
            track: self.ui.current_track_name.clone(),
            resolution,
            present_mode,
            gpu,
            settings: format!(
                "MSAA {}x (effective {}x), aniso {}x, shadows {:?}, shader {:?}, details {:?}, textures {:?}, post-processing {}, vsync {}, FPS limit {}, particles {:?}, fullscreen {}",
                g.msaa, self.gfx.as_ref().map_or(0, |gfx| gfx.msaa_samples()), g.anisotropy, g.shadows, g.shader_quality, g.detail, g.texture_detail, g.post_fx, g.vsync, g.fps_limit,
                g.car_particles, g.fullscreen
            ),
            started_text: format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{se:02}"),
            started_file: format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{se:02}"),
        }
    }

    /// Writes the record of the race that ends (nothing for automated runs unless `TMF_LOGDIR` names a folder).
    fn live_close(&mut self, reason: &str) {
        self.live_key = 0;
        let Some(log) = self.live.take() else { return };
        let dir = std::env::var_os("TMF_LOGDIR").map(PathBuf::from).or_else(|| {
            if self.args.automated() { None } else { tmf_paths::logs_dir() }
        });
        let Some(dir) = dir else { return };
        match log.write(&dir, reason) {
            Ok(Some(p)) => println!("Sitzungsprotokoll: {}", p.display()),
            Ok(None) => {}
            Err(e) => eprintln!("Session log not written: {e}"),
        }
    }

    fn report(&mut self) {
        let mut sim = match std::mem::replace(&mut self.phase, Phase::Menu) {
            Phase::Race(r) => Some(r.sim),
            _ => self.last_sim.take(),
        };
        if let Some(s) = sim.as_mut() {
            s.stop();
        }
        if let Some((fps, med, p99, max)) = self.frame_log.summary() {
            let st = self.gfx.as_ref().map(|g| g.scene.stats).unwrap_or_default();
            println!(
                "FPS average: {fps:.1} ({} frames; frame time median {med:.3} ms, p99 {p99:.3} ms, max {max:.3} ms; {} draw calls/frame, {} visible groups; textures {} loaded, {} failed, {} pending)",
                self.frame_log.len(),
                st.draw_calls,
                st.visible_groups,
                st.textures_loaded,
                st.textures_failed,
                st.textures_pending
            );
        } else {
            println!("No frames rendered.");
        }
        if !self.args.direct()
            && let Some((fps, med, p99, max)) = self.race_log.summary()
        {
            println!(
                "Of these in the race: {fps:.1} FPS ({} frames; frame time median {med:.3} ms, p99 {p99:.3} ms, max {max:.3} ms)",
                self.race_log.len()
            );
        }
        if let Some(s) = &sim {
            let ticks = s.shared.ticks.load(Ordering::Relaxed);
            let secs = s.stats.as_ref().map_or(0.0, |st| st.running.as_secs_f64());
            if secs > 0.0 {
                println!("Sim: {ticks} ticks in {secs:.2} s race time = {:.1} Hz (target 100)", ticks as f64 / secs);
            }
        }
        if let Some(p) = &self.frame_log_path
            && let Err(e) = self.profile.write_csv(p)
        {
            eprintln!("Frame-Log {}: {e}", p.display());
        }
        if self.args.profile {
            let r = self.profile.report(2000);
            if !r.is_empty() {
                print!("{r}");
            }
            if let Some(st) = sim.as_ref().and_then(|s| s.stats.as_ref()) {
                println!("Sim-Thread: {}", describe_sim(st));
            }
            if let Some((f, r)) = self.gfx.as_ref().map(|g| g.ui.cpu_times()) {
                println!("UI last frame CPU: frame {:.3} ms, render {:.3} ms", f.as_secs_f64() * 1e3, r.as_secs_f64() * 1e3);
            }
        }
        self.join_shots();
    }

    /// Advances the race state for this frame and fills `self.dynamic`; returns the race time.
    fn update_race(&mut self, now: Instant, dt: f32, sample: &mut FrameSample) -> Option<f32> {
        let held = self.start_held();
        let audible = self.audible();
        let from_editor = self.editor_drive().is_some();
        let Phase::Race(race) = &mut self.phase else { return None };
        let t_refresh = Instant::now();
        sample.new_snapshot = race.view.refresh(&race.sim.shared);
        if sample.new_snapshot
            && self.sicht.me.refreshed(&mut race.view, &mut self.camera)
            && let Some(f) = race.fx.as_mut()
        {
            f.reset();
        }
        if sample.new_snapshot {
            self.live_marks |= livelog::mark::SNAPSHOT;
            if t_refresh.elapsed() > LIVE_SLOW_CALL {
                self.live_marks |= livelog::mark::SIM_WAIT;
            }
        }
        if sample.new_snapshot
            && let Some(f) = race.fx.as_mut()
        {
            f.observe(&race.view.prev.snap, race.view.prev.wheels.as_ref(), race.view.prev.ground.as_ref());
            f.observe(&race.view.curr.snap, race.view.curr.wheels.as_ref(), race.view.curr.ground.as_ref());
        }
        if let (Some(e), false) = (&race.view.error, self.error_reported) {
            eprintln!("Simulation ended: {e}");
            self.error_reported = true;
            self.failed = true;
        }
        if let Some(k) = race.kart.as_mut() {
            k.poll();
        }
        if race.view.run_id != race.run_id {
            sample.new_segment = true;
            if !race.stat_done {
                self.play_stats.run_ended(&race.stat_track, race.tries_uid.as_deref(), race.stat_ms, false);
            }
            race.stat_done = race.mode != Mode::Live || race.watching || track3d::running() || self.net.is_some() || from_editor;
            race.stat_ms = 0;
            race.run_id = race.view.run_id;
            if !race.watching {
                race.run_outcome = None;
            }
            race.rules.on_restart();
            self.camera.snap_chase();
            // The new best run replaces the own ghost with the next attempt (draft: the original sets it in
            // `GhostQuickLoad` at the start of a challenge; the replacement per restart is not confirmed).
            if let Some(p) = race.new_own.take() {
                match Ghost::load(&GhostSource { path: p, nth: 0, medal: None, own: true }) {
                    Ok(g) => {
                        let old = race.ghost.take().into_iter().chain(std::mem::take(&mut race.extra_ghosts));
                        let mut all: Vec<Ghost> = old.filter(|o| !o.own).collect();
                        all.push(g);
                        let mut it = all.into_iter();
                        race.ghost = it.next();
                        race.extra_ghosts = it.collect();
                    }
                    Err(e) => eprintln!("Best-time ghost not loaded: {e}"),
                }
            }
            if let Some(k) = race.kart.as_mut()
                && k.renewed()
            {
                (race.best_before, race.ghost) = (k.best_ms(), k.ghost());
            }
            race.ghost.iter_mut().chain(&mut race.extra_ghosts).for_each(Ghost::reset_run);
            if let Some(s) = race.sound.as_mut() {
                s.set_checkpoint_delta(None);
            }
        }
        if !race.stat_done {
            let s = &race.view.curr.snap;
            race.stat_ms = race.stat_ms.max(s.race_time_ms);
            if s.race_completed {
                let ms = s.finish_time_ms.map_or(race.stat_ms, u64::from);
                self.play_stats.run_ended(&race.stat_track, race.tries_uid.as_deref(), ms, true);
                race.stat_done = true;
                self.play_stats.save();
                if let Some(m) = self.menu.as_mut() {
                    m.play_stats = self.play_stats.stats.clone();
                }
            }
        }
        // Hot seat runs are the players' match, not the profile's records and medals.
        let live = race.mode == Mode::Live && self.hotseat.is_none() && self.net.is_none() && race.split.is_none() && !race.watching && course::counts() && self.parked.is_none();
        // Compared with the best time there; without a track file nothing of it becomes a record.
        let live = live || (race.kart.is_some() || self.campaign.is_some() && race.split.is_none()) && !race.watching;
        // Their own rules keep the best time of this drive and nothing longer.
        let live = live || from_editor && race.split.is_none() && !race.watching;
        let was_open = race.rules.finish.is_none();
        let changed = race.rules.handle_result(race.view.race.result.as_deref(), live);
        if let (true, false, Some(f), Some(workshop_run::Parked::Editor(_, d))) = (was_open, race.watching, &race.rules.finish, &mut self.parked) {
            d.best_ms = Some(d.best_ms.map_or(f.time_ms, |b| b.min(f.time_ms)));
        }
        if changed && !from_editor {
            self.catalog.refresh_records();
            self.ui.tracks = self.catalog.tracks.clone();
            self.ui.tracks_version = self.catalog.version;
            if let Some(m) = self.menu.as_mut() {
                m.catalog_changed(&self.catalog);
            }
        }
        let alpha = race.view.alpha(now);
        let shown = race.view.alpha_extrapolating(now);
        sample.tick = race.view.curr.snap.tick;
        sample.alpha = shown;
        // Only a running attempt at real-time speed has a displayed time that must follow the wall clock.
        let measurable = race.settle.is_none()
            && !race.paused
            && (race.speed - 1.0).abs() < 1e-3
            && matches!(race.sim.shared.start_phase(now), StartPhase::Running)
            && !race.view.curr.snap.race_completed;
        sample.shown_sim_us =
            measurable.then(|| ((race.view.prev.snap.tick as f64 + f64::from(shown)) * (timing::TICK_NS as f64 / 1000.0)) as i64);
        interp::interpolate(&race.view.prev, &race.view.curr, shown, &mut self.interp);
        if let Some(g) = ghost::split_ghost(race.ghost.iter_mut().chain(&mut race.extra_ghosts), self.ui.settings.game.own_splits, |g| g.own)
            && let Some(split) = g.observe(&race.view.race.hud)
            && let Some(s) = race.sound.as_mut()
        {
            // Set before this frame's sound update, which plays the checkpoint tone.
            s.set_checkpoint_delta(Some(i64::from(split.diff_ms)));
        }
        if let Some(slot) = &race.outcome
            && let Some(r) = slot.lock().unwrap_or_else(|e| e.into_inner()).take()
        {
            match r {
                Ok(o) => {
                    if let Some(p) = &o.autosaved {
                        println!("New best time {} saved: {}", tmf_ui::format_time(o.finish_ms), p.display());
                        if race.mode == Mode::Live && !race.watching {
                            race.new_own = Some(p.clone());
                        }
                    }
                    race.run_outcome = Some(o);
                }
                Err(e) => eprintln!("Run not saved: {e}"),
            }
        }

        let start = race.sim.shared.start_phase(now);
        match start {
            StartPhase::Counting(_) => race.was_counting = true,
            StartPhase::Running if race.was_counting => {
                race.was_counting = false;
                // "Go!" shows for 500 ms (index 3 while now < start + 500).
                race.go_flash_until = Some(now + Duration::from_millis(500));
            }
            _ => {}
        }
        let t_sound = Instant::now();
        if let Some(snd) = race.sound.as_mut().filter(|_| race.settle.is_none()) {
            snd.set_volumes(sound::effective_volumes(&self.ui.settings.audio, race.paused, audible));
            let controls = (race.mode == Mode::Live).then(|| {
                // Split screen: player 1's pedals come from its own device only.
                let c = match race.split.as_deref().and_then(|m| m.setup.devices.first()) {
                    Some(&d) => split::controls(d, &self.keys, &mut self.pad, race.split.as_deref().is_some_and(|m| m.spectator_full)),
                    None => self.keys.controls(self.camera.mode == CamMode::Free, &self.pad.state),
                };
                tmf_audio::Controls { throttle: f32::from(u8::from(c.gas)), brake: f32::from(u8::from(c.brake)) }
            });
            let controls = controls.or_else(|| {
                let p = race.played.as_ref()?.show.pedals(race.view.curr.snap.tick);
                Some(tmf_audio::Controls { throttle: f32::from(u8::from(p.gas)), brake: f32::from(u8::from(p.brake)) })
            });
            snd.set_turbo(race.view.curr.turbo, race.view.curr.snap.tick);
            snd.update(&race.view.curr.snap, race.view.curr.ground.as_ref(), controls, start, self.args.countdown_duration());
            if let Some(m) = race.split.as_deref() {
                split::feed_sound(snd, m);
            }
            for m in [race.modes.as_mut(), race.split.as_mut().and_then(|m| m.modes.as_mut()), self.net.as_mut().and_then(|n| n.modes.as_mut()), race.played.as_mut().and_then(|p| Some(&mut p.modes.as_mut()?.0))].into_iter().flatten() {
                m.noises().for_each(|n| snd.kart(&n));
            }
            let sounding = audible || !self.ui.settings.audio.mute_in_background;
            snd.weather(self.gfx.as_ref().and_then(|g| g.scene.tmvs_weather()), dt, sounding);
            if race.mode == Mode::Replay {
                let t = race.view.curr.snap.race_time_ms as i64;
                if t > race.horn_checked_ms && race.horns.iter().any(|&h| h > race.horn_checked_ms && h <= t) {
                    snd.horn();
                }
                race.horn_checked_ms = t;
            }
            if t_sound.elapsed() > LIVE_SLOW_CALL {
                self.live_marks |= livelog::mark::SOUND;
            }
        }

        // Camera
        let clips = race.media.as_mut().filter(|_| race.settle.is_none() && !held);
        let moment = media::Moment {
            dt: if race.paused { 0.0 } else { dt },
            start,
            finished: matches!(self.ui.race.phase, RacePhase::Finished(_)),
            end_replay: race.watching,
            skip: self.keys.is_held(KeyCode::Space),
        };
        let clip_camera = media::follow(clips, race.sound.as_mut(), &race.view, &self.interp, moment, &mut self.camera);
        let shown_mode = self.camera.shown_mode();
        match shown_mode {
            _ if clip_camera.is_some() => {
                if let Some(pose) = &clip_camera {
                    self.camera.set_race_pose(pose);
                }
            }
            CamMode::Race(camera::CAM3_INTERNAL) => {
                let car = &self.interp.car;
                let body = race.gpu.car.as_ref().map_or(Mat4::IDENTITY, |c| c.body_matrix(self.interp.tilt.filter(|_| body_tilt_enabled())));
                let spinning = race.split.as_ref().map_or(race.modes.as_ref(), |m| m.modes.as_ref()).is_some_and(|m| m.spinning(0)) || race.played.as_ref().is_some_and(|p| p.spinning()) || self.net.as_ref().is_some_and(net_play::NetPlay::spinning);
                let pose = self.sicht.me.seat_pose(car, body, spinning, dt)
                    .unwrap_or_else(|| camera::internal_pose(Vec3::from_array(car.position), Quat::from_array(car.rotation)));
                self.camera.set_race_pose(&pose);
            }
            CamMode::Race(c) => match self.interp.cams[cam_index(c)] {
                Some(pose) => self.camera.set_race_pose(&pose),
                None => self.camera.set_mode(CamMode::Chase),
            },
            CamMode::Chase => {
                if race.mode == Mode::Replay && self.camera.replay_view.is_some() {
                    let c = self.keys.controls(false, &self.pad.state);
                    let ax = |p: bool, n: bool| f32::from(i8::from(p) - i8::from(n));
                    let zoom = ax(self.keys.is_held(KeyCode::PageUp), self.keys.is_held(KeyCode::PageDown)) * 6.0 * dt;
                    let yaw = c.steer.unwrap_or(ax(c.right, c.left));
                    self.camera.update_replay_input(dt, camera::replay::OrbitInput { yaw, pitch: ax(c.gas, c.brake), zoom });
                }
                let speed = Vec3::from_array(self.interp.car.linear_velocity).length().max(self.interp.car.signed_speed.abs());
                self.camera.update_chase(
                    dt,
                    Vec3::from_array(self.interp.car.position),
                    Quat::from_array(self.interp.car.rotation),
                    speed,
                );
            }
            CamMode::Free => {
                self.camera.update_free(dt, self.keys.free_move(race.mode != Mode::Live));
            }
        }

        if clip_camera.is_none() {
            self.camera.keep_above_water(Vec3::from_array(self.interp.car.position), Quat::from_array(self.interp.car.rotation));
            if race.mode == Mode::Live && !race.watching {
                let net = self.net.as_mut().and_then(|n| n.modes.as_mut());
                if let Some(m) = race.split.as_mut().map_or(race.modes.as_mut(), |m| m.modes.as_mut()).or(net) {
                    m.follow_car(0, &mut self.camera, &self.interp.car, dt);
                }
                self.sicht.turn_main(&mut self.pad, race.split.as_deref(), &mut self.camera, self.interp.car.position, dt, race.view.run_id);
                let net = self.net.as_ref().and_then(|n| n.modes.as_ref());
                if let Some(m) = race.split.as_ref().map_or(race.modes.as_ref(), |m| m.modes.as_ref()).or(net) {
                    m.film(&mut self.camera, now);
                }
            }
            let car = (Vec3::from_array(self.interp.car.position), Quat::from_array(self.interp.car.rotation));
            self.camera.apply_default_intro(dt, race.settle.is_none() && !held, false, car);
            // `TMF_INTROSHOT=<prefix>`: a shot of the default intro every 0.5 s of clip time (diagnosis).
            if let (Some(t), Ok(prefix)) = (self.camera.intro_time().map(|t| (t - dt).max(0.0)), std::env::var("TMF_INTROSHOT"))
                && t >= self.intro_shot_next as f32 * 0.5
                && self.shot_request.is_none()
            {
                self.shot_request = Some(PathBuf::from(format!("{prefix}-{:04}ms.png", (t * 1000.0) as u32)));
                self.intro_shot_next = (t / 0.5) as u32 + 1;
                let (eye, rot, fov) = self.camera.eye_pose();
                let fwd = rot * Vec3::Z;
                eprintln!(
                    "[introshot] t {t:.3} eye {:.2} {:.2} {:.2} fwd {:.3} {:.3} {:.3} fov {fov:.1} car {:?}",
                    eye.x, eye.y, eye.z, fwd.x, fwd.y, fwd.z, self.interp.car.position
                );
            }
        } else {
            self.camera.cancel_default_intro();
        }
        // The driven run's finish plays the default finish clip; the end-race replay and restarts end it.
        if race.mode == Mode::Live && !race.watching && matches!(self.ui.race.phase, RacePhase::Finished(_)) {
            self.camera.start_finish_clip();
            self.camera.apply_finish_clip(if race.paused { 0.0 } else { dt });
        } else {
            self.camera.cancel_finish_clip();
        }
        let cam_frame = camera::diag::Frame {
            race_ms: race.view.curr.snap.race_time_ms,
            watching: race.watching,
            finished: matches!(self.ui.race.phase, RacePhase::Finished(_)),
            clip: clip_camera.is_some(),
            car: Vec3::from_array(self.interp.car.position),
            aspect: self.gfx.as_ref().map_or(16.0 / 9.0, |g| g.scene.scene_aspect()),
            phase: if race.mode == Mode::Replay { "replay" } else { "live" },
        };
        if let Some(p) = camera::diag::frame(&self.camera, &cam_frame) {
            self.shot_request.get_or_insert(p);
        }

        // Cars
        self.dynamic.clear();
        self.tag_sources.clear();
        self.ghost_glass = 0..0;
        self.ghost_cars = 0..0;
        self.cuts.clear();
        self.too_close.begin(self.ui.settings.game.hide_close && !race.watching, race.gpu.car.as_ref().map_or(0.0, |c| c.half_extent()));
        // The game hides the own car in the internal view (capture 406 shows no body or wheels).
        let out_of_match = self.net.as_ref().is_some_and(|n| n.hides_own_car());
        let hide_car = (self.camera.inside() && !sicht::seat_on()) || self.photo.hides_cars() || out_of_match;
        let seated = self.sicht.me.seated(&self.camera);
        let own_car = self.hotseat.as_ref().and_then(|h| race.gpu.ghost_cars[..].get(h.driving().checked_sub(1)?)?.as_ref());
        let own_car = own_car.or_else(|| race.gpu.ghost_cars.get(race.played.as_ref()?.show.follow().checked_sub(1)?)?.as_ref());
        match own_car.or(race.gpu.car.as_ref()) {
            _ if hide_car => {}
            Some(car) if seated => car.objects_inside(&self.interp.car, self.interp.wheels, self.interp.tilt.filter(|_| body_tilt_enabled()), &mut self.dynamic),
            Some(car) => car.objects_tilted(&self.interp.car, self.interp.wheels, self.interp.tilt.filter(|_| body_tilt_enabled()), [1.0; 4], &mut self.dynamic),
            None => {
                const COLORS: [[f32; 4]; 4] =
                    [[1.0, 0.1, 0.45, 1.0], [0.1, 0.8, 1.0, 1.0], [1.0, 0.85, 0.1, 1.0], [0.3, 1.0, 0.2, 1.0]];
                let fallback = [tmf_scene::Ellipsoid {
                    center: self.interp.car.position,
                    radii: [0.9, 0.5, 2.0],
                    rotation: self.interp.car.rotation,
                }];
                let ells: &[tmf_scene::Ellipsoid] =
                    if self.interp.ellipsoids.is_empty() { &fallback } else { &self.interp.ellipsoids };
                for (i, e) in ells.iter().enumerate() {
                    self.dynamic.push(DynamicObject {
                        mesh: race.gpu.sphere,
                        transform: Mat4::from_scale_rotation_translation(
                            Vec3::from_array(e.radii),
                            Quat::from_array(e.rotation).normalize(),
                            Vec3::from_array(e.center),
                        ),
                        tint: COLORS[i % COLORS.len()],
                    });
                }
            }
        }
        let s = &race.view.curr.snap;
        let p = &race.view.prev.snap;
        let race_ms = p.race_time_ms as f32 + (s.race_time_ms as f32 - p.race_time_ms as f32).max(0.0) * alpha;
        if self.interp.in_portal {
            portal_view::draw_halves(&self.sicht.shared(), &self.interp.car, 0, &mut self.dynamic, &mut self.cuts);
        }
        // Built as soon as the ghost is there, before the start signal.
        #[cfg(feature = "fv")]
        if let (Some(gfx), Some(stock), Some(packs)) = (self.gfx.as_mut(), race.stock_car.as_ref(), self.packs.as_deref()) {
            let build = |p: &Path| skin::replay_ghost_car(p, packs, stock, self.ui.settings.profile.custom_car_models);
            race_meshes::replay_cars(&mut race.gpu, race.ghost.iter().chain(&race.extra_ghosts), build, &mut gfx.scene);
        }
        // The ghosts show from the start signal on, not during the countdown.
        let started = race.sim.shared.start_phase(now) == StartPhase::Running;
        if started && let Some(gfx) = self.gfx.as_mut() {
            race_meshes::ghost_cars(&mut race.gpu, &race.ghost_models, race.ghost.iter().chain(&race.extra_ghosts), &mut gfx.scene);
        }
        self.sicht.past.clear();
        if let Some(car) = race.gpu.car.as_ref().filter(|_| started && !self.photo.hides_cars()) {
            let (show_first, game) = (self.ui.settings.profile.show_ghosts, &self.ui.settings.game);
            let mut opponent_no = 0;
            let first_ghost = self.dynamic.len();
            for g in race.ghost.iter().chain(&race.extra_ghosts) {
                opponent_no += usize::from(!g.own);
                if !ghost::is_drawn_ghost(g.own, opponent_no, show_first, game.opponents, game.max_opponents) {
                    continue;
                }
                if g.own || opponent_no == 1 {
                    self.sicht.past.extend(g.portals_at(f64::from(race_ms)));
                }
                // Medal ghosts drive with the track's skins of `Ghosts_SetRandomGhostSkin` (`skin::ghost_cars`), other
                // opponents with the skin stored in their replay.
                let recorded = || {
                    let cars = race.gpu.replay_cars.iter().filter(|_| g.has_recorded_skin());
                    cars.filter(|(p, _)| *p == g.source).find_map(|(_, c)| c.as_ref())
                };
                let car = g.car_slot.and_then(|s| race.gpu.ghost_cars[s].as_ref()).or_else(recorded).unwrap_or(car);
                if let Some((pos, rot)) = g.pose_at(f64::from(race_ms)) {
                    let pose = tmf_scene::CarState { position: pos.to_array(), rotation: rot.to_array(), ..Default::default() };
                    let own_distance = pos.distance(Vec3::from_array(self.interp.car.position));
                    if !g.own && self.too_close.hides(own_distance) {
                        continue;
                    }
                    let tint = if g.own { ghost::own_ghost_tint(own_distance) } else { ghost::OPPONENT_TINT };
                    let first = self.dynamic.len();
                    car.objects(&pose, None, tint, &mut self.dynamic);
                    if g.own {
                        self.ghost_glass = first..self.dynamic.len();
                    }
                    // Only opponents carry a name (`Ghosts_ResetGhost` creates the best-run ghost without one).
                    if !g.own {
                        use name_tag::Avatar;
                        let (name, msgid, avatar) = match g.medal {
                            Some(m) => (ghost::MEDAL_NAMES[usize::from(m.clamp(1, 4)) - 1].to_string(), true, Avatar::None),
                            None if self.hotseat.is_some() => (tmf_ui::colorcode::strip(&g.player), false, Avatar::Profile(g.player.clone())),
                            // Automated runs never show player names.
                            None if self.args.automated() => ("Ghost".to_string(), false, Avatar::File(g.avatar().to_string())),
                            None => (tmf_ui::colorcode::strip(&g.player), false, Avatar::File(g.avatar().to_string())),
                        };
                        self.tag_sources.push(name_tag::Source { pos: pos + Vec3::Y, name, msgid, avatar });
                    }
                }
            }
            self.ghost_cars = first_ghost..self.dynamic.len();
        }
        if let Some(p) = race.played.as_mut() {
            p.update(race.view.prev.snap.tick, race.view.curr.snap.tick, shown, &self.interp);
            if !self.photo.hides_cars() {
                let model = |k: usize| k.checked_sub(1).and_then(|i| race.gpu.ghost_cars.get(i)?.as_ref()).or(race.gpu.car.as_ref());
                let word = self.menu.as_ref().map_or_else(|| "Player".to_string(), |m| m.translate("Player"));
                for (k, pos) in p.draw_cars(model, body_tilt_enabled(), &mut self.dynamic, &mut self.cuts) {
                    let name = p.name(k, &word, self.args.automated());
                    self.tag_sources.push(name_tag::Source { pos: pos + Vec3::Y, name, msgid: false, avatar: name_tag::Avatar::None });
                }
                let inside = shown_mode == CamMode::Race(camera::CAM3_INTERNAL);
                self.sicht.recorded_guns(p.cars.iter(), inside.then(|| p.show.follow()), &mut self.dynamic, &mut self.cuts);
            }
            p.draw_modes(now, alpha, &mut self.dynamic);
        }
        if let Some(net) = self.net.as_mut().filter(|_| !self.photo.hides_cars()) {
            net.set_ticks(race.view.prev.snap.tick, race.view.curr.snap.tick, shown);
            net.draw(now, &self.interp.car, started, alpha, race.gpu.car.as_ref(), race.gpu.sphere, &self.sicht.shared(), &mut self.too_close, &mut self.dynamic, &mut self.cuts, &mut self.tag_sources);
        }
        if let Some(m) = race.modes.as_mut().filter(|_| !race.watching && !self.photo.hides_cars()) {
            m.set_ticks(0, race.view.prev.snap.tick, race.view.curr.snap.tick, shown);
            m.frame(now, alpha, &[&self.interp.car], std::slice::from_mut(&mut self.dynamic));
        }
        if race.split.is_none() && race.mode == Mode::Live && !self.photo.hides_cars() {
            self.sicht.guns(&[(&self.camera, &self.interp.car)], 0, now, &mut self.dynamic, &mut self.cuts);
        }
        if let Some(m) = race.split.as_mut() {
            let countdown = self.args.countdown_duration();
            let mode = race.rules.rules.mode;
            let mouse = sicht::mouse_player(&m.setup.devices);
            for (j, r) in m.riders.iter_mut().enumerate() {
                r.sight.input = self.sicht.input(&mut self.pad, Some(r.device), mouse == Some(j + 1));
                r.spinning = m.modes.as_ref().is_some_and(|g| g.spinning(j + 1));
                r.update(now, dt, countdown, mode, race.paused, m.modes.as_mut().map(|g| (g, j + 1)));
            }
            if m.spectator_shown() {
                m.spectator.update_free(dt, split::spectator_move(&m.setup.devices, &self.keys, m.spectator_full));
            }
            if race.view.run_id != m.p1_run {
                m.p1_run = race.view.run_id;
                m.p1_split = None;
            }
            let h = &race.view.race.hud;
            if let Some(sp) = m.board.observe(0, race.view.run_id, split::passed(h), h.split_ms) {
                m.p1_split = Some(sp);
            }
            for (j, r) in m.riders.iter_mut().enumerate() {
                let h = &r.view.race.hud;
                if let Some(sp) = m.board.observe(j + 1, r.view.run_id, split::passed(h), h.split_ms) {
                    r.split = Some(sp);
                }
            }
            let tilt = body_tilt_enabled();
            for v in &mut m.views {
                v.clear();
            }
            m.cuts.iter_mut().for_each(Vec::clear);
            m.views[0].extend_from_slice(&self.dynamic);
            m.cuts[0].extend_from_slice(&self.cuts);
            let portals = self.sicht.shared();
            let halves = |i: &InterpolatedCar, first: usize, out: &mut Vec<DynamicObject>, cuts: &mut portal_view::Cuts| {
                if i.in_portal {
                    portal_view::draw_halves(&portals, &i.car, first, out, cuts);
                }
            };
            for (v, cuts) in m.views.iter_mut().zip(&mut m.cuts).skip(1) {
                split::push_car(race.gpu.car.as_ref(), &self.interp, tilt, v);
                halves(&self.interp, 0, v, cuts);
            }
            for (j, r) in m.riders.iter().enumerate() {
                let car = r.car.as_ref().or(race.gpu.car.as_ref());
                let inside = r.camera.inside();
                for (k, (v, cuts)) in m.views.iter_mut().zip(&mut m.cuts).enumerate() {
                    let first = v.len();
                    if !(k == j + 1 && inside) {
                        split::push_car(car, &r.interp, tilt, v);
                    } else if let (true, Some(c)) = (r.sight.seated(&r.camera), car) {
                        c.objects_inside(&r.interp.car, r.interp.wheels, r.interp.tilt.filter(|_| tilt), v);
                    } else if sicht::seat_on() {
                        // The finish clip shows the car from outside.
                        split::push_car(car, &r.interp, tilt, v);
                    }
                    halves(&r.interp, first, v, cuts);
                }
            }
            let size = self.gfx.as_ref().map_or((1, 1), gfx::Gfx::size);
            let rects: Vec<_> = if m.modes.is_some() { m.shown(size).into_iter().map(|(_, r)| r).collect() } else { Vec::new() };
            if let Some(g) = m.modes.as_mut() {
                g.set_columns(rects.into_iter(), size.0);
                g.set_ticks(0, race.view.prev.snap.tick, race.view.curr.snap.tick, shown);
                for (j, r) in m.riders.iter().enumerate() {
                    g.set_ticks(j + 1, r.view.prev.snap.tick, r.view.curr.snap.tick, r.view.alpha_extrapolating(now));
                }
                let cars: Vec<_> = std::iter::once(&self.interp).chain(m.riders.iter().map(|r| &r.interp)).map(|i| &i.car).collect();
                g.frame(now, alpha, &cars, &mut m.views);
            }
            if !self.photo.hides_cars() {
                let players: Vec<_> =
                    std::iter::once((&self.camera, &self.interp.car)).chain(m.riders.iter().map(|r| (&r.camera, &r.interp.car))).collect();
                for (k, (v, cuts)) in m.views.iter_mut().zip(&mut m.cuts).enumerate() {
                    self.sicht.guns(&players, k, now, v, cuts);
                }
            }
            self.split_cup.show(m, &mut self.camera, Vec3::from_array(self.interp.car.position), race.gpu.car.as_ref(), now);
        }
        Some(race_ms)
    }

    /// Swaps a finished background bake in. The track was loaded with the lightmap UVs the bake was expected to need;
    /// if they fit, only the atlas changes, uploaded on a thread of its own. Else (or with `TMF_BAKE_RELOAD`) the track
    /// is reloaded (one hitch; the textures stay cached), since the UVs live in the scene's vertex buffers.
    fn poll_bake(&mut self) {
        let (Phase::Race(race), Some(gfx)) = (&mut self.phase, self.gfx.as_mut()) else { return };
        let Some(b) = race.bake.as_mut() else { return };
        let t = Instant::now();
        let mut reloaded = false;
        let (line, width, err) = if let Some(u) = &b.upload {
            let Some(r) = u.poll() else { return };
            let (line, width) = (format!("{} (atlas only)", u.line), u.width);
            let err = r.map(|lm| gfx.scene.show_lightmap(Some(lm))).err();
            (line, width, err)
        } else {
            match b.job.poll() {
                None => return,
                Some(Err(e)) => {
                    eprintln!("Lightmap bake after {:.0} s: {e}", b.job.elapsed_secs());
                    race.bake = None;
                    return;
                }
                Some(Ok((lm, line))) if gfx.has_uvs_of(&lm) && std::env::var_os("TMF_BAKE_RELOAD").is_none() => {
                    b.upload = Some(bake::Upload::start(gfx.scene.lightmap_maker(), lm, line));
                    self.swap_worst = Some((Duration::ZERO, false));
                    return;
                }
                Some(Ok((lm, line))) => {
                    gfx.scene.set_block_skins(b.skins.clone());
                    let (gpu, err) =
                        gfx.load_track(&b.scene, b.extras.as_ref(), Some(&lm), b.mood.as_ref(), b.textures.clone(), b.car.as_ref());
                    race.gpu = gpu;
                    reloaded = true;
                    (format!("{line} (whole track)"), lm.data.atlas.width, err)
                }
            }
        };
        let taken = race.bake.take();
        self.swap_worst.get_or_insert_default().1 = true;
        if reloaded {
            self.register_meshes();
        }
        let (Phase::Race(race), Some(p)) = (&mut self.phase, taken) else { return };
        self.live_marks |= livelog::mark::LOADING;
        match err {
            Some(e) => eprintln!("Lightmap not uploaded ({e}), neutral light"),
            None => {
                println!("{line} (eingetauscht in {:.0} ms)", t.elapsed().as_secs_f64() * 1e3);
                race.lightmap_info = format!(
                    "Lightmap atlas: source own, size {width}, mood {} (own bake {:.1} s, swapped in; before: {})",
                    p.job.mood,
                    p.job.elapsed_secs(),
                    race.lightmap_info.trim_start_matches("Lightmap atlas: ")
                );
                if let Some(l) = self.live.as_mut() {
                    l.set_lightmap(race.lightmap_info.clone());
                }
            }
        }
    }

    fn redraw(&mut self, el: &ActiveEventLoop) {
        if self.gfx.is_none() {
            return;
        }
        if matches!(self.phase, Phase::Editor(_)) {
            self.redraw_editor();
            return;
        }
        if matches!(self.phase, Phase::Workshop(_)) {
            self.redraw_workshop();
            return;
        }
        if self.exit {
            self.finish(el);
            return;
        }
        // A missed resize (DPI change at creation, monitor move) would draw the menus for one size onto another.
        if let Some(g) = self.gfx.as_mut() {
            g.set_render_scaling(true);
            let s = g.window.inner_size();
            if s.width > 0 && s.height > 0 && (s.width, s.height) != g.window_size() {
                g.resize(s.width, s.height);
            }
        }
        let t_frame = Instant::now();
        // The swapchain wait comes first, the state shown is sampled after it (see `Gfx::acquire_early`).
        if self.early_acquire
            && let Some(g) = self.gfx.as_mut()
        {
            g.acquire_early();
        }
        let t_start = Instant::now();
        let dt_dur = t_start.duration_since(self.last_frame);
        self.last_frame = t_start;
        if let Some((worst, done)) = &mut self.swap_worst {
            *worst = dt_dur.max(*worst);
            if *done {
                println!("Longest frame of the lightmap swap: {:.0} ms", worst.as_secs_f64() * 1e3);
                self.swap_worst = None;
            }
        }
        let now = t_start;
        let dt = dt_dur.as_secs_f32().min(0.1);
        let gap = us(t_frame.saturating_duration_since(self.last_end));
        let mut sample = FrameSample { gap: gap.saturating_sub(self.last_tail), tail: self.last_tail.min(gap), ..Default::default() };

        sample.sent_input = self.send_inputs();
        // "Press any key" takes every button of a gamepad as well (the original's load screen
        // hands the event on without looking at the device); presses before the screen is ready are dropped.
        if self.pad.take_any_press() && self.load_ready {
            self.load_ack = true;
        }
        let t_input = Instant::now();
        sample.input = us(t_input - t_start);

        self.poll_loading();
        self.poll_link(el);
        self.poll_menu(el);
        if self.catalog.poll() {
            self.ui.tracks = self.catalog.tracks.clone();
            self.ui.tracks_version = self.catalog.version;
        }
        self.poll_bake();
        self.update_settle();
        self.update_load_bar(dt);
        self.photo_frame(now);
        let race_ms = self.update_race(now, dt, &mut sample);
        self.sicht.end_frame();
        self.update_portals();
        sample.race_ms = race_ms.map_or(0, |ms| ms as i32);
        let alpha = match &self.phase {
            Phase::Race(r) => r.view.alpha(now),
            _ => 0.0,
        };
        let t_refresh = Instant::now();
        sample.refresh = us(t_refresh - t_input);

        self.update_split_mode(now);
        self.update_hud(now, alpha);
        self.hotseat_frame(now, dt);
        self.net_frame(now);
        self.ui.fps = self.title_stats.0 as f32;
        self.ui.frame_ms = self.title_stats.1 as f32;
        #[cfg(not(target_os = "android"))]
        {
            self.ui.gamepad_connected = self.ui_pad.connected();
        }
        #[cfg(target_os = "android")]
        {
            self.ui.gamepad_connected = crate::android::pad_present();
        }
        self.update_title(now);
        let t_logic = Instant::now();
        sample.logic = us(t_logic - t_refresh);

        let last_by_frames = self.args.frames.is_some_and(|n| self.counted_frames() + 1 >= n);
        let race_menu = self.race_menu_active();
        // A menu over the race owns mouse and keys: the free camera lets the cursor go and the car gets no input.
        let pointer_menu = race_menu || (matches!(self.phase, Phase::Race(_)) && (self.ui.screen == Screen::Pause || self.plugins.menu_takes_input()));
        self.look_capture(pointer_menu);
        if self.grab_state.set_menu(pointer_menu) {
            if pointer_menu {
                self.release_driving();
            }
            self.apply_grab();
        } else if self.grab_state.active() != self.grabbed && self.grab_retry.is_none_or(|t| t.elapsed() > Duration::from_millis(500)) {
            // A capture dropped behind the grab state's back (the pause screen) or refused by the OS: without this
            // the free camera would only turn again after a focus change.
            self.grab_retry = Some(Instant::now());
            self.apply_grab();
        }
        let any_blur = race_menu
            && !self.start_held()
            && self.menu.as_ref().is_some_and(|m| m.backdrop_wanted() || m.windows_blur_wanted());
        // Split screen: the renderer's own copy would hold only the last view, so the composed frame makes one of all views.
        let split_blur = any_blur && self.split_active();
        let blur = any_blur && !split_blur;
        let loading_menu = self.update_loading_menu();
        let letterbox = self.menu.as_ref().is_some_and(|m| m.letterbox());
        let original_menu = self.original_menu_active();
        let menu_on = original_menu || race_menu || loading_menu;
        let menu_state = u8::from(race_menu) | u8::from(letterbox) << 1 | u8::from(loading_menu) << 2;
        if menu_state != self.live_menu_state {
            self.live_menu_state = menu_state;
            self.live_marks |= livelog::mark::MENU;
        }
        self.plugin_frame(now);
        self.shader_pack_frame();
        let Some(gfx) = self.gfx.as_mut() else { return };
        if gfx.menu_bg.is_none()
            && let Some(m) = self.menu.as_mut()
            && let Some(data) = m.take_planet_data()
        {
            // `TMF_MENU_PLANET=0`: the still background (measurements, fallback check).
            #[cfg(feature = "fv")]
            if std::env::var_os("TMF_MENU_PLANET").is_none_or(|v| v != "0") {
                gfx.set_menu_background(&data);
            }
            let _ = &data;
            m.set_planet(gfx.menu_bg.is_some());
        }
        let planet = self.menu.as_ref().is_some_and(|m| m.planet_page()) && original_menu && !race_menu && !loading_menu;
        gfx.menu_bg_on = planet;
        gfx.scene.set_backdrop_blur(if blur { BACKDROP_BLUR } else { 0.0 });
        gfx.split_blur = split_blur;
        static BLUR_TEST: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var_os("TMF_MENU_BLUR_TEST").is_some());
        if !*BLUR_TEST {
            // Menu windows (Bgs1) show the blurred scene: the race's, or the planet's behind the pages.
            let backdrop = if blur {
                gfx.scene.backdrop_blur_view()
            } else if split_blur {
                Some(gfx.scene.split_backdrop_view())
            } else if planet {
                gfx.menu_bg.as_ref().and_then(|b| b.blur_view())
            } else {
                None
            };
            gfx.menu.set_backdrop(backdrop);
            gfx.menu.set_backdrop_linear(any_blur && gfx.srgb_surface());
        }
        // The result screen frames the scene between two bars (reference 140339).
        let size = gfx.size();
        gfx.scene.set_viewport(letterbox.then(|| tmf_render::Viewport::letterbox(size, FINISH_BAR_TOP, FINISH_BAR_BOTTOM)));
        let mut actions = Vec::new();
        let mut draw_ui = !menu_on;
        if !menu_on {
            #[cfg(not(target_os = "android"))]
            self.ui_pad.poll(&mut gfx.ui);
            #[cfg(target_os = "android")]
            crate::android::pump_ui_pad(&mut gfx.ui);
            actions = gfx.ui.frame(&self.ui);
            // egui went back to its main menu: the original menus take over again.
            if self.menu_fallback && gfx.ui.screen() == Screen::MainMenu && matches!(self.phase, Phase::Menu) {
                self.menu_fallback = false;
                self.ui.screen = Screen::MainMenu;
                draw_ui = false;
            }
        }
        // The vehicle page shows the 3D garage behind it (`garage.rs`).
        #[cfg(feature = "fv")]
        let garage_on = {
            let want = self.menu.as_ref().filter(|_| matches!(self.phase, Phase::Menu)).and_then(|m| m.garage_request());
            match want {
                Some((vehicle, zip)) => {
                    if self.garage.is_none()
                        && let (Some(p), Some(t)) = (self.packs.clone(), self.textures.get())
                    {
                        self.garage = Some(garage::Garage::new(p, t.clone()));
                    }
                    match self.garage.as_mut() {
                        Some(g) => {
                            g.show(gfx, vehicle, zip.as_deref(), self.ui.settings.profile.custom_car_models);
                            true
                        }
                        None => false,
                    }
                }
                None => {
                    if let Some(g) = self.garage.as_mut() {
                        g.hide(gfx);
                    }
                    false
                }
            }
        };
        #[cfg(not(feature = "fv"))]
        let garage_on = false;
        if let Some(m) = self.menu.as_mut() {
            m.set_garage_on(garage_on);
        }
        let hud_on = self.ui.original_hud && matches!(self.phase, Phase::Race(_));
        let show_menu = race_menu
            || hud_on
            || loading_menu
            || (self.menu.is_some() && !self.menu_fallback && matches!(self.phase, Phase::Menu) && self.ui.screen == Screen::MainMenu);
        // Horizon's plugin menu lies on a blurred copy of the game (`plugin_view.rs`), our menus included. With Blur off
        // its translucent tint would let our menu entries show through sharply, so they are hidden under it.
        let plugin_menu_over_menu = self.plugins.menu_open() && !self.plugins.menu_blurs() && matches!(self.phase, Phase::Menu);
        if plugin_menu_over_menu {
            draw_ui = false;
        }
        gfx.menu.visible = show_menu && !plugin_menu_over_menu && !self.photo.hides_hud();
        draw_ui &= !self.photo.hides_hud();
        if let Some(m) = self.menu.as_mut().filter(|_| show_menu) {
            let (w, h) = gfx.size();
            m.resize(w, h);
            let t_hud = Instant::now();
            // Split screen: the original HUD once per view, laid out for the view's size (name tags: the other players).
            let split_hud = match &self.phase {
                Phase::Race(r) if hud_on && !race_menu => r.split.as_ref().map(|sm| {
                    let cells = if sm.spectator_full { Vec::new() } else { split::cells(sm.players(), sm.setup.layout, (w, h)) };
                    let cars: Vec<Vec3> = std::iter::once(Vec3::from_array(self.interp.car.position))
                        .chain(sm.riders.iter().map(|r| Vec3::from_array(r.interp.car.position)))
                        .collect();
                    let word = m.translate("Player");
                    let names = m.shows_opponent_names();
                    cells
                        .iter()
                        .enumerate()
                        .filter_map(|(k, rect)| {
                            let v = sm.hud.get(k).cloned().flatten()?;
                            let cam = if k == 0 { &self.camera } else { &sm.riders[k - 1].camera };
                            let tags = if names {
                                let src: Vec<name_tag::Source> = cars
                                    .iter()
                                    .enumerate()
                                    .filter(|(j, _)| *j != k)
                                    .map(|(j, p)| name_tag::Source {
                                        pos: *p + Vec3::Y,
                                        name: sm.setup.name(&word, j),
                                        msgid: false,
                                        avatar: name_tag::Avatar::Profile(sm.setup.names.get(j).cloned().unwrap_or_default()),
                                    })
                                    .collect();
                                let aspect = rect[2] as f32 / rect[3].max(1) as f32;
                                name_tag::tags(&src, &cam.proj(aspect), &cam.view(), cam.pos, (rect[2] as f32, rect[3] as f32), m)
                            } else {
                                Vec::new()
                            };
                            Some((v, tags, *rect))
                        })
                        .collect::<Vec<_>>()
                }),
                _ => None,
            };
            if let Some(views) = split_hud {
                let title = match &self.phase {
                    Phase::Race(r) => r.split.as_ref().map(|sm| sm.title.clone()).unwrap_or_default(),
                    _ => Default::default(),
                };
                if let Some((list, textures)) = m.draw_split_hud(&views, (&title.0, &title.1), (w, h)) {
                    sample.hud_draw = us(t_hud.elapsed());
                    let t_set = Instant::now();
                    gfx.menu.set_list(&list, textures);
                    sample.hud_set = us(t_set.elapsed());
                }
            } else {
            // The hot seat slot of `ForceDisplayNames` starts on, unlike solo's (references `nacht-2212/hs-13`, `hs-16a`).
            let tags = if hud_on && (m.shows_opponent_names() || self.hotseat.is_some() || self.net.is_some()) {
                let aspect = gfx.scene.scene_aspect();
                name_tag::tags(&self.tag_sources, &self.camera.proj(aspect), &self.camera.view(), self.camera.pos, (w as f32, h as f32), m)
            } else {
                Vec::new()
            };
            m.set_name_tags(tags);
            if let Some((list, textures)) = m.draw() {
                sample.hud_draw = us(t_hud.elapsed());
                let t_set = Instant::now();
                gfx.menu.set_list(&list, textures);
                sample.hud_set = us(t_set.elapsed());
            }
            }
        }
        // Without focus the pointer belongs to the other window, also while it passes over ours.
        let hud_cursor = self.menu.as_mut().is_some_and(|m| {
            m.hud_tick();
            m.hud_cursor()
        });
        // ImGui draws its own pointer while the plugin menu, bar or a free plugin window is open (spec 5.2).
        let want_cursor = (race_menu || hud_cursor || gfx.ui.wants_cursor() || !matches!(self.phase, Phase::Race(_)) || !self.focused)
            && !(self.plugins.own_cursor() && self.focused);
        if !self.grabbed && self.cursor_visible != Some(want_cursor) {
            gfx.window.set_cursor_visible(want_cursor);
            self.cursor_visible = Some(want_cursor);
        }
        sample.prep = us(t_logic.elapsed());

        let in_race = matches!(self.phase, Phase::Race(_));
        let race_running = match &self.phase {
            Phase::Race(r) => r.sim.shared.start_phase(now) == StartPhase::Running || r.view.curr.snap.race_completed,
            _ => false,
        };
        // `TMF_LOADSHOT=<0..1>`: shot of the loading screen once the bar passed that fill.
        let load_shot = loading_menu
            && !self.time_shot_done
            && std::env::var("TMF_LOADSHOT").ok().and_then(|v| v.parse::<f32>().ok()).is_some_and(|f| self.load_bar >= f);
        // `TMF_COUNTSHOT=<s>`: shot of the start arch once the countdown has `s` seconds left.
        let count_shot = in_race
            && !self.time_shot_done
            && std::env::var("TMF_COUNTSHOT").ok().and_then(|v| v.parse::<f64>().ok()).is_some_and(|left| match &self.phase {
                Phase::Race(r) => matches!(r.sim.shared.start_phase(now), StartPhase::Counting(d) if d.as_secs_f64() <= left),
                _ => false,
            });
        // `TMF_TABLESHOT=<s>`: shot of the table of a cup or a match once it is up for so long. `TMF_PRAISESHOT=1`: of
        // the first points in car football.
        let table_shot = !self.time_shot_done
            && std::env::var("TMF_TABLESHOT").ok().and_then(|v| v.parse::<f32>().ok()).is_some_and(|s| self.table_since.is_some_and(|t| t.elapsed().as_secs_f32() >= s));
        let by_time = load_shot
            || count_shot
            || table_shot
            || self.praised && !self.time_shot_done && std::env::var_os("TMF_PRAISESHOT").is_some()
            || in_race
                && !self.time_shot_done
                && self.args.screenshot_time.is_some_and(|t| race_ms.is_some_and(|ms| f64::from(ms) >= t * 1000.0) && race_running);
        let mut shot_path = self.shot_request.take();
        if shot_path.is_none() && ((last_by_frames && self.args.screenshot.is_some()) || by_time) {
            shot_path = Some(self.args.screenshot.clone().unwrap_or_else(screenshot::auto_path));
        }
        if by_time {
            self.time_shot_done = true;
        }

        let t_fx = Instant::now();
        let aspect = gfx.scene.scene_aspect();
        let mut cam = tmf_render::Camera { view: self.camera.view(), proj: self.photo.project(self.camera.proj(aspect)), position: self.camera.pos };
        if let Phase::Race(r) = &self.phase
            && let Some((offset, angles)) = r.media.as_ref().and_then(media::MediaRun::shake)
        {
            cam = cam.shaken(offset, angles);
        }
        #[cfg(feature = "fv")]
        let garage_view = self.garage.as_ref().filter(|g| garage_on && g.active()).map(|g| (g.camera(aspect), g.objects()));
        #[cfg(not(feature = "fv"))]
        let garage_view: Option<(tmf_render::Camera, Vec<DynamicObject>)> = None;
        // Only after the loading screen: the renderer streams the textures while it draws the scene.
        let blank = matches!(&self.phase, Phase::Race(r) if r.settle.is_none()) && self.menu.as_ref().is_some_and(menu::MenuFront::holds_start);
        gfx.blank = blank;
        let scene = if in_race && !blank {
            Some(SceneView { camera: cam, dynamic: &self.dynamic, ghost_glass: self.ghost_glass.clone(), ghost_cars: self.ghost_cars.clone(), cuts: &self.cuts })
        } else {
            garage_view.as_ref().map(|(c, d)| SceneView { camera: *c, dynamic: d, ghost_glass: 0..0, ghost_cars: 0..0, cuts: &[] })
        };
        if let Phase::Race(r) = &mut self.phase {
            gfx.scene.set_start_lights(r.sim.shared.start_phase(now).lights());
            gfx.scene.set_media_fx(r.media.as_ref().and_then(media::MediaRun::fx).cloned());
            // The player's car projects the headlight; the renderer gates it on night/sunset itself.
            let lit = r.gpu.car.is_some();
            gfx.scene.set_headlight_pose(lit.then(|| tmf_render::CarHandle::car_matrix(&self.interp.car)));
            gfx.scene.set_trail_run(r.view.run_id, r.view.curr.snap.respawn_count);
        }
        if let Phase::Race(r) = &mut self.phase {
            let items = r.modes.as_ref().or(self.net.as_ref().and_then(|n| n.modes.as_ref())).and_then(modes::Modes::puffs).or_else(|| r.played.as_ref()?.puffs());
            if let Some(f) = r.fx.as_mut() {
                f.draw(&mut gfx.scene, &cam, r.view.alpha(now), items);
            } else if items.is_some() {
                fx::ClientFx::draw_all(&mut [], &mut gfx.scene, &cam, items);
            }
        }
        // Split screen: one scene render per player into its rectangle; particles, start lights and the headlight follow
        // each view's camera and car.
        let split_on = in_race && !blank && matches!(&self.phase, Phase::Race(r) if r.split.is_some());
        // Every player's particles and skid marks, drawn in every view: (player, effects, alpha of its simulation view).
        let mut split_fx: Vec<(usize, fx::ClientFx, f32)> = match &mut self.phase {
            Phase::Race(r) if split_on => {
                let p1 = r.fx.take().map(|f| (0, f, r.view.alpha(now)));
                let riders = r.split.as_deref_mut().into_iter().flat_map(|m| m.riders.iter_mut().enumerate());
                p1.into_iter().chain(riders.filter_map(|(j, rd)| Some((j + 1, rd.fx.take()?, rd.view.alpha(now))))).collect()
            }
            _ => Vec::new(),
        };
        let mut split_extra: Vec<(tmf_render::Camera, Option<Mat4>, tmf_render::StartLights, (u64, u32))> = Vec::new();
        let split_views: Vec<gfx::SplitView> = match &self.phase {
            Phase::Race(r) if split_on => {
                let sm = r.split.as_deref().expect("split_on");
                let lit = r.gpu.car.is_some();
                sm.shown(gfx.size())
                    .into_iter()
                    .map(|(k, rect)| {
                        let aspect = rect[2] as f32 / rect[3].max(1) as f32;
                        let p1 = |cam| (cam, &self.interp.car, r.sim.shared.start_phase(now), &r.view);
                        let (cam, car, phase, view) = match (k, sm.riders.get(k.wrapping_sub(1))) {
                            (0, _) => p1(&self.camera),
                            (_, Some(rd)) => (&rd.camera, &rd.interp.car, rd.sim.shared.start_phase(now), &rd.view),
                            (_, None) => p1(&sm.spectator),
                        };
                        let c = tmf_render::Camera { view: cam.view(), proj: cam.proj(aspect), position: cam.pos };
                        split_extra.push((c, lit.then(|| tmf_render::CarHandle::car_matrix(car)), phase.lights(), (view.run_id, view.curr.snap.respawn_count)));
                        gfx::SplitView { scene: SceneView { camera: c, dynamic: &sm.views[k], ghost_glass: 0..0, ghost_cars: 0..0, cuts: &sm.cuts[k] }, rect }
                    })
                    .collect()
            }
            _ => Vec::new(),
        };
        let split_items = match &self.phase {
            Phase::Race(r) if split_on => r.split.as_ref().and_then(|m| m.modes.as_ref()?.puffs()),
            _ => None,
        };
        let mut before = |sc: &mut tmf_render::SceneRenderer, k: usize| {
            if let Some((c, head, lights, (run, respawns))) = split_extra.get(k) {
                sc.set_start_lights(*lights);
                sc.set_headlight_pose(*head);
                sc.set_trail_run(*run, *respawns);
                if !split_fx.is_empty() || split_items.is_some() {
                    let mut cars: Vec<(&mut fx::ClientFx, f32)> = split_fx.iter_mut().map(|(_, f, a)| (f, *a)).collect();
                    fx::ClientFx::draw_all(&mut cars, sc, c, split_items);
                }
            }
        };
        let shown: Vec<usize> = match &self.phase {
            Phase::Race(r) if split_on => r.split.as_deref().map(|m| m.shown(gfx.size()).iter().map(|(k, _)| *k).collect()).unwrap_or_default(),
            Phase::Race(_) if !blank => vec![0],
            _ => Vec::new(),
        };
        gfx.portals = self.sicht.frame(&shown);
        sample.fx = us(t_fx.elapsed());
        let res = if split_views.is_empty() {
            gfx.render(scene.as_ref(), draw_ui)
        } else {
            gfx.render_split(&split_views, draw_ui, &mut before)
        };
        let t_after = Instant::now();
        self.live_marks |= livelog::marks_of(&tmf_render::activity::take());
        if shot_path.is_some() {
            self.live_marks |= livelog::mark::SHOT;
        }
        let t = gfx.times;
        sample.acquire = us(t.acquire);
        sample.encode = us(t.encode);
        sample.scene = us(t.scene);
        sample.finish = us(t.finish);
        sample.submit = us(t.submit);
        sample.present = us(t.present);
        if let Some(g) = gfx.take_gpu_timings() {
            sample.gpu = (g.total_ms * 1000.0) as u32;
        }
        let shot = match (&shot_path, &res) {
            (Some(_), FrameResult::Presented) if !split_views.is_empty() => Some(gfx.capture_split(&split_views, draw_ui, &mut before)),
            (Some(_), FrameResult::Presented) => Some(gfx.capture(scene.as_ref(), draw_ui)),
            _ => None,
        };
        let photo = match (&scene, &res) {
            (Some(s), FrameResult::Presented) if split_views.is_empty() => self.photo.after_render(gfx, s),
            _ => None,
        };
        drop(split_views);
        if let Phase::Race(r) = &mut self.phase
            && split_on
        {
            for (k, f, _) in split_fx.drain(..) {
                match k {
                    0 => r.fx = Some(f),
                    _ => {
                        if let Some(rd) = r.split.as_deref_mut().and_then(|m| m.riders.get_mut(k - 1)) {
                            rd.fx = Some(f);
                        }
                    }
                }
            }
        }
        if shot_path.is_some() && res != FrameResult::Presented {
            self.shot_request = shot_path.clone();
        }
        if let (Some(path), Some(result)) = (shot_path, shot) {
            match result {
                Ok(img) => self.queue_shot(path, img),
                Err(e) => {
                    eprintln!("Screenshot not possible: {e}");
                    self.failed = true;
                }
            }
            if by_time && self.args.frames.is_none() {
                self.finish(el);
                return;
            }
        }

        if let Some(img) = photo {
            self.save_photo(img);
        }
        if res == FrameResult::Presented {
            self.frames += 1;
            if self.menu.as_ref().is_some_and(|m| m.ready() && m.script_done()) {
                self.menu_frames += 1;
            }
            let mut settling = false;
            if let Phase::Race(r) = &mut self.phase {
                if let Some(s) = r.settle.as_mut() {
                    if s.frames == 0 && session::load_timing_enabled() {
                        let since_load = self.load_started.map_or(0.0, |t0| t0.elapsed().as_secs_f64() * 1e3);
                        println!(
                            "[load-timing] first_settle_frame: {:.1} ms since start_load (render {:.1} ms)",
                            since_load,
                            (t.encode + t.submit + t.present).as_secs_f64() * 1e3,
                        );
                    }
                    s.frames += 1;
                    settling = true;
                } else {
                    if r.frames == 0 && session::load_timing_enabled() {
                        let since_load = self.load_started.map_or(0.0, |t0| t0.elapsed().as_secs_f64() * 1e3);
                        println!(
                            "[load-timing] first_race_frame: {:.1} ms since start_load (render {:.1} ms)",
                            since_load,
                            (t.encode + t.submit + t.present).as_secs_f64() * 1e3,
                        );
                    }
                    r.frames += 1;
                    // Start the countdown only after the first frames are on screen.
                    if !r.begin_sent
                        && self.net.is_none()
                        && r.frames >= 3
                        && !r.media.as_ref().is_some_and(media::MediaRun::intro_active)
                        && !self.camera.intro_active()
                        && !self.menu.as_ref().is_some_and(menu::MenuFront::holds_start)
                        && self.hotseat.as_ref().is_none_or(|h| h.message().is_none())
                    {
                        r.begin_sent = true;
                        r.sim.send(Cmd::Begin);
                        if let Some(m) = r.split.as_mut() {
                            m.begin(Instant::now());
                        }
                        if let Some(t) = self.load_started.take() {
                            println!("Loading until the countdown: {:.2} s", t.elapsed().as_secs_f64());
                        }
                        self.late_check = Some(Instant::now());
                    }
                }
            }
            let counting = (in_race && !settling) || !self.args.direct();
            if counting {
                if self.started.is_none() {
                    self.started = Some(now);
                } else {
                    self.frame_log.push(dt_dur);
                    if in_race && !settling {
                        self.race_log.push(dt_dur);
                    }
                    if self.args.profile || self.frame_log_path.is_some() {
                        sample.total = sample.gap + sample.tail + us(t_frame.elapsed());
                        self.profile.push(sample);
                    }
                }
            }
            self.live_frame(&sample, t_frame, t_after);
            if let Some(r) = self.fps_window.push(dt_dur) {
                self.title_stats = r;
            }
            if let Some(n) = self.args.frames
                && self.counted_frames() >= n
            {
                self.finish(el);
                return;
            }
        }
        self.handle_actions(el, actions);
        self.apply_graphics();
        if let Some(g) = &self.gfx {
            g.window.request_redraw();
        }
        self.last_tail = us(t_after.elapsed());
        // From the previous frame's end: the event-loop time before `t_frame` would otherwise come on top of the limit.
        self.limit_fps(self.last_end);
        self.background_sleep();
        self.last_end = Instant::now();
    }

    /// The original's message loop (`CGbxApp`, after the frame analysis of the original executable) sleeps every frame while the
    /// window is in the background: `SleepEx(7)` while minimised (analysis of the original executable, set from `IsIconic` on WM_SIZE and
    /// on WM_KILLFOCUS/WM_ACTIVATEAPP in fullscreen), else `SleepEx(20)` without keyboard focus (analysis of the original executable,
    /// cleared on WM_KILLFOCUS). Automated runs open unfocused on purpose and are left alone. The minimised case is
    /// paced in `about_to_wait`, which also runs when no frame is drawn.
    fn background_sleep(&self) {
        if self.focused || self.args.automated() || self.minimised() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    fn minimised(&self) -> bool {
        self.gfx.as_ref().and_then(|g| g.window.is_minimized()).unwrap_or(false)
    }

    /// analysis of the original executable sets every source's gain to 0 while `s_IsApplicationMinimized`
    /// or not `s_IsApplicationFocused` (both set in `WndProc`).
    fn audible(&self) -> bool {
        self.focused && !self.minimised()
    }

    /// Applies the background mute at once: a minimised window may draw no further frame, and the volumes are
    /// otherwise only set per frame.
    fn apply_background_volumes(&mut self) {
        let audible = self.audible();
        let a = &self.ui.settings.audio;
        if let Some(u) = self.ui_sounds.as_mut() {
            sound::apply_ui_volumes(u, a, audible);
        }
        if let Phase::Race(r) = &mut self.phase
            && let Some(snd) = r.sound.as_mut()
        {
            snd.set_volumes(sound::effective_volumes(a, r.paused, audible));
        }
    }

    /// Frames that count for `--frames`: with a track on the command line only race frames.
    fn counted_frames(&self) -> u64 {
        match (&self.phase, self.args.direct()) {
            // A script on a direct race runs to its end first.
            (Phase::Race(_), true) if self.args.menu_script.is_some() && !self.menu.as_ref().is_none_or(|m| m.script_done()) => 0,
            (Phase::Race(r), true) => r.frames,
            (_, true) => 0,
            (_, false) if self.menu.is_some() && self.args.menu_script.is_some() => self.menu_frames,
            (_, false) => self.frames,
        }
    }

    /// The loading screen is up and nothing but the bake is missing.
    fn waits_for_bake(&self) -> bool {
        let Phase::Race(r) = &self.phase else { return false };
        r.settle.is_some()
            && r.bake.as_ref().is_some_and(|b| !b.job.upgrade)
            && self.gfx.as_ref().is_some_and(|g| g.scene.textures_pending() == 0)
    }

    fn limit_fps(&self, frame_start: Instant) {
        let g = &self.ui.settings.graphics;
        if g.vsync || self.args.vsync {
            return;
        }
        // Menus and the loading screen never need more than the menu cap; races keep the setting.
        let menu = matches!(self.phase, Phase::Menu | Phase::Loading { .. } | Phase::Editor(_) | Phase::Workshop(_)) || self.loading_active();
        // The phone's limit is chosen on the touch edit screen; automated runs keep the settings file's.
        #[cfg(target_os = "android")]
        let fps_limit = if self.args.automated() { g.fps_limit } else { crate::android::fps_limit() };
        #[cfg(not(target_os = "android"))]
        let fps_limit = g.fps_limit;
        let menu_limit = if self.waits_for_bake() { BAKE_FPS_LIMIT } else { MENU_FPS_LIMIT };
        let limit = match (fps_limit, menu) {
            (0, true) => menu_limit,
            (l, true) => l.min(menu_limit),
            (0, false) => return,
            (l, false) => l,
        };
        let deadline = frame_start + Duration::from_secs_f64(1.0 / f64::from(limit));
        // Windows sleeps can overshoot by a timer tick, so the last stretch spins there; elsewhere the sleep is
        // precise enough and spinning would only cost battery.
        let spin = if cfg!(windows) { Duration::from_micros(1500) } else { Duration::ZERO };
        if let Some(rest) = deadline.checked_duration_since(Instant::now()).and_then(|r| r.checked_sub(spin)) {
            std::thread::sleep(rest);
        }
        while Instant::now() < deadline {
            std::hint::spin_loop();
        }
    }
}

fn window_icon() -> Option<winit::window::Icon> {
    let img = image::load_from_memory(include_bytes!("../../../assets/brand/opentmf-icon-256.png")).ok()?.into_rgba8();
    let (w, h) = img.dimensions();
    winit::window::Icon::from_rgba(img.into_raw(), w, h).ok()
}

fn us(d: Duration) -> u32 {
    d.as_micros().min(u128::from(u32::MAX)) as u32
}

fn describe_sim(st: &sim_thread::SimStats) -> String {
    format!(
        "step(1) {} | push_input {} | tick lateness {} | {} wake-ups, {} times several ticks caught up",
        stats::describe_us(&st.step_us),
        stats::describe_us(&st.input_us),
        stats::describe_us(&st.late_us),
        st.wakes,
        st.catch_up_wakes
    )
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        #[cfg(target_os = "android")]
        if self.gfx.is_some() {
            self.android_resumed();
        }
        if self.gfx.is_some() {
            return;
        }
        let automated = self.args.automated();
        let res = self.ui.settings.graphics.resolution;
        let attrs = Window::default_attributes().with_title("OpenTMF").with_window_icon(window_icon());
        let attrs = if let Some([w, h]) = self.args.size {
            attrs.with_inner_size(PhysicalSize::new(w, h))
        } else if automated || tmf_devwin::is_agent_run() {
            attrs.with_inner_size(LogicalSize::new(1280.0, 720.0))
        } else {
            attrs.with_inner_size(PhysicalSize::new(res[0], res[1]))
        };
        let attrs = tmf_devwin::place(el, attrs, automated);
        let window = match el.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                eprintln!("Window could not be created: {e}");
                self.failed = true;
                el.exit();
                return;
            }
        };
        #[cfg(not(target_os = "android"))]
        if let Some(c) = self.packs.clone().or_else(|| tmf_paths::find_packs(None)).and_then(|p| cursor::load_game_cursor(&p))
            && let Ok(src) = winit::window::CustomCursor::from_rgba(c.rgba, c.width, c.height, c.hotspot.0, c.hotspot.1)
        {
            window.set_cursor(el.create_custom_cursor(src));
        }
        // Measurement (`TMF_MEASURE_SIZE=1`): keep the `--size` that `place` shrank to the portrait monitor; the part past
        // its right edge stays off screen, the frame costs what it costs on a 1440p screen.
        if let Some([w, h]) = self.args.size.filter(|_| std::env::var_os("TMF_MEASURE_SIZE").is_some()) {
            let _ = window.request_inner_size(PhysicalSize::new(w, h));
        }
        let present = self.args.present.as_deref().map(|m| match m {
            "immediate" => wgpu::PresentMode::Immediate,
            "mailbox" => wgpu::PresentMode::Mailbox,
            _ => wgpu::PresentMode::Fifo,
        });
        let g = &self.ui.settings.graphics;
        let opts = GfxOptions {
            vsync: g.vsync || self.args.vsync,
            present,
            frame_latency: self.args.latency.unwrap_or(2),
            backend: self.args.backend.as_deref().map(|b| match b {
                "dx12" => wgpu::Backends::DX12,
                "metal" => wgpu::Backends::METAL,
                _ => wgpu::Backends::VULKAN,
            }),
            msaa: if self.args.no_msaa { 1 } else { u32::from(g.msaa) },
            anisotropy: u16::from(g.anisotropy),
            draw_mode: if self.args.bundle {
                DrawMode::Bundles
            } else if self.args.no_indirect {
                DrawMode::Direct
            } else {
                DrawMode::Indirect
            },
        };
        let t_gfx0 = Instant::now();
        match Gfx::new(window.clone(), opts) {
            Ok(gfx) => {
                if session::load_timing_enabled() {
                    println!("[load-timing] Gfx::new: {:.1} ms", t_gfx0.elapsed().as_secs_f64() * 1e3);
                }
                let mut res: Vec<[u32; 2]> = window
                    .current_monitor()
                    .map(|m| m.video_modes().map(|v| [v.size().width, v.size().height]).collect())
                    .unwrap_or_default();
                if let Some(m) = self.menu.as_mut() {
                    m.set_video_modes(res.iter().copied());
                    m.set_msaa_levels(gfx.supported_msaa());
                }
                res.retain(|r| r[0] >= 800 && r[1] >= 600);
                res.sort_unstable();
                res.dedup();
                self.ui.video = VideoCaps {
                    resolutions: if res.is_empty() { VideoCaps::default().resolutions } else { res },
                    max_msaa: gfx.max_msaa(),
                    max_anisotropy: 16,
                };
                self.gfx = Some(gfx);
            }
            Err(e) => {
                eprintln!("Renderer could not be created: {e}");
                self.failed = true;
                el.exit();
                return;
            }
        }
        if let Some(n) = self.args.split {
            let layout = self.args.split_layout.as_deref().and_then(split::Layout::from_name).unwrap_or_default();
            let pads = self.pad.device_ids();
            let devices = match split::default_devices(n, &pads) {
                Err(_) if self.args.automated() => Ok(vec![split::Device::Scripted; n]),
                r => r,
            };
            match devices {
                Ok(devices) => {
                    // Automated runs drive every player with `TMF_DRIVE`, each later than the one before.
                    let stagger_ms = if self.args.automated() {
                        std::env::var("TMF_SPLIT_STAGGER_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(1500)
                    } else {
                        0
                    };
                    let names = split::automated_names(devices.len());
                    let mode = split_mode::automated();
                    // How the modes play, as set in the menu; the track or `TMF_EXPERIMENT` says which.
                    let extra = tmf_modes::options::RaceModes { options: self.ui.settings.race_modes.split.options.clone(), ..Default::default() };
                    self.split_next = Some(split::Setup { layout, devices, names, mode, extra, stagger_ms });
                }
                Err(e) => {
                    eprintln!("Split screen: {e}");
                    self.failed = true;
                    el.exit();
                    return;
                }
            }
        }
        // Before a direct load: its loader thread asks the plugins' settings for the resource pack.
        self.plugins = plugin_host::PluginHost::start(self.packs.as_deref(), self.args.safe_mode, self.args.automated());
        self.net = match net_play::start(&self.args, &self.ui.settings.profile.nickname, self.packs.as_deref()) {
            Ok(n) => n,
            Err(e) => {
                eprintln!("Network: {e}");
                self.failed = true;
                el.exit();
                return;
            }
        };
        if self.args.direct() && self.net.is_none() {
            let req = TrackRequest::from_args(&self.args, self.packs.clone());
            self.hotseat = hotseat_race::forced(self.args.automated());
            // Driving live on a replay's track: the replay itself is the ghost.
            let ghost = req
                .path
                .clone()
                .filter(|p| !req.mock && !sim_factory::is_challenge(p) && sim_factory::effective_mode(&req) == Mode::Live)
                .map(GhostSource::from);
            let ghosts = self.with_own_run(&req, ghost);
            self.load_with_ghosts(req, ghosts, false);
        }
        self.apply_graphics();
        shader_packs::force(self.args.shader_pack.as_deref());
        self.plugin_script = plugin_script::PluginScript::from_env(self.args.automated());
        self.instance = handover::listen(&self.args);
        self.last_frame = Instant::now();
        self.last_end = self.last_frame;
        window.request_redraw();
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        #[cfg(target_os = "android")]
        if self.android_event(el, _id, &event) {
            return;
        }
        if matches!(event, WindowEvent::Focused(true)) {
            self.reread_controls();
        }
        if matches!(event, WindowEvent::CloseRequested) && self.unsaved_holds_close(el) {
            return;
        }
        if matches!(self.phase, Phase::Workshop(_)) {
            self.workshop_event(el, &event);
            return;
        }
        if let Phase::Editor(ed) = &mut self.phase {
            match &event {
                WindowEvent::CloseRequested => self.finish(el),
                WindowEvent::RedrawRequested => self.redraw(el),
                _ => {
                    if let WindowEvent::Resized(size) = &event
                        && let Some(g) = &mut self.gfx
                    {
                        g.resize(size.width, size.height);
                    }
                    if !self.plugins.window_event(&event) && ed.on_window_event(&event) == tmf_editor_app::Status::Exit {
                        self.leave_editor();
                    }
                }
            }
            if let WindowEvent::Focused(f) = event {
                self.focused = f;
                self.apply_background_volumes();
            }
            return;
        }
        if is_any_key_press(&event)
            && let Some(n) = self.net.as_mut()
        {
            n.touched();
        }
        // Also from the Control key events themselves: winit's modifier state comes from the system keyboard state,
        // which posted key messages (automated runs) do not change.
        match &event {
            WindowEvent::ModifiersChanged(mods) => self.ctrl_held = mods.state().control_key(),
            WindowEvent::KeyboardInput { event: k, .. } if matches!(k.physical_key, PhysicalKey::Code(KeyCode::ControlLeft | KeyCode::ControlRight)) => {
                self.ctrl_held = k.state == ElementState::Pressed;
            }
            WindowEvent::Focused(false) => self.ctrl_held = false,
            _ => {}
        }
        self.photo.observe(&event);
        if self.plugins.window_event(&event) || self.photo_event(&event) || self.modes_page_key(&event) {
            return;
        }
        if self.load_ready && is_any_key_press(&event) {
            self.load_ack = true;
            return;
        }
        if self.chat_event(&event) {
            return;
        }
        if let WindowEvent::DroppedFile(f) = &event {
            self.dropped.push(f.clone());
        }
        let menu_on = self.original_menu_active() || self.race_menu_active();
        // What photo mode hides takes no input.
        let hidden = self.photo.hides_hud();
        if menu_on && !hidden && self.menu.as_ref().is_some_and(|m| m.ready()) && self.menu_window_event(el, &event) {
            return;
        }
        if !menu_on && self.look_pointer(&event) {
            return;
        }
        if !menu_on && !hidden && self.net.is_some() && self.panel_event(&event) {
            return;
        }
        // The system overlay over the race HUD follows the pointer (events stay with the race as well).
        if !menu_on && !hidden && matches!(self.phase, Phase::Race(_)) && self.menu.as_ref().is_some_and(|m| m.ready()) {
            use tmf_menu::interact::Input;
            let input = match &event {
                WindowEvent::CursorMoved { position, .. } => {
                    self.menu_cursor = [position.x as f32, position.y as f32];
                    Some(Input::PointerMove(self.menu_cursor))
                }
                WindowEvent::MouseInput { state, button: winit::event::MouseButton::Left, .. } => {
                    Some(if *state == ElementState::Pressed { Input::PointerDown(self.menu_cursor) } else { Input::PointerUp(self.menu_cursor) })
                }
                _ => None,
            };
            if let Some(input) = input {
                let reqs = self.menu.as_mut().map(|m| m.hud_pointer(input)).unwrap_or_default();
                self.menu_requests(el, reqs);
            }
        }
        match &event {
            WindowEvent::MouseInput { state, button: winit::event::MouseButton::Right, .. } => {
                self.free_look = *state == ElementState::Pressed;
                if self.split_spectator().is_some() {
                    self.want_grab(self.free_look && !menu_on);
                }
            }
            WindowEvent::Focused(false) => {
                self.free_look = false;
                if self.split_spectator().is_some() {
                    self.want_grab(false);
                }
            }
            _ => {}
        }
        let consumed = match self.gfx.as_mut() {
            Some(_) if menu_on || hidden => false,
            Some(g) => {
                let w = g.window.clone();
                g.ui.on_window_event(&w, &event)
            }
            None => false,
        };
        match event {
            WindowEvent::CloseRequested => self.finish(el),
            WindowEvent::Resized(size) => {
                if let Some(g) = &mut self.gfx {
                    g.resize(size.width, size.height);
                }
                self.apply_background_volumes();
            }
            WindowEvent::Focused(f) => {
                self.focused = f;
                if !f {
                    self.pad.release_all();
                    self.release_driving();
                }
                // The OS drops the cursor capture with the focus (also on minimise): apply it again on return.
                self.grab_state.set_focused(f);
                self.apply_grab();
                self.apply_background_volumes();
            }
            WindowEvent::Occluded(_) => self.apply_background_volumes(),
            WindowEvent::MouseWheel { delta, .. } if !consumed && !menu_on && self.focused => {
                let y = match delta {
                    winit::event::MouseScrollDelta::LineDelta(_, y) => y,
                    winit::event::MouseScrollDelta::PixelDelta(p) => p.y as f32,
                };
                if let Some(c) = self.flown_camera() {
                    c.wheel_fov(y);
                }
            }
            WindowEvent::KeyboardInput { event, .. } if !consumed => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    let pressed = event.state == ElementState::Pressed;
                    if pressed && !event.repeat && self.keys.map().actions(code).any(|a| a == Action::Screenshot) {
                        self.shot_request = Some(screenshot::key_path());
                    } else if pressed && menu_on {
                        // Keys the open menu does not use do nothing in the race behind it (releases still count).
                    } else if matches!(self.phase, Phase::Race(_)) && self.ui.screen == Screen::Race {
                        self.on_race_key(code, pressed, event.repeat);
                    }
                }
            }
            WindowEvent::RedrawRequested => self.redraw(el),
            _ => {}
        }
    }

    #[cfg(target_os = "android")]
    fn suspended(&mut self, el: &ActiveEventLoop) {
        self.android_suspended(el);
    }

    fn device_event(&mut self, _el: &ActiveEventLoop, _id: DeviceId, event: DeviceEvent) {
        if self.look_mouse(&event) {
            return;
        }
        if let DeviceEvent::MouseMotion { delta } = event
            && self.free_look
            && self.grabbed
            && self.focused
            && !self.race_menu_active()
        {
            let height = self.gfx.as_ref().map_or(1080.0, |g| g.window.inner_size().height as f32);
            let roll = self.keys.is_held(KeyCode::ControlLeft) || self.keys.is_held(KeyCode::ControlRight);
            if let Some(c) = self.flown_camera() {
                c.mouse_look(delta.0 as f32, delta.1 as f32, height, roll);
            }
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        #[cfg(target_os = "android")]
        if crate::android::suspended() {
            el.set_control_flow(ControlFlow::Wait);
            return;
        }
        self.poll_video();
        self.poll_hand_over();
        self.poll_plugin_controls(el);
        self.run_plugin_script(el);
        self.take_dropped(el);
        self.modes_page_frame();
        if self.poll_editor() {
            el.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(250)));
            return;
        }
        // Minimised: the original's loop sleeps 7 ms per pass (see `background_sleep`).
        if !self.focused && !self.args.automated() && self.minimised() {
            el.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(7)));
        } else {
            el.set_control_flow(ControlFlow::Poll);
        }
        // A window nobody sees may get no frame, but the server still waits for this player's finish.
        if self.net.is_some() && self.last_frame.elapsed() > net_play::HIDDEN {
            self.net_frame(Instant::now());
        }
        if let Some(g) = &self.gfx {
            g.window.request_redraw();
        }
    }
}

/// The HUD's best time falls back to a ghost's time only when the ghost is the player's own run; a chosen opponent's
/// (e.g. downloaded) time is not the player's best.
/// Digit of the countdown with `left` of `total` to go: three equal thirds 3, 2, 1
/// (index = elapsed * 3 / duration).
pub(crate) fn countdown_digit(total: Duration, left: Duration) -> u8 {
    let total = total.as_secs_f64();
    if total <= 0.0 {
        return 1;
    }
    let index = ((total - left.as_secs_f64().min(total)) * 3.0 / total).floor() as u8;
    3 - index.min(2)
}

/// "Press any key" on the loading screen: a key, a mouse button or a finger touching down (a phone sends touches; the
/// Android layer also turns them into mouse presses, this takes them straight).
fn is_any_key_press(event: &WindowEvent) -> bool {
    match event {
        WindowEvent::KeyboardInput { event: e, .. } => e.state == ElementState::Pressed && !e.repeat,
        WindowEvent::MouseInput { state, .. } => *state == ElementState::Pressed,
        WindowEvent::Touch(t) => t.phase == winit::event::TouchPhase::Started,
        _ => false,
    }
}

/// How long [`App::hud_message`] stays.
const MESSAGE_SHOW: Duration = Duration::from_secs(4);

fn is_replay(p: &std::path::Path) -> bool {
    p.file_name().is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().ends_with(".replay.gbx"))
}

fn own_ghost_time(ghost: Option<(bool, Option<u32>)>) -> Option<u32> {
    ghost.filter(|(own, _)| *own).and_then(|(_, ms)| ms)
}

/// The race HUD is on: while driving, and under the race menu. Not under that of a split screen, which would show the
/// HUD of the first player over all views.
fn hud_on_screen(screen: Screen, split: bool, replay: bool) -> bool {
    screen == Screen::Race || screen == Screen::Pause && !split && !replay
}

/// The original race dialog gets the input: dialogs over the running race (result, quick opponent choice after
/// loading) while the race screen stays, the pause menu and its pages over the pause screen.
fn race_dialog_takes_input(in_race: bool, screen: Screen, over_race: bool) -> bool {
    in_race && screen == if over_race { Screen::Race } else { Screen::Pause }
}

/// The baker (`bake.rs`) reads `TMF_LIGHTMAP_QUALITY`; the setting goes there before any thread exists.
/// An explicit variable wins, automated runs (default settings) leave it alone.
fn export_lightmap_quality(settings: &Settings) {
    if std::env::var_os("TMF_LIGHTMAP_QUALITY").is_none() && settings.graphics.lightmap_quality != Graphics::default().lightmap_quality {
        // SAFETY: called first in main(), before the event loop and every worker thread.
        unsafe { std::env::set_var("TMF_LIGHTMAP_QUALITY", settings.graphics.lightmap_quality.env_value()) };
    }
}

fn main() -> ExitCode {
    // Before everything that looks for the player's settings, windows or other running clients.
    #[cfg(feature = "mods")]
    tmf_paths::set_edition(tmf_paths::Edition::Mods);
    #[cfg(all(feature = "fv", feature = "mods"))]
    if let Some(code) = modes::service::asked(std::env::args_os().skip(1)) {
        return code;
    }
    tmf_devwin::attach_parent_console();
    let args = match Args::parse(std::env::args().skip(1)) {
        Ok(a) => a,
        Err(msg) => {
            if msg.starts_with("tmf-client [") {
                println!("{msg}");
                return ExitCode::SUCCESS;
            }
            eprintln!("{msg}");
            return ExitCode::from(2);
        }
    };
    let mut args = args;
    if let Some(code) = einbindung::run(&mut args) {
        return code;
    }
    if handover::hand_over(&args) {
        return ExitCode::SUCCESS;
    }
    #[cfg(feature = "mods")]
    if !args.automated()
        && let Err(e) = tmf_paths::take_over_data()
    {
        eprintln!("Settings and profiles not taken over: {e}");
    }
    handover::write_install_json(&args);
    crash::install();
    track3d::prepare(&mut args);
    #[cfg(all(feature = "fv", feature = "mods"))]
    tmf_track3d::pieces::physics::install();
    // Automated runs never write the user's settings and use the defaults; `TMF_SETTINGS=<file>` reads a settings
    // file instead (measurements with the player's real graphics options).
    let (settings, settings_path) = if args.automated() {
        match std::env::var_os("TMF_SETTINGS").map(PathBuf::from) {
            Some(p) => (
                Settings::load(&p).unwrap_or_else(|e| {
                    eprintln!("{e}");
                    Settings::default()
                }),
                None,
            ),
            None => (Settings::default(), None),
        }
    } else {
        let path = Settings::default_path();
        let mut s = Settings::load(&path).unwrap_or_else(|e| {
            eprintln!("{e}");
            Settings::default()
        });
        #[cfg(feature = "fv")]
        if let Some(packs) = packs::find(args.packs.as_deref())
            && profile_keys::adopt(&mut s, &packs)
            && let Err(e) = s.save(&path)
        {
            eprintln!("{e}");
        }
        (s, Some(path))
    };
    export_lightmap_quality(&settings);
    let _timer = platform::HighResTimer::begin();
    platform::raise_current_thread_priority();

    let event_loop = match EventLoop::new() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("Ereignisschleife: {e}");
            return ExitCode::FAILURE;
        }
    };
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = App::new(args, settings, settings_path);
    app.apply_controls();
    if let Err(e) = event_loop.run_app(&mut app) {
        eprintln!("Ereignisschleife: {e}");
        return ExitCode::FAILURE;
    }
    let failed = app.failed;
    drop(app);
    // As the editor does (`tmf-editor-app`, `exit`): the detached loader threads may still be inside the physics library or
    // the driver while the C++ static destructors free what they use. Windows ends them first, Unix does not (#21).
    #[cfg(unix)]
    {
        use std::io::Write;
        let _ = std::io::stdout().flush();
        // SAFETY: `_exit` has no preconditions; nothing has to run after it.
        unsafe { libc::_exit(failed.into()) }
    }
    #[cfg(not(unix))]
    if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

/// Score table of the original profile behind the active local profile (see [`profiles::original_scores`]).
fn active_original_scores(profiles: &dyn profiles::ProfileBackend) -> Option<tmf_account::scores::PlayerScores> {
    let active = profiles.active();
    profiles.list().into_iter().find(|e| e.id == active).and_then(|e| profiles::original_scores(&e))
}

#[cfg(test)]
mod tests {
    #[test]
    fn foreign_ghost_time_is_not_the_best_time() {
        use super::own_ghost_time;
        assert_eq!(own_ghost_time(Some((true, Some(24_540)))), Some(24_540));
        assert_eq!(own_ghost_time(Some((false, Some(24_540)))), None);
        assert_eq!(own_ghost_time(Some((true, None))), None);
        assert_eq!(own_ghost_time(None), None);
    }

    use super::*;

    #[test]
    fn loading_screen_takes_a_touch_like_a_key() {
        use winit::dpi::PhysicalPosition;
        use winit::event::{Touch, TouchPhase};
        // SAFETY: the dummy id is only compared for its phase here.
        let device_id = unsafe { DeviceId::dummy() };
        let touch = |phase| WindowEvent::Touch(Touch { device_id, phase, location: PhysicalPosition::new(10.0, 10.0), force: None, id: 0 });
        assert!(is_any_key_press(&touch(TouchPhase::Started)));
        assert!(!is_any_key_press(&touch(TouchPhase::Moved)));
        assert!(!is_any_key_press(&touch(TouchPhase::Ended)));
        let mouse = |state| WindowEvent::MouseInput { device_id, state, button: winit::event::MouseButton::Left };
        assert!(is_any_key_press(&mouse(ElementState::Pressed)));
        assert!(!is_any_key_press(&mouse(ElementState::Released)));
        assert!(!is_any_key_press(&WindowEvent::Focused(true)));
    }

    #[test]
    fn video_dialog_values_reach_the_exporter() {
        use super::{menu::VideoParams, video_args};
        let p = VideoParams { width: 1280, height: 720, fps: 30, audio: true, hq: true, samples: 3, motion_blur: true };
        let prefs = tmf_video::VideoPrefs { shutter_deg: 180, ..Default::default() };
        let a = video_args(&p, &prefs, 12.5).join(" ");
        assert_eq!(
            a,
            "--video-size 1280x720 --video-fps 30 --video-secs 12.50 --video-ss 3 --video-mb 9 --video-shutter 180 --video-audio \
             --video-codec h264 --video-quality 80 --video-encoder hw --video-linear"
        );
        // Blur needs more than 2 samples and Video HQ; without audio the flag is absent.
        let b = video_args(&VideoParams { samples: 2, audio: false, ..p }, &prefs, 1.0).join(" ");
        assert!(b.starts_with("--video-size 1280x720 --video-fps 30 --video-secs 1.00 --video-ss 2 --video-codec"), "{b}");
        assert!(!b.contains("--video-shutter"));
        let c = video_args(&VideoParams { hq: false, ..p }, &prefs, 1.0).join(" ");
        assert!(c.contains("--video-ss 1") && !c.contains("--video-mb"));
        // Discord: a fixed bitrate instead of the quality; HEVC 10 bit for "Small".
        let mut d = tmf_video::VideoPrefs::default();
        d.apply_preset(tmf_video::UsePreset::Discord);
        assert!(video_args(&p, &d, 1.0).join(" ").contains("--video-bitrate 8 --video-encoder hw"));
        d.apply_preset(tmf_video::UsePreset::Small);
        assert!(video_args(&p, &d, 1.0).join(" ").contains("--video-codec hevc --video-quality 70 --video-10bit"));
    }

    #[test]
    fn countdown_shows_three_equal_thirds() {
        let total = Duration::from_millis(2500);
        let at = |elapsed_ms: u64| countdown_digit(total, total - Duration::from_millis(elapsed_ms));
        assert_eq!(at(0), 3);
        assert_eq!(at(833), 3);
        assert_eq!(at(834), 2);
        assert_eq!(at(1666), 2);
        assert_eq!(at(1667), 1);
        assert_eq!(at(2499), 1);
        assert_eq!(countdown_digit(total, Duration::from_secs(9)), 3);
    }

    #[test]
    fn quick_opponent_choice_takes_input_after_focus_loss() {
        // Track loaded, quick choice open over the race (no pause screen): the dialog gets keys, clicks and pad.
        assert!(race_dialog_takes_input(true, Screen::Race, true));
        // Focus away and back changes neither the screen nor the dialog, so the routing stays.
        let mut grab = camera::GrabState::new(true);
        grab.set_focused(false);
        grab.set_focused(true);
        assert!(!grab.active(), "the chase camera never captures the cursor");
        assert!(race_dialog_takes_input(true, Screen::Race, true));
        // The pause menu only over the pause screen; outside a race nothing.
        assert!(race_dialog_takes_input(true, Screen::Pause, false));
        assert!(!race_dialog_takes_input(true, Screen::Race, false));
        assert!(!race_dialog_takes_input(false, Screen::Race, true));
    }

    #[test]
    fn race_hud_stays_under_the_race_menu() {
        assert!(hud_on_screen(Screen::Race, false, false) && hud_on_screen(Screen::Pause, false, false));
        assert!(hud_on_screen(Screen::Race, true, false));
        assert!(!hud_on_screen(Screen::Pause, true, false), "split screen: not the HUD of the first player over all views");
        assert!(hud_on_screen(Screen::Race, false, true), "the controls of the replay viewer");
        assert!(!hud_on_screen(Screen::Pause, false, true));
        assert!(!hud_on_screen(Screen::MainMenu, false, false));
    }

    #[test]
    fn direct_start_takes_garage_skin_from_stored_profile() {
        let mut stored = tmf_ui::settings::Profile::default();
        stored.skins.insert("StadiumCar".into(), "Garage.zip".into());
        stored.skins.insert("BayCar".into(), "Stored.zip".into());
        let mut current = tmf_ui::settings::Profile::default();
        current.skins.insert("BayCar".into(), "Current.zip".into());
        let s = chosen_skins(&current, Some(stored));
        assert_eq!(s["StadiumCar"], "Garage.zip");
        assert_eq!(s["BayCar"], "Current.zip");
        assert!(chosen_skins(&current, None).len() == 1);
    }

    #[test]
    fn fullscreen_never_in_agent_runs() {
        assert!(fullscreen_mode(true, false).is_some());
        assert!(fullscreen_mode(true, true).is_none());
        assert!(fullscreen_mode(false, false).is_none());
    }

    #[test]
    fn start_camera_follows_args_then_settings() {
        let mut s = Settings::default();
        let a = Args::default();
        assert_eq!(start_view(&a, &s), CamMode::Race(RaceCamera::Close));
        s.camera.default_view = CameraView::Far;
        assert_eq!(start_view(&a, &s), CamMode::Race(RaceCamera::Far));
        let a = Args { camera: Some("chase".into()), ..Default::default() };
        assert_eq!(start_view(&a, &s), CamMode::Chase);
    }

    #[test]
    fn menu_screens_from_args() {
        assert_eq!(menu_screen(None), Screen::MainMenu);
        assert_eq!(menu_screen(Some("tracks")), Screen::TrackSelect);
        // The egui settings page is gone from the game (settings live in the launcher).
        assert_eq!(menu_screen(Some("settings")), Screen::MainMenu);
    }
}
