//! Menus and HUD for the TMNF-Rust client.
//!
//! Layout: `egui` (pure core, no platform code) draws, an own wgpu 31 painter (`painter`)
//! uploads the meshes to the GPU; input comes from winit events and gamepad buttons.
//! The client owns the state (`UiState`); the UI reports requests as `UiAction`.
//! Integration: see `UiLayer`.

pub mod addons;
pub mod colorcode;
pub mod input;
pub mod key_list;
pub mod lang;
pub mod mock;
pub mod model;
pub mod player_keys;
pub mod settings;

mod painter;
mod screens;
mod theme;

#[cfg(feature = "gamepad")]
pub mod gamepad;

use std::time::{Duration, Instant};

use egui::{Pos2, Rect};
use winit::event::{ElementState, WindowEvent};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::Window;

pub use input::{InputDevice, NavKey};
/// The wgpu painter for egui output, also usable without `UiLayer` (e.g. the editor app).
pub use painter::Painter;
pub use model::*;
pub use screens::widgets::{ACCENT, TEXT};
pub use settings::{GameAction, GpButton, Settings};

use screens::{Io, Menus};

/// Delay until a held direction (pad/stick) repeats, and the repeat interval.
const REPEAT_DELAY: f64 = 0.38;
const REPEAT_RATE: f64 = 0.07;
const STICK_THRESHOLD: f32 = 0.55;

/// The whole UI layer: one object, owned by the client.
///
/// Per frame: feed events through `on_window_event` / `gamepad_*`, call `frame(&state)`
/// (computes the layout, returns `UiAction`s), then `render(...)` after the 3D scene in the same encoder.
pub struct UiLayer {
    ctx: egui::Context,
    painter: Painter,
    jobs: Vec<egui::ClippedPrimitive>,
    menus: Menus,
    events: Vec<egui::Event>,
    keys: Vec<NavKey>,
    captured_key: Option<String>,
    captured_pad: Option<GpButton>,
    /// `Controls::menu_buttons`.
    menu_buttons: Vec<GpButton>,
    size_px: [u32; 2],
    size_known: bool,
    ppp: f32,
    mods: winit::keyboard::ModifiersState,
    pointer_moved: bool,
    device: InputDevice,
    start: Instant,
    held_dpad: Option<NavKey>,
    held_stick: Option<NavKey>,
    repeat_at: f64,
    last_frame: Duration,
    last_render: Duration,
    _msaa_samples: u32,
}

