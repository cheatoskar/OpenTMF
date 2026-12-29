//! The host table every plugin gets (`OtmfHostApi`) and the hooks the C++ half calls back into.
//! No panic crosses the C boundary: every entry runs inside `guard`.

use crate::abi::*;
use crate::ffi::{self, OtmfRustHooks};
use crate::{cstring, host, lock, log_line, on_main, plugin_by_tag, plugin_of, str_of, Hotkey, Plugin, Task, TextureOp};
use crate::{PERM_READ_GAME, PERM_SHADER, PERM_UI};
use std::ffi::{c_char, c_void};
use std::mem::size_of;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::Ordering;

fn guard<T>(fallback: T, f: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(fallback)
}

/// The plugin behind `h` when it may call now: known, not switched off.
fn me(h: Handle) -> Option<&'static Plugin> {
    plugin_of(h)
}

/// Copies `s` snprintf-style; returns its full length.
unsafe fn put_str(s: &str, out: *mut c_char, cap: u32) -> i32 {
    unsafe { put_buf(s, out, cap as usize) };
    s.len().min(i32::MAX as usize) as i32
}

/// `get_string`'s rule: at most `cap - 1` bytes and a NUL; nothing for NULL or `cap == 0`.
unsafe fn put_buf(s: &str, out: *mut c_char, cap: usize) {
    let b = s.as_bytes();
    if !out.is_null() && cap > 0 {
        let n = b.len().min(cap - 1);
        unsafe {
            std::ptr::copy_nonoverlapping(b.as_ptr(), out as *mut u8, n);
            *out.add(n) = 0;
        }
    }
}

/// NULL stays `None`; text that is not UTF-8 is an error rather than "".
unsafe fn opt_utf8<'a>(p: *const c_char) -> Result<Option<&'a str>, OtmfResult> {
    if p.is_null() {
        return Ok(None);
    }
    unsafe { std::ffi::CStr::from_ptr(p) }.to_str().map(Some).map_err(|_| ERR_INVALID_ARG)
}

/// Fill rule 2 of spec 6.2: write at most min(out.size, ours) bytes, then set size to that.
unsafe fn fill<T: Copy>(out: *mut T, mut value: T) -> OtmfResult {
    if out.is_null() {
        return ERR_INVALID_ARG;
    }
    let their = unsafe { *(out as *const u32) } as usize;
    if their < 4 {
        return ERR_INVALID_ARG;
    }
    let n = their.min(size_of::<T>());
    unsafe {
        *(&mut value as *mut T as *mut u32) = n as u32;
        std::ptr::copy_nonoverlapping(&value as *const T as *const u8, out as *mut u8, n);
    }
    OK
}

// ------------------------------------------------------------------------------------------------ log / settings --

unsafe extern "C" fn log(h: Handle, level: i32, text: *const c_char) {
    guard((), || {
        let owner = me(h).map_or("?".to_string(), |p| p.m.id.clone());
        log_line(level.clamp(LOG_DEBUG, LOG_ERROR), &owner, unsafe { str_of(text) });
    })
}

unsafe extern "C" fn get_string(h: Handle, key: *const c_char, fallback: *const c_char, out: *mut c_char, cap: u32) -> i32 {
    guard(0, || {
        let fb = unsafe { str_of(fallback) };
        let v = me(h).filter(|_| on_main()).and_then(|p| lock(&p.settings).get_string(unsafe { str_of(key) }));
        unsafe { put_str(v.as_deref().unwrap_or(fb), out, cap) }
    })
}

unsafe extern "C" fn set_string(h: Handle, key: *const c_char, value: *const c_char) {
    guard((), || {
        if let Some(p) = me(h).filter(|_| on_main()) {
            lock(&p.settings).set_string(unsafe { str_of(key) }, unsafe { str_of(value) });
        }
    })
}

unsafe extern "C" fn get_int(h: Handle, key: *const c_char, fallback: i32) -> i32 {
    guard(fallback, || me(h).filter(|_| on_main()).map_or(fallback, |p| lock(&p.settings).get_int(unsafe { str_of(key) }, fallback)))
}

unsafe extern "C" fn set_int(h: Handle, key: *const c_char, value: i32) {
    guard((), || {
        if let Some(p) = me(h).filter(|_| on_main()) {
            lock(&p.settings).set_int(unsafe { str_of(key) }, value);
        }
    })
}

unsafe extern "C" fn get_float(h: Handle, key: *const c_char, fallback: f32) -> f32 {
    guard(fallback, || me(h).filter(|_| on_main()).map_or(fallback, |p| lock(&p.settings).get_float(unsafe { str_of(key) }, fallback)))
}

unsafe extern "C" fn set_float(h: Handle, key: *const c_char, value: f32) {
    guard((), || {
        if let Some(p) = me(h).filter(|_| on_main()) {
            lock(&p.settings).set_float(unsafe { str_of(key) }, value);
        }
    })
}

unsafe extern "C" fn data_folder(h: Handle) -> *const c_char {
    guard(c"".as_ptr(), || {
        let Some(p) = me(h) else { return c"".as_ptr() };
        p.data_folder
            .get_or_init(|| {
                let d = crate::plugins_dir().join("data").join(&p.m.id);
                let _ = std::fs::create_dir_all(&d);
                let mut s = d.to_string_lossy().replace('\\', "/");
                s.push('/');
                cstring(&s)
            })
            .as_ptr()
    })
}

// ------------------------------------------------------------------------------------------------ ImGui / style --

