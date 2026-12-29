//! Standalone launcher and configuration dialog for OpenTMF.

#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod bindings;
mod branding;
mod cups;
mod edition;
mod example;
mod fonts;
mod gfx;
mod hero;
mod i18n;
mod intro;
mod library;
mod logo;
mod medals;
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
mod turning;
mod update;
mod widgets;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use app::{LauncherState, Page};
use edition::Half;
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
                    if pressed && !event.repeat && self.state.captures_keys() {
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
                        self.state.open_search();
                        return;
                    }

                    if pressed && self.mods.alt_key() {
                        const DIGITS: [KeyCode; 5] = [KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3, KeyCode::Digit4, KeyCode::Digit5];
                        let nth = DIGITS.iter().position(|d| *d == code);
                        if let Some(m) = nth.and_then(|n| app::Menu::of(self.state.edition).get(n)) {
                            self.state.open_menu(*m);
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
                // A page on its way follows the screen, which then sets the pace.
                let least = if state.turning.moves() { Duration::ZERO } else { ANIMATION_FRAME };
                self.next_frame = Instant::now() + repaint.clamp(least, IDLE_FRAME);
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

/// Draws until the layout is stable and the pictures are there.
fn settle(drv: &mut gfx::Driver, state: &mut LauncherState) {
    let start = std::time::Instant::now();
    for n in 0.. {
        drv.frame(|ui| state.ui(ui));
        let loading = state.servers.thumbs.is_loading() || state.medals.is_loading();
        if n >= 6 && (!loading || start.elapsed().as_secs() >= 20) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// Draws without a window into files beside `base`.
struct Shots<'a> {
    gpu: gfx::Gpu,
    tex: wgpu::Texture,
    view: wgpu::TextureView,
    drv: gfx::Driver,
    base: &'a Path,
    size: [u32; 2],
}

impl Shots<'_> {
    fn save(&mut self, name: &str) -> Result<(), String> {
        let mut enc = self.gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("shot") });
        self.drv.render(&mut enc, &self.view);
        self.gpu.queue.submit(Some(enc.finish()));
        let path = shot_name(self.base, name);
        gfx::save_png(&self.gpu, &self.tex, self.size[0], self.size[1], &path)?;
        println!("{}", path.display());
        Ok(())
    }

    fn of(&mut self, state: &mut LauncherState, name: &str) -> Result<(), String> {
        settle(&mut self.drv, state);
        self.save(&format!("{}-{name}", crate::edition::word(state.edition)))
    }
}

/// Tracks of the installed game, for the pictures of the pages.
fn installed_tracks() -> Vec<(String, thumbs::Source)> {
    let dirs: Vec<PathBuf> = tmf_paths::campaigns_dir().into_iter().collect();
    let scan = tmf_library::campaigns_whole_in(&dirs, None);
    let named = scan.campaigns.iter().flat_map(|c| c.tracks()).filter(|t| t.environment.can_be_raced() && !t.name_clean.starts_with("Base")).filter_map(|t| {
        let p = t.thumbnail?;
        Some((t.name_clean.clone(), thumbs::Source::Track { path: PathBuf::from(&t.path), offset: p.offset, len: p.len }))
    });
    named.take(40).collect()
}

fn run_screenshots(base: &Path, size: [u32; 2]) -> Result<(), String> {
    let gpu = gfx::offscreen_gpu()?;
    let (tex, view) = gfx::offscreen_target(&gpu, size[0], size[1]);
    let mut drv = gfx::Driver::new(&gpu.device, &gpu.queue, gfx::OFFSCREEN_FORMAT);
    drv.size_px = size;
    let mut out = Shots { gpu, tex, view, drv, base, size };
    for t in [0.2f32, 0.5, 1.0, 1.35] {
        let mut state = LauncherState::new(true);
        state.intro = Some(intro::Intro::at(t));
        out.of(&mut state, &format!("intro-{:03}", (t * 100.0) as u32))?;
    }
    let tracks = installed_tracks();
    for e in crate::edition::BOTH {
        let mut state = LauncherState::new(true);
        state.library.dress(&tracks);
        if let Some(r) = &mut state.recent {
            r.dress(&tracks);
        }
        state.gpu_name = out.gpu.adapter_name.clone();
        state.client_exists = true;
        state.shim.found_dir = Some(PathBuf::from("."));
        state.set_edition(e);
        if e.has_mods() {
            pages::servers::sample(&mut state.servers);
        }
        play_shots(&mut out, &mut state)?;
        turning_shots(&mut out, &mut state)?;
        page_shots(&mut out, &mut state)?;
        if e.has_mods() {
            servers_shots(&mut out, &mut state)?;
            mods_shots(&mut out, &mut state)?;
        }
    }
    Ok(())
}

