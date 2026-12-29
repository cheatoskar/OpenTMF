//! The C++ half (`cpp/otmf_host/otmf_host.h`).
#![allow(dead_code)]

use crate::abi::*;
use std::ffi::{c_char, c_void};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OtmfRustHooks {
    pub host_get_string: Option<unsafe extern "C" fn(*const c_char, *mut c_char, u32) -> i32>,
    pub host_set_string: Option<unsafe extern "C" fn(*const c_char, *const c_char)>,
    pub host_get_int: Option<unsafe extern "C" fn(*const c_char, i32) -> i32>,
    pub host_set_int: Option<unsafe extern "C" fn(*const c_char, i32)>,
    pub log: Option<unsafe extern "C" fn(i32, *const c_char, *const c_char)>,
    pub game_state: Option<unsafe extern "C" fn() -> i32>,
    pub bundled_font: Option<unsafe extern "C" fn(*const c_char, *mut *const c_void, *mut i32) -> i32>,
    pub system_font: Option<unsafe extern "C" fn(*const c_char, *mut c_char, u32) -> i32>,
    pub clipboard_get: Option<unsafe extern "C" fn(*mut c_char, u32) -> i32>,
    pub clipboard_set: Option<unsafe extern "C" fn(*const c_char)>,
    pub draw_plugin_page: Option<unsafe extern "C" fn(u64)>,
    pub set_plugin_enabled: Option<unsafe extern "C" fn(u64, i32)>,
    pub plugin_crashed: Option<unsafe extern "C" fn(u64, *const c_char)>,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OtmfUiPluginRow {
    pub tag: u64,
    pub id: *const c_char,
    pub name: *const c_char,
    pub version: *const c_char,
    pub author: *const c_char,
    pub description: *const c_char,
    pub status_text: *const c_char,
    pub status: u32,
    pub enabled: i32,
    pub has_menu: i32,
    pub live_toggle: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OtmfUiHostRow {
    pub label: *const c_char,
    pub value: *const c_char,
    pub status: *const c_char,
    pub kind: i32,
    pub on: i32,
    pub enabled: i32,
    pub sub: i32,
    pub focus: i32,
    pub picture: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct OtmfUiFrameIn {
    pub display_w: f32,
    pub display_h: f32,
    pub monitor_h: f32,
    pub dpi_scale: f32,
    pub dt: f32,
    pub focused: i32,
    pub touch: i32,
    pub driving: i32,
    pub overlays: i32,
    pub capture_keys: i32,
    pub view_count: i32,
    pub views: [[f32; 4]; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct OtmfDrawCmd {
    pub clip: [f32; 4],
    pub texture: u64,
    pub vtx_offset: u32,
    pub idx_offset: u32,
    pub elem_count: u32,
}

pub const UI_MENU: u32 = 0x01;
pub const UI_LAYOUT: u32 = 0x02;
pub const UI_WANT_MOUSE: u32 = 0x04;
pub const UI_WANT_KEYS: u32 = 0x08;
pub const UI_WANT_TEXT: u32 = 0x10;
pub const UI_DRAWN: u32 = 0x20;
pub const UI_OWN_CURSOR: u32 = 0x40;
pub const UI_BAR: u32 = 0x80;
pub const UI_HOST_PAGE: u32 = 0x200;

pub const TEX_ATLAS: u64 = 1;
pub const TEX_GAME_FONT: u64 = 2;
pub const TEX_MENU_BLUR: u64 = 3;

/// `horizon::ui::PluginStatus`
pub const STATUS_ON: u32 = 0;
pub const STATUS_OFF: u32 = 1;
pub const STATUS_FAILED: u32 = 2;
pub const STATUS_NEEDS_RESTART: u32 = 4;

unsafe extern "C" {
    pub fn otmf_ui_init(hooks: *const OtmfRustHooks) -> i32;
    pub fn otmf_ui_save_all();
    pub fn otmf_ui_context() -> *mut c_void;
    pub fn otmf_ui_imgui_version() -> i32;
    pub fn otmf_ui_allocators(a: *mut *mut c_void, f: *mut *mut c_void, u: *mut *mut c_void);
    pub fn otmf_ui_imgui_layout(out: *mut u32, count: u32) -> u32;
    pub fn otmf_ui_style() -> *const OtmfStyle;
    pub fn otmf_ui_metrics() -> *const OtmfUiMetrics;
    pub fn otmf_ui_current_view() -> i32;
    pub fn otmf_ui_host_flags() -> u32;
    pub fn otmf_ui_menu_open() -> i32;
    pub fn otmf_owner_new(id: *const c_char, name: *const c_char, tag: u64) -> *mut c_void;
    pub fn otmf_owner_set_ui(owner: *mut c_void, min_w: f32, min_h: f32, pref_w: f32, pref_h: f32);
    pub fn otmf_owner_state(owner: *mut c_void, running: i32, enabled: i32);
    pub fn otmf_owner_set_flag(owner: *mut c_void, flag: u32, on: i32);
    pub fn otmf_owner_remove(owner: *mut c_void);
    pub fn otmf_panel_register(owner: *mut c_void, def: *const OtmfPanelDef) -> i32;
    pub fn otmf_panel_unregister(owner: *mut c_void, key: *const c_char);
    pub fn otmf_panel_visible(owner: *mut c_void, key: *const c_char) -> i32;
    pub fn otmf_panels_suspend(by: *mut c_void, plugin_id: *const c_char, prefix: *const c_char, on: i32) -> i32;
    pub fn otmf_ui_open_page(plugin_id: *const c_char, panel_key: *const c_char) -> i32;
    pub fn otmf_ui_select_panel(plugin_id: *const c_char, panel_key: *const c_char) -> i32;
    pub fn otmf_toast(owner: *const c_char, toast: *const OtmfToast, answer: i32);
    pub fn otmf_ui_log_line(level: i32, text: *const c_char);
    pub fn otmf_ui_set_plugins(rows: *const OtmfUiPluginRow, count: u32);
    pub fn otmf_ui_set_host_page(name: *const c_char, rows: *const OtmfUiHostRow, count: u32);
    pub fn otmf_ui_take_host_click(row: *mut u32, step: *mut i32) -> i32;
    pub fn otmf_ui_show_page(page: *const c_char);
    pub fn otmf_ui_set_text(id: *const c_char, text: *const c_char);
    pub fn otmf_ui_set_info(host_version: *const c_char, menu_key: *const c_char, log_path: *const c_char, safe_mode: i32);
    pub fn otmf_ui_frame_begin(input: *const OtmfUiFrameIn) -> i32;
    pub fn otmf_ui_set_hud_rects(rects: *const crate::abi::OtmfHudRect, count: i32);
    pub fn otmf_ui_frame_end();
    pub fn otmf_ui_flags() -> u32;
    pub fn otmf_ui_set_menu(open: i32);
    pub fn otmf_ui_allow_menu(on: i32);
    pub fn otmf_ui_set_view(view: i32);
    pub fn otmf_ui_set_photo_status(text: *const c_char);
    pub fn otmf_ui_set_photo_mode(on: i32);
    pub fn otmf_ui_set_icon(id: *const c_char, texture: u64);
    pub fn otmf_ui_set_blur(w: f32, h: f32);
    pub fn otmf_ui_blur_on() -> i32;
    pub fn otmf_io_mouse_pos(x: f32, y: f32);
    pub fn otmf_io_mouse_button(button: i32, down: i32);
    pub fn otmf_io_wheel(x: f32, y: f32);
    pub fn otmf_io_key(name: *const c_char, down: i32) -> i32;
    pub fn otmf_io_mods(ctrl: i32, shift: i32, alt: i32, super_key: i32);
    pub fn otmf_io_char(c: u32);
    pub fn otmf_io_focus(focused: i32);
    pub fn otmf_draw_list_count() -> u32;
    pub fn otmf_draw_list(list: u32, vtx: *mut *const c_void, vtx_count: *mut u32, idx: *mut *const u16, idx_count: *mut u32, cmd_count: *mut u32);
    pub fn otmf_draw_cmd(list: u32, cmd: u32, out: *mut OtmfDrawCmd);
    pub fn otmf_take_texture(id: u64, rgba: *mut *const u8, w: *mut i32, h: *mut i32) -> i32;
    pub fn otmf_ui_set_game_font(dds: *const c_void, len: u32, why: *mut *const c_char) -> i32;
    pub fn otmf_crash_marker_open(path: *const c_char) -> i32;
    pub fn otmf_call_info(id: *const c_char, f: OtmfPluginInfoFn, out: *mut *const OtmfPluginInfo) -> i32;
    pub fn otmf_call_init(id: *const c_char, f: OtmfPluginInitFn, host: *const OtmfHostApi, out: *mut OtmfPluginCallbacks, result: *mut i32) -> i32;
    pub fn otmf_call_void(id: *const c_char, f: unsafe extern "C" fn()) -> i32;
    pub fn otmf_call_i32(id: *const c_char, f: unsafe extern "C" fn(i32), v: i32) -> i32;
    pub fn otmf_call_event(id: *const c_char, f: unsafe extern "C" fn(*const OtmfEvent), e: *const OtmfEvent) -> i32;
    pub fn otmf_call_frame(id: *const c_char, f: unsafe extern "C" fn(*const OtmfFrameInfo), fi: *const OtmfFrameInfo) -> i32;
    pub fn otmf_call_cb(id: *const c_char, f: unsafe extern "C" fn(*mut c_void), user: *mut c_void) -> i32;
    pub fn otmf_call_draw(id: *const c_char, f: unsafe extern "C" fn()) -> i32;
    pub fn otmf_call_http(id: *const c_char, f: unsafe extern "C" fn(*mut c_void, *const OtmfHttpResponse), user: *mut c_void, r: *const OtmfHttpResponse) -> i32;
    pub fn otmf_call_view_image(id: *const c_char, f: OtmfViewImageCallback, user: *mut c_void, image: *const OtmfViewImage) -> i32;
    pub fn otmf_call_clip_saved(id: *const c_char, f: OtmfClipSavedCallback, user: *mut c_void, clip: *const OtmfClipSaved) -> i32;
    pub fn otmf_abi_layout(out: *mut u32, count: u32) -> u32;
}
