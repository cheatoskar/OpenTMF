//! Bakes our own lightmap atlas for a track (layout as TM's cache) and stores it in our cache.
//!
//! Usage: lightmap-bake <map.Challenge.Gbx|.Replay.Gbx> [--mood Day|Sunrise|Sunset|Night]
//!        [--packs <dir>] [--threads n (all cores)] [--no-gpu] [--quality 2k|4k|8k] [--sun N] [--sky N] [--sky-dist m] [--cone deg]
//!        [--filter sun,sky] [--png <dir>] [--compare [--oracle-uv] [--fit-light]] [--no-write]
//!
//! `--compare`: also loads the game's own cache for the map (if TM computed one) and prints the
//! per-channel difference on our texels plus a least-squares fit of the game's texels against our
//! raw terms (calibration of [`tmf_lightmap::Encoding`]); writes side-by-side PNGs.

use std::path::{Path, PathBuf};
use std::time::Instant;

use tmf_lightmap::bake::{BakeOutput, BakeParams, Features};
use tmf_lightmap::{Lightmap, bakefile};
use tmf_scene::{Mode, Simulation};

struct Args {
    map: PathBuf,
    mood: Option<String>,
    packs: Option<PathBuf>,
    threads: usize,
    sun: Option<u32>,
    sky: Option<u32>,
    sky_dist: Option<f32>,
    cone: Option<f32>,
    filter: Option<(u32, u32)>,
    png: Option<PathBuf>,
    compare: bool,
    oracle: bool,
    fit_light: bool,
    write: bool,
    gpu: bool,
    gpu_sun: Option<u32>,
    gpu_sky: Option<u32>,
    sun_res: Option<u32>,
    sky_res: Option<u32>,
    quality: Option<String>,
}

fn args() -> Result<Args, String> {
    let mut it = std::env::args().skip(1);
    let mut a = Args {
        map: PathBuf::new(),
        mood: None,
        packs: None,
        threads: std::thread::available_parallelism().map_or(4, |n| n.get()),
        sun: None,
        sky: None,
        sky_dist: None,
        cone: None,
        filter: None,
        png: None,
        compare: false,
        oracle: false,
        fit_light: false,
        write: true,
        gpu: true,
        gpu_sun: None,
        gpu_sky: None,
        sun_res: None,
        sky_res: None,
        quality: None,
    };
    while let Some(s) = it.next() {
        let mut val = || it.next().ok_or(format!("{s}: value missing"));
        match s.as_str() {
            "--mood" => a.mood = Some(val()?),
            "--packs" => a.packs = Some(val()?.into()),
            "--threads" => a.threads = val()?.parse().map_err(|_| "--threads")?,
            "--sun" => a.sun = Some(val()?.parse().map_err(|_| "--sun")?),
            "--sky" => a.sky = Some(val()?.parse().map_err(|_| "--sky")?),
            "--sky-dist" => a.sky_dist = Some(val()?.parse().map_err(|_| "--sky-dist")?),
            "--cone" => a.cone = Some(val()?.parse().map_err(|_| "--cone")?),
            "--filter" => {
                let v = val()?;
                let (a1, b1) = v.split_once(',').ok_or("--filter sun,sky")?;
                a.filter = Some((a1.parse().map_err(|_| "--filter")?, b1.parse().map_err(|_| "--filter")?));
            }
            "--png" => a.png = Some(val()?.into()),
            "--compare" => a.compare = true,
            "--oracle-uv" => a.oracle = true,
            "--fit-light" => a.fit_light = true,
            "--no-write" => a.write = false,
            "--no-gpu" => a.gpu = false,
            "--gpu-sun" => a.gpu_sun = Some(val()?.parse().map_err(|_| "--gpu-sun")?),
            "--gpu-sky" => a.gpu_sky = Some(val()?.parse().map_err(|_| "--gpu-sky")?),
            "--sun-res" => a.sun_res = Some(val()?.parse().map_err(|_| "--sun-res")?),
            "--sky-res" => a.sky_res = Some(val()?.parse().map_err(|_| "--sky-res")?),
            "--quality" => a.quality = Some(val()?),
            x if x.starts_with("--") => return Err(format!("unknown option {x}")),
            x => a.map = x.into(),
        }
    }
    if a.map.as_os_str().is_empty() {
        return Err("lightmap-bake <map.Challenge.Gbx|.Replay.Gbx> [--mood M] [--compare] [--png dir] [--threads n] [--sun n] [--sky n] [--sky-dist m] [--cone deg] [--no-write]".into());
    }
    Ok(a)
}

