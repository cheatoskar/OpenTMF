//! GPU side: window surface, tmf-render's `SceneRenderer` for the map, helper meshes and car, the
//! egui overlay on top. Structure follows tmf-client's `gfx.rs`.

use std::sync::Arc;

use glam::Mat4;
use tmf_render::{Camera, CarHandle, DynamicMaterial, DynamicMeshId, DynamicObject, MaterialClass, SceneRenderer};
use tmf_scene::{CarModel, Instance, Material, Mesh, RenderLayer, RenderScene, RenderSceneExtras, Vertex};
use winit::window::Window;

use crate::ui::Overlay;
use crate::view;

/// Helper meshes, re-added after every scene load (loading drops dynamic meshes).
pub struct Helpers {
    pub grid: DynamicMeshId,
    pub cube: DynamicMeshId,
    /// Additive unit square: faces and lines of the cursor box.
    pub quad: DynamicMeshId,
    /// Direction arrow of the test mode.
    pub arrow: DynamicMeshId,
    pub car: Option<CarHandle>,
}

/// Window surface of the standalone editor; an embedded editor draws into the host's target instead.
struct Presenter {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
}

/// The renderer can show a replaced car skin.
pub const CAR_SKIN_PREVIEW: bool = true;

/// What the client's graphics options decide; the editor view renders like the game view.
#[derive(Clone, Copy)]
pub struct RenderOptions {
    pub msaa: u32,
    pub anisotropy: u16,
    pub quality: tmf_render::RenderQuality,
}

impl RenderOptions {
    fn settings(&self) -> tmf_render::Settings {
        tmf_render::Settings { msaa: self.msaa.max(1), anisotropy: self.anisotropy.max(1), ..Default::default() }
    }
}

pub struct Gfx {
    presenter: Option<Presenter>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    format: wgpu::TextureFormat,
    size: (u32, u32),
    pub scene: SceneRenderer,
    pub overlay: Overlay,
    pub helpers: Helpers,
    pub adapter_info: String,
    /// Number of scene loads (each drops the dynamic meshes).
    pub loads: u64,
}

