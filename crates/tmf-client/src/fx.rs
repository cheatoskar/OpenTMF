//! Car particle effects in the race: feeds `tmf-fx` from the simulation snapshots and hands its
//! billboards and ribbons to the scene renderer.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use tmf_fx::{
    Blend, EmitterTable, FxCamera, FxModels, FxTexture, Quality, VehicleFx, VehicleInput, VehicleStruct, WheelInput,
};
use tmf_render::{Camera, ParticleBatch, ParticleBlend, ParticleTextureId, RibbonBatch, SceneRenderer};
use tmf_scene::{CarModel, CarWheel, SimSnapshot, WheelState};

use crate::modes::items::fx::Puffs;

/// Asphalt, for the fallback without surface data.
const FALLBACK_SURFACE: u16 = 16;
/// Fallback skid detection: sideways speed (m/s) above which a wheel on the ground slides.
const FALLBACK_SLIDE_SPEED: f32 = 4.0;

/// Stadium car wheel centres and radius when the car model is not at hand.
const FALLBACK_WHEELS: [CarWheel; 4] = [
    CarWheel { pivot: [0.863, 0.35, 1.782], radius: 0.35, front: true },
    CarWheel { pivot: [-0.863, 0.35, 1.782], radius: 0.35, front: true },
    CarWheel { pivot: [-0.885, 0.35, -1.206], radius: 0.35, front: false },
    CarWheel { pivot: [0.885, 0.35, -1.206], radius: 0.35, front: false },
];

pub struct ClientFx {
    fx: VehicleFx,
    light_names: Vec<String>,
    wheels: [CarWheel; 4],
    last_tick: Option<u64>,
    respawns: u32,
    /// Times (ms) of the two last observed ticks, for the interpolated draw time.
    prev_ms: f64,
    curr_ms: f64,
    textures: HashMap<FxTexture, ParticleTextureId>,
    preloaded: bool,
    /// Light-trail emitters run. The game turns them on only for the MediaTracker `Trails` block
    /// and the Stunts master jump; the mood's `IsNight` only scales the headlight
    /// glows, so a race starts with them off.
    pub lights_on: bool,
    /// Whether the emitter table came from the game file (else the built-in copy).
    pub from_file: bool,
    /// What [`ClientFx::sibling`] builds further cars' effects from without reading the packs again.
    source: Arc<(FxModels, EmitterTable, Quality)>,
}

impl ClientFx {
    /// `environment`: the collection name as in the mood (`Stadium`, `Alpine`, `Bay`, …).
    pub fn new(
        packs: &tmf_pak::PackSet,
        environment: &str,
        car: Option<&CarModel>,
        quality: Quality,
    ) -> Result<ClientFx, String> {
        let vehicle = VehicleStruct::for_environment(environment);
        let (table, err) = EmitterTable::load_or_stand_in(packs, vehicle);
        if let Some(e) = err {
            eprintln!("Particles: {} unreadable ({e}), built-in table", vehicle.path());
        }
        let models = FxModels::load(packs, &table, quality);
        for (p, e) in &models.errors {
            eprintln!("Partikel: {p}: {e}");
        }
        let fx = VehicleFx::new(&models, &table, quality, 0x7f4a_7c15);
        let mut out = ClientFx {
            fx,
            light_names: table.lights.clone(),
            wheels: FALLBACK_WHEELS,
            last_tick: None,
            respawns: 0,
            prev_ms: 0.0,
            curr_ms: 0.0,
            textures: HashMap::new(),
            preloaded: false,
            lights_on: false,
            from_file: table.from_file,
            source: Arc::new((models, table, quality)),
        };
        if let Some(car) = car {
            out.set_car(car);
        }
        Ok(out)
    }

    /// The same effects for another car (split screen): own particles and state, shared models and textures.
    pub fn sibling(&self, seed: u64, car: Option<&CarModel>) -> ClientFx {
        let (models, table, quality) = &*self.source;
        let mut out = ClientFx {
            fx: VehicleFx::new(models, table, *quality, seed),
            light_names: self.light_names.clone(),
            wheels: self.wheels,
            last_tick: None,
            respawns: 0,
            prev_ms: 0.0,
            curr_ms: 0.0,
            textures: self.textures.clone(),
            preloaded: self.preloaded,
            lights_on: self.lights_on,
            from_file: self.from_file,
            source: self.source.clone(),
        };
        out.fx.light_positions.clone_from(&self.fx.light_positions);
        if let Some(car) = car {
            out.set_car(car);
        }
        out
    }

