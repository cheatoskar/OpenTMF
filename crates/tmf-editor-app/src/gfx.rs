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
    /// The same, see-through.
    pub glass: DynamicMeshId,
    /// Additive unit square: faces and lines of the cursor box.
    pub quad: DynamicMeshId,
    /// Direction arrow of the test mode.
    pub arrow: DynamicMeshId,
    pub car: Option<CarHandle>,
    /// Its coarser levels, once a crowd needs them.
    pub coarse_cars: Option<Vec<CarHandle>>,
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
    pub post_fx: bool,
    pub improved: bool,
}

impl RenderOptions {
    fn settings(&self) -> tmf_render::Settings {
        tmf_render::Settings { msaa: self.msaa.max(1), anisotropy: self.anisotropy.max(1), post_fx: self.post_fx, ..Default::default() }
    }

    fn apply(&self, scene: &mut SceneRenderer) {
        scene.set_quality(self.quality);
        // Prepared in the background; `look_frame` changes over.
        scene.request_improved(if self.improved { tmf_render::IMPROVED_ALL } else { 0 });
    }
}

pub struct Gfx {
    presenter: Option<Presenter>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    format: wgpu::TextureFormat,
    size: (u32, u32),
    pub scene: SceneRenderer,
    /// Goes up when the dynamic meshes are taken away for a new scene.
    pub mesh_round: u32,
    pub overlay: Overlay,
    pub helpers: Helpers,
    pub adapter_info: String,
    /// Number of scene loads (each drops the dynamic meshes).
    pub loads: u64,
    /// The scene makes the pictures of a video: the window shows only the interface.
    pub hold: bool,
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
        let format = tmf_render::surface_format(&caps.formats).ok_or("surface without format")?;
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
        o.apply(&mut scene);
        scene.resize(config.width, config.height);
        let mut overlay = Overlay::new(&device, &queue, format);
        overlay.resize(config.width, config.height);
        scene.load_scene(&empty_scene(), Arc::new(tmf_render::NoTextures));
        let helpers = add_helpers(&mut scene, grid, tmf_editor::map::BASE_GROUND_Y, None);
        let size = (config.width, config.height);
        let presenter = Some(Presenter { window, surface, config });
        Ok(Gfx { presenter, device, queue, format, size, scene, overlay, helpers, adapter_info, loads: 0, mesh_round: 0, hold: false })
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
        o.apply(&mut scene);
        scene.resize(size.0, size.1);
        let mut overlay = Overlay::new(&device, &queue, format);
        overlay.resize(size.0, size.1);
        scene.load_scene(&empty_scene(), Arc::new(tmf_render::NoTextures));
        let helpers = add_helpers(&mut scene, grid, tmf_editor::map::BASE_GROUND_Y, None);
        let adapter_info = adapter.map_or_else(|| "host".to_string(), |a| a.get_info().name);
        Gfx { presenter: None, device, queue, format, size, scene, overlay, helpers, adapter_info, loads: 0, mesh_round: 0, hold: false }
    }

    pub(crate) fn device(&self) -> (&wgpu::Device, &wgpu::Queue, wgpu::TextureFormat) {
        (&self.device, &self.queue, self.format)
    }

    /// The scene is the window's again.
    pub(crate) fn release_scene(&mut self) {
        self.hold = false;
        self.scene.set_time(None);
        self.scene.resize(self.size.0, self.size.1);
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
        if !self.hold {
            self.scene.resize(w, h);
        }
        self.overlay.resize(w, h);
    }

    /// `whole`: the scene `extras` belongs to, of which `scene` may be a part.
    #[allow(clippy::too_many_arguments)]
    pub fn load_scene(
        &mut self,
        scene: &RenderScene,
        whole: &RenderScene,
        extras: Option<&RenderSceneExtras>,
        mood: Option<&tmf_mood::MoodParams>,
        textures: Arc<dyn tmf_render::TextureSource>,
        car: Option<&CarModel>,
        grid: &tmf_editor::catalog::Grid,
        ground_y: i32,
    ) {
        self.load_scene_lit(scene, whole, extras, mood, textures, car, grid, ground_y, None);
    }

    /// [`Gfx::load_scene`] with a baked lightmap (the editor's "Compute shadows"); returns the renderer's complaint, if any.
    #[allow(clippy::too_many_arguments)]
    pub fn load_scene_lit(
        &mut self,
        scene: &RenderScene,
        whole: &RenderScene,
        extras: Option<&RenderSceneExtras>,
        mood: Option<&tmf_mood::MoodParams>,
        textures: Arc<dyn tmf_render::TextureSource>,
        car: Option<&CarModel>,
        grid: &tmf_editor::catalog::Grid,
        ground_y: i32,
        lightmap: Option<(&tmf_render::SceneExtras, &tmf_render::LightmapData)>,
    ) -> Option<String> {
        self.scene.clear_dynamic_meshes();
        self.mesh_round += 1;
        if let Some(e) = extras {
            if e.mesh_uv_sets.iter().any(|s| !s.is_empty()) {
                self.scene.set_mesh_uv_sets(e.mesh_uv_sets.clone());
            } else {
                self.scene.set_texture_uv1(e.mesh_uv1.clone());
            }
            self.scene.set_sprites(e.sprites.clone());
            self.scene.set_instance_blocks(backdrop_marks(scene, whole, e));
        }
        // As the race does (`tmf-client` `Gfx::load_track`): the lamps' light and their halos.
        let lamps = extras.map(|e| shown_corpora(whole, e));
        let solid = |p: &str| textures.solid_lights(p);
        let lights = lamps.as_ref().map(|e| tmf_render::blocklight::place(whole, e, &solid).0).unwrap_or_default();
        let free = free_light(scene, mood, &lights);
        self.scene.set_block_lights(lights);
        self.scene.set_block_flares(lamps.as_ref().map(|e| tmf_render::blocklight::place_flares(whole, e, &solid)).unwrap_or_default());
        self.scene.set_mood(mood);
        let mut error = None;
        match lightmap {
            Some((lm_extras, data)) => {
                self.scene.load_scene_with(scene, textures, lm_extras);
                error = self.scene.set_lightmap(Some(data)).err().map(|e| e.to_string());
            }
            None => self.scene.load_scene_with(scene, textures, &tmf_render::SceneExtras::default()),
        }
        self.scene.set_free_light(free);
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
        self.helpers.coarse_cars = None;
    }

    pub fn load_coarse_cars(&mut self, car: &CarModel) {
        if self.helpers.coarse_cars.is_none() {
            self.helpers.coarse_cars = Some(self.scene.add_coarse_car(car));
        }
    }

    /// An editor of its own draws in [`Gfx::render`], an embedded one in [`Gfx::draw`].
    pub fn has_window(&self) -> bool {
        self.presenter.is_some()
    }

    fn encode(&mut self, enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, cam: &Camera, dynamic: &[DynamicObject]) {
        if self.hold {
            clear(enc, view);
        } else {
            self.scene.look_frame();
            self.scene.render(enc, view, cam, dynamic);
        }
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

    /// Like [`Gfx::capture`] but without the interface; `over` draws over the scene.
    pub fn capture_scene(&mut self, cam: &Camera, dynamic: &[DynamicObject], over: Option<&mut tmf_render::video::Over>) -> Result<Screenshot, String> {
        self.capture_with(|g, enc, view| {
            g.scene.render(enc, view, cam, dynamic);
            if let Some(over) = over {
                over(enc, view);
            }
        })
    }

    /// Renders the same frame into an own texture and reads it back (never the desktop).
    pub fn capture(&mut self, cam: &Camera, dynamic: &[DynamicObject]) -> Result<Screenshot, String> {
        self.capture_with(|g, enc, view| g.encode(enc, view, cam, dynamic))
    }

    fn capture_with(&mut self, draw: impl FnOnce(&mut Gfx, &mut wgpu::CommandEncoder, &wgpu::TextureView)) -> Result<Screenshot, String> {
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
        draw(self, &mut enc, &view);
        let rgba = tmf_render::read_back(&self.device, &self.queue, enc, &tex, self.format)?;
        Ok(Screenshot { width: w, height: h, rgba })
    }
}

