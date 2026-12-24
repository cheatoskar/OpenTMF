//! Standalone launcher and configuration dialog for OpenTMF.

#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod bindings;
mod branding;
mod cups;
mod example;
mod fonts;
mod gfx;
mod i18n;
mod intro;
mod mods;
mod news;
mod pages;
mod presets;
mod recent;
mod router;
mod servers;
mod strings;
mod system;
mod theme;
mod thumbs;
mod tracks;
mod update;
mod widgets;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use app::{CaptureTarget, LauncherState, Page};
use system::MonitorInfo;
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::window::{Window, WindowId};

struct Gfx {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    drv: gfx::Driver,
}

struct App {
    gfx: Option<Gfx>,
    state: LauncherState,
    mods: ModifiersState,
    pointer: Option<egui::Pos2>,
    frames_left: Option<u64>,
    next_frame: Instant,
}

/// Longest time between two frames; results of background work show up at this rate.
const IDLE_FRAME: Duration = Duration::from_millis(250);
const ANIMATION_FRAME: Duration = Duration::from_millis(16);

fn collect_monitors(el: &ActiveEventLoop) -> Vec<MonitorInfo> {
    let mut out = Vec::new();
    for (idx, m) in el.available_monitors().enumerate() {
        let raw_name = m.name().unwrap_or_else(|| format!("Monitor {}", idx + 1));
        let mut resolutions: Vec<[u32; 2]> = m
            .video_modes()
            .map(|v| [v.size().width, v.size().height])
            .filter(|r| r[0] >= 800 && r[1] >= 600)
            .collect();
        resolutions.sort_unstable();
        resolutions.dedup();
        out.push(MonitorInfo { name: raw_name, resolutions });
    }
    out
}

