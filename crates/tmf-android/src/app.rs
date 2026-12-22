//! Android entry point (NativeActivity through android-activity/winit). Compiled as a module of the client crate
//! (`mod android` in tmf-client/src/main.rs) only for `target_os = "android"`.

use super::*;
use winit::platform::android::EventLoopBuilderExtAndroid;
use winit::platform::android::activity::AndroidApp;

#[path = "editor_touch.rs"]
mod editor_touch;
#[path = "gamepad.rs"]
mod gamepad;
#[path = "intent.rs"]
mod intent;
#[path = "logcat.rs"]
mod logcat;
#[path = "open_file.rs"]
mod open_file;
#[path = "overlay.rs"]
mod overlay;
#[path = "pad_devices.rs"]
mod pad_devices;
#[path = "screen.rs"]
mod screen;
#[path = "touch.rs"]
mod touch;
#[path = "update.rs"]
mod update;

use std::cell::RefCell;
use gamepad::{PadAxis, PadButton, PadIn, Trigger};
use crate::input::PadEv;
use tmf_editor_app::touch::TouchContext;
use touch::{Btn, EdBtn, Mode as TouchMode, Phase as TouchPhaseOwn, Touch};
use winit::event::{DeviceId, MouseButton, TouchPhase};
use winit::keyboard::{Key, NamedKey};
use winit::platform::android::activity::input::{Axis as AxisCode, InputEvent, KeyAction};

