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
    /// Atlas edge asked for by the setting (4k/8k) when no atlas of that size exists yet: an own bake follows.
    pub bake_wanted: Option<u32>,
}

/// Which atlas the session shows and whether an own bake has to follow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    pub show: Option<Source>,
    pub bake: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Game,
    Own,
}

/// The atlas edge the quality setting asks for when it is above the 2k of the game's caches (`TMF_LIGHTMAP_QUALITY`,
/// exported from the setting at start); `None` for 2k and Off, which keep the game's atlas first.
pub fn upgrade_size() -> Option<u32> {
    let q = std::env::var("TMF_LIGHTMAP_QUALITY").ok().and_then(|v| tmf_lightmap::bake::Quality::parse(&v))?;
    // Phones bake 2k only (`bake::start_if_missing`).
    if cfg!(target_os = "android") {
        return None;
    }
    q.size().filter(|&s| s > tmf_lightmap::bake::ATLAS_SIZE)
}

/// Whether a 4k/8k setting replaces the game's own atlas by our bake (off until the bake matches the game's look).
const OWN_BAKE_REPLACES_GAME: bool = false;

/// Atlas selection. Without `wanted` (2k and Off): the game's atlas whenever it exists, regardless of size, so a bake
/// of ours never replaces it; ours only for tracks without a game cache. For a quality above 2k: the game's atlas
/// only if it is already that large, else our own atlas of at least that size, else the game's (or a smaller own
/// one) while the bake of the wanted size runs. `game` and `own` are the largest atlas edges found in the game's
/// caches and in our bake folder.
pub fn plan(wanted: Option<u32>, game: Option<u32>, own: Option<u32>) -> Plan {
    let Some(wanted) = wanted else {
        let show = if game.is_some() { Some(Source::Game) } else if own.is_some() { Some(Source::Own) } else { None };
        return Plan { show, bake: show.is_none() };
    };
    if game.is_some_and(|g| g >= wanted) {
        return Plan { show: Some(Source::Game), bake: false };
    }
    if own.is_some_and(|o| o >= wanted) {
        return Plan { show: Some(Source::Own), bake: false };
    }
    let show = if game.is_some() { Some(Source::Game) } else if own.is_some() { Some(Source::Own) } else { None };
    Plan { show, bake: true }
}

/// Reads per [`plan`]; the second value is the wanted size when a bake has to follow although an atlas is shown.
fn load_planned(
    ident: &tmf_lightmap::MapIdent,
    game_dir: &Path,
    wanted: Option<u32>,
) -> (Result<tmf_lightmap::Lightmap, tmf_lightmap::prepare::Fallback>, Option<u32>) {
    use tmf_lightmap::prepare::Fallback;
    let find = |dirs: &[std::path::PathBuf]| tmf_lightmap::find_cache_files(dirs, &ident.uid, &ident.decoration);
    // Largest first: the first hit is the biggest atlas of its location.
    let game = find(&tmf_lightmap::game_cache_dirs(game_dir));
    let own = tmf_lightmap::bakefile::bake_dir().map(|d| find(&[d])).unwrap_or_default();
    // Our baker is still brighter and flatter than the game's atlases (sunset and night measured), so a higher
    // quality only applies to tracks without a game atlas until the bake matches.
    let wanted = wanted.filter(|_| OWN_BAKE_REPLACES_GAME || game.is_empty());
    let p = plan(wanted, game.first().map(|f| f.info.size), own.first().map(|f| f.info.size));
    let file = match p.show {
        Some(Source::Game) => game.into_iter().next(),
        Some(Source::Own) => own.into_iter().next(),
        None => None,
    };
    let lm = match file {
        Some(f) => tmf_lightmap::load_zip(ident.clone(), &f.path, f.info).map_err(|e| Fallback::NoCache(e.0)),
        None => Err(Fallback::NoCache(format!("no lightmap for {} ({}, {})", ident.name, ident.uid, ident.decoration))),
    };
    let upgrade = if lm.is_ok() && p.bake { wanted } else { None };
    (lm, upgrade)
}

/// One log line for the session log: which atlas is shown (source, size, mood) and what the setting asks for.
pub fn atlas_info(
    lm: Option<(&tmf_lightmap::Lightmap, &tmf_lightmap::MapIdent)>,
    wanted: Option<u32>,
    bake_wanted: Option<u32>,
) -> String {
    let mut s = match lm {
        Some((l, id)) => format!(
            "Lightmap atlas: source {}, size {}, mood {}",
            if tmf_lightmap::bake::is_baked(&l.cache) { "own" } else { "game" },
            l.size(),
            id.decoration
        ),
        None => "Lightmap atlas: none (neutral light)".to_string(),
    };
    match (wanted, bake_wanted) {
        (Some(w), Some(_)) => s.push_str(&format!("; setting {w}: own bake running, swapped in when done")),
        (Some(w), None) => s.push_str(&format!("; setting {w}")),
        _ => {}
    }
    s
}

pub type AtlasRead = std::thread::JoinHandle<AtlasReadResult>;

pub struct PreparedRead {
    pub lightmap: Option<TrackLightmap>,
    pub note: String,
    /// Present when the track has no atlas of the wanted size and a background bake may provide it.
    pub missing_ident: Option<tmf_lightmap::MapIdent>,
    /// Log line about the atlas in use, see [`atlas_info`].
    pub info: String,
}

