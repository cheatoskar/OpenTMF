//! ui-demo: own window with all screens (mock data) and offscreen rendering for screenshots.
//!
//! ```text
//! ui-demo                                   window, everything clickable by mouse/keyboard/gamepad
//! ui-demo --screenshot out.png --screen hud  renders offscreen and saves a PNG (never the desktop)
//! ui-demo --bench 2000                      measures the CPU cost of frame()+render() for HUD and menus
//! ```
//! Screens: main, tracks, tracks-filter, replays, settings, settings-controls, settings-capture,
//! settings-camera, settings-audio, hud, countdown, go, finish, pause.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tmf_ui::mock;
use tmf_ui::*;
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Fullscreen, Window, WindowId};

const MENU_CLEAR: wgpu::Color = wgpu::Color { r: 0.012, g: 0.030, b: 0.062, a: 1.0 };
const SKY_CLEAR: wgpu::Color = wgpu::Color { r: 0.10, g: 0.30, b: 0.62, a: 1.0 };

struct Args {
    screenshot: Option<PathBuf>,
    screen: String,
    size: (u32, u32),
    bench: Option<u32>,
    tracks: usize,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args { screenshot: None, screen: "main".into(), size: (1600, 900), bench: None, tracks: 6000 };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut val = |name: &str| it.next().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "--screenshot" => a.screenshot = Some(PathBuf::from(val("--screenshot")?)),
            "--screen" => a.screen = val("--screen")?,
            "--size" => {
                let v = val("--size")?;
                let (w, h) = v.split_once('x').ok_or("--size expects WIDTHxHEIGHT")?;
                a.size = (w.parse().map_err(|_| "width")?, h.parse().map_err(|_| "height")?);
            }
            "--bench" => a.bench = Some(val("--bench")?.parse().map_err(|_| "--bench expects a number")?),
            "--tracks" => a.tracks = val("--tracks")?.parse().map_err(|_| "--tracks expects a number")?,
            "-h" | "--help" => return Err("See the header comment of ui-demo.rs".into()),
            other => return Err(format!("unbekanntes Argument: {other}")),
        }
    }
    Ok(a)
}

// ------------------------------------------------------------------------------------------ Mock race

/// Simulates countdown, driving, checkpoints and finish so the HUD is alive.
struct DemoRace {
    t: f64,
    paused: bool,
    split_seq: u32,
}

const RACE_LEN_S: f64 = 32.0;
const CP_COUNT: u16 = 7;

impl DemoRace {
    fn new() -> DemoRace {
        DemoRace { t: 0.0, paused: false, split_seq: 0 }
    }

    fn update(&mut self, dt: f64, hud: &mut RaceHud, best: Option<u32>) {
        if !self.paused && self.t < 3.0 + 0.9 + RACE_LEN_S {
            self.t += dt;
        }
        let t = self.t;
        hud.best_time_ms = best;
        hud.checkpoints_total = CP_COUNT;
        if t < 3.0 {
            hud.phase = RacePhase::Countdown(3 - t as u8);
            hud.time_ms = 0;
            hud.speed_kmh = 0.0;
            hud.checkpoint = 0;
            hud.split = None;
        } else {
            let rt = t - 3.0;
            if rt < 0.9 {
                hud.phase = RacePhase::Go;
            } else {
                hud.phase = RacePhase::Running;
            }
            let rt = rt.min(RACE_LEN_S);
            hud.time_ms = (rt * 1000.0) as i32;
            hud.speed_kmh = 215.0 + 60.0 * (rt * 0.9).sin() as f32 + 25.0 * (rt * 3.1).sin() as f32;
            let cp = ((rt / (RACE_LEN_S / f64::from(CP_COUNT))) as u16).min(CP_COUNT);
            if cp != hud.checkpoint {
                hud.checkpoint = cp;
                if cp > 0 {
                    self.split_seq += 1;
                    let diff = ((f64::from(cp) * 1.7).sin() * 420.0) as i32 - 60;
                    hud.split = Some(Split { index: cp, diff_ms: diff, seq: self.split_seq });
                }
            }
            if rt >= RACE_LEN_S {
                let time_ms = (RACE_LEN_S * 1000.0) as u32;
                hud.phase = RacePhase::Finished(FinishInfo {
                    next_medal: Some((Medal::Author, 47_000)),
                    ..FinishInfo::race(
                        time_ms,
                        Medal::Gold,
                        best.is_none_or(|b| time_ms < b),
                        best.map(|b| i64::from(time_ms) - i64::from(b)),
                    )
                });
            }
        }
    }
}