/// The start page in all its states, with invented mods and servers.
fn play_shots(out: &mut Shots, state: &mut LauncherState) -> Result<(), String> {
    let packs = state.packs.get_or_insert_with(|| PathBuf::from("Packs")).clone();
    let driven = state.recent.replace(Default::default());
    out.of(state, "play-first")?;
    state.packs = None;
    out.of(state, "play-no-game")?;
    (state.packs, state.recent) = (Some(packs), driven);
    if state.edition.has_mods() {
        out.of(state, "play-no-mods")?;
        pages::mods::sample(&mut state.mods);
        let installed = std::mem::take(&mut state.mods.packages);
        out.of(state, "play-hub")?;
        state.mods.packages = installed;
        state.servers.last_joined = "192.0.2.10:2350".into();
        state.servers.favourites = vec![tmf_mp::favourites::Favourite { name: "Sample server".into(), address: "192.0.2.11:2350".into() }];
    }
    out.of(state, "play")?;
    state.recent_tab = app::RecentTab::Replays;
    out.of(state, "play-replays")?;
    state.recent_tab = app::RecentTab::Driven;
    state.play.news_open = true;
    out.of(state, "play-news")?;
    state.play.news_open = false;
    Ok(())
}

/// On the way from one page to the next.
fn turning_shots(out: &mut Shots, state: &mut LauncherState) -> Result<(), String> {
    for (name, from, to, t) in [("early", Page::Play, Page::Tracks, 0.12), ("late", Page::Play, Page::Tracks, 0.4), ("up", Page::Servers, Page::Tracks, 0.2), ("fade", Page::Graphics, Page::Racing, 0.2)] {
        state.go(from);
        settle(&mut out.drv, state);
        state.go(to);
        state.turning.shot_t = Some(t);
        out.of(state, &format!("turning-{name}"))?;
        state.turning.shot_t = Some(1.0);
        settle(&mut out.drv, state);
        state.turning.shot_t = None;
    }
    state.go(Page::Play);
    Ok(())
}

fn page_shots(out: &mut Shots, state: &mut LauncherState) -> Result<(), String> {
    state.go(Page::Tracks);
    out.of(state, "tracks")?;
    state.go(Page::Servers);
    out.of(state, "servers")?;
    for (name, page) in [("graphics", Page::Graphics), ("audio", Page::Audio), ("controls", Page::Controls), ("racing", Page::Racing), ("agent", Page::Agent), ("paths", Page::Paths), ("info", Page::Info)] {
        state.go(page);
        out.of(state, name)?;
    }
    state.go(Page::Agent);
    state.shot_scroll = Some(100_000.0);
    out.of(state, "agent-more")?;
    state.shot_scroll = None;
    state.agent.here = false;
    out.of(state, "agent-missing")?;
    state.agent.here = true;
    state.go(Page::Graphics);
    state.search = "camera".into();
    out.of(state, "search")?;
    state.search = "mcp".into();
    out.of(state, "search-mcp")?;

    // The keys of a half of the keyboard with a question, and of a controller; then the list of all keys.
    state.go(Page::Controls);
    let pads = std::mem::replace(&mut state.pads, system::GamepadProbe::new(true));
    (state.inputs_tab, state.shot_scroll) = (app::InputsTab::Players, Some(0.0));
    pages::controls::sample(state);
    out.of(state, "controls-players")?;
    state.seat = tmf_ui::player_keys::Seat::Pad(state.pads.pads[0].1.clone());
    state.clash = None;
    out.of(state, "controls-players-pad")?;
    state.inputs_tab = app::InputsTab::AllKeys;
    for (name, y, search) in [("controls-keys", 0.0, ""), ("controls-keys-editor", 1900.0, ""), ("controls-keys-search", 0.0, "undo")] {
        state.shot_scroll = Some(y);
        state.key_search = search.into();
        out.of(state, name)?;
    }
    (state.inputs_tab, state.shot_scroll, state.pads) = (app::InputsTab::Settings, None, pads);
    state.key_search.clear();
    Ok(())
}