fn clear(enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
    enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("editor-black"),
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
    });
}

/// `tmf_render::backdrop_marks` for `scene`, whose instances are those of `whole` in the same order with some left out.
fn backdrop_marks(scene: &RenderScene, whole: &RenderScene, e: &RenderSceneExtras) -> Vec<u32> {
    let mut all = whole.instances.iter().zip(tmf_render::backdrop_marks(e));
    let same = |a: &tmf_scene::Instance, b: &tmf_scene::Instance| a.mesh == b.mesh && a.material == b.material && a.transform == b.transform;
    scene.instances.iter().map(|i| all.find(|(w, _)| same(w, i)).map_or(0, |(_, m)| m)).collect()
}

/// The corpora of the instances that are drawn: the start put in for the lighting is hidden and has no lamps.
fn shown_corpora(scene: &RenderScene, e: &RenderSceneExtras) -> RenderSceneExtras {
    let shown = |(i, c): (usize, &Option<u32>)| c.filter(|_| scene.instances.get(i).is_some_and(|i| i.visible));
    RenderSceneExtras { corpora: e.corpora.clone(), instance_corpus: e.instance_corpus.iter().enumerate().map(shown).collect(), ..Default::default() }
}

/// The original shows a track without computed shadows in the light of its lightmap, only without the shadows.
#[cfg(feature = "fv")]
fn free_light(scene: &RenderScene, mood: Option<&tmf_mood::MoodParams>, lights: &[tmf_render::blocklight::BlockLight]) -> Option<tmf_render::FreeLight> {
    let mood = mood?;
    let paths = scene.materials.iter().map(|m| m.source_path.as_str());
    let f = tmf_lightmap::FreeLight::new(&mood.environment, &format!("{:?}", mood.mood), paths)?;
    let [x, y, _, w] = mood.lightmap_scale_ad_trans_da.value;
    Some(tmf_render::FreeLight {
        encoding: if f.sky_and_sun {
            tmf_render::LightmapEncoding::AmbientSun { amb_min: w, amb_max: x + w, dir_scale: y }
        } else {
            tmf_render::LightmapEncoding::Rgb { scale: 1.0 }
        },
        sun_cosine: f.sun_cosine,
        general: f.general,
        lamp_gain: lights.iter().map(|l| f.lamp_gain(l.radius)).collect(),
        materials: f.materials,
    })
}