// ------------------------------------------------------------------------------------------ Zustand

fn base_state(tracks: usize) -> UiState {
    let mut st =
        UiState { tracks: mock::tracks(tracks), tracks_version: 1, fps: 487.0, frame_ms: 2.05, ..Default::default() };
    st.settings.graphics.vsync = true;
    st.current_track_name = st.tracks[0].name.clone();
    st
}

fn apply_screen(st: &mut UiState, ui: &mut UiLayer, name: &str) -> Result<wgpu::Color, String> {
    let t0 = st.tracks[0].clone();
    st.race = RaceHud {
        phase: RacePhase::Running,
        speed_kmh: 247.0,
        time_ms: 23_456,
        checkpoint: 3,
        checkpoints_total: 7,
        split: Some(Split { index: 3, diff_ms: -123, seq: 1 }),
        best_time_ms: Some(48_690),
        ..Default::default()
    };
    let mut clear = MENU_CLEAR;
    let (screen, tab) = match name {
        "main" => (Screen::MainMenu, None),
        "tracks" => {
            ui.demo_tracks("", None, Some(0), false);
            (Screen::TrackSelect, None)
        }
        "tracks-filter" => {
            ui.demo_tracks("run", Some(Environment::Desert), None, false);
            (Screen::TrackSelect, None)
        }
        "replays" => {
            st.replays = mock::replays(&t0);
            st.replays_track = Some(t0.path.clone());
            ui.demo_replays_for(t0.path.clone());
            (Screen::Replays, None)
        }
        "settings" => (Screen::Settings, Some(0)),
        "settings-controls" => (Screen::Settings, Some(1)),
        "settings-capture" => {
            ui.demo_capture(GameAction::Respawn, 0);
            (Screen::Settings, Some(1))
        }
        "settings-camera" => (Screen::Settings, Some(2)),
        "settings-audio" => (Screen::Settings, Some(3)),
        "hud" => {
            st.settings.interface.show_fps = true;
            clear = SKY_CLEAR;
            (Screen::Race, None)
        }
        "hud-laps" => {
            st.race.show_laps = true;
            (st.race.lap, st.race.laps_total, st.race.lap_time_ms) = (2, 3, 31_250);
            clear = SKY_CLEAR;
            (Screen::Race, None)
        }
        "hud-platform" => {
            st.race.mode = GameMode::Platform;
            (st.race.show_respawns, st.race.respawns) = (true, 4);
            clear = SKY_CLEAR;
            (Screen::Race, None)
        }
        "hud-stunts" => {
            st.race.mode = GameMode::Stunts;
            st.race.stunts_score = Some(142);
            st.race.stunts_time_left_ms = Some(-3_250);
            clear = SKY_CLEAR;
            (Screen::Race, None)
        }
        "finish-platform" => {
            st.race.phase = RacePhase::Finished(FinishInfo {
                mode: GameMode::Platform,
                respawns: 2,
                new_record: true,
                new_medal: true,
                delta: Some(-1),
                next_medal: Some((Medal::Gold, 0)),
                ..FinishInfo::race(61_340, Medal::Silver, true, None)
            });
            clear = SKY_CLEAR;
            (Screen::Race, None)
        }
        "finish-stunts" => {
            st.race.phase = RacePhase::Finished(FinishInfo {
                mode: GameMode::Stunts,
                stunts_score: Some(151),
                delta: Some(9),
                next_medal: Some((Medal::Gold, 200)),
                ..FinishInfo::race(58_000, Medal::Silver, true, None)
            });
            clear = SKY_CLEAR;
            (Screen::Race, None)
        }
        "finish-laps" => {
            st.race.phase = RacePhase::Finished(FinishInfo {
                best_lap_ms: Some(31_250),
                new_medal: true,
                next_medal: Some((Medal::Author, 92_000)),
                ..FinishInfo::race(94_870, Medal::Gold, false, Some(412))
            });
            clear = SKY_CLEAR;
            (Screen::Race, None)
        }
        "countdown" => {
            st.race.phase = RacePhase::Countdown(2);
            st.race.time_ms = 0;
            st.race.speed_kmh = 0.0;
            st.race.checkpoint = 0;
            st.race.split = None;
            clear = SKY_CLEAR;
            (Screen::Race, None)
        }
        "go" => {
            st.race.phase = RacePhase::Go;
            st.race.time_ms = 0;
            st.race.speed_kmh = 12.0;
            st.race.checkpoint = 0;
            st.race.split = None;
            clear = SKY_CLEAR;
            (Screen::Race, None)
        }
        "finish" => {
            st.race.phase = RacePhase::Finished(FinishInfo::race(48_120, Medal::Author, true, Some(-570)));
            st.race.time_ms = 48_120;
            st.race.checkpoint = 7;
            st.race.speed_kmh = 0.0;
            clear = SKY_CLEAR;
            (Screen::Race, None)
        }
        "pause" => {
            clear = SKY_CLEAR;
            (Screen::Pause, None)
        }
        other => return Err(format!("unknown screen: {other}")),
    };
    st.screen = screen;
    ui.goto_screen(screen);
    if let Some(t) = tab {
        ui.demo_settings_tab(t);
    }
    Ok(clear)
}

