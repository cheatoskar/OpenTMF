//! Own lightmap for tracks without a TM cache: baked in the background after loading
//! (`tmf_lightmap::bake_for_map`, well under a second of GPU work plus about half a second of device start,
//! 10–20 s on the CPU), then converted like a game cache so
//! the session can swap it in. The atlas is stored in our cache dir, so the next load of the track
//! finds it directly through `tmf_lightmap::default_search_dirs`.

use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Instant;

use tmf_scene::{RenderScene, RenderSceneExtras};

use crate::lightmap::TrackLightmap;

pub struct BakeJob {
    rx: Receiver<Result<(TrackLightmap, String), String>>,
    started: Instant,
    /// The session already shows the game's atlas: the bake is an upgrade and nobody waits for it.
    pub upgrade: bool,
    pub mood: String,
    /// The lightmap UVs the baked atlas will ask for; `None` for an upgrade (the scene has the shown atlas's).
    pub uvs: Option<std::sync::Arc<tmf_render::SceneExtras>>,
}

/// The atlas of a finished bake on its way to the GPU, off the render thread (8k: 340 MB).
pub struct Upload {
    rx: Receiver<Result<tmf_render::ReadyLightmap, String>>,
    pub line: String,
    pub width: u32,
}

impl Upload {
    pub fn start(maker: tmf_render::LightmapMaker, lm: TrackLightmap, line: String) -> Self {
        let (tx, rx) = channel();
        let width = lm.data.atlas.width;
        // A failed start drops the sender: `poll` reports it.
        let _ = std::thread::Builder::new().name("lightmap-upload".into()).spawn(move || {
            let _ = tx.send(maker.make(&lm.data));
        });
        Upload { rx, line, width }
    }

    /// The lightmap ready to be shown, once; `None` while it uploads.
    pub fn poll(&self) -> Option<Result<tmf_render::ReadyLightmap, String>> {
        match self.rx.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("upload aborted".into())),
        }
    }
}

impl BakeJob {
    /// The finished lightmap and its log line, once; `None` while baking.
    pub fn poll(&self) -> Option<Result<(TrackLightmap, String), String>> {
        match self.rx.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("Lightmap bake aborted".into())),
        }
    }

    pub fn elapsed_secs(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }
}

/// Creates the GPU device and the baker pipelines on a background thread, so the first bake does not
/// wait for them. Call early in the load; harmless when there is no GPU or the track has a cache.
pub fn warm_up() {
    let _ = std::thread::Builder::new().name("lightmap-warmup".into()).spawn(tmf_lightmap::gpu::warm_up);
}