unsafe extern "C" fn imgui_context() -> *mut c_void {
    if host().ui() { unsafe { ffi::otmf_ui_context() } } else { std::ptr::null_mut() }
}
unsafe extern "C" fn imgui_version() -> i32 {
    if host().ui() { unsafe { ffi::otmf_ui_imgui_version() } } else { 0 }
}
unsafe extern "C" fn imgui_allocators(a: *mut *mut c_void, f: *mut *mut c_void, u: *mut *mut c_void) {
    unsafe { ffi::otmf_ui_allocators(a, f, u) }
}
unsafe extern "C" fn imgui_layout(out: *mut u32, count: u32) -> u32 {
    unsafe { ffi::otmf_ui_imgui_layout(out, count) }
}
unsafe extern "C" fn style() -> *const OtmfStyle {
    unsafe { ffi::otmf_ui_style() }
}
unsafe extern "C" fn ui_metrics() -> *const OtmfUiMetrics {
    unsafe { ffi::otmf_ui_metrics() }
}

// ------------------------------------------------------------------------------------------------ game -----------

unsafe extern "C" fn game_info() -> *const OtmfGameInfo {
    guard(std::ptr::null(), || {
        let h = host();
        let gi = h.game_info.get_or_init(|| {
            let mut strings = Vec::new();
            let mut c = |s: &str| {
                let cs = cstring(&s.replace('\\', "/"));
                let p = cs.as_ptr();
                strings.push(cs);
                p
            };
            let plugins = format!("{}/", h.plugins_dir.to_string_lossy().replace('\\', "/"));
            let scripts = format!("{}/", h.cfg.data_dir.join("scripts").to_string_lossy().replace('\\', "/"));
            let info = OtmfGameInfo {
                size: size_of::<OtmfGameInfo>() as u32,
                game: OTMF_GAME_OPENTMF,
                game_name: c("OpenTMF"),
                host_version: c(&h.cfg.host_version),
                platform: c(crate::loader::platform_key()),
                language: c(&h.cfg.language),
                game_folder: c(&h.cfg.game_folder),
                user_folder: c(&h.cfg.user_folder),
                install_folder: c(&h.cfg.install_folder),
                variant: h.cfg.variant,
                safe_mode: u32::from(h.cfg.safe_mode),
                plugins_folder: c(&plugins),
                scripts_folder: c(&scripts),
                environments: h.cfg.environments,
            };
            crate::GameInfoC { info, _strings: strings }
        });
        &gi.info as *const OtmfGameInfo
    })
}

unsafe extern "C" fn get_game_state() -> i32 {
    guard(0, || lock(&host().game).view.state as i32)
}

unsafe extern "C" fn is_online() -> i32 {
    0
}

unsafe extern "C" fn actions_allowed(h: Handle) -> i32 {
    guard(0, || crate::control::actions_allowed(h))
}

unsafe extern "C" fn current_map(h: Handle) -> *const OtmfMapInfo {
    guard(std::ptr::null(), || {
        if !me(h).is_some_and(|p| p.has(PERM_READ_GAME)) || !on_main() {
            return std::ptr::null();
        }
        lock(&host().game).map.as_ref().map_or(std::ptr::null(), |m| &m.info as *const OtmfMapInfo)
    })
}

fn car_index(view: &crate::GameView, car: i32) -> Option<usize> {
    let i = if car == CAR_FOLLOWED { view.followed } else { car };
    (i >= 0 && (i as usize) < view.cars.len()).then_some(i as usize)
}

unsafe extern "C" fn get_car_state(h: Handle, car: i32, out: *mut OtmfCarState) -> OtmfResult {
    guard(ERR_FAILED, || {
        let Some(p) = me(h) else { return ERR_INVALID_ARG };
        if !p.has(PERM_READ_GAME) {
            return ERR_PERMISSION;
        }
        if !on_main() {
            return ERR_WRONG_THREAD;
        }
        let g = lock(&host().game);
        let state = match car_index(&g.view, car) {
            Some(i) => g.view.cars[i],
            None => OtmfCarState { player_index: car.max(0), race_time_ms: -1, ..Default::default() },
        };
        unsafe { fill(out, state) }
    })
}

unsafe fn put_times(times: &[i32], out: *mut i32, cap: i32) -> i32 {
    if !out.is_null() && cap > 0 {
        let n = times.len().min(cap as usize);
        unsafe { std::ptr::copy_nonoverlapping(times.as_ptr(), out, n) };
    }
    times.len() as i32
}

unsafe extern "C" fn get_checkpoint_times(h: Handle, car: i32, out: *mut i32, cap: i32) -> i32 {
    guard(0, || {
        if !me(h).is_some_and(|p| p.has(PERM_READ_GAME)) || !on_main() {
            return 0;
        }
        let g = lock(&host().game);
        match car_index(&g.view, car).and_then(|i| g.view.checkpoint_times.get(i)) {
            Some(t) => unsafe { put_times(t, out, cap) },
            None => 0,
        }
    })
}

unsafe extern "C" fn local_player_count() -> i32 {
    guard(1, || lock(&host().game).view.local_players.max(1))
}

unsafe extern "C" fn ghost_count(h: Handle) -> i32 {
    guard(0, || {
        if !me(h).is_some_and(|p| p.has(PERM_READ_GAME)) || !on_main() {
            return 0;
        }
        lock(&host().game).view.ghosts.len() as i32
    })
}

fn copy_name<const N: usize>(dst: &mut [c_char; N], s: &str) {
    // Cut on a char boundary so the C side never sees half a UTF-8 sequence.
    let mut end = s.len().min(N - 1);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    for (d, b) in dst.iter_mut().zip(s.as_bytes()[..end].iter()) {
        *d = *b as c_char;
    }
    dst[end] = 0;
}