// ------------------------------------------------------------------------------------------ Offscreen

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    info: String,
}

fn offscreen_gpu() -> Result<Gpu, String> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN | wgpu::Backends::DX12,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        force_fallback_adapter: false,
        compatible_surface: None,
        apply_limit_buckets: false,
    }))
    .map_err(|e| format!("No graphics adapter: {e}"))?;
    let i = adapter.get_info();
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("ui-demo"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::default(),
        ..Default::default()
    }))
    .map_err(|e| format!("Device: {e}"))?;
    Ok(Gpu { device, queue, info: format!("{} ({:?})", i.name, i.backend) })
}

const OFFSCREEN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

fn offscreen_target(gpu: &Gpu, w: u32, h: u32) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("offscreen"),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: OFFSCREEN_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    (tex, view)
}

fn clear_pass(encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, color: wgpu::Color) {
    let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("clear"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(color), store: wgpu::StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
}

fn save_png(gpu: &Gpu, tex: &wgpu::Texture, w: u32, h: u32, path: &Path) -> Result<(), String> {
    let padded = (w * 4).div_ceil(256) * 256;
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: u64::from(padded) * u64::from(h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("readback") });
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: Some(h) },
        },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
    gpu.queue.submit(Some(enc.finish()));
    let slice = buf.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    gpu.device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| format!("poll: {e}"))?;
    rx.recv().map_err(|e| e.to_string())?.map_err(|e| format!("map: {e}"))?;
    let data = slice.get_mapped_range().map_err(|e| format!("map range: {e}"))?;
    let mut pixels = Vec::with_capacity((w * h * 4) as usize);
    for row in 0..h {
        let start = (row * padded) as usize;
        pixels.extend_from_slice(&data[start..start + (w * 4) as usize]);
    }
    drop(data);
    buf.unmap();
    if let Some(dir) = path.parent()
        && !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
    let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(&pixels).map_err(|e| e.to_string())
}