thread_local! {
    // Main thread only: window events and the frame encoding both run there.
    static TOUCH: RefCell<Touch> = RefCell::new(Touch::new(touch::layout_file()));
    /// Between `suspended` and `resumed` there is no native window to draw into.
    static SUSPENDED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// For reading new intents while running ("Open with" on a running app).
    static ANDROID_APP: RefCell<Option<AndroidApp>> = const { RefCell::new(None) };
    /// A link of the intent that started the app, for `poll_intent`.
    static PENDING_LINK: RefCell<Option<String>> = const { RefCell::new(None) };
    static INTENT_POLLED: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
    /// Gamepad events taken from the activity's input queue (`input_filter`) until the client reads them.
    static PADS: RefCell<PadFeed> = RefCell::new(PadFeed::default());
    static GESTURES: RefCell<editor_touch::Gestures> = RefCell::new(editor_touch::Gestures::new());
    /// Device of the last touch, for pointer events the gestures send between touches.
    static TOUCH_DEVICE: std::cell::Cell<Option<DeviceId>> = const { std::cell::Cell::new(None) };
    static UPDATE: RefCell<UpdateState> = RefCell::new(UpdateState::default());
    static KEEP_ON: RefCell<screen::KeepOn> = RefCell::new(screen::KeepOn::default());
    /// The on-screen keyboard is shown for a plugin's text field.
    static SOFT_INPUT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[derive(Default)]
struct UpdateState {
    rx: Option<std::sync::mpsc::Receiver<update::Msg>>,
    /// The release the notice offers, until the player answered.
    found: Option<tmf_update::Release>,
    asked: bool,
}

/// Starts the update check of the app start (not in automated runs).
fn start_update_check(settings: &Settings, automated: bool) {
    let internal = std::env::var_os("TMF_ANDROID_INTERNAL").map(PathBuf::from);
    // A previous download was installed (this is the new app) or abandoned.
    if let Some(i) = &internal {
        let _ = std::fs::remove_dir_all(update::dir(i));
    }
    let test = std::env::var_os("TMF_UPDATE_TEST_PORT").is_some();
    if automated || internal.is_none() || !(settings.updates.check_on_start || test) {
        return;
    }
    let rx = update::start_check(update::client(), settings.updates.skipped_version.clone());
    UPDATE.with(|u| u.borrow_mut().rx = Some(rx));
}

#[derive(Default)]
struct PadFeed {
    mapper: gamepad::Mapper,
    /// For the client's `Pad` (input.rs).
    client: Vec<PadEv>,
    /// For the egui layer (Start = pause), which on the PC reads its own gilrs (`tmf_ui::gamepad::GamepadPump`).
    ui: Vec<PadIn>,
    ui_stick: [f32; 2],
    /// Pad used since the last look (hides the touch driving buttons).
    used: bool,
    /// The last pad was unplugged since the last look.
    gone: bool,
    last_input: Option<Instant>,
    devices: Vec<(i32, String)>,
    polled: Option<Instant>,
}

fn pad_log() -> bool {
    static LOG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LOG.get_or_init(|| std::env::var_os("TMF_PAD_LOG").is_some())
}

fn gilrs_button(b: PadButton) -> gilrs::Button {
    use gilrs::Button as G;
    match b {
        PadButton::South => G::South,
        PadButton::East => G::East,
        PadButton::West => G::West,
        PadButton::North => G::North,
        PadButton::LeftTrigger => G::LeftTrigger,
        PadButton::RightTrigger => G::RightTrigger,
        PadButton::Select => G::Select,
        PadButton::Start => G::Start,
        PadButton::Mode => G::Mode,
        PadButton::LeftThumb => G::LeftThumb,
        PadButton::RightThumb => G::RightThumb,
        PadButton::DPadUp => G::DPadUp,
        PadButton::DPadDown => G::DPadDown,
        PadButton::DPadLeft => G::DPadLeft,
        PadButton::DPadRight => G::DPadRight,
    }
}

fn pad_event(i: PadIn) -> PadEv {
    match i {
        PadIn::Button(b, true) => PadEv::Pressed(gilrs_button(b)),
        PadIn::Button(b, false) => PadEv::Released(gilrs_button(b)),
        PadIn::Trigger(Trigger::Left, v) => PadEv::Value(gilrs::Button::LeftTrigger2, v),
        PadIn::Trigger(Trigger::Right, v) => PadEv::Value(gilrs::Button::RightTrigger2, v),
        PadIn::Axis(a, v) => PadEv::Axis(
            match a {
                PadAxis::LeftStickX => gilrs::Axis::LeftStickX,
                PadAxis::LeftStickY => gilrs::Axis::LeftStickY,
                PadAxis::RightStickX => gilrs::Axis::RightStickX,
                PadAxis::RightStickY => gilrs::Axis::RightStickY,
            },
            v,
        ),
    }
}

fn push_pad(ins: Vec<PadIn>) {
    if ins.is_empty() {
        return;
    }
    PADS.with(|p| {
        let mut p = p.borrow_mut();
        for i in ins {
            if pad_log() {
                eprintln!("pad {i:?}");
            }
            if i.is_use() {
                p.used = true;
                p.last_input = Some(Instant::now());
            }
            p.client.push(pad_event(i));
            p.ui.push(i);
        }
        // Nobody reads them for a while (no race, no egui screen): keep the latest only.
        if p.client.len() > 256 {
            p.client.drain(..128);
        }
        if p.ui.len() > 64 {
            p.ui.drain(..32);
        }
    });
}

/// Installed on the activity's input queue (vendored android-activity): gamepad keys and joystick motion go to the
/// pad path; winit would turn joystick motion into touches and drop every axis but X/Y.
fn input_filter(ev: &InputEvent<'_>) -> bool {
    match ev {
        InputEvent::MotionEvent(m) => {
            if !gamepad::is_joystick_motion(u32::from(m.source())) {
                return false;
            }
            if m.pointer_count() > 0 {
                let p = m.pointer_at_index(0);
                let ins = PADS.with(|f| f.borrow_mut().mapper.motion(|a| p.axis_value(AxisCode::from(a))));
                push_pad(ins);
            }
            true
        }
        InputEvent::KeyEvent(k) => {
            if !gamepad::is_pad_source(u32::from(k.source())) {
                return false;
            }
            let down = match k.action() {
                KeyAction::Down => true,
                KeyAction::Up => false,
                _ => return false,
            };
            let code = u32::from(k.key_code());
            let ins = PADS.with(|f| f.borrow_mut().mapper.key(code, down, k.repeat_count() > 0));
            match ins {
                Some(ins) => {
                    push_pad(ins);
                    true
                }
                None => false,
            }
        }
        _ => false,
    }
}

/// Pad events for `input::Pad::poll`.
pub(crate) fn take_pad_events() -> Vec<PadEv> {
    PADS.with(|p| std::mem::take(&mut p.borrow_mut().client))
}

/// Frame rate limit chosen on the touch edit screen (0: none).
pub(crate) fn fps_limit() -> u32 {
    TOUCH.with(|t| t.borrow().layout.fps)
}

/// In the background: the event loop waits instead of polling (no frames are drawn anyway).
pub(crate) fn suspended() -> bool {
    SUSPENDED.with(|s| s.get())
}

/// A pad is connected, or one was used in the last seconds (injected test events come without a device).
pub(crate) fn pad_present() -> bool {
    PADS.with(|p| {
        let p = p.borrow();
        !p.devices.is_empty() || p.last_input.is_some_and(|t| t.elapsed() < Duration::from_secs(5))
    })
}

/// The pad's buttons and left stick for the egui screens, as `GamepadPump::poll` does on the PC.
pub(crate) fn pump_ui_pad(ui: &mut tmf_ui::UiLayer) {
    let (ins, mut stick) = PADS.with(|p| {
        let mut p = p.borrow_mut();
        (std::mem::take(&mut p.ui), p.ui_stick)
    });
    let mut moved = false;
    for i in ins {
        match i {
            PadIn::Button(b, down) => {
                if let Some(m) = tmf_ui::gamepad::map_button(gilrs_button(b)) {
                    ui.gamepad_button(m, down);
                }
            }
            PadIn::Axis(PadAxis::LeftStickX, v) => {
                stick[0] = v;
                moved = true;
            }
            PadIn::Axis(PadAxis::LeftStickY, v) => {
                stick[1] = v;
                moved = true;
            }
            _ => {}
        }
    }
    if moved {
        ui.gamepad_axes(stick[0], stick[1]);
        PADS.with(|p| p.borrow_mut().ui_stick = stick);
    }
}

/// Looks for plugged and unplugged pads about once a second.
fn poll_pad_devices() {
    let due = PADS.with(|p| p.borrow().polled.is_none_or(|t| t.elapsed() >= Duration::from_secs(1)));
    if !due {
        return;
    }
    let list = ANDROID_APP.with(|a| a.borrow().as_ref().map(pad_devices::list));
    PADS.with(|p| {
        let mut p = p.borrow_mut();
        p.polled = Some(Instant::now());
        let Some(list) = list else { return };
        let list = match list {
            Ok(l) => l,
            Err(e) => {
                eprintln!("tmf-android: input devices not readable: {e}");
                return;
            }
        };
        if list == p.devices {
            return;
        }
        eprintln!("tmf-android: Gamepads {list:?}");
        if p.devices.is_empty() {
            p.client.push(PadEv::Connected);
        } else if list.is_empty() {
            p.mapper.reset();
            p.client.push(PadEv::Disconnected);
            p.ui_stick = [0.0; 2];
            p.gone = true;
            p.last_input = None;
        }
        p.devices = list;
    });
}

fn now_s() -> f64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

/// What the current intent brought.
enum Opened {
    /// Copy of the file, if it is a track or replay: `<data>/opened/<name>`.
    File(PathBuf),
    /// A TMX page address or shared text (`tmxlink.rs`).
    Link(String),
}

fn take_opened(app: &AndroidApp) -> Option<Opened> {
    let inc = match intent::take(app) {
        Ok(Some(intent::Intent::File(inc))) => inc,
        Ok(Some(intent::Intent::Link(text))) => {
            eprintln!("tmf-android: link {} characters", text.chars().count());
            return Some(Opened::Link(text));
        }
        Ok(None) => return None,
        Err(e) => {
            eprintln!("tmf-android: intent not readable: {e}");
            return None;
        }
    };
    let bytes = match inc.bytes {
        Ok(b) => b,
        Err(e) => {
            eprintln!("tmf-android: file {} not readable: {e}", inc.uri);
            return None;
        }
    };
    let dir = tmf_paths::data_dir()?.join("opened");
    match open_file::store(&dir, inc.name.as_deref(), &bytes) {
        Ok(p) => {
            eprintln!("tmf-android: opened {} ({:?}, {} bytes) -> {}", inc.uri, inc.name, bytes.len(), p.display());
            Some(Opened::File(p))
        }
        Err(e) => {
            eprintln!("tmf-android: {} ({:?}) not opened: {e}", inc.uri, inc.name);
            None
        }
    }
}

/// The touch buttons on screen, for plugins (`get_hud_rects`).
pub fn touch_rects() -> Vec<[f32; 4]> {
    TOUCH.with(|t| t.borrow().rects())
}

/// Called by `Gfx::encode` after the UI: the touch buttons over everything.
pub fn render_overlay(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    format: wgpu::TextureFormat,
    enc: &mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    size: [u32; 2],
) {
    let shapes = TOUCH.with(|t| t.borrow().shapes());
    overlay::render(device, queue, format, enc, view, size, &shapes);
}

impl App {
    /// App in the background (home key, call, screen off): pause a running race, stop drawing.
    pub(crate) fn android_suspended(&mut self, el: &ActiveEventLoop) {
        SUSPENDED.with(|s| s.set(true));
        // No frames run in the background, so the per-frame volume update would never mute.
        self.focused = false;
        self.silence_audio();
        let released = TOUCH.with(|t| t.borrow_mut().set_mode(TouchMode::Hidden));
        self.touch_apply(el, released.changed);
        self.release_driving();
        if matches!(self.phase, Phase::Race(_)) && self.ui.screen == Screen::Race {
            self.handle_actions(el, vec![UiAction::OpenPause]);
        }
        if let Some(g) = self.gfx.as_mut() {
            g.suspend();
        }
    }

    fn silence_audio(&mut self) {
        if let Some(u) = self.ui_sounds.as_mut() {
            u.set_volume(0.0);
            u.set_music_volume(0.0);
        }
        if let Phase::Race(race) = &mut self.phase
            && let Some(snd) = race.sound.as_mut()
        {
            snd.set_volumes(tmf_audio::Volumes { master: 0.0, engine: 0.0, effects: 0.0, music: 0.0 });
        }
        self.pause_audio(true);
    }

    /// A running output stream keeps the audio path and a mixing thread busy even when silent.
    fn pause_audio(&mut self, paused: bool) {
        if let Some(u) = self.ui_sounds.as_ref() {
            u.set_paused(paused);
        }
        if let Phase::Race(race) = &self.phase
            && let Some(snd) = race.sound.as_ref()
        {
            snd.set_paused(paused);
        }
    }

    /// `FLAG_KEEP_SCREEN_ON` while a race or replay runs (`screen::wanted`).
    fn sync_keep_screen_on(&self) {
        let race_view = matches!(self.phase, Phase::Race(_)) && self.ui.screen == Screen::Race;
        let paused = matches!(&self.phase, Phase::Race(r) if r.paused);
        let Some(on) = KEEP_ON.with(|k| k.borrow_mut().change(screen::wanted(race_view, paused))) else { return };
        ANDROID_APP.with(|a| {
            if let Some(app) = a.borrow().as_ref()
                && let Err(e) = intent::keep_screen_on(app, on)
            {
                eprintln!("tmf-android: keep screen on {on}: {e}");
            }
        });
    }

    /// The on-screen keyboard follows ImGui's text focus of the plugin host (docs/PLUGIN-API.md 5.2) and the menu's
    /// own text entries (list search, profile name, file name). The characters come back as key events with text,
    /// which `plugin_host` hands to ImGui and `menu_window_event` to `MenuFront::type_text`/`backspace`/`confirm_text`.
    fn sync_soft_input(&self) {
        let want = tmf_plugins::input::wants_text() || self.menu.as_ref().is_some_and(|m| m.text_entry_open());
        if SOFT_INPUT.with(|s| s.replace(want)) == want {
            return;
        }
        ANDROID_APP.with(|a| {
            if let Some(app) = a.borrow().as_ref() {
                if want { app.show_soft_input(true) } else { app.hide_soft_input(false) }
            }
        });
    }

    /// Back in the foreground: a new surface for the new native window.
    pub(crate) fn android_resumed(&mut self) {
        SUSPENDED.with(|s| s.set(false));
        KEEP_ON.with(|k| k.borrow_mut().forget());
        self.focused = true;
        self.pause_audio(false);
        if let Some(g) = self.gfx.as_mut() {
            if let Err(e) = g.recreate_surface() {
                eprintln!("Resume: {e}");
            }
            g.window.request_redraw();
        }
    }

    /// Which touch layer the current state wants.
    fn touch_mode(&self) -> TouchMode {
        if let Phase::Editor(ed) = &self.phase {
            return match ed.touch_context() {
                TouchContext::Build => TouchMode::Editor,
                TouchContext::Drive => TouchMode::Drive,
                TouchContext::Other => TouchMode::Hidden,
            };
        }
        let Phase::Race(race) = &self.phase else { return TouchMode::Hidden };
        // The touch layer draws over the plugin layer and would take the fingers meant for the open plugin menu.
        if self.load_ready || tmf_plugins::input::menu_open() {
            return TouchMode::Hidden;
        }
        match self.ui.screen {
            Screen::Race if race.mode == Mode::Live && !race.watching && !self.race_menu_active() => TouchMode::Drive,
            Screen::Pause => TouchMode::Paused,
            _ => TouchMode::Hidden,
        }
    }

    fn touch_apply(&mut self, el: &ActiveEventLoop, changed: Vec<(Btn, bool)>) {
        if let Phase::Editor(ed) = &mut self.phase {
            // The editor's test drive: its own keys (`tmf-editor-app/src/drive.rs`; Escape ends the drive).
            for (b, pressed) in changed {
                let code = match b {
                    Btn::Gas => KeyCode::ArrowUp,
                    Btn::Brake => KeyCode::ArrowDown,
                    Btn::Left => KeyCode::ArrowLeft,
                    Btn::Right => KeyCode::ArrowRight,
                    Btn::Respawn => KeyCode::Enter,
                    Btn::Restart => KeyCode::Backspace,
                    Btn::Pause => KeyCode::Escape,
                    Btn::Plugins => continue,
                };
                ed.touch_key(code, pressed);
            }
            return;
        }
        for (b, pressed) in changed {
            let action = match b {
                Btn::Gas => Action::Accelerate,
                Btn::Brake => Action::Brake,
                Btn::Left => Action::SteerLeft,
                Btn::Right => Action::SteerRight,
                Btn::Respawn => Action::Respawn,
                Btn::Restart => Action::GiveUp,
                Btn::Pause => {
                    if pressed {
                        self.handle_actions(el, vec![UiAction::OpenPause]);
                    }
                    continue;
                }
                Btn::Plugins => continue,
            };
            let code = self.keys.map().keys(action).next();
            if let Some(code) = code {
                self.on_race_key(code, pressed, false);
            }
        }
    }

    /// A file opened while the app runs: the same request as `/file=` at startup (`TrackRequest::from_args`
    /// without `--live`; a Challenge is driven live, a Replay watched), from wherever the app is.
    fn android_open(&mut self, path: PathBuf) {
        self.open_file_now(path);
    }

    /// New intents arrive without an event of their own (onNewIntent, then onResume); looking twice a second is
    /// enough and costs a few JNI calls.
    fn poll_intent(&mut self, el: &ActiveEventLoop) {
        // A link that started the app waits here for the window (the download needs the menu for its messages).
        if let Some(text) = PENDING_LINK.with(|p| p.borrow_mut().take()) {
            self.open_link_text(el, &text, true);
        }
        let due = INTENT_POLLED.with(|t| t.get().is_none_or(|t| t.elapsed() >= Duration::from_millis(500)));
        if !due {
            return;
        }
        INTENT_POLLED.with(|t| t.set(Some(Instant::now())));
        match ANDROID_APP.with(|a| a.borrow().as_ref().and_then(take_opened)) {
            Some(Opened::File(p)) => self.android_open(p),
            Some(Opened::Link(text)) => self.open_link_text(el, &text, true),
            None => {}
        }
    }

    /// Results of the update check and download; shows the notice once the main menu is idle.
    fn poll_update(&mut self) {
        let msg = UPDATE.with(|u| u.borrow().rx.as_ref().and_then(|rx| rx.try_recv().ok()));
        match msg {
            Some(update::Msg::Found(r)) => {
                eprintln!("tmf-android: update {} available (app {})", r.version, update::current());
                UPDATE.with(|u| {
                    let mut u = u.borrow_mut();
                    u.rx = None;
                    u.found = Some(r);
                });
            }
            Some(update::Msg::Ready(p)) => {
                UPDATE.with(|u| u.borrow_mut().rx = None);
                eprintln!("tmf-android: update verified: {}", p.display());
                let res = ANDROID_APP.with(|a| a.borrow().as_ref().map(intent::install_apk));
                if let Some(Err(e)) = res {
                    eprintln!("tmf-android: installer not opened: {e}");
                }
            }
            Some(update::Msg::Failed(e)) => {
                UPDATE.with(|u| *u.borrow_mut() = UpdateState::default());
                eprintln!("tmf-android: update: {e}");
            }
            None => {}
        }
        let offer = UPDATE.with(|u| {
            let u = u.borrow();
            u.found.as_ref().filter(|_| !u.asked).map(|r| r.version.to_string())
        });
        if let Some(v) = offer
            && !matches!(self.phase, Phase::Race(_) | Phase::Editor(_))
            && let Some(m) = self.menu.as_mut().filter(|m| m.ready())
            && m.ask_update(&v)
        {
            UPDATE.with(|u| u.borrow_mut().asked = true);
        }
    }

    /// "Update" in the notice: download and check in the background, then the system installer.
    pub(crate) fn android_update_now(&mut self) {
        let Some(internal) = std::env::var_os("TMF_ANDROID_INTERNAL").map(PathBuf::from) else { return };
        let Some(r) = UPDATE.with(|u| u.borrow_mut().found.take()) else { return };
        eprintln!("tmf-android: downloading update {}", r.version);
        let rx = update::start_download(update::client(), r, update::dir(&internal));
        UPDATE.with(|u| u.borrow_mut().rx = Some(rx));
    }

    /// Back key: what Esc does (pause in the race, back in the menus).
    fn android_back(&mut self, el: &ActiveEventLoop) {
        let menu_on = self.original_menu_active() || self.race_menu_active();
        if menu_on && let Some(m) = self.menu.as_mut().filter(|m| m.ready()) {
            let reqs = m.input(tmf_menu::interact::Input::Key(tmf_menu::interact::Key::Back), &self.catalog);
            self.menu_requests(el, reqs);
        } else if matches!(self.phase, Phase::Race(_)) && self.ui.screen == Screen::Race {
            self.handle_actions(el, vec![UiAction::OpenPause]);
        }
    }

    /// Editor gestures: pointer and left button through the window path, the camera directly.
    fn editor_gestures(&mut self, el: &ActiveEventLoop, id: WindowId, outs: Vec<editor_touch::Out>) {
        use editor_touch::Out;
        let device_id = TOUCH_DEVICE.with(|d| d.get()).unwrap_or(DeviceId::dummy());
        for o in outs {
            let ev = match o {
                Out::Pointer(p) => WindowEvent::CursorMoved { device_id, position: winit::dpi::PhysicalPosition::new(f64::from(p[0]), f64::from(p[1])) },
                Out::Press => WindowEvent::MouseInput { device_id, state: ElementState::Pressed, button: MouseButton::Left },
                Out::Release => WindowEvent::MouseInput { device_id, state: ElementState::Released, button: MouseButton::Left },
                Out::Leave => WindowEvent::CursorLeft { device_id },
                Out::Pan(..) | Out::Turn(..) | Out::Zoom(_) => {
                    if let Phase::Editor(ed) = &mut self.phase {
                        match o {
                            Out::Pan(a2, b2) => ed.touch_pan((f64::from(a2[0]), f64::from(a2[1])), (f64::from(b2[0]), f64::from(b2[1]))),
                            Out::Turn(y, p) => ed.touch_turn(y, p),
                            Out::Zoom(f) => ed.touch_zoom(f),
                            _ => {}
                        }
                    }
                    continue;
                }
            };
            self.window_event(el, id, ev);
        }
    }

    /// The editor's buttons: the keys they stand for, pressed and released.
    fn editor_buttons(&mut self, pressed: Vec<EdBtn>) {
        let Phase::Editor(ed) = &mut self.phase else { return };
        for b in pressed {
            let code = match b {
                EdBtn::Rotate => KeyCode::ControlRight,
                EdBtn::Delete => KeyCode::Delete,
                EdBtn::Undo => KeyCode::KeyU,
                EdBtn::Test => KeyCode::Enter,
                EdBtn::Up => KeyCode::ArrowUp,
                EdBtn::Down => KeyCode::ArrowDown,
                EdBtn::Left => KeyCode::ArrowLeft,
                EdBtn::Right => KeyCode::ArrowRight,
                EdBtn::Place => KeyCode::Space,
                EdBtn::Raise => KeyCode::PageUp,
                EdBtn::Lower => KeyCode::PageDown,
            };
            ed.touch_key(code, true);
            ed.touch_key(code, false);
        }
    }

    /// Android input before the client's own handling: touch buttons, touches as a mouse for the menus, the back
    /// key. `true` = handled here.
    pub(crate) fn android_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: &WindowEvent) -> bool {
        if SUSPENDED.with(|s| s.get()) && matches!(event, WindowEvent::RedrawRequested) {
            return true;
        }
        self.poll_intent(el);
        if matches!(event, WindowEvent::RedrawRequested) {
            self.poll_update();
            self.sync_keep_screen_on();
            self.sync_soft_input();
        }
        poll_pad_devices();
        let mode = self.touch_mode();
        let editor = matches!(self.phase, Phase::Editor(_));
        let plugins = !editor && self.plugins.can_open_menu();
        // No respawn after the finish; the client sends no driving input then anyway.
        let finished = matches!(&self.phase, Phase::Race(r) if r.view.curr.snap.race_completed);
        let (used, gone) = PADS.with(|p| {
            let mut p = p.borrow_mut();
            (std::mem::take(&mut p.used), std::mem::take(&mut p.gone))
        });
        let mut changed = TOUCH.with(|t| {
            let mut t = t.borrow_mut();
            t.pad_drives = !editor;
            t.plugins = plugins;
            let mut c = t.set_mode(mode).changed;
            c.extend(t.set_respawn(!finished).changed);
            if gone {
                t.pad_gone();
            }
            if used {
                c.extend(t.pad_used().changed);
            }
            c
        });
        if mode != TouchMode::Editor {
            let outs = GESTURES.with(|g| g.borrow_mut().reset());
            if !outs.is_empty() && editor {
                self.editor_gestures(el, id, outs);
            }
        } else if matches!(event, WindowEvent::RedrawRequested) {
            let outs = GESTURES.with(|g| g.borrow_mut().frame(now_s()));
            self.editor_gestures(el, id, outs);
        }
        changed.dedup();
        self.touch_apply(el, changed);
        // Touch layer, gestures and menus work in frame pixels, which are fewer than the window's when a lower
        // resolution is chosen in the display dialog (`Gfx::set_render_resolution`).
        if let Some((w, h)) = self.gfx.as_ref().map(|g| g.size()) {
            TOUCH.with(|t| t.borrow_mut().set_screen(w as f32, h as f32));
            GESTURES.with(|g| g.borrow_mut().set_height(h as f32));
        }
        match event {
            WindowEvent::Resized(size) => {
                let frame = self.gfx.as_ref().map_or((size.width, size.height), |g| g.frame_size_for(size.width, size.height));
                TOUCH.with(|t| t.borrow_mut().set_screen(frame.0 as f32, frame.1 as f32));
                GESTURES.with(|g| g.borrow_mut().set_height(frame.1 as f32));
                if let Some(m) = self.menu.as_mut() {
                    m.set_video_modes(original_options::phone_modes([size.width, size.height]));
                }
                false
            }
            WindowEvent::Touch(t) => {
                let s = self.gfx.as_ref().map_or([1.0; 2], |g| g.pointer_scale());
                let p = [t.location.x as f32 * s[0], t.location.y as f32 * s[1]];
                let phase = match t.phase {
                    TouchPhase::Started => TouchPhaseOwn::Down,
                    TouchPhase::Moved => TouchPhaseOwn::Move,
                    TouchPhase::Ended | TouchPhase::Cancelled => TouchPhaseOwn::Up,
                };
                let out = TOUCH.with(|tt| tt.borrow_mut().on_touch(t.id, phase, p));
                // `TMF_TOUCH_LOG=1` in env.txt: every finger in the logcat (checking multi-finger driving on a device).
                static LOG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
                if *LOG.get_or_init(|| std::env::var_os("TMF_TOUCH_LOG").is_some()) {
                    let held = TOUCH.with(|tt| tt.borrow().held());
                    eprintln!("touch {} {:?} {:.0},{:.0} -> {:?}, held {held:?}", t.id, t.phase, p[0], p[1], out.changed);
                }
                self.touch_apply(el, out.changed);
                self.editor_buttons(out.editor);
                if out.plugin_menu {
                    self.plugins.open_menu();
                }
                if out.consumed {
                    return true;
                }
                TOUCH_DEVICE.with(|d| d.set(Some(t.device_id)));
                if TOUCH.with(|tt| tt.borrow().mode == TouchMode::Editor) {
                    let ph = match phase {
                        TouchPhaseOwn::Down => editor_touch::Phase::Down,
                        TouchPhaseOwn::Move => editor_touch::Phase::Move,
                        TouchPhaseOwn::Up => editor_touch::Phase::Up,
                    };
                    let outs = GESTURES.with(|g| g.borrow_mut().on_touch(t.id, ph, p, now_s()));
                    self.editor_gestures(el, id, outs);
                    return true;
                }
                // The menus and dialogs take a mouse: the touch point becomes the cursor, the finger the left button.
                let device_id = t.device_id;
                let position = winit::dpi::PhysicalPosition::new(f64::from(p[0]), f64::from(p[1]));
                self.window_event(el, id, WindowEvent::CursorMoved { device_id, position });
                let state = match t.phase {
                    TouchPhase::Started => Some(ElementState::Pressed),
                    TouchPhase::Ended | TouchPhase::Cancelled => Some(ElementState::Released),
                    TouchPhase::Moved => None,
                };
                if let Some(state) = state {
                    self.window_event(el, id, WindowEvent::MouseInput { device_id, state, button: MouseButton::Left });
                }
                true
            }
            WindowEvent::KeyboardInput { event: k, .. }
                if k.logical_key == Key::Named(NamedKey::BrowserBack) || k.physical_key == PhysicalKey::Code(KeyCode::BrowserBack) =>
            {
                if let Phase::Editor(ed) = &mut self.phase {
                    // The editor's Escape: ends the test drive, closes dialogs, asks before leaving.
                    if !k.repeat {
                        ed.touch_key(KeyCode::Escape, k.state == ElementState::Pressed);
                    }
                    return true;
                }
                if k.state == ElementState::Pressed && !k.repeat {
                    let editing = TOUCH.with(|t| t.borrow().mode == TouchMode::Edit);
                    if self.plugins.menu_open() || tmf_plugins::input::captured() {
                        self.plugins.menu_back();
                    } else if editing {
                        TOUCH.with(|t| t.borrow_mut().mode = TouchMode::Paused);
                    } else {
                        self.android_back(el);
                    }
                }
                true
            }
            _ => false,
        }
    }
}