pub struct Screenshot {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Placeholder until the first FV scene: one degenerate triangle far below the map.
fn empty_scene() -> RenderScene {
    let v = Vertex { position: [0.0, -1000.0, 0.0], normal: [0.0, 1.0, 0.0], color: [1.0; 4], uv0: [0.0; 2] };
    RenderScene {
        map_name: String::new(),
        meshes: vec![Mesh { vertices: vec![v; 3], indices: vec![0, 1, 2] }],
        materials: vec![Material::default()],
        instances: vec![Instance {
            mesh: 0,
            material: 0,
            transform: Mat4::IDENTITY.to_cols_array_2d(),
            layer: RenderLayer::World,
            visible: true,
            lod_level: 0,
            lod_far_distance: 0.0,
        }],
    }
}

impl Gfx {
    pub fn new(window: Arc<Window>, vsync: bool, o: RenderOptions, grid: &tmf_editor::catalog::Grid) -> Result<Gfx, String> {
        let size = window.inner_size();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN | wgpu::Backends::DX12 | wgpu::Backends::METAL,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let surface = instance.create_surface(window.clone()).map_err(|e| format!("surface: {e}"))?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: Some(&surface),
            apply_limit_buckets: false,
        }))
        .map_err(|e| format!("no graphics adapter: {e}"))?;
        let info = adapter.get_info();
        let adapter_info = format!("{} ({:?})", info.name, info.backend);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("tmf-editor-device"),
            required_features: tmf_render::wanted_features(&adapter),
            required_limits: tmf_render::wanted_limits(&adapter),
            ..Default::default()
        }))
        .map_err(|e| format!("device: {e}"))?;
        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| *f != f.remove_srgb_suffix())
            .or_else(|| caps.formats.first().copied())
            .ok_or("surface without format")?;
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .ok_or("surface not configurable")?;
        config.format = format;
        config.usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
        config.present_mode = if vsync {
            wgpu::PresentMode::Fifo
        } else {
            [wgpu::PresentMode::Immediate, wgpu::PresentMode::Mailbox]
                .into_iter()
                .find(|m| caps.present_modes.contains(m))
                .unwrap_or(wgpu::PresentMode::Fifo)
        };
        surface.configure(&device, &config);
        let mut scene = SceneRenderer::new(&device, &queue, format, o.settings(), Some(&adapter));
        scene.set_quality(o.quality);
        scene.resize(config.width, config.height);
        let mut overlay = Overlay::new(&device, &queue, format);
        overlay.resize(config.width, config.height);
        scene.load_scene(&empty_scene(), Arc::new(tmf_render::NoTextures));
        let helpers = add_helpers(&mut scene, grid, tmf_editor::map::BASE_GROUND_Y, None);
        let size = (config.width, config.height);
        let presenter = Some(Presenter { window, surface, config });
        Ok(Gfx { presenter, device, queue, format, size, scene, overlay, helpers, adapter_info, loads: 0 })
    }

    /// Editor inside a host's window: renders into the host's colour target (see [`Gfx::draw`]).
    pub fn external(
        device: wgpu::Device,
        queue: wgpu::Queue,
        format: wgpu::TextureFormat,
        size: (u32, u32),
        o: RenderOptions,
        adapter: Option<&wgpu::Adapter>,
        grid: &tmf_editor::catalog::Grid,
    ) -> Gfx {
        let mut scene = SceneRenderer::new(&device, &queue, format, o.settings(), adapter);
        scene.set_quality(o.quality);
        scene.resize(size.0, size.1);
        let mut overlay = Overlay::new(&device, &queue, format);
        overlay.resize(size.0, size.1);
        scene.load_scene(&empty_scene(), Arc::new(tmf_render::NoTextures));
        let helpers = add_helpers(&mut scene, grid, tmf_editor::map::BASE_GROUND_Y, None);
        let adapter_info = adapter.map_or_else(|| "host".to_string(), |a| a.get_info().name);
        Gfx { presenter: None, device, queue, format, size, scene, overlay, helpers, adapter_info, loads: 0 }
    }

    pub fn window(&self) -> Option<&Window> {
        self.presenter.as_ref().map(|p| p.window.as_ref())
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn aspect(&self) -> f32 {
        self.size.0 as f32 / self.size.1.max(1) as f32
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        if w == 0 || h == 0 {
            return;
        }
        self.size = (w, h);
        if let Some(p) = self.presenter.as_mut() {
            p.config.width = w;
            p.config.height = h;
            p.surface.configure(&self.device, &p.config);
        }
        self.scene.resize(w, h);
        self.overlay.resize(w, h);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn load_scene(
        &mut self,
        scene: &RenderScene,
        extras: Option<&RenderSceneExtras>,
        mood: Option<&tmf_mood::MoodParams>,
        textures: Arc<dyn tmf_render::TextureSource>,
        car: Option<&CarModel>,
        grid: &tmf_editor::catalog::Grid,
        ground_y: i32,
    ) {
        self.load_scene_lit(scene, extras, mood, textures, car, grid, ground_y, None);
    }

    /// [`Gfx::load_scene`] with a baked lightmap (the editor's "Compute shadows"); returns the renderer's complaint, if any.
    #[allow(clippy::too_many_arguments)]
    pub fn load_scene_lit(
        &mut self,
        scene: &RenderScene,
        extras: Option<&RenderSceneExtras>,
        mood: Option<&tmf_mood::MoodParams>,
        textures: Arc<dyn tmf_render::TextureSource>,
        car: Option<&CarModel>,
        grid: &tmf_editor::catalog::Grid,
        ground_y: i32,
        lightmap: Option<(&tmf_render::SceneExtras, &tmf_render::LightmapData)>,
    ) -> Option<String> {
        self.scene.clear_dynamic_meshes();
        if let Some(e) = extras {
            if e.mesh_uv_sets.iter().any(|s| !s.is_empty()) {
                self.scene.set_mesh_uv_sets(e.mesh_uv_sets.clone());
            } else {
                self.scene.set_texture_uv1(e.mesh_uv1.clone());
            }
            self.scene.set_sprites(e.sprites.clone());
        }
        self.scene.set_mood(mood);
        let mut error = None;
        match lightmap {
            Some((lm_extras, data)) => {
                self.scene.load_scene_with(scene, textures, lm_extras);
                error = self.scene.set_lightmap(Some(data)).err().map(|e| e.to_string());
            }
            None => self.scene.load_scene_with(scene, textures, &tmf_render::SceneExtras::default()),
        }
        self.helpers = add_helpers(&mut self.scene, grid, ground_y, car);
        self.loads += 1;
        error
    }

    /// Painted skin on the 3D car (`SceneRenderer::set_car_skin`).
    pub fn set_car_skin(&mut self, skin: &tmf_skin::Rgba8) {
        if let Err(e) = self.scene.set_car_skin(skin) {
            eprintln!("painter: set_car_skin: {e}");
        }
    }

    pub fn set_car(&mut self, car: &CarModel) {
        self.helpers.car = Some(self.scene.add_car_model(car)).filter(|h| h.part_count() > 0);
    }

    fn encode(&mut self, enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, cam: &Camera, dynamic: &[DynamicObject]) {
        self.scene.render(enc, view, cam, dynamic);
        self.overlay.render(enc, view);
    }

    /// Draws the scene and the overlay into a target of the host (embedded editor).
    pub fn draw(&mut self, enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, cam: &Camera, dynamic: &[DynamicObject]) {
        self.encode(enc, view, cam, dynamic);
    }

    /// Lets the host draw over the finished frame (touch buttons of a phone).
    pub(crate) fn draw_over(&self, f: crate::touch::PostDraw, enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
        f(&self.device, &self.queue, self.format, enc, view, [self.size.0, self.size.1]);
    }

    /// Returns `false` if the frame was skipped (surface lost, minimised, or no own surface).
    pub fn render(&mut self, cam: &Camera, dynamic: &[DynamicObject]) -> bool {
        let Some(p) = self.presenter.as_ref() else { return false };
        let frame = match p.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) => f,
            wgpu::CurrentSurfaceTexture::Suboptimal(f) => {
                p.surface.configure(&self.device, &p.config);
                f
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                p.surface.configure(&self.device, &p.config);
                return false;
            }
            _ => return false,
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("frame") });
        self.encode(&mut enc, &view, cam, dynamic);
        self.queue.submit(Some(enc.finish()));
        self.queue.present(frame);
        true
    }

    /// Like [`Gfx::capture`] but without the interface (the track's preview picture).
    pub fn capture_scene(&mut self, cam: &Camera, dynamic: &[DynamicObject]) -> Result<Screenshot, String> {
        self.capture_with(cam, dynamic, false)
    }

    /// Renders the same frame into an own texture and reads it back (never the desktop).
    pub fn capture(&mut self, cam: &Camera, dynamic: &[DynamicObject]) -> Result<Screenshot, String> {
        self.capture_with(cam, dynamic, true)
    }

    fn capture_with(&mut self, cam: &Camera, dynamic: &[DynamicObject], overlay: bool) -> Result<Screenshot, String> {
        let (w, h) = self.size();
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("editor-shot"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("editor-shot") });
        if overlay {
            self.encode(&mut enc, &view, cam, dynamic);
        } else {
            self.scene.render(&mut enc, &view, cam, dynamic);
        }
        let rgba = tmf_render::read_back(&self.device, &self.queue, enc, &tex, self.format)?;
        Ok(Screenshot { width: w, height: h, rgba })
    }
}

