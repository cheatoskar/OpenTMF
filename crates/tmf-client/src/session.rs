//! Loading a track off the render thread (FV opens the packs and the track in 3-4 s), so the window
//! keeps drawing the loading screen.

use crate::ghost::{Ghost, GhostSource};
use crate::sim_factory::{self, OutcomeSlot, TrackRequest};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tmf_audio::AudioEngine;
use tmf_render::{NoTextures, TextureSource};
use tmf_scene::{CarModel, Mode, RenderScene, RenderSceneExtras, Simulation};

use crate::lightmap::TrackLightmap;

pub type SharedTextures = Arc<OnceLock<Arc<dyn TextureSource>>>;

#[derive(Clone, Default)]
pub struct SharedPacks(Arc<(Mutex<Option<Result<Arc<tmf_pak::PackSet>, String>>>, Condvar)>);

impl SharedPacks {
    pub fn get(&self) -> Result<Arc<tmf_pak::PackSet>, String> {
        let (lock, cvar) = &*self.0;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(res) = guard.as_ref() {
                return res.clone();
            }
            guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
    }
}

/// Builds the persistent lightmap index while the menu is up: the first scan of the cache zips costs 10-20 s on a
/// cold disk and would otherwise land in the first track load. A load that starts meanwhile waits on the same
/// index lock instead of scanning again.
pub fn start_lightmap_index(packs: Option<&std::path::Path>) {
    let Some(packs) = packs else { return };
    let game_dir = tmf_paths::game_dir_of(packs);
    let _ = std::thread::Builder::new().name("lightmap-index".into()).spawn(move || {
        let t0 = Instant::now();
        let dirs = tmf_lightmap::default_search_dirs(&game_dir);
        let _ = tmf_lightmap::find_cache_files(&dirs, "", "");
        if load_timing_enabled() {
            println!("[load-timing] start_lightmap_index: {:.1} ms", t0.elapsed().as_secs_f64() * 1e3);
        }
    });
}

/// Opens the `.pak` set once on a background thread so mood, sound and particle effects share it.
pub fn start_packs(packs: Option<PathBuf>) -> SharedPacks {
    let shared = SharedPacks::default();
    let Some(dir) = packs else {
        *shared.0.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(Err("Packs folder not found".into()));
        return shared;
    };
    let out = shared.clone();
    let spawned = std::thread::Builder::new().name("packs".into()).spawn(move || {
        let t0 = Instant::now();
        let res = tmf_pak::PackSet::open(&dir).map(Arc::new).map_err(|e| format!("Paks: {e}"));
        if load_timing_enabled() {
            println!("[load-timing] start_packs (shared PackSet::open): {:.1} ms", t0.elapsed().as_secs_f64() * 1e3);
        }
        let (lock, cvar) = &*out.0;
        *lock.lock().unwrap_or_else(|e| e.into_inner()) = Some(res);
        cvar.notify_all();
    });
    if let Err(e) = spawned {
        let (lock, cvar) = &*shared.0;
        *lock.lock().unwrap_or_else(|e| e.into_inner()) = Some(Err(format!("Packs-Thread: {e}")));
        cvar.notify_all();
    }
    shared
}

pub(crate) fn load_timing_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("TMF_LOAD_TIMING").is_some_and(|v| !v.is_empty() && v != "0"))
}

/// The pack texture source takes seconds (path catalog), so it starts with the program and is shared.
pub fn start_textures(packs: Option<PathBuf>) -> SharedTextures {
    let cell: SharedTextures = Arc::new(OnceLock::new());
    let out = cell.clone();
    std::thread::Builder::new()
        .name("textures".into())
        .spawn(move || {
            let t0 = Instant::now();
            let src: Arc<dyn TextureSource> = match packs {
                #[cfg(feature = "fv")]
                Some(p) => match tmf_render::pak::PakTextureSource::open(&p) {
                    Ok(s) => Arc::new(crate::media::WithMediaFiles::new(Arc::new(s), crate::media::file_roots(&p))),
                    Err(e) => {
                        eprintln!("textures from the paks unavailable: {e}");
                        Arc::new(NoTextures)
                    }
                },
                _ => {
                    let _ = packs;
                    Arc::new(NoTextures)
                }
            };
            if load_timing_enabled() {
                println!("[load-timing] start_textures (PakTextureSource::open): {:.1} ms", t0.elapsed().as_secs_f64() * 1e3);
            }
            let _ = out.set(src);
        })
        .ok();
    cell
}