unsafe extern "C" fn get_ghost(h: Handle, index: i32, out: *mut OtmfGhostInfo) -> OtmfResult {
    guard(ERR_FAILED, || {
        let Some(p) = me(h) else { return ERR_INVALID_ARG };
        if !p.has(PERM_READ_GAME) {
            return ERR_PERMISSION;
        }
        if !on_main() {
            return ERR_WRONG_THREAD;
        }
        let g = lock(&host().game);
        let Some(gh) = usize::try_from(index).ok().and_then(|i| g.view.ghosts.get(i)) else { return ERR_INVALID_ARG };
        let mine = !gh.added_by.is_empty() && gh.added_by == p.m.id;
        let mut info = OtmfGhostInfo {
            size: size_of::<OtmfGhostInfo>() as u32,
            flags: gh.flags | if mine { GHOST_ADDED_BY_ME } else { 0 },
            finish_ms: gh.finish_ms,
            checkpoint_count: gh.checkpoints.len() as i32,
            name: [0; 64],
            source: [0; 512],
        };
        copy_name(&mut info.name, &gh.name);
        copy_name(&mut info.source, &gh.source.replace('\\', "/"));
        unsafe { fill(out, info) }
    })
}

unsafe extern "C" fn get_ghost_checkpoints(h: Handle, index: i32, out: *mut i32, cap: i32) -> i32 {
    guard(0, || {
        if !me(h).is_some_and(|p| p.has(PERM_READ_GAME)) || !on_main() {
            return 0;
        }
        let g = lock(&host().game);
        match usize::try_from(index).ok().and_then(|i| g.view.ghosts.get(i)) {
            Some(gh) => unsafe { put_times(&gh.checkpoints, out, cap) },
            None => 0,
        }
    })
}

// ------------------------------------------------------------------------------------------------ events ---------

fn set_mask(h: Handle, mask: u64, all_players: bool) {
    let Some(p) = me(h) else { return };
    if !p.has(PERM_READ_GAME) && mask != 0 {
        log_line(LOG_WARN, &p.m.id, "subscribe without the read-game permission: no events");
    }
    p.events.store(mask & !1, Ordering::Relaxed);
    p.all_players.store(all_players, Ordering::Relaxed);
}

unsafe extern "C" fn subscribe(h: Handle, mask: u32) {
    guard((), || set_mask(h, u64::from(mask), false))
}

unsafe extern "C" fn subscribe_ex(h: Handle, mask: u64, flags: u32) {
    guard((), || set_mask(h, mask, flags & EVENTS_ALL_PLAYERS != 0))
}

unsafe extern "C" fn post_replay_saved(h: Handle, path: *const c_char) {
    guard((), || {
        if let Some(p) = me(h) {
            crate::push_event(crate::Event {
                kind: EVENT_REPLAY_SAVED,
                path: unsafe { str_of(path) }.replace('\\', "/"),
                source: p.m.id.clone(),
                ..Default::default()
            });
        }
    })
}

// ------------------------------------------------------------------------------------------------ control --------

unsafe extern "C" fn play_map_file(h: Handle, path: *const c_char, flags: u32) -> OtmfResult {
    guard(ERR_FAILED, || unsafe { crate::control::play_map_file(h, path, flags) })
}
unsafe extern "C" fn return_to_menu(h: Handle) -> OtmfResult {
    guard(ERR_FAILED, || unsafe { crate::control::return_to_menu(h) })
}
unsafe extern "C" fn save_replay(h: Handle, name: *const c_char) -> OtmfResult {
    guard(ERR_FAILED, || unsafe { crate::control::save_replay(h, name) })
}

unsafe extern "C" fn run_on_game_thread(h: Handle, cb: OtmfCallback, user: *mut c_void) {
    guard((), || {
        if let (Some(p), Some(cb)) = (me(h), cb) {
            lock(&host().tasks).push(Task { plugin: p, cb, user: user as usize });
        }
    })
}

// ------------------------------------------------------------------------------------------------ hotkeys --------

unsafe extern "C" fn register_hotkey(h: Handle, action: *const c_char, name: *const c_char, key_text: *const c_char, cb: OtmfCallback, user: *mut c_void) -> i32 {
    guard(0, || {
        let (Some(p), Some(cb)) = (me(h), cb) else { return 0 };
        if !on_main() {
            return 0;
        }
        let action = unsafe { str_of(action) }.to_string();
        let _ = unsafe { str_of(name) };
        let default = unsafe { str_of(key_text) }.to_string();
        // The player's choice wins (host.json "hotkey.<id>.<action>", Horizon's key); "" = unbound.
        let key = format!("hotkey.{}.{}", p.m.id, action);
        let text = lock(&host().host_settings).get_string(&key).unwrap_or(default);
        let mut keys = lock(&host().hotkeys);
        if let Some(k) = keys.iter_mut().find(|k| std::ptr::eq(k.plugin, p) && k.action == action) {
            k.cb = cb;
            k.user = user as usize;
            return k.handle;
        }
        let handle = host().next_hotkey.fetch_add(1, Ordering::Relaxed) as i32;
        keys.push(Hotkey { plugin: p, handle, action, combo: crate::parse_combo(&text), text, cb, user: user as usize });
        handle
    })
}

unsafe extern "C" fn hotkey_text(h: Handle, handle: i32) -> *const c_char {
    guard(c"".as_ptr(), || {
        let Some(p) = me(h) else { return c"".as_ptr() };
        let text = lock(&host().hotkeys).iter().find(|k| k.handle == handle && std::ptr::eq(k.plugin, p)).map(|k| k.text.clone());
        p.keep(&text.unwrap_or_default())
    })
}

// ------------------------------------------------------------------------------------------------ UI -------------

unsafe extern "C" fn menu_open() -> i32 {
    if host().ui() { unsafe { ffi::otmf_ui_menu_open() } } else { 0 }
}

unsafe extern "C" fn request_restart_note(h: Handle, why: *const c_char) {
    guard((), || {
        if let Some(p) = me(h) {
            log_line(LOG_INFO, &p.m.id, &format!("restart needed: {}", unsafe { str_of(why) }));
        }
    })
}

