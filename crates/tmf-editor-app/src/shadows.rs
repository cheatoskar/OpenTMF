//! "Compute shadows" of the editor menu (`ButtonComputeShadows`).
//!
//! In the original, "Compute shadows" runs the lightmap computation for the current challenge behind a wait
//! dialog: text "Computing
//! shadows...", a progress bar, an "Abort" button; on abort or failure a message
//! "Shadow computation disabled" with "Ok". Our lightmap comes from `tmf_lightmap::bake_scene` (not the game's
//! atlas), on a worker thread; progress is the baker's stage progress.

use std::sync::Arc;
use std::sync::atomic::AtomicU32;
use std::sync::mpsc::Receiver;
use std::time::Instant;

use tmf_mood::MoodParams;
use tmf_scene::{RenderScene, RenderSceneExtras};

/// Texts of the wait message, as in the original.
pub const COMPUTING: &str = "Computing shadows...";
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
    /// Bakes `scene` (the simulation's scene of `revision`) on a worker thread.
    pub fn start(
        revision: u64,
        scene: RenderScene,
        extras: RenderSceneExtras,
        challenge: Vec<u8>,
        mood: Option<MoodParams>,
    ) -> Result<Job, String> {
        let progress = Arc::new(AtomicU32::new(0));
        let (tx, rx) = std::sync::mpsc::channel();
        let p = progress.clone();
        std::thread::Builder::new()
            .name("editor-shadows".into())
            .spawn(move || {
                let _ = tx.send(run(scene, extras, &challenge, mood, &p));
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
    progress: &Arc<AtomicU32>,
) -> Result<Done, String> {
    use std::sync::atomic::Ordering;
    println!("shadows: bake starts ({} instances)", scene.instances.len());
    let ident = tmf_lightmap::map_ident(challenge).map_err(|e| e.0)?;
    let light_dir = mood.as_ref().map_or([0.0, 1.0, 0.0], |m| m.light_dir.value);
    let mut params = tmf_lightmap::BakeParams::new(&ident.environment, &ident.decoration, light_dir);
    params.progress_permille = Some(progress.clone());
    let out = tmf_lightmap::bake_scene(&scene, &extras, &ident.uid, &ident.decoration, &params)?;
    if out.stats.texels == 0 {
        return Err("no lightmap receivers in this map".into());
    }
    let stats = format!("{}x{} cells, {} receivers", out.stats.grid.0, out.stats.grid.1, out.stats.receivers);
    let lm = tmf_lightmap::Lightmap { ident, cache: out.cache, atlas: out.atlas, source: std::path::PathBuf::new() };
    let p = tmf_render::lightmap::prepare(Ok(lm), &scene, Some(&extras), None, false);
    let mut data = p.data.map_err(|f| f.to_string())?;
    if let (tmf_render::LightmapEncoding::AmbientSun { .. }, Some(m)) = (&data.encoding, &mood) {
        let [x, y, _z, w] = m.lightmap_scale_ad_trans_da.value;
        data.encoding = tmf_render::LightmapEncoding::AmbientSun { amb_min: w, amb_max: x + w, dir_scale: y };
    }
    progress.store(1000, Ordering::Relaxed);
    Ok(Done { scene, extras, lm_extras: p.extras, data, mood, line: format!("lightmap: {stats}") })
}

#[cfg(not(feature = "fv"))]
fn run(
    _: RenderScene,
    _: RenderSceneExtras,
    _: &[u8],
    _: Option<MoodParams>,
    _: &Arc<AtomicU32>,
) -> Result<Done, String> {
    Err("built without the `fv` feature".into())
}