fn window_icon() -> Option<winit::window::Icon> {
    let png = &include_bytes!("../../../assets/brand/opentmf-icon-256.png")[..];
    let mut dec = png::Decoder::new(std::io::Cursor::new(png));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut reader = dec.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    winit::window::Icon::from_rgba(buf, info.width, info.height).ok()
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        self.state.monitors = collect_monitors(el);
        let automated = self.frames_left.is_some();
        let attrs = Window::default_attributes()
            .with_title(branding::APP_NAME)
            .with_window_icon(window_icon())
            .with_inner_size(PhysicalSize::new(1240, 780))
            .with_min_inner_size(PhysicalSize::new(920, 620));
        let window = Arc::new(el.create_window(tmf_devwin::place(el, attrs, automated)).expect("window"));
        let size = window.inner_size();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN | wgpu::Backends::DX12 | wgpu::Backends::METAL,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let surface = instance.create_surface(window.clone()).expect("Surface");
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            force_fallback_adapter: false,
            compatible_surface: Some(&surface),
            apply_limit_buckets: false,
        }))
        .expect("Adapter");
        self.state.gpu_name = gfx::format_adapter(&adapter.get_info());
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("tmf-launcher"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            ..Default::default()
        }))
        .expect("device");
        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| *f != f.remove_srgb_suffix())
            .or_else(|| caps.formats.first().copied())
            .expect("Format");
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .expect("configuration");
        config.format = format;
        config.present_mode = wgpu::PresentMode::Fifo;
        surface.configure(&device, &config);
        let mut drv = gfx::Driver::new(&device, &queue, format);
        drv.size_px = [config.width, config.height];
        drv.ppp = window.scale_factor() as f32;
        self.gfx = Some(Gfx { window, surface, device, queue, config, drv });
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if !matches!(event, WindowEvent::RedrawRequested) {
            self.next_frame = Instant::now();
        }
        let Some(g) = self.gfx.as_mut() else { return };
        let ppp = g.drv.ppp;
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(sz) if sz.width > 0 && sz.height > 0 => {
                g.config.width = sz.width;
                g.config.height = sz.height;
                g.surface.configure(&g.device, &g.config);
                g.drv.size_px = [sz.width, sz.height];
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => g.drv.ppp = scale_factor as f32,
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::Focused(f) => g.drv.events.push(egui::Event::WindowFocused(f)),
            WindowEvent::CursorMoved { position, .. } => {
                let p = egui::pos2(position.x as f32 / ppp, position.y as f32 / ppp);
                self.pointer = Some(p);
                g.drv.events.push(egui::Event::PointerMoved(p));
            }
            WindowEvent::CursorLeft { .. } => {
                self.pointer = None;
                g.drv.events.push(egui::Event::PointerGone);
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button: winit::event::MouseButton::Back, .. } => {
                self.state.mouse_back();
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if let (Some(b), Some(pos)) = (tmf_ui::input::pointer_button(button), self.pointer) {
                    g.drv.events.push(tmf_ui::input::pointer_event(
                        pos,
                        b,
                        state,
                        tmf_ui::input::egui_modifiers(self.mods),
                    ));
                }
            }
            WindowEvent::MouseWheel { delta, .. } => g.drv.events.push(tmf_ui::input::wheel_event(
                delta,
                ppp,
                tmf_ui::input::egui_modifiers(self.mods),
            )),
            WindowEvent::KeyboardInput { event, .. } => {
                let pressed = event.state == ElementState::Pressed;
                if let PhysicalKey::Code(code) = event.physical_key {
                    // Keybind capture swallows the pressed key (Esc cancels).
                    if pressed && !event.repeat && let Some(CaptureTarget::Key(_, _)) = self.state.capture {
                        if code == KeyCode::Escape {
                            self.state.capture = None;
                        } else {
                            self.state.handle_key_capture(tmf_ui::settings::key_name(code));
                        }
                        return;
                    }

                    if pressed && code == KeyCode::Escape {
                        self.state.escape();
                        return;
                    }

                    if pressed && self.mods.control_key() && code == KeyCode::KeyF {
                        self.state.focus_search = true;
                        return;
                    }

                    if pressed && self.mods.alt_key() {
                        let jumped = match code {
                            KeyCode::Digit1 => Some(Page::Play),
                            KeyCode::Digit2 => Some(Page::Graphics),
                            KeyCode::Digit3 => Some(Page::Audio),
                            KeyCode::Digit4 => Some(Page::Controls),
                            KeyCode::Digit5 => Some(Page::Paths),
                            KeyCode::Digit6 => Some(Page::Mods),
                            KeyCode::Digit7 => Some(Page::Servers),
                            KeyCode::Digit8 => Some(Page::Info),
                            _ => None,
                        };
                        if let Some(p) = jumped {
                            self.state.page = p;
                            self.state.search.clear();
                            self.state.capture = None;
                            return;
                        }
                    }

                    let m = tmf_ui::input::egui_modifiers(self.mods);
                    if let Some(key) = tmf_ui::input::egui_key(code) {
                        g.drv.events.push(egui::Event::Key {
                            key,
                            physical_key: Some(key),
                            pressed,
                            repeat: event.repeat,
                            modifiers: m,
                        });
                    }
                    if pressed
                        && let Some(t) = event
                            .text
                            .as_deref()
                            .and_then(|t| tmf_ui::input::printable(t, self.mods.control_key()))
                    {
                        g.drv.events.push(egui::Event::Text(t.to_string()));
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                let frame = match g.surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(f) | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
                    _ => {
                        g.surface.configure(&g.device, &g.config);
                        return;
                    }
                };
                let state = &mut self.state;
                let repaint = g.drv.frame(|ui| state.ui(ui));
                self.next_frame = Instant::now() + repaint.clamp(ANIMATION_FRAME, IDLE_FRAME);
                state.flush(&g.drv.ctx);
                let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
                let mut enc = g.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("launcher") });
                g.drv.render(&mut enc, &view);
                g.queue.submit(Some(enc.finish()));
                g.queue.present(frame);
                if let Some(left) = &mut self.frames_left {
                    *left = left.saturating_sub(1);
                    if *left == 0 {
                        el.exit();
                        return;
                    }
                }
                if state.quit {
                    el.exit();
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let now = Instant::now();
        if now >= self.next_frame {
            self.next_frame = now + IDLE_FRAME;
            if let Some(g) = &self.gfx {
                g.window.request_redraw();
            }
        }
        el.set_control_flow(ControlFlow::WaitUntil(self.next_frame));
    }

    fn exiting(&mut self, _el: &ActiveEventLoop) {
        self.state.flush_now();
        self.state.servers.close();
    }
}