/// The Servers page further down, and with a server that runs.
fn servers_shots(out: &mut Shots, state: &mut LauncherState) -> Result<(), String> {
    use servers::Step;
    state.go(Page::Servers);
    for (name, step, y) in [("servers-tracks", Step::Tracks, Some(0.0)), ("servers-all-tracks", Step::Tracks, Some(500.0)), ("servers-people", Step::People, Some(0.0)), ("servers-panels", Step::People, Some(1000.0)), ("servers-modes", Step::People, Some(1500.0)), ("servers-remote", Step::Game, None)] {
        state.servers.step = step;
        let folds = matches!(name, "servers-panels" | "servers-modes");
        out.drv.frame(|ui| ui.data_mut(|d| _ = d.insert_temp(egui::Id::unique(pages::servers::SHOW_FOLDS), folds)));
        if y.is_none() {
            pages::servers::sample_remote(&mut state.servers);
        }
        state.shot_scroll = y;
        out.of(state, name)?;
    }
    state.shot_scroll = None;
    for _ in 0..4 {
        out.drv.frame(|ui| {
            ui.painter().rect_filled(ui.max_rect(), egui::CornerRadius::ZERO, theme::INK);
            pages::servers::sample_reach(ui, &mut state.servers);
        });
    }
    out.save("mods-servers-reach")
}

/// The Mods page in all its states, with invented mods.
fn mods_shots(out: &mut Shots, state: &mut LauncherState) -> Result<(), String> {
    use pages::mods::ModKey;
    state.go(Page::Mods);
    out.of(state, "mods-tiles")?;
    state.mods.profile.set_safe_mode(true);
    out.of(state, "mods-all-off")?;
    state.mods_view.open(ModKey::Mod("input-view".into()));
    out.of(state, "mods-all-off-details")?;
    state.mods_view.back();
    state.mods.profile.set_safe_mode(false);
    state.mods_view.open(ModKey::Addon("coop"));
    for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
        state.mods_view.shot_t = Some(t);
        out.of(state, &format!("mods-change-{:03}", (t * 100.0) as u32))?;
    }
    state.mods_view.shot_t = None;
    for a in tmf_ui::addons::modes() {
        state.mods_view.jump(ModKey::Addon(a.id));
        out.of(state, &format!("mods-addon-{}", a.id))?;
    }
    for id in ["input-view", "splits", "random", "old", "map"] {
        state.mods_view.jump(ModKey::Mod(id.into()));
        out.of(state, &format!("mods-{id}"))?;
    }
    state.mods.confirm = Some(mods::Confirm::Enable("random".into()));
    out.of(state, "mods-confirm")?;
    state.mods.confirm = Some(mods::Confirm::Remove("random".into()));
    out.of(state, "mods-remove")?;
    state.mods.confirm = None;
    // The question of an update with new rights: its details, the tiles, and the banner on the other pages.
    let rights = ["game-control", "network", "host:tracks.example"].map(String::from).to_vec();
    let new = mods::install::NewRights { id: "splits".into(), name: "Splits".into(), version: "1.2.0".into(), rights };
    state.mods.asks.push(mods::Ask { new, again: mods::Again::Zip(PathBuf::new()) });
    state.mods_view.open(ModKey::Mod("splits".into()));
    out.of(state, "mods-rights")?;
    state.mods_view.back();
    out.of(state, "mods-rights-tiles")?;
    state.go(Page::Play);
    out.of(state, "play-rights")?;
    state.go(Page::Mods);
    state.mods.asks.clear();
    state.mods_view.manage = true;
    out.of(state, "mods-manage")?;
    state.shot_scroll = Some(100_000.0);
    out.of(state, "mods-manage-more")?;
    state.shot_scroll = None;
    state.mods_view.manage = false;
    state.mods.offers.clear();
    out.of(state, "mods-current")?;
    state.mods.packages.clear();
    out.of(state, "mods-empty")
}

/// `install.json` for the TM Horizon launcher (docs/PLUGIN-API.md 12): at every start from a real install, written
/// only when a value differs. Build folders have no `OpenTMF.exe` and are skipped.
fn write_install_json() {
    let (Some(dir), Some(data_dir), Some(file)) =
        (tmf_shell::install::install_dir_of_current_exe(), tmf_paths::shared_dir(), tmf_paths::install_file())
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
                    "tmf-launcher [--screenshot <file.png>] [--size WxH] [--frames N]\n  --screenshot  renders every page of both halves offscreen to <file>-<half>-<page>.png\n  --size WxH    window/image size (default: 1240x780)\n  --frames N    opens the window without focus on the right-hand monitor and exits after N frames"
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
        edition::begin();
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