fn run_screenshot(args: &Args, path: &Path) -> Result<(), String> {
    let gpu = offscreen_gpu()?;
    let (w, h) = args.size;
    let (tex, view) = offscreen_target(&gpu, w, h);
    let mut ui = UiLayer::new(&gpu.device, &gpu.queue, OFFSCREEN_FORMAT, 1);
    ui.resize(w, h);
    let mut st = base_state(args.tracks);
    let clear = apply_screen(&mut st, &mut ui, &args.screen)?;
    // Run a few frames so layout and scroll position settle (egui needs one or two passes).
    for _ in 0..5 {
        let _ = ui.frame(&st);
        let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("frame") });
        clear_pass(&mut enc, &view, clear);
        ui.render(&mut enc, &view);
        gpu.queue.submit(Some(enc.finish()));
    }
    save_png(&gpu, &tex, w, h, path)?;
    println!("{} -> {} ({}x{}, {})", args.screen, path.display(), w, h, gpu.info);
    Ok(())
}

// ------------------------------------------------------------------------------------------ Messung

fn percentile(sorted: &[f64], p: f64) -> f64 {
    sorted[((sorted.len() - 1) as f64 * p) as usize]
}

fn run_bench(args: &Args, frames: u32) -> Result<(), String> {
    let gpu = offscreen_gpu()?;
    let (w, h) = args.size;
    let (_tex, view) = offscreen_target(&gpu, w, h);
    println!("GPU: {}   target {}x{}   {} frames per screen, release build assumed", gpu.info, w, h, frames);
    println!("{:<14} {:>10} {:>10} {:>10} {:>10} {:>10}   (microseconds CPU)", "Screen", "frame med", "frame p99", "render med", "render p99", "total med");
    for name in ["hud", "countdown", "finish", "main", "tracks", "settings"] {
        let mut ui = UiLayer::new(&gpu.device, &gpu.queue, OFFSCREEN_FORMAT, 1);
        ui.resize(w, h);
        let mut st = base_state(args.tracks);
        let clear = apply_screen(&mut st, &mut ui, name)?;
        let (mut ft, mut rt) = (Vec::new(), Vec::new());
        for i in 0..frames + 30 {
            // HUD as in the race: speed and time change every frame.
            st.race.speed_kmh = 150.0 + (i % 200) as f32;
            if matches!(st.race.phase, RacePhase::Running) {
                st.race.time_ms += 2;
            }
            let _ = ui.frame(&st);
            let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("frame") });
            clear_pass(&mut enc, &view, clear);
            ui.render(&mut enc, &view);
            let (f, r) = ui.cpu_times();
            if i >= 30 {
                ft.push(f.as_secs_f64() * 1e6);
                rt.push(r.as_secs_f64() * 1e6);
            }
            gpu.queue.submit(Some(enc.finish()));
            if i % 16 == 0 {
                let _ = gpu.device.poll(wgpu::PollType::Poll);
            }
        }
        let mut sum: Vec<f64> = ft.iter().zip(&rt).map(|(a, b)| a + b).collect();
        ft.sort_by(f64::total_cmp);
        rt.sort_by(f64::total_cmp);
        sum.sort_by(f64::total_cmp);
        println!(
            "{:<14} {:>10.1} {:>10.1} {:>10.1} {:>10.1} {:>10.1}",
            name,
            percentile(&ft, 0.5),
            percentile(&ft, 0.99),
            percentile(&rt, 0.5),
            percentile(&rt, 0.99),
            percentile(&sum, 0.5)
        );
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------ Window

struct Gfx {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    present_modes: Vec<wgpu::PresentMode>,
    ui: UiLayer,
}

struct App {
    gfx: Option<Gfx>,
    state: UiState,
    settings_path: PathBuf,
    race: Option<DemoRace>,
    #[cfg(feature = "gamepad")]
    pad: tmf_ui::gamepad::GamepadPump,
    last: Instant,
    fps_acc: (u32, Duration),
    exit: bool,
    last_applied: Option<settings::Graphics>,
}

fn pick_present(avail: &[wgpu::PresentMode], vsync: bool) -> wgpu::PresentMode {
    use wgpu::PresentMode::*;
    if vsync {
        return Fifo;
    }
    [Immediate, Mailbox].into_iter().find(|m| avail.contains(m)).unwrap_or(Fifo)
}