fn main() {
    if let Err(e) = run() {
        eprintln!("lightmap-bake: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let a = args()?;
    rayon::ThreadPoolBuilder::new().num_threads(a.threads).build_global().map_err(|e| e.to_string())?;
    let packs = tmf_paths::find_packs(a.packs.as_deref()).ok_or("packs not found (--packs)")?;
    let bytes = std::fs::read(&a.map).map_err(|e| format!("{}: {e}", a.map.display()))?;
    let is_replay = a.map.to_string_lossy().to_ascii_lowercase().ends_with(".replay.gbx");
    let challenge = if is_replay { tmf_lightmap::challenge_from_replay(&bytes).map_err(|e| e.0)? } else { bytes };
    let mut ident = tmf_lightmap::map_ident(&challenge).map_err(|e| e.0)?;
    if let Some(m) = &a.mood {
        ident.decoration = m.clone();
    }
    let mood = tmf_mood::Mood::from_decoration(&ident.decoration)
        .ok_or_else(|| format!("unknown mood {:?}", ident.decoration))?;
    let set = tmf_pak::PackSet::open(&packs).map_err(|e| format!("packs: {e}"))?;
    let (mp, _) = tmf_mood::read::read_mood(&set, &ident.environment, mood);
    drop(set);
    println!(
        "{} ({}, {}), light {:?} ({}), source {:?}",
        ident.name, ident.environment, ident.decoration, mp.light_dir.value,
        if mp.light_is_moon { "moon" } else { "sun" }, mp.light_dir.source
    );

    let t0 = Instant::now();
    let sim = tmf_physics::ForeverSimulation::open(&packs, &a.map, if is_replay { Mode::Replay } else { Mode::Live })
        .map_err(|e| e.0)?;
    let scene = sim.render_scene().map_err(|e| e.0)?;
    let extras = sim.render_scene_extras().map_err(|e| e.0)?.ok_or("shim without scene extras")?;
    drop(sim);
    if std::env::var_os("LM_BAKE_LAYERS").is_some() {
        layers(&scene);
    }
    println!("Scene {:.1} s: {} meshes, {} instances, {} corpora", t0.elapsed().as_secs_f64(), scene.meshes.len(), scene.instances.len(), extras.corpora.len());

    if let Some(path) = std::env::var_os("LM_SET_DUMP") {
        return set_dump(&scene, &extras, &ident, &packs, Path::new(&path));
    }
    let mut p = BakeParams::new(&ident.environment, &ident.decoration, mp.bake_light_dir());
    if let Some(v) = a.sun {
        p.sun_rays = v;
    }
    if let Some(v) = a.sky {
        p.sky_rays = v;
    }
    if let Some(v) = a.sky_dist {
        p.sky_distance = v;
    }
    if let Some(v) = a.cone {
        p.sun_cone_deg = v;
    }
    p.progress = true;
    p.want_features = a.compare || ["LM_BAKE_FIT", "LM_BAKE_ORDER", "LM_BAKE_AT"].iter().any(|k| std::env::var_os(k).is_some());
    p.profile = std::env::var_os("LM_GPU_PROFILE").is_some();
    // Every lamp ray of every texel, to compare against.
    p.lamp_shortcuts = std::env::var_os("LM_LIGHT_FULL").is_none();
    // "<cell in metres>,<cells per side of a coarse one>"
    p.sight_cells = std::env::var("LM_SIGHT").ok().and_then(|v| v.split_once(',').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))));
    p.gpu = a.gpu;
    p.gpu_raster = std::env::var_os("LM_GPU_LEGACY").is_none();
    if let Some(v) = std::env::var("LM_GPU_BUDGET_MB").ok().and_then(|v| v.parse::<u64>().ok()) {
        p.gpu_budget = v << 20;
    }
    if let Some(v) = a.gpu_sun {
        p.gpu_sun_passes = v;
    }
    if let Some(v) = a.gpu_sky {
        p.gpu_sky_dirs = v;
    }
    if let Some(v) = a.sun_res {
        p.gpu_sun_res = v;
    }
    if let Some(v) = a.sky_res {
        p.gpu_sky_res = v;
    }
    if let Some(v) = std::env::var("LM_GPU_BIAS").ok().and_then(|v| v.split_once(',').map(|(a, b)| (a.to_string(), b.to_string()))) {
        p.gpu_bias = (v.0.parse().map_err(|_| "LM_GPU_BIAS")?, v.1.parse().map_err(|_| "LM_GPU_BIAS")?);
    }
    if let Some(v) = std::env::var("LM_GPU_SLAB").ok().and_then(|v| v.parse().ok()) {
        p.gpu_slab = v;
    }
    if let Some(q) = &a.quality {
        p.size = tmf_lightmap::bake::Quality::parse(q).and_then(|q| q.size()).ok_or("--quality 2k|4k|8k")?;
    }
    // Comparison of encodings: round-1 constants, global fit, per material (default).
    match std::env::var("LM_BAKE_RGB").as_deref() {
        Ok("old") => {
            p.material_table = None;
            p.encoding = match ident.decoration.to_ascii_lowercase().as_str() {
                "day" => tmf_lightmap::Encoding::AmbDirOcc { r: [0.58, 0.38, 1.0], g: [0.18, 0.65, 1.0] },
                "sunrise" => tmf_lightmap::Encoding::AmbDirOcc { r: [0.86, 0.105, 1.0], g: [0.07, 0.75, 1.0] },
                "night" => tmf_lightmap::Encoding::Rgb { bias: [0.36, 0.35, 0.34], sun: [0.0; 3], sky: [0.62, 0.61, 0.6], light: [0.0; 3] },
                _ => tmf_lightmap::Encoding::Rgb { bias: [0.33, 0.31, 0.29], sun: [0.17, 0.0, 0.0], sky: [0.4, 0.4, 0.43], light: [0.0; 3] },
            };
        }
        Ok("global") => p.material_table = None,
        _ => {}
    }
    if let Some(c) = std::env::var("LM_BAKE_CULL").ok().and_then(|v| v.parse().ok()) {
        p.sun_cull = c;
    }
    if let Ok(v) = std::env::var("LM_BAKE_SKIP") {
        p.skip_occluders.extend(v.split(',').filter(|s| !s.is_empty()).map(|s| s.to_ascii_lowercase()));
    }
    if let Ok(v) = std::env::var("LM_BAKE_SKY_SKIP") {
        p.sky_skip_occluders.extend(v.split(',').filter(|s| !s.is_empty()).map(|s| s.to_ascii_lowercase()));
    }
    if let Ok(v) = std::env::var("LM_BAKE_LIGHT_SKIP") {
        p.light_skip_occluders = v.split(',').filter(|s| !s.is_empty()).map(|s| s.to_ascii_lowercase()).collect();
    }
    if let Some(c) = std::env::var("LM_BAKE_SKY_CULL").ok().and_then(|v| v.parse().ok()) {
        p.sky_cull = c;
    }
    if let Some(path) = std::env::var_os("LM_BAKE_LIGHTS") {
        p.lights = read_lights(Path::new(&path))?;
        println!("Block lights: {} from {}", p.lights.len(), Path::new(&path).display());
    }
    if let Some((s1, s2)) = a.filter {
        p.sun_filter = s1;
        p.sky_filter = s2;
    }
    let game_dir = tmf_paths::game_dir_of(&packs);
    let game = if a.compare { tmf_lightmap::load_for_ident(&ident, &tmf_lightmap::game_cache_dirs(&game_dir)).ok() } else { None };
    p.fit_light = a.fit_light;
    if a.oracle || a.fit_light {
        p.reference = game.as_ref().map(|g| std::sync::Arc::new(g.atlas.to_rgba8()));
    }
    #[cfg(feature = "gpu")]
    if a.gpu {
        let t = Instant::now();
        tmf_lightmap::gpu::warm_up();
        println!("GPU start (device, pipelines) {:.2} s", t.elapsed().as_secs_f64());
    }
    let t1 = Instant::now();
    let out = tmf_lightmap::bake_scene(&scene, &extras, &ident.uid, &ident.decoration, &p)?;
    let s = &out.stats;
    println!(
        "Bake {:.1} s ({} threads, {}): grid {}x{} with {} cells, {} corpora, {} receivers, {} texels, {} triangles; UV set per mesh {:?}, without {}",
        t1.elapsed().as_secs_f64(), a.threads, gpu_label(s.gpu), s.grid.0, s.grid.1, s.grid.2, s.corpora, s.receivers, s.texels,
        s.occluder_triangles, s.meshes_per_set, s.meshes_without_set
    );
    println!(
        "  Times: setup {:.2} s, BVH {:.2} s, raster {:.2} s, rays {:.2} s ({} sun + {} sky per texel), smoothing {:.2} s, encoding {:.2} s",
        s.t_setup.as_secs_f64(), s.t_bvh.as_secs_f64(), s.t_raster.as_secs_f64(), s.t_trace.as_secs_f64(),
        if s.gpu { p.gpu_sun_passes } else { p.sun_rays }, if s.gpu { p.gpu_sky_dirs } else { p.sky_rays }, s.t_smooth.as_secs_f64(), s.t_encode.as_secs_f64()
    );

    if s.gpu_atlas {
        let list: Vec<String> = s.stages.iter().map(|(n, d)| format!("{n} {:.3}", d.as_secs_f64())).collect();
        println!("  GPU stages ({} strips, {} light tiles, seconds): {}", s.strips, s.light_tiles, list.join(", "));
    }
    {
        let lm = Lightmap { ident: ident.clone(), cache: out.cache.clone(), atlas: out.atlas.clone(), source: PathBuf::new() };
        let t = Instant::now();
        let prep = tmf_lightmap::prepare::prepare(Ok(lm), &scene, Some(&extras), None, false);
        println!("  prepare (map atlas for the renderer): {:.3} s, {} instances lit", t.elapsed().as_secs_f64(), prep.report.instances_mapped);
        let t = Instant::now();
        let planned = tmf_lightmap::prepare::planned_uvs(&scene, &extras, p.outside);
        let other: Vec<usize> = (0..planned.len()).filter(|&i| planned[i] != prep.mesh_uv[i]).collect();
        println!("  UVs planned before the bake: {:.3} s, {} of {} meshes differ {:?}", t.elapsed().as_secs_f64(), other.len(), planned.len(), &other[..other.len().min(8)]);
    }
    if let (Some(path), Some(game)) = (std::env::var_os("LM_BAKE_OWNERS"), &game) {
        owners(&scene, &extras, &out, game, Path::new(&path))?;
    }
    if let Some(path) = std::env::var_os("LM_BAKE_INSTDIAG") {
        instance_diag(&scene, &extras, &out, Path::new(&path))?;
    }
    if let Ok(v) = std::env::var("LM_BAKE_AT") {
        texels_at(&scene, &extras, &out, game.as_ref(), &v)?;
    }
    if let Some(dir) = std::env::var_os("LM_BAKE_DUMP") {
        // Per texel [sun, N.L, sky, 1] after smoothing, atlas order; 0 = no geometry.
        let f = &out.features;
        let mut v = vec![0f32; f.index.len() * 10];
        for (t, &k) in f.index.iter().enumerate() {
            if k != u32::MAX {
                let s = f.samples[k as usize];
                let (p, n) = f.points[k as usize];
                v[t * 10..t * 10 + 10].copy_from_slice(&[s[0], s[1], s[2], 1.0, p[0], p[1], p[2], n[0], n[1], n[2]]);
            }
        }
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let name = format!("{}.{}.{}.f32", ident.uid, ident.decoration, if s.gpu { "gpu" } else { "cpu" });
        std::fs::write(Path::new(&dir).join(name), v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>()).map_err(|e| e.to_string())?;
        if !f.lights.is_empty() {
            let mut v = vec![0f32; f.index.len() * 3];
            for (t, &k) in f.index.iter().enumerate() {
                if let Some(l) = f.lights.get(k as usize) {
                    v[t * 3..t * 3 + 3].copy_from_slice(l);
                }
            }
            let name = format!("{}.{}.lights.f32", ident.uid, ident.decoration);
            std::fs::write(Path::new(&dir).join(name), v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>()).map_err(|e| e.to_string())?;
        }
        // Same atlas order: the game's atlas (RGBA8) and ours, for offline calibration.
        if let Some(g) = &game {
            std::fs::write(Path::new(&dir).join(format!("{}.{}.game.rgba", ident.uid, ident.decoration)), g.atlas.to_rgba8())
                .map_err(|e| e.to_string())?;
            // Per texel: 1 when the mesh's lightmap UV set is the one the game's atlas implies.
            let prepared = tmf_lightmap::prepare::prepare(Ok(g.clone()), &scene, Some(&extras), None, false);
            let agree: Vec<bool> = out
                .mesh_set
                .iter()
                .enumerate()
                .map(|(mi, k)| {
                    let sets = extras.mesh_uv_sets.get(mi);
                    k.zip(sets).is_some_and(|(k, s)| s.get(k).is_some_and(|u| *u == prepared.mesh_uv[mi]))
                })
                .collect();
            let mask: Vec<u8> = f
                .index
                .iter()
                .map(|&k| u8::from(k != u32::MAX && agree.get(f.mesh[k as usize] as usize).copied().unwrap_or(false)))
                .collect();
            std::fs::write(Path::new(&dir).join(format!("{}.{}.agree.u8", ident.uid, ident.decoration)), mask)
                .map_err(|e| e.to_string())?;
        }
        std::fs::write(Path::new(&dir).join(format!("{}.{}.ours.rgba", ident.uid, ident.decoration)), &out.atlas.mips[0])
            .map_err(|e| e.to_string())?;
        let mats: Vec<String> = f
            .index
            .iter()
            .map(|&k| if k == u32::MAX { "-1".to_string() } else { f.material[k as usize].to_string() })
            .collect();
        let names: Vec<String> = scene.materials.iter().map(|m| m.source_path.clone()).collect();
        std::fs::write(Path::new(&dir).join(format!("{}.{}.mat.txt", ident.uid, ident.decoration)), mats.join("\n"))
            .map_err(|e| e.to_string())?;
        std::fs::write(Path::new(&dir).join(format!("{}.{}.matnames.txt", ident.uid, ident.decoration)), names.join("\n"))
            .map_err(|e| e.to_string())?;
    }
    if s.estimated_tiles {
        println!("  cell count per corpus estimated from the UVs (shim without PreLightGenTileCountU for this environment)");
    }
    if s.texels == 0 {
        return Err("nothing to bake (no lightmap receivers)".into());
    }
    if a.write {
        let dir = bakefile::bake_dir().ok_or("no cache folder")?;
        let path = dir.join(bakefile::file_name(&ident.uid, &ident.decoration));
        bakefile::write_zip(&path, &out.cache, &out.atlas).map_err(|e| e.0)?;
        println!("Cache: {}", path.display());
    }
    let png_dir = a.png.clone().or_else(|| tmf_paths::cache_dir().map(|d| d.join("lightmap-bake").join("png")));
    let tag = format!("{}.{}", ident.uid, ident.decoration);
    if let Some(d) = &png_dir {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        let f = d.join(format!("{tag}.png"));
        save_rgb(&f, &out.atlas.mips[0], p.size, p.size)?;
        println!("PNG: {}", f.display());
    }

    if p.reference.is_some() {
        println!("  UV set chosen by game atlas; heuristic matches for {} of {} meshes", s.reference_agree.0, s.reference_agree.1);
    }
    if a.compare {
        match &game {
            Some(game) => compare(&out, game, &scene, &extras, png_dir.as_deref(), &tag)?,
            None => println!("Comparison: no game cache"),
        }
    }
    if let Some(game) = &game {
        let shifts = [-3, -2, -1, 0, 1, 2, 3];
        let (n, prof) = tmf_lightmap::order::shift_profile(&out.features, &out.table, &out.mapping, &game.atlas.to_rgba8(), &shifts);
        let txt: Vec<String> = shifts.iter().zip(&prof).map(|(s, v)| format!("{s:+}: {v:.3}")).collect();
        println!("  Allocation order: correlation per cell with the game cell shifted by n places ({n} cells): {}", txt.join(", "));
    }
    if let (Some(dir), Some(game)) = (std::env::var_os("LM_BAKE_ORDER"), &game) {
        order_dump(&out, game, &extras, Path::new(&dir), &tag)?;
    }
    Ok(())
}