unsafe extern "C" fn create_texture_rgba(h: Handle, w: u32, hh: u32, rgba: *const c_void) -> u64 {
    guard(0, || {
        let Some(p) = me(h) else { return 0 };
        if !p.has(PERM_UI) || !on_main() || rgba.is_null() || w == 0 || hh == 0 || w > 8192 || hh > 8192 || !host().ui() {
            return 0;
        }
        let bytes = unsafe { std::slice::from_raw_parts(rgba as *const u8, w as usize * hh as usize * 4) }.to_vec();
        let id = host().next_texture.fetch_add(1, Ordering::Relaxed);
        lock(&host().textures).push(TextureOp::Upload { id, width: w, height: hh, rgba: bytes });
        lock(&p.textures).push(id);
        id
    })
}

unsafe extern "C" fn release_texture(h: Handle, tex: u64) {
    guard((), || {
        let Some(p) = me(h) else { return };
        let mut mine = lock(&p.textures);
        if let Some(i) = mine.iter().position(|t| *t == tex) {
            mine.swap_remove(i);
            lock(&host().textures).push(TextureOp::Release(tex));
        }
    })
}

fn ui_call(h: Handle) -> Result<&'static Plugin, OtmfResult> {
    let p = me(h).ok_or(ERR_INVALID_ARG)?;
    if !p.has(PERM_UI) {
        return Err(ERR_PERMISSION);
    }
    if !on_main() {
        return Err(ERR_WRONG_THREAD);
    }
    if !host().ui() {
        return Err(ERR_NOT_SUPPORTED);
    }
    Ok(p)
}

unsafe extern "C" fn register_panel(h: Handle, def: *const OtmfPanelDef) -> OtmfResult {
    guard(ERR_FAILED, || match ui_call(h) {
        Ok(p) if !def.is_null() => unsafe { ffi::otmf_panel_register(p.owner(), def) },
        Ok(_) => ERR_INVALID_ARG,
        Err(e) => e,
    })
}

unsafe extern "C" fn unregister_panel(h: Handle, key: *const c_char) {
    guard((), || {
        if let Ok(p) = ui_call(h) {
            unsafe { ffi::otmf_panel_unregister(p.owner(), key) }
        }
    })
}

unsafe extern "C" fn panel_visible(h: Handle, key: *const c_char) -> i32 {
    guard(0, || ui_call(h).map_or(0, |p| unsafe { ffi::otmf_panel_visible(p.owner(), key) }))
}

unsafe extern "C" fn set_host_flag(h: Handle, flag: u32, on: i32) {
    guard((), || {
        if let Ok(p) = ui_call(h) {
            unsafe { ffi::otmf_owner_set_flag(p.owner(), flag, on) }
        }
    })
}

unsafe extern "C" fn host_flags() -> u32 {
    if host().ui() { unsafe { ffi::otmf_ui_host_flags() } } else { 0 }
}

unsafe extern "C" fn open_page(h: Handle, key: *const c_char) -> OtmfResult {
    guard(ERR_FAILED, || match ui_call(h) {
        Ok(p) => unsafe { ffi::otmf_ui_open_page(p.id_c.as_ptr(), key) },
        Err(e) => e,
    })
}

unsafe extern "C" fn notify(h: Handle, toast: *const OtmfToast) {
    guard((), || {
        let Some(p) = me(h) else { return };
        if toast.is_null() || !p.has(PERM_UI) || !host().ui() {
            return;
        }
        let name = cstring(&p.m.name);
        // Any thread: the toast queue has its own lock and copies the strings.
        unsafe { ffi::otmf_toast(name.as_ptr(), toast, i32::from(crate::control::answers_ghost(p.tag))) }
    })
}

unsafe extern "C" fn suspend_widgets(h: Handle, plugin_id: *const c_char, prefix: *const c_char, on: i32) -> OtmfResult {
    guard(ERR_FAILED, || match ui_call(h) {
        Ok(p) => unsafe { ffi::otmf_panels_suspend(p.owner(), plugin_id, prefix, on) },
        Err(e) => e,
    })
}

unsafe extern "C" fn select_panel(h: Handle, key: *const c_char) -> OtmfResult {
    guard(ERR_FAILED, || match ui_call(h) {
        Ok(p) => unsafe { ffi::otmf_ui_select_panel(p.id_c.as_ptr(), key) },
        Err(e) => e,
    })
}

unsafe extern "C" fn video_frame() -> *const OtmfVideoFrame {
    // Video export runs in render-bench; no plugin host there yet.
    std::ptr::null()
}

unsafe extern "C" fn current_view() -> i32 {
    if host().ui() { unsafe { ffi::otmf_ui_current_view() } } else { 0 }
}

unsafe extern "C" fn add_menu_entry(_h: Handle, _e: *const OtmfMenuEntry) -> OtmfResult {
    ERR_NOT_SUPPORTED // reserved in ABI 1.0 (spec 6.7, 6.13)
}
unsafe extern "C" fn remove_menu_entry(_h: Handle, _key: *const c_char) {}
unsafe extern "C" fn menu_context_path(_h: Handle) -> *const c_char {
    c"".as_ptr()
}

// ------------------------------------------------------------------------------------------------ network / shader
// Next package: http with budgets and the host allow-list (spec 6.9), shader slots (spec 8).

unsafe extern "C" fn http_request(h: Handle, r: *const OtmfHttpRequest, cb: OtmfHttpCallback, u: *mut c_void, out_id: *mut u64) -> OtmfResult {
    guard(ERR_FAILED, || unsafe { crate::net::http_request(h, r, cb, u, out_id) })
}
unsafe extern "C" fn http_request_sync(h: Handle, r: *const OtmfHttpRequest, out: *mut *mut OtmfHttpResponse) -> OtmfResult {
    guard(ERR_FAILED, || unsafe { crate::net::http_request_sync(h, r, out) })
}
unsafe extern "C" fn http_free_response(h: Handle, r: *mut OtmfHttpResponse) {
    guard((), || unsafe { crate::net::http_free_response(h, r) })
}
unsafe extern "C" fn http_cancel(h: Handle, id: u64) {
    guard((), || unsafe { crate::net::http_cancel(h, id) })
}
unsafe extern "C" fn http_cancel_all(h: Handle) {
    guard((), || unsafe { crate::net::http_cancel_all(h) })
}

