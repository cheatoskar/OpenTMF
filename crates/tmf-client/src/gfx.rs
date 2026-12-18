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

/// Dynamic meshes of the loaded track. The ghost reuses `car` with a translucent tint.
pub struct TrackGpu {
    pub car: Option<CarHandle>,
    pub sphere: DynamicMeshId,
    /// Cars of the medal ghost slots, uploaded on first use (`crate::skin::ghost_cars`).
    pub ghost_cars: [Option<CarHandle>; 4],
}

/// What to draw below the UI: a loaded track seen from a camera, or the plain menu background.
pub struct SceneView<'a> {
    pub camera: Camera,
    pub dynamic: &'a [DynamicObject],
    /// Entries of `dynamic` that form the own best-run ghost.
    pub ghost_glass: std::ops::Range<usize>,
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
    /// Planet behind the menu pages (`tmf_render::menu_bg`), once its data is loaded.
    pub menu_bg: Option<tmf_render::menu_bg::MenuBackground>,
    /// Draw the planet instead of the plain clear when no track is shown.
    pub menu_bg_on: bool,
    menu_bg_t0: Instant,
    pub has_track: bool,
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
        haze: s.haze,
        spot_shadows: s.spot_shadows,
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
        surface.configure(&device, &config);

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
            menu_bg: None,
            menu_bg_on: false,
            menu_bg_t0: Instant::now(),
            has_track: false,
            blank: false,
            times: PhaseTimes::default(),
            scene_time: Duration::ZERO,
            adapter_info,
            pending: None,
            gpu_log: GpuLog::default(),
            window_px: (size.width.max(1), size.height.max(1)),
            render_res: None,
            render_scaling: true,
        })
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
        self.surface.configure(&self.device, &self.config);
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

    /// GPU time of the scene pass of the frames finished since the last call (`TMF_GPUTIME=1`).
    pub fn take_gpu_timings(&mut self) -> Option<tmf_render::GpuTimings> {
        let t = self.scene.take_gpu_timings().filter(|t| t.frames > 0)?;
        self.gpu_log.push(&t, &self.scene.stats);
        Some(t)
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

    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    pub fn set_vsync(&mut self, vsync: bool) {
        let mode = self.forced_present.unwrap_or_else(|| pick_present_mode(&self.present_modes, vsync));
        if mode != self.config.present_mode {
            self.pending = None;
            self.config.present_mode = mode;
            self.surface.configure(&self.device, &self.config);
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

    /// Improved look (graphics option): all effects or the original look.
    pub fn set_improved(&mut self, on: bool) {
        self.scene.set_improved(if on { tmf_render::IMPROVED_ALL } else { 0 });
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
        self.surface.configure(&self.device, &self.config);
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
        self.scene.clear_dynamic_meshes();
        // Consumed by the next load: set before every track.
        if let Some(e) = extras {
            if e.mesh_uv_sets.iter().any(|s| !s.is_empty()) {
                self.scene.set_mesh_uv_sets(e.mesh_uv_sets.clone());
            } else {
                self.scene.set_texture_uv1(e.mesh_uv1.clone());
            }
            self.scene.set_sprites(e.sprites.clone());
            self.scene.set_linked_solids(e.linked_solids.clone());
        }
        let block_lights = extras.map(|e| tmf_render::blocklight::place(scene, e, &|p| textures.solid_lights(p)).0);
        self.scene.set_block_lights(block_lights.unwrap_or_default());
        let block_flares = extras.map(|e| tmf_render::blocklight::place_flares(scene, e, &|p| textures.solid_lights(p)));
        self.scene.set_block_flares(block_flares.unwrap_or_default());
        // Mood first: the load picks mood textures and night shader variants from it.
        self.scene.set_mood(mood);
        let mut lightmap_error = None;
        match lightmap {
            Some(lm) => {
                self.scene.load_scene_with(scene, textures, &lm.extras);
                lightmap_error = self.scene.set_lightmap(Some(&lm.data)).err();
            }
            None => {
                self.scene.load_scene_with(scene, textures, &tmf_render::SceneExtras::default());
            }
        }
        let sphere = self.scene.add_dynamic_mesh(
            &tmf_render::synth::sphere_mesh(12, 24),
            DynamicMaterial { class: MaterialClass::Opaque, color: [1.0; 4], texture: None },
        );
        let car = car.map(|m| self.scene.add_car_model(m)).filter(|h| h.part_count() > 0);
        self.has_track = true;
        (TrackGpu { car, sphere, ghost_cars: Default::default() }, lightmap_error)
    }

    pub fn unload_track(&mut self) {
        self.has_track = false;
        self.scene.set_media_fx(None);
        self.scene.set_headlight_pose(None);
    }

    fn encode(&mut self, enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, scene: Option<&SceneView>, ui: bool) {
        self.scene_time = Duration::ZERO;
        match scene.filter(|_| self.has_track) {
            Some(s) => {
                let t = Instant::now();
                self.scene.set_ghost_glass(s.ghost_glass.clone());
                self.scene.render(enc, view, &s.camera, s.dynamic);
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
        self.menu.render(enc, view);
        if ui {
            self.ui.render(enc, view);
        }
        #[cfg(target_os = "android")]
        crate::android::render_overlay(&self.device, &self.queue, self.config.format, enc, view, [self.config.width, self.config.height]);
    }

    fn take_surface_texture(&mut self) -> Option<wgpu::SurfaceTexture> {
        match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) => Some(f),
            wgpu::CurrentSurfaceTexture::Suboptimal(f) => {
                self.surface.configure(&self.device, &self.config);
                Some(f)
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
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

    pub fn render(&mut self, scene: Option<&SceneView>, ui: bool) -> FrameResult {
        let t0 = Instant::now();
        let (frame, early) = match self.pending.take() {
            Some((f, took)) => (f, Some(took)),
            None => match self.take_surface_texture() {
                Some(f) => (f, None),
                None => return FrameResult::Skipped,
            },
        };
        let t1 = Instant::now();
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("frame") });
        self.encode(&mut enc, &view, scene, ui);
        let t_rec = Instant::now();
        let commands = enc.finish();
        let t2 = Instant::now();
        self.queue.submit(Some(commands));
        let t3 = Instant::now();
        self.queue.present(frame);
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

    /// One frame of the embedded editor straight into the swap chain (no menu, no tmf-ui).
    pub fn render_editor(&mut self, ed: &mut tmf_editor_app::App) -> FrameResult {
        self.pending = None;
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) => f,
            wgpu::CurrentSurfaceTexture::Suboptimal(f) => {
                self.surface.configure(&self.device, &self.config);
                f
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                return FrameResult::Skipped;
            }
            wgpu::CurrentSurfaceTexture::Timeout
            | wgpu::CurrentSurfaceTexture::Occluded
            | wgpu::CurrentSurfaceTexture::Validation => return FrameResult::Skipped,
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("editor-frame") });
        ed.draw(&mut enc, &view);
        self.queue.submit(Some(enc.finish()));
        self.queue.present(frame);
        FrameResult::Presented
    }

    /// Renders the same frame into an own texture and reads it back; never captures the desktop.
    pub fn capture(&mut self, scene: Option<&SceneView>, ui: bool) -> Result<Screenshot, String> {
        let (w, h) = self.size();
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("screenshot"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.config.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("screenshot") });
        self.encode(&mut enc, &view, scene, ui);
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
