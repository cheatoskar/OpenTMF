//! "Compute shadows" of the editor menu (`ButtonComputeShadows`).
//!
//! In the original, "Compute shadows" runs the lightmap computation for the current challenge behind a wait
//! dialog: text "Computing
//! shadows...", a progress bar, an "Abort" button; on abort or failure a message
//! "Shadow computation disabled" with "Ok". Our lightmap comes from `tmf_lightmap::bake_scene` (not the game's
//! atlas), on a worker thread; progress is the baker's stage progress.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU32;
use std::sync::mpsc::Receiver;
use std::time::Instant;

use tmf_mood::MoodParams;
use tmf_scene::{RenderScene, RenderSceneExtras};

/// Texts of the wait message (msgids), as in the original, which appends "..." to the translated first one.
pub const COMPUTING: &str = "Computing shadows";
pub const ABORT: &str = "Abort";
pub const DISABLED: &str = "Shadow computation disabled";

pub struct Done {
    pub scene: RenderScene,
    pub extras: RenderSceneExtras,
    pub lm_extras: tmf_render::SceneExtras,
    pub data: tmf_render::LightmapData,
    pub mood: Option<MoodParams>,
    pub line: String,
}

pub struct Job {
    rx: Receiver<Result<Done, String>>,
    progress: Arc<AtomicU32>,
    pub revision: u64,
    started: Instant,
}

impl Job {
    /// Bakes `scene` (the simulation's scene of `revision`) on a worker thread. With `stored`, the game directory, a
    /// lightmap already computed for the track is used instead, as when racing on it.
    pub fn start(
        revision: u64,
        scene: RenderScene,
        extras: RenderSceneExtras,
        challenge: Vec<u8>,
        mood: Option<MoodParams>,
        textures: Arc<dyn tmf_render::TextureSource>,
        stored: Option<PathBuf>,
    ) -> Result<Job, String> {
        let progress = Arc::new(AtomicU32::new(0));
        let (tx, rx) = std::sync::mpsc::channel();
        let p = progress.clone();
        std::thread::Builder::new()
            .name("editor-shadows".into())
            .spawn(move || {
                let _ = tx.send(run(scene, extras, &challenge, mood, textures.as_ref(), &p, stored.as_deref()));
            })
            .map_err(|e| e.to_string())?;
        Ok(Job { rx, progress, revision, started: Instant::now() })
    }

    /// 0..=1 for the progress bar.
    pub fn progress(&self) -> f32 {
        self.progress.load(std::sync::atomic::Ordering::Relaxed) as f32 / 1000.0
    }

    pub fn poll(&mut self) -> Option<Result<Done, String>> {
        let mut r = match self.rx.try_recv() {
            Ok(r) => r,
            Err(std::sync::mpsc::TryRecvError::Empty) => return None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => return Some(Err("the bake thread ended without a result".into())),
        };
        if let Ok(d) = &mut r {
            d.line = format!("{}, {:.1} s", d.line, self.started.elapsed().as_secs_f64());
        }
        Some(r)
    }
}

#[cfg(feature = "fv")]
fn run(
    scene: RenderScene,
    extras: RenderSceneExtras,
    challenge: &[u8],
    mood: Option<MoodParams>,
    textures: &dyn tmf_render::TextureSource,
    progress: &Arc<AtomicU32>,
    stored: Option<&Path>,
) -> Result<Done, String> {
    use std::sync::atomic::Ordering;
    let ident = tmf_lightmap::map_ident(challenge).map_err(|e| e.0)?;
    let found = stored.and_then(|d| {
        let dirs = tmf_lightmap::default_search_dirs(d);
        let f = dirs.into_iter().find_map(|d| tmf_lightmap::find_cache_files(&[d], &ident.uid, &ident.decoration).into_iter().next())?;
        tmf_lightmap::load_zip(ident.clone(), &f.path, f.info).ok()
    });
    if let Some(lm) = found {
        return finish(lm, scene, extras, mood, "stored".into());
    }
    println!("shadows: bake starts ({} instances)", scene.instances.len());
    let light_dir = mood.as_ref().map_or([0.0, 1.0, 0.0], |m| m.bake_light_dir());
    let mut params = tmf_lightmap::BakeParams::new(&ident.environment, &ident.decoration, light_dir);
    params.progress_permille = Some(progress.clone());
    if tmf_editor::mode_chunk::read(challenge).ok().flatten().is_some_and(|t| tmf_editor::mode_chunk::says_open_ground(&t)) {
        params.size = tmf_lightmap::bake::open_ground_size(params.size, extras.corpora.len());
    }
    // At sunset and night the lamps light the field, as in the client's bake (`tmf-client` `bake::block_lights`).
    if params.uses_lights() {
        let (lights, _) = tmf_render::blocklight::place(&scene, &extras, &|p| textures.solid_lights(p));
        println!("shadows: {} lamps", lights.len());
        params.lights = lights
            .iter()
            .map(|l| tmf_lightmap::BakeLight {
                pos: l.pos.to_array(),
                dir: l.dir.to_array(),
                color: l.diffuse,
                radius: l.radius,
                cos_inner: l.cos_inner,
                cos_outer: l.cos_outer,
                source_size: l.source_size,
            })
            .collect();
    }
    let out = tmf_lightmap::bake_scene(&scene, &extras, &ident.uid, &ident.decoration, &params)?;
    if out.stats.texels == 0 {
        return Err("no lightmap receivers in this map".into());
    }
    let stats = format!("{}x{} cells, {} receivers", out.stats.grid.0, out.stats.grid.1, out.stats.receivers);
    let lm = tmf_lightmap::Lightmap { ident, cache: out.cache, atlas: out.atlas, source: std::path::PathBuf::new() };
    progress.store(1000, Ordering::Relaxed);
    finish(lm, scene, extras, mood, stats)
}

#[cfg(feature = "fv")]
fn finish(
    lm: tmf_lightmap::Lightmap,
    scene: RenderScene,
    extras: RenderSceneExtras,
    mood: Option<MoodParams>,
    stats: String,
) -> Result<Done, String> {
    let p = tmf_render::lightmap::prepare(Ok(lm), &scene, Some(&extras), None, false);
    let mut data = p.data.map_err(|f| f.to_string())?;
    if let (tmf_render::LightmapEncoding::AmbientSun { .. }, Some(m)) = (&data.encoding, &mood) {
        let [x, y, _z, w] = m.lightmap_scale_ad_trans_da.value;
        data.encoding = tmf_render::LightmapEncoding::AmbientSun { amb_min: w, amb_max: x + w, dir_scale: y };
    }
    Ok(Done { scene, extras, lm_extras: p.extras, data, mood, line: format!("lightmap: {stats}") })
}

#[cfg(not(feature = "fv"))]
fn run(
    _: RenderScene,
    _: RenderSceneExtras,
    _: &[u8],
    _: Option<MoodParams>,
    _: &dyn tmf_render::TextureSource,
    _: &Arc<AtomicU32>,
    _: Option<&Path>,
) -> Result<Done, String> {
    Err("built without the `fv` feature".into())
}