/// Shader parameter calls (spec 8.5): `INVALID_ARG` for an unknown name, a wrong type or a missing out pointer,
/// `NOT_SUPPORTED` when the package has no (working) shader section.
fn shader_call(h: Handle, name: *const c_char, f: impl FnOnce(&'static Plugin, &str) -> OtmfResult) -> OtmfResult {
    guard(ERR_FAILED, || {
        let Some(p) = me(h) else { return ERR_INVALID_ARG };
        if !p.has(PERM_SHADER) {
            return ERR_PERMISSION;
        }
        if name.is_null() {
            return ERR_INVALID_ARG;
        }
        // SAFETY: NUL-terminated string from the plugin.
        f(p, unsafe { str_of(name) })
    })
}
fn shader_get<T>(h: Handle, name: *const c_char, out: *mut T, pick: impl FnOnce(tmf_shaderpack::Value) -> Option<T>) -> OtmfResult {
    shader_call(h, name, |p, n| {
        if out.is_null() {
            return ERR_INVALID_ARG;
        }
        match crate::shader::api_get(p, n).map(pick) {
            Ok(Some(v)) => {
                // SAFETY: out checked above; the plugin's storage.
                unsafe { out.write(v) };
                OK
            }
            Ok(None) => ERR_INVALID_ARG,
            Err(e) => e,
        }
    })
}
unsafe extern "C" fn shader_set_float(h: Handle, n: *const c_char, v: f32) -> OtmfResult {
    shader_call(h, n, |p, n| crate::shader::api_set(p, n, tmf_shaderpack::Value::Float(v)))
}
unsafe extern "C" fn shader_set_int(h: Handle, n: *const c_char, v: i32) -> OtmfResult {
    shader_call(h, n, |p, n| crate::shader::api_set(p, n, tmf_shaderpack::Value::Int(v)))
}
unsafe extern "C" fn shader_set_vec4(h: Handle, n: *const c_char, v: *const f32) -> OtmfResult {
    shader_call(h, n, |p, n| {
        if v.is_null() {
            return ERR_INVALID_ARG;
        }
        // SAFETY: four floats from the plugin (header contract).
        let x = unsafe { [*v, *v.add(1), *v.add(2), *v.add(3)] };
        crate::shader::api_set(p, n, tmf_shaderpack::Value::Vec4(x))
    })
}
unsafe extern "C" fn shader_get_float(h: Handle, n: *const c_char, o: *mut f32) -> OtmfResult {
    shader_get(h, n, o, |v| match v {
        tmf_shaderpack::Value::Float(f) => Some(f),
        _ => None,
    })
}
unsafe extern "C" fn shader_get_int(h: Handle, n: *const c_char, o: *mut i32) -> OtmfResult {
    shader_get(h, n, o, |v| match v {
        tmf_shaderpack::Value::Int(i) => Some(i),
        _ => None,
    })
}
unsafe extern "C" fn shader_get_vec4(h: Handle, n: *const c_char, o: *mut f32) -> OtmfResult {
    shader_get(h, n, o.cast::<[f32; 4]>(), |v| match v {
        tmf_shaderpack::Value::Vec4(x) => Some(x),
        _ => None,
    })
}
unsafe extern "C" fn shader_set_enabled(h: Handle, n: *const c_char, on: i32) -> OtmfResult {
    shader_call(h, n, |p, n| crate::shader::api_set_enabled(p, n, on != 0))
}
unsafe extern "C" fn shader_load_look(h: Handle, f: *const c_char) -> OtmfResult {
    shader_call(h, f, crate::shader::api_load_look)
}
unsafe extern "C" fn shader_set_look(h: Handle, look: *const c_char, level: *const c_char) -> OtmfResult {
    guard(ERR_FAILED, || {
        let Some(p) = me(h) else { return ERR_INVALID_ARG };
        // SAFETY: NULL or NUL-terminated strings from the plugin.
        match unsafe { (opt_utf8(look), opt_utf8(level)) } {
            (Ok(look), Ok(level)) => crate::shader::api_set_look(p, look, level),
            _ => ERR_INVALID_ARG,
        }
    })
}

/// Writes what `shader_get_look` reports; every out pointer may be NULL.
unsafe fn put_look(v: &(String, String, bool), look: *mut c_char, look_size: usize, level: *mut c_char, level_size: usize, auto_look: *mut i32) {
    unsafe {
        put_buf(&v.0, look, look_size);
        put_buf(&v.1, level, level_size);
        if !auto_look.is_null() {
            auto_look.write(i32::from(v.2));
        }
    }
}
unsafe extern "C" fn shader_get_look(h: Handle, look: *mut c_char, look_size: usize, level: *mut c_char, level_size: usize, auto_look: *mut i32) -> OtmfResult {
    guard(ERR_FAILED, || {
        let Some(p) = me(h) else { return ERR_INVALID_ARG };
        match crate::shader::api_get_look(p) {
            Ok(v) => {
                // SAFETY: the plugin's buffers with the sizes it gave.
                unsafe { put_look(&v, look, look_size, level, level_size, auto_look) };
                OK
            }
            Err(e) => e,
        }
    })
}

unsafe extern "C" fn capture_keyboard(h: Handle, on: i32) -> OtmfResult {
    guard(ERR_FAILED, || match ui_call(h) {
        Ok(p) => {
            p.capture_keys.store(on != 0, Ordering::Release);
            OK
        }
        Err(e) => e,
    })
}

unsafe extern "C" fn capture_view(h: Handle, width: u32, height: u32, cb: Option<OtmfViewImageCallback>, user: *mut c_void) -> OtmfResult {
    guard(ERR_FAILED, || {
        let (Some(p), Some(cb)) = (me(h), cb) else { return ERR_INVALID_ARG };
        crate::gfx::request_view(p, width, height, cb, user)
    })
}

unsafe extern "C" fn gpu_times(h: Handle, out: *mut OtmfGpuTimes) -> OtmfResult {
    guard(ERR_FAILED, || {
        let Some(p) = me(h) else { return ERR_INVALID_ARG };
        match crate::gfx::ask_gpu_times(p) {
            // SAFETY: the plugin's struct with its size set.
            Ok(t) => unsafe { fill(out, t) },
            Err(e) => e,
        }
    })
}

unsafe extern "C" fn get_hud_rects(h: Handle, out: *mut OtmfHudRect, cap: i32) -> i32 {
    guard(0, || {
        if ui_call(h).is_err() {
            return 0;
        }
        let rects = lock(&host().hud_rects);
        let n = rects.len().min(usize::try_from(cap).unwrap_or(0));
        if !out.is_null() && n > 0 {
            // SAFETY: the plugin's array of `cap` elements.
            unsafe { std::ptr::copy_nonoverlapping(rects.as_ptr(), out, n) };
        }
        rects.len() as i32
    })
}

unsafe extern "C" fn set_map_comments(h: Handle, comments: *const c_char) -> OtmfResult {
    guard(ERR_FAILED, || unsafe { crate::control::set_map_comments(h, comments) })
}

unsafe extern "C" fn shader_host_key_known(h: Handle, key: *const c_char) -> i32 {
    // SAFETY: NULL or a NUL-terminated string from the plugin.
    guard(0, || i32::from(me(h).is_some() && matches!(unsafe { opt_utf8(key) }, Ok(Some(k)) if tmf_shaderpack::host_key_known(k))))
}

unsafe extern "C" fn get_mod_packs(h: Handle, out: *mut OtmfModPack, cap: i32) -> i32 {
    guard(0, || {
        let Some(p) = me(h).filter(|p| p.has(PERM_SHADER) && on_main()) else { return 0 };
        crate::mods::list(p, |rows| {
            let n = rows.len().min(usize::try_from(cap).unwrap_or(0));
            if !out.is_null() && n > 0 {
                // SAFETY: the plugin's array of `cap` elements.
                unsafe { std::ptr::copy_nonoverlapping(rows.as_ptr(), out, n) };
            }
            rows.len() as i32
        })
    })
}

/// Who may ask or steer photo mode and the clips now.
fn photo_call(h: Handle) -> Result<&'static Plugin, OtmfResult> {
    let p = me(h).ok_or(ERR_INVALID_ARG)?;
    if !p.has(PERM_SHADER) {
        return Err(ERR_PERMISSION);
    }
    if !on_main() {
        return Err(ERR_WRONG_THREAD);
    }
    Ok(p)
}