pub fn start_read(track: &Path, game_dir: &Path, allow_bake_warmup: bool) -> Option<AtlasRead> {
    let (track, game_dir) = (track.to_path_buf(), game_dir.to_path_buf());
    std::thread::Builder::new()
        .name("lightmap-read".into())
        .spawn(move || {
            let t = Instant::now();
            let mut bake_wanted = None;
            let (ident, lm) = match tmf_lightmap::bakefile::ident_for_file(&track) {
                Ok(ident) => {
                    let (lm, bake) = load_planned(&ident, &game_dir, upgrade_size());
                    bake_wanted = bake;
                    if allow_bake_warmup && (lm.is_err() || bake_wanted.is_some()) && ident.environment == "Stadium" {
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
            AtlasReadResult { ident, lm, took, bake_wanted }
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
            bake_wanted: None,
        })
    });
    let t_join = t_join0.elapsed();
    let (ident, lm, took, bake_wanted) = match joined {
        Some(r) if has_corpora => (r.ident, r.lm, r.took, r.bake_wanted),
        _ => (None, Err(Fallback::NoCorpusData), std::time::Duration::ZERO, None),
    };
    let info = atlas_info(lm.as_ref().ok().zip(ident.as_ref()), upgrade_size(), bake_wanted);
    let missing_ident = if lm.is_err() || bake_wanted.is_some() { ident } else { None };
    if crate::session::load_timing_enabled() {
        println!(
            "[load-timing] lightmap::prepare_read: join_wait {:.1} ms, read_thread {:.1} ms",
            t_join.as_secs_f64() * 1e3,
            took.as_secs_f64() * 1e3,
        );
    }
    let t0 = Instant::now().checked_sub(took).unwrap_or_else(Instant::now);
    let (lightmap, note) = convert(lm, t0, scene, extras, mood);
    PreparedRead { lightmap, note, missing_ident, info }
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
    let own = lm.as_ref().is_ok_and(|l| tmf_lightmap::bake::is_baked(&l.cache));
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
    let mut data = LightmapData { atlas, instance_rects: baked.instance_rects, encoding };
    if !own && even_light() {
        data.even_out(scene, &p.mesh_uv);
    }
    let lm = TrackLightmap { extras: SceneExtras { mesh_uv1: p.mesh_uv }, data };
    (Some(lm), line)
}

/// TMVS's switch "Even light on platforms", from the next track on; without the plugin the floors are always evened out.
#[cfg(feature = "mods")]
fn even_light() -> bool {
    tmf_plugins::shader::tmvs_values().is_none_or(|v| v.get("EvenBlockLight") > 0.5)
}

#[cfg(not(feature = "mods"))]
fn even_light() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn higher_quality_prefers_an_own_atlas_of_that_size() {
        // Game cache 2k only: 8k asks for a bake, the game atlas shows meanwhile.
        assert_eq!(plan(Some(8192), Some(2048), None), Plan { show: Some(Source::Game), bake: true });
        // The 8k bake exists: it wins over the game's 2k, no new bake.
        assert_eq!(plan(Some(8192), Some(2048), Some(8192)), Plan { show: Some(Source::Own), bake: false });
        // A smaller own atlas does not satisfy 8k, but shows when the game has none.
        assert_eq!(plan(Some(8192), None, Some(2048)), Plan { show: Some(Source::Own), bake: true });
        assert_eq!(plan(Some(8192), Some(2048), Some(4096)), Plan { show: Some(Source::Game), bake: true });
        // 4k setting with an 8k bake on disk: at least the size asked for.
        assert_eq!(plan(Some(4096), Some(2048), Some(8192)), Plan { show: Some(Source::Own), bake: false });
        // Nothing at all: bake, neutral light until it is done.
        assert_eq!(plan(Some(4096), None, None), Plan { show: None, bake: true });
        // A game cache that is already large enough stays.
        assert_eq!(plan(Some(4096), Some(4096), Some(8192)), Plan { show: Some(Source::Game), bake: false });
    }

    #[test]
    fn default_quality_keeps_the_game_atlas_even_next_to_a_bigger_own_one() {
        assert_eq!(plan(None, Some(2048), Some(8192)), Plan { show: Some(Source::Game), bake: false });
        assert_eq!(plan(None, Some(2048), None), Plan { show: Some(Source::Game), bake: false });
        // No game cache: ours, else a bake as before.
        assert_eq!(plan(None, None, Some(2048)), Plan { show: Some(Source::Own), bake: false });
        assert_eq!(plan(None, None, None), Plan { show: None, bake: true });
    }

    #[test]
    fn quality_setting_maps_to_the_wanted_edge() {
        use tmf_lightmap::bake::Quality;
        let edge = |s: &str| Quality::parse(s).and_then(Quality::size).filter(|&e| e > tmf_lightmap::bake::ATLAS_SIZE);
        assert_eq!(edge("8k"), Some(8192));
        assert_eq!(edge("4k"), Some(4096));
        assert_eq!(edge("2k"), None);
        assert_eq!(edge("off"), None);
    }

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
