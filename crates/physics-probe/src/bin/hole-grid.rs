//! `hole-grid [<packs>] <challenge-or-replay> [<block-size-m>]`: ground coverage per map cell as the renderer sees
//! it (`Simulation::render_scene`: visible, world layer, LOD 0). Every cell gets an 8×8 sample lattice (centres of
//! 4-m squares); a sample is covered if an upward-facing triangle (|n.y| > 0.5) lies above or below it. Prints the
//! cells with uncovered samples and the blocks whose instances overlap them (FV provenance, AABB in x/z).
//!
//! Cell size defaults to 32 m (Rally, Stadium, Bay, Desert, Snow). The grid spans the instance bounds of purpose
//! 1/6 (placed blocks), so warp and sky do not widen it.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;

use tmf_physics::ForeverSimulation;
use tmf_scene::{Mode, RenderLayer, Simulation};

const SAMPLES: usize = 8;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut pos: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    let explicit = if pos.first().is_some_and(|p| p.is_dir()) { Some(pos.remove(0)) } else { None };
    let Some(track) = pos.first().cloned() else {
        return Err("Usage: hole-grid [<packs>] <challenge-or-replay> [<block-size-m>]".into());
    };
    let cell: f32 = pos.get(1).and_then(|s| s.to_str()?.parse().ok()).unwrap_or(32.0);
    let packs = tmf_paths::find_packs(explicit.as_deref()).ok_or("Packs folder not found")?;
    let live = track.to_string_lossy().to_ascii_lowercase().ends_with(".challenge.gbx");
    let sim = ForeverSimulation::open(&packs, &track, if live { Mode::Live } else { Mode::Replay })?;
    let raw = sim.raw_render_scene()?;
    let scene = sim.render_scene()?;

    // World AABB per instance.
    let bounds: Vec<([f32; 3], [f32; 3])> = scene
        .instances
        .iter()
        .map(|inst| {
            let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
            for v in &scene.meshes[inst.mesh as usize].vertices {
                let w = xform(&inst.transform, v.position);
                for a in 0..3 {
                    lo[a] = lo[a].min(w[a]);
                    hi[a] = hi[a].max(w[a]);
                }
            }
            (lo, hi)
        })
        .collect();

    let mut purposes = Vec::with_capacity(scene.instances.len());
    let mut names = Vec::with_capacity(scene.instances.len());
    let (mut gx0, mut gz0, mut gx1, mut gz1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for i in 0..scene.instances.len() {
        let purpose = raw.instance(i)?.purpose;
        purposes.push(purpose);
        names.push(raw.instance_provenance(i)?.0);
        if matches!(purpose, 1 | 6) && bounds[i].0[0] <= bounds[i].1[0] {
            gx0 = gx0.min(bounds[i].0[0]);
            gz0 = gz0.min(bounds[i].0[2]);
            gx1 = gx1.max(bounds[i].1[0]);
            gz1 = gz1.max(bounds[i].1[2]);
        }
    }
    let (cx0, cz0) = ((gx0 / cell).floor() as i32, (gz0 / cell).floor() as i32);
    let (nx, nz) = (((gx1 / cell).ceil() as i32 - cx0) as usize, ((gz1 / cell).ceil() as i32 - cz0) as usize);
    let step = cell / SAMPLES as f32;
    let (sx, sz) = (nx * SAMPLES, nz * SAMPLES);
    let mut covered = vec![false; sx * sz];
    let origin = (cx0 as f32 * cell, cz0 as f32 * cell);

    for inst in &scene.instances {
        if !inst.visible || inst.layer != RenderLayer::World || inst.lod_level != 0 {
            continue;
        }
        let mesh = &scene.meshes[inst.mesh as usize];
        for tri in mesh.indices.chunks_exact(3) {
            let p = [0, 1, 2].map(|k| xform(&inst.transform, mesh.vertices[tri[k] as usize].position));
            let e1 = sub(p[1], p[0]);
            let e2 = sub(p[2], p[0]);
            let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            if len <= 1e-9 || n[1].abs() / len <= 0.5 {
                continue;
            }
            let lo_x = p.iter().map(|v| v[0]).fold(f32::MAX, f32::min);
            let hi_x = p.iter().map(|v| v[0]).fold(f32::MIN, f32::max);
            let lo_z = p.iter().map(|v| v[2]).fold(f32::MAX, f32::min);
            let hi_z = p.iter().map(|v| v[2]).fold(f32::MIN, f32::max);
            let i0 = (((lo_x - origin.0) / step - 0.5).ceil().max(0.0)) as usize;
            let i1 = (((hi_x - origin.0) / step - 0.5).floor()).min(sx as f32 - 1.0);
            let k0 = (((lo_z - origin.1) / step - 0.5).ceil().max(0.0)) as usize;
            let k1 = (((hi_z - origin.1) / step - 0.5).floor()).min(sz as f32 - 1.0);
            if i1 < 0.0 || k1 < 0.0 {
                continue;
            }
            for k in k0..=k1 as usize {
                for i in i0..=i1 as usize {
                    let q = (origin.0 + (i as f32 + 0.5) * step, origin.1 + (k as f32 + 0.5) * step);
                    if inside_xz(&p, q) {
                        covered[k * sx + i] = true;
                    }
                }
            }
        }
    }

    let mut holes = 0usize;
    let mut partial = 0usize;
    let mut by_block: BTreeMap<String, usize> = BTreeMap::new();
    let mut lines = Vec::new();
    for cz in 0..nz {
        for cx in 0..nx {
            let missing = (0..SAMPLES * SAMPLES)
                .filter(|s| !covered[(cz * SAMPLES + s / SAMPLES) * sx + cx * SAMPLES + s % SAMPLES])
                .count();
            if missing == 0 {
                continue;
            }
            let (x0, z0) = (origin.0 + cx as f32 * cell, origin.1 + cz as f32 * cell);
            let mut here: Vec<String> = (0..scene.instances.len())
                .filter(|&i| {
                    matches!(purposes[i], 1 | 3 | 6)
                        && bounds[i].0[0] < x0 + cell - 0.5
                        && bounds[i].1[0] > x0 + 0.5
                        && bounds[i].0[2] < z0 + cell - 0.5
                        && bounds[i].1[2] > z0 + 0.5
                })
                .map(|i| format!("{}{}", names[i], if purposes[i] == 6 { "*" } else { "" }))
                .collect();
            here.sort();
            here.dedup();
            if missing * 4 >= SAMPLES * SAMPLES {
                holes += 1;
                for b in &here {
                    *by_block.entry(b.clone()).or_default() += 1;
                }
            } else {
                partial += 1;
            }
            lines.push(format!(
                "cell ({}, {}) x {x0:.0} z {z0:.0}: {missing}/{} open; blocks: {}",
                cx as i32 + cx0,
                cz as i32 + cz0,
                SAMPLES * SAMPLES,
                if here.is_empty() { "-".to_string() } else { here.join(" ") }
            ));
        }
    }
    for l in &lines {
        println!("{l}");
    }
    println!("Blocks in hole cells (* = purpose 6, added by the shim):");
    for (b, n) in &by_block {
        println!("  {b}: {n}");
    }
    println!(
        "{}: grid {nx}×{nz} of {cell} m, holes (≥ 25 % open) {holes}, partially open {partial}",
        track.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    );
    Ok(())
}

fn xform(m: &[[f32; 4]; 4], p: [f32; 3]) -> [f32; 3] {
    [
        m[0][0] * p[0] + m[1][0] * p[1] + m[2][0] * p[2] + m[3][0],
        m[0][1] * p[0] + m[1][1] * p[1] + m[2][1] * p[2] + m[3][1],
        m[0][2] * p[0] + m[1][2] * p[1] + m[2][2] * p[2] + m[3][2],
    ]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn inside_xz(p: &[[f32; 3]; 3], q: (f32, f32)) -> bool {
    let d = |a: [f32; 3], b: [f32; 3]| (b[0] - a[0]) * (q.1 - a[2]) - (b[2] - a[2]) * (q.0 - a[0]);
    let (d0, d1, d2) = (d(p[0], p[1]), d(p[1], p[2]), d(p[2], p[0]));
    (d0 >= 0.0 && d1 >= 0.0 && d2 >= 0.0) || (d0 <= 0.0 && d1 <= 0.0 && d2 <= 0.0)
}