unsafe extern "C" fn photo_get_state(h: Handle, out: *mut OtmfPhotoState) -> OtmfResult {
    guard(ERR_FAILED, || match photo_call(h) {
        // SAFETY: the plugin's struct with its size set.
        Ok(_) => unsafe { fill(out, crate::photo::state()) },
        Err(e) => e,
    })
}

unsafe extern "C" fn photo_set(h: Handle, what: u32, value: f32, text: *const c_char) -> OtmfResult {
    guard(ERR_FAILED, || {
        // SAFETY: NULL or a NUL-terminated string from the plugin.
        photo_call(h).and_then(|p| crate::photo::set(p, what, value, unsafe { opt_utf8(text) }?)).err().unwrap_or(OK)
    })
}

unsafe extern "C" fn clips_get_state(h: Handle, out: *mut OtmfClipsState) -> OtmfResult {
    guard(ERR_FAILED, || match photo_call(h).and_then(crate::clips::state) {
        // SAFETY: the plugin's struct with its size set.
        Ok(s) => unsafe { fill(out, s) },
        Err(e) => e,
    })
}

unsafe extern "C" fn clips_save(h: Handle, from_s: f64, to_s: f64, name: *const c_char, cb: Option<OtmfClipSavedCallback>, user: *mut c_void) -> OtmfResult {
    guard(ERR_FAILED, || {
        // SAFETY: NULL or a NUL-terminated string from the plugin.
        photo_call(h).and_then(|p| crate::clips::save(p, from_s, to_s, unsafe { opt_utf8(name) }?, cb, user)).err().unwrap_or(OK)
    })
}

unsafe extern "C" fn disable_self(h: Handle, reason: *const c_char) {
    guard((), || {
        if let Some(p) = me(h) {
            let why = unsafe { str_of(reason) };
            *lock(&p.disable_request) = Some(if why.is_empty() { "disabled itself".into() } else { why.to_string() });
            p.running.store(false, Ordering::Release);
        }
    })
}

