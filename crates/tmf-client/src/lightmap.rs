//! Original lightmap of the loaded track: TM's cached atlas plus the shim's corpus data
//! (`tmf_lightmap::prepare`), converted for tmf-render. Runs on the loader thread.

use std::path::Path;
use std::time::Instant;
use tmf_render::{LightmapData, LightmapEncoding, SceneExtras, TexFormat, TextureImage};
use tmf_scene::{RenderScene, RenderSceneExtras};

pub struct TrackLightmap {
    pub extras: SceneExtras,
    pub data: LightmapData,
}

/// The game's cached atlas read on a background thread (it does not depend on the scene), with the time the
/// read took; started at the beginning of the load so it overlaps with physics.
pub struct AtlasReadResult {
    pub ident: Option<tmf_lightmap::MapIdent>,
    pub lm: Result<tmf_lightmap::Lightmap, tmf_lightmap::prepare::Fallback>,
    pub took: std::time::Duration,
}

pub type AtlasRead = std::thread::JoinHandle<AtlasReadResult>;

pub struct PreparedRead {
    pub lightmap: Option<TrackLightmap>,
    pub note: String,
    /// Present only when the track had no cached atlas and a background bake may fill it in.
    pub missing_ident: Option<tmf_lightmap::MapIdent>,
}

pub fn start_read(track: &Path, game_dir: &Path, allow_bake_warmup: bool) -> Option<AtlasRead> {
    let (track, game_dir) = (track.to_path_buf(), game_dir.to_path_buf());
    std::thread::Builder::new()
        .name("lightmap-read".into())
        .spawn(move || {
            let t = Instant::now();
            let dirs = tmf_lightmap::default_search_dirs(&game_dir);
            let (ident, lm) = match tmf_lightmap::bakefile::ident_for_file(&track) {
                Ok(ident) => {
                    let lm = tmf_lightmap::load_for_ident(&ident, &dirs)
                        .map_err(|e| tmf_lightmap::prepare::Fallback::NoCache(e.0));
                    if allow_bake_warmup && lm.is_err() && ident.environment == "Stadium" {
                        crate::bake::warm_up();
                    }
                    (Some(ident), lm)
                }
                Err(e) => (None, Err(tmf_lightmap::prepare::Fallback::NoCache(e.0))),
            };
            let took = t.elapsed();
            if crate::session::load_timing_enabled() {
                println!(
                    "[load-timing] lightmap::start_read thread: {:.1} ms (ok={})",
                    took.as_secs_f64() * 1e3,
                    lm.is_ok(),
                );
            }
            AtlasReadResult { ident, lm, took }
        })
        .ok()
}

/// [`prepare`] with the atlas read already started by [`start_read`].
pub fn prepare_read(
    read: Option<AtlasRead>,
    scene: &RenderScene,
    extras: Option<&RenderSceneExtras>,
    mood: Option<&tmf_mood::MoodParams>,
) -> PreparedRead {
    use tmf_lightmap::prepare::Fallback;
    let has_corpora = extras.is_some_and(|e| !e.corpora.is_empty());
    let t_join0 = Instant::now();
    let joined = read.map(|j| {
        j.join().unwrap_or(AtlasReadResult {
            ident: None,
            lm: Err(Fallback::NoCorpusData),
            took: std::time::Duration::ZERO,
        })
    });
    let t_join = t_join0.elapsed();
    let (ident, lm, took) = match joined {
        Some(r) if has_corpora => (r.ident, r.lm, r.took),
        _ => (None, Err(Fallback::NoCorpusData), std::time::Duration::ZERO),
    };
    let missing_ident = if lm.is_err() { ident } else { None };
    if crate::session::load_timing_enabled() {
        println!(
            "[load-timing] lightmap::prepare_read: join_wait {:.1} ms, read_thread {:.1} ms",
            t_join.as_secs_f64() * 1e3,
            took.as_secs_f64() * 1e3,
        );
    }
    let t0 = Instant::now().checked_sub(took).unwrap_or_else(Instant::now);
    let (lightmap, note) = convert(lm, t0, scene, extras, mood);
    PreparedRead { lightmap, note, missing_ident }
}

/// The lightmap, or `None` (neutral lighting), plus one log line either way.
pub fn prepare(
    track: &Path,
    game_dir: &Path,
    scene: &RenderScene,
    extras: Option<&RenderSceneExtras>,
    mood: Option<&tmf_mood::MoodParams>,
) -> (Option<TrackLightmap>, String) {
    use tmf_lightmap::prepare::Fallback;
    let t0 = Instant::now();
    // Without corpus data (mock scene) the atlas could not be mapped; skip reading it.
    let lm = if extras.is_some_and(|e| !e.corpora.is_empty()) {
        tmf_lightmap::prepare::load_for_file(track, &tmf_lightmap::default_search_dirs(game_dir))
    } else {
        Err(Fallback::NoCorpusData)
    };
    if lm.is_err() && mood.is_some() && extras.is_some_and(|e| !e.corpora.is_empty()) {
        // A bake follows: the GPU start overlaps with the conversion below.
        crate::bake::warm_up();
    }
    convert(lm, t0, scene, extras, mood)
}

