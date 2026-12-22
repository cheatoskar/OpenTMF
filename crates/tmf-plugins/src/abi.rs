//! `repr(C)` mirror of `docs/plugin-api/opentmf_plugin.h` (ABI 1.1). The layout test (`tests/host.rs`) compares sizes
//! and offsets with what the C compiler sees (`otmf_abi_layout`).
#![allow(non_camel_case_types, dead_code)]

use std::ffi::{c_char, c_void};

pub const OTMF_ABI: u32 = 1;
pub const OTMF_ABI_MINOR: u32 = 1;
pub const OTMF_IMGUI_VERSION_NUM: i32 = 19150;
pub const OTMF_GAME_OPENTMF: u32 = 0x20;

pub const OTMF_VARIANT_UNKNOWN: u32 = 0;
pub const OTMF_VARIANT_NATIONS: u32 = 1;
pub const OTMF_VARIANT_UNITED: u32 = 2;

pub const CAP_MENU: u32 = 0x01;
pub const CAP_OVERLAY: u32 = 0x02;
pub const CAP_GAME_EVENTS: u32 = 0x08;
pub const CAP_GAME_CONTROL: u32 = 0x10;
pub const CAP_NETWORK: u32 = 0x20;
pub const CAP_SHADER: u32 = 0x40;
pub const CAP_FRAME: u32 = 0x80;
pub const CAP_MENU_ENTRY: u32 = 0x100;

pub const FLAG_SOLO_ONLY: u32 = 0x01;
pub const FLAG_ONLINE_OK: u32 = 0x02;
pub const FLAG_LIVE_TOGGLE: u32 = 0x04;

pub type OtmfResult = i32;
pub const OK: i32 = 0;
pub const ERR_NOT_SUPPORTED: i32 = -1;
pub const ERR_WRONG_STATE: i32 = -2;
pub const ERR_INVALID_ARG: i32 = -4;
pub const ERR_FAILED: i32 = -5;
pub const ERR_BUSY: i32 = -6;
pub const ERR_PERMISSION: i32 = -8;
pub const ERR_WRONG_THREAD: i32 = -9;

pub const STATE_UNKNOWN: u32 = 0;
pub const STATE_MAIN_MENU: u32 = 1;
pub const STATE_SOLO_RACE: u32 = 2;
pub const STATE_END_RACE: u32 = 3;
pub const STATE_EDITOR: u32 = 5;
pub const STATE_REPLAY: u32 = 6;
pub const STATE_LOADING: u32 = 7;

pub const MODE_UNKNOWN: u32 = 0;
pub const MODE_SOLO: u32 = 1;
pub const MODE_EDITOR_TEST: u32 = 3;
pub const MODE_REPLAY: u32 = 4;
pub const MODE_HOT_SEAT: u32 = 5;
pub const MODE_SPLIT_SCREEN: u32 = 6;

pub const EVENT_MAP_LOADED: u32 = 1;
pub const EVENT_RACE_START: u32 = 2;
pub const EVENT_RESPAWN: u32 = 3;
pub const EVENT_CHECKPOINT: u32 = 4;
pub const EVENT_FINISH: u32 = 5;
pub const EVENT_RACE_END: u32 = 6;
pub const EVENT_MENU_ENTERED: u32 = 7;
pub const EVENT_REPLAY_SAVED: u32 = 8;
pub const EVENT_ONLINE_CHANGED: u32 = 9;
pub const EVENT_GAME_STATE: u32 = 10;
pub const EVENTS_ALL_PLAYERS: u32 = 0x01;

pub const CAR_FOLLOWED: i32 = -1;
pub const CAR_VALID: u32 = 0x01;
pub const CAR_REPLAY: u32 = 0x02;
pub const CAR_FINISHED: u32 = 0x04;
pub const CAR_RUNNING: u32 = 0x08;

pub const GHOST_ADDED_BY_ME: u32 = 0x01;
pub const GHOST_PERSONAL: u32 = 0x02;