fn plain_arrow() -> DynamicMaterial {
    DynamicMaterial { class: MaterialClass::Opaque, color: [1.0; 4], texture: None }
}

fn add_helpers(scene: &mut SceneRenderer, grid: &tmf_editor::catalog::Grid, ground_y: i32, car: Option<&CarModel>) -> Helpers {
    let plain = DynamicMaterial { class: MaterialClass::Opaque, color: [1.0; 4], texture: None };
    let g = view::ground_grid(grid, ground_y);
    let grid_id = scene.add_dynamic_mesh(&g, plain.clone());
    let cube = scene.add_dynamic_mesh(&view::unit_cube(), plain);
    let quad = scene.add_dynamic_mesh(&view::unit_quad(), DynamicMaterial { class: MaterialClass::Additive, color: [1.0; 4], texture: None });
    // SArrowParam(colour, no iso, cell size, 0.2, 0.8, 0.2) scaled by ArrowSetTopo: tip at the cell size, head radius
    // 0.2, shaft to 0.8 and shaft radius 0.2 x 0.2 of it.
    let s = grid.square_size;
    let arrow = scene.add_dynamic_mesh(&view::arrow_mesh(s, s * 0.2 * 0.2, s * 0.8, s * 0.2), plain_arrow());
    let car = car.map(|m| scene.add_car_model(m)).filter(|h| h.part_count() > 0);
    Helpers { grid: grid_id, cube, quad, arrow, car }
}