    pub fn set_car(&mut self, car: &CarModel) {
        self.wheels = car.wheels;
        let lights: Vec<[f32; 3]> = self
            .light_names
            .iter()
            .filter_map(|name| {
                car.parts
                    .iter()
                    .find(|p| p.wheel.is_none() && p.name.split('/').next() == Some(name.as_str()))
                    .map(|p| [p.transform[3][0], p.transform[3][1], p.transform[3][2]])
            })
            .collect();
        if lights.len() == self.light_names.len() && !lights.is_empty() {
            self.fx.light_positions = lights;
        }
    }

    pub fn reset(&mut self) {
        self.fx.reset();
        self.last_tick = None;
    }

    /// Feed a snapshot; call for `view.prev` and `view.curr` whenever the view has new ones
    /// (ticks already seen are skipped, a tick going back or a respawn clears the effects).
    /// `ground` is `Simulation::wheel_ground` of the same tick; `None` falls back to a guess.
    pub fn observe(&mut self, snap: &SimSnapshot, wheels: Option<&[WheelState; 4]>, ground: Option<&[(u16, bool); 4]>) {
        if self.last_tick.is_some_and(|t| snap.tick < t) || snap.respawn_count != self.respawns {
            self.fx.reset();
            self.last_tick = None;
            self.respawns = snap.respawn_count;
        }
        if self.last_tick.is_some_and(|t| snap.tick <= t) {
            return;
        }
        let car = &snap.car;
        let rot = glam::Quat::from_array(car.rotation);
        let pos = glam::Vec3::from_array(car.position);
        let vel = glam::Vec3::from_array(car.linear_velocity);
        let side = rot * glam::Vec3::X;
        let guess_slide = vel.dot(side).abs() > FALLBACK_SLIDE_SPEED;
        let mut car_sliding = false;
        let wheel_inputs: [WheelInput; 4] = std::array::from_fn(|i| {
            let w = self.wheels[i];
            let susp = wheels.map_or(0.0, |s| s[i].suspension);
            let local = glam::Vec3::from_array(w.pivot) + glam::Vec3::Y * (susp - w.radius);
            let contact = car.wheel_contact[i];
            let (surface, sliding) = match ground {
                Some(g) => g[i],
                None => (FALLBACK_SURFACE, guess_slide),
            };
            car_sliding |= contact && sliding;
            WheelInput { contact_pos: (pos + rot * local).to_array(), contact, surface, sliding }
        });
        let time_ms = (snap.tick * 10) as i64;
        self.fx.update(&VehicleInput {
            time_ms,
            position: car.position,
            rotation: car.rotation,
            velocity: car.linear_velocity,
            wheels: wheel_inputs,
            sliding: car_sliding,
            lights_on: self.lights_on,
        });
        self.prev_ms = if self.last_tick.is_some() { self.curr_ms } else { time_ms as f64 };
        self.curr_ms = time_ms as f64;
        self.last_tick = Some(snap.tick);
    }

    /// Uploads the textures of every effect (call after the track's scene is loaded: the renderer
    /// reads them through its texture source), so no effect stalls a frame later. Textures already
    /// uploaded to this renderer in an earlier race are reused. [`draw`](Self::draw) does it too.
    pub fn preload(&mut self, renderer: &mut SceneRenderer) {
        self.preloaded = true;
        let all: Vec<FxTexture> = self.fx.system().textures().cloned().collect();
        for t in &all {
            self.texture(renderer, t);
        }
    }

    /// Hands this frame's particles to the renderer; `alpha` is `SimView::alpha`.
    pub fn draw(&mut self, renderer: &mut SceneRenderer, camera: &Camera, alpha: f32, items: Option<&Puffs>) {
        ClientFx::draw_all(&mut [(self, alpha)], renderer, camera, items);
    }