#[cfg(not(feature = "fv"))]
fn free_light(_: &RenderScene, _: Option<&tmf_mood::MoodParams>, _: &[tmf_render::blocklight::BlockLight]) -> Option<tmf_render::FreeLight> {
    None
}

fn plain_arrow() -> DynamicMaterial {
    DynamicMaterial { class: MaterialClass::Opaque, color: [1.0; 4], texture: None }
}

fn add_helpers(scene: &mut SceneRenderer, grid: &tmf_editor::catalog::Grid, ground_y: i32, car: Option<&CarModel>) -> Helpers {
    let plain = DynamicMaterial { class: MaterialClass::Opaque, color: [1.0; 4], texture: None };
    let g = view::ground_grid(grid, ground_y);
    let grid_id = scene.add_dynamic_mesh(&g, plain.clone());
    let cube = scene.add_dynamic_mesh(&view::unit_cube(), plain);
    let glass = scene.add_dynamic_mesh(&view::unit_cube(), DynamicMaterial { class: MaterialClass::AlphaBlend, color: [1.0; 4], texture: None });
    let quad = scene.add_dynamic_mesh(&view::unit_quad(), DynamicMaterial { class: MaterialClass::Additive, color: [1.0; 4], texture: None });
    // SArrowParam(colour, no iso, cell size, 0.2, 0.8, 0.2) scaled by ArrowSetTopo: tip at the cell size, head radius
    // 0.2, shaft to 0.8 and shaft radius 0.2 x 0.2 of it.
    let s = grid.square_size;
    let arrow = scene.add_dynamic_mesh(&view::arrow_mesh(s, s * 0.2 * 0.2, s * 0.8, s * 0.2), plain_arrow());
    let car = car.map(|m| scene.add_car_model(m)).filter(|h| h.part_count() > 0);
    Helpers { grid: grid_id, cube, glass, quad, arrow, car, coarse_cars: None }
}

#[cfg(all(test, feature = "fv"))]
mod tests {
    use super::*;

    /// The empty stadium of a new track brings the lights and halos of its masts and roofs, and the hidden start none.
    #[test]
    #[ignore = "needs the game packs and the ForeverValidator DLL"]
    fn the_empty_stadium_has_its_lamps() {
        use tmf_render::TextureSource;
        let packs = tmf_paths::find_packs(None).expect("packs");
        let cat = tmf_editor::BlockCatalog::load(&tmf_pak::PackSet::open(&packs).unwrap(), Some("Stadium")).unwrap();
        let start = crate::blockmesh::start_block(&cat);
        let (scene, extras) = crate::blockmesh::probe_scene(&packs, "Stadium", false, &[], start.as_ref()).unwrap();
        let (src, e) = (tmf_render::pak::PakTextureSource::open(&packs).unwrap(), shown_corpora(&scene, &extras.unwrap()));
        let flares = tmf_render::blocklight::place_flares(&scene, &e, &|p| src.solid_lights(p));
        let lights = tmf_render::blocklight::place(&scene, &e, &|p| src.solid_lights(p)).0;
        for mood in ["Night", "Sunset"] {
            let f = tmf_lightmap::FreeLight::new("Stadium", mood, ["StadiumGrass.Material.Gbx"]).unwrap();
            let rows = f.materials[0].unwrap();
            for at in [[512.0, 9.0, 512.0], [512.0, 9.0, 100.0], [100.0, 9.0, 100.0]] {
                let mut lamps = [0.0f32; 3];
                for l in &lights {
                    let b = tmf_lightmap::BakeLight {
                        pos: l.pos.to_array(),
                        dir: l.dir.to_array(),
                        color: l.diffuse,
                        radius: l.radius,
                        cos_inner: l.cos_inner,
                        cos_outer: l.cos_outer,
                        source_size: l.source_size,
                    };
                    let c = b.unshadowed(at, [0.0, 1.0, 0.0]).0;
                    (0..3).for_each(|k| lamps[k] += c[k] * f.lamp_gain(l.radius));
                }
                let texel: [f32; 3] = std::array::from_fn(|k| rows[0][k] + rows[1][k] + rows[2][k] * 0.6 + rows[3][k] * lamps[k]);
                println!("{mood}: lamps {lamps:.3?}, grass texel {texel:.3?} at {at:?}");
                assert!(texel.iter().all(|v| *v > 0.3), "open grass is bright without computed shadows");
            }
        }
        let mut by_texture = std::collections::BTreeMap::new();
        for f in &flares {
            *by_texture.entry((f.texture.clone(), f.night_only)).or_insert(0) += 1;
        }
        println!("{} lights, {} halos: {by_texture:?}", lights.len(), flares.len());
        assert!(!lights.is_empty() && flares.iter().any(|f| f.night_only));
    }
}