/// Like [`prepare`], for an atlas already in memory (our own bake: no re-read from disk).
pub fn convert(
    lm: Result<tmf_lightmap::Lightmap, tmf_lightmap::prepare::Fallback>,
    t0: Instant,
    scene: &RenderScene,
    extras: Option<&RenderSceneExtras>,
    mood: Option<&tmf_mood::MoodParams>,
) -> (Option<TrackLightmap>, String) {
    let load_ms = t0.elapsed().as_secs_f64() * 1e3;
    let p = tmf_lightmap::prepare::prepare(lm, scene, extras, None, false);
    let r = &p.report;
    let ms = t0.elapsed().as_secs_f64() * 1e3;
    let baked = match p.baked {
        Ok(b) => b,
        Err(f) => return (None, format!("Lightmap: neutral light ({f})")),
    };
    let mut line = format!(
        "Lightmap: {} ({}), grid {}x{} with {} cells, {} of {} instances lit, {:.0} ms (cache search + atlas {:.0} ms)",
        r.source.as_deref().and_then(Path::file_name).map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
        r.decoration,
        r.grid.0,
        r.grid.1,
        r.grid.2,
        r.instances_mapped,
        scene.instances.len(),
        ms,
        load_ms
    );
    if let (true, Some(f)) = (r.only_outside, &r.grid_mismatch) {
        line.push_str(&format!("; stadium shell only: {f}"));
    }
    let encoding = if baked.amb_dir_occ {
        mood.map_or(tmf_render::lightmap::DAY_AMBIENT_SUN, crate::mood::ambient_sun)
    } else {
        // TLight: (ambient + lightmap.rgb) x occlusion; same as render-bench.
        LightmapEncoding::Rgb { scale: 1.0 }
    };
    line.push_str(&format!("; {encoding:?}"));
    let atlas = TextureImage {
        format: match baked.atlas.format {
            tmf_lightmap::Format::Bc1 => TexFormat::Bc1,
            tmf_lightmap::Format::Rgba8 => TexFormat::Rgba8,
        },
        width: baked.atlas.width,
        height: baked.atlas.height,
        mips: baked.atlas.mips,
        cube: false,
    };
    let lm = TrackLightmap {
        extras: SceneExtras { mesh_uv1: p.mesh_uv },
        data: LightmapData { atlas, instance_rects: baked.instance_rects, encoding },
    };
    (Some(lm), line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_without_corpus_data_gets_neutral_light() {
        let scene = tmf_render::synth::scene(tmf_render::synth::SynthParams::default());
        let (lm, line) = prepare(Path::new("missing.Replay.Gbx"), Path::new("."), &scene, None, None);
        assert!(lm.is_none());
        assert!(line.contains("corpus"), "{line}");
    }

    /// C15 from `testdata/` against the installed game's cache (read-only).
    #[cfg(feature = "fv")]
    #[test]
    #[ignore = "needs the game data and the shim"]
    fn c15_maps_exactly() {
        use tmf_scene::Simulation;
        let packs = tmf_paths::find_packs(None).expect("Packs");
        let replay = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/C15-Speed_4869.Replay.Gbx");
        let sim = tmf_physics::ForeverSimulation::open(&packs, &replay, tmf_scene::Mode::Replay).unwrap();
        let scene = sim.render_scene().unwrap();
        let extras = sim.render_scene_extras().unwrap();
        let (lm, line) = prepare(&replay, &tmf_paths::game_dir_of(&packs), &scene, extras.as_ref(), None);
        println!("{line}");
        let lm = lm.expect("C15 lightmap");
        assert!(line.contains("49x49 with 2318"), "{line}");
        assert!(!line.contains("stadium shell only"), "{line}");
        assert_eq!(lm.data.instance_rects.len(), scene.instances.len());
        assert_eq!(lm.extras.mesh_uv1.len(), scene.meshes.len());
        // Diagnostic only: instances the old absolute coverage rule would have dropped.
        let atlas = tmf_lightmap::Texture {
            width: lm.data.atlas.width,
            height: lm.data.atlas.height,
            format: tmf_lightmap::Format::Bc1,
            mips: lm.data.atlas.mips.clone(),
        };
        let rgba = atlas.to_rgba8();
        let low = |threshold: u8| {
            scene
                .instances
                .iter()
                .zip(&lm.data.instance_rects)
                .filter(|(_, r)| r[0] > 0.0)
                .filter(|(inst, r)| {
                    let m = &scene.meshes[inst.mesh as usize];
                    let uv = &lm.extras.mesh_uv1[inst.mesh as usize];
                    let tris: Vec<[f32; 2]> = m.indices.iter().map(|&i| uv[i as usize]).collect();
                    let c = tmf_lightmap::coverage_above(&rgba, atlas.width, **r, &tris, threshold);
                    c < tmf_lightmap::prepare::MIN_COVERAGE
                })
                .count()
        };
        println!("below MIN_COVERAGE: {} (texels > 10), {} (texels > 0)", low(10), low(0));
    }
}