fn parse_size(s: &str) -> Option<[u32; 2]> {
    let (w, h) = s.split_once('x').or_else(|| s.split_once('X'))?;
    let w: u32 = w.parse().ok()?;
    let h: u32 = h.parse().ok()?;
    (w >= 640 && h >= 480).then_some([w, h])
}

fn shot_name(base: &Path, name: &str) -> PathBuf {
    let stem = base.file_stem().and_then(|s| s.to_str()).unwrap_or("launcher2");
    base.with_file_name(format!("{stem}-{name}.png"))
}

/// Draws until the layout is stable and the pictures of tracks are there.
fn settle(drv: &mut gfx::Driver, state: &mut LauncherState) {
    let start = std::time::Instant::now();
    for n in 0.. {
        drv.frame(|ui| state.ui(ui));
        if n >= 6 && (!state.servers.thumbs.is_loading() || start.elapsed().as_secs() >= 20) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn run_screenshots(base: &Path, size: [u32; 2]) -> Result<(), String> {
    let [w, h] = size;
    let gpu = gfx::offscreen_gpu()?;
    let (tex, view) = gfx::offscreen_target(&gpu, w, h);
    let mut drv = gfx::Driver::new(&gpu.device, &gpu.queue, gfx::OFFSCREEN_FORMAT);
    drv.size_px = [w, h];
    let mut state = LauncherState::new(true);
    state.gpu_name = gpu.adapter_name.clone();
    pages::servers::sample(&mut state.servers);
    let shots: [(&str, Page); 8] = [
        ("play", Page::Play),
        ("graphics", Page::Graphics),
        ("audio", Page::Audio),
        ("controls", Page::Controls),
        ("paths", Page::Paths),
        ("mods", Page::Mods),
        ("servers", Page::Servers),
        ("info", Page::Info),
    ];
    for t in [0.2f32, 0.5, 1.0, 1.35] {
        state.intro = Some(intro::Intro::at(t));
        settle(&mut drv, &mut state);
        let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("shot") });
        drv.render(&mut enc, &view);
        gpu.queue.submit(Some(enc.finish()));
        let path = shot_name(base, &format!("intro-{:03}", (t * 100.0) as u32));
        gfx::save_png(&gpu, &tex, w, h, &path)?;
        println!("{}", path.display());
    }
    state.intro = None;
    for (name, page) in shots {
        state.page = page;
        settle(&mut drv, &mut state);
        let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("shot") });
        drv.render(&mut enc, &view);
        gpu.queue.submit(Some(enc.finish()));
        let path = shot_name(base, name);
        gfx::save_png(&gpu, &tex, w, h, &path)?;
        println!("{}", path.display());
        // The Play page with nothing missing: at the first start, with mods, and its lower end.
        if page == Page::Play {
            state.client_exists = true;
            state.shim.found_dir = Some(PathBuf::from("."));
            let mut driven = state.recent.replace(Default::default());
            for name in ["play-first", "play-mods", "play-end"] {
                if name == "play-mods" {
                    state.recent = driven.take();
                    pages::mods::sample(&mut state.mods);
                    state.servers.last_joined = "192.0.2.10:2350".into();
                    state.servers.favourites = vec![tmf_mp::favourites::Favourite { name: "Sample server".into(), address: "192.0.2.11:2350".into() }];
                }
                state.shot_scroll = (name == "play-end").then_some(330.0);
                settle(&mut drv, &mut state);
                let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("shot") });
                drv.render(&mut enc, &view);
                gpu.queue.submit(Some(enc.finish()));
                let path = shot_name(base, name);
                gfx::save_png(&gpu, &tex, w, h, &path)?;
                println!("{}", path.display());
            }
            state.shot_scroll = None;
            state.mods = mods::ModsState::new(true);
        }
        // The Inputs page once more, scrolled to the camera keys.
        if page == Page::Controls
            && let Some(y) = state.camera_keys_y
        {
            state.shot_scroll = Some(y);
            for _ in 0..4 {
                drv.frame(|ui| state.ui(ui));
            }
            state.shot_scroll = None;
            let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("shot") });
            drv.render(&mut enc, &view);
            gpu.queue.submit(Some(enc.finish()));
            let path = shot_name(base, "controls-camera");
            gfx::save_png(&gpu, &tex, w, h, &path)?;
            println!("{}", path.display());
        }
        // The Servers page further down, and with a server that runs.
        if page == Page::Servers {
            use servers::Step;
            for (name, step, y) in [("servers-tracks", Step::Tracks, Some(0.0)), ("servers-all-tracks", Step::Tracks, Some(500.0)), ("servers-people", Step::People, Some(0.0)), ("servers-remote", Step::Game, None)] {
                state.servers.step = step;
                if y.is_none() {
                    pages::servers::sample_remote(&mut state.servers);
                }
                state.shot_scroll = y;
                settle(&mut drv, &mut state);
                let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("shot") });
                drv.render(&mut enc, &view);
                gpu.queue.submit(Some(enc.finish()));
                let path = shot_name(base, name);
                gfx::save_png(&gpu, &tex, w, h, &path)?;
                println!("{}", path.display());
            }
            state.shot_scroll = None;
            for _ in 0..4 {
                drv.frame(|ui| {
                    widgets::background(ui.painter(), ui.max_rect());
                    pages::servers::sample_reach(ui, &mut state.servers);
                });
            }
            let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("shot") });
            drv.render(&mut enc, &view);
            gpu.queue.submit(Some(enc.finish()));
            let path = shot_name(base, "servers-reach");
            gfx::save_png(&gpu, &tex, w, h, &path)?;
            println!("{}", path.display());
        }
        if page == Page::Mods {
            mods_shots(&gpu, (&tex, &view), &mut drv, &mut state, base, size)?;
        }
    }
    Ok(())
}