impl App {
    fn apply_graphics(&mut self) {
        let g = self.state.settings.graphics.clone();
        if self.last_applied.as_ref() == Some(&g) {
            return;
        }
        let first = self.last_applied.is_none();
        let prev = self.last_applied.replace(g.clone());
        let Some(gfx) = self.gfx.as_mut() else { return };
        gfx.config.present_mode = pick_present(&gfx.present_modes, g.vsync);
        gfx.surface.configure(&gfx.device, &gfx.config);
        if first || prev.as_ref().is_none_or(|p| p.fullscreen != g.fullscreen) {
            gfx.window.set_fullscreen((g.fullscreen && !tmf_devwin::is_agent_run()).then_some(Fullscreen::Borderless(None)));
        }
        if !g.fullscreen && prev.as_ref().is_none_or(|p| p.resolution != g.resolution) && !first {
            let _ = gfx.window.request_inner_size(PhysicalSize::new(g.resolution[0], g.resolution[1]));
        }
    }

    fn handle(&mut self, actions: Vec<UiAction>) {
        for a in actions {
            match a {
                UiAction::PlayTrack { path } | UiAction::WatchReplay { path } => {
                    println!("Action: start track/replay: {}", path.display());
                    if let Some(t) = self.state.tracks.iter().find(|t| t.path == path) {
                        self.state.current_track_name = t.name.clone();
                    }
                    self.race = Some(DemoRace::new());
                    self.state.screen = Screen::Race;
                }
                UiAction::RequestReplays { track } => {
                    if let Some(t) = self.state.tracks.iter().find(|t| t.path == track) {
                        self.state.replays = mock::replays(t);
                    }
                    self.state.replays_track = Some(track);
                }
                UiAction::ApplySettings(s) => self.state.settings = *s,
                UiAction::SaveSettings => match self.state.settings.save(&self.settings_path) {
                    Ok(()) => println!("Settings saved: {}", self.settings_path.display()),
                    Err(e) => eprintln!("Saving failed: {e}"),
                },
                UiAction::OpenPause => {
                    if let Some(r) = self.race.as_mut() {
                        r.paused = true;
                    }
                    self.state.screen = Screen::Pause;
                }
                UiAction::Resume => {
                    if let Some(r) = self.race.as_mut() {
                        r.paused = false;
                    }
                    self.state.screen = Screen::Race;
                }
                UiAction::Restart => {
                    self.race = Some(DemoRace::new());
                    self.state.screen = Screen::Race;
                }
                UiAction::LeaveTrack => {
                    self.race = None;
                    self.state.screen = Screen::TrackSelect;
                }
                UiAction::Quit => self.exit = true,
            }
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        let g = &self.state.settings.graphics;
        let attrs = Window::default_attributes()
            .with_title("tmf-ui Demo")
            .with_inner_size(PhysicalSize::new(g.resolution[0].min(1600), g.resolution[1].min(900)));
        let window = Arc::new(el.create_window(tmf_devwin::place(el, attrs, false)).expect("window"));
        let size = window.inner_size();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN | wgpu::Backends::DX12,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let surface = instance.create_surface(window.clone()).expect("Surface");
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: Some(&surface),
            apply_limit_buckets: false,
        }))
        .expect("Adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("ui-demo"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            ..Default::default()
        }))
        .expect("device");
        let caps = surface.get_capabilities(&adapter);
        // Like the client: prefer an sRGB format.
        let format = caps.formats.iter().copied().find(|f| *f != f.remove_srgb_suffix()).or_else(|| caps.formats.first().copied()).expect("Format");
        let mut config = surface.get_default_config(&adapter, size.width.max(1), size.height.max(1)).expect("configuration");
        config.format = format;
        config.usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
        config.present_mode = pick_present(&caps.present_modes, self.state.settings.graphics.vsync);
        surface.configure(&device, &config);
        let mut ui = UiLayer::new(&device, &queue, format, 1);
        ui.resize(config.width, config.height);
        println!("GPU: {:?}, Format {:?}", adapter.get_info().name, format);
        self.gfx = Some(Gfx { window, surface, device, queue, config, present_modes: caps.present_modes, ui });
        self.apply_graphics();
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(gfx) = self.gfx.as_mut() else { return };
        let consumed = gfx.ui.on_window_event(&gfx.window, &event);
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(sz) if sz.width > 0 && sz.height > 0 => {
                gfx.config.width = sz.width;
                gfx.config.height = sz.height;
                gfx.surface.configure(&gfx.device, &gfx.config);
            }
            WindowEvent::RedrawRequested => self.redraw(el),
            _ => {
                let _ = consumed;
            }
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if self.exit {
            el.exit();
        }
        if let Some(g) = &self.gfx {
            g.window.request_redraw();
        }
    }
}