impl UiLayer {
    /// `surface_format` is the format of the view later passed to `render` (sRGB or not, both are handled
    /// correctly). `msaa_samples` is the MSAA level of the 3D pass: the UI draws in its own pass onto the
    /// already resolved, single-sampled view and needs no MSAA itself.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, surface_format: wgpu::TextureFormat, msaa_samples: u32) -> UiLayer {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        UiLayer {
            painter: Painter::new(device, queue, surface_format),
            ctx,
            jobs: Vec::new(),
            menus: Menus::default(),
            events: Vec::new(),
            keys: Vec::new(),
            captured_key: None,
            captured_pad: None,
            menu_buttons: vec![GpButton::Start],
            size_px: [1280, 720],
            size_known: false,
            ppp: 0.0,
            mods: winit::keyboard::ModifiersState::empty(),
            pointer_moved: false,
            device: InputDevice::Keyboard,
            start: Instant::now(),
            held_dpad: None,
            held_stick: None,
            repeat_at: 0.0,
            last_frame: Duration::ZERO,
            last_render: Duration::ZERO,
            _msaa_samples: msaa_samples,
        }
    }

    /// Size of the target view in pixels (call after every surface reconfiguration).
    pub fn resize(&mut self, width: u32, height: u32) {
        self.size_known = true;
        self.size_px = [width.max(1), height.max(1)];
    }

    /// Currently shown screen.
    pub fn screen(&self) -> Screen {
        self.menus.shown
    }

    /// `true` if the UI needs a visible mouse cursor (everything except racing).
    pub fn wants_cursor(&self) -> bool {
        self.menus.shown != Screen::Race
    }

    /// Forces a screen without going through `UiState.screen` (demo/screenshots, emergencies).
    pub fn goto_screen(&mut self, screen: Screen) {
        self.menus.force(screen);
    }

    /// For demo and screenshots: preselect the track list (search, environment, selected track as index into `state.tracks`).
    pub fn demo_tracks(&mut self, query: &str, env: Option<Environment>, select: Option<u32>, replays_mode: bool) {
        let tv = &mut self.menus.tracks;
        tv.set_query(query);
        tv.set_env(env);
        if let Some(s) = select {
            tv.select_track(s);
        }
        tv.purpose = if replays_mode { screens::Purpose::Replays } else { screens::Purpose::Play };
    }

    /// For the demo: track whose replays the replay list shows.
    pub fn demo_replays_for(&mut self, track: std::path::PathBuf) {
        self.menus.replays_for = Some(track);
    }

    /// For screenshots: pretend a key binding is in progress.
    pub fn demo_capture(&mut self, action: GameAction, slot: usize) {
        self.menus.settings.capture = Some((action, slot));
    }

    /// For screenshots: select the settings page (0 graphics, 1 controls, 2 camera, 3 sound).
    pub fn demo_settings_tab(&mut self, tab: usize) {
        self.menus.settings.set_tab(tab);
    }

    /// CPU time of the last `frame()` and `render()` (HUD cost measurement).
    pub fn cpu_times(&self) -> (Duration, Duration) {
        (self.last_frame, self.last_render)
    }

    // ------------------------------------------------------------------ Input

    /// Returns `true` if the UI consumed the event (then do not pass it on to game/camera).
    /// In menus the UI swallows all key and mouse events. While racing only Esc, F3 and, at the finish, Enter.
    pub fn on_window_event(&mut self, window: &Window, event: &WindowEvent) -> bool {
        let menu = self.menus.shown != Screen::Race;
        if !self.size_known {
            let s = window.inner_size();
            self.resize(s.width, s.height);
        }
        match event {
            WindowEvent::Resized(sz) => {
                self.resize(sz.width, sz.height);
                false
            }
            WindowEvent::ModifiersChanged(m) => {
                self.mods = m.state();
                false
            }
            WindowEvent::Focused(f) => {
                self.events.push(egui::Event::WindowFocused(*f));
                false
            }
            WindowEvent::CursorMoved { position, .. } => {
                let ppp = self.ppp_now();
                let p = Pos2::new(position.x as f32 / ppp, position.y as f32 / ppp);
                self.events.push(egui::Event::PointerMoved(p));
                self.pointer_moved = true;
                self.device = InputDevice::Keyboard;
                menu
            }
            WindowEvent::CursorLeft { .. } => {
                self.events.push(egui::Event::PointerGone);
                menu
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if let Some(b) = input::pointer_button(*button) {
                    // Position comes from the last PointerMoved; egui remembers it.
                    if let Some(pos) = self.last_pointer() {
                        self.events.push(input::pointer_event(pos, b, *state, input::egui_modifiers(self.mods)));
                    }
                }
                menu
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let ppp = self.ppp_now();
                self.events.push(input::wheel_event(*delta, ppp, input::egui_modifiers(self.mods)));
                menu
            }
            WindowEvent::KeyboardInput { event, .. } => self.on_key(event),
            _ => false,
        }
    }

    fn ppp_now(&self) -> f32 {
        if self.ppp > 0.0 { self.ppp } else { 1.0 }
    }

    fn last_pointer(&self) -> Option<Pos2> {
        self.ctx.input(|i| i.pointer.latest_pos()).or_else(|| {
            self.events.iter().rev().find_map(|e| match e {
                egui::Event::PointerMoved(p) => Some(*p),
                _ => None,
            })
        })
    }

    fn on_key(&mut self, ev: &winit::event::KeyEvent) -> bool {
        let pressed = ev.state == ElementState::Pressed;
        let PhysicalKey::Code(code) = ev.physical_key else { return false };
        self.device = InputDevice::Keyboard;
        let shift = self.mods.shift_key();
        let ctrl = self.mods.control_key();
        let mods = input::egui_modifiers(self.mods);
        let race = self.menus.shown == Screen::Race;

        // Racing: only Esc (pause), F3 (FPS) and, at the finish, Enter belong to the UI.
        if race {
            let mine = match code {
                KeyCode::Escape | KeyCode::F3 => true,
                KeyCode::Enter | KeyCode::NumpadEnter => self.menus.finished,
                _ => false,
            };
            if mine && pressed && !ev.repeat
                && let Some(k) = input::nav_for_key(code, shift) {
                    self.keys.push(k);
                }
            return mine;
        }

        // Binding in progress: every key except Esc is captured.
        if self.menus.capturing() {
            if pressed && !ev.repeat {
                if code == KeyCode::Escape {
                    self.keys.push(NavKey::Back);
                } else {
                    self.captured_key = Some(settings::key_name(code));
                }
            }
            return true;
        }

        let text_focus = self.menus.wants_text();
        if let Some(k) = egui_key_event(code, pressed, ev.repeat, mods) {
            self.events.push(k);
        }
        if pressed {
            if text_focus {
                // Text field: egui gets text and editing keys; Esc/Enter/Up/Down hand the focus back.
                if let Some(t) = ev.text.as_deref().and_then(|t| input::printable(t, ctrl)) {
                    self.events.push(egui::Event::Text(t.to_string()));
                }
                if matches!(code, KeyCode::Escape | KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::ArrowUp | KeyCode::ArrowDown)
                    && let Some(k) = input::nav_for_key(code, shift) {
                        self.keys.push(k);
                    }
            } else if let Some(k) = input::nav_for_key(code, shift) {
                self.keys.push(k);
            } else if let Some(t) = ev.text.as_deref().and_then(|t| input::printable(t, ctrl)) {
                for c in t.chars() {
                    self.keys.push(NavKey::Char(c));
                }
            }
        }
        true
    }

    /// Gamepad button (edge). Returns `true` if the UI consumed it.
    pub fn gamepad_button(&mut self, b: GpButton, pressed: bool) -> bool {
        self.device = InputDevice::Gamepad;
        let race = self.menus.shown == Screen::Race;
        let dir = match b {
            GpButton::DPadUp => Some(NavKey::Up),
            GpButton::DPadDown => Some(NavKey::Down),
            GpButton::DPadLeft => Some(NavKey::Left),
            GpButton::DPadRight => Some(NavKey::Right),
            _ => None,
        };
        if race {
            if pressed {
                match b {
                    b if self.menu_buttons.contains(&b) => self.keys.push(NavKey::Pause),
                    GpButton::South if self.menus.finished => self.keys.push(NavKey::Confirm),
                    _ => return false,
                }
                return true;
            }
            return self.menu_buttons.contains(&b);
        }
        if self.menus.capturing() {
            if pressed {
                self.captured_pad = Some(b);
            }
            return true;
        }
        if let Some(d) = dir {
            if pressed {
                self.keys.push(d);
                self.held_dpad = Some(d);
                self.repeat_at = self.start.elapsed().as_secs_f64() + REPEAT_DELAY;
            } else if self.held_dpad == Some(d) {
                self.held_dpad = None;
            }
            return true;
        }
        if pressed {
            let k = match b {
                GpButton::South => NavKey::Confirm,
                GpButton::East => NavKey::Back,
                GpButton::West => NavKey::Secondary,
                GpButton::North => NavKey::Tertiary,
                GpButton::LeftTrigger => NavKey::PrevTab,
                GpButton::RightTrigger => NavKey::NextTab,
                GpButton::LeftTrigger2 => NavKey::PageUp,
                GpButton::RightTrigger2 => NavKey::PageDown,
                GpButton::Start => NavKey::Pause,
                _ => return true,
            };
            self.keys.push(k);
        }
        true
    }

    /// Left stick (x right positive, y up positive as in gilrs) as a digital menu direction with repeat.
    pub fn gamepad_axes(&mut self, x: f32, y: f32) {
        if self.menus.shown == Screen::Race || self.menus.capturing() {
            self.held_stick = None;
            return;
        }
        let dir = if x.abs() >= y.abs() && x.abs() > STICK_THRESHOLD {
            Some(if x > 0.0 { NavKey::Right } else { NavKey::Left })
        } else if y.abs() > STICK_THRESHOLD {
            Some(if y > 0.0 { NavKey::Up } else { NavKey::Down })
        } else {
            None
        };
        if dir != self.held_stick {
            self.held_stick = dir;
            if let Some(d) = dir {
                self.device = InputDevice::Gamepad;
                self.keys.push(d);
                self.repeat_at = self.start.elapsed().as_secs_f64() + REPEAT_DELAY;
            }
        }
    }

    // ------------------------------------------------------------------ Frame

    /// Computes the UI for this frame (layout, tessellation, texture upload) and returns the requests to the client.
    pub fn frame(&mut self, state: &UiState) -> Vec<UiAction> {
        self.menu_buttons = state.settings.controls.menu_buttons();
        let t0 = Instant::now();
        let time = self.start.elapsed().as_secs_f64();

        let ppp = ((self.size_px[1] as f32 / 1080.0).clamp(0.6, 3.0) * state.settings.interface.ui_scale).max(0.3);
        if (ppp - self.ppp).abs() > 1e-4 {
            self.ppp = ppp;
            self.ctx.set_pixels_per_point(ppp);
        }

        // Repeat a held direction.
        if let Some(d) = self.held_dpad.or(self.held_stick)
            && time >= self.repeat_at {
                self.keys.push(d);
                self.repeat_at = time + REPEAT_RATE;
            }

        let mut raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(self.size_px[0] as f32 / ppp, self.size_px[1] as f32 / ppp))),
            time: Some(time),
            max_texture_side: Some(8192),
            ..Default::default()
        };
        raw.events = std::mem::take(&mut self.events);
        let mut io = Io {
            keys: std::mem::take(&mut self.keys),
            captured_key: self.captured_key.take(),
            captured_pad: self.captured_pad.take(),
            time,
            device: self.device,
            pointer_moved: std::mem::take(&mut self.pointer_moved),
        };
        let mut actions = Vec::new();
        let menus = &mut self.menus;
        let mut full = self.ctx.run_ui(raw, |ui| menus.run(ui, state, &mut io, &mut actions));
        self.painter.apply_textures(&full.textures_delta);
        // A debug build of egui insists on it.
        full.textures_delta.clear();
        self.jobs = self.ctx.tessellate(full.shapes, full.pixels_per_point);
        self.last_frame = t0.elapsed();
        actions
    }

    /// Draws the UI in its own render pass (`LoadOp::Load`) onto `view`. Call after the 3D scene,
    /// before `queue.submit`. `view` must be the resolved (1x) view of the surface and have the size given to
    /// `resize`.
    pub fn render(&mut self, encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
        let t0 = Instant::now();
        self.painter.prepare(&self.jobs, self.size_px, self.ppp_now());
        if self.painter.draw_count() > 0 {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("tmf-ui"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            self.painter.render(&mut pass);
        }
        self.last_render = t0.elapsed();
    }
}

fn egui_key_event(code: KeyCode, pressed: bool, repeat: bool, modifiers: egui::Modifiers) -> Option<egui::Event> {
    let key = input::egui_key(code)?;
    Some(egui::Event::Key { key, physical_key: Some(key), pressed, repeat, modifiers })
}