pub const TOAST_INFO: u32 = 0;
pub const TOAST_OK: u32 = 1;
pub const TOAST_WARN: u32 = 2;
pub const TOAST_ERROR: u32 = 3;
pub const TOAST_IMPORTANT: u32 = 0x01;

pub const LOG_DEBUG: i32 = 0;
pub const LOG_INFO: i32 = 1;
pub const LOG_WARN: i32 = 2;
pub const LOG_ERROR: i32 = 3;

pub const FRAME_BACKGROUND: u32 = 0x01;
pub const FRAME_LOADING: u32 = 0x02;
pub const FRAME_FIRST: u32 = 0x04;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OtmfMapInfo {
    pub size: u32,
    pub path: *const c_char,
    pub uid: *const c_char,
    pub name: *const c_char,
    pub author: *const c_char,
    pub environment: *const c_char,
    pub author_time: i32,
    pub gold_time: i32,
    pub silver_time: i32,
    pub bronze_time: i32,
    pub play_mode: u32,
    pub author_score: i32,
    pub is_stunts: u32,
    pub name_formatted: *const c_char,
    pub mood: *const c_char,
    pub map_type: *const c_char,
    pub laps: i32,
    pub checkpoint_count: i32,
    pub comments: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OtmfEvent {
    pub size: u32,
    pub type_: u32,
    pub play_mode: u32,
    pub time_ms: i32,
    pub checkpoint_index: i32,
    pub respawns: i32,
    pub is_local_player: u32,
    pub is_pb: u32,
    pub end_screen: u32,
    pub is_online: u32,
    pub game_state: u32,
    pub map: *const OtmfMapInfo,
    pub path: *const c_char,
    pub source: *const c_char,
    pub player_index: i32,
    pub lap: i32,
    pub speed_kmh: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct OtmfCarState {
    pub size: u32,
    pub flags: u32,
    pub player_index: i32,
    pub race_time_ms: i32,
    pub steer: f32,
    pub gas: f32,
    pub brake: f32,
    pub speed_kmh: f32,
    pub gear: i32,
    pub rpm: f32,
    pub checkpoints_passed: i32,
    pub respawns: i32,
    pub lap: i32,
    pub stunt_score: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OtmfGhostInfo {
    pub size: u32,
    pub flags: u32,
    pub finish_ms: i32,
    pub checkpoint_count: i32,
    pub name: [c_char; 64],
    pub source: [c_char; 512],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OtmfGameInfo {
    pub size: u32,
    pub game: u32,
    pub game_name: *const c_char,
    pub host_version: *const c_char,
    pub platform: *const c_char,
    pub language: *const c_char,
    pub game_folder: *const c_char,
    pub user_folder: *const c_char,
    pub install_folder: *const c_char,
    pub variant: u32,
    pub safe_mode: u32,
    pub plugins_folder: *const c_char,
    pub scripts_folder: *const c_char,
    pub environments: u32,
}

pub type OtmfDrawFn = Option<unsafe extern "C" fn(user: *mut c_void)>;
pub type OtmfCallback = Option<unsafe extern "C" fn(user: *mut c_void)>;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OtmfPanelDef {
    pub size: u32,
    pub key: *const c_char,
    pub title: *const c_char,
    pub icon: u32,
    pub flags: u32,
    pub draw: OtmfDrawFn,
    pub user: *mut c_void,
    pub default_x: f32,
    pub default_y: f32,
    pub default_w: f32,
    pub default_h: f32,
    pub default_bg: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OtmfToast {
    pub size: u32,
    pub kind: u32,
    pub title: *const c_char,
    pub text: *const c_char,
    pub icon: u32,
    pub duration_ms: u32,
    pub flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct OtmfColor {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

/// Opaque on the Rust side: filled and owned by the C++ half (horizon-ui-core). Only its size is needed here.
#[repr(C)]
pub struct OtmfStyle {
    _private: [u8; 0],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct OtmfUiMetrics {
    pub size: u32,
    pub scale: f32,
    pub content_scale: f32,
    pub display_w: f32,
    pub display_h: f32,
    pub menu_w: f32,
    pub menu_h: f32,
    pub page_w: f32,
    pub page_h: f32,
    pub dpi_scale: f32,
    pub view_count: i32,
    pub view_x: f32,
    pub view_y: f32,
    pub view_w: f32,
    pub view_h: f32,
    pub touch: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OtmfVideoFrame {
    pub size: u32,
    pub kind: u32,
    pub serial: u32,
    pub time_ms: i32,
    pub width: f32,
    pub height: f32,
    pub scale: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OtmfMenuEntry {
    pub size: u32,
    pub slot: *const c_char,
    pub key: *const c_char,
    pub label: *const c_char,
    pub activate: OtmfCallback,
    pub user: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OtmfHttpHeader {
    pub name: *const c_char,
    pub value: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OtmfHttpRequest {
    pub size: u32,
    pub method: *const c_char,
    pub url: *const c_char,
    pub headers: *const OtmfHttpHeader,
    pub header_count: u32,
    pub body: *const c_void,
    pub body_len: u32,
    pub flags: u32,
    pub timeout_ms: u32,
    pub max_body: u32,
    pub max_redirects: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OtmfHttpResponse {
    pub size: u32,
    pub request_id: u64,
    pub status: i32,
    pub final_url: *const c_char,
    pub redirects: u32,
    pub headers: *const OtmfHttpHeader,
    pub header_count: u32,
    pub body: *const c_void,
    pub body_len: u32,
    pub waited_ms: u32,
}

pub type OtmfHttpCallback = Option<unsafe extern "C" fn(user: *mut c_void, response: *const OtmfHttpResponse)>;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct OtmfFrameInfo {
    pub size: u32,
    pub flags: u32,
    pub frame_index: u64,
    pub cpu_frame_ms: f64,
    pub gpu_frame_ms: f64,
    pub present_ms: f64,
    pub present_interval_ms: f64,
    pub limiter_wait_ms: f64,
    pub width: u32,
    pub height: u32,
}

pub const VIEW_IMAGE_MAX: u32 = 2048;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OtmfViewImage {
    pub size: u32,
    pub result: OtmfResult,
    pub width: u32,
    pub height: u32,
    pub row_bytes: u32,
    pub rgba: *const c_void,
}

pub type OtmfViewImageCallback = unsafe extern "C" fn(*mut c_void, *const OtmfViewImage);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OtmfGpuPassTime {
    pub name: *const c_char,
    pub ms: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OtmfGpuTimes {
    pub size: u32,
    pub count: u32,
    pub passes: *const OtmfGpuPassTime,
    pub total_ms: f32,
}

/// `OtmfPluginHandle`: the host's per-plugin context.
pub type Handle = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OtmfModPack {
    pub environment: *const c_char,
    pub file: *const c_char,
    pub path: *const c_char,
}

pub const OTMF_HUD_REPLAY: u32 = 1;
pub const OTMF_HUD_TOUCH: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OtmfHudRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub kind: u32,
    pub reserved: u32,
}

pub const OTMF_PHOTO_AVAILABLE: u32 = 1;
pub const OTMF_PHOTO_ACTIVE: u32 = 2;
pub const OTMF_PHOTO_BUSY: u32 = 4;
pub const OTMF_PHOTO_FOCUS_SET: u32 = 8;
pub const OTMF_PHOTO_SPLIT: u32 = 16;
pub const OTMF_PHOTO_SWAP: u32 = 32;

pub const OTMF_PHOTO_SET_ZOOM: u32 = 1;
pub const OTMF_PHOTO_SET_APERTURE: u32 = 2;
pub const OTMF_PHOTO_SET_CLEAR_FOCUS: u32 = 3;
pub const OTMF_PHOTO_SET_SPLIT: u32 = 4;
pub const OTMF_PHOTO_SET_SPLIT_AT: u32 = 5;
pub const OTMF_PHOTO_SET_SPLIT_SWAP: u32 = 6;
pub const OTMF_PHOTO_SET_SPLIT_LOOK: u32 = 7;
pub const OTMF_PHOTO_LOOK_TEXT_MAX: usize = 65536;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OtmfPhotoState {
    pub size: u32,
    pub flags: u32,
    pub zoom: f32,
    pub aperture: f32,
    pub split_at: f32,
    pub view_x: f32,
    pub view_y: f32,
    pub view_w: f32,
    pub view_h: f32,
    pub tile: u32,
    pub tiles: u32,
    pub split_look: [u8; 64],
}

pub const OTMF_CLIPS_OFF: u32 = 0;
pub const OTMF_CLIPS_STARTING: u32 = 1;
pub const OTMF_CLIPS_RUNNING: u32 = 2;
pub const OTMF_CLIPS_PAUSED: u32 = 3;
pub const OTMF_CLIPS_FAILED: u32 = 4;
pub const OTMF_CLIPS_SAVES_MAX: usize = 16;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OtmfClipsState {
    pub size: u32,
    pub status: u32,
    pub width: u32,
    pub height: u32,
    pub now_s: f64,
    pub oldest_s: f64,
    pub buffer_seconds: u32,
    pub buffer_max: u32,
    pub buffer_bytes: u64,
    pub full_bytes: u64,
    pub saves: u32,
    pub sounds: u32,
    pub encoder: [u8; 64],
    pub message: [u8; 256],
    pub folder: [u8; 512],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OtmfClipSaved {
    pub size: u32,
    pub result: OtmfResult,
    pub path: *const c_char,
    pub message: *const c_char,
    pub seconds: f32,
    pub reserved: u32,
    pub bytes: u64,
}

pub type OtmfClipSavedCallback = unsafe extern "C" fn(*mut c_void, *const OtmfClipSaved);

#[repr(C)]
pub struct OtmfHostApi {
    pub size: u32,
    pub abi: u32,
    pub abi_minor: u32,
    pub plugin: Handle,

    pub log: Option<unsafe extern "C" fn(Handle, i32, *const c_char)>,

    pub get_string: Option<unsafe extern "C" fn(Handle, *const c_char, *const c_char, *mut c_char, u32) -> i32>,
    pub set_string: Option<unsafe extern "C" fn(Handle, *const c_char, *const c_char)>,
    pub get_int: Option<unsafe extern "C" fn(Handle, *const c_char, i32) -> i32>,
    pub set_int: Option<unsafe extern "C" fn(Handle, *const c_char, i32)>,
    pub get_float: Option<unsafe extern "C" fn(Handle, *const c_char, f32) -> f32>,
    pub set_float: Option<unsafe extern "C" fn(Handle, *const c_char, f32)>,
    pub data_folder: Option<unsafe extern "C" fn(Handle) -> *const c_char>,

    pub imgui_context: Option<unsafe extern "C" fn() -> *mut c_void>,
    pub imgui_version: Option<unsafe extern "C" fn() -> i32>,
    pub imgui_allocators: Option<unsafe extern "C" fn(*mut *mut c_void, *mut *mut c_void, *mut *mut c_void)>,
    pub imgui_layout: Option<unsafe extern "C" fn(*mut u32, u32) -> u32>,
    pub style: Option<unsafe extern "C" fn() -> *const OtmfStyle>,
    pub ui_metrics: Option<unsafe extern "C" fn() -> *const OtmfUiMetrics>,

    pub game_info: Option<unsafe extern "C" fn() -> *const OtmfGameInfo>,
    pub get_game_state: Option<unsafe extern "C" fn() -> i32>,
    pub is_online: Option<unsafe extern "C" fn() -> i32>,
    pub actions_allowed: Option<unsafe extern "C" fn(Handle) -> i32>,
    pub current_map: Option<unsafe extern "C" fn(Handle) -> *const OtmfMapInfo>,
    pub get_car_state: Option<unsafe extern "C" fn(Handle, i32, *mut OtmfCarState) -> OtmfResult>,
    pub get_checkpoint_times: Option<unsafe extern "C" fn(Handle, i32, *mut i32, i32) -> i32>,
    pub local_player_count: Option<unsafe extern "C" fn() -> i32>,
    pub ghost_count: Option<unsafe extern "C" fn(Handle) -> i32>,
    pub get_ghost: Option<unsafe extern "C" fn(Handle, i32, *mut OtmfGhostInfo) -> OtmfResult>,
    pub get_ghost_checkpoints: Option<unsafe extern "C" fn(Handle, i32, *mut i32, i32) -> i32>,

    pub subscribe: Option<unsafe extern "C" fn(Handle, u32)>,
    pub subscribe_ex: Option<unsafe extern "C" fn(Handle, u64, u32)>,
    pub post_replay_saved: Option<unsafe extern "C" fn(Handle, *const c_char)>,

    pub play_map_file: Option<unsafe extern "C" fn(Handle, *const c_char, u32) -> OtmfResult>,
    pub return_to_menu: Option<unsafe extern "C" fn(Handle) -> OtmfResult>,
    pub save_replay: Option<unsafe extern "C" fn(Handle, *const c_char) -> OtmfResult>,

    pub run_on_game_thread: Option<unsafe extern "C" fn(Handle, OtmfCallback, *mut c_void)>,

    pub register_hotkey: Option<unsafe extern "C" fn(Handle, *const c_char, *const c_char, *const c_char, OtmfCallback, *mut c_void) -> i32>,
    pub hotkey_text: Option<unsafe extern "C" fn(Handle, i32) -> *const c_char>,

    pub menu_open: Option<unsafe extern "C" fn() -> i32>,
    pub request_restart_note: Option<unsafe extern "C" fn(Handle, *const c_char)>,
    pub create_texture_rgba: Option<unsafe extern "C" fn(Handle, u32, u32, *const c_void) -> u64>,
    pub release_texture: Option<unsafe extern "C" fn(Handle, u64)>,
    pub register_panel: Option<unsafe extern "C" fn(Handle, *const OtmfPanelDef) -> OtmfResult>,
    pub unregister_panel: Option<unsafe extern "C" fn(Handle, *const c_char)>,
    pub panel_visible: Option<unsafe extern "C" fn(Handle, *const c_char) -> i32>,
    pub set_host_flag: Option<unsafe extern "C" fn(Handle, u32, i32)>,
    pub host_flags: Option<unsafe extern "C" fn() -> u32>,
    pub open_page: Option<unsafe extern "C" fn(Handle, *const c_char) -> OtmfResult>,
    pub notify: Option<unsafe extern "C" fn(Handle, *const OtmfToast)>,
    pub suspend_widgets: Option<unsafe extern "C" fn(Handle, *const c_char, *const c_char, i32) -> OtmfResult>,
    pub select_panel: Option<unsafe extern "C" fn(Handle, *const c_char) -> OtmfResult>,
    pub video_frame: Option<unsafe extern "C" fn() -> *const OtmfVideoFrame>,
    pub current_view: Option<unsafe extern "C" fn() -> i32>,
    pub add_menu_entry: Option<unsafe extern "C" fn(Handle, *const OtmfMenuEntry) -> OtmfResult>,
    pub remove_menu_entry: Option<unsafe extern "C" fn(Handle, *const c_char)>,
    pub menu_context_path: Option<unsafe extern "C" fn(Handle) -> *const c_char>,

    pub http_request: Option<unsafe extern "C" fn(Handle, *const OtmfHttpRequest, OtmfHttpCallback, *mut c_void, *mut u64) -> OtmfResult>,
    pub http_request_sync: Option<unsafe extern "C" fn(Handle, *const OtmfHttpRequest, *mut *mut OtmfHttpResponse) -> OtmfResult>,
    pub http_free_response: Option<unsafe extern "C" fn(Handle, *mut OtmfHttpResponse)>,
    pub http_cancel: Option<unsafe extern "C" fn(Handle, u64)>,
    pub http_cancel_all: Option<unsafe extern "C" fn(Handle)>,

    pub shader_set_float: Option<unsafe extern "C" fn(Handle, *const c_char, f32) -> OtmfResult>,
    pub shader_set_int: Option<unsafe extern "C" fn(Handle, *const c_char, i32) -> OtmfResult>,
    pub shader_set_vec4: Option<unsafe extern "C" fn(Handle, *const c_char, *const f32) -> OtmfResult>,
    pub shader_get_float: Option<unsafe extern "C" fn(Handle, *const c_char, *mut f32) -> OtmfResult>,
    pub shader_get_int: Option<unsafe extern "C" fn(Handle, *const c_char, *mut i32) -> OtmfResult>,
    pub shader_get_vec4: Option<unsafe extern "C" fn(Handle, *const c_char, *mut f32) -> OtmfResult>,
    pub shader_set_enabled: Option<unsafe extern "C" fn(Handle, *const c_char, i32) -> OtmfResult>,
    pub shader_load_look: Option<unsafe extern "C" fn(Handle, *const c_char) -> OtmfResult>,

    pub disable_self: Option<unsafe extern "C" fn(Handle, *const c_char)>,

    // ABI 1.1
    pub shader_set_look: Option<unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> OtmfResult>,
    pub shader_get_look: Option<unsafe extern "C" fn(Handle, *mut c_char, usize, *mut c_char, usize, *mut i32) -> OtmfResult>,
    pub capture_keyboard: Option<unsafe extern "C" fn(Handle, i32) -> OtmfResult>,
    pub capture_view: Option<unsafe extern "C" fn(Handle, u32, u32, Option<OtmfViewImageCallback>, *mut c_void) -> OtmfResult>,
    pub gpu_times: Option<unsafe extern "C" fn(Handle, *mut OtmfGpuTimes) -> OtmfResult>,
    pub get_hud_rects: Option<unsafe extern "C" fn(Handle, *mut OtmfHudRect, i32) -> i32>,
    pub set_map_comments: Option<unsafe extern "C" fn(Handle, *const c_char) -> OtmfResult>,
    pub shader_host_key_known: Option<unsafe extern "C" fn(Handle, *const c_char) -> i32>,
    pub get_mod_packs: Option<unsafe extern "C" fn(Handle, *mut OtmfModPack, i32) -> i32>,
    pub photo_get_state: Option<unsafe extern "C" fn(Handle, *mut OtmfPhotoState) -> OtmfResult>,
    pub photo_set: Option<unsafe extern "C" fn(Handle, u32, f32, *const c_char) -> OtmfResult>,
    pub clips_get_state: Option<unsafe extern "C" fn(Handle, *mut OtmfClipsState) -> OtmfResult>,
    pub clips_save: Option<unsafe extern "C" fn(Handle, f64, f64, *const c_char, Option<OtmfClipSavedCallback>, *mut c_void) -> OtmfResult>,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OtmfPluginInfo {
    pub size: u32,
    pub abi: u32,
    pub abi_minor: u32,
    pub id: *const c_char,
    pub name: *const c_char,
    pub version: *const c_char,
    pub caps: u32,
    pub flags: u32,
    pub author: *const c_char,
    pub description: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct OtmfPluginCallbacks {
    pub size: u32,
    pub shutdown: Option<unsafe extern "C" fn()>,
    pub set_enabled: Option<unsafe extern "C" fn(i32)>,
    pub on_event: Option<unsafe extern "C" fn(*const OtmfEvent)>,
    pub draw_menu: Option<unsafe extern "C" fn()>,
    pub draw_overlay: Option<unsafe extern "C" fn()>,
    pub on_frame: Option<unsafe extern "C" fn(*const OtmfFrameInfo)>,
}

pub type OtmfPluginInfoFn = unsafe extern "C" fn() -> *const OtmfPluginInfo;
pub type OtmfPluginInitFn = unsafe extern "C" fn(*const OtmfHostApi, *mut OtmfPluginCallbacks) -> i32;

/// `OTMF_HAS` for structs the other side wrote: the field ends inside `size`.
pub fn has(size: u32, offset: usize, field_size: usize) -> bool {
    size as usize >= offset + field_size
}

/// The sizes and offsets `otmf_abi_layout` reports, in its order, as Rust sees them.
pub fn rust_layout() -> Vec<u32> {
    use std::mem::{offset_of, size_of};
    macro_rules! o {
        ($t:ty, $f:ident) => {
            offset_of!($t, $f) as u32
        };
    }
    vec![
        size_of::<OtmfMapInfo>() as u32,
        o!(OtmfMapInfo, play_mode),
        o!(OtmfMapInfo, comments),
        size_of::<OtmfEvent>() as u32,
        o!(OtmfEvent, map),
        o!(OtmfEvent, speed_kmh),
        size_of::<OtmfCarState>() as u32,
        o!(OtmfCarState, stunt_score),
        size_of::<OtmfGhostInfo>() as u32,
        o!(OtmfGhostInfo, source),
        size_of::<OtmfGameInfo>() as u32,
        o!(OtmfGameInfo, environments),
        size_of::<OtmfPanelDef>() as u32,
        o!(OtmfPanelDef, draw),
        o!(OtmfPanelDef, default_bg),
        size_of::<OtmfToast>() as u32,
        o!(OtmfToast, flags),
        u32::MAX, // OtmfStyle: C++ owned, compared there (static_assert against HorizonStyle)
        u32::MAX,
        u32::MAX,
        size_of::<OtmfUiMetrics>() as u32,
        o!(OtmfUiMetrics, touch),
        size_of::<OtmfHttpRequest>() as u32,
        size_of::<OtmfHttpResponse>() as u32,
        size_of::<OtmfFrameInfo>() as u32,
        o!(OtmfFrameInfo, width),
        size_of::<OtmfHostApi>() as u32,
        o!(OtmfHostApi, log),
        o!(OtmfHostApi, imgui_context),
        o!(OtmfHostApi, game_info),
        o!(OtmfHostApi, subscribe),
        o!(OtmfHostApi, play_map_file),
        o!(OtmfHostApi, register_hotkey),
        o!(OtmfHostApi, menu_open),
        o!(OtmfHostApi, http_request),
        o!(OtmfHostApi, shader_set_float),
        o!(OtmfHostApi, disable_self),
        o!(OtmfHostApi, shader_set_look),
        o!(OtmfHostApi, shader_get_look),
        o!(OtmfHostApi, capture_keyboard),
        o!(OtmfHostApi, get_hud_rects),
        o!(OtmfHostApi, set_map_comments),
        size_of::<OtmfHudRect>() as u32,
        o!(OtmfHudRect, kind),
        size_of::<OtmfPluginInfo>() as u32,
        o!(OtmfPluginInfo, description),
        size_of::<OtmfPluginCallbacks>() as u32,
        o!(OtmfPluginCallbacks, on_frame),
        size_of::<OtmfVideoFrame>() as u32,
        size_of::<OtmfMenuEntry>() as u32,
        o!(OtmfHostApi, capture_view),
        o!(OtmfHostApi, gpu_times),
        size_of::<OtmfViewImage>() as u32,
        o!(OtmfViewImage, rgba),
        size_of::<OtmfGpuPassTime>() as u32,
        size_of::<OtmfGpuTimes>() as u32,
        o!(OtmfGpuTimes, total_ms),
        o!(OtmfHostApi, shader_host_key_known),
        o!(OtmfHostApi, get_mod_packs),
        size_of::<OtmfModPack>() as u32,
        o!(OtmfModPack, path),
        o!(OtmfHostApi, photo_get_state),
        o!(OtmfHostApi, photo_set),
        size_of::<OtmfPhotoState>() as u32,
        o!(OtmfPhotoState, view_x),
        o!(OtmfPhotoState, split_look),
        o!(OtmfHostApi, clips_get_state),
        o!(OtmfHostApi, clips_save),
        size_of::<OtmfClipsState>() as u32,
        o!(OtmfClipsState, now_s),
        o!(OtmfClipsState, buffer_bytes),
        o!(OtmfClipsState, sounds),
        o!(OtmfClipsState, folder),
        size_of::<OtmfClipSaved>() as u32,
        o!(OtmfClipSaved, seconds),
        o!(OtmfClipSaved, bytes),
    ]
}