/// The Mods page in all its states, with invented mods.
fn mods_shots(
    gpu: &gfx::Gpu,
    (tex, view): (&wgpu::Texture, &wgpu::TextureView),
    drv: &mut gfx::Driver,
    state: &mut LauncherState,
    base: &Path,
    [w, h]: [u32; 2],
) -> Result<(), String> {
    use pages::mods::ModKey;
    pages::mods::sample(&mut state.mods);
    let mut shot = |state: &mut LauncherState, name: &str| {
        for _ in 0..4 {
            drv.frame(|ui| state.ui(ui));
        }
        let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("shot") });
        drv.render(&mut enc, view);
        gpu.queue.submit(Some(enc.finish()));
        let path = shot_name(base, name);
        gfx::save_png(gpu, tex, w, h, &path)?;
        println!("{}", path.display());
        Ok::<_, String>(())
    };
    shot(state, "mods-tiles")?;
    state.mods.profile.set_safe_mode(true);
    shot(state, "mods-all-off")?;
    state.mods_view.open(ModKey::Mod("input-view".into()));
    shot(state, "mods-all-off-details")?;
    state.mods_view.back();
    state.mods.profile.set_safe_mode(false);
    state.mods_view.open(ModKey::Addon("coop"));
    for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
        state.mods_view.shot_t = Some(t);
        shot(state, &format!("mods-change-{:03}", (t * 100.0) as u32))?;
    }
    state.mods_view.shot_t = None;
    for a in &tmf_ui::addons::ALL {
        state.mods_view.jump(ModKey::Addon(a.id));
        shot(state, &format!("mods-addon-{}", a.id))?;
    }
    for id in ["input-view", "splits", "random", "old", "map"] {
        state.mods_view.jump(ModKey::Mod(id.into()));
        shot(state, &format!("mods-{id}"))?;
    }
    state.mods.confirm = Some(mods::Confirm::Enable("random".into()));
    shot(state, "mods-confirm")?;
    state.mods.confirm = Some(mods::Confirm::Remove("random".into()));
    shot(state, "mods-remove")?;
    state.mods.confirm = None;
    // The question of an update with new rights: its details, the tiles, and the banner on the other pages.
    let rights = ["game-control", "network", "host:tracks.example"].map(String::from).to_vec();
    let new = mods::install::NewRights { id: "splits".into(), name: "Splits".into(), version: "1.2.0".into(), rights };
    state.mods.asks.push(mods::Ask { new, again: mods::Again::Zip(PathBuf::new()) });
    state.mods_view.open(ModKey::Mod("splits".into()));
    shot(state, "mods-rights")?;
    state.mods_view.back();
    shot(state, "mods-rights-tiles")?;
    state.page = Page::Play;
    shot(state, "play-rights")?;
    state.page = Page::Mods;
    state.mods.asks.clear();
    state.mods_view.manage = true;
    shot(state, "mods-manage")?;
    state.shot_scroll = Some(100_000.0);
    shot(state, "mods-manage-more")?;
    state.shot_scroll = None;
    state.mods_view.manage = false;
    state.mods.offers.clear();
    shot(state, "mods-current")?;
    state.mods.packages.clear();
    shot(state, "mods-empty")
}

