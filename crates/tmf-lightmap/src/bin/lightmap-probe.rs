//! Corpus data from the shim against the lightmap cache of a replay's track.
//! Usage: lightmap-probe <packs> <replay> [<out.tsv>]
//!
//! Prints the computed atlas grid next to the cache's and optionally writes the corpus list
//! (`corpus  tiles  known  lightmap  outside  instances  cx cy cz  hx hy hz  solid`).

use std::io::Write;
use std::path::PathBuf;

use tmf_lightmap::{CorpusTable, Lightmap};
use tmf_scene::{Mode, Simulation};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 3 {
        eprintln!("lightmap-probe <packs> <replay> [<out.tsv>]");
        std::process::exit(2);
    }
    let packs = PathBuf::from(&a[1]);
    let replay = PathBuf::from(&a[2]);
    let sim = tmf_physics::ForeverSimulation::open(&packs, &replay, Mode::Replay).unwrap();
    let t = std::time::Instant::now();
    let scene = sim.render_scene().unwrap();
    let extras = sim.render_scene_extras().unwrap().unwrap_or_default();
    println!("Scene + extras {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    for d in extras.diagnostics.iter().filter(|d| d.code == tmf_scene::RenderDiagnosticCode::Other(100)) {
        println!("{}", d.message);
    }
    let corpora = &extras.corpora;
    let lit = corpora.iter().filter(|c| c.has_lightmap).count();
    let unknown = corpora.iter().filter(|c| c.tile_count_u.is_none()).count();
    let cells_lit: u32 = corpora.iter().filter(|c| c.has_lightmap).map(|c| c.tile_count_u.unwrap_or(0)).sum();
    let cells_all: u32 = corpora.iter().map(|c| c.tile_count_u.unwrap_or(0)).sum();
    println!(
        "{} corpora, {} with lightmap flag, {} without cell count; cells (flag) {}, cells (all) {}; instances {}",
        corpora.len(),
        lit,
        unknown,
        cells_lit,
        cells_all,
        scene.instances.len()
    );

    let bytes = std::fs::read(&replay).unwrap();
    let game = packs.parent().unwrap_or(&packs);
    match tmf_lightmap::load_for_replay(&bytes, &tmf_lightmap::default_search_dirs(game)) {
        Ok(lm) => {
            report(&lm, &extras);
            if std::env::var_os("LM_PROBE_COVER").is_some() {
                cover(&lm, &scene, &extras);
            }
        }
        Err(e) => println!("no cache: {}", e.0),
    }

    if std::env::var_os("LM_PROBE_RAW").is_some() {
        raw_corpora(&packs, &replay);
    }

    if let Some(out) = a.get(3) {
        let mut n_inst = vec![0usize; corpora.len()];
        for c in extras.instance_corpus.iter().flatten() {
            n_inst[*c as usize] += 1;
        }
        let mut f = std::io::BufWriter::new(std::fs::File::create(out).unwrap());
        writeln!(f, "corpus\ttiles\tknown\tlightmap\toutside\tinstances\tcx\tcy\tcz\thx\thy\thz\tsolid").unwrap();
        for (i, c) in corpora.iter().enumerate() {
            writeln!(
                f,
                "{i}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                c.tile_count_u.unwrap_or(0),
                u8::from(c.tile_count_u.is_some()),
                u8::from(c.has_lightmap),
                u8::from(c.outside),
                n_inst[i],
                c.center[0],
                c.center[1],
                c.center[2],
                c.half_extents[0],
                c.half_extents[1],
                c.half_extents[2],
                c.solid_path
            )
            .unwrap();
        }
        println!("Corpus list: {out}");
    }
}

fn report(lm: &Lightmap, extras: &tmf_scene::RenderSceneExtras) {
    let cache = lm.cache.map().map(|c| (c.cols, c.rows, c.used));
    println!("Cache {}: {:?} (columns, rows, cells)", lm.source.display(), cache);
    for (name, need_flag) in [("with lightmap flag", true), ("without flag check", false)] {
        let table = CorpusTable::from_scene(extras, need_flag);
        let m = lm.mapping(&table.blocks());
        println!(
            "  {name}: {}x{} with {} cells, matches: {}",
            m.cols,
            m.rows,
            m.used,
            lm.mapping_matches_cache(&m)
        );
    }
}

