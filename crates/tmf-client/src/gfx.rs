//! GPU side of the client: window surface, tmf-render's `SceneRenderer` for the track and the cars,
//! tmf-ui on top in the same frame.

use std::sync::Arc;
use std::time::{Duration, Instant};
use tmf_render::{Camera, CarHandle, DrawMode, DynamicMaterial, DynamicMeshId, DynamicObject, MaterialClass, SceneRenderer};
use tmf_scene::{CarModel, RenderScene, RenderSceneExtras};
use tmf_ui::UiLayer;
use winit::window::Window;

/// Background of the menus while no track is loaded (from ui-demo).
const MENU_CLEAR: wgpu::Color = wgpu::Color { r: 0.012, g: 0.030, b: 0.062, a: 1.0 };

/// An editor that draws the whole window itself.
pub trait Embedded {
    fn draw(&mut self, enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView);
}

impl Embedded for tmf_editor_app::App {
    fn draw(&mut self, enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
        tmf_editor_app::App::draw(self, enc, view);
    }
}

impl Embedded for crate::workshop::Workshop {
    fn draw(&mut self, enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
        crate::workshop::Workshop::draw(self, enc, view);
    }
}

#[derive(Clone, Copy, Debug)]
pub struct GfxOptions {
    pub vsync: bool,
    /// Forced present mode (measurements); otherwise chosen from `vsync`.
    pub present: Option<wgpu::PresentMode>,
    pub frame_latency: u32,
    pub backend: Option<wgpu::Backends>,
    pub msaa: u32,
    pub anisotropy: u16,
    pub draw_mode: DrawMode,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PhaseTimes {
    pub acquire: Duration,
    pub encode: Duration,
    /// Parts of `encode`: the scene's own recording and `CommandEncoder::finish`.
    pub scene: Duration,
    pub finish: Duration,
    pub submit: Duration,
    pub present: Duration,
}

/// Renderer output as RGBA8 (sRGB-encoded, as on screen).
pub struct Screenshot {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum FrameResult {
    Presented,
    Skipped,
}

/// The renderer's part of [`Gfx::load_track`]. `planned`: lightmap UVs for a track without a lightmap.
#[allow(clippy::too_many_arguments)]
pub fn load_into(
    scene: &mut SceneRenderer,
    track: &RenderScene,
    extras: Option<&RenderSceneExtras>,
    lightmap: Option<&crate::lightmap::TrackLightmap>,
    mood: Option<&tmf_mood::MoodParams>,
    textures: Arc<dyn tmf_render::TextureSource>,
    car: Option<&CarModel>,
    planned: Option<&tmf_render::SceneExtras>,
) -> (TrackGpu, Option<String>) {
    scene.clear_dynamic_meshes();
    // Consumed by the next load: set before every track.
    if let Some(e) = extras {
        if e.mesh_uv_sets.iter().any(|s| !s.is_empty()) {
            scene.set_mesh_uv_sets(e.mesh_uv_sets.clone());
        } else {
            scene.set_texture_uv1(e.mesh_uv1.clone());
        }
        scene.set_instance_blocks(tmf_render::block_order(e));
        scene.set_sprites(e.sprites.clone());
        scene.set_linked_solids(e.linked_solids.clone());
    }
    let block_lights = extras.map(|e| tmf_render::blocklight::place(track, e, &|p| textures.solid_lights(p)).0);
    scene.set_block_lights(block_lights.unwrap_or_default());
    let block_flares = extras.map(|e| tmf_render::blocklight::place_flares(track, e, &|p| textures.solid_lights(p)));
    scene.set_block_flares(block_flares.unwrap_or_default());
    // Mood first: the load picks mood textures and night shader variants from it.
    scene.set_mood(mood);
    let mut lightmap_error = None;
    match lightmap {
        Some(lm) => {
            scene.load_scene_with(track, textures, &lm.extras);
            lightmap_error = scene.set_lightmap(Some(&lm.data)).err();
        }
        None => {
            scene.load_scene_with(track, textures, planned.unwrap_or(&Default::default()));
        }
    }
    let sphere = scene.add_dynamic_mesh(
        &tmf_render::synth::sphere_mesh(12, 24),
        DynamicMaterial { class: MaterialClass::Opaque, color: [1.0; 4], texture: None },
    );
    let car = car.map(|m| scene.add_car_model(m)).filter(|h| h.part_count() > 0);
    (TrackGpu { car, sphere, ghost_cars: Default::default(), replay_cars: Vec::new() }, lightmap_error)
}

/// Dynamic meshes of the loaded track. The ghost reuses `car` with a translucent tint.
pub struct TrackGpu {
    pub car: Option<CarHandle>,
    pub sphere: DynamicMeshId,
    /// Cars of the medal ghost slots, uploaded on first use (`crate::skin::ghost_cars`).
    pub ghost_cars: [Option<CarHandle>; crate::skin_files::CAR_SLOTS],
    /// Cars of the ghosts from ordinary replays by replay file (`crate::skin::replay_ghost_car`).
    pub replay_cars: Vec<(std::path::PathBuf, Option<CarHandle>)>,
}

/// What to draw below the UI: a loaded track seen from a camera, or the plain menu background.
pub struct SceneView<'a> {
    pub camera: Camera,
    pub dynamic: &'a [DynamicObject],
    /// Entries of `dynamic` that form the own best-run ghost.
    pub ghost_glass: std::ops::Range<usize>,
    /// Entries of `dynamic` that belong to ghost cars, own and opponents (`SceneRenderer::set_ghost_cars`).
    pub ghost_cars: std::ops::Range<usize>,
}

/// One player's picture of a split-screen frame: its scene and its rectangle `[x, y, w, h]` of the frame.
pub struct SplitView<'a> {
    pub scene: SceneView<'a>,
    pub rect: [u32; 4],
}

/// Photo mode's compare split in one frame (TMVS photo.cpp:674 `applySplit`): the game's image, or another look, on one
/// side of a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Compare {
    /// The line's middle in pixels; outside the frame in a large photo's tile the line does not cross.
    pub x: i32,
    /// A quarter of the line's width.
    pub t: u32,
    /// The other picture is on the right.
    pub swap: bool,
}

struct CompareGpu {
    size: (u32, u32),
    t: u32,
    plain: wgpu::Texture,
    line: wgpu::Texture,
}

/// The line's columns inside a frame `w` wide: (first column of the line, first of the frame, count).
fn line_columns(c: Compare, w: u32) -> Option<(u32, u32, u32)> {
    let half = 2 * c.t as i32;
    let (l, r) = ((c.x - half).max(0), (c.x + half).min(w as i32));
    (r > l).then(|| ((l - (c.x - half)) as u32, l as u32, (r - l) as u32))
}

/// Equal-sized offscreen targets, one per split-screen view; the renderer draws each at the cell size and the frame
/// gets them by copy.
struct SplitTargets {
    size: (u32, u32),
    textures: Vec<wgpu::Texture>,
    views: Vec<wgpu::TextureView>,
}