impl App {
    fn redraw(&mut self, _el: &ActiveEventLoop) {
        let now = Instant::now();
        let dt = now - self.last;
        self.last = now;
        self.fps_acc.0 += 1;
        self.fps_acc.1 += dt;
        if self.fps_acc.1 >= Duration::from_millis(500) {
            self.state.fps = self.fps_acc.0 as f32 / self.fps_acc.1.as_secs_f32();
            self.state.frame_ms = 1000.0 / self.state.fps.max(1.0);
            self.fps_acc = (0, Duration::ZERO);
        }
        if let Some(r) = self.race.as_mut() {
            let best = self.state.tracks.iter().find(|t| t.name == self.state.current_track_name).and_then(|t| t.best_time_ms);
            r.update(dt.as_secs_f64().min(0.1), &mut self.state.race, best);
        }
        #[cfg(feature = "gamepad")]
        {
            if let Some(g) = self.gfx.as_mut() {
                self.pad.poll(&mut g.ui);
            }
            self.state.gamepad_connected = self.pad.connected();
        }
        let Some(gfx) = self.gfx.as_mut() else { return };
        let actions = gfx.ui.frame(&self.state);
        gfx.window.set_cursor_visible(gfx.ui.wants_cursor());

        let frame = match gfx.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) => f,
            wgpu::CurrentSurfaceTexture::Suboptimal(f) => {
                gfx.surface.configure(&gfx.device, &gfx.config);
                f
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                gfx.surface.configure(&gfx.device, &gfx.config);
                self.handle(actions);
                return;
            }
            _ => {
                self.handle(actions);
                return;
            }
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut enc = gfx.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("frame") });
        let clear = if matches!(self.state.screen, Screen::Race | Screen::Pause) { SKY_CLEAR } else { MENU_CLEAR };
        clear_pass(&mut enc, &view, clear);
        gfx.ui.render(&mut enc, &view);
        gfx.queue.submit(Some(enc.finish()));
        gfx.queue.present(frame);

        let limit = self.state.settings.graphics.fps_limit;
        self.handle(actions);
        self.apply_graphics();
        if limit > 0 && !self.state.settings.graphics.vsync {
            let target = Duration::from_secs_f64(1.0 / f64::from(limit));
            let spent = now.elapsed();
            if spent < target {
                std::thread::sleep(target - spent);
            }
        }
    }
}

fn run_window(args: &Args) -> Result<(), String> {
    let mut state = base_state(args.tracks);
    let settings_path = Settings::default_path().with_file_name("settings-demo.toml");
    match Settings::load(&settings_path) {
        Ok(s) => state.settings = s,
        Err(e) => eprintln!("{e}"),
    }
    state.screen = Screen::MainMenu;
    let event_loop = EventLoop::new().map_err(|e| e.to_string())?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = App {
        gfx: None,
        state,
        settings_path,
        race: None,
        #[cfg(feature = "gamepad")]
        pad: tmf_ui::gamepad::GamepadPump::new(),
        last: Instant::now(),
        fps_acc: (0, Duration::ZERO),
        exit: false,
        last_applied: None,
    };
    println!("Demo settings: {}", app.settings_path.display());
    event_loop.run_app(&mut app).map_err(|e| e.to_string())
}

fn main() -> std::process::ExitCode {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            return std::process::ExitCode::from(2);
        }
    };
    let res = if let Some(path) = &args.screenshot {
        run_screenshot(&args, path)
    } else if let Some(n) = args.bench {
        run_bench(&args, n)
    } else {
        run_window(&args)
    };
    match res {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}