pub struct LoadRequest {
    pub track: TrackRequest,
    /// Opened by the physics in place of the track (`laps::track_with_laps`).
    pub physics_file: Option<std::path::PathBuf>,
    pub ghost: Option<GhostSource>,
    /// Pack name of the environment for the sounds; `None` = no sound.
    pub sound_env: Option<&'static str>,
    /// Output device name for the race sounds; `None` = default.
    pub sound_device: Option<String>,
    pub textures: SharedTextures,
    pub packs: SharedPacks,
    /// Skin chosen in the garage per vehicle folder (`StadiumCar` -> `GER.zip`); live races only.
    #[cfg_attr(not(feature = "fv"), allow(dead_code))]
    pub skins: std::collections::BTreeMap<String, String>,
    /// Profile option "custom car models" (`EnableCarSkinGeom`): skins may replace the car body.
    #[cfg_attr(not(feature = "fv"), allow(dead_code))]
    pub custom_car_models: bool,
    /// Bake an own lightmap in the background when the track has none ([`crate::bake`]).
    pub bake: bool,
    pub fx_quality: Option<tmf_fx::Quality>,
    /// Split screen: this many more simulations of the same track (players 2..N).
    pub extra_players: usize,
    /// Whose attempts are kept, the main player first; empty: nobody's (or as the track request says).
    pub attempts: Vec<sim_factory::Attempts>,
    /// Split screen and hot seat: the car choice of the profiles of players 2..N (`skin::player_cars`); empty: the track's ghost skins.
    #[cfg_attr(not(feature = "fv"), allow(dead_code))]
    pub split_cars: Vec<crate::split::ProfileCar>,
}

pub struct Loaded {
    pub sim: Box<dyn Simulation>,
    pub mode: Mode,
    pub scene: RenderScene,
    pub extras: Option<RenderSceneExtras>,
    pub lightmap: Option<TrackLightmap>,
    /// One line about the lightmap (source and mapping, or why lighting stays neutral).
    pub lightmap_note: String,
    /// Which atlas is shown (source, size, mood) for the session performance log.
    pub lightmap_info: String,
    /// Running background bake (track without a lightmap); swap its result in when done.
    pub bake: Option<crate::bake::BakeJob>,
    /// Mood of the track (sky gradient, fog, sun); `None` keeps the renderer's estimate.
    pub mood: Option<tmf_mood::MoodParams>,
    pub mood_note: String,
    pub car: Option<CarModel>,
    /// Car of each medal ghost slot (0 author .. 3 bronze) with its skin ([`crate::skin::ghost_cars`]); `textures`
    /// answers their materials.
    pub ghost_cars: [Option<CarModel>; crate::skin_files::CAR_SLOTS],
    /// Live races: the car without the player's skin, for ghosts with their own ([`crate::skin::replay_ghost_car`]).
    pub stock_car: Option<CarModel>,
    pub fx: Option<crate::fx::ClientFx>,
    pub ghost: Option<Ghost>,
    pub audio: Option<AudioEngine>,
    pub outcome: Option<OutcomeSlot>,
    pub textures: Arc<dyn TextureSource>,
    /// Block skins of the map for `SceneRenderer::set_block_skins`; `None` without any.
    pub skins: Option<Arc<tmf_bink::MapSkins>>,
    pub warnings: Vec<String>,
    /// Split screen: the simulations of players 2..N (`LoadRequest::extra_players`).
    pub extra_sims: Vec<Box<dyn Simulation>>,
    pub load_time: Duration,
    pub steps: Vec<(&'static str, Duration)>,
}

/// Share of the loading bar (permille) each loader step is worth, in step order; the rest of the
/// bar belongs to the GPU upload, the textures and the lightmap bake (`main.rs`, `LoadBar`).
const STEP_WEIGHTS: [(&str, u32); 8] =
    [("Physics", 300), ("Scene", 60), ("Mood", 30), ("Lightmap", 90), ("Car", 20), ("Ghost+Sound", 40), ("Textures", 10), ("Skin", 50)];

/// Loader part of the bar when every step is done (permille).
pub const LOADER_PERMILLE: u32 = 600;

pub struct Loader {
    rx: Receiver<Result<Loaded, String>>,
    progress: Arc<AtomicU32>,
}

impl Loader {
    pub fn spawn(req: LoadRequest) -> Loader {
        let (tx, rx) = mpsc::channel();
        let progress = Arc::new(AtomicU32::new(0));
        let p = progress.clone();
        let spawned = std::thread::Builder::new().name("loader".into()).spawn(move || {
            let _ = tx.send(load(req, &p));
        });
        if let Err(e) = spawned {
            let (tx, rx2) = mpsc::channel();
            let _ = tx.send(Err(format!("Lade-Thread: {e}")));
            return Loader { rx: rx2, progress };
        }
        Loader { rx, progress }
    }

