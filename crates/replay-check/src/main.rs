//! `replay-check [<packs>] <replay> [--live-smoke] [--reference]` (without `<packs>`: `tmf_paths::find_packs`)
//!
//! Default: load the replay, compute to the finish, print the finish time, load time, time per tick and the
//! render-scene statistics. Exit code 0 only if the finish is reached.
//! Also: car model (meshes, triangles, extent vs. collision ellipsoids, wheel centres), and wheel
//! poses plus race cameras at three race times.
//! `--live-smoke`: live mode, hold throttle for 3 s, afterwards the car must have moved.
//! `--reference`: Reference instead of the OptimizedCpu backend (comparison measurement).

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use tmf_physics::sandbox::Backend;
use tmf_physics::{ForeverSimulation, Options, quat_rotate};
use tmf_scene::{Input, InputAction, Mode, RaceCamera, RenderLayer, SimSnapshot, Simulation, TICK_MS, WHEEL_NAMES};

const PROBE_TIMES_MS: [u64; 3] = [1_000, 20_000, 40_000];

fn main() -> ExitCode {
    tmf_track3d::pieces::physics::install();
    let mut positional = Vec::new();
    let mut live_smoke = false;
    let mut options = Options::default();
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--live-smoke" => live_smoke = true,
            "--reference" => options.backend = Backend::Reference,
            "-h" | "--help" => {
                eprintln!("Usage: replay-check [<packs>] <replay> [--live-smoke] [--reference]");
                return ExitCode::SUCCESS;
            }
            _ => positional.push(PathBuf::from(arg)),
        }
    }
    let (explicit, replay) = match positional.as_slice() {
        [replay] => (None, replay),
        [packs, replay] => (Some(packs.as_path()), replay),
        _ => {
            eprintln!("Usage: replay-check [<packs>] <replay> [--live-smoke] [--reference]");
            return ExitCode::from(2);
        }
    };
    let Some(packs) = tmf_paths::find_packs(explicit) else {
        eprintln!("Packs folder not found (pass as first argument or set TMF_PACKS)");
        return ExitCode::from(2);
    };
    // As the client does: replays ForeverValidator does not read as they are go through a rewritten copy.
    let dir = std::env::temp_dir().join("tmf-fv-compat");
    let rewritten = tmf_replay::legacy::write_fv_compatible(replay, &dir).unwrap_or_else(|e| {
        eprintln!("Replay not rewritten: {e}");
        None
    });
    if rewritten.is_some() {
        println!("Replay format:  rewritten for ForeverValidator");
    }
    let (packs, replay) = (&packs, rewritten.as_ref().unwrap_or(replay));
    let result = if live_smoke { run_live_smoke(packs, replay, options) } else { run_replay(packs, replay, options) };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("Error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run_replay(packs: &Path, replay: &Path, options: Options) -> Result<bool, Box<dyn std::error::Error>> {
    let mut sim = ForeverSimulation::open_with(packs, replay, Mode::Replay, options)?;
    println!("Backend:        {:?}", options.backend);
    println!("Load time:      {:.0} ms", sim.load_time().as_secs_f64() * 1e3);

    let t = Instant::now();
    let scene = sim.render_scene()?;
    let scene_ms = t.elapsed().as_secs_f64() * 1e3;
    let unique_tris: usize = scene.meshes.iter().map(|m| m.indices.len() / 3).sum();
    let unique_verts: usize = scene.meshes.iter().map(|m| m.vertices.len()).sum();
    let visible: Vec<_> = scene.instances.iter().filter(|i| i.visible).collect();
    let drawn_tris: usize = visible.iter().map(|i| scene.meshes[i.mesh as usize].indices.len() / 3).sum();
    let background = scene.instances.iter().filter(|i| i.layer == RenderLayer::Background).count();
    println!("Map:            {}", scene.map_name);
    println!(
        "Render scene:   {} meshes, {} materials, {} instances ({} visible, {} background), read in {:.0} ms",
        scene.meshes.len(),
        scene.materials.len(),
        scene.instances.len(),
        visible.len(),
        background,
        scene_ms
    );
    println!(
        "Triangles:      {unique_tris} in meshes ({unique_verts} vertices), {drawn_tris} via visible instances"
    );
    // Winding: does cross(b-a, c-a) point in the direction of the vertex normal?
    let (mut agree, mut disagree) = (0usize, 0usize);
    for m in &scene.meshes {
        for t in m.indices.as_chunks::<3>().0 {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| m.vertices[i as usize]);
            let ab = sub(b.position, a.position);
            let ac = sub(c.position, a.position);
            let n = [0, 1, 2].map(|k| a.normal[k] + b.normal[k] + c.normal[k]);
            let d = dot(cross(ab, ac), n);
            if d > 0.0 {
                agree += 1;
            } else if d < 0.0 {
                disagree += 1;
            }
        }
    }
    println!(
        "Winding:        cross(b-a, c-a) points toward the normal for {:.1} % of the triangles ({agree} vs {disagree})",
        100.0 * agree as f64 / (agree + disagree).max(1) as f64
    );
    let mirrored = scene
        .instances
        .iter()
        .filter(|i| {
            let [x, y, z] = [i.transform[0], i.transform[1], i.transform[2]].map(|c| [c[0], c[1], c[2]]);
            dot(cross(x, y), z) < 0.0
        })
        .count();
    println!("Mirroring:      {mirrored} instances with negative determinant");
    println!("Collision:      {} triangles", sim.collision_triangle_count()?);
    let with_path = scene.materials.iter().filter(|m| !m.source_path.is_empty()).count();
    let with_bitmaps = scene.materials.iter().filter(|m| !m.bitmap_paths.is_empty()).count();
    println!("Materials:      {with_path} with path, {with_bitmaps} with bitmaps (of {})", scene.materials.len());
    if let Some(extras) = sim.render_scene_extras()? {
        let uv1 = extras.mesh_uv1.iter().filter(|u| u.is_some()).count();
        let mut codes = std::collections::BTreeMap::new();
        for d in &extras.diagnostics {
            *codes.entry(format!("{:?}", d.code)).or_insert(0usize) += 1;
        }
        println!("UV1:            {uv1} of {} meshes", extras.mesh_uv1.len());
        println!("FV diagnostics: {codes:?}");
        for d in extras.diagnostics.iter().filter(|d| d.code == tmf_scene::RenderDiagnosticCode::Other(100)) {
            println!("Shim:           {}", d.message);
        }
    }
    let (min, max) = bounds(&scene);
    println!("World bounds:   min {:?}  max {:?}", round3(min), round3(max));

    let start = sim.snapshot()?;
    println!("Start:          Position {:?}, Rotation {:?}", round3(start.car.position), start.car.rotation);

    print_car_model(&sim, &start)?;

    let wall = Instant::now();
    let mut snap = start;
    while !snap.race_completed && sim.remaining_ticks() > 0 {
        snap = sim.step(1)?;
        if PROBE_TIMES_MS.contains(&snap.race_time_ms) {
            print_camera_and_wheels(&sim, &snap);
        }
    }
    let wall = wall.elapsed();
    let stats = sim.tick_stats();
    println!(
        "Simulated:      {} ticks in {:.1} ms, {:.2} µs/tick ({:.0}x real time)",
        stats.ticks,
        wall.as_secs_f64() * 1e3,
        stats.per_tick().as_secs_f64() * 1e6,
        (stats.ticks as f64 * f64::from(TICK_MS) / 1e3) / wall.as_secs_f64()
    );
    println!("Checkpoints:    {}/{}", snap.checkpoints_collected, snap.checkpoints_total);
    match snap.finish_time_ms {
        Some(ms) if snap.race_completed => {
            let precise = sim.precise_finish_ns().map(|ns| format!(" (FV-Subtick: {:.6} ms)", ns as f64 / 1e6));
            println!("Finish time:    {ms} ms = {}{}", format_time(ms), precise.unwrap_or_default());
            Ok(true)
        }
        _ => {
            println!("Finish time:    none (replay ends at {} ms without finish)", snap.race_time_ms);
            Ok(false)
        }
    }
}