pub(crate) fn table(p: &'static Plugin) -> OtmfHostApi {
    OtmfHostApi {
        size: size_of::<OtmfHostApi>() as u32,
        abi: OTMF_ABI,
        abi_minor: OTMF_ABI_MINOR,
        plugin: p.handle(),
        log: Some(log),
        get_string: Some(get_string),
        set_string: Some(set_string),
        get_int: Some(get_int),
        set_int: Some(set_int),
        get_float: Some(get_float),
        set_float: Some(set_float),
        data_folder: Some(data_folder),
        imgui_context: Some(imgui_context),
        imgui_version: Some(imgui_version),
        imgui_allocators: Some(imgui_allocators),
        imgui_layout: Some(imgui_layout),
        style: Some(style),
        ui_metrics: Some(ui_metrics),
        game_info: Some(game_info),
        get_game_state: Some(get_game_state),
        is_online: Some(is_online),
        actions_allowed: Some(actions_allowed),
        current_map: Some(current_map),
        get_car_state: Some(get_car_state),
        get_checkpoint_times: Some(get_checkpoint_times),
        local_player_count: Some(local_player_count),
        ghost_count: Some(ghost_count),
        get_ghost: Some(get_ghost),
        get_ghost_checkpoints: Some(get_ghost_checkpoints),
        subscribe: Some(subscribe),
        subscribe_ex: Some(subscribe_ex),
        post_replay_saved: Some(post_replay_saved),
        play_map_file: Some(play_map_file),
        return_to_menu: Some(return_to_menu),
        save_replay: Some(save_replay),
        run_on_game_thread: Some(run_on_game_thread),
        register_hotkey: Some(register_hotkey),
        hotkey_text: Some(hotkey_text),
        menu_open: Some(menu_open),
        request_restart_note: Some(request_restart_note),
        create_texture_rgba: Some(create_texture_rgba),
        release_texture: Some(release_texture),
        register_panel: Some(register_panel),
        unregister_panel: Some(unregister_panel),
        panel_visible: Some(panel_visible),
        set_host_flag: Some(set_host_flag),
        host_flags: Some(host_flags),
        open_page: Some(open_page),
        notify: Some(notify),
        suspend_widgets: Some(suspend_widgets),
        select_panel: Some(select_panel),
        video_frame: Some(video_frame),
        current_view: Some(current_view),
        add_menu_entry: Some(add_menu_entry),
        remove_menu_entry: Some(remove_menu_entry),
        menu_context_path: Some(menu_context_path),
        http_request: Some(http_request),
        http_request_sync: Some(http_request_sync),
        http_free_response: Some(http_free_response),
        http_cancel: Some(http_cancel),
        http_cancel_all: Some(http_cancel_all),
        shader_set_float: Some(shader_set_float),
        shader_set_int: Some(shader_set_int),
        shader_set_vec4: Some(shader_set_vec4),
        shader_get_float: Some(shader_get_float),
        shader_get_int: Some(shader_get_int),
        shader_get_vec4: Some(shader_get_vec4),
        shader_set_enabled: Some(shader_set_enabled),
        shader_load_look: Some(shader_load_look),
        disable_self: Some(disable_self),
        shader_set_look: Some(shader_set_look),
        shader_get_look: Some(shader_get_look),
        capture_keyboard: Some(capture_keyboard),
        capture_view: Some(capture_view),
        gpu_times: Some(gpu_times),
        get_hud_rects: Some(get_hud_rects),
        set_map_comments: Some(set_map_comments),
        shader_host_key_known: Some(shader_host_key_known),
        get_mod_packs: Some(get_mod_packs),
        photo_get_state: Some(photo_get_state),
        photo_set: Some(photo_set),
        clips_get_state: Some(clips_get_state),
        clips_save: Some(clips_save),
    }
}

// ------------------------------------------------------------------------------------------------ C++ hooks ------

unsafe extern "C" fn hk_get_string(key: *const c_char, out: *mut c_char, cap: u32) -> i32 {
    guard(-1, || match lock(&host().host_settings).get_string(unsafe { str_of(key) }) {
        Some(v) => unsafe { put_str(&v, out, cap) },
        None => -1,
    })
}
unsafe extern "C" fn hk_set_string(key: *const c_char, value: *const c_char) {
    guard((), || lock(&host().host_settings).set_string(unsafe { str_of(key) }, unsafe { str_of(value) }))
}
unsafe extern "C" fn hk_get_int(key: *const c_char, fallback: i32) -> i32 {
    guard(fallback, || {
        let key = unsafe { str_of(key) };
        lock(&host().host_settings).get_int(key, host_default(key, cfg!(target_os = "android")).unwrap_or(fallback))
    })
}

/// Host defaults that differ from horizon-ui-core's: on phones `ui.content_scale` starts at 125 %, its maximum
/// (spec 5.3, 17.1 point 2). Only the default; a value the player sets wins.
pub(crate) fn host_default(key: &str, phone: bool) -> Option<i32> {
    (phone && key == "ui.content_scale").then_some(125)
}
unsafe extern "C" fn hk_set_int(key: *const c_char, value: i32) {
    guard((), || lock(&host().host_settings).set_int(unsafe { str_of(key) }, value))
}
unsafe extern "C" fn hk_log(level: i32, owner: *const c_char, text: *const c_char) {
    guard((), || log_line(level, unsafe { str_of(owner) }, unsafe { str_of(text) }))
}
unsafe extern "C" fn hk_game_state() -> i32 {
    guard(0, || lock(&host().game).view.state as i32)
}

static BARLOW_REGULAR: &[u8] = include_bytes!("../../../cpp/horizon-ui-core/fonts/Barlow-Regular.ttf");
static BARLOW_MEDIUM: &[u8] = include_bytes!("../../../cpp/horizon-ui-core/fonts/Barlow-Medium.ttf");
static BARLOW_SEMIBOLD: &[u8] = include_bytes!("../../../cpp/horizon-ui-core/fonts/Barlow-SemiBold.ttf");
static BARLOW_COND_BOLD: &[u8] = include_bytes!("../../../cpp/horizon-ui-core/fonts/BarlowCondensed-Bold.ttf");
static BARLOW_COND_XBI: &[u8] = include_bytes!("../../../cpp/horizon-ui-core/fonts/BarlowCondensed-ExtraBoldItalic.ttf");
static LUCIDE: &[u8] = include_bytes!("../../../cpp/horizon-ui-core/fonts/lucide-subset.ttf");
// The launcher's font, for the look of its own (cpp/otmf_host/otmf_look.h).
static UBUNTU_LIGHT: &[u8] = epaint_default_fonts::UBUNTU_LIGHT;
// Letters and symbols in player names that Barlow lacks (horizon-ui-core merges it behind body, bold and small).
static NOTO_FALLBACK: &[u8] = include_bytes!("../../../cpp/horizon-ui-core/fonts/NotoFallback-Subset.ttf");