/// Developer hook: command-line arguments for the client, one file `<data>/args.txt` (whitespace separated), so
/// `adb push` can start a track directly. Players never have the file.
fn dev_args() -> Vec<String> {
    let Some(file) = tmf_paths::data_dir().map(|d| d.join("args.txt")) else { return Vec::new() };
    std::fs::read_to_string(file).map(|t| t.split_whitespace().map(str::to_string).collect()).unwrap_or_default()
}

/// Developer hook like `args.txt`: `KEY=VALUE` lines of `<data>/env.txt` (e.g. `TMF_FORCE_NO_BC=1`), since an
/// Android app cannot be started with environment variables.
fn dev_env() -> Vec<(String, String)> {
    let Some(file) = tmf_paths::data_dir().map(|d| d.join("env.txt")) else { return Vec::new() };
    let text = std::fs::read_to_string(file).unwrap_or_default();
    text.lines()
        .filter_map(|l| l.trim().split_once('='))
        .filter(|(k, _)| !k.is_empty() && !k.starts_with('#'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect()
}

#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    logcat::redirect_stdio();
    // SAFETY: runs first on the app's main thread; none of our threads exists yet to read the environment.
    unsafe {
        if let Some(p) = app.external_data_path() {
            std::env::set_var("TMF_ANDROID_FILES", p);
        }
        if let Some(p) = app.internal_data_path() {
            std::env::set_var("TMF_ANDROID_INTERNAL", p);
        }
    }
    // OpenSSL (native-tls in tmf-tmx) has no CA store of its own on Android.
    // SAFETY: as above.
    unsafe { std::env::set_var("SSL_CERT_DIR", "/system/etc/security/cacerts") };
    let env = dev_env();
    for (k, v) in &env {
        // SAFETY: as above.
        unsafe { std::env::set_var(k, v) };
    }
    let started = Instant::now();
    let mut raw = dev_args();
    // "Open with": the copy goes to the client like the original's `/file=` from the Windows shell.
    match take_opened(&app) {
        Some(Opened::File(p)) => raw.push(format!("/file={}", p.display())),
        Some(Opened::Link(text)) => PENDING_LINK.with(|p| *p.borrow_mut() = Some(text)),
        None => {}
    }
    ANDROID_APP.with(|a| *a.borrow_mut() = Some(app.clone()));
    winit::platform::android::activity::set_input_filter(input_filter);
    tmf_editor_app::touch::set_post_draw(render_overlay);
    let packs = tmf_paths::find_packs(None);
    eprintln!("tmf-android: start, data {:?}, packs {packs:?}, arguments {raw:?}, environment {env:?}", tmf_paths::data_dir());
    // Storage access differs per copy method and Android version; this line tells which folder is readable.
    if let Some(game) = packs.as_deref().map(tmf_paths::game_dir_of) {
        let campaigns = tmf_paths::resolve_ci(&game, "GameData/Tracks/Campaigns");
        let listed = campaigns.as_deref().map(|d| std::fs::read_dir(d).map(|it| it.count()));
        eprintln!("tmf-android: campaigns {campaigns:?}: {listed:?}");
    }
    let args = match Args::parse(raw.into_iter()) {
        Ok(a) => a,
        Err(msg) => {
            eprintln!("args.txt: {msg}");
            Args::parse(std::iter::empty()).unwrap_or_else(|_| unreachable!("no arguments always parse"))
        }
    };
    // As on the PC: automated runs never write the settings; `TMF_SETTINGS=<file>` (env.txt) measures with the
    // player's real graphics options.
    let (settings, settings_path) = if args.automated() {
        let s = std::env::var_os("TMF_SETTINGS").map(PathBuf::from).map(|p| {
            Settings::load(&p).unwrap_or_else(|e| {
                eprintln!("{e}");
                Settings::default()
            })
        });
        (s.unwrap_or_default(), None)
    } else {
        let path = Settings::default_path();
        let s = Settings::load(&path).unwrap_or_else(|e| {
            eprintln!("{e}");
            Settings::default()
        });
        (s, Some(path))
    };
    export_lightmap_quality(&settings);
    start_update_check(&settings, args.automated());

    let event_loop = match EventLoop::builder().with_android_app(app).build() {
        Ok(l) => l,
        Err(e) => {
            // winit allows one event loop per process; a recreated activity in the same process ends here.
            eprintln!("Event loop: {e}");
            return;
        }
    };
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = App::new(args, settings, settings_path);
    app.apply_controls();
    eprintln!("tmf-android: event loop after {} ms", started.elapsed().as_millis());
    if let Err(e) = event_loop.run_app(&mut app) {
        eprintln!("Event loop: {e}");
    }
    // Quit: winit allows one event loop per process, and Android keeps the process after the activity is gone, so
    // the next start (launcher, "Open with") would find no event loop. End the process with the activity.
    drop(app);
    if let Some(a) = ANDROID_APP.with(|a| a.borrow_mut().take()) {
        if let Err(e) = intent::finish(&a) {
            eprintln!("tmf-android: finish: {e}");
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    eprintln!("tmf-android: end");
    std::process::exit(0);
}