fn run_live_smoke(packs: &Path, replay: &Path, options: Options) -> Result<bool, Box<dyn std::error::Error>> {
    let mut sim = ForeverSimulation::open_with(packs, replay, Mode::Live, options)?;
    println!("Live mode, backend {:?}, load time {:.0} ms", options.backend, sim.load_time().as_secs_f64() * 1e3);
    let start = sim.snapshot()?;
    println!("Start:      Position {:?}", round3(start.car.position));

    sim.push_input(Input::Switch { action: InputAction::Accelerate, pressed: true })?;
    let mut snap = start.clone();
    for _ in 0..300 {
        snap = sim.step(1)?;
    }
    let moved = dist(start.car.position, snap.car.position);
    let speed = norm(snap.car.linear_velocity);
    let forward = quat_rotate(snap.car.rotation, [0.0, 0.0, 1.0]);
    let heading_dot = dot(forward, snap.car.linear_velocity) / speed.max(1e-6);
    println!(
        "After 3 s throttle: position {:?}, distance {:.2} m, speed {:.1} km/h, gear {}, rpm {:.0}, wheels on ground {:?}",
        round3(snap.car.position),
        moved,
        speed * 3.6,
        snap.car.gear,
        snap.car.rpm,
        snap.car.wheel_contact
    );
    println!("Heading:       vehicle +Z in world {:?}, cos(+Z, v) = {:.4}", round3(forward), heading_dot);

    // Handedness: steer fully left for 1 s and check which way the heading turns.
    let before = forward;
    sim.push_input(Input::Steer(-1.0))?;
    for _ in 0..100 {
        snap = sim.step(1)?;
    }
    let after = quat_rotate(snap.car.rotation, [0.0, 0.0, 1.0]);
    let turn_y = cross(before, after)[1];
    println!(
        "Steer left 1 s: direction {:?} -> {:?}, (before x after).y = {:.4} ({})",
        round3(before),
        round3(after),
        turn_y,
        if turn_y < 0.0 {
            "left turn rotates the heading toward -X: left-handed system like Direct3D"
        } else {
            "left turn rotates the heading toward +X: right-handed system"
        }
    );
    // Unambiguous: digital game action `SteerLeft` (name from the game, no sign guessing).
    sim.push_input(Input::Steer(0.0))?;
    for _ in 0..50 {
        snap = sim.step(1)?;
    }
    let before = quat_rotate(snap.car.rotation, [0.0, 0.0, 1.0]);
    sim.push_input(Input::Switch { action: InputAction::SteerLeft, pressed: true })?;
    for _ in 0..100 {
        snap = sim.step(1)?;
    }
    sim.push_input(Input::Switch { action: InputAction::SteerLeft, pressed: false })?;
    let after = quat_rotate(snap.car.rotation, [0.0, 0.0, 1.0]);
    let turn_y = cross(before, after)[1];
    println!(
        "SteerLeft 1 s (digital): (before x after).y = {:.4} -> {}",
        turn_y,
        if turn_y < 0.0 { "toward -X: LEFT-HANDED (D3D)" } else { "toward +X: RIGHT-HANDED" }
    );
    let stats = sim.tick_stats();
    println!(
        "Physics: {:.2} µs/tick, input updates {} in {:.2} ms",
        stats.per_tick().as_secs_f64() * 1e6,
        stats.input_updates,
        stats.input_busy.as_secs_f64() * 1e3
    );
    let ok = moved > 5.0;
    println!("Live smoke:  {}", if ok { "OK (car moved)" } else { "FAILED (no movement)" });
    Ok(ok)
}