unsafe extern "C" fn hk_bundled_font(file: *const c_char, data: *mut *const c_void, size: *mut i32) -> i32 {
    guard(0, || {
        let bytes: &'static [u8] = match unsafe { str_of(file) } {
            "Barlow-Regular.ttf" => BARLOW_REGULAR,
            "Barlow-Medium.ttf" => BARLOW_MEDIUM,
            "Barlow-SemiBold.ttf" => BARLOW_SEMIBOLD,
            "BarlowCondensed-Bold.ttf" => BARLOW_COND_BOLD,
            "BarlowCondensed-ExtraBoldItalic.ttf" => BARLOW_COND_XBI,
            "Ubuntu-Light.ttf" => UBUNTU_LIGHT,
            "lucide-subset.ttf" => LUCIDE,
            "NotoFallback-Subset.ttf" => NOTO_FALLBACK,
            _ => return 0,
        };
        unsafe {
            *data = bytes.as_ptr() as *const c_void;
            *size = bytes.len() as i32;
        }
        1
    })
}

/// Full path of a system font by file name (`segoeui.ttf`, ...). Windows: the Fonts folder.
fn system_font_path(file: &str) -> Option<String> {
    if file.is_empty() || file.contains(['/', '\\']) {
        return None;
    }
    #[cfg(windows)]
    {
        let dir = std::env::var_os("WINDIR").map(std::path::PathBuf::from)?.join("Fonts");
        let p = dir.join(file);
        p.is_file().then(|| p.to_string_lossy().into_owned())
    }
    #[cfg(not(windows))]
    {
        // TODO(plugins, Linux/Android): fontconfig/system font search for the Exchange and Classic themes (spec 5.3);
        // the Stadium theme uses the bundled Barlow fonts and needs none.
        None
    }
}

unsafe extern "C" fn hk_system_font(file: *const c_char, out: *mut c_char, cap: u32) -> i32 {
    guard(0, || unsafe { put_str(&system_font_path(str_of(file)).unwrap_or_default(), out, cap) })
}

unsafe extern "C" fn hk_clipboard_get(out: *mut c_char, cap: u32) -> i32 {
    guard(0, || unsafe { put_str(&(host().cfg.clipboard_get)().unwrap_or_default(), out, cap) })
}
unsafe extern "C" fn hk_clipboard_set(text: *const c_char) {
    guard((), || (host().cfg.clipboard_set)(unsafe { str_of(text) }))
}

unsafe extern "C" fn hk_draw_plugin_page(tag: u64) {
    guard((), || {
        let Some(p) = plugin_by_tag(tag) else { return };
        if !p.is_running() {
            return;
        }
        if let Some(f) = p.cb().draw_menu.filter(|_| crate::has_cb(p, 3)) {
            if unsafe { ffi::otmf_call_draw(p.id_c.as_ptr(), f) } == 0 {
                crate::crashed(p, "draw_menu");
            }
        }
    })
}

unsafe extern "C" fn hk_set_plugin_enabled(tag: u64, on: i32) {
    guard((), || {
        // The client shows the rights first ([`crate::packages::take_ask`]).
        if let Some(p) = plugin_by_tag(tag).filter(|p| on != 0 && !p.was_loaded()) {
            *lock(&host().ask) = Some(p.m.id.clone());
        } else {
            lock(&host().toggles).push((tag, on != 0));
        }
    })
}

unsafe extern "C" fn hk_plugin_crashed(tag: u64, place: *const c_char) {
    guard((), || {
        if let Some(p) = plugin_by_tag(tag) {
            crate::crashed(p, unsafe { str_of(place) });
        }
    })
}

pub(crate) static HOOKS: OtmfRustHooks = OtmfRustHooks {
    host_get_string: Some(hk_get_string),
    host_set_string: Some(hk_set_string),
    host_get_int: Some(hk_get_int),
    host_set_int: Some(hk_set_int),
    log: Some(hk_log),
    game_state: Some(hk_game_state),
    bundled_font: Some(hk_bundled_font),
    system_font: Some(hk_system_font),
    clipboard_get: Some(hk_clipboard_get),
    clipboard_set: Some(hk_clipboard_set),
    draw_plugin_page: Some(hk_draw_plugin_page),
    set_plugin_enabled: Some(hk_set_plugin_enabled),
    plugin_crashed: Some(hk_plugin_crashed),
};

#[cfg(test)]
mod tests {
    #[test]
    fn phones_start_at_the_largest_content_scale() {
        assert_eq!(super::host_default("ui.content_scale", true), Some(125));
        assert_eq!(super::host_default("ui.content_scale", false), None);
        assert_eq!(super::host_default("ui.menu_size", true), None);
    }

    #[test]
    fn get_look_buffers_follow_get_string() {
        let v = ("golden-hour".to_string(), "medium".to_string(), true);
        let mut look = [0x55 as std::ffi::c_char; 8];
        let mut level = [0x55 as std::ffi::c_char; 16];
        let mut auto = -1;
        unsafe { super::put_look(&v, look.as_mut_ptr(), 5, level.as_mut_ptr(), level.len(), &mut auto) };
        let text = |b: &[std::ffi::c_char]| unsafe { std::ffi::CStr::from_ptr(b.as_ptr()) }.to_str().unwrap().to_string();
        assert_eq!(text(&look), "gold", "size - 1 bytes and a NUL");
        assert_eq!(look[5], 0x55, "nothing past size");
        assert_eq!(text(&level), "medium");
        assert_eq!(auto, 1);
        // size 0 and NULL pointers write nothing
        unsafe { super::put_look(&v, look.as_mut_ptr(), 0, std::ptr::null_mut(), 16, std::ptr::null_mut()) };
        assert_eq!(text(&look), "gold");
    }
}