/// `LM_SET_DUMP=<file>`: appends, per mesh the game's own atlas maps, `material \t chosen set \t number of sets`
/// (source of `uv_set_table`).
/// `BLK BlockLight { pos: Vec3(..), dir: Vec3(..), diffuse: [..], radius: .., cos_inner: .., cos_outer: .. }` lines
/// of `render-bench` with `BLKDUMP=1`.
fn read_lights(path: &Path) -> Result<Vec<tmf_lightmap::BakeLight>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let nums = |s: &str, key: &str| -> Option<Vec<f32>> {
        let i = s.find(key)? + key.len();
        let rest = &s[i..];
        let end = rest.find([')', ']'])?;
        rest[..end].split(',').map(|v| v.trim().parse().ok()).collect()
    };
    let one = |s: &str, key: &str| -> Option<f32> {
        let i = s.find(key)? + key.len();
        s[i..].split([',', ' ', '}']).find(|v| !v.is_empty())?.parse().ok()
    };
    let mut out = Vec::new();
    for l in text.lines().filter(|l| l.starts_with("BLK ")) {
        let parsed = (|| {
            let v3 = |v: Vec<f32>| -> Option<[f32; 3]> { v.try_into().ok() };
            Some(tmf_lightmap::BakeLight {
                pos: v3(nums(l, "pos: Vec3(")?)?,
                dir: v3(nums(l, "dir: Vec3(")?)?,
                color: v3(nums(l, "diffuse: [")?)?,
                radius: one(l, "radius: ")?,
                cos_inner: one(l, "cos_inner: ")?,
                cos_outer: one(l, "cos_outer: ")?,
                source_size: one(l, "source_size: ").unwrap_or(0.0),
            })
        })();
        out.push(parsed.ok_or_else(|| format!("unreadable light line: {l}"))?);
    }
    Ok(out)
}