pub struct Gfx {
    pub window: Arc<Window>,
    /// Android: the surface is created again after every resume (the activity's native window is replaced).
    #[cfg(target_os = "android")]
    instance: wgpu::Instance,
    surface: wgpu::Surface<'static>,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    present_modes: Vec<wgpu::PresentMode>,
    forced_present: Option<wgpu::PresentMode>,
    pub scene: SceneRenderer,
    pub ui: UiLayer,
    /// Original menus (menu_gfx), drawn between the scene/clear pass and tmf-ui.
    pub menu: crate::menu_gfx::MenuPainter,
    /// Dear ImGui of the plugin host, drawn last; only when plugins are installed (`plugin_host.rs`).
    pub plugins: Option<crate::plugin_gfx::ImGuiPainter>,
    /// The frame under it as a texture (menu glass), made with the plugin host.
    plugin_view: Option<crate::plugin_view::PluginView>,
    /// While a plugin asks for GPU times.
    plugin_times: Option<crate::plugin_times::PluginTimes>,
    /// Planet behind the menu pages (`tmf_render::menu_bg`), once its data is loaded.
    pub menu_bg: Option<tmf_render::menu_bg::MenuBackground>,
    /// Draw the planet instead of the plain clear when no track is shown.
    pub menu_bg_on: bool,
    menu_bg_t0: Instant,
    pub has_track: bool,
    /// Lightmap UVs for the next track loaded without a lightmap because its bake still runs.
    pub planned_uvs: Option<Arc<tmf_render::SceneExtras>>,
    /// Hash of the lightmap UVs in the track's vertex buffer.
    uvs_shown: u64,
    /// Black instead of the scene (under the quick opponent choice after loading).
    pub blank: bool,
    pub times: PhaseTimes,
    scene_time: Duration,
    pub adapter_info: String,
    /// Swapchain image taken by [`Gfx::acquire_early`] and how long that took.
    pending: Option<(wgpu::SurfaceTexture, Duration)>,
    gpu_log: GpuLog,
    /// Size of the window; the surface may be smaller (`render_res`).
    window_px: (u32, u32),
    /// Resolution chosen in the original's display dialog. Used on Android only, where it sizes the swapchain and the
    /// compositor scales it to the screen as a monitor scales a lower fullscreen mode; the PC changes the window.
    render_res: Option<[u32; 2]>,
    /// The editor draws for the window size it was given: no scaling while it runs.
    render_scaling: bool,
    /// Split screen: the swapchain images take copies (`enable_split`), and the views' targets.
    split_copy: bool,
    split: Option<SplitTargets>,
    /// Split screen: make the blurred copy of the views for the menu windows.
    pub split_blur: bool,
    /// Photo mode's compare split for the next frames (`enable_split` first).
    pub compare: Option<Compare>,
    compare_gpu: Option<CompareGpu>,
    /// Portals of the next frames (experiment `portal`).
    pub portals: crate::portal_view::PortalFrame,
}

/// The size the frame is drawn at in a `window` sized window: `res` if it is smaller with the window's aspect ratio
/// (within 1 %, so a stale PC resolution such as 1920 x 1080 on a 19.5:9 phone never stretches the picture).
pub fn target_size(window: (u32, u32), res: Option<[u32; 2]>) -> (u32, u32) {
    let (w, h) = window;
    match res {
        Some([rw, rh]) if rw > 0 && rh > 0 && rw <= w && rh <= h && (rw, rh) != (w, h) => {
            let cross = (f64::from(rw) * f64::from(h) - f64::from(rh) * f64::from(w)).abs();
            if cross <= 0.01 * f64::from(w) * f64::from(h) { (rw, rh) } else { (w, h) }
        }
        _ => (w, h),
    }
}

/// `TMF_GPUTIME=1`: GPU sections averaged over about 5 s, printed to stderr (logcat on Android).
struct GpuLog {
    sum: [f64; 7],
    frames: u32,
    since: Instant,
}

impl GpuLog {
    fn push(&mut self, t: &tmf_render::GpuTimings, st: &tmf_render::FrameStats) {
        let n = f64::from(t.frames);
        let v = [t.total_ms, t.opaque_ms, t.dynamic_ms, t.sky_ms, t.transparent_ms, t.resolve_ms, t.post_ms];
        for (s, x) in self.sum.iter_mut().zip(v) {
            *s += x * n;
        }
        self.frames += t.frames;
        if self.since.elapsed() >= Duration::from_secs(5) {
            let n = f64::from(self.frames.max(1));
            let a = self.sum.map(|s| s / n);
            eprintln!(
                "GPU ms ({} frames): scene {:.2} (opaque {:.2}, dyn {:.2}, sky {:.2}, transp {:.2}, end {:.2}), post {:.2}; draws {}, groups {}",
                self.frames, a[0], a[1], a[2], a[3], a[4], a[5], a[6], st.draw_calls, st.visible_groups
            );
            *self = GpuLog::default();
        }
    }
}

impl Default for GpuLog {
    fn default() -> Self {
        GpuLog { sum: [0.0; 7], frames: 0, since: Instant::now() }
    }
}

/// Immediate if available (no vsync), else Mailbox; Fifo with vsync.
pub fn pick_present_mode(avail: &[wgpu::PresentMode], vsync: bool) -> wgpu::PresentMode {
    use wgpu::PresentMode::{Fifo, Immediate, Mailbox};
    if vsync {
        return Fifo;
    }
    [Immediate, Mailbox].into_iter().find(|m| avail.contains(m)).unwrap_or(Fifo)
}

/// Ascending sample counts from 1 (off) up to the renderer's 8 that `supported` accepts.
pub fn msaa_levels(supported: impl Fn(u32) -> bool) -> Vec<u8> {
    std::iter::once(1).chain([2u8, 4, 8].into_iter().filter(|&s| supported(u32::from(s)))).collect()
}

fn level(q: tmf_ui::settings::Quality) -> tmf_render::QualityLevel {
    use tmf_render::QualityLevel as L;
    use tmf_ui::settings::Quality as Q;
    match q {
        Q::Off => L::Off,
        Q::Low => L::Low,
        Q::Medium => L::Medium,
        Q::High => L::High,
    }
}

/// The menu's graphics options as the renderer's quality switches, field for field.
pub fn render_quality(g: &tmf_ui::settings::Graphics) -> tmf_render::RenderQuality {
    tmf_render::RenderQuality {
        shadows: level(g.shadows),
        shader_quality: level(g.shader_quality),
        detail: level(g.detail),
        high_quality_trees: g.high_quality_trees,
        water_geometry: g.water_geometry,
        dynamic_colors: g.dynamic_colors,
        improved: improved_strength(&g.improved_strength),
    }
}