/// `install.json` for the TM Horizon launcher (docs/PLUGIN-API.md 12): at every start from a real install, written
/// only when a value differs. Build folders have no `OpenTMF.exe` and are skipped.
fn write_install_json() {
    let (Some(dir), Some(data_dir), Some(file)) =
        (tmf_shell::install::install_dir_of_current_exe(), tmf_paths::data_dir(), tmf_paths::install_file())
    else {
        return;
    };
    let info = tmf_shell::install::InstallInfo {
        version: env!("CARGO_PKG_VERSION").into(),
        dir,
        data_dir,
        packs: tmf_paths::find_packs(None),
        managed_by_horizon: false,
    };
    if let Err(e) = tmf_shell::install::refresh(&file, &info, false) {
        eprintln!("install.json not written: {e}");
    }
}

fn main() -> ExitCode {
    tmf_devwin::attach_parent_console();
    let mut args = std::env::args().skip(1);
    let mut shot: Option<PathBuf> = None;
    let mut frames: Option<u64> = None;
    let mut size: [u32; 2] = [1240, 780];
    while let Some(a) = args.next() {
        match a.as_str() {
            "--screenshot" => match args.next() {
                Some(p) => shot = Some(p.into()),
                None => {
                    eprintln!("--screenshot needs a file name");
                    return ExitCode::from(2);
                }
            },
            "--size" => match args.next().and_then(|v| parse_size(&v)) {
                Some(sz) => size = sz,
                None => {
                    eprintln!("--size needs width×height like 1240x780");
                    return ExitCode::from(2);
                }
            },
            "--frames" => match args.next().and_then(|v| v.parse::<u64>().ok()) {
                Some(n) if n > 0 => frames = Some(n),
                _ => {
                    eprintln!("--frames needs a positive number");
                    return ExitCode::from(2);
                }
            },
            "-h" | "--help" => {
                println!(
                    "tmf-launcher [--screenshot <file.png>] [--size WxH] [--frames N]\n  --screenshot  renders every page offscreen to <file>-<page>.png\n  --size WxH    window/image size (default: 1240x780)\n  --frames N    opens the window without focus on the right-hand monitor and exits after N frames"
                );
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("Unknown option: {other}");
                return ExitCode::from(2);
            }
        }
    }
    if let Some(base) = shot {
        return match run_screenshots(&base, size) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        };
    }
    if frames.is_none() {
        write_install_json();
    }
    let el = EventLoop::new().expect("Ereignisschleife");
    let mut app = App {
        gfx: None,
        state: LauncherState::new(frames.is_some()),
        mods: ModifiersState::empty(),
        pointer: None,
        frames_left: frames,
        next_frame: Instant::now(),
    };
    if let Err(e) = el.run_app(&mut app) {
        eprintln!("{e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