fn raw_corpora(packs: &std::path::Path, replay: &std::path::Path) {
    use tmf_physics::sandbox::{Backend, OpenParams, Sandbox};
    let bytes = std::fs::read(replay).unwrap();
    let (sb, _) = Sandbox::open(&OpenParams {
        packs_dir: packs,
        scenario_bytes: &bytes,
        scenario_name: "probe.Replay.Gbx",
        backend: Backend::OptimizedCpu,
        canonical_horizon_ms: None,
    })
    .unwrap();
    let scene = sb.render_scene().unwrap();
    if std::env::var_os("LM_PROBE_MAT").is_some() {
        for i in 0..scene.counts().materials {
            let m = scene.material(i).unwrap();
            println!("mat {i}	{:#x}	{}	{}", m.shader_flags, m.source_path, m.bitmap_paths.join(";"));
        }
    }
    for i in 0..scene.corpus_count() {
        let (c, path) = scene.corpus(i).unwrap();
        if c.outside != 0 || c.tile_count_known == 0 || std::env::var_os("LM_PROBE_ALL").is_some() {
            let id = unsafe { std::ffi::CStr::from_ptr(c.scene_object_id) }.to_string_lossy().into_owned();
            println!("raw {i}: purpose {} tiles {} known {} outside {} id {id:?} {path}", c.purpose, c.tile_count_u, c.tile_count_known, c.outside);
        }
    }
}

fn cover(lm: &Lightmap, scene: &tmf_scene::RenderScene, extras: &tmf_scene::RenderSceneExtras) {
    let table = CorpusTable::from_scene(extras, false);
    let blocks = table.blocks();
    let m = lm.mapping_in_cache_grid(&blocks);
    let rects = tmf_lightmap::instance_rects(&m, &table.instance_corpus);
    let rgba = lm.atlas.to_rgba8();
    let size = lm.size();
    let mut per = vec![(0.0f32, 0u32, [0u32; 8]); blocks.len()];
    for (i, inst) in scene.instances.iter().enumerate() {
        let Some(c) = table.instance_corpus.get(i).copied().flatten() else { continue };
        let mesh = &scene.meshes[inst.mesh as usize];
        let sets = &extras.mesh_uv_sets[inst.mesh as usize];
        let n = mesh.indices.len() / 3;
        let step = n.div_ceil(64).max(1);
        let (mut best, mut bk) = (-1.0f32, 0usize);
        for (k, set) in sets.iter().enumerate() {
            if set.is_empty() {
                continue;
            }
            let tris: Vec<[f32; 2]> = (0..n)
                .step_by(step)
                .flat_map(|t| (0..3).map(move |j| (t, j)))
                .map(|(t, j)| set[mesh.indices[3 * t + j] as usize])
                .collect();
            let cv = tmf_lightmap::coverage(&rgba, size, rects[i], &tris);
            if cv > best {
                best = cv;
                bk = k;
            }
        }
        let e = &mut per[c as usize];
        e.0 += best.max(0.0);
        e.1 += 1;
        e.2[bk] += 1;
    }
    let order = tmf_lightmap::alloc::allocation_order(&blocks);
    for (rank, &b) in order.iter().enumerate() {
        let b = b as usize;
        let (sum, n, ks) = per[b];
        let cell = m.cells[b];
        println!(
            "cover {rank}	{b}	z {:.2}	y {:.2}	x {:.2}	tiles {}	cell {:?}	cov {:.2}	inst {n}	sets {:?}",
            blocks[b].center[2],
            blocks[b].center[1],
            blocks[b].center[0],
            blocks[b].tile_count_u,
            cell,
            if n > 0 { sum / n as f32 } else { -1.0 },
            &ks[..4]
        );
    }
}