    /// [`ClientFx::draw`] for several cars at once (split screen: every player's effects in every view), each with
    /// the `alpha` of its own simulation view. The renderer takes one list per frame, so they are handed over together.
    /// `items`: what the items of a race add.
    pub fn draw_all(cars: &mut [(&mut ClientFx, f32)], renderer: &mut SceneRenderer, camera: &Camera, items: Option<&Puffs>) {
        let inv = camera.view.inverse();
        let forward = (-inv.z_axis.truncate()).normalize_or_zero();
        let fx_cam = FxCamera::looking(camera.position.to_array(), forward.to_array());
        let mut frames = Vec::with_capacity(cars.len());
        let (mut rib_ids, mut bb_ids) = (Vec::new(), Vec::new());
        for (car, alpha) in cars.iter_mut() {
            if !car.preloaded {
                car.preload(renderer);
            }
            let time = car.prev_ms + f64::from(alpha.clamp(0.0, 1.0)) * (car.curr_ms - car.prev_ms);
            let frame = car.fx.frame(time, &fx_cam);
            rib_ids.extend(frame.ribbons.iter().map(|r| car.texture(renderer, &r.texture)));
            bb_ids.extend(frame.billboards.iter().map(|b| car.texture(renderer, &b.texture)));
            frames.push(frame);
        }
        let items = items.filter(|p| !p.is_empty()).and_then(|p| match uploaded(renderer, "kart", |r| r.add_particle_texture(crate::modes::items::fx::picture())) {
            Ok(id) => Some((p, p.seen(camera.position), id)),
            Err(e) => {
                eprintln!("Particles of the items: {e}");
                None
            }
        });
        let ribbons: Vec<RibbonBatch> = frames
            .iter()
            .flat_map(|f| &f.ribbons)
            .zip(&rib_ids)
            .map(|(r, &texture)| RibbonBatch { texture, blend: blend(r.blend), vertices: bytemuck::cast_slice(&r.vertices) })
            .chain(items.iter().flat_map(|(p, ..)| p.ribbons()))
            .collect();
        let billboards: Vec<ParticleBatch> = frames
            .iter()
            .flat_map(|f| &f.billboards)
            .zip(&bb_ids)
            .map(|(b, &texture)| ParticleBatch {
                texture,
                blend: blend(b.blend),
                particles: bytemuck::cast_slice(&b.billboards),
            })
            .chain(items.iter().flat_map(|(_, seen, id)| seen.batches(*id)))
            .collect();
        renderer.set_ribbons(&ribbons);
        renderer.set_particles(&billboards);
        drop((ribbons, billboards));
        for ((car, _), frame) in cars.iter().zip(frames) {
            car.fx.recycle(frame);
        }
    }

    /// Clears what the renderer holds (menu, pause screens without a race).
    pub fn clear(renderer: &mut SceneRenderer) {
        renderer.set_ribbons(&[]);
        renderer.set_particles(&[]);
    }

    fn texture(&mut self, renderer: &mut SceneRenderer, t: &FxTexture) -> ParticleTextureId {
        if let Some(id) = self.textures.get(t) {
            return *id;
        }
        let id = match &t.texture {
            Some(path) => uploaded(renderer, path, |r| r.load_particle_texture(path)).unwrap_or_else(|e| {
                eprintln!("Partikeltextur {path}: {e}");
                ParticleTextureId::WHITE
            }),
            None => ParticleTextureId::WHITE,
        };
        self.textures.insert(t.clone(), id);
        id
    }
}

/// Particle textures uploaded so far, by game path. The renderer keeps them for its lifetime
/// (scene changes included), so every race after the first reuses them instead of uploading
/// copies. Tied to one renderer: its device and address.
#[derive(Default)]
struct Uploaded {
    owner: Option<(wgpu::Device, usize)>,
    ids: HashMap<String, ParticleTextureId>,
}

static UPLOADED: LazyLock<Mutex<Uploaded>> = LazyLock::new(Mutex::default);

fn uploaded(renderer: &mut SceneRenderer, path: &str, load: impl FnOnce(&mut SceneRenderer) -> Result<ParticleTextureId, String>) -> Result<ParticleTextureId, String> {
    let mut cache = UPLOADED.lock().unwrap_or_else(|e| e.into_inner());
    let owner = (renderer.device().clone(), renderer as *const SceneRenderer as usize);
    if cache.owner.as_ref() != Some(&owner) {
        *cache = Uploaded { owner: Some(owner), ids: HashMap::new() };
    }
    if let Some(&id) = cache.ids.get(path) {
        return Ok(id);
    }
    let id = load(renderer)?;
    cache.ids.insert(path.to_owned(), id);
    Ok(id)
}

fn blend(b: Blend) -> ParticleBlend {
    match b {
        Blend::Alpha => ParticleBlend::Alpha,
        Blend::Additive => ParticleBlend::Additive,
    }
}