fn set_dump(
    scene: &tmf_scene::RenderScene,
    extras: &tmf_scene::RenderSceneExtras,
    ident: &tmf_lightmap::MapIdent,
    packs: &Path,
    path: &Path,
) -> Result<(), String> {
    use std::io::Write;
    let game_dir = tmf_paths::game_dir_of(packs);
    let game = tmf_lightmap::load_for_ident(ident, &tmf_lightmap::game_cache_dirs(&game_dir)).map_err(|e| e.0)?;
    let prep = tmf_lightmap::prepare::prepare(Ok(game), scene, Some(extras), None, false);
    let Ok(baked) = &prep.baked else { return Err("game atlas does not map".into()) };
    let mut first_inst = vec![None; scene.meshes.len()];
    for (i, inst) in scene.instances.iter().enumerate() {
        if baked.instance_rects[i][0] > 0.0 && first_inst[inst.mesh as usize].is_none() {
            first_inst[inst.mesh as usize] = Some(i);
        }
    }
    let mut out = String::new();
    for (mi, fi) in first_inst.iter().enumerate() {
        let Some(i) = *fi else { continue };
        let sets = tmf_lightmap::prepare::uv_sets(scene, Some(extras), mi);
        // Several sets can hold the same coordinates: all of them count as the game's choice.
        let same: Vec<String> = sets.iter().enumerate().filter(|(_, s)| **s == prep.mesh_uv[mi]).map(|(k, _)| k.to_string()).collect();
        if same.is_empty() {
            continue;
        }
        let mat = &scene.materials[scene.instances[i].material as usize].source_path;
        let mesh = &scene.meshes[mi];
        let tiles = extras
            .instance_corpus
            .get(i)
            .copied()
            .flatten()
            .map(|c| &extras.corpora[c as usize])
            .map_or(1, |c| if c.outside { 1 } else { c.tile_count_u.unwrap_or(1).max(1) });
        let own = tmf_lightmap::bake::baked_uv_set(mat, &sets, &mesh.indices, mesh.vertices.len(), tiles);
        let metrics = tmf_lightmap::bake::uv_set_metrics(&sets, &mesh.indices, mesh.vertices.len(), tiles);
        out += &format!("{}\t{}\t{}\t{}\t{}\t{:?}\t{:?}\n", mat, same.join(","), sets.len(), ident.name, mi, own, metrics);
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(|e| e.to_string())?;
    f.write_all(out.as_bytes()).map_err(|e| e.to_string())?;
    println!("Set dump: {} meshes", out.lines().count());
    Ok(())
}

fn gpu_label(used: bool) -> String {
    #[cfg(feature = "gpu")]
    if used {
        let name = tmf_lightmap::gpu::GpuBaker::shared().map(|g| g.adapter_name.clone()).unwrap_or_default();
        return format!("GPU {name}");
    }
    let _ = used;
    "CPU rays".into()
}

fn save_rgb(path: &Path, rgba: &[u8], w: u32, h: u32) -> Result<(), String> {
    let rgb: Vec<u8> = rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
    image::save_buffer(path, &rgb, w, h, image::ExtendedColorType::Rgb8).map_err(|e| e.to_string())
}

/// Least squares `y ≈ X·b` (normal equations, small n).
fn lstsq(rows: &[(Vec<f64>, f64)]) -> Vec<f64> {
    let n = rows.first().map_or(0, |r| r.0.len());
    let mut a = vec![vec![0.0; n + 1]; n];
    for (x, y) in rows {
        for i in 0..n {
            for j in 0..n {
                a[i][j] += x[i] * x[j];
            }
            a[i][n] += x[i] * y;
        }
    }
    for i in 0..n {
        let piv = (i..n).max_by(|&p, &q| a[p][i].abs().total_cmp(&a[q][i].abs())).unwrap_or(i);
        a.swap(i, piv);
        let d = a[i][i];
        if d.abs() < 1e-12 {
            continue;
        }
        for v in &mut a[i][i..=n] {
            *v /= d;
        }
        for k in 0..n {
            if k != i {
                let f = a[k][i];
                let pivot_row = a[i].clone();
                for (v, p) in a[k][i..=n].iter_mut().zip(&pivot_row[i..=n]) {
                    *v -= f * p;
                }
            }
        }
    }
    a.iter().map(|r| r[n]).collect()
}

/// `LM_BAKE_OWNERS=<file>`: appends, per material and block kind, how many atlas texels only that material's meshes
/// cover (their lightmap UV set) and how many of those the game left black, i.e. never wrote.
fn owners(scene: &tmf_scene::RenderScene, extras: &tmf_scene::RenderSceneExtras, out: &BakeOutput, game: &Lightmap, path: &Path) -> Result<(), String> {
    use std::io::Write;
    const NONE: u32 = u32::MAX;
    const MANY: u32 = u32::MAX - 1;
    let size = game.atlas.width as usize;
    let rects = tmf_lightmap::instance_rects(&out.mapping, &out.table.instance_corpus);
    let mut owner = vec![NONE; size * size];
    let corpus = |i: usize| out.table.instance_corpus.get(i).copied().flatten().map(|c| &out.table.corpora[c as usize]);
    let mut uv_of: std::collections::HashMap<u32, Option<Vec<[f32; 2]>>> = Default::default();
    for (i, it) in scene.instances.iter().enumerate() {
        let (Some(c), Some(r)) = (corpus(i), rects.get(i).filter(|r| r[0] > 0.0 && it.lod_level == 0)) else { continue };
        let mesh = &scene.meshes[it.mesh as usize];
        let uv = uv_of.entry(it.mesh).or_insert_with(|| {
            let sets = tmf_lightmap::prepare::uv_sets(scene, Some(extras), it.mesh as usize);
            let tiles = if c.outside { 1 } else { c.tile_count_u.max(1) };
            let name = &scene.materials[it.material as usize].source_path;
            tmf_lightmap::bake::baked_uv_set(name, &sets, &mesh.indices, mesh.vertices.len(), tiles).map(|k| sets[k].clone())
        });
        let Some(uv) = uv else { continue };
        for t in mesh.indices.as_chunks::<3>().0 {
            let px = t.map(|k| {
                let q = uv[k as usize];
                [(q[0] * r[0] + r[2]) * size as f32, (q[1] * r[1] + r[3]) * size as f32]
            });
            tmf_lightmap::bake::raster_tri(px, size, size, |x, y, _| {
                let o = &mut owner[y * size + x];
                *o = if *o == NONE || *o == it.material { it.material } else { MANY };
            });
        }
    }
    let px = game.atlas.to_rgba8();
    let mut n = vec![[0u64; 2]; scene.materials.len()];
    for (o, p) in owner.iter().zip(px.as_chunks::<4>().0) {
        if *o < MANY {
            let e = &mut n[*o as usize];
            e[0] += 1;
            e[1] += u64::from(p[0].max(p[1]).max(p[2]) == 0);
        }
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(|e| e.to_string())?;
    for (m, [all, black]) in scene.materials.iter().zip(n).filter(|(_, n)| n[0] > 0) {
        writeln!(f, "{}	{}	{all}	{black}", game.cache.decoration, m.source_path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// `LM_BAKE_AT=<x0,x1,y0,y1,z0,z1,file>`: every surface that maps to a texel seen inside that box (metres), one line per
/// texel and surface, with the point the bake took for the texel, its terms, our colour and the game's.
fn texels_at(scene: &tmf_scene::RenderScene, extras: &tmf_scene::RenderSceneExtras, out: &BakeOutput, game: Option<&Lightmap>, arg: &str) -> Result<(), String> {
    use std::fmt::Write;
    let v: Vec<&str> = arg.splitn(7, ',').collect();
    let b: Vec<f32> = v.iter().take(6).filter_map(|s| s.parse().ok()).collect();
    let (6, Some(file)) = (b.len(), v.get(6)) else { return Err("LM_BAKE_AT=x0,x1,y0,y1,z0,z1,file".into()) };
    let size = out.atlas.width as usize;
    let rects = tmf_lightmap::instance_rects(&out.mapping, &out.table.instance_corpus);
    let mut uv_of: std::collections::HashMap<u32, Vec<[f32; 2]>> = Default::default();
    let mut hits: Vec<(usize, usize, usize, [f32; 3])> = Vec::new();
    for (i, it) in scene.instances.iter().enumerate() {
        let (Some(set), Some(r)) = (out.mesh_set[it.mesh as usize], rects.get(i).filter(|r| r[0] > 0.0 && it.lod_level == 0)) else { continue };
        let mesh = &scene.meshes[it.mesh as usize];
        let uv = uv_of.entry(it.mesh).or_insert_with(|| tmf_lightmap::prepare::uv_sets(scene, Some(extras), it.mesh as usize).swap_remove(set));
        for (ti, t) in mesh.indices.as_chunks::<3>().0.iter().enumerate() {
            let px = t.map(|k| {
                let q = uv[k as usize];
                [(q[0] * r[0] + r[2]) * size as f32, (q[1] * r[1] + r[3]) * size as f32]
            });
            let m = &it.transform;
            let w = t.map(|k| {
                let p = mesh.vertices[k as usize].position;
                [0, 1, 2].map(|c| m[0][c] * p[0] + m[1][c] * p[1] + m[2][c] * p[2] + m[3][c])
            });
            tmf_lightmap::bake::raster_tri(px, size, size, |x, y, l| {
                hits.push((y * size + x, i, ti, [0, 1, 2].map(|c| w[0][c] * l[0] + w[1][c] * l[1] + w[2][c] * l[2])));
            });
        }
    }
    let inside = |p: &[f32; 3]| (0..3).all(|c| p[c] >= b[2 * c] && p[c] <= b[2 * c + 1]);
    let wanted: std::collections::HashSet<usize> = hits.iter().filter(|h| inside(&h.3)).map(|h| h.0).collect();
    hits.retain(|h| wanted.contains(&h.0));
    hits.sort_by_key(|h| (h.0, h.1, h.2));
    let gpx = game.map(|g| g.atlas.to_rgba8());
    let f = &out.features;
    let mut s = String::from("tx\tty\tinst\tmesh\ttri\tset\tmaterial\tx\ty\tz\tbaked_x\tbaked_y\tbaked_z\tnx\tny\tnz\tsun\tndl\tsky\tlamp\tr\tg\tb\tgr\tgg\tgb\tsolid\n");
    for (t, i, ti, p) in hits {
        let it = &scene.instances[i];
        let k = f.index.get(t).copied().filter(|&k| k != u32::MAX).map(|k| k as usize);
        let (q, n) = k.map_or(([f32::NAN; 3], [0.0; 3]), |k| f.points[k]);
        let e = k.map_or([0.0; 3], |k| f.samples[k]);
        let lamp = k.and_then(|k| f.lights.get(k)).map_or(0.0, |l| l[1]);
        let c = &out.atlas.mips[0][t * 4..];
        let g = gpx.as_ref().map_or([0; 3], |g| [g[t * 4], g[t * 4 + 1], g[t * 4 + 2]]);
        let m = scene.materials[it.material as usize].source_path.rsplit(['\\', '/']).next().unwrap_or("");
        let solid = extras.instance_corpus.get(i).copied().flatten().map_or("", |c| extras.corpora[c as usize].solid_path.as_str());
        writeln!(
            s,
            "{}\t{}\t{i}\t{}\t{ti}\t{}\t{m}\t{:.2}\t{:.2}\t{:.2}\t{:.2}\t{:.2}\t{:.2}\t{:.2}\t{:.2}\t{:.2}\t{:.3}\t{:.3}\t{:.3}\t{lamp:.3}\t{}\t{}\t{}\t{}\t{}\t{}\t{solid}",
            t % size, t / size, it.mesh, out.mesh_set[it.mesh as usize].unwrap_or(9),
            p[0], p[1], p[2], q[0], q[1], q[2], n[0], n[1], n[2], e[0], e[1], e[2], c[0], c[1], c[2], g[0], g[1], g[2]
        )
        .unwrap();
    }
    std::fs::write(file, s).map_err(|e| e.to_string())
}

/// `LM_BAKE_ORDER=<dir>`: block table with our cells, our raw (undilated) terms and the game atlas,
/// for matching cells against the game (allocation order).
fn order_dump(out: &BakeOutput, game: &Lightmap, extras: &tmf_scene::RenderSceneExtras, dir: &Path, tag: &str) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut tsv = String::from("# idx outside tiles cx cy cz hx hy hz cellx celly solid
");
    let mut scene_idx = Vec::new();
    for (i, c) in extras.corpora.iter().enumerate() {
        if c.tile_count_u.unwrap_or(0) > 0 {
            scene_idx.push(i);
        }
    }
    for (i, b) in out.table.corpora.iter().enumerate() {
        let (x, y) = out.mapping.cells[i].map_or((-1, -1), |(x, y)| (x as i64, y as i64));
        let solid = scene_idx.get(i).and_then(|&k| extras.corpora.get(k)).map_or("", |c| c.solid_path.as_str());
        tsv += &format!(
            "{i}	{}	{}	{:e}	{:e}	{:e}	{:e}	{:e}	{:e}	{x}	{y}	{solid}
",
            b.outside as u8, b.tile_count_u, b.center[0], b.center[1], b.center[2], b.half_extents[0], b.half_extents[1], b.half_extents[2]
        );
    }
    std::fs::write(dir.join(format!("{tag}.blocks.tsv")), tsv).map_err(|e| e.to_string())?;
    let f = &out.features;
    let n = (f.size * f.size) as usize;
    let mut raw = vec![0u8; n * 4];
    for (t, &si) in f.index.iter().enumerate() {
        if si != u32::MAX {
            let s = f.samples[si as usize];
            raw[t * 4..t * 4 + 4].copy_from_slice(&[(s[2] * 254.0) as u8 + 1, (s[0] * 254.0) as u8 + 1, 255, 255]);
        }
    }
    save_rgb(&dir.join(format!("{tag}.ours-raw.png")), &raw, f.size, f.size)?;
    let g = game.atlas.to_rgba8();
    save_rgb(&dir.join(format!("{tag}.game.png")), &g, f.size, f.size)?;
    println!("Order data: {}", dir.display());
    Ok(())
}

fn compare(
    out: &BakeOutput,
    game: &Lightmap,
    scene: &tmf_scene::RenderScene,
    extras: &tmf_scene::RenderSceneExtras,
    png: Option<&Path>,
    tag: &str,
) -> Result<(), String> {
    // Our UV set choice against the one picked with the game's atlas.
    let prepared = tmf_lightmap::prepare::prepare(Ok(game.clone()), scene, Some(extras), None, false);
    let (mut same, mut differ, mut only_ours) = (0, 0, 0);
    let diag = std::env::var_os("LM_BAKE_UVDIAG").is_some();
    let mut by_mat: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    let mut learn = String::new();
    let grgba = game.atlas.to_rgba8();
    for (mi, k) in out.mesh_set.iter().enumerate() {
        let sets = extras.mesh_uv_sets.get(mi);
        let game_k = sets.and_then(|s| s.iter().position(|u| *u == prepared.mesh_uv[mi]));
        if out.mesh_metrics[mi].is_empty() {
            continue;
        }
        if let Some(m) = scene.instances.iter().find(|i| i.mesh as usize == mi).and_then(|i| scene.materials.get(i.material as usize)) {
            let fmt = |v: Option<usize>| v.map_or("-".to_string(), |v| v.to_string());
            // Per set: share of its triangles on clearly lit game texels (first instance with a rect).
            let cover: Vec<String> = match (&prepared.baked, sets) {
                (Ok(b), Some(sets)) => {
                    let rect = scene
                        .instances
                        .iter()
                        .enumerate()
                        .filter(|(_, i)| i.mesh as usize == mi)
                        .map(|(k, _)| b.instance_rects[k])
                        .find(|r| r[0] > 0.0);
                    match rect {
                        Some(r) => sets
                            .iter()
                            .map(|u| {
                                let tris = tmf_lightmap::prepare::sample_triangles(u, &scene.meshes[mi].indices);
                                format!("{:.3}", tmf_lightmap::coverage_above(&grgba, b.atlas.width, r, &tris, 10))
                            })
                            .collect(),
                        None => Vec::new(),
                    }
                }
                _ => Vec::new(),
            };
            let same_as_game: Vec<String> = sets.map_or(Vec::new(), |s| {
                s.iter().enumerate().filter(|(_, u)| **u == prepared.mesh_uv[mi]).map(|(j, _)| j.to_string()).collect()
            });
            learn += &format!(
                "{}	{mi}	{}	{}	{}	{}	{}
",
                m.source_path,
                fmt(game_k),
                fmt(*k),
                sets.map_or(0, |s| s.len()),
                same_as_game.join(","),
                cover.join(",")
            );
        }
        match (*k, game_k) {
            (Some(k), Some(g)) if k == g => same += 1,
            (Some(_), None) => only_ours += 1,
            _ => differ += 1,
        }
        if diag {
            let mat = scene
                .instances
                .iter()
                .find(|i| i.mesh as usize == mi)
                .and_then(|i| scene.materials.get(i.material as usize))
                .map_or("?".into(), |m| m.source_path.rsplit(['\\', '/']).next().unwrap_or("").to_string());
            let m: Vec<String> = out.mesh_metrics[mi]
                .iter()
                .map(|v| v.map_or("-".into(), |(o, u)| format!("{o:.2}/{u:.2}")))
                .collect();
            by_mat.entry(mat).or_default().push(format!("{k:?}~{game_k:?} [{}]", m.join(" ")));
        }
    }
    if let Some(d) = std::env::var_os("LM_BAKE_FIT") {
        // Per material normal equations of `game = b0 + b1·sky + b2·sun·max(N·L, 0) + b3·sun` per channel (0..1),
        // only texels of meshes whose UV set matches the one chosen with the game atlas.
        let agree: Vec<bool> = out
            .mesh_set
            .iter()
            .enumerate()
            .map(|(mi, k)| {
                let sets = extras.mesh_uv_sets.get(mi);
                k.zip(sets).is_some_and(|(k, s)| s.get(k).is_some_and(|u| *u == prepared.mesh_uv[mi]))
            })
            .collect();
        let f = &out.features;
        let mut acc: std::collections::BTreeMap<u32, [f64; 1 + 16 + 12]> = Default::default();
        for (t, &si) in f.index.iter().enumerate() {
            if si == u32::MAX || !agree.get(f.mesh[si as usize] as usize).copied().unwrap_or(false) {
                continue;
            }
            let [sun, ndl, sky] = f.samples[si as usize];
            let x = [1.0f64, sky as f64, (sun * ndl.max(0.0)) as f64, sun as f64];
            let e = acc.entry(f.material[si as usize]).or_insert([0.0; 1 + 16 + 12]);
            e[0] += 1.0;
            for i in 0..4 {
                for j in 0..4 {
                    e[1 + i * 4 + j] += x[i] * x[j];
                }
                for c in 0..3 {
                    e[17 + i * 3 + c] += x[i] * grgba[t * 4 + c] as f64 / 255.0;
                }
            }
        }
        let mut txt = String::new();
        for (m, e) in acc {
            let path = scene.materials.get(m as usize).map_or("?", |m| m.source_path.as_str());
            let v: Vec<String> = e.iter().map(|x| format!("{x:.6e}")).collect();
            txt += &format!("{path}	{}
", v.join("	"));
        }
        let d = Path::new(&d);
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        std::fs::write(d.join(format!("{tag}.fit.tsv")), txt).map_err(|e| e.to_string())?;
    }
    if let Some(d) = std::env::var_os("LM_BAKE_UVLEARN") {
        let d = Path::new(&d);
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        std::fs::write(d.join(format!("{tag}.uv.tsv")), learn).map_err(|e| e.to_string())?;
    }
    for (mat, v) in &by_mat {
        println!("  UV {mat}: {}", v.iter().take(4).cloned().collect::<Vec<_>>().join("; "));
    }
    println!(
        "  UV set as chosen with the game atlas: {same} meshes same, {differ} different ({only_ours} without comparison); game mapping {:?}",
        prepared.report.meshes_per_set
    );
    let f: &Features = &out.features;
    let size = f.size as usize;
    if game.atlas.width as usize != size {
        return Err(format!("game atlas {} instead of {size}", game.atlas.width));
    }
    let g = game.atlas.to_rgba8();
    let ours = &out.atlas.mips[0];
    let gc = game.cache.map().map(|m| (m.cols, m.rows, m.used));
    println!(
        "Comparison with {} (flag RG {}): game grid {:?}, ours {:?}",
        game.source.display(), game.cache.flag, gc, out.stats.grid
    );
    if gc != Some(out.stats.grid) {
        println!("  grid differs: comparison not texel-exact");
    }
    let mut n = 0usize;
    let mut black = 0usize;
    let mut sum_abs = [0f64; 3];
    let mut sum_bias = [0f64; 3];
    let mut mean_g = [0f64; 3];
    let mut rows: [Vec<(Vec<f64>, f64)>; 3] = Default::default();
    let mut rows_ndl: Vec<(Vec<f64>, f64)> = Vec::new();
    for (t, &s) in f.index.iter().enumerate() {
        if s == u32::MAX {
            continue;
        }
        let gp = &g[t * 4..t * 4 + 3];
        if gp.iter().all(|&c| c == 0) {
            black += 1;
            continue;
        }
        n += 1;
        let [sun, ndl, sky] = f.samples[s as usize];
        for c in 0..3 {
            let d = ours[t * 4 + c] as f64 - gp[c] as f64;
            sum_abs[c] += d.abs();
            sum_bias[c] += d;
            mean_g[c] += gp[c] as f64;
        }
        if t % 7 == 0 {
            let (sun, ndl, sky) = (sun as f64, ndl as f64, sky as f64);
            let direct = sun * ndl.max(0.0);
            for c in 0..3 {
                let x = if game.cache.flag {
                    match c {
                        0 => vec![1.0, sky],
                        _ => vec![1.0, sun],
                    }
                } else {
                    vec![1.0, direct, sky]
                };
                rows[c].push((x, gp[c] as f64 / 255.0));
            }
            rows_ndl.push((vec![1.0, direct], gp[1] as f64 / 255.0));
        }
    }
    let nn = n.max(1) as f64;
    {
        // Per atlas cell: does our content line up with the game's? (Allocation-order differences
        // shift whole cells; the texel MAE then mixes up two unrelated blocks.)
        let (cols, rows) = (out.stats.grid.0, out.stats.grid.1);
        let (xs, ws) = tmf_lightmap::alloc::cell_edges(cols, size as u32);
        let (ys, hs) = tmf_lightmap::alloc::cell_edges(rows, size as u32);
        let lum = |p: &[u8]| p[0] as f64 + p[1] as f64 + p[2] as f64;
        let (mut aligned, mut shifted, mut flat) = (0, 0, 0);
        let mut acc = [0f64; 4]; // n, |dR|, |dG|, |dB|
        for (cy, (&y0, &h)) in ys.iter().zip(&hs).enumerate() {
            for (cx, (&x0, &w)) in xs.iter().zip(&ws).enumerate() {
                let _ = (cx, cy);
                let mut v: Vec<(f64, f64, usize)> = Vec::new();
                for y in y0 + 1..y0 + h - 1 {
                    for x in x0 + 1..x0 + w - 1 {
                        let t = y as usize * size + x as usize;
                        if f.index[t] != u32::MAX && g[t * 4..t * 4 + 3].iter().any(|&c| c > 0) {
                            v.push((lum(&ours[t * 4..t * 4 + 3]), lum(&g[t * 4..t * 4 + 3]), t));
                        }
                    }
                }
                if v.len() < 64 {
                    continue;
                }
                let m = v.len() as f64;
                let (ma, mb) = (v.iter().map(|e| e.0).sum::<f64>() / m, v.iter().map(|e| e.1).sum::<f64>() / m);
                let (mut sab, mut saa, mut sbb) = (0.0, 0.0, 0.0);
                for e in &v {
                    sab += (e.0 - ma) * (e.1 - mb);
                    saa += (e.0 - ma) * (e.0 - ma);
                    sbb += (e.1 - mb) * (e.1 - mb);
                }
                let (sa, sb) = ((saa / m).sqrt(), (sbb / m).sqrt());
                let ok = if sa < 12.0 || sb < 12.0 {
                    flat += 1;
                    true
                } else {
                    let r = sab / (saa * sbb).sqrt();
                    if r > 0.3 { aligned += 1 } else { shifted += 1 }
                    r > 0.3
                };
                if ok {
                    for e in &v {
                        acc[0] += 1.0;
                        for c in 0..3 {
                            acc[1 + c] += (ours[e.2 * 4 + c] as f64 - g[e.2 * 4 + c] as f64).abs();
                        }
                    }
                }
            }
        }
        println!(
            "  Cells: {aligned} aligned (correlation > 0.3), {flat} flat, {shifted} unrelated (content differs); mean deviation without the latter R {:.1}, G {:.1}, B {:.1} /255",
            acc[1] / acc[0].max(1.0), acc[2] / acc[0].max(1.0), acc[3] / acc[0].max(1.0)
        );
    }
    {
        let m = f.samples.len().max(1) as f64;
        let mean = |k: usize| f.samples.iter().map(|s| s[k] as f64).sum::<f64>() / m;
        let lit = f.samples.iter().filter(|s| s[1] > 0.0).count() as f64 / m;
        println!("  our terms: sun {:.3}, N·L {:.3} (>0: {:.1} %), sky {:.3}", mean(0), mean(1), lit * 100.0, mean(2));
        // Game channel means per bin of our terms (robust against a few mismapped texels).
        let mut bins = [[0f64; 5]; 10]; // count, game R, game G, game B, (unused)
        let mut sbins = [[0f64; 4]; 2];
        let mut gvals: [Vec<u8>; 2] = Default::default();
        let mut gback: Vec<u8> = Vec::new();
        let mut gflat: [Vec<u8>; 2] = Default::default();
        let mut rvals: [Vec<u8>; 3] = Default::default();
        for (t, &si) in f.index.iter().enumerate() {
            if si == u32::MAX || g[t * 4..t * 4 + 3].iter().all(|&c| c == 0) {
                continue;
            }
            let s = f.samples[si as usize];
            if s[1] < -0.1 {
                gback.push(g[t * 4 + 1]);
            }
            if f.points[si as usize].1[1] > 0.95 && (s[0] == 0.0 || s[0] == 1.0) {
                gflat[s[0] as usize].push(g[t * 4 + 1]);
            }
            let sb = if s[2] < 0.1 { 0 } else if s[2] > 0.9 { 2 } else { 1 };
            rvals[sb].push(g[t * 4]);
            let b = &mut bins[((s[2] * 10.0) as usize).min(9)];
            b[0] += 1.0;
            for c in 0..3 {
                b[1 + c] += g[t * 4 + c] as f64;
            }
            if s[1] > 0.3 && (s[0] == 0.0 || s[0] == 1.0) {
                gvals[s[0] as usize].push(g[t * 4 + 1]);
                let b = &mut sbins[s[0] as usize];
                b[0] += 1.0;
                for c in 0..3 {
                    b[1 + c] += g[t * 4 + c] as f64;
                }
            }
        }
        let row = |b: &[f64]| format!("n {:>7}, game {:.0}/{:.0}/{:.0}", b[0], b[1] / b[0].max(1.0), b[2] / b[0].max(1.0), b[3] / b[0].max(1.0));
        for (i, b) in bins.iter().enumerate() {
            println!("    sky {:.1}..{:.1}: {}", i as f32 / 10.0, (i + 1) as f32 / 10.0, row(b));
        }
        let pct = |v: &mut Vec<u8>| {
            v.sort_unstable();
            let q = |f: f64| v.get(((v.len() as f64 - 1.0) * f) as usize).copied().unwrap_or(0);
            format!("{}/{}/{}/{}/{}", q(0.1), q(0.25), q(0.5), q(0.75), q(0.9))
        };
        println!("    percentiles 10/25/50/75/90: G shadow {}, G sun {}", pct(&mut gvals[0]), pct(&mut gvals[1]));
        println!("    percentiles G facing away (N·L < -0.1): {} (n {}); horizontal shadow {}, sun {}", pct(&mut gback), gback.len(), pct(&mut gflat[0]), pct(&mut gflat[1]));
        println!("    percentiles R: sky<0.1 {}, mid {}, >0.9 {}", pct(&mut rvals[0]), pct(&mut rvals[1]), pct(&mut rvals[2]));
        println!("    N·L > 0.3 in shadow: {}", row(&sbins[0]));
        println!("    N·L > 0.3 in sun: {}", row(&sbins[1]));
        if std::env::var_os("LM_BAKE_MATDIAG").is_some() {
            // per material: texels, mean sky, mean sun, mean game luminance
            let mut acc: std::collections::BTreeMap<u32, [f64; 5]> = Default::default();
            for (t, &si) in f.index.iter().enumerate() {
                if si == u32::MAX {
                    continue;
                }
                let s = f.samples[si as usize];
                let e = acc.entry(f.material[si as usize]).or_default();
                e[0] += 1.0;
                e[1] += s[2] as f64;
                e[2] += s[0] as f64;
                e[3] += (g[t * 4] as f64 + g[t * 4 + 1] as f64 + g[t * 4 + 2] as f64) / 3.0;
                e[4] += s[1].max(0.0) as f64;
            }
            let mut v: Vec<_> = acc.into_iter().collect();
            v.sort_by(|a, b| b.1[0].total_cmp(&a.1[0]));
            if let Ok(pat) = std::env::var("LM_BAKE_DUMP") {
                let mut n = 0;
                for (k, &m) in f.material.iter().enumerate() {
                    if scene.materials.get(m as usize).is_some_and(|m| m.source_path.contains(&pat)) && n < 6 {
                        println!("    {pat} #{k}: {:?} terms {:?}", f.points[k], f.samples[k]);
                        n += 1;
                    }
                }
            }
            for (m, e) in v.iter().take(30) {
                let name = scene.materials.get(*m as usize).map_or("?", |m| m.source_path.rsplit(['\\', '/']).next().unwrap_or(""));
                println!("    {:>8} {name}: sky {:.2}, sun {:.2}, N·L {:.2}, game {:.0}", e[0], e[1] / e[0], e[2] / e[0], e[4] / e[0], e[3] / e[0]);
            }
        }
        if let Some(d) = png {
            let mut px = vec![0u8; size * size * 4];
            for (t, &s) in f.index.iter().enumerate() {
                if s != u32::MAX {
                    let [a, b, c] = f.samples[s as usize];
                    px[t * 4..t * 4 + 4].copy_from_slice(&[(a * 255.0) as u8, (b.max(0.0) * 255.0) as u8, (c * 255.0) as u8, 255]);
                }
            }
            save_rgb(&d.join(format!("{tag}.terms.png")), &px, size as u32, size as u32)?;
        }
    }
    println!(
        "  {n} texels compared, {black} of our texels are black in the game atlas ({:.1} %)",
        100.0 * black as f64 / (n + black).max(1) as f64
    );
    for (c, name) in ["R", "G", "B"].iter().enumerate() {
        println!(
            "  {name}: mean deviation {:.1}/255, offset {:+.1}, game mean {:.1}",
            sum_abs[c] / nn, sum_bias[c] / nn, mean_g[c] / nn
        );
    }
    let mae = |rows: &[(Vec<f64>, f64)], b: &[f64]| {
        rows.iter().map(|(x, y)| (x.iter().zip(b).map(|(a, b)| a * b).sum::<f64>().clamp(0.0, 1.0) - y).abs()).sum::<f64>()
            / rows.len().max(1) as f64
            * 255.0
    };
    for (c, name) in ["R", "G", "B"].iter().enumerate() {
        let b = lstsq(&rows[c]);
        let terms = if game.cache.flag { if c == 0 { "[1, sky]" } else { "[1, sun]" } } else { "[1, sun·N·L, sky]" };
        println!("  Fit {name} ~ {terms}: {:?}, deviation afterwards {:.1}/255", b.iter().map(|v| (v * 1000.0).round() / 1000.0).collect::<Vec<_>>(), mae(&rows[c], &b));
    }
    if game.cache.flag {
        let b = lstsq(&rows_ndl);
        println!("  Fit G ~ [1, sun·N·L]: {:?}, deviation afterwards {:.1}/255", b, mae(&rows_ndl, &b));
    }
    if let Some(d) = png {
        // Full atlases side by side at half resolution, and a full-resolution crop.
        let h = size / 2;
        let mut side = vec![0u8; h * 2 * h * 4];
        for y in 0..h {
            for x in 0..h {
                for (k, src) in [ours.as_slice(), g.as_slice()].iter().enumerate() {
                    let o = ((2 * y) * size + 2 * x) * 4;
                    let dst = (y * 2 * h + k * h + x) * 4;
                    side[dst..dst + 4].copy_from_slice(&src[o..o + 4]);
                }
            }
        }
        save_rgb(&d.join(format!("{tag}.game.png")), &g, size as u32, size as u32)?;
        let f1 = d.join(format!("{tag}.vs-game.png"));
        save_rgb(&f1, &side, (2 * h) as u32, h as u32)?;
        let (cx, cy, cs) = (size / 4, size / 4, size / 4);
        let mut crop = vec![0u8; cs * 2 * cs * 4];
        for y in 0..cs {
            for x in 0..cs {
                for (k, src) in [ours.as_slice(), g.as_slice()].iter().enumerate() {
                    let o = ((cy + y) * size + cx + x) * 4;
                    let dst = (y * 2 * cs + k * cs + x) * 4;
                    crop[dst..dst + 4].copy_from_slice(&src[o..o + 4]);
                }
            }
        }
        let f2 = d.join(format!("{tag}.vs-game-crop.png"));
        save_rgb(&f2, &crop, (2 * cs) as u32, cs as u32)?;
        println!("  PNG: {} / {}", f1.display(), f2.display());
    }
    Ok(())
}

/// Diagnostics: instances and triangles per layer / visibility / LOD and the biggest materials.
fn layers(scene: &tmf_scene::RenderScene) {
    use std::collections::BTreeMap;
    let mut m: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut mats: BTreeMap<String, usize> = BTreeMap::new();
    for i in &scene.instances {
        let tris = scene.meshes.get(i.mesh as usize).map_or(0, |m| m.indices.len() / 3);
        let e = m.entry(format!("{:?} visible={} lod={}", i.layer, i.visible, i.lod_level)).or_default();
        e.0 += 1;
        e.1 += tris;
        let name = scene.materials.get(i.material as usize).map_or("?".into(), |m| m.source_path.clone());
        *mats.entry(format!("{:?} {name}", i.layer)).or_default() += tris;
    }
    for (k, v) in m {
        println!("  {k}: {} instances, {} triangles", v.0, v.1);
    }
    let mut v: Vec<_> = mats.into_iter().collect();
    v.sort_by_key(|e| std::cmp::Reverse(e.1));
    for (k, n) in v.iter().take(15) {
        println!("  {n:>8} {k}");
    }
}

/// Diagnostics for the per-instance atlas mapping: `<path>.inst.tsv` (instance, mesh, LOD, corpus, tiles, rect,
/// chosen set, world centre, material) and `<path>.mesh.tsv` (per mesh: chosen set, instance count, bounds of
/// every UV set, metrics).
fn instance_diag(scene: &tmf_scene::RenderScene, extras: &tmf_scene::RenderSceneExtras, out: &BakeOutput, path: &Path) -> Result<(), String> {
    use std::fmt::Write;
    let rects = tmf_lightmap::instance_rects(&out.mapping, &out.table.instance_corpus);
    let mut inst = String::from("inst\tmesh\tlod\tcorpus\ttiles\trect_su\trect_sv\trect_ou\trect_ov\tset\tcx\tcy\tcz\tmaterial\tsolid\n");
    for (i, it) in scene.instances.iter().enumerate() {
        let c = out.table.instance_corpus.get(i).copied().flatten();
        let tiles = c.map_or(0, |c| out.table.corpora[c as usize].tile_count_u);
        let r = rects.get(i).copied().unwrap_or([0.0; 4]);
        let set = out.mesh_set.get(it.mesh as usize).copied().flatten().map_or("-".to_string(), |k| k.to_string());
        let m = scene.materials.get(it.material as usize).map_or("?", |m| m.source_path.rsplit(['\\', '/']).next().unwrap_or(""));
        let corpus = extras.instance_corpus.get(i).copied().flatten().and_then(|c| extras.corpora.get(c as usize));
        let solid = corpus.map_or(String::new(), |c| format!("{}	{}	{:?}", c.solid_path, c.has_lightmap, c.tile_count_u));
        let t = it.transform;
        writeln!(
            inst,
            "{i}\t{}\t{}\t{}\t{tiles}\t{:.5}\t{:.5}\t{:.5}\t{:.5}\t{set}\t{:.1}\t{:.1}\t{:.1}\t{m}\t{solid}",
            it.mesh,
            it.lod_level,
            c.map_or("-".to_string(), |c| c.to_string()),
            r[0], r[1], r[2], r[3], t[3][0], t[3][1], t[3][2]
        )
        .unwrap();
    }
    std::fs::write(path.with_extension("inst.tsv"), inst).map_err(|e| e.to_string())?;
    let mut mesh = String::from("mesh\tverts\ttris\tinstances\tset\tsets(bounds u0..u1 v0..v1)\tmetrics\n");
    let mut count = vec![0usize; scene.meshes.len()];
    for it in &scene.instances {
        count[it.mesh as usize] += 1;
    }
    for (mi, m) in scene.meshes.iter().enumerate() {
        let sets = tmf_lightmap::prepare::uv_sets(scene, Some(extras), mi);
        let b: Vec<String> = sets
            .iter()
            .map(|s| {
                if s.is_empty() {
                    return "empty".to_string();
                }
                let f = |k: usize| (s.iter().map(|v| v[k]).fold(f32::MAX, f32::min), s.iter().map(|v| v[k]).fold(f32::MIN, f32::max));
                let (u, v) = (f(0), f(1));
                format!("{:.2}..{:.2} {:.2}..{:.2}", u.0, u.1, v.0, v.1)
            })
            .collect();
        let mt: Vec<String> = out.mesh_metrics[mi].iter().map(|v| v.map_or("-".into(), |(o, u)| format!("{o:.2}/{u:.2}"))).collect();
        let set = out.mesh_set[mi].map_or("-".to_string(), |k| k.to_string());
        writeln!(mesh, "{mi}\t{}\t{}\t{}\t{set}\t{}\t{}", m.vertices.len(), m.indices.len() / 3, count[mi], b.join(" | "), mt.join(" ")).unwrap();
    }
    std::fs::write(path.with_extension("mesh.tsv"), mesh).map_err(|e| e.to_string())?;
    Ok(())
}