/// Starts a bake when the track has corpus data but no atlas (neither TM's nor ours) and the mood
/// is known (sun direction); `None` otherwise. Takes copies of the scene data: the bake reads them
/// for its whole run while the session keeps rendering.
pub fn start_if_missing(
    ident: Option<tmf_lightmap::MapIdent>,
    scene: &RenderScene,
    extras: Option<&RenderSceneExtras>,
    mood: Option<&tmf_mood::MoodParams>,
    upgrade: bool,
    textures: crate::session::SharedTextures,
) -> Option<BakeJob> {
    let ident = ident?;
    let extras = extras.filter(|e| !e.corpora.is_empty() && !tmf_lightmap::original_has_no_lightmap(e))?;
    let mood = mood?;
    // One bake per map and mood: a reload of the same track while its bake runs would write the
    // same temporary file.
    let key = format!("{}.{}", ident.uid, ident.decoration);
    let mood_name = ident.decoration.clone();
    if !in_flight().insert(key.clone()) {
        return None;
    }
    let guard = InFlight(key);
    let mut params = tmf_lightmap::BakeParams::new(&ident.environment, &ident.decoration, mood.bake_light_dir());
    // All cores: the GPU does the rays, the CPU stages are short and the render thread does not wait for them.
    params.threads = None;
    if let Some(q) = std::env::var("TMF_LIGHTMAP_QUALITY").ok().and_then(|v| tmf_lightmap::bake::Quality::parse(&v)) {
        params.size = q.size()?;
    }
    if crate::course::current().open_ground {
        params.size = tmf_lightmap::bake::open_ground_size(params.size, extras.corpora.len());
    }
    // Phones: 2k only (a larger atlas costs 4-16x the GPU time and memory) and two CPU threads at background
    // priority, so the CPU stages leave the cores of the render thread alone.
    #[cfg(target_os = "android")]
    {
        params.size = params.size.min(tmf_lightmap::bake::ATLAS_SIZE);
        params.threads = Some(2);
    }
    let uvs = (!upgrade).then(|| {
        std::sync::Arc::new(tmf_render::SceneExtras { mesh_uv1: tmf_lightmap::prepare::planned_uvs(scene, extras, params.outside) })
    });
    let (scene, extras, mood) = (scene.clone(), extras.clone(), mood.clone());
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("lightmap-bake".into())
        .spawn(move || {
            // Nice 10 for this thread and the bake's own pool, which inherits it (Linux: per thread).
            #[cfg(target_os = "android")]
            // SAFETY: plain syscall on the calling thread, no pointers.
            unsafe {
                libc::setpriority(libc::PRIO_PROCESS, 0, 10);
            }
            let _guard = guard;
            let mut params = params;
            if params.uses_lights() {
                params.lights = block_lights(&scene, &extras, &textures);
            }
            let r = bake(&scene, &extras, &mood, &ident, &params);
            let _ = tx.send(r);
        })
        .ok()?;
    Some(BakeJob { rx, started: Instant::now(), upgrade, mood: mood_name, uvs })
}

/// The block lights of the scene for the RGB moods. The solids' lights come from the pak texture source, which
/// the session opens in parallel; the bake waits for it (a few hundred milliseconds at most).
fn block_lights(scene: &RenderScene, extras: &RenderSceneExtras, textures: &crate::session::SharedTextures) -> Vec<tmf_lightmap::BakeLight> {
    let t0 = Instant::now();
    let src = loop {
        if let Some(t) = textures.get() {
            break t.clone();
        }
        if t0.elapsed().as_secs() >= 60 {
            return Vec::new();
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let (lights, _) = tmf_render::blocklight::place(scene, extras, &|p| src.solid_lights(p));
    lights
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
        .collect()
}

fn in_flight() -> std::sync::MutexGuard<'static, std::collections::HashSet<String>> {
    static SET: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> = std::sync::OnceLock::new();
    SET.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// Marks a map's bake as running until the bake thread ends (or the spawn fails).
struct InFlight(String);

impl Drop for InFlight {
    fn drop(&mut self) {
        in_flight().remove(&self.0);
    }
}

fn bake(
    scene: &RenderScene,
    extras: &RenderSceneExtras,
    mood: &tmf_mood::MoodParams,
    ident: &tmf_lightmap::MapIdent,
    params: &tmf_lightmap::BakeParams,
) -> Result<(TrackLightmap, String), String> {
    let t0 = Instant::now();
    let (atlas, stats) = tmf_lightmap::bake_for_map(scene, extras, ident, params, None).map_err(|e| e.0)?;
    let bake_s = t0.elapsed().as_secs_f64();
    let (lm, line) = crate::lightmap::convert(Ok(atlas), t0, scene, Some(extras), Some(mood));
    let lm = lm.ok_or(line.clone())?;
    let how = match stats {
        Some(s) if s.gpu => "GPU",
        Some(_) => "CPU",
        None => "from the own cache",
    };
    Ok((lm, format!("{line}; own bake {bake_s:.1} s ({how})")))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_map_bakes_once_until_its_guard_ends() {
        let key = "test-uid.Day".to_string();
        assert!(super::in_flight().insert(key.clone()));
        let guard = super::InFlight(key.clone());
        assert!(!super::in_flight().insert(key.clone()));
        drop(guard);
        assert!(super::in_flight().insert(key.clone()));
        super::in_flight().remove(&key);
    }
}