fn improved_strength(s: &tmf_ui::settings::ImprovedStrength) -> tmf_render::ImprovedStrength {
    tmf_render::ImprovedStrength {
        shadows: s.shadows,
        shafts: s.shafts,
        water: s.water,
        glow: s.glow,
        night_sky: s.night_sky,
        ao: s.ao,
        grade: s.grade,
        spot_shadows: s.spot_shadows,
        clouds: s.clouds,
        beams: s.beams,
    }
}

pub fn texture_quality(d: tmf_ui::settings::TextureDetail) -> tmf_render::TextureQuality {
    match d {
        tmf_ui::settings::TextureDetail::Full => tmf_render::TextureQuality::Full,
        tmf_ui::settings::TextureDetail::Half => tmf_render::TextureQuality::Half,
        tmf_ui::settings::TextureDetail::Quarter => tmf_render::TextureQuality::Quarter,
    }
}

fn render_settings(o: &GfxOptions) -> tmf_render::Settings {
    tmf_render::Settings {
        msaa: o.msaa.max(1),
        anisotropy: o.anisotropy.max(1),
        draw_mode: o.draw_mode,
        // Measurement only (`TMF_GPUTIME=1`): GPU time of the scene pass, shown by `--profile`.
        gpu_timing: std::env::var_os("TMF_GPUTIME").is_some(),
        // Measurement only: more slots than the device holds selects the non-bindless path.
        texture_slots: std::env::var("TMF_TEXTURE_SLOTS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(tmf_render::Settings::default().texture_slots),
        ..Default::default()
    }
}

pub(crate) fn uv_hash(e: &tmf_render::SceneExtras) -> u64 {
    use std::hash::Hasher;
    let mut h = std::hash::DefaultHasher::new();
    for m in &e.mesh_uv1 {
        h.write_usize(m.len());
        m.iter().flatten().for_each(|v| h.write_u32(v.to_bits()));
    }
    h.finish()
}

impl Gfx {
    pub fn new(window: Arc<Window>, o: GfxOptions) -> Result<Gfx, String> {
        let size = window.inner_size();
        // No GPU validation of indirect draws: tmf-render builds the arguments on the CPU from the same ranges as its
        // validated direct draws, and none of its indirect pipelines reads vertex_index/instance_index (the DX12 caveat).
        // The validation pass cost the C15 replay 0.15 ms of encoding per frame.
        // `WGPU_VALIDATION_INDIRECT_CALL=1` turns it back on.
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: o.backend.unwrap_or(wgpu::Backends::VULKAN | wgpu::Backends::DX12 | wgpu::Backends::METAL),
            flags: wgpu::InstanceFlags::from_build_config().difference(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL).with_env(),
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let surface = instance.create_surface(window.clone()).map_err(|e| format!("Surface: {e}"))?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: Some(&surface),
            apply_limit_buckets: false,
        }))
        .map_err(|e| format!("No graphics adapter: {e}"))?;
        let info = adapter.get_info();
        let adapter_info = format!("{} ({:?})", info.name, info.backend);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("tmf-device"),
            required_features: tmf_render::wanted_features(&adapter),
            required_limits: tmf_render::wanted_limits(&adapter),
            ..Default::default()
        }))
        .map_err(|e| format!("Geraet: {e}"))?;
        // wgpu reports a lost device (driver reset, out of video memory at a submit) only here: every later call fails
        // silently until one that needs its result panics, e.g. "Failed to get mapped range" in `create_buffer_init`.
        device.set_device_lost_callback(|reason, message| {
            if reason != wgpu::DeviceLostReason::Destroyed {
                eprintln!("Graphics device lost ({reason:?}): {message}");
            }
        });

        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| *f != f.remove_srgb_suffix())
            .or_else(|| caps.formats.first().copied())
            .ok_or("Surface without a format")?;
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .ok_or("Surface cannot be configured")?;
        config.format = format;
        config.usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
        config.desired_maximum_frame_latency = o.frame_latency.clamp(1, 3);
        let forced_present = o.present.filter(|m| caps.present_modes.contains(m));
        config.present_mode = forced_present.unwrap_or_else(|| pick_present_mode(&caps.present_modes, o.vsync));
        {
            let _driver = tmf_lightmap::gpu::driver_lock();
            surface.configure(&device, &config);
        }

        let mut scene = SceneRenderer::new(&device, &queue, format, render_settings(&o), Some(&adapter));
        scene.resize(config.width, config.height);
        // Measurement only: `TMF_DEBUG_FEATURES=<bits>` switches renderer parts off for A/B timing on devices
        // without render-bench (phone); bits as in `SceneRenderer::set_debug_features`.
        if let Some(bits) = std::env::var("TMF_DEBUG_FEATURES").ok().and_then(|v| v.trim().parse::<u32>().ok()) {
            scene.set_debug_features(bits);
        }
        #[cfg(target_os = "android")]
        {
            let c = scene.caps();
            eprintln!(
                "tmf-android: graphics {adapter_info}, BC {}, bindless {} ({} slots), MSAA {}, format {format:?}",
                c.bc, c.bindless, c.texture_slots, c.samples
            );
        }
        let mut ui = UiLayer::new(&device, &queue, format, scene.caps().samples);
        ui.resize(config.width, config.height);
        let menu = crate::menu_gfx::MenuPainter::new(&device, &queue, format);
        Ok(Gfx {
            window,
            #[cfg(target_os = "android")]
            instance,
            surface,
            adapter,
            device,
            queue,
            present_modes: caps.present_modes,
            forced_present,
            config,
            scene,
            ui,
            menu,
            plugins: None,
            plugin_view: None,
            plugin_times: None,
            menu_bg: None,
            menu_bg_on: false,
            menu_bg_t0: Instant::now(),
            has_track: false,
            planned_uvs: None,
            uvs_shown: 0,
            blank: false,
            times: PhaseTimes::default(),
            scene_time: Duration::ZERO,
            adapter_info,
            pending: None,
            gpu_log: GpuLog::default(),
            window_px: (size.width.max(1), size.height.max(1)),
            render_res: None,
            render_scaling: true,
            split_copy: false,
            split: None,
            split_blur: false,
            compare: None,
            compare_gpu: None,
            portals: Default::default(),
        })
    }

    /// The plugin host's painter, created on first use.
    pub fn plugin_painter(&mut self) -> &mut crate::plugin_gfx::ImGuiPainter {
        let (device, queue, format) = (&self.device, &self.queue, self.config.format);
        self.plugins.get_or_insert_with(|| crate::plugin_gfx::ImGuiPainter::new(device, queue, format))
    }

    /// Creates what the plugin host needs beside the painter, so that opening its menu compiles nothing.
    pub fn plugin_view(&mut self) -> &mut crate::plugin_view::PluginView {
        if self.plugin_view.is_none() {
            self.allow_raw_views();
        }
        let (device, queue, format) = (&self.device, &self.queue, self.config.format);
        self.plugin_view.get_or_insert_with(|| {
            tmf_plugins::gfx::set_gpu_times_supported(device.features().contains(wgpu::Features::TIMESTAMP_QUERY));
            crate::plugin_view::PluginView::new(device, queue, format)
        })
    }

    /// Lets the swapchain images be drawn on without the sRGB conversion, for the plugin ImGui. Vulkan on Android cannot:
    /// there the frame goes through the plugin view's own target while plugins draw.
    fn allow_raw_views(&mut self) {
        let plain = self.config.format.remove_srgb_suffix();
        // `TMF_NO_RAW_VIEWS=1`: the way without them on any device, for tests.
        let can = self.adapter.get_downlevel_capabilities().flags.contains(wgpu::DownlevelFlags::SURFACE_VIEW_FORMATS)
            && std::env::var_os("TMF_NO_RAW_VIEWS").is_none();
        if can && plain != self.config.format && !self.config.view_formats.contains(&plain) {
            self.pending = None;
            self.config.view_formats.push(plain);
            self.configure();
        }
    }

    /// The window's image (or a screenshot's, made with the same `view_formats`) without the sRGB conversion.
    fn raw_view(&self, tex: &wgpu::Texture) -> Option<wgpu::TextureView> {
        let plain = self.config.format.remove_srgb_suffix();
        (plain == self.config.format || self.config.view_formats.contains(&plain))
            .then(|| tex.create_view(&wgpu::TextureViewDescriptor { format: Some(plain), ..Default::default() }))
    }

    /// `Some`: the frame goes into this target first and [`Self::end_plugin_view`] brings it to the window.
    /// `scene`: the frame shows the 3D view. `raw`: the window has a [`Self::raw_view`].
    fn begin_plugin_view(&mut self, scene: bool, raw: bool) -> Option<(wgpu::Texture, wgpu::TextureView)> {
        let size = (self.config.width, self.config.height);
        let pv = self.plugin_view.as_mut()?;
        if !scene {
            for r in tmf_plugins::gfx::take_view_requests() {
                tmf_plugins::gfx::finish_view(r.id, Err(tmf_plugins::abi::ERR_WRONG_STATE));
            }
        }
        let painter = self.plugins.as_mut().filter(|p| p.draws());
        let blur = painter.as_ref().is_some_and(|p| p.wants_blur());
        if !blur && (raw || painter.is_none()) && !tmf_plugins::gfx::view_wanted() {
            pv.idle();
            return None;
        }
        let target = pv.begin(size);
        if !blur {
            pv.drop_glass();
        } else if let Some(p) = painter
            && let Some(blurred) = pv.ensure_glass()
        {
            p.set_view(tmf_plugins::gfx::MENU_BLUR_TEXTURE, &blurred);
        }
        Some(target)
    }

    /// The 3D view is drawn, menus and HUD are not: pictures for plugins.
    fn shoot_plugin_views(&mut self, enc: &mut wgpu::CommandEncoder) {
        if let Some(pv) = self.plugin_view.as_mut() {
            for r in tmf_plugins::gfx::take_view_requests() {
                pv.shoot(enc, r);
            }
        }
    }

    /// End of a frame, after its submit: finished pictures to their plugins.
    pub fn deliver_plugin_views(&mut self) {
        if let Some(pv) = self.plugin_view.as_mut() {
            pv.deliver();
        }
    }

    /// The plugin ImGui on top of the frame, which is in the own target (`own`) or in the window.
    fn end_plugin_view(&self, enc: &mut wgpu::CommandEncoder, own: bool, window: &wgpu::TextureView, raw: Option<&wgpu::TextureView>) {
        match self.plugin_view.as_ref().filter(|_| own) {
            Some(pv) => {
                pv.draw_glass(enc);
                if let (Some(p), Some(target)) = (&self.plugins, pv.paint()) {
                    p.render(enc, target);
                }
                pv.to_window(enc, window);
            }
            None => {
                if let (Some(p), Some(raw)) = (&self.plugins, raw) {
                    p.render(enc, raw);
                }
            }
        }
    }

    /// Android suspend: the native window goes away, nothing may still hold an image of its swapchain.
    #[cfg(target_os = "android")]
    pub fn suspend(&mut self) {
        self.pending = None;
    }

    /// Android resume: a new surface on the new native window, configured as before (size may differ).
    #[cfg(target_os = "android")]
    pub fn recreate_surface(&mut self) -> Result<(), String> {
        self.pending = None;
        self.surface = self.instance.create_surface(self.window.clone()).map_err(|e| format!("Surface: {e}"))?;
        let size = self.window.inner_size();
        self.window_px = (size.width.max(1), size.height.max(1));
        let (w, h) = self.target();
        let changed = (w, h) != (self.config.width, self.config.height);
        self.config.width = w;
        self.config.height = h;
        self.configure();
        if changed {
            self.scene.resize(w, h);
            self.ui.resize(w, h);
        }
        Ok(())
    }

    /// Builds the menu planet from its loaded data (`MenuFront::take_planet_data`).
    pub fn set_menu_background(&mut self, data: &tmf_render::menu_bg::MenuBackgroundData) {
        self.menu_bg = Some(tmf_render::menu_bg::MenuBackground::new(&self.device, &self.queue, self.config.format, data));
    }

    /// GPU time of the scene pass of the frames finished since the last call (`TMF_GPUTIME=1`, or a plugin asks).
    pub fn take_gpu_timings(&mut self) -> Option<tmf_render::GpuTimings> {
        self.poll_plugin_times();
        let t = self.scene.take_gpu_timings().filter(|t| t.frames > 0)?;
        if let Some(p) = self.plugin_times.as_mut() {
            p.add(&t);
        }
        if self.scene.settings().gpu_timing {
            self.gpu_log.push(&t, &self.scene.stats);
        }
        Some(t)
    }

    /// Measures only while a plugin asks (`gpu_times`).
    fn poll_plugin_times(&mut self) {
        if self.plugin_view.is_none() {
            return;
        }
        let on = tmf_plugins::gfx::gpu_times_wanted();
        if on != self.plugin_times.is_some() {
            self.scene.set_gpu_timing(on || self.scene.settings().gpu_timing);
            self.scene.set_tmvs_timing(on);
            self.plugin_times = on.then(crate::plugin_times::PluginTimes::new);
        }
        let scene = &mut self.scene;
        if let Some(passes) = self.plugin_times.as_mut().and_then(|p| p.take(|| scene.take_tmvs_timings())) {
            tmf_plugins::gfx::set_gpu_times(&passes);
        }
    }

    pub fn msaa_samples(&self) -> u32 {
        self.scene.caps().samples
    }

    /// Highest MSAA level the surface format supports (for the settings menu).
    pub fn max_msaa(&self) -> u8 {
        self.supported_msaa().last().copied().unwrap_or(1)
    }

    /// Sample counts the device supports for colour and depth, ascending, always starting with 1 (off). The
    /// original's antialiasing list shows only the device's levels (names None/2/4/6/8/16 samples, reference
    /// lists None/2x/4x/8x); the renderer stops at 8.
    pub fn supported_msaa(&self) -> Vec<u8> {
        let f = self.adapter.get_texture_format_features(self.config.format).flags;
        let d = self.adapter.get_texture_format_features(tmf_render::DEPTH_FORMAT).flags;
        msaa_levels(|s| f.sample_count_supported(s) && d.sample_count_supported(s))
    }

    /// What the renderer applies now (not what the settings ask for), for the load log.
    pub fn effective_note(&self) -> String {
        let s = self.scene.settings();
        let q = self.scene.quality();
        format!(
            "Graphics in effect: MSAA {}x, aniso {}x, shadows {:?}, shader {:?}, details {:?}, textures {:?}, PostFx {}, alpha-to-coverage {}, improved look {}",
            self.scene.caps().samples,
            s.anisotropy,
            q.shadows,
            q.shader_quality,
            q.detail,
            s.texture_quality,
            s.post_fx,
            s.alpha_to_coverage,
            self.scene.improved(),
        )
    }

    pub fn present_mode(&self) -> wgpu::PresentMode {
        self.config.present_mode
    }

    /// The window takes linear values (the scene and its copies hold them then).
    pub fn srgb_surface(&self) -> bool {
        self.config.format != self.config.format.remove_srgb_suffix()
    }

    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    pub fn set_vsync(&mut self, vsync: bool) {
        let mode = self.forced_present.unwrap_or_else(|| pick_present_mode(&self.present_modes, vsync));
        if mode != self.config.present_mode {
            self.pending = None;
            self.config.present_mode = mode;
            self.configure();
        }
    }

    pub fn set_quality(&mut self, msaa: u32, anisotropy: u16) {
        let mut s = self.scene.settings();
        if s.msaa == msaa && s.anisotropy == anisotropy {
            return;
        }
        s.msaa = msaa.max(1);
        s.anisotropy = anisotropy.max(1);
        self.scene.set_settings(s, Some(&self.adapter));
    }

    /// Texture resolution (for textures loaded afterwards) and the post effects.
    pub fn set_extras(&mut self, texture_quality: tmf_render::TextureQuality, post_fx: bool) {
        let mut s = self.scene.settings();
        if s.texture_quality == texture_quality && s.post_fx == post_fx {
            return;
        }
        s.texture_quality = texture_quality;
        s.post_fx = post_fx;
        self.scene.set_settings(s, Some(&self.adapter));
    }

    /// Improved look (graphics option): all effects or the original look. While a shader pack draws its own light only
    /// the order of blocks built into each other stays (TMVS's OverlapFix, which the packs here do not have). Prepared in
    /// the background; the picture changes in the `look_frame` that finds it ready, together with the shader packs asked
    /// for in the same frame.
    pub fn set_improved(&mut self, on: bool) {
        let all = if self.scene.hdr_pack() { tmf_render::IMPROVED_DEPTH_ORDER } else { tmf_render::IMPROVED_ALL };
        self.scene.request_improved(if on { all } else { 0 });
    }

    /// The window's new size; the frame size follows ([`target_size`]).
    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.window_px = (width, height);
        let (width, height) = self.target();
        self.pending = None;
        self.config.width = width;
        self.config.height = height;
        self.configure();
        self.scene.resize(width, height);
        self.ui.resize(width, height);
    }

    fn target(&self) -> (u32, u32) {
        self.frame_size_for(self.window_px.0, self.window_px.1)
    }

    /// The frame size a window of this size gets.
    pub fn frame_size_for(&self, w: u32, h: u32) -> (u32, u32) {
        target_size((w, h), self.render_res.filter(|_| self.render_scaling))
    }

    pub fn window_size(&self) -> (u32, u32) {
        self.window_px
    }

    /// Frame size per window pixel (1 unless a smaller resolution is drawn): touch points go through this.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub fn pointer_scale(&self) -> [f32; 2] {
        [self.config.width as f32 / self.window_px.0 as f32, self.config.height as f32 / self.window_px.1 as f32]
    }

    /// Resolution of the display dialog for the swapchain (Android); applies at once.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub fn set_render_resolution(&mut self, res: Option<[u32; 2]>) {
        if self.render_res != res {
            self.render_res = res;
            self.resize(self.window_px.0, self.window_px.1);
        }
    }

    /// Off while the editor runs (it lays out for the window size).
    pub fn set_render_scaling(&mut self, on: bool) {
        if self.render_scaling != on {
            self.render_scaling = on;
            self.resize(self.window_px.0, self.window_px.1);
        }
    }

    /// Reuses the `SceneRenderer` (pipelines stay compiled); dynamic meshes of the previous track
    /// are dropped first.
    pub fn load_track(
        &mut self,
        scene: &RenderScene,
        extras: Option<&RenderSceneExtras>,
        lightmap: Option<&crate::lightmap::TrackLightmap>,
        mood: Option<&tmf_mood::MoodParams>,
        textures: Arc<dyn tmf_render::TextureSource>,
        car: Option<&CarModel>,
    ) -> (TrackGpu, Option<String>) {
        let planned = self.planned_uvs.take();
        self.uvs_shown = uv_hash(lightmap.map(|lm| &lm.extras).or(planned.as_deref()).unwrap_or(&Default::default()));
        self.has_track = true;
        load_into(&mut self.scene, scene, extras, lightmap, mood, textures, car, planned.as_deref())
    }

    /// The loaded track has the lightmap UVs this lightmap needs: only the atlas has to change.
    pub fn has_uvs_of(&self, lm: &crate::lightmap::TrackLightmap) -> bool {
        self.has_track && self.uvs_shown == uv_hash(&lm.extras)
    }

    pub fn unload_track(&mut self) {
        self.has_track = false;
        self.scene.set_media_fx(None);
        self.scene.set_headlight_pose(None);
    }

    fn draw_main_portals(&mut self, scene: Option<&SceneView>) {
        if let Some(s) = scene.filter(|_| self.has_track && !self.blank) {
            self.draw_portals(0, &s.camera, s.dynamic);
        }
    }

    /// The other side of the compare split, in its own submission (the renderer stages its buffers on the queue).
    fn draw_other(&mut self, scene: Option<&SceneView>) {
        let (Some(c), Some(s), true) = (self.compare, scene, self.has_track && self.split_copy) else {
            self.compare_gpu = None;
            return;
        };
        let size = self.size();
        if self.compare_gpu.as_ref().is_none_or(|g| g.size != size || g.t != c.t) {
            let make = |label, width, usage| {
                self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width, height: size.1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: self.config.format,
                    usage: usage | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
            };
            let plain = make("compare plain", size.0, wgpu::TextureUsages::RENDER_ATTACHMENT);
            let line = make("compare line", 4 * c.t, wgpu::TextureUsages::COPY_DST);
            // Light with dark edges, so it shows on sky and snow as on asphalt.
            let row: Vec<u8> = (0..4 * c.t).flat_map(|x| if (c.t..3 * c.t).contains(&x) { [235, 235, 235, 255] } else { [16, 16, 16, 255] }).collect();
            self.queue.write_texture(
                line.as_image_copy(),
                &row.repeat(size.1 as usize),
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(16 * c.t), rows_per_image: Some(size.1) },
                line.size(),
            );
            self.compare_gpu = Some(CompareGpu { size, t: c.t, plain, line });
        }
        let Some(view) = self.compare_gpu.as_ref().map(|g| g.plain.create_view(&wgpu::TextureViewDescriptor::default())) else { return };
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("compare plain") });
        self.scene.set_ghost_glass(s.ghost_glass.clone());
        self.scene.render_other(&mut enc, &view, &s.camera, s.dynamic);
        self.queue.submit(Some(enc.finish()));
    }

    fn compose_compare(&self, enc: &mut wgpu::CommandEncoder, tex: &wgpu::Texture) {
        let (Some(c), Some(g)) = (self.compare, &self.compare_gpu) else { return };
        let (w, h) = (tex.width(), tex.height());
        if g.size != (w, h) {
            return;
        }
        let mut copy = |src: &wgpu::Texture, from: u32, to: u32, width: u32| {
            if width > 0 {
                let at = |texture, x| wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin: wgpu::Origin3d { x, y: 0, z: 0 }, aspect: wgpu::TextureAspect::All };
                enc.copy_texture_to_texture(at(src, from), at(tex, to), wgpu::Extent3d { width, height: h, depth_or_array_layers: 1 });
            }
        };
        let cut = c.x.clamp(0, w as i32) as u32;
        let (from, width) = if c.swap { (cut, w - cut) } else { (0, cut) };
        copy(&g.plain, from, from, width);
        if let Some((src, dst, n)) = line_columns(c, w) {
            copy(&g.line, src, dst, n);
        }
    }

    fn encode(&mut self, enc: &mut wgpu::CommandEncoder, tex: &wgpu::Texture, scene: Option<&SceneView>, ui: bool) {
        let (window, raw) = (&tex.create_view(&wgpu::TextureViewDescriptor::default()), self.raw_view(tex));
        let own = self.begin_plugin_view(scene.is_some() && self.has_track, raw.is_some());
        let (tex, view) = own.as_ref().map_or((tex, window), |o| (&o.0, &o.1));
        self.scene_time = Duration::ZERO;
        match scene.filter(|_| self.has_track) {
            Some(s) => {
                let t = Instant::now();
                self.scene.set_ghost_glass(s.ghost_glass.clone());
                self.scene.set_ghost_cars(s.ghost_cars.clone());
                self.scene.render(enc, view, &s.camera, s.dynamic);
                self.compose_compare(enc, tex);
                self.scene_time = t.elapsed();
            }
            None if self.menu_bg_on && self.menu_bg.is_some() && !self.blank => {
                let size = (self.config.width, self.config.height);
                let t = self.menu_bg_t0.elapsed().as_secs_f64();
                // `TMF_MENU_HOUR=<h>`: fixed time of day for comparison shots.
                static HOUR: std::sync::LazyLock<Option<f32>> =
                    std::sync::LazyLock::new(|| std::env::var("TMF_MENU_HOUR").ok().and_then(|h| h.parse::<f32>().ok()));
                let day = HOUR.map_or_else(tmf_render::menu_bg::local_daytime, |h| (h / 24.0).rem_euclid(1.0));
                if let Some(bg) = self.menu_bg.as_mut() {
                    bg.draw(&self.device, &self.queue, enc, view, size, t, day);
                }
            }
            None => {
                let _pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("menu-clear"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(if self.blank { wgpu::Color::BLACK } else { MENU_CLEAR }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
            }
        }
        if own.is_some() {
            self.shoot_plugin_views(enc);
        }
        self.menu.render(enc, view);
        if ui {
            self.ui.render(enc, view);
        }
        self.end_plugin_view(enc, own.is_some(), window, raw.as_ref());
        #[cfg(target_os = "android")]
        crate::android::render_overlay(&self.device, &self.queue, self.config.format, enc, window, [self.config.width, self.config.height]);
    }

    /// This, [`Self::next_texture`] and [`Self::present`] are the only swapchain calls: `driver_lock` says why.
    fn configure(&self) {
        let _driver = tmf_lightmap::gpu::driver_lock();
        self.surface.configure(&self.device, &self.config);
    }

    fn next_texture(&self) -> wgpu::CurrentSurfaceTexture {
        let _driver = tmf_lightmap::gpu::driver_lock();
        self.surface.get_current_texture()
    }

    fn present(&self, frame: wgpu::SurfaceTexture) {
        let _driver = tmf_lightmap::gpu::driver_lock();
        self.queue.present(frame);
    }

    fn take_surface_texture(&mut self) -> Option<wgpu::SurfaceTexture> {
        match self.next_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) => Some(f),
            wgpu::CurrentSurfaceTexture::Suboptimal(f) => {
                self.configure();
                Some(f)
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.configure();
                None
            }
            wgpu::CurrentSurfaceTexture::Timeout
            | wgpu::CurrentSurfaceTexture::Occluded
            | wgpu::CurrentSurfaceTexture::Validation => None,
        }
    }

    /// Takes the swapchain image before the frame's state is sampled: the wait for a free image (a few ms now and
    /// then, set by the compositor and the driver) then happens before the simulation time is read, not between
    /// reading it and showing it. Without this a late image shows a state that is already as old as the wait.
    pub fn acquire_early(&mut self) {
        if self.pending.is_none() {
            let t = Instant::now();
            if let Some(f) = self.take_surface_texture() {
                self.pending = Some((f, t.elapsed()));
            }
        }
    }

    /// Lets the swapchain images be copy targets, which the split-screen frame needs. `false` when the surface cannot.
    pub fn enable_split(&mut self) -> bool {
        if self.split_copy {
            return true;
        }
        let caps = self.surface.get_capabilities(&self.adapter);
        if !caps.usages.contains(wgpu::TextureUsages::COPY_DST) {
            return false;
        }
        self.pending = None;
        self.config.usage |= wgpu::TextureUsages::COPY_DST;
        self.configure();
        self.split_copy = true;
        true
    }

    fn ensure_split_targets(&mut self, n: usize, size: (u32, u32)) {
        if self.split.as_ref().is_some_and(|s| s.size == size && s.textures.len() >= n) {
            return;
        }
        let textures: Vec<wgpu::Texture> = (0..n)
            .map(|_| {
                self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("split view"),
                    size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: self.config.format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
            })
            .collect();
        let views = textures.iter().map(|t| t.create_view(&wgpu::TextureViewDescriptor::default())).collect();
        self.split = Some(SplitTargets { size, textures, views });
    }

    /// Draws every view into its own target, each in its own submission: the renderer stages its per-frame buffers
    /// on the queue, so two views in one command buffer would both see the last view's. `before(scene, k)` sets the
    /// view's per-camera inputs (particles, headlight) before its render.
    fn draw_split_views(&mut self, views: &[SplitView], before: &mut dyn FnMut(&mut SceneRenderer, usize)) {
        let Some(first) = views.first() else { return };
        let size = (first.rect[2].max(1), first.rect[3].max(1));
        self.ensure_split_targets(views.len(), size);
        self.scene.resize(size.0, size.1);
        let t = Instant::now();
        for (k, v) in views.iter().enumerate() {
            let Some(target) = self.split.as_ref().map(|s| s.views[k].clone()) else { return };
            self.scene.select_view(k);
            self.scene.skip_frame_updates(k > 0);
            before(&mut self.scene, k);
            self.draw_portals(k, &v.scene.camera, v.scene.dynamic);
            let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("split view") });
            self.scene.set_ghost_glass(v.scene.ghost_glass.clone());
            self.scene.set_ghost_cars(v.scene.ghost_cars.clone());
            self.scene.render(&mut enc, &target, &v.scene.camera, v.scene.dynamic);
            self.queue.submit(Some(enc.finish()));
        }
        self.scene.select_view(0);
        self.scene.skip_frame_updates(false);
        self.scene_time = t.elapsed();
    }

    /// Black frame, the views copied into their rectangles, then the menus/HUD and tmf-ui on top.
    fn compose_split(&mut self, enc: &mut wgpu::CommandEncoder, tex: &wgpu::Texture, views: &[SplitView], ui: bool) {
        let (window, raw) = (&tex.create_view(&wgpu::TextureViewDescriptor::default()), self.raw_view(tex));
        let own = self.begin_plugin_view(true, raw.is_some());
        let (tex, view) = own.as_ref().map_or((tex, window), |o| (&o.0, &o.1));
        drop(enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("split-clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        }));
        if let Some(st) = &self.split {
            let (fw, fh) = (tex.width(), tex.height());
            for (v, src) in views.iter().zip(&st.textures) {
                let [x, y, _, _] = v.rect;
                let w = st.size.0.min(fw.saturating_sub(x));
                let h = st.size.1.min(fh.saturating_sub(y));
                if w == 0 || h == 0 {
                    continue;
                }
                enc.copy_texture_to_texture(
                    wgpu::TexelCopyTextureInfo { texture: src, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                    wgpu::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: wgpu::Origin3d { x, y, z: 0 }, aspect: wgpu::TextureAspect::All },
                    wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                );
            }
        }
        if let Some(st) = self.split.as_ref().filter(|_| self.split_blur) {
            let (fw, fh) = (tex.width() as f32, tex.height() as f32);
            let cells: Vec<_> = views
                .iter()
                .zip(&st.views)
                .map(|(v, src)| (src, [v.rect[0] as f32 / fw, v.rect[1] as f32 / fh, v.rect[2] as f32 / fw, v.rect[3] as f32 / fh]))
                .collect();
            self.scene.blur_split_backdrop(enc, &cells);
        }
        if own.is_some() {
            self.shoot_plugin_views(enc);
        }
        self.menu.render(enc, view);
        if ui {
            self.ui.render(enc, view);
        }
        self.end_plugin_view(enc, own.is_some(), window, raw.as_ref());
    }

    /// A split-screen frame (`enable_split` first): one scene render per view, composed into the swapchain image.
    pub fn render_split(&mut self, views: &[SplitView], ui: bool, before: &mut dyn FnMut(&mut SceneRenderer, usize)) -> FrameResult {
        let t0 = Instant::now();
        let (frame, early) = match self.pending.take() {
            Some((f, took)) => (f, Some(took)),
            None => match self.take_surface_texture() {
                Some(f) => (f, None),
                None => return FrameResult::Skipped,
            },
        };
        let t1 = Instant::now();
        self.draw_split_views(views, before);
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("split frame") });
        self.compose_split(&mut enc, &frame.texture, views, ui);
        let t_rec = Instant::now();
        let commands = enc.finish();
        let t2 = Instant::now();
        self.queue.submit(Some(commands));
        let t3 = Instant::now();
        self.present(frame);
        let t4 = Instant::now();
        self.times = PhaseTimes {
            acquire: early.unwrap_or(t1 - t0),
            encode: t2 - t1,
            scene: self.scene_time,
            finish: t2 - t_rec,
            submit: t3 - t2,
            present: t4 - t3,
        };
        FrameResult::Presented
    }

    /// [`Self::render_split`] into an own texture, read back (never the desktop).
    pub fn capture_split(&mut self, views: &[SplitView], ui: bool, before: &mut dyn FnMut(&mut SceneRenderer, usize)) -> Result<Screenshot, String> {
        let (w, h) = self.size();
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("screenshot"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.config.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
            view_formats: &self.config.view_formats,
            texture_binding_view_dimension: None,
        });
        self.draw_split_views(views, before);
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("screenshot") });
        self.compose_split(&mut enc, &tex, views, ui);
        let rgba = tmf_render::read_back(&self.device, &self.queue, enc, &tex, self.config.format)?;
        // `TMF_SPLIT_VERIFY=1|<file.png>`: the frame drawn three times more at one frozen animation time: twice as cached
        // (the control), once with every view's shadow maps and light masks redrawn. They match except where a map was
        // drawn while textures were still loading (one player keeps such a map as well).
        if let Some(v) = std::env::var_os("TMF_SPLIT_VERIFY") {
            let mut once = |gfx: &mut Self, redraw: bool| {
                if redraw {
                    gfx.scene.redraw_camera_maps();
                }
                gfx.draw_split_views(views, before);
                let mut enc = gfx.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("screenshot") });
                gfx.compose_split(&mut enc, &tex, views, ui);
                tmf_render::read_back(&gfx.device, &gfx.queue, enc, &tex, gfx.config.format)
            };
            let diff = |a: &[u8], b: &[u8]| a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(a, b)| a != b).count();
            self.scene.set_time(Some(1000.0));
            let cached = once(self, false)?;
            let control = once(self, false)?;
            let redrawn = once(self, true)?;
            self.scene.set_time(None);
            println!(
                "Split verify: {} of {} pixels differ with every view's maps redrawn (control without redraw: {})",
                diff(&cached, &redrawn),
                w * h,
                diff(&cached, &control)
            );
            let p = std::path::PathBuf::from(v);
            if p.extension().is_some() {
                crate::screenshot::save(&p.with_extension("cached.png"), &Screenshot { width: w, height: h, rgba: cached })?;
                crate::screenshot::save(&p, &Screenshot { width: w, height: h, rgba: redrawn })?;
            }
        }
        Ok(Screenshot { width: w, height: h, rgba })
    }

    pub fn render(&mut self, scene: Option<&SceneView>, ui: bool) -> FrameResult {
        let t0 = Instant::now();
        if self.split.take().is_some() {
            self.scene.resize(self.config.width, self.config.height);
        }
        let (frame, early) = match self.pending.take() {
            Some((f, took)) => (f, Some(took)),
            None => match self.take_surface_texture() {
                Some(f) => (f, None),
                None => return FrameResult::Skipped,
            },
        };
        let t1 = Instant::now();
        self.draw_other(scene);
        self.draw_main_portals(scene);
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("frame") });
        self.encode(&mut enc, &frame.texture, scene, ui);
        let t_rec = Instant::now();
        let commands = enc.finish();
        let t2 = Instant::now();
        self.queue.submit(Some(commands));
        let t3 = Instant::now();
        self.present(frame);
        let t4 = Instant::now();
        self.times = PhaseTimes {
            acquire: early.unwrap_or(t1 - t0),
            encode: t2 - t1,
            scene: self.scene_time,
            finish: t2 - t_rec,
            submit: t3 - t2,
            present: t4 - t3,
        };
        FrameResult::Presented
    }

    /// Hands the window's device to an embedded editor (`tmf_editor_app::App::attach_gpu`).
    pub fn attach_editor(&self, ed: &mut tmf_editor_app::App) {
        ed.attach_gpu(self.device.clone(), self.queue.clone(), self.config.format, self.size(), Some(&self.adapter));
    }

    pub fn attach_workshop(&self, w: &mut crate::workshop::Workshop, textures: Arc<dyn tmf_render::TextureSource>) {
        w.attach_gpu(&self.device, &self.queue, self.config.format, self.size(), &self.adapter, self.scene.settings(), textures);
    }

    /// One frame of the embedded editor straight into the swap chain (no menu, no tmf-ui).
    pub fn render_editor(&mut self, ed: &mut impl Embedded) -> FrameResult {
        self.pending = None;
        let frame = match self.next_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) => f,
            wgpu::CurrentSurfaceTexture::Suboptimal(f) => {
                self.configure();
                f
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.configure();
                return FrameResult::Skipped;
            }
            wgpu::CurrentSurfaceTexture::Timeout
            | wgpu::CurrentSurfaceTexture::Occluded
            | wgpu::CurrentSurfaceTexture::Validation => return FrameResult::Skipped,
        };
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("editor-frame") });
        self.encode_editor(&mut enc, &frame.texture, ed);
        self.queue.submit(Some(enc.finish()));
        self.present(frame);
        FrameResult::Presented
    }

    fn encode_editor(&mut self, enc: &mut wgpu::CommandEncoder, tex: &wgpu::Texture, ed: &mut impl Embedded) {
        let (window, raw) = (&tex.create_view(&wgpu::TextureViewDescriptor::default()), self.raw_view(tex));
        let own = self.begin_plugin_view(false, raw.is_some());
        ed.draw(enc, own.as_ref().map_or(window, |o| &o.1));
        self.end_plugin_view(enc, own.is_some(), window, raw.as_ref());
    }

    /// The editor's frame as an image (plugin scripts), as [`Self::capture`] does for the game.
    pub fn capture_editor(&mut self, ed: &mut impl Embedded) -> Result<Screenshot, String> {
        self.capture_with(|g, enc, tex| g.encode_editor(enc, tex, ed))
    }

    /// The scene alone, without HUD, menus and plugin windows (photo mode).
    pub fn capture_scene(&mut self, scene: &SceneView) -> Result<Screenshot, String> {
        let visible = std::mem::replace(&mut self.menu.visible, false);
        let plugins = self.plugins.take();
        let shot = self.capture(Some(scene), false);
        self.menu.visible = visible;
        self.plugins = plugins;
        shot
    }

    /// Renders the same frame into an own texture and reads it back; never captures the desktop.
    pub fn capture(&mut self, scene: Option<&SceneView>, ui: bool) -> Result<Screenshot, String> {
        self.draw_other(scene);
        self.draw_main_portals(scene);
        self.capture_with(|g, enc, tex| g.encode(enc, tex, scene, ui))
    }

    fn capture_with(&mut self, draw: impl FnOnce(&mut Self, &mut wgpu::CommandEncoder, &wgpu::Texture)) -> Result<Screenshot, String> {
        let (w, h) = self.size();
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("screenshot"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.config.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
            view_formats: &self.config.view_formats,
            texture_binding_view_dimension: None,
        });
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("screenshot") });
        draw(self, &mut enc, &tex);
        let rgba = tmf_render::read_back(&self.device, &self.queue, enc, &tex, self.config.format)?;
        Ok(Screenshot { width: w, height: h, rgba })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::PresentMode::{Fifo, Immediate, Mailbox};

    #[test]
    fn graphics_options_map_one_to_one_and_default_to_the_highest_level() {
        use tmf_render::QualityLevel as L;
        let g = tmf_ui::settings::Graphics::default();
        assert_eq!(render_quality(&g), tmf_render::RenderQuality::default());
        let mut g = g;
        g.shadows = tmf_ui::settings::Quality::Off;
        g.shader_quality = tmf_ui::settings::Quality::Low;
        g.detail = tmf_ui::settings::Quality::Medium;
        g.water_geometry = false;
        g.high_quality_trees = false;
        g.dynamic_colors = false;
        let q = render_quality(&g);
        assert_eq!((q.shadows, q.shader_quality, q.detail), (L::Off, L::Low, L::Medium));
        assert!(!q.water_geometry && !q.high_quality_trees && !q.dynamic_colors);
    }

    #[test]
    fn compare_line_is_cut_at_the_frames_edges() {
        let c = |x| Compare { x, t: 2, swap: false };
        assert_eq!(line_columns(c(50), 100), Some((0, 46, 8)));
        assert_eq!(line_columns(c(1), 100), Some((3, 0, 5)));
        assert_eq!(line_columns(c(99), 100), Some((0, 95, 5)));
        assert_eq!(line_columns(c(-4), 100), None);
        assert_eq!(line_columns(c(500), 100), None);
    }

    #[test]
    fn present_mode_preference() {
        assert_eq!(pick_present_mode(&[Fifo, Mailbox, Immediate], false), Immediate);
        assert_eq!(pick_present_mode(&[Fifo, Mailbox], false), Mailbox);
        assert_eq!(pick_present_mode(&[Fifo], false), Fifo);
        assert_eq!(pick_present_mode(&[Fifo, Immediate], true), Fifo);
    }

    #[test]
    fn msaa_levels_keep_off_and_only_supported_counts() {
        assert_eq!(msaa_levels(|_| true), vec![1, 2, 4, 8]);
        assert_eq!(msaa_levels(|s| s == 4), vec![1, 4]);
        assert_eq!(msaa_levels(|_| false), vec![1]);
    }
}