fn print_car_model(sim: &ForeverSimulation, start: &SimSnapshot) -> Result<(), Box<dyn std::error::Error>> {
    for e in sim.visual_errors() {
        println!("Car model/camera: ERROR {e}");
    }
    let Some(model) = sim.car_model()? else {
        println!("Car model:      none");
        return Ok(());
    };
    let tris: usize = model.meshes.iter().map(|m| m.indices.len() / 3).sum();
    let lod0: Vec<_> = model.parts.iter().filter(|p| p.visible && p.lod_level == 0).collect();
    let lod0_tris: usize = lod0.iter().map(|p| model.meshes[p.mesh as usize].indices.len() / 3).sum();
    let lods = model.parts.iter().map(|p| p.lod_level).max().map_or(0, |m| m + 1);
    println!(
        "Car model:      {} meshes, {} materials, {} parts in {lods} LOD levels; LOD 0: {} visible parts, {lod0_tris} triangles ({tris} total)",
        model.meshes.len(),
        model.materials.len(),
        model.parts.len(),
        lod0.len()
    );
    for (i, m) in model.materials.iter().enumerate() {
        println!("  Material {i}: {} (surface {}, {} bitmaps)", m.source_path, m.surface_id, m.bitmap_paths.len());
    }
    if let Some(v) = sim.vehicle_model() {
        for d in v.diagnostics() {
            println!("  Diagnostic: {d}");
        }
    }

    // Compose parts as the renderer does (wheels at rest) and compare with the ellipsoids in the same pose.
    let car = &start.car;
    let to_world = |p: [f32; 3]| add(car.position, quat_rotate(car.rotation, p));
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    let (mut llo, mut lhi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for part in &lod0 {
        let pivot = part.wheel.map_or([0.0; 3], |w| model.wheels[w as usize].pivot);
        for v in &model.meshes[part.mesh as usize].vertices {
            let local = add(pivot, apply(&part.transform, v.position));
            let world = to_world(local);
            for a in 0..3 {
                llo[a] = llo[a].min(local[a]);
                lhi[a] = lhi[a].max(local[a]);
                lo[a] = lo[a].min(world[a]);
                hi[a] = hi[a].max(world[a]);
            }
        }
    }
    let (mut elo, mut ehi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for e in &start.car_ellipsoids {
        let half = ellipsoid_half_extents(e.rotation, e.radii);
        for a in 0..3 {
            elo[a] = elo[a].min(e.center[a] - half[a]);
            ehi[a] = ehi[a].max(e.center[a] + half[a]);
        }
    }
    let size = sub(lhi, llo);
    println!(
        "  Extent (car coordinates): width X {:.3} m, height Y {:.3} m, length Z {:.3} m; min {:?} max {:?}",
        size[0],
        size[1],
        size[2],
        round3(llo),
        round3(lhi)
    );
    let gap = (0..3).map(|a| (lo[a] - elo[a]).abs().max((hi[a] - ehi[a]).abs())).fold(0.0f32, f32::max);
    println!(
        "  Start pose world: model min {:?} max {:?}; ellipsoids min {:?} max {:?}; largest deviation {:.3} m ({})",
        round3(lo),
        round3(hi),
        round3(elo),
        round3(ehi),
        gap,
        if gap < 0.5 && (3.5..=4.6).contains(&size[2]) { "consistent" } else { "SUSPICIOUS" }
    );
    for (i, w) in model.wheels.iter().enumerate() {
        let world = to_world(w.pivot);
        let nearest = start.car_ellipsoids.iter().map(|e| dist(e.center, world)).fold(f32::MAX, f32::min);
        println!(
            "  Wheel {}: center {:?} (world {:?}), radius {:.3} m, {}, distance to the nearest ellipsoid {:.3} m",
            WHEEL_NAMES[i],
            round3(w.pivot),
            round3(world),
            w.radius,
            if w.front { "steers" } else { "fixed" },
            nearest
        );
    }
    Ok(())
}

fn print_camera_and_wheels(sim: &ForeverSimulation, snap: &SimSnapshot) {
    let car = &snap.car;
    let fwd = quat_rotate(car.rotation, [0.0, 0.0, 1.0]);
    let up = quat_rotate(car.rotation, [0.0, 1.0, 0.0]);
    println!(
        "t = {} ms: car {:?}, forward {:?}, up {:?}, {:.0} km/h",
        snap.race_time_ms,
        round3(car.position),
        round3(fwd),
        round3(up),
        norm(car.linear_velocity) * 3.6
    );
    for which in [RaceCamera::Close, RaceCamera::Far, RaceCamera::Cockpit] {
        let Some(c) = sim.race_camera(which) else {
            println!("  Camera {which:?}: none");
            continue;
        };
        let to_car = sub(car.position, c.position);
        let d = norm(to_car);
        // Behind along the velocity, above in world Y: the camera stays above the car in loops and on
        // walls, not along the car's up axis.
        let speed = norm(car.linear_velocity);
        let dir = if speed > 1.0 { car.linear_velocity.map(|x| x / speed) } else { fwd };
        let behind = dot(to_car, dir);
        let above = -to_car[1];
        let look = dot(to_car, c.forward) / d.max(1e-6);
        let ok = behind > 0.0 && above > 0.0 && look > 0.85;
        println!(
            "  Camera {which:?}: position {:?}, view {:?}, FOV {:.1}°, {:.2} m away, {:.2} m behind and {:.2} m above the car, cos(view, direction to car) {:.3} -> {}",
            round3(c.position),
            round3(c.forward),
            c.fov_deg,
            d,
            behind,
            above,
            look,
            if ok { "plausible" } else { "SUSPICIOUS" }
        );
    }
    if let Some(w) = sim.wheel_states() {
        let fmt: Vec<String> = w
            .iter()
            .zip(WHEEL_NAMES)
            .map(|(s, n)| format!("{n} spin {:.2} rad, steering {:.1}°", s.spin, s.steer.to_degrees()))
            .collect();
        println!("  Wheels: {}", fmt.join("; "));
    }
}

/// Half extents of the axis-aligned box around a rotated ellipsoid.
fn ellipsoid_half_extents(rotation: [f32; 4], radii: [f32; 3]) -> [f32; 3] {
    let cols = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|e| quat_rotate(rotation, e));
    std::array::from_fn(|a| (0..3).map(|j| (cols[j][a] * radii[j]).powi(2)).sum::<f32>().sqrt())
}

fn apply(m: &[[f32; 4]; 4], p: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|r| m[0][r] * p[0] + m[1][r] * p[1] + m[2][r] * p[2] + m[3][r])
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn bounds(scene: &tmf_scene::RenderScene) -> ([f32; 3], [f32; 3]) {
    let mut min = [f32::MAX; 3];
    let mut max = [f32::MIN; 3];
    for inst in scene.instances.iter().filter(|i| i.visible && i.layer == RenderLayer::World) {
        let t = inst.transform[3];
        for a in 0..3 {
            min[a] = min[a].min(t[a]);
            max[a] = max[a].max(t[a]);
        }
    }
    (min, max)
}

fn format_time(ms: u32) -> String {
    format!("{}:{:02}.{:02}", ms / 60_000, (ms / 1000) % 60, (ms % 1000) / 10)
}

fn round3(v: [f32; 3]) -> [f32; 3] {
    v.map(|x| (x * 1000.0).round() / 1000.0)
}
fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    norm([a[0] - b[0], a[1] - b[1], a[2] - b[2]])
}
fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn norm(v: [f32; 3]) -> f32 {
    dot(v, v).sqrt()
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