    /// Finished loader steps, 0..=1.
    pub fn progress(&self) -> f32 {
        self.progress.load(Ordering::Relaxed) as f32 / LOADER_PERMILLE as f32
    }

    pub fn try_take(&mut self) -> Option<Result<Loaded, String>> {
        match self.rx.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("Loading aborted".into())),
        }
    }
}

fn load_ghost_and_sound(
    ghost: Option<GhostSource>,
    sound: Option<(&'static str, SharedPacks)>,
) -> (Option<Ghost>, Option<tmf_audio::SoundBank>, Vec<String>) {
    let t0 = Instant::now();
    let mut warnings = Vec::new();
    let ghost = ghost.as_ref().and_then(|p| match Ghost::load(p) {
        Ok(g) => Some(g),
        Err(e) => {
            warnings.push(format!("Ghost {}: {e}", p.path.display()));
            None
        }
    });
    let t_ghost = t0.elapsed();
    let t_sound0 = Instant::now();
    let bank = sound.and_then(|(env, packs)| {
        let set = match packs.get() {
            Ok(s) => s,
            Err(e) => {
                warnings.push(format!("Sound: {e}"));
                return None;
            }
        };
        match crate::sound::load_bank(&set, env) {
            Ok(b) => Some(b),
            Err(e) => {
                warnings.push(format!("Sound: {e}"));
                None
            }
        }
    });
    if load_timing_enabled() {
        println!(
            "[load-timing] aux_job: total {:.1} ms (ghost {:.1} ms, sound_bank {:.1} ms)",
            t0.elapsed().as_secs_f64() * 1e3,
            t_ghost.as_secs_f64() * 1e3,
            t_sound0.elapsed().as_secs_f64() * 1e3,
        );
    }
    (ghost, bank, warnings)
}

/// The images of a track's own ground and blocks before those of the game.
fn with_own(textures: Arc<dyn TextureSource>, game_track: Option<&std::path::Path>, scene: &RenderScene) -> Arc<dyn TextureSource> {
    let textures = tmf_editor_app::lay_ground(textures, ground_of(game_track));
    if crate::course::shows_own_blocks(scene) { Arc::new(tmf_editor_app::PieceTextures(textures)) } else { textures }
}

/// The images for a track of the game without a mod pack.
#[cfg(feature = "fv")]
pub(crate) fn dressed(textures: Arc<dyn TextureSource>, track: &std::path::Path, scene: &RenderScene) -> Arc<dyn TextureSource> {
    with_own(crate::track3d::wrap(textures, Some(track)), Some(track), scene)
}

/// The track as a race shows it: without what a mode takes away, with what it puts there.
pub(crate) fn scene_of(sim: &dyn Simulation) -> Result<RenderScene, String> {
    let mut scene = sim.render_scene().map_err(|e| format!("Track: {e}"))?;
    #[cfg(feature = "mods")]
    if let Some(p) = crate::modes::football::start::pitch() {
        crate::modes::football::start::hide_gates(&p, &mut scene, &sim.instance_block_names().ok().flatten().unwrap_or_default());
    }
    #[cfg(feature = "mods")]
    if crate::modes::portal::on() {
        crate::modes::portal::panel::lay(&mut scene, &tmf_modes::portals::surfaces(crate::course::current().portals()));
    }
    Ok(scene)
}

fn load(req: LoadRequest, progress: &AtomicU32) -> Result<Loaded, String> {
    let t0 = Instant::now();
    let mut steps = Vec::new();
    let mut mark = Instant::now();
    let mut step = |name: &'static str| {
        steps.push((name, mark.elapsed()));
        mark = Instant::now();
        if let Some((_, w)) = STEP_WEIGHTS.iter().find(|(n, _)| *n == name) {
            progress.fetch_add(*w, Ordering::Relaxed);
        }
    };
    let game_track = match (req.track.path.as_deref(), req.track.packs.as_deref()) {
        (Some(track), Some(packs)) if !req.track.mock => Some((track, packs)),
        _ => None,
    };
    // Mood, fx, skin, ghost and sound do not depend on the physics result, so they load next to it.
    let fx_quality = req.fx_quality;
    let mood_fx_job = game_track.map(|(track, _)| {
        let (track, packs) = (track.to_path_buf(), req.packs.clone());
        std::thread::spawn(move || {
            let t = Instant::now();
            let set = packs.get();
            let mood_res = set.as_ref().map_err(Clone::clone).and_then(|s| crate::mood::load(&track, s));
            let fx_res = fx_quality.map(|q| {
                let env = mood_res.as_ref().map_or("Stadium", |(m, _)| m.environment.as_str());
                set.as_ref()
                    .map_err(Clone::clone)
                    .and_then(|s| crate::fx::ClientFx::new(s, env, None, q))
            });
            if load_timing_enabled() {
                println!("[load-timing] mood_fx_job thread: {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
            }
            (mood_res, fx_res)
        })
    });
    let aux_job = {
        let ghost = req.ghost.clone();
        let sound = req.sound_env.zip(req.track.packs.as_ref().map(|_| req.packs.clone()));
        std::thread::spawn(move || load_ghost_and_sound(ghost, sound))
    };
    #[cfg(feature = "fv")]
    let skin_job = game_track.map(|(track, packs)| {
        let (track, packs) = (track.to_path_buf(), packs.to_path_buf());
        let mode = sim_factory::effective_mode(&req.track);
        let skins = req.skins.clone();
        let custom_car_models = req.custom_car_models;
        std::thread::spawn(move || preload_skin(&track, &packs, mode, &skins, custom_car_models))
    });
    let atlas_read = game_track.and_then(|(track, packs)| {
        crate::lightmap::start_read(track, &tmf_paths::game_dir_of(packs), req.bake)
    });
    let t_phys0 = Instant::now();
    let created = sim_factory::create_with(&req.track, req.physics_file.as_deref(), req.attempts.first()).map_err(|e| e.to_string())?;
    let t_phys = t_phys0.elapsed();
    step("Physics");
    let mut warnings = created.warnings;
    let sim = created.sim;
    let mut extra_sims = Vec::new();
    for k in 1..=req.extra_players {
        let r = TrackRequest { record: false, ..req.track.clone() };
        extra_sims.push(sim_factory::create_with(&r, req.physics_file.as_deref(), req.attempts.get(k)).map_err(|e| e.to_string())?.sim);
    }
    let mode = sim.mode();
    let t_scene0 = Instant::now();
    let scene = scene_of(&*sim)?;
    let t_scene = t_scene0.elapsed();
    step("Scene");
    let t_extras0 = Instant::now();
    let extras = sim.render_scene_extras().unwrap_or_else(|e| {
        warnings.push(format!("Extra data of the scene: {e}"));
        None
    });
    let t_extras = t_extras0.elapsed();
    let t_skins0 = Instant::now();
    let skins = game_track.and_then(|(track, packs)| block_skins(sim.as_ref(), &scene, track, packs, &mut warnings));
    let t_skins = t_skins0.elapsed();
    let t_mood_wait0 = Instant::now();
    let (mood_result, fx_result) = match mood_fx_job {
        Some(job) => match job.join() {
            Ok((m, f)) => (Some(m), f),
            Err(_) => (Some(Err("Mood: thread crashed".into())), None),
        },
        None => (None, None),
    };
    let t_mood_wait = t_mood_wait0.elapsed();
    let (mood, mood_note) = match mood_result {
        Some(Ok((m, note))) => (Some(m), note),
        Some(Err(e)) => (None, format!("Mood: estimated values ({e})")),
        None => (None, "Mood: estimated values (no track from the game data)".to_string()),
    };
    let mut fx = fx_result.and_then(|r| r.map_err(|e| eprintln!("Particles off: {e}")).ok());
    step("Mood");
    let t_lm0 = Instant::now();
    let (lightmap, lightmap_note, missing_ident, lightmap_info) = match game_track {
        Some(_) => {
            let r = crate::lightmap::prepare_read(atlas_read, &scene, extras.as_ref(), mood.as_ref());
            (r.lightmap, r.note, r.missing_ident, r.info)
        }
        None => (None, "Lightmap: neutral light (no track from the game data)".to_string(), None, String::new()),
    };
    let t_lm = t_lm0.elapsed();
    let t_bake0 = Instant::now();
    let bake = if req.bake && missing_ident.is_some() {
        crate::bake::start_if_missing(missing_ident, &scene, extras.as_ref(), mood.as_ref(), lightmap.is_some(), req.textures.clone())
    } else {
        None
    };
    let t_bake = t_bake0.elapsed();
    step("Lightmap");
    let t_car0 = Instant::now();
    let car = sim.car_model().unwrap_or_else(|e| {
        warnings.push(format!("Automodell: {e}"));
        None
    });
    let t_car = t_car0.elapsed();
    #[cfg(feature = "fv")]
    let ghost_cars = match (game_track, car.as_ref()) {
        (Some((track, packs)), Some(c)) => crate::skin::ghost_cars(track, packs, c, req.custom_car_models),
        _ => None,
    };
    let t_find_skin0 = Instant::now();
    #[cfg(feature = "fv")]
    let mut preloaded_skin = match (skin_job, car.is_some()) {
        (Some(job), true) => job.join().unwrap_or_default(),
        _ => PreloadedSkin::default(),
    };
    #[cfg(feature = "fv")]
    if car.is_some() {
        warnings.append(&mut preloaded_skin.warnings);
        if preloaded_skin.found.is_none() && preloaded_skin.warnings.is_empty() && !preloaded_skin.had_find_err {
            println!("Skin: default from the paks");
        }
    }
    let t_find_skin = t_find_skin0.elapsed();
    #[cfg(feature = "fv")]
    let ghost_cars = match (game_track, car.as_ref()) {
        (Some((track, packs)), Some(c)) if !req.split_cars.is_empty() => {
            let (user_dirs, game_dir) = (tmf_paths::user_dirs_for(Some(packs)), tmf_paths::game_dir_of(packs));
            let players: Vec<(Option<PathBuf>, bool)> = req
                .split_cars
                .iter()
                .map(|p| (garage_skin(track, Mode::Live, &p.skins, &user_dirs, &game_dir).map(|(z, _)| z), p.custom_car_models))
                .collect();
            let first = preloaded_skin.found.as_ref().map(|s| s.zip.as_path());
            crate::skin::player_cars(track, packs, c, first, &players, req.extra_players > 0)
        }
        _ => ghost_cars,
    };
    let t_skin_body0 = Instant::now();
    #[cfg(feature = "fv")]
    let stock_car = car.as_ref().filter(|_| mode == Mode::Live && ghost_cars.is_some()).cloned();
    #[cfg(not(feature = "fv"))]
    let stock_car = None;
    #[cfg(feature = "fv")]
    let mut skin_lamps = None;
    #[cfg(feature = "fv")]
    let car = match (car, preloaded_skin.found.as_mut().and_then(|s| s.body.take())) {
        (Some(car), Some(body)) => {
            skin_lamps = req.packs.get().ok().map(|p| tmf_render::pak::skin_lamps(&p, &body.lights));
            if let Some(s) = &preloaded_skin.found {
                println!("Skin body: {} ({}, {} parts)", s.zip.display(), body.entry, body.parts.len());
            }
            Some(tmf_skin::body::apply(&car, &body))
        }
        (car, _) => car,
    };
    if let (Some(f), Some(c)) = (fx.as_mut(), car.as_ref()) {
        f.set_car(c);
    }
    let t_skin_body = t_skin_body0.elapsed();
    step("Car");
    let t_aux_wait0 = Instant::now();
    let (ghost, bank, aux_warnings) = aux_job.join().unwrap_or_else(|_| (None, None, vec!["Ghost/Sound: thread crashed".into()]));
    let t_aux_wait = t_aux_wait0.elapsed();
    warnings.extend(aux_warnings);
    // A skin with its own body is dropped as a whole when custom car
    // models are off, its engine sounds included; a skin without a body keeps them.
    let t_skin_eng0 = Instant::now();
    #[cfg(feature = "fv")]
    let bank = match (bank, preloaded_skin.found.as_ref()) {
        (Some(mut b), Some(s)) if req.custom_car_models || !s.has_geom => {
            if let Err(e) = b.apply_skin_engine(&s.zip) {
                warnings.push(format!("Engine sound of the paint job: {e}"));
            }
            Some(b)
        }
        (b, _) => b,
    };
    let t_skin_eng = t_skin_eng0.elapsed();
    let t_open_bank0 = Instant::now();
    let audio = bank.and_then(|b| {
        crate::sound::open_bank(b, req.sound_device.as_deref()).map_err(|e| warnings.push(format!("Sound: {e}"))).ok()
    });
    let t_open_bank = t_open_bank0.elapsed();
    step("Ghost+Sound");
    // Waits for the shared texture source; geometry shows untextured if it takes too long.
    let t_tex_wait0 = Instant::now();
    let deadline = Instant::now() + Duration::from_secs(20);
    let textures = loop {
        if let Some(t) = req.textures.get() {
            break t.clone();
        }
        if Instant::now() > deadline {
            warnings.push("Texture source not ready yet".into());
            break Arc::new(NoTextures) as Arc<dyn TextureSource>;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let t_tex_wait = t_tex_wait0.elapsed();
    step("Textures");
    let t_skin_tex0 = Instant::now();
    #[cfg(feature = "fv")]
    let stock_textures = textures.clone();
    #[cfg(feature = "fv")]
    let textures = match (preloaded_skin.found, car.as_ref()) {
        (Some(s), Some(car)) => apply_preloaded_skin(textures, s, car, skin_lamps, &mut warnings),
        _ => textures,
    };
    let t_skin_tex = t_skin_tex0.elapsed();
    let t_modpack0 = Instant::now();
    #[cfg(feature = "fv")]
    let textures = match game_track {
        Some((track, packs)) => crate::modpack::wrap(textures, track, packs, &mut warnings),
        None => textures,
    };
    let textures = crate::track3d::wrap(textures, req.track.path.as_deref());
    let textures = with_own(textures, game_track.map(|t| t.0), &scene);
    let t_modpack = t_modpack0.elapsed();
    #[cfg(feature = "fv")]
    let (textures, ghost_cars) = match ghost_cars {
        Some(g) => {
            let t: Arc<dyn TextureSource> = Arc::new(crate::skin::GhostSkins::new(textures, stock_textures, g.skins));
            (t, g.models)
        }
        None => (textures, std::array::from_fn(|_| None)),
    };
    #[cfg(not(feature = "fv"))]
    let ghost_cars = std::array::from_fn(|_| None);
    step("Skin");
    let load_time = t0.elapsed();
    if load_timing_enabled() {
        println!(
            "[load-timing] loader_breakdown: total {:.1} ms | physik {:.1} ms | scene {:.1} ms | extras {:.1} ms | block_skins {:.1} ms | mood_wait {:.1} ms | lm_prepare_read {:.1} ms | bake_start {:.1} ms | car_model {:.1} ms | find_skin {:.1} ms | skin_body {:.1} ms | aux_wait {:.1} ms | skin_eng {:.1} ms | open_bank {:.1} ms | tex_wait {:.1} ms | skin_tex {:.1} ms | modpack {:.1} ms",
            load_time.as_secs_f64() * 1e3,
            t_phys.as_secs_f64() * 1e3,
            t_scene.as_secs_f64() * 1e3,
            t_extras.as_secs_f64() * 1e3,
            t_skins.as_secs_f64() * 1e3,
            t_mood_wait.as_secs_f64() * 1e3,
            t_lm.as_secs_f64() * 1e3,
            t_bake.as_secs_f64() * 1e3,
            t_car.as_secs_f64() * 1e3,
            t_find_skin.as_secs_f64() * 1e3,
            t_skin_body.as_secs_f64() * 1e3,
            t_aux_wait.as_secs_f64() * 1e3,
            t_skin_eng.as_secs_f64() * 1e3,
            t_open_bank.as_secs_f64() * 1e3,
            t_tex_wait.as_secs_f64() * 1e3,
            t_skin_tex.as_secs_f64() * 1e3,
            t_modpack.as_secs_f64() * 1e3,
        );
    }
    Ok(Loaded {
        sim,
        mode,
        scene,
        extras,
        lightmap,
        lightmap_note,
        lightmap_info,
        bake,
        mood,
        mood_note,
        car,
        ghost_cars,
        stock_car,
        fx,
        ghost,
        audio,
        outcome: created.outcome,
        textures,
        skins,
        warnings,
        extra_sims,
        load_time,
        steps,
    })
}

/// What the track, or the track of the replay, lies on.
#[cfg(feature = "mods")]
fn ground_of(file: Option<&std::path::Path>) -> tmf_scene::Ground {
    file.and_then(|f| std::fs::read(f).ok()).and_then(|b| tmf_editor::mode_chunk::ground(&b).ok()).unwrap_or_default()
}

#[cfg(not(feature = "mods"))]
fn ground_of(_: Option<&std::path::Path>) -> tmf_scene::Ground {
    Default::default()
}

/// Which render instances show which block skin file. `None` when the map has no
/// skins or they cannot be bound (no block names from the simulation, unreadable map).
fn block_skins(
    sim: &dyn Simulation,
    scene: &RenderScene,
    track: &std::path::Path,
    packs: &std::path::Path,
    warnings: &mut Vec<String>,
) -> Option<Arc<tmf_bink::MapSkins>> {
    let bytes = std::fs::read(track).ok()?;
    let (env, blocks) = match tmf_bink::map::map_blocks(&bytes) {
        Ok(b) => b,
        Err(e) => {
            warnings.push(format!("Block skins: {e}"));
            return None;
        }
    };
    if !blocks.iter().any(|b| b.skin.is_some()) {
        return None;
    }
    let names = sim.instance_block_names().ok().flatten()?;
    #[cfg(feature = "fv")]
    warnings.extend(crate::modpack::fetch_signs(&blocks, packs));
    let s = tmf_bink::map::map_skins(&env, &blocks, &names, scene, packs);
    for (p, why) in &s.missing {
        eprintln!("Block skin {p}: {why}");
    }
    (!s.instances.is_empty()).then(|| Arc::new(s))
}

/// Preloaded car skin data (zip lookup, optional custom body, decoded textures).
#[cfg(feature = "fv")]
#[derive(Default)]
struct PreloadedSkin {
    found: Option<SkinFiles>,
    warnings: Vec<String>,
    had_find_err: bool,
}

#[cfg(feature = "fv")]
struct SkinFiles {
    zip: PathBuf,
    why: String,
    has_geom: bool,
    body: Option<tmf_skin::body::SkinBody>,
    image: Result<Vec<(&'static str, tmf_render::TextureImage)>, String>,
}

#[cfg(feature = "fv")]
fn preload_skin(
    track: &std::path::Path,
    packs: &std::path::Path,
    mode: Mode,
    chosen: &std::collections::BTreeMap<String, String>,
    custom_car_models: bool,
) -> PreloadedSkin {
    let t0 = Instant::now();
    let mut warnings = Vec::new();
    let user_dirs = tmf_paths::user_dirs_for(Some(packs));
    let game_dir = tmf_paths::game_dir_of(packs);
    let found = match garage_skin(track, mode, chosen, &user_dirs, &game_dir) {
        Some(f) => Ok(Some(f)),
        None => crate::skin::find(track, mode, &user_dirs, &game_dir),
    };
    let (zip, why) = match found {
        Ok(Some(f)) => f,
        Ok(None) => {
            if load_timing_enabled() {
                println!("[load-timing] skin_job thread: {:.1} ms (none)", t0.elapsed().as_secs_f64() * 1e3);
            }
            return PreloadedSkin { found: None, warnings, had_find_err: false };
        }
        Err(e) => {
            warnings.push(format!("Skin: {e}"));
            return PreloadedSkin { found: None, warnings, had_find_err: true };
        }
    };
    let has_geom = tmf_skin::body::has_geometry(&zip);
    let body = if custom_car_models && has_geom {
        match tmf_skin::body::read(&zip) {
            Ok(b) => b,
            Err(e) => {
                warnings.push(format!("Skin body {}: {e}; default model", zip.display()));
                None
            }
        }
    } else {
        None
    };
    let image = crate::skin::load(&zip);
    if load_timing_enabled() {
        println!("[load-timing] skin_job thread: {:.1} ms", t0.elapsed().as_secs_f64() * 1e3);
    }
    PreloadedSkin {
        found: Some(SkinFiles { zip, why, has_geom, body, image }),
        warnings,
        had_find_err: false,
    }
}

/// Applies a preloaded skin on top of the pack textures; warnings instead of errors.
#[cfg(feature = "fv")]
fn apply_preloaded_skin(
    textures: Arc<dyn TextureSource>,
    skin: SkinFiles,
    car: &CarModel,
    lamps: Option<Vec<tmf_render::CarLamp>>,
    warnings: &mut Vec<String>,
) -> Arc<dyn TextureSource> {
    let image = match skin.image {
        Ok(i) => i,
        Err(e) => {
            warnings.push(format!("Skin {}: {e}", skin.zip.display()));
            return textures;
        }
    };
    match crate::skin::SkinnedTextures::wrap(textures.clone(), car, image) {
        Some(s) => {
            println!("Skin: {} ({})", skin.zip.display(), skin.why);
            Arc::new(s.with_lamps(lamps))
        }
        None => {
            warnings.push("Skin: car model without skin material".into());
            textures
        }
    }
}

/// The garage's skin for the track's vehicle (live races; replays keep the ghost's skin).
#[cfg(feature = "fv")]
fn garage_skin(
    track: &std::path::Path,
    mode: Mode,
    chosen: &std::collections::BTreeMap<String, String>,
    user_dirs: &[PathBuf],
    game_dir: &std::path::Path,
) -> Option<(PathBuf, String)> {
    if mode != Mode::Live || chosen.is_empty() {
        return None;
    }
    let bytes = std::fs::read(track).ok()?;
    let env = tmf_mood::ident::ident_of_file(&bytes).ok()?.environment;
    let folder = crate::skin_files::vehicle_folder(&env)?;
    let rel = crate::profiles::skin_rel(folder, chosen.get(folder)?);
    let mut roots: Vec<PathBuf> = vec![tmf_paths::child_ci(game_dir, "GameData")];
    roots.extend(user_dirs.iter().cloned());
    // Our painter's skins (`tmf_skin::own_skins_root`) sit below the data folder.
    roots.extend(tmf_paths::shared_dir());
    roots.into_iter().find_map(|r| {
        let p = ["Skins", "Vehicles"].into_iter().chain(rel.iter().map(String::as_str)).fold(r, |p, c| tmf_paths::child_ci(&p, c));
        p.is_file().then(|| (p, "Garage".to_string()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_weights_fill_the_loader_share_of_the_bar() {
        assert_eq!(STEP_WEIGHTS.iter().map(|(_, w)| w).sum::<u32>(), LOADER_PERMILLE);
    }

    #[test]
    fn mock_track_loads_in_the_background() {
        let textures = start_textures(None);
        let mut l = Loader::spawn(LoadRequest {
            track: TrackRequest { mock: true, ..Default::default() },
            physics_file: None,
            ghost: None,
            sound_env: None,
            sound_device: None,
            textures,
            packs: start_packs(None),
            skins: Default::default(),
            custom_car_models: true,
            bake: false,
            fx_quality: None,
            extra_players: 0,
            attempts: Vec::new(),
            split_cars: Vec::new(),
        });
        let t0 = Instant::now();
        let loaded = loop {
            if let Some(r) = l.try_take() {
                break r.unwrap();
            }
            assert!(t0.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(loaded.mode, Mode::Live);
        assert!(!loaded.scene.meshes.is_empty());
        assert!(loaded.car.is_none() && loaded.ghost.is_none() && loaded.audio.is_none());
        assert!(loaded.lightmap.is_none());
        assert!((l.progress() - 1.0).abs() < 1e-3, "every step reports");
    }
}
